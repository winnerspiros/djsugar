//! A build on one knob: the lows drain away, the room and the echoes swell, and a wind of noise climbs.

use super::kit::Glide;
use super::presets::Preset;
use super::rig::pedal;
use super::{Block, DELAY_PARAMS, Delay, Effect, REVERB_PARAMS, Reverb, SWEEP_PARAMS, Sweep, store};
use crate::dsp::{Noise, Svf};
use crate::param::{Desc, desc};

pub const RISE_PARAMS: [Desc; 4] = [
    desc("Rise", 0.0, 1.0, 0.0),
    desc("Space", 0.0, 1.0, 0.6),
    desc("Noise", 0.0, 1.0, 0.3),
    desc("Echo beats", 0.0, 2.0, 0.5),
];

pub(super) const RISE_PRESETS: &[Preset] = &[
    Preset { name: "Half way up", knobs: &[(0, 0.5)] },
    Preset { name: "Washed out", knobs: &[(0, 0.6), (1, 1.0), (2, 0.0)] },
    Preset { name: "Wind", knobs: &[(0, 0.6), (1, 0.3), (2, 1.0)] },
    Preset { name: "Dry lift", knobs: &[(0, 0.6), (1, 0.0), (2, 0.15), (3, 0.0)] },
];

/// How far the high pass has opened at the top of the rise, as a place on [`Sweep`]'s knob: about 1.8 kHz.
const LIFT: f32 = 0.75;
/// The wind's pitch at the bottom and the top of the rise, in Hz, and how loud it is at the top.
const WIND: (f32, f32) = (400.0, 9000.0);
const GUST: f32 = 0.12;

/// The parts of a build-up moved together by one knob, to be turned by hand or drawn as automation over the bars
/// before a drop: a high pass that takes the weight out, an echo and a room that grow until the sound is all tail,
/// and noise that climbs with it. At nothing it is not there at all; snap it back to nothing on the drop.
#[derive(Debug)]
pub struct Rise {
    rate: f32,
    p: [f32; 4],
    sweep: Sweep,
    echo: Delay,
    room: Reverb,
    /// The echo and the room at nothing, played out and cleared.
    rests: [bool; 2],
    noise: Noise,
    wind: Svf,
    gust: Glide,
}

impl Rise {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            rate,
            p: RISE_PARAMS.map(|d| d.default),
            sweep: Sweep::new(rate),
            echo: Delay::new(rate),
            room: Reverb::new(rate),
            rests: [true; 2],
            noise: Noise::default(),
            wind: Svf::default(),
            gust: Glide::default(),
        };
        // Each part starts as it does on its own, with every knob at its start.
        let starts: [(&mut dyn Effect, &[Desc]); 3] =
            [(&mut fx.sweep, &SWEEP_PARAMS), (&mut fx.echo, &DELAY_PARAMS), (&mut fx.room, &REVERB_PARAMS)];
        for (part, descs) in starts {
            for (i, d) in descs.iter().enumerate() {
                part.set(i, d.default);
            }
        }
        // A big dark room, an echo from side to side with its lows cut, and a clean edge on the high pass.
        for (knob, value) in [(0, 0.85), (1, 0.5), (5, 250.0)] {
            fx.room.set(knob, value);
        }
        for (knob, value) in [(3, 1.0), (6, 300.0)] {
            fx.echo.set(knob, value);
        }
        fx.sweep.set(1, 0.3);
        for i in 0..RISE_PARAMS.len() {
            fx.set(i, fx.p[i]);
        }
        fx
    }
}

impl Effect for Rise {
    fn set(&mut self, i: usize, v: f32) {
        if !store(&mut self.p, &RISE_PARAMS, i, v) {
            return;
        }
        let [rise, space, _, beats] = self.p;
        self.sweep.set(0, LIFT * rise);
        // The echo's time, how long it goes round and how much of it is heard; then how much of the room.
        self.echo.set(1, beats);
        self.echo.set(2, 0.3 + 0.5 * rise);
        self.echo.set(5, if beats > 0.0 { 0.5 * space * rise } else { 0.0 });
        self.room.set(3, 0.7 * space * rise);
    }

    fn prepare(&mut self) {
        self.echo.prepare();
        self.room.prepare();
    }

    fn process(&mut self, b: Block<'_>) {
        let [rise, space, noise, beats] = self.p;
        let n = b.left.len();
        let gust = self.gust.to(GUST * noise * rise * rise, n);
        if !gust.is_silent() {
            // Wind: noise through a band that climbs with the rise, a little different on each side.
            self.wind.set(WIND.0 * (WIND.1 / WIND.0).powf(rise), 0.6, self.rate);
            for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
                let both = self.wind.run(0, self.noise.white()).band;
                let apart = self.wind.run(1, self.noise.white()).band;
                (*l, *r) = (*l + (both + 0.5 * apart) * gust.at(i), *r + (both - 0.5 * apart) * gust.at(i));
            }
        }
        let transport = b.transport;
        let mut run = |fx: &mut dyn Effect| {
            fx.process(Block { left: &mut *b.left, right: &mut *b.right, key: None, transport });
        };
        run(&mut self.sweep);
        pedal(&mut run, &mut self.rests[0], &mut self.echo, if beats > 0.0 { space * rise } else { 0.0 });
        pedal(&mut run, &mut self.rests[1], &mut self.room, space * rise);
    }

    fn reset(&mut self) {
        self.sweep.reset();
        self.echo.reset();
        self.room.reset();
        self.wind.reset();
        self.rests = [true; 2];
    }

    fn tail(&self) -> usize {
        if self.p[0] == 0.0 {
            return 0;
        }
        if self.p[2] > 0.0 { usize::MAX } else { self.echo.tail().saturating_add(self.room.tail()) }
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    fn power(x: &[f32]) -> f32 {
        x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn at_nothing_it_is_not_there() {
        let x = sine(220.0, 0.5, 9600);
        let mut fx = made(EffectKind::Rise, &[]);
        assert!(through(fx.as_mut(), &x).0 == x && fx.tail() == 0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn as_it_rises_the_lows_go_and_the_tail_and_the_wind_grow() {
        // A bass note and a high one for a second, then silence.
        let mut x = vec![0.0; 144_000];
        for (hz, amp) in [(80.0, 0.3), (3000.0, 0.1)] {
            x[..48_000].iter_mut().zip(sine(hz, amp, 48_000)).for_each(|(x, s)| *x += s);
        }
        let play = |rise: f32, noise: f32| through(made(EffectKind::Rise, &[(0, rise), (2, noise)]).as_mut(), &x).0;
        let (half, full) = (play(0.5, 0.0), play(1.0, 0.0));
        let bass = |out: &[f32]| level_at(&out[24_000..48_000], 80.0);
        assert!(bass(&half) < 0.15 && bass(&full) < 0.01 * 0.3, "{} {}", bass(&half), bass(&full));
        // Half a second after the notes end the full rise still rings, louder than the half.
        let tail = |out: &[f32]| power(&out[72_000..96_000]);
        assert!(tail(&full) > 4.0 * tail(&half) && tail(&half) > 1e-7, "{} {}", tail(&half), tail(&full));
        // The wind blows over silence, the more the higher the rise.
        let wind = |rise: f32| power(&play(rise, 1.0)[130_000..]) - power(&play(rise, 0.0)[130_000..]);
        assert!(wind(1.0) > 8.0 * wind(0.5) && wind(0.5) > 1e-7, "{} {}", wind(0.5), wind(1.0));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn snapped_back_on_the_drop_nothing_of_the_build_is_left() {
        let mut fx = made(EffectKind::Rise, &[(0, 1.0)]);
        let _ = through(fx.as_mut(), &sine(440.0, 0.5, 48_000));
        fx.set(0, 0.0);
        let x = sine(220.0, 0.5, 9600);
        let out = through(fx.as_mut(), &x).0;
        // A few blocks for the knob to land, then the sound as it is.
        assert!(out[1024..] == x[1024..], "{}", peak(&out[1024..]));
    }
}
