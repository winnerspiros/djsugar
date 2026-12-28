//! Scoring a singer against the melody, frame by frame: pitch (any octave, within a tolerance set by the
//! level), timing (how soon each note is found), rhythm (how much of each note is voiced), golden notes worth
//! double, and a bonus for each line sung well. A perfect song is 10000 points.

use super::melody::{Kind, Line};

pub const MOST: f64 = 10_000.0;
/// Of the most points, what the line bonus gives (the rest goes to the notes).
const LINE_BONUS: f64 = 1_000.0;
/// Seconds into a note within which finding it counts as on time.
const ON_TIME: f64 = 0.25;

/// How close a pitch must be, in semitones, for full and for any credit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    Easy,
    #[default]
    Medium,
    Hard,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Easy, Level::Medium, Level::Hard];

    fn tolerance(self) -> (f32, f32) {
        match self {
            Level::Easy => (1.5, 2.5),
            Level::Medium => (0.5, 1.5),
            Level::Hard => (0.35, 0.85),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Level::Easy => "Easy",
            Level::Medium => "Medium",
            Level::Hard => "Hard",
        }
    }
}

/// Semitones from `sung` to `target`, folded to the nearest octave (-6 to 6).
pub fn off(sung: f32, target: f32) -> f32 {
    (sung - target + 6.0).rem_euclid(12.0) - 6.0
}

#[derive(Clone, Copy, Debug, Default)]
struct Tally {
    frames: u32,
    voiced: u32,
    credit: f32,
    found: Option<f64>,
}

/// What a frame was judged: the note it fell in (line, note) and how well it was sung, 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Judged {
    pub line: usize,
    pub note: usize,
    pub credit: f32,
    /// The pitch drawn on the note's row: the sung pitch moved to the octave nearest the target.
    pub shown: f32,
}

/// The totals for the results screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Totals {
    pub points: f64,
    /// Shares, 0 to 1.
    pub pitch: f64,
    pub timing: f64,
    pub rhythm: f64,
    pub golden_hit: usize,
    pub golden: usize,
    /// Lines sung well (half or more of the line in tune).
    pub lines_good: usize,
}

impl Totals {
    /// A word for the score, from the lowest band up.
    pub fn rating(&self) -> &'static str {
        const BANDS: [(f64, &str); 7] = [
            (9_000.0, "Superstar"),
            (8_000.0, "Lead singer"),
            (6_500.0, "Rising star"),
            (5_000.0, "Hit maker"),
            (3_500.0, "Wannabe"),
            (2_000.0, "Amateur"),
            (0.0, "Tone deaf"),
        ];
        BANDS.iter().find(|b| self.points >= b.0).map_or("Tone deaf", |b| b.1)
    }
}

/// One singer's score in progress over one part's lines.
pub struct Scorer {
    lines: Vec<Line>,
    tallies: Vec<Vec<Tally>>,
    pub level: Level,
    /// Semitones the song was moved for the singer: targets move with it.
    pub key: i32,
    /// Semitones the song is tuned off A440, from its melody: the sung targets sit there.
    pub tuning: f32,
    weight: f64,
    cursor: (usize, usize),
}

fn weight(kind: Kind) -> f64 {
    match kind {
        Kind::Golden => 2.0,
        Kind::Free => 0.0,
        Kind::Normal | Kind::Rap => 1.0,
    }
}

impl Scorer {
    pub fn new(lines: Vec<Line>, level: Level) -> Self {
        let tallies = lines.iter().map(|l| vec![Tally::default(); l.notes.len()]).collect();
        let weight = lines.iter().flat_map(|l| &l.notes).map(|n| n.length * weight(n.kind)).sum();
        Self { lines, tallies, level, key: 0, tuning: 0.0, weight, cursor: (0, 0) }
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// Finds the note at `t`, moving on from the last one found (frames come in order; a jump back rewinds).
    fn find(&mut self, t: f64) -> Option<(usize, usize)> {
        let (mut l, mut n) = self.cursor;
        let before = self.lines.get(l).and_then(|line| line.notes.get(n)).is_some_and(|x| t < x.start);
        if before {
            (l, n) = (0, 0);
        }
        while let Some(line) = self.lines.get(l) {
            match line.notes.get(n) {
                Some(x) if t >= x.end() => n += 1,
                Some(x) => {
                    self.cursor = (l, n);
                    return (t >= x.start).then_some((l, n));
                }
                None => (l, n) = (l + 1, 0),
            }
        }
        self.cursor = (l, n);
        None
    }

    /// Judges a frame at song time `t` (seconds, the singer's delay already taken off) with the pitch heard.
    pub fn frame(&mut self, t: f64, sung: Option<f32>) -> Option<Judged> {
        let (l, n) = self.find(t)?;
        let note = &self.lines[l].notes[n];
        let row = (note.pitch + self.key) as f32;
        let target = row + self.tuning;
        let (full, none) = self.level.tolerance();
        let tally = &mut self.tallies[l][n];
        tally.frames += 1;
        let Some(sung) = sung else {
            return Some(Judged { line: l, note: n, credit: 0.0, shown: f32::NAN });
        };
        tally.voiced += 1;
        let miss = off(sung, target);
        let credit = match note.kind {
            Kind::Rap | Kind::Free => 1.0,
            _ => (1.0 - (miss.abs() - full) / (none - full)).clamp(0.0, 1.0),
        };
        tally.credit += credit;
        if credit >= 0.5 && tally.found.is_none() {
            tally.found = Some(t - note.start);
        }
        Some(Judged { line: l, note: n, credit, shown: row + miss })
    }

    /// Points so far, and the shares behind them, counted over the notes sung up to now.
    pub fn totals(&self) -> Totals {
        let notes_part = if self.lines.is_empty() { 0.0 } else { MOST - LINE_BONUS };
        let per_weight = if self.weight > 0.0 { notes_part / self.weight } else { 0.0 };
        let mut t = Totals::default();
        let (mut sung_weight, mut pitch, mut timing, mut rhythm, mut counted) = (0.0, 0.0, 0.0, 0.0, 0.0);
        let mut bonus = 0.0;
        for (line, tallies) in self.lines.iter().zip(&self.tallies) {
            let (mut line_weight, mut line_hit) = (0.0, 0.0);
            for (note, tally) in line.notes.iter().zip(tallies) {
                let w = note.length * weight(note.kind);
                if note.kind == Kind::Golden {
                    t.golden += 1;
                }
                if tally.frames == 0 || w == 0.0 {
                    continue;
                }
                let share = f64::from(tally.credit) / f64::from(tally.frames);
                sung_weight += w * share;
                line_weight += w;
                line_hit += w * share;
                if note.kind == Kind::Golden && share >= 0.5 {
                    t.golden_hit += 1;
                }
                pitch += share * w;
                rhythm += f64::from(tally.voiced) / f64::from(tally.frames) * w;
                timing += tally.found.map_or(0.0, |f| (1.0 - f / ON_TIME.min(note.length)).clamp(0.0, 1.0)) * w;
                counted += w;
            }
            if line_weight > 0.0 {
                let share = line_hit / line_weight;
                if share >= 0.5 {
                    t.lines_good += 1;
                }
                bonus += LINE_BONUS / self.lines.len() as f64 * ((share - 0.2) / 0.6).clamp(0.0, 1.0);
            }
        }
        t.points = (sung_weight * per_weight + bonus).round().min(MOST);
        if counted > 0.0 {
            (t.pitch, t.timing, t.rhythm) = (pitch / counted, timing / counted, rhythm / counted);
        }
        t
    }
}

#[cfg(test)]
mod tests {
    use super::super::melody::Note;
    use super::*;

    fn song() -> Vec<Line> {
        let note = |start: f64, pitch: i32, kind: Kind| Note { start, length: 0.5, pitch, kind, text: "la".into() };
        vec![
            Line { notes: vec![note(1.0, 60, Kind::Normal), note(1.5, 62, Kind::Normal)] },
            Line { notes: vec![note(4.0, 64, Kind::Golden), note(4.5, 60, Kind::Free)] },
        ]
    }

    fn sing(s: &mut Scorer, at: impl Fn(f64) -> Option<f32>) {
        for i in 0..600 {
            let t = i as f64 * 0.01;
            s.frame(t, at(t));
        }
    }

    fn melody(t: f64) -> Option<f32> {
        match t {
            t if (1.0..1.5).contains(&t) => Some(60.0),
            t if (1.5..2.0).contains(&t) => Some(62.0),
            t if (4.0..4.5).contains(&t) => Some(64.0),
            _ => None,
        }
    }

    #[test]
    fn a_perfect_singer_gets_every_point() {
        let mut s = Scorer::new(song(), Level::Hard);
        sing(&mut s, melody);
        let t = s.totals();
        assert_eq!(t.points, MOST);
        assert_eq!((t.golden_hit, t.golden, t.lines_good), (1, 1, 2));
        assert!(t.pitch > 0.99 && t.rhythm > 0.99 && t.timing > 0.9, "{t:?}");
        assert_eq!(t.rating(), "Superstar");
    }

    #[test]
    fn an_octave_down_is_in_tune_and_silence_scores_nothing() {
        let mut s = Scorer::new(song(), Level::Medium);
        sing(&mut s, |t| melody(t).map(|m| m - 12.0));
        assert_eq!(s.totals().points, MOST);
        let mut quiet = Scorer::new(song(), Level::Medium);
        sing(&mut quiet, |_| None);
        assert_eq!(quiet.totals().points, 0.0);
    }

    #[test]
    fn the_golden_note_is_worth_double_and_levels_differ() {
        // Missing only the golden note loses half the notes' points (it weighs as much as both others).
        let mut s = Scorer::new(song(), Level::Medium);
        sing(&mut s, |t| if t >= 4.0 { Some(70.0) } else { melody(t) });
        let t = s.totals();
        assert_eq!(t.golden_hit, 0);
        assert!((t.points - (4_500.0 + 500.0)).abs() < 1.0, "{}", t.points);
        // A semitone and a half sharp: some credit on Easy, none on Hard.
        let sharp = |t: f64| melody(t).map(|m| m + 1.5);
        let (mut easy, mut hard) = (Scorer::new(song(), Level::Easy), Scorer::new(song(), Level::Hard));
        sing(&mut easy, sharp);
        sing(&mut hard, sharp);
        assert!(easy.totals().points > 9_000.0 && hard.totals().points == 0.0);
    }

    #[test]
    fn a_late_entry_costs_timing_and_a_key_change_moves_the_targets() {
        let mut s = Scorer::new(song(), Level::Hard);
        sing(&mut s, |t| melody(t).filter(|_| t.fract() >= 0.2));
        let late = s.totals();
        assert!(late.timing < 0.8 && late.rhythm < 0.9, "{late:?}");
        let mut up = Scorer::new(song(), Level::Hard);
        up.key = 3;
        sing(&mut up, |t| melody(t).map(|m| m + 3.0));
        assert_eq!(up.totals().points, MOST);
    }

    #[test]
    fn frames_report_the_note_and_the_pitch_to_draw() {
        let mut s = Scorer::new(song(), Level::Medium);
        let j = s.frame(1.6, Some(50.2)).expect("in a note");
        assert_eq!((j.line, j.note), (0, 1));
        assert!((j.shown - 62.2).abs() < 1e-4, "drawn on the target's octave: {}", j.shown);
        assert!(s.frame(3.0, Some(60.0)).is_none(), "between lines");
        assert!(s.frame(1.1, Some(60.0)).is_some(), "a jump back finds the earlier note");
    }
}
