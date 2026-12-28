//! The C calls of libandroid, libnativewindow, libmediandk and liblog the app makes, declared from the NDK
//! headers' documented signatures. Only what is called is here.

use std::ffi::{c_char, c_int, c_long, c_void};

macro_rules! opaque {
    ($($name:ident),* $(,)?) => {$(
        /// An object the system owns, seen only through a pointer.
        #[repr(C)]
        #[derive(Debug)]
        pub struct $name {
            _private: [u8; 0],
            _not_send: std::marker::PhantomData<(*mut u8, std::marker::PhantomPinned)>,
        }
    )*};
}

opaque!(
    ANativeWindow,
    AHardwareBuffer,
    ALooper,
    AInputQueue,
    AInputEvent,
    AConfiguration,
    AAssetManager,
    AAsset,
    AAssetDir,
    ASensorManager,
    ASensor,
    ASensorEventQueue,
    AChoreographer,
    AMediaFormat,
    AMediaCodec,
    AMediaCrypto,
    AMediaExtractor,
    AMediaDataSource,
    AImageReader,
    AImage,
);

/// `native_activity.h`: the activity as the system hands it to the app.
#[repr(C)]
#[derive(Debug)]
pub struct ANativeActivity {
    pub callbacks: *mut ANativeActivityCallbacks,
    pub vm: *mut c_void,
    pub env: *mut c_void,
    pub clazz: *mut c_void,
    pub internal_data_path: *const c_char,
    pub external_data_path: *const c_char,
    pub sdk_version: i32,
    pub instance: *mut c_void,
    pub asset_manager: *mut AAssetManager,
    pub obb_path: *const c_char,
}

type Activity = *mut ANativeActivity;

/// `native_activity.h`: what the system calls on the activity's own (Java main) thread, in this order.
#[repr(C)]
#[derive(Debug, Default)]
pub struct ANativeActivityCallbacks {
    pub on_start: Option<unsafe extern "C" fn(Activity)>,
    pub on_resume: Option<unsafe extern "C" fn(Activity)>,
    pub on_save_instance_state: Option<unsafe extern "C" fn(Activity, *mut usize) -> *mut c_void>,
    pub on_pause: Option<unsafe extern "C" fn(Activity)>,
    pub on_stop: Option<unsafe extern "C" fn(Activity)>,
    pub on_destroy: Option<unsafe extern "C" fn(Activity)>,
    pub on_window_focus_changed: Option<unsafe extern "C" fn(Activity, c_int)>,
    pub on_native_window_created: Option<unsafe extern "C" fn(Activity, *mut ANativeWindow)>,
    pub on_native_window_resized: Option<unsafe extern "C" fn(Activity, *mut ANativeWindow)>,
    pub on_native_window_redraw_needed: Option<unsafe extern "C" fn(Activity, *mut ANativeWindow)>,
    pub on_native_window_destroyed: Option<unsafe extern "C" fn(Activity, *mut ANativeWindow)>,
    pub on_input_queue_created: Option<unsafe extern "C" fn(Activity, *mut AInputQueue)>,
    pub on_input_queue_destroyed: Option<unsafe extern "C" fn(Activity, *mut AInputQueue)>,
    pub on_content_rect_changed: Option<unsafe extern "C" fn(Activity, *const ARect)>,
    pub on_configuration_changed: Option<unsafe extern "C" fn(Activity)>,
    pub on_low_memory: Option<unsafe extern "C" fn(Activity)>,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ARect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// `hardware_buffer.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct AHardwareBufferDesc {
    pub width: u32,
    pub height: u32,
    pub layers: u32,
    pub format: u32,
    pub usage: u64,
    pub stride: u32,
    pub rfu0: u32,
    pub rfu1: u64,
}

/// `sensor.h`: one reading; `data` holds the union's floats (an accelerometer's x, y, z first).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ASensorEvent {
    pub version: i32,
    pub sensor: i32,
    pub kind: i32,
    pub reserved0: i32,
    pub timestamp: i64,
    pub data: [f32; 16],
    pub flags: u32,
    pub reserved1: [i32; 3],
}

/// `NdkMediaCodec.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct AMediaCodecBufferInfo {
    pub offset: i32,
    pub size: i32,
    pub presentation_time_us: i64,
    pub flags: u32,
}

/// `NdkImage.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct AImageCropRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

pub type LooperCallback = Option<unsafe extern "C" fn(c_int, c_int, *mut c_void) -> c_int>;
pub type FrameCallback64 = Option<unsafe extern "C" fn(i64, *mut c_void)>;
pub type DataSourceReadAt = Option<unsafe extern "C" fn(*mut c_void, i64, *mut c_void, usize) -> isize>;
pub type DataSourceGetSize = Option<unsafe extern "C" fn(*mut c_void) -> isize>;
pub type DataSourceClose = Option<unsafe extern "C" fn(*mut c_void)>;

pub const ALOOPER_PREPARE_ALLOW_NON_CALLBACKS: c_int = 1;
pub const ALOOPER_POLL_WAKE: c_int = -1;
pub const ALOOPER_POLL_CALLBACK: c_int = -2;
pub const ALOOPER_POLL_TIMEOUT: c_int = -3;
pub const ALOOPER_POLL_ERROR: c_int = -4;
pub const ALOOPER_EVENT_INPUT: c_int = 1;

pub const AINPUT_EVENT_TYPE_KEY: i32 = 1;
pub const AINPUT_EVENT_TYPE_MOTION: i32 = 2;

pub const ASENSOR_TYPE_ACCELEROMETER: c_int = 1;

pub const AMEDIA_OK: i32 = 0;
pub const AMEDIA_IMGREADER_NO_BUFFER_AVAILABLE: i32 = -30001;
pub const AMEDIA_IMGREADER_MAX_IMAGES_ACQUIRED: i32 = -30002;
pub const AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM: u32 = 4;
pub const AMEDIACODEC_INFO_TRY_AGAIN_LATER: isize = -1;
pub const AMEDIACODEC_INFO_OUTPUT_FORMAT_CHANGED: isize = -2;
pub const AMEDIACODEC_INFO_OUTPUT_BUFFERS_CHANGED: isize = -3;
pub const AMEDIAEXTRACTOR_SEEK_PREVIOUS_SYNC: i32 = 0;
pub const AASSET_MODE_STREAMING: c_int = 2;

#[link(name = "android")]
unsafe extern "C" {
    pub fn ANativeWindow_acquire(window: *mut ANativeWindow);
    pub fn ANativeWindow_release(window: *mut ANativeWindow);
    pub fn ANativeWindow_getWidth(window: *mut ANativeWindow) -> i32;
    pub fn ANativeWindow_getHeight(window: *mut ANativeWindow) -> i32;
    pub fn ANativeWindow_setBuffersGeometry(window: *mut ANativeWindow, width: i32, height: i32, format: i32) -> i32;
    pub fn ANativeWindow_setFrameRateWithChangeStrategy(
        window: *mut ANativeWindow,
        rate: f32,
        compatibility: i8,
        strategy: i8,
    ) -> i32;

    pub fn ALooper_prepare(opts: c_int) -> *mut ALooper;
    pub fn ALooper_acquire(looper: *mut ALooper);
    pub fn ALooper_release(looper: *mut ALooper);
    pub fn ALooper_wake(looper: *mut ALooper);
    pub fn ALooper_pollOnce(timeout_ms: c_int, fd: *mut c_int, events: *mut c_int, data: *mut *mut c_void) -> c_int;
    pub fn ALooper_addFd(
        looper: *mut ALooper,
        fd: c_int,
        ident: c_int,
        events: c_int,
        callback: LooperCallback,
        data: *mut c_void,
    ) -> c_int;
    pub fn ALooper_removeFd(looper: *mut ALooper, fd: c_int) -> c_int;

    pub fn AInputQueue_attachLooper(
        queue: *mut AInputQueue,
        looper: *mut ALooper,
        ident: c_int,
        callback: LooperCallback,
        data: *mut c_void,
    );
    pub fn AInputQueue_detachLooper(queue: *mut AInputQueue);
    pub fn AInputQueue_getEvent(queue: *mut AInputQueue, event: *mut *mut AInputEvent) -> i32;
    pub fn AInputQueue_preDispatchEvent(queue: *mut AInputQueue, event: *mut AInputEvent) -> i32;
    pub fn AInputQueue_finishEvent(queue: *mut AInputQueue, event: *mut AInputEvent, handled: c_int);

    pub fn AInputEvent_getType(event: *const AInputEvent) -> i32;
    pub fn AInputEvent_getDeviceId(event: *const AInputEvent) -> i32;
    pub fn AKeyEvent_getAction(event: *const AInputEvent) -> i32;
    pub fn AKeyEvent_getKeyCode(event: *const AInputEvent) -> i32;
    pub fn AKeyEvent_getMetaState(event: *const AInputEvent) -> i32;
    pub fn AKeyEvent_getRepeatCount(event: *const AInputEvent) -> i32;
    pub fn AKeyEvent_getDownTime(event: *const AInputEvent) -> i64;
    pub fn AKeyEvent_getEventTime(event: *const AInputEvent) -> i64;
    pub fn AMotionEvent_getAction(event: *const AInputEvent) -> i32;
    pub fn AMotionEvent_getMetaState(event: *const AInputEvent) -> i32;
    pub fn AMotionEvent_getButtonState(event: *const AInputEvent) -> i32;
    pub fn AMotionEvent_getEventTime(event: *const AInputEvent) -> i64;
    pub fn AMotionEvent_getPointerCount(event: *const AInputEvent) -> usize;
    pub fn AMotionEvent_getPointerId(event: *const AInputEvent, index: usize) -> i32;
    pub fn AMotionEvent_getToolType(event: *const AInputEvent, index: usize) -> i32;
    pub fn AMotionEvent_getX(event: *const AInputEvent, index: usize) -> f32;
    pub fn AMotionEvent_getY(event: *const AInputEvent, index: usize) -> f32;
    pub fn AMotionEvent_getAxisValue(event: *const AInputEvent, axis: i32, index: usize) -> f32;

    pub fn AConfiguration_new() -> *mut AConfiguration;
    pub fn AConfiguration_delete(config: *mut AConfiguration);
    pub fn AConfiguration_fromAssetManager(config: *mut AConfiguration, assets: *mut AAssetManager);
    pub fn AConfiguration_getDensity(config: *mut AConfiguration) -> i32;

    pub fn AAssetManager_open(assets: *mut AAssetManager, name: *const c_char, mode: c_int) -> *mut AAsset;
    pub fn AAssetManager_openDir(assets: *mut AAssetManager, name: *const c_char) -> *mut AAssetDir;
    pub fn AAssetDir_getNextFileName(dir: *mut AAssetDir) -> *const c_char;
    pub fn AAssetDir_close(dir: *mut AAssetDir);
    pub fn AAsset_read(asset: *mut AAsset, buf: *mut c_void, count: usize) -> c_int;
    pub fn AAsset_getLength64(asset: *mut AAsset) -> i64;
    pub fn AAsset_close(asset: *mut AAsset);

    pub fn ASensorManager_getInstance() -> *mut ASensorManager;
    pub fn ASensorManager_getDefaultSensor(manager: *mut ASensorManager, kind: c_int) -> *const ASensor;
    pub fn ASensorManager_createEventQueue(
        manager: *mut ASensorManager,
        looper: *mut ALooper,
        ident: c_int,
        callback: LooperCallback,
        data: *mut c_void,
    ) -> *mut ASensorEventQueue;
    pub fn ASensorEventQueue_enableSensor(queue: *mut ASensorEventQueue, sensor: *const ASensor) -> c_int;
    pub fn ASensorEventQueue_disableSensor(queue: *mut ASensorEventQueue, sensor: *const ASensor) -> c_int;
    pub fn ASensorEventQueue_setEventRate(queue: *mut ASensorEventQueue, sensor: *const ASensor, usec: i32) -> c_int;
    pub fn ASensorEventQueue_getEvents(queue: *mut ASensorEventQueue, events: *mut ASensorEvent, count: usize)
    -> isize;

    pub fn AChoreographer_getInstance() -> *mut AChoreographer;
    pub fn AChoreographer_postFrameCallbackDelayed64(
        choreographer: *mut AChoreographer,
        callback: FrameCallback64,
        data: *mut c_void,
        delay_ms: u32,
    );
}

#[link(name = "nativewindow")]
unsafe extern "C" {
    pub fn AHardwareBuffer_describe(buffer: *const AHardwareBuffer, desc: *mut AHardwareBufferDesc);
}

#[link(name = "mediandk")]
unsafe extern "C" {
    pub fn AMediaFormat_new() -> *mut AMediaFormat;
    pub fn AMediaFormat_delete(format: *mut AMediaFormat) -> i32;
    pub fn AMediaFormat_toString(format: *mut AMediaFormat) -> *const c_char;
    pub fn AMediaFormat_getInt32(format: *mut AMediaFormat, name: *const c_char, out: *mut i32) -> bool;
    pub fn AMediaFormat_getInt64(format: *mut AMediaFormat, name: *const c_char, out: *mut i64) -> bool;
    pub fn AMediaFormat_getString(format: *mut AMediaFormat, name: *const c_char, out: *mut *const c_char) -> bool;
    pub fn AMediaFormat_getBuffer(
        format: *mut AMediaFormat,
        name: *const c_char,
        data: *mut *mut c_void,
        size: *mut usize,
    ) -> bool;
    pub fn AMediaFormat_getRect(
        format: *mut AMediaFormat,
        name: *const c_char,
        left: *mut i32,
        top: *mut i32,
        right: *mut i32,
        bottom: *mut i32,
    ) -> bool;
    pub fn AMediaFormat_setInt32(format: *mut AMediaFormat, name: *const c_char, value: i32);
    pub fn AMediaFormat_setString(format: *mut AMediaFormat, name: *const c_char, value: *const c_char);
    pub fn AMediaFormat_setBuffer(format: *mut AMediaFormat, name: *const c_char, data: *const c_void, size: usize);

    pub fn AMediaCodec_createDecoderByType(mime: *const c_char) -> *mut AMediaCodec;
    pub fn AMediaCodec_delete(codec: *mut AMediaCodec) -> i32;
    pub fn AMediaCodec_getName(codec: *mut AMediaCodec, name: *mut *mut c_char) -> i32;
    pub fn AMediaCodec_releaseName(codec: *mut AMediaCodec, name: *mut c_char);
    pub fn AMediaCodec_configure(
        codec: *mut AMediaCodec,
        format: *const AMediaFormat,
        surface: *mut ANativeWindow,
        crypto: *mut AMediaCrypto,
        flags: u32,
    ) -> i32;
    pub fn AMediaCodec_start(codec: *mut AMediaCodec) -> i32;
    pub fn AMediaCodec_stop(codec: *mut AMediaCodec) -> i32;
    pub fn AMediaCodec_flush(codec: *mut AMediaCodec) -> i32;
    pub fn AMediaCodec_getInputBuffer(codec: *mut AMediaCodec, index: usize, size: *mut usize) -> *mut u8;
    pub fn AMediaCodec_getOutputBuffer(codec: *mut AMediaCodec, index: usize, size: *mut usize) -> *mut u8;
    pub fn AMediaCodec_dequeueInputBuffer(codec: *mut AMediaCodec, timeout_us: i64) -> isize;
    pub fn AMediaCodec_queueInputBuffer(
        codec: *mut AMediaCodec,
        index: usize,
        offset: c_long,
        size: usize,
        time_us: u64,
        flags: u32,
    ) -> i32;
    pub fn AMediaCodec_dequeueOutputBuffer(
        codec: *mut AMediaCodec,
        info: *mut AMediaCodecBufferInfo,
        timeout_us: i64,
    ) -> isize;
    pub fn AMediaCodec_getOutputFormat(codec: *mut AMediaCodec) -> *mut AMediaFormat;
    pub fn AMediaCodec_getBufferFormat(codec: *mut AMediaCodec, index: usize) -> *mut AMediaFormat;
    pub fn AMediaCodec_releaseOutputBuffer(codec: *mut AMediaCodec, index: usize, render: bool) -> i32;

    pub fn AMediaExtractor_new() -> *mut AMediaExtractor;
    pub fn AMediaExtractor_delete(extractor: *mut AMediaExtractor) -> i32;
    pub fn AMediaExtractor_setDataSourceFd(extractor: *mut AMediaExtractor, fd: c_int, offset: i64, length: i64)
    -> i32;
    pub fn AMediaExtractor_setDataSourceCustom(extractor: *mut AMediaExtractor, source: *mut AMediaDataSource) -> i32;
    pub fn AMediaExtractor_getTrackCount(extractor: *mut AMediaExtractor) -> usize;
    pub fn AMediaExtractor_getTrackFormat(extractor: *mut AMediaExtractor, index: usize) -> *mut AMediaFormat;
    pub fn AMediaExtractor_selectTrack(extractor: *mut AMediaExtractor, index: usize) -> i32;
    pub fn AMediaExtractor_readSampleData(extractor: *mut AMediaExtractor, buf: *mut u8, capacity: usize) -> isize;
    pub fn AMediaExtractor_getSampleTime(extractor: *mut AMediaExtractor) -> i64;
    pub fn AMediaExtractor_advance(extractor: *mut AMediaExtractor) -> bool;
    pub fn AMediaExtractor_seekTo(extractor: *mut AMediaExtractor, at_us: i64, mode: i32) -> i32;

    pub fn AMediaDataSource_new() -> *mut AMediaDataSource;
    pub fn AMediaDataSource_delete(source: *mut AMediaDataSource);
    pub fn AMediaDataSource_setUserdata(source: *mut AMediaDataSource, data: *mut c_void);
    pub fn AMediaDataSource_setReadAt(source: *mut AMediaDataSource, read: DataSourceReadAt);
    pub fn AMediaDataSource_setGetSize(source: *mut AMediaDataSource, size: DataSourceGetSize);
    pub fn AMediaDataSource_setClose(source: *mut AMediaDataSource, close: DataSourceClose);

    pub fn AImageReader_new(w: i32, h: i32, format: i32, max_images: i32, out: *mut *mut AImageReader) -> i32;
    pub fn AImageReader_newWithUsage(
        w: i32,
        h: i32,
        format: i32,
        usage: u64,
        max_images: i32,
        out: *mut *mut AImageReader,
    ) -> i32;
    pub fn AImageReader_delete(reader: *mut AImageReader);
    pub fn AImageReader_getWindow(reader: *mut AImageReader, out: *mut *mut ANativeWindow) -> i32;
    pub fn AImageReader_acquireLatestImage(reader: *mut AImageReader, out: *mut *mut AImage) -> i32;

    pub fn AImage_delete(image: *mut AImage);
    pub fn AImage_getWidth(image: *const AImage, out: *mut i32) -> i32;
    pub fn AImage_getHeight(image: *const AImage, out: *mut i32) -> i32;
    pub fn AImage_getCropRect(image: *const AImage, out: *mut AImageCropRect) -> i32;
    pub fn AImage_getPlaneRowStride(image: *const AImage, plane: c_int, out: *mut i32) -> i32;
    pub fn AImage_getPlaneData(image: *const AImage, plane: c_int, data: *mut *mut u8, len: *mut c_int) -> i32;
    pub fn AImage_getHardwareBuffer(image: *const AImage, out: *mut *mut AHardwareBuffer) -> i32;
}

#[link(name = "log")]
unsafe extern "C" {
    pub fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}
