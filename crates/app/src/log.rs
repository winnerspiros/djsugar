//! The log the DJ can switch on from the Help menu: what the app did and what the services answered, each line
//! with the seconds since the app started. Nothing is written while it is off.

use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

static ON: AtomicBool = AtomicBool::new(false);
static FILE: Mutex<Option<std::fs::File>> = Mutex::new(None);
static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// A log longer than this starts afresh the next time it is switched on.
const LONGEST: u64 = 2 << 20;
/// The most of the log's end that is handed to another app.
const SENT: usize = 96 << 10;

/// The log file's name.
const NAME: &str = "djsugar.log";
/// Lines noted before the settings are read, kept to start the log with: the audio output opens before then. With
/// each, whether the system's log has it already.
static EARLY: Mutex<Option<Vec<(String, bool)>>> = Mutex::new(Some(Vec::new()));

/// Where the log is kept. On a phone that is the app's own folder on shared storage, `Android/data/app.djsugar/files`,
/// which a file manager or a computer can open.
pub fn path() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "android")]
    if let Some(dir) = crate::android::app().and_then(|a| a.external_data_path()) {
        return Some(dir.join(NAME));
    }
    crate::store::dir().map(|d| d.join(NAME))
}

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Starts or stops the log.
pub fn set(on: bool) {
    let mut file = FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    #[cfg(target_os = "android")]
    fatal::to(-1);
    *file = None;
    ON.store(false, Ordering::Relaxed);
    let Some(path) = path().filter(|_| on) else {
        EARLY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let fresh = std::fs::metadata(&path).is_ok_and(|m| m.len() > LONGEST);
    let opened = std::fs::OpenOptions::new().create(true).append(!fresh).write(true).truncate(fresh).open(&path);
    if let Ok(f) = opened {
        #[cfg(target_os = "android")]
        fatal::to(std::os::fd::AsRawFd::as_raw_fd(&f));
        *file = Some(f);
        ON.store(true, Ordering::Relaxed);
        drop(file);
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        note(&format!("log on: DJ Sugar {} on {os} {arch}", env!("CARGO_PKG_VERSION")));
        #[cfg(target_os = "android")]
        if let Some(how) = crate::android::app().and_then(crate::android::last_exit) {
            note(&format!("the last run ended: {how}"));
        }
        let drawn = DRAWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        if !drawn.is_empty() {
            note(&format!("drawn by {drawn}"));
        }
    }
    let early = EARLY.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    for (line, told) in early.into_iter().flatten() {
        if told { keep(&line) } else { note(&line) }
    }
}

/// Keeps a line for the log's start, while the settings are not read yet.
fn early(text: &str, told: bool) {
    let mut early = EARLY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(lines) = early.as_mut().filter(|l| l.len() < 64) {
        lines.push((text.to_string(), told));
    }
}

static DRAWN: Mutex<String> = Mutex::new(String::new());

/// Tells the log what draws the screen, for its first lines.
#[cfg_attr(target_os = "linux", allow(dead_code, reason = "Linux draws through its own window code"))]
pub fn drawn_by(about: &str) {
    about.clone_into(&mut DRAWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    crate::diag(&format!("drawn by {about}"));
}

/// Adds a line, when the log is on.
pub fn note(text: &str) {
    if !on() {
        return early(text, false);
    }
    #[cfg(target_os = "android")]
    crate::system_log(text);
    keep(text);
}

/// Adds a line to the file alone, when the log is on. A launch's stages come before the settings are read: they
/// start the log as the lines noted then do.
pub fn keep(text: &str) {
    if !on() {
        return early(text, true);
    }
    let t = START.get_or_init(Instant::now).elapsed();
    let mut file = FILE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(f) = file.as_mut() {
        let _ = writeln!(f, "{:>8.3} {text}", t.as_secs_f64());
    }
}

/// Sends what the services answer and what stops the app to the log.
pub fn hook() {
    START.get_or_init(Instant::now);
    sugar_net::notes_to(note);
    djsugar_engine::notes_to(note);
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        note(&format!("PANIC {info}"));
        before(info);
    }));
    #[cfg(target_os = "android")]
    fatal::catch();
}

/// A line in the log when native code (the NPU's or the sound's libraries) brings the app down, which the panic
/// hook never sees. The system's own handler runs after, so the crash report is still made.
#[cfg(target_os = "android")]
mod fatal {
    use std::sync::atomic::{AtomicI32, Ordering};

    /// The log file's descriptor, -1 while there is none.
    static FD: AtomicI32 = AtomicI32::new(-1);
    const SIGNALS: [libc::c_int; 5] = [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGFPE, libc::SIGABRT];
    /// The handlers there were before, in the order of [`SIGNALS`], for the signal to go on to.
    static mut BEFORE: [std::mem::MaybeUninit<libc::sigaction>; 5] = [std::mem::MaybeUninit::zeroed(); 5];

    pub fn to(fd: i32) {
        FD.store(fd, Ordering::Relaxed);
    }

    #[allow(unsafe_code, reason = "a signal handler is set with sigaction")]
    pub fn catch() {
        for (i, &sig) in SIGNALS.iter().enumerate() {
            // SAFETY: called once at start, before any of these signals can be handled; the struct is zeroed.
            unsafe {
                let mut on: libc::sigaction = std::mem::zeroed();
                on.sa_sigaction = handle as *const () as usize;
                on.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                libc::sigemptyset(&mut on.sa_mask);
                libc::sigaction(sig, &on, (*std::ptr::addr_of_mut!(BEFORE))[i].as_mut_ptr());
            }
        }
    }

    /// Writes the line with nothing but `write`, the one thing safe in a signal handler, then puts the old
    /// handler back: a fault happens again on return and reaches it; an abort is raised again.
    #[allow(unsafe_code, reason = "runs as a signal handler")]
    extern "C" fn handle(sig: libc::c_int, _: *mut libc::siginfo_t, _: *mut libc::c_void) {
        let fd = FD.load(Ordering::Relaxed);
        let mut line = *b"CRASH in native code, signal 00\n";
        let n = line.len();
        line[n - 3] = b'0' + (sig / 10 % 10) as u8;
        line[n - 2] = b'0' + (sig % 10) as u8;
        // SAFETY: write, sigaction and raise are async-signal-safe; BEFORE was filled in by `catch`.
        unsafe {
            if fd >= 0 {
                libc::write(fd, line.as_ptr().cast(), n);
            }
            if let Some(i) = SIGNALS.iter().position(|&s| s == sig) {
                libc::sigaction(sig, (*std::ptr::addr_of!(BEFORE))[i].as_ptr(), std::ptr::null_mut());
            }
            if sig == libc::SIGABRT {
                libc::raise(sig);
            }
        }
    }
}

/// The end of the log, from the start of a line.
pub fn tail() -> String {
    let text = path().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
    let from = text.len().saturating_sub(SENT);
    let from = text[from..].iter().position(|b| *b == b'\n').map_or(from, |n| from + n + 1);
    String::from_utf8_lossy(&text[from.min(text.len())..]).into_owned()
}

/// What the app took of the CPU since the last call, its busiest threads, and the battery: for the log, to show
/// where the power goes. Empty where the system does not tell (all but Linux and Android).
pub fn power() -> String {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        use std::collections::HashMap;
        use std::sync::Mutex;
        /// Each thread's CPU ticks at the last call, and when that was.
        static LAST: Mutex<Option<(std::time::Instant, HashMap<String, u64>)>> = Mutex::new(None);
        // A thread's name and its ticks (user and system) from its `stat`: the name sits in brackets.
        let ticks = |stat: &str| -> Option<(String, u64)> {
            let (name, rest) = stat.split_once(" (")?.1.rsplit_once(") ")?;
            let f: Vec<&str> = rest.split(' ').collect();
            Some((name.to_owned(), f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?))
        };
        let mut now: HashMap<String, u64> = HashMap::new();
        for task in std::fs::read_dir("/proc/self/task").into_iter().flatten().flatten() {
            if let Some((name, t)) = std::fs::read_to_string(task.path().join("stat")).ok().as_deref().and_then(ticks) {
                *now.entry(format!("{name}#{}", task.file_name().to_string_lossy())).or_default() += t;
            }
        }
        let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = String::new();
        if let Some((at, before)) = last.as_ref() {
            // Ticks are hundredths of a second on both.
            let secs = at.elapsed().as_secs_f64().max(0.1);
            let mut used: HashMap<&str, u64> = HashMap::new();
            for (id, t) in &now {
                let name = id.split('#').next().unwrap_or(id);
                *used.entry(name).or_default() += t.saturating_sub(*before.get(id).unwrap_or(&0));
            }
            let all: u64 = used.values().sum();
            let born: Vec<&str> = now
                .keys()
                .filter(|id| !before.contains_key(*id))
                .map(|id| id.split('#').next().unwrap_or(id))
                .collect();
            let mut top: Vec<_> = used.into_iter().filter(|(_, t)| *t > 0).collect();
            top.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
            let pct = |t: u64| (t as f64 / secs).round();
            out = format!("cpu {}% of a core", pct(all));
            let names: Vec<String> = top.iter().take(3).map(|(n, t)| format!("{n} {}%", pct(*t))).collect();
            if !names.is_empty() {
                out += &format!(" ({})", names.join(", "));
            }
            // Threads come and go unseen between two looks; those still here say who starts them.
            if !born.is_empty() {
                let mut kinds: Vec<String> =
                    born.iter().map(|n| n.trim_end_matches(|c: char| c.is_ascii_digit()).to_owned()).collect();
                kinds.sort();
                kinds.dedup();
                out += &format!(", {} new threads ({})", born.len(), kinds.join(", "));
            }
        }
        *last = Some((std::time::Instant::now(), now));
        let heat = djsugar_engine::background::heat();
        if heat > 0 {
            out += &format!(", heat level {heat} of 4");
        }
        let read = |f: &str| {
            std::fs::read_to_string(format!("/sys/class/power_supply/battery/{f}"))
                .ok()
                .and_then(|s| s.trim().parse::<i64>().ok())
        };
        if let Some(level) = read("capacity") {
            out += &format!(", battery {level}%");
            // Microamps; drawn is negative on some phones, positive on others.
            if let Some(ua) = read("current_now") {
                out += &format!(" {} mA", (ua / 1000).abs());
            }
            if let Some(temp) = read("temp") {
                out += &format!(" {:.1} C", temp as f64 / 10.0);
            }
        }
        out
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    String::new()
}
