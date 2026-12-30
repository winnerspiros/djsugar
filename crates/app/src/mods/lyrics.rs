//! The lyrics folder: words dropped there by hand join their songs, and lyrics the app keeps are copied there as
//! `.lrc`, for people to see, back up and edit.

use std::path::{Path, PathBuf};

use super::folders::{Folder, files_in};

/// The kinds of file read from the folder: timed (`.lrc`, word-timed too), plain words, and captions.
pub const KINDS: [&str; 4] = ["lrc", "txt", "srt", "vtt"];

/// The lyrics folder, made when missing; none in tests.
pub fn dir() -> Option<PathBuf> {
    Folder::Lyrics.path()
}

/// Lyrics in the folder for `track`, as LRC or plain text.
pub fn read(track: &Path, artist: &str, title: &str) -> Option<String> {
    read_in(&dir()?, track, artist, title)
}

/// Copies lyrics kept for `track` into the folder as `<song file name>.lrc`, written whole.
pub fn write(track: &Path, text: &str) {
    if let Some(d) = dir() {
        write_in(&d, track, text);
    }
}

pub fn read_in(dir: &Path, track: &Path, artist: &str, title: &str) -> Option<String> {
    let file = matching(dir, track, artist, title)?;
    let text = String::from_utf8_lossy(&std::fs::read(&file).ok()?).into_owned();
    let kind = extension(&file);
    Some(if kind == "srt" || kind == "vtt" { from_captions(&text) } else { text })
}

pub fn write_in(dir: &Path, track: &Path, text: &str) {
    let Some(stem) = track.file_stem() else { return };
    let to = dir.join(format!("{}.lrc", stem.to_string_lossy()));
    let tmp = to.with_extension("lrc.part");
    if std::fs::write(&tmp, text).is_err() || std::fs::rename(&tmp, &to).is_err() {
        let _ = std::fs::remove_file(tmp);
    }
}

fn extension(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase()
}

/// Letters and digits only, lowercased: how names are matched.
fn plain(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The file for `track`: the same name as the song's file first, then one named or tagged artist - title.
fn matching(dir: &Path, track: &Path, artist: &str, title: &str) -> Option<PathBuf> {
    let files: Vec<PathBuf> = files_in(dir).into_iter().filter(|p| KINDS.contains(&extension(p).as_str())).collect();
    let stem = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let own = stem(track);
    if let Some(f) = files.iter().find(|p| !own.is_empty() && plain(&stem(p)) == plain(&own)) {
        return Some(f.clone());
    }
    if title.trim().is_empty() {
        return None;
    }
    let named = plain(&format!("{artist}{title}"));
    if let Some(f) = files.iter().find(|p| plain(&stem(p)) == named) {
        return Some(f.clone());
    }
    let (artist, title) = (plain(artist), plain(title));
    files.into_iter().filter(|p| extension(p) == "lrc").find(|p| {
        let head = std::fs::read(p).map(|b| String::from_utf8_lossy(&b[..b.len().min(2048)]).into_owned());
        let tag = |text: &str, key: &str| {
            text.lines().find_map(|l| l.trim().strip_prefix(key)?.strip_suffix(']').map(plain)).unwrap_or_default()
        };
        head.is_ok_and(|h| tag(&h, "[ti:") == title && (artist.is_empty() || tag(&h, "[ar:") == artist))
    })
}

/// SubRip or WebVTT captions as LRC lines: each caption at its start, its lines joined.
fn from_captions(text: &str) -> String {
    let mut out = String::new();
    let mut at: Option<String> = None;
    let mut words: Vec<&str> = Vec::new();
    let mut flush = |at: &mut Option<String>, words: &mut Vec<&str>| {
        if let Some(t) = at.take().filter(|_| !words.is_empty()) {
            out += &format!("[{t}]{}\n", words.join(" "));
        }
        words.clear();
    };
    for line in text.lines().map(|l| l.trim_end_matches('\r').trim()) {
        if let Some((start, _)) = line.split_once("-->") {
            flush(&mut at, &mut words);
            at = stamp(start.trim());
        } else if line.is_empty() {
            flush(&mut at, &mut words);
        } else if at.is_some() {
            words.push(line);
        }
    }
    flush(&mut at, &mut words);
    out
}

/// `00:01:02,500` or `01:02.500` as LRC's `mm:ss.xx`.
fn stamp(t: &str) -> Option<String> {
    let t = t.replace(',', ".");
    let parts: Vec<&str> = t.split(':').collect();
    let (h, m, s) = match parts[..] {
        [h, m, s] => (h.parse::<f64>().ok()?, m.parse::<f64>().ok()?, s.parse::<f64>().ok()?),
        [m, s] => (0.0, m.parse().ok()?, s.parse().ok()?),
        _ => return None,
    };
    let all = h * 3600.0 + m * 60.0 + s;
    let cs = (all * 100.0).round() as u64;
    Some(format!("{:02}:{:02}.{:02}", cs / 6000, cs / 100 % 60, cs % 100))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("djsugar-lyrics-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn lyrics_with_the_songs_file_name_are_found_first() {
        let d = folder("name");
        std::fs::write(d.join("Song One.lrc"), "[00:01.00]hi").unwrap();
        std::fs::write(d.join("Someone - Song.txt"), "plain").unwrap();
        let got = read_in(&d, Path::new("/music/song one.mp3"), "Someone", "Song");
        assert_eq!(got.as_deref(), Some("[00:01.00]hi"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn lyrics_are_found_by_artist_and_title_in_the_name_or_the_tags() {
        let d = folder("tags");
        std::fs::write(d.join("Someone - Song.txt"), "plain").unwrap();
        std::fs::write(d.join("x.lrc"), "[ar:Other]\n[ti:Tune!]\n[00:02.00]<00:02.00>la").unwrap();
        assert_eq!(read_in(&d, Path::new("a.flac"), "Someone", "Song").as_deref(), Some("plain"));
        assert!(read_in(&d, Path::new("b.flac"), "other", "tune").unwrap().contains("<00:02.00>la"));
        assert_eq!(read_in(&d, Path::new("c.flac"), "Nobody", "Else"), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn captions_become_timed_lines() {
        let srt =
            "1\r\n00:00:01,500 --> 00:00:03,000\r\nfirst\r\nline\r\n\r\n2\r\n00:01:02,250 --> 00:01:04,000\r\nnext\r\n";
        assert_eq!(from_captions(srt), "[00:01.50]first line\n[01:02.25]next\n");
        let vtt = "WEBVTT\n\n00:05.000 --> 00:06.000\nsung\n";
        assert_eq!(from_captions(vtt), "[00:05.00]sung\n");
    }

    #[test]
    fn kept_lyrics_are_written_as_the_songs_lrc() {
        let d = folder("write");
        write_in(&d, Path::new("/m/Tune.opus"), "[00:01.00]x");
        assert_eq!(std::fs::read_to_string(d.join("Tune.lrc")).unwrap(), "[00:01.00]x");
        let _ = std::fs::remove_dir_all(&d);
    }
}
