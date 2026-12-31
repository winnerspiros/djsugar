use std::io::Cursor;

use symphonia::core::audio::GenericAudioBufferRef;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;

use super::*;

/// Our file read back through another decoder, as the whole numbers it holds.
fn decode(bytes: Vec<u8>, depth: u32) -> Vec<i32> {
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("flac");
    let mut format =
        symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), Default::default()).unwrap();
    let track = format.default_track(TrackType::Audio).unwrap();
    let Some(CodecParameters::Audio(params)) = track.codec_params.clone() else { panic!("no audio") };
    let mut dec =
        symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default()).unwrap();
    let mut out = Vec::new();
    while let Ok(Some(packet)) = format.next_packet() {
        let buf: GenericAudioBufferRef<'_> = dec.decode(&packet).unwrap();
        let mut v: Vec<i32> = Vec::new();
        buf.copy_to_vec_interleaved(&mut v);
        out.extend(v.iter().map(|x| x >> (32 - depth)));
    }
    out
}

fn encode(x: &[i32], rate: u32, depth: u16) -> Vec<u8> {
    let mut w = FlacWriter::new(Cursor::new(Vec::new()), rate, depth).unwrap();
    x.chunks(2 * 1000).for_each(|c| w.push(c).unwrap());
    w.finish().unwrap().into_inner()
}

fn noise(seed: &mut u32) -> f64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 17;
    *seed ^= *seed << 5;
    f64::from(*seed) / f64::from(u32::MAX) * 2.0 - 1.0
}

/// Sounds that ask for each way of telling a block, `n` samples long at `depth` bits.
fn sounds(n: usize, depth: u16) -> Vec<(&'static str, Vec<i32>)> {
    let full = f64::from((1 << (depth - 1)) - 1);
    let mut seed = 3;
    let mut of = |f: &mut dyn FnMut(f64, &mut u32) -> [f64; 2]| -> Vec<i32> {
        (0..n).flat_map(|i| f(i as f64, &mut seed).map(|v| (v.clamp(-1.0, 1.0) * full).round() as i32)).collect()
    };
    let coarse = of(&mut |t, _| [(t * 0.03).sin() * 0.5; 2]).iter().map(|v| v & !0xf).collect();
    vec![
        ("silence", of(&mut |_, _| [0.0; 2])),
        ("tones apart", of(&mut |t, _| [(t * 0.04).sin() * 0.6, (t * 0.07).sin() * 0.3])),
        ("one tone in both", of(&mut |t, s| [(t * 0.04).sin() * 0.6, (t * 0.04).sin() * 0.6 + noise(s) * 1e-4])),
        ("noise at full scale", of(&mut |_, s| [noise(s).signum(), noise(s)])),
        (
            "a hit out of silence",
            of(&mut |t, s| [if t > 5000.0 { noise(s) * (-(t - 5000.0) / 3000.0).exp() } else { 0.0 }; 2]),
        ),
        (
            "both sides opposed at full scale",
            of(&mut |t, _| if (t as u32 / 3).is_multiple_of(2) { [1.0, -1.0] } else { [-1.0, 1.0] }),
        ),
        ("empty bits at the foot", coarse),
    ]
}

#[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound encoded, interpreted")]
#[test]
fn every_sound_comes_back_bit_for_bit_and_no_larger_than_it_went_in() {
    for (rate, depth) in [(44_100, 16), (48_000, 24), (96_000, 24), (22_050, 16)] {
        for n in [1, 17, 4096, 13_000] {
            for (name, x) in sounds(n, depth) {
                let bytes = encode(&x, rate, depth);
                let plain = x.len() * usize::from(depth / 8);
                assert!(
                    bytes.len() <= plain + 42 + 24 * n.div_ceil(BLOCK),
                    "{name}, {n} at {depth} bits: {}",
                    bytes.len()
                );
                assert!(decode(bytes, u32::from(depth)) == x, "{name}, {n} at {depth} bits");
            }
        }
    }
}

#[test]
fn a_file_cut_off_after_a_sync_still_says_what_it_holds() {
    let x: Vec<i32> = (0..2 * BLOCK as i32 * 2).map(|i| i % 700).collect();
    let mut w = FlacWriter::new(Cursor::new(Vec::new()), 48_000, 16).unwrap();
    w.push(&x[..3 * BLOCK]).unwrap();
    w.sync().unwrap();
    assert_eq!(w.out.get_ref()[18..26], (48_000u64 << 44 | 1 << 41 | 15 << 36 | BLOCK as u64).to_be_bytes());
    w.push(&x[3 * BLOCK..]).unwrap();
    assert_eq!(decode(w.finish().unwrap().into_inner(), 16), x);
}

#[test]
fn a_blocks_number_is_written_as_utf8_writes_one() {
    for v in [0, 0x7f, 0x80, 0x7ff, 0x800, 0xd7ff, 0xffff, 0x1_0000, 0x10_ffff] {
        let mut b = Bits::default();
        count(&mut b, v);
        let want = char::from_u32(v).unwrap().to_string();
        assert_eq!(b.bytes, want.as_bytes(), "{v:x}");
    }
    let mut b = Bits::default();
    count(&mut b, 0x7fff_ffff);
    assert_eq!(b.bytes, [0xfd, 0xbf, 0xbf, 0xbf, 0xbf, 0xbf]);
}

/// A disk with room for so many bytes.
struct Full(Cursor<Vec<u8>>, usize);

impl Write for Full {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let room = self.1.saturating_sub(self.0.get_ref().len()).min(b.len());
        if room == 0 { Err(io::ErrorKind::StorageFull.into()) } else { self.0.write(&b[..room]) }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for Full {
    fn seek(&mut self, at: SeekFrom) -> io::Result<u64> {
        self.0.seek(at)
    }
}

#[test]
fn half_a_pair_is_refused_and_so_is_more_after_the_disk_was_full() {
    let mut w = FlacWriter::new(Full(Cursor::default(), 5000), 48_000, 16).unwrap();
    assert!(w.push(&[1]).is_err());
    let mut seed = 1;
    let x: Vec<i32> = (0..2 * BLOCK).map(|_| (noise(&mut seed) * 30_000.0) as i32).collect();
    assert!(w.push(&x).is_err());
    w.out.1 = usize::MAX;
    assert!(w.push(&x).is_err() && w.out.0.get_ref().len() == 5000, "no second copy goes behind the half one");
}

#[test]
fn a_depth_it_does_not_make_is_refused() {
    assert!(FlacWriter::new(Cursor::new(Vec::new()), 48_000, 32).is_err());
}

/// Speed and size of `FLAC_IN` (raw stereo floats at 48 kHz) at both depths, written to `FLAC_OUT`: run by hand.
#[test]
#[ignore = "prints measurements"]
fn report() {
    let raw = std::fs::read(std::env::var_os("FLAC_IN").unwrap()).unwrap();
    let floats = raw.as_chunks::<4>().0.iter().map(|b| f64::from(f32::from_le_bytes(*b)));
    for depth in [16u16, 24] {
        let full = f64::from((1 << (depth - 1)) - 1);
        let x: Vec<i32> = floats.clone().map(|v| (v.clamp(-1.0, 1.0) * full).round() as i32).collect();
        let t = std::time::Instant::now();
        let bytes = encode(&x, 48_000, depth);
        let took = t.elapsed().as_secs_f64();
        let share = bytes.len() as f64 / (x.len() * usize::from(depth / 8)) as f64;
        println!(
            "{depth} bits: {} bytes, {:.1}% of plain, {:.0}x real time",
            bytes.len(),
            share * 100.0,
            x.len() as f64 / 96_000.0 / took
        );
        let dir = std::env::var_os("FLAC_OUT").unwrap();
        std::fs::write(std::path::Path::new(&dir).join(format!("{depth}.flac")), &bytes).unwrap();
        assert!(decode(bytes, u32::from(depth)) == x);
    }
}
