//! The song as the audio thread runs it. Every track has a source (its instrument's notes and its audio clips),
//! and every track, bus and the master a strip; strips may feed any other, so long as nothing feeds itself.
//!
//! It is built from a [`Project`] off the audio thread and runs in blocks of up to [`BLOCK`] frames, allocating
//! nothing. Each source and strip is a task that starts once what it hears is done, on one core or several, and
//! hears its inputs in one fixed order, so the sound is the same to the last bit however the tasks fall.
//!
//! - Late sound is made up for: an effect or instrument that holds its sound back has every path that meets it
//!   held back as long, sidechains and the automation of what it feeds included.
//! - What is silent sleeps: an instrument with no voice sounding, and a strip once its effects have rung out.
//! - An edit goes on from the graph before it: instruments, effects and delays that are still there move over.

use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use crate::automation::Compiled;
use crate::fx::{KeyTap, PluginRef, Transport};
use crate::instrument::{Instrument, Kind};
use crate::meters::Meters;
use crate::mixer::{Late, SUB, Stereo, StripNode, build_strip};
use crate::param::{ParamId, Slot};
use crate::pool::{Plan, Pool};
use crate::project::{Output, Project, Strip, TrackSource};
use crate::render::Target;
use crate::sample::Bank;
use crate::sequence::{Event, Span, events, spans};
use crate::tempo::{PPQ, TempoMap};

/// The most frames run at once.
pub const BLOCK: usize = 512;
/// Steps of [`SUB`] frames in a block: automation moves on them.
const STEPS: usize = BLOCK.div_ceil(SUB);
/// Below this (-120 dB) a tail has rung out.
const SILENT: f32 = 1e-6;

/// Where the song is as a block starts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Clock {
    pub pos: u64,
    pub playing: bool,
    /// The loop it last jumped back in: what sounds late is still before the jump.
    pub wrapped: Option<(u64, u64)>,
}

impl Clock {
    /// The sample of the song `offset` frames into the block, as heard `late` frames late.
    pub(crate) fn heard(&self, offset: usize, late: usize) -> u64 {
        let (now, late) = (self.pos + offset as u64, late as u64);
        match self.wrapped {
            Some((a, b)) if now < a + late => b - (a + late - now) % (b - a).max(1),
            _ => now.saturating_sub(late),
        }
    }
}

/// What an instrument is, to tell whether an edit left it the same one.
#[derive(Debug, PartialEq)]
enum Same {
    /// Its kind, and the samples it plays by address: a kept instrument holds them, so no other can be there.
    BuiltIn(Kind, Vec<usize>),
    Plugin(PluginRef),
}

/// A track's notes and clips.
#[derive(Debug)]
struct Source {
    id: u16,
    play: Option<(Box<dyn Instrument>, Same)>,
    /// The instrument's knobs as they stand.
    values: Vec<f32>,
    late: usize,
    events: Vec<Event>,
    cursor: usize,
    /// Keys the events hold down, one bit each.
    held: u128,
    spans: Vec<Span>,
    lanes: Vec<Compiled>,
    out: Stereo,
    /// `out` is all zeros.
    quiet: bool,
}

/// Where on another strip an input or a sidechain listens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum From {
    /// A track's own sound.
    Source(usize),
    /// What a strip hears, before its effects.
    Input(usize),
    /// After its effects, before its fader.
    Dry(usize),
    Out(usize),
}

impl From {
    fn strip(self) -> usize {
        match self {
            Self::Source(i) | Self::Input(i) | Self::Dry(i) | Self::Out(i) => i,
        }
    }
}

/// A strip's sound on its way into another.
#[derive(Debug)]
struct Input {
    from: From,
    /// Which of the sender's sends sets the level; its output goes at full level.
    send: Option<usize>,
    late: Late,
    /// Let through as things are soloed.
    open: bool,
    /// The level it last had: a new one is moved to over a step.
    level: f32,
    /// Silent frames in a row, to know when the delay has run empty.
    quiet: usize,
}

/// A sidechain on its way to a slot.
#[derive(Debug)]
struct KeyIn {
    slot: usize,
    from: From,
    late: Late,
    buf: Stereo,
    quiet: usize,
}

/// A strip and what it hears.
#[derive(Debug)]
struct Node {
    strip: StripNode,
    inputs: Vec<Input>,
    keys: Vec<KeyIn>,
    /// Copies of its sound before its effects and before its fader, where something listens there.
    input: Option<Stereo>,
    dry: Option<Stereo>,
    /// Each send's level at every step of the block.
    sends: Vec<[f32; STEPS]>,
    /// The strip's automation, each with the frames its slot hears the sound late by.
    lanes: Vec<(usize, Compiled)>,
    /// How late its input is.
    late: usize,
    /// Heard at all as things are soloed.
    heard: bool,
    /// Frames its effects have been silent for with nothing going in.
    still: usize,
    /// Its buffers are all zeros.
    quiet: bool,
    /// A delayed input on its way.
    passing: Stereo,
}

#[derive(Debug)]
pub struct Graph {
    rate: f32,
    pub(crate) tempo: TempoMap,
    sources: Vec<Source>,
    /// The tracks' strips in the order of their sources, the buses', then the master's.
    nodes: Vec<Node>,
    /// Tasks: the sources, then the nodes.
    plan: Plan,
    /// How long each task last took, in nanoseconds.
    took: Vec<AtomicU32>,
    /// Tasks whose sound nobody listens to are passed over.
    needed: Vec<bool>,
    pub(crate) looped: Option<(u64, u64)>,
    taps: Vec<(From, usize)>,
}

fn instrument(t: &TrackSource, bank: &Bank, setup: &crate::Setup) -> Option<(Box<dyn Instrument>, Same)> {
    match t {
        TrackSource::Instrument(spec) => {
            let samples = spec.kind.samples().into_iter().filter_map(|s| bank.get(s)).map(|s| Arc::as_ptr(s).addr());
            Some((spec.build(bank, setup.sample_rate), Same::BuiltIn(spec.kind.clone(), samples.collect())))
        }
        TrackSource::Audio => None,
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        TrackSource::Plugin(p) => {
            let h = crate::plugin::Hosted::start(p, setup.plugin_helper.as_deref()?, setup.sample_rate, SUB)?;
            Some((Box::new(h), Same::Plugin(p.clone())))
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        TrackSource::Plugin(_) => None,
    }
}

/// A strip's output, or one of its sends, into another strip.
#[derive(Clone, Copy, Debug)]
struct Route {
    from: usize,
    send: Option<usize>,
    to: usize,
}

/// A sidechain into slot `slot` of strip `to`.
#[derive(Clone, Copy, Debug)]
struct KeyRoute {
    from: From,
    to: usize,
    slot: usize,
}

/// The routes of a project among the nodes, outputs first, and its sidechains. One that would make a strip feed
/// itself, directly or through others, is left out.
fn routes(strips: &[(u16, &Strip)], nodes: &[Node]) -> (Vec<Route>, Vec<KeyRoute>) {
    let master = strips.len() - 1;
    let at = |id: u16| strips.iter().position(|s| s.0 == id);
    let mut to: Vec<Vec<usize>> = vec![Vec::new(); strips.len()];
    let mut joins = |a: usize, b: usize| {
        // Does b lead back to a?
        let (mut seen, mut open) = (vec![false; to.len()], vec![b]);
        while let Some(i) = open.pop() {
            if i == a {
                return false;
            }
            if !std::mem::replace(&mut seen[i], true) {
                open.extend(&to[i]);
            }
        }
        to[a].push(b);
        true
    };
    let mut out = Vec::new();
    for (i, (_, s)) in strips[..master].iter().enumerate() {
        let end = match s.output {
            Output::Master => Some(master),
            // A strip that is gone, or would loop, leaves the sound to the master.
            Output::Bus(b) => Some(at(b).unwrap_or(master)),
            Output::None => None,
        };
        let Some(end) = end else { continue };
        if joins(i, end) {
            out.push(Route { from: i, send: None, to: end });
        } else if joins(i, master) {
            out.push(Route { from: i, send: None, to: master });
        }
    }
    for (i, (_, s)) in strips[..master].iter().enumerate() {
        for (n, x) in s.sends.iter().enumerate() {
            if let Some(b) = at(x.bus).filter(|&b| joins(i, b)) {
                out.push(Route { from: i, send: Some(n), to: b });
            }
        }
    }
    let mut keys = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        for (slot, k) in node.strip.inserts.iter().enumerate().filter_map(|(n, x)| Some((n, x.key?))) {
            let from = match k.tap {
                KeyTap::PreFx if k.from < node_tracks(nodes) => From::Source(k.from),
                KeyTap::PreFx => From::Input(k.from),
                KeyTap::PostFx => From::Dry(k.from),
                KeyTap::PostFader => From::Out(k.from),
            };
            if matches!(from, From::Source(_)) || joins(k.from, i) {
                keys.push(KeyRoute { from, to: i, slot });
            }
        }
    }
    (out, keys)
}

/// How many of `nodes`, from the first on, are tracks: those that hear a source.
fn node_tracks(nodes: &[Node]) -> usize {
    nodes.iter().take_while(|n| matches!(n.inputs.first(), Some(Input { from: From::Source(_), .. }))).count()
}

/// Which strips lead to (`up`) or come from (`!up`) those in `of`, themselves included.
fn along(routes: &[Route], of: &[bool], up: bool) -> Vec<bool> {
    let mut in_it = of.to_vec();
    loop {
        let mut more = false;
        for &Route { from: a, to: b, .. } in routes {
            let (near, far) = if up { (b, a) } else { (a, b) };
            if in_it[near] && !in_it[far] {
                in_it[far] = true;
                more = true;
            }
        }
        if !more {
            return in_it;
        }
    }
}

impl Graph {
    pub fn build(p: &Project, bank: &Bank, setup: &crate::Setup) -> Self {
        let rate = setup.sample_rate;
        let mut tempo = p.tempo.clone();
        tempo.prepare(f64::from(rate));
        let tracks = p.tracks.iter().map(|t| (t.id, &t.strip));
        let strips: Vec<(u16, &Strip)> =
            tracks.chain(p.buses.iter().map(|b| (b.id, &b.strip))).chain([(0, &p.master)]).collect();
        let sources: Vec<Source> = p
            .tracks
            .iter()
            .map(|t| {
                let play = instrument(&t.source, bank, setup);
                let values = match &t.source {
                    TrackSource::Instrument(spec) => (0..spec.descs().len()).map(|i| spec.value(i)).collect(),
                    _ => Vec::new(),
                };
                Source {
                    id: t.id,
                    late: play.as_ref().map_or(0, |(i, _)| i.latency()),
                    play,
                    values,
                    events: events(t, &p.patterns, &tempo),
                    cursor: 0,
                    held: 0,
                    spans: spans(t, bank, &tempo, rate),
                    lanes: Vec::new(),
                    out: Stereo::new(BLOCK),
                    quiet: true,
                }
            })
            .collect();
        let mut nodes: Vec<Node> = strips
            .iter()
            .enumerate()
            .map(|(i, (id, s))| Node {
                strip: build_strip(s, *id, p, setup),
                inputs: if i < sources.len() { vec![Input::new(From::Source(i), None, 1.0)] } else { Vec::new() },
                keys: Vec::new(),
                input: None,
                dry: None,
                sends: vec![[0.0; STEPS]; s.sends.len()],
                lanes: Vec::new(),
                late: 0,
                heard: true,
                still: 0,
                quiet: true,
                passing: Stereo::new(BLOCK),
            })
            .collect();
        let (routes, keys) = routes(&strips, &nodes);
        for &Route { from: a, send, to: b } in &routes {
            let from = match send {
                Some(n) if nodes[a].strip.sends[n].pre => From::Dry(a),
                _ => From::Out(a),
            };
            let level = send.map_or(1.0, |n| nodes[a].strip.sends[n].level);
            nodes[b].inputs.push(Input::new(from, send, level));
        }
        for &KeyRoute { from, to: i, slot } in &keys {
            nodes[i].keys.push(KeyIn { slot, from, late: Late::new(0), buf: Stereo::new(BLOCK), quiet: usize::MAX });
        }
        let edges: Vec<(usize, usize)> = {
            let all = nodes.iter().enumerate().flat_map(|(i, n)| {
                n.inputs.iter().map(|x| x.from).chain(n.keys.iter().map(|k| k.from)).map(move |f| (f, i))
            });
            let task = |i: usize| sources.len() + i;
            all.map(|(f, i)| (if let From::Source(s) = f { s } else { task(f.strip()) }, task(i))).collect()
        };
        let plan = Plan::new(sources.len() + nodes.len(), &edges);
        let mut g = Self {
            rate,
            took: (0..plan.len()).map(|_| AtomicU32::new(0)).collect(),
            needed: vec![true; plan.len()],
            plan,
            sources,
            nodes,
            looped: None,
            taps: Vec::new(),
            tempo,
        };
        let order: Vec<usize> = g.plan.order().filter_map(|t| t.checked_sub(g.sources.len())).collect();
        order.into_iter().for_each(|i| g.settle_late(i));
        g.solo(&routes);
        for i in 0..g.nodes.len() {
            let on = |f: From| f.strip() == i;
            let listened: Vec<From> = g
                .nodes
                .iter()
                .flat_map(|n| n.inputs.iter().map(|x| x.from).chain(n.keys.iter().map(|k| k.from)))
                .filter(|&f| on(f))
                .collect();
            let copy = |f: From| listened.contains(&f).then(|| Stereo::new(BLOCK));
            (g.nodes[i].input, g.nodes[i].dry) = (copy(From::Input(i)), copy(From::Dry(i)));
        }
        g.automate(strips.iter().map(|s| s.1));
        let at = |t: i64| g.tempo.sample_at(t as f64).round().max(0.0) as u64;
        g.looped = p.looped.filter(|(a, b)| b > a).map(|(a, b)| (at(a), at(b)));
        g
    }

    /// How late the sound at `f` is, once its strip's own lateness is known.
    fn late_at(&self, f: From) -> usize {
        match f {
            From::Source(i) => self.sources[i].late,
            From::Input(i) => self.nodes[i].late,
            From::Dry(i) | From::Out(i) => self.nodes[i].late + self.nodes[i].strip.latency(),
        }
    }

    /// Makes strip `i` wait for the latest of what it hears, and holds the rest back to match.
    fn settle_late(&mut self, i: usize) {
        let n = &self.nodes[i];
        let inputs = n.inputs.iter().map(|x| self.late_at(x.from));
        let keys = n.keys.iter().map(|k| self.late_at(k.from).saturating_sub(n.strip.key_latency(k.slot)));
        let late = inputs.chain(keys).max().unwrap_or(0);
        let inputs: Vec<usize> = n.inputs.iter().map(|x| late - self.late_at(x.from)).collect();
        let key = |k: &KeyIn| late + n.strip.key_latency(k.slot) - self.late_at(k.from);
        let keys: Vec<usize> = n.keys.iter().map(key).collect();
        let n = &mut self.nodes[i];
        n.late = late;
        n.inputs.iter_mut().zip(inputs).for_each(|(x, d)| x.late = Late::new(d));
        n.keys.iter_mut().zip(keys).for_each(|(k, d)| k.late = Late::new(d));
    }

    /// With strips soloed, only they are heard: with what feeds them, and through what they feed.
    fn solo(&mut self, routes: &[Route]) {
        let soloed: Vec<bool> = self.nodes.iter().map(|n| n.strip.solo).collect();
        if !soloed.contains(&true) {
            return;
        }
        let (up, down) = (along(routes, &soloed, true), along(routes, &soloed, false));
        let master = self.nodes.len() - 1;
        self.nodes.iter_mut().for_each(|n| n.heard = false);
        self.nodes[master].heard = true;
        for i in 0..self.nodes.len() {
            for x in 0..self.nodes[i].inputs.len() {
                let from = self.nodes[i].inputs[x].from;
                let open = matches!(from, From::Source(_)) || down[from.strip()] || up[i];
                let input = &mut self.nodes[i].inputs[x];
                input.open = open;
                input.level = if open { input.level } else { 0.0 };
                if open && !matches!(from, From::Source(_)) {
                    self.nodes[from.strip()].heard = true;
                }
            }
        }
    }

    fn automate<'a>(&mut self, strips: impl Iterator<Item = &'a Strip>) {
        let lanes: Vec<Compiled> = strips.flat_map(|s| &s.automation).filter_map(|l| l.compile(&self.tempo)).collect();
        for lane in lanes {
            let id = lane.param;
            if id.slot == Slot::Source {
                if let Some(s) = self.sources.iter_mut().find(|s| s.id == id.strip) {
                    s.lanes.push(lane);
                }
                continue;
            }
            let Some(n) = self.nodes.iter_mut().find(|n| n.strip.id == id.strip) else { continue };
            let before = match id.slot {
                Slot::Insert(slot) => n.strip.key_latency(usize::from(slot).min(n.strip.inserts.len())),
                _ => n.strip.latency(),
            };
            n.lanes.push((n.late + before, lane));
        }
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// Frames the master comes out late by.
    pub fn latency(&self) -> usize {
        self.late_at(From::Out(self.nodes.len() - 1))
    }

    pub(crate) fn has(&self, t: Target) -> bool {
        match t {
            Target::Master => true,
            Target::Dry(id) | Target::Stem(id) => self.nodes.iter().any(|n| n.strip.id == id),
        }
    }

    /// Runs only what `targets` need from now on, for [`Graph::tapped`]. Without the master among them, nothing is
    /// soloed.
    pub(crate) fn listen(&mut self, targets: &[Target]) {
        let master = self.nodes.len() - 1;
        let at = |id: u16| self.nodes.iter().position(|n| n.strip.id == id);
        let from = |t: &Target| match *t {
            Target::Master => Some(From::Out(master)),
            Target::Dry(id) => at(id).map(From::Dry),
            Target::Stem(id) => at(id).map(From::Out),
        };
        let taps: Vec<From> = targets.iter().filter_map(from).collect();
        self.taps = taps.iter().map(|&f| (f, self.late_at(f))).collect();
        for f in &taps {
            if let From::Dry(i) = *f {
                self.nodes[i].dry.get_or_insert_with(|| Stereo::new(BLOCK));
            }
        }
        if !targets.contains(&Target::Master) {
            for n in &mut self.nodes {
                n.heard = true;
                n.inputs.iter_mut().for_each(|x| x.open = true);
            }
            for i in 0..self.nodes.len() {
                for x in 0..self.nodes[i].inputs.len() {
                    let Input { from, send, .. } = self.nodes[i].inputs[x];
                    self.nodes[i].inputs[x].level = send.map_or(1.0, |s| self.nodes[from.strip()].strip.sends[s].level);
                }
            }
        }
        self.needed.fill(false);
        let mut open: Vec<usize> = taps.iter().map(|f| f.strip()).collect();
        let sources = self.sources.len();
        while let Some(i) = open.pop() {
            if std::mem::replace(&mut self.needed[sources + i], true) {
                continue;
            }
            for f in self.nodes[i].inputs.iter().map(|x| x.from).chain(self.nodes[i].keys.iter().map(|k| k.from)) {
                match f {
                    From::Source(s) => self.needed[s] = true,
                    _ => open.push(f.strip()),
                }
            }
        }
    }

    /// The last block of every target listened to, in order, and how late each is.
    pub(crate) fn tapped(&self) -> impl Iterator<Item = (&Stereo, usize)> {
        self.taps.iter().filter_map(|&(f, late)| {
            let n = &self.nodes[f.strip()];
            let sound = if matches!(f, From::Dry(_)) { n.dry.as_ref()? } else { &n.strip.buf };
            Some((sound, late))
        })
    }

    /// Moves every track's note cursor to `pos` and lets sounding notes go.
    pub fn seek(&mut self, pos: u64) {
        for s in &mut self.sources {
            s.cursor = s.events.partition_point(|e| e.at < pos);
        }
        self.all_off();
    }

    fn source_mut(&mut self, track: u16) -> Option<&mut Box<dyn Instrument>> {
        self.sources.iter_mut().find(|s| s.id == track)?.play.as_mut().map(|p| &mut p.0)
    }

    pub fn note(&mut self, track: u16, key: u8, velocity: f32) {
        if let Some(s) = self.source_mut(track) {
            if velocity > 0.0 { s.note_on(key, velocity) } else { s.note_off(key) }
        }
    }

    pub fn expression(&mut self, track: u16, key: u8, bend: f32, pressure: f32, slide: f32) {
        if let Some(s) = self.source_mut(track) {
            s.expression(key, bend, pressure, slide);
        }
    }

    pub fn all_off(&mut self) {
        for s in &mut self.sources {
            s.held = 0;
            if let Some((i, _)) = &mut s.play {
                i.all_off();
            }
        }
    }

    pub fn set_param(&mut self, id: ParamId, v: f32) {
        match id.slot {
            Slot::Source => {
                if let Some(s) = self.sources.iter_mut().find(|s| s.id == id.strip) {
                    s.set(id.index, v);
                }
            }
            _ => {
                if let Some(n) = self.nodes.iter_mut().find(|n| n.strip.id == id.strip) {
                    turn(&mut n.strip, id, v);
                }
            }
        }
    }

    /// Goes on from `old`, the graph before an edit, both at the same place in the song: what is still there keeps
    /// sounding. False when something that sounded is not.
    pub(crate) fn adopt(&mut self, old: &mut Graph) -> bool {
        let mut whole = self.latency() == old.latency();
        for (i, s) in self.sources.iter_mut().enumerate() {
            // Mostly at the same place still.
            let at = if old.sources.get(i).is_some_and(|o| o.id == s.id) { Some(i) } else { None };
            if let Some(o) = at.or_else(|| old.sources.iter().position(|o| o.id == s.id)) {
                s.adopt(&mut old.sources[o]);
            }
        }
        whole &= old.sources.iter().all(|s| s.quiet);
        let ids = |g: &Graph, f: From| g.nodes[f.strip()].strip.id;
        for i in 0..self.nodes.len() {
            let id = self.nodes[i].strip.id;
            let at = if old.nodes.get(i).is_some_and(|o| o.strip.id == id) { Some(i) } else { None };
            let Some(o) = at.or_else(|| old.nodes.iter().position(|o| o.strip.id == id)) else { continue };
            for x in 0..self.nodes[i].inputs.len() {
                let new = &self.nodes[i].inputs[x];
                let (from, send, sender) = (new.from, new.send, ids(self, new.from));
                let same = old.nodes[o].inputs.iter().position(|y| {
                    y.send == send
                        && std::mem::discriminant(&y.from) == std::mem::discriminant(&from)
                        && ids(old, y.from) == sender
                });
                if let Some(y) = same {
                    self.nodes[i].inputs[x].adopt(&mut old.nodes[o].inputs[y]);
                }
            }
            let (new, was) = (&mut self.nodes[i], &mut old.nodes[o]);
            for k in &mut new.keys {
                if let Some(o) = was.keys.iter_mut().find(|o| o.slot == k.slot && o.late.frames() == k.late.frames()) {
                    std::mem::swap(&mut k.late, &mut o.late);
                    k.quiet = o.quiet;
                }
            }
            new.strip.adopt(&mut was.strip);
            new.still = was.still;
            was.quiet = true;
            whole &= was.inputs.iter().all(|y| y.quiet > 0);
        }
        whole && old.nodes.iter().all(|n| n.quiet)
    }

    /// Every strip's levels and slot readings.
    pub(crate) fn report(&mut self, meters: &Meters) {
        self.nodes.iter_mut().for_each(|n| meters.put_strip(&mut n.strip));
    }

    /// What strip `id` put out in the last block.
    pub(crate) fn heard(&self, id: u16) -> Option<(&[f32], &[f32])> {
        let n = if id == 0 { self.nodes.last() } else { self.nodes.iter().find(|n| n.strip.id == id) };
        n.map(|n| (&n.strip.buf.l[..], &n.strip.buf.r[..]))
    }

    /// The master's last block.
    pub(crate) fn out(&self) -> (&[f32], &[f32]) {
        self.heard(0).unwrap_or_default()
    }

    /// The nanoseconds of work in the last block, on all cores together.
    pub(crate) fn work(&self) -> u64 {
        self.took.iter().map(|t| u64::from(t.load(Ordering::Relaxed))).sum()
    }

    /// Each strip's id and its nanoseconds of the last block, its instrument's included.
    pub(crate) fn shares(&self) -> impl Iterator<Item = (u16, u32)> + '_ {
        let took = |t: usize| self.took[t].load(Ordering::Relaxed);
        let sources = self.sources.len();
        self.nodes.iter().enumerate().map(move |(i, n)| {
            let own = if i < sources { took(i) } else { 0 };
            (n.strip.id, own + took(sources + i))
        })
    }

    /// Runs `n` frames, at most [`BLOCK`], from where `clock` is; over several cores when given a pool.
    pub(crate) fn run(&mut self, clock: Clock, n: usize, pool: Option<&mut Pool>) {
        let n = n.min(BLOCK);
        if pool.is_some() {
            let took = &self.took;
            self.plan.longest_first(|t| took[t].load(Ordering::Relaxed));
        }
        let sources = self.sources.len();
        let parts = Parts {
            sources: self.sources.as_mut_ptr(),
            nodes: self.nodes.as_mut_ptr(),
            tempo: &self.tempo,
            graph: PhantomData,
        };
        let (needed, took) = (&self.needed, &self.took);
        let task = |t: usize| {
            if !needed[t] {
                return;
            }
            let start = Instant::now();
            #[allow(unsafe_code, reason = "tasks share the graph's parts, in the order the plan keeps")]
            // SAFETY: the plan runs each task once, after those whose sound it hears, which are the edges it was
            // made from; that is what `Parts` asks for. `t` is one of its tasks.
            unsafe {
                if t < sources { parts.source(t, clock, n) } else { parts.node(t - sources, clock, n) }
            }
            took[t].store(start.elapsed().as_nanos().min(u128::from(u32::MAX)) as u32, Ordering::Relaxed);
        };
        match pool {
            Some(pool) => pool.run(&self.plan, &task),
            None => self.plan.order().for_each(task),
        }
    }
}

/// The sources and strips, shared by the tasks of one block. A task changes its own source or strip and reads the
/// finished sound of those before it.
struct Parts<'a> {
    sources: *mut Source,
    nodes: *mut Node,
    tempo: &'a TempoMap,
    graph: PhantomData<&'a mut Graph>,
}

#[allow(unsafe_code, reason = "see `Parts`")]
// SAFETY: everything in a source and a node may move between threads (`Instrument` and `Effect` are `Send`), and
// what tasks read of each other's is plain sound and levels. Who touches what when is the callers' to keep.
unsafe impl Sync for Parts<'_> {}

#[allow(unsafe_code, reason = "see `Parts`")]
impl Parts<'_> {
    /// # Safety
    /// `i` is a source's index, and nothing else uses that source meanwhile.
    unsafe fn source(&self, i: usize, clock: Clock, n: usize) {
        // SAFETY: the caller's promise.
        let s = unsafe { &mut *self.sources.add(i) };
        s.run(self.tempo, clock, n);
    }

    /// # Safety
    /// `i` is a node's index, nothing else uses that node meanwhile, and all it hears have run and stay as they are.
    unsafe fn node(&self, i: usize, clock: Clock, n: usize) {
        // SAFETY: the caller's promise.
        let node = unsafe { &mut *self.nodes.add(i) };
        let sound = |f: From, send: Option<usize>| -> Option<(&Stereo, Option<&[f32; STEPS]>)> {
            // SAFETY: `f` is another part, since nothing hears itself, and has run. Each field is borrowed alone.
            unsafe {
                if let From::Source(s) = f {
                    let s = self.sources.add(s);
                    return (!(*s).quiet).then(|| (&(*s).out, None));
                }
                let from = self.nodes.add(f.strip());
                if (*from).quiet {
                    return None;
                }
                let at = match f {
                    From::Input(_) => (*from).input.as_ref()?,
                    From::Dry(_) => (*from).dry.as_ref()?,
                    _ => &(*from).strip.buf,
                };
                let sends = &(*from).sends;
                Some((at, send.map(|k| &sends[k])))
            }
        };
        node.run(sound, self.tempo, clock, n);
    }
}

/// Turns one of a strip's own knobs or its effects'.
fn turn(strip: &mut StripNode, id: ParamId, v: f32) {
    match id.slot {
        Slot::Strip => strip.set(id.index, v),
        Slot::Insert(n) => strip.set_insert(usize::from(n), id.index, v),
        Slot::Source => {}
    }
}

fn transport(tempo: &TempoMap, clock: Clock, offset: usize, late: usize) -> Transport {
    let tick = tempo.tick_at(clock.heard(offset, late) as f64);
    Transport { bpm: tempo.bpm_at(tick as i64), beat: tick / PPQ as f64, playing: clock.playing }
}

/// The loudest sample.
fn peak(x: &[f32]) -> f32 {
    let mut top = [0.0f32; 8];
    let (chunks, rest) = x.as_chunks::<8>();
    let rest = rest.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    for c in chunks {
        for (t, v) in top.iter_mut().zip(c) {
            let a = v.abs();
            *t = if a > *t { a } else { *t };
        }
    }
    top.iter().fold(rest, |m, v| m.max(*v))
}

impl Source {
    fn set(&mut self, index: u8, v: f32) {
        if let Some((i, _)) = &mut self.play {
            i.set(usize::from(index), v);
            if let Some(kept) = self.values.get_mut(usize::from(index)) {
                *kept = v;
            }
        }
    }

    /// Whether anything sounds or starts in the `n` frames from `clock`.
    fn sounds(&self, clock: Clock, n: usize) -> bool {
        let end = clock.pos + n as u64;
        let from = clock.heard(0, self.late);
        self.play.as_ref().is_some_and(|(i, _)| !i.idle())
            || clock.playing
                && (self.events.get(self.cursor).is_some_and(|e| e.at < end)
                    || self.spans.iter().take_while(|s| s.start < end).any(|s| s.end > from))
    }

    fn run(&mut self, tempo: &TempoMap, clock: Clock, n: usize) {
        if !self.sounds(clock, n) {
            if !self.quiet {
                self.out.clear(BLOCK);
                self.quiet = true;
            }
            return;
        }
        self.out.clear(n);
        for from in (0..n).step_by(SUB) {
            let to = (from + SUB).min(n);
            if clock.playing {
                let at = clock.heard(from, 0) as f64;
                for i in 0..self.lanes.len() {
                    let v = self.lanes[i].value_at(at);
                    self.set(self.lanes[i].param.index, v);
                }
            }
            if let Some((i, _)) = &mut self.play {
                i.transport(transport(tempo, clock, from, 0));
            }
            self.notes(clock, from, to);
            if clock.playing {
                self.clips(clock.heard(from, self.late), from, to);
            }
        }
        self.quiet = peak(&self.out.l[..n]).max(peak(&self.out.r[..n])) == 0.0;
        if self.quiet {
            self.out.clear(BLOCK);
        }
    }

    /// The frames `from..to` of the instrument, each note at its exact frame.
    fn notes(&mut self, clock: Clock, mut from: usize, to: usize) {
        let Some((src, _)) = &mut self.play else { return };
        let end = clock.pos + to as u64;
        while let Some(e) = self.events.get(self.cursor).filter(|e| clock.playing && e.at < end) {
            let at = (e.at.saturating_sub(clock.pos) as usize).clamp(from, to);
            if at > from {
                src.render(&mut self.out.l[from..at], &mut self.out.r[from..at]);
                from = at;
            }
            if e.velocity > 0.0 {
                src.note_on(e.key, e.velocity);
                self.held |= 1 << (e.key & 127);
                if e.bend != 0.0 || e.modulation != 0.0 {
                    src.expression(e.key, e.bend, 0.0, e.modulation);
                }
                if e.pan != 0.0 {
                    src.pan(e.key, e.pan);
                }
            } else {
                src.note_off(e.key);
                self.held &= !(1 << (e.key & 127));
            }
            self.cursor += 1;
        }
        if to > from {
            src.render(&mut self.out.l[from..to], &mut self.out.r[from..to]);
        }
    }

    /// The audio clips from sample `pos` of the song, over the frames `from..to`.
    fn clips(&mut self, pos: u64, from: usize, to: usize) {
        let end = pos + (to - from) as u64;
        let (left, right) = (&mut self.out.l[from..to], &mut self.out.r[from..to]);
        for s in self.spans.iter().take_while(|s| s.start < end).filter(|s| s.end > pos) {
            let a = s.start.max(pos);
            let first = (a - s.start + s.offset) as usize;
            let k = (a - pos) as usize;
            let frames = (s.end.min(end) - a) as usize;
            let (l, r) = (s.sample.left.get(first..).unwrap_or(&[]), s.sample.right.get(first..).unwrap_or(&[]));
            for (o, x) in left[k..k + frames].iter_mut().zip(l) {
                *o += x * s.gain;
            }
            for (o, x) in right[k..k + frames].iter_mut().zip(r) {
                *o += x * s.gain;
            }
        }
    }

    /// Takes the instrument over from `old` where an edit left it the same one: its voices sound on.
    fn adopt(&mut self, old: &mut Source) {
        let same = matches!((&self.play, &old.play), (Some((_, a)), Some((_, b))) if a == b);
        if !same {
            return;
        }
        std::mem::swap(&mut self.play, &mut old.play);
        for i in 0..self.values.len() {
            if self.values[i] != old.values[i] {
                self.set(i as u8, self.values[i]);
            }
        }
        // Notes the edit took away or moved are let go; for the others the next event of their key ends them.
        let (mut open, mut keep) = (old.held, 0u128);
        for e in &self.events[self.cursor..] {
            if open == 0 {
                break;
            }
            let bit = 1 << (e.key & 127);
            if open & bit != 0 {
                open &= !bit;
                keep |= if e.velocity == 0.0 { bit } else { 0 };
            }
        }
        if let Some((i, _)) = &mut self.play {
            for key in (0..128u8).filter(|k| old.held & !keep & (1 << k) != 0) {
                i.note_off(key);
            }
        }
        self.held = keep;
        old.quiet = true;
    }
}

impl Input {
    fn new(from: From, send: Option<usize>, level: f32) -> Self {
        Self { from, send, late: Late::new(0), open: true, level, quiet: usize::MAX }
    }

    fn adopt(&mut self, old: &mut Input) {
        self.level = old.level;
        if self.late.frames() == old.late.frames() {
            std::mem::swap(&mut self.late, &mut old.late);
            self.quiet = old.quiet;
        }
        old.quiet = usize::MAX;
    }

    /// Adds `n` frames of the sender's sound to `out`; false when there is none.
    fn mix(
        &mut self,
        sound: Option<(&Stereo, Option<&[f32; STEPS]>)>,
        n: usize,
        out: &mut Stereo,
        passing: &mut Stereo,
    ) -> bool {
        let Some((from, levels)) = sound.filter(|_| self.open || self.level > 0.0) else {
            self.quiet = self.quiet.saturating_add(n);
            if self.quiet >= self.late.frames().saturating_add(n) {
                return false;
            }
            passing.clear(n);
            self.late.run(&mut passing.l[..n], &mut passing.r[..n]);
            out.add(passing, 0..n, (1.0, 1.0));
            return true;
        };
        self.quiet = 0;
        let delayed = self.late.frames() > 0;
        if delayed {
            passing.clear(n);
        }
        for (step, at) in (0..n).step_by(SUB).enumerate() {
            let to = if self.open { levels.map_or(1.0, |l| l[step]) } else { 0.0 };
            let was = std::mem::replace(&mut self.level, to);
            if (was, to) != (0.0, 0.0) {
                let into = if delayed { &mut *passing } else { &mut *out };
                into.add(from, at..(at + SUB).min(n), (was, to));
            }
        }
        if delayed {
            self.late.run(&mut passing.l[..n], &mut passing.r[..n]);
            out.add(passing, 0..n, (1.0, 1.0));
        }
        true
    }
}

impl KeyIn {
    /// Fetches the block's sidechain; false when it is silent.
    fn fetch(&mut self, sound: Option<&Stereo>, n: usize) -> bool {
        match sound {
            Some(s) => {
                self.buf.l[..n].copy_from_slice(&s.l[..n]);
                self.buf.r[..n].copy_from_slice(&s.r[..n]);
                self.quiet = 0;
            }
            None => {
                self.buf.clear(n);
                self.quiet = self.quiet.saturating_add(n);
            }
        }
        self.late.run(&mut self.buf.l[..n], &mut self.buf.r[..n]);
        self.quiet < self.late.frames().saturating_add(n)
    }
}

impl Node {
    fn run<'a>(
        &mut self,
        sound: impl Fn(From, Option<usize>) -> Option<(&'a Stereo, Option<&'a [f32; STEPS]>)>,
        tempo: &TempoMap,
        clock: Clock,
        n: usize,
    ) {
        self.strip.buf.clear(n);
        let mut fed = false;
        for x in &mut self.inputs {
            fed |= x.mix(sound(x.from, x.send), n, &mut self.strip.buf, &mut self.passing);
        }
        for k in &mut self.keys {
            fed |= k.fetch(sound(k.from, None).map(|s| s.0), n);
        }
        if fed {
            self.still = 0;
        } else if self.still >= self.strip.tail() {
            if !self.quiet {
                self.quiet = true;
                let copies = self.input.iter_mut().chain(&mut self.dry);
                copies.chain([&mut self.strip.buf]).for_each(|b| b.clear(BLOCK));
            }
            self.strip.rest(n);
            return;
        }
        self.quiet = false;
        if let Some(copy) = &mut self.input {
            copy.set(&self.strip.buf, 0..n);
        }
        let mut loudest = 0.0f32;
        for (step, from) in (0..n).step_by(SUB).enumerate() {
            let at = from..(from + SUB).min(n);
            if clock.playing {
                for (late, lane) in &mut self.lanes {
                    turn(&mut self.strip, lane.param, lane.value_at(clock.heard(from, *late) as f64));
                }
            }
            for (levels, s) in self.sends.iter_mut().zip(&self.strip.sends) {
                levels[step] = s.level;
            }
            let keys = &self.keys;
            let key = |slot: usize, _| {
                let k = keys.iter().find(|k| k.slot == slot)?;
                Some((&k.buf.l[at.clone()], &k.buf.r[at.clone()]))
            };
            self.strip.run_inserts(at.clone(), key, transport(tempo, clock, from, self.late));
            if !fed {
                let b = &self.strip.buf;
                loudest = loudest.max(peak(&b.l[at.clone()])).max(peak(&b.r[at.clone()]));
            }
            if let Some(copy) = &mut self.dry {
                copy.set(&self.strip.buf, at.clone());
            }
            self.strip.fader(at, self.heard);
        }
        if !fed {
            self.still = if loudest < SILENT { self.still.saturating_add(n) } else { 0 };
        }
    }
}
