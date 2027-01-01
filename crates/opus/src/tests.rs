//! Round trips through Symphonia's Opus decoder.

use super::*;
use crate::quality::{decode, nmr};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

pub(crate) fn encode(l: &[f32], r: &[f32], bitrate: u32) -> Vec<u8> {
    let mut w = OggOpusWriter::new(Vec::new(), 48_000, bitrate).unwrap();
    for (a, b) in l.chunks(4800).zip(r.chunks(4800)) {
        w.push(a, b).unwrap();
    }
    w.finish().unwrap()
}

/// The decoded sound's lag behind `x` and its SNR in dB there, over the middle of the signal.
fn snr(x: &[f32], y: &[f32]) -> (isize, f32) {
    let mid = x.len() / 4..x.len() * 3 / 4;
    let mut best = (0, f32::MIN);
    for lag in -2isize..=2 {
        let (mut s, mut e) = (0f64, 0f64);
        for n in mid.clone() {
            let m = n as isize + lag;
            let d = if m >= 0 && (m as usize) < y.len() { y[m as usize] } else { 0.0 };
            s += f64::from(x[n]).powi(2);
            e += f64::from(x[n] - d).powi(2);
        }
        let db = (10.0 * (s / e.max(1e-20)).log10()) as f32;
        if db > best.1 {
            best = (lag, db);
        }
    }
    best
}

fn noise(seed: u32, n: usize) -> Vec<f32> {
    let mut s = seed;
    (0..n)
        .map(|_| {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0
        })
        .collect()
}

/// Chords of decaying plucked notes over a kick: a stand-in for a song.
fn music(n: usize) -> [Vec<f32>; 2] {
    let nz = noise(7, n);
    let mut l = vec![0f32; n];
    let mut r = vec![0f32; n];
    let notes = [110.0, 164.8, 220.0, 277.2, 329.6, 440.0, 659.3, 880.0];
    for (k, f) in notes.iter().enumerate() {
        let start = k * 2400;
        for t in start..n {
            let tt = (t - start) as f32 / 48_000.0;
            let env = (-tt * 1.5).exp();
            let v = 0.06
                * env
                * ((2.0 * std::f32::consts::PI * f * tt).sin() + 0.3 * (4.0 * std::f32::consts::PI * f * tt).sin());
            l[t] += v * (1.0 - k as f32 / 10.0);
            r[t] += v * (0.3 + k as f32 / 10.0);
        }
    }
    for t in 0..n {
        let beat = t % 24_000;
        let tt = beat as f32 / 48_000.0;
        let kick = 0.4 * (-tt * 30.0).exp() * (2.0 * std::f32::consts::PI * 55.0 * tt).sin();
        let hat = if beat % 12_000 < 600 { 0.05 * nz[t] * (1.0 - (beat % 12_000) as f32 / 600.0) } else { 0.0 };
        l[t] += kick + hat;
        r[t] += kick + 0.8 * hat;
    }
    [l, r]
}

fn round_trip(l: &[f32], r: &[f32], bitrate: u32) -> (usize, [Vec<f32>; 2], usize) {
    let bytes = encode(l, r, bitrate);
    let size = bytes.len();
    let (out, bad) = decode(bytes);
    (size, out, bad)
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn a_sine_comes_back_in_time_and_clean() {
    let n = 48_000;
    let l: Vec<f32> = (0..n).map(|t| 0.5 * (2.0 * std::f32::consts::PI * 1000.0 * t as f32 / 48_000.0).sin()).collect();
    let r: Vec<f32> = (0..n).map(|t| 0.3 * (2.0 * std::f32::consts::PI * 440.0 * t as f32 / 48_000.0).sin()).collect();
    let (_, out, bad) = round_trip(&l, &r, 112_000);
    assert_eq!(bad, 0);
    let (lag_l, db_l) = snr(&l, &out[0]);
    let (lag_r, db_r) = snr(&r, &out[1]);
    eprintln!("sine: L {db_l:.1} dB at {lag_l}, R {db_r:.1} dB at {lag_r}, {} of {n} samples", out[0].len());
    assert_eq!((lag_l, lag_r), (0, 0));
    assert!(db_l > 12.0 && db_r > 12.0);
    assert!(out[0].len().abs_diff(n) < 960, "{}", out[0].len());
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn noise_keeps_its_level() {
    let n = 48_000;
    let l: Vec<f32> = noise(1, n).iter().map(|v| v * 0.3).collect();
    let r: Vec<f32> = noise(2, n).iter().map(|v| v * 0.3).collect();
    let (_, out, bad) = round_trip(&l, &r, 112_000);
    assert_eq!(bad, 0);
    let rms = |v: &[f32]| (v[n / 4..3 * n / 4].iter().map(|x| x * x).sum::<f32>() / (n / 2) as f32).sqrt();
    let ratio = rms(&out[0]) / rms(&l);
    eprintln!("noise: level ratio {ratio:.3}, snr {:.1} dB", snr(&l, &out[0]).1);
    assert!((0.8..1.25).contains(&ratio), "{ratio}");
}

#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn music_like_sound_at_both_rates() {
    let n = 48_000 * 6;
    let [l, r] = music(n);
    for (rate, want) in [(112_000, 22.0), (192_000, 25.0)] {
        let t = std::time::Instant::now();
        let bytes = encode(&l, &r, rate);
        let took = t.elapsed().as_secs_f32();
        let size = bytes.len();
        let (out, bad) = decode(bytes);
        assert_eq!(bad, 0);
        let (lag, db) = snr(&l, &out[0]);
        let (_, db_r) = snr(&r, &out[1]);
        let kbps = size as f32 * 8.0 / 6.0 / 1000.0;
        eprintln!(
            "music @ {rate}: {kbps:.0} kbps, SNR L {db:.1} R {db_r:.1} dB, lag {lag}, {:.0}x realtime",
            6.0 / took
        );
        assert_eq!(lag, 0);
        assert!(db > want && db_r > want, "{db} {db_r}");
    }
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri")]
#[test]
fn silence_and_a_lone_click_decode() {
    let n = 48_000;
    let mut l = vec![0f32; n];
    l[20_000] = 0.9;
    let r = vec![0f32; n];
    let (size, out, bad) = round_trip(&l, &r, 112_000);
    assert_eq!(bad, 0);
    assert!(size < 4000, "{size}");
    assert!(out[1].iter().all(|v| v.abs() < 0.05));
}

/// Stand-ins for the four stems: a sung line, a bass line, drums, and the music above as the rest.
fn stems_like(n: usize) -> Vec<(&'static str, [Vec<f32>; 2])> {
    let tau = 2.0 * std::f32::consts::PI;
    let nz = noise(11, n);
    let mut vocal = vec![0f32; n];
    let mut phase = 0f32;
    for t in 0..n {
        let tt = t as f32 / 48_000.0;
        let note = [220.0, 247.0, 262.0, 294.0][(t / 24_000) % 4];
        let f0 = note * (1.0 + 0.01 * (tau * 5.5 * tt).sin());
        phase += tau * f0 / 48_000.0;
        let mut v = 0.0;
        for h in 1..30 {
            let f = f0 * h as f32;
            // Formants near 700 and 1200 Hz, falling off above.
            let g = 1.0 / (1.0 + ((f - 700.0) / 200.0).powi(2)) + 0.6 / (1.0 + ((f - 1200.0) / 250.0).powi(2)) + 0.02;
            v += g * (phase * h as f32).sin() / h as f32;
        }
        let gate = if t % 24_000 < 20_000 { 1.0 } else { 0.0 };
        vocal[t] = 0.25 * v * gate + 0.003 * nz[t] * gate;
    }
    let bass: Vec<f32> = (0..n)
        .map(|t| {
            let tt = t as f32 / 48_000.0;
            let f = [55.0, 55.0, 73.4, 65.4][(t / 12_000) % 4];
            let env = (-((t % 12_000) as f32 / 48_000.0) * 3.0).exp();
            0.4 * env * ((tau * f * tt).sin() + 0.3 * (tau * 2.0 * f * tt).sin() + 0.1 * (tau * 3.0 * f * tt).sin())
        })
        .collect();
    let drums: Vec<f32> = (0..n)
        .map(|t| {
            let b = t % 12_000;
            let tt = b as f32 / 48_000.0;
            let kick = if (t / 12_000) % 2 == 0 {
                0.6 * (-tt * 25.0).exp() * (tau * (50.0 + 80.0 * (-tt * 40.0).exp()) * tt).sin()
            } else {
                0.0
            };
            let snare = if (t / 12_000) % 2 == 1 { 0.3 * (-tt * 18.0).exp() * nz[t] } else { 0.0 };
            let hat = 0.05 * (-((t % 6_000) as f32 / 48_000.0) * 60.0).exp() * nz[(t * 7) % n];
            kick + snare + hat
        })
        .collect();
    let [ml, mr] = music(n);
    vec![
        ("vocals", [vocal.clone(), vocal.iter().map(|v| v * 0.9).collect()]),
        ("bass", [bass.clone(), bass]),
        ("drums", [drums.clone(), drums.iter().enumerate().map(|(i, v)| 0.8 * v + 0.02 * nz[(i * 3) % n]).collect()]),
        ("other", [ml, mr]),
    ]
}

/// The two channels of a sound file in the repository, as if at 48 kHz.
fn load(rel: &str) -> [Vec<f32>; 2] {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel);
    let file = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    let mut format = symphonia::default::get_probe()
        .probe(&Hint::new(), mss, FormatOptions::default(), MetadataOptions::default())
        .expect("probe");
    let track = format.default_track(TrackType::Audio).expect("track");
    let id = track.id;
    let Some(CodecParameters::Audio(params)) = track.codec_params.clone() else { panic!("no audio") };
    let mut dec =
        symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default()).unwrap();
    let mut out = [Vec::new(), Vec::new()];
    let mut buf = Vec::new();
    while let Ok(Some(p)) = format.next_packet() {
        if p.track_id != id {
            continue;
        }
        if let Ok(d) = dec.decode(&p) {
            let ch = d.spec().channels().count().max(1);
            d.copy_to_vec_interleaved(&mut buf);
            for f in buf.chunks(ch) {
                out[0].push(f[0]);
                out[1].push(f[ch.min(2) - 1]);
            }
        }
    }
    out
}

/// The pack's recorded drum loops one after another, and its acoustic and 808 hits on a grid.
fn real_drums() -> Vec<(&'static str, [Vec<f32>; 2])> {
    let dir = |d: &str| {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut v: Vec<String> = std::fs::read_dir(root.join(d))
            .map(|r| r.filter_map(|e| e.ok()).map(|e| format!("{d}/{}", e.file_name().to_string_lossy())).collect())
            .unwrap_or_default();
        v.sort();
        v
    };
    let mut loops = [Vec::new(), Vec::new()];
    for f in dir("res/samples/pack/loops/drums").iter().filter(|f| f.ends_with(".ogg")) {
        let [l, r] = load(f);
        loops[0].extend(l);
        loops[1].extend(r);
    }
    let mut hits = [Vec::new(), Vec::new()];
    let kit: Vec<String> = ["kick", "snare", "hat", "clap", "tom"]
        .iter()
        .flat_map(|k| dir(&format!("res/samples/pack/drums/acoustic/{k}")))
        .chain(dir("res/samples/pack/drums/tr808"))
        .filter(|f| f.ends_with(".ogg"))
        .collect();
    for f in &kit {
        let [l, r] = load(f);
        let at = hits[0].len();
        for c in 0..2 {
            hits[c].resize(at + 12_000, 0.0);
            let src = if c == 0 { &l } else { &r };
            for (k, v) in src.iter().take(12_000).enumerate() {
                hits[c][at + k] = *v;
            }
        }
    }
    vec![("loops", loops), ("hits", hits)]
}

/// Not a pass mark: prints bitrate, SNR, NMR, audible bands and speed for each signal, for the record.
#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn quality_report() {
    let n = 48_000 * 8;
    let tau = 2.0 * std::f32::consts::PI;
    let sine: Vec<f32> = (0..n).map(|t| 0.5 * (tau * 1000.0 * t as f32 / 48_000.0).sin()).collect();
    let mut sigs = stems_like(n);
    sigs.push(("sine", [sine.clone(), sine]));
    sigs.extend(real_drums());
    for rate in [112_000u32, 192_000] {
        for (name, [l, r]) in &sigs {
            let secs = l.len() as f32 / 48_000.0;
            let t = std::time::Instant::now();
            let bytes = encode(l, r, rate);
            let took = t.elapsed().as_secs_f32();
            let kbps = bytes.len() as f32 * 8.0 / secs / 1000.0;
            let (out, bad) = decode(bytes);
            assert_eq!(bad, 0);
            let (_, db) = snr(l, &out[0]);
            let (m, w, p) = nmr(l, &out[0]);
            let (m2, w2, p2) = nmr(r, &out[1]);
            eprintln!(
                "report {rate} {name:>6}: {kbps:5.0} kbps  SNR {db:5.1} dB  NMR {:6.1} dB  audible {:4.1}% (waveform {:4.1}%)  {:4.0}x realtime",
                (m + m2) / 2.0,
                (p + p2) / 2.0,
                (w + w2) / 2.0,
                secs / took
            );
        }
    }
}

/// The four stem-like signals at one bitrate each and with the song's budget shared: sizes and audible bands.
#[test]
#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
fn shared_budget_report() {
    let n = 48_000 * 8;
    let mut sigs = stems_like(n);
    // The recorded loops stand in for the drums, cut to the others' length.
    let [mut l, mut r] = real_drums().remove(0).1;
    l.resize(n, 0.0);
    r.resize(n, 0.0);
    sigs.push(("loops", [l, r]));
    let set: Vec<_> = sigs.iter().filter(|s| s.0 != "drums").collect();
    let sets = [("synthetic", sigs.iter().take(4).collect::<Vec<_>>()), ("with loops", set)];
    for (what, set) in sets {
        for rate in [112_000u32, 192_000] {
            let loads: Vec<_> = set
                .iter()
                .map(|(_, [l, r])| StemLoad::measure(l.iter().zip(r).map(|(a, b)| [*a, *b]), 48_000))
                .collect();
            let shared = share_bitrate(rate, &loads);
            let excerpts: Vec<[Vec<f32>; 2]> = set.iter().map(|(_, s)| excerpt(s)).collect();
            let trial = share_by_trial(rate, &loads, &excerpts);
            for (how, rates) in [("fixed", vec![rate; set.len()]), ("shared", shared), ("trial", trial)] {
                let mut bytes = 0;
                let mut line = String::new();
                for ((name, [l, r]), &k) in set.iter().zip(&rates) {
                    let b = encode(l, r, k);
                    bytes += b.len();
                    let (out, _) = decode(b);
                    let a = (nmr(l, &out[0]).2 + nmr(r, &out[1]).2) / 2.0;
                    line += &format!(" {name} {}k {a:.1}%", k / 1000);
                }
                eprintln!(
                    "shared {what} {rate} {how}: {:.1} MB per 4 min |{line}",
                    bytes as f32 / (n as f32 / 48_000.0) * 240.0 / 1e6
                );
            }
        }
    }
}

/// Encode speed of the stem-like set at one bitrate, set by `SPEED_KBPS`; ignored, for profiling.
#[test]
#[ignore]
fn speed_probe() {
    let rate: u32 = std::env::var("SPEED_KBPS").ok().and_then(|v| v.parse().ok()).unwrap_or(112) * 1000;
    let sigs = stems_like(48_000 * 8);
    let mut took = 0f32;
    for (_, [l, r]) in &sigs {
        let t = std::time::Instant::now();
        encode(l, r, rate);
        took += t.elapsed().as_secs_f32();
    }
    eprintln!("speed {rate}: {:.0}x", 32.0 / took);
}

/// Three 2 s pieces spread over a signal, end to end, as the stem writer takes them.
fn excerpt(s: &[Vec<f32>; 2]) -> [Vec<f32>; 2] {
    let n = s[0].len();
    let mut out = [Vec::new(), Vec::new()];
    for k in 0..3 {
        let at = (n.saturating_sub(96_000)) * k / 2;
        for c in 0..2 {
            out[c].extend_from_slice(&s[c][at..(at + 96_000).min(n)]);
        }
    }
    out
}
