//! The forward MDCT of CELT's low-overlap window, through a DCT-IV on a quarter-size complex FFT.

use crate::tables::WINDOW;

#[derive(Clone, Copy, Debug, Default)]
struct C {
    r: f32,
    i: f32,
}

impl C {
    fn mul(self, o: C) -> C {
        C { r: self.r * o.r - self.i * o.i, i: self.r * o.i + self.i * o.r }
    }
    fn add(self, o: C) -> C {
        C { r: self.r + o.r, i: self.i + o.i }
    }
}

/// A mixed-radix FFT of one size.
#[derive(Debug)]
struct Fft {
    n: usize,
    factors: Vec<usize>,
    twiddles: Vec<C>,
}

impl Fft {
    fn new(n: usize) -> Fft {
        let mut factors = Vec::new();
        let mut m = n;
        for p in [4, 2, 3, 5] {
            while m.is_multiple_of(p) {
                factors.push(p);
                m /= p;
            }
        }
        assert_eq!(m, 1, "FFT size {n} has a factor above 5");
        let twiddles = (0..n)
            .map(|k| {
                let a = -2.0 * std::f64::consts::PI * k as f64 / n as f64;
                C { r: a.cos() as f32, i: a.sin() as f32 }
            })
            .collect();
        Fft { n, factors, twiddles }
    }

    fn run(&self, x: &[C], out: &mut [C], scratch: &mut Vec<C>) {
        self.step(x, 1, out, &self.factors, 1, scratch);
    }

    fn step(&self, x: &[C], stride: usize, out: &mut [C], factors: &[usize], tw: usize, scratch: &mut Vec<C>) {
        let n = out.len();
        if n == 1 {
            out[0] = x[0];
            return;
        }
        let p = factors[0];
        let m = n / p;
        for q in 0..p {
            self.step(&x[q * stride..], stride * p, &mut out[q * m..(q + 1) * m], &factors[1..], tw * p, scratch);
        }
        scratch.clear();
        scratch.extend_from_slice(out);
        for k in 0..m {
            for r in 0..p {
                let mut acc = C::default();
                for q in 0..p {
                    let w = self.twiddles[(q * (k + r * m) * tw) % self.n];
                    acc = acc.add(scratch[q * m + k].mul(w));
                }
                out[k + r * m] = acc;
            }
        }
    }
}

/// The MDCT of one block size: `l` coefficients from `2 l` windowed samples, scaled so the
/// decoder's unscaled inverse gives the samples back.
#[derive(Debug)]
pub(crate) struct Mdct {
    l: usize,
    fft: Fft,
    pre: Vec<C>,
    post: Vec<C>,
    scale: f32,
}

impl Mdct {
    pub(crate) fn new(l: usize) -> Mdct {
        let tw = |k: usize, off: f64| {
            let a = -std::f64::consts::PI * (k as f64 + off) / l as f64;
            C { r: a.cos() as f32, i: a.sin() as f32 }
        };
        Mdct {
            l,
            fft: Fft::new(l / 2),
            pre: (0..l / 2).map(|n| tw(n, 0.25)).collect(),
            post: (0..l / 2).map(|k| tw(k, 0.0)).collect(),
            scale: 2.0 / l as f32,
        }
    }

    /// The MDCT of the block `input` (`l + 120` samples: the overlap rising, the middle, the overlap
    /// falling), with the zeros of the low-overlap window around it implied, into `out[k * stride]`.
    pub(crate) fn forward(&self, input: &[f32], out: &mut [f32], stride: usize) {
        let l = self.l;
        let ov = WINDOW.len();
        let pad = (l - ov) / 2;
        // The windowed 2l samples, zero outside the input.
        let z = |n: usize| -> f32 {
            if n < pad || n >= pad + l + ov {
                return 0.0;
            }
            let m = n - pad;
            let w = if m < ov {
                WINDOW[m]
            } else if m >= l {
                WINDOW[ov - 1 - (m - l)]
            } else {
                1.0
            };
            input[m] * w
        };
        let h = l / 2;
        let u =
            |n: usize| -> f32 { if n < h { -z(3 * h - 1 - n) - z(3 * h + n) } else { z(n - h) - z(3 * h - 1 - n) } };
        let v: Vec<C> = (0..h).map(|n| C { r: u(2 * n), i: u(l - 1 - 2 * n) }.mul(self.pre[n])).collect();
        let mut big = vec![C::default(); h];
        let mut scratch = Vec::with_capacity(h);
        self.fft.run(&v, &mut big, &mut scratch);
        for k in 0..h {
            let w = big[k].mul(self.post[k]);
            out[2 * k * stride] = w.r * self.scale;
            out[(l - 1 - 2 * k) * stride] = -w.i * self.scale;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fast_mdct_is_the_textbook_one() {
        for l in [120usize, 960] {
            let mdct = Mdct::new(l);
            let input: Vec<f32> = (0..l + 120).map(|n| ((n * 7919 % 113) as f32 / 56.0) - 1.0).collect();
            let mut out = vec![0.0; l];
            mdct.forward(&input, &mut out, 1);
            out.iter_mut().for_each(|v| *v *= l as f32 / 2.0);
            let pad = (l - 120) / 2;
            let z: Vec<f64> = (0..2 * l)
                .map(|n| {
                    if n < pad || n >= pad + l + 120 {
                        return 0.0;
                    }
                    let m = n - pad;
                    let w = if m < 120 {
                        WINDOW[m]
                    } else if m >= l {
                        WINDOW[119 - (m - l)]
                    } else {
                        1.0
                    };
                    f64::from(input[m] * w)
                })
                .collect();
            for k in (0..l).step_by(37) {
                let n0 = 0.5 + l as f64 / 2.0;
                let want: f64 = (0..2 * l)
                    .map(|n| z[n] * (std::f64::consts::PI / l as f64 * (n as f64 + n0) * (k as f64 + 0.5)).cos())
                    .sum();
                assert!((want - f64::from(out[k])).abs() < 1e-2 * (1.0 + want.abs()), "{l} {k} {want} {}", out[k]);
            }
        }
    }
}
