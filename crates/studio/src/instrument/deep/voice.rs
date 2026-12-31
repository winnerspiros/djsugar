//! One note of the deep synth: its oscillators, filters, envelopes and LFOs, a tick at a time.

use super::TICK;
use super::filter::{Filter, Knobs, Pair};
use super::modulate::{Envelope, dice, lfo};
use super::osc::{Osc, Ready, Stack, Tone};
use super::patch::{ENVS, FILTERS, LFOS, MACROS, OSCS, Patch, SOURCES, source, target};
use crate::dsp::{Noise, coef, key_to_hz};
use crate::instrument::wavetable::Table;

/// Frames a voice taken for a new note fades in.
const FADE: f32 = 96.0;

/// What all voices of a tick share.
#[derive(Clone, Copy, Debug)]
pub struct Shared<'a> {
    pub patch: &'a Patch,
    pub tables: [&'a Table; OSCS],
    pub basic: &'a Table,
    pub rate: f32,
    pub bpm: f32,
    /// The free-running LFOs' turns at the tick's end.
    pub turns: [f64; LFOS],
}

/// The oscillators that run, worked out for a tick, and how far each pushes each (`[to][from]`) at its end.
type Tick<'a> = [Option<Ready<'a>>; OSCS];
type Pushes = [[f32; OSCS]; OSCS];

/// What a tick adds up into: the two filters' inputs and what passes them by.
struct Buses {
    x: [Pair; 3],
    used: [bool; 3],
    wide: [bool; 3],
}

impl Buses {
    /// Adds the left of `from` (or both sides) to where `route` leads, gliding from gains `g0` to `g1`.
    fn add(&mut self, route: u8, from: &Pair, both: bool, wide: bool, n: usize, (g0, g1): ([f32; 2], [f32; 2])) {
        let to: &[usize] = match route {
            0 => &[0],
            1 => &[1],
            2 => &[0, 1],
            _ => &[2],
        };
        for &b in to {
            self.used[b] = true;
            if wide && !self.wide[b] {
                let [l, r] = &mut self.x[b];
                r[..n].copy_from_slice(&l[..n]);
                self.wide[b] = true;
            }
            let sides = if self.wide[b] { 2 } else { 1 };
            for (c, out) in self.x[b][..sides].iter_mut().enumerate() {
                let from = &from[if both { c } else { 0 }];
                let step = (g1[c] - g0[c]) / n as f32;
                for (i, (o, x)) in out[..n].iter_mut().zip(from).enumerate() {
                    *o += x * (g0[c] + step * (i + 1) as f32);
                }
            }
        }
    }

    /// Makes both sides of a bus real.
    fn widen(&mut self, b: usize, n: usize) {
        if !self.wide[b] {
            let [l, r] = &mut self.x[b];
            r[..n].copy_from_slice(&l[..n]);
            self.wide[b] = true;
        }
    }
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
    /// Joined on to the note before and not heard since: its own bend is glided to from the pitch heard.
    pub joined: bool,
    seed: u32,
    /// 1 for every other note, else 0.
    other: f32,
    /// Frames left of the fade of a voice that was taken.
    dying: Option<f32>,
    /// Gains start where they stand, not from the last note's.
    fresh: bool,
    age: f32,
    env: [Envelope; ENVS],
    turns: [f64; LFOS],
    /// What the matrix adds to each target.
    moved: [f32; target::COUNT],
    osc: [Osc; OSCS],
    /// Each oscillator's last frame, for those that take it in before it has run.
    last: [f32; OSCS],
    level: [[f32; 2]; OSCS],
    fm: [[f32; OSCS]; OSCS],
    sub: Osc,
    sub_level: f32,
    noise: Noise,
    noise_low: f32,
    noise_level: f32,
    filter: [Filter; FILTERS],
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
            joined: false,
            seed: 0,
            other: 0.0,
            dying: None,
            fresh: true,
            age: 0.0,
            env: [Envelope::default(); ENVS],
            turns: [0.0; LFOS],
            moved: [0.0; target::COUNT],
            osc: [Osc::new(); OSCS],
            last: [0.0; OSCS],
            level: [[0.0; 2]; OSCS],
            fm: [[0.0; OSCS]; OSCS],
            sub: Osc::new(),
            sub_level: 0.0,
            noise: Noise::default(),
            noise_low: 0.0,
            noise_level: 0.0,
            filter: std::array::from_fn(|_| Filter::new()),
            amp: [0.0; 2],
        }
    }

    pub fn is_idle(&self) -> bool {
        self.env[0].is_idle()
    }

    /// Sounding and not on its way out for another note.
    pub fn is_live(&self) -> bool {
        !self.is_idle() && self.dying.is_none()
    }

    /// Starts note number `count`, sliding from `from` when given.
    pub fn start(&mut self, p: &Patch, key: u8, velocity: f32, count: u64, from: Option<f32>) {
        (self.key, self.held, self.started, self.velocity) = (key, true, count, velocity);
        self.to = f32::from(key);
        self.pitch = from.unwrap_or(self.to);
        (self.pan, self.bend, self.pressure, self.slide, self.joined) = (0.0, 0.0, 0.0, 0.0, false);
        self.seed = (count as u32).wrapping_mul(97);
        self.other = (count % 2) as f32;
        (self.dying, self.fresh, self.age) = (None, true, 0.0);
        self.env = [Envelope::default(); ENVS];
        self.turns = [0.0; LFOS];
        self.last = [0.0; OSCS];
        let mut draw = self.seed;
        for (o, k) in self.osc.iter_mut().zip(&p.osc) {
            o.reset(k.phase, || {
                draw = draw.wrapping_add(1);
                k.random * dice(draw)
            });
        }
        self.sub.reset(0.0, || 0.0);
        self.filter.iter_mut().for_each(Filter::reset);
        self.amp = [0.0; 2];
        self.gate();
    }

    /// Starts the envelopes from wherever they stand.
    pub fn gate(&mut self) {
        self.env.iter_mut().for_each(Envelope::start);
    }

    /// Its release goes `1 + by` times as fast.
    pub fn hurry(&mut self, by: f32) {
        self.env.iter_mut().for_each(|e| e.hurry = by);
    }

    pub fn release(&mut self) {
        self.held = false;
        self.env.iter_mut().for_each(Envelope::release);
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
            self.pitch =
                if p.glide < 1.0 { self.to } else { self.to + (self.pitch - self.to) * (-frames / p.glide).exp() };
            if (self.pitch - self.to).abs() < 1e-3 {
                self.pitch = self.to;
            }
        }
        let env: [f32; ENVS] =
            std::array::from_fn(|i| if p.env_used[i] { self.env[i].run(&p.env[i], frames) } else { 0.0 });
        let wander = if p.drift > 0.0 { self.wander(g.rate) * p.drift } else { 0.0 };
        if p.row_count > 0 {
            self.matrix(g, &env, wander, frames);
        } else {
            self.moved = [0.0; target::COUNT];
        }
        let m = self.moved;
        self.joined = false;
        let key = self.pitch + self.bend + p.tune + wander * 0.25 + m[target::PITCH];

        let mut buses = Buses { x: [[[0.0; TICK]; 2]; 3], used: [false; 3], wide: [false; 3] };
        self.oscillators(g, key, n, &mut buses);
        self.sub_and_noise(g, key, n, &mut buses);
        self.fresh = false;

        let open = if p.slide_used { 0.0 } else { self.slide * 36.0 };
        for f in 0..FILTERS {
            if f == 1 && p.series && buses.used[0] {
                let (from, wide) = (buses.x[0], buses.wide[0]);
                buses.used[0] = false;
                buses.add(1, &from, wide, wide, n, ([1.0; 2], [1.0; 2]));
            }
            if p.filter[f].kind == 0 || !buses.used[f] {
                continue;
            }
            let [cutoff, track, sweep] = p.cutoff[f];
            let t = &m[target::FILTER + f * 3..][..3];
            let cut = cutoff + track * (key - 60.0) + env[1] * sweep + t[0] + wander + if f == 0 { open } else { 0.0 };
            let k = Knobs {
                hz: key_to_hz(cut.clamp(0.0, 140.0)),
                res: p.filter[f].res + t[1],
                drive: (p.filter[f].drive + t[2]).clamp(0.0, 1.0),
                ..p.filter[f]
            };
            let wide = buses.wide[f];
            self.filter[f].run(&k, &mut buses.x[f], n, wide, g.rate);
        }

        let pressed = if p.pressure_used { self.velocity } else { self.velocity.max(self.pressure) };
        let mut level = env[0] * (1.0 - p.velocity + p.velocity * pressed) * (1.0 + m[target::VOLUME]).max(0.0);
        if let Some(left) = &mut self.dying {
            *left -= frames;
            level *= (*left / FADE).max(0.0);
        }
        let pan = (self.pan + m[target::PAN]).clamp(-1.0, 1.0);
        let amp = [level * (1.0 - pan).min(1.0), level * (1.0 + pan).min(1.0)];
        for b in 0..3 {
            if !buses.used[b] {
                continue;
            }
            buses.widen(b, n);
            for (c, out) in out.iter_mut().enumerate() {
                let step = (amp[c] - self.amp[c]) / frames;
                for (i, (o, x)) in out[..n].iter_mut().zip(&buses.x[b][c]).enumerate() {
                    *o += x * (self.amp[c] + step * (i + 1) as f32);
                }
            }
        }
        self.amp = amp;
        if self.dying.is_some_and(|left| left <= 0.0) {
            self.env[0] = Envelope::default();
        }
    }

    /// A slow drift of this voice's own, -1 to 1.
    fn wander(&self, rate: f32) -> f32 {
        let own = dice(self.seed ^ 0xD71F) * 2.0 - 1.0;
        let slow = lfo(6, f64::from(self.age / rate * 0.7), self.seed, &[0.0; 16]);
        0.6 * own + 0.4 * slow
    }

    /// Reads the sources and adds up what each target is moved by.
    fn matrix(&mut self, g: &Shared<'_>, env: &[f32; ENVS], wander: f32, frames: f32) {
        let p = g.patch;
        let mut s = [0.0; SOURCES.len()];
        s[source::ENV..source::ENV + ENVS].copy_from_slice(env);
        for (i, l) in p.lfo.iter().enumerate().filter(|(_, l)| l.used) {
            let (mut turns, seed) = if l.mode == 0 {
                (g.turns[i], i as u32 * 7919)
            } else {
                let hz = if l.beats > 0.0 { g.bpm / 60.0 / l.beats } else { l.rate.exp2() };
                self.turns[i] += f64::from(hz * self.moved[target::LFO_RATE + i].exp2() * frames / g.rate);
                (self.turns[i], self.seed ^ (i as u32 * 7919))
            };
            if l.mode == 2 {
                turns = turns.min(0.999_999);
            }
            let rise = if l.rise > 0.0 { (self.age / l.rise).min(1.0) } else { 1.0 };
            s[source::LFO + i] = lfo(l.shape, turns + f64::from(l.phase), seed, &p.steps) * rise;
        }
        s[source::VELOCITY] = self.velocity;
        s[source::KEY] = ((self.pitch - 60.0) / 60.0).clamp(-1.0, 1.0);
        s[source::RANDOM] = dice(self.seed ^ 0x51ED) * 2.0 - 1.0;
        s[source::OTHER] = self.other;
        s[source::PRESSURE] = self.pressure;
        s[source::SLIDE] = self.slide;
        s[source::BEND] = (self.bend / 12.0).clamp(-1.0, 1.0);
        s[source::MACRO..source::MACRO + MACROS].copy_from_slice(&p.macros);
        s[source::DRIFT] = wander;
        s[source::ALWAYS] = 1.0;
        self.moved = [0.0; target::COUNT];
        for r in &p.rows[..p.row_count] {
            self.moved[r.target] += s[r.source] * s[r.by] * r.amount;
        }
    }

    fn oscillators(&mut self, g: &Shared<'_>, key: f32, n: usize, buses: &mut Buses) {
        let p = g.patch;
        let m = self.moved;
        let of = |o: usize, t: usize| m[target::OSC + o * target::PER_OSC + t];
        // How far each pushes each at the tick's end; the last tick's end is where it starts.
        let mut push = [[0.0; OSCS]; OSCS];
        let mut ready = [None; OSCS];
        for &o in p.order() {
            let k = &p.osc[o];
            let more = 1.0 + of(o, target::OSC_FM);
            for (f, push) in push[o].iter_mut().enumerate().filter(|(f, _)| p.wired[o][*f]) {
                *push = ((p.fm[o][f] + m[target::FM + o * OSCS + f]) * more).max(0.0);
            }
            let hz = key_to_hz(key + k.pitch + of(o, target::OSC_PITCH)) * k.ratio;
            let tone = Tone {
                table: g.tables[o],
                position: k.position + of(o, target::OSC_POSITION),
                scatter: k.scatter,
                hz: hz.clamp(0.0, g.rate * 0.45),
                detune: if k.stack.count > 1 { (k.detune + of(o, target::OSC_DETUNE)).max(0.0) } else { 0.0 },
                warp: k.warp,
                bend: (k.bend + of(o, target::OSC_WARP)).clamp(0.0, 1.0),
                reach: push[o].iter().sum::<f32>() * 3.0,
                back: push[o][o] * 0.5,
            };
            ready[o] = Some(self.osc[o].ready(&tone, &k.stack, n, g.rate));
        }
        if self.fresh {
            self.fm = push;
        }
        let mut sound = [[[0.0; TICK]; 2]; OSCS];
        if p.ring {
            self.round(p, &ready, &push, &mut sound, n);
        } else {
            self.block(p, &ready, &push, &mut sound, n);
        }
        self.fm = push;
        for &o in p.order() {
            let k = &p.osc[o];
            let level = (k.level + of(o, target::OSC_LEVEL)).clamp(0.0, 1.5);
            let pan = (k.pan + of(o, target::OSC_PAN)).clamp(-1.0, 1.0);
            let to = [level * (1.0 - pan).min(1.0), level * (1.0 + pan).min(1.0)];
            let from = if self.fresh { to } else { self.level[o] };
            self.level[o] = to;
            if from != [0.0; 2] || to != [0.0; 2] {
                buses.add(k.route, &sound[o], k.stack.wide, k.wide, n, (from, to));
            }
        }
    }

    /// Each oscillator for the whole tick, after those it takes in.
    fn block(&mut self, p: &Patch, ready: &Tick<'_>, push: &Pushes, sound: &mut [Pair; OSCS], n: usize) {
        // What each gives the others: the mean of its sides.
        let mut given = [[0.0; TICK]; OSCS];
        for &o in p.order() {
            let (Some(r), k) = (&ready[o], &p.osc[o]) else { continue };
            let mut pushed = [0.0; TICK];
            let mut any = false;
            for f in (0..OSCS).filter(|&f| f != o && p.wired[o][f]) {
                any = true;
                let (from, step) = (self.fm[o][f], (push[o][f] - self.fm[o][f]) / n as f32);
                for (i, (x, y)) in pushed[..n].iter_mut().zip(&given[f]).enumerate() {
                    *x += y * (from + step * (i + 1) as i32 as f32);
                }
            }
            let x = &mut sound[o];
            self.osc[o].run(r, &k.stack, any.then_some(&pushed), x, n);
            if k.ring > 0.0 {
                for x in &mut x[..if k.stack.wide { 2 } else { 1 }] {
                    for (x, y) in x[..n].iter_mut().zip(&given[Patch::ringer(o)]) {
                        *x *= 1.0 - k.ring + k.ring * y * 1.4;
                    }
                }
            }
            if k.heard {
                let [l, r] = &*x;
                if k.stack.wide {
                    given[o].iter_mut().zip(l).zip(r).for_each(|((g, l), r)| *g = (l + r) * 0.5);
                } else {
                    given[o] = *l;
                }
            }
        }
    }

    /// The same a frame at a time, for oscillators that push each other in a ring: each takes in the last frame of
    /// those that have not run yet.
    fn round(&mut self, p: &Patch, ready: &Tick<'_>, push: &Pushes, sound: &mut [Pair; OSCS], n: usize) {
        let part = 1.0 / n as f32;
        for i in 0..n {
            let way = (i + 1) as f32 * part;
            for &o in p.order() {
                let (Some(r), k) = (&ready[o], &p.osc[o]) else { continue };
                let mut pushed = 0.0;
                for f in (0..OSCS).filter(|&f| f != o && p.wired[o][f]) {
                    pushed += self.last[f] * (self.fm[o][f] + (push[o][f] - self.fm[o][f]) * way);
                }
                let ring = 1.0 - k.ring + k.ring * self.last[Patch::ringer(o)] * 1.4;
                let y = self.osc[o].one(r, &k.stack, pushed, i).map(|y| y * ring);
                (sound[o][0][i], sound[o][1][i]) = (y[0], y[1]);
                self.last[o] = (y[0] + y[1]) * 0.5;
            }
        }
    }

    fn sub_and_noise(&mut self, g: &Shared<'_>, key: f32, n: usize, buses: &mut Buses) {
        let p = g.patch;
        let glide = |last: &mut f32, to: f32| {
            let from = if self.fresh { to } else { *last };
            *last = to;
            (from > 0.0 || to > 0.0).then_some(([from; 2], [to; 2]))
        };
        let [shape, down, level] = p.sub;
        if let Some(gains) = glide(&mut self.sub_level, (level + self.moved[target::SUB]).max(0.0)) {
            let tone = Tone {
                table: g.basic,
                position: shape,
                scatter: 0.0,
                hz: key_to_hz(key + down).min(g.rate * 0.45),
                detune: 0.0,
                warp: 0,
                bend: 0.0,
                reach: 0.0,
                back: 0.0,
            };
            let mut x: Pair = [[0.0; TICK]; 2];
            let one = Stack::new(1, 1.0, 0.0);
            let ready = self.sub.ready(&tone, &one, n, g.rate);
            self.sub.run(&ready, &one, None, &mut x, n);
            buses.add(p.sub_route, &x, false, false, n, gains);
        }
        let [colour, level] = p.noise;
        if let Some(gains) = glide(&mut self.noise_level, (level + self.moved[target::NOISE]).max(0.0)) {
            // Dark takes in more of the lows alone, bright more of what is above them.
            let dark = coef(0.35, g.rate);
            let (low, all) = if colour < 0.0 { (-colour * 3.0, 1.0 + colour) } else { (-colour, 1.0) };
            let mut x: Pair = [[0.0; TICK]; 2];
            for x in &mut x[0][..n] {
                let w = self.noise.white();
                self.noise_low = w + (self.noise_low - w) * dark;
                *x = w * all + self.noise_low * low;
            }
            buses.add(p.noise_route, &x, false, false, n, gains);
        }
    }
}
