//! Hands a web page or a folder to whatever the system opens it with.

/// The project's page, its guide and where problems are reported.
pub const HOME: &str = "https://github.com/winnerspiros/djsugar/tree/rust";
pub const ISSUES: &str = "https://github.com/winnerspiros/djsugar/issues/new";
pub const SITE: &str = "https://winnerspiros.github.io/djsugar/";

/// The [`crate::state::Target::Open`] number of the website.
pub const WEBSITE: u8 = 5;

/// The web page an `Open` number stands for: the guide, the problem form or the website.
pub fn link(n: u8) -> Option<&'static str> {
    match n {
        0 => Some(HOME),
        1 => Some(ISSUES),
        WEBSITE => Some(SITE),
        _ => None,
    }
}

/// Opens the link `what` in the phone's browser; only from the main thread, where the screen's events come.
#[cfg(target_os = "ios")]
#[allow(unsafe_code, reason = "UIKit's calls are made on the main thread, checked first")]
pub fn open(what: &str) -> bool {
    use objc2::MainThreadMarker;
    use objc2_foundation::{NSDictionary, NSString, NSURL};
    use objc2_ui_kit::UIApplication;
    let Some(mtm) = MainThreadMarker::new() else { return false };
    let Some(url) = NSURL::URLWithString(&NSString::from_str(what)) else { return false };
    let app = UIApplication::sharedApplication(mtm);
    unsafe { app.openURL_options_completionHandler(&url, &NSDictionary::new(), None) };
    true
}

/// Opens `what`, a link or a path; false when the system has nothing to open it with.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn open(what: &str) -> bool {
    let tool = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(tool).arg(what).spawn().is_ok()
}

/// Opens the link `what` in the phone's browser.
#[cfg(target_os = "android")]
#[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
pub fn open(what: &str) -> bool {
    use jni::objects::{JObject, JValue};
    use jni::{jni_sig, jni_str};
    let Some(app) = crate::android::app() else { return false };
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let link = env.new_string(what)?;
        let uri = env
            .call_static_method(
                jni_str!("android/net/Uri"),
                jni_str!("parse"),
                jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                &[JValue::Object(&link)],
            )?
            .l()?;
        let action = env.new_string("android.intent.action.VIEW")?;
        let intent = env.new_object(
            jni_str!("android/content/Intent"),
            jni_sig!("(Ljava/lang/String;Landroid/net/Uri;)V"),
            &[JValue::Object(&action), JValue::Object(&uri)],
        )?;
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

/// Hands the log to whatever shows it: the file itself on a desk.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn send(text: &str) -> bool {
    // A computer has no share sheet: the log goes on the clipboard and a new problem report opens to paste it in;
    // with no clipboard tool, the log file itself opens.
    if copy(text) {
        return open(ISSUES);
    }
    crate::log::path().is_some_and(|p| open(&p.to_string_lossy()))
}

/// The log goes on the clipboard and a new problem report opens to paste it in.
#[cfg(target_os = "ios")]
#[allow(unsafe_code, reason = "UIKit's calls are made on the main thread, checked first")]
pub fn send(text: &str) -> bool {
    use objc2::MainThreadMarker;
    use objc2_foundation::NSString;
    use objc2_ui_kit::UIPasteboard;
    if MainThreadMarker::new().is_none() {
        return false;
    }
    unsafe { UIPasteboard::generalPasteboard().setString(Some(&NSString::from_str(text))) };
    open(ISSUES)
}

/// Puts `text` on the clipboard with the system's own tool; false if there is none.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn copy(text: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let tools: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[("pbcopy", &[])]
    } else if cfg!(windows) {
        &[("clip", &[])]
    } else {
        &[("wl-copy", &[]), ("xclip", &["-selection", "clipboard"]), ("xsel", &["--clipboard", "--input"])]
    };
    tools.iter().any(|(tool, args)| {
        let Ok(mut child) = Command::new(tool).args(*args).stdin(Stdio::piped()).spawn() else { return false };
        let wrote = child.stdin.take().is_some_and(|mut i| i.write_all(text.as_bytes()).is_ok());
        wrote && child.wait().is_ok_and(|s| s.success())
    })
}

/// The text on the clipboard, read with the system's own tool; none where there is no tool or no text.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn pasted() -> Option<String> {
    use std::process::Command;
    let tools: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[("pbpaste", &[])]
    } else if cfg!(windows) {
        &[("powershell", &["-NoProfile", "-Command", "Get-Clipboard"])]
    } else {
        &[("wl-paste", &["-n"]), ("xclip", &["-selection", "clipboard", "-o"]), ("xsel", &["--clipboard", "--output"])]
    };
    tools.iter().find_map(|(tool, args)| {
        let out = Command::new(tool).args(*args).output().ok().filter(|o| o.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_owned()).filter(|t| !t.is_empty())
    })
}

/// A phone's clipboard is not read in this build: its keyboard pastes into the field instead.
#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn pasted() -> Option<String> {
    None
}

/// Hands `text` to the app the DJ picks from the phone's share sheet.
#[cfg(target_os = "android")]
pub fn send(text: &str) -> bool {
    share_sheet("text/plain", &[text], false, "DJ Sugar log")
}

/// Hands sound files to the app the DJ picks from the phone's share sheet. Another app reads them by a link of our
/// own folders, so one that lies elsewhere is copied into the exports first.
#[cfg(target_os = "android")]
pub fn send_sounds(files: &[std::path::PathBuf]) -> bool {
    use crate::mods::folders::Folder;
    let Some(exports) = Folder::Exports.path() else { return false };
    let link = |f: &std::path::PathBuf| {
        let name = f.file_name()?;
        let own = exports.join(name);
        if own != *f {
            std::fs::copy(f, &own).ok()?;
        }
        let id = format!("{}/{}", Folder::Exports.name(), name.to_string_lossy());
        Some(format!("content://app.djsugar.folders/document/{}", escaped(&id)))
    };
    let Some(links) = files.iter().map(link).collect::<Option<Vec<_>>>() else { return false };
    let links: Vec<&str> = links.iter().map(String::as_str).collect();
    !links.is_empty() && share_sheet("audio/*", &links, true, "Export")
}

/// `text` as one part of a link: every byte but plain letters, digits and a few signs written as its number.
#[cfg(any(target_os = "android", test))]
fn escaped(text: &str) -> String {
    text.bytes().fold(String::new(), |out, b| match b {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
            out + char::from(b).encode_utf8(&mut [0])
        }
        _ => out + &format!("%{b:02X}"),
    })
}

/// Opens the phone's share sheet with `what` of the type `kind`: one text, or links to things of ours, which the app
/// picked may then read.
#[cfg(target_os = "android")]
#[allow(unsafe_code, reason = "JNI hands us raw VM and activity pointers")]
fn share_sheet(kind: &str, what: &[&str], links: bool, title: &str) -> bool {
    use jni::objects::{JObject, JValue};
    use jni::{jni_sig, jni_str};
    const READ: i32 = 1;
    let Some(app) = crate::android::app() else { return false };
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let action = if links { "android.intent.action.SEND_MULTIPLE" } else { "android.intent.action.SEND" };
        let action = env.new_string(action)?;
        let intent = env.new_object(
            jni_str!("android/content/Intent"),
            jni_sig!("(Ljava/lang/String;)V"),
            &[JValue::Object(&action)],
        )?;
        let kind = env.new_string(kind)?;
        env.call_method(
            &intent,
            jni_str!("setType"),
            jni_sig!("(Ljava/lang/String;)Landroid/content/Intent;"),
            &[JValue::Object(&kind)],
        )?;
        if links {
            let list = env.new_object(jni_str!("java/util/ArrayList"), jni_sig!("()V"), &[])?;
            for link in what {
                let link = env.new_string(link)?;
                let uri = env
                    .call_static_method(
                        jni_str!("android/net/Uri"),
                        jni_str!("parse"),
                        jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                        &[JValue::Object(&link)],
                    )?
                    .l()?;
                let args = [JValue::Object(&uri)];
                env.call_method(&list, jni_str!("add"), jni_sig!("(Ljava/lang/Object;)Z"), &args)?;
            }
            let key = env.new_string("android.intent.extra.STREAM")?;
            env.call_method(
                &intent,
                jni_str!("putParcelableArrayListExtra"),
                jni_sig!("(Ljava/lang/String;Ljava/util/ArrayList;)Landroid/content/Intent;"),
                &[JValue::Object(&key), JValue::Object(&list)],
            )?;
            let args = [JValue::Int(READ)];
            env.call_method(&intent, jni_str!("addFlags"), jni_sig!("(I)Landroid/content/Intent;"), &args)?;
        } else {
            let (key, body) = (env.new_string("android.intent.extra.TEXT")?, env.new_string(what.concat())?);
            env.call_method(
                &intent,
                jni_str!("putExtra"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;"),
                &[JValue::Object(&key), JValue::Object(&body)],
            )?;
        }
        let title = env.new_string(title)?;
        let chooser = env
            .call_static_method(
                jni_str!("android/content/Intent"),
                jni_str!("createChooser"),
                jni_sig!("(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;"),
                &[JValue::Object(&intent), JValue::Object(&title)],
            )?
            .l()?;
        let r = env.call_method(
            &activity,
            jni_str!("startActivity"),
            jni_sig!("(Landroid/content/Intent;)V"),
            &[JValue::Object(&chooser)],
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
    #[test]
    fn a_files_name_is_one_part_of_a_link() {
        assert_eq!(super::escaped("exports/My beat é.ogg"), "exports%2FMy%20beat%20%C3%A9.ogg");
    }
}
