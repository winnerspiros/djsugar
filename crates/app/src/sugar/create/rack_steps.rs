//! What the rack does to a channel's steps: the graph editor's lanes, fills, the cut and pasted row, repeats
//! written out. Plain edits of a [`Pattern`], with nothing of the screen in them.

use crate::create::{Hit, Note, PPQ, Pattern, STEP};

/// The velocity a step is put on with.
pub const PLAIN: u8 = 100;
/// The semitones the graph's pitch lane reaches each way.
const REACH: f32 = 24.0;
/// The ticks its shift lane reaches each way, a hair short of the step beside.
const LATE: f32 = (STEP - 1) as f32;

/// What of each step the graph editor shows and draws.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lane {
    #[default]
    Velocity,
    Pan,
    Release,
    Pitch,
    Fine,
    Mod,
    ModY,
    Shift,
    Chance,
}

impl Lane {
    pub const ALL: [(&str, Lane); 9] = [
        ("Velocity", Lane::Velocity),
        ("Pan", Lane::Pan),
        ("Release", Lane::Release),
        ("Pitch", Lane::Pitch),
        ("Fine", Lane::Fine),
        ("Mod X", Lane::Mod),
        ("Mod Y", Lane::ModY),
        ("Shift", Lane::Shift),
        ("Chance", Lane::Chance),
    ];

    /// Whether its bars stand from the middle, where nothing is changed.
    pub fn centred(self) -> bool {
        matches!(self, Lane::Pan | Lane::Release | Lane::Pitch | Lane::Fine | Lane::Shift)
    }

    /// A step's value, 0 to 1 up the lane.
    pub fn get(self, vel: u8, h: &Hit) -> f32 {
        let u = match self {
            Lane::Velocity => f32::from(vel) / 127.0,
            Lane::Pan => (f32::from(h.pan) + 64.0) / 128.0,
            Lane::Pitch => (f32::from(h.pitch) + REACH) / (2.0 * REACH),
            Lane::Fine => (f32::from(h.fine) + 100.0) / 200.0,
            Lane::Shift => (f32::from(h.shift) + LATE) / (2.0 * LATE),
            Lane::Mod => f32::from(h.modulation) / 127.0,
            Lane::ModY => f32::from(h.mod_y) / 127.0,
            Lane::Release => f32::from(h.release) / 128.0,
            Lane::Chance => f32::from(h.chance) / 100.0,
        };
        u.clamp(0.0, 1.0)
    }

    /// Sets a step's value from `u`, 0 to 1; its velocity never falls to off.
    pub fn set(self, vel: &mut u8, h: &mut Hit, u: f32) {
        let u = u.clamp(0.0, 1.0);
        match self {
            Lane::Velocity => *vel = (u * 127.0).round().max(1.0) as u8,
            Lane::Pan => h.pan = (u * 128.0 - 64.0).round().min(63.0) as i8,
            Lane::Pitch => h.pitch = ((u * 2.0 - 1.0) * REACH).round() as i8,
            Lane::Fine => h.fine = (u * 200.0 - 100.0).round() as i8,
            Lane::Shift => h.shift = ((u * 2.0 - 1.0) * LATE).round() as i8,
            Lane::Mod => h.modulation = (u * 127.0).round() as u8,
            Lane::ModY => h.mod_y = (u * 127.0).round() as u8,
            Lane::Release => h.release = (u * 128.0).round().min(127.0) as u8,
            Lane::Chance => h.chance = (u * 100.0).round().max(1.0) as u8,
        }
    }

    /// The value a step starts with.
    pub fn plain(self) -> f32 {
        self.get(PLAIN, &Hit::default())
    }

    /// A step's value in as few letters as say it.
    pub fn short(self, vel: u8, h: &Hit) -> String {
        let share = |v: f32| match v.round() {
            0.0 => "0%".into(),
            v => format!("{v:+}%"),
        };
        match self {
            Lane::Pan if h.pan == 0 => "C".into(),
            Lane::Pitch if h.pitch == 0 => "0".into(),
            Lane::Fine if h.fine == 0 => "0".into(),
            Lane::Fine => format!("{:+}", h.fine),
            Lane::Release => share(f32::from(h.release) / 64.0 * 100.0 - 100.0),
            Lane::Shift => share(f32::from(h.shift) / STEP as f32 * 100.0),
            lane => lane.text(vel, h),
        }
    }

    /// A step's value in words.
    pub fn text(self, vel: u8, h: &Hit) -> String {
        match self {
            Lane::Velocity => format!("{vel}"),
            Lane::Pan => match h.pan {
                0 => "Centre".into(),
                p if p < 0 => format!("L{}", -i32::from(p)),
                p => format!("R{p}"),
            },
            Lane::Pitch => format!("{:+}", h.pitch),
            Lane::Fine => format!("{:+} cents", h.fine),
            Lane::Shift => match (f32::from(h.shift) / STEP as f32 * 100.0).round() {
                0.0 => "On time".into(),
                v if v < 0.0 => format!("{:.0}% early", -v),
                v => format!("{v:.0}% late"),
            },
            Lane::Mod => format!("{}", h.modulation),
            Lane::ModY => format!("{}", h.mod_y),
            Lane::Release => match (f32::from(h.release) / 64.0 * 100.0).round() - 100.0 {
                0.0 => "As the sound has it".into(),
                v if v < 0.0 => format!("{:.0}% slower", -v),
                v => format!("{v:.0}% faster"),
            },
            Lane::Chance => format!("{}%", h.chance),
        }
    }
}

/// A channel's part of a pattern, taken out to be worked on or put down elsewhere.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub steps: Vec<(u8, Hit)>,
    pub notes: Vec<Note>,
    /// The steps it loops over; 0 for the whole pattern.
    pub span: u32,
}

impl Row {
    /// Channel `c`'s part of `p`.
    pub fn of(p: &Pattern, c: usize) -> Row {
        let steps = p.steps[c].iter().enumerate().map(|(k, &v)| (v, p.hit(c, k))).collect();
        Row { steps, notes: p.notes[c].clone(), span: p.loops.get(c).copied().unwrap_or(0) }
    }

    /// Puts it in `p` as channel `c`'s part, cut or left empty past its end; notes past the end are dropped.
    pub fn put(&self, p: &mut Pattern, c: usize) {
        let len = p.steps[c].len();
        for k in 0..len {
            let (v, h) = self.steps.get(k).copied().unwrap_or_default();
            p.steps[c][k] = v;
            if h != p.hit(c, k) {
                *p.hit_mut(c, k) = h;
            }
        }
        p.notes[c] = self.notes.iter().filter(|n| n.at < p.len * STEP).copied().collect();
        set_span(p, c, self.span);
    }
}

/// The steps channel `c` of `p` loops over.
pub fn span(p: &Pattern, c: usize) -> usize {
    match p.loops.get(c) {
        Some(&n) if n > 0 => n.min(p.len) as usize,
        _ => p.len as usize,
    }
}

/// Loops channel `c` over `n` steps; 0, or the pattern's length, for the whole pattern.
pub fn set_span(p: &mut Pattern, c: usize, n: u32) {
    if p.loops.len() <= c {
        p.loops.resize(p.steps.len().max(c + 1), 0);
    }
    p.loops[c] = if n >= p.len { 0 } else { n };
}

/// The step tools of the rack, past those of [`crate::create::tools::FILLS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    /// Every step on turned off, and the others on.
    Invert,
    /// `hits` spread as evenly as they go, turned round by `turn` steps.
    Even { hits: u8, turn: u8 },
    /// Steps thrown down anew, fuller on the beat, from a seed.
    Random(u32),
    /// Turned round by this many steps, notes with them.
    Turn(i8),
    /// Moved by semitones: the steps, and the notes too where keys are pitches.
    Pitch { by: i8, keys: bool },
}

/// Whether step `k` of `n` is one of `hits` spread as evenly as they go, the first on step 0.
pub fn even(k: usize, n: usize, hits: usize) -> bool {
    let n = n.max(1);
    (k * hits.min(n)) % n < hits.min(n)
}

/// A repeatable throw from 0 to 1 for `seed` and `k`.
fn throw(seed: u32, k: usize) -> f32 {
    let mut z = (u64::from(seed) << 32 | k as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 40) as f32 / (1u32 << 24) as f32
}

/// Runs `w` on channel `c` of `p`, over the steps it loops.
pub fn work(p: &mut Pattern, c: usize, w: Work) {
    let n = span(p, c);
    match w {
        Work::Invert => p.steps[c][..n].iter_mut().for_each(|v| *v = if *v == 0 { PLAIN } else { 0 }),
        Work::Even { hits, turn } => {
            for (k, v) in p.steps[c][..n].iter_mut().enumerate() {
                let on = even((k + n - usize::from(turn) % n) % n, n, usize::from(hits));
                *v = if on { (*v).max(PLAIN) } else { 0 };
            }
        }
        Work::Random(seed) => {
            for (k, v) in p.steps[c][..n].iter_mut().enumerate() {
                let odds = [0.7, 0.2, 0.45, 0.25][k % 4];
                let hard = if k % 4 == 0 { 100.0 } else { 78.0 };
                *v = if throw(seed, k) < odds { (hard + throw(seed ^ 0x5bd1, k) * 27.0) as u8 } else { 0 };
            }
        }
        Work::Turn(by) => {
            let mut row = Row::of(p, c);
            row.steps[..n].rotate_right(i32::from(by).rem_euclid(n as i32) as usize);
            let all = n as i64 * i64::from(STEP);
            for m in row.notes.iter_mut().filter(|m| i64::from(m.at) < all) {
                m.at = (i64::from(m.at) + i64::from(by) * i64::from(STEP)).rem_euclid(all) as u32;
            }
            row.put(p, c);
        }
        Work::Pitch { by, keys } => {
            for k in (0..p.steps[c].len()).filter(|&k| p.steps[c][k] > 0).collect::<Vec<_>>() {
                let h = p.hit_mut(c, k);
                h.pitch = h.pitch.saturating_add(by).clamp(-REACH as i8, REACH as i8);
            }
            for m in p.notes[c].iter_mut().filter(|_| keys) {
                m.pitch = (i16::from(m.pitch) + i16::from(by)).clamp(0, 127) as u8;
            }
        }
    }
}

/// Writes channel `c`'s repeats out as steps and notes of their own, and lets it run the whole pattern.
pub fn burn(p: &mut Pattern, c: usize) {
    let n = span(p, c);
    if n >= p.len as usize {
        return;
    }
    let mut row = Row::of(p, c);
    for k in n..row.steps.len() {
        row.steps[k] = row.steps[k % n];
    }
    let (once, all) = (n as u32 * STEP, p.len * STEP);
    let part: Vec<Note> = row.notes.iter().filter(|m| m.at < once).copied().collect();
    row.notes = (0..all.div_ceil(once))
        .flat_map(|r| part.iter().map(move |m| Note { at: m.at + r * once, len: m.len.min(once - m.at), ..*m }))
        .filter(|m| m.at < all)
        .collect();
    row.span = 0;
    row.put(p, c);
}

/// Channel `c`'s notes made steps at the nearest, pitched from `key`; the loudest of a chord is kept. Where keys are
/// not pitches, only those on `key` are, the rest staying notes.
pub fn to_steps(p: &mut Pattern, c: usize, key: u8, pitched: bool) {
    let (go, stay): (Vec<Note>, _) =
        std::mem::take(&mut p.notes[c]).into_iter().partition(|n| pitched || n.pitch == key);
    p.notes[c] = stay;
    for n in go.into_iter().filter(|n| !n.mute) {
        let k = (n.at + STEP / 2) / STEP;
        let shift = (i64::from(n.at) - i64::from(k * STEP)) as i8;
        let k = k as usize;
        if p.steps[c].get(k).is_none_or(|&v| v >= n.vel.max(1)) {
            continue;
        }
        p.steps[c][k] = n.vel.max(1);
        *p.hit_mut(c, k) = Hit {
            pan: n.pan,
            fine: n.fine,
            pitch: (i16::from(n.pitch) - i16::from(key)).clamp(-(REACH as i16), REACH as i16) as i8,
            shift,
            modulation: n.modulation,
            mod_y: n.mod_y,
            chance: n.chance,
            release: n.release,
        };
    }
}

/// Lane `l` of channel `c` drawn from (step, value) `a` to `z`: every step on between them takes the line's value.
pub fn draw(p: &mut Pattern, c: usize, l: Lane, a: (f32, f32), z: (f32, f32)) {
    let (a, z) = if a.0 <= z.0 { (a, z) } else { (z, a) };
    for k in a.0.max(0.0) as usize..=z.0.max(0.0) as usize {
        if p.steps[c].get(k).is_none_or(|&v| v == 0) {
            continue;
        }
        let u = match z.0 - a.0 {
            w if w > 1.0 => a.1 + (z.1 - a.1) * ((k as f32 + 0.5 - a.0) / w).clamp(0.0, 1.0),
            _ => z.1,
        };
        put_lane(p, (c, k), l, u);
    }
}

/// Step `k` of channel `c`, one that is on, at `u` of lane `l`.
pub fn put_lane(p: &mut Pattern, (c, k): (usize, usize), l: Lane, u: f32) {
    let mut v = p.steps[c][k];
    if l == Lane::Velocity {
        l.set(&mut v, &mut Hit::default(), u);
        p.steps[c][k] = v;
    } else {
        l.set(&mut v, p.hit_mut(c, k), u);
    }
}

/// What a tap over the graph does to its whole lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sweep {
    /// Back to what a step starts with.
    Reset,
    /// A straight line from the first step on to the last.
    Ramp,
    /// Each nudged up or down a little, from a seed.
    Vary(u32),
}

/// Runs `w` over lane `l` of channel `c`'s steps on.
pub fn sweep(p: &mut Pattern, c: usize, l: Lane, w: Sweep) {
    let on: Vec<usize> = (0..span(p, c)).filter(|&k| p.steps[c][k] > 0).collect();
    let (Some(&a), Some(&z)) = (on.first(), on.last()) else { return };
    let at = |p: &Pattern, k: usize| l.get(p.steps[c][k], &p.hit(c, k));
    let (from, to) = (at(p, a), at(p, z));
    for k in on {
        let u = match w {
            Sweep::Reset => l.plain(),
            Sweep::Ramp => from + (to - from) * (k - a) as f32 / (z - a).max(1) as f32,
            Sweep::Vary(seed) => at(p, k) + (throw(seed, k) - 0.5) * 0.3,
        };
        put_lane(p, (c, k), l, u);
    }
}

/// Whether nothing of pattern `p` sounds.
pub fn empty(p: &Pattern) -> bool {
    (0..p.steps.len()).all(|c| p.is_empty(c))
}

/// A pattern's length in bars and steps of `bar`, in words.
pub fn length(steps: u32, bar: u32) -> String {
    match (steps / bar.max(1), steps % bar.max(1)) {
        (0, n) => format!("{n} steps"),
        (1, 0) => "1 bar".into(),
        (b, 0) => format!("{b} bars"),
        (b, n) => format!("{b} bars + {n}"),
    }
}

/// The steps before the pattern's end that ticks of `PPQ` a beat put a beat on.
pub const BEAT: usize = (PPQ / STEP) as usize;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create::Project;

    fn pattern(on: &[usize]) -> Pattern {
        let mut p = Project::default().patterns.swap_remove(0);
        p.steps[0].fill(0);
        on.iter().for_each(|&k| p.steps[0][k] = 90);
        p
    }

    fn on(p: &Pattern) -> Vec<usize> {
        (0..p.steps[0].len()).filter(|&k| p.steps[0][k] > 0).collect()
    }

    #[test]
    fn every_lane_reads_back_what_it_sets() {
        for (name, l) in Lane::ALL {
            for u in [0.0, 0.25, 0.5, 1.0] {
                let (mut v, mut h) = (PLAIN, Hit::default());
                l.set(&mut v, &mut h, u);
                assert!((l.get(v, &h) - u).abs() < 0.03, "{name} at {u}: {v} {h:?}");
                assert!(v > 0, "a step never goes off by its lane");
            }
            assert!(!l.text(PLAIN, &Hit::default()).is_empty());
            assert!(!l.short(PLAIN, &Hit::default()).contains('+'), "{name}: nothing is not more");
        }
        assert_eq!([Lane::Pan, Lane::Release, Lane::Pitch, Lane::Chance].map(Lane::plain), [0.5, 0.5, 0.5, 1.0]);
    }

    #[test]
    fn hits_spread_evenly_and_turn() {
        let mut p = pattern(&[]);
        work(&mut p, 0, Work::Even { hits: 4, turn: 0 });
        assert_eq!(on(&p), [0, 4, 8, 12]);
        work(&mut p, 0, Work::Even { hits: 5, turn: 0 });
        assert_eq!(on(&p).len(), 5);
        let gaps: Vec<usize> = on(&p).windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.iter().all(|g| (3..=4).contains(g)), "{gaps:?}");
        work(&mut p, 0, Work::Even { hits: 4, turn: 2 });
        assert_eq!(on(&p), [2, 6, 10, 14]);
        work(&mut p, 0, Work::Even { hits: 40, turn: 0 });
        assert_eq!(on(&p).len(), 16, "no more than there are steps");
    }

    #[test]
    fn a_turned_row_takes_its_hits_and_notes_round_with_it() {
        let mut p = pattern(&[0, 15]);
        p.hit_mut(0, 15).pan = 20;
        p.notes[0].push(Note::new(15 * STEP, STEP, 60, 100));
        work(&mut p, 0, Work::Turn(1));
        assert_eq!(on(&p), [0, 1]);
        assert_eq!((p.hit(0, 0).pan, p.hit(0, 15).pan, p.notes[0][0].at), (20, 0, 0));
        work(&mut p, 0, Work::Turn(-1));
        assert_eq!((on(&p), p.hit(0, 15).pan, p.notes[0][0].at), (vec![0, 15], 20, 15 * STEP));
    }

    #[test]
    fn a_row_looped_short_works_there_and_burns_its_repeats() {
        let mut p = pattern(&[0]);
        set_span(&mut p, 0, 3);
        p.hit_mut(0, 0).pitch = 7;
        p.notes[0].push(Note::new(STEP, STEP * 4, 60, 100));
        work(&mut p, 0, Work::Turn(1));
        assert_eq!(on(&p), [1], "round its own three steps");
        work(&mut p, 0, Work::Turn(-1));
        burn(&mut p, 0);
        assert_eq!(on(&p), [0, 3, 6, 9, 12, 15]);
        assert_eq!((span(&p, 0), p.hit(0, 9).pitch), (16, 7));
        let at: Vec<(u32, u32)> = p.notes[0].iter().map(|n| (n.at / STEP, n.len / STEP)).collect();
        assert_eq!(at, [(1, 2), (4, 2), (7, 2), (10, 2), (13, 2)], "each cut where the loop comes round");
        set_span(&mut p, 0, 99);
        assert_eq!(p.loops[0], 0, "past the end is the whole pattern");
    }

    #[test]
    fn a_row_copied_goes_into_another_channel_and_a_shorter_pattern() {
        let mut p = pattern(&[2, 14]);
        p.hit_mut(0, 2).chance = 40;
        p.notes[0] = vec![Note::new(0, STEP, 60, 100), Note::new(12 * STEP, STEP, 62, 100)];
        let row = Row::of(&p, 0);
        row.put(&mut p, 1);
        assert_eq!((&p.steps[1], p.hit(1, 2).chance, p.notes[1].len()), (&p.steps[0].clone(), 40, 2));
        p.resize(8);
        row.put(&mut p, 1);
        assert_eq!((p.steps[1].iter().filter(|&&v| v > 0).count(), p.notes[1].len()), (1, 1));
    }

    #[test]
    fn a_line_across_the_graph_sets_the_steps_on_and_sweeps_shape_the_lane() {
        let mut p = pattern(&[0, 4, 8, 12]);
        draw(&mut p, 0, Lane::Velocity, (0.0, 0.0), (15.9, 1.0));
        let v: Vec<u8> = on(&p).iter().map(|&k| p.steps[0][k]).collect();
        assert!(v.windows(2).all(|w| w[0] < w[1]), "{v:?}");
        assert_eq!(on(&p), [0, 4, 8, 12], "steps off stay off");
        draw(&mut p, 0, Lane::Pan, (4.5, 0.0), (4.6, 0.0));
        assert_eq!((p.hit(0, 4).pan, p.hit(0, 8).pan), (-64, 0));
        sweep(&mut p, 0, Lane::Pan, Sweep::Reset);
        assert_eq!(p.hit(0, 4).pan, 0);
        *p.hit_mut(0, 12) = Hit { pitch: 12, ..Hit::default() };
        sweep(&mut p, 0, Lane::Pitch, Sweep::Ramp);
        assert_eq!([0, 4, 8, 12].map(|k| p.hit(0, k).pitch), [0, 4, 8, 12]);
        let before = p.clone();
        sweep(&mut p, 0, Lane::Velocity, Sweep::Vary(3));
        assert_ne!(p, before);
    }

    #[test]
    fn steps_become_notes_and_come_back() {
        let mut song = Project::default();
        song.patterns[0] = pattern(&[0, 6]);
        song.set_sound(0, crate::create::Sound::Bass808);
        let key = song.channels[0].step_key();
        let mut p = song.patterns[0].clone();
        *p.hit_mut(0, 6) =
            Hit { pan: 9, fine: -5, pitch: 3, shift: -6, modulation: 11, mod_y: 12, chance: 50, release: 80 };
        let before = p.clone();
        song.patterns[0] = p;
        song.steps_to_notes(0, 0);
        let mut p = song.patterns.swap_remove(0);
        assert!(on(&p).is_empty());
        assert_eq!((p.notes[0][1].at, p.notes[0][1].pitch, p.notes[0][1].chance), (6 * STEP - 6, key + 3, 50));
        to_steps(&mut p, 0, key, true);
        assert_eq!((&p.steps[0], p.hit(0, 6)), (&before.steps[0], before.hit(0, 6)));
        assert!(p.notes[0].is_empty());
        p.notes[0] = vec![Note::new(STEP, STEP, key, 90), Note::new(2 * STEP, STEP, key + 1, 90)];
        to_steps(&mut p, 0, key, false);
        assert_eq!((p.steps[0][1], p.steps[0][2], p.notes[0].len()), (90, 0, 1), "another drum's hit stays a note");
        (p.steps[0][1], p.notes[0]) = (0, Vec::new());
        work(&mut p, 0, Work::Pitch { by: 12, keys: true });
        assert_eq!((p.hit(0, 0).pitch, p.hit(0, 6).pitch, p.hit(0, 1).pitch), (12, 15, 0));
        work(&mut p, 0, Work::Random(1));
        assert!(on(&p) != [0, 6]);
        let some = on(&p);
        work(&mut p, 0, Work::Invert);
        assert!(some.iter().all(|k| !on(&p).contains(k)));
    }

    #[test]
    fn a_length_is_said_in_bars() {
        assert_eq!(
            [length(16, 16), length(40, 16), length(12, 16), length(64, 16)],
            ["1 bar", "2 bars + 8", "12 steps", "4 bars"]
        );
    }
}
