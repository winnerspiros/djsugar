//! Phrases kept from the piano roll, to put into any pattern of any project: a file each beside the projects, with
//! every note as it was, its levels, slides and colours too.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

use crate::create::{Note, file_name, projects_dir};

/// The most notes read from one file, so a damaged one cannot fill the memory.
const MOST: usize = 100_000;

fn dir() -> Option<PathBuf> {
    projects_dir().map(|d| d.join("Phrases"))
}

/// The phrases kept, by name and file, newest first.
pub fn list() -> Vec<(String, PathBuf)> {
    let files = dir().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten();
    let mut kept: Vec<(SystemTime, String, PathBuf)> = files
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .map(|e| {
            let at = e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            (at, super::stem(&e.path()), e.path())
        })
        .collect();
    kept.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    kept.into_iter().map(|(_, name, path)| (name, path)).collect()
}

/// Keeps `notes` from their first one's start as a phrase named after `name`, numbered past those there are; the
/// name it got.
pub fn keep(name: &str, notes: &[Note]) -> Result<String, String> {
    let dir = dir().ok_or("There is nowhere to keep phrases")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let from = notes.iter().map(|n| n.at).min().ok_or("There are no notes to keep")?;
    let all: Vec<Value> = notes.iter().map(|n| Note { at: n.at - from, ..*n }.to_json()).collect();
    let name = file_name(name);
    let free = (1..).map(|k| format!("{name} {k}")).find(|n| !dir.join(format!("{n}.json")).exists());
    let name = free.ok_or("There is no name left")?;
    std::fs::write(dir.join(format!("{name}.json")), Value::Array(all).to_string()).map_err(|e| e.to_string())?;
    Ok(name)
}

/// The notes of the phrase at `path`.
pub fn read(path: &Path) -> Option<Vec<Note>> {
    let v: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let notes: Vec<Note> = v.as_array()?.iter().take(MOST).filter_map(Note::from_json).collect();
    (!notes.is_empty()).then_some(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phrase_comes_back_as_it_was_kept_and_is_numbered() {
        let here = std::env::temp_dir().join(format!("dj-phrases-{}", std::process::id()));
        crate::store::keep_in(Some(here.clone()));
        let one = Note { slide: true, pan: -9, fine: 7, release: 3, colour: 2, ..Note::new(96, 24, 60, 90) };
        assert_eq!(keep("Bass: a/b", &[one, Note { at: 120, ..one }]).as_deref(), Ok("Bass_ a_b 1"));
        assert_eq!(keep("Bass: a/b", &[one]).as_deref(), Ok("Bass_ a_b 2"));
        assert!(keep("None", &[]).is_err());
        let all = list();
        assert_eq!(all.len(), 2);
        let first = all.iter().find(|p| p.0.ends_with('1')).expect("the first");
        assert_eq!(read(&first.1), Some(vec![Note { at: 0, ..one }, Note { at: 24, ..one }]));
        std::fs::write(&first.1, "[1, {}, \"x\"]").unwrap();
        assert_eq!(read(&first.1), None, "a damaged file is no phrase");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(here);
    }
}
