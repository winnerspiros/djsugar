//! One note of the additive synth: up to 256 sines, each turned on by a rotation of its own, so a hundred of them
//! cost what a filter does. What they are is worked out once a tick; their levels glide across it.

use super::image::{Image, between};
use super::patch::{COPIES, PARTIALS, Patch, at};
use crate::dsp::{fast_exp2, fast_log2, fast_sin, key_to_hz};
use crate::instrument::deep::TICK;
use crate::instrument::deep::filter::Pair;
use crate::instrument::deep::modulate::{Envelope, dice, lfo};
use crate::instrument::poly::{Note, Tick};

/// The share of the sample rate a partial may reach, and where it starts to fade.
const ROOM: f32 = 0.46;
const FADES: f32 = 0.42;
/// Partials worked out at once.
const LANES: usize = 8;

type Bank = [f32; PARTIALS];

/// Each partial's place, from 0; a number from 0 to 1 of its own; and how far to a side it leans.
const ORDER: Bank = {
    let mut out = [0.0; PARTIALS];
    let mut h = 0;
    while h < PARTIALS {
        out[h] = h as f32;
        h += 1;
    }
    out
};
const OWN: Bank = {
    let (mut out, mut h) = ([0.0; PARTIALS], 0);
    while h < PARTIALS {
        let x = h as f32 * 0.618_034;
        out[h] = x - x as i32 as f32;
        h += 1;
    }
    out
};
const LEAN: Bank = {
    let (mut out, mut h) = ([0.0; PARTIALS], 0);
    while h < PARTIALS {
        let far = if h < 8 { h as f32 * 0.125 } else { 1.0 };
        out[h] = if h % 2 == 0 { -far } else { far };
        h += 1;
    }
    out
};

#[derive(Debug)]
pub struct Voice {
    age: f32,
    turns: f64,
    env: [Envelope; 2],
    /// Where it is in the sample's image, and which way it goes; and that it came to an end it stops at.
    along: f32,
    back: bool,
    ended: bool,
    over: bool,
    /// Partials sounding, of each copy; the rest of the arrays are silent.
    count: usize,
    /// The last tick's partials leant to the sides.
    wide: bool,
    level: Box<Bank>,
    /// Each side's gain a partial, at the end of the last tick.
    gain: Box<[Bank; 2]>,
    /// Where each partial of each copy is in its turn.
    phase: Box<[Bank; COPIES]>,
}

impl Voice {
    pub fn new() -> Self {
        Self {
            age: 0.0,
            turns: 0.0,
            env: [Envelope::default(); 2],
            along: 0.0,
            back: false,
            ended: false,
            over: false,
            count: 0,
            wide: false,
            level: Box::new([0.0; PARTIALS]),
            gain: Box::new([[0.0; PARTIALS]; 2]),
            phase: Box::new([[0.0; PARTIALS]; COPIES]),
        }
    }

    /// Ready for a new note.
    pub fn start(&mut self, p: &Patch, image: Option<&Image>) {
        (self.turns, self.age, self.count) = (0.0, 0.0, 0);
        self.env = [Envelope::default(); 2];
        self.level.fill(0.0);
        self.gain.iter_mut().for_each(|g| g.fill(0.0));
        for (c, phase) in self.phase.iter_mut().enumerate() {
            for (h, turn) in phase.iter_mut().enumerate() {
                // A stack's copies start apart, each whole.
                let apart = if c == 0 { 0.0 } else { dice(c as u32) * (h + 1) as f32 };
                *turn = (apart + if p.chirp { (h * h) as f32 / 97.0 } else { 0.0 }).fract();
            }
        }
        self.gate(p, image);
    }

    /// Sets its envelopes off again from where they are, and the sample from its start.
    pub fn gate(&mut self, p: &Patch, image: Option<&Image>) {
        self.env.iter_mut().for_each(Envelope::start);
        (self.back, self.ended, self.over) = (p.speed < 0.0, false, false);
        self.along = image.map_or(0.0, |i| {
            // Played backwards from its start it would be over at once: then it starts at its end.
            if self.back && p.start == 0.0 { i.end() } else { p.start * i.end() }
        });
    }

    pub fn hurry(&mut self, by: f32) {
        self.env.iter_mut().for_each(|e| e.hurry = by.max(-0.95));
    }

    pub fn release(&mut self) {
        self.env.iter_mut().for_each(Envelope::release);
    }

    /// Moves along the image by `n` frames of sound; false once it is past an end it stops at.
    fn walk(&mut self, p: &Patch, end: f32, n: f32) -> bool {
        let by = p.speed.abs() * n;
        let first = if p.speed < 0.0 && p.start == 0.0 { 0.0 } else { p.start * end };
        self.along += if self.back { -by } else { by };
        match p.round {
            0 => {
                let over = if self.back { self.along < -1.0 } else { self.along > end + 1.0 };
                self.along = self.along.clamp(-2.0, end + 2.0);
                !over
            }
            1 => {
                // Round its part from the start knob on.
                let low = if p.speed < 0.0 { 0.0 } else { first };
                let high = if p.speed < 0.0 && first > 0.0 { first } else { end };
                let len = (high - low).max(1.0);
                self.along = low + (self.along - low).rem_euclid(len);
                true
            }
            _ => {
                let (low, high) = if first >= end { (0.0, end) } else { (first, end) };
                if self.along >= high {
                    (self.along, self.back) = ((2.0 * high - self.along).max(low), true);
                } else if self.along <= low {
                    (self.along, self.back) = ((2.0 * low - self.along).min(high), false);
                }
                true
            }
        }
    }

    /// Adds a tick of itself to `out`; how loud it stands at the end, or none once it is over.
    pub fn run(&mut self, p: &Patch, image: Option<&Image>, note: &Note, t: Tick, out: &mut Pair) -> Option<f32> {
        let (rate, frames, n) = (t.rate, t.n as f32, t.n);
        self.age += frames;
        let speed = if p.lfo_beats > 0.0 { t.bpm / 60.0 / p.lfo_beats } else { p.lfo_rate };
        self.turns += f64::from(speed * frames / rate);
        let risen = if p.rise > self.age { self.age / p.rise } else { 1.0 };
        let sway = lfo(0, self.turns, 0, &[0.0; 16]) * risen;
        let env = [self.env[0].run(&p.env[0], frames), self.env[1].run(&p.env[1], frames)];
        let key = note.pitch + note.bend + p.tune + sway * p.vibrato;
        let hz = key_to_hz(key);
        let blend = (p.blend + sway * p.lfo_blend).clamp(0.0, 1.0);
        let uses_image = (p.own[0] && blend < 1.0) || (p.own[1] && blend > 0.0);
        if let Some(image) = image.filter(|_| uses_image) {
            // It ends the note only where nothing else sounds, nor will as the blend is moved.
            let still = p.lfo_blend == 0.0;
            let alone = (p.own[0] || (still && blend >= 1.0)) && (p.own[1] || (still && blend <= 0.0));
            self.ended |= !self.walk(p, image.end(), frames);
            self.over |= self.ended && alone;
        }

        // Every partial's pitch in hertz, and its level.
        let mut pitch = [0.0f32; PARTIALS];
        for (f, t) in pitch.iter_mut().zip(&p.times) {
            *f = hz * t;
        }
        let mut level = [0.0f32; PARTIALS];
        for (l, (a, b)) in level.iter_mut().zip(p.shape[0].iter().zip(&p.shape[1])) {
            *l = a + (b - a) * blend;
        }
        if let Some(image) = image.filter(|_| uses_image && !self.ended) {
            self.look(p, image, note, blend, hz, &mut pitch, &mut level);
        }
        let most = p.times.iter().take_while(|t| hz * *t < ROOM * rate).count();
        let count = most.next_multiple_of(LANES).min(PARTIALS);

        let hit = p.touch * (1.0 - note.velocity);
        let cutoff = p.cutoff
            + p.track * (note.pitch - 60.0)
            + p.sweep * env[1]
            + sway * p.lfo_cutoff
            + 24.0 * (note.slide + note.pressure * 0.5)
            - 30.0 * hit;
        let (high, low) =
            (fast_log2(key_to_hz(cutoff)), fast_log2(key_to_hz(p.low_cut + p.track * (note.pitch - 60.0))));
        let open = p.cutoff >= 139.9 && cutoff >= 139.9 && p.resonance == 0.0;
        let shut = p.low_cut <= 0.0;
        // One plain pass for each thing that shapes them, so that several partials are worked out at once, and none
        // for what is turned off. Up to the end the levels are changed by logs of two.
        let mut bend = [0.0f32; PARTIALS];
        if p.pluck > 0.0 {
            let pluck = p.pluck * self.age;
            bend.iter_mut().zip(&ORDER).for_each(|(b, h)| *b = -pluck * h);
        }
        let mut place = [0.0f32; PARTIALS];
        if !open || !shut || p.comb > 0.0 {
            place[..count].iter_mut().zip(&pitch).for_each(|(l, hz)| *l = fast_log2(hz.max(1.0)));
        }
        if !open {
            for (b, l) in bend[..count].iter_mut().zip(&place) {
                let past = l - high;
                *b += p.resonance / (1.0 + 36.0 * past * past) - p.slope * past.max(0.0);
            }
        }
        if !shut {
            bend[..count].iter_mut().zip(&place).for_each(|(b, l)| *b -= p.slope * (low - l).max(0.0));
        }
        if !open || !shut || p.pluck > 0.0 {
            level[..count].iter_mut().zip(&bend).for_each(|(g, b)| *g *= fast_exp2(*b));
        }
        let (edge, fall) = (ROOM * rate, 1.0 / ((ROOM - FADES) * rate));
        level[..count].iter_mut().zip(&pitch).for_each(|(g, hz)| *g *= ((edge - hz) * fall).clamp(0.0, 1.0));
        if p.comb > 0.0 {
            // Teeth of a comb that turns: every partial falls and comes back in its turn.
            let turned = (p.turn * self.age / rate).fract();
            for (g, l) in level[..count].iter_mut().zip(&place) {
                *g *= 1.0 - p.comb * (0.5 - 0.5 * fast_sin(p.teeth * l + turned));
            }
        }
        if p.shimmer > 0.0 {
            let wander = p.shimmer_rate * self.age / rate;
            for (g, own) in level[..count].iter_mut().zip(&OWN) {
                *g *= 1.0 - p.shimmer * (0.5 + 0.5 * fast_sin(wander * (0.6 + 0.8 * own) + own * 7.0));
            }
        }
        if self.over {
            level.fill(0.0);
        }
        let keeps = if note.fresh { 0.0 } else { p.blur.powi(n as i32) };
        for (now, to) in self.level[..count].iter_mut().zip(&level) {
            *now = to + (*now - to) * keeps;
        }
        self.level[count..].fill(0.0);

        // The first leans one way and the next the other, all of them more the higher they are.
        let mut side = [[0.0f32; PARTIALS]; 2];
        let [left, right] = &mut side;
        let ways = LEAN.iter().zip(&self.level[..count]);
        for ((l, r), (lean, level)) in left.iter_mut().zip(right).zip(ways) {
            let lean = lean * p.width;
            (*l, *r) = (level * (1.0 - lean).min(1.0), level * (1.0 + lean).min(1.0));
        }
        if note.fresh {
            self.gain.copy_from_slice(&side);
        }
        // Those that sounded until now fade out in this tick.
        let run = count.max(self.count);
        self.count = count;
        // The last tick's gains may differ too, where the width was just turned down.
        let wide = p.width > 0.0 || self.wide;
        self.wide = p.width > 0.0;
        for (c, &(off, balance)) in p.copy[..p.copies].iter().enumerate() {
            let turn = off / rate;
            let phase = &mut self.phase[c];
            // A sine's next value is twice its turn's cosine times this one, less the one before: one step a frame,
            // begun anew each tick, so that nothing it loses is carried on.
            let mut waves = [[0.0f32; PARTIALS]; 3];
            let [now, last, twice] = &mut waves;
            let to = now.iter_mut().zip(last).zip(twice);
            for (((now, last), twice), (phase, hz)) in to.zip(phase.iter_mut().zip(&pitch)).take(run) {
                let step = (hz * turn).min(0.5);
                *now = fast_sin(*phase);
                *last = fast_sin(*phase - step);
                *twice = 2.0 * fast_sin(step + 0.25);
                let on = *phase + step * frames;
                *phase = on - on as i32 as f32;
            }
            Turning { waves: &waves, from: &self.gain, to: &side, run, balance }.run(out, n, wide);
        }
        self.gain.copy_from_slice(&side);
        // Past its end, the sample's last frame dies away with what the blur holds.
        let left = self.level[..count].iter().fold(0.0f32, |m, v| m.max(*v));
        let done = self.env[0].is_idle() || (self.over && left < 1e-4);
        (!done).then(|| env[0] * (1.0 - 0.75 * hit) * (1.0 + 0.4 * note.pressure))
    }

    /// Takes the sample's partials in where a shape is the sample.
    #[allow(clippy::too_many_arguments, reason = "the tick's parts share these")]
    fn look(&self, p: &Patch, image: &Image, note: &Note, blend: f32, hz: f32, pitch: &mut Bank, level: &mut Bank) {
        let (a, b, t) = image.read(self.along);
        // Played on another key, what made it keeps its size as far as asked, and is made larger or smaller.
        let grown = p.keep * (note.pitch + note.bend + p.tune - image.root) - p.size;
        let scale = (grown / 12.0).exp2();
        let share = if p.own[0] { 1.0 - blend } else { 0.0 } + if p.own[1] { blend } else { 0.0 };
        for h in 0..PARTIALS {
            let at = (h + 1) as f32 * scale;
            let own = if (scale - 1.0).abs() < 1e-3 {
                a[h].level + (b[h].level - a[h].level) * t
            } else {
                let (x, y) = (between(a, at), between(b, at));
                (x + (y - x) * t) * scale.sqrt()
            };
            level[h] += own * p.gain[h] * share;
            // Its pitch as it was heard, as far as asked and as far as it is what sounds.
            let heard = a[h].times + (b[h].times - a[h].times) * t;
            let off = (heard / (h + 1) as f32 - 1.0) * p.own_tune * share;
            pitch[h] += hz * p.times[h] * off;
        }
    }
}

/// A copy's sines over a tick.
struct Turning<'a> {
    /// Each one's value now, its value a frame ago, and twice the cosine of its turn a frame.
    waves: &'a [Bank; 3],
    from: &'a [Bank; 2],
    to: &'a [Bank; 2],
    run: usize,
    /// The copy's gain on each side.
    balance: [f32; 2],
}

impl Turning<'_> {
    fn run(self, out: &mut Pair, n: usize, wide: bool) {
        if wide { self.sides::<2>(out, n) } else { self.sides::<1>(out, n) }
    }

    fn sides<const SIDES: usize>(self, out: &mut Pair, n: usize) {
        let part = 1.0 / n as f32;
        // Lane by lane, and the lanes together once at the end.
        let mut sum = [[[0.0f32; LANES]; TICK]; SIDES];
        for at in (0..self.run).step_by(LANES) {
            let lane = |b: &Bank| -> [f32; LANES] { std::array::from_fn(|k| b[at + k]) };
            let [mut now, mut last, twice] = [0, 1, 2].map(|i| lane(&self.waves[i]));
            let mut g: [[f32; LANES]; SIDES] = std::array::from_fn(|i| lane(&self.from[i]));
            let dg: [[f32; LANES]; SIDES] = std::array::from_fn(|i| {
                let to = lane(&self.to[i]);
                std::array::from_fn(|k| (to[k] - g[i][k]) * part)
            });
            for f in 0..n {
                for ((sum, g), dg) in sum.iter_mut().zip(&mut g).zip(&dg) {
                    let sum = &mut sum[f];
                    for k in 0..LANES {
                        g[k] += dg[k];
                        sum[k] += now[k] * g[k];
                    }
                }
                for k in 0..LANES {
                    let next = twice[k] * now[k] - last[k];
                    (last[k], now[k]) = (now[k], next);
                }
            }
        }
        for (c, (out, g)) in out.iter_mut().zip(self.balance).enumerate() {
            let sum = &sum[c.min(SIDES - 1)];
            out[..n].iter_mut().zip(sum).for_each(|(o, x)| *o += x.iter().sum::<f32>() * g);
        }
    }
}

const _: () = assert!(PARTIALS.is_multiple_of(LANES) && LANES == 8 && at::COUNT < 240);
