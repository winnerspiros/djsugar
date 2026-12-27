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
    // A test keeps no data folder; the listening harness names a file for the log.
    crate::store::dir()
        .map(|d| d.join(NAME))
        .or_else(|| NAMED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone())
}

/// Where a test's log goes, when it keeps one (see [`keep_at`]).
static NAMED: Mutex<Option<std::path::PathBuf>> = Mutex::new(None);

/// Has a test's log kept in `path`; [`set`] then starts it there.
#[cfg(test)]
pub fn keep_at(path: std::path::PathBuf) {
    *NAMED.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(path);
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
    if let Ok(mut f) = opened {
        // The file is UTF-8; its mark up front lets viewers that guess a code page show Greek, not "?".
        if f.metadata().is_ok_and(|m| m.len() == 0) {
            let _ = f.write_all("\u{feff}".as_bytes());
        }
        #[cfg(target_os = "android")]
        fatal::to(std::os::fd::AsRawFd::as_raw_fd(&f));
        *file = Some(f);
        ON.store(true, Ordering::Relaxed);
        drop(file);
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        note(&format!("log on: DJ Sugar {} on {os} {arch}", env!("CARGO_PKG_VERSION")));
        #[cfg(target_os = "android")]
        if let Some(how) = crate::android::app().as_ref().and_then(crate::android::last_exit) {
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
    // The offline flow set keeps what Flow said beside what it played, for scripts/flow-eval.
    #[cfg(test)]
    if let Some(p) = std::env::var_os("FLOW_SET_NOTES")
        && let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p)
    {
        let _ = writeln!(f, "{text}");
    }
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
    sugar_net::youtube::on_replaced(crate::hub::carry_kept);
    sugar_net::youtube::on_idle(djsugar_engine::background::idle_and_cool);
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let frames = std::backtrace::Backtrace::force_capture();
        note(&panic_words(std::thread::current().name(), info, &frames));
        before(info);
    }));
    // Once a process: an activity made anew runs this again, and the second time the handlers took themselves for
    // those before them, so a crash called its own handler over and over.
    #[cfg(target_os = "android")]
    {
        static CAUGHT: std::sync::Once = std::sync::Once::new();
        CAUGHT.call_once(fatal::catch);
    }
}

/// A line in the log when native code (the NPU's or the sound's libraries) brings the app down, which the panic
/// hook never sees. The system's own handler runs after, so the crash report is still made. With it go the thread's
/// name, who sent the signal, what was last written to stderr (where the runtime says why it aborts) and the frames.
#[cfg(target_os = "android")]
mod fatal {
    use std::sync::atomic::{AtomicI32, Ordering};

    /// The log file's descriptor, -1 while there is none.
    static FD: AtomicI32 = AtomicI32::new(-1);
    /// The end of the pipe stderr goes to, -1 while there is none.
    static ERR: AtomicI32 = AtomicI32::new(-1);
    const SIGNALS: [libc::c_int; 5] = [libc::SIGSEGV, libc::SIGBUS, libc::SIGILL, libc::SIGFPE, libc::SIGABRT];
    /// The handlers there were before, in the order of [`SIGNALS`], for the signal to go on to.
    static mut BEFORE: [std::mem::MaybeUninit<libc::sigaction>; 5] = [std::mem::MaybeUninit::zeroed(); 5];
    /// The most frames written of the crashing thread.
    const FRAMES: usize = 48;

    pub fn to(fd: i32) {
        FD.store(fd, Ordering::Relaxed);
    }

    #[allow(unsafe_code, reason = "a signal handler is set with sigaction, stderr is put into a pipe")]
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
        // On a phone stderr goes nowhere, yet the runtime writes there why it aborts with no panic (memory that
        // could not be had, a panic while panicking). A thread copies it to the log; the handler takes the rest.
        let mut ends = [0; 2];
        // SAFETY: pipe fills the two ints; dup2 onto 2 only swaps where stderr goes.
        if unsafe { libc::pipe(ends.as_mut_ptr()) } != 0 || unsafe { libc::dup2(ends[1], 2) } < 0 {
            super::note("stderr is not kept in the log: no pipe for it");
            return;
        }
        ERR.store(ends[0], Ordering::Relaxed);
        let copied = std::thread::Builder::new().name("stderr-to-log".into()).spawn(move || {
            let mut buf = [0u8; 1024];
            loop {
                // SAFETY: reads into the buffer, no more than its length.
                let n = unsafe { libc::read(ends[0], buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    break;
                }
                let text = String::from_utf8_lossy(&buf[..n as usize]);
                for line in text.lines().filter(|l| !l.trim().is_empty()) {
                    super::note(&format!("stderr: {line}"));
                }
            }
        });
        if copied.is_err() {
            super::note("stderr is not kept in the log: no thread to copy it");
        }
    }

    /// Writes all of `bytes` to `fd`.
    #[allow(unsafe_code, reason = "write in a signal handler")]
    fn put(fd: i32, bytes: &[u8]) {
        // SAFETY: write is async-signal-safe and reads no more than the slice.
        unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
    }

    /// Writes `n` in hexadecimal, with no allocation.
    fn hex(fd: i32, n: usize) {
        let mut buf = [0u8; 18];
        let mut i = buf.len();
        let mut v = n;
        loop {
            i -= 1;
            buf[i] = b"0123456789abcdef"[v & 15];
            v >>= 4;
            if v == 0 {
                break;
            }
        }
        i -= 2;
        buf[i] = b'0';
        buf[i + 1] = b'x';
        put(fd, &buf[i..]);
    }

    /// Writes `n` in decimal, with no allocation.
    fn dec(fd: i32, n: i64) {
        let mut buf = [0u8; 21];
        let mut i = buf.len();
        let mut v = n.unsigned_abs();
        loop {
            i -= 1;
            buf[i] = b'0' + (v % 10) as u8;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        if n < 0 {
            i -= 1;
            buf[i] = b'-';
        }
        put(fd, &buf[i..]);
    }

    /// The frames' addresses, filled by the unwinder.
    struct Frames {
        at: [usize; FRAMES],
        n: usize,
    }

    #[allow(unsafe_code, reason = "the unwinder's two calls, from the system's libunwind")]
    unsafe extern "C" {
        fn _Unwind_Backtrace(
            trace: extern "C" fn(*mut libc::c_void, *mut libc::c_void) -> libc::c_int,
            arg: *mut libc::c_void,
        ) -> libc::c_int;
        fn _Unwind_GetIP(context: *mut libc::c_void) -> usize;
    }

    #[allow(unsafe_code, reason = "called by the unwinder with its context and our Frames")]
    extern "C" fn frame(context: *mut libc::c_void, arg: *mut libc::c_void) -> libc::c_int {
        // SAFETY: arg is the Frames handed to _Unwind_Backtrace below, context the unwinder's own.
        let frames = unsafe { &mut *arg.cast::<Frames>() };
        if frames.n >= FRAMES {
            return 5; // _URC_END_OF_STACK: stop there
        }
        frames.at[frames.n] = unsafe { _Unwind_GetIP(context) };
        frames.n += 1;
        0
    }

    /// Writes the crashing thread's frames, each as its library and the offset in it, as a tombstone gives them.
    /// The unwinder and dladdr are not promised to be signal-safe, but the process ends right after.
    #[allow(unsafe_code, reason = "walks the stack in a signal handler")]
    fn frames(fd: i32) {
        let mut frames = Frames { at: [0; FRAMES], n: 0 };
        // SAFETY: frame only writes into `frames`, which outlives the call.
        unsafe { _Unwind_Backtrace(frame, std::ptr::addr_of_mut!(frames).cast()) };
        for (i, &pc) in frames.at[..frames.n].iter().enumerate() {
            put(fd, b"  #");
            dec(fd, i as i64);
            put(fd, b" pc ");
            // SAFETY: dladdr fills the struct, zeroed first; the names it gives live as long as the library.
            let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
            if unsafe { libc::dladdr(pc as *const libc::c_void, &mut info) } != 0 && !info.dli_fname.is_null() {
                hex(fd, pc.wrapping_sub(info.dli_fbase as usize));
                put(fd, b" ");
                put(fd, unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }.to_bytes());
                if !info.dli_sname.is_null() {
                    put(fd, b" (");
                    put(fd, unsafe { std::ffi::CStr::from_ptr(info.dli_sname) }.to_bytes());
                    put(fd, b"+");
                    hex(fd, pc.wrapping_sub(info.dli_saddr as usize));
                    put(fd, b")");
                }
            } else {
                hex(fd, pc);
            }
            put(fd, b"\n");
        }
    }

    /// Writes what is still in the stderr pipe, which the copying thread had no time to take.
    #[allow(unsafe_code, reason = "poll and read in a signal handler")]
    fn rest_of_stderr(fd: i32) {
        let err = ERR.load(Ordering::Relaxed);
        if err < 0 {
            return;
        }
        let mut buf = [0u8; 1024];
        for _ in 0..8 {
            let mut p = libc::pollfd { fd: err, events: libc::POLLIN, revents: 0 };
            // SAFETY: poll with no wait on one fd, read no more than the buffer: both async-signal-safe.
            let n = unsafe {
                if libc::poll(&mut p, 1, 0) <= 0 {
                    return;
                }
                libc::read(err, buf.as_mut_ptr().cast(), buf.len())
            };
            if n <= 0 {
                return;
            }
            put(fd, b"CRASH stderr said: ");
            put(fd, &buf[..n as usize]);
            put(fd, b"\n");
        }
    }

    /// Writes the lines with little but `write`, then puts the old handler back: a fault happens again on return
    /// and reaches it; an abort is raised again.
    #[allow(unsafe_code, reason = "runs as a signal handler")]
    extern "C" fn handle(sig: libc::c_int, info: *mut libc::siginfo_t, _: *mut libc::c_void) {
        let fd = FD.load(Ordering::Relaxed);
        if fd >= 0 {
            put(fd, b"CRASH in native code, signal ");
            dec(fd, i64::from(sig));
            put(fd, b" on thread ");
            let mut name = [0u8; 17];
            // SAFETY: PR_GET_NAME writes at most 16 bytes and a nul; getpid and gettid are plain syscalls.
            unsafe { libc::prctl(libc::PR_GET_NAME, name.as_mut_ptr()) };
            put(fd, &name[..name.iter().position(|&b| b == 0).unwrap_or(16)]);
            put(fd, b" (");
            dec(fd, i64::from(unsafe { libc::gettid() }));
            put(fd, b")");
            if !info.is_null() {
                // SAFETY: the kernel hands a filled siginfo with SA_SIGINFO.
                let (code, pid) = unsafe { ((*info).si_code, (*info).si_pid()) };
                put(fd, b", code ");
                dec(fd, i64::from(code));
                if sig == libc::SIGABRT {
                    put(fd, if pid == unsafe { libc::getpid() } { b", raised by the app" } else { b", sent by pid " });
                    if pid != unsafe { libc::getpid() } {
                        dec(fd, i64::from(pid));
                    }
                } else {
                    put(fd, b", at address ");
                    hex(fd, unsafe { (*info).si_addr() } as usize);
                }
            }
            put(fd, b"\n");
            rest_of_stderr(fd);
            put(fd, b"CRASH frames of that thread:\n");
            frames(fd);
        }
        // SAFETY: sigaction and raise are async-signal-safe; BEFORE was filled in by `catch`.
        unsafe {
            if let Some(i) = SIGNALS.iter().position(|&s| s == sig) {
                libc::sigaction(sig, (*std::ptr::addr_of!(BEFORE))[i].as_ptr(), std::ptr::null_mut());
            }
            if sig == libc::SIGABRT {
                libc::raise(sig);
            }
        }
    }
}

/// The panic's line for the log: its message and place, the thread it was on, and its frames.
fn panic_words(thread: Option<&str>, info: &dyn std::fmt::Display, frames: &dyn std::fmt::Display) -> String {
    format!("PANIC on thread {}: {info}\n{frames}", thread.unwrap_or("with no name"))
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

/// Blade's own lines (`blade_graphics` at info, bar its line per buffer and texture made or let go, dozens a
/// second while pages change) and the lamps' steps, sent to the log so a test phone's log shows which GPU
/// paths ran and how a lamp search or pairing went.
struct BladeLines;

impl ::log::Log for BladeLines {
    fn enabled(&self, m: &::log::Metadata) -> bool {
        let t = m.target();
        let lamps = t.starts_with("djsugar_light") || t == "djsugar::lights";
        (t.starts_with("blade") || lamps)
            && m.level() <= ::log::Level::Info
            && (m.level() <= ::log::Level::Warn || !t.ends_with("::resource"))
    }

    fn log(&self, r: &::log::Record) {
        if self.enabled(r.metadata()) {
            note(&format!("{} {}: {}", r.level(), r.target(), r.args()));
        }
    }

    fn flush(&self) {}
}

/// Lets Blade's and the lamps' info lines through to the log.
pub fn blade_lines() {
    static LINES: BladeLines = BladeLines;
    if ::log::set_logger(&LINES).is_ok() {
        ::log::set_max_level(::log::LevelFilter::Info);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_panic_in_a_callback_thread_is_told_with_its_message_place_and_thread() {
        use std::sync::{Arc, Mutex};
        let said = Arc::new(Mutex::new(String::new()));
        let kept = Arc::clone(&said);
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().name() == Some("audio-callback") {
                *kept.lock().unwrap() = super::panic_words(std::thread::current().name(), info, &"  frames");
            }
        }));
        let ran = std::thread::Builder::new()
            .name("audio-callback".into())
            .spawn(|| panic!("the stream was let go"))
            .unwrap()
            .join();
        std::panic::set_hook(before);
        assert!(ran.is_err());
        let said = said.lock().unwrap().clone();
        assert!(said.starts_with("PANIC on thread audio-callback: "), "{said}");
        assert!(said.contains("the stream was let go"), "{said}");
        assert!(said.contains("log.rs:"), "the place is told: {said}");
        assert!(said.ends_with("\n  frames"), "{said}");
    }
}
