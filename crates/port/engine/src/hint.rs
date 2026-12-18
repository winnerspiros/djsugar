//! Android's performance hints (13 and later): a thread says how long each piece of its work may take and how
//! long it took, and the scheduler picks its core and clock to make it, rather than judging the thread light by its
//! sleeps and letting the clock sink. Elsewhere nothing is said.

use std::time::Duration;

/// One thread's hint session, opened on first use by the thread that uses it.
#[derive(Default)]
pub struct Hint(#[cfg(target_os = "android")] android::Hint);

impl Hint {
    /// After a piece of work that took `took` and was to take at most `target`.
    pub fn told(&mut self, target: Duration, took: Duration) {
        #[cfg(target_os = "android")]
        android::told(&mut self.0, target, took);
        #[cfg(not(target_os = "android"))]
        let _ = (target, took);
    }
}

impl Hint {
    /// Whether a session is open for the thread; `None` before it is first asked for, and always off a phone.
    pub fn is_open(&self) -> Option<bool> {
        #[cfg(target_os = "android")]
        return match self.0 {
            android::Hint::Unasked => None,
            android::Hint::None => Some(false),
            android::Hint::Session { .. } => Some(true),
        };
        #[cfg(not(target_os = "android"))]
        None
    }
}

impl std::fmt::Debug for Hint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hint")
    }
}

#[cfg(target_os = "android")]
mod android {
    use std::ffi::c_void;
    use std::time::Duration;

    type Manager = unsafe extern "C" fn() -> *mut c_void;
    type Create = unsafe extern "C" fn(*mut c_void, *const i32, usize, i64) -> *mut c_void;
    type Target = unsafe extern "C" fn(*mut c_void, i64) -> i32;
    type Report = unsafe extern "C" fn(*mut c_void, i64) -> i32;

    #[derive(Default)]
    pub(super) enum Hint {
        #[default]
        Unasked,
        None,
        Session {
            session: *mut c_void,
            target: Target,
            report: Report,
            asked: i64,
        },
    }

    // SAFETY: a session is opened by the thread that first reports to it, and only that thread reports to it after.
    unsafe impl Send for Hint {}

    pub(super) fn told(hint: &mut Hint, target_time: Duration, took: Duration) {
        let wanted = target_time.as_nanos() as i64;
        if let Hint::Unasked = hint {
            *hint = open(wanted);
        }
        if let Hint::Session { session, target, report, asked } = hint {
            // SAFETY: the session and functions came from libandroid for this thread, and are used on it alone.
            unsafe {
                if *asked != wanted {
                    target(*session, wanted);
                    *asked = wanted;
                }
                report(*session, took.as_nanos() as i64);
            }
        }
    }

    fn open(target: i64) -> Hint {
        // SAFETY: libandroid is always present; each symbol is checked before it is called with its NDK signature.
        unsafe {
            let lib = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
            if lib.is_null() {
                return Hint::None;
            }
            let [manager, create, update, report] = [
                c"APerformanceHint_getManager",
                c"APerformanceHint_createSession",
                c"APerformanceHint_updateTargetWorkDuration",
                c"APerformanceHint_reportActualWorkDuration",
            ]
            .map(|name| libc::dlsym(lib, name.as_ptr()));
            if [manager, create, update, report].iter().any(|f| f.is_null()) {
                return Hint::None;
            }
            let manager = std::mem::transmute::<*mut c_void, Manager>(manager)();
            if manager.is_null() {
                return Hint::None;
            }
            let tid = libc::gettid();
            let session = std::mem::transmute::<*mut c_void, Create>(create)(manager, &tid, 1, target);
            if session.is_null() {
                return Hint::None;
            }
            Hint::Session {
                session,
                target: std::mem::transmute::<*mut c_void, Target>(update),
                report: std::mem::transmute::<*mut c_void, Report>(report),
                asked: target,
            }
        }
    }
}
