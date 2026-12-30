//! Our own WASAPI output, event-driven, for what cpal leaves out: exclusive mode at the device's least period,
//! and shared mode at the engine's least period through IAudioClient3 (Windows 10 on). cpal's WASAPI stays the
//! fallback, so a device that refuses either still plays.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_DEVICE_INVALIDATED,
    AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, IAudioClient, IAudioClient3, IAudioClock,
    IAudioRenderClient, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
};
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows::core::Interface;

use crate::output::Health;

/// Which of our WASAPI streams to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The device to ourselves, at its least period, in a format it takes as it is.
    Exclusive,
    /// Shared with other apps, at the audio engine's least period (IAudioClient3), in its mix format.
    LowLatency,
}

/// The sample layouts an exclusive stream may be given, best first: float, then 32, 24-in-32 and 16-bit integers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sample {
    F32,
    I32,
    I24In32,
    I16,
}

impl Sample {
    fn bytes(self) -> u16 {
        if self == Sample::I16 { 2 } else { 4 }
    }
    fn valid_bits(self) -> u16 {
        match self {
            Sample::F32 | Sample::I32 => 32,
            Sample::I24In32 => 24,
            Sample::I16 => 16,
        }
    }
}

fn format(sample: Sample, channels: u16, rate: u32) -> WAVEFORMATEXTENSIBLE {
    let block = channels * sample.bytes();
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
            nChannels: channels,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * u32::from(block),
            nBlockAlign: block,
            wBitsPerSample: sample.bytes() * 8,
            cbSize: (std::mem::size_of::<WAVEFORMATEXTENSIBLE>() - std::mem::size_of::<WAVEFORMATEX>()) as u16,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 { wValidBitsPerSample: sample.valid_bits() },
        // Front left and right for stereo; past two the channels go out in the order the device numbers them.
        dwChannelMask: if channels == 2 { 3 } else { 0 },
        SubFormat: if sample == Sample::F32 { KSDATAFORMAT_SUBTYPE_IEEE_FLOAT } else { KSDATAFORMAT_SUBTYPE_PCM },
    }
}

/// Writes `from` into the device's buffer as `sample` lays it out; integers are clipped and rounded.
fn write(sample: Sample, from: &[f32], to: *mut u8) {
    // SAFETY (each arm): WASAPI handed a buffer of at least `from.len()` samples of this layout, aligned for it.
    match sample {
        Sample::F32 => unsafe { std::ptr::copy_nonoverlapping(from.as_ptr(), to.cast::<f32>(), from.len()) },
        Sample::I32 | Sample::I24In32 => {
            let to = unsafe { std::slice::from_raw_parts_mut(to.cast::<i32>(), from.len()) };
            for (t, f) in to.iter_mut().zip(from) {
                *t = (f64::from(f.clamp(-1.0, 1.0)) * f64::from(i32::MAX)) as i32;
            }
        }
        Sample::I16 => {
            let to = unsafe { std::slice::from_raw_parts_mut(to.cast::<i16>(), from.len()) };
            for (t, f) in to.iter_mut().zip(from) {
                *t = (f.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
            }
        }
    }
}

/// 100-nanosecond units, as WASAPI counts time, for `frames` at `rate`.
fn hns(frames: u32, rate: u32) -> i64 {
    (10_000_000.0 * f64::from(frames) / f64::from(rate)).round() as i64
}

/// A running stream; dropping it stops its thread.
pub(crate) struct Stream {
    stop: Arc<AtomicBool>,
    event: Arc<AtomicUsize>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let event = self.event.load(Ordering::Acquire);
        if event != 0 {
            // SAFETY: the thread's event, closed only after the thread sees `stop`.
            let _ = unsafe { SetEvent(HANDLE(event as *mut _)) };
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// What an opened stream runs with, told back to the opener.
struct Opened {
    sample: Sample,
    period: u32,
    buffer: u32,
    latency_us: u32,
}

/// Opens `mode` on `device` at the config's rate and channels and starts it; the renderer is taken from
/// `handed` only once the stream runs, so on refusal the caller still has it for cpal.
pub(crate) fn open<F: FnMut(&mut [f32]) + Send + 'static>(
    mode: Mode,
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    frames: Option<u32>,
    health: &Arc<Health>,
    lost: Option<Arc<AtomicBool>>,
    handed: &Arc<Mutex<Option<F>>>,
) -> Result<Stream, String> {
    #[cfg(feature = "asio")]
    let cpal::platform::DeviceInner::Wasapi(d) = device.as_inner() else {
        return Err("not a WASAPI device".into());
    };
    #[cfg(not(feature = "asio"))]
    let cpal::platform::DeviceInner::Wasapi(d) = device.as_inner();
    let imm = d.immdevice().ok_or("the device is gone")?;
    let (channels, rate) = (config.channels(), config.sample_rate());
    let stop = Arc::new(AtomicBool::new(false));
    let event = Arc::new(AtomicUsize::new(0));
    let (tell, told) = mpsc::channel::<Result<Opened, String>>();
    let (handed, health, thread_stop, thread_event) = (handed.clone(), health.clone(), stop.clone(), event.clone());
    // The IMMDevice crosses to the stream's thread as its raw pointer, owned there from now on.
    let raw = imm.into_raw() as usize;
    let thread = std::thread::Builder::new()
        .name("wasapi output".into())
        .spawn(move || {
            // SAFETY: COM for this thread, undone as it ends.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            // SAFETY: the pointer `into_raw` gave up above, taken back once.
            let imm = unsafe { windows::Win32::Media::Audio::IMMDevice::from_raw(raw as *mut _) };
            let made = prepare(mode, &imm, channels, rate, frames);
            match made {
                Err(e) => {
                    let _ = tell.send(Err(e));
                }
                Ok(p) => run(p, &tell, &handed, &health, lost, &thread_stop, &thread_event),
            }
            drop(imm);
            // SAFETY: paired with the CoInitializeEx above.
            unsafe { CoUninitialize() };
        })
        .map_err(|e| e.to_string())?;
    let mut stream = Stream { stop, event, thread: Some(thread) };
    match told.recv() {
        Ok(Ok(o)) => {
            crate::output::OUTPUT_DELAY.store(o.latency_us, Ordering::Relaxed);
            crate::note(&format!(
                "audio output: WASAPI {}, {:?} samples, {rate} Hz, {channels} channels, period {} frames ({:.2} ms), \
                 buffer {} frames, latency {:.2} ms",
                if mode == Mode::Exclusive { "exclusive event-driven" } else { "shared low latency (IAudioClient3)" },
                o.sample,
                o.period,
                f64::from(o.period) * 1000.0 / f64::from(rate),
                o.buffer,
                f64::from(o.latency_us) / 1000.0,
            ));
            Ok(stream)
        }
        Ok(Err(e)) => {
            if let Some(t) = stream.thread.take() {
                let _ = t.join();
            }
            Err(e)
        }
        Err(_) => Err("the WASAPI thread ended".into()),
    }
}

struct Prepared {
    client: IAudioClient,
    exclusive: bool,
    sample: Sample,
    period: u32,
    channels: u16,
    rate: u32,
}

fn prepare(
    mode: Mode,
    imm: &windows::Win32::Media::Audio::IMMDevice,
    channels: u16,
    rate: u32,
    frames: Option<u32>,
) -> Result<Prepared, String> {
    let activate = || -> Result<IAudioClient, String> {
        // SAFETY: a live device activated for an audio client.
        unsafe { imm.Activate::<IAudioClient>(CLSCTX_ALL, None) }.map_err(|e| e.to_string())
    };
    let client = activate()?;
    match mode {
        Mode::Exclusive => {
            let sample = [Sample::F32, Sample::I32, Sample::I24In32, Sample::I16]
                .into_iter()
                .find(|&s| {
                    let f = format(s, channels, rate);
                    // SAFETY: a valid format; no closest match is asked for in exclusive mode.
                    unsafe { client.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &f.Format, None) }.is_ok()
                })
                .ok_or("the device takes none of our formats exclusively")?;
            let fmt = format(sample, channels, rate);
            let mut least = 0i64;
            // SAFETY: the out pointer is a valid i64.
            unsafe { client.GetDevicePeriod(None, Some(&mut least)) }.map_err(|e| e.to_string())?;
            let mut period = frames.map_or(least, |n| hns(n, rate).max(least));
            // SAFETY: exclusive, event-driven, buffer and period equal as WASAPI asks for event-driven exclusive.
            let mut tried = unsafe {
                client.Initialize(
                    AUDCLNT_SHAREMODE_EXCLUSIVE,
                    AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    period,
                    period,
                    &fmt.Format,
                    None,
                )
            };
            let mut client = client;
            if tried.as_ref().is_err_and(|e| e.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED) {
                // The device wants its own multiple: the size it offers, retried on a new client, as Microsoft says.
                // SAFETY: the failed client still reports the aligned size.
                let aligned = unsafe { client.GetBufferSize() }.map_err(|e| e.to_string())?;
                period = hns(aligned, rate);
                client = activate()?;
                // SAFETY: as above, on the new client.
                tried = unsafe {
                    client.Initialize(
                        AUDCLNT_SHAREMODE_EXCLUSIVE,
                        AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                        period,
                        period,
                        &fmt.Format,
                        None,
                    )
                };
            }
            tried.map_err(|e| format!("exclusive refused: {e}"))?;
            // SAFETY: an initialised client.
            let period = unsafe { client.GetBufferSize() }.map_err(|e| e.to_string())?;
            Ok(Prepared { client, exclusive: true, sample, period, channels, rate })
        }
        Mode::LowLatency => {
            let three: IAudioClient3 = client.cast().map_err(|_| "no IAudioClient3 (Windows 10 on)")?;
            // SAFETY: the engine's mix format, freed below.
            let mix = unsafe { three.GetMixFormat() }.map_err(|e| e.to_string())?;
            // SAFETY: GetMixFormat returned a valid format.
            let (mix_rate, mix_channels, is_float) = unsafe {
                let m = &*mix;
                let float = m.wFormatTag == 3
                    || (u32::from(m.wFormatTag) == WAVE_FORMAT_EXTENSIBLE && {
                        (*mix.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat
                    } == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT);
                (m.nSamplesPerSec, m.nChannels, float && m.wBitsPerSample == 32)
            };
            let result = shared(&three, mix, (mix_rate, mix_channels, is_float), channels, rate, frames);
            // SAFETY: the mix format WASAPI allocated, freed once.
            unsafe { CoTaskMemFree(Some(mix.cast())) };
            result
        }
    }
}

fn shared(
    three: &IAudioClient3,
    mix: *mut WAVEFORMATEX,
    (mix_rate, mix_channels, is_float): (u32, u16, bool),
    channels: u16,
    rate: u32,
    frames: Option<u32>,
) -> Result<Prepared, String> {
    if mix_rate != rate || mix_channels != channels || !is_float {
        return Err(format!("the mix format is {mix_rate} Hz {mix_channels} channels, not ours"));
    }
    let (mut default, mut step, mut least, mut most) = (0u32, 0u32, 0u32, 0u32);
    // SAFETY: the mix format and four valid out pointers.
    unsafe { three.GetSharedModeEnginePeriod(mix, &mut default, &mut step, &mut least, &mut most) }
        .map_err(|e| e.to_string())?;
    let step = step.max(1);
    let period = frames.map_or(least, |n| (n.div_ceil(step) * step).clamp(least, most.max(least)));
    // SAFETY: event-driven, a period the engine offered, its own mix format.
    unsafe { three.InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, mix, None) }
        .map_err(|e| format!("IAudioClient3 refused {period} frames: {e}"))?;
    Ok(Prepared {
        client: three.cast().map_err(|e| e.to_string())?,
        exclusive: false,
        sample: Sample::F32,
        period,
        channels,
        rate,
    })
}

fn start(client: &IAudioClient) -> Result<(HANDLE, IAudioRenderClient, u32, i64), String> {
    // SAFETY: an auto-reset event, unnamed.
    let event = unsafe { CreateEventW(None, false, false, None) }.map_err(|e| e.to_string())?;
    // SAFETY: an initialised event-driven client and a live event.
    unsafe { client.SetEventHandle(event) }.map_err(|e| e.to_string())?;
    // SAFETY: an initialised client.
    let render: IAudioRenderClient = unsafe { client.GetService() }.map_err(|e| e.to_string())?;
    let buffer = unsafe { client.GetBufferSize() }.map_err(|e| e.to_string())?;
    let latency = unsafe { client.GetStreamLatency() }.unwrap_or(0);
    // Silence first, so the first period the device reads is not left to chance.
    // SAFETY: the whole buffer, empty before start, released as silent.
    unsafe {
        if render.GetBuffer(buffer).is_ok() {
            let _ = render.ReleaseBuffer(buffer, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32);
        }
    }
    unsafe { client.Start() }.map_err(|e| e.to_string())?;
    Ok((event, render, buffer, latency))
}

fn run<F: FnMut(&mut [f32]) + Send + 'static>(
    p: Prepared,
    tell: &mpsc::Sender<Result<Opened, String>>,
    handed: &Arc<Mutex<Option<F>>>,
    health: &Arc<Health>,
    lost: Option<Arc<AtomicBool>>,
    stop: &AtomicBool,
    event_slot: &AtomicUsize,
) {
    let Prepared { client, exclusive, sample, period, channels, rate } = p;
    let started = start(&client);
    let (event, render, buffer, latency) = match started {
        Ok(s) => s,
        Err(e) => {
            let _ = tell.send(Err(e));
            return;
        }
    };
    event_slot.store(event.0 as usize, Ordering::Release);
    let Some(mut fill) = handed.lock().ok().and_then(|mut f| f.take()) else {
        let _ = tell.send(Err("the output's renderer was lost".into()));
        return;
    };
    crate::background::raise_priority();
    let latency_us = ((latency.max(0) / 10) as u64 + u64::from(buffer) * 1_000_000 / u64::from(rate)) as u32;
    let _ = tell.send(Ok(Opened { sample, period, buffer, latency_us }));
    let ch = usize::from(channels);
    // Preallocated: nothing is allocated on the loop below.
    let mut scratch = vec![0.0f32; buffer as usize * ch];
    let lose = |e: &windows::core::Error| {
        let kind = if e.code() == AUDCLNT_E_DEVICE_INVALIDATED {
            cpal::ErrorKind::DeviceNotAvailable
        } else {
            cpal::ErrorKind::StreamInvalidated
        };
        health.stream_error(&cpal::Error::new(kind), lost.as_deref().unwrap_or(&health.lost));
    };
    let mut quiet = 0u32;
    // SAFETY: an initialised client; its clock says which frame the device plays, and when.
    let clock: Option<IAudioClock> = unsafe { client.GetService() }.ok();
    // SAFETY: the clock just got, asked its rate.
    let per_sec = clock.as_ref().and_then(|c| unsafe { c.GetFrequency() }.ok()).filter(|&f| f > 0);
    let (mut written, mut wakes) = (u64::from(buffer), 0u32);
    while !stop.load(Ordering::Acquire) {
        wakes = wakes.wrapping_add(1);
        if let (Some(c), Some(per_sec), 0) = (&clock, per_sec, wakes % 64)
            && let Some(us) = heard_ahead(c, per_sec, written, rate)
        {
            crate::output::OUTPUT_DELAY.store(us, Ordering::Relaxed);
        }
        // SAFETY: our live event.
        if unsafe { WaitForSingleObject(event, 200) } != WAIT_OBJECT_0 {
            // A device that stops signalling for a second has gone, though WASAPI did not say.
            quiet += 1;
            if quiet >= 5 {
                health.stream_error(
                    &cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable),
                    lost.as_deref().unwrap_or(&health.lost),
                );
                break;
            }
            continue;
        }
        quiet = 0;
        let free = if exclusive {
            period
        } else {
            // SAFETY: a started client.
            match unsafe { client.GetCurrentPadding() } {
                Ok(0) => {
                    // Ran dry before this wake: an underrun, counted only.
                    health.stream_error(&cpal::Error::new(cpal::ErrorKind::Xrun), &health.lost);
                    buffer
                }
                Ok(pad) => buffer.saturating_sub(pad),
                Err(e) => {
                    lose(&e);
                    break;
                }
            }
        };
        if free == 0 {
            continue;
        }
        // SAFETY: at most the free frames, released below.
        let to = match unsafe { render.GetBuffer(free) } {
            Ok(p) => p,
            Err(e) => {
                lose(&e);
                break;
            }
        };
        let samples = &mut scratch[..free as usize * ch];
        fill(samples);
        write(sample, samples, to);
        // SAFETY: the frames just written.
        if let Err(e) = unsafe { render.ReleaseBuffer(free, 0) } {
            lose(&e);
            break;
        }
        written += u64::from(free);
    }
    // SAFETY: the started client, then our event, once.
    unsafe {
        let _ = client.Stop();
        event_slot.store(0, Ordering::Release);
        let _ = CloseHandle(event);
    }
}

/// Microseconds from the last frame written to it being played, by the device's clock: its position, and the
/// performance counter's time it was there, against the frames written.
fn heard_ahead(clock: &IAudioClock, per_sec: u64, written: u64, rate: u32) -> Option<u32> {
    let (mut at, mut when) = (0u64, 0u64);
    // SAFETY: two out values for a started stream's clock.
    unsafe { clock.GetPosition(&mut at, Some(&mut when)) }.ok()?;
    let mut now = 0i64;
    let mut counts = 0i64;
    // SAFETY: two out values; the counter never fails on systems since XP.
    unsafe {
        let _ = QueryPerformanceCounter(&mut now);
        let _ = QueryPerformanceFrequency(&mut counts);
    }
    let now_ns = (now as i128 * 1_000_000_000 / i128::from(counts.max(1))) as i64;
    let heard = (u128::from(at) * u128::from(rate) / u128::from(per_sec)) as i64;
    let age = now_ns - when as i64 * 100;
    // A stale position (the stream paused, or the device rerouting) says nothing about now.
    if !(0..=1_000_000_000).contains(&age) || heard > written as i64 {
        return None;
    }
    let ahead = written as f64 - heard as f64 - age as f64 * 1e-9 * f64::from(rate);
    Some((ahead.max(0.0) / f64::from(rate) * 1e6).clamp(0.0, 2e6) as u32)
}
