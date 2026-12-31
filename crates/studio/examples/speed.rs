//! How fast the studio's engine runs: `cargo run --release -p djsugar-studio --example speed [seconds]`.
//! Each song is played live in 256-frame buffers (its share of real time, and its worst buffer against the
//! buffer's length) and rendered offline (times faster than real time).

use std::time::Instant;

use djsugar_studio::fx::{EffectKind, EffectSpec};
use djsugar_studio::instrument::{InstrumentSpec, Kind};
use djsugar_studio::project::Send;
use djsugar_studio::{Bank, Clip, ClipBody, Note, PPQ, Project, Sample, Setup, Target, TrackSource, connect, render};

const RATE: f32 = 48_000.0;
const BUFFER: usize = 256;

fn main() {
    let seconds: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(20);
    println!("{:<26} {:>8} {:>10} {:>10}", "song", "live %", "worst %", "offline x");
    for (name, p, bank) in songs() {
        measure(name, &p, &bank, seconds);
    }
}

fn measure(name: &str, p: &Project, bank: &Bank, seconds: usize) {
    let setup = Setup::new(RATE);
    let (studio, mut engine) = connect(p, bank, setup.clone());
    studio.play();
    let mut out = vec![0.0; BUFFER * 2];
    let buffers = seconds * RATE as usize / BUFFER;
    let (mut total, mut worst) = (0.0f64, 0.0f64);
    for i in 0..buffers {
        let t = Instant::now();
        engine.process(&mut out, 2);
        let took = t.elapsed().as_secs_f64();
        total += took;
        // The first buffers fill the caches.
        if i > 20 {
            worst = worst.max(took);
        }
        std::hint::black_box(&out);
    }
    let length = BUFFER as f64 / f64::from(RATE);
    let bars = (seconds as i64 * 2) * PPQ;
    let t = Instant::now();
    std::hint::black_box(render(p, bank, &setup, Target::Master, (0, bars), 0.0));
    let offline = seconds as f64 / t.elapsed().as_secs_f64();
    let live = 100.0 * total / (buffers as f64 * length);
    println!("{name:<26} {live:>8.2} {:>10.1} {offline:>10.1}", 100.0 * worst / length);
}

/// Four bars of `step`-long notes looped over the whole song.
fn part(p: &mut Project, name: &str, kind: Kind, keys: &[u8], step: i64, len: i64) -> u16 {
    let notes =
        (0..16 * PPQ / step).flat_map(|i| keys.iter().map(move |&k| Note::new(i * step, len, k, 0.7))).collect();
    let pat = p.add_pattern(name, 16 * PPQ, notes);
    let t = p.add_track(name, TrackSource::Instrument(InstrumentSpec::new(kind)));
    if let Some(t) = p.track_mut(t) {
        t.clips.push(Clip { start: 0, len: 4096 * PPQ, body: ClipBody::Pattern { id: pat, offset: 0 } });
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
    use EffectKind::{Chorus, Compressor, Delay, Eq, Limiter, Reverb};
    let mut bank = Bank::default();
    let tone = (0..RATE as usize * 4).map(|i| (i as f32 * 0.03).sin() * (-(i as f32) / RATE).exp()).collect();
    bank.insert(1, Sample::mono(RATE, tone));
    let sampler = || Kind::Sampler { sample: 1, slices: Vec::new() };

    let mut small = Project::new("Beat");
    part(&mut small, "Drums", Kind::Drums, &[36, 42], PPQ / 2, PPQ / 4);
    part(&mut small, "Bass", Kind::Bass808, &[33], PPQ, PPQ / 2);
    part(&mut small, "Lead", Kind::Synth, &[60], PPQ / 2, PPQ / 4);
    small.master.inserts.push(EffectSpec::new(Limiter));

    let mut big = Project::new("Big");
    let room = big.add_bus("Room");
    let echo = big.add_bus("Echo");
    insert(&mut big, room, &[Reverb, Eq]);
    insert(&mut big, echo, &[Delay, Eq]);
    for i in 0..32 {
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
    insert(&mut big, 0, &[Eq, Compressor, Limiter]);

    // Thirty-two channels that play a bar in every sixteen: what sleeping saves.
    let mut idle = big.clone();
    for p in idle.patterns.iter_mut().skip(1) {
        p.notes.clear();
    }
    vec![("beat, 3 tracks", small, bank.clone()), ("big, 32 tracks", big, bank.clone()), ("big, 31 silent", idle, bank)]
}
