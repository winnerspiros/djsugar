//! Pyramid vector quantisation of band shapes (RFC 6716 section 4.3.4): the spreading
//! rotation, the pulse search and the combinatorial index of the pulses.

use crate::range::Encoder;
use crate::tables::SPREAD_FACTOR;
use std::sync::OnceLock;

const MAX_N: usize = 208;
const MAX_K: usize = 130;

/// `U(n, k)` of RFC 6716 section 4.3.4.2, saturated to `u64::MAX / 4`.
fn u_table() -> &'static Vec<u64> {
    static T: OnceLock<Vec<u64>> = OnceLock::new();
    T.get_or_init(|| {
        let cap = u64::MAX / 4;
        let mut t = vec![0u64; (MAX_N + 1) * (MAX_K + 2)];
        let at = |n: usize, k: usize| n * (MAX_K + 2) + k;
        t[at(0, 0)] = 1;
        for n in 1..=MAX_N {
            for k in 1..MAX_K + 2 {
                let v = t[at(n - 1, k)].saturating_add(t[at(n, k - 1)]).saturating_add(t[at(n - 1, k - 1)]);
                t[at(n, k)] = v.min(cap);
            }
        }
        t
    })
}

fn u(n: usize, k: usize) -> u64 {
    u_table()[n * (MAX_K + 2) + k]
}

/// The number of codewords with `k` pulses in `n` dimensions.
pub(crate) fn v(n: usize, k: usize) -> u64 {
    u(n, k) + u(n, k + 1)
}

/// The index of the pulse vector `y` (RFC 6716 section 4.3.4.2).
pub(crate) fn index(y: &[i32]) -> u64 {
    let n = y.len();
    let mut j = n - 1;
    let mut i = u64::from(y[j] < 0);
    let mut k = y[j].unsigned_abs() as usize;
    while j > 0 {
        j -= 1;
        i += u(n - j, k);
        k += y[j].unsigned_abs() as usize;
        if y[j] < 0 {
            i += u(n - j, k + 1);
        }
    }
    i
}

pub(crate) fn encode_pulses(y: &[i32], k: usize, enc: &mut Encoder) {
    enc.uint(index(y) as u32, v(y.len(), k) as u32);
}

fn rotation1(x: &mut [f32], stride: usize, c: f32, s: f32) {
    let len = x.len();
    for i in 0..len.saturating_sub(stride) {
        let (x1, x2) = (x[i], x[i + stride]);
        x[i + stride] = c * x2 + s * x1;
        x[i] = c * x1 - s * x2;
    }
    if len >= 2 * stride + 1 {
        for i in (0..len - 2 * stride).rev() {
            let (x1, x2) = (x[i], x[i + stride]);
            x[i + stride] = c * x2 + s * x1;
            x[i] = c * x1 - s * x2;
        }
    }
}

/// The spreading rotation the decoder undoes after it reads the pulses.
pub(crate) fn exp_rotation(x: &mut [f32], stride: usize, k: usize, spread: usize) {
    let len = x.len();
    if 2 * k >= len || spread == 0 {
        return;
    }
    let factor = SPREAD_FACTOR[spread - 1];
    let gain = len as f32 / (len + factor * k) as f32;
    let theta = 0.5 * gain * gain;
    let c = (std::f32::consts::FRAC_PI_2 * theta).cos();
    let s = (std::f32::consts::FRAC_PI_2 * (1.0 - theta)).cos();
    let mut stride2 = 0;
    if len >= 8 * stride {
        stride2 = 1;
        while (stride2 * stride2 + stride2) * stride + (stride >> 2) < len {
            stride2 += 1;
        }
    }
    let n = len / stride;
    for i in 0..stride {
        let part = &mut x[i * n..(i + 1) * n];
        rotation1(part, 1, c, -s);
        if stride2 > 0 {
            rotation1(part, stride2, s, -c);
        }
    }
}

/// The `k`-pulse vector nearest in direction to `x`, into `iy`.
pub(crate) fn search(x: &[f32], iy: &mut [i32], k: usize) {
    let n = x.len();
    let mut ax: Vec<f32> = x.iter().map(|v| v.abs()).collect();
    let mut y = vec![0f32; n];
    iy.fill(0);
    let (mut xy, mut yy) = (0f32, 0f32);
    let mut left = k as i32;
    if k > n >> 1 {
        let mut sum: f32 = ax.iter().sum();
        if !(sum > 1e-15 && sum < 64.0) {
            ax.fill(0.0);
            ax[0] = 1.0;
            sum = 1.0;
        }
        let rcp = (k as f32 + 0.8) / sum;
        for j in 0..n {
            iy[j] = (rcp * ax[j]).floor() as i32;
            y[j] = iy[j] as f32;
            yy += y[j] * y[j];
            xy += ax[j] * y[j];
            y[j] *= 2.0;
            left -= iy[j];
        }
    }
    if left > n as i32 + 3 {
        let t = left as f32;
        yy += t * t + t * y[0];
        iy[0] += left;
        left = 0;
    }
    for _ in 0..left {
        yy += 1.0;
        let mut best = 0;
        let mut best_num = (xy + ax[0]) * (xy + ax[0]);
        let mut best_den = yy + y[0];
        for j in 1..n {
            let rxy = xy + ax[j];
            let ryy = yy + y[j];
            let num = rxy * rxy;
            if best_den * num > ryy * best_num {
                best_den = ryy;
                best_num = num;
                best = j;
            }
        }
        xy += ax[best];
        yy += y[best];
        y[best] += 2.0;
        iy[best] += 1;
    }
    for j in 0..n {
        if x[j] < 0.0 {
            iy[j] = -iy[j];
        }
    }
}

/// Rotates, searches and codes the shape `x` with `k` pulses, leaving the coded shape in `x`.
pub(crate) fn quant(x: &mut [f32], k: usize, spread: usize, blocks: usize, enc: &mut Encoder) {
    exp_rotation(x, blocks, k, spread);
    let mut iy = vec![0i32; x.len()];
    search(x, &mut iy, k);
    encode_pulses(&iy, k, enc);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codeword_counts_match_rfc_examples() {
        assert_eq!(v(2, 1), 4);
        assert_eq!(v(3, 2), 18);
        assert_eq!(v(4, 1), 8);
        assert_eq!(v(1, 5), 2);
    }

    #[test]
    fn every_pulse_vector_has_its_own_index_below_the_count() {
        // All vectors of 3 pulses in 4 dimensions.
        let mut seen = std::collections::HashSet::new();
        let r = -3..=3;
        for a in r.clone() {
            for b in r.clone() {
                for c in r.clone() {
                    for d in r.clone() {
                        let y = [a, b, c, d];
                        if y.iter().map(|v: &i32| v.abs()).sum::<i32>() == 3 {
                            let i = index(&y);
                            assert!(i < v(4, 3));
                            assert!(seen.insert(i));
                        }
                    }
                }
            }
        }
        assert_eq!(seen.len() as u64, v(4, 3));
    }

    #[test]
    fn the_search_puts_exactly_k_pulses() {
        let x: Vec<f32> = (0..24).map(|i| ((i * 37 % 11) as f32 - 5.0) / 7.0).collect();
        for k in [1, 5, 13, 40] {
            let mut iy = vec![0; 24];
            search(&x, &mut iy, k);
            assert_eq!(iy.iter().map(|v| v.unsigned_abs() as usize).sum::<usize>(), k);
        }
    }
}
