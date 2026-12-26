//! Coding the normalised band shapes (RFC 6716 section 4.3.4): splits, stereo angles and
//! the bit rebalancing between halves, in the order and amounts the decoder expects.

use crate::alloc::{BITRES, bits2pulses, cache, get_pulses, log_n, pulses2bits};
use crate::pvq;
use crate::range::{Encoder, ilog};
use crate::tables::{EBANDS, EXP2_TABLE8, HADAMARD_ORDER, NB_BANDS};

const QTHETA_OFFSET: i32 = 4;
const QTHETA_OFFSET_TWOPHASE: i32 = 16;

fn frac_mul16(a: i32, b: i32) -> i32 {
    (16384 + (a as i16 as i32) * (b as i16 as i32)) >> 15
}

fn bitexact_cos(x: i32) -> i32 {
    let tmp = (4096 + x * x) >> 13;
    let x2 = tmp;
    let x2 = (32767 - x2) + frac_mul16(x2, -7651 + frac_mul16(x2, 8277 + frac_mul16(-626, x2)));
    1 + x2
}

fn bitexact_log2tan(isin: i32, icos: i32) -> i32 {
    let lc = ilog(icos as u32);
    let ls = ilog(isin as u32);
    let icos = icos << (15 - lc);
    let isin = isin << (15 - ls);
    (ls - lc) * (1 << 11) + frac_mul16(isin, frac_mul16(isin, -2597) + 7932)
        - frac_mul16(icos, frac_mul16(icos, -2597) + 7932)
}

/// The time-frequency change `tf_change` applied to a band of `blocks` short blocks, as
/// [`Ctx::quant_band`] applies it before coding, for the encoder to weigh the choices.
pub(crate) fn apply_tf(x: &mut [f32], tf_change: i32, blocks: usize) {
    let n = x.len();
    let mut tf = tf_change;
    let recombine = tf.max(0) as usize;
    for k in 0..recombine {
        haar1(x, n >> k, 1 << k);
    }
    let mut b = blocks >> recombine;
    let mut n_b = (n / blocks) << recombine;
    while n_b & 1 == 0 && tf < 0 {
        haar1(x, n_b, b);
        b <<= 1;
        n_b >>= 1;
        tf += 1;
    }
}

fn haar1(x: &mut [f32], n0: usize, stride: usize) {
    let s = std::f32::consts::FRAC_1_SQRT_2;
    for i in 0..stride {
        for j in 0..n0 >> 1 {
            let a = s * x[stride * 2 * j + i];
            let b = s * x[stride * (2 * j + 1) + i];
            x[stride * 2 * j + i] = a + b;
            x[stride * (2 * j + 1) + i] = a - b;
        }
    }
}

fn deinterleave_hadamard(x: &mut [f32], n0: usize, stride: usize, hadamard: bool) {
    let n = n0 * stride;
    let mut tmp = vec![0f32; n];
    for i in 0..stride {
        let row = if hadamard { HADAMARD_ORDER[stride.trailing_zeros() as usize - 1][i] } else { i };
        for j in 0..n0 {
            tmp[row * n0 + j] = x[j * stride + i];
        }
    }
    x[..n].copy_from_slice(&tmp);
}

fn compute_qn(n: i32, b: i32, offset: i32, pulse_cap: i32, stereo: bool) -> i32 {
    let mut n2 = 2 * n - 1;
    if stereo && n == 2 {
        n2 -= 1;
    }
    let qb = ((b + n2 * offset) / n2).min(b - pulse_cap - (4 << BITRES)).min(8 << BITRES);
    if qb < (1 << BITRES >> 1) {
        1
    } else {
        let qn = EXP2_TABLE8[(qb & 7) as usize] >> (14 - (qb >> BITRES));
        (qn + 1) >> 1 << 1
    }
}

/// The frame-wide state of the band sweep.
pub(crate) struct Ctx<'a> {
    pub(crate) enc: &'a mut Encoder,
    pub(crate) band: usize,
    pub(crate) intensity: usize,
    pub(crate) spread: usize,
    pub(crate) tf_change: i32,
    pub(crate) remaining_bits: i32,
    pub(crate) band_e: &'a [f32],
}

struct Split {
    imid: i32,
    iside: i32,
    delta: i32,
    itheta: i32,
    qalloc: i32,
}

fn stereo_itheta(x: &[f32], y: &[f32], stereo: bool) -> i32 {
    let (mut em, mut es) = (1e-15f32, 1e-15f32);
    for (a, b) in x.iter().zip(y) {
        if stereo {
            em += (a + b) * (a + b);
            es += (a - b) * (a - b);
        } else {
            em += a * a;
            es += b * b;
        }
    }
    let theta = es.sqrt().atan2(em.sqrt());
    (0.5 + 16384.0 * std::f32::consts::FRAC_2_PI * theta).floor() as i32
}

fn intensity_stereo(x: &mut [f32], y: &[f32], band_e: &[f32], band: usize) {
    let (l, r) = (band_e[band], band_e[band + NB_BANDS]);
    let norm = 1e-15 + (1e-15 + l * l + r * r).sqrt();
    let (a1, a2) = (l / norm, r / norm);
    for (a, b) in x.iter_mut().zip(y) {
        *a = a1 * *a + a2 * b;
    }
}

fn stereo_split(x: &mut [f32], y: &mut [f32]) {
    let s = std::f32::consts::FRAC_1_SQRT_2;
    for (a, b) in x.iter_mut().zip(y.iter_mut()) {
        let (l, r) = (s * *a, s * *b);
        *a = l + r;
        *b = r - l;
    }
}

impl Ctx<'_> {
    #[allow(clippy::too_many_arguments)]
    fn compute_theta(
        &mut self,
        x: &mut [f32],
        y: &mut [f32],
        b: &mut i32,
        blocks: usize,
        b0: usize,
        lm: i32,
        stereo: bool,
    ) -> Split {
        let n = x.len() as i32;
        let i = self.band;
        let pulse_cap = log_n(i) + lm * (1 << BITRES);
        let offset = (pulse_cap >> 1) - if stereo && n == 2 { QTHETA_OFFSET_TWOPHASE } else { QTHETA_OFFSET };
        let mut qn = compute_qn(n, *b, offset, pulse_cap, stereo);
        if stereo && i >= self.intensity {
            qn = 1;
        }
        let mut itheta = stereo_itheta(x, y, stereo);
        let tell = self.enc.tell_frac();
        if qn != 1 {
            itheta = (itheta * qn + 8192) >> 14;
            if stereo && n > 2 {
                let p0 = 3;
                let x0 = qn / 2;
                let ft = p0 * (x0 + 1) + x0;
                let xv = itheta;
                let (fl, fh) = if xv <= x0 {
                    (p0 * xv, p0 * (xv + 1))
                } else {
                    ((xv - 1 - x0) + (x0 + 1) * p0, (xv - x0) + (x0 + 1) * p0)
                };
                self.enc.encode(fl as u32, fh as u32, ft as u32);
            } else if b0 > 1 || stereo {
                self.enc.uint(itheta as u32, (qn + 1) as u32);
            } else {
                let ft = ((qn >> 1) + 1) * ((qn >> 1) + 1);
                let fs = if itheta <= qn >> 1 { itheta + 1 } else { qn + 1 - itheta };
                let fl = if itheta <= qn >> 1 {
                    itheta * (itheta + 1) >> 1
                } else {
                    ft - ((qn + 1 - itheta) * (qn + 2 - itheta) >> 1)
                };
                self.enc.encode(fl as u32, (fl + fs) as u32, ft as u32);
            }
            itheta = itheta * 16384 / qn;
            if stereo {
                if itheta == 0 {
                    intensity_stereo(x, y, self.band_e, i);
                } else {
                    stereo_split(x, y);
                }
            }
        } else if stereo {
            // No phase inversion: the side is dropped, the mid keeps both channels' energy.
            intensity_stereo(x, y, self.band_e, i);
            if *b > 2 << BITRES && self.remaining_bits > 2 << BITRES {
                self.enc.bit_logp(false, 2);
            }
            itheta = 0;
        }
        let _ = blocks;
        let qalloc = self.enc.tell_frac() - tell;
        *b -= qalloc;
        let (imid, iside, delta) = if itheta == 0 {
            (32767, 0, -16384)
        } else if itheta == 16384 {
            (0, 32767, 16384)
        } else {
            let imid = bitexact_cos(itheta);
            let iside = bitexact_cos(16384 - itheta);
            (imid, iside, frac_mul16((n - 1) << 7, bitexact_log2tan(iside, imid)))
        };
        Split { imid, iside, delta, itheta, qalloc }
    }

    fn quant_n1(&mut self, x: &[f32], y: Option<&[f32]>) {
        for v in std::iter::once(x).chain(y) {
            if self.remaining_bits >= 1 << BITRES {
                self.enc.bits(u32::from(v[0] < 0.0), 1);
                self.remaining_bits -= 1 << BITRES;
            }
        }
    }

    fn quant_partition(&mut self, x: &mut [f32], b: i32, blocks: usize, lm: i32) {
        let n = x.len();
        let i = self.band;
        let c = cache(i, lm);
        if lm != -1 && b > i32::from(c[c[0] as usize]) + 12 && n > 2 {
            let b0 = blocks;
            let half = n / 2;
            let lm = lm - 1;
            let blocks = (blocks + 1) >> 1;
            let (xs, ys) = x.split_at_mut(half);
            let mut b = b;
            let s = self.compute_theta(xs, ys, &mut b, blocks, b0, lm, false);
            let mut delta = s.delta;
            if b0 > 1 && (s.itheta & 0x3fff) != 0 {
                if s.itheta > 8192 {
                    delta -= delta >> (4 - lm);
                } else {
                    delta = (delta + ((half as i32) << BITRES >> (5 - lm))).min(0);
                }
            }
            let mut mbits = b.min((b - delta) / 2).max(0);
            let mut sbits = b - mbits;
            self.remaining_bits -= s.qalloc;
            let rebalance = self.remaining_bits;
            if mbits >= sbits {
                self.quant_partition(xs, mbits, blocks, lm);
                let r = mbits - (rebalance - self.remaining_bits);
                if r > 3 << BITRES && s.itheta != 0 {
                    sbits += r - (3 << BITRES);
                }
                self.quant_partition(ys, sbits, blocks, lm);
            } else {
                self.quant_partition(ys, sbits, blocks, lm);
                let r = sbits - (rebalance - self.remaining_bits);
                if r > 3 << BITRES && s.itheta != 16384 {
                    mbits += r - (3 << BITRES);
                }
                self.quant_partition(xs, mbits, blocks, lm);
            }
            let _ = (s.imid, s.iside);
            return;
        }
        let mut q = bits2pulses(i, lm, b);
        let mut curr = pulses2bits(i, lm, q);
        self.remaining_bits -= curr;
        while self.remaining_bits < 0 && q > 0 {
            self.remaining_bits += curr;
            q -= 1;
            curr = pulses2bits(i, lm, q);
            self.remaining_bits -= curr;
        }
        if q != 0 {
            pvq::quant(x, get_pulses(q) as usize, self.spread, blocks, self.enc);
        }
    }

    /// One channel's band of `x.len()` bins with `b` eighth bits over `blocks` short blocks.
    pub(crate) fn quant_band(&mut self, x: &mut [f32], b: i32, blocks: usize, lm: i32) {
        let n = x.len();
        if n == 1 {
            self.quant_n1(x, None);
            return;
        }
        let mut tf_change = self.tf_change;
        let long_blocks = blocks == 1;
        let mut n_b = n / blocks;
        let mut blocks = blocks;
        let recombine = tf_change.max(0) as usize;
        for k in 0..recombine {
            haar1(x, n >> k, 1 << k);
        }
        blocks >>= recombine;
        n_b <<= recombine;
        while n_b & 1 == 0 && tf_change < 0 {
            haar1(x, n_b, blocks);
            blocks <<= 1;
            n_b >>= 1;
            tf_change += 1;
        }
        if blocks > 1 {
            deinterleave_hadamard(x, n_b >> recombine, blocks << recombine, long_blocks);
        }
        self.quant_partition(x, b, blocks, lm);
    }

    pub(crate) fn quant_band_stereo(&mut self, x: &mut [f32], y: &mut [f32], b: i32, blocks: usize, lm: i32) {
        let n = x.len();
        if n == 1 {
            self.quant_n1(x, Some(y));
            return;
        }
        let mut b = b;
        let s = self.compute_theta(x, y, &mut b, blocks, blocks, lm, true);
        if n == 2 {
            let sbits = if s.itheta != 0 && s.itheta != 16384 { 1 << BITRES } else { 0 };
            let mbits = b - sbits;
            let c = s.itheta > 8192;
            self.remaining_bits -= s.qalloc + sbits;
            let (x2, y2): (&mut [f32], &mut [f32]) = if c { (y, x) } else { (x, y) };
            if sbits != 0 {
                let sign = x2[0] * y2[1] - x2[1] * y2[0] < 0.0;
                self.enc.bits(u32::from(sign), 1);
            }
            self.quant_band(x2, mbits, blocks, lm);
            return;
        }
        let mut mbits = b.min((b - s.delta) / 2).max(0);
        let mut sbits = b - mbits;
        self.remaining_bits -= s.qalloc;
        let rebalance = self.remaining_bits;
        if mbits >= sbits {
            self.quant_band(x, mbits, blocks, lm);
            let r = mbits - (rebalance - self.remaining_bits);
            if r > 3 << BITRES && s.itheta != 0 {
                sbits += r - (3 << BITRES);
            }
            self.quant_band(y, sbits, blocks, lm);
        } else {
            self.quant_band(y, sbits, blocks, lm);
            let r = sbits - (rebalance - self.remaining_bits);
            if r > 3 << BITRES && s.itheta != 16384 {
                mbits += r - (3 << BITRES);
            }
            self.quant_band(x, mbits, blocks, lm);
        }
    }
}

/// Codes every band's shape; `x` and `y` hold the normalised spectra of the two channels.
#[allow(clippy::too_many_arguments)]
pub(crate) fn quant_all_bands(
    enc: &mut Encoder,
    x: &mut [f32],
    y: &mut [f32],
    band_e: &[f32],
    pulses: &[i32; NB_BANDS],
    short_blocks: bool,
    spread: usize,
    dual_stereo: bool,
    intensity: usize,
    tf_res: &[i32; NB_BANDS],
    total_bits: i32,
    mut balance: i32,
    lm: i32,
    coded_bands: usize,
) {
    let m = 1usize << lm;
    let blocks = if short_blocks { m } else { 1 };
    let mut dual = dual_stereo;
    let mut ctx = Ctx { enc, band: 0, intensity, spread, tf_change: 0, remaining_bits: 0, band_e };
    for i in 0..NB_BANDS {
        let (lo, hi) = (m * EBANDS[i], m * EBANDS[i + 1]);
        let tell = ctx.enc.tell_frac();
        if i != 0 {
            balance -= tell;
        }
        let remaining = total_bits - tell - 1;
        ctx.remaining_bits = remaining;
        ctx.band = i;
        let b = if i < coded_bands {
            let div = 3.min(coded_bands - i) as i32;
            let curr = if balance < 0 { -((-balance) / div) } else { balance / div };
            (remaining + 1).min(pulses[i] + curr).clamp(0, 16383)
        } else {
            0
        };
        ctx.tf_change = tf_res[i];
        if dual && i == intensity {
            dual = false;
        }
        if dual {
            ctx.quant_band(&mut x[lo..hi], b / 2, blocks, lm);
            ctx.quant_band(&mut y[lo..hi], b / 2, blocks, lm);
        } else {
            ctx.quant_band_stereo(&mut x[lo..hi], &mut y[lo..hi], b, blocks, lm);
        }
        balance += pulses[i] + tell;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitexact_cos_hits_its_ends() {
        assert_eq!(bitexact_cos(1), 32768);
        assert!((bitexact_cos(8192) - 23170).abs() < 20);
    }
}
