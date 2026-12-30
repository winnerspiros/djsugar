//! Brake, backspin and soft start as a platter under a steady torque, as a direct-drive motor's brake or start and
//! a slip-mat's drag on a thrown record: the speed moves at a constant rate. Run from each deck's `brake`, `spinback`
//! and `softstart` controls; the factor is the torque, 1 taking the turntable's own time (see [`set_turntable`]).

/// The speed a brake ends at (and a backspin, backwards).
pub const BRAKE_RAMP_TO: f64 = 0.01;
/// The rate a backspin starts at unless told otherwise, as the stock `engine.spinback`.
pub const SPINBACK_RATE: f64 = -10.0;
/// Seconds a ramp of factor 1 takes from its stock start (full speed, the stock backspin, a standstill), as
/// controller mappings expect.
pub const STOCK_SECONDS: f64 = 2.4;
/// A Technics SL-1200MK7's start: 0.7 s from standstill to 33 1/3 (its published build-up figure).
pub const START_SECONDS: f64 = 0.7;
/// Its electronic brake at the strong end of its four levels stops quicker than it starts.
pub const STOP_SECONDS: f64 = 0.5;

static START_BITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(START_SECONDS.to_bits());
static STOP_BITS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(STOP_SECONDS.to_bits());

/// The seconds a factor-1 start from standstill and stop from full speed take on every deck.
pub fn set_turntable(start: f64, stop: f64) {
    use std::sync::atomic::Ordering::Relaxed;
    START_BITS.store(start.clamp(0.05, 30.0).to_bits(), Relaxed);
    STOP_BITS.store(stop.clamp(0.05, 30.0).to_bits(), Relaxed);
}

/// The seconds a factor-1 ramp of `kind` takes over its stock span: a backspin slows under the mat's drag at the
/// stock rate, so a harder throw spins for longer.
pub fn seconds(kind: Kind) -> f64 {
    use std::sync::atomic::Ordering::Relaxed;
    match kind {
        Kind::Brake => f64::from_bits(STOP_BITS.load(Relaxed)),
        Kind::SoftStart => f64::from_bits(START_BITS.load(Relaxed)),
        Kind::Spinback => STOCK_SECONDS,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Brake,
    Spinback,
    SoftStart,
}

impl Kind {
    /// How far the stock ramp of this kind moves the speed.
    fn stock_span(self) -> f64 {
        match self {
            Kind::Brake => 1.0 - BRAKE_RAMP_TO,
            Kind::Spinback => -BRAKE_RAMP_TO - SPINBACK_RATE,
            Kind::SoftStart => 1.0,
        }
    }
}

/// One ramp under way: the speed now, where to, and how fast it gets there in speed a second.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ramp {
    pub kind: Option<Kind>,
    pub speed: f64,
    pub to: f64,
    accel: f64,
}

impl Ramp {
    pub fn start(&mut self, kind: Kind, from: f64, to: f64, factor: f64) {
        let accel = kind.stock_span() / seconds(kind) * factor.max(0.0);
        *self = Self { kind: Some(kind), speed: from, to, accel };
    }

    /// Runs `seconds` of the ramp: the speed reached and whether it is done.
    pub fn run(&mut self, seconds: f64, playing: bool) -> (f64, bool) {
        let (gap, reach) = (self.to - self.speed, self.accel * seconds);
        self.speed = if gap.abs() <= reach { self.to } else { self.speed + reach.copysign(gap) };
        (self.speed, self.done(self.speed, playing))
    }

    /// Whether a ramp of this kind at this speed has arrived (or lost its deck's playing).
    pub fn done(&self, rate: f64, playing: bool) -> bool {
        match self.kind {
            Some(Kind::Brake) => rate <= self.to || !playing,
            Some(Kind::Spinback) => rate >= self.to,
            Some(Kind::SoftStart) => rate >= self.to || !playing,
            None => true,
        }
    }
}

/// The factor whose brake from full speed takes `seconds`.
pub fn brake_factor(secs: f64) -> f64 {
    seconds(Kind::Brake) / secs.clamp(0.05, 30.0)
}

/// The factor whose backspin from the stock rate takes `secs`.
pub fn spinback_factor(secs: f64) -> f64 {
    seconds(Kind::Spinback) / secs.clamp(0.05, 30.0)
}

/// The factor whose soft start from standing reaches normal speed in `secs`.
pub fn softstart_factor(secs: f64) -> f64 {
    seconds(Kind::SoftStart) / secs.clamp(0.05, 30.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `r` in milliseconds until done, the speeds it went through.
    fn speeds(r: &mut Ramp) -> Vec<f64> {
        let mut out = Vec::new();
        while out.len() < 100_000 {
            let (v, done) = r.run(0.001, true);
            out.push(v);
            if done {
                break;
            }
        }
        out
    }

    #[test]
    fn a_brake_slows_at_a_steady_rate_to_a_stop() {
        let mut r = Ramp::default();
        r.start(Kind::Brake, 1.0, BRAKE_RAMP_TO, 1.0);
        let v = speeds(&mut r);
        assert!((v.len() as f64 / 1000.0 - STOP_SECONDS).abs() < 0.01, "{}", v.len());
        // Halfway in time is halfway in speed, as under a constant torque.
        assert!((v[v.len() / 2] - 0.505).abs() < 0.01, "{}", v[v.len() / 2]);
        assert!(v.windows(2).all(|w| w[1] <= w[0]));
    }

    #[test]
    fn the_factor_found_for_a_duration_ramps_in_that_long() {
        for secs in [0.5, 1.2, 3.0] {
            for (kind, from, to, factor) in [
                (Kind::Brake, 1.0, BRAKE_RAMP_TO, brake_factor(secs)),
                (Kind::Spinback, SPINBACK_RATE, -BRAKE_RAMP_TO, spinback_factor(secs)),
                (Kind::SoftStart, 0.0, 1.0, softstart_factor(secs)),
            ] {
                let mut r = Ramp::default();
                r.start(kind, from, to, factor);
                let (_, done) = r.run(secs * 0.98, true);
                assert!(!done, "{kind:?} {secs}");
                let (_, done) = r.run(secs * 0.03, true);
                assert!(done, "{kind:?} {secs}");
            }
        }
    }

    #[test]
    fn a_backspin_goes_back_then_stops() {
        let mut r = Ramp::default();
        r.start(Kind::Spinback, SPINBACK_RATE, -BRAKE_RAMP_TO, spinback_factor(0.8));
        let (v, done) = r.run(0.2, true);
        assert!(v < -1.0 && !done, "{v}");
        let (v, done) = r.run(1.0, true);
        assert!(done && v >= -BRAKE_RAMP_TO, "{v}");
    }

    #[test]
    fn a_turntable_starts_in_0_7_s_stops_quicker_and_a_harder_throw_spins_longer() {
        let took = |kind, from: f64, to| {
            let mut r = Ramp::default();
            r.start(kind, from, to, 1.0);
            (1..10_000).find(|_| r.run(0.001, true).1).unwrap() as f64 / 1000.0
        };
        let (start, stop) = (took(Kind::SoftStart, 0.0, 1.0), took(Kind::Brake, 1.0, BRAKE_RAMP_TO));
        let (soft, hard) = (took(Kind::Spinback, -10.0, -BRAKE_RAMP_TO), took(Kind::Spinback, -20.0, -BRAKE_RAMP_TO));
        assert!((start - 0.7).abs() < 0.01 && stop < start, "{start} {stop}");
        assert!((hard / soft - 2.0).abs() < 0.01, "{soft} {hard}");
    }
}
