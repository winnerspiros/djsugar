//! Stem separation inside DJ Sugar, without Python: Spleeter, on plain CPU matrix products, for stems within a second or
//! two of loading a track and for where a track is sung.

pub mod htdemucs;
pub mod resample;
pub mod spleeter;
pub mod stft;

/// The sample rate the model was trained at.
pub const SAMPLE_RATE: u32 = 44_100;

pub use resample::resample_channel as resample;
