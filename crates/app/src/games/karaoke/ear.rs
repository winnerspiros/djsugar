//! A singer's microphone heard on its own thread: pitch and level read, effects put on, the take kept and the
//! voice sent back to the speakers. The screen only sets the knobs and reads the frames.

use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;

use djsugar_engine::karaoke::fx::{Amounts, Chain, Monitor};
use djsugar_engine::karaoke::pitch::Live;
use djsugar_engine::karaoke::voice::Voice;

/// How often the ear looks for new voice, and the frames it may hold before the screen reads them.
const POLL: Duration = Duration::from_millis(5);
const ROOM: usize = 1024;

/// What the screen tells the ear each frame: the song's seconds and speed, and the singer's mix.
#[derive(Clone, Copy)]
pub struct Knobs {
    pub at: f64,
    pub speed: f64,
    pub gain: f32,
    pub fx: Amounts,
    pub monitor: f32,
    /// Before the song starts the voice only moves the meter: nothing is kept or heard back.
    pub started: bool,
}

enum Ask {
    Knobs(Knobs),
    Monitor(Option<Monitor>),
}

/// One frame read: the song's seconds and speed as its batch came in, how far behind the newest sample its
/// middle is, its pitch (MIDI) and level.
#[derive(Clone, Copy, Debug)]
pub struct Heard {
    pub at: f64,
    pub speed: f64,
    pub behind: f64,
    pub pitch: Option<f32>,
    pub level: f32,
}

/// What an ear gives back when its song ends.
pub struct Kept {
    pub voice: Option<Voice>,
    pub take: Vec<f32>,
    pub marks: Vec<(usize, f64, f64)>,
}

/// A voice's work, done wherever it is handed batches.
pub struct Ear {
    pub name: String,
    pub live: Live,
    pub chain: Chain,
    pub monitor: Option<Monitor>,
    pub knobs: Knobs,
    /// The voice as it came in, and the take's length, the song's seconds and speed as each batch came.
    pub take: Vec<f32>,
    pub marks: Vec<(usize, f64, f64)>,
    /// Whether the first sound and the first pitch have come, each told in the log once.
    pub heard: (bool, bool),
}

#[cfg(test)]
thread_local! {
    /// Batches heard on this thread, so a test can tell the screen's thread does none.
    pub static WORKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Ear {
    pub fn new(name: String, rate: u32, monitor: Option<Monitor>, knobs: Knobs) -> Self {
        let (live, chain) = (Live::new(rate), Chain::new(rate));
        Self { name, live, chain, monitor, knobs, take: Vec::new(), marks: Vec::new(), heard: (false, false) }
    }

    /// One batch of the microphone at the knobs of now; each frame read goes to `out`.
    pub fn hear(&mut self, raw: &mut [f32], out: &mut Vec<Heard>) {
        #[cfg(test)]
        WORKED.with(|w| w.set(w.get() + 1));
        let k = self.knobs;
        if k.gain != 1.0 {
            raw.iter_mut().for_each(|v| *v = (*v * k.gain).clamp(-1.0, 1.0));
        }
        let from = out.len();
        let live = &mut self.live;
        let mut frames = Vec::new();
        live.push(raw, |n, pitch, level| frames.push((n, pitch, level)));
        out.extend(frames.iter().map(|&(n, pitch, level)| Heard {
            at: k.at,
            speed: k.speed,
            behind: live.behind(n),
            pitch,
            level,
        }));
        if !self.heard.0 && !raw.is_empty() {
            self.heard.0 = true;
            crate::log::note(&format!("karaoke: {}'s microphone sends sound", self.name));
        }
        if !self.heard.1
            && let Some(m) = out[from..].iter().find_map(|h| h.pitch)
        {
            self.heard.1 = true;
            crate::log::note(&format!("karaoke: {}'s first note heard, MIDI {m:.1}", self.name));
        }
        if !k.started {
            return;
        }
        // Pitch is tracked on the voice as sung; what is heard back and kept has the effects on.
        if let Some(h) = out[from..].last() {
            self.chain.sung(h.pitch, k.fx.tune);
        }
        self.chain.work(raw, k.fx);
        if !raw.is_empty() {
            self.take.extend_from_slice(raw);
            self.marks.push((self.take.len(), k.at, k.speed));
        }
        // Heard back as loud as asked for; the take keeps the voice as it is.
        if let Some(m) = &mut self.monitor {
            let heard = k.monitor * k.monitor;
            raw.iter_mut().for_each(|v| *v *= heard);
            m.push(raw);
        }
    }
}

/// The screen's end of an ear running on its own thread.
pub struct Line {
    asks: SyncSender<Ask>,
    frames: Receiver<Heard>,
    done: JoinHandle<Kept>,
}

impl Line {
    /// Starts `ear` on `voice`, in its own thread.
    pub fn spawn(mut ear: Ear, mut voice: Voice) -> Self {
        let (asks, told) = sync_channel(64);
        let (tell, frames) = sync_channel(ROOM);
        let done = std::thread::spawn(move || {
            let (mut raw, mut out) = (Vec::new(), Vec::new());
            loop {
                match told.try_recv() {
                    Ok(Ask::Knobs(k)) => ear.knobs = k,
                    Ok(Ask::Monitor(m)) => ear.monitor = m,
                    Err(TryRecvError::Empty) => {
                        raw.clear();
                        voice.take(&mut raw);
                        if raw.is_empty() {
                            std::thread::sleep(POLL);
                            continue;
                        }
                        ear.hear(&mut raw, &mut out);
                        // A screen too slow to read loses frames, never the voice.
                        for h in out.drain(..) {
                            let _ = tell.try_send(h);
                        }
                    }
                    Err(TryRecvError::Disconnected) => {
                        return Kept { voice: Some(voice), take: ear.take, marks: ear.marks };
                    }
                }
            }
        });
        Self { asks, frames, done }
    }

    /// The knobs of now; dropped when the ear is behind, as the next frame's come soon.
    pub fn knobs(&self, k: Knobs) {
        let _ = self.asks.try_send(Ask::Knobs(k));
    }

    pub fn monitor(&self, m: Option<Monitor>) {
        let _ = self.asks.send(Ask::Monitor(m));
    }

    /// The frames read since the last call.
    pub fn heard(&self) -> impl Iterator<Item = Heard> + '_ {
        self.frames.try_iter()
    }

    /// Stops the ear and takes back its voice and take.
    pub fn end(self) -> Kept {
        drop(self.asks);
        self.done.join().unwrap_or(Kept { voice: None, take: Vec::new(), marks: Vec::new() })
    }
}
