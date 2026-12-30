//! Listening numbers for the time effects (echoes, reverbs, spiral): how clean a repeat stays, how much kick a reverb
//! washes into the low end, how soon a plate's tail turns dense, and renders of drums, a sung tone and a sine burst.
//! cargo test --release -p djsugar-engine fx_space -- --ignored --nocapture (FX_RENDER_DIR=dir also writes WAVs).

use super::quality::{drums, write_wav};
use super::*;

const SR: f32 = 48_000.0;
const CTX: Ctx = Ctx { sample_rate: SR, beat_seconds: 0.5, beat: None };

fn instance(kind: Kind, p: &[f32]) -> Instance {
    let mut inst = Instance::with_memory(SR);
    inst.kind = Some(kind);
    inst.reset();
    let d = MANIFESTS[kind as usize].defaults;
    let all = std::array::from_fn(|k| p.get(k).copied().or(d.get(k).map(|&v| v as f32)).unwrap_or(0.5));
    inst.prepare(&all, CTX);
    inst
}

fn run(inst: &mut Instance, input: &[f32]) -> Vec<[f32; 2]> {
    input.iter().map(|&v| inst.process([v, v])).collect()
}

fn metric(name: &str, v: f32) {
    println!("METRIC {name} {v:.3}");
}

fn db(v: f32) -> f32 {
    20.0 * v.max(1e-12).log10()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| f64::from(v * v)).sum::<f64>() / x.len().max(1) as f64).sqrt() as f32
}

fn secs(s: f32) -> usize {
    (s * SR) as usize
}

/// Power at `hz` in `x` (Goertzel, Hann window).
fn power_at(x: &[f32], hz: f32) -> f64 {
    let w = f64::from(TAU * hz / SR);
    let (c, mut s1, mut s2) = (2.0 * w.cos(), 0.0f64, 0.0f64);
    for (i, &v) in x.iter().enumerate() {
        let win = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
        let s = f64::from(v) * win + c * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    s1 * s1 + s2 * s2 - c * s1 * s2
}

/// A sung "ah": a sawtooth at 220 Hz with 5 Hz vibrato through three formant resonators, phrased in notes.
fn voice(frames: usize) -> Vec<f32> {
    let formants = [(700.0f32, 80.0f32, 1.0f32), (1_220.0, 90.0, 0.5), (2_600.0, 120.0, 0.25)];
    let mut state = [[0.0f32; 2]; 3];
    let mut phase = 0.0f32;
    (0..frames)
        .map(|i| {
            let t = i as f32 / SR;
            let note = [220.0, 246.9, 293.7, 261.6][(t / 0.75) as usize % 4];
            let gate = ((t % 0.75) / 0.02).min(1.0) * ((0.75 - t % 0.75) / 0.1).clamp(0.0, 1.0);
            phase = (phase + note * (1.0 + 0.006 * (TAU * 5.0 * t).sin()) / SR).fract();
            let saw = 2.0 * phase - 1.0;
            let mut y = 0.0;
            for (k, &(f, bw, g)) in formants.iter().enumerate() {
                let r = (-std::f32::consts::PI * bw / SR).exp();
                let (a1, a2) = (2.0 * r * (TAU * f / SR).cos(), -r * r);
                let v = saw * (1.0 - r) + a1 * state[k][0] + a2 * state[k][1];
                state[k] = [v, state[k][0]];
                y += v * g;
            }
            0.5 * y * gate
        })
        .collect()
}

/// Drums, the voice and a 1 kHz burst through `kind`, written out, with the level and peak on drums.
fn renders(kind: Kind, name: &str, p: &[f32]) {
    let beats = drums(secs(6.0));
    let out = run(&mut instance(kind, p), &beats);
    write_wav(&format!("drums_{name}"), &out);
    let l: Vec<f32> = out.iter().map(|f| f[0]).collect();
    metric(&format!("{name}.drums_level_vs_dry_db"), db(rms(&l[secs(2.0)..])) - db(rms(&beats[secs(2.0)..])));
    metric(&format!("{name}.drums_peak"), l.iter().fold(0.0f32, |m, v| m.max(v.abs())));
    let sung: Vec<f32> = voice(secs(6.0)).into_iter().chain(std::iter::repeat_n(0.0, secs(3.0))).collect();
    write_wav(&format!("voice_{name}"), &run(&mut instance(kind, p), &sung));
}

/// How clean the third repeat of a loud 1 kHz burst comes back: harmonics 2..7 against the fundamental, in dB.
fn repeat_distortion(kind: Kind, name: &str, p: &[f32], delay_s: f32) {
    let burst: Vec<f32> = (0..secs(3.0))
        .map(|i| if i < secs(0.08) { 0.8 * (TAU * 1_000.0 * i as f32 / SR).sin() } else { 0.0 })
        .collect();
    let out = run(&mut instance(kind, p), &burst);
    write_wav(&format!("burst_{name}"), &out);
    let at = secs(3.0 * delay_s + 0.01);
    let rep: Vec<f32> = out[at..at + secs(0.06)].iter().map(|f| f[0] + f[1]).collect();
    let fund = power_at(&rep, 1_000.0);
    let harm: f64 = (2..8).map(|k| power_at(&rep, 1_000.0 * k as f32)).sum();
    metric(&format!("{name}.third_repeat_harmonics_db"), (10.0 * (harm / fund.max(1e-30)).log10()) as f32);
    metric(&format!("{name}.third_repeat_level_db"), db(rms(&rep) * 0.5) - db(0.8 / 2f32.sqrt()));
}

/// What a reverb adds to drums under 150 Hz, against what it adds over: the kick's wash in the low end.
fn low_wash(kind: Kind, name: &str, p: &[f32]) {
    let beats = drums(secs(6.0));
    let out = run(&mut instance(kind, p), &beats);
    let wet: Vec<f32> = out.iter().zip(&beats).skip(secs(1.0)).map(|(f, &d)| f[0] - d).collect();
    let mut lp = 0.0f32;
    let k = 1.0 - (-TAU * 150.0 / SR).exp();
    let low: Vec<f32> = wet
        .iter()
        .map(|&v| {
            lp += (v - lp) * k;
            lp
        })
        .collect();
    metric(&format!("{name}.wet_below_150hz_db_vs_wet"), db(rms(&low)) - db(rms(&wet)));
}

/// When a reverb's impulse response turns dense (normalised echo density over 0.9 in 20 ms windows), in ms.
fn density(kind: Kind, name: &str, p: &[f32]) {
    let n = secs(2.0);
    let mut imp = vec![0.0; n];
    imp[0] = 0.5;
    let out = run(&mut instance(kind, p), &imp);
    let l: Vec<f32> = out.iter().enumerate().map(|(i, f)| if i == 0 { f[0] - 0.5 } else { f[0] }).collect();
    let win = secs(0.02);
    let dense = (0..n / win)
        .position(|k| {
            let s = &l[k * win..(k + 1) * win];
            let sd = rms(s);
            sd > 0.0 && s.iter().filter(|v| v.abs() > sd).count() as f32 / win as f32 / 0.3173 > 0.9
        })
        .map_or(-1.0, |k| (k * win) as f32 / SR * 1000.0);
    metric(&format!("{name}.dense_after_ms"), dense);
    let ir: Vec<[f32; 2]> =
        out.iter().enumerate().map(|(i, f)| if i == 0 { [0.0; 2] } else { [f[0] * 4.0, f[1] * 4.0] }).collect();
    write_wav(&format!("ir_{name}"), &ir);
}

#[test]
#[ignore = "listening numbers: run by hand"]
fn fx_space() {
    repeat_distortion(Kind::Echo, "echo", &[2.0 / 6.0, 0.8, 0.0, 1.0], 0.125);
    repeat_distortion(Kind::TapeEcho, "tape_echo", &[2.0 / 6.0, 0.7, 0.35, 1.0], 0.125);
    renders(Kind::Echo, "echo", &[0.5, 0.6, 0.5, 1.0]);
    renders(Kind::TapeEcho, "tape_echo", &[0.5, 0.7, 0.6, 1.0]);
    renders(Kind::EchoOut, "echo_out", &[0.5, 0.6, 0.67]);
    renders(Kind::Spiral, "spiral", &[0.5, 0.8, 1.0]);
    renders(Kind::FilterEcho, "filter_echo", &[0.5, 0.6, 0.75, 1.0]);
    renders(Kind::Reverb, "reverb", &[0.5, 0.75, 0.5, 1.0]);
    renders(Kind::Hall, "hall", &[0.5, 0.3, 0.4, 1.0]);
    renders(Kind::Shimmer, "shimmer", &[1.0, 0.5268, 0.5, 0.0, 0.6, 0.0]);
    low_wash(Kind::Reverb, "reverb", &[0.5, 0.75, 0.5, 1.0]);
    low_wash(Kind::Hall, "hall", &[0.5, 0.3, 0.4, 1.0]);
    low_wash(Kind::Shimmer, "shimmer", &[1.0, 0.5268, 0.5, 0.0, 0.6, 0.0]);
    density(Kind::Reverb, "reverb", &[0.5, 0.75, 0.5, 1.0]);
    density(Kind::Hall, "hall", &[0.5, 0.3, 0.4, 1.0]);
}
