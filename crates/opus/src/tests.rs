//! Round trips through Symphonia's Opus decoder.

use super::*;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

/// Decodes an Ogg Opus stream to its two channels, and the packets that failed.
pub(crate) fn decode(bytes: Vec<u8>) -> ([Vec<f32>; 2], usize) {
    let mut codecs = CodecRegistry::new();
    codecs.register_audio_decoder::<symphonia_opus::OpusDecoder>();
    let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), MediaSourceStreamOptions::default());
    let mut hint = Hint::new();
    hint.with_extension("opus");
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .expect("probe");
    let track = format.default_track(TrackType::Audio).expect("track");
    let id = track.id;
    let Some(CodecParameters::Audio(params)) = track.codec_params.clone() else { panic!("no audio") };
    let mut dec = codecs.make_audio_decoder(&params, &AudioDecoderOptions::default()).expect("decoder");
    let mut out = [Vec::new(), Vec::new()];
    let mut buf = Vec::new();
    let mut bad = 0;
    while let Ok(Some(p)) = format.next_packet() {
        if p.track_id != id {
            continue;
        }
        match dec.decode(&p) {
            Ok(d) => {
                d.copy_to_vec_interleaved(&mut buf);
                for f in buf.chunks(2) {
                    out[0].push(f[0]);
                    out[1].push(f[1]);
                }
            }
            Err(_) => bad += 1,
        }
    }
    // The demuxer states the pre-skip on the track; this loop drops it by hand.
    for c in &mut out {
        c.drain(..usize::from(PRE_SKIP).min(c.len()));
    }
    (out, bad)
}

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
