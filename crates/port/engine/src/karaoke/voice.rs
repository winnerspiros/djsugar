//! Singers' voices coming in: a microphone (any input device, one per singer) or a phone on the same network
//! sending its microphone (see [`super::lan`]). Each arrives as one channel through a queue the game reads.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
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
    pub fn fed(name: String, rate: u32) -> (Self, rtrb::Producer<f32>) {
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

/// The file name of a singer's take of a song, stamped with the local time.
pub fn take_name(singer: &str, title: &str) -> String {
    let now = jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H.%M").to_string();
    let clean = |s: &str| s.chars().filter(|c| !"/\\:*?\"<>|".contains(*c)).take(60).collect::<String>();
    format!("{now} {} - {}.opus", clean(singer), clean(title))
}

/// A take's bit rate.
pub const TAKE_BITRATE: u32 = 128_000;
/// The backing's level under the voice in a take.
pub const BACKING: f32 = 0.7;

/// A take of one singer at `rate`, over `backing` (stereo frames at the same rate, lined up with the voice) when
/// given, written as Opus in Ogg at 48 kHz; the sum is held under full scale by a soft knee.
pub fn save_take(
    path: &std::path::Path,
    voice: &[f32],
    backing: Option<&[[f32; 2]]>,
    rate: u32,
) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut w = sugar_opus::OggOpusWriter::new(file, rate, TAKE_BITRATE)?;
    match backing {
        None => w.push(voice, voice)?,
        Some(b) => {
            let at = |i: usize, c: usize| b.get(i).map_or(0.0, |f| f[c] * BACKING);
            let (l, r): (Vec<f32>, Vec<f32>) =
                voice.iter().enumerate().map(|(i, &v)| (soft(v + at(i, 0)), soft(v + at(i, 1)))).unzip();
            w.push(&l, &r)?;
        }
    }
    w.finish().map(drop)
}

/// Untouched below 0.8, then bent smoothly towards 1.
fn soft(x: f32) -> f32 {
    const KNEE: f32 = 0.8;
    let a = x.abs();
    if a <= KNEE { x } else { x.signum() * (KNEE + (1.0 - KNEE) * ((a - KNEE) / (1.0 - KNEE)).tanh()) }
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

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_take_is_written_as_ogg_opus() {
        let dir = std::env::temp_dir().join(format!("djsugar-karaoke-{}", std::process::id()));
        let path = dir.join("take.opus");
        let tone: Vec<f32> = (0..16_000).map(|i| (i as f32 * 0.1).sin() * 0.3).collect();
        for backing in [None, Some(vec![[0.5, -0.5]; 8_000])] {
            save_take(&path, &tone, backing.as_deref(), 48_000).expect("written");
            let bytes = std::fs::read(&path).expect("read");
            assert_eq!(&bytes[..4], b"OggS");
            assert!(bytes.windows(8).any(|w| w == b"OpusHead"));
        }
        let _ = std::fs::remove_dir_all(dir);
        assert!(take_name("Ana", "A/B: C").ends_with(" Ana - AB C.opus"));
    }

    #[test]
    fn the_knee_keeps_a_loud_sum_under_full_scale() {
        assert_eq!(soft(0.5), 0.5);
        assert!(soft(3.0) <= 1.0 && soft(3.0) > 0.95 && soft(0.85) < 0.85);
        assert!(soft(-0.9) > -1.0 && soft(-0.9) < -0.8);
    }
}
