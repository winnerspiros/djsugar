//! Listening numbers for the effects at the settings DJs use them: a reverb's decay, density, ringing and boom, a
//! filter's resonance, a crusher's and a drive's aliasing, the level each leaves the music at.
//! cargo test --release -p djsugar-engine fx_sound -- --ignored --nocapture (FX_RENDER_DIR=dir also writes WAVs).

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

fn run(inst: &mut Instance, input: impl Iterator<Item = [f32; 2]>) -> Vec<[f32; 2]> {
    input.map(|x| inst.process(x)).collect()
}

fn metric(name: &str, v: f32) {
    println!("METRIC {name} {v:.3}");
}

fn db(v: f32) -> f32 {
    20.0 * v.max(1e-9).log10()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| f64::from(v * v)).sum::<f64>() / x.len().max(1) as f64).sqrt() as f32
}

/// Power spectrum of `x` (Hann window, zero-padded to a power of two), bins 0..=n/2.
fn spectrum(x: &[f32]) -> Vec<f64> {
    let n = x.len().next_power_of_two();
    let mut re: Vec<f64> = (0..n)
        .map(|i| {
            let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
            x.get(i).map_or(0.0, |&v| f64::from(v) * w)
        })
        .collect();
    let mut im = vec![0.0; n];
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let a = -std::f64::consts::TAU / len as f64;
        for s in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (c, si) = ((a * k as f64).cos(), (a * k as f64).sin());
                let (u, v) = (s + k, s + k + len / 2);
                let (tr, ti) = (re[v] * c - im[v] * si, re[v] * si + im[v] * c);
                re[v] = re[u] - tr;
                im[v] = im[u] - ti;
                re[u] += tr;
                im[u] += ti;
            }
        }
        len <<= 1;
    }
    (0..=n / 2).map(|k| re[k] * re[k] + im[k] * im[k]).collect()
}

/// Power spectra of 4096-sample stretches of `x`, half overlapping, averaged: random peaks average out, a mode stays.
fn welch(x: &[f32]) -> Vec<f64> {
    let mut sum = vec![0.0; 2049];
    for s in (0..x.len().saturating_sub(4096)).step_by(2048) {
        for (a, b) in sum.iter_mut().zip(spectrum(&x[s..s + 4096])) {
            *a += b;
        }
    }
    sum
}

fn bin_hz(spec: &[f64]) -> f64 {
    f64::from(SR) / (2.0 * (spec.len() - 1) as f64)
}

/// Share of a sine's output power away from its harmonics (aliases and noise), in dB.
fn inharmonic_db(x: &[f32], f0: f32) -> f32 {
    let spec = spectrum(x);
    let hz = bin_hz(&spec);
    let (mut harm, mut rest) = (0.0, 0.0);
    for (k, &p) in spec.iter().enumerate().skip(2) {
        let f = k as f64 * hz;
        let h = (f / f64::from(f0)).round();
        if h >= 1.0 && (f - h * f64::from(f0)).abs() < 4.0 * hz {
            harm += p;
        } else {
            rest += p;
        }
    }
    (10.0 * (rest / harm.max(1e-30)).log10()) as f32
}

/// A reverb's impulse response: RT60 from Schroeder's backward integral (T30 doubled), the time its
/// echo density reaches a diffuse tail (Abel and Huang's normalised echo density), how far its tail's spectrum peaks
/// above its smoothed self (ringing modes), how much of it sits under 120 Hz, its stereo correlation.
fn reverb_ir(kind: Kind, name: &str, p: &[f32]) {
    let mut inst = instance(kind, p);
    let n = secs(8.0);
    let out = run(&mut inst, (0..n).map(|i| if i == 0 { [0.5; 2] } else { [0.0; 2] }));
    let w: Vec<[f32; 2]> =
        out.iter().enumerate().map(|(i, f)| if i == 0 { [f[0] - 0.5, f[1] - 0.5] } else { *f }).collect();
    write_wav(&format!("ir_{name}"), &w.iter().map(|f| [f[0] * 4.0, f[1] * 4.0]).collect::<Vec<_>>());
    let l: Vec<f32> = w.iter().map(|f| f[0]).collect();
    // Schroeder integral.
    let mut edc = vec![0.0f64; n];
    let mut acc = 0.0;
    for i in (0..n).rev() {
        acc += f64::from(l[i] * l[i]);
        edc[i] = acc;
    }
    let at = |level_db: f64| edc.iter().position(|&e| 10.0 * (e / edc[0]).log10() < level_db).unwrap_or(n) as f32 / SR;
    metric(&format!("{name}.rt60_s"), 2.0 * (at(-35.0) - at(-5.0)));
    // Echo density: in 20 ms windows, the share of samples beyond one standard deviation over a Gaussian's 0.3173.
    let win = secs(0.02);
    let dense = (0..n / win)
        .position(|k| {
            let s = &l[k * win..(k + 1) * win];
            let sd = rms(s);
            sd > 0.0 && s.iter().filter(|v| v.abs() > sd).count() as f32 / win as f32 / 0.3173 > 0.9
        })
        .map_or(-1.0, |k| (k * win) as f32 / SR * 1000.0);
    metric(&format!("{name}.dense_after_ms"), dense);
    // Ringing: the late tail's spectrum against its own third-octave median, 200 Hz..6 kHz.
    metric(&format!("{name}.tail_peak_over_median_db"), ringing(&l[secs(0.2)..secs(1.6)]));
    let spec = spectrum(&l[..secs(2.0)]);
    let hz = bin_hz(&spec);
    let all: f64 = spec.iter().sum();
    let low: f64 = spec.iter().enumerate().filter(|(k, _)| (*k as f64 * hz) < 120.0).map(|(_, p)| p).sum();
    metric(&format!("{name}.below_120hz_share"), (low / all) as f32);
    let (mut lr, mut ll, mut rr) = (0.0f64, 0.0f64, 0.0f64);
    for f in &w[secs(0.05)..secs(1.0)] {
        lr += f64::from(f[0] * f[1]);
        ll += f64::from(f[0] * f[0]);
        rr += f64::from(f[1] * f[1]);
    }
    metric(&format!("{name}.wet_lr_correlation"), (lr / (ll * rr).sqrt()) as f32);
}

/// How far a tail's averaged spectrum peaks over its third-octave median, 200 Hz..6 kHz, in dB: a ringing mode.
fn ringing(x: &[f32]) -> f32 {
    let spec = welch(x);
    let hz = bin_hz(&spec);
    let mut worst = 0.0f64;
    for (k, &p) in spec.iter().enumerate() {
        let f = k as f64 * hz;
        if !(200.0..6000.0).contains(&f) {
            continue;
        }
        let (lo, hi) = ((k as f64 / 1.12) as usize, (k as f64 * 1.12) as usize);
        let mut band: Vec<f64> = spec[lo..=hi].to_vec();
        band.sort_by(f64::total_cmp);
        worst = worst.max(p / band[band.len() / 2].max(1e-30));
    }
    (10.0 * worst.log10()) as f32
}

fn secs(s: f32) -> usize {
    (s * SR) as usize
}

/// Drums through `kind` at `p`: output level against dry, peak, and DC.
fn on_drums(kind: Kind, name: &str, p: &[f32]) {
    let input = drums(secs(6.0));
    let mut inst = instance(kind, p);
    let out = run(&mut inst, input.iter().map(|&v| [v, v]));
    write_wav(&format!("drums_{name}"), &out);
    let l: Vec<f32> = out.iter().map(|f| f[0]).collect();
    metric(&format!("{name}.drums_level_vs_dry_db"), db(rms(&l[secs(2.0)..])) - db(rms(&input[secs(2.0)..])));
    metric(&format!("{name}.drums_peak"), l.iter().fold(0.0f32, |m, v| m.max(v.abs())));
    metric(&format!("{name}.drums_dc"), l[secs(2.0)..].iter().sum::<f32>() / (l.len() - secs(2.0)) as f32);
}

/// A sine through `kind` at `p`: how much comes out away from its harmonics.
fn on_sine(kind: Kind, name: &str, p: &[f32], hz: f32, amp: f32) {
    let mut inst = instance(kind, p);
    let out = run(&mut inst, (0..secs(1.5)).map(|i| [(TAU * hz * i as f32 / SR).sin() * amp; 2]));
    let l: Vec<f32> = out[secs(0.5)..].iter().map(|f| f[0]).collect();
    write_wav(&format!("sine_{name}"), &out);
    metric(&format!("{name}.sine{hz}_inharmonic_db"), inharmonic_db(&l, hz));
}

/// A filter's largest gain over a slow sine sweep 30 Hz..15 kHz (its resonant peak), in dB.
fn filter_peak(kind: Kind, name: &str, p: &[f32]) {
    let mut inst = instance(kind, p);
    let n = secs(6.0);
    let mut phase = 0.0f32;
    let mut peak = 0.0f32;
    for i in 0..n {
        let f = 30.0 * 500f32.powf(i as f32 / n as f32);
        phase = (phase + f / SR).fract();
        let y = inst.process([(TAU * phase).sin() * 0.25; 2])[0];
        if i > secs(0.2) {
            peak = peak.max(y.abs());
        }
    }
    metric(&format!("{name}.sweep_peak_db"), db(peak / 0.25));
}

#[test]
#[ignore = "writes listening renders and prints numbers; run on demand"]
fn fx_sound() {
    // Reverb: Decay, Bandwidth, Damping, Send. Hall: Decay, Pre-delay, Damping, Send.
    reverb_ir(Kind::Reverb, "reverb_mid", &[0.5, 0.75, 0.5, 1.0]);
    reverb_ir(Kind::Reverb, "reverb_long", &[0.9, 0.75, 0.3, 1.0]);
    reverb_ir(Kind::Hall, "hall_mid", &[0.5, 0.3, 0.4, 1.0]);
    reverb_ir(Kind::Shimmer, "shimmer", &[1.0, 0.5268, 0.5, 0.0, 0.6, 0.0]);
    on_drums(Kind::Reverb, "reverb", &[0.5, 0.75, 0.5, 1.0]);
    on_drums(Kind::Hall, "hall", &[0.5, 0.3, 0.4, 1.0]);
    on_drums(Kind::Reverb, "reverb_long", &[0.9, 0.75, 0.3, 1.0]);
    on_drums(Kind::Hall, "hall_long", &[0.9, 0.3, 0.4, 1.0]);
    // A reference for the ringing number: decaying white noise, which has no modes at all.
    let mut seed = 7u32;
    let noise: Vec<f32> = (0..secs(2.0))
        .map(|i| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32 - 0.5) * (-(i as f32) / SR * 3.0).exp()
        })
        .collect();
    metric("white_tail.tail_peak_over_median_db", ringing(&noise[secs(0.2)..secs(1.6)]));
    // Filter: a resonant low-pass sweep and the drums under a resonant low-pass.
    filter_peak(Kind::Filter, "filter_lp_res_full", &[0.5, 1.0, 0.0]);
    filter_peak(Kind::Filter, "filter_hp_res_full", &[1.0, 1.0, 0.5]);
    filter_peak(Kind::Ladder, "ladder_res", &[0.5, 1.0, 0.3]);
    on_drums(Kind::Filter, "filter_lp_res", &[0.35, 1.0, 0.0]);
    on_drums(Kind::Filter, "filter_hp_res", &[1.0, 1.0, 0.6]);
    on_drums(Kind::Ladder, "ladder", &[0.35, 0.8, 0.5]);
    // Crushers and drive, on a high tone: aliases land away from the harmonics.
    on_sine(Kind::Bitcrusher, "crusher_bits8", &[0.43, 1.0], 1_234.0, 0.5);
    on_sine(Kind::Bitcrusher, "crusher_ds", &[1.0, 0.4], 1_234.0, 0.5);
    on_drums(Kind::Bitcrusher, "crusher", &[0.3, 0.4]);
    on_sine(Kind::Drive, "drive_full", &[1.0, 0.7], 2_345.0, 0.5);
    on_sine(Kind::Ladder, "ladder_drive", &[1.0, 0.0, 1.0], 2_345.0, 0.5);
    on_drums(Kind::Drive, "drive", &[0.8, 0.7]);
    // Modulation at full depth.
    on_drums(Kind::Phaser, "phaser", &[0.4, 1.0, 0.7, 0.4]);
    on_drums(Kind::Flanger, "flanger", &[0.4, 1.0, 0.4, 0.8]);
    on_drums(Kind::Chorus, "chorus", &[0.5, 1.0, 0.7]);
    // Echo family.
    on_drums(Kind::Echo, "echo", &[0.5, 0.6, 0.5, 1.0]);
    on_drums(Kind::TapeEcho, "tape_echo", &[0.5, 0.7, 0.6, 1.0]);
    on_drums(Kind::Spiral, "spiral", &[0.5, 0.8, 1.0]);
    on_drums(Kind::Gate, "gate", &[0.5, 1.0, 0.5]);
    on_drums(Kind::Noise, "noise", &[0.8, 0.5, 0.4]);
}

/// The drums' level through `kind` at `p` against dry, in dB, after the tail has built up.
fn level_on_drums(kind: Kind, p: &[f32]) -> f32 {
    let input = drums(secs(5.0));
    let mut inst = instance(kind, p);
    let out = run(&mut inst, input.iter().map(|&v| [v, v]));
    let l: Vec<f32> = out[secs(3.0)..].iter().map(|f| f[0]).collect();
    db(rms(&l)) - db(rms(&input[secs(3.0)..]))
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn turning_a_reverbs_decay_changes_its_size_not_its_level() {
    for kind in [Kind::Reverb, Kind::Hall] {
        let levels: Vec<f32> = [0.1, 0.5, 0.9].iter().map(|&d| level_on_drums(kind, &[d, 0.5, 0.4, 1.0])).collect();
        let spread = levels.iter().fold(f32::MIN, |m, &v| m.max(v)) - levels.iter().fold(f32::MAX, |m, &v| m.min(v));
        assert!(spread < 2.5, "{kind:?} at short, mid and long decay: {levels:?} dB over dry");
        assert!(levels.iter().all(|&v| v < 4.5), "{kind:?} wet swamps the dry: {levels:?}");
    }
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn a_filter_at_full_resonance_sings_without_jumping_out_of_the_mix() {
    let peak = || {
        let mut inst = instance(Kind::Filter, &[0.5, 1.0, 0.0]);
        let n = secs(3.0);
        let mut phase = 0.0f32;
        (0..n).fold(0.0f32, |m, i| {
            phase = (phase + 30.0 * 500f32.powf(i as f32 / n as f32) / SR).fract();
            let y = inst.process([(TAU * phase).sin() * 0.25; 2])[0];
            if i > secs(0.2) { m.max(y.abs()) } else { m }
        })
    };
    let gain = db(peak() / 0.25);
    assert!((5.0..9.0).contains(&gain), "resonant peak {gain} dB");
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn a_downsampled_tone_crushes_without_jitter_hiss() {
    // Sixteen bits, so only the hold is heard: a hold read on the nearest sample adds about 2 dB more noise.
    let mut inst = instance(Kind::Bitcrusher, &[1.0, 0.4]);
    let out = run(&mut inst, (0..secs(1.0)).map(|i| [(TAU * 1_234.0 * i as f32 / SR).sin() * 0.5; 2]));
    let l: Vec<f32> = out[secs(0.2)..].iter().map(|f| f[0]).collect();
    let noise = inharmonic_db(&l, 1_234.0);
    assert!(noise < -13.0, "{noise} dB away from the tone's harmonics");
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn a_bitcrusher_with_its_knobs_at_the_top_leaves_the_sound_alone_a_sample_late() {
    let mut inst = instance(Kind::Bitcrusher, &[1.0, 1.0]);
    let x = |i: usize| (TAU * 3_000.0 * i as f32 / SR).sin() * 0.5;
    let out = run(&mut inst, (0..4_800).map(|i| [x(i); 2]));
    let err = (1..4_800).map(|i| (out[i][0] - x(i - 1)).abs()).fold(0.0f32, f32::max);
    assert!(err < 1e-4, "{err}");
}
