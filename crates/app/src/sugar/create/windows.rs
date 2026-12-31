//! How Create's views stand on a wide screen: docked side by side and over one another in any order, lifted out as
//! windows over them, or in windows of the system's own. Any view's bar is dragged onto a mark to dock it there; how
//! they stand is kept, and can be kept by name.

use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::kit::{self, Icon, LABEL, Look, R2, R3, S1, S2, S3, S4, S5, SMALL, SUGAR, TEXT, TOUCH};
use super::*;
use crate::create::look;

/// The changes so far, a view of its own beside the sections.
pub(super) const CHANGES: u8 = 6;
const VIEWS: u8 = 7;
/// The least a view is given, and what a lifted one starts as, of the room.
const LEAST: (f32, f32) = (320.0, 180.0);
const LIFTED: (f32, f32) = (0.58, 0.6);
/// A view's bar, for a pointer and for a finger; the gap two docked views are parted by, and how far about it is held.
const BAR: (f32, f32) = (32.0, 44.0);
const GAP: f32 = 4.0;
const GRIP: f32 = 8.0;
/// The width the browser's edge is held by, and how much of it lies over the browser.
const EDGE: (f32, f32) = (20.0, 12.0);
/// A bar pressed is dragged once it has gone this far; two presses this near in time make its view fill the room.
const DRAGGED: f32 = 8.0;
const TWICE: std::time::Duration = std::time::Duration::from_millis(350);
/// A mark a view is dropped on, and the browser's column.
const MARK: f32 = 40.0;
const COLUMN: (f32, f32) = (220.0, 460.0);
/// How many layouts of the player's own are kept.
const MINE: usize = 12;
/// Where a view in a window of its own is laid out: far to the right of everything, so a touch says which it is in.
const FAR: f32 = 20_000.0;
/// Set where the system gives a view a window of its own.
static OWN: AtomicBool = AtomicBool::new(cfg!(test));

fn own() -> bool {
    OWN.load(Ordering::Relaxed)
}

/// What a press on the windows touched; views by their number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wn {
    /// A view's bar: dragged to move it, tapped for what it could show instead.
    Bar(u8),
    /// The gap between two docked views, by its place, and the browser's edge, dragged; a window's corner.
    Seam(u8),
    Edge,
    Corner(u8),
    /// A view given all the room or not, lifted out or docked, in a window of the system's or back, and shut.
    Whole(u8),
    Lift(u8),
    Out(u8),
    Shut(u8),
    /// The first view gives its place to the second.
    Turn(u8, u8),
    /// The list of layouts, one of those built in, one of the player's, theirs kept, let go or named.
    Menu,
    Away,
    Ready(u8),
    Mine(u8),
    Keep,
    Forget(u8),
    Name(u8),
    /// A view opened beside the others, or shut; and the browser's column to its next place.
    Show(u8),
    Column(u8),
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    View(u8),
    /// Two side by side, or over one another, and the first's share.
    Two {
        across: bool,
        share: f32,
        of: Box<[Node; 2]>,
    },
}

/// The side of a view another is docked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Left,
    Right,
    Top,
    Foot,
}

const SIDES: [Side; 4] = [Side::Left, Side::Right, Side::Top, Side::Foot];

impl Side {
    fn across(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }

    fn first(self) -> bool {
        matches!(self, Side::Left | Side::Top)
    }

    /// The half of `r` at this side.
    fn half(self, r: Rect) -> Rect {
        let (w, h) = if self.across() { (r.w * 0.5, r.h) } else { (r.w, r.h * 0.5) };
        let (x, y) = if self.first() { (r.x, r.y) } else { (r.x + r.w - w, r.y + r.h - h) };
        Rect::new(x, y, w, h)
    }
}

impl Node {
    fn two(across: bool, share: f32, a: Node, b: Node) -> Node {
        Node::Two { across, share, of: Box::new([a, b]) }
    }

    fn views(&self, f: &mut impl FnMut(u8)) {
        match self {
            Node::View(v) => f(*v),
            Node::Two { of, .. } => of.iter().for_each(|n| n.views(f)),
        }
    }

    fn has(&self, v: u8) -> bool {
        let mut there = false;
        self.views(&mut |x| there |= x == v);
        there
    }

    fn count(&self) -> usize {
        let mut n = 0;
        self.views(&mut |_| n += 1);
        n
    }

    fn turn(&mut self, from: u8, to: u8) {
        match self {
            Node::View(v) if *v == from => *v = to,
            Node::View(_) => {}
            Node::Two { of, .. } => of.iter_mut().for_each(|n| n.turn(from, to)),
        }
    }

    /// Without `v`; nothing when that was all of it.
    fn without(self, v: u8) -> Option<Node> {
        match self {
            Node::View(x) => (x != v).then_some(self),
            Node::Two { across, share, of } => {
                let [a, b] = *of;
                match (a.without(v), b.without(v)) {
                    (Some(a), Some(b)) => Some(Node::two(across, share, a, b)),
                    (a, b) => a.or(b),
                }
            }
        }
    }

    /// `v` docked at `side` of the view `at`, or of the whole when it is none.
    fn dock(self, v: u8, at: Option<u8>, side: Side) -> Node {
        let beside = |n: Node, share: f32| match side.first() {
            true => Node::two(side.across(), share, Node::View(v), n),
            false => Node::two(side.across(), 1.0 - share, n, Node::View(v)),
        };
        match (self, at) {
            (n, None) => beside(n, 0.35),
            (Node::View(x), Some(a)) if x == a => beside(Node::View(x), 0.5),
            (Node::View(x), _) => Node::View(x),
            (Node::Two { across, share, of }, at) => {
                let [a, b] = *of;
                Node::two(across, share, a.dock(v, at, side), b.dock(v, at, side))
            }
        }
    }

    /// The least room it can be shown in.
    fn least(&self) -> (f32, f32) {
        match self {
            Node::View(_) => LEAST,
            Node::Two { across, of, .. } => {
                let (a, b) = (of[0].least(), of[1].least());
                match across {
                    true => (a.0 + GAP + b.0, a.1.max(b.1)),
                    false => (a.0.max(b.0), a.1 + GAP + b.1),
                }
            }
        }
    }

    /// Lays it in `r`: each view's place, and each gap with the room it parts. Shares that would leave a view too
    /// little are put right.
    fn lay(&mut self, r: Rect, views: &mut Vec<(u8, Rect)>, gaps: &mut Vec<(Rect, Rect, bool)>) {
        match self {
            Node::View(v) => views.push((*v, r)),
            Node::Two { across, share, of } => {
                let across = *across;
                let (least, room) = match across {
                    true => ((of[0].least().0, of[1].least().0), r.w - GAP),
                    false => ((of[0].least().1, of[1].least().1), r.h - GAP),
                };
                let first = (room * *share).max(least.0).min(room - least.1).floor();
                *share = first / room.max(1.0);
                let (a, gap, b) = match across {
                    true => (
                        Rect::new(r.x, r.y, first, r.h),
                        Rect::new(r.x + first, r.y, GAP, r.h),
                        Rect::new(r.x + first + GAP, r.y, room - first, r.h),
                    ),
                    false => (
                        Rect::new(r.x, r.y, r.w, first),
                        Rect::new(r.x, r.y + first, r.w, GAP),
                        Rect::new(r.x, r.y + first + GAP, r.w, room - first),
                    ),
                };
                gaps.push((gap, r, across));
                of[0].lay(a, views, gaps);
                of[1].lay(b, views, gaps);
            }
        }
    }

    /// The share of gap `n`, counted as [`Node::lay`] lays them.
    fn share(&mut self, n: &mut usize) -> Option<&mut f32> {
        let Node::Two { share, of, .. } = self else { return None };
        if *n == 0 {
            return Some(share);
        }
        *n -= 1;
        let [a, b] = &mut **of;
        a.share(n).or_else(|| b.share(n))
    }

    fn to_json(&self) -> Value {
        match self {
            Node::View(v) => json!(v),
            Node::Two { across, share, of } => json!([across, short(*share), of[0].to_json(), of[1].to_json()]),
        }
    }

    /// Read back; each view once, and only those there are.
    fn from_json(v: &Value, seen: &mut Vec<u8>) -> Option<Node> {
        if let Some(n) = v.as_u64() {
            let n = u8::try_from(n).ok().filter(|n| *n < VIEWS && !seen.contains(n))?;
            seen.push(n);
            return Some(Node::View(n));
        }
        let (across, share) = (v.get(0)?.as_bool()?, v.get(1)?.as_f64()? as f32);
        let a = Node::from_json(v.get(2)?, seen);
        let b = Node::from_json(v.get(3)?, seen);
        match (a, b) {
            (Some(a), Some(b)) => Some(Node::two(across, share.clamp(0.05, 0.95), a, b)),
            (a, b) => a.or(b),
        }
    }
}

/// A view lifted out: over the others, or in a window of the system's.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lifted {
    view: u8,
    /// Within the room, or the size of its own window.
    at: Rect,
    out: bool,
}

/// How the views stand: what is kept.
#[derive(Clone, Debug, PartialEq)]
struct Stand {
    docked: Node,
    /// The last is on top.
    lifted: Vec<Lifted>,
    /// The browser's column: 0 at the left, 1 at the right, 2 away; and its width, 0 for as wide as the room asks.
    column: u8,
    wide: f32,
}

impl Stand {
    fn one(v: u8) -> Self {
        Stand { docked: Node::View(v), lifted: Vec::new(), column: 0, wide: 0.0 }
    }

    fn has(&self, v: u8) -> bool {
        self.docked.has(v) || self.lifted.iter().any(|l| l.view == v)
    }

    fn to_json(&self) -> Value {
        let lifted = |l: &Lifted| json!([l.view, short(l.at.x), short(l.at.y), short(l.at.w), short(l.at.h), l.out]);
        json!({
            "docked": self.docked.to_json(), "lifted": self.lifted.iter().map(lifted).collect::<Vec<_>>(),
            "column": self.column, "wide": short(self.wide),
        })
    }

    fn from_json(v: &Value) -> Option<Self> {
        let mut seen = Vec::new();
        let docked = Node::from_json(v.get("docked")?, &mut seen)?;
        let mut lifted = Vec::new();
        for l in v.get("lifted").and_then(Value::as_array).into_iter().flatten() {
            let n = |i: usize| l.get(i).and_then(Value::as_f64).map(|x| x as f32).filter(|x| x.is_finite());
            let (Some(view), Some(x), Some(y), Some(w), Some(h)) = (n(0), n(1), n(2), n(3), n(4)) else { continue };
            let view = view as u8;
            if view >= VIEWS || seen.contains(&view) {
                continue;
            }
            seen.push(view);
            let out = own() && l.get(5).and_then(Value::as_bool).unwrap_or(false);
            lifted.push(Lifted { view, at: Rect::new(x, y, w, h), out });
        }
        let column = v.get("column").and_then(Value::as_u64).unwrap_or(0).min(2) as u8;
        let wide = v.get("wide").and_then(Value::as_f64).unwrap_or(0.0) as f32;
        Some(Stand { docked, lifted, column, wide })
    }
}

/// Where a dragged view lands when it is let go.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drop {
    /// At a side of a docked view, or of the whole room.
    Side(Option<u8>, Side),
    /// In place of a docked view, which goes where the dragged one was.
    Trade(u8),
    /// Over the others.
    Loose,
}

/// A bar, a gap or a corner held.
#[derive(Clone, Copy, Debug)]
struct Held {
    what: Wn,
    /// The window or share it was as it was taken, and where the finger is.
    from: Rect,
    share: f32,
    at: (f32, f32),
    moved: bool,
}

/// The windows' own state, one field of [`Create`].
#[derive(Debug)]
pub struct Desk {
    stand: Stand,
    /// The layout before F10 or a view filled the room, to go back to.
    before: Option<Stand>,
    whole: Option<u8>,
    /// The view worked in last, and the last of them that is a section with a tab.
    last: u8,
    main: u8,
    /// Where each view, gap and the room were last drawn, the views from the lowest up.
    areas: Vec<(u8, Rect)>,
    gaps: Vec<(Rect, Rect, bool)>,
    room: Rect,
    /// Where the browser's edge is held.
    edge: Option<Rect>,
    held: Option<Held>,
    /// The bar tapped last, for a second tap.
    tapped: Option<(u8, Instant)>,
    /// What a view's bar could show instead, open under it; and the list of layouts.
    turning: Option<u8>,
    menu: Option<Instant>,
    /// The window is wide enough for more than one.
    wide: bool,
    /// The view last asked to the front in its own window, and how many times one was.
    front: (u8, u32),
    /// Another copy of the app changed the list of layouts since it was drawn: what was touched is not what is there.
    pub(super) stirred: bool,
}

/// `x` in the fewest digits that tell it: these read back from a file as the very same number, which all the digits of
/// it made wider may not, and a layout is told from another by them.
fn short(x: f32) -> f64 {
    x.to_string().parse().unwrap_or_default()
}

impl Default for Desk {
    fn default() -> Self {
        let none = Rect::new(0.0, 0.0, 0.0, 0.0);
        Desk {
            stand: Stand::one(RACK),
            before: None,
            whole: None,
            last: RACK,
            main: RACK,
            areas: Vec::new(),
            gaps: Vec::new(),
            room: none,
            edge: None,
            held: None,
            tapped: None,
            turning: None,
            menu: None,
            wide: false,
            front: (0, 0),
            stirred: false,
        }
    }
}

/// The layouts there are to start from.
const READY: [&str; 6] =
    ["One view", "Song and piano", "Rack and mixer", "Song, rack and mixer", "Beat maker", "All of them"];

fn ready(n: usize) -> Stand {
    let v = Node::View;
    let (over, beside) = (|s, a, b| Node::two(false, s, a, b), |s, a, b| Node::two(true, s, a, b));
    let docked = match n {
        1 => over(0.5, v(SONG), v(PIANO)),
        2 => over(0.5, v(RACK), v(MIXER)),
        3 => over(0.52, v(SONG), beside(0.5, v(RACK), v(MIXER))),
        4 => beside(0.55, v(RACK), over(0.6, v(PIANO), v(SOUND))),
        5 => over(0.5, beside(0.6, v(SONG), v(PIANO)), beside(0.36, v(RACK), beside(0.6, v(MIXER), v(SOUND)))),
        _ => v(RACK),
    };
    Stand { docked, ..Stand::one(RACK) }
}

/// A view's mark and name.
pub(super) fn known(v: u8) -> (Icon, &'static str) {
    match v {
        CHANGES => (Icon::Undo, "Changes"),
        v => (SECTION_MARKS[usize::from(v).min(5)], SECTIONS[usize::from(v).min(5)]),
    }
}

/// The platform can open windows of its own.
pub(crate) fn allow() {
    OWN.store(true, Ordering::Relaxed);
}

/// The views that should have a window: each with its title, its size as it was last in points, and how often it was
/// asked to the front.
pub(crate) fn wanted(s: &State) -> impl Iterator<Item = (u8, &'static str, (f32, f32), u32)> + '_ {
    let w = &s.create.windows;
    let out = w.stand.lifted.iter().filter(|l| l.out);
    out.map(|l| (l.view, known(l.view).1, (l.at.w, l.at.h), if w.front.0 == l.view { w.front.1 } else { 0 }))
}

/// The system shut view `v`'s window: it is docked again.
pub(crate) fn closed(s: &mut State, v: u8) {
    s.create.take_out(v);
    s.create.show_beside(v);
    s.create.keep_windows();
}

/// View `v` painted for its own window, `size` in points, laid out where [`from`] says, far from the rest.
pub(crate) fn paint(p: &mut Painter, s: &mut State, v: u8, size: (f32, f32)) {
    s.with_create(|c, s| {
        if s.view != View::Create {
            c.refresh(s);
        }
        c.paint_own(p, s, v, size);
    });
}

#[cfg(test)]
pub(crate) fn open(s: &mut State, v: u8) {
    s.with_create(|c, s| c.win_press(s, Wn::Out(v)));
}

impl Desk {
    /// The tab lit of the first `shown` while `now` is worked in: its own, or the last one that had one.
    pub(super) fn main_of(&self, now: u8, shown: usize) -> u8 {
        if usize::from(now) < shown { now } else { self.main.min(shown as u8 - 1) }
    }
}

impl Create {
    /// The button for the list of layouts.
    pub(super) fn windows_button(&self, p: &mut Painter, s: &mut State, r: Rect) {
        let on = self.split_now() || self.windows.menu.is_some();
        let look = if on { Look::On(SUGAR) } else { Look::Quiet };
        kit::small_mark(p, s, r, Icon::Views, look, Target::Create(Cr::Win(Wn::Menu)));
    }

    /// Whether something open over the views takes the touches meant for them.
    pub(super) fn windows_covered(&self) -> bool {
        self.windows.menu.is_some() || self.windows.turning.is_some() || self.keys.open
    }

    fn win(&mut self) -> &mut Desk {
        &mut self.windows
    }

    /// Whether more than one view shows.
    pub(super) fn split_now(&self) -> bool {
        self.windows.wide && self.windows.stand.docked.count() + self.windows.stand.lifted.len() > 1
    }

    /// Whether view `v` is on the screen, as last drawn.
    pub(super) fn shows(&self, v: u8) -> bool {
        self.section == v || self.windows.areas.iter().any(|a| a.0 == v)
    }

    /// Whether the browser has the column at the side; else it is a view like the others, or away.
    pub(super) fn has_column(&self) -> bool {
        self.windows.stand.column < 2 && !self.windows.stand.has(BROWSE)
    }

    /// How the views stood when Create was last left.
    pub(super) fn windows_kept(&mut self) {
        if let Some(stand) = self.shelf.choices.desk("").and_then(Stand::from_json) {
            let mut first = None;
            stand.docked.views(&mut |v| first = first.or(Some(v)));
            self.section = first.unwrap_or(RACK);
            (self.windows.last, self.windows.stand) = (self.section, stand);
        }
    }

    fn keep_windows(&mut self) {
        let v = self.windows.stand.to_json();
        if self.shelf.choices.desk("") != Some(&v) {
            self.shelf.choices.keep_desk("", v);
            self.shelf.choices.save();
        }
    }

    /// The section asked for is worked in: where it stands, or in place of the one worked in last. On a phone it is
    /// the only one, and how the others stand is left for a wider window.
    pub(super) fn settle(&mut self, wide: bool) {
        let now = self.section;
        if !wide {
            self.windows.wide = false;
            if now > BROWSE {
                self.section = self.windows.main;
            }
            return;
        }
        self.windows.wide = true;
        let has_column = self.has_column();
        let w = &mut self.windows;
        if now == BROWSE && has_column {
            self.section = w.main;
            return self.settle(true);
        }
        if !w.stand.has(now) {
            // One in a window of its own stays there.
            let here = |v: u8| w.stand.has(v) && !w.stand.lifted.iter().any(|l| l.view == v && l.out);
            let from = [w.main, w.last].into_iter().find(|&v| here(v)).unwrap_or_else(|| {
                let mut first = RACK;
                w.stand.docked.views(&mut |v| first = v);
                first
            });
            w.stand.docked.turn(from, now);
            w.stand.lifted.iter_mut().filter(|l| l.view == from).for_each(|l| l.view = now);
            w.whole = w.whole.map(|v| if v == from { now } else { v });
        }
        if now != w.last {
            // One raised goes over the others, and one filling the room makes way.
            if let Some(i) = w.stand.lifted.iter().position(|l| l.view == now) {
                let l = w.stand.lifted.remove(i);
                w.stand.lifted.push(l);
            }
            w.whole = w.whole.filter(|&v| v == now);
        }
        w.last = now;
        if now <= SOUND {
            w.main = now;
        }
    }

    /// Works in the view under `at`: its keys, wheel and pinches are then its own.
    pub(super) fn work_at(&mut self, (x, y): (f32, f32)) {
        let found = self.windows.areas.iter().rev().find(|a| a.1.hit(x, y)).map(|a| a.0);
        if let Some(v) = found.filter(|&v| v != self.section) {
            self.section = v;
            self.bars.was = Some(v);
        }
    }

    /// Forgets where the views were: none is drawn until they are again.
    pub(super) fn windows_clear(&mut self) {
        self.windows.areas.clear();
        self.windows.gaps.clear();
    }

    /// The views in `body`: the open section alone, or as many as stand there, those lifted over the docked ones.
    pub(super) fn views(&mut self, p: &mut Painter, s: &mut State, body: Rect) {
        self.windows_clear();
        self.windows.room = body;
        let (now, bar) = (self.section, if s.fingered { BAR.1 } else { BAR.0 });
        let least = self.windows.stand.docked.least();
        let fits = self.windows.wide && body.w >= least.0 && body.h >= least.1 && body.w >= LEAST.0 * 1.5;
        let over: Vec<Lifted> = match fits {
            true => self.windows.stand.lifted.iter().filter(|l| !l.out).copied().collect(),
            false => Vec::new(),
        };
        let away = self.windows.stand.lifted.iter().any(|l| l.out && l.view == now);
        let whole = self.windows.whole.filter(|v| *v == now).or((!fits && !away).then_some(now));
        if let Some(v) = whole {
            self.pane(p, s, (v, body), self.split_now().then_some(bar), false);
            self.edge_held(s);
        } else {
            let (mut views, mut gaps) = (Vec::new(), Vec::new());
            if fits {
                self.windows.stand.docked.lay(body, &mut views, &mut gaps);
            } else {
                let mut first = RACK;
                self.windows.stand.docked.views(&mut |v| first = v);
                views.push((first, body));
            }
            let titled = views.len() > 1 || !over.is_empty() || views[0].0 > SOUND;
            // The one worked in comes last, so what it opens lies over its neighbours.
            views.sort_by_key(|v| v.0 == now);
            for v in views {
                self.pane(p, s, v, titled.then_some(bar), false);
            }
            self.edge_held(s);
            for (n, (gap, _, across)) in gaps.iter().enumerate() {
                let t = Target::Create(Cr::Win(Wn::Seam(n as u8)));
                let held = match across {
                    true => Rect::new(gap.x - GRIP, gap.y, gap.w + 2.0 * GRIP, gap.h),
                    false => Rect::new(gap.x, gap.y - GRIP, gap.w, gap.h + 2.0 * GRIP),
                };
                p.rect(gap.x, gap.y, gap.w, gap.h, 0.0, look::mix(kit::INK0, SUGAR, kit::lift(s, t)));
                hit(s, held, t);
            }
            self.windows.gaps = gaps;
            for l in over {
                let at = self.lifted_in(l.view, body);
                kit::sheet(p, at);
                // Touches meant for the window go no further than it.
                hit(s, at, Target::Create(Cr::Shield));
                self.pane(p, s, (l.view, at), Some(bar), true);
            }
        }
        self.section = now;
        self.drop_marks(p);
        self.turn_list(p, s, bar);
    }

    /// The browser's edge takes a touch before what the views have there, in a frame that has drawn the browser.
    fn edge_held(&mut self, s: &mut State) {
        if let Some(r) = self.windows.edge.take() {
            hit(s, r, Target::Create(Cr::Win(Wn::Edge)));
        }
    }

    /// The place of the lifted view `v`, kept in `room` and big enough to work in.
    fn lifted_in(&mut self, v: u8, room: Rect) -> Rect {
        let Some(l) = self.windows.stand.lifted.iter_mut().find(|l| l.view == v) else { return room };
        let r = &mut l.at;
        (r.w, r.h) = (r.w.max(LEAST.0).min(room.w), r.h.max(LEAST.1 + BAR.1).min(room.h));
        (r.x, r.y) = (r.x.min(room.w - r.w).max(0.0), r.y.min(room.h - r.h).max(0.0));
        Rect::new(room.x + r.x, room.y + r.y, r.w, r.h)
    }

    /// View `v` in `r`, under a bar of its own when `bar` is its height.
    fn pane(&mut self, p: &mut Painter, s: &mut State, (v, r): (u8, Rect), bar: Option<f32>, lifted: bool) {
        let now = self.section;
        self.windows.areas.push((v, r));
        let mut body = r;
        if let Some(h) = bar {
            // The bar is laid under the view, whose own tools may open over it.
            self.bar(p, s, v, Rect::new(r.x, r.y, r.w, h), v == now, lifted);
            body = Rect::new(r.x, r.y + h, r.w, r.h - h);
            if lifted {
                body = Rect::new(r.x + 1.0, r.y + h, r.w - 2.0, r.h - h - 1.0);
            }
        }
        self.section = v;
        self.view(p, s, body);
        self.section = now;
        if lifted {
            let edge = if v == now { fade(SUGAR, 0x90) } else { kit::LINE };
            p.outlined(r.x, r.y, r.w, r.h, R3, 0, 1.0, edge);
            let t = Target::Create(Cr::Win(Wn::Corner(v)));
            let ink = look::mix(kit::TEXT3, TEXT, kit::lift(s, t));
            let (x, y) = (r.x + r.w - 4.0, r.y + r.h - 4.0);
            for k in [4.0, 8.0, 12.0] {
                p.line((x - k, y), (x, y - k), 1.5, ink);
            }
            hit(s, Rect::new(r.x + r.w - 24.0, r.y + r.h - 24.0, 24.0, 24.0), t);
        }
        p.layer();
    }

    /// A view's bar: its name, lit while keys go to it, and what can be done with it.
    fn bar(&self, p: &mut Painter, s: &mut State, v: u8, r: Rect, on: bool, lifted: bool) {
        let t = |w: Wn| Target::Create(Cr::Win(w));
        let radius = if lifted { R3 } else { 0.0 };
        p.rect(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 1.0, radius, kit::INK2);
        p.rect(r.x + 1.0, r.y + r.h - 1.0, r.w - 2.0, 1.0, 0.0, kit::INK0);
        hit(s, r, t(Wn::Bar(v)));
        let (mark, name) = known(v);
        let ink = look::mix(if on { TEXT } else { kit::TEXT2 }, TEXT, kit::lift(s, t(Wn::Bar(v))));
        let mid = r.y + r.h * 0.5;
        kit::icon(p, (r.x + 18.0, mid), 7.5, mark, if on { SUGAR } else { ink });
        let end = r.x + 32.0 + p.text_in(r.x + 32.0, mid + 4.0, r.w * 0.5, Style { colour: ink, ..LABEL }, name);
        p.line((end + 8.0, mid - 1.5), (end + 11.0, mid + 1.5), 1.3, kit::TEXT3);
        p.line((end + 11.0, mid + 1.5), (end + 14.0, mid - 1.5), 1.3, kit::TEXT3);
        let filled = self.windows.whole == Some(v);
        let out = own() && !filled;
        let mut x = r.x + r.w - S1;
        let marks = [
            (Icon::Close, Wn::Shut(v), true),
            (Icon::Full, Wn::Whole(v), true),
            (if lifted { Icon::Views } else { Icon::Lifted }, Wn::Lift(v), !filled),
            (Icon::Window, Wn::Out(v), out),
        ];
        for (mark, w, _) in marks.into_iter().filter(|m| m.2) {
            x -= r.h;
            // Too narrow for them all, the last ones wait behind the name.
            if x < end + S5 {
                break;
            }
            let look = if filled && w == Wn::Whole(v) { Look::On(SUGAR) } else { Look::Quiet };
            kit::small_mark(p, s, Rect::new(x, r.y + 2.0, r.h, r.h - 4.0), mark, look, t(w));
        }
    }

    /// The marks a dragged view can be dropped on, the one under the finger lit with the place it means washed.
    fn drop_marks(&self, p: &mut Painter) {
        let Some(Held { what: Wn::Bar(v), moved: true, at, .. }) = self.windows.held else { return };
        p.layer();
        let drop = self.drop_at(v, at);
        let room = self.windows.room;
        let place = match drop {
            Drop::Side(None, side) => {
                let h = side.half(room);
                // Beside everything a view takes a third.
                let k = 0.7;
                let (w, t) = if side.across() { (h.w * k, h.h) } else { (h.w, h.h * k) };
                let (x, y) = if side.first() { (h.x, h.y) } else { (room.x + room.w - w, room.y + room.h - t) };
                Some(Rect::new(x, y, w, t))
            }
            Drop::Side(Some(a), side) => self.windows.areas.iter().find(|x| x.0 == a).map(|x| side.half(x.1)),
            Drop::Trade(a) => self.windows.areas.iter().find(|x| x.0 == a).map(|x| x.1),
            Drop::Loose => None,
        };
        if let Some(r) = place {
            p.outlined(r.x + 3.0, r.y + 3.0, r.w - 6.0, r.h - 6.0, R2, fade(SUGAR, 0x10), 1.5, fade(SUGAR, 0xc0));
        }
        for (m, d) in self.marks(v, at) {
            let on = d == drop;
            p.outlined(m.x, m.y, m.w, m.h, R2, if on { SUGAR } else { kit::INK3 }, 1.0, kit::LINE);
            let ink = if on { kit::ON_ACCENT } else { TEXT };
            let i = Rect::new(m.x + 10.0, m.y + 11.0, m.w - 20.0, m.h - 22.0);
            p.outlined(i.x, i.y, i.w, i.h, 2.0, 0, 1.3, ink);
            let part = match d {
                Drop::Side(_, side) => side.half(i),
                _ => i,
            };
            p.rect(part.x, part.y, part.w, part.h, 2.0, ink);
        }
        // What is carried goes along with the finger.
        let (mark, name) = known(v);
        let w = p.text_width(LABEL, name) + 44.0;
        let c = Rect::new(at.0 + S3, at.1 + S3, w, 32.0);
        kit::sheet(p, c);
        kit::icon(p, (c.x + 17.0, c.y + 16.0), 7.5, mark, SUGAR);
        p.text(c.x + 32.0, c.y + 20.0, Style { colour: TEXT, ..LABEL }, name);
    }

    /// The marks shown while view `v` is dragged at `at`, each with what it means: five in the middle of the docked
    /// view under the finger, and one at each side of the room.
    fn marks(&self, v: u8, at: (f32, f32)) -> Vec<(Rect, Drop)> {
        let w = &self.windows;
        let square = |x: f32, y: f32| Rect::new(x - MARK * 0.5, y - MARK * 0.5, MARK, MARK);
        let mut out = Vec::new();
        let lone = w.stand.docked == Node::View(v);
        let docked = w.areas.iter().find(|a| w.stand.docked.has(a.0) && a.1.hit(at.0, at.1)).filter(|a| a.0 != v);
        if let Some(&(a, r)) = docked {
            let (x, y, d) = (r.x + r.w * 0.5, r.y + r.h * 0.5, MARK + S1);
            let to = [(x - d, y), (x + d, y), (x, y - d), (x, y + d)];
            out.extend(to.into_iter().zip(SIDES).map(|(c, side)| (square(c.0, c.1), Drop::Side(Some(a), side))));
            out.push((square(x, y), Drop::Trade(a)));
        }
        if !lone {
            let (r, d) = (w.room, MARK * 0.5 + S2);
            let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
            let to = [(r.x + d, y), (r.x + r.w - d, y), (x, r.y + d), (x, r.y + r.h - d)];
            let free = |m: &Rect| !out.iter().any(|(o, _): &(Rect, Drop)| overlap(*o, *m));
            let rim: Vec<_> = to
                .into_iter()
                .zip(SIDES)
                .map(|(c, side)| (square(c.0, c.1), Drop::Side(None, side)))
                .filter(|(m, _)| free(m))
                .collect();
            out.extend(rim);
        }
        out
    }

    fn drop_at(&self, v: u8, at: (f32, f32)) -> Drop {
        self.marks(v, at).into_iter().find(|(m, _)| m.hit(at.0, at.1)).map_or(Drop::Loose, |m| m.1)
    }

    /// Takes view `v` from where it stands. The last docked one leaves another section in its place.
    fn take_out(&mut self, v: u8) {
        let w = &mut self.windows;
        w.stand.lifted.retain(|l| l.view != v);
        w.whole = None;
        if w.stand.docked.has(v) {
            let rest = std::mem::replace(&mut w.stand.docked, Node::View(v)).without(v);
            w.stand.docked = rest.unwrap_or_else(|| {
                let next =
                    [SONG, RACK, PIANO].into_iter().find(|&n| n != v && !w.stand.lifted.iter().any(|l| l.view == n));
                Node::View(next.unwrap_or(MIXER))
            });
        }
    }

    fn land_view(&mut self, v: u8, drop: Drop, at: (f32, f32)) {
        let room = self.windows.room;
        match drop {
            Drop::Trade(a) => {
                // They change places, docked or over the rest; one not shown takes the other's.
                self.windows.whole = None;
                let s = &mut self.windows.stand;
                s.docked.turn(v, u8::MAX);
                s.docked.turn(a, v);
                s.docked.turn(u8::MAX, a);
                for l in &mut s.lifted {
                    l.view = if l.view == v {
                        a
                    } else if l.view == a {
                        v
                    } else {
                        l.view
                    };
                }
            }
            Drop::Side(to, side) => {
                self.take_out(v);
                let s = &mut self.windows.stand;
                s.docked = std::mem::replace(&mut s.docked, Node::View(v)).dock(v, to, side);
            }
            Drop::Loose if !self.windows.stand.lifted.iter().any(|l| l.view == v) => {
                let (w, h) = (room.w * LIFTED.0, room.h * LIFTED.1);
                self.lift_out(v, Rect::new(at.0 - room.x - w * 0.5, at.1 - room.y - 16.0, w, h), false);
            }
            Drop::Loose => {}
        }
        (self.section, self.windows.last) = (v, v);
        self.bars.was = Some(v);
    }

    fn lift_out(&mut self, v: u8, at: Rect, out: bool) {
        self.take_out(v);
        self.windows.stand.lifted.push(Lifted { view: v, at, out });
    }

    /// Shows view `v` beside what there is: at the foot of the view worked in, or at its side where that is wide.
    fn show_beside(&mut self, v: u8) {
        let w = &mut self.windows;
        let at = [w.last, w.main].into_iter().find(|&x| w.stand.docked.has(x));
        let r = w.areas.iter().find(|a| Some(a.0) == at).map_or(w.room, |a| a.1);
        let side = if v == CHANGES || v == BROWSE || r.w > r.h * 2.6 { Side::Right } else { Side::Foot };
        let to = if v == CHANGES || v == BROWSE { None } else { at };
        w.stand.docked = std::mem::replace(&mut w.stand.docked, Node::View(v)).dock(v, to, side);
        (w.last, w.whole) = (v, None);
        (self.section, self.bars.was) = (v, Some(v));
    }

    pub(super) fn win_press(&mut self, s: &mut State, t: Wn) {
        let none = Rect::new(0.0, 0.0, 0.0, 0.0);
        let (tap, room) = (self.tap, self.windows.room);
        match t {
            Wn::Bar(v) => {
                self.section = v;
                let l = self.windows.stand.lifted.iter().find(|l| l.view == v && !l.out).map_or(none, |l| l.at);
                self.win().held = Some(Held { what: t, from: l, share: 0.0, at: tap, moved: false });
            }
            Wn::Seam(n) => {
                let share = self.windows.stand.docked.share(&mut usize::from(n)).map_or(0.5, |s| *s);
                let from = self.windows.gaps.get(usize::from(n)).map_or(room, |g| g.1);
                self.win().held = Some(Held { what: t, from, share, at: tap, moved: false });
            }
            Wn::Edge => {
                let from = self.bars.areas[3];
                self.win().held = Some(Held { what: t, from, share: 0.0, at: tap, moved: false });
            }
            Wn::Corner(v) => {
                let from = self.windows.stand.lifted.iter().find(|l| l.view == v).map_or(none, |l| l.at);
                self.win().held = Some(Held { what: t, from, share: 0.0, at: tap, moved: false });
            }
            Wn::Whole(v) => {
                self.section = v;
                self.fill_room(v);
            }
            Wn::Lift(v) => {
                let docked = self.windows.stand.docked.has(v);
                if docked {
                    let (w, h) = (room.w * LIFTED.0, room.h * LIFTED.1);
                    self.lift_out(v, Rect::new((room.w - w) * 0.6, (room.h - h) * 0.6, w, h), false);
                } else {
                    self.take_out(v);
                    self.show_beside(v);
                }
                self.section = v;
            }
            Wn::Out(v) => {
                let there = self.windows.stand.lifted.iter().any(|l| l.view == v && l.out);
                self.take_out(v);
                if there {
                    self.show_beside(v);
                } else {
                    let size = Rect::new(0.0, 0.0, (room.w * 0.6).max(720.0), (room.h * 0.7).max(480.0));
                    self.windows.stand.lifted.push(Lifted { view: v, at: size, out: true });
                    let mut first = RACK;
                    self.windows.stand.docked.views(&mut |v| first = v);
                    self.section = first;
                }
            }
            Wn::Shut(v) => self.shut_view(v),
            Wn::Turn(from, to) => {
                self.win().turning = None;
                if from != to {
                    self.land_view(to, Drop::Trade(from), tap);
                }
            }
            Wn::Menu => {
                let open = self.windows.menu.is_some();
                self.win().menu = (!open).then(crate::clock::now);
            }
            Wn::Away => (self.windows.menu, self.windows.turning) = (None, None),
            Wn::Ready(n) => self.stand_as(ready(usize::from(n))),
            Wn::Mine(n) => {
                let mine = self.mine().nth(usize::from(n)).and_then(|d| Stand::from_json(&d.1));
                if let Some(stand) = mine {
                    self.stand_as(stand);
                }
            }
            Wn::Keep => {
                self.meet_choices();
                if self.mine().count() >= MINE {
                    return say(s, format!("{MINE} layouts are kept already: let one go first"));
                }
                let n = (1..).find(|n| self.shelf.choices.desk(&format!("Layout {n}")).is_none()).unwrap_or(1);
                self.shelf.choices.keep_desk(&format!("Layout {n}"), self.windows.stand.to_json());
                self.shelf.choices.save();
                // Its name can be typed over at once.
                let last = self.mine().position(|d| d.0 == format!("Layout {n}")).unwrap_or(0);
                self.rename(s, Named::Layout(last));
            }
            Wn::Name(n) => self.rename(s, Named::Layout(usize::from(n))),
            Wn::Forget(n) => {
                if let Some(i) = self.met(usize::from(n)) {
                    self.shelf.choices.desks.remove(i);
                    self.shelf.choices.save();
                }
            }
            Wn::Show(v) => {
                if self.windows.stand.has(v) {
                    self.shut_view(v);
                } else {
                    self.show_beside(v);
                }
            }
            Wn::Column(n) => {
                self.windows.stand.column = n;
                if self.windows.stand.has(BROWSE) {
                    self.shut_view(BROWSE);
                }
            }
        }
        if !matches!(t, Wn::Bar(_) | Wn::Seam(_) | Wn::Corner(_) | Wn::Edge) {
            self.keep_windows();
        }
    }

    /// Takes in what another copy of the app chose, before a name is picked.
    fn meet_choices(&mut self) {
        let names = |c: &Self| c.mine().map(|d| d.0.clone()).collect::<Vec<_>>();
        let (was, every) = (names(self), self.shelf.choices.every);
        self.shelf.choices.meet();
        self.windows.stirred = names(self) != was;
        // Edits made while it was off are written too.
        self.dirty |= self.shelf.choices.every != every && self.shelf.unsaved;
    }

    /// Where the player's layout `n` as drawn is among all once the other copies' are taken in: it may go by a number now,
    /// its name given to another there.
    fn met(&mut self, n: usize) -> Option<usize> {
        let was = self.mine().nth(n)?.clone();
        let had: Vec<String> = self.mine().map(|d| d.0.clone()).collect();
        self.meet_choices();
        let desks = &self.shelf.choices.desks;
        let number = |d: &str| d.strip_prefix(&was.0)?.strip_prefix(' ')?.parse::<u32>().ok();
        let numbered = |d: &(String, Value)| d.1 == was.1 && number(&d.0).is_some() && !had.contains(&d.0);
        let taken = desks.iter().any(|d| d.0 == was.0);
        let renamed = || desks.iter().position(numbered).filter(|_| taken);
        desks.iter().position(|d| *d == was).or_else(renamed)
    }

    /// Layout `n` of the player's is called `name` from now on, numbered when another is already.
    pub(super) fn layout_renamed(&mut self, n: usize, name: &str) {
        if self.mine().nth(n).is_none_or(|d| d.0 == name) {
            return;
        }
        let Some(at) = self.met(n) else { return };
        let desks = &mut self.shelf.choices.desks;
        let free = |x: &str| desks.iter().all(|d| d.0 != x);
        let name = std::iter::once(name.to_owned())
            .chain((2..).map(|k| format!("{name} {k}")))
            .find(|x| *x == desks[at].0 || free(x))
            .unwrap_or_default();
        desks[at].0 = name;
        self.shelf.choices.save();
    }

    /// The player's own layouts.
    pub(super) fn mine(&self) -> impl Iterator<Item = &(String, Value)> {
        self.shelf.choices.desks.iter().filter(|d| !d.0.is_empty())
    }

    fn stand_as(&mut self, stand: Stand) {
        let keep = (self.windows.stand.column, self.windows.stand.wide);
        self.windows.stand = stand;
        (self.windows.stand.column, self.windows.stand.wide) = keep;
        (self.windows.whole, self.windows.menu) = (None, None);
        if !self.windows.stand.has(self.section) {
            let mut first = None;
            self.windows.stand.docked.views(&mut |v| first = first.or(Some(v)));
            self.section = first.unwrap_or(RACK);
        }
        (self.windows.last, self.bars.was) = (self.section, Some(self.section));
    }

    pub(super) fn shut_view(&mut self, v: u8) {
        self.take_out(v);
        if self.section == v {
            let w = &self.windows;
            let mut first = RACK;
            w.stand.docked.views(&mut |x| first = x);
            self.section = w.stand.lifted.iter().rev().find(|l| !l.out).map_or(first, |l| l.view);
        }
        self.bars.was = Some(self.section);
    }

    fn fill_room(&mut self, v: u8) {
        let w = &mut self.windows;
        w.whole = if w.whole == Some(v) { None } else { Some(v) };
    }

    #[cfg(test)]
    pub(super) fn stand_for_test(&mut self, layout: usize, section: u8) {
        self.stand_as(ready(layout));
        self.section = section;
        self.settle(true);
    }

    /// F10: one view alone, and the layout there was again.
    pub(super) fn one_or_more(&mut self) {
        let now = self.section;
        if self.split_now() {
            let one = Stand { docked: Node::View(now), lifted: Vec::new(), ..self.windows.stand.clone() };
            self.windows.before = Some(std::mem::replace(&mut self.windows.stand, one));
        } else {
            let was = self.windows.before.take().filter(|b| b.has(now));
            let other = if now == SONG { PIANO } else { SONG };
            let two = Node::two(false, 0.5, Node::View(now), Node::View(other));
            let new = Stand { docked: two, ..self.windows.stand.clone() };
            self.windows.stand = was.unwrap_or(new);
        }
        self.windows.whole = None;
        self.keep_windows();
    }

    /// The next view on the screen, or the one before it, takes the keys.
    pub(super) fn next_view(&mut self, back: bool) -> bool {
        let mut all = Vec::new();
        self.windows.stand.docked.views(&mut |v| all.push(v));
        all.extend(self.windows.stand.lifted.iter().map(|l| l.view));
        all.sort_unstable();
        let Some(i) = all.iter().position(|&v| v == self.section).filter(|_| all.len() > 1) else { return false };
        self.section = all[(i + if back { all.len() - 1 } else { 1 }) % all.len()];
        self.bars.was = Some(self.section);
        true
    }

    /// The view worked in is shut, when it is not the only one.
    pub(super) fn shut_this(&mut self) -> bool {
        let more = self.split_now();
        if more {
            self.shut_view(self.section);
            self.keep_windows();
        }
        more
    }

    pub(super) fn fill_this(&mut self) {
        if self.split_now() {
            self.fill_room(self.section);
        }
    }

    pub(super) fn win_drag(&mut self, t: Wn, (x, y): (f32, f32)) {
        let (dx, dy) = (x - self.tap.0, y - self.tap.1);
        let room = self.windows.room;
        let Some(held) = &mut self.windows.held else { return };
        held.at = (x, y);
        held.moved |= dx.hypot(dy) > DRAGGED;
        if !held.moved {
            return;
        }
        let Held { from, share, .. } = *held;
        self.windows.turning = None;
        let across = |g: &(Rect, Rect, bool)| g.2;
        match t {
            Wn::Bar(v) => {
                if let Some(l) = self.windows.stand.lifted.iter_mut().find(|l| l.view == v && !l.out) {
                    (l.at.x, l.at.y) = (from.x + dx, from.y + dy);
                }
            }
            Wn::Seam(n) => {
                let across = self.windows.gaps.get(usize::from(n)).is_some_and(across);
                let by = if across { dx / from.w.max(1.0) } else { dy / from.h.max(1.0) };
                if let Some(s) = self.windows.stand.docked.share(&mut usize::from(n)) {
                    *s = (share + by).clamp(0.02, 0.98);
                }
            }
            Wn::Edge => {
                let by = if self.windows.stand.column == 1 { -dx } else { dx };
                self.windows.stand.wide = (from.w + by).clamp(COLUMN.0, COLUMN.1.min(room.w + from.w - LEAST.0));
            }
            Wn::Corner(v) => {
                if let Some(l) = self.windows.stand.lifted.iter_mut().find(|l| l.view == v) {
                    (l.at.w, l.at.h) = ((from.w + dx).max(LEAST.0), (from.h + dy).max(LEAST.1));
                }
            }
            _ => {}
        }
    }

    pub(super) fn win_release(&mut self, t: Wn, at: (f32, f32)) {
        let Some(held) = self.windows.held.take() else { return };
        if let Wn::Bar(v) = t {
            if held.moved {
                self.land_view(v, self.drop_at(v, at), at);
            } else if self.windows.tapped.is_some_and(|(w, when)| w == v && crate::clock::elapsed(when) < TWICE) {
                (self.windows.tapped, self.windows.turning) = (None, None);
                self.fill_room(v);
            } else {
                self.windows.tapped = Some((v, crate::clock::now()));
                self.windows.turning = if self.windows.turning == Some(v) { None } else { Some(v) };
            }
        }
        self.keep_windows();
    }

    /// The width of the browser's column in a window `w` wide.
    fn column_width(&self, w: f32) -> f32 {
        match self.windows.stand.wide {
            0.0 => (w * 0.17).clamp(240.0, 300.0),
            n => n.clamp(COLUMN.0, COLUMN.1.min(w * 0.4)),
        }
    }

    /// The browser's column at its side of `r`, with its edge to drag; what is left beside it.
    pub(super) fn browser_column(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> Rect {
        self.windows.edge = None;
        if !self.has_column() {
            return r;
        }
        let w = self.column_width(r.w);
        let right = self.windows.stand.column == 1;
        let c = Rect::new(if right { r.x + r.w - w } else { r.x }, r.y, w, r.h);
        p.rect(c.x, c.y, c.w, c.h, 0.0, kit::INK2);
        let edge = if right { c.x } else { c.x + w - 1.0 };
        p.rect(edge, c.y, 1.0, c.h, 0.0, kit::INK0);
        self.browser(p, s, c);
        let t = Target::Create(Cr::Win(Wn::Edge));
        let k = kit::lift(s, t);
        if k > 0.0 {
            p.rect(edge - 1.0, c.y, 3.0, c.h, 0.0, look::mix(kit::INK0, SUGAR, k));
        }
        let over = if right { EDGE.0 - EDGE.1 } else { EDGE.1 };
        self.windows.edge = Some(Rect::new(edge - over, c.y, EDGE.0, c.h));
        Rect::new(if right { r.x } else { r.x + w }, r.y, r.w - w, r.h)
    }

    /// The views a bar tapped could show instead, under it.
    fn turn_list(&mut self, p: &mut Painter, s: &mut State, bar: f32) {
        let Some(v) = self.windows.turning else { return };
        let Some(&(_, r)) = self.windows.areas.iter().find(|a| a.0 == v) else {
            self.windows.turning = None;
            return;
        };
        let room = self.windows.room;
        hit(s, room, Target::Create(Cr::Win(Wn::Away)));
        // The bar's name is still there for a second tap.
        hit(s, Rect::new(r.x, r.y, r.w.min(140.0), bar), Target::Create(Cr::Win(Wn::Bar(v))));
        p.layer();
        let rows = [RACK, PIANO, SONG, MIXER, SOUND, BROWSE, CHANGES];
        let own = own() && !self.windows.stand.lifted.iter().any(|l| l.view == v && l.out);
        let (w, step) = (208.0, 40.0);
        let h = (rows.len() + usize::from(own)) as f32 * step + 2.0 * S1;
        let x = r.x.min(room.x + room.w - w - S1).max(room.x);
        let c = Rect::new(x + S1, (r.y + bar).min(room.y + room.h - h).max(room.y), w, h);
        kit::sheet(p, c);
        hit(s, c, Target::Create(Cr::Shield));
        let mut row = |p: &mut Painter, n: usize, (mark, name): (Icon, &str), under: &str, on: bool, t: Wn| {
            let b = Rect::new(c.x + S1, c.y + S1 + n as f32 * step, w - 2.0 * S1, step);
            let t = Target::Create(Cr::Win(t));
            kit::row(p, s, Rect::new(b.x, b.y + 1.0, b.w, b.h - 2.0), on, t);
            kit::icon(p, (b.x + 20.0, b.y + step * 0.5), 7.5, mark, if on { SUGAR } else { kit::TEXT2 });
            p.text_in(b.x + 38.0, b.y + step * 0.5 + 4.5, w - 100.0, kit::BODY, name);
            let u = p.text_width(SMALL, under);
            p.text(b.x + b.w - u - S2, b.y + step * 0.5 + 4.0, Style { colour: kit::TEXT3, ..SMALL }, under);
            hit(s, b, t);
        };
        for (n, x) in rows.into_iter().enumerate() {
            let shown = x != v && self.windows.stand.has(x);
            row(p, n, known(x), if shown { "Trade places" } else { "" }, x == v, Wn::Turn(v, x));
        }
        if own {
            row(p, rows.len(), (Icon::Window, "Its own window"), "", false, Wn::Out(v));
        }
    }

    /// The list of layouts, dropped from its button in the transport.
    pub(super) fn layouts(&self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(since) = self.windows.menu else { return };
        let t = |w: Wn| Target::Create(Cr::Win(w));
        hit(s, r, t(Wn::Away));
        p.layer();
        let mark = p.mark();
        let mine: Vec<&(String, Value)> = self.mine().take(MINE).collect();
        let (w, tile) = (452.0_f32.min(r.w - S4), (136.0, 92.0));
        let rows = (READY.len() + mine.len() + 1).div_ceil(3);
        let h = 44.0 + rows as f32 * (tile.1 + S2) + 76.0;
        let from = s.rect_of(t(Wn::Menu)).unwrap_or(r);
        let x = (from.x + from.w * 0.5 - w * 0.5).clamp(r.x + S2, r.x + r.w - w - S2);
        let c = Rect::new(x, r.y + kit::BAR + S1, w, h);
        kit::sheet(p, c);
        hit(s, c, Target::Create(Cr::Shield));
        p.text(c.x + S4, c.y + 28.0, kit::TITLE, "Windows");
        p.text(c.x + 104.0, c.y + 28.0, SMALL, "Drag a view by its bar to put it anywhere");
        let place = |n: usize| {
            let (a, b) = ((n % 3) as f32, (n / 3) as f32);
            Rect::new(c.x + S4 + a * (tile.0 + S1 + 2.0), c.y + 44.0 + b * (tile.1 + S2), tile.0, tile.1)
        };
        for (n, name) in READY.iter().enumerate() {
            let stand = ready(n);
            let on = stand.docked == self.windows.stand.docked && self.windows.stand.lifted.is_empty();
            layout_tile(p, s, place(n), &stand, (name, 0.0), on, t(Wn::Ready(n as u8)));
        }
        for (n, (name, v)) in mine.iter().enumerate() {
            let Some(stand) = Stand::from_json(v) else { continue };
            let b = place(READY.len() + n);
            let called = self.named(Named::Layout(n), name);
            layout_tile(p, s, b, &stand, (&called, 56.0), stand == self.windows.stand, t(Wn::Mine(n as u8)));
            let gone = Rect::new(b.x + b.w - 28.0, b.y + b.h - 28.0, 28.0, 28.0);
            let pen = Rect::new(gone.x - 28.0, gone.y, 28.0, 28.0);
            kit::small_mark(p, s, pen, Icon::Pencil, Look::Quiet, t(Wn::Name(n as u8)));
            kit::small_mark(p, s, gone, Icon::Close, Look::Quiet, t(Wn::Forget(n as u8)));
        }
        if mine.len() < MINE {
            let keep = place(READY.len() + mine.len());
            kit::small_tool(p, s, keep, (Some(Icon::Plus), "Keep this one"), Look::Quiet, t(Wn::Keep));
        }
        let y = c.y + 44.0 + rows as f32 * (tile.1 + S2);
        p.rect(c.x + 1.0, y, c.w - 2.0, 1.0, 0.0, kit::LINE_SOFT);
        let column = self.has_column().then_some(self.windows.stand.column);
        let side = Rect::new(c.x + S4, y + S2, c.w - 2.0 * S4, h);
        let items = [("Left", 0u8), ("Right", 1), ("Away", 2)];
        let column = |n: u8| column == Some(n) || (n == 2 && column.is_none() && !self.windows.stand.has(BROWSE));
        kit::choices(p, s, (side, r), "Browser", 40.0, items.map(|(l, n)| (l, column(n), t(Wn::Column(n)))));
        let also = Rect::new(c.x + c.w * 0.5 + S4, y + S2, c.w * 0.5 - 2.0 * S4, h);
        let changes = self.windows.stand.has(CHANGES);
        kit::choices(p, s, (also, r), "Beside the others", 40.0, [("Changes", changes, t(Wn::Show(CHANGES)))]);
        let k = kit::ease(since, kit::OPEN);
        p.fade_since(mark, (0.0, (1.0 - k) * -S4), k);
    }

    /// The changes so far as a view: each a row to go to, the undone ones faint.
    pub(super) fn changes_view(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        self.lay_files();
        let t = |c: Cr| Target::Create(c);
        let y = r.y + 6.0;
        let undo = Rect::new(r.x + S2, y, 84.0, 36.0);
        kit::small_tool(p, s, undo, (Some(Icon::Undo), "Undo"), Look::Quiet, t(Cr::Undo));
        let redo = Rect::new(undo.x + undo.w + 2.0, y, 84.0, 36.0);
        kit::small_tool(p, s, redo, (Some(Icon::Redo), "Redo"), Look::Quiet, t(Cr::Redo));
        self.undo_page(p, s, Rect::new(r.x + S2, r.y + TOUCH + S1, r.w - 2.0 * S2, r.h - TOUCH - S1));
    }

    /// Whether the windows move by themselves: the list of layouts easing in.
    pub(super) fn windows_move(&self) -> bool {
        self.windows.menu.is_some_and(|t| crate::clock::elapsed(t) < kit::OPEN)
    }

    /// Whether something of the windows lies over the views, shut by Escape.
    pub(super) fn windows_shut(&mut self) -> bool {
        let w = &mut self.windows;
        let open = w.menu.is_some() || w.turning.is_some() || w.held.is_some();
        (w.menu, w.turning, w.held) = (None, None, None);
        open
    }

    /// The tab of a view with a window of its own brings that to the front.
    pub(super) fn bring_up(&mut self, v: u8) {
        if self.windows.stand.lifted.iter().any(|l| l.view == v && l.out) {
            self.windows.front = (v, self.windows.front.1 + 1);
        }
    }

    /// Whether the open knob menu belongs to a window of its own.
    pub(super) fn menu_afar(&self) -> bool {
        self.fx.menu.is_some_and(|m| m.1.x > FAR * 0.5)
    }

    fn paint_own(&mut self, p: &mut Painter, s: &mut State, v: u8, (w, h): (f32, f32)) {
        if let Some(l) = self.windows.stand.lifted.iter_mut().find(|l| l.view == v) {
            (l.at.w, l.at.h) = (w, h);
        }
        let from = from(v);
        s.hits.retain(|h| h.rect.x < from - FAR * 0.5 || h.rect.x >= from + FAR * 0.5);
        self.windows.areas.retain(|a| a.0 != v);
        p.rect(from, 0.0, w, h, 0.0, kit::INK1);
        let r = Rect::new(from, 0.0, w, h);
        self.windows.areas.push((v, r));
        let now = self.section;
        self.section = v;
        self.view(p, s, r);
        self.section = now;
        if self.fx.menu.is_some_and(|m| r.hit(m.1.x, m.1.y)) {
            self.draw_knob_menu(p, s, r);
        }
    }
}

/// Where view `v` is laid out while it has a window of its own.
pub(crate) fn from(v: u8) -> f32 {
    FAR * f32::from(v + 1)
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// A layout as a little picture of itself over its name.
/// A layout to pick: its picture, and its name with `marks` of room after it for what is done to it.
fn layout_tile(
    p: &mut Painter,
    s: &mut State,
    r: Rect,
    stand: &Stand,
    (name, marks): (&str, f32),
    on: bool,
    t: Target,
) {
    let look = if on { Look::On(SUGAR) } else { Look::Quiet };
    let (d, ink) = kit::face(p, s, r, look, t);
    let pic = Rect::new(d.x + S2, d.y + S2, d.w - 2.0 * S2, d.h - 34.0);
    p.rect(pic.x, pic.y, pic.w, pic.h, 3.0, kit::INK0);
    picture(p, &stand.docked, pic, if on { SUGAR } else { kit::TEXT3 });
    for l in stand.lifted.iter().filter(|l| !l.out) {
        let (x, y) = (pic.x + pic.w * 0.35, pic.y + pic.h * 0.3);
        p.outlined(x, y, pic.w * 0.5, pic.h * 0.55, 2.0, kit::INK3, 1.0, ink);
        kit::icon(p, (x + pic.w * 0.25, y + pic.h * 0.27), 6.0, known(l.view).0, ink);
    }
    let st = Style { colour: ink, ..kit::CAPTION };
    if marks > 0.0 {
        p.text_in(d.x + S2, d.y + d.h - 10.0, d.w - S2 - marks, st, name);
    } else {
        kit::centred(p, Rect::new(d.x, d.y + d.h - 22.0, d.w, 16.0), st, name);
    }
    hit(s, r, t);
}

fn picture(p: &mut Painter, n: &Node, r: Rect, ink: u32) {
    match n {
        Node::View(v) => {
            p.rect(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0, 2.0, kit::INK3);
            let u = (r.h.min(r.w) * 0.24).clamp(4.0, 8.0);
            kit::icon(p, (r.x + r.w * 0.5, r.y + r.h * 0.5), u, known(*v).0, ink);
        }
        Node::Two { across, share, of } => {
            let (a, b) = match across {
                true => {
                    (Rect::new(r.x, r.y, r.w * share, r.h), Rect::new(r.x + r.w * share, r.y, r.w * (1.0 - share), r.h))
                }
                false => {
                    (Rect::new(r.x, r.y, r.w, r.h * share), Rect::new(r.x, r.y + r.h * share, r.w, r.h * (1.0 - share)))
                }
            };
            picture(p, &of[0], a, ink);
            picture(p, &of[1], b, ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{paint_at, tap};
    use super::*;

    const DESK: (f32, f32) = (1920.0, 1080.0);

    fn desk() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, DESK.0, DESK.1);
        s
    }

    fn press(s: &mut State, t: Wn) {
        tap(s, Cr::Win(t));
        paint_at(s, DESK.0, DESK.1);
    }

    fn area(s: &State, v: u8) -> Rect {
        s.create.windows.areas.iter().find(|a| a.0 == v).unwrap_or_else(|| panic!("{v} shows")).1
    }

    fn shown(s: &State) -> Vec<u8> {
        let mut v: Vec<u8> = s.create.windows.areas.iter().map(|a| a.0).collect();
        v.sort_unstable();
        v
    }

    /// Drags view `v` by its bar to `to` and lets it go.
    fn carry(s: &mut State, v: u8, to: (f32, f32)) {
        let t = Cr::Win(Wn::Bar(v));
        let r = s.rect_of(Target::Create(t)).expect("its bar shows");
        s.create_press(t, (r.x + 60.0, r.y + 10.0));
        s.create_drag(t, to.0, to.1);
        paint_at(s, DESK.0, DESK.1);
        s.create_drag(t, to.0, to.1);
        s.create_release(t, to);
        paint_at(s, DESK.0, DESK.1);
    }

    #[test]
    fn views_trade_places_and_go_away_without_one_being_lost() {
        let mut s = desk();
        s.create.stand_as(ready(2));
        paint_at(&mut s, DESK.0, DESK.1);
        s.with_create(|c, s| c.win_press(s, Wn::Lift(MIXER)));
        s.create.windows.whole = Some(RACK);
        s.with_create(|c, s| c.win_press(s, Wn::Turn(MIXER, RACK)));
        assert_eq!(s.create.windows.whole, None, "both are to be seen");
        paint_at(&mut s, DESK.0, DESK.1);
        let stand = &s.create.windows.stand;
        assert_eq!((&stand.docked, stand.lifted.len(), stand.lifted[0].view), (&Node::View(MIXER), 1, RACK));
        // The browser as a view is put away for good.
        s.create.stand_as(ready(1));
        s.with_create(|c, s| c.win_press(s, Wn::Turn(PIANO, BROWSE)));
        paint_at(&mut s, DESK.0, DESK.1);
        s.with_create(|c, s| c.win_press(s, Wn::Column(2)));
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(shown(&s), [SONG]);
        // Another tab does not take the place of a view in a window of its own.
        open(&mut s, MIXER);
        s.create.section = MIXER;
        paint_at(&mut s, DESK.0, DESK.1);
        tap(&mut s, Cr::Section(PIANO));
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!((shown(&s), wanted(&s).next().map(|w| w.0)), (vec![PIANO], Some(MIXER)));
    }

    #[test]
    fn a_bar_tapped_twice_fills_the_room() {
        let mut s = desk();
        s.create.stand_as(ready(1));
        paint_at(&mut s, DESK.0, DESK.1);
        let bar = s.rect_of(Target::Create(Cr::Win(Wn::Bar(PIANO)))).unwrap();
        let at = (bar.x + 40.0, bar.y + 10.0);
        for _ in 0..2 {
            let t = s.hits.iter().rev().find(|h| h.rect.hit(at.0, at.1)).unwrap().target;
            let Target::Create(t) = t else { panic!("{t:?}") };
            s.create_press(t, at);
            s.create_release(t, at);
            paint_at(&mut s, DESK.0, DESK.1);
        }
        assert_eq!((s.create.windows.whole, s.create.windows.turning), (Some(PIANO), None));
    }

    #[test]
    fn layouts_show_their_views_apart_and_a_press_takes_the_keys() {
        for (n, want) in [(0, 1), (1, 2), (2, 2), (3, 3), (4, 3), (5, 5)] {
            let mut s = desk();
            press(&mut s, Wn::Menu);
            press(&mut s, Wn::Ready(n));
            let all = s.create.windows.areas.clone();
            assert_eq!(all.len(), want, "{}", READY[usize::from(n)]);
            for (i, a) in all.iter().enumerate() {
                assert!(a.1.w >= LEAST.0 && a.1.h >= LEAST.1, "{a:?}");
                assert!(all[i + 1..].iter().all(|b| !overlap(a.1, b.1)), "{all:?}");
                s.create.work_at((a.1.x + 9.0, a.1.y + a.1.h - 9.0));
                assert_eq!(s.create.section, a.0);
            }
        }
    }

    #[test]
    fn a_view_docks_where_it_is_dropped_and_trades_and_floats() {
        let mut s = desk();
        press(&mut s, Wn::Menu);
        press(&mut s, Wn::Ready(1));
        // Onto the mark left of the middle of the song.
        let r = area(&s, SONG);
        carry(&mut s, PIANO, (r.x + r.w * 0.5 - MARK - S1, r.y + r.h * 0.5));
        let (a, b) = (area(&s, PIANO), area(&s, SONG));
        assert!(a.x + a.w <= b.x && a.h == b.h, "side by side: {a:?} {b:?}");
        // The middle mark trades them.
        carry(&mut s, PIANO, (b.x + b.w * 0.5, b.y + b.h * 0.5));
        assert!(area(&s, SONG).x < area(&s, PIANO).x);
        // Let go anywhere else it floats over the other, which takes all the room; no further than the room goes.
        carry(&mut s, PIANO, (9000.0, 700.0));
        let (up, under) = (area(&s, PIANO), area(&s, SONG));
        assert_eq!(under.w, s.create.windows.room.w);
        assert!(up.x + up.w <= DESK.0 && up.y + up.h <= DESK.1 && overlap(up, under));
        s.create.work_at((up.x + 40.0, up.y + 90.0));
        assert_eq!(s.create.section, PIANO, "the window is over what lies under it");
        // The corner sizes it, no smaller than can be worked in.
        let t = Cr::Win(Wn::Corner(PIANO));
        s.create_press(t, (up.x, up.y));
        s.create_drag(t, -9000.0, -9000.0);
        s.create_release(t, (-9000.0, -9000.0));
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(area(&s, PIANO).w, LEAST.0);
        press(&mut s, Wn::Lift(PIANO));
        assert!(!overlap(area(&s, PIANO), area(&s, SONG)), "docked again");
        press(&mut s, Wn::Shut(PIANO));
        assert_eq!((shown(&s), s.create.section), (vec![SONG], SONG));
    }

    #[test]
    fn gaps_share_the_room_and_leave_every_view_enough() {
        let mut s = desk();
        s.create.stand_as(ready(3));
        paint_at(&mut s, DESK.0, DESK.1);
        for (n, to) in [(0u8, (0.0, -9000.0)), (1, (9000.0, 0.0))] {
            let t = Cr::Win(Wn::Seam(n));
            let r = s.rect_of(Target::Create(t)).expect("a gap to hold");
            let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
            s.create_press(t, at);
            s.create_drag(t, at.0 + to.0, at.1 + to.1);
            s.create_release(t, (at.0 + to.0, at.1 + to.1));
            paint_at(&mut s, DESK.0, DESK.1);
        }
        assert_eq!((area(&s, SONG).h, area(&s, MIXER).w), (LEAST.1, LEAST.0));
    }

    #[test]
    fn sections_open_where_they_stand_or_in_place_of_the_last() {
        let mut s = desk();
        s.create.stand_as(ready(2));
        paint_at(&mut s, DESK.0, DESK.1);
        s.create.section = MIXER;
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(shown(&s), [RACK, MIXER]);
        s.create.section = PIANO;
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!((shown(&s), s.create.section), (vec![RACK, PIANO], PIANO), "in place of the mixer");
        // One fills the room and lets the others back.
        press(&mut s, Wn::Whole(PIANO));
        assert_eq!(shown(&s), [PIANO]);
        press(&mut s, Wn::Whole(PIANO));
        assert_eq!(shown(&s), [RACK, PIANO]);
        s.create.one_or_more();
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(shown(&s), [PIANO]);
        s.create.one_or_more();
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(shown(&s), [RACK, PIANO], "and back as it was");
        assert!(s.create.next_view(false));
        assert_eq!(s.create.section, RACK);
    }

    #[test]
    fn the_browser_goes_right_away_or_among_the_views() {
        let mut s = desk();
        let left = s.create.bars.areas[3];
        assert!(left.x < 1.0);
        press(&mut s, Wn::Menu);
        press(&mut s, Wn::Column(1));
        assert!(s.create.bars.areas[3].x > DESK.0 * 0.5);
        press(&mut s, Wn::Column(2));
        assert_eq!((s.create.bars.areas[3].w, s.create.windows.room.w), (0.0, DESK.0));
        press(&mut s, Wn::Away);
        s.create.show_beside(BROWSE);
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!((shown(&s), s.create.section), (vec![RACK, BROWSE], BROWSE));
        s.create.windows.stand.column = 0;
        s.create.shut_view(BROWSE);
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.create.bars.areas[3].w > 0.0 && shown(&s) == [RACK], "back in its column");
        let t = Cr::Win(Wn::Edge);
        s.create_press(t, (300.0, 500.0));
        s.create_drag(t, 380.0, 500.0);
        s.create_release(t, (380.0, 500.0));
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.create.bars.areas[3].w > left.w);
    }

    #[test]
    fn the_changes_beside_the_song_go_to_any_of_them() {
        let mut s = desk();
        for bpm in [90.0, 91.0, 92.0] {
            s.create.edit();
            s.create.project.bpm = bpm;
        }
        s.create.show_beside(CHANGES);
        paint_at(&mut s, DESK.0, DESK.1);
        let t = Cr::File(super::super::files::Fl::Row(super::super::files::List::Steps, 1));
        tap(&mut s, t);
        assert_eq!(s.create.project.bpm, 90.0);
    }

    #[test]
    fn how_the_views_stand_is_kept_and_odd_layouts_are_read_as_far_as_they_go() {
        let mut a = ready(5);
        a.lifted.push(Lifted { view: CHANGES, at: Rect::new(5.0, 6.0, 400.0, 300.0), out: true });
        (a.column, a.wide) = (1, 333.0);
        assert_eq!(Stand::from_json(&a.to_json()), Some(a));
        let odd = json!({"docked": [true, 7.0, 99, [false, 0.5, 0, 0]], "lifted": [[0, 1, 1, 1, 1], [3, "x"]]});
        assert_eq!(Stand::from_json(&odd), Some(Stand::one(RACK)));
        assert_eq!(Stand::from_json(&json!({"docked": 42})), None);
        let (mut s, dir) = super::super::files::tests::state("windows");
        paint_at(&mut s, DESK.0, DESK.1);
        press(&mut s, Wn::Menu);
        press(&mut s, Wn::Ready(3));
        press(&mut s, Wn::Menu);
        press(&mut s, Wn::Keep);
        assert!(s.typing(), "its name is typed at once");
        s.type_text("Mixing");
        s.key(crate::state::Key::Enter, crate::state::Mods::default());
        let names = |s: &State| s.create.mine().map(|d| d.0.clone()).collect::<Vec<_>>();
        assert_eq!(names(&s), ["Mixing"]);
        paint_at(&mut s, DESK.0, DESK.1);
        press(&mut s, Wn::Keep);
        s.with_create(|c, _| c.typed_end(false));
        assert_eq!(names(&s), ["Mixing", "Layout 1"], "left alone it has a number");
        paint_at(&mut s, DESK.0, DESK.1);
        press(&mut s, Wn::Name(1));
        s.type_text("Mixing");
        s.with_create(|c, _| c.typed_end(true));
        assert_eq!(names(&s), ["Mixing", "Mixing 2"], "no two alike");
        paint_at(&mut s, DESK.0, DESK.1);
        press(&mut s, Wn::Forget(1));
        press(&mut s, Wn::Ready(0));
        let mut next = desk();
        assert_eq!(shown(&next), [RACK]);
        press(&mut next, Wn::Menu);
        press(&mut next, Wn::Mine(0));
        assert_eq!(shown(&next), [RACK, SONG, MIXER]);
        assert_eq!(shown(&desk()), [RACK, SONG, MIXER], "as they were left");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn layouts_another_copy_changed_are_not_taken_for_those_drawn() {
        let (mut s, dir) = super::super::files::tests::state("meeting");
        paint_at(&mut s, DESK.0, DESK.1);
        let file = dir.join("create-shell.json");
        let other = |f: &dyn Fn(&mut Value)| {
            let mut v = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
            f(&mut v);
            std::fs::write(&file, v.to_string()).unwrap();
        };
        let names = |s: &State| s.create.mine().map(|d| d.0.clone()).collect::<Vec<_>>();
        press(&mut s, Wn::Menu);
        for _ in 0..3 {
            press(&mut s, Wn::Keep);
            s.with_create(|c, _| c.typed_end(false));
            paint_at(&mut s, DESK.0, DESK.1);
        }
        other(&|v| v["desks"].as_array_mut().unwrap().retain(|d| d[0] != "Layout 1"));
        press(&mut s, Wn::Name(2));
        s.type_text("Late");
        press(&mut s, Wn::Forget(1));
        assert_eq!(names(&s), ["Layout 2", "Late"], "the list moved under the finger, so none is let go");
        press(&mut s, Wn::Forget(0));
        assert_eq!(names(&s), ["Late"]);
        // Another made there under the name of one still drawn here is not let go in its place.
        let called = |v: &mut Value, to: Value| {
            v["desks"].as_array_mut().unwrap().iter_mut().find(|d| d[0] == "Late").unwrap()[1] = to
        };
        let ours = s.create.shelf.choices.desk("Late").unwrap().clone();
        let theirs = ready(4).to_json();
        assert_ne!(ours, theirs);
        other(&|v| called(v, theirs.clone()));
        press(&mut s, Wn::Forget(0));
        assert_eq!(s.create.shelf.choices.desk("Late"), Some(&theirs));
        // Nor is it renamed for ours, which has a number since both took one name.
        other(&|v| {
            called(v, ours.clone());
            v["desks"].as_array_mut().unwrap().push(json!(["Late 2", theirs]));
        });
        press(&mut s, Wn::Name(0));
        s.type_text("Own");
        s.with_create(|c, _| c.typed_end(true));
        let desk = |n: &str| s.create.shelf.choices.desk(n).cloned();
        assert_eq!((desk("Late"), desk("Own"), desk("Late 2")), (Some(ours), Some(theirs), None));
        paint_at(&mut s, DESK.0, DESK.1);
        press(&mut s, Wn::Forget(1));
        assert_eq!(names(&s), ["Late"]);
        // Nor is one of ours that only looks the same, once the other let the one touched go.
        let same = s.create.shelf.choices.desk("Late").unwrap().clone();
        s.create.shelf.choices.keep_desk("Late 2", same);
        s.create.shelf.choices.save();
        paint_at(&mut s, DESK.0, DESK.1);
        other(&|v| v["desks"].as_array_mut().unwrap().retain(|d| d[0] != "Late"));
        press(&mut s, Wn::Forget(0));
        assert_eq!(names(&s), ["Late 2"]);
        press(&mut s, Wn::Name(0));
        s.type_text("Late");
        s.with_create(|c, _| c.typed_end(true));
        assert_eq!(names(&s), ["Late"]);
        paint_at(&mut s, DESK.0, DESK.1);
        // The other fills the list and turns the autosave on.
        s.create.shelf.choices.every = 0;
        s.create.shelf.choices.save();
        other(&|v| {
            v["every"] = json!(30);
            let one = v["desks"].as_array().unwrap().iter().find(|d| d[0] == "Late").unwrap()[1].clone();
            v["desks"].as_array_mut().unwrap().extend((1..MINE).map(|n| json!([format!("Theirs {n}"), one])));
        });
        (s.create.shelf.unsaved, s.create.dirty) = (true, false);
        tap(&mut s, Cr::Win(Wn::Keep));
        assert_eq!((names(&s).len(), s.typing()), (MINE, false), "no more than can be shown");
        assert!(s.create.shelf.choices.every == 30 && s.create.dirty, "edits made while it was off are written");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_layout_reads_back_from_its_file_to_the_last_digit() {
        let mut odd = 0;
        for room in 200..2000 {
            for part in [room / 2 - 2, room / 3, room / 7] {
                let share = part as f32 / (room - 4) as f32;
                let mut a = Stand::one(RACK);
                a.docked = Node::two(true, share, Node::View(RACK), Node::View(MIXER));
                a.lifted.push(Lifted {
                    view: SONG,
                    at: Rect::new(share * 900.0, 1.0 / share, 400.1, 300.7),
                    out: false,
                });
                let v = a.to_json();
                let back: Value = serde_json::from_str(&v.to_string()).unwrap();
                assert_eq!(back, v);
                assert_eq!(Stand::from_json(&back), Some(a));
                let wide = json!(f64::from(share));
                odd += usize::from(serde_json::from_str::<Value>(&wide.to_string()).unwrap() != wide);
            }
        }
        assert!(odd > 0, "told in full they would not");
    }

    #[test]
    fn a_view_in_its_own_window_is_touched_there() {
        let mut s = desk();
        s.create.stand_as(ready(2));
        paint_at(&mut s, DESK.0, DESK.1);
        press(&mut s, Wn::Out(MIXER));
        assert_eq!(shown(&s), [RACK]);
        let own: Vec<_> = wanted(&s).collect();
        assert_eq!((own.len(), own[0].0, own[0].3), (1, MIXER, 0));
        tap(&mut s, Cr::Section(MIXER));
        assert_eq!(wanted(&s).next().map(|w| w.3), Some(1), "its tab brings it to the front");
        open(&mut s, PIANO);
        tap(&mut s, Cr::Section(PIANO));
        let fronts: Vec<_> = wanted(&s).map(|w| (w.0, w.3)).collect();
        assert_eq!(fronts, [(MIXER, 0), (PIANO, 2)], "and another's brings that alone");
        closed(&mut s, PIANO);
        s.with_create(|c, s| c.win_press(s, Wn::Shut(PIANO)));
        let mut p = paint_at(&mut s, DESK.0, DESK.1);
        for _ in 0..2 {
            paint(&mut p, &mut s, MIXER, (900.0, 600.0));
        }
        let r = s.rect_of(Target::Create(Cr::StripMute(1))).expect("the mixer is drawn there");
        assert!(r.x >= from(MIXER) && r.x + r.w <= from(MIXER) + 900.0);
        let twice = s.hits.iter().filter(|h| h.target == Target::Create(Cr::StripMute(1))).count();
        assert_eq!(twice, 1, "drawn again, what was there goes");
        s.create.work_at((r.x + 4.0, r.y + 4.0));
        assert_eq!(s.create.section, MIXER, "keys go to it");
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(shown(&s), [RACK], "and the main window goes on showing its own");
        closed(&mut s, MIXER);
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(shown(&s), [RACK, MIXER], "shut, it is docked again");
    }

    #[test]
    fn a_phone_and_a_small_window_keep_one_view() {
        let mut s = desk();
        s.create.stand_as(ready(5));
        for (w, h) in [(890.0, 411.0), (412.0, 915.0), (1010.0, 420.0)] {
            paint_at(&mut s, w, h);
            assert_eq!(s.create.windows.areas.len(), 1, "{w}x{h}");
        }
    }

    /// Layouts, the list of them, a window and a view being carried, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn window_shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = desk();
        s.create.project = crate::create::template(2);
        let shot = |s: &mut State, name: &str| {
            s.create.bars.was = None;
            super::super::tests::shot(s, (1920, 1080, 1.0), &format!("{dir}/windows-{name}.ppm"));
        };
        for n in 1..6 {
            s.create.stand_as(ready(n));
            shot(&mut s, &format!("{n}"));
        }
        s.create.stand_as(ready(3));
        s.create.show_beside(CHANGES);
        s.create.edit();
        s.create.project.bpm = 99.0;
        let kept = ["Mixing", "Writing the melody", "Layout 1"].map(|n| (n.to_owned(), ready(n.len() % 5).to_json()));
        s.create.shelf.choices.desks.extend(kept);
        s.create.windows.menu = Some(crate::clock::now() - kit::OPEN);
        shot(&mut s, "menu");
        s.create.windows.menu = None;
        s.create.lift_out(MIXER, Rect::new(500.0, 200.0, 900.0, 560.0), false);
        s.create.windows.turning = Some(SONG);
        shot(&mut s, "lifted");
        s.create.windows.turning = None;
        let r = area(&s, SONG);
        let at = (r.x + r.w * 0.5 + MARK + S1, r.y + r.h * 0.5);
        let none = Rect::new(0.0, 0.0, 0.0, 0.0);
        s.create.windows.held = Some(Held { what: Wn::Bar(RACK), from: none, share: 0.0, at, moved: true });
        shot(&mut s, "carried");
    }
}
