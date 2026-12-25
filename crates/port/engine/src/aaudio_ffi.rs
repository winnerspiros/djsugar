//! A thin AAudio binding of our own over ndk-sys, for what the ndk crate leaves out: spatialization, the routing
//! callback (Android 17), whether a stream is memory-mapped. Calls newer than Android 13 are looked up at run
//! time, as Oboe's AAudioLoader does, so the app still opens on 13.

use std::ffi::c_void;
use std::sync::atomic::{AtomicI32, Ordering};

use ndk_sys as ffi;

pub(crate) type Data = Box<dyn FnMut(&StreamRef, *mut c_void, i32) -> bool + Send>;
pub(crate) type Error = Box<dyn FnMut(&StreamRef, i32) + Send>;

/// The device a stream plays on now, as its routing callback last told; 0 until it tells.
pub(crate) struct Route(pub(crate) AtomicI32);

/// An AAudio call that failed, by its result code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Failed(pub(crate) i32);

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // SAFETY: AAudio returns a static string for any code.
        let text = unsafe { std::ffi::CStr::from_ptr(ffi::AAudio_convertResultToText(self.0)) };
        write!(f, "{} ({})", text.to_string_lossy(), self.0)
    }
}

fn check(r: i32) -> Result<i32, Failed> {
    if r < 0 {
        Err(Failed(r))
    } else {
        Ok(r)
    }
}

// AAudio's numbers, fixed by its stable ABI (bindgen types them differently on each architecture).
pub(crate) const DISCONNECTED: i32 = -899;
pub(crate) const STATE_DISCONNECTED: i32 = 13;
const STATE_OPEN: i32 = 2;
const STATE_PAUSED: i32 = 6;
const STATE_FLUSHED: i32 = 8;
const STATE_STOPPED: i32 = 10;

/// How long a stopped stream is left before it is closed: one burst and a millisecond, from 10 to 100 ms.
fn close_delay(burst: i32, rate: i32) -> std::time::Duration {
    let ms = 1 + i64::from(burst.max(0)) * 1000 / i64::from(rate.max(1));
    std::time::Duration::from_millis(u64::try_from(ms.clamp(10, 100)).unwrap_or(10))
}
pub(crate) const SHARING_EXCLUSIVE: i32 = 0;
pub(crate) const SHARING_SHARED: i32 = 1;
pub(crate) const PERFORMANCE_NONE: i32 = 10;
pub(crate) const PERFORMANCE_LOW_LATENCY: i32 = 12;
const DIRECTION_OUTPUT: i32 = 0;
const FORMAT_FLOAT: i32 = 2;
const USAGE_MEDIA: i32 = 1;
const CONTENT_MUSIC: i32 = 2;
const SPATIALIZATION_NEVER: i32 = 2;
const CONTINUE: i32 = 0;
const STOP: i32 = 1;

/// A function from libaaudio by name, if this Android has it.
fn symbol(name: &std::ffi::CStr) -> usize {
    // SAFETY: dlsym with a terminated name on the loaded libraries; null when absent.
    unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) as usize }
}

type RoutingCallback = unsafe extern "C" fn(*mut ffi::AAudioStream, *mut c_void, *const i32, i32);

pub(crate) struct Builder {
    raw: *mut ffi::AAudioStreamBuilder,
    data: Option<Box<Data>>,
    error: Option<Box<Error>>,
    route: Box<Route>,
}

impl Drop for Builder {
    fn drop(&mut self) {
        // SAFETY: the builder was made by AAudio_createStreamBuilder and is deleted once.
        unsafe { ffi::AAudioStreamBuilder_delete(self.raw) };
    }
}

impl Builder {
    pub(crate) fn new() -> Result<Self, Failed> {
        let mut raw = std::ptr::null_mut();
        // SAFETY: AAudio writes a new builder to `raw`.
        check(unsafe { ffi::AAudio_createStreamBuilder(&mut raw) })?;
        Ok(Builder { raw, data: None, error: None, route: Box::new(Route(AtomicI32::new(0))) })
    }

    /// Output, float, `channels` at `rate` Hz, `sharing` and `performance` as AAudio numbers them, for music.
    pub(crate) fn output(self, channels: i32, rate: i32, sharing: i32, performance: i32) -> Self {
        // SAFETY: setters on a live builder with values AAudio defines.
        unsafe {
            ffi::AAudioStreamBuilder_setDirection(self.raw, DIRECTION_OUTPUT);
            ffi::AAudioStreamBuilder_setFormat(self.raw, FORMAT_FLOAT);
            ffi::AAudioStreamBuilder_setChannelCount(self.raw, channels);
            ffi::AAudioStreamBuilder_setSampleRate(self.raw, rate);
            ffi::AAudioStreamBuilder_setSharingMode(self.raw, sharing);
            ffi::AAudioStreamBuilder_setPerformanceMode(self.raw, performance);
            ffi::AAudioStreamBuilder_setUsage(self.raw, USAGE_MEDIA);
            ffi::AAudioStreamBuilder_setContentType(self.raw, CONTENT_MUSIC);
        }
        self
    }

    pub(crate) fn frames_per_callback(self, frames: i32) -> Self {
        // SAFETY: a setter on a live builder.
        unsafe { ffi::AAudioStreamBuilder_setFramesPerDataCallback(self.raw, frames) };
        self
    }

    /// Never spatialized: a spatializer on the low-latency path adds its own buffer (Oboe #1776; #2421 left
    /// it to apps that want it).
    pub(crate) fn unspatialized(self) -> Self {
        // SAFETY: a setter on a live builder (Android 12L on).
        unsafe { ffi::AAudioStreamBuilder_setSpatializationBehavior(self.raw, SPATIALIZATION_NEVER) };
        self
    }

    pub(crate) fn data_callback(mut self, f: Data) -> Self {
        let mut boxed = Box::new(f);
        let user = (&mut *boxed as *mut Data).cast::<c_void>();
        // SAFETY: the box lives in the stream as long as AAudio may call back with it.
        unsafe { ffi::AAudioStreamBuilder_setDataCallback(self.raw, Some(on_data), user) };
        self.data = Some(boxed);
        self
    }

    pub(crate) fn error_callback(mut self, f: Error) -> Self {
        let mut boxed = Box::new(f);
        let user = (&mut *boxed as *mut Error).cast::<c_void>();
        // SAFETY: as for the data callback.
        unsafe { ffi::AAudioStreamBuilder_setErrorCallback(self.raw, Some(on_error), user) };
        self.error = Some(boxed);
        self
    }

    pub(crate) fn open(mut self) -> Result<Stream, Failed> {
        static ROUTING: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        let at = *ROUTING.get_or_init(|| symbol(c"AAudioStreamBuilder_setRoutingChangedCallback"));
        if at != 0 {
            type Set = unsafe extern "C" fn(*mut ffi::AAudioStreamBuilder, RoutingCallback, *mut c_void);
            let user = (&*self.route as *const Route).cast_mut().cast::<c_void>();
            // SAFETY: Android 17's setter, this signature; the route lives in the stream.
            unsafe { std::mem::transmute::<usize, Set>(at)(self.raw, on_route, user) };
        }
        let mut raw = std::ptr::null_mut();
        // SAFETY: AAudio writes the opened stream to `raw`.
        check(unsafe { ffi::AAudioStreamBuilder_openStream(self.raw, &mut raw) })?;
        let route = std::mem::replace(&mut self.route, Box::new(Route(AtomicI32::new(0))));
        let stream = Stream { inner: StreamRef { raw }, _data: self.data.take(), _error: self.error.take(), route };
        stream.route.0.store(stream.device_id(), Ordering::Relaxed);
        Ok(stream)
    }
}

unsafe extern "C" fn on_data(stream: *mut ffi::AAudioStream, user: *mut c_void, data: *mut c_void, n: i32) -> i32 {
    // SAFETY: `user` is the stream's data box, called on AAudio's one callback thread.
    let f = unsafe { &mut *user.cast::<Data>() };
    if f(&StreamRef { raw: stream }, data, n) {
        CONTINUE
    } else {
        STOP
    }
}

unsafe extern "C" fn on_error(stream: *mut ffi::AAudioStream, user: *mut c_void, error: i32) {
    // SAFETY: `user` is the stream's error box; AAudio calls it from one thread.
    let f = unsafe { &mut *user.cast::<Error>() };
    f(&StreamRef { raw: stream }, error);
}

unsafe extern "C" fn on_route(_: *mut ffi::AAudioStream, user: *mut c_void, ids: *const i32, n: i32) {
    let id = if ids.is_null() || n < 1 {
        0
    } else {
        // SAFETY: AAudio passes `n` device ids.
        unsafe { *ids }
    };
    // SAFETY: `user` is the stream's route, alive while the stream is.
    unsafe { &*user.cast::<Route>() }.0.store(id, Ordering::Relaxed);
}

/// A stream as AAudio's calls see it.
pub(crate) struct StreamRef {
    raw: *mut ffi::AAudioStream,
}

// SAFETY: AAudio's stream calls are safe from any thread; the stream is closed only by its owner.
unsafe impl Send for StreamRef {}
// SAFETY: as above.
unsafe impl Sync for StreamRef {}

// SAFETY (every call below): the stream is open while a StreamRef to it exists.
impl StreamRef {
    pub(crate) fn frames_per_burst(&self) -> i32 {
        unsafe { ffi::AAudioStream_getFramesPerBurst(self.raw) }
    }
    pub(crate) fn buffer_capacity_in_frames(&self) -> i32 {
        unsafe { ffi::AAudioStream_getBufferCapacityInFrames(self.raw) }
    }
    pub(crate) fn buffer_size_in_frames(&self) -> i32 {
        unsafe { ffi::AAudioStream_getBufferSizeInFrames(self.raw) }
    }
    pub(crate) fn set_buffer_size_in_frames(&self, frames: i32) -> Result<i32, Failed> {
        check(unsafe { ffi::AAudioStream_setBufferSizeInFrames(self.raw, frames) })
    }
    pub(crate) fn x_run_count(&self) -> i32 {
        unsafe { ffi::AAudioStream_getXRunCount(self.raw) }
    }
    pub(crate) fn sharing_mode(&self) -> i32 {
        unsafe { ffi::AAudioStream_getSharingMode(self.raw) }
    }
    pub(crate) fn performance_mode(&self) -> i32 {
        unsafe { ffi::AAudioStream_getPerformanceMode(self.raw) }
    }
    pub(crate) fn sample_rate(&self) -> i32 {
        unsafe { ffi::AAudioStream_getSampleRate(self.raw) }
    }
    pub(crate) fn channel_count(&self) -> i32 {
        unsafe { ffi::AAudioStream_getChannelCount(self.raw) }
    }
    pub(crate) fn device_id(&self) -> i32 {
        unsafe { ffi::AAudioStream_getDeviceId(self.raw) }
    }
    pub(crate) fn state(&self) -> i32 {
        unsafe { ffi::AAudioStream_getState(self.raw) }
    }
    pub(crate) fn frames_written(&self) -> i64 {
        unsafe { ffi::AAudioStream_getFramesWritten(self.raw) }
    }
    /// The frame last heard and when, on the monotonic clock.
    pub(crate) fn timestamp(&self) -> Option<(i64, i64)> {
        let (mut frame, mut ns) = (0, 0);
        let r = unsafe { ffi::AAudioStream_getTimestamp(self.raw, libc::CLOCK_MONOTONIC, &mut frame, &mut ns) };
        (r == 0).then_some((frame, ns))
    }
    /// Whether the stream writes straight into the hardware's buffer; None where Android does not say.
    pub(crate) fn mmap(&self) -> Option<bool> {
        static IS_MMAP: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        let at = *IS_MMAP.get_or_init(|| symbol(c"AAudioStream_isMMapUsed"));
        (at != 0).then(|| {
            type IsMmap = unsafe extern "C" fn(*mut ffi::AAudioStream) -> bool;
            unsafe { std::mem::transmute::<usize, IsMmap>(at)(self.raw) }
        })
    }
    pub(crate) fn request_start(&self) -> Result<i32, Failed> {
        check(unsafe { ffi::AAudioStream_requestStart(self.raw) })
    }
    pub(crate) fn request_pause(&self) -> Result<i32, Failed> {
        check(unsafe { ffi::AAudioStream_requestPause(self.raw) })
    }
    pub(crate) fn request_stop(&self) -> Result<i32, Failed> {
        check(unsafe { ffi::AAudioStream_requestStop(self.raw) })
    }
}

/// An open stream, closed when dropped.
pub(crate) struct Stream {
    inner: StreamRef,
    _data: Option<Box<Data>>,
    _error: Option<Box<Error>>,
    route: Box<Route>,
}

impl Stream {
    /// The device the stream plays on now: as its routing callback said on Android 17, else as AAudio says.
    pub(crate) fn current_device(&self) -> i32 {
        match self.route.0.load(Ordering::Relaxed) {
            0 => self.device_id(),
            id => id,
        }
    }
}

impl std::ops::Deref for Stream {
    type Target = StreamRef;
    fn deref(&self) -> &StreamRef {
        &self.inner
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // Stopped first, and a running one given a burst (10 to 100 ms) to finish its last callback before it is
        // closed, as Oboe does: closing under a callback in flight crashes some phones' legacy path.
        let running = !matches!(self.state(), STATE_OPEN | STATE_PAUSED | STATE_FLUSHED | STATE_STOPPED);
        let _ = self.request_stop();
        if running {
            std::thread::sleep(close_delay(self.frames_per_burst(), self.sample_rate()));
        }
        // SAFETY: closed once; AAudio calls back no more after close returns, so the boxes go after it.
        unsafe { ffi::AAudioStream_close(self.inner.raw) };
    }
}

/// The device a new output stream would open on now, for a stream paused while the route may have changed
/// (Oboe #1862: a paused memory-mapped stream is not told). Opens and closes a shared stream without starting it.
pub(crate) fn probe_device(channels: i32, rate: i32) -> Option<i32> {
    let s = Builder::new().ok()?.output(channels, rate, SHARING_SHARED, PERFORMANCE_LOW_LATENCY).open().ok()?;
    Some(s.device_id())
}
