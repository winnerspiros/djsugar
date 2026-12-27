//! Android's outputs on AAudio, opened the way Oboe opens them but in our own code: exclusive MMAP, shared low
//! latency, or the phone's effects path, each falling to the next when refused, the queue tuned by its dry runs.
//! The callback renders, converts and counts; a watcher thread does the rest (timestamps, disconnects, idling).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::aaudio_ffi::{
    self as ffi, Builder, PERFORMANCE_LOW_LATENCY, PERFORMANCE_NONE, SHARING_EXCLUSIVE, SHARING_SHARED,
};

use crate::output::Health;
use crate::quirks::{Quirks, NATIVE_RATE};
use crate::resample::{Quality, Resampler};
use crate::stream_policy::{frames_ahead, Idle, Idler, Reopen, Restarts};
use crate::tuner::Tuner;

/// Which of AAudio's paths a stream takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Path {
    /// Memory-mapped and the app's alone: the least delay, past the mixer and effects.
    Exclusive,
    /// Low latency, shared with other apps through the fast mixer.
    LowLatency,
    /// The ordinary path, the phone's sound effects and equaliser on, called back in larger bursts.
    Effects,
}

impl Path {
    const ALL: [Path; 3] = [Path::Exclusive, Path::LowLatency, Path::Effects];

    fn index(self) -> usize {
        self as usize
    }

    /// The path to try when this one is refused.
    fn next(self) -> Option<Path> {
        match self {
            Path::Exclusive => Some(Path::LowLatency),
            Path::LowLatency => Some(Path::Effects),
            Path::Effects => None,
        }
    }

    fn says(self) -> &'static str {
        match self {
            Path::Exclusive => "AAudio exclusive (MMAP)",
            Path::LowLatency => "AAudio low latency, shared",
            Path::Effects => "the phone's own path, its sound effects on",
        }
    }
}

/// A system property, empty when it is not set.
fn property(name: &str) -> String {
    let Ok(name) = std::ffi::CString::new(name) else { return String::new() };
    // PROP_VALUE_MAX is 92 bytes, the terminating nought included.
    let mut value = [0u8; 92];
    // SAFETY: the name is a terminated string and the value has room for the longest property and its nought.
    let len = unsafe { libc::__system_property_get(name.as_ptr(), value.as_mut_ptr().cast()) };
    String::from_utf8_lossy(&value[..usize::try_from(len).unwrap_or(0).min(value.len())]).into_owned()
}

/// The phone's quirks, from its system properties.
fn quirks() -> Quirks {
    let sdk = property("ro.build.version.sdk").parse().unwrap_or(0);
    Quirks::read(property, sdk)
}

/// Paths given up for this session: they kept dying, or kept running dry.
static DISTRUSTED: [AtomicBool; 3] = [AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false)];
/// The path whose stream was lost last, plus one; nought when none was.
static LOST_PATH: AtomicU8 = AtomicU8::new(0);
static RESTARTS: Mutex<[Restarts; 3]> = Mutex::new([Restarts::new(), Restarts::new(), Restarts::new()]);
/// The stream is paused for silence: its callbacks have stopped on purpose.
static PAUSED: AtomicBool = AtomicBool::new(false);
/// Something was asked of the sound since the watcher last looked.
static WOKEN: AtomicBool = AtomicBool::new(false);
static WATCHER: Mutex<Option<std::thread::Thread>> = Mutex::new(None);

/// Whether the output is paused for silence, so its stopped callbacks are not a stall.
pub(crate) fn paused() -> bool {
    PAUSED.load(Ordering::Relaxed)
}

/// Something was asked of the sound: a paused stream starts again at once.
pub(crate) fn wake() {
    WOKEN.store(true, Ordering::Relaxed);
    if PAUSED.load(Ordering::Relaxed) {
        if let Ok(w) = WATCHER.lock() {
            w.iter().for_each(std::thread::Thread::unpark);
        }
    }
}

fn lost_path(path: Path) {
    LOST_PATH.store(path as u8 + 1, Ordering::Relaxed);
}

/// What the callback tells the watcher, in counters only.
#[derive(Default)]
struct Told {
    /// The last callbacks played only silence.
    silent: AtomicBool,
    /// Who runs the renderer: [`RUN`], [`GIVE_BACK`] or [`GIVEN`].
    hand: AtomicU8,
    callbacks: AtomicU32,
}

/// The callback runs the renderer.
const RUN: u8 = 0;
/// The watcher asks for it back, to pause the stream.
const GIVE_BACK: u8 = 1;
/// The callback has handed it back and plays silence.
const GIVEN: u8 = 2;

/// An AAudio stream the watcher also reads.
struct Held(ffi::Stream);

// SAFETY: AAudio's getters, start and pause may be called from any thread; the stream is closed (dropped) only
// after the watcher has stopped.
unsafe impl Send for Held {}
// SAFETY: as above, every call made through a shared reference is one AAudio allows from any thread.
unsafe impl Sync for Held {}

/// An open AAudio stream, kept until the outputs let it go.
pub(crate) struct Stream {
    held: Arc<Held>,
    stop: Arc<AtomicBool>,
    watcher: Option<std::thread::JoinHandle<()>>,
    /// The watcher's thread, when this is the clock device's stream (the only one paused for silence).
    clock: Option<std::thread::ThreadId>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(w) = self.watcher.take() {
            w.thread().unpark();
            let _ = w.join();
        }
        if let Ok(mut w) = WATCHER.lock() {
            if w.as_ref().is_some_and(|t| Some(t.id()) == self.clock) {
                *w = None;
                PAUSED.store(false, Ordering::Relaxed);
            }
        }
        let _ = self.held.0.request_stop();
    }
}

/// How the engine's sound is made into the stream's when they differ: the phone's native rate kept by resampling,
/// a chip that only maps stereo given stereo.
struct Convert {
    from: usize,
    to: usize,
    resampler: Option<Resampler>,
    quality: Quality,
    rendered: Vec<f32>,
    resampled: Vec<f32>,
}

/// The most frames one callback is made for; a longer one is played as silence and counted.
const MOST_FRAMES: usize = 8192;

impl Convert {
    fn new(from: usize, to: usize, rate_from: u32, rate_to: u32) -> Self {
        let quality = Quality::for_cores(std::thread::available_parallelism().map_or(1, usize::from));
        let resampler = (rate_from != rate_to).then(|| Resampler::new(from, rate_from, rate_to, quality));
        let most = MOST_FRAMES * (rate_from as usize).div_ceil(rate_to as usize).max(1) + 64;
        Convert {
            from,
            to,
            resampler,
            quality,
            rendered: vec![0.0; most * from],
            resampled: vec![0.0; MOST_FRAMES * from],
        }
    }

    /// Frames of delay the resampler adds.
    fn delay(&self) -> f64 {
        self.resampler.as_ref().map_or(0.0, |_| self.quality.taps() as f64 / 2.0)
    }

    fn run(&mut self, out: &mut [f32], fill: &mut impl FnMut(&mut [f32])) -> bool {
        let frames = out.len() / self.to;
        if frames > MOST_FRAMES {
            out.fill(0.0);
            return false;
        }
        match self.resampler.as_mut() {
            Some(r) => {
                let need = r.needed(frames);
                let rendered = &mut self.rendered[..need * self.from];
                fill(rendered);
                let resampled = &mut self.resampled[..frames * self.from];
                r.process(rendered, resampled);
                crate::convert::remix(resampled, self.from, out, self.to);
            }
            None => {
                let rendered = &mut self.rendered[..frames * self.from];
                fill(rendered);
                crate::convert::remix(rendered, self.from, out, self.to);
            }
        }
        true
    }
}

const START_FAILED: &str = "would not start";

/// The largest block the engine renders at once when a path calls back with fewer frames than a burst.
const BLOCK_MOST: usize = 4096;

/// Opens `path`, or the next one the phone takes, playing what `fill` renders in f32, each callback `frames` long
/// if asked, else a burst. Paths that kept failing this session are passed over.
pub(crate) fn open<F>(
    mut path: Path,
    config: &cpal::SupportedStreamConfig,
    frames: Option<u32>,
    health: &Arc<Health>,
    lost: Option<Arc<AtomicBool>>,
    fill: &Arc<Mutex<Option<F>>>,
) -> Result<(Stream, Path), String>
where
    F: FnMut(&mut [f32]) + Send + 'static,
{
    let quirks = quirks();
    if let Some(was) = LOST_PATH.swap(0, Ordering::Relaxed).checked_sub(1).map(usize::from) {
        let decided = RESTARTS.lock().map(|mut r| r[was].lost(Instant::now())).unwrap_or(Reopen::Now);
        if decided == Reopen::GiveUp && !DISTRUSTED[was].swap(true, Ordering::Relaxed) {
            crate::note(&format!("audio output: {} keeps dying; not opened again this session", Path::ALL[was].says()));
        }
    }
    let mut retried = false;
    loop {
        let refused = if DISTRUSTED[path.index()].load(Ordering::Relaxed) {
            "it failed earlier".to_string()
        } else {
            match open_path(path, config, frames, health, lost.clone(), fill, &quirks) {
                Ok(stream) => return Ok((stream, path)),
                // Samsung's One UI 9 sometimes opens a stream that will not start; a new one does (Oboe #2463).
                Err(e) if e.starts_with(START_FAILED) && !std::mem::replace(&mut retried, true) => {
                    crate::note(&format!("audio output: {} {e}; opened again", path.says()));
                    continue;
                }
                Err(e) => e,
            }
        };
        let Some(next) = path.next() else { return Err(refused) };
        crate::note(&format!("audio output: {} refused ({refused}); {} instead", path.says(), next.says()));
        path = next;
    }
}

fn open_path<F>(
    path: Path,
    config: &cpal::SupportedStreamConfig,
    frames: Option<u32>,
    health: &Arc<Health>,
    lost: Option<Arc<AtomicBool>>,
    fill: &Arc<Mutex<Option<F>>>,
    quirks: &Quirks,
) -> Result<Stream, String>
where
    F: FnMut(&mut [f32]) + Send + 'static,
{
    let again = (health.clone(), lost.clone(), fill.clone());
    let channels = config.channels() as usize;
    let engine_rate = config.sample_rate();
    // The memory-mapped path runs at the hardware's 48 kHz in stereo (or mono where the chip plays it so): the
    // engine's sound is converted to that, as Oboe's flowgraph does, rather than the path given up.
    let (rate, out_channels) = if path == Path::Exclusive && !quirks.mmap_possible(engine_rate, channels) {
        if quirks.mmap_broken || channels > 2 {
            return Err(format!("this phone does not map {engine_rate} Hz in {channels} channels"));
        }
        (NATIVE_RATE, 2)
    } else {
        (engine_rate, channels)
    };
    let mut convert = (rate != engine_rate || out_channels != channels)
        .then(|| Convert::new(channels, out_channels, engine_rate, rate));
    let delay = convert.as_ref().map_or(0.0, Convert::delay);
    let (performance, sharing) = match path {
        Path::Exclusive => (PERFORMANCE_LOW_LATENCY, SHARING_EXCLUSIVE),
        Path::LowLatency => (PERFORMANCE_LOW_LATENCY, SHARING_SHARED),
        Path::Effects => (PERFORMANCE_NONE, SHARING_SHARED),
    };
    let (bottom, top) = if path == Path::Exclusive { (quirks.bottom, quirks.top) } else { (1, 0) };
    let shrinks = path != Path::Effects;
    let fps = f64::from(rate);
    let mut tuner = None::<Tuner>;
    // The renderer is handed over on the first callback, so the callback never locks after it, and handed back
    // the same way when the watcher pauses the stream.
    let handed = fill.clone();
    let shared = fill.clone();
    let mut fill = None::<F>;
    let told = Arc::new(Told::default());
    let heard = told.clone();
    let errors = health.clone();
    let watched = (health.clone(), lost.clone());
    let health = health.clone();
    let mut quiet = 0u32;
    // The engine renders whole bursts: a path that calls back with a few frames at a time is fed from the last
    // block, sized on the first callback within room kept here, so the callback never allocates.
    let mut block: Vec<f32> = Vec::with_capacity(BLOCK_MOST * out_channels);
    let mut taken = 0usize;
    crate::output::OUTPUT_DELAY.store(0, Ordering::Relaxed);
    let mut builder =
        Builder::new().map_err(|e| e.to_string())?.output(out_channels as i32, rate as i32, sharing, performance);
    if path != Path::Effects {
        builder = builder.unspatialized();
    }
    if let Some(n) = frames {
        builder = builder.frames_per_callback(n as i32);
    }
    let stream = builder
        .data_callback(Box::new(move |stream, data, frames| {
            // SAFETY: AAudio hands `frames` frames of f32 of the stream's channel count to fill.
            let out = unsafe { std::slice::from_raw_parts_mut(data.cast::<f32>(), frames as usize * out_channels) };
            match heard.hand.load(Ordering::Acquire) {
                RUN if fill.is_none() => fill = handed.try_lock().ok().and_then(|mut f| f.take()),
                GIVE_BACK => {
                    if let Ok(mut h) = handed.try_lock() {
                        *h = fill.take();
                        heard.hand.store(GIVEN, Ordering::Release);
                    }
                }
                _ => {}
            }
            let mut render = |buf: &mut [f32]| match (fill.as_mut(), convert.as_mut()) {
                (Some(f), Some(c)) => {
                    if !c.run(buf, f) {
                        health.stream_error(&cpal::Error::new(cpal::ErrorKind::Xrun), &health.lost);
                    }
                }
                (Some(f), None) => f(buf),
                (None, _) => buf.fill(0.0),
            };
            if block.is_empty() {
                let n = (stream.frames_per_burst().max(0) as usize).min(BLOCK_MOST) * out_channels;
                block.resize(n, 0.0);
                taken = n;
            }
            crate::output::reblock(out, &mut block, &mut taken, &mut render);
            // Silent is below -120 dB: an effect's tail decays through numbers no speaker plays.
            let peak = out.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
            quiet = if peak < 1e-6 { quiet.saturating_add(1) } else { 0 };
            heard.silent.store(quiet > 16, Ordering::Relaxed);
            heard.callbacks.fetch_add(1, Ordering::Relaxed);
            let t = tuner.get_or_insert_with(|| {
                let (burst, capacity) = (stream.frames_per_burst(), stream.buffer_capacity_in_frames());
                Tuner::new(burst, capacity, bottom, top, shrinks, fps)
            });
            let (dry, set) = t.step(frames, stream.x_run_count(), !crate::background::first_song_settled());
            if dry {
                health.stream_error(&cpal::Error::new(cpal::ErrorKind::Xrun), &health.lost);
            }
            if let Some(frames) = set {
                let _ = stream.set_buffer_size_in_frames(frames);
            }
            true
        }))
        .error_callback(Box::new(move |_, e| {
            // A route change (headphones out, a USB card or Bluetooth in) disconnects the stream: the outputs
            // reopen it on the new device from their own thread, as Oboe restarts off the callback.
            let kind =
                if e == ffi::DISCONNECTED { cpal::ErrorKind::DeviceNotAvailable } else { cpal::ErrorKind::Other };
            lost_path(path);
            errors.stream_error(&cpal::Error::new(kind), lost.as_deref().unwrap_or(&errors.lost));
        }))
        .open()
        .map_err(|e| e.to_string())?;
    let exclusive = stream.sharing_mode() == SHARING_EXCLUSIVE;
    // Shared streams may be memory-mapped too (MMAP shared), where the quirks' margins also hold.
    let mapped = stream.mmap().unwrap_or(exclusive);
    if path == Path::Exclusive && !exclusive {
        // AAudio quietly gives a shared stream when the exclusive one is taken; the shared path says so itself.
        return Err("the phone gave a shared stream".into());
    }
    if shrinks && stream.performance_mode() != PERFORMANCE_LOW_LATENCY {
        return Err("the phone gave its ordinary path".into());
    }
    if stream.sample_rate() as u32 != rate || stream.channel_count() as usize != out_channels {
        return Err(format!("the phone gave {} Hz in {} channels", stream.sample_rate(), stream.channel_count()));
    }
    // Left to itself the shared path called back with 2 to 28 frames at a time, the engine's fixed work on each:
    // opened again for a burst a callback, it renders whole blocks at the same latency.
    let burst = stream.frames_per_burst();
    if frames.is_none() && shrinks && burst > 0 {
        drop(stream);
        return open_path(path, config, Some(burst as u32), &again.0, again.1, &again.2, quirks);
    }
    // The shared path queues a deep buffer by default, so a pause is heard late; two bursts keep it close.
    let capacity = stream.buffer_capacity_in_frames();
    let start = Tuner::new(burst, capacity, bottom, top, shrinks, fps).start();
    let start = quirks.clip(start, burst, capacity, mapped, exclusive);
    let held = stream.set_buffer_size_in_frames(start).unwrap_or_else(|_| stream.buffer_size_in_frames());
    stream.request_start().map_err(|e| format!("{START_FAILED}: {e}"))?;
    let converting =
        convert_note(engine_rate, channels, rate, out_channels).map(|n| format!(", {n}")).unwrap_or_default();
    crate::note(&format!(
        "audio output: AAudio, {}: {} sharing, {} performance, MMAP {}, {rate} Hz, bursts of {burst}, buffer {held} \
         of {capacity} frames, callbacks of {}, device {}{converting}",
        path.says(),
        if exclusive { "exclusive" } else { "shared" },
        if stream.performance_mode() == PERFORMANCE_LOW_LATENCY { "low latency" } else { "ordinary" },
        stream.mmap().map_or("unknown", |m| if m { "yes" } else { "no" }),
        frames.map_or("a burst".to_string(), |n| format!("{n} frames")),
        stream.device_id()
    ));
    if !crate::background::first_song_settled() {
        // The models and the first song load in the first seconds: only then did the phone run the queue dry.
        crate::note(&format!(
            "audio output: queued deep ({capacity} frames) until the first song has played a few seconds steadily"
        ));
    }
    let watched_clock = watched.1.is_none();
    let held = Arc::new(Held(stream));
    let stop = Arc::new(AtomicBool::new(false));
    let watcher = {
        let (held, stop) = (held.clone(), stop.clone());
        let clock = watched.1.is_none();
        let watch = Watch {
            path,
            rate: fps,
            delay,
            channels,
            engine_rate,
            out_channels,
            told,
            health: watched.0,
            lost: watched.1,
            clock,
        };
        std::thread::Builder::new()
            .name("audio-watch".into())
            .spawn(move || watch.run(&held, &stop, &shared))
            .map_err(|e| e.to_string())?
    };
    let clock = watched_clock.then(|| watcher.thread().id());
    if clock.is_some() {
        if let Ok(mut w) = WATCHER.lock() {
            *w = Some(watcher.thread().clone());
        }
    }
    Ok(Stream { held, stop, watcher: Some(watcher), clock })
}

fn convert_note(engine_rate: u32, channels: usize, rate: u32, out_channels: usize) -> Option<String> {
    (engine_rate != rate || channels != out_channels)
        .then(|| format!("converted from {engine_rate} Hz in {channels} channels"))
}

/// Dry runs in [`DRY_WINDOW`] after which Auto leaves AAudio for the path that played without them.
const DRY_LIMIT: i32 = 12;
const DRY_WINDOW: Duration = Duration::from_secs(10);
/// How often the watcher looks while the stream plays.
const LOOK: Duration = Duration::from_millis(50);

/// The watcher's view of one stream.
struct Watch {
    path: Path,
    rate: f64,
    delay: f64,
    channels: usize,
    engine_rate: u32,
    out_channels: usize,
    told: Arc<Told>,
    health: Arc<Health>,
    lost: Option<Arc<AtomicBool>>,
    /// The clock device's stream: only it pauses for silence, the others following from its rings.
    clock: bool,
}

impl Watch {
    /// Tells the outputs the stream is gone, as its error callback would, so they reopen it.
    fn lose(&self) {
        lost_path(self.path);
        self.lost.as_deref().unwrap_or(&self.health.lost).store(true, Ordering::Release);
    }

    fn run<F: FnMut(&mut [f32])>(self, held: &Held, stop: &AtomicBool, fill: &Mutex<Option<F>>) {
        let stream = &held.0;
        let opened = Instant::now();
        let mut idler = Idler::default();
        let mut said = false;
        let mut window = (opened, stream.x_run_count());
        // While paused the watcher runs the engine itself, so a press of play is heard as it is made.
        let block = (self.engine_rate as usize / 100).max(64);
        let mut ticking = vec![0.0f32; block * self.channels];
        let mut next = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            if stream.state() == ffi::STATE_DISCONNECTED {
                // Some phones disconnect without calling back: the watcher tells it the same way.
                crate::note(&format!("audio output: {} disconnected", self.path.says()));
                self.lose();
                return;
            }
            if idler.paused() && !paused() && self.told.hand.load(Ordering::Acquire) == GIVEN {
                // The callback has handed the renderer back: no callback runs it now.
                PAUSED.store(true, Ordering::Relaxed);
                let _ = stream.request_pause();
                crate::note("audio output: only silence for a while; paused to save power until something plays");
                next = now;
            }
            if idler.paused() {
                let mut f = fill.try_lock().ok();
                let silent = match f.as_mut().and_then(|f| f.as_mut()) {
                    Some(render) => {
                        render(&mut ticking);
                        ticking.iter().all(|x| x.abs() < 1e-6)
                    }
                    None => true,
                };
                drop(f);
                let wanted = crate::background::playing() || WOKEN.swap(false, Ordering::Relaxed) || !silent;
                if idler.tick(now, wanted, silent) == Idle::Resume {
                    // A paused memory-mapped stream is not told of a new route (Oboe #1862): a headset or speaker
                    // that came meanwhile would be passed by, so the device a new stream gets is asked first.
                    let was = stream.current_device();
                    let probe = ffi::probe_device(self.out_channels as i32, self.rate as i32);
                    if probe.is_some_and(|now| now != was) {
                        crate::note(&format!(
                            "audio output: the route moved while paused ({was} to {probe:?}); reopening"
                        ));
                        self.lose();
                        return;
                    }
                    self.told.hand.store(RUN, Ordering::Release);
                    if let Err(e) = stream.request_start() {
                        crate::note(&format!("audio output: would not wake ({e}); reopening"));
                        self.lose();
                        return;
                    }
                    PAUSED.store(false, Ordering::Relaxed);
                    crate::note(&format!("audio output: woke in {} ms", now.elapsed().as_millis()));
                    continue;
                }
                next += Duration::from_secs_f64(block as f64 / f64::from(self.engine_rate));
                match next.checked_duration_since(Instant::now()) {
                    Some(wait) => std::thread::park_timeout(wait),
                    None => next = Instant::now(),
                }
                continue;
            }
            next = now;
            let wanted = !self.clock || crate::background::playing() || WOKEN.swap(false, Ordering::Relaxed);
            let silent = self.told.silent.load(Ordering::Relaxed);
            if idler.tick(now, wanted, silent) == Idle::Pause {
                self.told.hand.store(GIVE_BACK, Ordering::Release);
            }
            if let Some((frame, ns)) = stream.timestamp() {
                let ahead = frames_ahead(stream.frames_written(), frame, ns, crate::output::monotonic_ns(), self.rate);
                if let Some(ahead) = ahead {
                    let micros = ((ahead + self.delay) / self.rate * 1e6).clamp(0.0, 2e6);
                    crate::output::OUTPUT_DELAY.store(micros as u32, Ordering::Relaxed);
                    if !said && now.duration_since(opened) > Duration::from_secs(2) {
                        said = true;
                        crate::note(&format!(
                            "audio output: {} measured {:.1} ms to the speaker, {} dry runs, {} callbacks",
                            self.path.says(),
                            micros / 1000.0,
                            stream.x_run_count(),
                            self.told.callbacks.load(Ordering::Relaxed)
                        ));
                    }
                }
            }
            let xruns = stream.x_run_count();
            if now.duration_since(window.0) > DRY_WINDOW {
                window = (now, xruns);
            } else if crate::background::first_song_settled()
                && xruns - window.1 >= DRY_LIMIT
                && crate::driver::driver() == crate::driver::Driver::Auto
            {
                // Auto keeps the sound that played without dropouts before: this phone's AAudio path runs dry
                // where cpal's held, so it is left for the session.
                crate::note(&format!(
                    "audio output: {} ran dry {DRY_LIMIT} times in 10 s; leaving it",
                    self.path.says()
                ));
                DISTRUSTED.iter().for_each(|d| d.store(true, Ordering::Relaxed));
                self.lose();
                return;
            }
            std::thread::park_timeout(LOOK);
        }
    }
}
