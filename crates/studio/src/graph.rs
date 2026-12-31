//! The song as the audio thread runs it, built from a [`Project`] on another thread: a source per track (its notes and
//! clips) and a strip per track, bus and the master. Each is a task that starts once what it hears is done, on one
//! core or several, and hears its inputs in one fixed order: the sound is the same to the last bit either way.

use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use crate::automation::{self, Compiled};
use crate::figure::{Keys, Now};
use crate::fx::{KeyTap, Transport};
use crate::instrument::{Instrument, Kind};
use crate::loudness::peak_of;
use crate::meters::Meters;
use crate::mixer::{Late, SUB, Stereo, StripNode, build_strip};
use crate::param::{ParamId, STRIP_TRIM, Slot, WHEEL};
use crate::pool::{Plan, Pool};
use crate::project::{Clip, ClipBody, Output, Pattern, Project, Strip, Track, TrackSource};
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
/// Frames of silence a strip waits at most for its effects to let go: a gate never does.
const SETTLES: usize = 144_000;
/// How much of a jump in the sound is left after each frame: gone in about 3 ms.
const FADE: f32 = 0.96;
/// How many events back to look for notes that still sound at a place played from.
const CHASED: usize = 4096;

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

/// Smooths over a place where the sound was cut: the step it would make there fades away over what follows.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Mend {
    /// The last frame put out, and whether the next one does not follow from it.
    last: [f32; 2],
    cut: bool,
    step: [f32; 2],
}

impl Mend {
    /// Cut here: what comes next is led into from the last frame.
    pub(crate) fn cut(&mut self) {
        self.cut = true;
    }

    /// Whether silence would pass through unchanged.
    fn still(&self) -> bool {
        self.step == [0.0; 2] && (!self.cut || self.last == [0.0; 2])
    }

    pub(crate) fn run(&mut self, left: &mut [f32], right: &mut [f32]) {
        let cut = std::mem::take(&mut self.cut);
        for (side, x) in [left, right].into_iter().enumerate() {
            let (Some(&first), step) = (x.first(), &mut self.step[side]) else { return };
            if cut {
                *step = self.last[side] - first;
            }
            if *step != 0.0 {
                for v in x.iter_mut() {
                    *v += *step;
                    *step *= FADE;
                }
                if step.abs() < 1e-5 {
                    *step = 0.0;
                }
            }
            self.last[side] = x[x.len() - 1];
        }
    }
}

/// What an instrument is, to tell whether an edit left it the same one.
#[derive(Debug, PartialEq)]
enum Same {
    /// Its kind, the samples it plays by address (a kept instrument holds them, so no other can be there), and
    /// how many of it a shape is around, 0 for none.
    BuiltIn(Kind, Vec<usize>, usize),
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    Plugin(crate::fx::PluginRef),
}

/// A track's notes and clips.
#[derive(Debug)]
struct Source {
    id: u16,
    play: Option<(Box<dyn Instrument>, Same)>,
    wheels: Box<Wheels>,
    /// The keys played live, on their way through the track's chord and arpeggio.
    keys: Box<Keys>,
    /// The instrument's knobs as they stand.
    values: Vec<f32>,
    /// Its shape's, while it has one.
    shape: Vec<f32>,
    late: usize,
    events: Arc<[Event]>,
    cursor: usize,
    /// Keys the events hold down, one bit each.
    held: u128,
    spans: Vec<Span>,
    lanes: Vec<Compiled>,
    out: Stereo,
    /// The instrument's outputs past the first that go to other strips.
    extras: Vec<Stereo>,
    /// The track's own fader over each of those, which never pass its strip, and the automation of its knobs.
    faders: Vec<StripNode>,
    /// All its outputs together before any fader, where there are more than one: what a sidechain on it hears.
    whole: Option<Stereo>,
    rides: Vec<Compiled>,
    /// `out` and `extras` are all zeros.
    quiet: bool,
    /// Audio clips heard in the last block.
    clips: usize,
    /// The clips' own cuts: a stop, a jump, or an edit of the one that sounds.
    mend: Mend,
}

/// What bends an instrument's notes: every key's own bend, pressure and modulation, and the wheels over them all.
#[derive(Debug)]
struct Wheels {
    /// Keys struck since the instrument was last silent, one bit each: some ring on after they are let go.
    struck: u128,
    moves: [[f32; 3]; 128],
    /// Semitones, by [`WHEEL`] and the one after it.
    by: [f32; 2],
}

impl Wheels {
    const REST: Self = Self { struck: 0, moves: [[0.0; 3]; 128], by: [0.0; 2] };

    fn tell(&self, i: &mut dyn Instrument, key: u8) {
        let [bend, pressure, slide] = self.moves[usize::from(key & 127)];
        i.expression(key, bend + self.by[0] + self.by[1], pressure, slide);
    }

    /// A key struck just now, which stands where the instrument has it unless something moves it.
    fn strike(&mut self, i: &mut dyn Instrument, key: u8, moves: [f32; 3]) {
        self.struck |= 1 << (key & 127);
        self.moves[usize::from(key & 127)] = moves;
        if moves != [0.0; 3] || self.by != [0.0; 2] {
            self.tell(i, key);
        }
    }

    /// The sounding note of `e`'s key, moved to where a slide has it.
    fn slide(&mut self, i: &mut dyn Instrument, e: &Event) {
        self.moves[usize::from(e.key & 127)] = [e.bend, e.mod_y, e.modulation];
        self.tell(i, e.key);
        i.pan(e.key, e.pan);
    }

    fn turn(&mut self, i: &mut dyn Instrument, wheel: usize, v: f32) {
        if self.by[wheel] == v {
            return;
        }
        self.by[wheel] = v;
        let mut left = self.struck;
        while left != 0 {
            self.tell(i, left.trailing_zeros() as u8);
            left &= left - 1;
        }
    }
}

/// Where on another strip an input or a sidechain listens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum From {
    /// A track's own sound.
    Source(usize),
    /// The second number of the outputs past the first of a track's instrument.
    Extra(usize, usize),
    /// All the outputs of a track's instrument.
    Whole(usize),
    /// What a strip hears, before its effects.
    Input(usize),
    /// After its effects, before its fader.
    Dry(usize),
    Out(usize),
}

impl From {
    /// Straight from a track's instrument, before any strip.
    fn raw(self) -> bool {
        matches!(self, Self::Source(_) | Self::Extra(..) | Self::Whole(_))
    }

    fn strip(self) -> usize {
        match self {
            Self::Source(i) | Self::Extra(i, _) | Self::Whole(i) | Self::Input(i) | Self::Dry(i) | Self::Out(i) => i,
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

/// A sidechain on its way to a slot or a follower.
#[derive(Debug)]
struct KeyIn {
    ear: usize,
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
    /// A sound from outside for the next block, and the strip that hears it.
    outside: Stereo,
    heard_by: Option<u16>,
    taps: Vec<(From, usize)>,
}

/// The notes of each track as they were last laid out, for the next graph: an edit lays out anew only what it changed.
#[derive(Debug, Default)]
pub(crate) struct Laid {
    tempo: Option<TempoMap>,
    tracks: HashMap<u16, LaidTrack>,
}

/// A track's events, and what they were laid out from.
#[derive(Debug)]
struct LaidTrack {
    clips: Vec<Clip>,
    patterns: Vec<Pattern>,
    events: Arc<[Event]>,
}

impl Laid {
    /// Drops what belongs to another tempo, or to tracks that are gone.
    fn start(&mut self, p: &Project, tempo: &TempoMap) {
        if self.tempo.as_ref() != Some(tempo) {
            self.tracks.clear();
            self.tempo = Some(tempo.clone());
        }
        self.tracks.retain(|id, _| p.tracks.iter().any(|t| t.id == *id));
    }

    fn events(&mut self, t: &Track, patterns: &[Pattern], tempo: &TempoMap) -> Arc<[Event]> {
        let plays = |p: &&Pattern| t.clips.iter().any(|c| matches!(c.body, ClipBody::Pattern { id, .. } if id == p.id));
        let used = || patterns.iter().filter(plays);
        if let Some(l) = self.tracks.get(&t.id).filter(|l| l.clips == t.clips && l.patterns.iter().eq(used())) {
            return l.events.clone();
        }
        let laid = LaidTrack {
            clips: t.clips.clone(),
            patterns: used().cloned().collect(),
            events: events(t, patterns, tempo).into(),
        };
        self.tracks.entry(t.id).insert_entry(laid).get().events.clone()
    }
}

/// The fader of `t`'s strip alone, for an output that goes elsewhere.
fn bare_fader(t: &Track, p: &Project, bank: &Bank, setup: &crate::Setup) -> StripNode {
    let Strip { gain_db, pan, width, flip, swap, mute, .. } = t.strip;
    build_strip(&Strip { gain_db, pan, width, flip, swap, mute, ..Strip::default() }, t.id, p, bank, setup)
}

fn instrument(t: &Track, bank: &Bank, setup: &crate::Setup) -> Option<(Box<dyn Instrument>, Same)> {
    match &t.source {
        TrackSource::Instrument(spec) => {
            let samples = spec.kind.samples().into_iter().filter_map(|s| bank.get(s)).map(|s| Arc::as_ptr(s).addr());
            Some((
                spec.build(bank, setup.sample_rate),
                Same::BuiltIn(spec.kind.clone(), samples.collect(), crate::instrument::shape::made(&spec.shape)),
            ))
        }
        TrackSource::Audio => None,
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        TrackSource::Plugin(p) => {
            let h = setup.plugins.hosted(crate::plugin::Place { strip: t.id, slot: Slot::Source })?;
            // Its state may have been kept anew since; what it is has not changed.
            Some((Box::new(h), Same::Plugin(crate::fx::PluginRef { state: None, ..p.clone() })))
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

/// A sidechain into ear `ear` of strip `to` ([`StripNode::ears`]).
#[derive(Clone, Copy, Debug)]
struct KeyRoute {
    from: From,
    to: usize,
    ear: usize,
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
        for (ear, k) in node.strip.ears() {
            let from = match k.tap {
                KeyTap::PreFx if k.from < node_tracks(nodes) => From::Whole(k.from),
                KeyTap::PreFx => From::Input(k.from),
                KeyTap::PostFx => From::Dry(k.from),
                KeyTap::PostFader => From::Out(k.from),
            };
            if from.raw() || joins(k.from, i) {
                keys.push(KeyRoute { from, to: i, ear });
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
        Self::build_on(p, bank, setup, &mut Laid::default())
    }

    /// Builds the graph with the notes `laid` has kept from the one before.
    pub(crate) fn build_on(p: &Project, bank: &Bank, setup: &crate::Setup, laid: &mut Laid) -> Self {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        setup.plugins.arrange(p, setup);
        let rate = setup.sample_rate;
        let mut tempo = p.tempo.clone();
        tempo.prepare(f64::from(rate));
        laid.start(p, &tempo);
        let tracks = p.tracks.iter().map(|t| (t.id, &t.strip));
        let strips: Vec<(u16, &Strip)> =
            tracks.chain(p.buses.iter().map(|b| (b.id, &b.strip))).chain([(0, &p.master)]).collect();
        let sources: Vec<Source> = p
            .tracks
            .iter()
            .map(|t| {
                let play = instrument(t, bank, setup);
                let (values, shape) = match &t.source {
                    TrackSource::Instrument(spec) => (
                        (0..spec.descs().len()).map(|i| spec.value(i)).collect(),
                        (0..).map_while(|i| spec.shaped(i)).collect(),
                    ),
                    _ => (Vec::new(), Vec::new()),
                };
                Source {
                    id: t.id,
                    late: play.as_ref().filter(|_| p.compensate).map_or(0, |(i, _)| i.latency()),
                    play,
                    wheels: Box::new(Wheels::REST),
                    keys: Box::new(Keys::new(t.figure, rate)),
                    values,
                    shape,
                    events: laid.events(t, &p.patterns, &tempo),
                    cursor: 0,
                    held: 0,
                    spans: spans(t, bank, &tempo, rate),
                    lanes: Vec::new(),
                    out: Stereo::new(BLOCK),
                    extras: t.outputs.iter().map(|_| Stereo::new(BLOCK)).collect(),
                    faders: t.outputs.iter().map(|_| bare_fader(t, p, bank, setup)).collect(),
                    whole: (!t.outputs.is_empty()).then(|| Stereo::new(BLOCK)),
                    rides: Vec::new(),
                    quiet: true,
                    clips: 0,
                    mend: Mend::default(),
                }
            })
            .collect();
        let mut nodes: Vec<Node> = strips
            .iter()
            .enumerate()
            .map(|(i, (id, s))| Node {
                strip: build_strip(s, *id, p, bank, setup),
                inputs: if i < sources.len() { vec![Input::new(From::Source(i), None, 1.0)] } else { Vec::new() },
                keys: Vec::new(),
                input: None,
                dry: None,
                sends: vec![[0.0; STEPS]; s.sends.len()],
                lanes: Vec::new(),
                late: 0,
                heard: true,
                // Nothing was in it yet, so it sleeps unless it sounds by itself.
                still: usize::MAX / 2,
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
        for (i, t) in p.tracks.iter().enumerate() {
            for (k, id) in t.outputs.iter().enumerate() {
                // An output to a strip that is gone stays with its track.
                let to = strips.iter().position(|s| s.0 == *id).unwrap_or(i);
                nodes[to].inputs.push(Input::new(From::Extra(i, k), None, 1.0));
            }
        }
        for &KeyRoute { from, to: i, ear } in &keys {
            nodes[i].keys.push(KeyIn { ear, from, late: Late::new(0), buf: Stereo::new(BLOCK), quiet: usize::MAX });
        }
        let edges: Vec<(usize, usize)> = {
            let all = nodes.iter().enumerate().flat_map(|(i, n)| {
                n.inputs.iter().map(|x| x.from).chain(n.keys.iter().map(|k| k.from)).map(move |f| (f, i))
            });
            let task = |i: usize| sources.len() + i;
            all.map(|(f, i)| (if f.raw() { f.strip() } else { task(f.strip()) }, task(i))).collect()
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
            outside: Stereo::new(BLOCK),
            heard_by: None,
            taps: Vec::new(),
            tempo,
        };
        let order: Vec<usize> = g.plan.order().filter_map(|t| t.checked_sub(g.sources.len())).collect();
        order.into_iter().for_each(|i| g.settle_late(i));
        g.solo(&routes);
        let heard = g.nodes.iter().flat_map(|n| n.inputs.iter().map(|x| x.from).chain(n.keys.iter().map(|k| k.from)));
        for f in heard.collect::<Vec<_>>() {
            // A copy where something listens before a strip's fader or its effects.
            let copy = match f {
                From::Input(i) => &mut g.nodes[i].input,
                From::Dry(i) => &mut g.nodes[i].dry,
                _ => continue,
            };
            copy.get_or_insert_with(|| Stereo::new(BLOCK));
        }
        g.automate(automation::compile(strips.iter().flat_map(|s| &s.1.automation), |id| p.value_of(id)));
        let at = |t: i64| g.tempo.sample_at(t as f64).round().max(0.0) as u64;
        g.looped = p.looped.filter(|(a, b)| b > a).map(|(a, b)| (at(a), at(b)));
        g
    }

    /// How late the sound at `f` is, once its strip's own lateness is known.
    fn late_at(&self, f: From) -> usize {
        match f {
            From::Source(i) | From::Extra(i, _) | From::Whole(i) => self.sources[i].late,
            From::Input(i) => self.nodes[i].late,
            From::Dry(i) | From::Out(i) => self.nodes[i].late + self.nodes[i].strip.latency(),
        }
    }

    /// Makes strip `i` wait for the latest of what it hears, and holds the rest back to match.
    fn settle_late(&mut self, i: usize) {
        let n = &self.nodes[i];
        let inputs = n.inputs.iter().map(|x| self.late_at(x.from));
        let keys = n.keys.iter().map(|k| self.late_at(k.from).saturating_sub(n.strip.key_latency(k.ear)));
        let late = inputs.chain(keys).max().unwrap_or(0);
        let inputs: Vec<usize> = n.inputs.iter().map(|x| late - self.late_at(x.from)).collect();
        let key = |k: &KeyIn| late + n.strip.key_latency(k.ear) - self.late_at(k.from);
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
        // A soloed track is heard through the strips its instrument's other outputs go to, too.
        let alone = |x: &Input| matches!(x.from, From::Extra(t, _) if soloed[t]);
        let fed: Vec<bool> = self.nodes.iter().zip(&soloed).map(|(n, s)| *s || n.inputs.iter().any(alone)).collect();
        let (up, down) = (along(routes, &soloed, true), along(routes, &fed, false));
        let master = self.nodes.len() - 1;
        self.nodes.iter_mut().for_each(|n| n.heard = false);
        self.nodes[master].heard = true;
        for i in 0..self.nodes.len() {
            for x in 0..self.nodes[i].inputs.len() {
                let from = self.nodes[i].inputs[x].from;
                let open = match from {
                    From::Extra(t, _) => soloed[t] || up[i],
                    _ => from.raw() || down[from.strip()] || up[i],
                };
                let input = &mut self.nodes[i].inputs[x];
                input.open = open;
                input.level = if open { input.level } else { 0.0 };
                if open && !from.raw() {
                    self.nodes[from.strip()].heard = true;
                }
            }
        }
    }

    /// Gives each source and strip the automation of its knobs.
    fn automate(&mut self, lanes: Vec<Compiled>) {
        for lane in lanes {
            let id = lane.param;
            if matches!(id.slot, Slot::Source | Slot::Shape) {
                if let Some(s) = self.sources.iter_mut().find(|s| s.id == id.strip) {
                    s.lanes.push(lane);
                }
                continue;
            }
            if id.slot == Slot::Strip
                && let Some(s) = self.sources.iter_mut().find(|s| s.id == id.strip && !s.faders.is_empty())
            {
                s.rides.push(lane.clone());
            }
            let Some(n) = self.nodes.iter_mut().find(|n| n.strip.id == id.strip) else { continue };
            let before = match id.slot {
                Slot::Insert(slot) => n.strip.held_before(usize::from(slot)),
                _ if id.index == STRIP_TRIM => 0,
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
                    From::Source(s) | From::Extra(s, _) | From::Whole(s) => self.needed[s] = true,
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
            s.hush_notes();
            s.keys.hush();
        }
    }

    /// Jumps from the loop's end `b` back to its start `a`, leading out of clips it cuts through; one that ends or
    /// starts with the loop is left as it is.
    pub(crate) fn wrap(&mut self, (a, b): (u64, u64)) {
        self.seek(a);
        let through = |s: &Span, at: u64| s.start < at && at < s.end;
        for s in &mut self.sources {
            if s.spans.iter().any(|x| through(x, a) || through(x, b)) {
                s.mend.cut();
            }
        }
    }

    /// Leads out of clips that a stop or a jump cuts short.
    pub(crate) fn cut(&mut self) {
        self.sources.iter_mut().for_each(|s| s.mend.cut());
    }

    /// Starts the notes that began before `pos` and still sound there, for playing from the middle of a song.
    pub(crate) fn chase(&mut self, pos: u64) {
        self.sources.iter_mut().for_each(|s| s.chase(pos));
    }

    fn source_mut(&mut self, track: u16) -> Option<&mut Source> {
        self.sources.iter_mut().find(|s| s.id == track)
    }

    /// A key played live, from the next frame on: through the track's chord and arpeggio.
    pub fn note(&mut self, track: u16, key: u8, velocity: f32) {
        if let Some(s) = self.source_mut(track) {
            if velocity > 0.0 { s.keys.press(key, velocity) } else { s.keys.release(key, true) }
        }
    }

    /// A key let go that no arpeggio is to hold on.
    pub fn let_go(&mut self, track: u16, key: u8) {
        if let Some(s) = self.source_mut(track) {
            s.keys.release(key, false);
        }
    }

    pub fn expression(&mut self, track: u16, key: u8, bend: f32, pressure: f32, slide: f32) {
        if let Some(Source { keys, wheels, play: Some((i, _)), .. }) = self.source_mut(track) {
            keys.moved(key, [bend, pressure, slide], |key, moves| {
                wheels.moves[usize::from(key & 127)] = moves;
                wheels.tell(i.as_mut(), key);
            });
        }
    }

    /// The music stopped: every note let go, pedals and arpeggios too.
    pub fn quiet(&mut self) {
        for s in &mut self.sources {
            s.held = 0;
            s.keys.clear();
            if let Some((i, _)) = &mut s.play {
                i.quiet();
            }
        }
    }

    pub fn set_param(&mut self, id: ParamId, v: f32) {
        match id.slot {
            Slot::Source | Slot::Shape => {
                if let Some(s) = self.sources.iter_mut().find(|s| s.id == id.strip) {
                    s.set(id, v);
                }
            }
            _ => {
                if let Some(n) = self.nodes.iter_mut().find(|n| n.strip.id == id.strip) {
                    turn(&mut n.strip, id, v);
                }
                if let Some(s) = self.sources.iter_mut().find(|s| s.id == id.strip) {
                    s.ride(id, v);
                }
            }
        }
    }

    /// Goes on from `old`, the graph before an edit, both at the same place in the song (`pos` here and `was` there):
    /// what is still there keeps sounding. False when something that sounded is not.
    pub(crate) fn adopt(&mut self, old: &mut Graph, pos: u64, was: u64) -> bool {
        let mut whole = self.latency() == old.latency();
        for (i, s) in self.sources.iter_mut().enumerate() {
            // Mostly at the same place still.
            let at = if old.sources.get(i).is_some_and(|o| o.id == s.id) { Some(i) } else { None };
            if let Some(o) = at.or_else(|| old.sources.iter().position(|o| o.id == s.id)) {
                s.adopt(&mut old.sources[o], pos, was);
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
                if let Some(o) = was.keys.iter_mut().find(|o| o.ear == k.ear && o.late.frames() == k.late.frames()) {
                    std::mem::swap(&mut k.late, &mut o.late);
                    k.quiet = o.quiet;
                }
            }
            whole &= new.strip.adopt(&mut was.strip) || was.quiet;
            new.still = was.still;
            was.quiet = true;
            whole &= was.inputs.iter().all(|y| y.quiet > 0);
        }
        whole && old.nodes.iter().all(|n| n.quiet)
    }

    /// Every strip's levels and slot readings.
    pub(crate) fn report(&mut self, meters: &Meters) {
        self.nodes.iter_mut().for_each(|n| meters.put_strip(&mut n.strip, n.late));
    }

    /// What strip `id` put out in the last block.
    pub(crate) fn heard(&self, id: u16) -> Option<(&[f32], &[f32])> {
        let n = if id == 0 { self.nodes.last() } else { self.nodes.iter().find(|n| n.strip.id == id) };
        n.map(|n| (&n.strip.buf.l[..], &n.strip.buf.r[..]))
    }

    /// What strip `id` put out in the last block, and how many frames late it is.
    pub(crate) fn put_out(&self, id: u16) -> Option<(&[f32], &[f32], usize)> {
        let i = self.nodes.iter().position(|n| n.strip.id == id)?;
        let b = &self.nodes[i].strip.buf;
        Some((&b.l, &b.r, self.late_at(From::Out(i))))
    }

    /// Plays `left` and `right` into strip `id` in the next block, which is as long.
    pub(crate) fn outside(&mut self, id: u16, left: &[f32], right: &[f32]) {
        self.heard_by = Some(id);
        self.outside.l[..left.len()].copy_from_slice(left);
        self.outside.r[..right.len()].copy_from_slice(right);
    }

    /// The master's last block.
    pub(crate) fn out(&self) -> (&[f32], &[f32]) {
        self.heard(0).unwrap_or_default()
    }

    /// The first `n` frames of the master's last block, to finish in place.
    pub(crate) fn out_mut(&mut self, n: usize) -> (&mut [f32], &mut [f32]) {
        match self.nodes.last_mut() {
            Some(m) => (&mut m.strip.buf.l[..n], &mut m.strip.buf.r[..n]),
            None => Default::default(),
        }
    }

    /// The voices and audio clips sounding now, on every track together.
    pub(crate) fn voices(&self) -> usize {
        self.sources.iter().map(|s| s.clips + s.play.as_ref().map_or(0, |(i, _)| i.voices())).sum()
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
            (n.strip.id, took(sources + i).saturating_add(own))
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
            outside: self.heard_by.take().map(|id| (id, &self.outside)),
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
    outside: Option<(u16, &'a Stereo)>,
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
                if f.raw() {
                    let s = self.sources.add(f.strip());
                    let at = match f {
                        From::Extra(_, k) => &(&(*s).extras)[k],
                        From::Whole(_) => (*s).whole.as_ref().unwrap_or(&(*s).out),
                        _ => &(*s).out,
                    };
                    return (!(*s).quiet).then_some((at, None));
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
        let outside = self.outside.filter(|o| o.0 == node.strip.id).map(|o| o.1);
        node.run(sound, outside, self.tempo, clock, n);
    }
}

/// Turns one of a strip's own knobs or its effects'.
fn turn(strip: &mut StripNode, id: ParamId, v: f32) {
    match id.slot {
        Slot::Strip => strip.set(id.index, v),
        Slot::Insert(n) => strip.set_insert(usize::from(n), id.index, v),
        Slot::Source | Slot::Shape => {}
    }
}

fn transport(tempo: &TempoMap, clock: Clock, offset: usize, late: usize) -> Transport {
    let tick = tempo.tick_at(clock.heard(offset, late) as f64);
    Transport {
        bpm: tempo.bpm_at(tick as i64),
        beat: (tick + tempo.origin as f64) / PPQ as f64,
        playing: clock.playing,
    }
}

/// Plays the note `e` starts, with its own bend, modulations and pan, on its own channel.
fn start(src: &mut dyn Instrument, wheels: &mut Wheels, e: &Event) {
    if e.channel > 0 {
        src.channel(e.key, e.channel - 1);
    }
    src.note_on(e.key, e.velocity);
    wheels.strike(src, e.key, [e.bend, e.mod_y, e.modulation]);
    if e.pan != 0.0 {
        src.pan(e.key, e.pan);
    }
}

impl Source {
    /// Turns a knob of the track's strip for the outputs that go elsewhere, which only its fader reaches.
    fn ride(&mut self, id: ParamId, v: f32) {
        if id.slot == Slot::Strip {
            self.faders.iter_mut().for_each(|f| f.set(id.index, v));
        }
    }

    /// Turns a knob of its instrument, or of the shape around that.
    fn set(&mut self, id: ParamId, v: f32) {
        let Some((i, _)) = &mut self.play else { return };
        let k = usize::from(id.index);
        if id.slot == Slot::Source && id.index >= WHEEL {
            return self.wheels.turn(i.as_mut(), k - usize::from(WHEEL), v);
        }
        let kept = if id.slot == Slot::Shape {
            i.shape(k, v);
            self.shape.get_mut(k)
        } else {
            i.set(k, v);
            self.values.get_mut(k)
        };
        if let Some(kept) = kept {
            *kept = v;
        }
    }

    /// Whether anything sounds or starts in the `n` frames from `clock`.
    fn sounds(&self, clock: Clock, n: usize) -> bool {
        let end = clock.pos + n as u64;
        let from = clock.heard(0, self.late);
        !self.mend.still()
            || self.play.as_ref().is_some_and(|(i, _)| !i.idle() || self.keys.busy())
            || clock.playing
                && (self.events.get(self.cursor).is_some_and(|e| e.at < end)
                    || self.spans.iter().take_while(|s| s.start < end).any(|s| s.end > from))
    }

    fn run(&mut self, tempo: &TempoMap, clock: Clock, n: usize) {
        self.clips = 0;
        if !self.sounds(clock, n) {
            if !self.quiet {
                self.hush(BLOCK);
                self.quiet = true;
            }
            self.wheels.struck = 0;
            return;
        }
        self.hush(n);
        for from in (0..n).step_by(SUB) {
            let to = (from + SUB).min(n);
            if clock.playing {
                let tick = tempo.tick_at(clock.heard(from, 0) as f64);
                for i in 0..self.lanes.len() {
                    if let Some(v) = self.lanes[i].step(tick) {
                        self.set(self.lanes[i].param, v);
                    }
                }
            }
            if let Some((i, _)) = &mut self.play {
                i.transport(transport(tempo, clock, from, 0));
            }
            self.notes(tempo, clock, from, to);
            if clock.playing {
                self.clips(clock.heard(from, self.late), from, to);
            }
            for i in 0..self.rides.len() {
                let at = clock.playing.then(|| tempo.tick_at(clock.heard(from, self.late) as f64));
                if let Some(v) = at.and_then(|tick| self.rides[i].step(tick)) {
                    self.ride(self.rides[i].param, v);
                }
            }
            if let Some(whole) = &mut self.whole {
                whole.set(&self.out, from..to);
                self.extras.iter().for_each(|x| whole.add(x, from..to, (1.0, 1.0)));
            }
            for (x, f) in self.extras.iter_mut().zip(&mut self.faders) {
                std::mem::swap(x, &mut f.buf);
                f.fader(from..to, true);
                std::mem::swap(x, &mut f.buf);
            }
        }
        self.mend.run(&mut self.out.l[..n], &mut self.out.r[..n]);
        let silent = |s: &Stereo| peak_of(&s.l[..n]).max(peak_of(&s.r[..n])) == 0.0;
        self.quiet = silent(&self.out) && self.extras.iter().chain(&self.whole).all(silent);
        if self.quiet {
            self.hush(BLOCK);
        }
    }

    fn hush(&mut self, n: usize) {
        self.extras.iter_mut().chain(&mut self.whole).chain([&mut self.out]).for_each(|s| s.clear(n));
    }

    /// Lets every note of the instrument go.
    fn hush_notes(&mut self) {
        self.held = 0;
        if let Some((i, _)) = &mut self.play {
            i.all_off();
        }
    }

    /// The frames `from..to` of the instrument, each note at its exact frame: the written ones and those the keys
    /// played live make.
    fn notes(&mut self, tempo: &TempoMap, clock: Clock, mut from: usize, to: usize) {
        let Some((src, _)) = &mut self.play else { return };
        let (first, end) = (from, clock.pos + to as u64);
        let busy = self.keys.busy();
        let now = Now { tempo, clock, from, frames: to - from };
        let mut live = busy.then(|| self.keys.play(&now)).into_iter().flatten().peekable();
        loop {
            let e = self.events.get(self.cursor).filter(|e| clock.playing && e.at < end);
            let at = e.map(|e| (e.at.saturating_sub(clock.pos) as usize).clamp(from, to));
            let key = live.next_if(|d| at.is_none_or(|at| first + d.at < at));
            let Some(at) = key.map(|d| first + d.at).or(at) else { break };
            if at > from {
                src.render_split(&mut self.out, &mut self.extras, from..at);
                from = at;
            }
            if let Some(d) = key {
                if d.velocity > 0.0 {
                    src.note_on(d.key, d.velocity);
                    self.wheels.strike(src.as_mut(), d.key, d.moves);
                } else {
                    src.note_off(d.key);
                }
                continue;
            }
            let Some(e) = e else { break };
            if e.moves {
                self.wheels.slide(src.as_mut(), e);
            } else if e.velocity > 0.0 {
                start(src.as_mut(), &mut self.wheels, e);
                self.held |= 1 << (e.key & 127);
            } else {
                if e.release != 0.5 {
                    // A quarter of the instrument's own release at the fastest, four times it at the slowest.
                    src.hurry(e.key, 4.0f32.powf(e.release * 2.0 - 1.0) - 1.0);
                }
                src.note_off(e.key);
                self.held &= !(1 << (e.key & 127));
            }
            self.cursor += 1;
        }
        if to > from {
            src.render_split(&mut self.out, &mut self.extras, from..to);
        }
    }

    /// The audio clips from sample `pos` of the song, over the frames `from..to`.
    fn clips(&mut self, pos: u64, from: usize, to: usize) {
        let end = pos + (to - from) as u64;
        let mut heard = 0;
        for s in self.spans.iter().take_while(|s| s.start < end).filter(|s| s.end > pos) {
            s.mix(pos, &mut self.out.l[from..to], &mut self.out.r[from..to]);
            heard += 1;
        }
        self.clips = self.clips.max(heard);
    }

    fn chase(&mut self, pos: u64) {
        let Some((src, _)) = &mut self.play else { return };
        let mut seen = 0u128;
        // Where a slide has a key by then.
        let mut slid: [Option<&Event>; 128] = [None; 128];
        for e in self.events[..self.cursor].iter().rev().take(CHASED) {
            let (bit, slid) = (1 << (e.key & 127), &mut slid[usize::from(e.key & 127)]);
            if e.moves {
                *slid = slid.or(Some(e));
                continue;
            }
            if seen & bit == 0 && e.velocity > 0.0 && e.at < pos {
                start(src.as_mut(), &mut self.wheels, e);
                if let Some(e) = slid {
                    self.wheels.slide(src.as_mut(), e);
                }
                self.held |= bit;
            }
            seen |= bit;
        }
    }

    /// Goes on from `old`, this track before an edit: its instrument sounds on where it is still the same one, and
    /// so do its clips; `pos` here is `was` there.
    fn adopt(&mut self, old: &mut Source, pos: u64, was: u64) {
        let playing = |s: &Span, at: u64| s.start <= at && at < s.end;
        self.mend = old.mend;
        let (a, b) = (self.spans.iter().filter(|s| playing(s, pos)), old.spans.iter().filter(|s| playing(s, was)));
        if !(pos == was && a.clone().count() == b.clone().count() && a.zip(b).all(|(a, b)| a.same(b))) {
            self.mend.cut();
        }
        for (f, o) in self.faders.iter_mut().zip(&mut old.faders) {
            // They hold no effects, so there is always all of it to take over.
            f.adopt(o);
        }
        self.voices(old);
    }

    /// Takes the instrument over from `old` where it is the same one, with its voices.
    fn voices(&mut self, old: &mut Source) {
        if self.play.is_none() && old.play.is_none() {
            old.quiet = true;
        }
        let same = matches!((&self.play, &old.play), (Some((_, a)), Some((_, b))) if a == b);
        std::mem::swap(&mut self.keys, &mut old.keys);
        self.keys.take_up(old.keys.figure(), same);
        if !same {
            return;
        }
        // A plugin that has loaded since runs on behind the new hold on it, which knows its delay.
        if self.late == old.late {
            std::mem::swap(&mut self.play, &mut old.play);
            std::mem::swap(&mut self.wheels, &mut old.wheels);
            // A line that still turns one does so before the next sound.
            (0..2).for_each(|w| self.set(ParamId::new(self.id, Slot::Source, WHEEL + w), 0.0));
        }
        for i in 0..self.values.len() {
            if self.values[i] != old.values[i] {
                self.set(ParamId::new(self.id, Slot::Source, i as u8), self.values[i]);
            }
        }
        for i in 0..self.shape.len() {
            if self.shape[i] != old.shape[i] {
                self.set(ParamId::new(self.id, Slot::Shape, i as u8), self.shape[i]);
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
        outside: Option<&Stereo>,
        tempo: &TempoMap,
        clock: Clock,
        n: usize,
    ) {
        self.strip.buf.clear(n);
        let mut fed = outside.is_some();
        if let Some(x) = outside {
            self.strip.buf.add(x, 0..n, (1.0, 1.0));
        }
        for x in &mut self.inputs {
            fed |= x.mix(sound(x.from, x.send), n, &mut self.strip.buf, &mut self.passing);
        }
        for k in &mut self.keys {
            fed |= k.fetch(sound(k.from, None).map(|s| s.0), n);
        }
        if fed {
            self.still = 0;
        } else if self.still >= self.strip.tail() && (self.still >= SETTLES || self.strip.settled()) {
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
                    if let Some(v) = lane.step(tempo.tick_at(clock.heard(from, *late) as f64)) {
                        turn(&mut self.strip, lane.param, v);
                    }
                }
            }
            for (levels, s) in self.sends.iter_mut().zip(&self.strip.sends) {
                levels[step] = s.level;
            }
            let keys = &self.keys;
            let key = |ear: usize| {
                let k = keys.iter().find(|k| k.ear == ear)?;
                Some((&k.buf.l[at.clone()], &k.buf.r[at.clone()]))
            };
            self.strip.run_inserts(at.clone(), key, transport(tempo, clock, from, self.late));
            if !fed {
                let b = &self.strip.buf;
                loudest = loudest.max(peak_of(&b.l[at.clone()])).max(peak_of(&b.r[at.clone()]));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::{Ease, Lane};
    use crate::fx::{EffectKind, EffectSpec};
    use crate::instrument::InstrumentSpec;
    use crate::param::{STRIP_GAIN, STRIP_MUTE};
    use crate::project::Send;
    use crate::rt_guard::assert_no_alloc;
    use crate::{Command, Note, Sample, Setup, Studio, connect, renders};

    const RATE: f32 = 48_000.0;

    /// A bank with a click (1), a steady level (2) and a kept tone (3).
    fn bank() -> Bank {
        let mut b = Bank::default();
        let mut click = vec![0.0; 4800];
        click[0] = 0.5;
        b.insert(1, Sample::mono(RATE, click));
        b.insert(2, Sample::mono(RATE, vec![0.25; 96_000]));
        b.insert(3, Sample::mono(RATE, (0..96_000).map(|i| (i as f32 * 0.05).sin() * 0.3).collect()));
        b
    }

    fn audio(p: &mut Project, name: &str, sample: u32, start: i64, len: i64) -> u16 {
        let t = p.add_track(name, TrackSource::Audio);
        p.track_mut(t).unwrap().clips.push(Clip::audio(start, len, sample));
        t
    }

    fn limiter() -> EffectSpec {
        EffectSpec::new(EffectKind::Limiter)
    }

    /// How late a limiter is.
    fn ahead() -> usize {
        limiter().build(RATE).unwrap().latency()
    }

    fn all(p: &Project, bank: &Bank, targets: &[Target], helpers: usize) -> Vec<Sample> {
        let setup = Setup { helpers: Some(helpers), ..Setup::new(RATE) };
        renders(p, bank, &setup, targets, (0, 2 * PPQ), 0.0, &mut |_| true).unwrap()
    }

    fn master(p: &Project, bank: &Bank) -> Vec<f32> {
        all(p, bank, &[Target::Master], 0).remove(0).left
    }

    /// Tracks of every kind through buses, sends, sidechains and effects.
    fn song() -> (Project, Bank) {
        let mut p = Project::new("Song");
        let bus = p.add_bus("Bus");
        let room = p.add_bus("Room");
        p.strip_mut(room).unwrap().inserts.push(EffectSpec::new(EffectKind::Reverb));
        let kick = audio(&mut p, "Kick", 1, 0, PPQ);
        for i in 0..6 {
            let notes = (0..8).map(|n| Note::new(n * PPQ / 4, PPQ / 5, 48 + i * 3, 0.8)).collect();
            let pat = p.add_pattern("Part", 2 * PPQ, notes);
            let kind = if i % 2 == 0 { Kind::Synth } else { Kind::Bass808 };
            let t = p.add_track("Part", TrackSource::Instrument(InstrumentSpec::new(kind)));
            let t = p.track_mut(t).unwrap();
            t.clips.push(Clip::pattern(0, 2 * PPQ, pat));
            t.strip.output = if i < 3 { Output::Bus(bus) } else { Output::Master };
            t.strip.sends.push(Send { bus: room, level_db: -9.0, pre_fader: i % 3 == 0 });
            let key_tap = if i == 1 { KeyTap::PostFader } else { KeyTap::PreFx };
            t.strip.inserts.push(EffectSpec {
                sidechain: Some(kick),
                key_tap,
                ..EffectSpec::new(EffectKind::Compressor)
            });
            if i == 4 {
                t.strip.inserts.push(limiter());
            }
        }
        p.master.inserts.push(limiter());
        (p, bank())
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_song_sounds_the_same_to_the_bit_on_one_core_or_several() {
        let (p, bank) = song();
        let targets = [Target::Master, Target::Stem(2), Target::Dry(5)];
        let alone = all(&p, &bank, &targets, 0);
        assert!(alone.iter().all(|s| s.left.iter().any(|v| v.abs() > 0.01)));
        for helpers in [1, 3] {
            assert!(all(&p, &bank, &targets, helpers) == alone, "{helpers} helpers");
        }
    }

    #[test]
    fn an_edit_lays_out_only_the_notes_it_changed() {
        let (p, _) = song();
        let mut tempo = p.tempo.clone();
        tempo.prepare(f64::from(RATE));
        let mut laid = Laid::default();
        let mut lay = |p: &Project, tempo: &TempoMap| {
            laid.start(p, tempo);
            let of = |t: &Track| laid.events(t, &p.patterns, tempo);
            p.tracks.iter().map(of).collect::<Vec<_>>()
        };
        let same = |a: &[Arc<[Event]>], b: &[Arc<[Event]>]| a.iter().zip(b).map(|(a, b)| Arc::ptr_eq(a, b)).collect();
        let first = lay(&p, &tempo);
        let kept: Vec<bool> = same(&first, &lay(&p, &tempo));
        assert!(kept.iter().all(|k| *k));
        let mut q = p.clone();
        q.patterns[2].notes[0].key += 1;
        let next = lay(&q, &tempo);
        // The kick is the first track; the third pattern belongs to the fourth.
        let kept: Vec<bool> = same(&first, &next);
        assert_eq!(kept, [true, true, true, false, true, true, true]);
        assert_eq!(next[3][..], events(&q.tracks[3], &q.patterns, &tempo));
        tempo.set(0, 99.0);
        let kept: Vec<bool> = same(&next, &lay(&q, &tempo));
        assert!(kept.iter().all(|k| !k), "a new tempo moves every note");
    }

    #[test]
    fn a_spread_block_allocates_nothing_and_reads_only_what_is_done() {
        let (p, bank) = song();
        let mut g = Graph::build(&p, &bank, &Setup::new(RATE));
        let (mut pool, _helpers) = crate::pool::pool(2, 64, None);
        assert_no_alloc(|| {
            for i in 0..3 {
                let clock = Clock { pos: i * 100, playing: true, wrapped: None };
                g.run(clock, 100, Some(&mut pool));
            }
        });
        assert!(g.out().0[..100].iter().any(|v| *v != 0.0));
        assert!(g.work() > 0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn what_is_late_meets_the_rest_in_time() {
        let mut p = Project::new("Late");
        let bank = bank();
        let bus = p.add_bus("Bus");
        let a = audio(&mut p, "Dry", 1, 0, PPQ);
        let b = audio(&mut p, "Limited", 1, 0, PPQ);
        let c = audio(&mut p, "Twice", 1, 0, PPQ);
        p.track_mut(b).unwrap().strip.inserts.push(limiter());
        p.track_mut(c).unwrap().strip.inserts.extend([limiter(), limiter()]);
        p.track_mut(c).unwrap().strip.output = Output::Bus(bus);
        p.track_mut(a).unwrap().strip.sends.push(Send { bus, level_db: 0.0, pre_fader: false });
        let g = Graph::build(&p, &bank, &Setup::new(RATE));
        assert!(ahead() > 0);
        assert_eq!(g.latency(), 2 * ahead());
        let out = master(&p, &bank);
        assert!((out[0] - 2.0).abs() < 1e-3, "all four paths at once: {:?}", &out[..4]);
        assert!(out[1..].iter().all(|v| v.abs() < 1e-3));
        // Each stem by itself is on time too, before and after its fader.
        for t in all(&p, &bank, &[Target::Stem(c), Target::Dry(b), Target::Stem(bus)], 0) {
            assert!(t.left[0] > 0.49, "{:?}", &t.left[..3]);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_sidechain_waits_for_the_slot_it_keys() {
        let mut p = Project::new("Key");
        let bank = bank();
        let key = audio(&mut p, "Key", 2, PPQ, PPQ / 2);
        p.track_mut(key).unwrap().strip.output = Output::None;
        let t = audio(&mut p, "Pad", 2, 0, 2 * PPQ);
        let gate = EffectSpec {
            sidechain: Some(key),
            key_tap: KeyTap::PostFader,
            params: vec![-40.0, 0.05, 5.0, 5.0, -80.0],
            ..EffectSpec::new(EffectKind::Gate)
        };
        p.track_mut(t).unwrap().strip.inserts.extend([limiter(), gate]);
        let out = master(&p, &bank);
        let opens = out.iter().position(|v| *v > 0.05).unwrap();
        assert!(opens.abs_diff(24_000) < 5, "with the key, though it passes a limiter first: {opens}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_fader_ride_stays_on_the_sound_it_was_drawn_over() {
        let mut p = Project::new("Ride");
        let bank = bank();
        let t = audio(&mut p, "Tone", 2, 0, 2 * PPQ);
        let strip = &mut p.track_mut(t).unwrap().strip;
        strip.inserts.extend((0..20).map(|_| limiter()));
        let mut lane = Lane::new(ParamId::new(t, Slot::Strip, STRIP_GAIN));
        lane.put(0, 0.0);
        lane.put(PPQ, -60.0);
        lane.points[0].ease = Ease::Hold;
        strip.automation.push(lane);
        assert!(20 * ahead() > 4 * SUB, "late enough to tell");
        let out = master(&p, &bank);
        let falls = out.iter().position(|v| *v < 0.2).unwrap();
        assert!(falls.abs_diff(24_000) <= 2 * SUB, "{falls}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn strips_feed_any_other_and_a_loop_is_left_out() {
        let mut p = Project::new("Routes");
        let bank = bank();
        let b = audio(&mut p, "B", 2, 0, PPQ);
        let a = audio(&mut p, "A", 2, 0, PPQ);
        let bus = p.add_bus("Bus");
        p.track_mut(a).unwrap().strip.output = Output::Bus(b);
        p.track_mut(b).unwrap().strip.output = Output::Bus(bus);
        // Back to where it came from: this send would never end.
        p.strip_mut(bus).unwrap().sends.push(Send { bus: a, level_db: 0.0, pre_fader: true });
        assert!((master(&p, &bank)[1000] - 0.5).abs() < 1e-4);
        p.strip_mut(bus).unwrap().output = Output::None;
        assert!(master(&p, &bank).iter().all(|v| *v == 0.0));
        p.strip_mut(bus).unwrap().output = Output::Bus(99);
        assert!((master(&p, &bank)[1000] - 0.5).abs() < 1e-4, "to the master when the strip is gone");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_solo_keeps_what_feeds_it_and_what_it_feeds() {
        let mut p = Project::new("Solo");
        let bank = bank();
        let (group, room) = (p.add_bus("Group"), p.add_bus("Room"));
        let a = audio(&mut p, "A", 2, 0, PPQ);
        let b = audio(&mut p, "B", 2, 0, PPQ);
        for t in [a, b] {
            p.track_mut(t).unwrap().strip.sends.push(Send { bus: room, level_db: 0.0, pre_fader: false });
        }
        p.track_mut(a).unwrap().strip.output = Output::Bus(group);
        let level = |p: &Project| master(p, &bank)[2000];
        assert!((level(&p) - 1.0).abs() < 1e-3);
        p.track_mut(a).unwrap().strip.solo = true;
        assert!((level(&p) - 0.5).abs() < 1e-3, "through its group and its room, without b's part of the room");
        p.track_mut(a).unwrap().strip.solo = false;
        p.strip_mut(group).unwrap().solo = true;
        assert!((level(&p) - 0.25).abs() < 1e-3, "what feeds the group, but only into it");
        assert!(
            (all(&p, &bank, &[Target::Stem(b)], 0)[0].left[2000] - 0.25).abs() < 1e-3,
            "a stem is never soloed out"
        );
    }

    fn play(engine: &mut crate::Engine, frames: usize) -> Vec<f32> {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        assert_no_alloc(|| {
            for (l, r) in l.chunks_mut(256).zip(r.chunks_mut(256)) {
                engine.process_planar(l, r);
            }
        });
        l
    }

    fn live(p: &Project, bank: &Bank) -> (Studio, crate::Engine) {
        let (s, e) = connect(p, bank, Setup { helpers: Some(0), ..Setup::new(RATE) });
        s.play();
        (s, e)
    }

    fn quiet(e: &crate::Engine, id: u16) -> bool {
        e.graph().nodes.iter().find(|n| n.strip.id == id).unwrap().quiet
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn silent_strips_sleep_and_wake_with_the_sound() {
        let mut p = Project::new("Sleep");
        let bank = bank();
        let t = audio(&mut p, "Click", 1, 0, PPQ / 8);
        let spec =
            EffectSpec { params: vec![375.0, 0.0, 0.0, 0.0, 20_000.0, 1.0], ..EffectSpec::new(EffectKind::Delay) };
        p.track_mut(t).unwrap().strip.inserts.push(spec);
        p.track_mut(t).unwrap().clips.push(Clip::audio(40 * PPQ, PPQ / 8, 1));
        let (_s, mut e) = live(&p, &bank);
        let out = play(&mut e, 48_000);
        assert!(out[18_000].abs() > 0.1, "the echo comes though all was silent before it");
        play(&mut e, 480_000);
        assert!(quiet(&e, t) && quiet(&e, 0), "rung out");
        assert_eq!(e.position(), 528_000);
        let out = play(&mut e, 480_000);
        let echo = 960_000 + 18_000 - 528_000;
        assert!(out[echo].abs() > 0.1, "awake for the next");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_compressor_lets_go_while_nothing_plays() {
        // A hit two seconds after a loud sound is as loud as one with nothing before it.
        let hit = |after_loud: bool| {
            let mut p = Project::new("Let go");
            let t = audio(&mut p, "Hit", 1, 4 * PPQ, PPQ / 8);
            if after_loud {
                p.track_mut(t).unwrap().clips.insert(0, Clip::audio(0, PPQ / 2, 3));
            }
            let mut comp = EffectSpec::new(EffectKind::Compressor);
            // Every sound turned far down, and let go in a tenth of a second or so.
            comp.params = vec![-50.0, 20.0, 1.0, 100.0, 0.0, 0.0, 1.0, 20.0, 0.0, 0.0];
            p.track_mut(t).unwrap().strip.inserts.push(comp);
            let (_s, mut e) = live(&p, &bank());
            let out = play(&mut e, 240_000);
            assert!(quiet(&e, t), "and it sleeps in the end");
            out[95_000..100_000].iter().fold(0.0f32, |m, x| m.max(x.abs()))
        };
        let (alone, after) = (hit(false), hit(true));
        assert!(alone > 0.0 && (after / alone - 1.0).abs() < 0.02, "{after} for {alone}");
    }

    #[test]
    fn a_strip_nothing_ever_went_into_sleeps_from_the_start_unless_it_sounds_by_itself() {
        let mut p = Project::new("Idle");
        let [idle, noisy] = [("Idle", EffectKind::Delay), ("Noisy", EffectKind::Vinyl)].map(|(name, kind)| {
            let b = p.add_bus(name);
            p.strip_mut(b).unwrap().inserts.push(EffectSpec::new(kind));
            b
        });
        let (s, mut e) = live(&p, &Bank::default());
        let out = play(&mut e, 512);
        assert!(quiet(&e, idle), "not run until its echoes would have ended");
        assert!(!quiet(&e, noisy) && out.iter().any(|x| *x != 0.0));
        // One more, added while it plays, sleeps as well.
        let new = p.add_bus("New");
        p.strip_mut(new).unwrap().inserts.push(EffectSpec::new(EffectKind::Reverb));
        s.load(&p, &Bank::default());
        play(&mut e, 512);
        assert!(quiet(&e, new) && quiet(&e, idle) && !quiet(&e, noisy));
    }

    /// A held chord on a synth.
    fn pad(p: &mut Project) -> u16 {
        let pat = p.add_pattern("Pad", 8 * PPQ, vec![Note::new(0, 8 * PPQ, 60, 0.8), Note::new(0, 8 * PPQ, 67, 0.8)]);
        let t = p.add_track("Pad", TrackSource::Instrument(InstrumentSpec::new(Kind::Synth)));
        p.track_mut(t).unwrap().clips.push(Clip::pattern(0, 8 * PPQ, pat));
        t
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn held_notes_sound_on_through_an_edit() {
        let mut p = Project::new("Edit");
        let bank = bank();
        let t = pad(&mut p);
        let whole = {
            let (_s, mut e) = live(&p, &bank);
            play(&mut e, 96_000)
        };
        let (s, mut e) = live(&p, &bank);
        let mut out = play(&mut e, 48_128);
        let mut q = p.clone();
        q.add_bus("New");
        audio(&mut q, "Later", 1, 100 * PPQ, PPQ);
        assert!(s.load(&q, &bank));
        out.extend(play(&mut e, 96_000 - 48_128));
        assert!(out == whole, "an edit elsewhere is not heard");
        // One of the two notes taken away stops; the other sounds on to its end.
        q.patterns[0].notes.truncate(1);
        s.load(&q, &bank);
        play(&mut e, 48_000);
        assert_eq!(e.graph().sources[0].held, 1 << 60);
        q.track_mut(t).unwrap().clips.clear();
        s.load(&q, &bank);
        play(&mut e, 96_000);
        assert!(quiet(&e, t), "and with no notes left, all is let go");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn keys_held_live_run_through_the_loop_and_an_edit_and_stop_with_the_song() {
        use crate::figure::{Arp, Arpeggio, Figure, Tones};
        let mut p = Project::new("Arp");
        let bank = bank();
        let t = p.add_track("Pluck", TrackSource::Instrument(InstrumentSpec::new(Kind::Synth)));
        let gate = 0.25;
        p.track_mut(t).unwrap().figure.arp = Arpeggio { order: Arp::Up, step: PPQ, gate, ..Arpeggio::default() };
        p.looped = Some((0, 2 * PPQ));
        let (s, mut e) = live(&p, &bank);
        s.send(Command::Looping(true));
        s.note(t, 60, 0.9);
        // A beat is 24,000 frames at 120 BPM: a note starts on each, round the loop too.
        let loud = |out: &[f32]| out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        for beat in 0..5 {
            let out = crate::rt_guard::assert_no_alloc(|| e.step(1));
            assert_eq!(out, 1);
            let out = play(&mut e, 23_999);
            assert!(loud(&out[..4000]) > 0.05, "beat {beat} plays");
            assert!(loud(&out[23_000..]) < loud(&out[..4000]) * 0.2, "and ends");
        }
        // A chord put on the channel is heard in the keys already held.
        let figure = &mut p.track_mut(t).unwrap().figure;
        *figure = Figure { arp: Arpeggio { order: Arp::Chord, ..figure.arp }, ..*figure };
        figure.chord.on = [Tones::new(vec![0, 7]); 12];
        s.load(&p, &bank);
        play(&mut e, 1000);
        assert!(!quiet(&e, t));
        s.stop();
        play(&mut e, 96_000);
        assert!(quiet(&e, t), "nothing goes on once stopped");
        s.play();
        play(&mut e, 48_000);
        assert!(quiet(&e, t), "nor comes back");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_channel_deleted_while_it_sounds_does_not_click() {
        let mut p = Project::new("Cut");
        let bank = bank();
        audio(&mut p, "Steady", 2, 0, 4 * PPQ);
        let (s, mut e) = live(&p, &bank);
        let before = play(&mut e, 4096);
        s.load(&Project::new("Cut"), &bank);
        let after = play(&mut e, 4096);
        let line: Vec<f32> = before[4000..].iter().chain(&after).copied().collect();
        let step = line.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(step < 0.02, "{step}");
        assert_eq!(after[2000], 0.0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn an_edit_elsewhere_leaves_a_clip_alone_and_a_stop_leads_out_of_it() {
        let mut p = Project::new("Clip");
        let bank = bank();
        let t = audio(&mut p, "Tone", 3, 0, 4 * PPQ);
        let (s, mut e) = live(&p, &bank);
        let mut out = play(&mut e, 5120);
        let mut q = p.clone();
        q.add_bus("New");
        s.load(&q, &bank);
        out.extend(play(&mut e, 5120));
        let tone = bank.get(3).unwrap();
        assert!(out.iter().zip(&tone.left).all(|(a, b)| (a - b).abs() < 1e-6), "as recorded, through the edit");
        let step = |x: &[f32]| x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        let smooth = step(&out) + 0.02;
        q.track_mut(t).unwrap().clips[0].start = -PPQ / 7;
        s.load(&q, &bank);
        out.extend(play(&mut e, 5120));
        s.locate(2 * PPQ + 100);
        out.extend(play(&mut e, 5120));
        s.stop();
        out.extend(play(&mut e, 5120));
        assert!(step(&out) < smooth, "moved, jumped out of and stopped without a click: {}", step(&out));
        assert_eq!(out.last(), Some(&0.0));
        assert!(quiet(&e, t));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_loop_through_a_clip_does_not_click_and_a_shorter_loop_takes_the_playhead_in() {
        let mut p = Project::new("Loop");
        let bank = bank();
        audio(&mut p, "Tone", 3, 0, 4 * PPQ);
        p.looped = Some((PPQ / 7, PPQ));
        let (s, mut e) = live(&p, &bank);
        s.send(Command::Looping(true));
        s.locate(PPQ / 7);
        let out = play(&mut e, 60_000);
        let step = |x: &[f32]| x.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(step(&out[256..]) < 0.035, "{}", step(&out[256..]));
        let end = e.graph().looped.unwrap().1;
        while e.position() < end - 2000 {
            play(&mut e, 256);
        }
        p.looped = Some((PPQ / 7, PPQ / 2));
        s.load(&p, &bank);
        play(&mut e, 256);
        let (a, b) = e.graph().looped.unwrap();
        assert!((a..b).contains(&e.position()), "{} in {a}..{b}", e.position());
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn playing_from_the_middle_of_a_note_sounds_it() {
        let mut p = Project::new("Chase");
        let bank = bank();
        let t = pad(&mut p);
        let (s, mut e) = live(&p, &bank);
        s.stop();
        s.locate(3 * PPQ);
        assert!(play(&mut e, 512).iter().all(|v| *v == 0.0), "not before it plays");
        s.play();
        play(&mut e, 4800);
        assert_eq!(e.graph().sources[0].held, 1 << 60 | 1 << 67);
        assert!(!quiet(&e, t));
        play(&mut e, 5 * 24_000);
        assert_eq!(e.graph().sources[0].held, 0, "and ends it where it ends");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_playhead_shows_what_is_heard() {
        let mut p = Project::new("Heard");
        let bank = bank();
        audio(&mut p, "A", 2, 0, 4 * PPQ);
        p.master.inserts.push(limiter());
        p.looped = Some((0, PPQ / 4));
        let late = ahead() as u64;
        let (s, mut e) = live(&p, &bank);
        s.send(Command::Looping(true));
        play(&mut e, 32);
        assert_eq!(s.telemetry().sample(), 0, "nothing heard yet");
        play(&mut e, 5968);
        assert_eq!((e.position(), s.telemetry().sample()), (0, 6000 - late), "back at the start, the end still heard");
        play(&mut e, 480);
        assert_eq!(s.telemetry().sample(), 480 - late);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_wheels_bend_a_note_that_sounds_and_let_it_go_when_their_line_goes() {
        let mut p = Project::new("Wheel");
        let bank = bank();
        let pat = p.add_pattern("A", 16 * PPQ, vec![Note::new(0, 16 * PPQ, 69, 0.8)]);
        let t = p.add_track("A", TrackSource::Instrument(InstrumentSpec::new(Kind::Synth)));
        p.track_mut(t).unwrap().clips.push(Clip::pattern(0, 16 * PPQ, pat));
        // Where the sound comes round again over a tenth of a second, in Hz.
        let pitch = |out: &[f32]| {
            let near = |lag: usize| (0..4800).map(|i| (out[i] - out[i + lag]).abs()).sum::<f32>();
            let lags = 40..160;
            let low = lags.clone().map(near).fold(f32::MAX, f32::min);
            let high = lags.clone().map(near).fold(0.0, f32::max);
            48_000.0 / lags.clone().find(|&l| near(l) < low + (high - low) * 0.1).unwrap() as f32
        };
        let plain = {
            let (_s, mut e) = live(&p, &bank);
            pitch(&play(&mut e, 48_000)[24_000..])
        };
        // The channel's goes up an octave from beat 2 to 3, the song's down five semitones at beat 6.
        let mut q = p.clone();
        for (wheel, points) in [(WHEEL, [(2 * PPQ, 0.0), (3 * PPQ, 12.0)]), (WHEEL + 1, [(0, 0.0), (6 * PPQ, -5.0)])] {
            let mut lane = Lane::new(ParamId::new(t, Slot::Source, wheel));
            points.iter().for_each(|&(at, v)| lane.put(at, v));
            lane.points[0].ease = if wheel == WHEEL { Ease::LINE } else { Ease::Hold };
            q.track_mut(t).unwrap().strip.automation.push(lane);
        }
        let (s, mut e) = live(&q, &bank);
        let out = play(&mut e, 192_000);
        for (at, by) in [(24_000, 0.0), (96_000, 12.0), (168_000, 7.0)] {
            let (got, want) = (pitch(&out[at..]), plain * 2.0f32.powf(by / 12.0));
            assert!((got / want).log2().abs() < 0.04, "at {at}: {got} Hz for {want}");
        }
        assert!(s.load(&p, &bank));
        let got = pitch(&play(&mut e, 24_000)[12_000..]);
        assert!((got / plain).log2().abs() < 0.04, "back at its own key: {got} Hz");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_drawn_mute_is_seen_on_the_meter() {
        let mut p = Project::new("Mute");
        let bank = bank();
        let t = audio(&mut p, "A", 2, 0, 2 * PPQ);
        let mut lane = Lane::new(ParamId::new(t, Slot::Strip, STRIP_MUTE));
        lane.put(0, 0.0);
        lane.put(PPQ, 1.0);
        lane.points[0].ease = Ease::Hold;
        p.track_mut(t).unwrap().strip.automation.push(lane);
        let (s, mut e) = live(&p, &bank);
        play(&mut e, 12_032);
        assert!((s.telemetry().take_peak(t) - 0.25).abs() < 1e-3);
        play(&mut e, 14_080);
        s.telemetry().take_peak(t);
        play(&mut e, 4096);
        assert_eq!(s.telemetry().take_peak(t), 0.0);
    }
}
