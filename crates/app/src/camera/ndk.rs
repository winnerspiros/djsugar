//! The back camera through the NDK's Camera2: one small grey stream read on the CPU, one GPU stream shown in
//! place. Everything is closed in reverse when the session drops.

use std::ffi::{CStr, c_char, c_void};
use std::ptr::{NonNull, null_mut};
use std::sync::Arc;

use djsugar_light::scan::run::{Frame, plain_lens};
use sugar_droid::media::{AcquireResult, HardwareBufferUsage, Image, ImageFormat, ImageReader};

type Obj = *mut c_void;

#[repr(C)]
struct IdList {
    n: i32,
    ids: *const *const c_char,
}

#[repr(C)]
struct DeviceCalls {
    context: Obj,
    gone: extern "C" fn(Obj, Obj),
    failed: extern "C" fn(Obj, Obj, i32),
}

#[repr(C)]
struct SessionCalls {
    context: Obj,
    closed: extern "C" fn(Obj, Obj),
    ready: extern "C" fn(Obj, Obj),
    active: extern "C" fn(Obj, Obj),
}

#[repr(C)]
struct Entry {
    tag: u32,
    kind: u8,
    count: u32,
    data: *const u8,
}

#[link(name = "camera2ndk")]
unsafe extern "C" {
    fn ACameraManager_create() -> Obj;
    fn ACameraManager_delete(m: Obj);
    fn ACameraManager_getCameraIdList(m: Obj, out: *mut *mut IdList) -> i32;
    fn ACameraManager_deleteCameraIdList(l: *mut IdList);
    fn ACameraManager_getCameraCharacteristics(m: Obj, id: *const c_char, out: *mut Obj) -> i32;
    fn ACameraMetadata_getConstEntry(meta: Obj, tag: u32, out: *mut Entry) -> i32;
    fn ACameraMetadata_free(meta: Obj);
    fn ACameraManager_openCamera(m: Obj, id: *const c_char, calls: *mut DeviceCalls, out: *mut Obj) -> i32;
    fn ACameraDevice_close(d: Obj) -> i32;
    fn ACameraDevice_createCaptureRequest(d: Obj, template: i32, out: *mut Obj) -> i32;
    fn ACaptureRequest_free(r: Obj);
    fn ACaptureRequest_addTarget(r: Obj, t: Obj) -> i32;
    fn ACameraOutputTarget_create(w: *mut sugar_droid::sys::ANativeWindow, out: *mut Obj) -> i32;
    fn ACameraOutputTarget_free(t: Obj);
    fn ACaptureSessionOutputContainer_create(out: *mut Obj) -> i32;
    fn ACaptureSessionOutputContainer_free(c: Obj);
    fn ACaptureSessionOutputContainer_add(c: Obj, o: Obj) -> i32;
    fn ACaptureSessionOutput_create(w: *mut sugar_droid::sys::ANativeWindow, out: *mut Obj) -> i32;
    fn ACaptureSessionOutput_free(o: Obj);
    fn ACameraDevice_createCaptureSession(d: Obj, c: Obj, calls: *const SessionCalls, out: *mut Obj) -> i32;
    fn ACameraCaptureSession_setRepeatingRequest(s: Obj, calls: Obj, n: i32, reqs: *mut Obj, seq: *mut i32) -> i32;
    fn ACameraCaptureSession_stopRepeating(s: Obj) -> i32;
    fn ACameraCaptureSession_close(s: Obj);
}

extern "C" fn quiet(_: Obj, _: Obj) {}
extern "C" fn failed(_: Obj, _: Obj, _: i32) {}

/// ACAMERA_LENS_FACING, and its value for a camera on the back.
const FACING: u32 = 0x8_0005;
const BACK: u8 = 1;
/// The preview template, and the sizes read: a common size for the grey stream, cut down by `SHRINK`.
const PREVIEW: i32 = 1;
const READ: (i32, i32) = (640, 480);
const SHRINK: usize = 4;
const SHOWN: (i32, i32) = (1280, 720);

fn check(what: &str, status: i32) -> Result<(), String> {
    if status == 0 { Ok(()) } else { Err(format!("{what} failed ({status})")) }
}

/// A picture the camera showed: its buffer goes back to the camera once this is dropped, before the reader it
/// came from, which it keeps alive past the session.
struct Picture {
    _image: Image,
    _reader: Arc<Reader>,
}

// SAFETY: an AImage may be read and deleted from any thread.
unsafe impl Send for Picture {}
// SAFETY: as above: it is only read once shared.
unsafe impl Sync for Picture {}

/// The reader of shown pictures, deleted once the session and every picture from it are gone.
struct Reader(ImageReader);

// SAFETY: an AImageReader may be used and deleted from any thread.
unsafe impl Send for Reader {}
// SAFETY: as above.
unsafe impl Sync for Reader {}

/// An open camera streaming to both readers; the C objects are freed in reverse in `drop`.
pub struct Session {
    manager: Obj,
    device: Obj,
    session: Obj,
    request: Obj,
    targets: Vec<Obj>,
    outputs: Vec<Obj>,
    container: Obj,
    calls: Box<DeviceCalls>,
    grey: ImageReader,
    shown: Arc<Reader>,
}

// SAFETY: the NDK camera objects (manager, device, session, request, outputs) and image readers may be used and
// freed from any thread; the session is opened on its own thread and then only used by the one that holds it.
unsafe impl Send for Session {}

impl Session {
    pub fn open() -> Result<Self, String> {
        let grey = ImageReader::new(READ.0, READ.1, ImageFormat::YUV_420_888, 3).map_err(|e| e.to_string())?;
        let usage = HardwareBufferUsage::GPU_SAMPLED_IMAGE;
        let shown =
            ImageReader::new_with_usage(SHOWN.0, SHOWN.1, ImageFormat::PRIVATE, usage, 4).map_err(|e| e.to_string())?;
        let calls = Box::new(DeviceCalls { context: null_mut(), gone: quiet, failed });
        // SAFETY: the manager is made here and deleted in `drop`.
        let manager = unsafe { ACameraManager_create() };
        let mut s = Self {
            manager,
            device: null_mut(),
            session: null_mut(),
            request: null_mut(),
            targets: Vec::new(),
            outputs: Vec::new(),
            container: null_mut(),
            calls,
            grey,
            shown: Arc::new(Reader(shown)),
        };
        s.start()?;
        Ok(s)
    }

    /// The first camera on the back, by id.
    fn back(&self) -> Result<std::ffi::CString, String> {
        let mut list = null_mut();
        // SAFETY: the list is read while held and deleted once.
        unsafe {
            check("listing the cameras", ACameraManager_getCameraIdList(self.manager, &mut list))?;
            let ids = std::slice::from_raw_parts((*list).ids, (*list).n.max(0) as usize);
            let found = ids.iter().find(|&&id| {
                let mut meta = null_mut();
                if ACameraManager_getCameraCharacteristics(self.manager, id, &mut meta) != 0 {
                    return false;
                }
                let mut e = Entry { tag: 0, kind: 0, count: 0, data: std::ptr::null() };
                let back = ACameraMetadata_getConstEntry(meta, FACING, &mut e) == 0 && e.count > 0 && *e.data == BACK;
                ACameraMetadata_free(meta);
                back
            });
            let id = found.or(ids.first()).map(|&id| CStr::from_ptr(id).to_owned());
            ACameraManager_deleteCameraIdList(list);
            id.ok_or_else(|| "the phone has no camera".into())
        }
    }

    fn start(&mut self) -> Result<(), String> {
        let id = self.back()?;
        let windows = [self.grey.window(), self.shown.0.window()];
        let session_calls = SessionCalls { context: null_mut(), closed: quiet, ready: quiet, active: quiet };
        // SAFETY: each object made is stored in `self` at once, so `drop` frees exactly those made.
        unsafe {
            check(
                "opening the camera",
                ACameraManager_openCamera(self.manager, id.as_ptr(), &mut *self.calls, &mut self.device),
            )?;
            check("the outputs", ACaptureSessionOutputContainer_create(&mut self.container))?;
            check("the request", ACameraDevice_createCaptureRequest(self.device, PREVIEW, &mut self.request))?;
            for w in windows {
                let w = w.map_err(|e| e.to_string())?.ptr().as_ptr();
                let (mut out, mut target) = (null_mut(), null_mut());
                check("an output", ACaptureSessionOutput_create(w, &mut out))?;
                self.outputs.push(out);
                check("adding an output", ACaptureSessionOutputContainer_add(self.container, out))?;
                check("a target", ACameraOutputTarget_create(w, &mut target))?;
                self.targets.push(target);
                check("aiming the request", ACaptureRequest_addTarget(self.request, target))?;
            }
            let made =
                ACameraDevice_createCaptureSession(self.device, self.container, &session_calls, &mut self.session);
            check("the session", made)?;
            let mut req = self.request;
            let repeat = ACameraCaptureSession_setRepeatingRequest(self.session, null_mut(), 1, &mut req, null_mut());
            check("streaming", repeat)
        }
    }

    /// The newest grey frame, cut down to a quarter each way.
    fn grey(&self) -> Option<Frame> {
        let AcquireResult::Image(i) = self.grey.acquire_latest_image().ok()? else { return None };
        let (iw, ih) = (i.width().ok()? as usize, i.height().ok()? as usize);
        let (stride, luma) = (i.plane_row_stride(0).ok()? as usize, i.plane_data(0).ok()?);
        let (w, h) = (iw / SHRINK, ih / SHRINK);
        let grey = (0..w * h).filter_map(|n| luma.get((n / w) * SHRINK * stride + (n % w) * SHRINK).copied()).collect();
        Some(Frame { w, h, grey, lens: plain_lens(w, h), pose: None, depth: None })
    }

    fn picture(&self) -> Option<sugar_ui::HardwareFrame> {
        let AcquireResult::Image(i) = self.shown.0.acquire_latest_image().ok()? else { return None };
        let c = i.crop_rect().ok()?;
        let (ptr, d) = {
            let buffer = i.hardware_buffer().ok()?;
            (NonNull::new(buffer.as_ptr().cast())?, buffer.describe())
        };
        Some(sugar_ui::HardwareFrame {
            buffer: ptr,
            key: 0,
            deep: false,
            size: (d.width, d.height),
            origin: (c.left.max(0) as u32, c.top.max(0) as u32),
            hold: Arc::new(Picture { _image: i, _reader: self.shown.clone() }),
            look: None,
        })
    }
}

impl super::Source for Session {
    fn next(&mut self) -> Option<(Frame, Option<sugar_ui::HardwareFrame>)> {
        let picture = sugar_ui::takes_hardware_frames().then(|| self.picture()).flatten();
        Some((self.grey()?, picture))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: each pointer was made by `start`/`open` and is freed once, the session before what it uses.
        unsafe {
            if !self.session.is_null() {
                ACameraCaptureSession_stopRepeating(self.session);
                ACameraCaptureSession_close(self.session);
            }
            if !self.request.is_null() {
                ACaptureRequest_free(self.request);
            }
            for t in self.targets.drain(..) {
                ACameraOutputTarget_free(t);
            }
            for o in self.outputs.drain(..) {
                ACaptureSessionOutput_free(o);
            }
            if !self.container.is_null() {
                ACaptureSessionOutputContainer_free(self.container);
            }
            if !self.device.is_null() {
                ACameraDevice_close(self.device);
            }
            ACameraManager_delete(self.manager);
        }
    }
}
