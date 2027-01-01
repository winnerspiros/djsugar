use std::f32::consts::TAU;
use std::io::Cursor;

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;

use super::*;

/// Our stream read back through another decoder: the left and right samples.
fn decode(bytes: Vec<u8>) -> [Vec<f32>; 2] {
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("ogg");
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

fn encode(x: &[Vec<f32>; 2], rate: u32, kbits: u32) -> Vec<u8> {
    let mut w = OggVorbisWriter::new(Vec::new(), rate, kbits).unwrap();
    for (l, r) in x[0].chunks(1000).zip(x[1].chunks(1000)) {
        w.push(l, r).unwrap();
    }
    w.finish().unwrap()
}

/// Signal to noise of `got` against `want` in dB.
fn snr(want: &[f32], got: &[f32]) -> f32 {
    let (s, n) = want.iter().zip(got).fold((0.0, 0.0), |(s, n), (a, b)| (s + a * a, n + (a - b) * (a - b)));
    10.0 * (s / n.max(1e-12f32)).log10()
}

fn noise(seed: &mut u32) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    *seed as f32 / u32::MAX as f32 * 2.0 - 1.0
}

/// A bar of music of a kind, over and over: kick, hats, a chord spread between the sides, a bass.
fn song(rate: u32, seconds: f32) -> [Vec<f32>; 2] {
    let mut seed = 5;
    let mut out = [Vec::new(), Vec::new()];
    let mut hiss = 0.0;
    for i in 0..(seconds * rate as f32) as usize {
        let t = i as f32 / rate as f32;
        let (beat, eighth) = (t % 0.5, t % 0.25);
        let kick = (TAU * (45.0 * beat + 6.0 * (1.0 - (-beat * 40.0).exp()))).sin() * (-beat * 9.0).exp();
        let n = noise(&mut seed);
        let hat = (n - hiss) * (-eighth * 60.0).exp() * 0.25;
        hiss = n;
        let bass = (TAU * 55.0 * t).sin() + 0.4 * (TAU * 110.0 * t).sin();
        let tone = |hz: f32| (1..6).map(|h| (TAU * hz * h as f32 * t).sin() / h as f32).sum::<f32>();
        let mid = 0.4 * kick + hat + 0.12 * bass;
        out[0].push(mid + 0.06 * (tone(220.0) + tone(277.2)));
        out[1].push(mid + 0.06 * (tone(329.6) + tone(277.2)));
    }
    out
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound encoded, interpreted")]
#[test]
fn music_comes_back_the_same_length_and_close_at_every_rate_and_bitrate() {
    for (rate, kbits, least) in [(44_100, 128, 14.0), (48_000, 192, 16.0), (44_100, 320, 17.0), (32_000, 128, 14.0)] {
        let mut x = song(rate, 6.0);
        x.iter_mut().for_each(|c| c.truncate(6 * rate as usize - 77));
        let y = decode(encode(&x, rate, kbits));
        for ch in 0..2 {
            assert_eq!(y[ch].len(), x[ch].len(), "{rate} Hz {kbits} kbit/s keeps its length");
            let s = snr(&x[ch], &y[ch]);
            assert!(s > least, "{rate} Hz {kbits} kbit/s channel {ch}: {s:.1} dB");
        }
    }
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound encoded, interpreted")]
#[test]
fn a_long_song_keeps_its_bitrate_and_the_books_it_learned() {
    // Past the half minute the books are made from, into a part that sounds unlike it.
    let mut x = song(48_000, 32.0);
    let mut seed = 9;
    for c in &mut x {
        c.extend((0..48_000 * 4).map(|i| 0.4 * noise(&mut seed) * (i as f32 / 9000.0).sin()));
    }
    for kbits in [128, 256] {
        let bytes = encode(&x, 48_000, kbits);
        let got = bytes.len() as f32 * 8.0 / (x[0].len() as f32 / 48.0);
        assert!((got / kbits as f32 - 1.0).abs() < 0.12, "{got:.0} kbit/s for {kbits}");
        assert_eq!(decode(bytes)[0].len(), x[0].len());
    }
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound encoded, interpreted")]
#[test]
fn a_hit_out_of_silence_has_no_noise_ahead_of_it() {
    let hit = 20_000;
    let mut seed = 77;
    let x: Vec<f32> = (0..40_000usize)
        .map(|i| i.checked_sub(hit).map_or(0.0, |t| 0.8 * noise(&mut seed) * (-(t as f32) / 900.0).exp()))
        .collect();
    let y = decode(encode(&[x.clone(), x], 48_000, 128));
    let ahead = y[0][..hit - 2 * SHORT].iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(ahead < 1e-3, "{ahead}");
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound encoded, interpreted")]
#[test]
fn silence_one_sided_sound_full_scale_noise_and_the_shortest_sounds_all_decode() {
    let mut seed = 1;
    let loud: Vec<f32> = (0..30_000).map(|_| noise(&mut seed).signum()).collect();
    let none = vec![0.0; 30_000];
    for x in [[none.clone(), none.clone()], [loud.clone(), none.clone()], [none, loud.clone()], [loud.clone(), loud]] {
        for n in [0, 1, 500, 1024, 1025, 30_000] {
            let cut = [x[0][..n].to_vec(), x[1][..n].to_vec()];
            let y = decode(encode(&cut, 44_100, 160));
            assert_eq!((y[0].len(), y[1].len()), (n, n));
        }
    }
}

#[cfg_attr(miri, ignore = "Miri rounds powf loosely on purpose, and the decoder reckons a book's size with it")]
#[test]
fn samples_that_are_no_numbers_do_not_break_the_stream() {
    let x: Vec<f32> = (0..9000).map(|i| [0.1, f32::NAN, f32::INFINITY, -1e30][i / 1200 % 4]).collect();
    assert_eq!(decode(encode(&[x.clone(), x], 48_000, 128))[0].len(), 9000);
}

#[test]
fn a_rate_or_bitrate_it_does_not_make_is_refused() {
    assert!(OggVorbisWriter::new(Vec::new(), 96_000, 160).is_err());
    assert!(OggVorbisWriter::new(Vec::new(), 48_000, 8).is_err());
}

/// Speed, true bitrate and closeness by bitrate, of `VORBIS_IN` (raw stereo floats at 48 kHz) if it is set, and
/// in the folder `VORBIS_OUT` a file by each to try in other players: run by hand.
#[test]
#[ignore = "prints measurements"]
fn report() {
    let x = std::env::var_os("VORBIS_IN").map_or_else(
        || song(48_000, 60.0),
        |f| {
            let raw = std::fs::read(f).unwrap();
            let side = |at: usize| raw.as_chunks::<8>().0.iter().map(move |b| [b[at], b[at + 1], b[at + 2], b[at + 3]]);
            [0, 4].map(|at| side(at).map(f32::from_le_bytes).collect())
        },
    );
    let seconds = x[0].len() as f32 / 48_000.0;
    for kbits in [96, 128, 160, 192, 256, 320] {
        let t = std::time::Instant::now();
        let bytes = encode(&x, 48_000, kbits);
        let took = t.elapsed().as_secs_f32();
        let real = bytes.len() as f32 * 8.0 / 1000.0 / seconds;
        if let Some(dir) = std::env::var_os("VORBIS_OUT") {
            std::fs::write(std::path::Path::new(&dir).join(format!("{kbits}.ogg")), &bytes).unwrap();
        }
        let y = decode(bytes);
        println!("{kbits}: {real:.0} kbit/s, {:.1} dB, {:.0}x real time", snr(&x[0], &y[0]), seconds / took);
    }
}
