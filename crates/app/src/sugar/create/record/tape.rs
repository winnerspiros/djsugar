//! An input kept as it comes by a thread of its own, so a take goes on while the screen is busy or away, and laid
//! in time: which part of it was played along with which part of the song.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use djsugar_engine::MasterFeed;
use djsugar_engine::capture::Line;

use super::booth::Beat;
use super::safe::Safe;

/// What is recorded: an input device, or all that the main mix plays.
pub enum Input {
    Line(Line),
    Mix(MasterFeed),
}

/// Frames to one entry of a take's peaks.
pub const PEAK: usize = 512;

#[derive(Debug)]
struct Kept {
    /// Whether what comes is kept, or only its level told.
    on: bool,
    /// Whether it is kept from the first sound on, and none has come yet.
    waits: bool,
    gain: f32,
    /// How often the thread has looked for more.
    looks: u64,
    /// Lanes to a frame, one after another in all that is held.
    lanes: usize,
    frames: Vec<[f32; 2]>,
    /// The input's count at the first frame kept.
    from: u64,
    peaks: Vec<f32>,
    /// What came lately while nothing was kept, for what was played before Record was pressed.
    before: VecDeque<[f32; 2]>,
    /// The most of it held, in frames.
    most: usize,
    level: f32,
    /// Where the take is written as it comes, to be found again if the app goes.
    safe: Option<PathBuf>,
    /// When the screen last asked for the level.
    looked: Instant,
}

impl Kept {
    fn new(on: bool, gain: f32, most: usize, lanes: usize) -> Kept {
        Kept {
            on,
            waits: false,
            gain,
            looks: 0,
            lanes,
            frames: Vec::new(),
            from: 0,
            peaks: Vec::new(),
            before: VecDeque::new(),
            most,
            level: 0.0,
            safe: None,
            looked: Instant::now(),
        }
    }
}

impl Kept {
    fn hear(&mut self, x: &[[f32; 2]], came: u64) {
        self.looks += 1;
        let top = |x: &[[f32; 2]]| x.iter().fold(0.0f32, |m, f| m.max(f[0].abs()).max(f[1].abs()));
        self.level = self.level.max(top(x) * self.gain);
        if self.waits && top(x) * self.gain >= HEARD {
            // A little of what came just before belongs to it, so its attack is whole.
            let lead = ((self.most / BEFORE) / 20 / self.lanes * self.lanes).min(self.before.len());
            self.frames = self.before.split_off(self.before.len() - lead).into();
            self.before.clear();
            self.from = came.saturating_sub((lead / self.lanes) as u64);
            (self.on, self.waits) = (true, false);
        }
        if !self.on {
            self.before.extend(x.iter().map(|f| f.map(|v| v * self.gain)));
            self.before.drain(..self.before.len().saturating_sub(self.most));
            return;
        }
        if self.frames.is_empty() {
            self.from = came;
        }
        let block = PEAK * self.lanes;
        let first = self.frames.len() / block;
        self.frames.extend(x.iter().map(|f| f.map(|v| v * self.gain)));
        self.peaks.truncate(first);
        self.peaks.extend(self.frames[first * block..].chunks(block).map(top));
    }
}

/// An input this loud is sound and not its own hiss: 40 dB under full.
const HEARD: f32 = 0.01;
/// Seconds held of what came before Record was pressed.
pub const BEFORE: usize = 60;

/// How often the thread looks for more.
const LOOK: Duration = Duration::from_millis(10);
/// With nothing kept and no one looking for this long, the input is let go: no microphone stays open unseen.
const AWAY: Duration = Duration::from_secs(3);

pub struct Tape {
    kept: Arc<Mutex<Kept>>,
    stop: Arc<AtomicBool>,
    lost: Arc<AtomicBool>,
    away: Arc<AtomicBool>,
    /// Frames that have come, counted where they come in.
    pub came: Arc<AtomicU64>,
    pub rate: u32,
    pub name: String,
    pub channels: usize,
    /// Picks of the input's channels taken at once.
    pub lanes: usize,
    /// Whether the count is only brought up to date at each look, so its latest is nearest the truth.
    pub looked: bool,
    thread: Option<std::thread::JoinHandle<Option<MasterFeed>>>,
}

impl std::fmt::Debug for Tape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "tape of {}", self.name)
    }
}

impl Tape {
    /// Runs `input`, the main mix at `rate`.
    pub fn new(mut input: Input, rate: u32) -> Result<Tape, String> {
        let kept = Arc::new(Mutex::new(Kept::new(false, 1.0, 0, 1)));
        let (stop, away) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (came, lost, rate, name, channels, looked) = match &input {
            Input::Line(l) => (l.came.clone(), l.lost.clone(), l.rate, l.name.clone(), l.channels, false),
            Input::Mix(_) => (Arc::default(), Arc::default(), rate, "All that plays".into(), 2, true),
        };
        let lanes = if let Input::Line(l) = &input { l.lanes } else { 1 };
        if let Ok(mut k) = kept.lock() {
            (k.most, k.lanes) = (BEFORE * rate as usize * lanes, lanes);
        }
        let thread = std::thread::Builder::new().name("tape".into()).spawn({
            let (kept, stop, came, away) = (kept.clone(), stop.clone(), came.clone(), away.clone());
            move || {
                if let Input::Mix(m) = &input {
                    m.set_active(true);
                }
                let (mut flat, mut x, mut total) = (Vec::new(), Vec::new(), 0u64);
                let (mut safe, mut fresh): (Option<Safe>, _) = (None, Vec::new());
                loop {
                    let mut last = stop.load(Ordering::Acquire);
                    x.clear();
                    match &mut input {
                        Input::Line(l) => l.take(&mut x),
                        Input::Mix(m) => {
                            flat.clear();
                            m.drain_into(&mut flat);
                            x.extend_from_slice(flat.as_chunks::<2>().0);
                            came.fetch_add(x.len() as u64, Ordering::Release);
                        }
                    }
                    if let Ok(mut k) = kept.lock() {
                        k.hear(&x, total);
                        let place = k.safe.as_ref().filter(|_| k.on);
                        if place != safe.as_ref().map(|s| &s.path) {
                            safe = place.and_then(|p| Safe::begin(p, rate).ok());
                        }
                        // Written only once the lock is let go: a disk may be slow.
                        fresh.clear();
                        if let Some(s) = &safe {
                            let new = k.frames.get(s.frames * lanes..).unwrap_or_default();
                            if lanes == 1 { fresh.extend(new) } else { fresh = together(new, lanes) }
                        }
                        if !k.on && !k.waits && k.looked.elapsed() > AWAY {
                            away.store(true, Ordering::Release);
                            last = true;
                        }
                    }
                    if safe.as_mut().is_some_and(|s| s.put(&fresh).is_err()) {
                        // No room: it is held in memory all the same, and what is written makes room to keep it.
                        if let Ok(mut k) = kept.lock() {
                            k.safe = None;
                        }
                        let part = safe.take().map(|s| s.path);
                        super::safe::done(part.as_deref());
                    }
                    total += (x.len() / lanes) as u64;
                    if last {
                        break;
                    }
                    std::thread::sleep(LOOK);
                }
                // An input device closes here; the main mix's feed goes back.
                match input {
                    Input::Line(_) => None,
                    Input::Mix(m) => {
                        m.set_active(false);
                        Some(m)
                    }
                }
            }
        });
        let thread = Some(thread.map_err(|e| e.to_string())?);
        Ok(Tape { kept, stop, lost, away, came, rate, name, channels, lanes, looked, thread })
    }

    /// Keeps what comes from now on, starting anew.
    pub fn keep(&self, safe: Option<PathBuf>) {
        if let Ok(mut k) = self.kept.lock() {
            *k = Kept { safe, looks: k.looks, ..Kept::new(true, k.gain, k.most, k.lanes) };
        }
    }

    /// Keeps what comes from the first sound on; silence before it is left out.
    pub fn wait(&self, safe: Option<PathBuf>) {
        if let Ok(mut k) = self.kept.lock() {
            *k = Kept { waits: true, safe, looks: k.looks, ..Kept::new(false, k.gain, k.most, k.lanes) };
        }
    }

    pub fn is_waiting(&self) -> bool {
        self.kept.lock().is_ok_and(|k| k.waits)
    }

    /// Waits until all that has come by now is in: two looks, as one may be under way. A busy device takes its time.
    pub(super) fn catch_up(&self) {
        let looks = || self.kept.lock().map_or(0, |k| k.looks);
        let (from, since) = (looks(), Instant::now());
        while looks() < from + 2 && since.elapsed() < Duration::from_secs(1) && !self.is_away() {
            std::thread::sleep(LOOK / 4);
        }
    }

    /// Stops keeping, and hands over what was: the sound, and the input's count at its first frame.
    pub fn cut(&self) -> (Vec<Vec<[f32; 2]>>, u64) {
        // What has come but was not looked for yet belongs to the take.
        self.catch_up();
        let Ok(mut k) = self.kept.lock() else { return (vec![Vec::new()], 0) };
        (k.on, k.waits, k.safe) = (false, false, None);
        let all = std::mem::take(&mut k.frames);
        if self.lanes == 1 {
            return (vec![all], k.from);
        }
        ((0..self.lanes).map(|n| all.iter().skip(n).step_by(self.lanes).copied().collect()).collect(), k.from)
    }

    /// Hands over what came in the last [`BEFORE`] seconds while nothing was kept, all lanes together.
    pub fn before(&self) -> Vec<[f32; 2]> {
        let all: Vec<[f32; 2]> = self.kept.lock().map_or(Vec::new(), |mut k| std::mem::take(&mut k.before).into());
        together(&all, self.lanes)
    }

    pub fn gain(&self, g: f32) {
        if let Ok(mut k) = self.kept.lock() {
            k.gain = g;
        }
    }

    /// The loudest sample since the last look.
    pub fn level(&self) -> f32 {
        self.kept.lock().map_or(0.0, |mut k| {
            k.looked = Instant::now();
            std::mem::take(&mut k.level)
        })
    }

    /// Seconds kept so far.
    pub fn seconds(&self) -> f32 {
        self.kept.lock().map_or(0.0, |k| (k.frames.len() / k.lanes) as f32 / self.rate as f32)
    }

    /// The loudest sample of each of `n` spans of `per` input frames from count `from`, for drawing.
    pub fn columns(&self, from: f64, per: f64, n: usize, out: &mut Vec<f32>) {
        out.clear();
        let Ok(k) = self.kept.lock() else { return };
        out.extend((0..n).map(|i| {
            let at = |i: usize| ((from + i as f64 * per - k.from as f64) / PEAK as f64).max(0.0) as usize;
            let (a, b) = (at(i), at(i + 1));
            k.peaks.get(a..(b.max(a + 1)).min(k.peaks.len())).map_or(0.0, |p| p.iter().copied().fold(0.0, f32::max))
        }));
    }

    /// Whether it let the input go for want of anyone looking.
    pub fn is_away(&self) -> bool {
        self.away.load(Ordering::Acquire)
    }

    /// Lets the input go at once, as if no one had looked in for a while.
    #[cfg(test)]
    pub fn let_go(&self) {
        self.away.store(true, Ordering::Release);
    }

    pub fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// Closes the input; the main mix's feed comes back, to be used again.
    pub fn close(mut self) -> Option<MasterFeed> {
        self.stop.store(true, Ordering::Release);
        self.thread.take()?.join().ok()?
    }
}

impl Drop for Tape {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The song played through once while recording: from and to in the studio's frames, and the input's count
/// (between two frames too) as its first was heard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pass {
    pub from: u64,
    pub to: u64,
    pub input: f64,
}

/// Buffers around a pass its time is judged from.
const NEAR: usize = 200;

/// The passes in `beats`, for a mix at `out` and an input at `rate`, which comes `late` seconds after the sound it
/// was played to. `looped` is the span the studio goes round in; `latest` as [`Tape::looked`].
pub fn passes(beats: &[Beat], (out, rate): (f64, f64), late: f64, looped: (u64, u64), latest: bool) -> Vec<Pass> {
    // While the song runs on, the mix's count and the song's place keep their distance.
    let gap = |b: &Beat| (b.out + u64::from(b.frames)) as i64 - b.at as i64;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    // Before the song is first heard (a late effect holds it back) its place stands still.
    for (i, b) in beats.iter().enumerate().filter(|(_, b)| b.playing && b.at > 0) {
        match runs.last_mut() {
            Some((a, z)) if gap(&beats[*a]) == gap(b) => *z = i,
            _ => runs.push((i, i)),
        }
    }
    let ahead = |a: usize, z: usize| {
        let near = &beats[a.saturating_sub(NEAR)..(z + 1 + NEAR).min(beats.len())];
        apart(near, (out, rate), latest)
    };
    let made = runs.iter().enumerate().map(|(k, &(a, z))| {
        let (first, last) = (&beats[a], &beats[z]);
        let round = k > 0 && first.at < beats[runs[k - 1].1].at;
        let from = first.at.saturating_sub(u64::from(first.frames)).max(if round { looped.0 } else { 0 });
        // The notes begin a buffer or two after the song did.
        let from = if k == 0 && from <= u64::from(first.frames) * 8 { 0 } else { from };
        // Going round inside a buffer, the pass ran on to the loop's end.
        let goes_round = runs.get(k + 1).is_some_and(|r| r.0 == z + 1 && beats[r.0].at < last.at);
        let to = if goes_round { looped.1 } else { last.at };
        let heard = (from as i64 + gap(first)) as f64 / out;
        Pass { from, to, input: (heard + ahead(a, z) + late) * rate }
    });
    made.filter(|p| p.to > p.from).collect()
}

/// The lanes of each frame summed.
pub fn together(x: &[[f32; 2]], lanes: usize) -> Vec<[f32; 2]> {
    x.chunks_exact(lanes).map(|f| f.iter().fold([0.0; 2], |a, b| [a[0] + b[0], a[1] + b[1]])).collect()
}

/// Seconds the input's clock is ahead of the mix's. Each buffer's is off by as much as the devices' own buffers, so
/// the middle of many is taken, or the latest where [`Tape::looked`].
pub fn apart(beats: &[Beat], (out, rate): (f64, f64), latest: bool) -> f64 {
    let mut d: Vec<f64> = beats.iter().map(|b| b.came as f64 / rate - b.out as f64 / out).collect();
    d.sort_by(f64::total_cmp);
    let i = if latest { d.len().saturating_sub(1) } else { d.len() / 2 };
    d.get(i).copied().unwrap_or(0.0)
}

/// Seconds from a probe's start in the mix, at its frame `began`, to its coming in: `x` is what was recorded, whose
/// first frame the input counted as `first`. None when it was not heard clearly.
pub fn delay(
    probe: &[f32],
    began: u64,
    beats: &[Beat],
    (x, first): (&[[f32; 2]], u64),
    (out, rate): (f64, f64),
) -> Option<f64> {
    let mono = x.iter().map(|f| (f[0] + f[1]) * 0.5).collect();
    let heard = djsugar_studio::Sample::mono(rate as f32, mono).at_rate(out as f32);
    // Where in the recording the mix played the probe, had it come at once.
    let from = (began as f64 / out + apart(beats, (out, rate), false)) * out - first as f64 / rate * out;
    let at = from.max(0.0) as usize;
    let d = djsugar_engine::round_trip::delay_fine(probe, heard.left.get(at..)?)?;
    Some((d + at as f64 - from) / out).filter(|d| (0.0..0.9).contains(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Buffers of `n` frames over `count` of them, the song going round `looped`, the input `behind` seconds.
    fn beats(n: u32, count: usize, looped: (u64, u64), rate: f64, behind: f64) -> Vec<Beat> {
        let (mut at, mut out) = (0, 10_000);
        let mut rough = djsugar_studio::dsp::Noise::default();
        (0..count)
            .map(|_| {
                let now = out as f64 / 48_000.0 - behind + f64::from(rough.white()) * 0.004;
                let b = Beat { out, came: (now * rate) as u64, frames: n, at: 0, playing: true };
                out += u64::from(n);
                at += u64::from(n);
                if at >= looped.1 {
                    at = looped.0 + at - looped.1;
                }
                Beat { at, ..b }
            })
            .collect()
    }

    #[test]
    fn several_inputs_at_once_are_told_apart() {
        let (line, mut feed) = Line::fed(8_000, 3);
        let tape = Tape::new(Input::Line(line), 48_000).unwrap();
        tape.keep(None);
        let x: Vec<[f32; 2]> = (0..3_000).map(|i| [(i % 3) as f32 * 0.1, 0.0]).collect();
        feed(&x);
        let (all, _) = tape.cut();
        assert_eq!(all.iter().map(Vec::len).collect::<Vec<_>>(), [1_000; 3]);
        assert!(all.iter().enumerate().all(|(n, l)| l.iter().all(|f| f[0] == n as f32 * 0.1)));
        assert_eq!(tape.came.load(Ordering::Acquire), 1_000);
        assert!((together(&x, 3)[0][0] - 0.3).abs() < 1e-6);
    }

    #[test]
    fn each_time_round_the_loop_is_a_pass_in_time_with_the_input() {
        let looped = (24_000, 72_100);
        let b = beats(192, 900, looped, 44_100.0, 0.05);
        let got = passes(&b, (48_000.0, 44_100.0), 0.03, looped, false);
        assert_eq!(got.len(), 4, "{got:?}");
        assert_eq!((got[0].from, got[0].to), (0, 72_100));
        assert_eq!((got[1].from, got[1].to, got[2].from), (24_000, 72_100, 24_000));
        // The mix had played 10000 frames when the song began, and the input runs 50 ms behind it, 30 late.
        let want = |played: f64| ((10_000.0 + played) / 48_000.0 - 0.05 + 0.03) * 44_100.0;
        for (p, played) in got.iter().zip([0.0, 72_100.0, 120_200.0, 168_300.0]) {
            assert!((p.input - want(played)).abs() < 44.0, "{p:?} is off by {} frames", p.input - want(played));
        }
    }

    #[test]
    fn a_song_held_back_by_a_late_effect_starts_when_it_is_heard() {
        let mut b = beats(256, 300, (0, u64::MAX), 48_000.0, 0.0);
        b.iter_mut().for_each(|b| b.at = b.at.saturating_sub(1_000));
        let got = passes(&b, (48_000.0, 48_000.0), 0.0, (0, u64::MAX), false);
        assert_eq!((got.len(), got[0].from), (1, 0));
        assert!((got[0].input - 11_000.0).abs() < 60.0, "{got:?}");
    }

    #[test]
    fn a_stop_and_a_jump_part_the_passes() {
        let mut b = beats(256, 300, (0, u64::MAX), 48_000.0, 0.0);
        b[100].playing = false;
        b[200..].iter_mut().for_each(|b| b.at += 48_000);
        let got = passes(&b, (48_000.0, 48_000.0), 0.0, (0, u64::MAX), false);
        let spans: Vec<_> = got.iter().map(|p| (p.from, p.to)).collect();
        assert_eq!(spans, [(0, 51_200), (99_200, 124_800)], "a buffer's gap in the notes changes nothing");
    }

    #[test]
    fn a_tape_that_waits_begins_just_before_the_first_sound() {
        let mut k = Kept { waits: true, ..Kept::new(false, 1.0, BEFORE * 48_000, 2) };
        let quiet = vec![[0.001; 2]; 9_600];
        for n in 0..3 {
            k.hear(&quiet, n * 4_800);
        }
        assert!(k.waits && !k.on && k.frames.is_empty());
        k.hear(&vec![[0.5; 2]; 960], 14_400);
        // A twentieth of a second of both inputs, then the sound.
        assert!(k.on && !k.waits);
        assert_eq!((k.frames.len(), k.from, k.frames[2_399][0], k.frames[2_400][0]), (3_360, 13_200, 0.001, 0.5));
        k.hear(&quiet, 14_880);
        assert_eq!(k.frames.len(), 3_360 + 9_600, "silence after it is part of the take");
    }

    #[test]
    fn a_tape_keeps_what_comes_only_when_told_and_tells_its_level() {
        let (line, mut feed) = Line::fed(8_000, 1);
        let tape = Tape::new(Input::Line(line), 48_000).unwrap();
        feed(&[[0.5, -0.8]; 1_000]);
        tape.catch_up();
        assert_eq!(tape.level(), 0.8);
        assert_eq!((tape.before().len(), tape.before().len()), (1_000, 0), "what came before is handed over once");
        tape.gain(0.5);
        tape.keep(None);
        feed(&[[0.25, 0.4]; 2_000]);
        let mut cols = Vec::new();
        tape.catch_up();
        tape.columns(1_000.0, 1_000.0, 4, &mut cols);
        assert_eq!(cols, [0.2, 0.2, 0.2, 0.0]);
        let (mut x, from) = tape.cut();
        let x = x.remove(0);
        assert_eq!((x.len(), x[0], from), (2_000, [0.125, 0.2], 1_000));
        assert!(!tape.is_away());
        std::thread::sleep(AWAY + LOOK * 10);
        assert!(tape.is_away() && tape.close().is_none(), "unseen, it lets the microphone go");
    }
}
