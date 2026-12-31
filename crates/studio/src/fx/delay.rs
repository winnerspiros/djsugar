//! Echoes.

use super::kit::{Glide, Pole, Ramp, Ring, Split, bend, follow, mix};
use super::{Block, Effect, MOST, Transport, store};
use crate::dsp::{Biquad, Shape, coef, fast_sin, pan_gains};
use crate::param::{Desc, desc};

/// A time that goes to a new one as a tape does, sliding, instead of jumping.
#[derive(Clone, Copy, Debug, Default)]
struct Slide {
    now: Option<f32>,
}

impl Slide {
    fn to(&mut self, target: f32, n: usize, rate: f32) -> Ramp {
        let from = self.now.unwrap_or(target);
        // A tenth of a second is most of the way.
        let mut to = target + (from - target) * coef(100.0, rate).powi(n as i32);
        if (to - target).abs() < 0.01 {
            to = target;
        }
        self.now = Some(to);
        let mut g = Glide::default();
        let _ = g.to(from, n);
        g.to(to, n)
    }
}

/// The whole frames `beats` last, so a still echo is not dulled by reads between samples; `other` when nothing tells
/// the tempo.
fn beats(beats: f32, t: &Transport, rate: f32, other: f32) -> f32 {
    let frames = if beats > 0.0 && t.bpm > 0.0 { (f64::from(beats) * 60.0 / t.bpm) as f32 * rate } else { other };
    frames.round()
}

pub const DELAY_PARAMS: [Desc; 9] = [
    desc("Time", 1.0, 2000.0, 375.0),
    desc("Beats", 0.0, 4.0, 0.75),
    desc("Feedback", 0.0, 0.95, 0.35),
    desc("Ping-pong", 0.0, 1.0, 0.0),
    desc("Tone", 200.0, 20_000.0, 6000.0),
    desc("Mix", 0.0, 1.0, 0.3),
    desc("Low cut", 20.0, 2000.0, 20.0),
    desc("Duck", 0.0, 1.0, 0.0),
    desc("Wear", 0.0, 1.0, 0.0),
];

/// The longest echo, in seconds.
const LONGEST: f32 = 4.0;

/// An echo; with Beats above 0 its time follows the tempo, else Time (ms) sets it. Duck keeps it out of the way of
/// what is played, Wear turns it into an old tape's.
#[derive(Debug)]
pub struct Delay {
    rate: f32,
    p: [f32; 9],
    lines: [Ring; 2],
    time: Slide,
    tone: Biquad,
    cut: Pole,
    env: f32,
    phase: f32,
    drift: Glide,
    wet: Glide,
}

impl Delay {
    pub fn new(rate: f32) -> Self {
        let mut d = Self {
            rate,
            p: DELAY_PARAMS.map(|d| d.default),
            lines: [0, 1].map(|_| Ring::new((rate * (LONGEST + 0.01)) as usize)),
            time: Slide::default(),
            tone: Biquad::default(),
            cut: Pole::default(),
            env: 0.0,
            phase: 0.0,
            drift: Glide::default(),
            wet: Glide::default(),
        };
        d.set(4, d.p[4]);
        d
    }

    fn frames(&self, t: &Transport) -> f32 {
        beats(self.p[1], t, self.rate, self.p[0] * 0.001 * self.rate).clamp(4.0, self.rate * LONGEST)
    }
}

impl Effect for Delay {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &DELAY_PARAMS, i, v) {
            match i {
                4 => self.tone.set(Shape::LowPass, self.p[4], 0.707, 0.0, self.rate),
                6 => self.cut.set(self.p[6], self.rate),
                _ => {}
            }
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let time = self.time.to(self.frames(&b.transport), n, self.rate);
        let [_, _, fb, ping, _, wet, cut, duck, wear] = self.p;
        let wet = self.wet.to(wet, n);
        // An old tape's speed sways, more the more it is worn.
        self.phase = (self.phase + 0.7 * n as f32 / self.rate).fract();
        let sway = (fast_sin(self.phase) + 0.3 * fast_sin(self.phase * 9.0)) * wear * 0.0012 * self.rate;
        let drift = self.drift.to(sway, n);
        let (mut el, mut er) = ([0.0; MOST], [0.0; MOST]);
        let mut from = 0;
        // As many frames at a time as the echo is long, for the block after hears this one's.
        while from < n {
            let d = time.after(from).plus(drift.after(from));
            let least = d.at(0).min(d.at(n - 1 - from));
            let to = (from + (least as usize).saturating_sub(2).max(1)).min(n);
            let (el, er) = (&mut el[from..to], &mut er[from..to]);
            self.lines[0].read(d, el);
            self.lines[1].read(d, er);
            let (mut fl, mut fr) = ([0.0; MOST], [0.0; MOST]);
            let (fl, fr) = (&mut fl[..to - from], &mut fr[..to - from]);
            fl.copy_from_slice(el);
            fr.copy_from_slice(er);
            self.tone.process(fl, fr);
            if cut > DELAY_PARAMS[6].min {
                fl.iter_mut().zip(fr.iter_mut()).for_each(|(l, r)| [*l, *r] = self.cut.high([*l, *r]));
            }
            if wear > 0.0 {
                fl.iter_mut().chain(fr.iter_mut()).for_each(|v| *v = mix(*v, bend(*v * 1.5) * 0.72, wear));
            }
            for (i, (fl, fr)) in fl.iter_mut().zip(fr.iter_mut()).enumerate() {
                let (l, r) = (b.left[from + i], b.right[from + i]);
                // Ping-pong crosses the feedback and feeds the input to one side.
                let (x, y) = (*fl * fb, *fr * fb);
                *fl = l * (1.0 - ping) + (l + r) * 0.5 * ping + mix(x, y, ping);
                *fr = r * (1.0 - ping) + mix(y, x, ping);
            }
            self.lines[0].put(fl);
            self.lines[1].put(fr);
            from = to;
        }
        if duck > 0.0 {
            let (up, down) = (coef(5.0, self.rate), coef(250.0, self.rate));
            for i in 0..n {
                self.env = follow(self.env, b.left[i].abs().max(b.right[i].abs()), up, down);
                let quiet = 1.0 - duck * (self.env * 4.0).min(1.0);
                (el[i], er[i]) = (el[i] * quiet, er[i] * quiet);
            }
        }
        for i in 0..n {
            b.left[i] = mix(b.left[i], el[i], wet.at(i));
            b.right[i] = mix(b.right[i], er[i], wet.at(i));
        }
    }

    fn reset(&mut self) {
        self.lines.iter_mut().for_each(Ring::clear);
        self.tone.reset();
        self.cut.clear();
        self.env = 0.0;
    }

    fn tail(&self) -> usize {
        // Passes until 60 dB down, each at most the longest echo; and never less than the whole line, so that
        // no old sound is left in it for a Time turned up while all is quiet.
        let passes = 1.0 + 3.0 / -self.p[2].max(1e-3).log10();
        let time = if self.p[1] > 0.0 { LONGEST } else { self.p[0] * 0.001 };
        ((passes * time).max(LONGEST + 0.01) * self.rate) as usize + 4800
    }
}

/// The echoes of a [`Taps`], each with a level and a place.
pub const TAPS: usize = 8;

pub const TAPS_PARAMS: [Desc; 2 * TAPS + 6] = [
    desc("1 Level", 0.0, 1.0, 0.8),
    desc("1 Pan", -1.0, 1.0, -0.5),
    desc("2 Level", 0.0, 1.0, 0.0),
    desc("2 Pan", -1.0, 1.0, 0.5),
    desc("3 Level", 0.0, 1.0, 0.6),
    desc("3 Pan", -1.0, 1.0, 0.5),
    desc("4 Level", 0.0, 1.0, 0.45),
    desc("4 Pan", -1.0, 1.0, -0.8),
    desc("5 Level", 0.0, 1.0, 0.0),
    desc("5 Pan", -1.0, 1.0, -0.5),
    desc("6 Level", 0.0, 1.0, 0.35),
    desc("6 Pan", -1.0, 1.0, 0.8),
    desc("7 Level", 0.0, 1.0, 0.0),
    desc("7 Pan", -1.0, 1.0, 0.0),
    desc("8 Level", 0.0, 1.0, 0.25),
    desc("8 Pan", -1.0, 1.0, 0.0),
    desc("Step beats", 0.0625, 1.0, 0.25),
    desc("Swing", 0.0, 1.0, 0.0),
    desc("Feedback", 0.0, 0.95, 0.3),
    desc("Tone", 200.0, 20_000.0, 7000.0),
    desc("Low cut", 20.0, 2000.0, 120.0),
    desc("Mix", 0.0, 1.0, 0.35),
];

/// Eight echoes a step apart, each as loud and as far to a side as set; the last one feeds them all again.
#[derive(Debug)]
pub struct Taps {
    rate: f32,
    p: [f32; 2 * TAPS + 6],
    line: Ring,
    step: Slide,
    gains: [[Glide; 2]; TAPS],
    tone: Biquad,
    cut: Biquad,
    wet: Glide,
}

impl Taps {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: TAPS_PARAMS.map(|d| d.default),
            // Eight steps of up to a beat at 60 BPM; slower songs shorten the step.
            line: Ring::new((rate * 9.0) as usize),
            step: Slide::default(),
            gains: [[Glide::default(); 2]; TAPS],
            tone: Biquad::default(),
            cut: Biquad::default(),
            wet: Glide::default(),
        }
    }

    const STEP: usize = 2 * TAPS;
}

impl Effect for Taps {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &TAPS_PARAMS, i, v) {
            match i - i.min(Self::STEP) {
                3 => self.tone.set(Shape::LowPass, self.p[i], 0.707, 0.0, self.rate),
                4 => self.cut.set(Shape::HighPass, self.p[i], 0.707, 0.0, self.rate),
                _ => {}
            }
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let [step, swing, feedback, _, _, wet] = std::array::from_fn(|i| self.p[Self::STEP + i]);
        let frames = beats(step, &b.transport, self.rate, step * 0.5 * self.rate);
        // Never shorter than a block, so a whole one is read before the next is written.
        let step = self.step.to(frames.clamp(MOST as f32 + 2.0, self.rate), n, self.rate);
        let late = swing / 3.0;
        let (mut l, mut r, mut last) = ([0.0; MOST], [0.0; MOST], [0.0; MOST]);
        for k in 0..TAPS {
            let (pl, pr) = pan_gains(self.p[2 * k + 1]);
            let [gl, gr] = &mut self.gains[k];
            let (gl, gr) = (gl.to(self.p[2 * k] * pl, n), gr.to(self.p[2 * k] * pr, n));
            if k + 1 < TAPS && gl.is_silent() && gr.is_silent() {
                continue;
            }
            // Swing holds back every other echo, as it does every other step of a beat.
            let at = (k + 1) as f32 + if k % 2 == 0 { late } else { 0.0 };
            self.line.read(step.times(at), &mut last[..n]);
            for i in 0..n {
                l[i] += last[i] * gl.at(i);
                r[i] += last[i] * gr.at(i);
            }
        }
        // The last echo and the input, darker and thinner every time round.
        for (last, (x, y)) in last.iter_mut().zip(b.left.iter().zip(b.right.iter())) {
            *last = *last * feedback + 0.5 * (x + y);
        }
        self.tone.process(&mut last[..n], &mut [0.0; MOST][..n]);
        self.cut.process(&mut last[..n], &mut [0.0; MOST][..n]);
        self.line.put(&last[..n]);
        let wet = self.wet.to(wet, n);
        for i in 0..n {
            b.left[i] = mix(b.left[i], l[i] * std::f32::consts::SQRT_2, wet.at(i));
            b.right[i] = mix(b.right[i], r[i] * std::f32::consts::SQRT_2, wet.at(i));
        }
    }

    fn reset(&mut self) {
        self.line.clear();
        self.tone.reset();
        self.cut.reset();
    }

    fn tail(&self) -> usize {
        let passes = 1.0 + 3.0 / -self.p[Self::STEP + 2].max(1e-3).log10();
        (passes * 9.0 * self.rate) as usize
    }
}

pub const BANDS_PARAMS: [Desc; 15] = [
    desc("Low split", 80.0, 1000.0, 300.0),
    desc("High split", 1000.0, 10_000.0, 2500.0),
    desc("1 Beats", 0.0, 4.0, 0.0),
    desc("1 Feedback", 0.0, 0.95, 0.0),
    desc("1 Level", 0.0, 1.0, 0.0),
    desc("1 Pan", -1.0, 1.0, 0.0),
    desc("2 Beats", 0.0, 4.0, 0.75),
    desc("2 Feedback", 0.0, 0.95, 0.45),
    desc("2 Level", 0.0, 1.0, 0.7),
    desc("2 Pan", -1.0, 1.0, -0.5),
    desc("3 Beats", 0.0, 4.0, 0.5),
    desc("3 Feedback", 0.0, 0.95, 0.6),
    desc("3 Level", 0.0, 1.0, 0.8),
    desc("3 Pan", -1.0, 1.0, 0.6),
    desc("Mix", 0.0, 1.0, 0.4),
];

/// An echo for the lows, one for the mids and one for the highs, each at its own time.
#[derive(Debug)]
pub struct Bands {
    rate: f32,
    p: [f32; 15],
    low: Split,
    high: Split,
    lines: [Ring; 3],
    times: [Slide; 3],
    gains: [[Glide; 2]; 3],
    wet: Glide,
}

impl Bands {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: BANDS_PARAMS.map(|d| d.default),
            low: Split::default(),
            high: Split::default(),
            lines: std::array::from_fn(|_| Ring::new((rate * LONGEST) as usize)),
            times: [Slide::default(); 3],
            gains: [[Glide::default(); 2]; 3],
            wet: Glide::default(),
        }
    }
}

impl Effect for Bands {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &BANDS_PARAMS, i, v) {
            match i {
                0 => self.low.set(self.p[0], self.rate),
                1 => self.high.set(self.p[1], self.rate),
                _ => {}
            }
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let mut parts = [[0.0; MOST]; 3];
        for i in 0..n {
            let m = 0.5 * (b.left[i] + b.right[i]);
            let (low, rest) = self.low.run([m, 0.0]);
            let (mid, high) = self.high.run([rest[0], 0.0]);
            (parts[0][i], parts[1][i], parts[2][i]) = (low[0], mid[0], high[0]);
        }
        let (mut l, mut r) = ([0.0; MOST], [0.0; MOST]);
        for (k, part) in parts.iter_mut().enumerate() {
            let [time, feedback, level, pan] = std::array::from_fn(|i| self.p[2 + 4 * k + i]);
            let least = MOST as f32 + 2.0;
            let frames = beats(time, &b.transport, self.rate, least).clamp(least, self.rate * LONGEST);
            let mut echo = [0.0; MOST];
            self.lines[k].read(self.times[k].to(frames, n, self.rate), &mut echo[..n]);
            let (pl, pr) = pan_gains(pan);
            let (gl, gr) = (self.gains[k][0].to(level * pl, n), self.gains[k][1].to(level * pr, n));
            for i in 0..n {
                part[i] += echo[i] * feedback;
                l[i] += echo[i] * gl.at(i);
                r[i] += echo[i] * gr.at(i);
            }
            self.lines[k].put(&part[..n]);
        }
        let wet = self.wet.to(self.p[14], n);
        for i in 0..n {
            b.left[i] = mix(b.left[i], l[i] * std::f32::consts::SQRT_2, wet.at(i));
            b.right[i] = mix(b.right[i], r[i] * std::f32::consts::SQRT_2, wet.at(i));
        }
    }

    fn reset(&mut self) {
        self.low.clear();
        self.high.clear();
        self.lines.iter_mut().for_each(Ring::clear);
    }

    fn tail(&self) -> usize {
        let most = self.p[3].max(self.p[7]).max(self.p[11]);
        ((1.0 + 3.0 / -most.max(1e-3).log10()) * LONGEST * self.rate) as usize
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn after_its_tail_no_old_sound_comes_back_when_time_is_turned_up() {
        let mut d = Delay::new(RATE);
        for (knob, v) in [(1, 0.0), (0, 50.0), (2, 0.0), (5, 1.0)] {
            d.set(knob, v);
        }
        let (mut l, mut r) = (sine(440.0, 0.5, 9600), sine(440.0, 0.5, 9600));
        run(&mut d, &mut l, &mut r, None);
        // A strip is put to sleep once its tail has gone by in silence; a knob may be turned while it sleeps.
        let (mut l, mut r) = (vec![0.0; d.tail()], vec![0.0; d.tail()]);
        run(&mut d, &mut l, &mut r, None);
        d.set(0, DELAY_PARAMS[0].max);
        let (mut l, mut r) = (vec![0.0; 240_000], vec![0.0; 240_000]);
        run(&mut d, &mut l, &mut r, None);
        assert!(peak(&l).max(peak(&r)) < 1e-4, "{} {}", peak(&l), peak(&r));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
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
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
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

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_new_time_slides_there_without_a_click() {
        let mut d = made(EffectKind::Delay, &[(1, 0.0), (0, 100.0), (2, 0.0), (5, 1.0)]);
        let _ = through(d.as_mut(), &sine(200.0, 0.5, 9600));
        d.set(0, 130.0);
        // The tone goes on where it was, so its own steps are the only ones.
        let x: Vec<f32> = sine(200.0, 0.5, 19_200)[9600..].to_vec();
        let out = through(d.as_mut(), &x).0;
        let step = out[200..].windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.5 * TAU * 200.0 / RATE * 2.0, "{step}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_ducked_echo_waits_for_quiet() {
        let level = |duck: f32| {
            let mut d = made(EffectKind::Delay, &[(1, 0.0), (0, 100.0), (2, 0.0), (5, 0.5), (7, duck)]);
            let mut x = sine(440.0, 0.5, 9600);
            x.extend(sine(1000.0, 0.5, 9600));
            level_at(&through(d.as_mut(), &x).0[10_000..14_000], 440.0)
        };
        assert!(level(0.0) > 0.1 && level(1.0) < level(0.0) * 0.1, "{} {}", level(0.0), level(1.0));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn each_tap_lands_on_its_step_and_side() {
        // Two taps: the first hard left, the third hard right, a sixteenth apart at 120 BPM (6000 frames).
        let mut knobs: Vec<(usize, f32)> = (0..TAPS).map(|k| (2 * k, 0.0)).collect();
        knobs.extend([(0, 1.0), (1, -1.0), (4, 1.0), (5, 1.0), (18, 0.0), (19, 20_000.0), (20, 20.0), (21, 1.0)]);
        let mut fx = made(EffectKind::Taps, &knobs);
        let (l, r) = through(fx.as_mut(), &impulse(24_000));
        let first = |x: &[f32]| x.iter().position(|v| v.abs() > 0.2);
        assert_eq!((first(&l), first(&r)), (Some(6000), Some(18_000)));
        assert!(peak(&l[7000..]) < 0.01 && peak(&r[..17_000]) < 0.01);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn each_band_echoes_at_its_own_time() {
        // Lows after a beat, highs after half of one, at 120 BPM.
        let mut fx = made(
            EffectKind::Bands,
            &[(2, 1.0), (4, 1.0), (5, 0.0), (8, 0.0), (10, 0.5), (11, 0.0), (12, 1.0), (13, 0.0), (14, 1.0)],
        );
        let mut x: Vec<f32> = sine(100.0, 0.5, 4800).iter().zip(sine(6000.0, 0.5, 4800)).map(|(a, b)| a + b).collect();
        x.resize(36_000, 0.0);
        let out = through(fx.as_mut(), &x).0;
        assert!(level_at(&out[12_000..16_800], 6000.0) > 0.3 && level_at(&out[12_000..16_800], 100.0) < 0.02);
        assert!(level_at(&out[24_000..28_800], 100.0) > 0.3 && level_at(&out[24_000..28_800], 6000.0) < 0.02);
    }
}
