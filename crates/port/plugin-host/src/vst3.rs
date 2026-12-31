//! VST3 effects inside the helper, through the `vst3` crate's bindings. The component and its edit controller stay on the helper's main thread; the audio processor runs
//! on the helper's audio thread. Parameters are VST3's normalized values (0 to 1); changes go to the processor as parameter queues, and the deck's tempo and beat go in
//! the process context. `scan_moduleinfo` reads a bundle's `moduleinfo.json` without loading any plugin code; [`scan`] loads the module (in a throwaway helper).

#![allow(non_upper_case_globals)]
// The bindings' constant types differ between platforms (u32 here, i32 on
// Windows), so some casts are only needed on some of them.
#![allow(clippy::unnecessary_cast)]

use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[allow(unused_imports)]
use vst3::ComRef;
use vst3::Steinberg::Vst::ControllerNumbers_::{kAfterTouch, kPitchBend};
use vst3::Steinberg::Vst::NoteExpressionTypeIDs_::{kBrightnessTypeID, kPanTypeID, kTuningTypeID};
use vst3::Steinberg::Vst::ViewType;
use vst3::Steinberg::Vst::{
    AudioBusBuffers, AudioBusBuffers__type0, BusDirections_, BusInfo, Event, Event_::EventTypes_, Event__type0,
    IAudioProcessor, IAudioProcessorTrait, IComponent, IComponentHandler, IComponentHandlerTrait, IComponentTrait,
    IConnectionPoint, IConnectionPointTrait, IEditController, IEditControllerTrait, IEventList, IEventListTrait,
    IHostApplication, IHostApplicationTrait, IMidiMapping, IMidiMappingTrait, INoteExpressionController,
    INoteExpressionControllerTrait, IParamValueQueue, IParamValueQueueTrait, IParameterChanges, IParameterChangesTrait,
    MediaTypes_, NoteExpressionValueEvent, NoteOffEvent, NoteOnEvent, ParamID, ParamValue, ParameterInfo,
    ParameterInfo_::ParameterFlags_, PolyPressureEvent, ProcessContext, ProcessContext_::StatesAndFlags_, ProcessData,
    ProcessModes_, ProcessSetup, RestartFlags_, SpeakerArr, SpeakerArrangement, String128, SymbolicSampleSizes_,
};
use vst3::Steinberg::{
    FUnknown, IBStream, IBStream_::IStreamSeekMode_, IBStreamTrait, IPluginBaseTrait, IPluginFactory, IPluginFactory2,
    IPluginFactory2Trait, IPluginFactoryTrait, PClassInfo, PClassInfo2, TUID, kInvalidArgument, kResultFalse,
    kResultOk, kResultTrue, tresult,
};
use vst3::Steinberg::{
    IPlugFrame, IPlugFrameTrait, IPlugView, IPlugViewTrait, ViewRect, kPlatformTypeHWND, kPlatformTypeNSView,
    kPlatformTypeX11EmbedWindowID,
};
use vst3::{Class, ComPtr, ComWrapper, Interface};

use crate::client::Transport;
use crate::descriptor::{AUDIO_MODULE, Descriptor, features};
use crate::effects::{EditorSize, Effect, Info, Loaded, MainThread, Param, ParentWindow, Session, arrange};
use crate::presets::{pack_states, unpack_states};
use crate::shm::{BEND, CHANNELS, EXTRAS, Expression, MAX_EVENTS, MAX_PARAMS, Midi};

fn cstr(buf: &[c_char]) -> String {
    let bytes: Vec<u8> = buf.iter().take_while(|&&c| c != 0).map(|&c| c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn wstr(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn copy_wstring(src: &str, dst: &mut [u16]) {
    let mut n = 0;
    for (s, d) in src.encode_utf16().zip(dst.iter_mut()) {
        *d = s;
        n += 1;
    }
    if let Some(end) = dst.get_mut(n.min(dst.len().saturating_sub(1))) {
        *end = 0;
    }
}

/// A class id as the 32 hex digits VST3 tools show.
pub fn cid_to_hex(cid: &TUID) -> String {
    cid.iter().map(|&b| format!("{:02X}", b as u8)).collect()
}

fn hex_to_cid(hex: &str) -> Option<TUID> {
    if hex.len() != 32 {
        return None;
    }
    let mut cid = [0 as c_char; 16];
    for (i, c) in cid.iter_mut().enumerate() {
        *c = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()? as c_char;
    }
    Some(cid)
}

/// The library inside a `.vst3` bundle, for this machine. A plain file is
/// taken as the library itself.
pub fn library_path(bundle: &Path) -> PathBuf {
    if !bundle.is_dir() {
        return bundle.to_path_buf();
    }
    let stem = bundle.file_stem().unwrap_or_default();
    let contents = bundle.join("Contents");
    if cfg!(target_os = "macos") {
        contents.join("MacOS").join(stem)
    } else if cfg!(windows) {
        let arch = if cfg!(target_arch = "aarch64") { "arm64-win" } else { "x86_64-win" };
        contents.join(arch).join(bundle.file_name().unwrap_or_default())
    } else {
        let arch = format!("{}-linux", std::env::consts::ARCH);
        let mut name = stem.to_os_string();
        name.push(".so");
        contents.join(arch).join(name)
    }
}

/// A loaded module: the library and its factory. The library must outlive
/// every object the factory made, so this is kept until the helper exits.
struct Module {
    factory: ComPtr<IPluginFactory>,
    _lib: libloading::Library,
}

#[cfg(target_os = "macos")]
mod cf {
    use std::ffi::c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        pub fn CFURLCreateFromFileSystemRepresentation(
            alloc: *const c_void,
            buf: *const u8,
            len: isize,
            is_dir: u8,
        ) -> *const c_void;
        pub fn CFBundleCreate(alloc: *const c_void, url: *const c_void) -> *mut c_void;
    }
}

fn load_module(bundle: &Path) -> Result<Module, String> {
    let lib_path = library_path(bundle);
    let fail = |e: libloading::Error| format!("can't load {}: {e}", lib_path.display());
    // SAFETY: loading a plugin runs its code; this only happens in a
    // helper process that DJ Sugar can lose without harm.
    #[cfg(target_os = "linux")]
    let (lib, handle) = unsafe {
        let unix = libloading::os::unix::Library::new(&lib_path).map_err(fail)?;
        let handle = unix.into_raw();
        let lib: libloading::Library = libloading::os::unix::Library::from_raw(handle).into();
        (lib, handle)
    };
    #[cfg(not(target_os = "linux"))]
    let lib = unsafe { libloading::Library::new(&lib_path) }.map_err(fail)?;
    // SAFETY: the entry points have the signatures the VST3 SDK defines.
    unsafe {
        #[cfg(target_os = "linux")]
        if let Ok(entry) = lib.get::<unsafe extern "system" fn(*mut c_void) -> bool>(b"ModuleEntry\0") {
            // The library's handle; plugins use it to find their bundle.
            if !entry(handle) {
                return Err("the plugin's ModuleEntry failed".into());
            }
        }
        #[cfg(windows)]
        if let Ok(entry) = lib.get::<unsafe extern "system" fn() -> bool>(b"InitDll\0")
            && !entry()
        {
            return Err("the plugin's InitDll failed".into());
        }
        #[cfg(target_os = "macos")]
        if let Ok(entry) = lib.get::<unsafe extern "system" fn(*mut c_void) -> bool>(b"bundleEntry\0") {
            use std::os::unix::ffi::OsStrExt;
            let p = bundle.as_os_str().as_bytes();
            let url = cf::CFURLCreateFromFileSystemRepresentation(ptr::null(), p.as_ptr(), p.len() as isize, 1);
            let b = cf::CFBundleCreate(ptr::null(), url);
            if !entry(b) {
                return Err("the plugin's bundleEntry failed".into());
            }
        }
        let get = lib
            .get::<unsafe extern "system" fn() -> *mut IPluginFactory>(b"GetPluginFactory\0")
            .map_err(|_| "not a VST3 plugin (no GetPluginFactory)".to_string())?;
        let factory = ComPtr::from_raw(get()).ok_or("the plugin has no factory")?;
        Ok(Module { factory, _lib: lib })
    }
}

/// Lists the audio processors in a bundle by loading it (in a throwaway
/// helper, `djsugar-plugin-host --scan`).
pub fn scan(bundle: &Path) -> Result<Vec<Descriptor>, String> {
    let module = load_module(bundle)?;
    let f = &module.factory;
    let f2 = f.cast::<IPluginFactory2>();
    let mut found = Vec::new();
    // SAFETY: plain calls into the factory with buffers of the right size.
    unsafe {
        for i in 0..f.countClasses() {
            if let Some(f2) = &f2 {
                let mut info: PClassInfo2 = std::mem::zeroed();
                if f2.getClassInfo2(i, &mut info) == kResultOk && cstr(&info.category) == AUDIO_MODULE {
                    found.push(Descriptor {
                        id: cid_to_hex(&info.cid),
                        name: cstr(&info.name),
                        vendor: cstr(&info.vendor),
                        version: cstr(&info.version),
                        features: features(&cstr(&info.subCategories)),
                    });
                }
                continue;
            }
            let mut info: PClassInfo = std::mem::zeroed();
            if f.getClassInfo(i, &mut info) == kResultOk && cstr(&info.category) == AUDIO_MODULE {
                found.push(Descriptor {
                    id: cid_to_hex(&info.cid),
                    name: cstr(&info.name),
                    vendor: String::new(),
                    version: String::new(),
                    features: Vec::new(),
                });
            }
        }
    }
    Ok(found)
}

// ---- What DJ Sugar offers the plugin --------------------------------------

struct HostApp;

impl Class for HostApp {
    type Interfaces = (IHostApplication,);
}

impl IHostApplicationTrait for HostApp {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        unsafe {
            copy_wstring("DJ Sugar", &mut *name);
            kResultOk
        }
    }

    unsafe fn createInstance(&self, _cid: *mut TUID, _iid: *mut TUID, obj: *mut *mut c_void) -> tresult {
        unsafe {
            *obj = ptr::null_mut();
            kResultFalse
        }
    }
}

/// Edits made in the plugin's own editor, on their way to its processor.
type Edits = Arc<Mutex<Vec<(ParamID, ParamValue)>>>;

/// Takes the edits made in the plugin's own editor: a plugin with a
/// separate controller only hears of them through the host.
struct Handler {
    edits: Edits,
    asked: Arc<Asked>,
}

/// What the plugin's controller told the host since the main thread last looked.
#[derive(Default)]
struct Asked {
    /// The parameter a hand was put on in its window.
    touched: Mutex<Option<ParamID>>,
    /// To be started over: its latency or its buses changed.
    restart: AtomicBool,
}

impl Class for Handler {
    type Interfaces = (IComponentHandler,);
}

impl IComponentHandlerTrait for Handler {
    unsafe fn beginEdit(&self, id: ParamID) -> tresult {
        *self.asked.touched.lock().unwrap_or_else(|e| e.into_inner()) = Some(id);
        kResultOk
    }
    unsafe fn performEdit(&self, id: ParamID, value: ParamValue) -> tresult {
        let mut edits = self.edits.lock().unwrap_or_else(|e| e.into_inner());
        edits.retain(|(i, _)| *i != id);
        // Bounded: the audio thread takes them every block.
        if edits.len() < EDITS {
            edits.push((id, value));
        }
        kResultOk
    }
    unsafe fn endEdit(&self, _id: ParamID) -> tresult {
        kResultOk
    }
    unsafe fn restartComponent(&self, flags: i32) -> tresult {
        let over = RestartFlags_::kLatencyChanged | RestartFlags_::kReloadComponent | RestartFlags_::kIoChanged;
        if flags as i64 & over as i64 != 0 {
            self.asked.restart.store(true, Ordering::Release);
        }
        kResultOk
    }
}

/// A memory stream, for handing the component's state to its controller.
struct Stream {
    data: RefCell<Vec<u8>>,
    pos: Cell<usize>,
}

impl Class for Stream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for Stream {
    unsafe fn read(&self, buffer: *mut c_void, n: i32, read: *mut i32) -> tresult {
        unsafe {
            let data = self.data.borrow();
            let pos = self.pos.get().min(data.len());
            let n = (n.max(0) as usize).min(data.len() - pos);
            ptr::copy_nonoverlapping(data.as_ptr().add(pos), buffer as *mut u8, n);
            self.pos.set(pos + n);
            if !read.is_null() {
                *read = n as i32;
            }
            kResultOk
        }
    }

    unsafe fn write(&self, buffer: *mut c_void, n: i32, written: *mut i32) -> tresult {
        unsafe {
            let n = n.max(0) as usize;
            let mut data = self.data.borrow_mut();
            let pos = self.pos.get();
            if data.len() < pos + n {
                data.resize(pos + n, 0);
            }
            ptr::copy_nonoverlapping(buffer as *const u8, data.as_mut_ptr().add(pos), n);
            self.pos.set(pos + n);
            if !written.is_null() {
                *written = n as i32;
            }
            kResultOk
        }
    }

    unsafe fn seek(&self, pos: i64, mode: i32, result: *mut i64) -> tresult {
        unsafe {
            let len = self.data.borrow().len() as i64;
            let base = match mode as vst3::Steinberg::IBStream_::IStreamSeekMode {
                IStreamSeekMode_::kIBSeekSet => 0,
                IStreamSeekMode_::kIBSeekCur => self.pos.get() as i64,
                IStreamSeekMode_::kIBSeekEnd => len,
                _ => return kInvalidArgument,
            };
            let p = (base + pos).clamp(0, len);
            self.pos.set(p as usize);
            if !result.is_null() {
                *result = p;
            }
            kResultOk
        }
    }

    unsafe fn tell(&self, pos: *mut i64) -> tresult {
        unsafe {
            if !pos.is_null() {
                *pos = self.pos.get() as i64;
            }
            kResultOk
        }
    }
}

/// One parameter's change in a block: a single point at the start.
struct Queue {
    id: Cell<ParamID>,
    value: Cell<f64>,
    points: Cell<i32>,
}

impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id.get()
    }
    unsafe fn getPointCount(&self) -> i32 {
        self.points.get()
    }
    unsafe fn getPoint(&self, index: i32, offset: *mut i32, value: *mut ParamValue) -> tresult {
        unsafe {
            if index != 0 || self.points.get() == 0 {
                return kInvalidArgument;
            }
            *offset = 0;
            *value = self.value.get();
            kResultOk
        }
    }
    unsafe fn addPoint(&self, _offset: i32, value: ParamValue, index: *mut i32) -> tresult {
        unsafe {
            // Output changes from the plugin: keep the last, DJ Sugar ignores them for now.
            self.value.set(value);
            self.points.set(1);
            if !index.is_null() {
                *index = 0;
            }
            kResultOk
        }
    }
}

/// A block's parameter changes, from a pool made up front so the audio
/// thread never allocates.
struct Changes {
    queues: Vec<ComWrapper<Queue>>,
    ptrs: Vec<*mut IParamValueQueue>,
    count: Cell<usize>,
}

// The pool is only touched by the thread that owns the effect.
unsafe impl Send for Changes {}
unsafe impl Sync for Changes {}

impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}

impl Changes {
    fn new(cap: usize) -> Self {
        let queues: Vec<ComWrapper<Queue>> = (0..cap)
            .map(|_| ComWrapper::new(Queue { id: Cell::new(0), value: Cell::new(0.0), points: Cell::new(0) }))
            .collect();
        let ptrs = queues.iter().map(|q| q.as_com_ref::<IParamValueQueue>().unwrap().as_ptr()).collect();
        Self { queues, ptrs, count: Cell::new(0) }
    }

    fn clear(&self) {
        self.count.set(0);
    }

    fn push(&self, id: ParamID, value: f64) -> Option<usize> {
        let i = self.count.get();
        let q = self.queues.get(i)?;
        q.id.set(id);
        q.value.set(value);
        q.points.set(1);
        self.count.set(i + 1);
        Some(i)
    }
}

impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> i32 {
        self.count.get() as i32
    }
    unsafe fn getParameterData(&self, index: i32) -> *mut IParamValueQueue {
        if index >= 0 && (index as usize) < self.count.get() { self.ptrs[index as usize] } else { ptr::null_mut() }
    }
    unsafe fn addParameterData(&self, id: *const ParamID, index: *mut i32) -> *mut IParamValueQueue {
        unsafe {
            match self.push(*id, 0.0) {
                Some(i) => {
                    self.queues[i].points.set(0);
                    if !index.is_null() {
                        *index = i as i32;
                    }
                    self.ptrs[i]
                }
                None => ptr::null_mut(),
            }
        }
    }
}

/// A block's notes, from a list made up front so the audio thread never
/// allocates.
struct Events {
    list: RefCell<Vec<Event>>,
}

unsafe impl Send for Events {}
unsafe impl Sync for Events {}

impl Class for Events {
    type Interfaces = (IEventList,);
}

impl Events {
    fn new() -> Self {
        Self { list: RefCell::new(Vec::with_capacity(MAX_EVENTS)) }
    }

    /// Notes become VST3 note events, and how each is played its expressions for a plugin that takes them
    /// (`expressive`). VST3 takes other MIDI as parameters: see [`Wheels`].
    fn set(&self, notes: &[Midi], expressive: bool) {
        let mut list = self.list.borrow_mut();
        list.clear();
        for n in notes.iter().take(MAX_EVENTS) {
            // SAFETY: an all-zero Event is a valid (empty) event.
            let mut e: Event = unsafe { std::mem::zeroed() };
            e.sampleOffset = n.frame as i32;
            if let Some((ch, key, vel)) = n.as_note_on() {
                e.r#type = EventTypes_::kNoteOnEvent as u16;
                e.__field0 = Event__type0 {
                    noteOn: NoteOnEvent {
                        channel: ch as i16,
                        pitch: key as i16,
                        tuning: 0.0,
                        velocity: vel,
                        length: 0,
                        // One of its own, so an expression finds it: a key sounds once at a time.
                        noteId: key as i32,
                    },
                };
            } else if let Some((ch, key)) = n.as_note_off() {
                e.r#type = EventTypes_::kNoteOffEvent as u16;
                e.__field0 = Event__type0 {
                    noteOff: NoteOffEvent {
                        channel: ch as i16,
                        pitch: key as i16,
                        velocity: 0.0,
                        noteId: key as i32,
                        tuning: 0.0,
                    },
                };
            } else if let Some((key, Expression::Pressure, v)) = n.as_expression() {
                e.r#type = EventTypes_::kPolyPressureEvent as u16;
                e.__field0 = Event__type0 {
                    polyPressure: PolyPressureEvent { channel: 0, pitch: key as i16, pressure: v, noteId: key as i32 },
                };
            } else if let Some((key, kind, v)) = n.as_expression().filter(|_| expressive) {
                // VST3 tunes over 240 semitones, 0.5 in tune.
                let (id, value) = match kind {
                    Expression::Bend => (kTuningTypeID, 0.5 + (f64::from(v) - 0.5) * 2.0 * f64::from(BEND) / 240.0),
                    Expression::Slide => (kBrightnessTypeID, f64::from(v)),
                    _ => (kPanTypeID, f64::from(v)),
                };
                e.r#type = EventTypes_::kNoteExpressionValueEvent as u16;
                e.__field0 = Event__type0 {
                    noteExpressionValue: NoteExpressionValueEvent { typeId: id as u32, noteId: key as i32, value },
                };
            } else {
                continue;
            }
            list.push(e);
        }
    }
}

/// The parameters the plugin gives the wheel, the pressure and the controllers of channel 1.
struct Wheels(Vec<Option<ParamID>>);

impl Wheels {
    fn of(controller: Option<&ComPtr<IEditController>>) -> Self {
        let Some(map) = controller.and_then(|c| c.cast::<IMidiMapping>()) else { return Self(Vec::new()) };
        let id = |n: i16| {
            let mut id = 0;
            // SAFETY: a plain call into the controller, on the main thread.
            ok(unsafe { map.getMidiControllerAssignment(0, 0, n, &mut id) }).then_some(id)
        };
        Self((0..=kPitchBend as i16).map(id).collect())
    }

    /// The parameter `m` moves and its new value, for a message that is not a note.
    fn turns(&self, m: Midi) -> Option<(ParamID, f64)> {
        let [status, a, b] = m.data;
        let (n, v) = match status & 0xF0 {
            0xB0 => (usize::from(a), f64::from(b) / 127.0),
            0xD0 => (kAfterTouch as usize, f64::from(a) / 127.0),
            0xE0 => (kPitchBend as usize, f64::from(u16::from(b) << 7 | u16::from(a)) / 16_383.0),
            _ => return None,
        };
        Some(((*self.0.get(n)?)?, v))
    }
}

impl IEventListTrait for Events {
    unsafe fn getEventCount(&self) -> i32 {
        self.list.borrow().len() as i32
    }
    unsafe fn getEvent(&self, index: i32, e: *mut Event) -> tresult {
        unsafe {
            match self.list.borrow().get(index as usize) {
                Some(ev) if !e.is_null() => {
                    *e = *ev;
                    kResultOk
                }
                _ => kInvalidArgument,
            }
        }
    }
    unsafe fn addEvent(&self, _e: *mut Event) -> tresult {
        // Output events from the plugin: DJ Sugar doesn't take them.
        kResultFalse
    }
}

// ---- Loading and processing ----------------------------------------------

/// Edits from the editor that one block can carry, beyond the slot's own.
const EDITS: usize = 64;

/// The window the plugin's view sits in, as the plugin sees it: it asks
/// for a new size through it, and on Linux for its timers and file events.
struct Frame {
    resize: Cell<Option<EditorSize>>,
    #[cfg(all(unix, not(target_os = "macos")))]
    run_loop: run_loop::RunLoop,
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
impl Class for Frame {
    type Interfaces = (IPlugFrame,);
}

#[cfg(all(unix, not(target_os = "macos")))]
impl Class for Frame {
    type Interfaces = (IPlugFrame, vst3::Steinberg::Linux::IRunLoop);
}

impl IPlugFrameTrait for Frame {
    unsafe fn resizeView(&self, _view: *mut IPlugView, size: *mut ViewRect) -> tresult {
        unsafe {
            if size.is_null() {
                return kInvalidArgument;
            }
            let r = &*size;
            self.resize.set(Some(EditorSize {
                width: (r.right - r.left).max(1) as u32,
                height: (r.bottom - r.top).max(1) as u32,
            }));
            kResultOk
        }
    }
}

/// Linux has no main loop every plugin can use, so the host runs the
/// plugin's timers and watches its file descriptors (its X11 connection).
#[cfg(all(unix, not(target_os = "macos")))]
mod run_loop {
    use super::*;
    use std::time::{Duration, Instant};
    use vst3::Steinberg::Linux::{
        FileDescriptor, IEventHandler, IEventHandlerTrait, IRunLoopTrait, ITimerHandler, ITimerHandlerTrait,
        TimerInterval,
    };

    #[derive(Default)]
    pub struct RunLoop {
        handlers: RefCell<Vec<(ComPtr<IEventHandler>, FileDescriptor)>>,
        timers: RefCell<Vec<(ComPtr<ITimerHandler>, Duration, Instant)>>,
    }

    impl RunLoop {
        /// Runs the timers that are due and the handlers whose descriptors
        /// are ready.
        pub fn run(&self) {
            let now = Instant::now();
            let due: Vec<ComPtr<ITimerHandler>> = self
                .timers
                .borrow_mut()
                .iter_mut()
                .filter(|(_, _, next)| *next <= now)
                .map(|(t, period, next)| {
                    *next = now + *period;
                    t.clone()
                })
                .collect();
            for t in due {
                // SAFETY: a handler the plugin registered and hasn't removed.
                unsafe { t.onTimer() };
            }
            let handlers = self.handlers.borrow().clone();
            if handlers.is_empty() {
                return;
            }
            let mut polls: Vec<libc::pollfd> =
                handlers.iter().map(|(_, fd)| libc::pollfd { fd: *fd, events: libc::POLLIN, revents: 0 }).collect();
            // SAFETY: a valid array of its length; no waiting.
            if unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, 0) } <= 0 {
                return;
            }
            for ((h, fd), p) in handlers.iter().zip(&polls) {
                if p.revents != 0 {
                    // SAFETY: as for timers.
                    unsafe { h.onFDIsSet(*fd) };
                }
            }
        }

        pub fn next(&self) -> Option<Duration> {
            let now = Instant::now();
            self.timers.borrow().iter().map(|(_, _, next)| next.saturating_duration_since(now)).min()
        }
    }

    impl IRunLoopTrait for super::Frame {
        unsafe fn registerEventHandler(&self, handler: *mut IEventHandler, fd: FileDescriptor) -> tresult {
            unsafe {
                let Some(h) = ComRef::from_raw(handler) else {
                    return kInvalidArgument;
                };
                self.run_loop.handlers.borrow_mut().push((h.to_com_ptr(), fd));
                kResultOk
            }
        }

        unsafe fn unregisterEventHandler(&self, handler: *mut IEventHandler) -> tresult {
            self.run_loop.handlers.borrow_mut().retain(|(h, _)| h.as_ptr() != handler);
            kResultOk
        }

        unsafe fn registerTimer(&self, handler: *mut ITimerHandler, milliseconds: TimerInterval) -> tresult {
            unsafe {
                let Some(h) = ComRef::from_raw(handler) else {
                    return kInvalidArgument;
                };
                let period = Duration::from_millis(milliseconds.max(10));
                self.run_loop.timers.borrow_mut().push((h.to_com_ptr(), period, Instant::now() + period));
                kResultOk
            }
        }

        unsafe fn unregisterTimer(&self, handler: *mut ITimerHandler) -> tresult {
            self.run_loop.timers.borrow_mut().retain(|(h, _, _)| h.as_ptr() != handler);
            kResultOk
        }
    }
}

/// Keeps the module, component and controller alive on the main thread,
/// and runs the editor.
struct Vst3Main {
    component: ComPtr<IComponent>,
    controller: Option<ComPtr<IEditController>>,
    /// The controller is its own object, so it is told the component's
    /// state when that changes.
    separate: bool,
    _host: ComWrapper<HostApp>,
    _handler: ComWrapper<Handler>,
    frame: ComWrapper<Frame>,
    /// The editor, while it is open, and whether it can be resized.
    view: Option<(ComPtr<IPlugView>, bool)>,
    /// The shared parameters' ids, for reading their values back.
    param_ids: Vec<ParamID>,
    units: Vec<String>,
    processor: ComPtr<IAudioProcessor>,
    setup: ProcessSetup,
    layout: Layout,
    edits: Edits,
    asked: Arc<Asked>,
    _module: Module,
}

/// Channels of its main input (0 for an instrument), its sidechain (0 for none) and each of its outputs.
struct Layout {
    input: usize,
    side: usize,
    outputs: Vec<usize>,
}

impl Vst3Main {
    /// Sets the plugin going and makes its audio half, which takes `params` as already set. Also its latency.
    fn activate(&mut self, params: &[f32]) -> Result<(Vst3Effect, u32), String> {
        // SAFETY: COM calls on live objects, on the main thread, in the order the SDK documents.
        let latency = unsafe {
            if !ok(self.processor.setupProcessing(&mut self.setup)) {
                return Err(format!("it refused {} Hz", self.setup.sampleRate));
            }
            if !ok(self.component.setActive(1)) {
                return Err("it failed to activate".into());
            }
            self.processor.getLatencySamples()
        };
        let frames = self.setup.maxSamplesPerBlock as usize;
        let channels = |n: usize| vec![vec![0.0; frames]; n];
        // SAFETY: a plain call into the controller, on the main thread.
        let expressive = unsafe {
            let c = self.controller.as_ref().and_then(|c| c.cast::<INoteExpressionController>());
            c.is_some_and(|c| c.getNoteExpressionCount(0, 0) > 0)
        };
        let effect = Vst3Effect {
            processor: Send2(self.processor.clone()),
            processing: false,
            mode: self.setup.processMode,
            input: channels(self.layout.input),
            side: channels(self.layout.side),
            outputs: self.layout.outputs.iter().map(|&n| channels(n)).collect(),
            buses: Vec::with_capacity(self.layout.outputs.len()),
            ptrs: vec![[ptr::null_mut(); CHANNELS]; self.layout.outputs.len()],
            keyed: false,
            changes: ComWrapper::new(Changes::new(MAX_PARAMS + EDITS)),
            edits: self.edits.clone(),
            out_changes: ComWrapper::new(Changes::new(64)),
            events: ComWrapper::new(Events::new()),
            expressive,
            wheels: Wheels::of(self.controller.as_ref()),
            sent: params[..self.param_ids.len()].to_vec(),
            ids: self.param_ids.clone(),
            steady: 0,
            sample_rate: self.setup.sampleRate,
        };
        Ok((effect, latency))
    }

    fn stream(data: Vec<u8>) -> ComWrapper<Stream> {
        ComWrapper::new(Stream { data: RefCell::new(data), pos: Cell::new(0) })
    }
}

/// A VST3 sound as saved: the component's state, then the controller's,
/// each after its length (little-endian `u32`).
impl MainThread for Vst3Main {
    fn save_state(&mut self) -> Result<Vec<u8>, String> {
        let component = Self::stream(Vec::new());
        // SAFETY: COM calls on live objects, on the main thread.
        unsafe {
            let s = component.as_com_ref::<IBStream>().unwrap().as_ptr();
            if !ok(self.component.getState(s)) {
                return Err("it can't save its sound".into());
            }
        }
        let controller = Self::stream(Vec::new());
        if let Some(c) = &self.controller {
            // SAFETY: as above.
            unsafe {
                let s = controller.as_com_ref::<IBStream>().unwrap().as_ptr();
                c.getState(s);
            }
        }
        let component = component.data.borrow();
        let controller = controller.data.borrow();
        Ok(pack_states(&component, &controller))
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), String> {
        let (component, controller) = unpack_states(data).ok_or("the saved sound is damaged")?;
        let stream = Self::stream(component.to_vec());
        // SAFETY: COM calls on live objects, on the main thread.
        unsafe {
            let s = stream.as_com_ref::<IBStream>().unwrap().as_ptr();
            if !ok(self.component.setState(s)) {
                return Err("it didn't take the saved sound".into());
            }
            if let Some(c) = &self.controller {
                if self.separate {
                    stream.pos.set(0);
                    c.setComponentState(s);
                }
                let stream = Self::stream(controller.to_vec());
                let s = stream.as_com_ref::<IBStream>().unwrap().as_ptr();
                c.setState(s);
            }
        }
        Ok(())
    }

    fn param_values(&mut self, out: &mut [f64]) -> bool {
        let Some(c) = &self.controller else {
            return false;
        };
        for (o, id) in out.iter_mut().zip(&self.param_ids) {
            // SAFETY: a plain call into the controller, on the main thread.
            *o = unsafe { c.getParamNormalized(*id) };
        }
        true
    }

    fn param_text(&mut self, index: usize, value: f64) -> Option<String> {
        let (c, id) = (self.controller.as_ref()?, *self.param_ids.get(index)?);
        let mut text: String128 = [0; 128];
        // SAFETY: as above.
        let said = ok(unsafe { c.getParamStringByValue(id, value, &mut text) });
        // The number alone: its unit stands in the parameter's description.
        said.then(|| format!("{} {}", wstr(&text), self.units[index]).trim().to_string())
    }

    fn touched(&mut self) -> Option<u32> {
        self.asked.touched.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    fn wants_restart(&mut self) -> bool {
        self.asked.restart.swap(false, Ordering::AcqRel)
    }

    fn restart(&mut self, params: &[f32]) -> Result<(Box<dyn Effect>, u32), String> {
        // SAFETY: the audio half is gone and stopped processing as it went.
        unsafe { self.component.setActive(0) };
        let (effect, latency) = self.activate(params)?;
        Ok((Box::new(effect), latency))
    }

    fn param_set(&mut self, index: usize, value: f64) {
        // The processor got the change; the controller (and its window)
        // keeps its own copy, so it is told too.
        if let (Some(c), Some(id)) = (&self.controller, self.param_ids.get(index)) {
            // SAFETY: as above.
            unsafe {
                c.setParamNormalized(*id, value);
            }
        }
    }

    fn idle(&mut self) {
        #[cfg(all(unix, not(target_os = "macos")))]
        self.frame.run_loop.run();
    }

    fn next_idle(&self) -> Option<std::time::Duration> {
        #[cfg(all(unix, not(target_os = "macos")))]
        return self.frame.run_loop.next();
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        None
    }

    fn open_editor(&mut self, parent: ParentWindow, _scale: f64) -> Result<EditorSize, String> {
        let controller = self.controller.as_ref().ok_or("it has no window of its own")?;
        let (ptr, kind) = match parent {
            ParentWindow::Cocoa(view) => (view, kPlatformTypeNSView),
            ParentWindow::Win32(hwnd) => (hwnd, kPlatformTypeHWND),
            ParentWindow::X11(id) => (id as usize as *mut c_void, kPlatformTypeX11EmbedWindowID),
        };
        // SAFETY: plain calls into the controller and its view, on the main
        // thread; the parent window outlives the view (see close_editor).
        unsafe {
            let view =
                ComPtr::from_raw(controller.createView(ViewType::kEditor)).ok_or("it has no window of its own")?;
            if view.isPlatformTypeSupported(kind) != kResultTrue {
                return Err("its window can't be shown inside DJ Sugar's".into());
            }
            let frame = self.frame.as_com_ref::<IPlugFrame>().ok_or("no frame")?.as_ptr();
            view.setFrame(frame);
            if !ok(view.attached(ptr, kind)) {
                view.setFrame(ptr::null_mut());
                return Err("its window failed to open".into());
            }
            let mut r: ViewRect = std::mem::zeroed();
            let size = if ok(view.getSize(&mut r)) && r.right > r.left && r.bottom > r.top {
                EditorSize { width: (r.right - r.left) as u32, height: (r.bottom - r.top) as u32 }
            } else {
                EditorSize { width: 640, height: 400 }
            };
            let resizable = view.canResize() == kResultTrue;
            self.view = Some((view, resizable));
            self.frame.resize.set(None);
            Ok(size)
        }
    }

    fn close_editor(&mut self) {
        if let Some((view, _)) = self.view.take() {
            // SAFETY: the view was attached in open_editor.
            unsafe {
                view.removed();
                view.setFrame(ptr::null_mut());
            }
        }
        self.frame.resize.set(None);
    }

    fn editor_can_resize(&self) -> bool {
        self.view.as_ref().is_some_and(|(_, r)| *r)
    }

    fn editor_placed(&mut self) {
        let Some((view, _)) = &self.view else {
            return;
        };
        // SAFETY: plain calls into the open view. Telling it its own size
        // makes it lay itself out in the window as it now is.
        unsafe {
            let mut r: ViewRect = std::mem::zeroed();
            if ok(view.getSize(&mut r)) && r.right > r.left && r.bottom > r.top {
                view.onSize(&mut r);
            }
        }
    }

    fn editor_resized(&mut self, size: EditorSize) -> EditorSize {
        let Some((view, resizable)) = &self.view else {
            return size;
        };
        // SAFETY: plain calls into the open view.
        unsafe {
            let mut r = ViewRect { left: 0, top: 0, right: size.width as i32, bottom: size.height as i32 };
            if *resizable {
                view.checkSizeConstraint(&mut r);
                view.onSize(&mut r);
            } else {
                view.getSize(&mut r);
            }
            EditorSize { width: (r.right - r.left).max(1) as u32, height: (r.bottom - r.top).max(1) as u32 }
        }
    }

    fn take_editor_resize(&mut self) -> Option<EditorSize> {
        let size = self.frame.resize.take()?;
        if let Some((view, _)) = &self.view {
            let mut r = ViewRect { left: 0, top: 0, right: size.width as i32, bottom: size.height as i32 };
            // SAFETY: the plugin asked for this size; it is told it has it.
            unsafe { view.onSize(&mut r) };
        }
        Some(size)
    }
}

fn ok(r: tresult) -> bool {
    r == kResultOk || r == kResultTrue
}

/// Loads class `id` (32 hex digits) from `bundle` and gets it ready for
/// blocks of up to `max_frames`.
pub fn load(bundle: &Path, id: &str, session: Session<'_>) -> Result<Loaded, String> {
    let Session { sample_rate, max_frames, picks, offline } = session;
    let module = load_module(bundle)?;
    let cid = hex_to_cid(id).ok_or_else(|| format!("bad VST3 class id {id:?}"))?;
    let descriptors = scan(bundle).unwrap_or_default();
    let name = descriptors
        .iter()
        .find(|d| d.id.eq_ignore_ascii_case(id))
        .map(|d| d.name.clone())
        .ok_or_else(|| format!("{} has no plugin {id:?}", bundle.display()))?;
    let host = ComWrapper::new(HostApp);
    let host_ptr = host.as_com_ref::<IHostApplication>().unwrap().as_ptr() as *mut FUnknown;
    let edits: Edits = Arc::new(Mutex::new(Vec::with_capacity(EDITS)));
    let asked: Arc<Asked> = Arc::default();
    let handler = ComWrapper::new(Handler { edits: edits.clone(), asked: asked.clone() });

    // SAFETY: calls through the plugin's COM interfaces, following the
    // order the VST3 SDK documents for hosts.
    unsafe {
        let mut obj: *mut c_void = ptr::null_mut();
        let r = module.factory.createInstance(cid.as_ptr(), IComponent::IID.as_ptr() as *const c_char, &mut obj);
        let component = ComPtr::from_raw(obj as *mut IComponent)
            .filter(|_| ok(r))
            .ok_or_else(|| format!("{name} failed to start"))?;
        if !ok(component.initialize(host_ptr)) {
            return Err(format!("{name} failed to initialize"));
        }
        let processor = component.cast::<IAudioProcessor>().ok_or_else(|| format!("{name} has no audio processor"))?;

        // The edit controller: the component itself, or a separate class.
        let mut controller = component.cast::<IEditController>();
        let mut separate = false;
        if controller.is_none() {
            let mut ccid: TUID = [0; 16];
            if ok(component.getControllerClassId(&mut ccid)) {
                let mut obj: *mut c_void = ptr::null_mut();
                let r = module.factory.createInstance(
                    ccid.as_ptr(),
                    IEditController::IID.as_ptr() as *const c_char,
                    &mut obj,
                );
                if let Some(c) = ComPtr::from_raw(obj as *mut IEditController).filter(|_| ok(r))
                    && ok(c.initialize(host_ptr))
                {
                    controller = Some(c);
                    separate = true;
                }
            }
        }
        if let Some(c) = &controller {
            if separate {
                if let (Some(a), Some(b)) = (component.cast::<IConnectionPoint>(), c.cast::<IConnectionPoint>()) {
                    a.connect(b.as_ptr());
                    b.connect(a.as_ptr());
                }
                // The controller starts from the component's state.
                let stream = ComWrapper::new(Stream { data: RefCell::new(Vec::new()), pos: Cell::new(0) });
                let s = stream.as_com_ref::<IBStream>().unwrap().as_ptr();
                if ok(component.getState(s)) {
                    stream.pos.set(0);
                    c.setComponentState(s);
                }
            }
            c.setComponentHandler(handler.as_com_ref::<IComponentHandler>().unwrap().as_ptr());
        }

        // Stereo in, stereo out; or what it has, when that is mono.
        let audio = MediaTypes_::kAudio as i32;
        let (inp, out) = (BusDirections_::kInput as i32, BusDirections_::kOutput as i32);
        // An instrument has no audio input; it takes notes on an event bus.
        let has_input = component.getBusCount(audio, inp) >= 1;
        if component.getBusCount(audio, out) < 1 {
            return Err(format!("{name} has no audio output"));
        }
        let mut ins: [SpeakerArrangement; 1] = [SpeakerArr::kStereo];
        let mut outs: [SpeakerArrangement; 1] = [SpeakerArr::kStereo];
        // Whether it takes this or not, what it then has is asked for.
        processor.setBusArrangements(ins.as_mut_ptr(), i32::from(has_input), outs.as_mut_ptr(), 1);
        let channels = |dir: i32, bus: i32| {
            let mut a: SpeakerArrangement = 0;
            if ok(processor.getBusArrangement(dir, bus, &mut a)) { a.count_ones() as usize } else { 0 }
        };
        let fits = |n: usize| (1..=CHANNELS).contains(&n);
        let (input, output) = (if has_input { channels(inp, 0) } else { 0 }, channels(out, 0));
        if !fits(output) || (has_input && !fits(input)) {
            return Err(format!("{name} is not a stereo or mono effect or instrument"));
        }
        if has_input {
            component.activateBus(audio, inp, 0, 1);
        }
        component.activateBus(audio, out, 0, 1);
        // A second input is its sidechain.
        let side = if component.getBusCount(audio, inp) >= 2 { channels(inp, 1) } else { 0 };
        let side = if fits(side) && ok(component.activateBus(audio, inp, 1, 1)) { side } else { 0 };
        // Outputs past the first get their own buffers as far as they are heard; one with more channels than two
        // stays silent.
        let mut outputs = vec![output];
        let mut names = Vec::new();
        for i in 1..component.getBusCount(audio, out).min(1 + EXTRAS as i32) {
            let n = channels(out, i);
            let on = fits(n) && ok(component.activateBus(audio, out, i, 1));
            outputs.push(if on { n } else { 0 });
            let mut info: BusInfo = std::mem::zeroed();
            let named = ok(component.getBusInfo(audio, out, i, &mut info));
            names.push(if named { wstr(&info.name) } else { format!("Output {}", i + 1) });
        }
        let event = MediaTypes_::kEvent as i32;
        if component.getBusCount(event, inp) >= 1 {
            component.activateBus(event, inp, 0, 1);
        }
        if processor.canProcessSampleSize(SymbolicSampleSizes_::kSample32 as i32) != kResultTrue {
            return Err(format!("{name} can't process 32-bit audio"));
        }
        let mode = if offline { ProcessModes_::kOffline } else { ProcessModes_::kRealtime };
        let setup = ProcessSetup {
            processMode: mode as i32,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            maxSamplesPerBlock: max_frames as i32,
            sampleRate: sample_rate as f64,
        };

        // The parameters a DJ could turn: the DJ's picks first, then the
        // plugin's own order.
        let mut params = Vec::new();
        let mut units = std::collections::HashMap::new();
        if let Some(c) = &controller {
            for i in 0..c.getParameterCount() {
                let mut p: ParameterInfo = std::mem::zeroed();
                if !ok(c.getParameterInfo(i, &mut p)) {
                    continue;
                }
                let skip =
                    ParameterFlags_::kIsReadOnly | ParameterFlags_::kIsHidden | ParameterFlags_::kIsProgramChange;
                if p.flags & skip != 0 {
                    continue;
                }
                let value = c.getParamNormalized(p.id);
                units.insert(p.id, wstr(&p.units));
                params.push((
                    p.id,
                    Param {
                        id: p.id,
                        name: wstr(&p.title),
                        min: 0.0,
                        max: 1.0,
                        default: p.defaultNormalizedValue,
                        value,
                    },
                ));
            }
        }

        let listed = arrange(&mut params, &[], picks);

        let mut main = Vst3Main {
            component,
            controller,
            separate,
            _host: host,
            _handler: handler,
            frame: ComWrapper::new(Frame {
                resize: Cell::new(None),
                #[cfg(all(unix, not(target_os = "macos")))]
                run_loop: Default::default(),
            }),
            view: None,
            units: params.iter().map(|(id, _)| units.remove(id).unwrap_or_default()).collect(),
            param_ids: params.iter().map(|(id, _)| *id).collect(),
            processor,
            setup,
            layout: Layout { input, side, outputs },
            edits,
            asked,
            _module: module,
        };
        let values: Vec<f32> = params.iter().map(|(_, p)| p.value as f32).collect();
        let (effect, latency) = main.activate(&values).map_err(|e| format!("{name}: {e}"))?;
        let params = params.into_iter().map(|(_, p)| p).collect();
        Ok(Loaded {
            effect: Box::new(effect),
            main: Some(Box::new(main)),
            info: Info { name, params, all: listed, latency, sidechain: side > 0, outputs: names },
        })
    }
}

/// The processor moves to the audio thread once and is only used there.
struct Send2<T>(T);
unsafe impl<T> Send for Send2<T> {}

struct Vst3Effect {
    processor: Send2<ComPtr<IAudioProcessor>>,
    processing: bool,
    mode: i32,
    /// One buffer a channel: none for an instrument's input or a sidechain it has no bus for.
    input: Vec<Vec<f32>>,
    side: Vec<Vec<f32>>,
    /// Every output's buffers, the main one first, and how VST3 takes them, filled in for each block.
    outputs: Vec<Vec<Vec<f32>>>,
    buses: Vec<AudioBusBuffers>,
    ptrs: Vec<[*mut f32; CHANNELS]>,
    /// This block brought a sidechain.
    keyed: bool,
    changes: ComWrapper<Changes>,
    out_changes: ComWrapper<Changes>,
    events: ComWrapper<Events>,
    /// It takes expressions of single notes; if not, the wheel and the controllers stand in.
    expressive: bool,
    wheels: Wheels,
    /// Edits from the plugin's editor, for the processor.
    edits: Edits,
    ids: Vec<ParamID>,
    sent: Vec<f32>,
    steady: i64,
    sample_rate: f64,
}

impl Drop for Vst3Effect {
    fn drop(&mut self) {
        if self.processing {
            // SAFETY: on the thread that processed, after its last block.
            unsafe { self.processor.0.setProcessing(0) };
        }
    }
}

/// Puts a stereo sound into a bus's buffers: as it is, or its middle into a mono one.
fn fill(bus: &mut [Vec<f32>], [left, right]: [&[f32]; CHANNELS]) {
    match bus {
        [mono] => mono.iter_mut().zip(left.iter().zip(right)).for_each(|(m, (l, r))| *m = (l + r) * 0.5),
        [l, r] => {
            l[..left.len()].copy_from_slice(left);
            r[..right.len()].copy_from_slice(right);
        }
        _ => {}
    }
}

/// A bus's buffers as VST3 takes them; `ptrs` holds the channels' addresses.
fn bus(channels: &mut [Vec<f32>], ptrs: &mut [*mut f32; CHANNELS]) -> AudioBusBuffers {
    for (p, c) in ptrs.iter_mut().zip(channels.iter_mut()) {
        *p = c.as_mut_ptr();
    }
    AudioBusBuffers {
        numChannels: channels.len() as i32,
        silenceFlags: 0,
        __field0: AudioBusBuffers__type0 { channelBuffers32: ptrs.as_mut_ptr() },
    }
}

// ComWrappers here are used only on the audio thread after the move.
unsafe impl Send for Vst3Effect {}

impl Effect for Vst3Effect {
    fn sidechain(&mut self, side: [&[f32]; CHANNELS]) {
        fill(&mut self.side, side);
        self.keyed = true;
    }

    fn extra(&self, n: usize) -> Option<[&[f32]; CHANNELS]> {
        let bus = self.outputs.get(1 + n)?;
        Some([bus.first()?, bus.get(1).or(bus.first())?])
    }

    fn tail(&mut self) -> Option<u32> {
        // SAFETY: a plain call into the processor on its thread. The SDK's numbers are ours: 0 none, all ones for ever.
        Some(unsafe { self.processor.0.getTailSamples() })
    }

    fn process(
        &mut self,
        input: [&[f32]; CHANNELS],
        output: [&mut [f32]; CHANNELS],
        params: &[f32],
        transport: &Transport,
        notes: &[Midi],
    ) {
        let frames = input[0].len();
        let p = &self.processor.0;
        // SAFETY: the processor is set up for blocks of this size; every
        // buffer below outlives the call.
        let ok = unsafe {
            if !self.processing {
                p.setProcessing(1);
                self.processing = true;
            }
            self.changes.clear();
            for (i, id) in self.ids.iter().enumerate() {
                if params[i] != self.sent[i] {
                    self.sent[i] = params[i];
                    self.changes.push(*id, params[i] as f64);
                }
            }
            // Never waits: the editor's edits come next block if the main
            // thread holds them now.
            if let Ok(mut edits) = self.edits.try_lock() {
                for (id, value) in edits.drain(..) {
                    self.changes.push(id, value);
                }
            }
            self.out_changes.clear();
            self.events.set(notes, self.expressive);
            for m in notes.iter().filter(|m| !self.expressive || m.as_expression().is_none()) {
                if let Some((id, v)) = self.wheels.turns(m.plain()) {
                    self.changes.push(id, v);
                }
            }
            fill(&mut self.input, input);
            if !std::mem::take(&mut self.keyed) {
                self.side.iter_mut().for_each(|c| c[..frames].fill(0.0));
            }
            let mut ptrs = [[ptr::null_mut(); CHANNELS]; 2];
            let [in_ptrs, side_ptrs] = &mut ptrs;
            let mut ins = [bus(&mut self.input, in_ptrs), bus(&mut self.side, side_ptrs)];
            self.buses.clear();
            self.buses.extend(self.outputs.iter_mut().zip(&mut self.ptrs).map(|(b, p)| bus(b, p)));
            let inputs = if self.input.is_empty() { 0 } else { 1 + i32::from(!self.side.is_empty()) };
            let mut ctx: ProcessContext = std::mem::zeroed();
            ctx.sampleRate = self.sample_rate;
            ctx.projectTimeSamples = self.steady;
            ctx.continousTimeSamples = self.steady;
            if transport.bpm > 0.0 {
                let mut state = StatesAndFlags_::kTempoValid
                    | StatesAndFlags_::kProjectTimeMusicValid
                    | StatesAndFlags_::kBarPositionValid
                    | StatesAndFlags_::kTimeSigValid;
                if transport.playing {
                    state |= StatesAndFlags_::kPlaying;
                }
                ctx.state = state as u32;
                ctx.tempo = transport.bpm;
                ctx.projectTimeMusic = transport.beat;
                let meter = transport.meter();
                ctx.barPositionMusic = meter.bar;
                ctx.timeSigNumerator = meter.beats as i32;
                ctx.timeSigDenominator = meter.unit as i32;
            }
            let mut data = ProcessData {
                processMode: self.mode,
                symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
                numSamples: frames as i32,
                numInputs: inputs,
                numOutputs: self.buses.len() as i32,
                inputs: if inputs > 0 { ins.as_mut_ptr() } else { ptr::null_mut() },
                outputs: self.buses.as_mut_ptr(),
                inputParameterChanges: self.changes.as_com_ref::<IParameterChanges>().unwrap().as_ptr(),
                outputParameterChanges: self.out_changes.as_com_ref::<IParameterChanges>().unwrap().as_ptr(),
                inputEvents: self.events.as_com_ref::<IEventList>().unwrap().as_ptr(),
                outputEvents: ptr::null_mut(),
                processContext: &mut ctx,
            };
            p.process(&mut data) == kResultOk
        };
        self.steady += frames as i64;
        for (ch, o) in output.into_iter().enumerate() {
            if ok {
                o.copy_from_slice(&self.outputs[0][ch.min(self.outputs[0].len() - 1)][..frames]);
            } else {
                o.copy_from_slice(input[ch]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_pack_and_unpack() {
        let data = pack_states(b"abc", b"");
        assert_eq!(unpack_states(&data), Some((&b"abc"[..], &b""[..])));
        assert_eq!(unpack_states(&data[..5]), None);
    }

    #[test]
    fn class_ids_round_trip() {
        let hex = "6E33225254224A00AA69301AF318797D";
        assert_eq!(cid_to_hex(&hex_to_cid(hex).unwrap()), hex);
        assert!(hex_to_cid("nope").is_none());
    }
}
