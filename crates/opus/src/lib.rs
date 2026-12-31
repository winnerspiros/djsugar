//! DJ Sugar's own Opus encoder: CELT-only, fullband stereo, 20 ms frames, in Ogg (RFC 6716, RFC 7845).
//!
//! [`OggOpusWriter`] takes 48 kHz stereo and writes a complete `.opus` stream.

// The bit arithmetic follows the RFC's reference C, whose shifts and products read as they are written there.
#![allow(clippy::precedence, clippy::needless_range_loop, clippy::int_plus_one, clippy::excessive_precision)]

mod alloc;
mod bands;
mod celt;
mod mdct;
pub mod ogg;
mod pvq;
mod range;
mod tables;

pub use celt::{CeltEncoder, FRAME};

pub mod quality;
mod share;
pub use share::{LoadMeter, StemLoad, share_bitrate, share_by_trial};

use std::io::{self, Write};

/// Samples the decoder drops at the start: the overlap plus the lookahead libopus also leaves.
pub const PRE_SKIP: u16 = 312;
/// Zeros fed ahead of the sound so it comes out [`PRE_SKIP`] samples in.
const LEAD: usize = 192;

/// Writes 48 kHz stereo as Ogg Opus.
#[derive(Debug)]
pub struct OggOpusWriter<W: Write> {
    enc: CeltEncoder,
    ogg: ogg::Writer<W>,
    pending: [Vec<f32>; 2],
    frames_in: u64,
    granule: u64,
}

impl<W: Write> OggOpusWriter<W> {
    /// `input_rate` is only recorded in the header; the samples must be at 48 kHz.
    pub fn new(out: W, input_rate: u32, bitrate: u32) -> io::Result<Self> {
        let mut ogg = ogg::Writer::new(out, 0x5355_4752);
        let mut head = b"OpusHead".to_vec();
        head.push(1);
        head.push(2);
        head.extend_from_slice(&PRE_SKIP.to_le_bytes());
        head.extend_from_slice(&input_rate.to_le_bytes());
        head.extend_from_slice(&0i16.to_le_bytes());
        head.push(0);
        ogg.packet(&head, 0, ogg::BOS)?;
        ogg.flush(0, 0)?;
        let mut tags = b"OpusTags".to_vec();
        let vendor = b"djsugar";
        tags.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
        tags.extend_from_slice(vendor);
        tags.extend_from_slice(&0u32.to_le_bytes());
        ogg.packet(&tags, 0, 0)?;
        ogg.flush(0, 0)?;
        Ok(OggOpusWriter {
            enc: CeltEncoder::new(bitrate),
            ogg,
            pending: [vec![0.0; LEAD], vec![0.0; LEAD]],
            frames_in: 0,
            granule: 0,
        })
    }

    /// Adds samples of both channels (`-1..1`).
    pub fn push(&mut self, left: &[f32], right: &[f32]) -> io::Result<()> {
        self.pending[0].extend_from_slice(left);
        self.pending[1].extend_from_slice(right);
        self.frames_in += left.len() as u64;
        self.drain(false)
    }

    fn drain(&mut self, last: bool) -> io::Result<()> {
        let mut used = 0;
        while self.pending[0].len() - used >= FRAME {
            let pkt = self.enc.encode([&self.pending[0][used..], &self.pending[1][used..]]);
            used += FRAME;
            self.granule += FRAME as u64;
            let end = last && self.pending[0].len() - used < FRAME;
            let granule = if end { self.frames_in + u64::from(PRE_SKIP) } else { self.granule };
            self.ogg.packet(&pkt, granule, if end { ogg::EOS } else { 0 })?;
        }
        for p in &mut self.pending {
            p.drain(..used);
        }
        Ok(())
    }

    /// Codes what is left, ends the stream and gives the output back.
    pub fn finish(mut self) -> io::Result<W> {
        // Enough zeros to bring the last sample out of the overlap.
        let have = self.pending[0].len();
        let need = (have + 120).div_ceil(FRAME) * FRAME;
        for p in &mut self.pending {
            p.resize(need.max(FRAME), 0.0);
        }
        self.drain(true)?;
        self.ogg.finish()
    }
}

#[cfg(test)]
mod tests;
