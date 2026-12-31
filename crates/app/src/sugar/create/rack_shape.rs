//! The sheet's SHAPE page: what is put around the open channel's instrument, whichever that is. An envelope and an LFO
//! for its volume, cutoff, resonance, pitch and pan, a filter, its voices and glide, and what key and touch move. The
//! envelopes and the filter are drawn, and dragged on their pictures.

use djsugar_studio::instrument::knobs::{Shown, seconds};
use djsugar_studio::instrument::shape::knobs::{self as parts, HIGH, LOW, SYNC_BEATS, part};
use djsugar_studio::instrument::shape::{KNOBS, Times, at, response, wave};
use djsugar_studio::param::{ParamId, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::fxui::{Dial, Fx, dial};
use super::fxui_pics::trace;
use super::kit::{self, S1, S2};
use super::rack::{Leaf, Rk};
use super::{Cr, Create, SMALL, SUGAR, TOUCH, chip, fade, hit, say};
use crate::create::look;
use crate::state::{State, Target};

/// What a press on the page does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sh {
    /// One of [`SECTIONS`] shown.
    Section(u8),
    /// The envelope, the filter's curve and the keyboard, each dragged.
    Envelope,
    Filter,
    Middle,
    /// The instrument played as it is again, the whole shape kept and put on another channel, one of [`STARTS`].
    Plain,
    Copy,
    Paste,
    Start(u8),
}

/// The page's sections: the parts with an envelope and an LFO, the filter after the volume, then the rest.
const SECTIONS: [(&str, Section); 8] = [
    ("Volume", Section::Part(parts::VOLUME)),
    ("Filter", Section::Filter),
    ("Cutoff", Section::Part(parts::CUTOFF)),
    ("Resonance", Section::Part(parts::RESONANCE)),
    ("Pitch", Section::Part(parts::PITCH)),
    ("Pan", Section::Part(parts::PAN)),
    ("Voices", Section::Voices),
    ("Tracking", Section::Tracking),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Section {
    Part(usize),
    Filter,
    Voices,
    Tracking,
}

/// Shapes to start from, by the knobs they turn.
const STARTS: [(&str, &[(usize, f32)]); 8] = {
    use at::*;
    const VOL: usize = part(parts::VOLUME, 0);
    const CUT: usize = part(parts::CUTOFF, 0);
    const TUNE: usize = part(parts::PITCH, 0);
    [
        (
            "Pluck",
            &[
                (VOL, 1.0),
                (VOL + ATTACK, 0.0),
                (VOL + DECAY, 0.33),
                (VOL + SUSTAIN, 0.0),
                (VOL + RELEASE, 0.25),
                (FILTER, 2.0),
                (at::CUTOFF, 58.0),
                (CUT, 4.5),
                (CUT + ATTACK, 0.0),
                (CUT + DECAY, 0.27),
            ],
        ),
        (
            "Stab",
            &[
                (VOL, 1.0),
                (VOL + ATTACK, 0.0),
                (VOL + HOLD, 0.2),
                (VOL + DECAY, 0.23),
                (VOL + SUSTAIN, 0.0),
                (VOL + RELEASE, 0.18),
            ],
        ),
        (
            "Pad",
            &[
                (VOL, 1.0),
                (VOL + ATTACK, 0.39),
                (VOL + SUSTAIN, 0.85),
                (VOL + RELEASE, 0.53),
                (FILTER, 1.0),
                (at::CUTOFF, 88.0),
                (CUT + LFO, 0.6),
                (CUT + RATE, -2.3),
            ],
        ),
        (
            "Swell",
            &[
                (VOL, 1.0),
                (VOL + ATTACK, 0.5),
                (VOL + SUSTAIN, 1.0),
                (VOL + RELEASE, 0.4),
                (FILTER, 2.0),
                (at::CUTOFF, 52.0),
                (CUT, 4.0),
                (CUT + ATTACK, 0.58),
                (CUT + SUSTAIN, 1.0),
            ],
        ),
        ("Wobble", &[(FILTER, 2.0), (at::CUTOFF, 62.0), (at::RESONANCE, 0.45), (CUT + LFO, 2.2), (CUT + SYNC, 6.0)]),
        ("Tremolo", &[(VOL + LFO, 0.7), (VOL + SYNC, 6.0)]),
        ("Vibrato", &[(TUNE + LFO, 0.3), (TUNE + RATE, 2.5), (TUNE + RISE, 0.36)]),
        ("Zap", &[(TUNE, 24.0), (TUNE + ATTACK, 0.0), (TUNE + DECAY, 0.2)]),
    ]
};

/// What a part's knobs are called on its own page, in their order.
const WORDS: [&str; at::PER_PART] = [
    "Amount", "Delay", "Attack", "Hold", "Decay", "Sustain", "Release", "Tension", "Depth", "Rate", "In time", "Wave",
    "Rise", "Starts",
];

/// How tall the pictures are, and what an envelope's picture spans at the least, in turns of its time knobs.
const PICTURE: f32 = 116.0;
const SPAN: f32 = 1.4;
/// The room a held level keeps between the fall to it and the key's end.
const LEVEL: f32 = 0.22;
/// The decibels the filter's picture spans, over and under nought.
const OVER: f32 = 24.0;
const UNDER: f32 = 42.0;
/// The seconds an LFO's picture spans.
const LOOK: f32 = 2.0;

/// A handle on the envelope: the end of its delay, attack, hold and decay, and where the key comes up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Handle {
    Delay,
    Attack,
    Hold,
    Decay,
    Release,
}

const HANDLES: [Handle; 5] = [Handle::Delay, Handle::Attack, Handle::Hold, Handle::Decay, Handle::Release];

/// What a finger down on a picture turns, from where the knobs stood.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Grip {
    /// A part's handle, with the picture's span as it was.
    Envelope {
        part: usize,
        handle: Handled,
        span: f32,
    },
    /// The cutoff and the resonance.
    Filter(f32, f32),
    Middle,
}

/// A handle and the two knobs it turns, as they stood.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Handled {
    handle: Handle,
    across: f32,
    up: f32,
}

/// The page's own state.
#[derive(Debug)]
pub(super) struct Bench {
    section: u8,
    copied: Option<Vec<f32>>,
    /// The picture as last drawn.
    at: Rect,
}

impl Default for Bench {
    fn default() -> Self {
        Bench { section: 0, copied: None, at: Rect::new(0.0, 0.0, 0.0, 0.0) }
    }
}

#[cfg(test)]
impl Bench {
    pub(super) fn show(&mut self, section: u8) {
        self.section = section;
    }
}

/// An envelope's knobs as its picture has them: as long as the knobs are turned, not as the seconds they mean.
fn drawn(v: impl Fn(usize) -> f32) -> Times {
    Times {
        delay: v(at::DELAY),
        attack: v(at::ATTACK).max(0.004),
        hold: v(at::HOLD),
        decay: v(at::DECAY).max(0.004),
        sustain: v(at::SUSTAIN),
        release: v(at::RELEASE).max(0.004),
        tension: v(at::TENSION),
    }
}

/// How much the picture of `t` spans.
fn span(t: &Times) -> f32 {
    (t.delay + t.attack + t.hold + t.decay + t.release + LEVEL).max(SPAN)
}

/// Where each of [`HANDLES`] stands in a picture `wide` across, 0 to 1 both ways and up.
fn places(t: &Times, wide: f32) -> [(f32, f32); 5] {
    let (a, b) = (t.delay, t.delay + t.attack);
    let (c, d) = (b + t.hold, b + t.hold + t.decay);
    [(a, 0.0), (b, 1.0), (c, 1.0), (d, t.sustain), (wide - t.release, t.sustain)].map(|(x, y)| (x / wide, y))
}

/// The knob of its part a handle turns when dragged across.
fn turns(h: Handle) -> usize {
    match h {
        Handle::Delay => at::DELAY,
        Handle::Attack => at::ATTACK,
        Handle::Hold => at::HOLD,
        Handle::Decay => at::DECAY,
        Handle::Release => at::RELEASE,
    }
}

impl Create {
    fn shaped(&self, i: usize) -> f32 {
        self.project.channels[self.channel].shaped(i)
    }

    fn turn_shape(&mut self, i: usize, v: f32) {
        self.project.channels[self.channel].turn_shape(i, v);
    }

    /// A part's envelope or the filter's curve taken hold of is heard: what was off comes on.
    fn sounded(&mut self, k: Option<usize>) {
        let some = |k: usize| match k {
            parts::VOLUME => 1.0,
            parts::CUTOFF => 3.0,
            parts::PITCH => 12.0,
            _ => 0.5,
        };
        if let Some(k) = k.filter(|&k| self.shaped(part(k, at::AMOUNT)) == 0.0) {
            self.turn_shape(part(k, at::AMOUNT), some(k));
        }
        let filtered = k.is_none_or(|k| matches!(k, parts::CUTOFF | parts::RESONANCE));
        if filtered && self.shaped(at::FILTER) < 0.5 {
            self.turn_shape(at::FILTER, 1.0);
        }
    }

    pub(super) fn shape_press(&mut self, s: &mut State, t: Sh) -> Option<Grip> {
        let c = self.channel;
        match t {
            Sh::Section(n) => {
                self.rack.shape.section = n;
                return None;
            }
            Sh::Copy => {
                self.rack.shape.copied = Some(self.project.channels[c].shape.clone());
                say(s, format!("Copied the shape of {}", self.project.channels[c].name));
                return None;
            }
            Sh::Paste if self.rack.shape.copied.is_none() => {
                say(s, "Copy a channel's shape first".into());
                return None;
            }
            _ => self.edit(),
        }
        match t {
            Sh::Envelope => {
                let Section::Part(k) = self.section() else { return None };
                self.sounded(Some(k));
                let times = drawn(|i| self.shaped(part(k, i)));
                let (r, wide) = (self.rack.shape.at, span(&times));
                // The attack's end and the hold's stand on one another while nothing is held: the side touched tells.
                let aside = [0.0, -8.0, 8.0, 0.0, 0.0];
                let far = |n: usize| {
                    let (x, y) = places(&times, wide)[n];
                    let (dx, dy) = (r.x + x * r.w + aside[n] - self.tap.0, r.y + (1.0 - y) * r.h - self.tap.1);
                    dx * dx + dy * dy
                };
                let near = (0..HANDLES.len()).min_by(|&a, &b| far(a).total_cmp(&far(b))).unwrap_or(0);
                let handle = HANDLES[near];
                let handled = Handled {
                    handle,
                    across: self.shaped(part(k, turns(handle))),
                    up: self.shaped(part(k, at::SUSTAIN)),
                };
                return Some(Grip::Envelope { part: k, handle: handled, span: wide });
            }
            Sh::Filter => {
                self.sounded(None);
                return Some(Grip::Filter(self.shaped(at::CUTOFF), self.shaped(at::RESONANCE)));
            }
            Sh::Middle => {
                self.shape_drag(Grip::Middle, self.tap);
                return Some(Grip::Middle);
            }
            Sh::Plain => self.project.channels[c].shape.clear(),
            Sh::Paste => self.project.channels[c].shape = self.rack.shape.copied.clone().unwrap_or_default(),
            Sh::Start(n) => {
                self.project.channels[c].shape.clear();
                let (_, knobs) = STARTS[usize::from(n) % STARTS.len()];
                knobs.iter().for_each(|&(i, v)| self.turn_shape(i, v));
            }
            Sh::Section(_) | Sh::Copy => {}
        }
        None
    }

    pub(super) fn shape_drag(&mut self, grip: Grip, (x, y): (f32, f32)) {
        let r = self.rack.shape.at;
        let (dx, dy) = ((x - self.tap.0) / r.w.max(1.0), (y - self.tap.1) / r.h.max(1.0));
        let fine = self.fine();
        match grip {
            Grip::Envelope { part: k, handle: Handled { handle, across, up }, span } => {
                let way = if handle == Handle::Release { -1.0 } else { 1.0 };
                self.turn_shape(part(k, turns(handle)), across + dx * span * way * fine);
                if matches!(handle, Handle::Decay | Handle::Release) {
                    self.turn_shape(part(k, at::SUSTAIN), up - dy * fine);
                }
            }
            Grip::Filter(cutoff, res) => {
                self.turn_shape(at::CUTOFF, cutoff + dx * (HIGH - LOW) * fine);
                self.turn_shape(at::RESONANCE, res - dy * fine);
            }
            Grip::Middle => self.turn_shape(at::MIDDLE, f32::from(look::key_at(r, x))),
        }
    }

    fn section(&self) -> Section {
        SECTIONS[usize::from(self.rack.shape.section) % SECTIONS.len()].1
    }

    pub(super) fn shape_page(&mut self, p: &mut Painter, s: &mut State, f: &mut Leaf) {
        let c = self.channel;
        let sh = |t| Cr::Rack(Rk::Shape(t));
        f.title(p, &self.project.channels[c].name);
        if self.project.channels[c].spec().is_none() {
            if let Some(b) = f.place(f.width(), 150.0) {
                let hint = "Arpeggio, chords, keys and layers on the Play page work for it all the same.";
                kit::empty(p, b, kit::Icon::Sound, "It shapes its own sound", hint);
            }
            return;
        }
        let on = usize::from(self.rack.shape.section) % SECTIONS.len();
        for (n, (name, _)) in SECTIONS.iter().enumerate() {
            if let Some(b) = f.place((f.width() - 3.0 * S1) / 4.0, TOUCH) {
                chip(p, s, b, name, n == on, sh(Sh::Section(n as u8)));
            }
        }
        f.line();
        match self.section() {
            Section::Part(k) => self.part_page(p, s, f, k),
            Section::Filter => {
                self.shape_rows(p, s, f, &[(at::FILTER, "Filter")]);
                self.filter_picture(p, s, f);
                self.shape_dials(p, s, f, &[(at::CUTOFF, "Cutoff"), (at::RESONANCE, "Resonance")]);
            }
            Section::Voices => {
                self.shape_rows(p, s, f, &[(at::MODE, "Notes")]);
                self.shape_dials(p, s, f, &[(at::VOICES, "Voices"), (at::GLIDE, "Portamento")]);
                self.shape_rows(p, s, f, &[(at::GLIDE_WHEN, "Glide")]);
            }
            Section::Tracking => {
                f.title(p, "Up the keys from the middle one");
                if let Some(b) = f.place(f.width(), TOUCH) {
                    self.rack.shape.at = b;
                    let middle = self.shaped(at::MIDDLE) as u8;
                    look::keyboard(p, b, |k| (k == middle).then_some(SUGAR));
                    hit(s, b, Target::Create(sh(Sh::Middle)));
                }
                let keys = [
                    (at::MIDDLE, "Middle"),
                    (at::KEY_VOLUME, "Volume"),
                    (at::KEY_PAN, "Pan"),
                    (at::KEY_CUTOFF, "Cutoff"),
                    (at::KEY_RESONANCE, "Resonance"),
                    (at::KEY_TIME, "Times"),
                ];
                self.shape_dials(p, s, f, &keys);
                f.title(p, "Struck harder");
                let touch = [
                    (at::TOUCH_PAN, "Pan"),
                    (at::TOUCH_CUTOFF, "Cutoff"),
                    (at::TOUCH_RESONANCE, "Resonance"),
                    (at::TOUCH_TIME, "Times"),
                ];
                self.shape_dials(p, s, f, &touch);
            }
        }
        f.title(p, "Start from");
        for (n, (name, _)) in STARTS.iter().enumerate() {
            f.chip(p, s, name, false, sh(Sh::Start(n as u8)));
        }
        f.title(p, "The whole shape");
        let shaped = !self.project.channels[c].shape.is_empty();
        if shaped {
            f.chip(p, s, "Play it plain", false, sh(Sh::Plain));
            f.chip(p, s, "Copy", false, sh(Sh::Copy));
        }
        f.chip(p, s, "Paste", self.rack.shape.copied.is_some(), sh(Sh::Paste));
    }

    /// One part's envelope and LFO.
    fn part_page(&mut self, p: &mut Painter, s: &mut State, f: &mut Leaf, k: usize) {
        let of = |i: usize| (part(k, i), WORDS[i]);
        // What it moves is only heard through the filter.
        if matches!(k, parts::CUTOFF | parts::RESONANCE) {
            self.shape_rows(p, s, f, &[(at::FILTER, "Filter")]);
        }
        if k == parts::VOLUME {
            self.shape_rows(p, s, f, &[(part(k, at::AMOUNT), "Envelope")]);
        }
        self.envelope_picture(p, s, f, k);
        let amount = (k != parts::VOLUME).then(|| of(at::AMOUNT));
        let stages = [at::DELAY, at::ATTACK, at::HOLD, at::DECAY, at::SUSTAIN, at::RELEASE, at::TENSION].map(of);
        let dials: Vec<_> = amount.into_iter().chain(stages).collect();
        self.shape_dials(p, s, f, &dials);
        f.title(p, "LFO");
        self.lfo_picture(p, f, k);
        // In time with the song it has no rate of its own.
        let own = self.shaped(part(k, at::SYNC)) < 0.5;
        let dials: Vec<_> =
            [at::LFO, at::RATE, at::RISE].into_iter().filter(|&i| own || i != at::RATE).map(of).collect();
        self.shape_dials(p, s, f, &dials);
        self.shape_rows(p, s, f, &[at::WAVE, at::SYNC, at::FREE].map(of));
    }

    fn shape_id(&self, i: usize) -> ParamId {
        ParamId::new(self.channel as u16, Slot::Shape, i as u8)
    }

    /// Stepped knobs, a row each.
    fn shape_rows(&self, p: &mut Painter, s: &mut State, f: &mut Leaf, rows: &[(usize, &str)]) {
        for &(i, name) in rows {
            f.line();
            let Shown::Choice(names) = KNOBS[i].shown else { continue };
            let Some(b) = f.place(f.width(), TOUCH) else { continue };
            let on = (self.shaped(i).round() as usize).min(names.len() - 1);
            let choose = |v: u8| Cr::Fx(Fx::Choose(self.shape_id(i), v));
            let next = choose(((on + 1) % names.len()) as u8);
            self.steps(p, s, b, (name, false), names, on, next, choose);
        }
        f.line();
    }

    /// Knobs as dials, along the sheet.
    fn shape_dials(&self, p: &mut Painter, s: &mut State, f: &mut Leaf, knobs: &[(usize, &str)]) {
        let tint = self.tint(self.channel);
        let across = (f.width() / 74.0).floor().max(1.0);
        for &(i, name) in knobs {
            let Some(b) = f.place(f.width() / across - S1, 88.0) else { continue };
            let (k, v) = (&KNOBS[i], self.shaped(i));
            let centred = k.desc.min < 0.0 && k.desc.max == -k.desc.min;
            let d = Dial { name, text: &k.shown.text(v), at: k.desc.to_unit(v), tint, centred };
            dial(p, s, b, b, &d, self.shape_id(i));
        }
        f.line();
    }

    /// The envelope of part `k`, its handles where a finger takes them.
    fn envelope_picture(&mut self, p: &mut Painter, s: &mut State, f: &mut Leaf, k: usize) {
        let Some(b) = f.place(f.width(), f.fit(64.0, PICTURE)) else { return };
        kit::well(p, b);
        hit(s, b, Target::Create(Cr::Rack(Rk::Shape(Sh::Envelope))));
        let r = Rect::new(b.x + 14.0, b.y + 14.0, b.w - 28.0, b.h - 28.0);
        self.rack.shape.at = r;
        let t = drawn(|i| self.shaped(part(k, i)));
        let held = self.rack.shape_grip();
        let wide = match held {
            Some(Grip::Envelope { span, .. }) => span,
            _ => span(&t),
        };
        let on = self.shaped(part(k, at::AMOUNT)) != 0.0;
        let tint = if on { self.tint(self.channel) } else { kit::TEXT3 };
        let off = (wide - t.release).max(0.0);
        let y = |i: usize| {
            let x = i as f32 / 96.0 * wide;
            r.y + r.h * (1.0 - t.level(x, (x > off).then_some(x - off)).clamp(0.0, 1.0))
        };
        p.rect(r.x, r.y + r.h, r.w, 1.0, 0.0, kit::LINE);
        let up = r.x + r.w * off / wide;
        p.rect(up, r.y, 1.0, r.h, 0.0, kit::LINE);
        trace(p, r, 96, y, tint, r.y + r.h, fade(tint, 0x28));
        for (n, (x, y)) in places(&t, wide).into_iter().enumerate() {
            let at = (r.x + x.clamp(0.0, 1.0) * r.w, r.y + (1.0 - y) * r.h);
            let taken = matches!(held, Some(Grip::Envelope { handle, .. }) if handle.handle == HANDLES[n]);
            p.disc(at.0, at.1, if taken { 7.0 } else { 5.0 }, look::HEAD, if taken { look::HEAD } else { tint });
        }
        let small = Style { colour: kit::TEXT2, ..SMALL };
        let word = if !on { "Drag it to turn it on" } else { "Key up" };
        let w = p.text_width(small, word);
        let x = if on { (up + S1).min(r.x + r.w - w) } else { b.x + b.w - w - S2 };
        p.text(x, b.y + 11.0, small, word);
    }

    /// The LFO of part `k` over its first moments.
    fn lfo_picture(&self, p: &mut Painter, f: &mut Leaf, k: usize) {
        let Some(b) = f.place(f.width(), 44.0) else { return };
        kit::well(p, b);
        let v = |i: usize| self.shaped(part(k, i));
        let beats = SYNC_BEATS[(v(at::SYNC).round() as usize).min(SYNC_BEATS.len() - 1)];
        let hz = if beats > 0.0 { self.project.bpm / 60.0 / beats as f32 } else { v(at::RATE).exp2() };
        let rise = seconds(v(at::RISE));
        let deep = v(at::LFO) / KNOBS[part(k, at::LFO)].desc.max;
        let tint = if deep > 0.0 { self.tint(self.channel) } else { kit::TEXT3 };
        let r = Rect::new(b.x + S2, b.y + S1, b.w - 2.0 * S2, b.h - S2);
        // Shown at least a little deep, or a slight one would look like none.
        let tall = if deep > 0.0 { 0.25 + 0.75 * deep } else { 0.0 };
        let y = |i: usize| {
            let t = i as f32 / 180.0 * LOOK;
            let risen = if rise > 0.0 { (t / rise).min(1.0) } else { 1.0 };
            r.y + r.h * (0.5 - 0.5 * tall * risen * wave(v(at::WAVE).round() as usize, f64::from(t * hz)))
        };
        trace(p, r, 180, y, tint, 0.0, 0);
    }

    /// The filter's response, dragged across for its cutoff and up for its resonance.
    fn filter_picture(&mut self, p: &mut Painter, s: &mut State, f: &mut Leaf) {
        let Some(b) = f.place(f.width(), f.fit(64.0, PICTURE)) else { return };
        kit::well(p, b);
        hit(s, b, Target::Create(Cr::Rack(Rk::Shape(Sh::Filter))));
        let r = Rect::new(b.x + S2, b.y + S2, b.w - 2.0 * S2, b.h - 2.0 * S2);
        self.rack.shape.at = r;
        let (kind, cutoff, res) =
            (self.shaped(at::FILTER).round() as usize, self.shaped(at::CUTOFF), self.shaped(at::RESONANCE));
        let tint = if kind > 0 { self.tint(self.channel) } else { kit::TEXT3 };
        let level = |db: f32| r.y + r.h * ((OVER - db) / (OVER + UNDER)).clamp(0.0, 1.0);
        let marks = [("100", 100.0f32), ("1k", 1000.0), ("10k", 10_000.0)]
            .map(|(name, hz)| (r.x + r.w * (69.0 + 12.0 * (hz / 440.0).log2() - LOW) / (HIGH - LOW), name));
        marks.iter().for_each(|m| p.rect(m.0, r.y, 1.0, r.h, 0.0, kit::LINE_SOFT));
        p.rect(r.x, level(0.0), r.w, 1.0, 0.0, kit::LINE);
        let y = |i: usize| {
            let key = LOW + (HIGH - LOW) * i as f32 / 120.0;
            level(response(kind, cutoff, res, 440.0 * ((key - 69.0) / 12.0).exp2()))
        };
        trace(p, r, 120, y, tint, r.y + r.h, fade(tint, 0x28));
        for (x, name) in marks {
            p.text(x + 3.0, r.y + r.h - 3.0, Style { colour: kit::TEXT2, ..SMALL }, name);
        }
        let at = (r.x + r.w * (cutoff - LOW) / (HIGH - LOW), level(res * OVER));
        let taken = matches!(self.rack.shape_grip(), Some(Grip::Filter(..)));
        p.disc(at.0, at.1, if taken { 7.0 } else { 5.0 }, look::HEAD, if taken { look::HEAD } else { tint });
        if kind == 0 {
            let small = Style { colour: kit::TEXT2, ..SMALL };
            kit::centred(p, Rect::new(b.x, b.y + 4.0, b.w, 16.0), small, "Drag it to turn it on");
        }
    }
}

#[cfg(test)]
impl Create {
    /// The open channel shaped as its pictures show best.
    pub(super) fn rack_press_for_shots(&mut self, name: &str) {
        let (_, knobs) = STARTS[usize::from(name == "rack-filter") * 4];
        knobs.iter().for_each(|&(i, v)| self.turn_shape(i, v));
    }
}

#[cfg(test)]
mod tests {
    use super::super::RACK;
    use super::super::fxui::Over;
    use super::super::rack::Page;
    use super::super::tests::paint_at;
    use super::*;
    use crate::create::{MidiOut, Sound};
    use crate::state::View;

    const SIZES: [(f32, f32); 2] = [(1600.0, 1000.0), (890.0, 411.0)];

    fn open((w, h): (f32, f32)) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = RACK;
        s.create.channel = 4;
        s.create.rack_open(Page::Shape);
        paint_at(&mut s, w, h);
        s
    }

    fn show(s: &mut State, (w, h): (f32, f32), section: Section) {
        let n = SECTIONS.iter().position(|x| x.1 == section).unwrap();
        s.create.rack.shape.show(n as u8);
        paint_at(s, w, h);
    }

    /// The finger down on `t` at a place in it (0 to 1 across and up), dragged by so many points and lifted.
    fn drag(s: &mut State, t: Sh, (u, v): (f32, f32), (dx, dy): (f32, f32)) {
        assert!(s.rect_of(Target::Create(Cr::Rack(Rk::Shape(t)))).is_some(), "{t:?} is on the screen");
        let r = s.create.rack.shape.at;
        let (x, y) = (r.x + u * r.w, r.y + (1.0 - v) * r.h);
        s.pointer_down(1, x, y);
        s.pointer_move(1, x + dx, y + dy);
        s.pointer_up(1, y + dy);
    }

    #[test]
    fn an_envelope_is_dragged_by_its_handles_and_comes_on_when_touched() {
        for size in SIZES {
            let mut s = open(size);
            let v = |s: &State, k: usize, i: usize| s.create.shaped(part(k, i));
            assert!(s.create.project.channels[4].shape.is_empty());
            let t = drawn(|i| v(&s, parts::VOLUME, i));
            let decay = places(&t, span(&t))[3];
            drag(&mut s, Sh::Envelope, decay, (60.0, 40.0));
            let ch = &s.create.project.channels[4];
            assert_eq!(ch.shaped(part(parts::VOLUME, at::AMOUNT)), 1.0, "touched, it is on");
            assert!(v(&s, parts::VOLUME, at::DECAY) > 0.4 && v(&s, parts::VOLUME, at::SUSTAIN) < 0.7, "{size:?}");
            assert_eq!(v(&s, parts::VOLUME, at::ATTACK), 0.05, "only what the handle turns");
            // The key's end drawn to the left makes the way out longer.
            paint_at(&mut s, size.0, size.1);
            let t = drawn(|i| v(&s, parts::VOLUME, i));
            drag(&mut s, Sh::Envelope, places(&t, span(&t))[4], (-50.0, 0.0));
            assert!(v(&s, parts::VOLUME, at::RELEASE) > 0.4);
            // With nothing held, the attack's side of its end is the attack's, the other the hold's.
            show(&mut s, size, Section::Part(parts::PITCH));
            let t = drawn(|i| v(&s, parts::PITCH, i));
            let (x, y) = places(&t, span(&t))[2];
            drag(&mut s, Sh::Envelope, (x + 0.03, y), (40.0, 0.0));
            assert!(v(&s, parts::PITCH, at::HOLD) > 0.1 && v(&s, parts::PITCH, at::ATTACK) == 0.05);
            assert_eq!(v(&s, parts::PITCH, at::AMOUNT), 12.0);
        }
    }

    #[test]
    fn the_filter_is_dragged_on_its_curve_and_the_middle_key_on_the_keyboard() {
        for size in SIZES {
            let mut s = open(size);
            show(&mut s, size, Section::Filter);
            drag(&mut s, Sh::Filter, (0.5, 0.5), (-60.0, -30.0));
            assert_eq!(s.create.shaped(at::FILTER), 1.0);
            assert!(s.create.shaped(at::CUTOFF) < HIGH - 10.0 && s.create.shaped(at::RESONANCE) > 0.2);
            show(&mut s, size, Section::Tracking);
            drag(&mut s, Sh::Middle, (0.0, 0.5), (2.0, 0.0));
            assert_eq!(s.create.shaped(at::MIDDLE), 0.0, "past the lowest key shown is the lowest there is");
        }
    }

    #[test]
    fn every_knob_of_a_shape_is_on_a_page_a_finger_can_turn() {
        for size in SIZES {
            let mut s = open(size);
            let mut seen = [false; at::COUNT];
            for (_, section) in SECTIONS {
                show(&mut s, size, section);
                for scroll in 0..14 {
                    s.create.rack.scrolled_to(scroll as f32 * 60.0);
                    paint_at(&mut s, size.0, size.1);
                    for h in &s.hits {
                        match h.target {
                            Target::Create(Cr::Turn(id) | Cr::Fx(Fx::Choose(id, _))) if id.slot == Slot::Shape => {
                                let small = h.rect.w < TOUCH - 0.5 || h.rect.h < TOUCH - 0.5;
                                assert!(!small, "{}: {:?}", KNOBS[usize::from(id.index)].desc.name, h.rect);
                                seen[usize::from(id.index)] = true;
                            }
                            _ => {}
                        }
                    }
                }
            }
            let lost: Vec<_> = (0..seen.len()).filter(|&n| !seen[n]).map(|n| KNOBS[n].desc.name).collect();
            assert!(lost.is_empty(), "{size:?} shows no {lost:?}");
        }
    }

    #[test]
    fn shapes_start_from_a_name_are_copied_to_another_channel_and_taken_off() {
        let mut s = open(SIZES[0]);
        for (n, (name, knobs)) in STARTS.iter().enumerate() {
            s.with_create(|c, s| c.shape_press(s, Sh::Start(n as u8)));
            for &(i, v) in *knobs {
                assert_eq!(s.create.shaped(i), v, "{name}: {}", KNOBS[i].desc.name);
            }
        }
        s.with_create(|c, s| c.shape_press(s, Sh::Copy));
        let made = s.create.project.channels[4].shape.clone();
        s.create.channel = 0;
        s.with_create(|c, s| c.shape_press(s, Sh::Paste));
        assert_eq!(s.create.project.channels[0].shape, made);
        s.with_create(|c, s| c.shape_press(s, Sh::Plain));
        assert!(s.create.project.channels[0].shape.is_empty());
        // One that sounds elsewhere has none.
        s.create.project.set_sound(0, Sound::Midi(MidiOut::default()));
        paint_at(&mut s, SIZES[0].0, SIZES[0].1);
        assert!(s.rect_of(Target::Create(Cr::Rack(Rk::Shape(Sh::Envelope)))).is_none());
        assert_eq!(s.create.fx.over, Over::None);
    }
}
