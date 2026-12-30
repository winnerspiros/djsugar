//! The short buzz a finger feels when a hold is recognised: the phone's own long-press feedback.

/// One pulse for a recognised hold, handed off so the frame never waits for it; nothing where there is no motor.
pub fn hold() {
    #[cfg(all(target_os = "android", not(test)))]
    droid::pulse();
    #[cfg(all(target_os = "ios", not(test)))]
    ios::pulse();
}

#[cfg(all(target_os = "android", not(test)))]
mod droid {
    use std::sync::OnceLock;
    use std::sync::mpsc::{Sender, channel};

    /// The thread that asks the activity's view for feedback, one pulse per message.
    static PULSES: OnceLock<std::sync::Mutex<Sender<()>>> = OnceLock::new();

    pub fn pulse() {
        let tx = PULSES.get_or_init(|| {
            let (tx, rx) = channel::<()>();
            let spawned = std::thread::Builder::new().name("haptic".into()).spawn(move || {
                while rx.recv().is_ok() {
                    if let Err(e) = press() {
                        crate::log::note(&format!("the long-press buzz was refused: {e}"));
                    }
                }
            });
            if let Err(e) = spawned {
                crate::log::note(&format!("no thread for the long-press buzz: {e}"));
            }
            std::sync::Mutex::new(tx)
        });
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(());
        }
    }

    /// `View.performHapticFeedback(LONG_PRESS)` on the decor view: no permission, and the system's touch
    /// feedback setting is kept.
    #[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
    fn press() -> jni::errors::Result<()> {
        use jni::objects::{JObject, JValue};
        use jni::{jni_sig, jni_str};
        let Some(app) = crate::android::app() else { return Ok(()) };
        // SAFETY: the pointers are the running activity's own, alive while the app is.
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
        vm.attach_current_thread(|env| -> jni::errors::Result<()> {
            // SAFETY: as above; the activity outlives this call.
            let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
            let window = env.call_method(&activity, jni_str!("getWindow"), jni_sig!("()Landroid/view/Window;"), &[])?;
            let window = window.l()?;
            let view = env.call_method(&window, jni_str!("getDecorView"), jni_sig!("()Landroid/view/View;"), &[])?;
            let view = view.l()?;
            // HapticFeedbackConstants.LONG_PRESS is 0.
            env.call_method(&view, jni_str!("performHapticFeedback"), jni_sig!("(I)Z"), &[JValue::Int(0)])?;
            Ok(())
        })
    }
}

#[cfg(all(target_os = "ios", not(test)))]
mod ios {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::{MainThreadMarker, msg_send};

    /// A medium impact from `UIImpactFeedbackGenerator`, on the main thread only, as UIKit asks.
    pub fn pulse() {
        if MainThreadMarker::new().is_none() {
            return;
        }
        let Some(class) = AnyClass::get(c"UIImpactFeedbackGenerator") else { return };
        // SAFETY: `new` and `impactOccurred` are the generator's own, called on the main thread.
        #[allow(unsafe_code, reason = "UIKit is reached through the Objective-C runtime")]
        unsafe {
            let made: Option<Retained<AnyObject>> = msg_send![class, new];
            if let Some(g) = made {
                let _: () = msg_send![&*g, impactOccurred];
            }
        }
    }
}
