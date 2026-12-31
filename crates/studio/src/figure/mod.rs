//! What a track makes of the keys it is given: a chord of each, its tones laid out, strummed and weighed, and an
//! arpeggio that takes the keys held one at a time through a pattern of steps. Written notes and keys played live go
//! through the same rules: [`Figure::play`] for the one, `Keys` for the other.

mod keys;

use serde::{Deserialize, Serialize};

pub use keys::Player;
pub(crate) use keys::{Keys, Now};

use crate::project::Note;
use crate::tempo::{PPQ, Tick};

/// The most tones a chord has, and steps an arpeggio's pattern.
pub const TONES: usize = 8;
pub const STEPS: usize = 32;
/// How long a note is held into one that glides from it.
const OVER: Tick = PPQ / 24;

/// A chord over a key: semitones from it, lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tones {
    count: u8,
    by: [i8; TONES],
}

impl Tones {
    /// The key alone.
    pub const KEY: Tones = Tones { count: 1, by: [0; TONES] };

    /// These semitones, sorted, each once; [`TONES`] at most.
    pub fn new(mut by: Vec<i32>) -> Self {
        by.sort_unstable();
        by.dedup();
        let mut t = Tones { count: 0, by: [0; TONES] };
        for (to, from) in t.by.iter_mut().zip(by) {
            *to = from.clamp(-96, 96) as i8;
            t.count += 1;
        }
        if t.count == 0 { Self::KEY } else { t }
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = i32> + ExactSizeIterator + '_ {
        self.by[..usize::from(self.count).min(TONES)].iter().map(|b| i32::from(*b))
    }
}

/// How far apart a chord's tones lie.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Spread {
    #[default]
    Close,
    /// The second from the top an octave down.
    Open,
    /// Every other tone an octave up.
    Wide,
}

impl Spread {
    pub const ALL: [Spread; 3] = [Spread::Close, Spread::Open, Spread::Wide];

    pub fn name(self) -> &'static str {
        match self {
            Spread::Close => "Tight",
            Spread::Open => "Open",
            Spread::Wide => "Wide",
        }
    }
}

/// The way a chord is strummed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Strum {
    #[default]
    Up,
    Down,
    /// Up, then down.
    Both,
}

impl Strum {
    pub const ALL: [Strum; 3] = [Strum::Up, Strum::Down, Strum::Both];

    pub fn name(self) -> &'static str {
        match self {
            Strum::Up => "Up",
            Strum::Down => "Down",
            Strum::Both => "Up and down",
        }
    }

    /// Whether chord `n` of a phrase is struck from the top.
    fn down(self, n: u64) -> bool {
        match self {
            Strum::Up => false,
            Strum::Down => true,
            Strum::Both => n % 2 == 1,
        }
    }
}

/// How a chord's tones are laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Voicing {
    /// Its lowest tones put an octave up, this many of them; below 0 its highest put down.
    pub turn: i8,
    pub spread: Spread,
    /// The key itself an octave down as well.
    pub bass: bool,
    /// Each key's chord turned so that all twelve lie at the same height, a small move from one to the next. Takes
    /// the place of `turn`.
    pub level: bool,
}

/// The most a chord is turned either way.
pub const TURNS: i8 = 4;

impl Voicing {
    /// `shape`, semitones over a key, laid out over `key`.
    pub fn lay(&self, shape: &[i32], key: u8) -> Tones {
        let mut base = shape.to_vec();
        base.sort_unstable();
        base.dedup();
        let turn = if self.level { level(&base, i32::from(key % 12)) } else { self.turn.clamp(-TURNS, TURNS) };
        let mut by = turned(&base, turn);
        let n = by.len();
        match self.spread {
            Spread::Open if n > 2 => by[n - 2] -= 12,
            Spread::Wide => by.iter_mut().skip(1).step_by(2).for_each(|t| *t += 12),
            _ => {}
        }
        if self.bass {
            by.push(-12);
        }
        Tones::new(by)
    }
}

/// `base` with its lowest tones an octave up, `turn` of them one after another, or its highest down.
fn turned(base: &[i32], turn: i8) -> Vec<i32> {
    let mut by = base.to_vec();
    if by.is_empty() {
        return by;
    }
    for _ in 0..turn.unsigned_abs() {
        if turn > 0 {
            let low = by.remove(0);
            by.push(low + 12);
        } else if let Some(high) = by.pop() {
            by.insert(0, high - 12);
        }
        by.sort_unstable();
    }
    by
}

/// The turn that puts the chord on note `over` of the octave nearest where the one on C lies unturned.
fn level(base: &[i32], over: i32) -> i8 {
    let still: i32 = base.iter().sum();
    let far = |turn: i8| (turned(base, turn).iter().sum::<i32>() + base.len() as i32 * over - still).abs();
    (-TURNS..=TURNS).min_by_key(|t| (far(*t), t.abs())).unwrap_or(0)
}

/// The chord each key plays.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chord {
    /// For the twelve notes from C, as a chord of the song's key is another on each.
    pub on: [Tones; 12],
    /// Ticks from each tone to the next as it is strummed.
    pub strum: Tick,
    pub way: Strum,
    /// How much softer each end is: above 0 the low tones, below 0 the high ones, to a quarter of the level at 1.
    pub tilt: f32,
}

impl Default for Chord {
    fn default() -> Self {
        Chord { on: [Tones::KEY; 12], strum: 0, way: Strum::Up, tilt: 0.0 }
    }
}

impl Chord {
    /// Whether every key plays itself alone.
    pub fn is_off(&self) -> bool {
        self.on == [Tones::KEY; 12]
    }

    /// The keys of the chord on `key`, those off the keyboard left out: each with the tones
    /// strummed before it, from the top when `down`, and how loud it is.
    fn over(&self, key: u8, down: bool) -> impl Iterator<Item = (u8, usize, f32)> + '_ {
        let tones = &self.on[usize::from(key % 12)];
        let n = tones.iter().len();
        tones.iter().enumerate().filter_map(move |(k, by)| {
            let key = u8::try_from(i32::from(key) + by).ok().filter(|k| *k < 128)?;
            Some((key, if down { n - 1 - k } else { k }, self.weight(k, n)))
        })
    }

    /// How loud tone `k` of `n` is.
    fn weight(&self, k: usize, n: usize) -> f32 {
        if n < 2 || self.tilt == 0.0 {
            return 1.0;
        }
        let up = k as f32 / (n - 1) as f32;
        let away = if self.tilt > 0.0 { 1.0 - up } else { up };
        1.0 - self.tilt.abs().min(1.0) * 0.75 * away
    }
}

/// The order an arpeggio takes the keys held in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Arp {
    #[default]
    Off,
    Up,
    Down,
    UpDown,
    /// Shuffled, the same each time it plays.
    Random,
    DownUp,
    /// Up and down, the top and the bottom played twice.
    Sticky,
    /// From both ends to the middle, and from the middle out.
    Inward,
    Outward,
    /// The lowest between all the others, or the highest.
    Thumb,
    Pinky,
    /// As the keys went down.
    Played,
    /// Every key once in an order of its own each time round.
    Shuffle,
    /// All of them at once.
    Chord,
}

impl Arp {
    pub const ALL: [Arp; 14] = [
        Arp::Off,
        Arp::Up,
        Arp::Down,
        Arp::UpDown,
        Arp::DownUp,
        Arp::Sticky,
        Arp::Inward,
        Arp::Outward,
        Arp::Thumb,
        Arp::Pinky,
        Arp::Played,
        Arp::Random,
        Arp::Shuffle,
        Arp::Chord,
    ];

    /// What a project keeps it by.
    pub fn name(self) -> &'static str {
        match self {
            Arp::Off => "Off",
            Arp::Up => "Up",
            Arp::Down => "Down",
            Arp::UpDown => "Up-down",
            Arp::DownUp => "Down-up",
            Arp::Sticky => "Ends twice",
            Arp::Inward => "Inward",
            Arp::Outward => "Outward",
            Arp::Thumb => "Low between",
            Arp::Pinky => "High between",
            Arp::Played => "As played",
            Arp::Random => "Random",
            Arp::Shuffle => "Shuffle",
            Arp::Chord => "All at once",
        }
    }

    /// The place of note `n` of the run among `len` in a row, lowest first; `seed` throws the dice.
    fn place(self, n: u64, len: usize, seed: u64) -> usize {
        let m = len as u64;
        if m < 2 {
            return 0;
        }
        // A run up and back that takes `up` on the way there, then what is left of `round` on the way back.
        let fold = |n: u64, round: u64| {
            let k = n % round;
            if k < m { k } else { round - k - if round == 2 * m { 1 } else { 0 } }
        };
        let inward = |k: u64| if k.is_multiple_of(2) { k / 2 } else { m - 1 - k / 2 };
        let at = match self {
            Arp::Off | Arp::Up | Arp::Played | Arp::Chord => n % m,
            Arp::Down => m - 1 - n % m,
            Arp::UpDown => fold(n, 2 * m - 2),
            Arp::DownUp => m - 1 - fold(n, 2 * m - 2),
            Arp::Sticky => fold(n, 2 * m),
            Arp::Inward => inward(n % m),
            Arp::Outward => inward(m - 1 - n % m),
            Arp::Thumb => {
                let k = n % (2 * m - 2);
                if k.is_multiple_of(2) { 0 } else { 1 + k / 2 }
            }
            Arp::Pinky => {
                let k = n % (2 * m - 2);
                if k.is_multiple_of(2) { k / 2 } else { m - 1 }
            }
            Arp::Random => scatter(seed, n) % m,
            Arp::Shuffle => {
                // A step round the keys that shares no factor with how many they are takes each of them once.
                let (round, k) = (seed.wrapping_add(n / m), n % m);
                let mut step = 1 + scatter(round, 1) % (m - 1);
                while shares(step, m) {
                    step = 1 + step % (m - 1);
                }
                (scatter(round, 2) + step * k) % m
            }
        };
        at as usize
    }
}

/// Whether two numbers have a factor in common.
fn shares(mut a: u64, mut b: u64) -> bool {
    while b > 0 {
        (a, b) = (b, a % b);
    }
    a > 1
}

/// The same scattered number each time for a place in a run.
fn scatter(a: u64, b: u64) -> u64 {
    let z = (a.wrapping_mul(31).wrapping_add(b).wrapping_add(1)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let z = (z ^ (z >> 32)).wrapping_mul(0xD6E8_FEB8_6659_FD93);
    (z ^ (z >> 32)) >> 8
}

/// What a step of an arpeggio's pattern does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Does {
    /// The next note of the run.
    #[default]
    Play,
    Rest,
    /// The note before held on.
    Tie,
    /// Every key held at once.
    Chord,
}

impl Does {
    pub const ALL: [Does; 4] = [Does::Play, Does::Rest, Does::Tie, Does::Chord];

    pub fn name(self) -> &'static str {
        match self {
            Does::Play => "Play",
            Does::Rest => "Rest",
            Does::Tie => "Tie",
            Does::Chord => "Chord",
        }
    }

    fn sounds(self) -> bool {
        matches!(self, Does::Play | Does::Chord)
    }
}

/// A step of an arpeggio's pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub does: Does,
    /// How loud, in percent of the key played.
    pub level: u8,
    /// Semitones it is moved by.
    pub shift: i8,
    /// The note before slides into this one.
    pub glide: bool,
    /// Times it is struck in its length.
    pub hits: u8,
}

/// The most times a step is struck, and semitones it is moved by.
pub const HITS: u8 = 4;
pub const SHIFT: i8 = 24;

impl Step {
    pub const PLAIN: Step = Step { does: Does::Play, level: 100, shift: 0, glide: false, hits: 1 };
}

impl Default for Step {
    fn default() -> Self {
        Self::PLAIN
    }
}

/// How the keys held are taken apart.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Arpeggio {
    pub order: Arp,
    /// Ticks to a step.
    pub step: Tick,
    /// The octaves it climbs through, 1 for the keys' own.
    pub octaves: u8,
    /// Times each note is played before the next.
    pub repeats: u8,
    /// How much of its step a note is held, past 1 into the next.
    pub gate: f32,
    /// How late every other step of `grid` ticks comes for keys played live; written notes are swung after.
    pub swing: f32,
    pub grid: Tick,
    /// Each new chord starts the run and the pattern over; else they go on in step with the song.
    pub restart: bool,
    /// Keys played live go on when they are let go, until the next are pressed.
    pub hold: bool,
    /// The pattern's steps in use; none for every step plain.
    pub count: u8,
    pub steps: [Step; STEPS],
}

impl Default for Arpeggio {
    fn default() -> Self {
        Arpeggio {
            order: Arp::Off,
            step: PPQ / 4,
            octaves: 1,
            repeats: 1,
            gate: 1.0,
            swing: 0.0,
            grid: PPQ / 4,
            restart: true,
            hold: false,
            count: 0,
            steps: [Step::PLAIN; STEPS],
        }
    }
}

/// One stroke of an arpeggio's step, in ticks from where the step starts.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stroke {
    at: Tick,
    len: Tick,
}

impl Arpeggio {
    fn count(&self) -> u64 {
        u64::from(self.count).min(STEPS as u64)
    }

    /// Step `k` of the run, the pattern going round.
    pub fn at(&self, k: u64) -> Step {
        match self.count() {
            0 => Step::PLAIN,
            n => self.steps[(k % n) as usize],
        }
    }

    /// The notes of the run taken before step `k`.
    fn taken(&self, k: u64) -> u64 {
        let n = self.count();
        if n == 0 {
            return k;
        }
        let plays = |to: u64| self.steps[..to as usize].iter().filter(|s| s.does == Does::Play).count() as u64;
        k / n * plays(n) + plays(k % n)
    }

    /// The steps a note struck at step `k` is held for, with the ties after it.
    fn held(&self, k: u64) -> u64 {
        1 + (1..self.count()).take_while(|j| self.at(k + j).does == Does::Tie).count() as u64
    }

    /// Whether step `k` slides out of the note before it.
    fn glides(&self, k: u64) -> bool {
        let s = self.at(k);
        let before = (1..=self.count().min(k)).map(|j| self.at(k - j).does).find(|d| *d != Does::Tie);
        s.glide && s.does.sounds() && before.is_some_and(Does::sounds)
    }

    /// The strokes of step `k`.
    fn strokes(&self, k: u64) -> impl Iterator<Item = Stroke> {
        let (s, held) = (self.at(k), self.held(k));
        let hits = if s.does.sounds() { i64::from(s.hits.clamp(1, HITS)) } else { 0 };
        let each = self.step.max(1) * held as i64 / hits.max(1);
        let into = self.glides(k + held);
        let gated = ((each as f64 * f64::from(self.gate)).round() as Tick).max(1);
        (0..hits).map(move |h| Stroke { at: h * each, len: if into && h + 1 == hits { each + OVER } else { gated } })
    }

    /// Which of `len` keys, lowest first, note `n` of the run is, and the octaves over it; see [`Arp::place`].
    fn pick(&self, n: u64, len: usize, seed: u64) -> (usize, i32) {
        let octaves = usize::from(self.octaves.max(1));
        let n = n / u64::from(self.repeats.max(1));
        if self.order == Arp::Chord {
            return (0, (n % octaves as u64) as i32);
        }
        let at = self.order.place(n, len * octaves, seed);
        (at % len.max(1), (at / len.max(1)) as i32)
    }
}

/// A chord, then an arpeggio.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Figure {
    pub chord: Chord,
    pub arp: Arpeggio,
    /// The track plays drums: each key is one, moved up and down by bending it, and makes no chord.
    #[serde(default)]
    pub drums: bool,
    /// What keys played live have after them; written notes have theirs written out.
    #[serde(default)]
    pub echoes: Echoes,
}

/// Notes coming again: how many times, how many ticks apart, how loud beside the last, and semitones over it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Echoes {
    pub count: u8,
    pub step: Tick,
    pub fall: f32,
    pub pitch: i8,
}

/// A note, and whether the one before slides into it.
pub type Slid = (Note, bool);

impl Figure {
    /// `key` moved by semitones, folded back onto the keyboard, and what it is bent by besides.
    fn moved(&self, key: u8, by: i32) -> (u8, f32) {
        if self.drums {
            return (key, by as f32);
        }
        let mut to = i32::from(key) + by;
        while to > 127 {
            to -= 12;
        }
        while to < 0 {
            to += 12;
        }
        (to as u8, 0.0)
    }

    /// What it makes of written notes, `all` of a pattern in order.
    pub fn play(&self, mut all: Vec<Slid>) -> Vec<Slid> {
        if self.arp.order != Arp::Off {
            hold_to_next(&mut all);
        }
        self.run(self.chords(all))
    }

    /// The chord of every note of `all`, which come in order, strummed unless the arpeggio takes them apart after.
    fn chords(&self, all: Vec<Slid>) -> Vec<Slid> {
        let c = &self.chord;
        if self.drums || c.is_off() {
            return all;
        }
        let strum = if self.arp.order == Arp::Off { c.strum.max(0) } else { 0 };
        let mut out = Vec::with_capacity(all.len() * 4);
        for (n, notes) in all.chunk_by(|a, b| a.0.start == b.0.start).enumerate() {
            let down = c.way.down(n as u64);
            for &(note, slide) in notes {
                out.extend(c.over(note.key, down).map(|(key, wait, weight)| {
                    // The last tone sounds for a moment at least, however short the note.
                    let late = (strum * wait as Tick).min(note.len - 1);
                    let velocity = note.velocity * weight;
                    let tone = Note { key, velocity, start: note.start + late, len: note.len - late, ..note };
                    (tone, slide && late == 0)
                }));
            }
        }
        out.sort_by_key(|n| (n.0.start, n.0.key));
        // Two keys that share a tone sound it once.
        out.dedup_by(|b, a| {
            let same = a.0.start == b.0.start && a.0.key == b.0.key;
            if same {
                a.0.len = a.0.len.max(b.0.len);
                a.0.velocity = a.0.velocity.max(b.0.velocity);
            }
            same
        });
        out
    }

    /// The arpeggio of `all`, which come in order: at each step one of the notes held then, or all.
    fn run(&self, all: Vec<Slid>) -> Vec<Slid> {
        if self.arp.order == Arp::Off {
            return all;
        }
        let mut out = Vec::new();
        for (notes, span) in self.phrases(&all) {
            self.phrase(notes, span, &mut out);
        }
        out.sort_by_key(|n| (n.0.start, n.0.key));
        out
    }

    /// The step of the arpeggio's pattern heard at `tick` as it takes `all` apart; none between its phrases or when
    /// it has no pattern.
    pub fn step_at(&self, mut all: Vec<Slid>, tick: Tick) -> Option<usize> {
        let a = &self.arp;
        hold_to_next(&mut all);
        let (_, (start, _)) = self.phrases(&all).find(|(_, (start, end))| (*start..*end).contains(&tick))?;
        let since = tick - if a.restart { start } else { 0 };
        (a.order != Arp::Off).then_some((since / a.step.max(1)) as u64)?.checked_rem(a.count()).map(|k| k as usize)
    }

    /// `all`, which come in order, in runs of notes that overlap, each with where it starts and ends. One that comes
    /// in as the last of them end, give or take, starts the next.
    fn phrases<'a>(&self, all: &'a [Slid]) -> impl Iterator<Item = (&'a [Slid], (Tick, Tick))> {
        let (near, mut left) = (self.arp.step.max(1) / 2, all);
        std::iter::from_fn(move || {
            let start = left.first()?.0.start;
            let (mut to, mut end) = (0, start);
            while let Some((n, _)) = left.get(to).filter(|n| n.0.start == start || n.0.start + near < end) {
                end = end.max(n.start + n.len);
                to += 1;
            }
            let (notes, rest) = left.split_at(to);
            left = rest;
            Some((notes, (start, end.min(rest.first().map_or(Tick::MAX, |n| n.0.start)))))
        })
    }

    fn phrase(&self, notes: &[Slid], (start, end): (Tick, Tick), out: &mut Vec<Slid>) {
        let a = &self.arp;
        let step = a.step.max(1);
        // Over from the first note, or on the song's own steps: a note a little late plays in the step it is in.
        let origin = if a.restart { start } else { 0 };
        let mut k = (start - origin).div_euclid(step).max(0);
        if start - origin - k * step > step / 2 && origin + (k + 1) * step < end {
            k += 1;
        }
        let mut pool: Vec<&Note> = Vec::new();
        loop {
            let line = origin + k * step;
            let t = line.max(start);
            if t >= end {
                return;
            }
            pool.clear();
            let held = |to: Tick| move |n: &&Note| n.start <= t && n.start + n.len > to;
            // What is about to end is left out, unless nothing else sounds.
            pool.extend(notes.iter().map(|n| &n.0).filter(held(t + step / 2)));
            if pool.is_empty() {
                pool.extend(notes.iter().map(|n| &n.0).filter(held(t)));
            }
            if a.order == Arp::Played {
                pool.sort_by_key(|n| n.start);
            } else {
                pool.sort_by_key(|n| n.key);
            }
            let mut seen = 0u128;
            pool.retain(|n| {
                let (bit, before) = (1 << (n.key & 127), seen);
                seen |= bit;
                before & bit == 0
            });
            let s = a.at(k as u64);
            let (at, octave) = a.pick(a.taken(k as u64), pool.len(), origin as u64);
            let whole = a.order == Arp::Chord || s.does == Does::Chord;
            let played = if whole { &pool[..] } else { pool.get(at..=at).unwrap_or_default() };
            let slide = a.glides(k as u64) && line > start;
            for (n, stroke) in a.strokes(k as u64).enumerate() {
                let on = (line + stroke.at).max(start);
                let len = (line + stroke.at + stroke.len).min(end) - on;
                if len <= 0 {
                    continue;
                }
                out.extend(played.iter().map(|from| {
                    let (key, bend) = self.moved(from.key, octave * 12 + i32::from(s.shift));
                    let velocity = (from.velocity * f32::from(s.level) / 100.0).min(1.0);
                    (Note { start: on, len, key, velocity, bend: from.bend + bend, ..**from }, slide && n == 0)
                }));
            }
            k += 1;
        }
    }
}

/// Ends each note where its key is struck again.
fn hold_to_next(all: &mut [Slid]) {
    let mut next = [Tick::MAX; 128];
    for (n, _) in all.iter_mut().rev() {
        let again = &mut next[usize::from(n.key & 127)];
        // Two struck at once are one key, held as long as the longer.
        if *again > n.start {
            n.len = n.len.min(*again - n.start);
            *again = n.start;
        }
    }
}

#[cfg(test)]
mod tests;
