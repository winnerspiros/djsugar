//! The sheet's page of a channel's chord and arpeggio: ready-made ones, the chord on two rows of keys, how it is laid
//! out and struck, the order and the knobs of the run, its pattern drawn step by step, and a picture of what comes out.

use djsugar_studio as studio;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight};

use studio::figure::{Does, HITS, STEPS, Spread, Step, Strum, TONES, TURNS};

use super::rack::{Knob, Leaf, RATES, Rk, of, rate};
use super::{Cr, Create, SMALL, TOUCH, fade, hit, kit, say};
use crate::create::figures::{ARPS, STAMPS, turn_name};
use crate::create::rack::{OWN_KEYS, Run};
use crate::create::{Arp, NAMES, Play, STEP, look};
use crate::state::{State, Target};

/// What a press on the page touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fg {
    /// A list of choices opened or shut, the one before or after taken, or one of them.
    Open(List),
    Next(List, i8),
    Pick(List, u8),
    /// The keys of the chord: a tap puts one in or takes it out.
    Keys,
    /// The chord turned over, spread, with its bass, kept at one height, and the way it is strummed.
    Turn(i8),
    Spread,
    Bass,
    Level,
    Way,
    /// The run starts over with each chord, or keeps the song's time; and goes on when the keys are let go.
    Restart,
    Hold,
    /// The pattern's steps, more or fewer; which part of them is drawn, and they themselves.
    Longer(i8),
    Lane(u8),
    Steps,
    /// What it plays written out as notes; the chord and arpeggio copied, put on another channel, and taken off.
    Write,
    Copy,
    Paste,
    Clear,
}

/// The page's lists of choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    /// Chords and arpeggios ready to use.
    Stamp,
    Ready,
    Shape,
    Order,
}

impl List {
    fn len(self) -> usize {
        match self {
            List::Stamp => STAMPS.len(),
            List::Ready => ARPS.len(),
            List::Shape => Play::CHORDS.len(),
            List::Order => Arp::ALL.len(),
        }
    }

    fn name(self, n: usize) -> &'static str {
        match self {
            List::Stamp => STAMPS[n].name,
            List::Ready => ARPS[n].name,
            List::Shape => Play::CHORDS[n].0,
            List::Order => Arp::ALL[n].name(),
        }
    }

    /// The choice a channel has, if it is one of the list's.
    fn at(self, play: &Play) -> Option<usize> {
        match self {
            List::Stamp => STAMPS.iter().position(|r| r.is_on(play)),
            List::Ready => ARPS.iter().position(|r| r.is_on(play)),
            List::Shape => (play.voicing.own == 0).then_some(usize::from(play.chord)),
            List::Order => Arp::ALL.iter().position(|a| *a == play.arp),
        }
    }

    fn put(self, n: usize, play: &mut Play) {
        match self {
            List::Stamp => STAMPS[n].put(play),
            List::Ready => ARPS[n].put(play),
            List::Shape => (play.chord, play.voicing.own) = (n as u8, 0),
            List::Order => play.arp = Arp::ALL[n],
        }
    }
}

/// What of a step its picture sets.
const LANES: [&str; 5] = ["Level", "Pitch", "Plays", "Slide", "Hits"];
const LEVEL: u8 = 0;
const PITCH: u8 = 1;
const PLAYS: u8 = 2;
const SLIDE: u8 = 3;
/// Steps to a row of the pattern, a row's height, and the keys' and the picture's.
const ROW: usize = 8;
const CELL: f32 = 56.0;
const KEYS: f32 = 104.0;
const PICTURE: f32 = 84.0;
/// The steps of the song the picture of the run shows.
const SHOWN: u32 = 32;
/// The semitones the pitch lane reaches, a drag from its middle to its edge.
const REACH: f32 = 12.0;

/// Part of the pattern held.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grip {
    /// A lane drawn over one row, last at this step, a tapped lane's cells all taking the first one's new value.
    Draw { row: usize, last: usize, to: Step },
}

/// The page's own state.
#[derive(Debug, Default)]
pub struct Bench {
    open: Option<List>,
    lane: u8,
    /// Where the keys and the pattern's steps were last drawn, whole or under the page's edge.
    keys: Option<Rect>,
    steps: Option<Rect>,
    copied: Option<Play>,
}

/// The page's knobs, turned as the PLAY page's are.
pub const KNOBS: [Knob; 6] = [
    Knob {
        name: "Strum",
        from: 0.0,
        get: |c| c.play.voicing.strum as f32 / STEP as f32,
        set: |c, u| c.play.voicing.strum = of(u, STEP as f32) as u32,
        text: |c| match c.play.voicing.strum {
            0 => "Together".into(),
            n => format!("{:.0}% step", n as f32 / STEP as f32 * 100.0),
        },
    },
    Knob {
        name: "Weight",
        from: 0.0,
        get: |c| (c.play.voicing.tilt + 1.0) * 0.5,
        set: |c, u| c.play.voicing.tilt = u * 2.0 - 1.0,
        text: |c| match (c.play.voicing.tilt * 100.0).round() {
            0.0 => "Even".into(),
            v if v < 0.0 => format!("Low {:.0}%", -v),
            v => format!("High {v:.0}%"),
        },
    },
    Knob {
        name: "Step",
        from: 0.0,
        get: |c| rate(c.play.arp_step) as f32 / (RATES.len() - 1) as f32,
        set: |c, u| c.play.arp_step = RATES[of(u, (RATES.len() - 1) as f32) as usize].1,
        text: |c| RATES[rate(c.play.arp_step)].0.into(),
    },
    Knob {
        name: "Octaves",
        from: 0.0,
        get: |c| f32::from(c.play.octaves.max(1) - 1) / 3.0,
        set: |c, u| c.play.octaves = 1 + of(u, 3.0) as u8,
        text: |c| format!("{}", c.play.octaves.max(1)),
    },
    Knob {
        name: "Repeats",
        from: 0.0,
        get: |c| f32::from(c.play.run.repeats.max(1) - 1) / f32::from(Run::REPEATS - 1),
        set: |c, u| c.play.run.repeats = 1 + of(u, f32::from(Run::REPEATS - 1)) as u8,
        text: |c| format!("{}x", c.play.run.repeats),
    },
    Knob {
        name: "Gate",
        from: 0.0,
        get: |c| (f32::from(c.play.run.gate) - 5.0) / 195.0,
        set: |c, u| c.play.run.gate = 5 + of(u, 195.0) as u8,
        text: |c| format!("{}%", c.play.run.gate),
    },
];
/// Which of [`KNOBS`] are the chord's; the rest are the arpeggio's.
const OF_CHORD: usize = 2;

/// The keys of an octave as two rows a finger can tell apart: each white key a seventh of the width, the black ones
/// between them in the upper half.
fn key_at(r: Rect, x: f32, y: f32) -> u8 {
    let half = r.h * 0.5;
    // The upper octave above.
    let up = y < r.y + half;
    let (u, v) = (((x - r.x) / r.w * 7.0).clamp(0.0, 6.99), y - if up { r.y } else { r.y + half });
    let black = [(1, 1.0), (3, 2.0), (6, 4.0), (8, 5.0), (10, 6.0)];
    let near = black.iter().find(|b| v < half * 0.55 && (u - b.1).abs() < 0.32);
    let key = near.map_or([0, 2, 4, 5, 7, 9, 11][u as usize], |b| b.0);
    key + if up { 12 } else { 0 }
}

/// Where key `k` of the two octaves is drawn.
fn key_rect(r: Rect, k: u8) -> Rect {
    let (half, w) = (r.h * 0.5, r.w / 7.0);
    let y = if k < 12 { r.y + half } else { r.y };
    let (at, black) = [
        (0.0, false),
        (1.0, true),
        (1.0, false),
        (2.0, true),
        (2.0, false),
        (3.0, false),
        (4.0, true),
        (4.0, false),
        (5.0, true),
        (5.0, false),
        (6.0, true),
        (6.0, false),
    ][usize::from(k % 12)];
    match black {
        true => Rect::new(r.x + at * w - w * 0.3, y + 2.0, w * 0.6, half * 0.52),
        false => Rect::new(r.x + at * w + 1.0, y + 2.0, w - 2.0, half - 4.0),
    }
}

impl Create {
    fn play_of(&mut self) -> &mut Play {
        &mut self.project.channels[self.channel].play
    }

    /// The semitones of the open channel's chord as the song's key note plays it.
    fn chord_keys(&self) -> Vec<i32> {
        let p = &self.project;
        p.channels[self.channel].play.chord_over(p.root % 12, p.root, p.scale)
    }

    /// The chord's keys with the one touched put in or taken out.
    fn keys_touched(&self) -> Option<u32> {
        let r = self.rack.arp.keys?;
        let shape = self.chord_keys();
        let own = shape.iter().filter(|k| (0..i32::from(OWN_KEYS)).contains(k)).fold(0u32, |m, k| m | 1 << k);
        Some(own ^ 1 << key_at(r, self.tap.0, self.tap.1))
    }

    /// A press on the page; what it holds, if anything.
    pub(super) fn figure_press(&mut self, s: &mut State, t: Fg) -> Option<Grip> {
        let c = self.channel;
        match t {
            Fg::Open(l) => {
                let open = &mut self.rack.arp.open;
                *open = if *open == Some(l) { None } else { Some(l) };
                return None;
            }
            Fg::Lane(n) => {
                self.rack.arp.lane = n % LANES.len() as u8;
                return None;
            }
            Fg::Copy => {
                self.rack.arp.copied = Some(self.project.channels[c].play);
                say(s, format!("Copied the chord and arpeggio of {}", self.project.channels[c].name));
                return None;
            }
            Fg::Paste if self.rack.arp.copied.is_none() => {
                say(s, "Copy a channel's chord and arpeggio first".into());
                return None;
            }
            Fg::Write => return self.write_out(s),
            Fg::Keys => {
                let own = self.keys_touched()?;
                if own.count_ones() as usize >= TONES {
                    say(s, format!("A chord has {} keys at most", TONES - 1));
                    return None;
                }
                self.edit();
                let play = self.play_of();
                // Down to its own key it is no chord.
                (play.chord, play.voicing.own) = (0, if own == 1 { 0 } else { own });
            }
            _ => self.edit(),
        }
        match t {
            Fg::Next(l, by) => {
                let n = l.len() as i32;
                let at = l.at(self.play_of()).map_or(if by > 0 { -1 } else { n }, |i| i as i32);
                l.put((at + i32::from(by)).rem_euclid(n) as usize, self.play_of());
            }
            Fg::Pick(l, n) => {
                l.put(usize::from(n) % l.len(), self.play_of());
                self.rack.arp.open = None;
            }
            Fg::Turn(by) => {
                let lay = &mut self.play_of().voicing.lay;
                (lay.turn, lay.level) = ((lay.turn + by).clamp(-TURNS, TURNS), false);
            }
            Fg::Spread => {
                let lay = &mut self.play_of().voicing.lay;
                let at = Spread::ALL.iter().position(|x| *x == lay.spread).unwrap_or(0);
                lay.spread = Spread::ALL[(at + 1) % Spread::ALL.len()];
            }
            Fg::Bass => self.play_of().voicing.lay.bass ^= true,
            Fg::Level => self.play_of().voicing.lay.level ^= true,
            Fg::Way => {
                let v = &mut self.play_of().voicing;
                let at = Strum::ALL.iter().position(|x| *x == v.way).unwrap_or(0);
                v.way = Strum::ALL[(at + 1) % Strum::ALL.len()];
                // Struck at once it has no way to go.
                v.strum = v.strum.max(1);
            }
            Fg::Restart => self.play_of().run.restart ^= true,
            Fg::Hold => self.play_of().run.hold ^= true,
            Fg::Longer(by) => {
                let run = &mut self.play_of().run;
                let was = usize::from(run.count);
                run.count = run.count.saturating_add_signed(by).min(STEPS as u8);
                // What comes in is what was there before the pattern: a plain step, or the row before again.
                for k in was..usize::from(run.count) {
                    run.steps[k] = if was >= ROW { run.steps[k - ROW] } else { Step::PLAIN };
                }
            }
            Fg::Steps => return self.steps_press(),
            Fg::Paste => {
                if let Some(from) = self.rack.arp.copied {
                    from.figure_onto(self.play_of());
                }
            }
            Fg::Clear => Play::default().figure_onto(self.play_of()),
            _ => {}
        }
        // A list gone through is heard as it goes.
        if matches!(t, Fg::Next(..) | Fg::Pick(..) | Fg::Keys | Fg::Turn(_) | Fg::Spread | Fg::Bass) {
            self.start(s);
            self.audition();
        }
        None
    }

    /// The pattern's step and row under a point.
    fn step_at(&self, r: Rect, (x, y): (f32, f32)) -> (usize, usize) {
        let rows = usize::from(self.project.channels[self.channel].play.run.count).div_ceil(ROW).max(1);
        let along = ((x - r.x) / r.w * ROW as f32).clamp(0.0, ROW as f32 - 1.0) as usize;
        (along, (((y - r.y) / CELL).max(0.0) as usize).min(rows - 1))
    }

    fn steps_press(&mut self) -> Option<Grip> {
        let r = self.rack.arp.steps?;
        let (along, row) = self.step_at(r, self.tap);
        let k = row * ROW + along;
        let run = &mut self.play_of().run;
        if k >= usize::from(run.count) {
            return None;
        }
        let lane = self.rack.arp.lane;
        let step = &mut self.play_of().run.steps[k];
        match lane {
            PLAYS => {
                let at = Does::ALL.iter().position(|d| *d == step.does).unwrap_or(0);
                step.does = Does::ALL[(at + 1) % Does::ALL.len()];
            }
            SLIDE => step.glide ^= true,
            LEVEL | PITCH => {}
            _ => step.hits = step.hits % HITS + 1,
        }
        let to = *step;
        self.figure_drag(Grip::Draw { row, last: k, to }, self.tap);
        Some(Grip::Draw { row, last: k, to })
    }

    /// A drag over the pattern: every step passed takes the height of the finger, or the first one's new value.
    /// Gives the grip as it is now.
    pub(super) fn figure_drag(&mut self, grip: Grip, (x, y): (f32, f32)) -> Grip {
        let Grip::Draw { row, last, to } = grip;
        let Some(r) = self.rack.arp.steps else { return grip };
        let (lane, top) = (self.rack.arp.lane, r.y + row as f32 * CELL);
        let up = (1.0 - (y - top - 6.0) / (CELL - 12.0)).clamp(0.0, 1.0);
        let along = self.step_at(r, (x, y)).0;
        let run = &mut self.play_of().run;
        let k = (row * ROW + along).min(usize::from(run.count).max(1) - 1);
        // The one it came from keeps what it was given.
        let passed = if k > last { last + 1..k + 1 } else { k..last.max(k + 1) };
        for step in &mut run.steps[passed] {
            match lane {
                LEVEL => step.level = (up * 100.0).round().max(1.0) as u8,
                PITCH => step.shift = ((up * 2.0 - 1.0) * REACH).round() as i8,
                PLAYS => step.does = to.does,
                SLIDE => step.glide = to.glide,
                _ => step.hits = to.hits,
            }
        }
        Grip::Draw { row, last: k, to }
    }

    /// What the chord and arpeggio play, written as the channel's notes in every pattern it plays in, and they
    /// themselves taken off: it sounds as it did, and each note can be moved.
    fn write_out(&mut self, s: &mut State) -> Option<Grip> {
        let c = self.channel;
        let ch = &self.project.channels[c];
        if !ch.pitched() {
            say(s, "A drum's steps are not notes".into());
            return None;
        }
        if ch.play.arp == Arp::Off && !ch.play.chorded() {
            say(s, "There is no chord or arpeggio to write out".into());
            return None;
        }
        // What one of two layered channels makes of the notes cannot be written into the other's.
        if !ch.layers.is_empty() || self.project.channels.iter().any(|o| o.layers.contains(&c)) {
            say(s, "It shares notes with another channel: take that off on the Play page first".into());
            return None;
        }
        // The studio knows how long its sample rings.
        self.start(s);
        self.edit();
        let ring = self.live.as_ref().and_then(|l| l.ring(c));
        let count = self.project.figure_to_notes(c, ring);
        Play::default().figure_onto(self.play_of());
        say(s, format!("{count} notes written; open them in Piano"));
        None
    }

    pub(super) fn arp_page(&mut self, p: &mut Painter, s: &mut State, f: &mut Leaf) {
        let (c, tint) = (self.channel, self.tint(self.channel));
        let fg = |t| Cr::Rack(Rk::Figure(t));
        let play = self.project.channels[c].play;
        let pitched = self.project.channels[c].pitched();
        f.title(p, &self.project.channels[c].name);
        self.run_picture(p, f, tint);
        if pitched {
            f.title(p, "Chord on every key");
            self.list(p, s, f, List::Stamp, "Ready-made");
            self.list(p, s, f, List::Shape, "Own keys");
            let w = f.width();
            self.rack.arp.keys = f.place(w, KEYS);
            if let Some(r) = self.rack.arp.keys {
                self.chord_picture(p, r, tint);
                hit(s, r, Target::Create(fg(Fg::Keys)));
            }
            f.line();
            f.chip(p, s, "-", false, fg(Fg::Turn(-1)));
            let lay = play.voicing.lay;
            let turned = if lay.level { "Turned to fit".to_owned() } else { turn_name(lay.turn) };
            f.word(p, &turned, 116.0);
            f.chip(p, s, "+", false, fg(Fg::Turn(1)));
            f.chip(p, s, "Same height", lay.level, fg(Fg::Level));
            f.chip(p, s, lay.spread.name(), lay.spread != Spread::Close, fg(Fg::Spread));
            f.chip(p, s, "Bass", lay.bass, fg(Fg::Bass));
            let way = format!("Strum {}", play.voicing.way.name().to_lowercase());
            f.chip(p, s, &way, play.voicing.strum > 0, fg(Fg::Way));
            f.line();
            self.knobs(p, s, f, 0..OF_CHORD);
        }
        f.title(p, "Arpeggio");
        self.list(p, s, f, List::Ready, "Ready-made");
        self.list(p, s, f, List::Order, "Off");
        self.knobs(p, s, f, OF_CHORD..KNOBS.len());
        f.line();
        f.chip(p, s, "Start over each chord", play.run.restart, fg(Fg::Restart));
        f.chip(p, s, "Hold keys", play.run.hold, fg(Fg::Hold));
        f.title(p, "Its pattern, step by step");
        f.chip(p, s, "-", false, fg(Fg::Longer(-1)));
        let long = match play.run.count {
            0 => "Every step".to_owned(),
            1 => "1 step".to_owned(),
            n => format!("{n} steps"),
        };
        f.word(p, &long, 84.0);
        f.chip(p, s, "+", false, fg(Fg::Longer(1)));
        f.chip(p, s, "Add 8", false, fg(Fg::Longer(ROW as i8)));
        f.line();
        self.rack.arp.steps = None;
        if play.run.count > 0 {
            let lane = usize::from(self.rack.arp.lane);
            if let Some(b) = f.place(f.width(), TOUCH) {
                kit::tabs(p, s, b, &LANES, (lane, lane as f32), |n| Target::Create(fg(Fg::Lane(n as u8))));
            }
            f.line();
            let rows = usize::from(play.run.count).div_ceil(ROW);
            let heard = self.playhead().filter(|_| !self.song);
            let heard = heard.and_then(|at| self.project.arp_step(self.pattern, c, at));
            // Each row is there when it shows whole; the first that does says where the rest are.
            for row in 0..rows {
                let Some(b) = f.place(f.width(), CELL) else { continue };
                f.line();
                self.rack.arp.steps.get_or_insert(Rect::new(b.x, b.y - row as f32 * CELL, b.w, rows as f32 * CELL));
                self.steps_row(p, b, row, heard, tint);
                hit(s, b, Target::Create(fg(Fg::Steps)));
            }
            f.line();
        }
        f.title(p, "All of it");
        if pitched {
            f.chip(p, s, "Write out as notes", false, fg(Fg::Write));
        }
        f.chip(p, s, "Copy", false, fg(Fg::Copy));
        f.chip(p, s, "Paste", self.rack.arp.copied.is_some(), fg(Fg::Paste));
        f.chip(p, s, "Take off", false, fg(Fg::Clear));
    }

    fn knobs(&self, p: &mut Painter, s: &mut State, f: &mut Leaf, which: std::ops::Range<usize>) {
        let ch = &self.project.channels[self.channel];
        for n in which {
            f.knob(p, s, ch, self.tint(self.channel), Rk::ARP + n as u8);
        }
    }

    /// A list of choices folded into the one taken, with the ones before and after beside it; open, all of them under
    /// it. `none` stands for one that is not in the list.
    fn list(&self, p: &mut Painter, s: &mut State, f: &mut Leaf, l: List, none: &str) {
        let play = &self.project.channels[self.channel].play;
        let (at, open) = (l.at(play), self.rack.arp.open == Some(l));
        let fg = |t| Target::Create(Cr::Rack(Rk::Figure(t)));
        f.line();
        let w = f.width() - 2.0 * (TOUCH + kit::S1);
        if let Some(b) = f.place(TOUCH, TOUCH) {
            kit::icon_button(p, s, b, kit::Icon::Left, kit::Look::Plain, fg(Fg::Next(l, -1)));
        }
        if let Some(b) = f.place(w, TOUCH) {
            let on = at.is_some_and(|n| n > 0 || matches!(l, List::Stamp | List::Ready));
            let look = if on { kit::Look::On(kit::SUGAR) } else { kit::Look::Plain };
            let (d, ink) = kit::face(p, s, b, look, fg(Fg::Open(l)));
            kit::centred(
                p,
                d,
                Style { colour: ink, weight: Weight::Semibold, ..kit::BODY },
                at.map_or(none, |n| l.name(n)),
            );
            let (x, y, h) = (d.x + d.w - 18.0, d.y + d.h * 0.5, if open { -3.0 } else { 3.0 });
            p.tri([(x - 4.0, y - h), (x + 4.0, y - h), (x, y + h)], 0.5, ink);
            hit(s, b, fg(Fg::Open(l)));
        }
        if let Some(b) = f.place(TOUCH, TOUCH) {
            kit::icon_button(p, s, b, kit::Icon::Right, kit::Look::Plain, fg(Fg::Next(l, 1)));
        }
        f.line();
        if open {
            for n in 0..l.len() {
                f.chip(p, s, l.name(n), at == Some(n), Cr::Rack(Rk::Figure(Fg::Pick(l, n as u8))));
            }
            f.line();
        }
    }

    /// The song's key note's chord on two octaves of keys, drawn from C whatever that note is, those in it lit.
    fn chord_picture(&self, p: &mut Painter, r: Rect, tint: u32) {
        let on = self.chord_keys();
        for black in [false, true] {
            for k in (0..OWN_KEYS).filter(|k| look::black(*k) == black) {
                let b = key_rect(r, k);
                let lit = on.contains(&i32::from(k));
                let ground = if black { kit::INK1 } else { kit::INK4 };
                let edge = if black { kit::LINE } else { kit::LINE_SOFT };
                p.outlined(b.x, b.y, b.w, b.h, kit::R1, if lit { tint } else { ground }, 1.0, edge);
                if lit || k == 0 || k == 12 {
                    let ink = if lit { kit::ON_ACCENT } else { kit::TEXT2 };
                    let name = NAMES[usize::from(k % 12)];
                    let at = Rect::new(b.x, b.y + b.h - 18.0, b.w, 16.0);
                    kit::centred(p, at, Style { colour: ink, ..kit::CAPTION }, name);
                }
            }
        }
    }

    /// What comes out of one chord held for two bars at most: each note where it starts, as long as it sounds, as strong as it
    /// is loud. The chord is the channel's own on the song's key, or a plain triad there when it makes none.
    fn run_picture(&self, p: &mut Painter, f: &mut Leaf, tint: u32) {
        let Some(r) = f.place(f.width(), PICTURE) else { return };
        f.line();
        kit::well(p, r);
        let project = &self.project;
        let ch = &project.channels[self.channel];
        let figure = ch.play.figure((project.root, project.scale), 0.0, ch.pitched());
        // A quick run is shown closer, so that its notes can be told apart.
        let shown = (SHOWN * STEP).min(ch.play.arp_step * 64).next_multiple_of(4 * STEP);
        let long = i64::from(shown) * crate::create::render::TICK;
        let minor = crate::create::SCALES[project.scale.min(crate::create::SCALES.len() - 1)].1.contains(&3);
        let given: &[u8] = if ch.play.chorded() || !ch.pitched() { &[0] } else { &[0, if minor { 3 } else { 4 }, 7] };
        let given =
            given.iter().map(|k| (studio::Note::new(0, long, 48 + project.root % 12 + k, 1.0), false)).collect();
        let notes = figure.play(given);
        let height = |n: &studio::Note| f32::from(n.key) + n.bend;
        let (lo, hi) = notes.iter().map(|n| height(&n.0)).fold((f32::MAX, f32::MIN), |(a, b), k| (a.min(k), b.max(k)));
        let rows = (hi - lo + 1.0).max(12.0);
        let (lo, h) = ((hi + lo) * 0.5 - rows * 0.5 + 0.5, ((r.h - 12.0) / rows).min(8.0));
        let mid = r.y + r.h * 0.5;
        let beats = shown / (4 * STEP);
        for beat in 1..beats {
            let x = r.x + r.w * beat as f32 / beats as f32;
            p.rect(x, r.y + 1.0, 1.0, r.h - 2.0, 0.0, if beat % 4 == 0 { look::BAR } else { look::BEAT });
        }
        for (n, slide) in &notes {
            let x = |t: i64| r.x + 2.0 + (r.w - 4.0) * (t as f32 / long as f32).min(1.0);
            let y = mid - (height(n) - lo - rows * 0.5 + 0.5) * h;
            let (a, z) = (x(n.start), x(n.start + n.len));
            let ink = look::mix(kit::INK1, tint, 0.3 + 0.7 * n.velocity);
            p.rect(a, y - h * 0.5, (z - a - 1.0).max(2.0), (h - 1.0).max(3.0), 1.5, ink);
            if *slide {
                p.rect(a - 1.0, y - h * 0.5 - 1.0, 2.0, h + 1.0, 1.0, look::HEAD);
            }
        }
        if ch.play.arp == Arp::Off && !ch.play.chorded() {
            let hint = "The keys as they are: pick a chord or an arpeggio";
            kit::centred(p, Rect::new(r.x, r.y + r.h - 20.0, r.w, 16.0), SMALL, hint);
        }
    }

    /// A row of the pattern: each step's level as its height, what it does, its pitch and its strikes, and a glow
    /// on the one heard.
    fn steps_row(&self, p: &mut Painter, r: Rect, row: usize, heard: Option<usize>, tint: u32) {
        let run = &self.project.channels[self.channel].play.run;
        let (w, lane) = (r.w / ROW as f32, self.rack.arp.lane);
        for (i, step) in run.steps().iter().skip(row * ROW).take(ROW).enumerate() {
            let b = Rect::new(r.x + i as f32 * w + 1.5, r.y + 2.0, w - 3.0, r.h - 4.0);
            let ground = if (i / 4) % 2 == 0 { kit::INK3 } else { look::SIXTEENTH };
            // The one heard glows, as a step of the rack does.
            let now = heard == Some(row * ROW + i);
            if now {
                p.glow(b.x, b.y, b.w, b.h, kit::R1, 10.0, fade(tint, 0x90));
            }
            p.rect(b.x, b.y, b.w, b.h, kit::R1, look::mix(ground, look::HEAD, if now { 0.2 } else { 0.0 }));
            match step.does {
                Does::Rest => {
                    p.rect(b.x + b.w * 0.5 - 6.0, b.y + b.h * 0.5 - 1.0, 12.0, 2.0, 1.0, kit::TEXT3);
                    continue;
                }
                // Joined to the step before.
                Does::Tie => {
                    let x = if i == 0 { b.x } else { b.x - 3.0 };
                    p.rect(x, b.y + b.h * 0.5 - 4.0, b.x + b.w - x, 8.0, 0.0, look::mix(kit::INK2, tint, 0.6));
                    continue;
                }
                Does::Play | Does::Chord => {}
            }
            let (hits, level) = (usize::from(step.hits.max(1)), f32::from(step.level) / 100.0);
            let cw = (b.w - (hits - 1) as f32 * 2.0) / hits as f32;
            let full = b.h;
            let ink = look::mix(kit::INK2, tint, if lane == LEVEL { 0.45 + 0.55 * level } else { 0.4 });
            let ink = look::mix(ink, look::HEAD, if now { 0.45 } else { 0.0 });
            for n in 0..hits {
                let x = b.x + n as f32 * (cw + 2.0);
                let h = (full * level).max(4.0);
                if step.does == Does::Chord {
                    // Three on top of one another.
                    let part = h / 3.0;
                    (0..3).for_each(|k| p.rect(x, b.y + b.h - h + k as f32 * part, cw, part - 2.0, 2.0, ink));
                } else {
                    p.rect(x, b.y + b.h - h, cw, h, kit::R1.min(cw * 0.3), ink);
                }
            }
            // Dark on the bright bars, light on the ground over a low one.
            let over = |up: f32| if lane == LEVEL && level > up { kit::ON_ACCENT } else { kit::TEXT };
            if step.glide {
                p.line((b.x + 3.0, b.y + 14.0), (b.x + 11.0, b.y + 5.0), 2.0, over(0.85));
            }
            let said = match lane {
                LEVEL => format!("{}", step.level),
                PITCH => format!("{:+}", step.shift),
                PLAYS => step.does.name().to_owned(),
                SLIDE => if step.glide { "Slide" } else { "" }.to_owned(),
                _ => format!("{}x", step.hits),
            };
            if lane == PITCH {
                let y =
                    b.y + b.h * (0.5 - f32::from(step.shift) / (2.0 * REACH.max(f32::from(step.shift.abs()))) * 0.8);
                p.rect(b.x + 2.0, y - 1.5, b.w - 4.0, 3.0, 1.5, look::HEAD);
            } else if step.shift != 0 {
                let at = Rect::new(b.x, b.y + 2.0, b.w, 14.0);
                kit::centred(p, at, Style { colour: over(0.85), ..kit::CAPTION }, &format!("{:+}", step.shift));
            }
            kit::centred(
                p,
                Rect::new(b.x, b.y + b.h - 17.0, b.w, 14.0),
                Style { colour: over(0.2), ..kit::CAPTION },
                &said,
            );
        }
    }
}

impl Play {
    /// Puts its chord and arpeggio on `to`, leaving the rest of how that plays.
    fn figure_onto(&self, to: &mut Play) {
        let f = *self;
        *to = Play {
            arp: f.arp,
            arp_step: f.arp_step,
            octaves: f.octaves,
            chord: f.chord,
            voicing: f.voicing,
            run: f.run,
            ..*to
        };
    }
}

#[cfg(test)]
mod tests {
    use super::super::rack::Page;
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::Note;
    use crate::state::View;

    const DESK: (f32, f32) = (1600.0, 1000.0);
    const PHONE: (f32, f32) = (890.0, 411.0);

    fn state((w, h): (f32, f32)) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.channel = 4;
        s.create.rack_open(Page::Arp);
        paint_at(&mut s, w, h);
        s
    }

    /// `t` found on the page, scrolled to when it lies past the edge.
    fn find(s: &mut State, size: (f32, f32), t: Cr) -> Rect {
        s.create.rack.show_from(0.0);
        for n in 0..60 {
            paint_at(s, size.0, size.1);
            if let Some(r) = s.rect_of(Target::Create(t)) {
                return r;
            }
            s.create.rack.show_from(n as f32 * 40.0);
        }
        panic!("{t:?} is on the page");
    }

    fn drag(s: &mut State, from: (f32, f32), to: &[(f32, f32)]) {
        s.pointer_down(1, from.0, from.1);
        to.iter().for_each(|p| s.pointer_move(1, p.0, p.1));
        s.pointer_up(1, to.last().unwrap_or(&from).1);
    }

    fn tap(s: &mut State, size: (f32, f32), t: Fg) {
        let r = find(s, size, Cr::Rack(Rk::Figure(t)));
        drag(s, (r.x + r.w * 0.5, r.y + r.h * 0.5), &[]);
        paint_at(s, size.0, size.1);
    }

    fn play(s: &State) -> Play {
        s.create.project.channels[4].play
    }

    #[test]
    fn a_ready_made_chord_and_arpeggio_are_picked_from_their_lists_and_heard() {
        for size in [PHONE, DESK] {
            let mut s = state(size);
            tap(&mut s, size, Fg::Open(List::Stamp));
            tap(&mut s, size, Fg::Pick(List::Stamp, 1));
            assert!(STAMPS[1].is_on(&play(&s)) && s.create.rack.arp.open.is_none(), "{size:?}");
            tap(&mut s, size, Fg::Next(List::Ready, 1));
            assert!(ARPS[0].is_on(&play(&s)));
            tap(&mut s, size, Fg::Next(List::Ready, -1));
            assert!(ARPS[ARPS.len() - 1].is_on(&play(&s)), "round to the last");
            tap(&mut s, size, Fg::Next(List::Order, 1));
            assert_eq!(play(&s).arp, Arp::Down);
            assert!(STAMPS[1].is_on(&play(&s)), "the chord stays");
            s.create_press(Cr::Undo, (0.0, 0.0));
            assert!(ARPS[ARPS.len() - 1].is_on(&play(&s)));
            tap(&mut s, size, Fg::Copy);
            tap(&mut s, size, Fg::Clear);
            assert_eq!(play(&s), Play::default());
            tap(&mut s, size, Fg::Paste);
            assert!(STAMPS[1].is_on(&play(&s)) && ARPS[ARPS.len() - 1].is_on(&play(&s)));
        }
    }

    #[test]
    fn the_keys_make_a_chord_of_ones_own() {
        for size in [PHONE, DESK] {
            let mut s = state(size);
            let press = |s: &mut State, k: u8| {
                let r = find(s, size, Cr::Rack(Rk::Figure(Fg::Keys)));
                let b = key_rect(r, k);
                assert!(b.w >= 30.0, "{b:?}");
                drag(s, (b.x + b.w * 0.5, b.y + b.h * if look::black(k) { 0.4 } else { 0.85 }), &[]);
            };
            for k in 0..OWN_KEYS {
                press(&mut s, k);
                let on = play(&s).voicing.own;
                assert_eq!(on, if k == 0 { 0 } else { 1 | 1 << k } & !u32::from(k == 0), "key {k}");
                if k > 0 {
                    press(&mut s, k);
                    assert_eq!(play(&s).voicing.own, 0, "and out again");
                }
            }
            // An eighth key would not sound: it is not put in.
            (0..7).for_each(|k| press(&mut s, k + 1));
            assert_eq!(play(&s).voicing.own, 0b111_1111);
            s.create.project.channels[4].play.voicing.own = 0;
            // From a chord by name, the keys change that one.
            s.create.project.channels[4].play.chord = 4;
            press(&mut s, 10);
            assert_eq!((play(&s).chord, play(&s).chord_over(60, 0, 0)), (0, vec![0, 4, 7, 10]));
            for t in [Fg::Turn(1), Fg::Spread, Fg::Bass, Fg::Way] {
                tap(&mut s, size, t);
            }
            let v = play(&s).voicing;
            assert_eq!((v.lay.turn, v.lay.spread, v.lay.bass, v.way), (1, Spread::Open, true, Strum::Down));
            assert!(v.strum > 0, "a way to strum it strums it");
            tap(&mut s, size, Fg::Level);
            assert!(play(&s).voicing.lay.level);
        }
    }

    #[test]
    fn the_pattern_is_drawn_step_by_step_in_each_lane() {
        for size in [PHONE, DESK] {
            let mut s = state(size);
            tap(&mut s, size, Fg::Next(List::Order, 1));
            tap(&mut s, size, Fg::Longer(8));
            tap(&mut s, size, Fg::Longer(8));
            tap(&mut s, size, Fg::Longer(-1));
            assert_eq!(play(&s).run.count, 15);
            // Step 9 to 12, on the second row: a slope of levels, then a rest, a slide and three strikes.
            let at = |s: &mut State, k: usize, up: f32| {
                let rows = (0..).find_map(|n| {
                    s.create.rack.show_from(n as f32 * 40.0);
                    paint_at(s, size.0, size.1);
                    let r = s.create.rack.arp.steps?;
                    let y = r.y + (k / ROW) as f32 * CELL + 6.0 + (CELL - 12.0) * (1.0 - up);
                    let x = r.x + r.w * ((k % ROW) as f32 + 0.5) / ROW as f32;
                    (s.over(x, y) == Some(Target::Create(Cr::Rack(Rk::Figure(Fg::Steps))))).then_some((x, y))
                });
                rows.expect("the step is on the page")
            };
            let [a, b, c, d] = [(8, 1.0), (9, 0.75), (10, 0.25), (11, 0.0)].map(|(k, up)| at(&mut s, k, up));
            drag(&mut s, a, &[b, c, d]);
            let levels: Vec<u8> = play(&s).run.steps[7..13].iter().map(|x| x.level).collect();
            assert_eq!(levels, [100, 100, 75, 25, 1, 100], "{size:?}");
            for (lane, taps) in [(PITCH, 1), (PLAYS, 1), (SLIDE, 1), (4, 2)] {
                tap(&mut s, size, Fg::Lane(lane));
                for _ in 0..taps {
                    let (a, b) = (at(&mut s, 12, 1.0), at(&mut s, 13, 1.0));
                    drag(&mut s, a, &[b]);
                }
            }
            for step in &play(&s).run.steps[12..14] {
                assert_eq!(*step, Step { does: Does::Rest, level: 100, shift: 12, glide: true, hits: 3 }, "{size:?}");
            }
            assert_eq!(play(&s).run.steps[14], Step::PLAIN);
        }
    }

    #[test]
    fn what_is_heard_is_written_out_as_notes_and_undo_brings_the_arpeggio_back() {
        let mut s = state(DESK);
        s.create.project.patterns[0].notes[4] = vec![Note::new(0, 4 * STEP, 48, 100)];
        s.create.project.patterns[0].steps[4][8] = 90;
        ARPS[0].put(&mut s.create.project.channels[4].play);
        let before = play(&s);
        tap(&mut s, DESK, Fg::Write);
        let pat = &s.create.project.patterns[0];
        assert_eq!(play(&s), Play::default());
        assert_eq!(pat.notes[4].iter().map(|n| n.at / STEP).collect::<Vec<_>>(), [0, 1, 2, 3, 8]);
        assert_eq!(pat.notes[4][1].pitch, 60, "its second octave");
        assert!(pat.steps[4].iter().all(|v| *v == 0));
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!((play(&s), s.create.project.patterns[0].notes[4].len()), (before, 1));
        s.create.project.channels[4].layers = vec![5];
        tap(&mut s, DESK, Fg::Write);
        assert_eq!(play(&s), before, "a channel that plays them too would play the worked out ones");
        s.create.project.channels[4].layers.clear();
        s.create.project.channels[0].layers = vec![4];
        tap(&mut s, DESK, Fg::Write);
        assert_eq!(play(&s), before, "and what plays through it would lose its arpeggio");
        s.create.project.channels[0].layers.clear();
        // A drum has no chord to make and nothing to write.
        s.create.channel = 0;
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.rect_of(Target::Create(Cr::Rack(Rk::Figure(Fg::Write)))).is_none());
        assert!(s.rect_of(Target::Create(Cr::Rack(Rk::Figure(Fg::Keys)))).is_none());
    }
}
