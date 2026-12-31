use std::fs::File;
use std::path::Path;

use sugar_engine::Track;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Duration, TimeBase};

mod fold;
pub use fold::Fold;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Format(String),
    NoAudio,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Format(e) => f.write_str(e),
            Self::NoAudio => f.write_str("no audio track"),
        }
    }
}

impl std::error::Error for Error {}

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

pub fn file(path: &Path) -> Result<Track, Error> {
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let source = Box::new(File::open(path).map_err(Error::Io)?);
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let track = decode(MediaSourceStream::new(source, Default::default()), &hint, len);
    // What the decoders here do not know (Dolby's above all) the phone's own may.
    #[cfg(target_os = "android")]
    if let Err(e @ (Error::Format(_) | Error::NoAudio)) = &track {
        return phone::file(path).map_err(|why| Error::Format(format!("{e}; the phone's decoders: {why}")));
    }
    track
}

pub fn bytes(data: Vec<u8>, ext: &str) -> Result<Track, Error> {
    let mut hint = Hint::new();
    hint.with_extension(ext);
    let len = data.len() as u64;
    // Shared, so the phone's decoders can be handed the same bytes without a copy.
    let data: std::sync::Arc<[u8]> = data.into();
    let track =
        decode(MediaSourceStream::new(Box::new(std::io::Cursor::new(data.clone())), Default::default()), &hint, len);
    // What the decoders here do not know (Dolby's above all) the phone's own may.
    #[cfg(target_os = "android")]
    if let Err(e @ (Error::Format(_) | Error::NoAudio)) = &track {
        return phone::bytes(&data).map_err(|why| Error::Format(format!("{e}; the phone's decoders: {why}")));
    }
    track
}

/// A file's sample rate and length in frames, read from its headers alone: nothing is decoded.
fn headers(path: &Path) -> Option<(u32, Option<u64>)> {
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mss = MediaSourceStream::new(Box::new(File::open(path).ok()?), Default::default());
    let format =
        symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default()).ok()?;
    let track = format.default_track(TrackType::Audio)?;
    let rate = track.codec_params.as_ref()?.audio()?.sample_rate?;
    // WebM states only the whole file's duration, not the track's.
    let info = format.media_info();
    let timed = |base: Option<TimeBase>, d: Option<Duration>| base?.calc_duration(d?).map(|t| t.as_secs_f64());
    let secs = timed(track.time_base, track.duration).or_else(|| timed(info.time_base, info.duration));
    let said = secs.filter(|&s| s > 0.0).map(|s| (s * f64::from(rate)).round() as u64);
    Some((rate, track.num_frames.filter(|&n| n > 0).or(said)))
}

/// How long a file runs, from its headers. None when they do not say.
pub fn seconds(path: &Path) -> Option<f64> {
    let (rate, frames) = headers(path)?;
    Some(frames? as f64 / f64::from(rate))
}

/// A file's sample rate, from its headers: what the frames of its cues and grid count in.
pub fn rate(path: &Path) -> Option<u32> {
    headers(path).map(|h| h.0)
}

/// The sample rates an AAC config names by index.
#[cfg(any(not(target_os = "android"), test))]
const AAC_RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];

/// An HE-AAC (SBR, or SBR with parametric stereo) config made the plain AAC-LC config of its core, with the core's
/// rate: what an AAC-LC decoder plays of it. None for a config that is not HE-AAC or names its rate outright.
#[cfg(any(not(target_os = "android"), test))]
fn lc_core(asc: &[u8]) -> Option<(Vec<u8>, u32)> {
    let bit = |n: usize| asc.get(n / 8).map(|b| u32::from(b >> (7 - n % 8) & 1));
    let read = |at: &mut usize, n: usize| -> Option<u32> {
        let mut v = 0;
        for _ in 0..n {
            v = v << 1 | bit(*at)?;
            *at += 1;
        }
        Some(v)
    };
    let mut at = 0;
    let object = read(&mut at, 5)?;
    let index = read(&mut at, 4)?;
    let channels = read(&mut at, 4)?;
    let core = match object {
        // SBR or PS: the rate SBR plays at, then the core's own kind.
        5 | 29 => {
            let _outer = read(&mut at, 4)?;
            read(&mut at, 5)?
        }
        // AAC-LC signalling SBR after its own config: the core is what it says first.
        2 => 2,
        _ => return None,
    };
    let core_rate = *AAC_RATES.get(index as usize)?;
    if core != 2 || index == 15 {
        return None;
    }
    // Kind 2, the core's rate index and channels, then no frame-length, core-coder or extension flags.
    let packed = 2 << 11 | index << 7 | channels << 3;
    Some((vec![(packed >> 8) as u8, packed as u8], core_rate))
}

fn decode(mss: MediaSourceStream<'static>, hint: &Hint, len: u64) -> Result<Track, Error> {
    let fail = |e: SymError| Error::Format(e.to_string());
    let mut format = symphonia::default::get_probe()
        .probe(hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(fail)?;
    let track = format.default_track(TrackType::Audio).ok_or(Error::NoAudio)?;
    let id = track.id;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or(Error::NoAudio)?;
    let mut rate = params.sample_rate.ok_or(Error::NoAudio)?;
    let channels = params.channels.as_ref().map_or(2, |c| c.count()).max(1);
    let expect = track.num_frames.map_or(len as usize / 2, |n| n as usize);
    let aac = params.codec == symphonia::core::codecs::audio::well_known::CODEC_ID_AAC;
    // The Opus decoder leaves the coder's lead-in and padding on, unlike the others here: 6.5 ms before the song.
    // Taken off where the file tells its length, as the decks do.
    let opus = params.codec == symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS
        && track.num_frames.is_some_and(|n| n > 0);
    let mut lead = if opus { track.delay.unwrap_or(0) as usize } else { 0 };
    let mut decoder = match codecs().make_audio_decoder(params, &AudioDecoderOptions::default()) {
        Ok(d) => d,
        // HE-AAC, which the decoder here cannot follow, is decoded by the phone's own, whose band is whole.
        #[cfg(target_os = "android")]
        Err(SymError::Unsupported(_)) if aac => {
            let asc = params.extra_data.clone().unwrap_or_default();
            return phone::aac(&mut *format, id, rate, channels, &asc, expect).map_err(Error::Format);
        }
        // Elsewhere its AAC-LC core is: the same song at half the rate, without the highs SBR rebuilds.
        #[cfg(not(target_os = "android"))]
        Err(SymError::Unsupported(_)) if aac => {
            let (asc, core) = params
                .extra_data
                .as_deref()
                .and_then(lc_core)
                .ok_or_else(|| Error::Format("HE-AAC whose core can not be read".into()))?;
            let mut plain = params.clone();
            plain.extra_data = Some(asc.into());
            plain.sample_rate = Some(core);
            rate = core;
            codecs().make_audio_decoder(&plain, &AudioDecoderOptions::default()).map_err(fail)?
        }
        Err(e) => return Err(fail(e)),
    };
    let mut frames: Vec<[f32; 2]> = Vec::with_capacity(expect.min(1 << 28));
    let mut buf: Vec<f32> = Vec::new();
    // The channels decoded, which an HE-AAC core with parametric stereo has fewer of than its headers say.
    let layout = decoder.codec_params().channels.clone().or_else(|| params.channels.clone());
    let channels = layout.as_ref().map_or(channels, |c| c.count()).max(1);
    let fold = Fold::new(layout.as_ref(), channels);
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(fail(e)),
        };
        if packet.track_id != id {
            continue;
        }
        let audio = match decoder.decode(&packet) {
            Ok(a) => a,
            Err(SymError::DecodeError(_)) => continue,
            Err(e) => return Err(fail(e)),
        };
        // What is decoded says its rate, should the headers name another.
        if frames.is_empty() {
            rate = audio.spec().rate();
        }
        buf.resize(audio.samples_interleaved(), 0.0);
        audio.copy_to_slice_interleaved(&mut buf);
        let n = buf.len() / channels;
        let skip = lead.min(n);
        lead -= skip;
        let pad = if opus { (packet.trim_end.get() as usize).min(n - skip) } else { 0 };
        let buf = &buf[skip * channels..(n - pad) * channels];
        match channels {
            2 => frames.extend_from_slice(buf.as_chunks::<2>().0),
            _ => fold.extend(buf, &mut frames),
        }
    }
    Ok(Track::new(rate, frames.into_boxed_slice()))
}

#[cfg(target_os = "android")]
mod phone {
    use std::time::Duration;

    use sugar_droid::media::{
        DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection, MediaFormat,
    };
    use sugar_engine::Track;
    use symphonia::core::formats::FormatReader;

    const END: u32 = 4;
    const WAIT: Duration = Duration::from_millis(10);

    /// Takes what the decoder has ready onto `frames`; true at the end of the stream.
    fn take(
        codec: &MediaCodec,
        frames: &mut Vec<[f32; 2]>,
        rate: &mut u32,
        channels: &mut usize,
    ) -> Result<bool, String> {
        match codec.dequeue_output_buffer(WAIT).map_err(|e| e.to_string())? {
            DequeuedOutputBufferInfoResult::Buffer(out) => {
                let info = *out.info();
                let bytes = out.buffer();
                let start = info.offset().max(0) as usize;
                let end = (start + info.size().max(0) as usize).min(bytes.len());
                let samples: Vec<f32> = bytes[start..end]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| f32::from(i16::from_le_bytes(*b)) / 32768.0)
                    .collect();
                // The phone's decoders hand over their channels in the order of the WAV mask.
                crate::Fold::new(None, *channels).extend(&samples, frames);
                let done = info.flags() & END != 0;
                codec.release_output_buffer(out, false).map_err(|e| e.to_string())?;
                Ok(done)
            }
            DequeuedOutputBufferInfoResult::OutputFormatChanged => {
                let f = codec.output_format();
                *rate = f.i32("sample-rate").map_or(*rate, |r| r as u32);
                *channels = f.i32("channel-count").map_or(*channels, |c| c.max(1) as usize);
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    /// [`file`] for a track held in memory: handed to the phone's reader as a file that lives only in memory.
    #[allow(unsafe_code, reason = "memfd_create hands back a raw descriptor")]
    pub fn bytes(data: &[u8]) -> Result<Track, String> {
        use std::io::Write;
        use std::os::fd::FromRawFd;
        // SAFETY: a NUL-terminated name; the descriptor returned is owned by the File below.
        let fd = unsafe { libc::memfd_create(c"track".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err("no memory file".into());
        }
        // SAFETY: a fresh descriptor owned by nothing else.
        let mut f = unsafe { std::fs::File::from_raw_fd(fd) };
        f.write_all(data).map_err(|e| e.to_string())?;
        // Read through the descriptor itself: opening it again by its /proc path is refused to apps.
        read(&f)
    }

    /// Decodes a file whole with the phone's own reader and decoders: Dolby's (AC-3, E-AC-3, AC-4) and whatever
    /// else the phone plays. Down-mixed to stereo by the decoder, or folded down here.
    pub fn file(path: &std::path::Path) -> Result<Track, String> {
        read(&std::fs::File::open(path).map_err(|e| e.to_string())?)
    }

    /// [`file`] for a file already open.
    #[allow(unsafe_code, reason = "the NDK's media reader has no safe wrapper")]
    fn read(f: &std::fs::File) -> Result<Track, String> {
        use std::os::fd::AsRawFd;
        use sugar_droid::sys as ffi;
        struct Reader(*mut ffi::AMediaExtractor);
        impl Drop for Reader {
            fn drop(&mut self) {
                // SAFETY: made by AMediaExtractor_new and deleted once, here.
                unsafe { ffi::AMediaExtractor_delete(self.0) };
            }
        }
        let len = f.metadata().map_err(|e| e.to_string())?.len();
        // SAFETY: a new extractor, owned by `r`.
        let r = Reader(unsafe { ffi::AMediaExtractor_new() });
        if r.0.is_null() {
            return Err("no media reader".into());
        }
        // SAFETY: the file stays open past every read below.
        let ok = unsafe { ffi::AMediaExtractor_setDataSourceFd(r.0, f.as_raw_fd(), 0, len as i64) };
        if ok != ffi::AMEDIA_OK {
            return Err(format!("the phone cannot read it ({ok})"));
        }
        // SAFETY: indices below the count the extractor gives; each format is owned by MediaFormat.
        let (index, mut format) = (0..unsafe { ffi::AMediaExtractor_getTrackCount(r.0) })
            .filter_map(|i| {
                let p = std::ptr::NonNull::new(unsafe { ffi::AMediaExtractor_getTrackFormat(r.0, i) })?;
                Some((i, unsafe { MediaFormat::from_ptr(p) }))
            })
            .find_map(|(i, mut f)| f.str("mime").is_some_and(|m| m.starts_with("audio/")).then_some((i, f)))
            .ok_or("no audio in it")?;
        let mime = format.str("mime").unwrap_or_default().to_owned();
        let mut rate = format.i32("sample-rate").unwrap_or(44100) as u32;
        let mut channels = format.i32("channel-count").unwrap_or(2).max(1) as usize;
        let expect = format.i64("durationUs").map_or(0, |us| (us as u64 * u64::from(rate) / 1_000_000) as usize);
        // SAFETY: an index the extractor gave.
        unsafe { ffi::AMediaExtractor_selectTrack(r.0, index) };
        let codec = MediaCodec::from_decoder_type(&mime).ok_or_else(|| format!("the phone has no {mime} decoder"))?;
        // Asked for stereo; a decoder that cannot is down-mixed by taking the front pair.
        format.set_i32("max-output-channel-count", 2);
        codec.configure(&format, None, MediaCodecDirection::Decoder).map_err(|e| e.to_string())?;
        codec.start().map_err(|e| e.to_string())?;
        let mut frames: Vec<[f32; 2]> = Vec::with_capacity(expect.min(1 << 28));
        let (mut fed, mut done) = (false, false);
        while !done {
            if !fed
                && let DequeuedInputBufferResult::Buffer(mut b) =
                    codec.dequeue_input_buffer(WAIT).map_err(|e| e.to_string())?
            {
                let room = b.buffer_mut();
                // SAFETY: reads at most `room.len()` bytes into the codec's own buffer.
                let n = unsafe { ffi::AMediaExtractor_readSampleData(r.0, room.as_mut_ptr().cast(), room.len()) };
                if n < 0 {
                    codec.queue_input_buffer(b, 0, 0, 0, END).map_err(|e| e.to_string())?;
                    fed = true;
                } else {
                    // SAFETY: the extractor is open; the time is that of the sample just read.
                    let t = unsafe { ffi::AMediaExtractor_getSampleTime(r.0) }.max(0) as u64;
                    codec.queue_input_buffer(b, 0, n as usize, t, 0).map_err(|e| e.to_string())?;
                    // SAFETY: as above.
                    unsafe { ffi::AMediaExtractor_advance(r.0) };
                }
            }
            done = take(&codec, &mut frames, &mut rate, &mut channels)?;
        }
        let _ = codec.stop();
        if frames.is_empty() {
            return Err("the phone decoded nothing".into());
        }
        Ok(Track::new(rate, frames.into_boxed_slice()))
    }

    /// Decodes one AAC track with the phone's decoder, which knows every profile.
    pub fn aac(
        format: &mut dyn FormatReader,
        id: u32,
        rate: u32,
        channels: usize,
        asc: &[u8],
        expect: usize,
    ) -> Result<Track, String> {
        let mime = "audio/mp4a-latm";
        let codec = MediaCodec::from_decoder_type(mime).ok_or("the phone has no AAC decoder")?;
        let mut f = MediaFormat::new();
        f.set_str("mime", mime);
        f.set_i32("sample-rate", rate as i32);
        f.set_i32("channel-count", channels as i32);
        if !asc.is_empty() {
            f.set_buffer("csd-0", asc);
        }
        codec.configure(&f, None, MediaCodecDirection::Decoder).map_err(|e| e.to_string())?;
        codec.start().map_err(|e| e.to_string())?;
        let (mut rate, mut channels) = (rate, channels.max(1));
        let mut frames: Vec<[f32; 2]> = Vec::with_capacity(expect.min(1 << 28));
        let (mut fed, mut done, mut t) = (false, false, 0u64);
        while !done {
            if !fed
                && let DequeuedInputBufferResult::Buffer(mut b) =
                    codec.dequeue_input_buffer(WAIT).map_err(|e| e.to_string())?
            {
                let packet = loop {
                    match format.next_packet() {
                        Ok(Some(p)) if p.track_id != id => continue,
                        Ok(p) => break p,
                        Err(_) => break None,
                    }
                };
                match packet {
                    Some(p) => {
                        let room = b.buffer_mut();
                        let n = p.data.len().min(room.len());
                        for (to, from) in room.iter_mut().zip(&p.data[..n]) {
                            to.write(*from);
                        }
                        codec.queue_input_buffer(b, 0, n, t, 0).map_err(|e| e.to_string())?;
                        t += 1;
                    }
                    None => {
                        codec.queue_input_buffer(b, 0, 0, t, END).map_err(|e| e.to_string())?;
                        fed = true;
                    }
                }
            }
            done = take(&codec, &mut frames, &mut rate, &mut channels)?;
        }
        let _ = codec.stop();
        Ok(Track::new(rate, frames.into_boxed_slice()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
        let data = samples.len() as u32 * 2;
        let mut v = Vec::new();
        v.extend(b"RIFF");
        v.extend((36 + data).to_le_bytes());
        v.extend(b"WAVEfmt ");
        v.extend(16u32.to_le_bytes());
        v.extend(1u16.to_le_bytes());
        v.extend(channels.to_le_bytes());
        v.extend(rate.to_le_bytes());
        v.extend((rate * u32::from(channels) * 2).to_le_bytes());
        v.extend((channels * 2).to_le_bytes());
        v.extend(16u16.to_le_bytes());
        v.extend(b"data");
        v.extend(data.to_le_bytes());
        for s in samples {
            v.extend(s.to_le_bytes());
        }
        v
    }

    #[test]
    fn mono_wav_becomes_stereo() {
        let t = bytes(wav(44100, 1, &[0, 16384, -16384, 0]), "wav").unwrap();
        assert_eq!(t.rate, 44100);
        assert_eq!(t.frames.len(), 4);
        assert_eq!(t.frames[1], [0.5, 0.5]);
        assert_eq!(t.frames[2], [-0.5, -0.5]);
    }

    #[test]
    fn stereo_wav_keeps_channels() {
        let t = bytes(wav(48000, 2, &[16384, -16384]), "wav").unwrap();
        assert_eq!(t.frames.as_ref(), &[[0.5, -0.5]]);
    }

    #[test]
    fn a_five_one_wav_keeps_its_centre_and_drops_its_lfe() {
        // One frame of centre only, then one of LFE only: before, both were lost with all but the front pair.
        let t = bytes(wav(48000, 6, &[0, 0, 16384, 0, 0, 0, 0, 0, 0, 16384, 0, 0]), "wav").unwrap();
        assert_eq!(t.frames.len(), 2);
        let [l, r] = t.frames[0];
        assert!(l > 0.1 && (l - r).abs() < 1e-6, "{l} {r}");
        assert_eq!(t.frames[1], [0.0, 0.0]);
    }

    /// WebM gives its length only for the whole file: read without it, a downloaded song's length check had nothing.
    #[test]
    fn a_webm_length_is_read_from_its_headers() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../port/engine/src/opus.webm");
        let secs = seconds(&path).unwrap();
        assert!((secs - 2.0).abs() < 0.02, "{secs} s");
    }

    #[test]
    fn he_aac_is_read_as_its_aac_lc_core() {
        // TIDAL's HE-AAC config: SBR (5) over a 22.05 kHz stereo core, played at 44.1 kHz.
        assert_eq!(lc_core(&[0x2b, 0x92, 0x08, 0x00]), Some((vec![0x13, 0x90], 22050)));
        // HE-AAC v2 (parametric stereo, 29): a mono core.
        assert_eq!(lc_core(&[0xeb, 0x8a, 0x08, 0x00]).map(|c| c.1), Some(22050));
        // AAC-LC at 44.1 kHz stays itself; Main AAC is no HE-AAC.
        assert_eq!(lc_core(&[0x12, 0x10]), Some((vec![0x12, 0x10], 44100)));
        assert_eq!(lc_core(&[0x0a, 0x10]), None);
        assert_eq!(lc_core(&[0x2b]), None, "a cut config");
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(bytes(vec![1, 2, 3, 4], "mp3").is_err());
    }
}
