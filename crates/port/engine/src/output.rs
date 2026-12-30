//! Sends the engine's mixes to output devices with cpal, as a list of routes: each route takes the master, headphone (cue) or booth mix, or one deck or the sampler on its own, to a pair of channels on a device. Without a usable device (a headless machine, CI) the engine runs on a timer instead, so everything except the sound itself keeps working. The master route's
//! device runs the engine in its callback. Other devices are fed through ring buffers; each plays its ring through a resampler bent by a few parts per million to hold the ring's fill steady (see [`crate::drift`]), so devices with their own crystals stay together to the sample, nothing dropped or doubled. A device other than the clock's that goes away leaves the rest playing, and joins in again once it is back. The microphone and auxiliary inputs come in the same way, from input devices: each device is opened once, with every channel its inputs take, and its callback queues each input's
//! frames for the engine (see [`crate::inputs`]). Some drivers (ASIO, ALSA `hw:`) refuse a second stream on a device, and two streams on one device drift apart. [`Health`] keeps watch: how much of each buffer the engine takes, the dropouts the device reports or that show as late callbacks, and a device that goes away, which is reopened once it is back.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, ErrorKind, FromSample, SampleFormat, SizedSample, SupportedBufferSize};
use djsugar_control::{ControlHandle, ControlRegistry};

use crate::dsp::Dither;
use crate::engine::{Engine, MIX_CHANNELS};
use crate::inputs::{AUXILIARIES, GROOVE_BOX, InputFeed, MICROPHONE, NUM_AUXILIARIES, NUM_INPUTS};

/// What an output plays, each a stereo pair of the buffer the engine
/// renders: the mixes, or one deck or the sampler on its own (for a DAW or
/// an external mixer; what they carry is `[Master],deck_tap`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Master,
    Headphones,
    Booth,
    Deck1,
    Deck2,
    Deck3,
    Deck4,
    Sampler,
}

impl Role {
    pub const ALL: [Role; 8] = [
        Role::Master,
        Role::Headphones,
        Role::Booth,
        Role::Deck1,
        Role::Deck2,
        Role::Deck3,
        Role::Deck4,
        Role::Sampler,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Role::Master => "master",
            Role::Headphones => "headphones",
            Role::Booth => "booth",
            Role::Deck1 => "deck1",
            Role::Deck2 => "deck2",
            Role::Deck3 => "deck3",
            Role::Deck4 => "deck4",
            Role::Sampler => "sampler",
        }
    }

    pub fn from_name(name: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|r| r.name() == name)
    }

    /// One deck or the sampler on its own, not a mix.
    pub fn is_tap(self) -> bool {
        self.source() * 2 >= MIX_CHANNELS
    }

    /// Its pair in the engine's buffer: the sampler's comes after every deck's, not only the four routable here.
    fn source(self) -> usize {
        match self {
            Role::Sampler => MIX_CHANNELS / 2 + crate::NUM_DECKS,
            _ => self as usize,
        }
    }
}

/// Channels the engine renders for `setup`: the mixes, and the deck and
/// sampler pairs up to the last one routed. Without deck outputs it is the
/// six of the mixes, so the engine does no tap work at all.
fn render_width(setup: &AudioSetup) -> usize {
    setup.routes.iter().map(|r| 2 * r.role.source() + 2).fold(MIX_CHANNELS, usize::max)
}

/// One output: a mix to channels `2 * pair + 1` and `2 * pair + 2` of the
/// device called `device` (empty for the system default).
#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    pub role: Role,
    pub device: String,
    pub pair: u16,
}

/// The engine's inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputRole {
    /// Mono: one channel of the device, heard in both sides.
    Microphone,
    /// Stereo by default (a pair of channels), or mono. Up to eight, the
    /// Mixer deck's strips.
    Auxiliary,
    Auxiliary2,
    Auxiliary3,
    Auxiliary4,
    Auxiliary5,
    Auxiliary6,
    Auxiliary7,
    Auxiliary8,
}

impl InputRole {
    pub const ALL: [InputRole; 9] = [
        InputRole::Microphone,
        InputRole::Auxiliary,
        InputRole::Auxiliary2,
        InputRole::Auxiliary3,
        InputRole::Auxiliary4,
        InputRole::Auxiliary5,
        InputRole::Auxiliary6,
        InputRole::Auxiliary7,
        InputRole::Auxiliary8,
    ];

    /// The auxiliary inputs, in order.
    pub const AUXILIARIES: [InputRole; NUM_AUXILIARIES] = [
        InputRole::Auxiliary,
        InputRole::Auxiliary2,
        InputRole::Auxiliary3,
        InputRole::Auxiliary4,
        InputRole::Auxiliary5,
        InputRole::Auxiliary6,
        InputRole::Auxiliary7,
        InputRole::Auxiliary8,
    ];

    pub fn name(self) -> &'static str {
        match self {
            InputRole::Microphone => "microphone",
            InputRole::Auxiliary => "auxiliary",
            InputRole::Auxiliary2 => "auxiliary2",
            InputRole::Auxiliary3 => "auxiliary3",
            InputRole::Auxiliary4 => "auxiliary4",
            InputRole::Auxiliary5 => "auxiliary5",
            InputRole::Auxiliary6 => "auxiliary6",
            InputRole::Auxiliary7 => "auxiliary7",
            InputRole::Auxiliary8 => "auxiliary8",
        }
    }

    pub fn from_name(name: &str) -> Option<InputRole> {
        InputRole::ALL.into_iter().find(|r| r.name() == name)
    }

    /// Its input in the engine (see [`crate::inputs`]).
    pub fn index(self) -> usize {
        match self.aux_number() {
            Some(n) => AUXILIARIES[n - 1],
            None => MICROPHONE,
        }
    }

    /// 1 for the first auxiliary input to 8 for the last; none for the
    /// microphone.
    pub fn aux_number(self) -> Option<usize> {
        InputRole::AUXILIARIES.iter().position(|r| *r == self).map(|n| n + 1)
    }

    /// Whether it can take one channel or two (the auxiliary inputs).
    pub fn can_be_stereo(self) -> bool {
        self != InputRole::Microphone
    }
}

/// One input: from channel `channel + 1` of the device called `device`
/// (empty for the system default), and for a stereo input the channel after.
#[derive(Clone, Debug, PartialEq)]
pub struct InputRoute {
    pub role: InputRole,
    pub device: String,
    pub channel: u16,
    /// An auxiliary input taking one channel, heard in both sides. The
    /// microphone is always mono.
    pub mono: bool,
}

impl InputRoute {
    /// Channels it takes from the device.
    pub fn channels(&self) -> u16 {
        if self.mono || !self.role.can_be_stereo() { 1 } else { 2 }
    }
}

/// The routes in use, in the order the settings show them, and how the
/// devices run.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioSetup {
    pub routes: Vec<Route>,
    /// At most one for each input role; the first counts.
    pub inputs: Vec<InputRoute>,
    /// The rate to run at, if the clock device can; else the device's own.
    /// Read when the engine starts.
    pub sample_rate: Option<u32>,
    /// Frames per audio callback, within what each device allows; else the
    /// device's default. Smaller is less delay but more risk of dropouts.
    pub buffer_frames: Option<u32>,
    /// A hardware mixer does the mixing (`[Master],external_mixer`): the
    /// master and booth routes are left out, as they would be silent, so
    /// their channels are free for decks.
    pub external_mixer: bool,
    /// The device whose crystal the others follow; `None` picks one (see [`clock_device`]).
    pub clock: Option<String>,
}

impl AudioSetup {
    /// The routes that play: all of them, or without master and booth for
    /// an external mixer.
    pub fn in_use(&self, route: &Route) -> bool {
        !(self.external_mixer && matches!(route.role, Role::Master | Role::Booth))
    }
}

impl Default for AudioSetup {
    /// The master mix on the system's default device.
    fn default() -> Self {
        Self {
            routes: vec![Route { role: Role::Master, device: String::new(), pair: 0 }],
            inputs: Vec::new(),
            sample_rate: None,
            buffer_frames: None,
            external_mixer: false,
            clock: None,
        }
    }
}

/// Sample rates offered in the settings.
pub const SAMPLE_RATES: [u32; 4] = [44_100, 48_000, 88_200, 96_000];
/// Buffer sizes offered in the settings, in frames.
pub const BUFFER_SIZES: [u32; 6] = [64, 128, 256, 512, 1024, 2048];

/// How the audio keeps up, as `[App],audio_latency_*` controls (for
/// the settings and controller mappings), and whether an output device went
/// away.
pub(crate) struct Health {
    /// Percent of the buffer's time the slowest callback of the last half
    /// second took to render. Over 100 the device runs dry.
    usage: ControlHandle,
    /// The highest `usage` since the outputs opened.
    peak: ControlHandle,
    /// On for half a second after a dropout.
    overload: ControlHandle,
    /// Dropouts since the start: callbacks that took longer than their
    /// buffer, came late, or that the device reported (xruns).
    overloads: ControlHandle,
    /// The dropouts by what showed them: a callback longer than its buffer, one that came late, the device's word.
    slow: ControlHandle,
    late: ControlHandle,
    device: ControlHandle,
    /// Callbacks, the audio they made and the time they took, in microseconds, since the outputs opened: for the log.
    calls: ControlHandle,
    made_us: ControlHandle,
    busy_us: ControlHandle,
    /// The core the last callback ran on, one up; 0 where unknown.
    core: ControlHandle,
    /// The slowest callback since the log last read it, in microseconds, and the core it ran on (one up): the log
    /// zeroes it as it reads, so a dropout's line says what the audio thread did around it.
    slowest: ControlHandle,
    slowest_core: ControlHandle,
    /// An output stream reported its device gone or its stream invalid.
    pub(crate) lost: AtomicBool,
    /// The system refused the audio thread real-time priority.
    realtime_denied: AtomicBool,
    /// The slowest callback longer than its buffer since the log last told of one.
    slow_record: SlowRecord,
    /// How the audio thread is scheduled, as it last found (see `Standing`); 0 until it has called back.
    standing: AtomicU64,
    standing_cores: AtomicU64,
}

/// What a callback longer than its buffer spent its time on, to say in the log what held the sound up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Slow {
    /// The callback, its buffer, and the time the thread was on a core in it, in microseconds.
    took_us: u64,
    burst_us: u64,
    cpu_us: Option<u64>,
    /// The engine's share, and of it, commands (a track put on or off a deck) and the decks.
    engine_us: u64,
    commands_us: u64,
    decks_us: u64,
    /// Page faults the thread took since the callback before: major ones waited on storage or compressed memory.
    major_faults: u64,
    minor_faults: u64,
    /// Decks given other audio in it, a bit each; things let go of on the audio thread.
    swapped: u8,
    freed: u8,
    /// The core it ended on, one up; 0 where unknown.
    core: u64,
}

/// Fixed slots the callback writes a [`Slow`] into without locking; the log reads them now and then. An odd
/// `seq` means a write is under way.
#[derive(Default)]
struct SlowRecord {
    seq: AtomicU64,
    slots: [AtomicU64; 12],
}

impl SlowRecord {
    /// Keeps `slow` if it took longer than the one kept. Only the audio thread calls it.
    fn offer(&self, slow: &Slow) {
        if slow.took_us <= self.slots[0].load(Ordering::Relaxed) {
            return;
        }
        let flags = u64::from(slow.swapped) | u64::from(slow.freed) << 8;
        let values = [
            slow.took_us,
            slow.burst_us,
            slow.cpu_us.unwrap_or(u64::MAX),
            slow.engine_us,
            slow.commands_us,
            slow.decks_us,
            slow.major_faults,
            slow.minor_faults,
            flags,
            slow.core,
            0,
            0,
        ];
        self.seq.fetch_add(1, Ordering::AcqRel);
        for (slot, v) in self.slots.iter().zip(values) {
            slot.store(v, Ordering::Relaxed);
        }
        self.seq.fetch_add(1, Ordering::AcqRel);
    }

    /// The callback kept, emptying the slots; `None` without one, or while the audio thread writes.
    fn take(&self) -> Option<Slow> {
        let before = self.seq.load(Ordering::Acquire);
        if before % 2 == 1 {
            return None;
        }
        let v: [u64; 12] = std::array::from_fn(|k| self.slots[k].load(Ordering::Relaxed));
        if v[0] == 0 || self.seq.load(Ordering::Acquire) != before {
            return None;
        }
        // A slower one written meanwhile stays for next time.
        if self.slots[0].compare_exchange(v[0], 0, Ordering::AcqRel, Ordering::Relaxed).is_err() {
            return None;
        }
        Some(Slow {
            took_us: v[0],
            burst_us: v[1],
            cpu_us: (v[2] != u64::MAX).then_some(v[2]),
            engine_us: v[3],
            commands_us: v[4],
            decks_us: v[5],
            major_faults: v[6],
            minor_faults: v[7],
            swapped: v[8] as u8,
            freed: (v[8] >> 8) as u8,
            core: v[9],
        })
    }
}

impl Slow {
    /// The log's sentence for it.
    fn say(&self) -> String {
        let mut s = format!("audio: a callback took {} us for {} us of sound", self.took_us, self.burst_us);
        let engine = format!(
            "the engine {} us: {} us taking commands, {} us the decks, {} us mixing and effects",
            self.engine_us,
            self.commands_us,
            self.decks_us,
            self.engine_us.saturating_sub(self.commands_us + self.decks_us),
        );
        match self.cpu_us {
            Some(cpu) => {
                s += &format!(": {} us off the CPU, {cpu} us on it ({engine})", self.took_us.saturating_sub(cpu));
            }
            None => s += &format!(" ({engine})"),
        }
        s += &format!(", {} major and {} minor page faults", self.major_faults, self.minor_faults);
        for d in (0..8).filter(|d| self.swapped >> d & 1 == 1) {
            s += &format!(", deck {} given other audio", d + 1);
        }
        if self.freed > 0 {
            s += &format!(", {} songs let go of on the audio thread", self.freed);
        }
        if let Some(core) = self.core.checked_sub(1) {
            s += &format!(", on core {core}");
        }
        s
    }
}

/// The monotonic clock's time in ns, the clock of Android's audio and display timestamps. A `timespec` is 32
/// bits wide on 32-bit phones, so it is widened before the seconds are scaled, which would overflow after two.
#[cfg(unix)]
pub fn monotonic_ns() -> i64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `t` is a timespec to write the time into.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    let secs = u64::try_from(t.tv_sec).unwrap_or(0);
    let nanos = u32::try_from(t.tv_nsec).unwrap_or(0);
    i64::try_from(std::time::Duration::new(secs, nanos).as_nanos()).unwrap_or(i64::MAX)
}

/// The calling thread's time on a core so far, in nanoseconds; `None` where the system doesn't say.
pub fn thread_cpu_ns() -> Option<u64> {
    #[cfg(unix)]
    {
        let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: `t` is a timespec to write the time into.
        let ok = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) } == 0;
        ok.then(|| t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64)
    }
    // Windows counts a thread's time in its scheduler's ticks (15.6 ms), so a measure needs tens of milliseconds of
    // work to read true; it still leaves out the time other threads and processes took the core.
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::FILETIME;
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut made, mut ended, mut kernel, mut user) = (zero, zero, zero, zero);
        // SAFETY: the pseudo handle of the calling thread, and four FILETIMEs to write the times into.
        let ok = unsafe {
            windows_sys::Win32::System::Threading::GetThreadTimes(
                windows_sys::Win32::System::Threading::GetCurrentThread(),
                &mut made,
                &mut ended,
                &mut kernel,
                &mut user,
            )
        } != 0;
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        // FILETIMEs count 100 ns.
        ok.then(|| (ticks(kernel) + ticks(user)) * 100)
    }
    #[cfg(not(any(unix, windows)))]
    None
}

/// Runs the engine once over silence on a thread of its own while the outputs still rest, and says what it took:
/// the sound's first callbacks then find its memory touched and its code read in, and run as the later ones.
fn warm_up(engine: Arc<Mutex<Engine>>, width: usize) {
    let warm = move || {
        let (began, faults) = (Instant::now(), thread_faults());
        let Ok(mut e) = engine.lock() else { return };
        e.warm_up(width);
        let now = thread_faults();
        crate::note(&format!(
            "the engine warmed up in {} ms before the sound's first callback: {} major and {} minor page faults",
            began.elapsed().as_millis(),
            now.0 - faults.0,
            now.1 - faults.1
        ));
    };
    if let Err(e) = std::thread::Builder::new().name("engine-warm".into()).spawn(warm) {
        crate::note(&format!("the engine was not warmed up before the sound's first callback: {e}"));
    }
}

/// The page faults the calling thread has taken, major and minor; nought where the system doesn't say.
pub(crate) fn thread_faults() -> (u64, u64) {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        // The kernel's value for "the calling thread"; the libc crate names it for Linux, not for Android.
        const RUSAGE_THREAD: libc::c_int = 1;
        // SAFETY: an all-zero rusage is valid, and getrusage only writes the calling thread's counts into it.
        let mut u: libc::rusage = unsafe { std::mem::zeroed() };
        // SAFETY: as above.
        if unsafe { libc::getrusage(RUSAGE_THREAD, &mut u) } == 0 {
            return (u.ru_majflt as u64, u.ru_minflt as u64);
        }
    }
    (0, 0)
}

/// Cores as the log says them: "5-7", "0, 2, 4-6".
fn cores_text(mask: u64) -> String {
    let mut parts = Vec::new();
    let mut c = 0;
    while c < 64 {
        if mask >> c & 1 == 0 {
            c += 1;
            continue;
        }
        let first = c;
        while c < 64 && mask >> c & 1 == 1 {
            c += 1;
        }
        parts.push(if c - 1 == first { format!("{first}") } else { format!("{first}-{}", c - 1) });
    }
    if parts.is_empty() { "any core".into() } else { parts.join(", ") }
}

/// How often the log says the audio thread's cores changed: a phone parks and wakes them every few seconds.
const CORES_EVERY: Duration = Duration::from_secs(60);

/// Whether the audio thread's standing `now` is said in the log, `said` being what it last said, `since` ago:
/// at once when its priority, scheduling or hint session changed, its cores alone at most every [`CORES_EVERY`].
fn standing_news(said: (u64, u64), now: (u64, u64), since: Option<Duration>) -> bool {
    now.0 != 0 && (now.0 != said.0 || (now.1 != said.1 && since.is_none_or(|d| d >= CORES_EVERY)))
}

/// A [`crate::background::Standing`] and the hint session's state, packed for an atomic: 0 is none yet.
fn pack_standing(st: crate::background::Standing, hint: Option<bool>) -> u64 {
    let hint = match hint {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    1 | u64::from(st.realtime) << 1 | hint << 2 | ((st.nice + 64) as u64 & 0xFF) << 8
}

/// The log's sentence for the audio thread's standing, from [`pack_standing`] and its cores.
fn say_standing(packed: u64, cores: u64, asked: Option<(i32, u64)>) -> String {
    let nice = ((packed >> 8) & 0xFF) as i32 - 64;
    let how = if packed >> 1 & 1 == 1 { "real-time scheduling" } else { "normal scheduling" };
    // The cores read are the thread's set less those the system parked; its own not among them were parked, and
    // others among them borrowed while they were.
    let (parked, borrowed) = asked.map_or((0, 0), |(_, c)| if c == 0 { (0, 0) } else { (c & !cores, cores & !c) });
    let asked = match asked {
        Some((n, c)) => format!("asked nice {n} on cores {}, ", cores_text(c)),
        None => String::new(),
    };
    let parked = match (parked, borrowed) {
        (0, _) => String::new(),
        (p, 0) => format!(" ({} parked by the system)", cores_text(p)),
        (p, b) => format!(" ({} parked by the system, so {} borrowed)", cores_text(p), cores_text(b)),
    };
    let hint = match packed >> 2 & 3 {
        2 => "a performance hint session open",
        1 => "no performance hint session (the system gave none)",
        _ => "no performance hint session",
    };
    format!("audio thread: {asked}runs at nice {nice} with {how} on cores {}{parked}; {hint}", cores_text(cores))
}

/// Seconds `usage` is the busy share of, and that `overload` stays on.
const HEALTH_WINDOW: f64 = 0.5;
/// Seconds after the outputs open before callbacks count: devices start
/// unevenly.
const HEALTH_WARMUP: f64 = 1.0;
/// A callback this many buffers after the one before means audio was missed.
const LATE_CALLBACK: f64 = 3.0;
/// Whether the system counts the audio it missed (AAudio, Core Audio on macOS, WASAPI, ASIO, ALSA, PipeWire,
/// JACK). Where it does, slow and late callbacks are near misses its buffer covered, not dropouts.
const DEVICE_COUNTS: bool = !cfg!(target_os = "ios");
/// The least time between log lines about slow callbacks.
const SLOW_EVERY: Duration = Duration::from_secs(2);
/// How often a lost device is looked for.
const RETRY: Duration = Duration::from_secs(2);
/// How long the clock device may go without a callback before it counts as lost.
const STALL: Duration = Duration::from_millis(500);

impl Health {
    pub(crate) fn new(reg: &ControlRegistry) -> Arc<Self> {
        Arc::new(Self {
            usage: reg.indicator("[App]", "audio_latency_usage", 1000.0),
            peak: reg.indicator("[App]", "audio_latency_peak", 1000.0),
            overload: reg.indicator("[App]", "audio_latency_overload", 1.0),
            overloads: reg.indicator("[App]", "audio_latency_overload_count", f64::MAX),
            slow: reg.indicator("[App]", "audio_dropouts_slow", f64::MAX),
            late: reg.indicator("[App]", "audio_dropouts_late", f64::MAX),
            device: reg.indicator("[App]", "audio_dropouts_device", f64::MAX),
            calls: reg.indicator("[App]", "audio_calls", f64::MAX),
            made_us: reg.indicator("[App]", "audio_made_us", f64::MAX),
            busy_us: reg.indicator("[App]", "audio_busy_us", f64::MAX),
            core: reg.indicator("[App]", "audio_core", f64::MAX),
            slowest: reg.indicator("[App]", "audio_slowest_us", f64::MAX),
            slowest_core: reg.indicator("[App]", "audio_slowest_core", f64::MAX),
            lost: AtomicBool::new(false),
            realtime_denied: AtomicBool::new(false),
            slow_record: SlowRecord::default(),
            standing: AtomicU64::new(0),
            standing_cores: AtomicU64::new(0),
        })
    }

    fn count_overload(&self, why: Option<&ControlHandle>) {
        if let Some(why) = why {
            why.set(why.get() + 1.0);
        }
        self.overloads.set(self.overloads.get() + 1.0);
        self.overload.set_bool(true);
    }

    /// An output stream's error callback; `lost` is set when its device went away.
    pub(crate) fn stream_error(&self, err: &cpal::Error, lost: &AtomicBool) {
        match err.kind() {
            // Counted, not logged: this can come from the audio thread.
            ErrorKind::Xrun => self.count_overload(Some(&self.device)),
            ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated => {
                lost.store(true, Ordering::Release);
                crate::note(&format!("audio output lost: {err}"));
            }
            ErrorKind::RealtimeDenied => {
                self.realtime_denied.store(true, Ordering::Relaxed);
                crate::note(&format!("audio output: {err}"));
            }
            _ => crate::note(&format!("audio output error: {err}")),
        }
    }
}

/// Times the clock device's callbacks for [`Health`]. Lives in the callback.
struct Meter {
    health: Arc<Health>,
    /// Seconds of audio rendered since the outputs opened.
    elapsed: f64,
    last: Option<(Instant, f64)>,
    /// The window's time in callbacks, its sound made, and when it began.
    busy: f64,
    made: f64,
    began: Option<Instant>,
    hint: crate::hint::Hint,
    window: f64,
    overload_left: f64,
    /// Whether the thread that calls back was put first in line yet.
    first: bool,
    /// Callbacks until the thread's standing is looked at again.
    recheck: u32,
    /// The thread's page faults after the callback before.
    faults: (u64, u64),
}

/// Fills `out` from whole blocks of `render`: what is left of the last `block` (from `taken` on) first, a new
/// one rendered each time it runs out; a callback of a block or more with none left renders straight into `out`.
#[cfg(any(target_os = "android", test))]
pub(crate) fn reblock(out: &mut [f32], block: &mut [f32], taken: &mut usize, render: &mut impl FnMut(&mut [f32])) {
    if out.len() >= block.len() && *taken == block.len() {
        return render(out);
    }
    let mut done = 0;
    while done < out.len() {
        if *taken == block.len() {
            render(block);
            *taken = 0;
        }
        let n = (block.len() - *taken).min(out.len() - done);
        out[done..done + n].copy_from_slice(&block[*taken..*taken + n]);
        (*taken, done) = (*taken + n, done + n);
    }
}

/// Callbacks between looks at the audio thread's standing: a second or two, so it is off a core the system parks
/// for no longer; a look is two system calls.
const RECHECK: u32 = 64;

impl Meter {
    fn new(health: Arc<Health>) -> Self {
        Self {
            health,
            elapsed: 0.0,
            last: None,
            busy: 0.0,
            made: 0.0,
            began: None,
            window: HEALTH_WINDOW,
            overload_left: 0.0,
            hint: crate::hint::Hint::default(),
            first: false,
            recheck: 0,
            faults: (0, 0),
        }
    }

    /// Raises the audio thread once, as its first callback begins: raised after it, that callback ran its work
    /// at normal priority on any core.
    /// Once per thread: a stream paused and started again may call back on a new thread, which starts low.
    fn raise_once(&mut self) {
        thread_local!(static RAISED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        if !self.first || !RAISED.with(std::cell::Cell::get) {
            self.first = true;
            RAISED.with(|r| r.set(true));
            crate::background::raise_priority();
        }
    }

    /// After a callback that started at `start` (and `cpu`, the thread's time on a core then) and rendered
    /// `period` seconds of audio, of which the engine's time went as `split` says.
    fn measure(&mut self, start: Instant, cpu: Option<u64>, period: f64, split: crate::engine::Split) {
        self.raise_once();
        let now = Instant::now();
        let took = now.duration_since(start);
        let used = took.as_secs_f64() / period;
        let faults = thread_faults();
        if used > 1.0 {
            let us = |ns: u64| ns / 1000;
            self.health.slow_record.offer(&Slow {
                took_us: took.as_micros() as u64,
                burst_us: (period * 1e6) as u64,
                cpu_us: cpu.zip(thread_cpu_ns()).map(|(a, b)| us(b.saturating_sub(a))),
                engine_us: us(split.total_ns),
                commands_us: us(split.commands_ns),
                decks_us: us(split.decks_ns),
                major_faults: faults.0.saturating_sub(self.faults.0),
                minor_faults: faults.1.saturating_sub(self.faults.1),
                swapped: split.swapped,
                freed: split.freed,
                core: core() as u64,
            });
        }
        self.faults = faults;

        let h = &self.health;
        h.calls.set(h.calls.get() + 1.0);
        h.made_us.set(h.made_us.get() + (period * 1e6).round());
        h.busy_us.set(h.busy_us.get() + took.as_micros() as f64);
        // Asked to finish in a third of the period, the system raises the clock before a busy callback, preempted
        // on a slow core, runs out its buffer; asked for the whole period it lets the clock sink until it does.
        self.hint.told(Duration::from_secs_f64(period / 3.0), took);
        if self.recheck == 0 || crate::background::recheck_asked() {
            self.recheck = RECHECK;
            crate::background::keep_audio_cores(crate::background::standing().cores);
            let st = crate::background::standing();
            self.health.standing_cores.store(st.cores, Ordering::Relaxed);
            self.health.standing.store(pack_standing(st, self.hint.is_open()), Ordering::Release);
        }
        self.recheck -= 1;
        h.core.set(core());
        let us = took.as_micros() as f64;
        if us > h.slowest.get() {
            h.slowest.set(us);
            h.slowest_core.set(h.core.get());
        }
        // The phone's own path calls back in bursts, its larger buffer covering the gaps: a gap there is no near miss.
        let bursts = BURSTY.load(Ordering::Relaxed);
        let late = !bursts
            && self.last.is_some_and(|(at, before)| {
                start.duration_since(at).as_secs_f64() > LATE_CALLBACK * before.max(period)
            });
        self.last = Some((start, period));
        self.elapsed += period;
        if self.elapsed < HEALTH_WARMUP {
            return;
        }
        if used > 1.0 || late {
            let why = if late { &self.health.late } else { &self.health.slow };
            why.set(why.get() + 1.0);
            if !DEVICE_COUNTS {
                self.health.count_overload(None);
            }
            self.overload_left = HEALTH_WINDOW;
        } else if self.overload_left > 0.0 {
            self.overload_left -= period;
            if self.overload_left <= 0.0 {
                self.health.overload.set_bool(false);
            }
        }
        // Its time in callbacks over the window's wall time (or sound made, if longer): tiny callbacks, each
        // timed against its own few frames, read 416% while the audio kept up.
        let began = *self.began.get_or_insert(start);
        self.busy += took.as_secs_f64();
        self.made += period;
        self.window -= period;
        if self.window <= 0.0 {
            let wall = now.duration_since(began).as_secs_f64();
            let percent = (self.busy / wall.max(self.made).max(1e-6) * 100.0).round();
            self.health.usage.set(percent);
            if percent > self.health.peak.get() {
                self.health.peak.set(percent);
            }
            (self.busy, self.made, self.began) = (0.0, 0.0, None);
            self.window = HEALTH_WINDOW;
        }
    }
}

/// The core the calling thread runs on, one up; 0 where the system doesn't say.
fn core() -> f64 {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    // SAFETY: sched_getcpu takes nothing and only reads the caller's core.
    return f64::from(unsafe { libc::sched_getcpu() } + 1);
    #[cfg(windows)]
    // SAFETY: GetCurrentProcessorNumber takes nothing and only reads the caller's core.
    return f64::from(unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessorNumber() } + 1);
    #[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
    0.0
}

/// An output device and how many channels it can play.
#[derive(Clone, Debug, PartialEq)]
pub struct OutputDevice {
    pub name: String,
    pub channels: u16,
    /// The callback lengths the device takes, in frames, where it says.
    pub buffer: Option<(u32, u32)>,
}

/// Words in the sound card names of DJ controllers with audio built in.
/// Nearly all of them play the master on outputs 1-2 and the headphones on
/// 3-4.
const CONTROLLER_CARDS: [&str; 16] = [
    "ddj",
    "xdj",
    "mixtrack",
    "kontrol",
    "inpulse",
    "djcontrol",
    "rane",
    "ns4fx",
    "ns6ii",
    "party mix",
    "mc4000",
    "mc6000",
    "mc7000",
    "beatmix",
    "mixon",
    "dj-505",
];

/// A DJ controller's own sound card among `devices`, and the routes it
/// plays: the master on its first pair, the headphones on its second.
/// `None` without one (or with one that has only two outputs).
pub fn controller_routes(devices: &[OutputDevice]) -> Option<Vec<Route>> {
    let card = devices.iter().find(|d| {
        let name = d.name.to_lowercase();
        d.channels >= 4 && CONTROLLER_CARDS.iter().any(|w| name.contains(w))
    })?;
    let route = |role, pair| Route { role, device: card.name.clone(), pair };
    Some(vec![route(Role::Master, 0), route(Role::Headphones, 1)])
}

/// The output devices, for choosing between them.
pub fn output_devices() -> Vec<OutputDevice> {
    if no_audio() {
        return Vec::new();
    }
    let mut list: Vec<OutputDevice> = crate::driver::host()
        .output_devices()
        .into_iter()
        .flatten()
        .map(|d| OutputDevice {
            name: device_name(&d),
            channels: d.supported_output_configs().map(|c| c.map(|r| r.channels()).max().unwrap_or(2)).unwrap_or(2),
            buffer: d.default_output_config().ok().and_then(|c| match *c.buffer_size() {
                SupportedBufferSize::Range { min, max } => Some((min, max)),
                SupportedBufferSize::Unknown => None,
            }),
        })
        .collect();
    list.dedup_by(|a, b| a.name == b.name);
    list
}

/// The input devices, for choosing between them.
pub fn input_devices() -> Vec<OutputDevice> {
    if no_audio() {
        return Vec::new();
    }
    let mut list: Vec<OutputDevice> = crate::driver::host()
        .input_devices()
        .into_iter()
        .flatten()
        .map(|d| OutputDevice {
            name: device_name(&d),
            channels: d.supported_input_configs().map(|c| c.map(|r| r.channels()).max().unwrap_or(1)).unwrap_or(1),
            buffer: None,
        })
        .collect();
    list.dedup_by(|a, b| a.name == b.name);
    list
}

/// The input device called `name`, or the default one for an empty name.
pub(crate) fn find_input(name: &str) -> Option<cpal::Device> {
    if name.is_empty() {
        return crate::driver::host().default_input_device();
    }
    crate::driver::host().input_devices().ok()?.find(|d| device_name(d) == name)
}

/// The system's default output device, by name.
pub fn default_output_device() -> Option<String> {
    if no_audio() {
        return None;
    }
    find("").map(|d| device_name(&d))
}

pub(crate) fn no_audio() -> bool {
    std::env::var_os("DJSUGAR_NO_AUDIO").is_some() || crate::offline::on()
}

pub(crate) fn device_name(d: &cpal::Device) -> String {
    d.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "audio device".into())
}

/// The device called `name`, or the default device for an empty name.
fn find(name: &str) -> Option<cpal::Device> {
    if name.is_empty() {
        return crate::driver::host().default_output_device();
    }
    crate::driver::host().output_devices().ok()?.find(|d| device_name(d) == name)
}

/// The device whose callback runs the engine and whose crystal the others follow: the one picked if a route
/// uses it, else the first wired one a main output plays on (Bluetooth queues a fifth of a second and its clock
/// wanders), else the first main output's, else the first route's, else the system default.
pub fn clock_device(setup: &AudioSetup) -> &str {
    let used = || setup.routes.iter().filter(|r| setup.in_use(r));
    if let Some(r) = setup.clock.as_deref().and_then(|c| used().find(|r| r.device == c)) {
        return &r.device;
    }
    let main = || used().filter(|r| r.role == Role::Master);
    main().find(|r| !wireless(&r.device)).or_else(|| main().next()).or_else(|| used().next()).map_or("", |r| &r.device)
}

/// Whether a device's name says it is wireless, so slow to hear and on a clock of its own.
fn wireless(name: &str) -> bool {
    let name = name.to_lowercase();
    ["bluetooth", "airpods", "a2dp", "buds", "wireless", "bt "].iter().any(|w| name.contains(w))
}

/// Whether a deck or sampler output goes to another device than the
/// master's: each device keeps its own clock, so those outputs can drift
/// apart from the master and from each other by a few samples.
pub fn deck_outputs_split(setup: &AudioSetup) -> bool {
    let clock = clock_device(setup);
    setup.routes.iter().any(|r| r.role.is_tap() && r.device != clock)
}

/// The sample rate the engine runs at: the one chosen if the clock device
/// can play it, else the clock device's own.
pub(crate) fn sample_rate(setup: &AudioSetup) -> f64 {
    if no_audio() {
        return 44_100.0;
    }
    let Some(device) = find(clock_device(setup)).or_else(|| find("")) else {
        return 44_100.0;
    };
    if let Some(rate) = setup.sample_rate
        && config_at(&device, rate as f64, 1).is_some()
    {
        return rate as f64;
    }
    let own = device.default_output_config().map_or(44_100.0, |c| c.sample_rate() as f64);
    unchosen_rate(own, cfg!(target_os = "android"), || config_at(&device, 48_000.0, 1).is_some())
}

/// The rate with none chosen: a phone's own top rate is not its mixer's (the S23U offers 96 kHz over a 48 kHz
/// mixer), so a phone runs at 48 kHz where it takes it, half the work of 96 and no resampling down after.
fn unchosen_rate(own: f64, phone: bool, takes_48k: impl FnOnce() -> bool) -> f64 {
    if phone && own > 48_000.0 && takes_48k() { 48_000.0 } else { own }
}

/// A stream config at `rate` with at least `channels` channels, preferring
/// float samples and the fewest channels.
fn config_at(device: &cpal::Device, rate: f64, channels: u16) -> Option<cpal::SupportedStreamConfig> {
    let mut ranges: Vec<_> = device.supported_output_configs().ok()?.filter(|r| r.channels() >= channels).collect();
    ranges.sort_by_key(|r| (r.sample_format() != SampleFormat::F32, r.channels()));
    ranges.into_iter().find_map(|r| r.try_with_sample_rate(rate as u32))
}

/// The routes going to one device: (engine pair, device pair, route index). The device is `None` while away.
struct DeviceRoutes {
    name: String,
    device: Option<cpal::Device>,
    routes: Vec<(usize, usize, usize)>,
}

/// The most a route can be held back, in seconds: Bluetooth's delay and more.
pub const MAX_ROUTE_DELAY: f64 = 1.0;
/// Each route's hold-back in microseconds, by its place in [`AudioSetup::routes`]: so outputs heard sooner wait
/// for the slowest, and all are heard together.
static ROUTE_DELAYS: [AtomicU32; 16] = [const { AtomicU32::new(0) }; 16];

/// Holds route `i` back by `seconds` (up to [`MAX_ROUTE_DELAY`]); it takes effect at once, without a restart.
pub fn set_route_delay(i: usize, seconds: f64) {
    if let Some(d) = ROUTE_DELAYS.get(i) {
        d.store((seconds.clamp(0.0, MAX_ROUTE_DELAY) * 1e6) as u32, Ordering::Relaxed);
    }
}

/// How long route `i` is held back, in seconds.
pub fn route_delay(i: usize) -> f64 {
    ROUTE_DELAYS.get(i).map_or(0.0, |d| f64::from(d.load(Ordering::Relaxed)) / 1e6)
}

/// Routes being calibrated, as a mask by place in the setup; 0 when none is.
static CALIBRATE: AtomicU32 = AtomicU32::new(0);
/// The engine frame the input began listening at, and the frames the engine has made.
static LISTEN_FROM: AtomicU64 = AtomicU64::new(u64::MAX);
static MADE: AtomicU64 = AtomicU64::new(0);
/// Each route's delay found by the last calibration, in frames as f64 bits; NaN for one not heard.
static FOUND: [AtomicU64; 16] = [const { AtomicU64::new(NOT_HEARD) }; 16];
const NOT_HEARD: u64 = 0x7ff8_0000_0000_0000;

/// Times the routes in `mask` (by place in the setup) all at once through the input `input` (an
/// [`InputRole::index`]): each plays its own probe, staggered, and [`calibration`] gives the result.
pub fn calibrate(controls: &ControlRegistry, mask: u32, input: usize) {
    for f in &FOUND {
        f.store(NOT_HEARD, Ordering::Relaxed);
    }
    LISTEN_FROM.store(u64::MAX, Ordering::Relaxed);
    CALIBRATE.store(mask & 0xffff, Ordering::Relaxed);
    if let Some(c) = controls.get("[Master]", "latency_measure") {
        c.set((input + 1) as f64);
    }
}

/// How many routes are being calibrated: enough probes for the last of them.
pub fn calibrating() -> usize {
    32 - CALIBRATE.load(Ordering::Relaxed).leading_zeros() as usize
}

/// Marks where the input began listening: the start of the engine's current block.
pub(crate) fn listening_from() {
    LISTEN_FROM.store(MADE.load(Ordering::Relaxed), Ordering::Relaxed);
}

/// Finds each calibrated route in `heard` and ends the calibration; true if one was running.
pub(crate) fn calibrated(heard: &[f32], rate: u32) -> bool {
    let mask = CALIBRATE.swap(0, Ordering::Relaxed);
    if mask == 0 {
        return false;
    }
    for (found, at) in FOUND.iter().zip(heard_at(mask, heard, rate)) {
        found.store(at.map_or(NOT_HEARD, f64::to_bits), Ordering::Relaxed);
    }
    true
}

/// Where each route in `mask` is heard in `heard`, in frames after its probe began.
fn heard_at(mask: u32, heard: &[f32], rate: u32) -> Vec<Option<f64>> {
    let step = (crate::round_trip::STAGGER_SECONDS * f64::from(rate)) as usize;
    (0..FOUND.len())
        .map(|i| {
            let probe = (mask >> i & 1 == 1).then(|| crate::round_trip::probe_for(rate, i))?;
            crate::round_trip::delay_fine(&probe, heard.get(i * step..)?)
        })
        .collect()
}

/// The last calibration's delay of each route in seconds, by place in the setup; `None` for one not heard.
/// The input's own delay is in all of them, so only their differences count.
pub fn calibration(rate: f64) -> Vec<Option<f64>> {
    FOUND.iter().map(|f| Some(f64::from_bits(f.load(Ordering::Relaxed)) / rate).filter(|f| !f.is_nan())).collect()
}

/// The hold-back each route needs so all are heard with the slowest, from `found` ([`calibration`]) and
/// each route's present hold-back: routes not heard, and those not in `joins` (the DJ's cue), keep theirs.
pub fn aligned(found: &[Option<f64>], held: &[f64], joins: &[bool]) -> Vec<f64> {
    let joined = |i: usize| joins.get(i).copied().unwrap_or(true);
    let bare: Vec<Option<f64>> =
        found.iter().zip(held).enumerate().map(|(i, (f, h))| f.filter(|_| joined(i)).map(|f| f - h)).collect();
    let slowest = bare.iter().flatten().copied().fold(0.0, f64::max);
    bare.iter().zip(held).map(|(b, h)| b.map_or(*h, |b| (slowest - b).clamp(0.0, MAX_ROUTE_DELAY))).collect()
}

/// Routes the clock device plays, as a mask by place in the setup: a path of our own (AAudio, WASAPI) tells
/// their delay through [`output_delay`] rather than cpal's timestamps.
static CLOCK_ROUTES: AtomicU32 = AtomicU32::new(0);

/// Each route's device's own delay as it reports it, in microseconds (`u32::MAX` unknown), and the frames
/// queued for it ahead of its device: how late it is heard without a microphone to tell.
static AHEAD: [AtomicU32; 16] = [const { AtomicU32::new(u32::MAX) }; 16];
static QUEUED: [AtomicU32; 16] = [const { AtomicU32::new(0) }; 16];

/// How late each route is heard by what its device reports, in seconds, by place in the setup; `None` where
/// the device doesn't say. Bluetooth's delay is in it where the system knows it.
pub fn reported(rate: f64) -> Vec<Option<f64>> {
    let clock = CLOCK_ROUTES.load(Ordering::Relaxed);
    let own = OUTPUT_DELAY.load(Ordering::Relaxed);
    AHEAD
        .iter()
        .zip(&QUEUED)
        .enumerate()
        .map(|(i, (a, q))| {
            let a = match a.load(Ordering::Relaxed) {
                u32::MAX if clock >> i & 1 == 1 && own > 0 => own,
                a => a,
            };
            (a != u32::MAX).then(|| f64::from(a) / 1e6 + f64::from(q.load(Ordering::Relaxed)) / rate)
        })
        .collect()
}

/// Seconds from the engine playing a frame to route `i` being heard: its device's word (else `fallback`, the
/// engine's buffer) and its hold-back. What lights and screens show for that route waits this long.
pub fn heard_after(i: usize, rate: f64, fallback: f64) -> f64 {
    reported(rate).get(i).copied().flatten().unwrap_or(fallback) + route_delay(i)
}

/// One route's pair of channels through its hold-back: a ring of [`MAX_ROUTE_DELAY`], made before the stream
/// starts, so the callback never allocates.
struct Line {
    ring: Box<[[f32; 2]]>,
    at: usize,
    route: usize,
    /// The hold-back played now, in frames (NaN before the first frame): it slews to the one set, or
    /// crossfades to it when far off, so a change mid-song never clicks.
    now: f64,
    /// The hold-back faded out of, and the frames of the fade left.
    fading: (f64, u32),
    /// The loudest sample since the meter last took it.
    peak: f32,
    per_us: f64,
    probe: Option<Probe>,
}

/// A route's calibration probe, played by engine frame: so a route fed through another device's queue is
/// timed with that queue in it.
struct Probe {
    route: usize,
    data: Box<[f32]>,
    stagger: u64,
}

impl Probe {
    fn new(route: usize, rate: f64) -> Self {
        let data = crate::round_trip::probe_for(rate as u32, route).into();
        Probe { route, data, stagger: (crate::round_trip::STAGGER_SECONDS * rate) as u64 * route as u64 }
    }

    /// The probe at engine frame `made`, or silence.
    fn at(&self, made: u64) -> f32 {
        if CALIBRATE.load(Ordering::Relaxed) >> self.route & 1 == 0 {
            return 0.0;
        }
        self.after(made, LISTEN_FROM.load(Ordering::Relaxed))
    }

    /// The probe at engine frame `made` when listening began at `from`.
    fn after(&self, made: u64, from: u64) -> f32 {
        let start = from.saturating_add(self.stagger);
        made.checked_sub(start).and_then(|k| self.data.get(k as usize)).copied().unwrap_or(0.0)
    }
}

impl Line {
    /// Route `route`'s line; with its probe when it plays straight from the engine's own callback.
    fn new(route: usize, rate: f64, probed: bool) -> Self {
        let n = (rate * MAX_ROUTE_DELAY) as usize + 1;
        let probe = probed.then(|| Probe::new(route, rate));
        let fading = (0.0, 0);
        Line {
            ring: vec![[0.0; 2]; n + 1].into(),
            at: 0,
            route,
            now: f64::NAN,
            fading,
            peak: 0.0,
            per_us: rate / 1e6,
            probe,
        }
    }

    fn pass(&mut self, v: [f32; 2]) -> [f32; 2] {
        let n = self.ring.len();
        let us = ROUTE_DELAYS.get(self.route).map_or(0, |d| d.load(Ordering::Relaxed));
        let want = (f64::from(us) * self.per_us).min((n - 2) as f64);
        let fade = (FADE_SECONDS * self.per_us * 1e6) as u32;
        let gap = want - self.now;
        if self.now.is_nan() {
            self.now = want;
        } else if gap.abs() > f64::from(fade) && self.fading.1 == 0 {
            self.fading = (self.now, fade.max(1));
            self.now = want;
        } else if self.fading.1 == 0 {
            self.now += gap.clamp(-SLEW, SLEW);
        }
        self.ring[self.at] = v;
        let mut out = self.tap(self.now);
        if self.fading.1 > 0 {
            let w = self.fading.1 as f32 / fade.max(1) as f32;
            let old = self.tap(self.fading.0);
            out = [old[0] * w + out[0] * (1.0 - w), old[1] * w + out[1] * (1.0 - w)];
            self.fading.1 -= 1;
        }
        self.at = (self.at + 1) % n;
        self.peak = self.peak.max(out[0].abs()).max(out[1].abs());
        out
    }

    /// The frame `late` frames back, between frames read by straight line.
    fn tap(&self, late: f64) -> [f32; 2] {
        let n = self.ring.len();
        let (whole, part) = (late as usize, (late - late.floor()) as f32);
        let a = self.ring[(self.at + n - whole) % n];
        let b = self.ring[(self.at + 2 * n - whole - 1) % n];
        [a[0] + (b[0] - a[0]) * part, a[1] + (b[1] - a[1]) * part]
    }
}

/// How far a hold-back moves a frame as it slews: 0.2%, a pitch bend of 3.5 cents no ear follows.
const SLEW: f64 = 0.002;
/// A hold-back changed by more than this many seconds is crossfaded to over as long instead.
const FADE_SECONDS: f64 = 0.02;

/// Each route's loudest sample since [`route_levels`] last took it, as f32 bits.
static PEAKS: [AtomicU32; 16] = [const { AtomicU32::new(0) }; 16];
/// The engine device's callback size in frames, for the rings to the others.
static CLOCK_FRAMES: AtomicU32 = AtomicU32::new(0);

/// Hands the routes' peaks to their meters.
fn publish_peaks(pairs: &mut [(usize, usize, Line)]) {
    for (_, _, l) in pairs {
        if let Some(p) = PEAKS.get(l.route) {
            // Bits of non-negative floats order as the floats do.
            p.fetch_max(std::mem::take(&mut l.peak).to_bits(), Ordering::Relaxed);
        }
    }
}

/// Each route's loudest sample since the last call, by place in the setup: its level meter.
pub fn route_levels() -> Vec<f32> {
    PEAKS.iter().map(|p| f32::from_bits(p.swap(0, Ordering::Relaxed))).collect()
}

/// Copies `pairs` of `mix` (one frame of the engine's buffer) into `out`, each through its route's hold-back.
fn write_pairs(out: &mut [f32], mix: &[f32], pairs: &mut [(usize, usize, Line)], made: u64) {
    out.fill(0.0);
    for (src, dst, line) in pairs {
        let p = line.probe.as_ref().map_or(0.0, |p| p.at(made));
        let v = line.pass([mix[2 * *src] + p, mix[2 * *src + 1] + p]);
        for (c, v) in v.into_iter().enumerate() {
            if let Some(o) = out.get_mut(2 * *dst + c) {
                *o = v;
            }
        }
    }
}

/// A device other than the clock's: its routes and ring, kept while it is away so it joins in again once back.
struct Other {
    name: String,
    routes: Vec<(usize, usize, usize)>,
    /// What its callback works with; only that callback locks it while the stream runs.
    side: Arc<Mutex<Side>>,
    /// Set from its error callback when the device went away.
    lost: Arc<AtomicBool>,
    stream: Option<Playing>,
    /// When to look for it again, while it is away.
    retry_at: Option<Instant>,
    /// The person was told it went away.
    away: bool,
}

/// The far end of a device's ring, the resampler that keeps it in step, and its routes' hold-backs.
struct Side {
    rx: rtrb::Consumer<f32>,
    follower: crate::drift::Follower,
    pairs: Vec<(usize, usize, Line)>,
}

impl Side {
    /// Fills `data` (frames of `channels`) from the ring, in step with the clock device.
    fn fill(&mut self, data: &mut [f32], channels: usize, rate: f64) {
        let frames = data.len() / channels;
        let clock = CLOCK_FRAMES.load(Ordering::Relaxed) as usize;
        let Side { rx, follower, pairs } = self;
        let mut outs = data.chunks_exact_mut(channels);
        follower.play(rx, frames, clock, rate, |frame| {
            if let Some(out) = outs.next() {
                write_pairs(out, frame, pairs, 0);
            }
        });
        let queued = follower.delay(rx).max(0.0) as u32;
        for (_, _, l) in pairs.iter() {
            if let Some(q) = QUEUED.get(l.route) {
                q.store(queued, Ordering::Relaxed);
            }
        }
        publish_peaks(pairs);
    }
}

struct Timer {
    running: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Timer {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The running outputs. Dropping it stops them.
pub(crate) struct Outputs {
    engine: Arc<Mutex<Engine>>,
    rate: f64,
    streams: Vec<Playing>,
    /// The devices other than the clock's.
    others: Vec<Other>,
    timer: Option<Timer>,
    /// The audio thread's standing and cores as the log last said them.
    said_standing: (u64, u64),
    said_standing_at: Option<Instant>,
    /// When the log last told of a slow callback: at most one a few seconds, the slowest of them.
    said_slow: Option<Instant>,
    /// The clock device and rate, or why there is no sound.
    pub(crate) main_status: String,
    /// Each route's state, in the setup's order: its format, or what is wrong.
    pub(crate) route_status: Vec<String>,
    inputs: Vec<cpal::Stream>,
    /// Each open input device's channel meters (see [`Levels`]), by its
    /// name as the setup gives it.
    levels: Vec<(String, Levels)>,
    /// An input device opened only for its meters, while the input picker
    /// shows one that no input uses: its name and stream.
    watched: Option<(String, Option<cpal::Stream>)>,
    /// Each input's state, by [`InputRole::index`]: its device and format,
    /// what is wrong, or empty when it has no device.
    input_status: [String; NUM_INPUTS],
    /// Whether each open input has sent anything but silence yet. macOS
    /// sends silence to an app not allowed to use the microphone.
    heard: [Option<Arc<AtomicBool>>; NUM_INPUTS],
    /// Each open input's queue and callback size, in frames (see
    /// [`InputFeed`]): how far behind it is heard.
    delays: [Option<(Arc<AtomicUsize>, Arc<AtomicUsize>)>; NUM_INPUTS],
    health: Arc<Health>,
    /// The setup the outputs were last opened with, to reopen a lost device.
    setup: AudioSetup,
    /// When to look for a lost device next.
    retry_at: Option<Instant>,
    /// An input stream stopped (its device reset or went away): set from
    /// its error callback, so the inputs are reopened.
    input_lost: Arc<AtomicBool>,
    /// When to try reopening the inputs next.
    input_retry_at: Option<Instant>,
    /// The person was told the device went away.
    lost_reported: bool,
    /// The outputs were let go while nothing is to be heard (see [`Outputs::rest`]).
    resting: bool,
    /// The frames the clock device had played when last looked at, and when that count last moved.
    stalled: (u64, Option<Instant>),
}

impl Outputs {
    pub(crate) fn new(mut engine: Engine, setup: &AudioSetup, health: Arc<Health>) -> Self {
        let rate = engine.sample_rate();
        if let Some(reader) = engine.take_ahead() {
            crate::ahead::start(reader);
        }
        let mut o = Self {
            // The callbacks only ever try-lock, so they never wait.
            engine: Arc::new(Mutex::new(engine)),
            rate,
            streams: Vec::new(),
            others: Vec::new(),
            timer: None,
            said_standing: (0, 0),
            said_standing_at: None,
            said_slow: None,
            main_status: String::new(),
            route_status: Vec::new(),
            inputs: Vec::new(),
            levels: Vec::new(),
            watched: None,
            input_status: Default::default(),
            heard: Default::default(),
            delays: Default::default(),
            health,
            setup: setup.clone(),
            retry_at: None,
            input_lost: Arc::new(AtomicBool::new(false)),
            input_retry_at: None,
            lost_reported: false,
            resting: true,
            stalled: (0, None),
        };
        // The outputs wait to be woken (see `rest`): a phone takes a sixth of a second to open one, and the
        // app's first frame need not stand behind that.
        o.route_status = vec![String::new(); setup.routes.len()];
        o.configure_inputs(setup);
        warm_up(o.engine.clone(), render_width(setup));
        o
    }

    /// Opens the devices `setup` names, closing the ones in use.
    pub(crate) fn configure(&mut self, setup: &AudioSetup) {
        self.configure_outputs(setup);
        self.configure_inputs(setup);
    }

    /// Opens the input devices `setup` names, closing the ones in use, and
    /// leaves the outputs as they are.
    pub(crate) fn configure_inputs(&mut self, setup: &AudioSetup) {
        // Stop the old streams before taking their queues from the engine.
        self.inputs.clear();
        self.levels.clear();
        self.heard = Default::default();
        self.delays = Default::default();
        self.input_lost.store(false, Ordering::Release);
        // Kept for reopening them after their device resets.
        self.setup.inputs = setup.inputs.clone();
        let mut feeds: [Option<InputFeed>; NUM_INPUTS] = Default::default();
        self.input_status = Default::default();
        // Strips playing the Mixer deck's Groove Box open no device.
        let mut grooves = [false; NUM_INPUTS];
        for r in setup.inputs.iter().filter(|r| r.device == GROOVE_BOX) {
            grooves[r.role.index()] = true;
            self.input_status[r.role.index()] = GROOVE_BOX.to_string();
        }
        for (device, routes) in group_inputs(&setup.inputs) {
            if no_audio() {
                for r in routes {
                    self.input_status[r.role.index()] = format!("{device} unavailable");
                }
                continue;
            }
            for (i, opened) in self.open_inputs(&device, &routes, setup.buffer_frames) {
                match opened {
                    Ok((feed, status, heard)) => {
                        self.delays[i] = Some((feed.queued.clone(), feed.period.clone()));
                        feeds[i] = Some(feed);
                        self.heard[i] = Some(heard);
                        self.input_status[i] = status;
                    }
                    Err(e) => self.input_status[i] = e,
                }
            }
        }
        let mut old = Vec::new();
        if let Ok(mut engine) = self.engine.lock() {
            for (i, feed) in feeds.into_iter().enumerate() {
                engine.set_input_groove(i, grooves[i]);
                old.push(engine.set_input(i, feed));
            }
        }
        drop(old);
        // A device watched for its meters that the inputs now open is
        // metered by their stream instead.
        let watched = self.watched.take().map(|(name, _)| name);
        self.watch_input(watched.as_deref());
    }

    /// Each input's state, by [`InputRole::index`]: its device and format,
    /// what is wrong, or empty when it has no device.
    pub(crate) fn input_status(&self) -> Vec<String> {
        self.input_status
            .iter()
            .zip(&self.heard)
            .map(|(status, heard)| match heard {
                Some(h) if !h.load(Ordering::Relaxed) => format!(
                    "{status} · silent so far{}",
                    if cfg!(target_os = "macos") {
                        ": allow DJ Sugar in System Settings › Privacy & Security › Microphone"
                    } else {
                        ""
                    }
                ),
                _ => status.clone(),
            })
            .collect()
    }

    /// How far behind each input is heard, in milliseconds, by
    /// [`InputRole::index`]: what waits in its queue plus one callback of
    /// the device. `None` for an input that isn't open.
    pub(crate) fn input_delays(&self) -> Vec<Option<f64>> {
        self.delays
            .iter()
            .map(|d| {
                d.as_ref().map(|(queued, period)| {
                    let frames = queued.load(Ordering::Relaxed) + period.load(Ordering::Relaxed);
                    frames as f64 * 1000.0 / self.rate
                })
            })
            .collect()
    }

    /// The peak of each channel of each open input device since the last
    /// call, by the device's name as the setup gives it (empty for the
    /// system default): for the input picker's meters.
    pub(crate) fn input_levels(&self) -> Vec<(String, Vec<f32>)> {
        self.levels.iter().map(|(name, levels)| (name.clone(), levels.take())).collect()
    }

    /// Meters the input device called `device` (empty for the system
    /// default) while the input picker shows it, opening it for that if no
    /// input uses it; `None` closes it again.
    pub(crate) fn watch_input(&mut self, device: Option<&str>) {
        let Some(device) = device else {
            self.drop_watched();
            return;
        };
        if self.watched.as_ref().is_some_and(|(d, _)| d == device) {
            return;
        }
        self.drop_watched();
        let open = self.levels.iter().any(|(d, _)| d == device);
        let stream = if open || no_audio() { None } else { self.open_meter(device) };
        self.watched = Some((device.to_string(), stream));
    }

    fn drop_watched(&mut self) {
        if let Some((name, Some(_))) = self.watched.take() {
            self.levels.retain(|(d, _)| *d != name);
        }
    }

    /// Opens `device` with all its channels just for their meters.
    fn open_meter(&mut self, device: &str) -> Option<cpal::Stream> {
        let dev = find_input(device)?;
        let config = input_config_wide(&dev, self.rate, 1)?;
        let channels = config.channels() as usize;
        let levels = Levels::new(channels);
        // Its stream stopping is no reason to reopen the inputs.
        let lost = Arc::new(AtomicBool::new(false));
        let stream = input_stream(&dev, &config, self.setup.buffer_frames, &lost, {
            let levels = levels.clone();
            move |data: &[f32]| levels.meter(channels, data)
        })
        .map_err(|e| crate::note(&format!("audio input {device}: {e}")))
        .ok()?;
        self.levels.push((device.to_string(), levels));
        Some(stream)
    }

    /// Opens the input device called `device` once for all of `routes`, with buffers of `frames` as the outputs have
    /// (else the device's default), and fans its channels out to one queue per input. Returns, for each input by
    /// [`InputRole::index`], its queue, status and whether it has sent anything but silence yet, or what is wrong.
    #[allow(clippy::type_complexity)]
    fn open_inputs(
        &mut self,
        device: &str,
        routes: &[InputRoute],
        frames: Option<u32>,
    ) -> Vec<(usize, Result<(InputFeed, String, Arc<AtomicBool>), String>)> {
        let label = if device.is_empty() { "System default" } else { device };
        let Some(dev) = find_input(device) else {
            return routes.iter().map(|r| (r.role.index(), Err(format!("{label} unavailable")))).collect();
        };
        let name = device_name(&dev);
        let khz = self.rate / 1000.0;
        // Inputs past the device's channels at this rate can't open; the
        // others still do.
        let mut out = Vec::new();
        let mut fits = Vec::new();
        for r in routes {
            if input_config_at(&dev, self.rate, r.channel + r.channels()).is_some() {
                fits.push(r);
            } else {
                out.push((
                    r.role.index(),
                    Err(format!("{name} can't record {} at {khz} kHz", channel_names(r.channel, r.channels()))),
                ));
            }
        }
        let needed = fits.iter().map(|r| r.channel + r.channels()).max();
        let Some(config) = needed.and_then(|n| input_config_wide(&dev, self.rate, n)) else {
            return out;
        };
        let period = Arc::new(AtomicUsize::new(0));
        let mut taps = Vec::new();
        let mut opened = Vec::new();
        for r in &fits {
            // Half a second of room; the engine keeps it much emptier.
            let (tx, rx) = rtrb::RingBuffer::<f32>::new((self.rate * 0.5) as usize * 2);
            let heard = Arc::new(AtomicBool::new(false));
            taps.push(Tap { first: r.channel as usize, stereo: r.channels() == 2, tx, heard: heard.clone() });
            let status = format!("{name} · {} · {khz} kHz", channel_names(r.channel, r.channels()));
            let feed = InputFeed { rx, period: period.clone(), queued: Arc::default() };
            opened.push((r.role.index(), feed, status, heard));
        }
        let channels = config.channels() as usize;
        let levels = Levels::new(channels);
        let stream = input_stream(&dev, &config, frames, &self.input_lost, {
            let levels = levels.clone();
            move |data: &[f32]| {
                period.store(data.len() / channels, Ordering::Relaxed);
                fan_out(&mut taps, channels, data);
                levels.meter(channels, data);
            }
        });
        match stream {
            Ok(stream) => {
                self.inputs.push(stream);
                self.levels.push((device.to_string(), levels));
                out.extend(opened.into_iter().map(|(i, feed, status, heard)| (i, Ok((feed, status, heard)))));
            }
            Err(e) => out.extend(opened.into_iter().map(|(i, ..)| (i, Err(e.clone())))),
        }
        out
    }

    /// Lets the outputs go while nothing is to be heard, and opens them again: an open one keeps a phone and its
    /// sound chip awake though all it is given is silence. The engine stands still meanwhile.
    pub(crate) fn rest(&mut self, on: bool) {
        if on == self.resting {
            return;
        }
        self.resting = on;
        if on {
            self.others.clear();
            self.streams.clear();
            self.timer = None;
        } else {
            let setup = self.setup.clone();
            self.configure_outputs(&setup);
        }
    }

    /// Counts an output whose callbacks stopped without a word as lost, so it is reopened: Samsung's
    /// memory-mapped streams can die on a route change or when another app takes the exclusive path, and say
    /// nothing.
    fn watch_stall(&mut self) {
        let made = MADE.load(Ordering::Relaxed);
        let now = Instant::now();
        // A stream paused for silence stops calling back on purpose.
        #[cfg(target_os = "android")]
        let resting = crate::aaudio::paused();
        #[cfg(not(target_os = "android"))]
        let resting = false;
        if self.streams.is_empty() || made != self.stalled.0 || resting {
            self.stalled = (made, Some(now));
            return;
        }
        let since = *self.stalled.1.get_or_insert(now);
        if now.duration_since(since) > STALL && !self.health.lost.swap(true, Ordering::AcqRel) {
            crate::note(&format!("audio output: no callback for {} ms; reopening", STALL.as_millis()));
            self.stalled = (made, Some(now));
        }
    }

    /// Reopens the outputs after a device went away or its stream stopped,
    /// once the clock device is there again. Call it every so often; it says
    /// what happened, for the person at the decks.
    pub(crate) fn recover(&mut self) -> Option<String> {
        self.tell_audio_thread();
        if self.resting {
            return None;
        }
        self.watch_stall();
        if !self.health.lost.load(Ordering::Acquire) {
            let others = self.recover_others();
            return self.recover_inputs().or(others);
        }
        let now = Instant::now();
        if self.retry_at.is_some_and(|t| now < t) {
            return None;
        }
        self.retry_at = Some(now + RETRY);
        let name = clock_device(&self.setup).to_string();
        let label = if name.is_empty() { "The system's audio output".to_string() } else { name.clone() };
        if find(&name).is_none() {
            if std::mem::replace(&mut self.lost_reported, true) {
                return None;
            }
            // The engine ran in the lost stream's callback. Run it on the timer instead, so
            // the app keeps answering (load, seek, cue) while the decks stand still: frozen,
            // a playing deck's waveform jumps back and forth as the screen guesses ahead.
            self.others.clear();
            self.streams.clear();
            if let Ok(mut engine) = self.engine.lock() {
                engine.pause_decks();
            }
            if self.timer.is_none() {
                self.timer = Some(self.start_timer());
            }
            self.main_status = format!("{label} went away");
            return Some(format!(
                "{label} went away, so the decks stopped. DJ Sugar plays there again \
                 once it is back, or pick another in Settings › Audio."
            ));
        }
        self.health.lost.store(false, Ordering::Release);
        let setup = self.setup.clone();
        self.configure_outputs(&setup);
        // The device's inputs went with it (an interface that resets takes
        // both): open them again too, or nothing comes in until the input
        // is picked again.
        self.configure_inputs(&setup);
        if self.health.lost.load(Ordering::Acquire) {
            // Still refused; tried again in a while.
            return None;
        }
        Some(if std::mem::take(&mut self.lost_reported) {
            format!("{label} is back.")
        } else {
            format!("{label} stopped; DJ Sugar reopened it.")
        })
    }

    /// Reopens the inputs after one of their streams stopped, every so often
    /// until they open again.
    fn recover_inputs(&mut self) -> Option<String> {
        if !self.input_lost.load(Ordering::Acquire) {
            return None;
        }
        let now = Instant::now();
        if self.input_retry_at.is_some_and(|t| now < t) {
            return None;
        }
        self.input_retry_at = Some(now + RETRY);
        let setup = self.setup.clone();
        self.configure_inputs(&setup);
        let wanted: usize = group_inputs(&setup.inputs).iter().map(|(_, routes)| routes.len()).sum();
        let open = self.heard.iter().filter(|h| h.is_some()).count();
        if open < wanted {
            // Not back yet: try again in a while.
            self.input_lost.store(true, Ordering::Release);
            return None;
        }
        self.input_retry_at = None;
        Some("An audio input stopped; DJ Sugar reopened it.".to_string())
    }

    /// Says in the log how the audio thread is scheduled, at the start and when that changes, and what the
    /// slowest callback longer than its buffer lately spent its time on.
    fn tell_audio_thread(&mut self) {
        let h = &self.health;
        let standing = (h.standing.load(Ordering::Acquire), h.standing_cores.load(Ordering::Relaxed));
        if standing_news(self.said_standing, standing, self.said_standing_at.map(|at| at.elapsed())) {
            self.said_standing = standing;
            self.said_standing_at = Some(Instant::now());
            crate::note(&say_standing(standing.0, standing.1, crate::background::asked()));
        }
        if self.said_slow.is_some_and(|at| at.elapsed() < SLOW_EVERY) {
            return;
        }
        if let Some(slow) = h.slow_record.take() {
            self.said_slow = Some(Instant::now());
            crate::note(&slow.say());
        }
    }

    pub(crate) fn realtime_denied(&self) -> bool {
        self.health.realtime_denied.load(Ordering::Relaxed)
    }

    fn configure_outputs(&mut self, setup: &AudioSetup) {
        self.others.clear();
        self.streams.clear();
        self.timer = None;
        self.resting = false;
        self.setup = setup.clone();
        self.health.lost.store(false, Ordering::Release);
        self.lost_reported = false;
        self.retry_at = None;
        self.route_status = vec![String::new(); setup.routes.len()];
        let mut opened = self.open(setup);
        if matches!(&opened, Err(e) if crate::driver::fall_back(e)) {
            self.others.clear();
            self.streams.clear();
            self.route_status = vec![String::new(); setup.routes.len()];
            opened = self.open(setup);
        }
        if let Err(e) = opened {
            crate::note(&format!("audio output unavailable ({e}); running without sound"));
            self.streams.clear();
            self.timer = Some(self.start_timer());
            // A phone can refuse the output for a moment, as while another app lets go of it: keep trying.
            if !no_audio() {
                self.health.lost.store(true, Ordering::Release);
                self.lost_reported = true;
                self.retry_at = Some(Instant::now() + RETRY);
            }
            self.main_status = if no_audio() { "No audio output".into() } else { e };
            for s in &mut self.route_status {
                if s.is_empty() || !s.contains("unavailable") {
                    *s = self.main_status.clone();
                }
            }
        }
    }

    fn open(&mut self, setup: &AudioSetup) -> Result<(), String> {
        if no_audio() {
            return Err("DJSUGAR_NO_AUDIO is set".into());
        }
        let khz = self.rate / 1000.0;
        let buffer = setup.buffer_frames;
        let driver = crate::driver::name(crate::driver::driver());
        crate::note(&format!("audio output: driver {driver}, of {} running here", crate::driver::present()));
        let clock = find(clock_device(setup)).or_else(|| find("")).ok_or("no output device")?;
        let clock_name = device_name(&clock);

        // Group the routes by device, the clock device first. A route to
        // channels another route already uses is left out.
        let mut devices = vec![DeviceRoutes { name: clock_name.clone(), device: Some(clock), routes: Vec::new() }];
        for (i, r) in setup.routes.iter().enumerate() {
            if !setup.in_use(r) {
                self.route_status[i] = "Not used with an external mixer".into();
                continue;
            }
            let name = if r.device.is_empty() {
                find("").map(|d| device_name(&d)).unwrap_or_default()
            } else {
                r.device.clone()
            };
            let at = match devices.iter().position(|d| d.name == name) {
                Some(at) => at,
                None => {
                    devices.push(DeviceRoutes { device: find(&name), name: name.clone(), routes: Vec::new() });
                    devices.len() - 1
                }
            };
            let pair = r.pair as usize;
            if let Some(&(_, _, other)) = devices[at].routes.iter().find(|x| x.1 == pair) {
                self.route_status[i] = format!("same channels as {}", setup.routes[other].role.name());
                continue;
            }
            devices[at].routes.push((r.role.source(), pair, i));
        }

        // The other devices, each behind its ring; one not there now waits for its device to come back.
        let mut feeds = Vec::new();
        for d in devices.drain(1..).collect::<Vec<_>>() {
            if d.routes.is_empty() {
                continue;
            }
            let width = d.routes.len() * 2;
            // Half a second of audio in flight at most: room for a device gone a moment to catch up.
            let (tx, rx) = rtrb::RingBuffer::<f32>::new((self.rate * 0.5) as usize * width);
            let rate = self.rate;
            let pairs = d.routes.iter().enumerate().map(|(k, r)| (k, r.1, Line::new(r.2, rate, false))).collect();
            let side = Side { rx, follower: crate::drift::Follower::new(width), pairs };
            let sources: Vec<_> = d.routes.iter().map(|r| (r.0, Probe::new(r.2, rate))).collect();
            feeds.push((tx, sources));
            let other = Other {
                name: d.name,
                routes: d.routes,
                side: Arc::new(Mutex::new(side)),
                lost: Arc::new(AtomicBool::new(false)),
                stream: None,
                retry_at: None,
                away: false,
            };
            self.others.push(other);
            let at = self.others.len() - 1;
            self.open_other(at, d.device);
        }

        // The clock device runs the engine and feeds the others.
        let mut d = devices.pop().expect("clock device");
        let needed = d.routes.iter().map(|r| r.1 as u16 * 2 + 2).max().unwrap_or(2);
        let at_rate = |dev: &cpal::Device| config_at(dev, self.rate, needed).or_else(|| config_at(dev, self.rate, 1));
        let mut config = d.device.as_ref().and_then(at_rate);
        let mut clock_name = clock_name;
        if config.is_none() {
            // A USB card that cannot run at the engine's rate (a headset at 44.1 kHz only) is not left silent and
            // retried: the phone's own output plays at once, and the card comes back when picked again.
            let phone = find("").filter(|p| device_name(p) != clock_name);
            if let Some((phone, c)) = phone.and_then(|p| at_rate(&p).map(|c| (p, c))) {
                let name = device_name(&phone);
                crate::note(&format!("audio output: {clock_name} can't play at {khz} kHz; playing on {name} instead"));
                for r in &mut d.routes {
                    // Its channels may not be there on the phone: the lowest pair plays what the card would.
                    r.1 = r.1.min(usize::from(c.channels() / 2).saturating_sub(1));
                }
                d.routes.sort_by_key(|r| r.1);
                d.routes.dedup_by_key(|r| r.1);
                (d.device, config, clock_name) = (Some(phone), Some(c), name);
            }
        }
        let config = config.ok_or_else(|| format!("{clock_name} can't play at {khz} kHz"))?;
        let channels = config.channels() as usize;
        let mut pairs: Vec<_> = d.routes.iter().map(|r| (r.0, r.1, Line::new(r.2, self.rate, true))).collect();
        CLOCK_ROUTES
            .store(d.routes.iter().fold(0, |m, r| m | 1u32.checked_shl(r.2 as u32).unwrap_or(0)), Ordering::Relaxed);
        for &(_, pair, i) in &d.routes {
            self.route_status[i] = if 2 * pair + 2 <= channels {
                format!("{khz} kHz · {channels} out")
            } else {
                format!("{clock_name} has no ch {} & {}", 2 * pair + 1, 2 * pair + 2)
            };
        }
        let engine = self.engine.clone();
        let width = render_width(setup);
        let mut mix = vec![0.0f32; 16_384 * width];
        // A page each: the zeros come untouched from the system, and the first callback would take their faults.
        mix.iter_mut().step_by(1024).for_each(|x| *x = std::hint::black_box(0.0));
        let mut feeds = feeds;
        crate::background::find_audio_cores();
        let mut meter = Meter::new(self.health.clone());
        let rate = self.rate;
        let routes = d.routes.iter().map(|r| r.2).collect();
        let device = d.device.expect("the clock device is there");
        self.streams.push(stream(&device, &config, buffer, &self.health, None, routes, move |data: &mut [f32]| {
            meter.raise_once();
            let start = Instant::now();
            let cpu = thread_cpu_ns();
            let frames = data.len() / channels;
            CLOCK_FRAMES.store(frames as u32, Ordering::Relaxed);
            if mix.len() < frames * width {
                mix.resize(frames * width, 0.0);
            }
            let mix = &mut mix[..frames * width];
            let split = match engine.try_lock() {
                Ok(mut e) => {
                    e.process(mix, width);
                    e.take_split()
                }
                Err(_) => {
                    mix.fill(0.0);
                    crate::engine::Split::default()
                }
            };
            let made = MADE.load(Ordering::Relaxed);
            for (f, (out, m)) in data.chunks_exact_mut(channels).zip(mix.chunks_exact(width)).enumerate() {
                write_pairs(out, m, &mut pairs, made + f as u64);
            }
            publish_peaks(&mut pairs);
            // Each other device is handed the whole buffer in one piece, as many frames as it has room for.
            for (tx, sources) in &mut feeds {
                let per = sources.len() * 2;
                let fit = tx.slots().checked_div(per).map_or(0, |room| frames.min(room));
                if let Ok(chunk) = tx.write_chunk_uninit(fit * per) {
                    let frames = mix.chunks_exact(width).take(fit).enumerate();
                    let sources = &*sources;
                    chunk.fill_from_iter(frames.flat_map(|(f, m)| {
                        sources.iter().flat_map(move |(s, p)| {
                            let v = p.at(made + f as u64);
                            [m[2 * s] + v, m[2 * s + 1] + v]
                        })
                    }));
                }
            }
            MADE.store(made + frames as u64, Ordering::Relaxed);
            if frames > 0 {
                meter.measure(start, cpu, frames as f64 / rate, split);
            }
        })?);
        self.main_status = match buffer_frames(&config, buffer) {
            BufferSize::Fixed(n) => {
                format!("{clock_name} · {khz} kHz · {n} samples ({:.1} ms)", n as f64 / self.rate * 1000.0)
            }
            BufferSize::Default => format!("{clock_name} · {khz} kHz"),
        };
        Ok(())
    }

    /// Opens device `at` of [`Outputs::others`] (`device`, found already, or looked for), fed by its ring;
    /// true if it plays.
    fn open_other(&mut self, at: usize, device: Option<cpal::Device>) -> bool {
        let khz = self.rate / 1000.0;
        let o = &mut self.others[at];
        o.lost.store(false, Ordering::Release);
        let Some(device) = device.or_else(|| find(&o.name)) else {
            for &(_, _, i) in &o.routes {
                self.route_status[i] = format!("{} unavailable; it plays once it is back", o.name);
            }
            o.retry_at = Some(Instant::now() + RETRY);
            return false;
        };
        let needed = o.routes.iter().map(|r| r.1 as u16 * 2 + 2).max().unwrap_or(2);
        let Some(config) = config_at(&device, self.rate, needed) else {
            for &(_, pair, i) in &o.routes {
                self.route_status[i] =
                    format!("{} unavailable at {khz} kHz with ch {} & {}", o.name, 2 * pair + 1, 2 * pair + 2);
            }
            o.retry_at = None;
            return false;
        };
        let channels = config.channels() as usize;
        let rate = self.rate;
        if let Ok(mut side) = o.side.lock() {
            side.follower.restart();
        }
        let side = o.side.clone();
        let routes = o.routes.iter().map(|r| r.2).collect();
        let fill = move |data: &mut [f32]| match side.try_lock() {
            Ok(mut side) => side.fill(data, channels, rate),
            Err(_) => data.fill(0.0),
        };
        match stream(&device, &config, self.setup.buffer_frames, &self.health, Some(o.lost.clone()), routes, fill) {
            Ok(s) => {
                o.stream = Some(s);
                o.retry_at = None;
                for &(_, _, i) in &o.routes {
                    self.route_status[i] = format!("{khz} kHz · {channels} out · in step with the main clock");
                }
                true
            }
            Err(e) => {
                for &(_, _, i) in &o.routes {
                    self.route_status[i] = format!("{}: {e}", o.name);
                }
                o.retry_at = Some(Instant::now() + RETRY);
                false
            }
        }
    }

    /// Lets a device other than the clock's that went away go, the rest playing on, and opens it again once
    /// it is back; says so.
    fn recover_others(&mut self) -> Option<String> {
        let now = Instant::now();
        let mut said = None;
        for at in 0..self.others.len() {
            let o = &mut self.others[at];
            if o.stream.is_some() {
                if !o.lost.load(Ordering::Acquire) {
                    continue;
                }
                o.stream = None;
                o.away = true;
                o.retry_at = Some(now + RETRY);
                for &(_, _, i) in &o.routes {
                    self.route_status[i] = format!("{} went away; it plays once it is back", o.name);
                }
                said = Some(format!("{} went away; the other outputs play on.", o.name));
                continue;
            }
            if o.retry_at.is_none_or(|t| now < t) {
                continue;
            }
            let back = std::mem::take(&mut o.away);
            let name = o.name.clone();
            if self.open_other(at, None) {
                said = Some(format!("{name} is back."));
            } else {
                self.others[at].away = back;
            }
        }
        said
    }

    fn start_timer(&self) -> Timer {
        let running = Arc::new(AtomicBool::new(true));
        let engine = self.engine.clone();
        let rate = self.rate;
        let offline = crate::offline::on();
        if offline {
            crate::offline::timer(true);
        }
        let thread = {
            let running = running.clone();
            std::thread::Builder::new()
                .name("engine-timer".into())
                .spawn(move || {
                    const FRAMES: usize = 512;
                    let mut buf = vec![0.0f32; FRAMES * 2];
                    if offline {
                        // Every output channel, the decks' taps too, for a tool to hear each deck.
                        let mut buf = vec![0.0f32; FRAMES * crate::engine::OUTPUT_CHANNELS];
                        while crate::offline::wait(&running) {
                            if let Ok(mut e) = engine.lock() {
                                e.process(&mut buf, crate::engine::OUTPUT_CHANNELS);
                                e.take_split();
                            }
                            crate::offline::give(&buf);
                        }
                        crate::offline::timer(false);
                        return;
                    }
                    let period = Duration::from_secs_f64(FRAMES as f64 / rate);
                    let mut next = Instant::now();
                    while running.load(Ordering::Relaxed) {
                        if let Ok(mut e) = engine.lock() {
                            e.process(&mut buf, 2);
                            e.take_split();
                        }
                        next += period;
                        if let Some(wait) = next.checked_duration_since(Instant::now()) {
                            std::thread::sleep(wait);
                        } else {
                            next = Instant::now();
                        }
                    }
                })
                .expect("spawn engine timer")
        };
        Timer { running, thread: Some(thread) }
    }
}

/// The buffer size to ask `config`'s device for: `frames` within its range.
fn buffer_frames(config: &cpal::SupportedStreamConfig, frames: Option<u32>) -> BufferSize {
    // Android's low-latency path calls back every 2 ms by default, a fixed cost each time; 10 ms costs a fifth.
    let frames = frames.or(cfg!(target_os = "android").then_some(480));
    // iOS plays 1024-frame buffers unless asked; cpal turns a fixed size into AVAudioSession's
    // preferredIOBufferDuration, so 256 frames (5.3 ms at 48 kHz) are asked for.
    let frames = frames.or(cfg!(target_os = "ios").then_some(256));
    match (frames, config.buffer_size()) {
        (None, _) => BufferSize::Default,
        (Some(n), &SupportedBufferSize::Range { min, max }) => BufferSize::Fixed(n.clamp(min, max)),
        (Some(n), SupportedBufferSize::Unknown) => BufferSize::Fixed(n),
    }
}

/// The inputs in use (the first route for each role), grouped by device,
/// so each device is opened once.
fn group_inputs(inputs: &[InputRoute]) -> Vec<(String, Vec<InputRoute>)> {
    let mut groups: Vec<(String, Vec<InputRoute>)> = Vec::new();
    for role in InputRole::ALL {
        // A strip playing the Groove Box opens no device.
        let Some(r) = inputs.iter().find(|r| r.role == role && r.device != GROOVE_BOX) else {
            continue;
        };
        match groups.iter_mut().find(|(d, _)| *d == r.device) {
            Some((_, routes)) => routes.push(r.clone()),
            None => groups.push((r.device.clone(), vec![r.clone()])),
        }
    }
    groups
}

/// One input's share of a device's stream: its channel (and the next, for
/// stereo) into its queue for the engine.
struct Tap {
    first: usize,
    stereo: bool,
    tx: rtrb::Producer<f32>,
    /// Set once its channels carry anything but silence.
    heard: Arc<AtomicBool>,
}

/// Queues each tap's frames from `data`, `channels` interleaved, as stereo
/// pairs (a mono input is heard in both sides). A full queue drops the rest
/// of the callback for that input only.
fn fan_out(taps: &mut [Tap], channels: usize, data: &[f32]) {
    for tap in taps {
        let width = if tap.stereo { 2 } else { 1 };
        if !tap.heard.load(Ordering::Relaxed)
            && data.chunks_exact(channels).any(|f| f[tap.first..tap.first + width].iter().any(|v| *v != 0.0))
        {
            tap.heard.store(true, Ordering::Relaxed);
        }
        for frame in data.chunks_exact(channels) {
            if tap.tx.slots() < 2 {
                break;
            }
            let l = frame[tap.first];
            let r = if tap.stereo { frame[tap.first + 1] } else { l };
            let _ = tap.tx.push(l);
            let _ = tap.tx.push(r);
        }
    }
}

/// "In 1", or "In 1 & 2" for a pair.
pub fn channel_names(first: u16, count: u16) -> String {
    if count >= 2 { format!("In {} & {}", first + 1, first + 2) } else { format!("In {}", first + 1) }
}

/// Each channel's peak on an input device since it was last read, shared between the device's
/// callback, which raises them, and the app, which takes them. Held as f32 bits: for levels of
/// 0 and up, their order as integers is their order as numbers, so `fetch_max` works on them.
#[derive(Clone)]
struct Levels(Arc<[AtomicU32]>);

impl Levels {
    fn new(channels: usize) -> Self {
        Self((0..channels).map(|_| AtomicU32::new(0)).collect())
    }

    /// Raises each channel's peak to the loudest of `data`, `channels`
    /// interleaved.
    fn meter(&self, channels: usize, data: &[f32]) {
        let mut peaks = [0.0f32; 64];
        let n = channels.min(self.0.len()).min(peaks.len());
        for frame in data.chunks_exact(channels) {
            for (p, v) in peaks[..n].iter_mut().zip(frame) {
                *p = p.max(v.abs());
            }
        }
        for (level, p) in self.0.iter().zip(&peaks[..n]) {
            if p.is_finite() {
                level.fetch_max(p.to_bits(), Ordering::Relaxed);
            }
        }
    }

    /// Each channel's peak since the last time, starting over.
    fn take(&self) -> Vec<f32> {
        self.0.iter().map(|l| f32::from_bits(l.swap(0, Ordering::Relaxed))).collect()
    }
}

/// An input stream config at `rate` with at least `channels` channels, and
/// all the device's own if it has more (as many as its default config has),
/// so the input picker can meter every one.
fn input_config_wide(device: &cpal::Device, rate: f64, channels: u16) -> Option<cpal::SupportedStreamConfig> {
    let own = device.default_input_config().map_or(0, |c| c.channels());
    input_config_at(device, rate, wide_channels(own, channels)).or_else(|| input_config_at(device, rate, channels))
}

/// The channels to open a device with: those the inputs need, or the
/// device's own (`own`, 0 if unknown) when it has more, up to 64.
fn wide_channels(own: u16, needed: u16) -> u16 {
    own.min(64).max(needed)
}

/// An input stream config at `rate` with at least `channels` channels,
/// preferring float samples and the fewest channels.
fn input_config_at(device: &cpal::Device, rate: f64, channels: u16) -> Option<cpal::SupportedStreamConfig> {
    let mut ranges: Vec<_> = device.supported_input_configs().ok()?.filter(|r| r.channels() >= channels).collect();
    ranges.sort_by_key(|r| (r.sample_format() != SampleFormat::F32, r.channels()));
    ranges.into_iter().find_map(|r| r.try_with_sample_rate(rate as u32))
}

/// Opens and starts an input stream that hands `take` its audio in f32, interleaved, with
/// buffers of `frames` if the device takes them (the outputs' size: a bigger input buffer
/// is heard as delay), else its default. `lost` is set if the stream stops.
pub(crate) fn input_stream(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    frames: Option<u32>,
    lost: &Arc<AtomicBool>,
    take: impl FnMut(&[f32]) + Send + 'static,
) -> Result<cpal::Stream, String> {
    let take = Arc::new(Mutex::new(take));
    let open = |size: BufferSize| {
        let take = take.clone();
        // Only this stream's callback locks it, so it never waits.
        let take = move |data: &[f32]| {
            if let Ok(mut t) = take.try_lock() {
                t(data)
            }
        };
        let lost = lost.clone();
        let error = move |err: cpal::Error| match err.kind() {
            ErrorKind::Xrun => {}
            ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated => {
                lost.store(true, Ordering::Release);
                crate::note(&format!("audio input lost: {err}"));
            }
            _ => crate::note(&format!("audio input error: {err}")),
        };
        match config.sample_format() {
            // Sound that comes as it is wanted is handed on where it lies.
            SampleFormat::F32 => device
                .build_input_stream::<f32, _, _>(
                    cpal::StreamConfig { buffer_size: size, ..config.config() },
                    move |data: &[f32], _| take(data),
                    error,
                    None,
                )
                .map_err(|e| e.to_string()),
            SampleFormat::I16 => build_input::<i16>(device, config, size, take, error),
            SampleFormat::I32 => build_input::<i32>(device, config, size, take, error),
            SampleFormat::U16 => build_input::<u16>(device, config, size, take, error),
            other => Err(format!("unsupported sample format {other:?}")),
        }
    };
    let size = buffer_frames(config, frames);
    let stream = match open(size) {
        Err(e) if size != BufferSize::Default => {
            crate::note(&format!("audio input: {size:?} refused ({e}); using the device's default"));
            open(BufferSize::Default)
        }
        other => other,
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

fn build_input<T>(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    buffer_size: BufferSize,
    mut take: impl FnMut(&[f32]) + Send + 'static,
    error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels() as usize;
    let mut scratch = vec![0.0f32; 16_384 * channels];
    device
        .build_input_stream::<T, _, _>(
            cpal::StreamConfig { buffer_size, ..config.config() },
            move |data: &[T], _| {
                if scratch.len() < data.len() {
                    // Rare: a device delivering more than asked for.
                    scratch.resize(data.len(), 0.0);
                }
                let buf = &mut scratch[..data.len()];
                for (s, d) in buf.iter_mut().zip(data) {
                    *s = <f32 as FromSample<T>>::from_sample_(*d);
                }
                take(buf);
            },
            error,
            None,
        )
        .map_err(|e| e.to_string())
}

/// An output stream playing; dropping it stops it.
pub(crate) enum Playing {
    Cpal(#[allow(dead_code)] cpal::Stream),
    #[cfg(target_os = "android")]
    Shared(#[allow(dead_code)] crate::aaudio::Stream),
    #[cfg(windows)]
    Wasapi {
        _stream: crate::wasapi::Stream,
    },
    #[cfg(target_os = "macos")]
    Hogged {
        _stream: cpal::Stream,
        _hog: crate::hog::Hog,
    },
}

/// Android plays through the phone's own path, its sound effects and equaliser applied, rather than the
/// low-latency one that passes them by. Read as the outputs open.
static PHONE_EFFECTS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// How long what is handed to the output waits before it is heard, in microseconds; nought where it is not known.
pub(crate) static OUTPUT_DELAY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Something was asked of the sound: an output paused for silence starts again at once.
pub(crate) fn wake() {
    #[cfg(target_os = "android")]
    crate::aaudio::wake();
}

/// How long what the engine plays takes to be heard, in seconds, as the output last told; nought where it does
/// not tell. What is shown in time with the music is shown this much after the engine plays it.
pub fn output_delay() -> f64 {
    f64::from(OUTPUT_DELAY.load(Ordering::Relaxed)) / 1e6
}

/// The clock device plays through a path that calls back in bursts (Android's sound effects path).
static BURSTY: AtomicBool = AtomicBool::new(false);

/// Whether Android's outputs open on the phone's own path, its sound effects on; elsewhere it does nothing.
pub fn set_phone_effects(on: bool) {
    PHONE_EFFECTS.store(on, Ordering::Relaxed);
}

/// Opens and starts an output stream that `fill` renders in f32, with
/// buffers of `frames` if the device takes them, else its default.
fn stream(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    frames: Option<u32>,
    health: &Arc<Health>,
    lost: Option<Arc<AtomicBool>>,
    routes: Vec<usize>,
    fill: impl FnMut(&mut [f32]) + Send + 'static,
) -> Result<Playing, String> {
    BURSTY.store(false, Ordering::Relaxed);
    #[cfg(target_os = "android")]
    let fill = {
        use crate::aaudio::Path;
        use crate::driver::Driver;
        let path = match crate::driver::driver() {
            Driver::Exclusive => Some(Path::Exclusive),
            Driver::LowLatency => Some(Path::LowLatency),
            Driver::PhoneEffects => Some(Path::Effects),
            Driver::Host(_) => None,
            _ if PHONE_EFFECTS.load(Ordering::Relaxed) => Some(Path::Effects),
            // Auto takes our own AAudio paths first; cpal's, which played without a dropout before them, is
            // what every refusal (or a path that keeps running dry) falls back to.
            _ => Some(Path::Exclusive),
        };
        let handed = Arc::new(Mutex::new(Some(fill)));
        if let Some(path) = path {
            match crate::aaudio::open(path, config, frames, health, lost.clone(), &handed) {
                Ok((s, took)) => {
                    BURSTY.store(took == Path::Effects, Ordering::Relaxed);
                    return Ok(Playing::Shared(s));
                }
                Err(e) => crate::note(&format!("audio output: AAudio refused every path ({e}); cpal's instead")),
            }
        }
        let mut f = handed.lock().ok().and_then(|mut f| f.take()).ok_or("the output's renderer was lost")?;
        move |data: &mut [f32]| f(data)
    };
    #[cfg(windows)]
    let fill = {
        use crate::driver::Driver;
        use crate::wasapi::Mode;
        // Auto takes the engine's least shared period; exclusive only when picked, as it takes the device from
        // every other app. cpal's WASAPI, which played without a dropout before, is what a refusal falls to.
        let mode = match crate::driver::driver() {
            Driver::Exclusive => Some(Mode::Exclusive),
            Driver::Auto | Driver::LowLatency => Some(Mode::LowLatency),
            _ => None,
        };
        let handed = Arc::new(Mutex::new(Some(fill)));
        if let Some(mode) = mode {
            match crate::wasapi::open(mode, device, config, frames, health, lost.clone(), &handed) {
                Ok(s) => return Ok(Playing::Wasapi { _stream: s }),
                Err(e) => crate::note(&format!("audio output: our WASAPI {mode:?} refused ({e}); cpal's instead")),
            }
        }
        let mut f = handed.lock().ok().and_then(|mut f| f.take()).ok_or("the output's renderer was lost")?;
        move |data: &mut [f32]| f(data)
    };
    #[cfg(target_os = "macos")]
    let hog = (crate::driver::driver() == crate::driver::Driver::Exclusive).then(|| crate::hog::Hog::take(device));
    let fill = Arc::new(Mutex::new(fill));
    let open = |size: BufferSize| {
        let fill = fill.clone();
        let routes = routes.clone();
        // Only this stream's callback locks it, so it never waits.
        let fill = move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
            let ts = info.timestamp();
            let ahead = match ts.playback.duration_since(ts.callback).as_micros() as u32 {
                // A device that says nothing says nought.
                0 => u32::MAX,
                us => us,
            };
            for &r in &routes {
                if let Some(a) = AHEAD.get(r) {
                    a.store(ahead, Ordering::Relaxed);
                }
            }
            match fill.try_lock() {
                Ok(mut f) => f(data),
                Err(_) => data.fill(0.0),
            }
        };
        let health = health.clone();
        let lost = lost.clone();
        let error = move |err: cpal::Error| health.stream_error(&err, lost.as_deref().unwrap_or(&health.lost));
        match config.sample_format() {
            // Sound the device takes as it is made is made where the device reads it.
            SampleFormat::F32 => device
                .build_output_stream::<f32, _, _>(
                    cpal::StreamConfig { buffer_size: size, ..config.config() },
                    move |data: &mut [f32], info: &_| fill(data, info),
                    error,
                    None,
                )
                .map_err(|e| e.to_string()),
            SampleFormat::I16 => build::<i16>(device, config, size, fill, error),
            SampleFormat::I32 => build::<i32>(device, config, size, fill, error),
            SampleFormat::U16 => build::<u16>(device, config, size, fill, error),
            other => Err(format!("unsupported sample format {other:?}")),
        }
    };
    let size = buffer_frames(config, frames);
    let stream = match open(size) {
        Err(e) if size != BufferSize::Default => {
            crate::note(&format!("audio output: {size:?} refused ({e}); using the device's default"));
            open(BufferSize::Default)
        }
        other => other,
    }?;
    stream.play().map_err(|e| e.to_string())?;
    #[cfg(target_os = "macos")]
    if let Some(Some(h)) = hog {
        return Ok(Playing::Hogged { _stream: stream, _hog: h });
    }
    Ok(Playing::Cpal(stream))
}

fn build<T>(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    buffer_size: BufferSize,
    mut fill: impl FnMut(&mut [f32], &cpal::OutputCallbackInfo) + Send + 'static,
    error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    // Scratch buffer, sized generously up front so the callback does not allocate.
    let channels = config.channels() as usize;
    let mut scratch = vec![0.0f32; 16_384 * channels];
    // A 16-bit output is dithered on the way down; wider ones keep more than the mix's noise anyway.
    let mut dither = (std::mem::size_of::<T>() == 2).then(Dither::new);
    device
        .build_output_stream::<T, _, _>(
            cpal::StreamConfig { buffer_size, ..config.config() },
            move |data: &mut [T], info: &_| {
                if scratch.len() < data.len() {
                    scratch.resize(data.len(), 0.0);
                }
                let buf = &mut scratch[..data.len()];
                fill(buf, info);
                if let Some(d) = &mut dither {
                    // Rounded here to a whole step: the conversion after truncates, which dither can't undo.
                    for s in buf.iter_mut() {
                        *s = (*s * 32_768.0 + d.offset()).round() / 32_768.0;
                    }
                }
                for (d, s) in data.iter_mut().zip(buf.iter()) {
                    *d = T::from_sample(*s);
                }
            },
            error,
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_with_no_rate_chosen_runs_at_its_mixers_48k() {
        assert_eq!(unchosen_rate(96_000.0, true, || true), 48_000.0);
        assert_eq!(unchosen_rate(96_000.0, true, || false), 96_000.0);
        assert_eq!(unchosen_rate(44_100.0, true, || unreachable!()), 44_100.0);
        assert_eq!(unchosen_rate(96_000.0, false, || unreachable!()), 96_000.0);
    }
    use crate::engine::OUTPUT_CHANNELS;

    #[cfg(unix)]
    #[test]
    fn monotonic_clock_reads_whole_nanoseconds_and_keeps_time() {
        let wall = std::time::Instant::now();
        let a = monotonic_ns();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let b = monotonic_ns();
        let took = wall.elapsed();
        assert!(a > 0, "{a}");
        let passed = u128::try_from(b - a).unwrap();
        assert!((20_000_000..=took.as_nanos() + 1_000_000).contains(&passed), "{passed} ns in {took:?}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn outputs_calibrate_together_and_line_up() {
        // The phone's speaker straight from the engine, a USB card behind its queue, a Bluetooth speaker.
        let rate = 16_000;
        let routes = [0, 2, 5];
        let delays_in = [160, 1_400, 4_000];
        let from = 3_000;
        let mut heard = vec![0.0; (crate::round_trip::listen_seconds(6) * f64::from(rate)) as usize];
        for (&r, &late) in routes.iter().zip(&delays_in) {
            let p = Probe::new(r, f64::from(rate));
            for made in from..from + heard.len() as u64 {
                let at = (made - from) as usize + late;
                if let Some(h) = heard.get_mut(at) {
                    *h += p.after(made, from) * 0.2;
                }
            }
        }
        let mask = routes.iter().map(|r| 1 << r).sum();
        let found = heard_at(mask, &heard, rate);
        let whole: Vec<_> = found.iter().map(|f| f.map(|f| f.round() as usize)).collect();
        assert_eq!([whole[0], whole[2], whole[5]], delays_in.map(Some));
        assert_eq!(found.iter().flatten().count(), 3);
        let secs: Vec<_> = whole.iter().map(|f| f.map(|f| f as f64 / f64::from(rate))).collect();
        let hold = aligned(&secs, &[0.0; 16], &[]);
        assert!((hold[0] - 0.24).abs() < 1e-9 && (hold[2] - 0.1625).abs() < 1e-9 && hold[5] == 0.0, "{hold:?}");
    }

    #[test]
    fn the_first_wired_main_output_keeps_the_time_unless_one_is_picked() {
        let r = |role, device: &str| Route { role, device: device.into(), pair: 0 };
        let mut setup = AudioSetup {
            routes: vec![
                r(Role::Headphones, "Phone speaker"),
                r(Role::Master, "JBL Flip Bluetooth"),
                r(Role::Master, "USB Audio CODEC"),
                r(Role::Master, "Scarlett 2i2"),
            ],
            ..AudioSetup::default()
        };
        assert_eq!(clock_device(&setup), "USB Audio CODEC");
        setup.clock = Some("Scarlett 2i2".into());
        assert_eq!(clock_device(&setup), "Scarlett 2i2");
        // One picked that no output plays on any more is passed over.
        setup.clock = Some("Gone".into());
        assert_eq!(clock_device(&setup), "USB Audio CODEC");
        setup.routes.truncate(2);
        assert_eq!(clock_device(&setup), "JBL Flip Bluetooth");
    }

    #[test]
    fn faster_outputs_wait_for_the_slowest_by_what_they_report() {
        // The clock device 10 ms, a USB interface behind its ring 25 ms, Bluetooth 180 ms: the first two are held
        // back to the Bluetooth speaker; lined up, they stay so when measured again.
        let held = aligned(&[Some(0.010), Some(0.025), Some(0.180)], &[0.0, 0.0, 0.0], &[]);
        assert!((held[0] - 0.170).abs() < 1e-9 && (held[1] - 0.155).abs() < 1e-9 && held[2] == 0.0, "{held:?}");
        let again = aligned(&[Some(0.180), Some(0.180), Some(0.180)], &held, &[]);
        assert!(again.iter().zip(&held).all(|(a, h)| (a - h).abs() < 1e-9), "{again:?}");
    }

    #[test]
    fn a_device_going_away_beside_the_main_one_leaves_the_main_playing() {
        let reg = ControlRegistry::new();
        let health = Health::new(&reg);
        let other = AtomicBool::new(false);
        health.stream_error(&ErrorKind::DeviceNotAvailable.into(), &other);
        assert!(other.load(Ordering::Acquire));
        assert!(!health.lost.load(Ordering::Acquire), "the clock device is still there");
    }

    #[test]
    fn a_route_is_held_back_as_set() {
        let mut line = Line::new(15, 1000.0, false);
        set_route_delay(15, 0.003);
        let heard: Vec<f32> = (1..=6).map(|i| line.pass([i as f32, -(i as f32)])[0]).collect();
        assert_eq!(heard, [0.0, 0.0, 0.0, 1.0, 2.0, 3.0]);
        set_route_delay(15, 9.0);
        assert!((route_delay(15) - MAX_ROUTE_DELAY).abs() < 1e-9);
        set_route_delay(15, 0.0);
    }

    /// The largest step between frames of route `r`'s line as its hold-back goes from `from` to `to` seconds
    /// mid-tone, and the hold-back it settles on, in seconds.
    fn step_through_change(r: usize, from: f64, to: f64) -> (f32, f64) {
        let rate = 48_000.0;
        let mut line = Line::new(r, rate, false);
        set_route_delay(r, from);
        let tone = |i: usize| ((i as f64 * 440.0 / rate).fract() * std::f64::consts::TAU).sin() as f32;
        let (mut last, mut worst) = (0.0f32, 0.0f32);
        for i in 0..(rate as usize * 8) {
            if i == rate as usize {
                set_route_delay(r, to);
            }
            let v = line.pass([tone(i), tone(i)])[0];
            if i > rate as usize / 2 {
                worst = worst.max((v - last).abs());
            }
            last = v;
        }
        set_route_delay(r, 0.0);
        (worst, line.now / rate)
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
    fn a_small_change_of_hold_back_slews_without_a_click() {
        let tone_step = (std::f32::consts::TAU * 440.0 / 48_000.0).sin();
        let (worst, settled) = step_through_change(13, 0.150, 0.157);
        assert!(worst < tone_step * 1.01, "a step of {worst}, the tone's own {tone_step}");
        assert!((settled - 0.157).abs() < 1e-6);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
    fn a_big_change_of_hold_back_crossfades_without_a_click() {
        let tone_step = (std::f32::consts::TAU * 440.0 / 48_000.0).sin();
        let (worst, settled) = step_through_change(14, 0.0, 0.2913);
        assert!(worst < tone_step * 1.2, "a step of {worst}, the tone's own {tone_step}");
        assert!((settled - 0.2913).abs() < 1e-6);
    }

    #[test]
    fn the_cue_is_left_out_of_lining_up_and_the_rest_wait_for_the_slowest() {
        let found = [Some(0.012), Some(0.003), Some(0.210), Some(0.050)];
        let holds = aligned(&found, &[0.0, 0.0, 0.0, 0.0], &[true, false, true, true]);
        let ms: Vec<i64> = holds.iter().map(|h| (h * 1000.0).round() as i64).collect();
        assert_eq!(ms, [198, 0, 0, 160]);
    }

    fn input_route(role: InputRole, device: &str, channel: u16, mono: bool) -> InputRoute {
        InputRoute { role, device: device.to_string(), channel, mono }
    }

    fn tap(first: usize, stereo: bool) -> (Tap, rtrb::Consumer<f32>) {
        let (tx, rx) = rtrb::RingBuffer::new(64);
        let heard = Arc::new(AtomicBool::new(false));
        (Tap { first, stereo, tx, heard }, rx)
    }

    fn drain(rx: &mut rtrb::Consumer<f32>) -> Vec<f32> {
        std::iter::from_fn(|| rx.pop().ok()).collect()
    }

    /// Two frames of a four-channel device: channel c of frame f is
    /// `f * 10 + c + 1`.
    const FOUR: [f32; 8] = [1.0, 2.0, 3.0, 4.0, 11.0, 12.0, 13.0, 14.0];

    #[test]
    fn a_mono_input_hears_its_channel_in_both_sides() {
        let (t, mut rx) = tap(2, false);
        let mut taps = [t];
        fan_out(&mut taps, 4, &FOUR);
        assert_eq!(drain(&mut rx), [3.0, 3.0, 13.0, 13.0]);
        assert!(taps[0].heard.load(Ordering::Relaxed));
    }

    #[test]
    fn a_stereo_input_takes_its_pair() {
        let (t, mut rx) = tap(0, true);
        fan_out(&mut [t], 4, &FOUR);
        assert_eq!(drain(&mut rx), [1.0, 2.0, 11.0, 12.0]);
    }

    #[test]
    fn two_inputs_share_one_stream_of_their_device() {
        let (a, mut ra) = tap(0, true);
        let (b, mut rb) = tap(3, false);
        let mut taps = [a, b];
        fan_out(&mut taps, 4, &FOUR);
        assert_eq!(drain(&mut ra), [1.0, 2.0, 11.0, 12.0]);
        assert_eq!(drain(&mut rb), [4.0, 4.0, 14.0, 14.0]);

        // Silence on one input's channel leaves it unheard.
        let (c, _rc) = tap(0, false);
        let (d, _rd) = tap(1, false);
        let mut taps = [c, d];
        fan_out(&mut taps, 2, &[0.0, 0.5, 0.0, 0.5]);
        assert!(!taps[0].heard.load(Ordering::Relaxed));
        assert!(taps[1].heard.load(Ordering::Relaxed));
    }

    #[test]
    fn a_full_queue_drops_only_its_own_input() {
        let (tx, mut full) = rtrb::RingBuffer::new(2);
        let a = Tap { first: 0, stereo: true, tx, heard: Arc::new(AtomicBool::new(false)) };
        let (b, mut rb) = tap(2, true);
        fan_out(&mut [a, b], 4, &FOUR);
        assert_eq!(drain(&mut full), [1.0, 2.0]);
        assert_eq!(drain(&mut rb), [3.0, 4.0, 13.0, 14.0]);
    }

    #[test]
    fn eight_auxiliary_inputs_by_name_and_number() {
        assert_eq!(InputRole::AUXILIARIES.len(), 8);
        for (n, role) in (1..).zip(InputRole::AUXILIARIES) {
            assert_eq!(role.aux_number(), Some(n));
            assert_eq!(InputRole::from_name(role.name()), Some(role));
            assert_eq!(role.index(), AUXILIARIES[n - 1]);
            assert!(role.can_be_stereo());
        }
        // Saved names from before stay the same.
        assert_eq!(InputRole::Auxiliary.name(), "auxiliary");
        assert_eq!(InputRole::Auxiliary3.name(), "auxiliary3");
        assert_eq!(InputRole::Microphone.aux_number(), None);
        assert_eq!(InputRole::Microphone.index(), MICROPHONE);
    }

    #[test]
    fn each_channel_of_an_input_device_has_a_meter() {
        let levels = Levels::new(4);
        // Two frames of four channels; channel 3 is silent.
        levels.meter(4, &[0.1, -0.5, 0.0, 0.2, 0.3, 0.25, 0.0, -0.9]);
        levels.meter(4, &[0.05, 0.0, 0.0, 0.0]);
        assert_eq!(levels.take(), [0.3, 0.5, 0.0, 0.9]);
        // Read, they start over.
        assert_eq!(levels.take(), [0.0; 4]);
        // A clipping channel reads over 1; garbage doesn't stick.
        levels.meter(4, &[1.5, f32::NAN, 0.0, 0.0]);
        let got = levels.take();
        assert_eq!(got[0], 1.5);
        assert_eq!(got[1], 0.0);
    }

    #[test]
    fn input_devices_open_with_all_their_channels() {
        // A four-input interface opens with all four, for the meters, even
        // when one stereo input on 1/2 is all that plays.
        assert_eq!(wide_channels(4, 2), 4);
        // An input past what the default config says still gets its own.
        assert_eq!(wide_channels(2, 6), 6);
        // Unknown, or a driver offering hundreds: what the inputs need, or
        // at most 64.
        assert_eq!(wide_channels(0, 2), 2);
        assert_eq!(wide_channels(512, 2), 64);
    }

    #[test]
    fn inputs_open_each_device_once() {
        // The saved Aux 1 to 3 routes, as before: two on the M4, one on a
        // second interface, and the microphone on the system default.
        let inputs = [
            input_route(InputRole::Auxiliary, "M4", 0, false),
            input_route(InputRole::Auxiliary3, "Other", 0, true),
            input_route(InputRole::Auxiliary2, "M4", 2, true),
            input_route(InputRole::Microphone, "", 3, true),
            // A second route for a role doesn't count.
            input_route(InputRole::Auxiliary, "Other", 1, false),
        ];
        let groups = group_inputs(&inputs);
        let summary: Vec<(&str, Vec<(InputRole, u16)>)> =
            groups.iter().map(|(d, rs)| (d.as_str(), rs.iter().map(|r| (r.role, r.channel)).collect())).collect();
        assert_eq!(
            summary,
            [
                ("", vec![(InputRole::Microphone, 3)]),
                ("M4", vec![(InputRole::Auxiliary, 0), (InputRole::Auxiliary2, 2)]),
                ("Other", vec![(InputRole::Auxiliary3, 0)]),
            ]
        );
    }

    /// A meter with `seconds` of callbacks behind it, each `period` long
    /// and taking `share` of it.
    fn metered(seconds: f64, period: f64, share: f64) -> (Arc<ControlRegistry>, Meter) {
        let reg = ControlRegistry::new();
        let mut meter = Meter::new(Health::new(&reg));
        for _ in 0..(seconds / period) as usize {
            meter.measure(
                Instant::now() - Duration::from_secs_f64(period * share),
                None,
                period,
                crate::engine::Split::default(),
            );
        }
        (reg, meter)
    }

    fn app(reg: &ControlRegistry, item: &str) -> f64 {
        reg.get("[App]", item).unwrap().get()
    }

    /// Tiny callbacks spread over a burst's time are their share of the wall time, not of their few frames.
    #[cfg_attr(miri, ignore = "reads the thread's CPU time through getrusage, which Miri cannot call")]
    #[test]
    fn tiny_callbacks_are_measured_on_the_time_they_had() {
        let reg = ControlRegistry::new();
        let mut meter = Meter::new(Health::new(&reg));
        meter.elapsed = HEALTH_WARMUP;
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(3));
            meter.measure(Instant::now() - Duration::from_micros(30), None, 0.0025, crate::engine::Split::default());
        }
        let usage = app(&reg, "audio_latency_usage");
        assert!(usage < 10.0, "{usage}");
    }

    #[cfg_attr(miri, ignore = "reads the thread's CPU time through getrusage, which Miri cannot call")]
    #[test]
    fn measures_the_share_of_each_buffer_used() {
        let (reg, _) = metered(2.0, 0.01, 0.2);
        let usage = app(&reg, "audio_latency_usage");
        assert!((19.0..30.0).contains(&usage), "{usage}");
        assert!(app(&reg, "audio_latency_peak") >= usage);
        assert_eq!(app(&reg, "audio_latency_overload_count"), 0.0);
    }

    #[cfg_attr(miri, ignore = "reads the thread's CPU time through getrusage, which Miri cannot call")]
    #[test]
    fn counts_slow_and_late_callbacks_as_dropouts() {
        let (reg, mut meter) = metered(2.0, 0.01, 0.2);
        // Took longer than its buffer.
        meter.measure(Instant::now() - Duration::from_millis(15), None, 0.01, crate::engine::Split::default());
        assert_eq!(app(&reg, "audio_dropouts_slow"), 1.0);
        // Came four buffers after the one before.
        meter.measure(Instant::now() + Duration::from_millis(40), None, 0.01, crate::engine::Split::default());
        assert_eq!(app(&reg, "audio_dropouts_late"), 1.0);
        if DEVICE_COUNTS {
            // The system's buffer covered both: only what it says it missed is a dropout.
            assert_eq!(app(&reg, "audio_latency_overload_count"), 0.0);
            return;
        }
        assert_eq!(app(&reg, "audio_latency_overload_count"), 2.0);
        // The light goes out half a second later.
        for _ in 0..60 {
            meter.measure(Instant::now(), None, 0.01, crate::engine::Split::default());
        }
        assert_eq!(app(&reg, "audio_latency_overload"), 0.0);
        assert_eq!(app(&reg, "audio_latency_overload_count"), 2.0);
    }

    #[cfg_attr(miri, ignore = "reads the thread's CPU time through getrusage, which Miri cannot call")]
    #[test]
    fn a_slow_callback_says_how_long_it_was_off_the_cpu_and_what_it_did() {
        let (_, mut meter) = metered(2.0, 0.01, 0.2);
        let (start, cpu) = (Instant::now(), thread_cpu_ns());
        // Asleep, as a thread kept off its core is.
        std::thread::sleep(Duration::from_millis(30));
        let split = crate::engine::Split {
            commands_ns: 100_000,
            decks_ns: 250_000,
            total_ns: 500_000,
            swapped: 0b10,
            freed: 0,
        };
        meter.measure(start, cpu, 0.01, split);
        let slow = meter.health.slow_record.take().expect("kept");
        assert!(slow.took_us >= 30_000, "{slow:?}");
        assert_eq!(slow.burst_us, 10_000);
        // Some machines count a thread's time on a core in whole ticks of 10 ms, and a busy one can charge a tick to
        // each end of the sleep: still, most of the time was spent off the core.
        if let Some(cpu) = slow.cpu_us {
            assert!(slow.took_us - cpu >= 5_000, "{slow:?}");
        }
        let said = slow.say();
        assert!(said.contains("100 us taking commands, 250 us the decks, 150 us mixing and effects"), "{said}");
        assert!(said.contains("deck 2 given other audio"), "{said}");
        // Where the system doesn't say a thread's time on a core, the engine's share is told all the same.
        let said = Slow { cpu_us: None, ..slow }.say();
        assert!(said.contains("(the engine 500 us: 100 us taking commands, 250 us the decks"), "{said}");
        assert!(meter.health.slow_record.take().is_none(), "told once");
        // One within its buffer is not kept.
        meter.measure(Instant::now(), thread_cpu_ns(), 0.01, crate::engine::Split::default());
        assert!(meter.health.slow_record.take().is_none());
    }

    #[test]
    #[ignore = "a timing, not a check"]
    fn what_watching_each_callback_costs() {
        let n = 100_000;
        let start = Instant::now();
        for _ in 0..n {
            std::hint::black_box((thread_cpu_ns(), thread_faults()));
        }
        println!(
            "the thread's time and page faults: {:.2} us a callback",
            start.elapsed().as_secs_f64() * 1e6 / n as f64
        );
    }

    #[test]
    fn the_slowest_callback_is_the_one_kept() {
        let record = SlowRecord::default();
        let slow = |took_us| Slow { took_us, burst_us: 20_000, ..Slow::default() };
        record.offer(&slow(30_000));
        record.offer(&slow(300_000));
        record.offer(&slow(40_000));
        assert_eq!(record.take().map(|s| s.took_us), Some(300_000));
        assert_eq!(record.take(), None);
    }

    #[test]
    fn the_audio_threads_cores_coming_and_going_do_not_fill_the_log() {
        let secs = |s| Some(Duration::from_secs(s));
        assert!(!standing_news((0, 0), (0, 0b1110_0000), None), "nothing read yet");
        assert!(standing_news((0, 0), (5, 0b1110_0000), None), "the first is said");
        assert!(!standing_news((5, 0b1110_0000), (5, 0b1110_0000), secs(600)));
        assert!(!standing_news((5, 0b1110_0000), (5, 0b0010_0000), secs(5)), "a core parked a moment ago");
        assert!(standing_news((5, 0b1110_0000), (5, 0b0010_0000), secs(60)));
        assert!(standing_news((5, 0b1110_0000), (7, 0b1110_0000), secs(1)), "its priority is said at once");
    }

    #[test]
    fn the_audio_threads_standing_is_said_plainly() {
        assert_eq!(cores_text(0b1110_0000), "5-7");
        assert_eq!(cores_text(0b0111_0101), "0, 2, 4-6");
        assert_eq!(cores_text(0), "any core");
        let st = crate::background::Standing { realtime: false, nice: -19, cores: 0b1110_0000 };
        assert_eq!(
            say_standing(pack_standing(st, Some(true)), st.cores, Some((-19, 0b1110_0000))),
            "audio thread: asked nice -19 on cores 5-7, runs at nice -19 with normal scheduling on cores 5-7; \
             a performance hint session open"
        );
        let st = crate::background::Standing { realtime: false, nice: -19, cores: 0b0100_0000 };
        assert_eq!(
            say_standing(pack_standing(st, Some(true)), st.cores, Some((-19, 0b1110_0000))),
            "audio thread: asked nice -19 on cores 5-7, runs at nice -19 with normal scheduling on cores 6 \
             (5, 7 parked by the system); a performance hint session open"
        );
        let st = crate::background::Standing { realtime: false, nice: -19, cores: 0b0101_1000 };
        assert_eq!(
            say_standing(pack_standing(st, Some(true)), st.cores, Some((-19, 0b1110_0000))),
            "audio thread: asked nice -19 on cores 5-7, runs at nice -19 with normal scheduling on cores 3-4, 6 \
             (5, 7 parked by the system, so 3-4 borrowed); a performance hint session open"
        );
        let st = crate::background::Standing { realtime: true, nice: 0, cores: 0b11 };
        assert_eq!(
            say_standing(pack_standing(st, None), st.cores, None),
            "audio thread: runs at nice 0 with real-time scheduling on cores 0-1; no performance hint session"
        );
    }

    #[cfg_attr(miri, ignore = "reads the thread's CPU time through getrusage, which Miri cannot call")]
    #[test]
    fn ignores_the_first_second() {
        let (reg, mut meter) = metered(0.5, 0.01, 0.2);
        meter.measure(Instant::now() - Duration::from_millis(15), None, 0.01, crate::engine::Split::default());
        assert_eq!(app(&reg, "audio_latency_overload_count"), 0.0);
        assert_eq!(app(&reg, "audio_latency_usage"), 0.0);
    }

    fn route(role: Role, device: &str, pair: u16) -> Route {
        Route { role, device: device.into(), pair }
    }

    #[test]
    fn a_controllers_sound_card_takes_master_and_headphones() {
        let dev = |name: &str, channels| OutputDevice { name: name.into(), channels, buffer: None };
        let devices = [dev("Speakers (Realtek)", 2), dev("DDJ-FLX4", 4)];
        let routes = controller_routes(&devices).unwrap();
        assert_eq!(routes, [route(Role::Master, "DDJ-FLX4", 0), route(Role::Headphones, "DDJ-FLX4", 1)]);
        // Without headphone outputs, or without a controller, nothing.
        assert_eq!(controller_routes(&[dev("DDJ-200", 2)]), None);
        assert_eq!(controller_routes(&[dev("Scarlett 4i4", 4)]), None);
    }

    #[test]
    fn renders_deck_pairs_only_up_to_the_last_one_routed() {
        let mut setup = AudioSetup::default();
        setup.routes.push(route(Role::Headphones, "", 1));
        assert_eq!(render_width(&setup), MIX_CHANNELS);
        setup.routes.push(route(Role::Deck2, "", 2));
        assert_eq!(render_width(&setup), 10);
        setup.routes.push(route(Role::Sampler, "", 3));
        assert_eq!(render_width(&setup), OUTPUT_CHANNELS);
        assert!(Role::Deck1.is_tap() && Role::Sampler.is_tap());
        assert!(!Role::Booth.is_tap());
        assert!(Role::ALL.iter().all(|r| Role::from_name(r.name()) == Some(*r)));
    }

    #[test]
    fn warns_when_deck_outputs_leave_the_master_device() {
        let mut setup = AudioSetup { routes: vec![route(Role::Master, "BlackHole 16ch", 0)], ..AudioSetup::default() };
        setup.routes.push(route(Role::Deck1, "BlackHole 16ch", 1));
        setup.routes.push(route(Role::Headphones, "DDJ-FLX4", 1));
        assert!(!deck_outputs_split(&setup));
        setup.routes.push(route(Role::Deck2, "DDJ-FLX4", 0));
        assert!(deck_outputs_split(&setup));
    }

    #[test]
    fn an_external_mixer_frees_the_master_device() {
        let mut setup = AudioSetup {
            routes: vec![
                route(Role::Master, "Mac speakers", 0),
                route(Role::Deck1, "DJM-A9", 0),
                route(Role::Deck2, "DJM-A9", 1),
            ],
            ..AudioSetup::default()
        };
        assert_eq!(clock_device(&setup), "Mac speakers");
        setup.external_mixer = true;
        assert!(!setup.in_use(&setup.routes[0]));
        assert!(setup.in_use(&setup.routes[1]));
        assert_eq!(clock_device(&setup), "DJM-A9");
        assert!(!deck_outputs_split(&setup));
    }

    #[test]
    fn device_errors_count_dropouts_and_losses() {
        let reg = ControlRegistry::new();
        let health = Health::new(&reg);
        health.stream_error(&ErrorKind::Xrun.into(), &health.lost);
        assert_eq!(app(&reg, "audio_latency_overload_count"), 1.0);
        assert!(!health.lost.load(Ordering::Acquire));
        health.stream_error(&ErrorKind::DeviceNotAvailable.into(), &health.lost);
        assert!(health.lost.load(Ordering::Acquire));
        health.stream_error(&ErrorKind::RealtimeDenied.into(), &health.lost);
        assert!(health.realtime_denied.load(Ordering::Relaxed));
    }

    #[test]
    fn small_callbacks_are_fed_from_whole_blocks() {
        let (mut block, mut taken, mut n) = (vec![0.0f32; 8], 8, 0.0);
        let mut calls = 0;
        let mut render = |b: &mut [f32]| {
            calls += 1;
            for x in b.iter_mut() {
                n += 1.0;
                *x = n;
            }
        };
        let mut heard = Vec::new();
        for len in [2, 4, 6, 3, 1] {
            let mut out = vec![0.0; len];
            reblock(&mut out, &mut block, &mut taken, &mut render);
            heard.extend(out);
        }
        assert_eq!(heard, (1..=16).map(|x| x as f32).collect::<Vec<_>>(), "in order, nothing lost");
        let mut out = vec![0.0; 8];
        reblock(&mut out, &mut block, &mut taken, &mut render);
        assert_eq!(out[0], 17.0, "a whole block renders straight in");
        assert_eq!(calls, 3, "two blocks of 8 for 16 frames, then one straight in");
    }
}
