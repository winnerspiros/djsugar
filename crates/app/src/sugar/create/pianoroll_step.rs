//! Step input: notes put in one step after another at the marker while nothing plays, from a MIDI keyboard, the
//! computer's keys or the keys on the screen. Keys held together are one chord, and the marker goes on as the last
//! of them is let go. While the song plays and records, the same keys are played into it in time.

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::kit::{self, Look, S1, S2, S3, TOUCH};
use super::pianoroll::{Pr, Roll};
use super::{Cr, Create};
use crate::create::live::Live;
use crate::create::{Note, PPQ, STEP};
use crate::state::{State, Target};
use crate::sugar::fade;

/// The lengths of a step and their ticks.
pub const LENGTHS: [(&str, u32); 7] = [
    ("1/1", PPQ * 4),
    ("1/2", PPQ * 2),
    ("1/4", PPQ),
    ("1/8", PPQ / 2),
    ("1/16", STEP),
    ("1/32", STEP / 2),
    ("1/64", STEP / 4),
];
/// Steps taken back one by one, at most.
const MOST: usize = 256;

/// What a button of step input does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum St {
    /// Step input itself, on or off.
    On,
    Len(u8),
    /// The step half as long again, or two thirds.
    Dot,
    Triplet,
    /// The marker goes on a step with nothing in it; the last chord lasts a step longer; the last step goes.
    Rest,
    Tie,
    Back,
}

/// What a key is held on: the same key on two of them is two fingers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hand {
    Midi,
    Screen,
    /// The letter held.
    Typed(char),
}

/// A step put in: the pattern, where, how long, and its keys on their channels.
#[derive(Clone, Debug, PartialEq)]
struct Made {
    pattern: usize,
    at: u32,
    len: u32,
    keys: Vec<(usize, u8)>,
}

/// Step input as it stands.
#[derive(Debug)]
pub struct Steps {
    pub on: bool,
    pub len: usize,
    pub dot: bool,
    pub triplet: bool,
    /// The keys down.
    down: Vec<(Hand, usize, u8)>,
    /// The steps put in, the last while its keys are held.
    made: Vec<Made>,
    /// Keys being played into the song as it records, by what holds them.
    played: Vec<(Hand, usize, u8)>,
}

impl Default for Steps {
    fn default() -> Self {
        let (down, made, played) = (Vec::new(), Vec::new(), Vec::new());
        Steps { on: false, len: 4, dot: false, triplet: false, down, made, played }
    }
}

impl Steps {
    pub fn ticks(&self) -> u32 {
        let t = LENGTHS[self.len.min(LENGTHS.len() - 1)].1;
        match (self.dot, self.triplet) {
            (true, _) => t * 3 / 2,
            (_, true) => t * 2 / 3,
            _ => t,
        }
    }

    /// Whether `hand` holds a key.
    pub fn holds(&self, hand: Hand) -> bool {
        self.down.iter().chain(&self.played).any(|h| h.0 == hand)
    }

    /// Whether any hand holds `key`.
    pub fn sounds(&self, key: u8) -> bool {
        self.down.iter().chain(&self.played).any(|h| h.2 == key)
    }
}

impl Create {
    /// How long a step put in is: step input's own length, else the snap's.
    fn step_len(&self) -> u32 {
        match (self.roll.steps.on, self.snap_ticks()) {
            (true, _) => self.roll.steps.ticks(),
            (_, 0 | 1) => STEP,
            (_, snap) => snap,
        }
    }

    /// Whether keys played now go into the song in time.
    fn plays_in(&self) -> bool {
        self.recording && self.live.as_ref().is_some_and(Live::playing)
    }

    /// A key goes down on the screen or the computer's keyboard: heard until it is let go, and put in where keys go
    /// now. False when they go nowhere.
    pub(super) fn key_down(&mut self, hand: Hand, keys: &[u8]) -> bool {
        let (channel, vel) = (self.channel, self.roll.last.vel);
        // A letter held repeats itself.
        if self.roll.steps.holds(hand) {
            return true;
        }
        if self.plays_in() {
            for &key in keys {
                if let Some(live) = &self.live {
                    live.stroke(channel, key, vel);
                }
                self.roll.steps.played.push((hand, channel, key));
            }
        } else if self.roll.steps.on {
            keys.iter().for_each(|&key| self.step_down(hand, channel, key, vel));
        } else {
            return false;
        }
        true
    }

    /// What `hand` held is let go.
    pub(super) fn key_up(&mut self, hand: Hand) {
        for (_, channel, key) in self.roll.steps.played.extract_if(.., |h| h.0 == hand) {
            if let Some(live) = &self.live {
                live.stroke(channel, key, 0);
            }
        }
        let down: Vec<_> = self.roll.steps.down.iter().filter(|h| h.0 == hand).copied().collect();
        down.into_iter().for_each(|(hand, channel, key)| self.step_up(hand, channel, key));
    }

    /// A key down puts its note at the marker, in the chord of those already held.
    pub(super) fn step_down(&mut self, hand: Hand, channel: usize, key: u8, vel: u8) {
        if self.roll.steps.down.contains(&(hand, channel, key)) {
            return;
        }
        self.roll_records();
        let (at, len, pattern) = (self.roll.marker, self.step_len(), self.pattern);
        if self.roll.steps.down.is_empty() {
            self.edit();
            let made = &mut self.roll.steps.made;
            if made.len() == MOST {
                made.remove(0);
            }
            made.push(Made { pattern, at, len, keys: Vec::new() });
        }
        self.dirty = true;
        self.roll.steps.down.push((hand, channel, key));
        let Some(step) = self.roll.steps.made.last_mut() else { return };
        step.keys.push((channel, key));
        let (at, len) = (step.at, step.len);
        let Some(notes) = self.project.patterns[self.pattern].notes.get_mut(channel) else { return };
        // Played again over what is there, it is that note as it is played now.
        match notes.iter_mut().find(|n| (n.at, n.pitch, n.carry) == (at, key, false)) {
            Some(n) => (n.len, n.vel) = (len, vel),
            None => notes.push(Note::new(at, len, key, vel)),
        }
        self.roll_recorded();
    }

    /// The last key of a chord let go: on to the next step.
    pub(super) fn step_up(&mut self, hand: Hand, channel: usize, key: u8) {
        let down = &mut self.roll.steps.down;
        let was = down.len();
        down.retain(|h| *h != (hand, channel, key));
        if was > 0 && down.is_empty() {
            let end = self.roll.steps.made.last().map(|m| m.at + m.len);
            self.roll.marker = end.unwrap_or(self.roll.marker);
            self.show_marker();
        }
    }

    /// Every key counts as let go: the song starts, or another view opens.
    pub(super) fn steps_drop(&mut self) {
        if !self.roll.steps.down.is_empty() || !self.roll.steps.played.is_empty() {
            self.roll.still();
        }
        for (_, channel, key) in self.roll.steps.played.drain(..) {
            if let Some(live) = &self.live {
                live.stroke(channel, key, 0);
            }
        }
        while let Some(&(hand, channel, key)) = self.roll.steps.down.first() {
            self.step_up(hand, channel, key);
        }
    }

    pub(super) fn step_do(&mut self, t: St) {
        let steps = &mut self.roll.steps;
        match t {
            St::On => {
                steps.on ^= true;
                self.steps_drop();
                self.roll.steps.made.clear();
            }
            St::Len(n) => steps.len = usize::from(n).min(LENGTHS.len() - 1),
            St::Dot => (steps.dot, steps.triplet) = (!steps.dot, false),
            St::Triplet => (steps.dot, steps.triplet) = (false, !steps.triplet),
            St::Rest if steps.down.is_empty() => {
                self.roll.marker += self.step_len();
                self.show_marker();
            }
            St::Rest => {}
            St::Tie => self.step_tie(),
            St::Back => self.step_back(),
        }
    }

    /// The step the marker stands at the end of, or the one held. One gone away from is not the last any more.
    fn step_last(&mut self) -> Option<&mut Made> {
        let (held, marker, pattern) = (!self.roll.steps.down.is_empty(), self.roll.marker, self.pattern);
        let last = self.roll.steps.made.last_mut();
        last.filter(|m| m.pattern == pattern && (held || m.at + m.len == marker))
    }

    /// The last step, or the chord held, lasts a step longer.
    fn step_tie(&mut self) {
        let (by, held) = (self.step_len(), !self.roll.steps.down.is_empty());
        let Some(m) = self.step_last() else { return };
        m.len += by;
        let m = m.clone();
        self.roll_records();
        self.edit();
        for n in self.step_notes(&m) {
            n.len = m.len;
        }
        if !held {
            self.roll.marker += by;
            self.show_marker();
        }
    }

    /// The last step goes, and the marker back to it; over a rest, or with none left to take back, only the marker.
    fn step_back(&mut self) {
        let last = self.step_last().is_some();
        self.roll.steps.down.clear();
        let Some(m) = self.roll.steps.made.pop_if(|_| last) else {
            self.roll.marker = self.roll.marker.saturating_sub(self.step_len());
            return self.show_marker();
        };
        self.roll_records();
        self.edit();
        for &(channel, key) in &m.keys {
            if let Some(notes) = self.project.patterns[m.pattern].notes.get_mut(channel) {
                notes.retain(|n| (n.at, n.pitch, n.carry) != (m.at, key, false));
            }
        }
        self.roll.marker = m.at;
        self.roll_clamp();
        self.show_marker();
    }

    /// The notes step `m` put in, as far as they are still there.
    fn step_notes<'a>(&'a mut self, m: &'a Made) -> impl Iterator<Item = &'a mut Note> {
        let notes = self.project.patterns[self.pattern].notes.iter_mut().enumerate();
        notes.flat_map(|(c, v)| v.iter_mut().map(move |n| (c, n))).filter_map(|(c, n)| {
            let ours = n.at == m.at && !n.carry && m.keys.contains(&(c, n.pitch));
            ours.then_some(n)
        })
    }

    /// Scrolls the view to the marker when it has gone out of it.
    fn show_marker(&mut self) {
        let g = self.roll.grid;
        let (at, wide) = (self.roll.marker as f32 / STEP as f32, g.r.w / g.px.max(0.1));
        if at < g.x0 || at + 1.0 > g.x0 + wide {
            self.roll.scroll_to(at - wide * 0.25, g.y0);
        }
    }
}

/// The height of step input's bar over the notes in a view `w` wide.
pub fn height(w: f32) -> f32 {
    if w < ONE_ROW { TOUCH * 2.0 } else { TOUCH }
}
const ONE_ROW: f32 = 700.0;

/// The bar: how long a step is, then what is done besides playing keys.
pub fn bar(p: &mut Painter, s: &mut State, steps: &Steps, r: Rect) {
    p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK2);
    p.rect(r.x, r.y + r.h - 1.0, r.w, 1.0, 0.0, kit::INK0);
    let one = r.h < TOUCH * 1.5;
    let lens = LENGTHS.iter().enumerate().map(|(k, l)| (l.0, k == steps.len, St::Len(k as u8)));
    let lens = lens.chain([("Dotted", steps.dot, St::Dot), ("Triplet", steps.triplet, St::Triplet)]);
    let does = [("Rest", false, St::Rest), ("Tie", false, St::Tie), ("Back", false, St::Back), ("Done", false, St::On)];
    let row = |p: &mut Painter, s: &mut State, at: Rect, items: &[(&str, bool, St)]| {
        // Each as wide as its word asks, what is left shared out where the row is full.
        let want = |p: &Painter, l: &str| (p.text_width(kit::LABEL, l) + S3).max(TOUCH);
        let all: f32 = items.iter().map(|i| want(p, i.0) + 2.0).sum();
        let squeeze = (at.w / all).min(1.0);
        let mut x = at.x;
        for (label, on, t) in items {
            let w = want(p, label) * squeeze;
            let look = match t {
                St::On => Look::Main(kit::SUGAR),
                _ if *on => Look::On(kit::SUGAR),
                St::Len(_) | St::Dot | St::Triplet => Look::Quiet,
                _ => Look::Plain,
            };
            kit::button(p, s, Rect::new(x, at.y, w, TOUCH), label, look, Target::Create(Cr::Roll(Pr::Step(*t))));
            x += w + 2.0 * squeeze;
        }
        x
    };
    let lens: Vec<_> = lens.collect();
    let room = Rect::new(r.x + S1, r.y, r.w - S2, TOUCH);
    if one {
        let end = row(p, s, room, &lens);
        p.rect(end + S1, r.y + 16.0, 1.0, 16.0, 0.0, kit::LINE);
        let x = end + S2 + S1;
        row(p, s, Rect::new(x, r.y, (r.x + r.w - S1 - x).max(1.0), TOUCH), &does);
    } else {
        row(p, s, room, &lens);
        row(p, s, Rect::new(room.x, r.y + TOUCH, room.w, TOUCH), &does);
    }
}

/// Where the next step goes, lit under the notes, red while its keys are held.
pub fn draw(p: &mut Painter, roll: &Roll) {
    let steps = &roll.steps;
    if !steps.on {
        return;
    }
    let held = steps.made.last().filter(|_| !steps.down.is_empty());
    let (at, len, ink) = held.map_or((roll.marker, steps.ticks(), kit::SUGAR), |m| (m.at, m.len, kit::REC));
    let (g, r) = (roll.grid, roll.grid.r);
    let (a, b) = (g.x_of(at as f32).max(r.x), g.x_of((at + len) as f32).min(r.x + r.w));
    if b > a {
        p.rect(a, r.y, b - a, r.h, 0.0, fade(ink, 0x0c));
    }
}
