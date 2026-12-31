//! One note of the FM synth: its operators, copy by copy and a tick at a time, then its filter. It runs at the
//! doubled rate throughout.

use super::patch::{COPIES, FREQUENCY, Link, OPS, PHASE, Patch, RING, at, hz};
use super::wave::{DRAWN, Drawn, NOISE, table};
use crate::dsp::{fast_db_to_gain, fast_sin};
use crate::instrument::deep::TICK;
use crate::instrument::deep::filter::{Filter, Knobs, Pair};
use crate::instrument::deep::modulate::{Envelope, dice, lfo};
use crate::instrument::wavetable::Table;

/// Frames a voice taken for a new note fades in, at the doubled rate.
const FADE: f32 = 192.0;
/// A level nobody hears.
const NOTHING: f32 = 1e-5;

/// Frames of an operator: the last tick's final one, then this tick's.
type Heard = [f32; TICK + 1];

/// What all voices of a tick share.
#[derive(Clone, Copy, Debug)]
pub struct Shared<'a> {
    pub patch: &'a Patch,
    pub drawn: &'a Drawn,
    /// The doubled rate.
    pub rate: f32,
    pub bpm: f32,
}

/// Something that glides across a tick.
#[derive(Clone, Copy, Debug, Default)]
struct Glide {
    from: f32,
    step: f32,
}

impl Glide {
    fn new(from: f32, to: f32, n: usize) -> Self {
        Self { from, step: (to - from) / n as f32 }
    }

    /// At the end of frame `i`.
    #[inline(always)]
    fn at(self, i: usize) -> f32 {
        self.from + self.step * (i as i32 + 1) as f32
    }

    /// It is not nought all the way.
    fn moves(&self) -> bool {
        self.from != 0.0 || self.step != 0.0
    }
}

/// An operator as it plays for a tick, the same for every copy but its pitch.
#[derive(Clone, Copy, Debug)]
struct Play<'a> {
    /// The cycle read, or none for a sine.
    cycle: Option<&'a [f32]>,
    noise: bool,
    lean: f32,
    fold: f32,
    /// Turns a frame.
    speed: Glide,
    level: Glide,
    links: [(Link, Glide); OPS],
    linked: usize,
    out: [Glide; 2],
}

/// A phase in turns, any size either way, brought into 0 to 1.
#[inline(always)]
fn turn(t: f32) -> f32 {
    const WHOLE: f32 = 12_582_912.0;
    let r = t - ((t + WHOLE) - WHOLE);
    r + f32::from(r < 0.0)
}

/// A phase that spends more of its turn on the cycle's first half (`lean` below nought) or its second.
#[inline(always)]
fn leant(t: f32, lean: f32) -> f32 {
    let knee = 0.5 - 0.46 * lean;
    let t = turn(t);
    if t < knee { t * 0.5 / knee } else { 0.5 + (t - knee) * 0.5 / (1.0 - knee) }
}

/// A sound folded back on itself, more and more of it as `fold` goes up.
#[inline(always)]
fn folded(y: f32, fold: f32) -> f32 {
    y + (fast_sin(y * (0.25 + 1.25 * fold)) - y) * (fold * 4.0).min(1.0)
}

/// What a sound is multiplied by, rung `d` of the way by `y`.
#[inline(always)]
fn rung(d: f32, y: f32) -> f32 {
    1.0 - d.abs() + d * y.clamp(-1.0, 1.0)
}

#[inline(always)]
fn read(cycle: &[f32], t: f32) -> f32 {
    let len = cycle.len() - 1;
    let x = turn(t) * len as f32;
    let i = (x as usize).min(len - 1);
    cycle[i] + (cycle[i + 1] - cycle[i]) * (x - i as f32)
}

impl Play<'_> {
    /// The wave at phase `t`.
    #[inline(always)]
    fn wave(&self, t: f32) -> f32 {
        let t = if self.lean != 0.0 { leant(t, self.lean) } else { t };
        let y = match self.cycle {
            None => fast_sin(t),
            Some(c) => read(c, t),
        };
        if self.fold > 0.0 { folded(y, self.fold) } else { y }
    }

    /// The wave at every phase of `t`, in its place.
    fn waves(&self, t: &mut [f32]) {
        if self.lean != 0.0 {
            t.iter_mut().for_each(|t| *t = leant(*t, self.lean));
        }
        match self.cycle {
            None => t.iter_mut().for_each(|t| *t = fast_sin(*t)),
            Some(c) => t.iter_mut().for_each(|t| *t = read(c, *t)),
        }
        if self.fold > 0.0 {
            t.iter_mut().for_each(|y| *y = folded(*y, self.fold));
        }
    }
}

/// One turn of operator `o`'s wave by itself, with the knobs at `p`, for drawing.
pub fn turn_of(p: &[f32; at::COUNT], o: usize, out: &mut [f32]) {
    let k = Patch::new(p, 96_000.0).op[o];
    let mut drawn = Drawn::default();
    drawn.draw(&std::array::from_fn(|n| p[at::PARTIAL + n]));
    let still = Glide::default();
    let play = Play {
        cycle: cycle(k.wave, &drawn, 24.0),
        noise: k.wave == NOISE,
        lean: k.lean,
        fold: k.fold,
        speed: still,
        level: still,
        links: [(Link::default(), still); OPS],
        linked: 0,
        out: [still; 2],
    };
    let step = 1.0 / out.len().max(1) as f32;
    for (i, y) in out.iter_mut().enumerate() {
        *y = if play.noise { dice(i as u32) * 2.0 - 1.0 } else { play.wave(k.start + i as f32 * step) };
    }
}

/// The cycle wave `wave` is read from with room for `harmonics`; none for one that is worked out.
fn cycle(wave: usize, drawn: &Drawn, harmonics: f32) -> Option<&[f32]> {
    match wave {
        0 | NOISE => None,
        DRAWN => Some(drawn.cycle(harmonics)),
        wave => Some(table().cycle(wave - 1, Table::level(harmonics))),
    }
}

/// An operator of one copy of a note between ticks.
#[derive(Clone, Copy, Debug, Default)]
struct Turning {
    phase: f32,
    /// Its last two frames, for working on itself.
    last: [f32; 2],
    /// Noise: the two values it is between, and how many were drawn.
    hiss: [f32; 2],
    drawn: u32,
    /// What it gave at the last tick's end.
    given: f32,
}

impl Turning {
    /// Plays a tick of `n` frames into `all[o]`, `pitch` times as fast as [`Play::speed`] says.
    fn play(&mut self, k: &Play<'_>, pitch: f32, o: usize, all: &mut [Heard; OPS], n: usize) {
        let links = &k.links[..k.linked];
        let (speed, step) = (k.speed.from * pitch, k.speed.step * pitch);
        let mut x = [0.0; TICK];
        let mut levelled = false;
        if k.noise {
            x[..n].iter_mut().for_each(|x| *x = self.hiss(speed));
        } else {
            let after = |i: usize| {
                let i = i as i32 as f32;
                self.phase + speed * i + step * 0.5 * i * (i - 1.0)
            };
            let mut end = after(n);
            x[..n].iter_mut().enumerate().for_each(|(i, x)| *x = after(i));
            let mut hurry = [0.0; TICK];
            let (mut hurried, mut own) = (false, [Glide::default(); 2]);
            for (l, depth) in links.iter().filter(|(l, _)| l.way != RING) {
                if l.from == o {
                    own[usize::from(l.way == FREQUENCY)] = *depth;
                    continue;
                }
                hurried |= l.way == FREQUENCY;
                let to = if l.way == PHASE { &mut x } else { &mut hurry };
                let given = &all[l.from][1..=n];
                to[..n].iter_mut().zip(given).enumerate().for_each(|(i, (x, y))| *x += y * depth.at(i));
            }
            if hurried {
                let mut slip = 0.0;
                for (x, h) in x[..n].iter_mut().zip(hurry) {
                    *x += slip;
                    slip += h * speed;
                }
                end += slip;
            }
            if own.iter().any(Glide::moves) {
                let mut slip = 0.0;
                for (i, x) in x[..n].iter_mut().enumerate() {
                    // The mean of two frames: one alone makes a strong push whistle.
                    let back = 0.5 * (self.last[0] + self.last[1]);
                    let y = k.wave(*x + slip + own[0].at(i) * back) * k.level.at(i);
                    slip += own[1].at(i) * back * speed;
                    self.last = [self.last[1], y];
                    *x = y;
                }
                end += slip;
                levelled = true;
            } else {
                k.waves(&mut x[..n]);
            }
            self.phase = turn(end);
        }
        if !levelled {
            x[..n].iter_mut().enumerate().for_each(|(i, x)| *x *= k.level.at(i));
        }
        for (l, depth) in links.iter().filter(|(l, _)| l.way == RING) {
            if l.from == o {
                x[..n].iter_mut().enumerate().for_each(|(i, x)| *x *= rung(depth.at(i), *x));
            } else {
                let given = &all[l.from][1..=n];
                x[..n].iter_mut().zip(given).enumerate().for_each(|(i, (x, y))| *x *= rung(depth.at(i), *y));
            }
        }
        all[o][1..=n].copy_from_slice(&x[..n]);
    }

    /// Frame `i` alone, the same way, for operators in a ring: each takes in the last frame of those after it.
    #[inline]
    fn one(&mut self, k: &Play<'_>, pitch: f32, o: usize, all: &mut [Heard; OPS], i: usize) {
        let links = &k.links[..k.linked];
        let speed = (k.speed.from + k.speed.step * i as i32 as f32) * pitch;
        let back = 0.5 * (self.last[0] + self.last[1]);
        let (mut pushed, mut hurry) = (0.0, 1.0);
        for (l, depth) in links.iter().filter(|(l, _)| l.way != RING) {
            let y = if l.from == o { back } else { all[l.from][i + usize::from(!l.late)] };
            *(if l.way == PHASE { &mut pushed } else { &mut hurry }) += y * depth.at(i);
        }
        let mut y = if k.noise {
            self.hiss(speed)
        } else {
            let y = k.wave(self.phase + pushed);
            self.phase = turn(self.phase + speed * hurry);
            y
        } * k.level.at(i);
        self.last = [self.last[1], y];
        for (l, depth) in links.iter().filter(|(l, _)| l.way == RING) {
            y *= rung(depth.at(i), if l.from == o { y } else { all[l.from][i + usize::from(!l.late)] });
        }
        all[o][i + 1] = y;
    }

    /// A frame of noise, thirty-two values a turn: brighter for higher notes until it is white.
    #[inline(always)]
    fn hiss(&mut self, speed: f32) -> f32 {
        let y = self.hiss[0] + (self.hiss[1] - self.hiss[0]) * self.phase;
        self.phase += (32.0 * speed).abs().min(1.0);
        if self.phase >= 1.0 {
            self.phase -= 1.0;
            self.drawn = self.drawn.wrapping_add(1);
            self.hiss = [self.hiss[1], dice(self.drawn) * 2.0 - 1.0];
        }
        y
    }
}

/// An operator of a note, the same for all its copies.
#[derive(Clone, Copy, Debug, Default)]
struct Op {
    env: Envelope,
    /// Its envelope's frames since the key went down, and how far it has faded since its decay.
    age: f32,
    faded: f32,
    /// Where its level, speed, outputs and what works on it stood at the last tick's end.
    level: f32,
    speed: f32,
    out: [f32; 2],
    depth: [f32; OPS],
}

#[derive(Debug)]
pub struct Voice {
    pub key: u8,
    /// The key is down.
    pub held: bool,
    pub started: u64,
    /// Where the pitch slides to, and is.
    pub to: f32,
    pub pitch: f32,
    pub velocity: f32,
    /// -1 to 1.
    pub pan: f32,
    /// Semitones; pressure and slide 0 to 1.
    pub bend: f32,
    pub pressure: f32,
    pub slide: f32,
    seed: u32,
    /// Frames left of the fade of a voice that was taken.
    dying: Option<f32>,
    live: bool,
    /// Levels start where they stand, not from the last note's.
    fresh: bool,
    age: f32,
    turns: [f64; 2],
    op: [Op; OPS],
    copies: [[Turning; OPS]; COPIES],
    open: Envelope,
    filter: Filter,
    amp: [f32; 2],
}

impl Voice {
    pub fn new() -> Self {
        Self {
            key: 0,
            held: false,
            started: 0,
            to: 0.0,
            pitch: 0.0,
            velocity: 0.0,
            pan: 0.0,
            bend: 0.0,
            pressure: 0.0,
            slide: 0.0,
            seed: 0,
            dying: None,
            live: false,
            fresh: true,
            age: 0.0,
            turns: [0.0; 2],
            op: [Op::default(); OPS],
            copies: [[Turning::default(); OPS]; COPIES],
            open: Envelope::default(),
            filter: Filter::new(),
            amp: [0.0; 2],
        }
    }

    pub fn is_idle(&self) -> bool {
        !self.live
    }

    /// Sounding and not on its way out for another note.
    pub fn is_live(&self) -> bool {
        self.live && self.dying.is_none()
    }

    /// Starts note number `count`, sliding from `from` when given.
    pub fn start(&mut self, p: &Patch, key: u8, velocity: f32, count: u64, from: Option<f32>) {
        (self.key, self.held, self.started, self.velocity) = (key, true, count, velocity);
        self.to = f32::from(key);
        self.pitch = from.unwrap_or(self.to);
        (self.pan, self.bend, self.pressure, self.slide) = (0.0, 0.0, 0.0, 0.0);
        self.seed = (count as u32).wrapping_mul(97);
        (self.dying, self.live, self.fresh) = (None, true, true);
        self.turns = [0.0; 2];
        self.op = [Op::default(); OPS];
        self.open = Envelope::default();
        for (c, copy) in self.copies.iter_mut().enumerate() {
            // Copies start apart, each as if it had been sounding a while: its operators stay as they stand to
            // each other. The first starts where it is told, so that a note alone always has the same attack.
            let own = dice(self.seed.wrapping_add(c as u32 + 1));
            let since = if c == 0 { own * p.random } else { own };
            for (o, (t, k)) in copy.iter_mut().zip(&p.op).enumerate() {
                let drawn = self.seed.wrapping_add((c * OPS + o) as u32).wrapping_mul(0x9E37_79B9);
                *t = Turning { phase: turn(k.start + since * k.ratio), drawn, ..Turning::default() };
            }
        }
        self.filter.reset();
        self.amp = [0.0; 2];
        self.gate();
    }

    /// Starts the envelopes from wherever they stand.
    pub fn gate(&mut self) {
        self.age = 0.0;
        self.open.start();
        for op in &mut self.op {
            op.env.level *= (-op.faded).exp();
            op.env.start();
            (op.age, op.faded) = (0.0, 0.0);
        }
    }

    /// Its release goes `1 + by` times as fast.
    pub fn hurry(&mut self, by: f32) {
        self.op.iter_mut().for_each(|op| op.env.hurry = by);
    }

    pub fn release(&mut self) {
        self.held = false;
        self.open.release();
        self.op.iter_mut().for_each(|op| op.env.release());
    }

    /// Fades out at once, to leave its place to a new note.
    pub fn take(&mut self) {
        self.held = false;
        self.dying = Some(FADE);
    }

    /// Adds the next `n` frames (at most [`TICK`]) to `out`.
    pub fn run(&mut self, g: &Shared<'_>, out: &mut Pair, n: usize) {
        let p = g.patch;
        let frames = n as f32;
        self.age += frames;
        if self.pitch != self.to {
            let left = if p.glide < 1.0 { 0.0 } else { (-frames / p.glide).exp() };
            self.pitch = self.to + (self.pitch - self.to) * left;
            if (self.pitch - self.to).abs() < 1e-3 {
                self.pitch = self.to;
            }
        }
        let sway = self.sway(g, frames);
        let wander = if p.drift > 0.0 {
            let slow = lfo(6, f64::from(self.age / g.rate * 0.7), self.seed, &[0.0; 16]);
            (0.6 * (dice(self.seed ^ 0xD71F) * 2.0 - 1.0) + 0.4 * slow) * p.drift * 0.25
        } else {
            0.0
        };
        let drop = if p.drop_time < 1.0 { 0.0 } else { p.drop * (-self.age / p.drop_time).exp() };
        let key = self.pitch + self.bend + p.tune + wander + sway[1] * p.vibrato + drop;
        // Low notes take their time and high ones hurry, by up to an octave an octave.
        let hurry = ((self.pitch - 60.0) / 12.0 * p.key_speed).clamp(-2.0, 2.0).exp2();
        let bright = (p.bright * (1.0 + sway[1] * p.lfo_bright) * (1.0 + 1.5 * self.slide)).max(0.0);

        let mut play = [None; OPS];
        let mut sounding = false;
        // How high each operator reaches, in turns a frame, what works on it and all.
        let mut top = [0.0f32; OPS];
        for &o in p.order() {
            let k = &p.op[o];
            let level = self.level(p, o, sway[0], frames * hurry);
            sounding |= k.out > 0.0 && self.goes_on(p, o);
            let op = &mut self.op[o];
            let hz = hz(key + k.sweep * op.env.level) * k.ratio + k.offset;
            // Pushing its own speed it lingers where it is slow, and would go flat.
            let own = p.links(o).iter().find(|l| l.from == o && l.way == FREQUENCY).map_or(0.0, |l| l.depth * level);
            let tuned = (1.0 - (own * bright).powi(2).min(0.95)).sqrt().recip();
            let speed = (hz * tuned / g.rate).clamp(-0.45, 0.45);
            top[o] = speed.abs() * p.harmonics(o).max(1.0);
            let mut depth = [0.0; OPS];
            for (l, d) in p.links(o).iter().zip(&mut depth) {
                *d = l.depth * if l.way == RING { 1.0 } else { bright };
                if l.from == o {
                    if l.way == FREQUENCY {
                        *d = d.clamp(-0.97, 0.97);
                    }
                    continue;
                }
                // What a push adds reaches as far as it goes times its own speed. Past where that would fold back
                // into what is heard, the push eases off.
                let room = (0.78 - top[o]).max(0.0);
                let reach = match l.way {
                    PHASE => (d.abs() * std::f32::consts::TAU + 1.0) * top[l.from],
                    FREQUENCY => d.abs() * speed.abs() + top[l.from],
                    _ => d.abs().ceil() * top[l.from],
                };
                if l.way != RING && !l.late && reach > room {
                    let own = if l.way == PHASE { top[l.from] } else { 0.0 };
                    *d *= ((room - own).max(0.0) / (reach - own).max(1e-9)).min(1.0);
                }
                top[o] += reach.min(room);
            }
            // The table read has room for what the operator adds by itself; what works on it is taken as sines.
            let harmonics = 0.8 / (speed.abs() * (1.0 + 2.0 * k.fold + 2.0 * k.lean.abs())).max(1e-6);
            let cycle = cycle(k.wave, g.drawn, harmonics);
            let pan = [k.out * (1.0 - k.pan).min(1.0), k.out * (1.0 + k.pan).min(1.0)];
            if self.fresh {
                (op.level, op.speed, op.out, op.depth) = (0.0, speed, pan, depth);
            }
            let mut links = [(Link::default(), Glide::default()); OPS];
            for (i, (to, l)) in links.iter_mut().zip(p.links(o)).enumerate() {
                *to = (*l, Glide::new(op.depth[l.from], depth[i], n));
            }
            for (l, d) in p.links(o).iter().zip(depth) {
                op.depth[l.from] = d;
            }
            play[o] = Some(Play {
                cycle,
                noise: k.wave == NOISE,
                lean: k.lean,
                fold: k.fold,
                speed: Glide::new(op.speed, speed, n),
                level: Glide::new(op.level, level, n),
                links,
                linked: p.links(o).len(),
                out: [0, 1].map(|c| Glide::new(op.out[c], pan[c], n)),
            });
            (op.level, op.speed, op.out) = (level, speed, pan);
        }
        let fresh = std::mem::take(&mut self.fresh);

        let mut x: Pair = [[0.0; TICK]; 2];
        let count = p.stack.count;
        for ((copy, pitch), gain) in self.copies.iter_mut().zip(p.stack.pitch).zip(p.stack.gain).take(count) {
            Self::copy(p, copy, &play, pitch, gain, &mut x, n);
        }
        if p.filter != 0 {
            let open = self.open.run(&p.open_env, frames);
            let cut = p.cutoff + p.track * (key - 60.0) + p.open * open + p.lfo_cutoff * sway[0];
            let k = Knobs { kind: p.filter, hz: hz(cut.min(140.0)), res: p.res, drive: 0.0, shape: 0, mix: 1.0 };
            self.filter.run(&k, &mut x, n, p.wide, g.rate);
        }
        if !p.wide {
            x[1] = x[0];
        }

        let mut amp = [(1.0 - self.pan).min(1.0), (1.0 + self.pan).min(1.0)];
        if let Some(left) = &mut self.dying {
            *left -= frames;
            amp = amp.map(|a| a * (*left / FADE).max(0.0));
        }
        if fresh {
            self.amp = amp;
        }
        for ((out, x), (from, to)) in out.iter_mut().zip(&x).zip(self.amp.into_iter().zip(amp)) {
            let g = Glide::new(from, to, n);
            out[..n].iter_mut().zip(x).enumerate().for_each(|(i, (o, x))| *o += x * g.at(i));
        }
        self.amp = amp;
        self.live = sounding && self.dying.is_none_or(|left| left > 0.0);
    }

    /// Adds one copy of the note to `x`: both sides when they differ, else the left alone.
    fn copy(
        p: &Patch,
        copy: &mut [Turning; OPS],
        play: &[Option<Play<'_>>; OPS],
        pitch: f32,
        gain: [f32; 2],
        x: &mut Pair,
        n: usize,
    ) {
        let mut all = [[0.0; TICK + 1]; OPS];
        for run in p.runs() {
            if let [o] = *run {
                if let Some(k) = &play[o] {
                    copy[o].play(k, pitch, o, &mut all, n);
                }
                continue;
            }
            run.iter().for_each(|&o| all[o][0] = copy[o].given);
            for i in 0..n {
                for &o in run {
                    if let Some(k) = &play[o] {
                        copy[o].one(k, pitch, o, &mut all, i);
                    }
                }
            }
        }
        for &o in p.order() {
            copy[o].given = all[o][n];
            let Some(k) = play[o].as_ref().filter(|k| k.out.iter().any(Glide::moves)) else { continue };
            for (c, x) in x.iter_mut().enumerate().take(if p.wide { 2 } else { 1 }) {
                let (y, out, gain) = (&all[o][1..=n], k.out[c], gain[c]);
                x[..n].iter_mut().zip(y).enumerate().for_each(|(i, (x, y))| *x += y * out.at(i) * gain);
            }
        }
    }

    /// The level of operator `o` once its envelope has moved on by `frames` of its own.
    fn level(&mut self, p: &Patch, o: usize, sway: f32, frames: f32) -> f32 {
        let (k, op) = (&p.op[o], &mut self.op[o]);
        let env = op.env.run(&k.env, frames);
        op.age += frames;
        let since = op.age - (k.env.delay + k.env.attack + k.env.decay);
        if k.fade > 0.0 && self.held && since > 0.0 {
            op.faded += since.min(frames) * k.fade;
        }
        let hit = 1.0 - k.velocity + k.velocity * self.velocity.max(self.pressure);
        // Up to 12 dB an octave, and no more than twice as loud.
        let scaled = if k.key == 0.0 { 1.0 } else { fast_db_to_gain(k.key * (self.pitch - 60.0)).min(2.0) };
        // A sway of one goes from silence to all of it and back.
        let swayed = 1.0 - k.sway.abs() * 0.5 * (1.0 - sway * k.sway.signum());
        env * (-op.faded).exp() * hit * scaled * swayed
    }

    /// Whether operator `o` is still to be heard from.
    fn goes_on(&self, p: &Patch, o: usize) -> bool {
        let (k, op) = (&p.op[o], &self.op[o]);
        let falling = op.age > k.env.delay + k.env.attack + k.env.decay || !self.held;
        !op.env.is_idle() && !(falling && op.env.level * (-op.faded).exp() < NOTHING)
    }

    /// Where the two LFOs stand, -1 to 1.
    fn sway(&mut self, g: &Shared<'_>, frames: f32) -> [f32; 2] {
        let mut out = [0.0; 2];
        for (i, l) in g.patch.lfo.iter().enumerate().filter(|x| x.1.used) {
            let hz = if l.beats > 0.0 { g.bpm / 60.0 / l.beats } else { l.rate.exp2() };
            self.turns[i] += f64::from(hz * frames / g.rate);
            let rise = if l.rise > 0.0 { (self.age / l.rise).min(1.0) } else { 1.0 };
            out[i] = lfo(l.shape, self.turns[i], self.seed ^ (i as u32 * 7919), &[0.0; 16]) * rise;
        }
        out
    }
}
