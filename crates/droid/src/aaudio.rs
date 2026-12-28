//! AAudio's C calls (`aaudio/AAudio.h`), for the engine's own stream wrapper. Every enum AAudio defines is an
//! `int32_t` in its stable ABI, so each is an `i32` here.

use std::ffi::{c_char, c_int, c_void};

macro_rules! opaque {
    ($($name:ident),*) => {$(
        /// An AAudio object, seen only through a pointer.
        #[repr(C)]
        #[derive(Debug)]
        pub struct $name {
            _private: [u8; 0],
            _not_send: std::marker::PhantomData<(*mut u8, std::marker::PhantomPinned)>,
        }
    )*};
}

opaque!(AAudioStreamBuilder, AAudioStream);

pub type DataCallback = Option<unsafe extern "C" fn(*mut AAudioStream, *mut c_void, *mut c_void, i32) -> i32>;
pub type ErrorCallback = Option<unsafe extern "C" fn(*mut AAudioStream, *mut c_void, i32)>;

#[link(name = "aaudio")]
unsafe extern "C" {
    pub fn AAudio_createStreamBuilder(builder: *mut *mut AAudioStreamBuilder) -> i32;
    pub fn AAudio_convertResultToText(result: i32) -> *const c_char;

    pub fn AAudioStreamBuilder_setDirection(builder: *mut AAudioStreamBuilder, direction: i32);
    pub fn AAudioStreamBuilder_setFormat(builder: *mut AAudioStreamBuilder, format: i32);
    pub fn AAudioStreamBuilder_setChannelCount(builder: *mut AAudioStreamBuilder, channels: i32);
    pub fn AAudioStreamBuilder_setSampleRate(builder: *mut AAudioStreamBuilder, rate: i32);
    pub fn AAudioStreamBuilder_setSharingMode(builder: *mut AAudioStreamBuilder, mode: i32);
    pub fn AAudioStreamBuilder_setPerformanceMode(builder: *mut AAudioStreamBuilder, mode: i32);
    pub fn AAudioStreamBuilder_setUsage(builder: *mut AAudioStreamBuilder, usage: i32);
    pub fn AAudioStreamBuilder_setContentType(builder: *mut AAudioStreamBuilder, content: i32);
    pub fn AAudioStreamBuilder_setFramesPerDataCallback(builder: *mut AAudioStreamBuilder, frames: i32);
    pub fn AAudioStreamBuilder_setSpatializationBehavior(builder: *mut AAudioStreamBuilder, behavior: i32);
    pub fn AAudioStreamBuilder_setDataCallback(builder: *mut AAudioStreamBuilder, f: DataCallback, user: *mut c_void);
    pub fn AAudioStreamBuilder_setErrorCallback(builder: *mut AAudioStreamBuilder, f: ErrorCallback, user: *mut c_void);
    pub fn AAudioStreamBuilder_openStream(builder: *mut AAudioStreamBuilder, stream: *mut *mut AAudioStream) -> i32;
    pub fn AAudioStreamBuilder_delete(builder: *mut AAudioStreamBuilder) -> i32;

    pub fn AAudioStream_close(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_requestStart(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_requestPause(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_requestStop(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getState(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getSampleRate(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getChannelCount(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getFramesPerBurst(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getBufferSizeInFrames(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_setBufferSizeInFrames(stream: *mut AAudioStream, frames: i32) -> i32;
    pub fn AAudioStream_getBufferCapacityInFrames(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getDeviceId(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getXRunCount(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getSharingMode(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getPerformanceMode(stream: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getFramesWritten(stream: *mut AAudioStream) -> i64;
    pub fn AAudioStream_getTimestamp(stream: *mut AAudioStream, clock: c_int, frame: *mut i64, ns: *mut i64) -> i32;
}
