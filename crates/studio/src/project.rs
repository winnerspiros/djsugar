//! The project file: everything a song is made of, saved as versioned JSON. Audio stays in its own files,
//! named by [`SampleRef`]s; the app decodes them into a [`Bank`].

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::automation::{Ease, Lane};
use crate::fx::{EffectSpec, KeyTap, PluginRef};
use crate::instrument::{InstrumentSpec, shape};
use crate::param::{
    Desc, INSERT_MIX, INSERT_ON, INSERT_PARAMS, ParamId, ParamInfo, SEND_PARAM, STRIP_FLIP, STRIP_FX, STRIP_GAIN,
    STRIP_MUTE, STRIP_PAN, STRIP_PARAMS, STRIP_SEND, STRIP_SWAP, STRIP_TRIM, STRIP_WIDTH, Slot, WHEEL,
};
use crate::sample::{Bank, Sample};
use crate::tempo::{TempoMap, Tick};

/// The file format this build writes; older ones are read and brought up to it.
pub const VERSION: u32 = 2;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub name: String,
    pub tempo: TempoMap,
    /// The span that repeats while looping.
    #[serde(default)]
    pub looped: Option<(Tick, Tick)>,
    #[serde(default)]
    pub patterns: Vec<Pattern>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub buses: Vec<Bus>,
    pub master: Strip,
    #[serde(default)]
    pub samples: Vec<SampleRef>,
    /// What plugins and look-ahead effects hold back is made up for on every other path. Off, keys played live are
    /// heard sooner and the song drifts by as much.
    #[serde(default = "on")]
    pub compensate: bool,
}

fn on() -> bool {
    true
}

/// Where a bank sample comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SampleRef {
    pub id: u32,
    pub name: String,
    /// The audio file; none for audio the project made (a freeze) until it is written out.
    #[serde(default)]
    pub path: Option<PathBuf>,
}

/// A loop of notes that clips place on the arrangement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub id: u32,
    pub name: String,
    pub len: Tick,
    pub notes: Vec<Note>,
    /// 0 straight, 1 the heaviest shuffle.
    #[serde(default)]
    pub swing: f32,
    /// The step swing works on (a 16th by default).
    #[serde(default = "sixteenth")]
    pub swing_grid: Tick,
}

fn sixteenth() -> Tick {
    crate::PPQ / 4
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub start: Tick,
    pub len: Tick,
    pub key: u8,
    pub velocity: f32,
    /// Kept in the pattern but not played.
    #[serde(default)]
    pub mute: bool,
    /// How likely each pass plays it, 0 to 1.
    #[serde(default = "always")]
    pub chance: f32,
    /// Its own pan (-1 to 1), bend in semitones and modulation (0 to 1), sent as it starts.
    #[serde(default)]
    pub pan: f32,
    #[serde(default)]
    pub bend: f32,
    #[serde(default)]
    pub modulation: f32,
    /// Its second modulation (0 to 1), heard as the key pressed harder.
    #[serde(default)]
    pub mod_y: f32,
    /// The MIDI channel, 1 to 16, it goes out on to a plugin that plays several parts; 0 leaves it on the first.
    #[serde(default)]
    pub channel: u8,
    /// How fast its key is let go, 0 to 1.
    #[serde(default = "half")]
    pub release: f32,
    /// A slide: not heard itself, it carries the notes of its `group` that sound as it starts to its key over its
    /// length (see [`crate::slides`]).
    #[serde(default)]
    pub carry: bool,
    #[serde(default)]
    pub group: u8,
}

fn half() -> f32 {
    0.5
}

fn always() -> f32 {
    1.0
}

impl Note {
    /// A plain note: played every pass, centred, unbent.
    pub fn new(start: Tick, len: Tick, key: u8, velocity: f32) -> Self {
        let (mute, chance, release) = (false, 1.0, half());
        Self {
            start,
            len,
            key,
            velocity,
            mute,
            chance,
            pan: 0.0,
            bend: 0.0,
            modulation: 0.0,
            mod_y: 0.0,
            channel: 0,
            release,
            carry: false,
            group: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// Unique among tracks and buses; 0 is the master.
    pub id: u16,
    pub name: String,
    pub source: TrackSource,
    #[serde(default)]
    pub clips: Vec<Clip>,
    /// What keys played live become; written notes have been through it.
    #[serde(default)]
    pub figure: crate::figure::Figure,
    pub strip: Strip,
    /// For an instrument with several outputs (a plugin, pads): the strip each one past the first goes to, by id,
    /// after this track's own fader. Outputs beyond the list go with the first.
    #[serde(default)]
    pub outputs: Vec<u16>,
    /// What a freeze replaced, kept to thaw it.
    #[serde(default)]
    pub frozen: Option<Box<Frozen>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TrackSource {
    Instrument(InstrumentSpec),
    /// Audio clips only.
    Audio,
    /// An outside instrument plugin (desktop).
    Plugin(PluginRef),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frozen {
    pub source: TrackSource,
    pub clips: Vec<Clip>,
    pub inserts: Vec<EffectSpec>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub start: Tick,
    pub len: Tick,
    pub body: ClipBody,
    /// Kept in its place but not heard.
    #[serde(default)]
    pub mute: bool,
}

impl Clip {
    pub fn new(start: Tick, len: Tick, body: ClipBody) -> Self {
        Self { start, len, body, mute: false }
    }

    /// Pattern `id` from its start, looped over the clip.
    pub fn pattern(start: Tick, len: Tick, id: u32) -> Self {
        Self::new(start, len, ClipBody::Pattern { id, offset: 0 })
    }

    /// Bank sample `id` as it is, from its start.
    pub fn audio(start: Tick, len: Tick, id: u32) -> Self {
        Self::new(start, len, ClipBody::Audio(AudioClip::new(id)))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClipBody {
    /// The pattern looped over the clip, starting `offset` ticks in.
    Pattern {
        id: u32,
        offset: Tick,
    },
    Audio(AudioClip),
}

/// How an audio clip plays its bank sample.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioClip {
    pub sample: u32,
    /// The frame it starts from, counted from the end when it plays backwards.
    pub offset: u64,
    pub gain_db: f32,
    #[serde(default)]
    pub pan: f32,
    /// Semitones up by playing faster, as a record does.
    #[serde(default)]
    pub tune: f32,
    #[serde(default)]
    pub reverse: bool,
    /// Ticks faded in and out, and each fade's bend.
    #[serde(default)]
    pub fade_in: (Tick, Ease),
    #[serde(default)]
    pub fade_out: (Tick, Ease),
}

impl AudioClip {
    /// Sample `id` as it is, from its start.
    pub fn new(id: u32) -> Self {
        let fade = (0, Ease::LINE);
        Self { sample: id, offset: 0, gain_db: 0.0, pan: 0.0, tune: 0.0, reverse: false, fade_in: fade, fade_out: fade }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bus {
    pub id: u16,
    pub name: String,
    pub strip: Strip,
}

/// Fader, pan, inserts, sends and the automation of one track, bus or the master.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Strip {
    /// Gain before the inserts.
    #[serde(default)]
    pub trim_db: f32,
    pub gain_db: f32,
    pub pan: f32,
    /// How wide the sides are: 0 mono, 1 as they are, 2 twice.
    #[serde(default = "always")]
    pub width: f32,
    /// Upside down, and left for right.
    #[serde(default)]
    pub flip: bool,
    #[serde(default)]
    pub swap: bool,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub solo: bool,
    /// Every insert passed by.
    #[serde(default)]
    pub fx_off: bool,
    /// The strip moved in time against the others: later, or earlier when below 0; up to [`MOST_DELAY`] either way.
    #[serde(default)]
    pub delay_ms: f32,
    /// Knobs of this strip that follow how loud a strip is.
    #[serde(default)]
    pub followers: Vec<Follower>,
    #[serde(default)]
    pub inserts: Vec<EffectSpec>,
    #[serde(default)]
    pub sends: Vec<Send>,
    #[serde(default)]
    pub output: Output,
    #[serde(default)]
    pub automation: Vec<Lane>,
}

impl Default for Strip {
    fn default() -> Self {
        Self {
            trim_db: 0.0,
            gain_db: 0.0,
            pan: 0.0,
            width: 1.0,
            flip: false,
            swap: false,
            mute: false,
            solo: false,
            fx_off: false,
            delay_ms: 0.0,
            followers: Vec::new(),
            inserts: Vec::new(),
            sends: Vec::new(),
            output: Output::Master,
            automation: Vec::new(),
        }
    }
}

/// The most [`Strip::delay_ms`] moves a strip by.
pub const MOST_DELAY: f32 = 200.0;

/// Turns a knob of its strip by how loud a strip is: ducking, a filter that opens with the drums, a gated reverb.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Follower {
    /// The strip heard, by id, and where on it.
    pub from: u16,
    #[serde(default)]
    pub tap: KeyTap,
    /// The knob: one of the strip's own or of an insert ([`Slot::Source`] has none that follow).
    pub slot: Slot,
    pub index: u8,
    /// The levels in dB between which the knob goes from `low` to `high`; `high` may be the smaller value.
    pub quiet_db: f32,
    pub loud_db: f32,
    pub low: f32,
    pub high: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    /// Where between `low` (0) and `high` (1) the knob stands, written out as [`crate::fx::Formula`] reads it: `level`
    /// is what the loudness alone would give, `a`, `b` and `c` are the knobs below. Empty for the loudness alone; with
    /// one, the strip in `from` need not exist.
    #[serde(default)]
    pub formula: String,
    #[serde(default)]
    pub abc: [f32; 3],
}

impl Follower {
    /// Knob `index` of `slot` following strip `from` from `low` to `high`, at once up and over an eighth down.
    pub fn new(from: u16, slot: Slot, index: u8, (low, high): (f32, f32)) -> Self {
        let (quiet_db, loud_db, attack_ms, release_ms) = (-40.0, -6.0, 2.0, 150.0);
        Self {
            from,
            tap: KeyTap::PreFx,
            slot,
            index,
            quiet_db,
            loud_db,
            low,
            high,
            attack_ms,
            release_ms,
            formula: String::new(),
            abc: [0.0; 3],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Send {
    /// The strip it feeds, by id.
    pub bus: u16,
    pub level_db: f32,
    #[serde(default)]
    pub pre_fader: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Output {
    #[default]
    Master,
    /// Another strip, by id.
    Bus(u16),
    /// Nowhere but its sends.
    None,
}

/// Why a project could not be read.
#[derive(Debug)]
pub enum LoadError {
    Json(serde_json::Error),
    /// Written by a newer build.
    Newer(u32),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(e) => write!(f, "the project file is damaged: {e}"),
            Self::Newer(v) => write!(f, "the project was saved by a newer version (format {v})"),
        }
    }
}

impl std::error::Error for LoadError {}

/// Brings a file of format `from` up to this build's, one format at a time.
fn upgrade(v: &mut serde_json::Value, from: u32) {
    // 2: time signatures by place, where there was one number of beats.
    if from < 2
        && let Some(tempo) = v.get_mut("tempo").and_then(serde_json::Value::as_object_mut)
        && let Some(beats) = tempo.remove("meter")
    {
        tempo.insert("meters".into(), serde_json::json!([{ "tick": 0, "beats": beats, "unit": 4 }]));
    }
}

impl Default for Project {
    fn default() -> Self {
        Self::new("Untitled")
    }
}

impl Project {
    pub fn new(name: &str) -> Self {
        Self {
            version: VERSION,
            name: name.to_string(),
            tempo: TempoMap::default(),
            looped: None,
            patterns: Vec::new(),
            tracks: Vec::new(),
            buses: Vec::new(),
            master: Strip::default(),
            samples: Vec::new(),
            compensate: true,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Result<Self, LoadError> {
        let mut v: serde_json::Value = serde_json::from_str(text).map_err(LoadError::Json)?;
        let version = v.get("version").and_then(serde_json::Value::as_u64).unwrap_or(0) as u32;
        if version > VERSION {
            return Err(LoadError::Newer(version));
        }
        upgrade(&mut v, version);
        let mut p: Self = serde_json::from_value(v).map_err(LoadError::Json)?;
        p.version = VERSION;
        p.tempo.prepare(48_000.0);
        Ok(p)
    }

    /// An id no track or bus has yet.
    pub fn free_strip_id(&self) -> u16 {
        let ids = self.tracks.iter().map(|t| t.id).chain(self.buses.iter().map(|b| b.id));
        ids.max().map_or(1, |m| m + 1)
    }

    pub fn add_track(&mut self, name: &str, source: TrackSource) -> u16 {
        let id = self.free_strip_id();
        self.tracks.push(Track {
            id,
            name: name.to_string(),
            source,
            clips: Vec::new(),
            strip: Strip::default(),
            figure: Default::default(),
            outputs: Vec::new(),
            frozen: None,
        });
        id
    }

    pub fn add_bus(&mut self, name: &str) -> u16 {
        let id = self.free_strip_id();
        self.buses.push(Bus { id, name: name.to_string(), strip: Strip::default() });
        id
    }

    pub fn add_pattern(&mut self, name: &str, len: Tick, notes: Vec<Note>) -> u32 {
        let id = self.patterns.iter().map(|p| p.id).max().map_or(1, |m| m + 1);
        self.patterns.push(Pattern { id, name: name.to_string(), len, notes, swing: 0.0, swing_grid: sixteenth() });
        id
    }

    pub fn track(&self, id: u16) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }

    pub fn track_mut(&mut self, id: u16) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.id == id)
    }

    /// The strip with this id (0 the master).
    pub fn strip(&self, id: u16) -> Option<&Strip> {
        if id == 0 {
            return Some(&self.master);
        }
        self.track(id).map(|t| &t.strip).or_else(|| self.buses.iter().find(|b| b.id == id).map(|b| &b.strip))
    }

    /// What the strip with this id is called.
    pub fn strip_name(&self, id: u16) -> Option<&str> {
        if id == 0 {
            return Some("Master");
        }
        let bus = || self.buses.iter().find(|b| b.id == id).map(|b| b.name.as_str());
        self.track(id).map(|t| t.name.as_str()).or_else(bus)
    }

    pub fn strip_mut(&mut self, id: u16) -> Option<&mut Strip> {
        if id == 0 {
            return Some(&mut self.master);
        }
        if let Some(i) = self.tracks.iter().position(|t| t.id == id) {
            return Some(&mut self.tracks[i].strip);
        }
        self.buses.iter_mut().find(|b| b.id == id).map(|b| &mut b.strip)
    }

    /// Where the last clip ends.
    pub fn end(&self) -> Tick {
        self.tracks.iter().flat_map(|t| &t.clips).map(|c| c.start + c.len).max().unwrap_or(0)
    }

    /// The stems a separation gave, as editable audio tracks from `start`, each with its own sample.
    pub fn add_stems(&mut self, bank: &mut Bank, song: &str, stems: Vec<(String, Sample)>, start: Tick) -> Vec<u16> {
        let mut ids = Vec::new();
        for (name, sample) in stems {
            let sid = bank.free_id().max(self.samples.iter().map(|s| s.id + 1).max().unwrap_or(1));
            let seconds = sample.len() as f64 / f64::from(sample.rate);
            bank.insert(sid, sample);
            self.samples.push(SampleRef { id: sid, name: format!("{song} - {name}"), path: None });
            let at = self.tempo.sample_at(start as f64);
            let len = (self.tempo.tick_at(at + seconds * self.tempo.rate()) - start as f64).ceil() as Tick;
            let id = self.add_track(&name, TrackSource::Audio);
            if let Some(t) = self.track_mut(id) {
                t.clips.push(Clip::audio(start, len, sid));
            }
            ids.push(id);
        }
        ids
    }

    /// Every knob of the project, for the MIDI learn list and automation.
    pub fn params(&self) -> Vec<ParamInfo> {
        let mut out = Vec::new();
        let named = self.tracks.iter().map(|t| (t.id, t.name.as_str(), &t.strip, Some(&t.source)));
        let buses = self.buses.iter().map(|b| (b.id, b.name.as_str(), &b.strip, None));
        for (id, name, strip, source) in named.chain(buses).chain([(0, "Master", &self.master, None)]) {
            let mut push = |slot, index: usize, owner: &str, d: Desc| {
                let index = index as u8;
                out.push(ParamInfo {
                    id: ParamId::new(id, slot, index),
                    label: format!("{owner}: {}", d.name),
                    desc: d,
                });
            };
            for (i, d) in STRIP_PARAMS {
                push(Slot::Strip, usize::from(i), name, d);
            }
            for (i, s) in strip.sends.iter().enumerate() {
                let to = self.strip_name(s.bus).unwrap_or("bus");
                push(Slot::Strip, usize::from(STRIP_SEND) + i, &format!("{name} to {to}"), SEND_PARAM);
            }
            if let Some(TrackSource::Instrument(inst)) = source {
                for (i, d) in inst.descs().iter().enumerate() {
                    push(Slot::Source, i, name, *d);
                }
                if !inst.shape.is_empty() {
                    let owner = format!("{name} shape");
                    shape::PARAMS.iter().enumerate().for_each(|(i, d)| push(Slot::Shape, i, &owner, *d));
                }
            }
            for (n, fx) in strip.inserts.iter().enumerate() {
                let owner = format!("{name} {}", fx.kind.name());
                for (i, d) in fx.descs().iter().enumerate() {
                    push(Slot::Insert(n as u8), i, &owner, *d);
                }
                for (i, d) in INSERT_PARAMS {
                    push(Slot::Insert(n as u8), usize::from(i), &owner, d);
                }
            }
        }
        out
    }

    /// A knob's value as the project keeps it; none for a knob it does not have.
    pub fn value_of(&self, id: ParamId) -> Option<f32> {
        let strip = self.strip(id.strip)?;
        let switch = |on: bool| f32::from(u8::from(on));
        match id.slot {
            Slot::Strip => match id.index {
                STRIP_GAIN => Some(strip.gain_db),
                STRIP_PAN => Some(strip.pan),
                STRIP_MUTE => Some(switch(strip.mute)),
                STRIP_WIDTH => Some(strip.width),
                STRIP_TRIM => Some(strip.trim_db),
                STRIP_FLIP => Some(switch(strip.flip)),
                STRIP_SWAP => Some(switch(strip.swap)),
                STRIP_FX => Some(switch(!strip.fx_off)),
                n => strip.sends.get(usize::from(n - STRIP_SEND)).map(|s| s.level_db),
            },
            Slot::Insert(n) => {
                let fx = strip.inserts.get(usize::from(n))?;
                match id.index {
                    INSERT_MIX => return Some(fx.mix),
                    INSERT_ON => return Some(switch(!fx.bypass)),
                    _ => {}
                }
                (usize::from(id.index) < fx.descs().len()).then(|| fx.value(usize::from(id.index)))
            }
            Slot::Source => match &self.track(id.strip)?.source {
                TrackSource::Instrument(_) if id.index >= WHEEL => Some(0.0),
                TrackSource::Instrument(i) if usize::from(id.index) < i.descs().len() => {
                    Some(i.value(usize::from(id.index)))
                }
                _ => None,
            },
            Slot::Shape => match &self.track(id.strip)?.source {
                TrackSource::Instrument(i) => i.shaped(usize::from(id.index)),
                _ => None,
            },
        }
    }

    /// Stores a knob's value in the project (the engine gets the same through a command).
    pub fn set_param(&mut self, id: ParamId, value: f32) {
        let Some(strip) = self.strip_mut(id.strip) else { return };
        match id.slot {
            Slot::Strip => match id.index {
                STRIP_GAIN => strip.gain_db = value,
                STRIP_PAN => strip.pan = value,
                STRIP_MUTE => strip.mute = value >= 0.5,
                STRIP_WIDTH => strip.width = value,
                STRIP_TRIM => strip.trim_db = value,
                STRIP_FLIP => strip.flip = value >= 0.5,
                STRIP_SWAP => strip.swap = value >= 0.5,
                STRIP_FX => strip.fx_off = value < 0.5,
                n => {
                    if let Some(s) = strip.sends.get_mut(usize::from(n - STRIP_SEND)) {
                        s.level_db = value;
                    }
                }
            },
            Slot::Insert(n) => {
                if let Some(fx) = strip.inserts.get_mut(usize::from(n)) {
                    match id.index {
                        INSERT_MIX => fx.mix = value,
                        INSERT_ON => fx.bypass = value < 0.5,
                        i => {
                            let d = fx.descs();
                            put(&mut fx.params, d, i, value);
                        }
                    }
                }
            }
            Slot::Source => {
                if let Some(TrackSource::Instrument(inst)) = self.track_mut(id.strip).map(|t| &mut t.source) {
                    let d = inst.descs();
                    put(&mut inst.params, d, id.index, value);
                }
            }
            Slot::Shape => {
                if let Some(TrackSource::Instrument(inst)) = self.track_mut(id.strip).map(|t| &mut t.source)
                    && !inst.shape.is_empty()
                {
                    put(&mut inst.shape, &shape::PARAMS, id.index, value);
                }
            }
        }
    }
}

fn put(params: &mut Vec<f32>, descs: &[Desc], index: u8, value: f32) {
    let i = usize::from(index);
    if i < descs.len() {
        while params.len() <= i {
            params.push(descs[params.len()].default);
        }
        params[i] = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::instrument::Kind;

    #[test]
    fn a_project_survives_saving() {
        let mut p = Project::new("Demo");
        p.tempo.set(crate::PPQ * 16, 140.0);
        let pat = p.add_pattern("Beat", crate::PPQ * 4, vec![Note::new(0, 240, 36, 1.0)]);
        let t = p.add_track("Drums", TrackSource::Instrument(InstrumentSpec::new(Kind::Drums)));
        p.track_mut(t).unwrap().clips.push(Clip::pattern(0, 3840, pat));
        p.track_mut(t).unwrap().strip.inserts.push(EffectSpec::new(EffectKind::Reverb));
        let back = Project::from_json(&p.to_json()).unwrap();
        assert_eq!(back.tracks, p.tracks);
        assert_eq!(back.tempo.changes(), p.tempo.changes());
    }

    #[test]
    fn newer_files_are_refused_and_older_ones_upgraded() {
        let mut p = Project::new("Old");
        p.version = 99;
        assert!(matches!(Project::from_json(&p.to_json()), Err(LoadError::Newer(99))));
        let mut v = serde_json::to_value(&p).unwrap();
        v["version"] = 1.into();
        v["tempo"].as_object_mut().unwrap().remove("meters");
        v["tempo"]["meter"] = 3.into();
        let back = Project::from_json(&v.to_string()).unwrap();
        assert_eq!((back.version, back.tempo.bar()), (VERSION, 3 * crate::PPQ));
    }

    #[test]
    fn a_knob_set_is_the_knob_read() {
        let mut p = Project::new("K");
        let bus = p.add_bus("B");
        let shaped = InstrumentSpec { shape: vec![4.0], ..InstrumentSpec::new(Kind::Synth) };
        let t = p.add_track("T", TrackSource::Instrument(shaped));
        let s = &mut p.track_mut(t).unwrap().strip;
        s.inserts.push(EffectSpec::new(EffectKind::Delay));
        s.sends.push(Send { bus, level_db: -6.0, pre_fader: false });
        for i in p.params() {
            let v = i.desc.from_unit(0.75);
            p.set_param(i.id, v);
            let switch = match i.id.slot {
                Slot::Strip => [STRIP_MUTE, STRIP_FLIP, STRIP_SWAP, STRIP_FX].contains(&i.id.index),
                Slot::Insert(_) => i.id.index == INSERT_ON,
                Slot::Source | Slot::Shape => false,
            };
            let want = if switch { 1.0 } else { v };
            assert_eq!(p.value_of(i.id), Some(want), "{}", i.label);
        }
        assert_eq!(p.value_of(ParamId::new(99, Slot::Strip, 0)), None);
    }

    #[test]
    fn params_list_every_knob_with_unique_ids() {
        let mut p = Project::new("P");
        let bus = p.add_bus("Verb");
        let t = p.add_track("Lead", TrackSource::Instrument(InstrumentSpec::new(Kind::Synth)));
        let s = &mut p.track_mut(t).unwrap().strip;
        s.inserts.push(EffectSpec::new(EffectKind::Delay));
        s.sends.push(Send { bus, level_db: -6.0, pre_fader: false });
        let all = p.params();
        let mut ids: Vec<u32> = all.iter().map(|i| i.id.pack()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all.len());
        assert!(all.iter().any(|i| i.label == "Lead to Verb: Send"));
        p.set_param(ParamId::new(t, Slot::Insert(0), 5), 0.9);
        assert_eq!(p.track(t).unwrap().strip.inserts[0].value(5), 0.9);
    }
}
