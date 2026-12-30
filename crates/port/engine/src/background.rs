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
        // SAFETY: called first thing in main, before any other thread starts.
        unsafe { std::env::set_var("RTEN_NUM_THREADS", beat_threads().to_string()) };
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
        // Found here too: a thread started before the sound opened kept every core, the audio's included.
        find_audio_cores();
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

/// Joins the calling thread to the default output device's audio workgroup (macOS 11 on), so the scheduler runs
/// it with the device's own I/O thread and against its deadline, as Apple asks of real-time audio threads.
#[cfg(target_os = "macos")]
fn join_workgroup() {
    use std::ffi::c_void;
    #[repr(C)]
    struct Address {
        selector: u32,
        scope: u32,
        element: u32,
    }
    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectGetPropertyData(
            object: u32,
            address: *const Address,
            qualifier_size: u32,
            qualifier: *const c_void,
            size: *mut u32,
            data: *mut c_void,
        ) -> i32;
    }
    unsafe extern "C" {
        fn os_workgroup_join(workgroup: *mut c_void, token: *mut [u8; 36]) -> i32;
    }
    const fn code(c: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*c)
    }
    let workgroup = Address { selector: code(b"oswg"), scope: code(b"glob"), element: 0 };
    let device = crate::hog::default_output();
    if device == 0 {
        return;
    }
    let mut group: *mut c_void = std::ptr::null_mut();
    let mut size = std::mem::size_of::<*mut c_void>() as u32;
    // SAFETY: the device is asked for its I/O thread's workgroup, a retained os_workgroup_t, into a pointer; one
    // is kept for the thread's life, so it is never released.
    let found = unsafe {
        AudioObjectGetPropertyData(device, &workgroup, 0, std::ptr::null(), &mut size, (&raw mut group).cast())
    };
    if found == 0 && !group.is_null() {
        // The join token is opaque, 36 bytes on every macOS; this thread stays joined until it ends.
        let mut token = [0u8; 36];
        // SAFETY: a live workgroup and a token of its size.
        unsafe { os_workgroup_join(group, &mut token) };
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
    #[cfg(target_os = "macos")]
    join_workgroup();
    // cpal joins the callback thread to MMCSS's "Audio" task; "Pro Audio" is the one scheduled first, as ASIO
    // hosts and DAWs ask for.
    #[cfg(windows)]
    {
        let mut index = 0u32;
        // SAFETY: the task name is a terminated wide string and the index a valid place for the task's number.
        unsafe {
            windows_sys::Win32::System::Threading::AvSetMmThreadCharacteristicsW(
                windows_sys::w!("Pro Audio"),
                &mut index,
            )
        };
    }
}

/// The cores [`raise_priority`] keeps the audio thread to, and those [`lower_priority`] keeps background work to,
/// as bit sets (0 for none known). Read once off the audio thread by [`find_audio_cores`], since reading allocates.
#[cfg(target_os = "android")]
static AUDIO_CORES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
#[cfg(target_os = "android")]
static BACKGROUND_CORES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The fast cores the audio does not keep to: it takes them too while the system has parked its own.
#[cfg(target_os = "android")]
static SPARE_CORES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The slowest kind of cores, where background work goes once the phone warms (see `heat_cores`).
#[cfg(target_os = "android")]
static SMALL_CORES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// The cores of the slowest kind, as a bit set; 0 where all are alike. They do the same work for far less heat.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn small_cores(speeds: &[u64]) -> u64 {
    let slowest = speeds.iter().copied().filter(|&s| s > 0).min().unwrap_or(0);
    if speeds.iter().all(|&s| s == slowest || s == 0) {
        return 0;
    }
    (0..speeds.len().min(64)).filter(|&c| speeds[c] == slowest).fold(0u64, |m, c| m | 1 << c)
}

/// The cores background work keeps to at `heat`: the small ones from level 1, the background cores below that.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn heat_cores(heat: u8, background: u64, small: u64) -> u64 {
    if heat >= 1 && small != 0 { small } else { background }
}

/// Keeps the calling thread to the cores background work may use at `heat` (see `heat_cores`).
pub fn keep_to_heat_cores(heat: u8) {
    #[cfg(target_os = "android")]
    find_audio_cores();
    #[cfg(target_os = "android")]
    keep_to(heat_cores(heat, BACKGROUND_CORES.load(Ordering::Relaxed), SMALL_CORES.load(Ordering::Relaxed)));
    #[cfg(not(target_os = "android"))]
    let _ = heat;
}

/// Each core's speed by its number, 0 where unknown (a core switched off has no `cpufreq`): its `cpu_capacity`
/// where every core known gives one, as that tells a big core from a little one at the same clock (as on the
/// Unisoc T606, all at 1.6 GHz), else its top clock. Reads on past a core switched off, up to the last core there.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn core_speeds(read: impl Fn(usize, &str) -> Option<u64>) -> Vec<u64> {
    let clock: Vec<Option<u64>> = (0..64).map(|c| read(c, "cpufreq/cpuinfo_max_freq")).collect();
    let capacity: Vec<Option<u64>> = (0..64).map(|c| read(c, "cpu_capacity")).collect();
    let last = (0..64).rev().find(|&c| clock[c].is_some() || capacity[c].is_some()).map_or(0, |c| c + 1);
    let by_capacity = (0..last).filter(|&c| clock[c].is_some()).all(|c| capacity[c].is_some())
        && capacity[..last].iter().flatten().any(|&k| k > 0);
    let pick = if by_capacity { &capacity } else { &clock };
    pick[..last].iter().map(|s| s.unwrap_or(0)).collect()
}

/// From each core's top speed, the cores for the audio and those for background work, as bit sets: the audio
/// takes the faster half of the cores faster than the slowest kind, background work the rest. Sharing cores, a
/// model loading or running beside the audio held its thread off the core for up to 110 ms.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn split_cores(speeds: &[u64]) -> (u64, u64) {
    let slowest = speeds.iter().copied().filter(|&s| s > 0).min().unwrap_or(0);
    let mut fast: Vec<usize> = (0..speeds.len().min(64)).filter(|&c| speeds[c] > slowest).collect();
    if fast.is_empty() {
        return (0, 0);
    }
    fast.sort_by_key(|&c| (std::cmp::Reverse(speeds[c]), std::cmp::Reverse(c)));
    let audio = fast[..fast.len().div_ceil(2)].iter().fold(0u64, |m, &c| m | 1 << c);
    let all = (0..speeds.len().min(64)).filter(|&c| speeds[c] > 0).fold(0u64, |m, c| m | 1 << c);
    (audio, all & !audio)
}

/// Finds the cores [`raise_priority`] keeps the audio thread to; call before the stream starts.
pub fn find_audio_cores() {
    #[cfg(target_os = "android")]
    static FOUND: Once = Once::new();
    #[cfg(target_os = "android")]
    FOUND.call_once(|| {
        let read = |c: usize, f: &str| {
            std::fs::read_to_string(format!("/sys/devices/system/cpu/cpu{c}/{f}"))
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok())
        };
        let speeds = core_speeds(read);
        let (audio, background) = split_cores(&speeds);
        AUDIO_CORES.store(audio, Ordering::Relaxed);
        BACKGROUND_CORES.store(background, Ordering::Relaxed);
        let small = small_cores(&speeds);
        SMALL_CORES.store(small, Ordering::Relaxed);
        SPARE_CORES.store(spare_cores(background, small), Ordering::Relaxed);
        let cores = |m: u64| (0..64).filter(|c| m >> c & 1 == 1).map(|c| c.to_string()).collect::<Vec<_>>().join(",");
        crate::note(&format!(
            "cores found: the audio keeps to {}, background work to {}",
            cores(audio),
            cores(background)
        ));
    });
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

/// Put the audio thread back on its cores after Android moves it to another cpuset; `cores` is its set now. Parked
/// cores are left out of it (phones park big cores, leaving audio on one busy core, 17-28 ms of a 20 ms callback
/// off-CPU), so with fewer than two awake it borrows the spare fast cores until its own wake.
pub(crate) fn keep_audio_cores(cores: u64) {
    #[cfg(target_os = "android")]
    if let Some(want) = audio_cores_for(cores, AUDIO_CORES.load(Ordering::Relaxed), SPARE_CORES.load(Ordering::Relaxed))
    {
        keep_to(want);
    }
    #[cfg(not(target_os = "android"))]
    let _ = cores;
}

/// The background cores that are not of the slowest kind: fast cores the audio may borrow.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn spare_cores(background: u64, small: u64) -> u64 {
    if small == 0 { 0 } else { background & !small }
}

/// The cores the audio thread should be kept to, seen running on the awake cores `seen` of its set, with its own
/// cores `audio` and the spare fast ones `spare`; None where it is so already or nothing is known.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn audio_cores_for(seen: u64, audio: u64, spare: u64) -> Option<u64> {
    if audio == 0 || seen == 0 {
        return None;
    }
    let awake = (seen & audio).count_ones();
    let want = if awake < audio.count_ones().min(2) && spare != 0 { audio | spare } else { audio };
    // Seen as its set less the parked cores: it is so where it runs on none other, and borrows where it should.
    let settled = seen & !want == 0 && (want == audio || seen & spare != 0);
    (!settled).then_some(want)
}

static RECHECK_CORES: AtomicBool = AtomicBool::new(false);

/// The app came back to the front: the audio thread checks its cores on its next callback, not seconds later.
pub fn resumed() {
    RECHECK_CORES.store(true, Ordering::Relaxed);
}

/// Whether [`resumed`] asked for a check since the last one.
pub(crate) fn recheck_asked() -> bool {
    RECHECK_CORES.swap(false, Ordering::Relaxed)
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
    let was = PLAYING_DECKS.swap(decks, Ordering::Relaxed);
    if (was == 0) != (decks == 0) {
        let at = if decks == 0 { 0 } else { since_base().as_nanos().max(1) as u64 };
        MUSIC_SINCE.store(at, Ordering::Relaxed);
    }
    if was != decks {
        let now = std::time::Instant::now();
        let mut since = PLAYING_SINCE.lock().unwrap_or_else(PoisonError::into_inner);
        for (d, s) in since.iter_mut().enumerate() {
            *s = (decks >> d & 1 == 1).then(|| s.unwrap_or(now));
        }
    }
}

/// Whether `deck` is playing.
pub fn deck_playing(deck: usize) -> bool {
    deck < 8 && PLAYING_DECKS.load(Ordering::Relaxed) >> deck & 1 == 1
}

/// When music last began without a stop since, in nanoseconds after [`BASE`]; 0 while none plays.
static MUSIC_SINCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Whether a first song has played [`FIRST_SETTLE`] without a stop; it stays so.
static FIRST_SETTLED: AtomicBool = AtomicBool::new(false);
static BASE: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

fn since_base() -> std::time::Duration {
    BASE.get_or_init(std::time::Instant::now).elapsed()
}

/// How long the first song must have played steadily before heavy model loads start and the sound's queue goes
/// short: on the owner's phone the only dropouts came in the first 20 s, while models loaded beside the start.
const FIRST_SETTLE: std::time::Duration = std::time::Duration::from_secs(8);

/// Whether music that has played `for_` (None: none plays) has settled in, the first song included.
fn steady_enough(for_: Option<std::time::Duration>) -> bool {
    for_.is_some_and(|p| p >= FIRST_SETTLE)
}

/// Whether the first song has played a few seconds steadily, so heavy loads may start. Always so off a phone,
/// where nothing loads onto an NPU and the system schedules the audio first. Makes no allocation and takes no
/// lock: the audio thread asks it.
pub fn first_song_settled() -> bool {
    if !cfg!(target_os = "android") || FIRST_SETTLED.load(Ordering::Relaxed) {
        return true;
    }
    let at = MUSIC_SINCE.load(Ordering::Relaxed);
    let for_ = (at != 0).then(|| since_base().saturating_sub(std::time::Duration::from_nanos(at)));
    let settled = steady_enough(for_);
    if settled {
        FIRST_SETTLED.store(true, Ordering::Relaxed);
    }
    settled
}

/// Waits until the first song has settled (see [`first_song_settled`]) before `what` starts. The log says once
/// that it waits and once how long it did.
pub fn wait_for_first_song(what: &str) {
    if first_song_settled() {
        return;
    }
    let began = std::time::Instant::now();
    crate::note(&format!("{what} waits until the first song has played {} s steadily", FIRST_SETTLE.as_secs()));
    while !first_song_settled() {
        std::thread::sleep(POLL);
    }
    crate::note(&format!("{what} waited for the first song to settle: {} ms", ms(began)));
}

/// Since when each deck has played without a stop.
static PLAYING_SINCE: Mutex<[Option<std::time::Instant>; 8]> = Mutex::new([None; 8]);
/// Whether the player page is up: one deck sounds, the others hold the songs lined up after it.
static PLAYER: AtomicBool = AtomicBool::new(false);

/// Tells background work whether the player page is up, where songs are skipped through quickly; the DJ
/// view loads decks by hand and wants everything at once.
pub fn set_player(on: bool) {
    PLAYER.store(on, Ordering::Relaxed);
}

/// Whether Flow mixes in the player page: its mixes play stems there, so they are made there too.
static STEMS_IN_PLAYER: AtomicBool = AtomicBool::new(false);

/// Tells stem work that the player page plays stems (Flow is on), so it does not wait for the DJ view.
pub fn set_stems_in_player(on: bool) {
    STEMS_IN_PLAYER.store(on, Ordering::Relaxed);
}

/// Decks (by bit) whose song Flow mixes into next: its beats are needed before it plays.
static MIX_SOON: AtomicBool = AtomicBool::new(false);

/// Tells heavy work that a Flow mix starts within about a minute.
pub fn set_mix_soon(soon: bool) {
    MIX_SOON.store(soon, Ordering::Relaxed);
}

/// Whether the playing song's stems and lyric checks stand aside for the next song's beats: a mix within a
/// minute on a phone at heat level 3 or more, where they would take the headroom the beats need.
pub fn yield_to_mix() -> bool {
    MIX_SOON.load(Ordering::Relaxed) && heat_felt() >= 3
}

/// Whether stems wait for the phone to cool: in the player page while the governor holds background work, unless a
/// mix is within a minute. Unpaced there as the next song's, m8w held the cores 93 s (187 J) of a hot session; held
/// on the bare level, they went on at each dip to heat 1 and paused again (60 pauses in 2.6 h).
pub fn stems_held_for_heat() -> bool {
    stems_wait(player(), held_for_heat(), MIX_SOON.load(Ordering::Relaxed))
}

fn stems_wait(player: bool, held: bool, mix_soon: bool) -> bool {
    player && held && !mix_soon
}

static MIX_NEXT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Tells heavy work which deck Flow mixes into next (None: none), so its analysis neither waits to play nor
/// for the phone to cool.
pub fn set_mix_next(deck: Option<usize>) {
    MIX_NEXT.store(deck.map_or(0, |d| 1u8 << d.min(7)), Ordering::Relaxed);
}

/// Whether `deck` holds the song Flow mixes into next.
pub fn mixes_into(deck: usize) -> bool {
    mix_next(deck)
}

fn mix_next(deck: usize) -> bool {
    deck < 8
        && (MIX_NEXT.load(Ordering::Relaxed) & (1 << deck) != 0
            || flow_lined_up(STEMS_IN_PLAYER.load(Ordering::Relaxed), PLAYING_DECKS.load(Ordering::Relaxed), deck))
}

/// Whether `deck` holds the song Flow (`flow` on) mixes into next: another deck plays and this one does not. Its
/// beats were left waiting until it played ("beats for deck 0 waits until the song plays") while Flow said it was
/// next, and the mix went in without them.
fn flow_lined_up(flow: bool, playing: u8, deck: usize) -> bool {
    flow && deck < 8 && playing != 0 && playing & (1 << deck) == 0
}

/// Whether the beats being found are waited on: in the DJ view, or wherever Flow mixes (its next mix is planned on
/// them). Waited on, they are slowed for the heat but never held until the phone cools: held at heat 3, Beat This!
/// took 139 s for one song and the mix went in before it was done.
pub fn beats_waited_for() -> bool {
    !player() || STEMS_IN_PLAYER.load(Ordering::Relaxed)
}

/// Whether the player page is up.
pub fn in_player() -> bool {
    PLAYER.load(Ordering::Relaxed)
}

/// How long a song must have played, in the player page, before its heavy work starts: a run of quick skips
/// then costs nothing.
const SETTLE: std::time::Duration = std::time::Duration::from_secs(5);

/// Whether heavy work for a song may start: at once in the DJ view; in the player page once it has played
/// [`SETTLE`]. A song only lined up there waits until it plays: the mix into it goes by the DSP grid, and work
/// for a lined-up song was thrown away half done each time the line changed.
#[cfg(test)]
fn settled(player: bool, played: Option<std::time::Duration>) -> bool {
    played_enough(player, played, SETTLE)
}

/// Whether heavy work for a song may start, as `settled` says, after `at_least` of playing.
fn played_enough(player: bool, played: Option<std::time::Duration>, at_least: std::time::Duration) -> bool {
    !player || played.is_some_and(|p| p >= at_least)
}

/// Waits until heavy work for the song on `deck` may start (see `settled`); false if the song left meanwhile.
/// The log says once when it waits and once how it ended.
pub fn wait_to_settle(deck: usize, what: &str, wanted: impl Fn() -> bool) -> bool {
    wait_to_play(deck, what, SETTLE, wanted)
}

/// [`wait_to_settle`], the song in the player page having played `at_least`: its beats wait for 15 s of it, as the
/// player mixes on the DSP grid and most songs skipped are skipped before that.
pub fn wait_to_play(deck: usize, what: &str, at_least: std::time::Duration, wanted: impl Fn() -> bool) -> bool {
    let began = std::time::Instant::now();
    let played = || {
        let since = PLAYING_SINCE.lock().unwrap_or_else(PoisonError::into_inner);
        since.get(deck).copied().flatten().map(|s| s.elapsed())
    };
    let player = || PLAYER.load(Ordering::Relaxed);
    let mut said = false;
    loop {
        if !wanted() {
            if said {
                crate::note(&format!("{what} for deck {deck} dropped: the song left after {} ms", ms(began)));
            }
            return false;
        }
        if mix_next(deck) || played_enough(player(), played(), at_least) {
            if said {
                crate::note(&format!("{what} for deck {deck} starts after {} ms settling", ms(began)));
            }
            return true;
        }
        if !said {
            said = true;
            crate::note(&format!("{what} for deck {deck} waits until the song plays and has played a few seconds"));
        }
        std::thread::sleep(POLL);
    }
}

fn ms(since: std::time::Instant) -> u128 {
    since.elapsed().as_millis()
}

/// How often waiting work looks again whether its song is still wanted: it drops out within this.
const POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// The heat level from which work for a song not heard waits: the system slows the cores itself from there.
const SEVERE: u8 = 3;
/// The most seconds such work waits in the DJ view, so a song he lined up has its beats when he mixes it in.
const LONGEST: u32 = 60;

/// Whether work for `deck` waits for the phone to cool: only while it is very warm, another deck plays and this
/// one does not, so the song heard goes first. In the player page it waits until the phone cools or the song
/// plays (the DSP grid covers it meanwhile); in the DJ view a minute at most, as before.
fn song_held_for_heat(heat: u8, playing: u8, deck: usize, player: bool, waited: u32) -> bool {
    let other_plays = playing != 0 && playing.checked_shr(deck as u32).is_some_and(|d| d & 1 == 0);
    heat >= SEVERE && other_plays && (player || waited < LONGEST)
}

/// Waits while the heat holds `what` for `deck` back; false if the song left meanwhile. The log says when it is
/// held and when it goes on, with the heat level.
pub fn wait_while_hot(deck: usize, what: &str, wanted: impl Fn() -> bool) -> bool {
    let pause = || std::thread::sleep(std::time::Duration::from_secs(1));
    let player = || PLAYER.load(Ordering::Relaxed);
    let heat = move || if mix_next(deck) { 0 } else { heat() };
    hold(deck, what, heat, || PLAYING_DECKS.load(Ordering::Relaxed), player, wanted, pause, crate::note)
}

#[allow(clippy::too_many_arguments)]
fn hold(
    deck: usize,
    what: &str,
    heat: impl Fn() -> u8,
    playing: impl Fn() -> u8,
    player: impl Fn() -> bool,
    wanted: impl Fn() -> bool,
    pause: impl Fn(),
    mut note: impl FnMut(&str),
) -> bool {
    let mut level = heat();
    if !song_held_for_heat(level, playing(), deck, player(), 0) {
        return true;
    }
    note(&format!("{what} for deck {deck} held back: heat level {level} of 4 while another deck plays"));
    let mut waited = 0;
    while song_held_for_heat(level, playing(), deck, player(), waited) {
        if !wanted() {
            note(&format!("{what} for deck {deck} dropped after {waited} s held back: the song left"));
            return false;
        }
        pause();
        waited += 1;
        level = heat();
    }
    note(&format!("{what} for deck {deck} goes on after {waited} s held back, heat level {level} of 4"));
    true
}

/// Waits until something can use `what` for the song on `deck`: in the player page only Flow plays stems, so
/// without it they are made once the DJ view is up. False if the song left meanwhile.
pub fn wait_for_dj_view(deck: usize, what: &str, wanted: impl Fn() -> bool) -> bool {
    let asked = || !PLAYER.load(Ordering::Relaxed) || STEMS_IN_PLAYER.load(Ordering::Relaxed);
    until_asked(deck, what, asked, wanted, || std::thread::sleep(POLL), crate::note)
}

fn until_asked(
    deck: usize,
    what: &str,
    asked: impl Fn() -> bool,
    wanted: impl Fn() -> bool,
    pause: impl Fn(),
    mut note: impl FnMut(&str),
) -> bool {
    if asked() {
        return true;
    }
    let began = std::time::Instant::now();
    note(&format!("{what} for deck {deck} wait for the DJ view: nothing in the player page plays them"));
    loop {
        if !wanted() {
            note(&format!("{what} for deck {deck} never made: the song left after {} ms, unasked", ms(began)));
            return false;
        }
        if asked() {
            note(&format!("{what} for deck {deck} start after {} ms waiting: the DJ view is up", ms(began)));
            return true;
        }
        pause();
    }
}

/// The rest after a piece of background work that took `took`, so at each heat level it uses at most a share of
/// a core: all of it at level 0, half at 1, a quarter at 2. From level 3 work nobody waits for gets none (None:
/// it waits for the phone to cool, keeping what it has done); work the owner waits for keeps a quarter.
fn rest_for(took: std::time::Duration, heat: u8, waited_for: bool) -> Option<std::time::Duration> {
    match heat {
        0 => Some(std::time::Duration::ZERO),
        1 => Some(took),
        h if h < SEVERE || waited_for => Some(took * 3),
        _ => None,
    }
}

/// How long a piece of background work is told it may take: nothing waits on it to the millisecond.
const PIECE_AIM: std::time::Duration = std::time::Duration::from_secs(1);

/// The longest rest after one piece, so a piece that ran long does not stall its work for minutes.
const REST_MOST: std::time::Duration = std::time::Duration::from_secs(20);

/// Paces a long piece of background work to the heat budget of `rest_for`, between its pieces. The log says when
/// it is held for heat and, as it ends, how long it rested and was held in all.
pub struct Pace {
    what: &'static str,
    last: std::time::Instant,
    rested: std::time::Duration,
    held: std::time::Duration,
    pieces: u32,
    /// Whether its threads keep to the small cores, once known; `moved` whether the last piece changed it.
    small: Option<bool>,
    moved: bool,
    /// Whether the owner waits on it now: it then takes no rest until the phone is severely hot.
    urgent: bool,
    /// Told each piece's time, so the system may run the work on its efficient cores and clocks.
    hint: crate::hint::Hint,
}

impl Pace {
    pub fn new(what: &'static str) -> Self {
        let zero = std::time::Duration::ZERO;
        Pace {
            what,
            last: std::time::Instant::now(),
            rested: zero,
            held: zero,
            pieces: 0,
            small: None,
            moved: false,
            urgent: false,
            hint: crate::hint::Hint::efficient(),
        }
    }

    /// Marks the work as one the owner waits on (stems with the DJ view up): no rest between pieces below
    /// `SEVERE` heat, where a rest only makes the owner wait longer.
    pub fn set_urgent(&mut self, urgent: bool) {
        self.urgent = urgent;
    }

    /// How long since the last piece began.
    pub fn idle(&self) -> std::time::Duration {
        self.last.elapsed()
    }

    /// Called between pieces: rests for the heat's share, or from level 3 holds until the phone cools unless
    /// `waited_for`. False (the work stops) once `wanted` says the result is no longer wanted.
    pub fn between(&mut self, waited_for: bool, wanted: impl Fn() -> bool) -> bool {
        let took = self.last.elapsed();
        self.hint.told(PIECE_AIM, took);
        let mix = || {
            let since = *SCRATCHED.lock().unwrap_or_else(PoisonError::into_inner);
            cfg!(target_os = "android")
                && (mixing(PLAYER.load(Ordering::Relaxed), PLAYING_DECKS.load(Ordering::Relaxed))
                    || scratching(since.map(|s| s.elapsed())))
        };
        if !wait_out_mix(self.what, mix, &wanted, std::thread::sleep, crate::note) {
            return false;
        }
        let go = self.step(took, waited_for, heat, wanted, std::thread::sleep, crate::note);
        let level = heat();
        let small = level >= 1;
        self.moved = self.small != Some(small);
        if self.moved && cfg!(target_os = "android") {
            self.small = Some(small);
            // The calling thread and rten's pool, where Beat This! runs; other pools follow with `moved`.
            keep_to_heat_cores(level);
            rten::thread_pool().run(|| rayon::broadcast(|_| keep_to_heat_cores(level)));
            let to = if small { "the small cores" } else { "the background cores" };
            crate::note(&format!("{} keeps to {to}, heat level {level} of 4", self.what));
        }
        self.last = std::time::Instant::now();
        go
    }

    /// Whether the last piece moved the work to other cores: a thread pool of its own should follow.
    pub fn moved(&self) -> bool {
        self.moved
    }

    fn step(
        &mut self,
        took: std::time::Duration,
        waited_for: bool,
        heat: impl Fn() -> u8,
        wanted: impl Fn() -> bool,
        mut sleep: impl FnMut(std::time::Duration),
        mut note: impl FnMut(&str),
    ) -> bool {
        self.pieces += 1;
        let mut level = heat();
        let mut held = std::time::Duration::ZERO;
        let rest = loop {
            if !wanted() {
                return false;
            }
            if self.urgent && level < SEVERE {
                break std::time::Duration::ZERO;
            }
            if let Some(rest) = rest_for(took, level, waited_for) {
                break rest.min(REST_MOST);
            }
            if held.is_zero() {
                let what = self.what;
                note(&format!("{what} held at heat level {level} of 4: nothing waits for it, it goes on cooler"));
            }
            sleep(HELD_POLL);
            held += HELD_POLL;
            level = heat();
        };
        if !held.is_zero() {
            let (what, ms) = (self.what, held.as_millis());
            note(&format!("{what} goes on after {ms} ms held for heat, heat level {level} of 4, its work kept"));
        }
        self.held += held;
        self.rested += rest;
        if !rest.is_zero() {
            sleep(rest);
        }
        wanted()
    }
}

/// When the current scratch began, if a deck is being scratched now.
static SCRATCHED: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Tells background work whether a deck is being scratched by hand; the UI calls it each time it looks.
pub fn set_scratched(now: bool) {
    let mut since = SCRATCHED.lock().unwrap_or_else(PoisonError::into_inner);
    if now != since.is_some() {
        *since = now.then(std::time::Instant::now);
    }
}

/// The longest heavy work stands aside for one scratch: a deck left in scratch mode must not stop it for good.
const SCRATCH_MOST: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether a scratch that has gone on `for_` (None: no scratch) still has the cores to itself.
fn scratching(for_: Option<std::time::Duration>) -> bool {
    for_.is_some_and(|t| t < SCRATCH_MOST)
}

/// Whether the player page's own mix from one song into the next is under way right now.
pub fn mix_under_way() -> bool {
    mixing(PLAYER.load(Ordering::Relaxed), PLAYING_DECKS.load(Ordering::Relaxed))
}

/// Whether the decks playing, one bit each, make a mix the player page blends: two or more sound at once. The DJ
/// view keeps two decks going for as long as he likes and wants a deck's beats while he mixes it in.
fn mixing(player: bool, decks: u8) -> bool {
    player && decks.count_ones() >= 2
}

/// Pauses `what` while a mix is under way, so the blend has every core and the phone's heat to itself; false if
/// the work stopped being wanted meanwhile. The log says when it pauses and how long it stood.
fn wait_out_mix(
    what: &str,
    mix: impl Fn() -> bool,
    wanted: impl Fn() -> bool,
    mut sleep: impl FnMut(std::time::Duration),
    mut note: impl FnMut(&str),
) -> bool {
    if !mix() {
        return true;
    }
    note(&format!("{what} paused: a mix or a scratch is under way"));
    let mut stood = std::time::Duration::ZERO;
    while mix() {
        if !wanted() {
            return false;
        }
        sleep(HELD_POLL);
        stood += HELD_POLL;
    }
    note(&format!("{what} goes on after {} ms paused for the mix or scratch", stood.as_millis()));
    wanted()
}

/// How often work held for heat asks the heat again.
const HELD_POLL: std::time::Duration = std::time::Duration::from_secs(1);

impl Drop for Pace {
    fn drop(&mut self) {
        if !(self.rested + self.held).is_zero() {
            let (r, h) = (self.rested.as_millis(), self.held.as_millis());
            crate::note(&format!(
                "{}: rested {r} ms and was held {h} ms for the heat over {} pieces",
                self.what, self.pieces
            ));
        }
    }
}

/// Whether a deck is playing: background work then takes one core and
/// rests between tracks.
pub fn playing() -> bool {
    PLAYING.load(Ordering::Relaxed)
}

/// Whether the phone is on a charger (or full on one), read from the battery's state; a desktop always is.
pub fn charging() -> bool {
    #[cfg(target_os = "android")]
    {
        std::fs::read_to_string("/sys/class/power_supply/battery/status")
            .is_ok_and(|s| matches!(s.trim(), "Charging" | "Full"))
    }
    #[cfg(not(target_os = "android"))]
    true
}

/// Whether the player page is up (see [`set_player`]).
pub fn player() -> bool {
    PLAYER.load(Ordering::Relaxed)
}

/// Whether the app is off the screen, and how many times it has gone so far.
static AWAY: (Mutex<(bool, u32)>, Condvar) = (Mutex::new((false, 0)), Condvar::new());

/// Tells background work whether the app is off the screen; the UI calls it as the window goes and comes back.
pub fn set_away(away: bool) {
    let mut state = AWAY.0.lock().unwrap_or_else(PoisonError::into_inner);
    if away && !state.0 {
        state.1 += 1;
    }
    state.0 = away;
    AWAY.1.notify_all();
}

/// Whether the app is off the screen now.
pub fn away() -> bool {
    AWAY.0.lock().unwrap_or_else(PoisonError::into_inner).0
}

/// How many times the app has gone off the screen: a piece the NPU refused while this changed is tried again.
pub fn times_away() -> u32 {
    AWAY.0.lock().unwrap_or_else(PoisonError::into_inner).1
}

/// Waits while the app is off the screen. Listening for words calls it between its steps: a song's words
/// took a whole core for over a minute behind other apps and warmed the phone until the music dropped out.
pub fn wait_while_away() {
    let mut away = AWAY.0.lock().unwrap_or_else(PoisonError::into_inner);
    while away.0 {
        away = AWAY.1.wait(away).unwrap_or_else(PoisonError::into_inner);
    }
}

/// As [`wait_while_away`], saying in the log when `what` pauses and how long it stood still. The NPU refuses
/// work while the app is in the background, so its users pause here.
pub fn pause_while_away(what: &str) {
    if !AWAY.0.lock().unwrap_or_else(PoisonError::into_inner).0 {
        return;
    }
    let began = std::time::Instant::now();
    crate::note(&format!("{what} paused: the app is in the background"));
    wait_while_away();
    crate::note(&format!("{what} goes on after {} ms paused in the background", ms(began)));
}

/// Whether a piece the NPU refused is tried again: once, after the app is back on screen.
pub fn try_piece_again(tries: u32) -> bool {
    tries == 0
}

/// How many threads background work may share a step out to, from `most`:
/// one while a deck plays.
pub fn threads(most: usize) -> usize {
    if (is_low() && playing()) || heat() >= HOT { 1 } else { most.max(1) }
}

/// From the system's heat levels on, background work takes one core: the phone then stays cool enough not to
/// slow every core, the audio's with them.
pub const HOT: u8 = 2;

/// How hot the system says the device is: 0 none, 1 light, 2 moderate, 3 severe, 4 critical and up. Asked at most
/// every few seconds; 0 off a phone.
pub fn heat() -> u8 {
    use std::sync::atomic::AtomicU64;
    static LEVEL: AtomicU8 = AtomicU8::new(0);
    static ASKED: AtomicU64 = AtomicU64::new(0);
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let now = START.get_or_init(std::time::Instant::now).elapsed().as_secs() + 1;
    let was = ASKED.load(Ordering::Relaxed);
    if now >= was + 5 && ASKED.compare_exchange(was, now, Ordering::Relaxed, Ordering::Relaxed).is_ok() {
        let (status, headroom) = (ask_heat(), ask_headroom());
        STATUS.store(status, Ordering::Relaxed);
        HEADROOM.store(headroom.to_bits(), Ordering::Relaxed);
        let level = with_headroom(status, headroom);
        LEVEL.store(level, Ordering::Relaxed);
        #[cfg(target_os = "android")]
        djsugar_infer::qnn::set_heat(level);
    }
    LEVEL.load(Ordering::Relaxed)
}

static STATUS: AtomicU8 = AtomicU8::new(0);
static HEADROOM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x7fc0_0000);

/// The level the system itself last gave, without the forecast that [`heat`] adds: what the phone feels now.
pub fn heat_felt() -> u8 {
    heat();
    STATUS.load(Ordering::Relaxed)
}

/// Whether the system itself says the device is too hot (Android severe or worse, Apple serious or worse): the
/// only heat at which the screen may be drawn slower than its refresh while something moves.
pub fn severe() -> bool {
    heat_felt() >= if cfg!(target_vendor = "apple") { HOT } else { SEVERE }
}

/// Why [`heat`] gives what it does, for the log: the system's own level and the forecast headroom.
pub fn heat_told() -> String {
    let headroom = f32::from_bits(HEADROOM.load(Ordering::Relaxed));
    format!("the system says {}, headroom {headroom:.2} ten seconds on", STATUS.load(Ordering::Relaxed))
}

/// The headroom forecast from which background work backs off as at [`HOT`], before the status rises: 1.0 is where
/// the system starts to slow the cores. A start's burst reads 0.86 with the system at 1 (light): not yet hot.
const NEAR_THROTTLE: f32 = 0.95;

/// The heat level, raised to [`HOT`] when the forecast headroom says the phone is about to get there. A NaN
/// headroom (the phone cannot say) leaves the level as the status gives it.
fn with_headroom(level: u8, headroom: f32) -> u8 {
    if headroom >= NEAR_THROTTLE { level.max(HOT) } else { level }
}

#[cfg(target_os = "android")]
mod thermal {
    use std::ffi::c_void;
    #[link(name = "android")]
    unsafe extern "C" {
        fn AThermal_acquireManager() -> *mut c_void;
        fn AThermal_getCurrentThermalStatus(manager: *mut c_void) -> i32;
        fn AThermal_getThermalHeadroom(manager: *mut c_void, forecast_seconds: i32) -> f32;
    }

    fn manager() -> Option<*mut c_void> {
        static MANAGER: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        // SAFETY: the manager is the system's own, lives as long as the app and may be asked from any thread.
        let manager = *MANAGER.get_or_init(|| unsafe { AThermal_acquireManager() } as usize);
        (manager != 0).then_some(manager as *mut c_void)
    }

    pub(super) fn status() -> u8 {
        // SAFETY: as above; the manager is not null.
        manager().map_or(0, |m| unsafe { AThermal_getCurrentThermalStatus(m) }.clamp(0, 4) as u8)
    }

    /// The headroom forecast ten seconds on. Asked every five seconds with the status, within the system's once
    /// a second; NaN when it cannot say.
    pub(super) fn headroom() -> f32 {
        // SAFETY: as above.
        manager().map_or(f32::NAN, |m| unsafe { AThermal_getThermalHeadroom(m, 10) })
    }
}

#[cfg(target_os = "android")]
use thermal::{headroom as ask_headroom, status as ask_heat};

/// The system's thermal state as the heat levels: nominal 0, fair 1, serious 2 ([`HOT`]), critical 3.
#[cfg(target_vendor = "apple")]
fn ask_heat() -> u8 {
    use objc2_foundation::{NSProcessInfo, NSProcessInfoThermalState as T};
    match NSProcessInfo::processInfo().thermalState() {
        T::Fair => 1,
        T::Serious => HOT,
        T::Critical => 3,
        _ => 0,
    }
}

#[cfg(not(any(target_os = "android", target_vendor = "apple")))]
fn ask_heat() -> u8 {
    0
}

#[cfg(not(target_os = "android"))]
fn ask_headroom() -> f32 {
    f32::NAN
}

/// The work that takes cores for long, in the order it is let on when several wait: a song's beats are wanted
/// before it is mixed in; its stems next, as they are only made once the DJ view is up and the DJ waits on them;
/// then its words, whose timing check can run for minutes and gives way to both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Beats,
    Stems,
    Words,
    /// A playing song's sound restored by the model (see [`crate::restore`]).
    Sound,
    /// Song maps of the library, for songs not playing: last, after every kind of work for a song heard.
    Maps,
    /// The sound of a song only lined up: after everything else.
    SoundAhead,
}

impl Work {
    fn name(self) -> &'static str {
        match self {
            Work::Beats => "beats",
            Work::Words => "words",
            Work::Stems => "stems",
            Work::Sound => "better sound",
            Work::Maps => "song maps",
            Work::SoundAhead => "better sound ahead",
        }
    }
}

/// How many kinds of [`Work`] there are.
const KINDS: usize = 6;

/// Who has the cores and who waits for them.
#[derive(Default)]
struct Turns {
    /// The kinds holding the turn (a bit each; two only when a song's beats and a deck's stems share it), and how
    /// many of each kind wait.
    state: Mutex<(u32, [u32; KINDS])>,
    freed: Condvar,
}

impl Turns {
    /// Waits for the turn while `wanted`; false (and no turn) once it is not, so work for a song left never starts.
    /// Tells `note` once, as it is taken, how long it waited and behind what.
    #[cfg(test)]
    fn take_noting(&self, work: Work, wanted: impl Fn() -> bool, note: impl FnMut(&str)) -> bool {
        self.take_paired(work, || false, wanted, note)
    }

    /// `take_noting`, where while `pair` holds a song's beats and a deck's stems share the turn: one on the
    /// NPU leaves it free between its requests, so each goes on while the other's are answered.
    fn take_paired(
        &self,
        work: Work,
        pair: impl Fn() -> bool,
        wanted: impl Fn() -> bool,
        mut note: impl FnMut(&str),
    ) -> bool {
        let rank = work as usize;
        let duo = (1 << Work::Beats as u32) | (1 << Work::Stems as u32);
        let me = 1u32 << rank;
        let joins = |held: u32| held & me == 0 && duo & me != 0 && (held | me) & !duo == 0 && pair();
        let asked = std::time::Instant::now();
        let mut behind = None;
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.1[rank] += 1;
        while !(state.0 == 0 && !state.1[..rank].iter().any(|&n| n > 0) || state.0 != 0 && joins(state.0)) {
            behind = behind.or(holder(state.0));
            if !wanted() {
                state.1[rank] -= 1;
                drop(state);
                // Work ranked after this one may go now.
                self.freed.notify_all();
                return false;
            }
            state = self.freed.wait_timeout(state, POLL).unwrap_or_else(PoisonError::into_inner).0;
        }
        state.1[rank] -= 1;
        if !wanted() {
            drop(state);
            self.freed.notify_all();
            return false;
        }
        let shared = holder(state.0);
        state.0 |= me;
        drop(state);
        if let Some(other) = shared {
            note(&format!("heavy work: {} goes on beside {}, sharing the cores", work.name(), other.name()));
        }
        if let Some(other) = behind {
            let (what, ms, other) = (work.name(), ms(asked), other.name());
            note(&format!("heavy work: {what} starts after {ms} ms waiting for its turn, behind {other}"));
        }
        true
    }

    /// Lets go of every kind holding the turn.
    #[cfg(test)]
    fn give_all(&self) {
        self.state.lock().unwrap().0 = 0;
        self.freed.notify_all();
    }

    fn give(&self, work: Work) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).0 &= !(1u32 << work as u32);
        self.freed.notify_all();
    }
}

/// One kind among those holding the turn in `held`, if any.
fn holder(held: u32) -> Option<Work> {
    ALL.into_iter().find(|w| held & (1 << *w as u32) != 0)
}

const ALL: [Work; KINDS] = [Work::Beats, Work::Stems, Work::Words, Work::Sound, Work::Maps, Work::SoundAhead];

/// Whether a song's beats and a deck's stems share the turn now: in the DJ view, where the owner waits on both,
/// and only while the phone is cool. Side by side they warmed it to level 2 within 40 s; one at a time, each
/// finishes sooner and the clocks stay up.
fn together() -> bool {
    !player() && heat() == 0
}

static TURNS: Turns = Turns { state: Mutex::new((0, [0; KINDS])), freed: Condvar::new() };

/// Whether work of a kind ranked before `work` waits, by how many of each kind wait (`waiting`): only then does a
/// long job holding the turn hand it on between its pieces. Handing it on after each piece anyway let the playing
/// song's lyric check take it, give way a second later and start again, over and over (stems and words in turn).
fn outranked(work: Work, waiting: &[u32; KINDS]) -> bool {
    waiting[..work as usize].iter().any(|&n| n > 0)
}

/// Each kind of work, whether it holds the turn now and how many of it wait: what a jobs strip shows.
pub fn turns() -> [(Work, bool, u32); KINDS] {
    let state = TURNS.state.lock().unwrap_or_else(PoisonError::into_inner);
    std::array::from_fn(|k| (ALL[k], state.0 & (1 << ALL[k] as u32) != 0, state.1[k]))
}

/// Whether a job of kind `work` should hand its turn on between pieces: a job of a kind before it is waiting.
pub fn give_way(work: Work) -> bool {
    outranked(work, &TURNS.state.lock().unwrap_or_else(PoisonError::into_inner).1)
}

/// Whether a check of lyrics already shown may start: the phone cool (below [`HOT`]), no mix coming up hot, and no
/// song's beats, stems or other words holding the turn or waiting for it. It is the work least needed, so it goes
/// last; started beside them it only gave way within seconds, its work thrown away.
fn check_may_start(held: u32, waiting: &[u32; KINDS], heat: u8, mix_hot: bool) -> bool {
    let before = (1u32 << Work::Words as u32) - 1;
    heat < HOT
        && !mix_hot
        && held & (before | 1 << Work::Words as u32) == 0
        && !outranked(Work::Words, waiting)
        && waiting[Work::Words as usize] == 0
}

/// Whether a check of lyrics already shown may start now: the phone cool, no mix coming up hot, and no song's
/// beats, stems or other words holding the turn or waiting for it.
pub fn words_check_may_start() -> bool {
    let (held, waiting) = *TURNS.state.lock().unwrap_or_else(PoisonError::into_inner);
    check_may_start(held, &waiting, heat(), yield_to_mix())
}

/// About how many watts each kind of heavy work draws from the phone while it holds the turn, on top of the
/// audio and the screen: estimates for a Snapdragon 8 Gen 2, the NPU's models (beats, stems, words) about 2 W with
/// the memory they stream, the restorer and song maps on the CPU's small cores about 1.5 W.
const WATTS: [f32; KINDS] = [2.0, 2.0, 2.0, 1.5, 1.5, 1.5];

/// Milliseconds each kind of work has held the turn since the app started.
static HELD_MS: [std::sync::atomic::AtomicU64; KINDS] = [const { std::sync::atomic::AtomicU64::new(0) }; KINDS];

/// The energy, in joules, of work that held the turn `ms` milliseconds of each kind.
fn joules(ms: &[u64; KINDS]) -> f32 {
    ms.iter().zip(WATTS).map(|(&m, w)| m as f32 / 1000.0 * w).sum()
}

/// What the log says as a turn ends: how long it was held, about how much energy that was, and the total since
/// the start by kind, so a run shows each song's energy budget (beats, stems and words of one song together).
fn energy_said(work: Work, held: std::time::Duration, totals: &[u64; KINDS]) -> String {
    let mut one = [0; KINDS];
    one[work as usize] = held.as_millis() as u64;
    let kinds: Vec<String> = ALL
        .into_iter()
        .filter(|w| totals[*w as usize] > 0)
        .map(|w| {
            let mut t = [0; KINDS];
            t[w as usize] = totals[w as usize];
            format!("{} {:.0} J", w.name(), joules(&t))
        })
        .collect();
    format!(
        "heavy work: {} held the cores {:.1} s, about {:.0} J; since the start {:.0} J ({})",
        work.name(),
        held.as_secs_f32(),
        joules(&one),
        joules(totals),
        kinds.join(", ")
    )
}

/// The kind of work waiting for the turn that ranks with or before `work`, if any: what a long job of that kind
/// holding the turn keeps waiting.
pub fn waiting_before(work: Work) -> Option<Work> {
    let state = TURNS.state.lock().unwrap_or_else(PoisonError::into_inner);
    [Work::Beats, Work::Stems, Work::Words, Work::Sound, Work::Maps, Work::SoundAhead]
        .into_iter()
        .take(work as usize + 1)
        .find(|w| state.1[*w as usize] > 0)
}

thread_local! {
    /// Whether this thread holds the turn: work it calls that asks for one again goes on under it.
    static HOLDS: Cell<bool> = const { Cell::new(false) };
}

/// A turn at the cores, given back when dropped (unless it was taken under one this thread already held).
pub struct Turn(bool, Work, std::time::Instant);

impl Drop for Turn {
    fn drop(&mut self) {
        if self.0 {
            HOLDS.with(|h| h.set(false));
            TURNS.give(self.1);
            crate::held::give_back();
            let held = self.2.elapsed();
            HELD_MS[self.1 as usize].fetch_add(held.as_millis() as u64, Ordering::Relaxed);
            // Turns of a second or two (a piece handed on) say nothing; a job's whole turn does.
            if held >= std::time::Duration::from_secs(5) {
                let totals = std::array::from_fn(|k| HELD_MS[k].load(Ordering::Relaxed));
                crate::note(&energy_said(self.1, held, &totals));
            }
        }
    }
}

/// Waits for a turn at the cores. Listening for words always takes one, one song at a time. On a phone every
/// heavy kind takes one, on the NPU too (it warms the same chip): beats, words, stems and song maps all at once
/// warmed it until every core was slowed. None where no turn is needed.
pub fn turn(work: Work) -> Option<Turn> {
    turn_while(work, || true).flatten()
}

/// As [`turn`], given up as soon as `wanted` turns false: None then, so a queued job for a song that left its
/// deck never takes its turn. A thread already holding a turn goes on under it.
pub fn turn_while(work: Work, wanted: impl Fn() -> bool) -> Option<Option<Turn>> {
    if HOLDS.with(Cell::get) {
        return Some(Some(Turn(false, work, std::time::Instant::now())));
    }
    if work != Work::Words && !cfg!(target_os = "android") {
        return wanted().then_some(None);
    }
    if !TURNS.take_paired(work, together, wanted, crate::note) {
        return None;
    }
    HOLDS.with(|h| h.set(true));
    Some(Some(Turn(true, work, std::time::Instant::now())))
}

/// How long the heat must stay cool before work paused for it goes on: a level flicking 2, 1, 2 kept the work
/// starting and stopping.
const COOL_FOR: std::time::Duration = std::time::Duration::from_secs(30);

/// The most the cool time grows to, doubled each time work let on heats the phone again within [`REHEAT`].
const COOL_MOST: std::time::Duration = std::time::Duration::from_secs(300);

/// A pause this soon after going on means the work itself heated the phone: the owner's log went on after 30 s
/// at heat 1 and paused again 20 to 50 s later, five times in 15 minutes.
const REHEAT: std::time::Duration = std::time::Duration::from_secs(120);

/// The forecast headroom below which the phone counts as cool: it read 0.92 to 0.94 at moderate and 0.86 at light.
const COOL_HEADROOM: f32 = 0.9;

/// Whether the work that can wait (songs got ahead, opus fetched again, song maps, words of songs not playing,
/// related songs, the player page's stems) stands still for the heat: from [`HOT`] on, until the heat has been 1
/// or less, with the forecast under [`COOL_HEADROOM`], for the cool time.
#[derive(Debug)]
struct Governor {
    paused: bool,
    cool_since: Option<std::time::Instant>,
    went_on: Option<std::time::Instant>,
    cool_for: std::time::Duration,
}

impl Governor {
    const fn new() -> Self {
        Governor { paused: false, cool_since: None, went_on: None, cool_for: COOL_FOR }
    }

    /// Takes in `heat` and the forecast `headroom` (NaN: unknown) at `now`; Some(paused) when that changed.
    fn step(&mut self, heat: u8, headroom: f32, now: std::time::Instant) -> Option<bool> {
        if heat >= HOT {
            self.cool_since = None;
            if self.paused {
                return None;
            }
            self.paused = true;
            let soon = self.went_on.is_some_and(|t| now.duration_since(t) < REHEAT);
            self.cool_for = if soon { (self.cool_for * 2).min(COOL_MOST) } else { COOL_FOR };
            return Some(true);
        }
        if !self.paused {
            return None;
        }
        if headroom >= COOL_HEADROOM {
            self.cool_since = None;
            return None;
        }
        let since = *self.cool_since.get_or_insert(now);
        if now.duration_since(since) >= self.cool_for {
            self.paused = false;
            self.cool_since = None;
            self.went_on = Some(now);
            return Some(false);
        }
        None
    }
}

static GOVERNOR: Mutex<Governor> = Mutex::new(Governor::new());

/// Whether the work that can wait stands still for the heat now (see the governor). The log says once when it
/// pauses and once when it goes on.
pub fn held_for_heat() -> bool {
    let heat = heat();
    let headroom = f32::from_bits(HEADROOM.load(Ordering::Relaxed));
    let mut g = GOVERNOR.lock().unwrap_or_else(PoisonError::into_inner);
    match g.step(heat, headroom, std::time::Instant::now()) {
        Some(true) => crate::note(&format!(
            "background work paused: heat level {heat}, {}; goes on after {} s cool",
            heat_told(),
            g.cool_for.as_secs()
        )),
        Some(false) => {
            crate::note(&format!("background work goes on: {} s cool, {}", g.cool_for.as_secs(), heat_told()))
        }
        None => {}
    }
    g.paused
}

/// Whether the phone is quiet enough for work nobody waits on: cool (heat 0), nothing held for heat, no mix.
pub fn idle_and_cool() -> bool {
    !held_for_heat() && heat() == 0 && !mix_under_way()
}

/// How long music has played without a stop; None while none plays.
pub fn music_for() -> Option<std::time::Duration> {
    let at = MUSIC_SINCE.load(Ordering::Relaxed);
    (at != 0).then(|| since_base().saturating_sub(std::time::Duration::from_nanos(at)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_audio_thread_is_put_back_when_its_cores_widen_or_narrow() {
        use super::audio_cores_for as want;
        let (big, spare) = (0b1110_0000, 0b0001_1000);
        assert_eq!(want(0b1111_1111, big, spare), Some(big), "widened in the background");
        assert_eq!(want(0b0000_0111, big, spare), Some(big | spare), "left on the small cores after a resume");
        assert_eq!(want(big, big, spare), None, "on its cores");
        assert_eq!(want(0b111, 0, spare), None, "none known");
        assert_eq!(want(0b0110_0000, big, spare), None, "one core parked: two of its own still run it");
    }

    #[test]
    fn the_audio_thread_borrows_spare_fast_cores_while_its_own_are_parked() {
        use super::audio_cores_for as want;
        let (big, spare) = (0b1110_0000, 0b0001_1000);
        // The owner's log: "runs ... on cores 6" for minutes, a callback 23 of its 24 ms off the CPU.
        assert_eq!(want(0b0100_0000, big, spare), Some(big | spare), "two of three parked");
        assert_eq!(want(0b0101_1000, big, spare), None, "borrowing already");
        assert_eq!(want(0b0001_1000, big, spare), None, "all its own parked, on the spare ones");
        assert_eq!(want(0b0111_1000, big, spare), Some(big), "its cores awake again: back to them");
        assert_eq!(want(0b0100_0000, big, 0), None, "no spare fast core: it stays on its own");
        assert_eq!(want(0b1000_0000, 0b1000_0000, spare), None, "a single audio core is all it has");
        assert_eq!(super::spare_cores(0b0001_1111, 0b0000_0111), 0b0001_1000);
        assert_eq!(super::spare_cores(0b0001_1111, 0), 0, "all cores alike");
    }

    #[test]
    fn stems_rest_while_heat_holds_the_player_page_unless_a_mix_is_near() {
        assert!(!stems_wait(true, false, false), "not held: stems go on");
        assert!(stems_wait(true, true, false), "held: they wait");
        assert!(!stems_wait(true, true, true), "a mix within a minute takes them");
        assert!(!stems_wait(false, true, false), "the DJ view waits on them");
    }

    #[test]
    fn the_next_songs_beats_come_first_then_its_stems_and_lyrics_last_and_only_when_cool() {
        use super::{KINDS, Work, check_may_start, outranked};
        let waits = |w: &[Work]| {
            let mut n = [0u32; KINDS];
            w.iter().for_each(|k| n[*k as usize] += 1);
            n
        };
        // Stems hand on their turn between pieces only to a song's beats, not to words: no ping-pong.
        assert!(outranked(Work::Stems, &waits(&[Work::Beats])));
        assert!(!outranked(Work::Stems, &waits(&[Work::Words])));
        assert!(!outranked(Work::Stems, &waits(&[Work::Stems, Work::Maps])));
        assert!(!outranked(Work::Beats, &waits(&[Work::Stems, Work::Words])), "beats give way to nothing");
        assert!(outranked(Work::Words, &waits(&[Work::Stems])));
        assert!(outranked(Work::Maps, &waits(&[Work::Words])));
        // A lyric check starts only when nothing ranked with or before it holds or waits, cool, no hot mix coming.
        let none = waits(&[]);
        assert!(check_may_start(0, &none, 0, false));
        assert!(check_may_start(0, &none, 1, false));
        assert!(!check_may_start(0, &none, 2, false), "warm: the check waits");
        assert!(!check_may_start(0, &none, 0, true), "a mix coming up hot");
        assert!(!check_may_start(1 << Work::Stems as u32, &none, 0, false), "stems hold the cores");
        assert!(!check_may_start(1 << Work::Beats as u32, &none, 0, false));
        assert!(!check_may_start(0, &waits(&[Work::Beats]), 0, false));
        assert!(!check_may_start(0, &waits(&[Work::Stems]), 0, false));
        assert!(!check_may_start(0, &waits(&[Work::Words]), 0, false), "untimed words go first");
        assert!(check_may_start(1 << Work::Maps as u32, &waits(&[Work::Maps]), 0, false), "maps rank after it");
    }

    #[test]
    fn the_song_flow_mixes_into_next_is_lined_up_while_another_deck_plays() {
        use super::flow_lined_up;
        assert!(flow_lined_up(true, 0b10, 0), "deck 1 plays: deck 0's song is next");
        assert!(!flow_lined_up(true, 0b01, 0), "it plays itself");
        assert!(!flow_lined_up(true, 0, 0), "nothing plays");
        assert!(!flow_lined_up(false, 0b10, 0), "Flow off: the player waits for it to play");
    }

    #[test]
    fn each_turn_tells_its_energy_and_the_total_by_kind() {
        use super::{KINDS, Work, energy_said, joules};
        let mut totals = [0u64; KINDS];
        totals[Work::Beats as usize] = 10_000;
        totals[Work::Stems as usize] = 40_000;
        assert!((joules(&totals) - 100.0).abs() < 1e-3, "50 s at 2 W");
        let said = energy_said(Work::Stems, std::time::Duration::from_secs(40), &totals);
        assert_eq!(
            said,
            "heavy work: stems held the cores 40.0 s, about 80 J; since the start 100 J (beats 20 J, stems 80 J)"
        );
    }

    #[test]
    fn the_governor_pauses_when_hot_and_goes_on_only_once_cool_a_while() {
        use super::{COOL_FOR, Governor};
        let t0 = std::time::Instant::now();
        let s = std::time::Duration::from_secs;
        let n = f32::NAN;
        let mut g = Governor::new();
        assert_eq!(g.step(1, n, t0), None, "warm but not hot: nothing paused");
        assert_eq!(g.step(2, n, t0), Some(true), "hot: paused, said once");
        assert_eq!(g.step(3, n, t0 + s(1)), None);
        assert_eq!(g.step(1, n, t0 + s(2)), None, "just cooled: still paused");
        assert_eq!(g.step(2, n, t0 + s(10)), None, "hot again: the cool time starts over");
        assert_eq!(g.step(1, n, t0 + s(11)), None);
        assert_eq!(g.step(0, n, t0 + s(11) + COOL_FOR - s(1)), None);
        assert_eq!(g.step(1, n, t0 + s(11) + COOL_FOR), Some(false), "cool long enough: goes on");
        assert!(!g.paused);
        assert_eq!(g.step(0, n, t0 + s(100)), None);
    }

    #[test]
    fn the_governor_waits_for_the_forecast_to_cool_too() {
        use super::{COOL_FOR, Governor};
        let t0 = std::time::Instant::now();
        let s = std::time::Duration::from_secs;
        let mut g = Governor::new();
        g.step(2, 0.93, t0);
        assert_eq!(g.step(1, 0.92, t0 + COOL_FOR * 2), None, "light but the forecast near moderate: still paused");
        assert_eq!(g.step(1, 0.86, t0 + COOL_FOR * 2 + s(1)), None, "the cool time starts once the forecast falls");
        assert_eq!(g.step(1, 0.86, t0 + COOL_FOR * 3 + s(1)), Some(false));
    }

    #[test]
    fn work_that_heats_the_phone_again_soon_after_going_on_waits_longer_each_time() {
        use super::{COOL_FOR, COOL_MOST, Governor, REHEAT};
        let s = std::time::Duration::from_secs;
        let mut g = Governor::new();
        let mut t = std::time::Instant::now();
        let cool = |g: &mut Governor, t: &mut std::time::Instant| {
            g.step(2, f32::NAN, *t);
            g.step(1, f32::NAN, *t + s(1));
            *t += s(1) + g.cool_for;
            assert_eq!(g.step(1, f32::NAN, *t), Some(false));
            g.cool_for
        };
        assert_eq!(cool(&mut g, &mut t), COOL_FOR);
        // The owner's log: on after 30 s cool, paused again 20 s later.
        t += s(20);
        assert_eq!(cool(&mut g, &mut t), COOL_FOR * 2, "heated again within two minutes: twice the wait");
        t += s(20);
        assert_eq!(cool(&mut g, &mut t), COOL_FOR * 4);
        for _ in 0..4 {
            t += s(20);
            cool(&mut g, &mut t);
        }
        assert_eq!(g.cool_for, COOL_MOST, "five minutes at most");
        t += REHEAT;
        assert_eq!(cool(&mut g, &mut t), COOL_FOR, "work that ran two minutes without heating it: back to 30 s");
    }

    #[test]
    fn heavy_loads_wait_for_the_first_song_to_play_steadily() {
        use super::{FIRST_SETTLE, steady_enough};
        let s = std::time::Duration::from_secs;
        assert!(!steady_enough(None), "nothing plays yet");
        assert!(!steady_enough(Some(s(4))), "the song has just begun");
        assert!(steady_enough(Some(FIRST_SETTLE)));
        assert!(steady_enough(Some(s(60))));
    }

    use super::*;

    #[test]
    fn a_forecast_near_throttling_backs_off_before_the_status_rises() {
        assert_eq!(with_headroom(0, f32::NAN), 0);
        assert_eq!(with_headroom(1, 0.5), 1);
        assert_eq!(with_headroom(0, NEAR_THROTTLE), HOT);
        assert_eq!(with_headroom(3, 0.9), 3);
        assert_eq!(with_headroom(1, 0.86), 1);
    }

    #[test]
    #[cfg_attr(miri, ignore = "matches the library's floats to the bit, which Miri varies on purpose")]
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
        assert!(!song_held_for_heat(2, 0b01, 1, true, 0), "a phone only warm holds nothing back");
        assert!(!song_held_for_heat(3, 0b10, 1, true, 0), "the song heard goes on");
        assert!(!song_held_for_heat(3, 0, 1, true, 0), "with nothing playing the DJ waits for it");
        assert!(song_held_for_heat(3, 0b01, 1, false, 0));
        assert!(song_held_for_heat(4, 0b01, 1, true, 600), "in the player page it waits as long as it is hot");
        assert!(!song_held_for_heat(4, 0b01, 1, false, LONGEST), "in the DJ view no later than a minute");
        let levels = std::cell::RefCell::new(vec![2, 3, 4, 3]);
        let heat = || levels.borrow_mut().pop().unwrap();
        let mut said = Vec::new();
        assert!(hold(1, "beats", heat, || 0b01, || true, || true, || {}, |l: &str| said.push(l.to_owned())));
        assert!(levels.borrow().is_empty(), "held until level 2");
        assert_eq!(said.len(), 2);
        assert!(said[0].contains("held back: heat level 3") && said[1].contains("goes on after 3 s"), "{said:?}");
        let mut said = 0;
        hold(0, "beats", || 2, || 0b01, || true, || true, || panic!("not held"), |_: &str| said += 1);
        assert_eq!(said, 0);
        // In the DJ view a phone that stays very warm does not hold it for ever.
        let pauses = std::cell::Cell::new(0);
        hold(1, "beats", || 4, || 0b01, || false, || true, || pauses.set(pauses.get() + 1), |_: &str| {});
        assert_eq!(pauses.get(), LONGEST);
        // In the player page it waits on, until the song it is for leaves.
        let pauses = std::cell::Cell::new(0);
        let wanted = || pauses.get() < 300;
        let mut said = Vec::new();
        let on = hold(
            1,
            "beats",
            || 4,
            || 0b01,
            || true,
            wanted,
            || pauses.set(pauses.get() + 1),
            |l: &str| said.push(l.to_owned()),
        );
        assert!(!on && pauses.get() == 300 && said[1].contains("dropped after 300 s"), "{said:?}");
    }

    #[test]
    fn a_song_skipped_quickly_costs_nothing_in_the_player_page() {
        let s = std::time::Duration::from_secs;
        assert!(settled(false, None), "the DJ view never waits");
        assert!(!settled(true, None), "just loaded");
        assert!(!settled(true, Some(s(2))), "played two seconds");
        assert!(settled(true, Some(s(5))), "played long enough");
        assert!(!played_enough(true, Some(s(10)), s(15)), "beats wait for 15 s in the player");
        assert!(played_enough(true, Some(s(15)), s(15)));
        assert!(played_enough(false, None, s(15)), "not in the DJ view");
    }

    #[test]
    fn beats_and_stems_share_the_turn_only_while_paired() {
        let turns = Turns::default();
        let mut said = Vec::new();
        assert!(turns.take_paired(Work::Stems, || true, || true, |_| ()));
        assert!(turns.take_paired(Work::Beats, || true, || true, |l| said.push(l.to_owned())), "joins the stems");
        assert!(said[0].contains("beside"));
        let asked = std::sync::atomic::AtomicU32::new(0);
        let once = || asked.fetch_add(1, Ordering::Relaxed) < 1;
        assert!(!turns.take_paired(Work::Words, || true, once, |_| ()), "words never join");
        turns.give(Work::Beats);
        turns.give(Work::Stems);
        assert!(turns.take_paired(Work::Beats, || false, || true, |_| ()));
        asked.store(0, Ordering::Relaxed);
        let once = || asked.fetch_add(1, Ordering::Relaxed) < 1;
        assert!(!turns.take_paired(Work::Stems, || false, once, |_| ()), "not paired: one at a time");
    }

    #[test]
    fn work_the_owner_waits_on_rests_only_when_severely_hot() {
        let mut pace = Pace::new("stems");
        pace.set_urgent(true);
        let piece = std::time::Duration::from_millis(100);
        let mut slept = std::time::Duration::ZERO;
        assert!(pace.step(piece, true, || 2, || true, |d| slept += d, |_| ()));
        assert!(slept.is_zero(), "warm: no rest");
        assert!(pace.step(piece, true, || SEVERE, || true, |d| slept += d, |_| ()));
        assert!(!slept.is_zero(), "severe: rests");
    }

    #[test]
    fn rests_keep_work_to_the_heats_share_of_a_core() {
        let piece = std::time::Duration::from_millis(100);
        let share = |h, w| rest_for(piece, h, w).map(|r| piece.as_secs_f64() / (piece + r).as_secs_f64());
        assert_eq!(share(0, false), Some(1.0));
        assert_eq!(share(1, false), Some(0.5));
        assert_eq!(share(2, false), Some(0.25));
        assert_eq!(share(3, false), None, "nobody waits: none at all");
        assert_eq!(share(4, false), None);
        assert_eq!(share(4, true), Some(0.25), "the owner waits: a quarter");
    }

    /// Runs a job of `pieces` pieces through a pace with the heat levels `levels` (one asked per look), and
    /// counts the pieces run, the seconds held and the lines said.
    fn paced_job(pieces: u32, levels: &[u8], waited_for: bool, leaves_after: u32) -> (u32, u32, Vec<String>) {
        let levels = std::cell::RefCell::new(levels.iter().rev().copied().collect::<Vec<_>>());
        let heat = || {
            let mut l = levels.borrow_mut();
            if l.len() > 1 { l.pop().unwrap() } else { l[0] }
        };
        let (ran, held) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
        let mut said = Vec::new();
        let mut pace = Pace::new("beats");
        let piece = std::time::Duration::from_millis(100);
        while ran.get() < pieces {
            ran.set(ran.get() + 1);
            let wanted = || held.get() < leaves_after;
            let sleep = |d: std::time::Duration| {
                if d == HELD_POLL {
                    held.set(held.get() + 1);
                }
            };
            if !pace.step(piece, waited_for, heat, wanted, sleep, |l: &str| said.push(l.to_owned())) {
                break;
            }
        }
        pace.rested = std::time::Duration::ZERO;
        pace.held = std::time::Duration::ZERO;
        (ran.get(), held.get(), said)
    }

    #[test]
    fn hot_work_nobody_waits_for_is_held_and_goes_on_where_it_stopped() {
        let (ran, held, said) = paced_job(5, &[0, 4, 4, 4, 1], false, u32::MAX);
        assert_eq!(ran, 5, "every piece ran once: nothing was started again from zero");
        assert_eq!(held, 3, "held while the phone was at level 4");
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].contains("held at heat level 4") && said[1].contains("goes on after 3000 ms"), "{said:?}");
        let (ran, held, said) = paced_job(5, &[4], true, u32::MAX);
        assert_eq!((ran, held, said.len()), (5, 0, 0), "work the owner waits for is only slowed");
        let (ran, held, _) = paced_job(5, &[4], false, 7);
        assert_eq!((ran, held), (1, 7), "the song left while held: no more pieces run");
        let (ran, held, said) = paced_job(5, &[0], false, u32::MAX);
        assert_eq!((ran, held, said.len()), (5, 0, 0), "a cool phone runs it straight through");
    }

    #[test]
    fn stems_wait_for_the_dj_view_and_none_are_made_for_a_song_that_left() {
        let mut said: Vec<String> = Vec::new();
        let looks = std::cell::Cell::new(0);
        let asked = || looks.get() >= 3;
        let made =
            until_asked(1, "stems", asked, || true, || looks.set(looks.get() + 1), |l: &str| said.push(l.into()));
        assert!(made && looks.get() == 3, "made once the DJ view is up");
        assert!(said[0].contains("wait for the DJ view") && said[1].contains("the DJ view is up"), "{said:?}");
        let mut said: Vec<String> = Vec::new();
        let looks = std::cell::Cell::new(0);
        let wanted = || looks.get() < 10;
        let made =
            until_asked(1, "stems", || false, wanted, || looks.set(looks.get() + 1), |l: &str| said.push(l.into()));
        assert!(!made && said[1].contains("never made"), "{said:?}");
        let mut said = 0;
        assert!(until_asked(0, "stems", || true, || true, || panic!("no wait"), |_: &str| said += 1) && said == 0);
    }

    #[test]
    fn work_waits_while_the_app_is_away_and_a_refused_piece_is_tried_once_more() {
        let gone = times_away();
        set_away(true);
        assert_eq!(times_away(), gone + 1);
        let waiter = std::thread::spawn(|| {
            pause_while_away("stems");
            times_away()
        });
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!waiter.is_finished(), "paused while away");
        set_away(false);
        assert_eq!(waiter.join().unwrap(), gone + 1);
        assert!(try_piece_again(0) && !try_piece_again(1));
    }

    #[cfg_attr(miri, ignore = "times its wait on the wall clock, which Miri runs far slower")]
    #[test]
    fn queued_work_for_a_song_that_left_never_starts() {
        let turns = std::sync::Arc::new(Turns::default());
        turns.take_noting(Work::Words, || true, |_| ());
        let left = std::sync::Arc::new(AtomicBool::new(false));
        let ran = std::sync::Arc::new(AtomicBool::new(false));
        let (theirs, gone, did) = (turns.clone(), left.clone(), ran.clone());
        let queued = std::thread::spawn(move || {
            if theirs.take_noting(Work::Beats, || !gone.load(Ordering::Relaxed), |_| ()) {
                did.store(true, Ordering::Relaxed);
                theirs.give_all();
            }
        });
        while turns.state.lock().unwrap().1[Work::Beats as usize] == 0 {
            std::thread::yield_now();
        }
        left.store(true, Ordering::Relaxed);
        let began = std::time::Instant::now();
        queued.join().unwrap();
        assert!(began.elapsed() < std::time::Duration::from_secs(1), "dropped out within a poll");
        assert!(!ran.load(Ordering::Relaxed));
        assert_eq!(turns.state.lock().unwrap().1, [0; KINDS], "no longer counted as waiting");
        turns.give_all();
        assert!(turns.take_noting(Work::Stems, || true, |_| ()), "the next one goes");
    }

    #[test]
    fn work_asking_again_under_its_own_turn_goes_on() {
        std::thread::spawn(|| {
            let outer = turn_while(Work::Words, || true).unwrap();
            assert!(outer.as_ref().is_some_and(|t| t.0));
            let inner = turn(Work::Words);
            assert!(inner.as_ref().is_some_and(|t| !t.0), "no second turn, no deadlock");
            drop(inner);
            assert!(HOLDS.with(Cell::get));
            drop(outer);
            assert!(!HOLDS.with(Cell::get));
            assert!(turn_while(Work::Words, || false).is_none(), "a song left takes no turn");
        })
        .join()
        .unwrap();
    }

    #[test]
    fn the_beats_go_before_the_stems_the_words_and_the_song_maps() {
        let turns = std::sync::Arc::new(Turns::default());
        let order = std::sync::Arc::new(Mutex::new(Vec::new()));
        turns.take_noting(Work::Words, || true, |_| ());
        let waiting: Vec<_> = [Work::Maps, Work::Stems, Work::Words, Work::Beats]
            .into_iter()
            .map(|work| {
                let (theirs, order) = (turns.clone(), order.clone());
                let thread = std::thread::spawn(move || {
                    theirs.take_noting(work, || true, |_| ());
                    order.lock().unwrap().push(work);
                    theirs.give_all();
                });
                while turns.state.lock().unwrap().1[work as usize] == 0 {
                    std::thread::yield_now();
                }
                thread
            })
            .collect();
        assert!(order.lock().unwrap().is_empty(), "one at a time");
        turns.give_all();
        waiting.into_iter().for_each(|t| t.join().unwrap());
        assert_eq!(*order.lock().unwrap(), [Work::Beats, Work::Stems, Work::Words, Work::Maps]);
    }

    #[test]
    fn work_that_waited_says_how_long_and_behind_what() {
        let turns = Turns::default();
        let mut said = Vec::new();
        assert!(turns.take_noting(Work::Beats, || true, |l| said.push(l.to_owned())));
        assert!(said.is_empty(), "nothing was ahead");
        turns.give_all();
        turns.take_noting(Work::Stems, || true, |_| ());
        let asked = std::sync::atomic::AtomicU32::new(0);
        // Given up once asked twice: it waited behind the stems and never started.
        let took = turns.take_noting(Work::Maps, || asked.fetch_add(1, Ordering::Relaxed) < 1, |l| said.push(l.into()));
        assert!(!took);
        assert!(said.is_empty(), "work that never started says nothing here");
        let done = std::sync::Arc::new(turns);
        let theirs = done.clone();
        let waiter = std::thread::spawn(move || {
            let mut said = Vec::new();
            theirs.take_noting(Work::Maps, || true, |l| said.push(l.to_owned()));
            said
        });
        while done.state.lock().unwrap().1[Work::Maps as usize] == 0 {
            std::thread::yield_now();
        }
        done.give_all();
        let said = waiter.join().unwrap();
        assert_eq!(said.len(), 1);
        assert!(said[0].starts_with("heavy work: song maps starts after "), "{}", said[0]);
        assert!(said[0].ends_with("waiting for its turn, behind stems"), "{}", said[0]);
    }

    #[test]
    fn work_in_the_dj_view_never_waits_for_its_two_decks_to_stop() {
        assert!(!mixing(false, 0b11), "the DJ view may play two decks for an hour");
    }

    #[test]
    fn work_pauses_while_two_decks_sound_and_goes_on_after() {
        assert!(!mixing(true, 0b01) && mixing(true, 0b11) && mixing(true, 0b1010));
        let left = std::cell::Cell::new(3);
        let mix = || left.get() > 0;
        let mut said = Vec::new();
        let go = wait_out_mix("beats", mix, || true, |_| left.set(left.get() - 1), |l: &str| said.push(l.to_owned()));
        assert!(go);
        assert_eq!(
            said,
            [
                "beats paused: a mix or a scratch is under way",
                "beats goes on after 3000 ms paused for the mix or scratch"
            ]
        );
        let gone = wait_out_mix("stems", || true, || false, |_| (), |_: &str| ());
        assert!(!gone, "a song that left during the mix is let go");
        assert!(wait_out_mix("stems", || false, || true, |_| unreachable!(), |_: &str| unreachable!()));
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
        let small = small_cores(&speeds);
        assert_eq!(small, 0b0000_0111);
        assert_eq!(small_cores(&[1000; 4]), 0);
        assert_eq!(heat_cores(0, background, small), background, "cool: the background cores");
        assert_eq!(heat_cores(1, background, small), small, "warm: the small cores");
        assert_eq!(heat_cores(4, background, 0), background, "no small cores known");
    }

    #[test]
    fn cores_are_told_apart_past_a_switched_off_core_and_at_the_same_clock() {
        // Unisoc T606: two big and six little cores, all at 1.6 GHz, told apart only by their capacity.
        let t606 = |c: usize, f: &str| match (c, f) {
            (0..=5, "cpu_capacity") => Some(512),
            (6..=7, "cpu_capacity") => Some(1024),
            (0..=7, _) => Some(1_612_800),
            _ => None,
        };
        let speeds = core_speeds(t606);
        assert_eq!(split_cores(&speeds), (0b1000_0000, 0b0111_1111));
        assert_eq!(small_cores(&speeds), 0b0011_1111);
        // Core 2 switched off: the big cores after it are still found, and core 2 is in neither set.
        let off = |c: usize, f: &str| match (c, f) {
            (2, _) | (_, "cpu_capacity") => None,
            (0..=3, _) => Some(1_800_000),
            (4..=7, _) => Some(2_400_000),
            _ => None,
        };
        let speeds = core_speeds(off);
        assert_eq!(speeds, [1_800_000, 1_800_000, 0, 1_800_000, 2_400_000, 2_400_000, 2_400_000, 2_400_000]);
        assert_eq!(split_cores(&speeds), (0b1100_0000, 0b0011_1011));
        assert_eq!(small_cores(&speeds), 0b0000_1011);
    }

    #[test]
    #[cfg_attr(miri, ignore = "matches the library's floats to the bit, which Miri varies on purpose")]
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

    #[test]
    fn a_scratch_pauses_heavy_work_but_not_for_ever() {
        let s = std::time::Duration::from_secs;
        assert!(!scratching(None));
        assert!(scratching(Some(s(0))));
        assert!(scratching(Some(s(29))));
        assert!(!scratching(Some(s(30))), "a deck left scratching lets the work go on");
    }
}
