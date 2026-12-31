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
use mask::{PAST, sudden};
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
            let near = 2 * LONG - (5 + PAST) * SHORT - 1..2 * LONG + 5 * SHORT;
            let next_short = here.iter().any(|x| sudden::<SHORT>(&x[near.clone()]));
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
        if self.waiting.is_none() {
            let packet = self.coder.packet(&block);
            self.over = self.count(self.over, block.shape, packet.len() as u32 * 8);
            return self.packet(packet, block.end);
        }
        self.over = self.count(self.over, block.shape, self.coder.cost(&block));
        let Some(waiting) = &mut self.waiting else { return Ok(()) };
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

    /// `over` once a block of `bits` is spent too: a song may save or borrow a few seconds' worth.
    fn count(&self, over: f32, shape: Shape, bits: u32) -> f32 {
        let time = if shape.short { SHORT } else { LONG } as f32 / self.rate as f32;
        (over + bits as f32 / (self.kbits * 1000) as f32 - time).clamp(-4.0, 3.0)
    }

    /// What the blocks kept back take with the books there are now.
    fn recount(&mut self) {
        self.over = self.waiting.iter().flatten().fold(0.0, |over, b| self.count(over, b.shape, self.coder.cost(b)));
    }

    /// Makes the books from the blocks kept back, writes them, and then those blocks.
    fn start(&mut self) -> io::Result<()> {
        let Some(blocks) = &self.waiting else { return Ok(()) };
        self.coder.learn(blocks);
        self.recount();
        let blocks = self.waiting.take().unwrap_or_default();
        self.ogg.packet(&self.coder.header(), 0, 0)?;
        self.ogg.flush(0, 0)?;
        blocks.iter().try_for_each(|b| self.packet(self.coder.packet(b), b.end))
    }

    /// Holds a packet and writes the one held before. Nothing follows one that ends the sound.
    fn packet(&mut self, packet: Vec<u8>, end: u64) -> io::Result<()> {
        match self.held.replace((packet, end)) {
            Some(last) if last.1 >= self.samples => self.held = Some(last),
            Some((packet, end)) => self.ogg.packet(&packet, end, 0)?,
            None => {}
        }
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

#[cfg(test)]
mod tests;
