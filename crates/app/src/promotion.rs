//! Frames on Apple screens are drawn at the refreshes a display link gives, at the rate the app's pace asks:
//! ProMotion screens go up to 120 Hz while something moves, slower when little does, and the link stops when idle.

#[cfg(target_vendor = "apple")]
#[allow(unsafe_code, reason = "Core Animation's display link is reached through Objective-C messages")]
mod link {
    use std::cell::RefCell;
    use std::sync::Arc;

    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, NSObject};
    use objc2::{AllocAnyThread, Encode, Encoding, define_class, msg_send, sel};
    use objc2_foundation::{NSRunLoop, NSRunLoopCommonModes};
    use winit::window::Window;

    /// Core Animation's `CAFrameRateRange`.
    #[repr(C)]
    #[derive(Clone, Copy, PartialEq, Debug)]
    struct FrameRateRange {
        minimum: f32,
        maximum: f32,
        preferred: f32,
    }

    // SAFETY: laid out as `CAFrameRateRange`: three floats.
    unsafe impl Encode for FrameRateRange {
        const ENCODING: Encoding = Encoding::Struct("CAFrameRateRange", &[f32::ENCODING, f32::ENCODING, f32::ENCODING]);
    }

    define_class!(
        // SAFETY: NSObject may be subclassed; the class adds no state and no `Drop`.
        #[unsafe(super(NSObject))]
        #[name = "DJSugarFrameTicker"]
        struct Ticker;

        impl Ticker {
            #[unsafe(method(tick:))]
            fn tick(&self, _link: &AnyObject) {
                tick();
            }
        }
    );

    struct Link {
        link: Retained<AnyObject>,
        _ticker: Retained<Ticker>,
        window: Arc<Window>,
        range: Option<FrameRateRange>,
        wanted: bool,
        paused: bool,
        told: u32,
    }

    thread_local!(static LINK: RefCell<Option<Link>> = const { RefCell::new(None) });

    /// A frame is asked of the window if one was wanted since the last refresh; else the link rests.
    fn tick() {
        let window = LINK.with_borrow_mut(|l| {
            let l = l.as_mut()?;
            if std::mem::take(&mut l.wanted) {
                return Some(l.window.clone());
            }
            l.paused = true;
            // SAFETY: `setPaused:` takes a BOOL.
            let () = unsafe { msg_send![&*l.link, setPaused: true] };
            None
        });
        if let Some(w) = window {
            w.request_redraw();
        }
    }

    /// The display link of `window`'s screen: its view's on macOS 14 and up, the app's on iOS.
    fn make(window: &Window, ticker: &Ticker) -> Option<Retained<AnyObject>> {
        if cfg!(target_os = "macos") {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let RawWindowHandle::AppKit(h) = window.window_handle().ok()?.as_raw() else { return None };
            // SAFETY: winit's handle points at the window's live NSView.
            let view: &AnyObject = unsafe { h.ns_view.cast().as_ref() };
            // SAFETY: `respondsToSelector:` takes a selector and gives a BOOL.
            let has: bool = unsafe { msg_send![view, respondsToSelector: sel!(displayLinkWithTarget:selector:)] };
            if !has {
                return None;
            }
            // SAFETY: NSView's `displayLinkWithTarget:selector:` (macOS 14) gives an autoreleased CADisplayLink.
            unsafe { msg_send![view, displayLinkWithTarget: ticker, selector: sel!(tick:)] }
        } else {
            let class = AnyClass::get(c"CADisplayLink")?;
            // SAFETY: CADisplayLink's `displayLinkWithTarget:selector:` gives an autoreleased link.
            unsafe { msg_send![class, displayLinkWithTarget: ticker, selector: sel!(tick:)] }
        }
    }

    /// Lets the display link of `window`'s screen space its frames; false where there is none.
    pub fn start(window: Arc<Window>) -> bool {
        if LINK.with_borrow(Option::is_some) {
            LINK.with_borrow_mut(|l| l.iter_mut().for_each(|l| l.window = window.clone()));
            return true;
        }
        // SAFETY: NSObject's `init` on a freshly allocated Ticker.
        let ticker: Retained<Ticker> = unsafe { msg_send![super(Ticker::alloc().set_ivars(())), init] };
        let Some(link) = make(&window, &ticker) else {
            crate::log::note("frames paced by the app: no display link here (before macOS 14)");
            return false;
        };
        // SAFETY: the main run loop and its common modes, so that the link ticks while a menu or drag holds it.
        unsafe {
            let () = msg_send![&*link, addToRunLoop: &*NSRunLoop::mainRunLoop(), forMode: NSRunLoopCommonModes];
            let () = msg_send![&*link, setPaused: true];
        }
        crate::log::note("frames paced by the display link, at the rate the app's pace asks");
        LINK.with_borrow_mut(|l| {
            *l = Some(Link { link, _ticker: ticker, window, range: None, wanted: false, paused: true, told: 0 })
        });
        true
    }

    /// The rates to ask for frames `gap` apart on a screen of `hz` at most: the top rate held while things move,
    /// else never slower than half of the rate asked.
    fn range(gap: std::time::Duration, hz: f32) -> FrameRateRange {
        let preferred = (1.0 / gap.as_secs_f32().max(1e-3)).clamp(1.0, hz).round();
        let minimum = if preferred >= hz { hz } else { (preferred / 2.0).max(1.0).round() };
        FrameRateRange { minimum, maximum: hz, preferred }
    }

    /// Asks the link for the next frame, `gap` after the last at the least, on a screen of `mhz` millihertz; false
    /// where there is no link, for the app to space frames itself.
    pub fn want(gap: std::time::Duration, mhz: Option<u32>) -> bool {
        LINK.with_borrow_mut(|l| {
            let Some(l) = l.as_mut() else { return false };
            let r = range(gap, mhz.map_or(120.0, |m| (m as f32 / 1000.0).round()).max(1.0));
            if l.range != Some(r) {
                l.range = Some(r);
                if l.told < 40 {
                    l.told += 1;
                    crate::log::note(&format!(
                        "display link asks {:.0} Hz ({:.0} to {:.0})",
                        r.preferred, r.minimum, r.maximum
                    ));
                }
                // SAFETY: `setPreferredFrameRateRange:` takes a CAFrameRateRange (iOS 15, macOS 14).
                let () = unsafe { msg_send![&*l.link, setPreferredFrameRateRange: r] };
            }
            l.wanted = true;
            if std::mem::take(&mut l.paused) {
                // SAFETY: `setPaused:` takes a BOOL.
                let () = unsafe { msg_send![&*l.link, setPaused: false] };
            }
            true
        })
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn rates_follow_the_pace() {
            let r = super::range(std::time::Duration::from_micros(8_333), 120.0);
            assert_eq!((r.minimum, r.preferred, r.maximum), (120.0, 120.0, 120.0));
            let r = super::range(std::time::Duration::ZERO, 120.0);
            assert_eq!((r.minimum, r.preferred), (120.0, 120.0));
            let r = super::range(std::time::Duration::from_micros(16_667), 120.0);
            assert_eq!((r.minimum, r.preferred), (30.0, 60.0));
            let r = super::range(std::time::Duration::from_secs(2), 60.0);
            assert_eq!((r.minimum, r.preferred), (1.0, 1.0));
        }
    }
}

#[cfg(target_vendor = "apple")]
pub use link::{start, want};

#[cfg(not(target_vendor = "apple"))]
pub fn start(_: std::sync::Arc<winit::window::Window>) -> bool {
    false
}

#[cfg(not(target_vendor = "apple"))]
pub fn want(_: std::time::Duration, _: Option<u32>) -> bool {
    false
}
