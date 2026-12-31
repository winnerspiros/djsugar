//! Second displays a screen is shown on fullscreen: HDMI, USB-C, a cast screen or another monitor. The rig posts
//! each one's newest picture here; what draws on this platform's displays takes it at the display's own rate.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::Frame;

/// A display found besides the one the app is on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    pub size: (u32, u32),
}

/// The picture waiting for a display.
#[derive(Debug, Default)]
struct Post {
    display: u32,
    frame: Frame,
    /// The master level, for the music video drawn straight from its decoder.
    level: f32,
    /// The look is the music video alone: the GPU draws it whole from the decoder's frame, not this picture.
    plain: bool,
    rate: u32,
    fresh: bool,
    at: Option<Instant>,
}

#[derive(Debug, Default)]
struct Board {
    posts: Vec<Post>,
    found: Vec<Found>,
}

static BOARD: Mutex<Board> = Mutex::new(Board { posts: Vec::new(), found: Vec::new() });

fn board() -> std::sync::MutexGuard<'static, Board> {
    BOARD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Opens and closes this platform's displays as screens are sent to them; called from the rig's thread. The
/// desktop's windows are opened by its event loop instead.
pub fn step() {
    #[cfg(target_os = "android")]
    super::display_droid::step();
    #[cfg(target_os = "linux")]
    super::display_x11::step();
}

/// The displays found now, besides the app's own.
pub fn found() -> Vec<Found> {
    board().found.clone()
}

#[cfg(not(target_os = "ios"))]
/// The displays found now: one plugged in, taken out or cast to shows in the panel.
pub fn set_found(now: Vec<Found>) {
    board().found = now;
}

/// Hands display `display` its newest picture, at `level`, wanted `rate` times a second.
pub fn post(display: u32, f: &Frame, level: f32, plain: bool, rate: u32) {
    let mut b = board();
    let i = match b.posts.iter().position(|p| p.display == display) {
        Some(i) => i,
        None => {
            b.posts.push(Post { display, ..Post::default() });
            b.posts.len() - 1
        }
    };
    let p = &mut b.posts[i];
    p.frame.fit(f.w, f.h);
    p.frame.px.copy_from_slice(&f.px);
    (p.level, p.plain, p.rate, p.fresh, p.at) = (level, plain, rate, true, Some(Instant::now()));
}

#[cfg(not(target_os = "ios"))]
/// The displays posted to lately, each with its rate: those still wanted open.
pub fn wanted() -> Vec<(u32, u32)> {
    let mut b = board();
    b.posts.retain(|p| p.at.is_some_and(|t| t.elapsed() < Duration::from_secs(2)));
    b.posts.iter().map(|p| (p.display, p.rate)).collect()
}

#[cfg(not(target_os = "ios"))]
/// What a display shows next, when new: its picture copied into `into`, the level, and whether the look is the
/// music video alone.
pub fn take(display: u32, into: &mut Frame) -> Option<(f32, bool)> {
    let mut b = board();
    let p = b.posts.iter_mut().find(|p| p.display == display && p.fresh)?;
    p.fresh = false;
    into.fit(p.frame.w, p.frame.h);
    into.px.copy_from_slice(&p.frame.px);
    Some((p.level, p.plain))
}

/// Whether any display shows the music video alone, so the decoder's frames are handed on.
pub fn wants_music() -> bool {
    board().posts.iter().any(|p| p.plain)
}

/// The music video's newest frame, for displays drawing it whole on the GPU.
static MUSIC: Mutex<Option<sugar_ui::VideoFrame>> = Mutex::new(None);

/// Keeps the decoder's newest frame while a display draws the music video alone.
pub fn hand_music(v: Option<&sugar_ui::VideoFrame>) {
    if !wants_music() {
        return;
    }
    let mut m = MUSIC.lock().unwrap_or_else(|e| e.into_inner());
    match (v, &mut *m) {
        (Some(v), Some(kept)) if !v.fresh => kept.fresh = false,
        (Some(v), kept) => *kept = Some(v.clone()),
        (None, kept) => *kept = None,
    }
}

/// The widest picture drawn for a display and the share of its rate kept, as hot as the device is (0 to 4).
pub fn budget(heat: u8) -> (u32, f32) {
    match heat {
        0 => (1024, 1.0),
        1 => (854, 0.75),
        2 => (640, 0.5),
        _ => (426, 0.34),
    }
}

#[cfg(not(target_os = "ios"))]
/// Where a picture `w` by `h` lies on a display `dw` by `dh`, whole and as large as fits.
pub fn fit((w, h): (u32, u32), (dw, dh): (u32, u32)) -> [f32; 4] {
    let k = (dw as f32 / w.max(1) as f32).min(dh as f32 / h.max(1) as f32);
    let (fw, fh) = (w as f32 * k, h as f32 * k);
    [(dw as f32 - fw) * 0.5, (dh as f32 - fh) * 0.5, fw, fh]
}

/// Draws on a display through the app's GPU renderer: the picture posted, stretched sharp to the display's full
/// resolution, or the music video from its decoder at the display's own size.
#[cfg(not(any(target_os = "linux", target_os = "ios")))]
pub struct Presenter<'w> {
    renderer: sugar_ui::Renderer<'w>,
    painter: sugar_ui::Painter,
    frame: Frame,
    shown: Option<(f32, bool)>,
}

#[cfg(not(any(target_os = "linux", target_os = "ios")))]
impl std::fmt::Debug for Presenter<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Presenter").field("size", &self.renderer.size()).finish()
    }
}

#[cfg(not(any(target_os = "linux", target_os = "ios")))]
impl<'w> Presenter<'w> {
    const KEY: u64 = 0x5C_4EE0_D150_0000;

    pub fn new(renderer: sugar_ui::Renderer<'w>) -> Self {
        let fonts = sugar_ui::Fonts::new(include_bytes!("../../../../../res/fonts/Inter.ttf"));
        Self { renderer, painter: sugar_ui::Painter::new(fonts), frame: Frame::default(), shown: None }
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        self.renderer.resize(w, h);
    }

    /// Draws display `display`'s newest picture; false when nothing new came.
    pub fn draw(&mut self, display: u32) -> bool {
        let got = take(display, &mut self.frame);
        let music = got.or(self.shown).is_some_and(|(_, plain)| plain);
        if got.is_none() && !music {
            return false;
        }
        if got.is_some() {
            self.shown = got;
        }
        let Some((level, plain)) = self.shown else { return false };
        let (dw, dh) = self.renderer.size();
        let p = &mut self.painter;
        p.begin(1.0);
        let tint = sugar_ui::rgba(0xffff_ff00 | (level.clamp(0.0, 1.0) * 255.0) as u32);
        let drawn = plain && {
            let m = MUSIC.lock().unwrap_or_else(|e| e.into_inner());
            p.videos[0] = m.clone();
            p.video(0, 0.0, 0.0, dw as f32, dh as f32, 0.0, tint)
        };
        if !drawn && self.frame.w > 0 {
            p.pictures.set(Self::KEY, self.frame.w as usize, self.frame.h as usize, &self.frame.px);
            let [x, y, w, h] = fit((self.frame.w, self.frame.h), (dw, dh));
            p.picture(Self::KEY, x, y, w, h, 0.0, sugar_ui::rgb(0xffffff));
        }
        self.renderer.render(p, sugar_ui::rgb(0));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_display_gets_each_picture_once_and_its_level() {
        let mut f = Frame::new(4, 2);
        f.clear([9, 8, 7]);
        post(70, &f, 0.5, false, 30);
        let mut got = Frame::default();
        assert_eq!(take(70, &mut got), Some((0.5, false)));
        assert_eq!((got.w, got.get(1, 1)), (4, [9, 8, 7, 255]));
        assert_eq!(take(70, &mut got), None, "nothing new");
        assert!(wanted().contains(&(70, 30)));
    }

    #[test]
    fn a_hotter_device_gets_smaller_pictures_less_often() {
        let (cool, hot) = (budget(0), budget(2));
        assert!(hot.0 < cool.0 && hot.1 < cool.1);
        assert_eq!(budget(9), budget(3));
    }

    #[test]
    fn a_wide_picture_on_a_square_display_is_letterboxed_in_the_middle() {
        assert_eq!(fit((16, 9), (100, 100)), [0.0, 21.875, 100.0, 56.25]);
        assert_eq!(fit((1920, 1080), (3840, 2160)), [0.0, 0.0, 3840.0, 2160.0]);
    }
}
