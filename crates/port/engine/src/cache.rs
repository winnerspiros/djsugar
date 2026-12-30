//! Keeps each file's analysis (waveform, tempo, first beat) on disk, so a track loaded again shows its waveform at once. Entries live in the user's
//! cache folder (`~/Library/Caches/DJSugar` on macOS, `%LOCALAPPDATA%\DJ Sugar` on Windows, `$XDG_CACHE_HOME/djsugar` or `~/.cache/djsugar` elsewhere,
//! or `DJSUGAR_CACHE`), named by a hash of the file's path, size and modification time, so an edited file is analysed again.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::UNIX_EPOCH;

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;

use crate::analysis::Analysis;
use crate::beats::{BeatGrid, GridMarker};
use crate::key::{Detector, Key};
use crate::loudness::Loudness;
use crate::track::{Chroma, OverviewSlice, Waveform, WaveformBin};

/// Changes whenever the analysis or this format changes, so old entries are ignored.
const MAGIC: &[u8; 8] = b"MXRSAN07";

/// Starts each stored overview, followed by the analysis's own [`MAGIC`],
/// so overviews of an older analysis are made again too.
const OVERVIEW_MAGIC: &[u8; 8] = b"ODJOVW02";

/// Slices in a stored overview: the library's mini waveforms.
pub const OVERVIEW_SLICES: usize = 256;

/// Where tests keep their cache, instead of the user's.
#[cfg(test)]
pub(crate) static TEST_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The cache folder the app was given, where the system has no place of its own for one to be worked out.
static GIVEN: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Sets the cache folder: a phone app is told its own, and has no home folder to look under.
pub fn set_dir(dir: PathBuf) {
    let _ = GIVEN.set(dir);
}

/// DJ Sugar's cache folder (`DJSUGAR_CACHE` overrides it).
pub fn cache_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(dir) = TEST_DIR.get() {
        return Some(dir.clone());
    }
    if let Some(dir) = GIVEN.get() {
        return Some(dir.clone());
    }
    if let Some(dir) = std::env::var_os("DJSUGAR_CACHE") {
        return Some(PathBuf::from(dir));
    }
    let base = crate::paths::cache_base()?;
    let name = crate::paths::app_folder_name();
    Some(base.join(name))
}

/// Where downloaded models are kept (see [`crate::separation::models_dir`]).
pub fn models_dir() -> Option<PathBuf> {
    cache_dir().map(|d| d.join("models"))
}

/// The folder of stored analyses (waveforms, tempo and key per file).
pub fn analysis_dir() -> Option<PathBuf> {
    cache_dir().map(|d| d.join("analysis"))
}

pub(crate) fn entry(path: &Path) -> Option<PathBuf> {
    entry_as(path, path)
}

/// [`entry`] of a file that was at `path`, read from `file`, where it lies now with its size and time unchanged.
fn entry_as(path: &Path, file: &Path) -> Option<PathBuf> {
    let meta = fs::metadata(file).ok()?;
    let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    // FNV-1a: stable across Rust versions, unlike the standard hasher.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let path_bytes = path.as_os_str().as_encoded_bytes();
    for b in path_bytes.iter().chain(&meta.len().to_le_bytes()).chain(&modified.to_le_bytes()) {
        h = (h ^ *b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    Some(analysis_dir()?.join(format!("{h:016x}")))
}

/// Whether `file` is the song analysed when it was at `path`: same size and time, its analysis kept.
pub fn same_file(path: &Path, file: &Path) -> bool {
    entry_as(path, file).is_some_and(|e| e.exists())
}

/// Moves the analysis and separated stems of `path` to where they belong
/// now that its tags were rewritten (which changes its size and time), so
/// neither is worked out again. `old` is what [`entry`] gave before.
pub(crate) fn tags_rewritten(path: &Path, old: Option<PathBuf>) {
    let (Some(old), Some(new)) = (old, entry(path)) else {
        return;
    };
    if old == new {
        return;
    }
    let _ = fs::rename(&old, &new);
    let stems =
        |entry: &Path| -> Option<PathBuf> { Some(entry.parent()?.parent()?.join("stems").join(entry.file_name()?)) };
    for (from, to) in [(stems(&old), stems(&new)), (overview_file(&old), overview_file(&new))] {
        if let (Some(from), Some(to)) = (from, to)
            && from.exists()
        {
            let _ = fs::rename(from, to);
        }
    }
}

/// Carries what was worked out for a song kept at `old`, moved since to `moved` (size and time unchanged), over
/// to `new`, the same song in another file (its opus in place of its AAC). Returns what was carried and what not.
pub fn carry(old: &Path, moved: &Path, new: &Path) -> Vec<String> {
    match (entry_as(old, moved), entry(new)) {
        (Some(from), Some(to)) if from != to => carry_entry(&from, &to),
        _ => Vec::new(),
    }
}

fn carry_entry(from: &Path, to: &Path) -> Vec<String> {
    let mut said = Vec::new();
    let take = |said: &mut Vec<String>, what: &str, a: Option<PathBuf>, b: Option<PathBuf>| {
        let (Some(a), Some(b)) = (a, b) else { return };
        let room = b.parent().is_some_and(|d| fs::create_dir_all(d).is_ok());
        if a.exists() && !b.exists() && room && fs::rename(&a, &b).is_ok() {
            said.push(format!("{what} carried over"));
        }
    };
    // The song map and the overview are coarse and in seconds: they hold for another decode of the same song.
    take(&mut said, "song map", Some(from.with_extension("map")), Some(to.with_extension("map")));
    take(&mut said, "overview", overview_file(from), overview_file(to));
    // Stems are sound: those of the AAC hold its cut top at 44.1 kHz, the very thing the opus replaces.
    let stems = |e: &Path| Some(e.parent()?.parent()?.join("stems").join(e.file_name()?));
    if stems(from).filter(|d| d.is_dir()).is_some_and(|d| fs::remove_dir_all(d).is_ok()) {
        said.push("stems made again from the opus, those of the AAC dropped".into());
    }
    // Beats and key are of the recording, not of the file: worked out again they took Beat This! and the CPU for
    // a song already on a deck. Both decoders take off their own lead in, so the grid holds.
    take(&mut said, "beats and key", Some(from.to_owned()), Some(to.to_owned()));
    said
}

/// `path`, or the file that took its place: a song that came as AAC has its opus fetched beside it, and the AAC is
/// let go while words for it wait their turn. The same name with another of the kept sound files' endings.
pub fn replaced(path: &Path) -> std::path::PathBuf {
    if path.exists() {
        return path.to_owned();
    }
    ["webm", "opus", "m4a", "aac", "mp4"]
        .iter()
        .map(|e| path.with_extension(e))
        .find(|p| p.is_file())
        .unwrap_or_else(|| path.to_owned())
}

/// Where the stems separated from `path` are kept.
pub(crate) fn stems_dir(path: &Path) -> Option<PathBuf> {
    let analysis = entry(path)?;
    let name = analysis.file_name()?.to_owned();
    Some(analysis.parent()?.parent()?.join("stems").join(name))
}

/// The folder of high-quality stems, a folder per track.
pub fn stems_root() -> Option<PathBuf> {
    cache_dir().map(|d| d.join("stems"))
}

/// The file whose time says when a track's stems were last used.
const LAST_USED: &str = "last-used";

/// Marks the stems in `dir` as just used, so the cache limit keeps them
/// over ones not loaded for longer.
pub(crate) fn touch_stems(dir: &Path) {
    let _ = fs::write(dir.join(LAST_USED), b"");
}

/// A track's stems folder in `root`: its size and when it was last used.
struct StemsEntry {
    path: PathBuf,
    bytes: u64,
    used: std::time::SystemTime,
}

/// The finished stems folders in `root` (not ones still being written).
fn stems_entries(root: &Path) -> Vec<StemsEntry> {
    let Ok(dirs) = fs::read_dir(root) else {
        return Vec::new();
    };
    dirs.flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| !e.file_name().to_string_lossy().contains(".work"))
        .map(|e| {
            let path = e.path();
            let (mut bytes, mut used) = (0, std::time::SystemTime::UNIX_EPOCH);
            for f in fs::read_dir(&path).into_iter().flatten().flatten() {
                if let Ok(m) = f.metadata() {
                    bytes += m.len();
                    if let Ok(t) = m.modified() {
                        used = used.max(t);
                    }
                }
            }
            StemsEntry { path, bytes, used }
        })
        .collect()
}

/// Deletes the stems used longest ago until the rest take at most
/// `limit` bytes, never the ones of `keep` (the track just separated or
/// playing). Returns how many were deleted.
pub fn trim_stems(limit: u64, keep: &[PathBuf]) -> usize {
    let Some(root) = stems_root() else { return 0 };
    let keep: Vec<PathBuf> = keep.iter().filter_map(|p| stems_dir(p)).collect();
    trim_stems_in(&root, limit, &keep)
}

/// The bytes all kept stems take.
pub fn stems_size() -> u64 {
    stems_root().map_or(0, |r| stems_entries(&r).iter().map(|e| e.bytes).sum())
}

fn trim_stems_in(root: &Path, limit: u64, keep: &[PathBuf]) -> usize {
    let mut entries = stems_entries(root);
    let mut total: u64 = entries.iter().map(|e| e.bytes).sum();
    entries.sort_by_key(|e| e.used);
    let mut deleted = 0;
    for e in entries {
        if total <= limit {
            break;
        }
        if keep.contains(&e.path) {
            continue;
        }
        if fs::remove_dir_all(&e.path).is_ok() {
            // Its stem levels go with it: they only stand for stems still kept.
            if let (Some(up), Some(name)) = (root.parent(), e.path.file_name()) {
                let _ = fs::remove_file(up.join("stem_levels").join(name));
            }
            total = total.saturating_sub(e.bytes);
            deleted += 1;
        }
    }
    deleted
}

/// Where the overview of the analysis kept at `entry` is kept: a small
/// file beside the analyses, so the library can draw a whole list of
/// mini waveforms without reading every track's full waveform.
fn overview_file(entry: &Path) -> Option<PathBuf> {
    Some(entry.parent()?.parent()?.join("overviews").join(entry.file_name()?))
}

/// The overview of `path` (see [`Waveform::overview`]), if it has been
/// analysed as the file is now. Made from the stored analysis and kept
/// the first time it is asked for, so this may take a moment once.
pub fn overview(path: &Path) -> Option<Vec<OverviewSlice>> {
    let file = overview_file(&entry(path)?)?;
    if let Some(o) = fs::read(&file).ok().and_then(|d| decode_overview(&d)) {
        return Some(o);
    }
    let o = load(path)?.waveform.overview(OVERVIEW_SLICES);
    store_overview(&file, &o);
    Some(o)
}

fn store_overview(file: &Path, o: &[OverviewSlice]) {
    if o.is_empty() {
        return;
    }
    let mut data = Vec::with_capacity(16 + o.len() * 4);
    data.extend_from_slice(OVERVIEW_MAGIC);
    data.extend_from_slice(MAGIC);
    data.extend(o.iter().flatten());
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(file.parent().unwrap())?;
        replace(file, &data, |d| decode_overview(d).is_some())
    };
    if let Err(e) = write() {
        crate::note(&format!("could not keep overview {}: {e}", file.display()));
    }
}

/// Writes `data` aside and renames it over `file`, so a reader never sees half of it. Where
/// the rename fails because the file is in use (Windows, or a scanner holding it) and what's
/// there already passes `valid`, another writer stored the same thing first and that stands.
pub(crate) fn replace(file: &Path, data: &[u8], valid: impl Fn(&[u8]) -> bool) -> std::io::Result<()> {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = file.with_extension(format!("tmp{}-{n}", std::process::id()));
    fs::write(&tmp, data)?;
    let moved = fs::rename(&tmp, file);
    if moved.is_err() {
        let _ = fs::remove_file(&tmp);
        if fs::read(file).is_ok_and(|d| valid(&d)) {
            return Ok(());
        }
    }
    moved
}

fn decode_overview(data: &[u8]) -> Option<Vec<OverviewSlice>> {
    let rest = data.strip_prefix(OVERVIEW_MAGIC)?.strip_prefix(MAGIC)?;
    let (slices, tail) = rest.as_chunks::<4>();
    (tail.is_empty() && !slices.is_empty()).then(|| slices.to_vec())
}

/// The stored analysis of `path`, if it has one for the file as it is now.
pub fn load(path: &Path) -> Option<Analysis> {
    let file = fs::File::open(entry(path)?).ok()?;
    let mut data = Vec::new();
    ZlibDecoder::new(file).read_to_end(&mut data).ok()?;
    decode(&data)
}

/// The stored analysis of `path` without its waveform, and the seconds its waveform covers: only the front of the
/// entry is inflated, so a load has the grid, key and loudness in well under a millisecond.
pub fn head(path: &Path) -> Option<(Analysis, f64)> {
    let mut z = ZlibDecoder::new(fs::File::open(entry(path)?).ok()?);
    // Magic, tempo, first beat, bins a second, key, loudness twice, then the count of grid markers.
    let mut data = vec![0; 8 * 8];
    z.read_exact(&mut data).ok()?;
    let markers = u64::from_le_bytes(data[56..].try_into().ok()?);
    // Each marker's two numbers, then the grid's flags and the waveform's length.
    let more = usize::try_from(markers).ok()?.checked_mul(16)?.checked_add(16).filter(|&n| n < 1 << 24)?;
    data.resize(data.len() + more, 0);
    z.read_exact(&mut data[64..]).ok()?;
    decode_part(&data, false)
}

/// Stores `analysis` of `path`. Failures are ignored: the cache only saves time.
pub fn store(path: &Path, analysis: &Analysis) {
    let Some(entry) = entry(path) else { return };
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(entry.parent().unwrap())?;
        // Write aside and rename, so a reader never sees half an entry.
        let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
        z.write_all(&encode(analysis))?;
        replace(&entry, &z.finish()?, |d| {
            let mut out = Vec::new();
            ZlibDecoder::new(d).read_to_end(&mut out).is_ok() && decode(&out).is_some()
        })
    };
    if let Err(e) = write() {
        crate::note(&format!("could not cache analysis of {}: {e}", path.display()));
        return;
    }
    // A kept overview no longer matches the new analysis: the next ask makes it again.
    if let Some(file) = overview_file(&entry) {
        let _ = fs::remove_file(file);
    }
}

fn encode(a: &Analysis) -> Vec<u8> {
    let finest = a.waveform.levels.first().map_or(&[][..], |l| &l[..]);
    let mut out = Vec::with_capacity(40 + finest.len() * 8);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&a.bpm.to_le_bytes());
    out.extend_from_slice(&a.first_beat.to_le_bytes());
    out.extend_from_slice(&a.waveform.bins_per_second.to_le_bytes());
    // The key's index (0xff for none), and above it the detector's number;
    // entries from before there was a choice of detector say u64::MAX.
    let key = a.key.map_or(0xff, |k| k.index() as u64) | (a.key_detector.id() as u64) << 8;
    out.extend_from_slice(&key.to_le_bytes());
    let (lufs, peak) = a.loudness.map_or((f64::NAN, f64::NAN), |l| (l.lufs as f64, l.peak as f64));
    out.extend_from_slice(&lufs.to_le_bytes());
    out.extend_from_slice(&peak.to_le_bytes());
    let markers = a.grid.markers();
    out.extend_from_slice(&(markers.len() as u64).to_le_bytes());
    for m in markers {
        out.extend_from_slice(&m.seconds.to_le_bytes());
        out.extend_from_slice(&m.bpm.to_le_bytes());
    }
    // Grid flags: unsure, then from Beat This!.
    let flags = u64::from(a.grid_unsure) | u64::from(a.neural_beats) << 1;
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&(finest.len() as u64).to_le_bytes());
    for b in finest {
        out.extend_from_slice(b);
    }
    // The chroma comes last, so entries from before it was kept still load
    // (without one).
    let chroma = &a.waveform.chroma;
    out.extend_from_slice(&chroma.per_second.to_le_bytes());
    out.extend_from_slice(&(chroma.steps.len() as u64).to_le_bytes());
    for s in &chroma.steps {
        out.extend_from_slice(s);
    }
    // Then the heard bars' first beats, so entries from before them still load (with bars of four).
    let bars = a.grid.bar_beats();
    out.extend_from_slice(&(bars.len() as u64).to_le_bytes());
    for b in bars {
        out.extend_from_slice(&b.to_le_bytes());
    }
    // Then how well the beats fit the grid, so entries from before it still load (with it unknown).
    out.extend_from_slice(&f64::from(a.grid_fit).to_le_bytes());
    out
}

fn decode(data: &[u8]) -> Option<Analysis> {
    decode_part(data, true).map(|(a, _)| a)
}

/// The analysis in `data`, with its waveform when `waveform` (else `data` need only reach the waveform's length), and
/// the seconds the waveform covers.
fn decode_part(data: &[u8], waveform: bool) -> Option<(Analysis, f64)> {
    let (magic, rest) = data.split_first_chunk::<8>()?;
    if magic != MAGIC {
        return None;
    }
    let mut rest = rest;
    let mut num = || -> Option<[u8; 8]> {
        let (n, r) = rest.split_first_chunk::<8>()?;
        rest = r;
        Some(*n)
    };
    let bpm = f64::from_le_bytes(num()?);
    let first_beat = f64::from_le_bytes(num()?);
    let bins_per_second = f64::from_le_bytes(num()?);
    let (key, key_detector) = match u64::from_le_bytes(num()?) {
        u64::MAX => (None, Detector::Standard),
        v => (Key::from_index((v & 0xff) as u8), Detector::from_id((v >> 8) as u8)?),
    };
    let lufs = f64::from_le_bytes(num()?);
    let peak = f64::from_le_bytes(num()?);
    let loudness = (lufs.is_finite() && peak.is_finite()).then_some(Loudness { lufs: lufs as f32, peak: peak as f32 });
    let markers = u64::from_le_bytes(num()?) as usize;
    let mut grid = Vec::with_capacity(markers.min(4096));
    for _ in 0..markers {
        grid.push(GridMarker { seconds: f64::from_le_bytes(num()?), bpm: f64::from_le_bytes(num()?) });
    }
    let flags = u64::from_le_bytes(num()?);
    let len = u64::from_le_bytes(num()?) as usize;
    let seconds = if bins_per_second > 0.0 { len as f64 / bins_per_second } else { 0.0 };
    let (mut bars, mut grid_fit) = (Vec::new(), f32::NAN);
    let waveform = if waveform {
        let bytes = len.checked_mul(8).filter(|&b| b > 0 && b <= rest.len())?;
        let (bins, after) = rest.split_at(bytes);
        let finest: Vec<WaveformBin> = bins.as_chunks::<8>().0.to_vec();
        let mut waveform = Waveform::from_finest(bins_per_second, finest);
        waveform.chroma = decode_chroma(after).unwrap_or_default();
        (bars, grid_fit) = decode_bars(after);
        waveform
    } else {
        Waveform { bins_per_second, ..Waveform::default() }
    };
    let analysis = Analysis {
        waveform,
        key,
        key_detector,
        bpm,
        first_beat,
        grid: BeatGrid::new(grid).with_bars(bars),
        grid_unsure: flags & 1 != 0,
        grid_fit,
        neural_beats: flags & 2 != 0,
        loudness,
    };
    Some((analysis, seconds))
}

/// The chroma stored after the waveform; None for entries from before.
fn decode_chroma(data: &[u8]) -> Option<Chroma> {
    let (rate, rest) = data.split_first_chunk::<8>()?;
    let (len, rest) = rest.split_first_chunk::<8>()?;
    let len = u64::from_le_bytes(*len) as usize;
    let (steps, _) = rest.get(..len.checked_mul(12)?)?.as_chunks::<12>();
    Some(Chroma { per_second: f64::from_le_bytes(*rate), steps: steps.to_vec() })
}

/// The heard bars after the chroma, none in entries from before they were kept; then how well the beats fit
/// the grid, NaN in entries from before that was kept.
fn decode_bars(data: &[u8]) -> (Vec<f64>, f32) {
    let after = || -> Option<(Vec<f64>, &[u8])> {
        let (_, rest) = data.split_first_chunk::<8>()?;
        let (len, rest) = rest.split_first_chunk::<8>()?;
        let rest = rest.get(u64::from_le_bytes(*len) as usize * 12..)?;
        let (n, rest) = rest.split_first_chunk::<8>()?;
        let n = u64::from_le_bytes(*n) as usize;
        let bytes = n.checked_mul(8)?;
        let (bars, _) = rest.get(..bytes)?.as_chunks::<8>();
        Some((bars.iter().map(|b| f64::from_le_bytes(*b)).collect(), rest.get(bytes..)?))
    };
    let Some((bars, rest)) = after() else { return (Vec::new(), f32::NAN) };
    let fit = rest.first_chunk::<8>().map_or(f32::NAN, |f| f64::from_le_bytes(*f) as f32);
    (bars, fit)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_stems_used_longest_ago_go_first() {
        let root = std::env::temp_dir().join(format!("djsugar-stems-trim-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        for (i, name) in ["a", "b", "c", "d.work1"].iter().enumerate() {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("drums.flac"), vec![0u8; 1000]).unwrap();
            let f = fs::File::options().write(true).open(dir.join("drums.flac")).unwrap();
            // a is the oldest, c the newest.
            f.set_modified(old + std::time::Duration::from_secs(60 * i as u64)).unwrap();
        }
        // "a" is kept (playing), so "b" goes, then "c" isn't needed.
        let deleted = trim_stems_in(&root, 2000, &[root.join("a")]);
        assert_eq!(deleted, 1);
        assert!(root.join("a").exists() && root.join("c").exists());
        assert!(!root.join("b").exists());
        // Folders still being written are never counted or deleted.
        assert!(root.join("d.work1").exists());
        // Touching "a" makes it the newest: now "c" goes first.
        touch_stems(&root.join("a"));
        assert_eq!(trim_stems_in(&root, 1500, &[]), 1);
        assert!(root.join("a").exists() && !root.join("c").exists());
        let _ = fs::remove_dir_all(&root);
    }

    use super::*;
    use crate::analysis::analyse;
    use crate::synth;

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn round_trips_and_notices_changed_files() {
        let dir = std::env::temp_dir().join(format!("djsugar-cache-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let track = dir.join("track.wav");
        fs::write(&track, b"first version").unwrap();
        let mut a = analyse(&synth::render_with(124.0, 0.2, 20.0, 1), None);

        let data = encode(&a);
        let b = decode(&data).unwrap();
        assert_eq!((b.bpm, b.first_beat, b.key), (a.bpm, a.first_beat, a.key));
        assert!(a.loudness.is_some());
        assert_eq!(b.loudness, a.loudness);
        assert_eq!(b.waveform.levels, a.waveform.levels);
        assert_eq!(b.grid, a.grid);
        assert!(!a.waveform.chroma.steps.is_empty());
        assert_eq!(b.waveform.chroma, a.waveform.chroma);
        // Cut short inside the waveform: nothing; without the chroma (an
        // entry from before it and the bars were kept): the rest, without one.
        let chroma_bytes = 16 + 12 * a.waveform.chroma.steps.len() + 8 + 8 * a.grid.bar_beats().len() + 8;
        assert!(decode(&data[..data.len() - chroma_bytes - 3]).is_none());
        let old = decode(&data[..data.len() - chroma_bytes]).unwrap();
        assert_eq!(old.waveform.levels, a.waveform.levels);
        assert!(old.waveform.chroma.steps.is_empty());

        // Which detector found the key, and keys from before there was a choice.
        a.key_detector = Detector::Neural;
        let b = decode(&encode(&a)).unwrap();
        assert_eq!((b.key, b.key_detector), (a.key, Detector::Neural));
        let mut old = encode(&a);
        old[32..40].copy_from_slice(&u64::MAX.to_le_bytes());
        let b = decode(&old).unwrap();
        assert_eq!((b.key, b.key_detector), (None, Detector::Standard));

        // Its overview: peaks and RMS across the track, kept small.
        let o = a.waveform.overview(OVERVIEW_SLICES);
        assert_eq!(o.len(), OVERVIEW_SLICES);
        assert!(o.iter().all(|[peak, rms, mid, high]| rms <= peak && *mid as u16 + *high as u16 <= 256));
        let mut kept = OVERVIEW_MAGIC.to_vec();
        kept.extend_from_slice(MAGIC);
        kept.extend(o.iter().flatten());
        assert_eq!(decode_overview(&kept).unwrap(), o);
        assert!(decode_overview(&kept[..kept.len() - 1]).is_none());
        assert!(Waveform::default().overview(8).is_empty());

        let first = entry(&track).unwrap();
        // Moved aside with its size and time, a file is still known by where it was.
        let moved = dir.join("track.wav.old");
        fs::rename(&track, &moved).unwrap();
        assert_eq!(entry_as(&track, &moved), Some(first.clone()));
        fs::rename(&moved, &track).unwrap();
        fs::write(&track, b"second, longer version").unwrap();
        assert_ne!(entry(&track).unwrap(), first);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_opus_in_place_of_its_aac_keeps_its_map_overview_grid_and_key_and_makes_stems_again() {
        let root = std::env::temp_dir().join(format!("djsugar-carry-{}", std::process::id()));
        let (from, to) = (root.join("analysis/aaaa"), root.join("analysis/bbbb"));
        fs::create_dir_all(root.join("analysis")).unwrap();
        fs::create_dir_all(root.join("overviews")).unwrap();
        fs::create_dir_all(root.join("stems/aaaa")).unwrap();
        fs::write(&from, b"grid").unwrap();
        fs::write(from.with_extension("map"), b"map").unwrap();
        fs::write(root.join("overviews/aaaa"), b"ov").unwrap();
        fs::write(root.join("stems/aaaa/drums.flac"), b"d").unwrap();
        let said = carry_entry(&from, &to);
        let read = |p: PathBuf| fs::read(p).unwrap_or_default();
        let got = (read(to.with_extension("map")), read(root.join("overviews/bbbb")));
        let stems_gone = !root.join("stems/aaaa").exists() && !root.join("stems/bbbb").exists();
        let grid = read(to.clone());
        fs::remove_dir_all(&root).unwrap();
        assert_eq!(got, (b"map".to_vec(), b"ov".to_vec()));
        assert!(stems_gone);
        assert_eq!(grid, b"grid".to_vec(), "beats and key of the same recording are carried");
        assert_eq!(said.len(), 4, "{said:?}");
    }
}
