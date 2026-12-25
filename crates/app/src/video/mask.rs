//! A mask over a video's black bars that follows them frame by frame, beside the slow cut of bands.rs: the
//! picture inside them is zoomed to fill its box, gliding as they come and go.

use super::bands::{Luma, Planes, SCENE, middle, paired, side, tolerance};
use super::planes::Layout;

/// Frames in a row that must show the same bars before the mask goes after them.
const AGREE: u32 = 2;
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
        let sides = [(true, false), (true, true), (false, false), (false, true)]
            .map(|(across, end)| side(p, across, end, black));
        let (w, h) = p.size();
        let lens = [h, h, w, w];
        // Picture at the very edge is no bar for sure, and so is a bar the picture plainly begins after; a side
        // dark further in (a dark scene, a fade) says nothing, and keeps what was seen before, so the mask does
        // not let go of the bars at every dark moment and take them again after it.
        let mut now: [f32; 4] = std::array::from_fn(|i| match sides[i] {
            s if !s.clean && s.run > 0 => self.seen[i],
            s if s.clean => {
                let share = s.cut as f32 / lens[i].max(1) as f32;
                if share < LEAST { 0.0 } else { share }
            }
            _ => 0.0,
        });
        // Side bars go in pairs: two near alike are one, the lesser; one alone keeps what was seen, so a logo over
        // one bar lets go of neither. Within a few lines of the goal is its edge's noise: the goal holds.
        let px: [u32; 4] = std::array::from_fn(|i| (now[i] * lens[i] as f32).round() as u32);
        if let Some(both) = paired(px[2], px[3]) {
            let s = both as f32 / w.max(1) as f32;
            (now[2], now[3]) = (s, s);
        } else if (px[2] == 0) != (px[3] == 0) {
            (now[2], now[3]) = (self.seen[2], self.seen[3]);
        }
        for i in 0..4 {
            let goal = (self.goal[i] * lens[i] as f32).round() as u32;
            let at = (now[i] * lens[i] as f32).round() as u32;
            if goal > 0 && at < goal && goal - at <= tolerance(goal) {
                now[i] = self.goal[i];
            }
        }
        let mid = middle(p);
        // The first frame has no mask on screen to ease from: a stream started anew (a sharper picture fading in
        // over the one playing) is zoomed past its bars at once, as the one beneath does. So is a frame cut
        // anew by the bands found (bands.rs): the picture jumps with it anyway.
        let resized = self.size != (w, h);
        self.size = (w, h);
        let rebased = std::mem::take(&mut self.rebased);
        let cut = resized || (!rebased && self.mid.is_none_or(|m| m.abs_diff(mid) >= SCENE));
        self.mid = Some(mid);
        self.agreed = if now == self.seen { self.agreed + 1 } else { 1 };
        self.seen = now;
        // Picture where the mask is goes free at once; a new bar must be seen twice, so a dark frame is not one.
        // Picture well into a bar goes free at once; a little into it must be seen twice.
        let freed = (0..4).any(|i| now[i] * 2.0 < self.goal[i]);
        if (self.agreed >= AGREE || cut || freed) && now != self.goal {
            self.goal = now;
            self.span = std::array::from_fn(|i| (now[i] - self.shown[i]).abs());
        }
        let still = !cut && self.goal == self.shown;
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

    #[test]
    fn side_bars_that_come_and_go_open_and_close_the_mask_eased() {
        let full = 80.0 / W as f32;
        let got =
            run(80, |t, x, y| if (10..60).contains(&t) && !(80..W - 80).contains(&x) { 16 } else { picture(t, x, y) });
        assert_eq!(got[9], [0.0; 4]);
        assert!(got[11][2] > 0.0 && got[11][3] > 0.0, "opens within two frames: {:?}", got[11]);
        assert!(got[11][2] < full, "eased, not popped: {:?}", got[11]);
        assert!((got[30][2] - full).abs() < 0.01 && (got[30][3] - full).abs() < 0.01, "{:?}", got[30]);
        assert_eq!((got[30][0], got[30][1]), (0.0, 0.0));
        assert!(got[61][2] < full && got[61][2] > 0.0, "closes within two frames, eased: {:?}", got[61]);
        assert_eq!(got[75], [0.0; 4]);
    }

    #[test]
    fn a_few_dark_lines_at_an_edge_are_not_a_bar() {
        // Three dark lines at the foot of 360, as a phone log showed: the picture would zoom by under 1 % and back.
        let got = run(20, |t, x, y| if y >= H - 3 { 16 } else { picture(t, x, y) });
        assert!(got.iter().all(|m| *m == [0.0; 4]), "{:?}", got.last());
        let got = run(20, |t, x, y| if y >= H - 45 { 16 } else { picture(t, x, y) });
        assert!(got[19][1] > 0.1, "a real bar is still followed: {:?}", got[19]);
    }

    #[test]
    fn a_stream_started_anew_is_zoomed_past_its_bars_from_its_first_frame() {
        let got = run(3, |t, x, y| if (80..W - 80).contains(&x) { picture(t, x, y) } else { 16 });
        let full = 80.0 / W as f32;
        assert!((got[0][2] - full).abs() < 0.01 && (got[0][3] - full).abs() < 0.01, "{:?}", got[0]);
    }

    #[test]
    fn a_phones_ten_bit_frame_with_side_bars_is_masked_as_an_eight_bit_one() {
        // P010 as the phone's decoder gives it: 16-bit little-endian words, the 10 bits high, rows padded.
        let stride = (W as usize + 64) * 2;
        let word = |v: u8| (u16::from(v) << 8 | u16::from(v) >> 2 << 6).to_le_bytes();
        let mut m = Mask::new("test");
        let mut last = [0.0; 4];
        for t in 0..4 {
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
        assert!((last[2] - full).abs() < 0.01 && (last[3] - full).abs() < 0.01, "{last:?}");
        assert_eq!((last[0], last[1]), (0.0, 0.0));
    }

    #[test]
    fn a_dark_scene_masks_nothing() {
        let got = run(30, |t, x, y| 16 + ((x * 31 + y * 17 + t * 7) % 30) as u8);
        assert!(got.iter().all(|m| *m == [0.0; 4]), "{:?}", got.last());
        assert!(run(10, |_, _, _| 16).iter().all(|m| *m == [0.0; 4]));
    }

    #[test]
    fn top_and_foot_bars_and_a_caption_in_the_foot_bar() {
        let got = run(30, |t, x, y| match y {
            y if y < 45 => 16,
            y if y >= H - 45 && (!(H - 30..H - 20).contains(&y) || !(200..440).contains(&x)) => 16,
            y if y >= H - 45 => 235,
            y => picture(t, x, y),
        });
        let last = got.last().unwrap();
        assert!((last[0] - 45.0 / H as f32).abs() < 0.01, "{last:?}");
        assert!(last[1] * H as f32 <= 20.5, "the caption's lines stay opaque: {last:?}");
        assert_eq!((last[2], last[3]), (0.0, 0.0));
    }

    #[test]
    fn a_dark_scene_between_side_bars_keeps_them_masked() {
        let full = 80.0 / W as f32;
        let got = run(40, |t, x, y| match x {
            x if !(80..W - 80).contains(&x) => 16,
            _ if (15..30).contains(&t) => 18,
            _ => picture(t, x, y),
        });
        assert!(got[14..].iter().all(|m| (m[2] - full).abs() < 0.01 && (m[3] - full).abs() < 0.01), "{got:?}");
    }

    #[test]
    fn a_bar_at_one_side_only_is_not_zoomed_past() {
        let got = run(20, |t, x, y| if x < 160 { 16 } else { picture(t, x, y) });
        assert!(got.iter().all(|m| *m == [0.0; 4]), "{:?}", got.last());
    }
}
