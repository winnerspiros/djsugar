//! Android's outputs on AAudio, opened the way Oboe opens them but in our own code: the exclusive memory-mapped
//! path, the shared low-latency one, or the phone's own path through its sound effects, each falling to the next
//! when the phone refuses it, with the queue tuned by its dry runs and the phone's known quirks kept clear of.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use ndk::audio::{
    AudioCallbackResult, AudioContentType, AudioDirection, AudioError, AudioFormat, AudioPerformanceMode,
    AudioSharingMode, AudioStream, AudioStreamBuilder, AudioUsage,
};

use crate::output::Health;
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

/// The phone's known quirks, read from its system properties as Oboe's quirks table reads them.
struct Quirks {
    /// Bursts kept queued at least on an exclusive stream, away from where the DSP reads.
    bottom: i32,
    /// Bursts left free at the top of an exclusive stream's capacity.
    top: i32,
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

impl Quirks {
    fn read() -> Self {
        let exynos = property("ro.product.manufacturer") == "samsung" && property("ro.arch").starts_with("exynos");
        // Samsung's Exynos phones glitch when the queue runs close to the DSP's read position.
        if exynos {
            Quirks { bottom: 3, top: 1 }
        } else {
            Quirks { bottom: 1, top: 0 }
        }
    }
}

/// An open AAudio stream, kept until the outputs let it go.
pub(crate) struct Stream {
    _stream: AudioStream,
}

// SAFETY: AAudio streams may be closed from any thread; this one is only kept and dropped.
unsafe impl Send for Stream {}

/// Opens `path`, or the next one the phone takes, playing what `fill` renders in f32.
pub(crate) fn open<F>(
    mut path: Path,
    config: &cpal::SupportedStreamConfig,
    health: &Arc<Health>,
    lost: Option<Arc<std::sync::atomic::AtomicBool>>,
    fill: &Arc<Mutex<Option<F>>>,
) -> Result<(Stream, Path), String>
where
    F: FnMut(&mut [f32]) + Send + 'static,
{
    let quirks = Quirks::read();
    loop {
        let refused = match open_path(path, config, health, lost.clone(), fill, &quirks) {
            Ok(stream) => return Ok((Stream { _stream: stream }, path)),
            Err(e) => e,
        };
        let Some(next) = path.next() else { return Err(refused) };
        crate::note(&format!("audio output: {} refused ({refused}); {} instead", path.says(), next.says()));
        path = next;
    }
}

fn open_path<F>(
    path: Path,
    config: &cpal::SupportedStreamConfig,
    health: &Arc<Health>,
    lost: Option<Arc<std::sync::atomic::AtomicBool>>,
    fill: &Arc<Mutex<Option<F>>>,
    quirks: &Quirks,
) -> Result<AudioStream, String>
where
    F: FnMut(&mut [f32]) + Send + 'static,
{
    let channels = config.channels() as usize;
    let rate = f64::from(config.sample_rate());
    // As in Oboe, the memory-mapped path only runs at the hardware's 48 kHz in stereo or mono.
    if path == Path::Exclusive && (config.sample_rate() != 48_000 || channels > 2) {
        return Err(format!("it plays 48 kHz stereo only, not {rate} Hz in {channels} channels"));
    }
    let (performance, sharing) = match path {
        Path::Exclusive => (AudioPerformanceMode::LowLatency, AudioSharingMode::Exclusive),
        Path::LowLatency => (AudioPerformanceMode::LowLatency, AudioSharingMode::Shared),
        Path::Effects => (AudioPerformanceMode::None, AudioSharingMode::Shared),
    };
    let (bottom, top) = if path == Path::Exclusive { (quirks.bottom, quirks.top) } else { (1, 0) };
    let shrinks = path != Path::Effects;
    let mut tuner = None::<Tuner>;
    let mut calls = 0u32;
    // The renderer is handed over on the first callback, so the callback never locks after it.
    let handed = fill.clone();
    let mut fill = None::<F>;
    let told = health.clone();
    let health = health.clone();
    crate::output::OUTPUT_DELAY.store(0, Ordering::Relaxed);
    let stream = AudioStreamBuilder::new()
        .map_err(|e| e.to_string())?
        .direction(AudioDirection::Output)
        .format(AudioFormat::PCM_Float)
        .channel_count(channels as i32)
        .sample_rate(config.sample_rate() as i32)
        .sharing_mode(sharing)
        .performance_mode(performance)
        .usage(AudioUsage::Media)
        .content_type(AudioContentType::Music)
        .data_callback(Box::new(move |stream, data, frames| {
            // SAFETY: AAudio hands `frames` frames of f32 of the stream's channel count to fill.
            let out = unsafe { std::slice::from_raw_parts_mut(data.cast::<f32>(), frames as usize * channels) };
            if fill.is_none() {
                fill = handed.try_lock().ok().and_then(|mut f| f.take());
            }
            match fill.as_mut() {
                Some(f) => f(out),
                None => out.fill(0.0),
            }
            // Now and then the stream is asked which frame is at the speaker: those written beyond it are
            // still on their way, and that is how late the music is heard.
            calls = calls.wrapping_add(1);
            let asked = if calls % 16 == 1 { stream.timestamp(ndk::audio::Clockid::Monotonic).ok() } else { None };
            if let Some(at) = asked {
                let nanos = crate::output::monotonic_ns();
                let heard = at.frame_position as f64 + (nanos - at.time_nanoseconds) as f64 / 1e9 * rate;
                let ahead = (stream.frames_written() + i64::from(frames)) as f64 - heard;
                let micros = (ahead / rate * 1e6).clamp(0.0, 2e6);
                crate::output::OUTPUT_DELAY.store(micros as u32, Ordering::Relaxed);
            }
            let t = tuner.get_or_insert_with(|| {
                let (burst, capacity) = (stream.frames_per_burst(), stream.buffer_capacity_in_frames());
                Tuner::new(burst, capacity, bottom, top, shrinks, rate)
            });
            let (dry, set) = t.step(frames, stream.x_run_count(), !crate::background::first_song_settled());
            if dry {
                health.stream_error(&cpal::Error::new(cpal::ErrorKind::Xrun), &health.lost);
            }
            if let Some(frames) = set {
                let _ = stream.set_buffer_size_in_frames(frames);
            }
            AudioCallbackResult::Continue
        }))
        .error_callback(Box::new(move |_, e| {
            // A route change (headphones out, a USB card or Bluetooth in) disconnects the stream: the outputs
            // reopen it on the new device, as Oboe restarts its stream.
            let kind = match e {
                AudioError::Disconnected => cpal::ErrorKind::DeviceNotAvailable,
                _ => cpal::ErrorKind::Other,
            };
            told.stream_error(&cpal::Error::new(kind), lost.as_deref().unwrap_or(&told.lost));
        }))
        .open_stream()
        .map_err(|e| e.to_string())?;
    let mapped = stream.sharing_mode() == AudioSharingMode::Exclusive;
    if path == Path::Exclusive && !mapped {
        // AAudio quietly gives a shared stream when the exclusive one is taken; the shared path says so itself.
        return Err("the phone gave a shared stream".into());
    }
    if shrinks && stream.performance_mode() != AudioPerformanceMode::LowLatency {
        return Err("the phone gave its ordinary path".into());
    }
    // The shared path queues a deep buffer by default, so a pause is heard late; two bursts keep it close.
    let burst = stream.frames_per_burst();
    let start = Tuner::new(burst, stream.buffer_capacity_in_frames(), bottom, top, shrinks, rate).start();
    let held = stream.set_buffer_size_in_frames(start).unwrap_or_else(|_| stream.buffer_size_in_frames());
    stream.request_start().map_err(|e| e.to_string())?;
    crate::note(&format!(
        "audio output: AAudio, {}: {:?} sharing, {:?} performance, {} Hz, bursts of {burst}, {held} frames \
         queued of {}, device {}",
        path.says(),
        stream.sharing_mode(),
        stream.performance_mode(),
        stream.sample_rate(),
        stream.buffer_capacity_in_frames(),
        stream.device_id()
    ));
    if !crate::background::first_song_settled() {
        // The models and the first song load in the first seconds: only then did the phone run the queue dry.
        crate::note(&format!(
            "audio output: queued deep ({} frames) until the first song has played a few seconds steadily",
            stream.buffer_capacity_in_frames()
        ));
    }
    Ok(stream)
}
