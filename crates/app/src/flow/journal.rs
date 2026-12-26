//! Flow's journal: every plan Flow plays, the curves it plays them with, and how each went (played through,
//! taken over, skipped, liked, thumbs), one JSON line each, for training Flow later. It stays on the device, in
//! the app's store under the small caches' cap, and leaves only when the listener exports it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The journal's own cap, under the small caches' one: the oldest days go first.
pub const LIMIT: u64 = 4 << 20;
/// Curve samples per bar.
const PER_BAR: f64 = 2.0;
/// The last plan begun, to pin outcomes and thumbs on; 0 none.
static LAST: AtomicU32 = AtomicU32::new(0);

pub fn dir() -> Option<PathBuf> {
    crate::store::dir().map(|s| s.join("flow-journal"))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A song's short tag: the journal keeps no names, only enough to join a song's lines together.
pub fn tag(key: &str) -> String {
    let h = key.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("{h:016x}")
}

/// A curve as hundredths, or one number when it never moves.
fn curve(v: &[f32]) -> serde_json::Value {
    let q: Vec<i32> = v.iter().map(|x| (x * 100.0).round() as i32).collect();
    if q.windows(2).all(|w| w[0] == w[1]) { q.first().copied().unwrap_or(0).into() } else { q.into() }
}

/// The plan's line: its choices and its program's lanes (see [`super::lanes`]) read at [`PER_BAR`] a bar, with
/// the layers' events.
pub fn plan_line(p: &super::Plan, from: &str, to: &str, lanes: u8, at: u64) -> String {
    let l = super::lanes::of(p);
    let every = (super::lanes::STEPS as f64 / PER_BAR).max(1.0) as usize;
    let rows: Vec<&[f32; super::lanes::CONTROLS]> = l.rows.iter().step_by(every).collect();
    let mut c = serde_json::Map::new();
    for (k, name) in super::lanes::NAMES.iter().enumerate() {
        c.insert((*name).into(), curve(&rows.iter().map(|r| r[k]).collect::<Vec<_>>()));
    }
    let events: Vec<_> = l.events.iter().map(|e| serde_json::json!([e.side, e.step, e.len, e.what])).collect();
    serde_json::json!({
        "e": "plan", "t": at, "id": p.id, "kind": p.kind.name(), "a": tag(from), "b": tag(to),
        "out_at": (p.out_at * 100.0).round() / 100.0, "in_at": (p.in_at * 100.0).round() / 100.0,
        "bars": p.bars, "swap": p.swap, "shift": p.shift, "stems": p.stems, "double_vocal": p.double_vocal,
        "meter": p.meter, "laned": lanes, "per_bar": PER_BAR, "curves": c, "events": events,
    })
    .to_string()
}

/// Flow began playing `p` from the song keyed `from` into `to`.
pub fn planned(p: &super::Plan, from: &str, to: &str, lanes: u8) {
    LAST.store(p.id, Ordering::Relaxed);
    let line = plan_line(p, from, to, lanes, now());
    write(line);
}

/// How the last plan went.
pub fn outcome(o: &super::Outcome) {
    let what = match o {
        super::Outcome::Through => "through",
        super::Outcome::Skip => "skip",
        super::Outcome::TakeOver => "take_over",
        super::Outcome::Like => "like",
        super::Outcome::Thumbs(true) => "thumb_up",
        super::Outcome::Thumbs(false) => "thumb_down",
    };
    let id = LAST.load(Ordering::Relaxed);
    if id != 0 {
        write(serde_json::json!({"e": "outcome", "t": now(), "id": id, "o": what}).to_string());
    }
}

/// An in-song move (see [`super::perform`]) on the song keyed `song`: its family, the bars an edit adds (less
/// when negative), the moment's features and, when it ends, whether it played out.
pub fn perform(family: &str, song: &str, bars: i64, x: &[f32], good: Option<bool>) {
    let x: Vec<f32> = x.iter().map(|v| (v * 100.0).round() / 100.0).collect();
    write(
        serde_json::json!({"e": "perform", "t": now(), "f": family, "a": tag(song), "bars": bars, "x": x, "good": good})
            .to_string(),
    );
}

/// An in-song move drawn but not playable (nothing of its kind could be had): kept for training, unjudged.
pub fn unavailable(family: &str, song: &str, x: &[f32]) {
    let x: Vec<f32> = x.iter().map(|v| (v * 100.0).round() / 100.0).collect();
    write(
        serde_json::json!({"e": "perform", "t": now(), "f": family, "a": tag(song), "x": x, "unavailable": true})
            .to_string(),
    );
}

/// Appends a line to today's file off the caller's thread, then keeps the journal under [`LIMIT`].
fn write(line: String) {
    if cfg!(test) {
        return;
    }
    let Some(d) = dir() else { return };
    let _ = std::thread::Builder::new().name("flow-journal".into()).spawn(move || {
        let _ = append(&d, now() / 86_400, &line);
        trim(&d, LIMIT);
    });
}

fn append(d: &Path, day: u64, line: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(d)?;
    let mut f = std::fs::File::options().create(true).append(true).open(d.join(format!("{day}.jsonl")))?;
    writeln!(f, "{line}")
}

/// The day files, oldest first, with their sizes.
fn days(d: &Path) -> Vec<(PathBuf, u64)> {
    let mut v: Vec<(u64, PathBuf, u64)> = std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let day = p.file_stem()?.to_str()?.parse().ok()?;
            Some((day, p, e.metadata().ok()?.len()))
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, p, n)| (p, n)).collect()
}

/// Deletes the oldest days until the rest take at most `limit` bytes.
fn trim(d: &Path, limit: u64) {
    let all = days(d);
    let mut total: u64 = all.iter().map(|f| f.1).sum();
    for (p, n) in all {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total = total.saturating_sub(n);
        }
    }
}

/// The whole journal in one file to hand on, oldest first; only ever made at the listener's asking.
pub fn bundle() -> Result<(PathBuf, String), String> {
    let d = dir().ok_or("no app store")?;
    let all = days(&d);
    if all.is_empty() {
        return Err("Flow's journal is empty".into());
    }
    let out = d.with_file_name("flow-journal-export.jsonl");
    let mut f = std::fs::File::create(&out).map_err(|e| e.to_string())?;
    for (p, _) in all {
        let b = std::fs::read(&p).map_err(|e| e.to_string())?;
        f.write_all(&b).map_err(|e| e.to_string())?;
    }
    Ok((out, "flow-journal.jsonl".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_read_back_and_the_oldest_days_go() {
        let root = std::env::temp_dir().join(format!("djsugar-journal-{}", std::process::id()));
        for (day, n) in [(1, 600), (2, 600), (3, 10)] {
            append(&root, day, &"x".repeat(n)).unwrap();
        }
        trim(&root, 700);
        let left: Vec<_> = days(&root).into_iter().map(|(p, _)| p.file_stem().unwrap().to_owned()).collect();
        assert_eq!(left, ["2", "3"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
