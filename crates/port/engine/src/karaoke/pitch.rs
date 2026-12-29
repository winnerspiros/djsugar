//! A sung pitch from short frames of a voice: YIN's difference function, taken through an FFT, gives
//! candidate periods under a spread of thresholds; a Viterbi walk over pitch bins with a voiceless state picks
//! the steadiest path (the probabilistic YIN idea), live with a short look-back or over a whole take.

use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex};

/// The rate frames are analysed at: plenty for a voice and cheap.
pub const RATE: u32 = 16_000;
/// Samples in a frame (40 ms) and between frames (10 ms).
pub const FRAME: usize = 640;
pub const HOP: usize = 160;
/// The lowest and highest notes looked for, as MIDI numbers (C2 to C6).
pub const LOWEST: f32 = 36.0;
pub const HIGHEST: f32 = 84.0;
/// Pitch bins a semitone holds in the walk (20 cents each).
const PER_SEMITONE: f32 = 5.0;
const BINS: usize = ((HIGHEST - LOWEST) * PER_SEMITONE) as usize + 1;
/// The farthest a voice moves between frames, in bins, and the cost of turning voiced or voiceless.
const REACH: usize = 12;
const SWITCH: f32 = 0.02;
/// The thresholds tried and the share of belief each gets, falling off like the beta prior's middle.
const THRESHOLDS: [(f32, f32); 6] = [(0.05, 0.08), (0.1, 0.22), (0.15, 0.25), (0.2, 0.2), (0.3, 0.15), (0.4, 0.1)];
/// Frames below this level (RMS) are taken as silence.
const QUIET: f32 = 0.004;

/// MIDI note number of a frequency.
pub fn midi(hz: f32) -> f32 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

/// Frequency of a MIDI note number.
pub fn hz(midi: f32) -> f32 {
    440.0 * 2f32.powf((midi - 69.0) / 12.0)
}

/// One frame's guesses: periods' pitches (MIDI) with the belief in each, and the frame's level.
#[derive(Clone, Debug, Default)]
pub struct Guess {
    pub candidates: Vec<(f32, f32)>,
    pub level: f32,
}

/// YIN on one frame at a time, its FFT planned once.
pub struct Yin {
    fft: Arc<dyn RealToComplex<f32>>,
    buf: Vec<f32>,
    spec: Vec<realfft::num_complex::Complex<f32>>,
    diff: Vec<f32>,
}

impl Default for Yin {
    fn default() -> Self {
        let n = (FRAME * 2).next_power_of_two();
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(n);
        let spec = fft.make_output_vec();
        Self { fft, buf: vec![0.0; n], spec, diff: vec![0.0; FRAME / 2] }
    }
}

impl Yin {
    /// The candidates of a frame of [`FRAME`] samples at [`RATE`].
    pub fn guess(&mut self, frame: &[f32]) -> Guess {
        let w = FRAME / 2;
        let level = (frame.iter().map(|x| x * x).sum::<f32>() / frame.len().max(1) as f32).sqrt();
        if frame.len() < FRAME || level < QUIET {
            return Guess { candidates: Vec::new(), level };
        }
        // Autocorrelation through the power spectrum; the inverse is folded in by a second forward pass of the
        // even power spectrum, which is real and symmetric.
        self.buf.fill(0.0);
        self.buf[..FRAME].copy_from_slice(&frame[..FRAME]);
        let _ = self.fft.process(&mut self.buf, &mut self.spec);
        let n = self.buf.len();
        for (k, c) in self.spec.iter().enumerate() {
            self.buf[k] = c.norm_sqr();
            if k > 0 && k < n - k {
                self.buf[n - k] = self.buf[k];
            }
        }
        let _ = self.fft.process(&mut self.buf, &mut self.spec);
        let scale = 1.0 / n as f32;
        // d(tau) = sum x[j]^2 + sum x[j+tau]^2 - 2 r(tau) over the overlap, its energies from running sums.
        let whole: f32 = frame[..FRAME].iter().map(|x| x * x).sum();
        let (mut head, mut tail) = (whole, whole);
        self.diff[0] = 1.0;
        let mut total = 0.0;
        for tau in 1..w {
            head -= frame[FRAME - tau] * frame[FRAME - tau];
            tail -= frame[tau - 1] * frame[tau - 1];
            let d = (head + tail - 2.0 * self.spec[tau].re * scale).max(0.0);
            total += d;
            self.diff[tau] = if total > 0.0 { d * tau as f32 / total } else { 1.0 };
        }
        let shortest = (RATE as f32 / hz(HIGHEST)).floor() as usize;
        let longest = ((RATE as f32 / hz(LOWEST)).ceil() as usize).min(w - 2);
        let mut candidates: Vec<(f32, f32)> = Vec::new();
        for (threshold, share) in THRESHOLDS {
            let Some(tau) = (shortest.max(2)..longest).find(|&t| {
                self.diff[t] < threshold && self.diff[t] <= self.diff[t - 1] && self.diff[t] <= self.diff[t + 1]
            }) else {
                continue;
            };
            let (a, b, c) = (self.diff[tau - 1], self.diff[tau], self.diff[tau + 1]);
            let bend = a - 2.0 * b + c;
            let exact = if bend.abs() > 1e-9 { tau as f32 + 0.5 * (a - c) / bend } else { tau as f32 };
            let m = midi(RATE as f32 / exact);
            let belief = share * (1.0 - b).clamp(0.0, 1.0);
            match candidates.iter_mut().find(|(p, _)| (p - m).abs() < 0.3) {
                Some(c) => c.1 += belief,
                None => candidates.push((m, belief)),
            }
        }
        Guess { candidates, level }
    }
}

fn bin(m: f32) -> Option<usize> {
    let b = ((m - LOWEST) * PER_SEMITONE).round();
    (b >= 0.0 && (b as usize) < BINS).then_some(b as usize)
}

fn bin_pitch(b: usize) -> f32 {
    LOWEST + b as f32 / PER_SEMITONE
}

/// Emission score of each state for a guess: the bins near its candidates, and the voiceless state last.
fn emissions(g: &Guess, out: &mut [f32]) {
    out.fill(1e-4);
    let voiced: f32 = g.candidates.iter().map(|c| c.1).sum::<f32>().min(0.99);
    for &(m, belief) in &g.candidates {
        if let Some(b) = bin(m) {
            out[b] += belief;
            out[b.saturating_sub(1)] += belief * 0.3;
            if b + 1 < BINS {
                out[b + 1] += belief * 0.3;
            }
        }
    }
    out[BINS] = (1.0 - voiced).max(0.01);
}

/// The steadiest path through a run of guesses: a pitch (MIDI, fine) per frame, or `None` where unvoiced.
pub fn walk(guesses: &[Guess]) -> Vec<Option<f32>> {
    let states = BINS + 1;
    let mut score = vec![0f32; states];
    let mut next = vec![0f32; states];
    let mut e = vec![0f32; states];
    let mut back: Vec<u16> = vec![0; guesses.len() * states];
    let switch = SWITCH.ln();
    let stay = (1.0 - SWITCH).ln();
    for (t, g) in guesses.iter().enumerate() {
        emissions(g, &mut e);
        for s in 0..states {
            let (best, from) = if t == 0 {
                (0.0, s)
            } else if s == BINS {
                let (mut best, mut from) = (score[BINS] + stay, BINS);
                for (p, &v) in score[..BINS].iter().enumerate() {
                    if v + switch > best {
                        (best, from) = (v + switch, p);
                    }
                }
                (best, from)
            } else {
                let (lo, hi) = (s.saturating_sub(REACH), (s + REACH).min(BINS - 1));
                let (mut best, mut from) = (score[BINS] + switch, BINS);
                for (p, &v) in score.iter().enumerate().take(hi + 1).skip(lo) {
                    let jump = (p as f32 - s as f32).abs() / REACH as f32;
                    let v = v + stay - jump * 2.0;
                    if v > best {
                        (best, from) = (v, p);
                    }
                }
                (best, from)
            };
            next[s] = best + e[s].ln();
            back[t * states + s] = from as u16;
        }
        std::mem::swap(&mut score, &mut next);
    }
    let mut path = vec![None; guesses.len()];
    let Some(mut s) = score.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i) else {
        return path;
    };
    for t in (0..guesses.len()).rev() {
        path[t] = (s != BINS).then(|| {
            // The bin keeps the path; the frame's own nearest candidate gives the fine pitch.
            let rough = bin_pitch(s);
            guesses[t]
                .candidates
                .iter()
                .map(|c| c.0)
                .min_by(|a, b| (a - rough).abs().total_cmp(&(b - rough).abs()))
                .filter(|m| (m - rough).abs() < 0.5)
                .unwrap_or(rough)
        });
        s = back[t * states + s] as usize;
    }
    path
}

/// Brings audio at `rate` down to [`RATE`] by averaging (voice needs little above 4 kHz), keeping the remainder.
#[derive(Debug, Default)]
pub struct Down {
    step: f64,
    phase: f64,
    sum: f32,
    count: u32,
}

impl Down {
    pub fn new(rate: u32) -> Self {
        Self { step: f64::from(RATE) / f64::from(rate.max(1)), ..Self::default() }
    }

    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        for &x in input {
            self.sum += x;
            self.count += 1;
            self.phase += self.step;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
                out.push(self.sum / self.count as f32);
                (self.sum, self.count) = (0.0, 0);
            }
        }
    }
}

/// A voice tracked as it comes: frames are taken every [`HOP`], and the walk over the last [`LOOK`] frames
/// gives the pitch a few frames back, steady but still quick enough to draw live.
pub struct Live {
    yin: Yin,
    down: Down,
    pending: Vec<f32>,
    recent: std::collections::VecDeque<Guess>,
    /// Frames taken so far, and samples at [`RATE`].
    pub frames: u64,
    taken: u64,
}

/// Frames the live walk looks over, and how many it lags behind the newest.
pub const LOOK: usize = 12;
pub const LAG: usize = 3;

impl Live {
    pub fn new(rate: u32) -> Self {
        Self {
            yin: Yin::default(),
            down: Down::new(rate),
            pending: Vec::with_capacity(FRAME * 4),
            recent: std::collections::VecDeque::with_capacity(LOOK + 1),
            frames: 0,
            taken: 0,
        }
    }

    /// Seconds from the middle of frame `n` to the newest sample taken.
    pub fn behind(&self, n: u64) -> f64 {
        (self.taken as f64 - (n * HOP as u64) as f64 - FRAME as f64 * 0.5) / f64::from(RATE)
    }

    /// Takes audio and hands each frame's pitch (`frame number`, MIDI or `None`, level) to `got`.
    pub fn push(&mut self, input: &[f32], mut got: impl FnMut(u64, Option<f32>, f32)) {
        let before = self.pending.len();
        self.down.push(input, &mut self.pending);
        self.taken += (self.pending.len() - before) as u64;
        while self.pending.len() >= FRAME {
            let g = self.yin.guess(&self.pending[..FRAME]);
            self.pending.drain(..HOP);
            if self.recent.len() == LOOK {
                self.recent.pop_front();
            }
            self.recent.push_back(g);
            self.frames += 1;
            if self.recent.len() > LAG {
                let path = walk(self.recent.make_contiguous());
                let at = self.recent.len() - 1 - LAG;
                got(self.frames - 1 - LAG as u64, path[at], self.recent[at].level);
            }
        }
    }
}

/// The pitch track of a whole take at `rate`: one entry per [`HOP`] at [`RATE`].
pub fn track(samples: &[f32], rate: u32) -> Vec<Option<f32>> {
    take(samples, rate, &mut |_| {}).0
}

/// As [`track`], with each frame's level; `progress` hears the share done (0 to 1) as it goes.
pub fn take(samples: &[f32], rate: u32, progress: &mut dyn FnMut(f32)) -> (Vec<Option<f32>>, Vec<f32>) {
    let mut down = Down::new(rate);
    let mut s = Vec::with_capacity(samples.len() / 2);
    down.push(samples, &mut s);
    let mut yin = Yin::default();
    let n = s.len().saturating_sub(FRAME) / HOP + 1;
    let mut guesses = Vec::with_capacity(n);
    for i in 0..n {
        guesses.push(yin.guess(s.get(i * HOP..i * HOP + FRAME).unwrap_or(&[])));
        if i % 1_000 == 0 {
            progress(0.8 * i as f32 / n as f32);
        }
    }
    let path = walk(&guesses);
    progress(1.0);
    (path, guesses.iter().map(|g| g.level).collect())
}

/// Seconds from the start of the take to the middle of frame `n`.
pub fn frame_seconds(n: u64) -> f64 {
    (n as f64 * HOP as f64 + FRAME as f64 * 0.5) / f64::from(RATE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, rate: u32, seconds: f32, harmonics: bool) -> Vec<f32> {
        let n = (rate as f32 * seconds) as usize;
        (0..n)
            .map(|i| {
                let t = i as f32 / rate as f32;
                let w = std::f32::consts::TAU * hz * t;
                if harmonics { 0.3 * w.sin() + 0.2 * (2.0 * w).sin() + 0.1 * (3.0 * w).sin() } else { 0.4 * w.sin() }
            })
            .collect()
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_pure_tone_is_heard_at_its_pitch() {
        for want in [110.0, 220.0, 261.63, 440.0, 659.25] {
            let track = track(&tone(want, 48_000, 0.6, false), 48_000);
            let voiced: Vec<f32> = track.iter().flatten().copied().collect();
            assert!(voiced.len() > track.len() * 8 / 10, "{want} Hz: most frames voiced");
            let mean = voiced.iter().sum::<f32>() / voiced.len() as f32;
            assert!((mean - midi(want)).abs() < 0.15, "{want} Hz heard as {} not {}", mean, midi(want));
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_voice_like_tone_with_overtones_keeps_its_octave() {
        let track = track(&tone(196.0, 44_100, 0.6, true), 44_100);
        let voiced: Vec<f32> = track.iter().flatten().copied().collect();
        assert!(voiced.iter().all(|m| (m - midi(196.0)).abs() < 0.3), "{voiced:?}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn silence_and_noise_are_unvoiced() {
        assert!(track(&vec![0.0; 16_000], 16_000).iter().all(Option::is_none));
        let mut seed = 1u32;
        let noise: Vec<f32> = (0..16_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / (1u32 << 24) as f32 * 0.4 - 0.2
            })
            .collect();
        let t = track(&noise, 16_000);
        assert!(t.iter().filter(|p| p.is_some()).count() < t.len() / 4, "noise mostly unvoiced");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn the_live_tracker_follows_a_step_between_notes() {
        let mut take = tone(220.0, 48_000, 0.5, true);
        take.extend(tone(293.66, 48_000, 0.5, true));
        let mut live = Live::new(48_000);
        let mut heard = Vec::new();
        for chunk in take.chunks(480) {
            live.push(chunk, |n, p, _| heard.push((n, p)));
        }
        let at = |secs: f64| heard.iter().find(|(n, _)| frame_seconds(*n) >= secs).and_then(|h| h.1);
        assert!((at(0.25).expect("voiced") - midi(220.0)).abs() < 0.3);
        assert!((at(0.8).expect("voiced") - midi(293.66)).abs() < 0.3);
        let last = heard.last().expect("frames").0;
        assert!((live.behind(last) - (LAG as f64 + 2.0) * 0.01).abs() < 0.011, "{}", live.behind(last));
    }
}
