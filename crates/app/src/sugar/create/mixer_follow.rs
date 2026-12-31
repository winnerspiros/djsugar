//! The mixer column's Follow page: when the strip plays against the others, and its knobs that follow how loud a
//! channel or a strip is, or a formula. A knob's menu makes one.

use djsugar_studio::automation::Scale;
use djsugar_studio::fx::{EffectKind, Formula};
use djsugar_studio::param::{ParamId, STRIP_GAIN, Slot};
use djsugar_studio::project::MOST_DELAY;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::fxui::db_text;
use super::kit::{self, S1, S2, S3};
use super::mixer::{Mx, NAME, SENDS, VALUE, cut, tint_of, toggle_in, touch};
use super::{Cr, Create, Grab, Named, SMALL, TOUCH, fade, say};
use crate::create::{Ear, Follow, look};
use crate::state::{State, Target};

/// What a press on the page touched. Followers go by their place on the chosen strip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fo {
    /// The strip's time against the others, dragged.
    Time,
    /// Whether everything waits for the effects that hold sound back.
    Wait,
    /// A follower's settings opened or shut, and one of them dragged.
    Open(u8),
    Set(u8, Part),
    /// The list of what it can listen to, and one of them.
    From(u8),
    Hear(u8, Ear),
    /// Its formula typed.
    Write(u8),
    Remove(u8),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Low,
    High,
    Quiet,
    Loud,
    Attack,
    Release,
    A,
    B,
    C,
}

impl Part {
    const LOUDNESS: [Self; 6] = [Self::Low, Self::High, Self::Quiet, Self::Loud, Self::Attack, Self::Release];
    const FORMULA: [Self; 5] = [Self::Low, Self::High, Self::A, Self::B, Self::C];

    fn name(self) -> &'static str {
        match self {
            Self::Low => "In silence",
            Self::High => "At its loudest",
            Self::Quiet => "Silence is under",
            Self::Loud => "Loudest is from",
            Self::Attack => "Goes there in",
            Self::Release => "Comes back in",
            Self::A => "a",
            Self::B => "b",
            Self::C => "c",
        }
    }

    /// Its setting in `f`.
    fn of(self, f: &mut Follow) -> &mut f32 {
        match self {
            Self::Low => &mut f.low,
            Self::High => &mut f.high,
            Self::Quiet => &mut f.quiet,
            Self::Loud => &mut f.loud,
            Self::Attack => &mut f.attack,
            Self::Release => &mut f.release,
            Self::A => &mut f.abc[0],
            Self::B => &mut f.abc[1],
            Self::C => &mut f.abc[2],
        }
    }

    /// The longest time on its bar, in milliseconds; none for one that is no time.
    fn longest(self) -> Option<f32> {
        match self {
            Self::Attack => Some(500.0),
            Self::Release => Some(2000.0),
            _ => None,
        }
    }

    /// The setting at `u` of its bar. Times run finer near nothing.
    fn value(self, u: f32) -> f32 {
        match (self, self.longest()) {
            (_, Some(ms)) => u * u * ms,
            (Self::Quiet | Self::Loud, _) => u * 80.0 - 80.0,
            _ => u,
        }
    }

    fn place(self, f: &Follow) -> f32 {
        let v = *self.of(&mut f.clone());
        let u = match (self, self.longest()) {
            (_, Some(ms)) => (v / ms).sqrt(),
            (Self::Quiet | Self::Loud, _) => (v + 80.0) / 80.0,
            _ => v,
        };
        u.clamp(0.0, 1.0)
    }
}

/// The page's own state, one field of the mixer's.
#[derive(Debug, Default)]
pub(super) struct Page {
    open: Option<u8>,
    /// What the open one listens to is being picked.
    picking: bool,
}

/// How far a finger goes to drag a bar all the way, and the strip's time by a point.
const ACROSS: f32 = 240.0;
const MS: f32 = 0.25;

impl Create {
    /// Knob `id` of a strip follows a sound from now on, first the project's first channel: a fader gives way to it,
    /// another knob goes from where it is to its far end.
    pub(super) fn follow_new(&mut self, s: &mut State, id: ParamId) {
        let i = usize::from(id.strip);
        let Some(now) = self.project.learned(id).filter(|_| id.slot != Slot::Source) else {
            return say(s, "Only knobs of the mixer can follow a sound".into());
        };
        let fader = (id.slot, id.index) == (Slot::Strip, STRIP_GAIN);
        let there = if fader { now * 0.25 } else { f32::from(u8::from(now < 0.5)) };
        self.edit();
        let from = Ear::Channel(0);
        let all = &mut self.project.strips[i].followers;
        all.push(Follow::new(from, id.slot, id.index, now, there));
        self.desk.follow = Page { open: Some(all.len() as u8 - 1), picking: true };
        self.show_follow_page(i);
    }

    pub(super) fn follow_press(&mut self, s: &mut State, i: usize, t: Fo) {
        let page = &mut self.desk.follow;
        match t {
            Fo::Open(n) => *page = Page { open: (page.open != Some(n)).then_some(n), picking: false },
            Fo::From(n) => *page = Page { open: Some(n), picking: !page.picking },
            Fo::Time => {
                self.grab = Some(Grab::Level(self.project.strips[i].delay));
                self.edit();
            }
            Fo::Set(n, part) => {
                if let Some(f) = self.project.strips[i].followers.get(usize::from(n)) {
                    self.grab = Some(Grab::Level(part.place(f)));
                    self.edit();
                }
            }
            Fo::Wait => {
                self.edit();
                self.project.compensate ^= true;
            }
            Fo::Hear(n, from) => {
                page.picking = false;
                self.edit();
                if let Some(f) = self.project.strips[i].followers.get_mut(usize::from(n)) {
                    f.from = from;
                }
            }
            Fo::Write(n) => self.rename(s, Named::Formula(i, usize::from(n))),
            Fo::Remove(n) => {
                *page = Page::default();
                self.edit();
                let all = &mut self.project.strips[i].followers;
                if usize::from(n) < all.len() {
                    all.remove(usize::from(n));
                }
            }
        }
    }

    pub(super) fn follow_drag(&mut self, i: usize, t: Fo, from: f32, dx: f32) {
        let by = dx * self.fine();
        match t {
            Fo::Time => {
                self.project.strips[i].delay = ((from + by * MS) * 10.0).round() / 10.0;
                let v = &mut self.project.strips[i].delay;
                *v = v.clamp(-MOST_DELAY, MOST_DELAY);
            }
            Fo::Set(n, part) => {
                if let Some(f) = self.project.strips[i].followers.get_mut(usize::from(n)) {
                    *part.of(f) = part.value((from + by / ACROSS).clamp(0.0, 1.0));
                }
            }
            _ => {}
        }
    }

    /// The knob a follower turns, by name.
    fn follows(&self, i: usize, f: &Follow) -> String {
        let id = ParamId::new(i as u16, f.slot, f.index);
        let knob = self.project.knob(id).map_or("Nothing", |k| k.desc.name);
        match f.slot {
            Slot::Insert(k) => format!("{} {knob}", self.slot_name(&self.project.strips[i].inserts[usize::from(k)])),
            _ => knob.into(),
        }
    }

    /// Place `at` of the knob a follower turns, as that knob's value is read.
    fn follower_says(&self, i: usize, f: &Follow, at: f32) -> String {
        let id = ParamId::new(i as u16, f.slot, f.index);
        let Some(knob) = self.project.knob(id) else { return String::new() };
        let v = knob.value(at);
        match (knob.scale, f.slot) {
            (Scale::Level, _) => format!("{} dB", db_text(v)),
            (_, Slot::Insert(k)) => {
                let ins = &self.project.strips[i].inserts[usize::from(k)];
                let own = crate::create::render::effect(&self.project, ins);
                let built_in = usize::from(f.index) < own.descs().len() && !matches!(own.kind, EffectKind::Plugin(_));
                if built_in { own.text(usize::from(f.index), v) } else { format!("{:.0}%", at * 100.0) }
            }
            _ if knob.desc.max - knob.desc.min <= 2.0 => format!("{:.0}%", v * 100.0),
            _ => format!("{v:.1}"),
        }
    }

    /// What `e` is called.
    pub(super) fn ear_name(&self, e: Ear) -> &str {
        match e {
            Ear::Channel(c) => self.project.channels.get(c).map_or("nothing", |c| c.name.as_str()),
            Ear::Strip(k) => self.project.strips.get(k).map_or("nothing", |s| s.name.as_str()),
        }
    }

    /// The page from `r` on; where it ends.
    pub(super) fn follow_page(&mut self, p: &mut Painter, s: &mut State, r: Rect, room: Rect, i: usize) -> f32 {
        let mut y = r.y;
        let tint = tint_of(i, &self.project.strips[i]);
        let ms = self.project.strips[i].delay;
        let said = match ms {
            0.0 => "with the rest".into(),
            _ => format!("{:.1} ms {}", ms.abs(), if ms > 0.0 { "later" } else { "earlier" }),
        };
        let at = 0.5 + ms / (2.0 * MOST_DELAY);
        bar(p, s, Rect::new(r.x, y, r.w, TOUCH), room, ("Plays", &said), (0.5, at), tint, Fo::Time);
        y += TOUCH + S1;
        if i == 0 {
            let b = Rect::new(r.x, y, r.w, TOUCH);
            let on = self.project.compensate;
            toggle_in(p, s, b, room, "Wait for late effects", on, SENDS, Cr::Mix(Mx::Follow(Fo::Wait)));
            y += TOUCH + S1;
        }
        let line = |p: &mut Painter, y: &mut f32, text: &str, st: Style| {
            *y += 16.0;
            if *y > room.y && *y < room.y + room.h {
                p.text_in(r.x + S1, *y, r.w - S2, st, text);
            }
        };
        line(p, &mut y, "Follows a sound", kit::CAPTION);
        y += S2;
        let all = self.project.strips[i].followers.clone();
        if all.is_empty() {
            line(p, &mut y, "Hold any mixer knob, then Follow: it moves with", SMALL);
            line(p, &mut y, "a channel's loudness, as a bass under the kick", SMALL);
        }
        for (n, f) in all.iter().enumerate() {
            let k = n as u8;
            let open = self.desk.follow.open == Some(k);
            let what = if f.formula.trim().is_empty() { self.ear_name(f.from) } else { "a formula" };
            let label = format!("{} follows {what}", self.follows(i, f));
            let b = Rect::new(r.x, y, r.w, TOUCH);
            if cut(b, room).is_some() {
                let t = Cr::Mix(Mx::Follow(Fo::Open(k)));
                let ground = if open || s.pressed(Target::Create(t)) { fade(tint, 0x48) } else { kit::INK3 };
                p.outlined(b.x, b.y, b.w, b.h, kit::R2, ground, 1.0, if open { tint } else { kit::LINE });
                p.text_in(b.x + S3, b.y + 29.0, b.w - S3 * 2.0, NAME, &label);
                touch(s, b, room, t);
            }
            y += TOUCH + S1;
            if open {
                y = self.follower(p, s, Rect::new(r.x, y, r.w, 0.0), room, (i, k), f);
            }
        }
        y + S2
    }

    fn follower(
        &mut self,
        p: &mut Painter,
        s: &mut State,
        r: Rect,
        room: Rect,
        (i, k): (usize, u8),
        f: &Follow,
    ) -> f32 {
        let mut y = r.y;
        let mut next = |h: f32| {
            y += h + S1;
            Rect::new(r.x, y - h - S1, r.w, h)
        };
        let mix = |t| Cr::Mix(Mx::Follow(t));
        if self.desk.follow.picking {
            let channels = (0..self.project.channels.len()).map(Ear::Channel);
            let strips = (1..self.project.strips.len()).filter(|&x| x != i && self.project.can_route(x, i));
            for e in channels.chain(strips.map(Ear::Strip)) {
                let b = next(TOUCH);
                let sort = if matches!(e, Ear::Strip(_)) { "strip " } else { "" };
                self.wide_button(p, s, b, room, &format!("{sort}{}", self.ear_name(e)), mix(Fo::Hear(k, e)));
                if let (Some(_), Ear::Channel(c)) = (cut(b, room), e) {
                    p.rect(b.x + S2, b.y + S3, 4.0, b.h - S3 * 2.0, 2.0, look::hue(c));
                }
            }
            self.wide_button(p, s, next(TOUCH), room, "Cancel", mix(Fo::From(k)));
            return y;
        }
        let typed = Named::Formula(i, usize::from(k));
        let typing = matches!(&self.naming, Some((w, _)) if *w == typed);
        let formula = !f.formula.trim().is_empty();
        let label = format!("Listens to:  {}", self.ear_name(f.from));
        self.wide_button(p, s, next(TOUCH), room, &label, mix(Fo::From(k)));
        let b = next(TOUCH);
        if cut(b, room).is_some_and(|c| c.h == b.h) {
            let text = if typing { self.naming.as_ref().map_or("", |x| x.1.as_str()) } else { f.formula.as_str() };
            let hint = "Formula, such as level * sin(beat)";
            kit::field(p, s, b, kit::Icon::Pencil, (text, hint), typing, Target::Create(mix(Fo::Write(k))));
        }
        let wrong = if formula && !typing { Formula::new(&f.formula).err() } else { None };
        if let Some(why) = wrong {
            let b = next(16.0);
            if b.y > room.y && b.y + b.h < room.y + room.h {
                p.text_in(b.x + S1, b.y + 12.0, b.w - S2, Style { colour: kit::REC, ..SMALL }, &why);
            }
        }
        let tint = tint_of(i, &self.project.strips[i]);
        let parts: &[Part] = if formula { &Part::FORMULA } else { &Part::LOUDNESS };
        for &part in parts {
            let at = part.place(f);
            let said = match part {
                Part::Low => self.follower_says(i, f, f.low),
                Part::High => self.follower_says(i, f, f.high),
                Part::Quiet => format!("{:.0} dB", f.quiet),
                Part::Loud => format!("{:.0} dB", f.loud),
                Part::Attack => format!("{:.0} ms", f.attack),
                Part::Release => format!("{:.0} ms", f.release),
                Part::A | Part::B | Part::C => format!("{at:.2}"),
            };
            let name = match part {
                Part::Low if formula => "At 0",
                Part::High if formula => "At 1",
                _ => part.name(),
            };
            bar(p, s, next(TOUCH), room, (name, &said), (0.0, at), tint, Fo::Set(k, part));
        }
        self.wide_button(p, s, next(TOUCH), room, "Stop following", mix(Fo::Remove(k)));
        y
    }
}

/// A bar dragged across: its name at the left, its value at the right, filled from its start to where it is.
#[allow(clippy::too_many_arguments, reason = "a control is drawn from all it shows")]
fn bar(
    p: &mut Painter,
    s: &mut State,
    b: Rect,
    room: Rect,
    (name, value): (&str, &str),
    (from, to): (f32, f32),
    tint: u32,
    t: Fo,
) {
    if cut(b, room).is_none() {
        return;
    }
    let t = Cr::Mix(Mx::Follow(t));
    let edge = if s.pressed(Target::Create(t)) { tint } else { kit::LINE_SOFT };
    p.outlined(b.x, b.y, b.w, b.h, kit::R2, kit::INK0, 1.0, edge);
    let (w, lo, hi) = (b.w - 2.0, from.min(to), from.max(to));
    p.rect(b.x + 1.0 + w * lo, b.y + 1.0, (w * (hi - lo)).max(2.0), b.h - 2.0, kit::R1, fade(tint, 0x50));
    let vw = p.text_width(VALUE, value);
    p.text_in(b.x + S2, b.y + 29.0, b.w - vw - S3 * 2.0, NAME, name);
    p.text(b.x + b.w - S2 - vw, b.y + 28.0, VALUE, value);
    touch(s, b, room, t);
}

#[cfg(test)]
mod tests {
    use djsugar_studio::param::INSERT_MIX;

    use super::super::fxui::{Dm, Fx};
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::Insert;
    use crate::state::View;

    fn mixer() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::MIXER;
        s.create.desk.strip = 2;
        s
    }

    /// Presses `t`, drags by `dx`, lets go; the page scrolled so that it shows, at `size`.
    fn act(s: &mut State, t: Fo, dx: f32, size: (f32, f32)) {
        let t = Cr::Mix(Mx::Follow(t));
        for n in 0..60 {
            s.create.scroll_column(n as f32 * 40.0);
            paint_at(s, size.0, size.1);
            if s.rect_of(Target::Create(t)).is_some_and(|r| r.h >= TOUCH) {
                break;
            }
        }
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen"));
        let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(t, (x, y));
        if dx != 0.0 {
            s.create_drag(t, x + dx, y);
        }
        s.create_release(t, (x + dx, y));
        paint_at(s, size.0, size.1);
    }

    #[test]
    fn a_fader_is_made_to_duck_under_the_kick_from_its_menu_and_shaped_by_touch() {
        for size in [(890.0, 411.0), (1920.0, 1080.0)] {
            let mut s = mixer();
            let gain = ParamId::new(2, Slot::Strip, STRIP_GAIN);
            s.with_create(|c, s| c.knob_menu(s, Cr::Turn(gain), gain));
            s.with_create(|c, s| c.follow_new(s, gain));
            paint_at(&mut s, size.0, size.1);
            act(&mut s, Fo::Hear(0, Ear::Channel(1)), 0.0, size);
            let of = |s: &State| s.create.project.strips[2].followers[0].clone();
            let f = of(&s);
            assert_eq!((f.from, f.slot, f.index), (Ear::Channel(1), Slot::Strip, STRIP_GAIN));
            assert!(f.high < f.low * 0.5, "it gives way");
            act(&mut s, Fo::Set(0, Part::Release), 60.0, size);
            assert!(of(&s).release > f.release + 50.0, "{}", of(&s).release);
            act(&mut s, Fo::Set(0, Part::High), -400.0, size);
            assert_eq!(of(&s).high, 0.0);
            act(&mut s, Fo::Time, -40.0, size);
            assert_eq!(s.create.project.strips[2].delay, -10.0);
            act(&mut s, Fo::Remove(0), 0.0, size);
            assert!(s.create.project.strips[2].followers.is_empty());
        }
    }

    #[test]
    fn a_formula_is_typed_taken_back_and_says_what_is_wrong() {
        let mut s = mixer();
        s.create.project.strips[2].inserts[0] = Insert::new(3);
        let mix = ParamId::new(2, Slot::Insert(0), INSERT_MIX);
        s.with_create(|c, s| c.follow_new(s, mix));
        s.create.desk.follow.picking = false;
        paint_at(&mut s, 890.0, 411.0);
        let write = |s: &mut State, text: &str| {
            s.with_create(|c, s| c.follow_press(s, 2, Fo::Write(0)));
            s.create.naming = Some((Named::Formula(2, 0), text.into()));
            s.create.typed_end(true);
        };
        write(&mut s, "a + level *");
        let now = s.create.project.strips[2].followers[0].formula.clone();
        assert_eq!(now, "a + level *");
        assert!(Formula::new(&now).is_err());
        paint_at(&mut s, 890.0, 411.0);
        write(&mut s, "level * a");
        assert!(Formula::new(&s.create.project.strips[2].followers[0].formula).is_ok());
        act(&mut s, Fo::Set(0, Part::A), 400.0, (890.0, 411.0));
        assert_eq!(s.create.project.strips[2].followers[0].abc[0], 1.0);
        write(&mut s, "");
        assert!(s.create.project.strips[2].followers[0].formula.is_empty(), "back to the loudness alone");
        // The master's page has the switch for the whole mixer.
        s.create.desk.strip = 0;
        act(&mut s, Fo::Wait, 0.0, (890.0, 411.0));
        assert!(!s.create.project.compensate);
    }

    #[test]
    fn a_knobs_menu_offers_follow() {
        let mut s = mixer();
        let gain = ParamId::new(2, Slot::Strip, STRIP_GAIN);
        paint_at(&mut s, 1920.0, 1080.0);
        s.with_create(|c, s| c.knob_menu(s, Cr::Fader(2), gain));
        paint_at(&mut s, 1920.0, 1080.0);
        let t = Cr::Fx(Fx::Menu(Dm::Follow));
        let r = s.rect_of(Target::Create(t)).expect("it is in the menu");
        s.create_press(t, (r.x + 5.0, r.y + 5.0));
        assert_eq!(s.create.project.strips[2].followers.len(), 1);
    }
}
