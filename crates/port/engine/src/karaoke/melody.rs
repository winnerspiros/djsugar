//! The song's melody as notes to sing against: taken from the vocal stem's pitch track (or read from a song
//! file), each note a start, a length, a whole-semitone pitch and its kind, grouped into the lyric lines.

use super::pitch;

/// How a note counts: plain, golden (worth double), freestyle (not scored) or rap (rhythm only).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Normal,
    Golden,
    Free,
    Rap,
}

/// A note of the melody: seconds into the song, MIDI pitch, and the syllable sung on it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub start: f64,
    pub length: f64,
    pub pitch: i32,
    pub kind: Kind,
    pub text: String,
}

impl Note {
    pub fn end(&self) -> f64 {
        self.start + self.length
    }
}

/// A line of the song: its notes, shown and scored together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub notes: Vec<Note>,
}

impl Line {
    pub fn start(&self) -> f64 {
        self.notes.first().map_or(0.0, |n| n.start)
    }

    pub fn end(&self) -> f64 {
        self.notes.last().map_or(0.0, Note::end)
    }

    pub fn text(&self) -> String {
        self.notes.iter().map(|n| n.text.as_str()).collect()
    }
}

/// The shortest note kept, in seconds; a held pitch drifting less than this many semitones stays one note.
const SHORTEST: f64 = 0.08;
const DRIFT: f32 = 0.6;
/// A gap this long between voiced runs starts a new line when no lyrics say where lines go.
const LINE_GAP: f64 = 1.2;
/// The share of the longest steady notes made golden in a melody taken from the stem.
const GOLDEN_SHARE: f64 = 0.08;

/// Notes from a pitch track (one entry per [`pitch::HOP`]): runs of steady pitch, rounded to semitones by
/// their median, with short wobbles folded into their neighbours.
pub fn notes(track: &[Option<f32>]) -> Vec<Note> {
    let step = pitch::HOP as f64 / f64::from(pitch::RATE);
    let mut out: Vec<Note> = Vec::new();
    let mut run: Vec<f32> = Vec::new();
    let mut start = 0usize;
    let close = |run: &mut Vec<f32>, start: usize, end: usize, out: &mut Vec<Note>| {
        if run.is_empty() {
            return;
        }
        let length = (end - start) as f64 * step;
        if length >= SHORTEST {
            let mut sorted = run.clone();
            sorted.sort_by(f32::total_cmp);
            let pitch = sorted[sorted.len() / 2].round() as i32;
            let start = start as f64 * step;
            match out.last_mut() {
                // The same pitch straight after (a wobble cut it): one note.
                Some(last) if last.pitch == pitch && start - last.end() < step * 3.0 => {
                    last.length = start + length - last.start;
                }
                _ => out.push(Note { start, length, pitch, kind: Kind::Normal, text: String::new() }),
            }
        }
        run.clear();
    };
    for (i, p) in track.iter().enumerate() {
        match p {
            Some(m) => {
                let centre = if run.is_empty() { *m } else { run.iter().sum::<f32>() / run.len() as f32 };
                if !run.is_empty() && (m - centre).abs() > DRIFT {
                    close(&mut run, start, i, &mut out);
                }
                if run.is_empty() {
                    start = i;
                }
                run.push(*m);
            }
            None => close(&mut run, start, i, &mut out),
        }
    }
    close(&mut run, start, track.len(), &mut out);
    out
}

/// Makes the longest notes golden, as a song file marks its showpiece notes.
pub fn gild(notes: &mut [Note]) {
    let count = ((notes.len() as f64 * GOLDEN_SHARE).round() as usize).min(notes.len());
    let mut order: Vec<usize> = (0..notes.len()).collect();
    order.sort_by(|&a, &b| notes[b].length.total_cmp(&notes[a].length));
    for &i in &order[..count] {
        notes[i].kind = Kind::Golden;
    }
}

/// Lines from notes: split where the singing pauses.
pub fn lines(notes: Vec<Note>) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for n in notes {
        match out.last_mut() {
            Some(l) if n.start - l.end() < LINE_GAP => l.notes.push(n),
            _ => out.push(Line { notes: vec![n] }),
        }
    }
    out
}

/// Lays word times (seconds, from timed lyrics) over the melody: each word takes the notes inside its span,
/// the first note carrying the word and the rest sung on as held syllables; lines follow the lyric lines.
pub fn words_on(notes: &[Note], lyric_lines: &[Vec<(f64, f64, String)>]) -> Vec<Line> {
    let mut out = Vec::new();
    for words in lyric_lines {
        let mut line = Line::default();
        for (from, to, word) in words {
            let mut first = true;
            for n in notes.iter().filter(|n| n.start < *to && n.end() > *from) {
                let start = n.start.max(*from);
                let end = n.end().min(*to);
                if end - start < SHORTEST * 0.5 {
                    continue;
                }
                let text = if first { format!("{word} ") } else { "~".to_string() };
                line.notes.push(Note { start, length: end - start, pitch: n.pitch, kind: n.kind, text });
                first = false;
            }
            if first {
                // No melody under the word (spoken, or the stem was quiet): a free note, shown but not scored.
                line.notes.push(Note {
                    start: *from,
                    length: (to - from).max(SHORTEST),
                    pitch: line.notes.last().map_or(60, |n| n.pitch),
                    kind: Kind::Free,
                    text: format!("{word} "),
                });
            }
        }
        if !line.notes.is_empty() {
            out.push(line);
        }
    }
    out
}

/// The whole melody of a vocal stem at `rate`: notes, a few made golden, in lines.
pub fn from_stem(vocal: &[f32], rate: u32) -> Vec<Note> {
    let mut n = notes(&pitch::track(vocal, rate));
    gild(&mut n);
    n
}

/// The melody of a track from its kept vocal stem; an error when the track has not been split into stems yet.
pub fn of_track(path: &std::path::Path) -> Result<Vec<Note>, String> {
    let kept = crate::stems::find(&crate::cache::replaced(path));
    if !matches!(kept, Some(crate::stems::StemSource::Files(ref f)) if f.len() == 4) {
        return Err("The song's stems are not ready yet".into());
    }
    let vocal = crate::word_timing::vocals(path)?;
    Ok(from_stem(&vocal, djsugar_asr::ctc::RATE as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sung(parts: &[(f32, f32)], rate: u32) -> Vec<f32> {
        let mut out = Vec::new();
        for &(hz, secs) in parts {
            let n = (secs * rate as f32) as usize;
            out.extend((0..n).map(|i| {
                if hz == 0.0 {
                    0.0
                } else {
                    let w = std::f32::consts::TAU * hz * i as f32 / rate as f32;
                    0.3 * w.sin() + 0.15 * (2.0 * w).sin()
                }
            }));
        }
        out
    }

    #[test]
    fn a_sung_phrase_becomes_its_notes() {
        let take = sung(&[(261.63, 0.4), (293.66, 0.4), (329.63, 0.8), (0.0, 0.5), (392.0, 0.4)], 48_000);
        let n = from_stem(&take, 48_000);
        let pitches: Vec<i32> = n.iter().map(|n| n.pitch).collect();
        assert_eq!(pitches, vec![60, 62, 64, 67]);
        assert!((n[2].length - 0.8).abs() < 0.1, "held note keeps its length: {}", n[2].length);
        assert!((n[3].start - 2.1).abs() < 0.08, "after the rest: {}", n[3].start);
        assert_eq!(n.iter().filter(|n| n.kind == Kind::Golden).count(), 0, "four notes give no golden one");
    }

    #[test]
    fn the_longest_notes_turn_golden_and_pauses_split_lines() {
        let mut n: Vec<Note> = (0..25)
            .map(|i| Note {
                start: i as f64 * 0.5,
                length: if i == 7 { 0.45 } else { 0.2 },
                pitch: 60,
                ..Note::default()
            })
            .collect();
        n.push(Note { start: 20.0, length: 0.3, pitch: 62, ..Note::default() });
        gild(&mut n);
        assert_eq!(n[7].kind, Kind::Golden);
        let l = lines(n);
        assert_eq!(l.len(), 2);
    }

    #[test]
    fn words_take_the_notes_under_them() {
        let n = vec![
            Note { start: 1.0, length: 0.3, pitch: 60, ..Note::default() },
            Note { start: 1.3, length: 0.3, pitch: 62, ..Note::default() },
            Note { start: 1.7, length: 0.4, pitch: 64, ..Note::default() },
        ];
        let words =
            vec![vec![(1.0, 1.6, "hello".to_string()), (1.7, 2.1, "you".to_string()), (2.5, 2.9, "oh".to_string())]];
        let l = words_on(&n, &words);
        assert_eq!(l.len(), 1);
        let texts: Vec<&str> = l[0].notes.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(texts, vec!["hello ", "~", "you ", "oh "]);
        assert_eq!(l[0].notes[3].kind, Kind::Free);
    }
}
