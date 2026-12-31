//! The MIXER section: strips with live meters on a decibel scale, each insert opened into its own panel (the
//! EQ's curve with its bands dragged by touch, the compressor's and limiter's transfer curves, real knobs), and
//! the master's loudness: LUFS, true peak, correlation and spectrum of the song, EQ moves and auto-master.

use std::sync::{Arc, Mutex};

use djsugar_studio::fx::{COMP_PARAMS, EQ_PARAMS, LIMIT_PARAMS, comp_out, eq_curve};
use djsugar_studio::loudness::{self, BANDS, CEILING, Move, Report};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::kit::{self, Icon, Look, S1, S2, S3, S4};
use super::{Cr, Create, DIM, SMALL, SUGAR, TEXT, TOUCH, chip, fade, hit, look, say};
use crate::create::render::{self, What};
use crate::create::{INSERTS, Insert};
use crate::state::{State, Target};

const STRIP_W: f32 = 132.0;
/// The loudness column, shown beside the strips when there is room.
const SIDE_W: f32 = 300.0;
const SIDE_MIN: f32 = 760.0;
/// Below this height a strip shows one FX button for its inserts and sends.
const FULL_H: f32 = 600.0;

/// One colour per role: levels in the safe, hot and over ranges, sends, mute and solo.
const SAFE: u32 = kit::LEVELS[0];
const HOT: u32 = kit::LEVELS[1];
const OVER: u32 = kit::LEVELS[2];
const SENDS: u32 = kit::AUDIO;
const MUTED: u32 = kit::REC;
const SOLOED: u32 = kit::AUTO;
const GRID: u32 = look::SIXTEENTH;

const NAME: Style = Style::new(13.0, Weight::Semibold, TEXT);
const VALUE: Style = Style::new(11.0, Weight::Semibold, TEXT);
const TINY: Style = Style::new(9.0, Weight::Semibold, kit::TEXT3);
const BIG: Style = Style::new(28.0, Weight::Semibold, TEXT);

/// Kinds of [`INSERTS`] with a picture.
pub const COMP: u8 = 6;
pub const LIMIT: u8 = 10;
pub const EQ: u8 = 14;

/// Loudness targets the master is brought to, in LUFS; the first is where streaming plays.
pub const TARGETS: [f32; 4] = [loudness::STREAMING, -11.0, -9.0, -16.0];
/// Measure, correct, measure again: the limiter squeezes some of each boost away.
const PASSES: u8 = 3;
/// Fader decibels from the bottom stop to the top.
const FLOOR_DB: f32 = -60.0;
/// What the meters lose a frame, and how long a peak line holds.
const FALL: f32 = 0.86;
const HOLD: f32 = 0.985;
const EQ_DB: f32 = 18.0;

type Measured = Arc<Mutex<Option<Report>>>;

/// The mixer's own state, one field of [`Create`].
#[derive(Debug, Default)]
pub struct Desk {
    /// By strip: the level shown and the peak line, as gains.
    pub(super) meters: Vec<(f32, f32)>,
    peaks: Vec<f32>,
    job: Option<Measured>,
    pub(super) report: Option<Report>,
    moves: Vec<Move>,
    pub(super) target: usize,
    /// Auto-master's passes still to run.
    passes: u8,
    /// The EQ's picture as last drawn, to turn a touch into a band's frequency and gain.
    graph: Rect,
}

impl Desk {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

/// A fader's place (0 at the bottom stop, 1 at the top) for a gain, on a decibel taper.
pub fn taper(gain: f32) -> f32 {
    if gain <= 0.0 { 0.0 } else { ((20.0 * gain.log10() - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0) }
}

/// The gain at a fader's place.
pub fn gain(u: f32) -> f32 {
    if u <= 0.0 { 0.0 } else { 10f32.powf((u.min(1.0) * -FLOOR_DB + FLOOR_DB) / 20.0) }
}

fn db_text(g: f32) -> String {
    if g <= 1e-4 { "-inf".into() } else { format!("{:.1}", 20.0 * g.log10()) }
}

/// A strip's colour: the accent for the master, then the palette the channels walk.
fn tint_of(i: usize) -> u32 {
    if i == 0 { SUGAR } else { look::hue(i) }
}

/// The EQ knob that is band `b`'s frequency, and its gain when it has one (the low cut has none).
fn band_knobs(b: u8) -> (usize, Option<usize>) {
    match b {
        0 => (0, None),
        1 => (1, Some(2)),
        2 => (3, Some(4)),
        3 => (6, Some(7)),
        _ => (9, Some(10)),
    }
}

/// Frequency and the place across the EQ's picture, 20 Hz to 20 kHz on a log scale.
fn freq_at(u: f32) -> f32 {
    20.0 * 1000f32.powf(u)
}

fn place_of(f: f32) -> f32 {
    (f / 20.0).max(1e-3).log10() / 3.0
}

fn knob_value(name: &str, v: f32) -> String {
    let n = name.to_ascii_lowercase();
    if n.contains("freq") || n.contains("cut") {
        if v >= 1000.0 { format!("{:.1} kHz", v / 1000.0) } else { format!("{v:.0} Hz") }
    } else if ["gain", "threshold", "ceiling", "makeup", "knee"].iter().any(|w| n.contains(w)) {
        format!("{v:+.1} dB")
    } else if n.contains("ratio") {
        format!("{v:.1}:1")
    } else if n.contains("attack") || n.contains("release") || n.contains("time") {
        format!("{v:.0} ms")
    } else if n.contains("mix") || n.contains("wet") {
        format!("{:.0}%", v * 100.0)
    } else {
        format!("{v:.2}")
    }
}

impl Create {
    /// Each frame: the meters from the studio playing, and a measure finished.
    pub(super) fn desk_tick(&mut self, s: &mut State) {
        let n = self.project.strips.len();
        self.desk.meters.resize(n, (0.0, 0.0));
        let mut peaks = std::mem::take(&mut self.desk.peaks);
        match &self.live {
            Some(live) if live.playing() => live.peaks(&mut peaks),
            _ => peaks.clear(),
        }
        for (i, m) in self.desk.meters.iter_mut().enumerate() {
            let got = peaks.get(i).copied().unwrap_or(0.0);
            m.0 = got.max(m.0 * FALL);
            m.1 = if got >= m.1 { got } else { m.1 * HOLD };
        }
        self.desk.peaks = peaks;
        let Some(job) = &self.desk.job else { return };
        let Some(report) = job.lock().ok().and_then(|mut g| g.take()) else { return };
        self.desk.job = None;
        self.desk.moves = loudness::suggest(&report.spectrum);
        if self.desk.passes > 0 {
            self.desk.passes -= 1;
            let by = loudness::gain_to(&report, TARGETS[self.desk.target]);
            self.master_by(by);
            if self.desk.passes > 0 && by.abs() > 0.3 {
                self.desk.report = Some(report);
                return self.analyze();
            }
            self.desk.passes = 0;
            if by.abs() > 0.3 {
                // The last correction is not yet in the numbers shown: measure once more.
                self.desk.report = Some(report);
                return self.analyze();
            }
            say(s, format!("Mastered: {:.1} LUFS, peak {:.1} dBTP", report.integrated, report.true_peak));
        }
        self.desk.report = Some(report);
    }

    /// Renders the song (or the pattern, when there is no song) off the screen's thread and measures it.
    pub(super) fn analyze(&mut self) {
        let what = if self.project.clips.is_empty() { What::Pattern(self.pattern) } else { What::Song };
        let project = self.project.clone();
        let job: Measured = Arc::default();
        let put = job.clone();
        std::thread::spawn(move || {
            let frames = render::render(&project, what, render::RATE);
            let (l, r) = split(&frames);
            let report = loudness::measure(&l, &r, render::RATE as f32);
            if let Ok(mut g) = put.lock() {
                *g = Some(report);
            }
        });
        self.desk.job = Some(job);
    }

    /// Moves the master by `by` dB: through the limiter in its last slot (which holds the true peak under the
    /// ceiling) when louder, through the fader when quieter.
    fn master_by(&mut self, by: f32) {
        self.edit();
        let m = &mut self.project.strips[0];
        let slot = &mut m.inserts[2];
        if slot.kind != LIMIT {
            *slot = Insert::new(LIMIT);
        }
        slot.knobs[0] = LIMIT_PARAMS[0].to_unit(CEILING);
        let drive = LIMIT_PARAMS[2].from_unit(slot.knobs[2]);
        let total = drive + 20.0 * m.volume.max(1e-4).log10() + by;
        if total >= 0.0 {
            slot.knobs[2] = LIMIT_PARAMS[2].to_unit(total);
            m.volume = 1.0;
        } else {
            slot.knobs[2] = 0.0;
            m.volume = 10f32.powf(total / 20.0);
        }
    }

    /// The suggested EQ moves into an EQ on the master: lows and highs into the shelves, the rest into the bells.
    fn apply_moves(&mut self) {
        if self.desk.moves.is_empty() {
            return;
        }
        self.edit();
        let m = &mut self.project.strips[0];
        let k = m.inserts.iter().position(|i| i.kind == EQ).or_else(|| m.inserts.iter().position(|i| i.kind == 0));
        let k = k.unwrap_or(0);
        let mut eq = Insert::new(EQ);
        let mut bells = [3usize, 6].into_iter();
        for mv in &self.desk.moves {
            let (f, g) = match mv.freq {
                f if f < 150.0 => (1, 2),
                f if f > 6000.0 => (9, 10),
                _ => match bells.next() {
                    Some(f) => (f, f + 1),
                    None => continue,
                },
            };
            eq.knobs[f] = EQ_PARAMS[f].to_unit(mv.freq);
            eq.knobs[g] = EQ_PARAMS[g].to_unit(mv.gain);
        }
        m.inserts[k] = eq;
        self.insert = Some((0, k as u8));
    }

    pub(super) fn desk_press(&mut self, s: &mut State, n: u8) {
        match n {
            0 if !self.desk.busy() => self.analyze(),
            1 if !self.desk.busy() => {
                self.desk.passes = PASSES;
                self.analyze();
                say(s, format!("Mastering to {} LUFS", TARGETS[self.desk.target]));
            }
            2 => self.desk.target = (self.desk.target + 1) % TARGETS.len(),
            3 => self.apply_moves(),
            _ => {}
        }
    }

    /// A band of the open EQ moved to where the finger is.
    pub(super) fn eq_drag(&mut self, b: u8, x: f32, y: f32) {
        let Some((i, k)) = self.insert else { return };
        let g = self.desk.graph;
        let ins = &mut self.project.strips[i].inserts[usize::from(k)];
        if ins.kind != EQ || g.w <= 0.0 {
            return;
        }
        let (f, gain) = band_knobs(b);
        ins.knobs[f] = EQ_PARAMS[f].to_unit(freq_at(((x - g.x) / g.w).clamp(0.0, 1.0)));
        if let Some(gk) = gain {
            let db = (g.y + g.h * 0.5 - y) / (g.h * 0.5) * EQ_DB;
            ins.knobs[gk] = EQ_PARAMS[gk].to_unit(db);
        }
    }

    pub(super) fn mixer(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        if let Some((i, k)) = self.insert.filter(|&(i, _)| i < self.project.strips.len()) {
            return self.insert_panel(p, s, r, i, k);
        }
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK1);
        let side = if r.w >= SIDE_MIN { SIDE_W.min(r.w * 0.36) } else { 0.0 };
        let area = Rect::new(r.x, r.y, r.w - side, r.h);
        self.bars.areas[0] = area;
        let n = self.project.strips.len();
        let room = (n as f32 * STRIP_W + STRIP_W - area.w).max(0.0);
        self.scroll[0] = self.scroll[0].min(room);
        let full = r.h >= FULL_H;
        for i in 0..n {
            let x = area.x + S2 + i as f32 * STRIP_W - self.scroll[0];
            if x < area.x || x + STRIP_W > area.x + area.w + 0.5 {
                continue;
            }
            self.strip(p, s, Rect::new(x, r.y + S2, STRIP_W - S2, r.h - S4), i, full);
        }
        let x = area.x + S2 + n as f32 * STRIP_W - self.scroll[0];
        if x + 72.0 < area.x + area.w {
            chip(p, s, Rect::new(x, r.y + S2, 72.0, 72.0), "New bus", false, Cr::NewStrip);
        }
        if side > 0.0 {
            let sr = Rect::new(r.x + r.w - side, r.y, side, r.h);
            let tall = sr.h.min(560.0) - S4;
            kit::panel(p, Rect::new(sr.x, sr.y + S2, sr.w - S2, tall));
            self.loudness_panel(p, s, Rect::new(sr.x + S3, sr.y + S2, sr.w - S2 - S3 * 2.0, tall - S2));
        }
    }

    fn strip(&mut self, p: &mut Painter, s: &mut State, r: Rect, i: usize, full: bool) {
        let st = self.project.strips[i].clone();
        let tint = tint_of(i);
        kit::panel(p, r);
        // The strip's colour as its lid; a muted strip's goes out.
        let lid = if st.mute { kit::LINE } else { tint };
        p.rect(r.x + 1.0, r.y + 1.0, r.w - 2.0, 30.0, kit::R3 - 1.0, look::mix(kit::INK2, lid, 0.22));
        p.rect(r.x + S3, r.y + 28.0, r.w - 2.0 * S3, 2.0, 1.0, lid);
        let ink = if st.mute { kit::TEXT3 } else { TEXT };
        p.text_in(r.x + S3, r.y + 20.0, r.w - S3 * 2.0, Style { colour: ink, ..NAME }, &st.name);
        let mut y = r.y + 38.0;
        let inner = Rect::new(r.x + S2, y, r.w - S4, 0.0);
        if full {
            for k in 0..3u8 {
                let ins = st.inserts[usize::from(k)];
                let b = Rect::new(inner.x, y, inner.w, 40.0);
                self.slot(p, s, b, &ins, tint, Cr::Insert(i, k));
                y += 40.0 + S1;
            }
            if i > 0 {
                let b = Rect::new(inner.x, y, inner.w, 40.0);
                let (d, _) = kit::face(p, s, b, Look::Quiet, Target::Create(Cr::Send(i)));
                let name = st.send.map_or("Send to", |(to, _)| self.project.strips[to].name.as_str());
                if let Some((_, l)) = st.send {
                    p.rect(d.x + S2, d.y + d.h - 6.0, d.w - S4, 3.0, 1.5, kit::INK0);
                    p.rect(d.x + S2, d.y + d.h - 6.0, (d.w - S4) * l, 3.0, 1.5, SENDS);
                }
                let ink = if st.send.is_some() { SENDS } else { kit::TEXT3 };
                kit::icon(p, (d.x + 15.0, d.y + 18.0), 6.0, Icon::Route, ink);
                p.text_in(d.x + 28.0, d.y + 22.0, d.w - 34.0, Style { colour: ink, ..SMALL }, name);
                hit(s, b, Target::Create(Cr::Send(i)));
            }
            y += 40.0 + S2;
        } else {
            let used = st.inserts.iter().filter(|x| x.kind > 0).count();
            let first = st.inserts.iter().position(|x| x.kind > 0).unwrap_or(0) as u8;
            let b = Rect::new(inner.x, y, inner.w, TOUCH);
            let t = Target::Create(Cr::Insert(i, first));
            let (d, ink) = kit::face(p, s, b, Look::Plain, t);
            let word = if used > 0 { "Effects" } else { "Add effect" };
            p.text_in(d.x + S3, d.y + 20.0, d.w - S4, Style { colour: ink, ..kit::LABEL }, word);
            for (n, ins) in st.inserts.iter().enumerate() {
                let c = if ins.kind > 0 { tint } else { kit::LINE };
                p.rect(d.x + S3 + n as f32 * 18.0, d.y + d.h - 15.0, 14.0, 4.0, 2.0, c);
            }
            hit(s, b, t);
            y += TOUCH + S2;
        }
        // The fader with its meter and scale on the left; pan, mute and solo stacked on the right.
        let bottom = r.y + r.h - S2;
        let right_w = TOUCH + S1;
        let col = Rect::new(r.x + S2, y, r.w - S4 - right_w - S1, bottom - y - 18.0);
        let rx = r.x + r.w - S2 - right_w;
        let value = pan_text(st.pan);
        let pan = kit::Knob { name: "Pan", value: &value, u: (st.pan + 1.0) * 0.5, from: 0.5, hue: tint };
        kit::turner(p, s, Rect::new(rx, y - 2.0, right_w, 70.0), &pan, Target::Create(Cr::Pan(i)));
        let mut ty = y + 70.0;
        for (label, on, c, t) in [("M", st.mute, MUTED, Cr::StripMute(i)), ("S", st.solo, SOLOED, Cr::StripSolo(i))] {
            if ty + TOUCH <= bottom {
                let look = if on { Look::Main(c) } else { Look::Plain };
                kit::button(p, s, Rect::new(rx, ty, right_w, TOUCH), label, look, Target::Create(t));
            }
            ty += TOUCH + S1;
        }
        if col.h < 40.0 {
            return;
        }
        self.fader(p, s, col, i, st.volume, tint);
        let dt = db_text(st.volume);
        let dw = p.text_width(VALUE, &dt);
        p.rect(col.x, bottom - 18.0, col.w, 18.0, kit::R1, kit::INK0);
        kit::digits(p, col.x + (col.w - dw) * 0.5, bottom - 5.0, VALUE, &dt);
    }

    fn slot(&self, p: &mut Painter, s: &mut State, b: Rect, ins: &Insert, tint: u32, t: Cr) {
        let on = ins.kind > 0;
        let (d, _) = kit::face(p, s, b, if on { Look::Plain } else { Look::Quiet }, Target::Create(t));
        let name = INSERTS[usize::from(ins.kind).min(INSERTS.len() - 1)];
        let (mark, label, ink) = if on { (None, name, TEXT) } else { (Some(Icon::Plus), "Effect", kit::TEXT3) };
        if let Some(mark) = mark {
            kit::icon(p, (d.x + 15.0, d.y + d.h * 0.5), 5.5, mark, ink);
        } else {
            p.rect(d.x + S3, d.y + d.h * 0.5 - 3.0, 6.0, 6.0, 3.0, tint);
        }
        p.text_in(d.x + 28.0, d.y + d.h * 0.5 + 4.0, d.w - 34.0, Style { colour: ink, ..VALUE }, label);
        hit(s, b, Target::Create(t));
    }

    fn fader(&self, p: &mut Painter, s: &mut State, r: Rect, i: usize, volume: f32, tint: u32) {
        let lv = self.desk.meters.get(i).copied().unwrap_or_default();
        let pad = S2;
        let track = Rect::new(r.x, r.y + pad, r.w, r.h - pad * 2.0);
        // The scale: decibels where the fader puts them.
        for db in [0.0, -6.0, -12.0, -24.0, -36.0, -48.0] {
            let y = track.y + track.h * (1.0 - taper(10f32.powf(db / 20.0)));
            let t = if db == 0.0 { "0".to_owned() } else { format!("{}", db as i32) };
            p.rect(r.x + 17.0, y, r.w - 24.0, 1.0, 0.0, if db == 0.0 { kit::LINE } else { kit::LINE_SOFT });
            p.text(r.x, y + 3.0, TINY, &t);
        }
        let mx = r.x + r.w - 6.0;
        kit::meter(p, Rect::new(mx, track.y, 6.0, track.h), lv);
        let t = Target::Create(Cr::Fader(i));
        let groove = Rect::new(r.x + 18.0, track.y, r.w - 28.0, track.h);
        kit::fader(p, groove, taper(volume), tint, kit::lift(s, t));
        hit(s, r, Target::Create(Cr::Fader(i)));
    }

    /// The master's loudness, what it sounds like across the spectrum, and the one-tap fixes.
    fn loudness_panel(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.text(r.x, r.y + 22.0, kit::TITLE, "Loudness");
        let target = TARGETS[self.desk.target];
        let mut y = r.y + 34.0;
        let rep = self.desk.report.clone();
        let busy = self.desk.busy();
        let (big, colour) = match &rep {
            Some(r) if r.integrated.is_finite() => {
                let off = (r.integrated - target).abs();
                (
                    format!("{:.1}", r.integrated),
                    if off <= 1.0 {
                        SAFE
                    } else if off <= 3.0 {
                        HOT
                    } else {
                        TEXT
                    },
                )
            }
            Some(_) => ("silent".into(), DIM),
            None => ("--".into(), DIM),
        };
        let bw = p.text(r.x, y + 26.0, Style { colour, ..BIG }, &big);
        p.text(r.x + bw + S1, y + 26.0, Style { colour: DIM, ..VALUE }, "LUFS");
        let tp = rep.as_ref().map(|r| r.true_peak);
        let st = rep.as_ref().map(|r| r.short_max);
        let col = r.x + r.w * 0.58;
        let fmt =
            |v: Option<f32>, unit: &str| v.filter(|v| v.is_finite()).map_or("--".into(), |v| format!("{v:.1} {unit}"));
        p.text(col, y + 10.0, TINY, "True peak");
        let peak_ink = if tp.is_some_and(|t| t > CEILING) { OVER } else { TEXT };
        p.text(col, y + 22.0, Style { colour: peak_ink, ..VALUE }, &fmt(tp, "dBTP"));
        p.text(col, y + 34.0, TINY, "Loudest part");
        p.text(col, y + 46.0, VALUE, &fmt(st, "LUFS"));
        y += 54.0;
        // Loudness on a -30..0 scale with the target marked.
        let bar = Rect::new(r.x, y, r.w, 8.0);
        p.rect(bar.x, bar.y, bar.w, bar.h, 4.0, kit::INK0);
        let at = |l: f32| bar.x + bar.w * ((l + 30.0) / 30.0).clamp(0.0, 1.0);
        if let Some(i) = rep.as_ref().map(|r| r.integrated).filter(|v| v.is_finite()) {
            p.rect(bar.x, bar.y, at(i) - bar.x, bar.h, 4.0, colour);
        }
        p.rect(at(target) - 1.0, bar.y - 3.0, 2.0, bar.h + 6.0, 1.0, TEXT);
        y += 18.0;
        // Correlation from -1 to 1, its ends named under it.
        p.text(r.x, y + 12.0, TINY, "-1");
        p.text(r.x + r.w - p.text_width(TINY, "+1"), y + 12.0, TINY, "+1");
        let cb = Rect::new(r.x, y - 6.0, r.w, 6.0);
        p.rect(cb.x, cb.y, cb.w, cb.h, kit::R1, kit::INK0);
        p.rect(cb.x + cb.w * 0.5, cb.y - 2.0, 1.0, cb.h + 4.0, 0.0, kit::LINE);
        if let Some(c) = rep.as_ref().map(|r| r.correlation) {
            let ink = if c < 0.0 {
                OVER
            } else if c < 0.3 {
                HOT
            } else {
                SAFE
            };
            let x = (cb.x + cb.w * (c + 1.0) * 0.5 - 3.0).clamp(cb.x, cb.x + cb.w - 6.0);
            p.rect(x, cb.y - 2.0, 6.0, cb.h + 4.0, 3.0, ink);
        }
        let cw = p.text_width(TINY, "Side to side");
        p.text(r.x + (r.w - cw) * 0.5, y + 12.0, TINY, "Side to side");
        y += 18.0;
        // The spectrum, and the moves that would even it out.
        let buttons = TOUCH * 2.0 + S2;
        let sh = (r.y + r.h - buttons - S2 - 14.0 - y).clamp(0.0, 180.0);
        if sh >= 20.0 {
            let sp = Rect::new(r.x, y, r.w, sh);
            p.rect(sp.x, sp.y, sp.w, sp.h, kit::R2, kit::INK0);
            if let Some(rep) = &rep {
                let w = sp.w / BANDS.len() as f32;
                for (n, &db) in rep.spectrum.iter().enumerate() {
                    let h = ((db + 60.0) / 60.0).clamp(0.0, 1.0) * (sp.h - S2);
                    let c =
                        if self.desk.moves.iter().any(|m| m.freq == BANDS[n]) { HOT } else { fade(kit::NOTE, 0xc0) };
                    p.rect(sp.x + n as f32 * w + 1.0, sp.y + sp.h - S1 - h, (w - 2.0).max(1.0), h, 1.5, c);
                }
            } else {
                let hint = if busy { "Measuring..." } else { "Measure to see the spectrum" };
                kit::centred(p, sp, Style { colour: kit::TEXT3, ..SMALL }, hint);
            }
            y += sh + S1;
            let moves: Vec<String> =
                self.desk.moves.iter().map(|m| format!("{:+.0} dB @ {}", m.gain, hz(m.freq))).collect();
            let line =
                if moves.is_empty() && rep.is_some() { "Balanced: no EQ moves".to_owned() } else { moves.join("   ") };
            p.text_in(r.x, y + 10.0, r.w, Style { colour: HOT, ..TINY }, &line);
            y += 14.0;
        }
        let by = (r.y + r.h - buttons).min(y + S3);
        let half = (r.w - S2) * 0.5;
        let label = if busy && self.desk.passes == 0 { "Measuring" } else { "Measure" };
        chip(p, s, Rect::new(r.x, by, half, TOUCH), label, false, Cr::Master(0));
        chip(p, s, Rect::new(r.x + half + S2, by, half, TOUCH), &format!("Target {target:.0}"), false, Cr::Master(2));
        let label = if self.desk.passes > 0 { "Mastering" } else { "Auto master" };
        let auto = Rect::new(r.x, by + TOUCH + S2, half, TOUCH);
        kit::tool(p, s, auto, (Some(Icon::Wand), label), Look::Main(SUGAR), Target::Create(Cr::Master(1)));
        chip(p, s, Rect::new(r.x + half + S2, by + TOUCH + S2, half, TOUCH), "Apply EQ", false, Cr::Master(3));
    }

    /// The open insert: its strip's slots to switch between, its effect, its picture and its knobs.
    fn insert_panel(&mut self, p: &mut Painter, s: &mut State, r: Rect, i: usize, k: u8) {
        let ins = self.project.strips[i].inserts[usize::from(k)];
        let tint = tint_of(i);
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK1);
        let back = Rect::new(r.x + S2, r.y + S2, 92.0, TOUCH);
        kit::tool(p, s, back, (Some(Icon::Left), "Mixer"), Look::Quiet, Target::Create(Cr::InsertClose));
        let mut x = back.x + back.w + S3;
        let name = &self.project.strips[i].name;
        p.rect(x, r.y + S2 + 14.0, 4.0, 20.0, 2.0, tint);
        x += S2 + p.text_in(x + S2, r.y + S2 + 30.0, 140.0, kit::TITLE, name) + S3;
        for n in 0..3u8 {
            let kind = self.project.strips[i].inserts[usize::from(n)].kind;
            let label = format!("{} {}", n + 1, if kind > 0 { INSERTS[usize::from(kind)] } else { "-" });
            let w = (p.text_width(SMALL, &label) + 24.0).max(TOUCH + 16.0);
            if x + w > r.x + r.w - 140.0 {
                break;
            }
            x = chip(p, s, Rect::new(x, r.y + S2, w, TOUCH), &label, n == k, Cr::Insert(i, n)) + S1;
        }
        let kind = INSERTS[usize::from(ins.kind)];
        let kw = 128.0;
        chip(
            p,
            s,
            Rect::new(r.x + r.w - kw - S2, r.y + S2, kw, TOUCH),
            &format!("{kind}  >"),
            ins.kind > 0,
            Cr::InsertKind,
        );
        let body = Rect::new(r.x + S2, r.y + S2 + TOUCH + S3, r.w - S4, r.h - TOUCH - S2 * 2.0 - S3);
        let descs = render::insert_descs(ins.kind);
        if descs.is_empty() {
            kit::empty(p, body, Icon::Plus, "No effect here", "Step one on with the button at the top right");
            return;
        }
        let pictured = matches!(ins.kind, EQ | COMP | LIMIT);
        let (graph, knobs) = if !pictured {
            (None, body)
        } else if body.w >= body.h * 1.4 {
            let gw = (body.w * 0.58).floor();
            (Some(Rect::new(body.x, body.y, gw, body.h)), Rect::new(body.x + gw + S3, body.y, body.w - gw - S3, body.h))
        } else {
            let gh = (body.h * 0.5).floor();
            (Some(Rect::new(body.x, body.y, body.w, gh)), Rect::new(body.x, body.y + gh + S3, body.w, body.h - gh - S3))
        };
        if let Some(g) = graph {
            kit::well(p, g);
            let g = Rect::new(g.x + 30.0, g.y + S3, g.w - 30.0 - S3, g.h - S3 - 20.0);
            match ins.kind {
                EQ => self.eq_picture(p, s, g, &ins, i, tint),
                _ => self.transfer_picture(p, g, &ins, i, tint),
            }
        }
        // Knobs in a grid, each at least a touch wide.
        let n = descs.len();
        let cell_w = 84.0f32.min(knobs.w).max(TOUCH + S4);
        let cols = ((knobs.w / cell_w).floor() as usize).clamp(1, n);
        let rows = n.div_ceil(cols);
        let cell_h = (knobs.h / rows as f32).clamp(TOUCH + 24.0, 104.0);
        let cw = knobs.w / cols as f32;
        for (m, d) in descs.iter().enumerate() {
            let (cx, cy) = (knobs.x + (m % cols) as f32 * cw, knobs.y + (m / cols) as f32 * cell_h);
            let u = ins.knobs[m];
            let v = d.from_unit(u);
            let centred = d.min < 0.0 && d.max > 0.0;
            let value = knob_value(d.name, v);
            let k = kit::Knob { name: d.name, value: &value, u, from: if centred { 0.5 } else { 0.0 }, hue: tint };
            let cell = Rect::new(cx + S1, cy, cw - S2, cell_h - S1);
            kit::turner(p, s, cell, &k, Target::Create(Cr::Knob(m as u8)));
        }
    }

    fn eq_picture(&mut self, p: &mut Painter, s: &mut State, g: Rect, ins: &Insert, i: usize, tint: u32) {
        self.desk.graph = g;
        let mid = g.y + g.h * 0.5;
        for f in [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0] {
            let x = g.x + g.w * place_of(f);
            p.rect(x, g.y, 1.0, g.h, 0.0, GRID);
            let t = hz(f);
            p.text(x - p.text_width(TINY, &t) * 0.5, g.y + g.h + 14.0, TINY, &t);
        }
        for db in [-12.0f32, -6.0, 0.0, 6.0, 12.0] {
            let y = mid - db / EQ_DB * g.h * 0.5;
            p.rect(g.x, y, g.w, 1.0, 0.0, if db == 0.0 { kit::LINE } else { GRID });
            let t = if db == 0.0 { "0".to_owned() } else { format!("{db:+.0}") };
            p.text(g.x - p.text_width(TINY, &t) - S1, y + 3.0, TINY, &t);
        }
        // The song's spectrum behind the master's EQ, once measured.
        if let Some(rep) = self.desk.report.as_ref().filter(|_| i == 0) {
            for (n, &db) in rep.spectrum.iter().enumerate() {
                let x = g.x + g.w * place_of(BANDS[n]);
                let h = ((db + 60.0) / 60.0).clamp(0.0, 1.0) * g.h * 0.6;
                p.rect(x - 2.0, g.y + g.h - h, 4.0, h, 2.0, fade(rgb(0xffffff), 0x0c));
            }
        }
        let params: Vec<f32> = EQ_PARAMS.iter().zip(ins.knobs).map(|(d, u)| d.from_unit(u)).collect();
        let steps = (g.w / 5.0).max(2.0) as usize;
        let freqs: Vec<f32> = (0..=steps).map(|n| freq_at(n as f32 / steps as f32)).collect();
        let mut gains = vec![0.0; freqs.len()];
        eq_curve(&params, &freqs, &mut gains);
        let y_of = |db: f32| mid - (db / EQ_DB).clamp(-1.05, 1.05) * g.h * 0.5;
        let dx = g.w / steps as f32;
        look::curve(p, steps, mid, tint, |n| (g.x + n as f32 * dx, y_of(gains[n])));
        // Each band as a node dragged by touch: across for frequency, up and down for gain.
        for b in 0..5u8 {
            let (f, gk) = band_knobs(b);
            let x = g.x + g.w * place_of(params[f]);
            // The low cut has no gain: its node rides on the curve.
            let y = gk.map_or_else(
                || {
                    let mut at = [0.0];
                    eq_curve(&params, &[params[f]], &mut at);
                    y_of(at[0])
                },
                |gk| y_of(params[gk]),
            );
            let down = s.pressed(Target::Create(Cr::Eq(b)));
            let rad = if down { 11.0 } else { 9.0 };
            p.glow(x - rad, y - rad, rad * 2.0, rad * 2.0, rad, 10.0, fade(tint, if down { 0x90 } else { 0x40 }));
            p.outlined(x - rad, y - rad, rad * 2.0, rad * 2.0, rad, kit::INK1, 2.0, tint);
            let label = ["C", "L", "1", "2", "H"][usize::from(b)];
            kit::centred(
                p,
                Rect::new(x - rad, y - rad, rad * 2.0, rad * 2.0),
                Style::new(9.0, Weight::Bold, TEXT),
                label,
            );
            hit(s, Rect::new(x - TOUCH * 0.5, y - TOUCH * 0.5, TOUCH, TOUCH), Target::Create(Cr::Eq(b)));
        }
    }

    /// Level in against level out: the compressor's knee and ratio, or the limiter's drive and ceiling, with the
    /// strip's live level riding on it.
    fn transfer_picture(&self, p: &mut Painter, g: Rect, ins: &Insert, i: usize, tint: u32) {
        let side = g.w.min(g.h);
        let g = Rect::new(g.x + (g.w - side) * 0.5, g.y, side, side);
        let (lo, hi) = (-60.0f32, 6.0f32);
        let at = |db: f32| ((db - lo) / (hi - lo)).clamp(0.0, 1.0);
        for db in [-48.0f32, -36.0, -24.0, -12.0, 0.0] {
            let (x, y) = (g.x + g.w * at(db), g.y + g.h * (1.0 - at(db)));
            p.rect(x, g.y, 1.0, g.h, 0.0, if db == 0.0 { kit::LINE } else { GRID });
            p.rect(g.x, y, g.w, 1.0, 0.0, if db == 0.0 { kit::LINE } else { GRID });
            let t = format!("{}", db as i32);
            p.text(x - p.text_width(TINY, &t) * 0.5, g.y + g.h + 14.0, TINY, &t);
            p.text(g.x - p.text_width(TINY, &t) - S1, y + 3.0, TINY, &t);
        }
        p.line((g.x, g.y + g.h), (g.x + g.w, g.y), 1.0, kit::LINE);
        let descs: &[djsugar_studio::param::Desc] = if ins.kind == COMP { &COMP_PARAMS } else { &LIMIT_PARAMS };
        let params: Vec<f32> = descs.iter().zip(ins.knobs).map(|(d, u)| d.from_unit(u)).collect();
        let out = |db: f32| if ins.kind == COMP { comp_out(&params, db) } else { (db + params[2]).min(params[0]) };
        let steps = 48;
        let pt = |n: usize| {
            let db = lo + (hi - lo) * n as f32 / steps as f32;
            (g.x + g.w * at(db), g.y + g.h * (1.0 - at(out(db))))
        };
        look::curve(p, steps, g.y + g.h, tint, pt);
        let mark = if ins.kind == COMP { params[0] } else { params[0] - params[2] };
        let mx = g.x + g.w * at(mark);
        p.rect(mx, g.y, 1.0, g.h, 0.0, fade(tint, 0x60));
        let label = if ins.kind == COMP { "Threshold" } else { "Ceiling" };
        p.text(mx + S1, g.y + 12.0, Style { colour: tint, ..TINY }, label);
        if let Some(&(level, _)) = self.desk.meters.get(i).filter(|m| m.0 > 1e-4) {
            let db = 20.0 * level.log10();
            let (x, y) = (g.x + g.w * at(db), g.y + g.h * (1.0 - at(out(db))));
            p.glow(x - 6.0, y - 6.0, 12.0, 12.0, 6.0, 8.0, fade(TEXT, 0x80));
            p.rect(x - 4.0, y - 4.0, 8.0, 8.0, 4.0, TEXT);
        }
    }
}

/// Interleaved stereo as its two channels.
fn split(frames: &[f32]) -> (Vec<f32>, Vec<f32>) {
    frames.as_chunks::<2>().0.iter().map(|&[l, r]| (l, r)).unzip()
}

fn pan_text(pan: f32) -> String {
    match (pan * 100.0).round() as i32 {
        0 => "C".into(),
        v if v < 0 => format!("L{}", -v),
        v => format!("R{v}"),
    }
}

fn hz(f: f32) -> String {
    if f >= 1000.0 { format!("{}k", (f / 100.0).round() / 10.0) } else { format!("{f:.0}") }
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::View;

    #[test]
    fn the_fader_taper_runs_on_decibels_and_back() {
        assert_eq!(taper(1.0), 1.0);
        assert_eq!(taper(0.0), 0.0);
        assert!((taper(0.5) - (1.0 - 6.02 / 60.0)).abs() < 1e-3, "half the gain is 6 dB down");
        for u in [0.1, 0.5, 0.9] {
            assert!((taper(gain(u)) - u).abs() < 1e-5);
        }
    }

    #[test]
    fn eq_bands_drag_by_touch_and_every_mixer_control_is_touch_sized_on_a_phone() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::MIXER;
        paint_at(&mut s, 890.0, 411.0);
        let small = s
            .hits
            .iter()
            .filter(|h| {
                matches!(h.target, Target::Create(Cr::Fader(_) | Cr::Pan(_) | Cr::StripMute(_) | Cr::Insert(..)))
            })
            .find(|h| h.rect.w < TOUCH - 0.5 || h.rect.h < TOUCH - 0.5);
        assert!(small.is_none(), "every strip control is at least a touch: {small:?}");
        assert!(s.rect_of(Target::Create(Cr::Master(1))).is_some(), "auto-master is beside the strips");
        s.create.project.strips[0].inserts[0] = Insert::new(EQ);
        s.create.insert = Some((0, 0));
        paint_at(&mut s, 890.0, 411.0);
        let r = s.rect_of(Target::Create(Cr::Eq(2))).expect("the first bell is on the curve");
        let (x, y) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(Cr::Eq(2), (x, y));
        s.create_drag(Cr::Eq(2), x + 40.0, y - 50.0);
        s.create_release(Cr::Eq(2), (x + 40.0, y - 50.0));
        let k = s.create.project.strips[0].inserts[0].knobs;
        assert!(EQ_PARAMS[4].from_unit(k[4]) > 3.0, "dragged up, the bell boosts");
        assert!(EQ_PARAMS[3].from_unit(k[3]) > 500.0, "dragged right, it rises in frequency");
    }

    #[test]
    fn auto_master_brings_the_song_to_the_target_under_the_ceiling() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.desk.target = 0;
        s.with_create(|c, s| c.desk_press(s, 1));
        for _ in 0..600 {
            s.with_create(|c, s| c.desk_tick(s));
            if !s.create.desk.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let rep = s.create.desk.report.clone().expect("measured");
        assert!((rep.integrated - TARGETS[0]).abs() < 1.5, "{rep:?}");
        assert!(rep.true_peak <= CEILING + 0.6, "{rep:?}");
        assert_eq!(s.create.project.strips[0].inserts[2].kind, LIMIT);
    }

    /// A picture's name and the insert open in it: strip, slot and kind.
    type Shot = (&'static str, Option<(usize, u8, u8)>);

    /// The mixer and its effect panels as pictures, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn mixer_shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let frames = render::render(&crate::create::template(1), What::Pattern(0), render::RATE);
        let (l, r) = split(&frames);
        let report = loudness::measure(&l, &r, render::RATE as f32);
        let open: [Shot; 5] = [
            ("mixer", None),
            ("measured", None),
            ("eq", Some((0, 0, EQ))),
            ("comp", Some((1, 0, COMP))),
            ("limit", Some((0, 2, LIMIT))),
        ];
        for (size, w, h, scale) in [("phone", 2316u32, 1080u32, 2.6f32), ("desktop", 1920, 1080, 1.0)] {
            for (name, ins) in open {
                let mut s = State::new(None, |_| None, None, 48_000);
                s.view = View::Create;
                s.create.section = super::super::MIXER;
                let n = s.create.project.strips.len();
                s.create.desk.meters = (0..n).map(|i| (0.7 / (i + 1) as f32, 0.9 / (i + 1) as f32)).collect();
                if name != "mixer" {
                    s.create.desk.moves = loudness::suggest(&report.spectrum);
                    s.create.desk.report = Some(report.clone());
                }
                s.create.project.strips[1].inserts[0] = Insert::new(COMP);
                if let Some((i, k, kind)) = ins {
                    let mut x = Insert::new(kind);
                    if kind == EQ {
                        (x.knobs[2], x.knobs[4], x.knobs[7], x.knobs[0]) = (0.6, 0.35, 0.62, 0.05);
                    }
                    s.create.project.strips[i].inserts[usize::from(k)] = x;
                    s.create.insert = Some((i, k));
                }
                let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../../res/fonts/Inter.ttf")));
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w as f32 / scale, h as f32 / scale);
                let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
                gpu.render(&mut p, 0);
                gpu.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for c in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[c[2], c[1], c[0]]);
                        }
                    }
                    std::fs::write(format!("{dir}/{name}_{size}.ppm"), out).unwrap();
                });
            }
        }
    }
}
