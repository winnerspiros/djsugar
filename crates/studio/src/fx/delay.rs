//! Echoes.

use super::{Block, Effect, Transport, store};
use crate::dsp::{Biquad, DelayLine, Shape};
use crate::param::{Desc, desc};

pub const DELAY_PARAMS: [Desc; 6] = [
    desc("Time", 1.0, 2000.0, 375.0),
    desc("Beats", 0.0, 4.0, 0.75),
    desc("Feedback", 0.0, 0.95, 0.35),
    desc("Ping-pong", 0.0, 1.0, 0.0),
    desc("Tone", 200.0, 20_000.0, 6000.0),
    desc("Mix", 0.0, 1.0, 0.3),
];

/// An echo; with Beats above 0 its time follows the tempo, else Time (ms) sets it.
#[derive(Debug)]
pub struct Delay {
    rate: f32,
    p: [f32; 6],
    line: DelayLine,
    tone: Biquad,
}

impl Delay {
    pub fn new(rate: f32) -> Self {
        let mut d = Self {
            rate,
            p: DELAY_PARAMS.map(|d| d.default),
            line: DelayLine::new(rate as usize * 4),
            tone: Biquad::default(),
        };
        d.set(4, d.p[4]);
        d
    }

    fn frames(&self, t: &Transport) -> f32 {
        let f = if self.p[1] > 0.0 && t.bpm > 0.0 {
            (f64::from(self.p[1]) * 60.0 / t.bpm) as f32 * self.rate
        } else {
            self.p[0] * 0.001 * self.rate
        };
        f.clamp(1.0, self.rate * 4.0 - 4.0)
    }
}

impl Effect for Delay {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &DELAY_PARAMS, i, v) && i == 4 {
            self.tone.set(Shape::LowPass, self.p[4], 0.707, 0.0, self.rate);
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let d = self.frames(&b.transport) - 1.0;
        let [_, _, fb, ping, _, mix] = self.p;
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let (el, er) = (self.line.read(0, d), self.line.read(1, d));
            let (fl, fr) = (self.tone.run(0, el) * fb, self.tone.run(1, er) * fb);
            // Ping-pong crosses the feedback and feeds the input to one side.
            let (il, ir) = (*l * (1.0 - ping) + (*l + *r) * 0.5 * ping, *r * (1.0 - ping));
            let (nl, nr) = (il + fl * (1.0 - ping) + fr * ping, ir + fr * (1.0 - ping) + fl * ping);
            self.line.write(nl, nr);
            *l = *l * (1.0 - mix) + el * mix;
            *r = *r * (1.0 - mix) + er * mix;
        }
    }

    fn reset(&mut self) {
        self.line.clear();
        self.tone.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::testkit::*;

    #[test]
    fn the_delay_echoes_an_impulse_on_time() {
        let mut d = Delay::new(RATE);
        d.set(1, 0.0);
        d.set(0, 100.0);
        d.set(5, 1.0);
        d.set(2, 0.0);
        let (mut l, mut r) = (impulse(9600), impulse(9600));
        run(&mut d, &mut l, &mut r, None);
        let at = l.iter().position(|v| v.abs() > 0.1).unwrap();
        assert_eq!(at, 4800);
    }

    #[test]
    fn a_synced_delay_follows_the_tempo() {
        let mut d = Delay::new(RATE);
        d.set(1, 0.5);
        d.set(5, 1.0);
        d.set(2, 0.0);
        let (mut l, mut r) = (impulse(24_000), impulse(24_000));
        run(&mut d, &mut l, &mut r, None);
        // Half a beat at 120 BPM is 250 ms.
        assert_eq!(l.iter().position(|v| v.abs() > 0.1), Some(12_000));
    }
}
