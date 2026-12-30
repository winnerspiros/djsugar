//! Android: the displays besides the phone's own as `Screens.java` finds them, a full-screen presentation on each a
//! screen is sent to, and a thread drawing on its surface through the GPU renderer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use jni::errors::Error;
use jni::objects::{JClass, JClassLoader, JObject, JString, JValue};
use jni::refs::{Global, LoaderContext};
use jni::{Env, jni_sig, jni_str};
use sugar_droid::window::NativeWindow;

use super::display::{self, Found, Presenter};

/// Displays the presentations reach at most, as `Screens.java` holds them.
const MOST: u32 = 8;

#[derive(Debug)]
struct Drawing {
    display: u32,
    made: i32,
    stop: Arc<AtomicBool>,
}

#[derive(Debug, Default)]
struct Watch {
    changes: Option<i32>,
    polled: Option<Instant>,
    asked: Vec<u32>,
    drawing: Vec<Drawing>,
}

static WATCH: Mutex<Watch> = Mutex::new(Watch { changes: None, polled: None, asked: Vec::new(), drawing: Vec::new() });

/// Runs `f` with the thread's JNI environment, `Screens` and the activity; a Java error is caught and returned.
#[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
fn java<R>(f: impl FnOnce(&mut Env<'_>, &JClass<'_>, &JObject<'_>) -> Result<R, Error>) -> Result<R, Error> {
    static CLASS: OnceLock<Global<JClass<'static>>> = OnceLock::new();
    let app = crate::android::app().ok_or(Error::NullPtr("no activity"))?;
    // SAFETY: the activity's VM pointer lives as long as the process.
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| {
        // SAFETY: the activity's object is alive while the activity runs.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let out = (|| {
            if CLASS.get().is_none() {
                let sig = jni_sig!("()Ljava/lang/ClassLoader;");
                let loader = env.call_method(&activity, jni_str!("getClassLoader"), sig, &[])?.l()?;
                let loader = env.cast_local::<JClassLoader>(loader)?;
                let class = LoaderContext::Loader(&loader).load_class(env, jni_str!("app.djsugar.Screens"), true)?;
                let _ = CLASS.set(env.new_global_ref(class)?);
            }
            let class = CLASS.get().ok_or(Error::NullPtr("Screens"))?;
            f(env, class, &activity)
        })();
        if out.is_err() {
            env.exception_clear();
        }
        out
    })
}

/// Parses `Screens.list`: a name, a tab and the size as width x height, a line each.
fn parse(list: &str) -> Vec<Found> {
    let one = |l: &str| {
        let (name, size) = l.rsplit_once('\t')?;
        let (w, h) = size.split_once('x')?;
        Some(Found { name: name.to_owned(), size: (w.parse().ok()?, h.parse().ok()?) })
    };
    list.lines().filter_map(one).collect()
}

pub fn step() {
    let mut w = WATCH.lock().unwrap_or_else(|e| e.into_inner());
    if w.polled.is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
        return;
    }
    w.polled = Some(Instant::now());
    let wanted = display::wanted();
    let w = &mut *w;
    let done = java(|env, class, activity| {
        if w.changes.is_none() {
            let sig = jni_sig!("(Landroid/app/Activity;)V");
            env.call_static_method(class, jni_str!("watch"), sig, &[JValue::Object(activity)])?;
        }
        let changes = env.call_static_method(class, jni_str!("changes"), jni_sig!("()I"), &[])?.i()?;
        if w.changes != Some(changes) {
            w.changes = Some(changes);
            let list = env.call_static_method(class, jni_str!("list"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
            let list = env.cast_local::<JString>(list)?.try_to_string(env)?;
            display::set_found(parse(&list));
        }
        for n in 0..MOST {
            let want = wanted.iter().any(|x| x.0 == n);
            if want != w.asked.contains(&n) {
                let args = [JValue::Int(n as i32), JValue::Int(i32::from(want))];
                env.call_static_method(class, jni_str!("show"), jni_sig!("(II)V"), &args)?;
                if want { w.asked.push(n) } else { w.asked.retain(|&a| a != n) }
            }
        }
        w.drawing.retain(|d| {
            let made =
                env.call_static_method(class, jni_str!("made"), jni_sig!("(I)I"), &[JValue::Int(d.display as i32)]);
            let keep = made.and_then(|m| m.i()).is_ok_and(|m| m == d.made) && w.asked.contains(&d.display);
            d.stop.store(!keep, Ordering::Relaxed);
            keep
        });
        for &n in &w.asked {
            if w.drawing.iter().any(|d| d.display == n) {
                continue;
            }
            let made =
                env.call_static_method(class, jni_str!("made"), jni_sig!("(I)I"), &[JValue::Int(n as i32)])?.i()?;
            let sig = jni_sig!("(I)Landroid/view/Surface;");
            let surface = env.call_static_method(class, jni_str!("surface"), sig, &[JValue::Int(n as i32)])?.l()?;
            if let Some(native) = window(env, &surface) {
                let stop = Arc::new(AtomicBool::new(false));
                let held = stop.clone();
                let spawned =
                    std::thread::Builder::new().name(format!("display {n}")).spawn(move || draw(native, n, &held));
                if spawned.is_ok() {
                    w.drawing.push(Drawing { display: n, made, stop });
                }
            }
        }
        Ok(())
    });
    if let Err(e) = done {
        crate::log::note(&format!("second displays could not be reached: {e}"));
        w.changes = Some(-1);
    }
}

/// The native window behind a Java `Surface`, while there is one.
#[allow(unsafe_code, reason = "the NDK turns a Surface into its window through a C call")]
fn window(env: &Env<'_>, surface: &JObject<'_>) -> Option<NativeWindow> {
    #[link(name = "android")]
    unsafe extern "C" {
        fn ANativeWindow_fromSurface(
            env: *mut jni::sys::JNIEnv,
            surface: jni::sys::jobject,
        ) -> *mut sugar_droid::sys::ANativeWindow;
    }
    if surface.is_null() {
        return None;
    }
    // SAFETY: a live env and Surface; the window comes with a reference of its own.
    let raw = std::ptr::NonNull::new(unsafe { ANativeWindow_fromSurface(env.get_raw(), surface.as_raw()) })?;
    // SAFETY: the window is live; the value takes a reference and the one the call gave is let go.
    let held = unsafe { NativeWindow::clone_from_ptr(raw) };
    // SAFETY: as above, the call's own reference.
    unsafe { sugar_droid::sys::ANativeWindow_release(raw.as_ptr()) };
    Some(held)
}

fn draw(native: NativeWindow, n: u32, stop: &AtomicBool) {
    let size = |w: &NativeWindow| (w.width().max(1) as u32, w.height().max(1) as u32);
    let (w, h) = size(&native);
    let window = crate::droid::Window(native.clone());
    let made = sugar_ui::Renderer::new(window, w, h, None, None, crate::settings::renderer(), sugar_ui::Vsync::Auto);
    let mut show = match made {
        Ok(r) => Presenter::new(r),
        Err(e) => {
            crate::log::note(&format!("display {} could not be drawn on: {e}", n + 1));
            return;
        }
    };
    crate::log::note(&format!("display {} shown at {w}x{h}", n + 1));
    while !stop.load(Ordering::Relaxed) {
        show.resize(size(&native).0, size(&native).1);
        let rate = display::wanted().iter().find(|x| x.0 == n).map_or(30, |x| x.1);
        show.draw(n);
        std::thread::sleep(Duration::from_secs_f32(1.0 / rate.clamp(1, 120) as f32));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_displays_listed_are_read_with_their_sizes() {
        let got = parse("HDMI Screen\t1920x1080\nbroken\n");
        assert_eq!(got, vec![Found { name: "HDMI Screen".into(), size: (1920, 1080) }]);
    }
}
