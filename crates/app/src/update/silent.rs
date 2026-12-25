//! Silent updates on a phone that blocks app installs, with no computer: a one-time setup pairs the app with
//! wireless debugging, starts the install helper over the phone's own adbd and opens 127.0.0.1:5555 until the
//! phone restarts; after a restart wireless debugging is turned on again, the phone's own hotspot tried if need be.

use super::{adb, android, folder, helper, pair, pick};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

static UP: AtomicBool = AtomicBool::new(false);
static ADB_ON: AtomicBool = AtomicBool::new(true);
/// 2 until the setting is first read, then whether silent updates are wanted.
static WANTED: AtomicU8 = AtomicU8::new(2);
static SAID: Mutex<Option<String>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
const LOCAL: &str = "127.0.0.1:5555";

pub fn up() -> bool {
    UP.load(Ordering::Relaxed)
}

fn say(what: &str) {
    crate::log::note(&format!("update: silent updates: {what}"));
    *SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(what.to_owned());
}

/// The setting: turned on while the app runs, the setup starts.
pub fn wanted(on: bool) {
    let was = WANTED.swap(u8::from(on), Ordering::Relaxed);
    if on && was == 0 && cfg!(target_os = "android") && !up() {
        std::thread::spawn(setup);
    }
}

fn token() -> Option<String> {
    folder().and_then(|d| helper::token(&d))
}

/// The card's line: none while silent updates work.
pub fn note() -> Option<String> {
    if up() {
        return None;
    }
    if !ADB_ON.load(Ordering::Relaxed) && !BUSY.load(Ordering::Relaxed) {
        return Some(pick::NO_ADB.into());
    }
    if let Some(s) = SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
        return Some(s);
    }
    if WANTED.load(Ordering::Relaxed) != 1 {
        return Some(pick::SILENT_OFF.into());
    }
    Some(pick::SILENT_NEEDS.into())
}

/// The "more ways" line: the helper started from a computer.
pub fn more_ways() -> Option<String> {
    Some(format!("More ways: from a computer, {}", helper::command(&token()?)))
}

/// Looks every 30 s whether the helper answers, and brings it back when silent updates are wanted.
pub fn watch() {
    let mut granted = false;
    loop {
        ADB_ON.store(android::adb_on(), Ordering::Relaxed);
        let mut up = token().is_some_and(|k| helper::alive(&k));
        if !up && WANTED.load(Ordering::Relaxed) == 1 && !BUSY.load(Ordering::Relaxed) {
            up = revive();
        }
        if up && !granted {
            granted = true;
            let said = token().map(|k| helper::chores(&k, false)).unwrap_or_default();
            crate::log::note(&format!("update: the install helper answers; grant said {said:?}"));
        }
        if up {
            *SAID.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        }
        UP.store(up, Ordering::Relaxed);
        std::thread::sleep(Duration::from_secs(if up { 60 } else { 30 }));
    }
}

/// Waits up to `secs` for a file the platform writes, and takes it.
fn wait_for(dir: &Path, name: &str, secs: u64) -> Option<String> {
    let at = dir.join(name);
    let until = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < until {
        if let Ok(t) = std::fs::read_to_string(&at) {
            let _ = std::fs::remove_file(&at);
            return Some(t.trim().to_owned());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    None
}

fn alive_soon() -> bool {
    for _ in 0..10 {
        if token().is_some_and(|k| helper::alive(&k)) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    false
}

/// Over an adb connection at `addr`: the helper started, the app let write secure settings, and the local
/// port opened (adbd restarts into it, so this goes last).
fn start_all(addr: &str, key: &adb::Key) -> std::io::Result<()> {
    let token = token().ok_or_else(|| std::io::Error::other("no app folder"))?;
    adb::shell(addr, key, &helper::start_line(&token))?;
    let granted = adb::shell(addr, key, "pm grant app.djsugar android.permission.WRITE_SECURE_SETTINGS")?;
    crate::log::note(&format!("update: grant said {:?}", granted.trim()));
    let tcp = adb::service(addr, key, "tcpip:5555");
    crate::log::note(&format!("update: local port said {tcp:?}"));
    Ok(())
}

/// The one-time setup, from the setting: Wireless debugging opened, the code taken from the notification.
pub fn setup() {
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let done = setup_steps();
    if let Err(why) = &done {
        say(why);
    }
    BUSY.store(false, Ordering::Release);
}

fn setup_steps() -> Result<(), String> {
    let dir: PathBuf = folder().ok_or("no app folder")?;
    if !android::adb_on() {
        return Err(pick::NO_ADB.into());
    }
    say("Getting ready…");
    let key = adb::Key::load(&dir).map_err(|e| format!("could not make the app's key: {e}"))?;
    for f in ["pair.code", "pair.port", "connect.port", "setup.said"] {
        let _ = std::fs::remove_file(dir.join(f));
    }
    let d = dir.to_string_lossy().into_owned();
    android::activity(&[("pair", d.as_str())]);
    say(
        "In Wireless debugging (on Wi-Fi), tap \"Pair device with pairing code\" and type the code into DJ Sugar's notification",
    );
    let code =
        wait_for(&dir, "pair.code", 600).ok_or("No pairing code came; turn the setting off and on to try again")?;
    let port = wait_for(&dir, "pair.port", 30)
        .ok_or("The phone's pairing service was not found; keep the pairing code on screen and try again")?;
    say("Pairing…");
    pair::pair(&format!("127.0.0.1:{port}"), &code, &key)
        .map_err(|e| format!("Pairing did not work ({e}); try again with a new code"))?;
    let _ = std::fs::write(dir.join("paired"), "1");
    say("Paired; starting the installer…");
    let port = wait_for(&dir, "connect.port", 60)
        .ok_or("Paired, but wireless debugging's port was not found; it tries again by itself")?;
    start_all(&format!("127.0.0.1:{port}"), &key)
        .map_err(|e| format!("Paired, but the start did not work ({e}); it tries again by itself"))?;
    if !alive_soon() {
        return Err("The installer did not start; it tries again by itself".into());
    }
    say("Silent updates are on");
    UP.store(true, Ordering::Relaxed);
    Ok(())
}

/// The helper brought back: on the local port first, else wireless debugging turned on again (on Wi-Fi, or on
/// the phone's own hotspot on Android 11-16), else the card says what is needed.
fn revive() -> bool {
    let Some(dir) = folder() else { return false };
    if !dir.join("paired").exists() || !dir.join("adbkey").exists() {
        return false;
    }
    let Ok(key) = adb::Key::load(&dir) else { return false };
    if start_all(LOCAL, &key).is_ok() && alive_soon() {
        return true;
    }
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(15 * 60)) {
            return false;
        }
        *last = Some(Instant::now());
    }
    BUSY.store(true, Ordering::Release);
    let d = dir.to_string_lossy().into_owned();
    let _ = std::fs::remove_file(dir.join("connect.port"));
    android::tell("app.djsugar.REVIVE", &[("dir", d.as_str())]);
    let mut port = wait_for(&dir, "connect.port", 45);
    if port.is_none() {
        crate::log::note("update: silent updates: no wireless debugging; trying the phone's own hotspot");
        android::tell("app.djsugar.HOTSPOT", &[("dir", d.as_str())]);
        port = wait_for(&dir, "connect.port", 60);
        crate::log::note(&format!("update: hotspot said {:?}", wait_for(&dir, "hotspot.said", 1)));
    }
    let up = port.is_some_and(|p| start_all(&format!("127.0.0.1:{p}"), &key).is_ok() && alive_soon());
    android::tell("app.djsugar.HOTSPOT_OFF", &[]);
    BUSY.store(false, Ordering::Release);
    if !up {
        say(pick::SILENT_NEEDS);
    }
    up
}
