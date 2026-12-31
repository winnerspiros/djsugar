//! MIDI learn for every control there is: one with no name or place of its own is pressed or turned by the gear as a
//! finger would, wherever it stands on the screen. While learning, what is tied shows what it is tied to.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::{Cr, Create, edit, fxui, kit, mixer, pads, pans, pianoroll, playlist, rack, say, sound};
use crate::create::links::{Tie, source_name};
use crate::state::{State, Target};
use crate::sugar::fade;

/// Points a finger goes for a knob's whole travel.
const TRAVEL: f32 = 200.0;
/// Farther than this from where it came down, a finger dragged rather than tapped.
const DRAGS: f32 = 7.0;
/// How long a knob of the gear rests before the finger it moves is lifted.
const RESTS: Duration = Duration::from_millis(400);

/// The gear's finger on a control.
#[derive(Clone, Copy, Debug)]
struct Finger {
    t: Cr,
    from: (f32, f32),
    /// Points it went up from there.
    up: f32,
    moved: Instant,
}

#[derive(Debug, Default)]
pub struct Touches {
    /// What stood on the screen when it was last drawn, while the gear has a use for it.
    shown: Vec<(Cr, Rect)>,
    finger: Option<Finger>,
    /// Where each of the gear's knobs was last, by what it turns.
    last: HashMap<String, f32>,
    /// Taps of the gear's that wait for a hand on the screen to lift, which they would take the hold from.
    waiting: Vec<String>,
}

/// Grounds, pictures and grids: where a finger comes down on them is what counts, so no button can stand for one.
fn place(t: Cr) -> bool {
    use {super::windows::Wn, edit::Ed, fxui::Fx, mixer::Mx, pads::Pd, pianoroll::Pr, rack::Rk, sound::Sp};
    pans(t)
        || matches!(t, Cr::Learn | Cr::Files | Cr::More | Cr::Shield | Cr::Midi(_) | Cr::Sheet(_) | Cr::Rename(_))
        || matches!(t, Cr::Rack(Rk::Ground | Rk::Bars | Rk::Cells) | Cr::Mix(Mx::Ground(_)))
        || matches!(t, Cr::Fx(Fx::Ground | Fx::Draw | Fx::Node(_) | Fx::Pad(..) | Fx::Menu(_)))
        || matches!(t, Cr::Roll(Pr::Overview | Pr::Lane | Pr::Seam | Pr::Away | Pr::List))
        || matches!(
            t,
            Cr::Win(Wn::Seam(_) | Wn::Edge | Wn::Corner(_)) | Cr::Song(playlist::Sg::Overview | playlist::Sg::Shut)
        )
        || matches!(t, Cr::Edit(Ed::Overview | Ed::Scrub) | Cr::Pads(Pd::Wave | Pd::Keys) | Cr::Sound(Sp::Wave))
}

/// What a finger drags up and down to turn, besides the project's own knobs.
fn turns(t: Cr) -> bool {
    matches!(t, Cr::Rack(rack::Rk::Swing | rack::Rk::Knob(_)) | Cr::Pads(pads::Pd::Dial(_)))
        || matches!(t, Cr::Mix(mixer::Mx::Feed(_) | mixer::Mx::Cross(..)))
}

/// What only shows another part of Create: it still does while learning, so every control can be got to.
pub fn shows(t: Cr) -> bool {
    use {edit::Ed, fxui::Fx, mixer::Mx, pads::Pd, rack::Rk};
    matches!(t, Cr::Section(_) | Cr::BrowseTab(_) | Cr::Rack(Rk::Sheet(_)) | Cr::Pads(Pd::Page(_)))
        || matches!(t, Cr::Mix(Mx::Tab(_) | Mx::Slot(_)) | Cr::Fx(Fx::Part(_) | Fx::Page) | Cr::Edit(Ed::Tab(_)))
}

/// What ties a control by where it stands on the screen; none for one a press alone means nothing to.
pub fn tie(t: Cr) -> Option<Tie> {
    if place(t) {
        return None;
    }
    Some(if turns(t) { Tie::Turn(format!("{t:?}")) } else { Tie::Do(format!("{TAP}{t:?}")) })
}

/// Whether a hand holds something of Create's on the screen.
fn hand_on(s: &State) -> bool {
    !s.fingers_on(|t| matches!(t, Target::Create(_))).is_empty()
}

/// Taps kept while a hand is on the screen, at most.
const WAITING: usize = 16;
/// Starts the name of an action that is a tap on the screen.
const TAP: &str = "tap ";

/// A control's own name in words: "Rack(ToNotes)" is "Rack to notes".
pub fn words(name: &str) -> String {
    let name = name.strip_prefix(TAP).unwrap_or(name);
    let mut out = String::new();
    for c in name.chars() {
        match c {
            _ if c.is_uppercase() => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
                if out.is_empty() { out.push(c) } else { out.extend(c.to_lowercase()) }
            }
            _ if c.is_alphanumeric() || c == '-' => out.push(c),
            _ if out.ends_with(' ') => {}
            _ => out.push(' '),
        }
    }
    out.trim_end().to_owned()
}

impl Create {
    /// Remembers what stands on the screen, for the ties that need it there.
    pub(super) fn touches_seen(&mut self, s: &State) {
        let all = self.midi.links.as_ref().map_or(&[][..], |l| l.all());
        let wanted = all.iter().any(|b| b.param.starts_with("turn ") || b.param.starts_with("do tap "));
        let shown = &mut self.midi.touches.shown;
        shown.clear();
        if wanted {
            shown.extend(s.hits.iter().filter_map(|h| match h.target {
                Target::Create(t) => Some((t, h.rect)),
                _ => None,
            }));
        }
    }

    /// Where the control called `name` stands, the last drawn being on top.
    fn stands(&self, name: &str) -> Option<(Cr, (f32, f32))> {
        let (t, r) = self.midi.touches.shown.iter().rev().find(|x| format!("{:?}", x.0) == name)?;
        Some((*t, (r.x + r.w * 0.5, r.y + r.h * 0.5)))
    }

    /// Taps the control an action names by its place on the screen; whether it names one so.
    pub(super) fn tapped(&mut self, s: &mut State, name: &str) -> bool {
        let Some(name) = name.strip_prefix(TAP) else { return false };
        if hand_on(s) {
            if self.midi.touches.waiting.len() < WAITING {
                self.midi.touches.waiting.push(format!("{TAP}{name}"));
            }
            return true;
        }
        self.finger_up(s);
        match self.stands(name) {
            Some((t, at)) => {
                self.put_finger(s, t, at);
                self.release(s, t, at);
            }
            None => say(s, format!("{} is not on the screen now", words(name))),
        }
        true
    }

    fn put_finger(&mut self, s: &mut State, t: Cr, at: (f32, f32)) {
        (self.tap, self.fine_drag) = (at, false);
        self.work_at(at);
        self.press_now(s, t);
    }

    /// Turns the control called `name` by the gear's knob, now at `v`: by as much as the knob moved, so nothing
    /// jumps. An endless one tells its steps about `middle`.
    pub(super) fn turned_by_gear(&mut self, s: &mut State, name: &str, v: f32, middle: Option<f32>) {
        let was = middle.or_else(|| self.midi.touches.last.insert(name.to_owned(), v));
        let by = (v - was.unwrap_or(v)) * TRAVEL;
        if by == 0.0 || hand_on(s) {
            return;
        }
        let on = self.midi.touches.finger.is_some_and(|f| format!("{:?}", f.t) == name);
        if !on {
            self.finger_up(s);
            let Some((t, at)) = self.stands(name) else {
                return say(s, format!("{} is not on the screen now", words(name)));
            };
            self.put_finger(s, t, at);
            self.midi.touches.finger = Some(Finger { t, from: at, up: 0.0, moved: crate::clock::now() });
        }
        let Some(f) = &mut self.midi.touches.finger else { return };
        (f.up, f.moved) = (f.up + by, crate::clock::now());
        let f = *f;
        self.drag(f.t, f.from.0, f.from.1 - f.up);
    }

    /// Lifts the gear's finger off what it turned.
    pub(super) fn finger_up(&mut self, s: &mut State) {
        let Some(f) = self.midi.touches.finger.take() else { return };
        // Back near where it came down it still was no tap.
        self.release(s, f.t, (f.from.0 + DRAGS, f.from.1 - f.up));
    }

    /// Lifts it once its knob rests.
    pub(super) fn finger_tick(&mut self, s: &mut State) {
        if self.midi.touches.finger.is_some_and(|f| crate::clock::elapsed(f.moved) >= RESTS) {
            self.finger_up(s);
        }
        if !self.midi.touches.waiting.is_empty() && !hand_on(s) {
            for name in std::mem::take(&mut self.midi.touches.waiting) {
                self.tapped(s, &name);
            }
        }
    }

    pub(super) fn finger_down(&self) -> bool {
        self.midi.touches.finger.is_some()
    }

    /// While learning: over everything tied, what it is tied to, and the control that waits for one lit.
    pub(super) fn draw_ties(&self, p: &mut Painter, s: &State) {
        let Some(links) = self.midi.links.as_ref().filter(|_| self.learning) else { return };
        if links.all().is_empty() && !links.armed() {
            return;
        }
        p.layer();
        let mut seen: Vec<String> = Vec::new();
        for h in s.hits.iter().rev() {
            let Target::Create(t) = h.target else { continue };
            let Some(key) = self.tie_of(t).map(|t| t.key()) else { continue };
            let waits = links.waits_for(&key);
            let from = links.all().iter().find(|b| b.param == key).map(|b| source_name(b.source));
            if (from.is_none() && !waits) || seen.contains(&key) {
                continue;
            }
            seen.push(key);
            let (r, tint) = (h.rect, kit::NOTE);
            p.outlined(r.x, r.y, r.w, r.h, kit::R2, fade(tint, if waits { 0x50 } else { 0x20 }), 1.5, tint);
            let Some(from) = from.filter(|_| !waits) else { continue };
            let st = Style { colour: kit::ON_ACCENT, ..kit::CAPTION };
            let w = (p.text_width(st, &from) + kit::S2).min(r.w.max(40.0));
            p.rect(r.x, r.y, w, 15.0, kit::R1, tint);
            p.text_in(r.x + kit::S1, r.y + 11.0, w - kit::S1, st, &from);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::rack::{Page, Rk};
    use super::super::tests::paint_at;
    use djsugar_controllers::learn::Mode;

    use super::super::{MIXER, RACK};
    use super::*;
    use crate::state::View;

    fn state() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        (s.create.section, s.create.channel) = (RACK, 0);
        s
    }

    fn learn(s: &mut State, t: Cr, m: [u8; 3]) {
        s.create.learning = true;
        s.with_create(|c, s| c.press(s, t));
        assert!(s.create.armed(), "{t:?} can be learned");
        s.create.links().message("", &m, |_| None);
        s.create.learning = false;
    }

    /// The gear sends `m`, as the live studio would hand it over.
    fn send(s: &mut State, m: [u8; 3]) {
        s.with_create(|c, s| c.take_move(s, "Box", m));
    }

    #[test]
    fn a_control_with_no_name_is_tapped_where_it_stands() {
        let mut s = state();
        let t = Cr::Rack(Rk::Sheet(Page::Steps));
        s.with_create(|c, s| c.press(s, t));
        paint_at(&mut s, 1920.0, 1080.0);
        let before = s.create.project.clone();
        learn(&mut s, Cr::Rack(Rk::Invert), [0xb0, 20, 127]);
        assert_eq!(s.create.project, before, "learning turns nothing");
        s.create.project.patterns[0].steps[0] = (0..16).map(|k| if k == 0 { 100 } else { 0 }).collect();
        paint_at(&mut s, 1920.0, 1080.0);
        send(&mut s, [0xb0, 20, 127]);
        send(&mut s, [0xb0, 20, 0]);
        let on = |s: &State| s.create.project.patterns[0].steps[0].iter().map(|v| *v > 0).collect::<Vec<_>>();
        assert!(!on(&s)[0] && on(&s)[1..].iter().all(|v| *v), "turned inside out once a press: {:?}", on(&s));
        // Another section in its place: it says so and does nothing.
        s.create.section = MIXER;
        paint_at(&mut s, 1920.0, 1080.0);
        let before = s.create.project.clone();
        send(&mut s, [0xb0, 20, 127]);
        assert!(s.create.project == before && s.toast.is_some());
    }

    #[test]
    fn a_drag_is_turned_by_as_much_as_the_knob_and_is_one_step_to_undo() {
        let mut s = state();
        let t = Cr::Rack(Rk::Swing);
        paint_at(&mut s, 1920.0, 1080.0);
        assert!(s.rect_of(Target::Create(t)).is_some());
        learn(&mut s, t, [0xb0, 21, 10]);
        s.create.project.swing = 0.5;
        paint_at(&mut s, 1920.0, 1080.0);
        for v in [64, 90, 120] {
            send(&mut s, [0xb0, 21, v]);
        }
        let got = s.create.project.swing;
        assert!((got - (0.5 + 56.0 / 127.0)).abs() < 0.01, "from where it was: {got}");
        s.with_create(|c, s| c.finger_up(s));
        s.with_create(|c, s| c.press(s, Cr::Undo));
        assert_eq!(s.create.project.swing, 0.5);
        // An endless knob over half the way goes half as far a click, up as down.
        s.create.links().change(0, |b| (b.mode, b.high) = (Mode::Relative, 0.5));
        paint_at(&mut s, 1920.0, 1080.0);
        for v in [1, 1, 1, 1, 127, 127] {
            send(&mut s, [0xb0, 21, v]);
        }
        let got = s.create.project.swing;
        assert!((got - (0.5 + 1.0 / 127.0)).abs() < 0.002, "{got}");
    }

    #[test]
    fn learning_goes_about_create_and_shows_what_is_tied() {
        let mut s = state();
        s.create.learning = true;
        s.with_create(|c, s| c.press(s, Cr::Section(MIXER)));
        assert!(s.create.section == MIXER && s.create.armed(), "the section opens, and could be tied");
        paint_at(&mut s, 1920.0, 1080.0);
        assert_eq!(words("tap Rack(ToNotes)"), "Rack to notes");
        assert_eq!(words("Mix(Cross(3, 1))"), "Mix cross 3 1");
        assert!(tie(Cr::Rack(Rk::Ground)).is_none() && tie(Cr::Lane).is_none());
        let t = tie(Cr::Rack(Rk::Swing)).unwrap();
        assert_eq!(Tie::parse(&t.key()), Some(t));
    }
}
