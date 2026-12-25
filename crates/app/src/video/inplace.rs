//! The black bars of a picture drawn in place, which the CPU never reads: the GPU reads the lines bars are looked
//! for on (look.rs in the ui) and hands them back a couple of frames later, and the same slow cut (bands.rs) and
//! mask (mask.rs) follow them as with planes; the cut is the rectangle of the buffer drawn.

use std::sync::Arc;
use std::time::Instant;

use sugar_ui::look::{Look, Looked, Looks, Rect};

use super::bands::{Probed, Trim};
use super::mask::{CALM, Mask};

/// Once the bars have held still a while, one frame in so many is looked at.
const SPARSE: u32 = 6;

pub struct InPlace {
    looks: Arc<Looks>,
    looked: Looked,
    /// The rectangle of the buffer last drawn, and the buffer's picture it was cut from.
    rect: Rect,
    whole: Rect,
    bars: [f32; 4],
    frames: u32,
    was: Instant,
}

impl InPlace {
    pub fn new(trim: &mut Trim, now: Instant) -> Self {
        trim.watch();
        Self {
            looks: Arc::default(),
            looked: Looked::default(),
            rect: [0; 4],
            whole: [0; 4],
            bars: [0.0; 4],
            frames: 0,
            was: now,
        }
    }

    /// For a frame whose picture is `whole` in its buffer, handed `now`: what came back is looked at, and the
    /// rectangle to draw, its bars, and the lines to read of it (none for a frame left unread, or `unseen`) are
    /// given.
    pub fn frame(
        &mut self,
        (trim, mask): (&mut Trim, &mut Mask),
        whole: Rect,
        full: bool,
        (now, unseen): (Instant, bool),
    ) -> (Rect, [f32; 4], Option<Look>) {
        if self.looks.take(&mut self.looked) {
            let l = &self.looked;
            trim.bands(&Probed(l, 0), full);
            let which = usize::from(l.cut.is_some());
            if l.rect(which) == Some(self.rect) {
                let ms = now.saturating_duration_since(self.was).as_secs_f32() * 1000.0;
                self.was = now;
                self.bars = mask.follow(&Probed(l, which), if full { 0 } else { 16 }, ms);
            }
        }
        let rect = match trim.shown().inside(whole[2], whole[3]) {
            Some([x, y, w, h]) => [whole[0] + x, whole[1] + y, w, h],
            None => whole,
        };
        if rect != self.rect {
            // Another size of stream is a new picture; a new cut keeps the mask over the same rows of the frame.
            self.bars = if whole == self.whole { mask.moved(self.rect, rect) } else { [0.0; 4] };
            (self.rect, self.whole) = (rect, whole);
        }
        self.frames += 1;
        let ask = !unseen && (!trim.settled() || mask.calm() < CALM || self.frames.is_multiple_of(SPARSE));
        let look = ask.then(|| Look { whole, cut: (rect != whole).then_some(rect), to: self.looks.clone() });
        (rect, self.bars, look)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sugar_ui::look::{ACROSS, MIDDLE, WIDE, lines, rows};

    /// What film.wgsl's `look_frame` writes for a picture whose code at each place of the buffer is `at`.
    fn gpu(look: &Look, at: &impl Fn(u32, u32) -> u8) {
        let rows = rows(look.whole, look.cut);
        let mut bytes = vec![0; rows * WIDE];
        for (y, row) in bytes.chunks_mut(WIDE).enumerate() {
            for (x, b) in row.iter_mut().enumerate() {
                let (mut k, n) = (x / ACROSS * rows + y, x % ACROSS);
                let mut r = look.whole;
                if k >= lines(r) {
                    k -= lines(r);
                    r = look.cut.unwrap_or_default();
                }
                let [ox, oy, w, h] = r.map(|v| v as usize);
                let p = if k < h {
                    ((2 * n + 1) * w / 64, k)
                } else if k < h + w {
                    (k - h, (2 * n + 1) * h / 64)
                } else if k < h + w + MIDDLE {
                    let j = k - h - w;
                    (w / 4 + (2 * n + 1) * w / 128, h / 4 + (2 * j + 1) * h / 32)
                } else {
                    continue;
                };
                *b = at((ox + p.0) as u32, (oy + p.1) as u32);
            }
        }
        look.to.put(look.whole, look.cut, &bytes);
    }

    const MS: std::time::Duration = std::time::Duration::from_millis(33);

    /// The first row of the buffer seen: the rectangle drawn less its top bar.
    fn top((rect, bars): (Rect, [f32; 4])) -> f32 {
        rect[1] as f32 + bars[0] * rect[3] as f32
    }

    fn picture(t: u32, x: u32, y: u32) -> u8 {
        let base = if (t / 20) % 2 == 0 { 70 } else { 110 };
        (base + (x * 7 + y * 3 + t * 13) % 120) as u8
    }

    /// Plays `frames` frames of `at(t, x, y)` in a buffer of 640 by 360, read back two frames late as on a phone.
    fn play(frames: u32, at: impl Fn(u32, u32, u32) -> u8) -> Vec<(Rect, [f32; 4])> {
        let start = Instant::now();
        let mut trim = Trim::new("test", "");
        let mut mask = Mask::new("test");
        let mut p = InPlace::new(&mut trim, start);
        let mut flight: Vec<(u32, Look)> = Vec::new();
        let mut shown = Vec::new();
        for t in 0..frames {
            if let Some(i) = flight.iter().position(|(sent, _)| sent + 2 <= t) {
                let (sent, look) = flight.remove(i);
                gpu(&look, &|x, y| at(sent, x, y));
            }
            let now = start + MS * t;
            let (rect, bars, look) = p.frame((&mut trim, &mut mask), [0, 0, 640, 360], false, (now, false));
            flight.extend(look.map(|l| (t, l)));
            shown.push((rect, bars));
        }
        shown
    }

    #[test]
    fn letterbox_bands_are_cut_from_the_buffer_drawn() {
        let got = play(120, |t, x, y| if !(46..314).contains(&y) { 16 } else { picture(t, x, y) });
        let (rect, bars) = got.last().copied().unwrap();
        assert!(rect[1].abs_diff(46) <= 2 && rect[3].abs_diff(268) <= 4, "{rect:?}");
        assert!(bars.iter().all(|b| *b < 0.02), "{bars:?}");
        let mut jumps = got.windows(2).filter(|w| w[0].0 != w[1].0).map(|w| (top(w[0]) - top(w[1])).abs());
        assert!(jumps.all(|d| d < 3.0), "a new cut keeps the picture where it was: {got:?}");
    }

    #[test]
    fn side_bars_are_masked_from_the_lines_read_back() {
        let got = play(10, |t, x, y| if !(80..560).contains(&x) { 16 } else { picture(t, x, y) });
        let bars = got[9].1;
        assert!((bars[2] - 0.125).abs() < 0.01 && (bars[3] - 0.125).abs() < 0.01, "{bars:?}");
    }

    #[test]
    fn picture_growing_into_a_cut_band_is_shown_within_a_few_frames() {
        let got = play(260, |t, x, y| if t < 210 && !(46..314).contains(&y) { 16 } else { picture(t, x, y) });
        assert!(got[209].0[3] < 300, "cut by then: {:?}", got[209]);
        let whole = [0, 0, 640, 360];
        let c = (210..=210 + SPARSE as usize + 2).find(|&t| got[t].0 == whole).expect("shown whole soon");
        assert!((top(got[c - 1]) - top(got[c])).abs() < 3.0, "no jump: {:?}", &got[c - 2..c + 2]);
        assert!(got[c + 1].1[0] > 0.0, "the picture glides out: {:?}", got[c + 1]);
        assert_eq!(got[c + 30].1, [0.0; 4]);
    }

    #[test]
    fn still_bars_are_looked_at_now_and_then() {
        let start = Instant::now();
        let mut trim = Trim::new("test", "");
        let mut mask = Mask::new("test");
        let mut p = InPlace::new(&mut trim, start);
        let at = |x: u32, y: u32| picture(0, x, y);
        let mut asked = 0;
        for t in 0..300 {
            let (_, _, look) = p.frame((&mut trim, &mut mask), [0, 0, 640, 360], false, (start + MS * t, false));
            if let Some(l) = look {
                gpu(&l, &|x, y| at(x + t % 3, y));
                asked += 1;
            }
        }
        assert!(asked < 300 / 2, "{asked}");
    }
}
