//! Music videos in the player's pictures' place, for the song playing and those either side (only they are kept):
//! a small picture first to start at once, a sharper one after, decoded by the device's video hardware where it
//! has it, held to the song heard through a map from its seconds to the video's (see [`sync`]), else not shown.

#[cfg(target_os = "macos")]
#[allow(
    unsafe_code,
    reason = "AVFoundation, CoreMedia and CoreVideo are C and Objective-C APIs; each sample is released once"
)]
mod avf;
mod bands;
pub mod canvas;
pub(crate) mod codecs;
pub(crate) mod hunt;
#[cfg(not(target_os = "android"))]
#[allow(unsafe_code, reason = "the hardware probes are C APIs (D3D11, libva, VideoToolbox); each handle is freed once")]
mod hw;
#[cfg(any(target_os = "android", test))]
mod inplace;
mod mask;
#[cfg(windows)]
#[allow(unsafe_code, reason = "Media Foundation and D3D11 are COM APIs; each shared handle is closed once")]
mod mf;
mod planes;
pub mod stream;
pub mod sync;
#[cfg(any(target_os = "android", test))]
mod ts;
pub mod vj;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use sugar_ui::{Painter, VideoFrame};

pub use sync::Map;

/// How long a change of song takes to fade from one video to the next.
const BLEND: f32 = 0.9;
/// How long a fade waits for the new video's first picture before the old one goes regardless, in seconds.
const FIRST: f64 = 3.0;
/// Seconds of video held ahead of the one playing, and of the others, so they start at once.
const AHEAD: f64 = 30.0;
const START: f64 = 5.0;
/// Lines of picture fetched first, to start at once, and then to keep.
pub const QUICK: u32 = 360;
pub const SHARP: u32 = 720;
/// The most lines asked for on Auto: a phone's hardware plays its screen's 1080 and more; a desktop what its
/// video hardware plays in the codec asked first ([`hw::lines`]), else 1080, what software plays smoothly.
#[cfg(not(target_os = "android"))]
fn auto_most() -> u32 {
    hw::lines(codecs::first_hardware(), ALLOW_60.load(std::sync::atomic::Ordering::Relaxed))
}
#[cfg(target_os = "android")]
fn auto_most() -> u32 {
    2160
}
/// The most lines the DJ lets be fetched (0: [`auto_most`]) and whether 60 frames a second may be, from the settings.
static CAP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static ALLOW_60: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Sets what [`Videos::want`] may ask for at most.
pub fn limit(lines: u32, smooth: bool) {
    CAP.store(lines, std::sync::atomic::Ordering::Relaxed);
    ALLOW_60.store(smooth, std::sync::atomic::Ordering::Relaxed);
}

/// The most lines asked for now: [`auto_most`] on Auto, else the DJ's own pick, 144p to 2160p, whatever the device.
fn most() -> u32 {
    match CAP.load(std::sync::atomic::Ordering::Relaxed) {
        0 => auto_most(),
        cap => cap,
    }
}

/// The lines fetched first to start at once: [`QUICK`], or fewer where the DJ picked a lower quality.
fn quick() -> u32 {
    QUICK.min(most())
}

/// Songs' videos kept for the session, those off the screen paused, before the longest unseen is let go.
const KEEP: usize = 8;
/// Times a song's video is asked for at most, and the wait before asking again after the first came to
/// nothing, tripled each time after.
const ASKS: u32 = 3;
const AGAIN: f64 = 20.0;
/// Endings of video files that may lie beside a song of the same name, to be shown with it.
const BESIDE: [&str; 5] = ["mp4", "webm", "mkv", "mov", "m4v"];

/// What is asked for a song's video: its YouTube ID when known; the song's artist, title and seconds (0 when not
/// known) to find a video by; the folder it goes in; how many lines of picture, and whether of 60 frames a second.
#[derive(Clone, Debug)]
pub struct Ask {
    pub id: Option<String>,
    pub artist: String,
    pub title: String,
    pub secs: u32,
    pub dir: PathBuf,
    pub lines: u32,
    pub smooth: bool,
    /// Set once the song's video is wanted no more, or the videos are turned off: a fetch still under way
    /// stops, and leaves the folder alone.
    pub off: Arc<AtomicBool>,
    /// Where a video found after the fetch answered with a stand-in (a canvas) is sent, to take its place.
    pub later: Option<std::sync::mpsc::Sender<Option<Got>>>,
}

/// Tells the fetches asked for a song's video to stop, once the song's place among the kept is let go.
#[derive(Debug, Default)]
struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// A song's video as it came: its file, the YouTube video it is, how long it runs, the parts of it marked as not
/// the music, and, when it is another video than the one the song's sound came from, the onsets of its sound.
#[derive(Clone, Debug, Default)]
pub struct Got {
    pub file: PathBuf,
    pub id: String,
    pub secs: Option<f64>,
    pub marked: Vec<(f64, f64)>,
    /// Another video than the song's own was taken, the song's own having only a still to show.
    pub other: bool,
    pub onsets: Option<Vec<f32>>,
    /// The onsets still being read off the screen's thread, the video shown meanwhile.
    pub onsets_later: Option<Arc<std::sync::OnceLock<Option<Vec<f32>>>>>,
    /// The video streamed as it plays, when it is: `file` is then where its decoder reads it.
    pub stream: Option<Arc<stream::Stream>>,
    /// A Spotify Canvas, shown for a song with no music video: looped as it is, never matched to the song.
    pub canvas: bool,
}

pub type Fetch = Arc<dyn Fn(&Ask) -> Option<Got> + Send + Sync>;

/// A song as the videos know it: what it is kept under (its file), its YouTube ID when its sound is that video's
/// own, and its artist, title and seconds (0 when not known) to find a video by.
#[derive(Clone, Debug, PartialEq)]
pub struct Song {
    pub key: String,
    pub id: Option<String>,
    pub artist: String,
    pub title: String,
    pub secs: u32,
}

/// Where the deck playing a song is: seconds heard, whether it moves, and how long the song is.
pub type Clock = (f64, bool, f64);

/// A song's video while it is wanted.
#[derive(Debug, Default)]
struct Kept {
    key: String,
    got: Option<Got>,
    /// The sound is the video's own: a video beside the song's file, or the YouTube video it came from.
    own: bool,
    coming: Option<Receiver<Option<Got>>>,
    /// A video found after a canvas was shown in its stead, to take its place.
    better: Option<Receiver<Option<Got>>>,
    /// The canvas shown until the video that came after it is matched to the song: it loops on meanwhile.
    canvas_left: Option<(Got, Map)>,
    /// Lines of the sharpest picture asked for or there; the most for a file beside the song, all there is.
    sharp: u32,
    sharpening: Option<Receiver<Option<Got>>>,
    /// Whether the picture asked for or there is of 60 frames a second.
    smooth: bool,
    /// The picture being fetched is asked on purpose though not sharper, a smaller one for a hot phone or one of
    /// another frame rate: taken all the same.
    smaller: bool,
    /// Lines of the last sharper picture not had: as many or fewer wait for `again` before they are asked again.
    failed: u32,
    /// Decided: the map, or none when the song and video could not be matched.
    map: Option<Option<Map>>,
    mapping: Option<Receiver<Option<Map>>>,
    /// The map a video is shown by while it is still being matched: it moves to the match once sure, or goes.
    guess: Option<Map>,
    /// Times asked for, and when it may be asked again after coming to nothing.
    asks: u32,
    again: Option<Instant>,
    /// When it was last among the songs wanted, so the longest unseen is let go first.
    seen: Option<Instant>,
    stop: Stop,
}

impl Kept {
    fn busy(&self) -> bool {
        self.coming.is_some() || self.sharpening.is_some()
    }

    /// The video and its map, once both are there and sure.
    fn ready(&self) -> Option<(&Got, &Map)> {
        let real = || Some((self.got.as_ref()?, self.map.as_ref()?.as_ref()?));
        let guessed = || Some((self.got.as_ref()?, self.guess.as_ref().filter(|_| self.map.is_none())?));
        real().or_else(|| self.canvas_left.as_ref().map(|(g, m)| (g, m))).or_else(guessed)
    }

    /// A video came after the canvas shown, and is matched: it fades in over the canvas.
    fn swaps(&self) -> bool {
        self.canvas_left.is_some() && self.got.is_some() && matches!(self.map, Some(Some(_)))
    }
}

pub struct Videos {
    dir: PathBuf,
    fetch: Fetch,
    kept: Vec<Kept>,
    decoders: [Decoder; 2],
    /// The song each decoder shows.
    shown: [Option<String>; 2],
    /// How fast each decoder's song is heard to move, from where it was last seen and when.
    pace: [(f64, Instant, f64); 2],
    /// The decoder of the song playing, and when it took over from the other.
    front: usize,
    since: Option<Instant>,
    /// Whether each decoder's video has had a frame since it was shown, so the first is told of once.
    framed: [bool; 2],
    /// When each decoder was given its video, to tell how long its first frame took.
    opened: [Instant; 2],
    /// No song to show a video for, as last told.
    idle: bool,
    /// The stream of a video that still plays beneath its sharper one, kept served until that has faded in.
    leaving: Option<Arc<stream::Stream>>,
    /// Every match made this session, by song and video, so none is made twice.
    matched: std::collections::HashMap<(String, String), Option<Map>>,
    /// Lines of picture wanted where the video is shown now, and why.
    want: (u32, &'static str),
    /// Whether 60 frames a second suit where the video is shown, and why; and whether they are asked for now.
    smooth: (bool, &'static str),
    smoothed: bool,
    /// Why the playing song's video is not asked sharper though wanted so, as last told.
    held: Option<&'static str>,
    /// The phone is hot (the system says 3 or more, not only a forecast): no more than the small picture's lines,
    /// and less again on leaving full screen. At 2 the hardware decoder still has full screen sharp.
    hot: fn() -> bool,
    /// The song coming in on a mix and how much of it the mixer lets through, and when told so.
    mix: Option<(String, f32, Instant)>,
    /// How each decoder's clip looks (light, motion), from a coarse grid of its frames, and its last grid.
    clips: [vj::Clip; 2],
    grids: [[u8; vj::GRID]; 2],
    /// The outgoing video is held on its frame, as an echo out or a brake leaves its sound.
    freeze: bool,
}

impl std::fmt::Debug for Videos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Videos").field("dir", &self.dir).field("shown", &self.shown).finish_non_exhaustive()
    }
}

impl Videos {
    /// Videos kept in `dir`; any left from an earlier run are deleted.
    pub fn new(dir: PathBuf, fetch: Fetch) -> Self {
        let _ = std::fs::remove_dir_all(&dir);
        Self {
            dir,
            fetch,
            kept: Vec::new(),
            decoders: [Decoder::new(), Decoder::new()],
            shown: [None, None],
            pace: [(0.0, Instant::now(), 1.0); 2],
            front: 0,
            since: None,
            framed: [false; 2],
            opened: [Instant::now(); 2],
            idle: false,
            leaving: None,
            matched: std::collections::HashMap::new(),
            want: (SHARP, "the small picture"),
            smooth: (false, "the small picture"),
            smoothed: false,
            held: None,
            hot: || djsugar_engine::background::heat_felt() >= 3,
            mix: None,
            clips: [vj::Clip::default(); 2],
            grids: [[0; vj::GRID]; 2],
            freeze: false,
        }
    }

    /// Where the video is shown now needs pictures `lines` tall, at once when it has fewer; `smooth` says whether 60
    /// frames a second suit it there, and why: asked for only while the phone is not hot.
    pub fn want(&mut self, lines: u32, why: &'static str, smooth: (bool, &'static str)) {
        let lines = lines.clamp(quick(), most());
        let smooth = if ALLOW_60.load(std::sync::atomic::Ordering::Relaxed) { smooth } else { (false, "60 off") };
        if self.want.0 != lines {
            crate::log::note(&format!("videos: {lines} lines wanted now, for {why}"));
        }
        self.want = (lines, why);
        self.smooth = smooth;
    }

    /// Stops decoding and deletes every video fetched, as when they are turned off.
    pub fn clear(&mut self) {
        for d in &mut self.decoders {
            d.open(None, "");
        }
        self.shown = [None, None];
        self.leaving = None;
        self.kept.clear();
        self.smoothed = false;
        SMOOTH.store(false, Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&self.dir);
    }

    /// Deletes a video file, if it is one fetched here: a song's own beside it is the user's.
    fn drop_file(&self, f: &Path) {
        if f.starts_with(&self.dir) {
            let _ = std::fs::remove_file(f);
        }
    }

    /// Keeps the videos of `songs` (the one playing first) coming and the rest deleted, matches each to its song,
    /// moves to the playing song's once there and sure, and hands the newest frames to the painter. `clock` and
    /// `onsets` say where the deck of a song kept under a key is and what its sound's onsets are.
    pub fn step(
        &mut self,
        painter: &mut Painter,
        songs: &[Song],
        clock: impl Fn(&str) -> Option<Clock>,
        onsets: impl Fn(&str) -> Option<Vec<f32>>,
    ) {
        if songs.is_empty() != self.idle {
            self.idle = songs.is_empty();
            if self.idle {
                crate::log::note("videos: none asked, no song from a file is playing");
            }
        }
        self.collect(painter);
        let now = Instant::now();
        for k in &mut self.kept {
            if songs.iter().any(|s| s.key == k.key) {
                k.seen = Some(now);
            }
        }
        self.let_go(songs);
        self.ask(songs);
        // The video playing is held well ahead, the next only its start, to show at once when its turn comes; any
        // other is paused off the screen, kept with its place, its links and its match for when it comes back.
        for k in &self.kept {
            let Some(s) = k.got.as_ref().and_then(|g| g.stream.as_ref()) else { continue };
            let secs = clock(&k.key).map(|c| c.2).or(k.got.as_ref().and_then(|g| g.secs)).unwrap_or(240.0);
            let playing = self.shown[self.front].as_deref() == Some(&k.key);
            let shown = self.shown.iter().flatten().any(|s| *s == k.key);
            let wanted = songs.iter().take(2).any(|s| s.key == k.key);
            s.pause(!shown && !wanted);
            s.hold(if playing { AHEAD } else { START }, secs);
        }
        self.match_up(songs, &clock, onsets);
        self.show(painter, songs);
        // A fade begins with the new video's first picture, so the one before is not taken away for nothing to
        // show; a video that brings none within a few seconds is waited for no longer.
        let f = self.front;
        if self.shown[f].is_some() && !self.framed[f] && self.opened[f].elapsed().as_secs_f64() < FIRST {
            self.since = Some(Instant::now());
        }
        for n in 0..2 {
            let Some(key) = self.shown[n].clone() else { continue };
            let map = self.kept.iter().find(|k| k.key == key).and_then(|k| k.ready()).map(|(_, m)| m.clone());
            let (Some((heard, moving, _)), Some(map)) = (clock(&key), map) else {
                self.decoders[n].rest();
                continue;
            };
            // How fast the song is heard, from how far it moved since last seen: a deck sped up or slowed
            // takes its video with it. A jump is no pace, and is left to the decoder to seek.
            let (was, when, pace) = self.pace[n];
            let dt = when.elapsed().as_secs_f64();
            let mut pace = pace;
            if moving && dt > 0.05 {
                let seen = (heard - was) / dt;
                if (0.25..4.0).contains(&seen) {
                    pace += (seen - pace) * 0.3;
                }
            }
            if !moving || dt > 0.05 {
                self.pace[n] = (heard, Instant::now(), pace);
            }
            let rounded = (pace * 50.0).round() / 50.0;
            let moving = moving && !(self.freeze && n != self.front);
            self.decoders[n].time((map.to_video(heard), moving, rounded * map.rate()));
            if let Some(f) = self.decoders[n].take() {
                let mut grid = [0; vj::GRID];
                let size = (f.width as usize, f.height as usize);
                if vj::sample(&f.luma, f.luma_stride as usize, size, f.sample == 2, &mut grid) {
                    self.clips[n].seen(&grid, &self.grids[n]);
                    self.grids[n] = grid;
                }
                if !self.framed[n] {
                    self.framed[n] = true;
                    let ms = self.opened[n].elapsed().as_millis();
                    let got = self.kept.iter().find(|k| k.key == key).and_then(|k| k.got.as_ref());
                    let kb = got.and_then(|g| g.stream.as_ref()).map_or(0, |s| s.fetched() / 1000);
                    crate::log::note(&format!(
                        "video for {key}: first frame {}x{} in {ms} ms, {kb} kB streamed",
                        f.width, f.height
                    ));
                }
                let old = painter.videos[n].replace(f);
                self.decoders[n].spare(old);
            }
        }
        // Faded out, the old video stops.
        if self.blend() >= 1.0 && self.shown[1 - self.front].is_some() {
            self.decoders[1 - self.front].open(None, "");
            self.shown[1 - self.front] = None;
            painter.videos[1 - self.front] = None;
            self.leaving = None;
        }
    }

    /// Lets go of the videos unseen longest once more than `KEEP` are kept: never one shown, coming or wanted.
    /// With no picture on the screen: the songs' videos are still asked for, from the tap and ahead of the next,
    /// so one is there when the song's page opens; nothing is opened or decoded.
    pub fn ahead(&mut self, songs: &[Song]) {
        if !songs.is_empty() {
            self.let_go(songs);
            self.ask(songs);
        }
    }

    fn let_go(&mut self, songs: &[Song]) {
        while self.kept.len() > KEEP {
            let idle = |k: &Kept| {
                !k.busy() && !songs.iter().any(|s| s.key == k.key) && !self.shown.iter().flatten().any(|s| *s == k.key)
            };
            let Some(n) = (0..self.kept.len()).filter(|&n| idle(&self.kept[n])).min_by_key(|&n| self.kept[n].seen)
            else {
                return;
            };
            let k = self.kept.remove(n);
            crate::log::note(&format!("video for {}: let go, the longest unseen of {} kept", k.key, KEEP + 1));
            if let Some(g) = &k.got {
                self.drop_file(&g.file);
            }
        }
    }

    fn collect(&mut self, painter: &mut Painter) {
        let mut came = Vec::new();
        for k in &mut self.kept {
            let answer = match k.coming.as_ref().map(Receiver::try_recv) {
                Some(Ok(got)) => Some(got),
                Some(Err(std::sync::mpsc::TryRecvError::Disconnected)) => {
                    // Its fetch died without a word: counted as none, so it is asked again, not waited on for ever.
                    crate::log::note(&format!("video for {}: its fetch ended without an answer", k.key));
                    Some(None)
                }
                _ => None,
            };
            if let Some(got) = answer {
                k.coming = None;
                if got.is_none() {
                    // None found: decided at once, so the song shows its pictures; asked again later, a few times.
                    let wait = AGAIN * 3f64.powi(k.asks.saturating_sub(1) as i32);
                    let then = match k.asks < ASKS {
                        true => {
                            k.again = Some(Instant::now() + std::time::Duration::from_secs_f64(wait));
                            format!("asked again in {wait:.0} s if still wanted")
                        }
                        false => format!("not asked again, {} asks came to nothing", k.asks),
                    };
                    crate::log::note(&format!("video for {}: none had, pictures shown, {then}", k.key));
                    k.map = Some(None);
                }
                // Another video's sound is not the song's: matched by their onsets like one searched for.
                k.own &= !got.as_ref().is_some_and(|g| g.other || g.canvas);
                if got.as_ref().is_some_and(|g| g.canvas) {
                    k.sharp = u32::MAX;
                }
                k.got = got;
            }
            // The video found after its canvas was shown: it takes the canvas's place, matched to the song afresh.
            if k.coming.is_none()
                && let Some(Some(video)) = k.better.as_ref().and_then(|rx| rx.try_recv().ok())
            {
                k.better = None;
                crate::log::note(&format!("video for {}: a video came after its canvas, shown in its place", k.key));
                k.canvas_left = k.got.replace(video).filter(|g| g.canvas).map(|g| (g, Map::same()));
                k.own = false;
                k.sharp = QUICK;
                k.map = None;
                k.mapping = None;
                continue;
            }
            if let Some(got) = k.sharpening.as_ref().and_then(|rx| rx.try_recv().ok()) {
                k.sharpening = None;
                let lines = |g: &Got| g.stream.as_ref().and_then(|s| s.lines());
                // Sharper only with more lines told, and not the same file: a whole file (a progressive mp4) tells
                // none, and opened again in its own place it would only start over.
                let sharper = |new: &Got, old: &Got| {
                    new.file != old.file && lines(new).is_some_and(|n| lines(old).is_none_or(|o| n > o))
                };
                if got.is_none() {
                    // Not had (the network, the site): the lines shown are what it has, asked again in a while.
                    k.failed = k.sharp;
                    k.sharp = k.got.as_ref().and_then(lines).unwrap_or(QUICK);
                    k.smaller = false;
                    k.again = Some(Instant::now() + std::time::Duration::from_secs_f64(AGAIN));
                    crate::log::note(&format!(
                        "video for {}: the sharper picture was not had, {} lines shown, asked again in {AGAIN:.0} s",
                        k.key, k.sharp
                    ));
                    continue;
                }
                // The same whole file again, to the byte (as a turn to 60 frames a second gets where only 30 are
                // offered), is kept as it plays: reopened, it would only start over.
                let same = |new: &Got, old: &Got| match (&new.stream, &old.stream) {
                    (Some(n), Some(o)) => n.lines().is_none() && o.lines().is_none() && n.size() == o.size(),
                    (None, None) => new.file == old.file,
                    _ => false,
                };
                if let (Some(new), Some(old)) = (&got, &k.got)
                    && same(new, old)
                {
                    k.smaller = false;
                    crate::log::note(&format!(
                        "video for {}: the picture asked for is the one shown, {} bytes, not opened again",
                        k.key,
                        new.stream.as_deref().map_or(0, stream::Stream::size)
                    ));
                    continue;
                }
                if let (Some(new), Some(old)) = (&got, &k.got)
                    && !std::mem::take(&mut k.smaller)
                    && !sharper(new, old)
                {
                    let (n, o) = (lines(new).unwrap_or(0), lines(old).unwrap_or(0));
                    crate::log::note(&format!(
                        "video for {}: the sharper picture came with {n} lines, no more than the {o} shown, kept as is",
                        k.key
                    ));
                    continue;
                }
                if let (Some(new), Some(old)) = (got, k.got.as_mut()) {
                    let lines = lines(&new).unwrap_or(0);
                    let stream = std::mem::replace(&mut old.stream, new.stream);
                    let was = std::mem::replace(&mut old.file, new.file);
                    if was.starts_with(&self.dir) && was != old.file {
                        let _ = std::fs::remove_file(was);
                    }
                    came.push((k.key.clone(), old.file.clone(), stream, lines));
                }
            }
            if let Some(map) = k.mapping.as_ref().and_then(|rx| rx.try_recv().ok()) {
                k.mapping = None;
                match &map {
                    None => crate::log::note(&format!("video for {}: no sure match with the song, not shown", k.key)),
                    Some(_) => crate::log::note(&format!("video for {}: ready, matched to the song", k.key)),
                }
                if let Some(g) = &k.got {
                    if let Some(m) = &map {
                        sync::keep_match(&k.key, &g.id, m);
                    }
                    self.matched.insert((k.key.clone(), g.id.clone()), map.clone());
                }
                k.map = Some(map);
            }
        }
        for (key, file, was, lines) in came {
            self.sharper(painter, &key, file, was, lines);
        }
    }

    /// A sharper picture come for a video: one that plays goes on playing, and the sharper starts beneath on the
    /// other decoder to fade in with its first picture, so nothing stands still between them.
    fn sharper(
        &mut self,
        painter: &mut Painter,
        key: &str,
        file: PathBuf,
        was: Option<Arc<stream::Stream>>,
        lines: u32,
    ) {
        let front = self.front;
        if self.shown[front].as_deref() != Some(key) || !self.framed[front] {
            crate::log::note(&format!("video for {key}: sharper picture, {lines} lines, before the first was seen"));
            for n in 0..2 {
                if self.shown[n].as_deref() == Some(key) {
                    self.decoders[n].open(Some(file.clone()), key);
                }
            }
            return;
        }
        crate::log::note(&format!(
            "video for {key}: sharper picture, {lines} lines, fades in over the one playing with its first frame"
        ));
        let back = 1 - front;
        self.leaving = was;
        self.decoders[back].open(Some(file), key);
        self.shown[back] = Some(key.to_owned());
        painter.videos[back] = None;
        self.front = back;
        self.framed[back] = false;
        self.opened[back] = Instant::now();
        self.pace[back] = self.pace[front];
        self.since = Some(Instant::now());
    }

    /// The playing song's video is asked for at once, whatever else is coming; the next's once nothing is; any
    /// song after those two is kept when had but never fetched for. With each there, the playing song's is
    /// sharpened.
    fn ask(&mut self, songs: &[Song]) {
        // A video still coming for a song skipped past would hold the others up: it is stopped and forgotten.
        let wanted = |key: &str| songs.iter().take(2).any(|s| s.key == key);
        self.kept.retain(|k| {
            let left = k.coming.is_some() && !wanted(&k.key);
            if left {
                crate::log::note(&format!(
                    "video for {}: stopped while coming, its song neither plays nor is next",
                    k.key
                ));
            }
            !left
        });
        let now = Instant::now();
        let due = |s: &Song| match self.kept.iter().find(|k| k.key == s.key) {
            None => Some(1),
            Some(k) => (k.got.is_none() && k.asks < ASKS && k.again.is_some_and(|t| now >= t)).then_some(k.asks + 1),
        };
        // Only a first ask holds the next song's hunt up: a sharper picture coming for the one playing does not.
        let busy = self.kept.iter().any(|k| k.coming.is_some());
        let playing = songs.first().and_then(|s| Some((s, due(s)?)));
        let next = || songs.get(1).filter(|_| !busy).and_then(|s| Some((s, due(s)?)));
        if let Some((s, asks)) = playing.or_else(next) {
            let beside = beside(Path::new(&s.key));
            let stop = Stop::default();
            let (btx, brx) = channel();
            let ask = Ask {
                id: s.id.clone(),
                artist: s.artist.clone(),
                title: s.title.clone(),
                secs: s.secs,
                dir: self.dir.clone(),
                lines: quick(),
                smooth: false,
                off: stop.0.clone(),
                later: Some(btx),
            };
            let (tx, rx) = channel();
            let fetch = self.fetch.clone();
            let own = beside.is_some() || s.id.is_some();
            // A file beside the song is all there is of it: nothing sharper to ask for.
            let sharp = if beside.is_some() { u32::MAX } else { quick() };
            let how = match (&beside, &s.id) {
                (Some(f), _) => format!("the file beside it, {}", f.display()),
                (None, Some(id)) => format!("YouTube {id}, the song's own"),
                (None, None) => format!("a search for \"{} {}\", matched by its sound", s.artist, s.title),
            };
            let again = if asks > 1 { format!(", ask {asks} of {ASKS}") } else { String::new() };
            crate::log::note(&format!("video for {}: asked from {how}{again}", s.key));
            std::thread::spawn(move || {
                let got = match beside {
                    Some(file) => Some(Got { secs: length(&file), file, ..Got::default() }),
                    None => fetch(&ask),
                };
                let _ = tx.send(got);
            });
            self.kept.retain(|k| k.key != s.key);
            let seen = Some(now);
            let coming = Some(rx);
            let better = Some(brx);
            self.kept.push(Kept {
                key: s.key.clone(),
                own,
                coming,
                better,
                sharp,
                asks,
                seen,
                stop,
                ..Kept::default()
            });
            return;
        }
        let Some(song) = songs.first() else { return };
        let (want, why) = self.want;
        let hot = (self.hot)();
        let held = |k: &Kept| match () {
            _ if k.got.is_none() || k.sharp == u32::MAX || k.sharp >= want => None,
            _ if hot && k.sharp >= SHARP => Some("the phone is hot"),
            _ if busy => Some("another video is being fetched"),
            _ if want <= k.failed && k.again.is_some_and(|t| now < t) => {
                Some("the last ask came to nothing, waiting to ask again")
            }
            _ => None,
        };
        let reason = self.kept.iter().find(|k| k.key == song.key).and_then(held);
        if reason != self.held {
            if let Some(r) = reason {
                crate::log::note(&format!("video for {}: {want} lines wanted, not asked for: {r}", song.key));
            }
            self.held = reason;
        }
        // A sharper picture waits for the first one's first frame: opened in its place it would start over.
        let f = self.front;
        if busy
            || self.shown[f].as_deref() == Some(&song.key)
                && !self.framed[f]
                && self.opened[f].elapsed().as_secs_f64() < FIRST
        {
            return;
        }
        let (want, why) = if hot && want > SHARP { (SHARP, "a hot phone") } else { (want, why) };
        // 60 frames a second only full screen, the phone on its side and not hot: else 30, lighter to decode.
        let smooth = self.smooth.0 && !hot;
        if smooth != self.smoothed {
            let cause = if self.smooth.0 && hot { "the phone is hot" } else { self.smooth.1 };
            crate::log::note(&if smooth {
                format!("videos: 60 frames a second taken where the video offers them: {cause}")
            } else {
                format!("videos: 60 frames a second dropped, 30 again: {cause}")
            });
            self.smoothed = smooth;
            SMOOTH.store(smooth, Ordering::Relaxed);
        }
        let Some(k) = self.kept.iter_mut().find(|k| {
            k.key == song.key
                && (k.sharp < want || k.sharp != u32::MAX && (hot && k.sharp > want || k.smooth != smooth))
                && k.got.is_some()
                && (want > k.failed || k.again.is_none_or(|t| now >= t))
        }) else {
            return;
        };
        let what = if k.sharp > want { "a smaller picture" } else { "a picture" };
        k.smaller = k.sharp > want || k.smooth != smooth;
        k.sharp = want;
        k.smooth = smooth;
        let Some(got) = &k.got else { return };
        let fps = if smooth { 60 } else { 30 };
        crate::log::note(&format!(
            "video for {}: asking for {what} of {want} lines at {fps} frames a second, for {why}",
            k.key
        ));
        let ask = Ask {
            id: Some(got.id.clone()),
            artist: song.artist.clone(),
            title: song.title.clone(),
            secs: song.secs,
            dir: self.dir.clone(),
            lines: want,
            smooth,
            off: k.stop.0.clone(),
            later: None,
        };
        let (tx, rx) = channel();
        let fetch = self.fetch.clone();
        std::thread::spawn(move || {
            let _ = tx.send(fetch(&ask));
        });
        k.sharpening = Some(rx);
    }

    /// Finds each video's map to its song: at once when the sound is the video's own, else by matching their
    /// onsets off the screen's thread once the song is on a deck.
    fn match_up(
        &mut self,
        songs: &[Song],
        clock: impl Fn(&str) -> Option<Clock>,
        onsets: impl Fn(&str) -> Option<Vec<f32>>,
    ) {
        for k in &mut self.kept {
            let Some(got) = &k.got else { continue };
            if k.map.is_some() || k.mapping.is_some() {
                continue;
            }
            if !songs.iter().any(|s| s.key == k.key) {
                continue;
            }
            if got.canvas {
                crate::log::note(&format!("video for {}: ready, a canvas looped as it is, not matched", k.key));
                k.map = Some(Some(Map::same()));
                continue;
            }
            if k.own {
                // Known once the song is on a deck, and its length with it.
                if let Some((.., secs)) = clock(&k.key) {
                    crate::log::note(&format!("video for {}: ready, the song's own sound", k.key));
                    k.map = Some(Some(sync::same_video(secs, got.secs, &got.marked)));
                }
                continue;
            }
            if let Some(map) = self.matched.get(&(k.key.clone(), got.id.clone())) {
                crate::log::note(&format!("video for {}: matched before this session, that match kept", k.key));
                k.map = Some(map.clone());
                continue;
            }
            if let Some(map) = sync::kept_match(&k.key, &got.id) {
                crate::log::note(&format!("video for {}: matched in an earlier launch, shown at once", k.key));
                k.map = Some(Some(map));
                continue;
            }
            // Shown at once from its start while matched off the screen's thread: a sure match moves it there.
            if k.guess.is_none() && !got.canvas && k.canvas_left.is_none() {
                crate::log::note(&format!("video for {}: shown while it is matched", k.key));
                k.guess = Some(Map::same());
            }
            let later = got.onsets_later.as_ref().map(|l| l.get().cloned());
            if matches!(later, Some(None)) {
                continue;
            }
            let Some(video) = got.onsets.clone().or_else(|| later.flatten().flatten()) else {
                crate::log::note(&format!("video for {}: its sound could not be had to match, not shown", k.key));
                k.map = Some(None);
                continue;
            };
            let Some(heard) = onsets(&k.key) else { continue };
            let marked = got.marked.clone();
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(sync::matched(&heard, &video, &marked));
            });
            k.mapping = Some(rx);
        }
    }

    /// The song playing takes the other decoder once its video is there and sure, and fades in over the last;
    /// a song with no sure video sends the last away, so no other song's video plays over it.
    fn show(&mut self, painter: &mut Painter, songs: &[Song]) {
        let Some(now) = songs.first() else { return };
        let swaps = self.kept.iter().any(|k| k.key == now.key && k.swaps());
        if self.shown[self.front].as_deref() == Some(&now.key) && !swaps {
            return;
        }
        if swaps {
            crate::log::note(&format!("video for {}: matched, fades in over its canvas", now.key));
            if let Some(k) = self.kept.iter_mut().find(|k| k.key == now.key) {
                k.canvas_left = None;
            }
        }
        match self.kept.iter().find(|k| k.key == now.key).and_then(Kept::ready) {
            Some((got, _)) => {
                let (file, lap) = (got.file.clone(), got.secs.filter(|_| got.canvas));
                match lap {
                    Some(secs) => crate::log::note(&format!(
                        "canvas for {} - {}: shown, looped every {secs:.1} s, muted, from {}",
                        now.artist,
                        now.title,
                        file.display()
                    )),
                    None => crate::log::note(&format!("video for {}: shown from {}", now.key, file.display())),
                }
                self.front = 1 - self.front;
                self.framed[self.front] = false;
                self.opened[self.front] = Instant::now();
                self.decoders[self.front].open_as(Some(file), &now.key, lap);
                self.shown[self.front] = Some(now.key.clone());
                self.pace[self.front] = (0.0, Instant::now(), 1.0);
                painter.videos[self.front] = None;
                self.since = Some(Instant::now());
            }
            None if self.shown.iter().any(Option::is_some) => {
                for d in &mut self.decoders {
                    d.open(None, "");
                }
                self.shown = [None, None];
                self.leaving = None;
                painter.videos = [None, None];
            }
            None => {}
        }
    }

    /// Tells how much of the song coming in on a mix, kept under `key`, the mixer lets through, 0 to 1; its
    /// video then fades with the crossfader instead of on its own clock. Told each frame; stale after half a second.
    pub fn follow(&mut self, mix: Option<(&str, f32)>) {
        self.mix = mix.map(|(k, v)| (k.to_owned(), v.clamp(0.0, 1.0), Instant::now()));
    }

    /// The mixer's share of the playing song while a mix brings it in, if told lately.
    fn mixed(&self) -> Option<f32> {
        let (key, v, at) = self.mix.as_ref()?;
        let fresh = at.elapsed().as_secs_f32() < 0.5 && self.shown[self.front].as_deref() == Some(key.as_str());
        fresh.then_some(*v)
    }

    /// How far the song playing's video has faded in over the last: with the mixer during a mix, else on a clock.
    pub fn blend(&self) -> f32 {
        if let Some(v) = self.mixed() {
            return v;
        }
        self.since.map_or(1.0, |t| (t.elapsed().as_secs_f32() / BLEND).min(1.0))
    }

    /// The decoders to draw, back to front, each with how much it shows; none while no video is there.
    pub fn layers(&self, painter: &Painter) -> Vec<(usize, f32)> {
        let k = self.blend();
        let k = k * k * (3.0 - 2.0 * k);
        let back = 1 - self.front;
        let mut v = Vec::new();
        if self.shown[back].is_some() && painter.videos[back].is_some() && k < 1.0 {
            v.push((back, 1.0));
        }
        if self.shown[self.front].is_some() && painter.videos[self.front].is_some() {
            v.push((self.front, k));
        }
        v
    }

    /// Both videos during a mix, for the compositor: the decoder coming in, the one going out while it still has a
    /// frame, and how much the mixer lets the incoming through (0 to 1). Allocates nothing.
    pub fn pair(&self, painter: &Painter) -> (Option<usize>, Option<usize>, f32) {
        let has = |i: usize| self.shown[i].is_some() && painter.videos[i].is_some();
        let back = 1 - self.front;
        (has(self.front).then_some(self.front), has(back).then_some(back), self.blend())
    }

    /// The decoders of the last video and the next, as a mix lays them, and how each clip looks.
    pub fn mix_pair(&self) -> ([usize; 2], [vj::Clip; 2]) {
        let back = 1 - self.front;
        ([back, self.front], [self.clips[back], self.clips[self.front]])
    }

    /// Holds the outgoing video on its frame while `on`, as an echo out or a brake leaves the sound.
    pub fn hold_last(&mut self, on: bool) {
        self.freeze = on;
    }

    /// Whether one video is fading in over another, which wants every frame the screen has.
    pub fn fading(&self) -> bool {
        self.shown[self.front].is_some() && self.framed[self.front] && self.blend() < 1.0
    }

    /// Whether a frame of video is being moved on, so the screen should be drawn as fast as frames come.
    pub fn moving(&self) -> bool {
        self.shown.iter().any(Option::is_some) && (self.decoders.iter().any(Decoder::running) || self.blend() < 1.0)
    }
}

/// Where music videos are kept while wanted.
pub fn dir() -> PathBuf {
    crate::store::dir().unwrap_or_else(std::env::temp_dir).join("video_cache")
}

/// A song's YouTube ID when its file is named by one, as songs fetched from there are.
pub fn id_of(path: &Path) -> Option<String> {
    sugar_net::youtube::kept_id(path).map(str::to_owned)
}

/// A video lying beside a song's file under the same name: the song's own, shown with it.
fn beside(song: &Path) -> Option<PathBuf> {
    BESIDE.iter().map(|e| song.with_extension(e)).find(|p| p.is_file() && p != song)
}

/// What the screen and a decoder's thread share.
#[derive(Default)]
struct Shared {
    file: Option<PathBuf>,
    /// The song the file is the video of, under which its black bands are kept.
    key: String,
    /// Bumped with each new file, so the thread drops the one it has.
    round: u64,
    /// Where in the video the song was when last told, when that was, whether it moves, and how fast.
    clock: (f64, Option<Instant>, bool, f64),
    frame: Option<VideoFrame>,
    spare: Option<VideoFrame>,
    running: bool,
    quit: bool,
    /// When the screen last told the time: a page not drawn tells none, and its decoder rests.
    told: Option<Instant>,
    /// The length of a canvas, which plays round and round from its start, and has no black bars to look for.
    lap: Option<f64>,
}

impl Shared {
    fn now(&self) -> f64 {
        let (at, when, moving, pace) = self.clock;
        let at = if moving { at + when.map_or(0.0, |t| t.elapsed().as_secs_f64()) * pace } else { at };
        // Past its end a canvas is wanted from its start again: the decoder goes back as for a jump.
        self.lap.filter(|l| *l > 0.0).map_or(at, |l| at.rem_euclid(l))
    }
}

impl std::fmt::Debug for Shared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shared").field("file", &self.file).finish_non_exhaustive()
    }
}

type Link = Arc<(Mutex<Shared>, Condvar)>;

fn lock(l: &Link) -> std::sync::MutexGuard<'_, Shared> {
    l.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether the thread is to stop (a new file, or the app done with it), and the second of video wanted now.
fn wanted(link: &Link, round: u64) -> (bool, f64) {
    let s = lock(link);
    (s.quit || s.round != round, s.now())
}

/// Set as a decoder hands a picture over, and taken by the screen's loop where the decoder wakes it.
#[cfg(target_os = "android")]
static BROUGHT: AtomicBool = AtomicBool::new(false);

/// Whether a decoder wakes the screen for each picture: on a phone, whose loop sleeps until something does.
/// The picture is then drawn when it is due, not at the next look the page would have taken by itself.
pub const WAKES: bool = cfg!(target_os = "android");

/// The playing song's video is asked at 60 pictures a second: the screen is paced for that many.
static SMOOTH: AtomicBool = AtomicBool::new(false);

/// Whether the video is asked at 60 pictures a second now.
pub fn smooth() -> bool {
    SMOOTH.load(Ordering::Relaxed)
}

/// Whether a video brought a picture since this was last asked.
#[cfg(target_os = "android")]
pub fn brought() -> bool {
    BROUGHT.swap(false, Ordering::Relaxed)
}

/// A frame decoded, handed to the screen in the memory of one it gave back; one that could not be filled is
/// not. Says whether the one handed before was never taken: its memory then serves the next.
/// The log's words for a video's colours, said once a video.
fn colours_told(d: sugar_ui::hdr::Described) -> String {
    if d.is_hdr() {
        let peak = match d.peak {
            0 => "a peak of 1000 nits taken, the video tells none".to_string(),
            n if d.peak_nits() == f32::from(n) => format!("its peak of {n} nits as the video tells"),
            n => format!("a peak of 1000 nits taken, the video's {n} nits not believed"),
        };
        format!("the video is {d}; it is tone mapped to the screen for {peak}")
    } else {
        format!("the video is {d}, shown as it is")
    }
}

fn hand(link: &Link, fill: impl FnOnce(&mut VideoFrame) -> Result<(), String>) -> Result<bool, String> {
    let mut f = lock(link).spare.take().unwrap_or_default();
    let filled = fill(&mut f);
    let mut s = lock(link);
    if let Err(why) = filled {
        s.spare = Some(f);
        return Err(why);
    }
    f.fresh = true;
    let untaken = s.frame.replace(f);
    let missed = untaken.is_some();
    if s.spare.is_none() {
        s.spare = untaken;
    }
    drop(s);
    #[cfg(target_os = "android")]
    {
        BROUGHT.store(true, Ordering::Relaxed);
        if let Some(app) = crate::android::app() {
            app.create_waker().wake();
        }
    }
    Ok(missed)
}

/// Whether a decoder whose picture is at `last` (the frame last shown, or where it last sought) must seek to
/// show `target`: the song jumped back, or got too far ahead to decode up to.
#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "the phones' decoder seeks by it"))]
fn far(target: f64, last: f64) -> bool {
    target < last - JUMP || target > last + CATCH
}

/// Whether a decoder must seek: as [`far`], but while still catching up from the key frame of its last seek
/// (for `catching` seconds) only for a jump back or a stall, else each frame it shows on the way would
/// seek it back to the same key frame, round and round, and the picture never move.
#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "the phones' decoder seeks by it"))]
fn must_seek(target: f64, last: f64, catching: Option<f64>) -> bool {
    match catching {
        Some(secs) => target < last - JUMP || secs > STALL,
        None => far(target, last),
    }
}

/// So long a decoder may catch up from a seek before it gives up and seeks again.
const STALL: f64 = 6.0;

/// So long after a seek the frames up from its key frame are let go unseen, the first shown being the song's own.
const PREROLL: f64 = 0.8;

/// Off the song by more than this, behind or ahead, a decoder seeks rather than drops or holds frames.
const JUMP: f64 = 0.15;
/// So far ahead of its picture the song may get before a decoder seeks instead of decoding up to it.
const CATCH: f64 = 2.0;
/// Frames this late are dropped unseen, as long as one was shown within `STALE`.
const LATE: f64 = 0.04;
const STALE: f64 = 0.2;

/// Whether a frame behind the song is shown all the same, `since` seconds after the last one shown (never, none):
/// a decoder always a little behind would otherwise drop every frame and show none.
#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "the phones' decoder shows by it"))]
fn show_late(since: Option<f64>) -> bool {
    since.is_none_or(|s| s >= STALE)
}

/// What to do with a frame just decoded.
#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "the phones' decoder goes by it"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Take {
    /// Behind the song with one shown lately: let go unseen.
    Drop,
    /// Decoded up from the key frame a seek landed on, short of the song: let go unseen, and not late.
    Preroll,
    /// Behind the song, shown all the same.
    Late,
    /// At the song or ahead of it: shown when the song gets there.
    Due,
}

/// A decoder's place against the song's: the picture it last had, and when (in seconds on its own clock) it
/// last sought and last showed a frame.
#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "the phones' decoder goes by it"))]
#[derive(Debug)]
struct Chase {
    last: f64,
    sought: Option<f64>,
    shown: Option<f64>,
    /// Whether any frame got to the screen since the decoder opened.
    ever: bool,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "the phones' decoder goes by it"))]
impl Chase {
    fn new() -> Self {
        Self { last: f64::NEG_INFINITY, sought: None, shown: None, ever: false }
    }

    /// Whether to seek to `target` now; if so it is taken as done.
    fn seek(&mut self, target: f64, now: f64) -> bool {
        let seek = must_seek(target, self.last, self.sought.map(|t| now - t));
        if seek {
            self.last = target - 0.001;
            self.shown = None;
            self.sought = Some(now);
        }
        seek
    }

    fn frame(&mut self, pts: f64, target: f64, now: f64) -> Take {
        if pts >= target - LATE {
            return Take::Due;
        }
        if self.sought.is_some_and(|t| now - t < PREROLL) {
            self.last = self.last.max(pts);
            // Nothing shown yet: the key frame stands in at once, not a blank for the second it takes to catch up.
            return if self.ever { Take::Preroll } else { Take::Late };
        }
        if show_late(self.shown.map(|t| now - t)) {
            return Take::Late;
        }
        self.last = self.last.max(pts);
        Take::Drop
    }

    /// A frame was let through to the screen (`handed`, when its pixels got there). Only one that had caught
    /// the song up ends the catching up: a late one shown on the way would have it seek straight back.
    fn showed(&mut self, pts: f64, take: Take, handed: bool, now: f64) {
        self.last = pts;
        if take == Take::Due {
            self.sought = None;
        }
        if handed {
            self.shown = Some(now);
            self.ever = true;
        }
    }
}

/// How evenly a decoder's pictures came, told every ten seconds: a video that stutters shows here as pictures far
/// apart, late, or handed and never taken.
#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "the phones' decoder tells by it"))]
struct Lap {
    since: Instant,
    last: Option<Instant>,
    longest: std::time::Duration,
    /// Handed, late and never taken as the lap began.
    from: [u32; 3],
}

#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "the phones' decoder tells by it"))]
impl Lap {
    const EVERY: std::time::Duration = std::time::Duration::from_secs(10);

    fn new(from: [u32; 3]) -> Self {
        Self { since: Instant::now(), last: None, longest: std::time::Duration::ZERO, from }
    }

    fn handed(&mut self, now: Instant) {
        if let Some(t) = self.last.replace(now) {
            self.longest = self.longest.max(now - t);
        }
    }

    /// What the lap saw, once it is over, and a new one begun from `now`'s counts.
    fn due(&mut self, now: [u32; 3]) -> Option<String> {
        let secs = self.since.elapsed();
        if secs < Self::EVERY {
            return None;
        }
        let [handed, late, untaken] = [0, 1, 2].map(|n| now[n] - self.from[n]);
        let told = format!(
            "{handed} pictures handed in {:.1} s, the longest {} ms apart, {late} late, {untaken} not taken by the \
             screen",
            secs.as_secs_f64(),
            self.longest.as_millis()
        );
        *self = Self::new(now);
        Some(told)
    }
}

#[derive(Debug)]
pub struct Decoder {
    link: Link,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        lock(&self.link).quit = true;
        self.link.1.notify_all();
    }
}

impl Decoder {
    pub fn new() -> Self {
        let link: Link = Arc::default();
        let l = link.clone();
        std::thread::spawn(move || run(&l));
        Self { link }
    }

    pub fn open(&mut self, file: Option<PathBuf>, key: &str) {
        self.open_as(file, key, None);
    }

    /// Opens `file` to play round and round, `lap` seconds long, as a canvas does; with none it plays once.
    pub fn open_as(&mut self, file: Option<PathBuf>, key: &str, lap: Option<f64>) {
        let mut s = lock(&self.link);
        s.file = file;
        key.clone_into(&mut s.key);
        s.lap = lap;
        s.round += 1;
        s.frame = None;
        drop(s);
        self.link.1.notify_all();
    }

    /// Where in the video the song is now, whether it moves and how fast.
    pub fn time(&mut self, (at, moving, pace): (f64, bool, f64)) {
        let mut s = lock(&self.link);
        s.told = Some(Instant::now());
        // A canvas loops on while its song is still (paused, or not on a deck), on its own clock from where it is:
        // held at the song's time it would show one picture and hold the decoder on the next for good.
        if s.lap.is_some() && !moving {
            if !s.clock.2 {
                s.clock = (s.now(), Some(Instant::now()), true, 1.0);
            }
            return;
        }
        // Told about the same as it already makes out, it is left to run on its own clock, so it does not stutter.
        // A canvas makes out its time round its lap, so the song's is taken round it too.
        let lapped = s.lap.filter(|l| *l > 0.0).map_or(at, |l| at.rem_euclid(l));
        if (s.now() - lapped).abs() > 0.03 || s.clock.2 != moving || (s.clock.3 - pace).abs() > 1e-3 {
            s.clock = (at, Some(Instant::now()), moving, pace);
        }
    }

    /// The song has left its deck: the picture stays where it is, as while it fades under the next song's.
    pub fn rest(&mut self) {
        let mut s = lock(&self.link);
        s.told = Some(Instant::now());
        // A canvas loops on, as it does for a still song.
        if s.clock.2 && s.lap.is_none() {
            s.clock = (s.now(), Some(Instant::now()), false, s.clock.3);
        }
    }

    pub fn take(&mut self) -> Option<VideoFrame> {
        lock(&self.link).frame.take()
    }

    pub fn spare(&mut self, frame: Option<VideoFrame>) {
        lock(&self.link).spare = frame;
    }

    pub fn running(&self) -> bool {
        let s = lock(&self.link);
        s.running && s.clock.2
    }
}

/// Waits for a file, decodes it, and starts over with each new one.
fn run(link: &Link) {
    loop {
        let (file, key, round) = {
            let mut s = lock(link);
            while !s.quit && s.file.is_none() {
                s = link.1.wait(s).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            if s.quit {
                return;
            }
            (s.file.clone().unwrap_or_default(), s.key.clone(), s.round)
        };
        if let Err(why) = play(link, &file, &key, round) {
            // Given another meanwhile, the last one's end is no news.
            if lock(link).round == round {
                crate::log::note(&format!("video {}: {why}", file.display()));
            }
            // A file that will not play is not tried again until another is given.
            let mut s = lock(link);
            while !s.quit && s.round == round {
                s = link.1.wait(s).unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        }
        lock(link).running = false;
    }
}

/// Whether the screen has told no time for a while, as when the page with the video is not drawn.
#[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "the phones' decoder rests by it"))]
fn unseen(link: &Link) -> bool {
    lock(link).told.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(1))
}

/// Holds a frame due at `pts` until the song gets there; false when the thread is to stop or seek instead.
fn wait_for(link: &Link, round: u64, pts: f64, last: f64) -> bool {
    loop {
        let (stop, now) = wanted(link, round);
        if stop || now < last - JUMP {
            return false;
        }
        if now >= pts - 0.004 {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_secs_f64((pts - now).clamp(0.002, 0.02)));
    }
}

#[cfg(target_os = "android")]
pub use droid::length;
#[cfg(target_os = "android")]
use droid::play;

#[cfg(not(target_os = "android"))]
pub use desk::length;
#[cfg(not(target_os = "android"))]
use desk::play;

/// Whether this device can show videos at all: phones always, computers with FFmpeg to decode them.
pub fn possible() -> bool {
    #[cfg(target_os = "android")]
    return true;
    #[cfg(not(target_os = "android"))]
    desk::found()
}

/// Off a phone the video is decoded by FFmpeg, run beside the app (with the graphics card's help when it
/// offers it), its frames read raw in the phones' own layout; without it the player shows its pictures.
#[cfg(not(target_os = "android"))]
mod desk {
    use std::io::Read;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::OnceLock;
    use std::time::Duration;

    use super::bands::Trim;
    use super::planes::Layout;
    use super::{CATCH, JUMP, LATE, Link, hand, lock, wait_for, wanted};

    pub fn found() -> bool {
        static FOUND: OnceLock<bool> = OnceLock::new();
        *FOUND.get_or_init(|| {
            Command::new("ffmpeg")
                .arg("-version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
    }

    /// A video's width, height, frames a second, length and codec, as FFprobe reads them.
    fn probe(file: &Path) -> Option<(u32, u32, f64, Option<f64>, String)> {
        let out = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=width,height,avg_frame_rate,codec_name",
            ])
            .args(["-show_entries", "format=duration", "-of", "default=noprint_wrappers=1"])
            .arg(file)
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('='));
        let rate = get("avg_frame_rate")?.split_once('/').and_then(|(a, b)| {
            let (a, b) = (a.parse::<f64>().ok()?, b.parse::<f64>().ok()?);
            (a > 0.0 && b > 0.0).then_some(a / b)
        });
        Some((
            get("width")?.parse().ok()?,
            get("height")?.parse().ok()?,
            rate.unwrap_or(30.0),
            get("duration")?.parse().ok(),
            get("codec_name").unwrap_or("").to_owned(),
        ))
    }

    pub fn length(file: &Path) -> Option<f64> {
        probe(file)?.3
    }

    /// The stream's colours and peak as FFprobe tells them from the stream and its first frame (SDR when it says
    /// nothing), and whether its samples have more than 8 bits.
    fn colours(file: &Path) -> (sugar_ui::hdr::Described, bool) {
        let out = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-read_intervals",
                "%+#1",
                "-show_entries",
                "stream=color_primaries,color_transfer,pix_fmt:stream_side_data=max_luminance,max_content:\
                 frame_side_data=max_luminance,max_content",
            ])
            .args(["-of", "default=noprint_wrappers=1"])
            .arg(file)
            .stderr(Stdio::null())
            .output();
        let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("");
        let deep = get("pix_fmt").contains("10") || get("pix_fmt").contains("12");
        (sugar_ui::hdr::Described::from_probe(&text), deep)
    }

    pub fn play(link: &Link, file: &Path, key: &str, round: u64) -> Result<(), String> {
        let mut trim = Trim::new(&file.display().to_string(), key);
        let mut mask = super::mask::Mask::new(&file.display().to_string());
        // A canvas fills its picture: nothing in it is a bar to zoom past.
        let plain = lock(link).lap.is_some();
        let mut was = std::time::Instant::now();
        let (w, h, fps, _, codec) = probe(file).ok_or("not a video FFprobe reads")?;
        let (w, h) = (w & !1, h & !1);
        // The hardware's path only for a codec and size it decodes; else FFmpeg decodes in software.
        let hw = super::hw::hw();
        let on = super::hw::codec_of(&codec).and_then(|c| hw.get(c)).filter(|c| c.fits(w, h)).map(|_| hw.path);
        let accel = on.unwrap_or("none");
        crate::log::note(&format!("decoding video/{codec}, {w}x{h} at {fps:.0} fps, {}", on.unwrap_or("in software")));
        if w < 2 || h < 2 {
            return Err("no picture".into());
        }
        let (described, deep) = colours(file);
        // A 10-bit stream comes as P010, its 10 bits kept for the screen's HDR maths, else as 8-bit NV12.
        let (sample, pix) = if deep { (2, "p010le") } else { (1, "nv12") };
        let size = (w * h + w * h / 2) as usize * sample;
        let mut raw = vec![0u8; size];
        let layout = Layout::guessed_in(w, h, w as usize * sample, h as usize, true, sample);
        crate::log::note(&format!("video {}: {}", file.display(), super::colours_told(described)));
        #[cfg(windows)]
        if on.is_some() && !deep && sugar_ui::takes_hardware_frames() {
            match super::mf::play(link, (file, round, &codec), (w, h), described, deep) {
                Ok(()) => return Ok(()),
                Err(why) => crate::log::note(&format!("video: not zero-copy, FFmpeg decodes it: {why}")),
            }
        }
        #[cfg(target_os = "macos")]
        if on.is_some() && sugar_ui::takes_hardware_frames() {
            match super::avf::play(link, (file, round, &codec), (w, h), described, deep) {
                Ok(()) => return Ok(()),
                Err(why) => crate::log::note(&format!("video: not zero-copy, FFmpeg decodes it: {why}")),
            }
        }
        lock(link).running = true;
        let mut last = f64::NEG_INFINITY;
        loop {
            let (stop, target) = wanted(link, round);
            if stop {
                return Ok(());
            }
            let start = target.max(0.0);
            trim.sought();
            mask.sought();
            let mut child = Command::new("ffmpeg")
                .args(["-v", "error", "-hwaccel", accel, "-ss", &format!("{start:.3}"), "-i"])
                .arg(file)
                .args(["-an", "-sn", "-vf", &format!("scale={w}:{h}"), "-pix_fmt", pix, "-f", "rawvideo", "-"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
            let mut out = child.stdout.take().ok_or("no output")?;
            let mut n = 0u64;
            loop {
                if out.read_exact(&mut raw).is_err() {
                    // Past its end: the last frame stays until the song jumps back or the thread is let go.
                    let held = if last.is_finite() { last } else { start };
                    while let (false, now) = wanted(link, round) {
                        if now < held - JUMP {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(30));
                    }
                    break;
                }
                let pts = start + n as f64 / fps;
                n += 1;
                let (stop, now) = wanted(link, round);
                if stop || now < last - JUMP || now > pts + CATCH {
                    break;
                }
                if pts < now - LATE {
                    last = pts;
                    continue;
                }
                if !wait_for(link, round, pts, last) {
                    break;
                }
                last = pts;
                hand(link, |f| {
                    let l = if sample == 1 && !plain { trim.laid(layout, &raw, false) } else { layout };
                    let ms = was.elapsed().as_secs_f32() * 1000.0;
                    was = std::time::Instant::now();
                    mask.doubt(trim.whole());
                    f.bars = if sample == 1 && !plain { mask.look(&raw, &l, 16, ms) } else { [0.0; 4] };
                    l.fill(&raw, f)?;
                    f.colours = described;
                    Ok(())
                })?;
            }
            let _ = child.kill();
            let _ = child.wait();
            last = f64::NEG_INFINITY;
        }
    }
}

#[cfg(target_os = "android")]
#[allow(unsafe_code, reason = "the phone's media extractor is a C API; each pointer is owned and freed once")]
mod droid {
    use std::ffi::c_void;
    use std::path::Path;
    use std::ptr::NonNull;
    use std::sync::Arc;
    use std::time::Duration;

    use ndk::hardware_buffer::HardwareBufferUsage;
    use ndk::media::image_reader::{AcquireResult, Image, ImageFormat, ImageReader};
    use ndk::media::media_codec::{
        DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection,
    };
    use ndk::media::media_format::MediaFormat;

    use super::bands::Trim;
    use super::planes::Layout;
    use super::stream::Reader;
    use super::ts::Reel;
    use super::{Chase, Lap, Link, Take, colours_told, hand, lock, unseen, wait_for, wanted};
    use std::time::Instant;
    use sugar_ui::hdr::Described;

    /// Buffers the decoder shows its frames in, kept for the GPU to read in place.
    struct Shown {
        reader: ImageReader,
        window: ndk::native_window::NativeWindow,
    }

    /// A frame the decoder showed: its buffer goes back to it once this is dropped.
    struct Picture(Image);

    // SAFETY: an AImage may be read and deleted from any thread.
    unsafe impl Send for Picture {}
    // SAFETY: as above: it is only read once shared.
    unsafe impl Sync for Picture {}

    impl Shown {
        /// Buffers the decoder cycles: one shown, one on its way, the rest for the decoder.
        const BUFFERS: i32 = 5;

        fn new(w: i32, h: i32) -> Result<Self, String> {
            let usage = HardwareBufferUsage::GPU_SAMPLED_IMAGE;
            let reader = ImageReader::new_with_usage(w, h, ImageFormat::PRIVATE, usage, Self::BUFFERS)
                .map_err(|e| format!("no reader of frames for the GPU: {e}"))?;
            let window = reader.window().map_err(|e| e.to_string())?;
            Ok(Self { reader, window })
        }

        /// The frame last shown, once the decoder has drawn it: the reader waits on its fence.
        fn next(&self) -> Result<Arc<Picture>, String> {
            for _ in 0..40 {
                match self.reader.acquire_latest_image().map_err(|e| e.to_string())? {
                    AcquireResult::Image(i) => return Ok(Arc::new(Picture(i))),
                    _ => std::thread::sleep(Duration::from_millis(1)),
                }
            }
            Err("the decoder showed no frame".into())
        }
    }

    impl Picture {
        /// Makes `f` this picture, cut to its crop, left in its buffer for the GPU: never locked for the CPU,
        /// since a decoder's surface buffers (private, often compressed) refuse a CPU lock.
        fn fill(self: &Arc<Self>, f: &mut sugar_ui::VideoFrame) -> Result<(), String> {
            let e = |e: ndk::media_error::MediaError| e.to_string();
            let c = self.0.crop_rect().map_err(e)?;
            let buffer = self.0.hardware_buffer().map_err(e)?;
            let d = buffer.describe();
            let ptr = NonNull::new(buffer.as_ptr().cast()).ok_or("no buffer")?;
            let origin = (c.left.max(0) as u32, c.top.max(0) as u32);
            (f.width, f.height, f.sample, f.low) = ((c.right - c.left) as u32, (c.bottom - c.top) as u32, 1, false);
            f.luma.clear();
            f.chroma.clear();
            f.hardware = Some(sugar_ui::HardwareFrame {
                buffer: ptr,
                key: 0,
                deep: false,
                size: (d.width, d.height),
                origin,
                hold: self.clone(),
                look: None,
            });
            Ok(())
        }
    }

    /// The track of video in a file, read sample by sample; a streamed one through the reader it keeps.
    struct Extractor(NonNull<ndk_sys::AMediaExtractor>, Held);

    /// What an extractor reads from, kept for as long as it lives.
    enum Held {
        File(#[allow(dead_code, reason = "kept open for the extractor")] std::fs::File),
        Stream(NonNull<ndk_sys::AMediaDataSource>, *mut Reader),
        None,
    }

    impl Drop for Extractor {
        fn drop(&mut self) {
            // SAFETY: made by AMediaExtractor_new and deleted once, here, before the source it reads from.
            unsafe { ndk_sys::AMediaExtractor_delete(self.0.as_ptr()) };
            if let Held::Stream(src, reader) = std::mem::replace(&mut self.1, Held::None) {
                // SAFETY: the extractor that read them is gone; each was made in `open` and is freed once, here.
                unsafe {
                    ndk_sys::AMediaDataSource_delete(src.as_ptr());
                    drop(Box::from_raw(reader));
                }
            }
        }
    }

    unsafe extern "C" fn read_at(me: *mut c_void, at: i64, buf: *mut c_void, size: usize) -> isize {
        if at < 0 || buf.is_null() {
            return -1;
        }
        // SAFETY: `me` is the reader the extractor was given, alive until it is deleted; `buf` holds `size` bytes.
        let (r, buf) = unsafe { (&*me.cast::<Reader>(), std::slice::from_raw_parts_mut(buf.cast::<u8>(), size)) };
        r.read_at(at as u64, buf)
    }

    unsafe extern "C" fn get_size(me: *mut c_void) -> isize {
        // SAFETY: as in `read_at`.
        unsafe { &*me.cast::<Reader>() }.size() as isize
    }

    unsafe extern "C" fn close(_: *mut c_void) {}

    impl Extractor {
        fn open(file: &Path) -> Result<(Self, MediaFormat, String), String> {
            use std::os::fd::AsRawFd;
            // SAFETY: a new extractor, owned by the value returned.
            let ptr = NonNull::new(unsafe { ndk_sys::AMediaExtractor_new() }).ok_or("no extractor")?;
            let place = file.to_string_lossy();
            let (x, ok) = if place.starts_with("http://") {
                // Streamed: the phone's extractor reads no links of its own, so it is handed the stream's bytes.
                let mut x = Self(ptr, Held::None);
                let reader = super::stream::reader(&place).ok_or("stream gone")?;
                crate::log::note(&format!("video {place}: read directly, {} bytes", reader.size()));
                // SAFETY: a new source, owned by the extractor value.
                let src = NonNull::new(unsafe { ndk_sys::AMediaDataSource_new() }).ok_or("no data source")?;
                let reader = Box::into_raw(Box::new(reader));
                x.1 = Held::Stream(src, reader);
                // SAFETY: the source and reader live until the extractor is deleted, in `drop`.
                unsafe {
                    ndk_sys::AMediaDataSource_setUserdata(src.as_ptr(), reader.cast());
                    ndk_sys::AMediaDataSource_setReadAt(src.as_ptr(), Some(read_at));
                    ndk_sys::AMediaDataSource_setGetSize(src.as_ptr(), Some(get_size));
                    ndk_sys::AMediaDataSource_setClose(src.as_ptr(), Some(close));
                }
                // SAFETY: both valid, the source outliving the extractor.
                (x, unsafe { ndk_sys::AMediaExtractor_setDataSourceCustom(ptr.as_ptr(), src.as_ptr()) })
            } else {
                let f = std::fs::File::open(file).map_err(|e| e.to_string())?;
                let len = f.metadata().map_err(|e| e.to_string())?.len();
                let fd = f.as_raw_fd();
                let x = Self(ptr, Held::File(f));
                // SAFETY: the file is open for as long as the extractor, which keeps it.
                (x, unsafe { ndk_sys::AMediaExtractor_setDataSourceFd(ptr.as_ptr(), fd, 0, len as i64) })
            };
            if ok.0 != 0 {
                return Err(format!("not readable ({})", ok.0));
            }
            // SAFETY: the extractor is valid; each format asked for is ours to delete, which MediaFormat does.
            let count = unsafe { ndk_sys::AMediaExtractor_getTrackCount(ptr.as_ptr()) };
            for t in 0..count {
                let fmt = NonNull::new(unsafe { ndk_sys::AMediaExtractor_getTrackFormat(ptr.as_ptr(), t) });
                let Some(fmt) = fmt else { continue };
                // SAFETY: a format just made for us.
                let mut fmt = unsafe { MediaFormat::from_ptr(fmt) };
                if let Some(mime) = fmt.str("mime").filter(|m| m.starts_with("video/")).map(str::to_owned) {
                    // SAFETY: a track the extractor has.
                    unsafe { ndk_sys::AMediaExtractor_selectTrack(ptr.as_ptr(), t) };
                    return Ok((x, fmt, mime));
                }
            }
            Err("no video in it".into())
        }

        fn seek(&self, secs: f64) {
            // SAFETY: the extractor is valid.
            unsafe {
                ndk_sys::AMediaExtractor_seekTo(
                    self.0.as_ptr(),
                    (secs.max(0.0) * 1e6) as i64,
                    ndk_sys::SeekMode::AMEDIAEXTRACTOR_SEEK_PREVIOUS_SYNC,
                );
            }
        }
    }

    /// The stream at `file` that comes as a list of pieces of its own, when it is one.
    fn listed(file: &Path) -> Option<(super::stream::Cut, Reader)> {
        let place = file.to_string_lossy();
        let reader = place.starts_with("http://").then(|| super::stream::reader(&place)).flatten()?;
        Some((reader.cut()?, reader))
    }

    /// Where a decoder's frames come from: a file's track of video, or a streamed video's pieces.
    enum Samples {
        Track(Extractor),
        Pieces(Reel),
    }

    impl Samples {
        /// Opens `file` at `at` seconds: its frames, what its decoder is set up by, and its kind.
        fn open(file: &Path, at: f64) -> Result<(Self, MediaFormat, String), String> {
            let Some((cut, reader)) = listed(file) else {
                let (x, format, mime) = Extractor::open(file)?;
                return Ok((Self::Track(x), format, mime));
            };
            let name = file.display();
            let (w, h, count) = (cut.width, cut.height, cut.secs.len());
            crate::log::note(&format!("video {name}: read directly, {count} pieces of {w}x{h}, from {at:.2} s"));
            let began = Instant::now();
            let mut reel = Reel::new(&cut.secs, move |n| reader.piece(n as u64));
            reel.seek(at);
            let blank = |why: String| format!("{NO_PICTURE}{why}");
            let first = reel.peek().map_err(blank)?.map(|f| (f.pts, f.key));
            let (sizes, how) = reel.setup().map_err(blank)?;
            let ms = began.elapsed().as_millis();
            let (pts, key) = first.ok_or_else(|| blank(format!("no frame past {at:.2} s; {}", reel.told)))?;
            let key = if key { "one to start at" } else { "not one to start at" };
            crate::log::note(&format!("video {name}: first frame at {pts:.2} s, {key}, in {ms} ms; {}", reel.told));
            let mime = "video/avc";
            let mut format = MediaFormat::new();
            format.set_str("mime", mime);
            format.set_i32("width", w as i32);
            format.set_i32("height", h as i32);
            format.set_buffer("csd-0", &sizes);
            format.set_buffer("csd-1", &how);
            Ok((Self::Pieces(reel), format, mime.to_owned()))
        }

        fn seek(&mut self, secs: f64) {
            match self {
                Self::Track(x) => x.seek(secs),
                Self::Pieces(reel) => reel.seek(secs),
            }
        }

        /// What the last piece read held, for the log.
        fn told(&self) -> &str {
            match self {
                Self::Track(_) => "a file",
                Self::Pieces(reel) => &reel.told,
            }
        }

        /// Writes the next frame into `room`: its size and when it is shown, in microseconds; none at the end.
        fn read(&mut self, room: &mut [std::mem::MaybeUninit<u8>]) -> Result<Option<(usize, i64)>, String> {
            match self {
                Self::Track(x) => {
                    // SAFETY: the extractor is valid, and writes at most `room.len()` bytes into it.
                    let (size, pts) = unsafe {
                        let p = x.0.as_ptr();
                        let size = ndk_sys::AMediaExtractor_readSampleData(p, room.as_mut_ptr().cast(), room.len());
                        let pts = ndk_sys::AMediaExtractor_getSampleTime(p);
                        ndk_sys::AMediaExtractor_advance(p);
                        (size, pts)
                    };
                    Ok((size >= 0).then_some((size as usize, pts)))
                }
                Self::Pieces(reel) => {
                    let Some(f) = reel.take()? else { return Ok(None) };
                    if f.bytes.len() > room.len() {
                        return Err(format!("a frame of {} bytes, more than the decoder takes", f.bytes.len()));
                    }
                    for (to, from) in room.iter_mut().zip(&f.bytes) {
                        to.write(*from);
                    }
                    Ok(Some((f.bytes.len(), (f.pts * 1e6) as i64)))
                }
            }
        }
    }

    /// How long the video in a file runs.
    pub fn length(file: &Path) -> Option<f64> {
        if let Some((cut, _)) = listed(file) {
            return Some(cut.secs.iter().sum());
        }
        let (_, format, _) = Extractor::open(file).ok()?;
        format.i64("durationUs").map(|us| us as f64 / 1e6)
    }

    /// Errors that say a stream gave no picture, so another of the same video is tried.
    const NO_PICTURE: &str = "no picture: ";
    /// Frames given to a decoder with none out, and seconds, before its stream is taken to have no picture.
    const BLIND: u32 = 96;
    const BLIND_SECS: f64 = 6.0;

    /// Set once the decoder's buffers could not be read in place: plain buffers from then on.
    static IN_PLACE_BROKEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// Frames refused in a row, none shown yet, before reading in place is given up.
    const IN_PLACE_TRIES: u32 = 3;
    const IN_PLACE_FAILED: &str = "the GPU could not read the decoder's frames in place";
    /// The error of a decoder the system took back for another: opened again, at most twice.
    const RECLAIMED: &str = "the system took the decoder back";

    /// Plays `file`, falling back on the video's other pictures, best first, while one gives no picture.
    pub fn play(link: &Link, file: &Path, key: &str, round: u64) -> Result<(), String> {
        let mut tried = 1;
        let mut reopened = 0;
        let mut trim = Trim::new(&file.display().to_string(), key);
        loop {
            let why = match play_one(link, file, round, &mut trim) {
                Err(why) if why.starts_with(NO_PICTURE) => why,
                Err(why) if why.starts_with(RECLAIMED) && reopened < 2 => {
                    reopened += 1;
                    crate::log::note(&format!("video {}: {why}; its decoder opened again", file.display()));
                    continue;
                }
                // The flag is set, so the next try fills plain buffers: no loop.
                Err(why) if why.starts_with(IN_PLACE_FAILED) => {
                    crate::log::note(&format!("video {}: {why}; played again from plain buffers", file.display()));
                    continue;
                }
                done => return done,
            };
            let name = file.display();
            let next = listed(file).ok_or_else(|| "the stream is gone".to_owned()).and_then(|(_, r)| r.fall_back());
            match next {
                Ok(c) if tried < 3 => {
                    tried += 1;
                    let (w, h) = (c.width, c.height);
                    crate::log::note(&format!("video {name}: {why}; falling back on its picture of {w}x{h}"));
                }
                Ok(_) => return Err(format!("{why}; {tried} pictures of it tried, given up")),
                Err(e) => return Err(format!("{why}; no other picture of it: {e}")),
            }
        }
    }

    fn play_one(link: &Link, file: &Path, round: u64, trim: &mut Trim) -> Result<(), String> {
        let (mut x, format, mime) = Samples::open(file, wanted(link, round).1)?;
        let (w, h) = (format.i32("width").unwrap_or(1280), format.i32("height").unwrap_or(720));
        // A decoder that will not open drops its codec for the run, and the next picture is tried.
        let undecodable = |why: String| {
            if let Some(c) = sugar_net::youtube::VideoCodec::of(&mime) {
                sugar_net::youtube::drop_video_codec(c);
            }
            format!("{NO_PICTURE}{mime} would not decode ({why}), its codec left out this run")
        };
        let codec = MediaCodec::from_decoder_type(&mime).ok_or_else(|| undecodable("no decoder".into()))?;
        crate::log::note(&format!("video {}: decoding {mime}, {w}x{h}", file.display()));
        // SDR video goes to buffers the GPU reads in place, when it can; else no surface: phones' decoders draw
        // frames there packed in ways only their screens read, and hand them plain when left to fill buffers.
        static MARK_READ: std::sync::Once = std::sync::Once::new();
        MARK_READ.call_once(|| {
            let left = crate::store::dir().is_some_and(|d| sugar_ui::mark_in_place_at(d.join("in-place-drawing")));
            if left {
                IN_PLACE_BROKEN.store(true, std::sync::atomic::Ordering::Relaxed);
                crate::log::note(
                    "the last run ended while drawing a video in place: videos read from plain buffers this run",
                );
            }
        });
        let in_place = !IN_PLACE_BROKEN.load(std::sync::atomic::Ordering::Relaxed);
        let reader = (in_place && sugar_ui::takes_hardware_frames() && !described(&format).is_hdr())
            .then(|| Shown::new(w, h))
            .and_then(|r| r.map_err(|why| crate::log::note(&format!("video {}: {why}", file.display()))).ok());
        let surface = reader.as_ref().map(|r| r.window.clone());
        codec
            .configure(&format, surface.as_ref(), MediaCodecDirection::Decoder)
            .map_err(|e| undecodable(e.to_string()))?;
        codec.start().map_err(|e| undecodable(e.to_string()))?;
        lock(link).running = true;
        let mut chase = Chase::new();
        let mut mask = super::mask::Mask::new(&file.display().to_string());
        // A canvas fills its picture: nothing in it is a bar to zoom past.
        let plain = lock(link).lap.is_some();
        let mut was = std::time::Instant::now();
        // Pictures read in place are looked at for bars by the GPU; a canvas's are not looked at.
        let mut inplace = (reader.is_some() && !plain).then(|| super::inplace::InPlace::new(trim, Instant::now()));
        let mut ended = false;
        let mut n = Counts::default();
        let begun = std::time::Instant::now();
        let mut told = false;
        let mut laid: Option<(usize, Layout)> = None;
        let mut full = codec.output_format().i32("color-range") == Some(FULL_RANGE);
        let mut colours = described(&codec.output_format());
        let mut said: Option<Described> = None;
        let name = file.display().to_string();
        let mut resting: Option<Instant> = None;
        let mut lap = Lap::new(n.lap());
        loop {
            let (stop, target) = wanted(link, round);
            if stop {
                break;
            }
            // Nothing drawn: no frame is decoded for it, to spare the phone, and its place is kept.
            if unseen(link) {
                if resting.is_none() {
                    crate::log::note(&format!("video {name}: rests, the screen does not draw it"));
                    resting = Some(Instant::now());
                }
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            if let Some(t) = resting.take() {
                crate::log::note(&format!("video {name}: drawn again after {:.1} s", t.elapsed().as_secs_f64()));
                lap = Lap::new(n.lap());
            }
            if let Some(told) = lap.due(n.lap()) {
                crate::log::note(&format!("video {name}: {told}"));
            }
            let secs = begun.elapsed().as_secs_f64();
            if n.decoded == 0 && n.queued >= BLIND && secs > BLIND_SECS {
                let _ = codec.stop();
                let told = x.told();
                return Err(format!(
                    "{NO_PICTURE}the decoder gave none for {} frames in {secs:.1} s; {told}",
                    n.queued
                ));
            }
            if !told && begun.elapsed() > Duration::from_secs(1) {
                told = true;
                let last = chase.last;
                crate::log::note(&format!("video {name}: after 1 s {n}, at {target:.2} s, picture at {last:.2} s"));
            }
            // Far from the deck, behind or ahead: back to the key frame before it, and on from there.
            if chase.seek(target, begun.elapsed().as_secs_f64()) {
                x.seek(target);
                trim.sought();
                mask.sought();
                if n.queued > 0 {
                    codec.flush().map_err(|e| e.to_string())?;
                }
                ended = false;
                n.seeks += 1;
            }
            while !ended {
                match codec.dequeue_input_buffer(Duration::ZERO) {
                    Ok(DequeuedInputBufferResult::Buffer(mut b)) => match x.read(b.buffer_mut())? {
                        Some((size, pts)) => {
                            codec.queue_input_buffer(b, 0, size, pts.max(0) as u64, 0).map_err(|e| e.to_string())?;
                            n.queued += 1;
                        }
                        None => {
                            ended = true;
                            let flag = ndk_sys::AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM;
                            codec.queue_input_buffer(b, 0, 0, 0, flag).map_err(|e| e.to_string())?;
                        }
                    },
                    Ok(DequeuedInputBufferResult::TryAgainLater) | Err(_) => break,
                }
            }
            match codec.dequeue_output_buffer(Duration::from_millis(8)) {
                Ok(DequeuedOutputBufferInfoResult::Buffer(b)) => {
                    let (at, size) = (b.info().offset().max(0) as usize, b.info().size().max(0) as usize);
                    let mut kept = None;
                    if size == 0 {
                        // The end's own empty buffer, or one flushed away.
                        codec.release_output_buffer(b, false).map_err(|e| e.to_string())?;
                        continue;
                    }
                    n.decoded += 1;
                    let pts = b.info().presentation_time_us() as f64 / 1e6;
                    let take = chase.frame(pts, wanted(link, round).1, begun.elapsed().as_secs_f64());
                    n.late += u32::from(matches!(take, Take::Drop | Take::Late));
                    n.preroll += u32::from(take == Take::Preroll);
                    // Ahead: held until the song gets there, while still listening for a new file or a jump.
                    let held = take == Take::Due && !wait_for(link, round, pts, chase.last);
                    n.unwaited += u32::from(held);
                    if matches!(take, Take::Drop | Take::Preroll) || held {
                        codec.release_output_buffer(b, false).map_err(|e| e.to_string())?;
                        continue;
                    }
                    if said != Some(colours) {
                        said = Some(colours);
                        crate::log::note(&format!("video {name}: {}", colours_told(colours)));
                    }
                    // Shown on the reader's surface, the decoder's buffer is read from there.
                    let image = match &reader {
                        Some(r) => {
                            codec.release_output_buffer(b, true).map_err(|e| e.to_string())?;
                            Some(r.next())
                        }
                        None => {
                            kept = Some(b);
                            None
                        }
                    };
                    let read = match image {
                        Some(image) => image.and_then(|image| {
                            hand(link, |f| {
                                f.bars = [0.0; 4];
                                image.fill(f)?;
                                f.colours = colours;
                                if let (Some(h), Some(p)) = (f.hardware.as_mut(), inplace.as_mut()) {
                                    let at = (Instant::now(), unseen(link));
                                    let whole = [h.origin.0, h.origin.1, f.width, f.height];
                                    let (r, bars, look) = p.frame((&mut *trim, &mut mask), whole, full, at);
                                    (h.origin, f.width, f.height, f.bars, h.look) =
                                        ((r[0], r[1]), r[2], r[3], bars, Some(look));
                                }
                                Ok(())
                            })
                        }),
                        None => kept.as_ref().ok_or("no buffer kept".to_owned()).and_then(|b| {
                            // Asking the codec for formats makes and frees them; the layout holds till the output changes.
                            // A frame of another size is laid out anew: some decoders change their stride
                            // between frames (1152, then 1080) without telling the output changed first.
                            let l = match laid {
                                Some((was, l)) if was == size => l,
                                _ => laid_out(&b.format(), &codec)?,
                            };
                            let raw = b.buffer().get(at..at + size).ok_or("a frame past its buffer")?;
                            if laid != Some((size, l)) {
                                laid = Some((size, l));
                                crate::log::note(&format!("video {name}: frames of {size} bytes laid out as {l}"));
                            }
                            hand(link, |f| {
                                let l = if plain { l } else { trim.laid(l, raw, full) };
                                let ms = was.elapsed().as_secs_f32() * 1000.0;
                                was = std::time::Instant::now();
                                mask.doubt(trim.whole());
                                f.bars =
                                    if plain { [0.0; 4] } else { mask.look(raw, &l, if full { 0 } else { 16 }, ms) };
                                l.fill(raw, f)?;
                                f.hardware = None;
                                f.colours = colours;
                                Ok(())
                            })
                        }),
                    };
                    let handed = match read {
                        Ok(missed) => {
                            n.untaken += u32::from(missed);
                            true
                        }
                        Err(why) => {
                            if n.unread == 0 {
                                crate::log::note(&format!("video {name}: a frame's pixels could not be read: {why}"));
                            }
                            n.unread += 1;
                            // Refused before any frame was shown, reading in place is given up for the run (a
                            // reclaim included); a codec reclaimed mid-play is opened anew, in place kept.
                            let first = reader.is_some() && n.handed == 0;
                            if why.contains("Reclaimed") && !first {
                                return Err(format!("{RECLAIMED}: {why}"));
                            }
                            if first && (why.contains("Reclaimed") || n.unread >= IN_PLACE_TRIES) {
                                IN_PLACE_BROKEN.store(true, std::sync::atomic::Ordering::Relaxed);
                                return Err(format!("{IN_PLACE_FAILED}: {why}"));
                            }
                            false
                        }
                    };
                    if let Some(b) = kept.take() {
                        codec.release_output_buffer(b, false).map_err(|e| e.to_string())?;
                    }
                    chase.showed(pts, take, handed, begun.elapsed().as_secs_f64());
                    n.handed += u32::from(handed);
                    if handed {
                        lap.handed(Instant::now());
                    }
                    if handed && n.handed == 1 {
                        let ms = begun.elapsed().as_millis();
                        crate::log::note(&format!("video {name}: first frame handed in {ms} ms, at {pts:.2} s, {n}"));
                    }
                }
                Ok(DequeuedOutputBufferInfoResult::OutputFormatChanged) => {
                    laid = None;
                    full = codec.output_format().i32("color-range") == Some(FULL_RANGE);
                    colours = described(&codec.output_format());
                    crate::log::note(&format!("video {name}: decoder output now {}", codec.output_format()));
                }
                Ok(_) => {}
                Err(e) => return Err(e.to_string()),
            }
            if ended && chase.last > 0.0 && wanted(link, round).1 > chase.last + 0.5 {
                // Past the end: the last frame stays until the deck jumps back.
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        let secs = begun.elapsed().as_secs_f64();
        let how = if n.handed == 0 { "closed without a frame" } else { "closed" };
        crate::log::note(&format!("video {name}: {how} after {secs:.1} s, {n}"));
        let _ = codec.stop();
        Ok(())
    }

    /// The kinds of frame read when a phone does not say where a frame's pixels lie: the two colours in planes
    /// of their own, or sample by sample in one.
    const APART: [i32; 2] = [19, 20];
    const JOINED: [i32; 2] = [21, 39];
    /// 10-bit frames, each sample high in a 16-bit word, the two colours side by side (HDR video).
    const P010: i32 = 54;
    /// The decoder's word for frames whose black is 0, not 16.
    const FULL_RANGE: i32 = 1;

    /// The stream's colours as the decoder's output format tells them.
    fn described(f: &MediaFormat) -> Described {
        let d = Described::from_media_format(f.i32("color-standard"), f.i32("color-transfer"));
        let peak = f.buffer("hdr-static-info").map_or(0, sugar_ui::hdr::static_info_peak);
        Described { peak, ..d }
    }

    /// Where the pixels lie in a decoded frame: as told with the frame itself, else made out from what the
    /// decoder says of all its frames, cut to the picture in them.
    fn laid_out(frame: &MediaFormat, codec: &MediaCodec) -> Result<Layout, String> {
        if let Some(told) = frame.buffer("image-data") {
            return Layout::told(told);
        }
        let all = codec.output_format();
        let f = if frame.i32("stride").is_some() { frame } else { &all };
        let size = |k: &str| f.i32(k).filter(|&v| v > 0).map(|v| v as usize);
        let (w, h) = (size("width").ok_or("no width told")?, size("height").ok_or("no height told")?);
        let kind = f.i32("color-format").ok_or("no kind of frame told")?;
        let joined = JOINED.contains(&kind) || kind == P010;
        if !joined && !APART.contains(&kind) {
            return Err(format!("frames of kind {kind}, which is not read"));
        }
        let sample = if kind == P010 { 2 } else { 1 };
        let (stride, slice) = (size("stride").unwrap_or(w * sample), size("slice-height").unwrap_or(h));
        let whole = Layout::guessed_in(w as u32, h as u32, stride, slice, joined, sample);
        Ok(match f.rect("crop") {
            Some((left, top, right, bottom)) if left >= 0 && top >= 0 && right >= left && bottom >= top => {
                whole.cut(left as u32, top as u32, (right - left + 1) as u32, (bottom - top + 1) as u32)
            }
            _ => whole,
        })
    }

    /// What a decoder did, for the log to pin where frames stop.
    #[derive(Default)]
    struct Counts {
        queued: u32,
        decoded: u32,
        late: u32,
        /// Frames decoded up from a seek's key frame and let go unseen.
        preroll: u32,
        seeks: u32,
        handed: u32,
        /// Frames whose pixels could not be got at.
        unread: u32,
        /// Frames let go unshown while held for the song: it jumped, or the file changed.
        unwaited: u32,
        /// Frames handed that the screen never took before the next came.
        untaken: u32,
    }

    impl Counts {
        fn lap(&self) -> [u32; 3] {
            [self.handed, self.late, self.untaken]
        }
    }

    impl std::fmt::Display for Counts {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            let Self { queued, decoded, late, preroll, seeks, handed, unread, unwaited, untaken } = self;
            write!(
                f,
                "{queued} in, {decoded} out, {late} late, {preroll} up from a key frame unseen, {seeks} seeks, {handed} handed, {unread} unreadable, \
                 {unwaited} let go, {untaken} not taken by the screen"
            )
        }
    }
}

#[cfg(test)]
impl Videos {
    /// A video had, matched and showing for the song kept under `key`, its picture with `painter`: as the screen
    /// sees it once one plays, fetched from nowhere and decoded by no one.
    pub fn showing(painter: &mut Painter, key: &str) -> Self {
        let mut v = Self::new(std::env::temp_dir().join("djsugar-no-videos"), Arc::new(|_| None));
        let got = Got { file: PathBuf::from("/none.mp4"), ..Got::default() };
        let map = Some(Some(Map::same()));
        v.kept.push(Kept { key: key.into(), got: Some(got), own: true, sharp: u32::MAX, map, ..Kept::default() });
        v.shown[0] = Some(key.into());
        v.framed[0] = true;
        painter.videos[0] = Some(VideoFrame { width: 1280, height: 720, ..VideoFrame::default() });
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_colours_line_tells_the_peak_once_a_video() {
        use sugar_ui::hdr::{Described, Transfer};
        let pq = |peak| colours_told(Described { wide: true, transfer: Transfer::Pq, peak });
        assert!(pq(1600).contains("peak of 1600 nits as the video tells"), "{}", pq(1600));
        assert!(pq(0).contains("peak of 1000 nits taken, the video tells none"), "{}", pq(0));
        assert!(pq(20).contains("peak of 1000 nits taken, the video's 20 nits not believed"), "{}", pq(20));
        let sdr = colours_told(Described::default());
        assert!(!sdr.contains("peak"), "{sdr}");
    }

    #[test]
    fn a_lap_tells_how_evenly_pictures_came() {
        let mut lap = Lap::new([10, 2, 1]);
        let t = Instant::now();
        lap.handed(t);
        lap.handed(t + std::time::Duration::from_millis(33));
        lap.handed(t + std::time::Duration::from_millis(133));
        assert_eq!(lap.due([13, 3, 1]), None, "not before its ten seconds are over");
        lap.since = t - Lap::EVERY;
        let told = lap.due([13, 3, 1]).unwrap();
        assert!(told.starts_with("3 pictures handed in 10."), "{told}");
        assert!(told.ends_with("the longest 100 ms apart, 1 late, 0 not taken by the screen"), "{told}");
        assert_eq!(lap.from, [13, 3, 1]);
    }

    /// A decoder seeking to the middle of a video lands on the key frame before it and decodes on from there,
    /// dropping each frame before the song unseen: none of those may send it seeking again.
    #[test]
    fn catching_up_after_a_seek_does_not_seek_again() {
        let target = 7.0;
        // Sought: where it asked to go.
        let mut last = target - 0.001;
        // Key frames five seconds apart, as YouTube's are: the one sought back to is two seconds before.
        let mut pts = 5.0;
        while pts < target - LATE {
            assert!(!far(target, last), "sought again from {pts}");
            last = last.max(pts);
            pts += 1.0 / 30.0;
        }
        assert!(!far(target, last));
        assert!(far(target + CATCH + 0.1, last), "a song far ahead is sought");
        assert!(far(target - JUMP - 0.1, last), "a song jumped back is sought");
    }

    /// The song plays on while a streamed video is read and decoded up from its key frame, slower than the song:
    /// the decoder must not seek back to that key frame each second, or it never shows a frame.
    #[test]
    fn a_slow_catch_up_is_not_sought_over() {
        let sought = 7.0;
        let last = sought - 0.001;
        // Seconds on, the song is past where it was sought, the frames decoded still before it.
        for secs in [0.5, 1.5, 3.0, 5.0] {
            assert!(!must_seek(sought + secs, last, Some(secs)), "sought again {secs} s on");
        }
        assert!(must_seek(sought + STALL + 1.0, last, Some(STALL + 1.0)), "a stall is sought over");
        assert!(must_seek(sought - JUMP - 0.1, last, Some(0.5)), "a jump back is sought at once");
        assert!(must_seek(sought + CATCH + 0.1, last, None), "a song far ahead of a shown frame is sought");
    }

    /// A phone's decoder opened ten seconds into a song, as its log had it: the video's key frames five seconds
    /// apart, frames decoded far faster than the song plays, each given `handed` to the screen or not. How often
    /// it sought, and the frames it showed with where the song then was.
    fn chased(handed: bool) -> (u32, Vec<(f64, f64)>) {
        let song = |now: f64| 9.88 + now;
        let mut chase = Chase::new();
        let (mut now, mut seeks, mut pts, mut shown) = (0.0, 0, 0.0, Vec::new());
        for _ in 0..900 {
            if chase.seek(song(now), now) {
                seeks += 1;
                pts = (song(now) / 5.0).floor() * 5.0;
            }
            now += 0.003;
            let take = chase.frame(pts, song(now), now);
            if !matches!(take, Take::Drop | Take::Preroll) {
                // One ahead of the song is held until the song is there.
                now = now.max(pts - 9.88);
                chase.showed(pts, take, handed, now);
                shown.push((pts, song(now)));
            }
            pts += 1.0 / 30.0;
        }
        (seeks, shown)
    }

    /// The decoder seeks once to the key frame before the song, lets the frames on its way up to it go unseen,
    /// and from then on shows each frame as the song reaches it. Clearing the catch-up on a late frame shown had it seek back
    /// to the same key frame with every frame, 104 times a second, the picture never moving.
    #[test]
    fn a_decoder_opened_mid_song_seeks_once_and_catches_up() {
        let (seeks, shown) = chased(true);
        assert_eq!(seeks, 1, "sought {seeks} times");
        assert_eq!(shown[0].0, 5.0, "the key frame is shown at once: {:?}", shown[0]);
        assert!((shown[1].0 - shown[1].1).abs() < 0.05, "the next shown is the song's own: {:?}", shown[1]);
        let on_time = shown.iter().filter(|(pts, song)| (pts - song).abs() < 0.05).count();
        assert!(on_time > 500, "only {on_time} of {} frames shown with the song", shown.len());
        let (pts, song) = shown[shown.len() - 1];
        assert!((pts - song).abs() < 0.05, "ends {:.2} s off the song", pts - song);
    }

    /// With every frame refused on its way to the screen the decoder still seeks once, not once a frame.
    #[test]
    fn frames_that_cannot_be_read_do_not_set_it_seeking() {
        let (seeks, shown) = chased(false);
        assert_eq!(seeks, 1, "sought {seeks} times");
        assert!(shown.len() > 500);
    }

    /// A decoder whose frames all come out slightly behind the song, as a phone's does catching up on a stream,
    /// must still hand frames: never all dropped as late.
    #[test]
    fn frames_a_little_behind_are_still_handed() {
        let (mut handed, mut since, mut now) = (0, None, 3.0);
        let mut pts = 3.0 - 0.06;
        while now < 5.0 {
            let late = pts < now - LATE;
            assert!(late, "the frames are made to come late");
            if show_late(since) {
                handed += 1;
                since = Some(0.0);
            }
            let step = 1.0 / 30.0;
            (now, pts) = (now + step, pts + step);
            since = since.map(|s| s + step);
            assert!(!must_seek(now, pts, None), "slightly behind is no reason to seek");
        }
        assert!(handed >= 8, "only {handed} frames handed in 2 s");
        assert!(handed < 60, "late frames are thinned, not all shown");
    }

    #[test]
    fn another_video_than_the_songs_own_is_matched_by_its_sound() {
        let root = std::env::temp_dir().join(format!("djsugar-video-other-{}", std::process::id()));
        let found = |other: bool| -> Fetch {
            Arc::new(move |ask: &Ask| {
                assert_eq!((ask.artist.as_str(), ask.title.as_str(), ask.secs), ("Someone", "Something", 200));
                Some(Got { id: "OgJBAd1sLdc".into(), other, ..Got::default() })
            })
        };
        let key = root.join("songs").join("5Ky6cgVovcE.webm").to_string_lossy().into_owned();
        let (artist, title) = ("Someone".to_owned(), "Something".to_owned());
        let songs = vec![Song { key, id: Some("5Ky6cgVovcE".into()), artist, title, secs: 200 }];
        let mut painter = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        for other in [false, true] {
            let mut videos = Videos::new(root.join("cache"), found(other));
            videos.ask(&songs);
            assert!(videos.kept[0].own, "taken for the song's own until it comes");
            let began = Instant::now();
            while videos.kept[0].got.is_none() && began.elapsed().as_secs() < 10 {
                videos.collect(&mut painter);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(videos.kept[0].own, !other);
            // With no sound of the other video to match by, it is not shown out of step.
            videos.match_up(&songs, |_| Some((0.0, true, 200.0)), |_| None);
            assert!(videos.kept[0].map.is_some());
            assert_eq!(videos.kept[0].map.as_ref().unwrap().is_some(), !other);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_canvas_is_shown_at_once_looped_and_never_matched_or_sharpened() {
        let root = std::env::temp_dir().join(format!("djsugar-video-canvas-{}", std::process::id()));
        let fetch: Fetch =
            Arc::new(|_: &Ask| Some(Got { id: "canvas t3".into(), secs: Some(6.0), canvas: true, ..Got::default() }));
        let key = root.join("songs").join("5Ky6cgVovcE.webm").to_string_lossy().into_owned();
        let (artist, title) = ("Someone".to_owned(), "Something".to_owned());
        let songs = vec![Song { key, id: Some("5Ky6cgVovcE".into()), artist, title, secs: 200 }];
        let mut painter = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let mut videos = Videos::new(root.join("cache"), fetch);
        videos.ask(&songs);
        let began = Instant::now();
        while videos.kept[0].got.is_none() && began.elapsed().as_secs() < 10 {
            videos.collect(&mut painter);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!videos.kept[0].own, "a canvas's sound is none of the song's");
        assert_eq!(videos.kept[0].sharp, u32::MAX, "nothing sharper is asked of a canvas");
        // No onsets of either side are needed: it is ready as soon as the song is wanted.
        videos.match_up(&songs, |_| None, |_| None);
        assert_eq!(videos.kept[0].map, Some(Some(Map::same())));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The hunt finds none and the fetch dies before its canvas is had: the song is asked again, and the canvas
    /// that comes then is what the deck shows.
    #[test]
    fn a_canvas_had_after_the_hunt_found_none_is_shown() {
        let root = std::env::temp_dir().join(format!("djsugar-video-later-{}", std::process::id()));
        let asks = Arc::new(Mutex::new(0));
        let fetch: Fetch = {
            let asks = asks.clone();
            Arc::new(move |_: &Ask| {
                let n = {
                    let mut n = asks.lock().expect("asks");
                    *n += 1;
                    *n
                };
                let canvas = Got { id: "canvas t3".into(), secs: Some(6.0), canvas: true, ..Got::default() };
                // The first ask's thread ends with no answer at all, as a fetch that fails on the phone does.
                if n == 1 { std::panic::resume_unwind(Box::new("gone")) } else { Some(canvas) }
            })
        };
        let key = root.join("ig-1.m4a").to_string_lossy().into_owned();
        let songs = vec![Song { key: key.clone(), id: None, artist: "A".into(), title: "B".into(), secs: 200 }];
        let mut painter = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let mut videos = Videos::new(root.join("cache"), fetch);
        let mut run = |videos: &mut Videos| {
            for _ in 0..200 {
                videos.step(&mut painter, &songs, |_| Some((0.0, true, 200.0)), |_| None);
                if !videos.kept[0].busy() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        run(&mut videos);
        assert!(!videos.kept[0].busy(), "a fetch that died is not waited on for ever");
        assert!(videos.kept[0].again.is_some(), "it is asked again later");
        videos.kept[0].again = Some(Instant::now());
        run(&mut videos);
        videos.step(&mut painter, &songs, |_| Some((0.0, true, 200.0)), |_| None);
        assert_eq!(*asks.lock().expect("asks"), 2);
        assert_eq!(videos.shown[videos.front].as_deref(), Some(key.as_str()), "the deck's video is the canvas");
        videos.clear();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_canvas_plays_round_and_round_where_a_video_holds_its_end() {
        let at =
            |lap: Option<f64>, heard: f64| Shared { lap, clock: (heard, None, false, 1.0), ..Shared::default() }.now();
        assert!((at(Some(6.0), 15.5) - 3.5).abs() < 1e-9, "the third time round, 3.5 s in");
        assert!((at(Some(6.0), 5.9) - 5.9).abs() < 1e-9);
        assert_eq!(at(None, 15.5), 15.5, "a music video is not looped");
        // Coming round again is a jump back, which a decoder seeks for, from the start.
        assert!(far(at(Some(6.0), 6.02), at(Some(6.0), 5.97)));
    }

    /// A sharper picture not had (the network failed) is asked again once the wait is over, not given up for good.
    #[test]
    fn a_sharper_picture_not_had_is_asked_again() {
        let root = std::env::temp_dir().join(format!("djsugar-video-again-{}", std::process::id()));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let fetch: Fetch = {
            let asked = asked.clone();
            Arc::new(move |ask: &Ask| {
                asked.lock().expect("asked").push(ask.lines);
                (ask.lines == QUICK).then(|| Got { id: "aaaaaaaaaaa".into(), ..Got::default() })
            })
        };
        let a = Song {
            key: root.join("a.webm").to_string_lossy().into_owned(),
            id: Some("aaaaaaaaaaa".into()),
            artist: "Someone".into(),
            title: "a".into(),
            secs: 200,
        };
        let mut videos = Videos::new(root.join("cache"), fetch);
        let mut painter = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let mut run = |videos: &mut Videos, n: usize| {
            let began = Instant::now();
            while began.elapsed().as_millis() < 1500 && asked.lock().expect("asked").len() < n {
                videos.step(&mut painter, std::slice::from_ref(&a), |_| Some((0.0, false, 200.0)), |_| None);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            for _ in 0..20 {
                videos.step(&mut painter, std::slice::from_ref(&a), |_| Some((0.0, false, 200.0)), |_| None);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        run(&mut videos, 2);
        assert_eq!(*asked.lock().expect("asked"), [QUICK, SHARP], "the small picture");
        run(&mut videos, 3);
        assert_eq!(*asked.lock().expect("asked"), [QUICK, SHARP], "not at once again: it waits");
        assert!(videos.kept[0].again.is_some(), "a time to ask again is set");
        videos.kept[0].again = Some(Instant::now());
        run(&mut videos, 3);
        assert_eq!(*asked.lock().expect("asked"), [QUICK, SHARP, SHARP], "asked again once the wait is over");
        videos.want(4320, "full screen", (false, "a test"));
        assert_eq!(videos.want.0, auto_most(), "no more than the decoder here plays smoothly");
        videos.clear();
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Full screen wants the screen's lines: the playing song's video, sharpened for the small picture, is asked
    /// again at the screen's size; back in the small picture nothing more is asked.
    #[test]
    fn full_screen_asks_the_screens_size_once() {
        let root = std::env::temp_dir().join(format!("djsugar-video-full-{}", std::process::id()));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let fetch: Fetch = {
            let asked = asked.clone();
            Arc::new(move |ask: &Ask| {
                asked.lock().expect("asked").push(ask.lines);
                (ask.lines == QUICK).then(|| Got { id: "aaaaaaaaaaa".into(), ..Got::default() })
            })
        };
        let a = Song {
            key: root.join("a.webm").to_string_lossy().into_owned(),
            id: Some("aaaaaaaaaaa".into()),
            artist: "Someone".into(),
            title: "a".into(),
            secs: 200,
        };
        let mut videos = Videos::new(root.join("cache"), fetch);
        let mut painter = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let mut run = |videos: &mut Videos, n: usize| {
            let began = Instant::now();
            while began.elapsed().as_secs() < 5 && asked.lock().expect("asked").len() < n {
                videos.step(&mut painter, std::slice::from_ref(&a), |_| Some((0.0, false, 200.0)), |_| None);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            for _ in 0..20 {
                videos.step(&mut painter, std::slice::from_ref(&a), |_| Some((0.0, false, 200.0)), |_| None);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        run(&mut videos, 2);
        assert_eq!(*asked.lock().expect("asked"), [QUICK, SHARP], "the small picture");
        videos.want(1080, "full screen", (false, "a test"));
        run(&mut videos, 3);
        assert_eq!(*asked.lock().expect("asked"), [QUICK, SHARP, 1080], "full screen");
        videos.want(SHARP, "the small picture", (false, "a test"));
        run(&mut videos, 4);
        assert_eq!(*asked.lock().expect("asked"), [QUICK, SHARP, 1080], "back in the small picture");
        // The sharper pictures were not had: once the wait is over, a hot phone asks the small picture's size again,
        // and full screen asks no more than it.
        videos.kept[0].again = None;
        videos.hot = || true;
        run(&mut videos, 5);
        assert_eq!(*asked.lock().expect("asked"), [QUICK, SHARP, 1080, SHARP], "a hot phone steps down");
        videos.want(1080, "full screen", (false, "a test"));
        run(&mut videos, 6);
        assert_eq!(*asked.lock().expect("asked"), [QUICK, SHARP, 1080, SHARP], "nor up again while hot");
        videos.clear();
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Songs that leave the ones wanted and come back, as when the song list on hand changes for a moment, keep
    /// their videos and matches: none is asked for twice, and the song before the one playing is never fetched for.
    #[test]
    fn songs_that_leave_and_come_back_are_not_asked_again() {
        let root = std::env::temp_dir().join(format!("djsugar-video-kept-{}", std::process::id()));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let fetch: Fetch = {
            let asked = asked.clone();
            Arc::new(move |ask: &Ask| {
                asked.lock().expect("asked").push((ask.id.clone()?, ask.lines));
                (ask.lines == QUICK).then(|| Got { id: ask.id.clone().unwrap_or_default(), ..Got::default() })
            })
        };
        let song = |id: &str| Song {
            key: root.join(format!("{id}.webm")).to_string_lossy().into_owned(),
            id: Some(id.into()),
            artist: "Someone".into(),
            title: id.into(),
            secs: 200,
        };
        let (a, b, c, d) = (song("aaaaaaaaaaa"), song("bbbbbbbbbbb"), song("ccccccccccc"), song("ddddddddddd"));
        let mut videos = Videos::new(root.join("cache"), fetch);
        let mut painter = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let mut run = |videos: &mut Videos, songs: &[Song]| {
            let began = Instant::now();
            while began.elapsed().as_secs() < 5 {
                videos.step(&mut painter, songs, |_| Some((0.0, false, 200.0)), |_| None);
                let settled =
                    songs.iter().take(2).all(|s| videos.kept.iter().any(|k| k.key == s.key && k.map.is_some()));
                if settled && !videos.kept.iter().any(Kept::busy) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        run(&mut videos, &[a.clone(), b.clone(), c.clone()]);
        run(&mut videos, &[]);
        run(&mut videos, &[d.clone(), a.clone()]);
        run(&mut videos, &[a.clone(), b.clone(), c.clone()]);
        let asked = asked.lock().expect("asked").clone();
        for s in [&a, &b, &d] {
            let id = s.id.clone().unwrap_or_default();
            assert_eq!(asked.iter().filter(|x| x.0 == id && x.1 == QUICK).count(), 1, "{id} asked again: {asked:?}");
        }
        assert!(!asked.iter().any(|x| Some(&x.0) == c.id.as_ref()), "the song before was fetched for: {asked:?}");
        assert!(videos.kept.iter().filter(|k| k.key == a.key).all(|k| k.ready().is_some()));
        videos.clear();
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A song skipped past while its video was still looked for holds nobody up: the playing song's is asked
    /// for at once, and the fetch of the one skipped past is told to stop.
    #[test]
    fn the_playing_songs_video_does_not_wait_for_one_skipped_past() {
        let root = std::env::temp_dir().join(format!("djsugar-video-skip-{}", std::process::id()));
        type Asked = Vec<(String, Arc<AtomicBool>)>;
        let asked: Arc<Mutex<Asked>> = Arc::default();
        // Slow, as one waiting on YouTube: it ends only once told to stop.
        let fetch: Fetch = {
            let asked = asked.clone();
            Arc::new(move |ask: &Ask| {
                asked.lock().expect("asked").push((ask.id.clone()?, ask.off.clone()));
                let began = Instant::now();
                while !ask.off.load(Ordering::Relaxed) && began.elapsed().as_secs() < 20 {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                None
            })
        };
        let song = |id: &str| Song {
            key: root.join(format!("{id}.webm")).to_string_lossy().into_owned(),
            id: Some(id.into()),
            artist: "Someone".into(),
            title: id.into(),
            secs: 200,
        };
        let (a, b, c) = (song("aaaaaaaaaaa"), song("bbbbbbbbbbb"), song("ccccccccccc"));
        let wait = |n: usize| {
            let began = Instant::now();
            while asked.lock().expect("asked").len() < n && began.elapsed().as_secs() < 10 {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            asked.lock().expect("asked").clone()
        };
        let mut videos = Videos::new(root.join("cache"), fetch);
        videos.ask(&[a.clone(), b.clone()]);
        videos.ask(&[a.clone(), b.clone()]);
        assert_eq!(wait(1).len(), 1, "the next song's waits while the playing one's comes");
        assert_eq!(videos.kept.len(), 1);
        // Skipped: the next plays, with the one before it listed last.
        videos.ask(&[b.clone(), c.clone(), a.clone()]);
        videos.ask(&[b.clone(), c.clone(), a.clone()]);
        let seen = wait(2);
        let ids: Vec<&str> = seen.iter().map(|s| s.0.as_str()).collect();
        assert_eq!(ids, ["aaaaaaaaaaa", "bbbbbbbbbbb"]);
        assert!(seen[0].1.load(Ordering::Relaxed), "the one skipped past goes on being fetched");
        assert!(!seen[1].1.load(Ordering::Relaxed), "the playing song's was told to stop");
        assert!(videos.kept.iter().all(|k| k.key != a.key));
        videos.clear();
        assert!(seen[1].1.load(Ordering::Relaxed), "turned off, a fetch goes on");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The video before stays whole until the next has a picture to fade in with, and a sharper picture of the
    /// video playing starts beneath it on the other decoder instead of stopping the one on screen.
    #[test]
    fn a_fade_waits_for_the_first_picture_and_a_sharper_one_comes_in_beneath() {
        let root = std::env::temp_dir().join(format!("djsugar-video-fade-{}", std::process::id()));
        let mut videos = Videos::new(root.join("cache"), Arc::new(|_: &Ask| None));
        let mut painter = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let none = |videos: &mut Videos, painter: &mut Painter| videos.step(painter, &[], |_| None, |_| None);
        videos.shown = [Some("old".into()), Some("new".into())];
        videos.front = 1;
        videos.opened[1] = Instant::now();
        videos.since = Some(Instant::now() - std::time::Duration::from_secs(2));
        none(&mut videos, &mut painter);
        assert!(videos.blend() < 0.1, "no picture of the new one yet: the old one is not faded away");
        assert!(!videos.fading(), "and nothing fades that would want every frame drawn");
        assert_eq!(videos.shown[0].as_deref(), Some("old"));
        videos.framed[1] = true;
        none(&mut videos, &mut painter);
        assert!(videos.fading(), "with its first picture the fade is on");
        videos.since = Some(Instant::now() - std::time::Duration::from_secs(2));
        none(&mut videos, &mut painter);
        assert_eq!(videos.shown[0], None, "faded out, the old one stops");
        // Waited for long enough, a video that brings no picture holds the old one no longer.
        videos.shown = [Some("old".into()), Some("new".into())];
        videos.framed[1] = false;
        videos.opened[1] = Instant::now() - std::time::Duration::from_secs_f64(FIRST + 1.0);
        none(&mut videos, &mut painter);
        assert_eq!(videos.shown[0], None);

        let file = root.join("sharper.mp4");
        videos.framed[1] = true;
        videos.sharper(&mut painter, "new", file.clone(), None, 720);
        assert_eq!((videos.front, videos.framed[0]), (0, false), "the sharper one takes the other decoder");
        assert_eq!(videos.shown, [Some("new".to_owned()), Some("new".to_owned())], "the one playing plays on");
        none(&mut videos, &mut painter);
        assert!(videos.blend() < 0.1 && videos.shown[1].is_some(), "and stays until the sharper has a picture");
        // One not yet seen moving has nothing to keep on screen: its decoder starts over with the sharper.
        videos.sharper(&mut painter, "new", file, None, 720);
        assert_eq!(videos.front, 0);
        videos.clear();
        let _ = std::fs::remove_dir_all(&root);
    }

    type Streams = Arc<Mutex<Vec<Arc<stream::Stream>>>>;

    /// Plays a song from `from` seconds on with the video `fetch` gives until a frame reaches the painter: the
    /// frame's size, how much of each of its planes there is, and the bytes streamed by then.
    fn first_frame(root: &Path, fetch: Fetch, streams: &Streams, from: f64) -> Option<(u32, u32, usize, usize, u64)> {
        let mut videos = Videos::new(root.join("cache"), fetch);
        let mut painter = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        let key = root.join("songs").join("81fpqn-3n7s.m4a").to_string_lossy().into_owned();
        let (artist, title) = ("Someone".to_owned(), "Something".to_owned());
        let songs = vec![Song { key: key.clone(), id: id_of(Path::new(&key)), artist, title, secs: 200 }];
        assert_eq!(songs[0].id.as_deref(), Some("81fpqn-3n7s"));
        let began = Instant::now();
        let mut frame = None;
        while began.elapsed().as_secs_f64() < 20.0 {
            let at = from + began.elapsed().as_secs_f64();
            let clock = |k: &str| (k == key).then_some((at, true, 200.0));
            videos.step(&mut painter, &songs, clock, |_| None);
            if let Some(f) = painter.videos.iter().flatten().next() {
                let fetched = streams.lock().expect("streams").first().map_or(0, |s| s.fetched());
                frame = Some((f.width, f.height, f.luma.len(), f.chroma.len(), fetched));
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        videos.clear();
        frame
    }

    /// A video that comes as a list of short transport streams, as YouTube hands them: the frames of each are
    /// found, read on from mid-song with their times counted from the video's start, and one reaches the
    /// painter before all the pieces are in.
    #[test]
    fn a_video_in_pieces_reaches_the_painter() {
        if !possible() {
            eprintln!("no FFmpeg here: skipped");
            return;
        }
        let root = std::env::temp_dir().join(format!("djsugar-pieces-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("folder");
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=25:duration=10"])
            .args(["-c:v", "libx264", "-profile:v", "main", "-g", "50", "-pix_fmt", "yuv420p"])
            .args(["-f", "hls", "-hls_time", "2", "-hls_list_size", "0", "-hls_segment_filename"])
            .arg(root.join("%d.ts"))
            .arg(root.join("list.m3u8"))
            .status()
            .is_ok_and(|s| s.success());
        let pieces: Vec<Vec<u8>> = (0..5).map_while(|n| std::fs::read(root.join(format!("{n}.ts"))).ok()).collect();
        if !made || pieces.len() != 5 {
            let _ = std::fs::remove_dir_all(&root);
            eprintln!("this FFmpeg makes no H.264 in pieces: skipped");
            return;
        }
        for p in &pieces {
            let found = ts::frames(p);
            assert_eq!(found.len(), 50);
            assert!(found[0].key && ts::setup(&found[0].bytes).is_some(), "a piece does not start at a key frame");
        }
        let held = pieces.clone();
        let mut reel = ts::Reel::new(&[2.0; 5], move |n| Ok(Arc::new(held[n].clone())));
        reel.seek(5.0);
        let first = reel.take().expect("read").expect("a frame");
        assert!(first.key && (first.pts - 4.0).abs() < 0.05, "began at {}", first.pts);
        let size: u64 = pieces.iter().map(|p| p.len() as u64).sum();
        let streams = Streams::default();
        let fetch: Fetch = {
            let streams = streams.clone();
            Arc::new(move |ask: &Ask| {
                let wait = std::time::Duration::from_millis(150);
                let src =
                    stream::Pieces { pieces: pieces.clone(), secs: 2.0, size: (320, 180), wait, asked: Arc::default() };
                let s = Arc::new(stream::Stream::new(Box::new(src), stream::PIECE, 1).ok()?);
                streams.lock().expect("streams").push(s.clone());
                let file = PathBuf::from(s.url());
                Some(Got { secs: Some(10.0), file, id: ask.id.clone()?, stream: Some(s), ..Got::default() })
            })
        };
        let frame = first_frame(&root, fetch, &streams, 5.0);
        let _ = std::fs::remove_dir_all(&root);
        let (w, h, luma, chroma, fetched) = frame.expect("no frame reached the painter");
        // The host's reader buffers pieces its own way; none is fetched twice.
        assert!(fetched <= size, "{fetched} bytes fetched of {size}");
        assert_eq!((w, h), (320, 180));
        assert!(luma >= 320 * 180 && chroma >= 320 * 90, "planes short: {luma} {chroma}");
    }

    /// A song got from Deezer whose sound is a YouTube video's (its file named by that video), its video fetched,
    /// streamed from a slow line, matched and decoded: a frame reaches the painter long before the whole file is in.
    #[test]
    fn a_fetched_video_reaches_the_painter() {
        if !possible() {
            eprintln!("no FFmpeg here: skipped");
            return;
        }
        let root = std::env::temp_dir().join(format!("djsugar-video-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("folder");
        let made = root.join("made.mp4");
        let ok = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=25:duration=10"])
            .args(["-pix_fmt", "yuv420p", "-b:v", "2M", "-movflags", "+faststart"])
            .arg(&made)
            .status()
            .is_ok_and(|s| s.success());
        assert!(ok, "FFmpeg made no video");
        let bytes = std::fs::read(&made).expect("video");
        let size = bytes.len() as u64;
        let asked = Arc::new(Mutex::new(Vec::new()));
        let streams = Arc::new(Mutex::new(Vec::new()));
        let fetch: Fetch = {
            let (asked, streams) = (asked.clone(), streams.clone());
            Arc::new(move |ask: &Ask| {
                asked.lock().expect("asked").push((ask.id.clone(), ask.lines));
                let id = ask.id.clone()?;
                // A slow line: the whole file takes some seconds to come.
                let slow = stream::Slow { bytes: bytes.clone(), wait: std::time::Duration::from_millis(150) };
                let s = Arc::new(stream::Stream::new(Box::new(slow), 64 << 10, 64 << 10).ok()?);
                streams.lock().expect("streams").push(s.clone());
                let file = PathBuf::from(s.url());
                Some(Got { secs: Some(10.0), file, id, stream: Some(s), ..Got::default() })
            })
        };
        let frame = first_frame(&root, fetch, &streams, 0.5);
        let _ = std::fs::remove_dir_all(&root);
        let (w, h, luma, chroma, fetched) = frame.expect("no frame reached the painter");
        assert!(fetched < size / 2, "{fetched} of {size} bytes in before the first frame");
        assert_eq!((w, h), (320, 180));
        assert!(luma >= 320 * 180 && chroma >= 320 * 90, "planes short: {luma} {chroma}");
        let asked = asked.lock().expect("asked").clone();
        assert_eq!(asked.first(), Some(&(Some("81fpqn-3n7s".to_owned()), QUICK)), "asked {asked:?}");
    }
}
