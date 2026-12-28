//! Which way the phone is held, for what in the player answers to it. Its accelerometer is read on a thread of
//! its own, and only while that is asked for; anywhere else nothing leans.

/// Which way is down across the screen and along it, a full pull being 1. Asking with `wanted` keeps the reading
/// going; asking without lets it stop.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn lean(_wanted: bool) -> (f32, f32) {
    (0.0, 0.0)
}

/// How hard the phone has been jerked since last asked, across and along the screen, in pulls of gravity: what
/// leaning alone does not explain. Nothing anywhere but on a phone.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn jolt() -> (f32, f32) {
    (0.0, 0.0)
}

#[cfg(target_os = "android")]
pub use phone::stirred;
#[cfg(any(target_os = "android", target_os = "ios"))]
pub use phone::{jolt, lean};

#[cfg(any(target_os = "android", target_os = "ios"))]
mod phone {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::thread::Thread;
    use std::time::Duration;

    static ACROSS: AtomicU32 = AtomicU32::new(0);
    static ALONG: AtomicU32 = AtomicU32::new(0);
    static JOLT: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
    static WANTED: AtomicBool = AtomicBool::new(false);
    static READER: OnceLock<Option<Thread>> = OnceLock::new();

    /// What one reading weighs against those before it.
    const FRESH: f32 = 0.25;
    /// Sixty readings a second, in microseconds each: a shake is over in a few.
    const EVERY: i32 = 16_000;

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

    /// Whether a jolt hard enough to stir the bubbles waits, for a still screen to wake to.
    #[cfg(target_os = "android")]
    pub fn stirred() -> bool {
        JOLT.iter().any(|j| f32::from_bits(j.load(Ordering::Relaxed)).abs() > 0.12)
    }

    pub fn jolt() -> (f32, f32) {
        let take = |j: &AtomicU32| f32::from_bits(j.swap(0, Ordering::Relaxed));
        (take(&JOLT[0]), take(&JOLT[1]))
    }

    /// Takes one reading, across and along the screen in pulls of gravity: lying flat it reads nothing across or
    /// along; stood up, a full pull along the screen. What the slow lean does not hold is the hand moving it: kept
    /// as a jolt, the strongest way it went.
    fn take(across: f32, along: f32) {
        for ((kept, jolt), now) in [&ACROSS, &ALONG].into_iter().zip(&JOLT).zip([across, along]) {
            let was = f32::from_bits(kept.load(Ordering::Relaxed));
            let quick = now.clamp(-4.0, 4.0) - was;
            if quick.abs() > f32::from_bits(jolt.load(Ordering::Relaxed)).abs() {
                jolt.store(quick.to_bits(), Ordering::Relaxed);
            }
            kept.store((was + (now.clamp(-1.5, 1.5) - was) * FRESH).to_bits(), Ordering::Relaxed);
        }
    }

    #[cfg(target_os = "android")]
    fn read() {
        const GRAVITY: f32 = 9.806_65;
        let looper = sugar_droid::looper::ThreadLooper::prepare();
        #[allow(unsafe_code, reason = "the sensor manager lives as long as the process; null answers are checked")]
        let (queue, sensor) = unsafe {
            let manager = sugar_droid::sys::ASensorManager_getInstance();
            if manager.is_null() {
                return;
            }
            let sensor = sugar_droid::sys::ASensorManager_getDefaultSensor(
                manager,
                sugar_droid::sys::ASENSOR_TYPE_ACCELEROMETER,
            );
            let queue = sugar_droid::sys::ASensorManager_createEventQueue(
                manager,
                looper.ptr().as_ptr(),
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
                        sugar_droid::sys::ASensorEventQueue_enableSensor(queue, sensor);
                        sugar_droid::sys::ASensorEventQueue_setEventRate(queue, sensor, EVERY);
                    } else {
                        sugar_droid::sys::ASensorEventQueue_disableSensor(queue, sensor);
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
                    let mut event: sugar_droid::sys::ASensorEvent = std::mem::zeroed();
                    if sugar_droid::sys::ASensorEventQueue_getEvents(queue, &raw mut event, 1) < 1 {
                        break;
                    }
                    [event.data[0], event.data[1], event.data[2]]
                };
                take(-v[0] / GRAVITY, v[1] / GRAVITY);
            }
        }
    }

    /// The motion sensor read sixty times a second while wanted. It reads in pulls of gravity already, the other
    /// way up from the phone's sensor above.
    #[cfg(target_os = "ios")]
    fn read() {
        use objc2_core_motion::CMMotionManager;
        #[allow(unsafe_code, reason = "a motion manager made and used on this thread only")]
        let manager = unsafe { CMMotionManager::new() };
        #[allow(unsafe_code, reason = "setting the rate and starting and stopping take plain values")]
        unsafe {
            manager.setAccelerometerUpdateInterval(f64::from(EVERY) / 1e6);
        }
        let mut on = false;
        loop {
            let wanted = WANTED.load(Ordering::Relaxed);
            if wanted != on {
                on = wanted;
                #[allow(unsafe_code, reason = "starting and stopping take nothing")]
                unsafe {
                    if on { manager.startAccelerometerUpdates() } else { manager.stopAccelerometerUpdates() }
                }
            }
            if !on {
                std::thread::park();
                continue;
            }
            #[allow(unsafe_code, reason = "the latest reading, nothing when none came yet")]
            if let Some(data) = unsafe { manager.accelerometerData() } {
                let a = unsafe { data.acceleration() };
                take(a.x as f32, -a.y as f32);
            }
            std::thread::sleep(Duration::from_micros(EVERY as u64));
        }
    }
}
