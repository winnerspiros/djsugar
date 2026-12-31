//! Create's knobs and effect panels: one dial for any knob of the project (dragged, wheeled, typed, put back,
//! learned or automated from its menu), and an effect opened from its slot with its picture, its knobs by
//! section, its presets, a second setting to compare with, its sidechain and the picker of every effect there is.

use std::borrow::Cow;
use std::path::PathBuf;

use djsugar_studio::automation::Scale;
use djsugar_studio::fx::{EffectKind, EffectSpec, Group, PluginRef};
use djsugar_studio::param::{Desc, INSERT_MIX, ParamId, STRIP_GAIN, Slot};
use serde_json::{Value, json};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::fxui_pics::drawn;
use super::kit::{self, S1, S2, S3, S4};
use super::mixer::keys::listens;
use super::mixer::{SAFE, TINY, VALUE, cut, tint_of, toggle};
use super::{Cr, Create, Grab, MIXER, Named, SMALL, SOUND, TEXT, TOUCH, chip, fade, hit, say};
use crate::create::look;
use crate::create::{CHANNEL_PITCH, Ear, Insert, KNOBS, SLOTS, TEMPO, effect_kind};
use crate::state::{State, Target};

/// How far a finger goes, in points, to turn a knob all the way; and how much finer with Shift held.
const TURN: f32 = 220.0;
const FINE: f32 = 0.15;
/// What a wheel's notch turns a knob by.
const NOTCH: f32 = 0.02;
/// Wheel turns of one knob closer together than this are one step to undo.
const SAME_TURN: std::time::Duration = std::time::Duration::from_millis(600);
/// The most of the user's own presets and chains kept.
const KEPT: usize = 400;
const DIAL_TOP: f32 = 13.0;
/// A dial's least height, and the most room one takes.
const DIAL_H: f32 = 64.0;
const WIDE_DIAL: f32 = 150.0;
const TALL_DIAL: f32 = 132.0;
/// Under this width a board steps its stepped knobs two in a row, their places not laid out.
const NARROW: f32 = 640.0;

/// What a press on an effect's panel, the picker or a knob's menu touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fx {
    Close,
    /// Another filled slot of the strip.
    Slot(u8),
    /// The picker opened for the slot, a kind picked in it (0 empties the slot), and the picker shut.
    Pick,
    Kind(u8),
    Shut,
    On,
    /// An outside plugin: picked, its window, its knobs.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    Plug(super::fxui_plug::Pl),
    /// The effect heard by itself: only what it changes.
    Delta,
    /// The setting kept beside this one, swapped in.
    Other,
    /// The list of presets, one of them, the one beside, and this setting kept as one.
    Presets,
    Preset(u16),
    Step(i8),
    Keep,
    Forget(u16),
    /// The list of channels to key it from, and one of them.
    Keys,
    Key(Option<Ear>),
    /// The recordings of rooms a reverb can play through, one of them or none, and the browser's picked sound as one.
    Rooms,
    Room(Option<u16>),
    RoomPicked,
    /// The band whose knobs are shown, and one dragged on the picture.
    Band(u8),
    Node(u8),
    /// The list of a stepped knob's places, and it put to one of them.
    Places(ParamId),
    Choose(ParamId, u8),
    /// The columns of a picture that is drawn over.
    Draw,
    /// The next page of knobs.
    Page,
    /// The open channel's instrument: its knobs or its presets, a section of its knobs, and its knobs put back as
    /// the sound has them.
    Knobs,
    Part(u8),
    Plain,
    /// A dragged handle on a picture that turns two knobs: across and down.
    Pad(u8, u8),
    /// The picture of a designed drum, dragged by the grips on its curves.
    Grip,
    /// The organ's drawbars put as a setting by its name has them.
    Bars(u8),
    /// A corner of an instrument's envelope, by the knobs it turns: across, and up.
    Env(u8, u8),
    /// Knobs side by side as columns, drawn over.
    Columns,
    /// The strip's whole chain kept, the list of those kept, one put on the strip.
    KeepChain,
    Chains,
    Chain(u16),
    /// A knob's menu.
    Menu(Dm),
    /// A list's ground, which a finger scrolls.
    Ground,
    /// The list of an instrument's sections, where they do not stand down the side.
    Parts,
    /// The FM synth's own pages.
    Fm(super::fxui_fm::Fm),
}

/// A knob's menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dm {
    Type,
    Reset,
    Automate,
    Learn,
    /// Lets the knob follow how loud something plays.
    Follow,
    Shut,
}

/// What stands over the panel's picture.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Over {
    #[default]
    None,
    Picker,
    Presets,
    Keys,
    Rooms,
    Chains,
    /// An outside plugin's parameters, to pick its knobs from; and the outside instruments.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    Parameters,
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    Instruments,
    /// The strips one of an instrument's further outputs can go to.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    Output(u8),
    /// The places of this stepped knob.
    Places(ParamId),
    /// An instrument's sections, and the ways the FM synth's operators may be wired.
    Parts,
    Routes,
}

/// A setting kept by the user: a preset of one effect, by the effect's name, or a strip's whole chain.
#[derive(Clone, Debug)]
struct Kept {
    of: String,
    name: String,
    fx: Vec<Insert>,
    /// The plugins and the recorded rooms its slots play through, by their places here.
    plugins: Vec<PluginRef>,
    rooms: Vec<PathBuf>,
}

/// The place of `x` in `all`, put there when it is new.
fn place<T: Clone + PartialEq>(all: &mut Vec<T>, x: &T) -> u16 {
    let n = all.iter().position(|a| a == x).unwrap_or_else(|| {
        all.push(x.clone());
        all.len() - 1
    });
    n as u16
}

/// The effect panel's own state, one field of [`Create`].
#[derive(Debug, Default)]
pub struct Panel {
    pub(super) over: Over,
    band: u8,
    /// The SOUND section shows the instrument's knobs instead of its presets, and which section of them.
    pub(super) knobs: bool,
    pub(super) part: u8,
    /// The page of knobs shown, where not all of them fit, and how many there were when last drawn.
    pub(super) page: u8,
    /// An outside plugin was just given its knobs: they are still to be read where they stand.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub(super) fresh: bool,
    pages: u8,
    scroll: f32,
    was: f32,
    /// The slot whose other setting is kept, and that setting.
    other: Option<((usize, u8), Insert)>,
    /// The user's own presets and chains, read from the store when first looked at.
    kept: Option<Vec<Kept>>,
    /// The knob whose menu is open and where it stands; the knob last wheeled and when.
    pub(super) menu: Option<(ParamId, Rect)>,
    wheeled: Option<(ParamId, std::time::Instant)>,
    /// Where the finger drawing over a picture was last.
    pen: Option<(f32, f32)>,
    /// What a drag across and up is worth on each picture of an instrument's, by the first knob it turns.
    pub(super) scales: Vec<(u8, Rect)>,
    /// The filter last drawn and what it lets through.
    pub(super) filter: Option<((u8, u32, u32), Vec<f32>)>,
    /// The columns drawn over, the knob of the first and how many.
    pub(super) columns: (Rect, usize, usize),
    /// The picture as last drawn, to turn a touch into a frequency and a gain.
    pub(super) graph: Rect,
    /// The grip held on a designed drum's picture.
    pub(super) grip: Option<super::fxui_grips::Held>,
    /// How far a drawbar goes from in to out; 0 while none are shown.
    pub(super) travel: f32,
    pub(super) fm: super::fxui_fm::Held,
}

/// A knob to draw: its name over it, its value under it, where it stands and whether it starts in its middle.
#[derive(Clone, Copy)]
pub struct Dial<'a> {
    pub name: &'a str,
    pub text: &'a str,
    pub at: f32,
    pub tint: u32,
    pub centred: bool,
}

pub(super) fn db_text(g: f32) -> String {
    if g <= 1e-4 { "-inf".into() } else { format!("{:.1}", 20.0 * g.log10()) }
}

pub(super) fn pan_text(pan: f32) -> String {
    match (pan * 100.0).round() as i32 {
        0 => "C".into(),
        v if v < 0 => format!("L{}", -v),
        v => format!("R{v}"),
    }
}

pub(super) fn hz(f: f32) -> String {
    if f >= 1000.0 { format!("{}k", (f / 100.0).round() / 10.0) } else { format!("{f:.0}") }
}

#[cfg(test)]
pub(super) fn fx_name(kind: u8) -> &'static str {
    effect_kind(kind).map_or("", EffectKind::name)
}

/// The names of a stepped knob's places.
pub(super) type Places = Option<&'static [&'static str]>;

fn kind_places(kind: &EffectKind, id: ParamId) -> Places {
    EffectSpec::new(kind.clone()).choices(usize::from(id.index))
}

/// A knob on a board: what it is, its value in words, and the places of a stepped one.
pub(super) struct Item {
    pub id: ParamId,
    pub name: Cow<'static, str>,
    pub text: String,
    pub places: Places,
    pub v: f32,
    pub d: Desc,
}

/// Whether knob `d` is shown and typed in percent.
fn share(d: &Desc) -> bool {
    d.min >= -1.0 && d.max <= 2.0
}

fn is_fader(id: ParamId) -> bool {
    (id.slot, id.index) == (Slot::Strip, STRIP_GAIN)
}

/// The number typed for a knob: with `k` for thousands, and "inf" for silence.
pub(super) fn number(text: &str) -> Option<f32> {
    let t = text.trim().to_ascii_lowercase();
    if t.contains("inf") {
        return Some(-120.0);
    }
    let end = t.find(|c: char| !(c.is_ascii_digit() || "+-.,".contains(c))).unwrap_or(t.len());
    let v: f32 = t[..end].replace(',', ".").parse().ok()?;
    let rest = t[end..].trim();
    let v = if rest.starts_with('k') { v * 1000.0 } else { v };
    v.is_finite().then_some(v)
}

/// A knob: a groove round three quarters of a turn, the value lit from its start (or its middle when `centred`),
/// a raised cap with a pointer, the name above and the value below. Pressed, it lights. Only what lies in `room`
/// can be touched.
pub(super) fn dial(p: &mut Painter, s: &mut State, r: Rect, room: Rect, d: &Dial<'_>, id: ParamId) {
    let Some(touched) = cut(r, room) else { return };
    let t = Target::Create(Cr::Turn(id));
    let k = (r.w - S2).min(r.h - 28.0).clamp(26.0, 84.0);
    let (cx, cy) = (r.x + r.w * 0.5, r.y + DIAL_TOP + k * 0.5);
    let name = Style { colour: kit::TEXT2, ..kit::CAPTION };
    let push = kit::lift(s, t);
    kit::centred(p, Rect::new(r.x - S1, r.y, r.w + S2, 12.0), name, d.name);
    look::dial(p, (cx, cy), k * 0.5, (if d.centred { 0.5 } else { 0.0 }, d.at), d.tint, push);
    let value = Style { colour: look::mix(TEXT, d.tint, push), ..kit::CAPTION };
    kit::centred(p, Rect::new(r.x - S1, cy + k * 0.5 + 1.0, r.w + S2, 14.0), value, d.text);
    hit(s, touched, t);
}

/// The user's presets and chains, in the store.
fn kept_file() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("create-effects.json"))
}

fn kept_read(text: &str) -> Vec<Kept> {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    let word = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    let all = v.as_array().into_iter().flatten().take(KEPT);
    all.map(|k| {
        let fx = k.get("fx").and_then(Value::as_array).into_iter().flatten().take(SLOTS).map(Insert::from_json);
        let list = |name: &str| k.get(name).and_then(Value::as_array).cloned().unwrap_or_default();
        Kept {
            of: word(k, "of"),
            name: word(k, "name"),
            fx: fx.collect(),
            plugins: list("plugins").into_iter().filter_map(|p| serde_json::from_value(p).ok()).collect(),
            rooms: list("rooms").iter().filter_map(Value::as_str).map(PathBuf::from).collect(),
        }
    })
    .filter(|k| !k.fx.is_empty())
    .collect()
}

fn kept_text(all: &[Kept]) -> String {
    let one = |k: &Kept| {
        json!({
            "of": k.of, "name": k.name, "fx": k.fx.iter().copied().map(Insert::to_json).collect::<Vec<_>>(),
            "plugins": k.plugins, "rooms": k.rooms.iter().map(|r| r.to_string_lossy()).collect::<Vec<_>>(),
        })
    };
    Value::Array(all.iter().map(one).collect()).to_string()
}

/// What a kept chain is filed under, beside the effects' own names.
const CHAIN: &str = "chain";

/// The effect with the knobs of preset `n` of its own.
fn ready_made(kind: u8, n: usize) -> Option<Insert> {
    let k = effect_kind(kind)?;
    let mut ins = Insert::new(kind);
    let descs = EffectSpec::new(k.clone()).descs();
    for &(i, v) in k.presets().get(n)?.knobs {
        let i = usize::from(i);
        if let (Some(knob), Some(d)) = (ins.knobs.get_mut(i), descs.get(i)) {
            *knob = d.to_unit(v);
        }
    }
    Some(ins)
}

/// The first of tabs `widths` wide to show in `room`, so that the `open` one shows and, where it can, one either side:
/// 0 while all of them fit.
fn first_shown(widths: &[f32], open: usize, room: f32) -> usize {
    let wide = |of: &[f32]| of.iter().map(|w| w + S1).sum::<f32>() - S1;
    if wide(widths) <= room {
        return 0;
    }
    let last = (open + 2).min(widths.len());
    let near = open.saturating_sub(1);
    // As far back as still leaves the one after it on the screen.
    (0..near).find(|&n| wide(&widths[n..last]) <= room).unwrap_or(if wide(&widths[near..=open]) <= room {
        near
    } else {
        open
    })
}

/// The band a knob called "3 Freq" is of, and what it is called there.
fn band_of(d: &Desc) -> Option<u8> {
    d.name.split_once(' ').and_then(|(n, _)| n.parse().ok())
}

fn own_name(d: &Desc) -> &'static str {
    if band_of(d).is_some() { d.name.split_once(' ').map_or(d.name, |x| x.1) } else { d.name }
}

impl Panel {
    /// Keeps the list from scrolling past `most`, and how far it is.
    pub(super) fn scroll_to(&mut self, most: f32) {
        self.scroll = self.scroll.min(most);
    }

    pub(super) fn scrolled_by(&self) -> f32 {
        self.scroll
    }

    /// How many pages the knobs were drawn on.
    pub(super) fn paged(&mut self, pages: u8) {
        self.pages = pages;
    }

    pub(super) fn band(&self) -> u8 {
        self.band
    }
}

impl Create {
    /// How much of a drag counts: all of it, or a little with Shift held.
    pub(super) fn fine(&self) -> f32 {
        if self.fine_drag { FINE } else { 1.0 }
    }

    /// Where the dial of `id` stands, 0 to 1; a fader's runs on decibels.
    fn dial_at(&self, id: ParamId) -> Option<f32> {
        let u = self.project.learned(id)?;
        Some(if is_fader(id) { super::mixer::taper(u) } else { u })
    }

    fn dial_to(&mut self, id: ParamId, at: f32) {
        let at = at.clamp(0.0, 1.0);
        self.project.set_learned(id, if is_fader(id) { super::mixer::gain(at) } else { at });
    }

    pub(super) fn turn_press(&mut self, id: ParamId) {
        self.fm_touched(id);
        if let Some(at) = self.dial_at(id) {
            self.edit();
            self.grab = Some(Grab::Level(at));
        }
    }

    /// Up and right turn a knob up; one that steps goes from place to place.
    pub(super) fn turn_drag(&mut self, id: ParamId, from: f32, (dx, dy): (f32, f32)) {
        if let Some(travel) = self.bar_travel(id) {
            // A drawbar goes along with the finger, down for more, and rests on its marks unless it is moved finely.
            let at = from + dy / travel * self.fine();
            let marks = 8.0;
            return self.dial_to(id, if self.fine_drag { at } else { (at * marks).round() / marks });
        }
        let at = from + (dx - dy) / TURN * self.fine();
        let channel = self.project.channels.get_mut(usize::from(id.strip));
        match channel.filter(|_| (id.slot, id.index) == (Slot::Source, CHANNEL_PITCH) && !self.fine_drag) {
            // A channel's pitch goes by whole semitones, its cents left as they are; with Shift it goes freely.
            Some(ch) => {
                let cents = ch.pitch - ch.pitch.round();
                ch.pitch = ((at * 48.0).round() - 24.0 + cents).clamp(-24.0, 24.0);
            }
            None => self.dial_to(id, at),
        }
    }

    /// A knob put back where it starts.
    pub(super) fn turn_back(&mut self, id: ParamId) {
        self.edit();
        let u = self.project.start(id);
        self.project.set_learned(id, u);
    }

    /// The step to undo a wheel over `id` makes, one for all it turns in one go.
    pub(super) fn wheel_edit(&mut self, id: ParamId) {
        let now = crate::clock::now();
        let same = self.fx.wheeled.is_some_and(|(was, at)| was == id && crate::clock::elapsed(at) < SAME_TURN);
        if !same {
            self.edit();
        }
        self.fx.wheeled = Some((id, now));
    }

    /// A wheel over the dial of `id`; turned on by the same wheel, it stays one step to undo.
    pub(super) fn turn_wheel(&mut self, id: ParamId, dy: f32, fine: bool) {
        self.turned(id);
        self.wheel_edit(id);
        if let Some(at) = self.dial_at(id) {
            self.dial_to(id, at + dy.signum() * if fine { NOTCH * FINE } else { NOTCH });
        }
    }

    /// The value of `id` as it is typed: decibels for a level, percent for a share or a pan, else the knob's own.
    pub(super) fn knob_value(&self, id: ParamId) -> Option<String> {
        if id == TEMPO {
            let mut line = String::new();
            super::transport::bpm_text(&mut line, self.project.bpm);
            return Some(line);
        }
        self.knob_at(id, self.project.learned(id)?).map(|x| x.0)
    }

    /// The value of `id` at `place`, 0 to 1 over its travel, as it is typed, and its unit where it has one.
    pub(super) fn knob_at(&self, id: ParamId, place: f32) -> Option<(String, &'static str)> {
        let knob = self.project.knob(id)?;
        let v = knob.value(place);
        Some(match (knob.scale, share(&knob.desc)) {
            (Scale::Level, _) => (db_text(v), " dB"),
            (_, true) => (format!("{:.0}", v * 100.0), "%"),
            _ if v.abs() >= 100.0 => (format!("{v:.0}"), ""),
            _ => (format!("{v:.2}"), ""),
        })
    }

    /// A value typed for `id`, as [`Create::knob_value`] shows it.
    pub(super) fn knob_typed(&mut self, id: ParamId, text: &str) {
        // A song can go slower and faster than the controls of the gear turn it.
        if id == TEMPO {
            if let Some(v) = number(text) {
                self.project.bpm = crate::create::pulse::tempo(v);
            }
            return;
        }
        if let Some(place) = self.knob_read(id, text) {
            self.project.set_learned(id, place);
        }
    }

    /// The place, 0 to 1 over its travel, of a value typed for `id`.
    pub(super) fn knob_read(&self, id: ParamId, text: &str) -> Option<f32> {
        let (v, knob) = (number(text)?, self.project.knob(id)?);
        let v = match (knob.scale, share(&knob.desc)) {
            (Scale::Level, _) => 10f32.powf(v / 20.0),
            (_, true) => v / 100.0,
            _ => v,
        };
        Some(knob.place(v.clamp(knob.desc.min, knob.desc.max)))
    }

    /// The menu of knob `id`, opened beside it.
    pub(super) fn knob_menu(&mut self, s: &State, t: Cr, id: ParamId) {
        let at = s.rect_of(Target::Create(t));
        self.grab = None;
        self.fx.menu = at.map(|r| (id, r));
    }

    fn menu_press(&mut self, s: &mut State, d: Dm) {
        // TYPE leaves the menu open, showing what is typed.
        let Some((id, _)) = (if d == Dm::Type { self.fx.menu } else { self.fx.menu.take() }) else { return };
        match d {
            Dm::Type => self.rename(s, Named::Value(id)),
            Dm::Reset => self.turn_back(id),
            Dm::Automate => self.automate(s, id),
            Dm::Learn => {
                self.learning = true;
                self.links().arm(&crate::create::links::Tie::Knob(id));
                say(s, "Move a knob or fader on your controller".into());
            }
            Dm::Follow => self.follow_new(s, id),
            Dm::Shut => {}
        }
    }

    /// The knob menu over everything else in Create.
    pub(super) fn draw_knob_menu(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some((id, at)) = self.fx.menu else { return };
        let Some(name) = self.project.knob_label(id) else {
            self.fx.menu = None;
            return;
        };
        hit(s, r, Target::Create(Cr::Fx(Fx::Menu(Dm::Shut))));
        p.layer();
        let w = if id.slot == Slot::Source { 340.0 } else { 400.0 };
        let h = 44.0 + TOUCH + S2;
        let x = (at.x + at.w * 0.5 - w * 0.5).clamp(r.x + S2, (r.x + r.w - w - S2).max(r.x + S2));
        let over = at.y - h - S2;
        let y = if over > r.y { over } else { (at.y + at.h + S2).min(r.y + r.h - h - S2) };
        p.glow(x, y + 6.0, w, h, kit::R3, 18.0, fade(rgb(0x000000), 0xd0));
        p.outlined(x, y, w, h, kit::R3, kit::INK4, 1.0, kit::LINE);
        let typed = match &self.naming {
            Some((Named::Value(of), text)) if *of == id => format!("{text}|"),
            _ => self.knob_value(id).unwrap_or_default(),
        };
        p.text_in(x + S3, y + 27.0, w - 100.0, kit::LABEL, &name);
        let vw = p.text_width(kit::TITLE, &typed);
        p.text(x + w - S3 - vw, y + 28.0, kit::TITLE, &typed);
        let does = [
            ("Type", Dm::Type),
            ("Reset", Dm::Reset),
            ("Automate", Dm::Automate),
            ("Learn", Dm::Learn),
            ("Follow", Dm::Follow),
        ];
        // Only the mixer's knobs follow a sound.
        let does = &does[..if id.slot == Slot::Source { 4 } else { 5 }];
        let bw = (w - S2 * 2.0 - S1 * (does.len() - 1) as f32) / does.len() as f32;
        for (n, &(label, d)) in does.iter().enumerate() {
            let b = Rect::new(x + S2 + n as f32 * (bw + S1), y + 44.0, bw, TOUCH);
            chip(p, s, b, label, false, Cr::Fx(Fx::Menu(d)));
        }
    }

    /// What slot `x` holds, by name.
    pub(super) fn slot_name(&self, x: &Insert) -> Cow<'static, str> {
        match x.plugin.and_then(|n| self.project.plugins.get(usize::from(n))) {
            // A file is named as its maker sells it; one without a file (an Audio Unit) only by its id.
            Some(p) => p.file.file_stem().map_or(p.id.clone(), |f| f.to_string_lossy().into_owned()).into(),
            None => effect_kind(x.kind).map_or("", EffectKind::name).into(),
        }
    }

    /// The effect whose panel is open.
    fn open_fx(&mut self) -> Option<&mut Insert> {
        let (i, k) = self.insert?;
        self.project.strips.get_mut(i)?.inserts.get_mut(usize::from(k))
    }

    fn kept(&mut self) -> &mut Vec<Kept> {
        self.fx.kept.get_or_insert_with(|| {
            kept_read(&kept_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default())
        })
    }

    fn keep(&mut self, s: &mut State, of: &str, mut fx: Vec<Insert>) {
        // Places in this project's lists mean nothing to another: what is kept has its own.
        let (mut plugins, mut rooms) = (Vec::new(), Vec::new());
        for x in &mut fx {
            let plugin = x.plugin.and_then(|n| self.project.plugins.get(usize::from(n)));
            x.plugin = plugin.map(|p| place(&mut plugins, p));
            let room = x.impulse.and_then(|n| self.project.impulses.get(usize::from(n)));
            x.impulse = room.map(|r| place(&mut rooms, r));
        }
        let all = self.kept();
        let n = all.iter().filter(|k| k.of == of).count() + 1;
        let name = format!("{} {n}", if of == CHAIN { "Chain" } else { of });
        all.push(Kept { of: of.to_owned(), name: name.clone(), fx, plugins, rooms });
        let from = all.len().saturating_sub(KEPT);
        all.drain(..from);
        self.keep_file(s);
        say(s, format!("Kept as {name}"));
    }

    /// The effects of kept `n`, with their plugins and rooms in this project's lists.
    fn brought(&mut self, n: usize) -> Option<Vec<Insert>> {
        let k = self.kept().get(n)?.clone();
        let here = |x: Insert| {
            let plugin = x.plugin.and_then(|n| k.plugins.get(usize::from(n)).cloned());
            let room = x.impulse.and_then(|n| k.rooms.get(usize::from(n)).cloned());
            let plugin = plugin.map(|p| self.project.add_plugin(p));
            Insert { plugin, impulse: room.map(|r| self.project.add_impulse(r)), ..x }
        };
        Some(k.fx.iter().copied().map(here).collect())
    }

    fn keep_file(&mut self, s: &mut State) {
        let text = kept_text(self.kept());
        if let Some(Err(e)) = kept_file().map(|f| std::fs::write(f, text)) {
            say(s, format!("Could not keep it: {e}"));
        }
    }

    /// The presets of effect `kind`: its own, then the user's by their place among all kept.
    fn fx_presets(&mut self, kind: u8) -> Vec<(String, Option<usize>)> {
        let Some(k) = effect_kind(kind) else { return Vec::new() };
        let mut out: Vec<_> = k.presets().iter().map(|x| (x.name.to_owned(), None)).collect();
        let mine = self.kept().iter().enumerate().filter(|x| x.1.of == k.name());
        out.extend(mine.map(|(n, x)| (x.name.clone(), Some(n))));
        out
    }

    /// Puts preset `n` of [`Create::fx_presets`] on the open effect, its key and light left as they are.
    fn put_preset(&mut self, n: usize) {
        let Some(kind) = self.open_fx().map(|x| x.kind) else { return };
        let Some((_, mine)) = self.fx_presets(kind).into_iter().nth(n) else { return };
        self.edit();
        let got = match mine {
            Some(k) => self.brought(k).and_then(|x| x.first().copied()),
            None => ready_made(kind, n),
        };
        if let (Some(ins), Some(got)) = (self.open_fx(), got) {
            (ins.knobs, ins.mix, ins.impulse) = (got.knobs, got.mix, got.impulse);
        }
    }

    /// Which preset the open effect stands on now, its knobs untouched since.
    fn on_preset(&mut self, ins: &Insert) -> Option<usize> {
        let all = self.fx_presets(ins.kind);
        (0..all.len()).find(|&n| {
            let of = match all[n].1 {
                Some(k) => self.kept().get(k).and_then(|x| x.fx.first().cloned()),
                None => ready_made(ins.kind, n),
            };
            of.is_some_and(|x| x.knobs.iter().zip(&ins.knobs).all(|(a, b)| (a - b).abs() < 1e-4))
        })
    }

    pub(super) fn fx_press(&mut self, s: &mut State, t: Fx) {
        match t {
            Fx::Close => (self.insert, self.fx.over) = (None, Over::None),
            Fx::Slot(k) => {
                if let Some((i, _)) = self.insert {
                    self.insert = Some((i, k));
                    (self.fx.over, self.fx.band, self.fx.page) = (Over::None, 0, 0);
                }
            }
            Fx::Pick => self.show(Over::Picker),
            Fx::Presets => self.show(Over::Presets),
            Fx::Keys => self.show(Over::Keys),
            Fx::Places(n) => self.show(Over::Places(n)),
            Fx::Shut => {
                self.fx.over = Over::None;
                // Shut with nothing picked, an empty slot has no panel to go back to.
                if self.open_fx().is_none_or(|x| x.is_empty()) {
                    self.insert = None;
                }
            }
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            Fx::Plug(t) => self.plug_press(s, t),
            Fx::Kind(kind) => {
                self.edit();
                if let Some(ins) = self.open_fx() {
                    *ins = Insert::new(kind);
                }
                (self.fx.over, self.fx.band, self.fx.page) = (Over::None, 0, 0);
                if kind == 0 {
                    self.insert = None;
                }
            }
            Fx::On => {
                self.edit();
                if let Some(ins) = self.open_fx() {
                    ins.off ^= true;
                }
            }
            Fx::Delta => {
                self.edit();
                if let Some(ins) = self.open_fx() {
                    ins.delta ^= true;
                }
            }
            Fx::Other => self.swap_other(s),
            Fx::Preset(n) => {
                self.put_preset(usize::from(n));
                self.fx.over = Over::None;
            }
            Fx::Step(by) => {
                let Some(ins) = self.open_fx().cloned() else { return };
                let n = self.fx_presets(ins.kind).len();
                if n > 0 {
                    let at = self.on_preset(&ins).map_or(if by > 0 { 0 } else { n - 1 }, |k| {
                        (k as isize + isize::from(by)).rem_euclid(n as isize) as usize
                    });
                    self.put_preset(at);
                }
            }
            Fx::Keep => {
                if let Some(ins) = self.open_fx().cloned()
                    && let Some(k) = effect_kind(ins.kind)
                {
                    self.keep(s, k.name(), vec![ins]);
                }
            }
            Fx::Forget(n) => {
                let all = self.kept();
                if usize::from(n) < all.len() {
                    all.remove(usize::from(n));
                    self.keep_file(s);
                }
            }
            Fx::Key(c) => {
                self.edit();
                if let Some(ins) = self.open_fx() {
                    ins.key = c;
                }
                self.fx.over = Over::None;
            }
            Fx::Rooms => self.show(Over::Rooms),
            Fx::Room(n) => {
                self.edit();
                if let Some(ins) = self.open_fx() {
                    ins.impulse = n;
                }
                self.fx.over = Over::None;
            }
            Fx::RoomPicked => {
                let Some((name, path)) = self.picked.clone() else {
                    return say(s, "Pick a recording of a room in the browser first".into());
                };
                self.edit();
                let n = self.project.add_impulse(path);
                if let Some(ins) = self.open_fx() {
                    ins.impulse = Some(n);
                }
                self.fx.over = Over::None;
                say(s, format!("It sounds as {name} does"));
            }
            Fx::Band(b) => self.fx.band = b,
            // From the wavetable page to the knobs, whichever way they were left.
            Fx::Knobs => {
                (self.fx.knobs, self.fx.over, self.fx.page) = (self.wave_shut() || !self.fx.knobs, Over::None, 0);
            }
            Fx::Part(n) => (self.fx.part, self.fx.over, self.fx.page) = (n, Over::None, 0),
            Fx::Plain => {
                self.edit();
                self.project.channels[self.channel].knobs.clear();
            }
            Fx::Page => self.fx.page = (self.fx.page + 1) % self.fx.pages.max(1),
            Fx::Node(b) => {
                self.edit();
                self.fx.band = b;
            }
            Fx::Choose(id, step) => {
                self.edit();
                if let Some(knob) = self.project.knob(id) {
                    self.project.set_learned(id, knob.place(knob.desc.min + f32::from(step)));
                }
                self.fx.over = Over::None;
            }
            Fx::Pad(a, b) => self.pad_press(a, b),
            Fx::Grip => self.grip_press(),
            Fx::Bars(n) => self.set_bars(s, n),
            Fx::Env(a, b) => self.env_press(a, b),
            Fx::Columns => {
                self.edit();
                self.fx.pen = Some(self.tap);
                self.columns_drawn(self.tap, self.tap);
            }
            Fx::Draw => {
                self.edit();
                self.fx.pen = Some(self.tap);
                self.draw_columns(None, self.tap);
            }
            Fx::KeepChain => {
                let mut fx = self.project.strips[self.desk.strip].inserts.to_vec();
                // A strip of this project's means nothing to the next.
                fx.iter_mut().for_each(|x| x.key = x.key.filter(|k| k.strip().is_none()));
                self.keep(s, CHAIN, fx);
            }
            Fx::Chains => self.show(Over::Chains),
            Fx::Chain(n) => {
                self.edit();
                let Some(fx) = self.brought(usize::from(n)) else { return };
                let st = &mut self.project.strips[self.desk.strip];
                for (slot, x) in st.inserts.iter_mut().zip(fx.into_iter().chain(std::iter::repeat(Insert::new(0)))) {
                    *slot = x;
                }
                self.project.settle_keys(self.desk.strip);
                self.fx.over = Over::None;
            }
            Fx::Menu(d) => self.menu_press(s, d),
            Fx::Ground => self.fx.was = self.fx.scroll,
            Fx::Parts => self.show(Over::Parts),
            Fx::Fm(t) => self.fm_press(s, t),
        }
    }

    pub(super) fn show(&mut self, over: Over) {
        self.fx.over = if self.fx.over == over { Over::None } else { over };
        self.fx.scroll = 0.0;
    }

    /// The setting kept beside this one swapped in; the first time, this one is kept and stays.
    fn swap_other(&mut self, s: &mut State) {
        let (Some(at), Some(now)) = (self.insert, self.open_fx().cloned()) else { return };
        match self.fx.other.take().filter(|o| o.0 == at && o.1.kind == now.kind) {
            Some((_, other)) => {
                self.edit();
                if let Some(ins) = self.open_fx() {
                    *ins = other;
                }
                self.project.settle_keys(at.0);
            }
            None => say(s, "Kept: turn the knobs, then A/B swaps the two".into()),
        }
        self.fx.other = Some((at, now));
    }

    pub(super) fn fx_drag(&mut self, t: Fx, x: f32, y: f32) {
        match t {
            Fx::Ground => self.fx.scroll = (self.fx.was - (y - self.tap.1)).max(0.0),
            Fx::Node(b) => self.node_drag(b, x, y),
            Fx::Pad(a, b) => self.pad_drag(a, b, x, y),
            Fx::Grip => self.grip_drag((x, y)),
            Fx::Env(a, b) => self.env_drag(a, b, x, y),
            Fx::Columns => {
                let from = self.fx.pen.replace((x, y)).unwrap_or((x, y));
                self.columns_drawn(from, (x, y));
            }
            Fx::Draw => {
                let from = self.fx.pen.replace((x, y));
                self.draw_columns(from, (x, y));
            }
            Fx::Fm(t) => self.fm_drag(t, x, y),
            _ => {}
        }
    }

    /// A wheel over an open list.
    pub(super) fn fx_wheel(&mut self, dy: f32) {
        self.fx.scroll = (self.fx.scroll - dy).max(0.0);
    }

    pub(super) fn fx_listing(&self) -> bool {
        self.fx.over != Over::None
    }

    /// Escape and Back: what stands over the panel goes first, then the panel. False when nothing was open.
    pub(super) fn fx_back(&mut self, s: &mut State) -> bool {
        if self.fx.menu.take().is_some() {
            return true;
        }
        // The list of an instrument's knob goes back to its board.
        if self.section == SOUND && std::mem::take(&mut self.fx.over) != Over::None {
            return true;
        }
        let open = self.section == MIXER && (self.insert.is_some() || self.fx.over != Over::None);
        if open {
            self.fx_press(s, if self.fx.over == Over::None { Fx::Close } else { Fx::Shut });
        }
        open
    }

    /// The open effect: its strip's slots to go between, its light, mix, presets and sidechain, its picture and
    /// its knobs.
    pub(super) fn fx_panel(&mut self, p: &mut Painter, s: &mut State, r: Rect, i: usize, k: u8) {
        let st = &self.project.strips[i];
        let tint = tint_of(i, st);
        let ins = st.inserts[usize::from(k)];
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK1);
        hit(s, r, Target::Create(Cr::Fx(Fx::Ground)));
        let y = r.y + S1;
        let mut x = chip(p, s, Rect::new(r.x + S2, y, 84.0, TOUCH), "Mixer", false, Cr::Fx(Fx::Close)) + S3;
        p.rect(x, y + S3, 4.0, TOUCH - S3 * 2.0, 2.0, tint);
        let room = (r.w - 420.0).clamp(60.0, 150.0);
        x += S2 + p.text_in(x + S2, y + 30.0, room, kit::TITLE, &st.name) + S3;
        let kw = 132.0;
        let filled: Vec<(usize, Cow<'static, str>, bool)> = (st.inserts.iter().enumerate())
            .filter(|x| !x.1.is_empty())
            .map(|(n, x)| (n, self.slot_name(x), x.off))
            .collect();
        // Where not all of them fit, the open one shows with the one before it and as many after as there is room for.
        let widths: Vec<f32> = filled.iter().map(|f| (p.text_width(kit::LABEL, &f.1) + 18.0).max(TOUCH)).collect();
        let end = r.x + r.w - kw - S3;
        let open = filled.iter().position(|f| f.0 == usize::from(k)).unwrap_or(0);
        let from = first_shown(&widths, open, end - x);
        for ((n, label, off), &w) in filled.iter().zip(&widths).skip(from) {
            if x + w > end {
                break;
            }
            let look = match (*n == usize::from(k), *off) {
                (true, _) => kit::Look::On(tint),
                (_, true) => kit::Look::Quiet,
                _ => kit::Look::Plain,
            };
            kit::button(p, s, Rect::new(x, y, w, TOUCH), label, look, Target::Create(Cr::Fx(Fx::Slot(*n as u8))));
            x += w + S1;
        }
        let name = if ins.is_empty() { "Pick".into() } else { self.slot_name(&ins) };
        let change = Rect::new(r.x + r.w - kw - S2, y, kw, TOUCH);
        chip(p, s, change, &name, self.fx.over == Over::Picker, Cr::Fx(Fx::Pick));
        let body = Rect::new(r.x + S2, y + TOUCH + S1, r.w - S4, r.h - TOUCH - S2 - S1);
        match self.fx.over {
            Over::Picker => return self.picker(p, s, body, &ins),
            Over::Chains => return self.chain_list(p, s, body),
            _ => {}
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        if ins.plugin.is_some() {
            return self.plug_panel(p, s, body, (i, k), &ins, tint);
        }
        let Some(kind) = effect_kind(ins.kind) else { return };
        let used = self.tools(p, s, body, (i, k), &ins, tint);
        let body = Rect::new(body.x, body.y + used, body.w, body.h - used);
        match self.fx.over {
            Over::Presets => return self.preset_list(p, s, body, ins.kind),
            Over::Keys => return self.key_list(p, s, body, i, ins.key),
            Over::Rooms => return self.room_list(p, s, body, ins.impulse),
            Over::Places(id) => return self.place_list(p, s, body, id, kind_places(kind, id)),
            _ => {}
        }
        let spec = EffectSpec::new(kind.clone());
        // The picture beside the knobs where the panel is low, as on a phone held across; over them where it is tall.
        let (graph, knobs) = if body.h < 480.0 && body.w >= body.h {
            let gw = (body.w * 0.5).floor();
            (Rect::new(body.x, body.y, gw, body.h), Rect::new(body.x + gw + S2, body.y, body.w - gw - S2, body.h))
        } else {
            // The picture takes what the knobs leave.
            let gh = (body.h - self.knob_room(&spec, body.w) - S2).clamp(body.h * 0.35, body.h * 0.7).floor();
            (Rect::new(body.x, body.y, body.w, gh), Rect::new(body.x, body.y + gh + S2, body.w, body.h - gh - S2))
        };
        kit::well(p, graph);
        self.fx_picture(p, s, graph, &ins, &spec, (i, k), tint);
        self.fx_knobs(p, s, knobs, &ins, &spec, (i, k), tint);
    }

    /// The row under the panel's head: the light, how much is mixed in, the presets, A/B and the sidechain.
    /// Returns the height it took.
    fn tools(&mut self, p: &mut Painter, s: &mut State, r: Rect, (i, k): (usize, u8), ins: &Insert, tint: u32) -> f32 {
        let on = self.on_preset(ins);
        let all = self.fx_presets(ins.kind);
        let plain = ins.knobs == Insert::new(ins.kind).knobs;
        let name = on.map_or(if plain { "As it starts" } else { "Own setting" }, |n| all[n].0.as_str()).to_owned();
        let mut x = r.x;
        toggle(p, s, Rect::new(x, r.y, TOUCH, TOUCH), "On", !ins.off, SAFE, Cr::Fx(Fx::On));
        x += TOUCH + S1;
        // The mix, dragged across its own bar.
        let mix = Rect::new(x, r.y, 92.0, TOUCH);
        let id = ParamId::new(i as u16, Slot::Insert(k), INSERT_MIX);
        p.outlined(mix.x, mix.y + 2.0, mix.w, mix.h - 4.0, kit::R2, kit::INK0, 1.0, kit::LINE_SOFT);
        p.rect(mix.x + 1.0, mix.y + mix.h - 9.0, (mix.w - 2.0) * ins.mix, 6.0, 3.0, fade(tint, 0xc0));
        kit::centred(p, Rect::new(mix.x, mix.y, mix.w, mix.h - S2), VALUE, &format!("Mix {:.0}%", ins.mix * 100.0));
        hit(s, mix, Target::Create(Cr::Turn(id)));
        x += mix.w + S2;
        if !all.is_empty() {
            chip(p, s, Rect::new(x, r.y, TOUCH, TOUCH), "<", false, Cr::Fx(Fx::Step(-1)));
            x += TOUCH + S1;
        }
        let nw = (r.w - (x - r.x) - 5.0 * (TOUCH + S1) - 24.0).clamp(90.0, 220.0);
        chip(p, s, Rect::new(x, r.y, nw, TOUCH), &name, self.fx.over == Over::Presets, Cr::Fx(Fx::Presets));
        x += nw + S1;
        if !all.is_empty() {
            chip(p, s, Rect::new(x, r.y, TOUCH, TOUCH), ">", false, Cr::Fx(Fx::Step(1)));
            x += TOUCH + S1;
        }
        chip(p, s, Rect::new(x, r.y, TOUCH, TOUCH), "Keep", false, Cr::Fx(Fx::Keep));
        x += TOUCH + S1;
        let compared = self.fx.other.as_ref().is_some_and(|o| o.0 == (i, k));
        chip(p, s, Rect::new(x, r.y, TOUCH, TOUCH), "A/B", compared, Cr::Fx(Fx::Other));
        x += TOUCH + S1;
        chip(p, s, Rect::new(x, r.y, TOUCH + S2, TOUCH), "Delta", ins.delta, Cr::Fx(Fx::Delta));
        x += TOUCH + S2 + S1;
        let left = r.x + r.w - x;
        if listens(ins.kind) && left >= TOUCH {
            let from = ins.key.map_or("Key", |k| self.ear_name(k));
            let b = Rect::new(x, r.y, left.min(120.0), TOUCH);
            chip(p, s, b, from, ins.key.is_some(), Cr::Fx(Fx::Keys));
            x += b.w;
        } else if effect_kind(ins.kind) == Some(&EffectKind::Space) && left >= TOUCH {
            let room = ins.impulse.and_then(|n| self.project.impulses.get(usize::from(n)));
            let name = room.and_then(|f| f.file_stem()).map_or("Room".into(), |f| f.to_string_lossy().into_owned());
            chip(p, s, Rect::new(x, r.y, left.min(120.0), TOUCH), &name, room.is_some(), Cr::Fx(Fx::Rooms));
            x += left.min(120.0);
        }
        // What it is for, where the row has room left.
        let said = Rect::new(x + S2, r.y, r.x + r.w - x - S2, TOUCH);
        if said.w >= 160.0 {
            kit::sentence(p, said, SMALL, effect_kind(ins.kind).map_or("", |k| k.about()));
        }
        TOUCH + S2
    }

    /// The height the knobs of `spec` take across `w`: their bands, each stepped one's row and the dials.
    fn knob_room(&self, spec: &EffectSpec, w: f32) -> f32 {
        let descs = spec.descs();
        let banded = descs.iter().any(|d| band_of(d).is_some());
        let shown = (0..descs.len())
            .filter(|&n| band_of(&descs[n]).is_none_or(|b| b == self.fx.band + 1) && !drawn(&spec.kind).contains(&n));
        let (steps, dials) = shown.fold((0usize, 0), |(a, b), n| match spec.choices(n) {
            Some(_) => (a + 1, b),
            None => (a, b + 1),
        });
        let rows = (dials as f32 / (w / WIDE_DIAL).floor().max(1.0)).ceil();
        let steps: usize = if w < NARROW { steps.div_ceil(2) } else { steps };
        (steps + usize::from(banded)) as f32 * (TOUCH + S1) + rows * TALL_DIAL
    }

    /// The open effect's knobs. Of one with numbered bands only the chosen band's show, the bands to choose between
    /// over them.
    #[allow(clippy::too_many_arguments, reason = "the panel's parts share these")]
    fn fx_knobs(
        &mut self,
        p: &mut Painter,
        s: &mut State,
        r: Rect,
        ins: &Insert,
        spec: &EffectSpec,
        (i, k): (usize, u8),
        tint: u32,
    ) {
        let descs = spec.descs();
        let bands = descs.iter().filter_map(band_of).max().unwrap_or(0);
        let mut y = r.y;
        if bands > 0 {
            self.fx.band = self.fx.band.min(bands - 1);
            let w = ((r.w - S1 * f32::from(bands - 1)) / f32::from(bands)).min(96.0);
            for b in 0..bands {
                let c = Rect::new(r.x + f32::from(b) * (w + S1), y, w, TOUCH);
                chip(p, s, c, &format!("{}", b + 1), b == self.fx.band, Cr::Fx(Fx::Band(b)));
            }
            y += TOUCH + S1;
        }
        let band = self.fx.band + 1;
        let shown = descs
            .iter()
            .enumerate()
            .take(KNOBS)
            .filter(|&(n, d)| band_of(d).is_none_or(|b| b == band) && !drawn(&spec.kind).contains(&n));
        let items: Vec<Item> = shown
            .map(|(n, d)| {
                let v = d.from_unit(ins.knobs[n]);
                let id = ParamId::new(i as u16, Slot::Insert(k), n as u8);
                Item { id, name: own_name(d).into(), text: spec.text(n, v), places: spec.choices(n), v, d: *d }
            })
            .collect();
        self.board(p, s, Rect::new(r.x, y, r.w, r.y + r.h - y), &items, tint);
    }

    /// Knobs on a board: the stepped ones in rows, the rest as dials under them, as many across as leave each a
    /// finger wide and all of them on the screen; those that still do not fit wait on the next page.
    pub(super) fn board(&mut self, p: &mut Painter, s: &mut State, r: Rect, items: &[Item], tint: u32) {
        let (steps, dials): (Vec<&Item>, Vec<&Item>) = items.iter().partition(|x| x.places.is_some());
        let mut y = r.y;
        // Where the board is narrow, stepped knobs stand two in a row and step only.
        let low = r.w < NARROW;
        // Two arrows and a word between them take this much.
        let across = if low && r.w >= 2.0 * (TOUCH * 2.0 + 72.0) { 2 } else { 1 };
        let sw = (r.w - S1 * (across - 1) as f32) / across as f32;
        let bar = |y: f32, m: usize| {
            Rect::new(r.x + (m % across) as f32 * (sw + S1), y + (m / across) as f32 * (TOUCH + S1), sw, TOUCH)
        };
        let step_h = steps.len().div_ceil(across) as f32 * (TOUCH + S1);
        // Too many of them for the board: they too are paged, before the dials.
        let room =
            (((r.h - if dials.is_empty() { 0.0 } else { DIAL_H }) / (TOUCH + S1)).floor() as usize).max(1) * across;
        let paged = step_h > r.h || !dials.is_empty() && step_h + DIAL_H > r.h;
        let page = usize::from(self.fx.page);
        let step_pages = if paged { steps.len().div_ceil((room - 1).max(1)).max(1) } else { 1 };
        let per = if paged { (room - 1).max(1) } else { steps.len().max(1) };
        let mut all = step_pages;
        let shown: Vec<&Item> = steps.iter().copied().skip(page % step_pages * per).take(per).collect();
        // Their names stand in one column, as wide as the longest of them.
        let name_w = |x: &&Item| p.text_width(SMALL, &x.name) + S1 + S2;
        let label = if low { 0.0 } else { steps.iter().map(name_w).fold(64.0, f32::max).min(r.w * 0.2) };
        for (m, x) in shown.iter().enumerate() {
            let Some(names) = x.places else { continue };
            let on = (x.v.round().max(0.0) as usize).min(names.len() - 1);
            let open = Cr::Fx(Fx::Places(x.id));
            self.steps(p, s, bar(y, m), (&x.name, label), names, on, open, |v| Cr::Fx(Fx::Choose(x.id, v)));
        }
        let more = |p: &mut Painter, s: &mut State, b: Rect, page: usize, pages: usize| {
            chip(p, s, b, &format!("{}/{pages} >", page % pages + 1), false, Cr::Fx(Fx::Page));
        };
        if paged && step_pages > 1 {
            more(p, s, bar(y, shown.len()), page, step_pages);
        }
        y += (shown.len() + usize::from(paged && step_pages > 1)).div_ceil(across) as f32 * (TOUCH + S1);
        if !dials.is_empty() {
            let left = r.y + r.h - y;
            let most = (r.w / (TOUCH + S2)).floor().max(1.0) as usize;
            let fit = most * ((left / DIAL_H).floor() as usize).max(1);
            let pages = if dials.len() > fit { dials.len().div_ceil(fit - 1) } else { 1 };
            let per = if pages > 1 { fit - 1 } else { fit };
            let shown: Vec<&Item> = dials.iter().copied().skip(page % pages * per).take(per).collect();
            let cells = shown.len() + usize::from(pages > 1);
            let cols = (1..=most.min(cells))
                .find(|&c| cells.div_ceil(c) as f32 * 92.0 <= left && r.w / c as f32 <= WIDE_DIAL)
                .unwrap_or(most.min(cells));
            let rows = cells.div_ceil(cols);
            let (cw, ch) = ((r.w / cols as f32).min(WIDE_DIAL), (left / rows as f32).min(TALL_DIAL));
            let cell = |m: usize| {
                let (x, y) = (r.x + (m % cols) as f32 * cw + 2.0, y + (m / cols) as f32 * ch);
                Rect::new(x, y, cw - S1, (ch - 2.0).max(TOUCH))
            };
            for (m, x) in shown.iter().enumerate() {
                let at = self.project.learned(x.id).unwrap_or_default();
                let centred = x.d.min < 0.0 && x.d.max > 0.0;
                dial(p, s, cell(m), r, &Dial { name: &x.name, text: &x.text, at, tint, centred }, x.id);
            }
            if pages > 1 {
                let c = cell(cells - 1);
                more(p, s, Rect::new(c.x, c.y + (c.h - TOUCH) * 0.5, c.w, TOUCH), page, pages);
            }
            all = all.max(pages);
        }
        self.fx.pages = all as u8;
    }

    /// A stepped knob in a row: its name, then its places side by side with the one it is on lit; or, when they
    /// do not fit, the one before, the one it is on (which opens them all) and the one after.
    #[allow(clippy::too_many_arguments, reason = "a row of places is all of these")]
    pub(super) fn steps(
        &self,
        p: &mut Painter,
        s: &mut State,
        r: Rect,
        (name, label): (&str, f32),
        names: &[&str],
        on: usize,
        open: Cr,
        t: impl Fn(u8) -> Cr,
    ) {
        let low = label == 0.0;
        if !low {
            p.text_in(r.x + S1, r.y + r.h * 0.5 + 3.5, label - S1, SMALL, name);
        }
        let r = Rect::new(r.x + label, r.y, r.w - label, r.h);
        let widest = names.iter().map(|n| p.text_width(kit::LABEL, n)).fold(TOUCH - S3, f32::max) + S3;
        if !low && widest * names.len() as f32 <= r.w {
            // Its places as one switch, no wider than its words need.
            let w = r.w.min(names.len() as f32 * widest.max(112.0));
            let r = Rect::new(r.x, r.y + 2.0, w, r.h - 4.0);
            return kit::tabs(p, s, r, names, (on, on as f32), |n| Target::Create(t(n as u8)));
        }
        let last = names.len() - 1;
        let by = |k: usize| t(k as u8);
        chip(p, s, Rect::new(r.x, r.y, TOUCH, r.h), "<", false, by(if on == 0 { last } else { on - 1 }));
        let b = Rect::new(r.x + TOUCH + S1, r.y, r.w - 2.0 * (TOUCH + S1), r.h);
        if low {
            // The name goes over its place, there being no room beside it.
            chip(p, s, b, "", false, open);
            kit::centred(p, Rect::new(b.x, b.y + 5.0, b.w, 14.0), TINY, name);
            kit::centred(
                p,
                Rect::new(b.x, b.y + 18.0, b.w, 22.0),
                Style { colour: kit::SUGAR, ..kit::LABEL },
                names[on],
            );
        } else {
            chip(p, s, b, names[on], true, open);
        }
        chip(p, s, Rect::new(r.x + r.w - TOUCH, r.y, TOUCH, r.h), ">", false, by(if on == last { 0 } else { on + 1 }));
    }

    /// Keeps an open list from scrolling past its last row, which ends at `end` when it is not scrolled.
    fn scrolled(&mut self, r: Rect, end: f32) {
        self.fx.scroll = self.fx.scroll.min((end - r.y - r.h + S2).max(0.0));
    }

    /// Every effect there is, shelf after shelf along the rows, each shelf's name over its first.
    fn picker(&mut self, p: &mut Painter, s: &mut State, r: Rect, open: &Insert) {
        const TILE: f32 = 104.0;
        const NAME: f32 = 20.0;
        // Each shelf on lines of its own, its name before them where there is room, else over them.
        let side = if r.w >= 700.0 { 92.0 } else { 0.0 };
        let cols = (((r.w - side) / TILE).floor() as usize).max(2);
        let w = ((r.w - side) / cols as f32).min(132.0);
        let mut y = r.y - self.fx.scroll;
        let mut shelf = |p: &mut Painter, s: &mut State, name: &str, tiles: &[(&str, bool, Fx)]| {
            let rows = tiles.len().div_ceil(cols);
            let whole = |y: f32, h: f32| y >= r.y - 0.5 && y + h <= r.y + r.h + 0.5;
            if side == 0.0 && !name.is_empty() {
                if whole(y, NAME) {
                    p.text(r.x + S1, y + 14.0, kit::CAPTION, name);
                }
                y += NAME;
            } else if whole(y, TOUCH) {
                p.text_in(r.x + S1, y + 28.0, side - S2, kit::LABEL, name);
            }
            // Half under the panel's head, a row waits until it is all in view.
            for (n, &(name, on, t)) in tiles.iter().enumerate() {
                let b =
                    Rect::new(r.x + side + (n % cols) as f32 * w, y + (n / cols) as f32 * TOUCH, w - S1, TOUCH - S1);
                if whole(b.y, b.h) {
                    chip(p, s, b, name, on, Cr::Fx(t));
                }
            }
            y += rows as f32 * TOUCH + S1;
        };
        let now = open.kind;
        let own = [("Back", false, Fx::Shut), ("Remove", false, Fx::Kind(0))];
        shelf(p, s, "", &own[..if open.is_empty() { 1 } else { 2 }]);
        let mut shelves: Vec<Group> = Vec::new();
        for g in EffectKind::ALL.iter().filter_map(EffectKind::group) {
            if !shelves.contains(&g) {
                shelves.push(g);
            }
        }
        // One slot for a whole kind of sound is what is reached for first, on a phone above all.
        shelves.sort_by_key(|g| *g != Group::Chain);
        for g in shelves {
            let kinds = EffectKind::ALL.iter().enumerate().filter(|x| x.1.group() == Some(g));
            let tiles: Vec<_> = kinds.map(|(k, x)| (x.name(), k as u8 + 1 == now, Fx::Kind(k as u8 + 1))).collect();
            shelf(p, s, g.name(), &tiles);
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let all = super::fxui_plug::shelf(false);
            let tiles: Vec<_> = all.iter().map(|(name, t)| (&**name, false, Fx::Plug(*t))).collect();
            shelf(p, s, "Plugins", &tiles);
        }
        let end = y + self.fx.scroll;
        self.scrolled(r, end);
    }

    /// Rows with an optional way to forget each, scrolled together.
    pub(super) fn list_rows(
        &mut self,
        p: &mut Painter,
        s: &mut State,
        r: Rect,
        rows: &[(String, bool, Fx, Option<Fx>)],
    ) {
        // Short names stand closer.
        let longest = rows.iter().map(|x| p.text_width(kit::LABEL, &x.0)).fold(0.0, f32::max);
        let cols = ((r.w / (longest + 40.0).clamp(120.0, 280.0)).floor() as usize).max(1);
        let w = r.w / cols as f32;
        let mut last = 0.0f32;
        for (n, (name, on, t, forget)) in rows.iter().enumerate() {
            let y = r.y + (n / cols) as f32 * (TOUCH + S1) - self.fx.scroll;
            last = y + TOUCH + S1 + self.fx.scroll;
            if y < r.y - 0.5 || y + TOUCH > r.y + r.h + 0.5 {
                continue;
            }
            let x = r.x + (n % cols) as f32 * w;
            let off = if forget.is_some() { TOUCH + S1 } else { 0.0 };
            chip(p, s, Rect::new(x, y, w - S1 - off, TOUCH), name, *on, Cr::Fx(*t));
            if let Some(f) = forget {
                let off = Rect::new(x + w - S1 - TOUCH, y, TOUCH, TOUCH);
                kit::icon_button(p, s, off, kit::Icon::Close, kit::Look::Quiet, Target::Create(Cr::Fx(*f)));
            }
        }
        self.scrolled(r, last);
    }

    fn preset_list(&mut self, p: &mut Painter, s: &mut State, r: Rect, kind: u8) {
        let on = self.open_fx().cloned().and_then(|x| self.on_preset(&x));
        let rows: Vec<_> = self
            .fx_presets(kind)
            .into_iter()
            .enumerate()
            .map(|(n, (name, mine))| (name, on == Some(n), Fx::Preset(n as u16), mine.map(|k| Fx::Forget(k as u16))))
            .collect();
        if rows.is_empty() {
            return kit::centred(p, r, SMALL, "No presets yet: turn the knobs, then Keep");
        }
        self.list_rows(p, s, r, &rows);
    }

    /// The places of stepped knob `id` to pick from.
    pub(super) fn place_list(&mut self, p: &mut Painter, s: &mut State, r: Rect, id: ParamId, names: Places) {
        let (Some(names), Some(knob), Some(at)) = (names, self.project.knob(id), self.project.learned(id)) else {
            self.fx.over = Over::None;
            return;
        };
        let on = (knob.value(at) - knob.desc.min).round() as usize;
        let row = |(k, x): (usize, &&str)| ((*x).to_owned(), k == on, Fx::Choose(id, k as u8), None);
        let rows: Vec<_> = names.iter().enumerate().map(row).collect();
        self.list_rows(p, s, r, &rows);
    }

    fn key_list(&mut self, p: &mut Painter, s: &mut State, r: Rect, i: usize, now: Option<Ear>) {
        let mut rows = vec![("Its own sound".to_owned(), now.is_none(), Fx::Key(None), None)];
        rows.extend(self.ears(i).into_iter().map(|(name, e)| (name, now == Some(e), Fx::Key(Some(e)), None)));
        self.list_rows(p, s, r, &rows);
    }

    /// The made spaces, the recordings of rooms the project plays through, and the browser's pick to be one more.
    fn room_list(&mut self, p: &mut Painter, s: &mut State, r: Rect, now: Option<u16>) {
        let mut rows = vec![("The spaces made here".to_owned(), now.is_none(), Fx::Room(None), None)];
        rows.extend(self.project.impulses.iter().zip(0u16..).map(|(f, n)| {
            let name = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            (name, now == Some(n), Fx::Room(Some(n)), None)
        }));
        let pick = self.picked.as_ref().map_or("A recording picked in the browser".into(), |x| format!("Take {}", x.0));
        rows.push((pick, false, Fx::RoomPicked, None));
        self.list_rows(p, s, r, &rows);
    }

    fn chain_list(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let rows: Vec<_> = self
            .kept()
            .iter()
            .enumerate()
            .filter(|x| x.1.of == CHAIN)
            .map(|(n, k)| {
                let fx: Vec<&str> = k.fx.iter().filter_map(|x| effect_kind(x.kind)).map(EffectKind::name).collect();
                (format!("{}: {}", k.name, fx.join(", ")), false, Fx::Chain(n as u16), Some(Fx::Forget(n as u16)))
            })
            .collect();
        if rows.is_empty() {
            return kit::centred(p, r, SMALL, "No chains kept yet: Keep chain on a strip keeps its effects");
        }
        self.list_rows(p, s, r, &rows);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::{Key, Mods, View};

    fn of(name: &str) -> u8 {
        EffectKind::ALL.iter().position(|k| k.name() == name).map_or(0, |k| k as u8 + 1)
    }

    /// The first slot of the drums opened on the effect called `name`, on a phone held across.
    fn open(name: &str) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::MIXER;
        s.create.project.strips[1].inserts[0] = Insert::new(of(name));
        s.create.insert = Some((1, 0));
        paint_at(&mut s, 890.0, 411.0);
        s
    }

    fn middle(s: &State, t: Cr) -> (f32, f32) {
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen"));
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    fn tap(s: &mut State, t: Cr) {
        let at = middle(s, t);
        s.create_press(t, at);
        s.create_release(t, at);
        paint_at(s, 890.0, 411.0);
    }

    fn slot(s: &State) -> &Insert {
        &s.create.project.strips[1].inserts[0]
    }

    fn knob(n: u8) -> ParamId {
        ParamId::new(1, Slot::Insert(0), n)
    }

    #[test]
    fn the_open_one_of_ten_tabs_always_shows_with_its_neighbours() {
        let widths = [60.0; 10];
        assert_eq!(first_shown(&widths, 9, 700.0), 0, "all fit");
        for open in 0..10 {
            let from = first_shown(&widths, open, 260.0);
            let shown = from..from + 4;
            assert!(shown.contains(&open) && shown.contains(&(open + 1).min(9)), "{open} from {from}");
            assert!(open == 0 || shown.contains(&(open - 1)), "{open} from {from}");
        }
        assert_eq!(first_shown(&widths, 5, 70.0), 5, "room for one alone");
    }

    #[test]
    fn every_effect_opens_with_every_knob_a_finger_wide_on_a_phone_and_a_desktop() {
        for kind in EffectKind::ALL {
            let spec = EffectSpec::new(kind.clone());
            for (w, h) in [(890.0, 411.0), (1920.0, 1080.0), (411.0, 890.0)] {
                let mut s = open(kind.name());
                paint_at(&mut s, w, h);
                let bands = spec.descs().iter().filter_map(|d| d.name.split_once(' ')?.0.parse::<u8>().ok()).max();
                let mut seen = vec![false; spec.descs().len()];
                for (b, page) in (0..bands.unwrap_or(1)).flat_map(|b| (0..4).map(move |k| (b, k))) {
                    (s.create.fx.band, s.create.fx.page) = (b, page);
                    paint_at(&mut s, w, h);
                    for x in &s.hits {
                        let (Target::Create(Cr::Turn(id)), Slot::Insert(0)) = (
                            x.target,
                            match x.target {
                                Target::Create(Cr::Turn(id)) => id.slot,
                                _ => Slot::Strip,
                            },
                        ) else {
                            continue;
                        };
                        let r = x.rect;
                        assert!(r.w >= TOUCH - 0.5 && r.h >= TOUCH - 0.5, "{kind:?} knob {} at {w}: {r:?}", id.index);
                        assert!(r.y + r.h <= h + 0.5 && r.x + r.w <= w + 0.5, "{kind:?} {} runs off: {r:?}", id.index);
                        if let Some(x) = seen.get_mut(usize::from(id.index)) {
                            *x = true;
                        }
                    }
                }
                let lost: Vec<&str> = (0..seen.len())
                    .filter(|&n| !seen[n] && spec.choices(n).is_none() && !drawn(kind).contains(&n))
                    .map(|n| spec.descs()[n].name)
                    .collect();
                assert!(lost.is_empty(), "{kind:?} at {w}x{h} shows no {lost:?}");
            }
        }
    }

    #[test]
    fn a_knob_is_dragged_finely_with_shift_wheeled_typed_and_put_back() {
        let mut s = open("Comp");
        let t = Cr::Turn(knob(0));
        let (x, y) = middle(&s, t);
        let start = slot(&s).knobs[0];
        let drag = |s: &mut State| {
            s.create_press(t, (x, y));
            s.create_drag(t, x, y + 44.0);
            s.create_release(t, (x, y + 44.0));
        };
        drag(&mut s);
        let far = start - slot(&s).knobs[0];
        assert!((far - 0.2).abs() < 1e-3, "44 of 220 points: {far}");
        s.create_reset(t);
        assert_eq!(slot(&s).knobs[0], start);
        s.wheel_mods.shift = true;
        drag(&mut s);
        let near = start - slot(&s).knobs[0];
        assert!((near - far * FINE).abs() < 1e-3, "{near}");
        s.wheel_mods.shift = false;
        s.create_reset(t);
        let steps = |s: &State| s.create.history_len();
        let before = steps(&s);
        for _ in 0..3 {
            assert!(s.create_wheel(x, y, 1.0));
        }
        assert!((slot(&s).knobs[0] - start - 3.0 * NOTCH).abs() < 1e-3);
        assert_eq!(steps(&s), before + 1, "one turn of the wheel is one step to undo");
        // Typed from its menu, in decibels.
        s.with_create(|c, s| c.knob_menu(s, t, knob(0)));
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Fx(Fx::Menu(Dm::Type)));
        for c in "-30".chars() {
            s.key(Key::Char(c), Mods::default());
        }
        s.key(Key::Enter, Mods::default());
        assert!((slot(&s).knobs[0] - 0.5).abs() < 1e-3, "-30 is halfway from -60 to 0");
        s.key(Key::Escape, Mods::default());
        assert!(s.create.fx.menu.is_none() && s.create.insert.is_some(), "Escape shuts the menu, then the panel");
        s.key(Key::Escape, Mods::default());
        assert!(s.create.insert.is_none());
    }

    #[test]
    fn a_frequency_turns_by_ratio_and_typed_numbers_are_read() {
        let mut s = open("Filter");
        let id = knob(1);
        s.create.dial_to(id, 0.5);
        let d = EffectSpec::new(EffectKind::Filter).descs()[1];
        let hz = d.from_unit(slot(&s).knobs[1]);
        assert!((hz - (d.min * d.max).sqrt()).abs() < 2.0, "halfway is the middle of the octaves: {hz}");
        assert!((s.create.dial_at(id).unwrap() - 0.5).abs() < 1e-3);
        for (text, want) in [("1.5k", 1500.0), (" 440 Hz", 440.0), ("-6,5 dB", -6.5), ("-inf", -120.0)] {
            assert_eq!(number(text), Some(want), "{text}");
        }
        assert_eq!(number("loud"), None);
    }

    #[test]
    fn presets_step_and_the_other_setting_is_swapped_in() {
        let mut s = open("Comp");
        let start = *slot(&s);
        tap(&mut s, Cr::Fx(Fx::Other));
        tap(&mut s, Cr::Fx(Fx::Step(1)));
        let first = *slot(&s);
        assert_ne!(first.knobs, start.knobs);
        assert_eq!(first.knobs, ready_made(of("Comp"), 0).unwrap().knobs);
        tap(&mut s, Cr::Fx(Fx::Other));
        assert_eq!(slot(&s).knobs, start.knobs);
        tap(&mut s, Cr::Fx(Fx::Other));
        assert_eq!(slot(&s).knobs, first.knobs);
        // A key makes it listen to another channel.
        tap(&mut s, Cr::Fx(Fx::Keys));
        tap(&mut s, Cr::Fx(Fx::Key(Some(Ear::Channel(0)))));
        assert_eq!(slot(&s).key, Some(Ear::Channel(0)));
    }

    #[test]
    fn what_is_kept_comes_back_as_it_was() {
        let mut a = Insert::new(of("Delay"));
        (a.knobs[2], a.mix, a.off) = (0.25, 0.5, true);
        let all = vec![
            Kept {
                of: "Delay".into(),
                name: "Dub".into(),
                fx: vec![a],
                plugins: vec![],
                rooms: vec!["/r/hall.wav".into()],
            },
            Kept {
                of: CHAIN.into(),
                name: "Chain 1".into(),
                fx: vec![Insert::new(0), a],
                plugins: vec![],
                rooms: vec![],
            },
        ];
        let back = kept_read(&kept_text(&all));
        assert_eq!(back.len(), 2);
        for (x, y) in all.iter().zip(&back) {
            assert_eq!((&x.of, &x.name, &x.fx, &x.rooms), (&y.of, &y.name, &y.fx, &y.rooms));
        }
        assert!(kept_read("not json").is_empty());
    }

    #[test]
    fn a_reverb_plays_through_a_picked_recording_and_a_kept_one_brings_its_room_to_another_project() {
        let mut s = open("Space");
        tap(&mut s, Cr::Fx(Fx::Rooms));
        tap(&mut s, Cr::Fx(Fx::RoomPicked));
        assert!(slot(&s).impulse.is_none(), "nothing is picked yet");
        s.create.picked = Some(("Church".into(), "/r/church.wav".into()));
        tap(&mut s, Cr::Fx(Fx::RoomPicked));
        assert_eq!((slot(&s).impulse, &s.create.project.impulses[..]), (Some(0), &["/r/church.wav".into()][..]));
        let one = *slot(&s);
        s.create.fx.kept = Some(Vec::new());
        s.with_create(|c, s| c.keep(s, CHAIN, vec![one]));
        // In a project whose first room is another, it still is the church.
        s.create.project.impulses = vec!["/r/hall.wav".into()];
        let back = s.create.brought(0).expect("kept");
        assert_eq!((back[0].impulse, s.create.project.impulses.len()), (Some(1), 2));
        // Back to the made ones, by the list; undone, the church again.
        s.create.project.strips[1].inserts[0].impulse = Some(1);
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Fx(Fx::Rooms));
        tap(&mut s, Cr::Fx(Fx::Room(None)));
        assert!(slot(&s).impulse.is_none());
        tap(&mut s, Cr::Undo);
        assert_eq!(slot(&s).impulse, Some(1));
        // Other effects have no such button.
        assert!(open("Delay").rect_of(Target::Create(Cr::Fx(Fx::Rooms))).is_none());
    }

    #[test]
    fn a_warps_two_curves_and_a_replays_steps_are_drawn_by_finger() {
        let t = Cr::Fx(Fx::Draw);
        let mut s = open("Warp");
        let r = s.rect_of(Target::Create(t)).expect("its curves are drawn over");
        let before = slot(&s).knobs;
        // Down the level's curve from end to end, wandering into the other's half.
        s.create_press(t, (r.x + 9.0, r.y + 9.0));
        s.create_drag(t, r.x + r.w - 9.0, r.y + r.h);
        s.create_release(t, (r.x + r.w - 9.0, r.y + r.h));
        let k = slot(&s).knobs;
        assert!(k[0] > 0.95 && k[8] == 0.0 && k[..9].windows(2).all(|w| w[1] <= w[0]), "{:?}", &k[..9]);
        assert_eq!(k[9..18], before[9..18], "the other curve stays");
        s.create_press(t, (r.x + 9.0, r.y + r.h * 0.6));
        s.create_release(t, (r.x + 9.0, r.y + r.h * 0.6));
        assert!(slot(&s).knobs[9] > 0.5 && slot(&s).knobs[10] == before[10], "a tap sets one point");
        let mut s = open("Replay");
        let r = s.rect_of(Target::Create(t)).expect("its steps are drawn over");
        let at = (r.x + r.w * 2.5 / 16.0, r.y + r.h * (1.0 - 5.2 / 16.0));
        s.create_press(t, at);
        s.create_release(t, at);
        assert_eq!(slot(&s).knobs[2], 5.0 / 16.0, "a whole five steps back");
    }

    #[test]
    fn a_gate_is_drawn_step_by_step_even_by_a_fast_finger() {
        let mut s = open("Steps");
        let t = Cr::Fx(Fx::Draw);
        let r = s.rect_of(Target::Create(t)).expect("its steps are drawn over");
        let at = |k: f32| r.x + r.w * (k + 0.5) / 16.0;
        s.create_press(t, (at(0.0), r.y + r.h));
        s.create_drag(t, at(8.0), r.y);
        s.create_release(t, (at(8.0), r.y));
        let k = &slot(&s).knobs;
        assert!(k[0] == 0.0 && (k[4] - 0.5).abs() < 0.02 && k[8] == 1.0, "a ramp: {:?}", &k[..16]);
        assert_eq!(k[9], Insert::new(of("Steps")).knobs[9]);
    }

    #[test]
    fn a_picture_dragged_turns_its_two_knobs() {
        let mut s = open("Filter");
        let t = Cr::Fx(Fx::Pad(1, 2));
        let (x, y) = middle(&s, t);
        let was = *slot(&s);
        s.create_press(t, (x, y));
        s.create_drag(t, x - 60.0, y - 60.0);
        s.create_release(t, (x - 60.0, y - 60.0));
        let now = slot(&s);
        assert!(now.knobs[1] < was.knobs[1] && now.knobs[2] > was.knobs[2], "left: lower; up: sharper");
        assert_eq!(now.knobs[3], was.knobs[3]);
    }
}
