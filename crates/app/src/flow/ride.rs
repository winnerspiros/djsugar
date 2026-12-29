//! Flow's ride: a song playing alone stays clean but for a rare accent into a drop or chorus that starts a phrase,
//! as often as DJs move mid-song (the move prior's solo rate, not the busier blend rate); each curve ends on the
//! value the control was found at, and its kind is drawn by the measured rates ([`Prior`]).

use djsugar_engine::automation::{MAX_POINTS, Points, Pulse, Shape};

/// A control a ride lane plays on the song's deck.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Target {
    /// Low, mid, high gain.
    Eq(u8),
    /// The quick effect's filter knob, 0.5 open.
    Filter,
    /// Stem level: drums, bass, the rest, vocals.
    Stem(u8),
    Fader,
    /// An echo's and a reverb's send, in a free slot of the deck's pad unit.
    Echo,
    Reverb,
    /// A scratch on the beat: the lane's first point is when.
    Scratch,
    /// A loop roll pad of 1, 1/2, 1/4, 1/8 beats (0..4).
    Roll(u8),
}

impl Target {
    /// `[group], item` on deck `d` (any of the engine's decks); None for the effects and the scratch, whose
    /// slot or gesture is found when they are sent.
    pub fn key(self, d: usize) -> Option<(String, String)> {
        use djsugar_engine as e;
        Some(match self {
            Target::Eq(b) => (e::eq_group(d), format!("parameter{}", b + 1)),
            Target::Filter => (e::quick_effect_group(d), "super1".to_owned()),
            Target::Stem(k) => (e::stem_group(d, usize::from(k)), "volume".to_owned()),
            Target::Fader => ("[Master]".to_owned(), "crossfader".to_owned()),
            Target::Roll(n) => {
                (e::deck_group(d), format!("beatlooproll_{}_activate", e::size_name(2f64.powi(-i32::from(n)))))
            }
            Target::Echo | Target::Reverb | Target::Scratch => return None,
        })
    }

    /// The effect a send target loads, by name in the effect table.
    pub fn effect(self) -> Option<&'static str> {
        match self {
            Target::Echo => Some("Tape Echo"),
            Target::Reverb => Some("Reverb"),
            _ => None,
        }
    }

    /// Every target a ride may play, for capturing and calling them off.
    pub fn all() -> impl Iterator<Item = Target> {
        (0..3)
            .map(Target::Eq)
            .chain([Target::Filter, Target::Fader, Target::Echo, Target::Reverb])
            .chain((0..4).map(Target::Stem))
            .chain((0..4).map(Target::Roll))
    }

    /// The value it is found at when nobody captured one: controls left as they should be.
    pub fn rest(self) -> f64 {
        match self {
            Target::Eq(_) | Target::Stem(_) => 1.0,
            Target::Filter => 0.5,
            Target::Fader | Target::Echo | Target::Reverb | Target::Scratch | Target::Roll(_) => 0.0,
        }
    }
}

/// The kinds of move a ride is made of; a combination plays several at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A band dipped and brought back.
    EqRide,
    /// The bass taken out for the last beat and slammed back on the 1.
    BassKill,
    /// A high-pass rise, back open on the 1.
    FilterRise,
    /// The drums out for a build and back on the 1.
    DrumMute,
    /// The voice alone.
    VocalAlone,
    /// A stem chopped on and off per 1/2, 1/4 or 1/8 beat.
    Chop,
    /// The fader cut away and back on the beat.
    FaderCut,
    /// A loop roll tightening into the 1.
    Roll,
    /// An echo throw on the last beat.
    EchoThrow,
    /// A reverb swelling into the 1, cut there.
    Wash,
    /// A scratch on the last beat.
    Scratch,
}

pub const KINDS: [Kind; 11] = [
    Kind::EqRide,
    Kind::BassKill,
    Kind::FilterRise,
    Kind::DrumMute,
    Kind::VocalAlone,
    Kind::Chop,
    Kind::FaderCut,
    Kind::Roll,
    Kind::EchoThrow,
    Kind::Wash,
    Kind::Scratch,
];

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::EqRide => "eq_ride",
            Kind::BassKill => "bass_kill",
            Kind::FilterRise => "filter_rise",
            Kind::DrumMute => "drum_mute",
            Kind::VocalAlone => "vocal_alone",
            Kind::Chop => "chop",
            Kind::FaderCut => "fader_cut",
            Kind::Roll => "roll",
            Kind::EchoThrow => "echo_throw",
            Kind::Wash => "wash",
            Kind::Scratch => "scratch",
        }
    }

    fn index(self) -> usize {
        KINDS.iter().position(|&k| k == self).unwrap_or(0)
    }

    /// The decoder's move types this kind stands for (none: one the data has no rate for).
    fn move_types(self) -> &'static [&'static str] {
        match self {
            Kind::EqRide => &["eq"],
            Kind::BassKill => &["eq_kill"],
            Kind::FilterRise => &["filter"],
            Kind::DrumMute | Kind::VocalAlone => &["stem_mute"],
            Kind::FaderCut => &["fader"],
            Kind::Roll => &["loop"],
            Kind::EchoThrow => &["echo"],
            Kind::Wash => &["reverb"],
            Kind::Chop | Kind::Scratch => &[],
        }
    }

    fn stems(self) -> bool {
        matches!(self, Kind::DrumMute | Kind::VocalAlone | Kind::Chop)
    }

    /// A performer's move (scratch, chop, roll, stem out): alone, only in a performer's style (open format,
    /// hip-hop, EDM, soundsystem); in Georgian pop they were heard as backspins and mutes for no reason.
    fn performs(self) -> bool {
        matches!(self, Kind::Scratch | Kind::FaderCut | Kind::Chop | Kind::Roll | Kind::DrumMute | Kind::VocalAlone)
    }

    /// A small accent heard as part of the song, taken into any phrase line, not only a drop or chorus.
    fn quiet(self) -> bool {
        matches!(self, Kind::EqRide | Kind::BassKill | Kind::FilterRise)
    }

    /// A build, which may run two bars into the line; every other accent is the line's last bar.
    fn builds(self) -> bool {
        matches!(self, Kind::FilterRise | Kind::DrumMute | Kind::Roll | Kind::Wash)
    }

    /// Why it plays where it does, for the log.
    pub fn reason(self) -> &'static str {
        match self {
            Kind::EqRide => "a band dipped into the next phrase",
            Kind::BassKill => "the bass out on the last beat, back on the phrase's 1",
            Kind::FilterRise => "a high-pass build into the next phrase",
            Kind::DrumMute => "the drums out to build, back on the phrase's 1",
            Kind::VocalAlone => "the voice alone into the next phrase",
            Kind::Chop => "a stem chopped into the next phrase",
            Kind::FaderCut => "a cut on the last bar, slammed back on the phrase's 1",
            Kind::Roll => "a loop roll tightening into the next phrase",
            Kind::EchoThrow => "an echo on the last sung word before the next phrase",
            Kind::Wash => "a reverb swell cut on the phrase's 1",
            Kind::Scratch => "a scratch in the vocal gap before the next phrase",
        }
    }
}

/// How busy a solo song is and which accents it takes, read from `flow_ride_prior.txt` (else the measured default).
#[derive(Clone, Debug, PartialEq)]
pub struct Prior {
    /// Control changes a minute mid-song, away from any transition (a held change; a chop is one in, one out).
    pub moves_per_min: f64,
    /// How often each kind starts, by [`KINDS`].
    pub weight: [f64; KINDS.len()],
    /// Chop steps: shares of 1/2, 1/4 and 1/8 of a beat.
    pub chop_div: [f64; 3],
    /// Where the numbers came from.
    pub source: String,
}

/// The measured default; see `flow-train/scripts/ride_stats.py`.
pub const DEFAULT_PRIOR: &str = include_str!("ride_prior.txt");

impl Prior {
    /// Reads `key=value` lines: `moves_per_min`, `weight.<kind>`, `chop_div.<2|4|8>`, `source`. Unknown lines
    /// are skipped.
    pub fn parse(text: &str) -> Prior {
        let mut p =
            Prior { moves_per_min: 0.0, weight: [1.0; KINDS.len()], chop_div: [1.0, 1.0, 1.0], source: String::new() };
        let kind = |s: &str| KINDS.iter().position(|k| k.name() == s);
        for line in text.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            if k == "source" {
                p.source = v.to_owned();
                continue;
            }
            let Ok(x) = v.parse::<f64>() else { continue };
            if !x.is_finite() || x < 0.0 {
                continue;
            }
            let parts: Vec<&str> = k.split('.').collect();
            match parts[..] {
                ["moves_per_min"] => p.moves_per_min = x.min(3000.0),
                ["weight", a] => {
                    if let Some(i) = kind(a) {
                        p.weight[i] = x;
                    }
                }
                ["chop_div", "2"] => p.chop_div[0] = x,
                ["chop_div", "4"] => p.chop_div[1] = x,
                ["chop_div", "8"] => p.chop_div[2] = x,
                _ => {}
            }
        }
        p
    }

    /// Whether solo songs take accents at all: the shipped prior's rate is above none.
    pub fn solo_on() -> bool {
        Prior::parse(DEFAULT_PRIOR).with_moves(super::move_prior::get()).moves_per_min > 0.0
    }

    /// The owner's prior file in the app's folder if there is one, else the default under the move prior.
    pub fn load() -> Prior {
        let own = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("flow_ride_prior.txt")).ok());
        match own {
            Some(t) => Prior::parse(&t),
            None => Prior::parse(DEFAULT_PRIOR).with_moves(super::move_prior::get()),
        }
    }

    /// This prior with the move prior's numbers where it has them: its mid-song rate when this sets none, each kind's weight by the rates of the decoder's types it stands for (shared out as `MovePrior::odds`, kinds
    /// it never shows splitting the innovation share).
    pub fn with_moves(mut self, m: &super::move_prior::MovePrior) -> Prior {
        let types: Vec<&[&str]> = KINDS.iter().map(|k| k.move_types()).collect();
        if types.iter().any(|t| m.rate(t) > 0.0) {
            let odds = m.odds(&types, &[]);
            // A stem kind takes the share of her mutes on its stem.
            let stem = |k: Kind| match k {
                Kind::DrumMute => m.stem_mute[0],
                Kind::VocalAlone => m.stem_mute[1] + m.stem_mute[2] + m.stem_mute[0],
                _ => 1.0,
            };
            let has = m.stem_mute.iter().sum::<f64>() > 0.0;
            for (k, w) in KINDS.iter().zip(odds) {
                self.weight[k.index()] = if has { w * stem(*k) } else { w };
            }
        }
        if self.moves_per_min <= 0.0 {
            self.moves_per_min = m.solo_per_min;
        }
        self.source = format!("{} (rates under {})", self.source, m.source);
        self
    }
}

/// One control's curve: beats from the window's first downbeat, on the deck's grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lane {
    pub target: Target,
    pub kind: Kind,
    pub points: Points,
    /// Its first and last beat.
    pub from: f64,
    pub to: f64,
    /// Control changes it makes.
    pub moves: u32,
}

/// What a window is planned over.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub bars: u32,
    pub beats_per_bar: f64,
    pub bpm: f64,
    pub stems: bool,
    /// Each target's value when the ride began, which every lane ends on.
    pub found: Vec<(Target, f64)>,
    /// The fader side the deck plays from, -1 left or 1 right.
    pub side: f64,
    /// Whether the window ends on a phrase line, where builds, rolls and washes land.
    pub phrase_end: bool,
    /// Whether that phrase is a drop or chorus hit, the only line a solo accent leads into.
    pub hit: bool,
    /// Whether the window is among the last lines before the mix, which lead into it.
    pub lead_in: bool,
    /// Whether the song's style takes a performer's moves ([`Kind::performs`]).
    pub performer: bool,
    /// Its sung spans in beats from its start, from timed words or the vocal stem (else None).
    pub sung: Option<Vec<(f64, f64)>>,
    /// Changes the song has earned at the solo rate since its last accent.
    pub owed: f64,
}

impl Window {
    fn found(&self, t: Target) -> f64 {
        self.found.iter().find(|f| f.0 == t).map_or(t.rest(), |f| f.1)
    }

    /// Whether a voice sings anywhere in `from..to` beats; with untimed words, as if it might.
    fn sings(&self, from: f64, to: f64) -> bool {
        self.sung.as_ref().is_none_or(|s| s.iter().any(|&(a, b)| a < to && from < b))
    }

    /// The beat a throw lands on: the beat after a sung line ends inside `at..end`, latest first; the bar's 1
    /// when words are untimed; None when no line ends there.
    fn line_end(&self, at: f64, end: f64) -> Option<f64> {
        let Some(s) = &self.sung else { return Some(end) };
        s.iter().map(|l| l.1.ceil()).filter(|&b| b > at + 1.0 && b <= end).max_by(f64::total_cmp)
    }
}

/// Where a move of `kind` from `at` to `end` beats is placed well: only into a drop or chorus hit, a performer's
/// move only in a performer's style, and never over a sung word (a throw takes the tail of the line before).
fn placed(kind: Kind, w: &Window, at: f64, end: f64) -> bool {
    let last = f64::from(w.bars) * w.beats_per_bar;
    let line = w.phrase_end && (end - last).abs() < 1e-9;
    // A build or effect leads only into a drop or chorus; in the lines before the mix a band dipped, the bass out
    // or a filter rise into any line. Kept to hits alone, ORES's one chorus read lay past its mix: 0 moves.
    if !line || (!w.hit && !(w.lead_in && kind.quiet())) || (kind.performs() && !w.performer) {
        return false;
    }
    match kind {
        Kind::EchoThrow => w.sung.is_some() && w.line_end(at, end).is_some() && !w.sings(end - 1.0, end),
        _ => w.sung.is_some() && !w.sings(at, end),
    }
}

/// The share of EQ rides that lift rather than cut: 11 boosts to 17 cuts a minute in the reference sets.
const BOOST_SHARE: f64 = 11.0 / 28.0;

/// A small seeded generator, so a window plans the same from the same seed.
struct Draw(u64);

impl Draw {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn pick(&mut self, w: &[f64]) -> Option<usize> {
        let sum: f64 = w.iter().sum();
        if sum <= 0.0 {
            return None;
        }
        let mut x = self.next() * sum;
        for (i, &v) in w.iter().enumerate() {
            if x < v {
                return Some(i);
            }
            x -= v;
        }
        Some(w.len() - 1)
    }
}

/// A lane from `(beat, value, shape)` points that starts and ends on `home`.
fn curve(target: Target, kind: Kind, home: f64, pts: &[(f64, f64, Shape)]) -> Lane {
    let mut p = Points::new();
    p.push(pts.first().map_or(0.0, |x| x.0), home, Shape::Step);
    for &(b, v, s) in pts.iter().take(MAX_POINTS - 2) {
        p.push(b, v, s);
    }
    let (from, to) = (pts.first().map_or(0.0, |x| x.0), pts.last().map_or(0.0, |x| x.0));
    p.push(to, home, Shape::Step);
    let moves = p.as_slice().windows(2).filter(|w| w[0].value != w[1].value).count() as u32;
    Lane { target, kind, points: p, from, to, moves }
}

/// A chop on `target` from `from` for `beats`: per `div` beats `on` for half a step, `home` between, then home.
pub fn pattern(target: Target, home: f64, on: f64, from: f64, beats: f64, div: f64, seed: u32) -> Lane {
    let steps = (beats / div).round().clamp(1.0, 256.0) as u16;
    let pulse = Pulse {
        start: from,
        div,
        steps,
        swing: 0.0,
        accel: 0.0,
        density: [1.0, 1.0],
        duty: 0.5,
        seed,
        on,
        off: home,
        toggle: false,
        every: 1,
        phase: 0,
    };
    let to = from + f64::from(steps) * div;
    let mut p = Points::new();
    p.push(from, home, Shape::Step);
    p.push(to, home, Shape::Hold);
    Lane { target, kind: Kind::Chop, points: p.with_pulse(pulse), from, to, moves: 2 }
}

/// The lanes of one move of `kind` from beat `at` for `beats`, ending on the 1 at `at + beats`.
fn make(kind: Kind, w: &Window, divs: &[f64; 3], at: f64, beats: f64, d: &mut Draw) -> Vec<Lane> {
    let end = at + beats;
    let bar = w.beats_per_bar;
    let f = |t| w.found(t);
    match kind {
        Kind::EqRide => {
            // Small and musical: a cut of 1.5 to 6 dB, or (as often as the reference boosts) a lift of at most 2 dB
            // on the mids or highs, which leaves the limiter its room.
            let band = [0u8, 1, 2][d.pick(&[1.0, 1.0, 1.2]).unwrap_or(2)];
            let t = Target::Eq(band);
            let lift = band > 0 && d.next() < BOOST_SHARE;
            let to = if lift { f(t) * (1.08 + 0.18 * d.next()) } else { f(t) * (0.5 + 0.34 * d.next()) };
            let half = (beats * 0.5).max(1.0);
            vec![curve(
                t,
                kind,
                f(t),
                &[(at, f(t), Shape::Step), (at + half, to, Shape::SCurve), (end, f(t), Shape::SCurve)],
            )]
        }
        Kind::BassKill => {
            let t = Target::Eq(0);
            vec![curve(t, kind, f(t), &[(end - 1.0, 0.0, Shape::Hold), (end, f(t), Shape::Hold)])]
        }
        Kind::FilterRise => {
            let t = Target::Filter;
            let top = (f(t) + 0.2 + 0.25 * d.next()).min(0.95);
            vec![curve(
                t,
                kind,
                f(t),
                &[(at, f(t), Shape::Step), (end - 0.25, top, Shape::Exp), (end, f(t), Shape::Hold)],
            )]
        }
        Kind::DrumMute => {
            let t = Target::Stem(0);
            vec![curve(t, kind, f(t), &[(at, 0.0, Shape::Hold), (end, f(t), Shape::Hold)])]
        }
        Kind::VocalAlone => {
            let from = (end - bar * (1.0 + d.next().round())).max(at);
            (0..3)
                .map(|k| {
                    let t = Target::Stem(k);
                    curve(t, kind, f(t), &[(from, 0.0, Shape::Hold), (end, f(t), Shape::Hold)])
                })
                .collect()
        }
        Kind::Chop => {
            let div = [0.5, 0.25, 0.125][d.pick(divs).unwrap_or(1)];
            let t = Target::Stem([0u8, 2][d.pick(&[1.0, 0.7]).unwrap_or(0)]);
            let len = (bar * (0.5 + 0.5 * d.next().round())).min(beats);
            vec![pattern(t, f(t), 0.0, end - len, len, div, (d.next() * 1e9) as u32)]
        }
        Kind::FaderCut => {
            let div = [0.5, 0.25][d.pick(&[1.0, 1.0]).unwrap_or(0)];
            let t = Target::Fader;
            let len = bar.min(beats);
            vec![Lane { kind, ..pattern(t, f(t), -w.side, end - len, len, div, (d.next() * 1e9) as u32) }]
        }
        Kind::Roll => {
            let one = (end - bar).max(at);
            let q = bar / 4.0;
            (0..3u8)
                .map(|n| {
                    let t = Target::Roll(n + 1);
                    let from = one + f64::from(n) * q * 1.5;
                    let to = if n == 2 { end } else { from + q * 1.5 };
                    curve(t, kind, 0.0, &[(from, 1.0, Shape::Hold), (to, 0.0, Shape::Hold)])
                })
                .collect()
        }
        Kind::EchoThrow => {
            let t = Target::Echo;
            let on = w.line_end(at, end).unwrap_or(end);
            vec![curve(t, kind, 0.0, &[(on - 1.0, 0.7, Shape::Hold), (on + 1.0, 0.0, Shape::SCurve)])]
        }
        Kind::Wash => {
            let t = Target::Reverb;
            let from = (end - bar).max(at);
            vec![curve(t, kind, 0.0, &[(from, 0.0, Shape::Step), (end, 0.6, Shape::Exp), (end, 0.0, Shape::Step)])]
        }
        Kind::Scratch => {
            let mut l = curve(Target::Scratch, kind, 0.0, &[(end - 1.0, 1.0, Shape::Step), (end, 0.0, Shape::Step)]);
            l.moves = 1;
            vec![l]
        }
    }
}

/// A window's accent: none unless it ends on the line where the song's next phrase starts and the song has earned
/// the accent's changes; then one move drawn by the prior's weights, ending on that line.
pub fn plan(w: &Window, prior: &Prior, seed: u64) -> Vec<Lane> {
    let mut d = Draw(seed | 1);
    let bar = w.beats_per_bar.max(1.0);
    let end = f64::from(w.bars) * bar;
    if !w.phrase_end {
        return Vec::new();
    }
    let weights: Vec<f64> =
        KINDS.iter().map(|&k| if w.stems || !k.stems() { prior.weight[k.index()] } else { 0.0 }).collect();
    for _ in 0..16 {
        let Some(k) = d.pick(&weights).map(|k| KINDS[k]) else { break };
        let len = if k.builds() { bar * [1.0, 2.0][d.pick(&[2.0, 1.0]).unwrap_or(0)] } else { bar };
        if !placed(k, w, end - len, end) {
            continue;
        }
        let lanes = make(k, w, &prior.chop_div, end - len, len, &mut d);
        if f64::from(lanes.iter().map(|l| l.moves).sum::<u32>()) <= w.owed {
            return lanes;
        }
    }
    Vec::new()
}

/// Bars a ride plans at once: a window's lanes are sent as it begins.
pub const WINDOW_BARS: u32 = 4;

/// Whether the window from bar `first` ends on a line a move may lead into: a phrase start where the song has
/// phrases, else every 8th bar of its grid. Waiting on phrases a song had none of, rides ended with 0 moves.
pub fn on_line(phrase_next: bool, has_phrases: bool, first: i64) -> bool {
    phrase_next || (!has_phrases && (first + i64::from(WINDOW_BARS)).rem_euclid(8) == 0)
}

/// A ride under way on one deck: what it found, the lanes waiting to be sent (with the second their window's
/// first downbeat falls at in the track) and until when each control is taken.
#[derive(Clone, Debug)]
pub struct Ride {
    pub deck: usize,
    pub load: u64,
    pub found: Vec<(Target, f64)>,
    pub prior: Prior,
    pub waiting: Vec<(f64, Lane)>,
    pub busy: Vec<(Target, f64)>,
    /// The next window's first bar.
    pub next: i64,
    /// Changes earned at the solo rate since the last accent.
    pub owed: f64,
    /// Effect slots its sends loaded, to unload when it ends.
    pub slots: Vec<(usize, usize)>,
    /// Changes and lane starts sent, and the seconds of song ridden, for the log.
    pub moves: u64,
    pub lanes: u64,
    pub most: usize,
}

impl Ride {
    pub fn new(deck: usize, load: u64, found: Vec<(Target, f64)>, prior: Prior) -> Ride {
        let slots = Vec::new();
        Ride {
            deck,
            load,
            found,
            prior,
            waiting: Vec::new(),
            busy: Vec::new(),
            next: i64::MIN,
            owed: 0.0,
            slots,
            moves: 0,
            lanes: 0,
            most: 0,
        }
    }

    /// Lets go for a hand on the screen: nothing waits to be sent, and the controls its lanes under way hold are
    /// handed back (returned, to stop their lanes); what it earned and its next window are kept.
    pub fn hold(&mut self) -> Vec<Target> {
        self.waiting.clear();
        std::mem::take(&mut self.busy).into_iter().map(|b| b.0).collect()
    }

    /// The lanes due by `now` (track seconds) at `beat` seconds a beat whose control is free, taken out of the
    /// waiting list with their window's second; a lane on a taken control waits for it.
    pub fn due(&mut self, now: f64, beat: f64, ahead: f64) -> Vec<(f64, Lane)> {
        self.busy.retain(|b| b.1 > now);
        let mut out = Vec::new();
        let mut i = 0;
        while i < self.waiting.len() {
            let (at, l) = self.waiting[i];
            let start = at + l.from * beat;
            let free = !self.busy.iter().any(|b| b.0 == l.target);
            if start - now <= ahead && free {
                self.waiting.swap_remove(i);
                self.busy.push((l.target, at + l.to * beat));
                self.moves += u64::from(l.moves);
                self.lanes += 1;
                out.push((at, l));
            } else if start + beat < now {
                // Its moment passed while the control was taken: dropped, not played late.
                self.waiting.swap_remove(i);
            } else {
                i += 1;
            }
        }
        self.most = self.most.max(self.busy.len());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> Window {
        let found = Target::all().map(|t| (t, if t == Target::Fader { -1.0 } else { t.rest() })).collect();
        let (bars, side, sung) = (8, -1.0, None);
        let (hit, sung) = (true, Some(sung.unwrap_or_default()));
        Window {
            bars,
            beats_per_bar: 4.0,
            bpm: 124.0,
            stems: true,
            found,
            side,
            phrase_end: true,
            hit,
            lead_in: false,
            performer: true,
            sung,
            owed: 8.0,
        }
    }

    #[test]
    fn every_lane_ends_on_the_value_it_was_found_at() {
        let w = window();
        let prior = Prior::parse(DEFAULT_PRIOR);
        for seed in 1..200 {
            for l in plan(&w, &prior, seed) {
                let pts = l.points.as_slice();
                let last = pts.last().expect("points");
                let home = if matches!(l.target, Target::Roll(_) | Target::Echo | Target::Reverb | Target::Scratch) {
                    0.0
                } else {
                    w.found(l.target)
                };
                assert_eq!(last.value, home, "{:?} {:?}", l.kind, l.target);
                assert!(l.to <= f64::from(w.bars) * 4.0 + 1.0 + 1e-9);
                if let Some(p) = l.points.pulse() {
                    assert_eq!(p.off, home);
                    assert!(p.start + p.beats() <= l.to + 1e-9);
                }
            }
        }
    }

    #[test]
    fn a_solo_song_plays_clean_but_for_an_accent_into_its_next_phrase() {
        let prior = Prior::parse(DEFAULT_PRIOR);
        for seed in 1..200 {
            assert!(plan(&Window { phrase_end: false, ..window() }, &prior, seed).is_empty(), "mid-phrase");
            assert!(plan(&Window { owed: 0.5, ..window() }, &prior, seed).is_empty(), "not earned");
            let lanes = plan(&window(), &prior, seed);
            assert!(lanes.iter().all(|l| l.kind == lanes[0].kind), "one move a window");
            for l in &lanes {
                assert!(
                    l.from >= 24.0 && l.to >= 31.0,
                    "{:?} from {} to {}: not on the last bars",
                    l.kind,
                    l.from,
                    l.to
                );
            }
        }
    }

    #[test]
    fn the_move_prior_sets_the_solo_rate_and_the_kinds() {
        let m = super::super::move_prior::MovePrior::parse(super::super::move_prior::DEFAULT);
        let p = Prior::parse(DEFAULT_PRIOR).with_moves(&m);
        assert_eq!(p.moves_per_min, m.solo_per_min, "the mid-song rate is the data's");
        assert!(p.moves_per_min > 0.0);
        let w = |k: Kind| p.weight[k.index()];
        assert!(w(Kind::FaderCut) > w(Kind::EqRide) && w(Kind::EqRide) > w(Kind::EchoThrow));
        assert!(w(Kind::Scratch) > 0.0 && w(Kind::Chop) > 0.0);
        let total: f64 = KINDS.iter().map(|&k| w(k)).sum();
        assert!(total > 0.0 && total <= 1.0 + 1e-9);
    }

    #[test]
    fn moves_are_placed_by_phrase_and_voice() {
        let prior = Prior::parse(DEFAULT_PRIOR);
        let w = Window { sung: Some(vec![(0.0, 9.5), (20.0, 30.2)]), ..window() };
        for seed in 1..200 {
            for l in plan(&w, &prior, seed) {
                if l.kind == Kind::EchoThrow {
                    let on = l.points.as_slice().iter().find(|p| p.value > 0.0).map_or(0.0, |p| p.beat) + 1.0;
                    assert_eq!(on, 31.0, "a throw at {on}, not on the line's end");
                }
                assert!(l.kind == Kind::EchoThrow || !w.sings(l.from, l.to), "{:?} over a sung word", l.kind);
            }
        }
    }

    #[test]
    fn the_shipped_priors_ride_a_gap_into_a_hit_and_leave_the_singing_alone() {
        let m = super::super::move_prior::MovePrior::parse(super::super::move_prior::DEFAULT);
        let prior = Prior::parse(DEFAULT_PRIOR).with_moves(&m);
        let played = (1..200).filter(|&s| !plan(&window(), &prior, s).is_empty()).count();
        assert!(played > 150, "{played} of 199 windows took an accent");
        let w = Window { sung: Some(vec![(0.0, 32.0)]), ..window() };
        for seed in 1..200 {
            assert!(plan(&w, &prior, seed).iter().all(|l| l.kind == Kind::EchoThrow), "over a sung word");
            assert!(plan(&Window { sung: None, ..window() }, &prior, seed).is_empty(), "unheard voice");
        }
    }

    /// The phone's log: 'ride move at bar N: scratch (a scratch in the vocal gap before the next phrase)' then a
    /// stab scratch on deck 2, fifteen times mid-song in Georgian pop with no mix near; and fader cuts and stem
    /// mutes into every phrase.
    #[test]
    fn a_song_alone_is_never_scratched_cut_or_muted_outside_a_performers_style() {
        let m = super::super::move_prior::MovePrior::parse(super::super::move_prior::DEFAULT);
        let prior = Prior::parse(DEFAULT_PRIOR).with_moves(&m);
        let pop = Window { performer: false, ..window() };
        let mut took = 0;
        // Seeds spread as the ride's are (a song's load and bar hashed): small ones draw the first kind each time.
        let seeds = || (1..400u64).map(|s| s.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        for seed in seeds() {
            let lanes = plan(&pop, &prior, seed);
            assert!(lanes.iter().all(|l| !l.kind.performs()), "{:?} in a pop song", lanes.first().map(|l| l.kind));
            assert!(lanes.iter().all(|l| !matches!(l.target, Target::Scratch | Target::Fader | Target::Stem(_))));
            took += usize::from(!lanes.is_empty());
            assert!(plan(&Window { hit: false, ..pop.clone() }, &prior, seed).is_empty(), "a verse is let be");
            assert!(plan(&Window { hit: false, ..window() }, &prior, seed).is_empty(), "so in any style");
        }
        assert!(took > 0, "a hit may still take a clean accent");
        let performed = seeds().any(|s| plan(&window(), &prior, s).iter().any(|l| l.kind.performs()));
        assert!(performed, "a performer's style keeps its moves");
    }

    #[test]
    fn without_stems_no_stem_is_touched() {
        let w = Window { stems: false, ..window() };
        let prior = Prior::parse(DEFAULT_PRIOR);
        for seed in 1..100 {
            assert!(plan(&w, &prior, seed).iter().all(|l| !matches!(l.target, Target::Stem(_))));
        }
    }

    #[test]
    fn a_lane_waits_while_its_control_is_taken() {
        let prior = Prior::parse(DEFAULT_PRIOR);
        let mut r = Ride::new(0, 1, Vec::new(), prior);
        let one = curve(Target::Filter, Kind::FilterRise, 0.5, &[(0.0, 0.5, Shape::Step), (4.0, 0.8, Shape::Exp)]);
        let two = curve(Target::Filter, Kind::FilterRise, 0.5, &[(4.0, 0.5, Shape::Step), (8.0, 0.8, Shape::Exp)]);
        r.waiting = vec![(10.0, one), (10.0, two)];
        assert_eq!(r.due(9.9, 0.5, 0.25).len(), 1);
        assert!(r.due(11.9, 0.5, 0.25).is_empty(), "the filter is taken until 12 s");
        assert_eq!(r.due(12.0, 0.5, 0.25).len(), 1);
        assert!(r.waiting.is_empty());
    }

    /// The log's 'flow: ride on deck 1' and 'ride on deck 1 ends: 0 lanes, 0 moves' every second or two, at each
    /// press: a touch ended the ride and the next frame began it again, its earned rate lost.
    #[test]
    fn a_touch_lets_the_lanes_go_and_keeps_the_ride() {
        let mut r = Ride::new(0, 1, Vec::new(), Prior::parse(DEFAULT_PRIOR));
        let lane = curve(Target::Eq(0), Kind::EqRide, 1.0, &[(0.0, 0.5, Shape::Linear), (4.0, 1.0, Shape::Linear)]);
        r.waiting.push((10.0, lane));
        r.waiting.push((20.0, lane));
        assert_eq!(r.due(10.0, 0.5, 0.25).len(), 1);
        (r.next, r.owed) = (12, 3.0);
        assert_eq!(r.hold(), vec![Target::Eq(0)], "the lane under way is stopped");
        assert!(r.waiting.is_empty() && r.busy.is_empty(), "nothing is sent under the hand");
        assert_eq!((r.next, r.owed), (12, 3.0), "the ride goes on where it was");
    }

    /// The log's 'ride on deck N ends: 0 lanes, 0 moves': a song with no phrases read still rides on 8-bar lines.
    #[test]
    fn a_song_with_no_phrases_rides_on_eight_bar_lines() {
        let lines: Vec<i64> = (0..24).filter(|&k| on_line(false, false, k)).collect();
        assert_eq!(lines, vec![4, 12, 20]);
        assert!(!on_line(false, true, 4), "phrases read: only their own lines");
        assert!(on_line(true, true, 3));
    }

    /// The log's 'ride on deck 1 ends: 0 lanes, 0 moves' over a whole song: no line before its mix was read as a
    /// drop or chorus, and every accent waited on one. A plain line leading into the mix takes the small ones.
    #[test]
    fn a_song_with_no_hit_still_rides_its_lines() {
        let prior = Prior::parse(DEFAULT_PRIOR).with_moves(super::super::move_prior::get());
        let w = Window { hit: false, lead_in: true, performer: false, sung: Some(Vec::new()), owed: 20.0, ..window() };
        let mut made = 0;
        for seed in 1..200 {
            let lanes = plan(&w, &prior, seed);
            assert!(lanes.iter().all(|l| l.kind.quiet()), "{:?}", lanes.first().map(|l| l.kind));
            made += usize::from(!lanes.is_empty());
        }
        assert!(made > 50, "{made} of 199 windows rode");
    }

    #[test]
    fn a_chop_steps_per_its_division() {
        let l = pattern(Target::Stem(3), 1.0, 0.0, 4.0, 4.0, 0.25, 3);
        let p = l.points.pulse().expect("pulse");
        assert_eq!(p.steps, 16);
        assert_eq!(l.to, 8.0);
        assert_eq!(l.moves, 2);
    }

    #[test]
    fn the_prior_reads_its_file() {
        let p = Prior::parse("moves_per_min=120\nweight.chop=3\nbad\nchop_div.8=2");
        assert_eq!(p.moves_per_min, 120.0);
        assert_eq!(p.weight[Kind::Chop.index()], 3.0);
        assert_eq!(p.chop_div[2], 2.0);
    }
}
