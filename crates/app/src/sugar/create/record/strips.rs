//! What armed strips put out, kept while the song plays by a thread of its own and laid on the song to the frame: the
//! studio says itself which of its frames each came from, so nothing is measured or guessed.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use djsugar_studio::capture::{Capture, Mark, Taken};

use super::super::edit::{Slot, away, taken};
use super::super::mixer::arm::Arm;
use super::super::playlist::Home;
use super::super::{Create, say};
use super::tape::Pass;
use super::{Clock, Laid, Ready, SILENT, lay, put};
use crate::create::live::Plan;
use crate::create::render::What;
use crate::create::{NOWHERE, Project, strips::Strip};
use crate::state::State;

/// How often the thread looks for more: often enough that the studio never writes over what it has not taken.
const LOOK: Duration = Duration::from_millis(20);
/// Frames all strips of a take may fill together, held in memory until it ends: an hour and a half of one strip, on a
/// phone twenty minutes.
const MOST: usize = 48_000 * 60 * if cfg!(any(target_os = "android", target_os = "ios")) { 20 } else { 90 };

/// One strip's sound so far.
#[derive(Debug)]
pub struct Kept {
    capture: Arc<Capture>,
    taken: Taken,
    pub frames: Vec<[f32; 2]>,
    marks: Vec<Mark>,
    /// The most frames it takes.
    most: usize,
}

impl Kept {
    fn look(&mut self) {
        if self.frames.len() < self.most {
            self.capture.take(&mut self.taken, &mut self.frames, &mut self.marks);
        }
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
        let most = MOST / captures.len().max(1);
        let kept = captures.into_iter().map(|capture| Kept {
            most,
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
    fn seconds(&self) -> f32 {
        let frames = self.kept.lock().ok().and_then(|k| k.first().map(|k| k.frames.len()));
        frames.unwrap_or(0) as f32 / self.rate
    }

    /// Stops, and hands over what was kept to the last frame.
    pub fn finish(&mut self) -> Vec<Kept> {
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

/// The armed strips' take, from Play to the stop.
#[derive(Debug)]
pub struct Rolling {
    keeper: Keeper,
    clock: Clock,
    kept: (f64, f64),
    /// Each time round the loop is a take; else what comes after the song's end is not of it.
    rounds: bool,
    /// The song has been heard to play since, so its stop ends the take.
    ran: bool,
}

/// What came of the strips in a take: how many are on the song, how many could not be kept and why, and what else is to
/// be said.
#[derive(Debug, Default)]
pub struct Came {
    pub laid: usize,
    pub lost: Option<(usize, String)>,
    pub note: Option<String>,
}

/// One strip's take being written: the name it has on the song, where the strip played to, and its files; none for a
/// strip that played nothing.
type Written = (String, usize, Result<Option<Ready>, String>);

/// Words for a take that ran longer than there was room for.
fn cut_short(k: &[Kept], rate: f32) -> Option<String> {
    let full = k.iter().find(|k| k.frames.len() >= k.most)?;
    Some(format!("Only the first {:.0} min were kept: arm fewer strips", full.most as f32 / rate / 60.0))
}

/// The strips' takes on their way to the song, and the arrangement they were played in.
#[derive(Debug)]
pub struct Writing {
    slot: Slot<Vec<Written>>,
    home: Home,
    /// What is to be said of it besides.
    note: Option<String>,
}

/// Lays what one strip put out in time and writes it under `dir`, a file for each time round.
fn write(k: &Kept, t: &Rolling, dir: Option<&Path>, name: &str) -> Result<Option<Ready>, String> {
    let mut passes = k.passes();
    if !t.rounds {
        passes.truncate(1);
    }
    let made = lay((&k.frames, 0, t.keeper_rate()), &passes, &t.clock, t.kept, None);
    let Some(Laid { origin, span, takes }) = made else { return Ok(None) };
    if takes.iter().all(|x| x.left.iter().chain(&x.right).all(|v| v.abs() < SILENT)) {
        return Ok(None);
    }
    let dir = dir.ok_or("No room to keep the take")?;
    let mut files: Vec<PathBuf> = Vec::new();
    for (n, take) in takes.iter().enumerate() {
        let path = dir.join(format!("{name}-{}.opus", n + 1));
        super::write_take(&path, take)?;
        files.push(path);
    }
    Ok(Some((files, origin, span)))
}

/// Clip `i` put where its track plays into strip `strip`: on its own track when it has that to itself, else on the
/// first empty one.
pub(super) fn aim(p: &mut Project, i: usize, strip: usize) {
    // The tracks are every arrangement's, not only the open one's.
    let used = |p: &Project, t: usize| {
        let others = p.arrangements.iter().flat_map(|a| &a.clips);
        others.chain(p.clips.iter().enumerate().filter(|c| c.0 != i).map(|c| c.1)).any(|c| c.track == t)
    };
    let track = p.clips[i].track;
    if used(p, track) && p.track(track).strip != strip {
        p.clips[i].track = (0..).find(|&t| !used(p, t)).unwrap_or(track);
    }
    let track = p.clips[i].track;
    p.track_mut(track).strip = strip;
}

impl Rolling {
    pub fn seconds(&self) -> f32 {
        self.keeper.seconds()
    }

    fn keeper_rate(&self) -> u32 {
        self.keeper.rate as u32
    }
}

impl Create {
    /// Starts keeping the armed strips as the song is about to play by `plan`, when Record is on.
    pub(in super::super) fn strips_begin(&mut self, s: &mut State, plan: &Plan) {
        // Started again from elsewhere, what is kept goes on.
        if !self.recording || self.rec.recording() || self.rec.strips_roll() || self.armed_for(Arm::Out).is_empty() {
            return;
        }
        if self.what() != What::Song {
            return say(s, "Armed strips are kept while the song plays: switch from Pattern to Song".into());
        }
        let last = self.project.song_steps().saturating_sub(1);
        let region = plan.region.filter(|(a, b)| b > a);
        let from = region.map_or(plan.from.min(last), |r| r.0);
        let kept = (f64::from(from), region.map_or(f64::MAX, |r| f64::from(r.1)));
        self.strips_keep((from, plan.lead), kept, region.is_some());
    }

    /// Keeps the armed strips from now on: the song starts at step `from` after `lead` steps of clicks.
    pub(super) fn strips_keep(&mut self, (from, lead): (u32, u32), kept: (f64, f64), rounds: bool) {
        let armed = self.armed_for(Arm::Out);
        let (Some(live), false) = (&self.live, armed.is_empty()) else { return };
        let rate = self.booth.as_ref().map_or(48_000.0, |b| b.rate);
        let Ok(keeper) = Keeper::start(live.capture(&armed), rate) else { return };
        let clock = Clock::new(&self.project, from, lead, rate);
        self.rec.rolling = Some(Rolling { keeper, clock, kept, rounds, ran: false });
    }

    /// Ends the strips' take: it is laid in time and written on a thread of its own.
    pub(super) fn strips_end(&mut self) {
        let Some(mut t) = self.rec.rolling.take() else { return };
        let Some(live) = &self.live else { return };
        live.capture(&[]);
        let of = |k: &Kept| self.project.strips.get(live.strip_of(k.strip())?);
        let kept = t.keeper.finish();
        let note = cut_short(&kept, t.keeper.rate);
        let all: Vec<_> = kept.into_iter().filter_map(|k| Some((of(&k)?.clone(), k))).collect();
        let (strips, dir) = (self.project.strips.len(), super::super::sound::own_dir("takes"));
        let stamp = super::super::sound::stamp();
        let slot = away("create-strips", move || {
            let one = |(n, (strip, k)): (usize, (Strip, Kept))| {
                let to = if strip.output == NOWHERE || strip.output < strips { strip.output } else { 0 };
                (format!("{} take", strip.name), to, write(&k, &t, dir.as_deref(), &format!("strip-{stamp}-{}", n + 1)))
            };
            all.into_iter().enumerate().map(one).collect()
        });
        self.rec.writing = Some(Writing { slot, home: self.arrangement_open(), note });
    }

    /// Lets go of the strips' take: it was another project's.
    pub(in super::super) fn strips_let_go(&mut self) {
        if let Some(live) = self.live.as_ref().filter(|_| self.rec.rolling.is_some()) {
            live.capture(&[]);
        }
        (self.rec.rolling, self.rec.writing, self.rec.ended) = (None, None, Default::default());
    }

    /// Follows the song while strips are kept, and puts what they played on it once it is written.
    pub(super) fn strips_tick(&mut self) {
        let playing = self.live.as_ref().is_some_and(|l| l.playing());
        // A take of an input beside them ends both.
        if let Some(t) = self.rec.rolling.as_mut().filter(|_| self.rec.taking.is_none()) {
            t.ran |= playing;
            if t.ran && !playing {
                self.strips_end();
            }
        }
        let Some(got) = self.rec.writing.as_ref().and_then(|w| taken(&w.slot)) else { return };
        let Some(w) = self.rec.writing.take() else { return };
        let Some(arrangement) = self.arrangement_at(w.home) else {
            let note = "The arrangement the strips played in is gone: their takes are in the takes folder";
            self.rec.ended.strips = Some(Came { note: Some(note.into()), ..Came::default() });
            return;
        };
        let failed: Vec<String> = got.iter().filter_map(|x| x.2.as_ref().err().cloned()).collect();
        let ready: Vec<_> = got.into_iter().filter_map(|(name, to, r)| Some((name, to, r.ok()??))).collect();
        let n = ready.len();
        if n > 0 {
            self.edit_take();
            self.in_arrangement(arrangement, |c| {
                for (name, to, (files, origin, span)) in ready {
                    let i = put(&mut c.project, None, files, origin, span);
                    // It went through its strip already: it plays where that does. One heard only through its sends
                    // was never in the mix by itself, so its take waits, muted.
                    (c.project.clips[i].name, c.project.clips[i].mute) = (name, to == NOWHERE);
                    aim(&mut c.project, i, if to == NOWHERE { 0 } else { to });
                }
            });
        }
        let lost = failed.first().map(|why| (failed.len(), why.clone()));
        self.rec.ended.strips = Some(Came { laid: n, lost, note: w.note });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_take_longer_than_there_is_room_for_keeps_its_start_and_says_so() {
        let kept = |frames: usize, most: usize| Kept {
            capture: Arc::new(Capture::new(1)),
            taken: Taken::default(),
            frames: vec![[0.5; 2]; frames],
            marks: vec![Mark { count: 0, at: 0 }],
            most,
        };
        assert_eq!(cut_short(&[kept(100, 48_000)], 48_000.0), None);
        let mut full = kept(48_000 * 60, 48_000 * 60);
        full.look();
        assert_eq!((full.frames.len(), full.passes().len()), (48_000 * 60, 1), "no more is taken");
        let says = cut_short(&[full], 48_000.0).expect("full");
        assert!(says.starts_with("Only the first 1 min "), "{says}");
    }
}
