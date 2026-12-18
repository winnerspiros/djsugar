//! Where a decoded frame's pixels lie in the bytes a phone's decoder hands over, and their copy into a frame for the
//! screen. Each phone lays them out its own way (rows padded or not, a gap before the colour), told with every frame.

use sugar_ui::VideoFrame;

/// One plane of a frame: where its first sample is, and the bytes on to the next one along a row and down a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plane {
    pub at: usize,
    pub step: usize,
    pub row: usize,
}

/// A frame's brightness plane and its two colour planes, each of those half as wide and half as high.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub luma: Plane,
    pub u: Plane,
    pub v: Plane,
}

impl std::fmt::Display for Layout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { width, height, luma, u, v } = self;
        write!(
            f,
            "{width}x{height}, rows {} bytes apart, the colours from bytes {} and {} on, {} and {} apart in rows of {}",
            luma.row, u.at, v.at, u.step, v.step, u.row
        )
    }
}

/// The frames read: brightness and two colours, as the phone numbers that kind.
const BRIGHT_AND_COLOURS: u32 = 1;

impl Layout {
    /// As the phone describes a frame beside its bytes: words of four bytes, six of the whole and five a plane.
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "phones' decoders tell it"))]
    pub fn told(data: &[u8]) -> Result<Self, String> {
        let word = |n: usize| data.get(n * 4..n * 4 + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        let all: Vec<u32> = (0..21).map(word).collect::<Option<_>>().ok_or("its description is cut short")?;
        let (kind, planes, width, height, depth, held) = (all[0], all[1], all[2], all[3], all[4], all[5]);
        if kind != BRIGHT_AND_COLOURS || planes < 3 {
            return Err(format!("not brightness and two colours (kind {kind}, {planes} planes)"));
        }
        if depth != 8 || held != 8 {
            return Err(format!("{depth} bits a sample in {held}, where 8 are read"));
        }
        let plane = |n: usize, halved: u32| {
            let p = &all[6 + n * 5..11 + n * 5];
            let (step, row) = (p[1] as i32, p[2] as i32);
            if step <= 0 || row <= 0 || p[3] != halved || p[4] != halved {
                return Err(format!("plane {n} steps {step} and {row}, one in {} by {}", p[3], p[4]));
            }
            Ok(Plane { at: p[0] as usize, step: step as usize, row: row as usize })
        };
        Ok(Self { width, height, luma: plane(0, 1)?, u: plane(1, 2)?, v: plane(2, 2)? })
    }

    /// Without a description: rows `stride` bytes apart, the colour after `slice` rows of brightness, its two
    /// planes sample by sample in one (`joined`) or one after the other.
    pub fn guessed(width: u32, height: u32, stride: usize, slice: usize, joined: bool) -> Self {
        let luma = Plane { at: 0, step: 1, row: stride };
        let at = stride * slice;
        let (u, v) = if joined {
            (Plane { at, step: 2, row: stride }, Plane { at: at + 1, step: 2, row: stride })
        } else {
            let half = stride.div_ceil(2);
            (Plane { at, step: 1, row: half }, Plane { at: at + half * slice.div_ceil(2), step: 1, row: half })
        };
        Self { width, height, luma, u, v }
    }

    /// The part of it that is picture, when the decoder's frame is larger: from `left` and `top`, so wide and high.
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "phones' decoders tell it"))]
    pub fn cut(mut self, left: u32, top: u32, width: u32, height: u32) -> Self {
        if width == 0 || height == 0 || left + width > self.width || top + height > self.height {
            return self;
        }
        let (x, y) = (left as usize, top as usize);
        self.luma.at += y * self.luma.row + x * self.luma.step;
        self.u.at += (y / 2) * self.u.row + (x / 2) * self.u.step;
        self.v.at += (y / 2) * self.v.row + (x / 2) * self.v.step;
        (self.width, self.height) = (width, height);
        self
    }

    /// Copies a frame out of the decoder's bytes: whole planes at once where they lie as the screen takes them
    /// (the two colours side by side), else sample by sample. Refused when the bytes stop short of the layout.
    pub fn fill(&self, raw: &[u8], f: &mut VideoFrame) -> Result<(), String> {
        let (w, h) = (self.width as usize, self.height as usize);
        if w == 0 || h == 0 {
            return Err("no picture in it".into());
        }
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let end = |p: Plane, across: usize, down: usize| p.at + p.row * (down - 1) + p.step * (across - 1) + 1;
        let need = end(self.luma, w, h).max(end(self.u, cw, ch)).max(end(self.v, cw, ch));
        if need > raw.len() {
            return Err(format!("{} bytes where its layout takes {need}", raw.len()));
        }
        (f.width, f.height) = (self.width, self.height);
        f.luma.clear();
        if self.luma.step == 1 && self.luma.row >= w {
            f.luma_stride = self.luma.row as u32;
            f.luma.extend_from_slice(&raw[self.luma.at..end(self.luma, w, h)]);
        } else {
            f.luma_stride = self.width;
            f.luma.extend(
                (0..h)
                    .flat_map(|y| (0..w).map(move |x| (x, y)))
                    .map(|(x, y)| raw[self.luma.at + y * self.luma.row + x * self.luma.step]),
            );
        }
        f.chroma.clear();
        if self.u.step == 2 && self.v == (Plane { at: self.u.at + 1, ..self.u }) && self.u.row >= cw * 2 {
            f.chroma_stride = self.u.row as u32;
            f.chroma.extend_from_slice(&raw[self.u.at..end(self.v, cw, ch)]);
        } else {
            f.chroma_stride = (cw * 2) as u32;
            f.chroma.reserve(cw * 2 * ch);
            for y in 0..ch {
                for x in 0..cw {
                    f.chroma.push(raw[self.u.at + y * self.u.row + x * self.u.step]);
                    f.chroma.push(raw[self.v.at + y * self.v.row + x * self.v.step]);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A description as a phone writes it, for a frame of two joined colour planes.
    fn described(width: u32, height: u32, row: u32, colour_at: u32, depth: u32) -> Vec<u8> {
        let planes = [[0, 1, row, 1, 1], [colour_at, 2, row, 2, 2], [colour_at + 1, 2, row, 2, 2], [0; 5]];
        let words = [1, 3, width, height, depth, depth].into_iter().chain(planes.into_iter().flatten());
        words.flat_map(u32::to_le_bytes).collect()
    }

    /// A frame's bytes in `l`, each sample telling its plane and place, and anything between them 255.
    fn bytes(l: &Layout, len: usize) -> Vec<u8> {
        let mut raw = vec![255u8; len];
        let (w, h) = (l.width as usize, l.height as usize);
        for y in 0..h {
            for x in 0..w {
                raw[l.luma.at + y * l.luma.row + x * l.luma.step] = ((x + y * 3) % 100) as u8;
            }
        }
        for y in 0..h.div_ceil(2) {
            for x in 0..w.div_ceil(2) {
                raw[l.u.at + y * l.u.row + x * l.u.step] = 100 + ((x + y * 5) % 50) as u8;
                raw[l.v.at + y * l.v.row + x * l.v.step] = 150 + ((x + y * 7) % 50) as u8;
            }
        }
        raw
    }

    /// What `fill` made of a frame, read back the way the screen reads it: every sample where it belongs.
    fn sound(l: &Layout, f: &VideoFrame) {
        let (w, h) = (l.width as usize, l.height as usize);
        assert_eq!((f.width, f.height), (l.width, l.height));
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1), (w / 2, h / 3)] {
            assert_eq!(f.luma[y * f.luma_stride as usize + x], ((x + y * 3) % 100) as u8, "brightness at {x},{y}");
        }
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        for (x, y) in [(0, 0), (cw - 1, 0), (0, ch - 1), (cw - 1, ch - 1), (cw / 3, ch / 2)] {
            let at = y * f.chroma_stride as usize + x * 2;
            assert_eq!(f.chroma[at], 100 + ((x + y * 5) % 50) as u8, "first colour at {x},{y}");
            assert_eq!(f.chroma[at + 1], 150 + ((x + y * 7) % 50) as u8, "second colour at {x},{y}");
        }
        assert!(f.luma.len() >= f.luma_stride as usize * (h - 1) + w, "brightness short for the screen");
        assert!(f.chroma.len() >= f.chroma_stride as usize * (ch - 1) + cw * 2, "colour short for the screen");
    }

    /// The layouts two phones of one model gave for the same videos, their systems two years apart: one pads
    /// rows and leaves a gap before the colour, the other packs them tight. Sizes are the buffers' own.
    #[test]
    fn frames_as_real_phones_lay_them_out_are_read() {
        let seen: [(u32, u32, u32, u32, usize); 8] = [
            (360, 360, 384, 147_456, 216_552),
            (720, 720, 768, 565_248, 841_680),
            (426, 240, 512, 131_072, 192_426),
            (854, 480, 896, 430_080, 645_078),
            (1280, 720, 1280, 942_080, 1_402_880),
            (720, 720, 720, 518_400, 777_600),
            (426, 240, 426, 102_240, 153_360),
            (854, 480, 854, 409_920, 614_880),
        ];
        for (w, h, row, colour_at, len) in seen {
            let l = Layout::told(&described(w, h, row, colour_at, 8)).expect("a layout");
            let mut f = VideoFrame::default();
            l.fill(&bytes(&l, len), &mut f).unwrap_or_else(|e| panic!("{w}x{h} rows {row}: {e}"));
            sound(&l, &f);
            assert_eq!(f.luma_stride, row, "whole planes are copied as they lie");
        }
    }

    #[test]
    fn colour_planes_one_after_the_other_are_laid_side_by_side() {
        let l = Layout::guessed(322, 182, 336, 192, false);
        let mut f = VideoFrame::default();
        l.fill(&bytes(&l, 336 * 192 + 168 * 96 * 2), &mut f).expect("a frame");
        sound(&l, &f);
        assert_eq!(f.chroma_stride, 322);
        let joined = Layout::guessed(322, 182, 336, 192, true);
        joined.fill(&bytes(&joined, 336 * 192 + 336 * 96), &mut f).expect("a frame");
        sound(&joined, &f);
    }

    #[test]
    fn a_frame_larger_than_its_picture_is_cut_to_it() {
        let whole = Layout::guessed(64, 48, 64, 48, true);
        let raw = bytes(&whole, 64 * 72);
        let cut = whole.cut(8, 4, 40, 30);
        let mut f = VideoFrame::default();
        cut.fill(&raw, &mut f).expect("a frame");
        assert_eq!((f.width, f.height), (40, 30));
        assert_eq!(f.luma[0], 20, "brightness from 8 across, 4 down");
        assert_eq!(f.chroma[0], 114, "colour from 4 across, 2 down");
        assert_eq!(whole.cut(8, 4, 64, 48), whole, "a cut past the frame is not made");
    }

    #[test]
    fn what_cannot_be_read_is_refused_not_guessed() {
        let l = Layout::told(&described(360, 360, 384, 147_456, 8)).expect("a layout");
        let mut f = VideoFrame::default();
        let why = l.fill(&vec![0; 216_551], &mut f).expect_err("a byte short");
        assert!(why.contains("216551") && why.contains("216552"), "{why}");
        assert!(Layout::told(&described(360, 360, 384, 147_456, 10)).is_err(), "ten bits a sample");
        assert!(Layout::told(&[0; 40]).is_err(), "cut short");
        let mut odd = described(360, 360, 384, 147_456, 8);
        odd[0] = 3;
        assert!(Layout::told(&odd).is_err(), "another kind of picture");
    }
}
