//! The tools that suggest notes: chords, a melody, a bass line and voices, made to fit what the song plays already.

use std::collections::HashSet;

use super::{Ctx, KNOBS, Knob, OFF_ON, Picked, Tool, int, join, list, pc, share, split};
use crate::create::suggest::{self, Changes, Home, Setting, Taste, Tune};
use crate::create::{Note, PPQ, STEP};

/// What the pattern's other channels play.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Around {
    pub notes: Vec<Note>,
    /// When the kick falls.
    pub kicks: Vec<u32>,
    /// The ticks after which both come round again.
    pub round: u32,
}

impl Around {
    /// Its notes over `len` ticks, round after round.
    fn over(&self, len: u32) -> Vec<Note> {
        let round = self.round.max(STEP);
        let from = (0..len).step_by(round as usize);
        from.flat_map(|at| self.notes.iter().map(move |n| Note { at: n.at + at, ..*n }))
            .filter(|n| n.at < len)
            .collect()
    }

    fn kicks(&self, len: u32) -> Vec<u32> {
        let round = self.round.max(STEP);
        (0..len).step_by(round as usize).flat_map(|at| self.kicks.iter().map(move |k| k + at)).collect()
    }
}

const IDEA: Knob = int("Idea", 1, 99, 1);
const BARS: Knob = int("Bars", 1, 16, 4);
const LASTS: &[&str] = &["Half a bar", "A bar", "Two bars"];
const SIZES: &[&str] = &["Three", "Four", "Five"];
const WHERE: &[&str] = &["First bar", "After yours"];
const YOURS: &[&str] = &["Kept", "Replaced"];

pub const CHORDS: &[Knob] = &[
    IDEA,
    BARS,
    list("Each lasts", LASTS, 1),
    list("Notes", SIZES, 0),
    list("Set out", suggest::SPREADS, 0),
    list("Struck", suggest::STROKES, 0),
    pc("Surprise", 0, 100, 0),
    int("Octave", 2, 6, 4),
    list("Your notes", YOURS, 0),
];

pub const MELODY: &[Knob] = &[
    IDEA,
    BARS,
    pc("Busy", 0, 100, 45),
    pc("Leaps", 0, 100, 30),
    pc("Off beat", 0, 100, 25),
    list("Form", suggest::FORMS, 1),
    int("Octave", 2, 7, 5),
    int("Reach", 4, 24, 10),
    list("Starts", WHERE, 1),
    list("Like yours", OFF_ON, 1),
    list("Your notes", YOURS, 0),
];

pub const BASS: &[Knob] = &[
    IDEA,
    BARS,
    list("Manner", suggest::BASSES, 1),
    pc("Moves", 0, 100, 30),
    int("Octave", 1, 3, 1),
    list("Your notes", YOURS, 0),
];

pub const VOICES: &[Knob] =
    &[int("Voices", 1, 3, 1), list("Side", suggest::SIDES, 0), list("Wide", OFF_ON, 0), pc("Loudness", 10, 100, 70)];

fn end(notes: &[Note]) -> u32 {
    notes.iter().map(|n| n.at + n.len).max().unwrap_or(0)
}

/// Whether `notes` are one line rather than chords.
fn line(notes: &[Note]) -> bool {
    let mut at: Vec<u32> = notes.iter().map(|n| n.at).collect();
    at.sort_unstable();
    at.dedup();
    !at.is_empty() && notes.len() * 4 <= at.len() * 5
}

/// Knobs `k` of the suggesting tool `t` set to the song: `bars` of it, and a melody in the octave of the one that is
/// there.
pub fn fitted(t: Tool, notes: &[Note], sel: &[usize], bars: i32, k: &mut [i32; KNOBS]) {
    if t != Tool::Voices {
        k[1] = bars.clamp(BARS.lo, BARS.hi);
    }
    let own = split(notes, sel).1;
    if t == Tool::Melody && line(&own) {
        let mean = own.iter().map(|n| i32::from(n.pitch)).sum::<i32>() / own.len() as i32;
        k[6] = ((mean + 6) / 12 - 1).clamp(MELODY[6].lo, MELODY[6].hi);
    }
}

/// The notes as the suggesting tool `t` with knobs at `k` leaves them: its own chosen, beside those that were there or
/// in place of them.
pub fn run(t: Tool, notes: &[Note], sel: &[usize], k: &[i32; KNOBS], c: &Ctx, around: &Around) -> Picked {
    let (rest, own) = split(notes, sel);
    let home = Home::new(c.root, c.scale);
    let bar = c.bar.max(STEP);
    let ask = |i: usize| k[i].max(0) as usize;
    let replaced = t.knobs().iter().position(|k| k.name == "Your notes").is_some_and(|i| k[i] > 0);
    // What is about to go is not listened to.
    let own: Vec<Note> = if replaced { Vec::new() } else { own };
    let bars = if t == Tool::Voices { 0 } else { k[1].max(1) as u32 };
    // As far as there is something to hear, in whole bars, and round again after that.
    let far = end(&own).max(end(&around.notes)).max(1).next_multiple_of(bar);
    let hear = |own: &[Note], len: u32| {
        let mut all = around.over(len);
        all.extend(own);
        all
    };
    let chords = |own: &[Note]| Changes::hear(&hear(own, far), &home, bar, far);
    let made = match t {
        Tool::Chords => {
            let slot = match k[2] {
                0 if bar.is_multiple_of(2 * PPQ) => bar / 2,
                2 => bar * 2,
                _ => bar,
            };
            let len = bars * bar;
            let heard = suggest::listen(&hear(&own, len), slot, len.div_ceil(slot) as usize);
            let on = Changes { slot, chords: suggest::harmony(&heard, &home, Taste::new(k[0] as u32, share(k[6]))) };
            let middle = ((k[7] + 1) * 12) as u8;
            let set = Setting { size: ask(3) + 3, spread: ask(4), stroke: ask(5), middle };
            suggest::write(&on, &home, set, bar, len)
        }
        Tool::Melody => {
            let mine = if line(&own) { &own[..] } else { &[] };
            let from = if k[8] > 0 { end(mine).div_ceil(bar) } else { 0 };
            let like = if k[9] > 0 { mine } else { &[] };
            let tune = Tune {
                idea: k[0] as u32,
                busy: share(k[2]),
                leaps: share(k[3]),
                off_beat: share(k[4]),
                form: ask(5),
                middle: ((k[6] + 1) * 12) as u8,
                reach: k[7] as u8,
            };
            suggest::melody(like, &home, &chords(&own), &tune, bar, (from, bars))
        }
        Tool::Bass => {
            let len = bars * bar;
            let how = (k[0] as u32, share(k[3]), k[4] as u8);
            suggest::bass(&home, &chords(&own), &around.kicks(len), ask(2), how, (bar, len))
        }
        _ => suggest::voices(&own, &home, &chords(&own), ask(0), ask(1), k[2] > 0, share(k[3])),
    };
    let stays = if replaced { rest } else { notes.to_vec() };
    // A key already struck there is not struck twice.
    let struck: HashSet<(u32, u8)> = stays.iter().map(|n| (n.at, n.pitch)).collect();
    let made = made.into_iter().filter(|n| !struck.contains(&(n.at, n.pitch))).collect();
    join(stays, made)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: u32 = PPQ * 4;
    const C: Ctx = Ctx { snap: STEP, bar: BAR, len: BAR, root: 0, scale: 1, lane: 0, others: Vec::new() };

    fn chord(at: u32, keys: &[u8]) -> Vec<Note> {
        keys.iter().map(|&k| Note::new(at, BAR, k, 100)).collect()
    }

    fn set(t: Tool, of: &[(&str, i32)]) -> [i32; KNOBS] {
        let mut k = t.start();
        for (name, v) in of {
            k[t.knobs().iter().position(|k| k.name == *name).expect("a knob of the tool")] = *v;
        }
        k
    }

    #[test]
    fn a_bass_follows_the_chords_and_the_kick_of_other_channels() {
        let mut notes = chord(0, &[60, 64, 67]);
        notes.extend(chord(BAR, &[60, 65, 69]));
        let around = Around { notes, kicks: vec![0, 144], round: BAR };
        let around = Around { round: BAR * 2, ..around };
        let (v, sel) = run(Tool::Bass, &[], &[], &set(Tool::Bass, &[("Moves", 0)]), &C, &around);
        let got: Vec<(u32, u8)> = v.iter().map(|n| (n.at / STEP, n.pitch % 12)).collect();
        assert_eq!(got, [(0, 0), (6, 0), (32, 0), (38, 0)], "the kick's own round is two bars");
        assert_eq!(sel.len(), v.len());
        let k = set(Tool::Bass, &[("Moves", 0), ("Manner", 0)]);
        let (v, _) = run(Tool::Bass, &[], &[], &k, &C, &around);
        assert_eq!(v.iter().map(|n| n.pitch % 12).collect::<Vec<_>>(), [0, 5, 0, 5], "the chords go round too");
    }

    #[test]
    fn ones_own_notes_are_kept_or_replaced() {
        let tune: Vec<Note> = [60, 64, 67, 64].iter().zip(0..).map(|(&k, i)| Note::new(i * PPQ, PPQ, k, 100)).collect();
        for t in Tool::ALL.into_iter().filter(|t| t.suggests()) {
            let (v, sel) = run(t, &tune, &[], &t.start(), &C, &Around::default());
            assert_eq!(v[..4], tune, "{t:?} keeps them");
            assert!(v.len() > 4 && sel == (4..v.len()).collect::<Vec<_>>(), "{t:?} chooses what is new");
            if t != Tool::Voices {
                let (v, sel) = run(t, &tune, &[1], &set(t, &[("Your notes", 1)]), &C, &Around::default());
                assert!(
                    !v.contains(&tune[1]) && v[..3] == [tune[0], tune[2], tune[3]],
                    "{t:?} takes the chosen one's place"
                );
                assert_eq!(sel[0], 3);
            }
        }
        let (v, _) = run(Tool::Melody, &tune, &[], &Tool::Melody.start(), &C, &Around::default());
        assert_eq!(v[4..].iter().map(|n| n.at).min(), Some(BAR), "a melody goes on where theirs ends");
    }

    #[test]
    fn knobs_start_from_the_song() {
        let own: Vec<Note> = [48, 52, 55].iter().zip(0..).map(|(&k, i)| Note::new(i * PPQ, PPQ, k, 90)).collect();
        let at = |t: Tool, notes: &[Note]| {
            let mut k = t.start();
            fitted(t, notes, &[], 2, &mut k);
            k
        };
        assert_eq!(at(Tool::Melody, &own), set(Tool::Melody, &[("Bars", 2), ("Octave", 3)]));
        assert_eq!(at(Tool::Melody, &[]), set(Tool::Melody, &[("Bars", 2)]));
        assert_eq!(at(Tool::Bass, &own), set(Tool::Bass, &[("Bars", 2)]));
        assert_eq!(at(Tool::Voices, &own), Tool::Voices.start());
    }

    #[test]
    fn each_knob_changes_what_is_suggested() {
        let mut notes = chord(0, &[57, 60, 64]);
        notes.extend(chord(BAR, &[53, 57, 60]));
        let around = Around { notes, kicks: vec![0, 60], round: BAR * 2 };
        let own: Vec<Note> = [72, 76, 74].iter().zip(0..).map(|(&k, i)| Note::new(i * PPQ, PPQ, k, 90)).collect();
        for t in Tool::ALL.into_iter().filter(|t| t.suggests()) {
            // The bass's manner that has notes to move, and the melody of which some bars are its own.
            let base = match t {
                Tool::Bass => set(t, &[("Manner", 2), ("Moves", 50)]),
                Tool::Chords => set(t, &[("Idea", 3), ("Surprise", 30)]),
                _ => t.start(),
            };
            let plain = run(t, &own, &[], &base, &C, &around);
            for (i, knob) in t.knobs().iter().enumerate() {
                let turned = (knob.lo..=knob.hi).any(|v| {
                    let mut k = base;
                    k[i] = v;
                    run(t, &own, &[], &k, &C, &around) != plain
                });
                assert!(turned, "{t:?}: {} does nothing", knob.name);
            }
        }
    }
}
