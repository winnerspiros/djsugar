//! One song's bit budget shared over its stems: the ones hard to code (drums, all attacks and noise) get more
//! than the bitrate, smooth or mostly silent ones less, and the four files together come to the same size.

/// How much a stem asks of the coder, measured on its sound before it is coded.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StemLoad {
    /// Seconds in which it sounds; near-silent frames cost the coder almost nothing.
    pub sounding: f32,
    /// How hard its sounding part is: about 1 for tones and smooth parts, up to 2 for noise and attacks.
    pub hardness: f32,
}

/// Measures a [`StemLoad`] from frames pushed one block at a time, in 20 ms blocks: a block sounds above
/// about -80 dBFS, and is the harder the more of its energy is in sample-to-sample changes (high
/// frequencies and noise) and the more it rises over the block before.
#[derive(Clone, Debug)]
pub struct LoadMeter {
    rate: u32,
    block: usize,
    e: f64,
    d: f64,
    n: usize,
    last: [f32; 2],
    prev_e: f64,
    sounding: usize,
    hard: f64,
}

impl LoadMeter {
    pub fn new(rate: u32) -> LoadMeter {
        let block = (rate / 50).max(1) as usize;
        LoadMeter { rate, block, e: 0.0, d: 0.0, n: 0, last: [0.0; 2], prev_e: 0.0, sounding: 0, hard: 0.0 }
    }

    pub fn push(&mut self, l: &[f32], r: &[f32]) {
        for (&a, &b) in l.iter().zip(r) {
            let f = [a, b];
            for c in 0..2 {
                self.e += f64::from(f[c] * f[c]);
                let dd = f[c] - self.last[c];
                self.d += f64::from(dd * dd);
            }
            self.last = f;
            self.n += 1;
            if self.n == self.block {
                self.close();
            }
        }
    }

    fn close(&mut self) {
        if self.e / self.block as f64 > 1e-8 {
            self.sounding += 1;
            let bright = (self.d / self.e.max(1e-20) / 2.0).min(1.0).sqrt();
            let attack = if self.e > 8.0 * self.prev_e { 0.5 } else { 0.0 };
            self.hard += 1.0 + 0.7 * bright + attack;
        }
        self.prev_e = self.e;
        (self.e, self.d, self.n) = (0.0, 0.0, 0);
    }

    pub fn finish(mut self) -> StemLoad {
        if self.n > 0 {
            self.close();
        }
        let hardness = if self.sounding > 0 { (self.hard / self.sounding as f64) as f32 } else { 1.0 };
        StemLoad { sounding: (self.sounding * self.block) as f32 / self.rate as f32, hardness }
    }
}

impl StemLoad {
    /// Measures a stem from its frames (left and right, -1..1) at `rate`; see [`LoadMeter`].
    pub fn measure(frames: impl Iterator<Item = [f32; 2]>, rate: u32) -> StemLoad {
        let mut m = LoadMeter::new(rate);
        for f in frames {
            m.push(&f[..1], &f[1..]);
        }
        m.finish()
    }
}

/// Each stem's bitrate so the song takes the bytes it would with `bitrate` for every stem (each spending it
/// while it sounds), shared by hardness, within half to twice the bitrate.
pub fn share_bitrate(bitrate: u32, loads: &[StemLoad]) -> Vec<u32> {
    let budget: f64 = loads.iter().map(|l| f64::from(bitrate) * f64::from(l.sounding)).sum();
    let (lo, hi) = (f64::from(bitrate) * 0.5, f64::from(bitrate) * 2.0);
    let need: f64 = loads.iter().map(|l| f64::from(l.sounding) * f64::from(l.hardness)).sum();
    if need <= 0.0 {
        return vec![bitrate; loads.len()];
    }
    // The rate per unit of hardness, found by bisection so the clamped rates still spend the budget.
    let spend = |k: f64| -> f64 {
        loads.iter().map(|l| (k * f64::from(l.hardness)).clamp(lo, hi) * f64::from(l.sounding)).sum()
    };
    let (mut a, mut b) = (0.0, 4.0 * f64::from(bitrate));
    for _ in 0..40 {
        let m = 0.5 * (a + b);
        if spend(m) > budget { b = m } else { a = m }
    }
    loads.iter().map(|l| (a * f64::from(l.hardness)).clamp(lo, hi) as u32).collect()
}

/// [`share_bitrate`], then corrected by trial: each stem's `excerpt` (48 kHz) is coded at its share and
/// measured ([`crate::quality::audible`]), and stems that come out worse than the others weigh more, twice
/// over. The total stays that of `bitrate` for every stem.
pub fn share_by_trial(bitrate: u32, loads: &[StemLoad], excerpts: &[[Vec<f32>; 2]]) -> Vec<u32> {
    let mut loads = loads.to_vec();
    let mut rates = share_bitrate(bitrate, &loads);
    for _ in 0..2 {
        let heard: Vec<Option<f32>> = excerpts
            .iter()
            .zip(&rates)
            .map(|([l, r], &k)| (l.len() >= 9600).then(|| crate::quality::audible(l, r, k)))
            .collect();
        let known: Vec<f32> = heard.iter().flatten().copied().collect();
        if known.len() < 2 {
            break;
        }
        let mean = known.iter().sum::<f32>() / known.len() as f32;
        for (load, h) in loads.iter_mut().zip(&heard) {
            if let Some(h) = h {
                load.hardness *= ((h + 0.5) / (mean + 0.5)).sqrt().clamp(0.75, 1.35);
            }
        }
        rates = share_bitrate(bitrate, &loads);
    }
    rates
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_rates_spend_the_same_bytes_and_favour_the_hard_stem() {
        let loads = [
            StemLoad { sounding: 240.0, hardness: 1.8 },
            StemLoad { sounding: 240.0, hardness: 1.0 },
            StemLoad { sounding: 240.0, hardness: 1.2 },
            StemLoad { sounding: 120.0, hardness: 1.1 },
        ];
        let r = share_bitrate(112_000, &loads);
        assert!(r[0] > 112_000 && r[1] < 112_000, "{r:?}");
        let spent: f64 = r.iter().zip(&loads).map(|(r, l)| f64::from(*r) * f64::from(l.sounding)).sum();
        assert!((spent / (112_000.0 * 840.0) - 1.0).abs() < 0.01, "{spent}");
    }

    #[test]
    fn noise_measures_harder_than_a_tone() {
        let mut s = 1u32;
        let noise = (0..48_000).map(|_| {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = (s >> 8) as f32 / (1 << 24) as f32 - 0.5;
            [v, v]
        });
        let tone = (0..48_000).map(|t| [0.3 * (t as f32 * 0.02).sin(); 2]);
        let (n, t) = (StemLoad::measure(noise, 48_000), StemLoad::measure(tone, 48_000));
        assert!(n.hardness > t.hardness + 0.4, "{n:?} {t:?}");
        assert!((t.sounding - 1.0).abs() < 0.05);
    }
}
