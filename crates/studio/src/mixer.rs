//! One mixer strip as the audio thread runs it: its inserts, fader, pan and sends. [`crate::graph`] joins them.

use crate::dsp::{db_to_gain, pan_gains};
use crate::fx::{Block, Effect, EffectSpec, Transport};
use crate::project::{Output, Project, Strip};

/// Frames the graph runs at a time; automation and live notes take effect on these steps.
pub const SUB: usize = 64;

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

#[derive(Debug)]
pub(crate) struct Insert {
    pub(crate) fx: Box<dyn Effect>,
    pub(crate) bypass: bool,
    /// The track index whose source keys it.
    pub(crate) key: Option<usize>,
}

#[derive(Debug)]
pub(crate) struct SendNode {
    pub(crate) bus: usize,
    pub(crate) level: f32,
    pub(crate) pre: bool,
}

#[derive(Debug)]
pub(crate) struct StripNode {
    pub(crate) id: u16,
    pub(crate) gain: f32,
    pub(crate) heard_gain: f32,
    pub(crate) pan: f32,
    pub(crate) mute: bool,
    pub(crate) solo: bool,
    pub(crate) inserts: Vec<Insert>,
    pub(crate) sends: Vec<SendNode>,
    /// A bus index, or the master.
    pub(crate) output: Option<usize>,
    pub(crate) buf: Stereo,
    pub(crate) peak: f32,
}

pub(crate) fn build_strip(s: &Strip, id: u16, p: &Project, setup: &crate::Setup, own_bus: Option<usize>) -> StripNode {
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

pub(crate) fn run_inserts(s: &mut StripNode, keys: &[Stereo], n: usize, transport: Transport) {
    for ins in s.inserts.iter_mut().filter(|i| !i.bypass) {
        let key = ins.key.map(|k| (&keys[k].l[..n], &keys[k].r[..n]));
        ins.fx.process(Block { left: &mut s.buf.l[..n], right: &mut s.buf.r[..n], key, transport });
    }
}

/// Gain and pan, ramped across the step so moves don't click; `heard` false fades to silence.
pub(crate) fn fader(s: &mut StripNode, n: usize, heard: bool) {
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
    fader(s, n, heard);
    for x in s.sends.iter().filter(|x| !x.pre) {
        buses[x.bus - first].add(&s.buf, n, x.level, x.level);
    }
    match s.output {
        Some(b) => buses[b - first].add(&s.buf, n, 1.0, 1.0),
        None => master.add(&s.buf, n, 1.0, 1.0),
    }
}
