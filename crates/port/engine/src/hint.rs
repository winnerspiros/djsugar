//! Android's performance hints: a thread says how long each piece of its work may take and how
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

    #[link(name = "android")]
    unsafe extern "C" {
        fn APerformanceHint_getManager() -> *mut c_void;
        fn APerformanceHint_createSession(manager: *mut c_void, threads: *const i32, n: usize, ns: i64) -> *mut c_void;
        fn APerformanceHint_updateTargetWorkDuration(session: *mut c_void, ns: i64) -> i32;
        fn APerformanceHint_reportActualWorkDuration(session: *mut c_void, ns: i64) -> i32;
        fn APerformanceHint_closeSession(session: *mut c_void);
    }

    #[derive(Default)]
    pub(super) enum Hint {
        #[default]
        Unasked,
        None,
        Session {
            session: *mut c_void,
            asked: i64,
        },
    }

    // SAFETY: a session is opened by the thread that first reports to it, and only that thread reports to it after.
    unsafe impl Send for Hint {}

    // The system gives an app few sessions: one left open by each output closed (a device switched, the sound
    // woken again) would use them up, and the thread then runs unhinted on a sunk clock.
    impl Drop for Hint {
        fn drop(&mut self) {
            if let Hint::Session { session, .. } = *self {
                // SAFETY: the session is open and nothing reports to it after this.
                unsafe { APerformanceHint_closeSession(session) };
            }
        }
    }

    pub(super) fn told(hint: &mut Hint, target_time: Duration, took: Duration) {
        let wanted = target_time.as_nanos() as i64;
        if let Hint::Unasked = hint {
            *hint = open(wanted);
        }
        if let Hint::Session { session, asked } = hint {
            // SAFETY: the session was made for this thread and is used on it alone.
            unsafe {
                if *asked != wanted {
                    APerformanceHint_updateTargetWorkDuration(*session, wanted);
                    *asked = wanted;
                }
                APerformanceHint_reportActualWorkDuration(*session, took.as_nanos() as i64);
            }
        }
    }

    fn open(target: i64) -> Hint {
        // SAFETY: the manager is the system's own; a null manager or session is checked before use.
        unsafe {
            let manager = APerformanceHint_getManager();
            if manager.is_null() {
                return Hint::None;
            }
            let tid = libc::gettid();
            let session = APerformanceHint_createSession(manager, &tid, 1, target);
            if session.is_null() {
                Hint::None
            } else {
                Hint::Session { session, asked: target }
            }
        }
    }
}
