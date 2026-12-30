//! The formats sound is exported in, each with its quality, and a writer that streams stereo into any of them.

use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

/// A file format and its quality: kbit/s for Opus and MP3, bits for FLAC and WAV (32 for float WAV).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudioFormat {
    Opus(u32),
    Mp3(u32),
    Flac(u16),
    Wav(u16),
}

/// Each kind at its usual quality, Opus first as the default.
pub const KINDS: [AudioFormat; 4] =
    [AudioFormat::Opus(160), AudioFormat::Mp3(320), AudioFormat::Flac(24), AudioFormat::Wav(24)];
/// Opus is only made at 48 kHz.
pub const OPUS_RATE: u32 = 48_000;

impl Default for AudioFormat {
    fn default() -> Self {
        KINDS[0]
    }
}

impl AudioFormat {
    /// The kind alone: "Opus", "MP3", "FLAC" or "WAV".
    pub fn kind(self) -> &'static str {
        match self {
            AudioFormat::Opus(_) => "Opus",
            AudioFormat::Mp3(_) => "MP3",
            AudioFormat::Flac(_) => "FLAC",
            AudioFormat::Wav(_) => "WAV",
        }
    }

    /// The qualities this kind offers, as [`quality`](Self::quality) numbers.
    pub fn qualities(self) -> &'static [u32] {
        match self {
            AudioFormat::Opus(_) => &[96, 128, 160, 192, 256],
            AudioFormat::Mp3(_) => &[128, 192, 256, 320],
            AudioFormat::Flac(_) => &[16, 24],
            AudioFormat::Wav(_) => &[16, 24, 32],
        }
    }

    pub fn quality(self) -> u32 {
        match self {
            AudioFormat::Opus(k) | AudioFormat::Mp3(k) => k,
            AudioFormat::Flac(b) | AudioFormat::Wav(b) => u32::from(b),
        }
    }

    /// The same kind at `q`, or at its usual quality when it offers no `q`.
    pub fn with_quality(self, q: u32) -> Self {
        let q = if self.qualities().contains(&q) {
            q
        } else {
            KINDS.iter().find(|k| k.kind() == self.kind()).map_or(q, |k| k.quality())
        };
        match self {
            AudioFormat::Opus(_) => AudioFormat::Opus(q),
            AudioFormat::Mp3(_) => AudioFormat::Mp3(q),
            AudioFormat::Flac(_) => AudioFormat::Flac(q as u16),
            AudioFormat::Wav(_) => AudioFormat::Wav(q as u16),
        }
    }

    /// The quality in words: "160 kbit/s", "24 bit", "32 bit float".
    pub fn quality_name(self) -> String {
        match self {
            AudioFormat::Opus(k) | AudioFormat::Mp3(k) => format!("{k} kbit/s"),
            AudioFormat::Wav(32) => "32 bit float".into(),
            AudioFormat::Flac(b) | AudioFormat::Wav(b) => format!("{b} bit"),
        }
    }

    /// Kind and quality: "Opus 160 kbit/s".
    pub fn label(self) -> String {
        format!("{} {}", self.kind(), self.quality_name())
    }

    pub fn extension(self) -> &'static str {
        match self {
            AudioFormat::Opus(_) => "opus",
            AudioFormat::Mp3(_) => "mp3",
            AudioFormat::Flac(_) => "flac",
            AudioFormat::Wav(_) => "wav",
        }
    }

    pub fn lossless(self) -> bool {
        matches!(self, AudioFormat::Flac(_) | AudioFormat::Wav(_))
    }

    /// The bits samples are rounded to, for dither; 0 where the encoder takes floats.
    pub fn bits(self) -> u16 {
        match self {
            AudioFormat::Flac(b) | AudioFormat::Wav(b) if b < 32 => b,
            _ => 0,
        }
    }

    /// The rate a file of sound at `rate` is made at: Opus at 48 kHz, MP3 at the nearest it takes.
    pub fn rate(self, rate: u32) -> u32 {
        match self {
            AudioFormat::Opus(_) => OPUS_RATE,
            AudioFormat::Mp3(_) if sugar_mp3::RATES.contains(&rate) => rate,
            AudioFormat::Mp3(_) if rate.is_multiple_of(OPUS_RATE) => OPUS_RATE,
            AudioFormat::Mp3(_) => 44_100,
            _ => rate,
        }
    }

    /// As kept in the preferences: "opus 160".
    pub fn key(self) -> String {
        format!("{} {}", self.extension(), self.quality())
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let (ext, q) = key.split_once(' ')?;
        let kind = KINDS.into_iter().find(|k| k.extension() == ext)?;
        let q: u32 = q.parse().ok()?;
        kind.qualities().contains(&q).then(|| kind.with_quality(q))
    }
}

/// Writes interleaved stereo, -1..1, into a file of an [`AudioFormat`].
pub enum ExportWriter {
    Opus(Box<sugar_opus::OggOpusWriter<BufWriter<File>>>, [Vec<f32>; 2]),
    Mp3(Box<sugar_mp3::Mp3Writer<BufWriter<File>>>, [Vec<f32>; 2]),
    Flac(crate::FlacFile),
    Wav { out: BufWriter<File>, bits: u16, bytes: u64 },
}

impl std::fmt::Debug for ExportWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ExportWriter")
    }
}

impl ExportWriter {
    /// A file at `path` of sound at `rate`, which must be [`AudioFormat::rate`]'s for the format.
    pub fn create(path: &Path, format: AudioFormat, rate: u32) -> io::Result<Self> {
        let out = || File::create(path).map(BufWriter::new);
        Ok(match format {
            AudioFormat::Opus(k) => ExportWriter::Opus(
                Box::new(sugar_opus::OggOpusWriter::new(out()?, rate, k * 1000)?),
                Default::default(),
            ),
            AudioFormat::Mp3(k) => {
                ExportWriter::Mp3(Box::new(sugar_mp3::Mp3Writer::new(out()?, rate, k)?), Default::default())
            }
            AudioFormat::Flac(bits) => ExportWriter::Flac(crate::FlacFile::create(path, rate, bits)?),
            AudioFormat::Wav(bits) => {
                let mut out = out()?;
                let (tag, width): (u16, u16) = if bits >= 32 { (3, 32) } else { (1, bits) };
                let block = 2 * width / 8;
                out.write_all(b"RIFF\0\0\0\0WAVEfmt ")?;
                out.write_all(&16u32.to_le_bytes())?;
                out.write_all(&tag.to_le_bytes())?;
                out.write_all(&2u16.to_le_bytes())?;
                out.write_all(&rate.to_le_bytes())?;
                out.write_all(&(rate * u32::from(block)).to_le_bytes())?;
                out.write_all(&block.to_le_bytes())?;
                out.write_all(&width.to_le_bytes())?;
                out.write_all(b"data\0\0\0\0")?;
                ExportWriter::Wav { out, bits: width, bytes: 0 }
            }
        })
    }

    /// Interleaved stereo; FLAC and WAV round without dither, so the caller dithers as it chooses.
    pub fn write(&mut self, s: &[f32]) -> io::Result<()> {
        let split = |[l, r]: &mut [Vec<f32>; 2]| {
            l.clear();
            r.clear();
            for x in s.as_chunks::<2>().0 {
                l.push(x[0]);
                r.push(x[1]);
            }
        };
        match self {
            ExportWriter::Flac(f) => f.write(s),
            ExportWriter::Opus(w, lr) => {
                split(lr);
                w.push(&lr[0], &lr[1])
            }
            ExportWriter::Mp3(w, lr) => {
                split(lr);
                w.push(&lr[0], &lr[1])
            }
            ExportWriter::Wav { out, bits, bytes } => {
                for &x in s {
                    if *bits == 32 {
                        out.write_all(&x.to_le_bytes())?;
                    } else {
                        let full = ((1i32 << (*bits - 1)) - 1) as f32;
                        let v = (x.clamp(-1.0, 1.0) * full).round() as i32;
                        out.write_all(&v.to_le_bytes()[..usize::from(*bits / 8)])?;
                    }
                }
                *bytes += (s.len() * usize::from(*bits / 8)) as u64;
                Ok(())
            }
        }
    }

    pub fn finish(self) -> io::Result<()> {
        match self {
            ExportWriter::Flac(f) => f.finish(),
            ExportWriter::Opus(w, _) => w.finish()?.flush(),
            ExportWriter::Mp3(w, _) => w.finish()?.flush(),
            ExportWriter::Wav { mut out, bytes, .. } => {
                let data = u32::try_from(bytes).unwrap_or(u32::MAX);
                out.seek(SeekFrom::Start(4))?;
                out.write_all(&data.saturating_add(36).to_le_bytes())?;
                out.seek(SeekFrom::Start(40))?;
                out.write_all(&data.to_le_bytes())?;
                out.flush()
            }
        }
    }
}

/// Writes `frames` of interleaved stereo at `rate` to `path` in `format`, in one go.
pub fn write_file(path: &Path, format: AudioFormat, rate: u32, frames: &[f32]) -> io::Result<()> {
    let mut w = ExportWriter::create(path, format, rate)?;
    for chunk in frames.chunks(8192) {
        w.write(chunk)?;
    }
    w.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, n: usize) -> Vec<f32> {
        let w = |hz: f32, i: usize| 0.3 * (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin();
        (0..n).flat_map(|i| [w(330.0, i), w(550.0, i)]).collect()
    }

    #[test]
    fn every_format_reads_back_through_our_decoder_the_same_length_and_close() {
        let dir = std::env::temp_dir().join(format!("djsugar-audio-out-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for kind in KINDS {
            for &q in kind.qualities() {
                let format = kind.with_quality(q);
                let rate = format.rate(44_100);
                let x = tone(rate, rate as usize * 2 + 333);
                let path = dir.join(format!("t-{q}.{}", format.extension()));
                write_file(&path, format, rate, &x).unwrap();
                let got = crate::decode::decode(&path).unwrap();
                assert_eq!(got.sample_rate, rate, "{}", format.label());
                let y: Vec<f32> = (0..got.len()).flat_map(|i| got.frame(i)).collect();
                assert_eq!(y.len(), x.len(), "{} keeps its length", format.label());
                let skip = 4000;
                let (s, n) = x[skip..]
                    .iter()
                    .zip(&y[skip..])
                    .fold((0f64, 0f64), |(s, n), (a, b)| (s + f64::from(a * a), n + f64::from((a - b) * (a - b))));
                let snr = 10.0 * (s / n.max(1e-20)).log10();
                let want = if format.lossless() { 80.0 } else { 25.0 };
                assert!(snr > want, "{}: {snr:.1} dB", format.label());
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_format_keeps_as_its_key_and_unknown_qualities_fall_back() {
        for kind in KINDS {
            for &q in kind.qualities() {
                let f = kind.with_quality(q);
                assert_eq!(AudioFormat::from_key(&f.key()), Some(f));
            }
        }
        assert_eq!(AudioFormat::from_key("mp3 100"), None);
        assert_eq!(AudioFormat::Mp3(320).with_quality(7), AudioFormat::Mp3(320));
        assert_eq!(AudioFormat::Opus(96).extension(), "opus");
        assert_eq!(AudioFormat::Mp3(128).rate(96_000), 48_000);
        assert_eq!(AudioFormat::Mp3(128).rate(88_200), 44_100);
    }
}
