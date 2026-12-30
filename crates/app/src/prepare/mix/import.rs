//! Sets and mixes from other files: playlists any DJ app or player writes (as sets, for a ready mix to be built
//! from), a cue sheet of a recorded mix (as a mix of its file, a marker per song), and a bundle (see `bundle`).

use std::path::Path;

use super::{Clip, Lane, Marker, Mix, SongClip, Span};
use crate::prepare::set::{Set, Song};

/// The sets in a playlist or a DJ app's library file: one per list it holds, or one of all its songs when it holds
/// none. An M3U8 this app wrote keeps its plans.
pub fn sets(path: &Path) -> Result<Vec<Set>, String> {
    let format =
        sugar_interop::Format::of(path).ok_or_else(|| format!("{} is no playlist this app reads", path.display()))?;
    if format == sugar_interop::Format::M3u {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if text.contains("#DJSUGAR-SET") {
            let mut set = crate::prepare::set::from_m3u8(&text);
            let dir = path.parent().unwrap_or(Path::new(""));
            for s in &mut set.songs {
                if Path::new(&s.path).is_relative() {
                    s.path = dir.join(&s.path).to_string_lossy().to_string();
                }
            }
            return Ok(vec![set]);
        }
    }
    let lib = sugar_interop::read(format, path, sugar_interop::Want { file_tags: false })?;
    let song = |k: usize| {
        let t = &lib.tracks[k];
        Song::new(&t.path.to_string_lossy(), &t.artist, &t.title)
    };
    let mut out: Vec<Set> = lib
        .lists
        .iter()
        .filter(|l| !l.tracks.is_empty())
        .map(|l| Set {
            songs: l.tracks.iter().filter(|&&k| k < lib.tracks.len()).map(|&k| song(k)).collect(),
            ..Set::new(&l.full_name())
        })
        .collect();
    if out.is_empty() && !lib.tracks.is_empty() {
        let name = path.file_stem().map_or("Imported".into(), |n| n.to_string_lossy().to_string());
        out.push(Set { songs: (0..lib.tracks.len()).map(song).collect(), ..Set::new(&name) });
    }
    if out.is_empty() {
        return Err(format!("{} holds no songs", path.display()));
    }
    Ok(out)
}

/// `"mm:ss:ff"` (75 frames a second) as seconds.
fn cue_time(s: &str) -> Option<f64> {
    let mut f = s.trim().split(':').map(|x| x.parse::<f64>().ok());
    let (m, s, fr) = (f.next()??, f.next()??, f.next().flatten().unwrap_or(0.0));
    Some(m * 60.0 + s + fr / 75.0)
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    s.strip_prefix('"')
        .and_then(|x| x.rsplit_once('"'))
        .map_or(s.split_whitespace().next().unwrap_or(""), |x| x.0)
        .to_string()
}

/// A cue sheet as a mix: each song from its index to the next, one after another on one lane at their own speed,
/// a marker naming each. Files are found beside the sheet (`dir`). Its seconds are the sheet's.
pub fn cue_sheet(text: &str, dir: &Path, bpm: f32) -> Mix {
    struct Track {
        file: String,
        performer: String,
        title: String,
        at: f64,
    }
    let mut mix = Mix::new("Imported", bpm);
    let (mut file, mut performer) = (String::new(), String::new());
    let mut tracks: Vec<Track> = Vec::new();
    for line in text.lines() {
        let l = line.trim();
        let (word, rest) = l.split_once(' ').unwrap_or((l, ""));
        match word {
            "TITLE" if tracks.is_empty() => mix.name = unquote(rest),
            "PERFORMER" if tracks.is_empty() => performer = unquote(rest),
            "PERFORMER" => tracks.last_mut().iter_mut().for_each(|t| t.performer = unquote(rest)),
            "FILE" => file = unquote(rest),
            "TRACK" => {
                tracks.push(Track { file: file.clone(), performer: performer.clone(), title: String::new(), at: 0.0 })
            }
            "TITLE" => tracks.last_mut().iter_mut().for_each(|t| t.title = unquote(rest)),
            "INDEX" => {
                let (n, t) = rest.split_once(' ').unwrap_or(("", ""));
                if n == "01"
                    && let (Some(tr), Some(at)) = (tracks.last_mut(), cue_time(t))
                {
                    tr.at = at;
                }
            }
            _ => {}
        }
    }
    let mut lane = Lane { name: "songs".into(), ..Lane::default() };
    let mut bar = 0.0;
    for (k, t) in tracks.iter().enumerate() {
        let path = if Path::new(&t.file).is_absolute() {
            t.file.clone()
        } else {
            dir.join(&t.file).to_string_lossy().to_string()
        };
        let next = tracks.get(k + 1).filter(|n| n.file == t.file).map(|n| n.at);
        let end = next.unwrap_or_else(|| sugar_decode::seconds(Path::new(&path)).unwrap_or(t.at + 300.0));
        if end <= t.at {
            continue;
        }
        let mut c = SongClip::new(&path, &t.performer, &t.title, Span::Seconds(t.at, end), bar);
        c.matched = false;
        mix.markers.push(Marker { bar, text: format!("{} - {}", t.performer, t.title) });
        bar = mix.bar_at(mix.seconds(bar) + end - t.at);
        lane.clips.push(Clip::Song(c));
    }
    mix.lanes.push(lane);
    mix
}
