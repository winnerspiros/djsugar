//! Reading audio between its frames: a windowed sinc, with a longer one the faster it is read so that what the
//! output cannot carry is left out instead of folding back. The tables are made once, off the audio thread.

use std::f64::consts::PI;
use std::sync::OnceLock;

/// Places between two frames the tables hold; what falls between them is drawn straight.
const PHASES: usize = 256;
/// The fastest a [`Kernel`] for voices reads, in frames a step.
pub const FASTEST: f64 = 32.0;
/// Up to which speed each voice kernel serves, and the frames it spans.
const VOICES: [(f64, usize); 7] = [(1.0, 16), (1.5, 24), (2.0, 32), (3.0, 48), (4.0, 64), (8.0, 64), (FASTEST, 64)];
/// Frames the kernel for whole files spans, when it need not leave anything out.
const FILE: usize = 48;

/// The most frames any kernel spans.
const LONGEST: usize = 512;

/// The sum of `x` times `w`, both a multiple of 8 long. Kept a call of its own: inlined, the two sides' sums are
/// woven into one another and slower than one number at a time.
#[inline(never)]
fn dot(x: &[f32], w: &[f32]) -> f32 {
    let mut sum = [0.0f32; 8];
    for (x, w) in x.as_chunks::<8>().0.iter().zip(w.as_chunks::<8>().0) {
        for k in 0..8 {
            sum[k] += x[k] * w[k];
        }
    }
    // In halves: eight sums one after another would each wait for the last.
    let half: [f32; 4] = std::array::from_fn(|k| sum[k] + sum[k + 4]);
    (half[0] + half[2]) + (half[1] + half[3])
}

/// A windowed sinc over `taps` frames (a multiple of 8), at each of [`PHASES`] places and the one after the last.
#[derive(Debug)]
pub struct Kernel {
    taps: usize,
    rows: Vec<f32>,
}

/// The modified Bessel function the Kaiser window is made of.
fn bessel(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-12 {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

impl Kernel {
    /// Passes up to `cutoff` of the source's own band (1 is all of it); `beta` trades the slope for the floor.
    fn new(taps: usize, cutoff: f64, beta: f64) -> Self {
        let half = taps as f64 / 2.0;
        let floor = bessel(beta);
        let mut rows = Vec::with_capacity((PHASES + 1) * taps);
        for phase in 0..=PHASES {
            let at = phase as f64 / PHASES as f64;
            let row: Vec<f64> = (0..taps)
                .map(|t| {
                    let x = t as f64 - (half - 1.0) - at;
                    let sinc = if x.abs() < 1e-9 { 1.0 } else { (PI * cutoff * x).sin() / (PI * cutoff * x) };
                    let edge = (1.0 - (x / half).powi(2)).max(0.0);
                    sinc * bessel(beta * edge.sqrt()) / floor
                })
                .collect();
            // Every place passes a steady level as it is.
            let sum: f64 = row.iter().sum();
            rows.extend(row.iter().map(|v| (v / sum) as f32));
        }
        Self { taps, rows }
    }

    /// Frames before the one read that the kernel needs.
    pub fn lead(&self) -> usize {
        self.taps / 2 - 1
    }

    /// Frames [`Kernel::read`] needs of the source for `n` frames out.
    pub fn span(&self, start: f64, step: f64, n: usize) -> usize {
        (start + step * n.saturating_sub(1) as f64) as usize + self.taps
    }

    /// Fills `out` reading `step` frames at a time from `start` (0 to 1), frame 0 of the source being
    /// [`Kernel::lead`] frames before.
    pub fn read(&self, source: [&[f32]; 2], start: f64, step: f64, out: [&mut [f32]; 2]) {
        let taps = self.taps;
        let [left, right] = out;
        let mut weights = [0.0f32; LONGEST];
        // Whole frames in the upper half, so finding the frame and the place is a shift.
        let fixed = |x: f64| (x * (1u64 << 32) as f64) as u64;
        let (mut at, step) = (fixed(start), fixed(step));
        for (l, r) in left.iter_mut().zip(right.iter_mut()) {
            let i = (at >> 32) as usize;
            let phase = (at as u32 >> (32 - PHASES.ilog2())) as usize;
            let between =
                (at as u32 % (1 << (32 - PHASES.ilog2()))) as i32 as f32 * (PHASES as f32 / (1u64 << 32) as f32);
            at += step;
            let (now, next) = self.rows[phase * taps..(phase + 2) * taps].split_at(taps);
            let weights = &mut weights[..taps];
            for ((w, now), next) in weights.iter_mut().zip(now).zip(next) {
                *w = now + (next - now) * between;
            }
            *l = dot(&source[0][i..i + taps], weights);
            *r = dot(&source[1][i..i + taps], weights);
        }
    }
}

/// The kernel for a voice reading `step` frames at a time.
pub fn voice(step: f64) -> &'static Kernel {
    static ALL: OnceLock<[Kernel; VOICES.len()]> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        VOICES.map(|(fast, taps)| {
            // The narrow kernels pass a little past the top of the band, where the ear has nothing to miss.
            Kernel::new(taps, 0.92 / fast, 7.0)
        })
    });
    &all[VOICES.iter().position(|v| step <= v.0 + 1e-9).unwrap_or(VOICES.len() - 1)]
}

/// `b` read `step` frames at a time from its start, `n` frames long: whole files between rates.
pub fn whole(b: [&[f32]; 2], step: f64, n: usize) -> [Vec<f32>; 2] {
    let fast = step.max(1.0);
    let taps = ((FILE as f64 * fast / 8.0).ceil() as usize * 8).min(LONGEST);
    let kernel = Kernel::new(taps, 0.95 / fast, 9.0);
    let lead = kernel.lead();
    let pad = |b: &[f32]| {
        let mut v = vec![0.0; b.len() + 2 * taps];
        v[lead..lead + b.len()].copy_from_slice(b);
        v
    };
    let padded = b.map(pad);
    let mut out = [vec![0.0; n], vec![0.0; n]];
    let [l, r] = &mut out;
    // In stretches, each placed anew, so the place read never drifts.
    const PART: usize = 1024;
    for (k, (l, r)) in l.chunks_mut(PART).zip(r.chunks_mut(PART)).enumerate() {
        let at = (k * PART) as f64 * step;
        let i = at as usize;
        if i + kernel.span(at - i as f64, step, l.len()) > padded[0].len() {
            break;
        }
        kernel.read([&padded[0][i..], &padded[1][i..]], at - i as f64, step, [l, r]);
    }
    out
}

/// How much faster each of [`along`]'s kernels reads than the one before.
const WIDER: f64 = 1.189;

/// `b` read along a path: frame `i` of the `n` given back is what is heard at place `at(i)` of it, a path that only
/// goes on. For a pitch that glides, each stretch by a kernel for its own speed.
pub fn along(b: [&[f32]; 2], at: impl Fn(usize) -> f64, n: usize) -> [Vec<f32>; 2] {
    const PART: usize = 64;
    let steps = |k: usize| {
        let (from, to) = (k * PART, ((k + 1) * PART).min(n));
        (at(to) - at(from)).max(0.0) / (to - from) as f64
    };
    let own = |step: f64| (step.max(1.0).ln() / WIDER.ln() - 1e-6).ceil().max(0.0) as usize;
    let most = (0..n.div_ceil(PART)).map(|k| own(steps(k))).max().unwrap_or(0);
    let taps = |fast: f64| ((FILE as f64 * fast / 8.0).ceil() as usize * 8).min(LONGEST);
    let mut kernels: Vec<Option<Kernel>> = (0..=most).map(|_| None).collect();
    let pad = taps(WIDER.powi(most as i32));
    let padded = b.map(|b| {
        let mut v = vec![0.0; b.len() + 3 * pad];
        v[pad..pad + b.len()].copy_from_slice(b);
        v
    });
    let mut out = [vec![0.0; n], vec![0.0; n]];
    let [l, r] = &mut out;
    for (k, (l, r)) in l.chunks_mut(PART).zip(r.chunks_mut(PART)).enumerate() {
        let step = steps(k);
        let fast = WIDER.powi(own(step) as i32);
        let kernel = kernels[own(step)].get_or_insert_with(|| Kernel::new(taps(fast), 0.95 / fast, 9.0));
        let from = at(k * PART).max(0.0) + (pad - kernel.lead()) as f64;
        let i = from as usize;
        if i + kernel.span(from - i as f64, step, l.len()) > padded[0].len() {
            break;
        }
        kernel.read([&padded[0][i..], &padded[1][i..]], from - i as f64, step, [l, r]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, rate: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| (2.0 * PI * f64::from(hz) * i as f64 / f64::from(rate)).sin() as f32).collect()
    }

    fn level(x: &[f32]) -> f32 {
        10.0 * (2.0 * x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).max(1e-12).log10()
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_voice_keeps_the_highs_and_folds_nothing_back() {
        let rate = 48_000.0;
        let read = |hz: f32, step: f64| {
            let x = tone(hz, rate, 48_000);
            let k = voice(step);
            let n = ((x.len() - 200) as f64 / step) as usize;
            let (mut l, mut r) = (vec![0.0; n], vec![0.0; n]);
            k.read([&x, &x], 0.3, step, [&mut l, &mut r]);
            assert_eq!(l, r);
            level(&l[64..])
        };
        assert!(read(15_000.0, 0.8).abs() < 0.5, "{} dB at 15 kHz", read(15_000.0, 0.8));
        assert!(read(1000.0, 1.7).abs() < 0.05);
        // Read twice as fast, 20 kHz would be 40 kHz and fold back to 8 kHz.
        assert!(read(20_000.0, 2.0) < -55.0, "{} dB folded back", read(20_000.0, 2.0));
        assert!(read(15_000.0, 4.0) < -55.0, "{} dB folded back", read(15_000.0, 4.0));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_whole_file_changes_rate_without_dulling_or_folding() {
        let step = 44_100.0 / 48_000.0;
        let x = tone(17_000.0, 44_100.0, 44_100);
        let [l, _] = whole([&x, &x], step, 48_000);
        assert!(level(&l[500..47_000]).abs() < 0.1, "{} dB", level(&l[500..47_000]));
        let want = tone(17_000.0, 48_000.0, 48_000);
        let off: Vec<f32> = l.iter().zip(&want).map(|(a, b)| a - b).collect();
        assert!(level(&off[500..47_000]) < -70.0, "{} dB off", level(&off[500..47_000]));
        let high = tone(23_000.0, 48_000.0, 48_000);
        let [l, _] = whole([&high, &high], 48_000.0 / 32_000.0, 32_000);
        assert!(level(&l[500..31_000]) < -70.0, "{} dB folded back", level(&l[500..31_000]));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn read_along_a_path_a_tone_glides_and_stays_clean() {
        let rate = 48_000.0;
        let x = tone(1000.0, rate, 48_000);
        // From its own speed to twice that over 30,000 frames.
        let at = |i: usize| i as f64 + (i as f64).powi(2) / 60_000.0;
        let [l, _] = along([&x, &x], at, 28_000);
        let want: Vec<f32> = (0..28_000).map(|i| (2.0 * PI * 1000.0 * at(i) / f64::from(rate)).sin() as f32).collect();
        let off: Vec<f32> = l.iter().zip(&want).map(|(a, b)| a - b).collect();
        assert!(level(&off[200..]) < -50.0, "{} dB off", level(&off[200..]));
    }
}
