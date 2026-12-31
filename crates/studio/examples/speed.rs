//! How fast the studio's engine runs: `cargo run --release -p djsugar-studio --example speed [seconds]`. Each song is
//! played in 256-frame buffers, alone on the audio thread and spread over helpers (the share of real time it takes, and
//! its worst buffer's), rendered on one core and on several (times faster than real time), and edited as it plays.

use std::time::Instant;

use djsugar_studio::fx::{EffectKind, EffectSpec};
use djsugar_studio::instrument::{InstrumentSpec, Kind};
use djsugar_studio::project::{Output, Send};
use djsugar_studio::{Bank, Clip, Note, PPQ, Project, Sample, Setup, Target, TrackSource, connect, render};

const RATE: f32 = 48_000.0;
const BUFFER: usize = 256;

fn main() {
    let seconds: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(20);
    println!(
        "{:<18} {:>7} {:>8} {:>8} {:>8} {:>9} {:>9} {:>8}",
        "song", "alone %", "worst %", "spread %", "worst %", "render x", "spread x", "edit ms"
    );
    for (name, p, bank) in songs() {
        let one = Setup { helpers: Some(0), ..Setup::new(RATE) };
        let many = Setup::new(RATE);
        let ((a, aw), (b, bw)) = (live(&p, &bank, &one, seconds), live(&p, &bank, &many, seconds));
        let (c, d) = (offline(&p, &bank, &one, seconds), offline(&p, &bank, &many, seconds));
        println!("{name:<18} {a:>7.2} {aw:>8.1} {b:>8.2} {bw:>8.1} {c:>9.1} {d:>9.1} {:>8.2}", edit(&p, &bank));
    }
}

/// The share of real time a song takes to play, and its worst buffer's, in percent.
fn live(p: &Project, bank: &Bank, setup: &Setup, seconds: usize) -> (f64, f64) {
    let (studio, mut engine) = connect(p, bank, setup.clone());
    studio.play();
    let mut out = vec![0.0; BUFFER * 2];
    let buffers = seconds * RATE as usize / BUFFER;
    let length = BUFFER as f64 / f64::from(RATE);
    let (mut total, mut worst) = (0.0f64, 0.0f64);
    for i in 0..buffers {
        let t = Instant::now();
        engine.process(&mut out, 2);
        let took = t.elapsed().as_secs_f64();
        std::hint::black_box(&out);
        total += took;
        // The first buffers fill the caches.
        if i > 20 {
            worst = worst.max(took);
        }
        // As a sound card would ask, though sooner: helpers fall asleep in between.
        std::thread::sleep(std::time::Duration::from_micros(200));
    }
    (100.0 * total / (buffers as f64 * length), 100.0 * worst / length)
}

/// How long an edit takes to reach the engine while it plays: the middle one of many, in milliseconds.
fn edit(p: &Project, bank: &Bank) -> f64 {
    let (studio, mut engine) = connect(p, bank, Setup::new(RATE));
    studio.play();
    let mut out = vec![0.0; BUFFER * 2];
    let mut p = p.clone();
    let mut took: Vec<f64> = (0..25)
        .map(|i| {
            p.patterns[0].notes[0].key = 40 + i;
            let t = Instant::now();
            studio.load(&p, bank);
            let took = t.elapsed().as_secs_f64();
            engine.process(&mut out, 2);
            took
        })
        .collect();
    took.sort_by(f64::total_cmp);
    1000.0 * took[took.len() / 2]
}

fn offline(p: &Project, bank: &Bank, setup: &Setup, seconds: usize) -> f64 {
    let t = Instant::now();
    std::hint::black_box(render(p, bank, setup, Target::Master, (0, seconds as i64 * 2 * PPQ), 0.0));
    seconds as f64 / t.elapsed().as_secs_f64()
}

/// Four bars of `step`-long notes looped over the whole song.
fn part(p: &mut Project, name: &str, kind: Kind, keys: &[u8], step: i64, len: i64) -> u16 {
    let notes =
        (0..16 * PPQ / step).flat_map(|i| keys.iter().map(move |&k| Note::new(i * step, len, k, 0.7))).collect();
    let pat = p.add_pattern(name, 16 * PPQ, notes);
    let t = p.add_track(name, TrackSource::Instrument(InstrumentSpec::new(kind)));
    if let Some(t) = p.track_mut(t) {
        t.clips.push(Clip::pattern(0, 4096 * PPQ, pat));
        t.strip.gain_db = -12.0;
    }
    t
}

fn insert(p: &mut Project, strip: u16, kinds: &[EffectKind]) {
    if let Some(s) = p.strip_mut(strip) {
        s.inserts.extend(kinds.iter().cloned().map(EffectSpec::new));
    }
}

fn songs() -> Vec<(&'static str, Project, Bank)> {
    use EffectKind::{Compressor, Eq, Limiter};
    let mut bank = Bank::default();
    let tone = (0..RATE as usize * 4).map(|i| (i as f32 * 0.03).sin() * (-(i as f32) / RATE).exp()).collect();
    bank.insert(1, Sample::mono(RATE, tone));

    let mut small = Project::new("Beat");
    part(&mut small, "Drums", Kind::Drums, &[36, 42], PPQ / 2, PPQ / 4);
    part(&mut small, "Bass", Kind::Bass808, &[33], PPQ, PPQ / 2);
    part(&mut small, "Lead", Kind::Synth, &[60], PPQ / 2, PPQ / 4);
    small.master.inserts.push(EffectSpec::new(Limiter));

    let mut big = band(32);
    insert(&mut big, 0, &[Eq, Compressor, Limiter]);
    let mut huge = band(128);
    insert(&mut huge, 0, &[Eq, Compressor, Limiter]);

    // The same song with one channel in thirty-two playing: what sleeping saves.
    let mut idle = big.clone();
    for p in idle.patterns.iter_mut().skip(1) {
        p.notes.clear();
    }
    // A full desk, 125 inserts with ten effects each: one channel into every insert, and only one of them played.
    let desk = desk();
    let mut one = desk.clone();
    for p in one.patterns.iter_mut().skip(1) {
        p.notes.clear();
    }
    vec![
        ("beat, 3 tracks", small, bank.clone()),
        ("big, 32 tracks", big, bank.clone()),
        ("big, 31 silent", idle, bank.clone()),
        ("huge, 128 tracks", huge, bank.clone()),
        ("desk, 125 by 10", desk, bank.clone()),
        ("desk, 1 played", one, bank),
    ]
}

/// Synths, samplers, drums and basses in turn, each through an EQ and a compressor and into a room and an echo.
fn band(tracks: usize) -> Project {
    use EffectKind::{Chorus, Compressor, Delay, Eq, Reverb};
    let sampler = || Kind::Sampler { sample: 1, slices: Vec::new() };
    let mut big = Project::new("Big");
    let room = big.add_bus("Room");
    let echo = big.add_bus("Echo");
    insert(&mut big, room, &[Reverb, Eq]);
    insert(&mut big, echo, &[Delay, Eq]);
    for i in 0..tracks {
        let (kind, keys): (_, &[u8]) = match i % 4 {
            0 => (Kind::Synth, &[48, 52, 55, 59]),
            1 => (sampler(), &[60, 64, 67]),
            2 => (Kind::Drums, &[36, 38, 42]),
            _ => (Kind::Bass808, &[33]),
        };
        let t = part(&mut big, &format!("Track {i}"), kind, keys, PPQ, PPQ * 3 / 4);
        insert(&mut big, t, &[Eq, Compressor]);
        if i % 8 == 0 {
            insert(&mut big, t, &[Chorus]);
        }
        if let Some(t) = big.track_mut(t) {
            t.strip.sends.push(Send { bus: room, level_db: -12.0, pre_fader: false });
            t.strip.sends.push(Send { bus: echo, level_db: -18.0, pre_fader: false });
        }
    }
    big
}

/// A bass into each of 125 inserts, each with a chain of ten.
fn desk() -> Project {
    use EffectKind::{Chorus, Compressor, DeEss, Delay, Distortion, Eq, Filter, Gate, ParamEq, Width};
    let mut desk = Project::new("Desk");
    for i in 0..125 {
        let to = desk.add_bus(&format!("Insert {}", i + 1));
        insert(&mut desk, to, &[Gate, Eq, Compressor, DeEss, Distortion, ParamEq, Filter, Chorus, Delay, Width]);
        let t = part(&mut desk, "Bass", Kind::Bass808, &[33 + i % 24], PPQ, PPQ / 2);
        if let Some(t) = desk.track_mut(t) {
            t.strip.output = Output::Bus(to);
        }
    }
    desk
}
