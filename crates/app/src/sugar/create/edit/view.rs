//! What the editor shows and where a finger lands on it: the overview, ruler, waveform and spectrum with what is
//! picked and drawn on them, the readouts, and each tab's buttons.

use std::borrow::Cow;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::super::{Cr, hit, kit};
use super::doc::Peak;
use super::row::{self, Item};
use super::{Act, Ed, Grab, NEAR, PICKS, Par, Pick, Session, Snap, clock, level, ops, spectrum};
use crate::create::{KNOBS, effect_kind, insert_name, look, render};
use crate::state::{State, Target};
use crate::sugar::fade;
use kit::{Look, TOUCH};

pub(super) const EFFECT: usize = 4;
/// A knob's cell.
pub(super) const KNOB: f32 = 60.0;
/// The overview, the ruler and the line of readouts round the waveform.
pub(super) const OVER: f32 = 22.0;
pub(super) const RULER: f32 = 18.0;
pub(super) const TOLD: f32 = 16.0;
/// The grid's steps, as notes of the song's tempo.
const GRIDS: [&str; 7] = ["1/16", "1/8", "1/4", "1/2", "1 bar", "2 bars", "4 bars"];
/// The least height the waveform keeps.
pub(super) const LEAST: f32 = 84.0;

/// Lines at round pitches over the spectrum, with what they are.
fn scale(p: &mut Painter, r: Rect) {
    let marks = [(100.0, "100"), (1_000.0, "1k"), (10_000.0, "10k")];
    let more = [(50.0, "50"), (200.0, "200"), (500.0, "500"), (2_000.0, "2k"), (5_000.0, "5k")];
    let room = r.h >= 160.0;
    for (hz, name) in marks.into_iter().chain(more.into_iter().filter(|_| room)) {
        let y = r.y + (1.0 - spectrum::height_of(hz)) * r.h;
        p.rect(r.x + 26.0, y, r.w - 26.0, 1.0, 0.0, fade(kit::TEXT, 0x18));
        p.rect(r.x, y - 6.0, 26.0, 12.0, kit::R1, fade(kit::INK0, 0xb0));
        p.text(r.x + 4.0, y + 3.5, Style { colour: kit::TEXT, ..kit::CAPTION }, name);
    }
}

/// One beat doubled `n` times, for reading.
fn beats(n: f32) -> String {
    match n.exp2() as u32 {
        1 => "1 beat".into(),
        n => format!("{n} beats"),
    }
}

/// The part of the line from `a` to `b` between two heights of `x`; none when it lies wholly outside.
fn within(a: (f32, f32), b: (f32, f32), (lo, hi): (f32, f32)) -> Option<((f32, f32), (f32, f32))> {
    let at = |x: f32| (x, a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0).max(1e-3));
    let cut = |q: (f32, f32)| {
        if q.0 < lo {
            at(lo)
        } else if q.0 > hi {
            at(hi)
        } else {
            q
        }
    };
    (b.0 > lo && a.0 < hi).then(|| (cut(a), cut(b)))
}

/// `v` with its sign when `signed`, and a tenth only when it is not whole.
fn num(v: f32, signed: bool) -> String {
    let places = usize::from((v - v.round()).abs() > 0.04);
    if signed { format!("{v:+.places$}") } else { format!("{v:.places$}") }
}

impl Session {
    /// The open tab's buttons; `clip` when there is something to paste, `smooth` when joins are led over.
    pub(super) fn tools(&self, clip: bool, smooth: bool, like: Option<&str>) -> Vec<Item<'static>> {
        use row::{button, plain, stepper};
        let ed = Cr::Edit;
        let act = |l: &'static str, a: Act| plain(l, ed(Ed::Do(a)));
        let step = |l: String, p: Par| stepper(l, ed(Ed::Step(p, -1)), ed(Ed::Step(p, 1)));
        let v = |p| self.val(p);
        let lit = |on: bool| if on { Look::On(kit::SUGAR) } else { Look::Quiet };
        let side = self.side.map_or(0, |right| 1 + usize::from(right));
        match self.tab {
            0 => {
                let pick = |l: &'static str, p| plain(l, ed(Ed::Pick(p)));
                let mut all: Vec<Item<'static>> =
                    [("Cut", Ed::Cut), ("Copy", Ed::Copy)].map(|(l, t)| plain(l, ed(t))).into();
                if clip {
                    all.extend(
                        [("Paste", Ed::Paste), ("Paste over", Ed::Over), ("Mix in", Ed::PasteMix)]
                            .map(|(l, t)| plain(l, ed(t))),
                    );
                }
                all.extend([plain("Repeat", ed(Ed::Repeat)), plain("Add silence", ed(Ed::Blank))]);
                all.extend([plain("Delete", ed(Ed::Delete)), plain("Crop", ed(Ed::Crop))]);
                all.push(button("Smooth cuts", lit(smooth), ed(Ed::Smooth)));
                if smooth {
                    all.push(step(self.join().0.into(), Par::Join));
                }
                all.extend([act("Silence", Act::Silence), act("Reverse", Act::Reverse)]);
                all.extend([act("Fade in", Act::FadeIn), act("Fade out", Act::FadeOut), plain("Mark", ed(Ed::Mark))]);
                if let Some(op) = &self.last {
                    all.push(plain(format!("Again: {}", op.name()), ed(Ed::Again)));
                }
                all.extend([act("Trim ends", Act::TrimEnds), plain("Shorten gaps", ed(Ed::Gaps))]);
                all.push(step(format!("Gaps {:.1} s", v(Par::Gap)), Par::Gap));
                all.push(step(format!("Under {} dB", num(v(Par::Gate), false)), Par::Gate));
                all.extend([pick("Halve", Pick::Half), pick("Double", Pick::Double)]);
                all.extend([pick("Back", Pick::Along(-1)), pick("On", Pick::Along(1))]);
                all.extend([pick("Part before", Pick::Part(-1)), pick("Part after", Pick::Part(1))]);
                all.extend([pick("To start", Pick::Before), pick("To end", Pick::Rest)]);
                all.extend([pick("Pick", Pick::Step), step(self.grid().into(), Par::Grid)]);
                all
            }
            // Drawing, only what is drawn is on hand.
            1 if self.drawing_level.is_some() || !self.drawn.is_empty() => vec![
                button("Draw volume", lit(self.drawing_level == Some(false)), ed(Ed::Draw(false))),
                button("Draw pan", lit(self.drawing_level == Some(true)), ed(Ed::Draw(true))),
                plain("Hear", ed(Ed::Try(Act::Drawn))),
                button("Put on", Look::On(kit::SUGAR), ed(Ed::Do(Act::Drawn))),
            ],
            1 => vec![
                button(["Both sides", "Left only", "Right only"][side], lit(side > 0), ed(Ed::Side)),
                button("Hear first", lit(self.first), ed(Ed::First)),
                act("Gain", Act::Gain),
                step(format!("{} dB", num(v(Par::Gain), true)), Par::Gain),
                act("Normalize", Act::Normalize),
                step(format!("{} dB peak", num(v(Par::Peak), false)), Par::Peak),
                act("Loudness", Act::Loudness),
                step(format!("{} LUFS", num(v(Par::Loudness), false)), Par::Loudness),
                act("Fade in", Act::FadeIn),
                act("Fade out", Act::FadeOut),
                plain(if self.s_curve { "S shape" } else { "One bend" }, ed(Ed::Curve)),
                step(format!("Bend {}", num(v(Par::Bend), true)), Par::Bend),
                step(format!("From {:.0}%", v(Par::Floor)), Par::Floor),
                plain("Draw volume", ed(Ed::Draw(false))),
                plain("Draw pan", ed(Ed::Draw(true))),
                act("DC offset", Act::Centre),
                act("Even sides", Act::Even),
                act("Swap sides", Act::Swap),
                act("Mono", Act::Mono),
                act("Invert", Act::Invert),
                act("Width", Act::Width),
                step(format!("{:.0}% wide", v(Par::Width)), Par::Width),
            ],
            // Warping or tuning, only that is on hand.
            2 if self.warp.is_some() => vec![
                button("Warp", lit(true), ed(Ed::Warp)),
                plain("To the grid", ed(Ed::ToGrid)),
                step(self.grid().into(), Par::Grid),
                button("Keep the hits", lit(self.keep_hits), ed(Ed::KeepHits)),
                plain("Hear", ed(Ed::Try(Act::Warp))),
                button("Put on", Look::On(kit::SUGAR), ed(Ed::Do(Act::Warp))),
            ],
            2 if self.tuning.is_some() => vec![
                button("Tune notes", lit(true), ed(Ed::Tune)),
                plain("On the keys", ed(Ed::InTune)),
                plain("In the scale", ed(Ed::ToScale)),
                step(format!("Steady {:.0}%", v(Par::Steady)), Par::Steady),
                plain("As sung", ed(Ed::AsSung)),
                plain("Hear", ed(Ed::Try(Act::Tune))),
                button("Put on", Look::On(kit::SUGAR), ed(Ed::Do(Act::Tune))),
            ],
            2 => vec![
                act("Stretch", Act::Stretch),
                step(format!("Length {}%", num(v(Par::Length), false)), Par::Length),
                step(format!("Pitch {}", num(v(Par::Pitch), true)), Par::Pitch),
                step(format!("Fine {}", num(v(Par::Cents), true)), Par::Cents),
                plain("Hear", ed(Ed::Try(Act::Stretch))),
                button("Keep the voice", lit(self.keep_voice), ed(Ed::KeepVoice)),
                button("Keep the hits", lit(self.keep_hits), ed(Ed::KeepHits)),
                act("Speed", Act::Speed),
                step(format!("Tape {}%", num(v(Par::Speed), false)), Par::Speed),
                act("Fit beats", Act::FitBeats),
                step(beats(v(Par::Beats)), Par::Beats),
                act("Fit tempo", Act::FitTempo),
                act("Fit key", Act::FitKey),
                plain("Warp", ed(Ed::Warp)),
                plain("Tune notes", ed(Ed::Tune)),
            ],
            3 => {
                let mut all = vec![
                    button(
                        if self.noise.is_some() { "Noise learnt" } else { "Learn noise" },
                        lit(self.noise.is_some()),
                        ed(Ed::Learn),
                    ),
                    act("Denoise", Act::Denoise),
                    step(format!("-{:.0} dB noise", v(Par::Denoise)), Par::Denoise),
                    plain("Hear", ed(Ed::Try(Act::Denoise))),
                    act("Declick", Act::Declick),
                    step(format!("Clicks {:.0}%", v(Par::Clicks)), Par::Clicks),
                    act("Unclip", Act::Declip),
                    act("Hum", Act::Dehum),
                    act("Gate", Act::Gate),
                    step(format!("Under {:.0} dB", v(Par::Gate)), Par::Gate),
                    act("Trim ends", Act::TrimEnds),
                    act("Dry room", Act::Dry),
                    step(format!("Room {:.0}%", v(Par::Room)), Par::Room),
                    act("Esses", Act::Esses),
                    act("Pops", Act::Pops),
                ];
                if self.spectral {
                    let own = [
                        act("Heal box", Act::Heal),
                        act("Erase box", Act::Erase),
                        act("Only box", Act::Isolate),
                        act("Set box", Act::BoxGain),
                        step(format!("Box {:+.0} dB", v(Par::BoxGain)), Par::BoxGain),
                        step(format!("Shows {:.0} dB", v(Par::Depth)), Par::Depth),
                    ];
                    // With a box picked, what is done to it is on hand first.
                    let at = if self.band.is_some() { 0 } else { all.len() };
                    all.splice(at..at, own);
                }
                all
            }
            EFFECT => {
                let name = insert_name(self.fx.kind);
                let mut all = vec![stepper(name, ed(Ed::Effect(-1)), ed(Ed::Effect(1)))];
                let ready = effect_kind(self.fx.kind).map_or(&[][..], |k| k.presets());
                if !ready.is_empty() {
                    let name = self.preset.checked_sub(1).and_then(|k| ready.get(k)).map_or("Plain", |p| p.name);
                    all.push(stepper(name, ed(Ed::Preset(-1)), ed(Ed::Preset(1))));
                }
                all.extend([plain("Hear", ed(Ed::Try(Act::Effect))), act("Put on", Act::Effect)]);
                all.extend([act("Voice only", Act::Voice), act("No voice", Act::NoVoice)]);
                let name = like.map_or_else(|| "Like this".into(), |n| n.chars().take(14).collect::<String>());
                all.push(button(name, lit(like.is_some()), ed(Ed::Like)));
                if like.is_some() {
                    all.extend([step(format!("{:.0}% alike", v(Par::Match)), Par::Match), act("Match", Act::Match)]);
                }
                all
            }
            5 => vec![
                plain("Mark", ed(Ed::Mark)),
                button("List", lit(self.regions.is_some()), ed(Ed::Regions)),
                plain("Beats", ed(Ed::Beats)),
                plain("Hits", ed(Ed::Hits)),
                step(format!("Sense {:.0}%", v(Par::Sense)), Par::Sense),
                plain("Notes", ed(Ed::Notes)),
                plain("Grid", ed(Ed::Grid)),
                step(self.grid().into(), Par::Grid),
                plain("Clear", ed(Ed::Unmark)),
                button("Work on each", lit(self.each), ed(Ed::Each)),
                button("Slices to keys", Look::On(kit::SUGAR), ed(Ed::Keys)),
                plain("To pads", ed(Ed::Pads)),
                plain("To channels", ed(Ed::Channels)),
                plain("To files", ed(Ed::Files)),
                button("Loop this", lit(self.doc().looped.is_some()), ed(Ed::SetLoop)),
                step(format!("Key {}", look::name(v(Par::Root) as u8)), Par::Root),
                act("Smooth loop", Act::Round),
            ],
            _ => vec![
                button("Keep", Look::On(kit::SUGAR), ed(Ed::Keep)),
                plain("New channel", ed(Ed::NewChannel)),
                plain("To song", ed(Ed::ToSong)),
                plain("Save file", ed(Ed::ToFile)),
            ],
        }
    }

    /// A step of the grid as a note.
    fn grid(&self) -> &'static str {
        GRIDS[(self.val(Par::Grid) as usize).min(GRIDS.len() - 1)]
    }

    /// The effect's knobs, as many as fit; the rest a page on.
    pub(super) fn knobs(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        let descs = render::insert_descs(self.fx.kind);
        let n = descs.len().min(KNOBS);
        let fit = ((r.w / KNOB) as usize).max(2);
        let per = if n > fit { fit - 1 } else { fit };
        let pages = n.div_ceil(per).max(1);
        self.page %= pages;
        let first = self.page * per;
        let held = match self.grab {
            Some(Grab::Knob(k, _)) => Some(usize::from(k)),
            _ => None,
        };
        let spec = effect_kind(self.fx.kind).cloned().map(djsugar_studio::fx::EffectSpec::new);
        for (k, d) in descs.iter().enumerate().take(n).skip(first).take(per) {
            let b = Rect::new(r.x + (k - first) as f32 * KNOB, r.y, KNOB, KNOB);
            // Turned, a knob tells its value in place of its name.
            let value = spec.as_ref().filter(|_| held == Some(k)).map(|e| e.text(k, d.from_unit(self.fx.knobs[k])));
            let label = value.as_deref().unwrap_or(d.name);
            look::knob(p, b.x + KNOB * 0.5, b.y + 24.0, 18.0, self.fx.knobs[k], look::hue(k), label);
            hit(s, b, Target::Create(Cr::Edit(Ed::Knob(k as u8))));
        }
        if pages > 1 {
            let b = Rect::new(r.x + per as f32 * KNOB, r.y + 6.0, KNOB, TOUCH);
            let label = format!("{}/{pages}", self.page + 1);
            kit::button(p, s, b, &label, Look::Plain, Target::Create(Cr::Edit(Ed::KnobPage)));
        }
    }

    /// A finger, or a pointer with Shift held or not, put down on the waveform.
    pub(super) fn press(&mut self, (x, y): (f32, f32), shift: bool) {
        self.was = self.sel.clone();
        if self.warp.is_some() {
            self.grab = self.pin_at(x).map(Grab::Pin);
            return;
        }
        if self.tuning.is_some() {
            self.grab = self.sung_at(x, y).map(|(i, at)| Grab::Sung(i, at, false));
            return;
        }
        if self.drawing_level.is_some() {
            let (at, high) = (self.frame_at(x), self.height_at(y));
            let near = (f64::from(NEAR) * self.per) as usize;
            let wave = self.wave;
            let points = self.points();
            let close = |p: &(usize, f32)| p.0.abs_diff(at) <= near && ((p.1 - high) * wave.h).abs() < NEAR * 1.5;
            let (i, new) = match points.iter().position(close) {
                Some(i) => (i, false),
                None => {
                    let i = points.partition_point(|p| p.0 < at);
                    points.insert(i, (at, high));
                    (i, true)
                }
            };
            self.grab = Some(Grab::Point(i, new));
            return;
        }
        if shift {
            self.extend(self.snapped(self.frame_at(x)));
            self.grab = self.sel.as_ref().map(|r| Grab::Edge(self.anchor == Some(r.start)));
            return;
        }
        self.anchor = None;
        if self.take_fade((x, y)) {
            return;
        }
        let near = |f: usize| (self.x_of(f) - x).abs();
        if let Some(r) = self.sel.clone() {
            let (a, b) = (near(r.start), near(r.end));
            if a.min(b) < NEAR && !self.spectral {
                self.grab = Some(Grab::Edge(b <= a));
                return;
            }
        }
        self.grab = Some(Grab::Pick(self.snapped(self.frame_at(x)), y));
    }

    /// How high in the waveform `y` is, 0 its foot and 1 its top.
    fn height_at(&self, y: f32) -> f32 {
        (1.0 - (y - self.wave.y) / self.wave.h.max(1.0)).clamp(0.0, 1.0)
    }

    pub(super) fn drag(&mut self, tap: (f32, f32), (x, y): (f32, f32)) {
        // Held past an end, the view runs on that way.
        let past = (x - self.wave.x - self.wave.w).max(0.0) + (x - self.wave.x).min(0.0);
        if past != 0.0 {
            self.view(self.from + f64::from(past) * self.per * 0.25, self.per);
        }
        let to = self.snapped(self.frame_at(x));
        match self.grab {
            Some(Grab::Fade { .. }) => self.pull_fade(tap, (x, y)),
            Some(Grab::Pick(from, y0)) if (x - tap.0).abs() >= PICKS => {
                self.sel = Some(from.min(to)..from.max(to)).filter(|r| r.len() > 1);
                if let Some(r) = &self.sel {
                    self.cursor = r.start;
                }
                if self.spectral {
                    let hz =
                        |y: f32| spectrum::pitch_at(1.0 - ((y - self.wave.y) / self.wave.h.max(1.0)).clamp(0.0, 1.0));
                    let (a, b) = (hz(y0.max(y)), hz(y0.min(y)));
                    self.band = ((y - y0).abs() >= PICKS).then_some((a, b));
                }
            }
            Some(Grab::Point(i, _)) => {
                let (at, high) = (self.frame_at(x), self.height_at(y));
                let n = self.doc().len();
                let points = self.points();
                // It stays between its neighbours, and comes to rest on the middle when near it.
                let lo = i.checked_sub(1).map_or(0, |k| points[k].0 + 1);
                let hi = points.get(i + 1).map_or(n, |p| p.0.saturating_sub(1));
                if let Some(p) = points.get_mut(i) {
                    *p = (at.clamp(lo, hi.max(lo)), if (high - 0.5).abs() < 0.03 { 0.5 } else { high });
                }
            }
            Some(Grab::Pin(i)) => self.drag_pin(i, self.frame_at(x)),
            Some(Grab::Sung(i, was, moved)) if moved || (y - tap.1).abs() >= PICKS => {
                self.grab = Some(Grab::Sung(i, was, true));
                self.drag_sung(i, was, tap.1 - y);
            }
            Some(Grab::Edge(end)) => {
                if let Some(r) = self.sel.clone() {
                    let (still, moved) = if end { (r.start, to) } else { (r.end, to) };
                    // Pulled past the other end, it becomes that end.
                    if (moved > still) != end && moved != still {
                        self.grab = Some(Grab::Edge(!end));
                    }
                    self.sel = Some(still.min(moved)..still.max(moved)).filter(|r| r.len() > 1).or(Some(r));
                    self.cursor = self.sel.as_ref().map_or(self.cursor, |r| r.start);
                }
            }
            _ => {}
        }
    }

    /// The overview, the ruler, the waveform or spectrum with what is picked on it, and the readouts, in `r`.
    pub(super) fn sound(&mut self, p: &mut Painter, s: &mut State, r: Rect, playing: Option<usize>) {
        let wave = Rect::new(r.x, r.y + OVER + RULER, r.w, (r.h - OVER - RULER - TOLD).max(40.0));
        let (new, all) = (self.wave.w != wave.w, self.per >= self.fit() * 0.999);
        (self.wave, self.over) = (wave, Rect::new(r.x, r.y, r.w, OVER));
        if new {
            // Seen for the first time, or at another width: all of it stays in view if it was.
            self.view(self.from, if all { 0.0 } else { self.per });
        }
        self.follow(playing);
        self.look();
        self.overview(p, s, playing);
        let ruler = Rect::new(r.x, r.y + OVER, r.w, RULER);
        self.ruler(p, ruler);
        p.rect(wave.x, wave.y, wave.w, wave.h, kit::R2, kit::INK0);
        hit(s, wave, Target::Create(Cr::Edit(Ed::Wave)));
        // The ruler is thin: the markers' flags under it are its own too.
        let held = Rect::new(ruler.x, ruler.y, ruler.w, RULER + 14.0);
        hit(s, held, Target::Create(Cr::Edit(Ed::Scrub)));
        if self.doc().is_empty() {
            return kit::empty(p, wave, kit::Icon::Sound, "No sound yet", "Record with Rec, or paste what was cut");
        }
        let inside = |x: f32| x.clamp(wave.x, wave.x + wave.w);
        if let Some(q) = &self.sel {
            let (a, b) = (inside(self.x_of(q.start)), inside(self.x_of(q.end)));
            p.rect(a, wave.y, (b - a).max(1.0), wave.h, 0.0, fade(kit::SUGAR, 0x14));
        }
        if self.tuning.is_some() {
            self.waveform(p, wave, true);
            self.sung(p, wave);
            if let Some(at) = playing {
                p.rect(self.x_of(at) - 1.0, wave.y, 2.0, wave.h, 0.0, kit::PLAY);
            }
            return self.told(p, Rect::new(r.x, wave.y + wave.h, r.w, TOLD));
        }
        if self.warp.is_some() {
            self.warped(p, wave);
            return self.told(p, Rect::new(r.x, wave.y + wave.h, r.w, TOLD));
        }
        let seen = self.spectral && self.picture(p);
        if seen {
            p.layer();
            scale(p, wave);
        }
        if !seen || self.both {
            self.waveform(p, wave, seen);
        }
        let line = |p: &mut Painter, frame: usize, w: f32, tint: u32| {
            let x = self.x_of(frame);
            if x >= wave.x - 1.0 && x <= wave.x + wave.w + 1.0 {
                p.rect(x - w * 0.5, wave.y, w, wave.h, 0.0, tint);
            }
        };
        if let Some(l) = &self.doc().looped {
            let (a, b) = (inside(self.x_of(l.span.start)), inside(self.x_of(l.span.end)));
            p.rect(a, wave.y + wave.h - 4.0, (b - a).max(1.0), 4.0, 2.0, kit::PLAY);
            line(p, l.span.start, 1.5, fade(kit::PLAY, 0xa0));
            line(p, l.span.end, 1.5, fade(kit::PLAY, 0xa0));
        }
        for m in &self.doc().marks {
            line(p, *m, 1.0, fade(kit::AUDIO, 0xc0));
            let x = self.x_of(*m);
            if x >= wave.x && x + 8.0 <= wave.x + wave.w {
                p.tri([(x, wave.y), (x + 8.0, wave.y), (x, wave.y + 8.0)], 0.5, kit::AUDIO);
            }
        }
        self.flags(p, wave);
        match (&self.sel, self.band.filter(|_| self.spectral)) {
            (Some(q), Some((lo, hi))) => {
                let (a, b) = (inside(self.x_of(q.start)), inside(self.x_of(q.end)));
                let y = |hz: f32| wave.y + (1.0 - spectrum::height_of(hz).clamp(0.0, 1.0)) * wave.h;
                p.outlined(
                    a,
                    y(hi),
                    (b - a).max(2.0),
                    (y(lo) - y(hi)).max(2.0),
                    1.0,
                    fade(kit::TEXT, 0x20),
                    1.5,
                    kit::TEXT,
                );
            }
            (Some(q), None) => {
                for f in [q.start, q.end] {
                    line(p, f, 2.0, kit::SUGAR);
                }
            }
            (None, _) => line(p, self.cursor, 1.5, kit::TEXT),
        }
        if let Some(at) = playing {
            line(p, at, 2.0, kit::PLAY);
        }
        self.levels(p, wave);
        self.draw_fades(p, wave);
        self.told(p, Rect::new(r.x, wave.y + wave.h, r.w, TOLD));
    }

    /// Turns the view's page as what plays runs off it; moved away from by hand, it is left there.
    pub(super) fn follow(&mut self, playing: Option<usize>) {
        let was = std::mem::replace(&mut self.played, playing);
        let wide = f64::from(self.wave.w) * self.per;
        let seen = |at: usize| (self.from..=self.from + wide).contains(&(at as f64));
        if let (Some(was), Some(at), None) = (was, playing, self.grab)
            && seen(was)
            && !seen(at)
        {
            self.view(at as f64 - wide * 0.05, self.per);
        }
    }

    /// The volume and pan drawn over the sound, the one being drawn on top with its points.
    fn levels(&self, p: &mut Painter, r: Rect) {
        let lanes = [(false, &self.drawn.volume, kit::PLAY), (true, &self.drawn.pan, kit::NOTE)];
        for (pan, points, tint) in lanes {
            let on = self.drawing_level == Some(pan);
            if !on && points.is_empty() {
                continue;
            }
            let tint = if on { tint } else { fade(tint, 0x80) };
            let y = |h: f32| r.y + (1.0 - h) * r.h;
            let at = |q: &(usize, f32)| (self.x_of(q.0), y(q.1));
            if on {
                p.rect(r.x, y(0.5), r.w, 1.0, 0.0, fade(tint, 0x60));
            }
            let first = points.first().map_or(0.5, |q| q.1);
            let last = points.last().map_or(0.5, |q| q.1);
            let ends = [(r.x.min(points.first().map_or(r.x, |q| self.x_of(q.0))), y(first))];
            let tail = [((r.x + r.w).max(points.last().map_or(r.x, |q| self.x_of(q.0))), y(last))];
            let all: Vec<(f32, f32)> = ends.into_iter().chain(points.iter().map(at)).chain(tail).collect();
            for w in all.windows(2) {
                if let Some((a, b)) = within(w[0], w[1], (r.x, r.x + r.w)) {
                    p.line(a, b, 2.0, tint);
                }
            }
            for q in points.iter().map(at).filter(|q| on && q.0 >= r.x && q.0 <= r.x + r.w) {
                p.disc(q.0, q.1, 6.0, kit::TEXT, tint);
            }
        }
    }

    /// Draws the spectrum's last picture where its sound is now; false while there is none.
    pub(super) fn picture(&mut self, p: &mut Painter) -> bool {
        let wave = self.wave;
        let Some(pic) = &mut self.pic else { return false };
        let (w, h) = pic.size;
        if let Some(px) = pic.px.take() {
            p.pictures.set(pic.key, w, h, &px);
        }
        // Moved or zoomed since, it is drawn where it belongs until the new one is there.
        let per = pic.of.2 * f64::from(wave.w) / w as f64;
        let col = |x: f64| (self.from + x * self.per - pic.of.1) / per;
        let (a, b) = (col(0.0).clamp(0.0, w as f64).floor(), col(f64::from(wave.w)).clamp(0.0, w as f64).ceil());
        let x = |col: f64| wave.x + ((pic.of.1 + col * per - self.from) / self.per) as f32;
        let (x0, x1) = (x(a).max(wave.x), x(b).min(wave.x + wave.w));
        if b <= a || x1 <= x0 {
            return false;
        }
        let cut = [a as u16, 0, (b - a) as u16, h as u16];
        let drawn = p.picture_cut(pic.key, cut, (x0, wave.y, x1 - x0, wave.h), 0.0, u32::MAX);
        if !drawn {
            // Another picture took its place: made again.
            self.pic = None;
        }
        drawn
    }

    /// Columns of the sound, both sides when it is high enough; joined dots once single samples show.
    /// Over the spectrum it is seen through.
    pub(super) fn waveform(&mut self, p: &mut Painter, r: Rect, through: bool) {
        let wide = (r.w / 1600.0).max(1.0);
        let n = (r.w / wide) as usize;
        let of = (self.hist.id(), self.from, self.per, n);
        if self.cols.0 != Some(of) {
            let mut cols = std::mem::take(&mut self.cols.1);
            self.doc().columns(self.from, self.per * f64::from(wide), n, &mut cols);
            self.cols = (Some(of), cols);
        }
        let two = r.h >= 150.0;
        let lanes: &[usize] = if two { &[0, 2] } else { &[0] };
        let h = r.h / lanes.len() as f32;
        for (k, &side) in lanes.iter().enumerate() {
            let mid = r.y + h * (k as f32 + 0.5);
            let tall = h * 0.48;
            if !through {
                p.rect(r.x, mid - 0.5, r.w, 1.0, 0.0, kit::LINE_SOFT);
            }
            let high = |v: f32| (v * self.tall).clamp(-1.0, 1.0) * tall;
            let ends = |c: &Peak| {
                let (lo, hi) = if two { (c[side], c[side + 1]) } else { (c[0].min(c[2]), c[1].max(c[3])) };
                (mid - high(hi), mid - high(lo))
            };
            let picked = |x: f32| self.sel.as_ref().is_none_or(|q| x >= self.x_of(q.start) && x <= self.x_of(q.end));
            if self.per < 0.5 {
                let mut last = None;
                let to = self.frame_at(r.x + r.w) + 1;
                let first = self.from as usize;
                let near = self.doc().read(first..to + 1);
                let own = if side == 0 { &near.left } else { &near.right };
                for (i, v) in own.iter().enumerate() {
                    let at = (self.x_of(first + i), mid - high(*v));
                    if at.0 < r.x || at.0 > r.x + r.w {
                        continue;
                    }
                    if let Some(l) = last.replace(at) {
                        p.line(l, at, 1.5, kit::SUGAR);
                    }
                    if self.per < 0.2 {
                        p.disc(at.0, at.1, 2.5, kit::TEXT, kit::SUGAR);
                    }
                }
                continue;
            }
            for (i, c) in self.cols.1.iter().enumerate() {
                let x = r.x + i as f32 * wide;
                let (a, b) = ends(c);
                let over = c[0].min(c[2]) < -1.0 || c[1].max(c[3]) > 1.0;
                let tint = match (over, picked(x)) {
                    _ if through => fade(kit::TEXT, if self.tuning.is_some() { 0x14 } else { 0x70 }),
                    // The side work leaves alone.
                    _ if two && self.side.is_some_and(|right| right != (side == 2)) => kit::LINE,
                    (true, _) => kit::REC,
                    (_, true) => crate::create::look::mix(kit::AUDIO, kit::TEXT, 0.45),
                    _ => kit::AUDIO,
                };
                p.rect(x, a, wide, (b - a).max(1.0), 0.0, tint);
            }
        }
    }

    /// All of the sound, small, with what is in view framed.
    pub(super) fn overview(&mut self, p: &mut Painter, s: &mut State, playing: Option<usize>) {
        let r = self.over;
        let n = (r.w / 2.0) as usize;
        let len = self.doc().len().max(1);
        if self.whole.0 != Some((self.hist.id(), n)) {
            let mut cols = std::mem::take(&mut self.whole.1);
            self.doc().columns(0.0, len as f64 / n.max(1) as f64, n, &mut cols);
            self.whole = (Some((self.hist.id(), n)), cols);
        }
        p.rect(r.x, r.y + 1.0, r.w, r.h - 3.0, kit::R1, kit::INK2);
        let mid = r.y + r.h * 0.5 - 0.5;
        for (i, c) in self.whole.1.iter().enumerate() {
            let v = c[1].max(c[3]).max(-c[0].min(c[2])).min(1.0) * (r.h - 6.0) * 0.5;
            p.rect(r.x + i as f32 * 2.0, mid - v, 1.5, (v * 2.0).max(1.0), 0.0, kit::TEXT3);
        }
        let at = |f: f64| r.x + (f / len as f64) as f32 * r.w;
        let seen = (at(self.from), at((self.from + self.per * f64::from(self.wave.w)).min(len as f64)));
        p.outlined(seen.0, r.y, (seen.1 - seen.0).max(4.0), r.h - 1.0, kit::R1, fade(kit::TEXT, 0x08), 1.0, kit::TEXT2);
        if let Some(q) = &self.sel {
            let (a, b) = (at(q.start as f64), at(q.end as f64));
            p.rect(a, r.y + r.h - 4.0, (b - a).max(1.0), 3.0, 1.0, kit::SUGAR);
        }
        if let Some(f) = playing {
            p.rect(at(f as f64), r.y, 1.5, r.h - 1.0, 0.0, kit::PLAY);
        }
        // The strip is thin: touched a little above and below it too.
        hit(s, Rect::new(r.x, r.y - 6.0, r.w, r.h + 6.0), Target::Create(Cr::Edit(Ed::Overview)));
    }

    pub(super) fn ruler(&self, p: &mut Painter, r: Rect) {
        let rate = f64::from(self.doc().rate.max(1.0));
        let per = self.per / rate;
        // The shortest round step at least a label apart.
        let step =
            [0.001, 0.002, 0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 20.0, 60.0, 120.0, 300.0];
        let step = step.into_iter().find(|s| s / per >= 72.0).unwrap_or(600.0);
        let from = self.from / rate;
        let mut k = (from / step).ceil();
        loop {
            let x = r.x + ((k * step - from) / per) as f32;
            if x > r.x + r.w - 40.0 {
                break;
            }
            p.rect(x, r.y + r.h - 6.0, 1.0, 6.0, 0.0, kit::TEXT3);
            let t = k * step;
            let label = if step >= 1.0 {
                format!("{}:{:02}", (t / 60.0) as u32, (t % 60.0) as u32)
            } else {
                clock(t).trim_end_matches('0').trim_end_matches('.').to_owned()
            };
            p.text(x + 3.0, r.y + 12.0, kit::SMALL, &label);
            k += 1.0;
        }
        // The beats heard, while there is room between them.
        let Some(g) = self.heard.and_then(|h| h.grid).filter(|_| self.snap == Snap::Beat) else { return };
        let beat = g.beat_frames(self.doc().rate as u32);
        if beat / self.per < 6.0 {
            return;
        }
        let mut b = g.first_beat + ((self.from - g.first_beat) / beat).ceil() * beat;
        while (b - self.from) / self.per <= f64::from(r.w) {
            p.rect(r.x + ((b - self.from) / self.per) as f32, r.y + r.h - 3.0, 1.5, 3.0, 0.0, kit::SUGAR);
            b += beat;
        }
    }

    /// The line of readouts: what is picked and how long, how loud, the tempo and key, the work under way.
    pub(super) fn told(&mut self, p: &mut Painter, r: Rect) {
        let q = self.span();
        if self.peak.0.as_ref() != Some(&(self.hist.id(), q.clone())) {
            let mut one = Vec::new();
            self.doc().columns(q.start as f64, q.len().max(1) as f64, 1, &mut one);
            let c = one.first().copied().unwrap_or_default();
            self.peak = (Some((self.hist.id(), q.clone())), c[1].max(c[3]).max(-c[0].min(c[2])));
        }
        let d = self.doc();
        let mut line = match &self.sel {
            Some(q) => format!("{} to {} ({} s)", clock(d.secs(q.start)), clock(d.secs(q.end)), clock(d.secs(q.len()))),
            None => format!("{} of {}", clock(d.secs(self.cursor)), clock(d.secs(d.len()))),
        };
        let mut and = |t: Cow<'_, str>| {
            line.push_str("   ");
            line.push_str(&t);
        };
        if let Some(q) = self.sel.as_ref().filter(|_| self.beat > 0.0) {
            let beats = d.secs(q.len()) / self.beat;
            let n = format!("{beats:.2}");
            let n = n.trim_end_matches('0').trim_end_matches('.');
            and(format!("{n} {}", if n == "1" { "beat" } else { "beats" }).into());
        }
        and(format!("peak {:.1} dB", ops::level(self.peak.1)).into());
        let (loud, lean) = self.loud.1;
        if loud.is_finite() {
            and(format!("{loud:.1} LUFS").into());
        }
        if lean.abs() >= level::LEAN {
            and(format!("DC {:+.2}%", lean * 100.0).into());
        }
        if let Some((lo, hi)) = self.band {
            and(format!("{lo:.0} to {hi:.0} Hz").into());
        }
        if let Some(h) = self.heard {
            if let Some(g) = h.grid {
                and(format!("{:.1} BPM", g.bpm).into());
            }
            if let Some((tonic, minor)) = h.key {
                and(sugar_analysis::Key { tonic, minor }.name().into());
            }
        }
        and(format!("{:.1} kHz", d.rate / 1000.0).into());
        if self.tall > 1.0 {
            and(format!("{:.1} times taller", self.tall).into());
        }
        if let Some(j) = &self.job {
            and(format!("{} {:.0} s...", j.label, crate::clock::elapsed(j.since).as_secs_f32()).into());
        } else if self.dirty() {
            and("not kept".into());
        }
        p.text_in(r.x + 2.0, r.y + 12.0, r.w - 4.0, kit::SMALL, &line);
    }

    /// The steps so far, newest at the bottom, to jump to any.
    pub(super) fn steps(&self, p: &mut Painter, s: &mut State, r: Rect) {
        let labels: Vec<&str> = self.hist.labels().collect();
        let n = labels.len().min((r.h / TOUCH) as usize).max(1);
        let first = (self.hist.at() + 1 + n / 2).clamp(n, labels.len()) - n;
        let w = r.w.min(280.0);
        let b = Rect::new(r.x + r.w - w, r.y, w, n as f32 * TOUCH);
        p.layer();
        kit::sheet(p, b);
        for (row, (i, l)) in labels.iter().enumerate().skip(first).take(n).enumerate() {
            let q = Rect::new(b.x, b.y + row as f32 * TOUCH, b.w, TOUCH);
            if i == self.hist.at() {
                p.rect(q.x + 2.0, q.y + 2.0, q.w - 4.0, q.h - 4.0, kit::R2, kit::INK4);
            }
            let ink = if i > self.hist.at() { kit::TEXT3 } else { kit::TEXT };
            p.text_in(q.x + kit::S3, q.y + 29.0, q.w - 2.0 * kit::S3, Style { colour: ink, ..kit::BODY }, l);
            hit(s, q, Target::Create(Cr::Edit(Ed::Go(i as u16))));
        }
    }
}
