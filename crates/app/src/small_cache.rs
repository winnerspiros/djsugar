//! One cap over the small per-song caches (song forms, looked-up tags, stem levels): the files
//! read longest ago go first once they all take more than [`LIMIT`].

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 32 MB: thousands of songs.
pub const LIMIT: u64 = 32 << 20;

/// When the caches were last trimmed, in seconds since the epoch.
static LAST: AtomicU64 = AtomicU64::new(0);

fn dirs() -> Vec<PathBuf> {
    let mut d: Vec<PathBuf> = crate::store::dir()
        .map(|s| {
            vec![
                s.join("structure"),
                s.join("flow-meta"),
                s.join("flow-trends"),
                s.join("flow-history"),
                s.join("flow-journal"),
            ]
        })
        .unwrap_or_default();
    d.extend(djsugar_engine::cache::cache_dir().map(|c| c.join("stem_levels")));
    d
}

/// The stems' and the small caches' bytes, as last counted; [`u64::MAX`] before.
static STEMS: AtomicU64 = AtomicU64::new(u64::MAX);
static SMALL: AtomicU64 = AtomicU64::new(u64::MAX);
static COUNTED: AtomicU64 = AtomicU64::new(0);
static COUNTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The sizes last counted, counting them again off the UI thread.
pub fn sizes() -> (u64, u64) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if COUNTED.swap(now, Ordering::Relaxed) + 5 <= now {
        recount(|| {});
    }
    (STEMS.load(Ordering::Relaxed), SMALL.load(Ordering::Relaxed))
}

/// A size as Settings shows it.
pub fn shown(bytes: u64) -> String {
    match bytes {
        u64::MAX => "Counting…".into(),
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / f64::from(1u32 << 30)),
        b => format!("{:.0} MB", b as f64 / f64::from(1u32 << 20)),
    }
}

/// Counts again on its own thread, after `first`; one count at a time.
fn recount(first: impl FnOnce() + Send + 'static) {
    if COUNTING.swap(true, Ordering::Relaxed) {
        return;
    }
    let _ = std::thread::Builder::new().name("cache-size".into()).spawn(move || {
        first();
        STEMS.store(djsugar_engine::cache::stems_size(), Ordering::Relaxed);
        SMALL.store(files(&dirs()).iter().map(|f| f.1).sum(), Ordering::Relaxed);
        COUNTING.store(false, Ordering::Relaxed);
    });
}

/// Deletes the stems (with their levels) but those of `keep`'s songs, or with `None` all the small caches,
/// off the UI thread.
pub fn clear(stems: Option<Vec<PathBuf>>) {
    COUNTING.store(false, Ordering::Relaxed);
    recount(move || {
        if let Some(keep) = stems {
            djsugar_engine::cache::trim_stems(0, &keep);
        } else {
            trim_in(&dirs(), 0);
        }
    });
}

/// Trims the stems to a new limit off the UI thread.
pub fn clear_over() {
    COUNTING.store(false, Ordering::Relaxed);
    recount(|| {
        djsugar_engine::separation::trim_cache(&[]);
    });
}

/// Marks `file` as just read, so the cap keeps it over ones not read for longer.
pub fn touch(file: &Path) {
    let _ = std::fs::File::options().write(true).open(file).and_then(|f| f.set_modified(SystemTime::now()));
}

/// Trims the caches off the UI thread, at most once a minute.
pub fn trim_soon() {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let last = LAST.load(Ordering::Relaxed);
    if now < last + 60 || LAST.compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        return;
    }
    let _ = std::thread::Builder::new().name("small-cache".into()).spawn(|| trim_in(&dirs(), LIMIT));
}

fn files(dirs: &[PathBuf]) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut out = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_file() {
                out.push((e.path(), m.len(), m.modified().unwrap_or(UNIX_EPOCH)));
            }
        }
    }
    out
}

/// Deletes the files changed or read longest ago until the rest take at most `limit` bytes.
fn trim_in(dirs: &[PathBuf], limit: u64) -> usize {
    let mut all = files(dirs);
    let mut total: u64 = all.iter().map(|f| f.1).sum();
    all.sort_by_key(|f| f.2);
    let mut deleted = 0;
    for (path, bytes, _) in all {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(bytes);
            deleted += 1;
        }
    }
    deleted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oldest_go_first() {
        let root = std::env::temp_dir().join(format!("djsugar-small-cache-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let old = SystemTime::now() - std::time::Duration::from_secs(100);
        for (f, t) in [(a.join("1"), old), (b.join("2"), SystemTime::now())] {
            std::fs::write(&f, [0u8; 1000]).unwrap();
            std::fs::File::options().write(true).open(&f).unwrap().set_modified(t).unwrap();
        }
        assert_eq!(trim_in(&[a.clone(), b.clone()], 1500), 1);
        assert!(!a.join("1").exists() && b.join("2").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
