//! How the piano roll is drawn: its tools and lists, the keyboard, rows and lines, the notes and ghosts, the lane
//! of levels, the overview, and a tool's knobs.

use std::fmt::Write as _;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::kit::{self, Look, S1, S2, S3, TOUCH};
use super::pianoroll::{
    COLOUR_LANE, FOLDS, Hold, LANE_NAMES, LANE_ORDER, LANES, MODES, Menu, Mode, NOTES_SNAP, Pr, Roll, SNAPS, drum,
    keys_of, level, rest, unit,
};
use super::pianoroll_chords::{self as chords, CHORDS, VOICINGS};
use super::pianoroll_lanes as lanes;
use super::pianoroll_slides as slides;
use super::pianoroll_step::{self as steps, St};
use super::pianoroll_tools::{self as tools, CHOOSE, HUES, MORE, QUICK, Quick, Tool};
use super::pianoroll_touch::ZOOMS;
use super::{Cr, Create, Named, WIDE};
use crate::create::{NAMES, NOTE_COLOURS, Note, Pattern, Project, SCALES, STEP, Sound, ideas, in_scale, look};
use crate::state::{State, Target};
use crate::sugar::{fade, hit};

mod backdrop;
mod marks;
mod names;

/// The keyboard's width, the ruler's height, the overview's, and the seam's between notes and lane.
const KEYS: f32 = TOUCH + 4.0;
const RULER: f32 = 24.0;
const OVER: f32 = 22.0;
const SEAM: f32 = 10.0;
/// An open tool's panel beside the notes, and a knob's height in it.
const PANEL: f32 = 300.0;
const SLIDER: f32 = TOUCH;
/// A column of knobs where there are more than two, and what the widest panel leaves of the notes.
const COLUMN: f32 = 142.0;
const NOTES: f32 = 300.0;
/// With more notes than this in view they are drawn plain, without shadows and names.
const MANY: usize = 600;
const TINY: Style = Style::new(9.0, Weight::Bold, look::HEAD);

/// Takes an open tool's panel of `n` knobs out of `body`, and says in how many columns they stand: beside the
/// notes, as wide as the columns its height asks for but leaving the notes their share, or under them on an
/// upright phone.
fn panel(body: &mut Rect, n: usize) -> (Rect, usize) {
    let head = TOUCH + S1 * 2.0;
    let cols = |h: f32, least: usize| n.div_ceil((((h - head) / SLIDER) as usize).max(1)).max(least);
    if body.w >= 640.0 {
        let cols = cols(body.h, 1);
        let w = PANEL.max(cols as f32 * COLUMN + S2).min(body.w - NOTES);
        body.w -= w;
        (Rect::new(body.x + body.w, body.y, w, body.h), cols)
    } else {
        let h = (head + n.div_ceil(2) as f32 * SLIDER + S1).min(body.h * 0.6);
        body.h -= h;
        (Rect::new(body.x, body.y + body.h, body.w, h), cols(h, 2))
    }
}

/// A button of a list: its label, whether it is lit, and what it does.
type Entry = (String, bool, Pr);

/// A note's colour: its own, else the channel's.
pub(super) fn hue(n: &Note, tint: u32) -> u32 {
    match usize::from(n.colour) {
        0 => tint,
        c => rgb(NOTE_COLOURS[c % NOTE_COLOURS.len()]),
    }
}

fn t(pr: Pr) -> Target {
    Target::Create(Cr::Roll(pr))
}

impl Create {
    pub(super) fn piano_roll(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let top = self.roll_bar(p, s, r);
        let mut body = Rect::new(r.x, r.y + top, r.w, r.h - top);
        if self.roll.steps.on {
            let h = steps::height(body.w);
            steps::bar(p, s, &self.roll.steps, Rect::new(body.x, body.y, body.w, h));
            (body.y, body.h) = (body.y + h, body.h - h);
        }
        // An open tool stands beside the notes, or under them on an upright phone, so they are seen to change.
        // A tool whose settings can be kept has a button for them where its first knob would be.
        let cells = |tool: Tool| tool.knobs().len() + usize::from(tool.keeps());
        let panel = self.roll.open.as_ref().map(|o| (o.tool, panel(&mut body, cells(o.tool))));
        self.roll_body(p, s, body);
        self.roll.sliders.clear();
        if let Some((tool, (at, cols))) = panel {
            self.roll_panel(p, s, tool, at, cols);
        }
        if let Some(menu) = self.roll.menu {
            self.roll_menu(p, s, menu, r, top);
        }
    }

    /// The tool row: the modes, the lists that open and what is done with the chosen notes.
    fn roll_bar(&mut self, p: &mut Painter, s: &mut State, r: Rect) -> f32 {
        let roll = &self.roll;
        let mut key = String::new();
        self.roll_key_name(&mut key);
        let ch = self.project.channels[self.channel].name.as_str();
        let some = !roll.sel.is_empty();
        let muted = some && roll.sel.iter().all(|&i| self.project.patterns[self.pattern].notes[self.channel][i].mute);
        let mode = MODES.iter().position(|m| m.1 == roll.mode).unwrap_or(0);
        let chord = if roll.chord == 0 { "Chords" } else { CHORDS[roll.chord].0 };
        let wide = self.bars.strip.is_none() && r.w >= WIDE * 0.7;
        let mut row: Vec<(&str, bool, Cr)> = Vec::with_capacity(20);
        let c = Cr::Roll;
        if wide {
            row.push((ch, false, c(Pr::Menu(Menu::Channel))));
            row.extend(MODES.iter().enumerate().map(|(k, m)| (m.0, k == mode, c(Pr::Mode(m.1)))));
        } else {
            row.push((MODES[mode].0, true, c(Pr::Modes(roll.mode))));
        }
        let edits =
            [("Del", false, c(Pr::Delete)), ("Dup", false, c(Pr::Dup)), ("Mute", muted, c(Pr::Quick(Quick::Mute)))];
        // On a phone what is done with chosen notes comes first, while there are some.
        if !wide && some {
            row.extend(edits);
        }
        row.extend([
            (SNAPS[roll.snap].0, false, c(Pr::Menu(Menu::Snap))),
            ("Ideas", false, c(Pr::Menu(Menu::Ideas))),
            ("Tools", false, c(Pr::Menu(Menu::Tools))),
            (chord, roll.chord > 0, c(Pr::Menu(Menu::Chord))),
            (key.as_str(), roll.lock, c(Pr::Menu(Menu::Key))),
            ("Phrases", false, c(Pr::Menu(Menu::Phrases))),
            ("View", false, c(Pr::Menu(Menu::View))),
            ("Slide", roll.carry, c(Pr::Quick(Quick::Carry))),
            ("Glide", roll.slide, c(Pr::Quick(Quick::Slide))),
            ("Step", roll.steps.on, c(Pr::Step(St::On))),
        ]);
        if wide {
            // Mute stands among the modes; to delete and duplicate are in the list, and on the keys.
            row.push(("Notes", false, c(Pr::Menu(Menu::Notes))));
        } else {
            row.push((ch, false, c(Pr::Menu(Menu::Channel))));
        }
        super::tool_row(&mut self.bars, p, s, r, &row).1
    }

    fn roll_body(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let said = self.roll_chord_name();
        let behind = self.roll_backdrop();
        let head = self.roll_head();
        let over = if r.h > 460.0 { OVER } else { 0.0 };
        let top = r.y + over + RULER;
        let room = r.y + r.h - top - SEAM;
        // Room for a palette a finger high over the colours, in each of two lanes when there are two.
        let need = |l: usize| if l == COLOUR_LANE { TOUCH * 1.75 } else { 56.0 };
        let least = match self.roll.second {
            Some(l) => need(l).max(need(self.roll.lane)) * 2.0 + S1,
            None => need(self.roll.lane),
        };
        let lane = if self.roll.lane_size < 0.05 { 0.0 } else { (room * self.roll.lane_size).max(least) };
        let g = Rect::new(r.x + KEYS, top, r.w - KEYS, (room - lane).max(TOUCH));
        let v = Rect::new(g.x, g.y + g.h + SEAM, g.w, lane);
        let (pat, ch) = (&self.project.patterns[self.pattern], self.channel);
        let open = &pat.notes[ch];
        let roll = &mut self.roll;
        (roll.area, roll.lane_r) = (Rect::new(r.x, top, r.w, room + SEAM), v);
        let sound = &self.project.channels[ch].sound;
        roll.settle(g, open, &self.project, sound, pat.ticks());
        self.bars.areas[1] = Rect::new(r.x, r.y, r.w, r.h);
        roll.chosen.clear();
        roll.chosen.resize(open.len(), false);
        for &i in &roll.sel {
            if let Some(c) = roll.chosen.get_mut(i) {
                *c = true;
            }
        }
        rows(p, roll, &self.project, sound, r.x, open);
        lines(p, roll, &self.project, pat);
        if let Some(peaks) = &behind {
            backdrop::backdrop(p, roll, peaks, self.project.bpm);
        }
        if roll.names {
            names::names(p, roll, &self.project, pat);
        }
        ghosts(p, roll, pat, ch, (self.project.channels[ch].step_key(), self.project.channels[ch].pitched()));
        steps::draw(p, roll);
        notes(p, roll, open, look::hue(ch));
        held(p, roll);
        self.cuts(p);
        let roll = &mut self.roll;
        let head = head.map(|at| roll.grid.x_of(at * STEP as f32)).filter(|x| *x >= g.x && *x < g.x + g.w);
        if let Some(x) = head {
            look::head(p, x, g.y - RULER, g.h + RULER);
        }
        let mark = roll.grid.x_of(roll.marker as f32);
        if mark >= g.x && mark < g.x + g.w {
            p.tri([(mark - 6.0, g.y - 13.0), (mark + 6.0, g.y - 13.0), (mark, g.y - 3.0)], 0.5, kit::SUGAR);
            p.rect(mark - 0.5, g.y, 1.0, g.h, 0.0, fade(kit::SUGAR, 0x60));
        }
        // The corner over the keys names the chord chosen, or playing.
        let corner = Rect::new(r.x, g.y - RULER, KEYS - 2.0, RULER);
        p.rect(corner.x, corner.y, corner.w, corner.h, 0.0, kit::INK2);
        if let Some(name) = said {
            kit::centred(p, corner, Style { colour: kit::SUGAR, ..TINY }, &name);
        }
        hit(s, Rect::new(g.x, g.y - RULER, g.w, RULER), t(Pr::Ruler));
        hit(s, Rect::new(r.x, g.y, KEYS - 2.0, g.h), t(Pr::Keys));
        hit(s, g, t(Pr::Grid));
        let typed = match &self.naming {
            Some((Named::RollMark(i), text)) => Some((*i, text.as_str())),
            _ => None,
        };
        marks::marks(p, s, roll, pat, typed);
        roll.other_r = Rect::new(0.0, 0.0, 0.0, 0.0);
        if lane > 0.0 {
            // Two lanes share the room where each has enough.
            let half = (v.h - S1) * 0.5;
            let second = roll.second.filter(|_| half >= TOUCH);
            let at = |under: bool| match second {
                Some(_) => Rect::new(v.x, if under { v.y + half + S1 } else { v.y }, v.w, half),
                None => v,
            };
            if second.is_some() {
                p.rect(corner.x, v.y + half, r.w, S1, 0.0, kit::INK2);
            }
            let shown = [Some((roll.lane, at(roll.low))), second.map(|l| (l, at(!roll.low)))];
            for (n, (l, v)) in shown.into_iter().flatten().enumerate() {
                let r = if l == COLOUR_LANE {
                    lanes::colours(p, s, roll, open, look::hue(ch), v)
                } else {
                    levels(p, roll, l, open, look::hue(ch), v);
                    v
                };
                hit(s, r, t(Pr::Lane));
                let b = Rect::new(corner.x + 1.0, v.y, KEYS - 4.0, v.h.min(TOUCH));
                if n == 0 {
                    roll.lane_r = r;
                    kit::button(p, s, b, LANES[l], Look::Plain, t(Pr::Menu(Menu::Lane)));
                } else {
                    roll.other_r = r;
                    kit::button(p, s, b, LANES[l], Look::Quiet, t(Pr::Other));
                }
            }
        }
        let seam = Rect::new(r.x, g.y + g.h, r.w, SEAM);
        p.rect(seam.x, seam.y, seam.w, seam.h, 0.0, kit::INK2);
        p.rect(seam.x + seam.w * 0.5 - 18.0, seam.y + 3.5, 36.0, 3.0, 1.5, kit::LINE);
        hit(s, Rect::new(seam.x + KEYS, seam.y - 5.0, seam.w - KEYS, SEAM + 10.0), t(Pr::Seam));
        self.roll.over = Rect::new(g.x, r.y, g.w, over);
        if over > 0.0 {
            let span = self.roll_span();
            overview(p, &self.roll, &self.project.patterns[self.pattern].notes[ch], look::hue(ch), span);
            hit(s, self.roll.over, t(Pr::Overview));
        }
    }

    /// The line a slice is drawn along and, on each note it crosses, where it will be cut.
    fn cuts(&self, p: &mut Painter) {
        let Some(Hold::Slice { from }) = self.roll.hold else { return };
        let (g, at) = (self.roll.grid, self.roll.at);
        let to = (g.tick_at(at.0), g.row_at(at.1));
        let (a, b) = self.slice_line(from, to);
        let on =
            |tick: f32, row: f32| (g.x_of(tick).clamp(g.r.x, g.r.x + g.r.w), g.y_of(row).clamp(g.r.y, g.r.y + g.r.h));
        p.line(on(a.0, from.1), on(b.0, to.1), 1.5, fade(kit::REC, 0xa0));
        let snap = self.snap_ticks();
        for n in self.roll_notes() {
            let Some(cut) = tools::cut_at(n, a, b, snap) else { continue };
            let x = g.x_of(cut as f32);
            if let Some(b) = place(&self.roll, n).filter(|b| x >= b.x && x <= b.x + b.w) {
                p.rect(x - 1.5, b.y - 1.0, 3.0, b.h + 2.0, 0.0, kit::INK0);
                p.rect(x - 0.5, b.y - 1.0, 1.0, b.h + 2.0, 0.0, kit::REC);
            }
        }
    }

    /// An open tool: its name, its knobs as sliders, and what to do with what it did.
    fn roll_panel(&mut self, p: &mut Painter, s: &mut State, tool: Tool, r: Rect, cols: usize) {
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK2);
        p.rect(r.x, r.y, 1.0, r.h, 0.0, kit::LINE);
        let knobs = tool.knobs();
        let y = r.y + S1;
        let bw = 64.0;
        p.text(r.x + S3, y + 28.0, Style { colour: kit::SUGAR, ..kit::TITLE }, tool.name());
        let mut x = r.x + r.w - S2 - bw;
        kit::button(p, s, Rect::new(x, y, bw, TOUCH), "Keep", Look::Main(kit::SUGAR), t(Pr::Done(true)));
        x -= TOUCH + S1;
        kit::icon_button(p, s, Rect::new(x, y, TOUCH, TOUCH), kit::Icon::Close, Look::Plain, t(Pr::Done(false)));
        x -= TOUCH + S1;
        if x > r.x + S3 + p.text_width(kit::TITLE, tool.name()) + S1 {
            kit::button(p, s, Rect::new(x, y, TOUCH, TOUCH), "Reset", Look::Quiet, t(Pr::Reset));
        }
        let w = (r.w - S2 * 2.0 - (cols - 1) as f32 * S2) / cols as f32;
        let cell = |k: usize| {
            Rect::new(r.x + S2 + (k % cols) as f32 * (w + S2), y + TOUCH + S1 + (k / cols) as f32 * SLIDER, w, SLIDER)
        };
        let first = usize::from(tool.keeps());
        if tool.keeps() {
            let b = cell(0);
            let lit = if self.roll.menu == Some(Menu::Presets) { Look::On(kit::SUGAR) } else { Look::Plain };
            kit::button(p, s, Rect::new(b.x, b.y + 3.0, b.w, b.h - 6.0), "Presets", lit, t(Pr::Menu(Menu::Presets)));
            hit(s, b, t(Pr::Menu(Menu::Presets)));
        }
        for (k, knob) in knobs.iter().enumerate() {
            let mut at = cell(k + first);
            // In a window too small for both, the knob keeps the cell.
            if tool.idea_knob() == Some(k) && at.w >= TOUCH * 2.0 + S1 {
                at.w -= TOUCH + S1;
                let b = Rect::new(at.x + at.w + S1, at.y, TOUCH, TOUCH);
                kit::icon_button(p, s, b, kit::Icon::Dice, Look::Plain, t(Pr::Another));
            }
            let v = self.roll.knobs[tool as usize][k];
            let place = |v: i32| (v - knob.lo) as f32 / (knob.hi - knob.lo).max(1) as f32;
            let bar = Rect::new(at.x, at.y + 3.0, at.w, at.h - 6.0);
            p.outlined(bar.x, bar.y, bar.w, bar.h, kit::R2, kit::INK0, 1.0, kit::LINE_SOFT);
            // Filled from nothing: from the middle for a knob that turns both ways.
            let (a, b) = (place(knob.lo.max(0)), place(v));
            let (a, b) = if knob.lo < 0 { (a.min(b), a.max(b)) } else { (0.0, b) };
            let inner = bar.w - 4.0;
            p.rect(
                bar.x + 2.0 + a * inner,
                bar.y + 2.0,
                ((b - a) * inner).max(3.0),
                bar.h - 4.0,
                kit::R1,
                fade(kit::SUGAR, 0x48),
            );
            p.rect(bar.x + 1.0 + place(v) * (inner - 1.0), bar.y + 2.0, 3.0, bar.h - 4.0, 1.5, kit::SUGAR);
            knob.write(v, &mut self.roll.text);
            let vw = p.text_width(kit::BODY, &self.roll.text);
            let base = bar.y + bar.h * 0.5 + 4.0;
            p.text_in(bar.x + S2, base, bar.w - vw - S3 * 2.0, kit::LABEL, knob.name);
            p.text(bar.x + bar.w - S2 - vw, base, kit::BODY, &self.roll.text);
            self.roll.sliders.push(at);
            hit(s, at, t(Pr::Knob(k as u8)));
        }
    }

    /// The open list under the tool row, over a ground that shuts it.
    fn roll_menu(&mut self, p: &mut Painter, s: &mut State, menu: Menu, r: Rect, top: f32) {
        let mut parts = self.menu_parts(menu);
        // Where there is a keyboard, each button has its keys beside its name.
        let keys = r.w >= WIDE * 0.7 && self.bars.areas[1].h > 460.0;
        if keys {
            for (label, _, pr) in parts.iter_mut().flat_map(|p| &mut p.1) {
                if let Some(k) = keys_of(*pr) {
                    let _ = write!(label, "   {k}");
                }
            }
        }
        let w = (r.w - S2 * 2.0).min(if keys {
            720.0
        } else if matches!(menu, Menu::Chord | Menu::Tools | Menu::Mode) {
            620.0
        } else {
            480.0
        });
        let x = (self.roll.menu_x - TOUCH).min(r.x + r.w - S2 - w).max(r.x + S2);
        let at = Rect::new(x, r.y + top + S1, w, r.h - top - S2);
        p.layer();
        // Laid out once to know its height, then drawn as far as it is scrolled.
        let mut laid = Vec::new();
        let mut y = S1;
        for (title, items) in &parts {
            let title_y = y;
            if !title.is_empty() {
                y += 20.0;
            }
            let chips = super::lay(p, Rect::new(at.x, y, w, r.h), items.iter().map(|i| i.0.as_str()));
            y = chips.last().map_or(y, |b| b.y + b.h + S1);
            laid.push((title_y, chips));
        }
        let h = (y + S1).min(at.h);
        self.roll.list_y = self.roll.list_y.min((y + S1 - h).max(0.0));
        let by = at.y - self.roll.list_y;
        hit(s, r, t(Pr::Away));
        kit::sheet(p, Rect::new(at.x, at.y, w, h));
        hit(s, Rect::new(at.x, at.y, w, h), t(Pr::List));
        let shown = |y: f32, h2: f32| y >= at.y - 1.0 && y + h2 <= at.y + h + 1.0;
        for ((title, items), (ty, chips)) in parts.iter().zip(laid) {
            if shown(by + ty, 20.0) {
                p.text(at.x + S3, by + ty + 15.0, kit::CAPTION, title);
            }
            for ((label, on, pr), b) in items.iter().zip(chips) {
                let b = Rect::new(b.x, b.y + by, b.w, b.h);
                if shown(b.y, b.h) {
                    let look = match *pr {
                        // The one new notes take is solid.
                        Pr::Colour(n) if n > 0 => {
                            let tint = rgb(NOTE_COLOURS[usize::from(n)]);
                            if *on { Look::Main(tint) } else { Look::On(tint) }
                        }
                        _ if *on => Look::On(kit::SUGAR),
                        _ => Look::Plain,
                    };
                    let mark = super::mark_of(Cr::Roll(*pr)).map(|m| m.0);
                    kit::tool(p, s, b, (mark, label), look, t(*pr));
                }
            }
        }
        if y + S1 > h {
            // How far down the list is.
            let (len, from) = (h * h / (y + S1), self.roll.list_y / (y + S1) * h);
            p.rect(at.x + w - 5.0, at.y + from + 2.0, 3.0, len - 4.0, 1.5, kit::LINE);
        }
    }

    /// What each list holds: headed groups of buttons, those lit that are on.
    fn menu_parts(&self, menu: Menu) -> Vec<(&'static str, Vec<Entry>)> {
        let roll = &self.roll;
        let names = |of: &[&str], on: usize, pr: fn(u8) -> Pr| -> Vec<Entry> {
            of.iter().enumerate().map(|(k, l)| ((*l).to_owned(), k == on, pr(k as u8))).collect()
        };
        let one = |l: &str, on: bool, pr: Pr| (l.to_owned(), on, pr);
        let lanes = || -> Vec<Entry> {
            let each = LANE_ORDER.iter().map(|&l| (LANE_NAMES[usize::from(l)], usize::from(l)));
            each.map(|(name, l)| one(name, l == roll.lane, Pr::LaneKind(l as u8))).collect()
        };
        const COLOUR: &str = "Colour, and MIDI channel";
        let colours = || {
            let mark = |k: usize| if k == 0 { HUES[0].to_owned() } else { k.to_string() };
            let mut all: Vec<Entry> = (0..NOTE_COLOURS.len())
                .map(|k| (mark(k), usize::from(roll.last.colour) == k, Pr::Colour(k as u8)))
                .collect();
            all.push(one("Choose all of it", false, Pr::SameColour));
            all
        };
        match menu {
            Menu::Mode | Menu::Notes => {
                let modes = MODES.iter().map(|m| one(m.0, m.1 == roll.mode, Pr::Mode(m.1))).collect();
                let chosen = vec![
                    one("All", false, Pr::All),
                    one("Invert", false, Pr::Invert),
                    one("Copy", false, Pr::Copy),
                    one("Cut", false, Pr::Cut),
                    one("Paste", false, Pr::Paste),
                    one("Duplicate", false, Pr::Dup),
                    one("Delete", false, Pr::Delete),
                    one("Properties", false, Pr::Tool(Tool::Props)),
                    one("Ends stretch all", roll.stretch, Pr::Stretch),
                ];
                let among = CHOOSE.iter().map(|m| one(m.0, false, Pr::Quick(Quick::More(m.1)))).collect();
                // Every other channel, to send the chosen notes to.
                let others = self.project.channels.iter().enumerate().filter(|(k, _)| *k != self.channel);
                let mut send = vec![one("Leave a copy", roll.copying, Pr::Copying)];
                send.extend(others.map(|(k, c)| (c.name.clone(), false, Pr::SendTo(k))));
                let mut parts = vec![
                    ("Chosen notes", chosen),
                    ("Of them, choose", among),
                    ("Send them to", send),
                    (COLOUR, colours()),
                ];
                if menu == Menu::Mode {
                    parts.insert(0, ("A touch", modes));
                }
                parts
            }
            Menu::Channel => {
                let chs = self.project.channels.iter().enumerate();
                vec![("Channel", chs.map(|(k, c)| (c.name.clone(), k == self.channel, Pr::Channel(k))).collect())]
            }
            Menu::Snap => {
                let some = |on: &dyn Fn(usize, &str) -> bool| -> Vec<Entry> {
                    let all = SNAPS.iter().enumerate().filter(|(k, s)| on(*k, s.0));
                    all.map(|(k, s)| one(s.0, k == roll.snap, Pr::Snap(k as u8))).collect()
                };
                let loose = |k: usize| k == 0 || k >= NOTES_SNAP;
                vec![
                    ("Notes land on", some(&|k, l| !loose(k) && !l.ends_with(['T', 'D']))),
                    ("Triplets", some(&|k, l| !loose(k) && l.ends_with('T'))),
                    ("Dotted", some(&|k, l| !loose(k) && l.ends_with('D'))),
                    ("As the zoom has it, the notes around, or nowhere", some(&|k, _| loose(k))),
                ]
            }
            Menu::Key => {
                let scales: Vec<&str> = SCALES.iter().map(|s| s.0).collect();
                let on = [
                    one("Lock to scale", roll.lock, Pr::Lock),
                    one("Fit notes", false, Pr::Quick(Quick::ToScale)),
                    one("Find the key", false, Pr::FindKey),
                    one("Notes move with the key", roll.rekey, Pr::Rekey),
                ];
                vec![
                    ("Notes", on.to_vec()),
                    ("Key", names(&NAMES, self.project.root.into(), Pr::Root)),
                    ("Scale", names(&scales, self.project.scale, Pr::Scale)),
                ]
            }
            Menu::Chord => {
                let shapes: Vec<&str> = CHORDS.iter().map(|c| c.0).collect();
                let (own, borrowed) = chords::offered(self.project.root, self.project.scale);
                let n = own.len();
                let offer = |from: usize, of: Vec<chords::Offered>| -> Vec<Entry> {
                    let each = of.into_iter().enumerate();
                    each.map(|(k, c)| (format!("{}  {}", c.numeral, c.name), false, Pr::Offer((from + k) as u8)))
                        .collect()
                };
                let progs: Vec<&str> = ideas::PROGRESSIONS.iter().map(|p| p.0).collect();
                vec![
                    ("Put a chord of the key at the marker", offer(0, own)),
                    ("Borrowed from its other mode", offer(n, borrowed)),
                    ("Progressions", names(&progs, usize::MAX, Pr::Progression)),
                    ("A touch stamps", names(&shapes, roll.chord, Pr::Chord)),
                    ("Set out", names(&VOICINGS, roll.voicing, Pr::Voicing)),
                ]
            }
            Menu::Tools => {
                let more = MORE.iter().map(|m| (m.0, Quick::More(m.1)));
                let on = |q| q == Quick::Carry && roll.carry || q == Quick::Slide && roll.slide;
                let quicks = QUICK.iter().copied().chain(more).map(|q| one(q.0, on(q.1), Pr::Quick(q.1))).collect();
                let tools = Tool::ALL.iter().filter(|t| !t.suggests());
                let tools = tools.map(|&l| one(l.name(), false, Pr::Tool(l))).collect();
                let feels: Vec<&str> = ideas::FEELS.iter().map(|f| f.0).collect();
                let catch = vec![
                    one("Catch last phrase", !self.capture.is_empty(), Pr::Catch),
                    one("Notes from steps", false, Pr::Steps),
                    one("Notes from a sound", roll.listening(), Pr::Listen),
                ];
                vec![
                    ("With knobs", tools),
                    ("At once", quicks),
                    ("Feel", names(&feels, usize::MAX, Pr::Feel)),
                    ("Make notes", catch),
                    (
                        "Time",
                        vec![
                            one("Insert space", false, Pr::Space(true)),
                            one("Delete space", false, Pr::Space(false)),
                            one("Name this place", false, Pr::MarkHere),
                        ],
                    ),
                ]
            }
            Menu::Ideas => {
                let tools = Tool::ALL.iter().filter(|t| t.suggests());
                let next = self.roll_next_names().into_iter().zip(0u8..);
                vec![
                    (
                        "Suggest, to fit what the song plays",
                        tools.map(|&t| one(t.name(), false, Pr::Tool(t))).collect(),
                    ),
                    ("Goes well next, at the marker", next.map(|(name, k)| (name, false, Pr::Next(k))).collect()),
                    ("The whole pattern", vec![one("Chords, bass and melody", false, Pr::WholeTune)]),
                ]
            }
            Menu::Phrases => {
                let kept = roll.phrases.iter().enumerate();
                let kept: Vec<Entry> = kept.map(|(k, p)| one(&p.0, roll.forget, Pr::Phrase(k as u16))).collect();
                let title = match (kept.is_empty(), roll.forget) {
                    (true, _) => "None kept yet",
                    (_, true) => "A tap takes it away for good",
                    _ => "A tap puts it in at the marker",
                };
                let mut acts =
                    vec![one("Keep these notes", false, Pr::Keep), one("Keep as a MIDI file", false, Pr::KeepMidi)];
                if !kept.is_empty() {
                    acts.push(one("Forget", roll.forget, Pr::Forget));
                }
                vec![("Phrases", acts), (title, kept)]
            }
            Menu::Presets => {
                let Some(tool) = roll.open.as_ref().map(|o| o.tool) else { return Vec::new() };
                let made = tool.presets().iter().enumerate();
                let made: Vec<Entry> = made.map(|(k, p)| one(p.0, false, Pr::Preset(k as u8))).collect();
                let n = made.len();
                // As many as a button can name.
                let mine = roll.presets.iter().enumerate().take(256usize.saturating_sub(n));
                let mut mine: Vec<Entry> =
                    mine.map(|(k, p)| one(&p.0, roll.forget, Pr::Preset((n + k) as u8))).collect();
                mine.push(one("Keep these knobs", false, Pr::KeepKnobs));
                if !roll.presets.is_empty() {
                    mine.push(one("Forget", roll.forget, Pr::Forget));
                }
                let yours = if roll.forget { "A tap takes it away for good" } else { "Yours" };
                let mut parts = vec![(yours, mine)];
                if n > 0 {
                    parts.insert(0, ("Ready made", made));
                }
                parts
            }
            Menu::View => vec![
                ("Rows", names(&FOLDS, roll.fold, Pr::Fold)),
                ("Zoom", names(&ZOOMS, usize::MAX, Pr::Zoom)),
                (
                    "Show",
                    vec![
                        one("Fit", false, Pr::Fit),
                        one("Ghost notes", roll.ghosts, Pr::Ghosts),
                        one("Chord names", roll.names, Pr::Names),
                        one("A sound behind", roll.backdrop, Pr::Backdrop),
                        one("Follow", roll.follow, Pr::Follow),
                        one("Lane size", roll.lane_size > 0.0, Pr::LaneSize),
                    ],
                ),
                (
                    "Play",
                    vec![
                        one("From marker", false, Pr::FromMarker),
                        one("Loop the chosen", roll.part.is_some(), Pr::LoopSpan),
                        one("Hear notes", roll.aloud, Pr::Aloud),
                        one("Type notes", roll.typing, Pr::Typing),
                        one("Step input", roll.steps.on, Pr::Step(St::On)),
                        one("Record replaces", self.midi.recording.replace, Pr::Replace),
                    ],
                ),
            ],
            Menu::Lane if roll.lane == COLOUR_LANE => vec![
                ("Lane", lanes()),
                ("A drag along the lane gives notes", colours()),
                (
                    "Draw",
                    vec![one("Two lanes", roll.second.is_some(), Pr::Second), one("Lane size", false, Pr::LaneSize)],
                ),
            ],
            Menu::Lane => vec![
                ("Lane", lanes()),
                (
                    "Draw",
                    vec![
                        one("Straight lines", roll.line, Pr::Line),
                        one("Move together", roll.together, Pr::Together),
                        one("Two lanes", roll.second.is_some(), Pr::Second),
                        one("Lane size", false, Pr::LaneSize),
                        one("Levels", false, Pr::Tool(Tool::Levels)),
                        one("LFO", false, Pr::Tool(Tool::Lfo)),
                        one("Random", false, Pr::Tool(Tool::Random)),
                    ],
                ),
            ],
        }
    }
}

/// The rows, lit where they are in the scale, and the keys beside them, lit for the notes chosen or heard.
fn rows(p: &mut Painter, roll: &Roll, project: &Project, sound: &Sound, x: f32, open: &[Note]) {
    let g = roll.grid;
    let (r, root, scale) = (g.r, project.root % 12, project.scale);
    p.rect(r.x, r.y, r.w, r.h, 0.0, look::GROUND);
    let mut lit = roll.ringing();
    for (n, _) in open.iter().zip(&roll.chosen).filter(|(_, c)| **c) {
        lit |= 1u128 << (n.pitch & 127);
    }
    let first = g.y0.floor().max(0.0) as usize;
    for (k, &key) in roll.rows.keys.iter().enumerate().skip(first) {
        let y = g.y_of(k as f32);
        if y >= r.y + r.h {
            break;
        }
        let (top, h) = (y.max(r.y), (y + g.row).min(r.y + r.h) - y.max(r.y));
        if h <= 0.0 {
            continue;
        }
        look::key(p, x, top, KEYS - 2.0, h, key, lit >> key & 1 == 1);
        // A kit's keys are its drums; folded, neighbours are not a semitone apart and every key has its name.
        if let Some(name) = drum(sound, key).filter(|_| h > 9.0) {
            p.rect(x, top, KEYS - 2.0, h - 1.0, 0.0, kit::INK3);
            p.text_in(x + 3.0, top + h * 0.5 + 3.5, KEYS - 6.0, TINY, name);
        } else if roll.fold > 0 && key % 12 != 0 && h > 9.0 {
            let ink = if look::black(key) { kit::TEXT2 } else { kit::INK1 };
            p.text(x + 4.0, top + h * 0.5 + 3.5, Style { colour: ink, ..TINY }, NAMES[usize::from(key % 12)]);
        }
        let ground = if in_scale(key, root, scale) { look::ROW_IN } else { look::ROW_OUT };
        p.rect(r.x, top, r.w, (h - 1.0).max(0.5), 0.0, ground);
        if key % 12 == root && h > 2.0 {
            p.rect(r.x, top + h - 1.0, r.w, 1.0, 0.0, fade(kit::SUGAR, 0x30));
        }
    }
    p.rect(r.x - 2.0, r.y, 2.0, r.h, 0.0, kit::INK0);
}

/// The bar, beat and snap lines, the ruler, and the part past the pattern's end shaded.
fn lines(p: &mut Painter, roll: &mut Roll, project: &Project, pat: &Pattern) {
    let g = roll.grid;
    let r = g.r;
    p.rect(r.x, r.y - RULER, r.w, RULER, 0.0, kit::INK2);
    let bar = project.bar_steps().max(1) * STEP;
    let beat = (16 * STEP / u32::from(project.sig.1.max(1))).max(1);
    let wide = |t: u32| t as f32 / STEP as f32 * g.px;
    let fine = roll.line_ticks(bar);
    let (from, to) = (g.tick_at(r.x).max(0.0) as u32, g.tick_at(r.x + r.w) as u32 + 1);
    let mut draw = |step: u32, colour: u32, skip: &[u32]| {
        for tick in (from.next_multiple_of(step)..to).step_by(step as usize) {
            if skip.iter().all(|s| tick % s != 0) {
                p.rect(g.x_of(tick as f32), r.y, 1.0, r.h, 0.0, colour);
            }
        }
    };
    if wide(fine) >= 7.0 {
        draw(fine, look::SIXTEENTH, &[beat, bar]);
    }
    if wide(beat) >= 7.0 {
        draw(beat, look::BEAT, &[bar]);
    }
    // Far out, every second, fourth or eighth bar is numbered.
    let mut every = bar;
    while wide(every) < 26.0 {
        every *= 2;
    }
    if wide(bar) >= 5.0 {
        draw(bar, look::BAR, &[]);
    }
    for tick in ((from / every * every)..to).step_by(every as usize) {
        let x = g.x_of(tick as f32);
        if x >= r.x - 0.5 {
            p.rect(x, r.y - RULER, 1.0, RULER, 0.0, look::BAR);
            roll.text.clear();
            let _ = write!(roll.text, "{}", tick / bar + 1);
            look::ruled(p, (x + 6.0, r.y - 7.0), true, &roll.text);
        }
    }
    let end = g.x_of(pat.ticks() as f32).max(r.x);
    if end < r.x + r.w {
        p.rect(end, r.y, r.x + r.w - end, r.h, 0.0, fade(rgb(0x000000), 0x60));
        p.rect(end, r.y - RULER, 2.0, r.h + RULER, 0.0, fade(kit::SUGAR, 0x70));
    }
    // The part played round, as the song's own loop is drawn, and the rest of the pattern a little darker.
    if let Some((a, b)) = roll.part {
        let (x0, x1) = (g.x_of(a as f32).clamp(r.x, r.x + r.w), g.x_of(b as f32).clamp(r.x, r.x + r.w));
        for (from, to) in [(r.x, x0), (x1, end.min(r.x + r.w))] {
            p.rect(from, r.y, (to - from).max(0.0), r.h, 0.0, fade(rgb(0x000000), 0x38));
        }
        p.rect(x0, r.y - 5.0, x1 - x0, 3.0, 1.5, kit::LOWS);
        for x in [x0, x1] {
            p.rect(x - 0.5, r.y, 1.0, r.h, 0.0, fade(kit::LOWS, 0x60));
        }
    }
    if let Some(Hold::Range { from, moved: true }) = roll.hold {
        let to = g.tick_at(roll.at.0);
        let (a, b) = (g.x_of(from.min(to)).max(r.x), g.x_of(from.max(to)).min(r.x + r.w));
        p.rect(a, r.y - RULER, (b - a).max(1.0), RULER, 0.0, fade(kit::SUGAR, 0x50));
        p.rect(a, r.y, (b - a).max(1.0), r.h, 0.0, fade(kit::SUGAR, 0x14));
    }
}

/// Where note `n` is drawn, cut to the grid; None out of view.
fn place(roll: &Roll, n: &Note) -> Option<Rect> {
    let (g, r) = (roll.grid, roll.grid.r);
    let row = roll.rows.of[usize::from(n.pitch & 127)];
    if roll.rows.keys[usize::from(row)] != n.pitch {
        return None;
    }
    let y = g.y_of(f32::from(row));
    let (y0, y1) = ((y + 0.5).max(r.y), (y + g.row - 0.5).min(r.y + r.h));
    let x = g.x_of(n.at as f32);
    let w = (g.x_of((n.at + n.len) as f32) - x - 1.0).max(3.0);
    let (x0, x1) = (x.max(r.x), (x + w).min(r.x + r.w));
    (x1 > x0 && y1 - y0 > 1.0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

/// The channel's steps, played beside its notes, and the other channels' notes in their own hues, to write against.
fn ghosts(p: &mut Painter, roll: &Roll, pat: &Pattern, ch: usize, (key, pitched): (u8, bool)) {
    for b in pat.step_notes(ch, key, pitched).filter_map(|n| place(roll, &n)) {
        p.outlined(b.x, b.y, b.w, b.h, 3.0, 0, 1.0, fade(look::hue(ch), 0xb0));
    }
    if !roll.ghosts {
        return;
    }
    for (c, notes) in pat.notes.iter().enumerate().filter(|(c, _)| *c != ch) {
        let tint = look::hue(c);
        for b in notes.iter().filter(|n| !n.mute).filter_map(|n| place(roll, n)) {
            if b.w > 6.0 {
                p.rect(b.x, b.y, b.w, b.h, 3.0, look::mix(look::ROW_OUT, tint, 0.38));
            } else {
                p.rect(b.x, b.y, b.w, b.h, 0.0, look::mix(look::ROW_OUT, tint, 0.38));
            }
        }
    }
}

fn notes(p: &mut Painter, roll: &mut Roll, open: &[Note], tint: u32) {
    let (g, plain) = (roll.grid, roll.shown > MANY);
    let mut shown = 0;
    // The chosen ones over the rest.
    // Every note a slide could come from, in time order, when there are slides to draw.
    let mut starts = std::mem::take(&mut roll.starts);
    starts.clear();
    if open.iter().any(|n| n.slide) {
        starts.extend(open.iter().filter(|n| !n.mute && !n.carry).map(|n| (n.at, n.len, n.pitch)));
        starts.sort_unstable();
    }
    for over in [false, true] {
        for (_, n) in open.iter().enumerate().filter(|(i, _)| roll.chosen[*i] == over) {
            let Some(b) = place(roll, n) else { continue };
            shown += 1;
            if n.carry {
                slides::block(p, b, n, hue(n, tint), over);
                continue;
            }
            block(p, b, n, hue(n, tint), over, plain, &mut roll.text);
            if n.slide {
                let k = starts.partition_point(|s| s.0 < n.at);
                slid(p, roll, k.checked_sub(1).map(|k| starts[k]), n, b);
            }
        }
    }
    (roll.shown, roll.starts) = (shown, starts);
    slides::draw(p, roll, open, |n| hue(n, tint));
    // A chosen note's end has a grip to pull, where it is wide enough to have one.
    for n in open.iter().zip(&roll.chosen).filter(|(_, c)| **c).map(|(n, _)| n) {
        let whole = g.x_of((n.at + n.len) as f32) <= g.r.x + g.r.w;
        if let Some(b) = place(roll, n).filter(|b| whole && b.w > 18.0 && b.h > 9.0) {
            p.rect(b.x + b.w - 5.0, b.y + b.h * 0.25, 2.0, b.h * 0.5, 1.0, look::HEAD);
        }
    }
}

/// A note: its hue as strong as its velocity and chance, its name when there is room (see [`look::note`]); among very
/// many, only a block.
fn block(p: &mut Painter, b: Rect, n: &Note, tint: u32, chosen: bool, plain: bool, text: &mut String) {
    if plain && !chosen && !n.mute {
        p.rect(b.x, b.y, b.w, b.h, 0.0, look::mix(kit::INK1, tint, 0.42 + 0.58 * f32::from(n.vel) / 127.0));
        return;
    }
    text.clear();
    let _ = write!(text, "{}{}", NAMES[usize::from(n.pitch % 12)], i32::from(n.pitch / 12) - 1);
    let tone = look::Tone { vel: n.vel, chance: n.chance, chosen, muted: n.mute };
    look::note(p, b, tint, tone, (if n.slide { 6.0 } else { 0.0 }, text));
}

/// A slid note's glide, drawn from the note `before` it (its start, length and key).
fn slid(p: &mut Painter, roll: &Roll, before: Option<(u32, u32, u8)>, n: &Note, b: Rect) {
    let g = roll.grid;
    let mid = b.y + b.h * 0.5;
    if let Some((at, len, pitch)) = before.filter(|_| g.x_of(n.at as f32) >= g.r.x) {
        let from = g.y_of(f32::from(roll.rows.of[usize::from(pitch & 127)]) + 0.5);
        let from = from.clamp(g.r.y, g.r.y + g.r.h);
        let x = (g.x_of((at + len).min(n.at) as f32) - 6.0).max(g.r.x);
        p.line((x, from), (b.x + 3.0, mid), 1.5, fade(look::HEAD, 0xb0));
    }
    p.tri([(b.x + 1.0, b.y + 2.0), (b.x + 1.0, b.y + b.h - 2.0), (b.x + 7.0_f32.min(b.w), mid)], 0.5, look::HEAD);
}

/// What a held tool shows: the box that chooses or zooms, the line that cuts, the place being heard.
fn held(p: &mut Painter, roll: &Roll) {
    let (g, r) = (roll.grid, roll.grid.r);
    let at = (roll.at.0.clamp(r.x, r.x + r.w), roll.at.1.clamp(r.y, r.y + r.h));
    let on = |(tick, row): (f32, f32)| (g.x_of(tick).clamp(r.x, r.x + r.w), g.y_of(row).clamp(r.y, r.y + r.h));
    match roll.hold {
        Some(Hold::Lasso { from } | Hold::Zoom { from }) => {
            let a = on(from);
            let (x, y) = (a.0.min(at.0), a.1.min(at.1));
            let ink = if roll.mode == Mode::Zoom { kit::AUDIO } else { look::HEAD };
            let (w, h) = ((a.0 - at.0).abs(), (a.1 - at.1).abs());
            p.outlined(x, y, w, h, 2.0, fade(ink, 0x14), 1.0, fade(ink, 0xa0));
        }
        Some(Hold::Hear) => p.rect(at.0, r.y, 1.5, r.h, 0.0, kit::PLAY),
        _ => {}
    }
}

/// The lane: each note's level as a stalk with a head, from the bottom or, for pan and pitch, the middle line.
fn levels(p: &mut Painter, roll: &mut Roll, lane: usize, open: &[Note], tint: u32, v: Rect) {
    let g = roll.grid;
    p.rect(v.x, v.y, v.w, v.h, 0.0, look::GROUND);
    for q in [0.25, 0.5, 0.75] {
        let ink = if q == 0.5 { look::BEAT } else { look::SIXTEENTH };
        p.rect(v.x, v.y + 6.0 + (v.h - 10.0) * q, v.w, 1.0, 0.0, ink);
    }
    let mid = rest(lane);
    let y_of = |u: f32| v.y + 6.0 + (v.h - 10.0) * (1.0 - u);
    let mut said: Option<(f32, i32)> = None;
    let plain = roll.shown > MANY;
    for over in [false, true] {
        for (n, _) in open.iter().zip(&roll.chosen).filter(|(_, c)| **c == over) {
            let x = g.x_of(n.at as f32);
            if x < v.x - 1.0 || x > v.x + v.w {
                continue;
            }
            let (u, value) = level(n, lane);
            let (y0, y1) = (y_of(u.max(mid)), y_of(u.min(mid)));
            let ink = if over {
                look::HEAD
            } else if n.mute {
                look::BAR
            } else {
                hue(n, tint)
            };
            p.rect(x, y0, 3.0, (y1 - y0).max(1.0), 1.5, fade(ink, 0x90));
            if !plain {
                // A thin tail as long as the note, so a chord's and a long note's levels read apart.
                let tail = ((n.len as f32 / STEP as f32 * g.px) - 3.0).min(v.x + v.w - x);
                p.rect(x, y_of(u) - 0.5, tail.max(0.0), 1.0, 0.0, fade(ink, 0x50));
                p.rect(x - 2.5, y_of(u) - 4.0, 8.0, 8.0, 4.0, look::mix(ink, look::HEAD, 0.25));
            }
            let near = lane == roll.lane
                && matches!(roll.hold, Some(Hold::Lane { .. }))
                && (x - roll.at.0).abs() < g.px.max(12.0);
            if near || (over && roll.sel.len() == 1) {
                said = Some((x, value));
            }
        }
    }
    if let Some((x, value)) = said {
        roll.text.clear();
        let _ = write!(roll.text, "{value}{}", unit(lane));
        let w = p.text_width(kit::BODY, &roll.text) + S2;
        let bx = (x + 8.0).min(v.x + v.w - w - 2.0);
        p.rect(bx, v.y + 4.0, w, 18.0, kit::R1, kit::INK3);
        p.text(bx + S1, v.y + 17.0, kit::BODY, &roll.text);
    }
}

/// The whole pattern small over the ruler, the part in view framed.
fn overview(p: &mut Painter, roll: &Roll, open: &[Note], tint: u32, span: f32) {
    let (o, g) = (roll.over, roll.grid);
    p.rect(o.x, o.y, o.w, o.h, 0.0, kit::INK0);
    let (lo, hi) = open.iter().fold((127u8, 0u8), |(lo, hi), n| (lo.min(n.pitch), hi.max(n.pitch)));
    let tall = f32::from(hi.saturating_sub(lo)).max(12.0);
    let by = o.w / span.max(1.0);
    // Notes nearer than a pixel to the last one drawn on their row add nothing.
    let mut last = [f32::NEG_INFINITY; 128];
    for n in open {
        let x = o.x + n.at as f32 / STEP as f32 * by;
        let seen = &mut last[usize::from(n.pitch & 127)];
        if x < o.x + o.w && (x - *seen).abs() >= 1.0 {
            *seen = x;
            let y = o.y + 3.0 + (f32::from(hi) - f32::from(n.pitch)) / tall * (o.h - 8.0);
            let w = (n.len as f32 / STEP as f32 * by).max(1.0).min(o.x + o.w - x);
            p.rect(x, y, w, 2.0, 0.0, fade(hue(n, tint), 0xc0));
        }
    }
    let (x, w) = (o.x + g.x0 * by, (g.r.w / g.px * by).max(8.0));
    let w = w.min(o.x + o.w - x);
    p.outlined(x, o.y + 1.0, w, o.h - 2.0, 2.0, fade(look::HEAD, 0x08), 1.0, fade(look::HEAD, 0x60));
}
