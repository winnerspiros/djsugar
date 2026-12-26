//! Flow's offline simulator: two songs and a lane program rendered through the real engine, no sound device,
//! faster than real time: `cargo run --release -p djsugar-engine --example flow_sim -- render --a A.flac --b B.flac
//! --cp cp.json --out mix.wav` (`.opus` for Ogg Opus), or `--plan` with Flow's own logged lines. See [`USAGE`].

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use djsugar_control::ControlRegistry;
use djsugar_engine::engine::{Command, Engine};
use djsugar_engine::{loader, Source, Track};

/// How to call it and the program's JSON. Deck A (`[Channel1]`) plays from `a.start` s at mix second 0, deck B
/// from `b.start` at mix second `b.at`, synced to A with `sync`; lanes set `[group],item` linear between points,
/// held past the ends, once a block; times are mix seconds, or 4-beat bars of `bpm` from `b.at` with "bar".
const USAGE: &str = r#"usage: flow_sim render --a A --b B (--cp program.json | --plan lines [--line N] [--lead S]
  [--tail S]) --out mix.wav|mix.opus
       flow_sim batch --a A --b B --jobs jobs.txt
batch: both songs analysed once, then each `program.json out.wav|out.opus` line of jobs.txt rendered in turn
  (one failing line is reported and skipped; the exit code says whether any failed).
--plan: a flow_lanes.tsv or flow journal file; line N of its plans (default the last) played from `lead` s of A
  before the window (default 8) to `tail` s after it (default 8), at A's analysed tempo. Rates, echo and stems are
  not replayed.
program: { "seconds": 60, "rate": 44100, "bpm": 124,
  "a": { "start": 120.0 }, "b": { "start": 0.0, "at": 16.0, "sync": true, "grid_shift": 0.0 },
  "set": [ { "group": "[Master]", "item": "crossfader", "value": -1 } ],
  "lanes": [ { "group": "[Master]", "item": "crossfader", "unit": "bar", "points": [[0, -1], [16, 1]] } ] }"#;

/// Frames per block the engine is run in; lanes move once a block.
const BLOCK: usize = 512;

struct Lane {
    group: String,
    item: String,
    /// Mix seconds and values, in time order.
    points: Vec<(f64, f64)>,
}

impl Lane {
    fn at(&self, t: f64) -> Option<f64> {
        let p = &self.points;
        let first = p.first()?;
        if t <= first.0 {
            return Some(first.1);
        }
        let i = p.partition_point(|q| q.0 <= t);
        let Some(&(t1, v1)) = p.get(i) else { return p.last().map(|q| q.1) };
        let (t0, v0) = p[i - 1];
        Some(if t1 > t0 { v0 + (v1 - v0) * (t - t0) / (t1 - t0) } else { v1 })
    }
}

struct Program {
    seconds: f64,
    rate: u32,
    a_start: f64,
    b_start: f64,
    b_at: f64,
    sync: bool,
    /// Seconds B's beat grid is moved by, to hear a wrong grid synced in.
    b_grid_shift: f64,
    set: Vec<(String, String, f64)>,
    lanes: Vec<Lane>,
}

fn num(v: &serde_json::Value, key: &str, or: f64) -> f64 {
    v.get(key).and_then(serde_json::Value::as_f64).unwrap_or(or)
}

fn text(v: &serde_json::Value, key: &str) -> Result<String, String> {
    v.get(key).and_then(|s| s.as_str()).map(str::to_owned).ok_or_else(|| format!("missing \"{key}\""))
}

fn program(json: &str) -> Result<Program, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("program: {e}"))?;
    let none = serde_json::Value::Null;
    let (a, b) = (v.get("a").unwrap_or(&none), v.get("b").unwrap_or(&none));
    let bar = 240.0 / num(&v, "bpm", 120.0).max(1.0);
    let b_at = num(b, "at", 0.0);
    let mut set = Vec::new();
    for s in v.get("set").and_then(|s| s.as_array()).into_iter().flatten() {
        set.push((text(s, "group")?, text(s, "item")?, num(s, "value", 0.0)));
    }
    let mut lanes = Vec::new();
    for l in v.get("lanes").and_then(|s| s.as_array()).into_iter().flatten() {
        let bars = l.get("unit").and_then(|u| u.as_str()) == Some("bar");
        let mut points: Vec<(f64, f64)> = l
            .get("points")
            .and_then(|p| p.as_array())
            .into_iter()
            .flatten()
            .filter_map(|p| Some((p.get(0)?.as_f64()?, p.get(1)?.as_f64()?)))
            .map(|(t, x)| (if bars { b_at + t * bar } else { t }, x))
            .collect();
        points.sort_by(|p, q| p.0.total_cmp(&q.0));
        lanes.push(Lane { group: text(l, "group")?, item: text(l, "item")?, points });
    }
    Ok(Program {
        seconds: num(&v, "seconds", 60.0).max(0.0),
        rate: num(&v, "rate", 44_100.0) as u32,
        a_start: num(a, "start", 0.0),
        b_start: num(b, "start", 0.0),
        b_at,
        sync: b.get("sync").and_then(serde_json::Value::as_bool).unwrap_or(true),
        b_grid_shift: num(b, "grid_shift", 0.0),
        set,
        lanes,
    })
}

/// One logged plan's choices and its control curves, `per_bar` samples a bar.
struct Logged {
    bars: f64,
    out_at: f64,
    in_at: f64,
    beats_a: f64,
    per_bar: f64,
    curves: Vec<(String, Vec<f64>)>,
}

/// A line of `flow_lanes.tsv` (`lanes::Lanes::line` in the app): the header, events, then each control as two
/// hex digits a sixteenth of a bar over its range.
fn tsv_line(line: &str) -> Result<Logged, String> {
    let f: Vec<&str> = line.split('\t').collect();
    let n = |i: usize| f.get(i).and_then(|s| s.trim().parse::<f64>().ok()).ok_or(format!("lanes field {i}"));
    let beats_a = f.get(5).and_then(|m| m.split('/').next()?.parse().ok()).unwrap_or(4.0);
    let mut curves = Vec::new();
    for c in f.iter().skip(8) {
        let Some((name, hex)) = c.split_once('=') else { continue };
        let (lo, hi) = match name {
            "rate_a" | "rate_b" => (-0.1, 0.1),
            _ if NAMES_COUNTED.contains(&name) => (0.0, 4.0),
            _ => (-1.0, 1.0),
        };
        let v = hex
            .as_bytes()
            .chunks(2)
            .filter_map(|b| u8::from_str_radix(std::str::from_utf8(b).ok()?, 16).ok())
            .map(|q| lo + (hi - lo) * f64::from(q) / 255.0)
            .collect();
        curves.push((name.to_owned(), v));
    }
    Ok(Logged { bars: n(2)?, out_at: n(3)?, in_at: n(4)?, beats_a, per_bar: 16.0, curves })
}

/// The controls `lanes.rs` counts over 0..4 rather than -1..1: the layers' use, from `a_tail` on.
const NAMES_COUNTED: [&str; 19] = [
    "a_tail",
    "a_spectrum",
    "a_time",
    "a_sampler",
    "a_controls",
    "b_tail",
    "b_spectrum",
    "b_time",
    "b_sampler",
    "b_controls",
    "fx_a",
    "fx_b",
    "busy",
    "playhead_a",
    "playhead_b",
    "pad",
    "scratch_a",
    "scratch_b",
    "station",
];

/// A journal `plan` line: curves as hundredths, `per_bar` a bar, or one number when it never moves.
fn journal_line(v: &serde_json::Value) -> Result<Logged, String> {
    let bars = num(v, "bars", 0.0);
    let per_bar = num(v, "per_bar", 2.0).max(1e-3);
    let mut curves = Vec::new();
    for (name, c) in v.get("curves").and_then(|c| c.as_object()).into_iter().flatten() {
        let mut x: Vec<f64> = match c {
            serde_json::Value::Array(a) => a.iter().filter_map(serde_json::Value::as_f64).collect(),
            other => vec![other.as_f64().unwrap_or(0.0); (bars * per_bar).ceil().max(1.0) as usize],
        };
        x.iter_mut().for_each(|q| *q /= 100.0);
        curves.push((name.clone(), x));
    }
    let beats_a = v.get("meter").and_then(|m| m.get(0)).and_then(serde_json::Value::as_f64).unwrap_or(4.0);
    Ok(Logged { bars, out_at: num(v, "out_at", 0.0), in_at: num(v, "in_at", 0.0), beats_a, per_bar, curves })
}

/// The `nth` plan of a lanes or journal file (negative counts from the end).
fn logged(text: &str, nth: i64) -> Result<Logged, String> {
    let mut all = Vec::new();
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if l.starts_with('{') {
            let v: serde_json::Value = serde_json::from_str(l).map_err(|e| format!("journal: {e}"))?;
            if v.get("e").and_then(|e| e.as_str()) == Some("plan") {
                all.push(journal_line(&v)?);
            }
        } else {
            all.push(tsv_line(l)?);
        }
    }
    let i = if nth < 0 { all.len() as i64 + nth } else { nth };
    let len = all.len();
    usize::try_from(i).ok().filter(|&i| i < len).map(|i| all.swap_remove(i)).ok_or(format!("no plan {nth} of {len}"))
}

/// The program a logged plan plays, mapped onto controls as the app sends them (state.rs `flow_lanes`): deck A
/// leads into the window for `lead` s, deck B starts at `in_at` as the window opens.
fn replay(g: &Logged, bpm: f64, lead: f64, tail: f64) -> Program {
    let lead = lead.min(g.out_at).max(0.0);
    let bar = g.beats_a * 60.0 / bpm.max(1.0);
    let at = |i: usize| lead + i as f64 / g.per_bar * bar;
    let curve = |name: &str| g.curves.iter().find(|c| c.0 == name).map(|c| c.1.as_slice());
    let mut lanes = Vec::new();
    let mut lane = |group: String, item: &str, name: &str, f: &dyn Fn(f64) -> f64| {
        if let Some(c) = curve(name) {
            let points = c.iter().enumerate().map(|(i, &v)| (at(i), f(v))).collect();
            lanes.push(Lane { group, item: item.into(), points });
        }
    };
    lane("[Master]".into(), "crossfader", "fade", &|v| -1.0 + 2.0 * v);
    for (d, side) in ["a", "b"].into_iter().enumerate() {
        for (k, band) in ["lo", "mid", "hi"].into_iter().enumerate() {
            let item = format!("parameter{}", k + 1);
            lane(djsugar_engine::eq_group(d), &item, &format!("eq_{side}_{band}"), &|v| v);
        }
    }
    lane(djsugar_engine::quick_effect_group(0), "super1", "filter", &|v| v.max(0.0) * 0.5 + 0.5);
    Program {
        seconds: lead + g.bars * bar + tail,
        rate: 44_100,
        a_start: g.out_at - lead,
        b_start: g.in_at,
        b_at: lead,
        sync: true,
        b_grid_shift: 0.0,
        set: vec![("[Master]".into(), "crossfader".into(), -1.0)],
        lanes,
    }
}

/// The song at `path`, decoded and analysed (tempo, grid, key) as a deck loads it.
fn song(path: &Path) -> Result<Arc<Track>, String> {
    let mut t = (*djsugar_engine::sample_library()[0]).clone();
    t.source = Source::File(path.to_path_buf());
    t.bpm = 0.0;
    t.key.clear();
    t.grid = Default::default();
    t.title = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    loader::prepare(&t).map(Arc::new).map_err(|e| format!("{}: {e}", path.display()))
}

fn put(reg: &ControlRegistry, group: &str, item: &str, v: f64) -> bool {
    reg.get(group, item).map(|c| c.set(v)).is_some()
}

/// Renders the program, interleaved stereo.
fn render(p: &Program, a: Arc<Track>, b: Arc<Track>) -> Result<Vec<f32>, String> {
    let reg = ControlRegistry::new();
    let (engine, mut input) = Engine::new(&reg, f64::from(p.rate));
    let mut engine = Box::new(engine);
    let b = if p.b_grid_shift == 0.0 {
        b
    } else {
        let mut t = (*b).clone();
        t.grid = t.grid.shifted(p.b_grid_shift);
        Arc::new(t)
    };
    let (da, db) = (a.duration.max(1e-3), b.duration.max(1e-3));
    for (deck, track) in [(0, a), (1, b)] {
        input.send(Command::Load { deck, track }).map_err(|_| "the engine took no load")?;
    }
    let mut buf = vec![0.0f32; BLOCK * 2];
    // Loading resets each deck's EQ and effects, so the program's settings come after it.
    for _ in 0..4 {
        engine.process(&mut buf, 2);
    }
    for (g, i, v) in &p.set {
        if !put(&reg, g, i, *v) {
            eprintln!("no control [{g}],{i}");
        }
    }
    for l in &p.lanes {
        if reg.get(&l.group, &l.item).is_none() {
            eprintln!("no control [{}],{}", l.group, l.item);
        }
    }
    put(&reg, "[Channel1]", "playposition", p.a_start / da);
    put(&reg, "[Channel2]", "playposition", p.b_start / db);
    put(&reg, "[Channel1]", "play", 1.0);
    let frames = (p.seconds * f64::from(p.rate)) as usize;
    let mut out = Vec::with_capacity(frames * 2);
    let mut b_on = false;
    let mut f = 0;
    while f < frames {
        let t = f as f64 / f64::from(p.rate);
        if !b_on && t >= p.b_at {
            if p.sync {
                put(&reg, "[Channel2]", "sync_enabled", 1.0);
            }
            put(&reg, "[Channel2]", "play", 1.0);
            b_on = true;
        }
        for l in &p.lanes {
            if let Some(v) = l.at(t) {
                put(&reg, &l.group, &l.item, v);
            }
        }
        engine.process(&mut buf, 2);
        let n = BLOCK.min(frames - f);
        out.extend_from_slice(&buf[..n * 2]);
        f += n;
    }
    input.collect_garbage();
    Ok(out)
}

fn write_wav(path: &Path, rate: u32, x: &[f32]) -> std::io::Result<()> {
    let mut w = std::io::BufWriter::new(std::fs::File::create(path)?);
    let data = (x.len() * 2) as u32;
    w.write_all(b"RIFF")?;
    w.write_all(&(36 + data).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    for v in [16u32.to_le_bytes(), [1, 0, 2, 0], rate.to_le_bytes(), (rate * 4).to_le_bytes(), [4, 0, 16, 0]] {
        w.write_all(&v)?;
    }
    w.write_all(b"data")?;
    w.write_all(&data.to_le_bytes())?;
    for s in x {
        w.write_all(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes())?;
    }
    w.flush()
}

fn write_opus(path: &Path, rate: u32, x: &[f32]) -> std::io::Result<()> {
    let mut w = sugar_opus::OggOpusWriter::new(std::fs::File::create(path)?, rate, 128_000)?;
    let (l, r): (Vec<f32>, Vec<f32>) = x.as_chunks::<2>().0.iter().map(|s| (s[0], s[1])).unzip();
    w.push(&l, &r)?;
    w.finish().map(drop)
}

fn arg(args: &[String], key: &str) -> Option<PathBuf> {
    args.iter().position(|a| a == key).and_then(|i| args.get(i + 1)).map(PathBuf::from)
}

/// Writes `x` as Opus where `out` ends in `.opus`, else as WAV.
fn write_mix(out: &Path, rate: u32, x: &[f32]) -> Result<(), String> {
    let opus = out.extension().is_some_and(|e| e.eq_ignore_ascii_case("opus"));
    if opus { write_opus(out, rate, x) } else { write_wav(out, rate, x) }.map_err(|e| format!("{}: {e}", out.display()))
}

/// Renders every `program.json out` line of `jobs` from the two songs analysed once; the lines that failed.
fn batch(ta: &Arc<Track>, tb: &Arc<Track>, jobs: &str) -> usize {
    let start = Instant::now();
    let (mut done, mut failed, mut secs) = (0, 0, 0.0);
    for line in jobs.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let mut parts = line.split_whitespace();
        let (Some(cp), Some(out)) = (parts.next(), parts.next()) else {
            eprintln!("bad job line: {line}");
            failed += 1;
            continue;
        };
        let one = || -> Result<f64, String> {
            let p = program(&std::fs::read_to_string(cp).map_err(|e| format!("{cp}: {e}"))?)?;
            write_mix(Path::new(out), p.rate, &render(&p, Arc::clone(ta), Arc::clone(tb))?)?;
            Ok(p.seconds)
        };
        match one() {
            Ok(s) => {
                done += 1;
                secs += s;
            }
            Err(e) => {
                eprintln!("{cp}: {e}");
                failed += 1;
            }
        }
    }
    let took = start.elapsed().as_secs_f64();
    eprintln!("{done} renders ({secs:.0} s of mix) in {took:.1} s, {failed} failed");
    failed
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("batch") {
        let (Some(a), Some(b), Some(jobs)) = (arg(&args, "--a"), arg(&args, "--b"), arg(&args, "--jobs")) else {
            eprintln!("{USAGE}");
            std::process::exit(2);
        };
        let run = || -> Result<usize, String> {
            let text = std::fs::read_to_string(&jobs).map_err(|e| format!("{}: {e}", jobs.display()))?;
            let (ta, tb) = (song(&a)?, song(&b)?);
            Ok(batch(&ta, &tb, &text))
        };
        match run() {
            Ok(0) => {}
            Ok(_) => std::process::exit(1),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    let cp = arg(&args, "--cp").or_else(|| arg(&args, "--plan"));
    let (Some("render"), Some(a), Some(b), Some(cp), Some(out)) =
        (args.first().map(String::as_str), arg(&args, "--a"), arg(&args, "--b"), cp, arg(&args, "--out"))
    else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let figure = |key: &str, or: f64| arg(&args, key).and_then(|v| v.to_str()?.parse().ok()).unwrap_or(or);
    let run = || -> Result<(), String> {
        let text = std::fs::read_to_string(&cp).map_err(|e| format!("{}: {e}", cp.display()))?;
        let (ta, tb) = (song(&a)?, song(&b)?);
        let p = if args.iter().any(|a| a == "--plan") {
            let g = logged(&text, figure("--line", -1.0) as i64)?;
            replay(&g, ta.bpm, figure("--lead", 8.0), figure("--tail", 8.0))
        } else {
            program(&text)?
        };
        let start = Instant::now();
        let x = render(&p, ta, tb)?;
        let took = start.elapsed().as_secs_f64();
        write_mix(&out, p.rate, &x)?;
        eprintln!(
            "{:.1} s of mix in {took:.2} s ({:.0}x real time) -> {}",
            p.seconds,
            p.seconds / took.max(1e-9),
            out.display()
        );
        Ok(())
    };
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanes_read_in_bars_and_hold_past_their_ends() {
        let p = program(
            r#"{"bpm": 120, "b": {"at": 10}, "lanes": [{"group": "[Master]", "item": "crossfader",
            "unit": "bar", "points": [[4, 1], [0, -1]]}]}"#,
        )
        .unwrap();
        let l = &p.lanes[0];
        assert_eq!(l.points, [(10.0, -1.0), (18.0, 1.0)]);
        assert_eq!(l.at(0.0), Some(-1.0));
        assert_eq!(l.at(14.0), Some(0.0));
        assert_eq!(l.at(99.0), Some(1.0));
    }

    #[test]
    fn logged_plans_replay_in_both_formats() {
        let tsv = "7\tlong_blend\t2\t60.00\t10.00\t4/4\t0\t\tfade=00ff\teq_a_lo=ff80\trate_a=80";
        let g = logged(tsv, -1).unwrap();
        assert_eq!((g.bars, g.out_at, g.in_at, g.per_bar), (2.0, 60.0, 10.0, 16.0));
        assert_eq!(g.curves[0].1, [-1.0, 1.0]);
        assert!(g.curves[2].1[0].abs() < 1e-3);
        let json = r#"{"e":"outcome"}
{"e":"plan","bars":2,"out_at":60,"in_at":10,"meter":[4,4],"per_bar":2,"curves":{"fade":[0,50,100,100],"eq_a_lo":100}}"#;
        let p = replay(&logged(json, 0).unwrap(), 120.0, 8.0, 4.0);
        assert_eq!((p.a_start, p.b_start, p.b_at, p.seconds), (52.0, 10.0, 8.0, 16.0));
        let fade = &p.lanes[0];
        assert_eq!((fade.at(8.0), fade.at(9.0), fade.at(12.0)), (Some(-1.0), Some(0.0), Some(1.0)));
        assert_eq!(p.lanes[1].points.len(), 4);
    }
}
