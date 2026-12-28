//! The tree's own rules, checked on every push: what it holds, how its Rust reads, and a fresh base. Prints each
//! broken rule as a GitHub error and exits 1 when any is broken.

use std::path::Path;

use crate::{git_any, lines};

/// Names of other apps that must not appear in code, as one pattern for `git grep -E`.
/// Other people's crates kept here as they are (crates/vendor): not held to this repository's style.
const VENDOR: &str = ":!crates/vendor";

const NAMES: &str = "mixxx|serato|rekordbox|traktor|virtual ?dj|\\bdjay\\b|engine dj|opendj|openfader|ableton";
/// Emoji and arrow or dingbat symbols, for `git grep -P`.
const SYMBOLS: &str =
    "[\\x{1F000}-\\x{1FAFF}\\x{2600}-\\x{27BF}\\x{2190}-\\x{21FF}\\x{2700}-\\x{27BF}\\x{2B00}-\\x{2BFF}]";

pub fn run() -> u8 {
    let mut fail = false;
    let mut bad = |what: String| {
        println!("::error::{what}");
        fail = true;
    };

    let html = lines(&git_any(&["ls-files", "*.html", "*.htm", ":!site/"]));
    if !html.is_empty() {
        bad(format!("HTML files are not allowed: {}", html.join("\n")));
    }

    let names = git_any(&[
        "grep",
        "-n",
        "-i",
        "-I",
        "-E",
        NAMES,
        "--",
        "crates",
        "platform",
        ":!*.md",
        ":!crates/interop",
        VENDOR,
    ]);
    if !names.trim().is_empty() {
        bad(format!("Other apps named in code:\n{}", names.trim_end()));
    }

    let symbols = git_any(&["grep", "-n", "-I", "-P", SYMBOLS, "--", "*.md", "*.rs", "*.toml", "*.yml", VENDOR]);
    if !symbols.trim().is_empty() {
        bad(format!("Emoji or symbols:\n{}", symbols.trim_end()));
    }

    let rust = lines(&git_any(&["ls-files", "*.rs", VENDOR]));
    let mut walls = Vec::new();
    let mut after = Vec::new();
    for file in &rust {
        let Ok(text) = std::fs::read_to_string(Path::new(file)) else { continue };
        walls.extend(comment_walls(&text).into_iter().map(|n| format!("{file}:{n}")));
        after.extend(code_after_tests(&text).map(|n| format!("{file}:{n}")));
    }
    if !walls.is_empty() {
        bad(format!("Comment walls (4+ comment lines):\n{}", walls.join("\n")));
    }
    if !after.is_empty() {
        bad(format!("Code after the test module:\n{}", after.join("\n")));
    }

    // Spelled in pieces so this file does not hold the markers it looks for.
    let markers = ["TO", "DO|FIX", "ME|X", "XX|HA", "CK|db", "g!|to", "do!|unimpl", "emented!"].concat();
    let found = git_any(&["grep", "-n", "-E", &format!("\\b({markers})"), "--", "*.rs", VENDOR]);
    if !found.trim().is_empty() {
        bad(format!("Leftover markers:\n{}", found.trim_end()));
    }

    // Neural model weights the engine builds in are the one exception.
    let big: Vec<String> = git_any(&["ls-files", "-z", ":!*/models/*.bin"])
        .split('\0')
        .filter(|f| !f.is_empty())
        .filter_map(|f| {
            let k = kib(Path::new(f))?;
            (k > 2048).then(|| format!("{f} {k}K"))
        })
        .collect();
    if !big.is_empty() {
        bad(format!("Files over 2 MB: {}", big.join("\n")));
    }

    if crate::guard::run("origin/rust") != 0 {
        bad("Stale base: see above".to_owned());
    }

    u8::from(fail)
}

/// A file's size on disk in KiB, as `du -k` counts it.
fn kib(path: &Path) -> Option<u64> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((meta.blocks() * 512).div_ceil(1024))
    }
    #[cfg(not(unix))]
    {
        Some(meta.len().div_ceil(1024))
    }
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with("//")
}

/// The line numbers where a run of comment lines reaches its fourth line.
fn comment_walls(text: &str) -> Vec<usize> {
    let mut run = 0;
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if is_comment(line) {
            run += 1;
            if run == 4 {
                out.push(i + 1);
            }
        } else {
            run = 0;
        }
    }
    out
}

fn is_mod(line: &str) -> bool {
    let rest = line.strip_prefix("pub(crate) ").or_else(|| line.strip_prefix("pub ")).unwrap_or(line);
    rest.starts_with("mod ")
}

/// Clippy's items_after_test_module: the first line of code after a file's `#[cfg(test)] mod tests`, when the
/// file goes on with anything but blank lines, comments or other modules.
fn code_after_tests(text: &str) -> Option<usize> {
    let (mut state, mut seen, mut at, mut prev) = (0, false, None, "");
    for (i, line) in text.lines().enumerate() {
        if state == 2 && is_mod(line) {
            at = None;
            seen = false;
            state = if line.ends_with(';') { 2 } else { 1 };
            prev = line;
            continue;
        }
        let quiet = line.trim().is_empty() || is_comment(line) || line.starts_with("#[cfg(test)]");
        if state == 2 && !seen && !quiet {
            at = Some(i + 1);
            seen = true;
        }
        if state == 0 && line.starts_with("mod tests") && prev.starts_with("#[cfg(test)]") {
            state = 1;
        }
        // rustfmt closes a top-level module with a lone brace in the first column.
        if state == 1 && line.starts_with('}') {
            state = 2;
        }
        prev = line;
    }
    at
}

#[cfg(test)]
mod tests {
    use super::{code_after_tests, comment_walls};

    #[test]
    fn walls_are_four_comment_lines_in_a_row() {
        assert_eq!(comment_walls("// a\n// b\n// c\nfn f() {}\n"), Vec::<usize>::new());
        assert_eq!(comment_walls("// a\n  // b\n/// c\n//! d\n// e\nx\n"), vec![4]);
    }

    #[test]
    fn code_after_the_test_module_is_found() {
        let ok = "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n\n// fine\nmod more;\n";
        assert_eq!(code_after_tests(ok), None);
        let late = "#[cfg(test)]\nmod tests {\n}\nfn late() {}\n";
        assert_eq!(code_after_tests(late), Some(4));
    }
}
