//! A mask over a video's black bars that follows them frame by frame, beside the slow cut of bands.rs: the
//! picture inside them is zoomed to fill its box, gliding as they come and go.

use super::bands::{Luma, Planes, SCENE, SIDE_MOST, dim, middle, paired, pure, rows, side, tolerance};
use super::planes::Layout;

/// Frames in a row that must show the same bars before the mask goes after them.
const AGREE: u32 = 2;
/// Frames, not too dark, that must show the same new or wider bars, and over how long in ms, before the picture
/// is zoomed past them: a dark scene's shadow is seldom so still.
const GROW: u32 = 5;
const HOLD: f32 = 1000.0;
/// A bar at the top or foot alone, a ticker's, must hold so long and through a cut of scene to be zoomed past.
const LONE: f32 = 3000.0;
/// With the slow cut sure there are no bands, a bar must be pure black, hold this long and through two cuts.
const DOUBTED: f32 = 3000.0;
/// Time the mask takes to open over bars all the way, in ms: the picture zooms over it, so a glide, not a pop.
const EASE: f32 = 400.0;
/// Time it takes to let go of them, in ms: picture growing into a bar is shown almost at once, still gliding.
const LET_GO: f32 = 150.0;
/// Time the bars must hold still before they are looked for less often, in ms.
#[cfg(any(target_os = "android", test))]
pub const CALM: f32 = 1000.0;
/// The least time between two lines in the log about the mask, in ms.
const QUIET: f32 = 3000.0;
/// A side darker than the rest over less than this share is the edge of the picture, not a bar: zooming past a
/// few lines of it would only make the picture breathe.
const LEAST: f32 = 0.02;

/// Follows one layer's bars: top, foot, left and right as fractions of the picture, eased.
pub struct Mask {
    name: String,
    goal: [f32; 4],
    shown: [f32; 4],
    seen: [f32; 4],
    /// How far each side had to go when its goal last changed, so each eases over the same time.
    span: [f32; 4],
    agreed: u32,
    /// How long, in ms of frames not too dark, and through how many cuts of scene the bars seen have held.
    held: f32,
    scenes: u32,
    /// The slow cut found no bands in this video.
    doubted: bool,
    mid: Option<u32>,
    size: (u32, u32),
    told: [u32; 4],
    since: f32,
    /// How long the bars have held still, in ms: no new goal, no glide, no cut of scene.
    calm: f32,
    /// Moved to another cut: its middle is of other places, so no cut of scene is read in it once.
    rebased: bool,
}

impl Mask {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            goal: [0.0; 4],
            shown: [0.0; 4],
            seen: [0.0; 4],
            span: [0.0; 4],
            agreed: 0,
            held: 0.0,
            scenes: 0,
            doubted: false,
            mid: None,
            size: (0, 0),
            told: [0; 4],
            since: QUIET,
            calm: 0.0,
            rebased: false,
        }
    }

    /// Looks at one frame handed to the screen `ms` after the one before; gives top, foot, left, right.
    pub fn look(&mut self, raw: &[u8], l: &Layout, black: u8, ms: f32) -> [f32; 4] {
        self.follow(&Planes(raw, l), black, ms)
    }

    /// How long the bars have held still, in ms.
    #[cfg(any(target_os = "android", test))]
    pub fn calm(&self) -> f32 {
        self.calm
    }

    /// The bars the mask goes after: top, foot, left and right as fractions of the picture.
    #[cfg(any(target_os = "android", test))]
    pub fn goal(&self) -> [f32; 4] {
        self.goal
    }

    /// Whether the slow cut (bands.rs) decided the video has no bands.
    pub fn doubt(&mut self, whole: bool) {
        self.doubted = whole;
    }

    /// A jump of the picture: the bars are looked at closely again.
    pub fn sought(&mut self) {
        self.calm = 0.0;
    }

    /// The picture is cut anew from `from` to `to` (corner and size, in the frame): the mask is kept over the same
    /// rows and columns of the frame, so the picture does not jump.
    #[cfg(any(target_os = "android", test))]
    pub fn moved(&mut self, from: [u32; 4], to: [u32; 4]) -> [f32; 4] {
        let [x0, y0, w0, h0] = from.map(|v| v as f32);
        let [x1, y1, w1, h1] = to.map(|v| v as f32);
        let move_by = |m: [f32; 4]| {
            let share = |v: f32, len: f32| (v / len.max(1.0)).clamp(0.0, 0.49);
            [
                share(y0 + m[0] * h0 - y1, h1),
                share(y1 + h1 - (y0 + h0 - m[1] * h0), h1),
                share(x0 + m[2] * w0 - x1, w1),
                share(x1 + w1 - (x0 + w0 - m[3] * w0), w1),
            ]
        };
        (self.shown, self.goal, self.seen) = (move_by(self.shown), move_by(self.goal), move_by(self.seen));
        // A band let go of had picture in it: the mask glides off it at once rather than wait to see it again.
        let grew = [y1 < y0, y1 + h1 > y0 + h0, x1 < x0, x1 + w1 > x0 + w0];
        for i in (0..4).filter(|&i| grew[i]) {
            (self.goal[i], self.seen[i]) = (0.0, 0.0);
        }
        self.span = std::array::from_fn(|i| (self.goal[i] - self.shown[i]).abs());
        (self.size, self.calm, self.rebased) = ((to[2], to[3]), 0.0, true);
        self.shown
    }

    /// As `look`, of any picture's brightness: from its planes, or read by the GPU.
    pub(super) fn follow(&mut self, p: &impl Luma, black: u8, ms: f32) -> [f32; 4] {
        let (w, h) = p.size();
        let lens = [h, h, w, w];
        let resized = self.size != (w, h);
        self.size = (w, h);
        // A frame mostly dark says nothing of the bars, there or gone: the mask glides on to what it had.
        if dim(p, black) {
            return self.glide(resized, ms, lens);
        }
        let sides = [(true, false), (true, true), (false, false), (false, true)]
            .map(|(across, end)| side(p, across, end, black));
        // Picture at the very edge is no bar for sure, and so is a bar the picture plainly begins after; a side
        // dark further in (a fade) says nothing, and keeps what was seen before.
        let ends = [(true, false), (true, true), (false, false), (false, true)];
        let plain = |i: usize, c: u32| {
            let at = |k: u32| (if ends[i].1 { lens[i] - 1 - k } else { k }) as usize;
            [0, c / 2, c.saturating_sub(1)].iter().all(|&k| pure(p, at(k), ends[i].0, black))
        };
        let mut now: [f32; 4] = std::array::from_fn(|i| match sides[i] {
            s if s.clean && self.doubted && !plain(i, s.run) => self.seen[i],
            s if !s.clean && s.run > 0 => self.seen[i],
            s if s.clean => {
                let share = s.cut as f32 / lens[i].max(1) as f32;
                if share < LEAST { 0.0 } else { share }
            }
            _ => 0.0,
        });
        // Bars go in pairs: two near alike are one, the lesser. One side bar alone, a top or foot one alone past
        // a ticker's size, or any past a quarter of the picture is a scene's dark: it keeps what was seen.
        let px: [u32; 4] = std::array::from_fn(|i| (now[i] * lens[i] as f32).round() as u32);
        match rows(px[0], px[1], h) {
            Some((t, f)) => (now[0], now[1]) = (t as f32 / h.max(1) as f32, f as f32 / h.max(1) as f32),
            None => (now[0], now[1]) = (self.seen[0], self.seen[1]),
        }
        if let Some(both) = paired(px[2], px[3]).filter(|&b| b as f32 <= w as f32 * SIDE_MOST) {
            let s = both as f32 / w.max(1) as f32;
            (now[2], now[3]) = (s, s);
        } else if px[2] > 0 || px[3] > 0 {
            (now[2], now[3]) = (self.seen[2], self.seen[3]);
        }
        // Within a few lines of the goal is its edge's noise: the goal holds.
        let near = |i: usize, a: f32, b: f32| {
            let (a, b) = ((a * lens[i] as f32).round() as u32, (b * lens[i] as f32).round() as u32);
            a.abs_diff(b) <= tolerance(a.max(b))
        };
        for (i, n) in now.iter_mut().enumerate() {
            if self.goal[i] > 0.0 && *n < self.goal[i] && near(i, *n, self.goal[i]) {
                *n = self.goal[i];
            }
        }
        let mid = middle(p);
        let rebased = std::mem::take(&mut self.rebased);
        let cut = resized || (!rebased && self.mid.is_none_or(|m| m.abs_diff(mid) >= SCENE));
        self.mid = Some(mid);
        if (0..4).all(|i| near(i, now[i], self.seen[i])) {
            (self.agreed, self.held) = (self.agreed + 1, self.held + ms);
            self.scenes += u32::from(cut);
        } else {
            (self.agreed, self.held, self.scenes) = (1, 0.0, 0);
        }
        self.seen = now;
        // A new or wider bar is zoomed past only once seen alike on frames over a second, a top or foot one alone
        // longer and past a cut of scene; picture well into a bar frees it at once, a little must be seen twice.
        let lone = (now[0] > 0.0) != (now[1] > 0.0);
        let ready = self.agreed >= GROW
            && self.held >= HOLD
            && (!lone || (self.held >= LONE && self.scenes > 0))
            && (!self.doubted || (self.held >= DOUBTED && self.scenes >= 2));
        let goal: [f32; 4] = std::array::from_fn(|i| match now[i] {
            n if n > self.goal[i] && !near(i, n, self.goal[i]) => {
                if ready {
                    n
                } else {
                    self.goal[i]
                }
            }
            n if n * 2.0 < self.goal[i] || self.agreed >= AGREE => n,
            _ => self.goal[i],
        });
        if goal != self.goal {
            self.goal = goal;
            self.span = std::array::from_fn(|i| (goal[i] - self.shown[i]).abs());
        }
        self.glide(cut, ms, lens)
    }

    /// Eases what is shown toward the goal over `ms`, at once on a cut, and tells the log of a new goal.
    fn glide(&mut self, cut: bool, ms: f32, lens: [u32; 4]) -> [f32; 4] {
        // Bars seen but not yet believed keep every line read, so thin strips do not hide them meanwhile.
        let still = !cut && self.goal == self.shown && self.seen == self.goal;
        self.calm = if still { self.calm + ms } else { 0.0 };
        for i in 0..4 {
            let ease = if self.goal[i] < self.shown[i] { LET_GO } else { EASE };
            let step = if cut { 1.0 } else { self.span[i] * ms / ease };
            let d = self.goal[i] - self.shown[i];
            self.shown[i] += d.clamp(-step, step);
        }
        self.since += ms;
        let cols = [0, 1, 2, 3].map(|i| (self.goal[i] * lens[i] as f32).round() as u32);
        if cols != self.told && self.since >= QUIET {
            self.since = 0.0;
            self.told = cols;
            let name = &self.name;
            let line = match cols {
                [0, 0, 0, 0] => format!("video {name}: black bars gone, the picture fills its frame"),
                [0, 0, l, r] => format!(
                    "video {name}: black bars at the sides are zoomed past from here, {l} columns at the left \
                     and {r} at the right"
                ),
                [t, f, l, r] => format!(
                    "video {name}: black bars are zoomed past from here, {t} lines at the top and {f} at the \
                     foot, {l} columns at the left and {r} at the right"
                ),
            };
            crate::log::note(&line);
        }
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 640;
    const H: u32 = 360;
    const MS: f32 = 33.0;

    fn frame(at: impl Fn(u32, u32) -> u8) -> (Layout, Vec<u8>) {
        let mut raw: Vec<u8> = (0..H).flat_map(|y| (0..W).map(move |x| (x, y))).map(|(x, y)| at(x, y)).collect();
        raw.resize((W * H * 3 / 2) as usize, 128);
        (Layout::guessed(W, H, W as usize, H as usize, true), raw)
    }

    fn picture(t: u32, x: u32, y: u32) -> u8 {
        (80 + (x * 7 + y * 3 + t * 13) % 120) as u8
    }

    fn run(frames: u32, at: impl Fn(u32, u32, u32) -> u8) -> Vec<[f32; 4]> {
        let mut m = Mask::new("test");
        (0..frames)
            .map(|n| {
                let (l, raw) = frame(|x, y| at(n, x, y));
                m.look(&raw, &l, 16, MS)
            })
            .collect()
    }

    /// Frames of 33 ms in a second and a half: past the hold a new bar needs.
    const SURE: usize = 45;

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn side_bars_that_come_and_go_open_after_a_second_and_close_at_once() {
        let full = 80.0 / W as f32;
        let got = run(
            140,
            |t, x, y| if (10..100).contains(&t) && !(80..W - 80).contains(&x) { 16 } else { picture(t, x, y) },
        );
        assert_eq!(got[9], [0.0; 4]);
        assert_eq!(got[30], [0.0; 4], "held a second before zooming: {:?}", got[30]);
        assert!(got[10 + SURE][2] > 0.0 && got[10 + SURE][3] > 0.0, "{:?}", got[10 + SURE]);
        assert!(near(got[90][2], full) && near(got[90][3], full), "{:?}", got[90]);
        assert_eq!((got[90][0], got[90][1]), (0.0, 0.0));
        assert!(got[101][2] < full, "closes within two frames: {:?}", got[101]);
        assert_eq!(got[130], [0.0; 4]);
    }

    #[test]
    fn a_few_dark_lines_at_an_edge_are_not_a_bar() {
        // Three dark lines at the foot of 360, as a phone log showed: the picture would zoom by under 1 % and back.
        let got = run(60, |t, x, y| if y >= H - 3 { 16 } else { picture(t, x, y) });
        assert!(got.iter().all(|m| *m == [0.0; 4]), "{:?}", got.last());
    }

    #[test]
    fn a_stream_started_anew_waits_a_second_for_its_bars() {
        let got = run(60, |t, x, y| if (80..W - 80).contains(&x) { picture(t, x, y) } else { 16 });
        let full = 80.0 / W as f32;
        assert_eq!(got[0], [0.0; 4]);
        assert!(near(got[59][2], full) && near(got[59][3], full), "{:?}", got[59]);
    }

    #[test]
    fn a_phones_ten_bit_frame_with_side_bars_is_masked_as_an_eight_bit_one() {
        // P010 as the phone's decoder gives it: 16-bit little-endian words, the 10 bits high, rows padded.
        let stride = (W as usize + 64) * 2;
        let word = |v: u8| (u16::from(v) << 8 | u16::from(v) >> 2 << 6).to_le_bytes();
        let mut m = Mask::new("test");
        let mut last = [0.0; 4];
        for t in 0..60 {
            let mut raw = vec![0u8; stride * H as usize * 3 / 2];
            for y in 0..H {
                for x in 0..W {
                    let v = if (80..W - 80).contains(&x) { picture(t, x, y) } else { 16 };
                    let at = y as usize * stride + x as usize * 2;
                    raw[at..at + 2].copy_from_slice(&word(v));
                }
            }
            let l = Layout::guessed_in(W, H, stride, H as usize, true, 2);
            last = m.look(&raw, &l, 16, MS);
        }
        let full = 80.0 / W as f32;
        assert!(near(last[2], full) && near(last[3], full), "{last:?}");
        assert_eq!((last[0], last[1]), (0.0, 0.0));
    }

    #[test]
    fn a_dark_scene_masks_nothing() {
        let got = run(60, |t, x, y| 16 + ((x * 31 + y * 17 + t * 7) % 30) as u8);
        assert!(got.iter().all(|m| *m == [0.0; 4]), "{:?}", got.last());
        assert!(run(60, |_, _, _| 16).iter().all(|m| *m == [0.0; 4]));
    }

    #[test]
    fn top_and_foot_bars_and_a_caption_in_the_foot_bar() {
        let got = run(60, |t, x, y| match y {
            y if y < 45 => 16,
            y if y >= H - 45 && (!(H - 30..H - 20).contains(&y) || !(200..440).contains(&x)) => 16,
            y if y >= H - 45 => 235,
            y => picture(t, x, y),
        });
        let last = got.last().unwrap();
        assert!(last[1] * H as f32 <= 20.5, "the caption's lines stay opaque: {last:?}");
        assert!(near(last[0], last[1]), "paired to the lesser: {last:?}");
        assert_eq!((last[2], last[3]), (0.0, 0.0));
    }

    #[test]
    fn a_dark_scene_between_side_bars_keeps_them_masked() {
        let full = 80.0 / W as f32;
        let got = run(120, |t, x, y| match x {
            x if !(80..W - 80).contains(&x) => 16,
            _ if (60..90).contains(&t) => 18,
            _ => picture(t, x, y),
        });
        assert!(got[55..].iter().all(|m| near(m[2], full) && near(m[3], full)), "{got:?}");
    }

    #[test]
    fn a_bar_at_one_side_only_is_not_zoomed_past() {
        let got = run(90, |t, x, y| if x < 160 { 16 } else { picture(t, x, y) });
        assert!(got.iter().all(|m| *m == [0.0; 4]), "{:?}", got.last());
    }

    #[test]
    fn side_bars_far_apart_are_a_scene_not_bars() {
        // A dark left part of a scene as in a phone log: 352 columns at the left, 27 at the right of 1280.
        let got = run(150, |t, x, y| if (176..W - 14).contains(&x) { picture(t, x, y) } else { 16 });
        assert!(got.iter().all(|m| *m == [0.0; 4]), "{:?}", got.last());
    }

    #[test]
    fn a_fade_to_black_and_a_black_frame_change_nothing() {
        let full = 80.0 / W as f32;
        let bars = |t: u32, x: u32, y: u32| if (80..W - 80).contains(&x) { picture(t, x, y) } else { 16 };
        let got = run(150, |t, x, y| match t {
            60..80 => (16 + u32::from(bars(t, x, y) - 16) * (80 - t) / 20) as u8,
            80..90 => 16,
            _ => bars(t, x, y),
        });
        assert!(got[55..].iter().all(|m| near(m[2], full) && near(m[3], full)), "{:?}", &got[55..]);
        assert!(got.iter().all(|m| m[0] == 0.0 && m[1] == 0.0));
    }

    #[test]
    fn a_dark_scene_with_a_bright_foot_is_no_top_bar() {
        // A night sky over a lit street: most of the frame black, picture only near its foot.
        let got = run(150, |t, x, y| if y < H * 7 / 10 { 16 } else { picture(t, x, y) });
        assert!(got.iter().all(|m| *m == [0.0; 4]), "{:?}", got.last());
        // The same with a lit middle: a bar at the top alone, past a ticker's size, is not one either.
        let got = run(150, |t, x, y| if y < 100 { 16 } else { picture(t, x, y) });
        assert!(got.iter().all(|m| *m == [0.0; 4]), "{:?}", got.last());
    }

    #[test]
    fn a_letterbox_is_zoomed_past_after_a_second() {
        let got = run(80, |t, x, y| if (45..H - 45).contains(&y) { picture(t, x, y) } else { 16 });
        assert_eq!(got[20], [0.0; 4]);
        let last = got.last().unwrap();
        assert!(near(last[0], 45.0 / H as f32) && near(last[1], 45.0 / H as f32), "{last:?}");
    }

    #[test]
    fn a_ticker_needs_a_cut_of_scene_and_three_seconds() {
        let foot =
            |t: u32, x: u32, y: u32| if y >= H - 20 { 16 } else { picture(t, x, y) + if t >= 100 { 40 } else { 0 } };
        let got = run(160, foot);
        assert_eq!(got[90], [0.0; 4], "no cut of scene yet: {:?}", got[90]);
        assert!(got[159][1] > 0.0 && got[159][0] == 0.0, "{:?}", got[159]);
    }

    #[test]
    fn with_no_bands_decided_a_dark_side_pair_is_not_believed() {
        let mut m = Mask::new("test");
        m.doubt(true);
        let mut last = [0.0; 4];
        for t in 0..150 {
            let (l, raw) = frame(|x, y| if (80..W - 80).contains(&x) { picture(t, x, y) } else { 30 });
            last = m.look(&raw, &l, 16, MS);
        }
        assert_eq!(last, [0.0; 4]);
    }
}
