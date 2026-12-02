//! Choosing a sound file of the user's own: the phone's file chooser, or the desktop's own dialog.

use std::path::{Path, PathBuf};

/// Asks for a sound file and waits for the answer: its path, None when the chooser was closed. On a phone the
/// file is copied into `into` first, as the app cannot read where the chooser found it. Blocks, so runs on a thread.
pub fn sound(into: &Path) -> Result<Option<PathBuf>, String> {
    let _ = std::fs::create_dir_all(into);
    ask(into)
}

#[cfg(target_os = "android")]
#[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
fn ask(into: &Path) -> Result<Option<PathBuf>, String> {
    use jni::objects::{JObject, JValue};
    use jni::{jni_sig, jni_str};
    let out = into.join(".chosen");
    let _ = std::fs::remove_file(&out);
    let app = crate::android::app().ok_or("no app")?;
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let (dir, answer) = (into.to_string_lossy().into_owned(), out.to_string_lossy().into_owned());
    vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let intent = env.new_object(jni_str!("android/content/Intent"), jni_sig!("()V"), &[])?;
        let class = env.new_string("app.djsugar.PickSound")?;
        env.call_method(
            &intent,
            jni_str!("setClassName"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;"),
            &[JValue::Object(&activity), JValue::Object(&class)],
        )?;
        for (key, value) in [("dir", dir.as_str()), ("out", answer.as_str())] {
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
    .map_err(|e| e.to_string())?;
    let said = crate::signin::wait(&out, &std::sync::atomic::AtomicBool::new(false)).unwrap_or_default();
    Ok((!said.trim().is_empty()).then(|| PathBuf::from(said.trim())))
}

#[cfg(not(target_os = "android"))]
fn ask(_: &Path) -> Result<Option<PathBuf>, String> {
    const KINDS: [&str; 9] = ["mp3", "wav", "flac", "ogg", "opus", "m4a", "aac", "aiff", "webm"];
    let run = |tool: &str, args: &[String]| std::process::Command::new(tool).args(args).output().ok();
    let said = if cfg!(target_os = "macos") {
        run("osascript", &["-e".into(), "POSIX path of (choose file with prompt \"Import a sound\")".into()])
    } else if cfg!(target_os = "windows") {
        let filter = KINDS.map(|k| format!("*.{k}")).join(";");
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.OpenFileDialog; \
             $d.Title = 'Import a sound'; $d.Filter = 'Sounds|{filter}|All files|*.*'; \
             if ($d.ShowDialog() -eq 'OK') {{ $d.FileName }}"
        );
        run("powershell", &["-NoProfile".into(), "-STA".into(), "-Command".into(), script])
    } else {
        let filter = format!("Sounds | {}", KINDS.map(|k| format!("*.{k}")).join(" "));
        run("zenity", &["--file-selection".into(), "--title=Import a sound".into(), format!("--file-filter={filter}")])
            .or_else(|| run("kdialog", &["--getopenfilename".into(), ".".into()]))
    };
    let said = said.ok_or("No file chooser here: zenity or kdialog is needed")?;
    let path = String::from_utf8_lossy(&said.stdout).trim().to_string();
    Ok((said.status.success() && !path.is_empty()).then(|| PathBuf::from(path)))
}
