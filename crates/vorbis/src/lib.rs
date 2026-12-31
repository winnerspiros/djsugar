//! DJ Sugar's own Vorbis encoder: stereo at 32, 44.1 or 48 kHz, held to an average bitrate, in Ogg (Vorbis I).
//!
//! Its code books are not fixed tables: they are made from the first half minute of the sound itself.

mod bits;
mod block;
mod book;
mod floor;
pub mod mask;
mod mdct;

use std::io::{self, Write};

use bits::Bits;
use block::{Block, Coder, Shape};
use sugar_opus::ogg;

/// The rates taken.
pub const RATES: [u32; 3] = [44_100, 48_000, 32_000];
/// The average bitrates taken, in kbit/s.
pub const BITRATES: std::ops::RangeInclusive<u32> = 64..=500;

/// Lines of a long and of a short block: half the samples each one spans, and how far a long one is from the next.
const LONG: usize = 1024;
const SHORT: usize = 128;
/// Blocks kept back to make the code books from: some 20 to 30 seconds.
const LEARN: usize = 940;

/// Writes stereo as Ogg Vorbis.
#[derive(Debug)]
pub struct OggVorbisWriter<W: Write> {
    ogg: ogg::Writer<W>,
    coder: Coder,
    /// Samples not coded yet, the first one a long block's reach before the middle of the next long block.
    pending: [Vec<f32>; 2],
    /// The next long block's number, and whether the last block and the next are cut into short ones.
    at: u64,
    was_short: bool,
    is_short: bool,
    /// Blocks waiting for the code books; none once the books are written.
    waiting: Option<Vec<Block>>,
    /// The last packet made and the sample it ends at, written once it is known whether another follows.
    held: Option<(Vec<u8>, u64)>,
    samples: u64,
    /// Bits spent over the bitrate, in seconds of it.
    over: f32,
    kbits: u32,
    rate: u32,
}

impl<W: Write> OggVorbisWriter<W> {
    /// An encoder at `rate` (one of [`RATES`]) that averages about `kbits` (in [`BITRATES`]).
    pub fn new(out: W, rate: u32, kbits: u32) -> io::Result<Self> {
        if !RATES.contains(&rate) || !BITRATES.contains(&kbits) {
            let what = format!("Vorbis is not made at {rate} Hz and {kbits} kbit/s");
            return Err(io::Error::new(io::ErrorKind::InvalidInput, what));
        }
        let mut w = OggVorbisWriter {
            ogg: ogg::Writer::new(out, 0x5355_4756),
            coder: Coder::new(rate, kbits),
            pending: [vec![0.0; LONG], vec![0.0; LONG]],
            at: 0,
            was_short: false,
            is_short: false,
            waiting: Some(Vec::new()),
            held: None,
            samples: 0,
            over: 0.0,
            kbits,
            rate,
        };
        let mut b = Bits::default();
        b.text(b"\x01vorbis");
        b.put(0, 32);
        b.put(2, 8);
        b.put(rate, 32);
        b.put(0, 32); // no most, the average, no least
        b.put(kbits * 1000, 32);
        b.put(0, 32);
        b.put((2 * SHORT).ilog2(), 4);
        b.put((2 * LONG).ilog2(), 4);
        b.put(1, 1);
        w.ogg.packet(&b.into_bytes(), 0, ogg::BOS)?;
        w.ogg.flush(0, 0)?;
        let mut b = Bits::default();
        b.text(b"\x03vorbis");
        b.put(7, 32);
        b.text(b"djsugar");
        b.put(0, 32);
        b.put(1, 1);
        w.ogg.packet(&b.into_bytes(), 0, 0)?;
        Ok(w)
    }

    /// Adds samples of both channels (`-1..1`), as many of each.
    pub fn push(&mut self, left: &[f32], right: &[f32]) -> io::Result<()> {
        self.pending[0].extend_from_slice(left);
        self.pending[1].extend_from_slice(right);
        self.samples += left.len() as u64;
        self.drain()
    }

    /// Codes every long block's place that is heard whole, with what tells whether the one after is cut up.
    fn drain(&mut self) -> io::Result<()> {
        let mut used = 0;
        // The next block's middle is two blocks in; whether it is cut is seen five short blocks past it.
        while self.pending[0].len() >= used + 3 * LONG {
            let here = [&self.pending[0][used..], &self.pending[1][used..]];
            let next_short = here.iter().any(|x| sudden(x, 2 * LONG));
            let shape = Shape { was_short: self.was_short, short: self.is_short, next_short };
            let mid = self.at * LONG as u64;
            // The quantizer gives way as the bits run over, and grows finer as they are left.
            let blocks = self.coder.code(here, shape, -self.over * 4.0);
            for (middle, block) in blocks {
                self.spend(mid as i64 + middle, block)?;
            }
            (self.was_short, self.is_short) = (self.is_short, next_short);
            self.at += 1;
            used += LONG;
        }
        for p in &mut self.pending {
            p.drain(..used);
        }
        Ok(())
    }

    /// Takes in a coded block whose middle is sample `mid`: written, or kept until the books are made.
    fn spend(&mut self, mid: i64, mut block: Block) -> io::Result<()> {
        block.end = mid.max(0) as u64;
        self.over = self.count(self.over, &block);
        let Some(waiting) = &mut self.waiting else { return self.packet(&block) };
        waiting.push(block);
        match waiting.len() {
            LEARN => self.start(),
            // Books learned from little already price what follows far better than guessed ones.
            n if n.is_power_of_two() && n >= 32 => {
                self.coder.learn(waiting);
                self.recount();
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// `over` once `block` is spent too: a song may save or borrow a few seconds' worth.
    fn count(&self, over: f32, block: &Block) -> f32 {
        let bits = self.coder.cost(block) as f32;
        let time = if block.shape.short { SHORT } else { LONG } as f32 / self.rate as f32;
        (over + bits / (self.kbits * 1000) as f32 - time).clamp(-4.0, 3.0)
    }

    /// What the blocks kept back take with the books there are now.
    fn recount(&mut self) {
        self.over = self.waiting.iter().flatten().fold(0.0, |over, b| self.count(over, b));
    }

    /// Makes the books from the blocks kept back, writes them, and then those blocks.
    fn start(&mut self) -> io::Result<()> {
        let Some(blocks) = &self.waiting else { return Ok(()) };
        self.coder.learn(blocks);
        self.recount();
        let blocks = self.waiting.take().unwrap_or_default();
        self.ogg.packet(&self.coder.header(), 0, 0)?;
        self.ogg.flush(0, 0)?;
        blocks.iter().try_for_each(|b| self.packet(b))
    }

    /// Holds `block`'s packet and writes the one held before. Nothing follows one that ends the sound.
    fn packet(&mut self, block: &Block) -> io::Result<()> {
        if let Some((packet, end)) = self.held.take() {
            if end >= self.samples {
                self.held = Some((packet, end));
                return Ok(());
            }
            self.ogg.packet(&packet, end, 0)?;
        }
        self.held = Some((self.coder.packet(block), block.end));
        Ok(())
    }

    /// Codes what is left, ends the stream and gives the output back.
    pub fn finish(mut self) -> io::Result<W> {
        // Silence until the middle of a block is at the last sample or past it.
        let blocks = self.samples.div_ceil(LONG as u64) + 1 - self.at;
        let want = (blocks as usize + 2) * LONG;
        for p in &mut self.pending {
            p.resize(want.max(p.len()), 0.0);
        }
        self.drain()?;
        self.start()?;
        if let Some((packet, _)) = self.held.take() {
            self.ogg.packet(&packet, self.samples, ogg::EOS)?;
        }
        self.ogg.finish()
    }
}

/// Whether something starts so suddenly near sample `mid` that a long block would smear noise out ahead of it.
fn sudden(x: &[f32], mid: usize) -> bool {
    const BEFORE: usize = 6;
    let from = mid - (5 + BEFORE) * SHORT;
    // What is new in each stretch: the difference of neighbours leaves the bass out, which has no edges.
    let mut power = [0.0f32; 10 + BEFORE];
    for (p, i) in power.iter_mut().zip((from..).step_by(SHORT)) {
        *p = x[i - 1..i + SHORT].windows(2).map(|w| (w[1] - w[0]).powi(2)).sum();
    }
    (BEFORE..power.len()).any(|i| {
        let before = power[i - BEFORE..i].iter().sum::<f32>() / BEFORE as f32;
        power[i] > 10.0 * before + 1e-5
    })
}

#[cfg(test)]
mod tests;
