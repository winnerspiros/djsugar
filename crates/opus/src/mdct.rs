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
    fn sub(self, o: C) -> C {
        C { r: self.r - o.r, i: self.i - o.i }
    }
}

/// The largest FFT here: a quarter of the 20 ms frame's MDCT.
const MAX_FFT: usize = 480;

/// A mixed-radix Stockham FFT of one size: each pass reads one buffer and writes the other in order, with
/// its twiddles laid out in the order it reads them and butterflies written out for radices 2 to 5.
#[derive(Debug)]
struct Fft {
    n: usize,
    /// Each pass's radix, and where its twiddles start.
    passes: Vec<(usize, usize)>,
    twiddles: Vec<C>,
}

fn cis(a: f64) -> C {
    C { r: a.cos() as f32, i: a.sin() as f32 }
}

impl Fft {
    fn new(n: usize) -> Fft {
        assert!(n <= MAX_FFT && 2 * n <= 960);
        let mut factors = Vec::new();
        let mut m = n;
        for p in [4, 2, 3, 5] {
            while m.is_multiple_of(p) {
                factors.push(p);
                m /= p;
            }
        }
        assert_eq!(m, 1, "FFT size {n} has a factor above 5");
        let mut passes = Vec::new();
        let mut twiddles = Vec::new();
        let mut l = 1;
        for &p in &factors {
            passes.push((p, twiddles.len()));
            for k in 0..l {
                for r in 1..p {
                    twiddles.push(cis(-2.0 * std::f64::consts::PI * (r * k) as f64 / (l * p) as f64));
                }
            }
            l *= p;
        }
        Fft { n, passes, twiddles }
    }

    /// The DFT of `x` in place.
    fn run(&self, x: &mut [C]) {
        let n = self.n;
        let mut work = [C::default(); MAX_FFT];
        let (mut a, mut b): (&mut [C], &mut [C]) = (x, &mut work[..n]);
        let mut l = 1;
        let mut in_x = true;
        for &(p, tw) in &self.passes {
            let q = n / p;
            let t = &self.twiddles[tw..];
            for (j, k) in (0..q / l).flat_map(|g| (0..l).map(move |k| (g * l + k, k))) {
                let w = &t[k * (p - 1)..k * (p - 1) + p - 1];
                let base = (j - k) * p + k;
                match p {
                    2 => {
                        let v0 = a[j];
                        let v1 = a[j + q].mul(w[0]);
                        b[base] = v0.add(v1);
                        b[base + l] = v0.sub(v1);
                    }
                    3 => {
                        let v0 = a[j];
                        let v1 = a[j + q].mul(w[0]);
                        let v2 = a[j + 2 * q].mul(w[1]);
                        let s = v1.add(v2);
                        let d = v1.sub(v2);
                        const S3: f32 = 0.866_025_4;
                        let m = C { r: v0.r - 0.5 * s.r, i: v0.i - 0.5 * s.i };
                        b[base] = v0.add(s);
                        b[base + l] = C { r: m.r + S3 * d.i, i: m.i - S3 * d.r };
                        b[base + 2 * l] = C { r: m.r - S3 * d.i, i: m.i + S3 * d.r };
                    }
                    4 => {
                        let v0 = a[j];
                        let v1 = a[j + q].mul(w[0]);
                        let v2 = a[j + 2 * q].mul(w[1]);
                        let v3 = a[j + 3 * q].mul(w[2]);
                        let (s02, d02) = (v0.add(v2), v0.sub(v2));
                        let (s13, d13) = (v1.add(v3), v1.sub(v3));
                        // -i times d13
                        let r13 = C { r: d13.i, i: -d13.r };
                        b[base] = s02.add(s13);
                        b[base + l] = d02.add(r13);
                        b[base + 2 * l] = s02.sub(s13);
                        b[base + 3 * l] = d02.sub(r13);
                    }
                    _ => {
                        let v = [
                            a[j],
                            a[j + q].mul(w[0]),
                            a[j + 2 * q].mul(w[1]),
                            a[j + 3 * q].mul(w[2]),
                            a[j + 4 * q].mul(w[3]),
                        ];
                        const C1: f32 = 0.309_017;
                        const C2: f32 = -0.809_017;
                        const S1: f32 = 0.951_056_5;
                        const S2: f32 = 0.587_785_25;
                        let (s14, d14) = (v[1].add(v[4]), v[1].sub(v[4]));
                        let (s23, d23) = (v[2].add(v[3]), v[2].sub(v[3]));
                        b[base] = v[0].add(s14).add(s23);
                        let m1 = C { r: v[0].r + C1 * s14.r + C2 * s23.r, i: v[0].i + C1 * s14.i + C2 * s23.i };
                        let m2 = C { r: v[0].r + C2 * s14.r + C1 * s23.r, i: v[0].i + C2 * s14.i + C1 * s23.i };
                        let n1 = C { r: S1 * d14.r + S2 * d23.r, i: S1 * d14.i + S2 * d23.i };
                        let n2 = C { r: S2 * d14.r - S1 * d23.r, i: S2 * d14.i - S1 * d23.i };
                        // m - i n and m + i n
                        b[base + l] = C { r: m1.r + n1.i, i: m1.i - n1.r };
                        b[base + 4 * l] = C { r: m1.r - n1.i, i: m1.i + n1.r };
                        b[base + 2 * l] = C { r: m2.r + n2.i, i: m2.i - n2.r };
                        b[base + 3 * l] = C { r: m2.r - n2.i, i: m2.i + n2.r };
                    }
                }
            }
            l *= p;
            std::mem::swap(&mut a, &mut b);
            in_x = !in_x;
        }
        if !in_x {
            b.copy_from_slice(a);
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
        let mut z = [0f32; 2 * 960];
        let z = &mut z[..2 * l];
        let (rise, rest) = z[pad..pad + l + ov].split_at_mut(ov);
        let (mid, fall) = rest.split_at_mut(l - ov);
        for ((z, x), w) in rise.iter_mut().zip(&input[..ov]).zip(&WINDOW) {
            *z = x * w;
        }
        mid.copy_from_slice(&input[ov..l]);
        for ((z, x), w) in fall.iter_mut().zip(&input[l..l + ov]).zip(WINDOW.iter().rev()) {
            *z = x * w;
        }
        let h = l / 2;
        let u =
            |n: usize| -> f32 { if n < h { -z[3 * h - 1 - n] - z[3 * h + n] } else { z[n - h] - z[3 * h - 1 - n] } };
        let mut v = [C::default(); MAX_FFT];
        let v = &mut v[..h];
        for (n, c) in v.iter_mut().enumerate() {
            *c = C { r: u(2 * n), i: u(l - 1 - 2 * n) }.mul(self.pre[n]);
        }
        self.fft.run(v);
        for k in 0..h {
            let w = v[k].mul(self.post[k]);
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
