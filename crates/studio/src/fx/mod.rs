//! Insert effects, a file per group: equalizers, dynamics, distortion, filters, echoes, reverbs, modulation and the
//! stereo picture. Each sizes its memory when built and then runs without allocating.

mod delay;
mod drive;
mod dynamics;
mod eq;
mod filter;
mod modulation;
mod space;
mod stereo;
#[cfg(test)]
mod testkit;

use serde::{Deserialize, Serialize};

pub use delay::*;
pub use drive::*;
pub use dynamics::*;
pub use eq::*;
pub use filter::*;
pub use modulation::*;
pub use space::*;
pub use stereo::*;

use crate::param::{Desc, desc};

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

        /// The most knobs a built-in effect has.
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
        }
    }

    pub fn descs(&self) -> &'static [Desc] {
        self.kind.descs()
    }

    /// The names of the places knob `i` steps through, from its lowest value up; none for a smooth knob.
    pub fn choices(&self, i: usize) -> &'static [&'static str] {
        match (&self.kind, i) {
            (EffectKind::Distortion, 1) => &["Soft", "Hard", "Fold", "Crush"],
            (EffectKind::Filter, 0) => &["Low pass", "High pass", "Band pass"],
            _ => &[],
        }
    }

    pub fn value(&self, i: usize) -> f32 {
        self.params.get(i).copied().unwrap_or_else(|| self.descs().get(i).map_or(0.0, |d| d.default))
    }

    /// The running effect; `None` for a plugin, which [`crate::mixer`] starts itself.
    pub fn build(&self, rate: f32) -> Option<Box<dyn Effect>> {
        let mut fx = self.kind.start(rate)?;
        for i in 0..self.descs().len() {
            fx.set(i, self.value(i));
        }
        Some(fx)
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

    #[test]
    fn every_effect_runs_finite_and_allocation_free() {
        for k in EffectKind::ALL {
            let mut fx = EffectSpec::new(k.clone()).build(RATE).unwrap();
            let (mut l, mut r) = (sine(220.0, 0.5, 9600), sine(330.0, 0.5, 9600));
            run(fx.as_mut(), &mut l, &mut r, None);
            assert!(l.iter().chain(&r).all(|v| v.is_finite()), "{k:?}");
            assert!(peak(&l) > 0.01, "{k:?} went silent");
        }
    }

    /// Every knob at both ends, one at a time, on a loud and then a silent input.
    #[test]
    fn every_knob_at_its_ends_stays_finite_and_bounded() {
        for k in EffectKind::ALL {
            let spec = EffectSpec::new(k.clone());
            for (i, d) in spec.descs().iter().enumerate() {
                for v in [d.min, d.max] {
                    let mut fx = spec.build(RATE).unwrap();
                    fx.set(i, v);
                    let (mut l, mut r) = (sine(220.0, 0.9, 4800), sine(3330.0, 0.9, 4800));
                    l[2400..].fill(0.0);
                    r[2400..].fill(0.0);
                    run(fx.as_mut(), &mut l, &mut r, None);
                    let top = peak(&l).max(peak(&r));
                    assert!(l.iter().chain(&r).all(|v| v.is_finite()) && top < 60.0, "{k:?} {} at {v}: {top}", d.name);
                }
            }
        }
    }

    #[test]
    fn stepped_knobs_name_every_step() {
        for k in EffectKind::ALL {
            let spec = EffectSpec::new(k.clone());
            for (i, d) in spec.descs().iter().enumerate() {
                let n = spec.choices(i).len();
                assert!(n == 0 || (d.min == 0.0 && d.max == (n - 1) as f32), "{k:?} {}", d.name);
            }
            assert!(spec.descs().len() <= MAX_KNOBS && !k.name().is_empty() && k.group().is_some());
        }
    }
}
