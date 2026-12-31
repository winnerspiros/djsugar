//! Steps thrown at random as the dice are set: how many, how they fall on the beat, and how far their velocity, pitch,
//! pan and chance wander. The throw stays in hand: a setting turned after it throws the same again, that much changed.

use sugar_ui::Painter;

use super::rack::{Leaf, Rk};
use super::rack_steps::{self as steps, Row, throw};
use super::{Cr, Create};
use crate::create::{Hit, MOST_STEPS, Pattern, Project, SCALES};
use crate::state::State;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dice {
    /// The share of steps on, and how much each of the rest strays, 0 to 1.
    pub fill: f32,
    pub velocity: f32,
    pub pitch: f32,
    pub pan: f32,
    pub chance: f32,
    /// More on the beat than between.
    pub beats: bool,
    /// The steps and notes there are stay, and only how they sound is thrown.
    pub keep: bool,
}

impl Default for Dice {
    fn default() -> Self {
        Dice { fill: 0.4, velocity: 0.4, pitch: 0.0, pan: 0.0, chance: 0.0, beats: true, keep: false }
    }
}

/// A knob of the dice: its name, where it is kept and its value in words.
pub struct Die {
    pub name: &'static str,
    pub get: fn(&Dice) -> f32,
    pub set: fn(&mut Dice, f32),
    text: fn(f32) -> String,
}

/// The semitones a pitch strays at the most.
const REACH: f32 = 12.0;

fn percent(u: f32) -> String {
    if u < 0.005 { "Off".into() } else { format!("{:.0}%", u * 100.0) }
}

pub const DICE: [Die; 5] = [
    Die { name: "Fill", get: |d| d.fill, set: |d, u| d.fill = u, text: |u| format!("{:.0}%", u * 100.0) },
    Die { name: "Velocity", get: |d| d.velocity, set: |d, u| d.velocity = u, text: percent },
    Die {
        name: "Pitch",
        get: |d| d.pitch,
        set: |d, u| d.pitch = (u * REACH).round() / REACH,
        text: |u| if u == 0.0 { "Off".into() } else { format!("{:.0} keys", u * REACH) },
    },
    Die { name: "Pan", get: |d| d.pan, set: |d, u| d.pan = u, text: percent },
    Die { name: "Chance", get: |d| d.chance, set: |d, u| d.chance = u, text: percent },
];

/// A throw, and the row it was made on, for another setting to be tried on that.
#[derive(Debug)]
pub(super) struct Thrown {
    pattern: usize,
    channel: usize,
    before: Row,
    after: Row,
    seed: u32,
}

/// Whether `key` belongs to the song's scale.
fn in_scale(p: &Project, key: i32) -> bool {
    let steps = SCALES[p.scale.min(SCALES.len() - 1)].1;
    steps.contains(&((key - i32::from(p.root % 12)).rem_euclid(12) as u8))
}

/// Throws channel `c` of pattern `pat` as `d` says, from `seed`. `near` gives the semitones a key may move by.
fn roll(pat: &mut Pattern, c: usize, seed: u32, d: &Dice, key: u8, near: impl Fn(u8) -> Vec<i8>) {
    let of = |n: u32, k: usize| throw(seed ^ n.wrapping_mul(0x9E37_79B1), k);
    let strays = |vel: u8, k: usize| (f32::from(vel) * (1.0 - 0.8 * d.velocity * of(1, k))).round().max(1.0) as u8;
    let moves = |key: u8, k: usize| {
        let all = near(key);
        all.get((of(2, k) * all.len() as f32) as usize).copied().unwrap_or(0)
    };
    let pan = |k: usize| ((of(3, k) * 2.0 - 1.0) * d.pan * 63.0).round() as i8;
    let chance = |k: usize| 100 - (of(4, k) * d.chance * 80.0).round() as u8;
    for k in 0..steps::span(pat, c) {
        if !d.keep {
            let odds = if d.beats { [0.7, 0.2, 0.45, 0.25][k % 4] / 0.4 * d.fill } else { d.fill };
            // Full is full, on the beat and off it.
            let odds = if d.fill > 0.99 { 1.0 } else { odds };
            let hard = if d.beats && k % 4 == 0 { 120 } else { 100 };
            pat.steps[c][k] = if of(0, k) < odds { hard } else { 0 };
            if pat.hit(c, k) != Hit::default() {
                *pat.hit_mut(c, k) = Hit::default();
            }
        }
        if pat.steps[c][k] == 0 {
            continue;
        }
        pat.steps[c][k] = strays(pat.steps[c][k], k);
        let mut h = pat.hit(c, k);
        if d.pitch > 0.0 {
            h.pitch = moves(key, k);
        }
        if d.pan > 0.0 {
            h.pan = pan(k);
        }
        if d.chance > 0.0 {
            h.chance = chance(k);
        }
        if h != pat.hit(c, k) {
            *pat.hit_mut(c, k) = h;
        }
    }
    for (i, n) in pat.notes[c].iter_mut().enumerate().filter(|_| d.keep) {
        // Thrown apart from the steps.
        let k = MOST_STEPS as usize + i;
        n.vel = strays(n.vel, k);
        if d.pitch > 0.0 {
            n.pitch = n.pitch.saturating_add_signed(moves(n.pitch, k)).min(127);
        }
        if d.pan > 0.0 {
            n.pan = pan(k);
        }
        if d.chance > 0.0 {
            n.chance = chance(k);
        }
    }
}

impl Create {
    /// Throws the open channel's steps: anew, or the last throw as the dice are set by now, if it still stands.
    pub(super) fn roll(&mut self, anew: bool) {
        let (i, c) = (self.pattern, self.channel);
        let now = Row::of(&self.project.patterns[i], c);
        let last = self.rack.thrown.take().filter(|t| (t.pattern, t.channel) == (i, c) && t.after == now);
        let (before, seed) = match last {
            Some(t) => (t.before, t.seed),
            None if anew => (now, 0),
            None => return,
        };
        let seed = if anew {
            self.rack.seed += 1;
            self.rack.seed
        } else {
            seed
        };
        before.put(&mut self.project.patterns[i], c);
        let (pitched, key, d) =
            (self.project.channels[c].pitched(), self.project.channels[c].step_key(), self.rack.dice);
        let mut pat = self.project.patterns[i].clone();
        let reach = (d.pitch * REACH).round() as i8;
        let near = |key: u8| {
            (-reach..=reach).filter(|&by| !pitched || in_scale(&self.project, i32::from(key) + i32::from(by))).collect()
        };
        roll(&mut pat, c, seed, &d, key, near);
        self.project.patterns[i] = pat;
        let after = Row::of(&self.project.patterns[i], c);
        self.rack.thrown = Some(Thrown { pattern: i, channel: c, before, after, seed });
    }

    /// One of the dice's knobs put at `u`; the throw in hand follows.
    pub(super) fn turn_die(&mut self, n: u8, u: f32) {
        (DICE[usize::from(n) % DICE.len()].set)(&mut self.rack.dice, u);
        self.roll(false);
    }

    pub(super) fn dice_page(&self, p: &mut Painter, s: &mut State, f: &mut Leaf) {
        f.title(p, "Random");
        let d = &self.rack.dice;
        f.chip(p, s, "Throw", false, Cr::Rack(Rk::Random));
        f.chip(p, s, "On the beat", d.beats, Cr::Rack(Rk::DiceBeats));
        f.chip(p, s, "Keep the steps", d.keep, Cr::Rack(Rk::DiceKeep));
        f.line();
        let tint = self.tint(self.channel);
        // With the steps kept, how many there are is not thrown.
        for (n, die) in DICE.iter().enumerate().skip(usize::from(d.keep)) {
            let at = (die.get)(d);
            f.dial(p, s, (die.name, &(die.text)(at)), (0.0, at), tint, Cr::Rack(Rk::Die(n as u8)));
        }
        f.line();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create::{Note, STEP};

    fn song() -> Project {
        let mut p = Project::default();
        (p.root, p.scale) = (0, SCALES.iter().position(|s| s.0 == "Pentatonic").unwrap());
        p
    }

    fn thrown(d: Dice, seed: u32) -> (Project, Pattern) {
        let p = song();
        let mut pat = p.patterns[0].clone();
        pat.resize(64);
        let reach = (d.pitch * REACH).round() as i8;
        roll(&mut pat, 0, seed, &d, 60, |k| {
            (-reach..=reach).filter(|&by| in_scale(&p, i32::from(k) + i32::from(by))).collect()
        });
        (p, pat)
    }

    #[test]
    fn the_dice_fill_as_much_as_they_are_told_and_stay_in_the_scale() {
        let on = |p: &Pattern| p.steps[0].iter().filter(|&&v| v > 0).count();
        let some = |fill: f32, beats: bool| on(&thrown(Dice { fill, beats, ..Dice::default() }, 7).1);
        assert_eq!((some(0.0, true), some(1.0, true), some(1.0, false)), (0, 64, 64));
        assert!((15..=36).contains(&some(0.4, true)) && some(0.2, false) < some(0.7, false));
        let beat = |p: &Pattern| p.steps[0].iter().step_by(4).filter(|&&v| v > 0).count();
        assert!(beat(&thrown(Dice::default(), 3).1) > 7, "most of the sixteen beats");
        let (p, pat) = thrown(Dice { fill: 0.9, pitch: 1.0, pan: 1.0, chance: 1.0, ..Dice::default() }, 5);
        let hits: Vec<Hit> = (0..64).filter(|&k| pat.steps[0][k] > 0).map(|k| pat.hit(0, k)).collect();
        assert!(hits.iter().all(|h| in_scale(&p, 60 + i32::from(h.pitch)) && h.pitch.abs() <= 12));
        assert!(hits.iter().any(|h| h.pitch > 4) && hits.iter().any(|h| h.pitch < -4));
        assert!(hits.iter().any(|h| h.pan < -20) && hits.iter().any(|h| h.chance < 60));
        assert_eq!(thrown(Dice::default(), 9).1, thrown(Dice::default(), 9).1, "the same throw is the same");
    }

    #[test]
    fn kept_steps_and_notes_stay_where_they_are_and_only_sound_otherwise() {
        let mut p = song();
        p.patterns[0].notes[0] = (0..8).map(|k| Note::new(k * STEP, STEP, 60, 100)).collect();
        let was = p.patterns[0].clone();
        let d = Dice { keep: true, pitch: 0.5, ..Dice::default() };
        roll(&mut p.patterns[0], 0, 4, &d, 60, |_| vec![-3, 4]);
        let pat = &p.patterns[0];
        let on = |p: &Pattern| p.steps[0].iter().map(|v| *v > 0).collect::<Vec<_>>();
        assert_eq!(on(pat), on(&was));
        assert!(pat.notes[0].iter().zip(&was.notes[0]).all(|(a, b)| a.at == b.at && matches!(a.pitch, 57 | 64)));
        assert!(pat.notes[0].iter().any(|n| n.vel < 90));
    }
}
