//! How Flow reads songs, for scoring against people's annotations: `SONGEVAL_IN=dir SONGEVAL_OUT=dir cargo test
//! -p djsugar --release understand_eval -- --ignored`. Each song's beats, bars, sections at load and once its
//! downbeats are heard (settled onto the first read, and afresh), sung bars and each read's time go to JSON.

use std::path::Path;
use std::time::Instant;

use serde_json::{Value, json};

use super::structure::{self, Sources, Structure};

fn sections(s: &Structure) -> Value {
    let rows = s.sections.iter().map(|x| json!([s.seconds(x.from), s.seconds(x.to), x.label.name(), x.group]));
    json!(rows.collect::<Vec<_>>())
}

fn sung(s: &Structure) -> Value {
    let mut spans = Vec::new();
    let mut from = None;
    for (k, &on) in s.vocals.sung.iter().chain([&false]).enumerate() {
        match (on, from) {
            (true, None) => from = Some(k),
            (false, Some(a)) => {
                spans.push(json!([s.seconds(a), s.seconds(k)]));
                from = None;
            }
            _ => {}
        }
    }
    json!(spans)
}

/// The bars a read was made from, for trying rules on them away from the app.
fn bars(a: &super::Aura, sound: Option<(&[[f32; 2]], u32)>, chroma: &[[u8; 12]]) -> Value {
    let mut bars = structure::bars_from_aura(a);
    let n = bars.len();
    let tones: Vec<[f32; 12]> = match sound {
        Some((f, r)) => structure::chroma(f, r, a.first, a.bar, n),
        None => chroma.iter().map(|c| c.map(|v| f32::from(v) / 255.0)).collect(),
    };
    let timbre = sound.map(|(f, r)| structure::mfcc(f, r, a.first, a.bar, n)).unwrap_or_default();
    for (k, b) in bars.iter_mut().enumerate() {
        b.chroma = tones.get(k).copied();
        b.timbre = timbre.get(k).copied();
    }
    let rows = bars.iter().map(|b| {
        let mut v = vec![b.level, b.bands[0], b.bands[1], b.bands[2], b.onsets, b.vocal];
        v.extend(b.chroma.unwrap_or_default());
        v.extend(b.timbre.unwrap_or_default());
        v
    });
    json!({"bar": a.bar, "first": a.first, "bars": rows.collect::<Vec<_>>()})
}

fn one(path: &Path) -> Option<Value> {
    let cpu = || djsugar_engine::thread_cpu_ns().unwrap_or(0);
    let audio = djsugar_engine::decode::decode(path).ok()?;
    let frames: Box<[[f32; 2]]> = audio.decoded_chunks().flatten().collect();
    let rate = audio.sample_rate;
    let t = sugar_engine::Track::new(rate, frames);
    let c0 = cpu();
    let detail = crate::state::bands(&t, crate::state::DETAIL_FRAMES);
    let grid = crate::settings::fold(sugar_analysis::grid(rate, &t.frames)?);
    let key = sugar_analysis::key(rate, &t.frames);
    let phrases = crate::automix::phrases(&detail, crate::state::DETAIL_FRAMES, &grid, rate);
    let facts = |downs: &[f64]| {
        super::aura(&super::Facts {
            detail: &detail,
            per: crate::state::DETAIL_FRAMES,
            grid: Some(grid),
            rate,
            frames: t.frames.len(),
            key,
            phrases: &phrases,
            lufs: None,
            genre: None,
            stems: false,
            vocals: None,
            vocal_rate: djsugar_engine::vocals::RATE,
            downbeats: downs,
            grid_fit: f32::NAN,
        })
    };
    let lyric = structure::Lyric::default();
    let length = t.frames.len();
    let at_load = structure::of_song(
        None,
        &facts(&[]),
        Sources { sound: Some((&t.frames, rate)), chroma: &[], stems: None, length },
        &lyric,
    );
    let c1 = cpu();
    let track = djsugar_engine::scan::read_track(0, path);
    let (heard, analysis) = djsugar_engine::loader::analyse_file_keeping(&track, true).ok()?;
    let c2 = cpu();
    let g = heard.beat_grid();
    let downs = g.bar_times(0.0, heard.duration);
    let beats: Vec<f64> = (g.beat_at(0.0).ceil() as i64..=g.beat_at(heard.duration).floor() as i64)
        .map(|b| g.seconds_at(b as f64))
        .collect();
    let later = structure::of_song(
        None,
        &facts(&downs),
        Sources { sound: None, chroma: &at_load.chroma, stems: None, length },
        &lyric,
    );
    let c3 = cpu();
    let whole = structure::of_song(
        None,
        &facts(&downs),
        Sources { sound: Some((&t.frames, rate)), chroma: &[], stems: None, length },
        &lyric,
    );
    let ms = |a: u64, b: u64| (b.saturating_sub(a)) as f64 / 1e6;
    Some(json!({
        "bpm": g.main_bpm(heard.duration),
        "neural": analysis.neural_beats,
        "beats": beats,
        "downbeats": downs,
        "phrases": phrases.iter().map(|p| json!([p.start, p.kind.name()])).collect::<Vec<_>>(),
        "load": sections(&at_load),
        "heard": sections(&structure::settled(&at_load, later.clone())),
        "fresh": sections(&later),
        "whole": sections(&whole),
        "sung": sung(&later),
        "in_load": bars(&facts(&[]), Some((&t.frames, rate)), &[]),
        "in_heard": bars(&facts(&downs), Some((&t.frames, rate)), &[]),
        "ms": {"load": ms(c0, c1), "beats": ms(c1, c2), "heard": ms(c2, c3)},
    }))
}

#[test]
#[ignore = "reads songs from SONGEVAL_IN"]
fn understand_eval() {
    let (Ok(inp), Ok(out)) = (std::env::var("SONGEVAL_IN"), std::env::var("SONGEVAL_OUT")) else { return };
    let mut songs: Vec<_> = std::fs::read_dir(&inp).unwrap().flatten().map(|e| e.path()).collect();
    songs.retain(|p| {
        p.extension().is_some_and(|e| e == "wav")
            && !Path::new(&out).join(p.file_stem().unwrap()).with_extension("json").exists()
    });
    songs.sort();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                while let Some(p) = songs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let started = Instant::now();
                    let to = Path::new(&out).join(p.file_stem().unwrap()).with_extension("json");
                    if let Some(v) = one(p) {
                        std::fs::write(&to, v.to_string()).unwrap();
                    }
                    eprintln!("{} {:.1} s", p.display(), started.elapsed().as_secs_f64());
                }
            });
        }
    });
}
