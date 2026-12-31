//! Hearing a sound before it is taken: a player beside the studio in the main mix, and what is made for it to play
//! off the screen's thread: a sound file in the song's tempo and key, a phrase on a preset, the start of a MIDI file
//! or a project.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use djsugar_studio as studio;
use studio::Sample;
use studio::instrument::presets::{Family, PRESETS};

use super::render::{self, Decoded, TICK, What};
use super::sound::{Edit, Heard, Slicing, hear};
use super::{Note, PPQ, Project, STEP, Sound};

/// How long one sound takes to fade out for the next, in seconds.
const FADE: f32 = 0.006;
/// Sounds are heard a little under full level, as the song plays on.
const LEVEL: f32 = 0.8;
/// The longest part of a sound that is heard, in seconds, and how far into a whole song it starts.
const LONGEST: f32 = 30.0;
const INTO_SONG: f32 = 0.25;
/// Sounds this long at most are listened to for their tempo and key, and fitted to the song.
const FITTED: f32 = 45.0;
/// One longer than this may be a loop.
const LOOPS: f32 = 1.2;
/// Bars of a MIDI file or project that are heard.
const BARS: u32 = 8;
/// Peaks kept to draw a sound.
pub const PEAKS: usize = 160;

/// A sound to play, and whether to wait for the song's next beat.
type Next = Option<(Arc<Sample>, bool)>;

/// The audio thread's half: one sound at a time, the last faded out under the next.
#[derive(Debug)]
pub struct Player {
    next: Receiver<Next>,
    done: SyncSender<Arc<Sample>>,
    now: Option<(Arc<Sample>, usize)>,
    waiting: Option<Next>,
    gain: f32,
    step: f32,
    /// Share of the sound played, as bits; negative while nothing is.
    at: Arc<AtomicU32>,
}

/// The screen's half.
#[derive(Debug)]
pub struct Listen {
    next: SyncSender<Next>,
    done: Receiver<Arc<Sample>>,
    at: Arc<AtomicU32>,
}

/// A player for sound at `rate`, and its handle.
pub fn connect(rate: f32) -> (Listen, Player) {
    let (next, rx) = sync_channel(8);
    let (tx, done) = sync_channel(16);
    let at = Arc::new(AtomicU32::new((-1f32).to_bits()));
    let step = 1.0 / (FADE * rate).max(1.0);
    (
        Listen { next, done, at: at.clone() },
        Player { next: rx, done: tx, now: None, waiting: None, gain: 0.0, step, at },
    )
}

impl Listen {
    /// Plays `s` in place of what plays, on the song's next beat when `on_beat`; none stops it.
    pub fn play(&self, s: Next) {
        while self.done.try_recv().is_ok() {}
        let _ = self.next.try_send(s);
    }

    /// How far through the sound it is, while one plays.
    pub fn at(&self) -> Option<f32> {
        Some(f32::from_bits(self.at.load(Ordering::Relaxed))).filter(|v| *v >= 0.0)
    }
}

impl Player {
    /// Adds what is heard to a buffer; `beat` is how many frames in the song's next beat comes, while it plays.
    pub fn render(&mut self, left: &mut [f32], right: &mut [f32], beat: Option<usize>) {
        while let Ok(n) = self.next.try_recv() {
            // One never started goes back to be freed on the screen's thread.
            if let Some(Some((s, _))) = self.waiting.replace(n) {
                let _ = self.done.try_send(s);
            }
        }
        if self.now.is_none() && self.waiting.is_none() {
            return;
        }
        for (i, (l, r)) in left.iter_mut().zip(right).enumerate() {
            if let Some(next) = &self.waiting {
                // What plays sounds on until the next may start.
                let due = match next {
                    Some((_, true)) => beat.is_none_or(|b| i >= b),
                    _ => true,
                };
                if due && self.now.is_some() && self.gain > 0.0 {
                    self.gain = (self.gain - self.step).max(0.0);
                } else if due {
                    if let Some((old, _)) = self.now.take() {
                        let _ = self.done.try_send(old);
                    }
                    self.now = self.waiting.take().flatten().map(|(s, _)| (s, 0));
                    self.gain = LEVEL;
                }
            }
            let Some((s, at)) = &mut self.now else {
                if self.waiting.is_none() {
                    break;
                }
                continue;
            };
            let (Some(a), Some(b)) = (s.left.get(*at), s.right.get(*at)) else {
                if let Some((old, _)) = self.now.take() {
                    let _ = self.done.try_send(old);
                }
                continue;
            };
            *l += a * self.gain;
            *r += b * self.gain;
            *at += 1;
        }
        let share = self.now.as_ref().map_or(-1.0, |(s, at)| *at as f32 / s.len().max(1) as f32);
        self.at.store(share.to_bits(), Ordering::Relaxed);
    }
}

/// What to make something to hear of.
#[derive(Clone, Debug, PartialEq)]
pub enum Subject {
    File(PathBuf),
    Sound(Box<Sound>),
    Midi(PathBuf),
    Project(PathBuf),
}

/// The song a sound is heard for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setting {
    pub bpm: f64,
    pub root: u8,
    pub minor: bool,
    /// The rate the mix runs at.
    pub rate: f32,
    /// Fitted to the song's tempo and key.
    pub fit: bool,
}

/// A sound's shape and what was heard in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub peaks: Vec<f32>,
    pub secs: f32,
    pub heard: Heard,
    /// Whether it may be a loop, which is fitted to the song's tempo when taken.
    pub loops: bool,
}

fn look(s: &Sample, heard: Heard) -> Look {
    let n = s.len();
    let of = |i: usize| i * n / PEAKS;
    let peak = |i: usize| (of(i)..of(i + 1)).fold(0.0f32, |m, k| m.max(s.left[k].abs()).max(s.right[k].abs()));
    let secs = n as f32 / s.rate.max(1.0);
    Look { peaks: (0..PEAKS).map(peak).collect(), secs, heard, loops: secs > LOOPS && heard.bpm.is_some() }
}

/// What to play of `what`, and what it is like.
pub fn make(what: &Subject, on: Setting) -> Option<(Sample, Look)> {
    match what {
        Subject::File(path) => file(path, on),
        Subject::Sound(s) => {
            let p = phrase(s, on);
            let flat = render::render(&p, What::Pattern(0), on.rate as u32);
            let s = Sample::interleaved(on.rate, &flat, 2);
            let l = look(&s, Heard::default());
            Some((s, l))
        }
        Subject::Midi(path) => {
            let p = super::midi::song(&std::fs::read(path).ok()?, "")?;
            start_of(&p, on.rate)
        }
        Subject::Project(path) => start_of(&load(path)?, on.rate),
    }
}

/// A project to hear; a bundle is left be, as it would have to be unpacked.
fn load(path: &Path) -> Option<Project> {
    if super::import::reads(path) {
        return super::import::open(path).ok().map(|r| r.project);
    }
    path.extension().is_some_and(|x| x.eq_ignore_ascii_case("json")).then(|| Project::load(path).ok())?
}

fn file(path: &Path, on: Setting) -> Option<(Sample, Look)> {
    let t = sugar_decode::file(path).ok()?;
    let (left, right) = t.frames.iter().map(|f| (f[0], f[1])).unzip();
    let s = Sample::stereo(t.rate as f32, left, right);
    let secs = s.len() as f32 / s.rate.max(1.0);
    let short = secs <= FITTED;
    let heard = if short && secs > LOOPS { hear(&s) } else { Heard::default() };
    let l = look(&s, heard);
    let frames = |secs: f32| (secs * s.rate) as usize;
    let part = if short {
        let e = Edit { fit_tempo: on.fit && l.loops, fit_key: on.fit && l.loops, ..Edit::default() };
        if e.is_plain() { s } else { e.apply(&s, heard, on.bpm, on.root, on.minor).0 }
    } else {
        let from = frames(secs * INTO_SONG);
        s.trimmed(from, (from + frames(LONGEST)).min(s.len())).faded(frames_of(s.rate, 0.05), frames_of(s.rate, 1.0))
    };
    let part = if (part.rate - on.rate).abs() > 0.5 { part.at_rate(on.rate) } else { part };
    Some((part, l))
}

fn frames_of(rate: f32, secs: f32) -> usize {
    (rate * secs) as usize
}

/// The first bars of a song, or of its loop.
fn start_of(p: &Project, rate: f32) -> Option<(Sample, Look)> {
    let from = p.looped.map_or(0, |l| l.0);
    let to = (from + BARS * p.bar_steps()).min(p.song_steps());
    let clips = render::clips(p, What::Song);
    let b = render::to_studio(p, &clips, 0, &mut Decoded::default());
    let tick = |s: u32| i64::from(s * STEP) * TICK;
    let setup = studio::Setup::new(rate);
    let s = studio::render(&b.project, &b.bank, &setup, studio::Target::Master, (tick(from), tick(to)), 0.5);
    let heard = Heard { bpm: Some(f64::from(p.bpm)), ..Heard::default() };
    let l = Look { loops: false, ..look(&s, heard) };
    Some((s, l))
}

/// A bar that shows `sound` off: a beat on a kit, a line on a bass, a chord and its notes on the rest.
fn phrase(sound: &Sound, on: Setting) -> Project {
    let family = match sound {
        Sound::Preset(n) => PRESETS.get(usize::from(*n)).map(|p| p.family),
        Sound::Bass808 => Some(Family::Bass),
        _ => None,
    };
    let mut p =
        Project { bpm: on.bpm as f32, root: on.root, scale: if on.minor { 2 } else { 1 }, ..super::template(0) };
    let c = p.add_channel("Heard", sound.clone());
    p.channels[c].volume = 1.0;
    p.strips[0].volume = 1.0;
    let third = if on.minor { 3 } else { 4 };
    let root = on.root % 12;
    // On the song's own notes, the bass low and the rest about the middle of the keys.
    let (low, mid) = (36 + root, if root > 6 { 48 + root } else { 60 + root });
    let n = |beat: f32, len: f32, key: u8, vel: u8| {
        Note::new((beat * PPQ as f32) as u32, (len * PPQ as f32) as u32, key, vel)
    };
    let whole = |s: &Sound| matches!(s, Sound::Sample(_, e) if e.slicing == Slicing::Whole);
    p.patterns[0].notes[c] = match family {
        Some(Family::Kit) => [
            (0.0, 36, 110),
            (0.5, 42, 80),
            (1.0, 38, 105),
            (1.5, 42, 80),
            (2.0, 36, 110),
            (2.5, 46, 85),
            (3.0, 39, 100),
            (3.5, 42, 80),
        ]
        .map(|(b, k, v)| n(b, 0.25, k, v))
        .to_vec(),
        Some(Family::Bass) => {
            vec![n(0.0, 0.75, low, 110), n(1.0, 0.4, low, 90), n(1.5, 0.4, low + 7, 95), n(2.0, 1.5, low + 12, 105)]
        }
        Some(Family::Lead | Family::Pluck | Family::Bell) => vec![
            n(0.0, 0.5, mid + 12, 100),
            n(0.5, 0.5, mid + 12 + third, 90),
            n(1.0, 0.5, mid + 19, 100),
            n(1.5, 1.5, mid + 24, 105),
        ],
        Some(_) => {
            [0, third, 7].map(|k| n(0.0, 3.0, mid + k, 95)).into_iter().chain([n(2.0, 1.0, mid + 12, 95)]).collect()
        }
        None => match sound {
            Sound::Drum(_) => {
                [0, 4, 8, 12].iter().for_each(|&k| p.patterns[0].steps[c][k] = 105);
                Vec::new()
            }
            s if whole(s) => vec![n(0.0, 4.0, 60, 110)],
            _ => vec![n(0.0, 1.0, mid, 100), n(1.0, 1.0, mid + third, 95), n(2.0, 2.0, mid + 7, 100)],
        },
    };
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Setting = Setting { bpm: 120.0, root: 9, minor: true, rate: 48_000.0, fit: true };

    fn flat(v: f32, n: usize) -> Arc<Sample> {
        Arc::new(Sample::mono(1000.0, vec![v; n]))
    }

    #[test]
    fn a_sound_plays_through_and_the_next_fades_it_out() {
        let (l, mut p) = connect(1000.0);
        let mut run = |n: usize, beat| {
            let (mut a, mut b) = (vec![0.0; n], vec![0.0; n]);
            p.render(&mut a, &mut b, beat);
            a
        };
        assert_eq!(l.at(), None);
        l.play(Some((flat(1.0, 100), false)));
        let a = run(50, None);
        assert_eq!((a[0], l.at()), (LEVEL, Some(0.5)));
        l.play(Some((flat(-1.0, 40), true)));
        let a = run(50, Some(20));
        assert_eq!((a[19], a[40]), (LEVEL, -LEVEL), "on the beat, twenty frames in");
        assert!(a[22] < LEVEL && a[22] > 0.0, "faded, not cut");
        run(50, None);
        assert_eq!(l.at(), None, "over");
        assert_eq!(l.done.try_iter().count(), 2, "both come back to be freed here");
        l.play(None);
        assert!(run(10, None).iter().all(|v| *v == 0.0));
    }

    #[test]
    fn every_kind_of_sound_is_heard() {
        let peak = |s: &Sample| s.left.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let firsts = Family::ALL.iter().filter_map(|f| PRESETS.iter().position(|p| p.family == *f));
        let all = firsts.map(|n| Sound::Preset(n as u16)).chain([Sound::Drum(1), Sound::Bass808]);
        for sound in all {
            let (s, l) = make(&Subject::Sound(Box::new(sound.clone())), ON).unwrap();
            assert!(peak(&s) > 0.02, "{sound:?}: {}", peak(&s));
            assert_eq!(l.peaks.len(), PEAKS);
        }
    }

    #[test]
    fn files_projects_and_midi_are_heard_at_the_mixs_rate() {
        let dir = std::env::temp_dir().join(format!("create-listen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = Project::default();
        let (wav, json, mid) = (dir.join("hit.wav"), dir.join("p.json"), dir.join("p.mid"));
        std::fs::write(&wav, crate::sounds::wav(2, 24_000, &[0.5; 24_000])).unwrap();
        p.save(&json).unwrap();
        std::fs::write(&mid, super::super::midi::write(&p, What::Song)).unwrap();
        let (s, l) = make(&Subject::File(wav), ON).unwrap();
        assert!(s.rate == 48_000.0 && s.len().abs_diff(24_000) < 100 && (l.secs - 0.5).abs() < 1e-3 && !l.loops);
        for x in [Subject::Project(json), Subject::Midi(mid)] {
            let (s, l) = make(&x, ON).unwrap();
            assert!(s.left.iter().any(|v| v.abs() > 0.01) && l.heard.bpm == Some(124.0), "{x:?}");
        }
        assert!(make(&Subject::File(dir.join("none.wav")), ON).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
