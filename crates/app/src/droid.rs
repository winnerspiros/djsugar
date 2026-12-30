//! The Android shell: the window, the GPU and every input the activity
//! sends, touch, mouse, wheel and keyboard, straight from the activity glue.

use raw_window_handle::{
    AndroidDisplayHandle, DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, WindowHandle,
};
use sugar_droid::input::{Axis, InputEvent, KeyAction, KeyEvent, Keycode, MotionAction, MotionEvent, ToolType};
use sugar_droid::window::NativeWindow;
use sugar_droid::{App as AndroidApp, MainEvent};
use sugar_ui::Renderer;

use crate::{Key, Mods, Reader, Ui, fail};

const MOUSE: u64 = u64::MAX;
/// Lines a wheel notch scrolls, in points.
const NOTCH: f32 = 44.0;

/// The activity's window, as the GPU takes it: a clone holds the same window (one more reference on it), so the
/// renderer and the shell can each keep one.
#[derive(Clone)]
pub(crate) struct Window(pub(crate) NativeWindow);

impl HasWindowHandle for Window {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = raw_window_handle::AndroidNdkWindowHandle::new(self.0.ptr().cast());
        #[allow(unsafe_code, reason = "the window is held by this value for as long as the handle borrows it")]
        Ok(unsafe { WindowHandle::borrow_raw(raw_window_handle::RawWindowHandle::AndroidNdk(raw)) })
    }
}

impl HasDisplayHandle for Window {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        #[allow(unsafe_code, reason = "Android has one display and its handle carries nothing")]
        Ok(unsafe { DisplayHandle::borrow_raw(RawDisplayHandle::Android(AndroidDisplayHandle::new())) })
    }
}

/// The screen's refreshes, as the phone's choreographer calls the app back at each one asked for: frames are
/// begun on them, so each is shown a whole number of refreshes after the last, never 8 then 25 ms apart.
#[allow(unsafe_code, reason = "the choreographer is a C API; its callback only stores a number")]
mod beat {
    use std::sync::atomic::{AtomicI64, Ordering};

    /// When the refresh last asked for is due, in ns; 0 once it came.
    static DUE: AtomicI64 = AtomicI64::new(0);
    /// When the last refresh called back began, in ns of the monotonic clock; 0 before any.
    static AT: AtomicI64 = AtomicI64::new(0);

    // The 64-bit callback: the older one hands the time in a C long, which on 32-bit phones wraps every 2 s.
    unsafe extern "C" fn called(at: i64, _: *mut std::os::raw::c_void) {
        AT.store(at, Ordering::Release);
        DUE.store(0, Ordering::Release);
    }

    /// Asks to be called back at the first refresh `delay_ms` from now, unless one already asked comes as soon;
    /// false without a choreographer.
    pub fn ask(delay_ms: u32) -> bool {
        let due = now() + i64::from(delay_ms) * 1_000_000;
        let asked = DUE.load(Ordering::Acquire);
        // One asked for later stays asked; a touch meanwhile wants the next refresh, so another is asked too.
        if asked != 0 && asked <= due + 2_000_000 {
            return true;
        }
        // SAFETY: called on the looper thread that polls, which the choreographer needs; the callback outlives it.
        let ok = unsafe {
            let c = sugar_droid::sys::AChoreographer_getInstance();
            if !c.is_null() {
                sugar_droid::sys::AChoreographer_postFrameCallbackDelayed64(
                    c,
                    Some(called),
                    std::ptr::null_mut(),
                    delay_ms,
                );
            }
            !c.is_null()
        };
        if ok {
            DUE.store(due, Ordering::Release);
        }
        ok
    }

    /// Forgets the refreshes of an activity before this one: a callback it asked for went with its thread and never
    /// comes, and its last refresh is no time to space this one's frames from.
    pub fn forget() {
        DUE.store(0, Ordering::Release);
        AT.store(0, Ordering::Release);
    }

    /// Lets go of a callback asked for that never came, so the next ask posts a fresh one.
    pub fn drop_due() {
        DUE.store(0, Ordering::Release);
    }

    /// When the callback asked for is due, in ns; 0 when none is waited for.
    pub fn due() -> i64 {
        DUE.load(Ordering::Acquire)
    }

    /// When the last refresh called back began.
    pub fn last() -> i64 {
        AT.load(Ordering::Acquire)
    }

    /// The monotonic clock the choreographer's times are on, in ns.
    pub fn now() -> i64 {
        djsugar_engine::monotonic_ns()
    }
}

/// The rate asked for when the display's own rates cannot be read: the system gives the nearest it has.
const TOP_HZ: f32 = 120.0;

/// Asks the system to refresh the app's surface at `hz` where it can without a visible switch, and says what came of
/// it: at the top rate while things move, as a phone otherwise may keep the app at 60 Hz.
fn rate(native: &NativeWindow, hz: f32) -> String {
    match native.set_frame_rate_seamless(hz) {
        Ok(()) => format!("asked the screen for {hz} Hz for the app's surface: the system took it"),
        Err(e) => format!("asked the screen for {hz} Hz for the app's surface: the system refused it ({e})"),
    }
}

/// How long a window's size and density hold still before the log says them: a dragged window says its last.
const RESTED: std::time::Duration = std::time::Duration::from_millis(500);

/// The short side of a phone held sideways, in dp.
const PHONE_SHORT_DP: f32 = 411.0;
/// Pixels across a 1080p desktop's short side, at its own scale.
const DESK_SHORT: f32 = 1080.0;

struct Shell {
    app: AndroidApp,
    ui: Ui,
    gpu: Option<(Window, Renderer<'static>)>,
    /// The renderer kept while the window is away, with all it made on the GPU.
    held: Option<Renderer<'static>>,
    /// The GPU, asked for as the app starts and taken by its first window.
    early: Option<std::thread::JoinHandle<Option<sugar_ui::Early>>>,
    size: (u32, u32),
    /// The window's size, density and scale as last fitted, and when they changed if the log has not said so yet.
    fitted: (u32, u32, u32, f32),
    unsaid: Option<std::time::Instant>,
    /// Which display the window is on and whether it shares the screen, as last fitted.
    placed: Placed,
    /// The density could not be read once already, and the log has said so.
    density_unread: bool,
    /// When the last change of size or density came, until a frame is drawn at it; then how long that took.
    redrawn: (Option<std::time::Instant>, Option<u128>),
    cursor: (f32, f32),
    /// A right or middle click is down; its release is not a tap.
    side_click: bool,
    /// The mouse or the pen is pressed as a tap or drag: fingers that touch meanwhile are the hand holding it.
    pen_down: bool,
    keyboard: bool,
    /// The last key press taken, by key, when it went down and when it came (a held key repeats with one down time): a keyboard that hands the same press over twice
    /// (some do, when the app has no text box of Android's own) types it once.
    pressed: (Keycode, i64, i64),
    started: bool,
    drawn: bool,
    dirty: bool,
    /// The phone may turn the app upright (the player is shown) and the turn is held; unasked before the first.
    way: Option<(bool, bool)>,
    /// A window or configuration change came in this batch of events: fitted once after it.
    refit: bool,
    /// The count of changes to the field made here that the phone's keyboard was last told of.
    /// The words and caret the phone's keyboard has: what it last gave, or was last given.
    told: (String, usize, usize),
    /// When the last frame was begun, and how long frames take to draw, smoothed.
    last: std::time::Instant,
    drawing: std::time::Duration,
    /// When the loop last came back from looking for input.
    looked: std::time::Instant,
    beat: Beat,
    /// The phone's time on the first finger landing or lifting not yet drawn, in ns; 0 for none.
    touched: i64,
    /// The refreshes a second last asked of the screen: sixty while nothing moves faster, at most the cap.
    asked: f32,
    /// The display's top rate, read as the window opens.
    top: f32,
    /// The screen was last slowed because the system said the device is severely hot.
    hot: bool,
}

/// The highest refresh rate the phone's display offers, read from its modes, with what was found said once in the
/// log; `TOP_HZ` when they cannot be read. The rate to ask the system for the app's surface.
#[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
fn top_hz() -> f32 {
    use jni::objects::{JObject, JObjectArray};
    use jni::{jni_sig, jni_str};
    let Some(app) = crate::android::app() else { return TOP_HZ };
    // SAFETY: the pointers are the running activity's own, alive while the app is.
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let read = vm.attach_current_thread(|env| -> jni::errors::Result<Vec<f32>> {
        // SAFETY: as above; the activity outlives this call.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let display = env.call_method(&activity, jni_str!("getDisplay"), jni_sig!("()Landroid/view/Display;"), &[])?;
        let display = display.l()?;
        let sig = jni_sig!("()[Landroid/view/Display$Mode;");
        let modes = env.call_method(&display, jni_str!("getSupportedModes"), sig, &[])?.l()?;
        let modes = env.cast_local::<JObjectArray>(modes)?;
        let mut rates = Vec::new();
        for n in 0..modes.len(env)? {
            let mode = modes.get_element(env, n)?;
            rates.push(env.call_method(&mode, jni_str!("getRefreshRate"), jni_sig!("()F"), &[])?.f()?);
        }
        Ok(rates)
    });
    let top = read.as_deref().unwrap_or(&[]).iter().copied().filter(|r| r.is_finite() && *r > 0.0).reduce(f32::max);
    match (top, read) {
        (Some(hz), Ok(mut rates)) => {
            // Each rate is offered once per screen size: said once, as whole hertz.
            rates.sort_by(|a, b| b.total_cmp(a));
            rates.dedup_by(|a, b| (*a - *b).abs() < 0.5);
            let rates: Vec<String> = rates.iter().map(|r| format!("{r:.0}")).collect();
            let rates = rates.join(", ");
            crate::log::note(&format!("the display's modes offer {rates} Hz: the app's surface wants {hz:.0} Hz"));
            hz
        }
        (None, Ok(_)) => {
            crate::log::note(&format!("the display told no refresh rates: {TOP_HZ} Hz is assumed"));
            TOP_HZ
        }
        (_, Err(e)) => {
            crate::log::note(&format!("the display's refresh rates could not be read ({e}): {TOP_HZ} Hz is assumed"));
            TOP_HZ
        }
    }
}

/// The window's density as it is now, the display it is on, and whether it shares the screen (split, a pop-up or
/// a desktop's free window).
#[derive(Clone, Copy, PartialEq, Eq)]
struct Placed {
    dpi: u32,
    /// The window's own size in pixels as the activity's resources have it, 0 by 0 when unread.
    px: (u32, u32),
    display: i32,
    shared: bool,
}

/// Asks the activity for its density, display and window mode as they are now.
#[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
fn placed() -> Result<Placed, String> {
    use jni::objects::JObject;
    use jni::{jni_sig, jni_str};
    let app = crate::android::app().ok_or("no activity")?;
    // SAFETY: the pointers are the running activity's own, alive while the app is.
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<Placed> {
        // SAFETY: as above; the activity outlives this call.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let res =
            env.call_method(&activity, jni_str!("getResources"), jni_sig!("()Landroid/content/res/Resources;"), &[]);
        let res = res?.l()?;
        let sig = jni_sig!("()Landroid/content/res/Configuration;");
        let config = env.call_method(&res, jni_str!("getConfiguration"), sig, &[])?.l()?;
        let dpi = env.get_field(&config, jni_str!("densityDpi"), jni_sig!("I"))?.i()?;
        let sig = jni_sig!("()Landroid/util/DisplayMetrics;");
        let metrics = env.call_method(&res, jni_str!("getDisplayMetrics"), sig, &[])?.l()?;
        let w = env.get_field(&metrics, jni_str!("widthPixels"), jni_sig!("I"))?.i()?;
        let h = env.get_field(&metrics, jni_str!("heightPixels"), jni_sig!("I"))?.i()?;
        let display = env.call_method(&activity, jni_str!("getDisplay"), jni_sig!("()Landroid/view/Display;"), &[])?;
        let display = env.call_method(&display.l()?, jni_str!("getDisplayId"), jni_sig!("()I"), &[])?.i()?;
        let shared = env.call_method(&activity, jni_str!("isInMultiWindowMode"), jni_sig!("()Z"), &[])?.z()?;
        Ok(Placed { dpi: dpi.max(1) as u32, px: (w.max(0) as u32, h.max(0) as u32), display, shared })
    })
    .map_err(|e| e.to_string())
}

/// Where the loop stands with the screen's refreshes.
struct Beat {
    /// The choreographer calls back; without it frames are spaced by the clock.
    on: bool,
    /// The refresh the last frame was begun on, the last one seen, and the screen's period, all in ns.
    drawn: i64,
    seen: i64,
    period: i64,
    /// Frames begun on a refresh, those begun on the clock as one did not call back, and those begun by a video's
    /// picture as it came.
    counted: (u32, u32, u32),
    /// When the counts were last told, in ns.
    told: i64,
    /// A step between refreshes that is no screen's rate was told once.
    odd: bool,
    /// Whether the refresh last asked for was the next one, and how many longer steps came in a row.
    single: bool,
    longer: u8,
    /// When the refresh after `seen` was first asked for, in ns.
    asked: i64,
    /// Frames begun at once for a finger landing or lifting, since the counts were last told.
    pressed: u32,
    /// From each press's own time, as the phone stamped it, to its frame handed to the GPU, in ms.
    answered: Vec<f32>,
    /// Refreshes asked for in a row that never called back, and when the clock took over (ns) with the refresh
    /// seen then, to try the choreographer again.
    missed: u8,
    off_at: i64,
    off_seen: i64,
}

impl Beat {
    /// The S23 Ultra's 120 Hz until a pair of refreshes closer than that is seen.
    const PERIOD: i64 = 8_333_333;
    /// A refresh asked for and not come in this long is taken as the choreographer not calling back.
    const DEAF: i64 = 250_000_000;
    /// Callbacks missed in a row before the clock takes over: one stall of the app's own thread (a slow tick
    /// keeps the looper from running the callback) is no deaf choreographer.
    const MISSES: u8 = 4;
    /// How often, spaced by the clock, the choreographer is asked again.
    const RETRY: i64 = 2_000_000_000;
}

impl Beat {
    /// Asks for the refresh the next frame is due on: the next one for a touch, else the one a whole number of
    /// refreshes after the last frame that comes nearest the frame gap.
    fn ask(&mut self, touched: bool, gap: std::time::Duration) {
        let n = crate::state::Pace::spacing(touched, gap, self.period);
        self.single = n <= 1;
        let now = beat::now();
        if self.asked <= self.seen {
            self.asked = now;
        }
        let asked = beat::due();
        if asked != 0 && now - asked > Self::DEAF {
            // Asked and not come: after a stall the looper never ran it; post a fresh one, and only after several
            // misses in a row is the choreographer taken as deaf (and asked again later, see `retry`).
            beat::drop_due();
            self.missed = self.missed.saturating_add(1);
            if self.missed >= Self::MISSES {
                self.go_deaf(now);
                return;
            }
        }
        if !beat::ask(crate::state::Pace::ask_in(now, self.drawn, n, self.period)) {
            (self.on, self.off_at) = (false, i64::MAX);
            crate::log::note(
                "the phone has no choreographer for the screen's refreshes: frames are spaced by the clock",
            );
        }
    }

    fn go_deaf(&mut self, now: i64) {
        (self.on, self.missed, self.off_at, self.off_seen) = (false, 0, now, beat::last());
        crate::log::note("the screen's refreshes do not call the app back: its frames are spaced by the clock");
    }

    /// Spaced by the clock: the choreographer is asked again every so often, and frames go back on the refreshes
    /// as soon as one calls back.
    fn retry(&mut self) {
        if self.on || self.off_at == i64::MAX {
            return;
        }
        let now = beat::now();
        if beat::last() != self.off_seen {
            (self.on, self.missed) = (true, 0);
            crate::log::note("the screen's refreshes call the app back again: frames are begun on them");
        } else if now - self.off_at > Self::RETRY {
            self.off_at = now;
            beat::drop_due();
            beat::ask(0);
        }
    }

    /// A frame gap made a whole number of refreshes, for frames spaced by the clock: 16 ms by the clock drifts
    /// against a 16.67 ms pair of refreshes and is shown one refresh early every twelfth frame.
    fn whole(&self, gap: std::time::Duration) -> std::time::Duration {
        if gap.is_zero() {
            return gap;
        }
        let n = crate::state::Pace::refreshes(gap, self.period);
        std::time::Duration::from_nanos(u64::try_from(n * self.period).unwrap_or(0))
    }

    /// Whether a frame is to be begun now: only just after a refresh called back, and the one it is due on.
    fn due(&mut self, touched: bool, moving: bool, ui: &Ui) -> bool {
        let at = beat::last();
        if at == self.seen {
            return false;
        }
        self.missed = 0;
        if self.seen == 0 {
            crate::log::note("the screen's refreshes call the app back: frames are begun on them");
        }
        let step = at - self.seen;
        // Refreshes closer than thought are taken at once; farther apart, only when several in a row say so, each
        // asked for before the refresh it stepped over.
        let single = self.single && crate::state::Pace::asked_in_time(self.seen, self.asked, self.period);
        if self.seen != 0
            && let Some(period) = crate::state::Pace::period_after(self.period, step, single, &mut self.longer)
        {
            let way = if period > self.period { "slower" } else { "faster" };
            self.period = period;
            crate::log::note(&format!("the screen refreshes every {:.2} ms, {way} than before", period as f64 / 1e6));
        } else if self.seen != 0
            && step > 4_000_000
            && step < self.period - 200_000
            && crate::state::Pace::period_of(step).is_none()
            && !self.odd
        {
            self.odd = true;
            crate::log::note(&format!(
                "two refreshes came {:.2} ms apart, which is no screen's rate: a late callback, the period \
                 stays {:.2} ms",
                step as f64 / 1e6,
                self.period as f64 / 1e6
            ));
        }
        self.seen = at;
        if !touched && !moving {
            return false;
        }
        let n = crate::state::Pace::spacing(touched, ui.frame_gap(), self.period);
        crate::state::Pace::due_refresh(at, self.drawn, n, self.period)
    }

    /// For low latency: waits until the frame, taking `drawing` and a margin, just meets the next refresh, so the
    /// input it draws is read as late as can be. Says whether it waited.
    fn just_in_time(&self, drawing: std::time::Duration) -> bool {
        let budget = i64::try_from((drawing * 3 / 2).as_nanos()).unwrap_or(i64::MAX).saturating_add(3_000_000);
        let wait = (self.seen + self.period - budget - beat::now()).min(self.period);
        if wait <= 0 {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_nanos(wait as u64));
        true
    }

    /// Whether a press is drawn now rather than at the next refresh: no frame begun within the last refresh, so
    /// the screen has none queued, and this one may still be taken at the coming refresh, a refresh sooner seen.
    fn press_now(&self) -> bool {
        self.on && beat::now() - self.drawn >= self.period
    }

    /// Counts a frame begun, and says every ten seconds how they were spaced and how soon presses were answered.
    /// `touched` is the time the phone stamped the press it answers, 0 for none.
    fn tell(&mut self, gap: std::time::Duration, picture: bool, early: bool, touched: i64) {
        let now = beat::now();
        // A press made while the window was away is no measure of the drawing.
        if touched > 0 && (0..2_000_000_000).contains(&(now - touched)) {
            self.answered.push((now - touched) as f32 / 1e6);
        }
        if early {
            self.drawn = now;
            self.pressed += 1;
        } else if picture {
            self.drawn = now;
            self.counted.2 += 1;
        } else if self.on {
            self.drawn = self.seen;
            self.counted.0 += 1;
        } else {
            self.counted.1 += 1;
        }
        if self.told == 0 {
            self.told = now;
        } else if now - self.told >= 10_000_000_000 {
            crate::log::note(&format!(
                "{} frames begun on the screen's refreshes, {} on the clock and {} as a video's picture came in \
                 {:.1} s, the screen refreshing every {:.2} ms, each frame now {} refreshes after the last",
                self.counted.0,
                self.counted.1,
                self.counted.2,
                (now - self.told) as f64 / 1e9,
                self.period as f64 / 1e6,
                crate::state::Pace::refreshes(gap, self.period)
            ));
            if !self.answered.is_empty() {
                self.answered.sort_by(f32::total_cmp);
                let a = &self.answered;
                let at = |q: f32| a[((a.len() as f32 * q) as usize).min(a.len() - 1)];
                crate::log::note(&format!(
                    "touch to frame: p50 {:.1} ms, p95 {:.1} ms over {} presses, {} begun at once (input event time \
                     -> frame submitted, + queued images: about one refresh, {:.1} ms, under FIFO)",
                    at(0.5),
                    at(0.95),
                    a.len(),
                    self.pressed,
                    self.period as f64 / 1e6
                ));
            }
            self.answered.clear();
            self.pressed = 0;
            self.told = now;
            self.counted = (0, 0, 0);
        }
    }
}

/// How often the app looks after its music when no frame is drawn.
const UNDRAWN: std::time::Duration = std::time::Duration::from_millis(200);

/// How often it looks once the sound rests too: only for a button of the notification, or the window back.
const RESTING: std::time::Duration = std::time::Duration::from_millis(500);

/// How long a key typed on the phone's keyboard waits at most to be seen.
const TYPING: std::time::Duration = std::time::Duration::from_millis(16);

impl Shell {
    fn open(&mut self) {
        let Some(native) = self.app.native_window() else { return };
        if self.started {
            self.ui.rescan_on_return();
        }
        self.started = true;
        // A buffer left at a size set earlier is stretched to the window, which blurs; 0 by 0 follows the window.
        let _ = native.set_buffers_geometry(0, 0, 0);
        self.top = top_hz();
        crate::log::note(&format!("{}, its top rate", rate(&native, self.top)));
        self.asked = self.top;
        // Read once, before any refresh is seen; the rate stands for the screen's period until refreshes show it.
        if self.beat.seen == 0 && self.beat.period == Beat::PERIOD {
            self.beat.period = (1e9 / f64::from(top_hz())) as i64;
        }
        let window = Window(native);
        let size = (window.0.width().max(1) as u32, window.0.height().max(1) as u32);
        crate::stage("window");
        let kept = crate::store::dir().map(|d| d.join("cache"));
        let held = self.held.take().and_then(|mut r| match r.take_window(window.clone(), size.0, size.1) {
            Ok(()) => Some(r),
            Err(e) => {
                crate::log::note(&format!("the GPU kept could not draw on the new window ({e}): made anew"));
                None
            }
        });
        let renderer = match held {
            Some(held) => held,
            None => {
                let early = self.early.take().and_then(|made| made.join().ok()).flatten();
                let (backend, vsync) = (crate::settings::renderer(), self.ui.state.settings.vsync());
                let made = Renderer::new(window.clone(), size.0, size.1, kept.as_deref(), early, backend, vsync);
                let made = made.unwrap_or_else(|e| fail(&e));
                crate::log::drawn_by(&made.about);
                made
            }
        };
        crate::stage("gpu ready");
        self.gpu = Some((window, renderer));
        self.ui.state.hidden = false;
        self.size = (0, 0);
        self.keyboard = false;
        self.fit();
    }

    /// The surface's own size, followed whenever it really changes; the log says the window's and the buffers'.
    fn steady(&mut self, surface: (u32, u32)) -> (u32, u32) {
        if surface != self.size {
            let px = placed().map(|p| p.px).unwrap_or((0, 0));
            crate::log::note(&format!("the window is {}x{}; buffers {}x{}", px.0, px.1, surface.0, surface.1));
        }
        surface
    }

    /// Matches the drawing to the window's size and density.
    fn fit(&mut self) {
        let Some((window, _)) = &self.gpu else { return };
        let surface = (window.0.width().max(1) as u32, window.0.height().max(1) as u32);
        let size = self.steady(surface);
        let Some((_, renderer)) = &mut self.gpu else { return };
        if size != self.size {
            self.size = size;
            renderer.resize(size.0, size.1);
        }
        // The configuration android-activity keeps is not refreshed when only the density changes (the display
        // size setting, a desk monitor): the activity's own resources are, before the change is handed over.
        let placed = placed().unwrap_or_else(|e| {
            // Said once: it fails the same way on every fit after.
            if !std::mem::replace(&mut self.density_unread, true) {
                crate::log::note(&format!(
                    "the window's density could not be read ({e}): the app's configuration is used"
                ));
            }
            Placed { dpi: self.app.config().density().unwrap_or(160), px: (0, 0), display: -1, shared: false }
        });
        // The surface may be smaller than the window (Samsung's FHD+ setting, a buffer not yet resized at start):
        // its density is the window's in proportion, so the controls keep their size on any of them.
        let dpi = crate::surface_dpi(placed.dpi, size, placed.px);
        // On a big window (Samsung DeX, up to 4K) the density can be low or stale: the controls are then drawn so the
        // short side holds what a 1080p desktop's does, never smaller than on a phone. Sharp at any size, as the
        // drawing is at the window's own pixels.
        let short = size.0.min(size.1) as f32;
        let floor = short / (PHONE_SHORT_DP / crate::UI_SCALE).max(DESK_SHORT);
        let scale = (dpi / 160.0 * crate::UI_SCALE).max(floor);
        // Asked only here, as the window opens, turns or changes: each frame lays out within what was read.
        crate::set_insets(crate::android::safe(&self.app));
        self.ui.resize(size.0, size.1, scale);
        let fitted = (size.0, size.1, dpi as u32, scale);
        if fitted != self.fitted || placed != self.placed {
            self.fitted = fitted;
            self.placed = placed;
            self.unsaid = Some(std::time::Instant::now());
            self.redrawn = (Some(std::time::Instant::now()), None);
        }
        self.dirty = true;
    }

    /// Says once, when a change of resolution, screen or window has come to rest, what the app is drawn at.
    fn say_fit(&mut self) {
        if self.unsaid.is_some_and(|at| at.elapsed() >= RESTED) {
            self.unsaid = None;
            let (w, h, dpi, scale) = self.fitted;
            let Placed { display, shared, .. } = self.placed;
            let mode = if shared { "sharing the screen" } else { "full screen" };
            let first = self.redrawn.1.map_or("not drawn yet".to_string(), |ms| format!("first frame in {ms} ms"));
            crate::log::note(&format!(
                "the window is {w} by {h} at {dpi} dpi: drawn {scale:.2} times its design size, with room for {:.0} by \
                 {:.0}; {mode} on display {display}, {first}",
                w as f32 / scale,
                h as f32 / scale
            ));
        }
    }

    fn draw(&mut self) {
        // Asked for again at each touch of a field: the keyboard may have been put away with the field still on.
        let (typing, asked) = (self.ui.typing(), self.ui.keys_asked());
        let (text, anchor, at, _) = self.ui.typed();
        let now = (text, anchor, at);
        if typing != self.keyboard || (typing && asked) {
            self.keyboard = typing;
            if typing {
                crate::android::keyboard_on(&self.app, &now.0, anchor, at, true);
            } else {
                crate::android::keyboard_off(&self.app);
            }
            self.told = now;
        } else if typing && now != self.told {
            // Not what the phone's keyboard has (a field cleared or another one taken up, a key of a keyboard
            // plugged in, a touch on the field): it is given them, or it would type on from words long gone.
            crate::android::keyboard_on(&self.app, &now.0, anchor, at, false);
            self.told = now;
        }
        // A still page needs no 120 refreshes a second, each costing the panel power; anything moving gets them all.
        // The Frame rate setting slows the panel itself to its cap, which saves the most power.
        let (slow, why) = self.ui.slow_screen();
        let top = self.ui.frame_cap().map_or(self.top, |c| f32::from(c).min(self.top));
        let hz = if slow { 60.0_f32.min(top) } else { top };
        if hz != self.asked
            && let Some(native) = self.app.native_window()
        {
            self.asked = hz;
            let said = rate(&native, hz);
            let hot = why.contains("hot");
            if said.contains("refused") || hot || self.hot {
                crate::log::note(&format!("{said} ({why})"));
            }
            self.hot = hot;
        }
        let Some((_, renderer)) = &mut self.gpu else { return };
        let drawing = std::time::Instant::now();
        self.ui.render(renderer);
        let drew = drawing.elapsed();
        // Drawing past a frame is named apart from the tick's own stages: lists filled, words laid out, pictures sent.
        if drew >= std::time::Duration::from_millis(16) {
            crate::log::note(&format!("the screen's thread took {} ms drawing one frame", drew.as_millis()));
        }
        self.dirty = false;
        if let (Some(at), None) = self.redrawn {
            self.redrawn = (None, Some(at.elapsed().as_millis()));
        }
        if !self.drawn {
            self.drawn = true;
            crate::stage("first frame");
            crate::android::test_mint();
        }
    }

    fn motion(&mut self, e: &MotionEvent<'_>) -> bool {
        use crate::pointer::Tool;
        let index = e.pointer_index();
        let p = e.pointer_at_index(index);
        let tool = match p.tool_type() {
            ToolType::Finger => Tool::Finger,
            ToolType::Stylus => Tool::Pen,
            ToolType::Eraser => Tool::Eraser,
            ToolType::Mouse => Tool::Mouse,
            _ => Tool::Other,
        };
        let mouse = crate::pointer::precise(tool);
        let (x, y) = (p.x(), p.y());
        let b = e.button_state();
        let buttons = crate::pointer::Buttons {
            primary: b.primary(),
            secondary: b.secondary(),
            middle: b.tertiary(),
            back: b.back(),
            pen_side: b.stylus_primary(),
        };
        self.dirty = true;
        let action = e.action();
        if matches!(action, MotionAction::Down | MotionAction::PointerDown | MotionAction::Up | MotionAction::PointerUp)
            && self.touched == 0
        {
            self.touched = e.event_time();
        }
        match action {
            MotionAction::HoverMove | MotionAction::HoverEnter => {
                self.cursor = (x, y);
                self.ui.pointer_move(MOUSE, x, y);
            }
            // Gone out of reach: nothing stays lit under where the pen was last.
            MotionAction::HoverExit => {
                self.cursor = (x, y);
                self.ui.pointer_move(MOUSE, f32::NEG_INFINITY, f32::NEG_INFINITY);
            }
            MotionAction::Scroll => {
                // Ctrl held with the wheel zooms, as on a computer: a keyboard on DeX or a desk tells it here.
                let meta = e.meta_state();
                self.ui.wheel_mods(Mods {
                    shift: meta.shift_on(),
                    ctrl: meta.ctrl_on() || meta.meta_on(),
                    alt: meta.alt_on(),
                    meta: false,
                });
                let (v, h) = (p.axis_value(Axis::Vscroll), p.axis_value(Axis::Hscroll));
                self.ui.wheel(x, y, if v == 0.0 { h } else { v } * NOTCH);
            }
            // A button pressed while the pointer is already down, or hovering: the press that went down with it
            // was decided there.
            MotionAction::ButtonPress if mouse && !self.side_click && !self.pen_down => {
                self.side(tool, buttons, x, y);
            }
            MotionAction::ButtonPress | MotionAction::ButtonRelease if mouse => {}
            MotionAction::Down | MotionAction::PointerDown if mouse => {
                self.cursor = (x, y);
                if !self.side_click && !self.side(tool, buttons, x, y) {
                    self.pen_down = true;
                    self.ui.pointer_down(MOUSE, x, y);
                }
            }
            MotionAction::Move if mouse => {
                self.cursor = (x, y);
                self.ui.pointer_move(MOUSE, x, y);
            }
            MotionAction::Up | MotionAction::PointerUp | MotionAction::Cancel if mouse => {
                self.pen_down = false;
                if !std::mem::take(&mut self.side_click) {
                    self.ui.pointer_up(MOUSE, y);
                }
            }
            MotionAction::Down | MotionAction::PointerDown if !crate::pointer::finger_taken(self.pen_down) => {}
            MotionAction::Down | MotionAction::PointerDown => self.ui.pointer_down(p.pointer_id() as u64, x, y),
            MotionAction::Up | MotionAction::PointerUp => self.ui.pointer_up(p.pointer_id() as u64, y),
            MotionAction::Move => {
                for p in e.pointers() {
                    self.ui.pointer_move(p.pointer_id() as u64, p.x(), p.y());
                }
            }
            MotionAction::Cancel => self.ui.release_all(),
            _ => {
                self.dirty = false;
                return false;
            }
        }
        if self.ui.quit() {
            crate::android::finish(&self.app);
        }
        true
    }

    /// Does what a press other than the main one asks (the long press's menu, Back); false for a main press.
    fn side(&mut self, tool: crate::pointer::Tool, buttons: crate::pointer::Buttons, x: f32, y: f32) -> bool {
        match crate::pointer::click(tool, buttons) {
            crate::pointer::Click::Main => return false,
            crate::pointer::Click::Context => self.ui.context(x, y),
            crate::pointer::Click::Back => {
                self.ui.back();
            }
            crate::pointer::Click::Ignored => {}
        }
        self.side_click = true;
        true
    }

    fn key(&mut self, e: &KeyEvent<'_>) -> bool {
        let meta = e.meta_state();
        let mods =
            Mods { shift: meta.shift_on(), ctrl: meta.ctrl_on() || meta.meta_on(), alt: meta.alt_on(), meta: false };
        let code = e.key_code();
        let key = match code {
            Keycode::BACK => {
                if e.action() == KeyAction::Up {
                    return true;
                }
                // Back closes what is open; with nothing open it asks whether to leave.
                if !self.ui.back() {
                    self.ui.ask_quit();
                }
                self.dirty = true;
                if self.ui.quit() {
                    crate::android::finish(&self.app);
                }
                return true;
            }
            Keycode::DEL => Key::Backspace,
            Keycode::FORWARD_DEL => Key::Delete,
            Keycode::ESCAPE => Key::Escape,
            Keycode::ENTER | Keycode::NUMPAD_ENTER => Key::Enter,
            Keycode::TAB => Key::Tab,
            Keycode::SPACE => Key::Space,
            Keycode::DPAD_UP => Key::Up,
            Keycode::DPAD_DOWN => Key::Down,
            Keycode::DPAD_LEFT => Key::Left,
            Keycode::DPAD_RIGHT => Key::Right,
            Keycode::PAGE_UP => Key::PageUp,
            Keycode::PAGE_DOWN => Key::PageDown,
            Keycode::MOVE_HOME => Key::Home,
            Keycode::MOVE_END => Key::End,
            Keycode::MEDIA_PLAY_PAUSE => Key::PlayPause,
            Keycode::MEDIA_NEXT => Key::NextTrack,
            Keycode::MEDIA_PREVIOUS => Key::PrevTrack,
            f if f.function().is_some() => Key::F(f.function().unwrap_or(1)),
            _ => {
                // The layout's character with only Shift and Caps Lock, so Ctrl+O reads as o.
                let shift = meta.0 & 0x0010_00c1;
                match key_char(&self.app, e.device_id(), code, shift) {
                    Some(c) => {
                        let ctrl = mods.ctrl && e.action() == KeyAction::Down;
                        Key::Char(crate::keys::deck_char(c, crate::keys::android(code.0 as u32), ctrl))
                    }
                    _ => return false,
                }
            }
        };
        self.dirty = true;
        // On-screen keyboards make their keys with no times (0 and 0), so two of their presses look alike: only
        // a key with its own times is known to be one press handed over twice.
        if e.action() == KeyAction::Down && e.repeat_count() == 0 && e.down_time() != 0 {
            let press = (code, e.down_time(), e.event_time());
            if press == self.pressed {
                crate::log::note(&format!("keyboard: {code:?} handed over twice, taken once"));
                return true;
            }
            self.pressed = press;
        }
        match e.action() {
            KeyAction::Up => self.ui.key_up(key),
            KeyAction::Down => match key {
                // The phone's field types the letter itself, once, whether its keyboard took the key or not.
                Key::Char(_) if self.keyboard && self.ui.typing() && !mods.ctrl => return false,
                Key::Char(c) if self.ui.typing() && !mods.ctrl => self.ui.text(c.encode_utf8(&mut [0; 4])),
                Key::F(_) | Key::Char(_) if e.repeat_count() > 0 && !self.ui.typing() => {}
                key => self.ui.key(key, mods),
            },
            other => crate::log::note(&format!("keyboard: {other:?} of {code:?} not taken")),
        }
        if self.ui.quit() {
            crate::android::finish(&self.app);
        }
        true
    }
}

/// The character `code` types with `meta` on the keyboard `device`, by its layout (`KeyCharacterMap`); None for a
/// key that types none or only an accent to combine.
#[allow(unsafe_code, reason = "JNI hands us raw VM pointers")]
fn key_char(app: &AndroidApp, device: i32, code: Keycode, meta: i32) -> Option<char> {
    use jni::objects::JValue;
    use jni::{jni_sig, jni_str};
    const COMBINING_ACCENT: i32 = i32::MIN;
    // SAFETY: the running activity's VM, alive while the app is.
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let typed = vm.attach_current_thread(|env| -> jni::errors::Result<i32> {
        let sig = jni_sig!("(I)Landroid/view/KeyCharacterMap;");
        let load = jni_str!("load");
        let map = env.call_static_method(jni_str!("android/view/KeyCharacterMap"), load, sig, &[JValue::Int(device)]);
        let map = map?.l()?;
        let args = [JValue::Int(code.0), JValue::Int(meta)];
        env.call_method(&map, jni_str!("get"), jni_sig!("(II)I"), &args)?.i()
    });
    let c = typed.ok().filter(|&c| c != 0 && c & COMBINING_ACCENT == 0)?;
    char::from_u32(c as u32)
}

/// Hands the input come in to the app.
fn read_input(app: &AndroidApp, shell: &mut Shell) {
    app.input_events(|e| match e {
        InputEvent::Motion(m) => shell.motion(m),
        InputEvent::Key(k) => shell.key(k),
        InputEvent::Other => false,
    });
}

pub fn run(app: AndroidApp, read: Reader) {
    beat::forget();
    let early = std::thread::Builder::new()
        .name("gpu".into())
        .spawn(|| sugar_ui::Early::new(crate::settings::renderer()).ok())
        .ok();
    let ui = Ui::new(read);
    crate::stage("painter ready");
    let mut shell = Shell {
        app: app.clone(),
        ui,
        gpu: None,
        held: None,
        early,
        size: (0, 0),
        fitted: (0, 0, 0, 0.0),
        unsaid: None,
        placed: Placed { dpi: 0, px: (0, 0), display: -1, shared: false },
        density_unread: false,
        redrawn: (None, None),
        cursor: (0.0, 0.0),
        pen_down: false,
        side_click: false,
        keyboard: false,
        pressed: (Keycode::UNKNOWN, 0, 0),
        started: false,
        drawn: false,
        dirty: true,
        way: None,
        refit: false,
        told: (String::new(), 0, 0),
        last: std::time::Instant::now(),
        drawing: std::time::Duration::ZERO,
        looked: std::time::Instant::now(),
        beat: Beat {
            on: true,
            drawn: 0,
            seen: 0,
            period: Beat::PERIOD,
            counted: (0, 0, 0),
            told: 0,
            odd: false,
            single: true,
            longer: 0,
            asked: 0,
            pressed: 0,
            answered: Vec::new(),
            missed: 0,
            off_at: 0,
            off_seen: 0,
        },
        touched: 0,
        asked: 0.0,
        top: TOP_HZ,
        hot: false,
    };
    crate::stage("waiting for window");
    loop {
        // A touch is drawn at the next refresh; what only moves by itself on a whole number of refreshes after
        // the last frame, as near its frame gap as that comes.
        let gap = shell.beat.whole(shell.ui.frame_gap());
        let due = gap.saturating_sub(shell.last.elapsed());
        let want = shell.gpu.is_some() && (shell.dirty || shell.ui.animating());
        if want {
            shell.beat.retry();
        }
        if want && shell.beat.on {
            shell.beat.ask(shell.dirty, shell.ui.frame_gap());
        }
        let wait = match (shell.gpu.is_some(), shell.dirty, shell.ui.animating()) {
            (true, _, _) if want && shell.beat.on => Some(UNDRAWN),
            (true, true, _) => Some(std::time::Duration::ZERO),
            (true, false, true) => Some(due.min(UNDRAWN)),
            // Undrawn (hidden, or nothing moving) the app still wakes to play on: the next song in Listen, and
            // what the notification's buttons ask.
            _ if shell.ui.state.resting => Some(RESTING),
            _ => Some(UNDRAWN),
        };
        // What the phone's keyboard types wakes nothing here: asked after each frame's time while it is up.
        let wait = if shell.keyboard { wait.map(|w| w.min(TYPING)) } else { wait };
        let (mut quit, mut closing) = (false, false);
        // A still screen wakes to a shake for the bubbles; within an undrawn wait at most.
        shell.dirty |= crate::tilt::stirred();
        // What the thread did since it last looked for input: a frame, a tick, the events handled last time.
        shell.ui.busy(shell.looked.elapsed());
        app.poll_events(wait, |event| {
            match event {
                MainEvent::InitWindow => {
                    crate::stage("resumed");
                    crate::android::immersive(&app);
                    shell.open();
                }
                MainEvent::TerminateWindow => {
                    crate::stage("suspended");
                    shell.ui.release_all();
                    shell.held = shell.gpu.take().and_then(|(_, r)| r.lose_window());
                    shell.gpu = None;
                    shell.drawn = false;
                    // Nobody sees the bubbles lean: the sensor that tells of it is let sleep.
                    crate::tilt::lean(false);
                }
                MainEvent::WindowResized | MainEvent::ConfigChanged | MainEvent::ContentRectChanged => {
                    shell.refit = true;
                }
                MainEvent::RedrawNeeded => shell.dirty = true,
                MainEvent::GainedFocus => {
                    djsugar_engine::background::resumed();
                    crate::android::immersive(&app);
                    shell.fit();
                    shell.ui.rescan_if_empty();
                    shell.dirty = true;
                }
                MainEvent::LostFocus => {
                    shell.ui.release_all();
                    shell.dirty = true;
                }
                MainEvent::Destroy => {
                    quit = true;
                    closing = crate::android::finishing(&app);
                }
                _ => {}
            }
        });
        // A turn sends a resize, a configuration and a content rectangle at once: the swapchain is built once for them.
        if std::mem::take(&mut shell.refit) {
            shell.fit();
        }
        shell.looked = std::time::Instant::now();
        crate::update::idle(shell.ui.on_air(), shell.gpu.is_some());
        shell.say_fit();
        // A video's picture come due is drawn at once, unless the page is drawn oftener than they come anyway. It
        // does not wait for a refresh asked for: asked that late, one comes a refresh later every few pictures.
        let sampled = std::time::Duration::from_millis(crate::state::Pace::sampled(crate::video::smooth()));
        let picture = crate::video::brought() && shell.gpu.is_some() && shell.ui.frame_gap() > sampled;
        // The decks always lie on their side; the lock only holds the player where it is.
        // What the phone's keyboard typed, a word or a swipe or a deletion, comes whole.
        if shell.keyboard
            && let Some((text, anchor, at, enter)) = crate::android::keyboard_typed(&app)
        {
            // Words the app changed itself since it last told the keyboard, as by the cross that clears them,
            // stand: what the keyboard says of the old ones, such as a word it was still forming and ends at
            // that very touch, is let go, and the drawing that follows gives it the new.
            let (now, a, b, _) = shell.ui.typed();
            if (now, a, b) == shell.told {
                shell.ui.set_typed(&text, anchor, at);
                shell.told = (text, anchor, at);
            }
            if enter {
                shell.ui.key(Key::Enter, Mods::default());
            }
            shell.dirty = true;
        }
        let way = (shell.ui.upright_allowed(), shell.ui.rotation_locked());
        if shell.way != Some(way) {
            shell.way = Some(way);
            crate::android::orient(&app, way.0, way.1);
        }
        if quit {
            if closing || crate::android::QUITTING.load(std::sync::atomic::Ordering::Relaxed) {
                // Nothing keeps playing after Quit, or after the app is swiped away: the audio, the models' and
                // the download threads end with the process, and the notification with them.
                crate::end::now(0);
            }
            return;
        }
        read_input(&app, &mut shell);
        // A finger landing or lifting is drawn at once, before layout waits on a refresh to come: the batch of
        // events above is all in, and with no frame begun in the last refresh this one is still taken at the next.
        let early = shell.touched != 0 && shell.gpu.is_some() && shell.dirty && shell.beat.press_now();
        let draw = if picture || early {
            true
        } else if shell.beat.on {
            shell.beat.due(shell.gpu.is_some() && shell.dirty, shell.gpu.is_some() && shell.ui.animating(), &shell.ui)
        } else {
            shell.gpu.is_some() && (shell.dirty || (shell.ui.animating() && shell.last.elapsed() >= gap))
        };
        if draw {
            let late = shell.gpu.as_ref().is_some_and(|(_, r)| r.just_in_time());
            if late && !picture && !early && shell.beat.just_in_time(shell.drawing) {
                read_input(&app, &mut shell);
            }
            // The gap runs from a frame's start: run from its end, each frame came its own drawing time late.
            let began = std::time::Instant::now();
            if let Some((_, renderer)) = &mut shell.gpu {
                renderer.refresh(1e9 / shell.beat.period as f32);
            }
            shell.draw();
            shell.drawing = (shell.drawing * 7 + began.elapsed()) / 8;
            shell.last = began;
            shell.beat.tell(shell.ui.frame_gap(), picture, early, std::mem::take(&mut shell.touched));
        } else if shell.last.elapsed() >= UNDRAWN {
            shell.ui.state.hidden = shell.gpu.is_none();
            shell.ui.tick();
            shell.last = std::time::Instant::now();
        }
    }
}
