//! The phone's NPU, as the models run on it: their parts, opened through QNN, kept cool while the phone is hot.

#[cfg(target_os = "android")]
pub use djsugar_infer::qnn::{Part, set_cool, take_loads};
