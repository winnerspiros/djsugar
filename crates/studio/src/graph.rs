//! The graph the audio thread runs: tracks (source, inserts, fader, sends) into buses into the master.
//! Built from a [`Project`] off the audio thread; running it allocates nothing.

use crate::automation::Compiled;
use crate::fx::Transport;
use crate::instrument::Instrument;
use crate::meters::Meters;
use crate::mixer::{Key, SUB, Stereo, StripNode, build_strip, route};
use crate::param::{ParamId, Slot};
use crate::project::{Project, Track, TrackSource};
use crate::sample::Bank;
use crate::sequence::{Event, Span, events, spans};
use crate::tempo::{PPQ, TempoMap};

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

fn source(t: &Track, bank: &Bank, setup: &crate::Setup) -> Option<Box<dyn Instrument>> {
    match &t.source {
        TrackSource::Instrument(spec) => Some(spec.build(bank, setup.sample_rate)),
        TrackSource::Audio => None,
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        TrackSource::Plugin(_) => {
            let place = crate::plugin::Place { strip: t.id, slot: Slot::Source };
            setup.plugins.hosted(place).map(|h| Box::new(h) as Box<dyn Instrument>)
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        TrackSource::Plugin(_) => None,
    }
}

impl Graph {
    pub fn build(p: &Project, bank: &Bank, setup: &crate::Setup) -> Self {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        setup.plugins.arrange(p, setup);
        let rate = setup.sample_rate;
        let mut tempo = p.tempo.clone();
        tempo.prepare(f64::from(rate));
        let tracks: Vec<TrackNode> = p
            .tracks
            .iter()
            .map(|t| TrackNode {
                strip: build_strip(&t.strip, t.id, p, setup, None),
                source: source(t, bank, setup),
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
            Slot::Strip => strip.set(id.index, v),
            Slot::Source => {
                if let Some(s) = source {
                    s.set(usize::from(id.index), v);
                }
            }
            Slot::Insert(n) => strip.set_insert(usize::from(n), id.index, v),
        }
    }

    fn strips(&mut self) -> impl Iterator<Item = &mut StripNode> {
        self.tracks.iter_mut().map(|t| &mut t.strip).chain(self.buses.iter_mut()).chain([&mut self.master])
    }

    /// Goes on from `old`, the graph before an edit: strips that are still there keep their effects sounding.
    pub(crate) fn adopt(&mut self, old: &mut Graph) {
        for s in self.strips() {
            if let Some(o) = old.strips().find(|o| o.id == s.id) {
                s.adopt(o);
            }
        }
    }

    /// Every strip's levels and slot readings.
    pub(crate) fn report(&mut self, meters: &Meters) {
        self.strips().for_each(|s| meters.put_strip(s));
    }

    /// What strip `id` put out in the last step.
    pub(crate) fn heard(&mut self, id: u16) -> Option<(&[f32], &[f32])> {
        self.strips().find(|s| s.id == id).map(|s| (&s.buf.l[..], &s.buf.r[..]))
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
        let keys = &self.keys;
        let keys = |_: usize, k: Key| keys.get(k.from).map(|k| (&k.l[..n], &k.r[..n]));
        for t in &mut self.tracks {
            t.strip.run_inserts(0..n, keys, transport);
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
                t.strip.fader(0..n, true);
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
            bus.run_inserts(0..n, keys, transport);
            route(bus, n, true, (after, b + 1), &mut self.master_in);
        }
        let m = &mut self.master;
        m.buf.l[..n].copy_from_slice(&self.master_in.l[..n]);
        m.buf.r[..n].copy_from_slice(&self.master_in.r[..n]);
        m.run_inserts(0..n, keys, transport);
        m.fader(0..n, true);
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
