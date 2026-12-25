//! Vinyl brake, backspin and soft start: the stock app's alpha-beta filter steering a deck's speed to a target at
//! 1 kHz. The engine runs them from each deck's `brake`, `spinback` and `softstart` controls; controller scripts'
//! `engine.brake/spinback/softStart` set those controls, and the scratch wheel uses the same filter.

/// The filter's step, in seconds.
pub const RAMP_DT: f64 = 0.001;
/// The speed a brake ends at (and a backspin, backwards).
pub const BRAKE_RAMP_TO: f64 = 0.01;
/// The rate a backspin starts at unless told otherwise, as the stock `engine.spinback`.
pub const SPINBACK_RATE: f64 = -10.0;

/// The stock mappings' alpha-beta filter, which turns jog wheel ticks into a smooth playback speed.
#[derive(Clone, Copy, Debug, Default)]
pub struct AlphaBeta {
    pub dt: f64,
    pub x: f64,
    pub v: f64,
    pub alpha: f64,
    pub beta: f64,
}

impl AlphaBeta {
    pub fn init(&mut self, dt: f64, v: f64, alpha: f64, beta: f64) {
        *self = Self { dt, x: 0.0, v, alpha, beta };
    }

    pub fn observation(&mut self, dx: f64) {
        let predicted_x = self.x + self.dt * self.v;
        let residual = dx - predicted_x;
        self.x = predicted_x + residual * self.alpha;
        self.v += residual * self.beta / self.dt;
        self.x -= dx;
    }
}

/// The filter's gains for a ramp of this factor, as the stock app has them (above 1 it grows ten times slower).
pub fn gains(factor: f64) -> (f64, f64) {
    let factor = if factor > 1.0 { (factor - 1.0) / 10.0 + 1.0 } else { factor };
    (1.0 / 512.0, (1.0 / 512.0) / 1024.0 * factor)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Brake,
    Spinback,
    SoftStart,
}

/// One ramp under way: the speed it steers and where to.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ramp {
    pub kind: Option<Kind>,
    pub filter: AlphaBeta,
    pub to: f64,
    /// Filter steps owed, carried from block to block.
    owed: f64,
}

impl Ramp {
    pub fn start(&mut self, kind: Kind, from: f64, to: f64, factor: f64) {
        let (alpha, beta) = gains(factor);
        self.filter.init(RAMP_DT, from, alpha, beta);
        (self.kind, self.to, self.owed) = (Some(kind), to, 0.0);
    }

    /// One filter step: the new speed.
    pub fn step(&mut self) -> f64 {
        self.filter.observation(self.to * RAMP_DT);
        self.filter.v
    }

    /// Runs the steps `seconds` hold, stopping early once done; the speed reached and whether it is done.
    pub fn run(&mut self, seconds: f64, playing: bool) -> (f64, bool) {
        self.owed += seconds / RAMP_DT;
        // After a stall, catch up a little but don't spin for long.
        let n = (self.owed as u32).min(4096);
        self.owed -= f64::from(n);
        let mut rate = self.filter.v;
        for _ in 0..n {
            rate = self.step();
            if self.done(rate, playing) {
                return (rate, true);
            }
        }
        (rate, self.done(rate, playing))
    }

    /// Whether a ramp of this kind at this speed has arrived (or lost its deck's playing).
    pub fn done(&self, rate: f64, playing: bool) -> bool {
        match self.kind {
            Some(Kind::Brake) => rate < self.to || !playing,
            Some(Kind::Spinback) => rate > self.to,
            Some(Kind::SoftStart) => rate > self.to - 1e-5 || !playing,
            None => true,
        }
    }
}

/// The factor whose brake from full speed takes about `seconds` (found by halving, off the audio thread).
pub fn brake_factor(seconds: f64) -> f64 {
    factor_for(Kind::Brake, 1.0, BRAKE_RAMP_TO, seconds)
}

/// The factor whose backspin from the stock rate takes about `seconds`.
pub fn spinback_factor(seconds: f64) -> f64 {
    factor_for(Kind::Spinback, SPINBACK_RATE, -BRAKE_RAMP_TO, seconds)
}

/// The factor whose soft start from standing reaches normal speed in about `seconds`.
pub fn softstart_factor(seconds: f64) -> f64 {
    factor_for(Kind::SoftStart, 0.0, 1.0, seconds)
}

fn factor_for(kind: Kind, from: f64, to: f64, seconds: f64) -> f64 {
    let steps = (seconds.clamp(0.05, 30.0) / RAMP_DT) as usize;
    let in_time = |factor: f64| {
        let mut r = Ramp::default();
        r.start(kind, from, to, factor);
        (0..steps).any(|_| {
            let v = r.step();
            r.done(v, true)
        })
    };
    let (mut lo, mut hi) = (0.01f64, 1e6f64);
    for _ in 0..40 {
        let mid = (lo * hi).sqrt();
        if in_time(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A brake slows the deck smoothly to a stop, faster with a bigger factor.
    #[test]
    fn a_brake_falls_to_a_stop() {
        let mut r = Ramp::default();
        r.start(Kind::Brake, 1.0, BRAKE_RAMP_TO, 1.0);
        let mut last = 1.0;
        let mut n = 0;
        loop {
            let v = r.step();
            assert!(v <= last + 1e-9, "{v} after {last}");
            last = v;
            n += 1;
            if r.done(v, true) {
                break;
            }
            assert!(n < 100_000);
        }
        assert!(last < BRAKE_RAMP_TO);
    }

    /// The factor found for a duration brakes in about that long.
    #[test]
    fn a_brake_takes_the_time_asked() {
        for secs in [0.5, 1.2, 3.0] {
            let mut r = Ramp::default();
            r.start(Kind::Brake, 1.0, BRAKE_RAMP_TO, brake_factor(secs));
            let (_, done) = r.run(secs * 0.8, true);
            assert!(!done, "{secs}");
            let (v, done) = r.run(secs * 0.25, true);
            assert!(done && v < BRAKE_RAMP_TO, "{secs}: {v}");
        }
    }

    /// A backspin plays backwards, slowing until it stops.
    #[test]
    fn a_backspin_goes_back_then_stops() {
        let mut r = Ramp::default();
        r.start(Kind::Spinback, SPINBACK_RATE, -BRAKE_RAMP_TO, spinback_factor(0.8));
        let (v, done) = r.run(0.2, true);
        assert!(v < -1.0 && !done, "{v}");
        let (v, done) = r.run(1.0, true);
        assert!(done && v > -BRAKE_RAMP_TO, "{v}");
    }
}
