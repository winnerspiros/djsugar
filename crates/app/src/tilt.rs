//! Which way the phone is held, for what in the player answers to it. Its accelerometer is read on a thread of
//! its own, and only while that is asked for; anywhere else nothing leans.

/// Which way is down across the screen and along it, a full pull being 1. Asking with `wanted` keeps the reading
/// going; asking without lets it stop.
#[cfg(not(target_os = "android"))]
pub fn lean(_wanted: bool) -> (f32, f32) {
    (0.0, 0.0)
}

#[cfg(target_os = "android")]
pub use phone::lean;

#[cfg(target_os = "android")]
mod phone {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::thread::Thread;
    use std::time::Duration;

    static ACROSS: AtomicU32 = AtomicU32::new(0);
    static ALONG: AtomicU32 = AtomicU32::new(0);
    static WANTED: AtomicBool = AtomicBool::new(false);
    static READER: OnceLock<Option<Thread>> = OnceLock::new();

    /// What one reading weighs against those before it.
    const FRESH: f32 = 0.25;
    /// Thirty readings a second, in microseconds each.
    const EVERY: i32 = 33_000;
    const GRAVITY: f32 = 9.806_65;

    pub fn lean(wanted: bool) -> (f32, f32) {
        if WANTED.swap(wanted, Ordering::Relaxed) != wanted && wanted {
            let reader = READER.get_or_init(|| {
                std::thread::Builder::new().name("tilt".into()).spawn(read).ok().map(|h| h.thread().clone())
            });
            if let Some(t) = reader {
                t.unpark();
            }
        }
        if !wanted {
            return (0.0, 0.0);
        }
        (f32::from_bits(ACROSS.load(Ordering::Relaxed)), f32::from_bits(ALONG.load(Ordering::Relaxed)))
    }

    fn read() {
        let looper = ndk::looper::ThreadLooper::prepare();
        #[allow(unsafe_code, reason = "the sensor manager lives as long as the process; null answers are checked")]
        let (queue, sensor) = unsafe {
            let manager = ndk_sys::ASensorManager_getInstance();
            if manager.is_null() {
                return;
            }
            let sensor = ndk_sys::ASensorManager_getDefaultSensor(manager, ndk_sys::ASENSOR_TYPE_ACCELEROMETER as i32);
            let queue = ndk_sys::ASensorManager_createEventQueue(
                manager,
                looper.as_foreign().ptr().as_ptr(),
                1,
                None,
                std::ptr::null_mut(),
            );
            (queue, sensor)
        };
        if queue.is_null() || sensor.is_null() {
            crate::log::note("no accelerometer to lean by");
            return;
        }
        let mut on = false;
        loop {
            let wanted = WANTED.load(Ordering::Relaxed);
            if wanted != on {
                on = wanted;
                #[allow(unsafe_code, reason = "queue and sensor were checked when made and are never freed")]
                unsafe {
                    if on {
                        ndk_sys::ASensorEventQueue_enableSensor(queue, sensor);
                        ndk_sys::ASensorEventQueue_setEventRate(queue, sensor, EVERY);
                    } else {
                        ndk_sys::ASensorEventQueue_disableSensor(queue, sensor);
                    }
                }
            }
            if !on {
                std::thread::park();
                continue;
            }
            if looper.poll_once_timeout(Duration::from_millis(250)).is_err() {
                return;
            }
            loop {
                #[allow(
                    unsafe_code,
                    reason = "the event is plain numbers, zeroed before the queue fills in one of them"
                )]
                let v = unsafe {
                    let mut event: ndk_sys::ASensorEvent = std::mem::zeroed();
                    if ndk_sys::ASensorEventQueue_getEvents(queue, &raw mut event, 1) < 1 {
                        break;
                    }
                    event.__bindgen_anon_1.__bindgen_anon_1.acceleration.__bindgen_anon_1.v
                };
                // Lying flat it reads nothing across or along; stood up, a full pull along the screen.
                for (kept, now) in [(&ACROSS, -v[0] / GRAVITY), (&ALONG, v[1] / GRAVITY)] {
                    let was = f32::from_bits(kept.load(Ordering::Relaxed));
                    kept.store((was + (now.clamp(-1.5, 1.5) - was) * FRESH).to_bits(), Ordering::Relaxed);
                }
            }
        }
    }
}
