//! A deck's FX boxes and sample pads as small XY pads, set the way a STEMS pad's strength is: a slide across and
//! up moves two values by the finger's travel, a tap plays or toggles as before. On an FX box across is its
//! effect's first parameter and up the deck's dry/wet; on a sample pad across is its delay, in beat steps, and up
//! its volume. Both mouse buttons together, a double tap or the small reset mark puts both back.

use super::*;

/// Wheel travel that moves a value its whole way.
const WHEEL_SPAN: f32 = 880.0;

/// Right then left this close together counts as both buttons at once.
const BOTH_BUTTONS: std::time::Duration = std::time::Duration::from_millis(300);

/// The pen or mouse's id, as the windowing code gives it.
const MOUSE_ID: u64 = u64::MAX;

/// One of the pads that slides as an XY pad: deck and pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XyPad {
    Fx(usize, usize),
    Sample(usize, usize),
}

/// The beat steps a sample's delay snaps to, of [`DELAY_BEATS`].
fn delay_steps() -> f32 {
    (DELAY_BEATS.len() - 1) as f32
}

/// A delay place (as the sampler keeps it) as the fraction across its beat steps.
fn delay_across(v: f32) -> f32 {
    if v >= 0.5 {
        return 1.0;
    }
    let n = DELAY_BEATS.len() as f32;
    ((v * 2.0 * n).floor().min(n - 1.0) / delay_steps()).clamp(0.0, 1.0)
}

/// The delay place of the beat step nearest `x` across.
fn delay_place(x: f32) -> f32 {
    let step = (x.clamp(0.0, 1.0) * delay_steps()).round();
    if step == 0.0 { 0.0 } else { (step + 0.5) / (2.0 * DELAY_BEATS.len() as f32) }
}

impl State {
    /// Which XY pad `t` is, if its deck's pads are on FX or SAMPLES.
    pub fn xy_pad(&self, t: Target) -> Option<XyPad> {
        let Target::Pad(d, i) = t else { return None };
        match self.decks.get(d)?.mode {
            Mode::Fx => Some(XyPad::Fx(d, i % 8)),
            Mode::Samples => Some(XyPad::Sample(d, i % 8)),
            _ => None,
        }
    }

    /// Whether a tap on `t` toggles as the finger lifts, so that a slide only sets: an FX box.
    pub(super) fn fx_box(&self, t: Target) -> bool {
        matches!(self.xy_pad(t), Some(XyPad::Fx(..)))
    }

    /// The sound deck `d`'s pad `i` plays.
    fn pad_sound(&self, d: usize, i: usize) -> usize {
        self.pads[d % 2][self.bank[d % 2] * 8 + i]
    }

    /// Where an FX box's across starts: its effect's first parameter as the effect starts.
    fn fx_box_start(&self, d: usize, i: usize) -> f32 {
        let k = self.fx_pads[d][i];
        djsugar_engine::parameter_defaults(f64::from(k)).first().map_or(0.5, |v| *v as f32)
    }

    /// The pad's two values now, across and up, each 0 to 1.
    pub fn xy_value(&self, x: XyPad) -> (f32, f32) {
        match x {
            XyPad::Fx(d, i) => (self.fx_pad_x[d][i].unwrap_or_else(|| self.fx_box_start(d, i)), self.fx[d].1),
            XyPad::Sample(d, i) => {
                let set = self.sound_set(self.pad_sound(d, i));
                (delay_across(set[2]), set[1])
            }
        }
    }

    /// Where the pad's two values start, as a reset puts them.
    pub fn xy_default(&self, x: XyPad) -> (f32, f32) {
        match x {
            XyPad::Fx(d, i) => (self.fx_box_start(d, i), 1.0),
            XyPad::Sample(..) => (0.0, 1.0),
        }
    }

    /// What the pad's two values read as: their names and amounts.
    pub fn xy_labels(&self, x: XyPad) -> [String; 2] {
        let (a, b) = self.xy_value(x);
        match x {
            XyPad::Fx(d, i) => {
                let names = djsugar_engine::parameter_names(f64::from(self.fx_pads[d][i]));
                let name = names.first().copied().unwrap_or("Amount");
                [format!("{name} {:.0}%", a * 100.0), format!("Mix {:.0}%", b * 100.0)]
            }
            XyPad::Sample(d, i) => {
                let set = self.sound_set(self.pad_sound(d, i));
                [format!("Delay {}", delay_label(set[2])), format!("Vol {:.0}%", b * 100.0)]
            }
        }
    }

    /// Whether the pad's values are away from where they start, so its reset mark shows.
    pub fn xy_moved(&self, x: XyPad) -> bool {
        let (v, d) = (self.xy_value(x), self.xy_default(x));
        (v.0 - d.0).abs() > 0.005 || (v.1 - d.1).abs() > 0.005
    }

    /// The point a slide or the wheel holds on `t` now, while it shows.
    pub fn xy_showing(&self, t: Target) -> Option<(f32, f32)> {
        let x = self.xy_pad(t)?;
        let sliding = self.drags.iter().any(|g| g.target == Some(t) && g.moved && g.id != CONTEXT);
        let wheeled = self.xy_wheeled.is_some_and(|(w, at)| w == t && at.elapsed() < std::time::Duration::from_secs(1));
        (sliding || wheeled).then(|| self.xy_live.filter(|l| l.0 == t).map_or_else(|| self.xy_value(x), |l| l.1))
    }

    /// Whether the last touch was a finger's, for the reset mark that a mouse has no need of.
    pub fn xy_fingered(&self) -> bool {
        self.fingered
    }

    /// Sets the pad's two values and tells the engine; an FX box sends its parameter only while it plays.
    fn pad_xy_set(&mut self, x: XyPad, (a, b): (f32, f32)) {
        let (a, b) = (a.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
        match x {
            XyPad::Fx(d, i) => {
                self.fx_pad_x[d][i] = Some(a);
                if self.fx[d].1 != b {
                    self.fx[d].1 = b;
                    self.send(Command::Fx(d, FxSet::Mix(b)));
                }
                if self.fx_box_playing(d, i) {
                    self.send(Command::Fx(d, FxSet::Param(0, 0, a)));
                }
            }
            XyPad::Sample(d, i) => {
                let sound = self.pad_sound(d, i);
                self.set_sound_of(sound, 2, delay_place(a));
                self.set_sound_of(sound, 1, b);
            }
        }
    }

    /// Whether deck `d`'s FX box `i` is the one playing.
    fn fx_box_playing(&self, d: usize, i: usize) -> bool {
        self.decks[d].echo == Some(i) && self.fx[d].0[0].1 && self.fx[d].0[0].0 == self.fx_pads[d][i]
    }

    /// Sends the across an FX box was given, once its effect is loaded and playing.
    pub(super) fn fx_box_send(&mut self, d: usize, i: usize) {
        if let Some(a) = self.fx_pad_x[d][i] {
            self.send(Command::Fx(d, FxSet::Param(0, 0, a)));
        }
    }

    /// Moves the pad under a slide by the finger's travel, as a stem's strength moves.
    pub(super) fn xy_drag(&mut self, t: Target, delta: (f32, f32), r: Rect) {
        let Some(x) = self.xy_pad(t) else { return };
        let now = self.xy_live.filter(|l| l.0 == t).map_or_else(|| self.xy_value(x), |l| l.1);
        let to = (
            (now.0 + delta.0 / (r.w * 2.5).max(120.0)).clamp(0.0, 1.0),
            (now.1 - delta.1 / (r.h * 2.5).max(120.0)).clamp(0.0, 1.0),
        );
        self.xy_live = Some((t, to));
        self.pad_xy_set(x, to);
    }

    /// The wheel over a pad: up and down moves its up, with Shift its across.
    pub(super) fn xy_wheel(&mut self, t: Target, dy: f32) -> bool {
        let Some(x) = self.xy_pad(t) else { return false };
        let (mut a, mut b) = self.xy_value(x);
        if self.wheel_mods.shift {
            a += match x {
                XyPad::Sample(..) => dy.signum() / delay_steps(),
                XyPad::Fx(..) => dy / WHEEL_SPAN,
            };
        } else {
            b += dy / WHEEL_SPAN;
        }
        self.pad_xy_set(x, (a, b));
        self.xy_live = None;
        self.xy_wheeled = Some((t, std::time::Instant::now()));
        self.save_levels();
        true
    }

    /// Puts the pad's two values back where they start.
    pub(super) fn xy_reset(&mut self, t: Target) {
        let Some(x) = self.xy_pad(t) else { return };
        let to = self.xy_default(x);
        self.pad_xy_set(x, to);
        if let XyPad::Fx(d, i) = x {
            self.fx_pad_x[d][i] = None;
        }
        self.xy_live = None;
        self.save_levels();
        // The touch that reset it toggles and slides nothing more.
        for g in &mut self.drags {
            if g.target == Some(t) {
                g.moved = true;
            }
        }
    }

    /// A press again on a pad quickly: an FX box resets; a sample pad only to a mouse, as fingers drum on them.
    pub(super) fn xy_again(&mut self, id: u64, t: Target) {
        match self.xy_pad(t) {
            Some(XyPad::Fx(..)) => self.xy_reset(t),
            Some(XyPad::Sample(..)) if id == MOUSE_ID => self.xy_reset(t),
            _ => {}
        }
    }

    /// A right click on a pad the left button already holds resets it; otherwise it is noted for a left press
    /// following. True when it reset.
    pub(super) fn xy_context(&mut self, target: Option<Target>) -> bool {
        let Some(t) = target.filter(|&t| self.xy_pad(t).is_some()) else { return false };
        if self.drags.iter().any(|g| g.id == MOUSE_ID && g.target == Some(t)) {
            self.xy_reset(t);
            return true;
        }
        self.xy_right = Some((t, std::time::Instant::now()));
        false
    }

    /// A left press just after a right click on the same pad: both buttons, so it resets, and the pop-up the
    /// right click opened goes. True when it reset.
    pub(super) fn xy_both(&mut self, id: u64, target: Option<Target>) -> bool {
        let Some((t, at)) = self.xy_right else { return false };
        if id != MOUSE_ID || target != Some(t) || at.elapsed() > BOTH_BUTTONS {
            return false;
        }
        self.xy_right = None;
        if self.fx_xy.is_some_and(|o| Target::Pad(o.deck, o.pad) == t) {
            self.fx_xy = None;
        }
        self.xy_reset(t);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(s: &mut State, p: &mut sugar_ui::Painter, w: f32, h: f32) {
        p.begin(1.0);
        crate::sugar::paint(p, s, w, h);
    }

    /// The DJ view painted with deck 1's pads on `mode`.
    fn deck_on(mode: Mode) -> (State, sugar_ui::Painter) {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Dj;
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        s.tick();
        s.decks[0].mode = mode;
        frame(&mut s, &mut p, 1920.0, 1080.0);
        (s, p)
    }

    fn rect_of(s: &State, t: Target) -> Rect {
        s.hits.iter().rev().find(|h| h.target == t).unwrap().rect
    }

    #[test]
    fn dragging_an_fx_box_sets_its_effect_across_and_the_mix_up() {
        let (mut s, _p) = deck_on(Mode::Fx);
        let t = Target::Pad(0, 1);
        let r = rect_of(&s, t);
        let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.fx[0].1 = 0.5;
        let start = s.xy_value(XyPad::Fx(0, 1));
        s.pointer_down(1, x, y);
        s.pointer_move(1, x + 20.0, y - 20.0);
        s.pointer_move(1, x + 60.0, y - 60.0);
        let now = s.xy_value(XyPad::Fx(0, 1));
        assert!(now.0 > start.0 + 0.1, "right turns its parameter up: {start:?} to {now:?}");
        assert!(now.1 > 0.6, "up turns the mix up: {now:?}");
        assert!(s.xy_showing(t).is_some(), "the point shows while it slides");
        s.pointer_up(1, y - 60.0);
        assert!(!s.fx[0].0[0].1, "a slide does not toggle the effect");
        assert!(s.fx_xy.is_none(), "nor opens the menu");
    }

    #[test]
    fn tapping_an_fx_box_still_toggles_it() {
        let (mut s, _p) = deck_on(Mode::Fx);
        let r = rect_of(&s, Target::Pad(0, 2));
        let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.pointer_down(1, x, y);
        assert!(!s.fx[0].0[0].1, "nothing toggles until the finger lifts");
        s.pointer_up(1, y);
        assert!(s.fx[0].0[0].1 && s.decks[0].echo == Some(2), "a tap turns it on");
    }

    #[test]
    fn a_double_tap_on_an_fx_box_resets_it_and_leaves_it_playing() {
        let (mut s, _p) = deck_on(Mode::Fx);
        let t = Target::Pad(0, 0);
        s.pad_xy_set(XyPad::Fx(0, 0), (0.9, 0.3));
        let r = rect_of(&s, t);
        let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.pointer_down(1, x, y);
        s.pointer_up(1, y);
        s.pointer_down(1, x, y);
        s.pointer_up(1, y);
        let x0 = s.xy_default(XyPad::Fx(0, 0));
        assert_eq!(s.xy_value(XyPad::Fx(0, 0)), x0, "both values go back");
        assert!(s.fx[0].0[0].1, "the second tap resets instead of stopping it");
    }

    #[test]
    fn both_mouse_buttons_reset_an_fx_box() {
        let (mut s, _p) = deck_on(Mode::Fx);
        let t = Target::Pad(0, 3);
        s.pad_xy_set(XyPad::Fx(0, 3), (0.1, 0.2));
        let r = rect_of(&s, t);
        let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.pointer_down(MOUSE_ID, x, y);
        s.context(x, y);
        s.pointer_up(MOUSE_ID, y);
        assert!(!s.xy_moved(XyPad::Fx(0, 3)), "left held then right resets");
        assert!(s.fx_xy.is_none() && !s.fx[0].0[0].1, "and neither opens the menu nor toggles");
        s.pad_xy_set(XyPad::Fx(0, 3), (0.1, 0.2));
        s.context(x, y);
        s.pointer_down(MOUSE_ID, x, y);
        s.pointer_up(MOUSE_ID, y);
        assert!(!s.xy_moved(XyPad::Fx(0, 3)), "right then left resets too");
        assert!(s.fx_xy.is_none(), "and the menu the right click opened goes");
    }

    #[test]
    fn holding_an_fx_box_still_opens_its_menu() {
        let (mut s, _p) = deck_on(Mode::Fx);
        let r = rect_of(&s, Target::Pad(0, 4));
        let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.pointer_down(1, x, y);
        s.pointer_move(1, x + 2.0, y);
        crate::clock::pass(std::time::Duration::from_millis(LONG_PRESS_MS as u64));
        s.tick();
        s.pointer_up(1, y);
        assert_eq!(s.fx_xy.map(|o| o.pad), Some(4), "a still hold opens the menu");
        assert!(s.fx[0].0[0].1, "and lifting leaves it playing");
    }

    #[test]
    fn the_wheel_sets_the_mix_and_with_shift_the_parameter() {
        let (mut s, _p) = deck_on(Mode::Fx);
        let r = rect_of(&s, Target::Pad(0, 5));
        let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.fx[0].1 = 0.5;
        let a = s.xy_value(XyPad::Fx(0, 5)).0;
        s.wheel(x, y, 88.0);
        assert!((s.fx[0].1 - 0.6).abs() < 0.01, "the wheel turns the mix: {}", s.fx[0].1);
        s.wheel_mods = Mods { shift: true, ctrl: false, alt: false };
        s.wheel(x, y, -88.0);
        assert!((s.xy_value(XyPad::Fx(0, 5)).0 - (a - 0.1)).abs() < 0.01, "shift and the wheel turn the parameter");
    }

    #[test]
    fn dragging_a_sample_pad_sets_its_delay_in_beat_steps_and_its_volume() {
        let (mut s, _p) = deck_on(Mode::Samples);
        let t = Target::Pad(0, 0);
        let r = rect_of(&s, t);
        let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.pointer_down(1, x, y);
        s.pointer_move(1, x + 40.0, y + 20.0);
        s.pointer_move(1, x + 90.0, y + 40.0);
        let sound = s.pad_sound(0, 0);
        let set = s.sound_set(sound);
        let (beats, ms) = delay_of(set[2]);
        assert!(beats > 0.0 && ms == 0.0, "across waits a beat step: {beats}");
        assert!(set[1] < 0.95, "down turns it down: {}", set[1]);
        s.pointer_up(1, y + 40.0);
        let x0 = s.xy_value(XyPad::Sample(0, 0)).0;
        assert_eq!((x0 * delay_steps()).fract(), 0.0, "it rests on a step");
    }

    #[test]
    fn the_reset_mark_puts_a_sample_pad_back() {
        let (mut s, mut p) = deck_on(Mode::Samples);
        s.pad_xy_set(XyPad::Sample(0, 1), (0.6, 0.4));
        s.fingered = true;
        frame(&mut s, &mut p, 1920.0, 1080.0);
        let r = rect_of(&s, Target::PadReset(0, 1));
        s.pointer_down(1, r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.pointer_up(1, r.y + r.h * 0.5);
        assert!(!s.xy_moved(XyPad::Sample(0, 1)), "the mark resets both");
    }

    #[test]
    fn beat_steps_round_trip() {
        for (n, beats) in DELAY_BEATS.iter().enumerate() {
            let x = n as f32 / delay_steps();
            assert_eq!(delay_of(delay_place(x)).0, *beats);
            assert_eq!(delay_across(delay_place(x)), x);
        }
    }
}
