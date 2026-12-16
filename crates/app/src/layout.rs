//! Where each control of a controller sits, worked out from what its mapping says it does: decks at the sides with
//! their wheel, tempo fader, transport and pads, the mixer between them with a strip a channel. No data is shipped;
//! every mapping gets its own board.

use djsugar_controllers::format::{Action, DjSugarMapping, Row};

use crate::editor::{self as ed, Key, Kind};

/// What a control is on the controller, from its names and what it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Jog,
    Touch,
    Tempo,
    TempoButton,
    Volume,
    Crossfader,
    Gain,
    EqHigh,
    EqMid,
    EqLow,
    Filter,
    Pfl,
    Master,
    Head,
    Browse,
    Load,
    Shift,
    Play,
    Cue,
    Sync,
    Pad,
    PadMode,
    Loop,
    Fx,
    Other,
}

/// How a control is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Knob,
    Encoder,
    Fader,
    Jog,
    Pad,
    Button,
    /// A wheel's touch: part of the wheel, not drawn.
    Hidden,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub key: Key,
    /// The same physical control's other messages: shifted, in another mode, a fine half.
    pub also: Vec<Key>,
    /// What the controller calls it: "beat sync", "pad 1".
    pub name: String,
    pub role: Role,
    pub deck: u8,
    pub shape: Shape,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// A panel of the board: a deck's (1 to 4) or the mixer (0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panel {
    pub deck: u8,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub w: f32,
    pub h: f32,
    pub panels: Vec<Panel>,
    pub placed: Vec<Placed>,
}

/// What a row's action names, lower case: `[channel1],pfl`.
fn action_text(r: &Row) -> String {
    match &r.action {
        Action::Bind { control, .. } => control.to_lowercase(),
        Action::Js { function, group } => format!("{group},{function}").to_lowercase(),
        Action::Script(l) => l.to_lowercase(),
        Action::Nothing => String::new(),
    }
}

/// Everything a row says about its control, lower case.
fn text(r: &Row) -> String {
    let what = match &r.action {
        Action::Bind { control, .. } => control.clone(),
        Action::Js { function, group } => format!("{group},{function}"),
        Action::Script(l) => l.clone(),
        Action::Nothing => String::new(),
    };
    format!("{what} {} {} {}", r.description, r.name, r.original).to_lowercase()
}

fn has(t: &str, any: &[&str]) -> bool {
    any.iter().any(|w| t.contains(w))
}

/// What a control is, from one row's words: None when they don't say.
fn classify(t: &str, note: bool, bend: bool) -> Option<Role> {
    use Role as R;
    let wheel = has(t, &["jog", "wheel", "platter", "scratch"]);
    if wheel && has(t, &["touch"]) {
        return Some(R::Touch);
    }
    if has(t, &["crossfader", "xfader", "cross fader", "x-fader", "cross-fader"]) {
        // Its assign switches and curve are buttons and knobs of the mixer, not a second crossfader.
        let part = has(t, &["thru", "assign", "orientation", "curve", "reverse", "hamster", "contour", "side"]);
        return Some(if part || note { R::Other } else { R::Crossfader });
    }
    if has(t, &["shift"]) && note {
        return Some(R::Shift);
    }
    if note {
        let r = if wheel {
            R::Touch
        } else if has(t, &["loadselected", "load"]) && !has(t, &["unload"]) {
            R::Load
        } else if has(t, &["pfl", "headphone cue", "phones cue", "cue_headphone", "headcue"]) {
            R::Pfl
        } else if has(t, &["hotcue", "hot cue", "pad", "sampler", "roll", "slicer", "sample"]) {
            if has(t, &["mode", "bank", "page"]) { R::PadMode } else { R::Pad }
        } else if has(t, &["play"]) && !has(t, &["playlist", "display", "playposition"]) {
            R::Play
        } else if has(t, &["cue"]) && !has(t, &["cue mix", "cuemix"]) {
            R::Cue
        } else if has(t, &["sync"]) {
            R::Sync
        } else if has(t, &["rate_temp", "ratetemp", "pitch", "tempo", "nudge", "bend", "rate"]) {
            R::TempoButton
        } else if has(t, &["browse", "library", "movefocus", "maximize", "playlist", "movevertical", "back", "view"]) {
            R::Browse
        } else if has(t, &["loop", "beatjump", "jump"]) {
            R::Loop
        } else if has(t, &["effect", "fx"]) {
            R::Fx
        } else {
            return None;
        };
        return Some(r);
    }
    let r = if wheel {
        R::Jog
    } else if has(
        t,
        &[
            "headmix",
            "headgain",
            "headvolume",
            "head_",
            "headphone",
            "phones",
            "cue mix",
            "cuemix",
            "cue gain",
            "cue level",
            "booth",
        ],
    ) {
        R::Head
    } else if has(
        t,
        &[
            "[master],gain",
            "master gain",
            "master volume",
            "master level",
            "main gain",
            "main volume",
            "main level",
            "[master],volume",
        ],
    ) {
        R::Master
    } else if has(t, &["rate", "pitch", "tempo"]) && !has(t, &["rate_temp", "ratetemp"]) {
        R::Tempo
    } else if has(t, &["volume", "line fader", "linefader", "channel fader", "ch fader", "upfader"])
        && !has(t, &["sampler"])
    {
        R::Volume
    } else if has(t, &["equalizer", " eq", "eq ", "_eq", "eq_", "[eq", "filterhigh", "filtermid", "filterlow"]) {
        let word = |w: &str| t.split(|c: char| !c.is_ascii_alphanumeric()).any(|x| x == w);
        if has(t, &["parameter3", "high", "hi_", "treble"]) || word("hi") {
            R::EqHigh
        } else if has(t, &["parameter2", "mid"]) {
            R::EqMid
        } else {
            R::EqLow
        }
    } else if has(t, &["super1", "quickeffect", "filter"]) {
        R::Filter
    } else if has(t, &["pregain", "trim"]) || (has(t, &["gain"]) && has(t, &["[channel", "channel", "deck"])) {
        R::Gain
    } else if has(
        t,
        &["movevertical", "browse", "scroll", "selecttrack", "library", "playlist", "navigation", "select"],
    ) {
        R::Browse
    } else if has(t, &["effect", "fx", "meta", "super", "parameter", "dry", "wet"]) {
        R::Fx
    } else if has(t, &["loop", "beatjump"]) {
        R::Loop
    } else if bend {
        R::Tempo
    } else {
        return None;
    };
    Some(r)
}

/// The deck a row's words name: `[Channel2]`, `deck b`, `ch 2`, an effect unit's number.
fn deck_named(t: &str) -> Option<u8> {
    let t = &tidy(t);
    let digit_after = |pat: &str| -> Option<u8> {
        let i = t.find(pat)? + pat.len();
        let c = t[i..].trim_start_matches([' ', '_']).chars().next()?;
        c.to_digit(10).filter(|d| (1..=4).contains(d)).map(|d| d as u8)
    };
    if let Some(d) = digit_after("[channel") {
        return Some(d);
    }
    for pat in ["deck", "channel", "ch"] {
        let mut from = 0;
        while let Some(i) = t[from..].find(pat) {
            let at = from + i + pat.len();
            let rest = t[at..].trim_start_matches([' ', '_', '-']);
            let next = rest.chars().next();
            let ends = |n: usize| rest.chars().nth(n).is_none_or(|c| !c.is_ascii_alphanumeric());
            match next {
                Some(c @ '1'..='4') if ends(1) => return Some(c as u8 - b'0'),
                Some(c @ 'a'..='d') if pat == "deck" && ends(1) => return Some(c as u8 - b'a' + 1),
                _ => {}
            }
            from = at;
        }
    }
    digit_after("effectunit")
}

/// Words as one spelling: "(left)" is deck 1's, "pad 5(deck1)" a pad and its deck, "+shift" a word of its own.
fn tidy(desc: &str) -> String {
    let t = desc.to_lowercase().replace('(', " (").replace("+", " + ").replace(" + shift", " +shift");
    let t = t
        .replace("(left)", "(deck1)")
        .replace("(right)", "(deck2)")
        .replace("deck 1", "deck1")
        .replace("deck 2", "deck2");
    t.replace("deck 3", "deck3").replace("deck 4", "deck4")
}

/// The physical control a message comes from, by its description with the shift, the mode and the gesture taken
/// out: "pad 1 +shift (deck1) - press - …" and "pad 1 (deck1) beat loop mode" are both "pad 1 (deck1)".
fn physical(desc: &str) -> Option<String> {
    let t = tidy(desc);
    let t = t.split(" - ").next().unwrap_or("");
    let mut words: Vec<&str> = t.split_whitespace().collect();
    // A mode is named by the words before "mode", and what follows it.
    while let Some(i) = words.iter().position(|w| *w == "mode") {
        let from = words[..i]
            .iter()
            .rposition(|w| w.contains(')'))
            .map_or(i.saturating_sub(2), |p| p + 1)
            .max(i.saturating_sub(3));
        let to = if matches!(words.get(i + 1), Some(&"on" | &"off")) { i + 2 } else { i + 1 };
        words.drain(from..to);
    }
    let drop = [
        "+shift",
        "shift+",
        "+",
        "shift",
        "shifted",
        "(shift)",
        "(shifted)",
        "long",
        "short",
        "press",
        "pressed",
        "release",
        "released",
        "msb",
        "lsb",
    ];
    let kept: Vec<&str> = words.into_iter().filter(|w| !drop.contains(w)).collect();
    let name = kept.join(" ");
    // A name of nothing but its deck says nothing.
    let bare = name.replace(|c: char| !c.is_ascii_alphabetic(), "").replace("deck", "").replace("ch", "");
    (bare.len() >= 2).then_some(name)
}

impl Placed {
    /// Its name to draw: what the controller calls it, without the deck its panel already says.
    pub fn label(&self) -> String {
        let mut n = self.name.clone();
        for d in ["(deck1)", "(deck2)", "(deck3)", "(deck4)", "(ch1)", "(ch2)", "(ch3)", "(ch4)"] {
            n = n.replace(d, "");
        }
        let n = n.trim().trim_end_matches(['-', ':']).trim();
        if !n.is_empty() && n.len() <= 22 {
            let mut c = n.chars();
            return c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
        }
        match self.role {
            Role::Jog => "Jog",
            Role::Touch => "Touch",
            Role::Tempo => "Tempo",
            Role::TempoButton => "Tempo",
            Role::Volume => "Volume",
            Role::Crossfader => "Crossfader",
            Role::Gain => "Trim",
            Role::EqHigh => "High",
            Role::EqMid => "Mid",
            Role::EqLow => "Low",
            Role::Filter => "Filter",
            Role::Pfl => "Cue",
            Role::Master => "Master",
            Role::Head => "Phones",
            Role::Browse => "Browse",
            Role::Load => "Load",
            Role::Shift => "Shift",
            Role::Play => "Play",
            Role::Cue => "Cue",
            Role::Sync => "Sync",
            Role::Pad => "Pad",
            Role::PadMode => "Mode",
            Role::Loop => "Loop",
            Role::Fx => "FX",
            Role::Other => "",
        }
        .to_owned()
    }
}

/// A control's role and deck, from all its rows, the plain layer's first.
fn read(m: &DjSugarMapping, c: &ed::Control) -> (Role, u8) {
    let mut rows: Vec<&Row> = m.rows.iter().filter(|r| Key::of(&r.midi) == c.key).collect();
    rows.sort_by_key(|r| !r.layer.is_empty());
    let note = c.key.is_note();
    let bend = c.key.status & 0xF0 == 0xE0;
    let mut role = None;
    let mut deck = None;
    for r in &rows {
        let t = text(r);
        role = role.or_else(|| classify(&t, note, bend));
        deck = deck.or_else(|| deck_named(&t));
        if role.is_some() && deck.is_some() {
            break;
        }
    }
    let role = role.unwrap_or(match c.kind {
        Kind::Jog => Role::Jog,
        Kind::Fader => Role::Volume,
        Kind::Pad => Role::Pad,
        _ => Role::Other,
    });
    let deck = match role {
        Role::Crossfader | Role::Master | Role::Head | Role::Browse => 0,
        _ => deck.unwrap_or(c.deck),
    };
    (role, deck)
}

const DECK_W: f32 = 300.0;
const STRIP_W: f32 = 62.0;
const CENTRE_W: f32 = 84.0;
const GAP: f32 = 12.0;
const KNOB: (f32, f32) = (46.0, 56.0);
const BUTTON: (f32, f32) = (60.0, 32.0);

/// Lays `items` out left to right from (x, y) within `w`, wrapping; the height taken.
fn flow(out: &mut Vec<Placed>, items: &[(Key, Role, u8, Shape)], x: f32, y: f32, w: f32) -> f32 {
    let (mut cx, mut cy, mut row_h) = (x, y, 0.0f32);
    for &(key, role, deck, shape) in items {
        let (iw, ih) = match shape {
            Shape::Knob | Shape::Encoder => KNOB,
            Shape::Fader => (40.0, 110.0),
            Shape::Jog => (120.0, 136.0),
            Shape::Pad => (48.0, 48.0),
            _ => BUTTON,
        };
        // What is wider than the room is drawn smaller.
        let (iw, ih) = if iw > w { (w, ih * w / iw) } else { (iw, ih) };
        if cx + iw > x + w + 0.5 && cx > x {
            cx = x;
            cy += row_h + 4.0;
            row_h = 0.0;
        }
        out.push(Placed { also: Vec::new(), name: String::new(), key, role, deck, shape, x: cx, y: cy, w: iw, h: ih });
        cx += iw + 4.0;
        row_h = row_h.max(ih);
    }
    if items.is_empty() { 0.0 } else { cy + row_h - y + 6.0 }
}

fn shape_of(role: Role, kind: Kind) -> Shape {
    match role {
        Role::Jog => Shape::Jog,
        Role::Tempo | Role::Volume | Role::Crossfader => Shape::Fader,
        Role::Gain | Role::EqHigh | Role::EqMid | Role::EqLow | Role::Filter | Role::Master | Role::Head => Shape::Knob,
        Role::Pad => Shape::Pad,
        Role::Touch => Shape::Button,
        _ => match kind {
            Kind::Knob => Shape::Knob,
            Kind::Encoder => Shape::Encoder,
            Kind::Fader => Shape::Fader,
            Kind::Jog => Shape::Jog,
            Kind::Pad => Shape::Pad,
            Kind::Button => Shape::Button,
        },
    }
}

/// The board of a mapping's controller.
pub fn board(m: &DjSugarMapping) -> Board {
    let cs = ed::controls(m);
    let read: Vec<(Key, Role, u8, Shape)> = cs
        .iter()
        .map(|c| {
            let (role, deck) = read(m, c);
            let shape = match (role, c.key.is_note()) {
                (Role::Browse, false) => Shape::Encoder,
                (_, true) if !matches!(role, Role::Pad) => Shape::Button,
                _ => shape_of(role, c.kind),
            };
            (c.key, role, deck, shape)
        })
        .collect();
    // One entry a physical control: its messages gathered, read by the one with no shift or mode in it.
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (i, c) in cs.iter().enumerate() {
        let desc = m
            .rows
            .iter()
            .find(|r| Key::of(&r.midi) == c.key && !r.description.is_empty())
            .map(|r| r.description.as_str());
        let id = match (read[i].1, desc.and_then(physical)) {
            (Role::Jog, _) => format!("jog {}", read[i].2),
            (Role::Touch, _) => format!("touch {} {:?}", read[i].2, c.key),
            (_, Some(p)) => format!("{p} @{}", read[i].2),
            (_, None) => format!("{:?}", c.key),
        };
        match groups.iter_mut().find(|g| g.0 == id) {
            Some(g) => g.1.push(i),
            None => groups.push((id, vec![i])),
        }
    }
    let plain = |i: usize| {
        let d = m
            .rows
            .iter()
            .find(|r| Key::of(&r.midi) == cs[i].key)
            .map(|r| r.description.to_lowercase())
            .unwrap_or_default();
        has(&d, &["shift", "mode", "long", "lsb"])
    };
    let mut also: Vec<(Key, Vec<Key>, String)> = Vec::new();
    let read: Vec<(Key, Role, u8, Shape)> = groups
        .iter()
        .map(|(id, members)| {
            let lead = members.iter().copied().find(|&i| !plain(i)).unwrap_or(members[0]);
            let mut r = read[lead];
            // The physical name says what it is before its rows do: a pad's shifted message is still a pad.
            let note = r.0.is_note();
            let words = m.rows.iter().find(|x| Key::of(&x.midi) == r.0).map(action_text).unwrap_or_default();
            let id = id.split(" @").next().unwrap_or(id);
            let named = if id.starts_with("Key") { words } else { format!("{id} {words}") };
            if let Some(role) = classify(&named, note, r.0.status & 0xF0 == 0xE0)
                && !(role == Role::Shift && members.len() > 1)
                && r.1 != Role::Jog
            {
                r.1 = role;
                r.3 = match (role, note) {
                    (Role::Browse, false) => Shape::Encoder,
                    (Role::Pad, _) => Shape::Pad,
                    (_, true) => Shape::Button,
                    _ => shape_of(role, cs[lead].kind),
                };
            }
            let name = if id.starts_with("Key") || id.starts_with("jog") || id.starts_with("touch") {
                String::new()
            } else {
                id.split(" @").next().unwrap_or_default().to_owned()
            };
            also.push((r.0, members.iter().filter(|&&i| i != lead).map(|&i| cs[i].key).collect(), name));
            r
        })
        .collect();
    // Decks 3 and 4 played by deck 1's and 2's controls, on another channel: one physical control with its
    // layer's message, as on a two-wheel, four-deck controller.
    let mut read = read;
    for (upper, lower) in [(3u8, 1u8), (4, 2)] {
        let ups: Vec<usize> = (0..read.len())
            .filter(|&i| {
                read[i].2 == upper
                    && !matches!(
                        read[i].1,
                        Role::Volume
                            | Role::Gain
                            | Role::EqHigh
                            | Role::EqMid
                            | Role::EqLow
                            | Role::Filter
                            | Role::Pfl
                            | Role::Load
                    )
            })
            .collect();
        let twin = |i: usize| {
            let (k, role) = (read[i].0, read[i].1);
            (0..read.len()).find(|&j| {
                read[j].2 == lower
                    && read[j].0.status & 0xF0 == k.status & 0xF0
                    && read[j].0.number == k.number
                    && read[j].1 == role
            })
        };
        let matched = ups.iter().filter(|&&i| twin(i).is_some()).count();
        if ups.is_empty() || matched * 10 < ups.len() * 7 {
            continue;
        }
        let mut gone = Vec::new();
        for &i in &ups {
            if let Some(j) = twin(i) {
                let (lead, up) = (read[j].0, read[i].0);
                let extra: Vec<Key> = also.iter().find(|a| a.0 == up).map(|a| a.1.clone()).unwrap_or_default();
                if let Some(a) = also.iter_mut().find(|a| a.0 == lead) {
                    a.1.push(up);
                    a.1.extend(extra);
                }
                gone.push(up);
            }
        }
        // What has no twin stays on the deck it names, beside its twin's.
        for r in read.iter_mut().filter(|r| r.2 == upper && !gone.contains(&r.0)) {
            if !matches!(
                r.1,
                Role::Volume
                    | Role::Gain
                    | Role::EqHigh
                    | Role::EqMid
                    | Role::EqLow
                    | Role::Filter
                    | Role::Pfl
                    | Role::Load
            ) {
                r.2 = lower;
            }
        }
        read.retain(|r| !gone.contains(&r.0));
        also.retain(|a| !gone.contains(&a.0));
    }
    let in_mixer = |role: Role, deck: u8| {
        matches!(
            role,
            Role::Volume
                | Role::Gain
                | Role::EqHigh
                | Role::EqMid
                | Role::EqLow
                | Role::Filter
                | Role::Pfl
                | Role::Load
        ) || deck == 0
    };
    let mut decks: Vec<u8> = read.iter().filter(|r| !in_mixer(r.1, r.2)).map(|r| r.2.clamp(1, 4)).collect();
    decks.sort_unstable();
    decks.dedup();
    let mut strips: Vec<u8> =
        read.iter().filter(|r| in_mixer(r.1, r.2) && r.2 > 0 && r.1 != Role::Load).map(|r| r.2.clamp(1, 4)).collect();
    strips.sort_unstable();
    strips.dedup();
    let order = |d: &u8| [3u8, 1, 2, 4].iter().position(|x| x == d).unwrap_or(0);
    strips.sort_by_key(order);
    let mixer = read.iter().any(|r| in_mixer(r.1, r.2));

    let mut b = Board::default();
    let mut x = 0.0;
    let mut panels: Vec<(u8, f32, f32)> = Vec::new();
    let left: Vec<u8> = [3u8, 1].into_iter().filter(|d| decks.contains(d)).collect();
    let right: Vec<u8> = [2u8, 4].into_iter().filter(|d| decks.contains(d)).collect();
    for &d in &left {
        let h = deck_panel(&mut b.placed, &read, d, x);
        panels.push((d, x, h));
        x += DECK_W + GAP;
    }
    if mixer {
        let (w, h) = mixer_panel(&mut b.placed, &read, &strips, x, &in_mixer);
        panels.push((0, x, h));
        x += w + GAP;
    }
    for &d in &right {
        let h = deck_panel(&mut b.placed, &read, d, x);
        panels.push((d, x, h));
        x += DECK_W + GAP;
    }
    let h = panels.iter().map(|p| p.2).fold(120.0, f32::max);
    b.panels = panels
        .iter()
        .map(|&(deck, px, _)| {
            let w = if deck == 0 { mixer_w(&strips) } else { DECK_W };
            Panel { deck, x: px, y: 0.0, w, h }
        })
        .collect();
    for p in &mut b.placed {
        if let Some((_, a, n)) = also.iter().find(|a| a.0 == p.key) {
            p.also.clone_from(a);
            p.name.clone_from(n);
        }
    }
    b.w = (x - GAP).max(1.0);
    b.h = h;
    b
}

fn mixer_w(strips: &[u8]) -> f32 {
    (strips.len() as f32 * STRIP_W + CENTRE_W).max(180.0)
}

/// A deck's panel at `x`: what is on top, then its wheel and tempo fader, then its transport and pads. Its height.
fn deck_panel(out: &mut Vec<Placed>, all: &[(Key, Role, u8, Shape)], d: u8, x: f32) -> f32 {
    let mine: Vec<(Key, Role, u8, Shape)> = all.iter().filter(|r| r.2.clamp(1, 4) == d && r.2 != 0).copied().collect();
    let pick = |roles: &[Role]| mine.iter().filter(|r| roles.contains(&r.1)).copied().collect::<Vec<_>>();
    let keep = |roles: &[Role]| {
        let mixer =
            [Role::Volume, Role::Gain, Role::EqHigh, Role::EqMid, Role::EqLow, Role::Filter, Role::Pfl, Role::Load];
        mine.iter().filter(|r| roles.contains(&r.1) && !mixer.contains(&r.1)).copied().collect::<Vec<_>>()
    };
    let pad = 10.0;
    let inner = DECK_W - 2.0 * pad;
    let mut y = 26.0;
    // On top: effects, loops and all the deck's other knobs before its buttons.
    let mut top = keep(&[Role::Fx, Role::Loop, Role::Other, Role::TempoButton]);
    top.sort_by_key(|r| (r.3 != Shape::Knob && r.3 != Shape::Encoder, r.1 as u8));
    y += flow(out, &top, x + pad, y, inner);
    let jogs = pick(&[Role::Jog]);
    let tempo = pick(&[Role::Tempo]);
    let touches = pick(&[Role::Touch]);
    if !jogs.is_empty() || !tempo.is_empty() {
        let mid = 190.0;
        let tw = 44.0 * tempo.len() as f32;
        let jw = inner - tw - if tempo.is_empty() { 0.0 } else { 8.0 };
        for (n, j) in jogs.iter().enumerate() {
            let w = jw / jogs.len() as f32;
            let dia = w.min(mid);
            out.push(Placed {
                also: Vec::new(),
                name: String::new(),
                key: j.0,
                role: j.1,
                deck: d,
                shape: Shape::Jog,
                x: x + pad + n as f32 * w + (w - dia) / 2.0,
                y,
                w: dia,
                h: mid,
            });
        }
        for (n, t) in tempo.iter().enumerate() {
            out.push(Placed {
                also: Vec::new(),
                name: String::new(),
                key: t.0,
                role: t.1,
                deck: d,
                shape: Shape::Fader,
                x: x + DECK_W - pad - tw + n as f32 * 44.0,
                y,
                w: 40.0,
                h: mid,
            });
        }
        // A wheel's touch is the wheel; without one, its buttons go after it.
        let wheel = out.iter().rev().find(|p| p.shape == Shape::Jog && p.deck == d).cloned();
        y += mid + 8.0;
        match wheel {
            Some(j) => out.extend(touches.iter().map(|t| Placed {
                also: Vec::new(),
                name: String::new(),
                key: t.0,
                role: t.1,
                deck: d,
                shape: Shape::Hidden,
                ..j
            })),
            None => y += flow(out, &touches, x + pad, y, inner),
        }
    } else if !touches.is_empty() {
        y += flow(out, &touches, x + pad, y, inner);
    }
    // The transport down the left, the pads to its right under their mode buttons.
    let mut transport = pick(&[Role::Shift, Role::Sync, Role::Cue, Role::Play]);
    transport.sort_by_key(|r| [Role::Shift, Role::Sync, Role::Cue, Role::Play].iter().position(|x| *x == r.1));
    let tcol = if transport.is_empty() { 0.0 } else { 66.0 };
    let mut th = 0.0;
    for t in &transport {
        out.push(Placed {
            also: Vec::new(),
            name: String::new(),
            key: t.0,
            role: t.1,
            deck: d,
            shape: Shape::Button,
            x: x + pad,
            y: y + th,
            w: 60.0,
            h: 34.0,
        });
        th += 38.0;
    }
    let px = x + pad + tcol;
    let pw = inner - tcol;
    let modes = pick(&[Role::PadMode]);
    let mh = if modes.is_empty() {
        0.0
    } else {
        let per = ((pw + 4.0) / 52.0).floor().max(1.0) as usize;
        for (n, m) in modes.iter().enumerate() {
            let (c, r) = (n % per, n / per);
            out.push(Placed {
                also: Vec::new(),
                name: String::new(),
                key: m.0,
                role: m.1,
                deck: d,
                shape: Shape::Button,
                x: px + c as f32 * 52.0,
                y: y + r as f32 * 28.0,
                w: 48.0,
                h: 24.0,
            });
        }
        modes.len().div_ceil(per) as f32 * 28.0 + 4.0
    };
    let pads = pick(&[Role::Pad]);
    let ph = if pads.is_empty() {
        0.0
    } else {
        let cols = (pads.len().div_ceil(2)).clamp(4, 8).min(pads.len());
        let cell = (pw / cols as f32).min(54.0);
        for (n, p) in pads.iter().enumerate() {
            let (c, r) = (n % cols, n / cols);
            out.push(Placed {
                also: Vec::new(),
                name: String::new(),
                key: p.0,
                role: p.1,
                deck: d,
                shape: Shape::Pad,
                x: px + c as f32 * cell,
                y: y + mh + r as f32 * cell,
                w: cell - 4.0,
                h: cell - 4.0,
            });
        }
        pads.len().div_ceil(cols) as f32 * cell
    };
    y += th.max(mh + ph);
    // What is left: shift without a transport beside it, a deck's mixer controls with no mixer to go in.
    let placed: Vec<Key> = out.iter().map(|p| p.key).collect();
    let rest: Vec<(Key, Role, u8, Shape)> = mine
        .iter()
        .filter(|r| {
            !placed.contains(&r.0)
                && !matches!(
                    r.1,
                    Role::Volume
                        | Role::Gain
                        | Role::EqHigh
                        | Role::EqMid
                        | Role::EqLow
                        | Role::Filter
                        | Role::Pfl
                        | Role::Load
                )
        })
        .copied()
        .collect();
    y += flow(out, &rest, x + pad, y + 4.0, inner);
    y + pad
}

/// The mixer at `x`: browse on top, a strip a channel, its own knobs between them, the crossfader at the foot.
fn mixer_panel(
    out: &mut Vec<Placed>,
    all: &[(Key, Role, u8, Shape)],
    strips: &[u8],
    x: f32,
    in_mixer: &dyn Fn(Role, u8) -> bool,
) -> (f32, f32) {
    let w = mixer_w(strips);
    let mine: Vec<(Key, Role, u8, Shape)> = all.iter().filter(|r| in_mixer(r.1, r.2)).copied().collect();
    let mut y = 26.0;
    // Browse in the middle of the top, each deck's load at its side.
    let browse: Vec<_> = mine.iter().filter(|r| r.1 == Role::Browse).copied().collect();
    let loads: Vec<_> = mine.iter().filter(|r| r.1 == Role::Load).copied().collect();
    let left_loads: Vec<_> = loads.iter().filter(|r| r.2 == 1 || r.2 == 3).copied().collect();
    let right_loads: Vec<_> = loads.iter().filter(|r| !(r.2 == 1 || r.2 == 3)).copied().collect();
    let mut top_h: f32 = 0.0;
    for (n, l) in left_loads.iter().enumerate() {
        out.push(Placed {
            also: Vec::new(),
            name: String::new(),
            key: l.0,
            role: l.1,
            deck: l.2,
            shape: Shape::Button,
            x: x + 8.0,
            y: y + n as f32 * 30.0,
            w: 50.0,
            h: 26.0,
        });
        top_h = top_h.max((n + 1) as f32 * 30.0);
    }
    for (n, l) in right_loads.iter().enumerate() {
        out.push(Placed {
            also: Vec::new(),
            name: String::new(),
            key: l.0,
            role: l.1,
            deck: l.2,
            shape: Shape::Button,
            x: x + w - 58.0,
            y: y + n as f32 * 30.0,
            w: 50.0,
            h: 26.0,
        });
        top_h = top_h.max((n + 1) as f32 * 30.0);
    }
    let bw = w - 2.0 * 62.0;
    let bx = x + 62.0;
    let need = browse.iter().map(|b| if b.3 == Shape::Button { BUTTON.0 + 4.0 } else { KNOB.0 + 4.0 }).sum::<f32>();
    let room = bw.max(KNOB.0);
    top_h = top_h.max(flow(out, &browse, bx + ((room - need) / 2.0).max(0.0), y, room));
    y += top_h + 4.0;
    // The strips: channels 3 and 1 left of the centre, 2 and 4 right of it.
    let mut sx = x + (w - (strips.len() as f32 * STRIP_W + CENTRE_W)) / 2.0;
    let mut strip_h: f32 = 0.0;
    let mut centre_x = sx;
    for (n, &d) in strips.iter().enumerate() {
        if n == strips.iter().filter(|s| **s == 1 || **s == 3).count() {
            centre_x = sx;
            sx += CENTRE_W;
        }
        let mut cy = y;
        for role in [Role::Gain, Role::EqHigh, Role::EqMid, Role::EqLow, Role::Filter] {
            for r in mine.iter().filter(|r| r.1 == role && r.2 == d) {
                out.push(Placed {
                    also: Vec::new(),
                    name: String::new(),
                    key: r.0,
                    role,
                    deck: d,
                    shape: Shape::Knob,
                    x: sx + (STRIP_W - KNOB.0) / 2.0,
                    y: cy,
                    w: KNOB.0,
                    h: KNOB.1 - 4.0,
                });
                cy += KNOB.1 - 4.0;
            }
        }
        for r in mine.iter().filter(|r| r.1 == Role::Pfl && r.2 == d) {
            out.push(Placed {
                also: Vec::new(),
                name: String::new(),
                key: r.0,
                role: r.1,
                deck: d,
                shape: Shape::Button,
                x: sx + 5.0,
                y: cy + 2.0,
                w: STRIP_W - 10.0,
                h: 26.0,
            });
            cy += 30.0;
        }
        for r in mine.iter().filter(|r| r.1 == Role::Volume && r.2 == d) {
            out.push(Placed {
                also: Vec::new(),
                name: String::new(),
                key: r.0,
                role: r.1,
                deck: d,
                shape: Shape::Fader,
                x: sx + (STRIP_W - 40.0) / 2.0,
                y: cy + 4.0,
                w: 40.0,
                h: 120.0,
            });
            cy += 126.0;
        }
        strip_h = strip_h.max(cy - y);
        sx += STRIP_W;
    }
    if strips.iter().all(|s| *s == 1 || *s == 3) {
        centre_x = sx;
    }
    // The centre column: master and headphones, then the mixer's other controls.
    let placed: Vec<Key> = out.iter().map(|p| p.key).collect();
    let mut centre: Vec<_> =
        mine.iter().filter(|r| !placed.contains(&r.0) && r.1 != Role::Crossfader).copied().collect();
    centre.sort_by_key(|r| (!matches!(r.1, Role::Master | Role::Head), r.3 != Shape::Knob, r.1 as u8));
    let (cx, cw) = if strips.is_empty() { (x + 10.0, w - 20.0) } else { (centre_x, CENTRE_W) };
    let ch = flow(out, &centre, cx, y, cw);
    y += strip_h.max(ch) + 6.0;
    for r in mine.iter().filter(|r| r.1 == Role::Crossfader) {
        let fw = (w - 40.0).min(180.0);
        out.push(Placed {
            also: Vec::new(),
            name: String::new(),
            key: r.0,
            role: r.1,
            deck: 0,
            shape: Shape::Fader,
            x: x + (w - fw) / 2.0,
            y,
            w: fw,
            h: 40.0,
        });
        y += 44.0;
    }
    (w, y + 10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlap(a: &Placed, b: &Placed) -> bool {
        a.x < b.x + b.w - 0.5 && b.x < a.x + a.w - 0.5 && a.y < b.y + b.h - 0.5 && b.y < a.y + a.h - 0.5
    }

    /// Every shipped controller gets a board: each control on it once, inside its panel, none over another.
    #[test]
    fn every_shipped_controller_is_laid_out() {
        let dir = djsugar_controllers::default_mappings_dir().unwrap();
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
        files.sort();
        let mut n = 0;
        let mut faults = Vec::new();
        for f in files {
            let name = f.file_name().unwrap().to_string_lossy().into_owned();
            let m = if name.ends_with(".midi.xml") {
                match djsugar_controllers::Mapping::load(&f) {
                    Ok(s) => DjSugarMapping::from_stock(&s),
                    Err(_) => continue,
                }
            } else if name.ends_with(".djsugar-mapping") {
                DjSugarMapping::read(&f).unwrap()
            } else {
                continue;
            };
            n += 1;
            let b = board(&m);
            let cs = ed::controls(&m);
            let mut keys: Vec<Key> =
                b.placed.iter().flat_map(|p| std::iter::once(p.key).chain(p.also.iter().copied())).collect();
            keys.sort();
            let n_keys = keys.len();
            keys.dedup();
            if keys.len() != cs.len() || n_keys != cs.len() {
                faults.push(format!("{name}: {n_keys} messages placed for {} controls", cs.len()));
            }
            let shown: Vec<&Placed> = b.placed.iter().filter(|p| p.shape != Shape::Hidden).collect();
            for (i, a) in shown.iter().enumerate() {
                if a.x < -0.5 || a.y < -0.5 || a.x + a.w > b.w + 0.5 || a.y + a.h > b.h + 0.5 {
                    faults.push(format!("{name}: {:?} off the board", a.role));
                }
                if let Some(o) = shown[i + 1..].iter().find(|o| overlap(a, o)) {
                    faults.push(format!("{name}: {a:?} over {o:?}"));
                }
            }
        }
        assert!(n > 200, "only {n} mappings");
        assert!(faults.is_empty(), "{} faults of {n}:\n{}", faults.len(), faults[..faults.len().min(40)].join("\n"));
    }

    /// Prints how many controls of each shipped controller were placed by what they are, not as "other".
    #[test]
    #[ignore = "a report"]
    fn report() {
        let dir = djsugar_controllers::default_mappings_dir().unwrap();
        let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files.iter().filter(|f| f.to_string_lossy().ends_with(".midi.xml")) {
            let Ok(s) = djsugar_controllers::Mapping::load(f) else { continue };
            let m = DjSugarMapping::from_stock(&s);
            let b = board(&m);
            let other = b.placed.iter().filter(|p| p.role == Role::Other).count();
            let want = std::env::var("LAYOUT_SHOW").unwrap_or_default();
            println!(
                "{other:4} / {:4} other ({} msgs)  {}",
                b.placed.len(),
                b.placed.iter().map(|p| 1 + p.also.len()).sum::<usize>(),
                f.file_name().unwrap().to_string_lossy()
            );
            if !want.is_empty() && f.to_string_lossy().contains(&want) {
                for p in &b.placed {
                    let c = m.rows.iter().find(|r| Key::of(&r.midi) == p.key).map(text).unwrap_or_default();
                    println!(
                        "   d{} {:?} {:?} {:.0},{:.0}  {}",
                        p.deck,
                        p.role,
                        p.shape,
                        p.x,
                        p.y,
                        &c[..c.len().min(70)]
                    );
                }
            }
        }
    }

    #[test]
    fn words_say_what_a_control_is() {
        assert_eq!(classify("[channel1],volume channel 1 line fader", false, false), Some(Role::Volume));
        assert_eq!(classify("[master],headgain cue gain knob", false, false), Some(Role::Head));
        assert_eq!(classify("[channel1],airplus.wheeltouchda jog wheel touch deck a", true, false), Some(Role::Touch));
        assert_eq!(classify("[channel1],hotcue_1_activate", true, false), Some(Role::Pad));
        assert_eq!(classify("[channel1],pfl pfl button", true, false), Some(Role::Pfl));
        assert_eq!(
            classify("[equalizerrack1_[channel1]_effect1],parameter3 [high_eq]high_eq", false, false),
            Some(Role::EqHigh)
        );
        assert_eq!(deck_named("jog wheel touch deck b"), Some(2));
        assert_eq!(deck_named("[equalizerrack1_[channel2]_effect1],parameter1"), Some(2));
        assert_eq!(deck_named("channel 1 line fader"), Some(1));
        assert_eq!(deck_named("[master],crossfader"), None);
        assert_eq!(physical("pad 1 +shift (deck1) - press - x").as_deref(), Some("pad 1 (deck1)"));
        assert_eq!(physical("pad 1 (deck1) beat loop mode - press - 1/4").as_deref(), Some("pad 1 (deck1)"));
        assert_eq!(physical("tempo (deck1) - fader - tempo lsb").as_deref(), Some("tempo (deck1)"));
        assert_eq!(physical("shift (deck1)"), None);
        assert_eq!(physical("play/pause +shift (deck2) - press").as_deref(), Some("play/pause (deck2)"));
    }
}
