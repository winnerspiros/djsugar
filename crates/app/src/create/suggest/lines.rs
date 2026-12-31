//! Lines over chords: a melody of a bar's idea and its answers, a bass in several manners, and voices beside a tune.

use super::super::{Note, PPQ, STEP};
use super::{Changes, Chord, Home, dice};

/// How a melody's four bars take after one another: bars of one letter share their rhythm and their shape.
pub const FORMS: &[&str] = &["A A B A", "A B A C", "A A A B", "A B A B", "Free"];
const LETTERS: [[u32; 4]; 5] = [[0, 0, 1, 0], [0, 1, 0, 2], [0, 0, 0, 1], [0, 1, 0, 1], [0, 1, 2, 3]];
/// Melodies tried for one that is given.
const TAKES: u32 = 16;

/// What a melody is asked to be; shares are 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tune {
    pub idea: u32,
    pub busy: f32,
    pub leaps: f32,
    pub off_beat: f32,
    pub form: usize,
    /// The key it stays about, and how many semitones it goes either way.
    pub middle: u8,
    pub reach: u8,
}

/// A bar's idea: where notes start, and how many steps of the scale each moves from the one before.
#[derive(Clone, Debug, Default, PartialEq)]
struct Motif {
    at: Vec<u32>,
    moves: Vec<i32>,
}

/// How strong each sixteenth of a bar is.
fn strength(step: u32) -> f32 {
    match step {
        0 => 1.0,
        s if s % 8 == 0 => 0.85,
        s if s % 4 == 0 => 0.7,
        s if s % 2 == 0 => 0.42,
        _ => 0.1,
    }
}

fn motif(seed: u32, bar: u32, t: &Tune) -> Motif {
    let steps = (bar / STEP).max(1);
    // Where notes are wanted most: on the beat, or as asked between them, with some chance in it.
    let want = |s: u32| {
        let lean = match s % 4 {
            0 if s > 0 => -0.35,
            2 => 0.35,
            3 => 0.45,
            _ => 0.0,
        };
        strength(s) + t.off_beat * lean + 0.5 * dice(seed, s as usize, 2)
    };
    let mut by: Vec<u32> = (0..steps).collect();
    by.sort_by(|&a, &b| want(b).total_cmp(&want(a)));
    by.truncate(1 + (t.busy * (steps as f32 * 0.65 - 1.0)).round().max(0.0) as usize);
    by.sort_unstable();
    let (mut moves, mut leapt) = (Vec::with_capacity(by.len()), 0);
    for i in 0..by.len() {
        let d = |what| dice(seed, i, what);
        // Up through the first half of the bar and down the second, more often than not.
        let up = d(3) < if i * 2 < by.len() { 0.66 } else { 0.36 };
        let far = if d(4) < t.leaps * 0.6 {
            2 + (d(5) * 3.0) as i32
        } else if d(5) < 0.12 {
            0
        } else {
            1
        };
        // After a leap a step back the other way.
        let by = if leapt != 0 { -leapt } else { if up { far } else { -far } };
        leapt = if leapt == 0 && far > 2 { by.signum() } else { 0 };
        moves.push(by);
    }
    Motif { at: by.into_iter().map(|s| s * STEP).collect(), moves }
}

/// The idea of the first bar `own` plays, its highest notes alone; none when it plays nothing.
fn taken(own: &[Note], home: &Home, bar: u32) -> Option<Motif> {
    let first = own.iter().map(|n| n.at / bar).min()?;
    let mut line: Vec<&Note> = own.iter().filter(|n| n.at / bar == first).collect();
    line.sort_by_key(|n| (n.at, std::cmp::Reverse(n.pitch)));
    line.dedup_by_key(|n| n.at);
    let ladder = home.keys(0, 127);
    let rung = |n: &Note| ladder.partition_point(|k| *k < n.pitch) as i32;
    let moves = std::iter::once(0).chain(line.windows(2).map(|w| rung(w[1]) - rung(w[0]))).collect();
    Some(Motif { at: line.iter().map(|n| n.at % bar).collect(), moves })
}

/// One go at a melody over `bars` from bar `from`.
fn take(
    seed: u32,
    own: Option<&Motif>,
    home: &Home,
    on: &Changes,
    t: &Tune,
    (bar, from, bars): (u32, u32, u32),
) -> Vec<Note> {
    let ladder = home.keys(t.middle.saturating_sub(t.reach), t.middle.saturating_add(t.reach).min(127));
    if ladder.is_empty() {
        return Vec::new();
    }
    let letters = LETTERS[t.form.min(LETTERS.len() - 1)];
    let mid = ladder.partition_point(|k| *k < t.middle).min(ladder.len() - 1) as i32;
    let mut out: Vec<Note> = Vec::new();
    let mut at = mid;
    for b in 0..bars {
        let letter = letters[b as usize % 4];
        let made;
        let m = match own {
            Some(m) if letter == 0 => m,
            _ => {
                // Without a round to repeat, every bar is new.
                let free = if t.form + 1 >= LETTERS.len() { b } else { letter };
                made = motif(seed.wrapping_mul(31) + free, bar, t);
                &made
            }
        };
        // Bars that take after each other set out from the same place.
        if letter == 0 {
            at = mid;
        }
        for (i, (&start, &by)) in m.at.iter().zip(&m.moves).enumerate() {
            let when = (from + b) * bar + start;
            let next = m.at.get(i + 1).copied().unwrap_or(bar);
            let chord = on.at(when);
            let ends = b + 1 == bars && i + 1 == m.at.len();
            let held = next - start >= PPQ || ends;
            let strong = start.is_multiple_of(PPQ) || held;
            let to = at + by;
            let cost = |k: i32| {
                let key = ladder[k as usize];
                let away = (k - to).abs() as f32 * 0.55;
                let out = ((k - mid) as f32 / (ladder.len() as f32 * 0.5)).powi(2) * 0.5;
                let fits = match (chord.has(key), strong) {
                    (true, _) => 0.0,
                    // A semitone over the chord, held or on the beat, is a wrong note.
                    (_, true) if chord.has(key + 11) => 2.6,
                    (_, true) => 1.3,
                    // Between beats what is stepped through may be anything of the scale.
                    _ => 0.35 * (k - at).abs().saturating_sub(1).min(3) as f32,
                };
                let again = if k == at && by != 0 { 0.5 } else { 0.0 };
                let home = if ends && key % 12 != home.root && chord.has(home.root) { 0.8 } else { 0.0 };
                away + out + fits + again + home
            };
            let best = (0..ladder.len() as i32).min_by(|&a, &b| cost(a).total_cmp(&cost(b))).unwrap_or(mid);
            // The last note of a bar is not held on past a beat, but the last of all is.
            let long = if i + 1 == m.at.len() && !ends { (next - start).min(PPQ) } else { next - start };
            let vel = 84.0 + 20.0 * strength(start / STEP) + 6.0 * dice(seed, when as usize, 6);
            out.push(Note::new(when, long.max(1), ladder[best as usize], vel as u8));
            at = best;
        }
    }
    out
}

/// How much a melody has of what makes one sing: mostly steps, few notes twice in a row, several pitches, one top.
fn sings(v: &[Note], leaps: f32) -> f32 {
    if v.len() < 3 {
        return v.len() as f32;
    }
    let by: Vec<u8> = v.windows(2).map(|w| w[0].pitch.abs_diff(w[1].pitch)).collect();
    let share = |f: &dyn Fn(u8) -> bool| by.iter().filter(|b| f(**b)).count() as f32 / by.len() as f32;
    let steps = share(&|b| (1..=2).contains(&b));
    let mut keys: Vec<u8> = v.iter().map(|n| n.pitch).collect();
    let top = keys.iter().max().copied().unwrap_or(0);
    let tops = keys.iter().filter(|k| **k == top).count();
    keys.sort_unstable();
    keys.dedup();
    let one = if tops * 6 <= v.len().max(6) { 0.3 } else { 0.0 };
    one + keys.len().min(7) as f32 * 0.12
        - (steps - (0.8 - 0.5 * leaps)).abs() * 1.5
        - share(&|b| b == 0) * 1.6
        - share(&|b| b > 9) * 1.2
}

/// A melody over the chords `on` for `bars` bars from bar `from`: the best of several goes. With `own` notes, its
/// first idea is theirs.
pub fn melody(own: &[Note], home: &Home, on: &Changes, t: &Tune, bar: u32, (from, bars): (u32, u32)) -> Vec<Note> {
    let bar = bar.max(STEP);
    let theirs = taken(own, home, bar);
    let goes = (0..TAKES).map(|k| take(t.idea * 97 + k, theirs.as_ref(), home, on, t, (bar, from, bars)));
    goes.max_by(|a, b| sings(a, t.leaps).total_cmp(&sings(b, t.leaps))).unwrap_or_default()
}

/// The manners of a bass line.
pub const BASSES: &[&str] = &["Held", "With the kick", "Eighths", "Octaves", "Off beat", "Walking"];
/// The lowest key a bass is given, in the octave asked for as 1.
const LOWEST: i32 = 28;

/// A bass line for `len` ticks of the chords `on`, in `manner` of [`BASSES`]: on the `kicks`, where that is its manner.
/// `moves` of the notes that may (0 to 1) leave the root, and the last before another chord leads to it.
pub fn bass(
    home: &Home,
    on: &Changes,
    kicks: &[u32],
    manner: usize,
    (idea, moves, octave): (u32, f32, u8),
    (bar, len): (u32, u32),
) -> Vec<Note> {
    let low = LOWEST + 12 * (i32::from(octave.max(1)) - 1);
    let root = |c: Chord| low + (i32::from(c.root) - low).rem_euclid(12);
    let round = |every: u32, from: u32| (from..len).step_by(every as usize).collect::<Vec<u32>>();
    let held = |on: &Changes| {
        let starts = (0..len).step_by(on.slot as usize);
        starts.filter(|&at| at == 0 || at % bar == 0 || on.at(at) != on.at(at - 1)).collect::<Vec<u32>>()
    };
    let mut at = match manner {
        1 if !kicks.is_empty() => kicks.iter().copied().filter(|k| *k < len).collect(),
        // No kick to go with: as one would play.
        1 => (0..len).step_by(PPQ as usize * 2).flat_map(|b| [b, b + 3 * STEP]).filter(|t| *t < len).collect(),
        2 | 3 => round(PPQ / 2, 0),
        4 => round(PPQ, PPQ / 2),
        5 => round(PPQ, 0),
        _ => held(on),
    };
    at.sort_unstable();
    at.dedup();
    let most = match manner {
        0 => bar,
        1 | 5 => PPQ,
        _ => PPQ / 2,
    };
    let mut out: Vec<Note> = Vec::with_capacity(at.len());
    for (i, &t) in at.iter().enumerate() {
        let next = at.get(i + 1).copied().unwrap_or(len);
        let (c, then) = (on.at(t), on.at(next % len.max(1)));
        let here = root(c);
        let first = i == 0 || on.at(at[i - 1]) != c || t % bar == 0;
        let roll = dice(idea, i, 7);
        let fifth = here + i32::from(c.fifth) - if here + i32::from(c.fifth) > low + 14 { 12 } else { 0 };
        let mut key = here;
        if manner == 3 && t % PPQ != 0 {
            key = here + 12;
        } else if !first && manner == 5 {
            // Through the chord, a different way each idea.
            let way = (dice(idea, (t / bar) as usize, 10) * 3.0) as usize;
            key = [here + i32::from(c.third), fifth, here + 12][((t % bar / PPQ) as usize + way) % 3];
        } else if !first && roll < moves {
            key = if dice(idea, i, 8) < 0.6 { fifth } else { here + 12 };
        }
        if then != c && !first && manner != 0 && (manner == 5 || dice(idea, i, 9) < moves) {
            // A step of the scale from the root it leads to, from the side it is on.
            let to = root(then);
            let side = if key < to { [-1, -2] } else { [2, 1] };
            key = side.iter().map(|s| to + s).find(|k| home.has(*k as u8)).unwrap_or(key);
        }
        let vel = if first { 108 } else { 92 + (roll * 10.0) as u8 };
        out.push(Note::new(t, (next - t).min(most).max(1), key.clamp(0, 127) as u8, vel));
    }
    out
}

/// Where voices stand to a tune.
pub const SIDES: &[&str] = &["Under", "Over", "Both"];

/// `count` voices beside `tune`, a third apart or `wide` a sixth, of the chords where a note lasts and of the scale
/// where it passes; `loud` of the tune's own velocity.
pub fn voices(tune: &[Note], home: &Home, on: &Changes, count: usize, side: usize, wide: bool, loud: f32) -> Vec<Note> {
    let mut line: Vec<&Note> = tune.iter().filter(|n| !n.mute).collect();
    line.sort_by_key(|n| (n.at, std::cmp::Reverse(n.pitch)));
    // One voice of the tune is followed: the top one, where several start together.
    line.dedup_by_key(|n| n.at);
    let ladder = home.keys(0, 127);
    let gap = if wide { 5 } else { 2 };
    let mut out = Vec::with_capacity(line.len() * count);
    for n in line {
        let chord = on.at(n.at);
        let rung = ladder.partition_point(|k| *k < n.pitch) as i32;
        let lasts = n.len >= PPQ / 2 || n.at.is_multiple_of(PPQ);
        let mut used = vec![n.pitch];
        for v in 0..count as i32 {
            let up = side == 1 || (side == 2 && v % 2 == 1);
            let nth = if side == 2 { v / 2 + 1 } else { v + 1 };
            let want = rung + if up { gap * nth } else { -gap * nth };
            let cost = |k: i32| {
                let key = ladder[k as usize];
                // Never within a tone of another voice, nor on the tune's wrong side.
                let near = used.iter().any(|u| u.abs_diff(key) < 3);
                let wrong = if up { key < n.pitch } else { key > n.pitch };
                let off = if chord.has(key) || !lasts { 0 } else { 3 };
                (k - want).abs() * 2 + off + if near || wrong { 40 } else { 0 }
            };
            let Some(k) = (0..ladder.len() as i32).min_by_key(|&k| cost(k)).filter(|&k| cost(k) < 40) else { continue };
            let pitch = ladder[k as usize];
            used.push(pitch);
            let vel = (f32::from(n.vel) * loud).round().clamp(1.0, 127.0) as u8;
            out.push(Note { pitch, vel, ..*n });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::{MAJOR, MINOR, Setting, Taste, harmony, write};
    use super::*;
    use crate::create::in_scale;

    const BAR: u32 = PPQ * 4;
    const PLAIN: Tune = Tune { idea: 1, busy: 0.5, leaps: 0.3, off_beat: 0.2, form: 0, middle: 72, reach: 10 };

    /// C, A minor, F, G: a bar each.
    fn four() -> (Home, Changes) {
        let of = |root, third| Chord { root, third, fifth: 7 };
        (Home::new(0, MAJOR), Changes { slot: BAR, chords: vec![of(0, 4), of(9, 3), of(5, 4), of(7, 4)] })
    }

    #[test]
    fn melodies_sing_over_their_chords() {
        let (home, on) = four();
        for idea in 1..=30 {
            for form in 0..FORMS.len() {
                let t = Tune { idea, form, ..PLAIN };
                let v = melody(&[], &home, &on, &t, BAR, (0, 4));
                assert_eq!(v, melody(&[], &home, &on, &t, BAR, (0, 4)), "the same each time");
                assert!(v.len() >= 8, "idea {idea}: {} notes", v.len());
                assert!(v.iter().all(|n| in_scale(n.pitch, 0, MAJOR) && n.pitch.abs_diff(72) <= 10));
                assert!(v.iter().all(|n| n.len > 0 && n.at + n.len <= 4 * BAR));
                assert!(v.windows(2).all(|w| w[0].at + w[0].len <= w[1].at), "one note at a time");
                let beats: Vec<&Note> = v.iter().filter(|n| n.at % PPQ == 0).collect();
                let on_chord = beats.iter().filter(|n| on.at(n.at).has(n.pitch)).count();
                assert!(on_chord * 10 >= beats.len() * 7, "idea {idea}: {on_chord} of {} beats fit", beats.len());
                let far = v.windows(2).filter(|w| w[0].pitch.abs_diff(w[1].pitch) > 9).count();
                assert!(far * 8 <= v.len(), "idea {idea}: {far} wide leaps in {}", v.len());
            }
        }
    }

    #[test]
    fn bars_of_one_letter_share_their_rhythm_and_knobs_change_the_tune() {
        let (home, on) = four();
        let make = |t: &Tune| melody(&[], &home, &on, t, BAR, (0, 4));
        let bar =
            |v: &[Note], b: u32| -> Vec<u32> { v.iter().filter(|n| n.at / BAR == b).map(|n| n.at % BAR).collect() };
        for idea in 1..=10 {
            let v = make(&Tune { idea, ..PLAIN });
            assert_eq!((bar(&v, 0), bar(&v, 0)), (bar(&v, 1), bar(&v, 3)), "A A B A");
        }
        let count = |busy: f32| make(&Tune { busy, ..PLAIN }).len();
        assert!(count(0.1) < count(0.5) && count(0.5) < count(1.0));
        let off = |off_beat: f32| -> usize {
            (1..=10)
                .map(|idea| make(&Tune { idea, off_beat, ..PLAIN }).iter().filter(|n| n.at % PPQ != 0).count())
                .sum()
        };
        assert!(off(1.0) > off(0.0));
        let ideas: std::collections::HashSet<Vec<(u32, u8)>> =
            (1..=20).map(|idea| make(&Tune { idea, ..PLAIN }).iter().map(|n| (n.at, n.pitch)).collect()).collect();
        assert!(ideas.len() >= 18, "{} of 20 differ", ideas.len());
    }

    #[test]
    fn a_melody_goes_on_from_ones_own() {
        let (home, on) = four();
        let own = [(0, 72), (36, 74), (48, 76), (96, 79)].map(|(at, k)| Note::new(at, 24, k, 100));
        let v = melody(&own, &home, &on, &PLAIN, BAR, (1, 4));
        assert_eq!(v[0].at, BAR, "after it");
        let first: Vec<u32> = v.iter().filter(|n| n.at / BAR == 1).map(|n| n.at % BAR).collect();
        assert_eq!(first, [0, 36, 48, 96], "in its rhythm");
        let keys: Vec<u8> = v.iter().take(4).map(|n| n.pitch).collect();
        assert!(keys[3] > keys[0], "and its shape: {keys:?}");
    }

    #[test]
    fn basses_stand_on_their_chords_in_every_manner() {
        let (home, on) = four();
        let kicks = [0, 60, 240, 384, 500, 768, 1152, 9000];
        for (manner, name) in BASSES.iter().enumerate() {
            for idea in 1..=10 {
                for octave in 1..=3 {
                    let v = bass(&home, &on, &kicks, manner, (idea, 0.5, octave), (BAR, 4 * BAR));
                    let low = 28 + 12 * (octave - 1);
                    assert!(!v.is_empty(), "{name}");
                    for n in &v {
                        assert!(n.len > 0 && n.at + n.len <= 4 * BAR && in_scale(n.pitch, 0, MAJOR), "{n:?}");
                        assert!((low - 2..low + 25).contains(&n.pitch), "{name}: {n:?}");
                        if n.at % BAR == 0 {
                            assert_eq!(n.pitch % 12, on.at(n.at).root, "{name}: a chord starts on its root");
                        }
                    }
                }
            }
        }
        let with = bass(&home, &on, &kicks, 1, (1, 0.0, 1), (BAR, 4 * BAR));
        assert_eq!(with.iter().map(|n| n.at).collect::<Vec<_>>(), kicks[..7]);
        assert!(with.iter().all(|n| n.pitch % 12 == on.at(n.at).root), "no moves asked for, none made");
        let held = bass(&home, &on, &[], 0, (1, 0.0, 1), (BAR, 4 * BAR));
        assert_eq!(held.iter().map(|n| (n.at, n.len)).collect::<Vec<_>>(), [0, 1, 2, 3].map(|b| (b * BAR, BAR)));
        let walk = bass(&home, &on, &[], 5, (1, 0.5, 1), (BAR, 4 * BAR));
        assert_eq!(walk.len(), 16);
        for w in walk.windows(2).filter(|w| w[1].at % BAR == 0) {
            assert!((1..=2).contains(&w[0].pitch.abs_diff(w[1].pitch)), "it leads to the next root: {w:?}");
        }
    }

    #[test]
    fn voices_keep_off_the_tune_and_on_the_chords() {
        let (home, on) = four();
        let tune = melody(&[], &home, &on, &PLAIN, BAR, (0, 4));
        for (side, name) in SIDES.iter().enumerate() {
            for wide in [false, true] {
                let v = voices(&tune, &home, &on, 2, side, wide, 0.7);
                assert!(v.len() > tune.len(), "{name}");
                for n in &v {
                    let t = tune.iter().find(|t| t.at == n.at).expect("with a note of the tune");
                    assert!(n.pitch.abs_diff(t.pitch) >= 3 && n.vel < t.vel && in_scale(n.pitch, 0, MAJOR));
                    assert!(side != 0 || n.pitch < t.pitch);
                    assert!(side != 1 || n.pitch > t.pitch);
                }
                let lasting = v.iter().filter(|n| n.len >= PPQ / 2);
                let (fit, all) = lasting.fold((0, 0), |(f, a), n| (f + usize::from(on.at(n.at).has(n.pitch)), a + 1));
                assert!(fit * 10 >= all * 7, "{fit} of {all} on the chord");
            }
        }
    }

    #[test]
    fn what_was_written_is_heard_back_as_the_same_chords() {
        for (root, scale) in [(0, MAJOR), (9, MINOR), (4, MINOR), (7, MAJOR)] {
            let home = Home::new(root, scale);
            for idea in 1..=12 {
                let chords = harmony(&[Default::default(); 4], &home, Taste::new(idea, 0.3));
                let on = Changes { slot: BAR, chords };
                let set = Setting { size: 3, spread: 2, stroke: 1, middle: 60 };
                let v = write(&on, &home, set, BAR, BAR * 4);
                let back = Changes::hear(&v, &home, BAR, BAR * 4);
                for b in 0..4 {
                    assert_eq!(back.at(b * BAR), on.at(b * BAR), "bar {b} of idea {idea} in {root} {scale}");
                }
            }
        }
    }
}
