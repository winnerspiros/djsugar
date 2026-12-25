//! Channel conversion for an output that plays other than what the engine renders, so the
//! phone's low-latency path is kept rather than its mixer converting, as Oboe's flowgraph does. NEON on aarch64,
//! plain loops elsewhere; nothing allocates, so it runs in the callback.

/// Writes `input`, interleaved in `from` channels, to `out` in `to` channels: mono spreads to every channel, many
/// fold to mono as the average of the first two, and otherwise the channels both have are copied and the rest
/// silenced. Returns the frames written: the fewer of the two buffers'.
pub(crate) fn remix(input: &[f32], from: usize, out: &mut [f32], to: usize) -> usize {
    let frames = (input.len() / from.max(1)).min(out.len() / to.max(1));
    let (input, out) = (&input[..frames * from], &mut out[..frames * to]);
    match (from, to) {
        (a, b) if a == b => out.copy_from_slice(input),
        (1, 2) => mono_to_stereo(input, out),
        (2, 1) => stereo_to_mono(input, out),
        (1, _) => {
            for (o, &x) in out.chunks_exact_mut(to).zip(input) {
                o.fill(x);
            }
        }
        (_, 1) => {
            for (o, i) in out.iter_mut().zip(input.chunks_exact(from)) {
                *o = 0.5 * (i[0] + i[1]);
            }
        }
        _ => {
            let both = from.min(to);
            for (o, i) in out.chunks_exact_mut(to).zip(input.chunks_exact(from)) {
                o[..both].copy_from_slice(&i[..both]);
                o[both..].fill(0.0);
            }
        }
    }
    frames
}

fn mono_to_stereo(input: &[f32], out: &mut [f32]) {
    #[cfg(target_arch = "aarch64")]
    let done = {
        use std::arch::aarch64::{float32x4x2_t, vld1q_f32, vst2q_f32};
        let n = input.len() / 4 * 4;
        for i in (0..n).step_by(4) {
            // SAFETY: i + 4 <= input.len() and 2 * i + 8 <= out.len(), out holding two values a frame.
            unsafe {
                let x = vld1q_f32(input.as_ptr().add(i));
                vst2q_f32(out.as_mut_ptr().add(2 * i), float32x4x2_t(x, x));
            }
        }
        n
    };
    #[cfg(not(target_arch = "aarch64"))]
    let done = 0;
    for (o, &x) in out[2 * done..].as_chunks_mut::<2>().0.iter_mut().zip(&input[done..]) {
        o[0] = x;
        o[1] = x;
    }
}

fn stereo_to_mono(input: &[f32], out: &mut [f32]) {
    #[cfg(target_arch = "aarch64")]
    let done = {
        use std::arch::aarch64::{vaddq_f32, vdupq_n_f32, vld2q_f32, vmulq_f32, vst1q_f32};
        let n = out.len() / 4 * 4;
        for i in (0..n).step_by(4) {
            // SAFETY: i + 4 <= out.len() and 2 * i + 8 <= input.len().
            unsafe {
                let x = vld2q_f32(input.as_ptr().add(2 * i));
                vst1q_f32(out.as_mut_ptr().add(i), vmulq_f32(vaddq_f32(x.0, x.1), vdupq_n_f32(0.5)));
            }
        }
        n
    };
    #[cfg(not(target_arch = "aarch64"))]
    let done = 0;
    for (o, i) in out[done..].iter_mut().zip(input[2 * done..].as_chunks::<2>().0) {
        *o = 0.5 * (i[0] + i[1]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_spreads_and_stereo_folds_whatever_the_length() {
        let mono: Vec<f32> = (0..11).map(|i| i as f32).collect();
        let mut stereo = vec![0.0; 22];
        assert_eq!(remix(&mono, 1, &mut stereo, 2), 11);
        assert!(stereo.chunks(2).zip(&mono).all(|(s, &m)| s[0] == m && s[1] == m));
        let mut back = vec![0.0; 11];
        assert_eq!(remix(&stereo, 2, &mut back, 1), 11);
        assert_eq!(back, mono);
        let lr: Vec<f32> = (0..18).map(|i| if i % 2 == 0 { 1.0 } else { 0.0 }).collect();
        let mut m = vec![9.0; 9];
        remix(&lr, 2, &mut m, 1);
        assert!(m.iter().all(|&x| x == 0.5));
    }

    #[test]
    fn other_counts_copy_what_both_have_and_silence_the_rest() {
        let input = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let mut out = [9.0; 8];
        assert_eq!(remix(&input, 2, &mut out, 4), 2);
        assert_eq!(out, [1.0, 2.0, 0.0, 0.0, 3.0, 4.0, 0.0, 0.0]);
        let mut short = [0.0; 2];
        assert_eq!(remix(&input, 3, &mut short, 1), 2);
        assert_eq!(short, [1.5, 4.5]);
        let mut six = [0.0; 6];
        assert_eq!(remix(&[0.25, -0.5], 1, &mut six, 3), 2);
        assert_eq!(six, [0.25, 0.25, 0.25, -0.5, -0.5, -0.5]);
    }
}
