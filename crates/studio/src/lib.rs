//! The studio's sound: a [`Project`] (tracks, patterns, arrangement, tempo map, mixer, automation) is compiled off the
//! audio thread into a graph the [`Engine`] plays sample-accurately without allocating; a [`Studio`] handle steers it.
//! Every knob has a [`ParamId`] that packs into a `u32`, for MIDI learn and automation alike.

pub mod automation;
pub mod dsp;
pub mod engine;
pub mod fx;
pub mod instrument;
pub mod loudness;
pub mod mixer;
pub mod onsets;
pub mod param;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod plugin;
pub mod project;
pub mod render;
pub mod sample;
pub mod sequence;
mod sinc;
pub mod tempo;

pub use engine::{Command, Engine, Notes, Studio, Telemetry, connect};
pub use param::{ParamId, ParamInfo, Slot};
pub use project::{Bus, Clip, ClipBody, Note, Pattern, Project, Strip, Track, TrackSource};
pub use render::{Target, freeze, render, unfreeze};
pub use sample::{Bank, Sample};
pub use tempo::{PPQ, TempoMap, Tick};

/// Studio-wide constants the graph is built for.
#[derive(Clone, Debug)]
pub struct Setup {
    pub sample_rate: f32,
    /// The plugin helper binary, where plugins run (desktop).
    pub plugin_helper: Option<std::path::PathBuf>,
}

impl Setup {
    pub fn new(sample_rate: f32) -> Self {
        Self { sample_rate, plugin_helper: None }
    }
}

#[cfg(test)]
#[allow(
    unsafe_code,
    reason = "a counting global allocator that forwards to the system one, for the no-allocation tests"
)]
mod rt_guard;
