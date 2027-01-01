//! A take on its way to disk as it comes in, so that one the app closes on, or that could not be kept, is not lost.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What the name of one not yet kept starts with.
const NAME: &str = "unfinished-";
/// Bytes of a WAV before its sound.
const HEAD: usize = 44;
/// One written to this lately is still being recorded.
const LATELY: Duration = Duration::from_secs(3);

/// The start of a WAV of two floats a frame, `data` bytes of them.
fn head(rate: u32, data: u32) -> Vec<u8> {
    let mut h = Vec::with_capacity(HEAD);
    h.extend(b"RIFF");
    h.extend(data.saturating_add(HEAD as u32 - 8).to_le_bytes());
    h.extend(b"WAVEfmt ");
    h.extend(16u32.to_le_bytes());
    h.extend([3u16, 2].map(u16::to_le_bytes).concat());
    h.extend([rate, rate.saturating_mul(8)].map(u32::to_le_bytes).concat());
    h.extend([8u16, 32].map(u16::to_le_bytes).concat());
    h.extend(b"data");
    h.extend(data.to_le_bytes());
    h
}

/// This run of the app, by when it first asked: what it writes is not lost while it runs.
fn run() -> String {
    static RUN: std::sync::OnceLock<u128> = std::sync::OnceLock::new();
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("-{}.wav", RUN.get_or_init(now))
}

/// Where a take that begins at `stamp` is written meanwhile: a name of its own, though takes begin in the same second
/// (on Windows one of the same name may still be going away, and could not be made again).
pub fn place(dir: &Path, stamp: u64) -> PathBuf {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    dir.join(format!("{NAME}{stamp}-{n}{}", run()))
}

/// A take being written: its file, and the frames in it.
pub struct Safe {
    pub path: PathBuf,
    file: BufWriter<File>,
    pub frames: usize,
}

impl Safe {
    pub fn begin(path: &Path, rate: u32) -> std::io::Result<Safe> {
        let mut file = BufWriter::new(File::create(path)?);
        file.write_all(&head(rate, 0))?;
        Ok(Safe { path: path.to_owned(), file, frames: 0 })
    }

    pub fn put(&mut self, x: &[[f32; 2]]) -> std::io::Result<()> {
        self.frames += x.len();
        x.iter().flatten().try_for_each(|v| self.file.write_all(&v.to_le_bytes()))
    }
}

/// Takes away the file of a take that is kept elsewhere now; the thread that wrote it may still be letting it go.
pub fn done(path: Option<&Path>) {
    let Some(path) = path else { return };
    for _ in 0..20 {
        if std::fs::remove_file(path).is_ok() || !path.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The last take in `dir` that an earlier run of the app never kept.
pub fn left(dir: &Path) -> Option<PathBuf> {
    let own = run();
    let old = |e: &std::fs::DirEntry| {
        let m = e.metadata().ok()?;
        let when = m.modified().ok()?;
        let still = when.elapsed().is_ok_and(|t| t > LATELY);
        let name = e.file_name().to_string_lossy().into_owned();
        (still && m.len() > HEAD as u64 && name.starts_with(NAME) && !name.ends_with(&own)).then_some(when)
    };
    let all = std::fs::read_dir(dir).ok()?.flatten();
    all.filter_map(|e| Some((old(&e)?, e.path()))).max().map(|(_, path)| path)
}

/// Makes the take left at `path` a sound like any other; where it is now.
pub fn mend(path: &Path) -> std::io::Result<PathBuf> {
    let data = (std::fs::metadata(path)?.len().saturating_sub(HEAD as u64) / 8 * 8).min(u64::from(u32::MAX) - 64);
    let mut f = File::options().read(true).write(true).open(path)?;
    let mut rate = [0; 4];
    f.seek(SeekFrom::Start(24))?;
    std::io::Read::read_exact(&mut f, &mut rate)?;
    f.set_len(data + HEAD as u64)?;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(&head(u32::from_le_bytes(rate), data as u32))?;
    drop(f);
    let name = path.file_name().unwrap_or_default().to_string_lossy().replacen(NAME, "found-", 1);
    let to = path.with_file_name(name);
    std::fs::rename(path, &to)?;
    Ok(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_begun_in_one_second_are_written_apart() {
        let d = Path::new("takes");
        assert_ne!(place(d, 7), place(d, 7));
    }

    #[test]
    fn a_take_never_kept_is_found_and_reads_as_it_came() {
        let dir = std::env::temp_dir().join(format!("create-safe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut w = Safe::begin(&dir.join("unfinished-7-1.wav"), 48_000).unwrap();
        let x: Vec<[f32; 2]> = (0..9_000).map(|i| [i as f32 * 1e-4, -0.5]).collect();
        w.put(&x[..4_000]).unwrap();
        w.put(&x[4_000..]).unwrap();
        let path = w.path.clone();
        assert!(left(&dir).is_none(), "it is still being written");
        // The app is gone in the middle of a frame.
        w.file.write_all(&[1, 2, 3]).unwrap();
        drop(w);
        let long_ago = std::time::SystemTime::now() - Duration::from_secs(60);
        File::options().write(true).open(&path).unwrap().set_modified(long_ago).unwrap();
        assert_eq!(left(&dir), Some(path.clone()));
        let ours = place(&dir, 9);
        std::fs::copy(&path, &ours).unwrap();
        File::options().write(true).open(&ours).unwrap().set_modified(long_ago).unwrap();
        assert_eq!(left(&dir), Some(path.clone()), "one of this run is not lost");
        let found = mend(&path).unwrap();
        let t = sugar_decode::file(&found).unwrap();
        assert_eq!((t.rate, t.frames.len(), t.frames[8_999]), (48_000, 9_000, x[8_999]));
        assert!(left(&dir).is_none(), "it is a sound like any other now");
        done(Some(&found));
        assert!(!found.exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
