//! DJ Sugar's own FLAC encoder: stereo at 16 or 24 bits, any rate, in blocks of 4096 samples (RFC 9639).
//!
//! [`FlacWriter`] keeps the file whole as it grows: after [`sync`](FlacWriter::sync) it plays to where it got.

mod bits;
mod predict;
mod rice;

use std::io::{self, Seek, SeekFrom, Write};

use bits::Bits;
use predict::{MOST, PRECISION, Weights};
use rice::Plan;

/// Samples of each channel in a block.
pub const BLOCK: usize = 4096;

/// How one channel of a block is told.
enum Way {
    /// The same number all through.
    Same,
    /// Every sample as it is.
    Plain,
    Fixed(usize, Plan, Vec<i32>),
    Guess(Weights, Plan, Vec<i32>),
}

/// A channel of a block with the cheapest way found to tell it.
struct Told {
    x: Vec<i32>,
    /// Bits a sample has, without the `spare` ones at its foot that are 0 all through.
    depth: u32,
    spare: u32,
    way: Way,
    bits: u64,
}

/// Writes stereo as FLAC.
#[derive(Debug)]
pub struct FlacWriter<W: Write + Seek> {
    out: W,
    rate: u32,
    depth: u32,
    pending: Vec<i32>,
    blocks: u32,
    samples: u64,
    /// The smallest and the largest block written, in bytes.
    sizes: (u32, u32),
    window: Vec<f64>,
    eased: Vec<f64>,
    bits: Bits,
    /// A block was not written whole.
    broken: bool,
}

impl<W: Write + Seek> FlacWriter<W> {
    /// `depth` is 16 or 24 bits a sample; `rate` up to 655,350 Hz.
    pub fn new(out: W, rate: u32, depth: u16) -> io::Result<Self> {
        if ![16, 24].contains(&depth) || !(1..=655_350).contains(&rate) {
            let what = format!("FLAC is not made at {rate} Hz and {depth} bits");
            return Err(io::Error::new(io::ErrorKind::InvalidInput, what));
        }
        let mut w = FlacWriter {
            out,
            rate,
            depth: u32::from(depth),
            pending: Vec::with_capacity(2 * BLOCK),
            blocks: 0,
            samples: 0,
            sizes: (0, 0),
            window: predict::window(BLOCK),
            eased: Vec::new(),
            bits: Bits::default(),
            broken: false,
        };
        w.out.write_all(b"fLaC")?;
        w.info()?;
        Ok(w)
    }

    /// The one block of facts at the file's head: what the sound is, and how much there is so far.
    fn info(&mut self) -> io::Result<()> {
        let mut b = Vec::with_capacity(38);
        b.extend_from_slice(&[0x80, 0, 0, 34]);
        b.extend_from_slice(&(BLOCK as u16).to_be_bytes());
        b.extend_from_slice(&(BLOCK as u16).to_be_bytes());
        b.extend_from_slice(&self.sizes.0.to_be_bytes()[1..]);
        b.extend_from_slice(&self.sizes.1.to_be_bytes()[1..]);
        let sound = u64::from(self.rate) << 44 | 1 << 41 | u64::from(self.depth - 1) << 36;
        b.extend_from_slice(&(sound | (self.samples & 0xF_FFFF_FFFF)).to_be_bytes());
        b.extend_from_slice(&[0; 16]); // no checksum of the whole, which readers take as not known
        self.out.write_all(&b)
    }

    /// Adds interleaved stereo, each sample within the file's bits. After an error nothing more is written: half a
    /// block at its end is less harm than another behind it.
    pub fn push(&mut self, samples: &[i32]) -> io::Result<()> {
        if !samples.len().is_multiple_of(2) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "stereo comes in pairs"));
        }
        let mut rest = samples;
        while !rest.is_empty() {
            let (now, after) = rest.split_at(rest.len().min(2 * BLOCK - self.pending.len()));
            self.pending.extend_from_slice(now);
            rest = after;
            if self.pending.len() == 2 * BLOCK {
                self.block()?;
            }
        }
        Ok(())
    }

    /// Writes the facts anew, so that what is there so far plays as a whole file.
    pub fn sync(&mut self) -> io::Result<()> {
        self.out.seek(SeekFrom::Start(4))?;
        self.info()?;
        self.out.seek(SeekFrom::End(0))?;
        self.out.flush()
    }

    /// Writes what is left, and gives the output back.
    pub fn finish(mut self) -> io::Result<W> {
        if !self.pending.is_empty() {
            self.block()?;
        }
        self.sync()?;
        Ok(self.out)
    }

    fn block(&mut self) -> io::Result<()> {
        if self.broken {
            return Err(io::Error::other("the file broke off before"));
        }
        self.broken = true;
        let pairs = self.pending.as_chunks::<2>().0;
        let n = pairs.len();
        if n != self.window.len() {
            self.window = predict::window(n);
        }
        let of = |f: fn(&[i32; 2]) -> i32| pairs.iter().map(f).collect::<Vec<i32>>();
        let [l, r, mid, side] = [of(|p| p[0]), of(|p| p[1]), of(|p| (p[0] + p[1]) >> 1), of(|p| p[0] - p[1])];
        let rough = [&l, &r, &mid, &side].map(|x| roughness(x));
        // Any two of the four give both channels back, but for left or right with the middle.
        let pairings = [(1, 0, 1), (8, 0, 3), (9, 3, 1), (10, 2, 3)];
        let (code, a, b) = pairings.into_iter().min_by_key(|p| rough[p.1] + rough[p.2]).unwrap_or(pairings[0]);
        let mut all = [Some(l), Some(r), Some(mid), Some(side)];
        let mut take = |i: usize| {
            let x = all[i].take().unwrap_or_default();
            told(x, self.depth + u32::from(i == 3), &self.window, &mut self.eased)
        };
        let two = [take(a), take(b)];

        let b = &mut self.bits;
        b.clear();
        b.put(0xfff8, 16); // every block but the last is as long
        b.put(if n == BLOCK { 12 } else { 7 }, 4);
        let rates = [(88_200, 1), (192_000, 3), (32_000, 8), (44_100, 9), (48_000, 10), (96_000, 11)];
        b.put(rates.iter().find(|r| r.0 == self.rate).map_or(0, |r| r.1), 4);
        b.put(code, 4);
        b.put(if self.depth == 16 { 4 } else { 6 }, 3);
        b.put(0, 1);
        count(b, self.blocks);
        if n != BLOCK {
            b.put(n as u32 - 1, 16);
        }
        b.put(u32::from(b.crc8()), 8);
        two.iter().for_each(|t| t.put(b));
        b.align();
        b.put(u32::from(b.crc16()), 16);
        self.out.write_all(&b.bytes)?;

        let size = b.bytes.len() as u32;
        self.sizes = if self.blocks == 0 { (size, size) } else { (self.sizes.0.min(size), self.sizes.1.max(size)) };
        self.blocks += 1;
        self.samples += n as u64;
        self.pending.clear();
        self.broken = false;
        Ok(())
    }
}

/// A number as UTF-8 writes a letter's, which goes on to 31 bits here.
fn count(b: &mut Bits, v: u32) {
    if v < 0x80 {
        return b.put(v, 8);
    }
    let more = (1..6).find(|k| v < 1 << (6 * k + 6 - k)).unwrap_or(5);
    let lead = 0xffu32 << (7 - more) & 0xff;
    b.put(lead | v >> (6 * more), 8);
    (0..more).rev().for_each(|k| b.put(0x80 | v >> (6 * k) & 0x3f, 8));
}

/// About how many bits `x` takes to tell, from how far it is off a straight line.
fn roughness(x: &[i32]) -> u64 {
    let sum: u64 = x.windows(3).map(|s| u64::from((s[2] - 2 * s[1] + s[0]).unsigned_abs())).sum();
    let mean = sum as f64 / x.len() as f64;
    ((mean + 0.5).log2().max(-1.0) * 1000.0 + 1000.0) as u64
}

/// The cheapest way to tell `x`, of `depth` bits a sample.
fn told(mut x: Vec<i32>, depth: u32, window: &[f64], eased: &mut Vec<f64>) -> Told {
    let n = x.len();
    if x.iter().all(|v| *v == x[0]) {
        return Told { x, depth, spare: 0, way: Way::Same, bits: u64::from(depth) };
    }
    let spare = x.iter().fold(0, |a, v| a | v).trailing_zeros();
    x.iter_mut().for_each(|v| *v >>= spare);
    let depth = depth - spare;
    let mut best = (Way::Plain, u64::from(depth) * n as u64);
    let mut missed = Vec::with_capacity(n);
    let order = predict::fixed(&x, &mut missed);
    let plan = rice::plan(&missed, n);
    let bits = plan.bits + order as u64 * u64::from(depth);
    if bits < best.1 {
        best = (Way::Fixed(order, plan, std::mem::take(&mut missed)), bits);
    }
    if let Some(w) = predict::weights(&x, window, depth, eased)
        && predict::missed(&x, &w, &mut missed)
    {
        let plan = rice::plan(&missed, n);
        let bits = plan.bits + w.of.len() as u64 * u64::from(depth + PRECISION) + 9;
        if bits < best.1 {
            best = (Way::Guess(w, plan, missed), bits);
        }
    }
    Told { x, depth, spare, way: best.0, bits: best.1 }
}

impl Told {
    fn put(&self, b: &mut Bits) {
        let kind = match &self.way {
            Way::Same => 0,
            Way::Plain => 1,
            Way::Fixed(order, ..) => 8 + *order as u32,
            Way::Guess(w, ..) => 32 + w.of.len() as u32 - 1,
        };
        b.put(kind, 7);
        b.put(u32::from(self.spare > 0), 1);
        if self.spare > 0 {
            b.put(1, self.spare);
        }
        let from = (b.bytes.len(), self.bits);
        let n = self.x.len();
        let plain = |b: &mut Bits, k: usize| self.x[..k].iter().for_each(|v| b.signed(*v, self.depth));
        match &self.way {
            Way::Same => plain(b, 1),
            Way::Plain => plain(b, n),
            Way::Fixed(order, plan, missed) => {
                plain(b, *order);
                plan.put(b, missed, n);
            }
            Way::Guess(w, plan, missed) => {
                debug_assert!(w.of.len() <= MOST);
                plain(b, w.of.len());
                b.put(PRECISION - 1, 4);
                b.put(w.shift, 5);
                w.of.iter().for_each(|v| b.signed(*v, PRECISION));
                plan.put(b, missed, n);
            }
        }
        debug_assert!(((b.bytes.len() - from.0) as u64 * 8).abs_diff(from.1) <= 8, "it costs what was reckoned");
    }
}

#[cfg(test)]
mod tests;
