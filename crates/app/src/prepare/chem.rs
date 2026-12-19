//! Chemistry between two songs: how well the second follows the first, from 0 to 1, with the reasons in plain
//! words and the best way across. One function serves Prepare, the automix and related songs.

use djsugar_engine::key::Key;
use djsugar_engine::phrases::PhraseKind;
use djsugar_engine::songmap::{Delivery, SOFT_VOICE, SongMap};

/// Where the set wants the energy to go at this point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    Rising,
    Hold,
    Falling,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Both play together over `bars`.
    Blend,
    /// A switch on a phrase.
    Cut,
    /// The first song's last clean bars held in a loop under the second's intro.
    LoopOut,
    /// The first song echoes away as the second starts.
    EchoOut,
    /// Not known yet: decided when playing (a song without a map).
    Decide,
}

impl Style {
    pub fn name(self) -> &'static str {
        match self {
            Self::Blend => "blend",
            Self::Cut => "cut",
            Self::LoopOut => "loop out",
            Self::EchoOut => "echo out",
            Self::Decide => "decide when playing",
        }
    }

    pub fn from_name(s: &str) -> Self {
        [Self::Blend, Self::Cut, Self::LoopOut, Self::EchoOut]
            .into_iter()
            .find(|x| x.name() == s)
            .unwrap_or(Self::Decide)
    }
}

/// The way from one song to the next: the first song's bar where it starts, the second's bar it starts from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Join {
    pub out_bar: u32,
    pub in_bar: u32,
    pub bars: u32,
    pub style: Style,
}

impl Join {
    pub const DECIDE: Join = Join { out_bar: 0, in_bar: 0, bars: 0, style: Style::Decide };
}

/// What chemistry needs of a song, worked out once from its map and tags: comparing two is a few sums.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Traits {
    pub bpm: f32,
    pub key: Option<Key>,
    /// 0 to 1, comparable between songs.
    pub energy: f32,
    pub loudness: Option<f32>,
    pub bright: f32,
    pub dynamic: f32,
    pub dense: f32,
    pub sung: f32,
    pub register: u8,
    pub voice_bright: u8,
    pub delivery: Option<Delivery>,
    pub genre: String,
    pub artist: String,
    pub guessed: bool,
}

impl Traits {
    pub fn of(m: &SongMap, artist: &str, genre: Option<&str>) -> Self {
        let v = &m.voice;
        Traits {
            bpm: m.bpm,
            key: m.key,
            energy: f32::from(m.energy) / 100.0,
            loudness: m.loudness,
            bright: f32::from(m.mood.bright) / 100.0,
            dynamic: f32::from(m.mood.dynamic) / 100.0,
            dense: (f32::from(m.mood.dense) / 40.0).min(1.0),
            sung: f32::from(v.share) / 100.0,
            register: v.centre,
            voice_bright: v.bright,
            delivery: (v.delivery != Delivery::None).then_some(v.delivery),
            genre: genre.unwrap_or_default().to_lowercase(),
            artist: artist.to_lowercase(),
            guessed: m.guessed,
        }
    }
}

/// How much each part counts in the score.
const WEIGHTS: Weights = Weights { tempo: 0.28, key: 0.27, energy: 0.2, mood: 0.12, genre: 0.08, loud: 0.05 };

struct Weights {
    tempo: f32,
    key: f32,
    energy: f32,
    mood: f32,
    genre: f32,
    loud: f32,
}

/// Each part of a pair's chemistry, 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Parts {
    pub tempo: f32,
    pub key: f32,
    pub energy: f32,
    pub mood: f32,
    pub genre: f32,
    pub loud: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chem {
    pub score: f32,
    pub parts: Parts,
    /// How far the second deck must be sped up (+) or slowed (-), in percent, after any half or double time.
    pub stretch: f32,
    pub half_time: bool,
    pub key_move: &'static str,
    /// Semitones to shift the second song so a clash becomes a match; 0 when none is needed or none helps.
    pub shift: i32,
    pub energy_step: f32,
    pub join: Join,
    /// Plain words, the deciding ones first.
    pub reasons: Vec<String>,
}

/// Tempo: the second song's speed against the first's, folded through half and double time.
pub fn tempo(a: f32, b: f32) -> (f32, f32, bool) {
    if a <= 0.0 || b <= 0.0 {
        return (0.4, 0.0, false);
    }
    let (r, half) = [(1.0, false), (2.0, true), (0.5, true)]
        .into_iter()
        .map(|(k, h)| (a / (b * k), h))
        .min_by(|x, y| (x.0 - 1.0).abs().total_cmp(&(y.0 - 1.0).abs()))
        .unwrap_or((1.0, false));
    let stretch = (r - 1.0) * 100.0;
    let m = ((10.0 - stretch.abs()) / 8.0).clamp(0.0, 1.0);
    (if half { m * 0.85 } else { m }, stretch, half)
}

/// The move from key `a` to key `b`: its name and how well it mixes, 0 to 1.
pub fn key_move(a: Option<Key>, b: Option<Key>) -> (&'static str, f32) {
    let (Some(a), Some(b)) = (a, b) else { return ("key not known", 0.5) };
    let up = (i32::from(b.tonic) - i32::from(a.tonic)).rem_euclid(12);
    // The relative's tonic: three up from a minor tonic, three down from a major one.
    let relative = if a.minor { 3 } else { 9 };
    match (a.minor == b.minor, up) {
        (true, 0) => ("same key", 1.0),
        (true, 7) => ("a fifth up", 0.9),
        (true, 5) => ("a fifth down", 0.9),
        (false, u) if u == relative => ("relative major or minor", 0.85),
        (true, 2) => ("two semitones up, a lift", 0.6),
        (true, 1) => ("a semitone up, a lift", 0.5),
        (false, 0) => ("same root, other mode", 0.55),
        (false, u) if u == (relative + 7) % 12 || u == (relative + 5) % 12 => ("a fifth and the other mode", 0.6),
        (true, 10) | (true, 9) | (true, 3) => ("two steps round the wheel", 0.4),
        _ => ("a key clash", 0.05),
    }
}

/// The smallest shift of `b` (up to two semitones) that makes a match of at least 0.85; 0 when none.
pub(crate) fn fix(a: Option<Key>, b: Option<Key>) -> i32 {
    let (Some(_), Some(bk)) = (a, b) else { return 0 };
    [1, -1, 2, -2].into_iter().find(|&s| key_move(a, Some(bk.transpose(s))).1 >= 0.85).unwrap_or(0)
}

fn energy(step: f32, curve: Curve) -> f32 {
    let want = match curve {
        Curve::Rising => 0.08,
        Curve::Hold => 0.0,
        Curve::Falling => -0.08,
    };
    (1.0 - (step - want).abs() / 0.3).clamp(0.0, 1.0)
}

fn mood(a: &Traits, b: &Traits) -> f32 {
    let minor = |t: &Traits| t.key.map_or(0.5f32, |k| if k.minor { 1.0 } else { 0.0 });
    let d = (minor(a) - minor(b)).abs() * 0.3
        + (a.bright - b.bright).abs() * 0.25
        + (a.dynamic - b.dynamic).abs() * 0.15
        + (a.dense - b.dense).abs() * 0.15
        + (a.sung - b.sung).abs() * 0.15;
    (1.0 - d).clamp(0.0, 1.0)
}

fn genre(a: &Traits, b: &Traits) -> f32 {
    if a.genre.is_empty() || b.genre.is_empty() { 0.6 } else { crate::estimate::genre_match(&a.genre, &b.genre) }
}

fn loud(a: &Traits, b: &Traits) -> f32 {
    match (a.loudness, b.loudness) {
        (Some(x), Some(y)) => (1.0 - ((x - y).abs() - 2.0).max(0.0) / 8.0).clamp(0.0, 1.0),
        _ => 0.7,
    }
}

/// The cheap score from traits alone, for ranking a whole library: no maps, no allocation.
pub fn quick(a: &Traits, b: &Traits, curve: Curve) -> f32 {
    let w = &WEIGHTS;
    w.tempo * tempo(a.bpm, b.bpm).0
        + w.key * key_move(a.key, b.key).1.max(if fix(a.key, b.key) != 0 { 0.35 } else { 0.0 })
        + w.energy * energy(b.energy - a.energy, curve)
        + w.mood * mood(a, b)
        + w.genre * genre(a, b)
        + w.loud * loud(a, b)
}

/// The chemistry of leaving `a` for `b`, with both maps when made. `leaving` is the bar of `a` from which it may be
/// left (the automix's place), else its own best exit.
pub fn chem(
    a: &Traits,
    b: &Traits,
    ma: Option<&SongMap>,
    mb: Option<&SongMap>,
    leaving: Option<u32>,
    curve: Curve,
) -> Chem {
    let (t, stretch, half) = tempo(a.bpm, b.bpm);
    let (move_name, mut k) = key_move(a.key, b.key);
    let shift = if k < 0.3 { fix(a.key, b.key) } else { 0 };
    if shift != 0 {
        k = k.max(0.35);
    }
    let step = b.energy - a.energy;
    let parts =
        Parts { tempo: t, key: k, energy: energy(step, curve), mood: mood(a, b), genre: genre(a, b), loud: loud(a, b) };
    let w = &WEIGHTS;
    let mut score = w.tempo * parts.tempo
        + w.key * parts.key
        + w.energy * parts.energy
        + w.mood * parts.mood
        + w.genre * parts.genre
        + w.loud * parts.loud;
    let mut reasons = Vec::new();
    let (join, notes, bonus) = match (ma, mb) {
        (Some(x), Some(y)) if !x.guessed && !y.guessed => join(x, y, leaving),
        _ => (Join::DECIDE, Vec::new(), 0.0),
    };
    score = (score + bonus).clamp(0.0, 1.0);
    // The weakest parts first: they decide.
    let mut told: Vec<(f32, String)> = vec![
        (parts.tempo, tempo_words(a.bpm, b.bpm, stretch, half)),
        (
            parts.key,
            if shift != 0 {
                format!("{move_name}, fixed by shifting {shift:+} semitones")
            } else {
                move_name.to_owned()
            },
        ),
        (parts.energy, energy_words(step, curve)),
        (parts.mood, format!("mood {:.0}% alike", parts.mood * 100.0)),
    ];
    if !a.genre.is_empty() && !b.genre.is_empty() {
        told.push((
            parts.genre,
            if parts.genre >= 0.99 { "same genre".into() } else { format!("{} then {}", a.genre, b.genre) },
        ));
    }
    if let (Some(x), Some(y)) = (a.loudness, b.loudness) {
        told.push((parts.loud, format!("loudness {x:.0} then {y:.0} LUFS")));
    }
    told.sort_by(|x, y| x.0.total_cmp(&y.0));
    reasons.extend(told.into_iter().map(|(_, s)| s));
    reasons.extend(notes);
    if a.register > 0 && a.register.abs_diff(b.register) <= 3 && a.voice_bright.abs_diff(b.voice_bright) <= 30 {
        reasons.push("both voices sit alike: fine, though a change of voice gives variety".into());
    }
    Chem { score, parts, stretch, half_time: half, key_move: move_name, shift, energy_step: step, join, reasons }
}

fn tempo_words(a: f32, b: f32, stretch: f32, half: bool) -> String {
    if a <= 0.0 || b <= 0.0 {
        return "tempo not known".into();
    }
    let h = if half { ", half or double time" } else { "" };
    format!("{a:.0} to {b:.0} bpm{h}, stretched {stretch:+.1}%")
}

fn energy_words(step: f32, curve: Curve) -> String {
    let way = if step > 0.05 {
        "energy up"
    } else if step < -0.05 {
        "energy down"
    } else {
        "energy held"
    };
    let want = match curve {
        Curve::Rising => "the set rising",
        Curve::Hold => "the set holding",
        Curve::Falling => "the set cooling",
    };
    format!("{way} by {:.0} with {want}", step * 100.0)
}

/// The best way from `a` to `b` by their maps: the reasons it adds, and a small bonus or cost to the score.
fn join(a: &SongMap, b: &SongMap, leaving: Option<u32>) -> (Join, Vec<String>, f32) {
    let mut notes = Vec::new();
    let from = leaving.unwrap_or(0);
    let outs = a.doors.iter().filter(|d| d.out && d.bar + d.bars > from);
    // The latest exit that is not past where the song ends; an outro before a breakdown.
    let out = outs.max_by_key(|d| (d.bar + d.bars == a.bars.len() as u32, d.bar));
    let inn = b.doors.iter().find(|d| !d.out);
    let sung = |m: &SongMap, bar: u32, bars: u32| {
        m.bars.iter().skip(bar as usize).take(bars as usize).map(|b| b.forward).max().unwrap_or(0)
    };
    let end = a.bars.len() as u32;
    match (out, inn) {
        (Some(o), Some(i)) => {
            let bars = (o.bars.min(i.bars) / 4 * 4).min(32);
            if bars >= 4 && (o.voice < SOFT_VOICE || i.voice < SOFT_VOICE) {
                let at = o.bar + o.bars - bars;
                notes.push(format!(
                    "blend {bars} bars: bar {} of the first over the second's {}-bar intro, no singing over singing",
                    at + 1,
                    i.bars
                ));
                let mut bonus = 0.04;
                if let Some(k) = b.key.filter(|_| o.voice > 0) {
                    let fit = a.voice.fits(k);
                    notes.push(format!("the first's soft voice fits the second's key {:.0}%", fit * 100.0));
                    bonus += (fit - 0.7) * 0.05;
                }
                if a.voice.delivery == Delivery::Rapped && o.voice > 0 && b.mood.dense > 30 {
                    notes.push("a rapped part over a busy melodic intro is weaker than over a beat alone".into());
                    bonus -= 0.03;
                }
                return (Join { out_bar: at, in_bar: 0, bars, style: Style::Blend }, notes, bonus);
            }
            loop_or_cut(a, b, i.bars, end, notes)
        }
        (None, Some(i)) => loop_or_cut(a, b, i.bars, end, notes),
        _ => {
            let last = a
                .sections
                .iter()
                .rev()
                .find(|s| s.kind != PhraseKind::Outro)
                .map_or(end.saturating_sub(8), |s| s.bar + s.bars);
            let style = if sung(a, last.saturating_sub(4), 4) >= SOFT_VOICE { Style::EchoOut } else { Style::Cut };
            notes.push(format!("{} at bar {}: neither song has room to blend", style.name(), last + 1));
            (Join { out_bar: last, in_bar: 0, bars: 1, style }, notes, -0.03)
        }
    }
}

/// With the second song's intro of `intro` bars and no clean exit long enough on the first: hold a clean loop of
/// the first under that intro, else cut on the first's last phrase.
fn loop_or_cut(a: &SongMap, _b: &SongMap, intro: u32, end: u32, mut notes: Vec<String>) -> (Join, Vec<String>, f32) {
    let late = a
        .loops
        .iter()
        .filter(|l| !l.sung && l.seam >= 80 && l.bar + l.bars >= end.saturating_sub(16))
        .max_by_key(|l| l.seam);
    if let (Some(l), true) = (late, intro >= 8) {
        notes.push(format!(
            "loop bars {}-{} of the first (seam {}) under the second's intro",
            l.bar + 1,
            l.bar + l.bars,
            l.seam
        ));
        return (Join { out_bar: l.bar, in_bar: 0, bars: (intro / 4 * 4).min(32), style: Style::LoopOut }, notes, 0.0);
    }
    let cut = a.sections.last().map_or(end, |s| s.bar);
    notes.push(format!("cut on the phrase at bar {}: no unsung bars to blend over", cut + 1));
    (Join { out_bar: cut, in_bar: 0, bars: 1, style: Style::Cut }, notes, -0.02)
}

/// The best songs to follow `from`, as places in `all` with their quick scores, best first; `skip` leaves some out
/// (the song itself, those already in the set). Keeps variety: no artist twice in a row.
pub fn next(from: &Traits, all: &[Traits], curve: Curve, n: usize, skip: impl Fn(usize) -> bool) -> Vec<(usize, f32)> {
    let mut scored: Vec<(usize, f32)> = all
        .iter()
        .enumerate()
        .filter(|(i, t)| !skip(*i) && (from.artist.is_empty() || t.artist != from.artist))
        .map(|(i, t)| (i, quick(from, t, curve)))
        .collect();
    let n = n.min(scored.len());
    if n == 0 {
        return Vec::new();
    }
    scored.select_nth_unstable_by(n - 1, |x, y| y.1.total_cmp(&x.1).then(x.0.cmp(&y.0)));
    scored.truncate(n);
    scored.sort_by(|x, y| y.1.total_cmp(&x.1).then(x.0.cmp(&y.0)));
    scored
}

/// Chemistry as the library's match colour, red through amber to green.
pub fn colour(score: f32) -> u32 {
    crate::estimate::match_colour((score - 0.35) / 0.55)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use djsugar_engine::songmap::{Bar, Door, Voice, VoiceFrom};

    pub fn traits(bpm: f32, tonic: u8, minor: bool, energy: f32) -> Traits {
        Traits { bpm, key: Some(Key { tonic, minor }), energy, ..Traits::default() }
    }

    fn sung_map(intro_voice: u8, outro_voice: u8) -> SongMap {
        let mut m = SongMap::guess(124.0, Some(Key { tonic: 9, minor: true }), 200.0);
        m.guessed = false;
        m.bars = (0..64).map(|i| Bar { start: f64::from(i) * 2.0, forward: 70, vocal: 80, ..Bar::default() }).collect();
        m.doors = vec![
            Door { bar: 0, bars: 8, out: false, voice: intro_voice },
            Door { bar: 56, bars: 8, out: true, voice: outro_voice },
        ];
        m.voice = Voice {
            from: VoiceFrom::Guess,
            share: 80,
            low: 60,
            centre: 66,
            high: 72,
            notes: [0; 12],
            bright: 150,
            forward: 70,
            delivery: Delivery::Sung,
        };
        m
    }

    #[test]
    fn a_neighbour_key_beats_a_clash_at_the_same_tempo() {
        let a = traits(124.0, 9, true, 0.6);
        let fifth = traits(124.0, 4, true, 0.6);
        let clash = traits(124.0, 3, true, 0.6);
        let (good, bad) =
            (chem(&a, &fifth, None, None, None, Curve::Hold), chem(&a, &clash, None, None, None, Curve::Hold));
        assert!(good.score > bad.score + 0.1, "{} {}", good.score, bad.score);
        assert_eq!(good.key_move, "a fifth up");
        assert_eq!(bad.key_move, "a key clash");
        // A clash names itself first, as it decides.
        assert!(bad.reasons[0].contains("clash"), "{:?}", bad.reasons);
        // A semitone shift fixes it, and the reasons say so.
        assert_eq!(bad.shift, 1);
        assert!(bad.reasons.iter().any(|r| r.contains("shifting +1")), "{:?}", bad.reasons);
    }

    #[test]
    fn half_time_is_found() {
        let (m, stretch, half) = tempo(140.0, 70.5);
        assert!(half && m > 0.7 && (stretch + 0.7).abs() < 0.1, "{m} {stretch}");
        let (m, _, half) = tempo(128.0, 100.0);
        assert!(!half && m == 0.0);
    }

    #[test]
    fn singing_is_never_laid_over_singing() {
        let a = traits(124.0, 9, true, 0.6);
        let c = chem(&a, &a, Some(&sung_map(80, 80)), Some(&sung_map(80, 80)), None, Curve::Hold);
        assert_ne!(c.join.style, Style::Blend, "{:?}", c.join);
        // One side unsung: a blend over it.
        let c = chem(&a, &a, Some(&sung_map(80, 0)), Some(&sung_map(80, 80)), None, Curve::Hold);
        assert_eq!(c.join.style, Style::Blend);
        assert_eq!((c.join.out_bar, c.join.bars), (56, 8));
    }

    #[test]
    fn a_drop_ranks_under_a_hold_when_the_set_rises() {
        let a = traits(124.0, 9, true, 0.6);
        let hold = traits(124.0, 9, true, 0.65);
        let drop = traits(124.0, 9, true, 0.3);
        let (h, d) =
            (chem(&a, &hold, None, None, None, Curve::Rising), chem(&a, &drop, None, None, None, Curve::Rising));
        assert!(h.score > d.score);
        assert!(d.reasons[0].starts_with("energy down"), "{:?}", d.reasons);
    }

    #[test]
    fn leaving_a_for_b_differs_from_leaving_b_for_a() {
        let a = traits(124.0, 9, true, 0.4);
        let b = traits(124.0, 9, true, 0.6);
        let ab = chem(&a, &b, None, None, None, Curve::Rising).score;
        let back = chem(&b, &a, None, None, None, Curve::Rising).score;
        assert!(ab > back);
        // With no curve to suit, the same pair scores alike either way.
        assert_eq!(quick(&a, &b, Curve::Hold), quick(&b, &a, Curve::Hold));
    }

    #[test]
    fn what_next_over_a_whole_library_is_quick() {
        let all: Vec<Traits> = (0..715u32)
            .map(|i| Traits {
                artist: format!("artist {}", i % 300),
                ..traits(90.0 + (i * 37 % 60) as f32, (i * 5 % 12) as u8, i % 2 == 0, (i * 13 % 100) as f32 / 100.0)
            })
            .collect();
        let t = std::time::Instant::now();
        let best = next(&all[0], &all, Curve::Hold, 10, |i| i == 0);
        let took = t.elapsed();
        eprintln!("what next over 715 songs: {took:?}");
        assert_eq!(best.len(), 10);
        assert!(best.windows(2).all(|w| w[0].1 >= w[1].1));
        assert!(best.iter().all(|(i, _)| all[*i].artist != all[0].artist));
        // 714 quick scores; a few milliseconds even unoptimised.
        assert!(took.as_millis() < 20, "{took:?}");
        assert_eq!(best, next(&all[0], &all, Curve::Hold, 10, |i| i == 0), "the same each time");
    }
}
