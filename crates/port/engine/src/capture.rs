//! Takes sound from the microphone, for a pad sample of the user's own, and from any input's channels for the
//! studio's recorder.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::DeviceTrait;

use crate::output::{find_input, input_stream, no_audio};

/// The longest take, in seconds; what comes after is not kept.
pub const LONGEST: f32 = 60.0;

/// A take in progress. The device is held by a thread of its own, since a stream may not leave the thread that
/// opened it.
pub struct Capture {
    stop: Arc<AtomicBool>,
    taken: Arc<AtomicUsize>,
    pub rate: u32,
    thread: JoinHandle<Vec<f32>>,
}

type Take = Arc<Mutex<Vec<f32>>>;

fn open(taken: Arc<AtomicUsize>) -> Result<(cpal::Stream, u32, Take), String> {
    let device = if no_audio() { None } else { find_input("") }.ok_or("No microphone found")?;
    let config = device.default_input_config().map_err(|e| format!("Could not open the microphone: {e}"))?;
    let (channels, rate) = (usize::from(config.channels()).max(1), config.sample_rate());
    let most = (LONGEST * rate as f32) as usize;
    // All its room up front: the device's thread must not wait for memory.
    let take: Take = Arc::new(Mutex::new(Vec::with_capacity(most)));
    let lost = Arc::new(AtomicBool::new(false));
    let stream = input_stream(&device, &config, None, &lost, {
        let take = take.clone();
        move |data: &[f32]| {
            let Ok(mut take) = take.try_lock() else { return };
            let room = most - take.len();
            take.extend(data.chunks_exact(channels).take(room).map(|f| f.iter().sum::<f32>() / channels as f32));
            taken.store(take.len(), Ordering::Release);
        }
    })
    .map_err(|e| format!("Could not open the microphone: {e}"))?;
    Ok((stream, rate, take))
}

impl Capture {
    /// Opens the default microphone and starts taking from it.
    pub fn start() -> Result<Self, String> {
        let (stop, taken) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
        let (tell, told) = channel();
        let thread = std::thread::Builder::new()
            .name("capture".into())
            .spawn({
                let (stop, taken) = (stop.clone(), taken.clone());
                move || match open(taken) {
                    Ok((stream, rate, take)) => {
                        let _ = tell.send(Ok(rate));
                        while !stop.load(Ordering::Acquire) {
                            std::thread::sleep(Duration::from_millis(15));
                        }
                        drop(stream);
                        take.lock().map(|mut t| std::mem::take(&mut *t)).unwrap_or_default()
                    }
                    Err(why) => {
                        let _ = tell.send(Err(why));
                        Vec::new()
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let rate = told.recv().map_err(|_| "Could not open the microphone".to_string())??;
        Ok(Self { stop, taken, rate, thread })
    }

    /// How much has been taken so far, in seconds.
    pub fn seconds(&self) -> f32 {
        self.taken.load(Ordering::Acquire) as f32 / self.rate.max(1) as f32
    }

    /// Ends the take and hands it over: one channel, at [`Capture::rate`].
    pub fn stop(self) -> Vec<f32> {
        self.stop.store(true, Ordering::Release);
        self.thread.join().unwrap_or_default()
    }
}

/// Which of an input's channels are taken: one on both sides, or two as left and right, by the first's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    One(usize),
    Two(usize),
}

impl Pick {
    /// Every pick `channels` channels give, the pairs first.
    pub fn all(channels: usize) -> Vec<Pick> {
        let pairs = (0..channels / 2).map(|k| Pick::Two(k * 2));
        pairs.chain((0..channels).map(Pick::One)).collect()
    }

    /// What an input of `channels` is taken as when nothing is picked: its first two as left and right.
    fn own(channels: usize) -> Pick {
        if channels >= 2 { Pick::Two(0) } else { Pick::One(0) }
    }

    fn of(self, frame: &[f32]) -> [f32; 2] {
        let at = |i: usize| frame.get(i).or(frame.last()).copied().unwrap_or(0.0);
        match self {
            Pick::One(i) => [at(i); 2],
            Pick::Two(i) => [at(i), at(i + 1)],
        }
    }
}

/// Seconds of an input its queue holds.
const QUEUE: usize = 4;

/// How many samples an input holds for `lanes` at `rate`: its seconds of every lane.
fn queue(rate: u32, lanes: usize) -> usize {
    rate as usize * QUEUE * lanes
}

/// How many frames of what an input hears are held for the level: a quarter second.
fn heard(rate: u32) -> usize {
    rate as usize / 4
}

/// Holds an input open until `stop`.
fn hold(stop: &AtomicBool) {
    while !stop.load(Ordering::Acquire) {
        std::thread::sleep(Duration::from_millis(15));
    }
}

/// An input open for the studio to record. Dropping it closes the device.
#[derive(Debug)]
pub struct Line {
    pub rate: u32,
    pub name: String,
    /// How many channels the device has.
    pub channels: usize,
    /// Picks taken at once: each frame's come one after another.
    pub lanes: usize,
    /// Frames that have come since it opened, those lost to a full queue too.
    pub came: Arc<AtomicU64>,
    /// Set when the device goes away.
    pub lost: Arc<AtomicBool>,
    rx: rtrb::Consumer<[f32; 2]>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

type Opened = (cpal::Stream, u32, String, usize, usize);

/// Hands one frame of the input on: a lane a pick to what is kept, all of them together to what is heard.
fn pass(f: &[f32], picks: &[Pick], kept: &mut rtrb::Producer<[f32; 2]>, heard: &mut rtrb::Producer<[f32; 2]>) {
    // All of a frame or none of it, so the lanes never slip.
    if kept.slots() >= picks.len() {
        for p in picks {
            let _ = kept.push(p.of(f));
        }
    }
    let sum = picks.iter().map(|p| p.of(f)).fold([0.0; 2], |a, b| [a[0] + b[0], a[1] + b[1]]);
    let _ = heard.push(sum);
}

fn open_line(
    wanted: &str,
    picks: &[Pick],
    (came, lost): (Arc<AtomicU64>, Arc<AtomicBool>),
    make: impl FnOnce(u32, usize) -> [rtrb::Producer<[f32; 2]>; 2],
) -> Result<Opened, String> {
    let device = if no_audio() { None } else { find_input(wanted) }.ok_or("No microphone found")?;
    let name = crate::output::device_name(&device);
    let config = device.default_input_config().map_err(|e| format!("Could not open {name}: {e}"))?;
    let (channels, rate) = (usize::from(config.channels()).max(1), config.sample_rate());
    let picks = if picks.is_empty() { vec![Pick::own(channels)] } else { picks.to_vec() };
    let lanes = picks.len();
    let [mut kept, mut heard] = make(rate, lanes);
    let stream = input_stream(&device, &config, None, &lost, move |data: &[f32]| {
        let frames = data.chunks_exact(channels);
        let n = frames.len() as u64;
        for f in frames {
            pass(f, &picks, &mut kept, &mut heard);
        }
        came.fetch_add(n, Ordering::Release);
    })
    .map_err(|e| format!("Could not open {name}: {e}"))?;
    Ok((stream, rate, name, channels, lanes))
}

impl Line {
    /// Opens the input device of this name (empty for the default one) and starts taking `picks` from it (none for its
    /// first or its pair). Beside it comes the same sound again for the audio thread to play back as it is sung or played.
    pub fn open(device: &str, picks: &[Pick]) -> Result<(Line, rtrb::Consumer<[f32; 2]>), String> {
        let (stop, lost) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let came = Arc::new(AtomicU64::new(0));
        let (tell, told) = channel();
        let thread = std::thread::Builder::new()
            .name("line-in".into())
            .spawn({
                let (stop, lost, came) = (stop.clone(), lost.clone(), came.clone());
                let (wanted, picks) = (device.to_string(), picks.to_vec());
                move || {
                    let mut ends = None;
                    let opened = open_line(&wanted, &picks, (came, lost), |rate, lanes| {
                        let (tx, rx) = rtrb::RingBuffer::new(queue(rate, lanes));
                        let (hear, heard) = rtrb::RingBuffer::new(heard(rate));
                        ends = Some((rx, heard));
                        [tx, hear]
                    });
                    let stream = match (opened, ends) {
                        (Ok((stream, rate, name, channels, lanes)), Some(ends)) => {
                            let _ = tell.send(Ok((ends, rate, name, channels, lanes)));
                            stream
                        }
                        (Err(why), _) => return drop(tell.send(Err(why))),
                        (Ok(_), None) => return,
                    };
                    hold(&stop);
                    drop(stream);
                }
            })
            .map_err(|e| e.to_string())?;
        let ((rx, heard), rate, name, channels, lanes) =
            told.recv().map_err(|_| "Could not open the microphone".to_string())??;
        Ok((Line { rate, name, channels, lanes, came, lost, rx, stop, thread: Some(thread) }, heard))
    }

    /// A line of `lanes` fed by hand at `rate`, for trying a recording without a device; its sound and count go in
    /// at once.
    pub fn fed(rate: u32, lanes: usize) -> (Line, impl FnMut(&[[f32; 2]])) {
        let (mut tx, rx) = rtrb::RingBuffer::new(queue(rate, lanes));
        let (came, lost) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        let line = Line {
            rate,
            name: "fed".into(),
            channels: 2,
            lanes,
            came: came.clone(),
            lost: lost.clone(),
            rx,
            stop: Arc::default(),
            thread: None,
        };
        let feed = move |x: &[[f32; 2]]| {
            // What the queue has no room for is lost, as it is from a device.
            if x.iter().any(|f| tx.push(*f).is_err()) {
                lost.store(true, Ordering::Release);
            }
            came.fetch_add((x.len() / lanes) as u64, Ordering::Release);
        };
        (line, feed)
    }

    /// Every whole frame that came since the last call, its lanes one after another.
    pub fn take(&mut self, out: &mut Vec<[f32; 2]>) {
        let n = self.rx.slots() / self.lanes * self.lanes;
        if let Ok(chunk) = self.rx.read_chunk(n) {
            let (a, b) = chunk.as_slices();
            out.extend_from_slice(a);
            out.extend_from_slice(b);
            chunk.commit_all();
        }
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fed_line_counts_whole_frames_and_gives_back_only_those() {
        let (mut line, mut feed) = Line::fed(100, 2);
        feed(&[[0.0; 2]; 5]);
        assert_eq!(line.came.load(Ordering::Acquire), 2, "five on two lanes are two whole frames");
        let mut out = Vec::new();
        line.take(&mut out);
        assert_eq!(out.len(), 4, "the half frame waits for its other lane");
        assert_eq!(heard(48_000), 12_000, "a quarter second is heard for the level");
    }

    #[test]
    fn a_line_is_held_open_until_it_is_dropped() {
        let (mut line, _feed) = Line::fed(100, 1);
        let done = Arc::new(AtomicBool::new(false));
        let (stop, gone) = (line.stop.clone(), done.clone());
        line.thread = Some(std::thread::spawn(move || {
            hold(&stop);
            gone.store(true, Ordering::Release);
        }));
        std::thread::sleep(Duration::from_millis(60));
        assert!(!done.load(Ordering::Acquire), "held while the line is");
        drop(line);
        assert!(done.load(Ordering::Acquire), "let go, and waited for, when it is dropped");
    }

    #[test]
    fn a_fed_line_holds_its_seconds_for_every_lane_and_loses_what_is_more() {
        let (line, mut feed) = Line::fed(100, 2);
        feed(&vec![[0.0; 2]; 100 * QUEUE * 2]);
        assert!(!line.lost.load(Ordering::Acquire), "all of it had room");
        feed(&[[0.0; 2]; 2]);
        assert!(line.lost.load(Ordering::Acquire));
    }

    #[test]
    fn the_picks_are_the_pairs_then_each_channel() {
        assert_eq!(
            Pick::all(5),
            [Pick::Two(0), Pick::Two(2), Pick::One(0), Pick::One(1), Pick::One(2), Pick::One(3), Pick::One(4)]
        );
        assert_eq!(Pick::all(1), [Pick::One(0)]);
        assert_eq!((Pick::own(1), Pick::own(2), Pick::own(6)), (Pick::One(0), Pick::Two(0), Pick::Two(0)));
    }

    #[test]
    fn a_frame_goes_on_whole_or_not_at_all_and_is_heard_summed() {
        let (mut kept, mut k) = rtrb::RingBuffer::new(3);
        let (mut heard, mut h) = rtrb::RingBuffer::new(4);
        let picks = [Pick::Two(0), Pick::One(2)];
        pass(&[0.5, 0.25, 0.125], &picks, &mut kept, &mut heard);
        pass(&[1.0, 1.0, 1.0], &picks, &mut kept, &mut heard);
        let got: Vec<_> = std::iter::from_fn(|| k.pop().ok()).collect();
        assert_eq!(got, [[0.5, 0.25], [0.125, 0.125]], "no room for the second frame's two lanes, so none of it");
        assert_eq!(h.pop(), Ok([0.625, 0.375]));
        assert_eq!(h.pop(), Ok([2.0, 2.0]));
    }

    #[test]
    fn the_channels_picked_become_left_and_right() {
        assert_eq!(Pick::all(3), [Pick::Two(0), Pick::One(0), Pick::One(1), Pick::One(2)]);
        let frame = [0.1, 0.2, 0.3, 0.4];
        assert_eq!(Pick::Two(2).of(&frame), [0.3, 0.4]);
        assert_eq!(Pick::One(1).of(&frame), [0.2, 0.2]);
        assert_eq!(Pick::Two(3).of(&frame), [0.4, 0.4], "past the last, the last");
    }

    #[test]
    fn a_line_hands_over_what_came_and_counts_it() {
        let (mut line, mut feed) = Line::fed(8_000, 1);
        feed(&[[0.5, -0.5]; 100]);
        let mut got = Vec::new();
        line.take(&mut got);
        line.take(&mut got);
        assert_eq!((got.len(), got[99], line.came.load(Ordering::Acquire)), (100, [0.5, -0.5], 100));
    }
}
