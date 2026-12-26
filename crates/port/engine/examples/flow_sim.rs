//! Flow's offline simulator: two songs and a lane program rendered through the real engine, no sound device,
//! faster than real time: `cargo run --release -p djsugar-engine --example flow_sim -- render --a A.flac --b B.flac
//! --cp cp.json --out mix.wav` (`.opus` for Ogg Opus). The program's format is [`USAGE`].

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
const USAGE: &str = r#"usage: flow_sim render --a A --b B --cp program.json --out mix.wav|mix.opus
program: { "seconds": 60, "rate": 44100, "bpm": 124,
  "a": { "start": 120.0 }, "b": { "start": 0.0, "at": 16.0, "sync": true },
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
        set,
        lanes,
    })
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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some("render"), Some(a), Some(b), Some(cp), Some(out)) = (
        args.first().map(String::as_str),
        arg(&args, "--a"),
        arg(&args, "--b"),
        arg(&args, "--cp"),
        arg(&args, "--out"),
    ) else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let run = || -> Result<(), String> {
        let p = program(&std::fs::read_to_string(&cp).map_err(|e| format!("{}: {e}", cp.display()))?)?;
        let (ta, tb) = (song(&a)?, song(&b)?);
        let start = Instant::now();
        let x = render(&p, ta, tb)?;
        let took = start.elapsed().as_secs_f64();
        let opus = out.extension().is_some_and(|e| e.eq_ignore_ascii_case("opus"));
        if opus { write_opus(&out, p.rate, &x) } else { write_wav(&out, p.rate, &x) }.map_err(|e| e.to_string())?;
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
}
