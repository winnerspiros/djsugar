//! The black bars of a picture drawn in place, which the CPU never reads: the GPU reads the lines bars are looked
//! for on (look.rs in the ui) and hands them back a couple of frames later, and the same slow cut (bands.rs) and
//! mask (mask.rs) follow them as with planes; the cut is the rectangle of the buffer drawn.

use std::sync::Arc;
use std::time::{Duration, Instant};

use sugar_ui::look::{Look, Looked, Looks, Part, Rect};

use super::bands::{Probed, Trim, side};
use super::mask::{CALM, Mask};

/// Lines read beyond each edge of the bars once they hold still, in the bar, so picture growing into it is seen.
const OUT: u32 = 4;
/// Lines read inside that edge, in the picture, so a bar growing wider is seen.
const IN: u32 = 8;
/// Lines read inside a band cut: past the few the cut may leave dark (`SOFT` in bands.rs).
const PAST: u32 = 3;
/// Frames between two reads of every line while the bars hold still: lest strips miss what moved far.
const BACKSTOP: u32 = 60;
/// A picture drawn less tall on the screen than this, in pixels, shows its bars too small to matter.
const TINY: u32 = 160;
/// How long how tall it was drawn is believed with no draw told since.
const DRAWN: Duration = Duration::from_millis(500);

pub struct InPlace {
    looks: Arc<Looks>,
    looked: Looked,
    /// The rectangle of the buffer last drawn, and the buffer's picture it was cut from.
    rect: Rect,
    whole: Rect,
    bars: [f32; 4],
    /// Frames since every line was last read.
    strips: u32,
    was: Instant,
    /// How tall the picture was last drawn on the screen, and when that was told.
    tall: Option<(u32, Instant)>,
}

/// Spans of thin strips about bars `bar` lines in from each edge: `out` lines in the bar, `inside` in the picture.
fn strips(rect: Rect, bar: [u32; 4], inside: u32) -> Part {
    let spans = bar.map(|b| {
        let out = b.min(OUT);
        [b - out, out + inside]
    });
    Part { rect, spans }
}

/// The band cut at each side, top, foot, left and right, of `whole` to leave `rect`.
fn rect_band(rect: Rect, whole: Rect) -> [u32; 4] {
    [
        rect[1].saturating_sub(whole[1]),
        (whole[1] + whole[3]).saturating_sub(rect[1] + rect[3]),
        rect[0].saturating_sub(whole[0]),
        (whole[0] + whole[2]).saturating_sub(rect[0] + rect[2]),
    ]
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
            strips: 0,
            was: now,
            tall: None,
        }
    }

    /// For a frame whose picture is `whole` in its buffer, handed `now`: what came back is looked at, and the
    /// rectangle to draw, its bars, and the lines to read of it (none for a frame `unseen` or drawn tiny) are
    /// given.
    pub fn frame(
        &mut self,
        (trim, mask): (&mut Trim, &mut Mask),
        whole: Rect,
        full: bool,
        (now, unseen): (Instant, bool),
    ) -> (Rect, [f32; 4], Look) {
        let black = if full { 0 } else { 16 };
        if self.looks.take(&mut self.looked) {
            let l = &self.looked;
            if l.whole.lines() > 0 {
                let probe = Probed(l, 0, black);
                trim.bands(&probe, full);
                // Picture from the first line read in a band cut: how far it goes is only seen with every line read.
                let ends = [(true, false), (true, true), (false, false), (false, true)];
                let unsure = (0..4).any(|i| {
                    let [start, count] = l.whole.spans[i];
                    start > 0
                        && count > 0
                        && count < OUT + PAST + 1
                        && side(&probe, ends[i].0, ends[i].1, black).run == start
                });
                if unsure {
                    self.strips = BACKSTOP;
                }
            }
            let which = usize::from(l.cut.is_some());
            if l.part(which).is_some_and(|p| p.rect == self.rect && p.lines() > 0) {
                let ms = now.saturating_duration_since(self.was).as_secs_f32() * 1000.0;
                self.was = now;
                let probe = Probed(l, which, black);
                mask.doubt(trim.whole());
                self.bars = mask.follow(&probe, black, ms);
                // A side dark all through its strip may be a bar grown past it: every line is read next.
                let ends = [(true, false), (true, true), (false, false), (false, true)];
                let spans = l.part(which).map_or([[0; 2]; 4], |p| p.spans);
                let past = (0..4).any(|i| {
                    let [start, count] = spans[i];
                    count > 0 && count < IN + OUT + 1 && side(&probe, ends[i].0, ends[i].1, black).run >= start + count
                });
                if past {
                    self.strips = BACKSTOP;
                }
            }
        }
        let rect = match trim.shown().inside(whole[2], whole[3]) {
            Some([x, y, w, h]) => [whole[0] + x, whole[1] + y, w, h],
            None => whole,
        };
        if rect != self.rect {
            // Another size of stream is a new picture; a new cut keeps the mask over the same rows of the frame.
            self.bars = if whole == self.whole { mask.moved(self.rect, rect) } else { [0.0; 4] };
            (self.rect, self.whole, self.strips) = (rect, whole, BACKSTOP);
        }
        let tallest = self.looks.tallest();
        if tallest > 0 {
            self.tall = Some((tallest, now));
        }
        let tiny = self.tall.is_some_and(|(px, at)| px < TINY && now.saturating_duration_since(at) < DRAWN);
        let none = Part::default();
        let (whole_part, cut_part) = if unseen || tiny {
            (none, None)
        } else if trim.settled() && mask.calm() >= CALM && self.strips < BACKSTOP {
            self.strips += 1;
            let lens = [rect[3], rect[3], rect[2], rect[2]];
            let goal = mask.goal();
            let masked = strips(rect, std::array::from_fn(|i| (goal[i] * lens[i] as f32).round() as u32), IN);
            if rect == whole {
                (masked, None)
            } else {
                let band = rect_band(rect, whole);
                let cut = strips(whole, band, PAST);
                // A side with no band cut has nothing to see in the whole picture.
                let spans = std::array::from_fn(|i| if band[i] == 0 { [0, 0] } else { cut.spans[i] });
                (Part { rect: whole, spans }, Some(masked))
            }
        } else {
            self.strips = 0;
            (Part::all(whole), (rect != whole).then(|| Part::all(rect)))
        };
        (rect, self.bars, Look { whole: whole_part, cut: cut_part, to: self.looks.clone() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sugar_ui::look::{ACROSS, MIDDLE, WIDE};

    /// What film.wgsl's `look_frame` writes for a picture whose code at each place of the buffer is `at`.
    fn gpu(look: &Look, at: &impl Fn(u32, u32) -> u8) {
        let rows = look.rows();
        if rows == 0 {
            return;
        }
        let mut bytes = vec![0; rows * WIDE];
        for (y, row) in bytes.chunks_mut(WIDE).enumerate() {
            for (x, b) in row.iter_mut().enumerate() {
                let (mut k, n) = (x / ACROSS * rows + y, x % ACROSS);
                let mut p = look.whole;
                if k >= p.lines() {
                    k -= p.lines();
                    p = look.cut.unwrap_or_default();
                }
                if k >= p.lines() {
                    continue;
                }
                let [ox, oy, w, h] = p.rect.map(|v| v as usize);
                let sp = p.spans.map(|s| s.map(|v| v as usize));
                let mut side = 4;
                for (i, [_, count]) in sp.iter().enumerate() {
                    if k < *count {
                        side = i;
                        break;
                    }
                    k -= count;
                }
                let along = |len: usize| (2 * n + 1) * len / 64;
                let q = match side {
                    0 => (along(w), sp[0][0] + k),
                    1 => (along(w), h - 1 - (sp[1][0] + k)),
                    2 => (sp[2][0] + k, along(h)),
                    3 => (w - 1 - (sp[3][0] + k), along(h)),
                    _ if k < MIDDLE => (w / 4 + (2 * n + 1) * w / 128, h / 4 + (2 * k + 1) * h / 32),
                    _ => continue,
                };
                *b = at((ox + q.0) as u32, (oy + q.1) as u32);
            }
        }
        look.to.put(look.whole, look.cut, &bytes);
    }

    const MS: Duration = Duration::from_millis(33);

    /// The first row of the buffer seen: the rectangle drawn less its top bar.
    fn top((rect, bars): (Rect, [f32; 4])) -> f32 {
        rect[1] as f32 + bars[0] * rect[3] as f32
    }

    fn picture(t: u32, x: u32, y: u32) -> u8 {
        let base = if t < 100 && (t / 20) % 2 == 1 { 110 } else { 70 };
        (base + (x * 7 + y * 3 + t * 13) % 120) as u8
    }

    /// Plays `frames` frames of `at(t, x, y)` in a buffer of 640 by 360, read back two frames late as on a phone;
    /// gives what was shown and the texels read for each frame.
    fn play(frames: u32, at: impl Fn(u32, u32, u32) -> u8) -> Vec<(Rect, [f32; 4], usize)> {
        let start = Instant::now();
        let mut trim = Trim::new("test", "");
        let mut mask = Mask::new("test");
        let mut p = InPlace::new(&mut trim, start);
        let mut flight: Vec<(u32, Look)> = Vec::new();
        let mut shown = Vec::new();
        for t in 0..frames {
            while let Some(i) = flight.iter().position(|(sent, _)| sent + 2 <= t) {
                let (sent, look) = flight.remove(i);
                gpu(&look, &|x, y| at(sent, x, y));
            }
            p.looks.drawn(720.0);
            let (rect, bars, look) = p.frame((&mut trim, &mut mask), [0, 0, 640, 360], false, (start + MS * t, false));
            let texels = (look.whole.lines() + look.cut.map_or(0, |c| c.lines())) * ACROSS;
            flight.push((t, look));
            shown.push((rect, bars, texels));
        }
        shown
    }

    fn letterbox(t: u32, x: u32, y: u32) -> u8 {
        if !(46..314).contains(&y) { 16 } else { picture(t, x, y) }
    }

    #[test]
    fn letterbox_bands_are_cut_from_the_buffer_drawn() {
        let got = play(120, letterbox);
        let (rect, bars, _) = got.last().copied().unwrap();
        assert!(rect[1].abs_diff(46) <= 2 && rect[3].abs_diff(268) <= 4, "{rect:?}");
        assert!(bars.iter().all(|b| *b < 0.02), "{bars:?}");
        let tops: Vec<_> = got.iter().map(|g| (g.0, top((g.0, g.1)))).collect();
        // The cut is shown from a cut of scene, before the mask is sure of the bars: one jump there at most.
        let jumps = tops.windows(2).filter(|w| (w[0].1 - w[1].1).abs() >= 3.0).count();
        assert!(jumps <= 1, "{jumps} jumps: {got:?}");
    }

    #[test]
    fn side_bars_are_masked_from_the_lines_read_back() {
        let got = play(10, |t, x, y| if !(80..560).contains(&x) { 16 } else { picture(t, x, y) });
        let (rect, bars) = (got[9].0, got[9].1);
        let masked = (bars[2] - 0.125).abs() < 0.01 && (bars[3] - 0.125).abs() < 0.01;
        assert!(masked || (rect[0].abs_diff(80) <= 2 && rect[2].abs_diff(480) <= 4), "{rect:?} {bars:?}");
    }

    #[test]
    fn once_still_only_thin_strips_are_read_with_every_line_now_and_then() {
        let got = play(400, letterbox);
        let late = &got[200..400];
        let thin = late.iter().filter(|g| g.2 <= 2048).count();
        assert!(thin >= 190, "{thin} of 200 thin: {:?}", late.iter().map(|g| g.2).collect::<Vec<_>>());
        assert!(late.iter().any(|g| g.2 > 10_000), "every line is read now and then");
        assert!(late.iter().all(|g| g.2 > 0), "some lines are read every frame");
    }

    #[test]
    fn picture_growing_into_a_cut_band_is_shown_within_a_few_frames() {
        let got = play(400, |t, x, y| if t < 300 { letterbox(t, x, y) } else { picture(t, x, y) });
        assert!(got[299].0[3] < 300 && got[250..300].iter().any(|g| g.2 <= 2048), "cut and thin: {:?}", got[299]);
        let whole = [0, 0, 640, 360];
        let c = (300..=304).find(|&t| got[t].0 == whole).expect("shown whole within the readback");
        let s = |g: &(Rect, [f32; 4], usize)| (g.0, g.1);
        assert!((top(s(&got[c - 1])) - top(s(&got[c]))).abs() < 3.0, "no jump: {:?}", &got[c - 2..c + 2]);
        assert!(got[c + 3].1[0] > 0.0 && got[c + 3].1[0] < got[c].1[0], "the picture glides out: {:?}", &got[c..c + 5]);
        assert_eq!(got[c + 30].1, [0.0; 4]);
    }

    #[test]
    fn bars_appearing_after_none_were_found_need_cuts_of_scene() {
        // No bands decided: bars that come later are believed only pure black, past two cuts of scene.
        let lit = |t: u32| if t >= 300 && (t / 40) % 2 == 1 { 40 } else { 0 };
        let got = play(600, |t, x, y| match x {
            x if t >= 300 && !(80..560).contains(&x) => 16,
            _ => picture(t, x, y).saturating_add(lit(t)),
        });
        assert!(got[250..300].iter().any(|g| g.2 <= 2048), "thin by then");
        assert_eq!(got[340].1, [0.0; 4], "not after a second alone");
        let bars = got[590].1;
        assert!((bars[2] - 0.125).abs() < 0.01 && (bars[3] - 0.125).abs() < 0.01, "{bars:?}");
    }

    #[test]
    fn a_picture_drawn_tiny_or_unseen_has_no_lines_read() {
        let start = Instant::now();
        let mut trim = Trim::new("test", "");
        let mut mask = Mask::new("test");
        let mut p = InPlace::new(&mut trim, start);
        p.looks.drawn(90.0);
        let (_, _, look) = p.frame((&mut trim, &mut mask), [0, 0, 640, 360], false, (start, false));
        assert_eq!(look.rows(), 0);
        p.looks.drawn(400.0);
        let (_, _, look) = p.frame((&mut trim, &mut mask), [0, 0, 640, 360], false, (start + MS, false));
        assert!(look.rows() > 0);
        let (_, _, look) = p.frame((&mut trim, &mut mask), [0, 0, 640, 360], false, (start + MS * 2, true));
        assert_eq!(look.rows(), 0);
    }
}
