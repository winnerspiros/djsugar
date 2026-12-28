//! The NativeActivity glue: `ANativeActivity_onCreate` starts the app's thread in `android_main`; each later
//! callback is queued for it and its looper woken. Callbacks whose object goes when they return (window, input
//! queue, the activity) wait until the app's thread has seen them.

use std::collections::VecDeque;
use std::ffi::{CStr, c_int, c_void};
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use crate::assets::AssetManager;
use crate::input::InputEvent;
use crate::looper::poll_once;
use crate::sys::{self, ANativeActivity, ANativeWindow, ARect};
use crate::window::NativeWindow;

/// The looper ident of the input queue.
const INPUT: c_int = 2;

/// What the activity went through, as the app's thread sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainEvent {
    InitWindow,
    TerminateWindow,
    WindowResized,
    RedrawNeeded,
    ContentRectChanged,
    GainedFocus,
    LostFocus,
    ConfigChanged,
    LowMemory,
    Start,
    Resume,
    Pause,
    Stop,
    Destroy,
}

#[derive(Debug)]
enum Command {
    Event(MainEvent),
    Window(Option<NativeWindow>),
    Input(Option<NonNull<sys::AInputQueue>>),
}

#[derive(Debug, Default)]
struct State {
    queue: VecDeque<(u64, Command)>,
    /// The last command queued, and the last the app's thread finished.
    sent: u64,
    done: u64,
    window: Option<NativeWindow>,
    input: Option<NonNull<sys::AInputQueue>>,
    density: i32,
    /// The app's thread has returned from `android_main`.
    ended: bool,
}

#[derive(Debug)]
struct Shared {
    state: Mutex<State>,
    seen: Condvar,
    looper: AtomicPtr<sys::ALooper>,
    vm: *mut c_void,
    activity: *mut c_void,
    assets: Option<AssetManager>,
    internal: Option<PathBuf>,
    external: Option<PathBuf>,
}

// SAFETY: the raw pointers are the process's VM, a global reference to the activity and the looper, all usable
// from any thread; the rest is behind the mutex.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}

/// The running activity, as the app holds it; clones share it.
#[derive(Debug, Clone)]
pub struct App(Arc<Shared>);

/// The density the configuration gives, once read.
#[derive(Debug, Clone, Copy)]
pub struct Config {
    density: i32,
}

impl Config {
    /// Dots per inch; None when the system gives the default or none.
    pub fn density(&self) -> Option<u32> {
        u32::try_from(self.density).ok().filter(|&d| d != 0 && d != 0xffff)
    }
}

fn lock(shared: &Shared) -> MutexGuard<'_, State> {
    shared.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn path(p: *const std::ffi::c_char) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: a terminated path the activity holds, when not null.
    (!p.is_null()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(unsafe { CStr::from_ptr(p) }.to_bytes())))
}

impl App {
    pub fn vm_as_ptr(&self) -> *mut c_void {
        self.0.vm
    }

    pub fn activity_as_ptr(&self) -> *mut c_void {
        self.0.activity
    }

    pub fn internal_data_path(&self) -> Option<PathBuf> {
        self.0.internal.clone()
    }

    pub fn external_data_path(&self) -> Option<PathBuf> {
        self.0.external.clone()
    }

    /// The package's assets.
    pub fn asset_manager(&self) -> AssetManager {
        self.0.assets.unwrap_or_else(|| std::process::abort())
    }

    /// Wakes the app's thread from its wait, from any thread.
    pub fn wake(&self) {
        let looper = self.0.looper.load(Ordering::Acquire);
        if !looper.is_null() {
            // SAFETY: the app thread's looper, held until the glue ends.
            unsafe { sys::ALooper_wake(looper) };
        }
    }

    pub fn native_window(&self) -> Option<NativeWindow> {
        lock(&self.0).window.clone()
    }

    pub fn config(&self) -> Config {
        Config { density: lock(&self.0).density }
    }

    /// Waits up to `wait` (forever for None) for something to happen, then hands `f` each activity event
    /// queued since; input is read with [`App::input_events`].
    pub fn poll_events(&self, wait: Option<Duration>, mut f: impl FnMut(MainEvent)) {
        let queued = !lock(&self.0).queue.is_empty();
        // Whatever woke it (a command, input, a callback or the time), the queue is read below.
        if !queued {
            let _ = poll_once(wait);
        }
        loop {
            let Some((seq, command)) = lock(&self.0).queue.pop_front() else { break };
            match command {
                Command::Window(window) => {
                    let opened = window.is_some();
                    if opened {
                        lock(&self.0).window = window;
                        f(MainEvent::InitWindow);
                    } else {
                        f(MainEvent::TerminateWindow);
                        lock(&self.0).window = None;
                    }
                }
                Command::Input(queue) => self.attach(queue),
                Command::Event(MainEvent::ConfigChanged) => {
                    self.read_config();
                    f(MainEvent::ConfigChanged);
                }
                Command::Event(e) => f(e),
            }
            lock(&self.0).done = seq;
            self.0.seen.notify_all();
        }
    }

    /// Hands each waiting input event to `f`, which says whether it took it.
    pub fn input_events(&self, mut f: impl FnMut(&InputEvent<'_>) -> bool) {
        let Some(queue) = lock(&self.0).input else { return };
        loop {
            let mut event = std::ptr::null_mut();
            // SAFETY: the queue stays attached on this thread until a command on this thread detaches it.
            if unsafe { sys::AInputQueue_getEvent(queue.as_ptr(), &mut event) } < 0 || event.is_null() {
                return;
            }
            // SAFETY: as above; an event the input method took first is finished by it.
            if unsafe { sys::AInputQueue_preDispatchEvent(queue.as_ptr(), event) } != 0 {
                continue;
            }
            // SAFETY: the event lives until finished, after `f` returns.
            let handled = f(&unsafe { InputEvent::new(&*event) });
            // SAFETY: an event got from this queue, finished once.
            unsafe { sys::AInputQueue_finishEvent(queue.as_ptr(), event, c_int::from(handled)) };
        }
    }

    fn attach(&self, queue: Option<NonNull<sys::AInputQueue>>) {
        let mut state = lock(&self.0);
        if let Some(old) = state.input.take() {
            // SAFETY: the queue attached here before, still alive while its callback waits.
            unsafe { sys::AInputQueue_detachLooper(old.as_ptr()) };
        }
        if let Some(new) = queue {
            let looper = self.0.looper.load(Ordering::Acquire);
            // SAFETY: a live queue onto this thread's looper.
            unsafe { sys::AInputQueue_attachLooper(new.as_ptr(), looper, INPUT, None, std::ptr::null_mut()) };
            state.input = Some(new);
        }
    }

    fn read_config(&self) {
        let Some(assets) = self.0.assets else { return };
        // SAFETY: a configuration made, filled and deleted here.
        let density = unsafe {
            let c = sys::AConfiguration_new();
            if c.is_null() {
                return;
            }
            sys::AConfiguration_fromAssetManager(c, assets.0.as_ptr());
            let d = sys::AConfiguration_getDensity(c);
            sys::AConfiguration_delete(c);
            d
        };
        lock(&self.0).density = density;
    }
}

/// The glue held by the activity (`ANativeActivity::instance`).
fn shared<'a>(activity: *mut ANativeActivity) -> Option<&'a Arc<Shared>> {
    // SAFETY: the system passes the activity it made; `instance` is the box set in onCreate, freed in onDestroy.
    unsafe { activity.as_ref()?.instance.cast::<Arc<Shared>>().as_ref() }
}

/// Queues `command` for the app's thread and wakes it; waits until it is seen when `wait`.
fn send(activity: *mut ANativeActivity, command: Command, wait: bool) {
    let Some(shared) = shared(activity) else { return };
    let mut state = lock(shared);
    state.sent += 1;
    let seq = state.sent;
    state.queue.push_back((seq, command));
    let looper = shared.looper.load(Ordering::Acquire);
    if !looper.is_null() {
        // SAFETY: the app thread's looper, acquired for as long as the glue lives.
        unsafe { sys::ALooper_wake(looper) };
    }
    while wait && state.done < seq && !state.ended {
        state = shared.seen.wait(state).unwrap_or_else(std::sync::PoisonError::into_inner);
    }
}

fn event(activity: *mut ANativeActivity, e: MainEvent) {
    send(activity, Command::Event(e), false);
}

unsafe extern "C" fn on_start(a: *mut ANativeActivity) {
    event(a, MainEvent::Start);
}

unsafe extern "C" fn on_resume(a: *mut ANativeActivity) {
    event(a, MainEvent::Resume);
}

unsafe extern "C" fn on_save_instance_state(_: *mut ANativeActivity, size: *mut usize) -> *mut c_void {
    if !size.is_null() {
        // SAFETY: the system's out parameter.
        unsafe { *size = 0 };
    }
    std::ptr::null_mut()
}

unsafe extern "C" fn on_pause(a: *mut ANativeActivity) {
    event(a, MainEvent::Pause);
}

unsafe extern "C" fn on_stop(a: *mut ANativeActivity) {
    event(a, MainEvent::Stop);
}

unsafe extern "C" fn on_destroy(a: *mut ANativeActivity) {
    let Some(shared) = shared(a).cloned() else { return };
    event(a, MainEvent::Destroy);
    let mut state = lock(&shared);
    while !state.ended {
        state = shared.seen.wait(state).unwrap_or_else(std::sync::PoisonError::into_inner);
    }
    drop(state);
    // SAFETY: the box set in onCreate, taken back once; no callback comes after this one.
    unsafe {
        let activity = &mut *a;
        drop(Box::from_raw(activity.instance.cast::<Arc<Shared>>()));
        activity.instance = std::ptr::null_mut();
    }
}

unsafe extern "C" fn on_window_focus_changed(a: *mut ANativeActivity, focused: c_int) {
    event(a, if focused != 0 { MainEvent::GainedFocus } else { MainEvent::LostFocus });
}

unsafe extern "C" fn on_native_window_created(a: *mut ANativeActivity, window: *mut ANativeWindow) {
    // SAFETY: the system's live window, held by the value until the app lets it go.
    let window = NonNull::new(window).map(|w| unsafe { NativeWindow::clone_from_ptr(w) });
    send(a, Command::Window(window), true);
}

unsafe extern "C" fn on_native_window_resized(a: *mut ANativeActivity, _: *mut ANativeWindow) {
    event(a, MainEvent::WindowResized);
}

unsafe extern "C" fn on_native_window_redraw_needed(a: *mut ANativeActivity, _: *mut ANativeWindow) {
    event(a, MainEvent::RedrawNeeded);
}

unsafe extern "C" fn on_native_window_destroyed(a: *mut ANativeActivity, _: *mut ANativeWindow) {
    send(a, Command::Window(None), true);
}

unsafe extern "C" fn on_input_queue_created(a: *mut ANativeActivity, queue: *mut sys::AInputQueue) {
    send(a, Command::Input(NonNull::new(queue)), true);
}

unsafe extern "C" fn on_input_queue_destroyed(a: *mut ANativeActivity, _: *mut sys::AInputQueue) {
    send(a, Command::Input(None), true);
}

unsafe extern "C" fn on_content_rect_changed(a: *mut ANativeActivity, _: *const ARect) {
    event(a, MainEvent::ContentRectChanged);
}

unsafe extern "C" fn on_configuration_changed(a: *mut ANativeActivity) {
    event(a, MainEvent::ConfigChanged);
}

unsafe extern "C" fn on_low_memory(a: *mut ANativeActivity) {
    event(a, MainEvent::LowMemory);
}

unsafe extern "Rust" {
    /// The app's entry point, which runs on its own thread for as long as the activity lives.
    safe fn android_main(app: App);
}

/// Called by the system on its main thread for each new activity.
/// # Safety
/// The system's live activity, as `native_activity.h` documents.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ANativeActivity_onCreate(activity: *mut ANativeActivity, _: *mut c_void, _: usize) {
    // SAFETY: the system's activity, alive until onDestroy returns.
    let Some(a) = (unsafe { activity.as_mut() }) else { return };
    // SAFETY: the callback table the system made for this activity.
    let Some(calls) = (unsafe { a.callbacks.as_mut() }) else { return };
    calls.on_start = Some(on_start);
    calls.on_resume = Some(on_resume);
    calls.on_save_instance_state = Some(on_save_instance_state);
    calls.on_pause = Some(on_pause);
    calls.on_stop = Some(on_stop);
    calls.on_destroy = Some(on_destroy);
    calls.on_window_focus_changed = Some(on_window_focus_changed);
    calls.on_native_window_created = Some(on_native_window_created);
    calls.on_native_window_resized = Some(on_native_window_resized);
    calls.on_native_window_redraw_needed = Some(on_native_window_redraw_needed);
    calls.on_native_window_destroyed = Some(on_native_window_destroyed);
    calls.on_input_queue_created = Some(on_input_queue_created);
    calls.on_input_queue_destroyed = Some(on_input_queue_destroyed);
    calls.on_content_rect_changed = Some(on_content_rect_changed);
    calls.on_configuration_changed = Some(on_configuration_changed);
    calls.on_low_memory = Some(on_low_memory);
    let shared = Arc::new(Shared {
        state: Mutex::new(State::default()),
        seen: Condvar::new(),
        looper: AtomicPtr::new(std::ptr::null_mut()),
        vm: a.vm,
        activity: a.clazz,
        assets: NonNull::new(a.asset_manager).map(AssetManager),
        internal: path(a.internal_data_path),
        external: path(a.external_data_path),
    });
    a.instance = Box::into_raw(Box::new(shared.clone())).cast();
    let app = App(shared.clone());
    app.read_config();
    let started = std::thread::Builder::new().name("android_main".into()).stack_size(8 << 20).spawn(move || {
        // SAFETY: this thread's looper, held until the glue ends.
        let looper = unsafe { sys::ALooper_prepare(sys::ALOOPER_PREPARE_ALLOW_NON_CALLBACKS) };
        // SAFETY: a live looper.
        unsafe { sys::ALooper_acquire(looper) };
        shared.looper.store(looper, Ordering::Release);
        // Crates we do not own find the VM and activity here; a new activity fills it in again.
        // SAFETY: the process's VM and the activity's global reference, both alive while this thread runs.
        unsafe { ndk_context::initialize_android_context(shared.vm, shared.activity) };
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| android_main(app)));
        // SAFETY: filled in above, on this thread.
        unsafe { ndk_context::release_android_context() };
        let mut state = lock(&shared);
        if let Some(queue) = state.input.take() {
            // SAFETY: the queue this thread attached.
            unsafe { sys::AInputQueue_detachLooper(queue.as_ptr()) };
        }
        state.window = None;
        state.ended = true;
        shared.looper.store(std::ptr::null_mut(), Ordering::Release);
        // SAFETY: the reference taken above.
        unsafe { sys::ALooper_release(looper) };
        drop(state);
        shared.seen.notify_all();
        if ran.is_err() {
            std::process::abort();
        }
    });
    if started.is_err() {
        std::process::abort();
    }
}
