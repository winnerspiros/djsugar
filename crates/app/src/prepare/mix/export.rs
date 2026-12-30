//! Renders a mix to a file in the background: loudness measured in a first pass, then brought to the target
//! through the engine's true-peak limiter, dithered, written beside a cue sheet and a plain track list.
//! A half-made file never shows: it is written under a hidden name and renamed when whole.

use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use djsugar_engine::dsp::Limiter;
use djsugar_engine::loudness::LoudnessMeter;

use super::check::{Songs, clip_bars};
use super::render::{BLOCK, Renderer};
use super::{Clip, Mix};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Wav16,
    Wav24,
    WavFloat,
    Flac16,
    Flac24,
    /// Ogg Opus at 160 kbit/s, rendered at 48 kHz: small enough to send.
    Opus,
}

/// The lossless formats; [`Format::Opus`] is offered beside them to share.
pub const FORMATS: [Format; 5] = [Format::Wav16, Format::Wav24, Format::WavFloat, Format::Flac16, Format::Flac24];
/// The rate Opus is made at.
const OPUS_RATE: u32 = 48_000;

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Wav16 => "WAV 16 bit",
            Format::Wav24 => "WAV 24 bit",
            Format::WavFloat => "WAV 32 bit float",
            Format::Flac16 => "FLAC 16 bit",
            Format::Flac24 => "FLAC 24 bit",
            Format::Opus => "Opus",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Flac16 | Format::Flac24 => "flac",
            Format::Opus => "opus",
            _ => "wav",
        }
    }

    /// 0 for float.
    pub fn bits(self) -> u16 {
        match self {
            Format::Wav16 | Format::Flac16 => 16,
            Format::Wav24 | Format::Flac24 => 24,
            Format::WavFloat | Format::Opus => 0,
        }
    }
}

/// What happens when the file is there already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exists {
    /// "Name (2)", "Name (3)" and so on.
    Number,
    Replace,
    Stop,
}

/// What to export.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Whole,
    /// From bar to bar.
    Range(f64, f64),
    /// Each lane as its own file, for other programs.
    Lanes,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub format: Format,
    /// None for the mix's own rate.
    pub rate: Option<u32>,
    /// Integrated loudness to bring the mix to; None leaves the level as mixed.
    pub lufs: Option<f32>,
    /// The true-peak limiter; off lets peaks pass (and a fixed-point file clip).
    pub limiter: bool,
    /// The limiter's ceiling in dBTP.
    pub ceiling_db: f32,
    pub part: Part,
    pub dir: PathBuf,
    /// `{name}`, `{date}`, `{lane}` are filled in.
    pub pattern: String,
    pub exists: Exists,
    pub artist: String,
    /// The first song's picture as the cover.
    pub cover: bool,
    /// A cue sheet and a text track list beside the file.
    pub track_list: bool,
}

/// About -14 LUFS: what streaming and sharing play at.
pub const SHARE_LUFS: f32 = -14.0;
/// Louder, for a club's system.
pub const CLUB_LUFS: f32 = -9.0;

impl Options {
    pub fn new(dir: PathBuf) -> Self {
        Options {
            format: Format::Flac24,
            rate: None,
            lufs: Some(SHARE_LUFS),
            limiter: true,
            ceiling_db: -1.0,
            part: Part::Whole,
            dir,
            pattern: "{name}".into(),
            exists: Exists::Number,
            artist: kept_artist().unwrap_or_else(|| "mixed with DJ Sugar".into()),
            cover: true,
            track_list: true,
        }
    }
}

/// `Music/DJ Sugar`, or the folder chosen last time.
pub fn default_dir() -> PathBuf {
    let kept = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("mix-export-dir.txt")).ok());
    kept.map(|k| PathBuf::from(k.trim())).filter(|p| p.is_dir()).unwrap_or_else(|| {
        djsugar_engine::scan::default_music_dir().unwrap_or_else(std::env::temp_dir).join("DJ Sugar")
    })
}

fn kept_artist() -> Option<String> {
    let d = crate::store::dir()?;
    let a = std::fs::read_to_string(d.join("mix-export-artist.txt")).ok()?;
    Some(a.trim().to_string()).filter(|a| !a.is_empty())
}

/// Keeps the artist typed last for the next export.
pub fn remember_artist(name: &str) {
    if let Some(d) = crate::store::dir().filter(|_| !cfg!(test)) {
        let _ = std::fs::write(d.join("mix-export-artist.txt"), name.trim().as_bytes());
    }
}

/// Keeps the folder chosen for the next export.
pub fn remember_dir(dir: &Path) {
    if let Some(d) = crate::store::dir() {
        let _ = std::fs::write(d.join("mix-export-dir.txt"), dir.to_string_lossy().as_bytes());
    }
}

/// The file's name from the pattern, without characters file systems refuse.
pub fn file_name(pattern: &str, mix: &str, lane: &str, date: &str) -> String {
    let s = pattern.replace("{name}", mix).replace("{date}", date).replace("{lane}", lane);
    let s: String = s.chars().map(|c| if "/\\:*?\"<>|".contains(c) || c.is_control() { '_' } else { c }).collect();
    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() { "mix".into() } else { s }
}

/// Where the file goes, by what to do when it is there; None to stop.
pub fn place(dir: &Path, name: &str, ext: &str, exists: Exists) -> Option<PathBuf> {
    let first = dir.join(format!("{name}.{ext}"));
    match exists {
        _ if !first.exists() => Some(first),
        Exists::Replace => Some(first),
        Exists::Stop => None,
        Exists::Number => (2..10_000).map(|n| dir.join(format!("{name} ({n}).{ext}"))).find(|p| !p.exists()),
    }
}

/// A job running in the background: poll `done` (0 to 1000) each frame, `result` once it is there.
#[derive(Debug, Default)]
pub struct Job {
    pub done: AtomicU32,
    pub cancel: AtomicBool,
    pub result: Mutex<Option<Result<Vec<PathBuf>, String>>>,
    /// Told each time `result` is set, for whoever blocks on it rather than polling.
    finished: std::sync::Condvar,
}

impl Job {
    pub fn progress(&self) -> f32 {
        self.done.load(Ordering::Relaxed) as f32 / 1000.0
    }

    pub fn take(&self) -> Option<Result<Vec<PathBuf>, String>> {
        self.result.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
    }

    fn finish(&self, r: Result<Vec<PathBuf>, String>) {
        *self.result.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(r);
        self.finished.notify_all();
    }

    /// Blocks until the result is in, up to `most`: whether it is. The result is left for `take`.
    pub fn wait(&self, most: std::time::Duration) -> bool {
        let r = self.result.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (r, _) = self
            .finished
            .wait_timeout_while(r, most, |r| r.is_none())
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        r.is_some()
    }
}

/// Starts exporting `mix` on a low-priority thread paced to the phone's heat.
pub fn start(mix: Mix, songs: Arc<dyn Songs + Send + Sync>, options: Options) -> Arc<Job> {
    let job = Arc::new(Job::default());
    let j = job.clone();
    let spawned = std::thread::Builder::new().name("mix-export".into()).spawn(move || {
        djsugar_engine::background::lower_priority();
        let r = export(&mix, songs.as_ref(), &options, &j);
        match &r {
            Ok(p) => crate::log::note(&format!(
                "mix export wrote {}",
                p.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
            )),
            Err(e) => crate::log::note(&format!("mix export stopped: {e}")),
        }
        j.finish(r);
    });
    if let Err(e) = spawned {
        job.finish(Err(e.to_string()));
    }
    job
}

/// What a render measured.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Measured {
    pub frames: u64,
    pub lufs_before: f32,
    pub gain_db: f32,
    /// The highest sample written, linear.
    pub peak: f32,
}

/// Exports as `options` say; the files made.
pub fn export(mix: &Mix, songs: &dyn Songs, options: &Options, job: &Job) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(&options.dir)
        .map_err(|e| format!("cannot make the folder {}: {e}", options.dir.display()))?;
    let mut mix = mix.clone();
    mix.rate = options.rate.unwrap_or(mix.rate);
    let date = today();
    let parts: Vec<(Option<usize>, String)> = match options.part {
        Part::Lanes => mix.lanes.iter().enumerate().map(|(i, l)| (Some(i), l.name.clone())).collect(),
        _ => vec![(None, String::new())],
    };
    let mut made = Vec::new();
    for (k, (solo, lane)) in parts.iter().enumerate() {
        let name = file_name(&options.pattern, &mix.name, lane, &date);
        let name =
            if solo.is_some() && !options.pattern.contains("{lane}") { format!("{name} - {lane}") } else { name };
        let ext = options.format.extension();
        let path =
            place(&options.dir, &name, ext, options.exists).ok_or_else(|| format!("{name}.{ext} is there already"))?;
        let span = (k as u32 * 1000 / parts.len() as u32, (k as u32 + 1) * 1000 / parts.len() as u32);
        let m = write_one(&mix, songs, options, *solo, &path, job, span)?;
        if solo.is_none() {
            finish_file(&mix, songs, options, &path, m.frames)?;
        }
        made.push(path);
    }
    if !options.dir.ends_with(PREVIEW_DIR) {
        remember_dir(&options.dir);
    }
    Ok(made)
}

fn today() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (y, m, d) = civil((secs / 86_400) as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Year, month and day of a count of days since 1970, by the proleptic Gregorian calendar.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Renders the range into `path` (two passes over a raw file kept beside it), the raw and part files gone after.
pub fn write_one(
    mix: &Mix,
    songs: &dyn Songs,
    options: &Options,
    solo: Option<usize>,
    path: &Path,
    job: &Job,
    span: (u32, u32),
) -> Result<Measured, String> {
    let hidden = |ext: &str| {
        let n = path.file_name().unwrap_or_default().to_string_lossy();
        path.with_file_name(format!(".{n}.{ext}"))
    };
    let (raw_path, part_path) = (hidden("raw"), hidden("part"));
    let r = two_passes(mix, songs, options, solo, &raw_path, &part_path, job, span);
    let _ = std::fs::remove_file(&raw_path);
    match r {
        Ok(m) => {
            std::fs::rename(&part_path, path).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(m)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part_path);
            Err(e)
        }
    }
}

#[allow(clippy::too_many_arguments, reason = "one internal step of the export, its parts named at the call")]
fn two_passes(
    mix: &Mix,
    songs: &dyn Songs,
    options: &Options,
    solo: Option<usize>,
    raw_path: &Path,
    part_path: &Path,
    job: &Job,
    span: (u32, u32),
) -> Result<Measured, String> {
    let io = |e: io::Error| format!("cannot write the export (is the disk full?): {e}");
    let (from, to) = match options.part {
        Part::Range(a, b) => (a, Some(b)),
        _ => (0.0, None),
    };
    if !(8_000..=384_000).contains(&mix.rate) {
        return Err(format!("the mix's rate of {} frames a second cannot be exported", mix.rate));
    }
    let at_48k;
    let mix = if options.format == Format::Opus && mix.rate != OPUS_RATE {
        at_48k = Mix { rate: OPUS_RATE, ..mix.clone() };
        &at_48k
    } else {
        mix
    };
    let mut r = Renderer::new(mix, songs, from, solo);
    let stop = to.map_or(r.end, |b| mix.frame(b).min(r.end));
    let start = r.frame();
    let seconds = (stop - start) as f64 / f64::from(mix.rate);
    if seconds > super::render::MAX_SECONDS {
        return Err(format!(
            "the mix would last {:.1} hours, longer than the {:.0} an export may; check its tempo and clips",
            seconds / 3600.0,
            super::render::MAX_SECONDS / 3600.0
        ));
    }
    let total = (stop - start).max(1) as f64;
    let mut meter = LoudnessMeter::new(f64::from(mix.rate));
    let mut raw = BufWriter::new(std::fs::File::create(raw_path).map_err(io)?);
    let mut buf = vec![[0f32; 2]; BLOCK];
    let mut pace = djsugar_engine::background::Pace::new("mix export");
    let mut frames = 0u64;
    let half = |x: f64| span.0 + ((span.1 - span.0) as f64 * x * 0.5) as u32;
    while r.frame() < stop {
        let n = ((stop - r.frame()) as usize).min(BLOCK);
        r.next(&mut buf[..n]);
        for f in &buf[..n] {
            meter.push(*f);
            raw.write_all(&f[0].to_le_bytes()).map_err(io)?;
            raw.write_all(&f[1].to_le_bytes()).map_err(io)?;
        }
        frames += n as u64;
        if frames.is_multiple_of(BLOCK as u64 * 64) {
            job.done.store(half((r.frame() - start) as f64 / total), Ordering::Relaxed);
            if !pace.between(false, || !job.cancel.load(Ordering::Relaxed)) {
                return Err("cancelled".into());
            }
        }
    }
    for p in &r.problems {
        crate::log::note(&format!("mix export: {p}"));
    }
    raw.flush().map_err(io)?;
    drop(raw);
    let lufs_before = meter.finish().map_or(-70.0, |l| l.lufs);
    let gain_db = match options.lufs {
        Some(t) if lufs_before > -70.0 => (t - lufs_before).clamp(-30.0, 30.0),
        _ => 0.0,
    };
    let mut out = Writer::create(part_path, options.format, mix.rate).map_err(io)?;
    let mut limiter = options.limiter.then(|| Limiter::new(f64::from(mix.rate), 10f32.powf(options.ceiling_db / 20.0)));
    let delay = limiter.as_ref().map_or(0, Limiter::latency);
    let mut input = std::io::BufReader::new(std::fs::File::open(raw_path).map_err(io)?);
    let g = 10f32.powf(gain_db / 20.0);
    let mut dither = Dither::new(options.format.bits(), mix.seed);
    let (mut read, mut written, mut peak, mut to_skip) = (0u64, 0u64, 0f32, delay);
    let mut bytes = vec![0u8; BLOCK * 8];
    let mut block: Vec<f32> = Vec::with_capacity(BLOCK * 2);
    while written < frames {
        let n = ((frames - read) as usize).min(BLOCK);
        block.clear();
        if n > 0 {
            input.read_exact(&mut bytes[..n * 8]).map_err(io)?;
            read += n as u64;
        }
        let feed = if n > 0 { n } else { BLOCK };
        for i in 0..feed {
            let x = if n > 0 {
                let f =
                    |k: usize| f32::from_le_bytes(bytes[i * 8 + k * 4..i * 8 + k * 4 + 4].try_into().unwrap_or([0; 4]));
                [f(0) * g, f(1) * g]
            } else {
                [0.0; 2]
            };
            let y = match &mut limiter {
                Some(l) => l.process(x),
                None => x,
            };
            block.extend_from_slice(&y);
        }
        // The limiter's look-ahead comes first: dropped, so the file starts where the mix does.
        let skip = to_skip.min(feed);
        to_skip -= skip;
        let keep = ((frames - written) as usize).min(feed - skip);
        let slice = &mut block[skip * 2..(skip + keep) * 2];
        for s in slice.iter() {
            peak = peak.max(s.abs());
        }
        dither.apply(slice);
        out.write(slice).map_err(io)?;
        written += keep as u64;
        job.done.store(half(1.0 + written as f64 / frames.max(1) as f64), Ordering::Relaxed);
        if job.cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
    }
    out.finish().map_err(io)?;
    Ok(Measured { frames, lufs_before, gain_db, peak })
}

/// Triangular dither of one step of the file's bits, the same for the same seed.
struct Dither {
    step: f32,
    seed: u32,
}

impl Dither {
    fn new(bits: u16, seed: u64) -> Self {
        let step = if bits == 0 { 0.0 } else { 1.0 / ((1u32 << (bits - 1)) - 1) as f32 };
        Dither { step, seed: (seed as u32) | 1 }
    }

    fn next(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32
    }

    fn apply(&mut self, s: &mut [f32]) {
        if self.step == 0.0 {
            return;
        }
        for x in s {
            *x += (self.next() - self.next()) * self.step;
        }
    }
}

enum Writer {
    Wav { out: BufWriter<std::fs::File>, bits: u16, bytes: u64 },
    Flac(djsugar_engine::FlacFile),
    Opus(Box<sugar_opus::OggOpusWriter<BufWriter<std::fs::File>>>, [Vec<f32>; 2]),
}

impl Writer {
    fn create(path: &Path, format: Format, rate: u32) -> io::Result<Self> {
        let bits = format.bits();
        if format == Format::Opus {
            let out = BufWriter::new(std::fs::File::create(path)?);
            return Ok(Writer::Opus(Box::new(sugar_opus::OggOpusWriter::new(out, rate, 160_000)?), Default::default()));
        }
        if format.extension() == "flac" {
            return Ok(Writer::Flac(djsugar_engine::FlacFile::create(path, rate, bits)?));
        }
        let mut out = BufWriter::new(std::fs::File::create(path)?);
        let (tag, width): (u16, u16) = if bits == 0 { (3, 32) } else { (1, bits) };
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
        Ok(Writer::Wav { out, bits, bytes: 0 })
    }

    fn write(&mut self, s: &[f32]) -> io::Result<()> {
        match self {
            Writer::Flac(f) => f.write(s),
            Writer::Opus(w, [l, r]) => {
                l.clear();
                r.clear();
                for x in s.as_chunks::<2>().0 {
                    l.push(x[0]);
                    r.push(x[1]);
                }
                w.push(l, r)
            }
            Writer::Wav { out, bits, bytes } => {
                for &x in s {
                    if *bits == 0 {
                        out.write_all(&x.to_le_bytes())?;
                        *bytes += 4;
                    } else {
                        let full = ((1i32 << (*bits - 1)) - 1) as f32;
                        let v = (x.clamp(-1.0, 1.0) * full).round() as i32;
                        let w = usize::from(*bits / 8);
                        out.write_all(&v.to_le_bytes()[..w])?;
                        *bytes += w as u64;
                    }
                }
                Ok(())
            }
        }
    }

    fn finish(self) -> io::Result<()> {
        match self {
            Writer::Flac(f) => f.finish(),
            Writer::Opus(w, _) => w.finish()?.flush(),
            Writer::Wav { mut out, bytes, .. } => {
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

/// One line of the track list: when a song first sounds in the export.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub seconds: f64,
    pub artist: String,
    pub title: String,
}

/// The songs in the order they come in, each once, timed from the start of the export.
pub fn track_list(mix: &Mix, songs: &dyn Songs, from_bar: f64) -> Vec<Entry> {
    let mut clips: Vec<_> = mix
        .lanes
        .iter()
        .filter(|l| !l.mute)
        .flat_map(|l| &l.clips)
        .filter_map(|c| if let Clip::Song(s) = c { Some(s) } else { None })
        .filter(|s| s.at + clip_bars(mix, s, songs.map(&s.path).as_deref()) > from_bar)
        .collect();
    clips.sort_by(|a, b| a.at.total_cmp(&b.at));
    let mut out: Vec<Entry> = Vec::new();
    for c in clips {
        if out.iter().any(|e| e.artist == c.artist && e.title == c.title) {
            continue;
        }
        let seconds = (mix.seconds(c.at.max(from_bar)) - mix.seconds(from_bar)).max(0.0);
        out.push(Entry { seconds, artist: c.artist.clone(), title: c.title.clone() });
    }
    out
}

fn mmss(s: f64) -> String {
    let t = s.max(0.0).round() as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}

/// A cue sheet: minutes, seconds and frames of 1/75 s; `kind` is the file's (`WAVE`, `FLAC`, `OPUS`).
pub fn cue_sheet(file: &str, title: &str, performer: &str, list: &[Entry], kind: &str) -> String {
    let q = |s: &str| s.replace('"', "'");
    let mut s = format!("PERFORMER \"{}\"\nTITLE \"{}\"\nFILE \"{}\" {}\n", q(performer), q(title), q(file), kind);
    for (i, e) in list.iter().enumerate() {
        let f = (e.seconds * 75.0).round() as u64;
        s += &format!(
            "  TRACK {:02} AUDIO\n    TITLE \"{}\"\n    PERFORMER \"{}\"\n    INDEX 01 {:02}:{:02}:{:02}\n",
            i + 1,
            q(&e.title),
            q(&e.artist),
            f / 75 / 60,
            f / 75 % 60,
            f % 75
        );
    }
    s
}

/// The mix's songs as a set in M3U8, in the order they first sound, each with its seconds in the mix.
pub fn m3u8(mix: &Mix, songs: &dyn Songs) -> String {
    let mut set = crate::prepare::set::Set::new(&mix.name);
    let mut seconds: Vec<(String, f64)> = Vec::new();
    let list = track_list(mix, songs, 0.0);
    for e in &list {
        let clip = mix.lanes.iter().flat_map(|l| &l.clips).find_map(|c| match c {
            Clip::Song(s) if s.artist == e.artist && s.title == e.title => Some(s),
            _ => None,
        });
        if let Some(c) = clip {
            set.songs.push(crate::prepare::set::Song::new(&c.path, &c.artist, &c.title));
            let bars = clip_bars(mix, c, songs.map(&c.path).as_deref());
            seconds.push((c.path.clone(), mix.seconds(c.at + bars) - mix.seconds(c.at)));
        }
    }
    crate::prepare::set::to_m3u8(&set, |s| seconds.iter().find(|x| x.0 == s.path).map_or(0.0, |x| x.1))
}

pub fn text_list(list: &[Entry]) -> String {
    list.iter().map(|e| format!("{} {} - {}\n", mmss(e.seconds), e.artist, e.title)).collect()
}

/// Tags, cover, cue sheet and track list for a finished whole or range export.
fn finish_file(mix: &Mix, songs: &dyn Songs, options: &Options, path: &Path, frames: u64) -> Result<(), String> {
    let from = if let Part::Range(a, _) = options.part { a } else { 0.0 };
    let list = track_list(mix, songs, from);
    let fields = djsugar_engine::tags::TagFields {
        title: mix.name.clone(),
        artist: options.artist.clone(),
        album: mix.name.clone(),
        year: today(),
        genre: "DJ Mix".into(),
        ..Default::default()
    };
    if let Err(e) = djsugar_engine::tags::write(path, &fields) {
        crate::log::note(&format!("mix export could not tag {}: {e}", path.display()));
    }
    let first =
        mix.lanes.iter().flat_map(|l| &l.clips).find_map(|c| if let Clip::Song(s) = c { Some(s) } else { None });
    if let Some(cover) =
        first.filter(|_| options.cover).and_then(|s| djsugar_engine::tags::embedded_cover(Path::new(&s.path)))
    {
        let _ = djsugar_engine::tags::write_cover(path, &cover);
    }
    if options.track_list {
        let file = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        let kind = match options.format.extension() {
            "wav" => "WAVE",
            e => &e.to_uppercase(),
        };
        let cue = cue_sheet(&file, &mix.name, &options.artist, &list, kind);
        std::fs::write(path.with_extension("cue"), cue).map_err(|e| e.to_string())?;
        let mut text = text_list(&list);
        text += &format!("{} total\n", mmss(frames as f64 / f64::from(mix.rate)));
        std::fs::write(path.with_extension("txt"), text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

const PREVIEW_DIR: &str = "mix-preview";

/// Where previews go: the engine's cache, but a folder of this process's own under the temp folder in tests.
pub(crate) fn preview_dir() -> std::path::PathBuf {
    if cfg!(test) {
        std::env::temp_dir().join(format!("djsugar-test-{}", std::process::id())).join(PREVIEW_DIR)
    } else {
        djsugar_engine::cache::cache_dir().unwrap_or_else(std::env::temp_dir).join(PREVIEW_DIR)
    }
}

/// Whether `path` is a preview's render, heard once and never a song of the library.
pub(crate) fn is_preview(path: &std::path::Path) -> bool {
    path.starts_with(preview_dir())
}

/// Renders `bars` from `bar` to a WAV in the cache for the preview player: the path once done.
pub fn preview(mix: Mix, songs: Arc<dyn Songs + Send + Sync>, bar: f64, bars: f64) -> Arc<Job> {
    let dir = preview_dir();
    let mut o = Options::new(dir);
    (o.format, o.part, o.exists, o.track_list, o.cover) =
        (Format::Wav16, Part::Range(bar, bar + bars), Exists::Replace, false, false);
    o.pattern = "preview".into();
    start(mix, songs, o)
}
