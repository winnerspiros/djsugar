//! The song playing on an Android phone's notification shade and lock screen: the app's `Playing` service shows
//! it, and says what is pressed down a socket heard here, or failing that writes it to a file read back here.

use std::path::PathBuf;
use std::sync::mpsc::Sender;

use super::{Now, Press};

pub struct Sys {
    /// Where the service writes the presses.
    said: PathBuf,
    asked: bool,
}

/// How long a press's words may take down the socket.
const EVERY: std::time::Duration = std::time::Duration::from_millis(150);

/// How often the file of presses is looked for: often only when the socket could not be opened, since the
/// service writes the file only when the socket fails it.
fn looks(heard: bool) -> std::time::Duration {
    if heard { std::time::Duration::from_secs(5) } else { EVERY }
}

/// A press as the service words it.
fn press(word: &str) -> Option<Press> {
    match word.trim().split_once(' ') {
        Some(("seek", ms)) => ms.parse::<f64>().ok().map(|ms| Press::Seek(ms / 1e3)),
        _ => match word.trim() {
            "play" => Some(Press::Play),
            "pause" => Some(Press::Pause),
            "next" => Some(Press::Next),
            "prev" => Some(Press::Prev),
            "yield" => Some(Press::Yield),
            "back" => Some(Press::Back),
            _ => None,
        },
    }
}

/// Hands on the presses in `words` and wakes the app to them, hidden or still as it may be; false once the
/// player is gone.
fn pass(words: &str, presses: &Sender<Press>) -> bool {
    let mut any = false;
    for p in words.lines().filter_map(press) {
        if presses.send(p).is_err() {
            return false;
        }
        any = true;
    }
    if any && let Some(app) = crate::android::app() {
        app.create_waker().wake();
    }
    true
}

/// Hears the presses the service says down the socket at `at`, each as it is made.
/// False when the socket could not be opened.
fn hear(at: &std::path::Path, presses: Sender<Press>) -> bool {
    use std::io::Read;
    let _ = std::fs::remove_file(at);
    let door = match std::os::unix::net::UnixListener::bind(at) {
        Ok(door) => door,
        Err(e) => {
            crate::log::note(&format!("presses: the socket could not be opened ({e}), so the file is read often"));
            return false;
        }
    };
    let heard = move || {
        for mut one in door.incoming().flatten() {
            let mut words = String::new();
            let _ = one.set_read_timeout(Some(EVERY));
            let _ = one.read_to_string(&mut words);
            if !pass(&words, &presses) {
                return;
            }
        }
    };
    std::thread::Builder::new().name("pressed-heard".into()).spawn(heard).is_ok()
}

impl Sys {
    pub fn new(presses: Sender<Press>) -> Option<Self> {
        let said = crate::store::dir()?.join("playing.pressed");
        let _ = std::fs::remove_file(&said);
        let every = looks(hear(&said.with_extension("heard"), presses.clone()));
        crate::log::note(&format!("presses: the file of presses is looked at every {} ms", every.as_millis()));
        let path = said.clone();
        let look = move || {
            loop {
                std::thread::sleep(every);
                if !read(&path, &presses) {
                    return;
                }
            }
        };
        std::thread::Builder::new().name("pressed".into()).spawn(look).ok()?;
        Some(Self { said, asked: false })
    }

    pub fn show(&mut self, now: Option<&Now>, _jumped: bool) {
        if !self.asked {
            self.asked = true;
            crate::android::notices();
        }
        let said = self.said.to_string_lossy().into_owned();
        let texts = match now {
            Some(n) => vec![
                ("out", said),
                ("title", n.title.clone()),
                ("artist", n.artist.clone()),
                ("art", n.art.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()),
            ],
            None => Vec::new(),
        };
        let numbers =
            now.map_or(Vec::new(), |n| vec![("length", (n.length * 1e3) as i64), ("at", (n.at * 1e3) as i64)]);
        let playing = now.is_some_and(|n| n.playing);
        if let Err(e) = start(&texts, &numbers, playing, now.is_none()) {
            crate::diag(&format!("the notification could not be shown: {e}"));
        }
    }
}

/// Hands on what the service wrote since last time; false once the player is gone.
fn read(said: &std::path::Path, presses: &Sender<Press>) -> bool {
    let taking = said.with_extension("taking");
    if std::fs::rename(said, &taking).is_err() {
        return true;
    }
    let words = std::fs::read_to_string(&taking).unwrap_or_default();
    let _ = std::fs::remove_file(&taking);
    pass(&words, presses)
}

/// Starts the service with what plays, or tells it to go when `gone`.
#[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
fn start(texts: &[(&str, String)], numbers: &[(&str, i64)], playing: bool, gone: bool) -> Result<(), String> {
    use jni::objects::{JObject, JValue};
    use jni::{jni_sig, jni_str};
    let app = crate::android::app().ok_or("no app")?;
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let intent = env.new_object(jni_str!("android/content/Intent"), jni_sig!("()V"), &[])?;
        let class = env.new_string("app.djsugar.Playing")?;
        env.call_method(
            &intent,
            jni_str!("setClassName"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;"),
            &[JValue::Object(&activity), JValue::Object(&class)],
        )?;
        if gone {
            let word = env.new_string("gone")?;
            env.call_method(
                &intent,
                jni_str!("setAction"),
                jni_sig!("(Ljava/lang/String;)Landroid/content/Intent;"),
                &[JValue::Object(&word)],
            )?;
        }
        for (key, value) in texts {
            let (key, value) = (env.new_string(*key)?, env.new_string(value)?);
            env.call_method(
                &intent,
                jni_str!("putExtra"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;"),
                &[JValue::Object(&key), JValue::Object(&value)],
            )?;
        }
        for (key, value) in numbers {
            let key = env.new_string(*key)?;
            env.call_method(
                &intent,
                jni_str!("putExtra"),
                jni_sig!("(Ljava/lang/String;J)Landroid/content/Intent;"),
                &[JValue::Object(&key), JValue::Long(*value)],
            )?;
        }
        let key = env.new_string("playing")?;
        env.call_method(
            &intent,
            jni_str!("putExtra"),
            jni_sig!("(Ljava/lang/String;Z)Landroid/content/Intent;"),
            &[JValue::Object(&key), JValue::Bool(playing)],
        )?;
        // Going is said to a service already started; showing has it show in front, as playing must.
        let (how, sig) = if gone {
            (jni_str!("startService"), jni_sig!("(Landroid/content/Intent;)Landroid/content/ComponentName;"))
        } else {
            (jni_str!("startForegroundService"), jni_sig!("(Landroid/content/Intent;)Landroid/content/ComponentName;"))
        };
        let r = env.call_method(&activity, how, sig, &[JValue::Object(&intent)]);
        if r.is_err() {
            env.exception_clear();
        }
        r.map(|_| ())
    })
    .map_err(|e| e.to_string())
}
