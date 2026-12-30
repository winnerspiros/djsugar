//! DJ Sugar's own MP3 encoder: MPEG-1 Layer III, constant bitrate, joint (mid/side) stereo, long blocks.
//!
//! [`Mp3Writer`] takes stereo at 32, 44.1 or 48 kHz and writes a stream led by an Info frame that tells
//! players the frame count and the encoder's delay and padding, so the sound plays back sample exact.

mod bits;
mod quant;
mod tables;

use std::f32::consts::PI;
use std::io::{self, Seek, SeekFrom, Write};

use bits::Bits;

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

/// The bitrates offered, in kbit/s.
pub fn bitrate_ok(kbits: u32) -> bool {
    BITRATES[1..].contains(&kbits)
}

/// Writes stereo as MP3 at a constant bitrate.
#[derive(Debug)]
pub struct Mp3Writer<W: Write + Seek> {
    out: W,
    rate_ix: usize,
    kbits: u32,
    rate: u32,
    /// Bytes of padding owed so frames average the bitrate exactly.
    slack: u64,
    pending: [Vec<f32>; 2],
    fifo: [[f32; 512]; 2],
    /// Last granule's subband samples per channel, for the MDCT's overlap.
    prev: [[[f32; 18]; 32]; 2],
    frames: u32,
    samples: u64,
    bytes: u64,
    cosines: Box<[[f32; 64]; 32]>,
    mdct: Box<[[f32; 36]; 18]>,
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
        let mut cosines = Box::new([[0.0; 64]; 32]);
        for (k, row) in cosines.iter_mut().enumerate() {
            for (i, c) in row.iter_mut().enumerate() {
                *c = ((2 * k + 1) as f32 * (i as f32 - 16.0) * PI / 64.0).cos();
            }
        }
        let mut mdct = Box::new([[0.0; 36]; 18]);
        for (k, row) in mdct.iter_mut().enumerate() {
            for (i, c) in row.iter_mut().enumerate() {
                let w = (PI / 36.0 * (i as f32 + 0.5)).sin();
                // A ninth undoes the gain the overlapped inverse adds back.
                *c = w / 9.0 * (PI / 72.0 * (2 * i + 1 + 18) as f32 * (2 * k + 1) as f32).cos();
            }
        }
        // Above this the bits go further spent on what is heard: about 16 kHz at 128 kbit/s, 20 kHz from 256.
        let top = (8_000.0 + 50.0 * kbits as f32).min(20_000.0);
        let cutoff = ((top / (rate as f32 / 2.0)) * GRANULE as f32).min(GRANULE as f32) as usize;
        let mut w = Mp3Writer {
            out,
            rate_ix,
            kbits,
            rate,
            slack: 0,
            pending: [Vec::new(), Vec::new()],
            fifo: [[0.0; 512]; 2],
            prev: [[[0.0; 18]; 32]; 2],
            frames: 0,
            samples: 0,
            bytes: 0,
            cosines,
            mdct,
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
        while self.pending[0].len() >= FRAME {
            let l: Vec<f32> = self.pending[0].drain(..FRAME).collect();
            let r: Vec<f32> = self.pending[1].drain(..FRAME).collect();
            self.frame(&l, &r)?;
        }
        Ok(())
    }

    /// Flushes the last frames and fills the Info frame in: the stream back.
    pub fn finish(mut self) -> io::Result<W> {
        // Enough silence after the sound to flush the delay through, out to a whole frame.
        let flush = DELAY + DECODER_DELAY;
        let total = self.pending[0].len() + flush;
        let tail = total.div_ceil(FRAME) * FRAME - self.pending[0].len();
        let zeros = vec![0.0; tail];
        let samples = self.samples;
        self.push(&zeros.clone(), &zeros)?;
        self.samples = samples;
        let info = self.info();
        self.out.seek(SeekFrom::Start(0))?;
        self.out.write_all(&info)?;
        self.out.seek(SeekFrom::End(0))?;
        self.out.flush()?;
        Ok(self.out)
    }

    fn header(&self, b: &mut Bits, pad: bool, joint: bool) {
        let ix = BITRATES.iter().position(|&k| k == self.kbits).unwrap_or(9);
        b.put(0x7ff, 11);
        b.put(0b11, 2); // MPEG-1
        b.put(0b01, 2); // Layer III
        b.put(1, 1); // no CRC
        b.put(ix as u32, 4);
        b.put(self.rate_ix as u32, 2);
        b.put(u32::from(pad), 1);
        b.put(0, 1);
        b.put(if joint { 0b01 } else { 0b00 }, 2);
        b.put(if joint { 0b10 } else { 0 }, 2); // mid/side on, intensity off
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

    /// The 32 subband samples for the next 32 input samples of `ch`.
    fn analyse(&mut self, ch: usize, input: &[f32], out: &mut [f32; 32]) {
        let x = &mut self.fifo[ch];
        x.copy_within(0..480, 32);
        for (k, &s) in input.iter().enumerate() {
            x[31 - k] = s;
        }
        let mut y = [0.0f32; 64];
        for (i, yi) in y.iter_mut().enumerate() {
            *yi = (0..8).map(|j| tables::WINDOW32[i + 64 * j] * x[i + 64 * j]).sum::<f32>() / 32.0;
        }
        for (k, o) in out.iter_mut().enumerate() {
            *o = self.cosines[k].iter().zip(&y).map(|(c, y)| c * y).sum();
        }
    }

    /// The 576 spectral lines of one granule of `ch`.
    fn spectrum(&mut self, ch: usize, input: &[f32]) -> [f32; GRANULE] {
        let mut sub = [[0.0f32; 18]; 32];
        for t in 0..18 {
            let mut s = [0.0; 32];
            self.analyse(ch, &input[t * 32..t * 32 + 32], &mut s);
            for (sb, v) in s.into_iter().enumerate() {
                // Odd subbands come frequency inverted out of the filter bank.
                sub[sb][t] = if sb % 2 == 1 && t % 2 == 1 { -v } else { v };
            }
        }
        let mut xr = [0.0f32; GRANULE];
        for sb in 0..32 {
            let mut z = [0.0f32; 36];
            z[..18].copy_from_slice(&self.prev[ch][sb]);
            z[18..].copy_from_slice(&sub[sb]);
            for k in 0..18 {
                xr[sb * 18 + k] = self.mdct[k].iter().zip(&z).map(|(c, z)| c * z).sum();
            }
        }
        self.prev[ch] = sub;
        const C: [f32; 8] = [-0.6, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037];
        for sb in 1..32 {
            for (i, c) in C.iter().enumerate() {
                let n = (1.0 + c * c).sqrt();
                let (cs, ca) = (1.0 / n, c / n);
                let (lo, hi) = (xr[sb * 18 - 1 - i], xr[sb * 18 + i]);
                xr[sb * 18 - 1 - i] = lo * cs + hi * ca;
                xr[sb * 18 + i] = hi * cs - lo * ca;
            }
        }
        xr[self.cutoff..].fill(0.0);
        xr
    }

    fn frame(&mut self, l: &[f32], r: &[f32]) -> io::Result<()> {
        let (len, pad) = self.frame_len();
        let mut lines = [[[0.0f32; GRANULE]; 2]; 2];
        for gr in 0..2 {
            let span = gr * GRANULE..(gr + 1) * GRANULE;
            let (a, b) = (self.spectrum(0, &l[span.clone()]), self.spectrum(1, &r[span]));
            for i in 0..GRANULE {
                let s = std::f32::consts::FRAC_1_SQRT_2;
                lines[gr][0][i] = (a[i] + b[i]) * s;
                lines[gr][1][i] = (a[i] - b[i]) * s;
            }
        }
        let bands = &BANDS[self.rate_ix];
        let mut budget = (len - 4 - 32) * 8;
        let mut coded = Vec::with_capacity(4);
        for (n, part) in lines.iter().flatten().enumerate() {
            let share = (budget / (4 - n)).min(4095);
            let g = quant::Granule::fit(part, bands, share);
            budget -= g.bits;
            coded.push(g);
        }
        let mut b = Bits::default();
        self.header(&mut b, pad, true);
        b.put(0, 9); // no bit reservoir
        b.put(0, 3);
        b.put(0, 8);
        for g in &coded {
            g.side(&mut b);
        }
        for g in &coded {
            g.main(&mut b);
        }
        let mut v = b.into_bytes();
        v.resize(len, 0);
        self.out.write_all(&v)?;
        self.frames += 1;
        self.bytes += len as u64;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
