//! The FILE sheet's list of what MIDI learn tied, and the chosen tie's own settings: how its control is read, the
//! stretch of the knob it covers, how that is bent, and which device it is on.

use djsugar_controllers::learn::{Binding, Mode, Source};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::kit::{Icon, Look};
use super::midi_device::stepper;
use super::midi_panel::{LINE, Md};
use super::style_canvas as look;
use super::{BODY, Cr, Create, SMALL, SUGAR, hit, kit, say};
use crate::create::links::{OPEN, Tie, mode_name, source_name};
use crate::state::{State, Target};

/// What a press on the chosen tie's settings does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Td {
    /// Chosen, or let be when it is.
    Pick(usize),
    Way(Mode),
    /// The low or high end of its stretch moved by this many hundredths.
    End(bool, i8),
    Bend(i8),
    Flip,
    /// Any device's control does it, or only the one it was learned on.
    Any(bool),
    Again,
    /// It works in this song alone, or in every one.
    Here(bool),
    /// A control learned again keeps what it did before, or leaves it.
    Several(bool),
}

/// A bend's steps from one end to the other.
const BENDS: f32 = 4.0;

/// The ways a control can be read for what it is tied to.
pub fn ways(b: &Binding) -> &'static [Mode] {
    match b.source {
        // An action is pressed.
        _ if b.param.starts_with("do ") => &[],
        Source::Note { .. } => &[Mode::Toggle, Mode::Gate, Mode::Absolute],
        Source::Program { .. } => &[Mode::Toggle, Mode::Gate],
        Source::Control { .. } => {
            &[Mode::Absolute, Mode::Relative, Mode::Signed, Mode::Offset, Mode::Toggle, Mode::Gate]
        }
        _ => &[Mode::Absolute],
    }
}

impl Create {
    /// The place among the ties of the one whose settings are open.
    fn tie_shown(&mut self) -> Option<usize> {
        let key = self.midi.panel.tie.clone()?;
        self.links().all().iter().position(|b| b.param == key)
    }

    pub(super) fn tied_press(&mut self, s: &mut State, t: Td) {
        if let Td::Several(on) = t {
            self.links().set_several(on);
            return self.keep_links();
        }
        if let Td::Pick(i) = t {
            let key = self.links().all().get(i).map(|b| b.param.clone());
            let was = &mut self.midi.panel.tie;
            *was = if *was == key { None } else { key };
            return;
        }
        let Some(i) = self.tie_shown() else { return };
        let Some(b) = self.links().all().get(i).cloned() else { return };
        if t == Td::Again {
            if let Some(tie) = Tie::parse(&b.param) {
                self.learning = true;
                self.links().arm(&tie);
                say(s, "Move the control on your gear".into());
            }
            return;
        }
        if let Td::Here(on) = t {
            self.links().set_in_song(i, on);
            return self.keep_links();
        }
        let heard = self.midi.panel.last_heard().map(crate::create::devices::port_key);
        let step = |v: f32, by: i8| ((v * 100.0).round() + f32::from(by)).clamp(0.0, 100.0) / 100.0;
        self.links().change(i, |b| match t {
            Td::Way(mode) => b.mode = mode,
            Td::End(false, by) => b.low = step(b.low, by),
            Td::End(true, by) => b.high = step(b.high, by),
            Td::Bend(by) => b.bend = ((b.bend * BENDS).round() + f32::from(by)).clamp(-BENDS, BENDS) / BENDS,
            Td::Flip => std::mem::swap(&mut b.low, &mut b.high),
            Td::Any(true) => b.port.clear(),
            // The device it is on now is the one last heard from.
            Td::Any(false) if b.port.is_empty() => b.port = heard.unwrap_or_default(),
            Td::Any(false) | Td::Pick(_) | Td::Again | Td::Several(_) | Td::Here(_) => {}
        });
        self.keep_links();
    }

    /// What a tie moves, in words.
    fn tie_name(&self, key: &str) -> String {
        match Tie::parse(key) {
            Some(Tie::Do(name) | Tie::Turn(name)) => super::capital(&super::midi_touch::words(&name)),
            Some(Tie::Knob(id)) => {
                let at = Tie::at(id, self.channel, self.open_strip());
                let name = self.project.knob_label(at).unwrap_or_else(|| "Not in this project".into());
                if id.strip == OPEN { format!("Open: {name}") } else { name }
            }
            None => key.to_owned(),
        }
    }

    /// Where a tied knob's control would put it at `u` of its travel, in the knob's own words.
    fn tie_value(&self, b: &Binding, u: f32) -> String {
        let id = match Tie::parse(&b.param) {
            Some(Tie::Knob(id)) => Tie::at(id, self.channel, self.open_strip()),
            _ => return format!("{:.0} %", u * 100.0),
        };
        self.knob_at(id, u).map_or_else(|| format!("{:.0} %", u * 100.0), |(v, unit)| v + unit)
    }

    /// Every control tied to one of the gear's, and the chosen one's settings beside or under it.
    pub(super) fn tied_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let t = |x: Md| Target::Create(Cr::Midi(x));
        self.sheet.ground(s, r);
        let ties = self.links().all().to_vec();
        let shown = self.tie_shown();
        if ties.is_empty() {
            let how = "Press Learn, touch any knob, fader or button here, then move the one on your gear";
            kit::empty(p, r, Icon::Link, "Nothing is tied yet", how);
            return;
        }
        let h = if r.w >= super::WIDE { 40.0 } else { kit::TOUCH };
        let two = r.w >= 700.0;
        let w = if two { (r.w - 3.0 * kit::S3) / 2.0 } else { r.w - 2.0 * kit::S3 };
        let top = r.y + kit::S2 - self.sheet.scroll;
        let mut at = Rect::new(r.x + kit::S3, top, w, r.h);
        let several = self.links().several();
        let moves = [
            ("Leaves what it did", !several, t(Md::Tie(Td::Several(false)))),
            ("Does both", several, t(Md::Tie(Td::Several(true)))),
        ];
        at.y = kit::choices(p, s, (at, r), "A control learned again", h, moves);
        let mut side = top;
        for (i, b) in ties.iter().enumerate() {
            let line = Rect::new(at.x, at.y, w, LINE - kit::S1);
            at.y += LINE;
            let chosen = shown == Some(i);
            if kit::within(r, line) {
                let pick = t(Md::Tie(Td::Pick(i)));
                p.outlined(line.x, line.y, line.w, line.h, kit::R2, kit::INK3, 1.0, kit::LINE_SOFT);
                kit::row(p, s, line, chosen, pick);
                let room = line.w - 76.0 - 2.0 * kit::S3;
                p.text_in(line.x + kit::S3, line.y + 20.0, room, BODY, &self.tie_name(&b.param));
                let mut from = source_name(b.source);
                if !b.port.is_empty() {
                    from = format!("{from} on {}", b.port);
                }
                p.text_in(line.x + kit::S3, line.y + 37.0, room, Style { colour: kit::TEXT2, ..SMALL }, &from);
                hit(s, Rect::new(line.x, line.y, line.w - 76.0, line.h), pick);
                let gone = Rect::new(line.x + line.w - 76.0, line.y, 76.0, line.h);
                kit::small(p, s, gone, "Forget", Look::Quiet, t(Md::Forget(i)));
            }
            if chosen && two {
                side = self.tie_page(p, s, (Rect::new(at.x + w + kit::S3, top, w, r.h), r), b);
            } else if chosen {
                at.y = self.tie_page(p, s, (at, r), b);
            }
        }
        self.sheet.end(at.y.max(side) - top, r.h - kit::S2);
    }

    /// The settings of tie `b`; where they end.
    fn tie_page(&mut self, p: &mut Painter, s: &mut State, (mut at, view): (Rect, Rect), b: &Binding) -> f32 {
        let t = |x: Td| Target::Create(Cr::Midi(Md::Tie(x)));
        let h = if view.w >= super::WIDE { 40.0 } else { kit::TOUCH };
        let modes = ways(b);
        if modes.len() > 1 {
            let items = modes.iter().map(|m| (mode_name(*m), *m == b.mode, t(Td::Way(*m))));
            at.y = kit::choices(p, s, (at, view), "Its control is", h, items);
        }
        if !b.param.starts_with("do ") {
            let pic = Rect::new(at.x, at.y, at.w, 72.0);
            if kit::within(view, pic) {
                self.draw_travel(p, pic, b);
            }
            at.y += pic.h + kit::S1;
            let half = at.w * 0.5;
            let ends = Rect::new(at.x, at.y, at.w, kit::TOUCH);
            let md = |x: Td| Md::Tie(x);
            if kit::within(view, ends) {
                for (x, upper, v) in [(ends.x, false, b.low), (ends.x + half, true, b.high)] {
                    let label = format!("{} {}", if upper { "To" } else { "From" }, self.tie_value(b, v));
                    let r = Rect::new(x, ends.y, half, ends.h);
                    stepper(p, s, r, (&label, false), (md(Td::End(upper, -5)), None, md(Td::End(upper, 5))));
                }
            }
            at.y += ends.h;
            let bend = Rect::new(at.x, at.y, half, kit::TOUCH);
            if kit::within(view, bend) {
                let label = match b.bend {
                    v if v > 0.0 => "Starts slow",
                    v if v < 0.0 => "Starts fast",
                    _ => "Even",
                };
                stepper(p, s, bend, (label, false), (md(Td::Bend(-1)), None, md(Td::Bend(1))));
                let turn = Rect::new(at.x + half, at.y, half, bend.h);
                kit::small(p, s, turn, "Turn it round", Look::Quiet, t(Td::Flip));
            }
            at.y += bend.h + kit::S2;
        }
        let only = if b.port.is_empty() { "The one last moved" } else { b.port.as_str() };
        let on = [("Any device", b.port.is_empty(), t(Td::Any(true))), (only, !b.port.is_empty(), t(Td::Any(false)))];
        at.y = kit::choices(p, s, (at, view), "It is on", h, on);
        let own = self.tie_shown().is_some_and(|i| self.links().in_song(i));
        let works = [("This song", own, t(Td::Here(true))), ("Every song", !own, t(Td::Here(false)))];
        at.y = kit::choices(p, s, (at, view), "It works in", h, works);
        kit::choices(p, s, (at, view), "", h, [("Learn it again", false, t(Td::Again))])
    }

    /// The knob's way over its control's travel: from the low end to the high one, and where it stands.
    fn draw_travel(&self, p: &mut Painter, r: Rect, b: &Binding) {
        kit::well(p, r);
        let at = |u: f32, v: f32| (r.x + kit::S2 + u * (r.w - 2.0 * kit::S2), r.y + r.h - kit::S2 - v * (r.h - 16.0));
        // Along the knob evenly, as its place tells where the control stands for each.
        const N: usize = 40;
        let mut was: Option<(f32, f32)> = None;
        for n in 0..=N {
            let v = b.low + (b.high - b.low) * n as f32 / N as f32;
            let u = if b.low == b.high { n as f32 / N as f32 } else { b.place(v) };
            let q = at(u, v);
            if let Some(w) = was {
                p.line(w, q, 2.0, SUGAR);
            }
            was = Some(q);
        }
        if let Some(v) = Tie::parse(&b.param).and_then(|t| self.tied(&t)) {
            let q = at(b.place(v), v);
            p.disc(q.0, q.1, 4.0, look::HEAD, look::HEAD);
        }
    }
}

#[cfg(test)]
mod tests {
    use djsugar_studio::param::{ParamId, STRIP_GAIN, Slot};

    use super::super::browser_files::TIED;
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::View;

    fn tap(s: &mut State, m: Md) {
        paint_at(s, 1920.0, 1080.0);
        let r = s.rect_of(Target::Create(Cr::Midi(m))).unwrap_or_else(|| panic!("{m:?} is on the screen"));
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(Cr::Midi(m), at);
        s.create_release(Cr::Midi(m), at);
    }

    #[test]
    fn a_tie_is_set_up_on_its_own_page_and_the_gear_follows_it() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        (s.create.files, s.create.sheet.tab) = (true, TIED);
        paint_at(&mut s, 1920.0, 1080.0);
        let gain = ParamId::new(1, Slot::Strip, STRIP_GAIN);
        for (tie, m) in [(Tie::Knob(gain), [0xb0, 40, 9]), (Tie::Do("play".into()), [0x90, 60, 100])] {
            s.create.links().arm(&tie);
            s.create.links().message("Box", &m, |_| None);
        }
        s.create.links().jump = true;
        s.create.keep_links();
        let at = s.create.links().all().iter().position(|b| b.param != "do play").unwrap();
        for x in [Td::Pick(at), Td::End(false, 5), Td::End(true, -5), Td::End(true, -5), Td::Bend(1), Td::Flip] {
            tap(&mut s, Md::Tie(x));
        }
        let b = s.create.links().all()[at].clone();
        assert_eq!((b.low, b.high, b.bend, b.port.as_str()), (0.9, 0.05, 0.25, "Box"));
        s.with_create(|c, s| c.take_move(s, "Box", [0xb0, 40, 127]));
        assert!((s.create.project.strips[1].volume - 0.05).abs() < 1e-3, "turned round, it stops at the low end");
        s.with_create(|c, s| c.take_move(s, "Other", [0xb0, 40, 0]));
        assert!((s.create.project.strips[1].volume - 0.05).abs() < 1e-3, "another box is not heard");
        // The strip is this song's, so is its tie; another song knows nothing of it.
        assert_eq!(s.create.project.ties.len(), 1);
        let song = std::mem::take(&mut s.create.project);
        s.with_create(|c, s| c.take_moves(s));
        assert_eq!(s.create.links().all().len(), 1);
        s.create.project = song;
        s.with_create(|c, s| c.take_moves(s));
        assert!(s.create.tie_shown().is_some(), "back in its song, it is the one shown again");
        tap(&mut s, Md::Tie(Td::Here(false)));
        assert!(s.create.project.ties.is_empty());
        let tie = |s: &mut State| s.create.links().all().iter().find(|b| b.param != "do play").unwrap().clone();
        for x in [Td::Any(true), Td::Way(Mode::Relative), Td::Several(true), Td::Again] {
            tap(&mut s, Md::Tie(x));
        }
        assert!(s.create.learning && s.create.armed() && s.create.links().several());
        assert!(tie(&mut s).port.is_empty());
        s.create.links().cancel();
        tap(&mut s, Md::Tie(Td::Any(false)));
        assert_eq!(tie(&mut s).port, "Other", "the one last moved");
        s.create.midi.panel.hear("Third", [0x90, 1, 1]);
        tap(&mut s, Md::Tie(Td::Any(false)));
        assert_eq!(tie(&mut s).port, "Other", "pressed again it stays");
        for (w, h) in [(915.0, 412.0), (412.0, 915.0), (360.0, 800.0)] {
            let mut seen = Vec::new();
            for k in 0..30 {
                s.create.sheet.scroll = k as f32 * 60.0;
                paint_at(&mut s, w, h);
                for x in s.hits.iter() {
                    let (r, Target::Create(Cr::Midi(m))) = (x.rect, x.target) else { continue };
                    assert!(r.x >= 0.0 && r.x + r.w <= w + 1.0 && r.y + r.h <= h + 1.0, "{w}: {m:?} {r:?}");
                    assert!(r.h >= 47.0 && r.w >= 47.0, "{w}: {m:?} {r:?}");
                    seen.push(m);
                }
            }
            for x in [Td::Pick(1), Td::Again, Td::Flip, Td::Way(Mode::Gate), Td::End(true, 5)] {
                assert!(seen.contains(&Md::Tie(x)), "{w}: {x:?}");
            }
        }
    }
}
