//! How a coded stream sounds against its source: decoded with Symphonia's Opus decoder and measured band by band.

use crate::{OggOpusWriter, PRE_SKIP};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

/// Decodes an Ogg Opus stream to its two channels, and the packets that failed.
pub fn decode(bytes: Vec<u8>) -> ([Vec<f32>; 2], usize) {
    let mut codecs = CodecRegistry::new();
    codecs.register_audio_decoder::<symphonia_opus::OpusDecoder>();
    let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), MediaSourceStreamOptions::default());
    let mut hint = Hint::new();
    hint.with_extension("opus");
    let mut out = [Vec::new(), Vec::new()];
    let Ok(mut format) =
        symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
    else {
        return (out, 1);
    };
    let Some(track) = format.default_track(TrackType::Audio) else { return (out, 1) };
    let id = track.id;
    let Some(CodecParameters::Audio(params)) = track.codec_params.clone() else { return (out, 1) };
    let Ok(mut dec) = codecs.make_audio_decoder(&params, &AudioDecoderOptions::default()) else { return (out, 1) };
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

/// Noise-to-mask per band and frame (masks 12 dB down, 10 dB per band to the sides): mean NMR, the share of
/// bands with waveform error over the mask, and the audible share, noise-like bands judged by energy instead:
/// over 1.5 dB off in the frame, or 3 dB in a 5 ms block of a wide band.
pub fn nmr(x: &[f32], y: &[f32]) -> (f32, f32, f32) {
    use crate::tables::EBANDS;
    let long = crate::mdct::Mdct::new(960);
    let short = crate::mdct::Mdct::new(240);
    let (mut sum, mut count, mut loud, mut heard) = (0f64, 0usize, 0usize, 0usize);
    let mut a = vec![0f32; 960];
    let mut b = vec![0f32; 960];
    let (mut sa, mut sb) = (vec![0f32; 240], vec![0f32; 240]);
    let mut start = 0;
    while start + 1080 <= x.len().min(y.len()) {
        let e: Vec<f32> = (start..start + 1080).map(|i| x[i] - y[i]).collect();
        long.forward(&x[start..start + 1080], &mut a, 1);
        long.forward(&e, &mut b, 1);
        let band =
            |v: &[f32], i: usize, m: usize| v[m * EBANDS[i]..m * EBANDS[i + 1]].iter().map(|c| c * c).sum::<f32>();
        let sig: Vec<f32> = (0..21).map(|i| band(&a, i, 8)).collect();
        let dot = |a: &[f32], b: &[f32], i: usize| (8 * EBANDS[i]..8 * EBANDS[i + 1]).map(|k| a[k] * b[k]).sum::<f32>();
        // Each band's energy in four 5 ms blocks, of the original and of the decoded sound.
        let mut env = [[[0f32; 21]; 4]; 2];
        for s in 0..4 {
            let at = start + 240 * s;
            short.forward(&x[at..at + 360], &mut sa, 1);
            short.forward(&y[at..at + 360], &mut sb, 1);
            for i in 0..21 {
                env[0][s][i] = band(&sa, i, 2);
                env[1][s][i] = band(&sb, i, 2);
            }
        }
        for i in 0..21 {
            let width = (8 * (EBANDS[i + 1] - EBANDS[i])) as f32;
            let spread: f32 = (0..21).map(|j| sig[j] / width.max(1.0) * 10f32.powf(-(i.abs_diff(j) as f32))).sum();
            // Masking per bin, plus a floor near the threshold of hearing for full scale 1.0.
            let mask = (spread * 10f32.powf(-1.2) + 1e-11) * width;
            if sig[i] <= 1e-9 * width {
                continue;
            }
            let r = 10.0 * f64::from((band(&b, i, 8) + 1e-20) / mask).log10();
            sum += r;
            count += 1;
            loud += usize::from(r > 0.0);
            let bins = &a[8 * EBANDS[i]..8 * EBANDS[i + 1]];
            let p: Vec<f64> = bins.iter().map(|c| f64::from(c * c) + 1e-30).collect();
            let am = p.iter().sum::<f64>() / p.len() as f64;
            let gm = (p.iter().map(|v| v.ln()).sum::<f64>() / p.len() as f64).exp();
            let noisy = p.len() >= 8 && gm / am > 0.25;
            if noisy {
                let db = |o: f32, d: f32| (10.0 * ((d + 1e-20) / (o + 1e-20)).log10()).abs();
                let frame = db(sig[i], sig[i] + band(&b, i, 8) - 2.0 * dot(&a, &b, i));
                // 5 ms blocks only where they hold enough bins for their energy to mean something.
                let blocks = if EBANDS[i + 1] - EBANDS[i] >= 4 {
                    (0..4)
                        .filter(|&s| env[0][s][i] > 1e-9 * width / 4.0)
                        .map(|s| db(env[0][s][i], env[1][s][i]))
                        .fold(0f32, f32::max)
                } else {
                    0.0
                };
                heard += usize::from(frame > 1.5 || blocks > 3.0);
            } else {
                heard += usize::from(r > 0.0);
            }
        }
        start += 960;
    }
    let c = count.max(1) as f32;
    ((sum / count.max(1) as f64) as f32, 100.0 * loud as f32 / c, 100.0 * heard as f32 / c)
}

/// The share of bands (in %) where the two channels at 48 kHz coded at `bitrate` sound off from the source.
pub fn audible(l: &[f32], r: &[f32], bitrate: u32) -> f32 {
    let mut w = OggOpusWriter::new(Vec::new(), 48_000, bitrate).expect("writes to memory");
    let pushed = w.push(l, r).and_then(|_| w.finish());
    let Ok(bytes) = pushed else { return 0.0 };
    let (out, _) = decode(bytes);
    (nmr(l, &out[0]).2 + nmr(r, &out[1]).2) / 2.0
}
