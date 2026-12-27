//! Flow performing inside a song: on each phrase line of the song playing alone it weighs a few in-song moves
//! (live edits on the song's own grid, stem moments) against doing nothing, which is the default. Each move's
//! chance is learned from how it went, starting from the genre priors in odj/flow-research/in-song.md.

use std::sync::Mutex;

use super::compose::{Layer, Move};
use super::{Aura, PhraseKind, capture, fx};
use sugar_analysis::Key;

/// The in-song move families Flow may play, besides doing nothing and a remix moment (see [`super::remix`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// Loop the last 8 bars of an intro, build or break once more.
    Extend,
    /// Play a chorus or drop again from its start.
    Repeat,
    /// Jump past a later verse to the next chorus or drop.
    Skip,
    /// Pull the first drop up and play it again (a rewind, wheel-up, reload).
    Rewind,
    /// Drums and bass out for 4 bars, the bass back on the one.
    Breakdown,
    /// All but the voice out on a chorus's first 4 bars, for the room to sing.
    Singalong,
    /// Only the drums for 4 bars, the rest back on the one.
    Solo,
    /// Layer families, played as a remix moment of only that kind (see [`Family::wants`]): a filter ridden
    /// through a build or break, a riser or loop shrink into a drop, an echo or wash thrown on a phrase end, a
    /// tease of another song, a tempo or key lift, a scratch over a break, an echo or stutter on a sung line.
    Ride,
    Riser,
    Accent,
    Tease,
    Lift,
    Scratch,
    VocalEcho,
    /// Combos, one idea over one phrase: a riser, filter build and loop shrink ending on the drop; a breakdown
    /// with an echo thrown on its last beat; a build with drums and bass out, back on the drop's one.
    BuildArc,
    BreakArc,
    DropArc,
}

pub const FAMILIES: [Family; 17] = [
    Family::BuildArc,
    Family::BreakArc,
    Family::DropArc,
    Family::Extend,
    Family::Repeat,
    Family::Skip,
    Family::Rewind,
    Family::Breakdown,
    Family::Singalong,
    Family::Solo,
    Family::Ride,
    Family::Riser,
    Family::Accent,
    Family::Tease,
    Family::Lift,
    Family::Scratch,
    Family::VocalEcho,
];

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Self::Extend => "extend",
            Self::Repeat => "repeat",
            Self::Skip => "skip",
            Self::Rewind => "rewind",
            Self::Breakdown => "breakdown",
            Self::Singalong => "singalong",
            Self::Solo => "solo",
            Self::Ride => "ride",
            Self::Riser => "riser",
            Self::Accent => "accent",
            Self::Tease => "tease",
            Self::Lift => "lift",
            Self::Scratch => "scratch",
            Self::VocalEcho => "vocal_echo",
            Self::BuildArc => "build_arc",
            Self::BreakArc => "break_arc",
            Self::DropArc => "drop_arc",
        }
    }

    /// A stem moment, or a combo with one: some stems out for its bars.
    pub fn stems(self) -> bool {
        matches!(self, Self::Breakdown | Self::Singalong | Self::Solo | Self::BreakArc | Self::DropArc)
    }

    /// A combo: layers and maybe a stem moment serving one arc, chosen and judged as one move.
    pub fn combo(self) -> bool {
        matches!(self, Self::BuildArc | Self::BreakArc | Self::DropArc)
    }

    /// Needs a steady beat grid; a filter ride and an echo or wash accent play by time and stay safe without.
    pub fn timed(self) -> bool {
        !matches!(self, Self::Ride | Self::Accent)
    }

    /// Ends on the next drop's downbeat, its length the bars to it.
    pub fn to_drop(self) -> bool {
        matches!(self, Self::Riser | Self::BuildArc | Self::DropArc)
    }

    /// The stems kept in a stem moment (0 drums, 1 bass, 2 other, 3 vocals).
    pub fn kept(self) -> &'static [usize] {
        match self {
            Self::Singalong => &[3],
            Self::Solo => &[0],
            _ => &[2, 3],
        }
    }

    /// For a layer family, the layers a remix moment of it may hold.
    pub fn wants(self) -> Option<fn(&Layer) -> bool> {
        fn fx(l: &Layer, f: &[fx::Family]) -> bool {
            matches!(l.mv, Move::Fx(m) if f.contains(&m.info().family))
        }
        let w: fn(&Layer) -> bool = match self {
            Self::Ride => |l| fx(l, &[fx::Family::Swirl]),
            Self::Riser => {
                |l| fx(l, &[fx::Family::Noise, fx::Family::Pitch, fx::Family::Stutter]) || matches!(l.mv, Move::Loop(_))
            }
            Self::Accent => |l| fx(l, &[fx::Family::Delay, fx::Family::Wash]) && !l.words,
            Self::Tease => |l| matches!(l.mv, Move::Sample { how: capture::Use::Tease | capture::Use::Callback, .. }),
            Self::Lift => |l| matches!(l.mv, Move::Bend { .. }),
            Self::Scratch => |l| matches!(l.mv, Move::Act(_, super::Act::Scratch(_))),
            Self::VocalEcho => |l| fx(l, &[fx::Family::Delay, fx::Family::Stutter]) && l.words,
            Self::BuildArc | Self::DropArc => |l| {
                fx(l, &[fx::Family::Noise, fx::Family::Pitch, fx::Family::Stutter, fx::Family::Swirl])
                    || matches!(l.mv, Move::Loop(_))
            },
            Self::BreakArc => |l| fx(l, &[fx::Family::Delay, fx::Family::Wash]) && !l.words,
            _ => return None,
        };
        Some(w)
    }

    fn index(self) -> usize {
        FAMILIES.iter().position(|f| *f == self).unwrap_or(0)
    }

    /// Layers a moment of this family may stack: one, a combo's stem part with it being one idea.
    pub fn most(self, genre: Option<&str>) -> usize {
        super::remix::most_layers(genre)
    }

    /// A jump on the song's own deck, rather than a stem moment.
    pub fn edits(self) -> bool {
        matches!(self, Self::Extend | Self::Repeat | Self::Skip | Self::Rewind)
    }
}

/// The remix moment's features (see [`super::remix::features`]) then the voice in the bar, stems, and how well
/// an edit's landing matches what it leaves (0 for none).
pub const NX: usize = super::remix::NF + 5;
const NAMES: [&str; NX] = [
    "bias",
    "peak_section",
    "edge_section",
    "energy",
    "room",
    "since_move",
    "since_touch",
    "mix_near",
    "vocal",
    "stems",
    "seam",
    "critic",
    "key_fit",
];
/// Shared starting weights: rare (the bias), never near a mix or under the listener's hands, a bad seam costs.
const PRIOR: [f32; NX] = [-8.0, 0.8, -0.3, 0.4, 0.8, 1.6, 0.6, -4.0, 0.0, 0.0, -3.0, 1.5, 1.0];
const RATE: f32 = 0.1;

/// The genre's log-odds for each family over the shared prior (in-song.md's per-genre table).
pub fn genre_odds(genre: Option<&str>, f: Family) -> f32 {
    let g = genre.unwrap_or_default().to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| g.contains(w));
    let greek = has(&["greek", "laiko", "skylad", "entechno", "ellinik"]);
    let sound = has(&["dancehall", "reggae", "jungle", "drum", "garage", "grime", "dubstep"]);
    let open = has(&["hip", "rap", "open", "r&b", "edm", "big room", "trap"]);
    let hypnotic = has(&["techno", "minimal", "deep", "melodic", "ambient", "trance"]);
    let piano = has(&["amapiano", "afro"]);
    let pop = has(&["pop", "ballad"]);
    match f {
        Family::Extend if hypnotic || piano => 1.0,
        Family::Extend => 0.0,
        Family::Repeat | Family::Skip if open => 1.2,
        Family::Repeat | Family::Skip if hypnotic => -2.0,
        Family::Repeat | Family::Skip => 0.0,
        Family::Rewind if sound => 2.5,
        // Greek songs start low: one laiko song went extend, rewind, repeat, extend. The learner raises it if
        // rewinds there are kept.
        Family::Rewind if greek => -2.0,
        Family::Rewind if open => 1.5,
        Family::Rewind => -3.0,
        Family::Breakdown if open || piano => 1.0,
        Family::Breakdown if greek || pop => -1.5,
        Family::Breakdown => 0.0,
        Family::Singalong if greek => 2.5,
        Family::Singalong if pop || open => 1.0,
        Family::Singalong => -2.5,
        Family::Solo if open || piano || sound => 0.5,
        Family::Solo => -1.0,
        Family::Ride if hypnotic || piano => 1.5,
        Family::Ride if greek || pop => -1.0,
        Family::Ride => 0.5,
        Family::Riser if open => 1.0,
        Family::Riser if greek || pop || hypnotic => -1.5,
        Family::Riser => 0.0,
        Family::Accent if greek || pop => -1.0,
        Family::Accent => 0.5,
        Family::Tease if open => 1.0,
        Family::Tease => -1.0,
        Family::Lift if greek || pop => 0.0,
        Family::Lift => -1.5,
        Family::Scratch if open => 1.5,
        Family::Scratch if sound => 0.0,
        Family::Scratch => -3.0,
        Family::VocalEcho if open || sound => 1.0,
        Family::VocalEcho if greek || pop => -0.5,
        Family::VocalEcho => 0.0,
        Family::BuildArc | Family::DropArc | Family::BreakArc if greek || pop => -1.5,
        Family::BuildArc | Family::DropArc if open || sound => 0.8,
        Family::BreakArc if open || piano => 0.5,
        Family::BuildArc if hypnotic => 0.0,
        Family::BuildArc | Family::DropArc | Family::BreakArc => -0.7,
    }
}

/// A live edit: at `at` (a downbeat, seconds) the song carries on from `to` (a downbeat), `bars` longer (less
/// when negative) than as released; `seam` is how far the energy into the landing differs from the energy left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edit {
    pub at: f64,
    pub to: f64,
    pub bars: i64,
    pub seam: f32,
}

/// Bars an edit keeps clear of the planned mix-out, so the plan's window and its lead-in are never touched.
pub const MIX_CLEAR: f64 = 32.0;

/// Seconds an edit makes the song play longer (less when negative) before its mix-out, as the plan's side
/// would shift its clock; the mix-out stays the same place in the song.
pub fn length_change(e: &Edit) -> f64 {
    e.at - e.to
}

/// Whether Flow may perform on a song at all: a real, steady grid, not a placeholder.
pub fn steady(a: &Aura) -> bool {
    a.grid && a.confidence >= 0.6
}

/// The phrases' starts as whole bars on the grid, with their kinds; a phrase off the grid is left out, so every
/// jump lands bar on bar.
fn lines(a: &Aura, downs: &[f64]) -> Vec<(i64, PhraseKind)> {
    a.phrases
        .iter()
        .filter_map(|p| {
            let x = super::bar_index(downs, p.start.max(a.first), a.bar);
            ((x - x.round()).abs() < 0.15).then_some((x.round() as i64, p.kind))
        })
        .collect()
}

fn peak(k: PhraseKind) -> bool {
    matches!(k, PhraseKind::Chorus | PhraseKind::Drop)
}

/// The edit `f` would make at the downbeat `at`, if the song's phrases allow one there: both ends on whole bars
/// of the grid, 8 bars clear of the planned mix-out `out_at` (seconds) and of the song's end, so the set's plan
/// still holds.
pub fn edit(f: Family, a: &Aura, downs: &[f64], at: f64, out_at: Option<f64>) -> Option<Edit> {
    let l = lines(a, downs);
    let x = super::bar_index(downs, at, a.bar).round() as i64;
    let here = l.iter().rposition(|p| p.0 <= x)?;
    let starts = l[here].0 == x;
    let prev = here.checked_sub(1).map(|i| l[i]);
    let first_peak = l.iter().position(|p| peak(p.1));
    let to = match f {
        Family::Extend if matches!(l[here].1, PhraseKind::Intro | PhraseKind::Breakdown | PhraseKind::Build) => {
            Some(x - 8).filter(|t| *t >= l[here].0 && !starts)
        }
        Family::Repeat if starts => {
            prev.filter(|p| peak(p.1) && (4..=16).contains(&(x - p.0)) && (x - p.0) % 4 == 0).map(|p| p.0)
        }
        Family::Rewind if starts && first_peak.is_some_and(|i| i + 1 == here) => prev.map(|p| p.0),
        Family::Skip if starts && l[here].1 == PhraseKind::Verse && first_peak.is_some_and(|i| i < here) => {
            l[here..].iter().find(|p| peak(p.1)).map(|p| p.0)
        }
        _ => None,
    }?;
    let secs = |b: i64| super::bar_time(downs, b as f64, a.bar);
    let clear = out_at.map_or(a.length - 8.0 * a.bar, |o| o.min(a.length - 8.0 * a.bar) - MIX_CLEAR * a.bar);
    if to == x || secs(to) < a.first || secs(x) > clear || secs(to) > clear {
        return None;
    }
    let energy = |b: i64| a.bars.get((b - 1).max(0) as usize).map_or(0.5, |b| b.energy);
    Some(Edit { at: secs(x), to: secs(to), bars: x - to, seam: (energy(x) - energy(to)).abs() })
}

/// Whether a stem or layer moment fits the phrase starting at `at`: a breakdown or a drums-only bridge in a full
/// groove, a sing-along on a sung chorus (these need stems); a ride in a build, break or verse, a riser with a
/// drop 4 to 8 bars on, a scratch over a break, a vocal echo or lift where singing is.
pub fn fits(f: Family, a: &Aura, at: f64) -> bool {
    use PhraseKind::*;
    let kind = a.phrases.iter().rev().find(|p| p.start <= at + a.bar * 0.25).map(|p| p.kind);
    let bar = a.bars.get(((at - a.first) / a.bar).max(0.0) as usize);
    let (energy, vocal) = bar.map_or((0.0, 0.0), |b| (b.energy, b.vocal));
    let is = |k: &[PhraseKind]| kind.is_some_and(|x| k.contains(&x));
    let drop_in = a.phrases.iter().find(|p| p.start > at + a.bar * 0.5).filter(|p| peak(p.kind));
    let soon = drop_in.is_some_and(|p| (4.0..=8.5).contains(&((p.start - at) / a.bar)));
    match f {
        Family::Breakdown | Family::Solo => a.stems && is(&[Chorus, Drop, Verse]) && energy > 0.5,
        Family::Singalong => a.stems && is(&[Chorus]) && vocal > 0.5,
        Family::Ride => is(&[Build, Breakdown, Verse, Intro]),
        Family::Riser => soon && drop_in.is_some(),
        Family::Accent => !is(&[Intro]),
        Family::Tease => is(&[Breakdown, Outro, Chorus]),
        Family::Lift => is(&[Chorus]) && vocal > 0.3,
        Family::Scratch => is(&[Breakdown, Intro, Build]) || energy < 0.4,
        Family::VocalEcho => vocal > 0.5,
        Family::BuildArc => soon && drop_in.is_some(),
        Family::DropArc => a.stems && soon && drop_in.is_some() && energy > 0.3,
        Family::BreakArc => a.stems && is(&[Chorus, Drop, Verse]) && energy > 0.5,
        _ => false,
    }
}

/// The moment's features for `f`, from the remix moment's `base`; `critic` is the critic's say on the moment
/// over it played straight, 0 when it has none; `key_fit` how well a lift's key sits (see [`lift_fit`]).
pub fn features(base: &[f32; super::remix::NF], a: &Aura, at: f64, seam: f32, critic: f32, key_fit: f32) -> [f32; NX] {
    let mut x = [0.0; NX];
    x[..super::remix::NF].copy_from_slice(base);
    let bar = a.bars.get(((at - a.first) / a.bar).max(0.0) as usize);
    x[super::remix::NF] = bar.map_or(0.0, |b| b.vocal);
    x[super::remix::NF + 1] = f32::from(u8::from(a.stems));
    x[super::remix::NF + 2] = seam;
    x[super::remix::NF + 3] = critic;
    x[super::remix::NF + 4] = key_fit;
    x
}

/// A move under way on deck `deck` (its song's `load`): the edit if it is one, the phrase line it starts on and
/// where it ends (seconds of the song), whether it has begun and the song's position last tick.
#[derive(Clone, Copy, Debug)]
pub struct Run {
    pub deck: usize,
    pub load: u64,
    pub family: Family,
    pub edit: Option<Edit>,
    pub at: f64,
    pub ends: f64,
    pub begun: bool,
    pub last: f64,
    pub x: [f32; NX],
    /// When a rewind's spinback began.
    pub spun: Option<std::time::Instant>,
    /// The stem part of a combo, judged with its layers rather than on its own.
    pub part: bool,
    /// A combo's layer program, made before any of it plays and started with its stem part.
    pub combo: Option<super::Plan>,
}

/// Layers safe on an unsteady grid: filter, echo and wash, which play by time, not the beat.
pub fn calm(l: &Layer) -> bool {
    matches!(l.mv, Move::Fx(m) if matches!(m.info().family, fx::Family::Swirl | fx::Family::Delay | fx::Family::Wash))
}

/// Seconds a rewind spins back before the drop plays again.
pub const SPIN: f32 = 0.6;

/// Index of the critic's say in a move's features.
pub const CRITIC: usize = super::remix::NF + 3;

/// The key `k` lifted `shift` semitones.
pub fn lifted(k: Key, shift: i8) -> Key {
    Key { tonic: (i16::from(k.tonic) + i16::from(shift)).rem_euclid(12) as u8, minor: k.minor }
}

/// How well a lift of the song in `key` by `shift` semitones sits: 1 when the lifted key still mixes (Camelot)
/// with the next song's, 0.5 when either key is unknown, 0 when it clashes.
pub fn lift_key(key: Option<Key>, next: Option<Key>, shift: i8) -> f32 {
    match (key, next) {
        (Some(k), Some(n)) => f32::from(u8::from(lifted(k, shift).mixes(n))),
        _ => 0.5,
    }
}

/// The best of the lifts a DJ plays (up 1 or 2 semitones), as [`lift_key`].
pub fn lift_fit(key: Option<Key>, next: Option<Key>) -> f32 {
    lift_key(key, next, 1).max(lift_key(key, next, 2))
}

/// Bars from the downbeat `at` to the next drop or chorus, when a riser of 4 to 8 bars ends on its downbeat.
pub fn riser_bars(a: &Aura, downs: &[f64], at: f64) -> Option<f64> {
    let drop = a.phrases.iter().find(|p| p.start > at + a.bar * 0.5 && peak(p.kind))?;
    let n = super::bar_index(downs, drop.start, a.bar) - super::bar_index(downs, at, a.bar);
    ((n - n.round()).abs() < 0.15 && (4.0..=8.0).contains(&n.round())).then_some(n.round())
}

/// Places the program's timed layers to end on its window's last beat, the drop's downbeat.
pub fn end_on_drop(p: &mut super::Plan) {
    let beats = p.bars * 4.0;
    for l in p.layers.iter_mut().flatten() {
        match &mut l.mv {
            Move::Fx(m) => m.at = (beats - m.beats).max(0.0) / 4.0,
            Move::Loop(m) => m.at = (beats - m.beats).max(0.0) / 4.0,
            Move::Pattern(q) => q.at = (beats - q.rhythm.beats()).max(0.0) / 4.0,
            _ => {}
        }
    }
}

/// Bars a stem moment holds: a sing-along the chorus's first 4 or 8 (as long as it runs), the others 4.
pub fn moment_bars(f: Family, a: &Aura, at: f64) -> f64 {
    if f != Family::Singalong {
        return 4.0;
    }
    let end = a.phrases.iter().find(|p| p.start > at + a.bar * 0.5).map_or(a.length, |p| p.start);
    if (end - at) / a.bar >= 7.5 { 8.0 } else { 4.0 }
}

/// The one critic worker: asks run one at a time, and an ask past its deadline or with a newer one queued
/// behind it is dropped unheard.
type Ask = (u64, std::time::Instant, Box<dyn FnOnce() -> Option<f32> + Send>, std::sync::mpsc::Sender<Option<f32>>);

static LATEST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Queues `job` for the critic worker, to be heard by `deadline`; its say comes back on the returned channel.
pub fn ask(
    deadline: std::time::Instant,
    job: Box<dyn FnOnce() -> Option<f32> + Send>,
) -> Option<std::sync::mpsc::Receiver<Option<f32>>> {
    use std::sync::atomic::Ordering;
    static WORKER: std::sync::OnceLock<Option<Mutex<std::sync::mpsc::Sender<Ask>>>> = std::sync::OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Ask>();
        let spawned = std::thread::Builder::new().name("flow perform critic".into()).spawn(move || {
            djsugar_engine::background::lower_priority();
            for (id, by, job, reply) in rx {
                if id == LATEST.load(Ordering::Relaxed) && std::time::Instant::now() < by {
                    let _ = reply.send(job());
                }
            }
        });
        spawned.ok().map(|_| Mutex::new(tx))
    });
    let id = LATEST.fetch_add(1, Ordering::Relaxed) + 1;
    let (reply, said) = std::sync::mpsc::channel();
    worker.as_ref()?.lock().ok()?.send((id, deadline, job, reply)).ok()?;
    Some(said)
}

/// A drawn move waiting for the critic's say from its worker, to be started if heard by its phrase line.
#[derive(Debug)]
pub struct Wait {
    pub run: Run,
    pub said: std::sync::mpsc::Receiver<Option<f32>>,
}

#[derive(Clone, Debug)]
struct Learner {
    w: [[f32; NX]; FAMILIES.len()],
    pending: Option<(Family, [f32; NX], f32)>,
}

fn learner() -> &'static Mutex<Learner> {
    static L: std::sync::OnceLock<Mutex<Learner>> = std::sync::OnceLock::new();
    L.get_or_init(|| {
        let mut w = [PRIOR; FAMILIES.len()];
        let text = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("flow_perform.tsv")).ok());
        for line in text.iter().flat_map(|t| t.lines()) {
            let mut f = line.split('\t');
            let (Some(fam), Some(name), Some(v)) = (f.next(), f.next(), f.next().and_then(|v| v.parse().ok())) else {
                continue;
            };
            let fam = FAMILIES.iter().position(|m| m.name() == fam);
            if let (Some(i), Some(k)) = (fam, NAMES.iter().position(|m| *m == name)) {
                w[i][k] = v;
            }
        }
        Mutex::new(Learner { w, pending: None })
    })
}

fn chance(w: &[f32; NX], x: &[f32; NX], odds: f32) -> f32 {
    let z: f32 = odds + w.iter().zip(x).map(|(w, x)| w * x).sum::<f32>();
    1.0 / (1.0 + (-z).exp())
}

/// Seconds a remix moment waits after the last one ended (or its song began): as rare as loops and edits are in
/// real mixes (the move prior's rate); none while the ride prior keeps solo songs untouched (no rate).
pub fn moment_gap() -> f64 {
    if super::ride::Prior::solo_on() { 60.0 / super::move_prior::get().loops_per_min } else { f64::INFINITY }
}

/// Whether a moment may be offered `since` seconds after the last one ended or its song began.
pub fn may_move(since: f64) -> bool {
    since >= moment_gap()
}

/// Picks a move among `offered` (each with its features), or none: one draw against the moves' learned
/// chances, so doing nothing keeps whatever chance they leave, and it explores with no timetable.
pub fn choose(offered: &[(Family, [f32; NX])], genre: Option<&str>, seed: &mut u64) -> Option<Family> {
    let Ok(mut l) = learner().lock() else { return None };
    if l.pending.is_some() {
        return None;
    }
    let u = super::next(seed);
    let mut sum = 0.0;
    for (f, x) in offered {
        let odds = genre_odds(genre, *f);
        sum += chance(&l.w[f.index()], x, odds);
        if u < sum {
            l.pending = Some((*f, *x, odds));
            return Some(*f);
        }
    }
    None
}

/// The drawn move's features as finally heard (with the critic's say), so the judging learns from them.
pub fn heard(x: &[f32; NX]) {
    if let Ok(mut l) = learner().lock()
        && let Some(p) = l.pending.as_mut()
    {
        p.1 = *x;
    }
}

/// Forgets the move drawn, unjudged: its program could not be made.
pub fn forget() {
    if let Ok(mut l) = learner().lock() {
        l.pending = None;
    }
}

/// How the move went: played out, or called off by the listener's hands, a seek or a mix.
pub fn judge(good: bool) {
    let Ok(mut l) = learner().lock() else { return };
    let Some((f, x, odds)) = l.pending.take() else { return };
    let i = f.index();
    let err = f32::from(u8::from(good)) - chance(&l.w[i], &x, odds);
    for (w, x) in l.w[i].iter_mut().zip(&x) {
        *w += RATE * err * x;
    }
    let mut text = String::new();
    for (f, w) in FAMILIES.iter().zip(&l.w) {
        for (n, v) in NAMES.iter().zip(w) {
            text.push_str(&format!("{}\t{n}\t{v}\n", f.name()));
        }
    }
    if let Some(d) = crate::store::dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("flow_perform.tsv"), text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::{Bar, Edge, Phrase};

    fn song(kinds: &[(f64, PhraseKind)]) -> (Aura, Vec<f64>) {
        let bar = 2.0;
        let a = Aura {
            bpm: 120.0,
            grid: true,
            confidence: 1.0,
            key: None,
            bar,
            meter: 4,
            first: 0.0,
            length: 128.0 * bar,
            bars: vec![Bar { energy: 0.7, bass: 0.5, bright: 0.5, vocal: 0.8 }; 128],
            phrases: kinds.iter().map(|&(b, kind)| Phrase { start: b * bar, kind, energy: 5 }).collect(),
            lufs: None,
            intro: Edge::Ambient,
            outro: Edge::Ambient,
            genre: None,
            stems: true,
        };
        (a, (0..=128).map(|i| f64::from(i) * bar).collect())
    }

    #[test]
    fn edits_land_on_phrase_lines_and_keep_clear_of_the_mix_out() {
        use PhraseKind::*;
        let (a, downs) =
            song(&[(0.0, Intro), (16.0, Verse), (32.0, Chorus), (48.0, Verse), (64.0, Chorus), (80.0, Outro)]);
        let r = edit(Family::Repeat, &a, &downs, 96.0, None).expect("a chorus again");
        assert_eq!((r.to, r.bars), (64.0, 16));
        let s = edit(Family::Skip, &a, &downs, 96.0, None).expect("past the second verse");
        assert_eq!((s.to, s.bars), (128.0, -16));
        assert!(edit(Family::Skip, &a, &downs, 96.0, Some(130.0)).is_none());
        assert!(edit(Family::Repeat, &a, &downs, 96.0, Some(96.0 + 30.0 * 2.0)).is_none());
        assert!(edit(Family::Repeat, &a, &downs, 96.0, Some(96.0 + 34.0 * 2.0)).is_some());
        assert_eq!(length_change(&r), 32.0);
        assert!(steady(&a) && !steady(&Aura { confidence: 0.0, ..a.clone() }));
        assert!(edit(Family::Skip, &a, &downs, 32.0, None).is_none());
        let e = edit(Family::Extend, &a, &downs, 24.0, None).expect("the intro once more");
        assert_eq!((e.to, e.bars), (8.0, 8));
        assert!(edit(Family::Rewind, &a, &downs, 96.0, None).is_some());
        assert!(edit(Family::Rewind, &a, &downs, 160.0, None).is_none());
        assert!(edit(Family::Repeat, &a, &downs, 98.0, None).is_none());
    }

    #[test]
    fn combos_are_one_idea_and_bad_grids_play_only_by_time() {
        use PhraseKind::*;
        let (a, downs) = song(&[(0.0, Intro), (16.0, Chorus), (32.0, Build), (38.0, Drop)]);
        for f in FAMILIES.into_iter().filter(|f| f.combo()) {
            assert!(f.wants().is_some() && f.most(None) == 1, "{}", f.name());
        }
        assert!(Family::BreakArc.stems() && Family::DropArc.stems() && !Family::BuildArc.stems());
        assert!(fits(Family::BreakArc, &a, 32.0));
        assert!(fits(Family::BuildArc, &a, 32.0 * 2.0) && riser_bars(&a, &downs, 64.0) == Some(6.0));
        assert!(!fits(Family::BuildArc, &a, 0.0));
        let calm: Vec<_> = FAMILIES.into_iter().filter(|f| !f.timed()).collect();
        assert_eq!(calm, vec![Family::Ride, Family::Accent]);
        let shaky = Aura { confidence: 0.4, ..a.clone() };
        assert!(!steady(&shaky) && !steady(&Aura { grid: false, ..a }));
    }

    #[test]
    fn moves_are_rare_and_follow_the_genre() {
        let x = [1.0, 1.0, 0.0, 0.8, 0.8, 1.5, 1.5, 0.0, 0.8, 1.0, 0.0, 0.0, 0.0];
        let p = chance(&PRIOR, &x, 0.0);
        assert!(p > 0.001 && p < 0.1, "{p}");
        let near = [1.0, 1.0, 0.0, 0.8, 0.8, 1.5, 1.5, 1.0, 0.8, 1.0, 0.0, 0.0, 0.0];
        assert!(chance(&PRIOR, &near, 0.0) < p / 20.0);
        assert!(genre_odds(Some("Dancehall"), Family::Rewind) > genre_odds(Some("Techno"), Family::Rewind));
        assert!(genre_odds(Some("Greek laiko"), Family::Singalong) > genre_odds(Some("Techno"), Family::Singalong));
        let (a, _) = song(&[(0.0, PhraseKind::Chorus)]);
        assert!(fits(Family::Singalong, &a, 0.0) && !fits(Family::Extend, &a, 0.0));
        assert_eq!(moment_bars(Family::Singalong, &a, 0.0), 8.0);
        assert_eq!(moment_bars(Family::Breakdown, &a, 0.0), 4.0);
        assert!(genre_odds(Some("Hip Hop"), Family::Scratch) > genre_odds(Some("Greek"), Family::Scratch));
        let (am, cm) = (Key { tonic: 9, minor: true }, Key { tonic: 0, minor: false });
        assert_eq!(lift_key(Some(cm), Some(cm), 0), 1.0);
        assert_eq!(lift_key(Some(am), Some(am), 1), 0.0);
        assert_eq!(lift_key(Some(am), Some(Key { tonic: 4, minor: true }), 2), 1.0);
        assert_eq!(lift_key(None, Some(am), 1), 0.5);
        use PhraseKind::*;
        let (s, downs) = song(&[(0.0, Intro), (16.0, Build), (22.0, Drop)]);
        assert_eq!(riser_bars(&s, &downs, 32.0), Some(6.0));
        assert_eq!(riser_bars(&s, &downs, 40.0), None);
        assert!(FAMILIES.iter().filter(|f| f.combo()).all(|f| f.wants().is_some()));
        assert!(!Family::Ride.timed() && Family::DropArc.timed() && Family::DropArc.to_drop());
        assert!(FAMILIES.iter().all(|f| f.edits() || f.stems() || f.wants().is_some()));
    }

    #[test]
    fn a_song_gets_few_moves_and_greek_rewinds_start_low() {
        let gap = moment_gap();
        assert!(gap > 120.0 && !may_move(0.0) && !may_move(1e9), "solo songs play untouched: {gap}");
        assert!(genre_odds(Some("Greek laiko"), Family::Rewind) < 0.0);
    }
}
