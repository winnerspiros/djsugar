//! The phone's codecs, formats and image readers (libmediandk), each object owned and freed once.

use std::ffi::{CStr, CString, c_char};
use std::fmt;
use std::mem::MaybeUninit;
use std::ptr::NonNull;
use std::time::Duration;

use crate::sys;
use crate::window::NativeWindow;

/// A media call that failed, by its `media_status_t`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaError(pub i32);

impl fmt::Display for MediaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self.0 {
            -10000 => "unknown error",
            -10001 => "malformed",
            -10002 => "unsupported",
            -10003 => "invalid object",
            -10004 => "invalid parameter",
            -10005 => "invalid operation",
            -10006 => "end of stream",
            -10007 => "I/O error",
            -10008 => "would block",
            -30001 => "no buffer available",
            -30002 => "max images acquired",
            _ => "media error",
        };
        write!(f, "{name} ({})", self.0)
    }
}

impl std::error::Error for MediaError {}

pub type Result<T> = std::result::Result<T, MediaError>;

fn check(status: i32) -> Result<()> {
    if status == sys::AMEDIA_OK { Ok(()) } else { Err(MediaError(status)) }
}

fn name(key: &str) -> CString {
    CString::new(key).unwrap_or_default()
}

/// A set of keys and values describing a track or a codec's output (`AMediaFormat`).
#[derive(Debug)]
pub struct MediaFormat(NonNull<sys::AMediaFormat>);

// SAFETY: a format is plain data the NDK guards per object; it is used from one thread at a time.
unsafe impl Send for MediaFormat {}

impl Default for MediaFormat {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaFormat {
    pub fn new() -> Self {
        // SAFETY: a new format, owned by the value returned.
        let raw = unsafe { sys::AMediaFormat_new() };
        Self(NonNull::new(raw).unwrap_or_else(|| std::process::abort()))
    }

    /// Takes ownership of a format the NDK made for the caller.
    /// # Safety
    /// `ptr` is a live format nobody else deletes.
    pub unsafe fn from_ptr(ptr: NonNull<sys::AMediaFormat>) -> Self {
        Self(ptr)
    }

    pub fn as_ptr(&self) -> *mut sys::AMediaFormat {
        self.0.as_ptr()
    }

    pub fn i32(&self, key: &str) -> Option<i32> {
        let mut v = 0;
        // SAFETY: a live format and a terminated key.
        unsafe { sys::AMediaFormat_getInt32(self.as_ptr(), name(key).as_ptr(), &mut v) }.then_some(v)
    }

    pub fn i64(&self, key: &str) -> Option<i64> {
        let mut v = 0;
        // SAFETY: as above.
        unsafe { sys::AMediaFormat_getInt64(self.as_ptr(), name(key).as_ptr(), &mut v) }.then_some(v)
    }

    /// The rectangle under `key`, as left, top, right and bottom (inclusive).
    pub fn rect(&self, key: &str) -> Option<(i32, i32, i32, i32)> {
        let (mut l, mut t, mut r, mut b) = (0, 0, 0, 0);
        // SAFETY: a live format and a terminated key, writing to locals.
        let found =
            unsafe { sys::AMediaFormat_getRect(self.as_ptr(), name(key).as_ptr(), &mut l, &mut t, &mut r, &mut b) };
        found.then_some((l, t, r, b))
    }

    /// The string under `key`; it lives in the format until the next string is asked for.
    pub fn str(&mut self, key: &str) -> Option<&str> {
        let mut v: *const c_char = std::ptr::null();
        // SAFETY: as above; the string is the format's own, valid while `self` is borrowed mutably.
        let found = unsafe { sys::AMediaFormat_getString(self.as_ptr(), name(key).as_ptr(), &mut v) };
        if !found || v.is_null() {
            return None;
        }
        // SAFETY: a terminated string the format holds.
        unsafe { CStr::from_ptr(v) }.to_str().ok()
    }

    /// The bytes under `key`, held by the format.
    pub fn buffer(&self, key: &str) -> Option<&[u8]> {
        let (mut data, mut size) = (std::ptr::null_mut(), 0);
        // SAFETY: as above; the bytes live as long as the format.
        let found = unsafe { sys::AMediaFormat_getBuffer(self.as_ptr(), name(key).as_ptr(), &mut data, &mut size) };
        if !found || data.is_null() {
            return None;
        }
        // SAFETY: `size` bytes at `data`, owned by the format.
        Some(unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) })
    }

    pub fn set_i32(&mut self, key: &str, value: i32) {
        // SAFETY: a live format and a terminated key.
        unsafe { sys::AMediaFormat_setInt32(self.as_ptr(), name(key).as_ptr(), value) };
    }

    pub fn set_str(&mut self, key: &str, value: &str) {
        let value = CString::new(value).unwrap_or_default();
        // SAFETY: as above; the format copies the string.
        unsafe { sys::AMediaFormat_setString(self.as_ptr(), name(key).as_ptr(), value.as_ptr()) };
    }

    pub fn set_buffer(&mut self, key: &str, value: &[u8]) {
        // SAFETY: as above; the format copies the bytes.
        unsafe { sys::AMediaFormat_setBuffer(self.as_ptr(), name(key).as_ptr(), value.as_ptr().cast(), value.len()) };
    }
}

impl fmt::Display for MediaFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // SAFETY: the text is the format's own, terminated.
        let text = unsafe { sys::AMediaFormat_toString(self.as_ptr()) };
        if text.is_null() {
            return f.write_str("{}");
        }
        // SAFETY: as above.
        f.write_str(&unsafe { CStr::from_ptr(text) }.to_string_lossy())
    }
}

impl Drop for MediaFormat {
    fn drop(&mut self) {
        // SAFETY: owned, deleted once.
        unsafe { sys::AMediaFormat_delete(self.as_ptr()) };
    }
}

/// Which way a codec runs; the app only decodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCodecDirection {
    Decoder,
}

/// A decoder the phone has (`AMediaCodec`).
#[derive(Debug)]
pub struct MediaCodec(NonNull<sys::AMediaCodec>);

// SAFETY: MediaCodec's calls may come from any thread; this one is used by one at a time.
unsafe impl Send for MediaCodec {}

/// An input buffer handed out by [`MediaCodec::dequeue_input_buffer`], to fill and queue.
#[derive(Debug)]
pub struct InputBuffer<'a> {
    codec: &'a MediaCodec,
    index: usize,
}

/// An output buffer handed out by [`MediaCodec::dequeue_output_buffer`], to read and release.
#[derive(Debug)]
pub struct OutputBuffer<'a> {
    codec: &'a MediaCodec,
    index: usize,
    info: BufferInfo,
}

/// Where in an output buffer its data lies, when it plays and how it ends.
#[derive(Debug, Clone, Copy)]
pub struct BufferInfo(sys::AMediaCodecBufferInfo);

impl BufferInfo {
    pub fn offset(&self) -> i32 {
        self.0.offset
    }
    pub fn size(&self) -> i32 {
        self.0.size
    }
    pub fn presentation_time_us(&self) -> i64 {
        self.0.presentation_time_us
    }
    pub fn flags(&self) -> u32 {
        self.0.flags
    }
}

#[derive(Debug)]
pub enum DequeuedInputBufferResult<'a> {
    Buffer(InputBuffer<'a>),
    TryAgainLater,
}

#[derive(Debug)]
pub enum DequeuedOutputBufferInfoResult<'a> {
    Buffer(OutputBuffer<'a>),
    TryAgainLater,
    OutputFormatChanged,
    OutputBuffersChanged,
}

fn micros(wait: Duration) -> i64 {
    i64::try_from(wait.as_micros()).unwrap_or(i64::MAX)
}

impl MediaCodec {
    /// The phone's preferred decoder of `mime`, if it has one.
    pub fn from_decoder_type(mime: &str) -> Option<Self> {
        let mime = CString::new(mime).ok()?;
        // SAFETY: a terminated type; the codec returned is owned here.
        NonNull::new(unsafe { sys::AMediaCodec_createDecoderByType(mime.as_ptr()) }).map(Self)
    }

    fn raw(&self) -> *mut sys::AMediaCodec {
        self.0.as_ptr()
    }

    /// The codec's own name, such as `c2.android.aac.decoder`.
    pub fn name(&self) -> Result<String> {
        let mut out = std::ptr::null_mut();
        // SAFETY: the codec writes a name it owns, given back to it below.
        check(unsafe { sys::AMediaCodec_getName(self.raw(), &mut out) })?;
        if out.is_null() {
            return Err(MediaError(-10000));
        }
        // SAFETY: a terminated name, released once after it is copied.
        let name = unsafe { CStr::from_ptr(out) }.to_string_lossy().into_owned();
        // SAFETY: the name the codec gave, released once.
        unsafe { sys::AMediaCodec_releaseName(self.raw(), out) };
        Ok(name)
    }

    /// Sets the codec up for `format`, drawing to `surface` when given.
    pub fn configure(
        &self,
        format: &MediaFormat,
        surface: Option<&NativeWindow>,
        _: MediaCodecDirection,
    ) -> Result<()> {
        let surface = surface.map_or(std::ptr::null_mut(), NativeWindow::as_ptr);
        // SAFETY: a live codec, format and window (or none); flag 0 asks for a decoder.
        check(unsafe { sys::AMediaCodec_configure(self.raw(), format.as_ptr(), surface, std::ptr::null_mut(), 0) })
    }

    pub fn start(&self) -> Result<()> {
        // SAFETY: a live codec.
        check(unsafe { sys::AMediaCodec_start(self.raw()) })
    }

    pub fn stop(&self) -> Result<()> {
        // SAFETY: a live codec.
        check(unsafe { sys::AMediaCodec_stop(self.raw()) })
    }

    pub fn flush(&self) -> Result<()> {
        // SAFETY: a live codec.
        check(unsafe { sys::AMediaCodec_flush(self.raw()) })
    }

    pub fn output_format(&self) -> MediaFormat {
        // SAFETY: a format made for the caller, owned by the value returned.
        let raw = unsafe { sys::AMediaCodec_getOutputFormat(self.raw()) };
        NonNull::new(raw).map_or_else(MediaFormat::new, MediaFormat)
    }

    pub fn dequeue_input_buffer(&self, wait: Duration) -> Result<DequeuedInputBufferResult<'_>> {
        // SAFETY: a live codec.
        let index = unsafe { sys::AMediaCodec_dequeueInputBuffer(self.raw(), micros(wait)) };
        match index {
            sys::AMEDIACODEC_INFO_TRY_AGAIN_LATER => Ok(DequeuedInputBufferResult::TryAgainLater),
            i if i >= 0 => Ok(DequeuedInputBufferResult::Buffer(InputBuffer { codec: self, index: i as usize })),
            e => Err(MediaError(i32::try_from(e).unwrap_or(-10000))),
        }
    }

    pub fn queue_input_buffer(
        &self,
        buffer: InputBuffer<'_>,
        offset: usize,
        size: usize,
        time_us: u64,
        flags: u32,
    ) -> Result<()> {
        let offset = std::ffi::c_long::try_from(offset).map_err(|_| MediaError(-10004))?;
        // SAFETY: an index this codec handed out, given back once.
        check(unsafe { sys::AMediaCodec_queueInputBuffer(self.raw(), buffer.index, offset, size, time_us, flags) })
    }

    pub fn dequeue_output_buffer(&self, wait: Duration) -> Result<DequeuedOutputBufferInfoResult<'_>> {
        let mut info = sys::AMediaCodecBufferInfo::default();
        // SAFETY: a live codec writing to `info`.
        let index = unsafe { sys::AMediaCodec_dequeueOutputBuffer(self.raw(), &mut info, micros(wait)) };
        Ok(match index {
            sys::AMEDIACODEC_INFO_TRY_AGAIN_LATER => DequeuedOutputBufferInfoResult::TryAgainLater,
            sys::AMEDIACODEC_INFO_OUTPUT_FORMAT_CHANGED => DequeuedOutputBufferInfoResult::OutputFormatChanged,
            sys::AMEDIACODEC_INFO_OUTPUT_BUFFERS_CHANGED => DequeuedOutputBufferInfoResult::OutputBuffersChanged,
            i if i >= 0 => DequeuedOutputBufferInfoResult::Buffer(OutputBuffer {
                codec: self,
                index: i as usize,
                info: BufferInfo(info),
            }),
            e => return Err(MediaError(i32::try_from(e).unwrap_or(-10000))),
        })
    }

    /// Gives an output buffer back, shown on the codec's surface first when `render`.
    pub fn release_output_buffer(&self, buffer: OutputBuffer<'_>, render: bool) -> Result<()> {
        // SAFETY: an index this codec handed out, given back once.
        check(unsafe { sys::AMediaCodec_releaseOutputBuffer(self.raw(), buffer.index, render) })
    }
}

impl Drop for MediaCodec {
    fn drop(&mut self) {
        // SAFETY: owned, deleted once.
        unsafe { sys::AMediaCodec_delete(self.raw()) };
    }
}

impl InputBuffer<'_> {
    /// The room to fill, which the codec has not written.
    pub fn buffer_mut(&mut self) -> &mut [MaybeUninit<u8>] {
        let mut size = 0;
        // SAFETY: an index the codec handed out; its buffer is ours until queued.
        let ptr = unsafe { sys::AMediaCodec_getInputBuffer(self.codec.raw(), self.index, &mut size) };
        if ptr.is_null() {
            return &mut [];
        }
        // SAFETY: `size` bytes at `ptr`, held for this buffer's lifetime.
        unsafe { std::slice::from_raw_parts_mut(ptr.cast::<MaybeUninit<u8>>(), size) }
    }
}

impl OutputBuffer<'_> {
    pub fn info(&self) -> &BufferInfo {
        &self.info
    }

    /// The whole buffer; the data lies where [`BufferInfo`] says. Empty when the codec draws to a surface.
    pub fn buffer(&self) -> &[u8] {
        let mut size = 0;
        // SAFETY: an index the codec handed out; its bytes are readable until released.
        let ptr = unsafe { sys::AMediaCodec_getOutputBuffer(self.codec.raw(), self.index, &mut size) };
        if ptr.is_null() {
            return &[];
        }
        // SAFETY: `size` bytes at `ptr`.
        unsafe { std::slice::from_raw_parts(ptr, size) }
    }

    /// This buffer's own format, as the codec tells it.
    pub fn format(&self) -> MediaFormat {
        // SAFETY: a format made for the caller.
        let raw = unsafe { sys::AMediaCodec_getBufferFormat(self.codec.raw(), self.index) };
        NonNull::new(raw).map_or_else(MediaFormat::new, MediaFormat)
    }
}

/// Pixel layouts an image reader is made for (`AIMAGE_FORMAT_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageFormat(pub i32);

impl ImageFormat {
    pub const PRIVATE: Self = Self(0x22);
    pub const YUV_420_888: Self = Self(0x23);
}

/// What a hardware buffer will be used for (`AHARDWAREBUFFER_USAGE_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HardwareBufferUsage(pub u64);

impl HardwareBufferUsage {
    pub const GPU_SAMPLED_IMAGE: Self = Self(1 << 8);
}

/// Buffers a decoder or camera draws into, read back as images (`AImageReader`).
#[derive(Debug)]
pub struct ImageReader(NonNull<sys::AImageReader>);

// SAFETY: an image reader may be used and deleted from any thread.
unsafe impl Send for ImageReader {}
// SAFETY: as above.
unsafe impl Sync for ImageReader {}

#[derive(Debug)]
pub enum AcquireResult {
    Image(Image),
    NoBufferAvailable,
    MaxImagesAcquired,
}

impl ImageReader {
    pub fn new(w: i32, h: i32, format: ImageFormat, max_images: i32) -> Result<Self> {
        let mut out = std::ptr::null_mut();
        // SAFETY: the reader written to `out` is owned by the value returned.
        check(unsafe { sys::AImageReader_new(w, h, format.0, max_images, &mut out) })?;
        NonNull::new(out).map(Self).ok_or(MediaError(-10000))
    }

    pub fn new_with_usage(
        w: i32,
        h: i32,
        format: ImageFormat,
        usage: HardwareBufferUsage,
        max_images: i32,
    ) -> Result<Self> {
        let mut out = std::ptr::null_mut();
        // SAFETY: as above.
        check(unsafe { sys::AImageReader_newWithUsage(w, h, format.0, usage.0, max_images, &mut out) })?;
        NonNull::new(out).map(Self).ok_or(MediaError(-10000))
    }

    /// The surface to draw into; a reference of its own, so it may outlive this borrow.
    pub fn window(&self) -> Result<NativeWindow> {
        let mut out = std::ptr::null_mut();
        // SAFETY: the reader's own window, acquired once more for the value returned.
        check(unsafe { sys::AImageReader_getWindow(self.0.as_ptr(), &mut out) })?;
        let window = NonNull::new(out).ok_or(MediaError(-10000))?;
        // SAFETY: a live window.
        Ok(unsafe { NativeWindow::clone_from_ptr(window) })
    }

    pub fn acquire_latest_image(&self) -> Result<AcquireResult> {
        let mut out = std::ptr::null_mut();
        // SAFETY: a live reader writing an image owned by the caller.
        let status = unsafe { sys::AImageReader_acquireLatestImage(self.0.as_ptr(), &mut out) };
        match status {
            sys::AMEDIA_IMGREADER_NO_BUFFER_AVAILABLE => Ok(AcquireResult::NoBufferAvailable),
            sys::AMEDIA_IMGREADER_MAX_IMAGES_ACQUIRED => Ok(AcquireResult::MaxImagesAcquired),
            s => {
                check(s)?;
                NonNull::new(out).map(|i| AcquireResult::Image(Image(i))).ok_or(MediaError(-10000))
            }
        }
    }
}

impl Drop for ImageReader {
    fn drop(&mut self) {
        // SAFETY: owned, deleted once.
        unsafe { sys::AImageReader_delete(self.0.as_ptr()) };
    }
}

/// One image from a reader, given back to it when dropped (`AImage`).
#[derive(Debug)]
pub struct Image(NonNull<sys::AImage>);

/// The part of an image that holds the picture.
#[derive(Debug, Clone, Copy, Default)]
pub struct CropRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Image {
    fn raw(&self) -> *const sys::AImage {
        self.0.as_ptr()
    }

    pub fn width(&self) -> Result<i32> {
        let mut v = 0;
        // SAFETY: a live image.
        check(unsafe { sys::AImage_getWidth(self.raw(), &mut v) }).map(|()| v)
    }

    pub fn height(&self) -> Result<i32> {
        let mut v = 0;
        // SAFETY: a live image.
        check(unsafe { sys::AImage_getHeight(self.raw(), &mut v) }).map(|()| v)
    }

    pub fn crop_rect(&self) -> Result<CropRect> {
        let mut r = sys::AImageCropRect::default();
        // SAFETY: a live image.
        check(unsafe { sys::AImage_getCropRect(self.raw(), &mut r) })?;
        Ok(CropRect { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
    }

    pub fn plane_row_stride(&self, plane: i32) -> Result<i32> {
        let mut v = 0;
        // SAFETY: a live image.
        check(unsafe { sys::AImage_getPlaneRowStride(self.raw(), plane, &mut v) }).map(|()| v)
    }

    /// A plane's bytes, readable while the image is held.
    pub fn plane_data(&self, plane: i32) -> Result<&[u8]> {
        let (mut data, mut len) = (std::ptr::null_mut(), 0);
        // SAFETY: a live image; the bytes are its own.
        check(unsafe { sys::AImage_getPlaneData(self.raw(), plane, &mut data, &mut len) })?;
        if data.is_null() {
            return Ok(&[]);
        }
        // SAFETY: `len` bytes at `data`, alive while `self` is.
        Ok(unsafe { std::slice::from_raw_parts(data, usize::try_from(len).unwrap_or(0)) })
    }

    /// The image's buffer, held by the image (not acquired again).
    pub fn hardware_buffer(&self) -> Result<HardwareBuffer<'_>> {
        let mut out = std::ptr::null_mut();
        // SAFETY: a live image.
        check(unsafe { sys::AImage_getHardwareBuffer(self.raw(), &mut out) })?;
        let ptr = NonNull::new(out).ok_or(MediaError(-10000))?;
        Ok(HardwareBuffer { ptr, _image: std::marker::PhantomData })
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        // SAFETY: owned, given back once.
        unsafe { sys::AImage_delete(self.0.as_ptr()) };
    }
}

/// A buffer an image holds, borrowed from it.
#[derive(Debug)]
pub struct HardwareBuffer<'a> {
    ptr: NonNull<sys::AHardwareBuffer>,
    _image: std::marker::PhantomData<&'a Image>,
}

impl HardwareBuffer<'_> {
    pub fn as_ptr(&self) -> *mut sys::AHardwareBuffer {
        self.ptr.as_ptr()
    }

    pub fn describe(&self) -> sys::AHardwareBufferDesc {
        let mut d = sys::AHardwareBufferDesc::default();
        // SAFETY: a live buffer.
        unsafe { sys::AHardwareBuffer_describe(self.ptr.as_ptr(), &mut d) };
        d
    }
}
