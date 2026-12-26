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

impl StemLoad {
    /// Measures a stem from its frames (left and right, -1..1) at `rate`, in 20 ms blocks: a block sounds
    /// above about -80 dBFS, and is the harder the more of its energy is in its sample-to-sample changes
    /// (high frequencies and noise) and the more it rises over the block before.
    pub fn measure(frames: impl Iterator<Item = [f32; 2]>, rate: u32) -> StemLoad {
        let block = (rate / 50).max(1) as usize;
        let (mut e, mut d, mut n) = (0f64, 0f64, 0usize);
        let (mut last, mut prev_e) = ([0f32; 2], 0f64);
        let (mut sounding, mut hard) = (0usize, 0f64);
        let mut finish = |e: f64, d: f64, prev_e: &mut f64| {
            let mean = e / block as f64;
            if mean > 1e-8 {
                sounding += 1;
                let bright = (d / e.max(1e-20) / 2.0).min(1.0).sqrt();
                let attack = if e > 8.0 * *prev_e { 0.5 } else { 0.0 };
                hard += 1.0 + 0.7 * bright + attack;
            }
            *prev_e = e;
        };
        for f in frames {
            for c in 0..2 {
                e += f64::from(f[c] * f[c]);
                let dd = f[c] - last[c];
                d += f64::from(dd * dd);
            }
            last = f;
            n += 1;
            if n == block {
                finish(e, d, &mut prev_e);
                (e, d, n) = (0.0, 0.0, 0);
            }
        }
        if n > 0 {
            finish(e, d, &mut prev_e);
        }
        let hardness = if sounding > 0 { (hard / sounding as f64) as f32 } else { 1.0 };
        StemLoad { sounding: sounding as f32 * block as f32 / rate as f32, hardness }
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
