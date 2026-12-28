//! The surface the app draws on (`ANativeWindow`), counted: each value holds one reference.

use std::ptr::NonNull;

use crate::sys;

#[derive(Debug, PartialEq, Eq)]
pub struct NativeWindow(NonNull<sys::ANativeWindow>);

// SAFETY: a native window is reference counted by the system and may be used from any thread.
unsafe impl Send for NativeWindow {}
// SAFETY: as above.
unsafe impl Sync for NativeWindow {}

impl NativeWindow {
    /// A new reference to a live window.
    /// # Safety
    /// `ptr` is a live window.
    pub unsafe fn clone_from_ptr(ptr: NonNull<sys::ANativeWindow>) -> Self {
        // SAFETY: the caller hands a live window; the reference taken is given back on drop.
        unsafe { sys::ANativeWindow_acquire(ptr.as_ptr()) };
        Self(ptr)
    }

    pub fn ptr(&self) -> NonNull<sys::ANativeWindow> {
        self.0
    }

    pub fn as_ptr(&self) -> *mut sys::ANativeWindow {
        self.0.as_ptr()
    }

    pub fn width(&self) -> i32 {
        // SAFETY: a live window.
        unsafe { sys::ANativeWindow_getWidth(self.as_ptr()) }
    }

    pub fn height(&self) -> i32 {
        // SAFETY: a live window.
        unsafe { sys::ANativeWindow_getHeight(self.as_ptr()) }
    }

    /// Sets the buffers' size and format; 0 for each follows the window.
    pub fn set_buffers_geometry(&self, width: i32, height: i32, format: i32) -> Result<(), i32> {
        // SAFETY: a live window.
        match unsafe { sys::ANativeWindow_setBuffersGeometry(self.as_ptr(), width, height, format) } {
            0 => Ok(()),
            e => Err(e),
        }
    }

    /// Asks for `hz` refreshes a second for this surface, changed only where the switch is seamless (Android 12
    /// on); the error is the negative errno the system gave.
    pub fn set_frame_rate_seamless(&self, hz: f32) -> Result<(), i32> {
        const COMPATIBILITY_DEFAULT: i8 = 0;
        const ONLY_IF_SEAMLESS: i8 = 0;
        // SAFETY: a live window.
        let r = unsafe {
            sys::ANativeWindow_setFrameRateWithChangeStrategy(
                self.as_ptr(),
                hz,
                COMPATIBILITY_DEFAULT,
                ONLY_IF_SEAMLESS,
            )
        };
        if r == 0 { Ok(()) } else { Err(r) }
    }
}

impl Clone for NativeWindow {
    fn clone(&self) -> Self {
        // SAFETY: this value's window is live.
        unsafe { Self::clone_from_ptr(self.0) }
    }
}

impl Drop for NativeWindow {
    fn drop(&mut self) {
        // SAFETY: the reference this value took.
        unsafe { sys::ANativeWindow_release(self.as_ptr()) };
    }
}
