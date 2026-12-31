//! The rack's tracker: the pattern read down the screen, a line a step and a column a channel, each cell its note,
//! velocity, pan, lateness and chance. It shows and edits the same steps and notes the rows and the roll do.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight};

use super::rack::Rk;
use super::rack_steps::PLAIN;
use super::{Cr, Create, DIM, SMALL, SUGAR, TEXT, TOUCH, fade, hit, kit, number};
use crate::create::{Channel, Hit, Note, Pattern, STEP, look};
use crate::state::{Key, Mods, State, Target};

/// A line's height, the width of the step numbers, and a channel's column with the places its fields start.
const LINE: f32 = 26.0;
const GUTTER: f32 = 40.0;
const COLUMN: f32 = 164.0;
const FIELDS: [(f32, &str); 5] = [(8.0, "Note"), (46.0, "Vel"), (76.0, "Pan"), (106.0, "Late"), (134.0, "%")];
/// The computer keys played as a piano from C, and those over them an octave higher.
const LOWER_KEYS: &str = "zsxdcvgbhnjm";
const UPPER_KEYS: &str = "q2w3er5t6y7u";

/// What a cell holds: a step, or the note of the piano roll that starts in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pitch: u8,
    vel: u8,
    pan: i8,
    late: i8,
    chance: u8,
}

impl Cell {
    fn new(pitch: u8) -> Self {
        Cell { pitch, vel: PLAIN, pan: 0, late: 0, chance: 100 }
    }

    /// Field `f` in words, as few as fit its place.
    fn text(&self, f: usize) -> String {
        match f {
            0 => look::name(self.pitch),
            1 => format!("{}", self.vel),
            2 if self.pan == 0 => "·".into(),
            2 => format!("{}{}", if self.pan < 0 { 'L' } else { 'R' }, self.pan.unsigned_abs()),
            3 if self.late == 0 => "·".into(),
            3 => format!("{:+}", self.late),
            _ if self.chance == 100 => "·".into(),
            _ => format!("{}", self.chance),
        }
    }

    /// Field `f` as a number, and the least and most it takes.
    fn value(&self, f: usize) -> (i32, i32, i32) {
        match f {
            0 => (i32::from(self.pitch), 0, 127),
            1 => (i32::from(self.vel), 1, 127),
            2 => (i32::from(self.pan), -64, 63),
            3 => (i32::from(self.late), 1 - STEP as i32, STEP as i32 - 1),
            _ => (i32::from(self.chance), 1, 100),
        }
    }

    fn with(mut self, f: usize, v: i32) -> Cell {
        let (_, lo, hi) = self.value(f);
        let v = v.clamp(lo, hi);
        match f {
            0 => self.pitch = v as u8,
            1 => self.vel = v as u8,
            2 => self.pan = v as i8,
            3 => self.late = v as i8,
            _ => self.chance = v as u8,
        }
        self
    }
}

fn keys(ch: &Channel) -> Keys {
    (ch.step_key(), ch.pitched())
}

/// The first of channel `c`'s notes starting in step `k`, the highest of a chord; and how many start there.
fn note_at(p: &Pattern, c: usize, k: usize) -> (Option<usize>, usize) {
    let mut best: Option<usize> = None;
    let mut n = 0;
    for (i, x) in p.notes[c].iter().enumerate().filter(|(_, x)| (x.at / STEP) as usize == k) {
        n += 1;
        if best.is_none_or(|b| p.notes[c][b].pitch < x.pitch) {
            best = Some(i);
        }
    }
    (best, n)
}

/// The key a channel's steps play, and whether its keys are pitches; if not, another key is another sound, and a note.
type Keys = (u8, bool);

/// What stands in step `k` of channel `c`, and how much more starts there.
fn read(p: &Pattern, c: usize, k: usize, (key, pitched): Keys) -> Option<(Cell, usize)> {
    let (note, n) = note_at(p, c, k);
    let vel = p.steps[c].get(k).copied().unwrap_or(0);
    if vel > 0 {
        let h = p.hit(c, k);
        let pitch = if pitched { key.saturating_add_signed(h.pitch).min(127) } else { key };
        return Some((Cell { pitch, vel, pan: h.pan, late: h.shift, chance: h.chance }, n));
    }
    let x = p.notes[c][note?];
    let cell = Cell { pitch: x.pitch, vel: x.vel, pan: x.pan, late: (x.at % STEP) as i8, chance: x.chance };
    Some((cell, n - 1))
}

/// Puts `cell` in step `k` of channel `c`: over what stands there, else as a step, or as a note a step long where
/// the channel is written in notes.
fn write(p: &mut Pattern, c: usize, k: usize, (key, pitched): Keys, cell: Cell) {
    if k >= p.steps[c].len() {
        return;
    }
    let note = note_at(p, c, k).0;
    let step = pitched || cell.pitch == key;
    if step && (p.steps[c][k] > 0 || (note.is_none() && p.notes[c].is_empty())) {
        p.steps[c][k] = cell.vel;
        let was = p.hit(c, k);
        let to = (i16::from(cell.pitch) - i16::from(key)).clamp(-127, 127) as i8;
        let pitch = if pitched { to } else { was.pitch };
        *p.hit_mut(c, k) = Hit { pan: cell.pan, pitch, shift: cell.late, chance: cell.chance, ..was };
        return;
    }
    if !step {
        p.steps[c][k] = 0;
    }
    // A note is in the line it starts in, so it can be late in it but not early.
    let at = k as u32 * STEP + cell.late.max(0) as u32;
    let i = note.unwrap_or_else(|| {
        p.notes[c].push(Note::new(at, STEP, cell.pitch, cell.vel));
        p.notes[c].len() - 1
    });
    let x = &mut p.notes[c][i];
    (x.at, x.pitch, x.vel, x.pan, x.chance) = (at, cell.pitch, cell.vel, cell.pan, cell.chance);
}

fn clear(p: &mut Pattern, c: usize, k: usize) {
    if let Some(v) = p.steps[c].get_mut(k) {
        *v = 0;
        *p.hit_mut(c, k) = Hit::default();
    }
    p.notes[c].retain(|n| (n.at / STEP) as usize != k);
}

/// The tracker's own state.
#[derive(Debug)]
pub struct Tracker {
    pub on: bool,
    /// The step and field the cursor is on, in the open channel.
    step: usize,
    field: usize,
    /// Scrolled this far across and down.
    x: f32,
    y: f32,
    /// The cells as last drawn, and the first channel's place among those shown.
    r: Rect,
    /// The number typed into the field so far.
    typed: Option<i32>,
    octave: u8,
    /// The lines the cursor moves on after a note is typed.
    skip: usize,
    /// The cursor moved: the next frame brings it on the screen.
    chase: bool,
    hold: Option<Hold>,
}

/// What a finger down on the cells does.
#[derive(Clone, Copy, Debug)]
enum Hold {
    /// Turns the cursor's value from this one.
    Value(Cell),
    /// Scrolls from here.
    Pan(f32, f32),
}

impl Default for Tracker {
    fn default() -> Self {
        Tracker {
            on: false,
            step: 0,
            field: 0,
            x: 0.0,
            y: 0.0,
            r: Rect::new(0.0, 0.0, 0.0, 0.0),
            typed: None,
            octave: 5,
            skip: 1,
            chase: false,
            hold: None,
        }
    }
}

impl Create {
    /// What stands under the cursor, or a plain step for one to be made from.
    fn cell(&self) -> Option<Cell> {
        let keys = keys(&self.project.channels[self.channel]);
        read(&self.project.patterns[self.pattern], self.channel, self.rack.tracker.step, keys).map(|c| c.0)
    }

    fn put_cell(&mut self, cell: Cell) {
        let (c, k) = (self.channel, self.rack.tracker.step);
        let keys = keys(&self.project.channels[c]);
        write(&mut self.project.patterns[self.pattern], c, k, keys, cell);
    }

    /// The channel, step and field under a point of the cells.
    fn cell_under(&self, (x, y): (f32, f32)) -> Option<(usize, usize, usize)> {
        let t = &self.rack.tracker;
        let across = x - t.r.x + t.x;
        let c = *self.rack.shown.get((across / COLUMN).max(0.0) as usize)?;
        let k = ((y - t.r.y + t.y) / LINE).max(0.0) as usize;
        let within = across.rem_euclid(COLUMN);
        let f = FIELDS.iter().rposition(|f| within >= f.0 - 4.0).unwrap_or(0);
        (k < self.project.patterns[self.pattern].len as usize).then_some((c, k, f))
    }

    pub(super) fn tracker_press(&mut self) {
        let Some((c, k, f)) = self.cell_under(self.tap) else { return };
        let there = c == self.channel && k == self.rack.tracker.step && f == self.rack.tracker.field;
        self.channel = c;
        let cell = self.cell().filter(|_| there);
        if cell.is_some() {
            self.edit();
        }
        let t = &mut self.rack.tracker;
        (t.step, t.field, t.typed) = (k, f, None);
        t.hold = Some(cell.map_or(Hold::Pan(t.x, t.y), Hold::Value));
    }

    /// A drag on the cells: up and down turns the value the cursor was already on, else the view moves.
    pub(super) fn tracker_drag(&mut self, x: f32, y: f32) -> bool {
        let (dx, dy) = (x - self.tap.0, y - self.tap.1);
        match self.rack.tracker.hold {
            Some(Hold::Value(cell)) => {
                let f = self.rack.tracker.field;
                let per = if f == 0 { 10.0 } else { 3.0 };
                let to = cell.with(f, cell.value(f).0 - (dy / per).round() as i32);
                self.put_cell(to);
            }
            Some(Hold::Pan(tx, ty)) => {
                (self.rack.tracker.x, self.rack.tracker.y) = ((tx - dx).max(0.0), (ty - dy).max(0.0));
            }
            None => return false,
        }
        true
    }

    /// The finger lifted off the cells; whether they had it.
    pub(super) fn tracker_release(&mut self) -> bool {
        self.rack.tracker.hold.take().is_some()
    }

    /// The cursor moved by `lines` and `columns` of the channels shown, or on to a field of its own.
    fn tracker_move(&mut self, lines: i32, columns: i32) {
        let len = self.project.patterns[self.pattern].len as i32;
        let shown = &self.rack.shown;
        let at = shown.iter().position(|&c| c == self.channel).unwrap_or(0) as i32;
        let to = (at + columns).clamp(0, shown.len().max(1) as i32 - 1);
        self.channel = shown.get(to as usize).copied().unwrap_or(self.channel);
        let t = &mut self.rack.tracker;
        t.step = (t.step as i32 + lines).rem_euclid(len.max(1)) as usize;
        (t.typed, t.chase) = (None, true);
    }

    /// What the tracker does with a key; whether it is one of its own.
    pub(super) fn tracker_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        if m.ctrl || m.alt {
            return false;
        }
        let f = self.rack.tracker.field;
        match key {
            Key::Up | Key::Down if m.shift => {
                let by = if key == Key::Up { 1 } else { -1 };
                let Some(cell) = self.cell() else { return true };
                self.edit();
                self.put_cell(cell.with(f, cell.value(f).0 + by));
            }
            Key::Up => self.tracker_move(-1, 0),
            Key::Down => self.tracker_move(1, 0),
            Key::PageUp => self.tracker_move(-16, 0),
            Key::PageDown => self.tracker_move(16, 0),
            Key::Home => self.tracker_move(-(self.rack.tracker.step as i32), 0),
            Key::Tab => self.tracker_move(0, if m.shift { -1 } else { 1 }),
            Key::Left if f == 0 => {
                self.rack.tracker.field = FIELDS.len() - 1;
                self.tracker_move(0, -1);
            }
            Key::Right if f + 1 == FIELDS.len() => {
                self.rack.tracker.field = 0;
                self.tracker_move(0, 1);
            }
            Key::Left | Key::Right => {
                self.rack.tracker.field = if key == Key::Left { f - 1 } else { f + 1 };
                self.rack.tracker.typed = None;
            }
            Key::Delete | Key::Backspace => {
                self.edit();
                let (c, k) = (self.channel, self.rack.tracker.step);
                clear(&mut self.project.patterns[self.pattern], c, k);
                self.tracker_move(self.rack.tracker.skip as i32, 0);
            }
            Key::Char('-') if f > 0 => {
                let Some(cell) = self.cell() else { return true };
                self.edit();
                self.put_cell(cell.with(f, -cell.value(f).0));
            }
            Key::Char(d @ '0'..='9') if f > 0 => {
                let Some(cell) = self.cell() else { return true };
                self.edit();
                let v = self.rack.tracker.typed.map_or(0, |v| v * 10) + (d as i32 - '0' as i32);
                // Past what the field takes, the digit starts a new number.
                let v = if v > cell.value(f).2 { d as i32 - '0' as i32 } else { v };
                self.rack.tracker.typed = Some(v);
                self.put_cell(cell.with(f, v));
            }
            Key::Char(ch) if f == 0 => {
                let low = LOWER_KEYS.find(ch).or_else(|| UPPER_KEYS.find(ch).map(|k| k + 12));
                let Some(k) = low else { return false };
                let pitch = (usize::from(self.rack.tracker.octave) * 12 + k).min(127) as u8;
                self.edit();
                let cell = self.cell().map_or(Cell::new(pitch), |c| c.with(0, i32::from(pitch)));
                self.put_cell(cell);
                self.hear(s, pitch);
                self.tracker_move(self.rack.tracker.skip as i32, 0);
            }
            _ => return false,
        }
        true
    }

    /// The buttons under the cells: a note put in and taken out, the octave typed in and the lines moved on.
    pub(super) fn tracker_edit(&mut self, s: &mut State, t: Rk) {
        match t {
            Rk::Put => {
                self.edit();
                let key = self.project.channels[self.channel].step_key();
                let cell = self.cell().unwrap_or(Cell::new(key));
                self.put_cell(cell);
                self.hear(s, cell.pitch);
                self.tracker_move(self.rack.tracker.skip as i32, 0);
            }
            Rk::Wipe => drop(self.tracker_key(s, Key::Delete, Mods::default())),
            Rk::Nudge(by) => {
                let (f, Some(cell)) = (self.rack.tracker.field, self.cell()) else { return };
                self.edit();
                let to = cell.with(f, cell.value(f).0 + i32::from(by));
                self.put_cell(to);
                if f == 0 {
                    self.hear(s, to.pitch);
                }
            }
            Rk::Octave => self.rack.tracker.octave = (self.rack.tracker.octave + 1) % 10,
            Rk::Skip => self.rack.tracker.skip = (self.rack.tracker.skip + 1) % 9,
            _ => {}
        }
    }

    pub(super) fn tracker(&mut self, p: &mut Painter, s: &mut State, r: Rect, shown: &[usize]) {
        let foot = TOUCH + 2.0 * kit::S1;
        let head = 40.0;
        let len = self.project.patterns[self.pattern].len as usize;
        let g = Rect::new(r.x + GUTTER, r.y + head, r.w - GUTTER, r.h - head - foot);
        let playing = self.playhead().filter(|_| !self.song).map(|a| a as usize % len.max(1));
        let at = shown.iter().position(|&c| c == self.channel).unwrap_or(0);
        let wide = shown.len() as f32 * COLUMN;
        let t = &mut self.rack.tracker;
        t.r = g;
        t.step = t.step.min(len.max(1) - 1);
        // Playing, the line playing stays in the middle; else the cursor is kept on the screen as it moves.
        if let Some(k) = playing.filter(|_| t.hold.is_none()) {
            t.y = k as f32 * LINE - g.h * 0.5;
        } else if std::mem::take(&mut t.chase) {
            let (cy, cx) = (t.step as f32 * LINE, at as f32 * COLUMN);
            t.y = t.y.clamp((cy + LINE - g.h).max(0.0), cy.max((cy + LINE - g.h).max(0.0)));
            t.x = t.x.clamp((cx + COLUMN - g.w).max(0.0), cx.max((cx + COLUMN - g.w).max(0.0)));
        }
        t.y = t.y.clamp(0.0, (len as f32 * LINE - g.h).max(0.0));
        t.x = t.x.clamp(0.0, (wide - g.w).max(0.0));
        let (tx, ty, step, field) = (t.x, t.y, t.step, t.field);
        p.rect(r.x, r.y, r.w, r.h, 0.0, look::GROUND);
        let mut line = String::new();
        let bar = (self.project.bar_steps() as usize).max(1);
        let lines = (ty / LINE).ceil() as usize..(((ty + g.h) / LINE) as usize).min(len);
        for k in lines.clone() {
            let y = g.y + k as f32 * LINE - ty;
            let shade = match k {
                k if playing == Some(k) => fade(look::HEAD, 0x30),
                k if k % bar == 0 => look::BEAT,
                k if k % 4 == 0 => look::ROW_IN,
                _ => look::ROW_OUT,
            };
            p.rect(r.x, y, r.w, LINE - 1.0, 0.0, shade);
            let ink = if k % 4 == 0 { TEXT } else { DIM };
            p.text(r.x + 10.0, y + 17.0, Style { colour: ink, ..SMALL }, number(&mut line, k + 1));
        }
        for (n, &c) in shown.iter().enumerate() {
            let x = g.x + n as f32 * COLUMN - tx;
            if x < g.x - 0.5 || x + COLUMN > g.x + g.w + 0.5 {
                continue;
            }
            let ch = &self.project.channels[c];
            let (tint, on, keys) = (self.tint(c), c == self.channel, keys(ch));
            let nb = Rect::new(x + 1.0, r.y, COLUMN - 2.0, head - 2.0);
            p.rect(nb.x, nb.y, nb.w, nb.h, kit::R1, if on { look::mix(tint, kit::INK1, 0.6) } else { kit::INK3 });
            p.rect(nb.x, nb.y, nb.w, 2.0, 1.0, tint);
            p.text_in(nb.x + 8.0, nb.y + 17.0, nb.w - 16.0, Style { weight: Weight::Bold, ..super::BODY }, &ch.name);
            for (fx, label) in FIELDS {
                p.text(x + fx, nb.y + 31.0, kit::CAPTION, label);
            }
            hit(s, nb, Target::Create(Cr::Channel(c)));
            p.rect(x + COLUMN - 1.0, g.y, 1.0, g.h, 0.0, look::BEAT);
            let pat = &self.project.patterns[self.pattern];
            for k in lines.clone() {
                let y = g.y + k as f32 * LINE - ty;
                let here = on && k == step;
                if here {
                    let (from, to) = (FIELDS[field].0, FIELDS.get(field + 1).map_or(COLUMN, |f| f.0));
                    let b = Rect::new(x + from - 4.0, y, to - from, LINE - 1.0);
                    p.outlined(b.x, b.y, b.w, b.h, 3.0, fade(SUGAR, 0x38), 1.0, SUGAR);
                }
                let Some((cell, more)) = read(pat, c, k, keys) else {
                    p.rect(x + 12.0, y + LINE * 0.5 - 1.0, 14.0, 1.0, 0.0, look::BAR);
                    continue;
                };
                for (f, (fx, _)) in FIELDS.iter().enumerate() {
                    let ink = if f == 0 { look::mix(tint, look::HEAD, 0.35) } else { TEXT };
                    let st = Style { colour: ink, weight: Weight::Semibold, ..SMALL };
                    p.text(x + fx, y + 17.0, st, &cell.text(f));
                }
                // More notes of a chord start here, seen whole in the roll.
                if more > 0 {
                    p.disc(x + 3.5, y + LINE * 0.5, 2.0, tint, tint);
                }
            }
        }
        hit(s, g, Target::Create(Cr::Rack(Rk::Cells)));
        let mut f = super::Flow::new(Rect::new(r.x, r.y + r.h - foot, r.w, foot));
        let t = &self.rack.tracker;
        let (octave, skip) = (format!("Keys from {}", look::name(t.octave * 12)), format!("Move on {}", t.skip));
        for (label, on, t) in [
            ("Put", true, Rk::Put),
            ("Clear", false, Rk::Wipe),
            ("-", false, Rk::Nudge(-1)),
            ("+", false, Rk::Nudge(1)),
            (&octave, false, Rk::Octave),
            (&skip, false, Rk::Skip),
            ("Rows", false, Rk::Tracker),
        ] {
            let b = f.next(p, label);
            if b.y + b.h <= r.y + r.h + 0.5 {
                super::chip(p, s, b, label, on, Cr::Rack(t));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::Project;
    use crate::state::View;

    #[test]
    fn a_cell_reads_and_writes_steps_and_notes_alike() {
        let mut p = Project::default();
        p.set_sound(0, crate::create::Sound::Bass808);
        let key = p.channels[0].step_key();
        let pat = &mut p.patterns[0];
        let cell = Cell { pitch: key + 5, vel: 70, pan: -9, late: 4, chance: 60 };
        write(pat, 0, 1, (key, true), cell);
        assert_eq!((pat.steps[0][1], pat.hit(0, 1).pitch), (70, 5), "a channel of steps takes a step");
        assert_eq!(read(pat, 0, 1, (key, true)), Some((cell, 0)));
        pat.notes[4] = vec![Note::new(0, STEP, 60, 90), Note::new(2, STEP * 4, 64, 80)];
        assert_eq!(
            read(pat, 4, 0, (60, true)).map(|c| (c.0.pitch, c.0.late, c.1)),
            Some((64, 2, 1)),
            "the top of a chord"
        );
        write(pat, 4, 0, (60, true), Cell { vel: 33, ..read(pat, 4, 0, (60, true)).unwrap().0 });
        assert_eq!((pat.notes[4][1].vel, pat.notes[4][1].len), (33, STEP * 4), "its length stays");
        write(pat, 4, 3, (60, true), Cell::new(67));
        assert_eq!((pat.notes[4].len(), pat.notes[4][2].at, pat.steps[4][3]), (3, 3 * STEP, 0), "one of notes, a note");
        clear(pat, 4, 0);
        assert_eq!(pat.notes[4].len(), 1);
        write(pat, 1, 4, (38, false), Cell::new(42));
        assert_eq!((pat.steps[1][4], pat.notes[1][0].pitch), (0, 42), "a kit's other key is another drum: a note");
    }

    #[test]
    fn the_tracker_is_written_by_keys_numbers_and_touch() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        (s.create.channel, s.create.rack.tracker.on) = (4, true);
        paint_at(&mut s, 1600.0, 1000.0);
        for k in ['z', 'c', 'q'] {
            assert!(s.create_key(Key::Char(k), Mods::default()));
        }
        let hits = |s: &State| (0..3).map(|k| s.create.project.patterns[0].hit(4, k).pitch).collect::<Vec<_>>();
        assert_eq!(hits(&s), [0, 4, 12], "C, E and the C above, a line each");
        s.create_key(Key::Up, Mods::default());
        s.create_key(Key::Right, Mods::default());
        for k in ['1', '2', '0'] {
            s.create_key(Key::Char(k), Mods::default());
        }
        assert_eq!(s.create.project.patterns[0].steps[4][2], 120);
        s.create_key(Key::Up, Mods { shift: true, ..Mods::default() });
        assert_eq!(s.create.project.patterns[0].steps[4][2], 121);
        // Tapped where the cursor is, a value is dragged; anywhere else the cursor goes there.
        paint_at(&mut s, 1600.0, 1000.0);
        let g = s.create.rack.tracker.r;
        let at = (g.x + 4.0 * COLUMN + FIELDS[1].0 + 4.0, g.y + 2.5 * LINE);
        s.create_press(Cr::Rack(Rk::Cells), at);
        s.create_drag(Cr::Rack(Rk::Cells), at.0, at.1 + 30.0);
        s.create_release(Cr::Rack(Rk::Cells), (at.0, at.1 + 30.0));
        assert_eq!(s.create.project.patterns[0].steps[4][2], 111);
        let kick = (g.x + 10.0, g.y + 0.5 * LINE);
        s.create_press(Cr::Rack(Rk::Cells), kick);
        s.create_release(Cr::Rack(Rk::Cells), kick);
        assert_eq!((s.create.channel, s.create.rack.tracker.step), (0, 0));
        s.create_key(Key::Delete, Mods::default());
        assert_eq!((s.create.project.patterns[0].steps[0][0], s.create.rack.tracker.step), (0, 1));
        s.create_press(Cr::Rack(Rk::Graph), (0.0, 0.0));
        paint_at(&mut s, 1600.0, 1000.0);
        assert!(s.rect_of(Target::Create(Cr::Rack(Rk::Bars))).is_some(), "the graph brings the rows back");
    }
}
