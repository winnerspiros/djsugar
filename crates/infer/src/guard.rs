//! Each model's load is watched: a `loading-<name>` mark lies in its folder while it opens, so a crash in the
//! load leaves it behind for the next start to find, and every load's outcome goes to whoever asked to hear it.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Told each load's folder, model name and outcome (Err with why).
pub type Report = fn(&Path, &str, Result<(), &str>);

static REPORT: OnceLock<Report> = OnceLock::new();

/// Sends each load's outcome to `to`; the first caller wins.
pub fn report_to(to: Report) {
    let _ = REPORT.set(to);
}

fn mark(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("loading-{}", name.replace(['/', '\\'], ".")))
}

/// `open` run with the mark for `name` in `dir` while it runs, its outcome reported.
pub fn watched<T>(dir: &Path, name: &str, open: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let at = mark(dir, name);
    let _ = std::fs::write(&at, name);
    let got = open();
    let _ = std::fs::remove_file(&at);
    if let Some(report) = REPORT.get() {
        report(dir, name, got.as_ref().map(|_| ()).map_err(String::as_str));
    }
    got
}

/// The models whose load in `dir` never ended, an earlier run having stopped in it; their marks are taken away.
pub fn left_behind(dir: &Path) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names = Vec::new();
    for e in read.flatten() {
        if e.file_name().to_string_lossy().starts_with("loading-")
            && let Ok(name) = std::fs::read_to_string(e.path())
        {
            let _ = std::fs::remove_file(e.path());
            names.push(name);
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_load_cut_short_leaves_its_mark() {
        let dir = std::env::temp_dir().join(format!("djsugar-guard-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ok: Result<u8, String> = watched(&dir, "m8w", || Ok(1));
        assert_eq!(ok, Ok(1));
        assert!(left_behind(&dir).is_empty(), "a load that ended leaves nothing");
        std::fs::write(mark(&dir, "ctc"), "ctc").unwrap();
        assert_eq!(left_behind(&dir), ["ctc"]);
        assert!(left_behind(&dir).is_empty(), "found once");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
