//! Vinyl motion and needle shaper for the Release effects.

/// The motion of a back spin, in times the normal speed, at t = 0..1 of its length. The
/// hand catches the record and throws it back (the speed glides through zero, the "zip"
/// of a real spin), then the platter coasts to a stop against the friction of the mat.
#[derive(Clone, Copy, Debug, Default)]
pub struct BackSpinMotion;

impl BackSpinMotion {
    /// Part of the spin the hand takes to throw the record back.
    pub const K_CATCH: f64 = 0.08;

    /// peak: top backward speed.
    pub fn velocity(t: f64, peak: f64) -> f64 {
        if t >= 1.0 {
            return 0.0;
        }
        if t < Self::K_CATCH {
            let u = t / Self::K_CATCH;
            let smooth = u * u * (3.0 - 2.0 * u);
            return 1.0 - (1.0 + peak) * smooth;
        }
        let u = (t - Self::K_CATCH) / (1.0 - Self::K_CATCH);
        -peak * (1.0 - u) * (1.0 - u)
    }

    /// How far back the spin travels, in frames, for a length in frames
    /// and a peak speed: the throw (the speed eases from 1 to -peak) and
    /// the coast (a third of peak x its part).
    pub fn distance(frames: f64, peak: f64) -> f64 {
        frames * (peak * Self::K_BACK_PER_PEAK - Self::K_CATCH / 2.0)
    }

    /// The highest peak speed that stays within the audio there is.
    pub fn peak_for(available_frames: f64, frames: f64, max_peak: f64) -> f64 {
        ((available_frames / frames + Self::K_CATCH / 2.0) / Self::K_BACK_PER_PEAK).clamp(0.0, max_peak)
    }

    const K_BACK_PER_PEAK: f64 = (1.0 - Self::K_CATCH) / 3.0 + Self::K_CATCH / 2.0;
}

/// The RIAA playback curve's corners, Hz: poles at 50 and 2122, a zero at 500 (time constants 3180, 318, 75 us).
const RIAA: [f64; 3] = [50.05, 500.5, 2122.1];

/// Seconds the needle's shape takes to follow the record's speed.
const TUNE_EASE: f64 = 0.02;

/// A record at `v` times its speed through a cartridge, which reads the groove's velocity, and an RIAA stage meeting
/// pitches shifted by `v`: `v * D(f) / D(f / v)`, full level far up and `v` low down, so a slow drag is boomy, not
/// just quiet, and a held record silent.
#[derive(Clone, Debug, Default)]
pub struct NeedleShaper {
    /// Each section's state per channel, its coefficients `(b0, b1, a1)`, and the speed they are for: retuned each
    /// frame the speed moves, as coefficients held for even 8 frames step the sound in a zipper.
    state: [[f32; 3]; 2],
    coef: [(f32, f32, f32); 3],
    speed: Option<f64>,
    /// The speed the shape is tuned to, eased after the record's own.
    tuned: f64,
}

impl NeedleShaper {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Shapes a stereo frame read at `velocity` times the normal speed, at `rate` Hz out.
    pub fn process(&mut self, left: &mut f32, right: &mut f32, velocity: f64, rate: f64) {
        let speed = velocity.abs();
        // Retuned straight to a chirp's turns, the shelves' states swung into a click 6 dB louder than without them.
        let ease = (1.0 / (TUNE_EASE * rate)).min(1.0);
        let tuned = if self.speed.is_none() { speed } else { self.tuned + (speed - self.tuned) * ease };
        self.tuned = tuned;
        let target = tuned.clamp(0.25, 1.0);
        if self.speed.is_none_or(|s| (s.clamp(0.25, 1.0) - target).abs() > 1e-6) {
            self.retune(tuned, rate);
        }
        let level = speed.min(1.0) as f32;
        for (c, x) in [left, right].into_iter().enumerate() {
            let mut y = *x;
            for (s, &(b0, b1, a1)) in self.state[c].iter_mut().zip(&self.coef) {
                // Transposed direct form II, one pole and one zero.
                let out = b0 * y + *s;
                *s = b1 * y - a1 * out;
                y = out;
            }
            *x = y * level;
        }
    }

    /// The three shelves of `D(f) / D(f / v)`, each a zero over a pole by the bilinear transform with both
    /// corners prewarped, so each has the analogue one's gain at DC and far up.
    fn retune(&mut self, speed: f64, rate: f64) {
        // Under a quarter speed the shape holds (its corners are under the band by then), as retuning it nearer
        // zero swings the lifting sections' states by up to 1 / v. Past normal speed the record plays flat: its
        // lift of up to 9 dB at a backspin's 10x would only crush in the limiter.
        let v = speed.clamp(0.25, 1.0);
        let [p1, z, p2] = RIAA;
        let nyq = rate * 0.49;
        let k = |hz: f64| 1.0 / (std::f64::consts::PI * hz.min(nyq) / rate).tan();
        let shelf = |zero: f64, pole: f64| {
            let (kz, kp) = (k(zero), k(pole));
            (((1.0 + kz) / (1.0 + kp)) as f32, ((1.0 - kz) / (1.0 + kp)) as f32, ((1.0 - kp) / (1.0 + kp)) as f32)
        };
        // The two that lift the highs by 1 / v first, the one cutting them by v last: retuned frame by frame, any
        // other order swings their states into a zipper 30 dB louder through a scratch's turns.
        self.coef = [shelf(p2 * v, p2), shelf(p1 * v, p1), shelf(z, z * v)];
        self.speed = Some(speed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The level a tone at `hz` played at `speed` comes out at, in dB.
    fn gain_db(speed: f64, hz: f64) -> f64 {
        let rate = 48_000.0;
        let mut n = NeedleShaper::default();
        let (mut peak, frames) = (0.0f32, 48_000);
        for i in 0..frames {
            let x = (std::f64::consts::TAU * hz * i as f64 / rate).sin() as f32;
            let (mut l, mut r) = (x, x);
            n.process(&mut l, &mut r, speed, rate);
            if i > frames / 2 {
                peak = peak.max(l.abs());
            }
        }
        20.0 * f64::from(peak).log10()
    }

    /// The RIAA playback curve's gain at `hz`.
    fn riaa(hz: f64) -> f64 {
        let [p1, z, p2] = RIAA;
        let at = |c: f64| (1.0 + (hz / c).powi(2)).sqrt();
        at(z) / (at(p1) * at(p2))
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
    fn a_record_played_slower_follows_the_riaa_arithmetic_and_faster_plays_flat() {
        for hz in [60.0, 1_000.0] {
            assert!(gain_db(1.0, hz).abs() < 0.05);
        }
        for (speed, hz) in [(0.5, 40.0), (0.5, 1_000.0), (0.5, 5_000.0), (0.3, 300.0)] {
            let want = 20.0 * (speed * riaa(hz) / riaa(hz / speed)).log10();
            let got = gain_db(speed, hz);
            assert!((got - want).abs() < 0.3, "{speed}x {hz} Hz: {got:.2} dB, {want:.2} wanted");
        }
        assert!(gain_db(2.0, 100.0).abs() < 0.05 && gain_db(2.0, 5_000.0).abs() < 0.05, "faster plays flat");
        assert!(gain_db(0.0, 1_000.0) < -120.0, "a held record is silent");
    }
}
