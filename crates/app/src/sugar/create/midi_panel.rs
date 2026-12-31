//! The FILE sheet's pages for gear: what is plugged in and how it plays, the controls tied by MIDI learn, and what
//! keeps time with DJ Sugar.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use djsugar_controllers::MappingChoice;
use djsugar_controllers::surface::{Profile, profile};
use djsugar_engine::midi_clock::MidiClock;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::midi::Recording;
use super::{BODY, Cr, Create, SMALL, SUGAR, hit, kit, say};
use crate::create::keys::CURVES;
use crate::create::sync::{Buttons, Sync};
use crate::create::{MidiOut, Sound};
use crate::state::{State, Target};

/// What a press on these pages touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Md {
    /// A device's use, stepped: as its name says, plays Create, off.
    Use(usize),
    Again,
    Panic,
    /// How a take is kept, how keys and pads play, how knobs take hold, what learning ties to.
    OnGrid(bool),
    Replace(bool),
    PadsOpen(bool),
    Curve(u8),
    Jump(bool),
    Follow(bool),
    /// A new channel for a hardware synth; one's port, MIDI channel and program stepped.
    AddSynth,
    Port(usize),
    Channel(usize, i8),
    Program(usize, i8),
    /// A tie gone, and the chosen one's settings.
    Forget(usize),
    Tie(super::midi_tied::Td),
    /// The clock to an output, moved by milliseconds; the input followed; time code; the clock kept on.
    ClockTo(usize),
    Nudge(usize, i8),
    FollowIn(usize),
    TimeCode,
    KeepsOn,
    /// Machine commands out with the clock, and which of the gear's transport buttons are heard.
    Mmc,
    Buttons(Buttons),
    /// The last messages that came in shown or not.
    Watch,
    /// A device's own page opened and shut, the MIDI channel it is heard on, how its keys are struck, whether its
    /// knobs work, and its stretches of keys.
    Open(usize),
    Shut,
    Only(i8),
    Touch(Option<u8>),
    Knobs(bool),
    Zone(super::midi_device::Zn),
    /// Its template: the one its name finds, none, then each there is.
    Template(u8),
    /// Its ties kept for another day, those kept put on it, and one of them forgotten.
    KeepTies,
    PutTies(u8),
    DropTies(u8),
    /// The page of a channel that plays a hardware synth.
    Hard(super::hardware::Hw),
}

/// How long a light stays on after a message.
const LIT: Duration = Duration::from_millis(150);
/// Messages shown while they are watched.
const LOG: usize = 12;
/// A row's height on these pages.
pub(super) const LINE: f32 = 52.0;

#[derive(Debug, Default)]
pub struct Panel {
    /// The ports heard from: the last message each sent, and when.
    heard: Vec<(String, [u8; 3], Instant)>,
    /// The last messages, newest first, while they are watched.
    log: VecDeque<(String, [u8; 3])>,
    watching: bool,
    /// The devices plugged in and what each runs; the clock's outputs and inputs.
    devices: Vec<(String, String)>,
    outs: Vec<String>,
    ins: Vec<String>,
    pub(super) synths: Vec<String>,
    /// The synth's channel, by its id, whose other sounds are shown; and whether its knobs are being picked.
    pub(super) sounds: Option<u16>,
    pub(super) choosing: bool,
    pub(super) device: super::midi_device::Page,
    /// What the tie whose settings are open is of, by its key.
    pub(super) tie: Option<String>,
}

impl Panel {
    pub fn hear(&mut self, port: &str, m: [u8; 3]) {
        let now = crate::clock::now();
        if self.watching {
            self.log.truncate(LOG - 1);
            self.log.push_front((port.to_owned(), m));
        }
        match self.heard.iter_mut().find(|h| h.0 == port) {
            Some(h) => (h.1, h.2) = (m, now),
            None => self.heard.push((port.to_owned(), m, now)),
        }
    }

    /// The port the last message came from.
    pub fn last_heard(&self) -> Option<&str> {
        self.heard.iter().max_by_key(|h| h.2).map(|h| h.0.as_str())
    }

    /// Whether a light has still to go out.
    pub fn busy(&self) -> bool {
        self.heard.iter().any(|h| crate::clock::elapsed(h.2) < LIT * 2)
    }
}

/// A message in words, for the device's row.
fn said([status, a, b]: [u8; 3]) -> String {
    let ch = (status & 0xf) + 1;
    match status & 0xf0 {
        0x80 | 0x90 => {
            let name = crate::create::NAMES[usize::from(a % 12)];
            let how = if status & 0xf0 == 0x90 && b > 0 { format!("{b}") } else { "off".into() };
            format!("{name}{} {how}  ch {ch}", i16::from(a) / 12 - 1)
        }
        0xb0 => format!("CC {a} = {b}  ch {ch}"),
        0xe0 => format!("bend {}  ch {ch}", (i32::from(b) << 7 | i32::from(a)) - 8192),
        0xd0 => format!("pressure {a}  ch {ch}"),
        0xc0 => format!("program {a}  ch {ch}"),
        _ => format!("{status:02X} {a:02X} {b:02X}"),
    }
}

impl Create {
    /// Looks for what is plugged in, for these pages to show.
    pub(super) fn find_gear(&mut self) {
        let port = &mut self.midi.panel;
        if cfg!(test) {
            return;
        }
        port.outs = MidiClock::output_ports();
        port.ins = MidiClock::input_ports();
        port.synths = djsugar_controllers::port::outputs();
    }

    pub(super) fn midi_sync(&mut self) -> &mut Sync {
        self.midi.sync.get_or_insert_with(|| if cfg!(test) { Sync::default() } else { Sync::load() })
    }

    /// Sets how keys, pads and takes work, kept for the next time.
    pub(super) fn midi_ways(&mut self, set: impl FnOnce(&mut super::midi::Desk)) {
        set(&mut self.midi);
        if let Some(f) = super::midi::ways_file().filter(|_| !cfg!(test)) {
            let _ = std::fs::write(f, self.midi.ways());
        }
    }

    pub(super) fn midi_press(&mut self, s: &mut State, t: Md) {
        let rec = self.midi.recording;
        match t {
            Md::Use(i) => {
                let Some((port, _)) = self.midi.panel.devices.get(i).cloned() else { return };
                let Some(desk) = &s.desk else { return };
                let next = match desk.picked(&port) {
                    MappingChoice::Instrument => MappingChoice::Off,
                    MappingChoice::Off => MappingChoice::Auto,
                    _ => MappingChoice::Instrument,
                };
                desk.pick(&port, next);
            }
            Md::Open(i) => {
                let port = self.midi.panel.devices.get(i).map(|d| d.0.clone());
                self.show_device(port);
            }
            Md::Shut => self.show_device(None),
            Md::Watch => self.midi.panel.watching ^= true,
            Md::Zone(z) => self.zone_press(z),
            Md::Hard(h) => self.hardware_press(h),
            Md::Template(_) | Md::KeepTies | Md::PutTies(_) | Md::DropTies(_) => self.template_press(s, t),
            Md::Only(_) | Md::Touch(_) | Md::Knobs(_) => {
                let Some(port) = self.midi.panel.device.port.clone() else { return };
                self.midi.devices.set(&port, |d| match t {
                    // Every channel, then each of the sixteen.
                    Md::Only(by) => {
                        let at = d.only.map_or(0, |c| i16::from(c) + 1) + i16::from(by);
                        d.only = u8::try_from(at.rem_euclid(17) - 1).ok();
                    }
                    Md::Touch(curve) => d.curve = curve,
                    Md::Knobs(on) => d.knobs = on,
                    _ => {}
                });
            }
            Md::Again => {
                if let Some(d) = &s.desk {
                    d.refresh();
                }
                self.find_gear();
                say(s, "Looking for gear again".into());
            }
            Md::Panic => {
                if let Some(l) = &self.live {
                    l.panic();
                }
                self.pads_let_go();
                say(s, "Every note is let go of".into());
            }
            Md::OnGrid(on_grid) => self.midi_ways(|m| m.recording = Recording { on_grid, ..rec }),
            Md::Replace(replace) => self.midi_ways(|m| m.recording = Recording { replace, ..rec }),
            Md::PadsOpen(on) => self.midi_ways(|m| m.pads_open = on),
            Md::Curve(n) => self.midi_ways(|m| m.curve = n),
            Md::Follow(on) => self.midi_ways(|m| m.follow = on),
            Md::Jump(on) => {
                self.links().jump = on;
                self.keep_links();
            }
            Md::AddSynth => {
                self.edit();
                let port = self.midi.panel.synths.first().cloned().unwrap_or_default();
                let name = if port.is_empty() { "Synth".to_owned() } else { port.clone() };
                self.channel = self.project.add_channel(&name, Sound::Midi(MidiOut::on(&port)));
                self.clamp();
            }
            Md::Port(c) | Md::Channel(c, _) | Md::Program(c, _) => {
                self.edit();
                let ports = self.midi.panel.synths.clone();
                let Some(Sound::Midi(m)) = self.project.channels.get_mut(c).map(|c| &mut c.sound) else { return };
                match t {
                    Md::Channel(_, by) => m.channel = (i16::from(m.channel) + i16::from(by)).rem_euclid(16) as u8,
                    // Below the first program is none: the synth stays on its own.
                    Md::Program(_, by) => {
                        let n = m.program.map_or(-1, i16::from) + i16::from(by);
                        m.program = u8::try_from(n.min(127)).ok();
                    }
                    _ => {
                        let at = ports.iter().position(|p| *p == m.port).map_or(0, |i| i + 1);
                        if !ports.is_empty() {
                            m.port.clone_from(&ports[at % ports.len()]);
                        }
                    }
                }
            }
            Md::Tie(t) => self.tied_press(s, t),
            Md::Forget(i) => {
                self.midi.panel.tie = None;
                self.links().forget(i);
                self.keep_links();
            }
            _ => {
                let (outs, ins) = (self.midi.panel.outs.clone(), self.midi.panel.ins.clone());
                let y = self.midi_sync();
                match t {
                    Md::ClockTo(i) => outs.get(i).into_iter().for_each(|o| y.toggle(o)),
                    Md::Nudge(i, by) => outs.get(i).into_iter().for_each(|o| y.nudge(o, f64::from(by))),
                    Md::FollowIn(i) => {
                        let new = ins.get(i).cloned();
                        y.follow = if y.follow == new { None } else { new };
                    }
                    Md::TimeCode => y.timecode ^= true,
                    Md::Mmc => y.mmc ^= true,
                    Md::Buttons(b) => y.buttons = b,
                    _ => y.keeps_on ^= true,
                }
                y.save();
                let y = y.clone();
                s.set_midi_sync(&y);
            }
        }
    }

    /// The gear plugged in, what each is and does, and how keys, pads and takes work.
    pub(super) fn gear_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let t = |x: Md| Target::Create(Cr::Midi(x));
        let h = if r.w >= super::WIDE { 40.0 } else { kit::TOUCH };
        self.midi.panel.devices = s.desk.as_ref().map(crate::controllers::Desk::ports).unwrap_or_default();
        if let Some(port) = self.midi.panel.device.port.clone() {
            return self.device_page(p, s, r, &port);
        }
        let two = r.w >= 620.0;
        let w = if two { (r.w - 3.0 * kit::S3) / 2.0 } else { r.w - 2.0 * kit::S3 };
        self.sheet.ground(s, r);
        let top = r.y + kit::S2 - self.sheet.scroll;
        let mut left = Rect::new(r.x + kit::S3, top, w, r.h);
        if kit::within(r, Rect::new(left.x, left.y, 1.0, 14.0)) {
            p.text(left.x, left.y + 11.0, kit::CAPTION, "Plugged in");
        }
        left.y += kit::S4;
        let devices = self.midi.panel.devices.clone();
        if devices.is_empty() && kit::within(r, Rect::new(left.x, left.y, 1.0, 28.0)) {
            p.text_in(left.x, left.y + 18.0, w, SMALL, "Plug in a keyboard, pads or a controller: it plays at once");
            left.y += 28.0;
        }
        let maps = self.maps();
        for (i, (port, runs)) in devices.iter().enumerate() {
            let b = Rect::new(left.x, left.y, w, LINE - kit::S1);
            left.y += LINE;
            if !kit::within(r, b) {
                continue;
            }
            let picked = s.desk.as_ref().map_or(MappingChoice::Auto, |d| d.picked(port));
            let known = self.midi.devices.map(port, &maps).map(|m| m.name.as_str());
            let is = match (profile(port), runs.as_str()) {
                _ if picked == MappingChoice::Off => "Off".to_owned(),
                (_, "Keyboard") => match (profile(port), known) {
                    (Some(Profile::Mackie), _) => "Mackie Control: faders, knobs, transport".into(),
                    (Some(Profile::Hui), _) => "HUI: faders, transport".into(),
                    (Some(Profile::Grid(_)), _) => "Pads: clips, steps, keys, drums, levels".into(),
                    _ if !self.project.zones_of(port).is_empty() => self.plays_what(port),
                    (_, Some(m)) => format!("Plays here, its controls as {m}"),
                    _ => "Plays here".into(),
                },
                (_, other) => format!("Drives the decks: {other}"),
            };
            p.outlined(b.x, b.y, b.w, b.h, kit::R2, kit::INK3, 1.0, kit::LINE_SOFT);
            let heard = self.midi.panel.heard.iter().find(|x| x.0 == *port);
            let lit = heard.is_some_and(|x| crate::clock::elapsed(x.2) < LIT);
            p.disc(
                b.x + 14.0,
                b.y + b.h * 0.5,
                4.0,
                if lit { kit::PLAY } else { kit::INK0 },
                if lit { kit::PLAY } else { kit::LINE },
            );
            let bw = 92.0;
            p.text_in(b.x + 28.0, b.y + 20.0, b.w - bw - 36.0, BODY, port);
            let line = match heard.filter(|x| crate::clock::elapsed(x.2) < Duration::from_secs(3)) {
                Some(x) => said(x.1),
                None => is,
            };
            p.text_in(b.x + 28.0, b.y + 37.0, b.w - bw - 36.0, Style { colour: kit::TEXT2, ..SMALL }, &line);
            let (label, on) = match picked {
                MappingChoice::Instrument => ("Plays here", true),
                MappingChoice::Off => ("Off", false),
                _ => ("Auto", false),
            };
            let look = if on { kit::Look::On(SUGAR) } else { kit::Look::Quiet };
            kit::small(p, s, Rect::new(b.x + b.w - bw, b.y, bw, b.h), label, look, t(Md::Use(i)));
            hit(s, Rect::new(b.x, b.y, b.w - bw, b.h), t(Md::Open(i)));
        }
        let find = [("Look again", false, t(Md::Again)), ("All notes off", false, t(Md::Panic))];
        left.y = kit::choices(p, s, (left, r), "", h, find);
        left.y = self.synth_rows(p, s, (left, r), h);
        let watching = self.midi.panel.watching;
        left.y = kit::choices(p, s, (left, r), "", h, [("Watch what comes in", watching, t(Md::Watch))]);
        if watching {
            left.y = self.draw_log(p, (left, r));
        }
        let mut right = if two { Rect::new(left.x + w + kit::S3, top, w, r.h) } else { left };
        let (rec, pads, touch, follow) = (self.midi.recording, self.midi.pads_open, self.midi.curve, self.midi.follow);
        let jump = self.links().jump;
        let two_ways = |a: (&'static str, Md), b: (&'static str, Md), second: bool| {
            [(a.0, !second, t(a.1)), (b.0, second, t(b.1))]
        };
        let rows = [
            (
                "Notes recorded start",
                two_ways(("As played", Md::OnGrid(false)), ("On the grid", Md::OnGrid(true)), rec.on_grid),
            ),
            (
                "Over notes already there",
                two_ways(("Added", Md::Replace(false)), ("In their place", Md::Replace(true)), rec.replace),
            ),
            (
                "Pads play",
                two_ways(("The rack, one each", Md::PadsOpen(false)), ("The open channel", Md::PadsOpen(true)), pads),
            ),
            ("Knobs take hold", two_ways(("Where the control is", Md::Jump(false)), ("At once", Md::Jump(true)), jump)),
            (
                "Learning ties to",
                two_ways(("This channel", Md::Follow(false)), ("Whichever is open", Md::Follow(true)), follow),
            ),
        ];
        for (caption, items) in rows {
            right.y = kit::choices(p, s, (right, r), caption, h, items);
        }
        let curves = CURVES.iter().enumerate().map(|(i, c)| (*c, usize::from(touch) == i, t(Md::Curve(i as u8))));
        right.y = kit::choices(p, s, (right, r), "Keys are struck", h, curves);
        self.sheet.end(left.y.max(right.y) - top, r.h - kit::S2);
    }

    /// The last messages that came in, each with its port: to see what a control sends, or why none is heard.
    fn draw_log(&self, p: &mut Painter, (at, view): (Rect, Rect)) -> f32 {
        let b = Rect::new(at.x, at.y - kit::S2, at.w, LOG as f32 * 18.0 + 2.0 * kit::S2);
        let log = &self.midi.panel.log;
        for n in 0..LOG {
            let row = Rect::new(b.x, b.y + kit::S2 + n as f32 * 18.0, b.w, 18.0);
            if !kit::within(view, row) {
                continue;
            }
            p.rect(row.x, row.y, row.w, row.h, 0.0, kit::INK0);
            let Some((port, m)) = log.get(n) else {
                if n == 0 && log.is_empty() {
                    p.text_in(row.x + kit::S3, row.y + 13.0, row.w - 24.0, SMALL, "Play or turn something on the gear");
                }
                continue;
            };
            let half = row.w * 0.5;
            p.text_in(row.x + kit::S3, row.y + 13.0, half - 20.0, Style { colour: kit::TEXT, ..SMALL }, &said(*m));
            p.text_in(row.x + half, row.y + 13.0, half - kit::S3, SMALL, port);
        }
        b.y + b.h
    }

    /// The channels that play hardware synths: each one's port, MIDI channel and program.
    fn synth_rows(&mut self, p: &mut Painter, s: &mut State, (at, view): (Rect, Rect), h: f32) -> f32 {
        let t = |x: Md| Target::Create(Cr::Midi(x));
        let mut y = at.y;
        for (c, ch) in self.project.channels.iter().enumerate() {
            let Sound::Midi(m) = &ch.sound else { continue };
            let b = Rect::new(at.x, y, at.w, 2.0 * LINE - kit::S1);
            y += 2.0 * LINE;
            if !kit::within(view, b) {
                continue;
            }
            p.outlined(b.x, b.y, b.w, b.h, kit::R2, kit::INK3, 1.0, kit::LINE_SOFT);
            let half = b.w * 0.45;
            p.text_in(b.x + kit::S3, b.y + 28.0, half - kit::S3, BODY, &ch.name);
            let port = if m.port.is_empty() { "No synth plugged in" } else { m.port.as_str() };
            let row = Rect::new(b.x + half, b.y, b.w - half, 48.0);
            kit::small(p, s, row, port, kit::Look::Quiet, t(Md::Port(c)));
            let program = m.program.map_or("Program as it is".into(), |n| format!("Program {}", u16::from(n) + 1));
            let two = [
                (b.x, format!("Channel {}", m.channel + 1), Md::Channel(c, -1), Md::Channel(c, 1)),
                (b.x + b.w * 0.5, program, Md::Program(c, -1), Md::Program(c, 1)),
            ];
            for (x, label, less, more) in two {
                let w = b.w * 0.5;
                let y = b.y + LINE - 2.0;
                kit::small(p, s, Rect::new(x, y, 48.0, 48.0), "-", kit::Look::Quiet, t(less));
                kit::centred(p, Rect::new(x + 48.0, y, w - 96.0, 48.0), kit::LABEL, &label);
                kit::small(p, s, Rect::new(x + w - 48.0, y, 48.0, 48.0), "+", kit::Look::Quiet, t(more));
            }
        }
        let add = [("Channel for a hardware synth", false, t(Md::AddSynth))];
        kit::choices(p, s, (Rect { y, ..at }, view), "", h, add)
    }

    /// Who gets DJ Sugar's clock, and whose is followed.
    pub(super) fn sync_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let t = |x: Md| Target::Create(Cr::Midi(x));
        let h = if r.w >= super::WIDE { 40.0 } else { kit::TOUCH };
        let y = self.midi_sync().clone();
        self.sheet.ground(s, r);
        let two = r.w >= 620.0;
        let w = if two { (r.w - 3.0 * kit::S3) / 2.0 } else { r.w - 2.0 * kit::S3 };
        let top = r.y + kit::S2 - self.sheet.scroll;
        let mut left = Rect::new(r.x + kit::S3, top, w, r.h);
        let caption = |p: &mut Painter, at: &mut Rect, text: &str| {
            if kit::within(r, Rect::new(at.x, at.y, 1.0, 14.0)) {
                p.text(at.x, at.y + 11.0, kit::CAPTION, text);
            }
            at.y += kit::S4;
        };
        caption(p, &mut left, "The clock goes out to");
        let sent = s.clock_outputs();
        let (outs, ins) = (self.midi.panel.outs.clone(), self.midi.panel.ins.clone());
        for (i, port) in outs.iter().enumerate() {
            let b = Rect::new(left.x, left.y, w, LINE - kit::S1);
            left.y += LINE;
            if !kit::within(r, b) {
                continue;
            }
            let on = y.outs.iter().find(|o| o.port == *port);
            p.outlined(b.x, b.y, b.w, b.h, kit::R2, kit::INK3, 1.0, if on.is_some() { SUGAR } else { kit::LINE_SOFT });
            let side = if on.is_some() { 164.0 } else { 0.0 };
            let open = on.map(|_| sent.iter().any(|o| o.port == *port && o.open));
            let up = if open.is_some() { 4.0 } else { 0.0 };
            p.text_in(b.x + kit::S3, b.y + b.h * 0.5 + 4.0 - up, b.w - side - 24.0, BODY, port);
            if let Some(open) = open {
                let (word, colour) = if open { ("Sending", kit::PLAY) } else { ("Does not open", kit::REC) };
                p.text_in(b.x + kit::S3, b.y + b.h * 0.5 + 15.0, b.w - side - 24.0, Style { colour, ..SMALL }, word);
            }
            hit(s, Rect::new(b.x, b.y, b.w - side, b.h), t(Md::ClockTo(i)));
            if let Some(o) = on {
                // Later for gear that sounds early, earlier for gear that sounds late.
                let x = b.x + b.w - side;
                kit::small(p, s, Rect::new(x, b.y, 48.0, b.h), "-1", kit::Look::Quiet, t(Md::Nudge(i, -1)));
                let ms = format!("{:+.0} ms", o.offset_ms);
                kit::centred(p, Rect::new(x + 48.0, b.y, 64.0, b.h), kit::LABEL, &ms);
                kit::small(p, s, Rect::new(x + 112.0, b.y, 48.0, b.h), "+1", kit::Look::Quiet, t(Md::Nudge(i, 1)));
            }
        }
        if outs.is_empty() && kit::within(r, Rect::new(left.x, left.y, 1.0, 28.0)) {
            p.text_in(left.x, left.y + 18.0, w, SMALL, "No MIDI output is plugged in");
            left.y += 28.0;
        }
        let with = [
            ("Time code too", y.timecode, t(Md::TimeCode)),
            ("Keeps on while stopped", y.keeps_on, t(Md::KeepsOn)),
            ("Play and stop recorders (Mmc)", y.mmc, t(Md::Mmc)),
            ("Look again", false, t(Md::Again)),
        ];
        left.y = kit::choices(p, s, (left, r), "", h, with);
        let mut right = if two { Rect::new(left.x + w + kit::S3, top, w, r.h) } else { left };
        caption(p, &mut right, "Decks and Create follow the clock of");
        if ins.is_empty() && kit::within(r, Rect::new(right.x, right.y, 1.0, 28.0)) {
            p.text_in(right.x, right.y + 18.0, w, SMALL, "No MIDI input is plugged in");
            right.y += 28.0;
        }
        for (i, port) in ins.iter().enumerate() {
            let b = Rect::new(right.x, right.y, w, LINE - kit::S1);
            right.y += LINE;
            if !kit::within(r, b) {
                continue;
            }
            let on = y.follow.as_ref() == Some(port);
            p.outlined(b.x, b.y, b.w, b.h, kit::R2, kit::INK3, 1.0, if on { SUGAR } else { kit::LINE_SOFT });
            p.text_in(b.x + kit::S3, b.y + b.h * 0.5 + 4.0, b.w - 90.0, BODY, port);
            if let Some(c) = s.clock_in().filter(|_| on) {
                let bpm = format!("{:.1} BPM", c.at.tempo);
                p.text(b.x + b.w - 74.0, b.y + b.h * 0.5 + 4.0, SMALL, &bpm);
            }
            hit(s, b, t(Md::FollowIn(i)));
        }
        let b = |x: Buttons| (y.buttons == x, t(Md::Buttons(x)));
        let (none, mmc, all) = (b(Buttons::None), b(Buttons::Mmc), b(Buttons::All));
        let heard = [
            ("Nothing here", none.0, none.1),
            ("Play, stop, record", mmc.0, mmc.1),
            ("Start and Stop too", all.0, all.1),
        ];
        right.y = kit::choices(p, s, (right, r), "Transport buttons on the gear work", h, heard);
        self.sheet.end(left.y.max(right.y) - top, r.h - kit::S2);
    }
}

#[cfg(test)]
mod tests {
    use super::super::browser_files::{DEVICES, SYNC, TIED};
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::links::Tie;
    use crate::state::View;

    #[test]
    fn messages_are_told_in_words() {
        assert_eq!(said([0x90, 60, 100]), "C4 100  ch 1");
        assert_eq!(said([0xb1, 74, 5]), "CC 74 = 5  ch 2");
        assert_eq!(said([0xe0, 0, 64]), "bend 0  ch 1");
    }

    #[test]
    fn the_gear_pages_fit_and_set_what_they_say() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.files = true;
        s.create.midi.panel.outs = vec!["Synth".into(), "Drum box".into()];
        s.create.midi.panel.ins = vec!["Drum box".into()];
        let tap = |s: &mut State, m: Md| {
            paint_at(s, 1920.0, 1080.0);
            let r = s.rect_of(Target::Create(Cr::Midi(m))).unwrap_or_else(|| panic!("{m:?} is on the screen"));
            let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
            s.create_press(Cr::Midi(m), at);
            s.create_release(Cr::Midi(m), at);
        };
        s.create.sheet.tab = DEVICES;
        for m in [Md::Replace(true), Md::PadsOpen(true), Md::Curve(2), Md::Jump(true), Md::Follow(true)] {
            tap(&mut s, m);
        }
        let d = &s.create.midi;
        assert!(d.recording.replace && d.pads_open && d.follow && d.curve == 2);
        assert!(s.create.links().jump);
        s.create.midi.panel.synths = vec!["One".into(), "Two".into()];
        for m in [Md::AddSynth, Md::Port(5), Md::Channel(5, -1), Md::Program(5, 1), Md::Program(5, 1)] {
            tap(&mut s, m);
        }
        let want = MidiOut { channel: 15, program: Some(1), ..MidiOut::on("Two") };
        assert_eq!(s.create.project.channels[5].sound, Sound::Midi(want));
        tap(&mut s, Md::Watch);
        for n in 0..40 {
            s.create.midi.panel.hear("Keys", [0x90, n, 9]);
        }
        let log = &s.create.midi.panel.log;
        assert_eq!((log.len(), log[0].1[1]), (LOG, 39), "the newest first");
        s.create.sheet.tab = SYNC;
        for m in [Md::ClockTo(1), Md::Nudge(1, 1), Md::FollowIn(0), Md::TimeCode, Md::Mmc, Md::Buttons(Buttons::All)] {
            tap(&mut s, m);
        }
        let y = s.create.midi_sync().clone();
        assert!(y.mmc && y.buttons == Buttons::All);
        assert_eq!(
            (y.outs[0].port.as_str(), y.outs[0].offset_ms, y.follow.as_deref()),
            ("Drum box", 1.0, Some("Drum box"))
        );
        s.create.links().arm(&Tie::Do("play".into()));
        s.create.links().message("", &[0xb0, 40, 127], |_| None);
        s.create.sheet.tab = TIED;
        tap(&mut s, Md::Forget(0));
        assert!(s.create.links().all().is_empty());
        for (w, h) in [(915.0, 412.0), (412.0, 915.0), (800.0, 360.0)] {
            for tab in [DEVICES, TIED, SYNC] {
                (s.create.sheet.tab, s.create.sheet.scroll) = (tab, 0.0);
                paint_at(&mut s, w, h);
                for x in s.hits.iter().filter(|x| matches!(x.target, Target::Create(Cr::Midi(_)))) {
                    let r = x.rect;
                    assert!(r.x >= 0.0 && r.x + r.w <= w + 1.0 && r.y + r.h <= h + 1.0 && r.h >= 44.0, "{w}: {x:?}");
                }
            }
        }
    }
}
