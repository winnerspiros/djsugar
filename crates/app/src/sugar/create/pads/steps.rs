//! The steps page: the open pattern for every pad with a sound, a row each, or on a phone the chosen pad's sixteen
//! large enough for a finger. A tap puts a hit down, a drag along paints, up or down sets how hard.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::kit::{self, S1, S2, S3};
use super::super::{Cr, Create, LABEL, Note, STEP, TOUCH, hit, say};
use super::menu::Menu;
use super::{Pd, TOOL, tools};
use crate::create::Pattern;
use crate::create::ideas::BEATS;
use crate::create::look;
use crate::create::pads::{BANK, Kit};
use crate::state::{State, Target};

/// How wide a pad's name stands before its steps, and the least a step of a row is across.
const NAMES: f32 = 104.0;
const LEAST: f32 = 36.0;
const GAP: f32 = 4.0;
/// How hard a step put down is, and the points a finger goes for all of it.
const HARD: u8 = 100;
const TURN: f32 = 90.0;
/// The keys the first four channels' beats go to: kick, snare, hat, clap.
const BEAT_KEYS: [u8; 4] = [36, 38, 42, 39];

/// The step of `len` heard ones note `n` is nearest to; halfway it is the one before's, and one just before the end is
/// the last step's. None for one past them, which is not heard.
fn step_of(n: &Note, len: u32) -> Option<u32> {
    (n.at < len * STEP).then(|| ((n.at + STEP / 2 - 1) / STEP).min(len - 1))
}

/// How many steps of `pat` are heard on channel `c`: more than it has where a note of any channel runs on past them,
/// and no more than the channel goes round.
fn heard(pat: &Pattern, c: usize) -> u32 {
    let end = pat.notes.iter().flatten().map(|n| n.at + n.len).max().unwrap_or(0);
    round(pat, c, if end > pat.len * STEP { pat.ticks().div_ceil(STEP) } else { pat.len })
}

/// `len` steps of `pat`, or as many as channel `c` goes round where that is fewer.
fn round(pat: &Pattern, c: usize, len: u32) -> u32 {
    pat.loops.get(c).filter(|n| **n > 0).map_or(len, |n| len.min(*n))
}

/// How many steps of `pat` channel `c` is filled and moved in: its own, or all that are heard where hits start past
/// those. One that only rings on past the end adds none.
fn long(pat: &Pattern, c: usize) -> u32 {
    let past = pat.notes.iter().flatten().any(|n| n.at >= pat.len * STEP);
    if past { heard(pat, c) } else { round(pat, c, pat.len) }
}

/// The step a finger is on: its pad and step, whether it paints or wipes, and the velocity it began from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Stroke {
    pad: usize,
    step: u32,
    on: bool,
    from: u8,
    /// Which way it went: along the steps, or up and down.
    way: Option<bool>,
    page: u32,
}

/// How hard each key is struck on each of a page's steps.
type Struck = [[u8; BANK]; 128];

/// Where the steps were last drawn.
#[derive(Clone, Copy, Debug)]
pub(super) struct Laid {
    pub r: Rect,
    pub across: u32,
    pub down: u32,
}

impl Default for Laid {
    fn default() -> Self {
        Self { r: Rect::new(0.0, 0.0, 0.0, 0.0), across: 8, down: 2 }
    }
}

impl Create {
    /// How hard `key` is struck on step `at`, by a note or, for the channel's first pad, by a step of the rack.
    pub(super) fn pad_step_at(&self, at: u32, key: u8) -> Option<u8> {
        let vel = self.struck(at / BANK as u32)[usize::from(key & 127)][at as usize % BANK];
        (vel > 0).then_some(vel)
    }

    /// The pages of sixteen steps the pattern has.
    pub(super) fn step_pages(&self) -> u32 {
        self.project.patterns.get(self.pattern).map_or(1, |p| heard(p, self.channel).div_ceil(BANK as u32).max(1))
    }

    /// How hard each key is struck on the sixteen steps of `page`, 0 where it is not.
    fn struck(&self, page: u32) -> Struck {
        let mut out = [[0; BANK]; 128];
        let Some(pat) = self.project.patterns.get(self.pattern) else { return out };
        let from = page * BANK as u32;
        let first = self.project.channels.get(self.channel).map_or(0, |c| c.step_key());
        let row = pat.steps.get(self.channel).map_or(&[][..], |r| &r[..r.len().min(heard(pat, self.channel) as usize)]);
        let row = row.get(from as usize..).unwrap_or_default();
        out[usize::from(first & 127)].iter_mut().zip(row).for_each(|(v, step)| *v = *step);
        let len = heard(pat, self.channel);
        // The first note of a step is the one that is changed there; it stands over a step of the rack.
        for n in pat.notes.get(self.channel).into_iter().flatten().rev().filter(|n| !n.mute) {
            if let Some(v) = step_of(n, len)
                .and_then(|at| at.checked_sub(from))
                .and_then(|k| out[usize::from(n.pitch & 127)].get_mut(k as usize))
            {
                *v = n.vel;
            }
        }
        out
    }

    /// The rack's steps of the channel, which play its first pad, when that is on `key`.
    fn rack_steps(&mut self, key: u8) -> Option<&mut Vec<u8>> {
        let first = self.project.channels.get(self.channel)?.step_key() == key;
        self.project.patterns.get_mut(self.pattern)?.steps.get_mut(self.channel).filter(|_| first)
    }

    /// Every step of the rack that plays `key` taken away, with all it was given.
    fn rack_wiped(&mut self, key: u8) {
        let c = self.channel;
        if let Some(row) = self.rack_steps(key) {
            row.fill(0);
            self.project.patterns[self.pattern].hits[c].clear();
        }
    }

    /// The steps of the rack that play `key` moved one `later` or earlier, round the first `len` of them, with all they
    /// were given.
    fn rack_turned(&mut self, key: u8, later: bool, len: u32) {
        let c = self.channel;
        let Some(row) = self.rack_steps(key) else { return };
        let len = row.len().min(len as usize);
        let by = if later { 1 } else { len.saturating_sub(1) };
        row[..len].rotate_right(by);
        let hits = &mut self.project.patterns[self.pattern].hits[c];
        if !hits.is_empty() {
            hits.resize(hits.len().max(len), Default::default());
            hits[..len].rotate_right(by);
        }
    }

    /// Pad `i`'s hit on step `at` of the pattern put there as hard as `vel`, or taken away at 0.
    fn pad_step_set(&mut self, i: usize, at: u32, vel: u8) {
        let Some(key) = self.kit().map(|k| k.key_of(i)) else { return };
        let Some(len) = self.project.patterns.get(self.pattern).map(|p| heard(p, self.channel)) else { return };
        // A step of the rack is changed where it is, with all else it was given there.
        let racked = self.rack_steps(key).and_then(|row| row.get_mut(at as usize)).filter(|v| **v > 0);
        let racked = racked.map(|v| *v = vel).is_some();
        let Some(notes) = self.notes() else { return };
        let there = |n: &Note| n.pitch == key && step_of(n, len) == Some(at);
        if vel == 0 {
            notes.retain(|n| !there(n));
            return;
        }
        // The one that is heard, else one that is silent there is struck again.
        let heard = notes.iter().position(|n| there(n) && !n.mute);
        if racked && heard.is_none() {
            return;
        }
        let on = heard.or_else(|| notes.iter().position(there));
        if let Some(n) = on.and_then(|i| notes.get_mut(i)) {
            (n.vel, n.mute) = (vel, false);
        } else {
            notes.push(Note::new(at * STEP, STEP, key, vel));
        }
    }

    pub(super) fn pad_step_press(&mut self, i: usize, col: u32) {
        let step = self.pads.step_page * BANK as u32 + col;
        let Some(key) = self.kit().map(|k| k.key_of(i)) else { return };
        let was = self.pad_step_at(step, key);
        self.choose_pad(i);
        self.edit();
        let on = was.is_none();
        self.pads.stroke =
            Some(Stroke { pad: i, step, on, from: was.unwrap_or(HARD), way: None, page: self.pads.step_page });
        if on {
            self.pad_step_set(i, step, HARD);
        }
    }

    pub(super) fn pad_step_drag(&mut self, x: f32, y: f32) {
        let Some(mut k) = self.pads.stroke else { return };
        let (dx, dy) = (x - self.tap.0, y - self.tap.1);
        if k.way.is_none() && dx.abs().max(dy.abs()) > 8.0 {
            k.way = Some(dx.abs() > dy.abs());
        }
        self.pads.stroke = Some(k);
        match k.way {
            Some(false) => {
                let vel = (f32::from(k.from) - dy / TURN * 127.0).clamp(1.0, 127.0) as u8;
                self.pad_step_set(k.pad, k.step, vel);
            }
            Some(true) => {
                let l = self.pads.laid;
                let col = ((x - l.r.x) / l.r.w.max(1.0) * l.across as f32).clamp(0.0, l.across as f32 - 1.0) as u32;
                let row = if l.across == BANK as u32 {
                    0
                } else {
                    ((y - l.r.y) / l.r.h.max(1.0) * l.down as f32).clamp(0.0, l.down as f32 - 1.0) as u32
                };
                let step = k.page * BANK as u32 + row * l.across + col;
                let Some(len) = self.project.patterns.get(self.pattern).map(|p| heard(p, self.channel)) else { return };
                let Some(key) = self.kit().map(|kit| kit.key_of(k.pad)) else { return };
                // What was struck before it and what the finger is on now, wiped or painted like the first.
                for at in [k.step, step].into_iter().filter(|at| !k.on || *at < len) {
                    if self.pad_step_at(at, key).is_some() != k.on {
                        self.pad_step_set(k.pad, at, if k.on { k.from } else { 0 });
                    }
                }
            }
            None => {}
        }
    }

    pub(super) fn pad_step_release(&mut self) {
        // A tap on a hit takes it away; one dragged up or down stays, as hard as it was let go.
        if let Some(k) = self.pads.stroke.take().filter(|k| !k.on && k.way.is_none()) {
            self.pad_step_set(k.pad, k.step, 0);
        }
    }

    /// Row `n` of [`Menu::Fill`] done to the chosen pad's steps.
    pub(super) fn fill_pad(&mut self, n: usize) {
        let i = self.pads.chosen;
        let Some(key) = self.kit().map(|k| k.key_of(i)) else { return };
        let Some(pat) = self.project.patterns.get(self.pattern) else { return };
        let len = long(pat, self.channel);
        self.edit();
        match n {
            3 | 4 => {
                let (later, all) = (n == 4, len * STEP);
                let by = if later { STEP } else { all - STEP };
                // Where hits start past its steps the pattern is as long as they are heard, so it may have them all.
                if let Some(pat) = self.project.patterns.get_mut(self.pattern).filter(|p| p.len < len) {
                    pat.resize(len);
                }
                if let Some(notes) = self.notes() {
                    for n in notes.iter_mut().filter(|n| n.pitch == key && n.at < all) {
                        let over = n.at + n.len > all;
                        n.at = (n.at + by) % all;
                        // One that comes to ring on past the end would make the pattern longer.
                        n.len = if over { n.len } else { n.len.min(all - n.at) };
                    }
                }
                return self.rack_turned(key, later, len);
            }
            7 => {
                let first = self.project.channels[self.channel].step_key();
                self.rack_wiped(first);
                self.notes().into_iter().for_each(Vec::clear);
                return;
            }
            _ => self.wipe_key(key),
        }
        self.pads.seed = self.pads.seed.wrapping_add(1);
        let mut noise = djsugar_studio::dsp::Noise::seeded(self.pads.seed);
        let Some(notes) = self.notes() else { return };
        match n {
            0..=2 => notes.extend((0..len).step_by(2 << n).map(|at| Note::new(at * STEP, STEP, key, HARD))),
            5 => {
                for at in 0..len {
                    // Hits fall on the beat more than between.
                    let likely = [0.7, 0.2, 0.45, 0.2][at as usize % 4];
                    if noise.white() * 0.5 + 0.5 < likely {
                        let vel = 70 + ((noise.white() * 0.5 + 0.5) * 50.0) as u8;
                        notes.push(Note::new(at * STEP, STEP, key, vel));
                    }
                }
            }
            _ => {}
        }
    }

    /// Every hit of `key` in the pattern taken away, the rack's too.
    fn wipe_key(&mut self, key: u8) {
        self.rack_wiped(key);
        if let Some(notes) = self.notes() {
            notes.retain(|n| n.pitch != key);
        }
    }

    /// Beat `n` of the ready ones on the pads for its kick, snare, hat and clap, over what they had.
    pub(super) fn beat_on_pads(&mut self, s: &mut State, n: usize) {
        let Some((name, rows)) = BEATS.get(n) else { return };
        let Some(kit) = self.kit() else { return };
        let there = |key: u8| {
            let i = Kit::pad_of(key)?;
            kit.pads.get(i).filter(|p| !p.layers.is_empty())?;
            Some(kit.key_of(i))
        };
        let keys = BEAT_KEYS.map(there);
        if keys.iter().all(Option::is_none) {
            return say(s, "These pads have no kick, snare or hat: a ready kit has them all".into());
        }
        let Some(len) = self.project.patterns.get(self.pattern).map(|p| long(p, self.channel)) else { return };
        self.edit();
        keys.iter().flatten().for_each(|k| self.wipe_key(*k));
        let Some(notes) = self.notes() else { return };
        for (row, key) in rows.iter().zip(keys).filter_map(|(r, k)| Some((r, k?))) {
            let hits = (0..len).map(|at| (at, row[at as usize % 16])).filter(|h| h.1 > 0);
            notes.extend(hits.map(|(at, vel)| Note::new(at * STEP, STEP, key, vel)));
        }
        say(s, format!("{name} is on the pads"));
    }

    /// The steps in `r`: a row for every pad with a sound where they fit, else the chosen pad's alone.
    pub(super) fn pad_steps_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let Some(pat) = self.project.patterns.get(self.pattern) else { return };
        let (len, name) = (heard(pat, self.channel), pat.name.clone());
        let pages = self.step_pages();
        self.pads.step_page = self.pads.step_page.min(pages - 1);
        let bar = format!("Bar {} of {pages}", self.pads.step_page + 1);
        let mut items = vec![("Beats", false, Pd::Menu(Menu::Beat)), ("Fill", false, Pd::Menu(Menu::Fill))];
        if pages > 1 {
            items.push((&bar, false, Pd::StepPage));
        }
        let y = r.y + tools(p, s, Rect::new(r.x, r.y, r.w * 0.6, TOOL), &items) + S1;
        let chosen = self.pads.chosen;
        let own = self.kit().and_then(|k| k.pads.get(chosen)).map_or_else(String::new, |q| q.name.clone());
        let words = format!("{own} in {name}");
        let w = p.text_width(LABEL, &words).min(r.w * 0.38);
        p.text_in(r.x + r.w - w, r.y + TOOL * 0.5 + 4.0, w + 1.0, LABEL, &words);
        let body = Rect::new(r.x, y, r.w, r.y + r.h - y);
        let grid = body.w - NAMES >= BANK as f32 * LEAST && body.h >= 3.0 * TOUCH;
        if grid { self.step_rows(p, s, body, len) } else { self.step_pads(p, s, body, len) }
    }

    /// The chosen pad's sixteen steps in two rows of eight.
    fn step_pads(&mut self, p: &mut Painter, s: &mut State, r: Rect, len: u32) {
        let (i, page) = (self.pads.chosen, self.pads.step_page);
        let h = ((r.h - GAP) * 0.5).clamp(TOUCH, 84.0);
        self.pads.laid = Laid { r: Rect::new(r.x, r.y, r.w + GAP, 2.0 * (h + GAP)), across: 8, down: 2 };
        let w = (r.w + GAP) / 8.0;
        let (vels, hue) = (self.struck(page)[usize::from(self.pad_key() & 127)], self.pad_hue(i));
        for col in 0..BANK as u32 {
            let b = Rect::new(r.x + (col % 8) as f32 * w, r.y + (col / 8) as f32 * (h + GAP), w - GAP, h);
            let step = (page * BANK as u32 + col, len, vels[col as usize]);
            self.pad_step_draw(p, s, b, step, hue, Pd::Step(col as u8));
        }
    }

    /// A row of sixteen steps for every pad with a sound, scrolled when there are more than fit.
    fn step_rows(&mut self, p: &mut Painter, s: &mut State, r: Rect, len: u32) {
        let Some(k) = self.kit() else { return };
        let rows: Vec<usize> = (0..k.pads.len()).filter(|&i| !k.pads[i].layers.is_empty()).collect();
        let fit = ((r.h / TOUCH) as usize).max(1);
        let h = (r.h / rows.len().clamp(1, fit) as f32).min(64.0);
        self.pads.step_box = r;
        let most = rows.len().saturating_sub(fit) as f32 * h;
        self.pads.step_scroll = self.pads.step_scroll.clamp(0.0, most);
        let first = (self.pads.step_scroll / h).round() as usize;
        let cells = Rect::new(r.x + NAMES, r.y, r.w - NAMES + GAP, h);
        self.pads.laid = Laid { r: cells, across: BANK as u32, down: 1 };
        let w = cells.w / BANK as f32;
        let struck = self.struck(self.pads.step_page);
        for (n, &i) in rows.iter().enumerate().skip(first).take(fit) {
            let y = r.y + (n - first) as f32 * h;
            let hue = self.pad_hue(i);
            let t = Target::Create(Cr::Pads(Pd::Row(i as u8)));
            let name = Rect::new(r.x, y, NAMES - S2, h - GAP);
            kit::row(p, s, name, i == self.pads.chosen, t);
            p.rect(name.x + S2, name.y + name.h * 0.5 - 3.0, 6.0, 6.0, 3.0, hue);
            let ink = if self.pad_silent(i) { kit::TEXT3 } else { kit::TEXT };
            let word = self.kit().and_then(|k| k.pads.get(i)).map_or_else(String::new, |q| q.name.clone());
            let st = Style { colour: ink, ..LABEL };
            p.text_in(name.x + S2 + S3, name.y + name.h * 0.5 + 4.0, name.w - S2 - S3 - S1, st, &word);
            hit(s, name, t);
            let vels = struck[usize::from(self.kit().map_or(0, |k| k.key_of(i)) & 127)];
            for col in 0..BANK as u32 {
                let b = Rect::new(cells.x + col as f32 * w, y, w - GAP, h - GAP);
                let step = (self.pads.step_page * BANK as u32 + col, len, vels[col as usize]);
                self.pad_step_draw(p, s, b, step, hue, Pd::Cell(i as u8, col as u8));
            }
        }
    }

    /// Step `at` of `len`, struck as hard as `vel`, drawn in `b`.
    fn pad_step_draw(&self, p: &mut Painter, s: &mut State, b: Rect, (at, len, vel): (u32, u32, u8), hue: u32, t: Pd) {
        if at >= len {
            return;
        }
        let now = self.playhead().is_some_and(|t| !self.song && t as u32 == at);
        look::pad(p, b, vel, hue, at as usize / 4, now);
        hit(s, b, Target::Create(Cr::Pads(t)));
    }
}
