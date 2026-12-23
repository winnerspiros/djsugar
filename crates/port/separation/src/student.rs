//! DJ Sugar's own stems model (v2) around its network: the 48 kHz spectrum laid out as the network takes it
//! (nets_v2.stem_in), its masks laid back (nets_v2.stem_out) and multiplied into the mix, and the stems' sound.

use realfft::num_complex::Complex32;

use crate::chunks;
use crate::stft::Centered;

/// The rate the model was trained at.
pub const RATE: u32 = 48_000;
pub const NFFT: usize = 2048;
pub const HOP: usize = 512;
/// Spectrum frames in a piece (8.19 s), and the frames of sound that give exactly as many.
pub const FRAMES: usize = 768;
pub const SEGMENT: usize = (FRAMES - 1) * HOP;
/// Bins the network sees: the transform's, less the top one.
pub const BINS: usize = NFFT / 2;
/// Bins grouped into one row of the network's input, as channels.
pub const GROUP: usize = 8;
/// `(first bin, end bin, bins a band)` of the network's bands; those narrower than a group get rows of their own.
pub const REGIONS: [(usize, usize, usize); 5] =
    [(0, 32, 2), (32, 128, 4), (128, 256, 8), (256, 512, 16), (512, 1024, 32)];
/// The narrow bands: each a row of its group of bins around it.
pub const FINE: usize = 40;
/// Rows of the network's input: every group of bins, then the narrow bands'.
pub const ROWS: usize = BINS / GROUP + FINE;
/// Masks: four stems, each a complex mask of each channel (a, b), every bin.
pub const MASKS: usize = 16;
/// The network's input `[1, 4 * GROUP, ROWS, FRAMES]` and output `[1, MASKS * GROUP, BINS / GROUP, FRAMES]`.
pub const INPUT: [usize; 4] = [1, 4 * GROUP, ROWS, FRAMES];
pub const OUTPUT: [usize; 4] = [1, MASKS * GROUP, BINS / GROUP, FRAMES];

/// The bins of each narrow band's row: [`GROUP`] around its centre, kept inside the spectrum (nets_v2.stem_ctx_index).
pub fn ctx_index() -> Vec<[usize; GROUP]> {
    let mut rows = Vec::with_capacity(FINE);
    for (a, b, w) in REGIONS.into_iter().filter(|r| r.2 < GROUP) {
        for lo in (a..b).step_by(w) {
            let first = (lo + w / 2).saturating_sub(GROUP / 2).min(BINS - GROUP);
            rows.push(std::array::from_fn(|j| first + j));
        }
    }
    rows
}

/// The network's input from a spectrum `[4][BINS][frames]` (left re, left im, right re, right im): channel
/// `c * GROUP + j` of row `r` is bin `GROUP * r + j` of `c`, or bin `ctx[k][j]` on the narrow band row `BINS/GROUP + k`.
pub fn lay_in(spec: &[f32], ctx: &[[usize; GROUP]], frames: usize) -> Vec<f32> {
    let rows = BINS / GROUP + ctx.len();
    let mut x = vec![0.0; 4 * GROUP * rows * frames];
    for c in 0..4 {
        for j in 0..GROUP {
            let to = (c * GROUP + j) * rows;
            let bins = (0..BINS / GROUP).map(|r| GROUP * r + j).chain(ctx.iter().map(|k| k[j]));
            for (r, f) in bins.enumerate() {
                let from = (c * BINS + f) * frames;
                x[(to + r) * frames..(to + r + 1) * frames].copy_from_slice(&spec[from..from + frames]);
            }
        }
    }
    x
}

/// The masks `[MASKS][bins][frames]` from the network's output `[MASKS * GROUP][bins / GROUP][frames]`: bin
/// `GROUP * g + j` of mask `m` is row `g` of channel `m * GROUP + j`.
pub fn lay_out(y: &[f32], bins: usize, frames: usize) -> Vec<f32> {
    let groups = bins / GROUP;
    let mut masks = vec![0.0; MASKS * bins * frames];
    for m in 0..MASKS {
        for j in 0..GROUP {
            for g in 0..groups {
                let from = ((m * GROUP + j) * groups + g) * frames;
                let to = (m * bins + GROUP * g + j) * frames;
                masks[to..to + frames].copy_from_slice(&y[from..from + frames]);
            }
        }
    }
    masks
}

/// Each stem's spectrum, in place of its masks: stem `k`, channel `c` is `(a + ib)(mix re + i mix im)` with `a, b`
/// masks `4k + 2c`, `4k + 2c + 1`, which take its real and imaginary parts (nets_v2.apply_masks).
pub fn apply(masks: &mut [f32], spec: &[f32], bins: usize, frames: usize) {
    let n = bins * frames;
    for k in 0..4 {
        for c in 0..2 {
            let (re, im) = ((4 * k + 2 * c) * n, (4 * k + 2 * c + 1) * n);
            for i in 0..n {
                let (a, b) = (masks[re + i], masks[im + i]);
                let (xr, xi) = (spec[2 * c * n + i], spec[(2 * c + 1) * n + i]);
                masks[re + i] = a * xr - b * xi;
                masks[im + i] = a * xi + b * xr;
            }
        }
    }
}

/// The model's network on one piece: [`INPUT`] in, [`OUTPUT`] out.
pub trait Network {
    fn run(&self, input: &[f32]) -> Option<Vec<f32>>;
}

/// The model as [`chunks::separate`] runs it: the network with the transforms around it.
pub struct Around<'a, N> {
    net: &'a N,
    stft: Centered,
    ctx: Vec<[usize; GROUP]>,
}

impl<'a, N> Around<'a, N> {
    pub fn new(net: &'a N) -> Self {
        Around { net, stft: Centered::new(NFFT, HOP), ctx: ctx_index() }
    }
}

impl<N: Network + Sync> chunks::Model for Around<'_, N> {
    /// The piece's spectrum and the network's input from it.
    type Piece = (Vec<f32>, Vec<f32>);
    /// The network's masks.
    type Out = Vec<f32>;
    const SEGMENT: usize = SEGMENT;

    fn prepare(&self, mix: Vec<f32>) -> Self::Piece {
        let all = self.stft.bins();
        let mut bins = vec![Complex32::default(); FRAMES * all];
        let mut spec = vec![0.0; 4 * BINS * FRAMES];
        for (c, x) in mix.chunks_exact(SEGMENT).enumerate() {
            self.stft.analyse(x, &mut bins);
            for (t, frame) in bins.chunks_exact(all).enumerate() {
                for (f, z) in frame[..BINS].iter().enumerate() {
                    spec[(2 * c * BINS + f) * FRAMES + t] = z.re;
                    spec[((2 * c + 1) * BINS + f) * FRAMES + t] = z.im;
                }
            }
        }
        let input = lay_in(&spec, &self.ctx, FRAMES);
        (spec, input)
    }

    fn run(&self, (_, input): &Self::Piece) -> Option<Self::Out> {
        self.net.run(input).filter(|y| y.len() == OUTPUT.iter().product::<usize>())
    }

    fn finish(&self, (spec, _): Self::Piece, y: Self::Out) -> [[Vec<f32>; 2]; 4] {
        let mut stems = lay_out(&y, BINS, FRAMES);
        drop(y);
        apply(&mut stems, &spec, BINS, FRAMES);
        let all = self.stft.bins();
        let mut bins = vec![Complex32::default(); FRAMES * all];
        std::array::from_fn(|k| {
            std::array::from_fn(|c| {
                let (re, im) = ((4 * k + 2 * c) * BINS * FRAMES, (4 * k + 2 * c + 1) * BINS * FRAMES);
                for (t, frame) in bins.chunks_exact_mut(all).enumerate() {
                    for (f, z) in frame[..BINS].iter_mut().enumerate() {
                        *z = Complex32::new(stems[re + f * FRAMES + t], stems[im + f * FRAMES + t]);
                    }
                    frame[BINS] = Complex32::default();
                }
                let mut wave = vec![0.0; SEGMENT];
                self.stft.synthesise(&bins, &mut wave);
                wave
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fixture of `tests/student/` as numbers: u16 source positions, or f32 values.
    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/student/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    fn u16s(name: &str) -> Vec<usize> {
        fixture(name).chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).collect()
    }

    fn f32s(name: &str) -> Vec<f32> {
        fixture(name).chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
    }

    /// nets_v2.stem_ctx_index as stems.json lists it, flat.
    #[test]
    fn the_narrow_bands_take_the_bins_python_gives_them() {
        let ours: Vec<usize> = ctx_index().into_iter().flatten().collect();
        assert_eq!(ours, u16s("ctx_index.u16"));
        assert_eq!(ROWS, 168);
    }

    /// nets_v2.stem_in on a spectrum of 2 frames holding each value's own position: the position each input took.
    #[test]
    fn the_input_is_laid_out_as_python_lays_it() {
        let frames = 2;
        let spec: Vec<f32> = (0..4 * BINS * frames).map(|i| i as f32).collect();
        let ours: Vec<usize> = lay_in(&spec, &ctx_index(), frames).into_iter().map(|v| v as usize).collect();
        assert_eq!(ours, u16s("stem_in_t2.u16"));
    }

    /// nets_v2.stem_out on an output of 1 frame holding each value's own position.
    #[test]
    fn the_masks_are_laid_back_as_python_lays_them() {
        let y: Vec<f32> = (0..MASKS * BINS).map(|i| i as f32).collect();
        let ours: Vec<usize> = lay_out(&y, BINS, 1).into_iter().map(|v| v as usize).collect();
        assert_eq!(ours, u16s("stem_out_t1.u16"));
    }

    /// nets_v2.apply_masks on random masks and spectrum of 8 bins and 3 frames.
    #[test]
    fn the_masks_multiply_the_mix_as_python_does() {
        let (bins, frames) = (8, 3);
        let mut masks = f32s("apply_masks.f32");
        let spec = f32s("apply_spec.f32");
        apply(&mut masks, &spec, bins, frames);
        let want = f32s("apply_out.f32");
        let off = masks.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(masks.len() == want.len() && off < 1e-6, "{off}");
    }

    /// Gives all of the mix to the vocals: masks a = 1, b = 0 for them alone.
    struct Vocals;

    impl Network for Vocals {
        fn run(&self, _: &[f32]) -> Option<Vec<f32>> {
            let mut y = vec![0.0; OUTPUT.iter().product()];
            let per = BINS * FRAMES;
            y[12 * per..13 * per].fill(1.0);
            y[14 * per..15 * per].fill(1.0);
            Some(y)
        }
    }

    #[test]
    fn the_stems_put_the_track_back_together() {
        let len = SEGMENT + 54_321;
        let l: Vec<f32> = (0..len).map(|i| (i as f32 * 0.031).sin() * 0.5).collect();
        let r: Vec<f32> = (0..len).map(|i| (i as f32 * 0.0021).sin() * 0.3).collect();
        let mut got = [vec![0.0f32; len], vec![0.0f32; len]];
        let mut other = 0.0f32;
        let read = |s: usize, e: usize| [l[s..e].to_vec(), r[s..e].to_vec()];
        assert!(chunks::separate(&Around::new(&Vocals), len, read, 0, len, 0, |_, p| {
            got = [p[3][0].to_vec(), p[3][1].to_vec()];
            other = p[2].iter().flat_map(|c| c.iter()).fold(0.0, |m, x| m.max(x.abs()));
            true
        }));
        let worst = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
        assert!(worst(&got[0], &l) < 1e-4 && worst(&got[1], &r) < 1e-4, "{}", worst(&got[0], &l));
        assert!(other < 1e-4, "{other}");
    }
}
