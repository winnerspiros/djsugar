//! Effect units: `[EffectRack1_EffectUnitN]` holds three effect slots in series, `[EffectRack1_EffectUnitN_EffectM]`, and is routed to any of the decks and the main mix. Each (unit, slot, target) has its own effect instance so a unit can process both decks
//! and the main mix at once. All memory is allocated here, up front, and nothing is allocated on the audio thread. Delay memory sits in a [`Pool`] of buffers in two sizes (two seconds of stereo for the echoes, rolls and brakes, and enough for the reverb and
//! flanger), lent to an instance when it starts sounding and taken back once it has gone quiet, so the rack holds a few buffers instead of one big one per instance. A slot fades out before it switches, and fades in and out when it is turned on or off.

use std::f32::consts::{PI, TAU};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use djsugar_control::{Behavior, ControlHandle, ControlRegistry};
use djsugar_plugin_host::{Connection, Midi, Transport};

use crate::controls::{
    BEAT_FX_UNIT, EFFECTS_PER_UNIT, Edge, FX_DECKS, MIC_FX_UNIT, NUM_DECKS, NUM_EFFECT_UNITS, deck_group, effect_group,
    effect_unit_group,
};
use crate::dsp::{BandSplit, Svf};
use crate::inputs::{MICROPHONE, NUM_INPUTS, input_group};
use crate::sampler::NUM_SAMPLERS;

/// The built-in effects, in `loaded_effect` order.
pub const AVAILABLE_EFFECTS: [&str; 55] = [
    "Echo",
    "Reverb",
    "Filter",
    "Flanger",
    "Bitcrusher",
    "Phaser",
    "Gate",
    "Roll",
    "Echo Out",
    "Brake",
    "Noise",
    "Spiral",
    "Drive",
    "Chorus",
    "Ladder",
    "Hall",
    "Rev Roll",
    "Filter Echo",
    "Tremolo",
    "Autopan",
    "Compressor",
    "Tape Echo",
    "Glitch",
    "Backspin",
    "Pitch Shift",
    "Metronome",
    "Loudness",
    "Balance",
    "Graphic EQ",
    "Param EQ",
    "Auto Gain",
    "Autotune",
    "Pump",
    "Sweep",
    "Shimmer",
    "Tape Stop",
    "White Noise",
    "Gain",
    "Key Comparison",
    "Auto Filter",
    "Delay",
    "Ping Pong",
    "Helix",
    "Triplet Filter",
    "Triplet Roll",
    "Reverse",
    "Mobius",
    "Barber Pole",
    "Stretch",
    "Freeze",
    "Ring Mod",
    "Formant",
    "Peak Filter",
    "Bouncer",
    "Wormhole",
];

/// Parameter knobs (`parameterK`) and buttons (`button_parameterK`) per slot.
pub const MAX_PARAMETERS: usize = 8;
/// How many of them the first effects use; the equalizers and the automatic gain take more.
const KNOBS: usize = 4;
pub const MAX_BUTTON_PARAMETERS: usize = 2;

/// The effects each slot starts with, as `loaded_effect` values.
/// Each deck's own unit starts with Reverb, Echo and Gate (a beat-synced cut); the fourth slot
/// starts empty.
pub const DEFAULT_EFFECTS: [[usize; EFFECTS_PER_UNIT]; NUM_EFFECT_UNITS] = [
    [2, 1, 7, 0],
    [2, 1, 7, 0],
    [2, 1, 7, 0],
    [2, 1, 7, 0],
    [1, 0, 0, 0],
    [0; 4],
    [0; 4],
    [0; 4],
    [0; 4],
    [2, 1, 3, 0],
];

/// How long a released effect's tail rings on, in beats (see `release`).
const RELEASE_BEATS: f32 = 8.0;
/// Taps further apart than this, in seconds, start a new tap tempo.
pub(crate) const TAP_GAP: f64 = 2.0;
/// Tap intervals averaged into the tapped tempo.
pub(crate) const TAPS: usize = 4;

/// `loaded_effect` values from here on are plugins: `PLUGIN_BASE + i` is
/// plugin `i` of the list the app hands the plugin host (see
/// [`crate::plugins::PluginHost::set_plugins`]).
pub const PLUGIN_BASE: usize = KINDS.len() + 1;
/// The most plugins a slot can choose from.
pub const MAX_PLUGINS: usize = 1024;

/// How long one plugin may take in a buffer that started at `start`: half the buffer, and all plugins together no more than
/// [`PLUGIN_SHARE`] of it, so several slow plugins can't make the audio drop out (each waits in turn). `None` once the buffer's
/// plugin time is used up: that plugin plays dry this buffer without being sent the block, so it isn't counted late.
fn plugin_deadline(start: std::time::Instant, frames: usize, sample_rate: f32) -> Option<std::time::Duration> {
    let block = std::time::Duration::from_secs_f32(frames as f32 / sample_rate);
    let left = (start + block.mul_f32(PLUGIN_SHARE)).checked_duration_since(std::time::Instant::now())?;
    // Too little left to be worth a round trip.
    (left >= std::time::Duration::from_micros(100)).then(|| left.min(block / 2))
}

/// The part of each buffer's time that plugins may use together.
const PLUGIN_SHARE: f32 = 0.6;

/// The plugin a `loaded_effect` value refers to, as an index into the list.
pub fn plugin_index(loaded_effect: f64) -> Option<usize> {
    let v = loaded_effect.round();
    (v >= PLUGIN_BASE as f64).then(|| v as usize - PLUGIN_BASE)
}

/// The name of the effect a `loaded_effect` value refers to: 1 is the first of
/// [`AVAILABLE_EFFECTS`], 0 means the slot is empty ("").
pub fn effect_name(loaded_effect: f64) -> &'static str {
    Kind::from_loaded(loaded_effect).map_or("", |k| AVAILABLE_EFFECTS[k as usize])
}

/// The 0..1 value of the loaded effect's beat-synced time knob for `beats`, as the slot's beat switch sets it:
/// the knob's index and value, at the nearest power of two it allows. None for an effect with no time knob.
pub fn beats_value(loaded_effect: f64, beats: f64) -> Option<(usize, f64)> {
    let (i, lo, hi, inverted) = Kind::from_loaded(loaded_effect).and_then(time_parameter)?;
    let power = if beats > 0.0 { beats.log2().round() as i32 } else { 0 }.clamp(lo.max(BEATS_MIN), hi.min(BEATS_MAX));
    let p = f64::from(power - lo) / f64::from(hi - lo);
    Some((i, if inverted { 1.0 - p } else { p }))
}

/// Names of the loaded effect's parameters, in `parameterK` order.
pub fn parameter_names(loaded_effect: f64) -> &'static [&'static str] {
    Kind::from_loaded(loaded_effect).map_or(&[], |k| MANIFESTS[k as usize].names)
}

/// Where those parameters start, each 0..1.
pub fn parameter_defaults(loaded_effect: f64) -> &'static [f64] {
    Kind::from_loaded(loaded_effect).map_or(&[], |k| MANIFESTS[k as usize].defaults)
}

/// Signal paths an effect unit can be routed to: the decks, the main mix,
/// then the inputs (see [`crate::inputs`]).
/// The sample slots, as one bus: those routed to a unit go through it together.
pub(crate) const SAMPLERS: usize = NUM_DECKS + 1 + NUM_INPUTS;
pub(crate) const TARGETS: usize = SAMPLERS + 1;
pub(crate) const MAIN: usize = NUM_DECKS;

/// The target of input `input` (see [`crate::inputs`]).
pub(crate) const fn input_target(input: usize) -> usize {
    MAIN + 1 + input
}

/// Whether `unit` can process `target`: the microphone's unit only the
/// inputs, the others only the decks and the main mix. Instances are only
/// made for these pairs, which keeps the rack's memory down.
fn routable(unit: usize, target: usize) -> bool {
    (unit == MIC_FX_UNIT) == (target > MAIN && target != SAMPLERS)
}

/// A unit's control that routes it to `target`.
pub(crate) fn route_name(target: usize) -> String {
    let group = if target == MAIN {
        "[Master]".to_string()
    } else if target == SAMPLERS {
        "[Samplers]".to_string()
    } else if target > MAIN {
        input_group(target - MAIN - 1).to_string()
    } else {
        deck_group(target)
    };
    format!("group_{group}_enable")
}

/// Each (unit, slot, target)'s instance number, if the unit can be routed
/// there. The plugin host uses the same numbers.
pub(crate) type Indices = [[[Option<u16>; TARGETS]; EFFECTS_PER_UNIT]; NUM_EFFECT_UNITS];

pub(crate) fn instance_indices() -> (Indices, usize) {
    let mut n = 0;
    let index = std::array::from_fn(|u| {
        std::array::from_fn(|_| {
            std::array::from_fn(|t| {
                routable(u, t).then(|| {
                    n += 1;
                    n as u16 - 1
                })
            })
        })
    });
    (index, n)
}

/// Longest echo, in seconds; it sizes the pool's long buffers.
const ECHO_MAX_SECONDS: f32 = 2.0;
const FLANGER_MAX_SECONDS: f32 = 0.02;

/// Buffers in the rack's pool, of each size. More effects than this sounding at once (each on
/// each of its targets) is far beyond any real set: four decks with three echoes each, plus the
/// Beat FX on two decks and pad FX, is about 20. An effect that finds the pool empty stays off.
const LONG_BUFFERS: usize = 32;
const SHORT_BUFFERS: usize = 32;

/// The delay memory an effect needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Memory {
    None,
    /// The reverb's tank or the flanger's delay: [`short_size`].
    Short,
    /// Two seconds of stereo: [`long_size`].
    Long,
}

/// Floats in a long buffer: Echo's stereo delay line, which Roll, Brake,
/// Echo Out and Spiral use too.
fn long_size(sample_rate: f32) -> usize {
    (2 * Echo::new(sample_rate).len).max(pro::Shimmer::size(sample_rate))
}

/// Floats in a short buffer: the reverb's tank, or the flanger's lines.
fn short_size(sample_rate: f32) -> usize {
    Reverb::new(sample_rate).size.max(2 * Flanger::new(sample_rate).len).max(extra::Chorus::size(sample_rate))
}

/// Delay buffers waiting to be lent to an instance. Both stacks are created
/// with room for every buffer, so giving one back never allocates.
struct Pool {
    long: Vec<Box<[f32]>>,
    short: Vec<Box<[f32]>>,
    long_size: usize,
    short_size: usize,
}

impl Pool {
    fn new(sample_rate: f32, long: usize, short: usize) -> Self {
        let long_size = long_size(sample_rate);
        let short_size = short_size(sample_rate);
        let make = |n: usize, size: usize| {
            let mut v = Vec::with_capacity(long + short);
            v.extend((0..n).map(|_| vec![0.0f32; size].into_boxed_slice()));
            v
        };
        Self { long: make(long, long_size), short: make(short, short_size), long_size, short_size }
    }

    /// A buffer at least as big as `need`: a short one if there is one left,
    /// otherwise a long one.
    fn take(&mut self, need: Memory) -> Option<Box<[f32]>> {
        match need {
            Memory::None => None,
            Memory::Short => self.short.pop().or_else(|| self.long.pop()),
            Memory::Long => self.long.pop(),
        }
    }

    fn give(&mut self, buf: Box<[f32]>) {
        if buf.is_empty() {
            return;
        }
        if buf.len() >= self.long_size {
            self.long.push(buf);
        } else {
            self.short.push(buf);
        }
    }

    /// Whether `buf` is big enough for an effect needing `need`.
    fn fits(&self, buf: &[f32], need: Memory) -> bool {
        match need {
            Memory::None => true,
            Memory::Short => buf.len() >= self.short_size,
            Memory::Long => buf.len() >= self.long_size,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Echo,
    Reverb,
    Filter,
    Flanger,
    Bitcrusher,
    Phaser,
    Gate,
    Roll,
    EchoOut,
    Brake,
    Noise,
    Spiral,
    Drive,
    Chorus,
    Ladder,
    Hall,
    RevRoll,
    FilterEcho,
    Tremolo,
    Autopan,
    Compressor,
    TapeEcho,
    Glitch,
    Backspin,
    PitchShift,
    Metronome,
    Loudness,
    Balance,
    GraphicEq,
    ParamEq,
    AutoGain,
    Autotune,
    Pump,
    BandSweep,
    Shimmer,
    TapeStop,
    WhiteNoise,
    Gain,
    KeyComparison,
    AutoFilter,
    Delay,
    PingPong,
    Helix,
    TripletFilter,
    TripletRoll,
    Reverse,
    Mobius,
    BarberPole,
    Stretch,
    Freeze,
    RingMod,
    Formant,
    PeakFilter,
    Bouncer,
    Wormhole,
}

const KINDS: [Kind; 55] = [
    Kind::Echo,
    Kind::Reverb,
    Kind::Filter,
    Kind::Flanger,
    Kind::Bitcrusher,
    Kind::Phaser,
    Kind::Gate,
    Kind::Roll,
    Kind::EchoOut,
    Kind::Brake,
    Kind::Noise,
    Kind::Spiral,
    Kind::Drive,
    Kind::Chorus,
    Kind::Ladder,
    Kind::Hall,
    Kind::RevRoll,
    Kind::FilterEcho,
    Kind::Tremolo,
    Kind::Autopan,
    Kind::Compressor,
    Kind::TapeEcho,
    Kind::Glitch,
    Kind::Backspin,
    Kind::PitchShift,
    Kind::Metronome,
    Kind::Loudness,
    Kind::Balance,
    Kind::GraphicEq,
    Kind::ParamEq,
    Kind::AutoGain,
    Kind::Autotune,
    Kind::Pump,
    Kind::BandSweep,
    Kind::Shimmer,
    Kind::TapeStop,
    Kind::WhiteNoise,
    Kind::Gain,
    Kind::KeyComparison,
    Kind::AutoFilter,
    Kind::Delay,
    Kind::PingPong,
    Kind::Helix,
    Kind::TripletFilter,
    Kind::TripletRoll,
    Kind::Reverse,
    Kind::Mobius,
    Kind::BarberPole,
    Kind::Stretch,
    Kind::Freeze,
    Kind::RingMod,
    Kind::Formant,
    Kind::PeakFilter,
    Kind::Bouncer,
    Kind::Wormhole,
];

impl Kind {
    fn from_loaded(v: f64) -> Option<Kind> {
        let i = v.round();
        (i >= 1.0 && i <= KINDS.len() as f64).then(|| KINDS[i as usize - 1])
    }

    /// Whether switching it off lets its echoes or reverb ring out instead of cutting them.
    fn trails(self) -> bool {
        matches!(
            self,
            Kind::Echo
                | Kind::Reverb
                | Kind::Hall
                | Kind::FilterEcho
                | Kind::TapeEcho
                | Kind::Shimmer
                | Kind::Delay
                | Kind::PingPong
                | Kind::Helix
                | Kind::Wormhole
        )
    }

    /// The delay memory the effect needs from the pool.
    fn memory(self) -> Memory {
        match self {
            Kind::Echo
            | Kind::Roll
            | Kind::EchoOut
            | Kind::Brake
            | Kind::Spiral
            | Kind::Hall
            | Kind::RevRoll
            | Kind::FilterEcho
            | Kind::TapeEcho
            | Kind::Glitch
            | Kind::Backspin
            | Kind::PitchShift
            | Kind::Autotune
            | Kind::Shimmer
            | Kind::TapeStop => Memory::Long,
            Kind::Reverb | Kind::Flanger | Kind::Chorus => Memory::Short,
            Kind::Filter
            | Kind::Bitcrusher
            | Kind::Phaser
            | Kind::Gate
            | Kind::Noise
            | Kind::Drive
            | Kind::Ladder
            | Kind::Tremolo
            | Kind::Autopan
            | Kind::Compressor
            | Kind::Metronome
            | Kind::Loudness
            | Kind::Balance
            | Kind::GraphicEq
            | Kind::ParamEq
            | Kind::AutoGain
            | Kind::Pump
            | Kind::BandSweep
            | Kind::WhiteNoise
            | Kind::Gain
            | Kind::KeyComparison
            | Kind::AutoFilter => Memory::None,
            added if added::memory(added) => Memory::Long,
            _ => Memory::None,
        }
    }
}

/// An effect's parameters (all normalized 0..1) and their defaults.
struct Manifest {
    names: &'static [&'static str],
    defaults: &'static [f64],
}

const MANIFESTS: [Manifest; 55] = [
    Manifest { names: &["Time", "Feedback", "Ping Pong", "Send"], defaults: &[0.5, 0.5, 0.0, 1.0] },
    Manifest { names: &["Decay", "Bandwidth", "Damping", "Send"], defaults: &[0.5, 0.75, 0.5, 1.0] },
    Manifest { names: &["Low Pass", "Resonance", "High Pass"], defaults: &[1.0, 0.25, 0.0] },
    Manifest { names: &["Speed", "Depth", "Manual", "Regeneration"], defaults: &[0.4, 0.5, 0.4, 0.5] },
    Manifest { names: &["Bit Depth", "Downsampling"], defaults: &[1.0, 1.0] },
    Manifest { names: &["Speed", "Depth", "Feedback", "Stages"], defaults: &[0.4, 0.5, 0.5, 0.4] },
    Manifest { names: &["Length", "Depth", "Width"], defaults: &[0.5, 0.8, 0.5] },
    Manifest { names: &["Rate"], defaults: &[0.25] },
    Manifest { names: &["Time", "Feedback", "Length"], defaults: &[0.5, 0.6, 0.67] },
    Manifest { names: &["Length"], defaults: &[0.33] },
    Manifest { names: &["Level", "Sweep", "Resonance"], defaults: &[0.5, 0.5, 0.4] },
    Manifest { names: &["Time", "Feedback", "Send"], defaults: &[0.67, 0.6, 1.0] },
    Manifest { names: &["Drive", "Tone"], defaults: &[0.5, 0.7] },
    Manifest { names: &["Time", "Depth", "Spread"], defaults: &[0.5, 0.5, 0.7] },
    Manifest { names: &["Cutoff", "Resonance", "Drive"], defaults: &[1.0, 0.5, 0.3] },
    Manifest { names: &["Decay", "Pre-delay", "Damping", "Send"], defaults: &[0.5, 0.3, 0.4, 1.0] },
    Manifest { names: &["Rate"], defaults: &[0.25] },
    Manifest { names: &["Time", "Feedback", "Filter", "Send"], defaults: &[0.5, 0.6, 0.75, 1.0] },
    Manifest { names: &["Rate", "Depth", "Shape", "Width"], defaults: &[0.67, 0.8, 0.0, 0.5] },
    Manifest { names: &["Period", "Width", "Smoothing"], defaults: &[0.75, 0.8, 0.5] },
    Manifest { names: &["Amount", "Attack", "Release", "Mix"], defaults: &[0.3, 0.667, 0.467, 1.0] },
    Manifest { names: &["Time", "Feedback", "Age", "Send"], defaults: &[0.5, 0.55, 0.35, 1.0] },
    Manifest { names: &["Step", "Chance", "Reverse", "Half Speed"], defaults: &[0.5, 0.5, 0.25, 0.15] },
    Manifest { names: &["Time", "Mix"], defaults: &[0.4, 1.0] },
    Manifest { names: &["Pitch", "Mix", "Grain"], defaults: &[0.5, 1.0, 0.5] },
    Manifest { names: &["BPM", "Sync", "Level"], defaults: &[0.666, 1.0, 0.889] },
    Manifest { names: &["Loudness"], defaults: &[0.5] },
    Manifest { names: &["Balance", "Mid/Side", "Bypass"], defaults: &[0.5, 0.5, 0.0] },
    Manifest {
        names: &["81 Hz", "100 Hz", "222 Hz", "494 Hz", "1.1 kHz", "2.4 kHz", "5.4 kHz", "9.8 kHz"],
        defaults: &[0.5; 8],
    },
    Manifest {
        names: &["Gain 1", "Q 1", "Center 1", "Gain 2", "Q 2", "Center 2"],
        defaults: &[0.5, 0.5, 0.466, 0.5, 0.5, 0.688],
    },
    Manifest {
        names: &["Threshold", "Target", "Gain", "Knee", "Attack", "Release"],
        defaults: &[0.4286, 0.5, 0.487, 0.4167, 0.2943, 0.3329],
    },
    Manifest { names: &["Speed", "Key", "Scale", "Mix"], defaults: &[0.1, 0.0, 0.0, 1.0] },
    Manifest { names: &["Rate", "Depth", "Release", "Band"], defaults: &[0.5, 0.6, 0.5556, 0.0] },
    Manifest { names: &["Sweep", "Resonance"], defaults: &[0.5, 0.5] },
    Manifest {
        names: &["Amount", "Decay", "Shimmer", "Interval", "Tone", "Freeze"],
        defaults: &[1.0, 0.5268, 0.5, 0.0, 0.6, 0.0],
    },
    Manifest { names: &["Time", "Mix", "Curve", "Quantize"], defaults: &[0.5, 1.0, 0.6, 1.0] },
    Manifest { names: &["Amount", "Color", "Resonance", "Follow"], defaults: &[0.0, 0.5, 0.3, 0.5] },
    Manifest { names: &["Gain", "Clip"], defaults: &[0.5, 0.0] },
    Manifest {
        names: &["Key", "Tuning", "BPM", "Measure", "Sync", "Gain", "Chord"],
        defaults: &[0.75, 0.4902, 0.4286, 0.4286, 1.0, 0.7037, 0.0],
    },
    Manifest {
        names: &["Rate", "Amount", "Cutoff", "Resonance", "Shape", "Drive"],
        defaults: &[0.625, 1.0, 0.25, 0.55, 0.0, 0.3],
    },
    Manifest { names: &["Time", "Level", "Tone", "Send"], defaults: &[0.6667, 0.8, 0.5, 1.0] },
    Manifest { names: &["Time", "Feedback", "Width", "Send"], defaults: &[0.5, 0.55, 1.0, 1.0] },
    Manifest { names: &["Time", "Hold", "Spin", "Send"], defaults: &[0.75, 0.85, 0.4, 1.0] },
    Manifest { names: &["Time", "Depth", "Resonance", "Shape"], defaults: &[0.5, 0.8, 0.4, 0.0] },
    Manifest { names: &["Rate"], defaults: &[0.5] },
    Manifest { names: &["Length", "Mix"], defaults: &[0.75, 1.0] },
    Manifest { names: &["Time", "Level", "Wave", "Direction"], defaults: &[0.6, 0.5, 0.0, 0.0] },
    Manifest { names: &["Time", "Depth", "Feedback", "Direction"], defaults: &[0.4, 0.8, 0.5, 0.0] },
    Manifest { names: &["Stretch", "Pitch", "Grain", "Mix"], defaults: &[0.3333, 0.5, 0.4, 1.0] },
    Manifest { names: &["Window", "Grain", "Spread", "Mix"], defaults: &[0.6667, 0.4, 0.4, 1.0] },
    Manifest { names: &["Frequency", "Mix", "Width"], defaults: &[0.5, 0.7, 0.3] },
    Manifest { names: &["Rate", "Vowel", "Depth", "Resonance", "Mix"], defaults: &[0.4, 0.5, 0.6, 0.5, 1.0] },
    Manifest { names: &["Frequency", "Resonance", "Drive"], defaults: &[0.5, 0.5, 0.3] },
    Manifest { names: &["Time", "Curve", "Decay", "Mix"], defaults: &[0.6667, 0.5, 0.6, 1.0] },
    Manifest { names: &["Amount", "Direction"], defaults: &[0.0, 0.0] },
];

/// The beat switch's range: 1/16 to 4 beats, as powers of two.
const BEATS_MIN: i32 = -4;
const BEATS_MAX: i32 = 2;
/// Where a slot's beat switch starts.
const DEFAULT_BEATS: f64 = 0.25;

/// The parameter that sets an effect's length in beats, as
/// (index, lowest and highest power of two, inverted): the inverse of
/// how its `process` reads it with [`beats`].
fn time_parameter(kind: Kind) -> Option<(usize, i32, i32, bool)> {
    match kind {
        Kind::Echo | Kind::FilterEcho | Kind::TapeEcho => Some((0, -4, 2, false)),
        Kind::Flanger | Kind::Phaser => Some((0, -1, 5, true)),
        Kind::Gate => Some((0, -4, 0, false)),
        Kind::Roll | Kind::RevRoll => Some((0, -4, 0, true)),
        Kind::EchoOut | Kind::Spiral => Some((0, -2, 0, false)),
        Kind::Brake => Some((0, 0, 3, false)),
        Kind::Chorus => Some((0, 0, 2, false)),
        Kind::Tremolo => Some((0, -4, 2, false)),
        Kind::Autopan => Some((0, -2, 2, false)),
        Kind::Glitch => Some((0, -4, 0, false)),
        Kind::Backspin => Some((0, -2, 3, false)),
        Kind::Pump => Some((0, -3, 3, false)),
        Kind::TapeStop => Some((0, -2, 4, false)),
        Kind::AutoFilter => Some((0, -3, 5, false)),
        Kind::Reverb
        | Kind::Filter
        | Kind::Bitcrusher
        | Kind::Noise
        | Kind::Drive
        | Kind::Ladder
        | Kind::Hall
        | Kind::Compressor
        | Kind::PitchShift
        | Kind::Autotune
        | Kind::Metronome
        | Kind::Loudness
        | Kind::Balance
        | Kind::GraphicEq
        | Kind::ParamEq
        | Kind::AutoGain
        | Kind::BandSweep
        | Kind::Shimmer
        | Kind::WhiteNoise
        | Kind::Gain
        | Kind::KeyComparison => None,
        added => added::time_parameter(added),
    }
}

/// The parameters the meta knob drives:
/// meta 0 is subtle and 1 strong. The knob is unipolar, so Filter is neutral
/// at 0 and turning up sweeps its high-pass.
fn link(kind: Kind, meta: f64) -> [Option<f64>; MAX_PARAMETERS] {
    let first: [Option<f64>; KNOBS] = match kind {
        // The click's level; how much contour; towards the right.
        Kind::Metronome => [None, None, Some(meta), None],
        Kind::Loudness => [Some(1.0 - meta), None, None, None],
        Kind::Balance | Kind::ParamEq => [Some(0.5 + 0.5 * meta), None, None, None],
        // A smile: both ends up together.
        Kind::GraphicEq => {
            let up = Some(0.5 + 0.5 * meta);
            return [up, None, None, None, None, None, None, up];
        }
        // How much gain it may add.
        Kind::AutoGain => [None, None, Some(meta), None],
        // The note's level, up to 0 dB.
        Kind::KeyComparison => {
            let mut all = [None; MAX_PARAMETERS];
            all[5] = Some(meta * 24.0 / 27.0);
            return all;
        }
        // Turning up opens the band-pass side of the sweep, or adds gain.
        Kind::BandSweep | Kind::Gain => [Some(0.5 + 0.5 * meta), None, None, None],
        Kind::Shimmer | Kind::WhiteNoise => [Some(meta), None, None, None],
        Kind::Pump | Kind::TapeStop | Kind::AutoFilter => [None, Some(meta), None, None],
        Kind::Echo | Kind::Reverb | Kind::Hall | Kind::TapeEcho => [None, None, None, Some(meta)],
        Kind::Filter => [Some(1.0), None, Some(meta), None],
        Kind::Flanger | Kind::Phaser | Kind::Gate | Kind::Tremolo | Kind::Autopan | Kind::Glitch => {
            [None, Some(meta), None, None]
        }
        // Bitcrusher and Noise leave their second control to the FX bar's
        // slider.
        Kind::Bitcrusher => [None, Some(1.0 - 0.95 * meta), None, None],
        // Turning up rolls shorter slices; brakes and echo-outs get longer.
        // Their length is the slot's beat switch.
        Kind::Roll | Kind::RevRoll | Kind::Brake => [None; KNOBS],
        Kind::EchoOut => [None, Some(meta), None, None],
        Kind::Noise => [Some(meta), None, None, None],
        // Pioneer's Spiral: the depth sets the feedback and the balance together.
        Kind::Spiral => [None, Some(0.4 + 0.6 * meta), Some(meta), None],
        // Drive leaves its tone to the FX bar's slider.
        Kind::Drive | Kind::Compressor | Kind::PitchShift => [Some(meta), None, None, None],
        // Turning up corrects faster, to the hard, stepped sound.
        Kind::Autotune => [Some(1.0 - meta), None, None, None],
        Kind::Backspin => [None, Some(meta), None, None],
        Kind::Chorus => [None, Some(meta), None, None],
        // Turning up closes the ladder, from fully open.
        Kind::Ladder => [Some(1.0 - 0.85 * meta), None, None, None],
        // Opens the send and sweeps the high-pass in the repeats up.
        Kind::FilterEcho => [None, None, Some(0.5 + 0.5 * meta), Some(meta)],
        added => return added::link(added, meta),
    };
    std::array::from_fn(|k| first.get(k).copied().flatten())
}

/// Four knobs as the first of a full set.
fn wide(p: [f32; KNOBS]) -> [f32; MAX_PARAMETERS] {
    std::array::from_fn(|k| p.get(k).copied().unwrap_or(0.0))
}

/// The longest free delay a slot takes, in milliseconds.
pub const MAX_DELAY_MS: f64 = 1000.0;

struct SlotControls {
    enabled: ControlHandle,
    meta: ControlHandle,
    /// Length in beats, 1/16 to 4 (0 for effects without one), as the
    /// slot's beat switch shows it.
    beats: ControlHandle,
    beats_seen: f64,
    params: [ControlHandle; MAX_PARAMETERS],
    loaded_effect: ControlHandle,
    loaded: ControlHandle,
    num_parameters: ControlHandle,
    /// parameterN_loaded: whether the loaded effect has knob N.
    param_loaded: [ControlHandle; MAX_PARAMETERS],
    #[allow(dead_code)] // read by the plugin host through the registry
    show_editor: ControlHandle,
    effect_selector: ControlHandle,
    next: ControlHandle,
    prev: ControlHandle,
    clear: ControlHandle,
    edges: [Edge; 3],
    /// The effect the parameters are set up for.
    kind: Option<Kind>,
    /// Or the plugin, by its place in the plugin list.
    plugin: Option<u16>,
    /// `[Master],num_plugins`: how many plugins the selector steps through.
    num_plugins: ControlHandle,
    meta_seen: f64,
    /// The slot's output level, 0 to 1.
    level: ControlHandle,
    /// How long after it is switched on the slot starts, and how far its beat-locked rhythm is shifted: beats of
    /// the target's grid plus free milliseconds.
    delay_beats: ControlHandle,
    delay_ms: ControlHandle,
    /// When the slot was last switched on, in the rack's seconds; NaN while it is off.
    armed_at: f64,
}

impl SlotControls {
    fn create(reg: &ControlRegistry, unit: usize, slot: usize) -> Self {
        let g = effect_group(unit, slot);
        let g = g.as_str();
        let n = (KINDS.len() + MAX_PLUGINS) as f64;
        for k in 1..=MAX_BUTTON_PARAMETERS {
            reg.toggle(g, &format!("button_parameter{k}"));
        }
        reg.indicator(g, "num_button_parameters", MAX_BUTTON_PARAMETERS as f64);
        // Stored only: a third button some mappings light, and a slot slip no effect here has.
        reg.toggle(g, "button_parameter3");
        reg.toggle(g, "slip_enabled");
        let mut s = Self {
            enabled: reg.toggle(g, "enabled"),
            // The Beat FX and the mic's effects start half way, so turning
            // them on is heard at once.
            meta: reg.create(
                g,
                "meta",
                if unit == BEAT_FX_UNIT || unit == MIC_FX_UNIT { 0.5 } else { 0.0 },
                0.0,
                1.0,
                Behavior::Linear,
            ),
            beats: reg.create(g, "beats", 1.0, 0.0, 4.0, Behavior::Linear),
            beats_seen: f64::NAN,
            params: std::array::from_fn(|k| {
                reg.create(g, &format!("parameter{}", k + 1), 0.5, 0.0, 1.0, Behavior::Linear)
            }),
            loaded_effect: reg.create(g, "loaded_effect", DEFAULT_EFFECTS[unit][slot] as f64, 0.0, n, Behavior::Linear),
            loaded: reg.indicator(g, "loaded", 1.0),
            num_parameters: reg.indicator(g, "num_parameters", MAX_PARAMETERS as f64),
            param_loaded: std::array::from_fn(|k| reg.indicator(g, &format!("parameter{}_loaded", k + 1), 1.0)),
            // A plugin's own window: the plugin host opens it while this is
            // on, and turns it off when the window closes.
            show_editor: reg.toggle(g, "show_editor"),
            effect_selector: reg.create(g, "effect_selector", 0.0, -n, n, Behavior::Free),
            next: reg.push(g, "next_effect"),
            prev: reg.push(g, "prev_effect"),
            clear: reg.push(g, "clear"),
            edges: [Edge::default(); 3],
            kind: None,
            plugin: None,
            num_plugins: reg.indicator("[Master]", "num_plugins", MAX_PLUGINS as f64),
            meta_seen: f64::NAN,
            level: reg.create(g, "level", 1.0, 0.0, 1.0, Behavior::Linear),
            delay_beats: reg.create(g, "delay_beats", 0.0, 0.0, 4.0, Behavior::Linear),
            delay_ms: reg.create(g, "delay_ms", 0.0, 0.0, MAX_DELAY_MS, Behavior::Linear),
            armed_at: f64::NAN,
        };
        s.update();
        s
    }

    /// Handles effect selection and the meta knob; returns the loaded effect.
    fn update(&mut self) -> Option<Kind> {
        let mut step = 0i32;
        let sel = self.effect_selector.get();
        if sel != 0.0 {
            step += sel.signum() as i32;
            self.effect_selector.set(0.0);
        }
        if self.edges[0].pressed(&self.next) {
            step += 1;
        }
        if self.edges[1].pressed(&self.prev) {
            step -= 1;
        }
        if self.edges[2].pressed(&self.clear) {
            self.loaded_effect.set(0.0);
        }
        if step != 0 {
            // Cycles through the effects, then the plugins; an empty slot
            // steps to either end.
            let plugins = (self.num_plugins.get().round() as usize).min(MAX_PLUGINS);
            let n = (KINDS.len() + plugins) as i32;
            let cur = self.loaded_effect.get().round() as i32;
            let next = if cur == 0 { if step > 0 { 1 } else { n } } else { (cur - 1 + step).rem_euclid(n) + 1 };
            self.loaded_effect.set(next as f64);
        }

        let kind = Kind::from_loaded(self.loaded_effect.get());
        let plugin = plugin_index(self.loaded_effect.get()).map(|p| p as u16);
        if plugin != self.plugin {
            // The plugin host sets the knobs to the plugin's own values
            // once it has loaded it; until then they sit in the middle.
            self.plugin = plugin;
            if plugin.is_some() {
                for p in &self.params {
                    p.set(0.5);
                }
                self.loaded.set_bool(true);
                self.num_parameters.set(0.0);
                self.beats.set(0.0);
                self.beats_seen = 0.0;
            }
        }
        if kind != self.kind || (kind.is_none() && plugin.is_none() && self.loaded.get_bool()) {
            self.kind = kind;
            // A newly loaded effect starts from its defaults, then follows meta.
            let defaults = kind.map_or(&[][..], |k| MANIFESTS[k as usize].defaults);
            for (k, p) in self.params.iter().enumerate() {
                p.set(defaults.get(k).copied().unwrap_or(0.5));
            }
            self.loaded.set_bool(kind.is_some() || plugin.is_some());
            if plugin.is_none() {
                self.num_parameters.set(defaults.len() as f64);
                // The beat switch starts at 1/4 beat, or the nearest length
                // the effect allows.
                self.beats.set(if kind.and_then(time_parameter).is_some() { DEFAULT_BEATS } else { 0.0 });
                self.beats_seen = f64::NAN;
            }
            self.meta_seen = f64::NAN;
            let n = self.num_parameters.get() as usize;
            for (k, l) in self.param_loaded.iter().enumerate() {
                l.set_bool(k < n);
            }
        }
        let meta = self.meta.get();
        if meta != self.meta_seen {
            self.meta_seen = meta;
            if let Some(k) = kind {
                for (p, v) in self.params.iter().zip(link(k, meta)) {
                    if let Some(v) = v {
                        p.set(v);
                    }
                }
            }
        }
        let wanted = self.beats.get();
        if wanted != self.beats_seen {
            match kind.and_then(time_parameter) {
                Some((i, lo, hi, inverted)) => {
                    // The nearest power of two the effect and the switch both allow.
                    let power = if wanted > 0.0 { wanted.log2().round() as i32 } else { 0 }
                        .clamp(lo.max(BEATS_MIN), hi.min(BEATS_MAX));
                    let p = (power - lo) as f64 / (hi - lo) as f64;
                    self.params[i].set(if inverted { 1.0 - p } else { p });
                    self.beats.set(2f64.powi(power));
                }
                None => self.beats.set(0.0),
            }
            self.beats_seen = self.beats.get();
        }
        kind
    }
}

struct UnitControls {
    enabled: ControlHandle,
    mix: ControlHandle,
    super1: ControlHandle,
    /// `group_[ChannelN]_enable` for each deck, `group_[Master]_enable`, then
    /// `group_[Microphone]_enable` and the other inputs' (see
    /// [`crate::inputs::input_group`]).
    routes: [ControlHandle; TARGETS],
    /// `group_[SamplerN]_enable`: each slot sent through the unit (with the others sent, see [`SAMPLERS`]).
    sampler_routes: Vec<ControlHandle>,
    super_seen: u32,
    /// The unit's own tempo, from `bpm_tap`; 0 follows each target's tempo.
    bpm: ControlHandle,
    /// Pushes: `bpm_tap` taps a tempo, `bpm_auto` goes back to following the
    /// decks, and `release` turns the unit's effects off and lets their
    /// tails (echoes, reverb) ring out instead of cutting them.
    tap: ControlHandle,
    auto: ControlHandle,
    release: ControlHandle,
    /// `band_low`, `band_mid`, `band_high`: which bands the unit's effects play on, like a DJM's FX Frequency
    /// buttons (all on: the whole sound). A band left off goes round the effects untouched: an echo on the highs
    /// only keeps the kick and bass clean and dry.
    bands: [ControlHandle; 3],
    edges: [Edge; 3],
    /// When the last tap came, on the engine clock, and the intervals before it.
    last_tap: f64,
    intervals: [f64; TAPS],
    taps: usize,
}

impl UnitControls {
    fn create(reg: &ControlRegistry, unit: usize) -> Self {
        let g = effect_unit_group(unit);
        let g = g.as_str();
        let n = EFFECTS_PER_UNIT as f64;
        reg.toggle(g, "mix_mode");
        reg.create(g, "focused_effect", 0.0, 0.0, n, Behavior::Linear);
        reg.toggle(g, "show_focus");
        reg.toggle(g, "show_parameters");
        reg.toggle(g, "controller_input_active");
        reg.indicator(g, "num_effects", n).set(n);
        reg.indicator(g, "num_effectslots", n).set(n);
        // Chain presets are not implemented: -1 means no preset.
        reg.create(g, "loaded_chain_preset", -1.0, -1.0, 64.0, Behavior::Free);
        reg.indicator(g, "num_chain_presets", 64.0).set(1.0);
        reg.push(g, "next_chain_preset");
        reg.push(g, "prev_chain_preset");
        reg.create(g, "chain_preset_selector", 0.0, -64.0, 64.0, Behavior::Free);
        for (from, to) in [
            ("next_chain", "next_chain_preset"),
            ("prev_chain", "prev_chain_preset"),
            ("chain_selector", "chain_preset_selector"),
        ] {
            crate::controls::alias(reg, g, from, g, to);
        }
        // The headphones are stored only, as are targets the unit can't be
        // routed to.
        reg.toggle(g, "group_[Headphone]_enable");
        let routes = std::array::from_fn(|t| {
            if t == MAIN || t == SAMPLERS {
                reg.toggle(g, &route_name(t))
            } else if t > MAIN {
                let input = t - MAIN - 1;
                let r = reg.toggle(g, &route_name(t));
                // The microphone's unit starts on the microphone.
                if unit == MIC_FX_UNIT && input == MICROPHONE {
                    r.set_bool(true);
                }
                r
            } else {
                let r = reg.toggle(g, &route_name(t));
                // Each deck's unit starts on its deck, as the decks show; the
                // Beat FX on decks 1 and 2. Pad FX units are routed when
                // their pads are held.
                if t == unit || (unit == BEAT_FX_UNIT && t < 2) {
                    r.set_bool(true);
                }
                r
            }
        });
        let super1 = reg.create(g, "super1", 0.0, 0.0, 1.0, Behavior::Linear);
        // Some mappings name the main mix `[Global]`, or the units a second rack's; both are these.
        crate::controls::alias(reg, g, "group_[Global]_enable", g, &route_name(MAIN));
        let rack2 = format!("[EffectRack2_EffectUnit{}]", unit + 1);
        crate::controls::alias(reg, &rack2, "enabled", g, "enabled");
        for t in 0..NUM_DECKS {
            crate::controls::alias(reg, &rack2, &route_name(t), g, &route_name(t));
        }
        Self {
            enabled: {
                let e = reg.toggle(g, "enabled");
                e.set_bool(true);
                e
            },
            mix: reg.create(g, "mix", 1.0, 0.0, 1.0, Behavior::Linear),
            super_seen: super1.version(),
            super1,
            routes,
            sampler_routes: (1..=NUM_SAMPLERS).map(|n| reg.toggle(g, &format!("group_[Sampler{n}]_enable"))).collect(),
            bpm: reg.create(g, "bpm", 0.0, 0.0, 300.0, Behavior::Free),
            tap: reg.push(g, "bpm_tap"),
            auto: reg.push(g, "bpm_auto"),
            release: reg.push(g, "release"),
            bands: ["band_low", "band_mid", "band_high"].map(|b| {
                let h = reg.toggle(g, b);
                h.set_bool(true);
                h
            }),
            edges: [Edge::default(); 3],
            last_tap: f64::NEG_INFINITY,
            intervals: [0.0; TAPS],
            taps: 0,
        }
    }

    /// Takes in `bpm_tap` and `bpm_auto` presses; `now` is the engine clock
    /// in seconds.
    fn update_tempo(&mut self, now: f64) {
        if self.edges[1].pressed(&self.auto) {
            self.bpm.set(0.0);
            self.taps = 0;
        }
        if self.edges[0].pressed(&self.tap) {
            let gap = now - self.last_tap;
            self.last_tap = now;
            if gap > TAP_GAP || gap <= 0.0 {
                self.taps = 0;
                return;
            }
            self.intervals.rotate_right(1);
            self.intervals[0] = gap;
            self.taps = (self.taps + 1).min(TAPS);
            let mean = self.intervals[..self.taps].iter().sum::<f64>() / self.taps as f64;
            self.bpm.set((60.0 / mean).clamp(40.0, 300.0));
        }
    }
}

/// Per-buffer values an effect needs besides its parameters.
#[derive(Clone, Copy)]
struct Ctx {
    sample_rate: f32,
    /// Length of a beat at the target's current tempo.
    beat_seconds: f32,
    /// Where the target is in its beat grid at the start of the buffer, in
    /// beats, if it has one and the unit follows it (not a tapped tempo).
    /// Gates, LFOs and rolls lock to it.
    beat: Option<f64>,
}

/// Phase errors (in cycles) bigger than this are a jump (a seek, a loop, a
/// newly started effect) and snap; smaller ones are drift and are pulled in
/// over about [`LOCK_FRAMES`] frames so the sweep never jumps.
const LOCK_SNAP: f32 = 0.05;
const LOCK_FRAMES: f32 = 1024.0;

/// Locks a cycle of `cycle_beats` beats to the beat grid: `phase` (0..1) is where the effect's
/// cycle is at the start of the buffer and `step` its per-frame advance, which this nudges so the
/// cycle lands on the grid. `fresh` snaps the first time. Without a grid it leaves both alone.
fn lock_to_beat(phase: &mut f32, step: &mut f32, fresh: &mut bool, beat: Option<f64>, cycle_beats: f32) {
    let Some(beat) = beat else {
        return;
    };
    let want = (beat / cycle_beats as f64).rem_euclid(1.0) as f32;
    let err = (want - *phase + 0.5).rem_euclid(1.0) - 0.5;
    if *fresh || err.abs() > LOCK_SNAP {
        *fresh = false;
        *phase = want;
    } else {
        *step += err / LOCK_FRAMES;
    }
}

/// One effect instance: every effect type's state, of which one is in use.
struct Instance {
    kind: Option<Kind>,
    /// A plugin instead, by its place in the plugin list; it plays through
    /// whichever helper the plugin host attached (see [`Attached`]).
    plugin: Option<u16>,
    /// Output level reached at the end of the last buffer, and the level it
    /// fades towards (see [`FX_FADE_SECONDS`]).
    gain: f32,
    target: f32,
    /// The slot's output level at the start and end of this buffer.
    level: (f32, f32),
    /// Samples left of a released tail (see `release`), and its full length.
    release: f32,
    release_len: f32,
    /// Delay memory lent by the rack's [`Pool`] while the instance sounds
    /// (empty when it needs none or is quiet).
    mem: Box<[f32]>,
    echo: Echo,
    reverb: Reverb,
    filter: Filter,
    flanger: Flanger,
    crusher: Bitcrusher,
    phaser: Phaser,
    gate: Gate,
    roll: Roll,
    echo_out: EchoOut,
    brake: Brake,
    noise: Noise,
    spiral: Spiral,
    drive: extra::Drive,
    chorus: extra::Chorus,
    ladder: extra::Ladder,
    tremolo: extra::Tremolo,
    autopan: extra::Autopan,
    compressor: extra::Compressor,
    tape_echo: extra::TapeEcho,
    glitch: extra::Glitch,
    backspin: extra::Backspin,
    pitch_shift: extra::PitchShift,
    /// Boxed: it is big, and rarely loaded.
    autotune: Box<extra::Autotune>,
    metronome: utility::Metronome,
    loudness: utility::Loudness,
    balance: utility::Balance,
    graphic_eq: utility::GraphicEq,
    param_eq: utility::ParamEq,
    auto_gain: utility::AutoGain,
    hall: extra::Hall,
    filter_echo: extra::FilterEcho,
    pump: pro::Pump,
    band_sweep: pro::BandSweep,
    shimmer: Box<pro::Shimmer>,
    tape_stop: pro::TapeStop,
    white_noise: pro::WhiteNoise,
    gain_fx: pro::Gain,
    key_comparison: pro::KeyComparison,
    auto_filter: pro::AutoFilter,
    /// Boxed: the pro effects added later, rarely all loaded.
    added: Box<added::Added>,
}

impl Instance {
    /// An instance without delay memory: the rack lends it some from its
    /// [`Pool`] when it starts sounding.
    fn new(sample_rate: f32) -> Self {
        let echo = Echo::new(sample_rate);
        let echo_len = echo.len;
        Self {
            kind: None,
            plugin: None,
            gain: 0.0,
            target: 0.0,
            level: (1.0, 1.0),
            release: 0.0,
            release_len: 0.0,
            mem: Box::default(),
            echo,
            reverb: Reverb::new(sample_rate),
            filter: Filter::new(sample_rate),
            flanger: Flanger::new(sample_rate),
            crusher: Bitcrusher::default(),
            phaser: Phaser::default(),
            gate: Gate::default(),
            roll: Roll::new(echo_len),
            echo_out: EchoOut::new(sample_rate),
            brake: Brake::new(echo_len),
            noise: Noise::default(),
            spiral: Spiral::new(sample_rate),
            drive: extra::Drive::new(sample_rate),
            chorus: extra::Chorus::new(sample_rate),
            ladder: extra::Ladder::new(sample_rate),
            tremolo: extra::Tremolo::default(),
            autopan: extra::Autopan::default(),
            compressor: extra::Compressor::default(),
            metronome: utility::Metronome::default(),
            loudness: utility::Loudness::default(),
            balance: utility::Balance::default(),
            graphic_eq: utility::GraphicEq::default(),
            param_eq: utility::ParamEq::default(),
            auto_gain: utility::AutoGain::default(),
            tape_echo: extra::TapeEcho::new(sample_rate),
            glitch: extra::Glitch::new(sample_rate),
            backspin: extra::Backspin::new(sample_rate),
            pitch_shift: extra::PitchShift::new(sample_rate),
            autotune: Box::new(extra::Autotune::new(sample_rate)),
            hall: extra::Hall::new(sample_rate),
            filter_echo: extra::FilterEcho::new(sample_rate),
            pump: pro::Pump::new(sample_rate),
            band_sweep: pro::BandSweep::new(sample_rate),
            shimmer: Box::new(pro::Shimmer::new(sample_rate)),
            tape_stop: pro::TapeStop::new(echo_len),
            white_noise: pro::WhiteNoise::new(sample_rate),
            gain_fx: pro::Gain::default(),
            key_comparison: pro::KeyComparison::new(sample_rate),
            auto_filter: pro::AutoFilter::new(sample_rate),
            added: Box::new(added::Added::new(sample_rate)),
        }
    }

    /// An instance with its own buffer, big enough for any effect, for a
    /// deck's Color FX (which is always ready) and tests.
    fn with_memory(sample_rate: f32) -> Self {
        let mut inst = Self::new(sample_rate);
        inst.mem = vec![0.0; long_size(sample_rate).max(short_size(sample_rate))].into_boxed_slice();
        inst
    }

    fn active(&self) -> bool {
        self.gain > 0.0 || self.target > 0.0 || self.release > 0.0
    }

    /// The tail of a released effect: what it plays with no more input,
    /// fading out over the last quarter of the release.
    #[inline]
    fn tail(&mut self) -> [f32; 2] {
        let fade = (self.release / (0.25 * self.release_len)).min(1.0);
        self.release -= 1.0;
        if self.release <= 0.0 {
            self.release = 0.0;
        }
        let y = self.process([0.0; 2]);
        let fade = fade * self.level.1;
        [y[0] * fade, y[1] * fade]
    }

    /// Clears the loaded effect's state so it starts silent, without old tails.
    fn reset(&mut self) {
        match self.kind {
            Some(Kind::Echo) => self.echo.reset(&mut self.mem),
            Some(Kind::Reverb) => self.reverb.reset(&mut self.mem),
            Some(Kind::Filter) => self.filter.reset(),
            Some(Kind::Flanger) => self.flanger.reset(&mut self.mem),
            Some(Kind::Bitcrusher) => self.crusher = Bitcrusher::default(),
            Some(Kind::Phaser) => self.phaser = Phaser::default(),
            Some(Kind::Gate) => self.gate = Gate::default(),
            Some(Kind::Roll | Kind::RevRoll) => self.roll.reset(),
            Some(Kind::EchoOut) => self.echo_out.reset(&mut self.mem),
            Some(Kind::Brake) => self.brake.reset(&mut self.mem),
            Some(Kind::Noise) => self.noise.reset(),
            Some(Kind::Spiral) => self.spiral.reset(&mut self.mem),
            Some(Kind::Drive) => self.drive.reset(),
            Some(Kind::Chorus) => self.chorus.reset(&mut self.mem),
            Some(Kind::Ladder) => self.ladder.reset(),
            Some(Kind::Tremolo) => self.tremolo = extra::Tremolo::default(),
            Some(Kind::Autopan) => self.autopan = extra::Autopan::default(),
            Some(Kind::Compressor) => self.compressor = extra::Compressor::default(),
            Some(Kind::Metronome) => self.metronome = utility::Metronome::default(),
            Some(Kind::Loudness) => self.loudness = utility::Loudness::default(),
            Some(Kind::Balance) => self.balance = utility::Balance::default(),
            Some(Kind::GraphicEq) => self.graphic_eq = utility::GraphicEq::default(),
            Some(Kind::ParamEq) => self.param_eq = utility::ParamEq::default(),
            Some(Kind::AutoGain) => self.auto_gain = utility::AutoGain::default(),
            Some(Kind::TapeEcho) => self.tape_echo.reset(&mut self.mem),
            Some(Kind::Glitch) => self.glitch.reset(&mut self.mem),
            Some(Kind::Backspin) => self.backspin.reset(&mut self.mem),
            Some(Kind::PitchShift) => self.pitch_shift.reset(&mut self.mem),
            Some(Kind::Autotune) => self.autotune.reset(&mut self.mem),
            Some(Kind::Hall) => self.hall.reset(&mut self.mem),
            Some(Kind::FilterEcho) => self.filter_echo.reset(&mut self.mem),
            Some(Kind::Pump) => self.pump.reset(),
            Some(Kind::BandSweep) => self.band_sweep.reset(),
            Some(Kind::Shimmer) => self.shimmer.reset(&mut self.mem),
            Some(Kind::TapeStop) => self.tape_stop.reset(&mut self.mem),
            Some(Kind::WhiteNoise) => self.white_noise.reset(),
            Some(Kind::Gain) => self.gain_fx.reset(),
            Some(Kind::KeyComparison) => self.key_comparison.reset(),
            Some(Kind::AutoFilter) => self.auto_filter.reset(),
            Some(added) => self.added.reset(added, &mut self.mem),
            None => {}
        }
    }

    fn prepare(&mut self, all: &[f32; MAX_PARAMETERS], ctx: Ctx) {
        let [a, b, c, d, ..] = *all;
        let p = &[a, b, c, d];
        match self.kind {
            Some(Kind::Echo) => self.echo.prepare(p, ctx),
            Some(Kind::Reverb) => self.reverb.prepare(p),
            Some(Kind::Filter) => self.filter.prepare(p),
            Some(Kind::Flanger) => self.flanger.prepare(p, ctx),
            Some(Kind::Bitcrusher) => self.crusher.prepare(p),
            Some(Kind::Phaser) => self.phaser.prepare(p, ctx),
            Some(Kind::Gate) => self.gate.prepare(p, ctx),
            Some(Kind::Roll) => {
                self.roll.reverse = false;
                self.roll.prepare(p, ctx)
            }
            Some(Kind::RevRoll) => {
                self.roll.reverse = true;
                self.roll.prepare(p, ctx)
            }
            Some(Kind::EchoOut) => self.echo_out.prepare(p, ctx),
            Some(Kind::Brake) => self.brake.prepare(p, ctx),
            Some(Kind::Noise) => self.noise.prepare(p, ctx),
            Some(Kind::Spiral) => self.spiral.prepare(p, ctx),
            Some(Kind::Drive) => self.drive.prepare(p, ctx),
            Some(Kind::Chorus) => self.chorus.prepare(p, ctx),
            Some(Kind::Ladder) => self.ladder.prepare(p),
            Some(Kind::Tremolo) => self.tremolo.prepare(p, ctx),
            Some(Kind::Autopan) => self.autopan.prepare(p, ctx),
            Some(Kind::Compressor) => self.compressor.prepare(p, ctx),
            Some(Kind::Metronome) => self.metronome.prepare(all, ctx),
            Some(Kind::Loudness) => self.loudness.prepare(all, ctx),
            Some(Kind::Balance) => self.balance.prepare(all, ctx),
            Some(Kind::GraphicEq) => self.graphic_eq.prepare(all, ctx),
            Some(Kind::ParamEq) => self.param_eq.prepare(all, ctx),
            Some(Kind::AutoGain) => self.auto_gain.prepare(all, ctx),
            Some(Kind::TapeEcho) => self.tape_echo.prepare(p, ctx),
            Some(Kind::Glitch) => self.glitch.prepare(p, ctx),
            Some(Kind::Backspin) => self.backspin.prepare(p, ctx),
            Some(Kind::PitchShift) => self.pitch_shift.prepare(p),
            Some(Kind::Autotune) => self.autotune.prepare(p),
            Some(Kind::Hall) => self.hall.prepare(p),
            Some(Kind::FilterEcho) => self.filter_echo.prepare(p, ctx),
            Some(Kind::Pump) => self.pump.prepare(all, ctx),
            Some(Kind::BandSweep) => self.band_sweep.prepare(all),
            Some(Kind::Shimmer) => self.shimmer.prepare(all),
            Some(Kind::TapeStop) => self.tape_stop.prepare(all, ctx),
            Some(Kind::WhiteNoise) => self.white_noise.prepare(all),
            Some(Kind::Gain) => self.gain_fx.prepare(all),
            Some(Kind::KeyComparison) => self.key_comparison.prepare(all, ctx),
            Some(Kind::AutoFilter) => self.auto_filter.prepare(all, ctx),
            Some(added) => self.added.prepare(added, all, ctx, &self.mem),
            None => {}
        }
    }

    #[inline]
    fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        match self.kind {
            Some(Kind::Echo) => self.echo.process(&mut self.mem, x),
            Some(Kind::Reverb) => self.reverb.process(&mut self.mem, x),
            Some(Kind::Filter) => self.filter.process(x),
            Some(Kind::Flanger) => self.flanger.process(&mut self.mem, x),
            Some(Kind::Bitcrusher) => self.crusher.process(x),
            Some(Kind::Phaser) => self.phaser.process(x),
            Some(Kind::Gate) => self.gate.process(x),
            Some(Kind::Roll | Kind::RevRoll) => self.roll.process(&mut self.mem, x),
            Some(Kind::EchoOut) => self.echo_out.process(&mut self.mem, x),
            Some(Kind::Brake) => self.brake.process(&mut self.mem, x),
            Some(Kind::Noise) => self.noise.process(x),
            Some(Kind::Spiral) => self.spiral.process(&mut self.mem, x),
            Some(Kind::Drive) => self.drive.process(x),
            Some(Kind::Chorus) => self.chorus.process(&mut self.mem, x),
            Some(Kind::Ladder) => self.ladder.process(x),
            Some(Kind::Tremolo) => self.tremolo.process(x),
            Some(Kind::Autopan) => self.autopan.process(x),
            Some(Kind::Compressor) => self.compressor.process(x),
            Some(Kind::Metronome) => self.metronome.process(x),
            Some(Kind::Loudness) => self.loudness.process(x),
            Some(Kind::Balance) => self.balance.process(x),
            Some(Kind::GraphicEq) => self.graphic_eq.process(x),
            Some(Kind::ParamEq) => self.param_eq.process(x),
            Some(Kind::AutoGain) => self.auto_gain.process(x),
            Some(Kind::TapeEcho) => self.tape_echo.process(&mut self.mem, x),
            Some(Kind::Glitch) => self.glitch.process(&mut self.mem, x),
            Some(Kind::Backspin) => self.backspin.process(&mut self.mem, x),
            Some(Kind::PitchShift) => self.pitch_shift.process(&mut self.mem, x),
            Some(Kind::Autotune) => self.autotune.process(&mut self.mem, x),
            Some(Kind::Hall) => self.hall.process(&mut self.mem, x),
            Some(Kind::FilterEcho) => self.filter_echo.process(&mut self.mem, x),
            Some(Kind::Pump) => self.pump.process(x),
            Some(Kind::BandSweep) => self.band_sweep.process(x),
            Some(Kind::Shimmer) => self.shimmer.process(&mut self.mem, x),
            Some(Kind::TapeStop) => self.tape_stop.process(&mut self.mem, x),
            Some(Kind::WhiteNoise) => self.white_noise.process(x),
            Some(Kind::Gain) => self.gain_fx.process(x),
            Some(Kind::KeyComparison) => self.key_comparison.process(x),
            Some(Kind::AutoFilter) => self.auto_filter.process(x),
            Some(added) => self.added.process(added, &mut self.mem, x),
            None => x,
        }
    }
}

/// All effect units: their controls and their instances.
pub(crate) struct EffectRack {
    sample_rate: f32,
    units: [UnitControls; NUM_EFFECT_UNITS],
    slots: [[SlotControls; EFFECTS_PER_UNIT]; NUM_EFFECT_UNITS],
    /// Indexed by [`EffectRack::index`].
    instances: Vec<Instance>,
    /// Delay memory, lent to the instances that are sounding.
    pool: Pool,
    /// Each (unit, slot, target)'s instance, if the unit can be routed there.
    index: [[[Option<u16>; TARGETS]; EFFECTS_PER_UNIT]; NUM_EFFECT_UNITS],
    /// Unit mix at the start and end of this buffer.
    mix: [(f32, f32); NUM_EFFECT_UNITS],
    /// Each unit's low, mid and high band sends (see `bands`) at the start and end of this buffer, and each
    /// (unit, target)'s band split.
    bands: [([f32; 3], [f32; 3]); NUM_EFFECT_UNITS],
    split: Vec<[BandSplit; TARGETS]>,
    /// Whether a unit has ever played on only some bands, so runs its crossovers.
    banded: [bool; NUM_EFFECT_UNITS],
    /// Scratch beside `wet`: the bands a unit leaves dry.
    rest: Vec<[f32; 2]>,
    /// Whether a unit has any slot sounding on a target this buffer.
    active: [[bool; TARGETS]; NUM_EFFECT_UNITS],
    /// Each target's beat-grid position at the start of this buffer (see
    /// [`EffectRack::set_beats`]).
    beats: [Option<f64>; TARGETS],
    /// Scratch for [`EffectRack::process_blocks`]: a unit's wet signal and
    /// released tails, [`BLOCK`] frames for each of up to [`PARALLEL`]
    /// blocks, made up front.
    wet: Vec<[f32; 2]>,
    tails: Vec<[f32; 2]>,
    /// Plugin helpers, by instance, as the plugin host attached them.
    attached: Vec<Option<Box<Attached>>>,
    /// Each target's tempo and position, for plugins.
    transport: [Transport; TARGETS],
    /// Planar scratch for plugins: left and right in, left and right out.
    planar: [Vec<f32>; 4],
    /// When this buffer started (see [`EffectRack::prepare`]): every plugin
    /// in it shares one time budget from here.
    block_start: std::time::Instant,
    from_host: rtrb::Consumer<PluginMsg>,
    to_host: rtrb::Producer<Box<Attached>>,
    link: Option<PluginLink>,
    legacy: LegacyFlanger,
    /// The Instrument input's plugin, as the plugin host attached it.
    instrument: Option<Box<Attached>>,
    /// Notes for the instrument, from [`NoteInput`], and those waiting to
    /// reach it (kept while it is late, so no note-off is lost).
    notes: rtrb::Consumer<Midi>,
    notes_waiting: Vec<Midi>,
    note_input: Option<NoteInput>,
    /// The scale notes move to, and the chords they play, on their way to
    /// the instrument (see [`crate::scale`]), and the scale now.
    scale: Box<crate::scale::NoteMapper>,
    /// The arpeggiator after them, and this buffer's notes on their way
    /// to it.
    arp: Box<crate::arp::Arp>,
    arp_in: Vec<Midi>,
    scale_mask: u16,
    /// What the instrument plays, for its deck to show.
    view: Arc<InstrumentView>,
    /// Its last [`SCOPE_SAMPLES`] samples (mono), and where the next goes.
    scope_ring: Vec<f32>,
    scope_pos: usize,
    /// The view shows nothing playing.
    view_clear: bool,
    /// The instrument's block for this buffer went to its helper (see
    /// [`EffectRack::start_instrument`]).
    instrument_sent: bool,
    /// Frames in a row the instrument has played silence, untouched: past
    /// [`SLEEP_AFTER`] seconds it sleeps (no blocks go to it) until a note,
    /// a knob or a deck wakes it.
    instrument_quiet: usize,
}

/// Seconds of silence, with no notes held and off any deck, before the
/// instrument sleeps.
const SLEEP_AFTER: f32 = 1.0;
/// Quieter than this (about -100 dBFS) counts as silence.
const SILENCE: f32 = 1e-5;

/// Bins the instrument's scope shows, each its lowest and highest sample.
pub const SCOPE_BINS: usize = 128;
/// Samples the scope spans: about 43 ms at 48 kHz.
const SCOPE_SAMPLES: usize = SCOPE_BINS * 16;

/// What the instrument plays, written on the audio thread each buffer for
/// the app to show: the notes held and a scope of its sound.
pub struct InstrumentView {
    held: [AtomicU64; 2],
    /// Each bin's lowest then highest sample, as `f32` bits.
    scope: [AtomicU32; 2 * SCOPE_BINS],
}

impl Default for InstrumentView {
    fn default() -> Self {
        Self { held: std::array::from_fn(|_| AtomicU64::new(0)), scope: std::array::from_fn(|_| AtomicU32::new(0)) }
    }
}

impl InstrumentView {
    /// The notes held, bit `n` for MIDI note `n`.
    pub fn held(&self) -> u128 {
        let lo = self.held[0].load(Ordering::Relaxed) as u128;
        let hi = self.held[1].load(Ordering::Relaxed) as u128;
        lo | hi << 64
    }

    /// The scope, oldest first: each bin's (lowest, highest) sample.
    pub fn scope(&self) -> Vec<(f32, f32)> {
        (0..SCOPE_BINS)
            .map(|b| {
                let v = |i: usize| f32::from_bits(self.scope[i].load(Ordering::Relaxed));
                (v(2 * b), v(2 * b + 1))
            })
            .collect()
    }

    fn set_held(&self, held: u128) {
        self.held[0].store(held as u64, Ordering::Relaxed);
        self.held[1].store((held >> 64) as u64, Ordering::Relaxed);
    }
}

/// `held` after the note messages in `notes` (any channel); All Notes Off
/// and All Sound Off let go of every one.
fn held_after(mut held: u128, notes: &[Midi]) -> u128 {
    for n in notes {
        if let Some((_, key, _)) = n.as_note_on() {
            held |= 1 << (key & 127);
        } else if let Some((_, key)) = n.as_note_off() {
            held &= !(1 << (key & 127));
        } else if n.data[0] & 0xf0 == 0xb0 && matches!(n.data[1], 120 | 123) {
            held = 0;
        }
    }
    held
}

/// `loaded_effect` for the Flanger.
const FLANGER: f64 = 4.0;

/// The legacy flanger, which older controller mappings still drive (the Numark V7's FX section, among others): `[ChannelN],flanger`
/// turns it on for a deck, and `[Flanger]`'s `lfoDepth`, `lfoDelay` (microseconds) and `lfoPeriod` (microseconds) set
/// it for all of them. It plays through the deck's Pad FX unit, which is free while no pad is held.
struct LegacyFlanger {
    decks: [ControlHandle; FX_DECKS],
    on: [bool; FX_DECKS],
    /// Turned on last buffer: the knobs still to apply.
    pending: [bool; FX_DECKS],
    /// lfoDepth, lfoDelay, lfoPeriod, and the versions last applied.
    knobs: [ControlHandle; 3],
    seen: [u32; 3],
}

impl LegacyFlanger {
    fn create(reg: &ControlRegistry) -> Self {
        let g = "[Flanger]";
        let knobs = [
            reg.create(g, "lfoDepth", 1.0, 0.0, 1.0, Behavior::Linear),
            reg.create(g, "lfoDelay", 3333.0, 50.0, 10_000.0, Behavior::Linear),
            reg.create(g, "lfoPeriod", 1_000_000.0, 50_000.0, 2_000_000.0, Behavior::Linear),
        ];
        Self {
            decks: std::array::from_fn(|d| reg.toggle(&deck_group(d), "flanger")),
            on: [false; FX_DECKS],
            pending: [false; FX_DECKS],
            seen: knobs.each_ref().map(|k| k.version()),
            knobs,
        }
    }

    /// The Flanger's Speed, Depth (through meta) and Manual for the knobs.
    fn parameters(&self) -> [f64; 3] {
        let [depth, delay, period] = self.knobs.each_ref().map(|k| k.get());
        [
            // A longer period is a slower sweep.
            1.0 - ((period - 50_000.0) / 1_950_000.0).clamp(0.0, 1.0),
            depth.clamp(0.0, 1.0),
            ((delay - 50.0) / 9_950.0).clamp(0.0, 1.0),
        ]
    }

    fn update(
        &mut self,
        units: &[UnitControls; NUM_EFFECT_UNITS],
        slots: &[[SlotControls; EFFECTS_PER_UNIT]; NUM_EFFECT_UNITS],
    ) {
        let versions = self.knobs.each_ref().map(|k| k.version());
        let turned = versions != self.seen;
        self.seen = versions;
        let [speed, depth, manual] = self.parameters();
        for d in 0..FX_DECKS {
            let u = crate::controls::pad_fx_unit(d);
            let slot = &slots[u][0];
            let on = self.decks[d].get_bool();
            if on != self.on[d] {
                self.on[d] = on;
                if on {
                    slot.loaded_effect.set(FLANGER);
                    units[u].routes[d].set_bool(true);
                    units[u].enabled.set_bool(true);
                    slot.enabled.set_bool(true);
                    // A newly loaded effect takes its defaults this buffer;
                    // the knobs go on next.
                    self.pending[d] = true;
                } else {
                    slot.enabled.set_bool(false);
                }
                continue;
            }
            if on && (turned || self.pending[d]) {
                self.pending[d] = false;
                // Meta drives the Flanger's depth.
                slot.meta.set(depth);
                slot.params[0].set(speed);
                slot.params[2].set(manual);
            }
        }
    }
}

/// Where notes for the Instrument input come in: a MIDI keyboard, the
/// Keyboard pads or a controller. Each goes to the instrument at the start
/// of the next buffer.
pub struct NoteInput {
    tx: rtrb::Producer<Midi>,
}

impl NoteInput {
    /// Queues a MIDI message (three bytes: status, key, velocity); false
    /// when the queue is full.
    pub fn send(&mut self, data: [u8; 3]) -> bool {
        self.tx.push(Midi { frame: 0, data }).is_ok()
    }
}

/// A plugin helper attached to one instance.
pub(crate) struct Attached {
    pub(crate) conn: Connection,
    /// The plugin it runs, by its place in the plugin list.
    pub(crate) plugin: u16,
    /// The plugin's range for each knob the slot shows.
    pub(crate) ranges: Vec<(f32, f32)>,
    /// The knob values last sent, one per range.
    pub(crate) sent: Vec<f32>,
}

/// From the plugin host to the audio thread.
pub(crate) enum PluginMsg {
    Attach(u16, Box<Attached>),
    Detach(u16),
    /// The Instrument input's plugin, or none.
    Instrument(Option<Box<Attached>>),
}

/// The plugin host's half of the rack's queues: it attaches helpers and
/// gets the detached ones back, to drop them off the audio thread.
pub struct PluginLink {
    pub(crate) to_engine: rtrb::Producer<PluginMsg>,
    pub(crate) from_engine: rtrb::Consumer<Box<Attached>>,
}

/// The longest block [`EffectRack::process_block`] takes; the engine works
/// in blocks no longer than this.
pub(crate) const BLOCK: usize = 4096;

/// The most blocks [`EffectRack::process_blocks`] takes at once: one per
/// deck.
pub(crate) const PARALLEL: usize = NUM_DECKS;

impl EffectRack {
    pub(crate) fn new(reg: &ControlRegistry, sample_rate: f64) -> Self {
        Self::with_pool(reg, sample_rate, LONG_BUFFERS, SHORT_BUFFERS)
    }

    /// A rack whose pool holds `long` and `short` buffers.
    fn with_pool(reg: &ControlRegistry, sample_rate: f64, long: usize, short: usize) -> Self {
        let sample_rate = sample_rate as f32;
        let (index, n) = instance_indices();
        let (to_engine, from_host) = rtrb::RingBuffer::new(2 * n);
        let (to_host, from_engine) = rtrb::RingBuffer::new(2 * n);
        let (notes_tx, notes) = rtrb::RingBuffer::new(djsugar_plugin_host::shm::MAX_EVENTS);
        let units: [UnitControls; NUM_EFFECT_UNITS] = std::array::from_fn(|u| UnitControls::create(reg, u));
        reg.indicator("[Master]", "num_effectsavailable", KINDS.len() as f64).set(KINDS.len() as f64);
        Self {
            sample_rate,
            mix: std::array::from_fn(|u| {
                let m = units[u].mix.get() as f32;
                (m, m)
            }),
            bands: [([1.0; 3], [1.0; 3]); NUM_EFFECT_UNITS],
            split: vec![[BandSplit::new(sample_rate); TARGETS]; NUM_EFFECT_UNITS],
            banded: [false; NUM_EFFECT_UNITS],
            rest: vec![[0.0; 2]; BLOCK * PARALLEL],
            units,
            slots: std::array::from_fn(|u| std::array::from_fn(|s| SlotControls::create(reg, u, s))),
            instances: (0..n).map(|_| Instance::new(sample_rate)).collect(),
            pool: Pool::new(sample_rate, long, short),
            index,
            active: [[false; TARGETS]; NUM_EFFECT_UNITS],
            beats: [None; TARGETS],
            wet: vec![[0.0; 2]; BLOCK * PARALLEL],
            tails: vec![[0.0; 2]; BLOCK * PARALLEL],
            attached: (0..n).map(|_| None).collect(),
            transport: [Transport::default(); TARGETS],
            planar: std::array::from_fn(|_| vec![0.0; BLOCK]),
            block_start: std::time::Instant::now(),
            from_host,
            to_host,
            link: Some(PluginLink { to_engine, from_engine }),
            legacy: LegacyFlanger::create(reg),
            instrument: None,
            notes,
            notes_waiting: Vec::with_capacity(djsugar_plugin_host::shm::MAX_EVENTS),
            note_input: Some(NoteInput { tx: notes_tx }),
            scale: Box::default(),
            arp: Box::default(),
            arp_in: Vec::with_capacity(djsugar_plugin_host::shm::MAX_EVENTS),
            scale_mask: 0,
            view: Arc::default(),
            scope_ring: vec![0.0; SCOPE_SAMPLES],
            scope_pos: 0,
            view_clear: true,
            instrument_sent: false,
            instrument_quiet: 0,
        }
    }

    /// What the instrument plays, for its deck to show.
    pub(crate) fn instrument_view(&self) -> Arc<InstrumentView> {
        self.view.clone()
    }

    /// Shows `buf` (what the instrument just played) and the notes it
    /// took in the instrument's view; nothing when `buf` is none.
    fn show_instrument(&mut self, buf: Option<&[[f32; 2]]>, held: u128) {
        let Some(buf) = buf else {
            if !self.view_clear {
                self.view_clear = true;
                self.view.set_held(0);
                self.scope_ring.fill(0.0);
                for v in &self.view.scope {
                    v.store(0, Ordering::Relaxed);
                }
            }
            return;
        };
        self.view_clear = false;
        self.view.set_held(held);
        for s in buf {
            self.scope_ring[self.scope_pos] = 0.5 * (s[0] + s[1]);
            self.scope_pos = (self.scope_pos + 1) % SCOPE_SAMPLES;
        }
        let per = SCOPE_SAMPLES / SCOPE_BINS;
        for b in 0..SCOPE_BINS {
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for k in 0..per {
                let v = self.scope_ring[(self.scope_pos + b * per + k) % SCOPE_SAMPLES];
                lo = lo.min(v);
                hi = hi.max(v);
            }
            self.view.scope[2 * b].store(lo.to_bits(), Ordering::Relaxed);
            self.view.scope[2 * b + 1].store(hi.to_bits(), Ordering::Relaxed);
        }
    }

    /// Each target's position in its beat grid, in beats, for this buffer:
    /// set before [`EffectRack::prepare`]. `None` where there is no grid
    /// (no track, no tempo, the inputs); those targets' effects run free.
    pub(crate) fn set_beats(&mut self, beats: [Option<f64>; TARGETS]) {
        self.beats = beats;
    }

    /// Bytes of delay memory the rack holds, lent out or not.
    #[cfg(test)]
    fn memory_bytes(&self) -> usize {
        let pooled: usize = self.pool.long.iter().chain(&self.pool.short).map(|b| b.len()).sum();
        let lent: usize = self.instances.iter().map(|i| i.mem.len()).sum();
        (pooled + lent) * std::mem::size_of::<f32>()
    }

    /// Where notes for the instrument come in, once.
    pub(crate) fn take_note_input(&mut self) -> Option<NoteInput> {
        self.note_input.take()
    }

    /// Queues a note for the instrument from the audio thread itself (the
    /// Instrument input's pads).
    pub(crate) fn queue_note(&mut self, data: [u8; 3]) {
        self.scale.map(Midi { frame: 0, data }, self.scale_mask, &mut self.notes_waiting);
    }

    /// The scale notes for the instrument move to from now on: a bit per
    /// pitch class from C, 0 for none (see [`crate::scale`]).
    pub(crate) fn set_scale(&mut self, mask: u16) {
        self.scale_mask = mask;
    }

    /// The chord each note plays from now on (see [`crate::scale::chord`]),
    /// and whether the next chord held is learned as `shape`.
    pub(crate) fn set_chord(&mut self, mode: u8, shape: u32, learn: bool) {
        self.scale.set_chord(mode, shape, learn);
    }

    /// The arpeggiator's settings from now on.
    pub(crate) fn set_arp(&mut self, settings: crate::arp::ArpSettings) {
        self.arp.set(settings, &mut self.notes_waiting);
    }

    /// The chord just learned, once.
    pub(crate) fn take_learned_chord(&mut self) -> Option<u32> {
        self.scale.take_learned()
    }

    pub(crate) fn has_instrument(&self) -> bool {
        self.instrument.is_some()
    }

    /// The first half of playing the instrument: takes the notes that came in and hands the plugin its block of `frames`, at the tempo of `target`, without waiting for
    /// it. [`EffectRack::finish_instrument`] picks the sound up later in the buffer, so the plugin works while the decks are worked out. `params` are its knobs (see
    /// [`crate::inputs::INSTRUMENT_PARAMETERS`]). While it is silent, holds no notes, gets none and is on no deck (`on_deck`) it sleeps: no block goes to it at all.
    pub(crate) fn start_instrument(&mut self, frames: usize, target: usize, params: &[f32], on_deck: bool) {
        self.instrument_sent = false;
        let cap = self.arp_in.capacity();
        while let Ok(n) = self.notes.pop() {
            if self.arp_in.len() < cap {
                self.scale.map(n, self.scale_mask, &mut self.arp_in);
            }
        }
        if self.arp.is_on() {
            self.arp.process(&self.arp_in, frames, self.sample_rate, self.transport[target], &mut self.notes_waiting);
        } else {
            for &m in &self.arp_in {
                if self.notes_waiting.len() < self.notes_waiting.capacity() {
                    self.notes_waiting.push(m);
                }
            }
        }
        self.arp_in.clear();
        let Some(a) = self.instrument.as_deref_mut() else {
            self.notes_waiting.clear();
            return;
        };
        let turned = a.send_params(params);
        let busy = on_deck || turned || !self.notes_waiting.is_empty() || self.view.held() != 0;
        if busy {
            self.instrument_quiet = 0;
        }
        let asleep = self.instrument_quiet as f32 >= SLEEP_AFTER * self.sample_rate;
        if asleep || plugin_deadline(self.block_start, frames, self.sample_rate).is_none() {
            return;
        }
        let [silent, ..] = &mut self.planar;
        silent[..frames].fill(0.0);
        self.instrument_sent =
            a.conn.send([&silent[..frames], &silent[..frames]], self.transport[target], &self.notes_waiting).is_ok();
    }

    /// Whether the instrument sleeps: no blocks go to it.
    #[cfg(test)]
    pub(crate) fn instrument_asleep(&self) -> bool {
        self.instrument.is_some()
            && !self.instrument_sent
            && self.instrument_quiet as f32 >= SLEEP_AFTER * self.sample_rate
    }

    /// The second half: the instrument's sound for this buffer into `buf`,
    /// silence without one, while it sleeps or when it is late. True when
    /// it is attached.
    pub(crate) fn finish_instrument(&mut self, buf: &mut [[f32; 2]]) -> bool {
        let frames = buf.len();
        if self.instrument.is_none() {
            buf.fill([0.0; 2]);
            self.show_instrument(None, 0);
            return false;
        }
        // A buffer it gave nothing for, late or asleep, is as silent as one it played quietly.
        if !std::mem::take(&mut self.instrument_sent) {
            buf.fill([0.0; 2]);
            self.instrument_quiet = self.instrument_quiet.saturating_add(frames);
            return true;
        }
        let Some(a) = self.instrument.as_deref_mut() else {
            return false;
        };
        let deadline = plugin_deadline(self.block_start, frames, self.sample_rate).unwrap_or_default();
        let [_, _, out_l, out_r] = &mut self.planar;
        let out = a.conn.collect([&mut out_l[..frames], &mut out_r[..frames]], deadline);
        if out.is_wet() {
            let held = held_after(self.view.held(), &self.notes_waiting);
            self.notes_waiting.clear();
            let mut peak = 0.0f32;
            for (f, s) in buf.iter_mut().enumerate() {
                *s = [out_l[f], out_r[f]];
                peak = peak.max(s[0].abs()).max(s[1].abs());
            }
            self.instrument_quiet = if peak < SILENCE { self.instrument_quiet.saturating_add(frames) } else { 0 };
            self.show_instrument(Some(buf), held);
        } else {
            buf.fill([0.0; 2]);
            self.instrument_quiet = self.instrument_quiet.saturating_add(frames);
        }
        true
    }

    /// The plugin host's half of the queues, once.
    pub(crate) fn take_plugin_link(&mut self) -> Option<PluginLink> {
        self.link.take()
    }

    /// Each target's tempo, beat and play state, for the plugins this buffer.
    pub(crate) fn set_transport(&mut self, transport: [Transport; TARGETS]) {
        self.transport = transport;
    }

    /// Takes the plugin host's attach and detach requests. A detached
    /// helper goes back to the host, which drops it off the audio thread.
    fn take_plugin_messages(&mut self) {
        while let Ok(msg) = self.from_host.pop() {
            let (i, new) = match msg {
                PluginMsg::Attach(i, a) => (i, Some(a)),
                PluginMsg::Detach(i) => (i, None),
                PluginMsg::Instrument(a) => {
                    self.instrument_quiet = 0;
                    self.instrument_sent = false;
                    if let Some(old) = std::mem::replace(&mut self.instrument, a) {
                        let _ = self.to_host.push(old);
                    }
                    continue;
                }
            };
            let Some(slot) = self.attached.get_mut(i as usize) else {
                continue;
            };
            if let Some(old) = std::mem::replace(slot, new) {
                // The queue holds one per instance and more; if it is ever
                // full the drop here only closes a pipe.
                let _ = self.to_host.push(old);
            }
        }
    }

    #[cfg(test)]
    fn instance(&mut self, unit: usize, slot: usize, target: usize) -> Option<&mut Instance> {
        let i = self.index[unit][slot][target]?;
        Some(&mut self.instances[i as usize])
    }

    /// Reads the controls once per buffer. `beat_seconds` is each target's
    /// beat length, for tempo-synced effects; `now` is the engine clock in
    /// seconds, for tap tempo.
    pub(crate) fn prepare(&mut self, beat_seconds: [f64; TARGETS], now: f64) {
        self.block_start = std::time::Instant::now();
        self.take_plugin_messages();
        self.legacy.update(&self.units, &self.slots);
        for u in 0..NUM_EFFECT_UNITS {
            let unit = &mut self.units[u];
            unit.update_tempo(now);
            let bpm = unit.bpm.get();
            let beat_seconds = beat_seconds.map(|b| if bpm > 0.0 { 60.0 / bpm } else { b });
            let release = unit.edges[2].pressed(&unit.release);
            let version = unit.super1.version();
            if version != unit.super_seen {
                // super1 drives every slot's meta knob.
                unit.super_seen = version;
                let v = unit.super1.get();
                for slot in &self.slots[u] {
                    slot.meta.set(v);
                }
            }
            let on = unit.enabled.get_bool();
            let mut routed: [bool; TARGETS] = std::array::from_fn(|t| unit.routes[t].get_bool());
            routed[SAMPLERS] |= unit.sampler_routes.iter().any(|r| r.get_bool());
            self.mix[u] = (self.mix[u].1, unit.mix.get() as f32);
            self.bands[u] = (self.bands[u].1, unit.bands.each_ref().map(|b| b.get().clamp(0.0, 1.0) as f32));
            // Once a unit has played on some bands, its crossovers keep running (while it sounds) so they are
            // settled the next time, instead of starting cold with a glitch.
            self.banded[u] |= self.bands[u].1 != [1.0; 3];
            self.active[u] = [false; TARGETS];
            for s in 0..EFFECTS_PER_UNIT {
                let slot = &mut self.slots[u][s];
                let kind = slot.update();
                let plugin = slot.plugin;
                let releasing = release && slot.enabled.get_bool();
                if releasing {
                    slot.enabled.set_bool(false);
                }
                let wanted = on && slot.enabled.get_bool();
                if !wanted {
                    slot.armed_at = f64::NAN;
                } else if slot.armed_at.is_nan() {
                    slot.armed_at = now;
                }
                let (level, delay_beats, delay_ms) =
                    (slot.level.get().clamp(0.0, 1.0) as f32, slot.delay_beats.get().max(0.0), slot.delay_ms.get());
                let delay = |t: usize| delay_beats * beat_seconds[t] + delay_ms.max(0.0) / 1000.0;
                let armed_at = slot.armed_at;
                let params = slot.params.each_ref().map(|p| p.get() as f32);
                for (t, &routed) in routed.iter().enumerate() {
                    let Some(i) = self.index[u][s][t] else {
                        continue;
                    };
                    let inst = &mut self.instances[i as usize];
                    // A plugin's tail isn't ours to play: it just fades out.
                    if releasing && inst.gain > 0.0 && inst.plugin.is_none() {
                        // The tail takes over from the effect at once.
                        inst.release = RELEASE_BEATS * (beat_seconds[t] as f32) * self.sample_rate;
                        inst.release_len = inst.release;
                        inst.gain = 0.0;
                    }
                    // Switch effects only once the old one has faded out.
                    let same = inst.kind == kind && inst.plugin == plugin;
                    if !same && inst.gain == 0.0 && inst.release == 0.0 {
                        inst.kind = kind;
                        inst.plugin = plugin;
                    }
                    let same = inst.kind == kind && inst.plugin == plugin;
                    // Switched on, a slot with a delay comes in that long after; switched off, it goes at once.
                    let enabled = wanted && now - armed_at >= delay(t) - 1e-9;
                    inst.level = (inst.level.1, level);
                    let mut on = enabled && routed && same && (kind.is_some() || plugin.is_some());
                    let trails = kind.is_some_and(Kind::trails) && inst.plugin.is_none();
                    if trails && same && !on && inst.gain > 0.0 && inst.release == 0.0 {
                        // Switched off, an echo or reverb lets what it holds ring out, like a mixer's trail mode.
                        inst.release = RELEASE_BEATS * (beat_seconds[t] as f32) * self.sample_rate;
                        inst.release_len = inst.release;
                        inst.gain = 0.0;
                    } else if trails && same && on && inst.release > 0.0 {
                        // Back on while it rings: carry on from the tail, with no reset and no gap.
                        inst.release = 0.0;
                        inst.gain = 1.0;
                    }
                    if inst.gain == 0.0 && on {
                        // Starting afresh: borrow delay memory if the effect
                        // needs it. With the pool empty it stays off, and
                        // tries again next buffer.
                        let need = kind.map_or(Memory::None, Kind::memory);
                        if !self.pool.fits(&inst.mem, need) {
                            let old = std::mem::take(&mut inst.mem);
                            self.pool.give(old);
                            match self.pool.take(need) {
                                Some(buf) => inst.mem = buf,
                                None => on = false,
                            }
                        }
                        if on {
                            inst.release = 0.0;
                            inst.reset();
                        }
                    }
                    inst.target = if on { 1.0 } else { 0.0 };
                    if !inst.active() && !inst.mem.is_empty() {
                        // Quiet: the memory goes back for another effect.
                        let old = std::mem::take(&mut inst.mem);
                        self.pool.give(old);
                    }
                    if inst.active() {
                        // While the old effect fades out it keeps its settings;
                        // the parameters already belong to the new one.
                        if same {
                            let ctx = Ctx {
                                sample_rate: self.sample_rate,
                                beat_seconds: beat_seconds[t] as f32,
                                // The delay shifts a beat-locked rhythm later by as much.
                                beat: if bpm > 0.0 {
                                    None
                                } else {
                                    self.beats[t].map(|b| b - delay(t) / beat_seconds[t].max(1e-6))
                                },
                            };
                            inst.prepare(&params, ctx);
                            if let Some(a) = self.attached[i as usize].as_deref_mut() {
                                a.send_params(&params);
                            }
                        }
                        self.active[u][t] = true;
                    }
                }
            }
        }
    }

    /// Which sample slots go through an effect unit: bit N for slot N + 1.
    pub(crate) fn sampler_sends(&self) -> u32 {
        let mut mask = 0;
        for (u, unit) in self.units.iter().enumerate() {
            if u == MIC_FX_UNIT {
                continue;
            }
            if unit.routes[SAMPLERS].get_bool() {
                return u32::MAX;
            }
            for (n, r) in unit.sampler_routes.iter().enumerate() {
                mask |= (r.get_bool() as u32) << n;
            }
        }
        mask
    }

    /// Auto reset on load: switches off the effects of every unit sent to `deck`, unless the unit
    /// also sounds on the main mix or on another deck that is playing. Each effect's beats, parameters
    /// and the unit's dry/wet stay as they were, ready for the next time it is switched on.
    pub(crate) fn reset_deck(&mut self, deck: usize, playing: [bool; NUM_DECKS]) {
        for (u, unit) in self.units.iter().enumerate() {
            let routed = |t: usize| unit.routes[t].get_bool();
            let elsewhere = routed(MAIN) || (0..NUM_DECKS).any(|t| t != deck && playing[t] && routed(t));
            if u == MIC_FX_UNIT || !routed(deck) || elsewhere {
                continue;
            }
            for slot in &self.slots[u] {
                slot.enabled.set_bool(false);
            }
        }
    }

    /// Lets go of a deck's Pad FX: they play only while a pad is held, so a
    /// newly loaded track starts without them whatever auto reset says (a
    /// pad still on after a missed release would otherwise carry over).
    pub(crate) fn release_pad_fx(&mut self, deck: usize) {
        if deck >= FX_DECKS {
            return;
        }
        for slot in &self.slots[crate::controls::pad_fx_unit(deck)] {
            slot.enabled.set_bool(false);
        }
    }

    /// Runs a block of `target` through the units routed to it, in place
    /// (see [`EffectRack::process_blocks`]).
    pub(crate) fn process_block(&mut self, target: usize, buf: &mut [[f32; 2]]) {
        self.process_blocks(&mut [(target, buf)]);
    }

    /// Runs each block through the units routed to its target, in place: unit by unit and slot by slot, a whole block at a time, which is where plugin slots can join in. Each instance sees the same samples in the same order as frame by frame, so the result
    /// is the same. Frame `f` of a block is `(f + 1) / frames` of the way through the buffer, for the dry/wet ramp; effects fade on and off at a fixed rate. The blocks go through side by side: at each slot every target's plugin gets its block first, the
    /// built-in effects run meanwhile, and only then does the rack wait for the plugins. So plugins on different decks work at the same time, each in its own helper, instead of one after another. At most [`PARALLEL`] blocks, all the same length.
    pub(crate) fn process_blocks(&mut self, blocks: &mut [(usize, &mut [[f32; 2]])]) {
        let Some(frames) = blocks.first().map(|(_, b)| b.len()) else {
            return;
        };
        assert!(frames <= BLOCK, "blocks are at most BLOCK frames");
        assert!(blocks.len() <= PARALLEL, "at most PARALLEL blocks at once");
        assert!(blocks.iter().all(|(_, b)| b.len() == frames));
        let ramp = |f: usize| (f + 1) as f32 / frames as f32;
        let step = fade_step(self.sample_rate);
        let faded = |f: usize| (f + 1) as f32 * step;
        let mut wet = std::mem::take(&mut self.wet);
        let mut tails = std::mem::take(&mut self.tails);
        let mut rest = std::mem::take(&mut self.rest);
        let span = |k: usize| k * BLOCK..k * BLOCK + frames;
        for u in 0..NUM_EFFECT_UNITS {
            let mut live = [false; PARALLEL];
            let (b0, b1) = self.bands[u];
            let whole = !self.banded[u];
            for (k, (target, buf)) in blocks.iter_mut().enumerate() {
                live[k] = self.active[u][*target];
                if live[k] {
                    tails[span(k)].fill([0.0; 2]);
                    if whole {
                        wet[span(k)].copy_from_slice(buf);
                        rest[span(k)].fill([0.0; 2]);
                    } else {
                        let split = &mut self.split[u][*target];
                        let (w, r) = (&mut wet[span(k)], &mut rest[span(k)]);
                        for (f, x) in buf.iter_mut().enumerate() {
                            [w[f], r[f], *x] = band_send(split, *x, b0, b1, ramp(f));
                        }
                    }
                }
            }
            if !live.contains(&true) {
                continue;
            }
            for s in 0..EFFECTS_PER_UNIT {
                // Each block's plugin in this slot gets its block.
                let mut sent = [false; PARALLEL];
                for (k, (target, _)) in blocks.iter().enumerate() {
                    if !live[k] {
                        continue;
                    }
                    let Some(i) = self.index[u][s][*target] else {
                        continue;
                    };
                    let inst = &self.instances[i as usize];
                    let Some(plugin) = inst.plugin.filter(|_| inst.active()) else {
                        continue;
                    };
                    // Through the helper, or dry while it isn't attached,
                    // is late or is gone.
                    let Some(a) = self.attached[i as usize].as_deref_mut() else {
                        continue;
                    };
                    if a.plugin != plugin || plugin_deadline(self.block_start, frames, self.sample_rate).is_none() {
                        continue;
                    }
                    let [in_l, in_r, ..] = &mut self.planar;
                    for (f, w) in wet[span(k)].iter().enumerate() {
                        in_l[f] = w[0];
                        in_r[f] = w[1];
                    }
                    sent[k] = a.conn.send([&in_l[..frames], &in_r[..frames]], self.transport[*target], &[]).is_ok();
                }
                // The built-in effects run while the plugins work.
                for (k, (target, _)) in blocks.iter().enumerate() {
                    if !live[k] {
                        continue;
                    }
                    let Some(i) = self.index[u][s][*target] else {
                        continue;
                    };
                    let inst = &mut self.instances[i as usize];
                    if !inst.active() || inst.plugin.is_some() {
                        continue;
                    }
                    if inst.release > 0.0 {
                        for t in &mut tails[span(k)] {
                            let y = inst.tail();
                            t[0] += y[0];
                            t[1] += y[1];
                        }
                        continue;
                    }
                    let (g0, g1) = (inst.gain, inst.target);
                    let (l0, l1) = inst.level;
                    for (f, w) in wet[span(k)].iter_mut().enumerate() {
                        let g = fade(g0, g1, faded(f));
                        let l = l0 + (l1 - l0) * ramp(f);
                        let y = inst.process(*w);
                        for c in 0..2 {
                            w[c] += (y[c] * l - w[c]) * g;
                        }
                    }
                }
                // Then the plugins' blocks come back, each within what is
                // left of the buffer's plugin time.
                for (k, (target, _)) in blocks.iter().enumerate() {
                    if !sent[k] {
                        continue;
                    }
                    let Some(i) = self.index[u][s][*target] else {
                        continue;
                    };
                    let Some(a) = self.attached[i as usize].as_deref_mut() else {
                        continue;
                    };
                    let deadline = plugin_deadline(self.block_start, frames, self.sample_rate).unwrap_or_default();
                    let [_, _, out_l, out_r] = &mut self.planar;
                    let out = a.conn.collect([&mut out_l[..frames], &mut out_r[..frames]], deadline);
                    if !out.is_wet() {
                        continue;
                    }
                    let inst = &self.instances[i as usize];
                    let (g0, g1) = (inst.gain, inst.target);
                    let (l0, l1) = inst.level;
                    for (f, w) in wet[span(k)].iter_mut().enumerate() {
                        let g = fade(g0, g1, faded(f));
                        let l = l0 + (l1 - l0) * ramp(f);
                        w[0] += (out_l[f] * l - w[0]) * g;
                        w[1] += (out_r[f] * l - w[1]) * g;
                    }
                }
            }
            // Dry/wet. Every effect's output already carries the dry signal
            // where it musically belongs (an echo plays over the original), so
            // A separate Dry+Wet mode would sound the same.
            let (a, b) = self.mix[u];
            for (k, (_, buf)) in blocks.iter_mut().enumerate() {
                if !live[k] {
                    continue;
                }
                let (wet, tails, rest) = (&wet[span(k)], &tails[span(k)], &rest[span(k)]);
                for (f, x) in buf.iter_mut().enumerate() {
                    let m = a + (b - a) * ramp(f);
                    for c in 0..2 {
                        x[c] += (wet[f][c] + rest[f][c] - x[c]) * m + tails[f][c] * m;
                    }
                }
            }
        }
        self.wet = wet;
        self.tails = tails;
        self.rest = rest;
    }

    /// Runs frame `f` of a buffer `frames` long of `target` through the units
    /// routed to it.
    #[cfg(test)]
    pub(crate) fn process(&mut self, target: usize, mut x: [f32; 2], f: usize, frames: usize) -> [f32; 2] {
        let r = (f + 1) as f32 / frames as f32;
        let by = (f + 1) as f32 * fade_step(self.sample_rate);
        for u in 0..NUM_EFFECT_UNITS {
            if !self.active[u][target] {
                continue;
            }
            let (b0, b1) = self.bands[u];
            let (mut wet, rest) = if self.banded[u] {
                let [send, rest, dry] = band_send(&mut self.split[u][target], x, b0, b1, r);
                x = dry;
                (send, rest)
            } else {
                (x, [0.0; 2])
            };
            let mut tails = [0.0f32; 2];
            for s in 0..EFFECTS_PER_UNIT {
                let Some(inst) = self.instance(u, s, target) else {
                    continue;
                };
                if !inst.active() {
                    continue;
                }
                if inst.release > 0.0 {
                    let y = inst.tail();
                    tails[0] += y[0];
                    tails[1] += y[1];
                    continue;
                }
                let g = fade(inst.gain, inst.target, by);
                let l = inst.level.0 + (inst.level.1 - inst.level.0) * r;
                let y = inst.process(wet);
                for c in 0..2 {
                    wet[c] += (y[c] * l - wet[c]) * g;
                }
            }
            // Dry/wet. Every effect's output already carries the dry signal
            // where it musically belongs (an echo plays over the original), so
            // A separate Dry+Wet mode would sound the same.
            let (a, b) = self.mix[u];
            let m = a + (b - a) * r;
            for c in 0..2 {
                x[c] += (wet[c] + rest[c] - x[c]) * m + tails[c] * m;
            }
        }
        x
    }

    /// Ends a buffer `frames` long: the next one fades on from where this
    /// one finished.
    pub(crate) fn finish(&mut self, frames: usize) {
        let by = frames as f32 * fade_step(self.sample_rate);
        for inst in &mut self.instances {
            inst.gain = fade(inst.gain, inst.target, by);
        }
    }
}

/// Frame `x` split into the bands a unit sends (gliding `b0` to `b1`, `t` through the buffer), the rest that goes
/// round dry, and the dry to mix against (the crossover's all-pass sum, so a half mix doesn't comb). Send + rest = dry.
#[inline]
fn band_send(split: &mut BandSplit, x: [f32; 2], b0: [f32; 3], b1: [f32; 3], t: f32) -> [[f32; 2]; 3] {
    let (bands, sum) = split.process(x);
    let banded = |b: [f32; 3]| if b == [1.0; 3] { 0.0 } else { 1.0 };
    let a = banded(b0) + (banded(b1) - banded(b0)) * t;
    let (mut send, mut rest) = ([0.0; 2], [0.0; 2]);
    for (n, band) in bands.iter().enumerate() {
        let g = b0[n] + (b1[n] - b0[n]) * t;
        for c in 0..2 {
            send[c] += band[c] * g;
            rest[c] += band[c] * (1.0 - g);
        }
    }
    let mut dry = x;
    for c in 0..2 {
        send[c] += (x[c] - sum[c]) * (1.0 - a);
        dry[c] += (sum[c] - x[c]) * a;
    }
    [send, rest, dry]
}

/// How long an effect takes to fade in or out when it is switched, in
/// seconds: at least 128 samples at any rate, whatever the buffer size, so
/// switching never clicks (a 32-frame buffer used to switch in 0.7 ms).
pub(crate) const FX_FADE_SECONDS: f32 = 0.005;

/// How far an on/off fade moves in one sample at `sample_rate`.
pub(crate) fn fade_step(sample_rate: f32) -> f32 {
    1.0 / (FX_FADE_SECONDS * sample_rate).max(1.0)
}

/// `from` moved by `by` towards `to`, stopping there.
#[inline]
pub(crate) fn fade(from: f32, to: f32, by: f32) -> f32 {
    if to > from { (from + by).min(to) } else { (from - by).max(to) }
}

/// Per-sample glide of effect parameters towards the value read for the
/// buffer: about 5 ms at 48 kHz, like the filters' cutoff glide.
const GLIDE: f32 = 0.004;

/// Moves `v` one sample's glide towards `target`.
#[inline]
fn glide(v: &mut f32, target: f32) {
    let d = target - *v;
    if d != 0.0 {
        // Lands exactly, so a settled knob costs only the comparison.
        *v = if d.abs() < 1e-6 { target } else { *v + d * GLIDE };
    }
}

/// Four-point cubic (Catmull-Rom) interpolation between `y1` and `y2`, `t` of the way, with `y0` before
/// and `y3` after them, after Signalsmith DSP's cubic interpolator (MIT). Halfway between samples it
/// loses under 1 dB at 10 kHz, where linear interpolation loses 2 dB, so swept delays keep their highs.
#[inline]
fn cubic(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let a = 0.5 * (y2 - y0);
    let b = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
    let c = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
    y1 + t * (a + t * (b + t * c))
}

impl Attached {
    /// Sends the knobs that moved, scaled to the plugin's own ranges.
    /// Sends the knobs that moved; true when any did.
    fn send_params(&mut self, params: &[f32]) -> bool {
        let mut moved = false;
        for (k, (&(lo, hi), &v)) in self.ranges.iter().zip(params).enumerate() {
            if v != self.sent[k] {
                self.sent[k] = v;
                self.conn.set_param(k, lo + v * (hi - lo));
                moved = true;
            }
        }
        moved
    }
}

/// Reads a delay line `delay` samples behind `write` (the next slot to be
/// written), with cubic interpolation.
#[inline]
fn tap(buf: &[f32], write: usize, delay: f32) -> f32 {
    let len = buf.len();
    let mut pos = write as f32 - delay;
    if pos < 0.0 {
        pos += len as f32;
    }
    let i = (pos as usize).min(len - 1);
    let t = pos - i as f32;
    if i >= 1 && i + 2 < len {
        // Away from the buffer's ends: one bounds check for all four.
        let w = &buf[i - 1..i + 3];
        return cubic(w[0], w[1], w[2], w[3], t);
    }
    let at = |k: usize| buf[(i + len + k - 1) % len];
    cubic(at(0), at(1), at(2), at(3), t)
}

/// `2^lo .. 2^hi` beats, in whole powers of two, picked by a 0..1 parameter.
fn beats(p: f32, lo: i32, hi: i32) -> f32 {
    2f32.powi(lo + (p * (hi - lo) as f32).round() as i32)
}

/// Gentle saturation for feedback paths, so repeats can't build up and clip
/// hard: a rational tanh approximation, close to linear for small signals.
#[inline]
fn soft(v: f32) -> f32 {
    let v = v.clamp(-3.0, 3.0);
    // At the knee the curve is one only in exact arithmetic: rounded (and under Miri, which perturbs float results
    // by an ulp or so) it can land a hair above, so the ceiling is held outright.
    (v * (27.0 + v * v) / (27.0 + 9.0 * v * v)).clamp(-1.0, 1.0)
}

/// An antiderivative of [`soft`], for its antialiased form: inside the knee `v^2/18 + 4/3 ln(9v^2 + 27)`, and a
/// straight line beyond it, where `soft` holds at one.
#[inline]
fn soft_integral(v: f32) -> f32 {
    let a = v.abs();
    let knee = |u: f32| u * u / 18.0 + 4.0 / 3.0 * (9.0 * u * u + 27.0).ln();
    if a <= 3.0 { knee(a) } else { knee(3.0) + (a - 3.0) }
}

/// [`soft`] with first-order antiderivative antialiasing: the mean of the curve between this sample and the last, so
/// a hard-driven loop does not fold its overtones back down as hiss (Parker, Zavalishin and Le Bivic, DAFx 2016).
#[inline]
fn soft_smooth(v: f32, last: &mut f32) -> f32 {
    let (u, d) = (*last, v - *last);
    *last = v;
    if d.abs() < 1e-3 { soft(0.5 * (u + v)) } else { (soft_integral(v) - soft_integral(u)) / d }
}

/// How long a jump in echo time takes to cross from the old repeats to the new ones, in seconds.
const ECHO_SWAP_SECONDS: f32 = 0.045;

/// The clean echo's loop ceiling: a full-scale repeat passes within 0.2 dB, as a DJ mixer's digital delay, and only a
/// runaway is squashed.
const ECHO_HEADROOM: f32 = 2.0;

/// A change in echo time smaller than this share of it (a tempo nudge) glides; larger ones cross-fade.
const ECHO_NUDGE: f32 = 0.004;

/// Fastest glide of the echo time, in samples per sample: a tempo nudge bends the repeats under 0.2 %, unheard.
const ECHO_GLIDE_RATE: f32 = 0.002;

/// Tempo-synced stereo echo: a time jump cross-fades between two reads of the line (no pitch swoop), each pass is
/// high- and low-passed so repeats get thinner and darker, the loop saturates softly without aliasing, and ping-pong
/// starts a mono input on one side so repeats really bounce.
struct Echo {
    len: usize,
    write: usize,
    /// Delay in samples, and where it is headed.
    delay: f32,
    target: f32,
    /// During a cross-fade: the new delay, the old and new reads' gains and the rotation that moves them along a
    /// quarter circle (equal power), and the samples left.
    next: f32,
    swap: [f32; 2],
    turn: [f32; 2],
    swap_left: u32,
    swap_len: u32,
    /// Varispeed instead of cross-fades: the effects that bend the time on purpose (Spiral, the tape's wander).
    bends: bool,
    /// Feedback, gliding towards `feedback_target` so turning it doesn't zip.
    feedback: f32,
    feedback_target: f32,
    /// Ping-pong and send, gliding towards their targets.
    pingpong: f32,
    pingpong_target: f32,
    send: f32,
    send_target: f32,
    /// The loop's one-pole low-pass and high-pass states, and their coefficients.
    tone: [f32; 2],
    tone_coef: f32,
    low: [f32; 2],
    low_coef: f32,
    /// Whether the loop is shaped here; the tape echo shapes its own.
    shaped: bool,
    /// The last value into each side's saturator, for its antialiasing.
    last: [f32; 2],
    /// Where the loop's saturator tops out: high for a clean digital echo, one for the tape's squash.
    headroom: f32,
    /// Reset since the last `prepare`: the glides start at their targets.
    fresh: bool,
}

impl Echo {
    fn new(sample_rate: f32) -> Self {
        let swap_len = (ECHO_SWAP_SECONDS * sample_rate).max(1.0) as u32;
        let step = std::f32::consts::FRAC_PI_2 / swap_len as f32;
        Self {
            len: (ECHO_MAX_SECONDS * sample_rate) as usize + 4,
            write: 0,
            delay: -1.0,
            target: 1.0,
            next: 0.0,
            swap: [1.0, 0.0],
            turn: [step.cos(), step.sin()],
            swap_left: 0,
            swap_len,
            bends: false,
            feedback: 0.0,
            feedback_target: 0.0,
            pingpong: 0.0,
            pingpong_target: 0.0,
            send: 0.0,
            send_target: 0.0,
            tone: [0.0; 2],
            // About 5.5 kHz: several passes in, the repeats sit well behind the music.
            tone_coef: 1.0 - (-TAU * 5_500.0 / sample_rate).exp(),
            low: [0.0; 2],
            // About 140 Hz: the bass does not pile up into a boom.
            low_coef: 1.0 - (-TAU * 140.0 / sample_rate).exp(),
            shaped: true,
            last: [0.0; 2],
            headroom: ECHO_HEADROOM,
            fresh: true,
        }
    }

    fn reset(&mut self, mem: &mut [f32]) {
        mem[..2 * self.len].fill(0.0);
        self.write = 0;
        self.delay = -1.0;
        self.swap_left = 0;
        self.tone = [0.0; 2];
        self.low = [0.0; 2];
        self.last = [0.0; 2];
        self.fresh = true;
    }

    /// Starts the glides at their targets, the first time after a reset.
    fn settle(&mut self) {
        if self.fresh {
            self.fresh = false;
            self.feedback = self.feedback_target;
            self.pingpong = self.pingpong_target;
            self.send = self.send_target;
        }
    }

    /// Sets the delay to `beats` at the current tempo, within the buffer.
    fn set_time(&mut self, beats: f32, ctx: Ctx) {
        self.target = (beats * ctx.beat_seconds * ctx.sample_rate).clamp(1.0, (self.len - 2) as f32);
        if self.delay < 0.0 {
            self.delay = self.target;
        }
    }

    fn prepare(&mut self, p: &[f32; KNOBS], ctx: Ctx) {
        // Time: 1/16 to 4 beats (as long as the buffer allows at slow tempos).
        self.set_time(beats(p[0], -4, 2), ctx);
        self.feedback_target = p[1] * 0.9;
        self.pingpong_target = p[2];
        self.send_target = p[3];
        self.settle();
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        self.process_with(mem, x, |v| v)
    }

    /// Moves the delay towards its target one sample: see [`Echo`].
    #[inline]
    fn steer(&mut self) {
        let d = self.target - self.delay;
        if self.bends {
            self.delay += d * 0.0005;
        } else if self.swap_left == 0 && d != 0.0 {
            if d.abs() <= ECHO_NUDGE * self.delay.max(1.0) {
                self.delay += d.clamp(-ECHO_GLIDE_RATE, ECHO_GLIDE_RATE);
            } else {
                self.next = self.target;
                self.swap = [1.0, 0.0];
                self.swap_left = self.swap_len;
            }
        }
    }

    /// The line read at the current delay, cross-faded to the next one while a swap runs.
    #[inline]
    fn read(&mut self, l: &[f32], r: &[f32]) -> [f32; 2] {
        let e = [tap(l, self.write, self.delay), tap(r, self.write, self.delay)];
        if self.swap_left == 0 {
            return e;
        }
        let n = [tap(l, self.write, self.next), tap(r, self.write, self.next)];
        let [c, s] = self.swap;
        let y = [e[0] * c + n[0] * s, e[1] * c + n[1] * s];
        self.swap = [c * self.turn[0] - s * self.turn[1], s * self.turn[0] + c * self.turn[1]];
        self.swap_left -= 1;
        if self.swap_left == 0 {
            self.delay = self.next;
            self.swap = [1.0, 0.0];
        }
        y
    }

    /// Like `process`, with `filter` applied to the repeats on their way
    /// back into the delay.
    #[inline]
    fn process_with(&mut self, mem: &mut [f32], x: [f32; 2], mut filter: impl FnMut([f32; 2]) -> [f32; 2]) -> [f32; 2] {
        self.steer();
        let (l, r) = mem[..2 * self.len].split_at_mut(self.len);
        self.feedback += (self.feedback_target - self.feedback) * 0.002;
        glide(&mut self.pingpong, self.pingpong_target);
        glide(&mut self.send, self.send_target);
        let e = self.read(l, r);
        let pp = self.pingpong;
        // Ping-pong: the repeats change sides each pass, and the input's middle starts on the left only.
        let fed = filter([e[0] * (1.0 - pp) + e[1] * pp, e[1] * (1.0 - pp) + e[0] * pp]);
        let mid = 0.5 * (x[0] + x[1]);
        let inject = [x[0] + (mid - x[0]) * pp, x[1] + (0.5 * (x[1] - x[0]) - x[1]) * pp];
        let mut into = [0.0; 2];
        for c in 0..2 {
            let mut v = inject[c] * self.send + fed[c] * self.feedback;
            if self.shaped {
                self.tone[c] += (v - self.tone[c]) * self.tone_coef;
                self.low[c] += (self.tone[c] - self.low[c]) * self.low_coef;
                v = self.tone[c] - self.low[c];
            }
            let y = self.headroom * soft_smooth(v / self.headroom, &mut self.last[c]);
            // Long tails decay into subnormal numbers, which are slow on some CPUs: they become silence.
            into[c] = if y.abs() < 1e-20 { 0.0 } else { y };
        }
        l[self.write] = into[0];
        r[self.write] = into[1];
        self.write += 1;
        if self.write == self.len {
            self.write = 0;
        }
        [x[0] + e[0], x[1] + e[1]]
    }
}

/// A delay line inside an instance's shared buffer.
#[derive(Clone, Copy, Default)]
struct Line {
    at: usize,
    len: usize,
    pos: usize,
}

impl Line {
    /// The sample written `delay` samples ago (1 = the last one written).
    #[inline]
    fn read(&self, mem: &[f32], delay: usize) -> f32 {
        let d = delay.min(self.len);
        let i = if self.pos >= d { self.pos - d } else { self.pos + self.len - d };
        mem[self.at + i]
    }

    /// Like [`Line::read`], between samples, with linear interpolation. The reverb's tank only
    /// swings a few samples for a slow chorus, where cubic interpolation costs a third more CPU for
    /// no audible change (the slight softening of the highs is far below the tank's own damping).
    #[inline]
    fn read_frac(&self, mem: &[f32], delay: f32) -> f32 {
        let d = delay.clamp(1.0, (self.len - 1) as f32);
        let i = d as usize;
        let f = d - i as f32;
        let a = self.read(mem, i);
        let b = self.read(mem, i + 1);
        a + (b - a) * f
    }

    #[inline]
    fn write(&mut self, mem: &mut [f32], v: f32) {
        mem[self.at + self.pos] = v;
        self.pos += 1;
        if self.pos == self.len {
            self.pos = 0;
        }
    }

    /// A Schroeder allpass with this line as its delay: returns the output.
    #[inline]
    fn allpass(&mut self, mem: &mut [f32], x: f32, g: f32) -> f32 {
        let d = self.read(mem, self.len);
        let v = x - g * d;
        self.write(mem, v);
        d + g * v
    }
}

/// Jon Dattorro's plate reverb ("Effect Design, Part 1", JAES 1997), the algorithm: input diffusers
/// into a figure-eight tank of modulated allpasses, damped delays and decay, with the stereo output
/// tapped from several points of the tank. Smoother and less metallic than Freeverb's parallel combs.
struct Reverb {
    /// Four input diffusers, then per tank half: modulated allpass, delay,
    /// allpass, delay.
    diffusers: [Line; 4],
    tank: [[Line; 4]; 2],
    /// Buffer space all of the above need.
    size: usize,
    /// The tunings, rescaled from the paper's 29.761 kHz.
    scale: f32,
    lfo: f32,
    lfo_step: f32,
    bandwidth: f32,
    input: f32,
    damping: f32,
    damped: [f32; 2],
    decay: f32,
    send: f32,
    /// Decay, bandwidth, damping and send as last set, which the values
    /// above glide towards per sample.
    targets: [f32; 4],
    fresh: bool,
    /// The tank's output from the other half, fed round the figure eight.
    cross: [f32; 2],
    /// [`OUTPUT_TAPS`] at this sample rate.
    taps: [[usize; 7]; 2],
    /// The send's low cut: two one-pole stages' states and their coefficient.
    low_cut: LowCut,
    /// Two allpasses on each output, smearing every tap into a cluster so the tail is dense from its start.
    out_diffusers: [[Line; 2]; 2],
}

/// The output diffusers' lengths at 29 761 Hz, 8 to 13 ms, different per side so the sides stay uncorrelated.
const OUT_DIFFUSER_TUNING: [[usize; 2]; 2] = [[235, 339], [268, 380]];

/// Where a reverb's send rolls off its lows, in Hz: the kick and bass stay dry and tight, as a club mix wants.
const REVERB_LOW_CUT_HZ: f32 = 220.0;

/// Two one-pole high-passes in a row (12 dB an octave), for a reverb's send.
#[derive(Clone, Copy, Default)]
pub(super) struct LowCut {
    state: [f32; 2],
    coef: f32,
}

impl LowCut {
    pub(super) fn new(hz: f32, sample_rate: f32) -> Self {
        Self { state: [0.0; 2], coef: 1.0 - (-TAU * hz / sample_rate).exp() }
    }

    #[inline]
    pub(super) fn process(&mut self, x: f32) -> f32 {
        self.state[0] += (x - self.state[0]) * self.coef;
        let h = x - self.state[0];
        self.state[1] += (h - self.state[1]) * self.coef;
        h - self.state[1]
    }
}

/// Dattorro's delay lengths, at 29 761 Hz.
const DIFFUSER_TUNING: [usize; 4] = [142, 107, 379, 277];
const TANK_TUNING: [[usize; 4]; 2] = [[672, 4453, 1800, 3720], [908, 4217, 2656, 3163]];
/// Where the left and right outputs tap the tank, at 29 761 Hz (Dattorro's
/// table 2), in the order `process` sums them.
const OUTPUT_TAPS: [[usize; 7]; 2] =
    [[266, 2974, 1913, 1996, 1990, 187, 1066], [353, 3627, 1228, 2673, 2111, 335, 121]];
/// The modulated allpasses swing this many samples (at 29 761 Hz) each way.
const TANK_EXCURSION: f32 = 16.0;

impl Reverb {
    fn new(sample_rate: f32) -> Self {
        let scale = sample_rate / 29_761.0;
        let mut offset = 0;
        let mut place = |len: usize, extra: usize| {
            let len = ((len as f32 * scale) as usize).max(1) + extra;
            let line = Line { at: offset, len, pos: 0 };
            offset += len;
            line
        };
        let diffusers = DIFFUSER_TUNING.map(|l| place(l, 0));
        let excursion = (TANK_EXCURSION * scale) as usize + 2;
        let tank = TANK_TUNING
            .map(|half| [place(half[0], excursion), place(half[1], 0), place(half[2], 0), place(half[3], 0)]);
        let out_diffusers = OUT_DIFFUSER_TUNING.map(|side| side.map(|l| place(l, 0)));
        Self {
            diffusers,
            tank,
            size: offset,
            scale,
            lfo: 0.0,
            lfo_step: 1.0 / sample_rate,
            bandwidth: 0.9995,
            input: 0.0,
            damping: 0.0005,
            damped: [0.0; 2],
            decay: 0.5,
            send: 0.0,
            targets: [0.5, 0.9995, 0.0005, 0.0],
            fresh: true,
            cross: [0.0; 2],
            taps: OUTPUT_TAPS.map(|side| side.map(|n| ((n as f32 * scale) as usize).max(1))),
            low_cut: LowCut::new(REVERB_LOW_CUT_HZ, sample_rate),
            out_diffusers,
        }
    }

    fn reset(&mut self, mem: &mut [f32]) {
        mem[..self.size].fill(0.0);
        self.input = 0.0;
        self.damped = [0.0; 2];
        self.cross = [0.0; 2];
        self.low_cut.state = [0.0; 2];
        self.fresh = true;
    }

    fn prepare(&mut self, p: &[f32; KNOBS]) {
        // Decay: a short room to a long hall.
        let decay = 0.2 + 0.77 * p[0];
        // The tail's energy grows with its length: the wet is scaled to keep about the dry's loudness at any
        // decay, so turning Decay changes the size, not the level.
        self.targets = [decay, 0.1 + 0.8995 * p[1], 0.8 * p[2], p[3] * plate_level(decay)];
        if self.fresh {
            self.fresh = false;
            [self.decay, self.bandwidth, self.damping, self.send] = self.targets;
        }
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        let [decay, bandwidth, damping, send] = self.targets;
        glide(&mut self.decay, decay);
        glide(&mut self.bandwidth, bandwidth);
        glide(&mut self.damping, damping);
        glide(&mut self.send, send);
        let mono = self.low_cut.process((x[0] + x[1]) * 0.5);
        self.input += (mono - self.input) * self.bandwidth;
        let mut v = self.input;
        for (d, g) in self.diffusers.iter_mut().zip([0.75, 0.75, 0.625, 0.625]) {
            v = d.allpass(mem, v, g);
        }
        // About 1 Hz of chorus in the tank keeps the tail from ringing.
        self.lfo += self.lfo_step;
        if self.lfo >= 1.0 {
            self.lfo -= 1.0;
        }
        let (sin, cos) = (self.lfo * TAU).sin_cos();
        let swing = TANK_EXCURSION * self.scale;
        let mut out = [0.0f32; 2];
        for half in 0..2 {
            let mod_ = if half == 0 { sin } else { cos };
            let [ap1, d1, ap2, d2] = &mut self.tank[half];
            // The decay diffuser: an allpass whose length swings with the LFO.
            let input = v + self.cross[1 - half] * self.decay;
            let base = ap1.len as f32 - swing - 1.0;
            let delayed = ap1.read_frac(mem, base + swing * mod_);
            let w = input + 0.7 * delayed;
            ap1.write(mem, w);
            let a = delayed - 0.7 * w;
            d1.write(mem, a);
            let t = d1.read(mem, d1.len);
            self.damped[half] += (t - self.damped[half]) * (1.0 - self.damping);
            let b = ap2.allpass(mem, self.damped[half] * self.decay, -0.5);
            d2.write(mem, b);
            self.cross[half] = d2.read(mem, d2.len);
        }
        let t = &self.taps;
        let [_, l2, l3, l4] = &self.tank[0];
        let [_, r2, r3, r4] = &self.tank[1];
        out[0] = r2.read(mem, t[0][0]) + r2.read(mem, t[0][1]) - r3.read(mem, t[0][2]) + r4.read(mem, t[0][3])
            - l2.read(mem, t[0][4])
            - l3.read(mem, t[0][5])
            - l4.read(mem, t[0][6]);
        out[1] = l2.read(mem, t[1][0]) + l2.read(mem, t[1][1]) - l3.read(mem, t[1][2]) + l4.read(mem, t[1][3])
            - r2.read(mem, t[1][4])
            - r3.read(mem, t[1][5])
            - r4.read(mem, t[1][6]);
        for (o, side) in out.iter_mut().zip(&mut self.out_diffusers) {
            for d in side {
                *o = d.allpass(mem, *o, 0.6);
            }
        }
        [x[0] + out[0] * self.send, x[1] + out[1] * self.send]
    }
}

/// The plate's wet gain at tank decay `decay`: its tail's energy is about proportional to the reverb time, which
/// goes as `-1 / ln(decay)`, so the gain goes as the root of `-ln(decay)`, set for the wet to match the dry on drums
/// once their kick is cut from the send.
fn plate_level(decay: f32) -> f32 {
    0.52 * (decay.ln() / 0.585f32.ln()).sqrt().min(1.6)
}

/// Resonant low-pass and high-pass in series,
/// but with state-variable filters that glide instead of jumping each buffer.
struct Filter {
    sample_rate: f32,
    lp: Svf,
    hp: Svf,
    /// The input's level, lowered as the resonance rises, gliding towards `trim_target`.
    trim: f32,
    trim_target: f32,
}

impl Filter {
    fn new(sample_rate: f32) -> Self {
        Self { sample_rate, lp: Svf::default(), hp: Svf::default(), trim: 1.0, trim_target: 1.0 }
    }

    fn reset(&mut self) {
        self.lp = Svf::default();
        self.hp = Svf::default();
        self.trim = self.trim_target;
    }

    fn prepare(&mut self, p: &[f32; KNOBS]) {
        let [lp, res, hp] = [p[0], p[1], p[2]];
        // Low-pass 20 Hz..20 kHz, high-pass 20 Hz..10 kHz.
        let lp_hz = 20.0 * 1000f32.powf(lp);
        let hp_hz = 20.0 * 500f32.powf(hp);
        let mut q = 0.5 + 3.0 * res * res;
        // Two resonant peaks close together would add up: keep it tamer then.
        if lp < 0.995 && hp > 0.005 && lp_hz < 4.0 * hp_hz {
            q = q.min(1.0);
        }
        self.lp.set(self.sample_rate, lp_hz, q);
        self.hp.set(self.sample_rate, hp_hz, q);
        // A resonant peak is Q times the passband: part of that is taken back from the input, as an analog filter's
        // resonance thins the pass band, so a sweep sings without jumping out of the mix.
        self.trim_target = q.max(1.0).powf(-0.3);
    }

    #[inline]
    fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        glide(&mut self.trim, self.trim_target);
        let y = self.lp.process([x[0] * self.trim, x[1] * self.trim])[0];
        self.hp.process(y)[2]
    }
}

/// The flanger's sweep, as a ratio of its centre delay: `FLANGER_MID * exp(±FLANGER_LN_SPAN)` is 0.25..1.9.
const FLANGER_MID: f32 = 0.689_2;
const FLANGER_LN_SPAN: f32 = 1.014_1;

/// A short swept delay with feedback; the channels' sweeps are 90° apart.
struct Flanger {
    len: usize,
    write: usize,
    phase: f32,
    step: f32,
    /// Centre delay in samples, depth, feedback and level makeup, gliding
    /// towards `targets` (in that order).
    centre: f32,
    depth: f32,
    feedback: f32,
    makeup: f32,
    targets: [f32; 4],
    fresh: bool,
    /// The LFO hasn't locked to the beat since the reset.
    unlocked: bool,
    /// Frames written since the reset, and how far the copy is faded in: switched on, the line holds silence
    /// until the music has passed through it, so the copy waits for that and fades in over 10 ms (it came in
    /// as a step a delay after the switch, a click on every switch on).
    filled: usize,
    warm: f32,
    warm_step: f32,
}

impl Flanger {
    fn new(sample_rate: f32) -> Self {
        Self {
            len: (FLANGER_MAX_SECONDS * sample_rate) as usize + 4,
            write: 0,
            phase: 0.0,
            step: 0.0,
            centre: 1.0,
            depth: 0.0,
            feedback: 0.0,
            makeup: 1.0,
            targets: [1.0, 0.0, 0.0, 1.0],
            fresh: true,
            unlocked: true,
            filled: 0,
            warm: 0.0,
            warm_step: 1.0 / (0.01 * sample_rate),
        }
    }

    fn reset(&mut self, mem: &mut [f32]) {
        mem[..2 * self.len].fill(0.0);
        self.write = 0;
        self.phase = 0.0;
        self.fresh = true;
        self.unlocked = true;
        self.filled = 0;
        self.warm = 0.0;
    }

    fn prepare(&mut self, p: &[f32; KNOBS], ctx: Ctx) {
        // Speed: one sweep every 32 beats down to every half beat, in time
        // with the track and starting on a beat of it. Manual: 0.5..8 ms
        // centre delay.
        let cycle = beats(1.0 - p[0], -1, 5);
        self.step = 1.0 / (cycle * ctx.beat_seconds * ctx.sample_rate);
        lock_to_beat(&mut self.phase, &mut self.step, &mut self.unlocked, ctx.beat, cycle);
        self.targets = [(0.0005 + 0.0075 * p[2]) * ctx.sample_rate, p[1], 0.9 * p[3], flanger_makeup(p[1], p[2], p[3])];
        if self.fresh {
            self.fresh = false;
            [self.centre, self.depth, self.feedback, self.makeup] = self.targets;
        }
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        self.phase += self.step;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let [centre, depth, feedback, makeup] = self.targets;
        glide(&mut self.centre, centre);
        glide(&mut self.depth, depth);
        glide(&mut self.feedback, feedback);
        glide(&mut self.makeup, makeup);
        if self.warm < 1.0 {
            self.filled += 1;
            if self.filled as f32 > self.centre * 1.9 + 4.0 {
                self.warm = (self.warm + self.warm_step).min(1.0);
            }
        }
        let (wet, makeup) = (0.5 * self.depth * self.warm, 1.0 + (self.makeup - 1.0) * self.warm);
        // A triangle, the right side a quarter cycle on, swept exponentially from a quarter of the centre delay
        // to 1.9 times it: the notches move at an even pace in pitch, as a hand on a tape flange does, rather than
        // whipping through the top and lingering at both ends as a sine on the delay does.
        let tri = |ph: f32| 4.0 * (ph - (ph + 0.5).floor()).abs() - 1.0;
        let lfo = (tri(self.phase), tri((self.phase + 0.25).fract()));
        let (l, r) = mem[..2 * self.len].split_at_mut(self.len);
        let mut y = [0.0; 2];
        for (c, (buf, sweep)) in [(l, lfo.0), (r, lfo.1)].into_iter().enumerate() {
            let d = tap(buf, self.write, self.centre * FLANGER_MID * (FLANGER_LN_SPAN * sweep).exp());
            buf[self.write] = x[c] + soft(d * self.feedback);
            y[c] = (x[c] * (1.0 - wet) + d * wet) * makeup;
        }
        self.write += 1;
        if self.write == self.len {
            self.write = 0;
        }
        y
    }
}

/// Flanger level makeup for its depth, manual and feedback knobs (0..1). At depth `d` the dry signal is `1 - d/2`
/// plus the copy at `d/2`, which sums 3 dB quieter at full depth; this puts that back, less at the shortest delays
/// (bass stays in phase) and with feedback (its resonance makes up the rest).
fn flanger_makeup(depth: f32, manual: f32, feedback: f32) -> f32 {
    let (dry, wet) = (1.0 - 0.5 * depth, 0.5 * depth);
    let loss = dry * dry + wet * wet;
    let share = (manual / 0.4).min(1.0) * (1.0 - feedback * feedback);
    loss.powf(-0.5 * share)
}

/// Reduces bit depth and sample rate like an early sampler: each value read at the exact tick of the slower clock
/// and each step band-limited by a two-sample polyBLEP (Välimäki and Huovilainen, IEEE SPM 2007), so the hold
/// length never jitters into hiss. One sample late, at every setting.
struct Bitcrusher {
    step: f32,
    ratio: f32,
    /// Half the band-limiting residual's height per unit step: 0.5 is the full polyBLEP.
    smooth: f32,
    acc: f32,
    held: [f32; 2],
    /// The last input, to read between, and the output being finished (it takes the first half of the next step).
    last: [f32; 2],
    out: [f32; 2],
    primed: bool,
}

impl Default for Bitcrusher {
    fn default() -> Self {
        Self {
            step: 0.0,
            ratio: 1.0,
            smooth: 0.0,
            acc: 0.0,
            held: [0.0; 2],
            last: [0.0; 2],
            out: [0.0; 2],
            primed: false,
        }
    }
}

impl Bitcrusher {
    fn prepare(&mut self, p: &[f32; KNOBS]) {
        // Bit depth: 2..16 bits. Downsampling: 1 keeps every sample, 0 keeps one in 50.
        let bits = 2.0 + 14.0 * p[0];
        self.step = 2.0 / 2f32.powf(bits);
        self.ratio = 0.02 + 0.98 * p[1] * p[1];
        // Band-limiting smooths a step over two samples, which at the full rate (a step every sample) would dull the
        // top: it comes in as the rate halves.
        self.smooth = (1.0 - self.ratio).min(0.5);
    }

    #[inline]
    fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        if !self.primed {
            // Starts on the sound, not on a sample of silence.
            self.primed = true;
            self.held = x.map(|v| (v / self.step).round() * self.step);
            self.out = self.held;
            self.last = x;
        }
        self.acc += self.ratio;
        let mut next = self.held;
        if self.acc >= 1.0 {
            self.acc -= 1.0;
            // How far past the tick this sample is, 0..1 of a sample.
            let d = (self.acc / self.ratio).min(1.0);
            for c in 0..2 {
                let v = x[c] + (self.last[c] - x[c]) * d;
                let v = (v / self.step).round() * self.step;
                let h = v - self.held[c];
                self.held[c] = v;
                // The step's two halves of the band-limiting residual, before and after the tick.
                self.out[c] += self.smooth * h * d * d;
                next[c] = v - self.smooth * h * (1.0 - d) * (1.0 - d);
            }
        }
        self.last = x;
        std::mem::replace(&mut self.out, next)
    }
}

const PHASER_MAX_STAGES: usize = 12;
/// Frames between updates of the phaser's sweep.
const PHASER_UPDATE: u32 = 16;
/// Per-sample step of the crossfade when the phaser's stage count changes:
/// about 10 ms at 48 kHz.
const PHASER_STAGE_FADE: f32 = 1.0 / 480.0;

/// A chain of swept first-order allpasses mixed with the input.
#[derive(Default)]
struct Phaser {
    phase: f32,
    step: f32,
    /// The stage count in use, and the one it is crossfading from (the
    /// chain is serial, so both outputs come from one pass).
    stages: usize,
    old_stages: usize,
    /// How far the crossfade from `old_stages` has got, 0..1.
    fade: f32,
    /// Depth and feedback, gliding towards `targets`.
    depth: f32,
    feedback: f32,
    targets: [f32; 2],
    /// The sweep has locked to the beat since the reset.
    locked: bool,
    sample_rate: f32,
    coef: [f32; 2],
    /// Per-sample ramp of `coef` to the next update; NaN until the first.
    coef_step: [f32; 2],
    state: [[f32; PHASER_MAX_STAGES]; 2],
    last: [f32; 2],
    countdown: u32,
}

impl Phaser {
    fn prepare(&mut self, p: &[f32; KNOBS], ctx: Ctx) {
        // Speed: one sweep every 32 beats down to every half beat, in time
        // with the track and starting on a beat of it. Stages: 2..12.
        let cycle = beats(1.0 - p[0], -1, 5);
        self.step = 1.0 / (cycle * ctx.beat_seconds * ctx.sample_rate);
        let mut unlocked = !self.locked;
        lock_to_beat(&mut self.phase, &mut self.step, &mut unlocked, ctx.beat, cycle);
        self.locked = !unlocked;
        if ctx.beat.is_some() {
            // A new phase takes effect at once, not at the next update.
            self.countdown = 0;
        }
        self.targets = [p[1], 0.9 * p[2]];
        let stages = 2 + 2 * (p[3] * 5.0).round() as usize;
        if self.stages == 0 {
            // Fresh: no glides or crossfade.
            [self.depth, self.feedback] = self.targets;
            self.coef_step = [f32::NAN; 2];
            self.old_stages = stages;
            self.fade = 1.0;
        } else if stages != self.stages {
            // Added stages start silent rather than with stale state.
            let busy = self.stages.max(self.old_stages);
            for state in &mut self.state {
                for z in state.iter_mut().take(stages).skip(busy) {
                    *z = 0.0;
                }
            }
            self.old_stages = self.stages;
            self.fade = 0.0;
        }
        self.stages = stages;
        self.sample_rate = ctx.sample_rate;
    }

    #[inline]
    fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        self.phase += self.step;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        if self.countdown == 0 {
            self.countdown = PHASER_UPDATE;
            // Where the sweep will be at the next update, which the coefficients ramp to sample by sample.
            let ahead = self.phase + self.step * PHASER_UPDATE as f32;
            let (s, c) = (ahead * TAU).sin_cos();
            let fresh = self.coef_step[0].is_nan();
            for ((coef, step), lfo) in self.coef.iter_mut().zip(&mut self.coef_step).zip([s, c]) {
                // Notches sweep 150 Hz..4.5 kHz.
                let f = 150.0 * 30f32.powf((1.0 + lfo) * 0.5);
                let t = (PI * f / self.sample_rate).tan();
                let target = (t - 1.0) / (t + 1.0);
                if fresh {
                    *coef = target;
                }
                *step = (target - *coef) / PHASER_UPDATE as f32;
            }
        }
        self.countdown -= 1;
        self.coef[0] += self.coef_step[0];
        self.coef[1] += self.coef_step[1];
        glide(&mut self.depth, self.targets[0]);
        glide(&mut self.feedback, self.targets[1]);
        let fading = self.fade < 1.0;
        let n = if fading {
            self.fade = (self.fade + PHASER_STAGE_FADE).min(1.0);
            self.stages.max(self.old_stages)
        } else {
            self.stages
        };
        let mut y = [0.0; 2];
        for c in 0..2 {
            let a = self.coef[c];
            let mut v = x[c] + self.last[c] * self.feedback;
            let (mut new, mut old) = (v, v);
            for (k, z) in self.state[c][..n].iter_mut().enumerate() {
                let out = a * v + *z;
                *z = v - a * out;
                v = out;
                if k + 1 == self.stages {
                    new = v;
                }
                if k + 1 == self.old_stages {
                    old = v;
                }
            }
            let v = if fading { old + (new - old) * self.fade } else { new };
            self.last[c] = v;
            y[c] = x[c] * (1.0 - 0.5 * self.depth) + v * 0.5 * self.depth;
        }
        y
    }
}

/// Trans / gate: chops the sound in time with the beat, with a short slew
/// on each edge so it doesn't click. It opens on the beat grid's divisions
/// (or, without a grid, from the moment it is turned on).
struct Gate {
    phase: f32,
    step: f32,
    depth: f32,
    width: f32,
    /// The gain's linear ramp between open and closed, and the gain itself, that ramp smoothed by `round`.
    ramp: f32,
    gain: f32,
    slew: f32,
    round: f32,
    unlocked: bool,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            phase: 0.0,
            step: 0.0,
            depth: 0.0,
            width: 0.5,
            ramp: 1.0,
            gain: 1.0,
            slew: 1.0,
            round: 1.0,
            unlocked: true,
        }
    }
}

impl Gate {
    fn prepare(&mut self, p: &[f32; KNOBS], ctx: Ctx) {
        // Length: 1/16 to 1 beat per open-and-close.
        let cycle = beats(p[0], -4, 0);
        self.step = 1.0 / (cycle * ctx.beat_seconds * ctx.sample_rate);
        lock_to_beat(&mut self.phase, &mut self.step, &mut self.unlocked, ctx.beat, cycle);
        self.depth = p[1];
        self.width = 0.1 + 0.8 * p[2];
        // Each edge takes about 2 ms, its corners rounded over about half a millisecond.
        self.slew = 1.0 / (0.0015 * ctx.sample_rate);
        self.round = 1.0 - (-1.0 / (0.0004 * ctx.sample_rate)).exp();
    }

    #[inline]
    fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        self.phase += self.step;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let target = if self.phase < self.width { 1.0 } else { 1.0 - self.depth };
        self.ramp += (target - self.ramp).clamp(-self.slew, self.slew);
        // A one-pole after the ramp rounds its corners, which otherwise tick on a held tone.
        self.gain += (self.ramp - self.gain) * self.round;
        [x[0] * self.gain, x[1] * self.gain]
    }
}

/// Beat roll: repeats a slice of 1/16 to 1 beat, each repeat faded in and out over 3 ms so the seams
/// don't click. With a beat grid it starts recording on the next division of the grid (the slice, or
/// a quarter beat for longer slices), so the roll lands on the music's beat; without one, at once.
struct Roll {
    len: usize,
    recorded: usize,
    slice: usize,
    pos: usize,
    fade: f32,
    /// Frames to play live before recording starts, and whether that wait
    /// has been worked out since the reset.
    wait: usize,
    waiting_set: bool,
    /// Rev Roll: plays the slice backwards.
    reverse: bool,
}

impl Roll {
    fn new(len: usize) -> Self {
        Self { len, recorded: 0, slice: 1, pos: 0, fade: 1.0, wait: 0, waiting_set: false, reverse: false }
    }

    fn reset(&mut self) {
        self.recorded = 0;
        self.pos = 0;
        self.wait = 0;
        self.waiting_set = false;
    }

    fn prepare(&mut self, p: &[f32; KNOBS], ctx: Ctx) {
        // Rate: 0 rolls whole beats, 1 rolls 1/16 beats.
        let b = beats(1.0 - p[0], -4, 0);
        self.slice = ((b * ctx.beat_seconds * ctx.sample_rate) as usize).clamp(64, self.len - 1);
        self.fade = 0.003 * ctx.sample_rate;
        if !self.waiting_set {
            self.waiting_set = true;
            if let Some(beat) = ctx.beat {
                let grid = b.min(0.25) as f64;
                let to_next = (grid - beat.rem_euclid(grid)) % grid;
                self.wait = (to_next as f32 * ctx.beat_seconds * ctx.sample_rate) as usize;
            }
        }
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        if self.wait > 0 {
            self.wait -= 1;
            return x;
        }
        let (l, r) = mem[..2 * self.len].split_at_mut(self.len);
        if self.recorded < self.len {
            l[self.recorded] = x[0];
            r[self.recorded] = x[1];
            self.recorded += 1;
        }
        // Until the first slice is in, the roll plays it live.
        if self.recorded < self.slice {
            return x;
        }
        let slice = self.slice.min(self.recorded);
        if self.pos >= slice {
            self.pos = 0;
        }
        let p = self.pos;
        self.pos += 1;
        let fade = self.fade.min(slice as f32 * 0.25);
        if !self.reverse && slice + (fade as usize) < self.len {
            // Each repeat crossfades (equal power) out of the sound that followed the slice into its start, so the
            // loop never dips to silence at a seam, and the first repeat comes straight out of the live sound.
            if p as f32 >= fade {
                return [l[p], r[p]];
            }
            // Smoothstep under the sine and cosine: no corner at either end of the fade, so a held tone doesn't tick.
            let s = p as f32 / fade;
            let (fade_in, fade_out) = (s * s * (3.0 - 2.0 * s) * std::f32::consts::FRAC_PI_2).sin_cos();
            // (On the first repeat that is the live sound itself, written just now.)
            let b = if slice + p < self.recorded { slice + p } else { slice - 1 + p };
            return [l[p] * fade_in + l[b] * fade_out, r[p] * fade_in + r[b] * fade_out];
        }
        let env = (p as f32 / fade).min((slice - p) as f32 / fade).min(1.0);
        let i = if self.reverse { slice - 1 - p } else { p };
        [l[i] * env, r[i] * env]
    }
}

/// Echo out: catches the sound for a few beats and lets the echoes ring out
/// while the original fades away, for ending a track or a hard cut.
struct EchoOut {
    echo: Echo,
    /// Samples since it was turned on, and how long it listens for.
    t: f32,
    capture: f32,
}

impl EchoOut {
    fn new(sample_rate: f32) -> Self {
        Self { echo: Echo::new(sample_rate), t: 0.0, capture: 1.0 }
    }

    fn reset(&mut self, mem: &mut [f32]) {
        self.echo.reset(mem);
        self.t = 0.0;
    }

    fn prepare(&mut self, p: &[f32; KNOBS], ctx: Ctx) {
        // Time: 1/4 to 1 beat. Length: the original fades out over 1/2 to 4 beats.
        self.echo.set_time(beats(p[0], -2, 0), ctx);
        self.echo.feedback_target = 0.5 + 0.45 * p[1];
        self.echo.pingpong_target = 0.3;
        self.echo.send_target = 1.0 - (self.t / self.capture).min(1.0);
        self.echo.settle();
        self.capture = beats(p[2], -1, 2) * ctx.beat_seconds * ctx.sample_rate;
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        let left = 1.0 - (self.t / self.capture).min(1.0);
        self.t += 1.0;
        // The fade is smooth already: no glide on top.
        self.echo.send = left;
        self.echo.send_target = left;
        let y = self.echo.process(mem, x);
        // The echo's output carries the dry signal: take away what has faded.
        [y[0] - x[0] * (1.0 - left), y[1] - x[1] * (1.0 - left)]
    }
}

/// Vinyl brake: slows the sound to a stop over 1 to 8 beats, pitch falling
/// with it, by playing back what it records at a falling speed.
struct Brake {
    len: usize,
    write: usize,
    /// How far behind the newest sample the playback has fallen.
    lag: f32,
    speed: f32,
    decel: f32,
}

impl Brake {
    fn new(len: usize) -> Self {
        Self { len, write: 0, lag: 0.0, speed: 1.0, decel: 0.0 }
    }

    fn reset(&mut self, mem: &mut [f32]) {
        mem[..2 * self.len].fill(0.0);
        self.write = 0;
        self.lag = 0.0;
        self.speed = 1.0;
    }

    fn prepare(&mut self, p: &[f32; KNOBS], ctx: Ctx) {
        // Playback falls behind by half the stop time, which the buffer
        // (2 s) has to hold.
        let seconds = (beats(p[0], 0, 3) * ctx.beat_seconds).min(2.0 * ECHO_MAX_SECONDS - 0.2);
        self.decel = 1.0 / (seconds * ctx.sample_rate);
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        let (l, r) = mem[..2 * self.len].split_at_mut(self.len);
        l[self.write] = x[0];
        r[self.write] = x[1];
        self.write += 1;
        if self.write == self.len {
            self.write = 0;
        }
        if self.speed <= 0.0 {
            return [0.0; 2];
        }
        let delay = (1.0 + self.lag).min((self.len - 2) as f32);
        // Fade the last moment so the stop doesn't click.
        let g = (self.speed * 20.0).min(1.0);
        let y = [tap(l, self.write, delay) * g, tap(r, self.write, delay) * g];
        self.lag += 1.0 - self.speed;
        self.speed -= self.decel;
        y
    }
}

/// Noise sweep for build-ups: band-passed noise over the music, its level
/// and pitch rising together on the meta knob.
#[derive(Default)]
struct Noise {
    seed: u32,
    level: f32,
    gain: f32,
    filter: Svf,
}

impl Noise {
    fn reset(&mut self) {
        self.filter = Svf::default();
        self.gain = 0.0;
        if self.seed == 0 {
            self.seed = 0x2545_f491;
        }
    }

    fn prepare(&mut self, p: &[f32; KNOBS], ctx: Ctx) {
        self.level = 0.3 * p[0];
        // Sweep: the noise band from 300 Hz to 12 kHz. Resonance narrows it.
        self.filter.set(ctx.sample_rate, 300.0 * 40f32.powf(p[1]), 0.6 + 4.0 * p[2]);
    }

    #[inline]
    fn next(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    #[inline]
    fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        self.gain += (self.level - self.gain) * 0.002;
        let n = [self.next(), self.next()];
        let band = self.filter.process(n)[1];
        // The band-pass output peaks at 1/k; scale it back to the noise level.
        let k = self.filter.k;
        [x[0] + band[0] * k * self.gain, x[1] + band[1] * k * self.gain]
    }
}

/// Spiral: an echo whose repeats come faster and faster, so the tail climbs
/// in pitch, after Pioneer's effect of that name.
struct Spiral {
    echo: Echo,
    /// Allpasses in the loop, so each pass blurs into the last as Pioneer's reverberant spiral does.
    smear: [[Allpass; 2]; 2],
    /// The echo time it starts from, in samples, and samples since it was turned on.
    base: f32,
    t: f32,
    /// Samples for the echo time to halve.
    halving: f32,
}

impl Spiral {
    fn new(sample_rate: f32) -> Self {
        let ms = sample_rate / 1000.0;
        let smear = SPIRAL_SMEAR_MS.map(|side| side.map(|d| Allpass::new((d * ms) as usize)));
        Self { echo: Echo { bends: true, ..Echo::new(sample_rate) }, smear, base: 1.0, t: 0.0, halving: 1.0 }
    }

    fn reset(&mut self, mem: &mut [f32]) {
        self.echo.reset(mem);
        self.smear.iter_mut().flatten().for_each(Allpass::clear);
        self.t = 0.0;
    }

    fn prepare(&mut self, p: &[f32; KNOBS], ctx: Ctx) {
        // Time: 1/4 to 1 beat to start from; it halves every 4 beats.
        self.echo.set_time(beats(p[0], -2, 0), ctx);
        self.base = self.echo.target;
        self.echo.feedback_target = 0.4 + 0.5 * p[1];
        self.echo.pingpong_target = 0.5;
        self.echo.send_target = p[2];
        self.echo.settle();
        self.halving = 4.0 * ctx.beat_seconds * ctx.sample_rate;
    }

    #[inline]
    fn process(&mut self, mem: &mut [f32], x: [f32; 2]) -> [f32; 2] {
        // Down to an eighth of the starting time, then it holds there.
        self.echo.target = (self.base * (-self.t / self.halving).exp2()).max(self.base / 8.0);
        self.t += 1.0;
        let smear = &mut self.smear;
        self.echo.process_with(mem, x, |v| {
            let mut y = v;
            for (c, side) in smear.iter_mut().enumerate() {
                for a in side {
                    y[c] = a.process(y[c], 0.5);
                }
            }
            y
        })
    }
}

/// The spiral's loop allpasses per side, in ms: 5 to 9 ms, a blur rather than a flam.
const SPIRAL_SMEAR_MS: [[f32; 2]; 2] = [[4.7, 7.9], [5.3, 8.6]];

/// The longest of those, in samples, with room for 96 kHz.
const SMEAR_MAX: usize = 1024;

/// A Schroeder allpass on its own small line.
struct Allpass {
    buf: [f32; SMEAR_MAX],
    len: usize,
    pos: usize,
}

impl Allpass {
    fn new(len: usize) -> Self {
        Self { buf: [0.0; SMEAR_MAX], len: len.clamp(1, SMEAR_MAX), pos: 0 }
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
        self.pos = 0;
    }

    #[inline]
    fn process(&mut self, x: f32, g: f32) -> f32 {
        let d = self.buf[self.pos];
        let v = x - g * d;
        self.buf[self.pos] = if v.abs() < 1e-20 { 0.0 } else { v };
        self.pos += 1;
        if self.pos == self.len {
            self.pos = 0;
        }
        d + g * v
    }
}

/// The Color FX each deck's filter knob can play, Pioneer-style, as `[QuickEffectRack1_[ChannelN]],loaded_chain_preset`
/// values 1 and up (0 is none: the knob does nothing). Each deck picks its own from the menu beside
/// its filter knob; the DDJ-FLX4's SHIFT + SMART CFX steps both decks.
pub const COLOR_FX: [&str; 5] = ["Filter", "Space", "Dub Echo", "Noise", "Crush"];

/// The Color FX of a `loaded_chain_preset` value ("" for none).
pub fn color_fx_name(preset: f64) -> &'static str {
    let i = preset.round();
    if i >= 1.0 && i <= COLOR_FX.len() as f64 { COLOR_FX[i as usize - 1] } else { "" }
}

/// How long a Space or Dub Echo tail rings on once the knob is back in the
/// middle, in seconds, before the deck stops running it.
const COLOR_TAIL_SECONDS: f32 = 6.0;

/// A deck's Color FX: one bipolar knob, off in the middle. Filter sweeps a low-pass to the left and a high-pass to the
/// right; Space and Dub Echo send the sound, filtered the same way but more gently, into a reverb or a tempo-synced
/// echo, more the further the knob turns; Noise adds filtered white noise; Crush lowers the bit depth and sample rate.
pub(crate) struct ColorFx {
    preset: usize,
    sweep: sweep::ColorFilter,
    inst: Instance,
    /// How far the knob is from the middle, 0..1, and how much of the effect
    /// (as opposed to plain filtering) is heard, gliding.
    amount: f32,
    wet: f32,
    /// Samples left of a ringing tail after the knob came back.
    tail: f32,
    sample_rate: f32,
}

impl ColorFx {
    pub(crate) fn new(sample_rate: f64) -> Self {
        let mut fx = Self {
            preset: 1,
            sweep: sweep::ColorFilter::new(sample_rate),
            inst: Instance::with_memory(sample_rate as f32),
            amount: 0.0,
            wet: 0.0,
            tail: 0.0,
            sample_rate: sample_rate as f32,
        };
        fx.load(1);
        fx
    }

    fn load(&mut self, preset: usize) {
        self.preset = preset;
        self.inst.kind = match preset {
            2 => Some(Kind::Reverb),
            3 => Some(Kind::Echo),
            4 => Some(Kind::Noise),
            5 => Some(Kind::Bitcrusher),
            _ => None,
        };
        self.inst.reset();
        self.tail = 0.0;
        self.wet = 0.0;
    }

    /// Once per buffer: the chosen preset, the knob (0..1, 0.5 off) and the
    /// deck's beat length in seconds.
    pub(crate) fn prepare(&mut self, preset: f64, knob: f64, beat_seconds: f64) {
        let preset = preset.round().clamp(0.0, COLOR_FX.len() as f64) as usize;
        if preset != self.preset {
            self.load(preset);
        }
        let side = knob - 0.5;
        let a = (side.abs() * 2.0).min(1.0) as f32;
        self.amount = a;
        // Filter alone sweeps all the way; the others filter gently.
        let filter_knob = match preset {
            1 => knob,
            2 | 3 => 0.5 + side * 0.55,
            4 => 0.5 + side * 0.35,
            5 => 0.5 + side * 0.25,
            _ => 0.5,
        };
        self.sweep.set(filter_knob);
        if a > 0.005 {
            self.tail = COLOR_TAIL_SECONDS * self.sample_rate;
        }
        let ctx = Ctx { sample_rate: self.sample_rate, beat_seconds: beat_seconds as f32, beat: None };
        let p = match preset {
            // Decay, bandwidth, damping, send.
            2 => [0.55 + 0.4 * a, 0.7, 0.35, a],
            // Half a beat; feedback grows with the knob; send.
            3 => [beats_parameter(0.5, -4, 2), 0.55 + 0.35 * a, 0.0, a],
            // Level, band (low noise to the left, high to the right), resonance.
            4 => [a, (0.5 + side as f32).clamp(0.0, 1.0), 0.3, 0.0],
            // Bit depth, downsampling.
            5 => [1.0 - 0.75 * a, 1.0 - 0.92 * a, 0.0, 0.0],
            _ => [0.0; KNOBS],
        };
        if self.inst.kind.is_some() {
            self.inst.prepare(&wide(p), ctx);
        }
    }

    #[inline]
    pub(crate) fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        let y = self.sweep.process(x);
        let Some(kind) = self.inst.kind else {
            return y;
        };
        if self.tail <= 0.0 && self.amount == 0.0 {
            self.wet = 0.0;
            return y;
        }
        self.tail -= 1.0;
        // Crush fades in over the first stretch of the knob, so a knob a hair
        // off the middle doesn't quantize; the others scale themselves.
        let goal = match kind {
            Kind::Bitcrusher => (self.amount / 0.05).min(1.0),
            _ => 1.0,
        };
        self.wet += (goal - self.wet) * 0.002;
        if (goal - self.wet).abs() < 1e-5 {
            self.wet = goal;
        }
        let z = self.inst.process(y);
        [y[0] + (z[0] - y[0]) * self.wet, y[1] + (z[1] - y[1]) * self.wet]
    }
}

/// The 0..1 parameter that [`beats`] reads back as `wanted` beats.
fn beats_parameter(wanted: f32, lo: i32, hi: i32) -> f32 {
    (wanted.log2() - lo as f32) / (hi - lo) as f32
}

/// The effects a deck's stems can be sent into, as `[ChannelN],stem_fx` values 1 and up. One
/// per deck: the stems with their quick effect on (`[QuickEffectRack1_[ChannelN_StemM]],enabled`)
/// share it, which sounds the same as one each since both effects are linear.
pub const STEM_FX: [&str; 2] = ["Echo", "Reverb"];

/// How long a stem effect rings on once nothing is sent into it, in
/// seconds, before the deck stops running it.
const STEM_TAIL_SECONDS: f32 = 8.0;

/// The echo's time, in beats.
const STEM_ECHO_BEATS: f32 = 0.5;

/// A deck's stem effect: the stems sent to it (each at its level, with the dry stems
/// still playing in the deck) come back as the effect alone, added to the deck.
/// Muting a sent stem leaves its echo or reverb ringing on: the echo out of a vocal.
pub(crate) struct StemFx {
    preset: usize,
    inst: Instance,
    /// Samples the tail rings on once nothing is sent, and its full length.
    tail: f32,
    tail_len: f32,
    sample_rate: f32,
}

impl StemFx {
    pub(crate) fn new(sample_rate: f64) -> Self {
        let mut fx = Self {
            preset: 0,
            inst: Instance::with_memory(sample_rate as f32),
            tail: 0.0,
            tail_len: STEM_TAIL_SECONDS * sample_rate as f32,
            sample_rate: sample_rate as f32,
        };
        fx.load(1);
        fx
    }

    fn load(&mut self, preset: usize) {
        self.preset = preset;
        self.inst.kind = Some(if preset == 2 { Kind::Reverb } else { Kind::Echo });
        self.clear();
    }

    /// Silences the effect at once, tail and all (a new track).
    pub(crate) fn clear(&mut self) {
        self.inst.reset();
        self.tail = 0.0;
    }

    /// Once per buffer: the chosen effect (`stem_fx`) and the deck's beat
    /// length in seconds.
    pub(crate) fn prepare(&mut self, preset: f64, beat_seconds: f64) {
        let preset = (preset.round() as usize).clamp(1, STEM_FX.len());
        if preset != self.preset {
            self.load(preset);
        }
        let ctx = Ctx { sample_rate: self.sample_rate, beat_seconds: beat_seconds as f32, beat: None };
        let p = match preset {
            // Decay, bandwidth, damping, send: a big, slightly dark hall.
            2 => [0.8, 0.7, 0.35, 1.0],
            // Half a beat, repeats fading over a couple of bars, a little
            // ping-pong, full send.
            _ => [beats_parameter(STEM_ECHO_BEATS, -4, 2), 0.72, 0.25, 1.0],
        };
        self.inst.prepare(&wide(p), ctx);
    }

    /// How long a stem must have been sent before muting it is heard, in
    /// seconds: one echo, so the echo holds what was just played rather
    /// than starting empty when the effect and the mute come together.
    pub(crate) fn capture_seconds(&self, beat_seconds: f64) -> f64 {
        match self.preset {
            2 => 0.25,
            _ => STEM_ECHO_BEATS as f64 * beat_seconds,
        }
    }

    /// Whether the effect still has something to play.
    pub(crate) fn ringing(&self) -> bool {
        self.tail > 0.0
    }

    /// The effect alone for `x` sent in; `sending` while any stem is sent.
    #[inline]
    pub(crate) fn process(&mut self, x: [f32; 2], sending: bool) -> [f32; 2] {
        if sending {
            self.tail = self.tail_len;
        } else if self.tail <= 0.0 {
            return [0.0; 2];
        } else {
            self.tail -= 1.0;
            if self.tail <= 0.0 {
                // Rung out: start clean next time.
                self.clear();
                return [0.0; 2];
            }
        }
        let y = self.inst.process(x);
        // Fades over the last quarter of the tail, so cutting it is silent.
        let fade = (self.tail / (0.25 * self.tail_len)).min(1.0);
        [(y[0] - x[0]) * fade, (y[1] - x[1]) * fade]
    }
}

/// The effect units on their own controls, off the audio thread: a prepared mix plays its effects through the
/// very units the decks play, so what it renders is what the decks would.
pub struct Rack {
    reg: Arc<ControlRegistry>,
    rack: EffectRack,
    clock: f64,
    rate: f64,
}

impl std::fmt::Debug for Rack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rack").field("clock", &self.clock).finish_non_exhaustive()
    }
}

impl Rack {
    pub fn new(sample_rate: f64) -> Self {
        let reg = ControlRegistry::new();
        let rack = EffectRack::new(&reg, sample_rate);
        Rack { reg, rack, clock: 0.0, rate: sample_rate }
    }

    /// Sets `item` of `group`, as a hand or a lane would; false when the rack has no such control.
    pub fn set(&self, group: &str, item: &str, value: f64) -> bool {
        self.reg.get(group, item).map(|c| c.set(value)).is_some()
    }

    pub fn get(&self, group: &str, item: &str) -> Option<f64> {
        self.reg.get(group, item).map(|c| c.get())
    }

    /// Plays `buf` through the units routed to the main mix, a beat lasting `beat_seconds`.
    pub fn process(&mut self, buf: &mut [[f32; 2]], beat_seconds: f64) {
        for chunk in buf.chunks_mut(BLOCK) {
            self.rack.prepare([beat_seconds; TARGETS], self.clock);
            self.rack.process_block(MAIN, chunk);
            self.rack.finish(chunk.len());
            self.clock += chunk.len() as f64 / self.rate;
        }
    }
}

mod added;
mod extra;
mod pro;
mod sweep;
mod utility;

#[cfg(test)]
mod bench;
#[cfg(test)]
mod quality;
#[cfg(test)]
mod sound;
#[cfg(test)]
mod sound_mod;
#[cfg(test)]
mod sound_rack;
#[cfg(test)]
mod space;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_notes_follow_note_ons_offs_and_all_notes_off() {
        let on = |k| Midi::note_on(0, 0, k, 100);
        let held = held_after(0, &[on(60), on(64), Midi::note_off(0, 3, 60)]);
        assert_eq!(held, 1 << 64, "any channel's note-off ends it");
        let zero_velocity = Midi { frame: 0, data: [0x90, 64, 0] };
        assert_eq!(held_after(held, &[zero_velocity]), 0);
        let all_off = Midi { frame: 0, data: [0xb2, 123, 0] };
        assert_eq!(held_after(held | 1 << 36, &[all_off]), 0);
    }

    const SR: f32 = 48_000.0;
    const CTX: Ctx = Ctx { sample_rate: SR, beat_seconds: 0.5, beat: None };

    /// An instance of `kind` with its default parameters, fed `input` frames.
    fn run(kind: Kind, input: impl Fn(usize) -> f32, frames: usize) -> Vec<f32> {
        let mut inst = Instance::with_memory(SR);
        inst.kind = Some(kind);
        inst.reset();
        let defaults = MANIFESTS[kind as usize].defaults;
        let p = std::array::from_fn(|k| defaults.get(k).copied().unwrap_or(0.5) as f32);
        inst.prepare(&p, CTX);
        (0..frames)
            .map(|i| {
                let v = input(i);
                inst.process([v, v])[0]
            })
            .collect()
    }

    fn tone(i: usize) -> f32 {
        (TAU * 220.0 * i as f32 / SR).sin() * 0.5
    }

    /// A deck's Color FX `preset` with the knob at `knob`, fed a tone for
    /// half a second and then silence for another; returns the two halves.
    fn color(preset: f64, knob: f64) -> (Vec<f32>, Vec<f32>) {
        let mut fx = ColorFx::new(SR as f64);
        fx.prepare(preset, knob, 0.5);
        let half = SR as usize / 2;
        let a = (0..half).map(|i| fx.process([tone(i); 2])[0]).collect();
        let b = (0..half).map(|_| fx.process([0.0; 2])[0]).collect();
        (a, b)
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn color_fx_in_the_middle_leaves_the_sound_alone() {
        for preset in 0..=COLOR_FX.len() {
            let (a, b) = color(preset as f64, 0.5);
            let dry: Vec<f32> = (0..a.len()).map(tone).collect();
            let err = a.iter().zip(&dry).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
            assert!(err < 1e-6, "preset {preset} changed the sound by {err}");
            assert!(rms(&b) == 0.0, "preset {preset} made sound out of silence");
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn space_and_dub_echo_ring_on_after_the_sound_stops() {
        for preset in [2.0, 3.0] {
            for knob in [0.1, 0.9] {
                let (_, tail) = color(preset, knob);
                assert!(rms(&tail) > 0.005, "preset {preset} at {knob} left no tail");
            }
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn noise_and_crush_change_the_sound() {
        for preset in [4.0, 5.0] {
            let (a, _) = color(preset, 1.0);
            let dry: Vec<f32> = (0..a.len()).map(tone).collect();
            let diff: Vec<f32> = a.iter().zip(&dry).map(|(x, y)| x - y).collect();
            assert!(rms(&diff) > 0.01, "preset {preset} did nothing");
        }
    }

    #[test]
    fn color_fx_names() {
        assert_eq!(color_fx_name(1.0), "Filter");
        assert_eq!(color_fx_name(3.0), "Dub Echo");
        assert_eq!(color_fx_name(0.0), "");
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[cfg_attr(miri, ignore = "matches the library's floats to the bit, which Miri varies on purpose")]
    #[test]
    fn the_beat_switch_sets_each_effects_length() {
        let reg = ControlRegistry::new();
        let mut slot = SlotControls::create(&reg, 0, 0);
        let set = |k: &str, v: f64| reg.get("[EffectRack1_EffectUnit1_Effect1]", k).unwrap().set(v);
        let get = |k: &str| reg.get("[EffectRack1_EffectUnit1_Effect1]", k).unwrap().get();
        // Echo: 1/16 to 4 beats, all of them.
        set("loaded_effect", 1.0);
        slot.update();
        // A new effect starts at 1/4 beat.
        assert_eq!(get("beats"), 0.25);
        for want in [0.0625, 0.5, 4.0] {
            set("beats", want);
            slot.update();
            assert_eq!(get("beats"), want);
            assert_eq!(beats(get("parameter1") as f32, -4, 2) as f64, want);
        }
        // Flanger sweeps 1/2 beat at the shortest; the switch stops there.
        set("loaded_effect", 4.0);
        slot.update();
        set("beats", 0.125);
        slot.update();
        assert_eq!(get("beats"), 0.5);
        assert_eq!(beats(1.0 - get("parameter1") as f32, -1, 5), 0.5);
        // Reverb has no length.
        set("loaded_effect", 2.0);
        slot.update();
        assert_eq!(get("beats"), 0.0);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn sample_slots_route_to_units_as_a_bus() {
        let reg = ControlRegistry::new();
        let mut rack = EffectRack::new(&reg, SR as f64);
        let unit = |k: &str| reg.get("[EffectRack1_EffectUnit5]", k).unwrap();
        assert_eq!(rack.sampler_sends(), 0);
        unit("group_[Sampler3]_enable").set_bool(true);
        assert_eq!(rack.sampler_sends(), 0b100);
        reg.get("[EffectRack1_EffectUnit5_Effect1]", "enabled").unwrap().set_bool(true);
        rack.prepare([0.5; TARGETS], 0.0);
        assert!(rack.active[4][SAMPLERS]);
        unit("group_[Sampler3]_enable").set_bool(false);
        unit("group_[Samplers]_enable").set_bool(true);
        assert_eq!(rack.sampler_sends(), u32::MAX);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn legacy_flanger_plays_through_the_decks_pad_fx_unit() {
        let reg = ControlRegistry::new();
        let mut rack = EffectRack::new(&reg, SR as f64);
        let beats = [0.5; TARGETS];
        let unit = |k: &str| reg.get("[EffectRack1_EffectUnit7]", k).unwrap();
        let slot = |k: &str| reg.get("[EffectRack1_EffectUnit7_Effect1]", k).unwrap();
        let flanger = |k: &str| reg.get("[Flanger]", k).unwrap();
        assert!(!unit("group_[Channel2]_enable").get_bool());

        // Deck 2's flanger loads the Flanger into its Pad FX unit, on deck 2.
        reg.get("[Channel2]", "flanger").unwrap().set_bool(true);
        rack.prepare(beats, 0.0);
        rack.prepare(beats, 0.01);
        assert_eq!(slot("loaded_effect").get(), FLANGER);
        assert!(slot("enabled").get_bool());
        assert!(unit("group_[Channel2]_enable").get_bool());
        assert_eq!(slot("meta").get(), 1.0, "lfoDepth starts full");

        // The old knobs follow: depth through meta, delay to Manual, a
        // shorter period to a faster Speed.
        flanger("lfoDepth").set(0.25);
        flanger("lfoDelay").set(50.0);
        flanger("lfoPeriod").set(50_000.0);
        rack.prepare(beats, 0.02);
        assert_eq!(slot("meta").get(), 0.25);
        assert_eq!(slot("parameter3").get(), 0.0);
        assert_eq!(slot("parameter1").get(), 1.0);

        reg.get("[Channel2]", "flanger").unwrap().set_bool(false);
        rack.prepare(beats, 0.03);
        assert!(!slot("enabled").get_bool());
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_slots_level_and_delay_shape_what_it_plays() {
        let reg = ControlRegistry::new();
        let mut rack = EffectRack::new(&reg, SR as f64);
        let slot = |k: &str| reg.get("[EffectRack1_EffectUnit5_Effect1]", k).unwrap();
        let beats = [0.5; TARGETS];
        let buffer = |rack: &mut EffectRack, now: f64| {
            rack.prepare(beats, now);
            let out: Vec<f32> = (0..480).map(|i| rack.process(0, [tone(i), tone(i)], i, 480)[0]).collect();
            rack.finish(480);
            out
        };
        // Half a beat (a quarter second) plus 100 ms after it is switched on, the slot comes in.
        slot("delay_beats").set(0.5);
        slot("delay_ms").set(100.0);
        slot("enabled").set_bool(true);
        buffer(&mut rack, 1.0);
        let i = rack.index[4][0][0].unwrap() as usize;
        assert_eq!(rack.instances[i].target, 0.0, "not yet");
        buffer(&mut rack, 1.3);
        assert_eq!(rack.instances[i].target, 0.0, "still waiting");
        buffer(&mut rack, 1.36);
        assert_eq!(rack.instances[i].target, 1.0, "in after the delay");
        // At no level, once faded in, the slot's output is silent.
        slot("level").set(0.0);
        for k in 0..60 {
            buffer(&mut rack, 1.4 + f64::from(k) * 0.01);
        }
        assert!(rms(&buffer(&mut rack, 2.1)) < 1e-4, "a slot at no level plays nothing");
        slot("enabled").set_bool(false);
        buffer(&mut rack, 2.2);
        assert_eq!(rack.instances[i].target, 0.0, "off at once");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn beat_fx_taps_a_tempo_and_releases_into_its_tail() {
        let reg = ControlRegistry::new();
        let mut rack = EffectRack::new(&reg, SR as f64);
        let unit = |k: &str| reg.get("[EffectRack1_EffectUnit5]", k).unwrap();
        let slot = |k: &str| reg.get("[EffectRack1_EffectUnit5_Effect1]", k).unwrap();
        let beats = [0.5; TARGETS];
        // Routed to both decks, with Echo loaded.
        assert!(unit("group_[Channel1]_enable").get_bool());
        assert!(unit("group_[Channel2]_enable").get_bool());
        assert_eq!(slot("loaded_effect").get(), 1.0);

        // Taps half a second apart: 120 BPM; AUTO goes back to the decks.
        for i in 0..4 {
            unit("bpm_tap").set(1.0);
            rack.prepare(beats, i as f64 * 0.5);
            unit("bpm_tap").set(0.0);
            rack.prepare(beats, i as f64 * 0.5 + 0.01);
        }
        assert!((unit("bpm").get() - 120.0).abs() < 1e-6);
        unit("bpm_auto").set(1.0);
        rack.prepare(beats, 3.0);
        unit("bpm_auto").set(0.0);
        assert_eq!(unit("bpm").get(), 0.0);

        // Echo on deck 1, then released: the deck plays dry again with the
        // echoes of what came before ringing on, and later they end.
        let buffer = |rack: &mut EffectRack, input: f32, now: f64| {
            rack.prepare(beats, now);
            let out: Vec<f32> = (0..480)
                .map(|i| {
                    let v = input * tone(i);
                    rack.process(0, [v, v], i, 480)[0]
                })
                .collect();
            rack.finish(480);
            out
        };
        slot("meta").set(0.8);
        slot("enabled").set_bool(true);
        for i in 0..100 {
            buffer(&mut rack, 1.0, 4.0 + i as f64 * 0.01);
        }
        unit("release").set(1.0);
        let released = buffer(&mut rack, 0.0, 5.0);
        unit("release").set(0.0);
        assert!(!slot("enabled").get_bool(), "release turns the effect off");
        let mut later = Vec::new();
        for i in 0..50 {
            later.extend(buffer(&mut rack, 0.0, 5.01 + i as f64 * 0.01));
        }
        assert!(rms(&released) + rms(&later) > 0.01, "the echoes ring on");
        // Eight beats at 120 BPM is 4 s: well after that, silence.
        let mut end = Vec::new();
        for i in 0..500 {
            end = buffer(&mut rack, 0.0, 6.0 + i as f64 * 0.01);
        }
        assert!(rms(&end) < 1e-6, "the tail ends: {}", rms(&end));
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn switching_an_effect_fades_over_a_fixed_time_even_in_short_buffers() {
        // A 2-bit Bitcrusher turns a steady 0.3 into 0.5, so the output
        // shows how far the effect has faded in.
        let reg = ControlRegistry::new();
        let mut rack = EffectRack::new(&reg, SR as f64);
        let unit = |k: &str| reg.get("[EffectRack1_EffectUnit1]", k).unwrap();
        let slot = |s: usize, k: &str| reg.get(&format!("[EffectRack1_EffectUnit1_Effect{s}]"), k).unwrap();
        unit("group_[Channel1]_enable").set(1.0);
        unit("enabled").set(1.0);
        unit("mix").set(1.0);
        slot(1, "loaded_effect").set(5.0);
        for s in 1..=3 {
            slot(s, "enabled").set(0.0);
        }
        let beats = [0.5; TARGETS];
        // Loading sets the slot's knobs to the effect's defaults.
        rack.prepare(beats, 0.0);
        slot(1, "parameter1").set(0.0);
        slot(1, "parameter2").set(1.0);
        const FRAMES: usize = 32;
        let run = |rack: &mut EffectRack, buffers: usize| {
            let mut level = Vec::new();
            for n in 0..buffers {
                rack.prepare(beats, n as f64 * 0.001);
                let mut buf = [[0.3f32; 2]; FRAMES];
                rack.process_block(0, &mut buf);
                rack.finish(FRAMES);
                level.extend(buf.iter().map(|x| (x[0] - 0.3) / 0.2));
            }
            level
        };
        rack.prepare(beats, 0.0);
        slot(1, "enabled").set(1.0);
        let on = run(&mut rack, 20);
        let fade = (FX_FADE_SECONDS * SR) as usize;
        assert!(fade >= 128);
        // Not all the way on after one short buffer, but within the fade.
        assert!(on[FRAMES - 1] < 0.5, "{}", on[FRAMES - 1]);
        assert!((on[fade] - 1.0).abs() < 1e-3, "{}", on[fade]);
        let largest = on.windows(2).map(|w| w[1] - w[0]).fold(0.0, f32::max);
        assert!(largest <= 1.5 / fade as f32, "steps by {largest}");
        // And off again just as smoothly.
        slot(1, "enabled").set(0.0);
        let off = run(&mut rack, 20);
        assert!(off[FRAMES - 1] > 0.5, "{}", off[FRAMES - 1]);
        assert!(off[fade].abs() < 1e-3, "{}", off[fade]);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_block_at_a_time_sounds_the_same_as_frame_by_frame() {
        // Two identical racks: one run frame by frame, one a block at a time.
        let setup = || {
            let reg = ControlRegistry::new();
            let rack = EffectRack::new(&reg, SR as f64);
            for u in [1, 5] {
                let unit = format!("[EffectRack1_EffectUnit{u}]");
                reg.get(&unit, "group_[Channel1]_enable").unwrap().set(1.0);
                reg.get(&unit, "enabled").unwrap().set(1.0);
                reg.get(&unit, "mix").unwrap().set(0.7);
                for s in 1..=3 {
                    let slot = format!("[EffectRack1_EffectUnit{u}_Effect{s}]");
                    reg.get(&slot, "enabled").unwrap().set(1.0);
                }
            }
            (reg, rack)
        };
        let (reg_a, mut a) = setup();
        let (reg_b, mut b) = setup();
        let beats = [0.5; TARGETS];
        for n in 0..60 {
            // Something changes now and then: the mix, and a release.
            for reg in [&reg_a, &reg_b] {
                let unit = |k: &str| reg.get("[EffectRack1_EffectUnit1]", k).unwrap();
                unit("mix").set(0.3 + 0.01 * n as f64);
                reg.get("[EffectRack1_EffectUnit5]", "release").unwrap().set(if n == 40 { 1.0 } else { 0.0 });
            }
            let now = n as f64 * 0.01;
            a.prepare(beats, now);
            b.prepare(beats, now);
            let frames = 256 + n % 7;
            let input: Vec<[f32; 2]> = (0..frames)
                .map(|i| {
                    let v = tone(n * 300 + i);
                    [v, -0.5 * v]
                })
                .collect();
            let frame_by_frame: Vec<[f32; 2]> =
                input.iter().enumerate().map(|(f, &x)| a.process(0, x, f, frames)).collect();
            let mut block = input.clone();
            b.process_block(0, &mut block);
            assert_eq!(frame_by_frame, block, "buffer {n}");
            a.finish(frames);
            b.finish(frames);
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn brake_comes_to_a_stop() {
        // Default length: 2 beats, 1 s at 120 BPM.
        let out = run(Kind::Brake, tone, 72_000);
        assert!(rms(&out[..4_800]) > 0.3);
        assert_eq!(rms(&out[60_000..]), 0.0);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn roll_repeats_its_first_slice() {
        // A click at the start, then silence: rolled, the click comes back.
        let out = run(
            Kind::Roll,
            |i| {
                if i < 10 {
                    0.0
                } else if i < 400 {
                    0.8
                } else {
                    0.0
                }
            },
            48_000,
        );
        let late = out[24_000..].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(late > 0.5, "{late}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn echo_out_fades_the_original_and_keeps_the_tail() {
        let out = run(Kind::EchoOut, |i| if i < 24_000 { tone(i) } else { 0.0 }, 96_000);
        // Still echoing after the input stopped.
        assert!(rms(&out[30_000..40_000]) > 0.02);
        assert!(out.iter().all(|v| v.is_finite() && v.abs() < 1.5));
    }

    #[test]
    fn gate_chops_in_time() {
        let out = run(Kind::Gate, |_| 0.5, 48_000);
        let lo = out.iter().fold(1.0f32, |m, v| m.min(v.abs()));
        let hi = out.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(lo < 0.15 && hi > 0.45, "{lo} {hi}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn reverb_tail_decays_and_stays_finite() {
        let out = run(Kind::Reverb, |i| if i < 480 { tone(i) } else { 0.0 }, 5 * 48_000);
        assert!(rms(&out[4_800..9_600]) > 0.001, "a tail after the input");
        assert!(rms(&out[4 * 48_000..]) < rms(&out[4_800..9_600]), "that decays");
        assert!(out.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn the_loops_saturator_follows_tanh_and_holds_at_one() {
        for i in -40..=40 {
            let v = i as f32 / 10.0;
            let want = v.tanh().clamp(-1.0, 1.0);
            assert!((soft(v) - want).abs() < 0.03, "soft({v}) = {} against tanh's {want}", soft(v));
        }
        assert_eq!(soft(5.0), 1.0);
        assert_eq!(soft(-5.0), -1.0);
    }

    #[test]
    fn the_saturators_integral_rises_as_steeply_as_the_saturator_is_high() {
        // Its slope is `soft` everywhere, across the knee and past it, so the antialiased loop matches the plain one.
        for i in -60..=60 {
            let v = i as f32 / 10.0 + 0.05;
            let h = 1e-2;
            let slope = (soft_integral(v + h) - soft_integral(v - h)) / (2.0 * h);
            assert!((slope - soft(v)).abs() < 0.02, "slope {slope} at {v}, soft {}", soft(v));
        }
        let mut last = 2.9;
        let smooth = soft_smooth(3.1, &mut last);
        assert!((smooth - soft(3.0)).abs() < 1e-2, "across the knee: {smooth}");
    }

    /// An echo of knobs `p`, reset, prepared and with its own buffer.
    fn echo(p: [f32; KNOBS]) -> (Echo, Vec<f32>) {
        let mut e = Echo::new(SR);
        let mut mem = vec![0.0; 2 * e.len];
        e.reset(&mut mem);
        e.prepare(&p, CTX);
        (e, mem)
    }

    /// Echo knobs: time (an eighth of a beat at 1/6, a quarter at 2/6), feedback, ping-pong and send.
    const EIGHTH: f32 = 1.0 / 6.0;
    const QUARTER: f32 = 2.0 / 6.0;

    #[test]
    fn a_reset_echo_holds_no_old_repeats() {
        let (mut e, mut mem) = echo([EIGHTH, 0.8, 0.0, 1.0]);
        for i in 0..9600 {
            e.process(&mut mem, [tone(i); 2]);
        }
        e.reset(&mut mem);
        e.prepare(&[EIGHTH, 0.8, 0.0, 1.0], CTX);
        assert!((0..9600).all(|_| e.process(&mut mem, [0.0; 2]) == [0.0; 2]));
    }

    #[test]
    fn a_tempo_nudge_glides_the_echo_time_without_a_crossfade() {
        for beat in [0.501, 0.499] {
            let (mut e, mut mem) = echo([EIGHTH, 0.5, 0.0, 1.0]);
            let was = e.delay;
            e.prepare(&[EIGHTH, 0.5, 0.0, 1.0], Ctx { beat_seconds: beat, ..CTX });
            let to = e.target;
            assert!((to - was).abs() > 1.0, "a nudge of {}", to - was);
            let mut last = was;
            for i in 0..4800 {
                e.process(&mut mem, [tone(i); 2]);
                assert_eq!(e.swap_left, 0, "a nudge never crossfades");
                assert!((e.delay - last).abs() <= ECHO_GLIDE_RATE * 1.25, "a jump from {last} to {}", e.delay);
                last = e.delay;
            }
            assert!((e.delay - to).abs() < 1e-3, "glided to {} for {to}", e.delay);
        }
    }

    #[test]
    fn a_jump_in_echo_time_crossfades_there_in_45_ms() {
        let (mut e, mut mem) = echo([EIGHTH, 0.5, 0.0, 1.0]);
        let was = e.delay;
        e.prepare(&[QUARTER, 0.5, 0.0, 1.0], CTX);
        let to = e.target;
        let swap = (ECHO_SWAP_SECONDS * SR) as usize;
        for i in 0..swap / 2 {
            e.process(&mut mem, [tone(i); 2]);
        }
        assert!(e.swap_left > 0 && e.delay == was, "halfway it still crossfades from {was}");
        for i in 0..swap {
            e.process(&mut mem, [tone(i); 2]);
        }
        assert_eq!((e.swap_left, e.delay), (0, to), "it lands on the new time");
    }

    #[test]
    #[cfg_attr(miri, ignore = "matches the library's floats to the bit, which Miri varies on purpose")]
    fn a_crossfade_moves_from_the_old_read_to_the_new_at_equal_power() {
        // One line holding ones where the old time reads it and zeros where the new one does, one the other way
        // round: what each reads is the old and the new read's gain.
        let start = || {
            let (mut e, _) = echo([EIGHTH, 0.5, 0.0, 1.0]);
            e.prepare(&[QUARTER, 0.5, 0.0, 1.0], CTX);
            e.steer();
            e
        };
        // Each channel reads `old` in one and `new` in the other, so both carry both gains.
        let (mut a, mut b) = (start(), start());
        let edge = a.len - ((a.delay + a.next) / 2.0) as usize;
        let old: Vec<f32> = (0..a.len).map(|i| if i >= edge { 1.0 } else { 0.0 }).collect();
        let new: Vec<f32> = old.iter().map(|v| 1.0 - v).collect();
        let (mut was_old, mut was_new) = (1.0, 0.0);
        for k in 0..a.swap_len {
            let [o, n] = a.read(&old, &new);
            assert_eq!(b.read(&new, &old), [n, o], "the right channel fades as the left at {k}");
            assert!((o * o + n * n - 1.0).abs() < 1e-3, "power {} at {k}", o * o + n * n);
            assert!(o <= was_old && n >= was_new, "old {o} and new {n} at {k}");
            (was_old, was_new) = (o, n);
        }
        assert!(was_old < 0.05 && was_new > 0.99);
        assert_eq!((a.read(&old, &new), b.read(&new, &old)), ([0.0, 1.0], [1.0, 0.0]), "then the new read alone");
    }

    #[test]
    fn a_bending_echo_glides_to_half_its_time_by_a_small_share_each_sample() {
        let (mut e, _) = echo([QUARTER, 0.5, 0.0, 1.0]);
        e.bends = true;
        let was = e.delay;
        e.target = was / 2.0;
        let mut last = was;
        for _ in 0..20_000 {
            e.steer();
            let step = last - e.delay;
            assert!((step - (last - e.target) * 0.0005).abs() < 1e-3, "a step of {step} from {last}");
            last = e.delay;
        }
        assert!((e.delay - e.target).abs() < was * 1e-4, "it reaches {} for {}", e.delay, e.target);
    }

    #[test]
    fn turning_the_feedback_glides_it_without_a_zip() {
        let (mut e, mut mem) = echo([EIGHTH, 0.2, 0.0, 1.0]);
        let was = e.feedback;
        e.prepare(&[EIGHTH, 0.8, 0.0, 1.0], CTX);
        e.process(&mut mem, [0.0; 2]);
        assert!(e.feedback > was && e.feedback < was + 0.01, "a small step: {was} to {}", e.feedback);
        for _ in 0..SR as usize {
            e.process(&mut mem, [0.0; 2]);
        }
        assert!((e.feedback - 0.72).abs() < 1e-3, "{}", e.feedback);
    }

    /// The repeats of `x` (a click on frame 0) through an unshaped echo at full ping-pong, summed over each pass.
    fn ping_pong_passes(x: [f32; 2]) -> Vec<[f32; 2]> {
        let mut e = Echo { shaped: false, ..Echo::new(SR) };
        let mut mem = vec![0.0; 2 * e.len];
        e.reset(&mut mem);
        e.prepare(&[EIGHTH, 0.5, 1.0, 1.0], CTX);
        let d = e.delay as usize;
        let y: Vec<[f32; 2]> = (0..4 * d).map(|i| e.process(&mut mem, if i == 0 { x } else { [0.0; 2] })).collect();
        (1..4)
            .map(|k| {
                let near = &y[k * d - 4..k * d + 4];
                [near.iter().map(|f| f[0]).sum(), near.iter().map(|f| f[1]).sum()]
            })
            .collect()
    }

    #[test]
    #[cfg_attr(miri, ignore = "matches the library's floats to the bit, which Miri varies on purpose")]
    fn ping_pong_starts_the_middle_on_the_left_and_bounces_it_side_to_side() {
        let near = |got: [f32; 2], want: [f32; 2]| (got[0] - want[0]).abs() < 2e-3 && (got[1] - want[1]).abs() < 2e-3;
        let passes = ping_pong_passes([0.1, 0.1]);
        let fb = 0.5 * 0.9;
        for (k, want) in [[0.1, 0.0], [0.0, 0.1 * fb], [0.1 * fb * fb, 0.0]].into_iter().enumerate() {
            assert!(near(passes[k], want), "pass {k}: {:?}, not {want:?}", passes[k]);
        }
        // What is on one side only starts as its middle on the left and its side on the right.
        let left = ping_pong_passes([0.1, 0.0]);
        assert!(near(left[0], [0.05, -0.05]), "{:?}", left[0]);
    }

    #[test]
    fn the_repeats_lose_their_deepest_bass() {
        let repeat = |hz: f32| {
            let (mut e, mut mem) = echo([EIGHTH, 0.0, 0.0, 1.0]);
            let x = |i: usize| 0.3 * (TAU * hz * i as f32 / SR).sin();
            let wet: Vec<f32> = (0..SR as usize / 2).map(|i| e.process(&mut mem, [x(i); 2])[0] - x(i)).collect();
            rms(&wet[SR as usize / 4..])
        };
        let (bass, mids) = (repeat(40.0), repeat(1000.0));
        assert!(mids > 0.15 && bass < mids * 0.5, "40 Hz repeats at {bass}, 1 kHz at {mids}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_fading_echo_tail_turns_to_silence_not_subnormal_numbers() {
        let (mut e, mut mem) = echo([0.0, 0.5, 0.0, 1.0]);
        for i in 0..4800 {
            e.process(&mut mem, [tone(i); 2]);
        }
        for k in 0..12 {
            for _ in 0..SR as usize / 2 {
                e.process(&mut mem, [0.0; 2]);
            }
            let tiny = mem.iter().filter(|v| **v != 0.0 && v.abs() < 1e-20).count();
            assert_eq!(tiny, 0, "{tiny} tiny values in the line after {} s", (k + 1) as f32 / 2.0);
        }
    }

    #[test]
    fn a_reset_flanger_holds_nothing_of_before() {
        let mut f = Flanger::new(SR);
        let mut mem = vec![0.0; 2 * f.len];
        f.reset(&mut mem);
        f.prepare(&[0.5, 1.0, 0.5, 0.5], CTX);
        for i in 0..4800 {
            f.process(&mut mem, [tone(i); 2]);
        }
        f.reset(&mut mem);
        assert!((0..4800).all(|_| f.process(&mut mem, [0.0; 2]) == [0.0; 2]));
    }

    #[test]
    fn switched_on_a_flanger_plays_dry_until_its_line_holds_the_music() {
        // Manual at full: 8 ms in the middle of the sweep, 1.9 times that at its deepest.
        let mut f = Flanger::new(SR);
        let mut mem = vec![0.0; 2 * f.len];
        f.reset(&mut mem);
        f.prepare(&[0.5, 1.0, 1.0, 0.0], CTX);
        let deepest = (0.008 * SR * 1.9) as usize;
        for i in 0..deepest {
            let x = [tone(i); 2];
            assert_eq!(f.process(&mut mem, x), x, "dry at {i}");
        }
        for i in deepest..deepest + (0.012 * SR) as usize {
            f.process(&mut mem, [tone(i); 2]);
        }
        assert_eq!(f.warm, 1.0, "the copy fully in 10 ms later");
    }

    #[test]
    fn a_bass_tone_passes_a_flanger_at_full_depth_whole() {
        let mut f = Flanger::new(SR);
        let mut mem = vec![0.0; 2 * f.len];
        f.reset(&mut mem);
        f.prepare(&[0.5, 1.0, 0.0, 0.0], CTX);
        let x = |i: usize| 0.3 * (TAU * 50.0 * i as f32 / SR).sin();
        let (dry, out): (Vec<f32>, Vec<f32>) =
            (0..SR as usize / 2).map(|i| (x(i), f.process(&mut mem, [x(i); 2])[0])).unzip();
        let ratio = rms(&out[SR as usize / 4..]) / rms(&dry[SR as usize / 4..]);
        assert!(ratio > 0.9, "a 50 Hz tone came out at {ratio}");
    }

    #[test]
    fn a_released_tail_plays_at_the_slots_level() {
        let tail_at = |level: f32| {
            let mut inst = Instance::with_memory(SR);
            inst.kind = Some(Kind::Echo);
            inst.reset();
            let mut p = [0.0; MAX_PARAMETERS];
            p[..4].copy_from_slice(&[EIGHTH, 0.5, 0.0, 1.0]);
            inst.prepare(&p, CTX);
            for i in 0..4800 {
                inst.process([tone(i); 2]);
            }
            inst.level = (level, level);
            (inst.release, inst.release_len) = (SR, SR);
            (0..4800).map(|_| inst.tail()[0]).collect::<Vec<f32>>()
        };
        let (full, half) = (rms(&tail_at(1.0)), rms(&tail_at(0.5)));
        assert!(full > 0.01 && (half / full - 0.5).abs() < 1e-3, "{full} at full level, {half} at half");
    }

    /// The Beat FX unit's Echo on deck 1 with long repeats: its slot control `k`, and a buffer of the rack.
    fn trail_rack() -> (std::sync::Arc<ControlRegistry>, EffectRack) {
        let reg = ControlRegistry::new();
        let rack = EffectRack::new(&reg, SR as f64);
        let slot = |k: &str| reg.get("[EffectRack1_EffectUnit5_Effect1]", k).unwrap();
        slot("parameter1").set(0.5);
        slot("parameter2").set(1.0);
        (reg, rack)
    }

    fn trail_buffer(rack: &mut EffectRack, input: f32, now: f64) -> Vec<f32> {
        rack.prepare([0.5; TARGETS], now);
        let out = (0..480).map(|i| rack.process(0, [input * tone(i); 2], i, 480)[0]).collect();
        rack.finish(480);
        out
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_switched_off_echo_rings_on_for_eight_beats() {
        let (reg, mut rack) = trail_rack();
        let slot = |k: &str| reg.get("[EffectRack1_EffectUnit5_Effect1]", k).unwrap();
        slot("enabled").set_bool(true);
        let mut now = 1.0;
        for _ in 0..100 {
            trail_buffer(&mut rack, 1.0, now);
            now += 0.01;
        }
        slot("enabled").set_bool(false);
        let tail: Vec<Vec<f32>> = (0..500)
            .map(|_| {
                now += 0.01;
                trail_buffer(&mut rack, 0.0, now)
            })
            .collect();
        // Eight beats at 120 BPM: 4 s, its last second fading.
        let late = tail[150..250].concat();
        assert!(rms(&late) > 1e-3, "still ringing 2 s on: {}", rms(&late));
        assert_eq!(rms(&tail[420..].concat()), 0.0, "gone after 4 s");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn an_echo_back_on_while_it_rings_carries_on_from_its_tail() {
        let (reg, mut rack) = trail_rack();
        let slot = |k: &str| reg.get("[EffectRack1_EffectUnit5_Effect1]", k).unwrap();
        slot("enabled").set_bool(true);
        let mut now = 1.0;
        for _ in 0..100 {
            trail_buffer(&mut rack, 1.0, now);
            now += 0.01;
        }
        slot("enabled").set_bool(false);
        for _ in 0..30 {
            now += 0.01;
            trail_buffer(&mut rack, 0.0, now);
        }
        slot("enabled").set_bool(true);
        let back: Vec<f32> = (0..25)
            .flat_map(|_| {
                now += 0.01;
                trail_buffer(&mut rack, 0.0, now)
            })
            .collect();
        assert!(rms(&back) > 1e-2, "the repeats of before go on: {}", rms(&back));
    }
}
