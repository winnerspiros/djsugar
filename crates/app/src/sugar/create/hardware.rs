//! A channel that plays a hardware synth, in the SOUND section: its port, MIDI channel, bank and program, and the
//! synth's knobs as MIDI controllers, turned, automated and tied like any other knob.

use djsugar_studio::param::{ParamId, Slot};
use sugar_layout::Rect;
use sugar_ui::Painter;

use super::fxui::{Dial, dial};
use super::midi_device::stepper;
use super::midi_panel::Md;
use super::style_canvas as look;
use super::{Cr, Create, hit, kit};
use crate::create::outside::{CONTROLS, control};
use crate::create::{CHANNEL_KNOB, MidiOut, Sound};
use crate::state::{State, Target};

/// What a press on the synth's page does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hw {
    Port(i8),
    Channel(i8),
    Bank(i8),
    Program(i8),
    /// The list of controllers to have as knobs, and one of them put on or taken off.
    Choose,
    Knob(u8),
    /// The knobs no more sent than when the channel was new.
    Unset,
    /// The studio's own sounds, to have one of them play the channel instead; and back.
    Sounds,
}

/// A knob's cell.
const CELL: (f32, f32) = (84.0, 104.0);

impl Create {
    /// The synth the open channel plays, if it does.
    fn synth(&self) -> Option<&MidiOut> {
        match &self.project.channels[self.channel].sound {
            Sound::Midi(m) => Some(m),
            _ => None,
        }
    }

    /// Whether the SOUND section shows the synth's page.
    pub(super) fn hardware_shown(&self) -> bool {
        self.synth().is_some() && self.midi.panel.sounds != Some(self.project.channels[self.channel].id)
    }

    pub(super) fn hardware_press(&mut self, t: Hw) {
        let id = self.project.channels[self.channel].id;
        match t {
            Hw::Choose => {
                self.midi.panel.choosing ^= true;
                self.sheet.scroll = 0.0;
                return;
            }
            Hw::Sounds => {
                self.midi.panel.sounds = if self.midi.panel.sounds == Some(id) { None } else { Some(id) };
                return;
            }
            Hw::Port(_) => self.find_gear(),
            _ => {}
        }
        let ports = self.midi.panel.synths.clone();
        self.edit();
        let Sound::Midi(m) = &mut self.project.channels[self.channel].sound else { return };
        // Below the first is none: the synth stays on its own.
        let step = |now: Option<u16>, by: i8, last: i32| {
            let n = now.map_or(-1, i32::from) + i32::from(by);
            u16::try_from(n.min(last)).ok()
        };
        match t {
            Hw::Port(by) if !ports.is_empty() => {
                let n = ports.len() as isize;
                let at = ports.iter().position(|p| *p == m.port).map(|i| i as isize + isize::from(by));
                m.port.clone_from(&ports[at.unwrap_or(0).rem_euclid(n) as usize]);
            }
            Hw::Channel(by) => m.channel = (i16::from(m.channel) + i16::from(by)).rem_euclid(16) as u8,
            Hw::Bank(by) => m.bank = step(m.bank, by, 16_383),
            Hw::Program(by) => m.program = step(m.program.map(u16::from), by, 127).map(|n| n as u8),
            Hw::Knob(n) => m.toggle(n),
            Hw::Unset => m.controls.iter_mut().for_each(|c| c.1 = None),
            Hw::Port(_) | Hw::Choose | Hw::Sounds => {}
        }
    }

    /// The synth's page in `r`.
    pub(super) fn hardware(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(m) = self.synth().cloned() else { return };
        let t = |x: Hw| Target::Create(Cr::Midi(Md::Hard(x)));
        self.sheet.ground(s, r);
        let top = r.y + kit::S2 - self.sheet.scroll;
        let (x, w) = (r.x + kit::S3, r.w - 2.0 * kit::S3);
        // Four values to step, as many to a row as have room.
        let per = if w >= 960.0 { 4 } else { 2 };
        let gap = kit::S2;
        let cw = (w - gap * (per - 1) as f32) / per as f32;
        let port = match m.port.as_str() {
            "" if self.midi.panel.synths.is_empty() => "Plug a synth in, then +",
            "" => "Pick its port",
            name => name,
        };
        let program = m.program.map_or("Program as it is".into(), |n| format!("Program {}", u16::from(n) + 1));
        let bank = m.bank.map_or("Bank as it is".into(), |n| format!("Bank {}", n + 1));
        let values = [
            (port.to_owned(), Hw::Port(-1), Hw::Port(1)),
            (format!("MIDI channel {}", m.channel + 1), Hw::Channel(-1), Hw::Channel(1)),
            (bank, Hw::Bank(-1), Hw::Bank(1)),
            (program, Hw::Program(-1), Hw::Program(1)),
        ];
        for (n, (label, less, more)) in values.iter().enumerate() {
            let (col, row) = ((n % per) as f32, (n / per) as f32);
            let b = Rect::new(x + col * (cw + gap), top + row * (kit::TOUCH + gap), cw, kit::TOUCH);
            if kit::within(r, b) {
                p.outlined(b.x, b.y, b.w, b.h, kit::R2, kit::INK3, 1.0, kit::LINE_SOFT);
                stepper(p, s, b, (label, false), (Md::Hard(*less), None, Md::Hard(*more)));
            }
        }
        let mut y = top + (4 / per) as f32 * (kit::TOUCH + gap);
        let choosing = self.midi.panel.choosing;
        let h = if r.w >= super::WIDE { 40.0 } else { kit::TOUCH };
        let tools = [
            ("Choose its knobs", choosing, t(Hw::Choose)),
            ("Leave its knobs alone", false, t(Hw::Unset)),
            ("Play another sound", false, t(Hw::Sounds)),
        ];
        y = kit::choices(p, s, (Rect::new(x, y - kit::S2, w, r.h), r), "", h, tools);
        if choosing {
            let all = (0..CONTROLS).map(|n| (control(n).name, m.value(n).is_some(), t(Hw::Knob(n))));
            y = kit::choices(p, s, (Rect::new(x, y, w, r.h), r), "Knobs of the synth", h, all);
        } else {
            y = self.synth_knobs(p, s, (Rect::new(x, y, w, r.h), r), &m);
        }
        self.sheet.end(y - top, r.h - kit::S2);
    }

    /// The synth's knobs, as many to a row as have room; where they end.
    fn synth_knobs(&self, p: &mut Painter, s: &mut State, (at, view): (Rect, Rect), m: &MidiOut) -> f32 {
        let tint = look::hue(self.channel);
        let per = ((at.w / CELL.0) as usize).max(1);
        for (k, (n, v)) in m.controls.iter().enumerate() {
            let (col, row) = ((k % per) as f32, (k / per) as f32);
            let b = Rect::new(at.x + col * CELL.0, at.y + row * CELL.1, CELL.0, CELL.1 - kit::S2);
            let id = ParamId::new(self.channel as u16, Slot::Source, CHANNEL_KNOB + n);
            let d = control(*n);
            let value = v.map_or(d.default, f32::from);
            let text = v.map_or("As it is".to_owned(), |v| v.to_string());
            let knob = Dial { name: d.name, at: value / 127.0, centred: d.default == 64.0, tint, text: &text };
            // A row half under the foot is shown, to say there is more.
            if b.y >= view.y - 0.5 && b.y + kit::TOUCH <= view.y + view.h {
                dial(p, s, b, view, &knob, id);
            }
        }
        at.y + m.controls.len().div_ceil(per) as f32 * CELL.1
    }

    /// The way back to the synth's page, while other sounds are shown for its channel.
    pub(super) fn hardware_chip(&self, p: &mut Painter, s: &mut State, r: Rect) {
        if self.synth().is_none() || self.hardware_shown() {
            return;
        }
        let t = Target::Create(Cr::Midi(Md::Hard(Hw::Sounds)));
        kit::tool_face(p, s, r, (None, "The synth"), kit::Look::Plain, t);
        hit(s, kit::touch(r), t);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::super::{MIXER, SOUND};
    use super::*;
    use crate::state::View;

    #[test]
    fn a_synths_page_sets_it_up_and_its_knobs_are_knobs_like_any() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SOUND;
        s.create.midi.panel.synths = vec!["One".into(), "Two".into()];
        s.with_create(|c, s| c.midi_press(s, Md::AddSynth));
        let tap = |s: &mut State, h: Hw| {
            paint_at(s, 1920.0, 1080.0);
            let t = Cr::Midi(Md::Hard(h));
            let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{h:?} is on the screen"));
            let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
            s.create_press(t, at);
            s.create_release(t, at);
        };
        for h in [Hw::Port(1), Hw::Channel(1), Hw::Bank(1), Hw::Bank(1), Hw::Program(1), Hw::Program(-1), Hw::Choose] {
            tap(&mut s, h);
        }
        tap(&mut s, Hw::Knob(3));
        tap(&mut s, Hw::Knob(74));
        tap(&mut s, Hw::Choose);
        let c = s.create.channel;
        let Sound::Midi(m) = s.create.project.channels[c].sound.clone() else { panic!() };
        assert_eq!((m.port.as_str(), m.channel, m.bank, m.program), ("Two", 1, Some(1), None));
        assert!(m.value(3).is_some() && m.value(74).is_none());
        // Its resonance dragged up, then taken back.
        let id = ParamId::new(c as u16, Slot::Source, CHANNEL_KNOB + 71);
        paint_at(&mut s, 1920.0, 1080.0);
        let r = s.rect_of(Target::Create(Cr::Turn(id))).expect("its resonance");
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(Cr::Turn(id), at);
        s.create_drag(Cr::Turn(id), at.0, at.1 - 50.0);
        s.create_release(Cr::Turn(id), (at.0, at.1 - 50.0));
        let value = |s: &State| s.create.synth().and_then(|m| m.value(71)).unwrap();
        assert!(value(&s) > 80.0, "{}", value(&s));
        assert!(s.create.project.knob_label(id).is_some_and(|l| l.contains("Resonance")));
        tap(&mut s, Hw::Unset);
        assert_eq!(value(&s), 64.0);
        tap(&mut s, Hw::Sounds);
        assert!(!s.create.hardware_shown());
        tap(&mut s, Hw::Sounds);
        assert!(s.create.hardware_shown());
        for (w, h) in [(915.0, 412.0), (412.0, 915.0), (360.0, 800.0)] {
            for choosing in [false, true] {
                s.create.midi.panel.choosing = choosing;
                let mut seen = 0;
                for k in 0..60 {
                    s.create.sheet.scroll = k as f32 * 60.0;
                    paint_at(&mut s, w, h);
                    for x in s.hits.iter() {
                        let r = x.rect;
                        match x.target {
                            Target::Create(Cr::Midi(m)) => {
                                assert!(r.h >= 40.0 && r.w >= 44.0, "{w}: {m:?} {r:?}");
                                assert!(r.x >= 0.0 && r.x + r.w <= w + 1.0, "{w}: {m:?} {r:?}");
                                seen += usize::from(matches!(m, Md::Hard(Hw::Knob(119))));
                            }
                            Target::Create(Cr::Turn(i)) if i.strip == c as u16 => seen += 1,
                            _ => {}
                        }
                    }
                }
                assert!(seen > 0, "{w}: every knob is reached");
            }
        }
        s.create.section = MIXER;
        paint_at(&mut s, 1920.0, 1080.0);
    }
}
