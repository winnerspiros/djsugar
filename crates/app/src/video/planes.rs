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
    /// Bytes a sample: 1, or 2 for 10 bits held in a 16-bit word.
    pub sample: usize,
    /// With 2 bytes a sample, the 10 bits are the low ones (planar 10-bit) rather than the high ones (P010).
    pub low: bool,
}

impl std::fmt::Display for Layout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { width, height, luma, u, v, sample, low } = self;
        write!(
            f,
            "{width}x{height}, rows {} bytes apart, the colours from bytes {} and {} on, {} and {} apart in rows of {}",
            luma.row, u.at, v.at, u.step, v.step, u.row
        )?;
        match (sample, low) {
            (1, _) => Ok(()),
            (_, false) => write!(f, ", 10 bits a sample high in 16 (P010)"),
            (_, true) => write!(f, ", 10 bits a sample low in 16"),
        }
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
        let sample = match (depth, held) {
            (8, 8) => 1,
            (10, 16) => 2,
            _ => return Err(format!("{depth} bits a sample in {held}, where 8 in 8 or 10 in 16 are read")),
        };
        let plane = |n: usize, halved: u32| {
            let p = &all[6 + n * 5..11 + n * 5];
            let (step, row) = (p[1] as i32, p[2] as i32);
            if step <= 0 || row <= 0 || p[3] != halved || p[4] != halved {
                return Err(format!("plane {n} steps {step} and {row}, one in {} by {}", p[3], p[4]));
            }
            Ok(Plane { at: p[0] as usize, step: step as usize, row: row as usize })
        };
        let (luma, u, v) = (plane(0, 1)?, plane(1, 2)?, plane(2, 2)?);
        // Android's P010 keeps the two colours side by side with the bits high in each word; decoders that hand
        // the colours in planes of their own (software ones) keep them low, as FFmpeg's 10-bit planar layouts do.
        let low = sample == 2 && !(u.step == 4 && v.at == u.at + 2);
        Ok(Self { width, height, luma, u, v, sample, low })
    }

    /// Without a description: rows `stride` bytes apart, the colour after `slice` rows of brightness, its two
    /// planes sample by sample in one (`joined`) or one after the other.
    #[cfg(test)]
    pub fn guessed(width: u32, height: u32, stride: usize, slice: usize, joined: bool) -> Self {
        Self::guessed_in(width, height, stride, slice, joined, 1)
    }

    /// As `guessed`, for `sample` bytes a sample (2: P010 when `joined`, else 10 bits low in 16), `stride` in bytes.
    pub fn guessed_in(width: u32, height: u32, stride: usize, slice: usize, joined: bool, sample: usize) -> Self {
        let b = sample;
        let luma = Plane { at: 0, step: b, row: stride };
        let at = stride * slice;
        let (u, v) = if joined {
            (Plane { at, step: 2 * b, row: stride }, Plane { at: at + b, step: 2 * b, row: stride })
        } else {
            let half = (stride / b).div_ceil(2) * b;
            (Plane { at, step: b, row: half }, Plane { at: at + half * slice.div_ceil(2), step: b, row: half })
        };
        Self { width, height, luma, u, v, sample, low: sample == 2 && !joined }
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
        let b = self.sample.max(1);
        let end = |p: Plane, across: usize, down: usize| p.at + p.row * (down - 1) + p.step * (across - 1) + b;
        let need = end(self.luma, w, h).max(end(self.u, cw, ch)).max(end(self.v, cw, ch));
        if need > raw.len() {
            return Err(format!("{} bytes where its layout takes {need}", raw.len()));
        }
        (f.width, f.height) = (self.width, self.height);
        (f.sample, f.low) = (b as u8, self.low);
        f.luma.clear();
        if self.luma.step == b && self.luma.row >= w * b {
            f.luma_stride = self.luma.row as u32;
            f.luma.extend_from_slice(&raw[self.luma.at..end(self.luma, w, h)]);
        } else {
            f.luma_stride = (w * b) as u32;
            f.luma.reserve(w * b * h);
            for y in 0..h {
                for x in 0..w {
                    let at = self.luma.at + y * self.luma.row + x * self.luma.step;
                    f.luma.extend_from_slice(&raw[at..at + b]);
                }
            }
        }
        f.chroma.clear();
        if self.u.step == 2 * b && self.v == (Plane { at: self.u.at + b, ..self.u }) && self.u.row >= cw * 2 * b {
            f.chroma_stride = self.u.row as u32;
            f.chroma.extend_from_slice(&raw[self.u.at..end(self.v, cw, ch)]);
        } else {
            f.chroma_stride = (cw * 2 * b) as u32;
            self.join_colours(raw, &mut f.chroma, (cw, ch));
        }
        Ok(())
    }

    /// The two colour planes side by side, sample by sample, in rows with no gap: a row at a time where each
    /// plane's samples lie next to each other (separate planes, as most phones give), else sample by sample.
    fn join_colours(&self, raw: &[u8], out: &mut Vec<u8>, (cw, ch): (usize, usize)) {
        let b = self.sample.max(1);
        out.resize(cw * 2 * b * ch, 0);
        let packed = self.u.step == b && self.v.step == b;
        for (y, dst) in out.chunks_exact_mut(cw * 2 * b).enumerate() {
            let (u, v) = (self.u.at + y * self.u.row, self.v.at + y * self.v.row);
            match (packed, b) {
                (true, 1) => interleave::<1>(dst, &raw[u..u + cw], &raw[v..v + cw]),
                (true, 2) => interleave::<2>(dst, &raw[u..u + cw * 2], &raw[v..v + cw * 2]),
                _ => {
                    for (x, pair) in dst.chunks_exact_mut(2 * b).enumerate() {
                        let (u, v) = (u + x * self.u.step, v + x * self.v.step);
                        pair[..b].copy_from_slice(&raw[u..u + b]);
                        pair[b..].copy_from_slice(&raw[v..v + b]);
                    }
                }
            }
        }
    }
}

/// `u` and `v`, samples of `B` bytes, taken in turn into `dst`.
fn interleave<const B: usize>(dst: &mut [u8], u: &[u8], v: &[u8]) {
    let (u, v) = (u.as_chunks::<B>().0, v.as_chunks::<B>().0);
    for ((pair, u), v) in dst.chunks_exact_mut(2 * B).zip(u).zip(v) {
        pair[..B].copy_from_slice(u);
        pair[B..].copy_from_slice(v);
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

    /// Every sample read one at a time where the layout puts it: what `fill` must give, however it copies.
    fn one_by_one(l: &Layout, raw: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let (w, h, b) = (l.width as usize, l.height as usize, l.sample.max(1));
        let at = |p: Plane, x: usize, y: usize| &raw[p.at + y * p.row + x * p.step..][..b];
        let luma = (0..h).flat_map(|y| (0..w).flat_map(move |x| at(l.luma, x, y).to_vec())).collect();
        let chroma = (0..h.div_ceil(2))
            .flat_map(|y| (0..w.div_ceil(2)).flat_map(move |x| [at(l.u, x, y), at(l.v, x, y)].concat()))
            .collect();
        (luma, chroma)
    }

    #[test]
    fn rows_copied_whole_hold_the_same_samples_as_read_one_by_one() {
        for (w, h) in [(64, 48), (33, 17), (1, 1)] {
            for sample in [1, 2] {
                for (stride, joined) in [(w * sample, false), (w * sample + 24, false), (w * sample + 8, true)] {
                    let l = Layout::guessed_in(w as u32, h as u32, stride, h, joined, sample);
                    let len = stride * h + stride * h.div_ceil(2) * 2 + 64;
                    let raw: Vec<u8> = (0..len).map(|i| (i * 7 % 251) as u8).collect();
                    let cuts =
                        [l, l.cut(1, 1, (w as u32).saturating_sub(2).max(1), (h as u32).saturating_sub(2).max(1))];
                    for l in cuts {
                        let mut f = VideoFrame::default();
                        l.fill(&raw, &mut f).expect("a frame");
                        let (luma, chroma) = one_by_one(&l, &raw);
                        let rows = |bytes: &[u8], stride: u32, row: usize, n: usize| {
                            bytes.chunks(stride as usize).take(n).flat_map(|r| r[..row].to_vec()).collect::<Vec<u8>>()
                        };
                        let (lw, lh) = (l.width as usize, l.height as usize);
                        assert_eq!(
                            rows(&f.luma, f.luma_stride, lw * sample, lh),
                            luma,
                            "{w}x{h} {sample} {stride} {joined}"
                        );
                        let (cw, ch) = (lw.div_ceil(2), lh.div_ceil(2));
                        assert_eq!(
                            rows(&f.chroma, f.chroma_stride, cw * 2 * sample, ch),
                            chroma,
                            "{w}x{h} {sample} {stride} {joined}"
                        );
                    }
                }
            }
        }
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
        assert!(Layout::told(&described(360, 360, 384, 147_456, 12)).is_err(), "twelve bits a sample");
        assert!(Layout::told(&[0; 40]).is_err(), "cut short");
        let mut odd = described(360, 360, 384, 147_456, 8);
        odd[0] = 3;
        assert!(Layout::told(&odd).is_err(), "another kind of picture");
    }

    /// A P010 description as a phone writes it: 10 bits in 16, rows of `row` bytes, the colours side by side.
    fn described_p010(width: u32, height: u32, row: u32, colour_at: u32) -> Vec<u8> {
        let planes = [[0, 2, row, 1, 1], [colour_at, 4, row, 2, 2], [colour_at + 2, 4, row, 2, 2], [0; 5]];
        let words = [1, 3, width, height, 10, 16].into_iter().chain(planes.into_iter().flatten());
        words.flat_map(u32::to_le_bytes).collect()
    }

    /// A made 10-bit frame: brightness a grey ramp from black (64) to peak (940), colours the three BT.2020
    /// primaries' codes in turn, every word written as `place` puts its 10 bits (high for P010, low else).
    fn ten_bit(l: &Layout, len: usize, low: bool) -> (Vec<u8>, Vec<u16>, Vec<[u16; 2]>) {
        let put = |raw: &mut Vec<u8>, at: usize, code: u16| {
            let word = if low { code } else { code << 6 };
            raw[at..at + 2].copy_from_slice(&word.to_le_bytes());
        };
        let mut raw = vec![0xffu8; len];
        let (w, h) = (l.width as usize, l.height as usize);
        let ramp: Vec<u16> = (0..w).map(|x| (64 + x * 876 / (w - 1)) as u16).collect();
        // Cb and Cr of BT.2020 red, green and blue at 10 bits in the studio range (from BT.2100's coefficients).
        let bars = [[387u16, 960], [189, 100], [960, 476]];
        for y in 0..h {
            for (x, &code) in ramp.iter().enumerate() {
                put(&mut raw, l.luma.at + y * l.luma.row + x * l.luma.step, code);
            }
        }
        for y in 0..h.div_ceil(2) {
            for x in 0..w.div_ceil(2) {
                let [cb, cr] = bars[x % 3];
                put(&mut raw, l.u.at + y * l.u.row + x * l.u.step, cb);
                put(&mut raw, l.v.at + y * l.v.row + x * l.v.step, cr);
            }
        }
        (raw, ramp, bars.to_vec())
    }

    fn word(b: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([b[at], b[at + 1]])
    }

    #[test]
    fn ten_bit_frames_are_taken_as_16_bit_words_untouched() {
        // P010 as a phone's hardware decoder hands it: rows padded to 512 bytes, the colours after 256 rows.
        let l = Layout::told(&described_p010(200, 120, 512, 512 * 128)).expect("a P010 layout");
        assert_eq!((l.sample, l.low), (2, false));
        assert!(l.to_string().contains("P010"), "{l}");
        let (raw, ramp, bars) = ten_bit(&l, 512 * 128 + 512 * 64, false);
        let mut f = VideoFrame::default();
        l.fill(&raw, &mut f).expect("a frame");
        assert_eq!((f.sample, f.low, f.luma_stride, f.chroma_stride), (2, false, 512, 512), "copied as they lie");
        for x in [0, 1, 99, 199] {
            assert_eq!(word(&f.luma, 37 * 512 + x * 2) >> 6, ramp[x], "brightness at {x}");
        }
        assert_eq!(ramp[0], 64);
        assert_eq!(ramp[199], 940);
        for x in 0..6 {
            let at = 11 * 512 + x * 4;
            assert_eq!([word(&f.chroma, at) >> 6, word(&f.chroma, at + 2) >> 6], bars[x % 3], "colour at {x}");
        }
        // The same picture from a software decoder's three planes, 10 bits low in each word, cut odd.
        let l = Layout::guessed_in(200, 120, 400, 120, false, 2);
        assert_eq!((l.sample, l.low), (2, true));
        let (raw, ramp, bars) = ten_bit(&l, 400 * 120 + 200 * 60 * 2, true);
        let cut = l.cut(2, 2, 150, 101);
        cut.fill(&raw, &mut f).expect("a frame");
        assert_eq!((f.width, f.height, f.luma_stride, f.chroma_stride), (150, 101, 400, 300));
        assert_eq!(word(&f.luma, 100 * 400 + 149 * 2), ramp[151]);
        assert_eq!([word(&f.chroma, 50 * 300), word(&f.chroma, 50 * 300 + 2)], bars[1], "colour from 1 across");
        assert_eq!(f.chroma.len(), 300 * 51);
        let short = l.fill(&raw[..raw.len() - 1], &mut f).expect_err("a byte short");
        assert!(short.contains("bytes where"), "{short}");
    }
}
