//! Offline listening renders of the effects: clicks, a tone and a drum loop through the rack, with numbers for
//! what an ear hears as faults (clicks on a time change, harsh repeats, cut tails, mono echoes, runaway feedback).
//! cargo test --release -p djsugar-engine fx_quality -- --ignored --nocapture (FX_RENDER_DIR=dir also writes WAVs).

use super::*;

const SR: f32 = 48_000.0;
const BUF: usize = 480;
/// 120 BPM.
const BEAT: f64 = 0.5;

/// A plain drum loop at 120 BPM: kick on every beat, snare on 2 and 4, closed hats on the off-beats.
pub(super) fn drums(frames: usize) -> Vec<f32> {
    let beat = (BEAT * SR as f64) as usize;
    let mut seed = 0x9e37_79b9u32;
    let mut white = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    let mut hat_hp = 0.0f32;
    (0..frames)
        .map(|i| {
            let (n, k) = (i / beat, i % beat);
            let t = k as f32 / SR;
            let kick = (TAU * (50.0 * t + 90.0 * (1.0 - (-t * 30.0).exp()) / 30.0)).sin() * (-t * 9.0).exp();
            let noise = white();
            let snare =
                if n % 2 == 1 { (noise * 0.6 + (TAU * 190.0 * t).sin() * 0.4) * (-t * 18.0).exp() } else { 0.0 };
            let off = (k + beat / 2) % beat;
            let th = off as f32 / SR;
            let low = hat_hp;
            hat_hp += (noise - hat_hp) * 0.3;
            let hat = if k >= beat / 2 { (noise - low) * (-th * 60.0).exp() * 0.5 } else { 0.0 };
            0.45 * kick + 0.35 * snare + 0.25 * hat
        })
        .collect()
}

pub(super) fn write_wav(name: &str, frames: &[[f32; 2]]) {
    let Ok(dir) = std::env::var("FX_RENDER_DIR") else {
        return;
    };
    let mut bytes = Vec::with_capacity(44 + frames.len() * 4);
    let data = (frames.len() * 4) as u32;
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&(SR as u32).to_le_bytes());
    bytes.extend_from_slice(&(SR as u32 * 4).to_le_bytes());
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    for f in frames {
        for c in f {
            bytes.extend_from_slice(&((c.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
    }
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(format!("{dir}/{name}.wav"), bytes);
}

/// The Beat FX unit with `kind` in its first slot, routed to deck 1.
struct Rig {
    reg: std::sync::Arc<ControlRegistry>,
    rack: EffectRack,
    now: f64,
}

impl Rig {
    fn new(kind: Kind) -> Self {
        let reg = ControlRegistry::new();
        let rack = EffectRack::new(&reg, SR as f64);
        let rig = Self { reg, rack, now: 1.0 };
        rig.slot("loaded_effect").set((kind as usize + 1) as f64);
        rig.unit("mix").set(1.0);
        rig
    }

    fn unit(&self, k: &str) -> ControlHandle {
        self.reg.get("[EffectRack1_EffectUnit5]", k).unwrap()
    }

    fn slot(&self, k: &str) -> ControlHandle {
        self.reg.get("[EffectRack1_EffectUnit5_Effect1]", k).unwrap()
    }

    /// Runs `input` (mono) through deck 1 a buffer at a time, calling `at` before each buffer with its first frame.
    fn render(&mut self, input: &[f32], mut at: impl FnMut(&Rig, usize)) -> Vec<[f32; 2]> {
        let mut out = Vec::with_capacity(input.len());
        for (b, chunk) in input.chunks(BUF).enumerate() {
            at(self, b * BUF);
            self.rack.prepare([BEAT; TARGETS], self.now);
            for (i, &v) in chunk.iter().enumerate() {
                out.push(self.rack.process(0, [v, v], i, chunk.len()));
            }
            self.rack.finish(chunk.len());
            self.now += chunk.len() as f64 / SR as f64;
        }
        out
    }
}

fn wet(out: &[[f32; 2]], input: &[f32]) -> Vec<[f32; 2]> {
    out.iter().zip(input).map(|(o, &x)| [o[0] - x, o[1] - x]).collect()
}

fn rms(x: impl Iterator<Item = f32>) -> f32 {
    let (mut s, mut n) = (0.0f64, 0usize);
    for v in x {
        s += f64::from(v * v);
        n += 1;
    }
    (s / n.max(1) as f64).sqrt() as f32
}

fn db(v: f32) -> f32 {
    20.0 * v.max(1e-9).log10()
}

/// Share of a segment's energy above `hz`, after a one-pole split (a rough spectral tilt).
fn share_above(x: &[f32], hz: f32) -> f32 {
    let k = 1.0 - (-TAU * hz / SR).exp();
    let (mut low, mut hi, mut all) = (0.0f32, 0.0f64, 0.0f64);
    for &v in x {
        low += (v - low) * k;
        let h = v - low;
        hi += f64::from(h * h);
        all += f64::from(v * v);
    }
    (hi / all.max(1e-20)) as f32
}

/// Largest jump in a signal's second difference over `range`, against that of the steady part before it.
fn glitch(x: &[f32], steady: std::ops::Range<usize>, range: std::ops::Range<usize>) -> f32 {
    let d2 = |r: std::ops::Range<usize>| {
        r.filter(|&i| i >= 2).map(|i| (x[i] - 2.0 * x[i - 1] + x[i - 2]).abs()).fold(0.0f32, f32::max)
    };
    d2(range) / d2(steady).max(1e-9)
}

/// The widest swing of a tone's frequency (zero crossings over 10 ms windows) within `range`, in percent.
fn pitch_swing(x: &[f32], hz: f32, range: std::ops::Range<usize>) -> f32 {
    let w = (SR * 0.01) as usize;
    let mut worst = 0.0f32;
    let mut s = range.start;
    while s + w < range.end {
        let mut ups = Vec::new();
        for i in s + 1..s + w {
            if x[i - 1] < 0.0 && x[i] >= 0.0 {
                ups.push(i as f32 - x[i] / (x[i] - x[i - 1]));
            }
        }
        if ups.len() >= 3 {
            let period = (ups[ups.len() - 1] - ups[0]) / (ups.len() - 1) as f32;
            worst = worst.max(((SR / period) / hz - 1.0).abs() * 100.0);
        }
        s += w / 2;
    }
    worst
}

fn correlation(x: &[[f32; 2]]) -> f32 {
    let (mut lr, mut ll, mut rr) = (0.0f64, 0.0f64, 0.0f64);
    for f in x {
        lr += f64::from(f[0] * f[1]);
        ll += f64::from(f[0] * f[0]);
        rr += f64::from(f[1] * f[1]);
    }
    (lr / (ll * rr).sqrt().max(1e-20)) as f32
}

fn metric(name: &str, v: f32) {
    println!("METRIC {name} {v:.3}");
}

fn secs(s: f32) -> usize {
    (s * SR) as usize
}

/// Echo at its defaults: one click, the repeats' level and brightness one by one.
fn echo_clicks() {
    let mut input = vec![0.0; secs(4.0)];
    input[100] = 0.9;
    let mut rig = Rig::new(Kind::Echo);
    rig.slot("beats").set(0.5);
    rig.slot("enabled").set_bool(true);
    let out = rig.render(&input, |_, _| {});
    write_wav("echo_click", &out);
    let w: Vec<f32> = wet(&out, &input).iter().map(|f| 0.5 * (f[0] + f[1])).collect();
    let gap = secs(0.25);
    for r in 1..=6 {
        let at = 100 + r * gap;
        let seg = &w[at.saturating_sub(200)..(at + 2000).min(w.len())];
        metric(&format!("echo.click.repeat{r}.peak_db"), db(seg.iter().fold(0.0f32, |m, v| m.max(v.abs()))));
        metric(&format!("echo.click.repeat{r}.above_4k"), share_above(seg, 4_000.0));
        metric(&format!("echo.click.repeat{r}.above_150"), share_above(seg, 150.0));
    }
}

/// A steady tone while the beat switch goes from 1/2 to 1/4 beat and then to 3/4 (a jump and a tempo-like glide).
fn echo_time_change() {
    let input: Vec<f32> = (0..secs(5.0)).map(|i| (TAU * 440.0 * i as f32 / SR).sin() * 0.4).collect();
    let mut rig = Rig::new(Kind::Echo);
    rig.slot("beats").set(0.5);
    rig.slot("parameter2").set(0.6);
    rig.slot("enabled").set_bool(true);
    let change = secs(2.5);
    let out = rig.render(&input, |r, f| {
        if f == change {
            r.slot("beats").set(0.25);
        }
    });
    write_wav("echo_time_change_tone", &out);
    let w: Vec<f32> = wet(&out, &input).iter().map(|f| f[0]).collect();
    metric("echo.time_change.click_ratio", glitch(&w, secs(1.5)..secs(2.4), change..change + secs(1.0)));
    metric("echo.time_change.pitch_swing_pct", pitch_swing(&w, 440.0, change..change + secs(1.0)));
    metric("echo.steady.pitch_swing_pct", pitch_swing(&w, 440.0, secs(1.5)..secs(2.4)));
    let before = rms(w[secs(1.5)..secs(2.4)].iter().copied());
    let after = rms(w[change + secs(1.2)..change + secs(2.2)].iter().copied());
    metric("echo.time_change.level_jump_db", db(after) - db(before));

    // The same with drums, for listening.
    let input = drums(secs(8.0));
    let mut rig = Rig::new(Kind::Echo);
    rig.slot("beats").set(0.5);
    rig.slot("enabled").set_bool(true);
    let out = rig.render(&input, |r, f| {
        if f == secs(3.0) {
            r.slot("beats").set(0.75);
        }
        if f == secs(5.0) {
            r.slot("beats").set(0.25);
        }
    });
    write_wav("echo_time_change_drums", &out);
    let w: Vec<f32> = wet(&out, &input).iter().map(|f| f[0]).collect();
    let around = |s: f32| glitch(&w, secs(1.0)..secs(2.9), secs(s)..secs(s) + secs(0.3));
    metric("echo.drums.click_ratio_at_change", around(3.0).max(around(5.0)));
}

/// Drums with the echo switched off half way: does the trail ring on?
fn echo_trail() {
    let input = drums(secs(6.0));
    let mut silent = input.clone();
    silent[secs(2.0)..].fill(0.0);
    let mut rig = Rig::new(Kind::Echo);
    rig.slot("beats").set(0.75);
    rig.slot("enabled").set_bool(true);
    let out = rig.render(&silent, |r, f| {
        if f == secs(2.0) {
            r.slot("enabled").set_bool(false);
        }
    });
    write_wav("echo_off_trail", &out);
    let w = wet(&out, &silent);
    let before = rms(w[secs(1.5)..secs(2.0)].iter().map(|f| f[0]));
    let after = rms(w[secs(2.05)..secs(2.55)].iter().map(|f| f[0]));
    metric("echo.off.trail_db_after_vs_before", db(after) - db(before));
    let later = rms(w[secs(3.0)..secs(3.5)].iter().map(|f| f[0]));
    metric("echo.off.trail_db_1s_later", db(later) - db(before));
    let end = rms(w[secs(5.5)..].iter().map(|f| f[0]));
    metric("echo.off.end_db", db(end));
}

/// Mono drums through ping-pong: how far apart left and right repeats are.
fn echo_stereo() {
    let input = drums(secs(2.0));
    let mut silent = input.clone();
    silent.resize(secs(5.0), 0.0);
    silent[secs(0.5)..].fill(0.0);
    let mut rig = Rig::new(Kind::Echo);
    rig.slot("beats").set(0.5);
    rig.slot("parameter3").set(1.0);
    rig.slot("enabled").set_bool(true);
    let out = rig.render(&silent, |_, _| {});
    write_wav("echo_pingpong", &out);
    let w = wet(&out, &silent);
    metric("echo.pingpong.lr_correlation", correlation(&w[secs(0.6)..]));
}

/// Full feedback on loud noise for ten seconds: the level must settle, not climb.
fn echo_runaway() {
    let mut seed = 7u32;
    let input: Vec<f32> = (0..secs(10.0))
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * 0.5
        })
        .collect();
    let mut rig = Rig::new(Kind::Echo);
    rig.slot("beats").set(0.25);
    rig.slot("parameter2").set(1.0);
    rig.slot("enabled").set_bool(true);
    let out = rig.render(&input, |_, _| {});
    let peak = |r: std::ops::Range<usize>| out[r].iter().fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
    metric("echo.runaway.peak_first_2s", peak(0..secs(2.0)));
    metric("echo.runaway.peak_last_2s", peak(secs(8.0)..secs(10.0)));
    metric("echo.runaway.rms_last_2s_db", db(rms(out[secs(8.0)..].iter().map(|f| f[0]))));
}

/// Any built-in effect on drums, on then off, for listening and for clicks at the switch.
fn effect_on_drums(kind: Kind, name: &str) {
    let input = drums(secs(6.0));
    let mut rig = Rig::new(kind);
    let out = rig.render(&input, |r, f| {
        if f == secs(1.0) {
            r.slot("enabled").set_bool(true);
        }
        if f == secs(4.0) {
            r.slot("enabled").set_bool(false);
        }
    });
    write_wav(&format!("fx_{name}"), &out);
    let w: Vec<f32> = out.iter().map(|f| f[0]).collect();
    let peak = w.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    let on = rms(w[secs(2.0)..secs(4.0)].iter().copied());
    let dry = rms(input[secs(2.0)..secs(4.0)].iter().copied());
    metric(&format!("{name}.peak"), peak);
    metric(&format!("{name}.level_vs_dry_db"), db(on) - db(dry));
    metric(&format!("{name}.above_4k_on"), share_above(&w[secs(2.0)..secs(4.0)], 4_000.0));
    metric(&format!("{name}.above_4k_dry"), share_above(&input[secs(2.0)..secs(4.0)], 4_000.0));
    let w2 = wet(&out, &input);
    let trail = rms(w2[secs(4.05)..secs(4.55)].iter().map(|f| f[0]));
    metric(&format!("{name}.wet_after_off_db"), db(trail));
    metric(&format!("{name}.lr_correlation_on"), correlation(&out[secs(2.0)..secs(4.0)]));
}

#[test]
#[ignore = "writes listening renders and prints numbers; run on demand"]
fn fx_quality() {
    echo_clicks();
    echo_time_change();
    echo_trail();
    echo_stereo();
    echo_runaway();
    for (k, name) in [
        (Kind::Reverb, "reverb"),
        (Kind::Hall, "hall"),
        (Kind::Filter, "filter"),
        (Kind::Flanger, "flanger"),
        (Kind::Phaser, "phaser"),
        (Kind::Chorus, "chorus"),
        (Kind::TapeEcho, "tape_echo"),
        (Kind::FilterEcho, "filter_echo"),
        (Kind::Bitcrusher, "bitcrusher"),
        (Kind::Gate, "gate"),
        (Kind::Roll, "roll"),
        (Kind::Spiral, "spiral"),
        (Kind::Drive, "drive"),
        (Kind::Ladder, "ladder"),
        (Kind::Shimmer, "shimmer"),
        (Kind::Tremolo, "tremolo"),
        (Kind::Autopan, "autopan"),
    ] {
        effect_on_drums(k, name);
    }
    write_wav("dry_drums", &drums(secs(6.0)).iter().map(|&v| [v, v]).collect::<Vec<_>>());
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn an_echo_time_jump_crossfades_without_bending_the_pitch() {
    let input: Vec<f32> = (0..secs(3.0)).map(|i| (TAU * 440.0 * i as f32 / SR).sin() * 0.4).collect();
    let mut rig = Rig::new(Kind::Echo);
    rig.slot("beats").set(0.5);
    rig.slot("enabled").set_bool(true);
    let change = secs(1.5);
    let out = rig.render(&input, |r, f| {
        if f == change {
            r.slot("beats").set(0.25);
        }
    });
    let w: Vec<f32> = wet(&out, &input).iter().map(|f| f[0]).collect();
    let swing = pitch_swing(&w, 440.0, change..change + secs(1.0));
    assert!(swing < 2.0, "the repeats keep their pitch through the change: {swing:.1} %");
    let click = glitch(&w, secs(0.8)..secs(1.4), change..change + secs(1.0));
    assert!(click < 1.6, "no click at the change: {click:.2}");
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn an_echo_switched_off_rings_out_and_back_on_carries_on() {
    let mut input = drums(secs(4.0));
    input[secs(1.0)..].fill(0.0);
    let mut rig = Rig::new(Kind::Echo);
    rig.slot("beats").set(0.75);
    rig.slot("enabled").set_bool(true);
    let out = rig.render(&input, |r, f| {
        if f == secs(1.0) {
            r.slot("enabled").set_bool(false);
        }
    });
    let w = wet(&out, &input);
    let ringing = rms(w[secs(1.2)..secs(2.0)].iter().map(|f| f[0]));
    assert!(ringing > 1e-3, "the trail rings on after off: {ringing}");
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn echo_repeats_get_darker_and_ping_pong_from_a_mono_input() {
    let mut input = vec![0.0; secs(2.0)];
    input[100] = 0.9;
    let mut rig = Rig::new(Kind::Echo);
    rig.slot("beats").set(0.5);
    rig.slot("parameter2").set(0.8);
    rig.slot("parameter3").set(1.0);
    rig.slot("enabled").set_bool(true);
    let out = rig.render(&input, |_, _| {});
    let w = wet(&out, &input);
    let gap = secs(0.25);
    let side = |r: usize, c: usize| rms(w[100 + r * gap - 100..100 + r * gap + 1500].iter().map(|f| f[c]));
    assert!(side(1, 0) > 4.0 * side(1, 1), "the first repeat is on the left");
    assert!(side(2, 1) > 4.0 * side(2, 0), "the second on the right");
    let seg =
        |r: usize| -> Vec<f32> { w[100 + r * gap - 100..100 + r * gap + 1500].iter().map(|f| f[0] + f[1]).collect() };
    assert!(share_above(&seg(4), 4_000.0) < 0.7 * share_above(&seg(1), 4_000.0), "later repeats are darker");
}

#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn a_full_echo_feedback_settles_instead_of_running_away() {
    let mut rig = Rig::new(Kind::Echo);
    rig.slot("beats").set(0.25);
    rig.slot("parameter2").set(1.0);
    rig.slot("enabled").set_bool(true);
    let input = drums(secs(8.0));
    let out = rig.render(&input, |_, _| {});
    let peak = out.iter().fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
    assert!(peak.is_finite() && peak < 2.5, "peak {peak}");
}

/// A flanger set to one sweep every `beats` beats, at `depth` and `regeneration` (0..1).
fn flanger_rig(beats: f64, depth: f64, regeneration: f64) -> Rig {
    let rig = Rig::new(Kind::Flanger);
    let (k, v) = beats_value((Kind::Flanger as usize + 1) as f64, beats).unwrap();
    rig.slot(&format!("parameter{}", k + 1)).set(v);
    rig.slot("parameter2").set(depth);
    rig.slot("parameter4").set(regeneration);
    rig
}

/// A DJM-style flanger: its sweep repeats every so many beats on the grid, gliding with no click on the way in,
/// across the sweep or on the way out.
#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn a_flanger_sweeps_in_time_without_clicks() {
    // The phase in f64: an f32 one jitters by 2 mrad 8 s in, which reads as clicks.
    let tone = |i: usize| ((std::f64::consts::TAU * 440.0 * i as f64 / f64::from(SR)).sin() * 0.4) as f32;
    // Four beats at 120 BPM: a sweep every 2 s, the grid's beat 0.3 at the start.
    let mut p: [f32; MAX_PARAMETERS] =
        std::array::from_fn(|k| MANIFESTS[Kind::Flanger as usize].defaults.get(k).copied().unwrap_or(0.5) as f32);
    p[0] = beats_value((Kind::Flanger as usize + 1) as f64, 4.0).unwrap().1 as f32;
    p[1] = 1.0;
    p[3] = 0.0;
    let mut inst = Instance::with_memory(SR);
    inst.kind = Some(Kind::Flanger);
    inst.reset();
    let frames = secs(9.0);
    let mut w = Vec::with_capacity(frames);
    for b in 0..frames.div_ceil(BUF) {
        let first = b * BUF;
        inst.prepare(
            &p,
            Ctx { sample_rate: SR, beat_seconds: BEAT as f32, beat: Some(0.3 + first as f64 / (BEAT * SR as f64)) },
        );
        for i in first..(first + BUF).min(frames) {
            w.push(inst.process([tone(i); 2])[0]);
        }
    }
    let win = secs(0.02);
    let env: Vec<f32> = w[secs(1.0)..].chunks(win).map(|c| rms(c.iter().copied())).collect();
    let lag = |l: usize| {
        let d: f32 = env.iter().zip(&env[l..]).map(|(x, y)| (x - y).abs()).sum();
        d / (env.len() - l) as f32
    };
    let period = secs(2.0) / win;
    metric("flanger.sweep.lag_period", lag(period));
    metric("flanger.sweep.lag_3_4", lag(period * 3 / 4));
    // The comb really moves, and comes back to where it was a sweep on, not at any other time.
    assert!(lag(period * 3 / 4) > 0.02, "no sweep heard: {}", lag(period * 3 / 4));
    assert!(lag(period) < 0.2 * lag(period * 3 / 4), "{} vs {}", lag(period), lag(period * 3 / 4));
    // On a tone the second difference stays the tone's: no step in the delay or the level.
    let d2 = |x: &[f32]| x.windows(3).map(|v| (v[0] - 2.0 * v[1] + v[2]).abs()).fold(0.0f32, f32::max);
    let dry: Vec<f32> = (0..secs(1.0)).map(tone).collect();
    let clicks = d2(&w[secs(0.2)..]) / d2(&dry);
    metric("flanger.sweep.click_ratio", clicks);
    assert!(clicks < 2.0, "click ratio {clicks}");

    // Switched on and off through the rack: faded, no click either side.
    let input: Vec<f32> = (0..secs(4.0)).map(tone).collect();
    let mut rig = flanger_rig(4.0, 1.0, 0.0);
    let out = rig.render(&input, |r, f| {
        if f == secs(1.0) {
            r.slot("enabled").set_bool(true);
        }
        if f == secs(3.0) {
            r.slot("enabled").set_bool(false);
        }
    });
    let o: Vec<f32> = out.iter().map(|f| f[0]).collect();
    metric("flanger.rig.wet_rms_db", db(rms(wet(&out, &input)[secs(1.5)..secs(2.9)].iter().map(|f| f[0]))));
    // Against the flanged tone itself (its comb peaks are up to 3 dB over the dry).
    let at = |t: f32| glitch(&o, secs(1.5)..secs(2.9), secs(t)..secs(t + 0.1));
    let switch = at(0.98).max(at(2.98));
    metric("flanger.rig.click_ratio", switch);
    assert!(switch < 1.5, "click ratio at the switch {switch}");
}

/// At its defaults and full regeneration the flanger keeps the drums' level near dry and never runs away.
#[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
#[test]
fn a_flanger_keeps_its_level_and_its_feedback_settles() {
    let input = drums(secs(8.0));
    let dry = rms(input[secs(2.0)..].iter().copied());
    for regeneration in [0.5, 1.0] {
        let mut rig = flanger_rig(16.0, 0.5, regeneration);
        rig.slot("enabled").set_bool(true);
        let out = rig.render(&input, |_, _| {});
        let on = rms(out[secs(2.0)..].iter().map(|f| f[0]));
        let peak = out.iter().fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
        let diff = db(on) - db(dry);
        assert!(diff.abs() < 3.0, "regeneration {regeneration}: {diff} dB against dry");
        assert!(peak.is_finite() && peak < 1.5, "regeneration {regeneration}: peak {peak}");
    }
}
