//! Keeps an output device that runs on its own crystal in step with the one the engine runs on. The engine's
//! device hands each other device its audio through a ring; that device's callback plays it through a
//! resampler whose rate a PI controller bends, by at most [`MAX_BEND`], to hold the ring at a steady fill.
//! Two crystals a hundred parts per million apart then stay together for good: no audio is dropped or
//! doubled, so nothing clicks, and the delay through the ring stays put, so outputs lined up stay lined up.

use rtrb::Consumer;

/// Taps of the interpolation filter: a windowed sinc, flat to 20 kHz at 48 kHz.
pub(crate) const TAPS: usize = 24;
/// Fractional positions the filter is tabled at; between two, its taps are interpolated.
const PHASES: usize = 256;
/// The farthest the rate is bent: ten times a cheap crystal's error.
pub(crate) const MAX_BEND: f64 = 1e-3;
/// Samples in a frame at most: two for each of sixteen routes.
pub(crate) const MAX_WIDTH: usize = 32;
/// The controller's natural frequency, radians per second: it settles in about twenty seconds, slow enough that
/// the ring's sawtooth fill (the two devices' callbacks taking turns) bends the rate by a hair at most.
const OMEGA: f64 = 0.3;
/// How long the ring's fill is smoothed over, in seconds.
const SMOOTH: f64 = 0.5;

/// The windowed-sinc taps for each phase, normalised to unit gain.
fn kernel() -> Box<[f32]> {
    fn i0(x: f64) -> f64 {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..32 {
            term *= (x / (2.0 * k as f64)).powi(2);
            sum += term;
        }
        sum
    }
    let (beta, cutoff) = (6.0, 0.5);
    let half = TAPS as f64 / 2.0;
    let mut k = vec![0.0f32; (PHASES + 1) * TAPS];
    for p in 0..=PHASES {
        let row = &mut k[p * TAPS..(p + 1) * TAPS];
        let mut taps = [0.0f64; TAPS];
        for (j, t) in taps.iter_mut().enumerate() {
            // Tap `j`'s distance from the point read, which lies `p / PHASES` past the middle of the window.
            let x = j as f64 - (half - 1.0) - p as f64 / PHASES as f64;
            let sinc = if x == 0.0 {
                1.0
            } else {
                (std::f64::consts::PI * 2.0 * cutoff * x).sin() / (std::f64::consts::PI * 2.0 * cutoff * x)
            };
            let w = (1.0 - (x / half).powi(2)).max(0.0);
            *t = sinc * i0(beta * w.sqrt()) / i0(beta);
        }
        let sum: f64 = taps.iter().sum();
        for (r, t) in row.iter_mut().zip(taps) {
            *r = (t / sum) as f32;
        }
    }
    k.into()
}

/// One device's side of the ring: plays what it holds at the rate that keeps it at its target fill.
pub(crate) struct Follower {
    width: usize,
    kernel: Box<[f32]>,
    /// The last [`TAPS`] frames, twice over, so a window of them always lies in one piece.
    hist: Box<[f32]>,
    at: usize,
    /// How far past the window's middle the next frame is read, in frames.
    frac: f64,
    /// Frames taken from the ring for each frame played.
    ratio: f64,
    integral: f64,
    smooth: f64,
    /// Playing; else waiting, silent, for the ring to fill to its target.
    primed: bool,
    /// The longest callback seen, in frames.
    period: usize,
    /// Times the ring ran dry.
    pub(crate) underruns: u32,
}

impl Follower {
    /// For rings of frames of `width` samples (at most [`MAX_WIDTH`]). Allocates; the callback never does.
    pub(crate) fn new(width: usize) -> Self {
        let width = width.min(MAX_WIDTH);
        Follower {
            width,
            kernel: kernel(),
            hist: vec![0.0; 2 * TAPS * width].into(),
            at: 0,
            frac: 0.0,
            ratio: 1.0,
            integral: 0.0,
            smooth: 0.0,
            primed: false,
            period: 0,
            underruns: 0,
        }
    }

    /// Starts over, silent until the ring fills again: a device back after it went away.
    pub(crate) fn restart(&mut self) {
        self.primed = false;
        self.hist.fill(0.0);
    }

    /// The fill aimed at, in frames, when the engine's device calls back every `clock` frames: this device's
    /// callback and the clock's both fit, with half the longer to spare and a millisecond more.
    pub(crate) fn target(&self, clock: usize, rate: f64) -> f64 {
        let (own, clock) = (self.period as f64, clock as f64);
        own + clock + own.max(clock) / 2.0 + rate / 1000.0
    }

    /// Frames between what the engine made and what this device plays, at the last callback.
    pub(crate) fn delay(&self, rx: &Consumer<f32>) -> f64 {
        (rx.slots() / self.width) as f64 - self.frac + TAPS as f64 / 2.0
    }

    /// Plays `frames` frames from `rx`, handing each to `put`; `clock` is the engine device's callback size.
    pub(crate) fn play(
        &mut self,
        rx: &mut Consumer<f32>,
        frames: usize,
        clock: usize,
        rate: f64,
        mut put: impl FnMut(&[f32]),
    ) {
        let w = self.width;
        self.period = self.period.max(frames);
        let target = self.target(clock, rate);
        let level = (rx.slots() / w) as f64 - self.frac;
        if !self.primed || level > 2.0 * target + rate * 0.05 {
            // Starting, back from a dry ring or a device gone a while: wait for enough, drop what is too much,
            // and go on from there with the rate unbent.
            if level < target {
                let silence = [0.0f32; MAX_WIDTH];
                (0..frames).for_each(|_| put(&silence[..w]));
                self.primed = false;
                return;
            }
            let extra = (level - target) as usize * w;
            if let Ok(old) = rx.read_chunk(extra.min(rx.slots() / w * w)) {
                old.commit_all();
            }
            self.primed = true;
            self.integral = 0.0;
            self.ratio = 1.0;
            self.smooth = target;
        }
        let level = (rx.slots() / w) as f64 - self.frac;
        let dt = frames as f64 / rate;
        self.smooth += (level - self.smooth) * (dt / SMOOTH).min(1.0);
        // The error in seconds; a ring fuller than aimed at is read faster.
        let err = (self.smooth - target) / rate;
        self.integral = (self.integral + OMEGA * OMEGA * err * dt).clamp(-MAX_BEND, MAX_BEND);
        self.ratio = 1.0 + (2.0 * OMEGA * err + self.integral).clamp(-MAX_BEND, MAX_BEND);

        let mut frame = [0.0f32; MAX_WIDTH];
        for _ in 0..frames {
            self.frac += self.ratio;
            while self.frac >= 1.0 {
                self.frac -= 1.0;
                self.take(rx);
            }
            let phase = self.frac * PHASES as f64;
            let p = (phase as usize).min(PHASES - 1);
            let t = (phase - p as f64) as f32;
            let (a, b) = (&self.kernel[p * TAPS..(p + 1) * TAPS], &self.kernel[(p + 1) * TAPS..(p + 2) * TAPS]);
            let window = &self.hist[self.at * w..(self.at + TAPS) * w];
            let out = &mut frame[..w];
            out.fill(0.0);
            for (j, x) in window.chunks_exact(w).enumerate() {
                let c = a[j] + (b[j] - a[j]) * t;
                for (o, x) in out.iter_mut().zip(x) {
                    *o += c * x;
                }
            }
            put(out);
        }
    }

    /// Moves the next frame of the ring into the window; a dry ring gives silence and starts over.
    fn take(&mut self, rx: &mut Consumer<f32>) {
        let w = self.width;
        let (lo, hi) = (self.at * w, (self.at + TAPS) * w);
        if rx.slots() >= w && self.primed {
            for k in 0..w {
                let v = rx.pop().unwrap_or(0.0);
                self.hist[lo + k] = v;
                self.hist[hi + k] = v;
            }
        } else {
            if self.primed {
                self.underruns += 1;
            }
            self.primed = false;
            self.hist[lo..lo + w].fill(0.0);
            self.hist[hi..hi + w].fill(0.0);
        }
        self.at = (self.at + 1) % TAPS;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The engine's device at `rate` calling back every `clock` frames and another `ppm` faster every `own`
    /// frames, for `seconds`: a sine of `hz` goes through. Gives each callback's delay (in seconds) after the
    /// first half minute and what the other device played.
    fn run(rate: f64, ppm: f64, clock: usize, own: usize, seconds: f64, hz: f64) -> (Vec<f64>, Vec<f32>, u32) {
        let (mut tx, mut rx) = rtrb::RingBuffer::<f32>::new((rate * 0.5) as usize);
        let mut f = Follower::new(1);
        let own_rate = rate * (1.0 + ppm * 1e-6);
        let (mut made, mut t_clock, mut t_own) = (0u64, 0.0, 0.0);
        let (mut delays, mut out) = (Vec::new(), Vec::new());
        while t_clock < seconds {
            if t_clock <= t_own {
                for _ in 0..clock {
                    let v = (2.0 * std::f64::consts::PI * hz * made as f64 / rate).sin() as f32;
                    let _ = tx.push(v);
                    made += 1;
                }
                t_clock += clock as f64 / rate;
            } else {
                // The frame this callback starts on was made at `made - delay` of the clock's frames: how far
                // its time lies from this device's is how far apart the two are heard.
                if t_own > 30.0 {
                    delays.push(t_own - (made as f64 - f.delay(&rx)) / rate);
                }
                f.play(&mut rx, own, clock, rate, |s| out.push(s[0]));
                t_own += own as f64 / own_rate;
            }
        }
        (delays, out, f.underruns)
    }

    /// The largest jump between neighbouring samples, past the start.
    fn largest_step(out: &[f32], from: usize) -> f32 {
        out[from..].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn clocks_100_ppm_apart_stay_within_a_millisecond_without_a_click() {
        let rate = 16_000.0;
        for ppm in [100.0, -100.0] {
            let (delays, out, underruns) = run(rate, ppm, 256, 160, 240.0, 440.0);
            let mean = delays.iter().sum::<f64>() / delays.len() as f64;
            let spread = delays.iter().map(|d| (d - mean).abs()).fold(0.0, f64::max);
            assert!(spread < 0.001, "{ppm} ppm: the delay wandered {:.2} ms", spread * 1e3);
            assert_eq!(underruns, 0, "{ppm} ppm");
            // A 440 Hz sine of unit height moves at most 2π·440/16000 per sample; a dropped or doubled
            // sample would jump further.
            let most = (2.0 * std::f64::consts::PI * 440.0 / rate) as f32;
            let step = largest_step(&out, (rate * 2.0) as usize);
            assert!(step < most * 1.05, "{ppm} ppm: a step of {step} (a sine moves {most})");
        }
    }

    #[test]
    fn a_device_back_after_going_away_starts_again_in_step() {
        let rate = 16_000.0;
        let (mut tx, mut rx) = rtrb::RingBuffer::<f32>::new((rate * 0.5) as usize);
        let mut f = Follower::new(1);
        let mut sink = |_: &[f32]| {};
        for _ in 0..200 {
            let _ = tx.write_chunk_uninit(128).map(|c| c.fill_from_iter(std::iter::repeat(0.5)));
            f.play(&mut rx, 128, 128, rate, &mut sink);
        }
        // The device goes away: the engine's side writes on and finds the ring full, never waiting.
        for _ in 0..500 {
            if let Ok(c) = tx.write_chunk_uninit(128.min(tx.slots())) {
                c.fill_from_iter(std::iter::repeat(0.5));
            }
        }
        assert_eq!(tx.slots(), 0);
        f.restart();
        f.play(&mut rx, 128, 128, rate, &mut sink);
        let target = f.target(128, rate);
        assert!((f.delay(&rx) - TAPS as f64 / 2.0 - target).abs() < 129.0, "{} vs {target}", f.delay(&rx));
        for _ in 0..1000 {
            let _ = tx.write_chunk_uninit(128).map(|c| c.fill_from_iter(std::iter::repeat(0.5)));
            f.play(&mut rx, 128, 128, rate, &mut sink);
        }
        assert_eq!(f.underruns, 0);
    }

    #[test]
    fn the_filter_keeps_the_level_up_to_20_khz_at_every_phase() {
        let k = kernel();
        for p in [0, PHASES / 4, PHASES / 2, PHASES - 1] {
            let row = &k[p * TAPS..(p + 1) * TAPS];
            for hz in [100.0, 1000.0, 10_000.0, 18_000.0, 20_000.0] {
                let w = 2.0 * std::f64::consts::PI * hz / 48_000.0;
                let (re, im) = row.iter().enumerate().fold((0.0, 0.0), |(re, im), (j, &c)| {
                    (re + f64::from(c) * (w * j as f64).cos(), im + f64::from(c) * (w * j as f64).sin())
                });
                let db = 10.0 * (re * re + im * im).log10();
                assert!(db.abs() < 0.05, "phase {p}, {hz} Hz: {db:.2} dB");
            }
        }
    }
}
