use std::f32::consts::PI;
use std::io::Cursor;

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;

use super::*;

/// Our file read back through another decoder: the left and right samples.
pub(crate) fn decode(bytes: Vec<u8>) -> [Vec<f32>; 2] {
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("mp3");
    let mut format =
        symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), Default::default()).unwrap();
    let track = format.default_track(TrackType::Audio).unwrap();
    let Some(CodecParameters::Audio(params)) = track.codec_params.clone() else { panic!("no audio") };
    let mut dec =
        symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default()).unwrap();
    let mut out = [Vec::new(), Vec::new()];
    while let Ok(Some(packet)) = format.next_packet() {
        let buf = dec.decode(&packet).unwrap();
        let mut v = Vec::new();
        buf.copy_to_vec_interleaved(&mut v);
        for f in v.chunks(2) {
            out[0].push(f[0]);
            out[1].push(f[1]);
        }
    }
    out
}

fn tones(n: usize, rate: f32) -> [Vec<f32>; 2] {
    let tone = |hz: f32, i: usize| 0.4 * (2.0 * PI * hz * i as f32 / rate).sin();
    [(0..n).map(|i| tone(440.0, i) + tone(3000.0, i) * 0.5).collect(), (0..n).map(|i| tone(660.0, i)).collect()]
}

fn encode(x: &[Vec<f32>; 2], rate: u32, kbits: u32) -> Vec<u8> {
    let mut w = Mp3Writer::new(Cursor::new(Vec::new()), rate, kbits).unwrap();
    for (l, r) in x[0].chunks(1000).zip(x[1].chunks(1000)) {
        w.push(l, r).unwrap();
    }
    w.finish().unwrap().into_inner()
}

/// Signal to noise of `got` against `want` in dB.
fn snr(want: &[f32], got: &[f32]) -> f32 {
    let (s, n) = want.iter().zip(got).fold((0.0, 0.0), |(s, n), (a, b)| (s + a * a, n + (a - b) * (a - b)));
    10.0 * (s / n.max(1e-12f32)).log10()
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound encoded, interpreted")]
#[test]
fn tones_come_back_the_same_length_and_close_at_every_rate_and_bitrate() {
    for (rate, kbits) in [(44_100, 128), (48_000, 192), (44_100, 320), (32_000, 256)] {
        let x = tones(rate as usize * 2 + 77, rate as f32);
        let bytes = encode(&x, rate, kbits);
        let frames = bytes.len() as f32 / (144_000.0 * kbits as f32 / rate as f32);
        assert!((frames - (x[0].len() as f32 / FRAME as f32 + 2.0)).abs() < 2.0, "{frames} frames at {kbits}");
        let y = decode(bytes);
        assert_eq!(y[0].len(), x[0].len(), "{rate} Hz {kbits} kbit/s keeps its length");
        for ch in 0..2 {
            let s = snr(&x[ch][2000..], &y[ch][2000..]);
            assert!(s > 35.0, "{rate} Hz {kbits} kbit/s channel {ch}: {s:.1} dB");
        }
    }
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound encoded, interpreted")]
#[test]
fn silence_and_full_scale_noise_both_encode() {
    let mut seed = 1u32;
    let mut noise = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    let loud: Vec<f32> = (0..20_000).map(|_| noise()).collect();
    let y = decode(encode(&[loud.clone(), loud.clone()], 44_100, 128));
    assert_eq!(y[0].len(), loud.len());
    let quiet = vec![0.0; 5000];
    let y = decode(encode(&[quiet.clone(), quiet], 48_000, 128));
    assert!(y[0].iter().all(|v| v.abs() < 1e-3));
}

/// What each frame's head says by the places the standard gives it: the bytes saved before it, and how its first
/// granule is cut.
fn heads(bytes: &[u8], kbits: u32, rate: u32) -> Vec<(usize, u8)> {
    let mut at = 0;
    let mut out = Vec::new();
    while at + 36 <= bytes.len() {
        assert_eq!((bytes[at], bytes[at + 1]), (0xff, 0xfb), "a frame starts at {at}");
        let len = (144_000 * kbits / rate) as usize + usize::from(bytes[at + 2] >> 1 & 1);
        let bit = |i: usize| bytes[at + 4 + i / 8] >> (7 - i % 8) & 1;
        let num = |from: usize, n: usize| (from..from + n).fold(0usize, |v, i| v << 1 | usize::from(bit(i)));
        // Nine bits of saved bytes, three of its own and eight of sharing; the first part's cut stands 33 in.
        let cut = if bit(20 + 33) == 1 { num(20 + 34, 2) as u8 } else { 0 };
        out.push((num(0, 9), cut));
        at += len;
    }
    out
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound encoded, interpreted")]
#[test]
fn a_hit_out_of_silence_has_no_noise_ahead_of_it() {
    let hit = 20_000;
    let mut seed = 77u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 23) as f32 - 1.0
    };
    let x: Vec<f32> = (0..40_000usize)
        .map(|i| i.checked_sub(hit).map_or(0.0, |t| 0.8 * noise() * (-(t as f32) / 900.0).exp()))
        .collect();
    let bytes = encode(&[x.clone(), x], 44_100, 192);
    let cuts: Vec<u8> = heads(&bytes, 192, 44_100).iter().map(|h| h.1).collect();
    assert!(cuts.contains(&2) || cuts.contains(&1) || cuts.contains(&3), "{cuts:?}");
    let y = decode(bytes);
    let ahead = y[0][..hit - 400].iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(ahead < 2e-3, "{ahead}");
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound encoded, interpreted")]
#[test]
fn easy_frames_save_bits_for_hard_ones() {
    let mut seed = 5u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1 << 23) as f32 - 1.0
    };
    // A quiet tone, and a burst of noise every half second.
    let x: Vec<f32> = (0..44_100 * 3)
        .map(|i| 0.2 * (i as f32 * 0.03).sin() + if i % 22_050 < 4000 { 0.5 * noise() } else { 0.0 })
        .collect();
    for kbits in [128, 320] {
        let bytes = encode(&[x.clone(), x.clone()], 44_100, kbits);
        let saved: Vec<usize> = heads(&bytes, kbits, 44_100).iter().map(|h| h.0).collect();
        let most = saved.iter().copied().max().unwrap_or(0);
        assert!(most > 200, "bits are saved: {most} bytes at most at {kbits}");
        assert_eq!(decode(bytes)[0].len(), x.len());
    }
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound encoded, interpreted")]
#[test]
fn silence_in_the_middle_does_not_spoil_what_follows() {
    let tone = |i: usize| 0.3 * (i as f32 * 0.05).sin() + 0.2 * (i as f32 * 0.31).sin() + 0.1 * (i as f32 * 0.9).sin();
    let gap = |i: usize| if (44_100..88_200).contains(&i) { 0.0 } else { tone(i) };
    let whole: Vec<f32> = (0..132_300).map(tone).collect();
    let broken: Vec<f32> = (0..132_300).map(gap).collect();
    let after = |x: &Vec<f32>| {
        let y = decode(encode(&[x.clone(), x.clone()], 44_100, 128));
        snr(&x[91_000..110_000], &y[0][91_000..110_000])
    };
    let (without, with) = (after(&whole), after(&broken));
    assert!(with > without - 3.0, "{with:.1} dB after a silence, {without:.1} without one");
}

#[test]
fn unknown_rates_and_bitrates_are_refused() {
    assert!(Mp3Writer::new(Cursor::new(Vec::new()), 96_000, 128).is_err());
    assert!(Mp3Writer::new(Cursor::new(Vec::new()), 44_100, 100).is_err());
}

/// Speed of `MP3_IN` (raw stereo floats at 48 kHz), and in the folder `MP3_OUT` a file by each bitrate to measure and
/// try in other players: run by hand.
#[test]
#[ignore = "prints measurements"]
fn report() {
    let raw = std::fs::read(std::env::var_os("MP3_IN").unwrap()).unwrap();
    let side = |at: usize| raw.as_chunks::<8>().0.iter().map(move |b| [b[at], b[at + 1], b[at + 2], b[at + 3]]);
    let x: [Vec<f32>; 2] = [0, 4].map(|at| side(at).map(f32::from_le_bytes).collect());
    let seconds = x[0].len() as f32 / 48_000.0;
    for kbits in [128, 192, 256, 320] {
        let t = std::time::Instant::now();
        let bytes = encode(&x, 48_000, kbits);
        println!("{kbits}: {:.0}x real time", seconds / t.elapsed().as_secs_f32());
        let dir = std::env::var_os("MP3_OUT").unwrap();
        std::fs::write(std::path::Path::new(&dir).join(format!("{kbits}.mp3")), &bytes).unwrap();
    }
}
