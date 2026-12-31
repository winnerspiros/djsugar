//! Insert effects, a file per group: equalizers, dynamics, distortion, filters, echoes, reverbs, modulation and the
//! stereo picture. Each sizes its memory when built and then runs without allocating.

mod about;
mod backwards;
mod blur;
mod carve;
mod chain;
mod convolve;
mod dehum;
mod delay;
mod double;
mod drive;
mod drums;
mod dynamics;
mod eq;
mod filter;
mod formant;
mod formula;
mod frames;
mod grain;
mod harmony;
mod heat;
mod hush;
mod imager;
mod kit;
mod linear;
mod looper;
mod lows;
mod lush;
mod master;
mod modulation;
mod opto;
mod pitch;
mod presets;
mod pump;
mod rhythm;
mod rider;
mod rig;
mod rise;
mod sift;
mod smear;
mod space;
mod stereo;
mod strip;
mod sweep;
mod tame;
#[cfg(test)]
mod testkit;
mod throw;
mod tilt;
mod vinyl;
mod vocoder;
mod voice;
mod warp;

use serde::{Deserialize, Serialize};

pub use backwards::*;
pub use blur::*;
pub use carve::*;
pub use convolve::*;
pub use dehum::*;
pub use delay::*;
pub use double::*;
pub use drive::*;
pub use drums::*;
pub use dynamics::*;
use eq::HEARS;
pub use eq::*;
pub use filter::*;
pub use formant::*;
pub use formula::*;
pub use grain::*;
pub use harmony::*;
pub use heat::*;
pub use hush::*;
pub use imager::*;
pub use linear::*;
pub use looper::*;
pub use lows::*;
pub use lush::*;
pub use master::*;
pub use modulation::*;
pub use opto::*;
pub use pitch::*;
pub use presets::Preset;
pub use pump::*;
pub use rhythm::*;
pub use rider::*;
pub use rig::*;
pub use rise::*;
pub use sift::*;
pub use smear::*;
pub use space::*;
pub use stereo::*;
pub use strip::*;
pub use sweep::*;
pub use tame::*;
pub use throw::*;
pub use tilt::*;
pub use vinyl::*;
pub use vocoder::*;
pub use voice::*;
pub use warp::*;

use crate::param::{Desc, desc};
use crate::sample::Sample;

/// Where the music is, for effects that follow the beat.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transport {
    pub bpm: f64,
    pub beat: f64,
    pub playing: bool,
}

/// One block: the strip's audio in place, and the sidechain's when the insert has one.
#[derive(Debug)]
pub struct Block<'a> {
    pub left: &'a mut [f32],
    pub right: &'a mut [f32],
    pub key: Option<(&'a [f32], &'a [f32])>,
    pub transport: Transport,
}

/// The most frames [`Effect::process`] is given at a time.
pub const MOST: usize = crate::mixer::SUB;

pub trait Effect: Send + std::fmt::Debug {
    fn set(&mut self, index: usize, value: f32);

    /// Called once the knobs are first set, off the audio thread: the time for slow work.
    fn prepare(&mut self) {}

    /// Runs up to [`MOST`] frames in place.
    fn process(&mut self, block: Block<'_>);

    fn reset(&mut self) {}

    /// The frames the whole sound comes out late by, the same for as long as the effect lives.
    fn latency(&self) -> usize {
        0
    }

    /// The frames it may sound on for, or be silent before an echo returns, once its input stops; `usize::MAX` for
    /// one that makes sound from nothing.
    fn tail(&self) -> usize {
        48_000
    }

    /// What the last block was turned down by, in dB (0 or less), for the meters.
    fn reduction(&self) -> f32 {
        0.0
    }

    /// Whether it has let go of what it heard before the silence. Put to sleep earlier, it would wake up with the sound
    /// turned down by a hit long gone.
    fn settled(&self) -> bool {
        self.reduction() > -0.01
    }

    /// The note heard in the last block, in MIDI keys with cents as the fraction; 0 for none.
    fn pitch(&self) -> f32 {
        0.0
    }
}

/// The shelves the effect picker sorts effects onto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Eq,
    Dynamics,
    Drive,
    Filter,
    Delay,
    Reverb,
    Modulation,
    Stereo,
    Pitch,
    Beat,
    /// Several effects in one slot, for one kind of sound.
    Chain,
}

impl Group {
    pub fn name(self) -> &'static str {
        match self {
            Group::Eq => "EQ",
            Group::Dynamics => "Dynamics",
            Group::Drive => "Drive",
            Group::Filter => "Filter",
            Group::Delay => "Delay",
            Group::Reverb => "Reverb",
            Group::Modulation => "Modulation",
            Group::Stereo => "Stereo",
            Group::Pitch => "Pitch",
            Group::Beat => "Beat",
            Group::Chain => "All in one",
        }
    }
}

/// Every built-in effect in one table: its kind, short name, shelf, knobs and what runs it.
macro_rules! effects {
    ($($kind:ident $name:literal $group:ident $params:ident $fx:ident;)*) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        pub enum EffectKind {
            $($kind,)*
            /// An outside plugin (desktop only; elsewhere it passes the sound through).
            Plugin(PluginRef),
        }

        impl EffectKind {
            /// Every built-in effect; new ones only join at the end, so a place in this list can be kept.
            pub const ALL: &'static [EffectKind] = &[$(EffectKind::$kind),*];

            /// A short name for a slot.
            pub fn name(&self) -> &'static str {
                match self {
                    $(EffectKind::$kind => $name,)*
                    EffectKind::Plugin(_) => "Plugin",
                }
            }

            /// The shelf it is on; none for a plugin.
            pub fn group(&self) -> Option<Group> {
                match self {
                    $(EffectKind::$kind => Some(Group::$group),)*
                    EffectKind::Plugin(_) => None,
                }
            }

            fn descs(&self) -> &'static [Desc] {
                match self {
                    $(EffectKind::$kind => &$params,)*
                    EffectKind::Plugin(p) => &PLUGIN_KNOBS[..p.knobs.len().min(16)],
                }
            }

            fn start(&self, rate: f32) -> Option<Box<dyn Effect>> {
                Some(match self {
                    $(EffectKind::$kind => Box::new($fx::new(rate)),)*
                    EffectKind::Plugin(_) => return None,
                })
            }
        }

        /// The most knobs a built-in effect has; the app keeps 32 for each.
        pub const MAX_KNOBS: usize = {
            let mut most = 0;
            $(if $params.len() > most {
                most = $params.len();
            })*
            most
        };
    };
}

effects! {
    Distortion "Drive" Drive DRIVE_PARAMS Distortion;
    Filter "Filter" Filter FILTER_PARAMS Filter;
    Delay "Delay" Delay DELAY_PARAMS Delay;
    Reverb "Reverb" Reverb REVERB_PARAMS Reverb;
    Chorus "Chorus" Modulation CHORUS_PARAMS Chorus;
    Compressor "Comp" Dynamics COMP_PARAMS Compressor;
    Phaser "Phaser" Modulation PHASER_PARAMS Phaser;
    Flanger "Flanger" Modulation FLANGER_PARAMS Flanger;
    Gate "Gate" Dynamics GATE_PARAMS Gate;
    Limiter "Limit" Dynamics LIMIT_PARAMS Limiter;
    Clipper "Clip" Drive CLIP_PARAMS Clipper;
    Width "Width" Stereo WIDTH_PARAMS Width;
    Transient "Punch" Dynamics TRANSIENT_PARAMS Transient;
    Eq "EQ" Eq EQ_PARAMS Eq;
    Duck "Duck" Dynamics DUCK_PARAMS Duck;
    ParamEq "EQ 7" Eq PARAM_EQ_PARAMS ParamEq;
    Multiband "Multiband" Dynamics MULTI_PARAMS Multiband;
    DeEss "De-ess" Dynamics DEESS_PARAMS DeEss;
    Air "Air" Drive AIR_PARAMS Air;
    Bass "Bass" Drive BASS_PARAMS Bass;
    Crush "Crush" Drive CRUSH_PARAMS Crush;
    Tape "Tape" Drive TAPE_PARAMS Tape;
    Amp "Amp" Drive AMP_PARAMS Amp;
    Shaper "Shaper" Drive SHAPER_PARAMS Shaper;
    Plate "Plate" Reverb PLATE_PARAMS Plate;
    Shimmer "Shimmer" Reverb SHIMMER_PARAMS Shimmer;
    Taps "Taps" Delay TAPS_PARAMS Taps;
    Bands "Bands" Delay BANDS_PARAMS Bands;
    Tremolo "Tremolo" Modulation TREMOLO_PARAMS Tremolo;
    Rotary "Rotary" Modulation ROTARY_PARAMS Rotary;
    StepGate "Steps" Beat STEP_GATE_PARAMS StepGate;
    Beat "Beat" Beat BEAT_PARAMS Beat;
    PitchShift "Pitch" Pitch PITCH_PARAMS PitchShift;
    Tune "Tune" Pitch TUNE_PARAMS Tune;
    FreqShift "Shift Hz" Pitch SHIFT_PARAMS FreqShift;
    Tuner "Tuner" Pitch TUNER_PARAMS Tuner;
    Vocoder "Vocoder" Filter VOCODER_PARAMS Vocoder;
    Vowel "Vowel" Filter VOWEL_PARAMS Vowel;
    Resonator "Strings" Filter RESONATOR_PARAMS Resonator;
    Stereo "Stereo" Stereo STEREO_PARAMS Stereo;
    Space "Space" Reverb SPACE_PARAMS Space;
    Graphic "EQ 10" Eq GRAPHIC_PARAMS Graphic;
    LiveEq "EQ live" Eq LIVE_PARAMS LiveEq;
    LinearEq "EQ linear" Eq PARAM_EQ_PARAMS LinearEq;
    Hush "Hush" Dynamics HUSH_PARAMS Hush;
    Loud "Loud" Dynamics LOUD_PARAMS Loud;
    Replay "Replay" Beat REPLAY_PARAMS Replay;
    Grain "Grain" Delay GRAIN_PARAMS Grain;
    Smear "Smear" Filter SMEAR_PARAMS Smear;
    Imager "Imager" Stereo IMAGER_PARAMS Imager;
    Heat "Heat" Drive HEAT_PARAMS Heat;
    Double "Double" Modulation DOUBLE_PARAMS Double;
    Strip "Strip" Chain STRIP_PARAMS Strip;
    Vinyl "Vinyl" Drive VINYL_PARAMS Vinyl;
    Blur "Blur" Reverb BLUR_PARAMS Blur;
    Rig "Rig" Chain RIG_PARAMS Rig;
    Pump "Pump" Dynamics PUMP_PARAMS Pump;
    Rider "Rider" Dynamics RIDER_PARAMS Rider;
    Tilt "Tilt" Eq TILT_PARAMS Tilt;
    Formant "Formant" Pitch FORMANT_PARAMS Formant;
    Dehum "Dehum" Eq DEHUM_PARAMS Dehum;
    Tame "Tame" Eq TAME_PARAMS Tame;
    Carve "Carve" Dynamics CARVE_PARAMS Carve;
    Opto "Opto" Dynamics OPTO_PARAMS Opto;
    Harmony "Harmony" Pitch HARMONY_PARAMS Harmony;
    Looper "Loop" Beat LOOP_PARAMS Looper;
    Sweep "Sweep" Filter SWEEP_PARAMS Sweep;
    Rise "Rise" Beat RISE_PARAMS Rise;
    Voice "Voice" Chain VOICE_PARAMS Voice;
    Drums "Drums" Chain DRUMS_PARAMS Drums;
    Master "Master" Chain MASTER_PARAMS Master;
    Warp "Warp" Beat WARP_PARAMS Warp;
    Lows "Low end" Chain LOWS_PARAMS Lows;
    Lush "Lush" Chain LUSH_PARAMS Lush;
    Sift "Sift" Dynamics SIFT_PARAMS Sift;
    Throw "Throw" Delay THROW_PARAMS Throw;
    Backwards "Backwards" Delay BACKWARDS_PARAMS Backwards;
}

impl EffectKind {
    /// Whether it listens to a sidechain, for the panel to offer one.
    pub fn keyed(&self) -> bool {
        use EffectKind::{Carve, Compressor, Duck, Filter, Gate, LiveEq, Vocoder};
        matches!(self, Compressor | Gate | Duck | Filter | LiveEq | Vocoder | Carve)
    }
}

/// Which plugin, and the state it last saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRef {
    pub format: PluginFormat,
    pub file: std::path::PathBuf,
    pub id: String,
    #[serde(default)]
    pub state: Option<Vec<u8>>,
    /// The plugin's own parameter ids shown as this insert's knobs, in order.
    #[serde(default)]
    pub knobs: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginFormat {
    Clap,
    Vst3,
    AudioUnit,
}

/// An insert as the project keeps it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EffectSpec {
    pub kind: EffectKind,
    #[serde(default)]
    pub params: Vec<f32>,
    #[serde(default)]
    pub bypass: bool,
    /// How much of the effect is heard against the sound going in, 0 to 1.
    #[serde(default = "whole")]
    pub mix: f32,
    /// Only what the effect changes is heard.
    #[serde(default)]
    pub delta: bool,
    /// The strip whose sound keys the effect, and where on that strip it listens.
    #[serde(default)]
    pub sidechain: Option<u16>,
    #[serde(default)]
    pub key_tap: KeyTap,
    /// The bank sample of a recorded space, for [`EffectKind::Space`] to play through instead of its own.
    #[serde(default)]
    pub impulse: Option<u32>,
}

fn whole() -> f32 {
    1.0
}

/// Where a sidechain listens on the strip that keys it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyTap {
    /// Before its effects, so a muted kick still ducks the bass.
    #[default]
    PreFx,
    PostFx,
    /// After its fader and mute.
    PostFader,
}

const PLUGIN_KNOB: Desc = desc("Knob", 0.0, 1.0, 0.5);
pub(crate) const PLUGIN_KNOBS: [Desc; 16] = [PLUGIN_KNOB; 16];

impl EffectSpec {
    pub fn new(kind: EffectKind) -> Self {
        Self {
            kind,
            params: Vec::new(),
            bypass: false,
            mix: 1.0,
            delta: false,
            sidechain: None,
            key_tap: KeyTap::PreFx,
            impulse: None,
        }
    }

    pub fn descs(&self) -> &'static [Desc] {
        self.kind.descs()
    }

    /// The names of the places knob `i` steps through, from its lowest value up; none for a smooth knob.
    pub fn choices(&self, i: usize) -> Option<&'static [&'static str]> {
        Some(match (&self.kind, i) {
            (EffectKind::Distortion, 1) => &["Soft", "Hard", "Fold", "Crush"],
            (EffectKind::Filter, 0) => &FILTER_MODES,
            (EffectKind::Filter, 6) => &SLOPES,
            (EffectKind::ParamEq | EffectKind::LinearEq, HEARS) => &EQ_SIDES,
            (EffectKind::ParamEq | EffectKind::LinearEq, i) if i < HEARS - 1 && i % PARAM_EQ_BAND == 0 => &BAND_SHAPES,
            (EffectKind::Compressor, 8) => &FOLLOWS,
            (EffectKind::Limiter, 3) | (EffectKind::DeEss, 5) => &SWITCH,
            (EffectKind::Multiband, 21) => &SOLOS,
            (EffectKind::DeEss, 4) => &DEESS_WHAT,
            (EffectKind::Bass, 4) | (EffectKind::Crush, 3 | 4) => &SWITCH,
            (EffectKind::Amp, 0) => &AMP_VOICES,
            (EffectKind::Amp, 6) => &SPEAKERS,
            (EffectKind::Reverb | EffectKind::Plate, 7) => &SWITCH,
            (EffectKind::Shimmer, 2) => &SHIMMER_STEPS,
            (EffectKind::Chorus, 5) => &VOICES,
            (EffectKind::Phaser, 6) => &STAGES,
            (EffectKind::Tremolo, 3) => &kit::WAVES,
            (EffectKind::Rotary, 0) => &SPEEDS,
            (EffectKind::Beat, 0) => &BEAT_DOES,
            (EffectKind::Tune, 0) => &NOTES,
            (EffectKind::Tune, 1) => &TUNE_SCALES,
            (EffectKind::FreqShift, 2) => &SHIFT_DOES,
            (EffectKind::Tuner, 1) => &SWITCH,
            (EffectKind::Vocoder, 0) => &CARRIERS,
            (EffectKind::Vocoder, 2) | (EffectKind::Resonator, 1) => &CHORDS,
            (EffectKind::Vocoder, 3) => &BANDS_OF,
            (EffectKind::Stereo, 0) => &TAKES,
            (EffectKind::Space, 0) => &SPACES,
            (EffectKind::StepGate, 22) => &STEP_MOVES,
            (EffectKind::Hush, 3) | (EffectKind::Compressor, 9) | (EffectKind::Chorus, 6) => &SWITCH,
            (EffectKind::Loud, 1) => &LOUD_STYLES,
            (EffectKind::Replay, 18) => &REPLAY_PLAYS,
            (EffectKind::Warp, 20 | 21) => &WARP_SHAPES,
            (EffectKind::Stereo, 1 | 2 | 8) => &SWITCH,
            (EffectKind::Grain, 9) => &SWITCH,
            (EffectKind::Imager, 5) => &SOLOS,
            (EffectKind::Heat, 8) => &HEATS,
            (EffectKind::Double, 0) => &VOICES,
            (EffectKind::Strip, 15) => &STRIP_ORDERS,
            (EffectKind::Vinyl, 3) => &MAINS,
            (EffectKind::Blur, 3) => &SWITCH,
            (EffectKind::Rig, 2) => &AMP_VOICES,
            (EffectKind::Rig, 8) => &SPEAKERS,
            (EffectKind::Dehum, 0) => &MAINS,
            (EffectKind::Opto, 2) => &SWITCH,
            (EffectKind::Harmony, 0) => &NOTES,
            (EffectKind::Harmony, 1) => &TUNE_SCALES,
            (EffectKind::Harmony, 2 | 4) => &INTERVALS,
            (EffectKind::Looper, 0) => &LOOP_DOES,
            (EffectKind::Sweep, 2) => &SLOPES,
            (EffectKind::Master, 5) => &LOUD_STYLES,
            (EffectKind::Throw, 4) => &SWITCH,
            _ => return None,
        })
    }

    /// Whether knob `i` is laid out by ratio, as frequencies and long times are, rather than by distance.
    pub fn curve(&self, i: usize) -> bool {
        self.descs().get(i).is_some_and(|d| d.min > 0.0 && d.max / d.min >= 40.0)
    }

    /// Knob `i` at `v` as it is shown: a choice's name, else the number in its unit.
    pub fn text(&self, i: usize, v: f32) -> String {
        let Some(d) = self.descs().get(i) else { return String::new() };
        if let Some(names) = self.choices(i) {
            return names[(v.round().max(0.0) as usize).min(names.len() - 1)].into();
        }
        match unit(&self.kind, d) {
            Unit::Share => format!("{:.0}%", v * 100.0),
            Unit::Db => format!("{v:+.1} dB"),
            Unit::Hz if v.abs() >= 1000.0 => format!("{:.1} kHz", v / 1000.0),
            Unit::Hz if v.abs() >= 20.0 => format!("{v:.0} Hz"),
            Unit::Hz => format!("{v:.2} Hz"),
            Unit::Ms if v >= 1000.0 => format!("{:.2} s", v / 1000.0),
            Unit::Ms if v >= 10.0 => format!("{v:.0} ms"),
            Unit::Ms => format!("{v:.1} ms"),
            Unit::Seconds => format!("{v:.1} s"),
            Unit::Beats if v == 0.0 => "Off".into(),
            Unit::Beats => format!("{v:.2} beats"),
            Unit::Ratio => format!("{v:.1}:1"),
            Unit::Octaves => format!("{v:+.1} oct"),
            Unit::Semitones => format!("{v:+.1} st"),
            Unit::Cents => format!("{v:+.0} ct"),
            Unit::Key => {
                let key = v.round() as i32;
                format!("{}{}", NOTES[key.rem_euclid(12) as usize], key.div_euclid(12) - 1)
            }
            Unit::Number => format!("{v:.1}"),
        }
    }

    pub fn value(&self, i: usize) -> f32 {
        self.params.get(i).copied().unwrap_or_else(|| self.descs().get(i).map_or(0.0, |d| d.default))
    }

    /// The running effect; `None` for a plugin, which [`crate::mixer`] starts itself.
    pub fn build(&self, rate: f32) -> Option<Box<dyn Effect>> {
        self.build_with(rate, None)
    }

    /// As [`Self::build`], with the sample [`Self::impulse`] names.
    pub fn build_with(&self, rate: f32, impulse: Option<&Sample>) -> Option<Box<dyn Effect>> {
        let mut fx = match impulse {
            Some(s) if self.kind == EffectKind::Space => Box::new(Space::with(rate, Some(s))),
            _ => self.kind.start(rate)?,
        };
        for i in 0..self.descs().len() {
            fx.set(i, self.value(i));
        }
        fx.prepare();
        Some(fx)
    }
}

/// What a knob counts in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    /// Of the whole, shown as a percentage.
    Share,
    Db,
    Hz,
    Ms,
    Seconds,
    Beats,
    Ratio,
    Octaves,
    Semitones,
    Cents,
    Key,
    Number,
}

/// A knob's last word means the same in every effect, so it and the range tell the unit.
fn unit(kind: &EffectKind, d: &Desc) -> Unit {
    match d.name.rsplit(' ').next().unwrap_or_default().to_ascii_lowercase().as_str() {
        "hz" | "khz" => Unit::Db,
        "rate" => Unit::Hz,
        "depth" if d.name == "LFO depth" || d.name == "Follow depth" => Unit::Octaves,
        "depth" if *kind == EffectKind::Duck => Unit::Db,
        "depth" if *kind == EffectKind::Chorus => Unit::Ms,
        "ratio" => Unit::Ratio,
        "beats" => Unit::Beats,
        "decay" => Unit::Seconds,
        "semitones" | "formant" => Unit::Semitones,
        "cents" => Unit::Cents,
        "note" => Unit::Key,
        _ if d.min >= -1.0 && d.max <= 2.0 => Unit::Share,
        "attack" | "release" | "hold" | "time" | "pre-delay" | "delay" | "speed" => Unit::Ms,
        "freq" | "cut" | "tone" | "cutoff" | "centre" | "mono" | "split" | "below" | "shift" | "fine" | "is" => {
            Unit::Hz
        }
        "threshold" | "gate" | "gain" | "makeup" | "knee" | "ceiling" | "drive" | "output" | "floor" | "range" => {
            Unit::Db
        }
        _ => Unit::Number,
    }
}

/// Keeps `v` as knob `i` of `p`, inside the knob's range; false when there is no such knob.
fn store(p: &mut [f32], descs: &[Desc], i: usize, v: f32) -> bool {
    let Some(d) = descs.get(i) else { return false };
    p[i] = v.clamp(d.min, d.max);
    true
}

#[cfg(test)]
mod tests {
    use super::testkit::*;
    use super::*;

    /// Every [`PARTS`]th effect from `part` on. Interpreted, all of them in one test run longer than a test may.
    fn run_finite_and_allocation_free(part: usize) {
        for k in EffectKind::ALL.iter().skip(part).step_by(PARTS) {
            // Interpreted, making a space's answer alone takes many minutes; its arithmetic is tested elsewhere.
            if cfg!(miri) && *k == EffectKind::Space {
                continue;
            }
            let mut fx = EffectSpec::new(k.clone()).build(RATE).unwrap();
            // Interpreted, a few blocks are enough to look at the memory each touches.
            let n = if cfg!(miri) { 5 * MOST } else { 9600 };
            let (mut l, mut r) = (sine(220.0, 0.5, n), sine(330.0, 0.5, n));
            run(fx.as_mut(), &mut l, &mut r, None);
            assert!(l.iter().chain(&r).all(|v| v.is_finite()), "{k:?}");
            assert!(cfg!(miri) || peak(&l) > 0.01, "{k:?} went silent");
        }
    }

    const PARTS: usize = 12;

    macro_rules! every_effect_runs_finite_and_allocation_free {
        ($($test:ident $part:literal)*) => {
            $(
                #[test]
                fn $test() {
                    run_finite_and_allocation_free($part);
                }
            )*
            const _: () = assert!([$($part),*].len() == PARTS);
        };
    }

    every_effect_runs_finite_and_allocation_free! {
        effects_1_of_12_run_finite_and_allocation_free 0
        effects_2_of_12_run_finite_and_allocation_free 1
        effects_3_of_12_run_finite_and_allocation_free 2
        effects_4_of_12_run_finite_and_allocation_free 3
        effects_5_of_12_run_finite_and_allocation_free 4
        effects_6_of_12_run_finite_and_allocation_free 5
        effects_7_of_12_run_finite_and_allocation_free 6
        effects_8_of_12_run_finite_and_allocation_free 7
        effects_9_of_12_run_finite_and_allocation_free 8
        effects_10_of_12_run_finite_and_allocation_free 9
        effects_11_of_12_run_finite_and_allocation_free 10
        effects_12_of_12_run_finite_and_allocation_free 11
    }

    /// As automation and a hand on the panel do it: any knob to any place at any moment, while the sound plays.
    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn knobs_turned_at_random_while_playing_stay_finite_bounded_and_ask_for_no_memory() {
        let (x, y) = music(48_000);
        let mut loud = Vec::new();
        for k in EffectKind::ALL {
            let spec = EffectSpec::new(k.clone());
            let (descs, mut fx) = (spec.descs(), spec.build(RATE).unwrap());
            let mut dice = crate::dsp::Noise::default();
            let (mut l, mut r) = (x.clone(), y.clone());
            // Knobs are turned on the audio thread too: none of it may ask for memory.
            crate::rt_guard::assert_no_alloc(|| {
                for (n, (l, r)) in l.chunks_mut(MOST).zip(r.chunks_mut(MOST)).enumerate() {
                    // Three blocks in four a knob jumps: often to an end, where the edges of its range are.
                    if n % 4 != 0 {
                        let i = ((0.5 + 0.5 * dice.white()) * descs.len() as f32) as usize % descs.len();
                        let d = descs[i];
                        let at = (0.5 + 0.75 * dice.white()).clamp(0.0, 1.0);
                        fx.set(i, d.min + (d.max - d.min) * at);
                    }
                    // Now and then the song is stopped and started somewhere else, and for a while has no sidechain.
                    if n % 97 == 96 {
                        fx.reset();
                    }
                    let playing = n % 300 < 250;
                    let beat = if n % 194 < 97 { (n * MOST) as f64 / 24_000.0 } else { 3.0 };
                    let transport = Transport { bpm: 120.0, beat, playing };
                    let m = l.len();
                    let key = (n % 50 < 40).then_some((&y[n * MOST..][..m], &x[n * MOST..][..m]));
                    fx.process(Block { left: l, right: r, key, transport });
                }
            });
            // What it gives with its knobs standing at their ends, all at the top, all at the bottom and six ways
            // at random, is as loud as it may be asked to be; nothing a knob does in a moment may come out far over
            // that, or over what went in.
            let mut most = peak(&x).max(peak(&y));
            for way in 0..8 {
                let mut still = spec.build(RATE).unwrap();
                for (i, d) in descs.iter().enumerate() {
                    let top = if way < 2 { way == 0 } else { dice.white() > 0.0 };
                    still.set(i, if top { d.max } else { d.min });
                }
                still.prepare();
                let (mut sl, mut sr) = (x.clone(), y.clone());
                run(still.as_mut(), &mut sl, &mut sr, Some((&y, &x)));
                most = most.max(peak(&sl)).max(peak(&sr));
            }
            let top = peak(&l).max(peak(&r));
            if !(l.iter().chain(&r).all(|v| v.is_finite()) && top < 8.0 * most) {
                loud.push(format!("{k:?}: {top} over {most}"));
            }
        }
        assert!(loud.is_empty(), "{loud:?}");
    }

    #[test]
    fn every_knob_has_a_unit_and_every_step_a_name() {
        for k in EffectKind::ALL {
            let spec = EffectSpec::new(k.clone());
            for (i, d) in spec.descs().iter().enumerate() {
                if let Some(names) = spec.choices(i) {
                    assert!(d.min == 0.0 && d.max == (names.len() - 1) as f32, "{k:?} {}", d.name);
                    assert_eq!(spec.text(i, d.max), names[names.len() - 1]);
                } else {
                    let plain =
                        d.name.ends_with('Q') || ["Bits", "Steps"].contains(&d.name) || *k == EffectKind::Replay;
                    assert!(plain || unit(k, d) != Unit::Number, "{k:?} {} has no unit", d.name);
                }
            }
            assert!(spec.descs().len() <= MAX_KNOBS && !k.name().is_empty() && k.group().is_some());
        }
        let eq = EffectSpec::new(EffectKind::ParamEq);
        assert_eq!([eq.text(1, 1500.0), eq.text(2, -3.0), eq.text(0, 1.0)], ["1.5 kHz", "-3.0 dB", "Bell"]);
        assert!(eq.curve(1) && !eq.curve(2));
    }

    /// Something of everything: chords, hits and hiss, not the same on both sides.
    fn music(n: usize) -> (Vec<f32>, Vec<f32>) {
        let mut noise = crate::dsp::Noise::default();
        let (a, b, c) = (sine(220.0, 0.2, n), sine(331.0, 0.2, n), sine(70.0, 0.2, n));
        (0..n)
            .map(|i| {
                let hit = 0.4 * (-((i % 6000) as f32) / 500.0).exp() * noise.white();
                (a[i] + c[i] + hit, b[i] + c[i] - hit * 0.5)
            })
            .unzip()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn how_blocks_are_cut_changes_nothing_heard() {
        // Live notes and clip ends cut the engine's steps anywhere.
        let (l, r) = music(24_000);
        for k in EffectKind::ALL {
            let play = |cuts: &[usize]| {
                let mut fx = EffectSpec::new(k.clone()).build(RATE).unwrap();
                let (mut l, mut r) = (l.clone(), r.clone());
                let (mut at, mut turn) = (0, 0);
                while at < l.len() {
                    let to = (at + cuts[turn % cuts.len()]).min(l.len());
                    turn += 1;
                    let transport = Transport { bpm: 120.0, beat: at as f64 / 24_000.0, playing: true };
                    fx.process(Block { left: &mut l[at..to], right: &mut r[at..to], key: None, transport });
                    at = to;
                }
                l.extend(r);
                l
            };
            let (even, uneven) = (play(&[MOST]), play(&[MOST, 1, 30, MOST, 17]));
            let off: f32 = even.iter().zip(&uneven).map(|(a, b)| (a - b).powi(2)).sum();
            let all: f32 = even.iter().map(|v| v * v).sum();
            assert!(off < all * 2e-3, "{k:?}: {:.1} dB apart", 10.0 * (off / all).log10());
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn with_no_mix_every_effect_gives_the_sound_back_as_late_as_it_says() {
        let (x, y) = music(9600);
        // The bands of a multiband add back up to the same sound, but turned in phase.
        for k in EffectKind::ALL.iter().filter(|k| **k != EffectKind::Multiband) {
            let spec = EffectSpec::new(k.clone());
            let Some(i) = spec.descs().iter().position(|d| d.name == "Mix") else { continue };
            // Levels after the mix would change it.
            let after = |(i, d): (usize, &Desc)| (d.name == "Output").then_some((i, 0.0));
            let mut knobs: Vec<(usize, f32)> = spec.descs().iter().enumerate().filter_map(after).collect();
            knobs.push((i, 0.0));
            let mut fx = made(k.clone(), &knobs);
            let (mut l, mut r) = (x.clone(), y.clone());
            run(fx.as_mut(), &mut l, &mut r, None);
            let late = fx.latency();
            let off = l[late..].iter().zip(&x).chain(r[late..].iter().zip(&y));
            let off = off.fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
            assert!(off < 2e-3, "{k:?}: {off}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn every_effect_runs_at_any_rate_tempo_and_place_in_the_song() {
        let songs = [(0.0, 0.0), (5.0, -3.7), (999.0, 1e6), (120.0, 0.25)];
        for k in EffectKind::ALL {
            let spec = EffectSpec::new(k.clone());
            for (i, rate) in [8000.0, 22_050.0, 44_100.0, 96_000.0, 192_000.0].into_iter().enumerate() {
                let (bpm, from) = songs[i % songs.len()];
                let mut fx = spec.build(rate).unwrap();
                let (mut l, mut r) = music(6000);
                crate::rt_guard::assert_no_alloc(|| {
                    for at in (0..l.len()).step_by(MOST) {
                        let to = (at + MOST).min(l.len());
                        let beat = from + at as f64 / f64::from(rate) * bpm / 60.0;
                        let transport = Transport { bpm, beat, playing: true };
                        fx.process(Block { left: &mut l[at..to], right: &mut r[at..to], key: None, transport });
                    }
                });
                let top = peak(&l).max(peak(&r));
                assert!(l.iter().chain(&r).all(|v| v.is_finite()) && top < 10.0, "{k:?} at {rate}: {top}");
            }
        }
    }
}
