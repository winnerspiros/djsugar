//! Stems: a track split into up to four parts (drums, bass, other and vocals) that play together with their own volume and mute. Stems come from Native Instruments STEM files (`.stem.mp4` / `.stem.m4a`): an
//! MP4 with the full mix as its first audio stream, the four stems as the next four, and a JSON manifest at `moov/udta/stem` naming and colouring them. Or they come from separating an ordinary file, which leaves four Opus files in the cache (FLAC in older caches, or when kept lossless). The full mix stays the track's [`Audio`](crate::track::Audio), for the waveform and analysis; a deck with stems plays their sum instead.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioDecoder;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

/// Stems per track, as in NI's stem format.
pub const MAX_STEMS: usize = 4;

/// A stem's name and colour (0xRRGGBB).
#[derive(Clone, Debug, PartialEq)]
pub struct StemInfo {
    pub name: String,
    pub color: u32,
}

/// The names and colours of separated stems; NI STEM files without their own
/// take them too. In NI's order: drums, bass, other ("synth") and vocals.
pub fn default_info() -> Vec<StemInfo> {
    [("Drums", 0x2E4E75), ("Bass", 0xA21418), ("Instru", 0xA26018), ("Vocal", 0x09AD18)]
        .map(|(name, color)| StemInfo { name: name.into(), color })
        .to_vec()
}

/// Frames per chunk, as in [`Audio`](crate::track::Audio).
pub(crate) const CHUNK: usize = 1 << 16;

/// One frame of all stems, 16-bit, as they are made. They are kept without the stem a separation leaves as the rest
/// (see [`Stems::rest`]): three of these four, in half the memory of floats.
pub(crate) type StemFrame = [[i16; 2]; MAX_STEMS];

/// A chunk of stems as kept: each frame's, but the rest, one after another.
type Kept = Box<[[i16; 2]]>;

/// The stem separations make as what is left of the track once the others are taken out: Instru, in
/// [`default_info`]'s order. m8w makes it so outright.
const REST: usize = 2;

/// How a track's stems were made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    /// m8w as the track loaded, from where it plays first.
    Fast,
    /// An NI STEM file or a separation kept in the cache.
    High,
}

/// A track's stems, filled in while they may already be playing: decoded in order,
/// or separated a chunk at a time from wherever the DJ is. Frames not there yet
/// read as silence, or as the original for separated stems (see [`Stems::mix`]).
pub struct Stems {
    pub info: Vec<StemInfo>,
    pub sample_rate: u32,
    pub quality: Quality,
    /// Separated from the track rather than mastered with it, so they play
    /// as the original minus what is turned down (see [`Stems::mix`]).
    separated: bool,
    /// The stem not kept, played as the original less the others: [`REST`] for separated stems, which add up to
    /// the track. A quarter of their memory.
    rest: Option<usize>,
    /// Samples kept a frame: the stems but the rest.
    stride: usize,
    /// Each chunk's frames, `stride` stems after another, in the stems' order without the rest.
    chunks: Box<[OnceLock<Kept>]>,
    decoded: AtomicUsize,
    complete: AtomicBool,
    /// Better stems that replace these once they are there.
    upgrade: OnceLock<Arc<Stems>>,
    /// The chunks' bytes, in [`crate::held::STEMS`].
    held: crate::held::Held,
}

impl Stems {
    fn new(info: Vec<StemInfo>, sample_rate: u32, expected_frames: usize) -> Self {
        Stems {
            stride: info.len().min(MAX_STEMS),
            info,
            sample_rate,
            quality: Quality::High,
            separated: false,
            rest: None,
            chunks: (0..expected_frames / CHUNK + 2).map(|_| OnceLock::new()).collect(),
            decoded: AtomicUsize::new(0),
            complete: AtomicBool::new(false),
            upgrade: OnceLock::new(),
            held: crate::held::Held::new(&crate::held::STEMS),
        }
    }

    /// Separated stems of `frames` frames, filled in by [`Stems::fill`].
    pub(crate) fn separated(info: Vec<StemInfo>, sample_rate: u32, frames: usize, quality: Quality) -> Stems {
        let stems = Stems::new(info, sample_rate, frames);
        let rest = (REST < stems.count()).then_some(REST);
        Stems { quality, separated: true, rest, stride: stems.stride - usize::from(rest.is_some()), ..stems }
    }

    /// Fills chunk `k`, the frames from `k * CHUNK`; the last is complete
    /// once every chunk is filled. False, keeping nothing, once the stems
    /// of all tracks hold [`crate::held::STEMS_BUDGET`].
    pub(crate) fn fill(&self, k: usize, frames: Box<[StemFrame]>) -> bool {
        self.set(k, &frames)
    }

    /// Keeps `frames` as chunk `k`, without the rest; false when over the budget.
    fn set(&self, k: usize, frames: &[StemFrame]) -> bool {
        let bytes = frames.len() * self.stride * std::mem::size_of::<[i16; 2]>();
        if !crate::held::has_room(&crate::held::STEMS, crate::held::STEMS_BUDGET, bytes) {
            return false;
        }
        let Some(slot) = self.chunks.get(k) else { return true };
        let kept = frames
            .iter()
            .flat_map(|f| {
                f.iter().take(self.count()).enumerate().filter(|&(s, _)| Some(s) != self.rest).map(|(_, x)| *x)
            })
            .collect();
        if slot.set(kept).is_ok() {
            self.held.add::<u8>(bytes);
            self.decoded.fetch_add(frames.len(), Ordering::AcqRel);
        }
        true
    }

    /// Marks the stems as complete.
    pub(crate) fn finish(&self) {
        self.complete.store(true, Ordering::Release);
    }

    /// The stems that play: the upgrade once it is complete, else these.
    pub fn current(&self) -> &Stems {
        match self.upgrade.get() {
            Some(u) if u.is_complete() => u,
            _ => self,
        }
    }

    /// Sets the better stems that replace these once they are complete.
    /// False if there already are some, or they don't fit.
    pub fn set_upgrade(&self, stems: Arc<Stems>) -> bool {
        stems.sample_rate == self.sample_rate && stems.count() == self.count() && self.upgrade.set(stems).is_ok()
    }

    /// Stems that are already decoded: `frames[i][k]` is stem k's frame i.
    pub fn from_frames(info: Vec<StemInfo>, sample_rate: u32, frames: &[[[f32; 2]; MAX_STEMS]]) -> Arc<Stems> {
        let stems = Stems::new(info, sample_rate, frames.len());
        for (k, chunk) in frames.chunks(CHUNK).enumerate() {
            let chunk: Vec<StemFrame> = chunk.iter().map(|f| f.map(|[l, r]| [to_i16(l), to_i16(r)])).collect();
            stems.set(k, &chunk);
        }
        stems.complete.store(true, Ordering::Release);
        Arc::new(stems)
    }

    pub fn count(&self) -> usize {
        self.info.len().min(MAX_STEMS)
    }

    pub fn decoded(&self) -> usize {
        self.decoded.load(Ordering::Acquire)
    }

    pub fn is_complete(&self) -> bool {
        self.complete.load(Ordering::Acquire)
    }

    /// Whether frames `from..to` are all in: a mix's span made ahead of the rest.
    pub fn covers(&self, from: usize, to: usize) -> bool {
        self.is_complete()
            || (from / CHUNK..=to.max(from + 1).div_ceil(CHUNK) - 1)
                .all(|k| self.chunks.get(k).is_none_or(|c| c.get().is_some()))
    }

    /// How much of the track is sung along it, `rate` a second, 0 to 255, from the vocal stem of complete
    /// high-quality stems: its share of all the stems, mapped as the vocal pass's (see [`crate::vocals::to_levels`]).
    /// `original` is the track's frame, which the rest is made from. None for fast stems, stems without a vocal stem, or before they are complete.
    pub fn vocal_levels(&self, rate: f64, original: impl Fn(usize) -> [f32; 2]) -> Option<Vec<u8>> {
        let s = self.current();
        if s.quality != Quality::High || !s.is_complete() || rate <= 0.0 {
            return None;
        }
        let k = s.info.iter().take(s.count()).position(|i| i.name.to_ascii_lowercase().starts_with("vocal"))?;
        let window = ((f64::from(s.sample_rate) / rate).round() as usize).max(1);
        // Each window's vocal power and all the stems' power.
        let mut power: Vec<(f64, f64)> = Vec::new();
        s.each_frame(original, |at, stems| {
            let w = at / window;
            if power.len() <= w {
                power.resize(w + 1, (0.0, 0.0));
            }
            let p = |[l, r]: [f32; 2]| f64::from(l) * f64::from(l) + f64::from(r) * f64::from(r);
            power[w].0 += p(stems[k]);
            power[w].1 += stems.iter().map(|&x| p(x)).sum::<f64>();
        });
        // The vocals' share of the mix, as the vocal pass finds it, so what
        // bleeds into the vocal stem of a track without a voice stays low
        // instead of being scaled up to the loudest moment.
        let shares: Vec<f32> =
            power.iter().map(|&(v, all)| if all > 1e-9 { (v / all).sqrt() as f32 } else { 0.0 }).collect();
        Some(crate::vocals::to_levels(&shares, rate))
    }

    /// The vocal stem of complete stems, mono at their rate; None before they are complete or without one.
    pub fn vocal(&self, original: impl Fn(usize) -> [f32; 2]) -> Option<Vec<f32>> {
        let s = self.current();
        if !s.is_complete() {
            return None;
        }
        let k = s.info.iter().take(s.count()).position(|i| i.name.to_ascii_lowercase().starts_with("vocal"))?;
        let mut out = Vec::new();
        s.each_frame(original, |at, stems| {
            if out.len() <= at {
                out.resize(at + 1, 0.0);
            }
            out[at] = (stems[k][0] + stems[k][1]) * 0.5;
        });
        Some(out)
    }

    /// Each stem's peak along the stems that play (see [`Stems::current`]), `rate`
    /// a second, as waveform slices hold levels: the square root of the peak relative
    /// to the loudest stem's, scaled to 0..255. `original` is the track's frame, which the rest is made from. None until they are complete.
    pub fn levels(&self, rate: f64, original: impl Fn(usize) -> [f32; 2]) -> Option<Vec<[u8; MAX_STEMS]>> {
        let s = self.current();
        if !s.is_complete() || rate <= 0.0 {
            return None;
        }
        let window = ((f64::from(s.sample_rate) / rate).round() as usize).max(1);
        let mut peaks: Vec<[f32; MAX_STEMS]> = Vec::new();
        s.each_frame(original, |at, stems| {
            let w = at / window;
            if peaks.len() <= w {
                peaks.resize(w + 1, [0.0; MAX_STEMS]);
            }
            for (p, [l, r]) in peaks[w].iter_mut().zip(stems) {
                *p = p.max(l.abs()).max(r.abs());
            }
        });
        let loudest = peaks.iter().flatten().copied().fold(0.0, f32::max);
        if loudest == 0.0 {
            return Some(Vec::new());
        }
        let scale = |v: f32| ((v / loudest).sqrt() * 255.0).round() as u8;
        Some(peaks.into_iter().map(|p| p.map(scale)).collect())
    }

    /// Calls `each(i, stems)` with every frame's stems in order, as floats, the rest among them; frames not
    /// there are skipped.
    fn each_frame(&self, original: impl Fn(usize) -> [f32; 2], mut each: impl FnMut(usize, &[[f32; 2]])) {
        let n = self.count();
        let mut stems = [[0.0f32; 2]; MAX_STEMS];
        for (c, chunk) in self.chunks.iter().enumerate() {
            let Some(frames) = chunk.get() else { continue };
            for (j, f) in frames.chunks_exact(self.stride).enumerate() {
                let i = c * CHUNK + j;
                let o = if self.rest.is_some() { original(i) } else { [0.0; 2] };
                for (k, s) in stems.iter_mut().enumerate().take(n) {
                    *s = self.stem(f, k, o);
                }
                each(i, &stems[..n]);
            }
        }
    }

    /// The mix of frame `i` with each stem scaled by its gain. Separated stems play as `original()
    /// − Σ (1 − gain) x stem`: the track itself at full gains, and the original where the
    /// stems aren't separated yet. Stems from an NI file play as their sum.
    #[inline]
    pub fn mix(&self, i: usize, gains: &[f32; MAX_STEMS], original: impl FnOnce() -> [f32; 2]) -> [f32; 2] {
        self.mix_blend(self.ready_upgrade(), 1.0, i, gains, original)
    }

    /// The better stems that take over from these, as soon as they have any: where they aren't made yet, these
    /// play on (see [`Stems::mix_blend`]).
    #[inline]
    pub(crate) fn ready_upgrade(&self) -> Option<&Stems> {
        self.upgrade.get().filter(|u| u.decoded() > 0).map(|u| &**u)
    }

    /// Frame `i`'s kept stems (see [`Stems::stride`]), if they are there.
    #[inline]
    pub(crate) fn frame_at(&self, i: usize) -> Option<&[[i16; 2]]> {
        let at = i % CHUNK * self.stride;
        self.chunks.get(i / CHUNK).and_then(OnceLock::get).and_then(|c| c.get(at..at + self.stride))
    }

    /// Stem `k` of `f`, one of these stems' frames, at full scale; the rest is `original` less the stems kept.
    #[inline]
    pub(crate) fn stem(&self, f: &[[i16; 2]], k: usize, original: [f32; 2]) -> [f32; 2] {
        const ONE: f32 = 1.0 / 32_768.0;
        let at = |x: &[i16; 2]| [f32::from(x[0]) * ONE, f32::from(x[1]) * ONE];
        match self.rest {
            Some(r) if r == k => f.iter().fold(original, |o, x| {
                let x = at(x);
                [o[0] - x[0], o[1] - x[1]]
            }),
            Some(r) if k > r => f.get(k - 1).map_or([0.0; 2], at),
            _ => f.get(k).map_or([0.0; 2], at),
        }
    }

    /// Whether these play as the original less what is turned down.
    pub(crate) fn is_separated(&self) -> bool {
        self.separated
    }

    /// Frame `i` of these stems blended into `up`'s by `w` (0 these, 1 `up`), so the switch to high-quality
    /// stems is a short crossfade rather than a click where a stem is muted. Both separated (as they always
    /// are when one upgrades the other), the blend is of the stems themselves, under one read of the original.
    #[inline]
    pub(crate) fn mix_blend(
        &self,
        up: Option<&Stems>,
        w: f32,
        i: usize,
        gains: &[f32; MAX_STEMS],
        original: impl FnOnce() -> [f32; 2],
    ) -> [f32; 2] {
        let (up, w) = match up.filter(|u| u.frame_at(i).is_some()) {
            Some(u) if w >= 1.0 => return u.mix_blend(None, 0.0, i, gains, original),
            Some(u) if w > 0.0 => (Some(u), w),
            _ => (None, 0.0),
        };
        if self.separated {
            let o = original();
            let a = self.frame_at(i);
            let b = up.filter(|u| u.separated).and_then(|u| Some((u, u.frame_at(i)?)));
            let wa = if b.is_some() { 1.0 - w } else { 1.0 };
            let mut out = o;
            for (k, g) in gains.iter().enumerate().take(self.count()) {
                let cut = 1.0 - g;
                if cut == 0.0 {
                    continue;
                }
                let mut s = [0.0f32; 2];
                if let Some(a) = a {
                    let x = self.stem(a, k, o);
                    s = [x[0] * wa, x[1] * wa];
                }
                if let Some((u, b)) = b {
                    let x = u.stem(b, k, o);
                    s = [s[0] + x[0] * w, s[1] + x[1] * w];
                }
                out[0] -= s[0] * cut;
                out[1] -= s[1] * cut;
            }
            return out;
        }
        let sum = |f: Option<&[[i16; 2]]>| {
            let mut out = [0.0; 2];
            if let Some(f) = f {
                for (s, g) in f.iter().zip(gains) {
                    out[0] += s[0] as f32 * g;
                    out[1] += s[1] as f32 * g;
                }
            }
            [out[0] / 32_768.0, out[1] / 32_768.0]
        };
        let a = sum(self.frame_at(i));
        match up {
            Some(u) => {
                // Not expected (an NI file isn't upgraded), but kept smooth.
                let b = u.mix_blend(None, 0.0, i, gains, original);
                [a[0] + (b[0] - a[0]) * w, a[1] + (b[1] - a[1]) * w]
            }
            None => a,
        }
    }

    /// Frame `i` of only the stems with a weight, each scaled by it, with no original
    /// under them: what a deck sends into its stem effect (see `StemFx`). Blended into
    /// `up`'s by `w`, as [`Stems::mix_blend`]. Frames not separated yet are silence. `original` is read only for the rest of separated stems.
    #[inline]
    pub(crate) fn solo_blend(
        &self,
        up: Option<&Stems>,
        w: f32,
        i: usize,
        weights: &[f32; MAX_STEMS],
        original: impl FnOnce() -> [f32; 2],
    ) -> [f32; 2] {
        let wanted = |s: &Stems| s.rest.is_some_and(|r| weights[r] != 0.0);
        let o = if wanted(self) || up.is_some_and(wanted) { original() } else { [0.0; 2] };
        let sum = |s: &Stems| {
            let mut out = [0.0; 2];
            if let Some(f) = s.frame_at(i) {
                for (k, g) in weights.iter().enumerate().take(s.count()) {
                    if *g != 0.0 {
                        let x = s.stem(f, k, o);
                        out[0] += x[0] * g;
                        out[1] += x[1] * g;
                    }
                }
            }
            out
        };
        match up.filter(|u| u.frame_at(i).is_some()) {
            Some(u) if w >= 1.0 => sum(u),
            Some(u) if w > 0.0 => {
                let (a, b) = (sum(self), sum(u));
                [a[0] + (b[0] - a[0]) * w, a[1] + (b[1] - a[1]) * w]
            }
            _ => sum(self),
        }
    }

    /// How the stems that play now were made.
    pub fn playing_quality(&self) -> Quality {
        self.current().quality
    }
}

impl std::fmt::Debug for Stems {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Stems({} @ {} Hz)", self.count(), self.sample_rate)
    }
}

/// Converts a sample to 16 bits, clipping.
pub(crate) fn to_i16(x: f32) -> i16 {
    (x * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16
}

/// One stream being decoded: a file, and which of its audio tracks.
struct Input {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    rate: u32,
    frames: Option<u64>,
    queue: VecDeque<[i16; 2]>,
    done: bool,
    buf: Vec<f32>,
    /// For a stem kept as Opus: the samples still to drop at the start, and the way back to the track's rate.
    skip: usize,
    back: Option<Box<[crate::separation::StreamResampler; 2]>>,
    up: [Vec<f32>; 2],
}

impl Input {
    /// Opens the `index`th audio track of `path`.
    fn open(path: &Path, index: usize) -> Result<Input, String> {
        let err = |e: Error| format!("{}: {e}", path.display());
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let format = symphonia::default::get_probe()
            .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
            .map_err(err)?;
        let track = format
            .tracks()
            .iter()
            .filter(|t| matches!(t.codec_params, Some(CodecParameters::Audio(_))))
            .nth(index)
            .ok_or_else(|| format!("{}: no audio stream {index}", path.display()))?;
        let Some(CodecParameters::Audio(params)) = track.codec_params.clone() else {
            unreachable!("filtered above");
        };
        let decoder = crate::decode::make_decoder(&params).map_err(err)?;
        let mut rate = params.sample_rate.unwrap_or(0);
        let mut frames = track.num_frames;
        let (mut skip, mut back) = (0, None);
        // Our own Opus stems: the pre-skip dropped and the sound brought back to the rate it was made at.
        let own = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("opus"));
        if let Some((pre_skip, made_at)) = own.then(|| opus_head(path)).flatten() {
            skip = pre_skip;
            if made_at > 0 && made_at != 48_000 {
                let to = |n: u64| n * u64::from(made_at) / 48_000;
                frames = frames.map(to);
                back = Some(Box::new([(); 2].map(|_| crate::separation::StreamResampler::new(48_000, made_at))));
                rate = made_at;
            } else {
                rate = 48_000;
            }
        }
        Ok(Input {
            track_id: track.id,
            rate,
            frames,
            format,
            decoder,
            queue: VecDeque::new(),
            done: false,
            buf: Vec::new(),
            skip,
            back,
            up: [Vec::new(), Vec::new()],
        })
    }

    /// Decodes this stream's next packet into the queue.
    fn step(&mut self) -> Result<(), String> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => {
                    self.end();
                    return Ok(());
                }
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    self.end();
                    return Ok(());
                }
                Err(e) => return Err(e.to_string()),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            let decoded = match self.decoder.decode(&packet) {
                Ok(d) => d,
                Err(Error::DecodeError(_)) => continue,
                Err(e) => return Err(e.to_string()),
            };
            let spec = decoded.spec();
            if self.rate == 0 {
                self.rate = spec.rate();
            }
            let channels = spec.channels().count().max(1);
            decoded.copy_to_vec_interleaved(&mut self.buf);
            let dropped = self.skip.min(self.buf.len() / channels);
            self.skip -= dropped;
            let frames = self.buf[dropped * channels..].chunks_exact(channels);
            let Some(back) = &mut self.back else {
                for f in frames {
                    let r = if channels > 1 { f[1] } else { f[0] };
                    self.queue.push_back([to_i16(f[0]), to_i16(r)]);
                }
                return Ok(());
            };
            let [l, r]: [Vec<f32>; 2] = [0, 1].map(|c| frames.clone().map(|f| f[c.min(f.len() - 1)]).collect());
            back[0].push(&l, &mut self.up[0]);
            back[1].push(&r, &mut self.up[1]);
            self.drain_up();
            return Ok(());
        }
    }

    /// The end of the stream: what the resampler still holds goes to the queue.
    fn end(&mut self) {
        if let Some(back) = &mut self.back {
            back[0].finish(&mut self.up[0]);
            back[1].finish(&mut self.up[1]);
            self.drain_up();
        }
        self.done = true;
    }

    fn drain_up(&mut self) {
        let n = self.up[0].len().min(self.up[1].len());
        for i in 0..n {
            self.queue.push_back([to_i16(self.up[0][i]), to_i16(self.up[1][i])]);
        }
        self.up.iter_mut().for_each(|u| drop(u.drain(..n)));
    }
}

/// Where a track's stems come from.
#[derive(Clone, Debug, PartialEq)]
pub enum StemSource {
    /// An NI STEM file: audio streams 1 to 4 of the file itself.
    NiStem(PathBuf),
    /// One file per stem, in [`default_info`]'s order.
    Files(Vec<PathBuf>),
}

/// Where the stems of the file at `path` are, if it has any: the file itself
/// when it is an NI STEM file, else a finished separation in the cache.
pub fn find(path: &Path) -> Option<StemSource> {
    if is_ni_stem(path) {
        return Some(StemSource::NiStem(path.to_owned()));
    }
    let files = separated_files(&crate::cache::stems_dir(path)?);
    files.iter().all(|f| f.is_file()).then_some(StemSource::Files(files))
}

/// Whether `path` is named like an NI STEM file.
pub fn is_ni_stem(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_ascii_lowercase();
    name.ends_with(".stem.mp4") || name.ends_with(".stem.m4a")
}

/// The files of each stem, in [`default_info`]'s order.
const STEM_FILES: [&str; MAX_STEMS] = ["drums", "bass", "other", "vocals"];

/// The four files a separation into `dir` leaves: Opus, or FLAC from older caches and lossless keeping.
fn separated_files(dir: &Path) -> Vec<PathBuf> {
    STEM_FILES
        .iter()
        .map(|s| {
            let opus = dir.join(format!("{s}.opus"));
            if opus.is_file() { opus } else { dir.join(format!("{s}.flac")) }
        })
        .collect()
}

/// Writes the separated `stems` of `audio`, the track at `path`, to the cache as `keep` says, off the audio
/// thread; the folder appears whole or not at all. Stops early, keeping nothing, when `keep_going` turns false.
pub(crate) fn save(
    path: &Path,
    audio: &crate::track::Audio,
    stems: &Stems,
    keep: crate::separation::KeepAs,
    keep_going: impl Fn() -> bool,
) -> Result<(), String> {
    let dir = crate::cache::stems_dir(path).ok_or("no cache folder")?;
    let mut name = dir.file_name().ok_or("no cache folder")?.to_owned();
    name.push(".work");
    let work = dir.with_file_name(name);
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let count = stems.count().min(MAX_STEMS);
    let frames = stems.decoded().min(audio.len());
    // The song's Opus budget shared over its stems by how hard each is to code at 48 kHz, checked by coding
    // a few seconds of each; the total stays the same.
    let rates = match keep.bitrate() {
        Some(bitrate) => {
            let n48 = (frames as u64 * 48_000 / u64::from(stems.sample_rate.max(1))) as usize;
            let mut loads = Vec::new();
            let mut excerpts = Vec::new();
            for k in 0..count {
                let mut meter = sugar_opus::LoadMeter::new(48_000);
                let mut piece = [Vec::new(), Vec::new()];
                let mut at = 0;
                at_48k(audio, stems, k, &keep_going, |l, r| {
                    meter.push(l, r);
                    for (i, (&a, &b)) in l.iter().zip(r).enumerate() {
                        if in_excerpt(at + i, n48) {
                            piece[0].push(a);
                            piece[1].push(b);
                        }
                    }
                    at += l.len();
                    Ok(())
                })?;
                loads.push(meter.finish());
                excerpts.push(piece);
            }
            Some(sugar_opus::share_by_trial(bitrate, &loads, &excerpts))
        }
        None => None,
    };
    let written = (0..count).try_for_each(|k| {
        let ext = if rates.is_some() { "opus" } else { "flac" };
        let rate = rates.as_ref().map(|r| r[k]);
        write_stem(&work.join(format!("{}.{ext}", STEM_FILES[k])), audio, stems, k, rate, &keep_going)
    });
    if let Err(e) = written {
        let _ = std::fs::remove_dir_all(&work);
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&work, &dir).map_err(|e| e.to_string())?;
    crate::cache::touch_stems(&dir);
    Ok(())
}

/// Frames read from the stems at a time while one is written.
const SAVE_BLOCK: usize = 8192;

/// Whether frame `i` of `n` at 48 kHz is in the excerpt the bit split is tried on: three 2 s pieces spread
/// over the song.
fn in_excerpt(i: usize, n: usize) -> bool {
    const PIECE: usize = 96_000;
    (0..3).any(|k| {
        let at = n.saturating_sub(PIECE) * k / 2;
        (at..at + PIECE).contains(&i)
    })
}

/// Stem `k` brought to 48 kHz, handed to `f` a block at a time.
fn at_48k(
    audio: &crate::track::Audio,
    stems: &Stems,
    k: usize,
    keep_going: &impl Fn() -> bool,
    mut f: impl FnMut(&[f32], &[f32]) -> Result<(), String>,
) -> Result<(), String> {
    let rate = stems.sample_rate;
    let frames = stems.decoded().min(audio.len());
    let mut lr = [Vec::new(), Vec::new()];
    let mut rs = [(); 2].map(|_| crate::separation::StreamResampler::new(rate, 48_000));
    let mut up = [Vec::new(), Vec::new()];
    for s in (0..frames).step_by(SAVE_BLOCK) {
        if !keep_going() {
            return Err("stopped".into());
        }
        lr.iter_mut().for_each(Vec::clear);
        for i in s..(s + SAVE_BLOCK).min(frames) {
            let x = stems.frame_at(i).map_or([0.0; 2], |fr| stems.stem(fr, k, audio.frame(i)));
            lr[0].push(x[0]);
            lr[1].push(x[1]);
        }
        for c in 0..2 {
            rs[c].push(&lr[c], &mut up[c]);
        }
        let n = up[0].len().min(up[1].len());
        f(&up[0][..n], &up[1][..n])?;
        up.iter_mut().for_each(|u| drop(u.drain(..n)));
    }
    for c in 0..2 {
        rs[c].finish(&mut up[c]);
    }
    let n = up[0].len().min(up[1].len());
    f(&up[0][..n], &up[1][..n])
}

fn write_stem(
    file: &Path,
    audio: &crate::track::Audio,
    stems: &Stems,
    k: usize,
    bitrate: Option<u32>,
    keep_going: &impl Fn() -> bool,
) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", file.display());
    let rate = stems.sample_rate;
    let frames = stems.decoded().min(audio.len());
    let read = |s: usize, lr: &mut [Vec<f32>; 2]| {
        lr.iter_mut().for_each(Vec::clear);
        for i in s..(s + SAVE_BLOCK).min(frames) {
            let x = stems.frame_at(i).map_or([0.0; 2], |f| stems.stem(f, k, audio.frame(i)));
            lr[0].push(x[0]);
            lr[1].push(x[1]);
        }
    };
    let mut lr = [Vec::new(), Vec::new()];
    match bitrate {
        Some(bitrate) => {
            let out = std::io::BufWriter::new(File::create(file).map_err(err)?);
            let mut w = sugar_opus::OggOpusWriter::new(out, rate, bitrate).map_err(err)?;
            at_48k(audio, stems, k, keep_going, |l, r| w.push(l, r).map_err(err))?;
            w.finish().map_err(err)?;
        }
        None => {
            let mut w = crate::recorder::FlacFile::create(file, rate, 16).map_err(err)?;
            let mut inter = Vec::with_capacity(2 * SAVE_BLOCK);
            for s in (0..frames).step_by(SAVE_BLOCK) {
                if !keep_going() {
                    return Err("stopped".into());
                }
                read(s, &mut lr);
                inter.clear();
                inter.extend(lr[0].iter().zip(&lr[1]).flat_map(|(a, b)| [*a, *b]));
                w.write(&inter).map_err(err)?;
            }
            w.finish().map_err(err)?;
        }
    }
    Ok(())
}

/// The pre-skip and the rate of the sound before it was encoded, from an Ogg Opus file's `OpusHead`.
fn opus_head(path: &Path) -> Option<(usize, u32)> {
    let mut head = [0u8; 128];
    let n = File::open(path).ok()?.read(&mut head).ok()?;
    let at = head[..n].windows(8).position(|w| w == b"OpusHead")?;
    let h = head.get(at..at + 16)?;
    Some((usize::from(u16::from_le_bytes([h[10], h[11]])), u32::from_le_bytes([h[12], h[13], h[14], h[15]])))
}

/// Opens `source`'s stems; they decode as [`Decode::run`] goes.
pub struct Decode {
    stems: Arc<Stems>,
    inputs: Vec<Input>,
}

impl Decode {
    pub fn open(source: &StemSource) -> Result<Decode, String> {
        let (inputs, info) = match source {
            StemSource::NiStem(path) => {
                let info = read_manifest(path).unwrap_or_else(default_info);
                let inputs = (1..=MAX_STEMS).map(|i| Input::open(path, i)).collect::<Result<Vec<_>, _>>()?;
                (inputs, info)
            }
            StemSource::Files(files) => {
                let inputs = files.iter().map(|f| Input::open(f, 0)).collect::<Result<Vec<_>, _>>()?;
                (inputs, default_info())
            }
        };
        let rate = inputs[0].rate;
        if rate == 0 || inputs.iter().any(|i| i.rate != rate) {
            return Err("stems have different or unknown sample rates".into());
        }
        let expected = inputs.iter().filter_map(|i| i.frames).max().unwrap_or(0) as usize;
        let mut info = info;
        info.truncate(inputs.len());
        let expected = expected.max(CHUNK);
        let stems = match source {
            StemSource::Files(_) => Stems::separated(info, rate, expected, Quality::High),
            StemSource::NiStem(_) => Stems::new(info, rate, expected),
        };
        Ok(Decode { stems: Arc::new(stems), inputs })
    }

    pub fn stems(&self) -> &Arc<Stems> {
        &self.stems
    }

    /// Decodes to the end; stops early (with an error) if `keep_going`
    /// returns false.
    pub fn run(mut self, mut keep_going: impl FnMut() -> bool) -> Result<Arc<Stems>, String> {
        let stems = self.stems.clone();
        let mut buf: Vec<StemFrame> = Vec::with_capacity(CHUNK);
        let mut chunk = 0;
        // False once the stems are over their budget.
        let mut publish = |buf: &mut Vec<StemFrame>| {
            let kept = buf.is_empty() || stems.set(chunk, buf);
            chunk += 1;
            buf.clear();
            kept
        };
        loop {
            // Feed the stream that is furthest behind, so the queues stay short.
            let next = self.inputs.iter_mut().filter(|i| !i.done).min_by_key(|i| i.queue.len());
            let Some(input) = next else { break };
            input.step()?;
            // Frames all stems have reached are ready; a stream that ended
            // early plays silence from there.
            loop {
                let all = self.inputs.iter().all(|i| !i.queue.is_empty() || i.done);
                let any = self.inputs.iter().any(|i| !i.queue.is_empty());
                if !(all && any) {
                    break;
                }
                let mut frame = [[0i16; 2]; MAX_STEMS];
                for (k, i) in self.inputs.iter_mut().enumerate() {
                    frame[k] = i.queue.pop_front().unwrap_or_default();
                }
                buf.push(frame);
                if buf.len() == CHUNK {
                    if !publish(&mut buf) {
                        return Err("stems hold all the memory they may".into());
                    }
                    if !keep_going() {
                        return Err("stem decoding cancelled".into());
                    }
                }
            }
        }
        if !publish(&mut buf) {
            return Err("stems hold all the memory they may".into());
        }
        self.stems.complete.store(true, Ordering::Release);
        Ok(self.stems)
    }
}

/// Reads an MP4 box header at the reader's position: size and type, with
/// the size counting the header. None at the end of the file.
fn box_header(f: &mut (impl Read + Seek), end: u64) -> Option<(u64, [u8; 4], u64)> {
    let start = f.stream_position().ok()?;
    if start + 8 > end {
        return None;
    }
    let mut h = [0u8; 8];
    f.read_exact(&mut h).ok()?;
    let mut size = u32::from_be_bytes(h[..4].try_into().unwrap()) as u64;
    let kind: [u8; 4] = h[4..].try_into().unwrap();
    let mut header = 8;
    if size == 1 {
        let mut big = [0u8; 8];
        f.read_exact(&mut big).ok()?;
        size = u64::from_be_bytes(big);
        header = 16;
    } else if size == 0 {
        size = end - start;
    }
    (size >= header).then_some((start + size, kind, start + header))
}

/// Finds the box at `path` (e.g. `moov`, `udta`, `stem`) in `f` and returns its
/// contents.
fn find_box(f: &mut (impl Read + Seek), path: &[&[u8; 4]]) -> Option<Vec<u8>> {
    let mut end = f.seek(SeekFrom::End(0)).ok()?;
    f.seek(SeekFrom::Start(0)).ok()?;
    let mut path = path.iter();
    let mut want = path.next()?;
    while let Some((next, kind, body)) = box_header(f, end) {
        if &kind == *want {
            match path.next() {
                Some(w) => {
                    want = w;
                    end = next;
                    f.seek(SeekFrom::Start(body)).ok()?;
                }
                None => {
                    let mut data = vec![0u8; (next - body).min(1 << 20) as usize];
                    f.read_exact(&mut data).ok()?;
                    return Some(data);
                }
            }
        } else {
            f.seek(SeekFrom::Start(next)).ok()?;
        }
    }
    None
}

/// The stem names and colours from an NI STEM file's manifest.
pub fn read_manifest(path: &Path) -> Option<Vec<StemInfo>> {
    let mut f = File::open(path).ok()?;
    let data = find_box(&mut f, &[b"moov", b"udta", b"stem"])?;
    parse_manifest(&data)
}

fn parse_manifest(data: &[u8]) -> Option<Vec<StemInfo>> {
    let json: serde_json::Value = serde_json::from_slice(data).ok()?;
    let stems = json.get("stems")?.as_array()?;
    let info: Vec<StemInfo> = stems
        .iter()
        .take(MAX_STEMS)
        .zip(default_info())
        .map(|(s, default)| StemInfo {
            name: s.get("name").and_then(|n| n.as_str()).filter(|n| !n.is_empty()).map_or(default.name, str::to_owned),
            color: s
                .get("color")
                .and_then(|c| c.as_str())
                .and_then(|c| c.strip_prefix('#'))
                .filter(|c| c.len() == 6)
                .and_then(|c| u32::from_str_radix(c, 16).ok())
                .unwrap_or(default.color),
        })
        .collect();
    (!info.is_empty()).then_some(info)
}

#[cfg(test)]
mod tests {

    /// A span made ahead of the rest is covered on its own; past it, or before any of it, is not.
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_span_is_covered_without_the_rest() {
        let s = super::Stems::separated(super::default_info(), 48_000, super::CHUNK * 10, super::Quality::Fast);
        let chunk = || vec![[[0i16; 2]; super::MAX_STEMS]; super::CHUNK].into_boxed_slice();
        assert!(!s.covers(super::CHUNK * 3, super::CHUNK * 5));
        for k in 3..5 {
            assert!(s.fill(k, chunk()));
        }
        assert!(s.covers(super::CHUNK * 3 + 7, super::CHUNK * 5));
        assert!(!s.covers(super::CHUNK * 3, super::CHUNK * 5 + 1));
        assert!(!s.covers(super::CHUNK * 2, super::CHUNK * 4));
    }

    /// A stem written as `write_stem` writes Opus at 44.1 kHz, read back as a cached stem: in time and close.
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn opus_stems_come_back_at_the_track_rate_and_in_time() {
        let rate = 44_100;
        let n = rate as usize * 4;
        let x: Vec<f32> = (0..n)
            .map(|t| {
                let tt = t as f32 / rate as f32;
                0.3 * (2.0 * std::f32::consts::PI * 220.0 * tt).sin()
                    * (1.0 + (2.0 * std::f32::consts::PI * 2.0 * tt).sin())
                    * 0.5
            })
            .collect();
        let dir = std::env::temp_dir().join(format!("djsugar-opus-stems-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = STEM_FILES.iter().map(|s| dir.join(format!("{s}.opus"))).collect();
        for f in &files {
            let mut w = sugar_opus::OggOpusWriter::new(File::create(f).unwrap(), rate, 112_000).unwrap();
            let mut rs = [(); 2].map(|_| crate::separation::StreamResampler::new(rate, 48_000));
            let mut up = [Vec::new(), Vec::new()];
            for c in 0..2 {
                for piece in x.chunks(10_000) {
                    rs[c].push(piece, &mut up[c]);
                }
                rs[c].finish(&mut up[c]);
            }
            w.push(&up[0], &up[1]).unwrap();
            w.finish().unwrap();
        }
        assert_eq!(separated_files(&dir), files);
        let stems = Decode::open(&StemSource::Files(files)).unwrap().run(|| true).unwrap();
        assert_eq!(stems.sample_rate, rate);
        let (mut s, mut e) = (0f64, 0f64);
        for (i, &xi) in x.iter().enumerate().take(3 * n / 4).skip(n / 4) {
            let got = f64::from(stems.frame_at(i).unwrap()[0][0]) / 32768.0;
            s += f64::from(xi).powi(2);
            e += (f64::from(xi) - got).powi(2);
        }
        let snr = 10.0 * (s / e).log10();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(snr > 20.0, "{snr:.1} dB");
    }
    use super::*;

    #[test]
    fn vocal_levels_come_from_the_vocal_stem() {
        let rate = 1000;
        let frames: Vec<[[f32; 2]; MAX_STEMS]> = (0..3 * rate)
            .map(|i| {
                let mut f = [[0.0; 2]; MAX_STEMS];
                f[1] = [0.3, 0.3];
                // Silent, then singing over the bass, then a whisper.
                f[3] = match i / rate {
                    0 => [0.0, 0.0],
                    1 => [0.9, -0.9],
                    _ => [0.03, 0.03],
                };
                f
            })
            .collect();
        let stems = Stems::from_frames(default_info(), rate as u32, &frames);
        let v = stems.vocal_levels(10.0, |_| [0.0; 2]).unwrap();
        assert_eq!(v.len(), 30);
        assert_eq!((v[5], v[15], v[25]), (0, 255, 0));
    }

    #[test]
    fn levels_follow_each_stem() {
        // One second each: bass loud then vocals at a quarter.
        let rate = 1000;
        let frames: Vec<[[f32; 2]; MAX_STEMS]> = (0..2 * rate)
            .map(|i| {
                let mut f = [[0.0; 2]; MAX_STEMS];
                if i < rate {
                    f[1] = [0.8, -0.8];
                } else {
                    f[3] = [0.2, 0.2];
                }
                f
            })
            .collect();
        let stems = Stems::from_frames(default_info(), rate as u32, &frames);
        let levels = stems.levels(10.0, |_| [0.0; 2]).unwrap();
        assert_eq!(levels.len(), 20);
        assert_eq!(levels[0], [0, 255, 0, 0]);
        // A quarter of the loudest: half, as a square root.
        assert_eq!(levels[15], [0, 0, 0, 128]);
    }
    use crate::decode::tests::write_wav;

    #[test]
    fn manifest_names_and_colours() {
        let json = br##"{"version":1,"mastering_dsp":{},"stems":[
            {"name":"Beat","color":"#FF0000"},{"name":"Bass","color":"#00FF00"},
            {"name":"","color":"bad"},{"name":"Vox","color":"#0000FF"}]}"##;
        let info = parse_manifest(json).unwrap();
        assert_eq!(info.len(), 4);
        assert_eq!(info[0].name, "Beat");
        assert_eq!(info[0].color, 0xFF0000);
        // Missing values take NI's defaults.
        assert_eq!(info[2].name, "Instru");
        assert_eq!(info[2].color, 0xA26018);
        assert_eq!(info[3].color, 0x0000FF);
    }

    #[test]
    fn finds_the_manifest_box() {
        let manifest = br##"{"stems":[{"name":"A","color":"#010203"}]}"##;
        let mut stem_box = Vec::new();
        stem_box.extend_from_slice(&(8 + manifest.len() as u32).to_be_bytes());
        stem_box.extend_from_slice(b"stem");
        stem_box.extend_from_slice(manifest);
        let wrap = |kind: &[u8; 4], body: &[u8]| {
            let mut v = (8 + body.len() as u32).to_be_bytes().to_vec();
            v.extend_from_slice(kind);
            v.extend_from_slice(body);
            v
        };
        let mut file = wrap(b"ftyp", b"M4A mp42");
        file.extend(wrap(b"mdat", &[0; 32]));
        let mut moov = wrap(b"mvhd", &[0; 20]);
        moov.extend(wrap(b"udta", &stem_box));
        file.extend(wrap(b"moov", &moov));
        let mut cur = std::io::Cursor::new(file);
        let data = find_box(&mut cur, &[b"moov", b"udta", b"stem"]).unwrap();
        let info = parse_manifest(&data).unwrap();
        assert_eq!(info[0].name, "A");
        assert_eq!(info[0].color, 0x010203);
        assert!(find_box(&mut cur, &[b"moov", b"trak"]).is_none());
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn upgrade_plays_where_it_is_made() {
        let info = default_info;
        let fast = Stems::separated(info(), 44_100, 3 * CHUNK, Quality::Fast);
        (0..3).for_each(|k| assert!(fast.fill(k, vec![[[1000, 1000]; MAX_STEMS]; CHUNK].into_boxed_slice())));
        fast.finish();
        let up = Arc::new(Stems::separated(info(), 44_100, 3 * CHUNK, Quality::High));
        assert!(fast.set_upgrade(up.clone()));
        assert!(fast.ready_upgrade().is_none());
        up.fill(0, vec![[[2000, 2000]; MAX_STEMS]; CHUNK].into_boxed_slice());
        // The drums cut from a silent original: what is left is minus its stem.
        let cut = |i| fast.mix(i, &[0.0, 1.0, 1.0, 1.0], || [0.0; 2])[0];
        assert!((cut(10) + 2000.0 / 32_768.0).abs() < 1e-6, "made: the upgrade plays");
        assert!((cut(CHUNK + 10) + 1000.0 / 32_768.0).abs() < 1e-6, "not yet: the first stems do");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn decodes_and_mixes_separate_stem_files() {
        let dir = std::env::temp_dir().join(format!("djsugar-stems-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = (0..4)
            .map(|k| {
                let p = dir.join(format!("{k}.wav"));
                // Stem k is a constant level (k + 1) / 10 on the left, and its
                // negative on the right; the last stem is shorter.
                let n = if k == 3 { 50_000 } else { 100_000 };
                let v = ((k + 1) as f32 / 10.0 * 32_768.0) as i16;
                let samples: Vec<i16> = (0..n).flat_map(|_| [v, -v]).collect();
                write_wav(&p, 44_100, 2, &samples);
                p
            })
            .collect();
        let d = Decode::open(&StemSource::Files(files)).unwrap();
        assert_eq!(d.stems().count(), 4);
        assert_eq!(d.stems().info[0].name, "Drums");
        assert_eq!(d.stems().info[3].name, "Vocal");
        let stems = d.run(|| true).unwrap();
        assert!(stems.is_complete());
        assert_eq!(stems.decoded(), 100_000);
        // Separated stems play as the original (here the sum of the
        // stems) less what is turned down.
        let original = |i: usize| move || [if i < 50_000 { 1.0 } else { 0.6 }, 0.0];
        let all = stems.mix(20_000, &[1.0; 4], original(20_000));
        assert!((all[0] - 1.0).abs() < 1e-3);
        let drums = stems.mix(20_000, &[1.0, 0.0, 0.0, 0.0], original(20_000));
        assert!((drums[0] - 0.1).abs() < 1e-3, "{drums:?}");
        // Drums and vocals muted, bass at half.
        let some = stems.mix(20_000, &[0.0, 0.5, 1.0, 0.0], original(20_000));
        assert!((some[0] - 0.4).abs() < 1e-3);
        // Past the end of the short stem it is silent.
        let late = stems.mix(60_000, &[0.0, 0.0, 0.0, 1.0], original(60_000));
        assert!(late[0].abs() < 1e-3, "{late:?}");
        // Where there are no stems yet, the original plays.
        assert_eq!(stems.mix(500_000, &[0.0; 4], || [0.7, 0.7]), [0.7, 0.7]);
        // Instru isn't kept: it is the original less the others, alone as well as in the mix.
        let bytes: usize = stems.chunks.iter().filter_map(OnceLock::get).map(|c| std::mem::size_of_val(&**c)).sum();
        assert_eq!(bytes, 100_000 * 3 * 4);
        let instru = stems.solo_blend(None, 0.0, 20_000, &[0.0, 0.0, 1.0, 0.0], original(20_000));
        assert!((instru[0] - 0.3).abs() < 1e-3, "{instru:?}");
        let levels = stems.levels(1.0, |i| original(i)()).unwrap();
        assert_eq!(levels[0][2], 255, "Instru, made from the original, is the loudest");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recognises_ni_stem_names() {
        assert!(is_ni_stem(Path::new("/m/Track.stem.mp4")));
        assert!(is_ni_stem(Path::new("/m/Track.STEM.M4A")));
        assert!(!is_ni_stem(Path::new("/m/Track.mp4")));
    }
}
