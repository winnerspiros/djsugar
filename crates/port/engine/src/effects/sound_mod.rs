//! Listening numbers for the filter and modulation effects: the Color FX filter's resonance and slope along its knob,
//! how deep a flanger's or phaser's notches cut and how far they sweep, a roll's seams, a gate's edges.
//! cargo test --release -p djsugar-engine fx_sound_mod -- --ignored --nocapture (FX_RENDER_DIR=dir also writes WAVs).

use super::quality::{drums, write_wav};
use super::*;

const SR: f32 = 48_000.0;
const CTX: Ctx = Ctx { sample_rate: SR, beat_seconds: 0.5, beat: None };

fn secs(s: f32) -> usize {
    (s * SR) as usize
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

fn metric(name: &str, v: f32) {
    println!("METRIC {name} {v:.3}");
}

fn db(v: f32) -> f32 {
    20.0 * v.max(1e-9).log10()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| f64::from(v * v)).sum::<f64>() / x.len().max(1) as f64).sqrt() as f32
}

fn white(seed: &mut u32) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed as f32 / u32::MAX as f32 * 2.0 - 1.0
}

/// A vocal-ish tone: a sawtooth triad on A3 with a 5 Hz vibrato, a soft formant from a one-pole.
fn tone(n: usize) -> Vec<f32> {
    let mut ph = [0.0f32; 3];
    let mut lp = 0.0f32;
    (0..n)
        .map(|i| {
            let vib = 1.0 + 0.006 * (TAU * 5.0 * i as f32 / SR).sin();
            let mut s = 0.0;
            for (p, f) in ph.iter_mut().zip([220.0, 277.18, 329.63]) {
                *p = (*p + f * vib / SR).fract();
                s += 2.0 * *p - 1.0;
            }
            lp += (s - lp) * 0.25;
            0.12 * lp
        })
        .collect()
}

/// The Color FX filter's gain at `hz` with the knob at `knob`, in dB (steady sine, after it settles).
fn color_gain(knob: f64, hz: f32) -> f32 {
    let mut fx = ColorFx::new(f64::from(SR));
    fx.prepare(1.0, knob, 0.5);
    let n = secs(0.25);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        out.push(fx.process([(TAU * hz * i as f32 / SR).sin() * 0.25; 2])[0]);
    }
    db(rms(&out[secs(0.15)..]) / (0.25 * std::f32::consts::FRAC_1_SQRT_2))
}

/// Peak gain along the knob, where it sits, and how far the response has fallen two octaves past it.
fn color_response(name: &str, knob: f64) {
    let freqs: Vec<f32> = (0..64).map(|k| 25.0 * 2f32.powf(k as f32 / 6.4)).filter(|&f| f < 20_000.0).collect();
    let gains: Vec<f32> = freqs.iter().map(|&f| color_gain(knob, f)).collect();
    let (i, &peak) = gains.iter().enumerate().fold((0, &f32::MIN), |m, g| if g.1 > m.1 { g } else { m });
    metric(&format!("{name}.peak_db"), peak);
    metric(&format!("{name}.peak_hz"), freqs[i]);
    let lp = knob < 0.5;
    let far = if lp { freqs[i] * 4.0 } else { freqs[i] / 4.0 };
    if (25.0..20_000.0).contains(&far) {
        metric(&format!("{name}.two_octaves_past_db"), color_gain(knob, far));
    }
}

/// The Color FX knob swept out and back each way over drums with the tone on top.
fn color_sweep() {
    let n = secs(12.0);
    let input: Vec<f32> = drums(n).iter().zip(tone(n)).map(|(d, t)| d + t).collect();
    let mut fx = ColorFx::new(f64::from(SR));
    let mut out = Vec::with_capacity(n);
    for (i, &x) in input.iter().enumerate() {
        if i % 256 == 0 {
            let t = i as f32 / SR;
            let knob = match t {
                t if t < 4.0 => 0.5 - 0.5 * t / 4.0,
                t if t < 6.0 => 0.5 * (t - 4.0) / 2.0,
                t if t < 10.0 => 0.5 + 0.5 * (t - 6.0) / 4.0,
                t => 1.0 - 0.5 * (t - 10.0) / 2.0,
            };
            fx.prepare(1.0, f64::from(knob), 0.5);
        }
        out.push(fx.process([x; 2]));
    }
    write_wav("color_filter_sweep", &out);
    metric("color_sweep.peak", out.iter().fold(0.0f32, |m, f| m.max(f[0].abs())));
}

/// Power spectrum of `x` (Hann window, length a power of two), bins 0..=n/2.
fn power(x: &[f32]) -> Vec<f64> {
    let n = x.len();
    let w = |i: usize| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n as f64).cos();
    let mut re: Vec<f64> = x.iter().enumerate().map(|(i, &v)| f64::from(v) * w(i)).collect();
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

/// White noise through `kind`: per 4096-frame block, the transfer's smoothed magnitude; how deep its deepest notch
/// cuts under the median (200 Hz..8 kHz), averaged over the blocks, and the range the deepest notch moves over.
fn notches(kind: Kind, name: &str, p: &[f32]) {
    let mut inst = instance(kind, p);
    let mut seed = 99u32;
    let n = secs(8.0);
    let x: Vec<f32> = (0..n).map(|_| 0.3 * white(&mut seed)).collect();
    let y: Vec<f32> = x.iter().map(|&v| inst.process([v, v])[0]).collect();
    let (mut depth, mut blocks, mut lo, mut hi) = (0.0f32, 0, f32::MAX, 0.0f32);
    let hz = SR / 4096.0;
    for s in (secs(0.5)..n - 4096).step_by(4096) {
        let (sx, sy) = (power(&x[s..s + 4096]), power(&y[s..s + 4096]));
        let smooth = |v: &[f64], k: usize| v[k - 3..=k + 3].iter().sum::<f64>();
        let band: Vec<(f32, f32)> = (((200.0 / hz) as usize)..((8_000.0 / hz) as usize))
            .map(|k| (k as f32 * hz, (10.0 * (smooth(&sy, k) / smooth(&sx, k)).log10()) as f32))
            .collect();
        let mut sorted: Vec<f32> = band.iter().map(|b| b.1).collect();
        sorted.sort_by(f32::total_cmp);
        let median = sorted[sorted.len() / 2];
        let (f, min) = band.iter().fold((0.0, f32::MAX), |m, b| if b.1 < m.1 { *b } else { m });
        depth += median - min;
        blocks += 1;
        lo = lo.min(f);
        hi = hi.max(f);
    }
    metric(&format!("{name}.notch_depth_db"), depth / blocks as f32);
    metric(&format!("{name}.notch_lowest_hz"), lo);
    metric(&format!("{name}.notch_highest_hz"), hi);
}

fn render(kind: Kind, name: &str, p: &[f32]) {
    let n = secs(8.0);
    for (src, input) in [("drums", drums(n)), ("tone", tone(n))] {
        let mut inst = instance(kind, p);
        let out: Vec<[f32; 2]> = input.iter().map(|&v| inst.process([v, v])).collect();
        write_wav(&format!("{src}_{name}"), &out);
        let l: Vec<f32> = out.iter().map(|f| f[0]).collect();
        metric(&format!("{name}.{src}_level_vs_dry_db"), db(rms(&l[secs(1.0)..])) - db(rms(&input[secs(1.0)..])));
    }
}

/// A held tone through `kind`: the quietest 1 ms against the whole, after it starts (a roll's seams, a gate's
/// closed part), and the largest jump between neighbouring samples against the tone's own (an edge's click).
fn dips(kind: Kind, name: &str, p: &[f32]) -> (f32, f32) {
    let n = secs(4.0);
    let input: Vec<f32> = (0..n).map(|i| 0.3 * (TAU * 330.0 * i as f32 / SR).sin()).collect();
    let mut inst = instance(kind, p);
    let out: Vec<f32> = input.iter().map(|&v| inst.process([v, v])[0]).collect();
    let tail = &out[secs(1.0)..];
    let whole = rms(tail);
    let quietest = tail.chunks(48).map(rms).fold(f32::MAX, f32::min);
    metric(&format!("{name}.quietest_ms_db"), db(quietest) - db(whole));
    let jump = |v: &[f32]| v.windows(3).map(|w| (w[2] - 2.0 * w[1] + w[0]).abs()).fold(0.0f32, f32::max);
    let click = db(jump(tail)) - db(jump(&input));
    metric(&format!("{name}.click_vs_tone_db"), click);
    (db(quietest) - db(whole), click)
}

#[test]
#[ignore = "writes listening renders and prints numbers; run on demand"]
fn fx_sound_mod() {
    for (name, knob) in
        [("color_lp_quarter", 0.375), ("color_lp_deep", 0.1), ("color_hp_quarter", 0.625), ("color_hp_deep", 0.9)]
    {
        color_response(name, knob);
    }
    color_sweep();
    notches(Kind::Phaser, "phaser", &[0.4, 1.0, 0.7, 0.4]);
    notches(Kind::Flanger, "flanger", &[0.4, 1.0, 0.4, 0.8]);
    notches(Kind::Flanger, "flanger_nofb", &[0.4, 1.0, 0.4, 0.0]);
    notches(Kind::Chorus, "chorus", &[0.5, 1.0, 0.7]);
    for (kind, name, p) in [
        (Kind::Phaser, "phaser", &[0.4, 1.0, 0.7, 0.4][..]),
        (Kind::Flanger, "flanger", &[0.4, 1.0, 0.4, 0.8]),
        (Kind::Chorus, "chorus", &[0.5, 1.0, 0.7]),
        (Kind::Gate, "gate", &[0.5, 1.0, 0.5]),
        (Kind::Roll, "roll_16th", &[1.0]),
        (Kind::Roll, "roll_quarter", &[0.5]),
        (Kind::Filter, "filter_lp", &[0.4, 0.6, 0.0]),
        (Kind::Ladder, "ladder", &[0.35, 0.8, 0.5]),
        (Kind::Noise, "noise", &[0.8, 0.5, 0.4]),
        (Kind::Tremolo, "tremolo", &[]),
    ] {
        render(kind, name, p);
    }
    dips(Kind::Roll, "roll_16th", &[1.0]);
    dips(Kind::Roll, "roll_8th", &[0.75]);
    dips(Kind::Gate, "gate", &[0.5, 1.0, 0.5]);
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn the_color_filter_goes_steep_and_sings_as_it_goes_deep() {
    // Knob at 0.1: the low-pass sits near 140 Hz.
    let peak = [100.0, 120.0, 141.0, 165.0, 190.0].map(|f| color_gain(0.1, f)).into_iter().fold(f32::MIN, f32::max);
    assert!((1.5..7.0).contains(&peak), "resonant peak {peak} dB");
    let far = color_gain(0.1, 565.0);
    assert!(far < -30.0, "two octaves past the cutoff only {far} dB");
    // A quarter of the way, no peak to speak of: a clean roll-off.
    assert!(color_gain(0.375, 1_000.0).abs() < 1.0);
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn a_roll_does_not_dip_or_tick_at_its_seams() {
    let (quietest, click) = dips(Kind::Roll, "roll_16th", &[1.0]);
    assert!(quietest > -10.0 && click < 4.0, "roll seam: quietest {quietest} dB, click {click} dB");
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn a_gates_edges_do_not_tick() {
    let (_, click) = dips(Kind::Gate, "gate", &[0.5, 1.0, 0.5]);
    assert!(click < 4.0, "gate edge {click} dB over the tone");
}
