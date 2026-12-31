//! The SOUND section of a channel of pads: sixteen at a time to play, each with its sound, shape, layers and steps,
//! the cuts of a loop spread across them, and whole kits; and of a multi-sample: the files found, their presets and
//! their keys.

mod dials;
mod hints;
mod kits;
mod menu;
mod shape;
mod slices;
mod steps;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use self::dials::Dial;
pub use self::hints::hint;
pub use self::menu::Menu;
use self::menu::source_name;
use super::kit::{self, S1, S2, S3};
use super::rack_drop::Browsed;
use super::style_icons::Icon;
use super::zones::Zn;
use super::{Cr, Create, DIM, LABEL, SMALL, STEP, SUGAR, Sound, TEXT, TOUCH, chip, fade, hit, own_dirs, say, stem};
use crate::create::Channel;
use crate::create::live::By;
use crate::create::look;
use crate::create::pads::{self, BANK, Kit, LAYERS, Loaded, Look, Order, PADS, Pad, Source};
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
    /// A list opened from its button, a row of it taken, and a tap beside it.
    Menu(Menu),
    Pick(u16),
    Shut,
    /// Which pads the knobs turn; which part of a pad's shape is shown; its envelope and its filter pulled at.
    Scope,
    Part(u8),
    Curve,
    Response,
    /// The pads play the chosen one, each harder than the last.
    Levels,
    /// The chosen pad's part of its sound, or the whole loop's cuts: a drag moves the nearest edge.
    Wave,
    Order,
    Layer(u8),
    /// The sound picked in the browser put over the pad's others; the open layer turned round.
    AddPicked,
    Turned,
    RemoveLayer,
    /// The sound picked in the browser, or the open channel's, cut across the pads of a new channel.
    Chop,
    ChopOpen,
    /// The sound picked, cut across the pads of this kit that are free.
    ChopHere,
    CutHere,
    Join,
    Fit,
    Zoom,
    /// A step of the chosen pad, one of a pad's row, and that row's name.
    Step(u8),
    Cell(u8, u8),
    Row(u8),
    StepPage,
    /// The chosen pad's name typed anew.
    Rename,
    /// A kit put on the pads, this one kept, and one with nothing on it.
    Kit(u16),
    KeepKit,
    EmptyKit,
    /// Of the multi-samples found: one opened, one of its presets, its keys played.
    File(u16),
    Preset(u16),
    Keys,
}

/// A part of a file a pad plays: the channel by its id in the engine, the pad and its layer, and the part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub channel: u16,
    pub pad: usize,
    pub layer: usize,
    pub part: (f32, f32),
}

/// A pad held in a roll: which was pressed, the engine's track and the key it strikes, and how hard, from the height `y` it was
/// touched at.
#[derive(Clone, Copy, Debug)]
struct Rolling {
    pad: u8,
    track: u16,
    key: u8,
    from: f32,
    vel: f32,
    y: f32,
    /// The engine's ticks between its strikes.
    every: i64,
}

/// What the next pad tapped does with the chosen one: trades places with it, or takes a copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Moving {
    Swap,
    Copy,
}

const PAGES: [&str; 6] = ["Pad", "Shape", "Layers", "Slices", "Steps", "Kits"];
/// The places of [`PAGES`].
const SHAPE: u8 = 1;
const SLICES: u8 = 3;
const STEPS: u8 = 4;
const KITS: u8 = 5;
/// Taller than this, the pages leave room for another under them.
const TWO: f32 = 620.0;
/// Narrower than this and taller than wide, the page stands under the pads.
const UPRIGHT: f32 = 640.0;
/// Two taps on a dial this close put it back where it starts.
const TWICE: Duration = Duration::from_millis(350);
const BANKS: [&str; PADS / BANK] = ["A", "B", "C", "D"];
/// Points a finger goes to turn a dial all the way.
pub(super) const TURN: f32 = 200.0;
/// How near a cut a finger takes hold of it.
pub(super) const NEAR: f32 = 24.0;
/// How long a pad stays lit once hit.
const FLASH: Duration = Duration::from_millis(220);
/// Sounds whose looks are kept.
const LOOKS: usize = 12;
/// The height of a row of tools, and of a layer's.
const TOOL: f32 = 48.0;
const LINE: f32 = 42.0;
pub(super) const DIAL_H: f32 = 62.0;
const FILE_ROW: f32 = 48.0;
/// The width of the switches under the pads, and of the one to the instrument's knobs.
const LEVELS: f32 = 56.0;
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
    /// The end of the last slice.
    Tail,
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
    /// The channel last shown, by its id in the engine.
    on: Option<u16>,
    chosen: usize,
    bank: u8,
    page: u8,
    layer: usize,
    step_page: u32,
    sense: f32,
    moving: Option<Moving>,
    /// Which pads the knobs turn, the part of the shape shown, and the corner of the envelope a finger holds.
    scope: u8,
    part: u8,
    corner: Option<usize>,
    curve: Rect,
    response: Rect,
    /// The pads play the chosen one's sixteen levels.
    levels: bool,
    /// The engine's ticks between the strikes of a held pad, 0 for one strike; and the pads held so.
    roll: u32,
    rolling: Vec<Rolling>,
    /// The pads down without a roll: which was pressed, and the track and key it struck.
    down: Vec<(u8, u16, u8)>,
    /// The list open and the button it opened from, how far it is scrolled, and where it stands.
    menu: Option<(Menu, Rect)>,
    menu_scroll: f32,
    menu_box: Rect,
    /// The channel and pad the next key played on a keyboard is for.
    hearing: Option<(usize, usize)>,
    /// The part of the loop looked at closely, and the shares of it under two fingers.
    view: Option<(f32, f32)>,
    pinch: Option<(f32, f32)>,
    /// Counts what is dealt out by chance, so each time it comes out another way.
    seed: u32,
    writing: Option<Slot<Result<usize, String>>>,
    stroke: Option<steps::Stroke>,
    laid: steps::Laid,
    step_box: Rect,
    step_scroll: f32,
    shelf: kits::Shelf,
    /// The dial touched last, and when.
    tapped: Option<(Dial, Instant)>,
    /// A key of the computer's keyboard's pad, let go of a moment after.
    ringing: Vec<(u16, u8, Instant)>,
    hits: Vec<(usize, Instant)>,
    /// Looks made, the newest last; None for a sound that would not open.
    looks: Vec<(Source, Option<Look>)>,
    looking: Option<(Source, Slot<Option<Look>>)>,
    /// The sound being cut: its name, the channel whose free pads it goes on by its id, and it once it is.
    chopping: Option<(String, Option<u16>, Slot<Chopped>)>,
    /// The wave as last drawn and the shares of the sound at its sides.
    wave: Rect,
    seen: (f32, f32),
    edge: Option<Edge>,
    /// The kit as it was when that was taken hold of.
    before: Option<Box<Kit>>,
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
            on: None,
            chosen: 0,
            bank: 0,
            page: 0,
            layer: 0,
            step_page: 0,
            sense: pads::SENSE,
            moving: None,
            scope: 0,
            part: 0,
            corner: None,
            curve: none,
            response: none,
            levels: false,
            roll: 0,
            rolling: Vec::new(),
            down: Vec::new(),
            menu: None,
            menu_scroll: 0.0,
            menu_box: none,
            hearing: None,
            view: None,
            pinch: None,
            seed: 0,
            writing: None,
            stroke: None,
            laid: steps::Laid::default(),
            step_box: none,
            step_scroll: 0.0,
            shelf: kits::Shelf::default(),
            tapped: None,
            ringing: Vec::new(),
            hits: Vec::new(),
            looks: Vec::new(),
            looking: None,
            chopping: None,
            wave: none,
            seen: (0.0, 1.0),
            edge: None,
            before: None,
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
    /// Whether a song is being cut across the pads.
    pub fn cutting(&self) -> bool {
        self.chopping.is_some()
    }

    pub fn busy(&self) -> bool {
        self.looking.is_some()
            || self.chopping.is_some()
            || self.finding.is_some()
            || self.opening.is_some()
            || self.writing.is_some()
            || self.shelf.busy()
            || !self.hits.is_empty()
            || !self.ringing.is_empty()
    }

    /// Another song is open: what was under way for a channel of the last one is not for this one's.
    pub(super) fn new_song(&mut self) {
        (self.shelf, self.chopping, self.opening) = (kits::Shelf::default(), None, None);
        (self.menu, self.moving, self.hearing, self.view) = (None, None, None, None);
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

/// Tools in a row along `r`, each its mark over its word, on to a next row when they do not fit; the height taken.
fn tools(p: &mut Painter, s: &mut State, r: Rect, items: &[(&str, bool, Pd)]) -> f32 {
    let (mut x, mut y) = (r.x, r.y);
    let wide = |label, t| kit::tool_width(p, super::mark_of(Cr::Pads(t)).map(|m| m.0), label, true);
    let all: f32 = items.iter().map(|i| wide(i.0, i.2)).sum();
    // Set close where that saves a row.
    let gap = if all <= r.w && all + 2.0 * items.len() as f32 > r.w { 0.0 } else { 2.0 };
    for &(label, on, t) in items {
        let t = Cr::Pads(t);
        let mark = super::mark_of(t).map(|m| m.0);
        let w = kit::tool_width(p, mark, label, true).min(r.w);
        if x + w > r.x + r.w + 0.5 {
            (x, y) = (r.x, y + TOOL + 2.0);
        }
        let look = if on { kit::Look::On(SUGAR) } else { kit::Look::Quiet };
        kit::small_tool(p, s, Rect::new(x, y, w, TOOL), (mark, label), look, Target::Create(t));
        x += w + gap;
    }
    y + TOOL + 2.0 - r.y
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

    /// The chosen pad's key.
    pub(super) fn pad_key(&self) -> u8 {
        self.kit().map_or(0, |k| k.key_of(self.pads.chosen))
    }

    /// Pad `i`'s colour: its own, else its channel's.
    fn pad_hue(&self, i: usize) -> u32 {
        let own = self.kit().and_then(|k| k.pads.get(i)).map_or(0, |p| usize::from(p.colour));
        match crate::create::COLOURS.get(own) {
            Some(&c) if c != 0 => sugar_ui::rgb(c),
            _ => self.tint(self.channel),
        }
    }

    /// Whether pad `i` is muted, or another is heard alone.
    fn pad_silent(&self, i: usize) -> bool {
        self.kit().is_some_and(|k| {
            let any = k.pads.iter().any(|q| q.solo);
            k.pads.get(i).is_some_and(|q| q.mute || (any && !q.solo))
        })
    }

    /// How lit pad `i` is: all the way as the open pattern plays it, falling since it was struck.
    fn pad_struck(&self, i: usize) -> f32 {
        let struck = self.pads.hits.iter().find(|x| x.0 == i).map_or(0.0, |x| 1.0 - kit::ease(x.1, FLASH));
        let Some(now) = self.playhead().filter(|_| !self.song).map(|t| (t * STEP as f32) as u32) else { return struck };
        let key = self.kit().map_or(0, |k| k.key_of(i));
        let notes = self.project.patterns.get(self.pattern).and_then(|q| q.notes.get(self.channel));
        let on = |n: &super::Note| n.pitch == key && !n.mute && (n.at..n.at + n.len.min(STEP * 2)).contains(&now);
        if notes.into_iter().flatten().any(on) { 1.0 } else { struck }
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
        (self.pads.edge, self.pads.turned, self.pads.hearing) = (None, false, None);
        let i = self.pads.chosen;
        match t {
            Pd::Hit(n) => self.pad_hit(s, usize::from(n)),
            Pd::Bank(n) => self.pads.bank = n,
            Pd::Page(n) => self.pads.page = n,
            Pd::Dial(d) => {
                let layer = self.pads.layer;
                let now =
                    self.kit().and_then(|k| k.pads.get(i)).map_or(0.0, |p| dials::turn(&mut p.clone(), layer, d, None));
                self.pads.from = dials::unit(d, now);
                let last = self.pads.tapped.replace((d, crate::clock::now()));
                if last.is_some_and(|l| l.0 == d && crate::clock::elapsed(l.1) < TWICE) {
                    self.pads.tapped = None;
                    self.edit();
                    self.turn_dial(d, |p| dials::start(d, p));
                    let now = self.kit().and_then(|k| k.pads.get(i)).map_or(0.0, |p| dials::start(d, p));
                    self.pads.from = dials::unit(d, now);
                    self.sound_pad(s);
                }
            }
            // All the pads turned by it go the way the chosen one does.
            Pd::Reverse => {
                let on = !self.kit().and_then(|k| k.pads.get(i)).is_some_and(|p| p.reverse);
                self.change_all(|p| p.reverse = on);
            }
            Pd::Held => {
                let on = !self.kit().and_then(|k| k.pads.get(i)).is_some_and(|p| p.held);
                self.change_all(|p| p.held = on);
            }
            Pd::Mute => self.change(|p| p.mute = !p.mute),
            Pd::Solo => self.change(|p| p.solo = !p.solo),
            Pd::Menu(m) => self.pad_menu_open(s, m),
            Pd::Pick(_) => self.pads.from = self.pads.menu_scroll,
            Pd::Shut => self.pads.menu = None,
            Pd::Scope => self.pads.scope = (self.pads.scope + 1) % shape::SCOPES.len() as u8,
            Pd::Part(n) => self.pads.part = n,
            Pd::Curve | Pd::Response => self.shape_press(t),
            Pd::Levels => self.pads.levels ^= true,
            // A pad with no sound shows no name to type over.
            Pd::Rename if pad_layers(self.kit(), i) > 0 => self.rename(s, super::Named::Pad(i)),
            Pd::Rename => {}
            Pd::Wave => self.take_edge(s),
            Pd::Order => self.change(|p| {
                let at = Order::ALL.iter().position(|o| *o == p.order).unwrap_or(0);
                p.order = Order::ALL[(at + 1) % Order::ALL.len()];
            }),
            Pd::Layer(n) => self.pads.layer = usize::from(n),
            Pd::AddPicked => match self.picked.clone() {
                Some((name, path)) => self.add_layer(s, &name, Source::File(path)),
                None => say(s, "Pick a song or a stem in Browse first".into()),
            },
            Pd::Turned => {
                let layer = self.pads.layer;
                self.change(|p| {
                    if let Some(l) = p.layers.get_mut(layer) {
                        l.reverse = !l.reverse;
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
                Some((name, path)) => self.chop(s, name, path, None),
                None => say(s, "Pick a song or a stem in Browse first".into()),
            },
            Pd::ChopHere => match self.picked.clone() {
                Some((name, path)) => self.chop(s, name, path, Some(self.channel)),
                None => say(s, "Pick a song or a stem in Browse first".into()),
            },
            Pd::ChopOpen => {
                let open = self.project.channels.get(self.channel);
                if let Some((name, Sound::Sample(path, _))) = open.map(|c| (c.name.clone(), c.sound.clone())) {
                    self.chop(s, name, path, None);
                }
            }
            Pd::CutHere => {
                let Some((source, part)) = self.slice(i) else { return };
                let at = self.pads.look(&source).map_or((part.0 + part.1) * 0.5, |l| l.middle(part));
                self.edit();
                if let Some(n) = self.kit_mut().and_then(|k| k.cut_slice(i, at)) {
                    self.choose_pad(n);
                } else {
                    say(s, "No room for another cut".into());
                }
            }
            Pd::Join => {
                self.edit();
                if let Some(before) = self.kit_mut().and_then(|k| k.join(i)) {
                    self.choose_pad(before);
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
            Pd::Zoom => self.zoom_press(),
            Pd::Step(n) => self.pad_step_press(i, u32::from(n)),
            Pd::Cell(pad, n) => self.pad_step_press(usize::from(pad), u32::from(n)),
            Pd::Row(_) => self.pads.from = self.pads.step_scroll,
            Pd::Kit(_) => self.pads.from = self.pads.shelf.scroll,
            Pd::KeepKit => self.keep_kit(s),
            Pd::EmptyKit => self.empty_kit(),
            Pd::StepPage => self.pads.step_page = (self.pads.step_page + 1) % self.step_pages(),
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
                let turn = if self.fine_drag { 4.0 * TURN } else { TURN };
                let v = dials::value(d, self.pads.from + (dx - dy) / turn, self.fine_drag);
                let now = self.kit().and_then(|k| k.pads.get(i)).map(|p| dials::turn(&mut p.clone(), layer, d, None));
                if now == Some(v) || (!self.pads.turned && dx.hypot(dy) < 2.0) {
                    return;
                }
                if !std::mem::replace(&mut self.pads.turned, true) {
                    self.edit();
                    // Turned, it was no tap.
                    self.pads.tapped = None;
                }
                self.turn_dial(d, |_| v);
            }
            Pd::Curve | Pd::Response => self.shape_drag(t, x, y),
            Pd::Step(_) | Pd::Cell(..) => self.pad_step_drag(x, y),
            Pd::Row(_) => self.pads.step_scroll = (self.pads.from - dy).max(0.0),
            Pd::Kit(_) => self.pads.shelf.scroll = (self.pads.from - dy).max(0.0),
            Pd::Pick(_) => self.pads.menu_scroll = (self.pads.from - dy).max(0.0),
            Pd::Wave => self.move_edge(x),
            // Up is harder, down softer, while a pad is held in a roll.
            Pd::Hit(n) => {
                let Some(r) = self.pads.rolling.iter_mut().find(|r| r.pad == n) else { return };
                r.vel = (r.from - (y - r.y) / TURN).clamp(0.05, 1.0);
                if let Some(live) = &self.live {
                    live.roll_on(r.track, r.key, r.vel, r.every, By::Finger(n));
                }
            }
            Pd::File(_) => self.pads.scroll[0] = (self.pads.from - dy).max(0.0),
            Pd::Preset(_) => self.pads.scroll[1] = (self.pads.from - dy).max(0.0),
            _ => {}
        }
    }

    /// Puts dial `d` at `v`: a layer's on its layer, the rest on every pad the knobs turn now.
    fn turn_dial(&mut self, d: Dial, v: impl Fn(&Pad) -> f32) {
        let layer = self.pads.layer;
        if dials::LAYER.contains(&d) {
            let i = self.pads.chosen;
            if let Some(k) = self.kit_mut() {
                let pad = k.pad_mut(i);
                let v = v(pad);
                dials::turn(pad, layer, d, Some(v));
            }
        } else {
            self.each(|p| {
                let v = v(p);
                dials::turn(p, layer, d, Some(v));
            });
        }
    }

    pub(super) fn pads_release(&mut self, s: &mut State, t: Pd, at: (f32, f32)) -> bool {
        let still = (at.0 - self.tap.0).hypot(at.1 - self.tap.1) < 6.0;
        match t {
            Pd::Hit(n) => {
                self.roll_ends(n);
                // What it struck, though the levels were switched or another channel opened since.
                for (_, track, key) in self.pads.down.extract_if(.., |d| d.0 == n) {
                    if let Some(live) = &self.live {
                        live.let_go(track, key, &By::Finger(n));
                    }
                }
            }
            Pd::Pick(n) if still && n != u16::MAX => self.pad_menu_let(s, usize::from(n)),
            Pd::Row(n) if still => {
                self.choose_pad(usize::from(n));
                self.sound_pad(s);
            }
            Pd::Kit(n) if still => self.put_kit(s, usize::from(n)),
            Pd::Step(_) | Pd::Cell(..) => self.pad_step_release(),
            Pd::Curve | Pd::Response if self.pads.turned => self.sound_pad(s),
            Pd::Dial(_) if self.pads.turned => self.sound_pad(s),
            // Let go where it was put, a cut or an edge is heard.
            Pd::Wave => {
                self.pads.pinch = None;
                if self.pads.edge.take().is_some() {
                    self.sound_pad(s);
                }
            }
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
        if self.pads.menu.is_some() {
            self.pads.menu_scroll = (self.pads.menu_scroll - dy).max(0.0);
            return true;
        }
        if self.kit().is_some() && self.pads.page == SLICES && self.pads.wave.hit(x, y) {
            let (w, seen) = (self.pads.wave, self.pads.seen);
            let about = seen.0 + (x - w.x) / w.w.max(1.0) * (seen.1 - seen.0);
            self.zoom_slices(about, (-dy * 0.004).exp());
            return true;
        }
        if self.pads.page == KITS && self.pads.shelf.list.is_some_and(|r| r.hit(x, y)) {
            self.pads.shelf.scroll = (self.pads.shelf.scroll - dy).max(0.0);
            return true;
        }
        if self.pads.step_box.hit(x, y) {
            self.pads.step_scroll = (self.pads.step_scroll - dy).max(0.0);
            return true;
        }
        let Some(n) = self.pads.lists.iter().position(|r| r.hit(x, y)) else { return false };
        self.pads.scroll[n] = (self.pads.scroll[n] - dy).max(0.0);
        true
    }

    /// The computer's keyboard as sixteen pads, its four rows as they lie: Z the first, 4 the last.
    pub(super) fn pads_key(&mut self, s: &mut State, key: crate::state::Key) -> bool {
        const ROWS: [char; BANK] = ['z', 'x', 'c', 'v', 'a', 's', 'd', 'f', 'q', 'w', 'e', 'r', '1', '2', '3', '4'];
        if key == crate::state::Key::Escape && self.pads.menu.take().is_some() {
            return true;
        }
        if key == crate::state::Key::Escape && (self.pads.hearing.take().is_some() | self.pads.moving.take().is_some())
        {
            return true;
        }
        let crate::state::Key::Char(c) = key else { return false };
        if self.kit().is_none() {
            return false;
        }
        let Some(n) = ROWS.iter().position(|r| *r == c.to_ascii_lowercase()) else { return false };
        let (at, vel) =
            if self.pads.levels { (self.pads.chosen, level(n)) } else { (usize::from(self.pads.bank) * BANK + n, 0.8) };
        self.start(s);
        if let (Some(live), Some(key)) = (&self.live, self.kit().map(|k| k.key_of(at)))
            && let Some(track) = live.hold(self.channel, key, By::Letter)
        {
            self.pads.ringing.retain(|r| (r.0, r.1) != (track, key));
            self.pads.ringing.push((track, key, crate::clock::now()));
        }
        self.strike(s, at, vel);
        true
    }

    fn choose_pad(&mut self, i: usize) {
        self.pads.chosen = i.min(PADS - 1);
        self.pads.bank = (self.pads.chosen / BANK) as u8;
        self.pads.layer = 0;
        // A slice of another loop has that one open to work on.
        if self.kit_mut().is_some_and(|k| k.open_loop(i)) {
            self.pads.view = None;
        }
    }

    /// Hears a key a keyboard plays on `channel`: its pad lights up, or takes the key when one was asked for.
    pub(super) fn pads_heard(&mut self, channel: usize, key: u8) {
        if channel != self.channel {
            return;
        }
        if let Some(asked) = self.pads.hearing.take()
            && asked == (self.channel, self.pads.chosen)
            && self.section == super::SOUND
        {
            return self.key_pad(Some(key));
        }
        let Some(i) = self.kit().and_then(|k| (0..k.pads.len()).find(|&i| k.key_of(i) == key)) else { return };
        self.pads.hits.retain(|h| h.0 != i);
        self.pads.hits.push((i, crate::clock::now()));
    }

    /// The chosen pad on `key`, its notes along with it; none is its place's.
    fn key_pad(&mut self, key: Option<u8>) {
        self.edit();
        self.project.set_pad_key(self.channel, self.pads.chosen, key);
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
                match how {
                    Moving::Swap => k.swap(from, i),
                    Moving::Copy => {
                        let copy = Pad { key: k.pad_mut(i).key, ..k.pad_mut(from).clone() };
                        *k.pad_mut(i) = copy;
                    }
                }
            }
            return self.choose_pad(i);
        }
        if self.pads.levels {
            return self.hold_pad(s, i, self.pads.chosen, level(i % BANK));
        }
        if self.pads.chosen != i {
            self.choose_pad(i);
        }
        let up =
            s.rect_of(Target::Create(Cr::Pads(Pd::Hit(i as u8)))).map_or(0.2, |r| (self.tap.1 - r.y) / r.h.max(1.0));
        self.hold_pad(s, i, i, (1.05 - 0.7 * up).clamp(0.35, 1.0));
    }

    /// The pads are not on the screen: nothing held there sounds on.
    pub(super) fn pads_quiet(&mut self) {
        let fingers = self.pads.down.drain(..).chain(self.pads.rolling.drain(..).map(|r| (r.pad, r.track, r.key)));
        let fingers = fingers.map(|(n, track, key)| (track, key, By::Finger(n)));
        for (track, key, by) in fingers.chain(self.pads.ringing.drain(..).map(|r| (r.0, r.1, By::Letter))) {
            if let Some(live) = &self.live {
                live.let_go(track, key, &by);
            }
        }
    }

    /// Nothing is held any more, whatever fingers are still down.
    pub(super) fn pads_let_go(&mut self) {
        self.pads.rolling.clear();
        self.pads.down.clear();
    }

    /// Pad `n` let go: its roll ends, or goes on for another finger on the same key.
    fn roll_ends(&mut self, n: u8) {
        for r in self.pads.rolling.extract_if(.., |r| r.pad == n) {
            if let Some(live) = &self.live {
                live.let_go(r.track, r.key, &By::Finger(n));
            }
        }
    }

    /// Plays pad `i` under a finger on pad `n`: once, or again and again until it lifts.
    fn hold_pad(&mut self, s: &mut State, n: usize, i: usize, velocity: f32) {
        if self.pads.roll == 0 {
            // Held first: another that lets go of the key now leaves it to this one.
            self.start(s);
            if let (Some(live), Some(key)) = (&self.live, self.kit().map(|k| k.key_of(i))) {
                let track = live.hold(self.channel, key, By::Finger(n as u8));
                self.pads.down.extend(track.map(|track| (n as u8, track, key)));
            }
            return self.strike(s, i, velocity);
        }
        self.start(s);
        if let (Some(live), Some(k)) = (&self.live, self.kit()) {
            let key = k.key_of(i);
            let (y, every) = (self.tap.1, i64::from(self.pads.roll));
            let Some(track) = live.roll(self.channel, key, velocity, every, By::Finger(n as u8)) else { return };
            self.pads.rolling.retain(|r| usize::from(r.pad) != n);
            self.pads.rolling.push(Rolling { pad: n as u8, track, key, from: velocity, vel: velocity, y, every });
        }
    }

    /// Plays pad `i` as hard as `velocity`, recorded as a keyboard's is.
    fn strike(&mut self, s: &mut State, i: usize, velocity: f32) {
        self.start(s);
        if let (Some(live), Some(k)) = (&self.live, self.kit()) {
            live.tap(self.channel, k.key_of(i), velocity);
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

    /// Puts the file `f` on the chosen pad, or cuts it across the free ones where slices are shown; let go over a
    /// multi-sample, it is a channel of its own.
    pub(super) fn onto_chosen_pad(&mut self, s: &mut State, f: &Path) {
        if self.kit().is_some() && self.pads.page == SLICES {
            self.chop(s, stem(f), f.to_owned(), Some(self.channel));
        } else if self.kit().is_some() {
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

    /// Takes hold of a cut, or of the chosen pad's nearer edge.
    fn take_edge(&mut self, s: &mut State) {
        if self.pads.page == SLICES {
            return self.take_cut(s);
        }
        let (w, seen, x) = (self.pads.wave, self.pads.seen, self.tap.0);
        let place = |share: f32| w.x + (share - seen.0) / (seen.1 - seen.0).max(1e-6) * w.w;
        let i = self.pads.chosen;
        let Some(k) = self.kit() else { return };
        let Some(part) = k.pads.get(i).and_then(|p| p.layers.get(self.pads.layer)).map(|l| l.part) else { return };
        let end = (place(part.1) - x).abs() < (place(part.0) - x).abs();
        self.hold_edge(if end { Edge::End } else { Edge::Start });
    }

    fn hold_edge(&mut self, edge: Edge) {
        self.edit();
        self.pads.before = self.kit().cloned().map(Box::new);
        self.pads.edge = Some(edge);
    }

    fn move_edge(&mut self, x: f32) {
        let (w, seen) = (self.pads.wave, self.pads.seen);
        let share = (seen.0 + (x - w.x) / w.w.max(1.0) * (seen.1 - seen.0)).clamp(0.0, 1.0);
        let (i, layer, edge) = (self.pads.chosen, self.pads.layer, self.pads.edge);
        let share = if matches!(edge, Some(Edge::Cut(_) | Edge::Tail)) { self.snapped(share) } else { share };
        let Some(k) = self.kit_mut() else { return };
        let least = 1e-3;
        match edge {
            Some(Edge::Cut(n)) => return k.move_cut(n, share),
            Some(Edge::Tail) => return k.move_end(share),
            _ => {}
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
        let x = chip(p, s, r, "To pads", self.pads.chopping.is_some(), Cr::Pads(Pd::ChopOpen)) + 6.0;
        chip(p, s, Rect { x, ..r }, "To zones", false, Cr::Zones(Zn::OfSample)) + 6.0
    }

    /// Cuts the sound at `path` across the pads of a new channel, or the free ones of channel `onto`.
    fn chop(&mut self, s: &mut State, name: String, path: PathBuf, onto: Option<usize>) {
        if self.pads.chopping.is_some() {
            return;
        }
        let onto = onto.and_then(|c| self.project.engine_ids().0.get(c).copied());
        let sense = self.pads.sense;
        say(s, format!("Cutting {name} across the pads"));
        self.pads.chopping = Some((name, onto, aside("create-chop", move || pads::chop(&path, sense))));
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
        // What was begun on one channel's pads is not gone on with on another's.
        let on = self.project.engine_ids().0.get(self.channel).copied();
        if std::mem::replace(&mut self.pads.on, on) != on {
            (self.pads.menu, self.pads.moving, self.pads.hearing, self.pads.view) = (None, None, None, None);
        }
        self.kits_tick(s);
        // A keyboard's keys and pads roll as the fingers do here.
        if let Some(live) = &self.live {
            live.rules().roll(self.channel, if self.kit().is_some() { self.pads.roll } else { 0 });
        }
        let live = &self.live;
        self.pads.ringing.retain(|(track, key, at)| {
            let on = crate::clock::elapsed(*at) < FLASH;
            if let Some(live) = live.as_ref().filter(|_| !on) {
                live.let_go(*track, *key, &By::Letter);
            }
            on
        });
        if let Some(done) = self.pads.writing.as_ref().and_then(answer) {
            self.pads.writing = None;
            say(
                s,
                match done {
                    Ok(n) => format!("{n} slices are files in Create's folder, under slices"),
                    Err(e) => format!("The slices could not be written: {e}"),
                },
            );
        }
        if let Some(look) = self.pads.looking.as_ref().and_then(|l| answer(&l.1))
            && let Some((source, _)) = self.pads.looking.take()
        {
            self.pads.keep_look(source, look);
        }
        if let Some(got) = self.pads.chopping.as_ref().and_then(|c| answer(&c.2))
            && let Some((name, onto, _)) = self.pads.chopping.take()
        {
            match got {
                Some((mut kit, look, sound)) => {
                    self.edit();
                    if let Some(live) = &mut self.live
                        && let Source::File(path) = &look.source
                    {
                        live.decoded().keep(path, sound);
                    }
                    let c = onto.and_then(|id| self.project.engine_ids().0.iter().position(|x| *x == id));
                    // Cut as finely as the pads free there hold it, to its end.
                    let all = kit.pads.len();
                    let on = c.and_then(|c| self.project.channels.get(c)).map(|c| &c.sound);
                    if let (Some(Sound::Kit(here)), Some(file), Some(span)) = (on, kit.cut.clone(), kit.span()) {
                        let free = PADS - here.pads.iter().filter(|p| !p.layers.is_empty()).count();
                        if (1..all).contains(&free) {
                            kit = Kit::slices(&file, &look.at_hits(span, self.pads.sense, free), kit.bpm);
                        }
                    }
                    self.pads.keep_look(look.source.clone(), Some(look));
                    let n = kit.pads.len();
                    match c.and_then(|c| self.project.channels.get_mut(c)).map(|c| &mut c.sound) {
                        Some(Sound::Kit(here)) => match here.add_loop(kit) {
                            Some((first, _)) => {
                                // In a colour of its own among the pads.
                                let colours = crate::create::COLOURS.len() - 1;
                                let own = (here.more.len() * 3 + self.channel) % colours + 1;
                                for i in 0..here.pads.len() {
                                    if here.slice(i).is_some() {
                                        here.pads[i].colour = own as u8;
                                    }
                                }
                                let of = if n < all { ", as many as there was room for" } else { "" };
                                say(
                                    s,
                                    format!("{name} is on the pads: {n} slice{}{of}", if n == 1 { "" } else { "s" }),
                                );
                                self.channel = c.unwrap_or(self.channel);
                                self.choose_pad(first);
                            }
                            None => say(s, "No pad is free, or one plays this sound already".into()),
                        },
                        _ => {
                            say(s, format!("{name} is cut into {n} pads"));
                            self.channel = self.project.add_channel(&name, Sound::Kit(kit));
                            self.choose_pad(0);
                        }
                    }
                    (self.section, self.pads.page, self.pads.view) = (super::SOUND, SLICES, None);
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

    pub(super) fn pads_section(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let r = Rect::new(r.x + S2, r.y + S2, r.w - 2.0 * S2, r.h - 2.0 * S2);
        self.pads.lists = [Rect::new(0.0, 0.0, 0.0, 0.0); 2];
        match &self.project.channels[self.channel].sound {
            Sound::Kit(_) => {}
            Sound::Zones(_) => return self.zones_view(p, s, r),
            _ => return self.multi_view(p, s, r),
        }
        (self.pads.step_box, self.pads.shelf.list) = (Rect::new(0.0, 0.0, 0.0, 0.0), None);
        // On a phone held upright the pads stand over their page, else beside it.
        let upright = r.w < UPRIGHT && r.h > r.w;
        let (gw, gh) = if upright { (r.w, (r.h * 0.44).min(r.w)) } else { ((r.w * 0.44).min(r.h * 1.4), r.h) };
        let grid = Rect::new(r.x, r.y, gw, gh);
        self.pad_grid(p, s, grid);
        let right = if upright {
            Rect::new(r.x, r.y + gh + S2, r.w, r.h - gh - S2)
        } else {
            Rect::new(grid.x + grid.w + S2, r.y, r.w - grid.w - S2, r.h)
        };
        let on = usize::from(self.pads.page);
        let tabs = Rect::new(right.x, right.y, right.w - KNOBS - 6.0, 40.0);
        kit::tabs(p, s, tabs, &PAGES, (on, on as f32), |n| Target::Create(Cr::Pads(Pd::Page(n as u8))));
        self.knobs_chip(p, s, Rect::new(tabs.x + tabs.w + 6.0, right.y, KNOBS, 40.0));
        let body = Rect::new(right.x, right.y + 48.0, right.w, right.h - 48.0);
        // With room to spare, the steps stand under what shapes the sound, and a slice's knobs under the loop.
        let page = self.pads.page;
        let two = body.h >= TWO && page != STEPS;
        let share = if page == SLICES || page == SHAPE { 0.52 } else { 0.42 };
        let top = Rect::new(body.x, body.y, body.w, if two { body.h * share } else { body.h });
        match page {
            0 => self.pad_page(p, s, top, true),
            SHAPE => self.pad_shape_page(p, s, top),
            SLICES => self.pad_slices_page(p, s, top),
            STEPS => self.pad_steps_page(p, s, top),
            KITS => self.pad_kits_page(p, s, top),
            _ => self.pad_layers_page(p, s, top),
        }
        if two {
            let y = top.y + top.h + S2;
            p.rect(body.x, y, body.w, 1.0, 0.0, kit::LINE_SOFT);
            let under = Rect::new(body.x, y + S2, body.w, body.y + body.h - y - S2);
            if page == SLICES { self.pad_page(p, s, under, false) } else { self.pad_steps_page(p, s, under) }
        }
        self.pad_menu_draw(p, s, r);
    }

    /// Sixteen pads, the first at the bottom left, and the banks under them.
    fn pad_grid(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let bank = usize::from(self.pads.bank);
        let bar = Rect::new(r.x, r.y + r.h - 40.0, r.w - 2.0 * (LEVELS + 2.0) - 4.0, 40.0);
        let roll = menu::roll_name(self.pads.roll);
        let tools = [(&*roll, self.pads.roll > 0, Pd::Menu(Menu::Roll)), ("Levels", self.pads.levels, Pd::Levels)];
        for (n, (word, on, t)) in tools.into_iter().enumerate() {
            let x = r.x + r.w - (2 - n) as f32 * (LEVELS + 2.0) + 2.0;
            let look = if on { kit::Look::On(SUGAR) } else { kit::Look::Quiet };
            let face = (super::mark_of(Cr::Pads(t)).map(|m| m.0), word);
            let b = Rect::new(x, r.y + r.h - 44.0, LEVELS, TOOL);
            kit::small_tool(p, s, b, face, look, Target::Create(Cr::Pads(t)));
        }
        kit::tabs(p, s, bar, &BANKS, (bank, bank as f32), |n| Target::Create(Cr::Pads(Pd::Bank(n as u8))));
        let gap = 6.0;
        let (w, h) = ((r.w - 3.0 * gap) / 4.0, (r.h - 48.0 - 3.0 * gap) / 4.0);
        for k in 0..BANK {
            let i = bank * BANK + k;
            let b = Rect::new(r.x + (k % 4) as f32 * (w + gap), r.y + (3 - k / 4) as f32 * (h + gap), w, h);
            // One pad's sixteen levels are its own face, brighter the harder.
            let of = if self.pads.levels { self.pads.chosen } else { i };
            self.pad_face(p, b, of, self.pads.levels.then(|| level(k)));
            hit(s, b, Target::Create(Cr::Pads(Pd::Hit(i as u8))));
        }
    }

    /// Pad `i` in `b`: its colour along its foot and all over it as it is struck, its name, its key where there is
    /// room, and a ring when it is chosen. `at` is the level it plays when it stands for one.
    fn pad_face(&self, p: &mut Painter, b: Rect, i: usize, at: Option<f32>) {
        let Some(kit) = self.kit() else { return };
        let pad = kit.pads.get(i).filter(|q| !q.layers.is_empty());
        let (hue, silent) = (self.pad_hue(i), self.pad_silent(i));
        let struck = if at.is_some() { 0.0 } else { self.pad_struck(i) };
        let ground = match pad {
            Some(_) if !silent => kit::INK3,
            _ => kit::INK2,
        };
        let deep = at.map_or(0.0, |v| v * 0.55);
        if struck > 0.0 {
            p.glow(b.x, b.y, b.w, b.h, kit::R2, 12.0, fade(hue, (struck * 110.0) as u32));
        }
        let top = look::mix(ground, hue, if pad.is_some() && !silent { 0.12 } else { 0.0 } + deep + 0.8 * struck);
        p.gradient(b.x, b.y, b.w, b.h, kit::R2, top, look::mix(ground, hue, deep + 0.7 * struck), 1.0, kit::LINE);
        let chosen = i == self.pads.chosen && at.is_none();
        if chosen {
            let ink = if self.pads.moving.is_some() { kit::PLAY } else { look::HEAD };
            p.outlined(b.x, b.y, b.w, b.h, kit::R2, 0, 2.0, ink);
        }
        let ink = if struck > 0.5 || deep > 0.4 {
            kit::ON_ACCENT
        } else if silent || pad.is_none() {
            kit::TEXT3
        } else {
            TEXT
        };
        let roomy = b.h >= 72.0;
        if let Some(q) = pad {
            p.rect(b.x + S2, b.y + b.h - 6.0, (b.w * 0.3).max(12.0), 2.5, 1.25, if silent { kit::TEXT3 } else { hue });
            let y = if roomy { b.y + 22.0 } else { b.y + b.h * 0.5 + 3.0 };
            let st = Style { colour: ink, ..LABEL };
            let w = p.text_in(b.x + S2, y, b.w - 2.0 * S2, st, &self.named(super::Named::Pad(i), &q.name));
            if silent {
                p.rect(b.x + S2, y - 4.5, w, 1.5, 0.0, ink);
            }
            // A dot for each layer past the first.
            for d in 1..q.layers.len() {
                p.disc(b.x + b.w - 4.0 - 6.0 * d as f32, b.y + 7.0, 2.0, ink, ink);
            }
        }
        if roomy || at.is_some() {
            let word = at.map_or_else(|| look::name(kit.key_of(i)), |v| format!("{:.0}", v * 127.0));
            let st = Style { colour: if struck > 0.5 || deep > 0.4 { ink } else { kit::TEXT3 }, ..kit::CAPTION };
            let w = p.text_width(st, &word);
            p.text(b.x + b.w - S2 - w, b.y + b.h - 6.0, st, &word);
        }
    }

    fn dials(&self, p: &mut Painter, s: &mut State, r: Rect, all: &[Dial]) -> f32 {
        let mut pad = self.kit().and_then(|k| k.pads.get(self.pads.chosen)).cloned().unwrap_or_default();
        let hue = self.pad_hue(self.pads.chosen);
        let across = ((r.w / TOUCH) as usize).clamp(1, all.len());
        // Two even rows rather than one full and a last knob alone.
        let across = all.len().div_ceil(all.len().div_ceil(across));
        let w = (r.w / across as f32).min(92.0);
        for (n, &d) in all.iter().enumerate() {
            let b = Rect::new(r.x + (n % across) as f32 * w, r.y + (n / across) as f32 * DIAL_H, w, DIAL_H);
            let t = Target::Create(Cr::Pads(Pd::Dial(d)));
            let v = dials::turn(&mut pad, self.pads.layer, d, None);
            let at = (dials::lit_from(d), dials::unit(d, v));
            look::dial(p, (b.x + b.w * 0.5, b.y + 30.0), 15.0, at, hue, kit::lift(s, t));
            kit::centred(p, Rect::new(b.x, b.y, b.w, 13.0), kit::CAPTION, dials::name(d));
            kit::centred(p, Rect::new(b.x, b.y + DIAL_H - 14.0, b.w, 12.0), SMALL, &dials::said(d, v));
            hit(s, b, t);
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
        let hue = self.pad_hue(self.pads.chosen);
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
                if lit { hue } else { fade(DIM, 0x60) },
            );
        }
    }

    fn pad_page(&mut self, p: &mut Painter, s: &mut State, r: Rect, with_wave: bool) {
        let i = self.pads.chosen;
        let Some((pad, key)) = self.kit().map(|k| (k.pads.get(i).cloned().unwrap_or_default(), k.key_of(i))) else {
            return;
        };
        let group = |word: &str, n: u8| if n == 0 { word.to_owned() } else { format!("{word} {n}") };
        let choke = if pad.choke == 0 { group("Cuts", pad.cuts) } else { group("Choke", pad.choke) };
        let choke = if pad.choke == 0 && pad.cuts == 0 { "Choke".to_owned() } else { choke };
        let strip = pad.strip.and_then(|n| self.project.strips.get(n)).map_or("Strip", |s| s.name.as_str()).to_owned();
        let key_name = look::name(key);
        let scope = self.pads.scope;
        let items = [
            ("Mute", pad.mute, Pd::Mute),
            ("Solo", pad.solo, Pd::Solo),
            ("Reverse", pad.reverse, Pd::Reverse),
            (&choke, pad.choke > 0 || pad.cuts > 0, Pd::Menu(Menu::Choke)),
            (&strip, pad.strip.is_some(), Pd::Menu(Menu::Strip)),
            (&key_name, pad.key.is_some() || self.pads.hearing.is_some(), Pd::Menu(Menu::Key)),
            (shape::SCOPES[usize::from(scope)], scope > 0, Pd::Scope),
            ("Edit", self.pads.moving.is_some(), Pd::Menu(Menu::Edit)),
        ];
        let mut y = r.y + self.dials(p, s, r, &dials::PAD) + S1;
        y += tools(p, s, Rect::new(r.x, y, r.w, TOOL), &items) + S1;
        if !with_wave {
            // Under a loop, the slice's shape in the room left.
            let rest = Rect::new(r.x, y, r.w, r.y + r.h - y);
            if rest.h > 130.0 {
                self.pad_shape_page(p, s, rest);
            }
            return;
        }
        let wave = Rect::new(r.x, y, r.w, (r.y + r.h - y).min(320.0));
        if wave.h < 40.0 {
            return;
        }
        let layer = self.pads.layer.min(pad.layers.len().saturating_sub(1));
        match pad.layers.get(layer) {
            Some(l) => {
                self.part_wave(p, s, wave, l);
            }
            None => {
                kit::empty(p, wave, Icon::Drum, "An empty pad", "Drag a sound onto it, or add one in Layers");
            }
        }
    }

    /// The part of its sound layer `l` plays, with some room about it to pull the ends into.
    fn part_wave(&mut self, p: &mut Painter, s: &mut State, r: Rect, l: &pads::Layer) {
        let room = (l.part.1 - l.part.0) * 0.25;
        let seen = match self.pads.edge {
            Some(_) => self.pads.seen,
            None => ((l.part.0 - room).max(0.0), (l.part.1 + room).min(1.0)),
        };
        self.draw_wave(p, r, &l.source, seen, l.part);
        for e in [l.part.0, l.part.1] {
            let x = r.x + (e - seen.0) / (seen.1 - seen.0).max(1e-6) * r.w;
            p.rect(x.clamp(r.x, r.x + r.w - 3.0), r.y, 3.0, r.h, 1.5, look::HEAD);
        }
        hit(s, r, Target::Create(Cr::Pads(Pd::Wave)));
    }

    fn pad_layers_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let i = self.pads.chosen;
        let Some(pad) = self.kit().map(|k| k.pads.get(i).cloned().unwrap_or_default()) else { return };
        self.pads.layer = self.pads.layer.min(pad.layers.len().saturating_sub(1));
        let open = self.pads.layer;
        let order = format!("Plays {}", pad.order.name());
        let mut items =
            vec![("Add drum", false, Pd::Menu(Menu::Add)), ("Add picked", self.picked.is_some(), Pd::AddPicked)];
        if let Some(l) = pad.layers.get(open) {
            items.extend([
                ("Change", false, Pd::Menu(Menu::Change)),
                ("Reverse", l.reverse, Pd::Turned),
                (order.as_str(), pad.order != Order::Touch, Pd::Order),
                ("Remove", false, Pd::RemoveLayer),
            ]);
        }
        let mut y = r.y + tools(p, s, Rect::new(r.x, r.y, r.w, TOOL), &items) + S1;
        if pad.layers.is_empty() {
            let why = match &self.picked {
                Some((name, _)) => format!("Empty: Add picked puts {name} here"),
                None => "Empty: Add drum adds a built-in one, Browse picks a song or stem".to_owned(),
            };
            p.text_in(r.x, y + 16.0, r.w, SMALL, &why);
            return;
        }
        y += self.dials(p, s, Rect::new(r.x, y, r.w, DIAL_H), &dials::LAYER) + S1;
        let (w, hue) = ((r.w - 6.0) * 0.5, self.pad_hue(i));
        for (n, l) in pad.layers.iter().enumerate() {
            let b = Rect::new(r.x + (n % 2) as f32 * (w + 6.0), y + (n / 2) as f32 * LINE, w, LINE - 6.0);
            if b.y + b.h > r.y + r.h + 1.0 {
                break;
            }
            let t = Target::Create(Cr::Pads(Pd::Layer(n as u8)));
            if n != open {
                p.rect(b.x, b.y, b.w, b.h, kit::R2, kit::INK2);
            }
            kit::row(p, s, b, n == open, t);
            // How much of the touches it answers to, along its foot.
            if pad.order == Order::Touch {
                let to = pad.layers.get(n + 1).map_or(127, |x| x.from);
                let at = |v: u8| f32::from(v) / 127.0 * (b.w - 12.0);
                p.rect(b.x + 6.0 + at(l.from), b.y + b.h - 5.0, (at(to) - at(l.from)).max(2.0), 2.0, 1.0, hue);
            }
            p.text_in(b.x + 10.0, b.y + 21.0, b.w - 20.0, Style { colour: TEXT, ..LABEL }, &source_name(&l.source));
            hit(s, b, t);
        }
        // Where there is room, the open layer's part of its sound to pull at.
        y += pad.layers.len().div_ceil(2) as f32 * LINE;
        let wave = Rect::new(r.x, y, r.w, r.y + r.h - y);
        if wave.h >= 64.0 {
            self.part_wave(p, s, wave, &pad.layers[open]);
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
            let t = Target::Create(Cr::Pads(if n == 0 { Pd::File(k as u16) } else { Pd::Preset(k as u16) }));
            kit::row(p, s, b, on == Some(k), t);
            p.text_in(b.x + S3, b.y + b.h * 0.5 + 4.0, b.w - S3 * 2.0, kit::BODY, name);
            hit(s, b, t);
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
        let room = left.w - 2.0 * KNOBS - 12.0;
        p.text_in(left.x, left.y + 24.0, room, kit::CAPTION, "SFZ, soundfonts, folders of notes");
        self.knobs_chip(p, s, Rect::new(left.x + left.w - KNOBS, left.y, KNOBS, 40.0));
        let own = Rect::new(left.x + left.w - 2.0 * KNOBS - 6.0, left.y, KNOBS, 40.0);
        let (label, t) = if path.as_os_str().is_empty() { ("New zones", Zn::New) } else { ("Edit zones", Zn::Own) };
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
            let ink = fade(kit::NOTE, if i % 2 == 0 { 0x50 } else { 0x28 });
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

/// How hard the `n`th of sixteen levels strikes.
fn level(n: usize) -> f32 {
    (n + 1) as f32 / BANK as f32
}

fn pad_layers(kit: Option<&Kit>, i: usize) -> usize {
    kit.and_then(|k| k.pads.get(i)).map_or(0, |p| p.layers.len())
}

#[cfg(test)]
mod tests {
    use super::super::SOUND;
    use super::*;
    use crate::create::PPQ;
    use crate::state::View;
    use djsugar_studio::instrument::region::{Pass, Tone};

    fn state() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        super::super::tests::add_sound(&mut s, "Drum pads");
        s
    }

    fn press(s: &mut State, t: Pd) {
        s.create_press(Cr::Pads(t), (0.0, 0.0));
        s.create_release(Cr::Pads(t), (0.0, 0.0));
    }

    /// Row `n` of list `m` taken, as a finger does it on a phone.
    fn take(s: &mut State, m: Menu, n: u16) {
        super::super::tests::paint_at(s, 890.0, 411.0);
        s.create.pads.menu = Some((m, Rect::new(500.0, 150.0, 60.0, 48.0)));
        super::super::tests::paint_at(s, 890.0, 411.0);
        if !s.hits.iter().any(|h| h.target == Target::Create(Cr::Pads(Pd::Pick(n)))) {
            s.create.pads.menu_scroll = f32::from(n) * 48.0;
            super::super::tests::paint_at(s, 890.0, 411.0);
        }
        press(s, Pd::Pick(n));
        assert!(s.create.pads.menu.is_none(), "the list shuts");
    }

    fn kit(s: &State) -> &Kit {
        s.create.kit().expect("pads")
    }

    #[test]
    fn a_pad_is_renamed_by_typing_and_an_empty_one_has_no_name_to_type() {
        use crate::state::{Key, Mods};
        let mut s = state();
        press(&mut s, Pd::Hit(2));
        press(&mut s, Pd::Rename);
        assert!(s.typing(), "keys go to the name");
        for c in "Clap 2".chars() {
            s.key(Key::Char(c), Mods::default());
        }
        super::super::tests::paint_at(&mut s, 890.0, 411.0);
        s.key(Key::Enter, Mods::default());
        assert_eq!((kit(&s).pads[2].name.as_str(), s.typing()), ("Clap 2", false));
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!(kit(&s).pads[2].name, "Snare");
        press(&mut s, Pd::Hit(20));
        assert_eq!(pad_layers(Some(kit(&s)), 20), 0);
        press(&mut s, Pd::Rename);
        assert!(!s.typing());
    }

    #[test]
    fn drum_pads_open_in_the_sound_section_ready_to_play() {
        let mut s = state();
        assert_eq!(s.create.section, SOUND);
        press(&mut s, Pd::Hit(2));
        assert_eq!((s.create.pads.chosen, s.create.pad_key()), (2, 38));
        assert_eq!(kit(&s).pads[2].name, "Snare");
        for t in [Pd::Reverse, Pd::Held] {
            press(&mut s, t);
        }
        take(&mut s, Menu::Choke, 2);
        press(&mut s, Pd::Mute);
        let p = &kit(&s).pads[2];
        assert!(p.reverse && p.held && p.mute && p.choke == 2);
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert!(!kit(&s).pads[2].mute);
    }

    #[test]
    fn a_cutoff_starts_where_its_filter_lets_all_through() {
        let mut s = state();
        for (pass, want) in [(Pass::Low, 20_000.0), (Pass::High, 20.0), (Pass::Band, 1000.0)] {
            let i = s.create.pads.chosen;
            let Some(k) = s.create.kit_mut() else { panic!("pads") };
            k.pad_mut(i).filter = Some(Tone { pass, cutoff: 500.0, resonance: 0.3 });
            press(&mut s, Pd::Dial(Dial::Cutoff));
            press(&mut s, Pd::Dial(Dial::Cutoff));
            assert_eq!(kit(&s).pads[i].filter, Some(Tone { pass, cutoff: want, resonance: 0.3 }));
        }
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
        // Turned for the bank, it is every pad's; two taps put it back.
        press(&mut s, Pd::Scope);
        turn(&mut s, Dial::Release, 60.0);
        let all: Vec<f32> = kit(&s).pads.iter().filter(|p| !p.layers.is_empty()).map(|p| p.release).collect();
        assert!(all.len() == 8 && all[0] > 100.0 && all.iter().all(|r| *r == all[0]), "{all:?}");
        press(&mut s, Pd::Dial(Dial::Release));
        assert!(kit(&s).pads[2].release > 100.0, "taken hold of again after a turn");
        press(&mut s, Pd::Dial(Dial::Release));
        assert_eq!(kit(&s).pads[2].release, 60.0);
    }

    #[test]
    fn pads_are_layered_swapped_copied_and_cleared() {
        let mut s = state();
        take(&mut s, Menu::Add, 0);
        take(&mut s, Menu::Change, 1);
        let p = &kit(&s).pads[0];
        assert_eq!((p.layers.len(), &p.layers[1].source, p.name.as_str()), (2, &Source::Drum(1), "Kick"));
        press(&mut s, Pd::Order);
        assert_eq!(kit(&s).pads[0].order, Order::All);
        // Picked twice, or left for another channel, it is called off.
        take(&mut s, Menu::Edit, 0);
        take(&mut s, Menu::Edit, 0);
        assert!(s.create.pads.moving.is_none());
        take(&mut s, Menu::Edit, 1);
        let c = std::mem::replace(&mut s.create.channel, 0);
        super::super::tests::paint_at(&mut s, 890.0, 411.0);
        s.create.channel = c;
        super::super::tests::paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.pads.moving.is_none());
        take(&mut s, Menu::Edit, 0);
        press(&mut s, Pd::Hit(4));
        assert_eq!((pad_layers(Some(kit(&s)), 4), pad_layers(Some(kit(&s)), 0), s.create.pads.chosen), (2, 0, 4));
        take(&mut s, Menu::Edit, 1);
        press(&mut s, Pd::Hit(20));
        assert_eq!((pad_layers(Some(kit(&s)), 20), s.create.pads.bank), (2, 1));
        press(&mut s, Pd::Turned);
        assert!(kit(&s).pads[20].layers[0].reverse && !kit(&s).pads[4].layers[0].reverse);
        take(&mut s, Menu::Edit, 2);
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

    #[test]
    fn a_step_is_tapped_painted_along_and_made_louder() {
        let mut s = state();
        s.create.pads.page = STEPS;
        super::super::tests::paint_at(&mut s, 1600.0, 1000.0);
        let at = |s: &State, t: Pd| s.rect_of(Target::Create(Cr::Pads(t))).map(|r| (r.x + r.w * 0.5, r.y + r.h * 0.5));
        let (a, b) = (at(&s, Pd::Cell(2, 4)).unwrap(), at(&s, Pd::Cell(2, 7)).unwrap());
        let t = Cr::Pads(Pd::Cell(2, 4));
        let vels = |s: &State| {
            let c = &s.create;
            let of = |k: u32| c.project.patterns[c.pattern].notes[c.channel].iter().find(|n| n.at == k * STEP);
            (4..8).map(|k| of(k).map_or(0, |n| n.vel)).collect::<Vec<_>>()
        };
        s.create_press(t, a);
        for k in 1..=6 {
            s.create_drag(t, a.0 + (b.0 - a.0) * k as f32 / 6.0, a.1);
        }
        s.create_release(t, b);
        assert_eq!((vels(&s), s.create.pads.chosen), (vec![100; 4], 2));
        s.create_press(t, a);
        s.create_drag(t, a.0, a.1 + 30.0);
        s.create_release(t, (a.0, a.1 + 30.0));
        assert!(vels(&s)[0] < 70 && vels(&s)[0] > 40, "{:?}", vels(&s));
        press(&mut s, Pd::Cell(2, 5));
        assert_eq!((vels(&s)[1], vels(&s)[2]), (0, 100));
        take(&mut s, Menu::Fill, 6);
        assert_eq!(vels(&s), [0; 4]);
        // A step of the rack plays the first pad: it is shown here, and there is one of it once anything changes.
        let (pattern, c) = (s.create.pattern, s.create.channel);
        s.create.project.patterns[pattern].steps[c][3] = 90;
        s.create.project.patterns[pattern].hit_mut(c, 3).shift = 14;
        assert_eq!(s.create.pad_step_at(3, 36), Some(90));
        // Moved a step on and back, it is as late as it was.
        press(&mut s, Pd::Row(0));
        take(&mut s, Menu::Fill, 4);
        assert_eq!((s.create.pad_step_at(4, 36), s.create.pad_step_at(3, 36)), (Some(90), None));
        assert_eq!(s.create.project.patterns[pattern].hit(c, 4).shift, 14);
        take(&mut s, Menu::Fill, 3);
        // Played late, it is still that step's, and a tap takes it away; a muted note there is struck again.
        press(&mut s, Pd::Cell(0, 3));
        assert_eq!((s.create.pad_step_at(2, 36), s.create.pad_step_at(3, 36)), (None, None));
        s.create.project.patterns[pattern].notes[c]
            .push(super::super::Note { mute: true, ..super::super::Note::new(3 * STEP, STEP, 36, 50) });
        press(&mut s, Pd::Cell(0, 3));
        assert_eq!(s.create.pad_step_at(3, 36), Some(100));
        press(&mut s, Pd::Cell(0, 3));
        // Moved on and back, a late hit and one on the last step are where they were, in as long a pattern.
        let hits = |s: &State| {
            let mut all: Vec<u32> = s.create.project.patterns[pattern].notes[c].iter().map(|n| n.at).collect();
            all.sort_unstable();
            (all, s.create.project.patterns[pattern].ticks())
        };
        let note = |at| super::super::Note::new(at, STEP, 36, 90);
        s.create.project.patterns[pattern].notes[c] = vec![note(14 * STEP + 5), note(15 * STEP)];
        let was = hits(&s);
        take(&mut s, Menu::Fill, 4);
        assert_eq!(hits(&s), (vec![0, 15 * STEP + 5], was.1));
        take(&mut s, Menu::Fill, 3);
        assert_eq!(hits(&s), was);
        // Filled anew, a pattern that only a late hit made longer is as long as it is.
        s.create.project.patterns[pattern].notes[c] = vec![note(15 * STEP + 5)];
        take(&mut s, Menu::Fill, 1);
        assert_eq!((hits(&s).0.len(), hits(&s).1), (4, 16 * STEP));
        s.create.project.patterns[pattern].notes[c].clear();
        // Two bars in a pattern of one: filled and moved as two, the rack's last step going on into the second.
        s.create.project.patterns[pattern].notes[c] = vec![note(0), note(31 * STEP)];
        s.create.project.patterns[pattern].steps[c][15] = 80;
        s.create.project.patterns[pattern].hit_mut(c, 15).pitch = 5;
        take(&mut s, Menu::Fill, 4);
        let pat = &s.create.project.patterns[pattern];
        assert_eq!((hits(&s).0, pat.steps[c][16], pat.hit(c, 16).pitch), (vec![0, STEP], 80, 5));
        take(&mut s, Menu::Fill, 1);
        assert_eq!(hits(&s).0.len(), 8);
        s.create.project.patterns[pattern].notes[c].clear();
        s.create.project.patterns[pattern].resize(16);
        // A channel that goes round eight steps is filled, moved and shown in those.
        s.create.project.patterns[pattern].loops[c] = 8;
        s.create.project.patterns[pattern].steps[c][7] = 80;
        s.create.project.patterns[pattern].notes[c] = vec![note(7 * STEP), note(12 * STEP)];
        take(&mut s, Menu::Fill, 4);
        assert_eq!((s.create.pad_step_at(0, 36), s.create.pad_step_at(7, 36)), (Some(90), None));
        assert_eq!(s.create.project.patterns[pattern].steps[c][0], 80);
        take(&mut s, Menu::Fill, 1);
        assert_eq!(hits(&s).0, [0, 4 * STEP]);
        s.create.project.patterns[pattern].loops[c] = 0;
        s.create.project.patterns[pattern].notes[c].clear();
        // In a pattern made shorter, notes past its end are heard and so are on its next page.
        let far = 20 * STEP;
        s.create.project.patterns[pattern].notes[c].push(super::super::Note::new(far, STEP, 36, 77));
        assert_eq!((s.create.pad_step_at(15, 36), s.create.pad_step_at(20, 36)), (None, Some(77)));
        press(&mut s, Pd::StepPage);
        assert_eq!(s.create.pads.step_page, 1);
        // Wiped along, the finger stays in that bar though it is gone with its last hit.
        s.create.project.patterns[pattern].notes[c].push(super::super::Note::new(6 * STEP, STEP, 36, 50));
        super::super::tests::paint_at(&mut s, 1600.0, 1000.0);
        let (a, b) = (at(&s, Pd::Cell(0, 4)).unwrap(), s.create.pads.laid.r);
        let t = Cr::Pads(Pd::Cell(0, 4));
        s.create_press(t, a);
        s.create_drag(t, a.0 + 12.0, a.1);
        super::super::tests::paint_at(&mut s, 1600.0, 1000.0);
        s.create_drag(t, b.x + b.w * 6.5 / 16.0, a.1);
        s.create_release(t, (b.x + b.w * 6.5 / 16.0, a.1));
        assert_eq!((s.create.pad_step_at(20, 36), s.create.pad_step_at(6, 36)), (None, Some(50)));
        assert_eq!(s.create.pads.step_page, 0);
        press(&mut s, Pd::Cell(0, 6));
        s.create.project.patterns[pattern].steps[c][3] = 90;
        press(&mut s, Pd::Hit(2));
        take(&mut s, Menu::Fill, 6);
        assert_eq!(s.create.pad_step_at(3, 36), Some(90), "another pad was cleared");
        take(&mut s, Menu::Fill, 7);
        assert_eq!(s.create.pad_step_at(3, 36), None);
        take(&mut s, Menu::Fill, 1);
        let c = &s.create;
        assert_eq!(c.project.patterns[c.pattern].notes[c.channel].len(), 4, "every fourth of sixteen");
        // A beat goes on the drums it is written for.
        take(&mut s, Menu::Beat, 0);
        let c = &s.create;
        let keys: std::collections::BTreeSet<u8> =
            c.project.patterns[c.pattern].notes[c.channel].iter().map(|n| n.pitch).collect();
        assert_eq!(keys.into_iter().collect::<Vec<_>>(), [36, 39, 42], "House has no snare");
    }

    #[test]
    fn kits_are_picked_and_keep_the_pads_strips_and_notes() {
        let mut s = state();
        press(&mut s, Pd::Hit(2));
        take(&mut s, Menu::Strip, 3);
        press(&mut s, Pd::Step(4));
        s.create.pads.page = KITS;
        super::super::tests::paint_at(&mut s, 890.0, 411.0);
        press(&mut s, Pd::Kit(0));
        let c = &s.create;
        assert_eq!((kit(&s).pads[2].strip, kit(&s).pads.len()), (Some(2), BANK));
        assert_eq!(kit(&s).pads[2].layers[0].source, Source::Made("Snare 808".into()));
        assert_eq!(c.project.channels[c.channel].name, "808");
        assert_eq!(c.project.patterns[c.pattern].notes[c.channel].len(), 1);
        if let Some(k) = s.create.kit_mut() {
            (k.pad_mut(20).strip, k.pad_mut(20).key) = (Some(3), Some(90));
        }
        press(&mut s, Pd::Kit(3));
        assert_eq!(s.create.project.channels[s.create.channel].name, "Trap");
        assert_eq!((kit(&s).pads[20].strip, kit(&s).key_of(20)), (Some(3), 90), "what it has no drum for stays too");
        // A folder of samples: read beside the screen, each on the pad its name says.
        let dir = std::env::temp_dir().join(format!("create-kit-folder-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["Kick.wav", "Snare.wav", "Hat.wav"] {
            let flat: Vec<f32> = (0..2000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
            std::fs::write(dir.join(n), crate::sounds::wav(2, 44_100, &flat)).unwrap();
        }
        s.create.pads.shelf.show(&[], vec![dir.clone()]);
        super::super::tests::paint_at(&mut s, 890.0, 411.0);
        // Another song opened while it is read is left alone.
        press(&mut s, Pd::Kit(8));
        assert!(s.create.pads.shelf.busy());
        let same = s.create.project.clone();
        s.create.put_project(same, None);
        assert!(!s.create.pads.shelf.busy());
        s.create.pads.shelf.show(&[], vec![dir.clone()]);
        press(&mut s, Pd::Kit(8));
        for _ in 0..500 {
            if !s.create.pads.shelf.busy() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            super::super::tests::paint_at(&mut s, 890.0, 411.0);
        }
        let on: Vec<usize> = (0..BANK).filter(|&i| !kit(&s).pads[i].layers.is_empty()).collect();
        assert_eq!((on, kit(&s).pads[2].strip), (vec![0, 2, 6], Some(2)));
        assert_eq!(s.create.project.channels[s.create.channel].name, stem(&dir));
        // One kept since comes before it in the list; the pads are still named for the kit they have.
        s.create.pads.shelf.show(&["Mine"], vec![dir.clone()]);
        press(&mut s, Pd::Kit(0));
        assert_eq!(s.create.project.channels[s.create.channel].name, "808");
        let _ = std::fs::remove_dir_all(dir);
        press(&mut s, Pd::EmptyKit);
        assert!(kit(&s).pads.iter().all(|p| p.layers.is_empty()));
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert!(!kit(&s).pads[0].layers.is_empty());
    }

    #[test]
    fn a_roll_begun_just_before_a_line_is_written_once_that_has_passed() {
        use crate::create::live::{Heard, Live, Plan};
        use crate::create::render::What;
        let s = state();
        let (mut live, mut voice) = Live::start(&s.create.project, What::Pattern(0), 44_100.0);
        let lines = |live: &mut Live| -> Vec<u32> {
            live.heard().iter().filter_map(|h| if let Heard::Rolled(.., at) = h { Some(*at) } else { None }).collect()
        };
        live.play();
        // A sixteenth is 5,335 frames.
        let (mut l, mut r) = (vec![0.0; 5_200], vec![0.0; 5_200]);
        voice.render(&mut l, &mut r);
        live.roll(s.create.channel, 38, 0.8, 240, By::Finger(0));
        voice.render(&mut l[..32], &mut r[..32]);
        live.roll(s.create.channel, 38, 0.0, 0, By::Finger(0));
        voice.render(&mut l[..32], &mut r[..32]);
        assert_eq!(lines(&mut live), Vec::<u32>::new(), "played again if it were written now");
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!((lines(&mut live), lines(&mut live)), (vec![24], vec![]));
        // Stopped before then, it is written all the same.
        live.roll(s.create.channel, 38, 0.8, 240, By::Finger(0));
        voice.render(&mut l[..5_100], &mut r[..5_100]);
        live.roll(s.create.channel, 38, 0.0, 0, By::Finger(0));
        voice.render(&mut l[..32], &mut r[..32]);
        let mut written = lines(&mut live);
        live.stop();
        voice.render(&mut l[..32], &mut r[..32]);
        written.extend(lines(&mut live));
        assert_eq!(written, [24]);
        // Held from the bar counted in, it is written from the music's start, once for each line.
        live.plan(Plan { lead: 4, ..live.planned() });
        live.sync(&s.create.project, What::Pattern(0));
        live.play();
        live.roll(s.create.channel, 38, 0.8, 240, By::Finger(0));
        (0..6).for_each(|_| voice.render(&mut l, &mut r));
        live.roll(s.create.channel, 38, 0.0, 0, By::Finger(0));
        voice.render(&mut l[..32], &mut r[..32]);
        assert_eq!(lines(&mut live), [0, 24]);
        // One still to be written goes where its channel is by then, and into no other pattern.
        let mut p = s.create.project.clone();
        live.plan(Plan { lead: 0, ..live.planned() });
        for other in [false, true] {
            live.sync(&p, What::Pattern(0));
            live.play();
            voice.render(&mut l, &mut r);
            let c = p.channels.iter().position(|c| matches!(c.sound, Sound::Kit(_))).unwrap();
            live.roll(c, 38, 0.8, 240, By::Finger(0));
            voice.render(&mut l[..32], &mut r[..32]);
            live.roll(c, 38, 0.0, 0, By::Finger(0));
            voice.render(&mut l[..32], &mut r[..32]);
            assert_eq!(lines(&mut live), Vec::<u32>::new());
            p.remove_channel(0);
            live.sync(&p, What::Pattern(0));
            live.opened(What::Pattern(usize::from(other)));
            std::thread::sleep(Duration::from_millis(60));
            let got: Vec<_> = live.heard().into_iter().filter(|h| matches!(h, Heard::Rolled(..))).collect();
            assert!(
                matches!(got[..], [Heard::Rolled(to, _, 24)] if to == c - 1 && !other) || other && got.is_empty(),
                "{got:?}"
            );
        }
    }

    #[test]
    fn a_held_pad_rolls_in_time_and_the_roll_is_recorded() {
        use crate::create::live::{Heard, Live};
        use crate::create::render::What;
        let mut s = state();
        take(&mut s, Menu::Roll, 4);
        assert_eq!((s.create.pads.roll, menu::roll_name(s.create.pads.roll)), (240, "1/16".to_owned()));
        // The studio run by hand: at 124 a beat is 21,339 frames at 44.1 kHz.
        let (mut live, mut voice) = Live::start(&s.create.project, What::Pattern(0), 44_100.0);
        live.play();
        let (mut l, mut r) = (vec![0.0; 21_339], vec![0.0; 21_339]);
        live.roll(s.create.channel, 38, 0.8, 240, By::Finger(0));
        voice.render(&mut l, &mut r);
        assert!(l.iter().any(|v| v.abs() > 0.05), "it is heard");
        live.roll(s.create.channel, 38, 0.0, 0, By::Finger(0));
        voice.render(&mut l, &mut r);
        let notes: Vec<(u32, u8, u8)> = live
            .heard()
            .iter()
            .filter_map(|h| match h {
                Heard::Rolled(c, n, _) if *c == s.create.channel => Some((n.at, n.pitch, n.vel)),
                _ => None,
            })
            .collect();
        assert_eq!(notes, [0, 24, 48, 72].map(|at| (at, 38, 101)), "a sixteenth apart, on the grid");
        // Its channel gone while it is held, it stops all the same.
        s.create.live = Some(live);
        s.create_press(Cr::Pads(Pd::Hit(0)), (10.0, 300.0));
        s.create.project.remove_channel(s.create.channel);
        s.create.clamp();
        s.with_create(|c, s| c.refresh(s));
        s.create_release(Cr::Pads(Pd::Hit(0)), (10.0, 300.0));
        voice.render(&mut l, &mut r);
        voice.render(&mut l, &mut r);
        let _ = s.create.live.as_mut().unwrap().heard();
        s.create_press(Cr::Undo, (0.0, 0.0));
        super::super::tests::add_sound(&mut s, "Drum pads");
        s.with_create(|c, s| c.refresh(s));
        voice.render(&mut l, &mut r);
        assert!(s.create.live.as_mut().unwrap().heard().is_empty());
        let live = s.create.live.take().unwrap();
        // One held without a roll is let go of by its own key, whatever is chosen by then.
        s.create.pads.roll = 0;
        s.create.live = Some(live);
        press(&mut s, Pd::Hit(3));
        s.create.pads.levels = true;
        s.create_press(Cr::Pads(Pd::Hit(6)), (10.0, 300.0));
        assert_eq!(s.create.pads.down.iter().map(|d| (d.0, d.2)).collect::<Vec<_>>(), [(6, 39)]);
        // Another finger on the same key goes on holding it.
        s.create_press(Cr::Pads(Pd::Hit(9)), (10.0, 300.0));
        s.create.pads.levels = false;
        s.create_release(Cr::Pads(Pd::Hit(6)), (10.0, 300.0));
        assert_eq!(s.create.pads.down.iter().map(|d| (d.0, d.2)).collect::<Vec<_>>(), [(9, 39)]);
        // So does one that rolls it.
        s.create.pads.roll = 240;
        s.create_press(Cr::Pads(Pd::Hit(3)), (10.0, 300.0));
        s.create_release(Cr::Pads(Pd::Hit(9)), (10.0, 300.0));
        assert_eq!(s.create.live.as_ref().unwrap().holders(), [By::Finger(3)]);
        s.create_release(Cr::Pads(Pd::Hit(3)), (10.0, 300.0));
        s.create_release(Cr::Pads(Pd::Hit(9)), (10.0, 300.0));
        assert!(s.create.pads.down.is_empty());
        s.create.pads.roll = 240;
        let live = s.create.live.take().unwrap();
        // Two pads under two fingers: each lifts its own, whichever comes first, and goes louder by its own.
        s.create.live = Some(live);
        let hits = |s: &State| s.create.pads.rolling.iter().map(|r| r.key).collect::<Vec<_>>();
        s.create_press(Cr::Pads(Pd::Hit(0)), (10.0, 300.0));
        s.create_press(Cr::Pads(Pd::Hit(2)), (90.0, 200.0));
        assert_eq!(hits(&s), [36, 38]);
        let was = s.create.pads.rolling[0].vel;
        s.create_drag(Cr::Pads(Pd::Hit(0)), 10.0, 340.0);
        assert!((s.create.pads.rolling[0].vel - was + 0.2).abs() < 1e-3);
        s.create_release(Cr::Pads(Pd::Hit(0)), (10.0, 260.0));
        assert_eq!(hits(&s), [38]);
        s.create_release(Cr::Pads(Pd::Hit(2)), (90.0, 200.0));
        assert!(hits(&s).is_empty());
        voice.render(&mut l, &mut r);
        voice.render(&mut l, &mut r);
        let _ = s.create.live.as_mut().unwrap().heard();
        voice.render(&mut l, &mut r);
        assert!(s.create.live.as_mut().unwrap().heard().is_empty(), "nothing goes on striking");
    }

    #[test]
    fn a_pad_takes_the_key_played_and_the_levels_play_one_pad() {
        let mut s = state();
        press(&mut s, Pd::Hit(3));
        press(&mut s, Pd::Step(0));
        take(&mut s, Menu::Key, 1);
        let c = s.create.channel;
        s.create.pads_heard(c, 60);
        assert_eq!((kit(&s).key_of(3), s.create.pad_key()), (60, 60));
        assert_eq!(s.create.project.patterns[s.create.pattern].notes[c][0].pitch, 60, "its notes go along");
        s.create.pads_heard(c, 38);
        assert_eq!(s.create.pads.hits.last().map(|h| h.0), Some(2), "a pad hit on a keyboard lights up");
        take(&mut s, Menu::Key, 0);
        assert_eq!(kit(&s).key_of(3), 39);
        // Asked for and then left for another pad, the next key played is only a key.
        take(&mut s, Menu::Key, 1);
        press(&mut s, Pd::Hit(5));
        s.create.pads_heard(c, 72);
        assert_eq!((kit(&s).key_of(3), kit(&s).key_of(5)), (39, 41));
        press(&mut s, Pd::Hit(3));
        press(&mut s, Pd::Levels);
        press(&mut s, Pd::Hit(0));
        assert_eq!(s.create.pads.chosen, 3, "the levels all are the chosen pad");
        press(&mut s, Pd::Levels);
        assert!(s.create_key(crate::state::Key::Char('c'), Default::default()));
        assert_eq!(s.create.pads.hits.last().map(|h| h.0), Some(2), "C is the third pad");
        let (live, _voice) =
            crate::create::live::Live::start(&s.create.project, crate::create::render::What::Pattern(0), 44_100.0);
        s.create.live = Some(live);
        s.create_key(crate::state::Key::Char('c'), Default::default());
        s.create_key(crate::state::Key::Char('c'), Default::default());
        assert_eq!(s.create.pads.ringing.len(), 1, "struck again, it is let go of once");
        // A finger on it holds it on past that.
        s.create_press(Cr::Pads(Pd::Hit(2)), (10.0, 300.0));
        s.create.pads.ringing[0].2 -= FLASH;
        s.with_create(|c, s| c.pads_tick(s));
        assert!(s.create.pads.ringing.is_empty());
        assert_eq!(s.create.live.as_ref().unwrap().holders(), [By::Finger(2)]);
        s.create_release(Cr::Pads(Pd::Hit(2)), (10.0, 300.0));
        assert_eq!(s.create.live.as_ref().unwrap().holders(), []);
        // Another view opened at once: nothing is left sounding.
        s.create_key(crate::state::Key::Char('c'), Default::default());
        s.create_press(Cr::Pads(Pd::Hit(1)), (10.0, 300.0));
        assert_eq!(s.create.live.as_ref().unwrap().holders().len(), 2);
        s.create_quiet();
        assert_eq!(s.create.live.take().unwrap().holders(), []);
        assert!(s.create.pads.ringing.is_empty() && s.create.pads.down.is_empty());
        // The bank's pads all go the way the chosen one does.
        s.create.pads.scope = 1;
        take(&mut s, Menu::Choke, 1);
        assert!(kit(&s).pads.iter().filter(|p| !p.layers.is_empty()).all(|p| p.choke == 1));
        // A multi-sample leaves the keys to what they do elsewhere.
        super::super::tests::add_sound(&mut s, "Multi-sample");
        assert!(s.create_key(crate::state::Key::Char('1'), Default::default()));
        assert_eq!(s.create.section, 0);
    }

    #[test]
    fn the_shape_is_pulled_at_in_its_pictures() {
        let mut s = state();
        s.create.pads.page = SHAPE;
        super::super::tests::paint_at(&mut s, 1600.0, 1000.0);
        let pull = |s: &mut State, t: Pd, from: (f32, f32), to: (f32, f32)| {
            s.create_press(Cr::Pads(t), from);
            s.create_drag(Cr::Pads(t), to.0, to.1);
            s.create_release(Cr::Pads(t), to);
        };
        let r = s.create.pads.curve;
        // With nothing set, the three corners stand on one another at the start; the last is the fall's.
        pull(&mut s, Pd::Curve, (r.x + 6.0, r.y + 12.0), (r.x + r.w * 0.15, r.y + r.h * 0.6));
        let p = &kit(&s).pads[0];
        assert!(p.decay > 100.0 && (0.3..0.6).contains(&p.sustain), "{} to {}", p.decay, p.sustain);
        press(&mut s, Pd::Part(1));
        super::super::tests::paint_at(&mut s, 1600.0, 1000.0);
        let r = s.create.pads.response;
        pull(&mut s, Pd::Response, (r.x + 10.0, r.y + 10.0), (r.x + r.w * 0.5, r.y + r.h * 0.25));
        let t = kit(&s).pads[0].filter.unwrap();
        assert!((t.cutoff - 632.0).abs() < 10.0 && (t.resonance - 0.75).abs() < 0.01, "{t:?}");
        take(&mut s, Menu::Filter, 0);
        assert!(kit(&s).pads[0].heard_tone().is_none());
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
        (s.create.pads.page, s.create.section) = (SLICES, SOUND);
    }

    #[test]
    fn a_loop_is_cut_anew_and_its_slices_become_notes() {
        let mut s = state();
        cut(&mut s);
        take(&mut s, Menu::Hits, 5);
        assert_eq!(kit(&s).pads.len(), 8, "a slice a hit");
        take(&mut s, Menu::Notes, 0);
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
        // By its beats, evenly, and all of the sound again.
        take(&mut s, Menu::Slice, 3);
        assert_eq!(kit(&s).pads.len(), 8, "a beat each: two bars of four");
        take(&mut s, Menu::Slice, 1);
        assert_eq!(kit(&s).pads.len(), 2, "a bar each");
        take(&mut s, Menu::Slice, 10);
        assert_eq!(kit(&s).pads.len(), 16);
        // Backwards into the pattern: the same rhythm, the last slice first, and none rings into the next.
        take(&mut s, Menu::Notes, 1);
        let c = &s.create;
        let notes = &c.project.patterns[c.pattern].notes[c.channel];
        assert_eq!((notes[0].pitch, notes[15].pitch, kit(&s).pads[0].choke), (51, 36, 8));
        // Its tempo by how many bars it lasts: four seconds as four bars are 240.
        take(&mut s, Menu::Tempo, 5);
        assert!((kit(&s).bpm.unwrap() - 240.0).abs() < 1.0, "{:?}", kit(&s).bpm);
        take(&mut s, Menu::Tempo, 1);
        assert!((kit(&s).bpm.unwrap() - 120.0).abs() < 1.0);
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
        assert_eq!((kit(&s).pads.len(), s.create.pads.page), (8, SLICES));
        let knobs = Cr::Fx(super::super::fxui::Fx::Knobs);
        assert!(s.rect_of(Target::Create(knobs)).is_some_and(|r| r.w >= TOUCH));
        s.create_press(knobs, (0.0, 0.0));
        s.create_release(knobs, (0.0, 0.0));
        super::super::tests::paint_at(&mut s, 890.0, 411.0);
        assert!(s.rect_of(Target::Create(Cr::Pads(Pd::Hit(0)))).is_none(), "its knobs in place of the pads");
        assert!(s.rect_of(Target::Create(knobs)).is_some(), "and the way back");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn recut(s: &mut State, how: impl FnOnce(&Look, (f32, f32), usize) -> Vec<(f32, f32)>) {
        s.with_create(|c, s| c.recut(s, how));
    }

    #[test]
    fn slices_are_brought_to_one_level() {
        let mut s = state();
        cut(&mut s);
        // More than the pads hold is refused, and nothing is left off the end.
        let was = kit(&s).clone();
        recut(&mut s, |l, span, _| l.every(span, 0.0625, 120.0));
        assert_eq!(*kit(&s), was);
        recut(&mut s, |l, span, _| l.every(span, 0.5, 120.0));
        // Every other one is the quiet tail of a hit.
        assert_eq!(kit(&s).sliced(), 16);
        if let Some(k) = s.create.kit_mut() {
            k.pads[2].layers[0].gain = -6.0;
        }
        s.with_create(|c, s| c.level_slices(s));
        let gain: Vec<f32> = kit(&s).pads.iter().map(|p| p.gain).collect();
        assert!((gain[2] - gain[0] - 6.0).abs() < 1.0, "a layer turned down is made up for: {gain:?}");
        assert!(gain.iter().step_by(2).enumerate().all(|(n, g)| n == 1 || g.abs() < 1.0), "{gain:?}");
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert!(kit(&s).pads.iter().all(|p| p.gain == 0.0));
    }

    #[test]
    fn a_second_loop_and_a_drum_share_the_pads_with_the_first() {
        let dir = std::env::temp_dir().join(format!("create-two-loops-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("second.wav");
        let hit = |i: usize| (-((i % 11_025) as f32) / 900.0).exp() * ((i % 11_025) as f32 * 0.09).sin() * 0.8;
        let flat: Vec<f32> = (0..88_200).flat_map(|i| [hit(i); 2]).collect();
        std::fs::write(&path, crate::sounds::wav(2, 44_100, &flat)).unwrap();
        let mut s = state();
        cut(&mut s);
        let channels = s.create.project.channels.len();
        // A slice copied onto another pad is no second one of the loop.
        s.create.choose_pad(1);
        take(&mut s, Menu::Edit, 1);
        press(&mut s, Pd::Hit(7));
        take(&mut s, Menu::Notes, 0);
        assert_eq!(s.create.project.patterns[s.create.pattern].notes[s.create.channel].len(), 4);
        s.create.choose_pad(7);
        take(&mut s, Menu::Edit, 2);
        s.create.choose_pad(8);
        take(&mut s, Menu::Add, 0);
        // Let go on the slices page, the file is cut across the free pads.
        s.create_dropped(&path);
        for _ in 0..500 {
            if !s.create.pads.cutting() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            super::super::tests::paint_at(&mut s, 890.0, 411.0);
        }
        assert_eq!((s.create.project.channels.len(), s.create.pads.chosen, kit(&s).sliced()), (channels, 16, 8));
        assert_ne!(kit(&s).pads[16].colour, 0);
        take(&mut s, Menu::Notes, 0);
        // Back on a slice of the first, that one is open, and its notes join those of the second.
        press(&mut s, Pd::Hit(1));
        assert_eq!((kit(&s).cut.clone(), kit(&s).sliced()), (Some("/x/loop.wav".into()), 4));
        take(&mut s, Menu::Notes, 0);
        let c = &s.create;
        let notes = &c.project.patterns[c.pattern].notes[c.channel];
        assert_eq!((notes.len(), notes.iter().filter(|n| n.pitch >= 52).count()), (12, 8));
        take(&mut s, Menu::Slice, 9);
        assert_eq!((kit(&s).sliced(), kit(&s).pads[8].name.as_str()), (8, "Kick"), "the drum stays where it is");
        // Dealt out anew, the slices of each cut off their own loop's alone.
        take(&mut s, Menu::Notes, 2);
        press(&mut s, Pd::Hit(16));
        take(&mut s, Menu::Notes, 2);
        let group = |i: usize| kit(&s).pads[i].choke;
        assert!(group(0) > 0 && group(16) > 0 && group(0) != group(16) && group(8) == 0);
        take(&mut s, Menu::Slice, 12);
        assert_eq!(kit(&s).sliced(), 8, "64 do not fit beside them");
        // With room for few slices it is cut in as many, to its end; and not where a pad plays that sound already.
        let mut s = state();
        for i in 0..PADS - 5 {
            *s.create.kit_mut().unwrap().pad_mut(i) = Pad::of("Kick", Source::Drum(0));
        }
        for fits in [true, false] {
            s.create.picked = Some(("Second".into(), path.clone()));
            press(&mut s, Pd::ChopHere);
            for _ in 0..500 {
                if !s.create.pads.cutting() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
                super::super::tests::paint_at(&mut s, 890.0, 411.0);
            }
            assert_eq!((1..=5).contains(&kit(&s).sliced()), fits, "{}", kit(&s).sliced());
            if fits {
                assert_eq!(kit(&s).span(), Some((0.0, 1.0)));
                let k = s.create.kit_mut().unwrap();
                (PADS - 5..PADS).for_each(|i| *k.pad_mut(i) = Pad::default());
                (k.cut, k.bpm) = (None, None);
                *k.pad_mut(PADS - 1) = Pad::of("Mine", Source::File(path.clone()));
            }
        }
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
        assert!((kit(&s).slice(1).unwrap().0 - 0.3).abs() < 2e-3);
        // Near a hit it goes onto it.
        s.create_press(t, (x(0.5), w.y + 20.0));
        s.create_drag(t, x(0.378), w.y + 20.0);
        s.create_release(t, (x(0.378), w.y + 20.0));
        assert!((kit(&s).slice(2).unwrap().0 - 0.375).abs() < 1e-3, "{:?}", kit(&s).slice(2));
        s.create_press(t, (x(0.62), w.y + 20.0));
        s.create_release(t, (x(0.62), w.y + 20.0));
        assert_eq!(s.create.pads.chosen, 2);
        // The end of the last slice is pulled in, and one press looks closely, another at it all.
        s.create_press(t, (x(1.0) - 2.0, w.y + 20.0));
        s.create_drag(t, x(0.9), w.y + 20.0);
        s.create_release(t, (x(0.9), w.y + 20.0));
        assert!((kit(&s).slice(3).unwrap().1 - 0.9).abs() < 2e-3);
        press(&mut s, Pd::Hit(2));
        press(&mut s, Pd::Zoom);
        super::super::tests::paint_at(&mut s, 1600.0, 1000.0);
        let close = s.create.pads.seen;
        assert!(close.1 - close.0 < 0.8 && close.0 < kit(&s).slice(2).unwrap().0, "{close:?}");
        // A cut the first finger pulled before the second came is where it was.
        let (was, steps) = (kit(&s).clone(), s.create.history_len());
        let (w, seen) = (s.create.pads.wave, s.create.pads.seen);
        let on = w.x + (kit(&s).slice(2).unwrap().0 - seen.0) / (seen.1 - seen.0) * w.w;
        s.create_press(t, (on + 6.0, w.y + 20.0));
        s.create_drag(t, on + 30.0, w.y + 20.0);
        assert_ne!(*kit(&s), was);
        s.create.pads_pinch((on, 0.0), (on + 100.0, 0.0));
        assert_eq!((kit(&s).clone(), s.create.history_len()), (was.clone(), steps));
        // One it only touched takes nothing done before it away.
        s.create_press(t, (on + 6.0, w.y + 20.0));
        assert!(s.create.pads.edge.is_some());
        s.create.pads_pinch((on, 0.0), (on + 100.0, 0.0));
        assert!(s.create.pads.edge.is_none() && *kit(&s) == was);
        (s.create.pads.pinch, s.create.pads.view) = (None, Some(close));
        // Two fingers go closer still, what is under them staying there; the wheel goes back out.
        let mid = w.x + w.w * 0.5;
        s.create.pads_pinch((mid - 50.0, 0.0), (mid + 50.0, 0.0));
        s.create.pads_pinch((mid - 200.0, 0.0), (mid + 200.0, 0.0));
        let near = s.create.pads.view.unwrap();
        assert!(((near.1 - near.0) * 4.0 - (close.1 - close.0)).abs() < 1e-3, "{near:?} in {close:?}");
        s.create.pads.pinch = None;
        super::super::tests::paint_at(&mut s, 1600.0, 1000.0);
        for _ in 0..20 {
            assert!(s.create.pads_wheel(mid, w.y + 20.0, -120.0));
        }
        assert!(s.create.pads.view.is_none(), "all of it again");
        s.create.pads.page = 0;
        super::super::tests::paint_at(&mut s, 1600.0, 1000.0);
        let (w, seen) = (s.create.pads.wave, s.create.pads.seen);
        let x = |share: f32| w.x + (share - seen.0) / (seen.1 - seen.0) * w.w;
        s.create_press(t, (x(0.75), w.y + 20.0));
        s.create_drag(t, x(0.7), w.y + 20.0);
        assert!((kit(&s).slice(2).unwrap().1 - 0.7).abs() < 2e-3, "the end pulled in");
    }

    /// The budget of a frame, as the song and the roll have it: every page with a full kit, a busy pattern and a loop
    /// in as many slices as there are pads.
    #[test]
    fn every_page_is_drawn_in_time() {
        if std::env::var_os("LLVM_PROFILE_FILE").is_some() {
            return;
        }
        let budget = if cfg!(debug_assertions) { 16.0 } else { 4.0 };
        let wall = Instant::now();
        let cpu =
            || djsugar_engine::thread_cpu_ns().map_or_else(|| wall.elapsed().as_secs_f64() * 1e3, |n| n as f64 / 1e6);
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../../res/fonts/Inter.ttf")));
        for page in 0..PAGES.len() as u8 {
            let mut s = state();
            cut(&mut s);
            recut(&mut s, |l, span, _| l.equal(span, PADS));
            assert!(kit(&s).pads.len() > 60);
            let c = s.create.channel;
            let notes = (0..1000).map(|i| super::super::Note::new(i % 64 * 6, 6, 36 + (i % 64) as u8, 100)).collect();
            s.create.project.patterns[0].notes[c] = notes;
            s.create.pads.page = page;
            for (w, h) in [(890.0, 411.0), (1920.0, 1080.0)] {
                let mut frame = || {
                    p.begin(2.6);
                    super::super::super::paint(&mut p, &mut s, w, h);
                };
                frame();
                let round = |_| {
                    let from = cpu();
                    (0..10).for_each(|_| frame());
                    (cpu() - from) / 10.0
                };
                let ms = (0..5).map(round).fold(f64::MAX, f64::min);
                assert!(ms < budget, "{} at {w}: {ms:.2} ms a frame", PAGES[usize::from(page)]);
            }
        }
    }

    #[test]
    fn every_page_is_drawn_with_room_to_touch() {
        for (w, h) in [(411.0, 890.0), (772.0, 360.0), (890.0, 411.0), (1600.0, 1000.0)] {
            for page in 0..PAGES.len() as u8 {
                let mut s = state();
                if page == SLICES {
                    cut(&mut s);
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
                let last = [
                    has(Pd::Wave) && has(Pd::Menu(Menu::Edit)),
                    has(Pd::Curve) || has(Pd::Part(2)),
                    has(Pd::Layer(0)),
                    has(Pd::Wave) && has(Pd::Menu(Menu::Notes)),
                    has(Pd::Step(15)) || has(Pd::Cell(0, 15)),
                    has(Pd::Kit(7)),
                ];
                assert!(last[usize::from(page)], "{page} at {w}: {mine:?}");
                for (t, r) in mine {
                    let least = if matches!(t, Pd::Cell(..)) { 34.0 } else { 44.0 };
                    assert!(r.w >= least && r.h >= 36.0, "{t:?} at {w}: {r:?}");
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
        super::super::tests::add_sound(&mut s, "Multi-sample");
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
        for (tag, w, h, scale) in
            [("phone", 2316u32, 1080u32, 2.6f32), ("upright", 1080, 2316, 2.6), ("desktop", 1920, 1080, 1.0)]
        {
            for page in 0..9u8 {
                let mut s = state();
                match page {
                    SLICES => {
                        cut(&mut s);
                        take(&mut s, Menu::Hits, 5);
                        press(&mut s, Pd::Hit(3));
                    }
                    6 => {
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
                        s.create.pads.page = KITS;
                        super::super::tests::paint_at(&mut s, 890.0, 411.0);
                        press(&mut s, Pd::Kit(1));
                        take(&mut s, Menu::Beat, 2);
                        press(&mut s, Pd::Hit(2));
                        take(&mut s, Menu::Add, 12);
                        take(&mut s, Menu::Add, 20);
                        take(&mut s, Menu::Strip, 2);
                        take(&mut s, Menu::Colour, 5);
                        if let Some(k) = s.create.kit_mut() {
                            let p = &mut k.pads[2];
                            (p.attack, p.hold, p.decay, p.sustain) = (30.0, 60.0, 500.0, 0.3);
                            (p.motion.pitch, p.motion.cutoff, p.motion.wobble) = (12.0, 40.0, 1.5);
                            k.pads[4].mute = true;
                        }
                        take(&mut s, Menu::Filter, 1);
                    }
                }
                s.create.pads.page = page.min(KITS);
                if page == 7 {
                    (s.create.pads.page, s.create.pads.part) = (SHAPE, 2);
                } else if page == 8 {
                    s.create.pads.page = 0;
                    let at = if tag == "phone" {
                        Rect::new(500.0, 150.0, 60.0, 48.0)
                    } else {
                        Rect::new(1200.0, 260.0, 60.0, 48.0)
                    };
                    s.create.pads.menu = Some((Menu::Strip, at));
                }
                s.toast = None;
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
                    let name = ["pad", "shape", "layers", "slices", "steps", "kits", "multi", "motion", "list"]
                        [usize::from(page)];
                    std::fs::write(format!("{dir}/{tag}-{name}.ppm"), out).unwrap();
                });
            }
        }
    }
}
