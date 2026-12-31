//! The SOUND section of a channel of pads: sixteen at a time to play, each with its sound, layers and steps, and
//! the cuts of a loop spread across them; and of a multi-sample: the files found, their presets and their keys.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::kit::{self, S1, S2};
use super::rack_drop::Browsed;
use super::zones::Zn;
use super::{
    Cr, Create, DIM, LABEL, Note, SMALL, STEP, SUGAR, Sound, TEXT, TOUCH, chip, fade, hit, own_dirs, say, stem,
};
use crate::create::Channel;
use crate::create::pads::{self, BANK, Kit, LAYERS, Loaded, Look, Order, PADS, Pad, Source, part_name};
use crate::state::{State, Target};
use djsugar_studio::instrument::DRUM_KEYS;

/// What a press on the pads or a multi-sample touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pd {
    Hit(u8),
    Bank(u8),
    Page(u8),
    Dial(Dial),
    Reverse,
    Held,
    Mute,
    Solo,
    Choke,
    /// The next pad tapped trades places with the chosen one, or takes a copy of it.
    Swap,
    Copy,
    Clear,
    /// The chosen pad's part of its sound, or the whole loop's cuts: a drag moves the nearest edge.
    Wave,
    Order,
    Layer(u8),
    /// The sound picked in the browser put over the pad's others, a built-in drum, and the next of those.
    AddPicked,
    AddDrum,
    NextDrum,
    RemoveLayer,
    /// The sound picked in the browser, or the open channel's, cut across the pads of a new channel.
    Chop,
    ChopOpen,
    Sense(i8),
    Hits,
    Equal,
    CutHere,
    Join,
    Fit,
    ToNotes,
    Step(u8),
    StepPage,
    /// Of the multi-samples found: one opened, one of its presets, its keys played.
    File(u16),
    Preset(u16),
    Keys,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dial {
    Level,
    Pan,
    Pitch,
    Attack,
    Decay,
    Release,
    Tone,
    LayerLevel,
    LayerPitch,
    LayerPan,
    /// The softest touch the layer answers to.
    Touch,
}

const PAGES: [&str; 4] = ["PAD", "LAYERS", "CUTS", "STEPS"];
const BANKS: [&str; PADS / BANK] = ["A", "B", "C", "D"];
const PAD_DIALS: [Dial; 7] =
    [Dial::Level, Dial::Pan, Dial::Pitch, Dial::Attack, Dial::Decay, Dial::Release, Dial::Tone];
const LAYER_DIALS: [Dial; 4] = [Dial::LayerLevel, Dial::LayerPitch, Dial::LayerPan, Dial::Touch];
/// Points a finger goes to turn a dial all the way.
pub(super) const TURN: f32 = 200.0;
/// How near a cut a finger takes hold of it.
pub(super) const NEAR: f32 = 24.0;
/// How long a pad stays lit once hit.
const FLASH: Duration = Duration::from_millis(220);
/// Sounds whose looks are kept.
const LOOKS: usize = 12;
/// A button's height, and a row of them with its gap.
pub(super) const CHIP: f32 = 36.0;
const LINE: f32 = 42.0;
pub(super) const DIAL_H: f32 = 62.0;
const FILE_ROW: f32 = 48.0;
/// The width of the switch to the instrument's knobs.
const KNOBS: f32 = 66.0;

pub(super) type Slot<T> = Arc<Mutex<Option<T>>>;
type Chopped = Option<(Kit, Look, Arc<djsugar_studio::Sample>)>;
type Opened = (Option<Arc<Loaded>>, Vec<String>, Vec<((u8, u8), (u8, u8))>);

/// Work done beside the screen, its answer taken once there.
pub(super) fn aside<T: Send + 'static>(name: &str, work: impl FnOnce() -> T + Send + 'static) -> Slot<T> {
    let slot = Arc::new(Mutex::new(None));
    let out = slot.clone();
    let _ = std::thread::Builder::new().name(name.to_owned()).spawn(move || {
        let got = work();
        if let Ok(mut o) = out.lock() {
            *o = Some(got);
        }
    });
    slot
}

pub(super) fn answer<T>(slot: &Slot<T>) -> Option<T> {
    slot.lock().ok()?.take()
}

/// What holds a finger on the wave: the start of a slice, or an end of the chosen pad's part.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Edge {
    Cut(usize),
    Start,
    End,
}

/// A multi-sample opened: its file and preset, its presets' names, and the keys and touches it covers.
#[derive(Debug, Default)]
struct Open {
    path: PathBuf,
    n: u16,
    names: Vec<String>,
    map: Vec<((u8, u8), (u8, u8))>,
    loaded: Option<Arc<Loaded>>,
}

pub struct Panel {
    chosen: usize,
    bank: u8,
    page: u8,
    layer: usize,
    step_page: u32,
    sense: f32,
    /// What the next pad tapped does: trades places, or takes a copy.
    moving: Option<Pd>,
    hits: Vec<(usize, Instant)>,
    /// Looks made, the newest last; None for a sound that would not open.
    looks: Vec<(Source, Option<Look>)>,
    looking: Option<(Source, Slot<Option<Look>>)>,
    chopping: Option<(String, Slot<Chopped>)>,
    /// The wave as last drawn and the shares of the sound at its sides.
    wave: Rect,
    seen: (f32, f32),
    edge: Option<Edge>,
    /// A dial's place as it was taken, and whether this touch has turned it.
    from: f32,
    turned: bool,
    /// The multi-samples found, those being looked for, and the one open or opening on which channel.
    files: Option<Vec<PathBuf>>,
    finding: Option<Slot<Vec<PathBuf>>>,
    open: Open,
    opening: Option<(usize, PathBuf, u16, Slot<Opened>)>,
    lists: [Rect; 2],
    scroll: [f32; 2],
    keys: Rect,
    played: Option<u8>,
}

impl Default for Panel {
    fn default() -> Self {
        let none = Rect::new(0.0, 0.0, 0.0, 0.0);
        Self {
            chosen: 0,
            bank: 0,
            page: 0,
            layer: 0,
            step_page: 0,
            sense: pads::SENSE,
            moving: None,
            hits: Vec::new(),
            looks: Vec::new(),
            looking: None,
            chopping: None,
            wave: none,
            seen: (0.0, 1.0),
            edge: None,
            from: 0.0,
            turned: false,
            files: None,
            finding: None,
            open: Open::default(),
            opening: None,
            lists: [none; 2],
            scroll: [0.0; 2],
            keys: none,
            played: None,
        }
    }
}

impl std::fmt::Debug for Panel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("pads panel")
    }
}

impl Panel {
    pub fn busy(&self) -> bool {
        self.looking.is_some()
            || self.chopping.is_some()
            || self.finding.is_some()
            || self.opening.is_some()
            || !self.hits.is_empty()
    }

    /// The chosen pad's key.
    pub fn key(&self) -> u8 {
        Kit::key(self.chosen)
    }

    pub(super) fn look(&self, of: &Source) -> Option<&Look> {
        self.looks.iter().find(|l| l.0 == *of)?.1.as_ref()
    }

    /// The wave as last drawn, and the shares of the sound at its sides.
    pub(super) fn wave_at(&self) -> (Rect, (f32, f32)) {
        (self.wave, self.seen)
    }

    fn keep_look(&mut self, of: Source, look: Option<Look>) {
        self.looks.retain(|l| l.0 != of);
        if self.looks.len() >= LOOKS {
            self.looks.remove(0);
        }
        self.looks.push((of, look));
    }
}

fn dial_name(d: Dial) -> &'static str {
    match d {
        Dial::Level | Dial::LayerLevel => "LEVEL",
        Dial::Pan | Dial::LayerPan => "PAN",
        Dial::Pitch | Dial::LayerPitch => "PITCH",
        Dial::Attack => "ATTACK",
        Dial::Decay => "DECAY",
        Dial::Release => "RELEASE",
        Dial::Tone => "TONE",
        Dial::Touch => "FROM TOUCH",
    }
}

/// A dial's value: its least and most, and whether its low end is spread out.
fn range(d: Dial) -> (f32, f32, bool) {
    match d {
        Dial::Level | Dial::LayerLevel => (-36.0, 12.0, false),
        Dial::Pan | Dial::LayerPan | Dial::Tone => (-1.0, 1.0, false),
        Dial::Pitch | Dial::LayerPitch => (-24.0, 24.0, false),
        Dial::Attack => (0.0, 1000.0, true),
        Dial::Decay => (0.0, 5000.0, true),
        Dial::Release => (1.0, 3000.0, true),
        Dial::Touch => (1.0, 127.0, false),
    }
}

/// How far round a dial at `v` is, and the value a place on it gives.
fn unit(d: Dial, v: f32) -> f32 {
    let (lo, hi, low_wide) = range(d);
    let u = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
    if low_wide { u.cbrt() } else { u }
}

fn value(d: Dial, u: f32) -> f32 {
    let (lo, hi, low_wide) = range(d);
    let u = u.clamp(0.0, 1.0);
    let v = lo + (hi - lo) * if low_wide { u.powi(3) } else { u };
    match d {
        Dial::Pitch | Dial::LayerPitch | Dial::Touch => v.round(),
        Dial::Pan | Dial::LayerPan | Dial::Tone if v.abs() < 0.03 => 0.0,
        Dial::Level | Dial::LayerLevel => (v * 10.0).round() / 10.0,
        _ => v,
    }
}

fn said(d: Dial, v: f32) -> String {
    match d {
        Dial::Level | Dial::LayerLevel => format!("{v:+.1} dB"),
        Dial::Pan | Dial::LayerPan if v == 0.0 => "MIDDLE".into(),
        Dial::Pan | Dial::LayerPan => format!("{} {:.0}", if v < 0.0 { "L" } else { "R" }, v.abs() * 100.0),
        Dial::Pitch | Dial::LayerPitch => format!("{v:+.0}"),
        Dial::Decay if v < 1.0 => "WHOLE".into(),
        Dial::Attack | Dial::Decay | Dial::Release if v >= 1000.0 => format!("{:.1} s", v / 1000.0),
        Dial::Attack | Dial::Decay | Dial::Release => format!("{v:.0} ms"),
        Dial::Tone if v == 0.0 => "OPEN".into(),
        Dial::Tone => format!("{} {:.0}", if v < 0.0 { "DARK" } else { "THIN" }, v.abs() * 100.0),
        Dial::Touch => format!("{v:.0}"),
    }
}

/// Where a dial's value is kept, of a pad and its open layer.
fn field(pad: &mut Pad, layer: usize, d: Dial) -> Option<&mut f32> {
    Some(match d {
        Dial::Level => &mut pad.gain,
        Dial::Pan => &mut pad.pan,
        Dial::Pitch => &mut pad.semis,
        Dial::Attack => &mut pad.attack,
        Dial::Decay => &mut pad.decay,
        Dial::Release => &mut pad.release,
        Dial::Tone => &mut pad.tone,
        Dial::LayerLevel => &mut pad.layers.get_mut(layer)?.gain,
        Dial::LayerPitch => &mut pad.layers.get_mut(layer)?.semis,
        Dial::LayerPan => &mut pad.layers.get_mut(layer)?.pan,
        Dial::Touch => return None,
    })
}

fn reading(pad: &Pad, layer: usize, d: Dial) -> f32 {
    let l = pad.layers.get(layer);
    match d {
        Dial::Level => pad.gain,
        Dial::Pan => pad.pan,
        Dial::Pitch => pad.semis,
        Dial::Attack => pad.attack,
        Dial::Decay => pad.decay,
        Dial::Release => pad.release,
        Dial::Tone => pad.tone,
        Dial::LayerLevel => l.map_or(0.0, |l| l.gain),
        Dial::LayerPitch => l.map_or(0.0, |l| l.semis),
        Dial::LayerPan => l.map_or(0.0, |l| l.pan),
        Dial::Touch => l.map_or(1.0, |l| f32::from(l.from)),
    }
}

fn source_name(s: &Source) -> String {
    match s {
        Source::Drum(n) => part_name(*n).to_owned(),
        Source::File(f) => stem(f),
        Source::Of { file, sound, .. } => format!("{} {}", stem(file), sound + 1),
    }
}

/// A dial in `b` at `u` of its way, lit from `zero`: three quarters of a turn from the bottom left.
pub(super) fn draw_dial(p: &mut Painter, b: Rect, name: &str, (u, zero): (f32, f32), value: &str) {
    let (cx, cy, rad) = (b.x + b.w * 0.5, b.y + 31.0, 14.0);
    p.arc(cx, cy, rad, 3.5, 0.625, 0.75, kit::INK4);
    p.arc(cx, cy, rad, 3.5, 0.625 + 0.75 * u.min(zero), 0.75 * (u - zero).abs(), SUGAR);
    let (sin, cos) = ((0.625 + 0.75 * u) * std::f32::consts::TAU).sin_cos();
    p.line((cx + sin * 4.0, cy - cos * 4.0), (cx + sin * 9.0, cy - cos * 9.0), 2.0, TEXT);
    kit::centred(p, Rect::new(b.x, b.y, b.w, 14.0), kit::CAPTION, name);
    kit::centred(p, Rect::new(b.x, b.y + DIAL_H - 15.0, b.w, 12.0), SMALL, value);
}

/// Buttons in a row over `r`, on to a next one when they do not fit; returns the height taken.
pub(super) fn row<T: Copy>(
    p: &mut Painter,
    s: &mut State,
    r: Rect,
    items: &[(&str, bool, T)],
    to: impl Fn(T) -> Cr,
) -> f32 {
    let (mut x, mut y) = (r.x, r.y);
    for &(label, on, t) in items {
        let w = (p.text_width(LABEL, label) + 18.0).max(TOUCH).min(r.w);
        if x + w > r.x + r.w + 0.5 {
            (x, y) = (r.x, y + LINE);
        }
        x = chip(p, s, Rect::new(x, y, w, CHIP), label, on, to(t)) + 6.0;
    }
    y + LINE - r.y
}

impl Create {
    fn kit(&self) -> Option<&Kit> {
        match &self.project.channels.get(self.channel)?.sound {
            Sound::Kit(k) => Some(k),
            _ => None,
        }
    }

    fn kit_mut(&mut self) -> Option<&mut Kit> {
        match &mut self.project.channels.get_mut(self.channel)?.sound {
            Sound::Kit(k) => Some(k),
            _ => None,
        }
    }

    /// Whether the open channel is pads or a multi-sample, which the SOUND section shows here.
    pub(super) fn pads_open(&self) -> bool {
        self.project
            .channels
            .get(self.channel)
            .is_some_and(|c| matches!(c.sound, Sound::Kit(_) | Sound::Multi(..) | Sound::Zones(_)))
    }

    /// Changes the chosen pad, kept for undo.
    fn change(&mut self, how: impl FnOnce(&mut Pad)) {
        self.edit();
        let i = self.pads.chosen;
        if let Some(k) = self.kit_mut() {
            how(k.pad_mut(i));
        }
    }

    pub(super) fn pads_press(&mut self, s: &mut State, t: Pd) {
        (self.pads.edge, self.pads.turned) = (None, false);
        let i = self.pads.chosen;
        match t {
            Pd::Hit(n) => self.pad_hit(s, usize::from(n)),
            Pd::Bank(n) => self.pads.bank = n,
            Pd::Page(n) => self.pads.page = n,
            Pd::Dial(d) => {
                let layer = self.pads.layer;
                let now = self.kit().and_then(|k| k.pads.get(i)).map_or(0.0, |p| reading(p, layer, d));
                self.pads.from = unit(d, now);
            }
            Pd::Reverse => self.change(|p| p.reverse = !p.reverse),
            Pd::Held => self.change(|p| p.held = !p.held),
            Pd::Mute => self.change(|p| p.mute = !p.mute),
            Pd::Solo => self.change(|p| p.solo = !p.solo),
            Pd::Choke => self.change(|p| p.choke = (p.choke + 1) % 9),
            Pd::Swap | Pd::Copy => self.pads.moving = (self.pads.moving != Some(t)).then_some(t),
            Pd::Clear => self.change(|p| *p = Pad::default()),
            Pd::Wave => self.take_edge(s),
            Pd::Order => self.change(|p| {
                let at = Order::ALL.iter().position(|o| *o == p.order).unwrap_or(0);
                p.order = Order::ALL[(at + 1) % Order::ALL.len()];
            }),
            Pd::Layer(n) => self.pads.layer = usize::from(n),
            Pd::AddPicked => match self.picked.clone() {
                Some((name, path)) => self.add_layer(s, &name, Source::File(path)),
                None => say(s, "Pick a song or a stem in BROWSE first".into()),
            },
            Pd::AddDrum => self.add_layer(s, part_name(0), Source::Drum(0)),
            Pd::NextDrum => {
                let layer = self.pads.layer;
                self.change(|p| {
                    let Some(Source::Drum(n)) = p.layers.get_mut(layer).map(|l| &mut l.source) else { return };
                    let old = part_name(*n);
                    *n = (*n + 1) % djsugar_studio::instrument::DRUM_PARTS.len() as u8;
                    // A pad still named for its first drum takes the new one's name.
                    if layer == 0 && p.name == old {
                        p.name = part_name(*n).to_owned();
                    }
                });
                self.sound_pad(s);
            }
            Pd::RemoveLayer => {
                let layer = self.pads.layer;
                self.change(|p| p.remove(layer));
                self.pads.layer = layer.saturating_sub(1);
            }
            Pd::Chop => match self.picked.clone() {
                Some((name, path)) => self.chop(s, name, path),
                None => say(s, "Pick a song or a stem in BROWSE first".into()),
            },
            Pd::ChopOpen => {
                let open = self.project.channels.get(self.channel);
                if let Some((name, Sound::Sample(path, _))) = open.map(|c| (c.name.clone(), c.sound.clone())) {
                    self.chop(s, name, path);
                }
            }
            Pd::Sense(by) => {
                self.pads.sense = (self.pads.sense + f32::from(by) * 0.1).clamp(0.0, 1.0);
                self.recut(|look, span, sense| look.at_hits(span, sense));
            }
            Pd::Hits => self.recut(|look, span, sense| look.at_hits(span, sense)),
            Pd::Equal => self.recut(|look, span, _| look.equal(span, 16)),
            Pd::CutHere => {
                let Some((source, part)) = self.slice(i) else { return };
                let at = self.pads.look(&source).map_or((part.0 + part.1) * 0.5, |l| l.middle(part));
                self.edit();
                if let Some(n) = self.kit_mut().and_then(|k| k.cut_at(at)) {
                    self.choose_pad(n);
                } else {
                    say(s, "No room for another cut".into());
                }
            }
            Pd::Join => {
                self.edit();
                if self.kit_mut().is_some_and(|k| k.join(i)) {
                    self.choose_pad(i - 1);
                }
            }
            Pd::Fit => {
                self.edit();
                let bpm = self.project.bpm;
                if let Some(k) = self.kit_mut() {
                    k.fit = !k.fit;
                    // With no tempo heard, the loop is taken to be at the song's now and follows it from here.
                    k.bpm = k.bpm.or(Some(bpm));
                }
            }
            Pd::ToNotes => self.loop_to_notes(s),
            Pd::Step(n) => self.pad_step(u32::from(n)),
            Pd::StepPage => {
                let pages = self.project.patterns[self.pattern].len.div_ceil(BANK as u32).max(1);
                self.pads.step_page = (self.pads.step_page + 1) % pages;
            }
            Pd::File(_) | Pd::Preset(_) => {
                let list = usize::from(matches!(t, Pd::Preset(_)));
                self.pads.from = self.pads.scroll[list];
            }
            Pd::Keys => self.play_map(s),
        }
    }

    pub(super) fn pads_drag(&mut self, t: Pd, x: f32, y: f32) {
        let (dx, dy) = (x - self.tap.0, y - self.tap.1);
        match t {
            Pd::Dial(d) => {
                let (i, layer) = (self.pads.chosen, self.pads.layer);
                let v = value(d, self.pads.from + (dx - dy) / TURN);
                if self.kit().and_then(|k| k.pads.get(i)).is_some_and(|p| reading(p, layer, d) == v) {
                    return;
                }
                if !std::mem::replace(&mut self.pads.turned, true) {
                    self.edit();
                }
                let Some(k) = self.kit_mut() else { return };
                let pad = k.pad_mut(i);
                match field(pad, layer, d) {
                    Some(f) => *f = v,
                    None => pad.touch_from(layer, v as u8),
                }
            }
            Pd::Wave => self.move_edge(x),
            Pd::File(_) => self.pads.scroll[0] = (self.pads.from - dy).max(0.0),
            Pd::Preset(_) => self.pads.scroll[1] = (self.pads.from - dy).max(0.0),
            _ => {}
        }
    }

    pub(super) fn pads_release(&mut self, s: &mut State, t: Pd, at: (f32, f32)) -> bool {
        let still = (at.0 - self.tap.0).hypot(at.1 - self.tap.1) < 6.0;
        match t {
            Pd::Hit(n) => {
                if let Some(live) = &self.live {
                    live.audition(self.channel, Kit::key(usize::from(n)), 0.0);
                }
            }
            Pd::Dial(_) if self.pads.turned => self.sound_pad(s),
            // Let go where it was put, a cut or an edge is heard.
            Pd::Wave if self.pads.edge.take().is_some() => self.sound_pad(s),
            Pd::File(n) if still => {
                if let Some(path) = self.pads.files.as_ref().and_then(|f| f.get(usize::from(n))).cloned() {
                    self.pads.scroll[1] = 0.0;
                    self.open_multi(s, path, 0);
                }
            }
            Pd::Preset(n) if still => {
                let path = self.pads.open.path.clone();
                self.open_multi(s, path, n);
            }
            Pd::Keys => {
                if let (Some(key), Some(live)) = (self.pads.played.take(), &self.live) {
                    live.audition(self.channel, key, 0.0);
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn pads_wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        if self.section != super::SOUND || !self.pads_open() || self.knobs_shown() {
            return false;
        }
        let Some(n) = self.pads.lists.iter().position(|r| r.hit(x, y)) else { return false };
        self.pads.scroll[n] = (self.pads.scroll[n] - dy).max(0.0);
        true
    }

    fn choose_pad(&mut self, i: usize) {
        self.pads.chosen = i.min(PADS - 1);
        self.pads.bank = (self.pads.chosen / BANK) as u8;
        self.pads.layer = 0;
    }

    fn sound_pad(&mut self, s: &mut State) {
        self.start(s);
        self.audition();
    }

    /// A pad struck: louder the higher up it is touched. After SWAP or COPY it is where the chosen one goes.
    fn pad_hit(&mut self, s: &mut State, i: usize) {
        if let Some(how) = self.pads.moving.take() {
            let from = self.pads.chosen;
            self.edit();
            if let Some(k) = self.kit_mut() {
                if how == Pd::Swap {
                    k.swap(from, i);
                } else {
                    let copy = k.pad_mut(from).clone();
                    *k.pad_mut(i) = copy;
                }
            }
            return self.choose_pad(i);
        }
        if self.pads.chosen != i {
            self.choose_pad(i);
        }
        let up =
            s.rect_of(Target::Create(Cr::Pads(Pd::Hit(i as u8)))).map_or(0.2, |r| (self.tap.1 - r.y) / r.h.max(1.0));
        let velocity = (1.05 - 0.7 * up).clamp(0.35, 1.0);
        self.start(s);
        if let Some(live) = &self.live {
            live.tap(self.channel, Kit::key(i), velocity);
        }
        self.pads.hits.retain(|h| h.0 != i);
        self.pads.hits.push((i, crate::clock::now()));
    }

    /// Puts a sound over the chosen pad's others, naming a pad that had none for it.
    fn add_layer(&mut self, s: &mut State, name: &str, source: Source) {
        let i = self.pads.chosen;
        self.edit();
        let Some(k) = self.kit_mut() else { return say(s, "Open a channel of pads first".into()) };
        let pad = k.pad_mut(i);
        if pad.layers.is_empty() {
            pad.name = name.to_owned();
        }
        if !pad.add(source) {
            return say(s, format!("A pad holds {LAYERS} layers"));
        }
        self.pads.layer = pad_layers(self.kit(), i).saturating_sub(1);
        self.sound_pad(s);
    }

    /// The pad at `at`, if the open channel's are shown there.
    pub(super) fn pad_under(&self, s: &State, (x, y): (f32, f32)) -> Option<(usize, Rect)> {
        self.kit()?;
        s.hits.iter().rev().find_map(|h| match h.target {
            Target::Create(Cr::Pads(Pd::Hit(i))) if h.rect.hit(x, y) => Some((usize::from(i), h.rect)),
            _ => None,
        })
    }

    /// What a row of the browser is on a pad: a file, or one of the built-in drums.
    pub(super) fn pad_source(what: &Browsed) -> Option<Source> {
        match what {
            Browsed::File(f) | Browsed::Sound(Sound::Sample(f, _)) => Some(Source::File(f.clone())),
            Browsed::Sound(d @ Sound::Drum(_)) => {
                let key = Channel::new("", d.clone()).step_key();
                DRUM_KEYS.iter().position(|k| *k == key).map(|n| Source::Drum(n as u8))
            }
            Browsed::Sound(_) => None,
        }
    }

    /// Puts a sound on pad `i`, over what it has, and hears it.
    pub(super) fn onto_pad(&mut self, s: &mut State, i: usize, name: &str, source: Source) {
        self.choose_pad(i);
        self.add_layer(s, name, source);
    }

    /// Puts the file `f` on the chosen pad; let go over a multi-sample, it is a channel of its own.
    pub(super) fn onto_chosen_pad(&mut self, s: &mut State, f: &Path) {
        if self.kit().is_some() {
            self.add_layer(s, &stem(f), Source::File(f.to_owned()));
        } else if self.zones_open() {
            self.add_zone(stem(f), f.to_owned(), None);
        } else {
            self.new_channel(&stem(f), Browsed::File(f.to_owned()));
        }
    }

    /// The open multi-sample's zones to lay out by hand, once it is loaded.
    pub(super) fn opened_map(&self) -> Option<pads::Map> {
        let o = &self.pads.open;
        let same =
            matches!(&self.project.channels[self.channel].sound, Sound::Multi(p, n) if (p, *n) == (&o.path, o.n));
        Some(o.loaded.as_ref().filter(|_| same)?.map(&o.path, o.n))
    }

    /// The loop the kit is cut from and pad `i`'s part of it.
    fn slice(&self, i: usize) -> Option<(Source, (f32, f32))> {
        let k = self.kit()?;
        Some((Source::File(k.cut.clone()?), k.slice(i)?))
    }

    fn recut(&mut self, how: impl FnOnce(&Look, (f32, f32), f32) -> Vec<(f32, f32)>) {
        let sense = self.pads.sense;
        let parts = {
            let Some(k) = self.kit() else { return };
            let (Some(file), Some(span)) = (k.cut.clone(), k.span()) else { return };
            let Some(look) = self.pads.look(&Source::File(file)) else { return };
            how(look, span, sense)
        };
        self.edit();
        if let Some(k) = self.kit_mut() {
            k.recut(&parts);
            let n = k.pads.len();
            self.choose_pad(self.pads.chosen.min(n.saturating_sub(1)));
        }
    }

    /// Takes hold of the cut nearest the touch, or the chosen pad's nearer edge; away from every cut the slice
    /// under it is chosen and heard.
    fn take_edge(&mut self, s: &mut State) {
        let (w, seen, x) = (self.pads.wave, self.pads.seen, self.tap.0);
        let place = |share: f32| w.x + (share - seen.0) / (seen.1 - seen.0).max(1e-6) * w.w;
        let share = seen.0 + (x - w.x) / w.w.max(1.0) * (seen.1 - seen.0);
        let i = self.pads.chosen;
        let Some(k) = self.kit() else { return };
        if self.pads.page == 2 {
            let starts = (0..k.pads.len()).filter_map(|n| Some((n, k.slice(n)?)));
            let near = starts
                .clone()
                .map(|(n, part)| (n, (place(part.0) - x).abs()))
                .filter(|c| c.1 < NEAR)
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let under = starts.clone().find(|(_, part)| (part.0..part.1).contains(&share)).map(|c| c.0);
            // Close cuts leave no room between them: there the middle of a slice still chooses it.
            let narrow = under.and_then(|n| k.slice(n)).map_or(NEAR, |p| ((place(p.1) - place(p.0)) * 0.3).min(NEAR));
            if let Some((n, _)) = near.filter(|c| c.1 < narrow) {
                self.edit();
                self.choose_pad(n);
                self.pads.edge = Some(Edge::Cut(n));
            } else if let Some(n) = under {
                self.choose_pad(n);
                self.sound_pad(s);
            }
            return;
        }
        let Some(part) = k.pads.get(i).and_then(|p| p.layers.get(self.pads.layer)).map(|l| l.part) else { return };
        let end = (place(part.1) - x).abs() < (place(part.0) - x).abs();
        self.edit();
        self.pads.edge = Some(if end { Edge::End } else { Edge::Start });
    }

    fn move_edge(&mut self, x: f32) {
        let (w, seen) = (self.pads.wave, self.pads.seen);
        let share = (seen.0 + (x - w.x) / w.w.max(1.0) * (seen.1 - seen.0)).clamp(0.0, 1.0);
        let (i, layer, edge) = (self.pads.chosen, self.pads.layer, self.pads.edge);
        let Some(k) = self.kit_mut() else { return };
        let least = 1e-3;
        if let Some(Edge::Cut(n)) = edge {
            return k.move_cut(n, share);
        }
        let Some(l) = k.pad_mut(i).layers.get_mut(layer) else { return };
        match edge {
            Some(Edge::Start) => l.part.0 = share.min(l.part.1 - least).max(0.0),
            Some(Edge::End) => l.part.1 = share.max(l.part.0 + least).min(1.0),
            _ => {}
        }
    }

    /// What else a channel's sound can become: one sample cut across pads or put on zones, an instrument recorded.
    /// Returns where the next button goes.
    pub(super) fn to_pads_chip(&self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        if !matches!(self.project.channels[self.channel].sound, Sound::Sample(..)) {
            return self.to_keys_chip(p, s, r);
        }
        let x = chip(p, s, r, "TO PADS", self.pads.chopping.is_some(), Cr::Pads(Pd::ChopOpen)) + 6.0;
        chip(p, s, Rect { x, ..r }, "TO ZONES", false, Cr::Zones(Zn::OfSample)) + 6.0
    }

    fn chop(&mut self, s: &mut State, name: String, path: PathBuf) {
        if self.pads.chopping.is_some() {
            return;
        }
        let sense = self.pads.sense;
        say(s, format!("Cutting {name} across the pads"));
        self.pads.chopping = Some((name, aside("create-chop", move || pads::chop(&path, sense))));
    }

    /// The loop's slices written into the open pattern where the loop had them, over what the channel had there.
    fn loop_to_notes(&mut self, s: &mut State) {
        let bpm = f64::from(self.project.bpm);
        let Some(notes) = self.kit().and_then(|k| {
            let look = self.pads.look(&Source::File(k.cut.clone()?))?;
            Some(k.played(look.seconds, bpm))
        }) else {
            return say(s, "Only a loop cut into slices has notes to give".into());
        };
        self.edit();
        let (pattern, channel) = (self.pattern, self.channel);
        let Some(pat) = self.project.patterns.get_mut(pattern) else { return };
        let ticks = |beats: f64| (beats * f64::from(super::PPQ)).round().max(1.0) as u32;
        let of =
            |n: &pads::Played| Note::new(ticks(n.beat + 1e-9) - u32::from(n.beat < 0.005), ticks(n.beats), n.key, 100);
        pat.notes[channel] = notes.iter().map(of).collect();
        pat.steps[channel].fill(0);
        let end = pat.notes[channel].iter().map(|n| n.at + n.len).max().unwrap_or(0);
        // Room for the whole loop, in bars.
        let bars = end.saturating_sub(STEP / 2).div_ceil(STEP * 16).max(1);
        if bars * 16 > pat.len {
            pat.resize(bars * 16);
        }
        say(s, format!("{} slices are in {}", notes.len(), self.project.patterns[pattern].name));
    }

    /// The chosen pad's note on step `n` of the page shown, put there or taken away.
    fn pad_step(&mut self, n: u32) {
        let (at, key) = ((self.pads.step_page * BANK as u32 + n) * STEP, self.pads.key());
        self.edit();
        let Some(notes) = self.notes() else { return };
        let before = notes.len();
        notes.retain(|k| !(k.pitch == key && k.at / STEP == at / STEP));
        if notes.len() == before {
            notes.push(Note::new(at, STEP, key, 100));
        }
    }

    fn open_multi(&mut self, s: &mut State, path: PathBuf, n: u16) {
        say(s, format!("Opening {}", stem(&path)));
        let from = path.clone();
        let work = move || (pads::load(&from, n).map(Arc::new), pads::presets(&from), pads::map(&from, n));
        self.pads.opening = Some((self.channel, path, n, aside("create-multi", work)));
    }

    /// A key of the multi-sample played where its picture is touched: harder the higher up.
    fn play_map(&mut self, s: &mut State) {
        let r = self.pads.keys;
        let (x, y) = ((self.tap.0 - r.x) / r.w.max(1.0), (self.tap.1 - r.y) / r.h.max(1.0));
        let key = (x * 128.0).clamp(0.0, 127.0) as u8;
        self.start(s);
        if let Some(live) = &self.live {
            live.tap(self.channel, key, (1.0 - y).clamp(0.01, 1.0));
        }
        self.pads.played = Some(key);
    }

    /// Takes in what was worked out beside the screen: looks, a loop cut up, multi-samples found and opened.
    pub(super) fn pads_tick(&mut self, s: &mut State) {
        self.pads.hits.retain(|h| crate::clock::elapsed(h.1) < FLASH);
        if let Some(look) = self.pads.looking.as_ref().and_then(|l| answer(&l.1))
            && let Some((source, _)) = self.pads.looking.take()
        {
            self.pads.keep_look(source, look);
        }
        if let Some(got) = self.pads.chopping.as_ref().and_then(|c| answer(&c.1))
            && let Some((name, _)) = self.pads.chopping.take()
        {
            match got {
                Some((kit, look, sound)) => {
                    self.edit();
                    if let Some(live) = &mut self.live
                        && let Source::File(path) = &look.source
                    {
                        live.decoded().keep(path, sound);
                    }
                    say(s, format!("{name} is cut into {} pads", kit.pads.len()));
                    self.pads.keep_look(look.source.clone(), Some(look));
                    self.channel = self.project.add_channel(&name, Sound::Kit(kit));
                    self.choose_pad(0);
                    (self.section, self.pads.page) = (super::SOUND, 2);
                }
                None => say(s, format!("{name} could not be read")),
            }
        }
        if let Some(files) = self.pads.finding.as_ref().and_then(answer) {
            (self.pads.files, self.pads.finding) = (Some(files), None);
        }
        if let Some((loaded, names, map)) = self.pads.opening.as_ref().and_then(|o| answer(&o.3))
            && let Some((channel, path, n, _)) = self.pads.opening.take()
        {
            let here = |c: &Channel| matches!(c.sound, Sound::Multi(..));
            if loaded.is_none() || !self.project.channels.get(channel).is_some_and(here) {
                return say(s, format!("{} has nothing that can be played", stem(&path)));
            }
            if let Some(live) = &mut self.live {
                live.decoded().keep_multi(&path, n, loaded.clone());
            }
            let name = names.get(usize::from(n)).cloned().unwrap_or_else(|| stem(&path));
            let sound = Sound::Multi(path.clone(), n);
            if self.project.channels[channel].sound != sound {
                self.edit();
                self.project.set_sound(channel, sound);
                self.project.channels[channel].name = name;
                self.audition();
            }
            self.pads.open = Open { path, n, names, map, loaded };
        }
    }

    /// Asks for a look at `source` unless there is one or one is being made.
    fn want_look(&mut self, source: &Source) {
        if self.pads.looking.is_none() && !self.pads.looks.iter().any(|l| l.0 == *source) {
            let of = source.clone();
            self.pads.looking = Some((source.clone(), aside("create-look", move || Look::of(&of))));
        }
    }

    /// Under the browser's own buttons: the picked sound cut across pads, or put on the open pad.
    pub(super) fn pads_from_browser(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        if self.browse == 0 {
            return 0.0;
        }
        let on = self.picked.is_some();
        let w = (r.w - 6.0) * 0.5;
        let label = if self.pads.chopping.is_some() { "CUTTING..." } else { "CUT TO PADS" };
        chip(p, s, Rect::new(r.x, r.y, w, r.h), label, on, Cr::Pads(Pd::Chop));
        if self.kit().is_some() {
            chip(p, s, Rect::new(r.x + w + 6.0, r.y, w, r.h), "ONTO THE PAD", on, Cr::Pads(Pd::AddPicked));
        }
        LINE
    }

    pub(super) fn pads_section(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let r = Rect::new(r.x + S2, r.y + S2, r.w - 2.0 * S2, r.h - 2.0 * S2);
        self.pads.lists = [Rect::new(0.0, 0.0, 0.0, 0.0); 2];
        match &self.project.channels[self.channel].sound {
            Sound::Kit(_) => {}
            Sound::Zones(_) => return self.zones_view(p, s, r),
            _ => return self.multi_view(p, s, r),
        }
        let grid = Rect::new(r.x, r.y, (r.w * 0.44).min(r.h * 1.4), r.h);
        self.pad_grid(p, s, grid);
        let right = Rect::new(grid.x + grid.w + S2, r.y, r.w - grid.w - S2, r.h);
        let on = usize::from(self.pads.page);
        let tabs = Rect::new(right.x, right.y, right.w - KNOBS - 6.0, 40.0);
        kit::tabs(p, s, tabs, &PAGES, (on, on as f32), |n| Target::Create(Cr::Pads(Pd::Page(n as u8))));
        self.knobs_chip(p, s, Rect::new(tabs.x + tabs.w + 6.0, right.y, KNOBS, 40.0));
        let body = Rect::new(right.x, right.y + 48.0, right.w, right.h - 48.0);
        match self.pads.page {
            0 => self.pad_page(p, s, body),
            1 => self.layers_page(p, s, body),
            2 => self.cuts_page(p, s, body),
            _ => self.steps_page(p, s, body),
        }
    }

    /// Sixteen pads, the first at the bottom left, and the banks under them.
    fn pad_grid(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let bank = usize::from(self.pads.bank);
        let bar = Rect::new(r.x, r.y + r.h - 40.0, r.w, 40.0);
        kit::tabs(p, s, bar, &BANKS, (bank, bank as f32), |n| Target::Create(Cr::Pads(Pd::Bank(n as u8))));
        let gap = 6.0;
        let (w, h) = ((r.w - 3.0 * gap) / 4.0, (r.h - 48.0 - 3.0 * gap) / 4.0);
        // Pads the open pattern plays right now are lit as if struck.
        let now = self.playhead().filter(|_| !self.song).map(|t| (t * STEP as f32) as u32);
        let playing = |key: u8| {
            let notes = self.project.patterns.get(self.pattern).and_then(|q| q.notes.get(self.channel));
            now.is_some_and(|t| {
                notes
                    .into_iter()
                    .flatten()
                    .any(|n| n.pitch == key && !n.mute && (n.at..n.at + n.len.min(STEP * 2)).contains(&t))
            })
        };
        let Some(kit) = self.kit() else { return };
        let any_solo = kit.pads.iter().any(|q| q.solo);
        for k in 0..BANK {
            let i = bank * BANK + k;
            let b = Rect::new(r.x + (k % 4) as f32 * (w + gap), r.y + (3 - k / 4) as f32 * (h + gap), w, h);
            let pad = kit.pads.get(i).filter(|q| !q.layers.is_empty());
            let struck = self.pads.hits.iter().find(|x| x.0 == i).map_or(0.0, |x| 1.0 - kit::ease(x.1, FLASH));
            let struck: f32 = if playing(Kit::key(i)) { 1.0 } else { struck };
            let silent = pad.is_some_and(|q| q.mute || (any_solo && !q.solo));
            let top = if pad.is_some() { 0.1 } else { 0.0 };
            let ground = if pad.is_some() && !silent { kit::INK4 } else { kit::INK2 };
            p.gradient(
                b.x,
                b.y,
                b.w,
                b.h,
                kit::R2,
                kit::mix(ground, SUGAR, top + 0.8 * struck),
                kit::mix(ground, SUGAR, 0.7 * struck),
                1.0,
                kit::LINE,
            );
            if i == self.pads.chosen {
                p.outlined(
                    b.x,
                    b.y,
                    b.w,
                    b.h,
                    kit::R2,
                    0,
                    2.0,
                    if self.pads.moving.is_some() { kit::PLAY } else { SUGAR },
                );
            }
            let ink = if struck > 0.5 {
                kit::ON_ACCENT
            } else if silent || pad.is_none() {
                kit::TEXT3
            } else {
                TEXT
            };
            if let Some(q) = pad {
                p.text_in(b.x + 6.0, b.y + b.h * 0.5 + 4.0, b.w - 12.0, Style { colour: ink, ..LABEL }, &q.name);
                // A dot for each layer past the first.
                for d in 1..q.layers.len() {
                    p.disc(b.x + b.w - 4.0 - 6.0 * d as f32, b.y + 8.0, 2.0, ink, ink);
                }
            }
            hit(s, b, Target::Create(Cr::Pads(Pd::Hit(i as u8))));
        }
    }

    fn dials(&self, p: &mut Painter, s: &mut State, r: Rect, all: &[Dial]) -> f32 {
        let empty = Pad::default();
        let pad = self.kit().and_then(|k| k.pads.get(self.pads.chosen)).unwrap_or(&empty);
        let across = ((r.w / TOUCH) as usize).clamp(1, all.len());
        let w = (r.w / across as f32).min(92.0);
        for (n, &d) in all.iter().enumerate() {
            let b = Rect::new(r.x + (n % across) as f32 * w, r.y + (n / across) as f32 * DIAL_H, w, DIAL_H);
            let v = reading(pad, self.pads.layer, d);
            let (lo, hi, _) = range(d);
            let zero = if lo < 0.0 { -lo / (hi - lo) } else { 0.0 };
            draw_dial(p, b, dial_name(d), (unit(d, v), zero), &said(d, v));
            hit(s, b, Target::Create(Cr::Pads(Pd::Dial(d))));
        }
        all.len().div_ceil(across) as f32 * DIAL_H
    }

    /// Draws `source` between shares `seen`, the parts in `bright` lit; what holds the picture is kept for touches.
    pub(super) fn draw_wave(
        &mut self,
        p: &mut Painter,
        r: Rect,
        source: &Source,
        seen: (f32, f32),
        bright: (f32, f32),
    ) {
        self.want_look(source);
        (self.pads.wave, self.pads.seen) = (r, seen);
        p.rect(r.x, r.y, r.w, r.h, kit::R2, kit::INK0);
        let Some(look) = self.pads.look(source) else {
            let failed = self.pads.looks.iter().any(|l| l.0 == *source);
            let why = if failed { "This sound cannot be read" } else { "Listening..." };
            p.text(r.x + 10.0, r.y + r.h * 0.5 + 4.0, SMALL, why);
            return;
        };
        let n = (r.w / 3.0) as usize;
        let at = |k: usize| seen.0 + (seen.1 - seen.0) * k as f32 / n as f32;
        for k in 0..n {
            let h = (look.peak(at(k), at(k + 1)).min(1.0) * r.h * 0.46).max(0.5);
            let lit = at(k + 1) > bright.0 && at(k) < bright.1;
            p.rect(
                r.x + k as f32 * 3.0,
                r.y + r.h * 0.5 - h,
                2.0,
                h * 2.0,
                1.0,
                if lit { SUGAR } else { fade(DIM, 0x60) },
            );
        }
    }

    fn pad_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let i = self.pads.chosen;
        let Some(pad) = self.kit().map(|k| k.pads.get(i).cloned().unwrap_or_default()) else { return };
        let choke = if pad.choke == 0 { "CHOKE OFF".to_owned() } else { format!("CHOKE {}", pad.choke) };
        let moving = self.pads.moving;
        let items = [
            ("MUTE", pad.mute, Pd::Mute),
            ("SOLO", pad.solo, Pd::Solo),
            ("REVERSE", pad.reverse, Pd::Reverse),
            ("HELD", pad.held, Pd::Held),
            (&choke, pad.choke > 0, Pd::Choke),
            ("SWAP", moving == Some(Pd::Swap), Pd::Swap),
            ("COPY", moving == Some(Pd::Copy), Pd::Copy),
            ("CLEAR", false, Pd::Clear),
        ];
        let mut y = r.y + self.dials(p, s, r, &PAD_DIALS) + S1;
        y += row(p, s, Rect::new(r.x, y, r.w, CHIP), &items, Cr::Pads);
        let wave = Rect::new(r.x, y, r.w, (r.y + r.h - y).min(200.0));
        if wave.h < TOUCH {
            return;
        }
        let layer = self.pads.layer.min(pad.layers.len().saturating_sub(1));
        match pad.layers.get(layer) {
            Some(l) => {
                // Its part of the sound with some room about it to pull the ends into.
                let room = (l.part.1 - l.part.0) * 0.25;
                let seen = match self.pads.edge {
                    Some(_) => self.pads.seen,
                    None => ((l.part.0 - room).max(0.0), (l.part.1 + room).min(1.0)),
                };
                self.draw_wave(p, wave, &l.source, seen, l.part);
                for e in [l.part.0, l.part.1] {
                    let x = wave.x + (e - seen.0) / (seen.1 - seen.0).max(1e-6) * wave.w;
                    p.rect(x.clamp(wave.x, wave.x + wave.w - 3.0), wave.y, 3.0, wave.h, 1.5, TEXT);
                }
                hit(s, wave, Target::Create(Cr::Pads(Pd::Wave)));
            }
            None => {
                p.text_in(wave.x, wave.y + 20.0, wave.w, SMALL, "This pad is empty: LAYERS puts sounds on it");
            }
        }
    }

    fn layers_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let i = self.pads.chosen;
        let Some(pad) = self.kit().map(|k| k.pads.get(i).cloned().unwrap_or_default()) else { return };
        self.pads.layer = self.pads.layer.min(pad.layers.len().saturating_sub(1));
        let open = self.pads.layer;
        let order = format!("PLAYS {}", pad.order.name());
        let mut items = vec![("+ DRUM", false, Pd::AddDrum), ("+ PICKED", self.picked.is_some(), Pd::AddPicked)];
        if !pad.layers.is_empty() {
            items.extend([(order.as_str(), pad.order != Order::Touch, Pd::Order), ("REMOVE", false, Pd::RemoveLayer)]);
        }
        if matches!(pad.layers.get(open).map(|l| &l.source), Some(Source::Drum(_))) {
            items.push(("NEXT DRUM", false, Pd::NextDrum));
        }
        let mut y = r.y + row(p, s, Rect::new(r.x, r.y, r.w, CHIP), &items, Cr::Pads);
        if pad.layers.is_empty() {
            let why = match &self.picked {
                Some((name, _)) => format!("Empty: + PICKED puts {name} here"),
                None => "Empty: + DRUM adds a built-in one, BROWSE picks a song or stem".to_owned(),
            };
            p.text_in(r.x, y + 16.0, r.w, SMALL, &why);
            return;
        }
        y += self.dials(p, s, Rect::new(r.x, y, r.w, DIAL_H), &LAYER_DIALS) + S1;
        let w = (r.w - 6.0) * 0.5;
        for (n, l) in pad.layers.iter().enumerate() {
            let b = Rect::new(r.x + (n % 2) as f32 * (w + 6.0), y + (n / 2) as f32 * LINE, w, CHIP);
            if b.y + b.h > r.y + r.h + 1.0 {
                break;
            }
            let on = n == open;
            p.rect(b.x, b.y, b.w, b.h, kit::R2, if on { fade(SUGAR, 0x40) } else { kit::INK3 });
            // How much of the touches it answers to, along its foot.
            if pad.order == Order::Touch {
                let to = pad.layers.get(n + 1).map_or(127, |x| x.from);
                let at = |v: u8| f32::from(v) / 127.0 * (b.w - 12.0);
                p.rect(b.x + 6.0 + at(l.from), b.y + b.h - 5.0, (at(to) - at(l.from)).max(2.0), 2.0, 1.0, SUGAR);
            }
            p.text_in(b.x + 10.0, b.y + 21.0, b.w - 20.0, Style { colour: TEXT, ..LABEL }, &source_name(&l.source));
            hit(s, b, Target::Create(Cr::Pads(Pd::Layer(n as u8))));
        }
    }

    fn cuts_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some((file, span, fit, bpm, n)) =
            self.kit().and_then(|k| Some((k.cut.clone()?, k.span()?, k.fit, k.bpm, k.pads.len())))
        else {
            let label = if self.pads.chopping.is_some() { "CUTTING..." } else { "CUT TO PADS" };
            row(p, s, Rect::new(r.x, r.y, r.w, CHIP), &[(label, self.picked.is_some(), Pd::Chop)], Cr::Pads);
            let name = self.picked.as_ref().map_or("nothing yet: pick a loop, song or stem in BROWSE", |x| &x.0);
            p.text_in(r.x, r.y + LINE + 16.0, r.w, SMALL, &format!("Cuts the picked sound at its hits: {name}"));
            return;
        };
        let sense = format!("HITS {:.0}%", self.pads.sense * 100.0);
        let tempo = bpm.map_or_else(|| "FIT".to_owned(), |b| format!("FIT {b:.0}"));
        let items = [
            ("-", false, Pd::Sense(-1)),
            (sense.as_str(), false, Pd::Hits),
            ("+", false, Pd::Sense(1)),
            ("16 EQUAL", false, Pd::Equal),
            ("CUT", false, Pd::CutHere),
            ("JOIN", false, Pd::Join),
            (&tempo, fit, Pd::Fit),
            ("TO NOTES", false, Pd::ToNotes),
        ];
        let y = r.y + row(p, s, Rect::new(r.x, r.y, r.w, CHIP), &items, Cr::Pads) + 14.0;
        p.text_in(r.x, y - 4.0, r.w, SMALL, &format!("{} - {n} slices", stem(&file)));
        let wave = Rect::new(r.x, y, r.w, (r.y + r.h - y).clamp(TOUCH, 260.0));
        let room = (span.1 - span.0) * 0.02;
        let seen = match self.pads.edge {
            Some(_) => self.pads.seen,
            None => ((span.0 - room).max(0.0), (span.1 + room).min(1.0)),
        };
        let chosen = self.pads.chosen;
        let bright = self.kit().and_then(|k| k.slice(chosen)).unwrap_or(span);
        self.draw_wave(p, wave, &Source::File(file), seen, bright);
        for i in 0..n {
            let Some(part) = self.kit().and_then(|k| k.slice(i)) else { continue };
            let x = wave.x + (part.0 - seen.0) / (seen.1 - seen.0).max(1e-6) * wave.w;
            let ink = if i == chosen { TEXT } else { fade(TEXT, 0x90) };
            p.rect(x - 0.75, wave.y, 1.5, wave.h, 0.0, ink);
            p.tri([(x - 5.0, wave.y), (x + 5.0, wave.y), (x, wave.y + 7.0)], 0.5, ink);
        }
        hit(s, wave, Target::Create(Cr::Pads(Pd::Wave)));
    }

    /// Sixteen steps of the open pattern for the chosen pad, two rows of eight.
    fn steps_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(pat) = self.project.patterns.get(self.pattern) else { return };
        let pages = pat.len.div_ceil(BANK as u32).max(1);
        self.pads.step_page = self.pads.step_page.min(pages - 1);
        let (page, key) = (self.pads.step_page, self.pads.key());
        let name = self.kit().and_then(|k| k.pads.get(self.pads.chosen)).map_or("", |q| q.name.as_str());
        p.text_in(r.x, r.y + 22.0, r.w - 110.0, LABEL, &format!("{name} in {}", pat.name));
        if pages > 1 {
            let label = format!("BAR {} OF {pages}", page + 1);
            chip(p, s, Rect::new(r.x + r.w - 104.0, r.y, 104.0, CHIP), &label, false, Cr::Pads(Pd::StepPage));
        }
        let gap = 5.0;
        let w = (r.w - 7.0 * gap) / 8.0;
        let h = ((r.h - LINE - gap) * 0.5).clamp(TOUCH, 84.0);
        let now = self.playhead().filter(|_| !self.song).map(|t| t as u32);
        for k in 0..BANK as u32 {
            let step = page * BANK as u32 + k;
            if step >= pat.len {
                break;
            }
            let b = Rect::new(r.x + (k % 8) as f32 * (w + gap), r.y + LINE + (k / 8) as f32 * (h + gap), w, h);
            let on = pat.notes[self.channel].iter().find(|n| n.pitch == key && n.at / STEP == step);
            let ground = if k / 4 % 2 == 0 { kit::INK4 } else { kit::INK3 };
            let fill = on.map_or(ground, |n| kit::mix(ground, SUGAR, 0.4 + 0.6 * f32::from(n.vel) / 127.0));
            let edge = if now == Some(step) { TEXT } else { kit::LINE };
            p.outlined(b.x, b.y, b.w, b.h, kit::R1, fill, if now == Some(step) { 2.0 } else { 1.0 }, edge);
            hit(s, b, Target::Create(Cr::Pads(Pd::Step(k as u8))));
        }
    }

    /// A list of names scrolled by hand or wheel, the one at `on` lit.
    fn names(&mut self, p: &mut Painter, s: &mut State, r: Rect, n: usize, on: Option<usize>, names: &[String]) {
        self.pads.lists[n] = r;
        let most = (names.len() as f32 * FILE_ROW - r.h).max(0.0);
        self.pads.scroll[n] = self.pads.scroll[n].min(most);
        let first = (self.pads.scroll[n] / FILE_ROW).round() as usize;
        let shown = (r.h / FILE_ROW) as usize;
        for (k, name) in names.iter().enumerate().skip(first).take(shown) {
            let b = Rect::new(r.x, r.y + (k - first) as f32 * FILE_ROW, r.w, FILE_ROW - 4.0);
            let lit = on == Some(k);
            p.rect(b.x, b.y, b.w, b.h, kit::R2, if lit { fade(SUGAR, 0x40) } else { kit::INK2 });
            p.text_in(b.x + 10.0, b.y + b.h * 0.5 + 4.0, b.w - 20.0, Style { colour: TEXT, ..LABEL }, name);
            let t = if n == 0 { Pd::File(k as u16) } else { Pd::Preset(k as u16) };
            hit(s, b, Target::Create(Cr::Pads(t)));
        }
    }

    fn multi_view(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(Sound::Multi(path, n)) = self.project.channels.get(self.channel).map(|c| c.sound.clone()) else {
            return;
        };
        if self.pads.files.is_none() && self.pads.finding.is_none() {
            self.pads.finding = Some(aside("create-find", || pads::find(own_dirs())));
        }
        // Another channel's opened: what this one plays is looked at.
        let shown = self.pads.open.path == path && self.pads.open.n == n;
        if !shown && self.pads.opening.is_none() && !path.as_os_str().is_empty() {
            self.pads.open = Open { path: path.clone(), n, ..Open::default() };
            let from = path.clone();
            let work = move || (pads::load(&from, n).map(Arc::new), pads::presets(&from), pads::map(&from, n));
            self.pads.opening = Some((self.channel, path.clone(), n, aside("create-multi", work)));
        }
        let left = Rect::new(r.x, r.y, r.w * 0.4, r.h);
        p.text_in(left.x, left.y + 24.0, left.w - 2.0 * KNOBS - 12.0, kit::CAPTION, "SFZ, SOUNDFONTS, FOLDERS");
        self.knobs_chip(p, s, Rect::new(left.x + left.w - KNOBS, left.y, KNOBS, 40.0));
        let own = Rect::new(left.x + left.w - 2.0 * KNOBS - 6.0, left.y, KNOBS, 40.0);
        let (label, t) = if path.as_os_str().is_empty() { ("EMPTY", Zn::New) } else { ("ZONES", Zn::Own) };
        chip(p, s, own, label, false, Cr::Zones(t));
        let list = Rect::new(left.x, left.y + 46.0, left.w, left.h - 46.0);
        let files = self.pads.files.clone().unwrap_or_default();
        if files.is_empty() {
            let why = if self.pads.finding.is_some() { "Looking..." } else { "None found in your music or downloads" };
            p.text_in(list.x, list.y + 20.0, list.w, SMALL, why);
        }
        let names: Vec<String> = files.iter().map(|f| stem(f)).collect();
        self.names(p, s, list, 0, files.iter().position(|f| *f == path), &names);
        let right = Rect::new(left.x + left.w + S2, r.y, r.w - left.w - S2, r.h);
        if path.as_os_str().is_empty() {
            p.text_in(right.x, right.y + 34.0, right.w, SMALL, "Tap one to play it on this channel");
            return;
        }
        // The keys along, how hard they are struck up: each region where it answers.
        let map = Rect::new(right.x, right.y, right.w, (right.h * 0.42).clamp(TOUCH * 2.0, 220.0));
        self.pads.keys = map;
        p.rect(map.x, map.y, map.w, map.h, kit::R2, kit::INK0);
        for (i, (keys, hard)) in self.pads.open.map.iter().enumerate() {
            let x = |k: u8| map.x + f32::from(k) / 128.0 * map.w;
            let y = |v: u8| map.y + (1.0 - f32::from(v) / 128.0) * map.h;
            let (x0, y0) = (x(keys.0), y(hard.1 + 1));
            let ink = fade(if i % 2 == 0 { SUGAR } else { kit::NOTE }, 0x70);
            p.outlined(
                x0,
                y0,
                (x(keys.1 + 1) - x0 - 0.5).max(1.0),
                (y(hard.0) - y0 - 0.5).max(1.0),
                1.5,
                ink,
                0.5,
                kit::INK0,
            );
        }
        for octave in 1..11u8 {
            let x = map.x + f32::from(octave * 12) / 128.0 * map.w;
            p.rect(x, map.y + map.h - 8.0, 1.0, 8.0, 0.0, TEXT);
        }
        if let Some(k) = self.pads.played {
            p.rect(map.x + f32::from(k) / 128.0 * map.w, map.y, (map.w / 128.0).max(2.0), map.h, 0.0, TEXT);
        }
        hit(s, map, Target::Create(Cr::Pads(Pd::Keys)));
        let below = Rect::new(right.x, map.y + map.h + S2, right.w, right.y + right.h - map.y - map.h - S2);
        if self.pads.opening.is_some() {
            p.text(below.x, below.y + 16.0, SMALL, "Opening...");
        } else if self.pads.open.names.len() > 1 {
            let names = std::mem::take(&mut self.pads.open.names);
            self.names(p, s, below, 1, Some(usize::from(n)), &names);
            self.pads.open.names = names;
        } else {
            p.text_in(below.x, below.y + 16.0, below.w, SMALL, "Touch the picture to play: higher up is harder");
        }
    }
}

fn pad_layers(kit: Option<&Kit>, i: usize) -> usize {
    kit.and_then(|k| k.pads.get(i)).map_or(0, |p| p.layers.len())
}

#[cfg(test)]
mod tests {
    use super::super::{SOUND, sounds};
    use super::*;
    use crate::create::PPQ;
    use crate::state::View;

    fn state() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        let i = sounds().iter().position(|x| x.0 == "Drum pads").unwrap();
        s.create.item(i);
        s
    }

    fn press(s: &mut State, t: Pd) {
        s.create_press(Cr::Pads(t), (0.0, 0.0));
        s.create_release(Cr::Pads(t), (0.0, 0.0));
    }

    fn kit(s: &State) -> &Kit {
        s.create.kit().expect("pads")
    }

    #[test]
    fn drum_pads_open_in_the_sound_section_ready_to_play() {
        let mut s = state();
        assert_eq!(s.create.section, SOUND);
        press(&mut s, Pd::Hit(2));
        assert_eq!((s.create.pads.chosen, s.create.pads.key()), (2, 38));
        assert_eq!(kit(&s).pads[2].name, "Snare");
        for t in [Pd::Reverse, Pd::Held, Pd::Choke, Pd::Choke, Pd::Mute] {
            press(&mut s, t);
        }
        let p = &kit(&s).pads[2];
        assert!(p.reverse && p.held && p.mute && p.choke == 2);
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert!(!kit(&s).pads[2].mute);
    }

    #[test]
    fn a_dial_turns_its_value_and_one_undo_takes_it_back() {
        let mut s = state();
        let turn = |s: &mut State, d: Dial, by: f32| {
            s.create_press(Cr::Pads(Pd::Dial(d)), (100.0, 100.0));
            s.create_drag(Cr::Pads(Pd::Dial(d)), 100.0 + by * 0.5, 100.0);
            s.create_drag(Cr::Pads(Pd::Dial(d)), 100.0 + by, 100.0);
            s.create_release(Cr::Pads(Pd::Dial(d)), (100.0 + by, 100.0));
        };
        turn(&mut s, Dial::Pitch, 50.0);
        assert_eq!(kit(&s).pads[0].semis, 12.0, "a quarter of its way");
        turn(&mut s, Dial::Decay, 100.0);
        assert!((kit(&s).pads[0].decay - 625.0).abs() < 1.0);
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!((kit(&s).pads[0].decay, kit(&s).pads[0].semis), (0.0, 12.0));
        for d in PAD_DIALS.iter().chain(&LAYER_DIALS) {
            for k in 0..=10 {
                let v = value(*d, k as f32 / 10.0);
                assert!((value(*d, unit(*d, v)) - v).abs() < 0.11, "{d:?} at {v}");
                assert!(!said(*d, v).is_empty());
            }
        }
    }

    #[test]
    fn pads_are_layered_swapped_copied_and_cleared() {
        let mut s = state();
        press(&mut s, Pd::AddDrum);
        press(&mut s, Pd::NextDrum);
        let p = &kit(&s).pads[0];
        assert_eq!((p.layers.len(), &p.layers[1].source, p.name.as_str()), (2, &Source::Drum(1), "Kick"));
        press(&mut s, Pd::Order);
        assert_eq!(kit(&s).pads[0].order, Order::All);
        press(&mut s, Pd::Swap);
        press(&mut s, Pd::Hit(4));
        assert_eq!((pad_layers(Some(kit(&s)), 4), pad_layers(Some(kit(&s)), 0), s.create.pads.chosen), (2, 0, 4));
        press(&mut s, Pd::Copy);
        press(&mut s, Pd::Hit(20));
        assert_eq!((pad_layers(Some(kit(&s)), 20), s.create.pads.bank), (2, 1));
        press(&mut s, Pd::Clear);
        assert_eq!(pad_layers(Some(kit(&s)), 20), 0);
        s.create.picked = Some(("Horns".into(), "/x/horns.wav".into()));
        press(&mut s, Pd::AddPicked);
        assert_eq!(kit(&s).pads[20].name, "Horns");
    }

    #[test]
    fn steps_put_the_pads_notes_in_the_pattern() {
        let mut s = state();
        press(&mut s, Pd::Hit(3));
        press(&mut s, Pd::Step(4));
        press(&mut s, Pd::Step(12));
        press(&mut s, Pd::Step(4));
        let c = &s.create;
        let notes = &c.project.patterns[c.pattern].notes[c.channel];
        assert_eq!(notes.iter().map(|n| (n.at, n.pitch)).collect::<Vec<_>>(), [(12 * STEP, 39)]);
    }

    /// A channel cut from a two-bar loop at 120, its look kept as if it had been read.
    fn cut(s: &mut State) {
        let path = PathBuf::from("/x/loop.wav");
        let dir =
            std::env::temp_dir().join(format!("create-cuts-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("loop.wav");
        let frames = 4 * 44_100;
        let hit = |i: usize| (-((i % 22_050) as f32) / 1500.0).exp() * ((i % 22_050) as f32 * 0.09).sin() * 0.8;
        let flat: Vec<f32> = (0..frames).flat_map(|i| [hit(i); 2]).collect();
        std::fs::write(&real, crate::sounds::wav(2, 44_100, &flat)).unwrap();
        let look = Look::of(&Source::File(real)).unwrap();
        let _ = std::fs::remove_dir_all(dir);
        let parts = look.equal((0.0, 1.0), 4);
        s.create.channel = s.create.project.add_channel("Loop", Sound::Kit(Kit::slices(&path, &parts, Some(120.0))));
        s.create.pads.keep_look(Source::File(path), Some(look));
        (s.create.pads.page, s.create.section) = (2, SOUND);
    }

    #[test]
    fn a_loop_is_cut_anew_and_its_slices_become_notes() {
        let mut s = state();
        cut(&mut s);
        press(&mut s, Pd::Hits);
        assert_eq!(kit(&s).pads.len(), 8, "a slice a hit");
        press(&mut s, Pd::ToNotes);
        let c = &s.create;
        let pat = &c.project.patterns[c.pattern];
        let notes = &pat.notes[c.channel];
        assert_eq!((notes.len(), notes[0].at, notes[0].pitch, notes[7].pitch, pat.len), (8, 0, 36, 43, 32));
        assert!(notes[1].at.abs_diff(PPQ) <= 1, "a beat in: {}", notes[1].at);
        press(&mut s, Pd::Join);
        assert_eq!(kit(&s).pads.len(), 8, "the first has none before it");
        press(&mut s, Pd::Hit(3));
        press(&mut s, Pd::CutHere);
        assert_eq!((kit(&s).pads.len(), s.create.pads.chosen), (9, 4));
        press(&mut s, Pd::Join);
        assert_eq!((kit(&s).pads.len(), s.create.pads.chosen), (8, 3));
        press(&mut s, Pd::Equal);
        assert_eq!(kit(&s).pads.len(), 16);
        press(&mut s, Pd::Fit);
        assert!(!kit(&s).fit);
    }

    #[test]
    fn a_sample_channel_is_cut_into_a_channel_of_pads_and_its_knobs_open() {
        let dir = std::env::temp_dir().join(format!("create-topads-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("loop.wav");
        let hit = |i: usize| (-((i % 11_025) as f32) / 900.0).exp() * ((i % 11_025) as f32 * 0.09).sin() * 0.8;
        let flat: Vec<f32> = (0..88_200).flat_map(|i| [hit(i); 2]).collect();
        std::fs::write(&path, crate::sounds::wav(2, 44_100, &flat)).unwrap();
        let mut s = state();
        s.create.channel = s.create.project.add_channel("Loop", Sound::Sample(path, Default::default()));
        super::super::tests::paint_at(&mut s, 890.0, 411.0);
        assert!(s.rect_of(Target::Create(Cr::Pads(Pd::ChopOpen))).is_some());
        press(&mut s, Pd::ChopOpen);
        for _ in 0..500 {
            if s.create.pads.chopping.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            super::super::tests::paint_at(&mut s, 890.0, 411.0);
        }
        assert_eq!((kit(&s).pads.len(), s.create.pads.page), (8, 2));
        let knobs = Cr::Fx(super::super::fxui::Fx::Knobs);
        assert!(s.rect_of(Target::Create(knobs)).is_some_and(|r| r.w >= TOUCH));
        s.create_press(knobs, (0.0, 0.0));
        s.create_release(knobs, (0.0, 0.0));
        super::super::tests::paint_at(&mut s, 890.0, 411.0);
        assert!(s.rect_of(Target::Create(Cr::Pads(Pd::Hit(0)))).is_none(), "its knobs in place of the pads");
        assert!(s.rect_of(Target::Create(knobs)).is_some(), "and the way back");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_cut_follows_the_finger_and_a_tap_between_cuts_chooses() {
        let mut s = state();
        cut(&mut s);
        super::super::tests::paint_at(&mut s, 1600.0, 1000.0);
        let (w, seen) = (s.create.pads.wave, s.create.pads.seen);
        let x = |share: f32| w.x + (share - seen.0) / (seen.1 - seen.0) * w.w;
        let t = Cr::Pads(Pd::Wave);
        s.create_press(t, (x(0.25) + 4.0, w.y + 20.0));
        s.create_drag(t, x(0.3), w.y + 20.0);
        s.create_release(t, (x(0.3), w.y + 20.0));
        assert!((kit(&s).slice(1).unwrap().0 - 0.3).abs() < 1e-3);
        s.create_press(t, (x(0.62), w.y + 20.0));
        s.create_release(t, (x(0.62), w.y + 20.0));
        assert_eq!(s.create.pads.chosen, 2);
        s.create.pads.page = 0;
        super::super::tests::paint_at(&mut s, 1600.0, 1000.0);
        let (w, seen) = (s.create.pads.wave, s.create.pads.seen);
        let x = |share: f32| w.x + (share - seen.0) / (seen.1 - seen.0) * w.w;
        s.create_press(t, (x(0.75), w.y + 20.0));
        s.create_drag(t, x(0.7), w.y + 20.0);
        assert!((kit(&s).slice(2).unwrap().1 - 0.7).abs() < 1e-3, "the end pulled in");
    }

    #[test]
    fn every_page_is_drawn_with_room_to_touch() {
        for (w, h) in [(772.0, 360.0), (890.0, 411.0), (1600.0, 1000.0)] {
            for page in 0..PAGES.len() as u8 {
                let mut s = state();
                if page == 2 {
                    cut(&mut s);
                } else {
                    press(&mut s, Pd::AddDrum);
                }
                s.create.pads.page = page;
                super::super::tests::paint_at(&mut s, w, h);
                let mine: Vec<(Pd, Rect)> = s
                    .hits
                    .iter()
                    .filter_map(|x| if let Target::Create(Cr::Pads(t)) = x.target { Some((t, x.rect)) } else { None })
                    .collect();
                assert_eq!(mine.iter().filter(|x| matches!(x.0, Pd::Hit(_))).count(), BANK);
                let has = |t: Pd| mine.iter().any(|x| x.0 == t);
                assert!(
                    [Pd::Clear, Pd::Layer(1), Pd::ToNotes, Pd::Step(15)].map(has)[usize::from(page)],
                    "{page} at {w}"
                );
                assert!(page > 2 || page == 1 || has(Pd::Wave), "{page} at {w}");
                for (t, r) in mine {
                    assert!(r.w >= 44.0 && r.h >= 36.0, "{t:?} at {w}: {r:?}");
                    assert!(r.x >= -0.5 && r.x + r.w <= w + 0.5 && r.y + r.h <= h + 6.5, "{t:?} at {w}: {r:?}");
                }
            }
        }
    }

    #[test]
    fn a_multi_sample_is_picked_from_those_found() {
        let dir = std::env::temp_dir().join(format!("create-multis-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["Bell C3.wav", "Bell C5.wav"] {
            let flat: Vec<f32> = (0..2000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
            std::fs::write(dir.join(n), crate::sounds::wav(2, 44_100, &flat)).unwrap();
        }
        let mut s = state();
        let i = sounds().iter().position(|x| x.0 == "Multi-sample").unwrap();
        s.create.item(i);
        s.create.pads.files = Some(vec![dir.clone()]);
        super::super::tests::paint_at(&mut s, 890.0, 411.0);
        let r = s.rect_of(Target::Create(Cr::Pads(Pd::File(0)))).expect("the folder is listed");
        assert!(r.h >= 44.0);
        press(&mut s, Pd::File(0));
        for _ in 0..500 {
            if s.create.pads.opening.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            super::super::tests::paint_at(&mut s, 890.0, 411.0);
        }
        let c = &s.create.project.channels[s.create.channel];
        assert_eq!(c.sound, Sound::Multi(dir.clone(), 0));
        assert_eq!((c.name.clone(), s.create.pads.open.map.len()), (stem(&dir), 2));
        assert!(s.rect_of(Target::Create(Cr::Pads(Pd::Keys))).is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Every page as pictures at the phone's landscape size and a desktop's, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (tag, w, h, scale) in [("phone", 2316u32, 1080u32, 2.6f32), ("desktop", 1920, 1080, 1.0)] {
            for page in 0..5u8 {
                let mut s = state();
                match page {
                    2 => {
                        cut(&mut s);
                        press(&mut s, Pd::Hits);
                        press(&mut s, Pd::Hit(3));
                    }
                    4 => {
                        s.create.channel =
                            s.create.project.add_channel("Piano", Sound::Multi("/x/Piano.sf2".into(), 1));
                        let files = ["Bells", "Piano", "Strings", "Upright bass"];
                        s.create.pads.files = Some(files.iter().map(|f| format!("/x/{f}.sf2").into()).collect());
                        let names = ["Grand", "Bright", "Honky tonk", "Electric"].map(str::to_owned).to_vec();
                        let map = (0..10u8).flat_map(|k| {
                            let keys = (20 + k * 9, 28 + k * 9);
                            [(keys, (1, 60)), (keys, (61, 127))]
                        });
                        s.create.pads.open =
                            Open { path: "/x/Piano.sf2".into(), n: 1, names, map: map.collect(), loaded: None };
                    }
                    _ => {
                        for t in [Pd::Hit(2), Pd::AddDrum, Pd::NextDrum, Pd::AddDrum, Pd::Step(4), Pd::Step(12)] {
                            press(&mut s, t);
                        }
                    }
                }
                s.create.pads.page = page.min(3);
                let (lw, lh) = (w as f32 / scale, h as f32 / scale);
                let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../../res/fonts/Inter.ttf")));
                for _ in 0..40 {
                    p.begin(scale);
                    super::super::super::paint(&mut p, &mut s, lw, lh);
                    if s.create.pads.looking.is_none() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
                gpu.render(&mut p, 0);
                gpu.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for c in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[c[2], c[1], c[0]]);
                        }
                    }
                    let name = ["pad", "layers", "cuts", "steps", "multi"][usize::from(page)];
                    std::fs::write(format!("{dir}/{tag}-{name}.ppm"), out).unwrap();
                });
            }
        }
    }
}
