//! The studio's sound: a [`Project`] (tracks, patterns, arrangement, tempo map, mixer, automation) is compiled off the
//! audio thread into a graph the [`Engine`] plays sample-accurately without allocating; a [`Studio`] handle steers it.
//! Every knob has a [`ParamId`] that packs into a `u32`, for MIDI learn and automation alike.

pub mod automation;
pub mod capture;
pub mod dsp;
pub mod engine;
pub mod figure;
pub mod fx;
pub mod graph;
pub mod instrument;
pub mod loops;
pub mod loudness;
pub mod meters;
pub mod mixer;
pub mod onsets;
pub mod param;
pub mod pitch;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub mod plugin;
mod pool;
pub mod project;
pub mod render;
pub mod sample;
pub mod sequence;
mod sinc;
pub mod slides;
pub mod tempo;
pub mod warp;

pub use engine::{Command, Engine, Notes, Struck, Studio, Telemetry, connect};
pub use param::{ParamId, ParamInfo, Slot};
pub use project::{Bus, Clip, ClipBody, Note, Pattern, Project, Strip, Track, TrackSource};
pub use render::{Target, freeze, render, renders, unfreeze};
pub use sample::{Bank, Sample};
pub use tempo::{PPQ, TempoMap, Tick};

/// Studio-wide constants the graph is built for.
#[derive(Clone, Debug)]
pub struct Setup {
    pub sample_rate: f32,
    /// The plugin helper binary, where plugins run (desktop).
    pub plugin_helper: Option<std::path::PathBuf>,
    /// Rendering to a file: a plugin that is late is waited for, and nothing is measured for a screen.
    pub offline: bool,
    /// Threads that help the audio thread when a song is heavy; none given picks by the processor's cores.
    pub helpers: Option<usize>,
    /// Called first on each helper, to give it the audio thread's priority.
    pub helper_start: Option<fn()>,
    /// The plugins that run; every studio [`connect`] makes has its own.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub plugins: std::sync::Arc<plugin::Plugins>,
}

impl Setup {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate,
            plugin_helper: None,
            offline: false,
            helpers: None,
            helper_start: None,
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            plugins: std::sync::Arc::default(),
        }
    }
}

#[cfg(test)]
mod full_desk;
#[cfg(test)]
#[allow(
    unsafe_code,
    reason = "a counting global allocator that forwards to the system one, for the no-allocation tests"
)]
mod rt_guard;
