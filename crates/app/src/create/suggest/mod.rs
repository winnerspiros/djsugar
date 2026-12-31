//! Ideas that listen to the song: the chords that fit what is played, set out so that each moves little from the one
//! before, and in [`lines`] a melody, a bass line and voices beside a tune that follow them. The same idea of the same
//! notes always comes out the same.

use super::{Note, PPQ, SCALES, STEP};

mod lines;
pub use lines::{BASSES, FORMS, SIDES, Tune, bass, melody, voices};

const MAJOR: usize = 1;
const MINOR: usize = 2;

/// A repeatable random number, 0 to 1, for place `i` and purpose `what` of idea `seed`.
fn dice(seed: u32, i: usize, what: u32) -> f32 {
    let x = super::ideas::mix(seed.wrapping_mul(0x2545_F491) ^ (i as u32).wrapping_mul(0x0100_0193) ^ what << 25);
    (super::ideas::mix(x) >> 8) as f32 / (1 << 24) as f32
}

/// Three notes stacked on a pitch class, the upper two as semitones over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chord {
    pub root: u8,
    pub third: u8,
    pub fifth: u8,
}

impl Chord {
    fn new(root: u8, third: u8, fifth: u8) -> Self {
        Self { root: root % 12, third, fifth }
    }

    /// Whether `key` is one of its notes, in any octave.
    pub fn has(self, key: u8) -> bool {
        let over = (key + 12 - self.root) % 12;
        over == 0 || over == self.third || over == self.fifth
    }

    /// Its notes over its root: three, with the scale's own seventh for four, and its ninth for five, where the fifth
    /// is left out to keep them apart.
    fn over(self, size: usize, home: &Home) -> Vec<u8> {
        let own = |by: &u8| home.has(self.root + by);
        let mut v = vec![0, self.third, self.fifth];
        if size > 3 {
            v.extend([10, 11].iter().find(|b| own(b)));
        }
        if size > 4 && own(&2) {
            v.remove(2);
            v.push(2);
        }
        v
    }
}

/// The key ideas keep to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Home {
    pub root: u8,
    /// The scale lines run along, and the seven notes chords are stacked in.
    steps: &'static [u8],
    seven: &'static [u8],
}

impl Home {
    /// Scale `scale` of [`SCALES`] on `root`; for the chromatic one, which is no key, major.
    pub fn new(root: u8, scale: usize) -> Self {
        let steps = SCALES[if scale == 0 { MAJOR } else { scale.min(SCALES.len() - 1) }].1;
        let seven = match steps.len() {
            7 => steps,
            _ if steps.contains(&3) && !steps.contains(&4) => SCALES[MINOR].1,
            _ => SCALES[MAJOR].1,
        };
        Self { root: root % 12, steps, seven }
    }

    fn minor(&self) -> bool {
        !self.seven.contains(&4)
    }

    fn has(&self, key: u8) -> bool {
        self.seven.contains(&((key + 12 - self.root) % 12))
    }

    /// The keys of the scale from `lo` to `hi`.
    fn keys(&self, lo: u8, hi: u8) -> Vec<u8> {
        (lo..=hi.min(127)).filter(|k| self.steps.contains(&((k + 12 - self.root) % 12))).collect()
    }
}

/// The key `notes` are in, as a root and a place in [`SCALES`]; none when they are too few to tell.
pub fn key_of(notes: &[Note]) -> Option<(u8, usize)> {
    let end = notes.iter().map(|n| n.at + n.len).max()?;
    let heard = listen(notes, end, 1).pop()?;
    if heard.weight.iter().filter(|w| **w > 0.0).count() < 3 {
        return None;
    }
    let key = sugar_analysis::key_of(&heard.weight)?;
    Some((key.tonic, if key.minor { MINOR } else { MAJOR }))
}

/// What is played over one chord's time: how much of each pitch class, and the lowest key when it is a bass's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heard {
    pub weight: [f32; 12],
    pub low: Option<u8>,
}

/// Under this key a note is the bass, which tells what chord stands on it.
const LOW: u8 = 50;

/// What `notes` play in each of `count` stretches of `slot` ticks: long and loud notes count for more, and those
/// struck on the beat.
pub fn listen(notes: &[Note], slot: u32, count: usize) -> Vec<Heard> {
    let slot = slot.max(1);
    let mut out = vec![Heard::default(); count];
    for n in notes.iter().filter(|n| !n.mute) {
        let first = (n.at / slot) as usize;
        for (k, h) in out.iter_mut().enumerate().skip(first) {
            let from = k as u32 * slot;
            if from >= n.at + n.len {
                break;
            }
            let held = (n.at + n.len).min(from + slot) - n.at.max(from);
            let accent = match n.at.checked_sub(from) {
                Some(0) => 1.6,
                Some(at) if at % PPQ == 0 => 1.25,
                _ => 1.0,
            };
            let loud = f32::from(n.vel) / 127.0;
            h.weight[usize::from(n.pitch % 12)] += held as f32 / PPQ as f32 * accent * loud;
            if n.pitch < LOW && held * 4 >= slot.min(n.len * 4) {
                h.low = Some(h.low.map_or(n.pitch, |l| l.min(n.pitch)));
            }
        }
    }
    out
}

/// A chord that may be chosen: its place in the key when it is of the key, how far from it otherwise, and for one
/// that leans on another, the root of that.
#[derive(Clone, Copy, Debug)]
struct Choice {
    chord: Chord,
    degree: Option<usize>,
    strange: f32,
    leans: Option<u8>,
}

/// How little each chord of the key wants the next, 0 what is heard most, in a major key and a minor one.
const MOVES: [[[f32; 7]; 7]; 2] = [
    [
        [0.6, 0.5, 0.7, 0.1, 0.1, 0.1, 1.0],
        [0.6, 0.9, 0.8, 0.5, 0.0, 0.6, 0.7],
        [0.8, 0.6, 0.9, 0.2, 0.6, 0.1, 1.0],
        [0.2, 0.4, 0.7, 0.8, 0.0, 0.4, 0.8],
        [0.0, 0.8, 0.7, 0.4, 0.8, 0.1, 1.0],
        [0.5, 0.3, 0.5, 0.0, 0.2, 0.8, 1.0],
        [0.0, 0.9, 0.4, 0.8, 0.7, 0.5, 1.0],
    ],
    [
        [0.6, 0.8, 0.5, 0.2, 0.3, 0.0, 0.1],
        [0.7, 1.0, 0.8, 0.8, 0.0, 0.8, 0.7],
        [0.5, 0.9, 0.9, 0.4, 0.6, 0.1, 0.1],
        [0.2, 0.7, 0.6, 0.8, 0.1, 0.4, 0.1],
        [0.0, 0.9, 0.7, 0.4, 0.9, 0.2, 0.6],
        [0.4, 0.7, 0.2, 0.3, 0.3, 0.8, 0.0],
        [0.0, 0.9, 0.1, 0.6, 0.6, 0.2, 0.9],
    ],
];
/// The same by how many semitones the root goes up, where one of the two is not of the key.
const LEAPS: [f32; 12] = [0.9, 0.7, 0.4, 0.7, 0.7, 0.1, 1.4, 0.4, 0.6, 0.5, 0.4, 0.7];
/// How little each chord of the key wants to be the first, and the last before it all comes round again.
const FIRST: [f32; 7] = [0.0, 0.6, 0.7, 0.35, 0.6, 0.25, 1.0];
const LAST: [f32; 7] = [0.15, 0.35, 0.6, 0.1, 0.0, 0.4, 0.2];

/// The triads stacked on the steps of `seven` over `root`, with each one's step.
fn stacked(root: u8, seven: &[u8]) -> impl Iterator<Item = (usize, Chord)> {
    (0..7).filter_map(move |d| {
        let at = |k: usize| seven[k % 7] + 12 * (k / 7) as u8;
        let (third, fifth) = (at(d + 2) - at(d), at(d + 4) - at(d));
        let plain = matches!((third, fifth), (3 | 4, 7) | (3, 6) | (4, 8));
        plain.then(|| (d, Chord::new(root + seven[d], third, fifth)))
    })
}

/// Every chord there is to choose from: the key's own, the major fifth of a minor key, those of its other mode, and
/// the ones that lead to a chord of the key as its fifth does to it.
fn choices(home: &Home) -> Vec<Choice> {
    let mut out: Vec<Choice> = stacked(home.root, home.seven)
        .map(|(d, chord)| {
            let strange = if chord.fifth == 7 { 0.0 } else { 0.5 };
            Choice { chord, degree: Some(d), strange, leans: None }
        })
        .collect();
    let own: Vec<Chord> = out.iter().filter(|c| c.strange == 0.0).map(|c| c.chord).collect();
    let mut add = |chord: Chord, strange: f32, leans: Option<u8>| {
        if out.iter().all(|c| c.chord != chord) {
            out.push(Choice { chord, degree: None, strange, leans });
        }
    };
    if home.minor() {
        add(Chord::new(home.root + 7, 4, 7), 0.35, Some(home.root));
    }
    let other = SCALES[if home.minor() { MAJOR } else { MINOR }].1;
    stacked(home.root, other).filter(|c| c.1.fifth == 7).for_each(|(_, c)| add(c, 0.9, None));
    own.iter().for_each(|c| add(Chord::new(c.root + 7, 4, 7), 0.8, Some(c.root)));
    out
}

/// How chords are chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Taste {
    /// Which answer: the first is the plainest one, the others each their own.
    pub idea: u32,
    /// How gladly the key is left, 0 to 1.
    pub surprise: f32,
    /// How much what is heard counts against what usually follows what.
    pub heed: f32,
}

impl Taste {
    /// Chords put under a tune.
    pub fn new(idea: u32, surprise: f32) -> Self {
        Self { idea, surprise, heed: 2.5 }
    }

    /// The chords that are there already, heard.
    pub const HEAR: Self = Self { idea: 1, surprise: 0.6, heed: 9.0 };
}

/// What it costs to play `c` over `h`.
fn against(h: &Heard, c: Chord, heed: f32) -> f32 {
    let whole: f32 = h.weight.iter().sum();
    if whole <= 1e-6 {
        return 0.0;
    }
    let of = |by: u8| h.weight[usize::from((c.root + by) % 12)] / whole;
    let fits = of(0) + of(c.third) + 0.9 * of(c.fifth);
    // A semitone over one of its notes is what grates.
    let grates: f32 = [0, c.third, c.fifth].iter().filter(|t| !c.has(c.root + **t + 1)).map(|t| of(t + 1)).sum();
    let stands = match h.low {
        Some(l) if l % 12 == c.root => 0.25,
        Some(l) if c.has(l) => 0.05,
        _ => 0.0,
    };
    heed * (1.0 - fits + 0.6 * grates - stands)
}

fn follows(a: &Choice, b: &Choice, home: &Home) -> f32 {
    match (a.leans, a.degree, b.degree) {
        (Some(to), ..) if to == b.chord.root => 0.0,
        (Some(_), ..) => 1.4,
        (_, Some(a), Some(b)) => MOVES[usize::from(home.minor())][a][b],
        _ => LEAPS[usize::from((b.chord.root + 12 - a.chord.root) % 12)],
    }
}

/// A chord for each of `heard`: together the best way through them all by how each fits what is played, what
/// usually follows what, and the taste asked for. Where nothing is played, four go round.
pub fn harmony(heard: &[Heard], home: &Home, t: Taste) -> Vec<Chord> {
    const ROUND: usize = 4;
    let silent = heard.iter().all(|h| h.weight.iter().all(|w| *w <= 0.0));
    if heard.len() > ROUND && silent {
        let round = harmony(&heard[..ROUND], home, t);
        return round.iter().copied().cycle().take(heard.len()).collect();
    }
    let all = choices(home);
    let hearing = t.heed > 5.0;
    // With no tune to fit, the ideas have nothing but chance to tell them apart.
    let chance = if silent { 0.95 } else { 0.45 };
    let loose = if t.idea > 1 { chance } else { 0.0 } + if hearing { 0.0 } else { 0.9 * t.surprise };
    // The more surprise, the freer of the tune too.
    let heed = if hearing { t.heed } else { t.heed * (1.0 - 0.45 * t.surprise) };
    let price = 2.2 * (1.0 - t.surprise).max(0.05);
    let own = |k: usize, i: usize| {
        let c = &all[i];
        let place = |of: &[f32; 7]| if hearing { 0.0 } else { c.degree.map_or(0.7, |d| of[d]) };
        let ends = if k == 0 { place(&FIRST) } else { 0.0 } + if k + 1 == heard.len() { place(&LAST) } else { 0.0 };
        // Off the key only as far as asked: at none, never.
        let off = if t.surprise <= 0.0 && c.degree.is_none() { 9.0 } else { c.strange * price };
        against(&heard[k], c.chord, heed) + off + ends + loose * dice(t.idea, k * 64 + i, 1)
    };
    let Some(last) = heard.len().checked_sub(1) else { return Vec::new() };
    let mut cost: Vec<f32> = (0..all.len()).map(|i| own(0, i)).collect();
    let mut back: Vec<Vec<usize>> = Vec::with_capacity(last);
    for k in 1..=last {
        let mut from = Vec::with_capacity(all.len());
        let next = (0..all.len())
            .map(|i| {
                let step = |j: usize| {
                    // Heard, a chord that goes on is no change at all.
                    cost[j] + if hearing && i == j { 0.0 } else { follows(&all[j], &all[i], home) }
                };
                let best = (0..all.len()).min_by(|&a, &b| step(a).total_cmp(&step(b))).unwrap_or(0);
                from.push(best);
                step(best) + own(k, i)
            })
            .collect();
        cost = next;
        back.push(from);
    }
    let mut at = (0..all.len()).min_by(|&a, &b| cost[a].total_cmp(&cost[b])).unwrap_or(0);
    let mut out = vec![all[at].chord];
    for from in back.iter().rev() {
        at = from[at];
        out.push(all[at].chord);
    }
    out.reverse();
    out
}

/// The chords that go well after `before` (none when a song starts), over `heard`, best first.
pub fn next(before: Option<Chord>, heard: &Heard, home: &Home, count: usize) -> Vec<Chord> {
    let all = choices(home);
    let from = before.and_then(|b| all.iter().find(|c| c.chord == b)).copied();
    let cost = |c: &Choice| {
        let step = from.map_or_else(|| c.degree.map_or(0.9, |d| FIRST[d]), |f| follows(&f, c, home));
        let again = if before == Some(c.chord) { 0.6 } else { 0.0 };
        step + again + c.strange * 0.7 + against(heard, c.chord, 2.5)
    };
    let mut ranked: Vec<(f32, Chord)> = all.iter().map(|c| (cost(c), c.chord)).collect();
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
    ranked.into_iter().take(count).map(|c| c.1).collect()
}

/// Chords laid out in time, going round.
#[derive(Clone, Debug, PartialEq)]
pub struct Changes {
    pub slot: u32,
    pub chords: Vec<Chord>,
}

impl Changes {
    /// The chords `notes` make over `len` ticks, half a bar at a time; where they play nothing, the plainest there are.
    pub fn hear(notes: &[Note], home: &Home, bar: u32, len: u32) -> Self {
        let count = |slot: u32| len.div_ceil(slot).max(1) as usize;
        if notes.iter().all(|n| n.mute) {
            let slot = bar.max(1);
            let chords = harmony(&vec![Heard::default(); count(slot).max(4)], home, Taste::new(1, 0.0));
            return Self { slot, chords };
        }
        let slot = if bar.is_multiple_of(2 * PPQ) { bar / 2 } else { bar }.max(1);
        Self { slot, chords: harmony(&listen(notes, slot, count(slot)), home, Taste::HEAR) }
    }

    pub fn at(&self, tick: u32) -> Chord {
        self.chords[(tick / self.slot) as usize % self.chords.len()]
    }
}

/// How a chord's notes are set out.
pub const SPREADS: &[&str] = &["Close", "Open", "With bass"];
/// How chords are struck.
pub const STROKES: &[&str] = &["Held", "Every beat", "Off beat", "3 + 3 + 2", "Stabs"];

/// When each stroke of `style` falls in a bar, and for how long, in ticks.
fn strokes(style: usize, bar: u32) -> Vec<(u32, u32)> {
    let steps = |of: &[u32], round: u32, len: u32| -> Vec<(u32, u32)> {
        let all = (0..bar.div_ceil(round * STEP)).flat_map(|r| of.iter().map(move |s| (r * round + s) * STEP));
        all.filter(|at| *at < bar).map(|at| (at, len.min(bar - at))).collect()
    };
    match style {
        1 => steps(&[0], 4, PPQ * 7 / 8),
        2 => steps(&[2], 4, PPQ * 3 / 8),
        3 => steps(&[0, 3, 6], 8, STEP * 2),
        _ => steps(&[0, 3, 6, 10, 12], 16, STEP * 3 / 2),
    }
}

/// The close positions of `over` a root, each turned over once more, within an octave of `middle`.
fn positions(root: u8, over: &[u8], middle: i32) -> Vec<Vec<i32>> {
    let mut classes: Vec<i32> = over.iter().map(|o| i32::from((root + o) % 12)).collect();
    classes.sort_unstable();
    let n = classes.len();
    let octave = middle.div_euclid(12) * 12;
    (0..n * 4)
        .map(|k| {
            let base = octave - 24 + 12 * (k / n) as i32;
            (0..n).map(|j| base + classes[(k + j) % n] + if k % n + j >= n { 12 } else { 0 }).collect()
        })
        .collect()
}

/// `chords` as keys, `size` notes each about `middle`, every one in the position that moves the hand least.
pub fn voiced(chords: &[Chord], home: &Home, size: usize, spread: usize, middle: u8) -> Vec<Vec<u8>> {
    let middle = i32::from(middle);
    let mean = |v: &[i32]| v.iter().sum::<i32>() as f32 / v.len().max(1) as f32;
    let mut last: Vec<i32> = Vec::new();
    let mut out = Vec::with_capacity(chords.len());
    for c in chords {
        let cost = |v: &Vec<i32>| {
            let off = (mean(v) - middle as f32).abs();
            if last.is_empty() {
                return off + if v[0] % 12 == i32::from(c.root) { 0.0 } else { 1.5 };
            }
            let near = |k: &i32| last.iter().map(|l| (l - k).abs()).min().unwrap_or(0);
            v.iter().map(near).sum::<i32>() as f32 + 0.35 * off
        };
        let all = positions(c.root, &c.over(size, home), middle);
        let Some(best) = all.into_iter().min_by(|a, b| cost(a).total_cmp(&cost(b))) else { continue };
        let mut keys = best.clone();
        last = best;
        match spread {
            1 if keys.len() > 2 => {
                let drop = keys.len() - 2;
                keys[drop] -= 12;
            }
            2 => {
                let bass = middle - 24 + (i32::from(c.root) - middle).rem_euclid(12);
                keys.push(bass);
            }
            _ => {}
        }
        keys.retain(|k| (0..128).contains(k));
        keys.sort_unstable();
        keys.dedup();
        out.push(keys.into_iter().map(|k| k as u8).collect());
    }
    out
}

/// How chords are written down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setting {
    /// Notes to a chord, 3 to 5.
    pub size: usize,
    /// Of [`SPREADS`] and [`STROKES`].
    pub spread: usize,
    pub stroke: usize,
    pub middle: u8,
}

/// `changes` over `len` ticks as notes, set out and struck as `set` says.
pub fn write(changes: &Changes, home: &Home, set: Setting, bar: u32, len: u32) -> Vec<Note> {
    let count = len.div_ceil(changes.slot) as usize;
    let chords: Vec<Chord> = changes.chords.iter().copied().cycle().take(count).collect();
    let keys = voiced(&chords, home, set.size, set.spread, set.middle);
    let mut out = Vec::new();
    let mut strike = |k: usize, at: u32, long: u32| {
        let vel = if at.is_multiple_of(PPQ) { 96 } else { 86 };
        out.extend(keys[k].iter().map(|&key| Note::new(at, long, key, vel)));
    };
    if set.stroke == 0 {
        (0..keys.len()).for_each(|k| {
            let at = k as u32 * changes.slot;
            strike(k, at, changes.slot.min(len - at));
        });
        return out;
    }
    let bar = bar.max(STEP);
    for b in 0..len.div_ceil(bar) {
        for (at, long) in strokes(set.stroke, bar) {
            let at = b * bar + at;
            if at < len {
                strike((at / changes.slot) as usize, at, long.min(len - at));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: u32 = PPQ * 4;

    fn c_major() -> Home {
        Home::new(0, MAJOR)
    }

    /// A tune of (steps long, key), one note after another.
    fn tune(of: &[(u32, u8)]) -> Vec<Note> {
        let mut at = 0;
        let mut one = |&(len, key): &(u32, u8)| {
            let n = Note::new(at, len * STEP, key, 100);
            at += len * STEP;
            n
        };
        of.iter().map(&mut one).collect()
    }

    fn stack(at: u32, len: u32, keys: &[u8]) -> Vec<Note> {
        keys.iter().map(|&k| Note::new(at, len, k, 100)).collect()
    }

    fn roots(c: &[Chord]) -> Vec<u8> {
        c.iter().map(|c| c.root).collect()
    }

    #[test]
    fn a_tune_gets_the_chords_it_spells_out() {
        // C E G E | F A C A | G B D B | C E G C
        let v = tune(&[60, 64, 67, 64, 65, 69, 72, 69, 67, 71, 74, 71, 60, 64, 67, 72].map(|k| (4, k)));
        let got = harmony(&listen(&v, BAR, 4), &c_major(), Taste::new(1, 0.0));
        assert_eq!(roots(&got), [0, 5, 7, 0]);
        assert!(got.iter().all(|c| (c.third, c.fifth) == (4, 7)));
    }

    #[test]
    fn chords_already_played_are_heard_as_they_are() {
        // Am F C G, the last with its third in the bass's place.
        let mut v = Vec::new();
        for (k, keys) in [[57, 60, 64], [53, 57, 60], [55, 60, 64], [59, 62, 67]].iter().enumerate() {
            v.extend(stack(k as u32 * BAR, BAR, keys));
        }
        let heard = Changes::hear(&v, &c_major(), BAR, BAR * 4);
        assert_eq!(heard.slot, BAR / 2);
        assert_eq!(roots(&heard.chords), [9, 9, 5, 5, 0, 0, 7, 7]);
        assert_eq!(heard.at(BAR * 4).root, 9, "and round again");
        // A chord off the key is heard too: C, then F minor.
        let mut v = stack(0, BAR, &[60, 64, 67]);
        v.extend(stack(BAR, BAR, &[53, 56, 60]));
        let heard = Changes::hear(&v, &c_major(), BAR, BAR * 2);
        assert_eq!(heard.chords[2], Chord { root: 5, third: 3, fifth: 7 });
    }

    #[test]
    fn with_nothing_to_hear_four_chords_go_round_and_every_idea_is_its_own() {
        let none = [Heard::default(); 8];
        for scale in [MAJOR, MINOR, 3, 4, 12] {
            let home = Home::new(9, scale);
            let first = harmony(&none, &home, Taste::new(1, 0.0));
            assert_eq!(first[..4], first[4..]);
            assert!(first[..4].iter().any(|c| *c != first[0]), "it goes somewhere: {first:?}");
            let mut seen: Vec<Vec<Chord>> = Vec::new();
            for idea in 1..=20 {
                let got = harmony(&none, &home, Taste::new(idea, 0.0));
                assert_eq!(got, harmony(&none, &home, Taste::new(idea, 0.0)), "the same each time");
                let own = |c: &Chord| [0, c.third, c.fifth].iter().all(|t| home.has(c.root + t));
                assert!(got.iter().all(own), "all of the key when no surprise is asked for");
                if !seen.contains(&got) {
                    seen.push(got);
                }
            }
            assert!(seen.len() >= 8, "{} of 20 ideas differ", seen.len());
        }
        let home = c_major();
        let leaves = |s: f32| {
            let all = (1..=20).flat_map(|i| harmony(&none, &home, Taste::new(i, s)));
            all.filter(|c| ![0, c.third, c.fifth].iter().all(|t| home.has(c.root + t))).count()
        };
        assert!(leaves(1.0) > 10 && leaves(0.0) == 0);
    }

    #[test]
    fn the_key_is_found_from_the_notes() {
        let scale = |root: u8, of: usize| -> Vec<Note> {
            let up: Vec<(u32, u8)> = SCALES[of].1.iter().map(|s| (2, 60 + root + s)).collect();
            let mut v = vec![(8, 60 + root)];
            v.extend(up);
            v.extend([(4, 67 + root), (8, 60 + root)]);
            tune(&v)
        };
        assert_eq!(key_of(&scale(2, MAJOR)), Some((2, MAJOR)));
        assert_eq!(key_of(&scale(9, MINOR)), Some((9, MINOR)));
        assert_eq!(key_of(&tune(&[(4, 60), (4, 67)])), None, "two notes are no key");
        assert_eq!(key_of(&[]), None);
    }

    #[test]
    fn the_fifth_wants_the_first_and_nothing_wants_itself() {
        let (home, silence) = (c_major(), Heard::default());
        let (c, g) = (Chord::new(0, 4, 7), Chord::new(7, 4, 7));
        let after = next(Some(g), &silence, &home, 6);
        assert_eq!((after[0], after.len()), (c, 6));
        assert!(!after.contains(&g));
        assert_eq!(next(None, &silence, &home, 1), [c], "a song starts at home");
        // E major leads to A minor.
        assert_eq!(next(Some(Chord::new(4, 4, 7)), &silence, &home, 1), [Chord::new(9, 3, 7)]);
    }

    #[test]
    fn voicings_move_little_and_stay_about_their_middle() {
        let home = c_major();
        let v = |root: u8, third: u8| Chord::new(root, third, 7);
        let round = [v(0, 4), v(7, 4), v(9, 3), v(5, 4)];
        for size in 3..=5 {
            for middle in [48u8, 60, 72] {
                let keys = voiced(&round, &home, size, 0, middle);
                for w in keys.windows(2) {
                    let moved: i32 =
                        w[1].iter().map(|k| w[0].iter().map(|l| i32::from(l.abs_diff(*k))).min().unwrap()).sum();
                    assert!(moved <= 6, "{size} notes about {middle}: {keys:?}");
                }
                for (k, c) in keys.iter().zip(&round) {
                    let mean = k.iter().map(|k| f32::from(*k)).sum::<f32>() / k.len() as f32;
                    assert!((mean - f32::from(middle)).abs() < 9.0, "{keys:?}");
                    assert!(k.iter().any(|k| k % 12 == c.root) && k.iter().all(|k| home.has(*k)));
                }
            }
        }
        assert_eq!(voiced(&round[..1], &home, 3, 0, 62), [[60, 64, 67]], "the first stands on its root");
        let low = voiced(&round, &home, 3, 2, 60);
        assert!(low.iter().zip(&round).all(|(k, c)| k.len() == 4 && k[0] % 12 == c.root && k[0] < 48), "{low:?}");
        let open = &voiced(&round, &home, 3, 1, 60)[0];
        assert!(open[2] - open[0] > 12, "{open:?}");
    }

    #[test]
    fn strokes_keep_to_their_chord_and_the_length_asked_for() {
        let home = c_major();
        let changes = Changes { slot: BAR, chords: vec![Chord::new(0, 4, 7), Chord::new(7, 4, 7)] };
        for bar in [BAR, PPQ * 3, 14 * STEP] {
            for stroke in 0..STROKES.len() {
                let set = Setting { size: 4, spread: 0, stroke, middle: 60 };
                let v = write(&changes, &home, set, bar, BAR * 3);
                assert!(!v.is_empty() && v.iter().all(|n| n.len > 0 && n.at + n.len <= BAR * 3), "{stroke}");
                let of =
                    |n: &Note| changes.at(n.at).over(4, &home).contains(&((n.pitch + 12 - changes.at(n.at).root) % 12));
                assert!(v.iter().all(of), "each stroke has the chord of its time");
            }
        }
    }
}
