//! One generation back: a part fetched anew lands with the one it replaces kept beside it (`<file>.prev`) and a
//! `<file>.fresh` flag until it first loads. A fresh part that fails its load, or was loading when the app died,
//! is put back to the previous one and its sha256 written in `rejected.txt`, never to be fetched again.

use std::path::{Path, PathBuf};

fn with(p: &Path, ext: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(ext);
    PathBuf::from(s)
}

/// Puts `part` in as `to` with its sha256 `hash` in `stamp`, what was there kept as the previous generation.
pub fn land(to: &Path, part: &Path, stamp: &Path, hash: &str) -> Result<(), String> {
    if to.exists() {
        let _ = std::fs::rename(to, with(to, ".prev"));
        let _ = std::fs::rename(stamp, with(stamp, ".prev"));
    }
    std::fs::rename(part, to).map_err(|e| e.to_string())?;
    std::fs::write(stamp, hash).map_err(|e| e.to_string())?;
    std::fs::write(with(to, ".fresh"), stamp.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())
}

/// Whether `hash` was put back once in `dir`.
pub fn rejected(dir: &Path, hash: &str) -> bool {
    !hash.is_empty()
        && std::fs::read_to_string(dir.join("rejected.txt")).is_ok_and(|t| t.lines().any(|l| l.trim() == hash))
}

/// A release's list (`name size sha256` lines) as this device takes it: a line with a sha256 put back names the
/// part on hand instead, or goes where nothing was before it. `local` is a listed name's file, `stamp` its sha256's.
pub fn settle(listed: &str, dir: &Path, local: impl Fn(&str) -> String, stamp: impl Fn(&str) -> PathBuf) -> String {
    let mut out = String::new();
    for line in listed.lines() {
        if let [name, _, hash] = line.split(' ').collect::<Vec<_>>()[..]
            && rejected(dir, hash)
        {
            let file = local(name);
            let had = std::fs::metadata(dir.join(&file)).ok().zip(std::fs::read_to_string(stamp(&file)).ok());
            if let Some((m, h)) = had {
                out += &format!("{name} {} {}\n", m.len(), h.trim());
            }
            continue;
        }
        out += line;
        out.push('\n');
    }
    out
}

/// The fresh parts in `dir` (and below it) whose file is `name` or `name.<ext>`, as (file, its stamp).
fn fresh(dir: &Path, name: &str) -> Vec<(PathBuf, PathBuf)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_owned()];
    while let Some(d) = todo.pop() {
        let Ok(read) = std::fs::read_dir(&d) else { continue };
        for e in read.flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
                continue;
            }
            let Some(file) = p.to_str().and_then(|s| s.strip_suffix(".fresh")).map(PathBuf::from) else { continue };
            let rel = file.strip_prefix(dir).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
            let top = rel.split('/').next().unwrap_or("");
            if name.is_empty() || top == name || top.starts_with(&format!("{name}.")) {
                let stamp = std::fs::read(&p).map(|b| PathBuf::from(String::from_utf8_lossy(&b).into_owned()));
                out.push((file, stamp.unwrap_or_default()));
            }
        }
    }
    out
}

/// After `name` loaded from `dir`: kept when it did, else each of its fresh parts put back to the one before.
/// The parts put back, by file name.
pub fn outcome(dir: &Path, name: &str, loaded: bool) -> Vec<String> {
    let mut back = Vec::new();
    for (file, stamp) in fresh(dir, name) {
        let _ = std::fs::remove_file(with(&file, ".fresh"));
        if loaded {
            continue;
        }
        if let Ok(hash) = std::fs::read_to_string(&stamp) {
            let mut list = std::fs::read_to_string(dir.join("rejected.txt")).unwrap_or_default();
            list += &format!("{}\n", hash.trim());
            let _ = std::fs::write(dir.join("rejected.txt"), list);
        }
        let prev = with(&file, ".prev");
        if prev.exists() {
            let _ = std::fs::rename(&prev, &file);
            let _ = std::fs::rename(with(&stamp, ".prev"), &stamp);
        } else {
            let _ = std::fs::remove_file(&file);
            let _ = std::fs::remove_file(&stamp);
        }
        back.push(file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    }
    back
}

/// The fresh runtime libraries in `dir`: they load once, at start, so the start itself is their check.
pub fn fresh_runtimes(dir: &Path) -> Vec<PathBuf> {
    let lib = |p: &Path| {
        p.file_name().is_some_and(|n| super::pick::part_tier(&n.to_string_lossy()) == super::pick::Tier::Restart)
    };
    fresh(dir, "").into_iter().map(|f| f.0).filter(|f| lib(f)).collect()
}

/// Starts counted in `file` that never got far enough to call themselves done: one more now.
pub fn launch(file: &Path) -> u32 {
    let n = std::fs::read_to_string(file).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0u32) + 1;
    let _ = std::fs::write(file, n.to_string());
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("djsugar-keep-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_model_that_fails_its_load_goes_back_to_the_last() {
        let d = dir("back");
        let (to, stamp, part) = (d.join("m8w.onnx"), d.join("m8w.onnx.sha256"), d.join("m8w.part"));
        std::fs::write(&part, "old").unwrap();
        land(&to, &part, &stamp, "aaa").unwrap();
        assert_eq!(outcome(&d, "m8w", true), Vec::<String>::new(), "a good load keeps it");
        std::fs::write(&part, "new").unwrap();
        land(&to, &part, &stamp, "bbb").unwrap();
        assert_eq!(outcome(&d, "m8w", false), ["m8w.onnx"]);
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(&stamp).unwrap(), "aaa");
        assert!(rejected(&d, "bbb") && !rejected(&d, "aaa"));
        assert!(outcome(&d, "m8w", false).is_empty(), "the old one is not fresh: kept");
        let listed = "m8w.onnx 3 bbb\nctc.rten 5 bbb\nlib.so 9 ccc\n";
        let s = settle(listed, &d, str::to_owned, |n| d.join(format!("{n}.sha256")));
        assert_eq!(s, "m8w.onnx 3 aaa\nlib.so 9 ccc\n", "the one on hand is kept; one never had is not fetched");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_the_model_named_is_touched() {
        let d = dir("named");
        std::fs::create_dir_all(d.join("ctc.mlmodelc")).unwrap();
        let (to, stamp, part) = (d.join("ctc.mlmodelc/w.bin"), d.join("ctc.mlmodelc.w.bin.sha256"), d.join("p"));
        std::fs::write(&part, "x").unwrap();
        land(&to, &part, &stamp, "c").unwrap();
        assert!(outcome(&d, "ctc2", false).is_empty());
        assert_eq!(outcome(&d, "ctc", false), ["w.bin"]);
        assert!(!to.exists(), "nothing before it: gone, to be fetched no more");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn starts_are_counted_until_one_is_done() {
        let d = dir("starts");
        let f = d.join("starts");
        assert_eq!((launch(&f), launch(&f)), (1, 2));
        let _ = std::fs::remove_dir_all(&d);
    }
}
