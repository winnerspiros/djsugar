//! A saved TIDAL file that is another song than the one it was kept for: told by its own tags, then dropped with
//! every note that leads to it, so it is never played for that song again and the right source is fetched.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use sugar_net::Hit;

/// The wrong files the launch's look found (path, then the title and artist kept for), for the screen's thread
/// to drop and fetch again at once.
static FOUND: Mutex<Vec<Found>> = Mutex::new(Vec::new());

/// A wrong file, the title and artist it was kept for, and the thread that found it (tests take only their own).
type Found = (PathBuf, String, String, std::thread::ThreadId);

/// Marks the saved file at `path`, kept for `title` by `artist`, as another song to drop now.
pub fn note_found(path: &Path, title: &str, artist: &str) {
    let by = std::thread::current().id();
    FOUND.lock().unwrap_or_else(PoisonError::into_inner).push((
        path.to_owned(),
        title.to_owned(),
        artist.to_owned(),
        by,
    ));
}

/// Takes the wrong files found since the last call.
pub fn found() -> Vec<(PathBuf, String, String)> {
    let mut all = FOUND.lock().unwrap_or_else(PoisonError::into_inner);
    let me = std::thread::current().id();
    let (mine, others): (Vec<Found>, Vec<Found>) = all.drain(..).partition(|f| !cfg!(test) || f.3 == me);
    *all = others;
    mine.into_iter().map(|(p, t, a, _)| (p, t, a)).collect()
}

/// The list of TIDAL tracks found to be another song, kept beside the files: never taken for a song again.
const BLOCKED: &str = "tidal-wrong.txt";

/// Whether `path` is a TIDAL track's file DJ Sugar saved itself, `tidal` and its number.
pub fn is_saved(path: &Path) -> bool {
    let kept = path.parent().is_some_and(|p| p.ends_with("youtube_cache"));
    let id = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.strip_prefix("tidal"));
    kept && id.is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether a file whose own tags say `file_title` by `file_artist` is another song than `title` by `artist`, as
/// TIDAL's match by name judges it. A file with no title of its own is given the benefit of the doubt.
pub(crate) fn other_song(file_title: &str, file_artist: &str, title: &str, artist: &str) -> bool {
    if file_title.trim().is_empty() || title.trim().is_empty() {
        return false;
    }
    let hit = |t: &str, a: &str| Hit { title: t.to_owned(), artist: a.to_owned(), ..Hit::default() };
    let wanted = crate::pick::as_named(&hit(title, artist));
    let theirs = hit(file_title, file_artist);
    crate::pick::lossless_twin(std::slice::from_ref(&theirs), &wanted).is_none()
}

/// What the file's own tags name, when `path` is a saved TIDAL file that is another song than `title` by `artist`.
pub fn wrong(path: &Path, title: &str, artist: &str) -> Option<String> {
    if !is_saved(path) {
        return None;
    }
    let told = djsugar_engine::tags::read(path)?;
    other_song(&told.title, &told.artist, title, artist).then(|| format!("\"{}\" by {}", told.title, told.artist))
}

/// Looks once a launch, off the screen's thread, over the saved TIDAL files for those that are another song than
/// the one they were kept for (`saved`: path, then title and artist); each is handed to [`found`] to be dropped
/// and fetched again at once, not on its next load.
pub fn sweep(saved: Vec<(String, Vec<String>)>) {
    std::thread::spawn(move || {
        let field = |t: &[String], n: usize| t.get(n).map_or("", String::as_str).to_owned();
        let (mut looked, mut found) = (0, Vec::new());
        for (path, t) in &saved {
            let path = Path::new(path);
            if !is_saved(path) || !path.is_file() {
                continue;
            }
            looked += 1;
            if let Some(told) = wrong(path, &field(t, 0), &field(t, 1)) {
                found.push(format!("{} (kept for \"{}\", it is {told})", path.display(), field(t, 0)));
                note_found(path, &field(t, 0), &field(t, 1));
            }
        }
        if looked > 0 {
            let said = if found.is_empty() { "none is another song".to_owned() } else { found.join("; ") };
            crate::log::note(&format!(
                "saved TIDAL files checked by their own tags: {looked}; {said}; each wrong one is dropped and fetched again now"
            ));
        }
    });
}

/// Whether TIDAL's track `id` was found to be another song before: it is not taken again.
pub fn blocked(dir: &Path, id: &str) -> bool {
    std::fs::read_to_string(dir.join(BLOCKED)).is_ok_and(|t| t.lines().any(|l| l.trim() == id))
}

/// Drops the wrong file at `path`, the deck's analysis `kept` from it, and every note that names it; its TIDAL
/// track goes on the list of those never taken again. Gives the source and ID the song was asked as, from the
/// notes that pointed at the file, so the right sound is fetched by them.
pub fn purge(path: &Path, kept: Option<PathBuf>) -> Option<(crate::hub::Service, String)> {
    let dir = path.parent()?;
    if let Some(id) = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.strip_prefix("tidal"))
        && !blocked(dir, id)
    {
        let mut list = std::fs::read_to_string(dir.join(BLOCKED)).unwrap_or_default();
        list.push_str(id);
        list.push('\n');
        let _ = std::fs::write(dir.join(BLOCKED), list);
    }
    if let Some(k) = kept {
        let _ = std::fs::remove_file(k);
    }
    let _ = std::fs::remove_file(path);
    crate::prepare::map::forget(path);
    let named = path.to_string_lossy().into_owned();
    let mut asked = None;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(".elsewhere.txt").or_else(|| name.strip_suffix(".elsewhere2.txt")) else {
            continue;
        };
        if std::fs::read_to_string(e.path()).is_ok_and(|t| t.trim() == named) {
            let _ = std::fs::remove_file(e.path());
            asked = asked.or_else(|| asked_as(stem));
        }
    }
    asked
}

/// The source and ID a note's name `stem` ("youtube-rBEqxHKLujg") is of, none for a hidden source.
fn asked_as(stem: &str) -> Option<(crate::hub::Service, String)> {
    let (name, id) = stem.split_once('-')?;
    let sv = crate::hub::Service::ALL
        .into_iter()
        .find(|s| s.name().to_ascii_lowercase().replace(' ', "") == name)
        .filter(|&sv| crate::services::shown(sv))?;
    (!id.is_empty()).then(|| (sv, id.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swedish_song_saved_for_stans_is_purged_the_right_one_kept() {
        let swede = ("T\u{e4}nker inte stanna", "Andr\u{e9} Hendberg");
        assert!(other_song(swede.0, swede.1, "An Mou Ftanan Ta Lefta", "Stan"));
        assert!(other_song(swede.0, swede.1, "Stan - An Mou Ftanan Ta Lefta (feat. Nivo)", ""));
        assert!(!other_song("An Mou Ftanan Ta Lefta (feat. Nivo)", "Stan", "An Mou Ftanan Ta Lefta", "Stan"));
        let greek = "\u{391}\u{3bd} \u{39c}\u{3bf}\u{3c5} \u{3a6}\u{3c4}\u{3ac}\u{3bd}\u{3b1}\u{3bd} \u{3a4}\u{3b1} \u{39b}\u{3b5}\u{3c6}\u{3c4}\u{3ac}";
        assert!(!other_song(greek, "Stan, Nivo", "An Mou Ftanan Ta Lefta", "Stan"), "Greek script, same song");
        assert!(!other_song(
            "Sto Mialo Mou (Feat. Stan)",
            "Josephine, Stan",
            "Sto Mialo Mou (feat. Stan)",
            "Josephine"
        ));
        assert!(!other_song("", "", "An Mou Ftanan Ta Lefta", "Stan"), "a file with no tags is not judged");
    }

    #[test]
    fn only_tidal_files_saved_by_dj_sugar_are_judged() {
        assert!(is_saved(Path::new("/data/files/youtube_cache/tidal474360779.flac")));
        assert!(!is_saved(Path::new("/data/files/youtube_cache/rBEqxHKLujg.m4a")));
        assert!(!is_saved(Path::new("/sdcard/Music/tidal474360779.flac")));
        assert!(!is_saved(Path::new("/data/files/youtube_cache/tidalx.flac")));
    }

    #[test]
    fn a_purge_drops_the_file_its_notes_and_blocks_the_track() {
        let dir = std::env::temp_dir().join(format!("wrong-tidal-{}", std::process::id())).join("youtube_cache");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("tidal474360779.flac");
        std::fs::write(&file, b"x").unwrap();
        let kept = dir.join("kept-deck");
        std::fs::write(&kept, b"k").unwrap();
        std::fs::write(dir.join("youtube-rBEqxHKLujg.elsewhere.txt"), file.to_string_lossy().as_bytes()).unwrap();
        std::fs::write(dir.join("youtube-other.elsewhere2.txt"), b"/elsewhere/else.m4a").unwrap();
        let asked = purge(&file, Some(kept.clone()));
        assert_eq!(asked, Some((crate::hub::Service::YouTube, "rBEqxHKLujg".to_owned())));
        assert!(!file.exists() && !kept.exists());
        assert!(!dir.join("youtube-rBEqxHKLujg.elsewhere.txt").exists());
        assert!(dir.join("youtube-other.elsewhere2.txt").exists(), "another song's note stays");
        assert!(blocked(&dir, "474360779") && !blocked(&dir, "47436077"));
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }
}
