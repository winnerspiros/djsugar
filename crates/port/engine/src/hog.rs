//! Core Audio hog mode: the output device taken for this app alone, so no other app's sound is mixed in and the
//! HAL skips its mixer. Given back when the stream closes (and by macOS when the app ends).

use std::ffi::c_void;

use cpal::traits::HostTrait;

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
    fn AudioObjectSetPropertyData(
        object: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: u32,
        data: *const c_void,
    ) -> i32;
}

const fn code(c: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*c)
}

const HOG: Address = Address { selector: code(b"oink"), scope: code(b"glob"), element: 0 };

/// The system's default output device, 0 when there is none.
pub(crate) fn default_output() -> u32 {
    let address = Address { selector: code(b"dOut"), scope: code(b"glob"), element: 0 };
    let (mut device, mut size) = (0u32, 4u32);
    // SAFETY: the system object (1) asked for a u32 into a u32.
    let r =
        unsafe { AudioObjectGetPropertyData(1, &address, 0, std::ptr::null(), &mut size, (&raw mut device).cast()) };
    if r == 0 {
        device
    } else {
        0
    }
}

fn set_owner(device: u32, pid: i32) -> bool {
    // SAFETY: the hog mode property is a pid_t, written from one.
    unsafe { AudioObjectSetPropertyData(device, &HOG, 0, std::ptr::null(), 4, (&raw const pid).cast()) == 0 }
}

/// The device held in hog mode while this lives.
pub(crate) struct Hog(u32);

impl Hog {
    /// Takes `device` in hog mode when it is the default output (the device Core Audio names to us by id);
    /// None, playing shared as before, when it is another or another app holds it.
    pub(crate) fn take(device: &cpal::Device) -> Option<Hog> {
        let default = cpal::default_host().default_output_device()?;
        if crate::output::device_name(&default) != crate::output::device_name(device) {
            return None;
        }
        let id = default_output();
        // SAFETY: getpid has no preconditions.
        let me = unsafe { libc::getpid() };
        if id == 0 || !set_owner(id, me) {
            crate::note("audio output: hog mode refused; playing shared");
            return None;
        }
        crate::note("audio output: Core Audio hog mode, the device is this app's alone");
        Some(Hog(id))
    }
}

impl Drop for Hog {
    fn drop(&mut self) {
        set_owner(self.0, -1);
    }
}
