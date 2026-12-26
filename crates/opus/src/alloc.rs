//! CELT's bit allocation (RFC 6716 section 4.3.3), which the decoder repeats bit for bit:
//! the static table interpolated to the frame's budget, band skipping, stereo parameters.

use crate::range::Encoder;
use crate::tables::{ALLOC, CACHE_BITS, CACHE_CAPS, CACHE_INDEX, EBANDS, LOG2_FRAC, LOGN, NB_BANDS};

pub(crate) const BITRES: i32 = 3;
const ALLOC_STEPS: i32 = 6;
const FINE_OFFSET: i32 = 21;
pub(crate) const MAX_FINE_BITS: i32 = 8;

pub(crate) fn width(i: usize) -> i32 {
    (EBANDS[i + 1] - EBANDS[i]) as i32
}

/// The pulse cache of band `i` at `lm` (`-1` for halves of the shortest blocks).
pub(crate) fn cache(i: usize, lm: i32) -> &'static [u8] {
    &CACHE_BITS[CACHE_INDEX[(lm + 1) as usize][i] as usize..]
}

pub(crate) fn get_pulses(i: i32) -> i32 {
    if i < 8 { i } else { (8 + (i & 7)) << ((i >> 3) - 1) }
}

pub(crate) fn bits2pulses(i: usize, lm: i32, bits: i32) -> i32 {
    let c = cache(i, lm);
    let (mut lo, mut hi) = (0i32, i32::from(c[0]));
    let bits = bits - 1;
    for _ in 0..6 {
        let mid = (lo + hi + 1) >> 1;
        if i32::from(c[mid as usize]) >= bits {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let lo_bits = if lo == 0 { -1 } else { i32::from(c[lo as usize]) };
    if bits - lo_bits <= i32::from(c[hi as usize]) - bits { lo } else { hi }
}

pub(crate) fn pulses2bits(i: usize, lm: i32, q: i32) -> i32 {
    if q == 0 { 0 } else { i32::from(cache(i, lm)[q as usize]) + 1 }
}

pub(crate) fn caps(lm: usize, c: usize) -> [i32; NB_BANDS] {
    std::array::from_fn(|i| (CACHE_CAPS[lm][c - 1][i] + 64) * c as i32 * (width(i) << lm) >> 2)
}

#[derive(Debug, Default)]
pub(crate) struct Allocation {
    pub(crate) coded_bands: usize,
    pub(crate) intensity: usize,
    pub(crate) dual_stereo: bool,
    pub(crate) balance: i32,
    pub(crate) pulses: [i32; NB_BANDS],
    pub(crate) fine: [i32; NB_BANDS],
    pub(crate) fine_priority: [i32; NB_BANDS],
}

/// Computes and codes the allocation of `total` eighth bits over bands `0..end`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute(
    end: usize,
    offsets: &[i32; NB_BANDS],
    cap: &[i32; NB_BANDS],
    trim: i32,
    intensity: usize,
    dual_stereo: bool,
    total: i32,
    c: i32,
    lm: i32,
    prev_coded: usize,
    enc: &mut Encoder,
) -> Allocation {
    let start = 0usize;
    let mut total = total.max(0);
    let mut skip_start = start;
    let skip_rsv = if total >= 1 << BITRES { 1 << BITRES } else { 0 };
    total -= skip_rsv;
    let (mut intensity_rsv, mut dual_rsv) = (0, 0);
    if c == 2 {
        intensity_rsv = LOG2_FRAC[end - start];
        if intensity_rsv > total {
            intensity_rsv = 0;
        } else {
            total -= intensity_rsv;
            dual_rsv = if total >= 1 << BITRES { 1 << BITRES } else { 0 };
            total -= dual_rsv;
        }
    }
    let mut thresh = [0i32; NB_BANDS];
    let mut trim_offset = [0i32; NB_BANDS];
    for j in start..end {
        thresh[j] = (c << BITRES).max((3 * width(j) << lm << BITRES) >> 4);
        trim_offset[j] = c * width(j) * (trim - 5 - lm) * (end - j - 1) as i32 * (1 << (lm + BITRES)) >> 6;
        if width(j) << lm == 1 {
            trim_offset[j] -= c << BITRES;
        }
    }
    let (mut lo, mut hi) = (1i32, ALLOC.len() as i32 - 1);
    while lo <= hi {
        let mid = (lo + hi) >> 1;
        let mut done = false;
        let mut psum = 0;
        for j in (start..end).rev() {
            let mut bitsj = c * width(j) * ALLOC[mid as usize][j] << lm >> 2;
            if bitsj > 0 {
                bitsj = (bitsj + trim_offset[j]).max(0);
            }
            bitsj += offsets[j];
            if bitsj >= thresh[j] || done {
                done = true;
                psum += bitsj.min(cap[j]);
            } else if bitsj >= c << BITRES {
                psum += c << BITRES;
            }
        }
        if psum > total {
            hi = mid - 1;
        } else {
            lo = mid + 1;
        }
    }
    hi = lo;
    lo -= 1;
    let mut bits1 = [0i32; NB_BANDS];
    let mut bits2 = [0i32; NB_BANDS];
    for j in start..end {
        let mut b1 = c * width(j) * ALLOC[lo as usize][j] << lm >> 2;
        let mut b2 = if hi as usize >= ALLOC.len() { cap[j] } else { c * width(j) * ALLOC[hi as usize][j] << lm >> 2 };
        if b1 > 0 {
            b1 = (b1 + trim_offset[j]).max(0);
        }
        if b2 > 0 {
            b2 = (b2 + trim_offset[j]).max(0);
        }
        if lo > 0 {
            b1 += offsets[j];
        }
        b2 += offsets[j];
        if offsets[j] > 0 {
            skip_start = j;
        }
        bits1[j] = b1;
        bits2[j] = (b2 - b1).max(0);
    }

    // interp_bits2pulses
    let mut a = Allocation::default();
    let alloc_floor = c << BITRES;
    let stereo = i32::from(c > 1);
    let log_m = lm << BITRES;
    let (mut lo, mut hi) = (0i32, 1i32 << ALLOC_STEPS);
    for _ in 0..ALLOC_STEPS {
        let mid = (lo + hi) >> 1;
        let mut psum = 0;
        let mut done = false;
        for j in (start..end).rev() {
            let tmp = bits1[j] + (mid * bits2[j] >> ALLOC_STEPS);
            if tmp >= thresh[j] || done {
                done = true;
                psum += tmp.min(cap[j]);
            } else if tmp >= alloc_floor {
                psum += alloc_floor;
            }
        }
        if psum > total {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let mut psum = 0;
    let mut done = false;
    let bits = &mut a.pulses;
    for j in (start..end).rev() {
        let mut tmp = bits1[j] + (lo * bits2[j] >> ALLOC_STEPS);
        if tmp < thresh[j] && !done {
            tmp = if tmp >= alloc_floor { alloc_floor } else { 0 };
        } else {
            done = true;
        }
        tmp = tmp.min(cap[j]);
        bits[j] = tmp;
        psum += tmp;
    }
    let e = |k: usize| EBANDS[k] as i32;
    let mut coded = end;
    loop {
        let j = coded - 1;
        if j <= skip_start {
            total += skip_rsv;
            break;
        }
        let mut left = total - psum;
        let percoeff = left / (e(coded) - e(start));
        left -= (e(coded) - e(start)) * percoeff;
        let rem = (left - (e(j) - e(start))).max(0);
        let band_width = e(coded) - e(j);
        let mut band_bits = bits[j] + percoeff * band_width + rem;
        if band_bits >= thresh[j].max(alloc_floor + (1 << BITRES)) {
            let depth = if coded > 17 { if j < prev_coded { 7 } else { 9 } } else { 0 };
            if coded <= start + 2 || band_bits > (depth * band_width << lm << BITRES) >> 4 {
                enc.bit_logp(true, 1);
                break;
            }
            enc.bit_logp(false, 1);
            psum += 1 << BITRES;
            band_bits -= 1 << BITRES;
        }
        psum -= bits[j] + intensity_rsv;
        if intensity_rsv > 0 {
            intensity_rsv = LOG2_FRAC[j - start];
        }
        psum += intensity_rsv;
        if band_bits >= alloc_floor {
            psum += alloc_floor;
            bits[j] = alloc_floor;
        } else {
            bits[j] = 0;
        }
        coded -= 1;
    }
    a.coded_bands = coded;
    if intensity_rsv > 0 {
        a.intensity = intensity.min(coded);
        enc.uint((a.intensity - start) as u32, (coded + 1 - start) as u32);
    } else {
        a.intensity = 0;
    }
    if a.intensity <= start {
        total += dual_rsv;
        dual_rsv = 0;
    }
    if dual_rsv > 0 {
        a.dual_stereo = dual_stereo;
        enc.bit_logp(dual_stereo, 1);
    }
    let mut left = total - psum;
    let percoeff = left / (e(coded) - e(start));
    left -= (e(coded) - e(start)) * percoeff;
    for j in start..coded {
        bits[j] += percoeff * width(j);
    }
    for j in start..coded {
        let tmp = left.min(width(j));
        bits[j] += tmp;
        left -= tmp;
    }
    let mut balance = 0;
    for j in start..coded {
        let n0 = width(j);
        let n = n0 << lm;
        let bit = bits[j] + balance;
        let mut excess;
        if n > 1 {
            excess = (bit - cap[j]).max(0);
            bits[j] = bit - excess;
            let den = c * n + i32::from(c == 2 && n > 2 && !a.dual_stereo && j < a.intensity);
            let nclogn = den * (LOGN[j] + log_m);
            let mut offset = (nclogn >> 1) - den * FINE_OFFSET;
            if n == 2 {
                offset += den << BITRES >> 2;
            }
            if bits[j] + offset < den * 2 << BITRES {
                offset += nclogn >> 2;
            } else if bits[j] + offset < den * 3 << BITRES {
                offset += nclogn >> 3;
            }
            let mut eb = (bits[j] + offset + (den << (BITRES - 1))).max(0);
            eb = (eb / den) >> BITRES;
            if c * eb > (bits[j] >> BITRES) {
                eb = bits[j] >> stereo >> BITRES;
            }
            eb = eb.min(MAX_FINE_BITS);
            a.fine[j] = eb;
            a.fine_priority[j] = i32::from(eb * (den << BITRES) >= bits[j] + offset);
            bits[j] -= c * eb << BITRES;
        } else {
            excess = (bit - (c << BITRES)).max(0);
            bits[j] = bit - excess;
            a.fine[j] = 0;
            a.fine_priority[j] = 1;
        }
        if excess > 0 {
            let extra_fine = (excess >> (stereo + BITRES)).min(MAX_FINE_BITS - a.fine[j]);
            a.fine[j] += extra_fine;
            let extra_bits = extra_fine * c << BITRES;
            a.fine_priority[j] = i32::from(extra_bits >= excess - balance);
            excess -= extra_bits;
        }
        balance = excess;
    }
    a.balance = balance;
    for j in coded..end {
        a.fine[j] = bits[j] >> stereo >> BITRES;
        bits[j] = 0;
        a.fine_priority[j] = i32::from(a.fine[j] < 1);
    }
    a
}

/// `logN` of band `i` in eighth bits.
pub(crate) fn log_n(i: usize) -> i32 {
    LOGN[i]
}
