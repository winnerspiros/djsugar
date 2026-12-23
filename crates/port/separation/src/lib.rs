//! Stem separation inside DJ Sugar, without Python: HTDemucs's and DJ Sugar's own model's transforms and chunking
//! around their networks, which run on the device's NPU, GPU or CPU, and the resampling and transforms the engine's
//! models share.

pub mod chunks;
pub mod htdemucs;
pub mod resample;
pub mod stft;
pub mod student;

/// The sample rate the model was trained at.
pub const SAMPLE_RATE: u32 = 44_100;

pub use resample::resample_channel as resample;
