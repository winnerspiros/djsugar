//! The organ's drawbars, pulled down for more as on the instrument, and the settings organists know by name.

use djsugar_studio::instrument::organ::{BARS, SETTINGS};
use djsugar_studio::instrument::{InstrumentSpec, Kind};
use djsugar_studio::param::{ParamId, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::fxui::Fx;
use super::kit::{self, S1, S2, TOUCH};
use super::{Cr, Create, chip, hit};
use crate::create::knobs::CHANNEL_KNOB;
use crate::create::look;
use crate::state::{State, Target};

/// A drawbar pulled all the way out.
const OUT: f32 = 8.0;
/// The most room a drawbar takes, and the most settings to a row.
const WIDE: f32 = 120.0;
/// The cap a finger pulls.
const CAP: f32 = 26.0;

impl Create {
    /// How far a finger pulls the drawbar `id` from in to all the way out; none for any other knob.
    pub(super) fn bar_travel(&self, id: ParamId) -> Option<f32> {
        let bar = id.slot == Slot::Source && (CHANNEL_KNOB..CHANNEL_KNOB + BARS as u8).contains(&id.index);
        let shown = bar && usize::from(id.strip) == self.channel && self.fx.travel > 0.0;
        let organ = shown && self.project.channels[self.channel].spec().is_some_and(|s| s.kind == Kind::Organ);
        organ.then_some(self.fx.travel)
    }

    /// The drawbars put as [`SETTINGS`] has them.
    pub(super) fn set_bars(&mut self, s: &mut State, n: u8) {
        let Some((_, bars)) = SETTINGS.get(usize::from(n)) else { return };
        self.edit();
        let channel = &mut self.project.channels[self.channel];
        bars.iter().enumerate().for_each(|(i, v)| channel.turn(i, f32::from(*v)));
        self.start(s);
        self.audition();
    }

    /// The drawbars in `r`, under them each one's pipe and over them the settings, the one they stand at lit.
    pub(super) fn drawbars(&mut self, p: &mut Painter, s: &mut State, r: Rect, spec: &InstrumentSpec, tint: u32) {
        let gap = S1;
        let across = (((r.w + gap) / (72.0 + gap)).floor().max(1.0) as usize).min(SETTINGS.len());
        // One row of settings on a phone, those past it left out; all of them where there is room.
        let rows = if r.h < 340.0 { 1 } else { SETTINGS.len().div_ceil(across) };
        let w = ((r.w + gap) / across as f32 - gap).min(120.0);
        for (n, (name, bars)) in SETTINGS.iter().enumerate().take(rows * across) {
            let at =
                Rect::new(r.x + (n % across) as f32 * (w + gap), r.y + (n / across) as f32 * (TOUCH + gap), w, TOUCH);
            let on = bars.iter().enumerate().all(|(i, v)| (spec.value(i) - f32::from(*v)).abs() < 0.05);
            chip(p, s, at, name, on, Cr::Fx(Fx::Bars(n as u8)));
        }
        let y = r.y + rows as f32 * (TOUCH + gap) + S1;
        let cell = (r.w / BARS as f32).min(WIDE);
        let words = Style { colour: kit::TEXT2, ..kit::CAPTION };
        let slot = Rect::new(r.x, y, cell * BARS as f32, (r.y + r.h - y - 34.0).clamp(CAP + S2, 360.0));
        let travel = slot.h - CAP;
        self.fx.travel = travel;
        kit::well(p, slot);
        for (i, d) in spec.descs().iter().take(BARS).enumerate() {
            let Ok(k) = u8::try_from(i) else { break };
            let t = Target::Create(Cr::Turn(ParamId::new(self.channel as u16, Slot::Source, CHANNEL_KNOB + k)));
            let v = spec.value(i);
            let x = slot.x + i as f32 * cell;
            let (bw, push) = ((cell - S2).min(40.0), kit::lift(s, t));
            let bx = x + (cell - bw) * 0.5;
            let end = slot.y + travel * v / OUT;
            // The shaft, with a mark for each step that is out and its number where there is room.
            p.rect(bx + bw * 0.25, slot.y, bw * 0.5, end - slot.y + 2.0, 0.0, kit::INK3);
            let step = travel / OUT;
            for n in 1..=OUT as usize {
                let at = end - step * n as f32;
                if at < slot.y + 1.0 {
                    break;
                }
                p.rect(bx + bw * 0.25, at, bw * 0.5, 1.0, 0.0, kit::LINE);
            }
            // As on the instrument: the two under the note dark in the channel's colour, its octaves light, the
            // rest dark.
            let (cap, ink) = match i {
                0 | 1 => (look::mix(kit::INK4, tint, 0.55), kit::TEXT),
                2 | 3 | 5 | 8 => (kit::TEXT, kit::INK0),
                _ => (kit::INK4, kit::TEXT),
            };
            let said = if (v - v.round()).abs() < 0.05 { format!("{v:.0}") } else { format!("{v:.1}") };
            p.rect(bx, end, bw, CAP, kit::R1, look::mix(cap, look::HEAD, push * 0.3));
            kit::centred(p, Rect::new(bx, end, bw, CAP), Style { colour: ink, ..kit::LABEL }, &said);
            kit::centred(p, Rect::new(x, slot.y + slot.h + S1, cell, 16.0), words, d.name);
            hit(s, Rect::new(x, slot.y, cell, slot.h + 20.0), t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::Sound;
    use crate::state::View;

    #[test]
    fn a_drawbar_follows_the_finger_down_mark_by_mark_and_a_setting_sets_all_nine() {
        for (w, h) in [(890.0, 411.0), (1920.0, 1080.0)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            s.create.section = super::super::SOUND;
            let c = s.create.channel;
            s.create.project.set_sound(c, Sound::Studio(InstrumentSpec::new(Kind::Organ)));
            s.create.fx.knobs = true;
            paint_at(&mut s, w, h);
            let bars = |s: &State| {
                let spec = s.create.project.channels[c].spec().unwrap();
                std::array::from_fn::<f32, BARS, _>(|i| spec.value(i))
            };
            assert_eq!(bars(&s), [8.0, 8.0, 8.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
            let t = Cr::Turn(ParamId::new(c as u16, Slot::Source, CHANNEL_KNOB + 3));
            let r = s.rect_of(Target::Create(t)).expect("the four foot drawbar is there");
            assert!(r.w >= 47.5 && r.h >= TOUCH, "{r:?}");
            let travel = s.create.fx.travel;
            let from = (r.x + r.w * 0.5, r.y + 8.0);
            s.create_press(t, from);
            s.create_drag(t, from.0, from.1 + travel * 0.52);
            assert_eq!(bars(&s)[3], 4.0, "half way down is four, on its mark");
            s.create_drag(t, from.0, from.1 + travel * 2.0);
            assert_eq!(bars(&s)[3], 8.0);
            s.create_release(t, (from.0, from.1 + travel * 2.0));
            let t = Cr::Fx(Fx::Bars(3));
            assert!(s.rect_of(Target::Create(t)).is_some());
            s.with_create(|c, s| c.press(s, t));
            assert_eq!(bars(&s), SETTINGS[3].1.map(f32::from));
            s.with_create(|c, s| c.press(s, Cr::Undo));
            assert_eq!(bars(&s)[3], 8.0, "one step to undo");
            // Another section's knobs turn as knobs do.
            s.create.fx.part = 1;
            paint_at(&mut s, w, h);
            assert!(s.create.bar_travel(ParamId::new(c as u16, Slot::Source, CHANNEL_KNOB + 3)).is_none());
        }
    }
}
