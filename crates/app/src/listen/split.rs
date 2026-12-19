//! The lying phone's seam between the song playing on the left and the pages on the right: where it sits for each
//! shape of screen, dragged by a grip on it, kept across launches, and drawn so the two sides run into each other.

use super::glass::{NIGHT, WHITE, mix};
use crate::state::{State, Target};
use crate::sugar::fade;
use sugar_layout::Rect;
use sugar_ui::Painter;

/// The player's least and most share of the width. Under three tenths its picture and five round buttons crowd
/// on a lying phone; over two thirds the pages keep too little for a row's title.
pub const LEAST: f32 = 0.3;
pub const MOST: f32 = 0.66;
/// The touch area on the seam, in points across, and how far the two sides fade into each other on each side.
const GRAB: f32 = 28.0;
const FADE: f32 = 36.0;
/// The file the seams are kept in, under the app's data.
const FILE: &str = "seam.txt";

#[derive(Debug, Default)]
pub struct Split {
    /// The player's share of the width for each shape of screen, by its width over its height in tenths.
    kept: Vec<(u32, f32)>,
    loaded: bool,
    /// The kept seams on their way from the disk, read on a thread so the screen's thread never waits on it.
    reading: Option<std::sync::mpsc::Receiver<Vec<(u32, f32)>>>,
    /// The whole width the player and the pages share, as last laid out.
    room: Rect,
    /// A drag under way: the player's width as it was taken, and where the finger came down.
    grab: Option<(f32, f32)>,
    moved: bool,
}

fn shape(r: Rect) -> u32 {
    (r.w / r.h.max(1.0) * 10.0).round() as u32
}

/// The player's width with nothing chosen: as it always was.
fn standard(r: Rect) -> f32 {
    (r.w * 0.42).clamp(300.0, r.h * 1.1).min(r.w - 280.0).max(r.w * 0.38)
}

/// A width for the player brought within its ends.
fn within(r: Rect, w: f32) -> f32 {
    w.clamp(r.w * LEAST, r.w * MOST)
}

fn written(kept: &[(u32, f32)]) -> String {
    kept.iter().map(|(s, k)| format!("{s} {k:.4}\n")).collect()
}

fn read(text: &str) -> Vec<(u32, f32)> {
    let line = |l: &str| {
        let (s, k) = l.split_once(' ')?;
        Some((s.parse().ok()?, k.trim().parse::<f32>().ok().filter(|k| (LEAST..=MOST).contains(k))?))
    };
    text.lines().filter_map(line).collect()
}

impl Split {
    /// The player's width in `r`, as chosen for its shape or as it always was.
    pub fn left(&mut self, r: Rect) -> f32 {
        if !std::mem::replace(&mut self.loaded, true)
            && let Some(path) = crate::store::dir().map(|d| d.join(FILE))
        {
            let (tx, rx) = std::sync::mpsc::channel();
            self.reading = Some(rx);
            std::thread::spawn(move || {
                drop(tx.send(std::fs::read_to_string(path).map(|t| read(&t)).unwrap_or_default()))
            });
        }
        if let Some(kept) = self.reading.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.reading = None;
            // A seam moved before the file came wins for its shape; the file's other shapes stay.
            for k in kept {
                if !self.kept.iter().any(|s| s.0 == k.0) {
                    self.kept.push(k);
                }
            }
            crate::log::note(&format!("the player's seam comes back for {} shapes of screen", self.kept.len()));
        }
        self.room = r;
        match self.kept.iter().find(|k| k.0 == shape(r)) {
            Some(&(_, k)) => within(r, r.w * k),
            None => standard(r),
        }
    }

    pub fn dragging(&self) -> bool {
        self.grab.is_some()
    }

    /// A finger comes down on the seam at `x`.
    pub fn take(&mut self, x: f32) {
        let r = self.room;
        self.grab = Some((self.left(r), x));
        self.moved = false;
    }

    /// The finger on the seam is at `x`: the player takes the width up to it, within its ends.
    pub fn drag(&mut self, x: f32) {
        let (Some((start, from)), r) = (self.grab, self.room) else { return };
        if r.w < 1.0 {
            return;
        }
        let k = within(r, start + x - from) / r.w;
        self.kept.retain(|s| s.0 != shape(r));
        self.kept.push((shape(r), k));
        self.moved = true;
    }

    /// The finger lifts: moved, the seam stays where it was left, for this shape of screen from now on.
    pub fn rest(&mut self) {
        if self.grab.take().is_some() && std::mem::take(&mut self.moved) {
            let r = self.room;
            let k = self.left(r) / r.w.max(1.0);
            crate::log::note(&format!("the player's seam rests at {:.0}% of {:.0} points", k * 100.0, r.w));
            self.keep();
        }
    }

    /// Pressed twice, the seam goes back to where it sits with nothing chosen.
    pub fn reset(&mut self) {
        self.kept.retain(|s| s.0 != shape(self.room));
        crate::log::note("the player's seam goes back to its place");
        self.keep();
    }

    /// Written off the screen's thread: the screen never waits on the disk.
    fn keep(&self) {
        let Some(dir) = crate::store::dir() else { return };
        let text = written(&self.kept);
        std::thread::spawn(move || {
            let kept = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(FILE), text));
            if let Err(e) = kept {
                crate::log::note(&format!("the player's seam could not be kept: {e}"));
            }
        });
    }
}

/// The seam at `left` in `r`, drawn over both sides as they meet: the ground runs across it, a light of the song's
/// colour sits on it, and the rows on the right fade towards it. Its grip shows while held. `k` is how much of the
/// pages shows.
pub fn seam(p: &mut Painter, s: &mut State, r: Rect, left: f32, pal: super::glass::Palette, k: f32) {
    if k < 0.01 {
        return;
    }
    let x = r.x + left;
    p.layer();
    // In bands down the page, each the colour the page has there, the two sides meet under a soft-edged veil. It
    // lies on the player's side of the seam and ends short of the rows, whose first letters it would dim.
    const BANDS: usize = 4;
    let band = r.h / BANDS as f32;
    let alpha = (f32::from(0xc8u8) * k) as u32;
    for n in 0..BANDS {
        let y = r.y + band * n as f32;
        let colour = fade(super::page_colour(r, y + band * 0.5, pal), alpha);
        p.glow(x - FADE * 2.0, y - FADE * 0.5, FADE * 1.6, band + FADE, 0.0, FADE * 0.8, colour);
    }
    // The song's light lies across the seam and drifts along it.
    let ((_, dy), swell) = super::liquid::sway(2, s.listen.liquid.clock);
    let d = r.h * 0.55 * swell;
    let cy = r.y + r.h * (0.45 + dy * 2.0);
    p.glow(x - d * 0.35, cy - d * 0.5, d * 0.7, d, d * 0.35, d * 0.4, fade(pal.glow, (f32::from(0x2cu8) * k) as u32));
    let held = s.listen.split.dragging() || s.pressed(Target::ListenSeam);
    if held {
        let (w, h) = (4.0, 46.0);
        let grip = mix(pal.lit, WHITE, 0.4);
        p.glow(x - 10.0, r.y + r.h * 0.5 - h * 0.5 - 6.0, 20.0, h + 12.0, 10.0, 10.0, fade(NIGHT, 0x60));
        p.rect(x - w * 0.5, r.y + r.h * 0.5 - h * 0.5, w, h, w * 0.5, fade(grip, 0xd0));
    }
    crate::sugar::hit(s, Rect::new(x - GRAB * 0.5, r.y, GRAB, r.h), Target::ListenSeam);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lying() -> (Split, Rect) {
        let mut s = Split { loaded: true, ..Split::default() };
        let r = Rect::new(0.0, 0.0, 890.0, 415.0);
        s.left(r);
        (s, r)
    }

    #[test]
    fn the_kept_seams_come_from_a_thread_and_the_first_frames_do_not_wait() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut s = Split { loaded: true, reading: Some(rx), ..Split::default() };
        let r = Rect::new(0.0, 0.0, 890.0, 415.0);
        assert_eq!(s.left(r), standard(r), "nothing read yet: the usual width at once");
        drop(tx.send(vec![(shape(r), 0.5)]));
        assert!((s.left(r) - r.w * 0.5).abs() < 0.5, "then the kept one");
        assert!(s.reading.is_none());
    }

    #[test]
    fn a_seam_dragged_before_the_file_comes_keeps_the_files_other_shapes() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut s = Split { loaded: true, reading: Some(rx), ..Split::default() };
        let r = Rect::new(0.0, 0.0, 890.0, 415.0);
        let start = s.left(r);
        s.take(start);
        s.drag(start + 40.0);
        s.rest();
        let other = shape(Rect::new(0.0, 0.0, 1440.0, 900.0));
        assert_ne!(other, shape(r));
        drop(tx.send(vec![(shape(r), 0.5), (other, 0.3)]));
        let moved = s.left(r);
        assert!((moved - (start + 40.0)).abs() < 1.0, "the drag wins for its own shape: {moved}");
        assert!(s.kept.contains(&(other, 0.3)), "the other shape's seam stays: {:?}", s.kept);
    }

    #[test]
    fn the_seam_follows_a_drag_and_stays_within_its_ends() {
        let (mut s, r) = lying();
        let start = s.left(r);
        s.take(start);
        s.drag(start + 60.0);
        assert!(s.dragging());
        s.rest();
        assert!(!s.dragging());
        assert!((s.left(r) - (start + 60.0)).abs() < 0.5, "it stays where it was let go");
        for (to, end) in [(-5000.0, LEAST), (5000.0, MOST)] {
            let at = s.left(r);
            s.take(at);
            s.drag(to);
            s.rest();
            assert!((s.left(r) - r.w * end).abs() < 0.5, "{to} stops at {end}");
        }
    }

    #[test]
    fn the_seam_is_kept_for_its_shape_and_put_back_when_pressed_twice() {
        let (mut s, r) = lying();
        let start = s.left(r);
        s.take(start);
        s.drag(start - 80.0);
        s.rest();
        let kept = read(&written(&s.kept));
        let mut again = Split { kept, loaded: true, ..Split::default() };
        assert!((again.left(r) - (start - 80.0)).abs() < 0.5, "a new launch finds it where it was");
        let desk = Rect::new(0.0, 0.0, 1920.0, 1080.0);
        assert_eq!(again.left(desk), standard(desk), "another shape keeps its own");
        again.left(r);
        again.reset();
        assert_eq!(again.left(r), standard(r));
        assert!(read("12 0.9\nnonsense\n17 0.5\n") == vec![(17, 0.5)], "what is out of its ends is not taken");
    }

    /// Pictures of the lying phone's player at three places of the seam and a desktop's, then what a frame with
    /// only the bubbles and lights moving costs: `cargo test --lib -- --ignored pictures_of_the_lying_players_seam`.
    #[test]
    #[ignore = "draws pictures to /tmp/lively"]
    fn pictures_of_the_lying_players_seam() {
        use crate::state::View;
        let dir = std::path::Path::new("/tmp/lively");
        std::fs::create_dir_all(dir).unwrap();
        let cases = [
            ("phone-seam-standard", None, (2316.0, 1080.0, 2.6)),
            ("phone-seam-least", Some(LEAST), (2316.0, 1080.0, 2.6)),
            ("phone-seam-most", Some(MOST), (2316.0, 1080.0, 2.6)),
            ("desktop-seam-standard", None, (1920.0, 1080.0, 1.0)),
            ("desktop-seam-wide", Some(0.55), (1920.0, 1080.0, 1.0)),
        ];
        for (name, share, (w, h, scale)) in cases {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Lib;
            let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
            let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
            let paint = |s: &mut State, p: &mut Painter| {
                s.tick();
                p.begin(scale);
                crate::sugar::paint(p, s, w / scale, h / scale);
            };
            for _ in 0..3 {
                paint(&mut s, &mut p);
                s.listen.split.loaded = true;
                let room = s.listen.split.room;
                s.listen.split.kept = share.map(|k| vec![(shape(room), k)]).unwrap_or_default();
            }
            let ground = p.ground();
            r.render(&mut p, ground);
            r.read(|px| {
                let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                    for b in row[..px.width as usize * 4].chunks(4) {
                        out.extend_from_slice(&[b[2], b[1], b[0]]);
                    }
                }
                std::fs::write(dir.join(format!("{name}.ppm")), out).unwrap();
            });
            if name != "phone-seam-standard" {
                continue;
            }
            // Only the bubbles and the lights move from frame to frame: what does each frame cost?
            for _ in 0..5 {
                paint(&mut s, &mut p);
                r.render(&mut p, ground);
            }
            r.work();
            let frames = 60;
            let mut sum = [0.0f64; 4];
            for _ in 0..frames {
                s.listen.liquid.clock += 0.25;
                let began = std::time::Instant::now();
                paint(&mut s, &mut p);
                sum[0] += began.elapsed().as_secs_f64();
                let spent = r.render(&mut p, ground);
                for (k, d) in [spent.drawn_up, spent.drawn[2], spent.sent].iter().enumerate() {
                    sum[k + 1] += d.as_secs_f64();
                }
            }
            let work = r.work();
            let f = u64::from(work.frames.max(1));
            let us = sum.map(|t| t * 1e6 / f64::from(frames));
            println!(
                "a drifting frame: {} quads, {} glyphs, {:.0} us laid out, {:.0} us drawn up ({:.0} readying glass), \
                 {:.0} us submitted; each frame {} draws, {} passes, {} bytes sent, {} bind groups made",
                p.quads().len(),
                p.glyphs().len(),
                us[0],
                us[1],
                us[2],
                us[3],
                u64::from(work.draws) / f,
                u64::from(work.passes) / f,
                work.bytes / f,
                u64::from(work.bound) / f
            );
        }
    }

    #[test]
    fn a_tap_on_the_seam_moves_nothing() {
        let (mut s, r) = lying();
        let start = s.left(r);
        s.take(start);
        s.rest();
        assert!(s.kept.is_empty() && s.left(r) == start);
    }
}
