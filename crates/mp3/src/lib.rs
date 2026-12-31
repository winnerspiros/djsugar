//! DJ Sugar's own MP3 encoder: MPEG-1 Layer III, constant bitrate, joint stereo, noise kept under what is heard,
//! short windows for hits and bits saved from easy frames for hard ones. [`Mp3Writer`] takes 32, 44.1 or 48 kHz and
//! leads with an Info frame of the delay and padding, so it plays back sample exact.

mod bank;
mod bits;
mod quant;
mod tables;

use std::collections::VecDeque;
use std::io::{self, Seek, SeekFrom, Write};

use sugar_vorbis::mask::{Mask, PAST, sudden};

use bank::{Bank, shuffle};
use bits::Bits;
use quant::{Bands, Cut, Granule, LINES, Shape};

/// Samples in a frame: two granules of 576.
pub const FRAME: usize = 1152;
const GRANULE: usize = 576;
/// The bitrates a frame header can name, in kbit/s, by index.
const BITRATES: [u32; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
/// The rates MPEG-1 takes.
pub const RATES: [u32; 3] = [44_100, 48_000, 32_000];
/// The samples of delay the analysis adds, which the Info frame asks players to skip.
const DELAY: usize = 528;
/// The delay players add on their side, counted in by the Info frame's convention.
const DECODER_DELAY: usize = 529;

/// Scale-factor band edges for long blocks, per rate in [`RATES`] order (ISO/IEC 11172-3 table B.8).
const BANDS: [[usize; 23]; 3] = [
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 52, 62, 74, 90, 110, 134, 162, 196, 238, 288, 342, 418, 576],
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 42, 50, 60, 72, 88, 106, 128, 156, 190, 230, 276, 330, 384, 576],
    [0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 54, 66, 82, 102, 126, 156, 194, 240, 296, 364, 448, 550, 576],
];
/// The same for each of a granule's three short windows.
const SHORT: [[usize; 14]; 3] = [
    [0, 4, 8, 12, 16, 22, 30, 40, 52, 66, 84, 106, 136, 192],
    [0, 4, 8, 12, 16, 22, 28, 38, 50, 64, 80, 100, 126, 192],
    [0, 4, 8, 12, 16, 22, 30, 42, 58, 78, 104, 138, 180, 192],
];

/// The bitrates offered, in kbit/s.
pub fn bitrate_ok(kbits: u32) -> bool {
    BITRATES[1..].contains(&kbits)
}

/// Bytes of a frame before its sound: the header and the side information.
const HEAD: usize = 4 + 32;
/// How far back a frame's sound may begin, and how much of it a player has to hold at once, in bytes.
const BACK: usize = 511;
const HELD: usize = 1440;
/// Sudden changes are looked for in stretches this long.
const STRETCH: usize = 96;
/// Samples before a frame and past it that are looked at for them: the filter lets what a granule hears out some 240
/// samples late, and the short windows of the next one begin in the middle of this one's.
const BEFORE: usize = (PAST + 1) * STRETCH + 1;
const AHEAD: usize = 2 * STRETCH;
/// The saved bits kept on average, of all there is room for.
const KEEP: f32 = 0.6;

/// Writes stereo as MP3 at a constant bitrate.
#[derive(Debug)]
pub struct Mp3Writer<W: Write + Seek> {
    out: W,
    rate_ix: usize,
    kbits: u32,
    rate: u32,
    /// Bytes of padding owed so frames average the bitrate exactly.
    slack: u64,
    /// Samples from [`BEFORE`] the next frame on.
    pending: [Vec<f32>; 2],
    bank: [Bank; 2],
    /// How the last granule was cut, and whether the next one has a hit in it.
    cut: Cut,
    hit: bool,
    masks: [Mask; 2],
    /// The short bands' edges as they are told, a window after another.
    told: [usize; 40],
    /// How much coarser than what just passes all steps are, in quarters of a doubling, as it has settled.
    coarser: f32,
    /// Frames whose room is not full yet: each one's head, and the bytes of sound it holds.
    heads: VecDeque<([u8; HEAD], usize)>,
    sound: VecDeque<u8>,
    /// Bytes free in the frames before the next one.
    saved: usize,
    frames: u32,
    samples: u64,
    bytes: u64,
    cutoff: usize,
}

impl<W: Write + Seek> Mp3Writer<W> {
    /// An encoder at `rate` (one of [`RATES`]) and `kbits` (32 to 320), the Info frame held for [`finish`](Self::finish).
    pub fn new(out: W, rate: u32, kbits: u32) -> io::Result<Self> {
        let rate_ix = RATES
            .iter()
            .position(|&r| r == rate)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("MP3 takes no {rate} Hz")))?;
        if !bitrate_ok(kbits) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("MP3 takes no {kbits} kbit/s")));
        }
        // Above this the bits go further spent on what is heard: about 16 kHz at 128 kbit/s, 20 kHz from 256.
        let top = (8_000.0 + 62.5 * kbits as f32).min(20_000.0);
        let cutoff = ((top / (rate as f32 / 2.0)) * GRANULE as f32).min(GRANULE as f32) as usize;
        let mut told = [0; 40];
        for (k, w) in SHORT[rate_ix].windows(2).enumerate() {
            (0..3).for_each(|i| told[3 * k + i + 1] = 3 * w[0] + (i + 1) * (w[1] - w[0]));
        }
        let mut w = Mp3Writer {
            out,
            rate_ix,
            kbits,
            rate,
            slack: 0,
            pending: [vec![0.0; BEFORE], vec![0.0; BEFORE]],
            bank: [Bank::default(), Bank::default()],
            cut: Cut::Long,
            hit: false,
            masks: [Mask::new(&BANDS[rate_ix], rate), Mask::new(&SHORT[rate_ix], rate)],
            told,
            coarser: 0.0,
            heads: VecDeque::new(),
            sound: VecDeque::new(),
            saved: 0,
            frames: 0,
            samples: 0,
            bytes: 0,
            cutoff,
        };
        // The Info frame's place, filled in once the counts are known.
        let (frame, _) = w.frame_len();
        w.out.write_all(&vec![0; frame])?;
        w.bytes += frame as u64;
        Ok(w)
    }

    /// The next frame's length in bytes and whether it is padded.
    fn frame_len(&mut self) -> (usize, bool) {
        let num = 144_000 * u64::from(self.kbits);
        let rate = u64::from(self.rate);
        self.slack += num % rate;
        let pad = self.slack >= rate;
        if pad {
            self.slack -= rate;
        }
        ((num / rate) as usize + usize::from(pad), pad)
    }

    /// Takes the left and right samples, as many of each.
    pub fn push(&mut self, left: &[f32], right: &[f32]) -> io::Result<()> {
        self.pending[0].extend_from_slice(left);
        self.pending[1].extend_from_slice(right);
        self.samples += left.len() as u64;
        self.drain(u32::MAX)
    }

    /// Codes every frame that is there with what follows it, up to `most` in all.
    fn drain(&mut self, most: u32) -> io::Result<()> {
        let pending = std::mem::take(&mut self.pending);
        let mut at = 0;
        let mut done = Ok(());
        while done.is_ok() && self.frames < most && pending[0].len() - at >= BEFORE + FRAME + AHEAD {
            done = self.frame([&pending[0][at..], &pending[1][at..]]);
            at += FRAME;
        }
        self.pending = pending;
        self.pending.iter_mut().for_each(|p| drop(p.drain(..at)));
        done
    }

    /// Flushes the last frames and fills the Info frame in: the stream back.
    pub fn finish(mut self) -> io::Result<W> {
        // Enough silence after the sound to flush the delay through, out to a whole frame.
        let frames = (self.samples as usize + DELAY + DECODER_DELAY).div_ceil(FRAME) as u32;
        for p in &mut self.pending {
            p.resize(p.len() + DELAY + DECODER_DELAY + 2 * FRAME + AHEAD, 0.0);
        }
        self.drain(frames)?;
        let short: usize = self.heads.iter().map(|h| h.1).sum::<usize>() - self.sound.len();
        self.sound.extend(std::iter::repeat_n(0, short));
        self.write_out()?;
        let info = self.info();
        self.out.seek(SeekFrom::Start(0))?;
        self.out.write_all(&info)?;
        self.out.seek(SeekFrom::End(0))?;
        self.out.flush()?;
        Ok(self.out)
    }

    fn header(&self, b: &mut Bits, pad: bool, middle: bool) {
        let ix = BITRATES.iter().position(|&k| k == self.kbits).unwrap_or(9);
        b.put(0x7ff, 11);
        b.put(0b11, 2); // MPEG-1
        b.put(0b01, 2); // Layer III
        b.put(1, 1); // no CRC
        b.put(ix as u32, 4);
        b.put(self.rate_ix as u32, 2);
        b.put(u32::from(pad), 1);
        b.put(0, 1);
        b.put(0b01, 2);
        b.put(if middle { 0b10 } else { 0 }, 2); // the middle and the sides, or left and right
        b.put(0, 1);
        b.put(1, 1);
        b.put(0, 2);
    }

    /// The Info frame: frame and byte counts, and the delay and padding in the LAME tag's layout players read.
    fn info(&mut self) -> Vec<u8> {
        self.slack = 0;
        let (len, pad) = self.frame_len();
        let mut b = Bits::default();
        self.header(&mut b, pad, false);
        let mut v = b.into_bytes();
        v.resize(4 + 32, 0);
        v.extend(b"Info");
        v.extend(3u32.to_be_bytes());
        v.extend(self.frames.to_be_bytes());
        v.extend((self.bytes as u32).to_be_bytes());
        v.extend(b"LAME3.100");
        v.extend([0, (self.cutoff as u32 * self.rate / 2 / GRANULE as u32 / 100).min(255) as u8]);
        v.extend([0; 4 + 2 + 2]);
        v.extend([0, self.kbits.min(255) as u8]);
        let coded = u64::from(self.frames) * FRAME as u64;
        let padding = (coded - self.samples - DELAY as u64).min(4095) as u32;
        let trim = ((DELAY as u32) << 12) | padding;
        v.extend(&trim.to_be_bytes()[1..]);
        v.extend([0, 0, 0, 0]);
        v.extend((self.bytes as u32).to_be_bytes());
        v.extend([0; 4]);
        v.resize(len, 0);
        v
    }

    /// How the next granule is cut, when the one after it has a hit or not.
    fn next_cut(&mut self, hit_after: bool) -> Cut {
        let after_short = matches!(self.cut, Cut::Start | Cut::Short);
        // Between two hits there is no room to widen and narrow again.
        self.cut = match (after_short, self.hit, hit_after) {
            (true, true, _) | (true, false, true) => Cut::Short,
            (true, false, false) => Cut::Stop,
            (false, _, true) => Cut::Start,
            (false, _, false) => Cut::Long,
        };
        self.hit = hit_after;
        self.cut
    }

    /// The bands of a granule cut as `cut`.
    fn bands(&self, cut: Cut) -> Bands<'_> {
        let long = &BANDS[self.rate_ix];
        Bands { cut, edges: if cut == Cut::Short { &self.told } else { long }, long }
    }

    /// A frame of the samples from [`BEFORE`] on in `x`.
    fn frame(&mut self, x: [&[f32]; 2]) -> io::Result<()> {
        let (len, pad) = self.frame_len();
        // The frame as left and right, and as the middle and the sides.
        let mut ways: [Vec<Ready>; 2] = [Vec::with_capacity(4), Vec::with_capacity(4)];
        for gr in 0..2 {
            let from = BEFORE + gr * GRANULE;
            let hit = x.iter().any(|x| sudden::<STRETCH>(&x[from - BEFORE..from + GRANULE + AHEAD]));
            let cut = self.next_cut(hit);
            let lines = [0, 1].map(|ch| {
                let mut l = self.bank[ch].lines(&x[ch][from..from + GRANULE], cut);
                if cut == Cut::Short {
                    l = shuffle(&l, &SHORT[self.rate_ix]);
                }
                self.cut_off(&mut l, cut);
                l
            });
            let noise = [0, 1].map(|ch| self.noise(&lines[ch], cut));
            let s = std::f32::consts::FRAC_1_SQRT_2;
            let both: [[f32; LINES]; 2] =
                [1.0, -1.0].map(|g| std::array::from_fn(|i| (lines[0][i] + g * lines[1][i]) * s));
            // Noise in the middle and the sides comes out in both ears: neither may have more than it lets pass.
            let least: Vec<f32> = noise[0].iter().zip(&noise[1]).map(|(a, b)| a.min(*b)).collect();
            ways[0].extend(lines.into_iter().zip(&noise).map(|(l, n)| self.ready(l, n, cut)));
            ways[1].extend(both.into_iter().map(|l| self.ready(l, &least, cut)));
        }
        // Whichever takes fewer bits, but that noise of its own in each ear is heard at the sides of what stands in the
        // middle: left and right have to be a good deal cheaper.
        let settled = self.coarser.round() as i32;
        let takes = |w: usize, c: i32| self.code(&ways[w], c, usize::MAX).map_or(f32::INFINITY, |c| c.1 as f32);
        // Something far louder than what the steps have settled for may need coarser ones to be told at all.
        let costs = [0, 24, 72, 200].map(|up| settled + up).into_iter().map(|c| (takes(1, c), takes(0, c)));
        let told = costs.into_iter().find(|c| c.0.min(c.1).is_finite());
        let middle = told.is_none_or(|(both, sides)| both <= 1.12 * sides);
        let [sides, both] = ways;
        let parts = if middle { both } else { sides };

        let room = len - HEAD;
        let most_saved = BACK.min(HELD.saturating_sub(len));
        let (all, least) = ((self.saved + room) * 8, (self.saved + room).saturating_sub(most_saved) * 8);
        let full = self.saved as f32 / most_saved.max(1) as f32;
        // Steps settle where the bits just last; saved bits above the usual are spent, below it are won back.
        let want = self.coarser + 10.0 * (KEEP - full);
        let (mut coded, used) = self.fit(&parts, want.round() as i32, all, least);
        coded.iter_mut().for_each(|g| g.tidy(&BANDS[self.rate_ix]));
        // Silence says nothing of the steps the sound after it wants.
        if parts.iter().any(|p| !p.silent) {
            self.coarser = (self.coarser + 0.15 * (used as f32 - self.coarser)).clamp(-60.0, 160.0);
        }

        let mut b = Bits::default();
        self.header(&mut b, pad, middle);
        b.put(self.saved as u32, 9);
        b.put(0, 3);
        b.put(0, 8);
        coded.iter().for_each(|g| g.side(&mut b));
        let mut head = [0; HEAD];
        head.copy_from_slice(&b.into_bytes());
        self.heads.push_back((head, room));
        let mut b = Bits::default();
        coded.iter().for_each(|g| g.main(&mut b));
        let mut sound = b.into_bytes();
        // What cannot be saved is filled with noughts, which players pass over.
        sound.resize(sound.len().max(least / 8), 0);
        self.saved = self.saved + room - sound.len();
        self.sound.extend(sound);
        self.frames += 1;
        self.bytes += len as u64;
        self.write_out()
    }

    /// A channel's lines with the steps they ask for.
    fn ready(&self, lines: [f32; LINES], noise: &[f32], cut: Cut) -> Ready {
        let b = self.bands(cut);
        let shape = Shape::new(&wanted(&lines, noise, b), b);
        let silent = lines.iter().all(|v| v.abs() < 1e-7);
        Ready { silent, lines, pow: lines.map(|v| v.abs().powf(0.75)), shape, cut }
    }

    /// The four `parts` of a frame with all steps `coarser` than they ask, and the bits they take; none past `most`.
    fn code(&self, parts: &[Ready], coarser: i32, most: usize) -> Option<(Vec<Granule>, usize)> {
        let one = |p: &Ready| {
            let b = self.bands(p.cut);
            if p.silent { Some(Granule::silent(b)) } else { Granule::new(&p.lines, &p.pow, &p.shape, coarser, b) }
        };
        let coded = parts.iter().map(one).collect::<Option<Vec<_>>>()?;
        let bits = coded.iter().map(|g| g.bits).sum();
        (bits <= most).then_some((coded, bits))
    }

    /// The four parts of a frame coded with all steps `coarser` than wanted, or as much more or less as it takes to
    /// use at most `all` bits and at least `least`; and how much that was.
    fn fit(&self, parts: &[Ready], coarser: i32, all: usize, least: usize) -> (Vec<Granule>, i32) {
        let at = |c: i32| self.code(parts, c, all);
        let coarser = coarser.clamp(-160, 200);
        let first = at(coarser);
        let (mut low, mut high, mut best) = match first {
            Some((g, bits)) if bits >= least => return (g, coarser),
            // Too little: somewhat finer may lie enough bits and not too many. Past 40 dB nothing is won.
            Some((g, _)) => (coarser - 27, coarser, Some((g, coarser))),
            // Too much: somewhere coarser is the finest that fits.
            None => (coarser, 255, None),
        };
        let too_little = best.is_some();
        while high - low > 1 {
            let mid = (low + high) / 2;
            match at(mid) {
                Some((g, bits)) => {
                    best = Some((g, mid));
                    high = mid;
                    if too_little && bits >= least {
                        break;
                    }
                }
                None => low = mid,
            }
        }
        best.unwrap_or_else(|| (parts.iter().map(|p| Granule::silent(self.bands(p.cut))).collect(), coarser))
    }

    /// Lines above the pitch kept are left out.
    fn cut_off(&self, lines: &mut [f32; LINES], cut: Cut) {
        if cut != Cut::Short {
            return lines[self.cutoff..].fill(0.0);
        }
        let last = self.cutoff / 3;
        for (k, w) in SHORT[self.rate_ix].windows(2).enumerate() {
            for i in 0..3 {
                let from = self.told[3 * k + i];
                lines[from + last.clamp(w[0], w[1]) - w[0]..from + w[1] - w[0]].fill(0.0);
            }
        }
    }

    /// The noise each band of `lines` may have, in dB a line.
    fn noise(&self, lines: &[f32; LINES], cut: Cut) -> Vec<f32> {
        if cut != Cut::Short {
            return self.masks[0].noise(lines).map(|n| n.0).collect();
        }
        let edges = &SHORT[self.rate_ix];
        let mut out = vec![0.0; 39];
        for i in 0..3 {
            let mut one = [0.0f32; LINES / 3];
            for (k, w) in edges.windows(2).enumerate() {
                let from = self.told[3 * k + i];
                one[w[0]..w[1]].copy_from_slice(&lines[from..from + w[1] - w[0]]);
            }
            self.masks[1].noise(&one).enumerate().for_each(|(k, n)| out[3 * k + i] = n.0);
        }
        out
    }

    /// Writes every frame whose room is full.
    fn write_out(&mut self) -> io::Result<()> {
        while self.heads.front().is_some_and(|h| h.1 <= self.sound.len()) {
            let Some((head, room)) = self.heads.pop_front() else { break };
            self.out.write_all(&head)?;
            let sound: Vec<u8> = self.sound.drain(..room).collect();
            self.out.write_all(&sound)?;
        }
        Ok(())
    }
}

/// One channel of a granule before its steps are settled.
struct Ready {
    cut: Cut,
    silent: bool,
    lines: [f32; LINES],
    /// Its lines' sizes to the power of 3/4, which are what is rounded.
    pow: [f32; LINES],
    shape: Shape,
}

/// The step each band asks for to keep its noise at `noise`, in quarters of a doubling. Steps grow with what they
/// round: a line of size x has noise as of a plain step of 4/3 of x^(1/4) and the band's own to the 3/4.
/// With each goes whether its band is hidden: all 0 at that step and at every larger one.
fn wanted(lines: &[f32; LINES], noise: &[f32], b: Bands<'_>) -> Vec<(i32, bool)> {
    let step = |(w, n): (&[usize], &f32)| {
        let l = &lines[w[0]..w[1]];
        let root = l.iter().map(|v| v.abs().sqrt()).sum::<f32>() / l.len() as f32;
        let top = l.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-9);
        let s = (10f32.powf(0.1 * n) / (0.148 * root.max(1e-6))).powf(2.0 / 3.0);
        // Past twice its largest line all of the band is 0 already: larger would only pull the others up.
        ((4.0 * s.min(2.0 * top).log2()).floor() as i32 + 210, s >= 2.0 * top)
    };
    b.edges.windows(2).zip(noise).map(step).collect()
}

#[cfg(test)]
mod tests;
