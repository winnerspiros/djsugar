//! Decodes a whole audio file into memory with Symphonia.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, Track, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Duration, TimeBase};

use crate::track::{Audio, AudioWriter, Depth};
use symphonia::core::codecs::registry::CodecRegistry;

/// The decoders: the defaults, with Opus for WebM and Ogg Opus files.
pub fn codecs() -> &'static CodecRegistry {
    static CODECS: std::sync::LazyLock<CodecRegistry> = std::sync::LazyLock::new(|| {
        let mut r = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut r);
        r.register_audio_decoder::<symphonia_opus::OpusDecoder>();
        r
    });
    &CODECS
}

/// A decoder for `params`; AAC the decoder here cannot follow goes to the phone's own.
pub fn make_decoder(params: &AudioCodecParameters) -> Result<Box<dyn AudioDecoder>, Error> {
    match codecs().make_audio_decoder(params, &AudioDecoderOptions::default()) {
        #[cfg(target_os = "android")]
        Err(Error::Unsupported(_)) if params.codec == symphonia::core::codecs::audio::well_known::CODEC_ID_AAC => {
            Ok(Box::new(crate::phone_aac::PhoneAac::new(params)?))
        }
        made => made,
    }
}

/// File extensions the scanner offers and the decoder can read.
pub const EXTENSIONS: &[&str] =
    &["mp3", "flac", "wav", "wave", "ogg", "oga", "m4a", "mp4", "aac", "aif", "aiff", "caf", "mka"];

/// Frames the file at `path` could hold at the lowest bitrate in use, 16 kbps,
/// so a missing or wrong length in its headers never cuts the audio short.
fn room(path: &Path, sample_rate: u32) -> usize {
    let bytes = std::fs::metadata(path).map_or(0, |m| m.len());
    (bytes / 2000).saturating_mul(u64::from(sample_rate.max(48_000))) as usize
}

/// The frames `track` holds at `rate`, as the headers say: its own count, else its stated duration, else the whole
/// file's. WebM states only the last, so without it every WebM was decoded whole before it played.
pub fn said_frames(format: &dyn FormatReader, track: &Track, rate: u32) -> Option<u64> {
    let info = format.media_info();
    let timed = |base: Option<TimeBase>, d: Option<Duration>| base?.calc_duration(d?).map(|t| t.as_secs_f64());
    let secs = || timed(track.time_base, track.duration).or_else(|| timed(info.time_base, info.duration));
    track.num_frames.filter(|&n| n > 0).or_else(|| {
        let s = secs().filter(|&s| s > 0.0 && rate > 0)?;
        Some((s * f64::from(rate)).round() as u64)
    })
}

/// Decodes `path` to stereo frames. Mono is duplicated to both sides; channels
/// beyond the first two are dropped.
pub fn decode(path: &Path) -> Result<Audio, String> {
    let audio = Decoder::open(path)?.run(|_| true)?;
    Ok(Arc::try_unwrap(audio).unwrap_or_else(|_| unreachable!("the writer is gone")))
}

/// An opened file, ready to decode into an [`Audio`] that can play while the
/// rest is still decoding.
pub struct Decoder {
    path: PathBuf,
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    writer: AudioWriter,
    /// How the decoded frames are kept: in 16 bits unless the file has more.
    depth: Depth,
    /// Whether the file says how long it is; if not, the length is only an
    /// estimate and the audio shouldn't play until decoding is done.
    length_known: bool,
    /// Opus's pre-skip and its length after it: its decoder leaves both ends' padding on.
    trim: Option<(u64, u64)>,
}

impl Decoder {
    /// Opens `path` and reads its headers; doesn't decode any audio yet.
    pub fn open(path: &Path) -> Result<Decoder, String> {
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Decoder::open_source(path, Box::new(file))
    }

    /// Opens `path` while it's still arriving: it will hold `size` bytes,
    /// and reads wait for them while `wanted` says so.
    pub fn open_growing(
        path: &Path,
        size: u64,
        wanted: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<Decoder, String> {
        let file =
            crate::growing::GrowingFile::open(path, size, wanted).map_err(|e| format!("{}: {e}", path.display()))?;
        Decoder::open_source(path, Box::new(file))
    }

    /// Opens `path` while a download writes it in pieces at once: `arrived` says where the bytes in from a place on
    /// end, out of `size`.
    pub fn open_told(
        path: &Path,
        size: u64,
        arrived: Arc<dyn Fn(u64) -> u64 + Send + Sync>,
        wanted: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<Decoder, String> {
        let mut file = crate::growing::GrowingFile::open_told(path, size, arrived, wanted)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        // A WebM is decoded from its front as it comes, never sent to its end for the cues first.
        if file.is_webm() {
            file.front_only();
        } else {
            file.skip_flac_art();
        }
        Decoder::open_source(path, Box::new(file))
    }

    /// Gives a file whose headers say no length the one known elsewhere, a catalog's, before anything is decoded,
    /// so the deck shows the track's whole length from the start.
    pub fn assume_seconds(&mut self, seconds: f64) {
        let a = self.writer.audio();
        if self.length_known || a.decoded() > 0 || a.sample_rate == 0 || seconds <= 0.0 {
            return;
        }
        let frames = (seconds * f64::from(a.sample_rate)) as usize;
        self.writer =
            Audio::writer_for(a.sample_rate, frames, room(&self.path, a.sample_rate).max(frames * 2), self.depth).1;
        self.length_known = true;
    }

    /// Reads the headers of `source`, the bytes of `path`.
    fn open_source(path: &Path, source: Box<dyn MediaSource>) -> Result<Decoder, String> {
        let err = |e: Error| format!("{}: {e}", path.display());
        let mss = MediaSourceStream::new(source, MediaSourceStreamOptions::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let format = symphonia::default::get_probe()
            .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
            .map_err(err)?;
        let track =
            format.default_track(TrackType::Audio).ok_or_else(|| format!("{}: no audio track", path.display()))?;
        let track_id = track.id;
        let Some(CodecParameters::Audio(params)) = track.codec_params.clone() else {
            return Err(format!("{}: unknown codec", path.display()));
        };
        let decoder = make_decoder(&params).map_err(err)?;
        let sample_rate = params.sample_rate.unwrap_or(0);
        let n_frames = said_frames(&*format, track, sample_rate);
        // Streamed files often give no length, or 0, or only their first part's.
        let n_frames = n_frames.filter(|&n| n > 0);
        let opus = params.codec == symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
        let skip = u64::from(track.delay.unwrap_or(0));
        let trim = n_frames.filter(|_| opus).map(|n| (skip, n.saturating_sub(skip)));
        let n_frames = trim.map_or(n_frames, |t| Some(t.1));
        let length_known = n_frames.is_some() && sample_rate > 0;
        let expected = n_frames.map_or(600 * sample_rate.max(44_100) as usize, |n| n as usize);
        let depth = Depth::of(params.bits_per_sample);
        let (_, writer) = Audio::writer_for(sample_rate, expected, room(path, sample_rate), depth);
        Ok(Decoder { path: path.to_owned(), format, decoder, track_id, writer, depth, length_known, trim })
    }

    /// The audio being decoded; frames appear in it as [`Decoder::run`] goes.
    pub fn audio(&self) -> &Arc<Audio> {
        self.writer.audio()
    }

    pub fn length_known(&self) -> bool {
        self.length_known
    }

    /// The file's length in seconds, when its headers say.
    pub fn seconds(&self) -> Option<f64> {
        let a = self.writer.audio();
        (self.length_known && a.sample_rate > 0).then(|| a.len() as f64 / a.sample_rate as f64)
    }

    /// Of the next `n` decoded frames, after `seen` before them, the span to keep.
    fn trimmed(&self, seen: &mut u64, n: usize) -> (usize, usize) {
        let at = *seen;
        *seen += n as u64;
        let Some((skip, len)) = self.trim else { return (0, n) };
        let keep = |x: u64| (x.saturating_sub(at) as usize).min(n);
        (keep(skip), keep(skip + len))
    }

    /// Decodes to the end without keeping the audio: `each` gets the sample rate and each packet
    /// as interleaved stereo, and stops decoding early by returning false. For files too long to
    /// hold in memory, such as a recorded set. Returns the sample rate and the frames decoded.
    pub fn stream(mut self, mut each: impl FnMut(u32, &[f32]) -> bool) -> Result<(u32, u64), String> {
        let path = self.path.clone();
        let err = |e: Error| format!("{}: {e}", path.display());
        let mut buf: Vec<f32> = Vec::new();
        let mut stereo: Vec<f32> = Vec::new();
        let mut rate = 0;
        let mut frames = 0u64;
        let mut seen = 0u64;
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => break,
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(err(e)),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            let decoded = match self.decoder.decode(&packet) {
                Ok(d) => d,
                Err(Error::DecodeError(_)) => continue,
                Err(e) => return Err(err(e)),
            };
            let spec = decoded.spec();
            if rate == 0 {
                rate = spec.rate();
            } else if rate != spec.rate() {
                return Err(format!("{}: sample rate changes", path.display()));
            }
            let channels = spec.channels().count().max(1);
            decoded.copy_to_vec_interleaved(&mut buf);
            // Stereo is passed on as decoded; other layouts are made into two channels first.
            let two = if channels == 2 {
                &buf
            } else {
                stereo.clear();
                for f in buf.chunks_exact(channels) {
                    stereo.extend_from_slice(&[f[0], if channels > 1 { f[1] } else { f[0] }]);
                }
                &stereo
            };
            let (from, to) = self.trimmed(&mut seen, two.len() / 2);
            let two = &two[from * 2..to * 2];
            frames += two.len() as u64 / 2;
            if !each(rate, two) {
                return Err(format!("{}: decoding cancelled", path.display()));
            }
        }
        if frames == 0 || rate == 0 {
            return Err(format!("{}: no audio decoded", path.display()));
        }
        Ok((rate, frames))
    }

    /// Decodes to the end, calling `progress` with the audio after each
    /// packet; decoding stops early if it returns false.
    pub fn run(mut self, mut progress: impl FnMut(&Audio) -> bool) -> Result<Arc<Audio>, String> {
        let path = self.path.clone();
        let err = |e: Error| format!("{}: {e}", path.display());
        let mut buf: Vec<f32> = Vec::new();
        let mut seen = 0u64;
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => break,
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(err(e)),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            let decoded = match self.decoder.decode(&packet) {
                Ok(d) => d,
                // A corrupt packet is skipped, as players do.
                Err(Error::DecodeError(_)) => continue,
                Err(e) => return Err(err(e)),
            };
            let spec = decoded.spec();
            if self.writer.audio().sample_rate != spec.rate() {
                if self.writer.audio().decoded() > 0 {
                    return Err(format!("{}: sample rate changes", path.display()));
                }
                // The headers didn't give the rate; start over with the real one.
                let expected = self.writer.audio().len();
                self.writer = Audio::writer_for(spec.rate(), expected, room(&path, spec.rate()), self.depth).1;
                self.length_known = false;
            }
            let channels = spec.channels().count().max(1);
            decoded.copy_to_vec_interleaved(&mut buf);
            let (from, to) = self.trimmed(&mut seen, buf.len() / channels);
            for f in buf.chunks_exact(channels).take(to).skip(from) {
                self.writer.push([f[0], if channels > 1 { f[1] } else { f[0] }]);
            }
            if !progress(self.writer.audio()) {
                return Err(format!("{}: decoding cancelled", path.display()));
            }
        }
        let audio = self.writer.finish();
        if audio.is_empty() || audio.sample_rate == 0 {
            return Err(format!("{}: no audio decoded", path.display()));
        }
        Ok(audio)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{Seek, SeekFrom, Write};

    /// Writes a 16-bit PCM WAV file.
    pub(crate) fn write_wav(path: &Path, rate: u32, channels: u16, samples: &[i16]) {
        let data_len = (samples.len() * 2) as u32;
        let mut f = File::create(path).unwrap();
        let block = channels * 2;
        f.write_all(b"RIFF").unwrap();
        f.write_all(&(36 + data_len).to_le_bytes()).unwrap();
        f.write_all(b"WAVEfmt ").unwrap();
        f.write_all(&16u32.to_le_bytes()).unwrap();
        f.write_all(&1u16.to_le_bytes()).unwrap();
        f.write_all(&channels.to_le_bytes()).unwrap();
        f.write_all(&rate.to_le_bytes()).unwrap();
        f.write_all(&(rate * block as u32).to_le_bytes()).unwrap();
        f.write_all(&block.to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&data_len.to_le_bytes()).unwrap();
        for s in samples {
            f.write_all(&s.to_le_bytes()).unwrap();
        }
    }

    /// A 16-bit file is kept in 16 bits and plays bit for bit as its samples are.
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn sixteen_bit_files_are_kept_in_sixteen_bits_exactly() {
        let dir = std::env::temp_dir().join(format!("djsugar-sixteen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("song.wav");
        let samples: Vec<i16> = (0..2 * 100_000).map(|i| ((i * 7919) % 65_536) as i16).collect();
        write_wav(&path, 44_100, 2, &samples);
        let audio = decode(&path).unwrap();
        assert_eq!(audio.len(), 100_000);
        assert!(audio.span(0, 4).is_none(), "kept in 16 bits");
        assert!(
            (0..audio.len())
                .all(|i| audio.frame(i) == [samples[2 * i], samples[2 * i + 1]].map(|s| f32::from(s) / 32_768.0))
        );
        assert_eq!(
            (Depth::of(Some(24)), Depth::of(Some(16)), Depth::of(None)),
            (Depth::Float, Depth::Sixteen, Depth::Sixteen)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A download trickling in plays from its front: a second and a half decodes before a quarter is in, every frame
    /// matches the whole file's, and a seek past what is in reads silence until it comes, then the same frames.
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn plays_a_trickling_download_from_its_front() {
        use std::sync::atomic::{AtomicU64, Ordering};
        let dir = std::env::temp_dir().join(format!("djsugar-trickle-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (whole, part) = (dir.join("whole.wav"), dir.join("song.wav.part"));
        let rate = 48_000;
        let samples: Vec<i16> = (0..rate as usize * 2 * 16).map(|i| ((i * 7919) % 65_536) as i16).collect();
        write_wav(&whole, rate, 2, &samples);
        let bytes = std::fs::read(&whole).unwrap();
        let total = bytes.len() as u64;
        // As the downloader does: the file at full length from the start, its front told as it comes.
        File::create(&part).unwrap().set_len(total).unwrap();
        let arrived = Arc::new(AtomicU64::new(0));
        let tail_in = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let tail = total - 64 * 1024;
        let feeder = {
            let (arrived, part, tail_in) = (arrived.clone(), part.clone(), tail_in.clone());
            std::thread::spawn(move || {
                let mut out = std::fs::OpenOptions::new().write(true).open(&part).unwrap();
                // The last piece comes first, as one of the pieces asked at once; then the front, a little at a time.
                out.seek(SeekFrom::Start(tail)).unwrap();
                out.write_all(&bytes[tail as usize..]).unwrap();
                tail_in.store(true, Ordering::Release);
                out.seek(SeekFrom::Start(0)).unwrap();
                for piece in bytes[..tail as usize].chunks(8 * 1024) {
                    out.write_all(piece).unwrap();
                    arrived.fetch_add(piece.len() as u64, Ordering::Release);
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            })
        };
        let (told, told_tail) = (arrived.clone(), tail_in.clone());
        let told = move |at: u64| {
            let front = told.load(Ordering::Acquire);
            match () {
                _ if front >= tail || at >= tail && told_tail.load(Ordering::Acquire) => total,
                _ if at < front => front,
                _ => at,
            }
        };
        let d = Decoder::open_told(&part, total, Arc::new(told), Arc::new(|| true)).unwrap();
        assert!(d.length_known());
        let audio = d.audio().clone();
        assert_eq!(audio.len(), rate as usize * 16, "the length is known before anything decodes");
        let decoding = std::thread::spawn(move || d.run(|_| true));
        let first = rate as usize * 3 / 2;
        while audio.decoded() < first {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let at_sound = arrived.load(Ordering::Acquire);
        assert!(at_sound * 4 < total, "sound after {at_sound} of {total} bytes");
        let reference = decode(&whole).unwrap();
        // Within what is in: the same frames as the whole file's.
        let within = audio.decoded() / 2;
        assert_eq!(audio.frame(within), reference.frame(within));
        // Past it: silence, until it comes.
        let past = rate as usize * 14;
        assert!(audio.decoded() < past);
        assert_eq!(audio.frame(past), [0.0; 2]);
        while audio.decoded() <= past {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(audio.frame(past), reference.frame(past));
        decoding.join().unwrap().unwrap();
        feeder.join().unwrap();
        assert!(audio.is_complete());
        assert_eq!(audio.len(), reference.len());
        assert!((0..reference.len()).all(|i| audio.frame(i) == reference.frame(i)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// As in the owner's log: a FLAC with a big cover first was heard only once the cover was in, 14 s on.
    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_flac_with_a_big_picture_plays_once_its_first_frames_are_in() {
        use std::io::{Seek, SeekFrom, Write};
        use std::sync::atomic::{AtomicU64, Ordering};
        let dir = std::env::temp_dir().join(format!("djsugar-flac-art-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (plain, part) = (dir.join("plain.flac"), dir.join("song.flac.part"));
        let rate = 44_100;
        let mut f = crate::recorder::FlacFile::create(&plain, rate, 16).unwrap();
        let samples: Vec<f32> = (0..rate as usize * 2 * 8).map(|i| ((i * 7919) % 2000) as f32 / 1000.0 - 1.0).collect();
        f.write(&samples).unwrap();
        f.finish().unwrap();
        let flac = std::fs::read(&plain).unwrap();
        // The STREAMINFO no longer last, then a 4 MB picture that is.
        let picture = 4 << 20;
        let mut bytes = flac[..42].to_vec();
        bytes[4] &= 0x7f;
        bytes.extend_from_slice(&[0x86, (picture >> 16) as u8, (picture >> 8) as u8, picture as u8]);
        let mime = b"image/jpeg";
        for n in [3, mime.len() as u32] {
            bytes.extend_from_slice(&n.to_be_bytes());
        }
        bytes.extend_from_slice(mime);
        for n in [0, 1400, 1400, 24, 0, (picture - 32 - mime.len()) as u32] {
            bytes.extend_from_slice(&n.to_be_bytes());
        }
        bytes.resize(42 + 4 + picture, 7);
        let audio_at = bytes.len() as u64;
        bytes.extend_from_slice(&flac[42..]);
        let total = bytes.len() as u64;
        // The front's first piece is in, then the sound after the picture comes; the picture never does.
        let (front, sound) = (64 * 1024u64, Arc::new(AtomicU64::new(0)));
        let mut out = File::create(&part).unwrap();
        out.set_len(total).unwrap();
        out.write_all(&bytes[..front as usize]).unwrap();
        let feeder = {
            let sound = sound.clone();
            std::thread::spawn(move || {
                out.seek(SeekFrom::Start(audio_at)).unwrap();
                for piece in bytes[audio_at as usize..].chunks(16 * 1024) {
                    out.write_all(piece).unwrap();
                    sound.fetch_add(piece.len() as u64, Ordering::Release);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            })
        };
        let told = sound.clone();
        let told = move |at: u64| {
            let end = audio_at + told.load(Ordering::Acquire);
            if at < front {
                front
            } else if (audio_at..end).contains(&at) {
                end
            } else {
                at
            }
        };
        let d = Decoder::open_told(&part, total, Arc::new(told), Arc::new(|| true)).unwrap();
        let audio = d.audio().clone();
        let decoding = std::thread::spawn(move || d.run(|_| true));
        while audio.decoded() < rate as usize {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let reference = decode(&plain).unwrap();
        assert!((0..rate as usize).all(|i| audio.frame(i) == reference.frame(i)));
        decoding.join().unwrap().unwrap();
        feeder.join().unwrap();
        assert_eq!(audio.len(), reference.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A streamed file's headers carry no length; it must still decode whole.
    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn decodes_a_fragmented_file_to_its_end() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/fragmented.m4a");
        let audio = decode(&path).unwrap();
        let secs = audio.len() as f64 / f64::from(audio.sample_rate);
        assert!((secs - 40.0).abs() < 0.5, "{secs} s");
    }

    /// WebM says its length only for the file as a whole; it must still play from its front, not be decoded whole.
    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_webm_says_its_length_before_decoding() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/opus.webm");
        let d = Decoder::open(&path).unwrap();
        assert!(d.length_known());
        let secs = d.seconds().unwrap();
        assert!((secs - 2.0).abs() < 0.02, "{secs} s");
        let audio = d.run(|_| true).unwrap();
        let decoded = audio.decoded() as f64 / f64::from(audio.sample_rate);
        assert!((decoded - 2.0).abs() < 0.03, "{decoded} s decoded");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn decodes_mono_wav_to_stereo() {
        let dir = std::env::temp_dir().join(format!("djsugar-decode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        let samples: Vec<i16> = (0..48_000).map(|i| ((i as f32 / 48.0).sin() * 16_000.0) as i16).collect();
        write_wav(&path, 48_000, 1, &samples);
        let audio = decode(&path).unwrap();
        assert_eq!(audio.sample_rate, 48_000);
        assert_eq!(audio.len(), 48_000);
        assert!(audio.is_complete());
        let f = audio.frame(100);
        assert_eq!(f[0], f[1]);
        assert!((f[0] - samples[100] as f32 / 32_768.0).abs() < 1e-3);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn audio_plays_while_decoding() {
        let dir = std::env::temp_dir().join(format!("djsugar-stream-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("long.wav");
        // Ten seconds, so it spans several chunks.
        let samples: Vec<i16> = (0..441_000)
            .flat_map(|i| {
                let v = ((i as f32 / 20.0).sin() * 16_000.0) as i16;
                [v, -v]
            })
            .collect();
        write_wav(&path, 44_100, 2, &samples);
        let d = Decoder::open(&path).unwrap();
        assert!(d.length_known());
        let audio = d.audio().clone();
        assert_eq!(audio.len(), 441_000);
        assert_eq!(audio.decoded(), 0);
        let mut seen_partial = false;
        let done = d
            .run(|a| {
                if a.decoded() > 0 && !a.is_complete() {
                    seen_partial = true;
                    assert_eq!(a.frame(100)[0], samples[200] as f32 / 32_768.0);
                    // Not decoded yet: silence.
                    assert_eq!(a.frame(a.len() - 1), [0.0; 2]);
                }
                true
            })
            .unwrap();
        assert!(seen_partial);
        assert!(Arc::ptr_eq(&done, &audio) && audio.is_complete());
        let last = audio.frame(440_999);
        assert_eq!(last[1], samples[2 * 440_999 + 1] as f32 / 32_768.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
