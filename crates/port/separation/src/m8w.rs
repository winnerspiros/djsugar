//! The stems student m8w (distilled from Mini-BS-RoFormer-18M, MIT) around its network: the network takes a 4 s
//! piece's spectrogram and gives a complex mask for bass, drums and vocals; the rest of the mix is the other stem.
//! Pieces overlap by a quarter of a second, cross-faded.

use realfft::num_complex::Complex32;

use crate::stft::Centered;

pub const NFFT: usize = 2048;
pub const HOP: usize = 512;
pub const BINS: usize = NFFT / 2 + 1;
/// Spectrogram frames in a piece, as the network was compiled for.
pub const FRAMES: usize = 345;
/// Samples in a piece: 4 s at 44.1 kHz.
pub const PIECE: usize = (FRAMES - 1) * HOP;
/// Samples two pieces share, cross-faded.
pub const OVERLAP: usize = 11_025;
/// Values per frame in and out: bins by channel by real and imaginary.
pub const WIDTH: usize = BINS * 4;
/// The network's masks, in its order.
const MASKS: usize = 3;
/// Where each mask's stem goes among [`crate::pieces::SOURCES`]: bass, drums, vocals.
const INTO: [usize; MASKS] = [1, 0, 3];

/// The network: `[FRAMES][WIDTH]` spectrogram in, `[MASKS][FRAMES][WIDTH]` masks (bass, drums, vocals) out.
pub trait Masks {
    fn masks(&self, x: &[f32]) -> Result<Vec<f32>, String>;
}

impl<N: Masks + ?Sized> Masks for &N {
    fn masks(&self, x: &[f32]) -> Result<Vec<f32>, String> {
        (**self).masks(x)
    }
}

/// m8w's network with its transform, in pieces for [`crate::pieces::in_chunks`]: one transform's plans and
/// window serve every piece.
pub struct M8w<N> {
    net: N,
    stft: Centered,
}

impl<N: Masks + Sync> M8w<N> {
    pub fn new(net: N) -> Self {
        M8w { net, stft: Centered::new(NFFT, HOP) }
    }
}

impl<N: Masks + Sync> crate::pieces::Pieces for M8w<N> {
    /// Each channel's spectrogram and the network's input made of them.
    type Ready = ([Vec<Complex32>; 2], Vec<f32>);
    type Ran = Vec<f32>;

    fn segment(&self) -> usize {
        PIECE
    }

    fn stride(&self) -> usize {
        PIECE - OVERLAP
    }

    /// Flat, faded in and out over the overlap.
    fn weight(&self, i: usize) -> f32 {
        let fade = |i: usize| (i.min(OVERLAP - 1) + 1) as f32 / (OVERLAP + 1) as f32;
        fade(i).min(fade(PIECE - 1 - i))
    }

    fn prepare(&self, mix: [&[f32]; 2]) -> Self::Ready {
        let spec: [Vec<Complex32>; 2] = std::array::from_fn(|c| {
            let mut s = vec![Complex32::default(); FRAMES * BINS];
            self.stft.analyse(mix[c], &mut s);
            s
        });
        let x = (0..FRAMES * WIDTH)
            .map(|i| {
                let z = spec[i / 2 % 2][i / 4];
                if i % 2 == 0 { z.re } else { z.im }
            })
            .collect();
        (spec, x)
    }

    fn run(&self, (_, x): &Self::Ready) -> Option<Self::Ran> {
        self.net.masks(x).ok().filter(|m| m.len() == MASKS * FRAMES * WIDTH)
    }

    fn finish(&self, (spec, _): Self::Ready, m: Self::Ran) -> [[Vec<f32>; 2]; 4] {
        let mut stems: [[Vec<f32>; 2]; 4] = std::array::from_fn(|_| [vec![0.0; PIECE], vec![0.0; PIECE]]);
        let mut masked = vec![Complex32::default(); FRAMES * BINS];
        for (s, &to) in INTO.iter().enumerate() {
            for (c, z) in spec.iter().enumerate() {
                for (tf, y) in masked.iter_mut().enumerate() {
                    let j = (s * FRAMES * BINS + tf) * 4 + 2 * c;
                    *y = z[tf] * Complex32::new(m[j], m[j + 1]);
                }
                self.stft.synthesise(&masked, &mut stems[to][c]);
            }
        }
        stems
    }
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
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn pieces_cross_faded_give_the_mix_back_in_the_stem_its_mask_chose() {
        let n = PIECE * 2 + 1234;
        let l: Vec<f32> = (0..n).map(|i| (i as f32 * 0.013).sin() * 0.5).collect();
        let r: Vec<f32> = (0..n).map(|i| ((i * 7919) % 101) as f32 / 300.0 - 0.15).collect();
        let mut out = vec![[vec![0.0f32; n], vec![0.0f32; n]]; 4];
        let read = |s: usize, e: usize| [l[s..e].to_vec(), r[s..e].to_vec()];
        assert!(crate::pieces::in_chunks(&M8w::new(AllBass), n, read, PIECE + 99, n, 0, |_, parts| {
            for (o, p) in out.iter_mut().zip(&parts) {
                o[0].copy_from_slice(p[0]);
                o[1].copy_from_slice(p[1]);
            }
            true
        }));
        let worst = |a: &[f32], b: &dyn Fn(usize) -> f32| (0..n).map(|i| (a[i] - b(i)).abs()).fold(0.0, f32::max);
        for (c, x) in [&l, &r].into_iter().enumerate() {
            assert!(worst(&out[1][c], &|i| x[i]) < 1e-4, "bass");
            assert!(worst(&out[0][c], &|_| 0.0) < 1e-6, "drums");
            assert!(worst(&out[2][c], &|_| 0.0) < 1e-4, "other");
            assert!(worst(&out[3][c], &|_| 0.0) < 1e-6, "vocals");
        }
    }
}
