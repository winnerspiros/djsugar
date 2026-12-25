//! The client of the install helper: `Helper.java` run as the adb shell user, on an abstract socket, which
//! installs DJ Sugar where the phone blocks app installs (Samsung Auto Blocker) or asks for a tap.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The helper's socket, in the abstract namespace.
#[cfg(any(target_os = "android", target_os = "linux"))]
pub const SOCKET: &str = "djsugar_helper";

/// The random token the helper must be started with, made once and kept in the app's own folder.
pub fn token(dir: &Path) -> Option<String> {
    let at = dir.join("helper.token");
    if let Ok(t) = std::fs::read_to_string(&at)
        && t.trim().len() >= 32
    {
        return Some(t.trim().to_owned());
    }
    let mut raw = [0u8; 16];
    std::fs::File::open("/dev/urandom").ok()?.read_exact(&mut raw).ok()?;
    let t: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(&at, &t).ok()?;
    Some(t)
}

/// The shell line that starts the helper, detached so it outlives the adb connection that ran it.
pub fn start_line(token: &str) -> String {
    format!(
        "P=$(pm path app.djsugar | head -1 | cut -d: -f2); setsid app_process -Djava.class.path=$P /system/bin \
         --nice-name=djsugar_helper app.djsugar.Helper {token} </dev/null >/dev/null 2>&1 &"
    )
}

/// The same, run from a PC: the "more ways" line.
pub fn command(token: &str) -> String {
    format!("adb shell '{}'", start_line(token))
}

#[cfg(any(target_os = "android", target_os = "linux"))]
fn connect() -> std::io::Result<std::os::unix::net::UnixStream> {
    #[cfg(target_os = "android")]
    use std::os::android::net::SocketAddrExt;
    #[cfg(target_os = "linux")]
    use std::os::linux::net::SocketAddrExt;
    let addr = std::os::unix::net::SocketAddr::from_abstract_name(SOCKET)?;
    let s = std::os::unix::net::UnixStream::connect_addr(&addr)?;
    s.set_read_timeout(Some(std::time::Duration::from_secs(120)))?;
    Ok(s)
}

#[cfg(not(any(target_os = "android", target_os = "linux")))]
fn connect() -> std::io::Result<std::fs::File> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Sends one request, with `body` after its line, and reads the helper's answer line.
fn ask(token: &str, line: &str, body: Option<&Path>) -> std::io::Result<String> {
    let mut s = connect()?;
    s.write_all(format!("{token} {line}\n").as_bytes())?;
    if let Some(path) = body {
        std::io::copy(&mut std::fs::File::open(path)?, &mut s)?;
    }
    let mut back = String::new();
    s.read_to_string(&mut back)?;
    Ok(back.trim().to_owned())
}

/// Whether the helper runs and takes this app's token.
pub fn alive(token: &str) -> bool {
    ask(token, "status", None).is_ok_and(|a| a.starts_with("ok "))
}

/// Puts in the APK at `path`, of versionCode `code`, through the helper: Err with what it said.
pub fn install(token: &str, path: &PathBuf, code: u64) -> Result<(), String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    let said = ask(token, &format!("install {size} {code}"), Some(path)).map_err(|e| e.to_string())?;
    if said.starts_with("ok") { Ok(()) } else { Err(said.trim_start_matches("err ").to_owned()) }
}

/// Asks the helper to grant the app WRITE_SECURE_SETTINGS (kept across restarts) and to open adb on
/// 127.0.0.1:5555 until the phone restarts: what each said.
pub fn chores(token: &str, tcp: bool) -> Vec<String> {
    let mut said = vec![ask(token, "grant", None).unwrap_or_else(|e| e.to_string())];
    if tcp {
        said.push(ask(token, "tcp", None).unwrap_or_else(|e| e.to_string()));
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_carries_the_token_and_detaches() {
        let c = command("abc123");
        assert!(c.contains("app.djsugar.Helper abc123") && c.contains("setsid") && c.ends_with("&'"));
    }
}
