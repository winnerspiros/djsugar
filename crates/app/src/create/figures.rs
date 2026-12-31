//! Arpeggios and chords ready to put on a channel: each a name and what it sets, the rest left as it was.

use djsugar_studio::figure::{self, Arp, Does, Spread, Step, Strum, TURNS};

use super::rack::{Run, Voicing};
use super::{PPQ, Play, STEP};

const REST: Step = Step { does: Does::Rest, ..Step::PLAIN };
const TIE: Step = Step { does: Does::Tie, ..Step::PLAIN };
const ALL: Step = Step { does: Does::Chord, ..Step::PLAIN };
const ON: Step = Step::PLAIN;

const fn at(level: u8) -> Step {
    Step { level, ..Step::PLAIN }
}

const fn moved(shift: i8, level: u8) -> Step {
    Step { shift, level, ..Step::PLAIN }
}

const fn slid(shift: i8) -> Step {
    Step { shift, glide: true, ..Step::PLAIN }
}

const fn struck(hits: u8) -> Step {
    Step { hits, ..Step::PLAIN }
}

/// An arpeggio ready to use.
#[derive(Clone, Copy, Debug)]
pub struct Ready {
    pub name: &'static str,
    order: Arp,
    step: u32,
    octaves: u8,
    repeats: u8,
    gate: u8,
    steps: &'static [Step],
}

const fn ready(name: &'static str, order: Arp, step: u32, octaves: u8, gate: u8, steps: &'static [Step]) -> Ready {
    Ready { name, order, step, octaves, repeats: 1, gate, steps }
}

const EIGHTH: u32 = PPQ / 2;
const TRIPLET: u32 = PPQ / 3;

pub const ARPS: [Ready; 20] = [
    ready("Climb", Arp::Up, STEP, 2, 80, &[]),
    ready("There and back", Arp::UpDown, STEP, 2, 80, &[]),
    ready("Slow eighths", Arp::Up, EIGHTH, 1, 95, &[]),
    ready("Trance gate", Arp::Chord, STEP, 1, 55, &[ON, REST, at(70), ON, REST, at(70), ON, at(60)]),
    ready("Offbeats", Arp::Chord, STEP, 1, 70, &[REST, REST, ON, REST]),
    ready("Gallop", Arp::Up, STEP, 1, 60, &[ON, REST, at(65), at(80)]),
    ready("Rolling", Arp::Thumb, STEP, 1, 70, &[ON, at(60), at(75), at(60)]),
    ready(
        "Acid line",
        Arp::Up,
        STEP,
        1,
        55,
        &[
            ON,
            moved(12, 80),
            REST,
            slid(0),
            at(70),
            slid(12),
            ON,
            REST,
            ON,
            at(60),
            slid(-12),
            ON,
            REST,
            ON,
            slid(7),
            ON,
        ],
    ),
    ready("Off balance", Arp::Up, STEP, 2, 75, &[ON, TIE, TIE, at(80), TIE, TIE, at(90), TIE]),
    ready("Triplets", Arp::UpDown, TRIPLET, 2, 85, &[ON, at(70), at(70)]),
    ready("Harp", Arp::Sticky, STEP / 2, 3, 200, &[]),
    ready("Music box", Arp::Outward, STEP, 2, 120, &[ON, at(70), at(85), at(60)]),
    ready("Alberti", Arp::Pinky, EIGHTH, 1, 95, &[]),
    ready("Stairs", Arp::Up, STEP, 1, 70, &[ON, ON, moved(12, 75), ON, ON, moved(12, 75), moved(-12, 90), ON]),
    ready("Drill", Arp::Down, STEP, 1, 60, &[ON, at(70), struck(2), at(70), ON, at(70), struck(4), REST]),
    ready("Glitter", Arp::Shuffle, STEP / 2, 3, 60, &[ON, at(50), at(70), at(40), at(85), at(50)]),
    ready("Dice", Arp::Random, STEP, 2, 65, &[ON, at(75), REST, at(90), at(60), ON, at(70), REST]),
    ready("Organ pump", Arp::Chord, EIGHTH, 1, 50, &[at(60), ON]),
    ready("Bass and stab", Arp::Up, STEP, 1, 60, &[ON, REST, REST, ALL, REST, REST, ALL, REST]),
    Ready { repeats: 2, ..ready("Pairs", Arp::Up, STEP, 1, 60, &[ON, at(65)]) },
];

impl Ready {
    /// Puts it on a channel; whether each chord starts it over and keys are held stays as it was.
    pub fn put(&self, play: &mut Play) {
        (play.arp, play.arp_step, play.octaves) = (self.order, self.step, self.octaves);
        let mut steps = [Step::PLAIN; figure::STEPS];
        steps[..self.steps.len()].copy_from_slice(self.steps);
        let (repeats, gate, count) = (self.repeats, self.gate, self.steps.len() as u8);
        play.run = Run { repeats, gate, count, steps, ..play.run };
    }

    /// Whether a channel plays it as it is.
    pub fn is_on(&self, play: &Play) -> bool {
        let mut own = *play;
        self.put(&mut own);
        own == *play
    }
}

/// A chord ready to use: a shape of [`Play::CHORDS`] by name, and how it is laid out and struck.
#[derive(Clone, Copy, Debug)]
pub struct Stamp {
    pub name: &'static str,
    chord: &'static str,
    turn: i8,
    spread: Spread,
    bass: bool,
    level: bool,
    strum: u32,
    way: Strum,
    tilt: f32,
}

const fn stamp(name: &'static str, chord: &'static str) -> Stamp {
    let (spread, way) = (Spread::Close, Strum::Up);
    Stamp { name, chord, turn: 0, spread, bass: false, level: false, strum: 0, way, tilt: 0.0 }
}

pub const STAMPS: [Stamp; 12] = [
    Stamp { level: true, ..stamp("Song's chords", "In key") },
    Stamp { level: true, bass: true, ..stamp("House stab", "Minor 7") },
    Stamp { level: true, bass: true, tilt: 0.3, ..stamp("Deep house", "Minor 9") },
    Stamp { spread: Spread::Open, bass: true, strum: 1, tilt: 0.35, ..stamp("Neo soul", "Ninths in key") },
    Stamp { spread: Spread::Wide, level: true, ..stamp("Wide pad", "Sevenths in key") },
    Stamp { spread: Spread::Wide, bass: true, strum: 5, ..stamp("Harp sweep", "Major 9") },
    Stamp { spread: Spread::Open, bass: true, strum: 2, way: Strum::Both, ..stamp("Guitar", "In key") },
    Stamp { turn: 1, ..stamp("Trance", "Minor add 9") },
    Stamp { bass: true, ..stamp("Power", "Power") },
    Stamp { strum: 1, ..stamp("Floating", "Fourths") },
    Stamp { spread: Spread::Open, tilt: -0.3, ..stamp("Lo-fi", "Major 7") },
    Stamp { bass: true, turn: -1, ..stamp("Gospel", "Seventh sus 4") },
];

impl Stamp {
    pub fn put(&self, play: &mut Play) {
        play.chord = Play::CHORDS.iter().position(|c| c.0 == self.chord).unwrap_or(0) as u8;
        play.voicing = Voicing {
            lay: figure::Voicing { turn: self.turn, spread: self.spread, bass: self.bass, level: self.level },
            own: 0,
            strum: self.strum,
            way: self.way,
            tilt: self.tilt,
        };
    }

    pub fn is_on(&self, play: &Play) -> bool {
        let mut own = *play;
        self.put(&mut own);
        own == *play
    }
}

/// An inversion in words.
pub fn turn_name(turn: i8) -> String {
    const UP: [&str; TURNS as usize + 1] =
        ["Root position", "1st inversion", "2nd inversion", "3rd inversion", "4th inversion"];
    match turn {
        0.. => UP[usize::from(turn.unsigned_abs()).min(UP.len() - 1)].into(),
        _ => format!("{} from the top", turn.unsigned_abs()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Channel, Note, Project, Sound, play};
    use super::*;

    #[test]
    fn every_ready_figure_is_its_own_sounds_and_goes_through_a_file() {
        let mut p = Project::default();
        p.set_sound(4, Sound::Bass808);
        (p.root, p.scale) = (0, 1);
        p.patterns[0].notes[4] = [48, 52, 55].map(|key| Note { pitch: key, ..Note::new(0, 384, key, 100) }).to_vec();
        let sounds = |p: &Project| {
            let v = play::Voice::new(p, 4, None);
            play::notes(p, &p.patterns[0], 16, 4, v).0
        };
        let plain = sounds(&p);
        let mut seen: Vec<Vec<djsugar_studio::Note>> = vec![plain];
        let with = |name, put: &dyn Fn(&mut Play)| {
            let mut play = Play::default();
            put(&mut play);
            (name, play)
        };
        let arps = ARPS.iter().map(|r| with(r.name, &|c| r.put(c)));
        for (name, play) in arps.chain(STAMPS.iter().map(|r| with(r.name, &|c| r.put(c)))) {
            let ch = &mut p.channels[4];
            ch.play = play;
            let kept = Channel::from_json(&ch.to_json());
            assert_eq!(kept.play, ch.play, "{name}");
            let told = sounds(&p);
            assert!(told.iter().any(|n| n.start > 300) || told.len() > 3, "{name}: {told:?}");
            assert!(!seen.contains(&told), "{name} sounds as another does");
            seen.push(told);
        }
        let play = &mut p.channels[4].play;
        ARPS[3].put(play);
        assert_eq!(ARPS.iter().filter(|r| r.is_on(play)).count(), 1);
        assert_eq!(STAMPS.iter().filter(|r| r.is_on(play)).count(), 1, "the last stamp put");
    }
}
