//! The song playing as the system shows it outside the app: in the notification shade and on the lock screen of a
//! phone, in the desktop's media controls, and to headphones' and keyboards' media keys. What their buttons ask
//! for comes back as presses for the player to carry out.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use crate::state::Art;

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod apple;
#[cfg(target_os = "android")]
mod droid;
#[cfg(target_os = "linux")]
mod mpris;
#[cfg(windows)]
mod win;

#[cfg(any(target_os = "macos", target_os = "ios"))]
use apple::Sys;
#[cfg(target_os = "android")]
use droid::Sys;
#[cfg(target_os = "linux")]
use mpris::Sys;
#[cfg(windows)]
use win::Sys;

/// Elsewhere there is nothing to show it in.
#[cfg(not(any(target_os = "android", target_os = "linux", target_os = "macos", target_os = "ios", windows)))]
struct Sys;

#[cfg(not(any(target_os = "android", target_os = "linux", target_os = "macos", target_os = "ios", windows)))]
impl Sys {
    fn new(_: Sender<Press>) -> Option<Self> {
        None
    }

    fn show(&mut self, _: Option<&Now>, _: bool) {}
}

/// What plays, as told to the system.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub title: String,
    pub artist: String,
    /// Its length and how far in it is, in seconds.
    pub length: f64,
    pub at: f64,
    pub playing: bool,
    /// Its cover as a picture file, when it has one.
    pub art: Option<PathBuf>,
}

/// A button of the system's pressed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    #[cfg_attr(any(windows, target_os = "android"), allow(dead_code, reason = "these say play and pause apart"))]
    Toggle,
    Play,
    Pause,
    Next,
    Prev,
    /// To this many seconds in.
    Seek(f64),
    /// Another app took the phone's sound.
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "only Android says so"))]
    Yield,
    /// The phone's sound is free again.
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "only Android says so"))]
    Back,
}

/// How often what plays is looked at for a change.
const EVERY: Duration = Duration::from_millis(250);
/// How far from where it would be by now the song has to be for a jump to be told.
const JUMP: f64 = 1.5;

/// The system's view of the player, started when there is first something to show.
pub struct Media {
    sys: Option<Sys>,
    tried: bool,
    presses: (Sender<Press>, Receiver<Press>),
    told: Option<(Now, Instant)>,
    looked: Option<Instant>,
    /// The cover written out, and the key of the picture it was written from.
    cover: Option<(u64, PathBuf)>,
}

impl std::fmt::Debug for Media {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Media").field("on", &self.sys.is_some()).field("told", &self.told).finish_non_exhaustive()
    }
}

impl Default for Media {
    fn default() -> Self {
        Self { sys: None, tried: false, presses: mpsc::channel(), told: None, looked: None, cover: None }
    }
}

impl Media {
    /// A press of the system's, as its own thread hands one over.
    #[cfg(test)]
    pub fn push(&self, p: Press) {
        let _ = self.presses.0.send(p);
    }

    /// What the system's buttons asked for since last time.
    pub fn pressed(&self) -> Vec<Press> {
        self.presses.1.try_iter().collect()
    }

    /// Whether it is time to look at what plays again.
    pub fn due(&mut self) -> bool {
        let due = self.looked.is_none_or(|t| t.elapsed() >= EVERY);
        if due {
            self.looked = Some(Instant::now());
        }
        due
    }

    /// Tells the system what plays now, with its cover, if that differs from what it was told: another song, a
    /// pause or a start, or a jump.
    pub fn tell(&mut self, now: Option<Now>, art: Option<&Art>) {
        let now = now.map(|n| Now { art: self.cover_of(art), ..n });
        let (changed, jumped) = match (&self.told, &now) {
            (None, None) => return,
            (Some((was, when)), Some(n)) => {
                let by_now = if was.playing { was.at + when.elapsed().as_secs_f64() } else { was.at };
                let jumped = (n.at - by_now).abs() > JUMP;
                (Now { at: 0.0, ..was.clone() } != Now { at: 0.0, ..n.clone() } || jumped, jumped)
            }
            _ => (true, false),
        };
        if !changed {
            return;
        }
        if !self.tried && now.is_some() {
            self.tried = true;
            self.sys = Sys::new(self.presses.0.clone());
        }
        if let Some(sys) = &mut self.sys {
            sys.show(now.as_ref(), jumped);
        }
        self.told = now.map(|n| (n, Instant::now()));
    }

    /// The cover as a file the system can read, written once for each picture.
    fn cover_of(&mut self, art: Option<&Art>) -> Option<PathBuf> {
        let art = art?;
        if let Some((key, path)) = &self.cover
            && *key == art.key
        {
            return Some(path.clone());
        }
        let dir = crate::store::dir()?.join("playing");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).ok()?;
        let path = dir.join(format!("{:x}.bmp", art.key));
        std::fs::write(&path, bmp(art.side, &art.rgba)).ok()?;
        self.cover = Some((art.key, path.clone()));
        Some(path)
    }
}

/// A square picture of `side` pixels, red first, as a bitmap file: what every system reads without help.
fn bmp(side: usize, rgba: &[u8]) -> Vec<u8> {
    let row = (side * 3).next_multiple_of(4);
    let size = 54 + row * side;
    let mut out = Vec::with_capacity(size);
    let le = |out: &mut Vec<u8>, v: u32| out.extend(v.to_le_bytes());
    out.extend(b"BM");
    le(&mut out, size as u32);
    le(&mut out, 0);
    le(&mut out, 54);
    le(&mut out, 40);
    le(&mut out, side as u32);
    le(&mut out, side as u32);
    out.extend(1u16.to_le_bytes());
    out.extend(24u16.to_le_bytes());
    for v in [0, (row * side) as u32, 2835, 2835, 0, 0] {
        le(&mut out, v);
    }
    // Its rows go from the bottom up, blue first.
    for y in (0..side).rev() {
        let start = out.len();
        for p in rgba[y * side * 4..][..side * 4].as_chunks::<4>().0 {
            out.extend([p[2], p[1], p[0]]);
        }
        out.resize(start + row, 0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cover_becomes_a_bitmap_from_the_bottom_up() {
        // Two red pixels over two blue.
        let b = bmp(2, &[255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255]);
        assert_eq!(b.len(), 54 + 8 * 2);
        assert_eq!(&b[..2], b"BM");
        assert_eq!(&b[54..57], &[255, 0, 0], "the bottom row first, blue first");
        assert_eq!(&b[62..65], &[0, 0, 255]);
    }

    #[test]
    fn only_a_change_or_a_jump_is_told() {
        let mut m = Media { tried: true, ..Media::default() };
        let now = Now { title: "A".into(), length: 200.0, at: 10.0, playing: true, ..Now::default() };
        m.tell(Some(now.clone()), None);
        let first = m.told.as_ref().map(|t| t.1);
        m.tell(Some(Now { at: 10.2, ..now.clone() }), None);
        assert_eq!(m.told.as_ref().map(|t| t.1), first, "playing on as expected is not news");
        m.tell(Some(Now { at: 90.0, ..now.clone() }), None);
        assert_ne!(m.told.as_ref().map(|t| t.1), first, "a jump is");
        m.tell(None, None);
        assert!(m.told.is_none());
    }
}
