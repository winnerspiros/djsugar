//! Choosing files of the user's own, to open or to save to: the phone's file chooser, or the desktop's own dialog.

use std::path::{Path, PathBuf};

/// What is being chosen.
#[derive(Clone, Copy)]
pub enum Kind {
    Sound,
    Mapping,
    /// Another DJ app's library or a playlist file.
    Library,
    /// A fixture package for the lights.
    Fixture,
    /// An ILDA laser show.
    Laser,
    /// One of the app's own files: a skin, a pack, a mapping, a ready mix.
    Own,
}

impl Kind {
    #[cfg(not(target_os = "android"))]
    fn title(self) -> &'static str {
        match self {
            Kind::Sound => "Import a sound",
            Kind::Mapping => "Import a mapping",
            Kind::Library => "Import a DJ library or playlist",
            Kind::Fixture => "Import a fixture (GDTF)",
            Kind::Laser => "Open a laser show (ILDA)",
            Kind::Own => "Import a skin, pack or other DJ Sugar file",
        }
    }

    #[cfg(not(target_os = "android"))]
    fn extensions(self) -> &'static [&'static str] {
        match self {
            Kind::Sound => &["mp3", "wav", "flac", "ogg", "opus", "m4a", "aac", "aiff", "webm"],
            Kind::Mapping => &["json", "xml", "djsugar-mapping", "djscon", "zip"],
            Kind::Library => &["xml", "nml", "crate", "db", "sqlite", "pdb", "m3u", "m3u8", "pls"],
            Kind::Fixture => &["gdtf"],
            Kind::Laser => &["ild", "ilda"],
            Kind::Own => &crate::mods::formats::EXTENSIONS,
        }
    }

    #[cfg(target_os = "android")]
    fn mime(self) -> &'static str {
        match self {
            Kind::Sound => "audio/*",
            Kind::Mapping | Kind::Library | Kind::Fixture | Kind::Laser | Kind::Own => "*/*",
        }
    }
}

/// Asks for a sound file and waits for the answer: its path, None when the chooser was closed. On a phone the
/// file is copied into `into` first, as the app cannot read where the chooser found it. Blocks, so runs on a thread.
pub fn sound(into: &Path) -> Result<Option<PathBuf>, String> {
    open(into, Kind::Sound)
}

/// Asks for a file of `kind`, as [`sound`] does.
pub fn open(into: &Path, kind: Kind) -> Result<Option<PathBuf>, String> {
    let _ = std::fs::create_dir_all(into);
    ask(into, kind, None)
}

/// Asks where to save `file` (as `name`) and copies it there; false when the chooser was closed. Blocks.
pub fn save(file: &Path, name: &str) -> Result<bool, String> {
    save_as(file, name, Kind::Mapping)
}

/// Asks where to save `file`, one of `kind`, as [`save`] does.
pub fn save_as(file: &Path, name: &str, kind: Kind) -> Result<bool, String> {
    let into = file.parent().unwrap_or(Path::new("."));
    ask(into, kind, Some((file, name))).map(|p| p.is_some())
}

#[cfg(target_os = "android")]
#[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
fn ask(into: &Path, kind: Kind, save: Option<(&Path, &str)>) -> Result<Option<PathBuf>, String> {
    use jni::objects::{JObject, JValue};
    use jni::{jni_sig, jni_str};
    let out = into.join(".chosen");
    let _ = std::fs::remove_file(&out);
    let app = crate::android::app().ok_or("no app")?;
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let (dir, answer) = (into.to_string_lossy().into_owned(), out.to_string_lossy().into_owned());
    let mime = match (save, kind) {
        (Some(_), Kind::Own) => "application/octet-stream",
        (Some(_), _) => "application/json",
        (None, _) => kind.mime(),
    };
    let mut extras = vec![("dir", dir), ("out", answer), ("type", mime.to_owned())];
    if let Some((file, name)) = save {
        extras.push(("save", file.to_string_lossy().into_owned()));
        extras.push(("name", name.to_owned()));
    }
    vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let intent = env.new_object(jni_str!("android/content/Intent"), jni_sig!("()V"), &[])?;
        let class = env.new_string("app.djsugar.PickFile")?;
        env.call_method(
            &intent,
            jni_str!("setClassName"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;"),
            &[JValue::Object(&activity), JValue::Object(&class)],
        )?;
        for (key, value) in &extras {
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
fn ask(_: &Path, kind: Kind, save: Option<(&Path, &str)>) -> Result<Option<PathBuf>, String> {
    let run = |tool: &str, args: &[String]| std::process::Command::new(tool).args(args).output().ok();
    let kinds = kind.extensions();
    let title = match (save, kind) {
        (Some(_), Kind::Own) => "Export",
        (Some(_), _) => "Export a mapping",
        (None, _) => kind.title(),
    };
    let name = save.map(|(_, n)| n).unwrap_or_default();
    let said = if cfg!(target_os = "macos") {
        let script = if save.is_some() {
            format!("POSIX path of (choose file name with prompt \"{title}\" default name \"{name}\")")
        } else {
            format!("POSIX path of (choose file with prompt \"{title}\")")
        };
        run("osascript", &["-e".into(), script])
    } else if cfg!(target_os = "windows") {
        let filter = kinds.iter().map(|k| format!("*.{k}")).collect::<Vec<_>>().join(";");
        let dialog = if save.is_some() { "SaveFileDialog" } else { "OpenFileDialog" };
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.{dialog}; \
             $d.Title = '{title}'; $d.FileName = '{name}'; $d.Filter = 'Files|{filter}|All files|*.*'; \
             if ($d.ShowDialog() -eq 'OK') {{ $d.FileName }}"
        );
        run("powershell", &["-NoProfile".into(), "-STA".into(), "-Command".into(), script])
    } else {
        let filter = format!("Files | {}", kinds.iter().map(|k| format!("*.{k}")).collect::<Vec<_>>().join(" "));
        let mut args = vec!["--file-selection".into(), format!("--title={title}"), format!("--file-filter={filter}")];
        if save.is_some() {
            args.extend(["--save".into(), "--confirm-overwrite".into(), format!("--filename={name}")]);
        }
        let kde = if save.is_some() { "--getsavefilename" } else { "--getopenfilename" };
        run("zenity", &args).or_else(|| run("kdialog", &[kde.into(), name.into()]))
    };
    let said = said.ok_or("No file chooser here: zenity or kdialog is needed")?;
    let path = String::from_utf8_lossy(&said.stdout).trim().to_string();
    if !said.status.success() || path.is_empty() {
        return Ok(None);
    }
    let path = PathBuf::from(path);
    if let Some((file, _)) = save {
        std::fs::copy(file, &path).map_err(|e| e.to_string())?;
    }
    Ok(Some(path))
}
