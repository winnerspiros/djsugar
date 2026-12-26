//! What a saved song was fetched as, kept beside it: `<file>.song`, one `key=value` a line, so a later, better
//! matcher can check the match again and the song menu's "Wrong song" knows what to look past.

use std::path::{Path, PathBuf};

/// The matcher's version: raised when matching improves, so songs saved by an older one are checked again.
pub const MATCHER: u32 = 1;
/// The least score a new match needs to replace a saved song by itself.
const CONFIDENT: i32 = crate::pick::ENOUGH + 30;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stamp {
    pub matcher: u32,
    pub provider: String,
    pub id: String,
    pub isrc: String,
    pub title: String,
    pub artist: String,
    pub seconds: u32,
}

fn beside(file: &Path) -> PathBuf {
    file.with_extension("song")
}

impl Stamp {
    pub fn of(provider: &str, hit: &sugar_net::Hit, file: &Path) -> Self {
        Stamp {
            matcher: MATCHER,
            provider: provider.to_owned(),
            id: hit.id.clone(),
            isrc: djsugar_engine::tags::isrc(file).unwrap_or_default(),
            title: hit.title.clone(),
            artist: hit.artist.clone(),
            seconds: hit.seconds,
        }
    }

    fn text(&self) -> String {
        let clean = |s: &str| s.replace('\n', " ");
        format!(
            "matcher={}\nprovider={}\nid={}\nisrc={}\ntitle={}\nartist={}\nseconds={}\n",
            self.matcher,
            clean(&self.provider),
            clean(&self.id),
            clean(&self.isrc),
            clean(&self.title),
            clean(&self.artist),
            self.seconds
        )
    }

    fn parse(text: &str) -> Self {
        let mut s = Stamp::default();
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            match k {
                "matcher" => s.matcher = v.parse().unwrap_or(0),
                "provider" => v.clone_into(&mut s.provider),
                "id" => v.clone_into(&mut s.id),
                "isrc" => v.clone_into(&mut s.isrc),
                "title" => v.clone_into(&mut s.title),
                "artist" => v.clone_into(&mut s.artist),
                "seconds" => s.seconds = v.parse().unwrap_or(0),
                _ => {}
            }
        }
        s
    }
}

/// Keeps the stamp beside `file`, written whole: to a file beside it, then put in its place.
pub fn keep(file: &Path, stamp: &Stamp) {
    let tmp = file.with_extension("song.part");
    if std::fs::write(&tmp, stamp.text()).is_ok() && std::fs::rename(&tmp, beside(file)).is_err() {
        let _ = std::fs::remove_file(tmp);
    }
}

pub fn read(file: &Path) -> Option<Stamp> {
    std::fs::read_to_string(beside(file)).ok().map(|t| Stamp::parse(&t))
}

/// Whether the song at `file` was matched by an older matcher, or never stamped.
pub fn stale(file: &Path) -> bool {
    read(file).is_none_or(|s| s.matcher < MATCHER)
}

/// The best of `found` to be the song `wanted`, when it is another than `had` and sure enough; `forced` (the DJ
/// said the saved one is wrong) takes any good enough find that is not `had`.
pub fn better<'a>(
    found: &'a [sugar_net::Hit],
    wanted: &sugar_net::Hit,
    had: &str,
    forced: bool,
) -> Option<&'a sugar_net::Hit> {
    let named = crate::pick::as_named(wanted);
    let best = crate::pick::ranked(found, &[], &named).into_iter().find(|p| p.hit.id != had || !forced)?;
    let sure = forced || best.score >= CONFIDENT;
    (best.hit.id != had && sure).then_some(best.hit)
}

/// Puts the file `new` in the place of `old`, written whole; a file of another kind keeps its own name.
pub fn replace(old: &Path, new: &Path) -> PathBuf {
    if new == old {
        return old.to_owned();
    }
    if old.extension() == new.extension() && std::fs::rename(new, old).is_ok() {
        return old.to_owned();
    }
    let _ = std::fs::remove_file(old);
    let _ = std::fs::remove_file(beside(old));
    new.to_owned()
}

/// The saved songs' files to let go when Save songs to device is off: older than `age` and not `held`.
pub fn unplayed(dir: &Path, age: std::time::Duration, held: &[PathBuf]) -> Vec<PathBuf> {
    const SOUND: [&str; 8] = ["m4a", "flac", "mp3", "opus", "webm", "ogg", "aac", "wav"];
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let old =
        |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > age));
    read.flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()).is_some_and(|x| SOUND.contains(&x)))
        .filter(|p| !held.contains(p) && old(p))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_reads_back_as_written_and_older_matchers_are_stale() {
        let dir = std::env::temp_dir().join(format!("djsugar-stamp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("tidal1.flac");
        assert!(stale(&file));
        let s = Stamp {
            matcher: MATCHER,
            provider: "TIDAL".into(),
            id: "1".into(),
            title: "A".into(),
            seconds: 200,
            ..Stamp::default()
        };
        keep(&file, &s);
        assert_eq!(read(&file), Some(s.clone()));
        assert!(!stale(&file));
        keep(&file, &Stamp { matcher: 0, ..s });
        assert!(stale(&file));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
