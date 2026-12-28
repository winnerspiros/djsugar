//! A thread's event loop (`ALooper`), for threads that wait on sensors.

use std::ptr::NonNull;
use std::time::Duration;

use crate::sys;

/// The calling thread's looper, made for it if it had none. Not `Send`: a looper serves its own thread.
#[derive(Debug)]
pub struct ThreadLooper(NonNull<sys::ALooper>);

/// What a wait on the looper came back with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Poll {
    /// Woken by a call to wake.
    Wake,
    /// A callback ran.
    Callback,
    Timeout,
    /// An event for the source registered with this ident.
    Event(i32),
}

/// The wait failed (`ALOOPER_POLL_ERROR`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PollError;

impl std::fmt::Display for PollError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the looper failed")
    }
}

/// Waits on the calling thread's looper for at most `wait` (forever for None).
pub(crate) fn poll_once(wait: Option<Duration>) -> Result<Poll, PollError> {
    let ms = wait.map_or(-1, |w| i32::try_from(w.as_millis()).unwrap_or(i32::MAX));
    let (mut fd, mut events, mut data) = (0, 0, std::ptr::null_mut());
    // SAFETY: called on a thread with a looper, writing to locals.
    match unsafe { sys::ALooper_pollOnce(ms, &mut fd, &mut events, &mut data) } {
        sys::ALOOPER_POLL_WAKE => Ok(Poll::Wake),
        sys::ALOOPER_POLL_CALLBACK => Ok(Poll::Callback),
        sys::ALOOPER_POLL_TIMEOUT => Ok(Poll::Timeout),
        sys::ALOOPER_POLL_ERROR => Err(PollError),
        ident => Ok(Poll::Event(ident)),
    }
}

impl ThreadLooper {
    pub fn prepare() -> Self {
        // SAFETY: makes or returns this thread's looper, acquired once more for this value.
        let raw = unsafe { sys::ALooper_prepare(sys::ALOOPER_PREPARE_ALLOW_NON_CALLBACKS) };
        let looper = NonNull::new(raw).unwrap_or_else(|| std::process::abort());
        // SAFETY: a live looper.
        unsafe { sys::ALooper_acquire(looper.as_ptr()) };
        Self(looper)
    }

    pub fn ptr(&self) -> NonNull<sys::ALooper> {
        self.0
    }

    pub fn poll_once_timeout(&self, wait: Duration) -> Result<Poll, PollError> {
        poll_once(Some(wait))
    }
}

impl Drop for ThreadLooper {
    fn drop(&mut self) {
        // SAFETY: the reference taken in `prepare`.
        unsafe { sys::ALooper_release(self.0.as_ptr()) };
    }
}
