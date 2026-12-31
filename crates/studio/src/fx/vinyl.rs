//! A record: crackle, dust, mains hum, the slow sway of a warped disc and the narrow sound of an old pressing.

use super::kit::{Glide, Late, Pole, Ring, blend};
use super::presets::Preset;
use super::{Block, Effect, MOST, store};
use crate::dsp::{Biquad, Noise, Shape, Svf, coef, db_to_gain, fast_sin, wrapped};
use crate::param::{Desc, desc};

pub const VINYL_PARAMS: [Desc; 8] = [
    desc("Crackle", 0.0, 1.0, 0.35),
    desc("Dust", 0.0, 1.0, 0.25),
    desc("Hum", 0.0, 1.0, 0.0),
    desc("Mains", 0.0, 1.0, 0.0),
    desc("Warp", 0.0, 1.0, 0.2),
    desc("Age", 0.0, 1.0, 0.3),
    desc("Mix", 0.0, 1.0, 1.0),
    desc("Output", -24.0, 12.0, 0.0),
];

/// The mains a [`Vinyl`]'s hum comes from.
pub const MAINS: [&str; 2] = ["50 Hz", "60 Hz"];

pub(super) const VINYL_PRESETS: &[Preset] = &[
    Preset { name: "Dusty sample", knobs: &[(1, 0.5), (4, 0.25), (5, 0.45)] },
    Preset { name: "Clean pressing", knobs: &[(0, 0.15), (1, 0.1), (4, 0.1), (5, 0.1)] },
    Preset { name: "Old 45", knobs: &[(0, 0.6), (1, 0.4), (4, 0.4), (5, 0.65)] },
    Preset { name: "Warped", knobs: &[(0, 0.2), (1, 0.15), (4, 1.0), (5, 0.2)] },
    Preset { name: "Basement", knobs: &[(0, 0.25), (1, 0.3), (2, 0.5), (5, 0.5)] },
    Preset { name: "Gramophone", knobs: &[(0, 0.8), (1, 0.7), (4, 0.5), (5, 1.0)] },
];

/// Turns a second of a record at 33 1/3.
const TURNS: f32 = 33.333 / 60.0;
/// How far a badly warped record sways the time, in ms each way: about 12 cents of pitch.
const SWAY: f32 = 2.0;
/// How long the needle takes to lift once the song has stopped and nothing sounds, and to come back down.
const LIFT_MS: f32 = 400.0;

/// Everything a record adds to the music on it. The noises play while the song does or while anything sounds, and
/// lift off with the needle when it all stops; one scratch comes round once a turn. Age narrows the band and the
/// stereo picture as a worn pressing does.
#[derive(Debug)]
pub struct Vinyl {
    rate: f32,
    p: [f32; 8],
    lines: [Ring; 2],
    dry: Late,
    behind: usize,
    /// Where the record is in its turn.
    turn: f32,
    sway: Glide,
    /// The band an old record keeps.
    cuts: [Svf; 2],
    width: Glide,
    noise: Noise,
    /// What rings when the needle meets a tick, a pop, and dust.
    tick: Biquad,
    pop: Biquad,
    /// Frames each of the two still rings for.
    ringing: [u32; 2],
    dust: [Pole; 2],
    /// The mains hum as a point going round a circle.
    hum: [f32; 2],
    /// How loud the music lately was, and how far down the needle is.
    heard: f32,
    needle: f32,
    wet: Glide,
    out: Glide,
}

impl Vinyl {
    pub fn new(rate: f32) -> Self {
        let behind = (SWAY * 0.001 * rate).ceil() as usize + 3;
        let mut fx = Self {
            rate,
            p: VINYL_PARAMS.map(|d| d.default),
            lines: [0, 1].map(|_| Ring::new(2 * behind + 8)),
            dry: Late::new(behind),
            behind,
            turn: 0.0,
            sway: Glide::default(),
            cuts: [Svf::default(); 2],
            width: Glide::default(),
            noise: Noise::default(),
            tick: Biquad::default(),
            pop: Biquad::default(),
            ringing: [0; 2],
            dust: [Pole::default(); 2],
            hum: [1.0, 0.0],
            heard: 0.0,
            needle: 0.0,
            wet: Glide::default(),
            out: Glide::default(),
        };
        fx.tick.set(Shape::BandPass, 3200.0, 1.2, 0.0, rate);
        fx.pop.set(Shape::LowPass, 260.0, 1.1, 0.0, rate);
        fx.dust[0].set(1500.0, rate);
        fx.dust[1].set(7000.0, rate);
        fx.age();
        fx
    }

    fn age(&mut self) {
        let age = self.p[5];
        self.cuts[0].set(20.0 * 12f32.powf(age), 0.168, self.rate);
        self.cuts[1].set(20_000.0 * 0.18f32.powf(age), 0.168, self.rate);
    }

    /// Adds the record's own noises to a block, as loud as the needle is down.
    fn noises(&mut self, left: &mut [f32], right: &mut [f32], playing: bool, scratch_at: Option<usize>) {
        let [crackle, dust, hum, mains, ..] = self.p;
        let (ticks, pops) =
            ((1.0 + 40.0 * crackle * crackle) / self.rate, (0.15 + 1.5 * crackle * crackle) / self.rate);
        let (dust, hum) = (dust * dust * 0.1, hum * hum * 0.03);
        let (sin, cos) = (std::f32::consts::TAU * if mains < 0.5 { 50.0 } else { 60.0 } / self.rate).sin_cos();
        // Rounding would let the turning pair grow or shrink over the hours.
        let size = self.hum[0].hypot(self.hum[1]);
        self.hum = [self.hum[0] / size, self.hum[1] / size];
        let (moves, falls) = (1000.0 / (LIFT_MS * self.rate), coef(300.0, self.rate));
        // How long a tick and a pop ring on, in frames.
        let rings = [(0.004 * self.rate) as u32, (0.03 * self.rate) as u32];
        for (i, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
            self.heard = (l.abs() + r.abs()).max(self.heard * falls);
            let down = if playing || self.heard > 1e-4 { 1.0 } else { 0.0 };
            self.needle += (down - self.needle).clamp(-moves, moves);
            let mut add = [0.0; 2];
            if crackle > 0.0 {
                let chance = 0.5 + 0.5 * self.noise.white();
                let mut hit = [[0.0; 2]; 2];
                if chance < ticks + pops {
                    let (size, side) = (self.noise.white(), self.noise.white());
                    let kind = usize::from(chance >= ticks);
                    // Many small ones and a few that jump out.
                    let size = crackle * size.powi(if kind == 0 { 5 } else { 3 }) * [1.5, 8.0][kind];
                    hit[kind] = [size * (1.0 - side.max(0.0)), size * (1.0 + side.min(0.0))];
                    self.ringing[kind] = rings[kind];
                }
                if scratch_at == Some(i) {
                    // The same scratch comes round once a turn, in the same place.
                    hit[0] = [hit[0][0] + 0.4 * crackle, hit[0][1] + 0.25 * crackle];
                    self.ringing[0] = rings[0];
                }
                for (kind, filter) in [&mut self.tick, &mut self.pop].into_iter().enumerate() {
                    if self.ringing[kind] > 0 {
                        self.ringing[kind] -= 1;
                        add = [add[0] + filter.run(0, hit[kind][0]), add[1] + filter.run(1, hit[kind][1])];
                        if self.ringing[kind] == 0 {
                            filter.reset();
                        }
                    }
                }
            }
            if dust > 0.0 {
                let grit = self.dust[0].high([self.noise.white(), self.noise.white()]);
                let grit = self.dust[1].low(grit);
                add = [add[0] + grit[0] * dust, add[1] + grit[1] * dust];
            }
            if hum > 0.0 {
                let [c, s] = self.hum;
                self.hum = [c * cos - s * sin, s * cos + c * sin];
                // The mains, its octave and the one above: s, 2sc and 3s - 4s^3 are the three sines.
                let h = s + c * s + 0.3 * s * (3.0 - 4.0 * s * s);
                add = [add[0] + h * hum, add[1] + h * hum];
            }
            *l += add[0] * self.needle;
            *r += add[1] * self.needle;
        }
    }
}

impl Effect for Vinyl {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &VINYL_PARAMS, i, v) && i == 5 {
            self.age();
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let [.., warp, age, wet, out] = self.p;
        let n = b.left.len();
        let mut dry = [[0.0; MOST]; 2];
        self.dry.run(0, b.left, &mut dry[0]);
        self.dry.run(1, b.right, &mut dry[1]);
        // A warped record comes nearer and goes away once a turn, and a little twice.
        let turn = self.turn + TURNS * n as f32 / self.rate;
        // The frame at which the record has turned once more.
        let turned = (turn >= 1.0).then(|| (((1.0 - self.turn) * self.rate / TURNS) as usize).min(n.saturating_sub(1)));
        self.turn = wrapped(turn);
        let sway =
            warp * SWAY * 0.001 * self.rate * (0.8 * fast_sin(self.turn) + 0.2 * fast_sin(2.0 * self.turn + 0.1));
        let far = self.sway.to(self.behind as f32 + sway, n).past(n);
        for (line, x) in self.lines.iter_mut().zip([&mut *b.left, &mut *b.right]) {
            line.put(x);
            line.sweep(far, x);
        }
        if age > 0.0 {
            let [lows, highs] = &mut self.cuts;
            lows.process(b.left, b.right, |o| o.high);
            highs.process(b.left, b.right, |o| o.low);
        }
        let width = self.width.to(1.0 - 0.4 * age, n);
        for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
            let (m, s) = (0.5 * (*l + *r), 0.5 * (*l - *r) * width.at(i));
            (*l, *r) = (m + s, m - s);
        }
        self.noises(b.left, b.right, b.transport.playing, turned);
        let (wet, out) = (self.wet.to(wet, n), self.out.to(db_to_gain(out), n));
        blend(b.left, &dry[0], wet);
        blend(b.right, &dry[1], wet);
        for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
            (*l, *r) = (*l * out.at(i), *r * out.at(i));
        }
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(Ring::clear);
        self.dry.clear();
        self.cuts.iter_mut().for_each(Svf::reset);
        for f in [&mut self.tick, &mut self.pop] {
            f.reset();
        }
        self.dust.iter_mut().for_each(Pole::clear);
        self.ringing = [0; 2];
        (self.heard, self.needle) = (0.0, 0.0);
    }

    fn latency(&self) -> usize {
        self.behind
    }

    fn tail(&self) -> usize {
        // With any of its noises up it sounds for as long as the song plays.
        if self.p[..3].iter().any(|v| *v > 0.0) { usize::MAX } else { self.behind + (self.rate * 0.1) as usize }
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::testkit::*;
    use crate::fx::{Block, Effect, EffectKind, MOST, Transport};

    /// No noises, no warp, no age.
    const NEW: [(usize, f32); 4] = [(0, 0.0), (1, 0.0), (4, 0.0), (5, 0.0)];

    fn with(knobs: &[(usize, f32)]) -> Box<dyn Effect> {
        made(EffectKind::Vinyl, &[&NEW[..], knobs].concat())
    }

    fn power(x: &[f32]) -> f32 {
        x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_new_record_only_plays_late() {
        let mut fx = with(&[]);
        let x = sine(1000.0, 0.5, 9600);
        let out = through(fx.as_mut(), &x).0;
        let late = fx.latency();
        assert!(out[late..].iter().zip(&x).all(|(a, b)| (a - b).abs() < 1e-5) && fx.tail() < 48_000);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn crackle_dust_and_hum_are_each_heard_over_silence() {
        let quiet = vec![0.0; 96_000];
        let crackle = |amount: f32| through(with(&[(0, amount)]).as_mut(), &quiet);
        let ((some, _), (much, other)) = (crackle(0.3), crackle(1.0));
        assert!(peak(&some) > 0.01 && peak(&much) < 1.0 && power(&much) > 4.0 * power(&some), "{}", peak(&much));
        assert!(much != other, "ticks fall on either side");
        let dust = through(with(&[(1, 1.0)]).as_mut(), &quiet).0;
        assert!((0.005..0.05).contains(&power(&dust[9600..]).sqrt()), "{}", power(&dust[9600..]).sqrt());
        for (mains, hz, not) in [(0.0, 50.0, 60.0), (1.0, 60.0, 50.0)] {
            let mut fx = with(&[(2, 1.0), (3, mains)]);
            let hum = through(fx.as_mut(), &quiet).0;
            let (there, away) = (level_at(&hum[48_000..], hz), level_at(&hum[48_000..], not));
            assert!((there - 0.03).abs() < 0.002 && away < 1e-4 && fx.tail() == usize::MAX, "{there} {away}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn one_scratch_comes_round_every_turn() {
        // A turn at 33 1/3 is 1.8 s. With hardly any crackle the scratch is the loudest tick there is.
        let out = through(with(&[(0, 0.1)]).as_mut(), &vec![0.0; 310_000]).0;
        let turn = (RATE * 1.8) as usize;
        let top = |from: usize| (from..from + turn).max_by(|a, b| out[*a].abs().total_cmp(&out[*b].abs())).unwrap();
        let (first, second) = (top(turn / 2), top(turn / 2 + turn));
        assert!(second.abs_diff(first + turn) <= 3 && out[first].abs() > 0.005, "{first} {second} {}", out[first]);
        // The same tick each time, and again a turn on, where a chance one happens to be louder nearby.
        let third = peak(&out[second + turn - 3..second + turn + 3]);
        assert!((out[first] - out[second]).abs() < 0.2 * out[first].abs() && third > 0.8 * out[first].abs());
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_needle_lifts_when_the_song_stops_and_nothing_sounds() {
        let mut fx = with(&[(0, 1.0), (1, 1.0), (2, 1.0)]);
        let (mut l, mut r) = (sine(440.0, 0.3, 240_000), sine(440.0, 0.3, 240_000));
        l[24_000..].fill(0.0);
        r[24_000..].fill(0.0);
        for (l, r) in l.chunks_mut(MOST).zip(r.chunks_mut(MOST)) {
            fx.process(Block { left: l, right: r, key: None, transport: Transport::default() });
        }
        // The noises play on over the note's end, and are gone a few seconds on.
        assert!(peak(&l[24_000..48_000]) > 0.01 && peak(&l[200_000..]) < 1e-5, "{}", peak(&l[200_000..]));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_warped_record_sways_in_pitch_once_a_turn() {
        let out = through(with(&[(4, 1.0)]).as_mut(), &sine(1000.0, 0.5, 192_000)).0;
        // The length of each turn of the sine, from where it crosses zero upwards.
        let ups: Vec<f32> = (1..out.len())
            .filter(|i| out[i - 1] < 0.0 && out[*i] >= 0.0)
            .map(|i| i as f32 - out[i] / (out[i] - out[i - 1]))
            .collect();
        let turns: Vec<f32> = ups.windows(2).map(|w| w[1] - w[0]).skip(100).collect();
        let (short, long) = turns.iter().fold((f32::MAX, 0.0f32), |(a, b), t| (a.min(*t), b.max(*t)));
        // 2 ms each way at 0.56 turns a second is 0.7% of the speed.
        assert!(
            (0.004..0.009).contains(&(long / 48.0 - 1.0)) && (0.004..0.009).contains(&(1.0 - short / 48.0)),
            "{short} {long}"
        );
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn age_keeps_the_middle_and_draws_the_sides_in() {
        let left_only = |hz: f32| {
            let mut fx = with(&[(5, 1.0)]);
            let (mut l, mut r) = (sine(hz, 0.5, 24_000), vec![0.0; 24_000]);
            run(fx.as_mut(), &mut l, &mut r, None);
            (level_at(&l[12_000..], hz), level_at(&r[12_000..], hz))
        };
        let ((low, _), (mid, across), (high, _)) = (left_only(40.0), left_only(1000.0), left_only(12_000.0));
        assert!(
            low < 0.02 && high < 0.03 && (mid + across - 0.5).abs() < 0.05 && (across - 0.1).abs() < 0.03,
            "{low} {mid} {across} {high}"
        );
    }
}
