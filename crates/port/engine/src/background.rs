//! Work done behind the DJ's back, such as analysing a batch of tracks, runs
//! at low priority and on few cores, so the audio and the UI always come
//! first. While a deck plays it goes gentler still: see [`playing`].

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Condvar, Mutex, Once, PoisonError};

static PLAYING: AtomicBool = AtomicBool::new(false);
/// The decks playing, one bit each.
static PLAYING_DECKS: AtomicU8 = AtomicU8::new(0);

thread_local! {
    /// Whether this thread runs at low priority (see [`lower_priority`]).
    static LOW: Cell<bool> = const { Cell::new(false) };
}

/// How many threads Beat This! (on rten's thread pool) runs on: a quarter of the cores, between 2 and 4, rather
/// than every fast core. A phone gives it one: there it runs beside the words' and the stems' models while a
/// song plays, and the three together warmed the phone until every core was slowed.
pub fn beat_threads() -> usize {
    if cfg!(target_os = "android") {
        return 1;
    }
    std::thread::available_parallelism().map_or(2, |n| n.get() / 4).clamp(2, 4)
}

/// Sizes rten's thread pool (Beat This! runs on it) with [`beat_threads`], unless `RTEN_NUM_THREADS`
/// is set already. rten reads the variable once, when the pool is first used, so this
/// is called first thing in `main`, before any other thread starts.
pub fn configure() {
    if std::env::var_os("RTEN_NUM_THREADS").is_none() {
        std::env::set_var("RTEN_NUM_THREADS", beat_threads().to_string());
    }
}

/// Runs the calling thread at low priority: the utility QoS class on macOS (it may move to
/// the efficiency cores), nice 10 on Linux and 19 on Android, below normal on Windows. Threads it starts
/// afterwards should call it too (see [`is_low`]): macOS doesn't pass the class on to them.
pub fn lower_priority() {
    LOW.with(|l| l.set(true));
    #[cfg(target_vendor = "apple")]
    // SAFETY: only changes the calling thread's scheduling.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
    #[cfg(target_os = "linux")]
    nice(10);
    // On a phone the cores are few and their clocks sink with heat: such work is let run only when the audio and
    // the screen leave a core free.
    #[cfg(target_os = "android")]
    {
        nice(19);
        keep_to(BACKGROUND_CORES.load(Ordering::Relaxed));
    }
    #[cfg(windows)]
    // SAFETY: as above.
    unsafe {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// Sets the calling thread's nice value; on Linux it belongs to each thread.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn nice(value: libc::c_int) {
    // SAFETY: only changes the calling thread's scheduling; refused, the thread stays as it was.
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, tid, value);
    }
}

/// Puts the calling thread first in line, for the thread that fills the sound card's buffer: the phone's own
/// path calls back on a thread like any other, which other work would take the core from for buffers at a time.
/// Elsewhere the system already runs that thread ahead of the rest.
pub fn raise_priority() {
    #[cfg(target_os = "android")]
    {
        nice(-19);
        keep_off_small_cores();
    }
}

/// The cores [`raise_priority`] keeps the audio thread to, and those [`lower_priority`] keeps background work to,
/// as bit sets (0 for none known). Read once off the audio thread by [`find_audio_cores`], since reading allocates.
#[cfg(target_os = "android")]
static AUDIO_CORES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(target_os = "android")]
static BACKGROUND_CORES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// From each core's top speed, the cores for the audio and those for background work, as bit sets: the audio
/// takes the faster half of the cores faster than the slowest kind, background work the rest. Sharing cores, a
/// model loading or running beside the audio held its thread off the core for up to 110 ms.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn split_cores(speeds: &[u64]) -> (u64, u64) {
    let slowest = speeds.iter().copied().min().unwrap_or(0);
    let mut fast: Vec<usize> = (0..speeds.len().min(64)).filter(|&c| speeds[c] > slowest).collect();
    if fast.is_empty() {
        return (0, 0);
    }
    fast.sort_by_key(|&c| (std::cmp::Reverse(speeds[c]), std::cmp::Reverse(c)));
    let audio = fast[..fast.len().div_ceil(2)].iter().fold(0u64, |m, &c| m | 1 << c);
    let all = (0..speeds.len().min(64)).fold(0u64, |m, c| m | 1 << c);
    (audio, all & !audio)
}

/// Finds the cores [`raise_priority`] keeps the audio thread to; call before the stream starts.
pub fn find_audio_cores() {
    #[cfg(target_os = "android")]
    {
        let max = |c: usize| {
            std::fs::read_to_string(format!("/sys/devices/system/cpu/cpu{c}/cpufreq/cpuinfo_max_freq"))
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok())
        };
        let speeds: Vec<u64> = (0..64).map_while(max).collect();
        let (audio, background) = split_cores(&speeds);
        AUDIO_CORES.store(audio, Ordering::Relaxed);
        BACKGROUND_CORES.store(background, Ordering::Relaxed);
    }
}

/// How the calling thread is scheduled: real-time or not, its nice value, and the cores it may run on, one bit
/// each (0 where unknown). Makes no allocation, so the audio thread can ask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Standing {
    pub realtime: bool,
    pub nice: i32,
    pub cores: u64,
}

pub(crate) fn standing() -> Standing {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    // SAFETY: each call only reads the calling thread's scheduling into a zeroed set of its own.
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        let policy = libc::sched_getscheduler(0);
        let nice = libc::getpriority(libc::PRIO_PROCESS, tid);
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        let cores = if libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set) == 0 {
            (0..64).filter(|&c| libc::CPU_ISSET(c, &set)).fold(0u64, |m, c| m | 1 << c)
        } else {
            0
        };
        Standing { realtime: policy == libc::SCHED_FIFO || policy == libc::SCHED_RR, nice, cores }
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    Standing::default()
}

/// The nice value and cores [`raise_priority`] asks for; `None` where it asks nothing.
pub(crate) fn asked() -> Option<(i32, u64)> {
    #[cfg(target_os = "android")]
    return Some((-19, AUDIO_CORES.load(Ordering::Relaxed)));
    #[cfg(not(target_os = "android"))]
    None
}

/// Moved onto a small core as a deck starts, the audio thread ran out its buffer there: it stays off them.
#[cfg(target_os = "android")]
fn keep_off_small_cores() {
    keep_to(AUDIO_CORES.load(Ordering::Relaxed));
}

/// Keeps the calling thread to the cores in `mask`, where any are known.
#[cfg(target_os = "android")]
fn keep_to(mask: u64) {
    if mask == 0 {
        return;
    }
    #[allow(unsafe_code, reason = "sched_setaffinity on the calling thread")]
    // SAFETY: the set is zeroed then filled with cores that exist; refused, the thread keeps its cores.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        for c in (0..64).filter(|c| mask >> c & 1 == 1) {
            libc::CPU_SET(c, &mut set);
        }
        libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set);
    }
}

/// Whether the calling thread was put at low priority with
/// [`lower_priority`].
pub fn is_low() -> bool {
    LOW.with(Cell::get)
}

/// Puts each of rten's threads (Beat This! runs on them) at low priority,
/// once. Called from a low-priority thread: Beat This! on a deck's track
/// then waits a little more too, which the DSP grid covers meanwhile.
pub fn lower_rten_priority() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        rten::thread_pool().run(|| {
            rayon::broadcast(|_| lower_priority());
        });
    });
}

/// Tells background work which decks play, one bit each; the UI calls it as the decks start and stop.
pub fn set_playing(decks: u8) {
    PLAYING.store(decks != 0, Ordering::Relaxed);
    PLAYING_DECKS.store(decks, Ordering::Relaxed);
}

/// The heat level from which work for a song not heard waits: the system slows the cores itself from there.
const SEVERE: u8 = 3;
/// The most seconds such work waits, so a song lined up still has its beats before it is mixed in.
const LONGEST: u32 = 60;

/// Whether work for `deck` waits for the phone to cool: only while it is very warm, another deck plays and this
/// one does not, so the song heard goes first and nothing the DJ waits on at a cooler phone is slowed.
fn held_for_heat(heat: u8, playing: u8, deck: usize) -> bool {
    heat >= SEVERE && playing != 0 && playing.checked_shr(deck as u32).is_some_and(|d| d & 1 == 0)
}

/// Waits while the heat holds `what` for `deck` back, a minute at most; the log says when it is held and when it
/// goes on.
pub fn wait_while_hot(deck: usize, what: &str) {
    let pause = || std::thread::sleep(std::time::Duration::from_secs(1));
    hold(deck, what, heat, || PLAYING_DECKS.load(Ordering::Relaxed), pause, crate::note);
}

fn hold(
    deck: usize,
    what: &str,
    heat: impl Fn() -> u8,
    playing: impl Fn() -> u8,
    pause: impl Fn(),
    mut note: impl FnMut(&str),
) {
    let mut level = heat();
    if !held_for_heat(level, playing(), deck) {
        return;
    }
    note(&format!("{what} for deck {deck} held back: heat level {level} of 4 while another deck plays"));
    let mut waited = 0;
    while waited < LONGEST && held_for_heat(level, playing(), deck) {
        pause();
        waited += 1;
        level = heat();
    }
    note(&format!("{what} for deck {deck} goes on after {waited} s held back, heat level {level} of 4"));
}

/// Whether a deck is playing: background work then takes one core and
/// rests between tracks.
pub fn playing() -> bool {
    PLAYING.load(Ordering::Relaxed)
}

static AWAY: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// Tells background work whether the app is off the screen; the UI calls it as the window goes and comes back.
pub fn set_away(away: bool) {
    *AWAY.0.lock().unwrap_or_else(PoisonError::into_inner) = away;
    AWAY.1.notify_all();
}

/// Waits while the app is off the screen. Listening for words calls it between its steps: a song's words
/// took a whole core for over a minute behind other apps and warmed the phone until the music dropped out.
pub fn wait_while_away() {
    let mut away = AWAY.0.lock().unwrap_or_else(PoisonError::into_inner);
    while *away {
        away = AWAY.1.wait(away).unwrap_or_else(PoisonError::into_inner);
    }
}

/// How many threads background work may share a step out to, from `most`:
/// one while a deck plays.
pub fn threads(most: usize) -> usize {
    if (is_low() && playing()) || heat() >= HOT {
        1
    } else {
        most.max(1)
    }
}

/// From the system's heat levels on, background work takes one core: the phone then stays cool enough not to
/// slow every core, the audio's with them.
pub const HOT: u8 = 2;

/// How hot the system says the device is: 0 none, 1 light, 2 moderate, 3 severe, 4 critical and up. Asked at most
/// every few seconds; 0 where the system does not tell (all but Android 11 and later).
pub fn heat() -> u8 {
    use std::sync::atomic::AtomicU64;
    static LEVEL: AtomicU8 = AtomicU8::new(0);
    static ASKED: AtomicU64 = AtomicU64::new(0);
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_secs() + 1;
    let was = ASKED.load(Ordering::Relaxed);
    if now >= was + 5 && ASKED.compare_exchange(was, now, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
        LEVEL.store(ask_heat(), Ordering::Relaxed);
    }
    LEVEL.load(Ordering::Relaxed)
}

#[cfg(target_os = "android")]
fn ask_heat() -> u8 {
    type Acquire = unsafe extern "C" fn() -> *mut std::ffi::c_void;
    type Status = unsafe extern "C" fn(*mut std::ffi::c_void) -> i32;
    static API: std::sync::OnceLock<Option<(usize, Status)>> = std::sync::OnceLock::new();
    // Looked up rather than linked: the calls came with Android 11, and the app runs on older ones too.
    let api = API.get_or_init(|| unsafe {
        let lib = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
        if lib.is_null() {
            return None;
        }
        let acquire = libc::dlsym(lib, c"AThermal_acquireManager".as_ptr());
        let status = libc::dlsym(lib, c"AThermal_getCurrentThermalStatus".as_ptr());
        if acquire.is_null() || status.is_null() {
            return None;
        }
        let acquire = std::mem::transmute::<*mut std::ffi::c_void, Acquire>(acquire);
        let manager = acquire();
        (!manager.is_null()).then(|| (manager as usize, std::mem::transmute::<*mut std::ffi::c_void, Status>(status)))
    });
    api.map_or(0, |(manager, status)| unsafe { status(manager as *mut _) }.clamp(0, 4) as u8)
}

#[cfg(not(target_os = "android"))]
fn ask_heat() -> u8 {
    0
}

/// The work that takes cores for long, in the order it is let on when several wait: a song's beats are wanted
/// before it is mixed in, its words while it is sung, its stems only if they are asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Beats,
    Words,
    Stems,
}

/// Who has the cores and who waits for them.
#[derive(Default)]
struct Turns {
    state: Mutex<(bool, [u32; 3])>,
    freed: Condvar,
}

impl Turns {
    fn take(&self, work: Work) {
        let rank = work as usize;
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.1[rank] += 1;
        while state.0 || state.1[..rank].iter().any(|&n| n > 0) {
            state = self.freed.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        state.1[rank] -= 1;
        state.0 = true;
    }

    fn give(&self) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).0 = false;
        self.freed.notify_all();
    }
}

static TURNS: Turns = Turns { state: Mutex::new((false, [0; 3])), freed: Condvar::new() };

/// A turn at the cores, given back when dropped.
pub struct Turn(());

impl Drop for Turn {
    fn drop(&mut self) {
        TURNS.give();
    }
}

/// Waits for a turn at the cores. Listening for words always takes one, one song at a time, each done in half
/// the time rather than both late. On a phone the beats' and the stems' models take one too: all three at once
/// warmed it until every core was slowed, and the screen with them. None where no turn is needed.
pub fn turn(work: Work) -> Option<Turn> {
    if work != Work::Words && !cfg!(target_os = "android") {
        return None;
    }
    TURNS.take(work);
    Some(Turn(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_priority_is_per_thread() {
        std::thread::spawn(|| {
            lower_priority();
            assert!(is_low());
            assert_eq!(threads(4), 4);
        })
        .join()
        .unwrap();
        assert!(!is_low());
    }

    #[test]
    fn work_for_a_song_not_heard_waits_while_the_phone_is_very_warm() {
        assert!(!held_for_heat(2, 0b01, 1), "a phone only warm holds nothing back");
        assert!(!held_for_heat(3, 0b10, 1), "the song heard goes on");
        assert!(!held_for_heat(3, 0, 1), "with nothing playing the DJ waits for it");
        assert!(held_for_heat(3, 0b01, 1));
        let levels = std::cell::RefCell::new(vec![2, 3, 4, 3]);
        let heat = || levels.borrow_mut().pop().unwrap();
        let mut said = Vec::new();
        hold(1, "beats", heat, || 0b01, || {}, |l: &str| said.push(l.to_owned()));
        assert!(levels.borrow().is_empty(), "held until level 2");
        assert_eq!(said.len(), 2);
        assert!(said[0].contains("held back: heat level 3") && said[1].contains("goes on after 3 s"), "{said:?}");
        let mut said = 0;
        hold(0, "beats", || 2, || 0b01, || panic!("not held"), |_: &str| said += 1);
        assert_eq!(said, 0);
        // A phone that stays very warm does not hold it for ever.
        let pauses = std::cell::Cell::new(0);
        hold(1, "beats", || 4, || 0b01, || pauses.set(pauses.get() + 1), |_: &str| {});
        assert_eq!(pauses.get(), LONGEST);
    }

    #[test]
    fn the_beats_go_before_the_words_and_the_stems_last() {
        let turns = std::sync::Arc::new(Turns::default());
        let order = std::sync::Arc::new(Mutex::new(Vec::new()));
        turns.take(Work::Words);
        let waiting: Vec<_> = [Work::Stems, Work::Words, Work::Beats]
            .into_iter()
            .map(|work| {
                let (theirs, order) = (turns.clone(), order.clone());
                let thread = std::thread::spawn(move || {
                    theirs.take(work);
                    order.lock().unwrap().push(work);
                    theirs.give();
                });
                while turns.state.lock().unwrap().1[work as usize] == 0 {
                    std::thread::yield_now();
                }
                thread
            })
            .collect();
        assert!(order.lock().unwrap().is_empty(), "one at a time");
        turns.give();
        waiting.into_iter().for_each(|t| t.join().unwrap());
        assert_eq!(*order.lock().unwrap(), [Work::Beats, Work::Words, Work::Stems]);
    }

    #[test]
    fn the_audio_and_background_work_keep_to_their_own_cores() {
        // Three small cores, four middle ones and one fast one, as on a Snapdragon 8 Gen 2.
        let speeds = [2016, 2016, 2016, 2803, 2803, 2803, 2803, 3360];
        let (audio, background) = split_cores(&speeds);
        assert_eq!(audio, 0b1110_0000);
        assert_eq!(background, 0b0001_1111);
        assert_eq!(split_cores(&[1000; 4]), (0, 0));
        assert_eq!(split_cores(&[]), (0, 0));
    }

    #[test]
    fn the_calling_threads_standing_is_read() {
        let st = standing();
        if cfg!(target_os = "linux") {
            assert_ne!(st.cores, 0, "{st:?}");
            assert!((-20..20).contains(&st.nice), "{st:?}");
        }
    }

    #[test]
    fn beat_this_takes_a_few_cores() {
        let few = if cfg!(target_os = "android") { 1..=1 } else { 2..=4 };
        assert!(few.contains(&beat_threads()));
    }
}
