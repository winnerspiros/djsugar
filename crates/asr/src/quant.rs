//! How weights are stored: each row of a layer on a grid of 2^b - 1 levels
//! (b from 4 to 8) with one scale, the levels a multiple of 2^(8-b) so that
//! they are exact int8 values for the kernels. Packed eight to b bytes.

/// Quantize `row` to `bits`, writing int8 grid values; returns the scale of one int8 step. The scale is searched
/// for the least squared error rather than set by the largest weight, which lets a lone outlier clip a little
/// for finer steps everywhere else.
pub fn row(row: &[f32], bits: u8, out: &mut [i8]) -> f32 {
    debug_assert!((4..=8).contains(&bits));
    let top = (1i32 << (bits - 1)) - 1;
    let shift = 8 - bits;
    let peak = row.iter().fold(0f32, |m, v| m.max(v.abs()));
    if peak == 0.0 {
        out.fill(0);
        return 1.0;
    }
    let base = peak / top as f32;
    let error = |s: f32| -> f32 {
        let inv = 1.0 / s;
        let mut e = [0f32; 8];
        let (chunks, rest) = row.as_chunks::<8>();
        for c in chunks {
            for i in 0..8 {
                let d = c[i] - (c[i] * inv).round().clamp(-top as f32, top as f32) * s;
                e[i] += d * d;
            }
        }
        e.iter().sum::<f32>()
            + rest.iter().map(|&v| (v - (v * inv).round().clamp(-top as f32, top as f32) * s).powi(2)).sum::<f32>()
    };
    // Coarse, then fine around the best.
    let mut best = (error(base), 1.0f32);
    for i in 0..16 {
        let f = 0.70 + 0.02 * i as f32;
        let e = error(base * f);
        if e < best.0 {
            best = (e, f);
        }
    }
    for f in [best.1 - 0.01, best.1 + 0.01] {
        if f <= 1.0 {
            let e = error(base * f);
            if e < best.0 {
                best = (e, f);
            }
        }
    }
    let s = base * best.1;
    let inv = 1.0 / s;
    for (d, &v) in out.iter_mut().zip(row) {
        *d = (((v * inv).round().clamp(-top as f32, top as f32)) as i32 * (1 << shift)) as i8;
    }
    s / (1 << shift) as f32
}

/// Bytes `n` values take at `bits` (below 8 bits, n a multiple of 8).
pub fn size(n: usize, bits: u8) -> usize {
    if bits == 8 { n } else { n / 8 * bits as usize }
}

/// Grid values to `bits`-bit codes, eight to `bits` bytes.
pub fn pack(q: &[i8], bits: u8) -> Vec<u8> {
    if bits == 8 {
        return q.iter().map(|&v| v as u8).collect();
    }
    assert!(q.len().is_multiple_of(8), "below 8 bits, rows come in eights");
    let (shift, offset) = (8 - bits, 1i32 << (bits - 1));
    let mut out = Vec::with_capacity(size(q.len(), bits));
    for c in q.as_chunks::<8>().0 {
        let mut word = 0u64;
        for (i, &v) in c.iter().enumerate() {
            let code = ((i32::from(v) >> shift) + offset) as u64;
            word |= code << (i * bits as usize);
        }
        out.extend_from_slice(&word.to_le_bytes()[..bits as usize]);
    }
    out
}

/// [`pack`] undone into `out`, across the cores: the bulk of a model's loading.
pub fn unpack(raw: &[u8], bits: u8, out: &mut [i8]) {
    use rayon::prelude::*;
    // Groups of eight values, a whole number of bytes each.
    const GROUPS: usize = 1 << 14;
    let b = usize::from(bits);
    out.par_chunks_mut(8 * GROUPS).zip(raw.par_chunks(b * GROUPS)).for_each(|(o, r)| match bits {
        8 => o.iter_mut().zip(r).for_each(|(d, &v)| *d = v as i8),
        4 => unpack_n::<4>(r, o),
        5 => unpack_n::<5>(r, o),
        6 => unpack_n::<6>(r, o),
        7 => unpack_n::<7>(r, o),
        _ => unreachable!("{bits}-bit weights"),
    });
}

/// [`unpack`] for `B` bits, known to the compiler so each group unrolls.
fn unpack_n<const B: usize>(raw: &[u8], out: &mut [i8]) {
    let (shift, offset, mask) = (8 - B, 1i32 << (B - 1), (1u64 << B) - 1);
    for (c, d) in raw.as_chunks::<B>().0.iter().zip(out.as_chunks_mut::<8>().0) {
        let mut w = [0u8; 8];
        w[..B].copy_from_slice(c);
        let word = u64::from_le_bytes(w);
        for (i, v) in d.iter_mut().enumerate() {
            *v = ((((word >> (i * B)) & mask) as i32 - offset) << shift) as i8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_and_unpacks_every_width() {
        let w: Vec<f32> = (0..64).map(|i| ((i * 37) % 23) as f32 / 7.0 - 1.6).collect();
        for bits in 4..=8 {
            let mut q = vec![0i8; 64];
            let s = row(&w, bits, &mut q);
            let raw = pack(&q, bits);
            assert_eq!(raw.len(), size(64, bits));
            let mut back = vec![0i8; 64];
            unpack(&raw, bits, &mut back);
            assert_eq!(q, back, "{bits} bits");
            let err: f32 = w.iter().zip(&q).map(|(a, &b)| (a - f32::from(b) * s).powi(2)).sum::<f32>().sqrt();
            let norm: f32 = w.iter().map(|a| a * a).sum::<f32>().sqrt();
            // Each bit halves the error, give or take.
            assert!(err / norm < 0.6 / (1 << bits) as f32 * 8.0, "{bits} bits: {}", err / norm);
        }
    }

    #[test]
    fn searched_scale_beats_the_peak() {
        let mut w: Vec<f32> = (0..256).map(|i| ((i * 7919) % 101) as f32 / 101.0 - 0.5).collect();
        w[3] = 6.0;
        let mut q = vec![0i8; 256];
        let s = row(&w, 6, &mut q);
        let err = |s: f32, q: &[i8]| w.iter().zip(q).map(|(a, &b)| (a - f32::from(b) * s).powi(2)).sum::<f32>();
        let peak = 6.0 / 31.0;
        let plain: Vec<i8> = w.iter().map(|v| ((v / peak).round() as i32 * 4) as i8).collect();
        assert!(err(s, &q) <= err(peak / 4.0, &plain));
    }
}
