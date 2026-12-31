//! One note of the six-operator synth, a tick at a time. All six operators step together, each hearing the others as
//! they were a frame ago, so any of them can push any, itself too, at the same cost.

use super::patch::{COPIES, LANES, OPS, Patch, gain, level};
use crate::dsp::{fast_exp2, fast_sin, key_to_hz, wrapped};
use crate::instrument::deep::filter::{Filter, Knobs, Pair};
use crate::instrument::deep::modulate::{dice, lfo};
use crate::instrument::poly::{Note, Tick};

/// The share of the sample rate an operator's sidebands may reach: past it they would fold back as noise.
const ROOM: f32 = 0.47;
/// The middle of a sine's size, taken out so that waves made of it have no standing part.
const MEAN: f32 = std::f32::consts::FRAC_2_PI;

type Lane = [f32; LANES];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Over,
    Attack,
    Decay,
    Fall,
    Sustain,
    Release,
}

/// Where an operator's envelope is: up in even gain, down in even decibels, to a break and then to its sustain.
#[derive(Clone, Copy, Debug, Default)]
struct Envelope {
    stage: Stage,
    /// Frames spent in the stage, and the level it started from.
    at: f32,
    from: f32,
    level: f32,
}

impl Envelope {
    fn go(&mut self, stage: Stage) {
        (self.stage, self.at, self.from) = (stage, 0.0, self.level);
    }

    /// Moves on by `frames`, the times `pace` as long as set and the release hurried by `hurry`.
    fn run(&mut self, op: &super::patch::Op, frames: f32, pace: f32, hurry: f32) -> f32 {
        self.at += frames;
        loop {
            let (len, to, next) = match self.stage {
                Stage::Over => return 0.0,
                Stage::Sustain => {
                    self.level = op.sustain;
                    return self.level;
                }
                Stage::Attack => (op.attack, 1.0, Stage::Decay),
                Stage::Decay => (op.decay, op.broken, Stage::Fall),
                Stage::Fall => (op.fall, op.sustain, Stage::Sustain),
                // As steep from wherever it starts.
                Stage::Release => (op.release * self.from / (1.0 + hurry), 0.0, Stage::Over),
            };
            let len = len * pace;
            if self.at < len {
                let t = self.at / len;
                self.level = if self.stage == Stage::Attack {
                    let g = gain(self.from);
                    level(g + (1.0 - g) * t)
                } else {
                    self.from + (to - self.from) * t
                };
                return self.level;
            }
            self.at -= len;
            (self.level, self.from, self.stage) = (to, to, next);
        }
    }

    /// Silent until the next note.
    fn done(&self) -> bool {
        self.stage == Stage::Over || (self.stage == Stage::Sustain && self.level <= 0.0)
    }
}

#[derive(Debug)]
pub struct Voice {
    hurry: f32,
    /// Frames since the key went down.
    age: f32,
    turns: f64,
    env: [Envelope; OPS],
    amp: Lane,
    phase: [Lane; COPIES],
    last: [Lane; COPIES],
    before: [Lane; COPIES],
    filter: Filter,
}

impl Voice {
    pub fn new() -> Self {
        Self {
            hurry: 0.0,
            age: 0.0,
            turns: 0.0,
            env: [Envelope::default(); OPS],
            amp: [0.0; LANES],
            phase: [[0.0; LANES]; COPIES],
            last: [[0.0; LANES]; COPIES],
            before: [[0.0; LANES]; COPIES],
            filter: Filter::new(),
        }
    }

    /// Ready for a new note.
    pub fn start(&mut self) {
        self.turns = 0.0;
        self.env = [Envelope::default(); OPS];
        // Every note starts alike; a stack's copies start apart, or they would swell as one.
        for (c, phase) in self.phase.iter_mut().enumerate() {
            *phase = if c == 0 { [0.0; LANES] } else { [dice(c as u32); LANES] };
        }
        (self.last, self.before) = ([[0.0; LANES]; COPIES], [[0.0; LANES]; COPIES]);
        self.filter.reset();
        self.gate();
    }

    /// Sets its envelopes off again from where they are.
    pub fn gate(&mut self) {
        (self.age, self.hurry) = (0.0, 0.0);
        self.env.iter_mut().for_each(|e| e.go(Stage::Attack));
    }

    pub fn hurry(&mut self, by: f32) {
        self.hurry = by.max(-0.95);
    }

    pub fn release(&mut self) {
        self.env.iter_mut().filter(|e| e.stage != Stage::Over).for_each(|e| e.go(Stage::Release));
    }

    /// Adds a tick of itself to `x`; how loud it stands at the end, or none once nothing of it is heard.
    pub fn run(&mut self, p: &Patch, note: &Note, t: Tick, x: &mut Pair) -> Option<f32> {
        let (rate, frames, n) = (t.rate, t.n as f32, t.n);
        self.age += frames;
        let hz = if p.lfo_beats > 0.0 { t.bpm / 60.0 / p.lfo_beats } else { p.lfo_rate };
        self.turns += f64::from(hz * frames / rate);
        let risen = if p.rise > self.age { self.age / p.rise } else { 1.0 };
        let sway = lfo(p.lfo, self.turns, note.started as u32, &[0.0; 16]) * risen;
        // What is left of a sweep: gone fast at first.
        let left = |time: f32| (1.0 - self.age / time).max(0.0).powi(2);
        let key = note.pitch + note.bend + p.tune + sway * p.vibrato + p.bend * left(p.bend_time);
        let hz = key_to_hz(key);
        let has_filter = p.filter != 0;
        let open = if has_filter { 1.0 } else { 1.0 + note.slide };
        let bright = p.bright * (1.0 + note.pressure) * open * fast_exp2(sway * p.shimmer);

        // Each operator's pitch, and its gain at the tick's end.
        let (mut pitch, mut to) = ([0.0f32; OPS], [0.0f32; LANES]);
        // It goes on while an operator that is heard does, its level at nothing or not, for that may be on its way up;
        // with none let out, while any does.
        let silent = p.op.iter().all(|op| op.out == [0.0; 2]);
        let mut heard = false;
        let above = (note.pitch - 60.0) / 12.0;
        for (o, op) in p.op.iter().enumerate() {
            let pace = (-above * 12.0 * op.faster).exp2();
            let env = self.env[o].run(op, frames, pace, self.hurry);
            heard |= (silent || op.out != [0.0; 2]) && !self.env[o].done();
            pitch[o] = if op.fixed { op.times } else { hz * op.times };
            if op.level <= 0.0 {
                continue;
            }
            let far = note.pitch - op.middle;
            let keys = if far < 0.0 { -far * op.keys[0] } else { far * op.keys[1] };
            let own = (op.level + op.touch * (note.velocity - 1.0) + keys).clamp(0.0, 1.1);
            // Quieter as it nears what cannot be sounded.
            let fits = ((ROOM * rate - pitch[o]) / (0.05 * rate)).clamp(0.0, 1.0);
            to[o] = gain(own) * gain(env) * fits;
        }
        let from = if note.fresh { [0.0; LANES] } else { self.amp };
        let step: Lane = std::array::from_fn(|o| (to[o] - from[o]) / frames);
        self.amp = to;

        // Who pushes, how far each other one, held in where its sidebands would fold back.
        let (mut by, mut pushers, mut back) = ([(0usize, [0.0f32; LANES]); OPS], 0, [0.0f32; LANES]);
        for f in 0..OPS {
            let loud = from[f].max(to[f]);
            if loud <= 0.0 {
                continue;
            }
            let mut row = [0.0; LANES];
            for t in 0..OPS {
                let depth = p.push[t][f] * if t == f { 1.0 } else { bright };
                if depth == 0.0 {
                    continue;
                }
                let most = ((ROOM * rate - pitch[t]) / pitch[f].max(1.0) - 1.0).max(0.0) / std::f32::consts::TAU;
                let depth = depth * (most / (depth.abs() * loud)).min(1.0);
                // Its own push is the mean of its last two frames, or a strong one would hunt between two values.
                if t == f { back[t] = depth * 0.5 } else { row[t] = depth }
            }
            if row.iter().any(|v| *v != 0.0) {
                by[pushers] = (f, row);
                pushers += 1;
            }
        }
        let by = &by[..pushers];
        let sides: [Lane; 2] = [0, 1].map(|c| std::array::from_fn(|o| p.op.get(o).map_or(0.0, |op| op.out[c])));

        for c in 0..p.copies {
            let (off, balance) = p.copy[c];
            let turn: Lane = std::array::from_fn(|o| pitch.get(o).map_or(0.0, |hz| (hz * off / rate).min(0.5)));
            let mut tick =
                Copy { by, back: &back, turn: &turn, amp: from, step: &step, sides: &sides, balance, mix: &p.mix };
            let state = (&mut self.phase[c], &mut self.last[c], &mut self.before[c]);
            match (p.shaped, p.octaves) {
                (false, _) => tick.run::<false, false>(state, x, n),
                (true, false) => tick.run::<true, false>(state, x, n),
                (true, true) => tick.run::<true, true>(state, x, n),
            }
        }
        if has_filter {
            let cutoff = p.cutoff + p.track * (note.pitch - 60.0) + p.sweep * left(p.sweep_time) + 24.0 * note.slide;
            let knobs =
                Knobs { kind: p.filter, hz: key_to_hz(cutoff), res: p.resonance, drive: p.drive, shape: 0, mix: 1.0 };
            self.filter.run(&knobs, x, n, p.wide, rate);
            if !p.wide {
                x[1] = x[0];
            }
        }
        heard.then_some(1.0 - p.tremolo * (0.5 - 0.5 * sway))
    }
}

/// One copy's operators over a tick.
struct Copy<'a> {
    /// Who pushes, and by how many turns each of the others.
    by: &'a [(usize, Lane)],
    back: &'a Lane,
    /// Turns a frame.
    turn: &'a Lane,
    amp: Lane,
    step: &'a Lane,
    sides: &'a [Lane; 2],
    balance: [f32; 2],
    mix: &'a [Lane; 4],
}

impl Copy<'_> {
    /// `SHAPED` for waves other than sines, `OCTAVES` for those with an octave in them.
    fn run<const SHAPED: bool, const OCTAVES: bool>(
        &mut self,
        (phase, last, before): (&mut Lane, &mut Lane, &mut Lane),
        x: &mut Pair,
        n: usize,
    ) {
        let [left, right] = x;
        for (l, r) in left[..n].iter_mut().zip(&mut right[..n]) {
            let mut push: Lane = std::array::from_fn(|o| self.back[o] * (last[o] + before[o]));
            for (f, row) in self.by {
                let y = last[*f];
                for (p, depth) in push.iter_mut().zip(row) {
                    *p += y * depth;
                }
            }
            *before = *last;
            let mut sum = [0.0f32; 2];
            for o in 0..LANES {
                self.amp[o] += self.step[o];
                let at = phase[o] + push[o];
                phase[o] = wrapped(phase[o] + self.turn[o]);
                let mut y = fast_sin(at);
                if SHAPED {
                    let octave = if OCTAVES { fast_sin(at + at) * self.mix[3][o] } else { 0.0 };
                    y = y * (self.mix[0][o] + self.mix[2][o] * y * y) + self.mix[1][o] * (y.abs() - MEAN) + octave;
                }
                last[o] = y * self.amp[o];
            }
            for o in 0..LANES {
                sum[0] += last[o] * self.sides[0][o];
                sum[1] += last[o] * self.sides[1][o];
            }
            *l += sum[0] * self.balance[0];
            *r += sum[1] * self.balance[1];
        }
    }
}
