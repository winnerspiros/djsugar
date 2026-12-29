//! The song's melody as notes to sing against: taken from the vocal stem's pitch track (or read from a song
//! file), each note a start, a length, a whole-semitone pitch and its kind, grouped into the lyric lines.

use std::path::Path;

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

/// The shortest note kept, and the shortest loud run without pitch taken as rap, in seconds.
const SHORTEST: f64 = 0.08;
const RAP_SHORTEST: f64 = 0.15;
/// Frames each side a pitch is smoothed over: about a vibrato cycle, so a note settles on its middle.
const SMOOTH: usize = 8;
/// Semitones the smoothed pitch must leave a note by before the next begins.
const LEAVE: f32 = 0.7;
/// Voiceless frames bridged between two close pitches (a consonant inside a phrase).
const BRIDGE: usize = 3;
/// A gap this long between voiced runs starts a new line when no lyrics say where lines go.
const LINE_GAP: f64 = 1.2;
/// The share of the longest steady notes made golden in a melody taken from the stem.
const GOLDEN_SHARE: f64 = 0.08;
/// Of the stem's loud level, the share a run with no pitch must reach to be taken as rap.
const RAP_LEVEL: f32 = 0.35;
/// The melody kept beside the stems; the name carries the format's version.
const KEPT: &str = "tune-1.txt";

/// A melody worked out from a vocal stem: its notes and how far the song is tuned off concert pitch.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tune {
    pub notes: Vec<Note>,
    /// Semitones off A440 (-0.5 to 0.5): the sung targets lie this far from the notes' semitones.
    pub tuning: f32,
}

/// How far the voiced frames sit off whole semitones overall: the circular mean of their cents.
fn tuning_of(track: &[Option<f32>]) -> f32 {
    let (mut x, mut y) = (0f64, 0f64);
    for m in track.iter().flatten() {
        let a = f64::from(m - m.round()) * std::f64::consts::TAU;
        (x, y) = (x + a.cos(), y + a.sin());
    }
    if x == 0.0 && y == 0.0 { 0.0 } else { (y.atan2(x) / std::f64::consts::TAU) as f32 }
}

fn median(v: &mut [f32]) -> f32 {
    v.sort_by(f32::total_cmp);
    v[v.len() / 2]
}

/// Fills short voiceless gaps between two pitches less than a semitone apart.
fn bridge(p: &mut [Option<f32>]) {
    let mut i = 1;
    while i < p.len() {
        if p[i].is_some() || p[i - 1].is_none() {
            i += 1;
            continue;
        }
        let end = (i..p.len()).find(|&j| p[j].is_some()).unwrap_or(p.len());
        if let (Some(a), Some(b)) = (p[i - 1], p.get(end).copied().flatten())
            && end - i <= BRIDGE
            && (a - b).abs() < 1.0
        {
            for (k, x) in p[i..end].iter_mut().enumerate() {
                *x = Some(a + (b - a) * (k + 1) as f32 / (end - i + 1) as f32);
            }
        }
        i = end + 1;
    }
}

/// Notes of one voiced run starting at frame `offset`: (first frame, end frame, MIDI pitch).
fn segment(raw: &[f32], offset: usize, out: &mut Vec<(usize, usize, i32)>) {
    let shortest = (SHORTEST * f64::from(pitch::RATE) / pitch::HOP as f64).round() as usize;
    let mut win = Vec::with_capacity(SMOOTH * 2 + 1);
    let mut pieces: Vec<(usize, usize, i32)> = Vec::new();
    for i in 0..raw.len() {
        win.clear();
        win.extend_from_slice(&raw[i.saturating_sub(SMOOTH)..(i + SMOOTH + 1).min(raw.len())]);
        let m = median(&mut win);
        match pieces.last_mut() {
            Some(last) if (m - last.2 as f32).abs() <= LEAVE => last.1 = i + 1,
            _ => pieces.push((i, i + 1, m.round() as i32)),
        }
    }
    // A short piece an octave off its neighbour is the tracker's slip: moved back before folding.
    for i in 1..pieces.len() {
        let jump = pieces[i].2 - pieces[i - 1].2;
        if (11..=13).contains(&jump.abs()) && pieces[i].1 - pieces[i].0 < shortest * 3 {
            pieces[i].2 -= 12 * jump.signum();
        }
    }
    // Short pieces (glides, scoops) join the neighbour nearer in pitch; equal neighbours become one.
    while let Some(i) =
        (0..pieces.len()).filter(|&i| pieces[i].1 - pieces[i].0 < shortest).min_by_key(|&i| pieces[i].1 - pieces[i].0)
    {
        let near = |j: usize| (pieces[j].2 - pieces[i].2).abs();
        let into = match (i.checked_sub(1), (i + 1 < pieces.len()).then_some(i + 1)) {
            (Some(a), Some(b)) => {
                if near(a) <= near(b) {
                    a
                } else {
                    b
                }
            }
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => return,
        };
        let (from, to) = (pieces[i].0.min(pieces[into].0), pieces[i].1.max(pieces[into].1));
        pieces[into].0 = from;
        pieces[into].1 = to;
        pieces.remove(i);
    }
    pieces.dedup_by(|b, a| {
        let same = a.2 == b.2;
        if same {
            a.1 = b.1;
        }
        same
    });
    for (a, b, label) in pieces {
        win.clear();
        win.extend_from_slice(&raw[a..b]);
        let m = median(&mut win).round() as i32;
        // The raw middle may sit on the other side of the half step; the label decided the note.
        let pitch = if (m - label).abs() <= 1 { m } else { label };
        out.push((offset + a, offset + b, pitch));
    }
}

/// The melody of a pitch track (one entry per [`pitch::HOP`]) with its frames' levels: notes held through
/// vibrato, glides folded into the notes they join, loud runs with no pitch kept as rap, a few made golden.
pub fn tune(track: &[Option<f32>], levels: &[f32]) -> Tune {
    let tuning = tuning_of(track);
    let mut p: Vec<Option<f32>> = track.iter().map(|m| m.map(|m| m - tuning)).collect();
    bridge(&mut p);
    let mut runs = Vec::new();
    let mut i = 0;
    while i < p.len() {
        let from = i;
        let raw: Vec<f32> = p[i..].iter().map_while(|m| *m).collect();
        i += raw.len().max(1);
        if !raw.is_empty() {
            segment(&raw, from, &mut runs);
        }
    }
    let step = pitch::HOP as f64 / f64::from(pitch::RATE);
    let at = |f: usize| pitch::frame_seconds(f as u64) - step * 0.5;
    let mut notes: Vec<Note> = runs
        .into_iter()
        .map(|(a, b, pitch)| Note { start: at(a), length: (b - a) as f64 * step, pitch, ..Note::default() })
        .collect();
    gild(&mut notes);
    // Rap: unvoiced frames as loud as singing, in runs long enough to be words.
    let mut loud: Vec<f32> = levels.iter().copied().filter(|&l| l > 0.004).collect();
    if !loud.is_empty() {
        loud.sort_by(f32::total_cmp);
        let bar = loud[loud.len() * 9 / 10] * RAP_LEVEL;
        let spoken = |f: usize| p.get(f).is_some_and(Option::is_none) && levels.get(f).is_some_and(|&l| l > bar);
        let mut f = 0;
        while f < levels.len() {
            let n = (f..levels.len()).take_while(|&g| spoken(g)).count();
            if n as f64 * step >= RAP_SHORTEST {
                let pitch = notes.iter().rev().find(|x| x.start < at(f)).map_or(60, |x| x.pitch);
                notes.push(Note { start: at(f), length: n as f64 * step, pitch, kind: Kind::Rap, text: String::new() });
            }
            f += n.max(1);
        }
        notes.sort_by(|a, b| a.start.total_cmp(&b.start));
    }
    Tune { notes, tuning }
}

/// Makes the longest sung notes golden, as a song file marks its showpiece notes.
pub fn gild(notes: &mut [Note]) {
    let count = ((notes.len() as f64 * GOLDEN_SHARE).round() as usize).min(notes.len());
    let mut order: Vec<usize> = (0..notes.len()).filter(|&i| notes[i].kind == Kind::Normal).collect();
    order.sort_by(|&a, &b| notes[b].length.total_cmp(&notes[a].length));
    for &i in order.iter().take(count) {
        notes[i].kind = Kind::Golden;
    }
}

/// Lines from notes: split where the singing pauses; rap runs need words to be told from noise.
pub fn lines(notes: Vec<Note>) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for n in notes.into_iter().filter(|n| n.kind != Kind::Rap) {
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
            let under = |n: &&Note| n.start < *to && n.end() > *from;
            for n in notes.iter().filter(under).filter(|n| n.kind != Kind::Rap) {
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
                // No pitch under the word: rap when the stem was loud there (rhythm only), else not scored.
                let rap = notes.iter().filter(under).any(|n| n.kind == Kind::Rap);
                line.notes.push(Note {
                    start: *from,
                    length: (to - from).max(SHORTEST),
                    pitch: line.notes.last().map_or(60, |n| n.pitch),
                    kind: if rap { Kind::Rap } else { Kind::Free },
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

/// The whole melody of a vocal stem at `rate`; `progress` hears the share done.
pub fn from_stem(vocal: &[f32], rate: u32, progress: &mut dyn FnMut(f32)) -> Tune {
    let (track, levels) = pitch::take(vocal, rate, progress);
    tune(&track, &levels)
}

fn write(t: &Tune, file: &Path) -> std::io::Result<()> {
    let mut s = format!("tuning {:.3}\n", t.tuning);
    for n in &t.notes {
        let kind = match n.kind {
            Kind::Normal => 'n',
            Kind::Golden => 'g',
            Kind::Free => 'f',
            Kind::Rap => 'r',
        };
        s += &format!("{:.3} {:.3} {} {kind}\n", n.start, n.length, n.pitch);
    }
    std::fs::write(file, s)
}

fn read(file: &Path) -> Option<Tune> {
    let text = std::fs::read_to_string(file).ok()?;
    let mut rows = text.lines();
    let tuning = rows.next()?.strip_prefix("tuning ")?.parse().ok()?;
    let note = |row: &str| {
        let mut w = row.split(' ');
        Some(Note {
            start: w.next()?.parse().ok()?,
            length: w.next()?.parse().ok()?,
            pitch: w.next()?.parse().ok()?,
            kind: match w.next()? {
                "g" => Kind::Golden,
                "f" => Kind::Free,
                "r" => Kind::Rap,
                _ => Kind::Normal,
            },
            text: String::new(),
        })
    };
    Some(Tune { notes: rows.map(note).collect::<Option<_>>()?, tuning })
}

/// The melody of a track: read from beside its kept stems, or worked out from its vocal stem (the deck's
/// `audio` when its stems are in, else the kept files) and kept there once the stems are on disk.
pub fn of_track(path: &Path, audio: Option<&crate::Audio>, progress: &mut dyn FnMut(f32)) -> Result<Tune, String> {
    let path = crate::cache::replaced(path);
    let on_disk = matches!(crate::stems::find(&path), Some(crate::stems::StemSource::Files(ref f)) if f.len() == 4);
    let file = crate::cache::stems_dir(&path).map(|d| d.join(KEPT)).filter(|_| on_disk);
    if let Some(t) = file.as_deref().and_then(read) {
        progress(1.0);
        return Ok(t);
    }
    let held = audio.and_then(|a| {
        let s = a.stems()?;
        Some((s.vocal(|i| a.frame(i))?, s.sample_rate))
    });
    let t = match held {
        Some((vocal, rate)) => from_stem(&vocal, rate, progress),
        None if on_disk => from_stem(&crate::word_timing::vocals(&path)?, djsugar_asr::ctc::RATE as u32, progress),
        None => return Err("The song's stems are not ready yet".into()),
    };
    if let Some(f) = file {
        let _ = write(&t, &f);
    }
    Ok(t)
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

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_sung_phrase_becomes_its_notes() {
        let take = sung(&[(261.63, 0.4), (293.66, 0.4), (329.63, 0.8), (0.0, 0.5), (392.0, 0.4)], 48_000);
        let n = from_stem(&take, 48_000, &mut |_| {}).notes;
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

    /// A voice singing `notes` (start, end, MIDI) `tuning` semitones off A440: five overtones, vibrato on
    /// held notes, 60 ms glides where notes touch, and a little noise.
    fn voice(notes: &[(f64, f64, i32)], tuning: f64, rate: u32) -> Vec<f32> {
        let end = notes.last().map_or(0.0, |n| n.1) + 0.5;
        let (mut phase, mut seed) = (0f64, 7u32);
        let at = |t: f64| notes.iter().position(|n| t >= n.0 && t < n.1);
        let glide = 0.03;
        (0..(end * f64::from(rate)) as usize)
            .map(|i| {
                let t = i as f64 / f64::from(rate);
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let hiss = ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.01;
                let Some(k) = at(t) else { return hiss };
                let (from, to, m) = notes[k];
                let mut pitch = f64::from(m);
                let before = k.checked_sub(1).map(|j| notes[j]).filter(|p| (p.1 - from).abs() < 1e-9);
                let after = notes.get(k + 1).copied().filter(|n| (n.0 - to).abs() < 1e-9);
                match (before, after) {
                    (Some(p), _) if t - from < glide => {
                        pitch += (f64::from(p.2) - pitch) * (0.5 - (t - from) / glide * 0.5)
                    }
                    (_, Some(n)) if to - t < glide => {
                        pitch += (f64::from(n.2) - pitch) * (0.5 - (to - t) / glide * 0.5)
                    }
                    _ => {}
                }
                if to - from > 0.4 && t - from > 0.15 {
                    pitch += 0.35 * (std::f64::consts::TAU * 5.5 * (t - from)).sin();
                }
                phase += std::f64::consts::TAU * 440.0 * 2f64.powf((pitch + tuning - 69.0) / 12.0) / f64::from(rate);
                let edge = |d: f64| (d / 0.02).min(1.0);
                let env = if before.is_some() { 1.0 } else { edge(t - from) }
                    * if after.is_some() { 1.0 } else { edge(to - t) };
                let w = [0.5, 0.3, 0.2, 0.12, 0.06];
                let x: f64 = w.iter().enumerate().map(|(h, a)| a * ((h + 1) as f64 * phase).sin()).sum();
                (x * env * 0.5) as f32 + hiss
            })
            .collect()
    }

    const TRUTH: [(f64, f64, i32); 12] = [
        (0.5, 0.9, 60),
        (0.9, 1.3, 62),
        (1.3, 2.1, 64),
        (2.5, 2.8, 67),
        (2.8, 3.0, 65),
        (3.0, 3.8, 64),
        (4.2, 4.9, 57),
        (4.9, 5.6, 69),
        (5.9, 6.9, 71),
        (6.9, 7.2, 67),
        (7.5, 7.8, 55),
        (7.8, 8.6, 60),
    ];

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_synthetic_voice_gives_back_its_melody() {
        let rate = 44_100;
        let mut said = 0.0;
        let t = from_stem(&voice(&TRUTH, 0.25, rate), rate, &mut |p| said = p);
        assert!((said - 1.0).abs() < 1e-6, "progress ends at one: {said}");
        assert!((t.tuning - 0.25).abs() < 0.05, "tuning {}", t.tuning);
        let sung: Vec<&Note> = t.notes.iter().filter(|n| n.kind != Kind::Rap).collect();
        assert_eq!(sung.len(), TRUTH.len(), "{:?}", t.notes);
        let (mut on, mut off, mut semis) = (0f64, 0f64, 0i32);
        for (n, &(from, to, m)) in sung.iter().zip(&TRUTH) {
            on = on.max((n.start - from).abs());
            off = off.max((n.end() - to).abs());
            semis = semis.max((n.pitch - m).abs());
        }
        println!(
            "synthetic voice: worst onset {:.0} ms, offset {:.0} ms, pitch {semis} semitones",
            on * 1e3,
            off * 1e3
        );
        assert!(semis == 0 && on <= 0.05 && off <= 0.05, "{on} {off} {semis}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn an_octave_low_singer_scores_on_the_found_tune_and_silence_does_not() {
        use super::super::score::{Level, MOST, Scorer};
        let rate = 48_000;
        let t = from_stem(&voice(&TRUTH, 0.25, rate), rate, &mut |_| {});
        let low: Vec<(f64, f64, i32)> = TRUTH.iter().map(|&(a, b, m)| (a, b, m - 12)).collect();
        let sing = |take: &[f32]| {
            let mut s = Scorer::new(lines(t.notes.clone()), Level::Medium);
            s.tuning = t.tuning;
            let mut live = pitch::Live::new(rate);
            for chunk in take.chunks(480) {
                live.push(chunk, |n, m, _| {
                    s.frame(pitch::frame_seconds(n), m);
                });
            }
            s.totals().points
        };
        let points = sing(&voice(&low, 0.25, rate));
        println!("an octave low: {points} of {MOST}");
        assert!(points > 8_000.0, "{points}");
        assert_eq!(sing(&vec![0.0; rate as usize * 9]), 0.0);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn loud_words_without_pitch_are_rap_and_the_tune_is_kept() {
        let rate = 16_000;
        let mut take = voice(&[(0.3, 0.8, 62)], 0.0, rate);
        let mut seed = 3u32;
        take.extend((0..rate / 2).map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.6
        }));
        let t = from_stem(&take, rate, &mut |_| {});
        let rap = t.notes.iter().find(|n| n.kind == Kind::Rap).expect("a rap run");
        assert!((rap.start - 1.3).abs() < 0.06 && rap.pitch == 62, "{rap:?}");
        let l = words_on(&t.notes, &[vec![(0.3, 0.8, "sung".into()), (1.35, 1.7, "said".into())]]);
        let kinds: Vec<Kind> = l[0].notes.iter().map(|n| n.kind).collect();
        assert_eq!(kinds, vec![Kind::Normal, Kind::Rap]);
        assert!(lines(t.notes.clone()).iter().flat_map(|l| &l.notes).all(|n| n.kind != Kind::Rap));
        let file = std::env::temp_dir().join(format!("djsugar-tune-{}.txt", std::process::id()));
        write(&t, &file).expect("written");
        let back = read(&file).expect("read back");
        let _ = std::fs::remove_file(&file);
        assert_eq!(back.notes.len(), t.notes.len());
        assert!(
            back.notes
                .iter()
                .zip(&t.notes)
                .all(|(a, b)| a.pitch == b.pitch && a.kind == b.kind && (a.start - b.start).abs() < 1e-3)
        );
    }
}
