//! A polyphase windowed-sinc resampler keeping an output on the phone's native-rate path, after Oboe's
//! MultiChannelResampler: its five qualities (2 to 32 taps), the ratio exact in whole numbers so the pull is
//! known frame for frame, phases interpolated from a table. Allocates when made; `process` only reads and writes.

/// How many input frames each output frame is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code, reason = "only the phone's output picks by cores"))]
pub(crate) enum Quality {
    Fastest,
    Low,
    Medium,
    High,
    Best,
}

impl Quality {
    /// The best a phone with `cores` cores converts without the callback running late.
    #[cfg_attr(
        not(any(target_os = "android", test)),
        allow(dead_code, reason = "only the phone's output picks by cores")
    )]
    pub(crate) fn for_cores(cores: usize) -> Self {
        match cores {
            0 | 1 => Quality::Fastest,
            2 | 3 => Quality::Low,
            4 | 5 => Quality::Medium,
            6 | 7 => Quality::High,
            _ => Quality::Best,
        }
    }

    pub(crate) fn taps(self) -> usize {
        match self {
            Quality::Fastest => 2,
            Quality::Low => 4,
            Quality::Medium => 8,
            Quality::High => 16,
            Quality::Best => 32,
        }
    }
}

/// Rows of coefficients between two input frames; the fraction between rows is interpolated.
const PHASES: usize = 256;

pub(crate) struct Resampler {
    channels: usize,
    taps: usize,
    /// `PHASES + 1` rows of `taps` coefficients.
    table: Vec<f32>,
    /// Each channel's last `taps` frames, written twice so a window is always one contiguous run.
    history: Vec<f32>,
    at: usize,
    /// Position in units of `1 / out` input frames; at or past `out`, an input frame is due.
    pos: u64,
    step: u64,
    out: u64,
    row: Vec<f32>,
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The zeroth modified Bessel function, for the Kaiser window.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..32 {
        term *= (x / (2.0 * k as f64)).powi(2);
        sum += term;
    }
    sum
}

impl Resampler {
    /// Converts `from` Hz to `to` Hz in `channels` interleaved channels.
    pub(crate) fn new(channels: usize, from: u32, to: u32, quality: Quality) -> Self {
        let g = gcd(u64::from(from), u64::from(to)).max(1);
        let (step, out) = (u64::from(from) / g, u64::from(to) / g);
        let taps = quality.taps();
        // Down, the cut-off falls with the ratio so nothing above the new Nyquist folds back.
        let cutoff = (to as f64 / from as f64).min(1.0) * if taps > 2 { 0.9 } else { 1.0 };
        let half = taps as f64 / 2.0;
        let beta = 8.0;
        let mut table = vec![0.0f32; (PHASES + 1) * taps];
        for (p, row) in table.chunks_exact_mut(taps).enumerate() {
            let frac = p as f64 / PHASES as f64;
            for (k, c) in row.iter_mut().enumerate() {
                // Distance from the tap to the point made, in input frames.
                let t = k as f64 - (half - 1.0) - frac;
                *c = if taps == 2 {
                    (1.0 - t.abs()).max(0.0) as f32
                } else {
                    let x = std::f64::consts::PI * t * cutoff;
                    let sinc = if x.abs() < 1e-9 { 1.0 } else { x.sin() / x };
                    let r = (t / half).clamp(-1.0, 1.0);
                    (sinc * bessel_i0(beta * (1.0 - r * r).sqrt()) / bessel_i0(beta)) as f32
                };
            }
            let sum: f32 = row.iter().sum();
            row.iter_mut().for_each(|c| *c /= sum);
        }
        Resampler {
            channels,
            taps,
            table,
            history: vec![0.0; channels * 2 * taps],
            at: 0,
            pos: out,
            step,
            out,
            row: vec![0.0; taps],
        }
    }

    /// Input frames `process` takes to make `frames` output frames.
    pub(crate) fn needed(&self, frames: usize) -> usize {
        if frames == 0 { 0 } else { ((self.pos + (frames as u64 - 1) * self.step) / self.out) as usize }
    }

    /// Output frames `frames` input frames are enough for.
    pub(crate) fn makes(&self, frames: usize) -> usize {
        let room = (frames as u64 + 1) * self.out;
        if room <= self.pos { 0 } else { ((room - 1 - self.pos) / self.step + 1) as usize }
    }

    /// Makes `out.len() / channels` frames from `input`, which holds at least [`needed`](Self::needed) of them.
    pub(crate) fn process(&mut self, input: &[f32], out: &mut [f32]) {
        let ch = self.channels;
        let mut next = input.chunks_exact(ch);
        for o in out.chunks_exact_mut(ch) {
            while self.pos >= self.out {
                let frame = next.next().unwrap_or(&[]);
                self.push(frame);
                self.pos -= self.out;
            }
            let phase = self.pos as f64 / self.out as f64 * PHASES as f64;
            let p = (phase as usize).min(PHASES - 1);
            let f = (phase - p as f64) as f32;
            let taps = self.taps;
            let (a, b) = (&self.table[p * taps..(p + 1) * taps], &self.table[(p + 1) * taps..(p + 2) * taps]);
            for ((r, &a), &b) in self.row.iter_mut().zip(a).zip(b) {
                *r = a + (b - a) * f;
            }
            for (c, o) in o.iter_mut().enumerate() {
                let start = c * 2 * taps + self.at;
                *o = dot(&self.history[start..start + taps], &self.row);
            }
            self.pos += self.step;
        }
    }

    fn push(&mut self, frame: &[f32]) {
        let taps = self.taps;
        for c in 0..self.channels {
            let x = frame.get(c).copied().unwrap_or(0.0);
            let base = c * 2 * taps;
            self.history[base + self.at] = x;
            self.history[base + self.at + taps] = x;
        }
        self.at = (self.at + 1) % taps;
    }
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    #[cfg(target_arch = "aarch64")]
    if a.len() % 4 == 0 && b.len() == a.len() {
        use std::arch::aarch64::{vaddvq_f32, vdupq_n_f32, vfmaq_f32, vld1q_f32};
        // SAFETY: both runs hold a.len() floats, a multiple of four.
        return unsafe {
            let mut acc = vdupq_n_f32(0.0);
            for i in (0..a.len()).step_by(4) {
                acc = vfmaq_f32(acc, vld1q_f32(a.as_ptr().add(i)), vld1q_f32(b.as_ptr().add(i)));
            }
            vaddvq_f32(acc)
        };
    }
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, hz: f64, frames: usize, channels: usize) -> Vec<f32> {
        (0..frames * channels)
            .map(|i| (2.0 * std::f64::consts::PI * hz * (i / channels) as f64 / f64::from(rate)).sin() as f32)
            .collect()
    }

    /// Runs `input` through in callbacks of `block` output frames, pulling only what each asks.
    fn run(r: &mut Resampler, input: &[f32], channels: usize, block: usize, blocks: usize) -> Vec<f32> {
        let mut out = vec![0.0; block * blocks * channels];
        let mut used = 0;
        for o in out.chunks_exact_mut(block * channels) {
            let n = r.needed(block);
            r.process(&input[used * channels..(used + n) * channels], o);
            used += n;
        }
        out
    }

    #[test]
    fn more_cores_convert_better() {
        let taps: Vec<usize> = [1, 2, 4, 6, 8].iter().map(|&c| Quality::for_cores(c).taps()).collect();
        assert_eq!(taps, [2, 4, 8, 16, 32]);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn the_pull_matches_the_ratio_exactly() {
        let r = Resampler::new(2, 44_100, 48_000, Quality::High);
        assert_eq!(r.needed(0), 0);
        let mut r = r;
        let input = vec![0.0; 2 * 50_000];
        let mut used = 0;
        let mut out = vec![0.0; 2 * 96];
        for _ in 0..500 {
            let n = r.needed(96);
            r.process(&input[2 * used..2 * (used + n)], &mut out);
            used += n;
        }
        // 48000 out frames from 44100 in, give or take the one due next.
        assert!((used as i64 - 44_100).abs() <= 1, "{used}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_tone_comes_through_at_its_pitch_and_level_at_every_quality() {
        for q in [Quality::Fastest, Quality::Low, Quality::Medium, Quality::High, Quality::Best] {
            let input = sine(44_100, 1000.0, 20_000, 2);
            let mut r = Resampler::new(2, 44_100, 48_000, q);
            let out = run(&mut r, &input, 2, 192, 90);
            let lag = q.taps() as f64 / 2.0;
            let mut err = 0.0f64;
            for i in 2000..17_000 {
                let t = i as f64 * 44_100.0 / 48_000.0 - lag;
                let want = (2.0 * std::f64::consts::PI * 1000.0 * t / 44_100.0).sin();
                err = err.max((f64::from(out[2 * i]) - want).abs());
                assert_eq!(out[2 * i], out[2 * i + 1]);
            }
            let limit = if q == Quality::Fastest { 0.02 } else { 0.01 };
            assert!(err < limit, "{q:?}: {err}");
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn going_down_keeps_what_is_above_the_new_nyquist_out() {
        let input = sine(96_000, 30_000.0, 40_000, 1);
        let mut r = Resampler::new(1, 96_000, 48_000, Quality::Best);
        let out = run(&mut r, &input, 1, 100, 190);
        let peak = out[2000..].iter().fold(0.0f32, |m, &x| m.max(x.abs()));
        assert!(peak < 0.05, "{peak}");
    }

    #[test]
    fn neon_and_plain_dot_agree() {
        let a: Vec<f32> = (0..32).map(|i| i as f32 * 0.1).collect();
        let b: Vec<f32> = (0..32).map(|i| 1.0 - i as f32 * 0.03).collect();
        let plain: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
        assert!((dot(&a, &b) - plain).abs() < 1e-3);
    }
}
