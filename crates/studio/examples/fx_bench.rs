//! What each insert effect costs, with music through it and with silence after: nanoseconds a stereo frame and the
//! share of one core at 48 kHz. `cargo run --release -p djsugar-studio --example fx_bench [name]`.

use std::hint::black_box;
use std::time::Instant;

use djsugar_studio::dsp::NoDenormals;
use djsugar_studio::fx::{Block, EffectKind, EffectSpec, Group, MOST, Transport};

const RATE: f32 = 48_000.0;
const SECONDS: usize = 4;

/// Chords, a beat's bursts and hiss: something for every detector to follow.
fn music(n: usize) -> (Vec<f32>, Vec<f32>) {
    let mut seed = 1u32;
    (0..n)
        .map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let t = i as f32 / RATE;
            let hit = (-((t * 2.0).fract()) * 12.0).exp();
            let s = |hz: f32| (t * hz * std::f32::consts::TAU).sin() * 0.12;
            let noise = (seed >> 8) as f32 / (1 << 24) as f32 - 0.5;
            (s(110.0) + s(220.5) + s(277.2) + hit * noise, s(110.0) + s(329.6) + s(440.4) + hit * noise * 0.8)
        })
        .unzip()
}

/// Nanoseconds a frame, and the dearest block in microseconds.
fn time(fx: &mut dyn djsugar_studio::fx::Effect, l: &mut [f32], r: &mut [f32], key: (&[f32], &[f32])) -> (f64, f64) {
    let mut worst = 0.0f64;
    let all = Instant::now();
    for a in (0..l.len()).step_by(MOST) {
        let b = (a + MOST).min(l.len());
        let transport = Transport { bpm: 125.0, beat: a as f64 / f64::from(RATE) * 125.0 / 60.0, playing: true };
        let t = Instant::now();
        fx.process(Block {
            left: &mut l[a..b],
            right: &mut r[a..b],
            key: Some((&key.0[a..b], &key.1[a..b])),
            transport,
        });
        worst = worst.max(t.elapsed().as_secs_f64());
    }
    (all.elapsed().as_secs_f64() / l.len() as f64 * 1e9, worst * 1e6)
}

fn main() {
    // As the engine runs them.
    let _quick = NoDenormals::on();
    let only = std::env::args().nth(1).map(|s| s.to_lowercase());
    let n = RATE as usize * SECONDS;
    let (ml, mr) = music(n);
    let silent = vec![0.0; n];
    println!("{:<12}{:>10}{:>9}{:>12}{:>12}", "effect", "ns/frame", "core %", "silence ns", "worst us");
    for k in EffectKind::ALL {
        if only.as_ref().is_some_and(|o| !k.name().to_lowercase().contains(o)) {
            continue;
        }
        let mut spec = EffectSpec::new(k.clone());
        // An EQ left flat costs nothing: every band gets something to do.
        let work = |d: &djsugar_studio::param::Desc| {
            if d.name.contains("gain") || d.name.contains("Gain") { 6.0 } else { d.default }
        };
        if k.group() == Some(Group::Eq) {
            spec.params = spec.descs().iter().map(work).collect();
        }
        if *k == EffectKind::PitchShift {
            spec.params = vec![7.0];
        }
        let Some(mut fx) = spec.build(RATE) else { continue };
        // The best of three runs, so another job on the machine does not count.
        let mut best = (f64::MAX, f64::MAX, f64::MAX);
        for _ in 0..3 {
            let (mut l, mut r) = (ml.clone(), mr.clone());
            let (ns, worst) = time(fx.as_mut(), &mut l, &mut r, (&ml, &mr));
            black_box((&l, &r));
            let (mut l, mut r) = (silent.clone(), silent.clone());
            let quiet = time(fx.as_mut(), &mut l, &mut r, (&silent, &silent)).0;
            black_box((&l, &r));
            best = (best.0.min(ns), best.1.min(quiet), best.2.min(worst));
        }
        println!(
            "{:<12}{:>10.1}{:>9.2}{:>12.1}{:>12.1}",
            k.name(),
            best.0,
            best.0 * f64::from(RATE) / 1e7,
            best.1,
            best.2
        );
    }
}
