//! Scores the cheap map against references on a folder of real songs: the vocal network for singing and its level,
//! the neural beat finder for tempo and bar lines, and hand-made section files where they exist.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use super::*;

/// Within this many seconds a bar line counts as on a reference downbeat.
const NEAR: f64 = 0.07;

struct Refs {
    vocals: Vec<u8>,
    beats: Vec<f64>,
    downs: Vec<f64>,
}

/// The references of one song, worked out once and kept beside it, since the networks take a while.
fn refs(dir: &Path, path: &Path) -> Refs {
    let vf = dir.join("ref.voc");
    let bf = dir.join("ref.beats");
    if let (Ok(v), Ok(b)) = (std::fs::read(&vf), std::fs::read_to_string(&bf)) {
        let mut r = Refs { vocals: v, beats: Vec::new(), downs: Vec::new() };
        for l in b.lines() {
            let mut w = l.split(' ');
            let (k, t) = (w.next().unwrap_or(""), w.next().and_then(|t| t.parse().ok()).unwrap_or(0.0));
            if k == "d" { r.downs.push(t) } else { r.beats.push(t) }
        }
        return r;
    }
    let audio = crate::decode::decode(path).expect("decode");
    let vocals = crate::vocals::analyse(path, Some(&audio), || true).expect("vocals");
    let (beats, downs) = crate::beatthis::detect_until(&audio, &|| false).expect("beats");
    let mut text = String::new();
    for b in &beats {
        let _ = writeln!(text, "b {b:.4}");
    }
    for d in &downs {
        let _ = writeln!(text, "d {d:.4}");
    }
    let _ = std::fs::write(&vf, &vocals);
    let _ = std::fs::write(&bf, text);
    Refs { vocals, beats, downs }
}

/// A share in percent, or -1 when there is nothing to share.
fn pct(a: u32, b: u32) -> i32 {
    (a * 100).checked_div(b).map_or(-1, |x| x as i32)
}

fn near(list: &[f64], t: f64) -> f64 {
    list.iter().map(|d| (d - t).abs()).fold(f64::MAX, f64::min)
}

/// The reference's share of a span sung, on the same rule the map uses for kept network levels.
fn sung_ref(levels: &[u8], a: f64, z: f64) -> u8 {
    let per = crate::vocals::RATE;
    let part = &levels[((a * per) as usize).min(levels.len())..((z * per) as usize).min(levels.len())];
    let mean = part.iter().map(|&l| f32::from(l)).sum::<f32>() / part.len().max(1) as f32;
    (mean / 255.0 * 100.0 * 1.6).min(100.0) as u8
}

fn pearson(x: &[f32], y: &[f32]) -> f32 {
    let n = x.len().max(1) as f32;
    let (mx, my) = (x.iter().sum::<f32>() / n, y.iter().sum::<f32>() / n);
    let (mut sxy, mut sxx, mut syy) = (0.0, 1e-9, 1e-9);
    for (a, b) in x.iter().zip(y) {
        sxy += (a - mx) * (b - my);
        sxx += (a - mx).powi(2);
        syy += (b - my).powi(2);
    }
    sxy / (sxx * syy).sqrt()
}

#[derive(Default)]
struct Totals {
    songs: u32,
    tempo_ok: u32,
    octave: u32,
    down_ok: u32,
    tp: u32,
    fp: u32,
    fn_: u32,
    instr_bars: u32,
    instr_called: u32,
    doors: u32,
    doors_ok: u32,
    loops: u32,
    loops_ok: u32,
    bounds: u32,
    bounds_hit: u32,
    cuts: u32,
    cuts_hit: u32,
    kinds: Vec<(String, String)>,
    ms: u128,
}

/// Truth sections, a line each: start in seconds and kind name.
fn truth_sections(dir: &Path) -> Vec<(f64, String)> {
    std::fs::read_to_string(dir.join("sections.txt"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some((w.next()?.parse().ok()?, w.next()?.to_lowercase()))
        })
        .collect()
}

fn score(dir: &Path, kind: &str, t: &mut Totals) -> Option<String> {
    let path: PathBuf = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.extension().is_some_and(|e| ["m4a", "webm", "opus", "mp3", "ogg", "flac", "wav"].iter().any(|x| e == *x))
    })?;
    let r = refs(dir, &path);
    let mono = mono_of(&path, || true).ok()?;
    let mut k = crate::key::KeyDetector::new(f64::from(RATE));
    for &x in &mono {
        k.push(x);
    }
    let known = Known { key: k.key(), ..Known::default() };
    let clock = std::time::Instant::now();
    let m = map(&mono, &known)?;
    let ms = clock.elapsed().as_millis();
    t.ms += ms;
    t.songs += 1;
    let mut gaps: Vec<f64> = r.beats.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_unstable_by(f64::total_cmp);
    let ref_bpm = 60.0 / gaps.get(gaps.len() / 2).copied().unwrap_or(0.5);
    let ratio = f64::from(m.bpm) / ref_bpm;
    let tempo_ok = (ratio - 1.0).abs() < 0.02;
    let octave = [0.5, 2.0, 1.5, 2.0 / 3.0].iter().any(|o| (ratio / o - 1.0).abs() < 0.02);
    t.tempo_ok += u32::from(tempo_ok);
    t.octave += u32::from(octave);
    let on_bar = m.bars.iter().filter(|b| near(&r.downs, b.start) < NEAR).count();
    let bar_share = on_bar as f32 / m.bars.len().max(1) as f32;
    let mut offs: Vec<f64> = m
        .bars
        .iter()
        .filter_map(|b| r.beats.iter().map(|d| b.start - d).min_by(|x, y| x.abs().total_cmp(&y.abs())))
        .collect();
    offs.sort_unstable_by(f64::total_cmp);
    let shifted: Vec<usize> = (0..4)
        .map(|k| {
            let s = f64::from(k) * 60.0 / f64::from(m.bpm);
            m.bars.iter().filter(|b| near(&r.downs, b.start + s) < NEAR).count() * 100 / m.bars.len().max(1)
        })
        .collect();
    eprintln!(
        "offset to nearest reference beat, median ms {:.0}, bars on downbeat when moved 0-3 beats {shifted:?}",
        offs.get(offs.len() / 2).unwrap_or(&0.0) * 1000.0
    );
    let down_ok = bar_share >= 0.5;
    t.down_ok += u32::from(down_ok);
    let bl = m.bar_seconds();
    let (mut tp, mut fp, mut fn_) = (0, 0, 0);
    let (mut gf, mut rf) = (Vec::new(), Vec::new());
    for b in &m.bars {
        let rs = sung_ref(&r.vocals, b.start, b.start + bl);
        let (g, truth) = (b.vocal >= (SUNG * 100.0) as u8, rs >= (SUNG * 100.0) as u8);
        match (g, truth) {
            (true, true) => tp += 1,
            (true, false) => fp += 1,
            (false, true) => fn_ += 1,
            _ => {}
        }
        if truth {
            gf.push(f32::from(b.forward));
            rf.push(f32::from(rs));
        }
    }
    let instr = kind.starts_with("instr");
    if instr {
        t.instr_bars += m.bars.len() as u32;
        t.instr_called += tp + fp;
    } else {
        (t.tp, t.fp, t.fn_) = (t.tp + tp, t.fp + fp, t.fn_ + fn_);
    }
    let ref_share = (tp + fn_) * 100 / m.bars.len().max(1) as u32;
    let mut door = "-".to_string();
    if let Some(d) = m.doors.iter().find(|d| !d.out) {
        let (a, z) = (m.bars[d.bar as usize].start, m.bars[(d.bar + d.bars) as usize - 1].start + bl);
        let clean = sung_ref(&r.vocals, a, z) < (SUNG * 100.0) as u8 && near(&r.downs, a) < NEAR;
        t.doors += 1;
        t.doors_ok += u32::from(clean);
        door = if clean { "ok".into() } else { "bad".into() };
    }
    for l in &m.loops {
        let ends = [l.bar, l.bar + l.bars].map(|b| m.downbeat + f64::from(b) * bl);
        t.loops += 1;
        t.loops_ok += u32::from(ends.iter().all(|&e| near(&r.downs, e) < NEAR));
    }
    let truth = truth_sections(dir);
    let cuts: Vec<f64> = m.sections.iter().skip(1).map(|s| s.start).collect();
    for (i, (at, name)) in truth.iter().enumerate() {
        if i > 0 {
            t.bounds += 1;
            t.bounds_hit += u32::from(near(&cuts, *at) <= bl);
        }
        let end = truth.get(i + 1).map_or(m.duration, |n| n.0);
        let mid = (at + end) / 2.0;
        let guess = m.sections.iter().find(|s| s.start <= mid && mid < s.end).map_or("none", |s| s.kind.name());
        t.kinds.push((name.clone(), guess.to_lowercase()));
    }
    if truth.len() > 1 {
        let starts: Vec<f64> = truth[1..].iter().map(|x| x.0).collect();
        t.cuts += cuts.len() as u32;
        t.cuts_hit += cuts.iter().filter(|&&c| near(&starts, c) <= bl).count() as u32;
    }
    let kinds: String = m.sections.iter().map(|s| format!("{}{} ", &s.kind.name()[..2], s.bars)).collect();
    Some(format!(
        "{:<4} {:<15} bpm {:6.1} ref {:6.1} {} bars-on-ref-downbeat {:3.0}% | sung ref {:3}% guess {:3}% P {:3} R {:3} \
         | level r {:5.2} | voice {} {} {} | door {} | energy {:3} | {} ms\n     {}",
        dir.file_name()?.to_string_lossy(),
        kind,
        m.bpm,
        ref_bpm,
        if tempo_ok {
            "ok "
        } else if octave {
            "OCT"
        } else {
            "BAD"
        },
        bar_share * 100.0,
        ref_share,
        m.voice.share,
        pct(tp, tp + fp),
        pct(tp, tp + fn_),
        pearson(&gf, &rf),
        m.voice.register(),
        m.voice.tone(),
        m.voice.delivery.name(),
        door,
        m.energy,
        ms,
        kinds
    ))
}

/// Scores every song folder under `SONGMAP_DIR`, whose `songs.tsv` names each folder's kind.
#[test]
#[ignore = "needs real songs in SONGMAP_DIR"]
fn scores_real_songs() {
    let root = PathBuf::from(std::env::var("SONGMAP_DIR").expect("SONGMAP_DIR"));
    let list = std::fs::read_to_string(root.join("songs.tsv")).expect("songs.tsv");
    let mut t = Totals::default();
    for line in list.lines() {
        let mut w = line.split('\t');
        let (Some(id), Some(kind)) = (w.next(), w.next()) else { continue };
        match score(&root.join(id), kind, &mut t) {
            Some(s) => eprintln!("{s}"),
            None => eprintln!("{id:<4} {kind:<15} no song"),
        }
    }
    eprintln!(
        "ALL {} songs | tempo ok {} octave {} | bar lines ok {} | sung P {}% R {}% | instrumental bars called sung {}% \
         | mix-in door clean and on a bar {}/{} | loop seams on bar lines {}/{} | section cuts hit {}% false {}% | \
         map {} ms a song",
        t.songs,
        t.tempo_ok,
        t.octave,
        t.down_ok,
        pct(t.tp, t.tp + t.fp),
        pct(t.tp, t.tp + t.fn_),
        pct(t.instr_called, t.instr_bars),
        t.doors_ok,
        t.doors,
        t.loops_ok,
        t.loops,
        pct(t.bounds_hit, t.bounds),
        pct(t.cuts - t.cuts_hit, t.cuts),
        t.ms / u128::from(t.songs.max(1)),
    );
    let mut table: Vec<(String, String, u32)> = Vec::new();
    for (a, b) in &t.kinds {
        match table.iter_mut().find(|x| &x.0 == a && &x.1 == b) {
            Some(x) => x.2 += 1,
            None => table.push((a.clone(), b.clone(), 1)),
        }
    }
    table.sort();
    for (a, b, n) in table {
        eprintln!("KIND truth {a:<10} called {b:<10} {n}");
    }
}

/// Resident memory in kB, from the kernel's own count for this process.
fn resident_kb() -> u64 {
    let s = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    s.split(' ').nth(1).and_then(|p| p.parse::<u64>().ok()).unwrap_or(0) * 4
}

/// Maps the songs under `SONGMAP_DIR` round after round until 100 maps are made, printing time and resident memory
/// after each round, to show the map neither slows nor grows over a long run.
#[test]
#[ignore = "needs real songs in SONGMAP_DIR"]
fn maps_a_hundred_songs_in_a_row() {
    let root = PathBuf::from(std::env::var("SONGMAP_DIR").expect("SONGMAP_DIR"));
    let list = std::fs::read_to_string(root.join("songs.tsv")).expect("songs.tsv");
    let clock = std::time::Instant::now();
    let monos: Vec<Vec<f32>> = list
        .lines()
        .filter_map(|l| l.split('\t').next())
        .filter_map(|id| {
            let dir = root.join(id);
            let p = std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).find(|p| p.ends_with("song.mp3"))?;
            mono_of(&p, || true).ok()
        })
        .collect();
    // With no song read, no round makes a map and the loop below would never end.
    assert!(!monos.is_empty(), "no song.mp3 read under {}", root.display());
    let seconds: f64 = monos.iter().map(|m| m.len() as f64 / f64::from(RATE)).sum::<f64>() / monos.len() as f64;
    let decode = clock.elapsed().as_millis() / monos.len().max(1) as u128;
    eprintln!(
        "{} songs decoded in {decode} ms each, {seconds:.0} s long on average, resident {} kB",
        monos.len(),
        resident_kb()
    );
    let (mut made, mut round) = (0, 0);
    while made < 100 {
        let clock = std::time::Instant::now();
        let mut n = 0;
        for m in monos.iter().take(100 - made) {
            let _ = map(m, &Known::default());
            n += 1;
        }
        made += n;
        round += 1;
        let ms = clock.elapsed().as_millis() / n.max(1) as u128;
        eprintln!("round {round}: {made} maps made, {ms} ms a map, resident {} kB", resident_kb());
    }
}
