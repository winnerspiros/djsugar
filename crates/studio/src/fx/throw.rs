//! The DJ's echo throw: a word or a hit sent into an echo that rings on while the music goes on, or goes out.

use super::chain::{play, start};
use super::kit::Glide;
use super::presets::Preset;
use super::{Block, DELAY_PARAMS, Delay, Effect, MOST, Transport, store};
use crate::param::{Desc, desc};

pub const THROW_PARAMS: [Desc; 5] = [
    desc("Throw", 0.0, 1.0, 0.0),
    desc("Echo beats", 0.125, 2.0, 0.75),
    desc("Feedback", 0.0, 0.95, 0.6),
    desc("Tone", 200.0, 20_000.0, 3500.0),
    desc("Cut", 0.0, 1.0, 0.0),
];

pub(super) const THROW_PRESETS: &[Preset] = &[
    Preset { name: "Dotted throw", knobs: &[] },
    Preset { name: "Echo out", knobs: &[(1, 0.5), (2, 0.75), (4, 1.0)] },
    Preset { name: "Dub", knobs: &[(1, 0.75), (2, 0.85), (3, 1200.0)] },
    Preset { name: "Quick slap", knobs: &[(1, 0.25), (2, 0.3), (3, 8000.0)] },
    Preset { name: "A bar away", knobs: &[(1, 2.0), (2, 0.5)] },
];

/// Only what is played while Throw is up goes into the echo, and the echo rings on after the knob is back down:
/// throw a word, a snare or the last beat of a part and let it trail over what comes next. With Cut the music itself
/// goes down as Throw goes up, and leaves in its own echo. The echo is Delay itself, from side to side, in time.
#[derive(Debug)]
pub struct Throw {
    p: [f32; 5],
    echo: Delay,
    /// Frames the echo still rings for after the last of the sound went in.
    rings: usize,
    send: Glide,
    keep: Glide,
}

impl Throw {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            p: THROW_PARAMS.map(|d| d.default),
            echo: Delay::new(rate),
            rings: 0,
            send: Glide::default(),
            keep: Glide::default(),
        };
        start([&mut fx.echo], [&DELAY_PARAMS]);
        // Nothing but the echoes comes out of it, from side to side, thin below.
        for (knob, value) in [(3, 1.0), (5, 1.0), (6, 200.0)] {
            fx.echo.set(knob, value);
        }
        for i in 0..THROW_PARAMS.len() {
            fx.set(i, fx.p[i]);
        }
        fx
    }
}

impl Effect for Throw {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &THROW_PARAMS, i, v) && (1..4).contains(&i) {
            // The echo's time in beats, how long it goes round, and its tone.
            self.echo.set([1, 2, 4][i - 1], self.p[i]);
        }
    }

    fn prepare(&mut self) {
        self.echo.prepare();
    }

    fn process(&mut self, b: Block<'_>) {
        let (throw, cut) = (self.p[0], self.p[4] >= 0.5);
        let n = b.left.len();
        let send = self.send.to(throw, n);
        let keep = self.keep.to(if cut { 1.0 - throw } else { 1.0 }, n);
        if !send.is_silent() {
            self.rings = self.echo.tail();
        }
        let (mut l, mut r) = ([0.0; MOST], [0.0; MOST]);
        if self.rings > 0 {
            for i in 0..n {
                (l[i], r[i]) = (b.left[i] * send.at(i), b.right[i] * send.at(i));
            }
            let transport: Transport = b.transport;
            play(&mut Block { left: &mut l[..n], right: &mut r[..n], key: None, transport }, &mut self.echo);
            self.rings = self.rings.saturating_sub(n);
            if self.rings == 0 {
                self.echo.reset();
            }
        }
        for i in 0..n {
            b.left[i] = b.left[i] * keep.at(i) + l[i];
            b.right[i] = b.right[i] * keep.at(i) + r[i];
        }
    }

    fn reset(&mut self) {
        self.echo.reset();
        self.rings = 0;
    }

    fn tail(&self) -> usize {
        if self.p[0] > 0.0 { self.echo.tail() } else { self.rings }
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::testkit::*;
    use crate::fx::{EffectKind, MOST};

    /// One beat at the tests' tempo; the echo is three quarters of it.
    const BEAT: usize = 24_000;
    const ECHO: usize = 18_000;

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn with_the_knob_down_it_is_not_there() {
        let x = sine(220.0, 0.5, BEAT);
        let mut fx = made(EffectKind::Throw, &[]);
        assert!(through(fx.as_mut(), &x).0 == x && fx.tail() == 0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn only_what_is_thrown_echoes_and_it_rings_on_in_time() {
        // A click in the first beat and one in the third; the knob is up for the first beat only.
        let mut x = vec![0.0; 8 * BEAT];
        (x[100], x[2 * BEAT + 100]) = (1.0, 1.0);
        let mut fx = made(EffectKind::Throw, &[(0, 1.0), (3, 20_000.0)]);
        let (mut l, mut r) = (x.clone(), x.clone());
        for (k, (l, r)) in l.chunks_mut(MOST).zip(r.chunks_mut(MOST)).enumerate() {
            if k * MOST == BEAT {
                fx.set(0, 0.0);
            }
            let beat = (k * MOST) as f64 / BEAT as f64;
            let transport = crate::fx::Transport { bpm: 120.0, beat, playing: true };
            fx.process(crate::fx::Block { left: l, right: r, key: None, transport });
        }
        let loud = |x: &[f32], at: usize| peak(&x[at - 8..at + 8]);
        // The clicks themselves, the first one's echoes three quarters of a beat apart, each quieter.
        let both = |at: usize| loud(&l, at).max(loud(&r, at));
        assert!(l[100] == 1.0 && l[2 * BEAT + 100] == 1.0);
        let (first, second, third) = (both(100 + ECHO), both(100 + 2 * ECHO), both(100 + 3 * ECHO));
        assert!(
            first > 0.5 && second > 0.3 * first && second < first && third > 0.3 * second && third < second,
            "{first} {second} {third}"
        );
        // The second click was not thrown: where its echo would be there is only the first one's tail.
        assert!(both(2 * BEAT + 100 + ECHO) < 0.02, "{}", both(2 * BEAT + 100 + ECHO));
        assert!(fx.tail() > 0 && l != r);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn with_cut_the_music_leaves_in_its_echo() {
        let x = sine(220.0, 0.5, 2 * BEAT);
        let out = through(made(EffectKind::Throw, &[(0, 1.0), (4, 1.0)]).as_mut(), &x).0;
        // Nothing until the first echo comes back, then the echo alone.
        assert!(peak(&out[..ECHO - 100]) == 0.0 && peak(&out[ECHO + 2000..2 * ECHO]) > 0.2);
        let half = through(made(EffectKind::Throw, &[(0, 0.5), (4, 1.0)]).as_mut(), &x).0;
        assert!((peak(&half[..ECHO - 100]) - 0.25).abs() < 0.01);
    }
}
