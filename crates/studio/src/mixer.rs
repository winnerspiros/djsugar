//! One mixer strip as the audio thread runs it: its insert slots, the fader with pan, width, polarity and side swap,
//! its sends and its levels. [`crate::graph`] joins strips and runs them.

use std::ops::Range;

use crate::dsp::{db_to_gain, pan_gains};
use crate::fx::{Block, Effect, EffectKind, EffectSpec, KeyTap, MOST, Transport};
use crate::param::{
    INSERT_MIX, INSERT_ON, STRIP_FLIP, STRIP_FX, STRIP_GAIN, STRIP_MUTE, STRIP_PAN, STRIP_SEND, STRIP_SWAP, STRIP_TRIM,
    STRIP_WIDTH,
};
use crate::project::{Output, Project, Strip};

/// Frames the graph runs at a time; automation and live notes take effect on these steps.
pub const SUB: usize = 64;

/// How long an RMS level looks back, in seconds.
const RMS_TIME: f32 = 0.3;

#[derive(Debug)]
pub(crate) struct Stereo {
    pub(crate) l: Vec<f32>,
    pub(crate) r: Vec<f32>,
}

impl Stereo {
    pub(crate) fn new() -> Self {
        Self { l: vec![0.0; SUB], r: vec![0.0; SUB] }
    }

    pub(crate) fn clear(&mut self, n: usize) {
        self.l[..n].fill(0.0);
        self.r[..n].fill(0.0);
    }

    pub(crate) fn add(&mut self, from: &Stereo, n: usize, gl: f32, gr: f32) {
        for i in 0..n {
            self.l[i] += from.l[i] * gl;
            self.r[i] += from.r[i] * gr;
        }
    }
}

/// Holds sound back by a set number of frames.
#[derive(Debug, Default)]
pub(crate) struct Late {
    l: Vec<f32>,
    r: Vec<f32>,
    at: usize,
}

impl Late {
    pub(crate) fn new(frames: usize) -> Self {
        Self { l: vec![0.0; frames], r: vec![0.0; frames], at: 0 }
    }

    pub(crate) fn frames(&self) -> usize {
        self.l.len()
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub(crate) fn clear(&mut self) {
        self.l.fill(0.0);
        self.r.fill(0.0);
    }

    /// Trades the newest frames for the ones that are due.
    pub(crate) fn run(&mut self, mut left: &mut [f32], mut right: &mut [f32]) {
        while !left.is_empty() && !self.l.is_empty() {
            let n = left.len().min(self.l.len() - self.at);
            let (l, r);
            (l, left) = left.split_at_mut(n);
            (r, right) = right.split_at_mut(n);
            self.l[self.at..self.at + n].swap_with_slice(l);
            self.r[self.at..self.at + n].swap_with_slice(r);
            self.at = (self.at + n) % self.l.len();
        }
    }
}

/// What keys an insert: a place among the tracks and where on it to listen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    pub(crate) from: usize,
    pub(crate) tap: KeyTap,
}

/// One slot: an effect with its switch and mix. The sound going in is held back as long as the effect holds its own,
/// so the two blend in time and switching never shifts the strip.
#[derive(Debug)]
pub(crate) struct Insert {
    pub(crate) key: Option<Key>,
    fx: Box<dyn Effect>,
    kind: EffectKind,
    /// The effect's knobs; a plugin's own are followed by [`crate::plugin`].
    values: Vec<f32>,
    on: bool,
    mix: f32,
    delta: bool,
    /// How loud the effect and the untouched sound are now; they move over a step.
    heard: (f32, f32),
    /// Passed by since it last ran, so what it still held is old.
    stale: bool,
    late: Late,
}

impl Insert {
    /// `place` is the strip's id and the slot.
    fn new(f: &EffectSpec, place: (u16, u8), key: Option<Key>, setup: &crate::Setup) -> Self {
        let fx = f.build(setup.sample_rate).unwrap_or_else(|| plugin_effect(place, setup));
        let mut i = Self {
            key,
            late: Late::new(fx.latency()),
            fx,
            kind: f.kind.clone(),
            values: if matches!(f.kind, EffectKind::Plugin(_)) {
                Vec::new()
            } else {
                (0..f.descs().len()).map(|i| f.value(i)).collect()
            },
            on: !f.bypass,
            mix: f.mix,
            delta: f.delta,
            heard: (0.0, 1.0),
            stale: false,
        };
        i.heard = i.levels(true);
        i
    }

    /// The levels of the effect and the untouched sound it is set to.
    fn levels(&self, fx_on: bool) -> (f32, f32) {
        match (self.on && fx_on, self.delta) {
            (false, _) => (0.0, 1.0),
            (true, false) => (self.mix, 1.0 - self.mix),
            (true, true) => (self.mix, -self.mix),
        }
    }

    fn set(&mut self, index: u8, v: f32) {
        match index {
            INSERT_MIX => self.mix = v.clamp(0.0, 1.0),
            INSERT_ON => self.on = v >= 0.5,
            i => {
                if let Some(kept) = self.values.get_mut(usize::from(i)) {
                    *kept = v;
                }
                self.fx.set(usize::from(i), v);
            }
        }
    }

    fn run(&mut self, b: Block<'_>, dry: &mut Stereo, fx_on: bool) {
        let to = self.levels(fx_on);
        let from = std::mem::replace(&mut self.heard, to);
        if from == to && to == (0.0, 1.0) {
            self.late.run(b.left, b.right);
            self.stale = true;
            return;
        }
        if std::mem::take(&mut self.stale) {
            self.fx.reset();
        }
        let n = b.left.len();
        let alone = from == to && to == (1.0, 0.0);
        if alone && self.late.frames() == 0 {
            self.fx.process(b);
            return;
        }
        let (l, r) = (&mut dry.l[..n], &mut dry.r[..n]);
        l.copy_from_slice(b.left);
        r.copy_from_slice(b.right);
        self.late.run(l, r);
        let Block { left, right, key, transport } = b;
        self.fx.process(Block { left: &mut *left, right: &mut *right, key, transport });
        if alone {
            return;
        }
        let step = 1.0 / n as f32;
        for (i, ((x, y), (l, r))) in left.iter_mut().zip(right).zip(l.iter().zip(r.iter())).enumerate() {
            let t = (i + 1) as f32 * step;
            let wet = from.0 + (to.0 - from.0) * t;
            let plain = from.1 + (to.1 - from.1) * t;
            *x = *x * wet + l * plain;
            *y = *y * wet + r * plain;
        }
    }

    /// Goes on from `old`, the same effect before an edit: its echoes, envelopes and levels carry over. The knobs
    /// that differ move to this one's places.
    fn adopt(&mut self, old: &mut Insert) {
        if self.late.frames() != old.late.frames() {
            // A plugin that has loaded since: the graph now makes up for its delay.
            return;
        }
        std::mem::swap(&mut self.fx, &mut old.fx);
        std::mem::swap(&mut self.late, &mut old.late);
        for (i, (v, was)) in self.values.iter().zip(&old.values).enumerate() {
            if v != was {
                self.fx.set(i, *v);
            }
        }
        self.heard = old.heard;
        self.stale = old.stale;
    }
}

/// Leaves the sound as it is: what a plugin's slot does on a phone.
#[derive(Debug)]
struct Through;

impl Effect for Through {
    fn set(&mut self, _: usize, _: f32) {}

    fn process(&mut self, _: Block<'_>) {}

    fn tail(&self) -> usize {
        0
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn plugin_effect(place: (u16, u8), setup: &crate::Setup) -> Box<dyn Effect> {
    let place = crate::plugin::Place { strip: place.0, slot: crate::param::Slot::Insert(place.1) };
    setup.plugins.hosted(place).map_or_else(|| Box::new(Through) as Box<dyn Effect>, |h| Box::new(h))
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn plugin_effect(_: (u16, u8), _: &crate::Setup) -> Box<dyn Effect> {
    Box::new(Through)
}

#[derive(Debug)]
pub(crate) struct SendNode {
    pub(crate) bus: usize,
    pub(crate) level: f32,
    pub(crate) pre: bool,
}

/// A strip's level after its fader, by side: the loudest sample since it was last taken, and the RMS over 300 ms.
/// Full scale is 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Level {
    pub peak: [f32; 2],
    pub rms: [f32; 2],
}

#[derive(Debug, Default)]
struct Levels {
    peak: [f32; 2],
    /// Mean squares, and how much of them each new frame replaces.
    square: [f32; 2],
    pace: f32,
}

impl Levels {
    fn take(&mut self, side: usize, x: &[f32]) {
        let mut top = [0.0f32; 8];
        let mut sum = [0.0f32; 8];
        let (chunks, rest) = x.as_chunks::<8>();
        for v in rest {
            top[0] = top[0].max(v.abs());
            sum[0] += v * v;
        }
        for c in chunks {
            for ((t, s), v) in top.iter_mut().zip(&mut sum).zip(c) {
                let a = v.abs();
                *t = if a > *t { a } else { *t };
                *s += v * v;
            }
        }
        self.peak[side] = top.iter().fold(self.peak[side], |m, v| m.max(*v));
        self.settle(side, sum.iter().sum(), x.len());
    }

    fn settle(&mut self, side: usize, sum: f32, frames: usize) {
        let share = (self.pace * frames as f32).min(1.0);
        self.square[side] += share * (sum / frames.max(1) as f32 - self.square[side]);
    }
}

/// What goes to the left and the right out of the left and the right in.
type Matrix = [f32; 4];

#[derive(Debug)]
pub(crate) struct StripNode {
    pub(crate) id: u16,
    pub(crate) solo: bool,
    pub(crate) inserts: Vec<Insert>,
    pub(crate) sends: Vec<SendNode>,
    /// A bus index, or the master.
    pub(crate) output: Option<usize>,
    pub(crate) buf: Stereo,
    trim: f32,
    gain: f32,
    pan: f32,
    width: f32,
    flip: bool,
    swap: bool,
    mute: bool,
    fx_on: bool,
    /// The fader, pan, width, polarity and swap in one.
    matrix: Matrix,
    heard: Matrix,
    heard_trim: f32,
    levels: Levels,
    dry: Stereo,
}

/// A fader's gain; its lowest place is silence.
pub(crate) fn fader_gain(db: f32) -> f32 {
    if db <= -60.0 { 0.0 } else { db_to_gain(db) }
}

pub(crate) fn build_strip(s: &Strip, id: u16, p: &Project, setup: &crate::Setup, own_bus: Option<usize>) -> StripNode {
    let bus_index = |b: u16| p.buses.iter().position(|x| x.id == b);
    // A bus feeds only later buses, so the graph has no loops.
    let later = |i: usize| own_bus.is_none_or(|o| i > o);
    let key = |f: &EffectSpec| {
        let from = p.tracks.iter().position(|t| Some(t.id) == f.sidechain)?;
        Some(Key { from, tap: f.key_tap })
    };
    let inserts = s.inserts.iter().enumerate().map(|(n, f)| Insert::new(f, (id, n as u8), key(f), setup)).collect();
    let sends = s
        .sends
        .iter()
        .filter_map(|x| bus_index(x.bus).filter(|&i| later(i)).map(|bus| (bus, x)))
        .map(|(bus, x)| SendNode { bus, level: fader_gain(x.level_db), pre: x.pre_fader })
        .collect();
    let output = match s.output {
        Output::Master | Output::None => None,
        Output::Bus(b) => bus_index(b).filter(|&i| later(i)),
    };
    let trim = db_to_gain(s.trim_db);
    let mut strip = StripNode {
        id,
        solo: s.solo,
        inserts,
        sends,
        output,
        buf: Stereo::new(),
        trim,
        gain: fader_gain(s.gain_db),
        pan: s.pan,
        width: s.width,
        flip: s.flip,
        swap: s.swap,
        mute: s.mute,
        fx_on: !s.fx_off,
        matrix: [0.0; 4],
        heard: [0.0; 4],
        heard_trim: trim,
        levels: Levels { pace: 1.0 / (RMS_TIME * setup.sample_rate), ..Levels::default() },
        dry: Stereo { l: vec![0.0; MOST], r: vec![0.0; MOST] },
    };
    strip.place();
    strip.heard = if strip.mute { [0.0; 4] } else { strip.matrix };
    for i in &mut strip.inserts {
        i.heard = i.levels(strip.fx_on);
    }
    strip
}

impl StripNode {
    /// Works the fader's matrix out anew after one of its knobs moved.
    fn place(&mut self) {
        // Exactly 1 in the middle, so an untouched strip gives back what it got.
        let (pl, pr) = if self.pan == 0.0 {
            (1.0, 1.0)
        } else {
            let (l, r) = pan_gains(self.pan);
            (l * std::f32::consts::SQRT_2, r * std::f32::consts::SQRT_2)
        };
        let gain = self.gain * if self.flip { -1.0 } else { 1.0 };
        let (own, other) = ((1.0 + self.width) * 0.5, (1.0 - self.width) * 0.5);
        let (a, b) = if self.swap { (other, own) } else { (own, other) };
        self.matrix = [pl * gain * a, pl * gain * b, pr * gain * b, pr * gain * a];
    }

    /// Moves one of the strip's own knobs (the `STRIP_*` indices).
    pub(crate) fn set(&mut self, index: u8, v: f32) {
        match index {
            STRIP_GAIN => self.gain = fader_gain(v),
            STRIP_PAN => self.pan = v.clamp(-1.0, 1.0),
            STRIP_MUTE => self.mute = v >= 0.5,
            STRIP_WIDTH => self.width = v.clamp(0.0, 2.0),
            STRIP_TRIM => self.trim = db_to_gain(v),
            STRIP_FLIP => self.flip = v >= 0.5,
            STRIP_SWAP => self.swap = v >= 0.5,
            STRIP_FX => self.fx_on = v >= 0.5,
            n => {
                if let Some(s) = self.sends.get_mut(usize::from(n - STRIP_SEND)) {
                    s.level = fader_gain(v);
                }
                return;
            }
        }
        self.place();
    }

    /// Moves a knob of slot `slot`: its effect's, or the slot's own ([`INSERT_MIX`], [`INSERT_ON`]).
    pub(crate) fn set_insert(&mut self, slot: usize, index: u8, v: f32) {
        if let Some(i) = self.inserts.get_mut(slot) {
            i.set(index, v);
        }
    }

    /// The frames its inserts hold the sound back by, passed by or not; the same for the strip's life.
    #[allow(dead_code, reason = "the graph's delay compensation and sleep read it")]
    pub(crate) fn latency(&self) -> usize {
        self.key_latency(self.inserts.len())
    }

    /// The frames the slots before `slot` hold the sound back by.
    pub(crate) fn key_latency(&self, slot: usize) -> usize {
        self.inserts[..slot].iter().map(|i| i.late.frames()).sum()
    }

    /// The frames its inserts may sound on for once its input stops.
    #[allow(dead_code, reason = "the graph's delay compensation and sleep read it")]
    pub(crate) fn tail(&self) -> usize {
        let running = self.inserts.iter().filter(|i| i.on && self.fx_on);
        running.fold(self.latency(), |sum, i| sum.saturating_add(i.fx.tail()))
    }

    /// Runs the trim and the slots over `at` of the strip's buffer, at most [`MOST`] frames. `keys` gives the sound
    /// that keys a slot, over the same frames.
    pub(crate) fn run_inserts<'a>(
        &mut self,
        at: Range<usize>,
        keys: impl Fn(usize, Key) -> Option<(&'a [f32], &'a [f32])>,
        transport: Transport,
    ) {
        let (left, right) = (&mut self.buf.l[at.clone()], &mut self.buf.r[at]);
        if (self.trim, self.heard_trim) != (1.0, 1.0) {
            let from = std::mem::replace(&mut self.heard_trim, self.trim);
            let step = (self.trim - from) / left.len().max(1) as f32;
            for (i, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
                let g = from + step * (i + 1) as f32;
                *l *= g;
                *r *= g;
            }
        }
        for (slot, ins) in self.inserts.iter_mut().enumerate() {
            let key = ins.key.and_then(|k| keys(slot, k));
            ins.run(Block { left: &mut *left, right: &mut *right, key, transport }, &mut self.dry, self.fx_on);
        }
    }

    /// The fader with all it places, over `at` of the strip's buffer, moving across the step so changes don't click;
    /// `heard` false fades to silence. Then its levels are taken.
    pub(crate) fn fader(&mut self, at: Range<usize>, heard: bool) {
        let (left, right) = (&mut self.buf.l[at.clone()], &mut self.buf.r[at]);
        let to = if heard && !self.mute { self.matrix } else { [0.0; 4] };
        let from = std::mem::replace(&mut self.heard, to);
        if from == to && to == [0.0; 4] {
            left.fill(0.0);
            right.fill(0.0);
        } else if from == to && to[1] == 0.0 && to[2] == 0.0 {
            left.iter_mut().for_each(|l| *l *= to[0]);
            right.iter_mut().for_each(|r| *r *= to[3]);
        } else {
            let part = 1.0 / left.len().max(1) as f32;
            let step = [0, 1, 2, 3].map(|k| (to[k] - from[k]) * part);
            for (i, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
                let t = (i + 1) as f32;
                let (x, y) = (*l, *r);
                *l = x * (from[0] + step[0] * t) + y * (from[1] + step[1] * t);
                *r = x * (from[2] + step[2] * t) + y * (from[3] + step[3] * t);
            }
        }
        self.levels.take(0, left);
        self.levels.take(1, right);
    }

    /// Lets the levels fall over `frames` the strip slept through.
    #[allow(dead_code, reason = "the graph's sleep calls it")]
    pub(crate) fn rest(&mut self, frames: usize) {
        self.levels.settle(0, 0.0, frames);
        self.levels.settle(1, 0.0, frames);
    }

    /// Its level since the last call.
    pub(crate) fn take_level(&mut self) -> Level {
        let peak = std::mem::take(&mut self.levels.peak);
        Level { peak, rms: self.levels.square.map(|s| s.max(0.0).sqrt()) }
    }

    /// What each slot turns the sound down by now, in dB (0 or less), and the note it hears (0 for none).
    pub(crate) fn readings(&self) -> impl Iterator<Item = (f32, f32)> + '_ {
        self.inserts.iter().map(|i| {
            let on = i.on && self.fx_on;
            if on { (i.fx.reduction(), i.fx.pitch()) } else { (0.0, 0.0) }
        })
    }

    /// Goes on from `old`, this strip before an edit: the same effects keep sounding, matched by kind and order, and
    /// the fader moves from where it was. Trades boxes only, so it neither allocates nor frees.
    pub(crate) fn adopt(&mut self, old: &mut StripNode) {
        for i in 0..self.inserts.len() {
            let nth = self.inserts[..i].iter().filter(|x| x.kind == self.inserts[i].kind).count();
            let new = &mut self.inserts[i];
            let mut same = old.inserts.iter_mut().filter(|x| x.kind == new.kind);
            if let Some(o) = same.nth(nth) {
                new.adopt(o);
            }
        }
        self.heard = old.heard;
        self.heard_trim = old.heard_trim;
        std::mem::swap(&mut self.levels, &mut old.levels);
    }
}

/// Sends, fader and output into `buses`, which hold the buses from index `first` on (a bus feeds only later ones).
pub(crate) fn route(
    s: &mut StripNode,
    n: usize,
    heard: bool,
    (buses, first): (&mut [Stereo], usize),
    master: &mut Stereo,
) {
    for x in s.sends.iter().filter(|x| x.pre) {
        buses[x.bus - first].add(&s.buf, n, x.level, x.level);
    }
    s.fader(0..n, heard);
    for x in s.sends.iter().filter(|x| !x.pre) {
        buses[x.bus - first].add(&s.buf, n, x.level, x.level);
    }
    match s.output {
        Some(b) => buses[b - first].add(&s.buf, n, 1.0, 1.0),
        None => master.add(&s.buf, n, 1.0, 1.0),
    }
}

/// Whether strip `from` may feed strip `to` (an output, a send or a sidechain) without its sound coming back to it.
/// Ids as in the project, 0 the master.
pub fn can_route(p: &Project, from: u16, to: u16) -> bool {
    if from == 0 || p.strip(from).is_none() || p.strip(to).is_none() {
        return false;
    }
    let mut seen = vec![to];
    let mut next = 0;
    while let Some(&at) = seen.get(next) {
        if at == from {
            return false;
        }
        for id in feeds(p, at) {
            if !seen.contains(&id) {
                seen.push(id);
            }
        }
        next += 1;
    }
    true
}

/// The strips `id` feeds: by its output, its sends, and the sidechains that must wait for it.
fn feeds(p: &Project, id: u16) -> Vec<u16> {
    let Some(s) = p.strip(id).filter(|_| id != 0) else { return Vec::new() };
    let mut out: Vec<u16> = s.sends.iter().map(|x| x.bus).collect();
    match s.output {
        Output::Master => out.push(0),
        Output::Bus(b) => out.push(b),
        Output::None => {}
    }
    // Before its effects a track's sound is there at once, whatever the order.
    let waits = |f: &EffectSpec| f.sidechain == Some(id) && (f.key_tap != KeyTap::PreFx || p.track(id).is_none());
    let strips = p.tracks.iter().map(|t| (t.id, &t.strip)).chain(p.buses.iter().map(|b| (b.id, &b.strip)));
    out.extend(strips.chain([(0, &p.master)]).filter(|(_, s)| s.inserts.iter().any(waits)).map(|(id, _)| id));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{Send, TrackSource};
    use crate::rt_guard::assert_no_alloc;
    use crate::{Bank, Clip, Command, PPQ, Sample, Setup, connect};

    const RATE: f32 = 48_000.0;

    fn strip(s: &Strip) -> StripNode {
        build_strip(s, 1, &Project::new("S"), &Setup::new(RATE), None)
    }

    /// The strip's output for `steps` steps of a left and a right level.
    fn run(s: &mut StripNode, steps: usize, sound: impl Fn(usize) -> (f32, f32)) -> Vec<(f32, f32)> {
        let mut out = Vec::with_capacity(steps * SUB);
        assert_no_alloc(|| {
            for step in 0..steps {
                for i in 0..SUB {
                    (s.buf.l[i], s.buf.r[i]) = sound(step * SUB + i);
                }
                s.run_inserts(0..SUB, |_, _| None, Transport::default());
                s.fader(0..SUB, true);
                out.extend(s.buf.l.iter().copied().zip(s.buf.r.iter().copied()));
            }
        });
        out
    }

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4
    }

    fn saw(i: usize) -> (f32, f32) {
        ((i % 100) as f32 * 0.004, (i % 37) as f32 * -0.01)
    }

    #[test]
    fn the_strips_knobs_place_the_sound() {
        let as_is = Strip::default();
        let put = |s: Strip| run(&mut strip(&s), 1, |_| (0.4, 0.1))[SUB - 1];
        assert!(close(put(as_is.clone()), (0.4, 0.1)));
        assert!(close(put(Strip { width: 0.0, ..as_is.clone() }), (0.25, 0.25)), "mono");
        assert!(close(put(Strip { width: 2.0, ..as_is.clone() }), (0.55, -0.05)), "twice as wide");
        assert!(close(put(Strip { flip: true, ..as_is.clone() }), (-0.4, -0.1)));
        assert!(close(put(Strip { swap: true, ..as_is.clone() }), (0.1, 0.4)));
        assert!(close(put(Strip { trim_db: 6.0206, gain_db: -6.0206, ..as_is.clone() }), (0.4, 0.1)));
        assert!(close(put(Strip { gain_db: -60.0, ..as_is.clone() }), (0.0, 0.0)));
        let (l, r) = put(Strip { pan: 1.0, ..as_is });
        assert!(l.abs() < 1e-6 && (r - 0.1 * 2f32.sqrt()).abs() < 1e-6);
    }

    #[test]
    fn a_knob_moves_without_a_step() {
        let mut s = strip(&Strip::default());
        run(&mut s, 1, |_| (0.5, 0.5));
        for (knob, v) in
            [(STRIP_MUTE, 1.0), (STRIP_MUTE, 0.0), (STRIP_FLIP, 1.0), (STRIP_WIDTH, 0.0), (STRIP_TRIM, 6.0)]
        {
            let before = s.buf.l[SUB - 1];
            s.set(knob, v);
            let out = run(&mut s, 1, |_| (0.5, 0.5));
            let step = std::iter::once(before).chain(out.iter().map(|o| o.0));
            let jump = step.clone().zip(step.skip(1)).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(jump < 0.02, "knob {knob}: {jump}");
        }
    }

    /// Halves the sound and holds it back.
    #[derive(Debug)]
    struct Half(Late);

    const HELD: usize = 100;

    impl Effect for Half {
        fn set(&mut self, _: usize, _: f32) {}

        fn process(&mut self, b: Block<'_>) {
            self.0.run(b.left, b.right);
            b.left.iter_mut().chain(b.right).for_each(|v| *v *= 0.5);
        }
    }

    fn halved(mix: f32, bypass: bool, delta: bool) -> StripNode {
        let fx = EffectSpec { mix, bypass, delta, ..EffectSpec::new(EffectKind::Width) };
        let mut s = strip(&Strip { inserts: vec![fx], ..Strip::default() });
        s.inserts[0].fx = Box::new(Half(Late::new(HELD)));
        s.inserts[0].late = Late::new(HELD);
        s
    }

    #[test]
    fn a_slot_blends_and_switches_without_shifting_the_sound() {
        let is = |out: &[(f32, f32)], gain: f32| {
            (HELD..out.len()).all(|i| close(out[i], (saw(i - HELD).0 * gain, saw(i - HELD).1 * gain)))
        };
        for (mix, bypass, gain) in [(1.0, false, 0.5), (0.5, false, 0.75), (0.0, false, 1.0), (1.0, true, 1.0)] {
            let mut s = halved(mix, bypass, false);
            assert_eq!((s.latency(), s.key_latency(0)), (HELD, 0));
            assert!(is(&run(&mut s, 8, saw), gain), "mix {mix} bypass {bypass}");
        }
        let mut s = halved(1.0, false, false);
        for (knob, v, gain) in [(INSERT_ON, 0.0, 1.0), (INSERT_ON, 1.0, 0.5), (INSERT_MIX, 0.2, 0.9)] {
            let before = run(&mut s, 4, |_| (0.4, 0.4))[4 * SUB - 1].0;
            s.set_insert(0, knob, v);
            let out = run(&mut s, 4, |_| (0.4, 0.4));
            assert!(close(out[4 * SUB - 1], (0.4 * gain, 0.4 * gain)), "knob {knob} to {v}");
            assert!((out[0].0 - before).abs() < 0.01, "knob {knob} to {v}");
        }
    }

    #[test]
    fn delta_plays_only_what_the_effect_changes() {
        let out = run(&mut halved(1.0, false, true), 8, saw);
        assert!((HELD..out.len()).all(|i| close(out[i], (saw(i - HELD).0 * -0.5, saw(i - HELD).1 * -0.5))));
    }

    #[test]
    fn the_effects_switch_passes_every_slot_by() {
        let mut spec = Strip::default();
        spec.inserts.extend([EffectKind::Distortion, EffectKind::Reverb].map(EffectSpec::new));
        let mut s = strip(&Strip { fx_off: true, ..spec.clone() });
        let out = run(&mut s, 4, saw);
        let held = s.latency();
        assert!((held..out.len()).all(|i| close(out[i], saw(i - held))));
        s.set(STRIP_FX, 1.0);
        let out = run(&mut s, 4, saw);
        assert!((held..out.len()).any(|i| !close(out[i], saw(i - held))));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn levels_read_each_side_and_fall_while_the_strip_rests() {
        let mut s = strip(&Strip::default());
        run(&mut s, 750 * 2, |i| if i % 2 == 0 { (0.5, 0.25) } else { (-0.5, -0.25) });
        let l = s.take_level();
        assert_eq!(l.peak, [0.5, 0.25]);
        assert!((l.rms[0] - 0.5).abs() < 0.01 && (l.rms[1] - 0.25).abs() < 0.01, "{l:?}");
        s.rest(48_000);
        assert_eq!(s.take_level(), Level::default());
    }

    #[test]
    fn a_strip_feeds_any_other_unless_its_sound_would_come_back() {
        let mut p = Project::new("R");
        let (a, b) = (p.add_track("A", TrackSource::Audio), p.add_track("B", TrackSource::Audio));
        let (x, y) = (p.add_bus("X"), p.add_bus("Y"));
        for (from, to) in [(a, b), (b, a), (x, a), (y, x), (a, 0)] {
            assert!(can_route(&p, from, to), "{from} to {to}");
        }
        assert!(!can_route(&p, a, a) && !can_route(&p, 0, a) && !can_route(&p, a, 99));
        p.strip_mut(a).unwrap().output = Output::Bus(b);
        p.strip_mut(b).unwrap().sends.push(Send { bus: x, level_db: 0.0, pre_fader: false });
        assert!(!can_route(&p, x, a), "a feeds b feeds x");
        assert!(can_route(&p, y, a) && can_route(&p, a, x));
        // A sidechain before the effects is there at once; after them the strip it keys has to wait.
        let key = |key_tap| EffectSpec { sidechain: Some(b), key_tap, ..EffectSpec::new(EffectKind::Compressor) };
        p.strip_mut(y).unwrap().inserts.push(key(KeyTap::PreFx));
        assert!(can_route(&p, y, b));
        p.strip_mut(y).unwrap().inserts.push(key(KeyTap::PostFader));
        assert!(!can_route(&p, y, b));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn an_echo_rings_on_through_an_edit() {
        let mut p = Project::new("Edit");
        let mut bank = Bank::default();
        bank.insert(1, Sample::mono(RATE, vec![0.5; 2400]));
        let t = p.add_track("Hit", TrackSource::Audio);
        let track = p.track_mut(t).unwrap();
        track.clips.push(Clip::audio(0, PPQ, 1));
        track.strip.inserts.push(EffectSpec::new(EffectKind::Reverb));
        let play = |edit: bool| {
            let (studio, mut engine) = connect(&p, &bank, Setup::new(RATE));
            let (mut l, mut r) = (vec![0.0; 24_000], vec![0.0; 24_000]);
            studio.send(Command::Play);
            engine.process_planar(&mut l[..12_000], &mut r[..12_000]);
            if edit {
                let mut p = p.clone();
                p.track_mut(t).unwrap().strip.inserts.insert(0, EffectSpec::new(EffectKind::Eq));
                p.add_bus("New");
                studio.load(&p, &bank);
            }
            assert_no_alloc(|| engine.process_planar(&mut l[12_000..], &mut r[12_000..]));
            assert!(studio.telemetry().meters.take(t).rms[0] > 0.0);
            l
        };
        let (plain, edited) = (play(false), play(true));
        let off = plain.iter().zip(&edited).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(plain[14_000..].iter().any(|v| v.abs() > 0.01) && off < 1e-4, "{off}");
    }
}
