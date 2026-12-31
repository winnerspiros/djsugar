//! The forward MDCT of a block, folded into a DCT-IV and taken through a complex FFT of half its size.

use std::f64::consts::PI;

/// The transform of blocks of `2 * m` samples into `m` lines, `m` a power of two.
#[derive(Debug)]
pub(crate) struct Mdct {
    m: usize,
    /// Turns before and after the FFT, scaled so that the decoder's plain sum gives the samples back.
    turn: Vec<[f32; 2]>,
    /// The FFT's own turns, for its largest pass.
    wheel: Vec<[f32; 2]>,
    /// Where each FFT input goes, its bits reversed.
    order: Vec<u16>,
    work: Vec<[f32; 2]>,
}

fn mul(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] * b[0] - a[1] * b[1], a[0] * b[1] + a[1] * b[0]]
}

impl Mdct {
    pub(crate) fn new(m: usize) -> Mdct {
        assert!(m.is_power_of_two() && m >= 8);
        let half = m / 2;
        let at = |a: f64, g: f64| [(a.cos() * g) as f32, (a.sin() * g) as f32];
        let scale = (2.0 / m as f64).sqrt();
        Mdct {
            m,
            turn: (0..half).map(|i| at(-PI * (i as f64 + 0.125) / m as f64, scale)).collect(),
            wheel: (0..half / 2).map(|i| at(-2.0 * PI * i as f64 / half as f64, 1.0)).collect(),
            order: (0..half).map(|i| (i.reverse_bits() >> (usize::BITS - half.trailing_zeros())) as u16).collect(),
            work: vec![[0.0; 2]; half],
        }
    }

    /// The `m` lines of `x`, a windowed block of `2 * m` samples.
    pub(crate) fn forward(&mut self, x: &[f32], out: &mut [f32]) {
        let (m, half) = (self.m, self.m / 2);
        let x = &x[..2 * m];
        // The block's four quarters fold into `m` samples; the pairs taken here are the DCT-IV's from both ends.
        let fold = |i: usize| {
            if i < half { -x[3 * half - 1 - i] - x[3 * half + i] } else { x[i - half] - x[3 * half - 1 - i] }
        };
        for (i, &o) in self.order.iter().enumerate() {
            self.work[usize::from(o)] = mul([fold(2 * i), fold(m - 1 - 2 * i)], self.turn[i]);
        }
        self.fft();
        for i in 0..half {
            let y = mul(self.work[i], self.turn[i]);
            out[2 * i] = y[0];
            out[m - 1 - 2 * i] = -y[1];
        }
    }

    fn fft(&mut self) {
        let n = self.work.len();
        let mut size = 1;
        while size < n {
            let step = n / (2 * size);
            for pair in self.work.chunks_exact_mut(2 * size) {
                let (a, b) = pair.split_at_mut(size);
                for (k, (a, b)) in a.iter_mut().zip(b).enumerate() {
                    let t = mul(*b, self.wheel[k * step]);
                    (*a, *b) = ([a[0] + t[0], a[1] + t[1]], [a[0] - t[0], a[1] - t[1]]);
                }
            }
            size *= 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_gives_the_lines_the_definition_gives() {
        for m in [8, 16, 128] {
            let mut seed = 7u32;
            let x: Vec<f32> = (0..2 * m)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 8) as f32 / (1 << 23) as f32 - 1.0
                })
                .collect();
            let mut got = vec![0.0; m];
            Mdct::new(m).forward(&x, &mut got);
            for (k, g) in got.iter().enumerate() {
                let angle = |n: usize| PI / m as f64 * (n as f64 + 0.5 + m as f64 / 2.0) * (k as f64 + 0.5);
                let want: f64 = x.iter().enumerate().map(|(n, v)| f64::from(*v) * angle(n).cos()).sum();
                let want = want * 2.0 / m as f64;
                assert!((want - f64::from(*g)).abs() < 1e-4, "{m} lines, line {k}: {g} for {want}");
            }
        }
    }
}
