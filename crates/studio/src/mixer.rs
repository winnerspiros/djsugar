//! The mixer graph the audio thread runs: tracks (source, inserts, fader, sends) into buses into the master.
//! Built from a [`Project`] off the audio thread; running it allocates nothing.

use crate::automation::Compiled;
use crate::dsp::{db_to_gain, pan_gains};
use crate::fx::{Block, Effect, EffectSpec, Transport};
use crate::instrument::Instrument;
use crate::param::{ParamId, STRIP_GAIN, STRIP_MUTE, STRIP_PAN, STRIP_SEND, Slot};
use crate::project::{Output, Project, Strip, TrackSource};
use crate::sample::Bank;
use crate::sequence::{Event, Span, events, spans};
use crate::tempo::{PPQ, TempoMap};

/// Frames the graph runs at a time; automation and live notes take effect on these steps.
pub const SUB: usize = 64;

#[derive(Debug)]
struct Stereo {
    l: Vec<f32>,
    r: Vec<f32>,
}

impl Stereo {
    fn new() -> Self {
        Self { l: vec![0.0; SUB], r: vec![0.0; SUB] }
    }

    fn clear(&mut self, n: usize) {
        self.l[..n].fill(0.0);
        self.r[..n].fill(0.0);
    }

    fn add(&mut self, from: &Stereo, n: usize, gl: f32, gr: f32) {
        for i in 0..n {
            self.l[i] += from.l[i] * gl;
            self.r[i] += from.r[i] * gr;
        }
    }
}

#[derive(Debug)]
struct Insert {
    fx: Box<dyn Effect>,
    bypass: bool,
    /// The track index whose source keys it.
    key: Option<usize>,
}

#[derive(Debug)]
struct SendNode {
    bus: usize,
    level: f32,
    pre: bool,
}

#[derive(Debug)]
struct StripNode {
    id: u16,
    gain: f32,
    heard_gain: f32,
    pan: f32,
    mute: bool,
    solo: bool,
    inserts: Vec<Insert>,
    sends: Vec<SendNode>,
    /// A bus index, or the master.
    output: Option<usize>,
    buf: Stereo,
    peak: f32,
}

#[derive(Debug)]
struct TrackNode {
    strip: StripNode,
    source: Option<Box<dyn Instrument>>,
    events: Vec<Event>,
    cursor: usize,
    spans: Vec<Span>,
}

/// What [`Graph::run`] writes out: the master, or one track before or after its fader (freeze, stems).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tap {
    Master,
    PreFader(usize),
    PostFader(usize),
}

#[derive(Debug)]
pub struct Graph {
    rate: f32,
    pub(crate) tempo: TempoMap,
    tracks: Vec<TrackNode>,
    keys: Vec<Stereo>,
    buses: Vec<StripNode>,
    bus_in: Vec<Stereo>,
    master: StripNode,
    master_in: Stereo,
    lanes: Vec<Compiled>,
    pub(crate) looped: Option<(u64, u64)>,
    pub(crate) tap: Tap,
}

fn build_strip(s: &Strip, id: u16, p: &Project, setup: &crate::Setup, own_bus: Option<usize>) -> StripNode {
    let bus_index = |b: u16| p.buses.iter().position(|x| x.id == b);
    // A bus feeds only later buses, so the graph has no loops.
    let later = |i: usize| own_bus.is_none_or(|o| i > o);
    let inserts = s.inserts.iter().filter_map(|f| insert(f, p, setup)).collect();
    let sends = s
        .sends
        .iter()
        .filter_map(|x| bus_index(x.bus).filter(|&i| later(i)).map(|bus| (bus, x)))
        .map(|(bus, x)| SendNode { bus, level: db_to_gain(x.level_db), pre: x.pre_fader })
        .collect();
    let output = match s.output {
        Output::Master => None,
        Output::Bus(b) => bus_index(b).filter(|&i| later(i)),
    };
    let gain = db_to_gain(s.gain_db);
    StripNode {
        id,
        gain,
        heard_gain: gain,
        pan: s.pan,
        mute: s.mute,
        solo: s.solo,
        inserts,
        sends,
        output,
        buf: Stereo::new(),
        peak: 0.0,
    }
}

fn insert(f: &EffectSpec, p: &Project, setup: &crate::Setup) -> Option<Insert> {
    let key = f.sidechain.and_then(|id| p.tracks.iter().position(|t| t.id == id));
    let fx = match f.build(setup.sample_rate) {
        Some(fx) => fx,
        None => plugin_effect(f, setup)?,
    };
    Some(Insert { fx, bypass: f.bypass, key })
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn plugin_effect(f: &EffectSpec, setup: &crate::Setup) -> Option<Box<dyn Effect>> {
    let crate::fx::EffectKind::Plugin(p) = &f.kind else { return None };
    let h = crate::plugin::Hosted::start(p, setup.plugin_helper.as_deref()?, setup.sample_rate, SUB)?;
    Some(Box::new(h))
}

#[cfg(any(target_os = "android", target_os = "ios"))]
fn plugin_effect(_: &EffectSpec, _: &crate::Setup) -> Option<Box<dyn Effect>> {
    None
}

fn source(t: &TrackSource, bank: &Bank, setup: &crate::Setup) -> Option<Box<dyn Instrument>> {
    match t {
        TrackSource::Instrument(spec) => Some(spec.build(bank, setup.sample_rate)),
        TrackSource::Audio => None,
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        TrackSource::Plugin(p) => {
            crate::plugin::Hosted::start(p, setup.plugin_helper.as_deref()?, setup.sample_rate, SUB)
                .map(|h| Box::new(h) as Box<dyn Instrument>)
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        TrackSource::Plugin(_) => None,
    }
}

impl Graph {
    pub fn build(p: &Project, bank: &Bank, setup: &crate::Setup) -> Self {
        let rate = setup.sample_rate;
        let mut tempo = p.tempo.clone();
        tempo.prepare(f64::from(rate));
        let tracks: Vec<TrackNode> = p
            .tracks
            .iter()
            .map(|t| TrackNode {
                strip: build_strip(&t.strip, t.id, p, setup, None),
                source: source(&t.source, bank, setup),
                events: events(t, &p.patterns, &tempo),
                cursor: 0,
                spans: spans(t, bank, &tempo, rate),
            })
            .collect();
        let buses: Vec<StripNode> =
            p.buses.iter().enumerate().map(|(i, b)| build_strip(&b.strip, b.id, p, setup, Some(i))).collect();
        let strips = p.tracks.iter().map(|t| &t.strip).chain(p.buses.iter().map(|b| &b.strip)).chain([&p.master]);
        let lanes = strips.flat_map(|s| &s.automation).filter_map(|l| l.compile(&tempo)).collect();
        let at = |t: i64| tempo.sample_at(t as f64).round().max(0.0) as u64;
        let looped = p.looped.filter(|(a, b)| b > a).map(|(a, b)| (at(a), at(b)));
        Self {
            rate,
            keys: tracks.iter().map(|_| Stereo::new()).collect(),
            tracks,
            bus_in: buses.iter().map(|_| Stereo::new()).collect(),
            buses,
            master: build_strip(&p.master, 0, p, setup, Some(usize::MAX - 1)),
            master_in: Stereo::new(),
            lanes,
            looped,
            tap: Tap::Master,
            tempo,
        }
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// Moves every track's note cursor to `pos` and lets sounding notes go.
    pub fn seek(&mut self, pos: u64) {
        for t in &mut self.tracks {
            t.cursor = t.events.partition_point(|e| e.at < pos);
            if let Some(s) = &mut t.source {
                s.all_off();
            }
        }
    }

    pub fn note(&mut self, track: u16, key: u8, velocity: f32) {
        let Some(t) = self.tracks.iter_mut().find(|t| t.strip.id == track) else { return };
        if let Some(s) = &mut t.source {
            if velocity > 0.0 { s.note_on(key, velocity) } else { s.note_off(key) }
        }
    }

    pub fn expression(&mut self, track: u16, key: u8, bend: f32, pressure: f32, slide: f32) {
        let Some(t) = self.tracks.iter_mut().find(|t| t.strip.id == track) else { return };
        if let Some(s) = &mut t.source {
            s.expression(key, bend, pressure, slide);
        }
    }

    pub fn all_off(&mut self) {
        for s in self.tracks.iter_mut().filter_map(|t| t.source.as_mut()) {
            s.all_off();
        }
    }

    fn strip_mut(&mut self, id: u16) -> Option<(&mut StripNode, Option<&mut Box<dyn Instrument>>)> {
        if id == 0 {
            return Some((&mut self.master, None));
        }
        if let Some(t) = self.tracks.iter_mut().find(|t| t.strip.id == id) {
            return Some((&mut t.strip, t.source.as_mut()));
        }
        self.buses.iter_mut().find(|b| b.id == id).map(|b| (b, None))
    }

    pub fn set_param(&mut self, id: ParamId, v: f32) {
        let Some((strip, source)) = self.strip_mut(id.strip) else { return };
        match id.slot {
            Slot::Strip => match id.index {
                STRIP_GAIN => strip.gain = if v <= -60.0 { 0.0 } else { db_to_gain(v) },
                STRIP_PAN => strip.pan = v.clamp(-1.0, 1.0),
                STRIP_MUTE => strip.mute = v >= 0.5,
                n => {
                    if let Some(s) = strip.sends.get_mut(usize::from(n - STRIP_SEND)) {
                        s.level = if v <= -60.0 { 0.0 } else { db_to_gain(v) };
                    }
                }
            },
            Slot::Source => {
                if let Some(s) = source {
                    s.set(usize::from(id.index), v);
                }
            }
            Slot::Insert(n) => {
                if let Some(i) = strip.inserts.get_mut(usize::from(n)) {
                    i.fx.set(usize::from(id.index), v);
                }
            }
        }
    }

    /// Each strip's id and loudest sample since the last call.
    pub fn take_peaks(&mut self, mut f: impl FnMut(u16, f32)) {
        let strips = self.tracks.iter_mut().map(|t| &mut t.strip).chain(self.buses.iter_mut());
        for s in strips.chain([&mut self.master]) {
            f(s.id, s.peak);
            s.peak = 0.0;
        }
    }

    /// One step of up to [`SUB`] frames from sample `pos`, written to `out_l`/`out_r`.
    pub fn run(&mut self, pos: u64, playing: bool, out_l: &mut [f32], out_r: &mut [f32]) {
        let n = out_l.len().min(SUB);
        let tick = self.tempo.tick_at(pos as f64);
        let transport = Transport { bpm: self.tempo.bpm_at(tick as i64), beat: tick / PPQ as f64, playing };
        if playing {
            for i in 0..self.lanes.len() {
                let (id, v) = (self.lanes[i].param, self.lanes[i].value_at(pos as f64));
                self.set_param(id, v);
            }
        }
        for (t, key) in self.tracks.iter_mut().zip(&mut self.keys) {
            t.strip.buf.clear(n);
            if let Some(s) = &mut t.source {
                s.transport(transport);
            }
            play_source(t, pos, n, playing);
            key.l[..n].copy_from_slice(&t.strip.buf.l[..n]);
            key.r[..n].copy_from_slice(&t.strip.buf.r[..n]);
        }
        for t in &mut self.tracks {
            run_inserts(&mut t.strip, &self.keys, n, transport);
        }
        if let Tap::PreFader(i) = self.tap {
            out_l[..n].copy_from_slice(&self.tracks[i].strip.buf.l[..n]);
            out_r[..n].copy_from_slice(&self.tracks[i].strip.buf.r[..n]);
            return;
        }
        self.master_in.clear(n);
        for b in &mut self.bus_in {
            b.clear(n);
        }
        let any_solo = self.tracks.iter().any(|t| t.strip.solo);
        for (i, t) in self.tracks.iter_mut().enumerate() {
            let heard = !any_solo || t.strip.solo;
            if self.tap == Tap::PostFader(i) {
                fader(&mut t.strip, n, true);
                out_l[..n].copy_from_slice(&t.strip.buf.l[..n]);
                out_r[..n].copy_from_slice(&t.strip.buf.r[..n]);
            } else {
                route(&mut t.strip, n, heard, (&mut self.bus_in, 0), &mut self.master_in);
            }
        }
        if matches!(self.tap, Tap::PostFader(_)) {
            return;
        }
        for (b, bus) in self.buses.iter_mut().enumerate() {
            let (before, after) = self.bus_in.split_at_mut(b + 1);
            let input = &before[b];
            bus.buf.l[..n].copy_from_slice(&input.l[..n]);
            bus.buf.r[..n].copy_from_slice(&input.r[..n]);
            run_inserts(bus, &self.keys, n, transport);
            route(bus, n, true, (after, b + 1), &mut self.master_in);
        }
        let m = &mut self.master;
        m.buf.l[..n].copy_from_slice(&self.master_in.l[..n]);
        m.buf.r[..n].copy_from_slice(&self.master_in.r[..n]);
        run_inserts(m, &self.keys, n, transport);
        fader(m, n, true);
        out_l[..n].copy_from_slice(&m.buf.l[..n]);
        out_r[..n].copy_from_slice(&m.buf.r[..n]);
    }
}

/// The track's notes due in this step at their exact frames, and its audio clips.
fn play_source(t: &mut TrackNode, pos: u64, n: usize, playing: bool) {
    let end = pos + n as u64;
    let buf = &mut t.strip.buf;
    if let Some(src) = &mut t.source {
        let mut from = 0;
        while playing && t.cursor < t.events.len() && t.events[t.cursor].at < end {
            let e = t.events[t.cursor];
            let at = (e.at.saturating_sub(pos) as usize).min(n);
            if at > from {
                src.render(&mut buf.l[from..at], &mut buf.r[from..at]);
                from = at;
            }
            if e.velocity > 0.0 {
                src.note_on(e.key, e.velocity);
                if e.bend != 0.0 || e.modulation != 0.0 {
                    src.expression(e.key, e.bend, 0.0, e.modulation);
                }
                if e.pan != 0.0 {
                    src.pan(e.key, e.pan);
                }
            } else {
                src.note_off(e.key)
            }
            t.cursor += 1;
        }
        src.render(&mut buf.l[from..n], &mut buf.r[from..n]);
    }
    if !playing {
        return;
    }
    for s in t.spans.iter().take_while(|s| s.start < end).filter(|s| s.end > pos) {
        let a = s.start.max(pos);
        let b = s.end.min(end);
        for f in a..b {
            let i = (f - s.start + s.offset) as usize;
            if i >= s.sample.len() {
                break;
            }
            let k = (f - pos) as usize;
            buf.l[k] += s.sample.left[i] * s.gain;
            buf.r[k] += s.sample.right[i] * s.gain;
        }
    }
}

fn run_inserts(s: &mut StripNode, keys: &[Stereo], n: usize, transport: Transport) {
    for ins in s.inserts.iter_mut().filter(|i| !i.bypass) {
        let key = ins.key.map(|k| (&keys[k].l[..n], &keys[k].r[..n]));
        ins.fx.process(Block { left: &mut s.buf.l[..n], right: &mut s.buf.r[..n], key, transport });
    }
}

/// Gain and pan, ramped across the step so moves don't click; `heard` false fades to silence.
fn fader(s: &mut StripNode, n: usize, heard: bool) {
    let target = if heard && !s.mute { s.gain } else { 0.0 };
    let (pl, pr) = pan_gains(s.pan);
    let (pl, pr) = (pl * std::f32::consts::SQRT_2, pr * std::f32::consts::SQRT_2);
    let from = s.heard_gain;
    let step = (target - from) / n.max(1) as f32;
    for i in 0..n {
        let g = from + step * (i + 1) as f32;
        s.buf.l[i] *= g * pl;
        s.buf.r[i] *= g * pr;
        s.peak = s.peak.max(s.buf.l[i].abs()).max(s.buf.r[i].abs());
    }
    s.heard_gain = target;
}

/// Sends, fader and output into `buses`, which hold the buses from index `first` on (a bus feeds only later ones).
fn route(s: &mut StripNode, n: usize, heard: bool, (buses, first): (&mut [Stereo], usize), master: &mut Stereo) {
    for x in s.sends.iter().filter(|x| x.pre) {
        buses[x.bus - first].add(&s.buf, n, x.level, x.level);
    }
    fader(s, n, heard);
    for x in s.sends.iter().filter(|x| !x.pre) {
        buses[x.bus - first].add(&s.buf, n, x.level, x.level);
    }
    match s.output {
        Some(b) => buses[b - first].add(&s.buf, n, 1.0, 1.0),
        None => master.add(&s.buf, n, 1.0, 1.0),
    }
}
