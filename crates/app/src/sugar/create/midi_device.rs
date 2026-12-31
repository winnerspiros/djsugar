//! One device's own page in the FILE sheet: which channels its keys play, split and layered, and how it is read.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::kit::{Icon, Look};
use super::midi_panel::Md;
use super::style_canvas as look;
use super::{BODY, COLOURS, Cr, Create, SMALL, SUGAR, hit, kit, say};
use crate::create::devices::{SHIFT, Template, To, port_key};
use crate::create::keys::CURVES;
use crate::create::tie_sets;
use crate::state::{State, Target};

/// What a press on a stretch of keys does, by its place in the project's zones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zn {
    /// One more stretch for the device shown: over its last one's keys, or parting them.
    Add(bool),
    Gone(usize),
    /// What it plays, stepped.
    To(usize, i8),
    /// Its lowest or highest key moved, or taken from the next key played.
    End(usize, bool, i8),
    Hear(usize, bool),
    Shift(usize, i8),
}

/// The device page's own state.
#[derive(Debug, Default)]
pub struct Page {
    /// The port shown; none for the list of them all.
    pub port: Option<String>,
    /// The end of a stretch the next key played becomes: its zone, and whether the upper one.
    waits: Option<(usize, bool)>,
    /// The keys of the device shown that are down.
    down: u128,
    /// The names ties are kept under.
    pub kept: Vec<String>,
}

/// Height of a stepper's row.
const ROW: f32 = kit::TOUCH;

/// A value between a step down and a step up; the value itself is pressed too when `mid` says what for.
pub(super) fn stepper(
    p: &mut Painter,
    s: &mut State,
    r: Rect,
    (label, waiting): (&str, bool),
    (less, mid, more): (Md, Option<Md>, Md),
) {
    let t = |x: Md| Target::Create(Cr::Midi(x));
    let side = kit::TOUCH.min(r.w * 0.32);
    kit::small(p, s, Rect::new(r.x, r.y, side, r.h), "-", Look::Quiet, t(less));
    kit::small(p, s, Rect::new(r.x + r.w - side, r.y, side, r.h), "+", Look::Quiet, t(more));
    let b = Rect::new(r.x + side, r.y, r.w - 2.0 * side, r.h);
    match mid {
        Some(m) => kit::small(p, s, b, label, if waiting { Look::On(kit::NOTE) } else { Look::Quiet }, t(m)),
        None => kit::centred(p, b, kit::LABEL, label),
    }
}

impl Create {
    /// Takes a message of the device whose page is open; true when it set the end of a stretch.
    pub(super) fn key_shown(&mut self, port: &str, [status, key, vel]: [u8; 3]) -> bool {
        let page = &mut self.midi.panel.device;
        if page.port.as_deref() != Some(port) || !matches!(status & 0xf0, 0x80 | 0x90) {
            return false;
        }
        let bit = 1u128 << (key & 0x7f);
        if status & 0xf0 == 0x80 || vel == 0 {
            page.down &= !bit;
            return false;
        }
        page.down |= bit;
        let Some((i, upper)) = page.waits.take() else { return false };
        self.edit();
        if let Some(z) = self.project.zones.get_mut(i) {
            // An end put past the other one takes it along.
            if upper {
                (z.high, z.low) = (key, z.low.min(key));
            } else {
                (z.low, z.high) = (key, z.high.max(key));
            }
        }
        true
    }

    /// Opens the page of the device on `port`, or the list again.
    pub(super) fn show_device(&mut self, port: Option<String>) {
        self.midi.panel.device = Page { port, ..Page::default() };
        self.sheet.scroll = 0.0;
        self.find_kept();
    }

    fn find_kept(&mut self) {
        let dir = tie_sets::dir().filter(|_| !cfg!(test));
        self.midi.panel.device.kept = dir.map(|d| tie_sets::list(&d)).unwrap_or_default();
    }

    /// The device's knobs given a template, or its ties kept, put back or forgotten.
    pub(super) fn template_press(&mut self, s: &mut State, t: Md) {
        let Some(port) = self.midi.panel.device.port.clone() else { return };
        let key = port_key(&port);
        let kept = |n: u8| self.midi.panel.device.kept.get(usize::from(n)).cloned();
        let dir = tie_sets::dir();
        match t {
            Md::Template(n) => {
                let maps = self.maps();
                let to = match usize::from(n) {
                    0 => Template::Auto,
                    1 => Template::None,
                    n => match maps.get(n - 2) {
                        Some(m) => Template::Named(m.name.clone()),
                        None => return,
                    },
                };
                self.midi.devices.set(&port, |d| d.template = to);
                self.greet_again();
            }
            Md::KeepTies => {
                let ties = self.links().on(&key);
                let Some(dir) = dir.filter(|_| !ties.is_empty()) else { return };
                match tie_sets::keep(&dir, &key, &ties) {
                    Ok(name) => say(s, format!("{} ties kept as {name}", ties.len())),
                    Err(e) => say(s, format!("They could not be kept: {e}")),
                }
                self.find_kept();
            }
            Md::PutTies(n) => {
                let (Some(name), Some(dir)) = (kept(n), dir) else { return };
                match tie_sets::read(&dir, &name, &key) {
                    Ok(ties) => {
                        say(s, format!("{} ties of {name} are on it", ties.len()));
                        self.midi.panel.tie = None;
                        self.links().put_on(&key, ties);
                        self.keep_links();
                    }
                    Err(e) => say(s, format!("{name} does not open: {e}")),
                }
            }
            Md::DropTies(n) => {
                let (Some(name), Some(dir)) = (kept(n), dir) else { return };
                match tie_sets::forget(&dir, &name) {
                    Ok(()) => say(s, format!("{name} is forgotten; what is tied now stays")),
                    Err(e) => say(s, format!("{name} could not be forgotten: {e}")),
                }
                self.find_kept();
            }
            _ => {}
        }
    }

    /// What the device's knobs do as they come: the template chosen and its controls, then the ties kept.
    fn template_rows(&mut self, p: &mut Painter, s: &mut State, (mut at, view): (Rect, Rect), h: f32) -> f32 {
        let t = |x: Md| Target::Create(Cr::Midi(x));
        let Some(port) = self.midi.panel.device.port.clone() else { return at.y };
        let (maps, d) = (self.maps(), self.midi.devices.of(&port));
        let found = crate::create::gear::find(maps.iter(), &port).map(|m| m.name.as_str());
        let auto = found.map_or("By its name: none known".to_owned(), |n| format!("By its name: {n}"));
        let named = |n: &str| matches!(&d.template, Template::Named(x) if x == n);
        let first =
            [(auto.as_str(), d.template == Template::Auto, 0), ("None", d.template == Template::None, 1)].into_iter();
        let each = maps.iter().enumerate().take(250).map(|(i, m)| (m.name.as_str(), named(&m.name), i as u8 + 2));
        let items = first.chain(each).map(|(label, on, n)| (label, on, t(Md::Template(n))));
        at.y = kit::choices(p, s, (at, view), "Its knobs work as a", h, items);
        if let Some(map) = self.midi.devices.map(&port, &maps) {
            for (control, does) in map.says() {
                let b = Rect::new(at.x, at.y, at.w, 20.0);
                if kit::within(view, b) {
                    p.text_in(b.x, b.y + 14.0, b.w * 0.5 - kit::S2, SMALL, &control);
                    let ink = Style { colour: kit::TEXT, ..SMALL };
                    p.text_in(b.x + b.w * 0.5, b.y + 14.0, b.w * 0.5, ink, &does);
                }
                at.y += b.h;
            }
            at.y += kit::S2;
        }
        let kept = self.midi.panel.device.kept.clone();
        let tied = self.links().on(&port_key(&port)).len();
        if kept.is_empty() && tied == 0 {
            return at.y;
        }
        if kit::within(view, Rect::new(at.x, at.y, 1.0, 14.0)) {
            p.text(at.x, at.y + 11.0, kit::CAPTION, "Ties kept to use again");
        }
        at.y += kit::S4;
        for (n, name) in kept.iter().enumerate() {
            let b = Rect::new(at.x, at.y, at.w, 48.0);
            at.y += b.h + kit::S1;
            if !kit::within(view, b) {
                continue;
            }
            p.outlined(b.x, b.y, b.w, b.h, kit::R2, kit::INK3, 1.0, kit::LINE_SOFT);
            p.text_in(b.x + kit::S3, b.y + 28.0, b.w - 168.0, BODY, name);
            let x = b.x + b.w - 152.0;
            kit::small(p, s, Rect::new(x, b.y, 76.0, b.h), "Put on it", Look::Quiet, t(Md::PutTies(n as u8)));
            kit::small(p, s, Rect::new(x + 76.0, b.y, 76.0, b.h), "Forget", Look::Quiet, t(Md::DropTies(n as u8)));
        }
        if tied == 0 {
            return at.y;
        }
        let label = if tied == 1 { "Keep its tie".to_owned() } else { format!("Keep its {tied} ties") };
        kit::choices(p, s, (Rect { y: at.y - kit::S2, ..at }, view), "", h, [(label.as_str(), false, t(Md::KeepTies))])
    }

    pub(super) fn zone_press(&mut self, t: Zn) {
        let Some(port) = self.midi.panel.device.port.clone() else { return };
        if let Zn::Hear(i, upper) = t {
            let waits = &mut self.midi.panel.device.waits;
            *waits = if *waits == Some((i, upper)) { None } else { Some((i, upper)) };
            return;
        }
        self.midi.panel.device.waits = None;
        self.edit();
        let ids: Vec<u16> = self.project.channels.iter().map(|c| c.id).collect();
        let step = |v: u8, by: i8| (i16::from(v) + i16::from(by)).clamp(0, 127) as u8;
        match t {
            Zn::Add(over) => {
                self.project.add_zone(&port, over);
            }
            Zn::Gone(i) if i < self.project.zones.len() => {
                self.project.zones.remove(i);
            }
            Zn::To(i, by) => {
                let Some(z) = self.project.zones.get_mut(i) else { return };
                // What is open, every MIDI channel its own, then the rack from its top.
                let at = match z.to {
                    To::Open => 0,
                    To::Each => 1,
                    To::Channel(id) => ids.iter().position(|x| *x == id).map_or(0, |c| c + 2),
                };
                let n = ids.len() + 2;
                z.to = match (at as isize + isize::from(by)).rem_euclid(n as isize) as usize {
                    0 => To::Open,
                    1 => To::Each,
                    c => To::Channel(ids[c - 2]),
                };
            }
            Zn::End(i, upper, by) => {
                let Some(z) = self.project.zones.get_mut(i) else { return };
                if upper {
                    z.high = step(z.high, by).max(z.low);
                } else {
                    z.low = step(z.low, by).min(z.high);
                }
            }
            Zn::Shift(i, by) => {
                if let Some(z) = self.project.zones.get_mut(i) {
                    z.shift = z.shift.saturating_add(by).clamp(-SHIFT, SHIFT);
                }
            }
            Zn::Gone(_) | Zn::Hear(..) => {}
        }
    }

    /// The hue of what a stretch plays, and its name.
    fn zone_plays(&self, to: To) -> (u32, String) {
        let of = |c: usize| {
            let colour = usize::from(self.project.channels[c].colour);
            if colour > 0 { sugar_ui::rgb(COLOURS[colour % COLOURS.len()]) } else { look::hue(c) }
        };
        let open = (SUGAR, "The open channel".to_owned());
        match to {
            To::Open => open,
            To::Each => (kit::NOTE, "By MIDI channel".into()),
            To::Channel(id) => match self.project.channels.iter().position(|c| c.id == id) {
                Some(c) => (of(c), self.project.channels[c].name.clone()),
                None => open,
            },
        }
    }

    /// What the stretches of the device on `port` play, in a line.
    pub(super) fn plays_what(&self, port: &str) -> String {
        let names: Vec<String> =
            self.project.zones_of(port).iter().map(|&i| self.zone_plays(self.project.zones[i].to).1).collect();
        format!("Plays {}", names.join(", "))
    }

    /// Every key there is, over bars of what each stretch plays; the keys held are lit.
    fn draw_stretches(&self, p: &mut Painter, r: Rect, zones: &[usize]) {
        kit::well(p, r);
        let (x, w) = (r.x + kit::S1, (r.w - 2.0 * kit::S1) / 128.0);
        let bars = 6.0 * zones.len().max(1) as f32;
        let (top, high) = (r.y + kit::S1 + bars, r.h - 2.0 * kit::S1 - bars);
        for key in 0..128u8 {
            let k = x + f32::from(key) * w;
            let held = self.midi.panel.device.down >> key & 1 == 1;
            if look::black(key) {
                p.rect(k, top, w, high * 0.6, 0.0, if held { look::HEAD } else { kit::INK3 });
            } else {
                p.rect(k, top, w - 0.5, high, 0.0, if held { look::HEAD } else { kit::TEXT3 });
            }
        }
        for (n, &i) in zones.iter().enumerate() {
            let z = &self.project.zones[i];
            let keys = f32::from(z.high - z.low) + 1.0;
            let hue = self.zone_plays(z.to).0;
            p.rect(x + f32::from(z.low) * w, r.y + kit::S1 + n as f32 * 6.0, keys * w, 4.0, 2.0, hue);
        }
    }

    /// The page of the device on `port`: its keys on the left, how it is read on the right.
    pub(super) fn device_page(&mut self, p: &mut Painter, s: &mut State, r: Rect, port: &str) {
        let t = |x: Md| Target::Create(Cr::Midi(x));
        let h = if r.w >= super::WIDE { 40.0 } else { kit::TOUCH };
        let two = r.w >= 620.0;
        let w = if two { (r.w - 3.0 * kit::S3) / 2.0 } else { r.w - 2.0 * kit::S3 };
        self.sheet.ground(s, r);
        let top = r.y + kit::S2 - self.sheet.scroll;
        let mut left = Rect::new(r.x + kit::S3, top, w, r.h);
        let head = Rect::new(left.x, left.y, w, kit::TOUCH);
        if kit::within(r, head) {
            let back = Rect::new(head.x, head.y, 84.0, head.h);
            kit::small_tool(p, s, back, (Some(Icon::Left), "Back"), Look::Quiet, t(Md::Shut));
            p.text_in(head.x + 92.0, head.y + 29.0, head.w - 92.0, kit::TITLE, port);
        }
        left.y += head.h + kit::S2;
        let zones = self.project.zones_of(port);
        let keys = Rect::new(left.x, left.y, w, 56.0 + 6.0 * zones.len() as f32);
        if kit::within(r, keys) {
            self.draw_stretches(p, keys, &zones);
        }
        left.y += keys.h + kit::S2;
        if zones.is_empty() {
            let b = Rect::new(left.x, left.y, w, 20.0);
            if kit::within(r, b) {
                p.text_in(b.x, b.y + 14.0, w, SMALL, "Every key plays the open channel, pads play the rack");
            }
            left.y += b.h + kit::S1;
        }
        for &i in &zones {
            left.y = self.zone_card(p, s, (left, r), i);
        }
        let add = |zones: &[usize]| match zones.is_empty() {
            true => vec![("Choose what it plays", false, t(Md::Zone(Zn::Add(false))))],
            false => vec![
                ("Split the keys", false, t(Md::Zone(Zn::Add(false)))),
                ("Layer another sound", false, t(Md::Zone(Zn::Add(true)))),
            ],
        };
        left.y = kit::choices(p, s, (left, r), "", h, add(&zones));
        let d = self.midi.devices.of(port);
        let mut right = if two { Rect::new(left.x + w + kit::S3, top, w, r.h) } else { left };
        if kit::within(r, Rect::new(right.x, right.y, 1.0, 14.0)) {
            p.text(right.x, right.y + 11.0, kit::CAPTION, "Listens to");
        }
        let hears = Rect::new(right.x, right.y + kit::S4, w.min(300.0), ROW);
        if kit::within(r, hears) {
            p.outlined(hears.x, hears.y, hears.w, hears.h, kit::R2, kit::INK3, 1.0, kit::LINE_SOFT);
            let label = d.only.map_or("Every MIDI channel".into(), |c| format!("MIDI channel {}", c + 1));
            stepper(p, s, hears, (&label, false), (Md::Only(-1), None, Md::Only(1)));
        }
        right.y += kit::S4 + ROW + kit::S3;
        let as_all = [("As the others", d.curve.is_none(), t(Md::Touch(None)))];
        let own = CURVES.iter().enumerate().map(|(i, c)| (*c, d.curve == Some(i as u8), t(Md::Touch(Some(i as u8)))));
        right.y = kit::choices(p, s, (right, r), "Its keys are struck", h, as_all.into_iter().chain(own));
        let work = [("Work Create", d.knobs, t(Md::Knobs(true))), ("Do nothing", !d.knobs, t(Md::Knobs(false)))];
        right.y = kit::choices(p, s, (right, r), "Its knobs and buttons", h, work);
        if d.knobs {
            right.y = self.template_rows(p, s, (right, r), h);
        }
        self.sheet.end(left.y.max(right.y) - top, r.h - kit::S2);
    }

    /// One stretch of keys: what it plays, from which key to which, and moved how far. Returns where it ends.
    fn zone_card(&mut self, p: &mut Painter, s: &mut State, (at, view): (Rect, Rect), i: usize) -> f32 {
        let z = self.project.zones[i].clone();
        let (hue, name) = self.zone_plays(z.to);
        let b = Rect::new(at.x, at.y, at.w, 3.0 * ROW + 2.0 * kit::S1);
        let end = b.y + b.h + kit::S2;
        // Drawn row by row, so a card half scrolled in shows what is.
        let row = |n: usize| Rect::new(b.x + kit::S1, b.y + kit::S1 + n as f32 * ROW, b.w - 2.0 * kit::S1, ROW);
        let seen = |n: usize| kit::within(view, row(n));
        let (from, to) = (b.y.max(view.y), (b.y + b.h).min(view.y + view.h));
        if to - from > 2.0 * kit::R2 {
            p.outlined(b.x, from, b.w, to - from, kit::R2, kit::INK3, 1.0, kit::LINE_SOFT);
            p.rect(b.x + 1.0, from + kit::S2, 2.5, to - from - 2.0 * kit::S2, 1.25, hue);
        }
        let zn = |x: Zn| Md::Zone(x);
        if seen(0) {
            let r = row(0);
            let gone = Rect::new(r.x + r.w - 76.0, r.y, 76.0, r.h);
            kit::small(p, s, gone, "Remove", Look::Quiet, Target::Create(Cr::Midi(zn(Zn::Gone(i)))));
            let r = Rect::new(r.x, r.y, r.w - 80.0, r.h);
            let (back, on) = (Rect::new(r.x, r.y, ROW, r.h), Rect::new(r.x + r.w - ROW, r.y, ROW, r.h));
            for (b, mark, by) in [(back, Icon::Left, -1), (on, Icon::Right, 1)] {
                let t = Target::Create(Cr::Midi(zn(Zn::To(i, by))));
                let (d, ink) = kit::face(p, s, b, Look::Quiet, t);
                kit::icon(p, (d.x + d.w * 0.5, d.y + d.h * 0.5), 8.0, mark, ink);
                hit(s, b, t);
            }
            let mid = Rect::new(r.x + ROW, r.y, r.w - 2.0 * ROW, r.h);
            let ink = look::mix(hue, look::HEAD, 0.45);
            kit::centred(p, mid, Style { colour: ink, ..BODY }, &name);
        }
        let waits = self.midi.panel.device.waits;
        for upper in [false, true].into_iter().filter(|_| seen(1)) {
            let (r, half) = (row(1), row(1).w * 0.5);
            let waiting = waits == Some((i, upper));
            let key = look::name(if upper { z.high } else { z.low });
            let label = match waiting {
                true => "Play it".to_owned(),
                false => format!("{} {key}", if upper { "To" } else { "From" }),
            };
            let r = Rect::new(r.x + if upper { half } else { 0.0 }, r.y, half, r.h);
            let steps = (zn(Zn::End(i, upper, -1)), Some(zn(Zn::Hear(i, upper))), zn(Zn::End(i, upper, 1)));
            stepper(p, s, r, (&label, waiting), steps);
        }
        if seen(2) {
            let r = row(2);
            let label = match z.shift {
                0 => "As played".to_owned(),
                n if n % 12 == 0 => format!("{:+} octave{}", n / 12, if n.abs() == 12 { "" } else { "s" }),
                n => format!("{n:+} semitones"),
            };
            for (x, label, by) in [(r.x, "-12", -12), (r.x + r.w - ROW, "+12", 12)] {
                let t = Target::Create(Cr::Midi(zn(Zn::Shift(i, by))));
                kit::small(p, s, Rect::new(x, r.y, ROW, r.h), label, Look::Quiet, t);
            }
            let mid = Rect::new(r.x + ROW, r.y, r.w - 2.0 * ROW, r.h);
            stepper(p, s, mid, (&label, false), (zn(Zn::Shift(i, -1)), None, zn(Zn::Shift(i, 1))));
        }
        end
    }
}

#[cfg(test)]
mod tests {
    use super::super::browser_files::DEVICES;
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::View;

    fn tap(s: &mut State, m: Md) {
        let t = Target::Create(Cr::Midi(m));
        paint_at(s, 1920.0, 1080.0);
        let r = s.rect_of(t).unwrap_or_else(|| panic!("{m:?} is on the screen"));
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(Cr::Midi(m), at);
        s.create_release(Cr::Midi(m), at);
    }

    #[test]
    fn a_keyboard_is_split_by_playing_the_key_and_each_part_given_its_channel() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        (s.create.files, s.create.sheet.tab) = (true, DEVICES);
        s.create.show_device(Some("Keys 61".into()));
        for z in [Zn::Add(false), Zn::Add(false), Zn::To(1, -1), Zn::Shift(1, 12), Zn::Shift(1, 1), Zn::Hear(0, true)] {
            tap(&mut s, Md::Zone(z));
        }
        assert!(!s.create.key_shown("Another", [0x90, 50, 90]), "another keyboard says nothing here");
        assert!(s.create.key_shown("Keys 61", [0x90, 50, 90]) && !s.create.key_shown("Keys 61", [0x90, 51, 90]));
        for m in [Md::Zone(Zn::End(1, false, -1)), Md::Only(1), Md::Touch(Some(2)), Md::Knobs(false)] {
            tap(&mut s, m);
        }
        tap(&mut s, Md::Knobs(true));
        tap(&mut s, Md::Template(3));
        let name = s.create.maps()[1].name.clone();
        assert_eq!(s.create.midi.devices.of("Keys 61").template, Template::Named(name));
        for m in [Md::Template(0), Md::Knobs(false)] {
            tap(&mut s, m);
        }
        let c = &s.create;
        let last = c.project.channels.last().unwrap().id;
        let z = &c.project.zones;
        assert_eq!((z[0].low, z[0].high, z[0].to), (0, 50, To::Open));
        assert_eq!((z[1].low, z[1].high, z[1].shift, z[1].to), (59, 127, 13, To::Channel(last)));
        let d = c.midi.devices.of("Keys 61");
        assert_eq!((d.only, d.curve, d.knobs), (Some(0), Some(2), false));
        // Every part of it is reached on a phone, held either way, by scrolling.
        for (w, h) in [(915.0, 412.0), (412.0, 915.0), (360.0, 800.0)] {
            let mut seen = Vec::new();
            for k in 0..40 {
                s.create.sheet.scroll = k as f32 * 60.0;
                paint_at(&mut s, w, h);
                for x in s.hits.iter() {
                    let (r, Target::Create(Cr::Midi(m))) = (x.rect, x.target) else { continue };
                    assert!(r.x >= 0.0 && r.x + r.w <= w + 1.0 && r.y + r.h <= h + 1.0, "{w}: {m:?} {r:?}");
                    assert!(r.h >= 47.0 && r.w >= 44.0, "{w}: {m:?} {r:?}");
                    if !seen.contains(&m) {
                        seen.push(m);
                    }
                }
            }
            for m in [Md::Zone(Zn::Gone(1)), Md::Zone(Zn::Shift(1, -12)), Md::Zone(Zn::Add(true)), Md::Knobs(true)] {
                assert!(seen.contains(&m), "{w}: {m:?}");
            }
        }
        s.create.sheet.scroll = 0.0;
        tap(&mut s, Md::Zone(Zn::Gone(1)));
        tap(&mut s, Md::Shut);
        assert!(s.create.project.zones.len() == 1 && s.create.midi.panel.device.port.is_none());
    }
}
