//! Stem separation inside DJ Sugar, without Python: HTDemucs's and the m8w student's transforms and chunking around their networks, which
//! runs on the device's NPU, GPU or CPU, and the resampling and transforms the engine's models share.

pub mod htdemucs;
pub mod m8w;
pub mod pieces;
pub mod resample;
pub mod stft;

/// The sample rate the model was trained at.
pub const SAMPLE_RATE: u32 = 44_100;

pub use resample::resample_channel as resample;
