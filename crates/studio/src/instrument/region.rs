//! What a sampler plays: regions of samples, each on its keys and velocities, with settings of its own over the
//! instrument's knobs. A sample across the keys is one region, a slicer or a set of pads one a key, a
//! multi-sample as many as it was recorded in.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::dsp::db_to_gain;
use crate::sample::{Bank, Sample};

/// How a region repeats part of itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Looping {
    #[default]
    Off,
    Forward,
    /// Forwards and backwards by turns.
    PingPong,
    /// Forward while the key is held, then on to the end.
    Held,
}

impl Looping {
    pub const ALL: [Looping; 4] = [Looping::Off, Looping::Forward, Looping::PingPong, Looping::Held];
}

/// Times in milliseconds, the sustain from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Envelope {
    pub delay: f32,
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
}

impl Default for Envelope {
    fn default() -> Self {
        Self { delay: 0.0, attack: 0.0, hold: 0.0, decay: 300.0, sustain: 1.0, release: 30.0 }
    }
}

/// What a filter lets through, by its place in a knob's range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pass {
    #[default]
    All,
    Low,
    High,
    Band,
    /// All but the band.
    Notch,
}

impl Pass {
    pub const ALL: [Pass; 5] = [Pass::All, Pass::Low, Pass::High, Pass::Band, Pass::Notch];
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tone {
    pub pass: Pass,
    /// Hertz.
    pub cutoff: f32,
    /// 0 to 1.
    pub resonance: f32,
}

/// What moves a region as it plays: a second envelope and an LFO, and how far each goes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Motion {
    pub envelope: Envelope,
    /// Semitones the envelope moves the pitch and the filter.
    pub pitch: f32,
    pub cutoff: f32,
    /// Hertz, and milliseconds the LFO takes to come in.
    pub rate: f32,
    pub fade: f32,
    /// Semitones the LFO moves the pitch and the filter, and how much of the level it takes away (0 to 1).
    pub wobble: f32,
    pub sweep: f32,
    pub tremble: f32,
}

impl Default for Motion {
    fn default() -> Self {
        let envelope = Envelope { decay: 100.0, sustain: 0.0, ..Envelope::default() };
        Self { envelope, pitch: 0.0, cutoff: 0.0, rate: 5.0, fade: 0.0, wobble: 0.0, sweep: 0.0, tremble: 0.0 }
    }
}

impl Motion {
    /// Whether it moves anything.
    pub fn moves(&self) -> bool {
        [self.pitch, self.cutoff, self.wobble, self.sweep, self.tremble].iter().any(|v| *v != 0.0)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Region {
    /// The bank sample, and the frames of it played (to its end when `to` is none).
    pub sample: u32,
    pub from: usize,
    pub to: Option<usize>,
    /// The keys and velocities (1 to 127) it plays for, both ends in.
    pub keys: (u8, u8),
    pub velocities: (u8, u8),
    /// The key it plays at its own pitch on; none takes the Root key knob's.
    pub root: Option<u8>,
    /// Semitones a key moves it: 1 across the keys, 0 the same on all.
    pub track: f32,
    /// Semitones.
    pub tune: f32,
    pub gain_db: f32,
    /// -1 to 1.
    pub pan: f32,
    /// None takes the Loop knob's; its frames count from the sample's start, none the whole region.
    pub looping: Option<Looping>,
    pub loop_frames: Option<(usize, usize)>,
    /// Milliseconds its loop's end fades into what comes before its start; 0 takes the Loop fade knob's.
    pub loop_fade: f32,
    pub reverse: bool,
    /// Plays to its end however short the note.
    pub one_shot: bool,
    /// Sounding regions of the same group are cut when it starts; 0 is none.
    pub choke: u8,
    /// Another group it cuts without being one of it; 0 is none.
    pub cuts: u8,
    /// Its turn among the regions a key plays one after another, and how many there are.
    pub turn: Option<(u8, u8)>,
    /// The part of a random draw from 0 to 1 it plays for.
    pub chance: (f32, f32),
    /// Its own envelope, filter and movement, in place of the knobs'.
    pub envelope: Option<Envelope>,
    pub tone: Option<Tone>,
    pub motion: Option<Motion>,
    /// How much of the knob's "Velocity to volume" it takes, 0 to 1.
    pub touch: f32,
    /// The tempo it was played at: with the song's another, it is stretched to it as it plays.
    pub bpm: Option<f32>,
    /// How fast it goes by at the same pitch: 1 as recorded, 0.5 takes twice as long.
    pub speed: f32,
    /// Which of the track's outputs it goes to: 0 its own strip.
    pub output: u8,
}

impl Default for Region {
    fn default() -> Self {
        Self {
            sample: 0,
            from: 0,
            to: None,
            keys: (0, 127),
            velocities: (1, 127),
            root: None,
            track: 1.0,
            tune: 0.0,
            gain_db: 0.0,
            pan: 0.0,
            looping: None,
            loop_frames: None,
            loop_fade: 0.0,
            reverse: false,
            one_shot: false,
            choke: 0,
            cuts: 0,
            turn: None,
            chance: (0.0, 1.0),
            envelope: None,
            tone: None,
            motion: None,
            touch: 1.0,
            bpm: None,
            speed: 1.0,
            output: 0,
        }
    }
}

impl Region {
    /// `sample` whole, across the keys.
    pub fn new(sample: u32) -> Self {
        Self { sample, ..Self::default() }
    }

    /// `sample` on one key at its own pitch.
    pub fn on_key(sample: u32, key: u8) -> Self {
        Self { sample, keys: (key, key), track: 0.0, ..Self::default() }
    }
}

/// A region ready to play: its sample held, its frames within it, its gains worked out.
#[derive(Clone, Debug)]
pub(super) struct Zone {
    pub sample: Arc<Sample>,
    pub from: usize,
    pub to: usize,
    pub loop_frames: Option<(usize, usize)>,
    pub gain: f32,
    /// One of the slices, played in place of the whole while the Slices knob is on.
    pub slice: bool,
    pub region: Region,
}

impl Zone {
    pub fn new(sample: Arc<Sample>, region: Region) -> Option<Self> {
        let n = sample.len();
        let (from, to) = (region.from.min(n), region.to.unwrap_or(n).min(n));
        let loop_frames = region.loop_frames.map(|(a, b)| (a.clamp(from, to), b.clamp(from, to))).filter(|l| l.1 > l.0);
        let gain = db_to_gain(region.gain_db);
        (to > from).then_some(Self { sample, from, to, loop_frames, gain, slice: false, region })
    }

    pub fn all(regions: &[Region], bank: &Bank) -> Vec<Zone> {
        regions.iter().filter_map(|r| Zone::new(bank.get(r.sample)?.clone(), r.clone())).collect()
    }

    /// Whether it plays `key` at `velocity` (1 to 127), at the key's `turn` and with `luck` drawn from 0 to 1.
    pub fn takes(&self, key: u8, velocity: u8, turn: u32, luck: f32) -> bool {
        let r = &self.region;
        (r.keys.0..=r.keys.1).contains(&key)
            && (r.velocities.0..=r.velocities.1).contains(&velocity)
            && r.turn.is_none_or(|(at, of)| turn % u32::from(of.max(1)) == u32::from(at))
            && luck >= r.chance.0
            && (luck < r.chance.1 || r.chance.1 >= 1.0)
    }
}
