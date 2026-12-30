//! Listening numbers for the drive lane and the rack around every effect: how loud a drive, crusher, noise or brake
//! leaves real-looking music at the settings DJs use, and how the rack switches, mixes and splits bands.
//! cargo test --release -p djsugar-engine fx_rack_sound -- --ignored --nocapture (FX_RENDER_DIR=dir also writes WAVs).

use super::quality::{drums, write_wav};
use super::*;

const SR: f32 = 48_000.0;
const CTX: Ctx = Ctx { sample_rate: SR, beat_seconds: 0.5, beat: None };

fn secs(s: f32) -> usize {
    (s * SR) as usize
}

fn db(v: f32) -> f32 {
    20.0 * v.max(1e-9).log10()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| f64::from(v * v)).sum::<f64>() / x.len().max(1) as f64).sqrt() as f32
}

fn metric(name: &str, v: f32) {
    println!("METRIC {name} {v:.3}");
}

fn instance(kind: Kind, p: &[f32]) -> Instance {
    let mut inst = Instance::with_memory(SR);
    inst.kind = Some(kind);
    inst.reset();
    let d = MANIFESTS[kind as usize].defaults;
    let all = std::array::from_fn(|k| p.get(k).copied().or(d.get(k).map(|&v| v as f32)).unwrap_or(0.5));
    inst.prepare(&all, CTX);
    inst
}

/// A club-ish loop: the drums, a 55 Hz bass on the off-beats and a soft chord, mono.
pub(super) fn music(frames: usize) -> Vec<f32> {
    let d = drums(frames);
    let beat = secs(0.5);
    d.iter()
        .enumerate()
        .map(|(i, &v)| {
            let t = i as f32 / SR;
            let k = (i + beat / 2) % beat;
            let bass = (TAU * 55.0 * t).sin() * 0.35 * (-(k as f32) / SR * 6.0).exp();
            let chord = [220.0, 277.2, 329.6].iter().map(|f| (TAU * f * t).sin()).sum::<f32>() * 0.04;
            v + bass + chord
        })
        .collect()
}

/// `input` through `kind` at `p`; the output level against dry from 2 s on, in dB, and the output.
fn level(kind: Kind, p: &[f32], input: &[f32]) -> (f32, Vec<[f32; 2]>) {
    let mut inst = instance(kind, p);
    let out: Vec<[f32; 2]> = input.iter().map(|&v| inst.process([v, v])).collect();
    let l: Vec<f32> = out[secs(2.0)..].iter().map(|f| f[0]).collect();
    (db(rms(&l)) - db(rms(&input[secs(2.0)..])), out)
}

#[test]
#[ignore = "writes listening renders and prints numbers; run on demand"]
fn fx_rack_sound() {
    let (drums, music) = (drums(secs(6.0)), music(secs(6.0)));
    for (name, input) in [("drums", &drums), ("music", &music)] {
        write_wav(&format!("{name}_dry"), &input.iter().map(|&v| [v, v]).collect::<Vec<_>>());
        for d in [0.3, 0.6, 0.9] {
            let (lv, out) = level(Kind::Drive, &[d, 0.7], input);
            metric(&format!("drive{d}.{name}_level_vs_dry_db"), lv);
            write_wav(&format!("{name}_drive{d}"), &out);
        }
        for (k, n, p) in [
            (Kind::Bitcrusher, "crusher", &[0.3, 0.4][..]),
            (Kind::Bitcrusher, "crusher_hard", &[0.1, 0.15][..]),
            (Kind::Noise, "noise", &[0.8, 0.5, 0.4][..]),
            (Kind::Compressor, "compressor", &[0.6][..]),
        ] {
            let (lv, out) = level(k, p, input);
            metric(&format!("{n}.{name}_level_vs_dry_db"), lv);
            write_wav(&format!("{name}_{n}"), &out);
        }
    }
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn turning_the_drive_up_adds_grit_not_volume_on_music() {
    for input in [drums(secs(5.0)), music(secs(5.0))] {
        for d in [0.3, 0.6, 0.9] {
            let (lv, _) = level(Kind::Drive, &[d, 0.7], &input);
            assert!(lv.abs() < 1.0, "drive {d}: {lv} dB against dry");
        }
    }
}
