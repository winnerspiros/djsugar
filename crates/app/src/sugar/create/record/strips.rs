//! What armed strips put out, kept while the song plays by a thread of its own and laid on the song to the frame: the
//! studio says itself which of its frames each came from, so nothing is measured or guessed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use djsugar_studio::capture::{Capture, Mark, Taken};

use super::tape::Pass;

/// How often the thread looks for more: often enough that the studio never writes over what it has not taken.
const LOOK: Duration = Duration::from_millis(20);

/// One strip's sound so far.
#[derive(Debug)]
pub struct Kept {
    capture: Arc<Capture>,
    taken: Taken,
    pub frames: Vec<[f32; 2]>,
    marks: Vec<Mark>,
}

impl Kept {
    fn look(&mut self) {
        self.capture.take(&mut self.taken, &mut self.frames, &mut self.marks);
    }

    /// The strip, by the studio's number for it.
    pub fn strip(&self) -> u16 {
        self.capture.strip()
    }

    /// Each run of the song that was kept, a stop, a jump or the loop between one and the next.
    pub fn passes(&self) -> Vec<Pass> {
        let ends = self.marks.iter().skip(1).map(|m| m.count).chain([self.frames.len() as u64]);
        let runs = self.marks.iter().zip(ends).filter(|(m, end)| *end > m.count);
        runs.map(|(m, end)| Pass { from: m.at, to: m.at + end - m.count, input: m.count as f64 }).collect()
    }
}

/// Keeps strips until it is told to stop.
#[derive(Debug)]
pub struct Keeper {
    kept: Arc<Mutex<Vec<Kept>>>,
    stop: Arc<AtomicBool>,
    rate: f32,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Keeper {
    /// Listens to `captures`, which a studio at `rate` was given.
    pub fn start(captures: Vec<Arc<Capture>>, rate: f32) -> std::io::Result<Keeper> {
        let kept = captures.into_iter().map(|capture| Kept {
            capture,
            taken: Taken::default(),
            frames: Vec::new(),
            marks: Vec::new(),
        });
        let kept = Arc::new(Mutex::new(kept.collect::<Vec<_>>()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new().name("strips".into()).spawn({
            let (kept, stop) = (kept.clone(), stop.clone());
            move || {
                while !stop.load(Ordering::Acquire) {
                    if let Ok(mut k) = kept.lock() {
                        k.iter_mut().for_each(Kept::look);
                    }
                    std::thread::sleep(LOOK);
                }
            }
        })?;
        Ok(Keeper { kept, stop, rate, thread: Some(thread) })
    }

    /// Seconds kept so far.
    pub fn seconds(&self) -> f32 {
        let frames = self.kept.lock().ok().and_then(|k| k.first().map(|k| k.frames.len()));
        frames.unwrap_or(0) as f32 / self.rate
    }

    /// Stops, and hands over what was kept to the last frame.
    pub fn finish(mut self) -> Vec<Kept> {
        self.end();
        let mut kept = self.kept.lock().map(|mut k| std::mem::take(&mut *k)).unwrap_or_default();
        kept.iter_mut().for_each(Kept::look);
        kept
    }

    fn end(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.end();
    }
}
