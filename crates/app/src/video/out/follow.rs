//! The screens following the show: a look for each part of the song made ready and taken as the part comes (cut
//! on a drop), a slow take as Flow mixes into the next song, and dark with the lights' blackout.

use super::Feel;
use super::comp::Scene;
use super::rig::Cue;
use crate::lights::Part;

/// Beats a take runs as Flow mixes from one song into the next.
const MIX_BEATS: f32 = 16.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Follow {
    /// Whether the parts and mixes move the looks; the lights' blackout is always followed.
    pub on: bool,
    /// The look for each part (groove, build, drop, break), by name.
    pub looks: [String; 4],
    was: Option<(Part, bool, bool)>,
    dark: bool,
}

impl Default for Follow {
    fn default() -> Self {
        let looks = ["Music videos", "Videos with title", "Club", "Visuals only"].map(String::from);
        Self { on: true, looks, was: None, dark: false }
    }
}

pub fn part_index(p: Part) -> usize {
    match p {
        Part::Groove => 0,
        Part::Build => 1,
        Part::Drop => 2,
        Part::Break => 3,
    }
}

/// Beats a take into a part runs: a drop is cut to on its beat, a break eases in.
fn beats_into(p: Part) -> f32 {
    match p {
        Part::Drop => 0.0,
        Part::Break => 8.0,
        Part::Build | Part::Groove => 4.0,
    }
}

impl Follow {
    /// The cues this frame's music and lights call for; `program` is the look live now.
    pub fn step(&mut self, f: &Feel, looks: &[Scene], program: &str) -> Vec<Cue> {
        let mut cues = Vec::new();
        if f.dark != self.dark {
            self.dark = f.dark;
            cues.push(Cue::Blackout(f.dark));
        }
        let m = &f.music;
        let now = (m.part, m.mixing, m.playing);
        let was = self.was.replace(now);
        if !self.on || !m.playing {
            return cues;
        }
        let Some((part, mixing, _)) = was else { return cues };
        let wanted = looks.iter().find(|l| l.name == self.looks[part_index(m.part)]);
        let beats = if m.mixing && !mixing {
            MIX_BEATS
        } else if m.part != part {
            beats_into(m.part)
        } else {
            return cues;
        };
        if let Some(look) = wanted.filter(|l| l.name != program) {
            cues.push(Cue::Ready(look.clone()));
            cues.push(Cue::Take(beats));
        }
        cues
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(part: Part, mixing: bool) -> Feel {
        let mut f = Feel::default();
        (f.music.playing, f.music.part, f.music.mixing) = (true, part, mixing);
        f
    }

    #[test]
    fn a_drop_cuts_to_its_look_and_a_break_eases_in() {
        let (mut fo, looks) = (Follow::default(), super::super::look::built_in());
        assert!(fo.step(&at(Part::Groove, false), &looks, "Music videos").is_empty(), "the first frame only looks");
        let cues = fo.step(&at(Part::Drop, false), &looks, "Music videos");
        assert!(matches!(&cues[..], [Cue::Ready(l), Cue::Take(b)] if l.name == "Club" && *b == 0.0), "{cues:?}");
        let cues = fo.step(&at(Part::Break, false), &looks, "Club");
        assert!(matches!(&cues[..], [Cue::Ready(l), Cue::Take(b)] if l.name == "Visuals only" && *b == 8.0));
        assert!(fo.step(&at(Part::Break, false), &looks, "Visuals only").is_empty(), "nothing while the part runs");
    }

    #[test]
    fn a_mix_into_the_next_song_takes_over_sixteen_beats() {
        let (mut fo, looks) = (Follow::default(), super::super::look::built_in());
        fo.step(&at(Part::Groove, false), &looks, "Club");
        let cues = fo.step(&at(Part::Groove, true), &looks, "Club");
        assert_eq!(cues.last(), Some(&Cue::Take(MIX_BEATS)));
    }

    #[test]
    fn the_lights_blackout_is_followed_even_when_following_is_off() {
        let mut fo = Follow { on: false, ..Follow::default() };
        let mut f = at(Part::Drop, false);
        f.dark = true;
        assert_eq!(fo.step(&f, &[], ""), vec![Cue::Blackout(true)]);
        assert!(fo.step(&f, &[], "").is_empty());
        f.dark = false;
        assert_eq!(fo.step(&f, &[], ""), vec![Cue::Blackout(false)]);
    }
}
