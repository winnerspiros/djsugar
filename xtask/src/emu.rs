//! Runs the app on an emulator or a virtual display: `smoke` drives the APK like a user and fails on a crash,
//! `twin` shoots the reference and ours on the same screens for the twin comparison.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::Duration;

const PKG: &str = "app.djsugar";
const ACT: &str = "app.djsugar/.Stage";

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// What `adb` prints, whether or not it succeeded.
fn adb(args: &[&str]) -> String {
    Command::new("adb")
        .args(args)
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// Whether `adb` succeeded, its output let go.
fn adb_ok(args: &[&str]) -> bool {
    Command::new("adb").args(args).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

fn adb_bytes(args: &[&str]) -> Vec<u8> {
    Command::new("adb").args(args).stderr(Stdio::null()).output().map(|o| o.stdout).unwrap_or_default()
}

fn screencap() -> Vec<u8> {
    adb_bytes(&["exec-out", "screencap", "-p"])
}

/// The first `WxH` in `wm size`'s last line.
fn wm_size() -> (u32, u32) {
    let text = adb(&["shell", "wm", "size"]);
    let last = text.lines().last().unwrap_or_default();
    last.split_whitespace()
        .find_map(|w| {
            let (a, b) = w.split_once('x')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        })
        .unwrap_or((0, 0))
}

/// Width and height a PNG says it is.
fn png_size(png: &[u8]) -> (u32, u32) {
    let at = |i: usize| png.get(i..i + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    (at(16), at(20))
}

fn grep<'a>(text: &'a str, any: &[&str]) -> Vec<&'a str> {
    text.lines().filter(|l| any.iter().any(|p| l.contains(p))).collect()
}

struct Smoke {
    out: PathBuf,
    summary: PathBuf,
    density: f64,
}

impl Smoke {
    fn summary(&self, text: &str) {
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&self.summary) {
            let _ = f.write_all(text.as_bytes());
        }
    }

    fn collect(&self) {
        let log = adb(&["logcat", "-d"]);
        let gfx = adb(&["shell", "dumpsys", "gfxinfo", PKG]);
        let mem = adb(&["shell", "dumpsys", "meminfo", PKG]);
        let _ = fs::write(self.out.join("logcat.txt"), &log);
        let _ = fs::write(self.out.join("gfxinfo.txt"), &gfx);
        let _ = fs::write(self.out.join("meminfo.txt"), &mem);
        let mut s = String::from("### Emulator\n```\n");
        for l in grep(&gfx, &["Total frames", "Janky", "percentile"]) {
            s += &format!("{l}\n");
        }
        for l in grep(&mem, &["TOTAL PSS", "Native Heap", "Graphics"]).into_iter().take(5) {
            s += &format!("{l}\n");
        }
        let ours: Vec<&str> = log.lines().filter(|l| is_ours(l)).collect();
        for l in &ours[ours.len().saturating_sub(30)..] {
            s += &format!("{l}\n");
        }
        for l in grep(&log, &["ANR in", "Reason:", "FATAL", "panicked"]).into_iter().take(10) {
            s += &format!("{l}\n");
        }
        s += "```\n";
        self.summary(&s);
    }

    fn fail(&self, why: &str) -> ! {
        println!("::error::{why}");
        let pid = adb(&["shell", "pidof", PKG]);
        let pid = pid.trim();
        if !pid.is_empty() {
            let stacks = Command::new("adb").args(["shell", "debuggerd", "-b", pid]).output();
            if let Ok(o) = stacks {
                let mut all = o.stdout;
                all.extend(o.stderr);
                let _ = fs::write(self.out.join("stacks.txt"), &all);
                let text = String::from_utf8_lossy(&all);
                if !text.is_empty() {
                    let mut s = String::from("### Thread stacks at failure\n```\n");
                    let frames = text.lines().filter(|l| l.starts_with('"') || is_top_frame(l)).take(120);
                    for l in frames {
                        s += &format!("{l}\n");
                    }
                    s += "```\n";
                    self.summary(&s);
                }
            }
        }
        self.collect();
        std::process::exit(1)
    }

    fn shot(&self, name: &str) {
        sleep(secs(2));
        let _ = fs::write(self.out.join(format!("{name}.png")), screencap());
    }

    fn frozen(&self) -> bool {
        adb(&["shell", "dumpsys", "window"]).contains(&format!("Application Not Responding: {PKG}"))
            || adb(&["logcat", "-d", "-b", "events"])
                .lines()
                .any(|l| l.find("am_anr").is_some_and(|i| l[i..].contains(PKG)))
    }

    /// The app keeps its web views in a process of its own, so the main one must never be ended with Google
    /// Play services, which restart on a fresh emulator: if it is, something in it reads from them again.
    fn ended_by_system(&self, after: &str) {
        let killed = adb(&["logcat", "-d"]).lines().any(|l| {
            l.contains("Killing ")
                && l.contains(&format!("{PKG}/"))
                && l.contains("depends on provider com.google.android.gms")
        });
        if killed {
            self.fail(&format!("the system ended the app with Google Play services, which it read from, at: {after}"));
        }
    }

    fn alive(&self, after: &str) {
        if !adb_ok(&["shell", "pidof", PKG]) {
            self.ended_by_system(after);
            self.fail(&format!("app died: {after}"));
        }
        if self.frozen() {
            let name: String =
                after.chars().map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() { c } else { '-' }).collect();
            self.shot(&format!("frozen-{name}-"));
            self.fail(&format!("app not responding after: {after}"));
        }
    }

    fn ours_log(&self) -> String {
        adb(&["logcat", "-d", "-s", "djsugar"])
    }

    fn drawn(&self, after: &str, within: u64) {
        for _ in 0..within {
            if self.ours_log().contains("first frame") {
                return;
            }
            sleep(secs(1));
        }
        self.fail(&format!("no first frame within {within} s after: {after}"));
    }

    fn px(&self, dp: f64) -> String {
        ((dp * self.density / 160.0) as i64).to_string()
    }

    fn tap(&self, x: f64, y: f64) {
        adb(&["shell", "input", "tap", &self.px(x), &self.px(y)]);
        sleep(secs(1));
        self.alive(&format!("tap {},{}", fmt_num(x), fmt_num(y)));
    }

    /// The token's web view starts beside the app and slows a small emulator meanwhile.
    fn wait_mint(&self) {
        for _ in 0..60 {
            if self.ours_log().contains("token mint") {
                return;
            }
            sleep(secs(1));
        }
    }
}

/// A logcat line of the app's own tag, as `grep -E " djsugar *:"` finds it.
fn is_ours(l: &str) -> bool {
    l.match_indices(" djsugar").any(|(i, m)| l[i + m.len()..].trim_start_matches(' ').starts_with(':'))
}

/// A stack's `#00`–`#09` frame, as `grep -E '#0[0-9] '` finds it.
fn is_top_frame(l: &str) -> bool {
    l.as_bytes().windows(4).any(|w| w[0] == b'#' && w[1] == b'0' && w[2].is_ascii_digit() && w[3] == b' ')
}

/// A number as awk prints it: whole numbers without a point.
fn fmt_num(v: f64) -> String {
    if v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v}") }
}

pub fn smoke(apk: &str, out: &Path) -> u8 {
    let _ = fs::create_dir_all(out);
    let summary = std::env::var_os("GITHUB_STEP_SUMMARY").map_or_else(|| PathBuf::from("/dev/null"), PathBuf::from);
    let density = adb(&["shell", "wm", "density"])
        .split(|c: char| !c.is_ascii_digit())
        .rfind(|s| !s.is_empty())
        .and_then(|d| d.parse().ok())
        .unwrap_or(160.0);
    let s = Smoke { out: out.to_owned(), summary, density };
    if !Command::new("adb").args(["install", "-r", "-g", apk]).status().is_ok_and(|st| st.success()) {
        s.fail("install failed");
    }
    adb(&["logcat", "-c"]);
    adb(&["logcat", "-b", "events", "-c"]);
    adb(&["shell", "settings", "put", "system", "accelerometer_rotation", "0"]);
    adb(&["shell", "settings", "put", "system", "user_rotation", "0"]);
    adb(&["shell", "setprop", "debug.djsugar.mint", "dQw4w9WgXcQ"]);
    if !Command::new("adb").args(["shell", "am", "start", "-W", "-n", ACT]).status().is_ok_and(|st| st.success()) {
        s.fail("launch failed");
    }
    s.drawn("launch", 30);
    let startup = s.ours_log();
    print!("{startup}");
    let _ = fs::write(out.join("startup.txt"), &startup);
    s.alive("launch");
    s.shot("01-portrait");
    s.wait_mint();
    let wide = f64::from(wm_size().0) * 160.0 / density;
    for i in 0..6 {
        s.tap(100.0 + (wide - 106.0) * (f64::from(i) + 0.5) / 6.0, 18.0);
        s.shot(&format!("02-tab-{i}"));
    }
    s.tap(60.0, 90.0);
    adb(&["shell", "input", "text", "daft"]);
    sleep(secs(1));
    s.alive("typing");
    s.shot("03-typed");
    adb(&["shell", "input", "keyevent", "KEYCODE_BACK"]);
    sleep(secs(1));
    adb(&["shell", "settings", "put", "system", "user_rotation", "1"]);
    adb(&["shell", "wm", "user-rotation", "lock", "1"]);
    sleep(secs(5));
    s.alive("rotate");
    let (rw, rh) = png_size(&screencap());
    if rw <= rh {
        s.fail(&format!("screen did not rotate to landscape ({rw}x{rh})"));
    }
    s.shot("04-landscape");
    s.wait_mint();
    let log = s.ours_log();
    let mint = log.lines().find_map(|l| l.find("token mint").map(|i| l[i..].to_owned()));
    let said = mint.clone().unwrap_or_else(|| "token mint: no result in 60 s".to_owned());
    println!("{said}");
    let _ = fs::write(out.join("mint.txt"), format!("{said}\n"));
    // Warns rather than fails while the token path is new; the summary shows it either way.
    if !mint.is_some_and(|m| m.starts_with("token mint ok")) {
        println!("::warning::{said}");
    }
    s.alive("token mint");
    adb(&["shell", "input", "keyevent", "KEYCODE_HOME"]);
    sleep(secs(3));
    adb(&["logcat", "-c"]);
    adb(&["shell", "am", "start", "-n", ACT]);
    s.drawn("resume", 20);
    s.alive("resume");
    s.shot("05-resumed");
    adb(&["shell", "input", "keyevent", "KEYCODE_APP_SWITCH"]);
    sleep(secs(2));
    adb(&["shell", "input", "keyevent", "KEYCODE_BACK"]);
    sleep(secs(3));
    adb(&["shell", "am", "start", "-n", ACT]);
    sleep(secs(4));
    s.alive("app switcher");
    s.shot("06-after-switcher");
    s.collect();
    let log = fs::read_to_string(out.join("logcat.txt")).unwrap_or_default();
    let crashes = grep(&log, &["panicked", "FATAL EXCEPTION", "SIGSEGV", "SIGABRT"]);
    if !crashes.is_empty() {
        for l in crashes {
            println!("{l}");
        }
        s.fail("crash in logcat");
    }
    println!("emulator smoke passed");
    0
}

/// Waits until three shots `gap` s apart match, and gives the last.
fn settle(tries: u32, gap: u64, shoot: impl Fn() -> Vec<u8>, name: &str) -> Vec<u8> {
    let (mut last, mut same) = (Vec::new(), 0);
    for _ in 0..tries {
        sleep(secs(gap));
        let now = shoot();
        same = if now == last { same + 1 } else { 0 };
        if same >= 2 {
            return now;
        }
        last = now;
    }
    println!("::warning::{name}never settled");
    last
}

/// The value of `key='...'` on the line starting with `head` in `aapt2 dump badging`.
fn badge(text: &str, head: &str, key: &str) -> String {
    let line = text.lines().find(|l| l.starts_with(head)).unwrap_or_default();
    let at = format!("{key}='");
    line.find(&at).and_then(|i| line[i + at.len()..].split('\'').next()).unwrap_or_default().to_owned()
}

fn aapt2() -> Option<PathBuf> {
    let home = std::env::var_os("ANDROID_HOME")?;
    let tools = crate::newest(&Path::new(&home).join("build-tools")).ok()?;
    Some(tools.join("aapt2"))
}

/// Captures the reference APK and ours through the same screens on one emulator: `<screen>.ref.png` and
/// `<screen>.ours.png` pairs, and a tap tour of the reference so its controls can be mapped from the shots.
pub fn twin_android(reference: &str, ours: &str, out: &Path) -> u8 {
    let _ = fs::create_dir_all(out.join("tour"));
    let badging = aapt2()
        .and_then(|a| Command::new(a).args(["dump", "badging", reference]).output().ok())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let rpkg = badge(&badging, "package:", "name");
    let ract = format!("{rpkg}/{}", badge(&badging, "launchable-activity:", "name"));
    println!("reference: {ract}");
    // System pop-ups (full screen tip, a busy launcher) must not cover the shots.
    let quiet = || adb_ok(&["shell", "am", "broadcast", "-a", "android.intent.action.CLOSE_SYSTEM_DIALOGS"]);
    let shot = |name: &str, wait: u64| {
        sleep(secs(wait));
        quiet();
        sleep(secs(1));
        let _ = fs::write(out.join(name), screencap());
    };
    let rotate = |r: &str| {
        adb(&["shell", "settings", "put", "system", "accelerometer_rotation", "0"]);
        adb(&["shell", "settings", "put", "system", "user_rotation", r]);
        adb_ok(&["shell", "wm", "user-rotation", "lock", r]);
        sleep(secs(3));
    };
    let start = |pkg: &str, act: &str, tries: u32| {
        adb(&["shell", "am", "force-stop", pkg]);
        adb(&["shell", "am", "start", "-W", "-n", act]);
        sleep(secs(3));
        settle(tries, 4, screencap, "screen ");
    };
    let front = |pkg: &str| {
        adb(&["shell", "dumpsys", "activity", "activities"])
            .lines()
            .any(|l| l.find("ResumedActivity").is_some_and(|i| l[i..].contains(pkg)))
    };
    // Both libraries see the same music.
    adb(&["shell", "mkdir", "-p", "/sdcard/Music"]);
    for f in crate::files(Path::new("platform/android/twin-media")) {
        if f.is_file() {
            adb_ok(&["push", &f.to_string_lossy(), "/sdcard/Music/"]);
        }
    }
    adb(&["shell", "settings", "put", "secure", "immersive_mode_confirmations", "confirmed"]);
    adb(&["shell", "settings", "put", "global", "hide_error_dialogs", "1"]);
    adb(&["shell", "settings", "put", "global", "anr_show_background", "0"]);
    for (apk, who) in [(reference, "reference"), (ours, "our")] {
        if !Command::new("adb").args(["install", "-r", "-g", apk]).status().is_ok_and(|s| s.success()) {
            println!("::error::{who} install failed");
            return 1;
        }
    }
    adb_ok(&["shell", "appops", "set", &rpkg, "MANAGE_EXTERNAL_STORAGE", "allow"]);
    // Pass 1: the first screens, both orientations, both apps. Ours starts offline: its first launch fetches its
    // models, and their progress bar would keep the screen moving.
    let net = |on: &str| adb_ok(&["shell", "cmd", "connectivity", "airplane-mode", on]);
    for app in ["ref", "ours"] {
        let (pkg, act, tries) = if app == "ref" { (rpkg.as_str(), ract.as_str(), 60) } else { (PKG, ACT, 10) };
        if app == "ours" {
            net("enable");
        }
        rotate("1");
        start(pkg, act, tries);
        shot(&format!("launch-land.{app}.png"), 2);
        adb(&["shell", "input", "keyevent", "KEYCODE_BACK"]);
        shot(&format!("back-land.{app}.png"), 2);
        start(pkg, act, 30);
        rotate("0");
        shot(&format!("launch-port.{app}.png"), 4);
        adb(&["shell", "am", "force-stop", pkg]);
    }
    net("disable");
    // Pass 2: a tap tour of the reference in landscape without restarting: an 8 by 6 grid, a shot after each
    // tap, back out of whatever opened, relaunch if it left.
    rotate("1");
    let (mut w, mut h) = wm_size();
    if w < h {
        std::mem::swap(&mut w, &mut h);
    }
    start(&rpkg, &ract, 30);
    for gy in 0..6 {
        for gx in 0..8 {
            let (x, y) = ((w * (2 * gx + 1) / 16).to_string(), (h * (2 * gy + 1) / 12).to_string());
            adb(&["shell", "input", "tap", &x, &y]);
            shot(&format!("tour/tap-{gx}-{gy}.png"), 2);
            adb(&["shell", "input", "tap", &x, &y]);
            sleep(secs(1));
            if !front(&rpkg) {
                start(&rpkg, &ract, 30);
            }
        }
    }
    let log = adb(&["logcat", "-d"]);
    let _ = fs::write(out.join("logcat.txt"), &log);
    for l in grep(&log, &["FATAL", "Abort message", "died"]).into_iter().take(20) {
        println!("{l}");
    }
    println!("twin capture done");
    0
}

fn kill(mut c: Child) {
    let _ = c.kill();
    let _ = c.wait();
}

fn log_to(path: &Path) -> Stdio {
    fs::File::create(path).map_or_else(|_| Stdio::null(), Stdio::from)
}

/// The desktop twin: the reference AppImage in its QML skin and our binary, each full screen on the same virtual
/// display, shot once settled, then compared.
pub fn twin_linux(reference: &str, ours: &str, out: &Path) -> Result<(), String> {
    let abs = |p: &Path| fs::canonicalize(p).map_err(|e| format!("{}: {e}", p.display()));
    let (reference, ours) = (abs(Path::new(reference))?, abs(Path::new(ours))?);
    fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let out = abs(out)?;
    let work = std::env::temp_dir().join(format!("djsugar-twin-{}", std::process::id()));
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    crate::run(Command::new("chmod").arg("+x").arg(&reference))?;
    crate::run(Command::new(&reference).arg("--appimage-extract").current_dir(&work).stdout(Stdio::null()))?;
    let refbin = work.join("squashfs-root/AppRun");
    // Both apps get a fresh home; cargo keeps the real one for the scoring step.
    let home = work.join("home");
    let runtime = work.join("run");
    fs::create_dir_all(home.join("Music")).map_err(|e| e.to_string())?;
    fs::create_dir_all(&runtime).map_err(|e| e.to_string())?;
    crate::run(Command::new("chmod").arg("700").arg(&runtime))?;
    if Path::new("media").is_dir() {
        let _ = crate::copy_dir(Path::new("media"), &home.join("Music"));
    }
    let shoot = |to: &Path| {
        let _ = Command::new("import").args(["-display", ":9", "-window", "root"]).arg(to).status();
        fs::read(to).unwrap_or_default()
    };
    for (name, size) in [("land", "2400x1080"), ("dex", "1600x900")] {
        let xv = Command::new("Xvfb")
            .args([":9", "-screen", "0", &format!("{size}x24"), "-nolisten", "tcp"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Xvfb: {e}"))?;
        sleep(secs(2));
        let app = |bin: &Path, args: &[&str], log: &str| {
            let mut c = Command::new(bin);
            c.args(args).env("DISPLAY", ":9").env("HOME", &home).env("XDG_RUNTIME_DIR", &runtime);
            let log = out.join(log);
            c.stdout(log_to(&log)).stderr(log_to(&log)).spawn()
        };
        let mut qt = vec!["--qml", "--full-screen"];
        let r = {
            let mut c = Command::new(&refbin);
            c.args(&qt).env("DISPLAY", ":9").env("HOME", &home).env("XDG_RUNTIME_DIR", &runtime);
            c.env("QT_QPA_PLATFORM", "xcb");
            let log = out.join(format!("ref-{name}.log"));
            c.stdout(log_to(&log)).stderr(log_to(&log)).spawn().map_err(|e| e.to_string())?
        };
        let to = out.join(format!("launch-{name}.ref.png"));
        settle(60, 3, || shoot(&to), &format!("launch-{name}.ref.png "));
        kill(r);
        qt.remove(0);
        let o = app(&ours, &qt, &format!("ours-{name}.log")).map_err(|e| e.to_string())?;
        let to = out.join(format!("launch-{name}.ours.png"));
        settle(30, 3, || shoot(&to), &format!("launch-{name}.ours.png "));
        kill(o);
        kill(xv);
    }
    let _ = fs::remove_dir_all(&work);
    let mut c = Command::new("cargo");
    c.args(["run", "-q", "--release", "--locked", "-p", "djsugar", "--example", "twin", "--"]).arg(&out);
    crate::run(&mut c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_lines_apart() {
        assert!(is_ours("12-28 10:00 I djsugar  : first frame"));
        assert!(!is_ours("12-28 10:00 I djsugarx: no"));
        assert!(is_top_frame("    #03 pc 0001 libc.so"));
        assert!(!is_top_frame("    #13 pc 0001 libc.so"));
        assert_eq!(fmt_num(18.0), "18");
        let b = "package: name='org.ref' versionCode='1'\nlaunchable-activity: name='org.ref.Main'  label=''";
        assert_eq!(badge(b, "package:", "name"), "org.ref");
        assert_eq!(badge(b, "launchable-activity:", "name"), "org.ref.Main");
        let mut png = vec![0u8; 24];
        png[16..20].copy_from_slice(&2400u32.to_be_bytes());
        png[20..24].copy_from_slice(&1080u32.to_be_bytes());
        assert_eq!(png_size(&png), (2400, 1080));
    }
}
