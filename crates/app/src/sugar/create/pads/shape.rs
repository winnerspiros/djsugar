//! How a pad sounds as it plays: its level's way up and down, its filter, and what moves its pitch and tone. Each
//! part a picture to pull at with its knobs beside it, for one pad, its bank or all of them at once.

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::kit::{self, S1, S2, S3};
use super::super::{Cr, Create, SMALL, hit};
use super::dials::{self, Dial, FILTER, LEVEL, MOVE, OPEN};
use super::menu::{Menu, filter_name};
use super::{DIAL_H, Pd, TOOL, tools};
use crate::create::look;
use crate::create::pads::{BANK, Pad};
use crate::state::{State, Target};
use djsugar_studio::instrument::region::{Pass, Tone};

/// The pads a knob turns: the chosen one, its bank, or every one.
pub(super) const SCOPES: [&str; 3] = ["This pad", "Its bank", "All pads"];
pub(super) const PARTS: [&str; 3] = ["Level", "Filter", "Motion"];
/// Under this height a part stands alone, its picture hardly seen beside another's.
const PART_H: f32 = 128.0;
/// The share of the envelope's picture each stage takes at its longest, the held level's own, and how near a finger
/// takes hold of a corner.
const STAGES: [f32; 4] = [0.22, 0.16, 0.26, 0.24];
const LEVEL_W: f32 = 0.12;
const NEAR: f32 = 40.0;

/// The corners of a pad's envelope in `r`: the top of its rise, the end of its hold, where its fall ends, and its end.
fn corners(pad: &Pad, r: Rect) -> [(f32, f32); 4] {
    let at = |n: usize, d: Dial, v: f32| STAGES[n] * dials::unit(d, v) * r.w;
    let whole = pad.decay < 1.0;
    let sustain = if whole { 1.0 } else { pad.sustain };
    let y = |level: f32| r.y + r.h - 6.0 - level * (r.h - 18.0);
    let a = r.x + 6.0 + at(0, Dial::Attack, pad.attack);
    let h = a + at(1, Dial::Hold, pad.hold);
    let d = h + at(2, Dial::Decay, pad.decay);
    let e = d + LEVEL_W * r.w + at(3, Dial::Release, pad.release);
    [(a, y(1.0)), (h, y(1.0)), (d, y(sustain)), (e, y(0.0))]
}

/// How much of a tone at `hz` filter `t` lets through.
fn passes(t: Tone, hz: f32) -> f32 {
    let (w, k) = (hz / t.cutoff.max(1.0), 2.0 - 1.98 * t.resonance.clamp(0.0, 1.0));
    let (re, im) = (1.0 - w * w, k * w);
    let under = (re * re + im * im).sqrt().max(1e-6);
    match t.pass {
        Pass::All => 1.0,
        Pass::Low => 1.0 / under,
        Pass::High => w * w / under,
        Pass::Band => w / under,
        Pass::Notch => re.abs() / under,
    }
}

impl Create {
    /// The pads the knobs turn now, by the scope chosen.
    fn pad_scope(&self) -> std::ops::Range<usize> {
        let bank = self.pads.chosen / BANK * BANK;
        match self.pads.scope {
            0 => self.pads.chosen..self.pads.chosen + 1,
            1 => bank..bank + BANK,
            _ => 0..usize::MAX,
        }
    }

    /// Does `how` to the chosen pad and those with a sound in the scope chosen; the undo step is the caller's.
    pub(super) fn each(&mut self, how: impl Fn(&mut Pad)) {
        let (scope, i) = (self.pad_scope(), self.pads.chosen);
        let Some(k) = self.kit_mut() else { return };
        k.pad_mut(i);
        let all = k.pads.iter_mut().enumerate();
        all.filter(|(n, p)| *n == i || scope.contains(n) && !p.layers.is_empty()).for_each(|(_, p)| how(p));
    }

    /// [`Create::each`], kept for undo.
    pub(super) fn change_all(&mut self, how: impl Fn(&mut Pad)) {
        self.edit();
        self.each(how);
    }

    /// Takes hold of the corner of the envelope nearest the touch, or of the filter anywhere.
    pub(super) fn shape_press(&mut self, t: Pd) {
        self.pads.corner = None;
        if t != Pd::Curve {
            return;
        }
        let Some(pad) = self.kit().and_then(|k| k.pads.get(self.pads.chosen)) else { return };
        let (x, y) = self.tap;
        let all = corners(pad, self.pads.curve).into_iter().enumerate();
        // Corners on one another part to the right: the last of them is taken.
        let far = |c: (f32, f32)| (c.0 - x).hypot((c.1 - y) * 0.5);
        self.pads.corner = all
            .map(|(n, c)| (n, far(c)))
            .filter(|c| c.1 < NEAR)
            .min_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
            .map(|c| c.0);
    }

    pub(super) fn shape_drag(&mut self, t: Pd, x: f32, y: f32) {
        let i = self.pads.chosen;
        if self.kit().and_then(|k| k.pads.get(i)).is_none() || (t == Pd::Curve && self.pads.corner.is_none()) {
            return;
        }
        if !std::mem::replace(&mut self.pads.turned, true) {
            self.edit();
        }
        if t == Pd::Response {
            let r = self.pads.response;
            let (u, v) = ((x - r.x) / r.w.max(1.0), 1.0 - (y - r.y) / r.h.max(1.0));
            let (hz, res) = (dials::value(Dial::Cutoff, u, false), v.clamp(0.0, 1.0));
            return self.each(|p| {
                let now = p.heard_tone().filter(|t| t.pass != Pass::All).unwrap_or(OPEN);
                (p.tone, p.filter) = (0.0, Some(Tone { cutoff: hz, resonance: res, ..now }));
            });
        }
        let (r, corner) = (self.pads.curve, self.pads.corner.unwrap_or(0));
        let Some(c) = self.kit().and_then(|k| k.pads.get(i)).map(|p| corners(p, r)) else { return };
        let from = [r.x + 6.0, c[0].0, c[1].0, c[2].0 + LEVEL_W * r.w][corner];
        let dial = [Dial::Attack, Dial::Hold, Dial::Decay, Dial::Release][corner];
        let v = dials::value(dial, (x - from) / (STAGES[corner] * r.w), false);
        let level = (1.0 - (y - r.y - 12.0) / (r.h - 18.0).max(1.0)).clamp(0.0, 1.0);
        self.each(|p| {
            // Pulled down, a pad that rang to its end falls from now on.
            let v = if dial == Dial::Decay && level < 0.98 { v.max(1.0) } else { v };
            dials::turn(p, 0, dial, Some(v));
            if dial == Dial::Decay {
                p.sustain = level;
            }
        });
    }

    pub(super) fn pad_shape_page(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        // All three where there is room, one at a time where there is not.
        let all = r.h >= 3.0 * PART_H + TOOL;
        let scope = self.pads.scope;
        let mut row = Vec::new();
        if !all {
            row.extend(
                PARTS.iter().enumerate().map(|(n, w)| (*w, usize::from(self.pads.part) == n, Pd::Part(n as u8))),
            );
        }
        row.push((SCOPES[usize::from(scope)], scope > 0, Pd::Scope));
        if all || self.pads.part == 0 {
            let held = self.kit().and_then(|k| k.pads.get(self.pads.chosen)).is_some_and(|q| q.held);
            row.push(("Held", held, Pd::Held));
        }
        let filter = self.kit().and_then(|k| k.pads.get(self.pads.chosen)).map_or("Open", filter_name);
        if all || self.pads.part == 1 {
            row.push((filter, filter != "Open", Pd::Menu(Menu::Filter)));
        }
        let y = r.y + tools(p, s, Rect::new(r.x, r.y, r.w, TOOL), &row) + S1;
        let body = Rect::new(r.x, y, r.w, r.y + r.h - y);
        if !all {
            return self.shape_part(p, s, body, usize::from(self.pads.part));
        }
        let h = body.h / 3.0;
        for n in 0..3 {
            self.shape_part(p, s, Rect::new(body.x, body.y + n as f32 * h, body.w, h - S2), n);
        }
    }

    /// Part `n` in `r`: its knobs over its picture, or beside it where that is wide and low.
    fn shape_part(&mut self, p: &mut Painter, s: &mut State, r: Rect, n: usize) {
        let of: &[Dial] = [&LEVEL[..], &FILTER, &MOVE][n];
        let beside = r.w > 640.0;
        let knobs = if beside { r.w * 0.5 - S2 } else { r.w };
        let used = self.dials(p, s, Rect::new(r.x, r.y, knobs, DIAL_H), of);
        let pic = if beside {
            Rect::new(r.x + r.w * 0.5, r.y, r.w * 0.5, r.h)
        } else {
            Rect::new(r.x, r.y + used + S1, r.w, r.h - used - S1)
        };
        if pic.h < 44.0 {
            return;
        }
        kit::well(p, pic);
        let Some(pad) = self.kit().map(|k| k.pads.get(self.pads.chosen).cloned().unwrap_or_default()) else { return };
        let hue = self.pad_hue(self.pads.chosen);
        match n {
            0 => {
                self.pads.curve = pic;
                let c = corners(&pad, pic);
                let foot = pic.y + pic.h - 6.0;
                let mut last = (pic.x + 6.0, foot);
                let line = [c[0], c[1], c[2], (c[2].0 + LEVEL_W * pic.w, c[2].1), c[3]];
                for at in line {
                    p.line(last, at, 2.0, hue);
                    last = at;
                }
                for (k, at) in c.into_iter().enumerate() {
                    let held = self.pads.corner == Some(k) && s.pressed(Target::Create(Cr::Pads(Pd::Curve)));
                    let size = if held { 6.0 } else { 4.5 };
                    p.disc(at.0, at.1, size, look::HEAD, look::HEAD);
                }
                hit(s, pic, Target::Create(Cr::Pads(Pd::Curve)));
            }
            1 => {
                self.pads.response = pic;
                let tone = pad.heard_tone().filter(|t| t.pass != Pass::All);
                let y = |hz: f32| {
                    let db = 20.0 * tone.map_or(1.0, |t| passes(t, hz)).max(1e-4).log10();
                    pic.y + pic.h * (0.3 - db / 60.0).clamp(0.03, 0.97)
                };
                let points = (pic.w / 5.0) as usize;
                let at = |k: usize| {
                    let u = k as f32 / points as f32;
                    (pic.x + u * pic.w, y(dials::value(Dial::Cutoff, u, true)))
                };
                (0..points).for_each(|k| p.line(at(k), at(k + 1), 2.0, hue));
                if let Some(t) = tone {
                    let x = pic.x + dials::unit(Dial::Cutoff, t.cutoff) * pic.w;
                    p.disc(x, pic.y + (1.0 - t.resonance) * pic.h, 5.0, look::HEAD, look::HEAD);
                } else {
                    p.text_in(pic.x + S3, pic.y + pic.h - S3, pic.w - 2.0 * S3, SMALL, "Drag here to filter it");
                }
                hit(s, pic, Target::Create(Cr::Pads(Pd::Response)));
            }
            _ => self.motion_picture(p, pic, &pad),
        }
    }

    /// Where the pitch and the filter go as the pad starts, as far as each is moved: until its movement is over.
    fn motion_picture(&self, p: &mut Painter, r: Rect, pad: &Pad) {
        let m = &pad.motion;
        let mid = r.y + r.h * 0.5;
        p.rect(r.x + 1.0, mid, r.w - 2.0, 1.0, 0.0, kit::LINE_SOFT);
        if !m.moves() {
            let why = "Still: To pitch drops a kick, the LFO shakes a pad";
            p.text_in(r.x + S3, mid - S2, r.w - 2.0 * S3, SMALL, why);
            return;
        }
        let points = (r.w / 4.0) as usize;
        let span = ((m.envelope.attack + m.envelope.decay) * 1.6).clamp(250.0, 4000.0);
        let envelope = |ms: f32| {
            if ms < m.envelope.attack {
                ms / m.envelope.attack
            } else {
                (-4.6 * (ms - m.envelope.attack) / m.envelope.decay).exp()
            }
        };
        let lines = [
            ("Pitch", m.pitch, m.wobble, 48.0, kit::NOTE),
            ("Filter", m.cutoff, m.sweep, 96.0, kit::AUTO),
            ("Level", 0.0, 24.0 * m.tremble, 48.0, kit::PLAY),
        ];
        let mut x = r.x + S3;
        for (word, by, shake, most, ink) in lines.into_iter().filter(|l| l.1 != 0.0 || l.2 != 0.0) {
            let st = Style { colour: ink, ..kit::CAPTION };
            p.text(x, r.y + 16.0, st, word);
            x += p.text_width(st, word) + S3;
            let at = |k: usize| {
                let u = k as f32 / points as f32;
                let wave = (std::f32::consts::TAU * m.rate * u * span * 0.001).sin();
                let v = (envelope(u * span) * by + wave * shake) / most;
                (r.x + 2.0 + u * (r.w - 4.0), mid - v.clamp(-1.0, 1.0) * (r.h * 0.5 - 6.0))
            };
            (0..points).for_each(|k| p.line(at(k), at(k + 1), 1.75, ink));
        }
    }
}
