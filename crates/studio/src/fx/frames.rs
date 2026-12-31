//! Sound taken apart into its frequencies and put together again, a hop at a time: what the effects that work on the
//! spectrum share.

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use crate::dsp::fast_sin;

/// Looks at the last frames of both sides four times over their length, hands each look's spectrum to an effect to
/// change, and adds what comes back up into sound again. Left alone, the sound comes out as it went in, late by the
/// length looked at. A sidechain can be looked at beside it.
pub struct Frames {
    size: usize,
    hop: usize,
    there: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
    /// The window on the way in, and on the way out with the scale of the way there and back in it.
    window: Vec<f32>,
    closing: Vec<f32>,
    /// Each side's last sound, and what is made of it, still adding up.
    heard: [Vec<f32>; 2],
    made: [Vec<f32>; 2],
    /// A sidechain's last sound, both of its sides as one, and its spectrum at the last look; empty without one.
    key: Vec<f32>,
    key_spectrum: Vec<Complex32>,
    /// Frames into the hop in hand.
    fill: usize,
    time: Vec<f32>,
    spectrum: Vec<Complex32>,
    scratch: Vec<Complex32>,
}

impl std::fmt::Debug for Frames {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Frames").field("size", &self.size).finish_non_exhaustive()
    }
}

impl Frames {
    /// Looks at `size` frames at a time, a power of two; `keyed` for one that looks at a sidechain as well.
    pub fn new(size: usize, keyed: bool) -> Self {
        let mut plan = RealFftPlanner::<f32>::new();
        let (there, back) = (plan.plan_fft_forward(size), plan.plan_fft_inverse(size));
        let scratch = vec![Complex32::default(); there.get_scratch_len().max(back.get_scratch_len())];
        // The root of a raised cosine, there and back; four of them over each other add up to two.
        let window: Vec<f32> = (0..size).map(|i| fast_sin(0.5 * (i as f32 + 0.5) / size as f32)).collect();
        Self {
            size,
            hop: size / 4,
            closing: window.iter().map(|w| w * 0.5 / size as f32).collect(),
            window,
            heard: [0, 1].map(|_| vec![0.0; size]),
            made: [0, 1].map(|_| vec![0.0; size]),
            key: vec![0.0; if keyed { size } else { 0 }],
            key_spectrum: if keyed { there.make_output_vec() } else { Vec::new() },
            fill: 0,
            time: there.make_input_vec(),
            spectrum: there.make_output_vec(),
            scratch,
            there,
            back,
        }
    }

    /// The frames between two looks.
    pub fn hop(&self) -> usize {
        self.hop
    }

    /// Plays a block through. Whenever a hop of new sound is in, `look` is given each side (0 and 1) and its
    /// spectrum to change, with the sidechain's spectrum at that moment (empty unless made for one).
    pub fn run(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        key: Option<(&[f32], &[f32])>,
        mut look: impl FnMut(usize, &mut [Complex32], &[Complex32]),
    ) {
        let (n, behind) = (left.len(), self.size - self.hop);
        let mut from = 0;
        while from < n {
            let m = (n - from).min(self.hop - self.fill);
            for ((x, heard), made) in [&mut *left, &mut *right].into_iter().zip(&mut self.heard).zip(&self.made) {
                let x = &mut x[from..from + m];
                heard[behind + self.fill..][..m].copy_from_slice(x);
                x.copy_from_slice(&made[self.fill..][..m]);
            }
            if !self.key.is_empty() {
                let to = &mut self.key[behind + self.fill..][..m];
                match key {
                    Some((l, r)) => {
                        for ((k, l), r) in to.iter_mut().zip(&l[from..]).zip(&r[from..]) {
                            *k = 0.5 * (l + r);
                        }
                    }
                    None => to.fill(0.0),
                }
            }
            self.fill += m;
            from += m;
            if self.fill == self.hop {
                self.fill = 0;
                self.turn(&mut look);
            }
        }
    }

    /// A hop of new sound is in: one look at the last frames of the sidechain and of each side.
    fn turn(&mut self, look: &mut impl FnMut(usize, &mut [Complex32], &[Complex32])) {
        let (hop, last) = (self.hop, self.size / 2);
        if !self.key.is_empty() {
            for ((t, x), w) in self.time.iter_mut().zip(&self.key).zip(&self.window) {
                *t = x * w;
            }
            // The lengths are the plan's own, which is all it could fail on.
            let _ = self.there.process_with_scratch(&mut self.time, &mut self.key_spectrum, &mut self.scratch);
            self.key.copy_within(hop.., 0);
        }
        for (side, (heard, made)) in self.heard.iter_mut().zip(&mut self.made).enumerate() {
            for ((t, x), w) in self.time.iter_mut().zip(&*heard).zip(&self.window) {
                *t = x * w;
            }
            let _ = self.there.process_with_scratch(&mut self.time, &mut self.spectrum, &mut self.scratch);
            look(side, &mut self.spectrum, &self.key_spectrum);
            (self.spectrum[0].im, self.spectrum[last].im) = (0.0, 0.0);
            let _ = self.back.process_with_scratch(&mut self.spectrum, &mut self.time, &mut self.scratch);
            made.copy_within(hop.., 0);
            made[self.size - hop..].fill(0.0);
            for ((m, t), w) in made.iter_mut().zip(&self.time).zip(&self.closing) {
                *m += t * w;
            }
            heard.copy_within(hop.., 0);
        }
    }

    pub fn clear(&mut self) {
        self.heard.iter_mut().chain(&mut self.made).for_each(|v| v.fill(0.0));
        self.key.fill(0.0);
        self.fill = 0;
    }
}

/// The outline of a spectrum: how loud each frequency is, and that evened out over its neighbours into soft hills.
#[derive(Debug)]
pub struct Outline {
    raw: Vec<f32>,
    even: Vec<f32>,
    spare: Vec<f32>,
    sums: Vec<f32>,
    /// Frequencies each side of one that count towards its place on the outline.
    reach: usize,
}

impl Outline {
    /// For spectra of `bins` frequencies, with hills about `2 * reach + 1` of them wide.
    pub fn new(bins: usize, reach: usize) -> Self {
        let line = vec![0.0; bins];
        Self { raw: line.clone(), even: line.clone(), spare: line, sums: vec![0.0; bins + 1], reach: reach.max(1) }
    }

    /// Sets how many frequencies each side of one count towards its place on the outline.
    pub fn reach(&mut self, reach: usize) {
        self.reach = reach.max(1);
    }

    /// How loud each frequency of `spectrum` is, and the outline over them.
    pub fn of(&mut self, spectrum: &[Complex32]) -> (&[f32], &[f32]) {
        for (raw, x) in self.raw.iter_mut().zip(spectrum) {
            *raw = level(*x);
        }
        // Three times over, the mean of the neighbours is a soft hill instead of a box.
        Self::spread(&self.raw, &mut self.even, &mut self.sums, self.reach);
        Self::spread(&self.even, &mut self.spare, &mut self.sums, self.reach);
        Self::spread(&self.spare, &mut self.even, &mut self.sums, self.reach);
        (&self.raw, &self.even)
    }

    /// Each value of `from` becomes the mean of those up to `reach` each side of it, in `to`.
    fn spread(from: &[f32], to: &mut [f32], sums: &mut [f32], reach: usize) {
        sums[0] = 0.0;
        for (k, v) in from.iter().enumerate() {
            sums[k + 1] = sums[k] + v;
        }
        for (k, o) in to.iter_mut().enumerate() {
            let (a, b) = (k.saturating_sub(reach), (k + reach + 1).min(from.len()));
            *o = (sums[b] - sums[a]) / (b - a) as f32;
        }
    }
}

/// How loud a frequency is. The library's own length takes care of numbers no sound has, at ten times the cost.
#[inline]
pub fn level(x: Complex32) -> f32 {
    x.norm_sqr().sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::MOST;
    use crate::fx::testkit::*;

    #[test]
    fn an_outline_follows_the_hills_and_not_the_lines() {
        // Lines four apart under a hill around the 100th frequency.
        let hill = |k: usize| 1.0 / (1.0 + ((k as f32 - 100.0) / 20.0).powi(2));
        let lines: Vec<Complex32> =
            (0..257).map(|k| Complex32::new(0.0, if k % 4 == 0 { hill(k) } else { 0.0 })).collect();
        let mut outline = Outline::new(257, 4);
        let (raw, even) = outline.of(&lines);
        assert_eq!((raw[100], raw[101]), (1.0, 0.0));
        // A quarter of the frequencies sound, so the outline lies at a quarter of the hill, smoothly.
        for k in (60..140).step_by(7) {
            assert!((even[k] / (0.25 * hill(k)) - 1.0).abs() < 0.12, "{k}: {} {}", even[k], 0.25 * hill(k));
            assert!((even[k + 1] - even[k]).abs() < 0.01);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn left_alone_the_sound_comes_out_as_it_went_in_and_the_sidechain_is_seen() {
        let mut frames = Frames::new(1024, true);
        let mut noise = crate::dsp::Noise::default();
        let x: Vec<f32> = (0..9600).map(|_| noise.white() * 0.3).collect();
        let key = sine(3000.0, 0.5, 9600);
        let (mut l, mut r) = (x.clone(), x.clone());
        let (mut looks, mut top) = (0, 0);
        for (at, (l, r)) in l.chunks_mut(MOST).zip(r.chunks_mut(MOST)).enumerate() {
            let key = &key[at * MOST..][..l.len()];
            frames.run(l, r, Some((key, key)), |_, spectrum, key| {
                looks += 1;
                assert_eq!((spectrum.len(), key.len()), (513, 513));
                top = (0..key.len()).max_by(|a, b| level(key[*a]).total_cmp(&level(key[*b]))).unwrap();
            });
        }
        // 3 kHz is the 64th of 512 steps to 24 kHz, and each of two sides is looked at every 256 frames.
        assert_eq!((top, looks, frames.hop()), (64, 2 * (9600 / 256), 256));
        // Late by the 1024 frames looked at.
        let off = l[2048..].iter().zip(&x[1024..]).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(off < 1e-4 && l == r, "{off}");
    }
}
