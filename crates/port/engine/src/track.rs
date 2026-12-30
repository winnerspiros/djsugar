//! Track metadata, decoded audio and waveform summaries.

use std::borrow::Cow;
use std::fmt;
use std::path::PathBuf;

use crate::beats::BeatGrid;
use crate::cover::Cover;
use crate::loudness::Loudness;
use crate::stems::Stems;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

/// Slices per second of audio in the finest level of a waveform summary.
pub const WAVEFORM_RATE: f64 = 1000.0;

/// One waveform slice: the peak of the low, mid and high bands and of the whole signal,
/// then their RMS in the same order. Each is the square root of the level relative to
/// the track's loudest peak, scaled to 0..255, which keeps detail in quiet passages.
pub type WaveformBin = [u8; 8];

/// A track's waveform summary at several resolutions.
#[derive(Clone, Debug, Default)]
pub struct Waveform {
    /// Slices per second in `levels[0]`.
    pub bins_per_second: f64,
    /// `levels[0]` is the full resolution; each further level merges pairs of slices of the one before
    /// (peaks by maximum, RMS by power), down to a single slice (see [`Waveform::from_finest`]). Zoomed-out
    /// views read a coarser level instead of scanning thousands of slices per pixel.
    pub levels: Vec<Vec<WaveformBin>>,
    /// The track's harmony over time, for finding where its chords change
    /// (see [`crate::phrases`]); empty for analyses from before it was kept.
    pub chroma: Chroma,
}

/// How strongly each of the 12 pitch classes (C first) sounds, in steps of
/// `1 / per_second` seconds, each step scaled so its strongest class is 255.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chroma {
    pub per_second: f64,
    pub steps: Vec<[u8; 12]>,
}

impl Waveform {
    /// How long the track it shows is.
    pub fn seconds(&self) -> f64 {
        match self.levels.first() {
            Some(finest) if self.bins_per_second > 0.0 => finest.len() as f64 / self.bins_per_second,
            _ => 0.0,
        }
    }

    /// A waveform from its finest level; each coarser level merges pairs of
    /// slices of the one before, keeping the larger peak and the mean power.
    pub fn from_finest(bins_per_second: f64, finest: Vec<WaveformBin>) -> Self {
        // Bins hold the square root of the level; power is its square.
        let power = |b: u8| (b as f32 / 255.0).powi(4);
        let unpower = |p: f32| (p.sqrt().sqrt() * 255.0).round() as u8;
        let mut levels = vec![finest];
        while levels.last().unwrap().len() > 1 {
            let next =
                levels
                    .last()
                    .unwrap()
                    .chunks(2)
                    .map(|c| {
                        let (a, b) = (c[0], *c.last().unwrap());
                        std::array::from_fn(|k| {
                            if k < 4 { a[k].max(b[k]) } else { unpower((power(a[k]) + power(b[k])) * 0.5) }
                        })
                    })
                    .collect();
            levels.push(next);
        }
        Waveform { bins_per_second, levels, chroma: Chroma::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.levels.first().is_none_or(|l| l.is_empty())
    }

    /// The whole track in `slices` slices, each the loudest peak and the mean RMS of its part of the finest level, on the same
    /// square-root scale, then the mids' and the highs' shares of its power (0 to 255; the bass has the rest): what the library
    /// draws as a track's mini waveform, shaded by its sound as the deck waveforms are. Empty when the track isn't analysed.
    pub fn overview(&self, slices: usize) -> Vec<OverviewSlice> {
        let Some(finest) = self.levels.first().filter(|l| !l.is_empty()) else {
            return Vec::new();
        };
        let power = |b: u8| (b as f32 / 255.0).powi(4);
        (0..slices)
            .map(|i| {
                let from = i * finest.len() / slices;
                let to = ((i + 1) * finest.len() / slices).max(from + 1);
                let part = &finest[from.min(finest.len() - 1)..to.min(finest.len())];
                let peak = part.iter().map(|b| b[3]).max().unwrap_or(0);
                let mean = part.iter().map(|b| power(b[7])).sum::<f32>() / part.len() as f32;
                let band = |k: usize| part.iter().map(|b| power(b[k])).sum::<f32>();
                let (low, mid, high) = (band(4), band(5), band(6));
                let all = low + mid + high;
                let share = |p: f32| {
                    if all > 0.0 { (p / all * 255.0).round() as u8 } else { 85 }
                };
                [peak, (mean.sqrt().sqrt() * 255.0).round() as u8, share(mid), share(high)]
            })
            .collect()
    }
}

/// One slice of a track's overview: its peak, its RMS, then the mids' and
/// the highs' shares of its power (see [`Waveform::overview`]).
pub type OverviewSlice = [u8; 4];

/// Where a track's audio comes from.
#[derive(Clone, Debug)]
pub enum Source {
    /// Generated on load by [`crate::synth`], for the built-in sample library.
    Synth {
        seed: u64,
    },
    File(PathBuf),
}

/// Frames per chunk of [`Audio`] (about 1.5 s at 44.1 kHz).
const CHUNK: usize = 1 << 16;

/// Frames in the first chunk. The chunks before the first whole one double from it, so a load's first sound waits on
/// a tenth of a second of decoding rather than a chunk and a half.
const FIRST: usize = 1 << 12;

/// Chunks before the first whole one: 4096, 4096, 8192, 16 384 and 32 768 frames.
const SMALL: usize = (CHUNK / FIRST).trailing_zeros() as usize + 1;

/// The chunk holding frame `i`, and where in it.
#[inline]
fn chunk_of(i: usize) -> (usize, usize) {
    if i >= CHUNK {
        (SMALL - 1 + i / CHUNK, i % CHUNK)
    } else if i < FIRST {
        (0, i)
    } else {
        let bit = usize::BITS as usize - 1 - i.leading_zeros() as usize;
        (bit - FIRST.trailing_zeros() as usize + 1, i - (1 << bit))
    }
}

/// Frames in chunk `k`.
fn chunk_len(k: usize) -> usize {
    match k {
        0 => FIRST,
        _ if k < SMALL => FIRST << (k - 1),
        _ => CHUNK,
    }
}

/// How an [`Audio`] keeps its decoded frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// As 32-bit floats: for sources of more than 16 bits, and for audio made here.
    Float,
    /// As 16-bit samples under one scale a chunk, half the memory: for 16-bit and lossy sources, whose own
    /// resolution lies under it (see `Stored::sixteen`).
    Sixteen,
}

impl Depth {
    /// How to keep a source of `bits` bits a sample; lossy codecs give none and are kept in 16.
    pub fn of(bits: Option<u32>) -> Depth {
        match bits {
            Some(b) if b > 16 => Depth::Float,
            _ => Depth::Sixteen,
        }
    }
}

/// One chunk of decoded frames, as [`Depth`] says.
enum Stored {
    Float(Box<[[f32; 2]]>),
    Sixteen { scale: f32, frames: Box<[[i16; 2]]> },
}

impl Stored {
    /// `frames` in 16 bits. Exactly when every sample is a 16-bit one (16-bit PCM or FLAC), so they play bit for bit
    /// as the file has them; else under a scale from the chunk's peak, so a lossy decoder's overs past full scale are
    /// kept unclipped and the rounding stays at least 96 dB under the chunk's peak.
    fn sixteen(frames: &[[f32; 2]]) -> Stored {
        let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
        let exact = frames.iter().flatten().all(|&v| {
            let q = v * 32_768.0;
            q == q.round() && (-32_768.0..=32_767.0).contains(&q)
        });
        let peak = frames.iter().flatten().fold(0.0f32, |m, &v| m.max(clean(v).abs()));
        let scale = if exact || peak == 0.0 { 1.0 / 32_768.0 } else { peak / f32::from(i16::MAX) };
        let q = |v: f32| (clean(v) / scale).round() as i16;
        Stored::Sixteen { scale, frames: frames.iter().map(|f| [q(f[0]), q(f[1])]).collect() }
    }

    fn len(&self) -> usize {
        match self {
            Stored::Float(f) => f.len(),
            Stored::Sixteen { frames, .. } => frames.len(),
        }
    }

    /// The bytes it holds.
    fn bytes(&self) -> usize {
        match self {
            Stored::Float(f) => std::mem::size_of_val(&**f),
            Stored::Sixteen { frames, .. } => std::mem::size_of_val(&**frames),
        }
    }

    #[inline]
    fn get(&self, i: usize) -> Option<[f32; 2]> {
        match self {
            Stored::Float(f) => f.get(i).copied(),
            Stored::Sixteen { scale, frames } => {
                frames.get(i).map(|f| [f32::from(f[0]) * scale, f32::from(f[1]) * scale])
            }
        }
    }

    /// The frames as floats: borrowed when they are kept so, else made.
    fn floats(&self) -> Cow<'_, [[f32; 2]]> {
        match self {
            Stored::Float(f) => Cow::Borrowed(f),
            Stored::Sixteen { .. } => Cow::Owned((0..self.len()).filter_map(|i| self.get(i)).collect()),
        }
    }
}

/// One chunk of decoded frames, set once when it has been decoded.
type Chunk = OnceLock<Stored>;

/// A decoded chunk's frames as floats, from [`Audio::decoded_chunks`]: a slice, and frames by value when iterated.
pub struct Decoded<'a>(Cow<'a, [[f32; 2]]>);

impl std::ops::Deref for Decoded<'_> {
    type Target = [[f32; 2]];

    fn deref(&self) -> &[[f32; 2]] {
        &self.0
    }
}

impl<'a> IntoIterator for Decoded<'a> {
    type Item = [f32; 2];
    type IntoIter = DecodedFrames<'a>;

    fn into_iter(self) -> DecodedFrames<'a> {
        DecodedFrames { chunk: self, at: 0 }
    }
}

/// The frames of a [`Decoded`] chunk, in order.
pub struct DecodedFrames<'a> {
    chunk: Decoded<'a>,
    at: usize,
}

impl Iterator for DecodedFrames<'_> {
    type Item = [f32; 2];

    fn next(&mut self) -> Option<[f32; 2]> {
        let f = self.chunk.get(self.at).copied()?;
        self.at += 1;
        Some(f)
    }
}

/// Decoded stereo audio at the file's own sample rate, kept as its [`Depth`] says. A track can play while it is still being decoded: an [`AudioWriter`]
/// fills it in order, one chunk at a time, and frames that aren't decoded yet read as silence. Decoding runs hundreds of
/// times faster than playback, so in practice only a seek far ahead in the first second after loading can land on them.
pub struct Audio {
    pub sample_rate: u32,
    chunks: Box<[Chunk]>,
    /// Frames in the track: the decoder's estimate until decoding finishes.
    len: AtomicUsize,
    /// Frames decoded so far.
    decoded: AtomicUsize,
    complete: AtomicBool,
    /// The track split into stems, when it has them; set once they start
    /// decoding, possibly while the track is already playing.
    stems: OnceLock<Arc<Stems>>,
    /// What the model adds to better its sound, filled in while it may already be playing.
    layer: OnceLock<Arc<crate::restore::Layer>>,
    /// How loud the track is, once analysed; auto gain levels it.
    loudness: OnceLock<Loudness>,
    /// The decoded chunks' bytes, in [`crate::held::SONGS`].
    held: crate::held::Held,
}

impl Audio {
    /// Audio that is already fully decoded.
    pub fn from_frames(sample_rate: u32, frames: Vec<[f32; 2]>) -> Self {
        Self::from_slice(sample_rate, &frames)
    }

    /// As [`Audio::from_frames`], from frames that stay with their owner.
    pub fn from_slice(sample_rate: u32, frames: &[[f32; 2]]) -> Self {
        let (audio, mut writer) = Audio::writer(sample_rate, frames.len());
        writer.extend(frames);
        drop(writer.finish());
        Arc::try_unwrap(audio).unwrap_or_else(|_| unreachable!("the writer is gone"))
    }

    /// Empty audio of about `expected_frames` frames, and the writer that fills
    /// it. Frames beyond one chunk past the estimate are dropped.
    pub fn writer(sample_rate: u32, expected_frames: usize) -> (Arc<Audio>, AudioWriter) {
        Self::writer_for(sample_rate, expected_frames, expected_frames, Depth::Float)
    }

    /// As [`Audio::writer`], with room for up to `room` frames, kept at `depth`.
    pub fn writer_for(
        sample_rate: u32,
        expected_frames: usize,
        room: usize,
        depth: Depth,
    ) -> (Arc<Audio>, AudioWriter) {
        let chunks = (0..room.max(expected_frames) / CHUNK + SMALL + 1).map(|_| OnceLock::new()).collect();
        let audio = Arc::new(Audio {
            sample_rate,
            chunks,
            len: AtomicUsize::new(expected_frames),
            decoded: AtomicUsize::new(0),
            complete: AtomicBool::new(false),
            stems: OnceLock::new(),
            layer: OnceLock::new(),
            loudness: OnceLock::new(),
            held: crate::held::Held::new(&crate::held::SONGS),
        });
        let writer = AudioWriter { audio: audio.clone(), buf: Vec::with_capacity(FIRST), chunk: 0, depth };
        (audio, writer)
    }

    pub fn len(&self) -> usize {
        self.len.load(Ordering::Acquire)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Frames decoded so far; all of them once [`Audio::is_complete`].
    pub fn decoded(&self) -> usize {
        self.decoded.load(Ordering::Acquire)
    }

    pub fn is_complete(&self) -> bool {
        self.complete.load(Ordering::Acquire)
    }

    /// Frame `i`, or silence if it isn't decoded yet or is past the end.
    #[inline]
    pub fn frame(&self, i: usize) -> [f32; 2] {
        let (k, at) = chunk_of(i);
        self.chunks.get(k).and_then(OnceLock::get).and_then(|c| c.get(at)).unwrap_or([0.0; 2])
    }

    /// Frames `first..first + n` as one slice, when they are decoded, lie in one chunk and are kept as floats.
    #[inline]
    pub fn span(&self, first: usize, n: usize) -> Option<&[[f32; 2]]> {
        let (k, at) = chunk_of(first);
        match self.chunks.get(k).and_then(OnceLock::get)? {
            Stored::Float(c) => c.get(at..at + n),
            Stored::Sixteen { .. } => None,
        }
    }

    /// The decoded frames, in order, as chunks; those kept in 16 bits are made floats a chunk at a time.
    pub fn decoded_chunks(&self) -> impl Iterator<Item = Decoded<'_>> {
        self.chunks.iter().map_while(|c| c.get().map(|c| Decoded(c.floats())))
    }

    /// Frames `first..first + n`, left and right apart, read from the chunks they lie in; silence where they aren't
    /// decoded. What the stem models take in, a stretch at a time, rather than a copy of the whole song.
    pub fn channels(&self, first: usize, n: usize) -> [Vec<f32>; 2] {
        let mut out = [vec![0.0; n], vec![0.0; n]];
        let mut i = first;
        while i < first + n {
            let (k, at) = chunk_of(i);
            let Some(c) = self.chunks.get(k).and_then(OnceLock::get) else { break };
            let take = (c.len() - at).min(first + n - i);
            for j in 0..take {
                let f = c.get(at + j).unwrap_or([0.0; 2]);
                out[0][i - first + j] = f[0];
                out[1][i - first + j] = f[1];
            }
            i += take.max(1);
        }
        out
    }

    pub fn duration(&self) -> f64 {
        self.len() as f64 / self.sample_rate as f64
    }

    /// The track's stems, if it has them.
    pub fn stems(&self) -> Option<&Arc<Stems>> {
        self.stems.get()
    }

    /// What the model adds to the track's sound, if it has begun on it.
    pub fn layer(&self) -> Option<&Arc<crate::restore::Layer>> {
        self.layer.get()
    }

    /// Gives the audio its added layer, which must be at its rate and length. False if it already has one.
    pub fn set_layer(&self, layer: Arc<crate::restore::Layer>) -> bool {
        layer.sample_rate() == self.sample_rate && layer.len() == self.len() && self.layer.set(layer).is_ok()
    }

    /// How loud the track is, once it has been analysed.
    pub fn loudness(&self) -> Option<Loudness> {
        self.loudness.get().copied()
    }

    /// Sets how loud the track is; the first measurement stays.
    pub fn set_loudness(&self, loudness: Loudness) {
        let _ = self.loudness.set(loudness);
    }

    /// Gives the audio its stems, which must be at its sample rate. False if
    /// it already has stems or the rate differs.
    pub fn set_stems(&self, stems: Arc<Stems>) -> bool {
        stems.sample_rate == self.sample_rate && self.stems.set(stems).is_ok()
    }
}

impl fmt::Debug for Audio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Audio({} frames @ {} Hz)", self.len(), self.sample_rate)
    }
}

/// Fills an [`Audio`] while it may already be playing.
pub struct AudioWriter {
    audio: Arc<Audio>,
    buf: Vec<[f32; 2]>,
    chunk: usize,
    depth: Depth,
}

impl AudioWriter {
    pub fn push(&mut self, frame: [f32; 2]) {
        self.buf.push(frame);
        if self.buf.len() == chunk_len(self.chunk) {
            self.flush();
        }
    }

    pub fn extend(&mut self, frames: &[[f32; 2]]) {
        for &f in frames {
            self.push(f);
        }
    }

    /// The audio being written.
    pub fn audio(&self) -> &Arc<Audio> {
        &self.audio
    }

    /// Publishes the frames buffered so far as a chunk.
    fn flush(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        let frames = std::mem::replace(&mut self.buf, Vec::with_capacity(chunk_len(self.chunk + 1)));
        let n = frames.len();
        if let Some(slot) = self.audio.chunks.get(self.chunk) {
            let stored = match self.depth {
                Depth::Float => Stored::Float(frames.into_boxed_slice()),
                Depth::Sixteen => Stored::sixteen(&frames),
            };
            let bytes = stored.bytes();
            if slot.set(stored).is_ok() {
                self.audio.held.add::<u8>(bytes);
            }
            self.chunk += 1;
            let decoded = self.audio.decoded.fetch_add(n, Ordering::AcqRel) + n;
            // Play on past the estimate while frames keep coming.
            self.audio.len.fetch_max(decoded, Ordering::AcqRel);
        }
    }

    /// Publishes the last frames and sets the audio's true length.
    pub fn finish(mut self) -> Arc<Audio> {
        self.end();
        self.audio.clone()
    }

    fn end(&mut self) {
        self.flush();
        let a = &self.audio;
        a.len.store(a.decoded.load(Ordering::Acquire), Ordering::Release);
        a.complete.store(true, Ordering::Release);
    }
}

/// A writer that stops early, its decoding failed or cancelled, ends the audio where it got to: nothing waits on
/// more that will never come.
impl Drop for AudioWriter {
    fn drop(&mut self) {
        if !self.audio.is_complete() {
            self.end();
        }
    }
}

#[derive(Clone, Debug)]
pub struct Track {
    pub id: usize,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub genre: String,
    /// 0..5 stars.
    pub rating: u8,
    /// Tempo from tags or analysis; 0 when unknown until the track is analysed.
    pub bpm: f64,
    pub key: String,
    pub duration: f64,
    /// Offset of the first beat in seconds.
    pub first_beat: f64,
    /// Where every beat falls, when the tempo changes within the track or the
    /// grid was edited; empty means a steady `bpm` from `first_beat`. Set it
    /// with [`Track::set_grid`], which keeps `bpm` and `first_beat` in step.
    pub grid: BeatGrid,
    pub source: Source,
    /// Band peaks and RMS for drawing, as needed for the
    /// RGB waveforms. Empty until the track is loaded and analysed.
    pub waveform: Arc<Waveform>,
    /// Set on the copy of the track that is loaded on a deck.
    pub audio: Option<Arc<Audio>>,
    /// Album art, looked up when the track is loaded on a deck.
    pub cover: Option<Arc<Cover>>,
    /// What the library knows beyond the file's tags.
    pub info: LibraryInfo,
}

/// A track's details from the library: what the DJ set, or brought in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibraryInfo {
    pub comment: String,
    /// The track's grouping, e.g. "11 YOGA".
    pub grouping: String,
    /// The DJ's tags on the track, each in one of their tag groups (see
    /// `djsugar_library::tags`): "Uplifting" in Mood, "Synth" and "Vocals"
    /// in Instruments.
    pub tags: Vec<TrackTag>,
    /// Tags another app keeps for the track, as it brings them in: where
    /// that app keeps the tag (a "User 1" field, a My Tag
    /// category) and the tag. The library puts them in the DJ's groups.
    pub imported_tags: Vec<(String, String)>,
    /// Colour as 0xRRGGBB.
    pub color: Option<u32>,
    pub play_count: u32,
    pub hotcues: Vec<Hotcue>,
    /// The tempo and first beat came from the library and are kept, rather
    /// than replaced by this app's analysis.
    pub fixed_grid: bool,
    /// The library's grid was found by this app's analysis, so analysing
    /// the track again on request may replace it (unlike one the DJ edited
    /// or an import brought).
    pub grid_analysed: bool,
    /// Where the library's grid came from: "analysis", "user", or the app
    /// it was brought in from; empty without one.
    pub grid_from: String,
    /// The DJ locked the grid: edits and analysis leave it alone.
    pub grid_locked: bool,
    /// A mix's render heard once as its preview: never separated, restored or kept in the analysis cache.
    pub preview: bool,
    /// The analysed grid fits the beats poorly: worth checking by ear.
    pub grid_unsure: bool,
    /// The share of the tracked beats on the analysed grid, 0 to 1; NaN where unknown (see
    /// [`crate::analysis::Analysis::grid_fit`]), 0 for a grid not analysed.
    pub grid_fit: f32,
    /// When the track joined the library, as a Unix time (0 if unknown).
    pub added: i64,
    /// The library has the track but its file is not on disk.
    pub missing: bool,
    /// Whether `key` was found by this app's analysis, so a different key
    /// detector may replace it; false for keys from tags or another app.
    /// None when not known (libraries from before this was kept).
    pub key_detected: Option<bool>,
    /// The remixer or mix name, e.g. "Club Mix".
    pub remix: String,
    /// The year, or a full date, as the tags give it.
    pub year: String,
    /// Its number on the album; 0 for none.
    pub track_number: u32,
    /// A gain the DJ set for this track, in dB; the deck's gain knob is set
    /// to it when the track loads.
    pub gain_db: Option<f32>,
    /// When it was last played, as a Unix time.
    pub last_played: Option<i64>,
    /// Its disc on the release; 0 for none.
    pub disc_number: u32,
    /// Record label.
    pub label: String,
    pub composer: String,
    /// Who remixed it, where the tags keep that apart from the mix name.
    pub remixer: String,
    pub isrc: String,
    /// Named sections, phrases and mix points, in time order.
    pub markers: Vec<Marker>,
    /// Where the track is on its way into the collection: "inbox",
    /// "triage", "collection", or empty when the DJ hasn't set up the
    /// stage folders.
    pub stage: String,
}

impl LibraryInfo {
    /// The names of the track's tags in `group`, in the order they were added.
    pub fn tags_in(&self, group: i64) -> impl Iterator<Item = &str> {
        self.tags.iter().filter(move |t| t.group == group).map(|t| t.name.as_str())
    }

    /// Whether the track has `name` in `group`, whatever its case.
    pub fn has_tag(&self, group: i64, name: &str) -> bool {
        self.tags_in(group).any(|t| same_tag(t, name))
    }

    /// The track's tags in `group` as one line, "Synth, Vocals"; as
    /// [`split_tags`] reads it back.
    pub fn tag_text(&self, group: i64) -> String {
        self.tags_in(group).collect::<Vec<_>>().join(", ")
    }

    /// Makes `names` the track's tags in `group`, in that order: tidied
    /// ([`tag_name`]), empty ones and repeats left out.
    pub fn set_tags_in(&mut self, group: i64, names: impl IntoIterator<Item = String>) {
        let at = self.tags.iter().position(|t| t.group == group).unwrap_or(self.tags.len());
        self.tags.retain(|t| t.group != group);
        let mut new: Vec<TrackTag> = Vec::new();
        for name in names {
            let name = tag_name(&name);
            if !name.is_empty() && !new.iter().any(|t| same_tag(&t.name, &name)) {
                new.push(TrackTag { group, name });
            }
        }
        let at = at.min(self.tags.len());
        self.tags.splice(at..at, new);
    }

    /// Adds `name` to `group`, unless the track has it; with `single`, it
    /// replaces the tag the track had there.
    pub fn add_tag(&mut self, group: i64, name: &str, single: bool) {
        if self.has_tag(group, name) {
            return;
        }
        let mut names: Vec<String> =
            if single { Vec::new() } else { self.tags_in(group).map(str::to_string).collect() };
        names.push(name.to_string());
        self.set_tags_in(group, names);
    }

    /// Takes `name` out of `group`.
    pub fn remove_tag(&mut self, group: i64, name: &str) {
        self.tags.retain(|t| t.group != group || !same_tag(&t.name, name));
    }
}

/// A tag on a track: its name, in one of the DJ's tag groups (by the
/// group's id in the library).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackTag {
    pub group: i64,
    pub name: String,
}

/// Two tag names are the same tag whatever their case.
pub fn same_tag(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// A tag's name as the library keeps it: trimmed, without the `#` other
/// apps' hashtags start with, with no commas or line breaks (which part
/// tags in [`LibraryInfo::tag_text`]) and single spaces.
pub fn tag_name(s: &str) -> String {
    s.trim()
        .trim_start_matches('#')
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Tags typed on one line, parted by commas: "Synth, Vocals".
pub fn split_tags(text: &str) -> Vec<String> {
    text.split([',', '\n']).map(tag_name).filter(|t| !t.is_empty()).collect()
}

/// Hashtags as DJs type them, "#synth #vox": one tag per
/// word, without the `#`. Text with no `#` at all is one tag per word too.
pub fn hashtags(text: &str) -> Vec<String> {
    text.split_whitespace().map(tag_name).filter(|t| !t.is_empty()).collect()
}

/// Hot cues numbered from here up are memory cues: the unnumbered
/// cues, which mark a place on the waveform but have no pad.
pub const MEMORY_CUE: usize = 1000;

/// A saved hot cue, or a saved loop when it has an end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hotcue {
    /// From 0: hot cue 1 is number 0. Numbers from [`MEMORY_CUE`] up are
    /// memory cues.
    pub number: usize,
    pub seconds: f64,
    pub name: String,
    /// Where a saved loop ends; `seconds` is where it starts.
    pub end: Option<f64>,
    /// Colour as 0xRRGGBB, when one was set.
    pub color: Option<u32>,
}

impl Hotcue {
    pub fn is_memory(&self) -> bool {
        self.number >= MEMORY_CUE
    }
}

/// A point or stretch of a track that isn't a cue: a named section, a
/// phrase, or a point another app's Automix mixes at.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub kind: MarkerKind,
    pub seconds: f64,
    /// Where a section ends, when it has a length.
    pub end: Option<f64>,
    /// "Break 1", a phrase such as "Chorus", or a mix point such as
    /// "fadeStart".
    pub name: String,
    pub color: Option<u32>,
    /// Found by this app's analysis (a detected phrase), so analysing
    /// again replaces it; false for markers from an import.
    pub detected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerKind {
    /// A part of the track the DJ named (remix points).
    Section,
    /// A phrase from analysis (Intro, Verse, Chorus…).
    Phrase,
    /// Where Automix starts, fades or cuts (automix points).
    Automix,
}

impl MarkerKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Section => "section",
            Self::Phrase => "phrase",
            Self::Automix => "automix",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Section, Self::Phrase, Self::Automix].into_iter().find(|k| k.name() == name)
    }
}

impl Track {
    /// The length of a beat at the main tempo.
    pub fn beat_length(&self) -> f64 {
        if self.bpm > 0.0 { 60.0 / self.bpm } else { 0.5 }
    }

    /// Sets the beat grid, and the main tempo and first beat from it.
    pub fn set_grid(&mut self, grid: BeatGrid) {
        if !grid.is_empty() {
            self.bpm = grid.main_bpm(if self.duration > 0.0 { self.duration } else { f64::MAX });
            self.first_beat = grid.first_beat();
        }
        self.grid = grid;
    }

    /// The beat grid as a list of markers: the stored one, or the steady
    /// tempo from the first beat. Empty when the tempo is unknown.
    pub fn beat_grid(&self) -> BeatGrid {
        if !self.grid.is_empty() || self.bpm <= 0.0 {
            self.grid.clone()
        } else {
            BeatGrid::constant(self.bpm, self.first_beat)
        }
    }

    /// The beat number at `seconds` (0 at the first beat). The lookups below
    /// don't allocate, so the audio thread uses them.
    pub fn beat_at(&self, seconds: f64) -> f64 {
        if !self.grid.is_empty() {
            self.grid.beat_at(seconds)
        } else {
            (seconds - self.first_beat) / self.beat_length()
        }
    }

    /// When beat number `beat` falls.
    pub fn seconds_at(&self, beat: f64) -> f64 {
        if !self.grid.is_empty() { self.grid.seconds_at(beat) } else { self.first_beat + beat * self.beat_length() }
    }

    /// The tempo at `seconds`; 0 when unknown.
    pub fn bpm_at(&self, seconds: f64) -> f64 {
        if !self.grid.is_empty() { self.grid.bpm_at(seconds) } else { self.bpm }
    }

    /// The length of the beat at `seconds`.
    pub fn beat_length_at(&self, seconds: f64) -> f64 {
        match self.bpm_at(seconds) {
            b if b > 0.0 => 60.0 / b,
            _ => 0.5,
        }
    }

    /// The beat nearest `seconds`, or the one at or before it with `floor`.
    pub fn snap(&self, seconds: f64, floor: bool) -> f64 {
        let b = self.beat_at(seconds);
        self.seconds_at(if floor { (b + 1e-6).floor() } else { b.round() })
    }

    /// `seconds` on the nearest step of `beats` beats (a fraction of a beat
    /// or several), counted from the grid's first beat; with `floor` the
    /// step at or before it.
    pub fn snap_to(&self, seconds: f64, beats: f64, floor: bool) -> f64 {
        let q = self.beat_at(seconds) / beats;
        self.seconds_at(beats * if floor { (q + 1e-6).floor() } else { q.round() })
    }

    /// `seconds` moved by `beats` beats along the grid.
    pub fn beats_from(&self, seconds: f64, beats: f64) -> f64 {
        self.seconds_at(self.beat_at(seconds) + beats)
    }
}

#[cfg(test)]
mod chunk_tests {
    use super::*;

    /// The first sound waits on a small first chunk, and every frame is found where it was written.
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_song_is_published_from_a_small_first_chunk() {
        let (audio, mut writer) = Audio::writer(48_000, 400_000);
        writer.extend(&vec![[0.25; 2]; 4096]);
        assert_eq!(audio.decoded(), 4096, "the first block is out after 4096 frames");
        let frames: Vec<[f32; 2]> = (0..300_000).map(|i| [i as f32, -(i as f32)]).collect();
        let (audio, mut writer) = Audio::writer(48_000, frames.len());
        writer.extend(&frames);
        let audio = {
            drop(writer.finish());
            audio
        };
        assert!((0..frames.len()).all(|i| audio.frame(i) == frames[i]));
        assert_eq!(
            audio.decoded_chunks().map(|c| c.len()).take(6).collect::<Vec<_>>(),
            [4096, 4096, 8192, 16_384, 32_768, CHUNK]
        );
        assert_eq!(audio.frame(frames.len()), [0.0; 2]);
    }

    /// Writes `frames` at `depth`, whole.
    fn kept(frames: &[[f32; 2]], depth: Depth) -> Arc<Audio> {
        let (_, mut writer) = Audio::writer_for(44_100, frames.len(), frames.len(), depth);
        writer.extend(frames);
        writer.finish()
    }

    /// 16-bit samples come back bit for bit, in half the memory of floats; any part of the song reads the same.
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn sixteen_bit_sources_are_kept_exactly_in_half_the_memory() {
        let frames: Vec<[f32; 2]> = (0..200_000usize)
            .map(|i| [((i * 7919) % 65_536) as i16, ((i * 104_729) % 65_536) as i16].map(|s| f32::from(s) / 32_768.0))
            .collect();
        let audio = kept(&frames, Depth::Sixteen);
        assert!((0..frames.len()).all(|i| audio.frame(i) == frames[i]));
        assert!(audio.span(100, 8).is_none(), "only floats are read as slices");
        assert_eq!(audio.decoded_chunks().flatten().collect::<Vec<_>>(), frames);
        let [l, r] = audio.channels(70_000, 1000);
        assert!((0..1000).all(|j| [l[j], r[j]] == frames[70_000 + j]));
        let bytes: usize = audio.chunks.iter().filter_map(OnceLock::get).map(Stored::bytes).sum();
        assert_eq!(bytes, frames.len() * 4);
    }

    /// A lossy decoder's floats, overs past full scale among them: kept in 16 bits under each chunk's peak, so
    /// nothing clips and the rounding lies more than 96 dB under the peak (101 dB for its RMS).
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn lossy_sources_round_far_under_their_peak() {
        let frames: Vec<[f32; 2]> = (0..150_000)
            .map(|i| {
                let t = i as f32 / 44_100.0;
                let loud = if i < 70_000 { 1.3 } else { 0.01 };
                [(t * 2.0 * std::f32::consts::PI * 997.0).sin() * loud, (t * 6.1).cos() * 0.5 * loud]
            })
            .collect();
        let audio = kept(&frames, Depth::Sixteen);
        let (mut worst, mut power, mut n) = (0.0f64, 0.0f64, 0.0f64);
        for (k, chunk) in audio.decoded_chunks().enumerate() {
            let at = (0..k).map(chunk_len).sum::<usize>();
            let peak = frames[at..at + chunk.len()].iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
            for (j, f) in chunk.iter().enumerate() {
                for c in 0..2 {
                    let e = f64::from((f[c] - frames[at + j][c]).abs() / peak);
                    worst = worst.max(e);
                    power += e * e;
                    n += 1.0;
                }
            }
        }
        let (peak_db, rms_db) = (-20.0 * worst.log10(), -10.0 * (power / n).log10());
        assert!(peak_db > 96.0 && rms_db > 100.0, "{peak_db:.1} dB, {rms_db:.1} dB RMS");
        assert!((audio.frame(100)[0] - frames[100][0]).abs() < 1e-4, "overs are kept");
        assert_eq!(kept(&frames, Depth::Float).frame(100), frames[100]);
    }
}
