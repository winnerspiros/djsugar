//! The stage's picker for everything that can be placed, by shelf or typed search, and the pages of a placed
//! speaker, pair of headphones, piece of DJ gear or microphone: what it is tied to, live, and its settings.

use djsugar_engine::Role;
use sugar_layout::Rect;
use sugar_ui::Painter;

use super::edit::{Act, FX, act_chip, row, theme_centred};
use super::{AMBER, LABEL, SOFT, TOUCH, panel};
use crate::lights::room::{self, Bind, Cat, Gear, Job, Kind, Layout};
use crate::lights::spots::{Obj, Thing};
use crate::state::{Key, State};
use crate::video::out::screen::Kind as ScreenKind;

/// The kinds the picker shows now: every one the typed words find, or the shelf's own.
fn shown(shelf: Cat, query: &str) -> Vec<Kind> {
    let q = query.trim();
    Kind::ALL.iter().copied().filter(|k| if q.is_empty() { k.cat() == shelf } else { k.found_by(q) }).collect()
}

/// The output pairs the app plays, by mix and pair.
fn outs(s: &State) -> Vec<(Role, u16)> {
    s.outs.iter().map(|o| (o.role, o.pair)).collect()
}

fn out_index(s: &State, role: Role, pair: u16) -> Option<usize> {
    s.outs.iter().position(|o| o.role == role && o.pair == pair)
}

fn controllers(s: &State) -> Vec<String> {
    s.desk.as_ref().map(|d| d.ports().into_iter().map(|p| p.0).collect()).unwrap_or_default()
}

fn deck_group(d: u8) -> String {
    format!("[Channel{}]", d + 1)
}

/// What a binding is called on its page.
fn bind_label(b: &Bind) -> String {
    match b {
        Bind::None => "Not tied to anything".into(),
        Bind::Out { role, pair, side } => {
            let mix = match role {
                Role::Master => "Main mix",
                Role::Headphones => "Cue",
                Role::Booth => "Booth",
                Role::Sampler => "Sampler",
                _ => "Deck out",
            };
            format!("{mix} · ch {}-{} · {}", pair * 2 + 1, pair * 2 + 2, side.label())
        }
        Bind::Deck(d) => format!("Deck {}", d + 1),
        Bind::Controller(p) => format!("Controller {p}"),
        Bind::Input(0) => "Microphone input".into(),
        Bind::Input(i) => format!("Aux input {i}"),
    }
}

impl State {
    /// A press in the picker or on a piece of gear's pages.
    pub(super) fn room_act(&mut self, a: Act) {
        let o = self.lights.menu.map(|m| m.obj).or(self.lights.sel);
        let gi = match o {
            Some(Obj::Gear(i)) => Some(usize::from(i)),
            _ => None,
        };
        match a {
            Act::Shelf(n) => {
                self.lights.shelf = Cat::ALL[usize::from(n) % Cat::ALL.len()];
                self.lights.query.clear();
            }
            Act::AddScreen(n) => {
                let kind = ScreenKind::ALL[usize::from(n) % ScreenKind::ALL.len()];
                let i = super::screens::add(kind);
                self.lights.adding_at = None;
                self.lights.select(Some(Obj::Screen(i as u16)));
            }
            Act::AddGear(n) => {
                let Some(&kind) = Kind::ALL.get(usize::from(n)) else { return };
                let at = self.adding_floor().unwrap_or([0.0, 0.0, 0.0]);
                let l = &mut self.lights;
                l.mark_stage();
                let name = room::fresh_name(&l.room, kind);
                l.room.push(Gear::new(kind, &name, [at[0], kind.height(), at[2]]));
                l.adding_at = None;
                l.query.clear();
                l.select(Some(Obj::Gear((l.room.len() - 1) as u16)));
                l.keep_stage();
            }
            Act::Layout(n) => {
                let l = &mut self.lights;
                l.mark_stage();
                let placed = Layout::ALL[usize::from(n) % Layout::ALL.len()].gear(l.venue().size);
                l.room.extend(placed);
                l.adding_at = None;
                l.keep_stage();
                self.hold_speakers();
            }
            Act::Bind(d) => {
                let (outs, ctls) = (outs(self), controllers(self));
                let Some(g) = gi.and_then(|i| self.lights.room.get_mut(i)) else { return };
                g.bind = room::next_bind(g, &outs, &ctls, i32::from(d));
                self.lights.keep_stage();
                self.hold_speakers();
            }
            Act::Knob(k, d) => {
                let Some(g) = gi.and_then(|i| self.lights.room.get_mut(i)) else { return };
                let Some(&knob) = room::knobs(g.kind).get(usize::from(k)) else { return };
                g.tune.step(knob, d);
                self.lights.keep_stage();
                self.hold_speakers();
            }
            Act::Flip | Act::Limit => {
                let Some(g) = gi.and_then(|i| self.lights.room.get_mut(i)) else { return };
                if a == Act::Flip {
                    g.tune.flipped = !g.tune.flipped;
                } else {
                    g.tune.limiter = !g.tune.limiter;
                }
                self.lights.keep_stage();
            }
            Act::SuggestDelay => {
                let Some(i) = gi else { return };
                let ms = room::suggested_delay_ms(&self.lights.room, i);
                self.lights.room[i].tune.delay_ms = ms;
                self.lights.keep_stage();
                self.hold_speakers();
            }
            Act::Cue(d) => {
                let g = deck_group(d);
                let on = self.ctl(&g, "pfl") > 0.5;
                self.ctl_set(&g, "pfl", f64::from(u8::from(!on)));
            }
            Act::HeadMix(d) => {
                let v = (self.ctl("[Master]", "headMix") + f64::from(d) * 0.1).clamp(-1.0, 1.0);
                self.ctl_set("[Master]", "headMix", v);
            }
            Act::HeadSplit => {
                let on = self.ctl("[Master]", "headSplit") > 0.5;
                self.ctl_set("[Master]", "headSplit", f64::from(u8::from(!on)));
            }
            Act::HeadLevel(d) => {
                let v = (self.ctl("[Master]", "headGain") + f64::from(d) * 0.1).clamp(0.0, 5.0);
                self.ctl_set("[Master]", "headGain", v);
            }
            Act::MicGain(d) => {
                let v = (self.ctl("[Microphone]", "pregain") + f64::from(d) * 0.1).clamp(0.0, 4.0);
                self.ctl_set("[Microphone]", "pregain", v);
            }
            Act::Talkover => {
                let on = self.ctl("[Microphone]", "talkover") > 0.5;
                self.ctl_set("[Microphone]", "talkover", f64::from(u8::from(!on)));
            }
            _ => {}
        }
    }

    /// The floor under where the stage was held to open the picker.
    fn adding_floor(&self) -> Option<[f32; 3]> {
        let at = self.lights.adding_at?;
        self.stage_floor(at)
    }

    /// Each output held back by the most its speakers ask, over the hold-back it was timed with.
    pub(super) fn hold_speakers(&self) {
        for (i, o) in self.outs.iter().enumerate() {
            let ms = room::held_back(&self.lights.room, o.role, o.pair);
            djsugar_engine::set_route_delay(i, o.hold + f64::from(ms) / 1000.0);
        }
    }

    /// Typing with the picker open searches it; Escape is Back's.
    pub(super) fn picker_key(&mut self, key: Key) -> bool {
        let q = &mut self.lights.query;
        match key {
            Key::Char(c) if !c.is_control() && q.len() < 32 => q.push(c),
            Key::Backspace => {
                q.pop();
            }
            _ => return false,
        }
        true
    }
}

/// The picker: its shelves, what was typed, then the shelf's things to place (or every match), and on the
/// speakers' shelf the room layouts placed in one tap.
pub fn picker(p: &mut Painter, s: &mut State, b: Rect) {
    panel(p, b, "ADD TO THE STAGE");
    let (x, w) = (b.x + 14.0, b.w - 28.0);
    let mut y = b.y + 38.0;
    let sw = (w - 18.0) / 4.0;
    for (i, c) in Cat::ALL.iter().enumerate() {
        let r = Rect::new(x + (i % 4) as f32 * (sw + 6.0), y + (i / 4) as f32 * 38.0, sw, 32.0);
        let on = s.lights.shelf == *c && s.lights.query.is_empty();
        act_chip(p, s, r, c.label(), on, Act::Shelf(i as u8));
    }
    y += 80.0;
    let q = s.lights.query.clone();
    let line = if q.is_empty() { "Type to search every shelf".to_string() } else { format!("Finding “{q}”") };
    p.text_in(x, y + 10.0, w, if q.is_empty() { SOFT } else { LABEL }, &line);
    y += 22.0;
    let cw = (w - 18.0) / 4.0;
    let cell = |i: usize, y: f32| Rect::new(x + (i % 4) as f32 * (cw + 6.0), y + (i / 4) as f32 * 38.0, cw, 34.0);
    let rows_left = ((b.y + b.h - y - TOUCH - 16.0) / 38.0).floor().max(1.0) as usize;
    if q.is_empty() {
        match s.lights.shelf {
            Cat::Lights => {
                let starters: Vec<String> = s.lights.starters.iter().map(|d| d.name.clone()).collect();
                for (i, name) in starters.iter().enumerate().take(6) {
                    act_chip(p, s, cell(i, y), name, false, Act::AddFixture(i as u8));
                }
                act_chip(p, s, Rect::new(x, y + 84.0, w, 34.0), "FIND HOME LAMPS", false, Act::AddLamp);
            }
            Cat::Effects => {
                for (i, k) in FX.iter().enumerate() {
                    act_chip(p, s, cell(i, y), k.label(), false, Act::AddFx(i as u8));
                }
            }
            Cat::Screens => {
                for (i, k) in ScreenKind::ALL.iter().enumerate() {
                    act_chip(p, s, cell(i, y), k.name(), false, Act::AddScreen(i as u8));
                }
            }
            Cat::Audio => {
                let lw = (w - 24.0) / 5.0;
                for (i, l) in Layout::ALL.iter().enumerate() {
                    let r = Rect::new(x + i as f32 * (lw + 6.0), y, lw, 34.0);
                    act_chip(p, s, r, l.label(), false, Act::Layout(i as u8));
                }
                y += 44.0;
                kinds(p, s, &shown(Cat::Audio, ""), y, rows_left.saturating_sub(1), cell);
            }
            c => kinds(p, s, &shown(c, ""), y, rows_left, cell),
        }
    } else {
        let found = shown(s.lights.shelf, &q);
        if found.is_empty() {
            p.text_in(x, y + 12.0, w, SOFT, "Nothing by that name");
        }
        kinds(p, s, &found, y, rows_left, cell);
    }
    act_chip(p, s, Rect::new(x, b.y + b.h - TOUCH - 10.0, w, TOUCH), "CLOSE", false, Act::Close);
}

fn kinds(p: &mut Painter, s: &mut State, list: &[Kind], y: f32, rows: usize, cell: impl Fn(usize, f32) -> Rect) {
    for (i, k) in list.iter().enumerate().take(rows * 4) {
        let n = Kind::ALL.iter().position(|a| a == k).unwrap_or(0);
        act_chip(p, s, cell(i, y), k.name(), false, Act::AddGear(n as u16));
    }
}

/// A screen's output page: what it is, its size and where its picture goes.
pub fn screen_output(p: &mut Painter, x: f32, y: f32, w: f32, i: usize) {
    let Some((kind, size, px, out)) = super::screens::with(|r| {
        r.screens.get(i).map(|sc| (sc.kind.name(), sc.size, sc.pixels, format!("{:?}", sc.output)))
    }) else {
        return;
    };
    row(p, x, y, w, "Kind", kind);
    row(p, x, y + 22.0, w, "Size", &format!("{:.2} × {:.2} m", size[0], size[1]));
    row(p, x, y + 44.0, w, "Pixels", &format!("{} × {}", px.0, px.1));
    row(p, x, y + 66.0, w, "Sent", out.split(['(', ' ', '{']).next().unwrap_or(""));
    p.text_in(x, y + 96.0, w, SOFT, "Its picture and output are set on the SCREENS panel");
}

/// A piece of gear's output page: what it is tied to, a way to step it on, and what comes through it now.
pub fn output_page(p: &mut Painter, s: &mut State, r: Rect, i: usize) {
    let Some(g) = s.lights.room.get(i).cloned() else { return };
    let (x, w) = (r.x, r.w);
    let mut y = r.y + 16.0;
    row(p, x, y, w, "Tied to", &bind_label(&g.bind));
    y += 16.0;
    let bw = (w - 6.0) / 2.0;
    act_chip(p, s, Rect::new(x, y, bw, 36.0), "‹ PREVIOUS", false, Act::Bind(-1));
    act_chip(p, s, Rect::new(x + bw + 6.0, y, bw, 36.0), "NEXT ›", false, Act::Bind(1));
    y += 56.0;
    let live = live(s, &g);
    row(p, x, y, w, "Now", &live.0);
    y += 14.0;
    if let Some(level) = live.1 {
        p.rect(x, y, w, 10.0, 5.0, sugar_ui::rgb(0x1a1c22));
        let c = if level > 0.95 {
            super::RED
        } else if level > 0.7 {
            AMBER
        } else {
            super::ACCENT
        };
        p.rect(x, y, w * level.clamp(0.0, 1.0), 10.0, 5.0, c);
    }
    y += 26.0;
    let note = match g.kind.job() {
        Job::Plays if g.bind == Bind::None => "Silent: tie it to an output's channels",
        Job::Plays => "Plays that output's channels; held back with its delay",
        Job::Ears => "Plays the cue: the decks cued and the cue mix",
        Job::Deck => "Shows the deck or controller it stands for",
        Job::Voice => "Speaks into that input",
    };
    p.text_in(x, y, w, SOFT, note);
}

/// What comes through a piece of gear now, in words, and its level from 0 to 1 when it has one.
fn live(s: &State, g: &Gear) -> (String, Option<f32>) {
    match &g.bind {
        Bind::Out { role, pair, .. } => match out_index(s, *role, *pair) {
            Some(k) => {
                let lv = s.route_levels.get(k).copied().unwrap_or(0.0);
                let dev = s.outs.get(k).map_or("", |o| o.device.as_str());
                (if dev.is_empty() { "System output".to_string() } else { dev.to_string() }, Some(lv))
            }
            None => ("That output is not set up".into(), None),
        },
        Bind::Deck(d) => {
            let t = s.telemetry.decks.get(usize::from(*d)).copied().unwrap_or_default();
            (if t.playing { "Playing".into() } else { "Stopped".into() }, Some(t.peak))
        }
        Bind::Controller(port) => {
            let here = controllers(s).iter().any(|c| c == port);
            (if here { "Connected".into() } else { "Not connected".into() }, None)
        }
        Bind::Input(0) => {
            let on = s.ctl("[Microphone]", "talkover") > 0.5;
            (
                if on { "Live: talking over".into() } else { "Muted".into() },
                Some(s.ctl("[Microphone]", "VuMeter") as f32),
            )
        }
        Bind::Input(_) => ("Aux input".into(), None),
        Bind::None => ("Nothing".into(), None),
    }
}

/// A row with a name, its value, and a step down and up.
fn stepper(
    p: &mut Painter,
    s: &mut State,
    (x, y, w): (f32, f32, f32),
    name: &str,
    value: &str,
    act: impl Fn(i8) -> Act,
) {
    p.text(x, y + 24.0, LABEL, name);
    let bx = x + w - 3.0 * 52.0;
    act_chip(p, s, Rect::new(bx, y, 48.0, 36.0), "−", false, act(-1));
    theme_centred(p, Rect::new(bx + 52.0, y, 48.0, 36.0), value);
    act_chip(p, s, Rect::new(bx + 104.0, y, 48.0, 36.0), "+", false, act(1));
}

/// A piece of gear's settings: a speaker's gain, delay and crossover with polarity and limiter; the cue's
/// decks, mix, split and level; a microphone's gain, talkover, gate, low cut and monitor send.
pub fn control_page(p: &mut Painter, s: &mut State, r: Rect, t: &Thing) {
    let Obj::Gear(i) = t.obj else { return };
    let Some(g) = s.lights.room.get(usize::from(i)).cloned() else { return };
    let (x, w) = (r.x, r.w);
    let mut y = r.y + 4.0;
    let half = (w - 6.0) / 2.0;
    match g.kind.job() {
        Job::Ears => {
            p.text(x, y + 12.0, SOFT, "Decks cued");
            y += 20.0;
            let dw = (w - 18.0) / 4.0;
            for d in 0..4u8 {
                let on = s.ctl(&deck_group(d), "pfl") > 0.5;
                act_chip(
                    p,
                    s,
                    Rect::new(x + f32::from(d) * (dw + 6.0), y, dw, 34.0),
                    &format!("{}", d + 1),
                    on,
                    Act::Cue(d),
                );
            }
            y += 42.0;
            let mix = s.ctl("[Master]", "headMix");
            stepper(p, s, (x, y, w), "CUE MIX", &format!("{:+.1}", mix), Act::HeadMix);
            y += 42.0;
            stepper(p, s, (x, y, w), "LEVEL", &format!("{:.1}", s.ctl("[Master]", "headGain")), Act::HeadLevel);
            y += 42.0;
            let split = s.ctl("[Master]", "headSplit") > 0.5;
            act_chip(p, s, Rect::new(x, y, w, 34.0), "SPLIT CUE (cue left, main right)", split, Act::HeadSplit);
            y += 44.0;
            if matches!(g.kind, Kind::BtHeadphones | Kind::BtEarbuds) {
                p.text_in(x, y, w, SOFT, "Bluetooth lags: time the cue output on the audio page");
            }
        }
        Job::Voice => {
            stepper(p, s, (x, y, w), "GAIN", &format!("{:.1}", s.ctl("[Microphone]", "pregain")), Act::MicGain);
            y += 42.0;
            for (k, knob) in room::knobs(g.kind).iter().enumerate() {
                let v = g.tune.get(*knob);
                let (name, value) = match knob {
                    room::Knob::Gate if v <= -80.0 => ("GATE", "Open".to_string()),
                    room::Knob::Gate => ("GATE", format!("{v:.0} dB")),
                    room::Knob::LowCut if v <= 0.0 => ("LOW CUT", "Off".to_string()),
                    room::Knob::LowCut => ("LOW CUT", format!("{v:.0} Hz")),
                    _ => ("TO MONITOR", format!("{:.0}%", v * 100.0)),
                };
                stepper(p, s, (x, y, w), name, &value, |d| Act::Knob(k as u8, d));
                y += 42.0;
            }
            let on = s.ctl("[Microphone]", "talkover") > 0.5;
            act_chip(p, s, Rect::new(x, y, w, 34.0), "TALK OVER (ducks the music)", on, Act::Talkover);
        }
        Job::Plays => {
            for (k, knob) in room::knobs(g.kind).iter().enumerate() {
                let v = g.tune.get(*knob);
                let (name, value) = match knob {
                    room::Knob::Gain => ("GAIN", format!("{v:+.0} dB")),
                    room::Knob::Delay => ("DELAY", format!("{v:.1} ms")),
                    _ if v <= 0.0 => ("CROSSOVER", "Full".to_string()),
                    _ if g.kind.is_sub() => ("CROSSOVER", format!("<{v:.0} Hz")),
                    _ => ("CROSSOVER", format!(">{v:.0} Hz")),
                };
                stepper(p, s, (x, y, w), name, &value, |d| Act::Knob(k as u8, d));
                y += 42.0;
            }
            act_chip(p, s, Rect::new(x, y, half, 34.0), "POLARITY FLIP", g.tune.flipped, Act::Flip);
            act_chip(p, s, Rect::new(x + half + 6.0, y, half, 34.0), "LIMITER", g.tune.limiter, Act::Limit);
            y += 42.0;
            let ms = room::suggested_delay_ms(&s.lights.room, usize::from(i));
            if ms > 0.0 {
                act_chip(
                    p,
                    s,
                    Rect::new(x, y, w, 34.0),
                    &format!("DELAY FROM DISTANCE: {ms:.1} ms"),
                    false,
                    Act::SuggestDelay,
                );
            }
        }
        Job::Deck => {
            let (now, _) = live(s, &g);
            row(p, x, y + 12.0, w, "State", &now);
            p.text_in(x, y + 40.0, w, SOFT, "Tie it to a deck or controller on OUTPUT");
        }
    }
}
