//! A service's sign-in on its own page, shown over the app; the page's cookies come back in a file.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Whether there is such a page here: on a phone over the app, on a computer in a window of its own.
pub const HERE: bool = true;

/// A sign-in page: where it starts, the host whose cookies are wanted, the cookie that tells it is done, and
/// whether it needs the desktop site.
#[derive(Clone, Copy, Debug)]
pub struct Form {
    pub url: &'static str,
    pub host: &'static str,
    pub cookie: &'static str,
    pub wide: bool,
}

/// Waits for the page's answer in `out`: its cookies, nothing when it was closed, `None` when `stop` is set.
pub fn wait(out: &Path, stop: &AtomicBool) -> Option<String> {
    while !stop.load(Ordering::Acquire) {
        if let Ok(text) = std::fs::read_to_string(out) {
            let _ = std::fs::remove_file(out);
            return Some(text);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    None
}

/// Opens the page in a window of its own, the sign-in program beside the app's; false if it will not start.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn open(form: Form, out: &Path) -> bool {
    let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) else { return false };
    let wide = if form.wide { "1" } else { "0" };
    std::process::Command::new(dir.join(format!("djsugar-signin{}", std::env::consts::EXE_SUFFIX)))
        .args([form.url, form.host, form.cookie, wide])
        .arg(out)
        .spawn()
        .is_ok()
}

#[cfg(target_os = "ios")]
pub use page::{close, open, tick, window};

/// Closes a page still open; only a phone's page is the app's to close.
#[cfg(not(target_os = "ios"))]
pub fn close() {}

/// On an iPhone the page lies over the app below its top bar, so the app's own sign-in button still gives it up.
/// The app looks at its cookies once a second.
#[cfg(target_os = "ios")]
mod page {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use winit::window::Window;
    use wry::dpi::{LogicalPosition, LogicalSize};
    use wry::{Rect, WebView, WebViewBuilder};

    use super::Form;

    /// What the page says it is when the desktop site is wanted.
    const DESK: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";

    /// The room the app's top bar keeps, in points.
    const BAR: f64 = 64.0;

    struct Open {
        view: WebView,
        host: String,
        cookie: &'static str,
        out: PathBuf,
    }

    thread_local! {
        static WINDOW: RefCell<Option<Arc<Window>>> = const { RefCell::new(None) };
        static PAGE: RefCell<Option<Open>> = const { RefCell::new(None) };
    }

    /// The app's window, which the page lies over.
    pub fn window(w: Arc<Window>) {
        WINDOW.with_borrow_mut(|k| *k = Some(w));
    }

    pub fn open(form: Form, out: &Path) -> bool {
        let Some(w) = WINDOW.with_borrow(Clone::clone) else { return false };
        let size = w.inner_size().to_logical::<f64>(w.scale_factor());
        let bounds = Rect {
            position: LogicalPosition::new(0.0, BAR).into(),
            size: LogicalSize::new(size.width, (size.height - BAR).max(1.0)).into(),
        };
        // A fresh session every time: one left from before would sign in at once as the same account.
        let mut page = WebViewBuilder::new().with_url(form.url).with_incognito(true).with_bounds(bounds);
        if form.wide {
            // A phone site that only offers the service's app: the desktop site has the sign-in.
            page = page.with_user_agent(DESK);
        }
        let Ok(view) = page.build_as_child(&*w) else { return false };
        let page = Open { view, host: format!("https://{}", form.host), cookie: form.cookie, out: out.to_path_buf() };
        PAGE.with_borrow_mut(|p| *p = Some(page));
        true
    }

    /// Whether a page is open; once the service's sign-in cookie is set, its cookies are answered and it closes.
    pub fn tick() -> bool {
        PAGE.with_borrow_mut(|slot| {
            let Some(p) = slot.as_ref() else { return false };
            let Ok(all) = p.view.cookies_for_url(&p.host) else { return true };
            if !all.iter().any(|c| c.name() == p.cookie && !c.value().is_empty()) {
                return true;
            }
            let text: Vec<String> = all.iter().map(|c| format!("{}={}", c.name(), c.value())).collect();
            answer(&p.out, &text.join("; "));
            *slot = None;
            false
        })
    }

    /// Closes the page, answering nothing.
    pub fn close() {
        if let Some(p) = PAGE.with_borrow_mut(Option::take) {
            answer(&p.out, "");
        }
    }

    /// Written whole under another name first, so the app never reads half of one.
    fn answer(out: &Path, cookies: &str) {
        let part = out.with_extension("part");
        if std::fs::write(&part, cookies).is_ok() {
            let _ = std::fs::rename(&part, out);
        }
    }
}

/// Opens the page over the app; it writes its answer to `out`.
#[cfg(target_os = "android")]
pub fn open(form: Form, out: &Path) -> bool {
    let wide = if form.wide { "1" } else { "" };
    show(&[("url", form.url), ("host", form.host), ("cookie", form.cookie), ("wide", wide)], out)
}

/// Opens `url` over the app until it sends the browser to an address starting with `until`; that address is
/// the answer in `out`. Nothing has to come back through another app, which the system may close meanwhile.
#[cfg(target_os = "android")]
pub fn follow(url: &str, until: &str, out: &Path) -> bool {
    show(&[("url", url), ("host", ""), ("cookie", ""), ("wide", ""), ("until", until)], out)
}

#[cfg(target_os = "android")]
#[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
fn show(extras: &[(&str, &str)], out: &Path) -> bool {
    use jni::objects::{JObject, JValue};
    use jni::{jni_sig, jni_str};
    let Some(app) = crate::android::app() else { return false };
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let out = out.to_string_lossy().into_owned();
    vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let intent = env.new_object(jni_str!("android/content/Intent"), jni_sig!("()V"), &[])?;
        let class = env.new_string("app.djsugar.SignIn")?;
        env.call_method(
            &intent,
            jni_str!("setClassName"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;"),
            &[JValue::Object(&activity), JValue::Object(&class)],
        )?;
        for &(key, value) in extras.iter().chain([("out", out.as_str())].iter()) {
            let (key, value) = (env.new_string(key)?, env.new_string(value)?);
            env.call_method(
                &intent,
                jni_str!("putExtra"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;"),
                &[JValue::Object(&key), JValue::Object(&value)],
            )?;
        }
        let r = env.call_method(
            &activity,
            jni_str!("startActivity"),
            jni_sig!("(Landroid/content/Intent;)V"),
            &[JValue::Object(&intent)],
        );
        if r.is_err() {
            env.exception_clear();
        }
        r.map(|_| ())
    })
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_is_read_once_and_a_stop_ends_the_wait() {
        let out = std::env::temp_dir().join(format!("djsugar-signin-{}", std::process::id()));
        std::fs::write(&out, "A=1; B=2").unwrap();
        assert_eq!(wait(&out, &AtomicBool::new(false)).as_deref(), Some("A=1; B=2"));
        assert!(!out.exists());
        assert_eq!(wait(&out, &AtomicBool::new(true)), None);
    }
}
