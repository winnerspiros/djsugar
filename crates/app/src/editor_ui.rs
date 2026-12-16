//! The mapping editor window: the controller drawn as its mapping knows it, each control lighting as it is touched,
//! and beside it everything the picked control does on each layer, every option a dropdown, slider or switch.

use std::time::{Duration, Instant};

use djsugar_controllers::format::{Action, DjSugarMapping, Row};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use crate::editor::{self as ed, Arg as A, Control, FUNCS, Key, Kind, Wants as W};
use crate::layout;
use crate::state::{State, Target};
use crate::sugar::{fade, hit};
use crate::theme::{self, Line, Mark};

/// A tap in the editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ed {
    Close,
    Body,
    Save,
    SaveAs,
    Revert,
    Rename,
    Delete,
    Export,
    Import,
    Profiles,
    Layer(u8),
    Control(u16),
    /// Waits for a control to be moved, to add it or find it.
    LearnNew,
    /// Waits for the picked control to be moved again, to give it that message.
    Relearn,
    /// The picked control's message, gone from the mapping.
    Forget,
    /// Waits for another control, to trade all they do.
    Swap,
    /// One of the picked physical control's messages.
    Msg(u8),
    Guided,
    GuidedSkip,
    GuidedBack,
    /// A row card's field, by the row's place among the control's rows on the layer.
    Does(u8),
    Deck(u8),
    When(u8),
    Arg(u8),
    Hold(u8),
    Takeover(u8),
    Invert(u8),
    Low(u8),
    High(u8),
    Encoding(u8),
    Reverse(u8),
    Custom(u8),
    Remove(u8),
    AddRow,
    Light,
    ShiftMode,
    TouchLearn,
    Ticks,
    Rpm,
    JogMode(u8),
    Decks,
    Pick(u16),
    MenuClose,
    Scroll,
    Surface,
}

/// The editor's open menu.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Menu {
    Profiles,
    Groups(u8),
    Funcs(u8, u8),
    Deck(u8),
    When(u8),
    Beats(u8),
    Hold(u8),
    Takeover(u8),
    Encoding(u8),
    JogMode(u8),
    Ticks,
    Rpm,
    Decks,
    Shift,
}

/// What a control moved next is taken for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Listen {
    Off,
    New,
    Relearn(Key),
    Swap(Key),
    Touch(Key),
    Guided(usize),
}

/// What is being typed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Typing {
    Name,
    Line(usize),
}

pub struct Editor {
    port: String,
    /// The own mapping it is, None until first saved.
    id: Option<String>,
    mapping: DjSugarMapping,
    saved: DjSugarMapping,
    layer: usize,
    picked: Option<Key>,
    listen: Listen,
    /// Controls lit by what they sent, and when.
    lit: Vec<(Key, Instant)>,
    menu: Option<(Menu, f32, f32)>,
    scroll: f32,
    scroll_max: f32,
    pub typing: Option<Typing>,
    pub text: String,
    sure: bool,
    status: String,
    /// Where the guided steps had got to.
    guided: Option<usize>,
    /// The board drawn, and the mapping it was laid out from.
    board: (DjSugarMapping, layout::Board),
    /// What each control last sent: a level 0 to 1, and the clicks a wheel or encoder has turned.
    values: Vec<(Key, f32)>,
    spins: Vec<(Key, f32)>,
    /// Buttons held down now.
    held: Vec<Key>,
}

const BG: u32 = rgb(0x0b0b0d);
const BODY_TOP: u32 = rgb(0x26262b);
const BODY_BOTTOM: u32 = rgb(0x18181b);
const PLATE: u32 = rgb(0x111114);
const CAP: u32 = rgb(0x2e2e33);
const LIT: u32 = rgb(0xffd166);

impl Editor {
    pub fn new(port: String, id: Option<String>, mapping: DjSugarMapping) -> Self {
        Self {
            port,
            id,
            saved: mapping.clone(),
            mapping,
            layer: 0,
            picked: None,
            listen: Listen::Off,
            lit: Vec::new(),
            menu: None,
            scroll: 0.0,
            scroll_max: 0.0,
            typing: None,
            text: String::new(),
            sure: false,
            status: String::new(),
            guided: None,
            board: (DjSugarMapping::default(), layout::Board::default()),
            values: Vec::new(),
            spins: Vec::new(),
            held: Vec::new(),
        }
    }

    /// Lays the board out again once the mapping has changed.
    fn relayout(&mut self) {
        if self.board.0 != self.mapping || self.board.1.placed.is_empty() && !self.mapping.rows.is_empty() {
            self.board = (self.mapping.clone(), layout::board(&self.mapping));
        }
    }

    fn value(&self, key: Key) -> Option<f32> {
        self.values.iter().find(|v| v.0 == key).map(|v| v.1)
    }

    fn spin(&self, key: Key) -> f32 {
        self.spins.iter().find(|v| v.0 == key).map_or(0.0, |v| v.1)
    }

    /// The touch message of the wheel `key` on the board.
    fn touch_of(&self, key: Key) -> Option<Key> {
        let wheel = self.board.1.placed.iter().find(|p| p.key == key)?;
        self.board.1.placed.iter().find(|p| p.shape == layout::Shape::Hidden && p.deck == wheel.deck).map(|p| p.key)
    }

    /// Keeps what a message says: a level, a turn, a press.
    fn track(&mut self, key: Key, bytes: &[u8]) {
        let data = bytes.get(2).copied().unwrap_or(0);
        if key.is_note() {
            let down = bytes[0] & 0xF0 == 0x90 && data > 0;
            self.held.retain(|k| *k != key);
            if down {
                self.held.push(key);
            }
            return;
        }
        let level = if key.status & 0xF0 == 0xE0 {
            f32::from(u16::from(data) << 7 | u16::from(bytes.get(1).copied().unwrap_or(0))) / 16383.0
        } else {
            f32::from(data) / 127.0
        };
        match self.values.iter_mut().find(|v| v.0 == key) {
            Some(v) => v.1 = level,
            None => self.values.push((key, level)),
        }
        // Read as clicks too: 1 to 63 one way, 65 to 127 the other.
        let clicks = if data < 64 { f32::from(data) } else { f32::from(data) - 128.0 };
        match self.spins.iter_mut().find(|v| v.0 == key) {
            Some(v) => v.1 += clicks,
            None => self.spins.push((key, clicks)),
        }
    }

    pub fn port(&self) -> &str {
        &self.port
    }

    fn layer_name(&self) -> String {
        ed::layers(&self.mapping).get(self.layer).cloned().unwrap_or_default()
    }

    fn dirty(&self) -> bool {
        self.mapping != self.saved
    }

    /// Whether moving a control now only teaches it.
    pub fn listening(&self) -> bool {
        self.listen != Listen::Off
    }

    /// Messages heard from the controller: each lights its control, and one awaited is taken.
    pub fn heard(&mut self, bytes: &[u8]) {
        let Some(key) = Key::heard(bytes) else { return };
        let now = Instant::now();
        self.lit.retain(|(k, t)| *k != key && now.duration_since(*t) < Duration::from_millis(400));
        self.lit.push((key, now));
        self.track(key, bytes);
        // A press is taken, not its let-go; a knob's first move.
        if key.is_note() && bytes.get(2).copied().unwrap_or(0) == 0 {
            return;
        }
        let layer = self.layer_name();
        match self.listen {
            Listen::Off => {
                if self.mapping.rows.iter().any(|r| Key::of(&r.midi) == key) {
                    self.picked = Some(key);
                }
                return;
            }
            Listen::New => {
                self.picked = Some(key);
                self.status = if self.mapping.rows.iter().any(|r| Key::of(&r.midi) == key) {
                    format!("Found it: {}", key.describe())
                } else {
                    format!("New control: {}. Pick what it does.", key.describe())
                };
            }
            Listen::Relearn(old) if old != key => {
                for r in self.mapping.rows.iter_mut().filter(|r| Key::of(&r.midi) == old) {
                    r.midi = djsugar_controllers::format::Midi { lsb: r.midi.lsb, ..key.midi() };
                    if old.status & 0xF0 == 0x90 && r.midi.status & 0xF0 == 0x80 {
                        r.midi.status = key.status & 0x0F | 0x80;
                    }
                }
                for l in self.mapping.lights.iter_mut().filter(|l| Key::of(&l.midi) == old) {
                    l.midi = key.midi();
                }
                self.picked = Some(key);
                self.status = format!("Now on {}", key.describe());
            }
            Listen::Relearn(_) => {}
            Listen::Swap(a) if a != key => {
                ed::swap(&mut self.mapping, a, key);
                self.picked = Some(key);
                self.status = format!("Swapped with {}", key.describe());
            }
            Listen::Swap(_) => {}
            Listen::Touch(jog) => {
                let (ticks, rpm) = ed::touch_of(&self.mapping, jog).map_or((128.0, 100.0 / 3.0), |t| (t.1, t.2));
                let deck = self.deck_of(jog);
                ed::set_touch(&mut self.mapping, jog, key, deck, ticks, rpm);
                self.status = format!("The wheel's touch is {}", key.describe());
            }
            Listen::Guided(n) => {
                let steps = ed::guided(self.decks());
                let Some(&(fun, deck, arg)) = steps.get(n) else { return };
                if FUNCS[fun].wants == W::Touch {
                    let jog = self
                        .mapping
                        .rows
                        .iter()
                        .find(|r| ed::does(r).is_some_and(|d| FUNCS[d.func].wants == W::Jog && d.deck == deck));
                    if let Some(jog) = jog.map(|r| Key::of(&r.midi)) {
                        ed::set_touch(&mut self.mapping, jog, key, deck, 128.0, 100.0 / 3.0);
                    }
                } else {
                    ed::assign(&mut self.mapping, key, &layer, fun, deck, arg);
                }
                self.picked = Some(key);
                self.guide(n + 1);
                return;
            }
        }
        self.listen = Listen::Off;
    }

    fn decks(&self) -> u8 {
        self.mapping.decks.unwrap_or(2)
    }

    fn guide(&mut self, n: usize) {
        let steps = ed::guided(self.decks());
        if n >= steps.len() {
            self.listen = Listen::Off;
            self.guided = None;
            self.status = "Every control is learned. Save to keep it.".into();
            return;
        }
        self.guided = Some(n);
        self.listen = Listen::Guided(n);
        let (fun, deck, arg) = steps[n];
        let verb = match FUNCS[fun].wants {
            W::Level => "Move",
            W::Jog | W::Step => "Turn",
            W::Touch => "Touch",
            _ => "Press",
        };
        self.status = format!("{} of {}: {verb} {}", n + 1, steps.len(), ed::title(fun, deck, arg));
    }

    fn deck_of(&self, key: Key) -> u8 {
        self.mapping.rows.iter().filter(|r| Key::of(&r.midi) == key).find_map(ed::does).map_or(1, |d| d.deck.max(1))
    }

    /// The picked control's rows on the open layer.
    fn rows(&self) -> Vec<usize> {
        self.picked.map(|k| ed::rows_of(&self.mapping, k, &self.layer_name())).unwrap_or_default()
    }

    fn row_mut(&mut self, n: u8) -> Option<&mut Row> {
        let i = *self.rows().get(usize::from(n))?;
        self.mapping.rows.get_mut(i)
    }

    /// A slider moved to `v`, 0 to 1.
    pub fn slide(&mut self, e: Ed, v: f32) {
        let v = f64::from(v.clamp(0.0, 1.0));
        let n = match e {
            Ed::Low(n) | Ed::High(n) | Ed::Arg(n) => n,
            _ => return,
        };
        let Some(i) = self.rows().get(usize::from(n)).copied() else { return };
        let row = &mut self.mapping.rows[i];
        match e {
            Ed::Low(_) | Ed::High(_) => {
                let (mut a, mut b) = row.range.unwrap_or((0.0, 1.0));
                let flipped = a > b;
                let (lo, hi) = if flipped { (&mut b, &mut a) } else { (&mut a, &mut b) };
                if matches!(e, Ed::Low(_)) {
                    *lo = v.min(*hi - 0.01);
                } else {
                    *hi = v.max(*lo + 0.01);
                }
                row.range = if (a, b) == (0.0, 1.0) { None } else { Some((a, b)) };
            }
            _ => {
                let Some(d) = ed::does(row) else { return };
                let n = match FUNCS[d.func].arg {
                    A::Cue => (1.0 + v * 15.0).round(),
                    A::Amount => (1.0 + v * 99.0).round() * sign(d.n),
                    _ => return,
                };
                let (when, layer, steps) = (row.when, row.layer.clone(), row.steps);
                row.action = ed::action(d.func, d.deck, n);
                row.when = when;
                row.layer = layer;
                row.steps = steps;
            }
        }
    }

    /// A tap; `at` is where, for a menu to open there. `desk` saves, imports and exports.
    pub fn tap(&mut self, e: Ed, at: (f32, f32), s: &mut EditorHost) {
        if !matches!(e, Ed::Pick(_) | Ed::MenuClose) {
            self.menu = None;
        }
        if e != Ed::Delete {
            self.sure = false;
        }
        if self.typing.is_some() && !matches!(e, Ed::Body) {
            self.end_typing(true);
        }
        let open = |m: Menu| Some((m, at.0, at.1));
        match e {
            Ed::Close | Ed::Body | Ed::Surface | Ed::Scroll => {}
            Ed::MenuClose => self.menu = None,
            Ed::Save => self.save(s, false),
            Ed::SaveAs => self.save(s, true),
            Ed::Revert => {
                self.mapping = self.saved.clone();
                self.status = "Back as last saved".into();
            }
            Ed::Rename => {
                self.typing = Some(Typing::Name);
                self.text.clone_from(&self.mapping.name);
            }
            Ed::Delete => match self.id.clone() {
                Some(id) if self.sure => {
                    s.status = s.desk.delete(&id).err();
                    self.status = format!("Deleted {}", self.mapping.name);
                    self.id = None;
                    self.saved = DjSugarMapping::default();
                    self.sure = false;
                }
                Some(_) => {
                    self.sure = true;
                    self.status = "Tap Delete again to delete it".into();
                }
                None => self.status = "It isn't saved yet".into(),
            },
            Ed::Export => {
                self.save(s, false);
                if let Some(id) = &self.id {
                    s.export = Some(id.clone());
                }
            }
            Ed::Import => s.import = true,
            Ed::Profiles => self.menu = open(Menu::Profiles),
            Ed::Layer(n) => self.layer = usize::from(n),
            Ed::Control(n) => {
                let tapped = self.board.1.placed.get(usize::from(n)).map(|c| c.key);
                if let (Listen::Swap(a), Some(b)) = (self.listen, tapped)
                    && a != b
                {
                    ed::swap(&mut self.mapping, a, b);
                    self.listen = Listen::Off;
                    self.status = format!("Swapped with {}", b.describe());
                }
                self.picked = tapped;
                self.scroll = 0.0;
            }
            Ed::LearnNew => {
                self.listen = if self.listen == Listen::New { Listen::Off } else { Listen::New };
                self.status = "Move or press a control on the controller".into();
            }
            Ed::Relearn => {
                if let Some(k) = self.picked {
                    self.listen = Listen::Relearn(k);
                    self.status = "Move or press the control this should be".into();
                }
            }
            Ed::Msg(n) => {
                if let Some(k) = self.picked
                    && let Some(pl) = self.board.1.placed.iter().find(|p| p.key == k || p.also.contains(&k))
                {
                    self.picked =
                        std::iter::once(pl.key).chain(pl.also.iter().copied()).nth(usize::from(n)).or(Some(k));
                }
            }
            Ed::Swap => {
                if let Some(k) = self.picked {
                    self.listen = Listen::Swap(k);
                    self.status = "Move the control to swap with, or tap it in the drawing".into();
                }
            }
            Ed::Forget => {
                if let Some(k) = self.picked.take() {
                    self.mapping.rows.retain(|r| Key::of(&r.midi) != k);
                    self.mapping.lights.retain(|l| Key::of(&l.midi) != k);
                    self.status = format!("{} does nothing now", k.describe());
                }
            }
            Ed::Guided => {
                if self.guided.is_some() {
                    self.guided = None;
                    self.listen = Listen::Off;
                    self.status.clear();
                } else {
                    self.guide(0);
                }
            }
            Ed::GuidedSkip => {
                if let Some(n) = self.guided {
                    self.guide(n + 1);
                }
            }
            Ed::GuidedBack => {
                if let Some(n) = self.guided {
                    self.guide(n.saturating_sub(1));
                }
            }
            Ed::Does(n) => self.menu = open(Menu::Groups(n)),
            Ed::Deck(n) => self.menu = open(Menu::Deck(n)),
            Ed::When(n) => self.menu = open(Menu::When(n)),
            Ed::Arg(n) => {
                let beats = self.rows().get(usize::from(n)).and_then(|&i| ed::does(&self.mapping.rows[i]));
                if beats.is_some_and(|d| FUNCS[d.func].arg == A::Beats) {
                    self.menu = open(Menu::Beats(n));
                }
            }
            Ed::Hold(n) => self.menu = open(Menu::Hold(n)),
            Ed::Takeover(n) => self.menu = open(Menu::Takeover(n)),
            Ed::Encoding(n) => self.menu = open(Menu::Encoding(n)),
            Ed::JogMode(n) => self.menu = open(Menu::JogMode(n)),
            Ed::Ticks => self.menu = open(Menu::Ticks),
            Ed::Rpm => self.menu = open(Menu::Rpm),
            Ed::Decks => self.menu = open(Menu::Decks),
            Ed::ShiftMode => self.menu = open(Menu::Shift),
            Ed::Invert(n) => {
                if let Some(r) = self.row_mut(n) {
                    let (a, b) = r.range.unwrap_or((0.0, 1.0));
                    r.range = if (b, a) == (0.0, 1.0) { None } else { Some((b, a)) };
                }
            }
            Ed::Reverse(n) => {
                if let Some(r) = self.row_mut(n)
                    && let Some(d) = ed::does(r)
                {
                    let keep = (r.when, r.layer.clone(), r.steps);
                    let n = if d.n.is_nan() || d.n == 0.0 { -ed::default_n(d.func) } else { -d.n };
                    r.action = ed::action(d.func, d.deck, n);
                    (r.when, r.layer, r.steps) = keep;
                }
            }
            Ed::Low(_) | Ed::High(_) => {}
            Ed::Custom(n) => {
                if let Some(&i) = self.rows().get(usize::from(n)) {
                    self.text = match &self.mapping.rows[i].action {
                        Action::Script(l) => l.clone(),
                        Action::Bind { control, .. } => format!("set '{control}' 1"),
                        _ => String::new(),
                    };
                    self.typing = Some(Typing::Line(i));
                }
            }
            Ed::Remove(n) => {
                if let Some(&i) = self.rows().get(usize::from(n)) {
                    self.mapping.rows.remove(i);
                }
            }
            Ed::AddRow => {
                if let Some(k) = self.picked {
                    let mut r = Row::script(k.midi(), "deck 1 play_pause");
                    r.layer = self.layer_name();
                    self.mapping.rows.push(r);
                    let n = self.rows().len().saturating_sub(1) as u8;
                    self.menu = open(Menu::Groups(n));
                }
            }
            Ed::Light => {
                if let Some(k) = self.picked {
                    let on = !ed::light_on(&self.mapping, k);
                    ed::set_light(&mut self.mapping, k, on);
                }
            }
            Ed::TouchLearn => {
                if let Some(k) = self.picked {
                    self.listen = Listen::Touch(k);
                    self.status = "Touch the top of the wheel".into();
                }
            }
            Ed::Pick(n) => self.pick(n, at, s),
        }
    }

    fn save(&mut self, s: &mut EditorHost, copy: bool) {
        if self.mapping.name.trim().is_empty() {
            self.mapping.name = format!("My {}", self.port);
        }
        if copy {
            let taken: Vec<String> = s.desk.own().into_iter().map(|m| m.name).collect();
            self.mapping.name = djsugar_controllers::own::copy_name(&self.mapping.name, &taken);
        }
        let id = if copy { None } else { self.id.as_deref() };
        match s.desk.keep(&self.port, id, self.mapping.clone()) {
            Ok(id) => {
                self.id = Some(id);
                self.saved = self.mapping.clone();
                self.status = format!("Saved as {}; {} plays it now", self.mapping.name, self.port);
            }
            Err(why) => self.status = format!("Could not save: {why}"),
        }
    }

    fn end_typing(&mut self, keep: bool) {
        let Some(t) = self.typing.take() else { return };
        let text = std::mem::take(&mut self.text);
        if !keep {
            return;
        }
        match t {
            Typing::Name if !text.trim().is_empty() => self.mapping.name = text.trim().to_owned(),
            Typing::Line(i) if i < self.mapping.rows.len() => {
                let t = text.trim();
                self.mapping.rows[i].action = match t.strip_prefix("bind ") {
                    Some(c) => Action::Bind { control: c.trim().to_owned(), options: Vec::new() },
                    None if t.is_empty() => Action::Nothing,
                    None => Action::Script(t.to_owned()),
                };
            }
            _ => {}
        }
    }

    /// Enter or Escape while typing.
    pub fn typed_end(&mut self, keep: bool) {
        self.end_typing(keep);
    }

    fn pick(&mut self, n: u16, at: (f32, f32), s: &mut EditorHost) {
        let Some((m, ..)) = self.menu.take() else { return };
        let v = n;
        let rows = self.rows();
        let row = |r: u8| rows.get(usize::from(r)).copied();
        let keep = |r: &Row| (r.when, r.layer.clone(), r.steps, r.takeover.clone(), r.range);
        match m {
            Menu::Profiles => {
                let own = s.desk.own();
                match own.get(usize::from(v)) {
                    Some(o) => {
                        *self = Editor::new(self.port.clone(), Some(o.id.clone()), o.mapping.clone());
                        self.status = format!("Editing {}", o.name);
                    }
                    None if usize::from(v) == own.len() => {
                        let mut m = DjSugarMapping::new(&format!("My {}", self.port));
                        m.controller.ports = vec![self.port.clone()];
                        *self = Editor::new(self.port.clone(), None, m);
                        self.status = "An empty mapping: learn its controls, or let Guided set-up ask for each".into();
                    }
                    None => {
                        *self = Editor::new(self.port.clone(), None, s.desk.editable(&self.port));
                        self.status = "A copy of what it plays now".into();
                    }
                }
            }
            Menu::Groups(r) => {
                let groups = groups();
                match groups.get(usize::from(v)) {
                    Some(_) => self.menu = Some((Menu::Funcs(r, v as u8), at.0, at.1)),
                    None if usize::from(v) == groups.len() => self.tap(Ed::Custom(r), at, s),
                    None => {
                        if let Some(i) = row(r) {
                            self.mapping.rows[i].action = Action::Nothing;
                        }
                    }
                }
            }
            Menu::Funcs(r, g) => {
                let Some(group) = groups().get(usize::from(g)).copied() else { return };
                let Some(fun) =
                    FUNCS.iter().enumerate().filter(|(_, f)| f.group == group).nth(usize::from(v)).map(|x| x.0)
                else {
                    return;
                };
                let (Some(i), Some(key)) = (row(r), self.picked) else { return };
                let deck = ed::does(&self.mapping.rows[i]).map_or_else(|| self.deck_of(key), |d| d.deck.max(1));
                let layer = self.layer_name();
                if rows.len() <= 1 || matches!(FUNCS[fun].wants, W::Shift) {
                    ed::assign(&mut self.mapping, key, &layer, fun, deck, ed::default_n(fun));
                } else {
                    let r = &mut self.mapping.rows[i];
                    r.action = ed::action(fun, deck, ed::default_n(fun));
                    r.steps = !key.is_note() && matches!(FUNCS[fun].wants, W::Jog | W::Step);
                }
            }
            Menu::Deck(r) => {
                if let Some(i) = row(r)
                    && let Some(d) = ed::does(&self.mapping.rows[i])
                {
                    let k = keep(&self.mapping.rows[i]);
                    let r = &mut self.mapping.rows[i];
                    r.action = ed::action(d.func, v as u8 + 1, d.n);
                    (r.when, r.layer, r.steps, r.takeover, r.range) = k;
                }
            }
            Menu::When(r) => {
                if let Some(i) = row(r) {
                    self.mapping.rows[i].when = ed::WHENS[usize::from(v).min(4)].0;
                }
            }
            Menu::Beats(r) => {
                if let Some(i) = row(r)
                    && let Some(d) = ed::does(&self.mapping.rows[i])
                {
                    let b = ed::BEATS[usize::from(v).min(ed::BEATS.len() - 1)] * sign(d.n);
                    let k = keep(&self.mapping.rows[i]);
                    let r = &mut self.mapping.rows[i];
                    r.action = ed::action(d.func, d.deck, b);
                    (r.when, r.layer, r.steps, r.takeover, r.range) = k;
                }
            }
            Menu::Hold(r) => {
                if let Some(i) = row(r) {
                    let row = &mut self.mapping.rows[i];
                    ed::set_option(row, "button", v == 0);
                    ed::set_option(row, "switch", v == 1);
                }
            }
            Menu::Takeover(r) => {
                if let Some(i) = row(r) {
                    self.mapping.rows[i].takeover = (v == 1).then(|| "jump".to_owned());
                }
            }
            Menu::Encoding(r) => {
                if let Some(i) = row(r) {
                    let row = &mut self.mapping.rows[i];
                    row.steps = v == 0;
                    ed::set_option(row, "selectknob", v == 0);
                }
            }
            Menu::JogMode(r) => {
                let (Some(i), Some(key)) = (row(r), self.picked) else { return };
                let label = ["Jog wheel: vinyl", "Jog wheel: nudge", "Track position"][usize::from(v).min(2)];
                let fun = ed::func(label).unwrap_or(0);
                let d = ed::does(&self.mapping.rows[i]);
                let deck = d.map_or(1, |d| d.deck.max(1));
                let n = d.map(|d| d.n).filter(|n| n.is_finite() && *n != 0.0).unwrap_or(25.0);
                let layer = self.layer_name();
                ed::assign(&mut self.mapping, key, &layer, fun, deck, n);
            }
            Menu::Ticks | Menu::Rpm => {
                let Some(jog) = self.picked else { return };
                let Some((i, ticks, rpm)) = ed::touch_of(&self.mapping, jog).or_else(|| self.touch_for(jog)) else {
                    self.status = "Learn the wheel's touch first".into();
                    return;
                };
                let touch = Key::of(&self.mapping.rows[i].midi);
                let (ticks, rpm) = match m {
                    Menu::Ticks => (ed::TICKS[usize::from(v).min(ed::TICKS.len() - 1)], rpm),
                    _ => (ticks, if v == 0 { 100.0 / 3.0 } else { 45.0 }),
                };
                let deck = self.deck_of(jog);
                ed::set_touch(&mut self.mapping, jog, touch, deck, ticks, rpm);
            }
            Menu::Decks => self.mapping.decks = Some(if v == 0 { 2 } else { 4 }),
            Menu::Shift => {
                if let Some(k) = self.picked {
                    let layer = self.layer_name();
                    ed::set_shift_latched(&mut self.mapping, k, &layer, v == 1);
                }
            }
        }
    }

    /// The touch row for a jog found by its deck, when its touch is a key of its own.
    fn touch_for(&self, jog: Key) -> Option<(usize, f64, f64)> {
        let deck = self.deck_of(jog);
        let touch = ed::func("Wheel touch")?;
        let i =
            self.mapping.rows.iter().position(|r| ed::does(r).is_some_and(|d| d.func == touch && d.deck == deck))?;
        ed::touch_of(&self.mapping, Key::of(&self.mapping.rows[i].midi))
    }

    /// Whether `e` is a slider: a range end, or a hot cue's number or a wheel's sensitivity.
    pub fn is_slider(&self, e: Ed) -> bool {
        match e {
            Ed::Low(_) | Ed::High(_) => true,
            Ed::Arg(n) => self
                .rows()
                .get(usize::from(n))
                .and_then(|&i| ed::does(&self.mapping.rows[i]))
                .is_some_and(|d| matches!(FUNCS[d.func].arg, A::Cue | A::Amount)),
            _ => false,
        }
    }

    pub fn scroll_by(&mut self, dy: f32) {
        self.scroll = (self.scroll + dy).clamp(0.0, self.scroll_max);
    }
}

fn sign(n: f64) -> f64 {
    if n < 0.0 { -1.0 } else { 1.0 }
}

fn groups() -> Vec<&'static str> {
    let mut g: Vec<&str> = Vec::new();
    for f in FUNCS {
        if !g.contains(&f.group) {
            g.push(f.group);
        }
    }
    g
}

/// What the editor asks of the app: its controllers, and files to be chosen.
pub struct EditorHost<'a> {
    pub desk: &'a crate::controllers::Desk,
    pub status: Option<String>,
    pub import: bool,
    pub export: Option<String>,
}

fn t(e: Ed) -> Target {
    Target::Ed(e)
}

fn button(p: &mut Painter, s: &mut State, b: Rect, label: &str, e: Ed, on: bool) {
    let down = s.pressed(t(e));
    let fill = if on {
        theme::ACCENT
    } else if down {
        theme::PRESSED
    } else {
        theme::CONTROL
    };
    p.outlined(b.x, b.y, b.w, b.h, 7.0, fill, 1.0, if on { theme::ACCENT } else { theme::BORDER });
    theme::centred(p, b, Style::new(12.5, Weight::Semibold, theme::TEXT), label);
    hit(s, b, t(e));
}

fn dropdown(p: &mut Painter, s: &mut State, b: Rect, text: &str, e: Ed) {
    let fill = if s.pressed(t(e)) { theme::PRESSED } else { theme::CONTROL };
    p.outlined(b.x, b.y, b.w, b.h, 7.0, fill, 1.0, theme::BORDER);
    p.text_in(b.x + 10.0, b.y + b.h / 2.0 + 4.5, b.w - 32.0, Style::new(12.5, Weight::Regular, theme::TEXT), text);
    let (cx, cy) = (b.x + b.w - 14.0, b.y + b.h / 2.0);
    p.line((cx - 4.0, cy - 2.0), (cx, cy + 2.0), 1.4, theme::DIM);
    p.line((cx, cy + 2.0), (cx + 4.0, cy - 2.0), 1.4, theme::DIM);
    hit(s, b, t(e));
}

fn switch(p: &mut Painter, s: &mut State, b: Rect, on: bool, e: Ed) {
    let (w, h) = (40.0, 22.0);
    let x = b.x + b.w - w;
    let y = b.y + (b.h - h) / 2.0;
    p.rect(x, y, w, h, h / 2.0, if on { theme::ACCENT } else { theme::BORDER });
    let k = if on { x + w - h + 2.0 } else { x + 2.0 };
    p.rect(k, y + 2.0, h - 4.0, h - 4.0, (h - 4.0) / 2.0, theme::TEXT);
    hit(s, b, t(e));
}

/// A slider, 0 to 1, with its value written at its right.
fn slider(p: &mut Painter, s: &mut State, b: Rect, v: f32, shown: &str, e: Ed) {
    let tw = 52.0;
    let track = Rect::new(b.x, b.y, b.w - tw - 8.0, b.h);
    let cy = b.y + b.h / 2.0;
    p.rect(track.x, cy - 2.0, track.w, 4.0, 2.0, theme::BORDER);
    p.rect(track.x, cy - 2.0, track.w * v.clamp(0.0, 1.0), 4.0, 2.0, theme::ACCENT);
    let kx = track.x + track.w * v.clamp(0.0, 1.0);
    p.glow(kx - 8.0, cy - 8.0, 16.0, 16.0, 8.0, 6.0, fade(theme::ACCENT, 0x60));
    p.disc(kx, cy, 8.0, theme::TEXT, rgb(0xd0d0d6));
    let st = Style::new(12.0, Weight::Semibold, theme::TEXT);
    let w = p.text_width(st, shown);
    p.text(b.x + b.w - w, cy + 4.5, st, shown);
    hit(s, track, t(e));
}

/// A setting's line in a row card: its label left, its control right; the height taken.
fn field(p: &mut Painter, r: Rect, label: &str) -> Rect {
    p.text_in(r.x, r.y + 21.0, r.w * 0.38, Style::new(12.0, Weight::Regular, theme::DIM), label);
    Rect::new(r.x + r.w * 0.4, r.y + 4.0, r.w * 0.6, 26.0)
}

/// The editor, over everything.
pub fn draw(p: &mut Painter, s: &mut State, w: f32, h: f32) {
    let Some(e) = s.editor.take() else { return };
    let mut e = e;
    e.relayout();
    p.layer();
    p.rect(0.0, 0.0, w, h, 0.0, BG);
    hit(s, Rect::new(0.0, 0.0, w, h), t(Ed::Body));
    // Tall screens stack the drawing over its settings.
    let narrow = w < 820.0 || h > w * 1.3;
    let top = top_bar(p, s, &mut e, w, narrow);
    let tools = tool_bar(p, s, &mut e, Rect::new(16.0, top, w - 32.0, 40.0));
    let body_y = top + tools + 8.0;
    let (surface, inspector) = if narrow {
        let sh = ((h - body_y) * 0.5).max(220.0);
        (Rect::new(12.0, body_y, w - 24.0, sh), Rect::new(12.0, body_y + sh + 10.0, w - 24.0, h - body_y - sh - 22.0))
    } else {
        let iw = (w * 0.32).clamp(320.0, 420.0);
        (
            Rect::new(16.0, body_y, w - iw - 44.0, h - body_y - 16.0),
            Rect::new(w - iw - 16.0, body_y, iw, h - body_y - 16.0),
        )
    };
    controller(p, s, &e, surface);
    inspect(p, s, &mut e, inspector);
    menus(p, s, &mut e, w, h);
    s.editor = Some(e);
}

fn top_bar(p: &mut Painter, s: &mut State, e: &mut Editor, w: f32, narrow: bool) -> f32 {
    let title = Style::new(if narrow { 16.0 } else { 20.0 }, Weight::Bold, theme::TEXT);
    p.text(16.0, 34.0, title, "Mapping editor");
    let tw = p.text_width(title, "Mapping editor");
    p.text_in(
        24.0 + tw,
        34.0,
        (w * 0.3).max(80.0),
        Style::new(12.0, Weight::Regular, theme::DIM),
        &format!("{}{}", e.port, if e.dirty() { "  ·  unsaved" } else { "" }),
    );
    let close = Rect::new(w - 44.0, 12.0, 30.0, 30.0);
    p.rect(
        close.x,
        close.y,
        close.w,
        close.h,
        15.0,
        if s.pressed(t(Ed::Close)) { theme::PRESSED } else { theme::CONTROL },
    );
    let (cx, cy) = (close.x + 15.0, close.y + 15.0);
    p.line((cx - 5.0, cy - 5.0), (cx + 5.0, cy + 5.0), 1.6, theme::DIM);
    p.line((cx + 5.0, cy - 5.0), (cx - 5.0, cy + 5.0), 1.6, theme::DIM);
    hit(s, close, t(Ed::Close));
    // The profile: which own mapping this is, and what can be done with it.
    let y = if narrow { 50.0 } else { 54.0 };
    let name = match &e.typing {
        Some(Typing::Name) => format!("{}|", e.text),
        _ => e.mapping.name.clone(),
    };
    let pw = if narrow { w - 32.0 } else { 280.0 };
    dropdown(p, s, Rect::new(16.0, y, pw, 32.0), &name, Ed::Profiles);
    let mut x = if narrow { 16.0 } else { 16.0 + pw + 10.0 };
    let mut by = if narrow { y + 40.0 } else { y };
    let acts: [(&str, Ed, bool); 7] = [
        ("Rename", Ed::Rename, e.typing == Some(Typing::Name)),
        ("Save", Ed::Save, e.dirty()),
        ("Save as copy", Ed::SaveAs, false),
        ("Revert", Ed::Revert, false),
        ("Import", Ed::Import, false),
        ("Export", Ed::Export, false),
        (if e.sure { "Delete?" } else { "Delete" }, Ed::Delete, e.sure),
    ];
    for (label, act, on) in acts {
        let bw = p.text_width(Style::new(12.5, Weight::Semibold, theme::TEXT), label) + 24.0;
        if x + bw > w - 16.0 {
            x = 16.0;
            by += 38.0;
        }
        button(p, s, Rect::new(x, by, bw, 32.0), label, act, on);
        x += bw + 6.0;
    }
    by + 44.0
}

fn tool_bar(p: &mut Painter, s: &mut State, e: &mut Editor, r: Rect) -> f32 {
    let mut x = r.x;
    let st = Style::new(12.5, Weight::Semibold, theme::TEXT);
    // The layers, one segment each.
    for (n, l) in ed::layers(&e.mapping).iter().enumerate() {
        let label = if l.is_empty() { "Normal".to_owned() } else { titled(l) };
        let bw = p.text_width(st, &label) + 26.0;
        button(p, s, Rect::new(x, r.y, bw, 32.0), &label, Ed::Layer(n as u8), n == e.layer);
        x += bw + 4.0;
    }
    x += 12.0;
    let learning = e.listen == Listen::New;
    for (label, act, on) in [
        ("+ Learn a control", Ed::LearnNew, learning),
        (if e.guided.is_some() { "Stop guided set-up" } else { "Guided set-up" }, Ed::Guided, e.guided.is_some()),
    ] {
        let bw = p.text_width(st, label) + 26.0;
        if x + bw > r.x + r.w {
            break;
        }
        button(p, s, Rect::new(x, r.y, bw, 32.0), label, act, on);
        x += bw + 6.0;
    }
    let decks = format!("{} decks", e.decks());
    if x + 110.0 <= r.x + r.w {
        dropdown(p, s, Rect::new(x, r.y, 104.0, 32.0), &decks, Ed::Decks);
        x += 114.0;
    }
    let mut h = 40.0;
    if !e.status.is_empty() {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let pulse = if e.listening() { ((secs.as_millis() % 100_000) as f32 / 250.0).sin() * 0.5 + 0.5 } else { 1.0 };
        let ink = if e.listening() { fade(theme::ACCENT, 0x80 + (pulse * 127.0) as u32) } else { theme::DIM };
        let room = r.x + r.w - x;
        let (sx, sy) = if room > 220.0 { (x, r.y + 21.0) } else { (r.x, r.y + 58.0) };
        if room <= 220.0 {
            h += 28.0;
        }
        p.text_in(sx, sy, r.x + r.w - sx - 150.0, Style::new(12.5, Weight::Semibold, ink), &e.status);
        if e.guided.is_some() {
            let b = Rect::new(r.x + r.w - 140.0, sy - 21.0, 66.0, 30.0);
            button(p, s, b, "Back", Ed::GuidedBack, false);
            button(p, s, Rect::new(b.x + 72.0, b.y, 66.0, 30.0), "Skip", Ed::GuidedSkip, false);
        }
    }
    h
}

fn titled(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// What a control does on the open layer, short, for under it.
fn short(m: &DjSugarMapping, key: Key, layer: &str) -> String {
    let rows = ed::rows_of(m, key, layer);
    let Some(&i) = rows.first() else { return String::new() };
    match ed::does(&m.rows[i]) {
        Some(d) => {
            let f = &FUNCS[d.func];
            match f.arg {
                A::Cue => format!("Cue {:.0}", d.n),
                A::Beats if f.label == "Loop" => format!("Loop {}", ed::beats_label(d.n.abs())),
                _ => f.label.replace("Jog wheel: ", "").replace(" / pause", "").to_owned(),
            }
        }
        None if !m.rows[i].name.is_empty() => titled(&m.rows[i].name.to_lowercase()),
        None => "Script".into(),
    }
}

/// The controller as its board lays it out, every control moving as the hardware does.
fn controller(p: &mut Painter, s: &mut State, e: &Editor, r: Rect) {
    p.glow(r.x, r.y + 10.0, r.w, r.h, 18.0, 30.0, fade(rgb(0x000000), 0xc0));
    p.film(r.x, r.y, r.w, r.h, 18.0, BODY_TOP, BODY_BOTTOM, rgb(0x3a3a40));
    hit(s, r, t(Ed::Surface));
    let board = &e.board.1;
    if board.placed.is_empty() {
        let st = Style::new(15.0, Weight::Semibold, theme::DIM);
        theme::centred(p, Rect::new(r.x, r.y + r.h * 0.5 - 30.0, r.w, 24.0), st, "Nothing mapped yet");
        let small = Style::new(12.5, Weight::Regular, theme::FAINT);
        let hint = "Tap + Learn a control and move one, or Guided set-up to be asked for each";
        theme::centred(p, Rect::new(r.x, r.y + r.h * 0.5, r.w, 20.0), small, hint);
        return;
    }
    let inner = Rect::new(r.x + 12.0, r.y + 12.0, r.w - 24.0, r.h - 24.0);
    let k = (inner.w / board.w).min(inner.h / board.h);
    let ox = inner.x + (inner.w - board.w * k) / 2.0;
    let oy = inner.y + (inner.h - board.h * k) / 2.0;
    let at = |x: f32, y: f32, w: f32, h: f32| Rect::new(ox + x * k, oy + y * k, w * k, h * k);
    for panel in &board.panels {
        let pr = at(panel.x, panel.y, panel.w, panel.h);
        p.outlined(pr.x, pr.y, pr.w, pr.h, 10.0 * k.max(0.6), fade(PLATE, 0xd0), 1.0, rgb(0x2a2a30));
        let label = if panel.deck == 0 { "MIXER".to_owned() } else { format!("DECK {}", panel.deck) };
        p.text(pr.x + 10.0 * k, pr.y + 17.0 * k, Style::new((10.5 * k).max(7.0), Weight::Bold, theme::FAINT), &label);
    }
    let layer = e.layer_name();
    let now = Instant::now();
    for (i, pl) in board.placed.iter().enumerate() {
        if pl.shape == layout::Shape::Hidden {
            continue;
        }
        widget(p, s, e, i, pl, at(pl.x, pl.y, pl.w, pl.h), &layer, now, k);
    }
}

#[allow(clippy::too_many_arguments, reason = "a widget is drawn from all of these at once")]
fn widget(
    p: &mut Painter,
    s: &mut State,
    e: &Editor,
    i: usize,
    c: &layout::Placed,
    b: Rect,
    layer: &str,
    now: Instant,
    k: f32,
) {
    use layout::Shape;
    let mine = |key: Key| key == c.key || c.also.contains(&key);
    let picked = e.picked.is_some_and(mine);
    // How lit it is: a message a moment ago fades out; a button held stays lit.
    let flash = e
        .lit
        .iter()
        .filter(|(key, _)| mine(*key))
        .map(|(_, at)| 1.0 - (now.duration_since(*at).as_secs_f32() / 0.4).min(1.0))
        .fold(0.0f32, f32::max);
    let held = e.held.iter().any(|key| mine(*key));
    let lit = if held { 1.0 } else { flash };
    let value = e.value(c.key);
    // What it does when the editor knows the function; else what the controller calls it.
    let what = match short(&e.mapping, c.key, layer) {
        w if w.is_empty() || w == "Script" || w.starts_with('[') || w.contains('_') => {
            if ed::rows_of(&e.mapping, c.key, layer).is_empty() { String::new() } else { c.label() }
        }
        w => w,
    };
    let mapped = !what.is_empty();
    let edge = if picked { theme::ACCENT } else { rgb(0x3c3c42) };
    let small = Style::new(
        (10.0 * k.max(0.75)).clamp(7.5, 11.0),
        Weight::Semibold,
        if mapped { theme::TEXT } else { theme::FAINT },
    );
    let label = if mapped { what.as_str() } else { "—" };
    let glow = |p: &mut Painter, x: f32, y: f32, w: f32, h: f32, rad: f32| {
        if lit > 0.0 {
            p.glow(x - 4.0, y - 4.0, w + 8.0, h + 8.0, rad + 4.0, 14.0, fade(LIT, (lit * 200.0) as u32));
        }
        if picked {
            p.glow(x - 3.0, y - 3.0, w + 6.0, h + 6.0, rad + 3.0, 10.0, fade(theme::ACCENT, 0x70));
        }
    };
    let label_under = |p: &mut Painter, cx: f32, y: f32| {
        let lw = p.text_width(small, label).min(b.w + 8.0);
        p.text_in(cx - lw / 2.0, y, b.w + 8.0, small, label);
    };
    match c.shape {
        Shape::Knob | Shape::Encoder => {
            let d = (b.w.min(b.h - 14.0 * k.max(0.6)) - 4.0).max(10.0);
            let (cx, cy) = (b.x + b.w / 2.0, b.y + 2.0 + d / 2.0);
            glow(p, cx - d / 2.0, cy - d / 2.0, d, d, d / 2.0);
            // A knob's ring shows its level; an encoder's pointer turns with its clicks.
            let turn = if c.shape == Shape::Knob {
                let v = value.unwrap_or(0.5);
                p.arc(cx, cy, d / 2.0, 2.5, 0.625, 0.75, rgb(0x0a0a0c));
                p.arc(
                    cx,
                    cy,
                    d / 2.0,
                    2.5,
                    0.625,
                    0.75 * v,
                    if picked || lit > 0.0 { theme::ACCENT } else { rgb(0x5a5a62) },
                );
                0.625 + 0.75 * v
            } else {
                p.arc(cx, cy, d / 2.0, 2.0, 0.0, 1.0, rgb(0x0a0a0c));
                e.spin(c.key) / 32.0
            };
            p.disc(cx, cy, d / 2.0 - 4.0, rgb(0x3a3a40), CAP);
            p.outlined(cx - d / 2.0 + 4.0, cy - d / 2.0 + 4.0, d - 8.0, d - 8.0, d / 2.0, 0, 1.0, edge);
            let (sn, cs) = (turn * std::f32::consts::TAU).sin_cos();
            let (r0, r1) = (d * 0.12, d / 2.0 - 6.0);
            let tip = if lit > 0.0 { LIT } else { theme::TEXT };
            p.line((cx + sn * r0, cy - cs * r0), (cx + sn * r1, cy - cs * r1), 2.0, tip);
            label_under(p, cx, cy + d / 2.0 + 12.0 * k.max(0.7));
        }
        Shape::Fader => {
            let v = value.unwrap_or(if c.role == layout::Role::Volume { 0.0 } else { 0.5 });
            if b.w > b.h {
                // The crossfader, across.
                let slot = Rect::new(b.x + 6.0, b.y + b.h * 0.4 - 3.0, b.w - 12.0, 6.0);
                p.rect(slot.x, slot.y, slot.w, slot.h, 3.0, rgb(0x050506));
                let cw = (b.h * 0.5).max(10.0);
                let cap = Rect::new(slot.x + (slot.w - cw) * v, slot.y - b.h * 0.25, cw, b.h * 0.5 + 6.0);
                glow(p, cap.x, cap.y, cap.w, cap.h, 4.0);
                p.film(cap.x, cap.y, cap.w, cap.h, 4.0, rgb(0x4a4a52), CAP, edge);
                p.rect(
                    cap.x + cap.w / 2.0 - 1.0,
                    cap.y + 3.0,
                    2.0,
                    cap.h - 6.0,
                    1.0,
                    if lit > 0.0 { LIT } else { theme::TEXT },
                );
                label_under(p, b.x + b.w / 2.0, b.y + b.h - 1.0);
            } else {
                let slot = Rect::new(b.x + b.w / 2.0 - 3.0, b.y + 8.0, 6.0, b.h - 30.0 * k.max(0.6));
                p.rect(slot.x, slot.y, slot.w, slot.h, 3.0, rgb(0x050506));
                // A tempo fader's middle is marked.
                if c.role == layout::Role::Tempo {
                    p.rect(slot.x - 6.0, slot.y + slot.h / 2.0 - 0.5, slot.w + 12.0, 1.0, 0.0, rgb(0x5a5a62));
                }
                let cw = (b.w * 0.8).min(40.0 * k.max(0.6));
                let ch = (16.0 * k).max(8.0);
                let cap = Rect::new(b.x + (b.w - cw) / 2.0, slot.y + (slot.h - ch) * (1.0 - v), cw, ch);
                glow(p, cap.x, cap.y, cap.w, cap.h, 4.0);
                p.film(cap.x, cap.y, cap.w, cap.h, 4.0, rgb(0x4a4a52), CAP, edge);
                p.rect(
                    cap.x + 3.0,
                    cap.y + ch / 2.0 - 1.0,
                    cap.w - 6.0,
                    2.0,
                    1.0,
                    if lit > 0.0 { LIT } else { theme::TEXT },
                );
                label_under(p, b.x + b.w / 2.0, b.y + b.h - 6.0 * k.max(0.6));
            }
        }
        Shape::Jog => {
            let d = (b.w.min(b.h - 18.0 * k.max(0.6)) - 4.0).max(24.0);
            let (cx, cy) = (b.x + b.w / 2.0, b.y + 2.0 + d / 2.0);
            glow(p, cx - d / 2.0, cy - d / 2.0, d, d, d / 2.0);
            p.disc(cx, cy, d / 2.0, rgb(0x2c2c32), rgb(0x141417));
            p.arc(cx, cy, d / 2.0 - 2.0, 3.0, 0.0, 1.0, edge);
            // The platter turns as the wheel does, its touch lights it.
            let spin = e.spin(c.key) / 256.0;
            for n in 0..24 {
                let a = (n as f32 / 24.0 + spin) * std::f32::consts::TAU;
                let (sn, cs) = a.sin_cos();
                let (r0, r1) = (d / 2.0 - 10.0, d / 2.0 - 5.0);
                p.line((cx + sn * r0, cy - cs * r0), (cx + sn * r1, cy - cs * r1), 1.0, rgb(0x46464e));
            }
            let touched = e.held.iter().any(|key| c.also.contains(key) || e.touch_of(c.key) == Some(*key));
            p.disc(cx, cy, d * 0.3, if touched { fade(theme::ACCENT, 0xc0) } else { rgb(0x3a3a42) }, rgb(0x232328));
            let (sn, cs) = (spin * std::f32::consts::TAU).sin_cos();
            p.line(
                (cx + sn * d * 0.08, cy - cs * d * 0.08),
                (cx + sn * d * 0.28, cy - cs * d * 0.28),
                3.0,
                if lit > 0.0 { LIT } else { theme::TEXT },
            );
            label_under(p, cx, cy + d / 2.0 + 13.0 * k.max(0.7));
        }
        Shape::Pad => {
            let q = Rect::new(b.x + 2.0, b.y + 2.0, b.w - 4.0, b.h - 4.0);
            glow(p, q.x, q.y, q.w, q.h, 6.0);
            let fill = if lit > 0.0 { fade(LIT, 0x40 + (lit * 160.0) as u32) } else { rgb(0x202026) };
            p.outlined(q.x, q.y, q.w, q.h, 6.0, fill, 1.5, edge);
            theme::centred(p, q, small, label);
        }
        Shape::Button | Shape::Hidden => {
            let q = Rect::new(b.x + 2.0, b.y + 2.0, b.w - 4.0, b.h - 4.0);
            glow(p, q.x, q.y, q.w, q.h, q.h / 2.0);
            let fill = if lit > 0.0 { fade(LIT, 0x40 + (lit * 160.0) as u32) } else { CAP };
            p.outlined(q.x, q.y, q.w, q.h, q.h / 2.0, fill, 1.0, edge);
            theme::centred(p, q, small, label);
        }
    }
    hit(s, b, t(Ed::Control(i as u16)));
}

/// The picked control: what it is, then a card for each thing it does on the open layer.
fn inspect(p: &mut Painter, s: &mut State, e: &mut Editor, r: Rect) {
    p.outlined(r.x, r.y, r.w, r.h, 14.0, theme::PANEL, 1.0, theme::BORDER);
    hit(s, r, t(Ed::Scroll));
    let inner = Rect::new(r.x + 16.0, r.y + 14.0, r.w - 32.0, r.h - 28.0);
    let Some(key) = e.picked else {
        let st = Style::new(14.0, Weight::Semibold, theme::DIM);
        p.text_in(inner.x, inner.y + 20.0, inner.w, st, "Pick a control");
        let small = Style::new(12.0, Weight::Regular, theme::FAINT);
        let lines = [
            "Tap one on the drawing, or move it on the controller.",
            "Every control can do anything, on each layer:",
            "hold Shift on the controller for its second layer.",
        ];
        for (n, l) in lines.iter().enumerate() {
            p.text_in(inner.x, inner.y + 46.0 + n as f32 * 18.0, inner.w, small, l);
        }
        return;
    };
    let cs = ed::controls(&e.mapping);
    let ctl = cs.iter().find(|c| c.key == key).cloned().unwrap_or(Control {
        key,
        kind: if key.is_note() { Kind::Button } else { Kind::Knob },
        deck: 1,
        name: String::new(),
    });
    let mut y = inner.y - e.scroll;
    let top = inner.y;
    let bottom = inner.y + inner.h;
    let show = |y: f32, h: f32| y >= top - 1.0 && y + h <= bottom + 1.0;
    // Its name and message, and the buttons acting on the whole control.
    if show(y, 44.0) {
        let name = if ctl.name.is_empty() { kind_name(ctl.kind).to_owned() } else { titled(&ctl.name.to_lowercase()) };
        p.text_in(inner.x, y + 18.0, inner.w, Style::new(16.0, Weight::Bold, theme::TEXT), &name);
        p.text_in(
            inner.x,
            y + 38.0,
            inner.w,
            Style::new(11.5, Weight::Regular, theme::DIM),
            &format!("{}  ·  {}", key.describe(), kind_name(ctl.kind)),
        );
    }
    y += 50.0;
    // A physical control's messages: shifted, in another mode, a fine half; each edited on its own.
    let msgs: Vec<Key> = e
        .board
        .1
        .placed
        .iter()
        .find(|p| p.key == key || p.also.contains(&key))
        .map(|p| std::iter::once(p.key).chain(p.also.iter().copied()).collect())
        .unwrap_or_default();
    if msgs.len() > 1 {
        let st = Style::new(11.0, Weight::Semibold, theme::TEXT);
        let (mut cx, mut rows) = (inner.x, 0.0);
        for (n, k) in msgs.iter().enumerate() {
            let label =
                e.mapping.rows.iter().find(|r| Key::of(&r.midi) == *k).map(|r| msg_label(r, *k)).unwrap_or_default();
            let w = (p.text_width(st, &label) + 18.0).min(inner.w);
            if cx + w > inner.x + inner.w {
                cx = inner.x;
                rows += 30.0;
            }
            let b = Rect::new(cx, y + rows, w, 26.0);
            if show(b.y, 26.0) {
                let on = *k == key;
                p.outlined(
                    b.x,
                    b.y,
                    b.w,
                    b.h,
                    13.0,
                    if on { fade(theme::ACCENT, 0x50) } else { theme::CONTROL },
                    1.0,
                    if on { theme::ACCENT } else { theme::BORDER },
                );
                theme::centred(p, b, st, &label);
                hit(s, b, t(Ed::Msg(n as u8)));
            }
            cx += w + 6.0;
        }
        y += rows + 36.0;
    }
    if show(y, 32.0) {
        let bw = (inner.w - 12.0) / 3.0;
        let relearn = matches!(e.listen, Listen::Relearn(_));
        let swapping = matches!(e.listen, Listen::Swap(_));
        button(p, s, Rect::new(inner.x, y, bw, 30.0), "Learn again", Ed::Relearn, relearn);
        button(p, s, Rect::new(inner.x + bw + 6.0, y, bw, 30.0), "Swap with…", Ed::Swap, swapping);
        button(p, s, Rect::new(inner.x + 2.0 * (bw + 6.0), y, bw, 30.0), "Clear", Ed::Forget, false);
    }
    y += 44.0;
    let layer = e.layer_name();
    let heading = Style::new(10.5, Weight::Bold, theme::FAINT);
    if show(y, 20.0) {
        let l = if layer.is_empty() { "NORMAL LAYER".to_owned() } else { format!("{} LAYER", layer.to_uppercase()) };
        p.text(inner.x, y + 12.0, heading, &l);
    }
    y += 22.0;
    let rows = e.rows();
    for (n, &i) in rows.iter().enumerate() {
        let h = card_h(&e.mapping.rows[i], key);
        if show(y, h) {
            card(p, s, e, Rect::new(inner.x, y, inner.w, h), n as u8, i, key);
        }
        y += h + 8.0;
    }
    if show(y, 32.0) {
        let label = if rows.is_empty() { "+ Make it do something here" } else { "+ Add another action" };
        button(p, s, Rect::new(inner.x, y, inner.w, 30.0), label, Ed::AddRow, false);
    }
    y += 44.0;
    // What belongs to the whole control, not one layer.
    let is_shift = rows.iter().any(|&i| ed::does(&e.mapping.rows[i]).is_some_and(|d| FUNCS[d.func].wants == W::Shift));
    let is_jog = ctl.kind == Kind::Jog;
    if key.is_note() && ed::light_control(&e.mapping, key).is_some() {
        if show(y, 34.0) {
            let f = field(p, Rect::new(inner.x, y, inner.w, 34.0), "Its light follows it");
            switch(p, s, f, ed::light_on(&e.mapping, key), Ed::Light);
        }
        y += 36.0;
    }
    if is_shift {
        if show(y, 34.0) {
            let f = field(p, Rect::new(inner.x, y, inner.w, 34.0), "Shift works");
            let mode = if ed::shift_latched(&e.mapping, key) { "Press on, press off" } else { "While held" };
            dropdown(p, s, f, mode, Ed::ShiftMode);
        }
        y += 36.0;
    }
    if is_jog {
        if show(y, 20.0) {
            p.text(inner.x, y + 12.0, heading, "THE WHEEL'S TOUCH");
        }
        y += 22.0;
        let touch = ed::touch_of(&e.mapping, key).or_else(|| e.touch_for(key));
        if show(y, 34.0) {
            let f = field(p, Rect::new(inner.x, y, inner.w, 34.0), "Touch sensor");
            let label = match touch {
                Some((i, ..)) => Key::of(&e.mapping.rows[i].midi).describe(),
                None => "Learn it".into(),
            };
            button(p, s, f, &label, Ed::TouchLearn, matches!(e.listen, Listen::Touch(_)));
        }
        y += 36.0;
        if let Some((_, ticks, rpm)) = touch {
            if show(y, 34.0) {
                let f = field(p, Rect::new(inner.x, y, inner.w, 34.0), "Clicks a turn");
                dropdown(p, s, f, &format!("{ticks:.0}"), Ed::Ticks);
            }
            y += 36.0;
            if show(y, 34.0) {
                let f = field(p, Rect::new(inner.x, y, inner.w, 34.0), "Record speed");
                dropdown(p, s, f, if rpm > 40.0 { "45 rpm" } else { "33⅓ rpm" }, Ed::Rpm);
            }
            y += 36.0;
        }
    }
    let total = y + e.scroll - inner.y;
    e.scroll_max = (total - inner.h).max(0.0);
    e.scroll = e.scroll.min(e.scroll_max);
}

/// A message of a physical control, named by what sets it apart: "shift", "beat loop mode", else its MIDI.
fn msg_label(r: &Row, k: Key) -> String {
    let d = r.description.to_lowercase();
    let d = d.split(" - ").next().unwrap_or("");
    if d.contains("shift") {
        return "Shift".into();
    }
    if let Some(i) = d.find(" mode") {
        let head = &d[..i];
        let from = head.rfind(')').map_or(0, |p| p + 1);
        let m = head[from..].trim();
        if !m.is_empty() {
            return titled(m);
        }
    }
    if d.contains("lsb") || r.name.to_lowercase().contains("lsb") {
        return "Fine".into();
    }
    k.describe()
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Button => "Button",
        Kind::Pad => "Pad",
        Kind::Knob => "Knob",
        Kind::Fader => "Fader",
        Kind::Encoder => "Encoder",
        Kind::Jog => "Jog wheel",
    }
}

/// The lines a row's card has, after what it does.
fn card_lines(row: &Row, key: Key) -> Vec<&'static str> {
    let d = ed::does(row);
    let f = d.map(|d| &FUNCS[d.func]);
    let mut out = Vec::new();
    if f.is_some_and(|f| f.deck) {
        out.push("deck");
    }
    match f.map(|f| (f.wants, f.arg)) {
        Some((W::Jog, _)) => out.extend(["jog", "amount", "reverse"]),
        Some((_, A::Cue)) => out.push("cue"),
        Some((_, A::Beats)) => out.push("beats"),
        _ => {}
    }
    if key.is_note() {
        if !f.is_some_and(|f| matches!(f.wants, W::Shift | W::Touch)) {
            out.push("when");
        }
        if matches!(row.action, Action::Bind { .. }) {
            out.push("hold");
        }
    } else if f.is_none_or(|f| f.wants == W::Level) {
        out.extend(["takeover", "invert", "low", "high"]);
    } else if f.is_some_and(|f| f.wants == W::Step) {
        out.extend(["encoding", "reverse"]);
    }
    out
}

fn card_h(row: &Row, key: Key) -> f32 {
    20.0 + 36.0 + card_lines(row, key).len() as f32 * 34.0
}

#[allow(clippy::too_many_arguments, reason = "a card is drawn from all of these at once")]
fn card(p: &mut Painter, s: &mut State, e: &Editor, r: Rect, n: u8, i: usize, key: Key) {
    let row = &e.mapping.rows[i];
    p.outlined(r.x, r.y, r.w, r.h, 10.0, theme::RAISED, 1.0, theme::BORDER);
    let inner = Rect::new(r.x + 10.0, r.y + 10.0, r.w - 20.0, r.h - 20.0);
    let d = ed::does(row);
    let does = match (d, &row.action) {
        (Some(d), _) => ed::title(d.func, d.deck, d.n.abs()).split(" · ").last().unwrap_or_default().to_owned(),
        (None, Action::Js { function, .. }) => format!("The mapping's script: {function}"),
        (None, Action::Script(l)) => match e.typing {
            Some(Typing::Line(j)) if j == i => format!("{}|", e.text),
            _ => l.clone(),
        },
        (None, Action::Bind { control, .. }) => control.clone(),
        (None, Action::Nothing) => "Nothing".into(),
    };
    let x = Rect::new(inner.x + inner.w - 26.0, inner.y + 3.0, 24.0, 24.0);
    dropdown(p, s, Rect::new(inner.x, inner.y, inner.w - 32.0, 30.0), &does, Ed::Does(n));
    p.rect(x.x, x.y, x.w, x.h, 12.0, if s.pressed(t(Ed::Remove(n))) { theme::PRESSED } else { theme::CONTROL });
    let (cx, cy) = (x.x + 12.0, x.y + 12.0);
    p.line((cx - 4.0, cy - 4.0), (cx + 4.0, cy + 4.0), 1.4, theme::DIM);
    p.line((cx + 4.0, cy - 4.0), (cx - 4.0, cy + 4.0), 1.4, theme::DIM);
    hit(s, x, t(Ed::Remove(n)));
    let mut y = inner.y + 36.0;
    let range = row.range.unwrap_or((0.0, 1.0));
    let (lo, hi) = (range.0.min(range.1), range.0.max(range.1));
    for line in card_lines(row, key) {
        let f = |p: &mut Painter, l: &str| field(p, Rect::new(inner.x, y, inner.w, 34.0), l);
        match line {
            "deck" => {
                let b = f(p, "Deck");
                dropdown(p, s, b, &format!("Deck {}", d.map_or(1, |d| d.deck)), Ed::Deck(n));
            }
            "cue" => {
                let b = f(p, "Hot cue");
                let c = d.map_or(1.0, |d| d.n);
                slider(p, s, b, ((c - 1.0) / 15.0) as f32, &format!("{c:.0}"), Ed::Arg(n));
            }
            "beats" => {
                let b = f(p, "Beats");
                let v = d.map_or(4.0, |d| d.n.abs());
                dropdown(p, s, b, &ed::beats_label(v), Ed::Arg(n));
            }
            "jog" => {
                let b = f(p, "Wheel does");
                let mode = match d.map(|d| FUNCS[d.func].label) {
                    Some("Jog wheel: vinyl") => "Vinyl: touch to scratch",
                    Some("Jog wheel: nudge") => "Nudge and search",
                    _ => "Track position",
                };
                dropdown(p, s, b, mode, Ed::JogMode(n));
            }
            "amount" => {
                let b = f(p, "Sensitivity");
                let a = d.map_or(25.0, |d| d.n.abs());
                slider(p, s, b, ((a - 1.0) / 99.0) as f32, &format!("{a:.0}"), Ed::Arg(n));
            }
            "reverse" => {
                let b = f(p, "Turn the other way");
                switch(p, s, b, d.is_some_and(|d| d.n < 0.0), Ed::Reverse(n));
            }
            "when" => {
                let b = f(p, "Fires");
                let w = ed::WHENS.iter().find(|w| w.0 == row.when).map_or("On press", |w| w.1);
                dropdown(p, s, b, w, Ed::When(n));
            }
            "hold" => {
                let b = f(p, "Button acts");
                let m = if ed::has_option(row, "switch") { "Toggles" } else { "While held" };
                dropdown(p, s, b, m, Ed::Hold(n));
            }
            "takeover" => {
                let b = f(p, "When moved");
                let m = if ed::jumps(row) { "Jumps to it" } else { "Picks it up" };
                dropdown(p, s, b, m, Ed::Takeover(n));
            }
            "invert" => {
                let b = f(p, "Upside down");
                switch(p, s, b, range.0 > range.1, Ed::Invert(n));
            }
            "low" => {
                let b = f(p, "Lowest");
                slider(p, s, b, lo as f32, &format!("{:.0}%", lo * 100.0), Ed::Low(n));
            }
            "high" => {
                let b = f(p, "Highest");
                slider(p, s, b, hi as f32, &format!("{:.0}%", hi * 100.0), Ed::High(n));
            }
            "encoding" => {
                let b = f(p, "It sends");
                let m = if row.steps { "Clicks (relative)" } else { "A position" };
                dropdown(p, s, b, m, Ed::Encoding(n));
            }
            _ => {}
        }
        y += 34.0;
    }
}

fn menus(p: &mut Painter, s: &mut State, e: &mut Editor, w: f32, h: f32) {
    let Some((m, x, y)) = e.menu else { return };
    let pick = |n: usize| Target::Ed(Ed::Pick(n as u16));
    let check = |on: bool| Mark::Check(on);
    let rows = e.rows();
    let row = |n: u8| rows.get(usize::from(n)).map(|&i| &e.mapping.rows[i]);
    let lines: Vec<Line> = match m {
        Menu::Profiles => {
            let own = s.desk.as_ref().map(|d| d.own()).unwrap_or_default();
            let mut l: Vec<Line> = own
                .iter()
                .enumerate()
                .map(|(n, o)| Line::item(o.name.clone(), pick(n)).mark(check(Some(&o.id) == e.id.as_ref())))
                .collect();
            l.push(Line::item("New empty mapping", pick(own.len())));
            l.push(Line::item("Copy what it plays now", pick(own.len() + 1)));
            l
        }
        Menu::Groups(_) => {
            let g = groups();
            let mut l: Vec<Line> = g.iter().enumerate().map(|(n, g)| Line::item(*g, pick(n)).hint("›")).collect();
            l.push(Line::item("Write a line…", pick(g.len())).hint("any control or script"));
            l.push(Line::item("Nothing", pick(g.len() + 1)));
            l
        }
        Menu::Funcs(r, g) => {
            let group = groups().get(usize::from(g)).copied().unwrap_or_default();
            let now = row(r).and_then(ed::does).map(|d| d.func);
            FUNCS
                .iter()
                .enumerate()
                .filter(|(_, f)| f.group == group)
                .enumerate()
                .map(|(n, (i, f))| Line::item(f.label, pick(n)).mark(check(now == Some(i))))
                .collect()
        }
        Menu::Deck(r) => {
            let now = row(r).and_then(ed::does).map_or(1, |d| d.deck);
            (1..=4u8).map(|d| Line::item(format!("Deck {d}"), pick(usize::from(d - 1))).mark(check(d == now))).collect()
        }
        Menu::When(r) => {
            let now = row(r).map(|r| r.when);
            ed::WHENS.iter().enumerate().map(|(n, w)| Line::item(w.1, pick(n)).mark(check(Some(w.0) == now))).collect()
        }
        Menu::Beats(r) => {
            let now = row(r).and_then(ed::does).map(|d| d.n.abs());
            ed::BEATS
                .iter()
                .enumerate()
                .map(|(n, b)| Line::item(ed::beats_label(*b), pick(n)).mark(check(Some(*b) == now)))
                .collect()
        }
        Menu::Hold(r) => {
            let toggles = row(r).is_some_and(|r| ed::has_option(r, "switch"));
            vec![
                Line::item("While held", pick(0)).mark(check(!toggles)),
                Line::item("Toggles: press on, press off", pick(1)).mark(check(toggles)),
            ]
        }
        Menu::Takeover(r) => {
            let jumps = row(r).is_some_and(ed::jumps);
            vec![
                Line::item("Picks it up where it is", pick(0)).mark(check(!jumps)).hint("no jumps"),
                Line::item("Jumps to it at once", pick(1)).mark(check(jumps)),
            ]
        }
        Menu::Encoding(r) => {
            let steps = row(r).is_some_and(|r| r.steps);
            vec![
                Line::item("Clicks (relative)", pick(0)).mark(check(steps)).hint("endless encoders"),
                Line::item("A position", pick(1)).mark(check(!steps)).hint("knobs with ends"),
            ]
        }
        Menu::JogMode(r) => {
            let now = row(r).and_then(ed::does).map(|d| FUNCS[d.func].label);
            vec![
                Line::item("Vinyl: touch to scratch", pick(0)).mark(check(now == Some("Jog wheel: vinyl"))),
                Line::item("Nudge and search", pick(1)).mark(check(now == Some("Jog wheel: nudge"))),
                Line::item("Track position", pick(2)).mark(check(now == Some("Track position"))),
            ]
        }
        Menu::Ticks => {
            let now = e.picked.and_then(|k| ed::touch_of(&e.mapping, k).or_else(|| e.touch_for(k))).map(|t| t.1);
            ed::TICKS
                .iter()
                .enumerate()
                .map(|(n, v)| Line::item(format!("{v:.0}"), pick(n)).mark(check(Some(*v) == now)))
                .collect()
        }
        Menu::Rpm => {
            let fast = e
                .picked
                .and_then(|k| ed::touch_of(&e.mapping, k).or_else(|| e.touch_for(k)))
                .is_some_and(|t| t.2 > 40.0);
            vec![Line::item("33⅓ rpm", pick(0)).mark(check(!fast)), Line::item("45 rpm", pick(1)).mark(check(fast))]
        }
        Menu::Decks => {
            let d = e.decks();
            vec![Line::item("2 decks", pick(0)).mark(check(d == 2)), Line::item("4 decks", pick(1)).mark(check(d == 4))]
        }
        Menu::Shift => {
            let latched = e.picked.is_some_and(|k| ed::shift_latched(&e.mapping, k));
            vec![
                Line::item("While held", pick(0)).mark(check(!latched)),
                Line::item("Press on, press off", pick(1)).mark(check(latched)),
            ]
        }
    };
    p.layer();
    hit(s, Rect::new(0.0, 0.0, w, h), t(Ed::MenuClose));
    theme::menu(p, s, (x, y), Rect::new(0.0, 0.0, w, h), &lines);
}
