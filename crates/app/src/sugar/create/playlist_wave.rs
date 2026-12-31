//! Waveforms for the song's audio clips: each sound file's lowest and highest samples at several zooms, read once
//! on a thread of their own and kept, so a clip is drawn from a handful of numbers a column however long it is.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use sugar_layout::Rect;
use sugar_ui::Painter;

use crate::create::{Clip, Project, STEP, curve};

/// Frames to a bucket at the finest zoom, and buckets joined into one at each zoom after it.
const BUCKET: usize = 128;
const JOIN: usize = 4;
/// Points wide each drawn column is.
const COLUMN: f32 = 2.0;

/// The lowest and highest samples of a file, as shares of 127, by zoom.
#[derive(Debug)]
pub struct Peaks {
    rate: f32,
    frames: usize,
    levels: Vec<Vec<[i8; 2]>>,
    /// The loudest sample of all, as it is in the file.
    top: f32,
}

impl Peaks {
    pub fn of(rate: f32, frames: &[[f32; 2]]) -> Self {
        let small = |v: f32| (v.clamp(-1.0, 1.0) * 127.0) as i8;
        let join = |a: [i8; 2], b: &[i8; 2]| [a[0].min(b[0]), a[1].max(b[1])];
        let first = frames.chunks(BUCKET).map(|c| {
            let (lo, hi) =
                c.iter().fold((0.0f32, 0.0f32), |(lo, hi), f| (lo.min(f[0]).min(f[1]), hi.max(f[0]).max(f[1])));
            [small(lo), small(hi)]
        });
        let mut levels: Vec<Vec<[i8; 2]>> = vec![first.collect()];
        while let Some(last) = levels.last().filter(|l| l.len() > JOIN) {
            let next = last.chunks(JOIN).map(|c| c.iter().fold([0, 0], join)).collect();
            levels.push(next);
        }
        let top = frames.iter().fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
        Peaks { rate, frames: frames.len(), levels, top }
    }

    /// The frames the file has to a second.
    pub fn rate(&self) -> f32 {
        self.rate
    }

    /// How many frames the file has.
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// How long the file is.
    pub fn secs(&self) -> f64 {
        self.frames as f64 / f64::from(self.rate.max(1.0))
    }

    /// How loud the file's loudest sample is, 1 being full.
    pub fn top(&self) -> f32 {
        self.top
    }

    /// The lowest and highest sample from frame `a` to `b`, -1 to 1: a few buckets read, at the zoom that fits.
    pub fn span(&self, a: usize, b: usize) -> [f32; 2] {
        let want = (b.saturating_sub(a) / BUCKET).max(1);
        let level = (want.ilog(JOIN) as usize).min(self.levels.len() - 1);
        let size = BUCKET * JOIN.pow(level as u32);
        let row = &self.levels[level];
        let (i, j) = ((a / size).min(row.len()), b.div_ceil(size).min(row.len()));
        let v = row[i..j.max(i)].iter().fold([0i8, 0i8], |m, p| [m[0].min(p[0]), m[1].max(p[1])]);
        [f32::from(v[0]) / 127.0, f32::from(v[1]) / 127.0]
    }
}

/// How long a file that could not be read is left before it is tried again.
const AGAIN: std::time::Duration = std::time::Duration::from_secs(5);

/// Files to read, each with whether its tempo and key are wanted.
type Ask = Sender<(PathBuf, bool)>;
/// The tempo and key heard in a file.
pub type Heard = (Option<f64>, Option<(u8, bool)>);
/// What was read of a file: its waveform, and what was heard in it where that was asked for.
type Read = (PathBuf, Option<Peaks>, Option<Heard>);

#[derive(Debug, Default)]
struct Kept {
    /// None while it is read, or for good when it would not decode.
    peaks: Option<Arc<Peaks>>,
    /// Its tempo and key have been asked for, and what was heard.
    listened: bool,
    /// It came back from the reader, so with no waveform it is a file that cannot be read.
    read: bool,
    heard: Option<Heard>,
}

/// The waveforms read so far and the thread reading more, which ends with the view.
#[derive(Debug, Default)]
pub struct Waves {
    kept: HashMap<PathBuf, Kept>,
    work: Option<(Ask, Receiver<Read>)>,
    waiting: usize,
    /// When files that could not be read were last tried again, and those that were read then.
    tried: Option<std::time::Instant>,
    back: Vec<PathBuf>,
}

impl Waves {
    /// Whether files are still being read, so the view keeps drawing for them.
    pub fn busy(&self) -> bool {
        self.waiting > 0
    }

    /// Takes what was read since the last frame.
    pub fn collect(&mut self) {
        let Some((_, done)) = &self.work else { return };
        for (path, peaks, heard) in done.try_iter() {
            self.waiting = self.waiting.saturating_sub(1);
            let k = self.kept.entry(path.clone()).or_default();
            if k.read && k.peaks.is_none() && peaks.is_some() {
                self.back.push(path);
            }
            k.peaks = peaks.map(Arc::new).or(k.peaks.take());
            k.heard = heard.or(k.heard);
            k.read = true;
        }
    }

    /// `path`'s waveform and tempo, asked for the first time they are wanted.
    pub fn get(&mut self, path: &Path, tempo: bool) -> (Option<Arc<Peaks>>, Option<f64>) {
        let known = self.kept.get(path);
        if known.is_none_or(|k| tempo && !k.listened) {
            self.ask(path, tempo);
        }
        self.kept.get(path).map_or((None, None), |k| (k.peaks.clone(), k.heard.and_then(|h| h.0)))
    }

    /// Tries again, every so often, each file still `used` that could not be read, as a card taken out and put back;
    /// gives those that are there now.
    pub fn back(&mut self, used: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
        let lost = self.kept.iter().filter(|(f, k)| k.read && k.peaks.is_none() && used(f));
        let lost: Vec<(PathBuf, bool)> = lost.map(|(f, k)| (f.clone(), k.listened)).collect();
        if !lost.is_empty() && self.waiting == 0 && self.tried.is_none_or(|t| crate::clock::elapsed(t) > AGAIN) {
            self.tried = Some(crate::clock::now());
            lost.iter().for_each(|(f, tempo)| self.ask(f, *tempo));
        }
        std::mem::take(&mut self.back)
    }

    /// Whether `path` was tried and could not be read.
    pub fn lost(&self, path: &Path) -> bool {
        self.kept.get(path).is_some_and(|k| k.read && k.peaks.is_none())
    }

    /// `path`'s waveform when it has been read, without asking for it.
    pub fn peek(&self, path: &Path) -> Option<Arc<Peaks>> {
        self.kept.get(path)?.peaks.clone()
    }

    /// The tempo and key heard in `path`, once listened to; asked for the first time they are wanted.
    pub fn heard(&mut self, path: &Path) -> Option<Heard> {
        self.get(path, true);
        self.kept.get(path).and_then(|k| k.heard)
    }

    /// `path` as if this had been heard in it.
    #[cfg(test)]
    pub fn tell(&mut self, path: &Path, heard: Heard) {
        // What is still being listened to would take its place.
        while self.busy() {
            self.collect();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let k = self.kept.entry(path.to_owned()).or_default();
        (k.listened, k.heard) = (true, Some(heard));
    }

    fn ask(&mut self, path: &Path, tempo: bool) {
        let work = self.work.get_or_insert_with(|| {
            let (ask, asked) = channel::<(PathBuf, bool)>();
            let (tell, told) = channel();
            let read = move || {
                for (path, tempo) in asked {
                    let got = read(&path, tempo);
                    if tell.send((path, got.0, got.1)).is_err() {
                        return;
                    }
                }
            };
            // Without a thread the clips are drawn plain: the asks go nowhere and nothing waits on them.
            let _ = std::thread::Builder::new().name("create-waves".into()).spawn(read);
            (ask, told)
        });
        self.waiting += usize::from(work.0.send((path.to_owned(), tempo)).is_ok());
        self.kept.entry(path.to_owned()).or_default().listened |= tempo;
    }
}

fn read(path: &Path, listen: bool) -> (Option<Peaks>, Option<Heard>) {
    let Ok(t) = sugar_decode::file(path) else { return (None, listen.then_some((None, None))) };
    let peaks = Peaks::of(t.rate as f32, &t.frames);
    let heard = listen.then(|| {
        let bpm = sugar_analysis::grid(t.rate, &t.frames).map(|g| g.bpm).filter(|b| (40.0..=240.0).contains(b));
        (bpm, sugar_analysis::key(t.rate, &t.frames).map(|k| (k.tonic, k.minor)))
    });
    (Some(peaks), heard)
}

/// The file's frames clip `c` plays each step: its own speed, or the song's tempo when it is fitted to it (the
/// whole file over the clip where no tempo is heard).
pub fn frames_per_step(p: &Project, c: &Clip, w: &Peaks, bpm: Option<f64>) -> f64 {
    let step = |bpm: f64| 15.0 / bpm.max(20.0) * f64::from(w.rate);
    let song = f64::from(p.bpm_at(c.at as f32));
    let own = if c.tempo > 0.0 { Some(f64::from(c.tempo)) } else { bpm };
    let base = match (c.fit, own) {
        (true, Some(b)) => step(b),
        (true, None) => w.frames as f64 / f64::from(c.offset + c.len).max(1.0),
        _ => step(song),
    };
    base * f64::from(c.speed)
}

/// Draws clip `c`'s sound in `body`, the clip starting at `x0` with `px` points to a step: as loud as its gain and
/// fades leave it, backwards when it plays so.
pub fn draw(p: &mut Painter, body: Rect, (x0, px): (f32, f32), c: &Clip, w: &Peaks, per: f64, ink: u32) {
    let (mid, half) = (body.y + body.h * 0.5, body.h * 0.5);
    let off = f64::from(c.offset_ticks()) / f64::from(STEP);
    let len = c.len_ticks() as f32 / STEP as f32;
    let (fi, fo) = (c.fades.0 as f32, c.fades.1 as f32);
    // Columns stand on the song's own grid of them, so scrolling slides the shape and does not make it shimmer.
    let mut x = x0 + ((body.x - x0) / COLUMN).ceil() * COLUMN;
    while x < body.x + body.w {
        let at = (x - x0) / px;
        let (a, b) = ((off + f64::from(at)) * per, (off + f64::from(at + COLUMN / px)) * per);
        let (mut a, mut b) = (a.max(0.0) as usize, b.max(0.0) as usize);
        x += COLUMN;
        if a >= w.frames {
            break;
        }
        if c.reverse {
            (a, b) = (w.frames - b.min(w.frames), w.frames - a);
        }
        let mut g = c.gain;
        if at < fi {
            g *= curve(c.curve, at / fi);
        }
        if len - at < fo {
            g *= curve(c.curve, (len - at) / fo);
        }
        let [lo, hi] = w.span(a, b.max(a + 1));
        let (top, low) = ((hi * g).min(1.0) * half, (-lo * g).min(1.0) * half);
        p.rect(x - COLUMN, mid - top, COLUMN - 0.5, (top + low).max(0.75), 0.0, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_span_reads_the_loudest_sample_in_it_at_every_zoom() {
        let mut frames = vec![[0.0f32; 2]; 200_000];
        frames[70_000] = [0.5, -1.0];
        let w = Peaks::of(48_000.0, &frames);
        assert_eq!(w.span(0, 60_000), [0.0, 0.0]);
        for (a, b) in [(69_990, 70_010), (69_000, 71_000), (0, 200_000), (70_000, 70_001)] {
            let [lo, hi] = w.span(a, b);
            assert!(lo == -1.0 && (hi - 0.5).abs() < 0.01, "{a}..{b}: {lo} {hi}");
        }
        assert_eq!(w.span(500_000, 600_000), [0.0, 0.0], "past its end is silence");
        assert_eq!(Peaks::of(48_000.0, &[]).span(0, 100), [0.0, 0.0]);
        assert_eq!((w.top(), Peaks::of(48_000.0, &[]).top()), (1.0, 0.0), "the loudest sample, whichever its sign");
    }

    #[test]
    fn a_file_is_read_once_off_the_thread_that_asks() {
        let dir = std::env::temp_dir().join(format!("create-waves-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        let flat: Vec<f32> = (0..44_100).flat_map(|i| [(i as f32 * 0.05).sin() * 0.5; 2]).collect();
        std::fs::write(&path, crate::sounds::wav(2, 44_100, &flat)).unwrap();
        let mut w = Waves::default();
        assert!(w.get(&path, false).0.is_none() && w.busy(), "asked for, not waited on");
        let from = std::time::Instant::now();
        while w.busy() && from.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            w.collect();
        }
        let peaks = w.get(&path, false).0.expect("read");
        assert!(!w.busy() && peaks.span(0, 44_100)[1] > 0.45);
        let none = dir.join("none.wav");
        assert!(w.get(&none, false).0.is_none() && !w.lost(&none), "not known yet");
        while w.busy() && from.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            w.collect();
        }
        assert!(w.lost(&none) && !w.lost(&path));
        // Not there, then there: it is read by itself.
        assert!(w.back(|_| true).is_empty());
        std::fs::copy(&path, &none).unwrap();
        let from = std::time::Instant::now();
        let mut came = Vec::new();
        while came.is_empty() && from.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            crate::clock::pass(AGAIN * 2);
            w.collect();
            came = w.back(|_| true);
        }
        assert_eq!((came, w.lost(&none)), (vec![none.clone()], false));
        let _ = std::fs::remove_dir_all(dir);
    }
}
