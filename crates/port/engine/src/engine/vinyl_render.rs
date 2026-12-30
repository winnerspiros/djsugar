//! Scripted turntable gestures rendered through the whole engine and measured: energy outside the band the record's
//! speed allows (aliasing, images, zipper and clicks), and how long brakes, backspins and starts take against an
//! SL-1200's numbers. Ignored by default; in release, writing WAVs to `VINYL_OUT` when set:
//! cargo test --release -p djsugar-engine vinyl_render -- --ignored --nocapture

use super::*;
use crate::loader::prepare;
use crate::synth;

const SR: f64 = 48_000.0;
const SRC: u32 = 44_100;
const BLOCK: usize = 256;
/// The hand's speed reaches the engine this often, as a phone's touch frames do.
const TOUCH_HZ: f64 = 60.0;
const FFT: usize = 2048;
const HOP: usize = 512;

/// A track of `seconds` of `audio(t)`, at a CD's rate under a 48 kHz output.
fn track(seconds: f64, audio: impl Fn(f64) -> f32) -> Arc<Track> {
    let mut t = (*synth::sample_library()[0]).clone();
    t.duration = seconds;
    let mut t = prepare(&t).unwrap();
    let frames = (0..(f64::from(SRC) * seconds) as usize).map(|i| [audio(i as f64 / f64::from(SRC)); 2]).collect();
    t.audio = Some(Arc::new(Audio::from_frames(SRC, frames)));
    Arc::new(t)
}

/// Noise flat from `low` to `high` Hz: a comb of sines 25 Hz apart at random phases.
fn noise(low: f64, high: f64) -> impl Fn(f64) -> f32 {
    let mut seed = 0x2545_f491u32;
    let lines: Vec<(f64, f64)> = (0..((high - low) / 25.0) as usize)
        .map(|k| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (low + 25.0 * k as f64, f64::from(seed) / f64::from(u32::MAX) * std::f64::consts::TAU)
        })
        .collect();
    let n = lines.len() as f64;
    move |t| {
        let s: f64 = lines.iter().map(|(hz, p)| (std::f64::consts::TAU * hz * t + p).sin()).sum();
        (s / n.sqrt() * 0.25) as f32
    }
}

/// What a gesture asks of the deck at `t` seconds: a hand's speed, or none for the deck's own.
type Hand = Box<dyn Fn(f64) -> Option<f64>>;
/// What a take does to the controls as it starts.
type Start<'a> = &'a dyn Fn(&ControlRegistry);

struct Take {
    out: Vec<f32>,
    /// The deck's speed each block, from its position, in times normal.
    speed: Vec<f64>,
}

/// Plays `seconds` of `hand` on deck one from the middle of `t`, with `start` run on the controls first.
fn take(t: Arc<Track>, seconds: f64, play: bool, start: &dyn Fn(&ControlRegistry), hand: &Hand) -> Take {
    let reg = ControlRegistry::new();
    let (engine, mut input) = Engine::new(&reg, SR);
    crate::kits::coming(SR).wait();
    let mut engine = Box::new(engine);
    for (key, value) in [("gain", 1.0), ("headGain", 1.0), ("headMix", 0.0)] {
        reg.get("[Master]", key).unwrap().set(value);
    }
    reg.get("[ReplayGain]", "ReplayGainEnabled").unwrap().set(0.0);
    let len = t.audio.as_ref().unwrap().len() as f64;
    input.send(Command::Load { deck: 0, track: t }).ok().unwrap();
    let c = |k: &str| reg.get("[Channel1]", k).unwrap();
    let mut buf = vec![0.0f32; BLOCK * 2];
    for _ in 0..8 {
        engine.process(&mut buf, 2);
    }
    c("quantize").set(0.0);
    c("playposition").set(0.5);
    c("play").set_bool(play);
    for _ in 0..40 {
        engine.process(&mut buf, 2);
    }
    start(&reg);
    let (mut out, mut speed) = (Vec::new(), Vec::new());
    let mut last = c("playposition").get() * len;
    let (mut next_touch, mut held) = (0.0, false);
    for b in 0..(seconds * SR / BLOCK as f64) as usize {
        let at = b as f64 * BLOCK as f64 / SR;
        if at >= next_touch {
            next_touch += 1.0 / TOUCH_HZ;
            match hand(at) {
                Some(v) => {
                    c("scratch2").set(v);
                    c("scratch2_enable").set_bool(true);
                    held = true;
                }
                None if held => {
                    c("scratch2_enable").set_bool(false);
                    held = false;
                }
                None => {}
            }
        }
        engine.process(&mut buf, 2);
        out.extend(buf.chunks(2).map(|f| f[0]));
        let now = c("playposition").get() * len;
        speed.push((now - last) / (BLOCK as f64 * f64::from(SRC) / SR));
        last = now;
    }
    Take { out, speed }
}

/// An in-place radix-2 FFT of `re`, `im`.
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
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
        let w = -std::f64::consts::TAU / len as f64;
        for s in (0..n).step_by(len) {
            for k in 0..len / 2 {
                let (wr, wi) = ((w * k as f64).cos(), (w * k as f64).sin());
                let (a, b) = (s + k, s + k + len / 2);
                let (tr, ti) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                (re[b], im[b]) = (re[a] - tr, im[a] - ti);
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
}

/// Windowed power spectra of `out`, each with the slowest and fastest speed under it.
fn spectra(take: &Take) -> Vec<(f64, f64, Vec<f64>)> {
    let hann: Vec<f64> = (0..FFT).map(|i| 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / FFT as f64).cos()).collect();
    (0..take.out.len().saturating_sub(FFT) / HOP)
        .map(|w| {
            let start = w * HOP;
            let (b0, b1) = (start / BLOCK, ((start + FFT) / BLOCK + 1).min(take.speed.len()));
            let under = &take.speed[b0.saturating_sub(1)..b1];
            let slowest = under.iter().fold(f64::MAX, |m, v| m.min(v.abs()));
            let fastest = under.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            let mut re: Vec<f64> = (0..FFT).map(|i| f64::from(take.out[start + i]) * hann[i]).collect();
            let mut im = vec![0.0; FFT];
            fft(&mut re, &mut im);
            (slowest, fastest, (0..FFT / 2).map(|k| re[k] * re[k] + im[k] * im[k]).collect())
        })
        .collect()
}

/// Energy outside the band a speed lets content from `low` to `high` Hz reach, against `reference`'s at normal
/// speed, in dB: all of it and the worst window. Under `floor` Hz counts as inside.
fn out_of_band(take: &Take, reference: &Take, (low, high): (f64, f64), floor: f64) -> (f64, f64) {
    let per_window = {
        let s = spectra(reference);
        s.iter().map(|(_, _, p)| p.iter().sum::<f64>()).sum::<f64>() / s.len() as f64
    };
    let bin = SR / FFT as f64;
    let (mut total, mut worst, mut n, mut at) = (0.0, f64::NEG_INFINITY, 0.0, 0);
    for (w, (slowest, fastest, p)) in spectra(take).into_iter().enumerate() {
        let (lo, hi) = (low * slowest * 0.9 - 2.0 * bin, (high * fastest * 1.1).max(floor) + 2.0 * bin);
        let out: f64 = p
            .iter()
            .enumerate()
            .filter(|&(k, _)| k as f64 * bin > floor && (k as f64 * bin) < lo || k as f64 * bin > hi)
            .map(|(_, e)| e)
            .sum();
        total += out;
        n += 1.0;
        let db = 10.0 * (out / per_window).max(1e-30).log10();
        if db > worst {
            (worst, at) = (db, w);
        }
    }
    if std::env::var_os("VINYL_WHERE").is_some() {
        eprintln!("  worst window at {:.3} s", (at * HOP) as f64 / SR);
    }
    (10.0 * (total / n / per_window).max(1e-30).log10(), worst)
}

/// The loudest tone of a steady take and its level against `reference`'s, in Hz and dB.
fn tone(take: &Take, reference: &Take) -> (f64, f64) {
    let peak = |t: &Take| {
        let s = spectra(t);
        let (_, _, p) = &s[s.len() / 2];
        let k = (2..p.len() - 1).max_by(|&a, &b| p[a].total_cmp(&p[b])).unwrap();
        let (a, b, c) = (p[k - 1].ln(), p[k].ln(), p[k + 1].ln());
        ((k as f64 + 0.5 * (a - c) / (a - 2.0 * b + c)) * SR / FFT as f64, p[k - 1] + p[k] + p[k + 1])
    };
    let ((hz, e), (_, e0)) = (peak(take), peak(reference));
    (hz, 10.0 * (e / e0).log10())
}

/// Seconds from the take's start until its speed first passes `to` (rising when `up`), or none.
fn reaches(take: &Take, to: f64, up: bool) -> Option<f64> {
    let i = take.speed.iter().position(|&v| if up { v >= to } else { v <= to })?;
    Some((i + 1) as f64 * BLOCK as f64 / SR)
}

fn write_wav(name: &str, out: &[f32]) {
    let Some(dir) = std::env::var_os("VINYL_OUT") else { return };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut w = Vec::with_capacity(44 + out.len() * 2);
    let data = (out.len() * 2) as u32;
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&(SR as u32).to_le_bytes());
    w.extend_from_slice(&(SR as u32 * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    for s in out {
        w.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(dir.join(format!("{name}.wav")), w).unwrap();
}

/// A hand moving the record at `peak` times normal speed, back and forth `hz` times a second.
fn strokes(peak: f64, hz: f64) -> Hand {
    Box::new(move |t| Some(peak * (std::f64::consts::TAU * hz * t).sin()))
}

#[test]
#[ignore = "renders and measures turntable gestures: run by hand in release"]
fn vinyl_render() {
    let none = |_: &ControlRegistry| {};
    let free: Hand = Box::new(|_| None);
    let high = track(12.0, noise(12_000.0, 16_000.0));
    let low = track(40.0, |t| (std::f64::consts::TAU * 220.0 * t).sin() as f32 * 0.5);
    let (high_ref, low_ref) = (take(high.clone(), 1.0, true, &none, &free), take(low.clone(), 1.0, true, &none, &free));
    for v in [0.1f64, 0.25, 0.5, -1.0, 2.0, 5.0] {
        let s = take(low.clone(), 1.0, false, &none, &(Box::new(move |_| Some(v)) as Hand));
        let (hz, db) = tone(&s, &low_ref);
        println!("steady {v:5}x  220 Hz plays at {hz:8.2} Hz (wanted {:7.2}), level {db:6.1} dB", 220.0 * v.abs());
        write_wav(&format!("steady_{v}x"), &s.out);
    }
    let gestures: [(&str, f64, Hand); 4] = [
        ("baby_2hz", 2.0, strokes(3.0, 2.0)),
        ("chirp_fast", 1.5, strokes(7.0, 4.0)),
        ("slow_drag", 4.0, strokes(0.4, 0.5)),
        ("hold_and_release", 2.0, Box::new(|t| (t < 0.5).then_some(0.0))),
    ];
    for (name, seconds, hand) in &gestures {
        let play = *name == "hold_and_release";
        let n = take(high.clone(), *seconds, play, &none, hand);
        let s = take(low.clone(), *seconds, play, &none, hand);
        let (alias, alias_worst) = out_of_band(&n, &high_ref, (12_000.0, 16_000.0), 0.0);
        let (click, click_worst) = out_of_band(&s, &low_ref, (0.0, 220.0), 600.0);
        println!(
            "{name:18} alias/images {alias:6.1} dB (worst window {alias_worst:6.1})  clicks/zipper {click:6.1} dB (worst {click_worst:6.1})"
        );
        write_wav(&format!("{name}_noise"), &n.out);
        write_wav(&format!("{name}_tone"), &s.out);
        if play {
            let at = |v: f64| reaches(&s, v, true).map(|t| t - 0.5);
            println!("{:18} let go: 50% speed at {:.3?} s, 99% at {:.3?} s", "", at(0.5), at(0.99));
        }
    }
    // The same gestures on music, to listen to.
    let mut song = (*synth::sample_library()[0]).clone();
    song.duration = 40.0;
    let song = Arc::new(prepare(&song).unwrap());
    let set = |key: &'static str| move |r: &ControlRegistry| r.get("[Channel1]", key).unwrap().set(1.0);
    let (spin, brake) = (set("spinback"), set("brake"));
    let music: [(&str, bool, Start<'_>, Hand); 4] = [
        ("music_baby_2hz", false, &none, strokes(3.0, 2.0)),
        ("music_hold_and_release", true, &none, Box::new(|t| (t < 1.0).then_some(0.0))),
        ("music_backspin", true, &spin, Box::new(|_| None)),
        ("music_brake", true, &brake, Box::new(|_| None)),
    ];
    for (name, play, start, hand) in &music {
        write_wav(name, &take(song.clone(), 3.0, *play, *start, hand).out);
    }
    // The record's own sound, on for this take alone: playing, then scratched over its pops.
    crate::surface::set_vinyl_sound(true);
    let quiet = track(12.0, |_| 0.0);
    let s = take(
        quiet,
        4.0,
        true,
        &none,
        &(Box::new(|t: f64| (t > 2.0).then(|| 3.0 * (std::f64::consts::TAU * 2.0 * t).sin())) as Hand),
    );
    crate::surface::set_vinyl_sound(false);
    let rms = |x: &[f32]| 20.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt().log10();
    let peak = |x: &[f32]| 20.0 * x.iter().fold(0.0f32, |m, v| m.max(v.abs())).log10();
    let half = s.out.len() / 2;
    println!(
        "record sound       playing {:.1} dBFS rms, {:.1} peak; scratched {:.1} rms",
        rms(&s.out[SR as usize / 2..half]),
        peak(&s.out[..half]),
        rms(&s.out[half..])
    );
    write_wav("record_sound", &s.out);
    let ramps: [(&str, &str, bool); 3] =
        [("brake", "brake", true), ("backspin", "spinback", true), ("spin_up", "softstart", false)];
    for (name, key, play) in ramps {
        let set = move |r: &ControlRegistry| r.get("[Channel1]", key).unwrap().set(1.0);
        let s = take(low.clone(), 4.0, play, &set, &free);
        let times: Vec<String> = match name {
            "spin_up" => [0.5, 0.9, 0.99].iter().map(|&v| format!("{v}x at {:.3?}", reaches(&s, v, true))).collect(),
            "brake" => [0.5, 0.1, 0.011].iter().map(|&v| format!("{v}x at {:.3?}", reaches(&s, v, false))).collect(),
            _ => [-5.0, -1.0, -0.011].iter().map(|&v| format!("{v}x at {:.3?}", reaches(&s, v, true))).collect(),
        };
        let shape: Vec<String> = s.speed.iter().step_by(19).take(30).map(|v| format!("{v:.2}")).collect();
        let (click, worst) = out_of_band(&s, &low_ref, (0.0, 220.0), 600.0);
        println!(
            "{name:18} {}; clicks {click:.1} dB (worst {worst:.1})\n{:18} speed every 0.1 s: {}",
            times.join(", "),
            "",
            shape.join(" ")
        );
        write_wav(name, &s.out);
    }
}
