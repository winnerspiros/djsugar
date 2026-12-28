//! Fails when pushing HEAD would change files its own commits never touched (a stale base), or when one of its
//! commits puts a file back to an older ancestor's exact blob. A real restore says so with `GUARD_RESTORE=1`.

use std::collections::BTreeSet;
use std::process::Command;

use crate::{git, lines};

pub fn run(up: &str) -> u8 {
    if git(&["rev-parse", "-q", "--verify", up]).is_none() {
        return 0;
    }
    let Some(base) = git(&["merge-base", "HEAD", up]) else { return 0 };
    let base = base.trim();
    let own: BTreeSet<String> =
        lines(&git(&["diff", "--name-only", base, "HEAD"]).unwrap_or_default()).into_iter().collect();
    let out: BTreeSet<String> =
        lines(&git(&["diff", "--name-only", up, "HEAD"]).unwrap_or_default()).into_iter().collect();
    let gap: Vec<&String> = out.difference(&own).collect();
    let mut fail = false;
    if !gap.is_empty() {
        println!("::error::HEAD is behind {up}; pushing this tree would undo later work in:");
        let _ = Command::new("git").args(["diff", "--stat", up, "HEAD", "--"]).args(&gap).status();
        println!("Run: git pull --rebase origin {}", up.strip_prefix("origin/").unwrap_or(up));
        fail = true;
    }
    if std::env::var("GUARD_RESTORE").is_ok_and(|v| v == "1") {
        return u8::from(fail);
    }
    let range = format!("{up}..HEAD");
    for c in lines(&git(&["rev-list", &range]).unwrap_or_default()) {
        let parent = format!("{c}^");
        for f in lines(&git(&["diff", "--name-only", "--diff-filter=M", &parent, &c]).unwrap_or_default()) {
            let Some(now) = git(&["rev-parse", &format!("{c}:{f}")]) else { continue };
            for a in lines(&git(&["rev-list", "--skip=1", "-30", &parent, "--", &f]).unwrap_or_default()) {
                if git(&["rev-parse", "-q", &format!("{a}:{f}")]).as_deref() != Some(now.as_str()) {
                    continue;
                }
                let short = |r: &str| git(&["log", "--format=%h", "-1", r]).unwrap_or_default().trim().to_owned();
                println!("::error::{} puts {f} back as it was at {}", short(&c), short(&a));
                fail = true;
                break;
            }
        }
    }
    u8::from(fail)
}
