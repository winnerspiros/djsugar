//! Flow's ride: bar-quantised lanes played through a song while it plays alone, several controls at once, each
//! curve over the song's beats ending on the value the control was found at; how many and which go together
//! come from a prior measured on real mixes ([`Prior`]), not fixed rules.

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
}

/// How busy a ride is and which moves go together, read from `flow_ride_prior.txt` (else the measured default).
#[derive(Clone, Debug, PartialEq)]
pub struct Prior {
    /// Control changes a minute as the reference labels count them (a held change; a chop is one in, one out).
    pub moves_per_min: f64,
    /// Lanes playing at once, on average while any plays, and at most.
    pub lanes_at_once: f64,
    pub lanes_most: usize,
    /// How often each kind starts, by [`KINDS`].
    pub weight: [f64; KINDS.len()],
    /// How much likelier kind j is chosen next to kind i already in the same bars.
    pub pair: [[f64; KINDS.len()]; KINDS.len()],
    /// Chop steps: shares of 1/2, 1/4 and 1/8 of a beat.
    pub chop_div: [f64; 3],
    /// Where the numbers came from.
    pub source: String,
}

/// The measured default; see `flow-train/scripts/ride_stats.py`.
pub const DEFAULT_PRIOR: &str = include_str!("ride_prior.txt");

impl Prior {
    /// Reads `key=value` lines: `moves_per_min`, `lanes_at_once`, `lanes_most`, `weight.<kind>`,
    /// `pair.<kind>.<kind>`, `chop_div.<2|4|8>`, `source`. Unknown lines are skipped.
    pub fn parse(text: &str) -> Prior {
        let mut p = Prior {
            moves_per_min: 60.0,
            lanes_at_once: 2.0,
            lanes_most: 4,
            weight: [1.0; KINDS.len()],
            pair: [[1.0; KINDS.len()]; KINDS.len()],
            chop_div: [1.0, 1.0, 1.0],
            source: String::new(),
        };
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
                ["lanes_at_once"] => p.lanes_at_once = x.clamp(1.0, 8.0),
                ["lanes_most"] => p.lanes_most = (x as usize).clamp(1, 8),
                ["weight", a] => {
                    if let Some(i) = kind(a) {
                        p.weight[i] = x;
                    }
                }
                ["pair", a, b] => {
                    if let (Some(i), Some(j)) = (kind(a), kind(b)) {
                        p.pair[i][j] = x;
                        p.pair[j][i] = x;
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

    /// The owner's prior file in the app's folder if there is one, else the default under the move prior.
    pub fn load() -> Prior {
        let own = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("flow_ride_prior.txt")).ok());
        match own {
            Some(t) => Prior::parse(&t),
            None => Prior::parse(DEFAULT_PRIOR).with_moves(super::move_prior::get()),
        }
    }

    /// This prior with the move prior's numbers where it has them: how busy (actions a minute, controls at once),
    /// each kind's weight by the rates of the decoder's types it stands for (shared out as [`MovePrior::odds`],
    /// kinds it never shows splitting the innovation share) and the pairings it measures.
    pub fn with_moves(mut self, m: &super::move_prior::MovePrior) -> Prior {
        if m.actions_per_min > 0.0 {
            self.moves_per_min = m.actions_per_min;
        }
        if let (Some(mean), Some(most)) = (m.at_once_mean(), m.at_once_most()) {
            self.lanes_at_once = mean;
            self.lanes_most = most;
        }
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
        for (i, a) in KINDS.iter().enumerate() {
            for (j, b) in KINDS.iter().enumerate() {
                let pairs = a.move_types().iter().flat_map(|x| b.move_types().iter().map(move |y| (*x, *y)));
                let lifts: Vec<f64> = pairs.filter(|(x, y)| m.paired(x, y)).map(|(x, y)| m.lift(x, y)).collect();
                if !lifts.is_empty() {
                    self.pair[i][j] = lifts.iter().sum::<f64>() / lifts.len() as f64;
                }
            }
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
    /// Its sung lines in beats from its start, when the song's words are timed (else None).
    pub sung: Option<Vec<(f64, f64)>>,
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

/// Where a move of `kind` from `at` to `end` beats is placed well, by the song's phrases and voice: builds land
/// on a phrase line, a voice is played alone or chopped only where it sings, a scratch sits in a vocal gap.
fn placed(kind: Kind, w: &Window, at: f64, end: f64) -> bool {
    let last = f64::from(w.bars) * w.beats_per_bar;
    match kind {
        Kind::Roll | Kind::DrumMute | Kind::Wash => w.phrase_end && (end - last).abs() < 1e-9,
        Kind::FilterRise => end - at <= w.beats_per_bar * 2.0 || (w.phrase_end && (end - last).abs() < 1e-9),
        Kind::VocalAlone | Kind::Chop => w.sings(end - w.beats_per_bar, end),
        Kind::Scratch => w.sung.as_ref().is_none_or(|_| !w.sings(end - 1.0, end)),
        Kind::EchoThrow => w.line_end(at, end).is_some(),
        Kind::EqRide | Kind::BassKill | Kind::FaderCut => true,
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
            let t = Target::Stem([3u8, 0, 2][d.pick(&[1.5, 1.0, 0.7]).unwrap_or(0)]);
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

/// A window's rides: moves drawn by the prior's weights and pairings, placed well, until its changes a minute
/// are reached; each ends on a bar's 1, a control plays once a window, never more lanes at once than allowed.
pub fn plan(w: &Window, prior: &Prior, seed: u64) -> Vec<Lane> {
    let mut d = Draw(seed | 1);
    let bar = w.beats_per_bar.max(1.0);
    let minutes = f64::from(w.bars) * bar / w.bpm.max(40.0);
    let want = (prior.moves_per_min * minutes).round() as u32;
    let mut out: Vec<Lane> = Vec::new();
    let mut made = 0u32;
    let mut tries = 0;
    while made < want && tries < 64 {
        tries += 1;
        // A move ends on a bar's 1 and lasts one bar to a whole phrase.
        let last = d.next() * f64::from(w.bars);
        let end = (last.floor() + 1.0).min(f64::from(w.bars)) * bar;
        let len = (bar * [1.0, 2.0, 4.0][d.pick(&[3.0, 2.0, 1.0]).unwrap_or(0)]).min(end);
        let at = end - len;
        let near: Vec<Kind> = out.iter().filter(|l| l.from < end && at < l.to).map(|l| l.kind).collect();
        let weights: Vec<f64> = KINDS
            .iter()
            .map(|&k| {
                let ok = w.stems || !k.stems();
                let boost: f64 = near.iter().map(|n| prior.pair[n.index()][k.index()]).product();
                if ok { prior.weight[k.index()] * boost } else { 0.0 }
            })
            .collect();
        let Some(k) = d.pick(&weights) else { break };
        if !placed(KINDS[k], w, at, end) {
            continue;
        }
        let lanes = make(KINDS[k], w, &prior.chop_div, at, len, &mut d);
        let clash = lanes.iter().any(|n| out.iter().any(|l| l.target == n.target));
        // Lanes at once only rise where a lane starts: checked at every start inside the new move's span.
        let busy = |t: f64| out.iter().chain(&lanes).filter(|l| l.from <= t && t < l.to).count();
        let (lo, hi) = lanes.iter().fold((f64::MAX, f64::MIN), |(a, b), l| (a.min(l.from), b.max(l.to)));
        let starts = out.iter().chain(&lanes).map(|l| l.from).filter(|&t| t >= lo && t < hi);
        let crowd = starts.chain([lo]).any(|t| busy(t) > prior.lanes_most);
        if clash || crowd {
            continue;
        }
        made += lanes.iter().map(|l| l.moves).sum::<u32>();
        out.extend(lanes);
    }
    out.sort_by(|a, b| a.from.total_cmp(&b.from));
    out
}

/// Changes a minute and the mean lanes at once (over the time any plays) of a planned window, for the log.
pub fn density(lanes: &[Lane], w: &Window) -> (f64, f64) {
    let beats = f64::from(w.bars) * w.beats_per_bar;
    let minutes = beats / w.bpm.max(40.0);
    let moves: u32 = lanes.iter().map(|l| l.moves).sum();
    let (mut busy, mut sum) = (0, 0);
    for i in 0..(beats * 4.0) as usize {
        let t = i as f64 / 4.0;
        let n = lanes.iter().filter(|l| l.from <= t && t < l.to).count();
        if n > 0 {
            busy += 1;
            sum += n;
        }
    }
    (f64::from(moves) / minutes.max(1e-6), if busy > 0 { sum as f64 / f64::from(busy) } else { 0.0 })
}

/// Bars a ride plans at once: a window's lanes are sent as it begins.
pub const WINDOW_BARS: u32 = 4;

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
            slots,
            moves: 0,
            lanes: 0,
            most: 0,
        }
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
        Window { bars: 8, beats_per_bar: 4.0, bpm: 124.0, stems: true, found, side: -1.0, phrase_end: true, sung: None }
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
    fn a_control_plays_one_lane_a_window_and_the_crowd_is_capped() {
        let w = window();
        let prior = Prior::parse(DEFAULT_PRIOR);
        for seed in 1..200 {
            let lanes = plan(&w, &prior, seed);
            for (i, a) in lanes.iter().enumerate() {
                for b in &lanes[i + 1..] {
                    assert!(a.target != b.target, "{a:?} {b:?}");
                }
            }
            for q in 0..(32 * 4) {
                let t = f64::from(q) / 4.0;
                assert!(lanes.iter().filter(|l| l.from <= t && t < l.to).count() <= prior.lanes_most);
            }
        }
    }

    #[test]
    fn the_move_prior_sets_how_busy_and_what_kinds() {
        let m = super::super::move_prior::MovePrior::parse(super::super::move_prior::DEFAULT);
        let p = Prior::parse(DEFAULT_PRIOR).with_moves(&m);
        assert!((p.moves_per_min - m.actions_per_min).abs() < 1e-9);
        assert_eq!(p.lanes_most, 5);
        assert!(p.lanes_at_once > 1.0 && p.lanes_at_once < 1.5);
        let w = |k: Kind| p.weight[k.index()];
        assert!(w(Kind::FaderCut) > w(Kind::EqRide) && w(Kind::EqRide) > w(Kind::EchoThrow));
        assert!(w(Kind::Scratch) > 0.0 && w(Kind::Chop) > 0.0);
        let total: f64 = KINDS.iter().map(|&k| w(k)).sum();
        assert!(total > 0.0 && total <= 1.0 + 1e-9);
    }

    #[test]
    fn several_moves_play_together_and_the_density_follows_the_prior() {
        let w = window();
        let prior = Prior::parse(DEFAULT_PRIOR);
        let (mut rate, mut at_once) = (0.0, 0.0);
        for seed in 1..101 {
            let (r, a) = density(&plan(&w, &prior, seed), &w);
            rate += r / 100.0;
            at_once += a / 100.0;
        }
        assert!(rate > prior.moves_per_min * 0.3, "{rate} a minute against {}", prior.moves_per_min);
        assert!(at_once >= 1.0 && at_once <= prior.lanes_most as f64, "{at_once} at once");
        let busy = Prior { moves_per_min: 200.0, lanes_most: 5, ..prior.clone() };
        let (_, many) = density(&plan(&w, &busy, 7), &w);
        assert!(many > 1.3, "a busy prior plays {many} at once");
        let calm = Prior { moves_per_min: 4.0, ..prior.clone() };
        assert!(rate < prior.moves_per_min * 2.0, "{rate} a minute against {}", prior.moves_per_min);
        let (r, _) = density(&plan(&w, &calm, 7), &w);
        assert!(r < prior.moves_per_min * 0.5, "{r}");
    }

    #[test]
    fn moves_are_placed_by_phrase_and_voice() {
        let prior = Prior::parse(DEFAULT_PRIOR);
        let w = Window { phrase_end: false, sung: Some(vec![(0.0, 9.5), (20.0, 26.2)]), ..window() };
        for seed in 1..200 {
            for l in plan(&w, &prior, seed) {
                assert!(!matches!(l.kind, Kind::Roll | Kind::DrumMute | Kind::Wash), "a build off the phrase line");
                if l.kind == Kind::EchoThrow {
                    let on = l.points.as_slice().iter().find(|p| p.value > 0.0).map_or(0.0, |p| p.beat) + 1.0;
                    assert!(on == 10.0 || on == 27.0, "a throw at {on}, not on a line's end");
                }
                if l.kind == Kind::VocalAlone {
                    assert!(w.sings(l.to - 4.0, l.to));
                }
            }
        }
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
        let p = Prior::parse("moves_per_min=120\nweight.chop=3\npair.drum_mute.filter_rise=4\nbad\nchop_div.8=2");
        assert_eq!(p.moves_per_min, 120.0);
        assert_eq!(p.weight[Kind::Chop.index()], 3.0);
        assert_eq!(p.pair[Kind::FilterRise.index()][Kind::DrumMute.index()], 4.0);
        assert_eq!(p.chop_div[2], 2.0);
    }
}
