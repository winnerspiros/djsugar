//! The formats sound is exported in, each with its quality, and a writer that streams stereo into any of them.

use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use crate::resample::Quality;

/// A file format and its quality: kbit/s for Opus, MP3 and Vorbis, bits for FLAC and WAV (32 for float WAV).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudioFormat {
    Opus(u32),
    Mp3(u32),
    Flac(u16),
    Wav(u16),
    Vorbis(u32),
}

/// Each kind at its usual quality, Opus first as the default.
pub const KINDS: [AudioFormat; 5] = [
    AudioFormat::Opus(160),
    AudioFormat::Mp3(320),
    AudioFormat::Flac(24),
    AudioFormat::Wav(24),
    AudioFormat::Vorbis(192),
];
/// Opus is only made at 48 kHz.
pub const OPUS_RATE: u32 = 48_000;

/// Every format and quality offered, by kind, as a menu lists them; [`NAMES`] are their labels.
pub const CHOICES: [AudioFormat; 19] = [
    AudioFormat::Opus(96),
    AudioFormat::Opus(128),
    AudioFormat::Opus(160),
    AudioFormat::Opus(192),
    AudioFormat::Opus(256),
    AudioFormat::Mp3(128),
    AudioFormat::Mp3(192),
    AudioFormat::Mp3(256),
    AudioFormat::Mp3(320),
    AudioFormat::Flac(16),
    AudioFormat::Flac(24),
    AudioFormat::Wav(16),
    AudioFormat::Wav(24),
    AudioFormat::Wav(32),
    AudioFormat::Vorbis(128),
    AudioFormat::Vorbis(160),
    AudioFormat::Vorbis(192),
    AudioFormat::Vorbis(256),
    AudioFormat::Vorbis(320),
];
pub const NAMES: [&str; 19] = [
    "Opus 96 kbit/s",
    "Opus 128 kbit/s",
    "Opus 160 kbit/s",
    "Opus 192 kbit/s",
    "Opus 256 kbit/s",
    "MP3 128 kbit/s",
    "MP3 192 kbit/s",
    "MP3 256 kbit/s",
    "MP3 320 kbit/s",
    "FLAC 16 bit",
    "FLAC 24 bit",
    "WAV 16 bit",
    "WAV 24 bit",
    "WAV 32 bit float",
    "Vorbis 128 kbit/s",
    "Vorbis 160 kbit/s",
    "Vorbis 192 kbit/s",
    "Vorbis 256 kbit/s",
    "Vorbis 320 kbit/s",
];

impl Default for AudioFormat {
    fn default() -> Self {
        KINDS[0]
    }
}

impl AudioFormat {
    /// The kind alone: "Opus", "MP3", "FLAC", "WAV" or "Vorbis".
    pub fn kind(self) -> &'static str {
        match self {
            AudioFormat::Opus(_) => "Opus",
            AudioFormat::Mp3(_) => "MP3",
            AudioFormat::Flac(_) => "FLAC",
            AudioFormat::Wav(_) => "WAV",
            AudioFormat::Vorbis(_) => "Vorbis",
        }
    }

    /// The qualities this kind offers, as [`quality`](Self::quality) numbers.
    pub fn qualities(self) -> &'static [u32] {
        match self {
            AudioFormat::Opus(_) => &[96, 128, 160, 192, 256],
            AudioFormat::Mp3(_) => &[128, 192, 256, 320],
            AudioFormat::Flac(_) => &[16, 24],
            AudioFormat::Wav(_) => &[16, 24, 32],
            AudioFormat::Vorbis(_) => &[128, 160, 192, 256, 320],
        }
    }

    pub fn quality(self) -> u32 {
        match self {
            AudioFormat::Opus(k) | AudioFormat::Mp3(k) | AudioFormat::Vorbis(k) => k,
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
            AudioFormat::Vorbis(_) => AudioFormat::Vorbis(q),
        }
    }

    /// The quality in words: "160 kbit/s", "24 bit", "32 bit float".
    pub fn quality_name(self) -> String {
        match self {
            AudioFormat::Opus(k) | AudioFormat::Mp3(k) | AudioFormat::Vorbis(k) => format!("{k} kbit/s"),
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
            AudioFormat::Vorbis(_) => "ogg",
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

    /// The rate a file of sound at `rate` is made at: Opus at 48 kHz, MP3 and Vorbis at the nearest they take.
    pub fn rate(self, rate: u32) -> u32 {
        match self {
            AudioFormat::Opus(_) => OPUS_RATE,
            AudioFormat::Mp3(_) if sugar_mp3::RATES.contains(&rate) => rate,
            AudioFormat::Vorbis(_) if sugar_vorbis::RATES.contains(&rate) => rate,
            AudioFormat::Mp3(_) | AudioFormat::Vorbis(_) if rate.is_multiple_of(OPUS_RATE) => OPUS_RATE,
            AudioFormat::Mp3(_) | AudioFormat::Vorbis(_) => 44_100,
            _ => rate,
        }
    }

    /// Its place in [`CHOICES`], as a menu setting keeps it.
    pub fn index(self) -> u8 {
        CHOICES.iter().position(|&c| c == self).unwrap_or(0) as u8
    }

    /// The format at `index` in [`CHOICES`], the default past the end.
    pub fn at(index: u8) -> Self {
        CHOICES.get(usize::from(index)).copied().unwrap_or_default()
    }
}

/// Stereo brought to the rate an encoder takes, as it comes.
struct Convert {
    r: crate::resample::Resampler,
    pending: Vec<f32>,
    out: Vec<f32>,
    rates: (u64, u64),
    /// Frames fed in and made.
    counts: (u64, u64),
}

impl Convert {
    fn new(from: u32, to: u32) -> Self {
        Convert {
            r: crate::resample::Resampler::new(2, from, to, Quality::Best),
            pending: Vec::new(),
            out: Vec::new(),
            rates: (u64::from(from), u64::from(to)),
            counts: (0, 0),
        }
    }

    /// What `s` and the samples held before make at the new rate.
    fn feed(&mut self, s: &[f32]) -> &[f32] {
        self.counts.0 += (s.len() / 2) as u64;
        self.pending.extend_from_slice(s);
        let n = self.r.makes(self.pending.len() / 2);
        let used = self.r.needed(n);
        self.out.resize(n * 2, 0.0);
        self.r.process(&self.pending[..used * 2], &mut self.out);
        self.pending.drain(..used * 2);
        self.counts.1 += n as u64;
        &self.out
    }

    /// The filter's last taps, flushed out with silence, cut to as many frames as were fed at the new rate.
    fn flush(&mut self) -> &[f32] {
        let want = self.counts.0 * self.rates.1 / self.rates.0;
        let room = want.saturating_sub(self.counts.1) as usize;
        let n = self.feed(&vec![0.0; 2 * 64]).len() / 2;
        self.out.truncate(2 * n.min(room));
        &self.out
    }
}

/// Writes interleaved stereo, -1..1, into a file of an [`AudioFormat`], at any rate: Opus, MP3 and Vorbis convert it.
pub struct ExportWriter {
    file: Encoder,
    convert: Option<Box<Convert>>,
}

enum Encoder {
    Opus(Box<sugar_opus::OggOpusWriter<BufWriter<File>>>, [Vec<f32>; 2]),
    Mp3(Box<sugar_mp3::Mp3Writer<BufWriter<File>>>, [Vec<f32>; 2]),
    Vorbis(Box<sugar_vorbis::OggVorbisWriter<BufWriter<File>>>, [Vec<f32>; 2]),
    Flac(crate::FlacFile),
    Wav { out: BufWriter<File>, bits: u16, bytes: u64 },
}

impl std::fmt::Debug for ExportWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ExportWriter")
    }
}

impl ExportWriter {
    /// A file at `path` of sound at `rate`, written at [`AudioFormat::rate`]'s.
    pub fn create(path: &Path, format: AudioFormat, rate: u32) -> io::Result<Self> {
        let to = format.rate(rate);
        let convert = (to != rate).then(|| Box::new(Convert::new(rate, to)));
        Ok(ExportWriter { file: Encoder::create(path, format, to)?, convert })
    }

    /// Interleaved stereo; FLAC and WAV round without dither, so the caller dithers as it chooses.
    pub fn write(&mut self, s: &[f32]) -> io::Result<()> {
        match &mut self.convert {
            Some(c) => self.file.write(c.feed(s)),
            None => self.file.write(s),
        }
    }

    pub fn finish(mut self) -> io::Result<()> {
        if let Some(c) = &mut self.convert {
            self.file.write(c.flush())?;
        }
        self.file.finish()
    }
}

impl Encoder {
    fn create(path: &Path, format: AudioFormat, rate: u32) -> io::Result<Self> {
        let out = || File::create(path).map(BufWriter::new);
        Ok(match format {
            AudioFormat::Opus(k) => {
                Encoder::Opus(Box::new(sugar_opus::OggOpusWriter::new(out()?, rate, k * 1000)?), Default::default())
            }
            AudioFormat::Mp3(k) => {
                Encoder::Mp3(Box::new(sugar_mp3::Mp3Writer::new(out()?, rate, k)?), Default::default())
            }
            AudioFormat::Vorbis(k) => {
                Encoder::Vorbis(Box::new(sugar_vorbis::OggVorbisWriter::new(out()?, rate, k)?), Default::default())
            }
            AudioFormat::Flac(bits) => Encoder::Flac(crate::FlacFile::create(path, rate, bits)?),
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
                Encoder::Wav { out, bits: width, bytes: 0 }
            }
        })
    }

    fn write(&mut self, s: &[f32]) -> io::Result<()> {
        let split = |[l, r]: &mut [Vec<f32>; 2]| {
            l.clear();
            r.clear();
            for x in s.as_chunks::<2>().0 {
                l.push(x[0]);
                r.push(x[1]);
            }
        };
        match self {
            Encoder::Flac(f) => f.write(s),
            Encoder::Opus(w, lr) => {
                split(lr);
                w.push(&lr[0], &lr[1])
            }
            Encoder::Mp3(w, lr) => {
                split(lr);
                w.push(&lr[0], &lr[1])
            }
            Encoder::Vorbis(w, lr) => {
                split(lr);
                w.push(&lr[0], &lr[1])
            }
            Encoder::Wav { out, bits, bytes } => {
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

    fn finish(self) -> io::Result<()> {
        match self {
            Encoder::Flac(f) => f.finish(),
            Encoder::Opus(w, _) => w.finish()?.flush(),
            Encoder::Mp3(w, _) => w.finish()?.flush(),
            Encoder::Vorbis(w, _) => w.finish()?.flush(),
            Encoder::Wav { mut out, bytes, .. } => {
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

    #[test]
    fn mp3_and_vorbis_keep_a_rate_they_take_and_move_others_to_the_nearest() {
        for f in [AudioFormat::Mp3(192), AudioFormat::Vorbis(192)] {
            assert_eq!([32_000, 44_100, 96_000, 22_050].map(|r| f.rate(r)), [32_000, 44_100, 48_000, 44_100], "{f:?}");
        }
        assert_eq!(AudioFormat::Opus(128).rate(44_100), 48_000);
    }

    fn tone(rate: u32, n: usize) -> Vec<f32> {
        let w = |hz: f32, i: usize| 0.3 * (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin();
        (0..n).flat_map(|i| [w(330.0, i), w(550.0, i)]).collect()
    }

    /// Drums ringing out: smooth, low and long, where a predictor once ran away and a block took 33 MB.
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound encoded, interpreted")]
    #[test]
    fn a_flac_of_smooth_sound_is_never_larger_than_its_samples_and_reads_back_whole() {
        let rate = 44_100;
        let dir = std::env::temp_dir().join(format!("djsugar-audio-flac-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (n, (hz, fall)) in
            [(41.0, 3.0), (48.0, 5.0), (55.0, 8.0), (30.0, 14.0), (110.0, 6.0)].into_iter().enumerate()
        {
            let ring = |i: usize, hit: usize| {
                let t = i.checked_sub(hit)? as f64 / f64::from(rate);
                let bend = 1.0 + 3.0 * (-t * 30.0).exp();
                Some((0.7 * (std::f64::consts::TAU * hz * t * bend).sin() * (-t * fall).exp()) as f32)
            };
            let x: Vec<f32> = (0..rate as usize * 4)
                .flat_map(|i| {
                    let v: f32 = [0, 21_000, 64_000].iter().filter_map(|&h| ring(i, h)).sum();
                    [v, v]
                })
                .collect();
            let path = dir.join(format!("{n}.flac"));
            write_file(&path, AudioFormat::Flac(24), rate, &x).unwrap();
            let size = std::fs::metadata(&path).unwrap().len();
            assert!(size < x.len() as u64 * 3, "{hz} Hz: {size} bytes");
            let got = crate::decode::decode(&path).unwrap();
            assert_eq!(got.len() * 2, x.len());
            let off =
                (0..got.len()).map(|i| (got.frame(i)[0] - x[i * 2].clamp(-1.0, 1.0)).abs()).fold(0.0f32, f32::max);
            assert!(off < 1e-5, "{hz} Hz: off by {off}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound encoded, interpreted")]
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

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound encoded, interpreted")]
    #[test]
    fn sound_at_another_rate_is_converted_for_the_encoders_that_need_it() {
        let dir = std::env::temp_dir().join(format!("djsugar-audio-rate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (format, from, to) in [
            (AudioFormat::Opus(160), 44_100, 48_000),
            (AudioFormat::Mp3(256), 96_000, 48_000),
            (AudioFormat::Vorbis(192), 88_200, 44_100),
        ] {
            let path = dir.join(format!("r.{}", format.extension()));
            let n = from as usize * 2;
            write_file(&path, format, from, &tone(from, n)).unwrap();
            let got = crate::decode::decode(&path).unwrap();
            assert_eq!(got.sample_rate, to);
            let want = n * to as usize / from as usize;
            assert!(got.len().abs_diff(want) < 64, "{}: {} frames for {want}", format.label(), got.len());
            let x = tone(to, want);
            let y: Vec<f32> = (0..got.len()).flat_map(|i| got.frame(i)).collect();
            let best = (0..48)
                .map(|lag| {
                    let (s, e) = (8000..x.len() - 200).fold((0f64, 0f64), |(s, e), i| {
                        let d = x[i] - y.get(i + 2 * lag).copied().unwrap_or(0.0);
                        (s + f64::from(x[i] * x[i]), e + f64::from(d * d))
                    });
                    10.0 * (s / e.max(1e-20)).log10()
                })
                .fold(f64::MIN, f64::max);
            assert!(best > 25.0, "{} converted from {from} Hz: {best:.1} dB", format.label());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_quality_of_every_kind_is_a_choice_named_by_its_label() {
        for kind in KINDS {
            for &q in kind.qualities() {
                let f = kind.with_quality(q);
                assert_eq!(AudioFormat::at(f.index()), f);
                assert_eq!(NAMES[usize::from(f.index())], f.label());
            }
        }
        assert_eq!(CHOICES.len(), KINDS.iter().map(|k| k.qualities().len()).sum::<usize>());
        assert_eq!(AudioFormat::at(200), AudioFormat::Opus(160));
        assert_eq!(AudioFormat::Mp3(320).with_quality(7), AudioFormat::Mp3(320));
        assert_eq!(AudioFormat::Opus(96).extension(), "opus");
        assert_eq!(AudioFormat::Mp3(128).rate(96_000), 48_000);
        assert_eq!(AudioFormat::Mp3(128).rate(88_200), 44_100);
    }
}
