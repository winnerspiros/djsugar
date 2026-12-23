//! What every renderer shares: where a frame's time went, the work it sent, and the choices made from what was
//! painted before any GPU is asked.

use crate::paint::{Class, runs};
use crate::{Quad, VideoFrame};

/// Where a frame's time on the CPU went: kept back to the screen's pace, waiting for a picture to draw on,
/// writing the GPU's commands (and sending what they draw), handing them over, and showing the picture.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spent {
    pub paced: std::time::Duration,
    pub acquired: std::time::Duration,
    pub drawn_up: std::time::Duration,
    pub sent: std::time::Duration,
    pub presented: std::time::Duration,
    /// What `drawn_up` went on, told only for a slow frame: comparing with the frame shown, copying pictures,
    /// video, glyphs and shapes to the GPU, readying the glass, writing the commands, and taking in the GPU's times.
    pub drawn: [std::time::Duration; 5],
}

impl Spent {
    /// The time the screen kept the frame waiting.
    pub fn waiting(&self) -> std::time::Duration {
        self.paced + self.acquired
    }

    /// The time the frame was being handed to the GPU.
    pub fn handed(&self) -> std::time::Duration {
        self.drawn_up + self.sent + self.presented
    }
}

/// The work sent to the GPU over the frames drawn since last asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    pub frames: u32,
    pub draws: u32,
    pub passes: u32,
    pub bytes: u64,
    /// Bind groups made.
    pub bound: u32,
}

#[derive(Debug)]
pub struct Pixels<'a> {
    pub bytes: &'a [u8],
    pub stride: usize,
    pub width: u32,
    pub height: u32,
}

/// The GPU's time since last asked, in nanoseconds for drawing, frosting and copying, over so many frames.
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuWork {
    pub frames: u32,
    pub ns: [u64; 3],
}

/// The part of a screen of `size` that `quads` cover, padded as the shader pads them, in whole pixels.
pub(crate) fn small_rect(quads: &[Quad], (w, h): (u32, u32)) -> [u32; 4] {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for q in quads {
        let pad = 1.0 + q.soft;
        let [x, y, qw, qh] = q.rect;
        (x0, y0) = (x0.min(x - pad), y0.min(y - pad));
        (x1, y1) = (x1.max(x + qw + pad), y1.max(y + qh + pad));
    }
    let (x0, y0) = ((x0.max(0.0) as u32).min(w), (y0.max(0.0) as u32).min(h));
    let (x1, y1) = ((x1.max(0.0).ceil() as u32).min(w), (y1.max(0.0).ceil() as u32).min(h));
    [x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)]
}

/// The one stretch of shapes that are the music's pictures, when all of them lie together in one span.
pub(crate) fn scenes_together(
    quads: &[Quad],
    spans: impl Iterator<Item = std::ops::Range<u32>>,
) -> Option<std::ops::Range<u32>> {
    let is_scene = |q: &Quad| matches!(runs(std::slice::from_ref(q), 0..1).next(), Some((Class::Scene(_), _)));
    let first = quads.iter().position(is_scene)?;
    let last = quads.iter().rposition(is_scene)?;
    let together = quads[first..=last].iter().all(is_scene);
    let (first, last) = (first as u32, last as u32 + 1);
    let mut spans = spans;
    (together && spans.any(|q| q.start <= first && last <= q.end)).then_some(first..last)
}

/// The runs of `now` that differ from `was`, widened to whole words as a copy into a buffer wants them. Runs
/// closer than a few blocks are sent as one: a write costs more than the bytes between them.
pub(crate) fn changed(was: &[u8], now: &[u8]) -> Vec<std::ops::Range<usize>> {
    const STEP: usize = 64;
    const GAP: usize = 4 * STEP;
    let common = was.len().min(now.len());
    let mut runs: Vec<std::ops::Range<usize>> = Vec::new();
    fn join(runs: &mut Vec<std::ops::Range<usize>>, r: std::ops::Range<usize>) {
        match runs.last_mut() {
            Some(last) if r.start - last.end < GAP => last.end = r.end,
            _ => runs.push(r),
        }
    }
    let mut at = 0;
    while at < common {
        let end = (at + STEP).min(common);
        if was[at..end] != now[at..end] {
            let first = (at..end).find(|&i| was[i] != now[i]).unwrap_or(at);
            let last = (at..end).rev().find(|&i| was[i] != now[i]).map_or(end, |i| i + 1);
            join(&mut runs, first..last);
        }
        at = end;
    }
    if now.len() > common {
        join(&mut runs, common..now.len());
    }
    for r in &mut runs {
        *r = r.start / 4 * 4..(r.end.div_ceil(4) * 4).min(now.len());
    }
    runs
}

pub(crate) fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// Mixes `bytes` into the running fingerprint `h`.
pub(crate) fn mix(h: &mut u64, bytes: &[u8]) {
    // Four independent lanes over 32-byte blocks: the multiplies overlap instead of waiting on each other, which
    // matters as every frame's shapes are fingerprinted whole.
    let (blocks, tail) = bytes.as_chunks::<32>();
    let mut lanes = [*h, h.rotate_left(16), h.rotate_left(32), h.rotate_left(48)];
    for b in blocks {
        for (l, w) in lanes.iter_mut().zip(b.as_chunks::<8>().0) {
            *l = (*l ^ u64::from_le_bytes(*w)).wrapping_mul(0x100_0000_01b3).rotate_left(29);
        }
    }
    *h = lanes.iter().fold(lanes[0], |a, l| a.rotate_left(17) ^ l.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let (words, rest) = tail.as_chunks::<8>();
    for w in words {
        *h = (*h ^ u64::from_le_bytes(*w)).wrapping_mul(0x100_0000_01b3).rotate_left(29);
    }
    for &b in rest {
        *h = (*h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
    }
    *h ^= bytes.len() as u64;
}

/// Why a frame is drawn, as its place in the counts of frames: 0 when the screen already shows it and it is kept.
/// A video's new picture is drawn though nothing painted changed: it is the picture itself that moved.
pub(crate) fn why_drawn(new_screen: bool, uploads: bool, video: bool, same: bool) -> usize {
    match (new_screen, uploads, video, same) {
        (true, ..) => 1,
        (_, true, ..) => 2,
        (_, _, true, _) => 4,
        (.., false) => 3,
        _ => 0,
    }
}

/// How many times smaller each way a video's haze is than its picture, as `HAZE` in film.wgsl.
pub(crate) const HAZE: u32 = 8;

/// What film.wgsl is told of a picture besides its size: 0 for 8-bit video as phones have always shown it (the
/// shader's first path, untouched); else bits: 1 always, 2 the 10 bits low in the word, 4 BT.2020, 8 PQ, 16 HLG,
/// 32 two bytes a sample.
fn kind(f: &VideoFrame) -> f32 {
    use crate::hdr::Transfer;
    let c = f.colours;
    if f.sample != 2 && !c.wide && c.transfer == Transfer::Sdr {
        return 0.0;
    }
    let deep = f.sample == 2;
    let transfer = match c.transfer {
        Transfer::Sdr => 0,
        Transfer::Pq => 8,
        Transfer::Hlg => 16,
    };
    (1 | u32::from(deep && f.low) << 1 | u32::from(c.wide) << 2 | transfer | u32::from(deep) << 5) as f32
}

/// A video layer's line of `sizes` in film.wgsl: its size, kind and peak.
pub(crate) fn told(f: &VideoFrame) -> [f32; 4] {
    [f.width as f32, f.height as f32, kind(f), f.colours.peak_nits()]
}

/// The room the videos' pictures are to be made anew with, and whether 10-bit, given the room had: none while
/// it holds them. With no video they shrink to a texel's worth, as a 4K video's are over 100 MB.
pub(crate) fn video_room(videos: &[Option<VideoFrame>; 2], had: (u32, u32), deep: bool) -> Option<((u32, u32), bool)> {
    let (w, h) = videos.iter().flatten().fold((0, 0), |(w, h), f| (w.max(f.width), h.max(f.height)));
    let deeper = !deep && videos.iter().flatten().any(|f| f.sample == 2);
    let grown = w > had.0 || h > had.1 || deeper;
    let gone = w == 0 && had != (HAZE, HAZE);
    // A multiple of the haze's own texel, so that the two map onto each other exactly.
    let size = (w.next_multiple_of(64).max(HAZE), h.next_multiple_of(64).max(HAZE));
    (grown || gone).then_some((size, !gone && (deep || deeper)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_videos_new_picture_is_drawn_though_nothing_painted_changed() {
        assert_eq!(why_drawn(false, false, false, true), 0, "the screen shows it already: kept");
        assert_eq!(why_drawn(false, false, true, true), 4);
        assert_eq!(why_drawn(false, false, true, false), 4, "counted as the video's, changed or not");
        assert_eq!(why_drawn(false, false, false, false), 3);
        assert_eq!(why_drawn(false, true, true, true), 2);
        assert_eq!(why_drawn(true, true, true, false), 1);
    }

    #[test]
    fn only_the_words_that_changed_are_sent_again() {
        let spans = |was: &[u8], now: &[u8]| -> Vec<(usize, usize)> {
            changed(was, now).into_iter().map(|r| (r.start, r.end)).collect()
        };
        let was: Vec<u8> = (0..200u8).collect();
        assert_eq!(spans(&was, &was), [], "nothing changed, nothing sent");
        let mut now = was.clone();
        now[130] ^= 1;
        assert_eq!(spans(&was, &now), [(128, 132)]);
        now[5] ^= 1;
        assert_eq!(spans(&was, &now), [(4, 132)], "near changes go as one");
        assert_eq!(spans(&was, &was[..100]), [], "fewer shapes: those left are there already");
        let longer: Vec<u8> = (0..208u8).collect();
        assert_eq!(spans(&was, &longer), [(200, 208)], "more shapes: the new ones alone");
        assert_eq!(spans(&[], &longer), [(0, 208)]);
        let far: Vec<u8> = (0..4000).map(|n| n as u8).collect();
        let mut moved = far.clone();
        moved[10] ^= 1;
        moved[3000] ^= 1;
        assert_eq!(spans(&far, &moved), [(8, 12), (3000, 3004)], "a change at each end sends two words, not the page");
    }
}
