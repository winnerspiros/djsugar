//! Song files in the common karaoke text format: `#KEY:value` headers, then one note per line
//! (`: start length pitch syllable`, `*` golden, `F` freestyle, `R`/`G` rap), `- beat` line breaks, `P1`/`P2`
//! singers in a duet and `E` at the end. Beats are quarter-beats of `#BPM`, offset by `#GAP` milliseconds.

use super::melody::{Kind, Line, Note};

/// A song file read: its headers and each singer's lines in seconds.
#[derive(Clone, Debug, Default)]
pub struct Song {
    pub title: String,
    pub artist: String,
    /// The audio file named, beside the song file.
    pub audio: String,
    pub video: String,
    pub language: String,
    /// One list of lines per singer: one for a solo song, two for a duet.
    pub parts: Vec<Vec<Line>>,
}

/// The pitch the format's 0 stands for (C4 in MIDI).
const MIDDLE: i32 = 60;

fn number(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").parse().ok()
}

/// Reads a song file's text. Lines it cannot read are passed over, as players of the format do.
pub fn parse(text: &str) -> Result<Song, String> {
    let mut song = Song::default();
    let (mut bpm, mut gap, mut relative) = (0.0f64, 0.0f64, false);
    let mut part = 0usize;
    let mut base = 0.0f64;
    let mut parts: Vec<Vec<Line>> = vec![vec![Line::default()]];
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        let Some(first) = line.chars().next() else { continue };
        if first == '#' {
            let (key, value) = line[1..].split_once(':').unwrap_or((&line[1..], ""));
            let value = value.trim().to_string();
            match key.trim().to_ascii_uppercase().as_str() {
                "TITLE" => song.title = value,
                "ARTIST" => song.artist = value,
                "MP3" | "AUDIO" => song.audio = value,
                "VIDEO" => song.video = value,
                "LANGUAGE" => song.language = value,
                "BPM" => bpm = number(&value).unwrap_or(0.0),
                "GAP" => gap = number(&value).unwrap_or(0.0),
                "RELATIVE" => relative = value.eq_ignore_ascii_case("yes"),
                _ => {}
            }
            continue;
        }
        if bpm <= 0.0 {
            return Err("The song file names no BPM".into());
        }
        // Each beat is a quarter of a BPM beat.
        let beat = 60.0 / (bpm * 4.0);
        let at = |b: f64| gap / 1000.0 + b * beat;
        match first {
            'E' => break,
            'P' => {
                part = line[1..].trim().parse::<usize>().unwrap_or(1).saturating_sub(1).min(7);
                while parts.len() <= part {
                    parts.push(vec![Line::default()]);
                }
                base = 0.0;
            }
            '-' => {
                let mut fields = line[1..].split_whitespace();
                let first_beat = fields.next().and_then(number);
                if relative {
                    if let (Some(f), second) = (first_beat, fields.next().and_then(number)) {
                        base += second.unwrap_or(f);
                    }
                }
                if parts[part].last().is_some_and(|l| !l.notes.is_empty()) {
                    parts[part].push(Line::default());
                }
            }
            ':' | '*' | 'F' | 'R' | 'G' => {
                let kind = match first {
                    '*' => Kind::Golden,
                    'F' => Kind::Free,
                    'R' | 'G' => Kind::Rap,
                    _ => Kind::Normal,
                };
                let mut rest = line[1..].trim_start();
                let mut field = || {
                    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                    let value = number(&rest[..end]);
                    rest = rest[end..].strip_prefix(' ').unwrap_or(&rest[end..]);
                    value
                };
                let (Some(start), Some(length), Some(pitch)) = (field(), field(), field()) else { continue };
                let start = start + base;
                parts[part].last_mut().expect("a line").notes.push(Note {
                    start: at(start),
                    length: length * beat,
                    pitch: MIDDLE + pitch as i32,
                    kind,
                    text: rest.to_string(),
                });
            }
            _ => {}
        }
    }
    for p in &mut parts {
        p.retain(|l| !l.notes.is_empty());
    }
    parts.retain(|p| !p.is_empty());
    if parts.is_empty() {
        return Err("The song file has no notes".into());
    }
    song.parts = parts;
    Ok(song)
}

/// Reads a song file from disk; the old files are often in Latin-1, read as such when they are not UTF-8.
pub fn read(path: &std::path::Path) -> Result<Song, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        Err(e) => e.into_bytes().iter().map(|&b| char::from(b)).collect(),
    };
    parse(text.trim_start_matches('\u{feff}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOLO: &str = "#TITLE:Little Song\n#ARTIST:Someone\n#MP3:song.mp3\n#BPM:300\n#GAP:1000\n\
: 0 4 0 Sun\n: 4 4 2 ny\n* 8 8 4  world\n- 18\nF 20 4 0 hey\nR 24 2 0 yo\nE\n";

    #[test]
    fn a_solo_song_reads_into_lines_in_seconds() {
        let s = parse(SOLO).expect("reads");
        assert_eq!((s.title.as_str(), s.artist.as_str(), s.audio.as_str()), ("Little Song", "Someone", "song.mp3"));
        assert_eq!(s.parts.len(), 1);
        let l = &s.parts[0];
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].text(), "Sunny world");
        // A beat is 60 / (300 * 4) = 0.05 s, after a gap of one second.
        assert!((l[0].notes[1].start - 1.2).abs() < 1e-9);
        assert!((l[0].notes[2].length - 0.4).abs() < 1e-9);
        assert_eq!(l[0].notes[2].pitch, 64);
        assert_eq!(l[0].notes[2].kind, Kind::Golden);
        assert_eq!(l[1].notes[0].kind, Kind::Free);
        assert_eq!(l[1].notes[1].kind, Kind::Rap);
    }

    #[test]
    fn a_duet_gives_each_singer_their_part() {
        let s = parse("#BPM:200\nP1\n: 0 2 0 a\n- 4\n: 6 2 1 b\nP2\n: 2 2 5 c\nE").expect("reads");
        assert_eq!(s.parts.len(), 2);
        assert_eq!(s.parts[0].len(), 2);
        assert_eq!(s.parts[1][0].notes[0].pitch, 65);
    }

    #[test]
    fn relative_beats_count_from_each_line_break() {
        let s = parse("#BPM:60\n#RELATIVE:yes\n: 0 2 0 a\n- 4 4\n: 0 2 0 b\nE").expect("reads");
        assert!((s.parts[0][1].notes[0].start - 1.0).abs() < 1e-9, "{}", s.parts[0][1].notes[0].start);
    }

    #[test]
    fn a_file_without_a_tempo_or_notes_is_refused() {
        assert!(parse("#TITLE:x\n: 0 1 0 a").is_err());
        assert!(parse("#BPM:100\nE").is_err());
    }
}
