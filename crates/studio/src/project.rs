//! The project file: everything a song is made of, saved as versioned JSON. Audio stays in its own files,
//! named by [`SampleRef`]s; the app decodes them into a [`Bank`].

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::automation::Lane;
use crate::fx::{EffectKind, EffectSpec, PluginRef};
use crate::instrument::InstrumentSpec;
use crate::param::{
    Desc, INSERT_MIX, INSERT_ON, INSERT_PARAMS, ParamId, ParamInfo, SEND_PARAM, STRIP_FLIP, STRIP_FX, STRIP_GAIN,
    STRIP_MUTE, STRIP_PAN, STRIP_PARAMS, STRIP_SEND, STRIP_SWAP, STRIP_TRIM, STRIP_WIDTH, Slot,
};
use crate::sample::{Bank, Sample};
use crate::tempo::{TempoMap, Tick};

/// The file format this build writes; older ones are read and brought up to it.
pub const VERSION: u32 = 1;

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
}

fn always() -> f32 {
    1.0
}

impl Note {
    /// A plain note: played every pass, centred, unbent.
    pub fn new(start: Tick, len: Tick, key: u8, velocity: f32) -> Self {
        Self { start, len, key, velocity, mute: false, chance: 1.0, pan: 0.0, bend: 0.0, modulation: 0.0 }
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
    pub strip: Strip,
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
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClipBody {
    /// The pattern looped over the clip, starting `offset` ticks in.
    Pattern { id: u32, offset: Tick },
    /// A bank sample from frame `offset`.
    Audio { sample: u32, offset: u64, gain_db: f32 },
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
            inserts: Vec::new(),
            sends: Vec::new(),
            output: Output::Master,
            automation: Vec::new(),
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
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn from_json(text: &str) -> Result<Self, LoadError> {
        let v: serde_json::Value = serde_json::from_str(text).map_err(LoadError::Json)?;
        let version = v.get("version").and_then(serde_json::Value::as_u64).unwrap_or(0) as u32;
        if version > VERSION {
            return Err(LoadError::Newer(version));
        }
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
                t.clips.push(Clip { start, len, body: ClipBody::Audio { sample: sid, offset: 0, gain_db: 0.0 } });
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
            }
            for (n, fx) in strip.inserts.iter().enumerate() {
                let owner = format!("{name} {}", effect_name(&fx.kind));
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

pub fn effect_name(k: &EffectKind) -> &'static str {
    match k {
        EffectKind::Eq => "EQ",
        EffectKind::Compressor => "Compressor",
        EffectKind::Limiter => "Limiter",
        EffectKind::Reverb => "Reverb",
        EffectKind::Delay => "Delay",
        EffectKind::Distortion => "Distortion",
        EffectKind::Filter => "Filter",
        EffectKind::Duck => "Sidechain",
        EffectKind::Chorus => "Chorus",
        EffectKind::Phaser => "Phaser",
        EffectKind::Flanger => "Flanger",
        EffectKind::Gate => "Gate",
        EffectKind::Clipper => "Clipper",
        EffectKind::Width => "Width",
        EffectKind::Transient => "Transient",
        EffectKind::Plugin(_) => "Plugin",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instrument::Kind;

    #[test]
    fn a_project_survives_saving() {
        let mut p = Project::new("Demo");
        p.tempo.set(crate::PPQ * 16, 140.0);
        let pat = p.add_pattern("Beat", crate::PPQ * 4, vec![Note::new(0, 240, 36, 1.0)]);
        let t = p.add_track("Drums", TrackSource::Instrument(InstrumentSpec::new(Kind::Drums)));
        p.track_mut(t).unwrap().clips.push(Clip {
            start: 0,
            len: 3840,
            body: ClipBody::Pattern { id: pat, offset: 0 },
        });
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
        p.version = 0;
        assert_eq!(Project::from_json(&p.to_json()).unwrap().version, VERSION);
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
