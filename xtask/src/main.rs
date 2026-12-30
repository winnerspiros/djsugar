//! The repository's own steps, in Rust: `cargo xtask hygiene|guard|android|package|smoke|twin|catalogue`. Each runs from the
//! repository's root wherever it is called from, and exits as the shell scripts it replaced did.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

mod android;
mod emu;
mod guard;
mod hygiene;
mod package;

const USAGE: &str = "usage: cargo xtask hygiene | guard [UPSTREAM] | android [--debug-mode] | \
    package linux|macos|windows|ios OUT_DIR | smoke APK OUT_DIR | twin android REF.apk OURS.apk OUT_DIR | \
    twin linux REF.AppImage OURS_BINARY OUT_DIR | controllers to-djscon|to-xml INPUT... OUT_DIR | catalogue";

fn main() -> ExitCode {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("the repository holds xtask");
    let here = std::env::current_dir().unwrap_or_default();
    if let Err(e) = std::env::set_current_dir(root) {
        eprintln!("xtask: {}: {e}", root.display());
        return ExitCode::from(2);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    let code = match args.first().map(String::as_str) {
        Some("hygiene") => hygiene::run(),
        Some("guard") => guard::run(rest.first().copied().unwrap_or("origin/rust")),
        Some("android") => done(android::run(rest.contains(&"--debug-mode"))),
        Some("package") => match rest.as_slice() {
            [os, out] => done(package::run(os, Path::new(out))),
            _ => usage(),
        },
        Some("controllers") => match rest.as_slice() {
            [how @ ("to-djscon" | "to-xml"), _, _, ..] => convert(&here, root, how, &rest[1..]),
            _ => usage(),
        },
        Some("smoke") => match rest.as_slice() {
            [apk, out] => emu::smoke(apk, Path::new(out)),
            _ => usage(),
        },
        Some("twin") => match rest.as_slice() {
            ["android", r, o, out] => emu::twin_android(r, o, Path::new(out)),
            ["linux", r, o, out] => done(emu::twin_linux(r, o, Path::new(out))),
            _ => usage(),
        },
        Some("catalogue") => catalogue(root),
        _ => usage(),
    };
    ExitCode::from(code)
}

/// Writes `site/mods/catalogue.json` afresh from the files under `site/mods`, through the app's own test of it.
fn catalogue(root: &Path) -> u8 {
    let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["test", "--quiet", "--manifest-path"])
        .arg(root.join("Cargo.toml"))
        .args([
            "-p",
            "djsugar",
            "--lib",
            "--",
            "--exact",
            "extra::catalogue::tests::the_committed_catalogue_matches_the_files_on_the_site",
        ])
        .env("DJSUGAR_WRITE_CATALOGUE", "1")
        .status();
    match status {
        Ok(s) if s.success() => 0,
        Ok(_) => 1,
        Err(e) => {
            eprintln!("xtask: cargo: {e}");
            2
        }
    }
}

/// Converts controller mappings with the controllers crate's own converter, paths taken from where it was run.
fn convert(here: &Path, root: &Path, how: &str, paths: &[&str]) -> u8 {
    let status = std::process::Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .current_dir(here)
        .args(["run", "--quiet", "--release", "--manifest-path"])
        .arg(root.join("Cargo.toml"))
        .args(["-p", "djsugar-controllers", "--example", "convert", "--", how])
        .args(paths)
        .status();
    match status {
        Ok(s) if s.success() => 0,
        Ok(_) => 1,
        Err(e) => {
            eprintln!("xtask: cargo: {e}");
            2
        }
    }
}

fn usage() -> u8 {
    eprintln!("{USAGE}");
    2
}

/// A step's outcome as an exit code: its error is printed, as `set -e` would stop at the failing command.
fn done(r: Result<(), String>) -> u8 {
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("xtask: {e}");
            1
        }
    }
}

/// What git prints, or None when it fails.
fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What git prints whether or not it found anything: `git grep` exits 1 on no match.
fn git_any(args: &[&str]) -> String {
    Command::new("git")
        .args(args)
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

fn lines(text: &str) -> Vec<String> {
    text.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect()
}

/// Runs a tool, its output shown, and fails when it does.
fn run(cmd: &mut Command) -> Result<(), String> {
    let status = cmd.status().map_err(|e| format!("{:?}: {e}", cmd.get_program()))?;
    if status.success() { Ok(()) } else { Err(format!("{:?} failed: {status}", cmd.get_program())) }
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
        }
    }
    Ok(())
}

/// Every file under a directory, by path.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            out.extend(files(&p));
        } else {
            out.push(p);
        }
    }
    out
}

/// The newest of a directory's entries by version order (`sort -V | tail -1`).
fn newest(dir: &Path) -> Result<PathBuf, String> {
    let mut all: Vec<PathBuf> =
        std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?.flatten().map(|e| e.path()).collect();
    all.sort_by_key(|p| version_key(&p.file_name().unwrap_or_default().to_string_lossy()));
    all.pop().ok_or_else(|| format!("nothing in {}", dir.display()))
}

fn version_key(name: &str) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    let mut digits = String::new();
    let mut text = String::new();
    for c in name.chars() {
        if c.is_ascii_digit() {
            if !text.is_empty() {
                out.push((0, std::mem::take(&mut text)));
            }
            digits.push(c);
        } else {
            if !digits.is_empty() {
                out.push((digits.parse().unwrap_or(u64::MAX), String::new()));
                digits.clear();
            }
            text.push(c);
        }
    }
    if !digits.is_empty() {
        out.push((digits.parse().unwrap_or(u64::MAX), String::new()));
    }
    if !text.is_empty() {
        out.push((0, text));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::version_key;

    #[test]
    fn versions_sort_by_number() {
        let mut v = ["29.0.1", "30.0.16248370", "9.1", "30.0.2"];
        v.sort_by_key(|s| version_key(s));
        assert_eq!(v, ["9.1", "29.0.1", "30.0.2", "30.0.16248370"]);
        assert!(version_key("android-37") > version_key("android-36"));
    }
}
