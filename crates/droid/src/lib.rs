//! The Android system libraries the app calls, bound by hand from the NDK headers, with small safe wrappers and
//! the NativeActivity glue that starts the app. Only what the app uses is here.
#![cfg(target_os = "android")]

#[allow(unsafe_code, reason = "AAudio is a C API; the engine wraps each stream it opens")]
pub mod aaudio;
#[allow(unsafe_code, reason = "the activity's callbacks come from C; each object they hand over is owned once")]
mod activity;
#[allow(unsafe_code, reason = "assets are C objects owned and closed once")]
pub mod assets;
#[allow(unsafe_code, reason = "input events are read through C getters while the queue holds them")]
pub mod input;
#[allow(unsafe_code, reason = "a thread's looper is a C object, acquired and released once")]
pub mod looper;
#[allow(unsafe_code, reason = "codecs, formats and images are C objects owned and freed once")]
pub mod media;
#[allow(unsafe_code, reason = "the C declarations themselves")]
pub mod sys;
#[allow(unsafe_code, reason = "a window is a counted C object; each value holds one reference")]
pub mod window;

pub use activity::{App, Config, MainEvent};

/// Writes `text` to the system log under `tag` at `priority` (4 is info, 6 is error).
#[allow(unsafe_code, reason = "liblog takes two terminated strings")]
pub fn log(priority: i32, tag: &std::ffi::CStr, text: &std::ffi::CStr) {
    // SAFETY: both strings are terminated and outlive the call.
    unsafe { sys::__android_log_write(priority, tag.as_ptr(), text.as_ptr()) };
}
