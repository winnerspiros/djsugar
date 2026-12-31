//! Zones laid out by hand in the SOUND section: the keys along and the touches up, each zone moved and resized
//! where it lies, with its root, tuning, level, part and loop beside it; and an instrument recorded into one.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::kit::{self, S1, S2};
use super::pads::{DIAL_H, NEAR, Slot, TURN, answer, aside};
use super::{Cr, Create, SMALL, SUGAR, Sound, TEXT, TOUCH, chip, fade, hit, say};
use crate::create::look;
use crate::create::pads::{self, Found, Map, Source};
use crate::create::{NAMES, resample};
use crate::state::{State, Target};
use djsugar_studio::instrument::region::{Looping, Region};
use djsugar_studio::instrument::sampler::knob;
use djsugar_studio::loops;

/// What a press on the zones touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zn {
    /// The picture: a zone taken by its middle or an edge, or a key played where there is none.
    Map,
    Dial(Zd),
    /// The sound picked in the browser put on the keys.
    Add,
    Remove,
    /// Every zone out to halfway to its neighbours.
    Spread,
    /// The zones over the same keys and touches one after another.
    Turns,
    Loop,
    /// The best loop looked for.
    Find,
    Reverse,
    /// The same pitch on all of its keys.
    Fixed,
    Wave,
    /// A map with nothing on it; the open multi-sample's zones; the open sample over all the keys.
    New,
    Own,
    OfSample,
    /// The channel's instrument recorded key by key, or that stopped.
    Record,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zd {
    Root,
    Tune,
    Level,
    Pan,
    Low,
    High,
    Soft,
    Hard,
}

const DIALS: [Zd; 8] = [Zd::Root, Zd::Tune, Zd::Level, Zd::Pan, Zd::Low, Zd::High, Zd::Soft, Zd::Hard];
/// How near a zone's edge a finger takes hold of it, at most.
const GRIP: f32 = 14.0;
/// A button's height, and a tool's with its mark over its word.
const CHIP: f32 = 36.0;
const TOOL: f32 = 48.0;

/// Tools in a row along `r`, each its mark over its word, on to a next row when they do not fit; the height taken.
fn row(p: &mut Painter, s: &mut State, r: Rect, items: &[(&str, bool, Zn)]) -> f32 {
    let (mut x, mut y) = (r.x, r.y);
    for &(label, on, t) in items {
        let t = Cr::Zones(t);
        let mark = super::mark_of(t).map(|m| m.0);
        let w = kit::tool_width(p, mark, label, true).min(r.w);
        if x + w > r.x + r.w + 0.5 {
            (x, y) = (r.x, y + TOOL + 2.0);
        }
        let look = if on { kit::Look::On(SUGAR) } else { kit::Look::Quiet };
        kit::small_tool(p, s, Rect::new(x, y, w, TOOL), (mark, label), look, Target::Create(t));
        x += w + 2.0;
    }
    y + TOOL + 2.0 - r.y
}

/// What a control of the zones does, said at a desktop's foot.
pub(super) fn hint(t: Zn) -> (&'static str, &'static str) {
    let say = match t {
        Zn::Map => "Drag a zone to move it, an edge to resize it; a tap plays the key there, harder the higher up",
        Zn::Dial(_) => "Drag to turn the chosen zone's knob",
        Zn::Add => "Puts the picked sound on the keys, at its own note",
        Zn::Remove => "Takes the chosen zone away",
        Zn::Spread => "Every zone reaches halfway to its neighbours",
        Zn::Turns => "The zones over the same keys play one after another, or together again",
        Zn::Loop => "How the zone goes round while a key is held",
        Zn::Find => "Looks for a loop that is not heard to repeat",
        Zn::Reverse => "Plays the zone backwards",
        Zn::Fixed => "The same pitch on every key of the zone",
        Zn::Wave => "Drag an end of the part played, or of the loop under it",
        Zn::New => "Zones of your own, with nothing on them yet",
        Zn::Own => "The open multi-sample as zones to move and change",
        Zn::OfSample => "The sample as a zone over all the keys, for more to be put beside it",
        Zn::Record => "Plays the instrument key by key and keeps it as a multi-sample",
    };
    (say, "")
}

/// What of a zone a finger holds: its sides (left, right, low, high), or all of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Hold {
    sides: [bool; 4],
    /// Its keys and touches as it was taken.
    keys: (u8, u8),
    touches: (u8, u8),
}

/// An edge of the part played or of the loop, held on the wave.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    From,
    To,
    LoopFrom,
    LoopTo,
}

/// An instrument being recorded: its channel's id and name, how far it has got, and the way to stop it.
struct Recording {
    channel: u16,
    name: String,
    done: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    made: Slot<Result<PathBuf, String>>,
}

/// A sound being read for a zone: the channel's id, the name, the file, the key asked for, and what is found.
type Adding = (u16, String, PathBuf, Option<u8>, Slot<Option<Found>>);
/// A loop being looked for: the channel's id, the zone as it was then, and where it is found.
type Finding = (u16, pads::Zone, Slot<Option<(usize, usize)>>);

#[derive(Default)]
pub struct Panel {
    chosen: usize,
    map: Option<Rect>,
    hold: Option<Hold>,
    end: Option<End>,
    /// Whether this touch has changed anything yet, and a dial's place as it was taken.
    turned: bool,
    from: f32,
    played: Option<u8>,
    adding: Vec<Adding>,
    finding: Option<Finding>,
    recording: Option<Recording>,
}

impl std::fmt::Debug for Panel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("zones panel")
    }
}

impl Panel {
    /// Lets go of what is being worked out beside the screen: it was for a project that is put away.
    pub fn let_go(&mut self) {
        if let Some(r) = self.recording.take() {
            r.stop.store(true, Ordering::Relaxed);
        }
        (self.adding, self.finding, self.hold, self.end, self.chosen) = (Vec::new(), None, None, None, 0);
    }

    pub fn busy(&self) -> bool {
        !self.adding.is_empty() || self.finding.is_some() || self.recording.is_some()
    }
}

/// A key's name, as the piano roll has it.
fn key_name(k: u8) -> String {
    format!("{}{}", NAMES[usize::from(k % 12)], i32::from(k / 12) - 1)
}

fn range(d: Zd) -> (f32, f32) {
    match d {
        Zd::Root | Zd::Low | Zd::High => (0.0, 127.0),
        Zd::Soft | Zd::Hard => (1.0, 127.0),
        Zd::Tune => (-12.0, 12.0),
        Zd::Level => (-36.0, 12.0),
        Zd::Pan => (-1.0, 1.0),
    }
}

fn dial_name(d: Zd) -> &'static str {
    match d {
        Zd::Root => "Root",
        Zd::Tune => "Tune",
        Zd::Level => "Level",
        Zd::Pan => "Pan",
        Zd::Low => "Low key",
        Zd::High => "High key",
        Zd::Soft => "Softest",
        Zd::Hard => "Hardest",
    }
}

fn reading(r: &Region, d: Zd) -> f32 {
    match d {
        Zd::Root => f32::from(r.root.unwrap_or(60)),
        Zd::Tune => r.tune,
        Zd::Level => r.gain_db,
        Zd::Pan => r.pan,
        Zd::Low => f32::from(r.keys.0),
        Zd::High => f32::from(r.keys.1),
        Zd::Soft => f32::from(r.velocities.0),
        Zd::Hard => f32::from(r.velocities.1),
    }
}

/// Turns a zone's dial to `v`; an end stops at the other.
fn turn(r: &mut Region, d: Zd, v: f32) {
    let whole = v.round() as u8;
    match d {
        Zd::Root => r.root = Some(whole),
        // To the cent.
        Zd::Tune => r.tune = (v * 100.0).round() / 100.0,
        Zd::Level => r.gain_db = (v * 10.0).round() / 10.0,
        Zd::Pan => r.pan = if v.abs() < 0.03 { 0.0 } else { v },
        Zd::Low => r.keys.0 = whole.min(r.keys.1),
        Zd::High => r.keys.1 = whole.max(r.keys.0),
        Zd::Soft => r.velocities.0 = whole.min(r.velocities.1),
        Zd::Hard => r.velocities.1 = whole.max(r.velocities.0),
    }
}

fn said(d: Zd, v: f32) -> String {
    match d {
        Zd::Root | Zd::Low | Zd::High => key_name(v as u8),
        Zd::Tune => format!("{v:+.2}"),
        Zd::Level => format!("{v:+.1} dB"),
        Zd::Pan if v == 0.0 => "Middle".into(),
        Zd::Pan => format!("{} {:.0}", if v < 0.0 { "L" } else { "R" }, v.abs() * 100.0),
        Zd::Soft | Zd::Hard => format!("{v:.0}"),
    }
}

impl Create {
    fn zone_map(&self) -> Option<&Map> {
        match &self.project.channels.get(self.channel)?.sound {
            Sound::Zones(m) => Some(m),
            _ => None,
        }
    }

    fn zone_map_mut(&mut self) -> Option<&mut Map> {
        match &mut self.project.channels.get_mut(self.channel)?.sound {
            Sound::Zones(m) => Some(m),
            _ => None,
        }
    }

    pub(super) fn zones_open(&self) -> bool {
        self.zone_map().is_some()
    }

    fn zone(&self) -> Option<&pads::Zone> {
        self.zone_map()?.zones.get(self.zones.chosen)
    }

    /// Changes the chosen zone, kept for undo.
    fn rezone(&mut self, how: impl FnOnce(&mut Region)) {
        let i = self.zones.chosen;
        if self.zone().is_none() {
            return;
        }
        self.edit();
        if let Some(z) = self.zone_map_mut().and_then(|m| m.zones.get_mut(i)) {
            how(&mut z.region);
        }
    }

    /// The channel with the engine's id `id`, wherever it has gone meanwhile.
    fn channel_of(&self, id: u16) -> Option<usize> {
        self.project.channels.iter().position(|c| c.id == id)
    }

    /// The key and touch at (x, y) of the picture.
    fn key_at(r: Rect, (x, y): (f32, f32)) -> (u8, u8) {
        let key = ((x - r.x) / r.w.max(1.0) * 128.0).clamp(0.0, 127.0);
        let touch = ((1.0 - (y - r.y) / r.h.max(1.0)) * 127.0 + 1.0).clamp(1.0, 127.0);
        (key as u8, touch as u8)
    }

    /// The key under `at` and the picture, while zones are laid out there.
    pub(super) fn zones_under(&self, at: (f32, f32)) -> Option<(u8, Rect)> {
        self.zone_map()?;
        let r = self.zones.map.filter(|r| r.hit(at.0, at.1))?;
        Some((Self::key_at(r, at).0, r))
    }

    pub(super) fn zones_press(&mut self, s: &mut State, t: Zn) {
        (self.zones.hold, self.zones.end, self.zones.turned) = (None, None, false);
        let i = self.zones.chosen;
        match t {
            Zn::Map => self.take_zone(s),
            Zn::Dial(d) => {
                let (lo, hi) = range(d);
                self.zones.from = self.zone().map_or(0.0, |z| (reading(&z.region, d) - lo) / (hi - lo));
            }
            Zn::Add => match self.picked.clone() {
                Some((name, path)) => self.add_zone(name, path, None),
                None => say(s, "Pick a song or a stem in Browse first".into()),
            },
            Zn::Remove => {
                if self.zone().is_some() {
                    self.edit();
                    if let Some(m) = self.zone_map_mut() {
                        m.remove(i);
                    }
                    self.zones.chosen = i.saturating_sub(1);
                }
            }
            Zn::Spread => {
                self.edit();
                if let Some(m) = self.zone_map_mut() {
                    m.spread();
                }
            }
            Zn::Turns => {
                self.edit();
                if let Some(m) = self.zone_map_mut() {
                    m.take_turns(i);
                }
            }
            Zn::Loop => self.rezone(|r| {
                let at = Looping::ALL.iter().position(|l| Some(*l) == r.looping).unwrap_or(0);
                r.looping = Some(Looping::ALL[(at + 1) % Looping::ALL.len()]);
            }),
            Zn::Find => self.find_loop(s),
            Zn::Reverse => self.rezone(|r| r.reverse = !r.reverse),
            Zn::Fixed => self.rezone(|r| r.track = if r.track == 0.0 { 1.0 } else { 0.0 }),
            Zn::Wave => self.take_end(),
            Zn::New => self.lay_out(Map::default()),
            Zn::Own => match self.opened_map() {
                Some(m) => self.lay_out(m),
                None => say(s, "It is still opening".into()),
            },
            Zn::OfSample => {
                let open = self.project.channels.get(self.channel);
                // At its own pitch on the key it has had until now: its root key, as Tune or a hand left it.
                let root = open.and_then(|c| c.spec()).map_or(60.0, |spec| spec.value(knob::ROOT));
                if let Some((name, Sound::Sample(path, _))) = open.map(|c| (c.name.clone(), c.sound.clone())) {
                    let mut m = Map::default();
                    m.add(&name, Source::File(path), root.clamp(0.0, 127.0) as u8);
                    self.lay_out(m);
                }
            }
            Zn::Record => self.record_keys(s),
        }
    }

    /// Gives the open channel zones of its own to lay out, its knobs kept.
    fn lay_out(&mut self, map: Map) {
        self.edit();
        if let Some(c) = self.project.channels.get_mut(self.channel) {
            // The knobs are the same sampler's, whichever way its regions came.
            c.sound = Sound::Zones(map);
        }
        self.zones.chosen = 0;
    }

    pub(super) fn zones_drag(&mut self, t: Zn, x: f32, y: f32) {
        let (dx, dy) = (x - self.tap.0, y - self.tap.1);
        let i = self.zones.chosen;
        match t {
            Zn::Dial(d) => {
                let (lo, hi) = range(d);
                let v = lo + (hi - lo) * (self.zones.from + (dx - dy) / TURN).clamp(0.0, 1.0);
                self.alter(|m| {
                    if let Some(z) = m.zones.get_mut(i) {
                        turn(&mut z.region, d, v);
                    }
                });
            }
            Zn::Map => {
                let (Some(h), Some(r)) = (self.zones.hold, self.zones.map) else { return };
                let (keys, touches) = ((dx / r.w.max(1.0) * 128.0).round(), (-dy / r.h.max(1.0) * 127.0).round());
                let (keys, touches) = (keys as i32, touches as i32);
                self.alter(|m| {
                    let Some(z) = m.zones.get_mut(i) else { return };
                    (z.region.keys, z.region.velocities) = (h.keys, h.touches);
                    if h.sides == [false; 4] {
                        return m.shift(i, keys, touches);
                    }
                    let to = |v: u8, by: i32, lo: u8, hi: u8| {
                        (i32::from(v) + by).clamp(i32::from(lo), i32::from(hi).max(i32::from(lo))) as u8
                    };
                    let (k, v) = (h.keys, h.touches);
                    let r = &mut z.region;
                    match h.sides {
                        [true, ..] => r.keys.0 = to(k.0, keys, 0, k.1),
                        [_, true, ..] => r.keys.1 = to(k.1, keys, k.0, 127),
                        _ => {}
                    }
                    match h.sides {
                        [_, _, true, _] => r.velocities.0 = to(v.0, touches, 1, v.1),
                        [.., true] => r.velocities.1 = to(v.1, touches, v.0, 127),
                        _ => {}
                    }
                });
            }
            Zn::Wave => self.move_end(x),
            _ => {}
        }
    }

    /// Changes the map as a finger moves: one step to undo for the whole touch, and only once it changes something.
    fn alter(&mut self, how: impl FnOnce(&mut Map)) {
        let Some(mut m) = self.zone_map().cloned() else { return };
        how(&mut m);
        if self.zone_map() == Some(&m) {
            return;
        }
        if !std::mem::replace(&mut self.zones.turned, true) {
            self.edit();
        }
        if let Some(old) = self.zone_map_mut() {
            *old = m;
        }
    }

    pub(super) fn zones_release(&mut self, t: Zn) -> bool {
        if let (Some(key), Some(live)) = (self.zones.played.take(), &self.live) {
            live.audition(self.channel, key, 0.0);
        }
        // A zone moved out of a set in turn plays every time, and those left take their turns among themselves.
        if self.zones.hold.is_some() {
            self.alter(Map::settle_turns);
        }
        (self.zones.hold, self.zones.end) = (None, None);
        matches!(t, Zn::Map | Zn::Dial(_) | Zn::Wave)
    }

    /// Takes the zone touched, by its nearest edges or whole, and plays the key there.
    fn take_zone(&mut self, s: &mut State) {
        let Some(r) = self.zones.map else { return };
        let (x, y) = self.tap;
        let (key, touch) = Self::key_at(r, self.tap);
        let Some(m) = self.zone_map() else { return };
        // The chosen one stays chosen where others lie over it.
        let under: Vec<usize> = m.at(key, touch).collect();
        let take = under.iter().copied().find(|i| *i == self.zones.chosen).or(under.first().copied());
        if let Some(i) = take {
            let z = &m.zones[i].region;
            let b = zone_rect(r, z);
            let (gx, gy) = (GRIP.min(b.w * 0.25), GRIP.min(b.h * 0.25));
            let sides = [x < b.x + gx, x > b.x + b.w - gx, y > b.y + b.h - gy, y < b.y + gy];
            self.zones.hold = Some(Hold { sides, keys: z.keys, touches: z.velocities });
            self.zones.chosen = i;
        }
        self.start(s);
        if let Some(live) = &self.live {
            live.tap(self.channel, key, f32::from(touch) / 127.0);
        }
        self.zones.played = Some(key);
    }

    /// Puts the sound in the file at `path` on the keys once it is read: where its name, its own word or its pitch
    /// says, else at `key`.
    pub(super) fn add_zone(&mut self, name: String, path: PathBuf, key: Option<u8>) {
        let Some(channel) = self.project.channels.get(self.channel).map(|c| c.id) else { return };
        let from = path.clone();
        let found = aside("create-zone", move || pads::found(&from, key.unwrap_or(60)));
        self.zones.adding.push((channel, name, path, key, found));
    }

    fn put_zone(&mut self, s: &mut State, c: usize, name: &str, path: PathBuf, found: Found) {
        self.edit();
        let Some(Sound::Zones(m)) = self.project.channels.get_mut(c).map(|c| &mut c.sound) else { return };
        let root = found.key.round().clamp(0.0, 127.0);
        let Some(i) = m.add(name, Source::File(path.clone()), root as u8) else {
            return say(s, format!("There is room for {} zones", m.zones.len()));
        };
        let r = &mut m.zones[i].region;
        // As much as it is off its note, it is tuned back.
        r.tune = ((root - found.key) * 100.0).round() / 100.0;
        if found.looped.is_some() {
            (r.loop_frames, r.looping) = (found.looped, Some(Looping::Forward));
        }
        // Not while another is held, or on a channel that is not the open one: the hand keeps what it has.
        if c == self.channel && self.zones.hold.is_none() {
            self.zones.chosen = i;
        }
        if let Some(live) = &mut self.live {
            live.decoded().keep(&path, found.sound);
        }
        say(s, format!("{name} is on {}", key_name(root as u8)));
    }

    /// The part between which the zone's sound plays, and its loop, as shares of it.
    fn ends(&self) -> Option<[(End, f32); 4]> {
        let z = self.zone()?;
        let look = self.pads.look(&z.source)?;
        let n = look.frames.max(1);
        let r = &z.region;
        let to = r.to.unwrap_or(n).min(n);
        let (a, b) = r.loop_frames.unwrap_or((r.from, to));
        let share = |f: usize| f as f32 / n as f32;
        Some([(End::From, share(r.from)), (End::To, share(to)), (End::LoopFrom, share(a)), (End::LoopTo, share(b))])
    }

    fn loops(&self) -> bool {
        self.zone().is_some_and(|z| z.region.looping.is_some_and(|l| l != Looping::Off))
    }

    /// Takes hold of the nearest end: the loop's in the lower half while it loops, the part's in the upper.
    fn take_end(&mut self) {
        let Some(ends) = self.ends() else { return };
        let (w, seen) = self.pads.wave_at();
        let low = self.loops() && self.tap.1 > w.y + w.h * 0.5;
        let x = |share: f32| w.x + (share - seen.0) / (seen.1 - seen.0).max(1e-6) * w.w;
        let two = if low { &ends[2..] } else { &ends[..2] };
        let near = two.iter().min_by(|a, b| (x(a.1) - self.tap.0).abs().total_cmp(&(x(b.1) - self.tap.0).abs()));
        self.zones.end = near.filter(|e| (x(e.1) - self.tap.0).abs() < 2.0 * NEAR).map(|e| e.0);
    }

    fn move_end(&mut self, x: f32) {
        let Some(end) = self.zones.end else { return };
        let (w, seen) = self.pads.wave_at();
        let share = (seen.0 + (x - w.x) / w.w.max(1.0) * (seen.1 - seen.0)).clamp(0.0, 1.0);
        let Some(n) = self.zone().and_then(|z| self.pads.look(&z.source)).map(|l| l.frames) else { return };
        let at = (f64::from(share) * n as f64).round() as usize;
        let i = self.zones.chosen;
        self.alter(|m| {
            let Some(r) = m.zones.get_mut(i).map(|z| &mut z.region) else { return };
            // At least a hundredth of a second or so between the ends.
            let least = 512.min(n / 2);
            let to = r.to.unwrap_or(n).min(n);
            let (a, b) = r.loop_frames.unwrap_or((r.from, to));
            match end {
                End::From => r.from = at.min(to.saturating_sub(least)),
                End::To => r.to = Some(at.max(r.from + least).min(n)).filter(|t| *t < n),
                End::LoopFrom => r.loop_frames = Some((at.clamp(r.from, b.saturating_sub(least).max(r.from)), b)),
                End::LoopTo => r.loop_frames = Some((a, at.clamp((a + least).min(to), to))),
            }
            // The loop stays inside the part and keeps a length; one squeezed out goes round the whole part.
            let from = r.from.min(n);
            let to = r.to.unwrap_or(n).clamp(from, n);
            let inside = |(a, b): (usize, usize)| (a.clamp(from, to), b.clamp(from, to));
            r.loop_frames = r.loop_frames.map(inside).filter(|(a, b)| a < b);
        });
    }

    /// Looks for the best loop in the chosen zone's part, beside the screen.
    fn find_loop(&mut self, s: &mut State) {
        let Some(z) = self.zone().cloned() else { return };
        if self.zones.finding.is_some() {
            return;
        }
        let id = self.project.channels[self.channel].id;
        let (source, from, to) = (z.source.clone(), z.region.from, z.region.to);
        let work = move || {
            let sound = pads::sound(&source)?;
            loops::find(&sound, from, to.unwrap_or(sound.len()))
        };
        self.zones.finding = Some((id, z, aside("create-loop", work)));
        say(s, "Looking for a loop".into());
    }

    /// Records the open channel's instrument into a multi-sample, or stops that.
    fn record_keys(&mut self, s: &mut State) {
        if let Some(r) = &self.zones.recording {
            r.stop.store(true, Ordering::Relaxed);
            return;
        }
        let Some(into) = crate::create::projects_dir().map(|d| d.join("instruments")) else {
            return say(s, "No room to keep the recording".into());
        };
        let c = self.channel;
        let Some(channel) = self.project.channels.get(c) else { return };
        let (id, name, project) = (channel.id, channel.name.clone(), self.project.clone());
        let (done, stop) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicBool::new(false)));
        let (told, halt) = (done.clone(), stop.clone());
        let made = aside("create-keys", move || {
            resample::record(&project, c, &resample::Plan::default(), &into, &mut |x| {
                told.store((x * 100.0) as u32, Ordering::Relaxed);
                !halt.load(Ordering::Relaxed)
            })
        });
        say(s, format!("Recording {name} key by key"));
        self.zones.recording = Some(Recording { channel: id, name, done, stop, made });
    }

    /// Whether the channel has an instrument to record.
    fn can_record(&self) -> bool {
        let sound = self.project.channels.get(self.channel).map(|c| &c.sound);
        !matches!(sound, None | Some(Sound::Midi(_) | Sound::Sample(..) | Sound::Kit(_)))
    }

    pub(super) fn to_keys_chip(&self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        if !self.can_record() {
            return r.x;
        }
        let label = match &self.zones.recording {
            Some(k) => format!("Stop {}%", k.done.load(Ordering::Relaxed)),
            None => "Record keys".to_owned(),
        };
        chip(p, s, r, &label, self.zones.recording.is_some(), Cr::Zones(Zn::Record)) + 6.0
    }

    /// Takes in what was worked out beside the screen.
    pub(super) fn zones_tick(&mut self, s: &mut State) {
        let ready = self.zones.adding.iter().enumerate().find_map(|(i, a)| Some((i, answer(&a.4)?)));
        if let Some((i, found)) = ready {
            let (id, name, path, _, _) = self.zones.adding.remove(i);
            match (found, self.channel_of(id)) {
                (Some(f), Some(c)) => self.put_zone(s, c, &name, path, f),
                (None, _) => say(s, format!("{name} could not be read")),
                _ => {}
            }
        }
        if let Some(got) = self.zones.finding.as_ref().and_then(|f| answer(&f.2))
            && let Some((id, was, _)) = self.zones.finding.take()
        {
            // The zone it was looked for in, wherever it lies now; one changed or gone meanwhile gets nothing.
            let same = |z: &pads::Zone| {
                z.source == was.source && (z.region.from, z.region.to) == (was.region.from, was.region.to)
            };
            let c = self.channel_of(id);
            let place = c.and_then(|c| match &self.project.channels[c].sound {
                Sound::Zones(m) => m.zones.iter().position(same).map(|i| (c, i)),
                _ => None,
            });
            match (got, place) {
                (Some(at), Some((c, i))) => {
                    self.edit();
                    if let Sound::Zones(m) = &mut self.project.channels[c].sound {
                        let r = &mut m.zones[i].region;
                        (r.loop_frames, r.loop_fade) = (Some(at), 30.0);
                        if r.looping.is_none_or(|l| l == Looping::Off) {
                            r.looping = Some(Looping::Forward);
                        }
                    }
                }
                (None, Some(_)) => say(s, "Nothing in it loops without being heard".into()),
                _ => {}
            }
        }
        let Some(made) = self.zones.recording.as_ref().and_then(|r| answer(&r.made)) else { return };
        let Some(r) = self.zones.recording.take() else { return };
        match (made, self.channel_of(r.channel)) {
            (Ok(sfz), Some(c)) => {
                self.edit();
                // The copy plays the same notes; the one it was made from rests.
                let copy = self.project.clone_channel(c);
                self.project.set_sound(copy, Sound::Multi(sfz, 0));
                self.project.channels[copy].name = format!("{} keys", r.name);
                self.project.channels[c].mute = true;
                self.channel = copy;
                say(s, format!("{} is a multi-sample now, on a channel of its own", r.name));
            }
            (Ok(_), None) => say(s, format!("{} is kept as a multi-sample", r.name)),
            (Err(e), _) => say(s, e),
        }
    }

    pub(super) fn zones_view(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let left = Rect::new(r.x, r.y, (r.w * 0.5).floor(), r.h);
        self.draw_zones(p, s, left);
        let right = Rect::new(left.x + left.w + S2, r.y, r.w - left.w - S2, r.h);
        const KNOBS: f32 = 66.0;
        self.knobs_chip(p, s, Rect::new(right.x + right.w - KNOBS, right.y, KNOBS, CHIP));
        let zone = self.zone().cloned();
        let reading_in = !self.zones.adding.is_empty();
        let add = if reading_in { "Reading..." } else { "Add picked" };
        let mut items = vec![(add, self.picked.is_some(), Zn::Add), ("Spread", false, Zn::Spread)];
        if zone.is_some() {
            items.push(("Remove", false, Zn::Remove));
        }
        let head = Rect::new(right.x, right.y, right.w - KNOBS - 6.0, CHIP);
        let mut y = right.y + row(p, s, head, &items);
        let Some(z) = zone else {
            let why = "Pick a sound in Browse and add it: it goes to its own note";
            p.text_in(right.x, y + 16.0, right.w, SMALL, why);
            return;
        };
        p.text_in(right.x, y + 8.0, right.w, kit::BODY, &z.name);
        y += 16.0;
        let across = ((right.w / TOUCH) as usize).clamp(1, DIALS.len());
        let across = if across < DIALS.len() { DIALS.len().div_ceil(2).min(across) } else { across };
        let w = (right.w / across as f32).min(92.0);
        let hue = look::hue(self.channel);
        for (n, &d) in DIALS.iter().enumerate() {
            let b = Rect::new(right.x + (n % across) as f32 * w, y + (n / across) as f32 * DIAL_H, w, DIAL_H);
            let ((lo, hi), v) = (range(d), reading(&z.region, d));
            let zero = if lo < 0.0 { -lo / (hi - lo) } else { 0.0 };
            let t = Target::Create(Cr::Zones(Zn::Dial(d)));
            let at = (zero, (v - lo) / (hi - lo));
            look::dial(p, (b.x + b.w * 0.5, b.y + 30.0), 15.0, at, hue, kit::lift(s, t));
            kit::centred(p, Rect::new(b.x, b.y, b.w, 13.0), kit::CAPTION, dial_name(d));
            kit::centred(p, Rect::new(b.x, b.y + DIAL_H - 14.0, b.w, 12.0), SMALL, &said(d, v));
            hit(s, b, t);
        }
        y += DIALS.len().div_ceil(across) as f32 * DIAL_H + S1;
        let looping = match z.region.looping {
            Some(Looping::Forward) => "Loops",
            Some(Looping::PingPong) => "Loops back",
            Some(Looping::Held) => "Loops held",
            _ => "Loop off",
        };
        let finding = if self.zones.finding.is_some() { "Looking..." } else { "Find loop" };
        let items = [
            (looping, self.loops(), Zn::Loop),
            (finding, false, Zn::Find),
            ("Reverse", z.region.reverse, Zn::Reverse),
            ("One pitch", z.region.track == 0.0, Zn::Fixed),
            ("In turn", z.region.turn.is_some(), Zn::Turns),
        ];
        y += row(p, s, Rect::new(right.x, y, right.w, CHIP), &items);
        let wave = Rect::new(right.x, y, right.w, (right.y + right.h - y).min(220.0));
        if wave.h < 32.0 {
            return;
        }
        let ends = self.ends();
        let bright = ends.map_or((0.0, 1.0), |e| (e[0].1, e[1].1));
        self.draw_wave(p, wave, &z.source, (0.0, 1.0), bright);
        let Some(ends) = ends else { return };
        for (end, share) in ends {
            let x = (wave.x + share * wave.w - 1.5).clamp(wave.x, wave.x + wave.w - 3.0);
            match end {
                End::From | End::To => p.rect(x, wave.y, 3.0, wave.h * 0.5, 1.5, TEXT),
                _ if self.loops() => p.rect(x, wave.y + wave.h * 0.5, 3.0, wave.h * 0.5, 1.5, kit::PLAY),
                _ => {}
            }
        }
        hit(s, wave, Target::Create(Cr::Zones(Zn::Wave)));
    }

    /// The zones where they answer: the keys along, the touches up, the chosen one on top.
    fn draw_zones(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.zones.map = Some(r);
        p.outlined(r.x, r.y, r.w, r.h, kit::R2, kit::INK0, 1.0, kit::LINE_SOFT);
        for octave in 0..11u8 {
            let x = r.x + f32::from(octave * 12) / 128.0 * r.w;
            p.rect(x, r.y, 1.0, r.h, 0.0, kit::LINE_SOFT);
            p.text(x + 3.0, r.y + r.h - 4.0, SMALL, &key_name(octave * 12));
        }
        let (chosen, hue) = (self.zones.chosen, look::hue(self.channel));
        let Some(m) = self.zone_map() else { return };
        let order = (0..m.zones.len()).filter(|i| *i != chosen).chain((chosen < m.zones.len()).then_some(chosen));
        for i in order {
            let z = &m.zones[i];
            let b = zone_rect(r, &z.region);
            let on = i == chosen;
            // The channel's colour as a clip has it; the chosen one stronger, with the white ring of what is held.
            let body = look::mix(kit::INK2, hue, if on { 0.42 } else { 0.27 });
            let edge = if on { look::HEAD } else { look::mix(kit::INK2, hue, 0.55) };
            p.outlined(b.x, b.y, b.w, b.h, 2.0, body, if on { 2.0 } else { 1.0 }, edge);
            if let Some(root) = z.region.root.filter(|k| (z.region.keys.0..=z.region.keys.1).contains(k)) {
                let x = r.x + (f32::from(root) + 0.5) / 128.0 * r.w;
                p.rect(x - 1.0, b.y + b.h - 8.0, 2.0, 6.0, 1.0, TEXT);
            }
            if b.w > 34.0 && b.h > 16.0 {
                p.text_in(b.x + 5.0, b.y + 13.0, b.w - 8.0, SMALL, &z.name);
            }
        }
        if let Some(k) = self.zones.played {
            p.rect(r.x + f32::from(k) / 128.0 * r.w, r.y, (r.w / 128.0).max(2.0), r.h, 0.0, fade(TEXT, 0x80));
        }
        hit(s, r, Target::Create(Cr::Zones(Zn::Map)));
    }
}

/// Where a zone lies on the picture `r`.
fn zone_rect(r: Rect, z: &Region) -> Rect {
    let x = |k: f32| r.x + k / 128.0 * r.w;
    let y = |v: f32| r.y + (1.0 - v / 127.0) * r.h;
    let (x0, y0) = (x(f32::from(z.keys.0)), y(f32::from(z.velocities.1)));
    Rect::new(x0, y0, x(f32::from(z.keys.1) + 1.0) - x0, y(f32::from(z.velocities.0) - 1.0) - y0)
}

#[cfg(test)]
mod tests {
    use super::super::SOUND;
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::View;
    use std::path::Path;

    fn state() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SOUND;
        s.create.channel = s.create.project.add_channel("Own", Sound::Zones(Map::default()));
        s
    }

    fn press(s: &mut State, t: Zn) {
        s.create_press(Cr::Zones(t), (0.0, 0.0));
        s.create_release(Cr::Zones(t), (0.0, 0.0));
    }

    fn map(s: &State) -> &Map {
        s.create.zone_map().expect("zones")
    }

    fn wait(s: &mut State) {
        for _ in 0..1000 {
            paint_at(s, 1600.0, 1000.0);
            if !s.create.zones.busy() && !s.create.pads.busy() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("it never ends");
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("create-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Two seconds of a held note a fifth of a semitone sharp of the A at key 57.
    fn note(path: &Path) {
        let hz = 220.0 * (0.2f32 / 12.0).exp2();
        let wave = |i: usize| {
            let t = std::f32::consts::TAU * hz * i as f32 / 44_100.0;
            (t.sin() + 0.4 * (2.0 * t).sin()) * 0.4
        };
        let flat: Vec<f32> = (0..88_200).flat_map(|i| [wave(i); 2]).collect();
        std::fs::write(path, crate::sounds::wav(2, 44_100, &flat)).unwrap();
    }

    #[test]
    fn a_picked_sound_goes_to_its_own_note_and_loops() {
        let dir = folder("zones");
        let (plain, named) = (dir.join("Some tone.wav"), dir.join("Tone C5.wav"));
        note(&plain);
        note(&named);
        let mut s = state();
        s.create.picked = Some(("Tone".into(), plain));
        press(&mut s, Zn::Add);
        wait(&mut s);
        let r = &map(&s).zones[0].region;
        assert_eq!((r.root, r.keys), (Some(57), (0, 127)), "heard, as nothing else tells");
        assert!((r.tune + 0.2).abs() < 0.03, "{}", r.tune);
        s.create.add_zone("Named".into(), named, None);
        wait(&mut s);
        assert_eq!(map(&s).zones[1].region.root, Some(72), "its name says so");
        assert_eq!((map(&s).zones[0].region.keys, s.create.zones.chosen), ((0, 64), 1));
        press(&mut s, Zn::Find);
        wait(&mut s);
        let r = &map(&s).zones[1].region;
        let (a, b) = r.loop_frames.expect("a held note loops");
        assert!(b - a > 4000 && r.looping == Some(Looping::Forward) && r.loop_fade > 0.0);
        for t in [Zn::Loop, Zn::Reverse, Zn::Fixed] {
            press(&mut s, t);
        }
        let r = &map(&s).zones[1].region;
        assert!(r.looping == Some(Looping::PingPong) && r.reverse && r.track == 0.0);
        // The start of the part pulled past the loop's start: the loop stays inside the part, or is the whole of it.
        wait(&mut s);
        let (w, _) = s.create.pads.wave_at();
        let t = Cr::Zones(Zn::Wave);
        s.create_press(t, (w.x + 1.0, w.y + 2.0));
        s.create_drag(t, w.x + w.w * 0.8, w.y + 2.0);
        s.create_release(t, (w.x + w.w * 0.8, w.y + 2.0));
        let r = &map(&s).zones[1].region;
        assert!(r.from > a, "the part starts past where the loop did: {} {a}", r.from);
        assert!(r.loop_frames.is_none_or(|(x, y)| r.from <= x && x < y), "{:?} from {}", r.loop_frames, r.from);
        press(&mut s, Zn::Remove);
        assert_eq!((map(&s).zones.len(), s.create.zones.chosen), (1, 0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn work_done_beside_the_screen_lands_on_the_zone_it_was_for_or_nowhere() {
        use std::sync::Mutex;
        let mut s = state();
        let m = s.create.zone_map_mut().unwrap();
        for (root, file) in [(40, "/x/a.wav"), (60, "/x/b.wav"), (80, "/x/c.wav")] {
            m.add(file, Source::File(file.into()), root);
        }
        let id = s.create.project.channels[s.create.channel].id;
        let found = |at| Arc::new(Mutex::new(Some(Some(at))));
        // A loop looked for in the third zone, which is the second by the time it is found.
        let was = map(&s).zones[2].clone();
        s.create.zones.finding = Some((id, was.clone(), found((100, 5000))));
        s.create.zone_map_mut().unwrap().remove(0);
        paint_at(&mut s, 1600.0, 1000.0);
        let loops: Vec<_> = map(&s).zones.iter().map(|z| z.region.loop_frames).collect();
        assert_eq!(loops, [None, Some((100, 5000))], "it went with its zone");
        // One for a zone that is gone lands nowhere.
        s.create.zones.finding = Some((id, was, found((7, 9000))));
        s.create.zone_map_mut().unwrap().remove(1);
        paint_at(&mut s, 1600.0, 1000.0);
        assert_eq!(map(&s).zones.iter().map(|z| z.region.loop_frames).collect::<Vec<_>>(), [None]);
        // A sound read for another channel's zones does not take the hand off this one's.
        let other = s.create.project.add_channel("Other", Sound::Zones(Map::default()));
        s.create.zones.chosen = 0;
        let sound = Arc::new(djsugar_studio::Sample::mono(48_000.0, vec![0.0; 16]));
        let read = Found { sound, key: 62.2, looped: None };
        s.with_create(|c, s| c.put_zone(s, other, "Far", "/x/far.wav".into(), read));
        let Sound::Zones(far) = &s.create.project.channels[other].sound else { panic!("zones") };
        assert_eq!((far.zones.len(), far.zones[0].region.root, s.create.zones.chosen), (1, Some(62), 0));
        // Another project opened: what was on its way belongs to the one put away.
        s.create.zones.finding = Some((id, map(&s).zones[0].clone(), found((1, 2))));
        s.create.zones.adding.push((id, "Late".into(), "/x/late.wav".into(), None, Arc::new(Mutex::new(None))));
        s.with_create(|c, _| c.put_project(crate::create::Project::default(), None));
        assert!(!s.create.zones.busy());
    }

    #[test]
    fn zones_are_moved_and_resized_where_they_lie() {
        let mut s = state();
        let m = s.create.zone_map_mut().unwrap();
        for root in [40, 80] {
            m.add("a", Source::Drum(0), root);
        }
        paint_at(&mut s, 1600.0, 1000.0);
        let r = s.create.zones.map.unwrap();
        let at = |k: f32, v: f32| (r.x + (k + 0.5) / 128.0 * r.w, r.y + (1.0 - (v - 0.5) / 127.0) * r.h);
        let drag = |s: &mut State, from: (f32, f32), to: (f32, f32)| {
            let t = Cr::Zones(Zn::Map);
            s.create_press(t, from);
            s.create_drag(t, (from.0 + to.0) * 0.5, (from.1 + to.1) * 0.5);
            s.create_drag(t, to.0, to.1);
            s.create_release(t, to);
        };
        drag(&mut s, at(60.0, 60.0), at(50.0, 60.0));
        assert_eq!((map(&s).zones[0].region.keys, map(&s).zones[0].region.velocities), ((0, 50), (1, 127)));
        drag(&mut s, at(90.0, 127.0), at(90.0, 100.0));
        assert_eq!((map(&s).zones[1].region.keys, map(&s).zones[1].region.velocities), ((61, 127), (1, 100)));
        drag(&mut s, at(90.0, 50.0), at(70.0, 60.0));
        assert_eq!((map(&s).zones[1].region.keys, map(&s).zones[1].region.velocities), ((41, 107), (11, 110)));
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!(map(&s).zones[1].region.keys, (61, 127), "one touch is one step back");
        press(&mut s, Zn::Spread);
        assert_eq!((map(&s).zones[0].region.keys, map(&s).zones[1].region.velocities), ((0, 60), (1, 127)));
        let turn = |s: &mut State, d: Zd, by: f32| {
            let t = Cr::Zones(Zn::Dial(d));
            s.create_press(t, (0.0, 0.0));
            s.create_drag(t, by, 0.0);
            s.create_release(t, (by, 0.0));
        };
        for (d, by) in [(Zd::Low, 500.0), (Zd::Hard, -500.0), (Zd::Tune, 50.0), (Zd::Root, -500.0)] {
            turn(&mut s, d, by);
        }
        let z = &map(&s).zones[1].region;
        assert_eq!((z.keys, z.velocities, z.tune, z.root), ((127, 127), (1, 1), 6.0, Some(0)));
    }

    #[test]
    fn a_multi_sample_is_laid_out_and_an_instrument_recorded_into_one() {
        let dir = folder("own-keys");
        for n in ["Bell C3.wav", "Bell C5.wav"] {
            note(&dir.join(n));
        }
        let mut s = state();
        s.create.project.set_sound(s.create.channel, Sound::Multi(dir.clone(), 0));
        wait(&mut s);
        press(&mut s, Zn::Own);
        assert_eq!(map(&s).zones.iter().map(|z| z.name.as_str()).collect::<Vec<_>>(), ["Bell C3", "Bell C5"]);
        s.create.channel =
            s.create.project.add_channel("One", Sound::Sample(dir.join("Bell C3.wav"), Default::default()));
        paint_at(&mut s, 772.0, 360.0);
        assert!(s.rect_of(Target::Create(Cr::Zones(Zn::OfSample))).is_some());
        press(&mut s, Zn::OfSample);
        assert_eq!((map(&s).zones[0].region.root, map(&s).zones[0].region.keys), (Some(60), (0, 127)));
        // A sample tuned to its own note keeps that note as its zone's root, and its fine tune as the knob.
        let tuned = s.create.project.add_channel("Low", Sound::Sample(dir.join("Bell C3.wav"), Default::default()));
        s.create.project.channels[tuned].turn(knob::ROOT, 45.0);
        s.create.project.channels[tuned].turn(knob::TUNE, -0.25);
        s.create.channel = tuned;
        press(&mut s, Zn::OfSample);
        assert_eq!(map(&s).zones[0].region.root, Some(45));
        assert_eq!(s.create.project.channels[tuned].spec().unwrap().value(knob::TUNE), -0.25);
        s.create.channel = 4;
        paint_at(&mut s, 772.0, 360.0);
        let r = s.rect_of(Target::Create(Cr::Zones(Zn::Record))).expect("a synth can be recorded");
        assert!(r.w >= TOUCH);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The zones as pictures at a phone's landscape size and a desktop's, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn zones_shots() {
        let Ok(out) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&out).unwrap();
        let dir = folder("zones-shots");
        for (tag, w, h, scale) in [("phone", 2316u32, 1080u32, 2.6f32), ("desktop", 1920, 1080, 1.0)] {
            let mut s = state();
            for name in ["Bell C2", "Bell G2", "Bell C3", "Bell C4", "Bell C3 loud"] {
                let file = dir.join(format!("{name}.wav"));
                note(&file);
                s.create.add_zone(name.to_owned(), file, None);
                wait(&mut s);
            }
            press(&mut s, Zn::Find);
            wait(&mut s);
            super::super::tests::shot(&mut s, (w, h, scale), &format!("{out}/zones-{tag}.png"));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_zones_are_drawn_with_room_to_touch() {
        for (w, h) in [(772.0, 360.0), (890.0, 411.0), (1600.0, 1000.0)] {
            let mut s = state();
            paint_at(&mut s, w, h);
            assert!(s.rect_of(Target::Create(Cr::Zones(Zn::Add))).is_some());
            s.create.zone_map_mut().unwrap().add("a", Source::Drum(0), 60);
            for _ in 0..200 {
                paint_at(&mut s, w, h);
                if !s.create.pads.busy() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            for t in [Zn::Map, Zn::Dial(Zd::Hard), Zn::Turns, Zn::Remove] {
                let r = s.rect_of(Target::Create(Cr::Zones(t))).unwrap_or_else(|| panic!("{t:?} at {w}"));
                assert!(
                    r.w >= 47.5 && r.h >= 36.0 && r.x + r.w <= w + 0.5 && r.y + r.h <= h + 6.5,
                    "{t:?} at {w}: {r:?}"
                );
            }
        }
    }
}
