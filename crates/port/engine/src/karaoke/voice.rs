//! Singers' voices coming in: a microphone (any input device, one per singer) or a phone on the same network
//! sending its microphone (see [`super::lan`]). Each arrives as one channel through a queue the game reads.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::DeviceTrait;

use crate::output::{find_input, input_stream, no_audio};

/// Seconds of voice the queue holds before the oldest is dropped.
const ROOM: usize = 2;

/// A voice coming in. Dropping it closes the device.
pub struct Voice {
    rx: rtrb::Consumer<f32>,
    pub rate: u32,
    pub name: String,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

type Opened = (cpal::Stream, rtrb::Consumer<f32>, u32, String);

fn open_device(wanted: &str) -> Result<Opened, String> {
    let device = if no_audio() { None } else { find_input(wanted) }.ok_or("No microphone found")?;
    let name = crate::output::device_name(&device);
    let config = device.default_input_config().map_err(|e| format!("Could not open the microphone: {e}"))?;
    let (channels, rate) = (usize::from(config.channels()).max(1), config.sample_rate());
    let (mut tx, rx) = rtrb::RingBuffer::new(rate as usize * ROOM);
    let lost = Arc::new(AtomicBool::new(false));
    let stream = input_stream(&device, &config, None, &lost, move |data: &[f32]| {
        for f in data.chunks_exact(channels) {
            // The first channel: a singer's mic is on one input, not a mix of a pair.
            let _ = tx.push(f[0]);
        }
    })
    .map_err(|e| format!("Could not open the microphone: {e}"))?;
    Ok((stream, rx, rate, name))
}

impl Voice {
    /// A voice fed by someone else's thread (the network's), at `rate`.
    pub(crate) fn fed(name: String, rate: u32) -> (Self, rtrb::Producer<f32>) {
        let (tx, rx) = rtrb::RingBuffer::new(rate as usize * ROOM);
        (Self { rx, rate, name, stop: Arc::new(AtomicBool::new(false)), thread: None }, tx)
    }

    /// Opens the input device of this name (empty for the default one).
    pub fn open(device: &str) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let (tell, told) = channel();
        let wanted = device.to_string();
        let thread = std::thread::Builder::new()
            .name("voice".into())
            .spawn({
                let stop = stop.clone();
                move || {
                    let opened = open_device(&wanted);
                    match opened {
                        Ok((stream, rx, rate, name)) => {
                            let _ = tell.send(Ok((rx, rate, name)));
                            while !stop.load(Ordering::Acquire) {
                                std::thread::sleep(Duration::from_millis(20));
                            }
                            drop(stream);
                        }
                        Err(why) => {
                            let _ = tell.send(Err(why));
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let (rx, rate, name) = told.recv().map_err(|_| "Could not open the microphone".to_string())??;
        Ok(Self { rx, rate, name, stop, thread: Some(thread) })
    }

    /// Everything that came in since the last call.
    pub fn take(&mut self, out: &mut Vec<f32>) {
        let n = self.rx.slots();
        if let Ok(chunk) = self.rx.read_chunk(n) {
            let (a, b) = chunk.as_slices();
            out.extend_from_slice(a);
            out.extend_from_slice(b);
            chunk.commit_all();
        }
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The input devices a singer can pick.
pub fn microphones() -> Vec<String> {
    crate::output::input_devices().into_iter().map(|d| d.name).collect()
}

/// A take of one singer, written as 16-bit mono WAV.
pub fn save_wav(path: &std::path::Path, samples: &[f32], rate: u32) -> std::io::Result<()> {
    use std::io::Write;
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::File::create(path)?.write_all(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fed_voice_hands_over_what_came_in() {
        let (mut v, mut tx) = Voice::fed("phone".into(), 16_000);
        for i in 0..100 {
            let _ = tx.push(i as f32);
        }
        let mut got = Vec::new();
        v.take(&mut got);
        assert_eq!(got.len(), 100);
        assert_eq!(got[99], 99.0);
    }

    #[test]
    fn a_take_is_written_as_a_wav_file() {
        let dir = std::env::temp_dir().join(format!("djsugar-karaoke-{}", std::process::id()));
        let path = dir.join("take.wav");
        save_wav(&path, &[0.0, 0.5, -0.5], 16_000).expect("written");
        let bytes = std::fs::read(&path).expect("read");
        assert_eq!(bytes.len(), 44 + 6);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(i16::from_le_bytes([bytes[46], bytes[47]]), 16383);
        let _ = std::fs::remove_dir_all(dir);
    }
}
