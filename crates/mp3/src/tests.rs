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
            assert!(s > 40.0, "{rate} Hz {kbits} kbit/s channel {ch}: {s:.1} dB");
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

#[test]
fn unknown_rates_and_bitrates_are_refused() {
    assert!(Mp3Writer::new(Cursor::new(Vec::new()), 96_000, 128).is_err());
    assert!(Mp3Writer::new(Cursor::new(Vec::new()), 44_100, 100).is_err());
}
