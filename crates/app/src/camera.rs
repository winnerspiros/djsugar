//! The phone's camera, running only while a camera feature is open: small grey frames read on the device for
//! the crowd and the room scan, and the picture left in its hardware buffer for the view. Nothing is recorded
//! and no frame leaves the phone.

#[cfg(target_os = "android")]
#[allow(unsafe_code, reason = "the NDK camera is a C API: each object is owned by the session and freed once")]
mod ndk;

use djsugar_light::scan::run::Frame;

/// A camera giving frames: the grey one for reading, and the picture for showing where the phone hands one.
pub trait Source: Send {
    fn next(&mut self) -> Option<(Frame, Option<sugar_ui::HardwareFrame>)>;
}

/// How long after a camera failed to open it is tried again.
const RETRY: std::time::Duration = std::time::Duration::from_secs(3);

/// Whether the camera may be used; with `ask` the user is asked where it is not yet allowed.
type Allowed = fn(ask: bool) -> bool;
type Open = fn() -> Option<Box<dyn Source>>;

/// The camera as the features see it: opened when one wants it and the user allows it, shut once none does.
pub struct Camera {
    live: Option<Box<dyn Source>>,
    /// The camera being opened on its own thread: opening takes a phone 200-500 ms, too long for the screen's.
    opening: Option<std::sync::mpsc::Receiver<Option<Box<dyn Source>>>>,
    /// After an open failed, when to try again (not every frame).
    again: Option<std::time::Instant>,
    asked: bool,
    /// Opened on the caller's thread: for fakes that open at once.
    inline: bool,
    allowed: Allowed,
    open: Open,
    /// The last picture, held until the next so the view always has one; whether it is new since last
    /// shown, and whether the view holds a video layer with it.
    pub picture: Option<sugar_ui::HardwareFrame>,
    pub fresh: bool,
    pub shown: bool,
}

impl Default for Camera {
    fn default() -> Self {
        Self::with(allowed, open)
    }
}

impl Camera {
    fn with(allowed: Allowed, open: Open) -> Self {
        Self {
            live: None,
            opening: None,
            again: None,
            asked: false,
            inline: false,
            allowed,
            open,
            picture: None,
            fresh: false,
            shown: false,
        }
    }

    /// Runs the camera for one frame of the app while `wanted`, else shuts it; the frame read, if any.
    pub fn tick(&mut self, wanted: bool) -> Option<Frame> {
        if !wanted {
            (self.live, self.picture, self.asked) = (None, None, false);
            // A camera still opening is shut by its thread once nobody takes it.
            (self.opening, self.again) = (None, None);
            return None;
        }
        if self.live.is_none() {
            if let Some(rx) = &self.opening {
                match rx.try_recv() {
                    Ok(Some(s)) => (self.live, self.opening) = (Some(s), None),
                    Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                    Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.opening = None;
                        self.again = Some(std::time::Instant::now() + RETRY);
                        return None;
                    }
                }
            } else {
                if self.again.is_some_and(|t| std::time::Instant::now() < t) {
                    return None;
                }
                // Asked once each time a feature opens; after that only looked at, until the user answers.
                let ask = !std::mem::replace(&mut self.asked, true);
                if !(self.allowed)(ask) {
                    return None;
                }
                if self.inline {
                    self.live = (self.open)();
                    return self.live.as_mut()?.next().map(|(f, _)| f);
                }
                let (tx, rx) = std::sync::mpsc::channel();
                let open = self.open;
                let spawned = std::thread::Builder::new().name("camera-open".into()).spawn(move || {
                    let _ = tx.send(open());
                });
                if spawned.is_ok() {
                    self.opening = Some(rx);
                } else {
                    self.again = Some(std::time::Instant::now() + RETRY);
                }
                return None;
            }
        }
        let (frame, picture) = self.live.as_mut()?.next()?;
        if picture.is_some() {
            (self.picture, self.fresh) = (picture, true);
        }
        Some(frame)
    }

    pub fn running(&self) -> bool {
        self.live.is_some()
    }
}

#[cfg(target_os = "android")]
fn allowed(ask: bool) -> bool {
    crate::android::camera(ask)
}

#[cfg(not(target_os = "android"))]
fn allowed(_: bool) -> bool {
    true
}

#[cfg(target_os = "android")]
fn open() -> Option<Box<dyn Source>> {
    match ndk::Session::open() {
        Ok(s) => Some(Box::new(s)),
        Err(e) => {
            crate::diag(&format!("the camera did not open: {e}"));
            None
        }
    }
}

/// Desktops have no camera the app opens.
#[cfg(not(target_os = "android"))]
fn open() -> Option<Box<dyn Source>> {
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    static GRANTED: AtomicBool = AtomicBool::new(false);
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    static OPEN: AtomicUsize = AtomicUsize::new(0);

    /// A camera that sees a room of moving stripes.
    pub(crate) struct Fake(pub u8);

    impl Source for Fake {
        fn next(&mut self) -> Option<(Frame, Option<sugar_ui::HardwareFrame>)> {
            self.0 = self.0.wrapping_add(37);
            let (w, h) = (32, 24);
            let grey = (0..w * h).map(|i| if (i + usize::from(self.0)) % 9 < 4 { 200 } else { 30 }).collect();
            let lens = djsugar_light::scan::run::plain_lens(w, h);
            Some((Frame { w, h, grey, lens, pose: None, depth: None }, None))
        }
    }

    /// The fake, counted while open.
    struct Counted(Fake);

    impl Source for Counted {
        fn next(&mut self) -> Option<(Frame, Option<sugar_ui::HardwareFrame>)> {
            self.0.next()
        }
    }

    impl Drop for Counted {
        fn drop(&mut self) {
            OPEN.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn counted() -> Option<Box<dyn Source>> {
        OPEN.fetch_add(1, Ordering::SeqCst);
        Some(Box::new(Counted(Fake(0))))
    }

    fn gate(ask: bool) -> bool {
        ASKED.fetch_add(usize::from(ask), Ordering::SeqCst);
        GRANTED.load(Ordering::SeqCst)
    }

    pub(crate) fn camera() -> Camera {
        Camera { inline: true, ..Camera::with(|_| true, || Some(Box::new(Fake(0)))) }
    }

    /// Ticks while wanted until the camera, opened on its own thread, gives a frame (at most about a second).
    pub(crate) fn first_frame(c: &mut Camera) -> Option<Frame> {
        (0..200).find_map(|_| {
            let f = c.tick(true);
            if f.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            f
        })
    }

    #[test]
    fn a_camera_that_fails_to_open_is_not_tried_again_every_frame() {
        static TRIED: AtomicUsize = AtomicUsize::new(0);
        let mut c = Camera::with(
            |_| true,
            || {
                TRIED.fetch_add(1, Ordering::SeqCst);
                None
            },
        );
        for _ in 0..50 {
            c.tick(true);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(TRIED.load(Ordering::SeqCst), 1, "one try, then a pause");
        assert!(!c.running());
    }

    #[test]
    fn the_camera_waits_for_the_permission_and_stops_when_the_feature_closes() {
        let mut c = Camera::with(gate, counted);
        assert!(c.tick(true).is_none() && c.tick(true).is_none());
        assert_eq!((ASKED.load(Ordering::SeqCst), OPEN.load(Ordering::SeqCst)), (1, 0), "asked once, not opened");
        GRANTED.store(true, Ordering::SeqCst);
        assert!(first_frame(&mut c).is_some() && c.running(), "opened off the screen's thread, then read");
        assert_eq!(OPEN.load(Ordering::SeqCst), 1);
        assert!(c.tick(false).is_none());
        assert!(!c.running());
        assert_eq!(OPEN.load(Ordering::SeqCst), 0, "closing the feature shut the camera");
        assert!(c.tick(false).is_none());
        assert_eq!(OPEN.load(Ordering::SeqCst), 0, "a closed feature does not open it again");
    }
}
