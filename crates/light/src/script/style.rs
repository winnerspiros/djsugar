//! Look families and the style that picks them: a prior by genre and energy, shifted by
//! the families the DJ chose by hand for that genre before.

use crate::fx::Section;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Family {
    /// Slow, deep colour, gentle movement.
    Mood,
    /// Washes on the kick, colour swaps, figure-eights.
    Pulse,
    /// Wide mover fans and rolling bars.
    Sweep,
    /// Rainbows, fast chases, flashes on the strobes.
    Hard,
}

pub const FAMILIES: [Family; 4] = [Family::Mood, Family::Pulse, Family::Sweep, Family::Hard];

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mood => "mood",
            Self::Pulse => "pulse",
            Self::Sweep => "sweep",
            Self::Hard => "hard",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        FAMILIES.into_iter().find(|f| f.name() == name)
    }
}

/// How hard a genre usually plays, 0..1, from words in its name.
fn drive(genre: &str) -> f32 {
    let g = genre.to_ascii_lowercase();
    let has = |w: &[&str]| w.iter().any(|x| g.contains(x));
    if has(&["hardstyle", "dubstep", "drum", "dnb", "trance", "techno", "hard", "edm", "electro"]) {
        0.9
    } else if has(&["house", "dance", "disco", "funk", "hip", "rap", "pop", "reggaeton", "latin"]) {
        0.6
    } else if has(&["ambient", "jazz", "soul", "acoustic", "classical", "chill", "lounge", "folk"]) {
        0.2
    } else {
        0.5
    }
}

/// Hand choices counted per genre and section.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Style {
    chosen: BTreeMap<(String, u8), [u32; 4]>,
}

fn slot(s: Section) -> u8 {
    s as u8
}

impl Style {
    /// The family for a section of a song in `genre` at `energy`.
    pub fn pick(&self, genre: &str, section: Section, energy: f32) -> Family {
        let heat = 0.5 * drive(genre) + 0.5 * energy.clamp(0.0, 1.0);
        let prior = |f: Family| -> f32 {
            let want = match f {
                Family::Mood => 0.1,
                Family::Pulse => 0.45,
                Family::Sweep => 0.65,
                Family::Hard => 0.95,
            };
            let mut p = 1.0 - (want - heat).abs();
            match (section, f) {
                (Section::Break | Section::Intro | Section::Outro, Family::Mood) => p += 0.6,
                (Section::Drop, Family::Mood) => p -= 1.0,
                (Section::Drop, Family::Hard | Family::Sweep) => p += 0.2,
                _ => {}
            }
            p
        };
        let counts = self.chosen.get(&(genre.to_ascii_lowercase(), slot(section))).copied().unwrap_or_default();
        let total = counts.iter().sum::<u32>().max(1) as f32;
        let score = |i: usize| prior(FAMILIES[i]) + 1.5 * counts[i] as f32 / total;
        let best = (0..4).max_by(|&a, &b| score(a).total_cmp(&score(b))).unwrap_or(1);
        FAMILIES[best]
    }

    /// Remembers that the DJ chose `family` for this genre and section.
    pub fn learn(&mut self, genre: &str, section: Section, family: Family) {
        let c = self.chosen.entry((genre.to_ascii_lowercase(), slot(section))).or_default();
        c[family as usize] += 1;
    }

    /// One line per learned genre and section: `genre section mood pulse sweep hard`.
    pub fn to_text(&self) -> String {
        self.chosen.iter().map(|((g, s), c)| format!("{g}\t{s}\t{}\t{}\t{}\t{}\n", c[0], c[1], c[2], c[3])).collect()
    }

    pub fn from_text(text: &str) -> Self {
        let chosen = text
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                let n = |i: usize| f.get(i)?.parse::<u32>().ok();
                Some(((f.first()?.to_string(), f.get(1)?.parse().ok()?), [n(2)?, n(3)?, n(4)?, n(5)?]))
            })
            .collect();
        Self { chosen }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genre_and_energy_choose_and_hand_picks_teach() {
        let s = Style::default();
        assert_eq!(s.pick("Techno", Section::Drop, 0.95), Family::Hard);
        assert_eq!(s.pick("Jazz", Section::Break, 0.2), Family::Mood);
        assert_ne!(s.pick("House", Section::Drop, 0.2), Family::Mood);
        let mut s = Style::default();
        for _ in 0..3 {
            s.learn("techno", Section::Drop, Family::Sweep);
        }
        assert_eq!(s.pick("Techno", Section::Drop, 0.95), Family::Sweep);
        assert_eq!(Style::from_text(&s.to_text()), s);
    }
}
