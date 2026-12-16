//! The mapping editor's model: a controller's controls as its mapping knows them, what each does on each layer, and
//! every way a row can act. Drawn by `editor_ui`; nothing here draws or blocks.

use djsugar_controllers::format::{Action, DjSugarMapping, Light, LightSource, Midi, Row, Variable};
use djsugar_controllers::mapping::When;

/// What a physical control is, from the messages it sends and what it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Button,
    Pad,
    Knob,
    Fader,
    Encoder,
    Jog,
}

/// What a function wants from the control behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wants {
    /// Pressed: fires once, or held.
    Press,
    /// A knob or fader's level.
    Level,
    /// An encoder's clicks, or a press for one step.
    Step,
    Jog,
    Touch,
    Shift,
}

/// What a function's number is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arg {
    None,
    /// A hot cue, 1 to 16.
    Cue,
    /// Beats: a loop's length or a jump's.
    Beats,
    /// How far one click turns: a jog's, a browse's.
    Amount,
}

/// One thing a control can do. `{d}` in its pattern is the deck, `{n}` the number.
#[derive(Debug)]
pub struct Func {
    pub group: &'static str,
    pub label: &'static str,
    pub wants: Wants,
    pub arg: Arg,
    /// Acts on a deck.
    pub deck: bool,
    /// `bind:` a control, set from the message (held presses, levels); `line:` a DJSugarScript line.
    pub pattern: &'static str,
    /// The deck's control a light on it follows, if one shows it.
    pub light: Option<&'static str>,
}

const fn f(
    group: &'static str,
    label: &'static str,
    wants: Wants,
    arg: Arg,
    deck: bool,
    pattern: &'static str,
    light: Option<&'static str>,
) -> Func {
    Func { group, label, wants, arg, deck, pattern, light }
}

use Arg as A;
use Wants as W;

/// Every function the editor offers, by group.
pub static FUNCS: &[Func] = &[
    f("Transport", "Play / pause", W::Press, A::None, true, "line:deck {d} play_pause", Some("play")),
    f("Transport", "Cue", W::Press, A::None, true, "bind:[Channel{d}],cue_default", Some("cue_indicator")),
    f("Transport", "Play", W::Press, A::None, true, "line:deck {d} play", Some("play")),
    f("Transport", "Stop", W::Press, A::None, true, "line:deck {d} pause", None),
    f("Transport", "Back to the start", W::Press, A::None, true, "line:deck {d} goto_start", None),
    f("Transport", "Sync", W::Press, A::None, true, "line:deck {d} sync", Some("sync_enabled")),
    f("Transport", "Lead the sync", W::Press, A::None, true, "line:deck {d} master_deck", Some("sync_leader")),
    f("Transport", "Key lock", W::Press, A::None, true, "line:deck {d} key_lock", Some("keylock")),
    f("Transport", "Slip", W::Press, A::None, true, "line:deck {d} slip", Some("slip_enabled")),
    f("Transport", "Quantize", W::Press, A::None, true, "line:deck {d} quantize", Some("quantize")),
    f("Transport", "Load the picked track", W::Press, A::None, true, "line:deck {d} load", None),
    f("Cues", "Hot cue", W::Press, A::Cue, true, "bind:[Channel{d}],hotcue_{n}_activate", Some("hotcue_{n}_enabled")),
    f("Cues", "Delete hot cue", W::Press, A::Cue, true, "bind:[Channel{d}],hotcue_{n}_clear", None),
    f("Loops", "Loop", W::Press, A::Beats, true, "line:deck {d} loop {n}", Some("loop_enabled")),
    f("Loops", "Loop in", W::Press, A::None, true, "line:deck {d} loop_in", None),
    f("Loops", "Loop out", W::Press, A::None, true, "line:deck {d} loop_out", None),
    f("Loops", "Loop on / off", W::Press, A::None, true, "line:deck {d} reloop", Some("loop_enabled")),
    f("Loops", "Halve the loop", W::Press, A::None, true, "line:deck {d} loop_half", None),
    f("Loops", "Double the loop", W::Press, A::None, true, "line:deck {d} loop_double", None),
    f("Loops", "Move the loop", W::Step, A::Beats, true, "line:deck {d} loop_move {n}", None),
    f("Loops", "Beat jump", W::Step, A::Beats, true, "line:deck {d} jump {n}", None),
    f("Mixer", "Volume", W::Level, A::None, true, "line:deck {d} volume", None),
    f("Mixer", "Gain", W::Level, A::None, true, "line:deck {d} gain", None),
    f("Mixer", "EQ high", W::Level, A::None, true, "line:deck {d} eq_high", None),
    f("Mixer", "EQ mid", W::Level, A::None, true, "line:deck {d} eq_mid", None),
    f("Mixer", "EQ low", W::Level, A::None, true, "line:deck {d} eq_low", None),
    f("Mixer", "Filter", W::Level, A::None, true, "line:deck {d} filter", None),
    f("Mixer", "Headphones cue", W::Press, A::None, true, "line:deck {d} pfl", Some("pfl")),
    f("Mixer", "Crossfader", W::Level, A::None, false, "line:crossfader", None),
    f("Mixer", "Main level", W::Level, A::None, false, "bind:[Master],gain", None),
    f("Mixer", "Headphones mix", W::Level, A::None, false, "bind:[Master],headMix", None),
    f("Mixer", "Headphones level", W::Level, A::None, false, "bind:[Master],headVolume", None),
    f("Tempo", "Tempo fader", W::Level, A::None, true, "line:deck {d} pitch", None),
    f("Tempo", "Tempo back to the track's", W::Press, A::None, true, "line:deck {d} pitch_zero", None),
    f("Tempo", "Track position", W::Level, A::None, true, "line:deck {d} song_pos", None),
    f("Wheel", "Jog wheel: vinyl", W::Jog, A::Amount, true, "line:deck {d} scratch {n}", None),
    f("Wheel", "Jog wheel: nudge", W::Jog, A::Amount, true, "line:deck {d} jog {n}", None),
    f("Wheel", "Wheel touch", W::Touch, A::None, true, "line:deck {d} touch", None),
    f("Browser", "Browse", W::Step, A::None, false, "bind:[Library],MoveVertical", None),
    f("Browser", "Next pane", W::Press, A::None, false, "bind:[Library],MoveFocusForward", None),
    f("Browser", "Open the browser wide", W::Press, A::None, false, "line:expand_browser", None),
    f("Layers", "Shift", W::Shift, A::None, false, "line:set_var 'shift' 1", None),
];

/// The function with this label.
pub fn func(label: &str) -> Option<usize> {
    FUNCS.iter().position(|f| f.label == label)
}

/// What a row does, read back as a function: its place in [`FUNCS`], deck and number; None when it is the
/// mapping's own script or a line the editor doesn't offer, kept as it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Does {
    pub func: usize,
    pub deck: u8,
    pub n: f64,
}

fn text_of(a: &Action) -> Option<String> {
    match a {
        Action::Bind { control, .. } => Some(format!("bind:{control}")),
        Action::Script(l) => Some(format!("line:{}", l.trim())),
        _ => None,
    }
}

/// Reads `row`'s action back as a function.
pub fn does(row: &Row) -> Option<Does> {
    let text = text_of(&row.action)?;
    if text.starts_with("line:set_var 'shift'") || text.starts_with("line:toggle_var 'shift'") {
        return Some(Does { func: func("Shift")?, deck: 0, n: 0.0 });
    }
    for (i, fun) in FUNCS.iter().enumerate() {
        for d in 1..=4u8 {
            if !fun.deck && d > 1 {
                break;
            }
            let p = fun.pattern.replace("{d}", &d.to_string());
            let (head, tail) = p.split_once("{n}").unwrap_or((&p, ""));
            let Some(rest) = text.strip_prefix(head) else { continue };
            let Some(n) = rest.strip_suffix(tail) else { continue };
            if p.contains("{n}") || n.is_empty() {
                // `touch` keeps its ticks and speed after it: what follows is its own.
                let n = if fun.wants == W::Touch { 0.0 } else { n.trim().parse().unwrap_or(f64::NAN) };
                if n.is_nan() && p.contains("{n}") && fun.arg != A::Amount {
                    continue;
                }
                return Some(Does { func: i, deck: if fun.deck { d } else { 0 }, n });
            }
            if fun.wants == W::Touch && n.starts_with(' ') {
                return Some(Does { func: i, deck: d, n: 0.0 });
            }
        }
    }
    None
}

/// The action `fun` does on deck `deck` with number `n`.
pub fn action(fun: usize, deck: u8, n: f64) -> Action {
    let fun = &FUNCS[fun];
    let n = match fun.arg {
        A::None => String::new(),
        _ if n.fract() == 0.0 => format!("{n:.0}"),
        _ => format!("{n}"),
    };
    let text = fun.pattern.replace("{d}", &deck.max(1).to_string()).replace("{n}", &n);
    match text.split_once(':') {
        Some(("bind", c)) => Action::Bind { control: c.to_owned(), options: Vec::new() },
        Some((_, l)) => Action::Script(l.trim().to_owned()),
        None => Action::Nothing,
    }
}

/// The number a function starts with.
pub fn default_n(fun: usize) -> f64 {
    match FUNCS[fun].arg {
        A::Cue => 1.0,
        A::Beats => 4.0,
        A::Amount => 25.0,
        A::None => 0.0,
    }
}

/// A physical control: the messages from one key or knob, on one MIDI channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    /// The status with a Note Off counted as its Note On.
    pub status: u8,
    pub number: u8,
}

impl Key {
    pub fn of(m: &Midi) -> Self {
        let status = if m.status & 0xF0 == 0x80 { m.status | 0x10 } else { m.status };
        let number = if status & 0xF0 == 0xE0 { 0 } else { m.number };
        Key { status, number }
    }

    /// From a message heard: None for clock and system messages.
    pub fn heard(bytes: &[u8]) -> Option<Self> {
        let (&s, n) = (bytes.first()?, bytes.get(1).copied().unwrap_or(0));
        let kind = s & 0xF0;
        if !(0x80..=0xE0).contains(&kind) || kind == 0xC0 || kind == 0xD0 {
            return None;
        }
        Some(Self::of(&Midi::new(s, n)))
    }

    pub fn midi(self) -> Midi {
        Midi::new(self.status, self.number)
    }

    pub fn channel(self) -> u8 {
        self.status & 0x0F
    }

    pub fn is_note(self) -> bool {
        self.status & 0xF0 == 0x90
    }

    /// "Note 0B, channel 1".
    pub fn describe(self) -> String {
        let ch = self.channel() + 1;
        match self.status & 0xF0 {
            0x90 => format!("Note {:02X} · ch {ch}", self.number),
            0xB0 => format!("CC {:02X} · ch {ch}", self.number),
            0xE0 => format!("Pitch bend · ch {ch}"),
            0xA0 => format!("Pressure {:02X} · ch {ch}", self.number),
            _ => format!("{:02X} {:02X}", self.status, self.number),
        }
    }
}

/// A control as the editor shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub key: Key,
    pub kind: Kind,
    /// The deck it sits with, 1 to 4; 0 for the mixer and browser.
    pub deck: u8,
    pub name: String,
}

/// Every control the mapping knows, each with where it sits, in the order they are drawn.
pub fn controls(m: &DjSugarMapping) -> Vec<Control> {
    let mut out: Vec<Control> = Vec::new();
    for row in &m.rows {
        let key = Key::of(&row.midi);
        let does = does(row);
        let fun = does.map(|d| &FUNCS[d.func]);
        let kind = match fun.map(|f| (f.wants, f.label)) {
            Some((W::Jog | W::Touch, _)) => Kind::Jog,
            Some((W::Level, "Volume" | "Tempo fader" | "Crossfader")) => Kind::Fader,
            Some((W::Level, _)) => Kind::Knob,
            Some((W::Step, _)) if !key.is_note() => Kind::Encoder,
            Some((_, l)) if l.starts_with("Hot cue") || l.starts_with("Delete hot") => Kind::Pad,
            _ if key.status & 0xF0 == 0xE0 => Kind::Fader,
            _ if key.is_note() => {
                let n = row.name.to_ascii_lowercase();
                if n.contains("pad") || n.contains("hotcue") || n.contains("hot cue") {
                    Kind::Pad
                } else {
                    Kind::Button
                }
            }
            _ if row.steps => Kind::Encoder,
            _ => {
                let n = row.name.to_ascii_lowercase();
                if n.contains("jog") || n.contains("wheel") {
                    Kind::Jog
                } else if n.contains("fader") || n.contains("volume") || n.contains("tempo") || n.contains("pitch") {
                    Kind::Fader
                } else if n.contains("browse") || n.contains("encoder") || n.contains("select") {
                    Kind::Encoder
                } else {
                    Kind::Knob
                }
            }
        };
        let deck = match does {
            Some(d) if d.deck > 0 => d.deck,
            Some(_) => 0,
            None => deck_in(&row.action).unwrap_or_else(|| if key.channel() < 4 { key.channel() + 1 } else { 0 }),
        };
        match out.iter_mut().find(|c| c.key == key) {
            // The plain layer says where it sits and what it is; a jog's touch keeps it a jog.
            Some(c) => {
                if row.layer.is_empty() && (c.kind != Kind::Jog || kind == Kind::Jog) {
                    c.kind = kind;
                    c.deck = deck;
                }
                if c.name.is_empty() {
                    c.name.clone_from(&row.name);
                }
            }
            None => out.push(Control { key, kind, deck, name: row.name.clone() }),
        }
    }
    // A wheel's touch sensor is part of its wheel, not a second one.
    let touch = func("Wheel touch");
    let only_touch =
        |k: Key| m.rows.iter().filter(|r| Key::of(&r.midi) == k).all(|r| does(r).map(|d| Some(d.func)) == Some(touch));
    let wheels: Vec<u8> = out.iter().filter(|c| c.kind == Kind::Jog && !only_touch(c.key)).map(|c| c.deck).collect();
    out.retain(|c| !(only_touch(c.key) && wheels.contains(&c.deck)));
    out.sort_by_key(|c| (c.deck, c.kind as u8, c.key));
    out
}

/// The deck a stock row acts on: `[Channel2]`, `deck 2`.
fn deck_in(a: &Action) -> Option<u8> {
    let text = match a {
        Action::Bind { control, .. } => control.clone(),
        Action::Js { group, .. } => group.clone(),
        Action::Script(l) => l.clone(),
        Action::Nothing => return None,
    };
    let at = text.find("[Channel").map(|i| i + 8).or_else(|| text.find("deck ").map(|i| i + 5))?;
    text[at..].chars().next()?.to_digit(10).filter(|d| (1..=4).contains(d)).map(|d| d as u8)
}

/// The layer a row shows on: "shift=0" (only while shift is off) is the normal one.
fn shown_layer(l: &str) -> &str {
    match l.split_once('=') {
        Some((_, "0")) if !l.contains('&') => "",
        _ => l,
    }
}

/// The rows of `key` on `layer`, by their place in the mapping.
pub fn rows_of(m: &DjSugarMapping, key: Key, layer: &str) -> Vec<usize> {
    (0..m.rows.len()).filter(|&i| Key::of(&m.rows[i].midi) == key && shown_layer(&m.rows[i].layer) == layer).collect()
}

/// The layers the mapping has: the plain one, then each variable.
pub fn layers(m: &DjSugarMapping) -> Vec<String> {
    let mut out = vec![String::new()];
    for v in &m.variables {
        out.push(v.name.clone());
    }
    for r in &m.rows {
        let l = shown_layer(&r.layer);
        if !l.is_empty() && !out.iter().any(|o| o == l) {
            out.push(l.to_owned());
        }
    }
    if !out.iter().any(|l| l == "shift") {
        out.insert(1, "shift".into());
    }
    out
}

/// Makes `key` do `fun` on `layer`: its rows there replaced by those the function needs. A shift key gets its
/// press and let-go (or one toggle, latched); a jog keeps its touch.
pub fn assign(m: &mut DjSugarMapping, key: Key, layer: &str, fun: usize, deck: u8, n: f64) {
    let fun_ = &FUNCS[fun];
    let touch = func("Wheel touch");
    m.rows.retain(|r| {
        Key::of(&r.midi) != key
            || r.layer != layer
            || (fun_.wants != W::Touch && does(r).map(|d| Some(d.func)) == Some(touch))
    });
    let midi = key.midi();
    let mut row = Row::new(midi, action(fun, deck, n));
    row.layer = layer.to_owned();
    match fun_.wants {
        W::Shift => {
            ensure_var(m, "shift");
            let mut up = Row::script(midi, "set_var 'shift' 0");
            up.when = When::Release;
            up.layer = layer.to_owned();
            row.name = "SHIFT".into();
            up.name = "SHIFT".into();
            m.rows.push(row);
            m.rows.push(up);
            return;
        }
        W::Jog | W::Step if !key.is_note() => {
            row.steps = true;
            if let Action::Bind { options, .. } = &mut row.action {
                options.push("selectknob".into());
            }
        }
        W::Press if matches!(row.action, Action::Bind { .. }) => {
            if let Action::Bind { options, .. } = &mut row.action {
                options.push("button".into());
            }
        }
        _ => {}
    }
    m.rows.push(row);
}

fn ensure_var(m: &mut DjSugarMapping, name: &str) {
    if !m.variables.iter().any(|v| v.name == name) {
        m.variables.push(Variable { name: name.into(), default: 0.0, saved: false });
    }
}

/// Trades everything two controls do, on every layer, lights too.
pub fn swap(m: &mut DjSugarMapping, a: Key, b: Key) {
    let other = |k: Key| {
        if k == a {
            Some(b)
        } else if k == b {
            Some(a)
        } else {
            None
        }
    };
    for r in &mut m.rows {
        if let Some(to) = other(Key::of(&r.midi)) {
            let off = r.midi.status & 0xF0 == 0x80;
            r.midi = Midi { lsb: r.midi.lsb, ..to.midi() };
            if off && to.is_note() {
                r.midi.status = to.status & 0x0F | 0x80;
            }
        }
    }
    for l in &mut m.lights {
        if let Some(to) = other(Key::of(&l.midi)) {
            l.midi = to.midi();
        }
    }
}

/// How a shift key works: held, or pressed once to turn on and again to turn off.
pub fn shift_latched(m: &DjSugarMapping, key: Key) -> bool {
    m.rows
        .iter()
        .any(|r| Key::of(&r.midi) == key && matches!(&r.action, Action::Script(l) if l.starts_with("toggle_var")))
}

pub fn set_shift_latched(m: &mut DjSugarMapping, key: Key, layer: &str, latched: bool) {
    m.rows.retain(|r| !(Key::of(&r.midi) == key && r.layer == layer));
    let midi = key.midi();
    let mut row = Row::script(midi, if latched { "toggle_var 'shift'" } else { "set_var 'shift' 1" });
    row.layer = layer.to_owned();
    row.name = "SHIFT".into();
    m.rows.push(row);
    if !latched {
        let mut up = Row::script(midi, "set_var 'shift' 0");
        up.when = When::Release;
        up.layer = layer.to_owned();
        up.name = "SHIFT".into();
        m.rows.push(up);
    }
}

/// The touch row of a jog: its place, its ticks per turn and record speed.
pub fn touch_of(m: &DjSugarMapping, key: Key) -> Option<(usize, f64, f64)> {
    let touch = func("Wheel touch")?;
    let i = m.rows.iter().position(|r| Key::of(&r.midi) == key && does(r).is_some_and(|d| d.func == touch))?;
    let Action::Script(line) = &m.rows[i].action else { return None };
    let nums: Vec<f64> = line.split_whitespace().filter_map(|w| w.parse().ok()).skip(1).collect();
    Some((i, nums.first().copied().unwrap_or(128.0), nums.get(1).copied().unwrap_or(100.0 / 3.0)))
}

/// Gives a jog on `deck` its touch from the key `touch`, with `ticks` a turn at `rpm`.
pub fn set_touch(m: &mut DjSugarMapping, jog: Key, touch: Key, deck: u8, ticks: f64, rpm: f64) {
    m.rows.retain(|r| {
        let t = func("Wheel touch");
        !(does(r).map(|d| Some(d.func)) == Some(t) && (Key::of(&r.midi) == jog || Key::of(&r.midi) == touch))
    });
    let line = format!("deck {} touch {ticks:.0} {rpm:.2}", deck.max(1));
    let mut row = Row::script(touch.midi(), &line);
    row.name = "JOG TOUCH".into();
    let mut up = row.clone();
    up.when = When::Release;
    m.rows.push(row);
    m.rows.push(up);
}

/// Whether a light on `key` follows what its plain-layer press does.
pub fn light_on(m: &DjSugarMapping, key: Key) -> bool {
    m.lights.iter().any(|l| Key::of(&l.midi) == key)
}

/// The control a light on `key` would follow: the deck's own one its plain-layer function shows.
pub fn light_control(m: &DjSugarMapping, key: Key) -> Option<String> {
    let row = rows_of(m, key, "").into_iter().find_map(|i| does(&m.rows[i]))?;
    let fun = &FUNCS[row.func];
    let c = fun.light?.replace("{n}", &format!("{:.0}", row.n));
    Some(format!("[Channel{}],{c}", row.deck.max(1)))
}

pub fn set_light(m: &mut DjSugarMapping, key: Key, on: bool) {
    m.lights.retain(|l| Key::of(&l.midi) != key);
    if let (true, Some(control)) = (on, light_control(m, key)) {
        let source = LightSource::Bind { control, min: 0.5, max: 1.0, on: 0x7F, off: 0x00 };
        m.lights.push(Light::new(key.midi(), source));
    }
}

/// A row's takeover: picks up (the default), or jumps.
pub fn jumps(r: &Row) -> bool {
    r.takeover.as_deref() == Some("jump")
}

/// Options of a bound row, by name; a script row has none.
pub fn has_option(r: &Row, name: &str) -> bool {
    matches!(&r.action, Action::Bind { options, .. } if options.iter().any(|o| o.eq_ignore_ascii_case(name)))
}

pub fn set_option(r: &mut Row, name: &str, on: bool) {
    if let Action::Bind { options, .. } = &mut r.action {
        options.retain(|o| !o.eq_ignore_ascii_case(name));
        if on {
            options.push(name.to_owned());
        }
    }
}

/// The trigger names, in the order offered.
pub const WHENS: [(When, &str); 5] = [
    (When::Press, "On press"),
    (When::Release, "On release"),
    (When::Tap, "Short press"),
    (When::Long, "Long press"),
    (When::Double, "Double press"),
];

/// Beat lengths offered for loops and jumps.
pub const BEATS: [f64; 10] = [0.125, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0];

/// Ticks a turn offered for vinyl wheels.
pub const TICKS: [f64; 6] = [128.0, 256.0, 512.0, 1024.0, 2048.0, 4096.0];

/// A beat length as the DJ reads it: "1/8", "4".
pub fn beats_label(b: f64) -> String {
    if b >= 1.0 { format!("{b:.0}") } else { format!("1/{:.0}", 1.0 / b) }
}

/// The plain controls a two-deck controller has, in the order the guided learning asks for them.
pub fn guided(decks: u8) -> Vec<(usize, u8, f64)> {
    let mut steps = Vec::new();
    let by = |l: &str| func(l).unwrap_or(0);
    for d in 1..=decks.max(1) {
        for l in ["Play / pause", "Cue", "Sync", "Headphones cue", "Load the picked track"] {
            steps.push((by(l), d, 0.0));
        }
        for n in 1..=4 {
            steps.push((by("Hot cue"), d, f64::from(n)));
        }
        steps.push((by("Loop"), d, 4.0));
        steps.push((by("Jog wheel: vinyl"), d, 25.0));
        steps.push((by("Wheel touch"), d, 0.0));
        for l in ["Tempo fader", "Volume", "Gain", "EQ high", "EQ mid", "EQ low", "Filter"] {
            steps.push((by(l), d, 0.0));
        }
    }
    for l in ["Crossfader", "Browse", "Main level", "Headphones mix", "Shift"] {
        steps.push((by(l), 0, 0.0));
    }
    steps
}

/// What a function on a deck is called: "Deck 1 · Hot cue 3".
pub fn title(fun: usize, deck: u8, n: f64) -> String {
    let f = &FUNCS[fun];
    let what = match f.arg {
        A::Cue => format!("{} {n:.0}", f.label),
        A::Beats => format!("{} {}", f.label, beats_label(n)),
        _ => f.label.to_owned(),
    };
    if f.deck { format!("Deck {deck} · {what}") } else { what }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_function_reads_back_as_itself() {
        for (i, fun) in FUNCS.iter().enumerate() {
            let deck = if fun.deck { 2 } else { 0 };
            let n = default_n(i);
            let row = Row::new(Midi::new(0x90, 1), action(i, deck, n));
            let back = does(&row).unwrap_or_else(|| panic!("{} reads back as nothing", fun.label));
            assert_eq!(FUNCS[back.func].pattern, fun.pattern, "{}", fun.label);
            assert_eq!(back.deck, deck, "{}", fun.label);
            if fun.arg != A::None {
                assert_eq!(back.n, n, "{}", fun.label);
            }
        }
    }

    #[test]
    fn a_learned_controller_gets_shift_a_vinyl_wheel_and_lights() {
        let mut m = DjSugarMapping::new("Test");
        let (play, jog, touch, shift) = (
            Key { status: 0x90, number: 0x0B },
            Key { status: 0xB0, number: 0x22 },
            Key { status: 0x90, number: 0x36 },
            Key { status: 0x90, number: 0x3F },
        );
        assign(&mut m, play, "", func("Play / pause").unwrap(), 1, 0.0);
        assign(&mut m, play, "shift", func("Back to the start").unwrap(), 1, 0.0);
        assign(&mut m, jog, "", func("Jog wheel: vinyl").unwrap(), 1, 25.0);
        set_touch(&mut m, jog, touch, 1, 2048.0, 100.0 / 3.0);
        assign(&mut m, shift, "", func("Shift").unwrap(), 0, 0.0);
        set_light(&mut m, play, true);
        assert_eq!(rows_of(&m, play, "shift").len(), 1);
        assert!(m.rows.iter().any(|r| r.steps && Key::of(&r.midi) == jog));
        assert_eq!(touch_of(&m, touch).map(|t| t.1), Some(2048.0));
        assert_eq!(m.variables.len(), 1);
        assert_eq!(m.lights.len(), 1);
        let kinds: Vec<(Key, Kind)> = controls(&m).into_iter().map(|c| (c.key, c.kind)).collect();
        assert!(kinds.contains(&(jog, Kind::Jog)) && !kinds.iter().any(|k| k.0 == touch), "{kinds:?}");
        swap(&mut m, play, shift);
        assert_eq!(rows_of(&m, shift, "shift").len(), 1, "the shift layer went with it");
        assert!(ed_shift(&m, play));
        swap(&mut m, play, shift);
        set_shift_latched(&mut m, shift, "", true);
        assert!(shift_latched(&m, shift));
        // Built for the controller, every line reads.
        let built = m.build(None, std::path::Path::new("."));
        assert!(!built.inputs.is_empty());
    }

    fn ed_shift(m: &DjSugarMapping, k: Key) -> bool {
        rows_of(m, k, "").iter().any(|&i| does(&m.rows[i]).is_some_and(|d| FUNCS[d.func].wants == W::Shift))
    }

    #[test]
    fn a_shipped_mapping_lays_out_its_decks() {
        let dir = djsugar_controllers::default_mappings_dir().unwrap();
        let k2 = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.to_string_lossy().contains("Xone K2 - 2") && p.to_string_lossy().ends_with(".djsugar-mapping"))
            .unwrap();
        let m = DjSugarMapping::read(&k2).unwrap();
        let cs = controls(&m);
        assert!(cs.iter().any(|c| c.deck == 1) && cs.iter().any(|c| c.deck == 2), "{cs:?}");
        assert!(cs.iter().any(|c| c.kind == Kind::Fader));
    }
}
