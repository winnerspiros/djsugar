//! A mixer of up to 125 inserts and more on any screen: the map of them all under the strips, what follows the last
//! strip (one more, all 125, those not used taken away), and a strip lifted by its head and put down in another place.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::kit::{self, S1, S2, S3, S4};
use super::mixer::{Mx, STRIP_W, STRIPS, cut, tint_of};
use super::mixer_slots::tag;
use super::{Cr, Create, SUGAR, TEXT, TOUCH, fade, hit, say};
use crate::create::strips::plain_name;
use crate::create::{INSERTS, look};
use crate::state::{Key, State, Target};

/// The map is shown once the strips take this many times the room there is.
const MANY: f32 = 1.5;
/// How far a pointer goes before the strip it holds comes along.
const LIFT: f32 = 8.0;
/// Carried this near the end of the strips they scroll, by as much as this in a second.
const EDGE: f32 = 56.0;
const PACE: f32 = 1600.0;
/// Strips gone along by Page Up and Page Down.
const PAGE: usize = 8;

/// A strip under the finger that lifted it.
#[derive(Clone, Copy, Debug)]
struct Lifted {
    from: usize,
    at: (f32, f32),
    moved: bool,
}

/// The strips' own state, one field of the desk.
#[derive(Debug, Default)]
pub(super) struct Many {
    lifted: Option<Lifted>,
    /// Where the strips beside the master and the map were drawn, the map empty where there is none.
    area: Rect,
    map: Rect,
    /// The strips beside the master that stand there, in their order: those in folded groups do not.
    pub shown: Vec<usize>,
    /// The strip last chosen on the screen: another chosen since is brought into view.
    seen: usize,
    /// When the strips last scrolled under what is carried.
    rolled: Option<std::time::Instant>,
}

impl Many {
    pub fn carrying(&self) -> bool {
        self.lifted.is_some()
    }

    /// Whether strip `i` is the one lifted.
    pub fn lifts(&self, i: usize) -> bool {
        self.lifted.is_some_and(|c| c.from == i)
    }
}

impl Create {
    /// The room of the strips in `r`, less the map drawn under them where there are many.
    pub(super) fn strips_room(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> Rect {
        let area = Rect::new(r.x + STRIP_W + S1, r.y, r.w - STRIP_W - S1, r.h);
        self.desk.many.shown = self.in_sight();
        let many = (self.desk.many.shown.len() + 1) as f32 * STRIP_W > area.w * MANY;
        self.desk.many.map =
            if many { Rect::new(area.x, r.y + r.h - TOUCH, area.w - S1, TOUCH) } else { Rect::default() };
        self.desk.many.area = Rect { h: area.h - if many { TOUCH } else { 0.0 }, ..area };
        self.follow_choice();
        if many {
            self.bars_of_all(p, s);
        }
        Rect { h: self.desk.many.area.h, ..r }
    }

    /// How far the strips can scroll: to the place after the last.
    fn furthest(&self) -> f32 {
        ((self.desk.many.shown.len() + 1) as f32 * STRIP_W - self.desk.many.area.w + S2).max(0.0)
    }

    /// Scrolls as far as it takes to show the strip chosen since the last frame, and no further than there is.
    fn follow_choice(&mut self) {
        let (i, w, most) = (self.desk.strip, self.desk.many.area.w, self.furthest());
        let place = self.desk.many.shown.iter().position(|&k| k == i);
        let at = &mut self.desk.at[usize::from(STRIPS)].0;
        if std::mem::replace(&mut self.desk.many.seen, i) != i
            && let Some(n) = place
        {
            let x = n as f32 * STRIP_W;
            *at = at.min(x).max(x + STRIP_W - w);
        }
        *at = at.clamp(0.0, most);
    }

    /// Every strip as a bar with its colour and level, the part on the screen framed: a touch goes there.
    fn bars_of_all(&mut self, p: &mut Painter, s: &mut State) {
        let (m, n) = (self.desk.many.map, self.desk.many.shown.len());
        let t = Target::Create(Cr::Mix(Mx::Overview));
        hit(s, m, t);
        let b = Rect::new(m.x, m.y + S2, m.w, m.h - S4);
        p.outlined(b.x, b.y, b.w, b.h, kit::R1, kit::INK0, 1.0, kit::LINE_SOFT);
        let w = b.w / n as f32;
        let content = (n + 1) as f32 * STRIP_W;
        let part = |x: f32| (x / (content - STRIP_W) * b.w).min(b.w);
        let at = self.desk.at[usize::from(STRIPS)].0;
        let (from, to) = (part(at), part(at + self.desk.many.area.w));
        p.outlined(b.x + from, b.y, to - from, b.h, kit::R1, fade(look::HEAD, 0x12), 1.0, kit::TEXT3);
        for (place, &i) in self.desk.many.shown.iter().enumerate() {
            let st = &self.project.strips[i];
            let x = b.x + place as f32 * w;
            let own = Rect::new(x + w * 0.15, b.y + 3.0, (w * 0.7).max(1.0), b.h - 6.0);
            let tint = if st.mute { kit::TEXT3 } else { tint_of(i, st) };
            p.rect(own.x, own.y + own.h - 4.0, own.w, 4.0, 1.0, fade(tint, 0x80));
            let level = self.desk.meters.get(i).map_or(0.0, |m| m.shown());
            if level > 0.0 {
                let h = (own.h * level).max(4.0);
                p.rect(own.x, own.y + own.h - h, own.w, h, 1.0, tint);
            }
            if i == self.desk.strip {
                p.rect(own.x.min(x + w * 0.5 - 1.5), b.y - 4.0, own.w.max(3.0), 3.0, 1.5, look::HEAD);
            }
        }
        // Under a finger, which strip it is on: the bars are finer than that.
        if s.pressed(t)
            && let Some(&at) = s.fingers_on(|x| x == t).first()
            && let Some(i) = self.map_at(at.0)
        {
            p.layer();
            let all = self.project.strips.len() - 1;
            tag(p, self.desk.many.area, (at.0, m.y), &self.project.strips[i].name, &format!("Insert {i} of {all}"));
        }
    }

    /// The strip at `x` along the map.
    fn map_at(&self, x: f32) -> Option<usize> {
        let (m, shown) = (self.desk.many.map, &self.desk.many.shown);
        let last = shown.len().checked_sub(1).filter(|_| m.w > 0.0)?;
        shown.get((((x - m.x) / m.w * shown.len() as f32).max(0.0) as usize).min(last)).copied()
    }

    /// The strip under a finger on the map.
    pub(super) fn map_strip(&self, x: f32, y: f32) -> Option<usize> {
        if self.desk.many.map.hit(x, y) { self.map_at(x) } else { None }
    }

    /// The map touched or dragged along at `x`: the strips there come into view.
    pub(super) fn map_go(&mut self, x: f32) {
        let (m, w, most) = (self.desk.many.map, self.desk.many.area.w, self.furthest());
        if m.w > 0.0 {
            let mid = (x - m.x) / m.w * self.desk.many.shown.len() as f32 * STRIP_W;
            self.desk.at[usize::from(STRIPS)].0 = (mid - w * 0.5).clamp(0.0, most);
        }
    }

    /// The map let go at `x` after a tap: that strip is chosen.
    pub(super) fn map_pick(&mut self, x: f32) {
        if let Some(i) = self.map_at(x) {
            self.desk.strip = i;
        }
    }

    /// The place after the last strip: one more, all of them, or those nothing uses taken away.
    pub(super) fn after_last(&mut self, p: &mut Painter, s: &mut State, r: Rect, room: Rect) {
        let Some(shown) = cut(r, room) else { return };
        if shown.w < r.w * 0.5 {
            return;
        }
        let n = self.project.strips.len() - 1;
        let tools = [
            (kit::Icon::Plus, "Add insert", Mx::Add, true),
            (kit::Icon::Mixer, "All 125", Mx::All, n < INSERTS),
            (kit::Icon::Delete, "Unused", Mx::Tidy, self.project.unused_strips() > 0),
        ];
        let mut y = r.y + S2;
        for (mark, label, t, _) in tools.into_iter().filter(|t| t.3) {
            let b = Rect::new(r.x, y, r.w, TOUCH);
            if y + TOUCH <= r.y + r.h {
                kit::small_tool(p, s, b, (Some(mark), label), kit::Look::Quiet, Target::Create(Cr::Mix(t)));
            }
            y += TOUCH + S1;
        }
    }

    pub(super) fn strips_all(&mut self, s: &mut State) {
        if self.project.strips.len() > INSERTS {
            return;
        }
        self.edit();
        let n = self.project.fill_strips();
        say(s, format!("{n} inserts added: {INSERTS} and the master"));
    }

    pub(super) fn strips_tidy(&mut self, s: &mut State) {
        if self.project.unused_strips() == 0 {
            return;
        }
        self.edit();
        let id = self.project.strips[self.desk.strip].id;
        let n = self.project.tidy_strips();
        self.desk.linked.clear();
        self.desk.strip = self.project.strips.iter().position(|x| x.id == id).unwrap_or(0);
        say(s, format!("{n} unused inserts taken away"));
    }

    pub(super) fn strip_added(&mut self) {
        self.edit();
        let name = plain_name(self.project.strips.len());
        self.desk.strip = self.project.add_strip(&name);
    }

    /// Strip `i`'s head dragged to `at`: a pointer takes the strip along, a finger only once it was held. False
    /// when it is not carried, and the drag scrolls.
    pub(super) fn strip_drag(&mut self, i: usize, at: (f32, f32)) -> bool {
        let far = (at.0 - self.tap.0).abs() > LIFT;
        match &mut self.desk.many.lifted {
            Some(c) => (c.at, c.moved) = (at, c.moved || far),
            None if self.roll.mouse && i > 0 => {
                if far {
                    self.desk.many.lifted = Some(Lifted { from: i, at, moved: true });
                }
            }
            None => return false,
        }
        true
    }

    /// Strip `i`'s head held, or right clicked: lifted by a finger; a click opens the strip's own page.
    pub(super) fn strip_hold(&mut self, s: &State, i: usize, at: (f32, f32)) {
        if s.right_clicked() || i == 0 {
            self.strip_page_open(i);
        } else {
            self.desk.many.lifted = Some(Lifted { from: i, at, moved: false });
        }
    }

    fn strip_page_open(&mut self, i: usize) {
        (self.desk.strip, self.desk.open, self.desk.tab, self.desk.ask) = (i, true, 2, None);
    }

    /// The head let go. True when the strip was held or carried, which a tap was not.
    pub(super) fn strip_release(&mut self, i: usize) -> bool {
        match self.desk.many.lifted.take() {
            Some(c) if c.moved => {
                if let Some(to) = self.strip_land(c).filter(|&to| to != c.from) {
                    self.shift_strip(c.from, to);
                }
                true
            }
            Some(_) => {
                self.strip_page_open(i);
                true
            }
            None => false,
        }
    }

    /// The place the strip carried would take: that of the strip it is over.
    fn strip_land(&self, c: Lifted) -> Option<usize> {
        let (x, y) = c.at;
        let a = self.desk.many.area;
        self.map_strip(x, y).or_else(|| {
            let k = ((x - a.x + self.desk.at[usize::from(STRIPS)].0) / STRIP_W).max(0.0) as usize;
            let shown = &self.desk.many.shown;
            let on = x >= a.x - STRIP_W && x <= a.x + a.w;
            shown.get(k.min(shown.len().saturating_sub(1))).copied().filter(|_| on)
        })
    }

    /// Over the strips: the one carried by its name, and a line in the gap it would go to. What is carried to
    /// either end scrolls them.
    pub(super) fn strip_over(&mut self, p: &mut Painter, s: &State, r: Rect) {
        let held = |t| matches!(t, Target::Create(Cr::Mix(Mx::Pick(_))));
        if self.desk.many.carrying() && s.fingers_on(held).is_empty() {
            self.desk.many.lifted = None;
        }
        self.roll_under(s);
        let Some(c) = self.desk.many.lifted else { return };
        p.layer();
        let a = self.desk.many.area;
        let to = self.strip_land(c).filter(|_| c.moved);
        if let Some(to) = to.filter(|&to| to != c.from && self.map_strip(c.at.0, c.at.1).is_none()) {
            // Before the strip whose place it takes, or after it when it comes from the left.
            let place = self.desk.many.shown.iter().position(|&i| i == to).unwrap_or(0);
            let gap = place + usize::from(to > c.from);
            let x = a.x + gap as f32 * STRIP_W - self.desk.at[usize::from(STRIPS)].0 - S1 * 0.5;
            p.rect(x.clamp(a.x, a.x + a.w - 3.0) - 1.5, a.y + S1, 3.0, a.h - S2, 1.5, SUGAR);
        }
        let text = match to {
            Some(to) if to != c.from => format!("To place {to}"),
            _ => "Carry it to another place".into(),
        };
        tag(p, r, c.at, &self.project.strips[c.from].name, &text);
    }

    /// Scrolls the strips while a strip or a slot is carried near one end of them.
    fn roll_under(&mut self, s: &State) {
        let carrying = self.desk.many.carrying() || self.desk.hand.carrying();
        let finger = s.fingers_on(|t| matches!(t, Target::Create(Cr::Mix(_)))).first().copied();
        let a = self.desk.many.area;
        let near = finger.filter(|&(x, y)| carrying && a.hit(x, y)).map(|(x, _)| {
            let (left, right) = (a.x + EDGE - x, x - (a.x + a.w - EDGE));
            (right.max(0.0) - left.max(0.0)) / EDGE
        });
        let Some(by) = near.filter(|by| *by != 0.0) else {
            self.desk.many.rolled = None;
            return;
        };
        let was = self.desk.many.rolled.replace(crate::clock::now());
        let dt = was.map_or(0.0, |t| crate::clock::elapsed(t).as_secs_f32().min(0.05));
        let most = self.furthest();
        let at = &mut self.desk.at[usize::from(STRIPS)].0;
        *at = (*at + by * PACE * dt).clamp(0.0, most);
    }

    /// The keys that go far along the strips.
    pub(super) fn far_key(&mut self, key: Key) -> bool {
        let shown = self.in_sight();
        let last = shown.len();
        // The master, then those in sight.
        let at = shown.iter().position(|&i| i == self.desk.strip).map_or(0, |n| n + 1);
        let to = match key {
            Key::Home => 0,
            Key::End => last,
            Key::PageUp => at.saturating_sub(PAGE),
            Key::PageDown => (at + PAGE).min(last),
            _ => return false,
        };
        self.desk.strip = to.checked_sub(1).map_or(0, |n| shown[n]);
        true
    }

    /// Strip `i`'s number before its name, left out where the name ends in it already; how wide it is.
    pub(super) fn strip_number(&self, p: &mut Painter, (x, y): (f32, f32), i: usize) -> f32 {
        let n = i.to_string();
        if i == 0 || self.project.strips[i].name.ends_with(&n) {
            return 0.0;
        }
        p.text(x, y, Style { colour: kit::TEXT3, ..kit::CAPTION }, &n) + S1
    }
}

/// How the look of a strip under a finger that lifted it differs: its place is left dim.
pub(super) fn dim(p: &mut Painter, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, S3, fade(kit::INK1, 0xb0));
    p.outlined(r.x, r.y, r.w, r.h, S3, 0, 1.0, fade(TEXT, 0x30));
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::Insert;
    use crate::state::{Mods, View};

    const PHONE: (f32, f32) = (890.0, 411.0);
    const DESK: (f32, f32) = (1920.0, 1080.0);
    const MOUSE: u64 = u64::MAX;

    fn mixer((w, h): (f32, f32)) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::MIXER;
        paint_at(&mut s, w, h);
        s
    }

    fn mid(s: &State, m: Mx) -> (f32, f32) {
        let r = s.rect_of(Target::Create(Cr::Mix(m))).unwrap_or_else(|| panic!("{m:?} is on the screen"));
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    fn tap(s: &mut State, at: (f32, f32), size: (f32, f32)) {
        s.pointer_down(1, at.0, at.1);
        s.pointer_up(1, at.1);
        paint_at(s, size.0, size.1);
    }

    fn drag(s: &mut State, id: u64, hold: bool, from: (f32, f32), to: (f32, f32), size: (f32, f32)) {
        s.pointer_down(id, from.0, from.1);
        if hold {
            crate::clock::pass(std::time::Duration::from_millis(crate::state::LONG_PRESS_MS as u64));
            s.tick();
        }
        paint_at(s, size.0, size.1);
        s.pointer_move(id, to.0, to.1);
        paint_at(s, size.0, size.1);
        s.pointer_up(id, to.1);
        paint_at(s, size.0, size.1);
    }

    fn names(s: &State) -> Vec<&str> {
        s.create.project.strips.iter().map(|x| x.name.as_str()).collect()
    }

    #[test]
    fn all_125_inserts_are_a_tap_away_and_the_map_finds_each() {
        let mut s = mixer(DESK);
        let at = mid(&s, Mx::All);
        tap(&mut s, at, DESK);
        assert_eq!(s.create.project.strips.len(), 126);
        for size in [PHONE, DESK] {
            paint_at(&mut s, size.0, size.1);
            let m = s.rect_of(Target::Create(Cr::Mix(Mx::Overview))).expect("the map");
            assert!(m.h >= TOUCH && m.y + m.h <= size.1 + 0.5, "{m:?}");
            for i in [1usize, 60, 124, 125] {
                let x = m.x + (i as f32 - 0.5) * m.w / 125.0;
                tap(&mut s, (x, m.y + 20.0), size);
                assert_eq!(s.create.desk.strip, i);
                let r = s.rect_of(Target::Create(Cr::Mix(Mx::Pick(i)))).unwrap_or_else(|| panic!("{i} is shown"));
                assert!(r.w > 100.0, "all of it: {r:?}");
            }
            // Chosen by a key, a strip comes into view as well.
            for (key, i) in [(Key::Home, 0), (Key::Right, 1), (Key::PageDown, 9), (Key::End, 125), (Key::PageUp, 117)] {
                s.create_key(key, Mods::default());
                paint_at(&mut s, size.0, size.1);
                assert_eq!(s.create.desk.strip, i);
                assert!(s.rect_of(Target::Create(Cr::Fader(i))).is_some(), "strip {i} is shown");
            }
        }
        // Dragged along, the map scrolls and chooses nothing.
        let m = s.rect_of(Target::Create(Cr::Mix(Mx::Overview))).unwrap();
        drag(&mut s, 1, false, (m.x + m.w - 4.0, m.y + 20.0), (m.x + 4.0, m.y + 20.0), DESK);
        assert_eq!((s.create.desk.strip, s.create.desk.at[0].0), (117, 0.0));
        // One in use stays when the rest are tidied away.
        s.create.project.strips[70].inserts[0] = Insert::new(1);
        s.create_key(Key::End, Mods::default());
        paint_at(&mut s, DESK.0, DESK.1);
        s.create.desk.at[0].0 = f32::MAX;
        paint_at(&mut s, DESK.0, DESK.1);
        let at = mid(&s, Mx::Tidy);
        tap(&mut s, at, DESK);
        assert_eq!(names(&s), ["Master", "Drums", "Bass", "FX", "Insert 70"]);
        s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(names(&s).len(), 126, "undone in one step");
    }

    #[test]
    fn a_strip_is_carried_by_its_head_and_a_finger_that_only_drags_scrolls() {
        let mut s = mixer(DESK);
        s.create.desk.linked = vec![1, 3];
        let (a, b) = (mid(&s, Mx::Pick(1)), mid(&s, Mx::Pick(3)));
        drag(&mut s, MOUSE, false, a, (b.0 + 40.0, b.1), DESK);
        assert_eq!(names(&s), ["Master", "Bass", "FX", "Drums"]);
        assert_eq!((s.create.desk.strip, s.create.project.channels[0].strip), (3, 3), "with what plays into it");
        assert_eq!(s.create.desk.linked, [3, 2], "still linked with the same one");
        // Not past half of the next strip, it stays.
        let a = mid(&s, Mx::Pick(1));
        drag(&mut s, MOUSE, false, a, (a.0 + 50.0, a.1), DESK);
        assert_eq!(names(&s), ["Master", "Bass", "FX", "Drums"]);
        s.create.strips_all(&mut State::new(None, |_| None, None, 48_000));
        paint_at(&mut s, PHONE.0, PHONE.1);
        let a = mid(&s, Mx::Pick(3));
        drag(&mut s, 1, false, a, (a.0 - 200.0, a.1), PHONE);
        assert!(s.create.desk.at[0].0 >= 190.0 && names(&s)[3] == "Drums", "a finger scrolls");
        s.create.desk.at[0].0 = 0.0;
        paint_at(&mut s, PHONE.0, PHONE.1);
        let a = mid(&s, Mx::Pick(2));
        drag(&mut s, 1, true, a, (a.0 - 120.0, a.1), PHONE);
        assert_eq!(names(&s)[..4], ["Master", "FX", "Bass", "Drums"], "held first, it is carried");
        // Far along, by the map.
        let (a, m) = (mid(&s, Mx::Pick(1)), s.rect_of(Target::Create(Cr::Mix(Mx::Overview))).unwrap());
        drag(&mut s, 1, true, a, (m.x + 99.5 * m.w / 125.0, m.y + 24.0), PHONE);
        assert_eq!(s.create.project.strips[100].name, "FX");
        // Held and let go, it opens the strip's own page.
        let a = mid(&s, Mx::Pick(s.create.desk.strip));
        drag(&mut s, 1, true, a, a, PHONE);
        assert_eq!((s.create.desk.strip, s.create.desk.tab), (100, 2));
    }

    #[test]
    fn a_full_desk_is_painted_inside_a_frame() {
        if std::env::var_os("LLVM_PROFILE_FILE").is_some() {
            return;
        }
        let mut s = mixer(DESK);
        s.create.project.fill_strips();
        for st in &mut s.create.project.strips {
            for (k, x) in st.inserts.iter_mut().enumerate() {
                *x = Insert::new(k as u8 + 1);
            }
        }
        let budget = if cfg!(debug_assertions) { 16.0 } else { 4.0 };
        let cpu = || djsugar_engine::thread_cpu_ns().map(|n| n as f64 / 1e6);
        let mut p = paint_at(&mut s, DESK.0, DESK.1);
        for (size, grid) in [(PHONE, false), (DESK, false), (PHONE, true), (DESK, true)] {
            s.create.desk.routes = grid;
            let mut best = f64::INFINITY;
            for _ in 0..5 {
                let Some(from) = cpu() else { return };
                for f in 0..20 {
                    s.create_wheel(size.0 * 0.3, size.1 * 0.6, if f % 2 == 0 { -400.0 } else { 300.0 });
                    p.begin(2.6);
                    crate::sugar::paint(&mut p, &mut s, size.0, size.1);
                }
                best = best.min((cpu().unwrap_or(from) - from) / 20.0);
            }
            eprintln!("a full desk at {}, routing {grid}: {best:.2} ms a frame", size.0);
            assert!(best < budget, "at {} with routing {grid}: {best:.1} ms a frame", size.0);
        }
    }

    #[test]
    fn strips_folded_away_are_not_on_the_map_nor_stopped_at() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = crate::state::View::Create;
        s.create.section = super::super::MIXER;
        s.create.project.fill_strips();
        let g = s.create.project.group_strips(&[2, 3, 4], "Low").unwrap();
        s.create.project.strips[g].group = crate::create::Group::Folded;
        s.create.desk.strip = g;
        super::super::tests::paint_at(&mut s, 1920.0, 1080.0);
        let c = &mut s.create;
        let away: Vec<usize> = (1..c.project.strips.len()).filter(|&i| c.project.is_folded_away(i)).collect();
        assert_eq!(away.len(), 3);
        let m = c.desk.many.map;
        let all: Vec<usize> = (0..=2000).filter_map(|x| c.map_at(m.x + m.w * x as f32 / 2000.0)).collect();
        assert!(all.iter().all(|i| !away.contains(i)) && all.last() == Some(&(c.project.strips.len() - 1)));
        assert!(c.desk.many.shown.iter().all(|i| all.contains(i)), "every one in sight is");
        for key in [Key::PageDown, Key::PageUp, Key::End, Key::Home, Key::PageDown] {
            assert!(c.far_key(key) && !away.contains(&c.desk.strip));
        }
    }
}
