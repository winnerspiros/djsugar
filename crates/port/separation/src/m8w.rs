//! The stems student m8w (distilled from Mini-BS-RoFormer-18M, MIT) around its network: the network takes a 4 s
//! piece's spectrogram and gives a complex mask for bass, drums and vocals; the rest of the mix is the other stem.
//! Pieces overlap by a second and are cross-faded.

use realfft::num_complex::Complex32;

use crate::stft::Centered;

pub const NFFT: usize = 2048;
pub const HOP: usize = 512;
pub const BINS: usize = NFFT / 2 + 1;
/// Spectrogram frames in a piece, as the network was compiled for.
pub const FRAMES: usize = 345;
/// Samples in a piece: 4 s at 44.1 kHz.
pub const PIECE: usize = (FRAMES - 1) * HOP;
/// Samples two pieces share.
pub const OVERLAP: usize = 44_100;
/// Values per frame in and out: bins by channel by real and imaginary.
pub const WIDTH: usize = BINS * 4;
/// The network's masks, in its order.
const MASKS: usize = 3;

/// The network: `[FRAMES][WIDTH]` spectrogram in, `[MASKS][FRAMES][WIDTH]` masks (bass, drums, vocals) out.
pub trait Masks {
    fn masks(&self, x: &[f32]) -> Result<Vec<f32>, String>;
}

/// The stems of a stereo `mix`, as HTDemucs lays its waveforms: `[stem][channel][frame]` flattened, stems in the
/// order drums, bass, other, vocals.
pub fn separate(net: &impl Masks, mix: [&[f32]; 2]) -> Result<Vec<f32>, String> {
    let n = mix[0].len();
    let step = PIECE - OVERLAP;
    let pieces = (n + OVERLAP).div_ceil(step).max(1);
    let span = (pieces - 1) * step + PIECE;
    let padded: [Vec<f32>; 2] = mix.map(|c| {
        let mut v = vec![0.0; span];
        v[OVERLAP..OVERLAP + n].copy_from_slice(c);
        v
    });
    let fade = |i: usize| (i + 1) as f32 / (OVERLAP + 1) as f32;
    let weight: Vec<f32> =
        (0..PIECE).map(|i| fade(i.min(OVERLAP - 1)).min(fade((PIECE - 1 - i).min(OVERLAP - 1)))).collect();
    let stft = Centered::new(NFFT, HOP);
    let mut sum = vec![0.0f32; MASKS * 2 * span];
    let mut total = vec![0.0f32; span];
    let mut spec = [vec![Complex32::default(); FRAMES * BINS], vec![Complex32::default(); FRAMES * BINS]];
    let mut masked = vec![Complex32::default(); FRAMES * BINS];
    let mut wave = vec![0.0f32; PIECE];
    let mut x = vec![0.0f32; FRAMES * WIDTH];
    for k in 0..pieces {
        let at = k * step;
        for (c, s) in spec.iter_mut().enumerate() {
            stft.analyse(&padded[c][at..at + PIECE], s);
        }
        for (i, v) in x.iter_mut().enumerate() {
            let (tf, c, im) = (i / 4, i / 2 % 2, i % 2);
            let z = spec[c][tf];
            *v = if im == 0 { z.re } else { z.im };
        }
        let m = net.masks(&x)?;
        if m.len() != MASKS * FRAMES * WIDTH {
            return Err(format!("{} mask values", m.len()));
        }
        for s in 0..MASKS {
            for (c, z) in spec.iter().enumerate() {
                for (tf, y) in masked.iter_mut().enumerate() {
                    let j = (s * FRAMES * BINS + tf) * 4 + 2 * c;
                    *y = z[tf] * Complex32::new(m[j], m[j + 1]);
                }
                stft.synthesise(&masked, &mut wave);
                let out = &mut sum[(2 * s + c) * span + at..][..PIECE];
                for ((o, v), w) in out.iter_mut().zip(&wave).zip(&weight) {
                    *o += v * w;
                }
            }
        }
        for (t, w) in total[at..at + PIECE].iter_mut().zip(&weight) {
            *t += w;
        }
    }
    let stem = |s: usize, c: usize, i: usize| sum[(2 * s + c) * span + OVERLAP + i] / total[OVERLAP + i];
    let mut out = vec![0.0f32; 8 * n];
    for c in 0..2 {
        for i in 0..n {
            let (bass, drums, vocals) = (stem(0, c, i), stem(1, c, i), stem(2, c, i));
            out[c * n + i] = drums;
            out[(2 + c) * n + i] = bass;
            out[(4 + c) * n + i] = mix[c][i] - drums - bass - vocals;
            out[(6 + c) * n + i] = vocals;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives the whole mix to the bass and nothing to drums and vocals.
    struct AllBass;

    impl Masks for AllBass {
        fn masks(&self, x: &[f32]) -> Result<Vec<f32>, String> {
            let mut m = vec![0.0; MASKS * x.len()];
            m[..x.len()].iter_mut().step_by(2).for_each(|v| *v = 1.0);
            Ok(m)
        }
    }

    #[test]
    fn pieces_cross_faded_give_the_mix_back_in_the_stem_its_mask_chose() {
        let n = PIECE * 2 + 1234;
        let l: Vec<f32> = (0..n).map(|i| (i as f32 * 0.013).sin() * 0.5).collect();
        let r: Vec<f32> = (0..n).map(|i| ((i * 7919) % 101) as f32 / 300.0 - 0.15).collect();
        let out = separate(&AllBass, [&l, &r]).unwrap();
        let worst = |s: usize, c: usize, want: &dyn Fn(usize) -> f32| {
            (0..n).map(|i| (out[(2 * s + c) * n + i] - want(i)).abs()).fold(0.0, f32::max)
        };
        for (c, x) in [&l, &r].into_iter().enumerate() {
            assert!(worst(1, c, &|i| x[i]) < 1e-4, "bass");
            assert!(worst(0, c, &|_| 0.0) < 1e-6, "drums");
            assert!(worst(2, c, &|_| 0.0) < 1e-4, "other");
            assert!(worst(3, c, &|_| 0.0) < 1e-6, "vocals");
        }
    }
}
