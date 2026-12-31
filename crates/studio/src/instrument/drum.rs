//! One drum, designed: a body that drops to its pitch, an overtone that can push it off its sine, noise and six
//! metal squares through a filter, hands that clap one after the other, and a click. Kicks, snares, claps, hats,
//! cymbals, toms and bleeps all come from the same knobs, one drum a channel, in tune with the keys.

use super::knobs::{Group, Knob, Shown, choice, descs, groups, knob, seconds};
use super::{Instrument, pick_voice};
use crate::dsp::{Bite, Noise, Svf, db_to_gain, fast_exp2, fast_sin, fast_tanh, key_to_hz, poly_blep, wrapped};
use crate::param::Desc;

pub const PITCH: usize = 0;
pub const TRACK: usize = 1;
pub const DROP: usize = 2;
pub const DROP_TIME: usize = 3;
pub const SHAPE: usize = 4;
pub const DECAY: usize = 5;
pub const BODY: usize = 6;
pub const OVERTONE: usize = 7;
pub const RATIO: usize = 8;
pub const PUSH: usize = 9;
pub const NOISE: usize = 10;
pub const NOISE_DECAY: usize = 11;
pub const FILTER: usize = 12;
pub const COLOUR: usize = 13;
pub const SHARP: usize = 14;
pub const METAL: usize = 15;
pub const METAL_PITCH: usize = 16;
pub const CLAPS: usize = 17;
pub const CLICK: usize = 18;
pub const DRIVE: usize = 19;
pub const KEY_UP: usize = 20;
pub const AGAIN: usize = 21;
pub const VELOCITY: usize = 22;
pub const VOLUME: usize = 23;

pub const KNOBS: [Knob; 24] = [
    knob("Pitch", 12.0, 108.0, 31.0, Shown::Pitch),
    knob("Follows the key", 0.0, 1.0, 1.0, Shown::Percent),
    knob("Drop", 0.0, 96.0, 36.0, Shown::Semitones),
    knob("Drop time", 0.0, 1.0, 0.25, Shown::Time),
    knob("Shape", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Decay", 0.0, 1.0, 0.45, Shown::Time),
    knob("Body", 0.0, 1.0, 1.0, Shown::Percent),
    knob("Overtone", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Overtone pitch", 1.0, 8.0, 1.5, Shown::Times),
    knob("Overtone push", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Noise", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Noise decay", 0.0, 1.0, 0.3, Shown::Time),
    choice("Filter", &["Low", "Band", "High"], 2),
    knob("Colour", 36.0, 136.0, 100.0, Shown::Pitch),
    knob("Sharpness", 0.0, 1.0, 0.2, Shown::Percent),
    knob("Metal", 0.0, 1.0, 0.0, Shown::Percent),
    knob("Metal pitch", -24.0, 24.0, 0.0, Shown::Semitones),
    knob("Claps", 1.0, 4.0, 1.0, Shown::Whole),
    knob("Click", 0.0, 1.0, 0.2, Shown::Percent),
    knob("Drive", 0.0, 1.0, 0.0, Shown::Percent),
    choice("Key up", &["Rings on", "Damps"], 0),
    choice("Hit again", &["Cuts itself", "Rings over itself"], 0),
    knob("Velocity", 0.0, 1.0, 0.7, Shown::Percent),
    knob("Volume", -60.0, 6.0, -6.0, Shown::Decibels),
];
pub const PARAMS: [Desc; KNOBS.len()] = descs(&KNOBS);
pub const GROUPS: [Group; 3] = groups([("Body", 10), ("Noise", 8), ("Hit", 6)]);

/// The key a drum is designed on: a step plays it, other keys play it higher and lower.
pub const HOME: u8 = 60;
/// Hits that can ring over each other.
const HITS: usize = 4;
/// The six squares of an old machine's cymbal, over the lowest, and that one's pitch.
const SQUARES: [f32; 6] = [1.0, 1.4826, 1.8003, 2.546, 2.6303, 3.8967];
const SQUARE_HZ: f32 = 205.3;
/// Seconds from one clap of the hands to the next.
const BETWEEN: f32 = 0.011;
/// Frames worked out at a time.
const STEP: usize = 32;

#[derive(Clone, Copy, Debug, Default)]
struct Hit {
    on: bool,
    held: bool,
    started: u64,
    key: u8,
    gain: f32,
    pan: f32,
    bend: f32,
    /// How bright this hit is made, and how much longer it rings, 0 to 1.
    slide: f32,
    pressure: f32,
    /// Where the body and the overtone are in their turn.
    turn: [f32; 2],
    /// How much of the drop is left, and of the body, the noise and the click.
    drop: f32,
    body: f32,
    hiss: f32,
    click: f32,
    /// Claps still to come, and frames until the next.
    claps: u8,
    wait: u32,
    /// Falls once the drum is cut or damped.
    fade: f32,
    cut: bool,
    squares: [f32; 6],
    filter: Svf,
}

#[derive(Debug)]
pub struct Drum {
    rate: f32,
    p: [f32; KNOBS.len()],
    hits: [Hit; HITS],
    count: u64,
    noise: Noise,
}

/// What is left each frame of something gone, to a thousandth, in `seconds`.
fn left_of(seconds: f32, rate: f32) -> f32 {
    0.001f32.powf(1.0 / (seconds.max(1e-4) * rate))
}

impl Drum {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: PARAMS.map(|d| d.default), hits: [Hit::default(); HITS], count: 0, noise: Noise::default() }
    }
}

impl Instrument for Drum {
    fn note_on(&mut self, key: u8, velocity: f32) {
        self.count += 1;
        if self.p[AGAIN] < 0.5 {
            self.hits.iter_mut().for_each(|h| h.cut = true);
        }
        let i = pick_voice(self.hits.iter().map(|h| (!h.on, h.started)));
        let p = &self.p;
        let tone = p[BODY] > 0.0 || p[OVERTONE] > 0.0;
        self.hits[i] = Hit {
            on: true,
            held: true,
            started: self.count,
            key,
            gain: 1.0 - p[VELOCITY] + p[VELOCITY] * velocity.clamp(0.0, 1.0),
            drop: 1.0,
            body: f32::from(tone),
            hiss: f32::from(p[NOISE] > 0.0),
            click: f32::from(p[CLICK] > 0.0),
            claps: p[CLAPS].round() as u8 - 1,
            wait: (BETWEEN * self.rate) as u32,
            fade: 1.0,
            squares: std::array::from_fn(|k| (k as f32 * 0.37).fract()),
            ..Hit::default()
        };
    }

    fn note_off(&mut self, key: u8) {
        self.hits.iter_mut().filter(|h| h.key == key).for_each(|h| h.held = false);
    }

    fn all_off(&mut self) {
        self.hits.iter_mut().for_each(|h| h.held = false);
    }

    fn expression(&mut self, key: u8, bend: f32, pressure: f32, slide: f32) {
        for h in self.hits.iter_mut().filter(|h| h.key == key && h.held) {
            (h.bend, h.pressure, h.slide) = (bend, pressure.clamp(0.0, 1.0), slide.clamp(0.0, 1.0));
        }
    }

    fn pan(&mut self, key: u8, pan: f32) {
        self.hits.iter_mut().filter(|h| h.key == key && h.held).for_each(|h| h.pan = pan.clamp(-1.0, 1.0));
    }

    fn idle(&self) -> bool {
        self.hits.iter().all(|h| !h.on)
    }

    fn voices(&self) -> usize {
        self.hits.iter().filter(|h| h.on).count()
    }

    fn set(&mut self, index: usize, value: f32) {
        if let Some(d) = PARAMS.get(index) {
            self.p[index] = value.clamp(d.min, d.max);
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.idle() {
            return;
        }
        let (p, rate) = (self.p, self.rate);
        let gain = if p[VOLUME] <= -60.0 { 0.0 } else { db_to_gain(p[VOLUME]) };
        let drops = left_of(seconds(p[DROP_TIME]), rate);
        let decays = left_of(seconds(p[DECAY]) + 0.003, rate);
        let hisses = left_of(seconds(p[NOISE_DECAY]) + 0.003, rate);
        // All but the last clap are over before the next.
        let claps = left_of(BETWEEN * 1.5, rate);
        let clicks = left_of(0.004, rate);
        let (cuts, damps) = (left_of(0.006, rate), left_of(0.08, rate));
        let drive = db_to_gain(p[DRIVE] * 30.0);
        let back = drive.powf(-0.3);
        let filter = p[FILTER].round() as usize;
        let metal = p[METAL];
        let square = SQUARE_HZ * (p[METAL_PITCH] / 12.0).exp2() / rate;
        let between = (BETWEEN * rate) as u32;
        let (tone, noisy) = (p[BODY] > 0.0 || p[OVERTONE] > 0.0, p[NOISE] > 0.0);
        for h in self.hits.iter_mut().filter(|h| h.on) {
            let hz = key_to_hz(p[PITCH] + (f32::from(h.key) - f32::from(HOME)) * p[TRACK] + h.bend);
            let turn = (hz / rate).min(0.25);
            // With no body to hear a pitch in, the noise and the metal are what goes up and down.
            let over = if tone { 0.0 } else { (f32::from(h.key) - f32::from(HOME)) * p[TRACK] + h.bend };
            let square = square * (over / 12.0).exp2();
            h.filter.set(key_to_hz(p[COLOUR] + over).min(rate * 0.45), p[SHARP], rate);
            // Leant on, it rings up to three times as long.
            let longer = 1.0 / (1.0 + 2.0 * h.pressure);
            let (decays, hisses) = match h.pressure > 0.0 {
                true => (decays.powf(longer), hisses.powf(longer)),
                false => (decays, hisses),
            };
            let bite = Bite::new(h.slide);
            let side = [gain * h.gain * (1.0 - h.pan).min(1.0), gain * h.gain * (1.0 + h.pan).min(1.0)];
            for (l, r) in left.chunks_mut(STEP).zip(right.chunks_mut(STEP)) {
                for (l, r) in l.iter_mut().zip(r) {
                    let mut x = 0.0;
                    if tone && h.body > 0.0 {
                        let step = (turn * fast_exp2(h.drop * p[DROP] / 12.0)).min(0.45);
                        h.drop *= drops;
                        let over = fast_sin(h.turn[1]);
                        let body = fast_sin(h.turn[0] + p[SHAPE] * 0.22 * fast_sin(h.turn[0]) + p[PUSH] * 0.4 * over);
                        h.turn = [wrapped(h.turn[0] + step), wrapped(h.turn[1] + (step * p[RATIO]).min(0.45))];
                        x += (body * p[BODY] + over * p[OVERTONE]) * h.body;
                        h.body *= decays;
                    }
                    let white = self.noise.white();
                    if noisy && (h.hiss > 0.0 || h.claps > 0) {
                        let mut source = white * (1.0 - metal);
                        if metal > 0.0 {
                            let mut all = 0.0;
                            for (t, over) in h.squares.iter_mut().zip(SQUARES) {
                                let dt = (square * over).min(0.45);
                                let half = wrapped(*t + 0.5);
                                all += if *t < 0.5 { 1.0 } else { -1.0 } + poly_blep(*t, dt) - poly_blep(half, dt);
                                *t = wrapped(*t + dt);
                            }
                            source += all * 0.6 * metal;
                        }
                        let f = h.filter.run(0, source);
                        x += [f.low, f.band, f.high][filter.min(2)] * h.hiss * p[NOISE];
                        if h.claps > 0 {
                            h.hiss *= claps;
                            h.wait = h.wait.saturating_sub(1);
                            if h.wait == 0 {
                                (h.claps, h.hiss, h.wait) = (h.claps - 1, 1.0, between);
                            }
                        } else {
                            h.hiss *= hisses;
                        }
                    }
                    // The stick or the beater: a knock with some grit in it.
                    x += h.click * p[CLICK] * (0.5 + 0.5 * white);
                    h.click *= clicks;
                    let x = bite.run(fast_tanh(x * drive) * back) * h.fade;
                    if h.cut {
                        h.fade *= cuts;
                    } else if !h.held && p[KEY_UP] >= 0.5 {
                        h.fade *= damps;
                    }
                    *l += x * side[0];
                    *r += x * side[1];
                }
                let rings = (tone && h.body > 1e-4) || (noisy && (h.hiss > 1e-4 || h.claps > 0)) || h.click > 1e-4;
                if !rings || h.fade < 1e-4 {
                    h.on = false;
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt_guard::assert_no_alloc;

    const RATE: f32 = 48_000.0;

    fn drum(knobs: &[(usize, f32)]) -> Drum {
        let mut d = Drum::new(RATE);
        knobs.iter().for_each(|&(i, v)| d.set(i, v));
        d
    }

    fn render(d: &mut Drum, frames: usize) -> Vec<f32> {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        assert_no_alloc(|| {
            for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                d.render(l, r);
            }
        });
        l
    }

    /// The pitch, by counting rising zero crossings.
    fn pitch(x: &[f32]) -> f32 {
        let c = x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        c as f32 * RATE / x.len() as f32
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_kick_drops_to_its_pitch_and_follows_the_key_as_far_as_asked() {
        // 110 Hz once it has dropped, with nothing but the body.
        let bare = [(PITCH, 45.0), (CLICK, 0.0), (DECAY, 0.8), (DROP_TIME, 0.2)];
        let mut d = drum(&bare);
        d.note_on(HOME, 1.0);
        let x = render(&mut d, 48_000);
        assert!(pitch(&x[..960]) > 200.0, "it starts high: {}", pitch(&x[..960]));
        assert!((pitch(&x[24_000..]) - 110.0).abs() < 3.0, "{}", pitch(&x[24_000..]));
        assert!((0.3..0.6).contains(&peak(&x)), "{}", peak(&x));
        d.note_on(HOME + 12, 1.0);
        let x = render(&mut d, 48_000);
        assert!((pitch(&x[24_000..]) - 220.0).abs() < 5.0, "an octave up: {}", pitch(&x[24_000..]));
        let mut d = drum(&[&bare[..], &[(TRACK, 0.0)]].concat());
        d.note_on(HOME + 12, 1.0);
        let x = render(&mut d, 48_000);
        assert!((pitch(&x[24_000..]) - 110.0).abs() < 3.0, "the same on every key: {}", pitch(&x[24_000..]));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_knob_is_heard() {
        let play = |knobs: &[(usize, f32)]| {
            let mut d = drum(knobs);
            d.note_on(HOME + 3, 0.5);
            let mut x = render(&mut d, 2400);
            d.note_off(HOME + 3);
            x.extend(render(&mut d, 2400));
            d.note_on(HOME + 3, 0.9);
            x.extend(render(&mut d, 4800));
            x
        };
        let on = [(OVERTONE, 0.5), (PUSH, 0.3), (NOISE, 0.6), (METAL, 0.5), (CLAPS, 2.0), (DRIVE, 0.3), (SHAPE, 0.3)];
        let plain = play(&on);
        for (i, d) in PARAMS.iter().enumerate() {
            let was = on.iter().find(|o| o.0 == i).map_or(d.default, |o| o.1);
            let turned = play(&[&on[..], &[(i, if was == d.max { d.min } else { d.max })]].concat());
            assert!(turned.iter().zip(&plain).any(|(a, b)| (a - b).abs() > 1e-3), "{}", d.name);
        }
        assert_eq!(GROUPS.iter().map(|g| g.count).sum::<usize>(), KNOBS.len());
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn hands_clap_one_after_the_other() {
        let hands = |n: f32| {
            let mut d = drum(&[(BODY, 0.0), (CLICK, 0.0), (NOISE, 1.0), (CLAPS, n), (NOISE_DECAY, 0.1)]);
            d.note_on(HOME, 1.0);
            let x = render(&mut d, 4800);
            // How loud each clap's own moment is, and the gap before the next.
            let loud = |from: f32| peak(&x[(from * RATE) as usize..][..96]);
            [loud(0.0), loud(BETWEEN * 0.8), loud(BETWEEN), loud(BETWEEN * 2.0), loud(BETWEEN * 3.0 + 0.03)]
        };
        let [first, gap, second, third, after] = hands(3.0);
        assert!(gap < 0.5 * first && second > 2.0 * gap, "{first} {gap} {second}");
        assert!(third > 2.0 * gap && after < 0.1 * first, "{third} {after}");
        let [first, _, second, ..] = hands(1.0);
        assert!(second < 0.2 * first, "one hand claps once: {first} {second}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_drum_cuts_itself_or_rings_over_itself_and_damps_when_asked() {
        let ringing = |again: f32| {
            let mut d = drum(&[(AGAIN, again), (DECAY, 0.8)]);
            d.note_on(HOME, 1.0);
            render(&mut d, 2400);
            d.note_on(HOME, 1.0);
            render(&mut d, 4800);
            d.hits.iter().filter(|h| h.on).count()
        };
        assert_eq!((ringing(0.0), ringing(1.0)), (1, 2));
        let mut d = drum(&[(KEY_UP, 1.0), (DECAY, 0.9)]);
        d.note_on(HOME, 1.0);
        render(&mut d, 2400);
        d.note_off(HOME);
        render(&mut d, 24_000);
        assert!(d.idle(), "a damped drum is over soon after its key");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn no_setting_runs_away_and_every_drum_ends() {
        for end in [0.0, 1.0] {
            for filter in 0..3 {
                let all: Vec<_> = (0..VOLUME).map(|i| (i, PARAMS[i].from_unit(end))).collect();
                let mut d = drum(&[&all[..], &[(FILTER, filter as f32), (KEY_UP, 0.0)]].concat());
                for key in [0, 60, 127, 60, 60, 60] {
                    d.note_on(key, 1.0);
                    let x = render(&mut d, 4800);
                    assert!(x.iter().all(|v| v.abs() < 4.0), "{end} {filter} {key}: {}", peak(&x));
                }
                render(&mut d, 48_000 * 15);
                assert!(d.idle(), "{end} {filter}");
            }
        }
    }
}
