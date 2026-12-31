//! More of the piano roll's tools: a note's properties as numbers, echoes, a rhythm spread evenly over its steps,
//! and commands done at once on chords, octaves, overlaps and what is chosen.

use std::ops::Range;

use super::super::pianoroll_chords::along;
use super::{Ctx, KNOBS, Knob, OFF_ON, Picked, RATES, Say, int, join, list, pc, rate, share, split, times};
use crate::create::{COLOURS, Note, STEP};

/// The note colours by name, as [`COLOURS`] has them.
const HUES: &[&str] = &["Channel's", "Red", "Orange", "Yellow", "Green", "Teal", "Blue", "Violet", "Pink"];
const _: () = assert!(HUES.len() == COLOURS.len());

/// PROPERTIES: where a note starts (bar, step in it, ticks past that), how long it is (steps and ticks), its key
/// and every level it has.
pub const PROPS: &[Knob] = &[
    int("BAR", 1, 128, 1),
    int("STEP", 1, 64, 1),
    Knob { name: "TICK", lo: 0, hi: STEP as i32 - 1, start: 0, say: Say::Ticks },
    int("STEPS LONG", 0, 64, 1),
    Knob { name: "AND LONGER", lo: 0, hi: STEP as i32 - 1, start: 0, say: Say::Ticks },
    Knob { name: "KEY", lo: 0, hi: 127, start: 60, say: Say::Key },
    int("VELOCITY", 1, 127, 100),
    int("PAN", -64, 63, 0),
    int("MOD", 0, 127, 0),
    int("FINE PITCH", -100, 100, 0),
    pc("CHANCE", 1, 100, 100),
    int("RELEASE", 0, 127, 64),
    list("COLOUR", HUES, 0),
    list("SLIDE", OFF_ON, 0),
];

pub const ECHO: &[Knob] = &[
    int("TIMES", 1, 8, 3),
    list("STEP", RATES, 7),
    pc("FADE", 0, 90, 35),
    int("KEYS UP", -12, 12, 0),
    pc("LENGTH", 10, 100, 100),
    pc("SIDE TO SIDE", 0, 100, 0),
    list("ROUND THE END", OFF_ON, 0),
];

pub const EUCLID: &[Knob] = &[
    int("HITS", 1, 32, 5),
    int("STEPS", 2, 32, 16),
    int("TURN", 0, 31, 0),
    list("STEP", RATES, 0),
    int("ROUNDS", 1, 8, 1),
    pc("LENGTH", 5, 100, 100),
    pc("ACCENT", 0, 100, 0),
];

/// Where PROPERTIES' knobs stand for note `n`.
pub fn props_of(n: &Note, c: &Ctx) -> [i32; KNOBS] {
    let in_bar = n.at % c.bar.max(STEP);
    let own = [
        (n.at / c.bar.max(STEP)) as i32 + 1,
        (in_bar / STEP) as i32 + 1,
        (in_bar % STEP) as i32,
        (n.len / STEP) as i32,
        (n.len % STEP) as i32,
        n.pitch.into(),
        n.vel.into(),
        n.pan.into(),
        n.modulation.into(),
        n.fine.into(),
        n.chance.into(),
        n.release.into(),
        n.colour.into(),
        n.slide.into(),
    ];
    let mut k = [0; KNOBS];
    for ((k, v), knob) in k.iter_mut().zip(own).zip(PROPS) {
        *k = v.clamp(knob.lo, knob.hi);
    }
    k
}

/// PROPERTIES' knobs for the first of the chosen notes of `notes`, or of them all.
pub fn props_start(notes: &[Note], sel: &[usize], c: &Ctx) -> Option<[i32; KNOBS]> {
    split(notes, sel).1.first().map(|n| props_of(n, c))
}

/// A knob left where the first note has it changes nothing. One turned moves the notes in time or key as one,
/// and gives them all its length or level.
pub fn props(part: &mut [Note], k: &[i32; KNOBS], c: &Ctx) {
    let Some(&lead) = part.first() else { return };
    let own = props_of(&lead, c);
    let turned = |i: usize| k[i] != own[i];
    if (0..3).any(turned) {
        let to = i64::from(k[0] - 1) * i64::from(c.bar.max(STEP)) + i64::from((k[1] - 1) * STEP as i32 + k[2]);
        let by = to.max(0) - i64::from(lead.at);
        part.iter_mut().for_each(|n| n.at = (i64::from(n.at) + by).max(0) as u32);
    }
    if turned(3) || turned(4) {
        let len = (k[3] * STEP as i32 + k[4]).max(1) as u32;
        part.iter_mut().for_each(|n| n.len = len);
    }
    if turned(5) {
        let (lo, hi) = part.iter().fold((127, 0), |(lo, hi), n| (n.pitch.min(lo), n.pitch.max(hi)));
        let by = (k[5] - i32::from(lead.pitch)).clamp(-i32::from(lo), 127 - i32::from(hi));
        part.iter_mut().for_each(|n| n.pitch = (i32::from(n.pitch) + by) as u8);
    }
    for n in part.iter_mut() {
        if turned(6) {
            n.vel = k[6].clamp(1, 127) as u8;
        }
        if turned(7) {
            n.pan = k[7].clamp(-64, 63) as i8;
        }
        if turned(8) {
            n.modulation = k[8].clamp(0, 127) as u8;
        }
        if turned(9) {
            n.fine = k[9].clamp(-100, 100) as i8;
        }
        if turned(10) {
            n.chance = k[10].clamp(1, 100) as u8;
        }
        if turned(11) {
            n.release = k[11].clamp(0, 127) as u8;
        }
        if turned(12) {
            n.colour = k[12].clamp(0, COLOURS.len() as i32 - 1) as u8;
        }
        if turned(13) {
            n.slide = k[13] > 0;
        }
    }
}

/// Each note again and again a step later: quieter, as long as asked, keys higher or lower, from side to side.
/// Past the pattern's end they come round to its start, or run on.
pub fn echo(part: &[Note], k: &[i32; KNOBS], c: &Ctx) -> Vec<Note> {
    let step = rate(k[1], c);
    let (fade, long, side) = (1.0 - share(k[2]), share(k[4]), share(k[5]) * 63.0);
    let mut out = part.to_vec();
    for n in part {
        let mut vel = f32::from(n.vel);
        for e in 1..=k[0].clamp(1, 8) {
            vel *= fade;
            let key = i32::from(n.pitch) + e * k[3];
            if vel < 1.0 || !(0..128).contains(&key) {
                break;
            }
            let at = n.at + e as u32 * step;
            let pan = f32::from(n.pan) + if e % 2 == 1 { side } else { -side };
            out.push(Note {
                at: if k[6] > 0 && c.len > 0 { at % c.len } else { at },
                len: ((n.len as f32 * long) as u32).max(1),
                pitch: key as u8,
                vel: vel.round().max(1.0) as u8,
                pan: pan.clamp(-64.0, 63.0) as i8,
                slide: false,
                ..*n
            });
        }
    }
    out
}

/// The first of the notes, or the chord it starts, struck so many times spread as evenly as they go over so
/// many steps from where it stands, the whole turned round and played for so many rounds, in place of the notes.
pub fn euclid(part: &[Note], k: &[i32; KNOBS], c: &Ctx) -> Vec<Note> {
    let Some(first) = part.first() else { return Vec::new() };
    let mut chord: Vec<Note> = part.iter().take_while(|n| n.at == first.at).copied().collect();
    chord.dedup_by_key(|n| n.pitch);
    let (steps, step) = (k[1].clamp(2, 32) as u32, rate(k[3], c));
    let hits = (k[0].clamp(1, 32) as u32).min(steps);
    let turn = k[2].max(0) as u32 % steps;
    let len = ((step as f32 * share(k[5])) as u32).max(1);
    let soft = 1.0 - share(k[6]) * 0.6;
    let mut out = Vec::new();
    for round in 0..k[4].clamp(1, 8) as u32 {
        for i in 0..steps {
            let of = (i + steps - turn) % steps;
            if of * hits % steps < hits {
                let at = first.at + (round * steps + i) * step;
                // The rhythm's own first hit keeps its strength; the accent takes it from the others.
                let vel = |v: u8| if of == 0 { v } else { times(v, soft) };
                out.extend(chord.iter().map(|n| Note { at, len, vel: vel(n.vel), slide: false, ..*n }));
            }
        }
    }
    out
}

/// A command of this file done at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum More {
    /// A chord's lowest note over its highest, or its highest under its lowest.
    InvertUp,
    InvertDown,
    /// A step along the scale.
    KeyUp,
    KeyDown,
    /// Every note again an octave over or under it.
    OctaveOver,
    OctaveUnder,
    /// Notes twice on a key at a time lose one, and none runs into the next on its key.
    Tidy,
    /// Of what is chosen: each chord's highest note, its lowest, and every other start.
    Tops,
    Bass,
    EveryOther,
}

/// Those that change notes, and those that choose among them.
pub const MORE: [(&str, More); 7] = [
    ("INVERT UP", More::InvertUp),
    ("INVERT DOWN", More::InvertDown),
    ("IN KEY +1", More::KeyUp),
    ("IN KEY -1", More::KeyDown),
    ("OCTAVE OVER", More::OctaveOver),
    ("OCTAVE UNDER", More::OctaveUnder),
    ("TIDY", More::Tidy),
];
pub const CHOOSE: [(&str, More); 3] =
    [("TOP NOTES", More::Tops), ("BASS NOTES", More::Bass), ("EVERY OTHER", More::EveryOther)];

impl More {
    /// Whether it only chooses notes, and changes none.
    pub fn chooses(self) -> bool {
        matches!(self, More::Tops | More::Bass | More::EveryOther)
    }
}

/// Notes struck together, as ranges of `part`, which is in time order: each starts within `near` ticks of the
/// first of its chord.
fn struck(part: &[Note], near: u32) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (i, n) in part.iter().enumerate() {
        match out.last_mut() {
            Some(r) if n.at - part[r.start].at <= near => r.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}

/// Runs `m` on the chosen notes, or all.
pub fn quick(m: More, notes: &[Note], sel: &[usize], c: &Ctx) -> Picked {
    let near = c.snap / 2;
    if m.chooses() {
        return (notes.to_vec(), choose(m, notes, sel, near));
    }
    let (rest, mut part) = split(notes, sel);
    match m {
        More::InvertUp | More::InvertDown => {
            for chord in struck(&part, near).into_iter().filter(|r| r.len() > 1) {
                invert(&mut part[chord], m == More::InvertUp);
            }
        }
        More::KeyUp | More::KeyDown => {
            let by = if m == More::KeyUp { 1 } else { -1 };
            part.iter_mut().for_each(|n| n.pitch = along(n.pitch, by, c.root, c.scale));
        }
        More::OctaveOver | More::OctaveUnder => {
            let by = if m == More::OctaveOver { 12 } else { -12 };
            let there = |at: u32, key: i32| part.iter().any(|n| n.at == at && i32::from(n.pitch) == key);
            let copy = |n: &Note| {
                let key = i32::from(n.pitch) + by;
                ((0..128).contains(&key) && !there(n.at, key)).then_some(Note { pitch: key as u8, ..*n })
            };
            let copies: Vec<Note> = part.iter().filter_map(copy).collect();
            part.extend(copies);
        }
        More::Tidy => tidy(&mut part),
        More::Tops | More::Bass | More::EveryOther => {}
    }
    join(rest, part)
}

/// Time put in or taken out at `from`, `len` ticks of it. Put in, the notes from there on start that much later;
/// taken out, the notes that start in it go and those after it come that much earlier.
pub fn space(notes: &[Note], from: u32, len: u32, insert: bool) -> Vec<Note> {
    let moved = |n: &Note| match (n.at >= from, insert) {
        (false, _) => Some(*n),
        (true, true) => Some(Note { at: n.at + len, ..*n }),
        (true, false) if n.at >= from + len => Some(Note { at: n.at - len, ..*n }),
        (true, false) => None,
    };
    notes.iter().filter_map(moved).collect()
}

/// The chord's lowest note goes up by octaves until it is its highest, or the other way; one that would leave
/// the keyboard or land on another stays.
fn invert(chord: &mut [Note], up: bool) {
    let keys = || chord.iter().map(|n| i32::from(n.pitch));
    let (lo, hi) = (keys().min().unwrap_or(0), keys().max().unwrap_or(0));
    let (from, past, by) = if up { (lo, hi, 12) } else { (hi, lo, -12) };
    let mut to = from + by;
    while (to - past) * by <= 0 {
        to += by;
    }
    if (0..128).contains(&to)
        && let Some(n) = chord.iter_mut().find(|n| i32::from(n.pitch) == from)
    {
        n.pitch = to as u8;
    }
}

/// Of notes that start together on a key the longest stays, and a note that runs into the next on its key ends
/// where that one starts.
fn tidy(part: &mut Vec<Note>) {
    part.sort_by_key(|n| (n.pitch, n.at, std::cmp::Reverse(n.len)));
    part.dedup_by_key(|n| (n.pitch, n.at));
    for i in 1..part.len() {
        let (a, b) = (part[i - 1], part[i]);
        if a.pitch == b.pitch && a.at + a.len > b.at {
            part[i - 1].len = b.at - a.at;
        }
    }
    part.sort_by_key(|n| (n.at, n.pitch));
}

/// The places in `notes` that `m` chooses among the chosen, or all.
fn choose(m: More, notes: &[Note], sel: &[usize], near: u32) -> Vec<usize> {
    let mut of: Vec<usize> = if sel.is_empty() {
        (0..notes.len()).collect()
    } else {
        sel.iter().copied().filter(|&i| i < notes.len()).collect()
    };
    of.sort_by_key(|&i| (notes[i].at, notes[i].pitch));
    let part: Vec<Note> = of.iter().map(|&i| notes[i]).collect();
    let chords = struck(&part, near);
    let mut out: Vec<usize> = match m {
        More::EveryOther => chords.into_iter().step_by(2).flatten().map(|k| of[k]).collect(),
        _ => {
            let pick = |r: Range<usize>| {
                let key = |k: &usize| part[*k].pitch;
                if m == More::Tops { r.max_by_key(key) } else { r.min_by_key(key) }
            };
            chords.into_iter().filter_map(pick).map(|k| of[k]).collect()
        }
    };
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::super::Tool;
    use super::*;
    use crate::create::PPQ;

    const C: Ctx = Ctx { snap: STEP, bar: PPQ * 4, len: PPQ * 4, root: 0, scale: 1, lane: 0 };

    fn n(at: u32, len: u32, pitch: u8) -> Note {
        Note::new(at, len, pitch, 100)
    }

    fn at(v: &[Note]) -> Vec<(u32, u32, u8)> {
        let mut v: Vec<_> = v.iter().map(|n| (n.at, n.len, n.pitch)).collect();
        v.sort_unstable();
        v
    }

    fn knobs(t: Tool, set: &[(&str, i32)], from: [i32; KNOBS]) -> [i32; KNOBS] {
        let mut k = from;
        for (name, v) in set {
            k[t.knobs().iter().position(|k| k.name == *name).expect("a knob of the tool")] = *v;
        }
        k
    }

    #[test]
    fn properties_read_a_note_and_change_only_what_is_turned() {
        let mut a = n(PPQ * 4 + STEP * 3 + 5, STEP * 2 + 7, 64);
        (a.vel, a.pan, a.fine, a.release, a.colour, a.slide) = (90, -20, 15, 30, 4, true);
        let b = Note { modulation: 9, chance: 50, ..n(PPQ * 5, STEP, 67) };
        let notes = [b, a];
        let own = props_start(&notes, &[], &C).expect("there are notes");
        assert_eq!(own, [2, 4, 5, 2, 7, 64, 90, -20, 0, 15, 100, 30, 4, 1], "the earlier note's");
        let run = |set: &[(&str, i32)]| Tool::Props.run(&notes, &[], &knobs(Tool::Props, set, own), &C).0;
        assert_eq!(run(&[]), [a, b], "nothing turned, nothing changed");
        let moved = run(&[("BAR", 1), ("TICK", 0), ("KEY", 60)]);
        assert_eq!(at(&moved), [(STEP * 3, STEP * 2 + 7, 60), (STEP * 3 + 19, STEP, 63)], "moved as one");
        let set = run(&[("STEPS LONG", 4), ("AND LONGER", 0), ("VELOCITY", 127), ("PAN", 63), ("MOD", 127)]);
        assert!(set.iter().all(|n| (n.len, n.vel, n.pan, n.modulation) == (STEP * 4, 127, 63, 127)));
        assert_eq!((set[1].chance, set[1].colour, set[0].fine), (50, 0, 15), "the rest are their own");
        let set = run(&[("FINE PITCH", -100), ("CHANCE", 1), ("RELEASE", 127), ("COLOUR", 8), ("SLIDE", 0)]);
        assert!(set.iter().all(|n| (n.fine, n.chance, n.release, n.colour, n.slide) == (-100, 1, 127, 8, false)));
        let one = Tool::Props.run(&notes, &[0], &knobs(Tool::Props, &[("KEY", 127)], props_of(&b, &C)), &C);
        assert_eq!((one.0[0], one.0[1].pitch, one.1), (a, 127, vec![1]), "only the chosen note");
        assert!(props_start(&[], &[], &C).is_none());
    }

    #[test]
    fn echoes_fade_climb_and_come_round_the_end() {
        let run = |set: &[(&str, i32)]| {
            Tool::Echo.run(&[n(0, 48, 60)], &[], &knobs(Tool::Echo, set, Tool::Echo.start()), &C).0
        };
        let v = run(&[]);
        assert_eq!(at(&v), [(0, 48, 60), (48, 48, 60), (96, 48, 60), (144, 48, 60)]);
        assert_eq!(v.iter().map(|n| n.vel).collect::<Vec<_>>(), [100, 65, 42, 27]);
        let v = run(&[("TIMES", 2), ("KEYS UP", 7), ("LENGTH", 50), ("SIDE TO SIDE", 100), ("STEP", 10)]);
        assert_eq!(at(&v), [(0, 48, 60), (192, 24, 67), (384, 24, 74)]);
        assert_eq!(v.iter().map(|n| n.pan).collect::<Vec<_>>(), [0, 63, -63]);
        let v = run(&[("TIMES", 2), ("STEP", 10), ("ROUND THE END", 1)]);
        assert_eq!(at(&v), [(0, 48, 60), (0, 48, 60), (192, 48, 60)], "the second comes round");
        assert_eq!(run(&[("KEYS UP", 12), ("TIMES", 8)]).len(), 6, "none past the top key");
        assert_eq!(run(&[("FADE", 90), ("TIMES", 8)]).len(), 3, "none too quiet to hear");
    }

    #[test]
    fn even_hits_spread_turn_and_repeat() {
        let chord = [n(96, 10, 60), n(96, 10, 64), n(200, 10, 72)];
        let run = |set: &[(&str, i32)]| {
            let k = knobs(Tool::Euclid, set, Tool::Euclid.start());
            Tool::Euclid.run(&chord, &[], &k, &C).0
        };
        let steps = |v: &[Note]| {
            let mut s: Vec<u32> = v.iter().filter(|n| n.pitch == 60).map(|n| (n.at - 96) / STEP).collect();
            s.sort_unstable();
            s
        };
        let v = run(&[("HITS", 3), ("STEPS", 8)]);
        assert_eq!(steps(&v), [0, 3, 6]);
        assert!(v.len() == 6 && v.iter().all(|n| n.len == STEP && n.pitch != 72), "the chord, in place of the notes");
        assert_eq!(steps(&run(&[("HITS", 3), ("STEPS", 8), ("TURN", 1)])), [1, 4, 7]);
        assert_eq!(steps(&run(&[("HITS", 5), ("STEPS", 8)])), [0, 2, 4, 5, 7]);
        assert_eq!(steps(&run(&[("HITS", 32), ("STEPS", 4), ("ROUNDS", 2)])), [0, 1, 2, 3, 4, 5, 6, 7]);
        let v = run(&[("HITS", 2), ("STEPS", 4), ("ACCENT", 100), ("LENGTH", 50), ("STEP", 9)]);
        let got: Vec<_> = v.iter().filter(|n| n.pitch == 60).map(|n| (n.at, n.len, n.vel)).collect();
        assert_eq!(got, [(96, 48, 100), (96 + 192, 48, 40)]);
    }

    #[test]
    fn chords_turn_over_and_notes_step_along_the_key() {
        let chord = [n(0, 24, 60), n(2, 24, 64), n(0, 24, 67), n(96, 24, 50)];
        let run = |m: More, notes: &[Note], sel: &[usize]| quick(m, notes, sel, &C);
        assert_eq!(at(&run(More::InvertUp, &chord, &[]).0), [(0, 24, 67), (0, 24, 72), (2, 24, 64), (96, 24, 50)]);
        assert_eq!(at(&run(More::InvertDown, &chord, &[]).0), [(0, 24, 55), (0, 24, 60), (2, 24, 64), (96, 24, 50)]);
        let wide = [n(0, 24, 48), n(0, 24, 72)];
        assert_eq!(at(&run(More::InvertUp, &wide, &[]).0), [(0, 24, 72), (0, 24, 84)], "over the top, not onto it");
        let top = [n(0, 24, 120), n(0, 24, 127)];
        assert_eq!(at(&run(More::InvertUp, &top, &[]).0), at(&top), "no key to go to");
        // C major: E up a step is F, C down a step is B.
        assert_eq!(at(&run(More::KeyUp, &chord, &[1]).0)[2], (2, 24, 65));
        assert_eq!(at(&run(More::KeyDown, &chord, &[0]).0)[0], (0, 24, 59));
        let (v, sel) = run(More::OctaveOver, &[n(0, 24, 60), n(0, 24, 72), n(0, 24, 120)], &[]);
        assert_eq!(at(&v), [(0, 24, 60), (0, 24, 72), (0, 24, 84), (0, 24, 120)], "none twice, none off the keys");
        assert_eq!(sel.len(), 4);
        assert_eq!(at(&run(More::OctaveUnder, &[n(0, 24, 5), n(9, 24, 60)], &[]).0)[1], (9, 24, 48));
    }

    #[test]
    fn space_is_put_in_and_taken_out() {
        let notes = [n(0, 500, 60), n(96, 24, 62), n(100, 24, 64), n(192, 24, 65)];
        assert_eq!(at(&space(&notes, 96, 96, true)), [(0, 500, 60), (192, 24, 62), (196, 24, 64), (288, 24, 65)]);
        assert_eq!(
            at(&space(&notes, 96, 96, false)),
            [(0, 500, 60), (96, 24, 65)],
            "one that starts before stays whole"
        );
        assert_eq!(space(&notes, 600, 96, false), notes, "past the last note there is nothing to move");
    }

    #[test]
    fn tidying_drops_doubles_and_ends_overlaps() {
        let notes = [n(0, 100, 60), n(0, 30, 60), n(50, 100, 60), n(50, 10, 62), n(10, 500, 64)];
        let (v, _) = quick(More::Tidy, &notes, &[], &C);
        assert_eq!(at(&v), [(0, 50, 60), (10, 500, 64), (50, 10, 62), (50, 100, 60)]);
        let (v, sel) = quick(More::Tidy, &notes, &[1, 2], &C);
        assert_eq!((v.len(), sel), (5, vec![3, 4]), "the chosen ones only: nothing to drop among them");
        assert_eq!(v[3].len, 30);
    }

    #[test]
    fn the_top_the_bass_and_every_other_start_are_chosen() {
        let notes = [n(0, 24, 60), n(48, 24, 62), n(2, 24, 67), n(0, 24, 64), n(48, 24, 55), n(96, 24, 70)];
        let chosen = |m: More, sel: &[usize]| {
            let (v, got) = quick(m, &notes, sel, &C);
            assert_eq!(v, notes, "no note is changed or moved");
            got
        };
        assert_eq!(chosen(More::Tops, &[]), [1, 2, 5]);
        assert_eq!(chosen(More::Bass, &[]), [0, 4, 5]);
        assert_eq!(chosen(More::EveryOther, &[]), [0, 2, 3, 5]);
        assert_eq!(chosen(More::Tops, &[0, 3, 4]), [3, 4], "among the chosen");
        assert!(chosen(More::Bass, &[99]).is_empty());
        assert!(MORE.iter().all(|m| !m.1.chooses()) && CHOOSE.iter().all(|m| m.1.chooses()));
    }
}
