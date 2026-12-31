//! Auto-mix: every part of the song (a channel, or a track of recorded sound) heard by itself, then its level, its
//! place between the sides and the room the others leave it worked out from what it is and what plays with it.
//! Faders, pans and effects of the mixer are all it touches, so every move can be seen, turned and undone.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use djsugar_studio as studio;
use djsugar_studio::fx::{EffectKind, Group, eq_curve};
use djsugar_studio::instrument::Kind as Inst;
use djsugar_studio::instrument::presets::{Family, PRESETS};
use djsugar_studio::param::{ParamId, STRIP_GAIN, STRIP_MUTE, STRIP_PAN, STRIP_TRIM, Slot};

use super::knobs::{CHANNEL_PAN, CHANNEL_VOLUME};
use super::render::{self, TICK, What};
use super::{Clip, Ear, Insert, Kind, NOWHERE, Project, SLOTS, STEP, Sound as Voice, browse};

mod heard;

use heard::{BANDS, Bands, Listener, Sound, db, power};

/// What a part does in a song: how loud it stands, where, and who makes room for whom follow from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Voice,
    Lead,
    Kick,
    Snare,
    Bass,
    Drums,
    Chords,
    Pad,
    Perc,
    Hat,
    Effect,
}

impl Role {
    /// The first keep their room, the later ones make it.
    pub const ALL: [Role; 11] = [
        Role::Voice,
        Role::Lead,
        Role::Kick,
        Role::Snare,
        Role::Bass,
        Role::Drums,
        Role::Chords,
        Role::Pad,
        Role::Perc,
        Role::Hat,
        Role::Effect,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Role::Voice => "Voice",
            Role::Lead => "Lead",
            Role::Kick => "Kick",
            Role::Snare => "Snare",
            Role::Bass => "Bass",
            Role::Drums => "Drums",
            Role::Chords => "Chords",
            Role::Pad => "Pad",
            Role::Perc => "Percussion",
            Role::Hat => "Hats",
            Role::Effect => "Effect",
        }
    }

    /// How loud it stands beside a voice, in LU, each heard alone.
    fn level(self) -> f32 {
        match self {
            Role::Voice => 0.0,
            Role::Lead | Role::Drums => -2.0,
            Role::Kick | Role::Snare => -3.0,
            Role::Bass => -4.0,
            Role::Chords => -7.0,
            Role::Pad | Role::Perc => -10.0,
            Role::Effect => -11.0,
            Role::Hat => -12.0,
        }
    }

    /// How far to a side it can stand; what carries the song stays in the middle.
    fn spread(self) -> f32 {
        match self {
            Role::Perc | Role::Effect => 0.4,
            Role::Chords | Role::Pad => 0.3,
            Role::Hat => 0.25,
            _ => 0.0,
        }
    }

    /// Whether the low end is its own.
    fn low(self) -> bool {
        matches!(self, Role::Kick | Role::Bass | Role::Drums)
    }
}

/// Where a part is in the project: a channel by its id, or a track of the playlist with its audio clips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Channel(u16),
    Track(usize),
}

/// A part of the song as it was heard.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub from: From,
    pub name: String,
    pub role: Role,
    sound: Sound,
    plays: Option<Plays>,
    /// Why its level is left as it is, when it is; and whether its pan is, as something else turns it.
    pub held: Option<&'static str>,
    steered: bool,
    /// It was given a side already, which is kept; and how its pans stand, as heard and by now.
    placed: bool,
    pans: (f32, f32),
    /// Its strip has an equalizer, or something it ducks under, already: that is somebody's work and stays.
    shaped: bool,
    ducks: bool,
    /// How many effects there is still a slot for; none where the strip's are switched off.
    slots: usize,
    /// The gain from its sound to the master's entry, by its faders and trims.
    gain: f32,
    /// How its own faders stood.
    stood: Faders,
    /// How many dB they were moved since.
    since: f32,
    /// How many dB it can go up at most before an effect on its way is driven harder.
    driven: Option<f32>,
    /// The effect is further on, after all its own faders.
    beyond: bool,
}

const PAST: &str = "Heard before its fader";
const AUTOMATED: &str = "Its level is automated";
const FOLLOWS: &str = "Its level follows another sound";
const MUTED: &str = "Not heard";

/// How far the listening is, in thousandths, and whether to stop it.
#[derive(Debug, Default)]
pub struct Watch {
    pub done: AtomicU32,
    pub stop: AtomicBool,
}

/// A bell that makes room: where, how many dB, and the part it is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    pub freq: f32,
    pub gain: f32,
    pub to: usize,
}

/// What auto-mix does to one part.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Move {
    /// Decibels on its fader, and whether they were worked out: none may be just right.
    pub level: f32,
    set: bool,
    /// Its new place, -1 to 1.
    pub pan: Option<f32>,
    /// Everything under this many Hz taken out.
    pub low_cut: Option<f32>,
    pub cuts: Vec<Cut>,
    /// The part it dips under while that one hits.
    pub duck: Option<usize>,
}

impl Move {
    fn makes_room(&self) -> bool {
        self.low_cut.is_some() || !self.cuts.is_empty() || self.duck.is_some()
    }

    pub fn is_nothing(&self) -> bool {
        self.level.abs() < LEAST && self.pan.is_none() && !self.makes_room()
    }
}

/// Which of its three jobs auto-mix does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Jobs {
    pub levels: bool,
    pub pan: bool,
    pub room: bool,
}

/// About how many dB apart the sides are with a pan all the way over; [`place`] takes that for all of it.
const PAN_DB: f32 = 12.0;
/// Decibels nobody hears: less than this is not moved.
const LEAST: f32 = 0.3;
/// The most a fader is moved up or down.
const MOST: (f32, f32) = (-24.0, 18.0);
/// What the mix's peaks are kept under before the master, in dB.
const HEADROOM: f32 = -6.0;
const CLIPS: f32 = -1.0;
/// How far the whole mix goes down for one fader, in dB.
const LOWER: f32 = 12.0;
/// At least this much sound is heard of a song shorter than it, and of a longer one no more than so many stretches.
const SHORT_SECS: f64 = 8.0;
const STRETCHES: usize = 12;
/// Bars in a stretch.
const BARS: u32 = 4;
/// How much a part covers another before it is asked for room, in dB, and the most it gives.
const COVERS: f32 = 2.5;
const GIVES: (f32, f32) = (1.5, 5.0);
const CUT_Q: f32 = 1.4;
/// How far a bass dips under the kick, in dB, and how long it takes to come back, in ms.
const DUCK: f32 = 4.0;
const DUCK_BACK: f32 = 120.0;
/// How far under the kick's hardest hit it still dips, in dB.
const DUCK_FROM: f32 = -24.0;

/// What plays in the song, muted parts left out.
fn sources(p: &Project, clips: &[Clip]) -> Vec<From> {
    let channels = p.channels.iter().zip(p.engine_ids().0);
    let mut out: Vec<From> = channels
        .filter(|(c, _)| !c.mute && reach(p, c.strip) > 0.0)
        .filter(|(c, id)| rides_to(p, knob_of(p, *id), c.volume) > 0.01)
        .map(|(_, id)| From::Channel(id))
        .collect();
    let mut tracks: Vec<usize> = clips.iter().filter(|c| matches!(c.kind, Kind::Audio(_))).map(|c| c.track).collect();
    tracks.sort_unstable();
    tracks.dedup();
    out.extend(tracks.into_iter().filter(|&t| reach(p, p.track(t).strip) > 0.0).map(From::Track));
    out
}

fn channel(p: &Project, id: u16) -> Option<usize> {
    p.engine_ids().0.iter().position(|x| *x == id)
}

/// The strip `from` plays into.
fn strip_of(p: &Project, from: From) -> usize {
    let strip = match from {
        From::Channel(id) => channel(p, id).map_or(0, |c| p.channels[c].strip),
        From::Track(t) => p.track(t).strip,
    };
    if strip < p.strips.len() { strip } else { 0 }
}

/// The strip that is `from`'s alone, so that its fader is the part's own.
fn own_strip(p: &Project, from: From) -> Option<usize> {
    let s = strip_of(p, from);
    let me = match from {
        From::Channel(id) => channel(p, id),
        From::Track(_) => None,
    };
    let channels = p.channels.iter().enumerate().any(|(c, ch)| Some(c) != me && ch.strip == s)
        || p.channels.iter().any(|c| c.outputs.contains(&s));
    let plays = |t: usize| p.clips.iter().any(|c| c.track == t && matches!(c.kind, Kind::Audio(_)));
    let tracks = (p.tracks.iter().enumerate()).any(|(t, k)| k.strip == s && from != From::Track(t) && plays(t));
    let strips = p.strips.iter().skip(1).any(|x| x.output == s || x.sends.iter().any(|q| q.to == s));
    (s > 0 && !channels && !tracks && !strips).then_some(s)
}

/// Whether clip `c` is heard once nothing is soloed.
fn sounds(p: &Project, c: &Clip) -> bool {
    !c.mute && p.tracks.get(c.track).is_none_or(|t| !t.mute)
}

/// The lowest and the highest place `knob` has in the song: where it `stands` until the first automation of it, then
/// where that takes it. None without any.
fn ridden(p: &Project, knob: ParamId, stands: f32) -> Option<(f32, f32)> {
    let rides = p.clips.iter().filter(|c| sounds(p, c)).filter_map(|c| match &c.kind {
        Kind::Automation { param, points } if *param == knob => Some((c.at_ticks(), points)),
        _ => None,
    });
    let first = rides.clone().map(|r| r.0).min()?;
    let places = rides.flat_map(|r| r.1).map(|q| q.level).chain((first > 0).then_some(stands));
    Some(places.fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v))))
}

/// Whether strip `s` is muted all along: by its button, or where automation turns that, never let through.
fn muted(p: &Project, s: usize) -> bool {
    let button = p.strips[s].mute;
    let knob = ParamId::new(s as u16, Slot::Strip, STRIP_MUTE);
    ridden(p, knob, f32::from(u8::from(button))).map_or(button, |(low, _)| low >= 0.5)
}

/// The volume knob of the channel known by `id`.
fn knob_of(p: &Project, id: u16) -> ParamId {
    ParamId::new(channel(p, id).unwrap_or(0) as u16, Slot::Source, CHANNEL_VOLUME)
}

/// Where volume `knob` stands, or the highest that automation takes it.
fn rides_to(p: &Project, knob: ParamId, stands: f32) -> f32 {
    ridden(p, knob, stands).map_or(stands, |(_, high)| high)
}

fn strip_volume(p: &Project, s: usize) -> f32 {
    rides_to(p, ParamId::new(s as u16, Slot::Strip, STRIP_GAIN), p.strips[s].volume)
}

/// The gain from the entry of strip `s` to the master's, by the louder of its ways there.
fn reach(p: &Project, s: usize) -> f32 {
    fn way(p: &Project, s: usize, deep: usize) -> f32 {
        let Some(st) = p.strips.get(s).filter(|_| s > 0 && deep < p.strips.len()) else {
            return if s == 0 { 1.0 } else { 0.0 };
        };
        if muted(p, s) {
            return 0.0;
        }
        let (trim, volume) = (power(st.trim).sqrt(), strip_volume(p, s));
        let out = if st.output == NOWHERE { 0.0 } else { volume * way(p, st.output, deep + 1) };
        let sent = st.sends.iter().map(|x| x.level * if x.pre { 1.0 } else { volume } * way(p, x.to, deep + 1));
        trim * sent.fold(out, f32::max)
    }
    way(p, s, 0)
}

/// Words of a name that say what it plays.
const WORDS: [(Role, &[&str]); 6] = [
    (Role::Voice, &["vocals", "vocal", "voice", "sing", "rap", "speech", "mic"]),
    (Role::Lead, &["lead", "melody", "solo", "pluck", "arp", "bell", "bells", "flute", "sax", "trumpet", "theme"]),
    (Role::Pad, &["pad", "pads", "strings", "atmos", "ambient", "ambience", "drone", "choir", "texture"]),
    (
        Role::Chords,
        &["chord", "chords", "keys", "piano", "organ", "guitar", "stab", "stabs", "rhodes", "epiano", "brass", "other"],
    ),
    (Role::Drums, &["drum"]),
    // A section's name, when it is all there is: what is sung there.
    (Role::Voice, &["verse", "hook"]),
];
/// Those of a whole kit, whatever else is in the name.
const KITS: [&str; 5] = ["drums", "kit", "beat", "beats", "breakbeat"];

/// All that has something to play in `what` of `p`; nothing in a pattern that is gone.
pub fn cast(p: &Project, what: What) -> Vec<From> {
    if matches!(what, What::Pattern(i) if i >= p.patterns.len()) {
        return Vec::new();
    }
    let clips = render::clips(p, what);
    let mut all = sources(p, &clips);
    let played = |c: usize| {
        let has = |c: usize| clips.iter().any(|q| matches!(q.kind, Kind::Pattern(i) if !p.patterns[i].is_empty(c)));
        has(c) || p.channels.iter().enumerate().any(|(k, x)| x.layers.contains(&c) && !x.mute && has(k))
    };
    all.retain(|x| !matches!(x, From::Channel(id) if !channel(p, *id).is_some_and(played)));
    all
}

/// Where each of `parts` is in `p` now: a track may have moved. None when one is gone or plays something else.
pub fn found(parts: &[Part], p: &Project) -> Option<Vec<From>> {
    let last = p.clips.iter().map(|c| c.track + 1).max().unwrap_or(0);
    let clips: Vec<_> = (0..last).map(|t| clip_of(p, t)).collect();
    // A track is one part's, though another plays the same file: by its very clip, and then by the
    // file alone, each time where it was before anywhere else.
    let mut at: Vec<Option<From>> = vec![None; parts.len()];
    for (whole, here) in [(true, true), (true, false), (false, true), (false, false)] {
        for (i, x) in parts.iter().enumerate() {
            let is = |t: &From| match (t, &x.plays) {
                (From::Track(t), Some(Plays::Clip(file, from))) => {
                    clips.get(*t).and_then(Option::as_ref).is_some_and(|c| c.0 == *file && (!whole || c.1 == *from))
                }
                (From::Channel(id), _) => x.is_channel(p, *id),
                _ => false,
            };
            if at[i].is_none() {
                let tracks = (0..last).filter(|_| !here && matches!(x.from, From::Track(_))).map(From::Track);
                at[i] = std::iter::once(x.from).chain(tracks).find(|t| !at.contains(&Some(*t)) && is(t));
            }
        }
    }
    at.into_iter().collect()
}

/// The gain of a part's own faders: its channel's, and its strip's with its trim where that is its alone.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Faders {
    channel: f32,
    strip: Option<f32>,
    /// The strip's volume without its trim.
    volume: f32,
}

impl Faders {
    fn of(p: &Project, from: From) -> Self {
        let channel = match from {
            From::Channel(id) => channel(p, id).map_or(1.0, |c| rides_to(p, knob_of(p, id), p.channels[c].volume)),
            From::Track(_) => 1.0,
        };
        let strip = own_strip(p, from).map(|s| strip_volume(p, s) * power(p.strips[s].trim).sqrt());
        let volume = own_strip(p, from).map_or(1.0, |s| strip_volume(p, s));
        Faders { channel, strip, volume }
    }

    /// How many dB the strip's fader can go up from here.
    fn room(self) -> f32 {
        -2.0 * db(self.volume)
    }

    /// Decibels from these to `now`: of the faders there are both times, a strip shared since says nothing.
    fn moved(self, now: Self) -> f32 {
        let by = |a: f32, b: f32| if a > 1e-3 && b > 1e-3 { 2.0 * (db(b) - db(a)) } else { 0.0 };
        by(self.channel, now.channel) + self.strip.zip(now.strip).map_or(0.0, |(a, b)| by(a, b))
    }
}

/// What `name` says the part does: a whole kit, one drum or a bass, then the rest.
fn named(name: &str) -> Option<Role> {
    // A stem is named after its song, and the song's title says nothing: "Beat It - Vocals".
    if let Some((_, own)) = name.rsplit_once(" - ")
        && let Some(role) = named(own)
    {
        return Some(role);
    }
    let low = name.to_lowercase();
    let words: Vec<&str> = low.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    // All but the voice: "no_vocals", "Instrumental".
    let without = words.windows(2).any(|w| matches!(w, ["no" | "without" | "minus", "vocal" | "vocals" | "vox"]));
    if without || words.contains(&"instrumental") {
        return Some(Role::Drums);
    }
    // So does one split off here: "Beat It vocals".
    match words.last() {
        Some(&"vocals") => return Some(Role::Voice),
        Some(&"bass") => return Some(Role::Bass),
        Some(&"other") => return Some(Role::Chords),
        _ => {}
    }
    if words.iter().any(|w| KITS.contains(w)) {
        return Some(Role::Drums);
    }
    if words.concat().contains("bassdrum") {
        return Some(Role::Kick);
    }
    let kind = browse::told(name, "").kind.map(|k| browse::KINDS[usize::from(k)].0);
    match kind {
        Some("Kick") => return Some(Role::Kick),
        Some("Snare" | "Clap") => return Some(Role::Snare),
        Some("Hat" | "Cymbal") => return Some(Role::Hat),
        Some("Perc") => return Some(Role::Perc),
        Some("808" | "Bass") => return Some(Role::Bass),
        Some("Vocal") => return Some(Role::Voice),
        _ => {}
    }
    let word = WORDS.iter().find(|(_, says)| words.iter().any(|w| says.contains(w)));
    word.map(|x| x.0).or(match kind {
        Some("Loop") => Some(Role::Drums),
        Some(_) => Some(Role::Effect),
        None => None,
    })
}

/// What a channel's sound says it does.
fn sounded(sound: &Voice) -> Option<Role> {
    Some(match sound {
        Voice::Drum(0) => Role::Kick,
        Voice::Drum(1 | 2) => Role::Snare,
        Voice::Drum(3 | 4) => Role::Hat,
        Voice::Drum(_) => Role::Perc,
        Voice::Bass808 => Role::Bass,
        Voice::Kit(_) => Role::Drums,
        Voice::Preset(n) => match PRESETS.get(usize::from(*n))?.family {
            Family::Bass => Role::Bass,
            Family::Lead | Family::Pluck | Family::Bell => Role::Lead,
            Family::Keys => Role::Chords,
            Family::Pad | Family::Strings => Role::Pad,
            Family::Kit => Role::Drums,
            Family::Fx => Role::Effect,
            Family::Drum => return None,
        },
        Voice::Studio(spec) => match spec.kind {
            Inst::Bass808 | Inst::Bass => Role::Bass,
            Inst::Drums => Role::Drums,
            Inst::Organ | Inst::Epiano | Inst::Piano => Role::Chords,
            _ => return None,
        },
        _ => return None,
    })
}

/// Looks at the sound in about two seconds.
const TWO_SECS: usize = 43;

/// What a part does by the sound of it, `alone` when it plays one note at a time.
fn by_ear(sound: &Sound, alone: bool) -> Role {
    let (low, high) = (sound.under(180.0), 1.0 - sound.under(5600.0));
    // Struck sounds are over long before the next: most looks are far under the loudest.
    let whole: Vec<f32> = sound.looks.iter().map(|b| b.iter().sum()).collect();
    let top = whole.iter().copied().fold(0.0, f32::max);
    // Only where it plays: a part of one verse is not struck for being silent in the others.
    let plays = || whole.chunks(TWO_SECS).filter(|w| w.iter().any(|&p| p > top * 0.1));
    let held = plays().flatten().filter(|&&p| p > top * 0.1).count() as f32 / plays().flatten().count().max(1) as f32;
    match () {
        () if low > 0.6 && held < 0.3 => Role::Kick,
        () if low > 0.6 => Role::Bass,
        () if high > 0.6 => Role::Hat,
        () if held < 0.25 => Role::Perc,
        () if alone => Role::Lead,
        () => Role::Chords,
    }
}

/// Whether channel `c` plays one note at a time.
fn melody(p: &Project, c: usize) -> bool {
    let mut notes: Vec<(usize, u32)> =
        p.patterns.iter().enumerate().flat_map(|(i, q)| q.notes[c].iter().map(move |n| (i, n.at))).collect();
    // A step is one note.
    let steps = p.patterns.iter().flat_map(|q| &q.steps[c]).filter(|v| **v > 0).count();
    let all = notes.len() + steps;
    notes.sort_unstable();
    notes.dedup();
    all > 0 && (notes.len() + steps) * 10 > all * 9
}

/// Whether strip `s` is heard more by a send before its fader than by all that follows it.
fn past_its_fader(p: &Project, s: usize) -> bool {
    let st = &p.strips[s];
    let to = |k: usize| if k == NOWHERE { 0.0 } else { reach(p, k) };
    let sent =
        |pre: bool| st.sends.iter().filter(move |x| x.pre == pre).map(|x| x.level * to(x.to)).fold(0.0, f32::max);
    sent(true) > strip_volume(p, s) * sent(false).max(to(st.output))
}

/// What a part plays, to know it again wherever it is by then.
#[derive(Clone, Debug, PartialEq)]
enum Plays {
    Sound(Voice),
    /// The first audio clip's file, and where it starts in the song and in the file.
    Clip(PathBuf, (u32, u32)),
}

/// Track `t`'s first audio clip in the song: its file, and where it starts in the song and in the file.
fn clip_of(p: &Project, t: usize) -> Option<(PathBuf, (u32, u32))> {
    let audio = p.clips.iter().filter(|c| c.track == t).filter_map(|c| match &c.kind {
        Kind::Audio(path) => Some((path, (c.at_ticks(), c.offset_ticks()))),
        _ => None,
    });
    audio.min_by_key(|x| x.1).map(|(path, at)| (path.clone(), at))
}

/// Whether an effect changes the sound of what comes in louder.
fn drives(x: &Insert) -> bool {
    let kind = super::effect_kind(x.kind);
    // A duck goes by its key.
    let group = kind.filter(|k| **k != EffectKind::Duck).and_then(EffectKind::group);
    !x.off && (x.plugin.is_some() || matches!(group, Some(Group::Dynamics | Group::Drive)))
}

/// Whether two channels' sounds are one, however its knobs stand.
fn one_voice(a: &Voice, b: &Voice) -> bool {
    match (a, b) {
        (Voice::Plugin(a), Voice::Plugin(b)) => a.file == b.file && a.id == b.id,
        (Voice::Sample(a, _), Voice::Sample(b, _)) => a == b,
        (Voice::Studio(a), Voice::Studio(b)) => a.kind == b.kind,
        (Voice::Synth { wave: a, .. }, Voice::Synth { wave: b, .. }) => a == b,
        (Voice::Kit(_), Voice::Kit(_)) => true,
        (a, b) => a == b,
    }
}

fn automated(p: &Project, id: ParamId) -> bool {
    p.clips.iter().any(|c| matches!(c.kind, Kind::Automation { param, .. } if param == id) && sounds(p, c))
}

impl Part {
    fn new(p: &Project, from: From) -> Self {
        let own = own_strip(p, from);
        let knob = |index| own.is_some_and(|s| automated(p, ParamId::new(s as u16, Slot::Strip, index)));
        let mut part = Part {
            from,
            name: String::new(),
            role: Role::Chords,
            sound: Sound::default(),
            plays: None,
            held: knob(STRIP_GAIN).then_some(AUTOMATED),
            steered: knob(STRIP_PAN),
            placed: own.is_some_and(|s| p.strips[s].pan != 0.0),
            pans: (0.0, 0.0),
            shaped: false,
            ducks: false,
            gain: reach(p, strip_of(p, from)),
            stood: Faders::of(p, from),
            since: 0.0,
            driven: None,
            beyond: false,
            slots: own.map_or(SLOTS, |s| match p.strips[s].fx_off {
                true => 0,
                false => p.strips[s].inserts.iter().filter(|x| x.is_empty()).count(),
            }),
        };
        if let Some(s) = own {
            // A fader that follows how loud something plays is turned by that.
            let follows = |index| p.strips[s].followers.iter().any(|f| f.slot == Slot::Strip && f.index == index);
            if follows(STRIP_GAIN) {
                part.held = Some(FOLLOWS);
            } else if past_its_fader(p, s) {
                (part.held, part.steered) = (Some(PAST), true);
            }
            part.steered |= follows(STRIP_PAN);
            part.ducks |= follows(STRIP_GAIN);
            let on = p.strips[s].inserts.iter().filter(|x| !x.is_empty() && !x.off);
            for ins in on {
                let kind = super::effect_kind(ins.kind);
                part.shaped |= kind.and_then(EffectKind::group) == Some(Group::Eq);
                part.ducks |= ins.key.is_some() || matches!(kind, Some(EffectKind::Duck | EffectKind::Pump));
            }
        }
        // Louder before one of these is another sound, not only a louder one: its own strip's come before the fader and
        // after the trim, those of what it goes on through after both.
        let on = |s: usize| p.strips[s].inserts.iter().any(|x| !p.strips[s].fx_off && drives(x));
        // Nor can what the fader has no room for go in a trim that something else turns.
        let rides_trim = |s: usize| {
            let follows = p.strips[s].followers.iter().any(|f| f.slot == Slot::Strip && f.index == STRIP_TRIM);
            follows || automated(p, ParamId::new(s as u16, Slot::Strip, STRIP_TRIM))
        };
        let past = |s: usize| Some(p.strips[s].output).filter(|o| (1..p.strips.len()).contains(o));
        let first = match own {
            Some(s) => past(s),
            None => Some(strip_of(p, from)).filter(|s| *s > 0),
        };
        part.beyond = std::iter::successors(first, |s| past(*s)).take(p.strips.len()).any(on);
        part.driven = match own {
            _ if part.beyond => Some(0.0),
            Some(s) if on(s) || rides_trim(s) => Some(part.stood.room()),
            _ => None,
        };
        match from {
            From::Channel(id) => {
                let Some(c) = channel(p, id) else { return part };
                let ch = &p.channels[c];
                part.name.clone_from(&ch.name);
                part.plays = Some(Plays::Sound(ch.sound.clone()));
                part.gain *= rides_to(p, knob_of(p, id), ch.volume);
                // Its other outputs are not heard with it, nor moved with its fader.
                if !ch.outputs.is_empty() {
                    part.held = Some("Has several outputs of its own");
                    (part.steered, part.slots) = (true, 0);
                }
                part.placed |= ch.pan != 0.0;
                if ch.mute {
                    part.held = Some(MUTED);
                }
                if !ch.mute && automated(p, knob_of(p, id)) {
                    part.held = Some(AUTOMATED);
                }
                part.steered |= automated(p, ParamId::new(c as u16, Slot::Source, CHANNEL_PAN));
            }
            From::Track(t) => {
                let clip = clip_of(p, t);
                let file = clip.as_ref().and_then(|(f, _)| Some(f.file_stem()?.to_string_lossy().into_owned()));
                part.plays = clip.map(|(file, at)| Plays::Clip(file, at));
                let name = p.track(t).name;
                part.name = if name.is_empty() { file.unwrap_or_else(|| format!("Track {}", t + 1)) } else { name };
                part.placed |= p.clips.iter().any(|c| c.track == t && c.clip_pan != 0.0);
            }
        }
        let plays = |t: usize| p.clips.iter().any(|c| c.track == t && matches!(c.kind, Kind::Audio(_)) && sounds(p, c));
        if part.gain <= 1e-3 || matches!(from, From::Track(t) if !plays(t)) {
            part.held = Some(MUTED);
        }
        // Its own pans are in what is heard of it, those of the strips it goes on through are not.
        let on: f32 = std::iter::successors(first, |s| past(*s)).take(p.strips.len()).map(|s| p.strips[s].pan).sum();
        let own_pan = own.map_or(0.0, |s| p.strips[s].pan);
        let at = own_pan
            + if let From::Channel(id) = from { channel(p, id).map_or(0.0, |c| p.channels[c].pan) } else { 0.0 };
        part.placed |= on != 0.0;
        part.pans = (at, at + on);
        part
    }

    /// How many dB it leans to the right, as its pans stand by now.
    fn leans(&self) -> f32 {
        self.sound.leans().clamp(-PAN_DB, PAN_DB) + PAN_DB * (self.pans.1 - self.pans.0)
    }

    /// Whether channel `id` of `p` is it.
    fn is_channel(&self, p: &Project, id: u16) -> bool {
        match (&self.plays, channel(p, id)) {
            (Some(Plays::Sound(was)), Some(c)) => one_voice(&p.channels[c].sound, was),
            _ => false,
        }
    }

    /// What it does, from what it plays, its name and at last its sound.
    fn guess(&self, p: &Project) -> Role {
        let c = match self.from {
            From::Channel(id) => channel(p, id),
            From::Track(_) => None,
        };
        let sound = c.and_then(|c| sounded(&p.channels[c].sound));
        sound.or_else(|| named(&self.name)).unwrap_or_else(|| by_ear(&self.sound, c.is_some_and(|c| melody(p, c))))
    }
}

/// The stretches of a song of `end` ticks to listen to, `bar` ticks to a bar: the ones most parts play in, each part
/// in two of them when it can be. `plays(part, from, to)` is whether a part plays there.
fn stretches(end: i64, bar: i64, parts: usize, plays: impl Fn(usize, i64, i64) -> bool) -> Vec<(i64, i64)> {
    let len = bar.max(1) * i64::from(BARS);
    let all: Vec<(i64, i64)> = (0..end).step_by(len as usize).map(|a| (a, (a + len).min(end))).collect();
    let on: Vec<Vec<bool>> = all.iter().map(|&(a, b)| (0..parts).map(|i| plays(i, a, b)).collect()).collect();
    let mut heard = vec![0; parts];
    let mut kept: Vec<usize> = Vec::new();
    loop {
        // Past the most there are only those of a part not heard at all yet.
        let more = |k: &usize| kept.len() < STRETCHES || (0..parts).any(|i| on[*k][i] && heard[i] == 0);
        // What has not been heard twice counts most, then how much plays, then being far from the others.
        let worth = |k: usize| {
            let new = (0..parts).filter(|&i| on[k][i] && heard[i] < 2).count();
            let far = kept.iter().map(|&q| q.abs_diff(k)).min().unwrap_or(0);
            (new, on[k].iter().filter(|x| **x).count(), far)
        };
        let next =
            (0..all.len()).filter(|k| !kept.contains(k) && more(k)).max_by_key(|&k| (worth(k), std::cmp::Reverse(k)));
        let Some(k) = next.filter(|&k| on[k].contains(&true)) else { break };
        heard.iter_mut().zip(&on[k]).for_each(|(n, on)| *n += usize::from(*on));
        kept.push(k);
    }
    kept.sort_unstable();
    kept.into_iter().map(|k| all[k]).collect()
}

/// Hears every part of `what` alone, as it reaches the master. None when stopped; no parts when nothing plays.
pub fn listen(p: &Project, what: What, watch: &Watch) -> Option<Vec<Part>> {
    // What is heard alone just now is still mixed among the rest.
    let mut all = p.clone();
    all.channels.iter_mut().for_each(|c| c.solo = false);
    all.strips.iter_mut().for_each(|s| s.solo = false);
    all.tracks.iter_mut().for_each(|t| t.solo = false);
    let p = &all;
    let mut clips = render::clips(p, what);
    let end = clips.iter().map(Clip::end_ticks).max().unwrap_or(0);
    let secs = f64::from(end) / f64::from(STEP) * p.seconds_per_step();
    if let (What::Pattern(_), [one]) = (what, &mut clips[..])
        && secs > 0.0
    {
        one.len *= (SHORT_SECS / secs).ceil().max(1.0) as u32;
    }
    let end = clips.iter().map(Clip::end_ticks).max().unwrap_or(0);
    let mut parts: Vec<Part> = sources(p, &clips).into_iter().map(|from| Part::new(p, from)).collect();
    let built = render::to_studio(p, &clips, 0, &mut render::Decoded::default());
    let tracks: Vec<u16> = parts
        .iter()
        .map(|x| match x.from {
            From::Channel(id) => id,
            From::Track(t) => render::audio_id(t),
        })
        .collect();
    let taps: Vec<(studio::Target, f32)> = parts
        .iter()
        .zip(&tracks)
        .map(|(x, &id)| match own_strip(p, x.from) {
            Some(s) => {
                let st = &p.strips[s];
                if past_its_fader(p, s) {
                    let trim = power(st.trim).sqrt();
                    return (studio::Target::Dry(built.strips[s]), reach(p, s) / trim.max(1e-3));
                }
                // From its fader on: its own is in the sound already.
                let own = strip_volume(p, s) * power(st.trim).sqrt();
                (studio::Target::Stem(built.strips[s]), reach(p, s) / own.max(1e-3))
            }
            None => (studio::Target::Stem(id), reach(p, strip_of(p, x.from))),
        })
        .collect();
    let plays = |i: usize, a: i64, b: i64| {
        built.project.track(tracks[i]).is_some_and(|t| t.clips.iter().any(|c| c.start < b && c.start + c.len > a))
    };
    let spans = stretches(i64::from(end) * TICK, i64::from(p.bar_steps() * STEP) * TICK, parts.len(), plays);
    let setup = render::setup(render::RATE as f32);
    let targets: Vec<studio::Target> = taps.iter().map(|t| t.0).collect();
    let cores = std::thread::available_parallelism().map_or(2, usize::from).min(parts.len()).max(1);
    let mut ears: Vec<Listener> = (0..cores).map(|_| Listener::new(render::RATE as f32)).collect();
    let share = parts.len().div_ceil(ears.len()).max(1);
    let done = std::cell::Cell::new(0);
    let mut step = |part: f32| {
        let all = (done.get() as f32 + part) / spans.len() as f32;
        watch.done.store((all * 1000.0) as u32, Ordering::Relaxed);
        !watch.stop.load(Ordering::Relaxed)
    };
    // Each core takes some of the parts.
    let mut got = |all: Vec<studio::Sample>| {
        done.set(done.get() + 1);
        std::thread::scope(|scope| {
            for (k, (ear, parts)) in ears.iter_mut().zip(parts.chunks_mut(share)).enumerate() {
                let (all, taps) = (&all[k * share..], &taps[k * share..]);
                scope.spawn(move || {
                    for ((part, s), (_, gain)) in parts.iter_mut().zip(all).zip(taps) {
                        ear.hear(s, *gain, &mut part.sound);
                    }
                });
            }
        });
    };
    if !studio::render::takes(&built.project, &built.bank, &setup, &targets, (&spans, 0.0), &mut step, &mut got) {
        return None;
    }
    parts.retain(|x| x.sound.peaks.iter().any(|v| *v > 1e-3));
    parts.iter_mut().for_each(|x| x.role = x.guess(p));
    Some(parts)
}

/// The gain at each band of the equalizer a move puts in, as power.
fn shape(m: &Move) -> Bands {
    let mut db = [0.0; BANDS.len()];
    eq_curve(&equalizer(m), &BANDS, &mut db);
    db.map(power)
}

/// The knobs of [`EffectKind::Eq`] that do what `m` says.
fn equalizer(m: &Move) -> [f32; EQ_KNOBS] {
    let mut k = studio::fx::EQ_PARAMS.map(|d| d.default);
    if let Some(hz) = m.low_cut {
        k[0] = hz;
    }
    for (cut, at) in m.cuts.iter().zip([3, 6]) {
        (k[at], k[at + 1], k[at + 2]) = (cut.freq, cut.gain, CUT_Q);
    }
    k
}

const EQ_KNOBS: usize = studio::fx::EQ_PARAMS.len();

/// Looks again at how each of `parts` stands in `p`, for what was put on it or taken off since it was heard: a pan, an
/// effect, a ride. Whether anything there is to plan by has changed.
pub fn look_again(parts: &mut [Part], p: &Project) -> bool {
    let Some(at) = found(parts, p) else { return false };
    let mut changed = false;
    for (x, from) in parts.iter_mut().zip(at) {
        let now = Part::new(p, from);
        // One that is held, or was until now, is not put back to where its own faders were: it stands where they do.
        let own = if now.held.or(x.held).is_some() { 0.0 } else { x.stood.moved(now.stood) };
        if now.held.or(x.held).is_some() {
            x.stood = now.stood;
        }
        x.since = own;
        // From its fader as it was heard, so that moving that alone changes nothing.
        let driven = now.driven.map(|_| if now.beyond { 0.0 } else { x.stood.room() });
        let same = match (driven, x.driven) {
            (Some(a), Some(b)) => (a - b).abs() < 0.1,
            (a, b) => a == b,
        };
        let was = (x.held, x.steered, x.placed, x.shaped, x.ducks, x.slots, x.pans.1);
        (x.held, x.steered, x.placed) = (now.held, now.steered, now.placed);
        (x.shaped, x.ducks, x.slots) = (now.shaped, now.ducks, now.slots);
        x.pans.1 = now.pans.1;
        // Louder or softer by what it goes on through: heard so from here on.
        let through = 2.0 * (db(now.gain) - db(x.gain)) - own;
        if now.gain > 1e-3 && through.abs() > 0.1 {
            let by = power(through);
            x.sound.looks.iter_mut().flatten().chain(&mut x.sound.sides).for_each(|v| *v *= by);
            x.sound.peaks.iter_mut().for_each(|v| *v *= by.sqrt());
            x.gain *= by.sqrt();
            changed = true;
        }
        changed |= !same || was != (x.held, x.steered, x.placed, x.shaped, x.ducks, x.slots, x.pans.1);
        if !same {
            x.driven = driven;
        }
    }
    changed
}

/// The mix `parts` ask for: a move for each.
pub fn plan(parts: &[Part], jobs: Jobs) -> Vec<Move> {
    let ear = heard::ear(render::RATE as f32);
    // One that is muted by now takes no part in it.
    let on: Vec<usize> = (0..parts.len()).filter(|&i| parts[i].held != Some(MUTED)).collect();
    let playing: Vec<&Part> = on.iter().map(|&i| &parts[i]).collect();
    let mut planned = vec![Move::default(); on.len()];
    if jobs.levels {
        level(&playing, &mut planned, &ear);
    } else {
        // Each stays where its fader is by now, and is judged there.
        planned.iter_mut().zip(&playing).for_each(|(m, x)| m.level = x.since);
    }
    if jobs.room {
        room(&playing, &mut planned);
        // What was cut out of a part made it quieter.
        if jobs.levels {
            level(&playing, &mut planned, &ear);
        }
    }
    if jobs.pan {
        place(&playing, &mut planned);
    }
    if !jobs.levels {
        planned.iter_mut().for_each(|m| m.level = 0.0);
    }
    let mut moves = vec![Move::default(); parts.len()];
    for (&i, mut m) in on.iter().zip(planned) {
        m.cuts.iter_mut().for_each(|c| c.to = on[c.to]);
        m.duck = m.duck.map(|k| on[k]);
        moves[i] = m;
    }
    moves
}

/// Its place in [`Role::ALL`]: the first matter most.
fn rank(x: &Part) -> usize {
    Role::ALL.iter().position(|r| *r == x.role).unwrap_or(0)
}

/// Sets each part as loud as what it does asks for, the whole as loud as it was unless its peaks would pass
/// [`HEADROOM`].
fn level(parts: &[&Part], moves: &mut [Move], ear: &Bands) {
    // The weighted power of every look, before the mix and through its equalizers.
    let weighed = |x: &Part, eq: &Bands| -> Vec<f32> {
        x.sound.looks.iter().map(|b| (0..BANDS.len()).map(|k| b[k] * ear[k] * eq[k]).sum()).collect()
    };
    let shaped: Vec<Vec<f32>> = parts
        .iter()
        .zip(&*moves)
        .map(|(x, m)| {
            let mut w = weighed(x, &shape(m));
            // Quieter by the dip while the kick it goes under sounds.
            if let Some(kick) = m.duck.and_then(|j| parts.get(j)) {
                let least = kick.sound.top() * power(DUCK_FROM).sqrt();
                let hits = w.iter_mut().zip(&kick.sound.peaks).filter(|(_, p)| **p > least);
                hits.for_each(|(w, _)| *w *= power(-DUCK));
            }
            w
        })
        .collect();
    let whole = |gains: &[f32], of: &[Vec<f32>]| {
        let looks = of.iter().map(Vec::len).max().unwrap_or(0);
        let sum = |t: usize| of.iter().zip(gains).map(|(v, g)| v.get(t).copied().unwrap_or(0.0) * power(*g)).sum();
        heard::loudness(&(0..looks).map(sum).collect::<Vec<f32>>())
    };
    let mut want: Vec<f32> = parts
        .iter()
        .zip(&shaped)
        .map(|(x, w)| {
            let loud = heard::loudness(w);
            // Too quiet to have a loudness, it says nothing of where it should be.
            if x.held.is_some() || !loud.is_finite() {
                return 0.0;
            }
            // Several that do the same share its place.
            let same = parts.iter().filter(|y| y.role == x.role).count() as f32;
            x.role.level() - 1.5 * same.log2() - loud
        })
        .collect();
    let plain: Vec<Vec<f32>> = parts.iter().map(|x| weighed(x, &[1.0; BANDS.len()])).collect();
    let plays = |i: usize| heard::loudness(&shaped[i]).is_finite();
    let free: Vec<usize> = (0..parts.len()).filter(|&i| parts[i].held.is_none() && plays(i)).collect();
    if free.is_empty() || parts.len() < 2 {
        moves.iter_mut().for_each(|m| m.level = 0.0);
        return;
    }
    // The rest go about a part that carries the song and whose level is not ours to move, a voice before drums; without
    // one, they stay together as loud as they were.
    let carries = |x: &Part| rank(x) <= Role::ALL.iter().position(|r| *r == Role::Drums).unwrap_or(0);
    let stays = |x: &Part| matches!(x.held, Some(AUTOMATED | FOLLOWS | PAST));
    let fixed = (0..parts.len()).filter(|&i| carries(parts[i]) && stays(parts[i]) && plays(i));
    let anchor = fixed.min_by_key(|&i| rank(parts[i]));
    let by = match anchor {
        Some(i) => heard::loudness(&shaped[i]) - parts[i].role.level(),
        None => {
            let only = |of: &[Vec<f32>]| -> Vec<Vec<f32>> { free.iter().map(|&i| of[i].clone()).collect() };
            let wanted: Vec<f32> = free.iter().map(|&i| want[i]).collect();
            whole(&vec![0.0; free.len()], &only(&plain)) - whole(&wanted, &only(&shaped))
        }
    };
    free.iter().for_each(|&i| want[i] += by);
    // Peaks of different sounds seldom meet: they add up as their power does. The free parts go down for what the others
    // leave under the top, to a quarter of it at the least: what those alone put over it is not theirs to mend.
    let top = power(if anchor.is_some() { CLIPS } else { HEADROOM });
    let looks = parts.iter().map(|x| x.sound.peaks.len()).max().unwrap_or(0);
    let peaks = (0..looks).map(|t| {
        let of = |i: usize| parts[i].sound.peaks.get(t).map_or(0.0, |v| v * v * power(want[i]));
        let all: f32 = (0..parts.len()).map(of).sum();
        let mine: f32 = free.iter().map(|&i| of(i)).sum();
        mine / (top - (all - mine)).max(0.25 * top)
    });
    let peaks = db(peaks.fold(0.0, f32::max));
    // All go down together for the peaks, and for a fader that would have to go past its top; beside a voice that stays
    // where it is only for the peaks.
    let past = free.iter().filter_map(|&i| Some(want[i] - parts[i].driven?)).fold(0.0, f32::max);
    let over = peaks.max(if anchor.is_some() { 0.0 } else { past.min(LOWER) }).max(0.0);
    for &i in &free {
        let to = (want[i] - over).clamp(MOST.0, MOST.1).min(parts[i].driven.unwrap_or(MOST.1));
        (moves[i].level, moves[i].set) = (if to.abs() < LEAST { 0.0 } else { to }, true);
    }
}

/// Spreads what does not carry the song to the two sides: the ones most alike apart, both sides about as heavy.
fn place(parts: &[&Part], moves: &mut [Move]) {
    let means: Vec<Bands> = parts.iter().map(|x| x.sound.mean()).collect();
    let power_of = |i: usize| means[i].iter().sum::<f32>() * power(moves[i].level);
    let mut free: Vec<usize> = (0..parts.len())
        .filter(|&i| {
            let x = &parts[i];
            x.role.spread() > 0.0 && !x.placed && !x.steered && x.leans().abs() < 2.0 && x.sound.under(150.0) < 0.4
        })
        .collect();
    // One alone would only pull the song to its side.
    let sided = (0..parts.len()).any(|i| parts[i].placed || parts[i].leans().abs() >= 2.0);
    if free.len() < 2 && !sided {
        return;
    }
    free.sort_by(|&a, &b| power_of(b).total_cmp(&power_of(a)));
    // What stands to a side already, and how far.
    let mut stand: Vec<(usize, f32)> = (0..parts.len())
        .filter(|i| !free.contains(i))
        .map(|i| (i, (parts[i].leans() / PAN_DB).clamp(-1.0, 1.0)))
        .filter(|x| x.1.abs() > 0.05)
        .collect();
    for i in free {
        // How much of what is on the right already sounds like it, less the left.
        let pull: f32 = stand.iter().map(|&(j, at)| at * (0.3 + alike(&means[i], &means[j]))).sum();
        let side = if pull > 0.0 { -1.0 } else { 1.0 };
        let at = side * parts[i].role.spread();
        moves[i].pan = Some(at);
        stand.push((i, at));
    }
}

/// How alike two sounds are by the power of their bands, 0 to 1.
fn alike(a: &Bands, b: &Bands) -> f32 {
    let (a, b) = (a.map(f32::sqrt), b.map(f32::sqrt));
    let dot = |x: &Bands, y: &Bands| x.iter().zip(y).map(|(p, q)| p * q).sum::<f32>();
    dot(&a, &b) / (dot(&a, &a) * dot(&b, &b)).sqrt().max(1e-20)
}

/// Makes room between the parts: rumble under what a part plays taken out where a kick or bass is, the bass dipped
/// under the kick, and a part cut where it covers one that matters more.
fn room(parts: &[&Part], moves: &mut [Move]) {
    let means: Vec<Bands> = parts.iter().map(|x| x.sound.mean()).collect();
    let gain = |i: usize, moves: &[Move]| power(moves[i].level);
    let lowest = |i: usize, moves: &[Move]| -> f32 {
        means[i].iter().zip(BANDS).filter(|(_, f)| *f < 120.0).map(|(p, _)| p).sum::<f32>() * gain(i, moves)
    };
    let lows = (0..parts.len()).filter(|&i| parts[i].role.low()).map(|i| lowest(i, moves)).fold(0.0, f32::max);
    for i in 0..parts.len() {
        if parts[i].shaped || parts[i].slots == 0 {
            continue;
        }
        let top = means[i].iter().copied().fold(0.0, f32::max);
        if !parts[i].role.low() && lows > 0.0 {
            // Where what it plays starts, by the lowest band near its loudest.
            let body = means[i].iter().position(|p| *p > top * power(-18.0)).map_or(BANDS[0], |b| BANDS[b]);
            if body >= 63.0 && lowest(i, moves) > lows * power(-26.0) {
                moves[i].low_cut = Some((body * 0.75).min(250.0).round());
            }
        }
    }
    for i in 0..parts.len() {
        let rank = |k: usize| rank(parts[k]);
        let over: Vec<usize> = (0..parts.len()).filter(|&j| rank(j) < rank(i)).collect();
        if parts[i].role == Role::Bass && !parts[i].ducks && parts[i].slots > usize::from(moves[i].low_cut.is_some()) {
            let kick = over.iter().copied().find(|&j| {
                parts[j].role == Role::Kick
                    && matches!(parts[j].from, From::Channel(_))
                    && meets(&parts[i].sound, &parts[j].sound, gain(i, moves), gain(j, moves))
            });
            moves[i].duck = kick;
        }
        if parts[i].shaped || parts[i].slots <= usize::from(moves[i].duck.is_some()) {
            continue;
        }
        let mut covered = [(0.0f32, 0usize); BANDS.len()];
        for &j in over.iter().filter(|&&j| moves[i].duck != Some(j)) {
            let by = covers(&parts[i].sound, &parts[j].sound, &means[j], gain(i, moves) / gain(j, moves));
            for (c, v) in covered.iter_mut().zip(by) {
                if v > c.0 {
                    *c = (v, j);
                }
            }
        }
        // With the bands beside it, so that a cut lands in the middle of what is covered; one alone counts nearly whole.
        let mut score: Vec<f32> = (0..BANDS.len())
            .map(|b| {
                let at = |k: usize| covered.get(k).map_or(0.0, |c| c.0);
                (0.25 * at(b.wrapping_sub(1)) + 0.5 * at(b) + 0.25 * at(b + 1)).max(0.75 * at(b))
            })
            .collect();
        let top = means[i].iter().copied().fold(0.0, f32::max);
        for _ in 0..2 {
            let open = (0..BANDS.len()).filter(|&b| covered[b].0 > 0.0 && (100.0..=10_000.0).contains(&BANDS[b]));
            let Some(b) = open.max_by(|&a, &b| score[a].total_cmp(&score[b])).filter(|&b| score[b] >= COVERS) else {
                break;
            };
            // Its own heart is only touched lightly.
            let heart = if means[i][b] > top * power(-3.0) { 0.5 } else { 1.0 };
            let by = (score[b] * 0.5 * heart).clamp(GIVES.0, GIVES.1);
            moves[i].cuts.push(Cut { freq: BANDS[b], gain: -(by * 2.0).round() / 2.0, to: covered[b].1 });
            // The next one somewhere else.
            for v in score.iter_mut().skip(b.saturating_sub(4)).take(9) {
                *v = 0.0;
            }
        }
        moves[i].cuts.sort_by(|a, b| a.freq.total_cmp(&b.freq));
    }
}

/// How many dB `a` reaches over what is needed to leave `b` heard, by band: over the looks `b` plays there, and as
/// far as the band matters to `b`. `gain` is `a`'s power against `b`'s.
fn covers(a: &Sound, b: &Sound, mean: &Bands, gain: f32) -> Bands {
    let top = mean.iter().copied().fold(0.0, f32::max);
    std::array::from_fn(|k| {
        let matters = 1.0 - (db(top) - db(mean[k])) / 15.0;
        if matters <= 0.0 || mean[k] <= 0.0 {
            return 0.0;
        }
        let there = b.looks.iter().zip(&a.looks).filter(|(y, _)| y[k] > mean[k] * 0.1);
        let (sum, n) = there.fold((0.0, 0), |(sum, n), (y, x)| {
            // As loud as it, or up to 12 dB under, a part covers another.
            (sum + (db(x[k] * gain) - db(y[k]) + 12.0).clamp(0.0, 12.0), n + 1)
        });
        if n == 0 { 0.0 } else { sum / n as f32 * matters }
    })
}

/// Whether bass `a` sounds under the hits of kick `b` often enough to be in its way.
fn meets(a: &Sound, b: &Sound, ga: f32, gb: f32) -> bool {
    let low = |s: &Bands| s.iter().zip(BANDS).filter(|(_, f)| *f < 150.0).map(|(p, _)| p).sum::<f32>();
    let top = b.looks.iter().map(low).fold(0.0, f32::max);
    let hits: Vec<bool> = (b.looks.iter().zip(&a.looks))
        .filter(|(y, _)| low(y) > top * 0.1)
        .map(|(y, x)| low(x) * ga > low(y) * gb * power(-12.0))
        .collect();
    top > 0.0 && hits.iter().filter(|x| **x).count() * 10 > hits.len() * 3
}

/// An effect with some of its knobs set, in their own units.
fn insert(kind: &EffectKind, set: &[(usize, f32)]) -> Insert {
    let n = EffectKind::ALL.iter().position(|k| k == kind).map_or(0, |k| k as u8 + 1);
    let mut ins = Insert::new(n);
    let descs = render::insert_descs(n);
    for &(i, v) in set {
        if let (Some(k), Some(d)) = (ins.knobs.get_mut(i), descs.get(i)) {
            *k = d.to_unit(v);
        }
    }
    ins
}

/// A volume and a trim that give `volume` turned by `level` dB, with `trim` there already: the trim takes only what
/// the fader has no room for.
fn turned(volume: f32, trim: f32, level: f32) -> (f32, f32) {
    let to = volume * power(level).sqrt();
    if to <= 1.0 { (to, trim) } else { (1.0, (trim + db(to * to)).min(24.0)) }
}

/// Tells `each` strip that a part of power `loud` reaches from strip `s`, how loud it is there and whether its fader
/// moves that. `own` is that strip's volume where its fader is the part's: what is sent on before it stays.
fn reached(p: &Project, s: usize, (loud, own): (f32, Option<f32>), each: &mut dyn FnMut(usize, f32, bool)) {
    let mut next = vec![(s, loud, true, own, 0)];
    while let Some((s, loud, moves, own, deep)) = next.pop() {
        let Some(st) = p.strips.get(s).filter(|_| s > 0 && deep < p.strips.len()) else { continue };
        // As it comes in, and past the fader; a part's own is in how loud it is already.
        let (dry, wet) = match own {
            Some(volume) => (loud / (volume * volume).max(1e-6), loud),
            None => (loud * power(st.trim), loud * power(st.trim) * st.volume * st.volume),
        };
        each(s, wet, moves);
        if st.output != NOWHERE {
            next.push((st.output, wet, moves, None, deep + 1));
        }
        for x in &st.sends {
            let (from, moves) = if x.pre { (dry, moves && own.is_none()) } else { (wet, moves) };
            next.push((x.to, from * x.level * x.level, moves, None, deep + 1));
        }
    }
}

/// Does `moves` to the mixer. A part whose strip is its own has that strip's fader moved; one of several on a strip
/// its channel's volume and pan. What plays straight into the master, or needs an effect to itself, gets a strip of
/// its own on the way to where it went.
pub fn apply(p: &mut Project, parts: &[Part], moves: &[Move]) {
    let Some(at) = found(parts, p) else { return };
    // How each stands before any is moved: one leaving a strip leaves it to the other.
    let stands: Vec<Part> = at.iter().map(|&from| Part::new(p, from)).collect();
    // What plays into each strip that something follows, and how loud: before it, and as it is mixed.
    let mut into: Vec<(f32, f32)> = vec![(0.0, 0.0); p.strips.len()];
    for ((x, m), now) in parts.iter().zip(moves).zip(stands) {
        let whole: f32 = x.sound.mean().iter().sum();
        // From where its fader was when it was heard, wherever it has been put since.
        let by = x.stood.moved(now.stood);
        let level = if (m.set || m.level != 0.0) && by.abs() > LEAST { m.level - by } else { m.level };
        // At its own faders' end, before what it goes on through; one that is muted by now is not there.
        let own_gain = x.stood.channel * x.stood.strip.unwrap_or(1.0);
        let there = if now.held == Some(MUTED) { 0.0 } else { whole * (own_gain / x.gain.max(1e-3)).powi(2) };
        let volume = now.stood.strip.map(|_| x.stood.volume);
        reached(p, strip_of(p, now.from), (there, volume), &mut |s, power_in, moves| {
            if let Some(to) = into.get_mut(s) {
                let at = |by: f32| if moves { power_in * power(by) } else { power_in };
                *to = (to.0 + at(by), to.1 + at(by + level));
            }
        });
        if m.is_nothing() && level == 0.0 {
            continue;
        }
        let (from, own) = (now.from, own_strip(p, now.from).filter(|_| now.stood.strip.is_some()));
        let c = match from {
            From::Channel(id) => channel(p, id),
            From::Track(_) => None,
        };
        let to = strip_of(p, from);
        let own = own.or_else(|| {
            let fits = |c: usize| turned(p.channels[c].volume, 0.0, level).1 < 1.0;
            if to > 0 && !m.makes_room() && c.is_some_and(fits) {
                return None;
            }
            let s = p.add_strip(&x.name);
            let colour = c.map_or(0, |c| p.channels[c].colour);
            (p.strips[s].volume, p.strips[s].output, p.strips[s].colour) = (1.0, to, colour);
            match from {
                From::Track(t) => p.track_mut(t).strip = s,
                From::Channel(_) => c.into_iter().for_each(|c| p.channels[c].strip = s),
            }
            Some(s)
        });
        match (own, c) {
            (Some(s), _) => {
                let st = &mut p.strips[s];
                (st.volume, st.trim) = turned(st.volume, st.trim, level);
                st.pan = m.pan.unwrap_or(st.pan);
            }
            (None, Some(c)) => {
                let ch = &mut p.channels[c];
                ch.volume = turned(ch.volume, 0.0, level).0;
                ch.pan = m.pan.unwrap_or(ch.pan);
            }
            (None, None) => {}
        }
        let Some(s) = own else { continue };
        let key = m.duck.and_then(|j| match parts.get(j)?.from {
            From::Channel(id) => channel(p, id),
            From::Track(_) => None,
        });
        let knobs: Vec<(usize, f32)> = equalizer(m).into_iter().enumerate().collect();
        let eq = (m.low_cut.is_some() || !m.cuts.is_empty()).then(|| insert(&EffectKind::Eq, &knobs));
        // The key is the kick before its faders.
        let from = m.duck.and_then(|j| parts.get(j)).map_or(0.0, |k| 2.0 * db(k.sound.top() / k.gain.max(1e-3)));
        let knobs = [(0, DUCK), (2, DUCK_BACK), (3, (from + DUCK_FROM).clamp(-60.0, -6.0))];
        let duck = key.map(|key| Insert { key: Some(Ear::Channel(key)), ..insert(&EffectKind::Duck, &knobs) });
        // After what the strip has already; when its last slot is taken, in those left free before.
        let slots = &mut p.strips[s].inserts;
        let next = slots.iter().rposition(|i| !i.is_empty()).map_or(0, |k| k + 1);
        let new: Vec<Insert> = eq.into_iter().chain(duck).collect();
        let from = if slots.len() - next < new.len() { 0 } else { next };
        slots[from..].iter_mut().filter(|x| x.is_empty()).zip(new).for_each(|(slot, ins)| *slot = ins);
    }
    // What follows how loud a strip is goes by its new level.
    for f in p.strips.iter_mut().flat_map(|x| &mut x.followers) {
        let super::Ear::Strip(s) = f.from else { continue };
        if let Some((was, is)) = into.get(s).filter(|x| x.0 > 0.0) {
            let by = db(is / was);
            (f.quiet, f.loud) = ((f.quiet + by).clamp(-80.0, 0.0), (f.loud + by).clamp(-80.0, 6.0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Note, PPQ, Pattern};
    use super::*;
    use djsugar_studio::loudness::{Report, measure};

    const ALL: Jobs = Jobs { levels: true, pan: true, room: true };

    /// Two bars: the usual drums, a bass on the kick's own steps, a lead and chords in the lead's octave, all but
    /// the drums straight into the master and all far off their levels.
    fn song() -> Project {
        let mut p = Project::default();
        p.patterns[0] = Pattern::new("All".into(), p.channels.len(), 32);
        let saw = Voice::Synth { wave: 1, attack: 5, release: 120, glide: 0 };
        let lead = p.add_channel("Lead", saw.clone());
        let chords = p.add_channel("Chords", saw.clone());
        let stabs = p.add_channel("Stabs", saw);
        let pat = &mut p.patterns[0];
        for i in (0..32).step_by(4) {
            pat.steps[0][i] = 110;
            pat.steps[2][i + 2] = 100;
            pat.notes[4].push(Note::new(i as u32 * STEP, PPQ, 33, 110));
        }
        for i in (4..32).step_by(8) {
            pat.steps[1][i] = 110;
        }
        for (k, key) in [72, 74, 76, 79].into_iter().enumerate() {
            pat.notes[lead].push(Note::new(k as u32 * 2 * PPQ, 2 * PPQ, key, 90));
        }
        for key in [60, 64, 67, 72] {
            pat.notes[chords].push(Note::new(0, 8 * PPQ, key, 120));
            pat.notes[stabs].push(Note::new(PPQ, PPQ, key, 100));
        }
        p.clips = vec![Clip::new(0, 0, 64, Kind::Pattern(0))];
        p.channels[2].volume = 1.0;
        p.channels[lead].volume = 0.1;
        p.channels[chords].volume = 0.9;
        p
    }

    fn heard(p: &Project) -> Vec<Part> {
        listen(p, What::Song, &Watch::default()).expect("not stopped")
    }

    fn at(parts: &[Part], name: &str) -> usize {
        parts.iter().position(|x| x.name == name).unwrap_or_else(|| panic!("{name} is heard"))
    }

    /// Each part's loudness as it reaches the master.
    fn levels(parts: &[Part]) -> Vec<f32> {
        let ear = heard::ear(render::RATE as f32);
        let one = |x: &Part| -> Vec<f32> {
            x.sound.looks.iter().map(|b| b.iter().zip(&ear).map(|(p, e)| p * e).sum()).collect()
        };
        parts.iter().map(|x| heard::loudness(&one(x))).collect()
    }

    fn whole(p: &Project) -> Report {
        let out = render::render(p, What::Song, render::RATE);
        let (l, r): (Vec<f32>, Vec<f32>) = out.as_chunks::<2>().0.iter().map(|f| (f[0], f[1])).unzip();
        measure(&l, &r, render::RATE as f32)
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn a_song_is_mixed_with_every_part_at_its_level_and_room_for_the_lead() {
        let mut p = song();
        // One heard alone meanwhile is mixed among all the others.
        p.channels[0].solo = true;
        let parts = heard(&p);
        p.channels[0].solo = false;
        let role = |n: &str| parts[at(&parts, n)].role;
        assert_eq!(parts.len(), 7, "the clap plays nothing: {:?}", parts.iter().map(|x| &x.name).collect::<Vec<_>>());
        assert_eq!([role("Kick"), role("Hat"), role("Bass")], [Role::Kick, Role::Hat, Role::Bass]);
        assert_eq!([role("Lead"), role("Chords"), role("Stabs")], [Role::Lead, Role::Chords, Role::Chords]);
        let moves = plan(&parts, ALL);
        let (lead, chords, hat) = (at(&parts, "Lead"), at(&parts, "Chords"), at(&parts, "Hat"));
        assert!(moves[lead].level > 3.0 && moves[hat].level < -3.0, "{moves:?}");
        assert!(moves[lead].cuts.is_empty(), "nothing matters more: {:?}", moves[lead]);
        assert_eq!(moves[at(&parts, "Bass")].duck, Some(at(&parts, "Kick")));
        let pans: Vec<f32> = [chords, at(&parts, "Stabs"), hat].iter().filter_map(|&i| moves[i].pan).collect();
        assert_eq!(pans.len(), 3);
        assert!(pans[0] * pans[1] < 0.0, "two that sound alike stand apart: {pans:?}");
        assert!(moves[lead].pan.is_none() && moves[at(&parts, "Kick")].pan.is_none(), "these stay in the middle");

        let before = whole(&p);
        apply(&mut p, &parts, &moves);
        let after = whole(&p);
        assert!(after.true_peak < -3.0, "there is headroom: {after:?}");
        assert!(after.integrated <= before.integrated + 1.0, "{} from {}", after.integrated, before.integrated);
        // Heard again, every part stands where its role puts it beside the lead.
        let again = heard(&p);
        let got = levels(&again);
        let lead = at(&again, "Lead");
        for (i, x) in again.iter().enumerate() {
            let same = again.iter().filter(|y| y.role == x.role).count() as f32;
            let want = x.role.level() - 1.5 * same.log2() - Role::Lead.level();
            assert!((got[i] - got[lead] - want).abs() < 2.0, "{}: {} for {want}", x.name, got[i] - got[lead]);
        }
        // A second time there is next to nothing left to do.
        let more = plan(&again, ALL);
        assert!(more.iter().all(|m| m.level.abs() < 2.0 && m.pan.is_none() && !m.makes_room()), "{more:?}");
    }

    /// A part that sounds the same all along: `level` dB in each band from the first Hz to the second, 60 less beside.
    fn steady(role: Role, level: f32, (from, to): (f32, f32)) -> Part {
        let look = BANDS.map(|f| power(if (from..=to).contains(&f) { level } else { level - 60.0 }));
        let p = Project::default();
        let mut part = Part::new(&p, From::Channel(p.engine_ids().0[0]));
        (part.role, part.slots) = (role, SLOTS);
        part.sound = Sound { looks: vec![look; 40], peaks: vec![0.1; 40], sides: [1.0; 2] };
        part
    }

    #[test]
    fn room_is_made_where_a_part_covers_one_that_matters_more() {
        let room = Jobs { levels: false, pan: false, room: true };
        let voice = steady(Role::Voice, -20.0, (1000.0, 2500.0));
        let pad = steady(Role::Pad, -20.0, (200.0, 4000.0));
        let bass = steady(Role::Bass, -20.0, (40.0, 100.0));
        let moves = plan(&[pad.clone(), voice.clone(), bass.clone()], room);
        let cuts = &moves[0].cuts;
        assert!(cuts.iter().any(|c| c.to == 1 && (900.0..2600.0).contains(&c.freq) && c.gain < -1.0), "{cuts:?}");
        assert!(moves[0].low_cut.is_none(), "nothing of the pad is down there");
        assert!(moves[1].is_nothing() && moves[2].is_nothing(), "{moves:?}");
        // Covered under the lowest bell only, it is not cut beside it for nobody.
        let deep = [steady(Role::Bass, -20.0, (80.0, 80.0)), steady(Role::Kick, -20.0, (80.0, 80.0))];
        assert!(plan(&deep, room)[0].cuts.is_empty());
        // Its fader pulled down since, with the levels left alone, it covers nothing either.
        let mut down = pad.clone();
        down.since = -25.0;
        let moves = plan(&[down, voice.clone(), bass.clone()], room);
        assert!(moves[0].cuts.is_empty() && moves[0].level == 0.0, "{:?}", moves[0]);
        // Far under it, it covers nothing; its rumble under a bass goes.
        let mut quiet = steady(Role::Pad, -45.0, (200.0, 4000.0));
        quiet.sound.looks.iter_mut().for_each(|b| b[3] = power(-40.0));
        let moves = plan(&[quiet, voice, bass], room);
        assert!(moves[0].cuts.is_empty() && moves[0].low_cut.is_none(), "{:?}", moves[0]);
        let mut rumble = pad;
        rumble.sound.looks.iter_mut().for_each(|b| b[1] = power(-39.0));
        let moves = plan(&[rumble, steady(Role::Bass, -20.0, (40.0, 100.0))], room);
        assert_eq!(moves[0].low_cut, Some(150.0), "under its lowest note");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn it_leaves_what_is_ridden_or_muted_alone() {
        let mut p = song();
        let lead = p.channels.iter().position(|c| c.name == "Lead").unwrap();
        let ride = ParamId::new(lead as u16, Slot::Source, CHANNEL_VOLUME);
        p.clips.push(Clip::new(
            1,
            0,
            16,
            Kind::Automation { param: ride, points: vec![super::super::Point::new(0.0, 0.5)] },
        ));
        p.channels[1].mute = true;
        (p.channels[2].pan, p.strips[2].inserts[0]) = (-0.5, insert(&EffectKind::Eq, &[(0, 40.0)]));
        let was = p.clone();
        let parts = heard(&p);
        assert!(!parts.iter().any(|x| x.name == "Snare"), "muted, it is not mixed");
        let moves = plan(&parts, ALL);
        assert_eq!(moves[at(&parts, "Lead")].level, 0.0);
        assert_eq!(moves[at(&parts, "Hat")].pan, None, "it has its place");
        let bass = &moves[at(&parts, "Bass")];
        assert!(bass.cuts.is_empty() && bass.low_cut.is_none(), "its equalizer is somebody's: {bass:?}");
        apply(&mut p, &parts, &moves);
        assert_ne!(p.strips, was.strips);
        assert_eq!((&p.clips, &p.patterns), (&was.clips, &was.patterns), "only the mixer is moved");
        // Only what is asked for.
        let only = plan(&parts, Jobs { levels: false, pan: true, room: false });
        assert!(only.iter().all(|m| m.level == 0.0 && !m.makes_room()) && only.iter().any(|m| m.pan.is_some()));
        let stop = Watch::default();
        stop.stop.store(true, Ordering::Relaxed);
        assert!(listen(&p, What::Song, &stop).is_none());
    }

    #[test]
    fn a_part_gets_a_strip_of_its_own_only_when_it_needs_one() {
        let mut p = song();
        let ids = p.engine_ids().0;
        let part = |c: usize| Part::new(&p, From::Channel(ids[c]));
        let parts = [part(0), part(2), part(4), part(5)];
        let up = |level| Move { level, ..Move::default() };
        let cut = Move { cuts: vec![Cut { freq: 400.0, gain: -3.0, to: 3 }], ..Move::default() };
        let n = p.strips.len();
        apply(&mut p, &parts, &[up(-6.0), cut, up(-6.0), up(20.0)]);
        assert!(
            (p.channels[0].volume - 0.4).abs() < 0.01 && p.channels[0].strip == 1,
            "one of the drums: its own knob"
        );
        assert_eq!((p.channels[2].strip, p.strips[n].output, p.strips[n].name.as_str()), (n, 1, "Hat"));
        assert_eq!(super::super::insert_name(p.strips[n].inserts[0].kind), "EQ");
        assert!((p.strips[2].volume - 0.4).abs() < 0.01 && p.channels[4].volume == 0.7, "the bass's strip is its own");
        let lead = &p.strips[p.channels[5].strip];
        assert_eq!((lead.name.as_str(), lead.volume, lead.output), ("Lead", 1.0, 0));
        assert!((lead.trim - 20.0).abs() < 0.1, "past the fader's top the trim takes over");
    }

    #[test]
    fn a_part_too_quiet_to_measure_leaves_the_others_their_levels() {
        let voice = steady(Role::Voice, -20.0, (1000.0, 2500.0));
        let pad = steady(Role::Pad, -20.0, (200.0, 4000.0));
        let click = steady(Role::Hat, -90.0, (5000.0, 9000.0));
        let moves = plan(&[voice, pad, click], ALL);
        assert!(moves.iter().all(|m| m.level.is_finite()), "{moves:?}");
        assert!(moves[2].level == 0.0 && moves[1].level < moves[0].level, "{moves:?}");
    }

    #[test]
    fn the_rest_go_about_a_voice_that_is_ridden_and_no_compressor_is_driven() {
        let mut voice = steady(Role::Voice, -20.0, (1000.0, 2500.0));
        voice.held = Some(AUTOMATED);
        let pad = steady(Role::Pad, -36.0, (200.0, 4000.0));
        let levels = Jobs { levels: true, pan: false, room: false };
        let parts = [voice, pad];
        let moves = plan(&parts, levels);
        let ear = heard::ear(render::RATE as f32);
        let loud = |i: usize| {
            let x: Vec<f32> =
                parts[i].sound.looks.iter().map(|b| b.iter().zip(&ear).map(|(p, e)| p * e).sum()).collect();
            heard::loudness(&x) + moves[i].level
        };
        assert!(moves[0].level == 0.0 && (loud(1) - loud(0) + 10.0).abs() < 0.1, "{} and {}", loud(0), loud(1));
        // Drums that are ridden and go over the top by themselves do not bury the voice.
        let mut drums = steady(Role::Drums, -10.0, (40.0, 8000.0));
        (drums.held, drums.sound.peaks) = (Some(AUTOMATED), vec![1.4; 40]);
        let moves = plan(&[drums, steady(Role::Voice, -20.0, (1000.0, 2500.0))], levels);
        assert!(moves[1].level > -3.0, "{moves:?}");
        // Nor does a plugin with outputs of its own, of which one is heard: what is free stays as loud as it was.
        let mut kit = steady(Role::Drums, -14.0, (40.0, 8000.0));
        kit.held = Some("Has several outputs of its own");
        let moves = plan(&[kit, steady(Role::Chords, -30.0, (300.0, 900.0))], levels);
        assert!(moves[1].level.abs() < 0.5, "{moves:?}");
        // A riser that is ridden says nothing of how loud the song is.
        let mut riser = steady(Role::Effect, -20.0, (1000.0, 4000.0));
        riser.held = Some(AUTOMATED);
        let song = [riser, steady(Role::Voice, -20.0, (1000.0, 2500.0)), steady(Role::Pad, -20.0, (200.0, 4000.0))];
        let moves = plan(&song, levels);
        assert!(moves[1].level < 8.0, "11 dB over the riser it would be: {moves:?}");
        // A lead into a compressor goes up no further than its fader: the others come down to it.
        let mut lead = steady(Role::Lead, -40.0, (1000.0, 2500.0));
        lead.driven = Some(2.0);
        let moves = plan(&[lead, steady(Role::Chords, -20.0, (300.0, 900.0))], levels);
        assert!(moves[0].level <= 2.0 && moves[1].level < -10.0, "{moves:?}");
    }

    #[test]
    fn a_part_of_one_verse_is_held_all_the_same() {
        let mut bass = steady(Role::Pad, -20.0, (40.0, 100.0)).sound;
        bass.looks.resize(43 * 12, [1e-12; BANDS.len()]);
        assert_eq!(by_ear(&bass, false), Role::Bass);
        let mut kick = bass;
        kick.looks.iter_mut().enumerate().filter(|(i, _)| i % 10 > 1).for_each(|(_, b)| *b = [1e-12; BANDS.len()]);
        assert_eq!(by_ear(&kick, false), Role::Kick);
    }

    #[test]
    fn a_part_goes_to_the_side_that_is_free_and_a_bass_dips_under_a_soft_kick() {
        let mut lead = steady(Role::Lead, -20.0, (1000.0, 2500.0));
        (lead.placed, lead.sound.sides) = (true, [0.01, 1.0]);
        let chords = steady(Role::Chords, -20.0, (300.0, 2000.0));
        assert_eq!(plan(&[lead.clone(), chords.clone()], ALL)[1].pan, Some(-0.3), "the lead has the right");
        // Panned to the left since, or muted, it leaves the right.
        lead.pans.1 = -1.7;
        assert_eq!(plan(&[lead.clone(), chords.clone()], ALL)[1].pan, Some(0.3));
        // One heard hard over and centred since is in the middle.
        lead.sound.sides = [1e-6, 1.0];
        lead.pans = (1.0, 0.0);
        assert!(lead.leans().abs() < 0.1);
        lead.held = Some(MUTED);
        let moves = plan(&[lead, chords.clone(), chords], ALL);
        assert!(moves[0].is_nothing() && moves[1].cuts.is_empty() && moves[2].cuts.is_empty(), "{moves:?}");
        // A kick recorded far down and lifted by its trim is heard far down by what ducks under it.
        let p = Project::default();
        let mut kick = Part::new(&p, From::Channel(p.engine_ids().0[0]));
        kick.sound = steady(Role::Kick, -20.0, (40.0, 100.0)).sound;
        (kick.role, kick.gain) = (Role::Kick, 10.0);
        let mut bass = Part::new(&p, From::Channel(p.engine_ids().0[4]));
        (bass.role, bass.sound) = (Role::Bass, kick.sound.clone());
        let mut to = p.clone();
        let parts = [kick, bass];
        apply(&mut to, &parts, &plan(&parts, ALL));
        let duck =
            to.strips[2].inserts.iter().find(|x| x.key == Some(Ear::Channel(0))).expect("a duck keyed by the kick");
        let from = render::insert_descs(duck.kind)[3].from_unit(duck.knobs[3]);
        assert!((from + 60.0).abs() < 5.0, "from under its hits at -40 dB: {from}");
    }

    #[test]
    fn a_part_is_found_where_it_went_and_not_taken_for_another() {
        let mut p = Project::default();
        for (t, name) in [(2, "vocals"), (3, "guitar")] {
            p.clips.push(Clip::new(t, 0, 16, Kind::Audio(format!("/s/{name}.wav").into())));
        }
        let parts = [Part::new(&p, From::Track(2)), Part::new(&p, From::Channel(p.engine_ids().0[4]))];
        p.clips.iter_mut().filter(|c| c.track > 1).for_each(|c| c.track = 5 - c.track);
        let at = found(&parts, &p).expect("both are there");
        assert_eq!(at, [From::Track(3), parts[1].from], "the two tracks changed places");
        let up = Move { level: -6.0, ..Move::default() };
        apply(&mut p, &parts, &[up.clone(), up]);
        assert_eq!((p.strips[p.track(3).strip].name.as_str(), p.track(2).strip), ("vocals", 0));
        // Its fader moved meanwhile, a part still ends where the mix wants it.
        let bass = p.strips[2].volume;
        let bass_was = Project::default().strips[2].volume;
        let mut q = Project::default();
        q.strips[2].volume = 0.2;
        apply(&mut q, &parts[1..], &[Move { level: -6.0, ..Move::default() }]);
        assert!((q.strips[2].volume - bass).abs() < 1e-3, "{} for {bass}", q.strips[2].volume);
        let mut other = p.clone();
        other.channels[4].sound = Voice::Drum(5);
        assert!(found(&parts, &other).is_none(), "one plays something else");
        // One that was right goes back to where it was right.
        let mut q = Project::default();
        q.strips[2].volume = 0.2;
        apply(&mut q, &parts[1..], &[Move { set: true, ..Move::default() }]);
        assert!((q.strips[2].volume - bass_was).abs() < 1e-3, "{}", q.strips[2].volume);
        // Its only clip muted, a recording is not heard; a strip that automation lets through is.
        let mut r = Project::default();
        r.clips.push(Clip::new(3, 0, 16, Kind::Audio("/s/vocals.wav".into())));
        assert_ne!(Part::new(&r, From::Track(3)).held, Some(MUTED));
        r.clips[1].mute = true;
        assert_eq!(Part::new(&r, From::Track(3)).held, Some(MUTED));
        r.strips[2].mute = true;
        assert!(reach(&r, 2) == 0.0);
        let points = vec![super::super::Point::new(0.0, 1.0), super::super::Point::new(0.5, 0.0)];
        let param = ParamId::new(2, Slot::Strip, STRIP_MUTE);
        r.clips.push(Clip::new(4, 0, 16, Kind::Automation { param, points }));
        assert!(reach(&r, 2) > 0.0);
        // Silenced only from some way in, it is heard until then.
        for c in &mut r.clips[2..] {
            c.at = 32;
            if let Kind::Automation { points, .. } = &mut c.kind {
                points.iter_mut().for_each(|q| q.level = 1.0);
            }
        }
        assert!(reach(&r, 2) == 0.0, "muted before it too");
        r.strips[2].mute = false;
        assert!(reach(&r, 2) > 0.0);
        // The strip it goes on through turned down, a part is asked for as much more.
        let mut q = Project::default();
        let mut drums = [Part::new(&q, From::Channel(q.engine_ids().0[0]))];
        drums[0].sound = steady(Role::Kick, -20.0, (40.0, 100.0)).sound;
        q.strips[1].volume = 0.4;
        assert!(look_again(&mut drums, &q) && !look_again(&mut drums, &q));
        assert!((drums[0].sound.top() - 0.05).abs() < 1e-3, "{}", drums[0].sound.top());
        // A voice that is held is as loud as its fader leaves it by now.
        let mut q = Project::default();
        let ride = Kind::Automation {
            param: knob_of(&q, q.engine_ids().0[4]),
            points: vec![super::super::Point::new(0.0, 0.5)],
        };
        q.clips.push(Clip::new(1, 0, 16, ride));
        let mut held = [Part::new(&q, From::Channel(q.engine_ids().0[4]))];
        held[0].sound = steady(Role::Voice, -20.0, (1000.0, 2500.0)).sound;
        q.strips[2].volume = 0.4;
        assert!(look_again(&mut held, &q) && !look_again(&mut held, &q));
        assert!((held[0].sound.top() - 0.05).abs() < 1e-3, "{}", held[0].sound.top());
        // What listens to a strip hears it as it did.
        let mut q = Project::default();
        let mut pad = super::super::Follow::new(super::super::Ear::Strip(2), Slot::Strip, STRIP_GAIN, 0.8, 0.2);
        (pad.quiet, pad.loud) = (-30.0, -12.0);
        q.strips[3].followers.push(pad.clone());
        let mut bass = parts[1..].to_vec();
        bass[0].sound = steady(Role::Bass, -20.0, (40.0, 100.0)).sound;
        apply(&mut q, &bass, &[Move { level: -10.0, ..Move::default() }]);
        let f = &q.strips[3].followers[0];
        assert!((f.quiet + 40.0).abs() < 0.01 && (f.loud + 22.0).abs() < 0.01, "{f:?}");
        // So for a strip that several share, by what they come to together.
        let mut q = Project::default();
        (pad.from, pad.quiet) = (super::super::Ear::Strip(1), -30.0);
        q.strips[3].followers.push(pad.clone());
        let mut drums = [0, 1].map(|c| Part::new(&q, From::Channel(q.engine_ids().0[c])));
        drums.iter_mut().for_each(|x| x.sound = bass[0].sound.clone());
        apply(&mut q, &drums, &[Move { level: -10.0, ..Move::default() }, Move::default()]);
        let by = db((1.0 + 0.1) / 2.0);
        assert!((q.strips[3].followers[0].quiet + 30.0 - by).abs() < 0.01, "{:?}", q.strips[3].followers[0]);
        // A fader moved since counts from where it is, and a strip reached by a send only hears that; one sent to
        // before the fader hears no change.
        for (pre, down, want) in [(false, 1.0, -40.0), (false, 0.1, -20.0), (true, 1.0, -30.0)] {
            let mut q = Project::default();
            q.strips[2].sends = vec![super::super::SendTo { to: 1, level: 0.5, pre }];
            q.strips[3].followers.push(pad.clone());
            q.strips[2].volume *= down;
            apply(&mut q, &bass, &[Move { level: -10.0, ..Move::default() }]);
            let f = &q.strips[3].followers[0];
            assert!((f.quiet - want).abs() < 0.05, "{pre} {down}: {f:?}");
        }
        // Pulled all the way down and up again, its fader's room is what it is by then.
        let mut q = Project::default();
        q.strips[2].inserts[0] = insert(&EffectKind::Compressor, &[]);
        let mut bass = [Part::new(&q, From::Channel(q.engine_ids().0[4]))];
        for (volume, held) in [(0.0, true), (0.5, false)] {
            q.strips[2].volume = volume;
            assert!(look_again(&mut bass, &q) && bass[0].held.is_some() == held);
        }
        assert!(bass[0].driven.is_some_and(|d| (d - 6.02).abs() < 0.01), "{:?}", bass[0].driven);
        assert!(melody(&q, 0), "steps are single notes");
        assert!(cast(&q, What::Pattern(7)).is_empty(), "a pattern that is gone plays nothing");
        // A strip another came onto since is no fader moved.
        let mut q = Project::default();
        q.channels[3].strip = 2;
        apply(&mut q, &parts[1..], &[Move { level: -6.0206, ..Move::default() }]);
        assert!(
            (q.channels[4].volume - 0.35).abs() < 1e-3 && q.strips[2].volume == bass_was,
            "{}",
            q.channels[4].volume
        );
        // What is put on a part once it was heard is planned about: a fader moved alone changes nothing.
        let mut since = parts[1..].to_vec();
        let mut q = Project::default();
        q.strips[2].volume = 0.3;
        assert!(!look_again(&mut since, &q));
        (q.strips[2].pan, q.strips[2].inserts[0]) = (-0.8, insert(&EffectKind::Tilt, &[]));
        q.strips[2].inserts[1] = insert(&EffectKind::Compressor, &[]);
        assert!(look_again(&mut since, &q) && !look_again(&mut since, &q));
        assert!(since[0].placed && since[0].shaped && since[0].slots == SLOTS - 2);
        assert!(
            since[0].driven.is_some_and(|d| (d - 1.94).abs() < 0.01),
            "from where it was heard: {:?}",
            since[0].driven
        );
        let ride = ParamId::new(2, Slot::Strip, STRIP_GAIN);
        let points = vec![super::super::Point::new(0.0, 0.5)];
        q.clips.push(Clip::new(1, 0, 16, Kind::Automation { param: ride, points }));
        assert!(look_again(&mut since, &q) && since[0].held == Some(AUTOMATED));
        q.strips[2].volume = 0.0;
        q.clips.pop();
        assert!(look_again(&mut since, &q) && since[0].held == Some(MUTED));
        q = Project::default();
        let points = vec![super::super::Point::new(0.0, 0.5)];
        let ride = ParamId::new(2, Slot::Strip, STRIP_TRIM);
        q.clips.push(Clip::new(1, 0, 16, Kind::Automation { param: ride, points }));
        assert!(look_again(&mut since, &q) && since[0].driven.is_some() && since[0].held.is_none());
        // Of two on one strip, the first leaving it for an effect leaves the other's level right.
        let mut q = Project::default();
        q.channels.iter_mut().skip(2).for_each(|c| c.strip = 3);
        let ids = q.engine_ids().0;
        let pair = [Part::new(&q, From::Channel(ids[0])), Part::new(&q, From::Channel(ids[1]))];
        let cut = Move { low_cut: Some(90.0), ..Move::default() };
        apply(&mut q, &pair, &[cut, Move { level: -6.0206, ..Move::default() }]);
        assert!((q.channels[1].volume - 0.4).abs() < 1e-3 && q.strips[1].volume == 0.8, "{}", q.channels[1].volume);
        // Two tracks of one file: the one that is left is not taken for both.
        let two = |t| Clip::new(t, 0, 16, Kind::Audio("/s/loop.wav".into()));
        p.clips = vec![two(0), two(1)];
        let parts = [Part::new(&p, From::Track(0)), Part::new(&p, From::Track(1))];
        p.clips[0].track = 5;
        assert_eq!(found(&parts, &p), Some(vec![From::Track(5), From::Track(1)]));
        p.clips.remove(0);
        assert_eq!(found(&parts, &p), None);
        // A track put in over the two: each is told by where its clip starts.
        let later = Clip::new(1, 32, 16, Kind::Audio("/s/loop.wav".into()));
        p.clips = vec![two(0), later];
        let parts = [Part::new(&p, From::Track(0)), Part::new(&p, From::Track(1))];
        p.clips.iter_mut().for_each(|c| c.track += 1);
        assert_eq!(found(&parts, &p), Some(vec![From::Track(1), From::Track(2)]));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn what_its_fader_does_not_move_is_left_and_says_so() {
        let mut p = Project::default();
        let ids = p.engine_ids().0;
        let part = |p: &Project| Part::new(p, From::Channel(ids[4]));
        assert_eq!(part(&p).held, None);
        p.strips[2].sends = vec![super::super::SendTo { to: 3, level: 1.0, pre: true }];
        p.strips[2].output = NOWHERE;
        assert_eq!(part(&p).held, Some("Heard before its fader"));
        // With the fader down it is heard all the same.
        let mut q = song();
        q.strips[2].sends = p.strips[2].sends.clone();
        (q.strips[2].output, q.strips[2].volume) = (NOWHERE, 0.0);
        assert!(heard(&q).iter().any(|x| x.name == "Bass" && x.held == Some(PAST)));
        p.channels[4].outputs = vec![3];
        assert_eq!(part(&p).held, Some("Has several outputs of its own"));
        p.channels[4].outputs = vec![2];
        assert!(part(&p).held.is_some(), "on its own strip or another's");
        // Into a strip with a compressor, or on through one, it is not made louder.
        let mut q = Project::default();
        let part = |q: &Project, c: usize| Part::new(q, From::Channel(q.engine_ids().0[c])).driven;
        assert_eq!((part(&q, 0), part(&q, 4)), (None, None));
        q.strips[1].inserts[0] = insert(&EffectKind::Compressor, &[]);
        assert_eq!((part(&q, 0), part(&q, 4)), (Some(0.0), None));
        q.strips[2].inserts[0] = insert(&EffectKind::Duck, &[]);
        assert_eq!(part(&q, 4), None, "its own duck from the last time is no compressor");
        q.strips[2].output = 1;
        assert_eq!(part(&q, 4), Some(0.0));
        (q.strips[2].output, q.strips[2].inserts[0]) = (0, insert(&EffectKind::Compressor, &[]));
        assert!(part(&q, 4).is_some_and(|d| (d - 1.94).abs() < 0.01), "{:?}", part(&q, 4));
        // Into one its fader does not go through, however that is moved: the limit is where it was heard.
        let mut q = Project::default();
        q.strips[1].inserts[0] = insert(&EffectKind::Compressor, &[]);
        q.strips[1].pan = -0.5;
        let mut kick = [Part::new(&q, From::Channel(ids[0]))];
        assert!(kick[0].placed && kick[0].pans == (0.0, -0.5), "its strip stands to the left");
        q.channels[0].volume = 0.2;
        assert!(!look_again(&mut kick, &q) && kick[0].driven == Some(0.0));
        // A fader at nothing that a ride brings up is heard as loud as it gets.
        p.channels[0].volume = 0.0;
        assert!(!sources(&p, &p.clips).contains(&From::Channel(ids[0])));
        let points = vec![super::super::Point::new(0.0, 0.0), super::super::Point::new(1.0, 0.5)];
        p.clips.push(Clip::new(1, 0, 16, Kind::Automation { param: knob_of(&p, ids[0]), points }));
        assert!(sources(&p, &p.clips).contains(&From::Channel(ids[0])));
        let kick = Part::new(&p, From::Channel(ids[0]));
        assert!((kick.gain - 0.5 * 0.8).abs() < 1e-3 && kick.held == Some(AUTOMATED), "{}", kick.gain);
    }

    #[test]
    fn effects_go_in_the_slots_there_are_and_are_not_promised_without() {
        let mut p = Project::default();
        let last = SLOTS - 1;
        p.strips[2].inserts[last] = insert(&EffectKind::Compressor, &[]);
        let bass = Part::new(&p, From::Channel(p.engine_ids().0[4]));
        assert_eq!(bass.slots, last);
        let cut = Move { low_cut: Some(90.0), ..Move::default() };
        apply(&mut p, std::slice::from_ref(&bass), &[cut]);
        assert_eq!(super::super::insert_name(p.strips[2].inserts[0].kind), "EQ");
        assert!(Part::new(&p, bass.from).shaped);
        p.strips[2].fx_off = true;
        let mut off = Part::new(&p, bass.from);
        (off.shaped, off.role) = (false, Role::Pad);
        off.sound = steady(Role::Pad, -20.0, (200.0, 4000.0)).sound;
        let moves = plan(&[off, steady(Role::Voice, -20.0, (1000.0, 2500.0))], ALL);
        assert!(!moves[0].makes_room(), "{:?}", moves[0]);
    }

    #[test]
    fn names_and_sounds_say_what_a_part_does() {
        for (name, role) in [
            ("Main Vox", Role::Voice),
            ("Lead Vox", Role::Voice),
            ("piano 2", Role::Chords),
            ("BD_03", Role::Kick),
            ("Clap", Role::Snare),
            ("shaker loop", Role::Perc),
            ("Song - drums", Role::Drums),
            ("Beat It - vocals", Role::Voice),
            ("Beat It - bass", Role::Bass),
            ("Michael - Beat It vocals", Role::Voice),
            ("All About That Bass other", Role::Chords),
            ("Drums - take 2", Role::Drums),
            ("Sub bass", Role::Bass),
            ("Riser", Role::Effect),
            ("no_vocals", Role::Drums),
            ("Song (Instrumental)", Role::Drums),
            ("Verse piano", Role::Chords),
            ("Verse 2", Role::Voice),
            ("Kick Drum 01", Role::Kick),
            ("Bass Drum", Role::Kick),
            ("Bass guitar", Role::Bass),
            ("808 kit", Role::Drums),
            ("Steel drum", Role::Drums),
        ] {
            assert_eq!(named(name), Some(role), "{name}");
        }
        assert_eq!(named("Channel 9"), None);
        assert_eq!(sounded(&Voice::Bass808), Some(Role::Bass));
    }

    #[test]
    fn a_long_song_is_heard_where_its_parts_play() {
        // Part 0 plays all along, part 1 only near the end.
        let plays = |i: usize, a: i64, _: i64| i == 0 || a >= 390;
        let got = stretches(400, 1, 2, plays);
        assert_eq!(got.len(), STRETCHES);
        assert!(got.iter().filter(|s| s.0 >= 390).count() >= 2, "{got:?}");
        assert!(got.windows(2).all(|w| w[0].1 <= w[1].0), "in order, none twice: {got:?}");
        assert!(stretches(400, 1, 1, |_, _, _| false).is_empty());
        // Twenty parts with a place each of their own are all heard.
        let got = stretches(400, 1, 20, |i, a, _| a / 4 == i as i64 * 5);
        assert_eq!(got.len(), 20);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound rendered and listened to")]
    fn a_recorded_track_is_mixed_on_a_strip_of_its_own() {
        let mut p = song();
        let mut alone = song();
        alone.channels.iter_mut().for_each(|c| c.mute = c.name != "Lead");
        let path = std::env::temp_dir().join(format!("create-balance-{}.wav", std::process::id()));
        let sound = render::render(&alone, What::Song, render::RATE);
        std::fs::write(&path, crate::sounds::wav(2, render::RATE, &sound)).unwrap();
        p.channels.iter_mut().find(|c| c.name == "Lead").unwrap().mute = true;
        p.clips.push(Clip::new(3, 0, 64, Kind::Audio(path.clone())));
        p.track_mut(3).name = "Vocals".into();
        let parts = heard(&p);
        let voice = at(&parts, "Vocals");
        assert_eq!((parts[voice].from, parts[voice].role), (From::Track(3), Role::Voice));
        let moves = plan(&parts, ALL);
        assert!(moves[voice].level > 6.0, "recorded far too low: {:?}", moves[voice]);
        apply(&mut p, &parts, &moves);
        let strip = &p.strips[p.track(3).strip];
        assert_eq!((strip.name.as_str(), strip.output), ("Vocals", 0));
        let again = heard(&p);
        let got = levels(&again);
        let kick = got[at(&again, "Kick")];
        assert!((got[at(&again, "Vocals")] - kick - 3.0).abs() < 2.0, "{got:?}");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    #[ignore = "measures how long a song takes"]
    fn a_long_song_is_heard_in_seconds() {
        let mut p = song();
        for _ in 0..3 {
            for c in 0..p.channels.len().min(8) {
                p.clone_channel(c);
            }
        }
        p.clips = (0..64).map(|k| Clip::new(0, k * 32, 32, Kind::Pattern(0))).collect();
        let from = std::time::Instant::now();
        let parts = heard(&p);
        let heard = from.elapsed();
        let moves = plan(&parts, ALL);
        println!(
            "{} parts of {} steps: {heard:?}, planned in {:?}",
            parts.len(),
            p.song_steps(),
            from.elapsed() - heard
        );
        assert_eq!(moves.len(), parts.len());
    }
}
