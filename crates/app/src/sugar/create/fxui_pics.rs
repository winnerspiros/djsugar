//! The pictures of the effect panels: an equalizer's curve over the live spectrum, a compressor's transfer curve with
//! the level riding on it, what the other dynamics take off, a stereo tool's live field. Any other effect is run off
//! the screen's thread on a test sound with the knobs as they stand, and what came out is drawn.

use std::ops::Range;
use std::sync::{Arc, Mutex};

use djsugar_studio::fx::{
    Block, EffectKind, EffectSpec, GATE_STEPS, Group, MOST, PARAM_EQ_BAND, PARAM_EQ_BANDS, SHAPER_POINTS, Transport,
    WARP_POINTS, comp_out, eq_curve, param_eq_curve, shaper_curve, warp_curve,
};
use djsugar_studio::loudness::Analyser;
use djsugar_studio::param::{ParamId, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight};

use super::fxui::{Fx, hz};
use super::kit::{self, S1, S2, S3, S4};
use super::mixer::{HOT, OVER, SAFE, TINY};
use super::{Cr, Create, Grab, SMALL, TEXT, TOUCH, fade, hit};
use crate::create::{Insert, KNOBS, effect_kind, look};
use crate::state::{State, Target};

const GRID: u32 = look::SIXTEENTH;
/// The room a level meter takes at the end of a picture.
const METER: f32 = 18.0;
/// The decibels either side of flat an equalizer's picture spans.
const EQ_DB: f32 = 24.0;
/// Points across the live spectrum, and what it falls a frame in dB.
const POINTS: usize = 128;
const FALL: f32 = 1.2;
/// The live samples looked at.
const LOOK: usize = Analyser::FRAMES;
/// Frames of level kept going by.
const PAST: usize = 160;

/// The strip's sound as it plays now, for the pictures and the LEVEL page.
#[derive(Debug, Default)]
pub(super) struct Ear {
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    analyser: Option<Analyser>,
    pub spectrum: Vec<f32>,
    /// How much had been played when last looked.
    seen: u64,
}

/// The level and what was taken off it lately, for one slot.
#[derive(Debug, Default)]
pub(super) struct Past {
    of: (usize, u8),
    at: usize,
    all: Vec<(f32, f32)>,
}

/// What a probe of an effect gave.
#[derive(Clone, Debug, PartialEq)]
enum Shown {
    /// Out against in, from -1 to 1.
    Shape(Vec<f32>),
    /// The peaks of each side after a click, over so many seconds.
    Tail(Vec<[f32; 2]>, f32),
    /// Decibels over the spectrum, between two frequencies.
    Response(Vec<f32>, (f32, f32)),
    /// The level of each side over a bar of hits.
    Motion(Vec<[f32; 2]>),
    /// Decibels over the spectrum at moments of a sweep, a row after another.
    Sweep(Vec<f32>, usize),
}

/// The knobs a probe was made with: the effect, each knob and the tempo.
type Asked = (u8, [f32; KNOBS], f32);

/// The last probe drawn and the one under way.
#[derive(Debug, Default)]
pub(super) struct Probe {
    done: Option<(Asked, Shown)>,
    #[allow(clippy::type_complexity, reason = "a slot the prober's thread fills once")]
    job: Option<(Asked, Arc<Mutex<Option<Shown>>>)>,
}

const RATE: f32 = 48_000.0;
/// Points of a shape, columns of a tail or a motion, and a sweep's moments and bands.
const SHAPE: usize = 96;
const COLUMNS: usize = 160;
const MOMENTS: usize = 48;
const BANDS: usize = 40;
/// The samples each of a sweep's moments is heard over, and how loud each tone of it is.
const WINDOW: usize = 4096;
const TONE: f32 = 0.05;

/// Runs `spec` over `left` and `right` as the mixer would, at `bpm`.
fn through(spec: &EffectSpec, bpm: f32, left: &mut [f32], right: &mut [f32]) {
    let Some(mut fx) = spec.build(RATE) else { return };
    let per = f64::from(bpm) / 60.0 / f64::from(RATE);
    for (n, (l, r)) in left.chunks_mut(MOST).zip(right.chunks_mut(MOST)).enumerate() {
        let transport = Transport { bpm: f64::from(bpm), beat: (n * MOST) as f64 * per, playing: true };
        fx.process(Block { left: l, right: r, key: None, transport });
    }
}

/// The loudest sample of each of `n` stretches of `x`.
pub(super) fn peaks(x: &[f32], n: usize) -> impl Iterator<Item = f32> + '_ {
    x.chunks(x.len().div_ceil(n).max(1)).map(|c| c.iter().fold(0.0f32, |m, v| m.max(v.abs())))
}

/// Band `b`'s tone in a sweep, from 150 Hz to 14 kHz.
fn tone_of(b: usize) -> f32 {
    150.0 * (14_000.0f32 / 150.0).powf(b as f32 / (BANDS - 1) as f32)
}

/// Every band's tone at once, each turned by a phasor so no sine is worked out twice.
fn tones(n: usize) -> Vec<f32> {
    let mut out = vec![0.0; n];
    for b in 0..BANDS {
        let (s, c) = (std::f32::consts::TAU * tone_of(b) / RATE).sin_cos();
        let (mut x, mut y) = (b as f32 * 2.4).sin_cos();
        for v in &mut out {
            (x, y) = (x * c + y * s, y * c - x * s);
            *v += x * TONE;
        }
    }
    out
}

/// How `kind` is probed; none for one drawn from the live sound.
fn probe(kind: &EffectKind, spec: &EffectSpec, bpm: f32) -> Option<Shown> {
    use EffectKind::{Air, Amp, Backwards, Bass, Heat, Smear, Tape, Throw, Vinyl};
    // Smear leaves every frequency as loud as it was: what it does shows in time, as an echo's does.
    let group = if *kind == Smear { Group::Delay } else { kind.group()? };
    Some(match group {
        // What colours by frequency more than by level: a tone in every band, quiet and then heard again.
        Group::Drive if matches!(kind, Air | Bass | Tape | Amp | Heat | Vinyl) => {
            let mut l = tones(WINDOW * 3);
            let mut r = l.clone();
            through(spec, bpm, &mut l, &mut r);
            Shown::Response(
                (0..BANDS).map(|b| tone_level(&l[WINDOW * 2..], b)).collect(),
                (tone_of(0), tone_of(BANDS - 1)),
            )
        }
        Group::Drive => {
            // A slow full-scale sine: its rise from the bottom to the top is the shape.
            let n = (RATE / 40.0) as usize;
            let mut l: Vec<f32> = (0..n * 4).map(|i| (i as f32 / n as f32 * std::f32::consts::TAU).sin()).collect();
            let mut r = l.clone();
            through(spec, bpm, &mut l, &mut r);
            let at = |k: usize| {
                let x = k as f32 / (SHAPE - 1) as f32 * 2.0 - 1.0;
                n * 3 + ((x.asin() / std::f32::consts::TAU + 1.0).fract() * n as f32) as usize
            };
            Shown::Shape((0..SHAPE).map(|k| l[at(k).min(l.len() - 1)]).collect())
        }
        Group::Delay | Group::Reverb => {
            let mut l = vec![0.0; (RATE * 6.0) as usize];
            // A tick; for Backwards half a beat that dies away, so that what comes back is seen to grow.
            let long = if *kind == Backwards { (RATE * 30.0 / bpm.max(20.0)) as usize } else { 240 };
            for (i, v) in l.iter_mut().take(long).enumerate() {
                *v = (1.0 - i as f32 / long as f32) * if i % 2 == 0 { 1.0 } else { -0.4 };
            }
            let mut r = l.clone();
            // Throw echoes only what is thrown: its picture is of the tick thrown all the way.
            let mut spec = spec.clone();
            if let (Throw, Some(throw)) = (kind, spec.params.first_mut()) {
                *throw = 1.0;
            }
            through(&spec, bpm, &mut l, &mut r);
            // As long as it sounds on, by halves of six seconds.
            let last = l.iter().zip(&r).rposition(|(a, b)| a.abs().max(b.abs()) > 2e-3).unwrap_or(0);
            let mut n = l.len();
            while n / 2 > last && n > 24_000 {
                n /= 2;
            }
            Shown::Tail(
                peaks(&l[..n], COLUMNS).zip(peaks(&r[..n], COLUMNS)).map(|(a, b)| [a, b]).collect(),
                n as f32 / RATE,
            )
        }
        Group::Eq | Group::Filter => {
            let mut l = vec![0.0; LOOK];
            l[0] = 1.0;
            let mut r = l.clone();
            through(spec, bpm, &mut l, &mut r);
            let at = |k: usize| level(&l, freq_at(k as f32 / (POINTS - 1) as f32));
            Shown::Response((0..POINTS).map(at).collect(), (20.0, 20_000.0))
        }
        Group::Modulation => {
            // A tone in every band, each heard again at every moment: what a sweep does to it shows at once.
            let n = (RATE * 60.0 / bpm.max(20.0) * 8.0) as usize;
            let mut l = tones(n + WINDOW);
            let mut r = l.clone();
            through(spec, bpm, &mut l, &mut r);
            let mut all = Vec::with_capacity(MOMENTS * BANDS);
            for m in 0..MOMENTS {
                let at = n * m / MOMENTS;
                all.extend((0..BANDS).map(|b| tone_level(&l[at..at + WINDOW], b)));
            }
            Shown::Sweep(all, BANDS)
        }
        Group::Beat => {
            // A hit on every beat, dying away: what is said twice, backwards or slowed down shows.
            let beat = (RATE * 60.0 / bpm.max(20.0)) as usize;
            let hit = |i: usize| (1.0 - (i % beat) as f32 / beat as f32).powi(2);
            let mut l: Vec<f32> =
                (0..beat * 4).map(|i| hit(i) * (i as f32 * 440.0 / RATE * std::f32::consts::TAU).sin()).collect();
            let mut r = l.clone();
            through(spec, bpm, &mut l, &mut r);
            Shown::Motion(peaks(&l, COLUMNS).zip(peaks(&r, COLUMNS)).map(|(a, b)| [a, b]).collect())
        }
        _ => return None,
    })
}

/// The level in dB of band `b`'s tone in `x`, against the tone as it went in.
fn tone_level(x: &[f32], b: usize) -> f32 {
    level(&x[..WINDOW], tone_of(b)) - 20.0 * (WINDOW as f32 * TONE * 0.5).log10()
}

/// The level in dB of impulse response `x` at `f`.
fn level(x: &[f32], f: f32) -> f32 {
    let w = std::f32::consts::TAU * f / RATE;
    let k = 2.0 * w.cos();
    let (mut a, mut b) = (0.0f64, 0.0f64);
    for &v in x {
        (a, b) = (f64::from(v) + f64::from(k) * a - b, a);
    }
    let power = a * a + b * b - f64::from(k) * a * b;
    (10.0 * power.max(1e-12).log10()) as f32
}

/// Frequency and the place across a picture, 20 Hz to 20 kHz on a log scale.
fn freq_at(u: f32) -> f32 {
    20.0 * 1000f32.powf(u)
}

fn place_of(f: f32) -> f32 {
    (f / 20.0).max(1e-3).log10() / 3.0
}

/// Each band of equalizer `kind`: its knobs for frequency, gain and Q.
fn bands(kind: &EffectKind) -> Vec<(usize, Option<usize>, Option<usize>)> {
    match kind {
        EffectKind::Eq => {
            vec![(0, None, None), (1, Some(2), None), (3, Some(4), Some(5)), (6, Some(7), Some(8)), (9, Some(10), None)]
        }
        EffectKind::ParamEq => (0..PARAM_EQ_BANDS)
            .map(|b| (b * PARAM_EQ_BAND + 1, Some(b * PARAM_EQ_BAND + 2), Some(b * PARAM_EQ_BAND + 3)))
            .collect(),
        _ => Vec::new(),
    }
}

/// The knobs an effect's picture sets by drawing over it, one a column: they need no dials.
pub(super) fn drawn(kind: &EffectKind) -> Range<usize> {
    match kind {
        EffectKind::StepGate | EffectKind::Replay => 0..GATE_STEPS,
        EffectKind::Warp => 0..2 * WARP_POINTS,
        EffectKind::Shaper => 0..SHAPER_POINTS,
        _ => 0..0,
    }
}

/// Where curve `lane` of a warp is drawn in its picture `g`: the level over the time.
fn warp_lane(g: Rect, lane: usize) -> Rect {
    let h = (g.h - 4.0 * S2) * 0.5;
    Rect::new(g.x + S2, g.y + S2 + lane as f32 * (h + 2.0 * S2), g.w - 2.0 * S2, h)
}

/// The two knobs an effect's picture turns by dragging it, across and up: those that shape it most.
fn pads(kind: &EffectKind, spec: &EffectSpec) -> Option<(u8, u8)> {
    Some(match kind {
        EffectKind::Distortion => (2, 0),
        EffectKind::Filter | EffectKind::Delay | EffectKind::Backwards => (1, 2),
        EffectKind::Phaser => (2, 1),
        EffectKind::Clipper => (1, 0),
        EffectKind::Compressor => (0, 1),
        EffectKind::Limiter => (2, 0),
        EffectKind::Gate => (3, 0),
        EffectKind::Duck => (2, 0),
        EffectKind::Width => (2, 0),
        // The chains and the three-band tools by what shapes them most, not by their first two knobs.
        EffectKind::Strip => (9, 10),
        EffectKind::Rig => (3, 13),
        EffectKind::Voice => (2, 6),
        EffectKind::Drums => (0, 2),
        EffectKind::Master => (4, 3),
        EffectKind::Heat => (3, 4),
        EffectKind::Imager => (4, 2),
        EffectKind::Tilt => (1, 0),
        // Drawn, played by ear, or dragged by its own handles.
        EffectKind::StepGate
        | EffectKind::Replay
        | EffectKind::Warp
        | EffectKind::Shaper
        | EffectKind::Multiband
        | EffectKind::Tuner => return None,
        _ => {
            let mut smooth = (0..spec.descs().len()).filter(|&n| spec.choices(n).is_none());
            (smooth.next()? as u8, smooth.next()? as u8)
        }
    })
}

/// A line through `y(0..=n)` across `g`, a thin column a step so it costs one shape each, filled to `floor` in
/// `under` when it has a colour.
pub(super) fn trace(p: &mut Painter, g: Rect, n: usize, y: impl Fn(usize) -> f32, ink: u32, floor: f32, under: u32) {
    let dx = g.w / n as f32;
    let mut a = y(0);
    for k in 0..n {
        let b = y(k + 1);
        let x = g.x + k as f32 * dx;
        if under != 0 {
            let mid = (a + b) * 0.5;
            // Side by side to the hair: laid over one another they would show as stripes.
            p.rect(x, mid.min(floor), dx, (floor - mid).abs(), 0.0, under);
        }
        p.line((x, a), (x + dx, b), 2.0, ink);
        a = b;
    }
}

/// `v` read `u` of the way along, straight between its points.
fn along(v: &[f32], u: f32) -> f32 {
    let at = u.clamp(0.0, 1.0) * (v.len() - 1) as f32;
    let k = (at as usize).min(v.len().saturating_sub(2));
    v[k] + (v[k + 1] - v[k]) * (at - k as f32)
}

/// The frequency lines and their numbers under `g`.
pub(super) fn freq_grid(p: &mut Painter, g: Rect) {
    for f in [50.0, 100.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0] {
        let x = g.x + g.w * place_of(f);
        p.rect(x, g.y, 1.0, g.h, 0.0, GRID);
        let t = hz(f);
        p.text(x - p.text_width(TINY, &t) * 0.5, g.y + g.h + 11.0, TINY, &t);
    }
}

fn db_grid(p: &mut Painter, g: Rect, y_of: impl Fn(f32) -> f32, marks: &[f32]) {
    for &db in marks {
        let y = y_of(db);
        p.rect(g.x, y, g.w, 1.0, 0.0, if db == 0.0 { kit::LINE } else { GRID });
        let t = format!("{db:.0}");
        p.text(g.x - p.text_width(TINY, &t) - S1, y + 3.0, TINY, &t);
    }
}

impl Ear {
    /// Listens to the watched strip; false when nothing new played since.
    fn hear(&mut self, live: Option<&crate::create::live::Live>) -> bool {
        self.take(live, |live, l, r| live.scope(l, r))
    }

    /// Listens to the master, whichever strip is watched.
    pub(super) fn hear_master(&mut self, live: Option<&crate::create::live::Live>) {
        self.take(live, |live, l, r| live.master_scope(l, r));
    }

    fn take(
        &mut self,
        live: Option<&crate::create::live::Live>,
        newest: impl Fn(&crate::create::live::Live, &mut [f32], &mut [f32]) -> u64,
    ) -> bool {
        self.left.resize(LOOK, 0.0);
        self.right.resize(LOOK, 0.0);
        let Some(live) = live.filter(|l| l.playing()) else {
            self.spectrum.iter_mut().for_each(|v| *v = (*v - FALL * 2.0).max(-120.0));
            self.left.fill(0.0);
            self.right.fill(0.0);
            return false;
        };
        let now = newest(live, &mut self.left, &mut self.right);
        if std::mem::replace(&mut self.seen, now) == now {
            return false;
        }
        let analyser = self.analyser.get_or_insert_with(|| Analyser::new(live.rate(), POINTS));
        let got = analyser.read(&self.left, &self.right, FALL);
        self.spectrum.clear();
        self.spectrum.extend_from_slice(got);
        true
    }

    /// The live spectrum from the bottom of `g`, -78 dB there and 0 at the top.
    pub fn draw(&self, p: &mut Painter, g: Rect, colour: u32) {
        let n = self.spectrum.len();
        for (k, &db) in self.spectrum.iter().enumerate() {
            let h = ((db + 78.0) / 78.0).clamp(0.0, 1.0) * g.h;
            if h > 1.0 {
                let w = g.w / n as f32;
                p.rect(g.x + k as f32 * w, g.y + g.h - h, w + 0.4, h, 0.0, colour);
            }
        }
    }

    /// The newest samples as a wave, held still by starting where the sound rises through nothing.
    pub fn wave(&self, p: &mut Painter, g: Rect, colour: u32) {
        let (l, r) = (&self.left, &self.right);
        let n = l.len() / 2;
        if n == 0 {
            return;
        }
        let mid = |i: usize| (l[i] + r[i]) * 0.5;
        let from = (1..n).find(|&i| mid(i - 1) <= 0.0 && mid(i) > 0.0).unwrap_or(0);
        let y = |k: usize| g.y + g.h * 0.5 - mid((from + k * n / 160).min(l.len() - 1)).clamp(-1.0, 1.0) * g.h * 0.48;
        trace(p, g, 160, y, colour, 0.0, 0);
    }

    /// The stereo field: middle up, sides across, the newest samples brightest.
    pub fn field(&self, p: &mut Painter, g: Rect, colour: u32) {
        let side = g.w.min(g.h);
        let (cx, cy, k) = (g.x + g.w * 0.5, g.y + g.h * 0.5, side * 0.5);
        for (a, b) in [((-0.5, -0.5), (0.5, 0.5)), ((-0.5, 0.5), (0.5, -0.5))] {
            p.line((cx + a.0 * side, cy + a.1 * side), (cx + b.0 * side, cy + b.1 * side), 1.0, GRID);
        }
        p.rect(cx, cy - k, 1.0, side, 0.0, GRID);
        let n = self.left.len();
        for i in (0..n).step_by(8) {
            let (l, r) = (self.left[i], self.right[i]);
            let (x, y) = ((r - l) * std::f32::consts::FRAC_1_SQRT_2, (l + r) * std::f32::consts::FRAC_1_SQRT_2);
            if x == 0.0 && y == 0.0 {
                continue;
            }
            let ink = fade(colour, 0x30 + (0xb0 * i / n) as u32);
            p.rect(cx + x.clamp(-1.0, 1.0) * k - 1.0, cy - y.clamp(-1.0, 1.0) * k - 1.0, 2.0, 2.0, 0.0, ink);
        }
    }
}

impl Create {
    /// Listens to strip `i` for this frame's pictures.
    pub(super) fn listen(&mut self, i: usize) {
        if let Some(live) = &self.live {
            live.watch(i);
        }
        self.ear.hear(self.live.as_ref());
    }

    /// A band of the open equalizer dragged: across for its frequency, up and down for its gain.
    pub(super) fn node_drag(&mut self, b: u8, x: f32, y: f32) {
        let Some((i, k)) = self.insert else { return };
        let g = self.fx.graph;
        let ins = &mut self.project.strips[i].inserts[usize::from(k)];
        let Some(kind) = effect_kind(ins.kind).filter(|_| g.w > 0.0) else { return };
        let spec = EffectSpec::new(kind.clone());
        let descs = spec.descs();
        if *kind == EffectKind::Multiband {
            // Up and down for the threshold; across, an outer band pulls its split along.
            let n = 2 + usize::from(b) * 5;
            ins.knobs[n] = descs[n].to_unit(-60.0 * ((y - g.y) / g.h).clamp(0.0, 1.0));
            let u = ((x - g.x) / g.w).clamp(0.0, 1.0);
            match b {
                0 => ins.knobs[0] = descs[0].to_unit(freq_at(u * 2.0)),
                2 => ins.knobs[1] = descs[1].to_unit(freq_at(u * 2.0 - 1.0)),
                _ => {}
            }
            return;
        }
        let Some(&(f, gain, _)) = bands(kind).get(usize::from(b)) else { return };
        ins.knobs[f] = descs[f].to_unit(freq_at(((x - g.x) / g.w).clamp(0.0, 1.0)));
        if let Some(gk) = gain {
            ins.knobs[gk] = descs[gk].to_unit((g.y + g.h * 0.5 - y) / (g.h * 0.5) * EQ_DB);
            // A band that is off comes on as it is pulled.
            if *kind == EffectKind::ParamEq && ins.knobs[f - 1] == 0.0 {
                ins.knobs[f - 1] = descs[f - 1].to_unit(1.0);
            }
        }
    }

    /// A wheel over a band makes it narrower or wider.
    pub(super) fn node_wheel(&mut self, b: u8, dy: f32) {
        let Some((i, k)) = self.insert else { return };
        let Some(kind) = effect_kind(self.project.strips[i].inserts[usize::from(k)].kind) else { return };
        if let Some(&(_, _, Some(q))) = bands(kind).get(usize::from(b)) {
            self.turn_wheel(ParamId::new(i as u16, Slot::Insert(k), q as u8), dy, false);
        }
    }

    /// The picture taken by a finger: its two knobs, as they stood.
    pub(super) fn pad_press(&mut self, a: u8, b: u8) {
        let at = |n| self.open_knob(n).and_then(|id| self.project.learned(id)).unwrap_or_default();
        let grab = Grab::Pair(at(a), at(b));
        self.edit();
        self.grab = Some(grab);
    }

    pub(super) fn pad_drag(&mut self, a: u8, b: u8, x: f32, y: f32) {
        let Some(Grab::Pair(u, v)) = self.grab else { return };
        let g = self.fx.graph;
        let by = ((x - self.tap.0) / g.w.max(1.0) * self.fine(), (self.tap.1 - y) / g.h.max(1.0) * self.fine());
        for (n, at) in [(a, u + by.0), (b, v + by.1)] {
            if let Some(id) = self.open_knob(n) {
                self.project.set_learned(id, at.clamp(0.0, 1.0));
            }
        }
    }

    /// Knob `n` of the open effect.
    fn open_knob(&self, n: u8) -> Option<ParamId> {
        self.insert.map(|(i, k)| ParamId::new(i as u16, Slot::Insert(k), n))
    }

    fn open_spec(&self) -> Option<(EffectSpec, Insert)> {
        let (i, k) = self.insert?;
        let ins = *self.project.strips.get(i)?.inserts.get(usize::from(k))?;
        Some((EffectSpec::new(effect_kind(ins.kind)?.clone()), ins))
    }

    /// The probe of `ins` as it stands, or the last one drawn while a new one is made off this thread.
    fn probed(&mut self, ins: &Insert, kind: &EffectKind) {
        let bpm = self.project.bpm;
        let asked: Asked = (ins.kind, ins.knobs, bpm);
        let probe_ = &mut self.probe;
        if let Some((of, job)) = &probe_.job
            && let Some(got) = job.lock().ok().and_then(|mut g| g.take())
        {
            probe_.done = Some((*of, got));
            probe_.job = None;
        }
        if probe_.job.is_some() || probe_.done.as_ref().is_some_and(|d| d.0 == asked) {
            return;
        }
        let mut spec = EffectSpec::new(kind.clone());
        spec.params = spec.descs().iter().zip(ins.knobs).map(|(d, u)| d.from_unit(u)).collect();
        let slot = Arc::new(Mutex::new(None));
        let (put, kind) = (slot.clone(), kind.clone());
        std::thread::spawn(move || {
            if let (Some(got), Ok(mut to)) = (probe(&kind, &spec, bpm), put.lock()) {
                *to = Some(got);
            }
        });
        probe_.job = Some((asked, slot));
    }

    /// Draws the open effect in `r`.
    #[allow(clippy::too_many_arguments, reason = "the panel's parts share these")]
    pub(super) fn fx_picture(
        &mut self,
        p: &mut Painter,
        s: &mut State,
        r: Rect,
        ins: &Insert,
        spec: &EffectSpec,
        (i, k): (usize, u8),
        tint: u32,
    ) {
        self.listen(i);
        let kind = &spec.kind;
        let g = Rect::new(r.x + 26.0, r.y + S2, r.w - 26.0 - S2, r.h - S2 - S4);
        self.fx.graph = g;
        let values: Vec<f32> = spec.descs().iter().zip(ins.knobs).map(|(d, u)| d.from_unit(u)).collect();
        match kind {
            EffectKind::Eq | EffectKind::ParamEq => return self.eq_picture(p, s, g, kind, &values, tint),
            EffectKind::Multiband => return self.multi_picture(p, s, g, &values, (i, k), tint),
            EffectKind::StepGate => return self.steps_picture(p, s, g, &values, tint),
            EffectKind::Replay => return self.replay_picture(p, s, g, &values, tint),
            EffectKind::Warp => return self.warp_picture(p, s, g, &values, tint),
            EffectKind::Shaper => return self.shaper_picture(p, s, g, &values, tint),
            EffectKind::Tune | EffectKind::Tuner => self.note_picture(p, g, (i, k), &values, tint),
            _ => {}
        }
        let pad = pads(kind, spec);
        if let Some((a, b)) = pad {
            hit(s, r, Target::Create(Cr::Fx(Fx::Pad(a, b))));
        }
        match kind.group() {
            // The chains have a compressor or a leveler in them: its work is what moves.
            Some(Group::Dynamics | Group::Chain) => {
                let level = self.level_past((i, k));
                if matches!(kind, EffectKind::Compressor | EffectKind::Limiter) {
                    let side = g.h.min(g.w * 0.5);
                    let t = Rect::new(g.x, g.y, side, g.h);
                    self.transfer(p, t, kind, &values, level, tint);
                    let h = Rect::new(g.x + side + S3, g.y, g.w - side - S3, g.h);
                    self.going_by(p, h, None, tint);
                } else {
                    let threshold = spec.descs().iter().position(|d| d.name == "Threshold").map(|n| values[n]);
                    self.going_by(p, g, threshold, tint);
                }
            }
            Some(Group::Stereo) => self.ear.field(p, Rect::new(r.x + S2, r.y + S2, r.w - S4, r.h - S4), tint),
            Some(
                Group::Drive
                | Group::Delay
                | Group::Reverb
                | Group::Eq
                | Group::Filter
                | Group::Modulation
                | Group::Beat,
            ) => {
                self.probed(ins, kind);
                match &self.probe.done {
                    Some(((of, ..), shown)) if *of == ins.kind => probe_picture(p, g, shown, &self.ear, tint),
                    _ => kit::centred(p, g, SMALL, "Listening to it..."),
                }
            }
            _ if matches!(kind, EffectKind::Tune | EffectKind::Tuner) => {}
            _ => {
                self.ear.draw(p, g, fade(tint, 0x50));
                self.ear.wave(p, g, tint);
                freq_grid(p, g);
            }
        }
        // The two knobs the picture turns, named where they lead.
        if let Some((a, b)) = pad {
            let (d, names) = (spec.descs(), Style { colour: kit::TEXT3, ..TINY });
            let (a, b) = (usize::from(a), usize::from(b));
            let across = format!("{} >", d[a].name);
            // Inside the picture, clear of a meter at its end: under it stand the frequencies.
            p.text(g.x + g.w - METER - p.text_width(names, &across), g.y + g.h - S1, names, &across);
            p.text(g.x + S1, r.y + 10.0, names, &format!("^ {}", d[b].name));
            if s.pressed(Target::Create(Cr::Fx(Fx::Pad(a as u8, b as u8)))) {
                let at = |n: usize| self.open_knob(n as u8).and_then(|id| self.project.learned(id)).unwrap_or_default();
                let (x, y) = (g.x + g.w * at(a), g.y + g.h * (1.0 - at(b)));
                p.rect(g.x, y, g.w, 1.0, 0.0, fade(tint, 0x60));
                p.rect(x, g.y, 1.0, g.h, 0.0, fade(tint, 0x60));
                p.glow(x - 8.0, y - 8.0, 16.0, 16.0, 8.0, 10.0, fade(tint, 0x90));
                p.rect(x - 5.0, y - 5.0, 10.0, 10.0, 5.0, TEXT);
            }
        }
    }

    fn eq_picture(&mut self, p: &mut Painter, s: &mut State, g: Rect, kind: &EffectKind, v: &[f32], tint: u32) {
        let mid = g.y + g.h * 0.5;
        let y_of = |db: f32| mid - (db / EQ_DB).clamp(-1.0, 1.0) * g.h * 0.5;
        freq_grid(p, g);
        db_grid(p, g, y_of, &[-18.0, -12.0, -6.0, 0.0, 6.0, 12.0, 18.0]);
        self.ear.draw(p, g, fade(TEXT, 0x18));
        let steps = g.w.max(2.0) as usize;
        let freqs: Vec<f32> = (0..=steps).map(|n| freq_at(n as f32 / steps as f32)).collect();
        let mut gains = vec![0.0; freqs.len()];
        let many = *kind == EffectKind::ParamEq;
        if many {
            // The chosen band alone, under the whole.
            param_eq_curve(v, Some(usize::from(self.fx.band())), &freqs, &mut gains);
            trace(p, g, steps, |n| y_of(gains[n]), 0, mid, fade(tint, 0x14));
            param_eq_curve(v, None, &freqs, &mut gains);
        } else {
            eq_curve(v, &freqs, &mut gains);
        }
        trace(p, g, steps, |n| y_of(gains[n]), tint, mid, if many { 0 } else { fade(tint, 0x14) });
        for (b, (f, gain, _)) in bands(kind).into_iter().enumerate() {
            let on = !many || v[f - 1] >= 0.5;
            let x = g.x + g.w * place_of(v[f]);
            // A cut has no gain: its node rides on the curve.
            let bell = !many || matches!(v[f - 1].round() as u8, 1..=3);
            let y = match gain.filter(|_| bell) {
                Some(n) => y_of(v[n]),
                None => y_of(gains[((place_of(v[f]) * steps as f32) as usize).min(steps)]),
            };
            let t = Target::Create(Cr::Fx(Fx::Node(b as u8)));
            let held = s.lit(t) || many && self.fx.band() == b as u8;
            let rad = if held { 11.0 } else { 9.0 };
            let ink = if on { look::hue(b) } else { kit::TEXT3 };
            p.glow(x - rad, y - rad, rad * 2.0, rad * 2.0, rad, 10.0, fade(ink, if held { 0x90 } else { 0x30 }));
            p.outlined(x - rad, y - rad, rad * 2.0, rad * 2.0, rad, kit::INK1, 2.0, ink);
            let label = if many { format!("{}", b + 1) } else { ["C", "L", "1", "2", "H"][b].to_owned() };
            let c = Rect::new(x - rad, y - rad, rad * 2.0, rad * 2.0);
            kit::centred(p, c, Style::new(9.0, Weight::Bold, if on { TEXT } else { kit::TEXT3 }), &label);
            hit(s, Rect::new(x - TOUCH * 0.5, y - TOUCH * 0.5, TOUCH, TOUCH), t);
        }
    }

    /// The live spectrum cut into the compressor's three bands, each with its threshold to drag up and down and,
    /// for the outer ones, its split across.
    fn multi_picture(&mut self, p: &mut Painter, s: &mut State, g: Rect, v: &[f32], of: (usize, u8), tint: u32) {
        self.level_past(of);
        freq_grid(p, g);
        self.ear.draw(p, g, fade(TEXT, 0x20));
        let up = |db: f32| g.y + g.h * (-db / 60.0).clamp(0.0, 1.0);
        let at = |f: f32| g.x + g.w * place_of(f);
        let edges = [g.x, at(v[0]), at(v[1]), g.x + g.w];
        for b in 0..3 {
            let (x, w) = (edges[b], edges[b + 1] - edges[b]);
            let (y, ink) = (up(v[2 + b * 5]), look::hue(b));
            p.rect(x, y, w, g.y + g.h - y, 0.0, fade(ink, 0x1c));
            p.rect(x, y - 1.0, w, 2.0, 1.0, ink);
            // What comes out over the threshold leans down as the ratio says.
            let over = up(djsugar_studio::fx::multi_out(v, b, 0.0).min(0.0));
            p.rect(x, over, w, 1.0, 0.0, fade(ink, 0x80));
            if b > 0 {
                p.rect(x - 0.5, g.y, 1.0, g.h, 0.0, kit::TEXT3);
            }
            let t = Target::Create(Cr::Fx(Fx::Node(b as u8)));
            let held = s.lit(t) || usize::from(self.fx.band()) == b;
            let (cx, rad) = (x + w * 0.5, if held { 11.0 } else { 9.0 });
            p.outlined(cx - rad, y - rad, rad * 2.0, rad * 2.0, rad, kit::INK1, 2.0, ink);
            let label = ["1", "2", "3"][b];
            kit::centred(
                p,
                Rect::new(cx - rad, y - rad, rad * 2.0, rad * 2.0),
                Style::new(9.0, Weight::Bold, TEXT),
                label,
            );
            hit(s, Rect::new(cx - TOUCH * 0.5, y - TOUCH * 0.5, TOUCH, TOUCH), t);
        }
        let less = self.past.all.get((self.past.at + PAST - 1) % PAST).map_or(0.0, |x| x.1);
        let t = format!("{less:.1} dB");
        p.text(g.x + g.w - p.text_width(TINY, &t), g.y + 9.0, Style { colour: tint, ..TINY }, &t);
    }

    /// The gate's steps as bars to draw over, those past the last dimmed, the one playing lit.
    fn steps_picture(&mut self, p: &mut Painter, s: &mut State, g: Rect, v: &[f32], tint: u32) {
        let (each, count) = (v[GATE_STEPS].max(0.01), v[GATE_STEPS + 1].round() as usize);
        let now = self.playhead().map(|at| ((at / 4.0 / each) as usize) % count.max(1));
        let w = g.w / GATE_STEPS as f32;
        for (n, &x) in v[..GATE_STEPS].iter().enumerate() {
            let b = Rect::new(g.x + n as f32 * w + 1.0, g.y, w - 2.0, g.h);
            p.rect(b.x, b.y, b.w, b.h, kit::R1, if n % 4 == 0 { kit::INK3 } else { kit::INK2 });
            let ink = match (n < count, now == Some(n)) {
                (false, _) => kit::LINE,
                (_, true) => TEXT,
                _ => tint,
            };
            p.rect(b.x, b.y + b.h * (1.0 - x), b.w, b.h * x, kit::R1, ink);
        }
        hit(s, g, Target::Create(Cr::Fx(Fx::Draw)));
    }

    /// Where each step's sound comes from, as many steps back as its bar is high, to draw over; one at the foot is live.
    fn replay_picture(&mut self, p: &mut Painter, s: &mut State, g: Rect, v: &[f32], tint: u32) {
        let (each, count) = (v[GATE_STEPS].max(0.01), v[GATE_STEPS + 1].round() as usize);
        let now = self.playhead().map(|at| ((at / 4.0 / each) as usize) % count.max(1));
        let w = g.w / GATE_STEPS as f32;
        for (n, &x) in v[..GATE_STEPS].iter().enumerate() {
            let b = Rect::new(g.x + n as f32 * w + 1.0, g.y, w - 2.0, g.h);
            p.rect(b.x, b.y, b.w, b.h, kit::R1, if n % 4 == 0 { kit::INK3 } else { kit::INK2 });
            let ink = match (n < count, now == Some(n)) {
                (false, _) => kit::LINE,
                (_, true) => TEXT,
                _ => tint,
            };
            let h = (b.h * x.round() / GATE_STEPS as f32).max(3.0);
            p.rect(b.x, b.y + b.h - h, b.w, h, kit::R1.min(h * 0.5), ink);
            if x.round() > 0.0 {
                let back = format!("{:.0}", x.round());
                // Over its bar, or in it where that reaches the top.
                let over = b.h - h > 16.0;
                let ink = if over { kit::TEXT2 } else { kit::ON_ACCENT };
                let y = b.y + b.h - h - if over { 15.0 } else { -2.0 };
                kit::centred(p, Rect::new(b.x, y, b.w, 13.0), Style { colour: ink, ..kit::CAPTION }, &back);
            }
        }
        p.text(g.x + S1, g.y + 11.0, kit::CAPTION, "Steps back");
        hit(s, g, Target::Create(Cr::Fx(Fx::Draw)));
    }

    /// The level's curve over the one back in time, each with its points, to draw over; a line where the song is.
    fn warp_picture(&mut self, p: &mut Painter, s: &mut State, g: Rect, v: &[f32], tint: u32) {
        const OWN: usize = 2 * WARP_POINTS;
        let (span, reach) = (v[OWN].max(0.01), v[OWN + 1]);
        let now = self.playhead().map(|at| (at / 4.0 / span).fract());
        for lane in 0..2 {
            let r = warp_lane(g, lane);
            p.rect(r.x, r.y - 3.0, r.w, r.h + 6.0, kit::R1, kit::INK2);
            for k in 1..WARP_POINTS - 1 {
                let x = r.x + r.w * k as f32 / (WARP_POINTS - 1) as f32;
                p.rect(x, r.y - 3.0, 1.0, r.h + 6.0, 0.0, if k % 2 == 0 { kit::LINE } else { GRID });
            }
            let points = &v[lane * WARP_POINTS..(lane + 1) * WARP_POINTS];
            let steps = v[OWN + 2 + lane] >= 0.5;
            let hue = if lane == 0 { tint } else { kit::AUDIO };
            let y_of = |x: f32| r.y + r.h * (1.0 - x);
            let n = (r.w * 0.5).max(2.0) as usize;
            let y = |k: usize| y_of(warp_curve(points, steps, k as f64 / n as f64));
            trace(p, r, n, y, hue, r.y + r.h, fade(hue, 0x20));
            // Held in steps, the last point is not heard.
            let shown = if steps { WARP_POINTS - 1 } else { WARP_POINTS };
            for (k, &x) in points[..shown].iter().enumerate() {
                let cx = r.x + r.w * k as f32 / (WARP_POINTS - 1) as f32;
                p.outlined(cx - 5.0, y_of(x) - 5.0, 10.0, 10.0, 5.0, kit::INK1, 2.0, hue);
            }
            let name = if lane == 0 { "Level".to_owned() } else { format!("Back, up to {reach:.2} beats") };
            // At the end its curve mostly leaves free: a level is mostly up, the way back mostly down.
            let y = if lane == 0 { r.y + r.h - 6.0 } else { r.y + 9.0 };
            p.text(r.x + S2, y, Style { colour: kit::TEXT2, ..kit::CAPTION }, &name);
            if let Some(u) = now {
                p.rect(r.x + r.w * u, r.y - 3.0, 1.5, r.h + 6.0, 0.0, look::HEAD);
            }
        }
        hit(s, g, Target::Create(Cr::Fx(Fx::Draw)));
    }

    /// The shaper's curve through its points, each drawn up and down.
    fn shaper_picture(&mut self, p: &mut Painter, s: &mut State, g: Rect, v: &[f32], tint: u32) {
        let y_of = |x: f32| g.y + g.h * (0.5 - x.clamp(-1.0, 1.0) * 0.5);
        p.rect(g.x, y_of(0.0), g.w, 1.0, 0.0, kit::LINE);
        p.line((g.x, y_of(0.0)), (g.x + g.w, y_of(1.0)), 1.0, GRID);
        let n = g.w.max(2.0) as usize;
        trace(p, g, n, |k| y_of(shaper_curve(v, k as f32 / n as f32)), tint, y_of(0.0), fade(tint, 0x14));
        for (k, &x) in v[..SHAPER_POINTS].iter().enumerate() {
            let cx = g.x + g.w * (k + 1) as f32 / SHAPER_POINTS as f32;
            p.outlined(cx - 6.0, y_of(x) - 6.0, 12.0, 12.0, 6.0, kit::INK1, 2.0, tint);
        }
        hit(s, g, Target::Create(Cr::Fx(Fx::Draw)));
    }

    /// The columns of a drawn effect set to where the finger is, all those it passed over since the last touch.
    pub(super) fn draw_columns(&mut self, from: Option<(f32, f32)>, (x, y): (f32, f32)) {
        let Some((spec, _)) = self.open_spec() else { return };
        let (mut g, mut n, mut first) = (self.fx.graph, drawn(&spec.kind).len(), 0);
        if n == 0 || g.w <= 0.0 {
            return;
        }
        if spec.kind == EffectKind::Warp {
            // The curve taken is drawn on until the finger lifts, wherever it goes.
            let lane = usize::from(self.tap.1 > g.y + g.h * 0.5);
            (g, n, first) = (warp_lane(g, lane), WARP_POINTS, lane * WARP_POINTS);
        }
        // The shaper's points stand at the ends of their columns, the gate's steps in the middle of theirs.
        let lean = if spec.kind == EffectKind::Shaper { 0.5 } else { 0.0 };
        let column = |x: f32| match spec.kind {
            // Its points stand on the ends of the parts, the first and last at the edges.
            EffectKind::Warp => ((x - g.x) / g.w * (n - 1) as f32).round().clamp(0.0, (n - 1) as f32) as usize,
            _ => (((x - g.x) / g.w * n as f32 - lean).max(0.0) as usize).min(n - 1),
        };
        let (fx, fy) = from.unwrap_or((x, y));
        let (a, b) = (column(fx), column(x));
        let Some((i, k)) = self.insert else { return };
        let ins = &mut self.project.strips[i].inserts[usize::from(k)];
        let lo = a.min(b);
        for (n, knob) in ins.knobs[first + lo..=first + a.max(b)].iter_mut().enumerate() {
            // A fast finger skips columns: they take the line it went along.
            let u = if a == b { 1.0 } else { ((lo + n) as f32 - a as f32) / (b as f32 - a as f32) };
            let v = (1.0 - (fy + (y - fy) * u - g.y) / g.h).clamp(0.0, 1.0);
            // Whole steps back.
            let whole = GATE_STEPS as f32;
            *knob = if spec.kind == EffectKind::Replay { (v * whole).round() / whole } else { v };
        }
    }

    /// The note the slot hears, large, with how many cents it is off on a scale under it.
    fn note_picture(&mut self, p: &mut Painter, g: Rect, (i, k): (usize, u8), v: &[f32], tint: u32) {
        let heard = self.live.as_ref().filter(|l| l.playing()).map_or(0.0, |l| l.pitch(i, usize::from(k)));
        let (cx, y) = (g.x + g.w * 0.5, g.y + g.h * 0.72);
        let w = (g.w * 0.8).min(420.0);
        for c in -5..=5i32 {
            let h = if c == 0 { 18.0 } else { 9.0 };
            p.rect(cx + c as f32 / 10.0 * w, y - h * 0.5, 1.0, h, 0.0, if c == 0 { TEXT } else { kit::LINE });
        }
        if heard <= 0.0 {
            return kit::centred(
                p,
                Rect::new(g.x, g.y, g.w, g.h * 0.6),
                SMALL,
                "Play one note at a time to see it here",
            );
        }
        let near = heard.round();
        let cents = (heard - near) * 100.0;
        let ink = if cents.abs() < 5.0 {
            SAFE
        } else if cents.abs() < 20.0 {
            HOT
        } else {
            OVER
        };
        let name = look::name(near.clamp(0.0, 127.0) as u8);
        kit::centred(p, Rect::new(g.x, g.y, g.w, g.h * 0.5), Style::new(40.0, Weight::Bold, TEXT), &name);
        // The tuner's knob is what A is; anywhere else it is 440 Hz.
        let a = v.first().copied().filter(|a| *a > 400.0).unwrap_or(440.0);
        let line = format!("{cents:+.0} cents   {:.1} Hz", a * ((heard - 69.0) / 12.0).exp2());
        kit::centred(p, Rect::new(g.x, g.y + g.h * 0.5, g.w, 16.0), Style { colour: tint, ..SMALL }, &line);
        p.rect(cx + cents / 100.0 * w - 2.0, y - 14.0, 4.0, 28.0, 2.0, ink);
    }

    /// Notes this frame's level of the slot's strip and what the slot takes off; the level now.
    fn level_past(&mut self, of: (usize, u8)) -> f32 {
        let level = self.desk.meters.get(of.0).map_or(0.0, |m| m.level());
        let less = self.live.as_ref().map_or(0.0, |l| l.reduction(of.0, usize::from(of.1)));
        let past = &mut self.past;
        if past.of != of || past.all.len() != PAST {
            (past.of, past.at) = (of, 0);
            past.all.clear();
            past.all.resize(PAST, (0.0, 0.0));
        }
        past.all[past.at] = (level, less);
        past.at = (past.at + 1) % PAST;
        level
    }

    /// The level lately from the bottom, and from the top what was taken off it.
    fn going_by(&self, p: &mut Painter, g: Rect, threshold: Option<f32>, tint: u32) {
        let up = |db: f32| ((db + 60.0) / 60.0).clamp(0.0, 1.0) * g.h;
        for db in [-48.0f32, -36.0, -24.0, -12.0] {
            p.rect(g.x, g.y + g.h - up(db), g.w, 1.0, 0.0, GRID);
        }
        let w = g.w / PAST as f32;
        for n in 0..self.past.all.len() {
            let (level, less) = self.past.all[(self.past.at + n) % self.past.all.len()];
            let x = g.x + n as f32 * w;
            let h = up(20.0 * level.max(1e-6).log10());
            p.rect(x, g.y + g.h - h, w + 0.4, h, 0.0, fade(tint, 0x60));
            let d = (-less / 24.0).clamp(0.0, 1.0) * g.h;
            if d > 0.5 {
                p.rect(x, g.y, w + 0.4, d, 0.0, fade(HOT, 0xb0));
            }
        }
        if let Some(t) = threshold {
            let y = g.y + g.h - up(t);
            p.rect(g.x, y - 1.0, g.w, 2.0, 1.0, TEXT);
            p.text(g.x + S1, y - S1, Style { colour: TEXT, ..TINY }, "Threshold");
        }
        let less = self.past.all.get((self.past.at + PAST - 1) % PAST).map_or(0.0, |x| x.1);
        let t = format!("{less:.1} dB");
        p.text(g.x + g.w - p.text_width(TINY, &t), g.y + 9.0, Style { colour: HOT, ..TINY }, &t);
    }

    /// Level in against level out: the compressor's knee and ratio, or the limiter's drive and ceiling, with the
    /// strip's live level riding on it.
    fn transfer(&self, p: &mut Painter, r: Rect, kind: &EffectKind, v: &[f32], level: f32, tint: u32) {
        let side = r.w.min(r.h);
        let g = Rect::new(r.x + (r.w - side) * 0.5, r.y + (r.h - side) * 0.5, side, side);
        let (lo, hi) = (-60.0f32, 6.0f32);
        let at = |db: f32| ((db - lo) / (hi - lo)).clamp(0.0, 1.0);
        let up = |db: f32| g.y + g.h * (1.0 - at(db));
        for db in [-48.0f32, -36.0, -24.0, -12.0, 0.0] {
            let ink = if db == 0.0 { kit::LINE } else { GRID };
            p.rect(g.x + g.w * at(db), g.y, 1.0, g.h, 0.0, ink);
            p.rect(g.x, up(db), g.w, 1.0, 0.0, ink);
            let t = format!("{db:.0}");
            p.text(g.x - p.text_width(TINY, &t) - S1, up(db) + 3.0, TINY, &t);
        }
        let comp = *kind == EffectKind::Compressor;
        let out = |db: f32| if comp { comp_out(v, db) } else { (db + v[2]).min(v[0]) };
        let steps = g.w.max(2.0) as usize;
        let db = |n: usize| lo + (hi - lo) * n as f32 / steps as f32;
        p.line((g.x, g.y + g.h), (g.x + g.w, g.y), 1.0, GRID);
        trace(p, g, steps, |n| up(out(db(n))), tint, g.y + g.h, fade(tint, 0x12));
        let mark = if comp { v[0] } else { v[0] - v[2] };
        p.rect(g.x + g.w * at(mark), g.y, 1.0, g.h, 0.0, fade(tint, 0x70));
        if level > 1e-4 {
            let db = 20.0 * level.log10();
            let (x, y) = (g.x + g.w * at(db), up(out(db)));
            p.glow(x - 6.0, y - 6.0, 12.0, 12.0, 6.0, 8.0, fade(TEXT, 0x80));
            p.rect(x - 4.0, y - 4.0, 8.0, 8.0, 4.0, TEXT);
        }
    }
}

/// What a probe gave, with the live spectrum behind it where it is drawn over frequencies.
fn probe_picture(p: &mut Painter, g: Rect, shown: &Shown, ear: &Ear, tint: u32) {
    let mid = g.y + g.h * 0.5;
    match shown {
        Shown::Shape(v) => {
            let side = g.w.min(g.h);
            let g = Rect::new(g.x + (g.w - side) * 0.5, g.y, side, side);
            let mid = g.y + g.h * 0.5;
            p.rect(g.x, mid, g.w, 1.0, 0.0, kit::LINE);
            p.rect(g.x + g.w * 0.5, g.y, 1.0, g.h, 0.0, kit::LINE);
            p.line((g.x, g.y + g.h), (g.x + g.w, g.y), 1.0, GRID);
            let n = g.w.max(2.0) as usize;
            let y = |k: usize| mid - along(v, k as f32 / n as f32).clamp(-1.2, 1.2) / 1.2 * g.h * 0.5;
            trace(p, g, n, y, tint, mid, fade(tint, 0x12));
        }
        Shown::Tail(v, seconds) => {
            p.rect(g.x, mid, g.w, 1.0, 0.0, kit::LINE);
            let w = g.w / v.len() as f32;
            // On decibels, so a tail far under the click still shows.
            let h = |a: f32| ((20.0 * a.max(1e-6).log10() + 54.0) / 54.0).clamp(0.0, 1.0) * g.h * 0.48;
            for (n, [l, r]) in v.iter().enumerate() {
                let x = g.x + n as f32 * w;
                p.rect(x, mid - h(*l), (w - 0.6).max(1.0), h(*l) + 0.5, 0.0, tint);
                p.rect(x, mid, (w - 0.6).max(1.0), h(*r) + 0.5, 0.0, fade(tint, 0x90));
            }
            for (t, y) in [("L", g.y + 9.0), ("R", g.y + g.h - 2.0)] {
                p.text(g.x - 10.0, y, TINY, t);
            }
            for k in 1..4 {
                let x = g.x + g.w * k as f32 / 4.0;
                p.rect(x, g.y, 1.0, g.h, 0.0, fade(kit::LINE, 0x80));
                let at = seconds * k as f32 / 4.0;
                let t = if at < 1.0 { format!("{:.0} ms", at * 1000.0) } else { format!("{at:.2} s") };
                p.text(x + 2.0, g.y + g.h + 11.0, TINY, &t);
            }
        }
        Shown::Response(v, (lo, hi)) => {
            freq_grid(p, g);
            let y_of = |db: f32| g.y + g.h * ((18.0 - db) / 66.0).clamp(0.0, 1.0);
            db_grid(p, g, y_of, &[12.0, 0.0, -12.0, -24.0, -36.0]);
            ear.draw(p, g, fade(TEXT, 0x18));
            let n = g.w.max(2.0) as usize;
            let (a, b) = (g.x + g.w * place_of(*lo), g.x + g.w * place_of(*hi));
            let t = Rect::new(a, g.y, b - a, g.h);
            trace(p, t, n, |k| y_of(along(v, k as f32 / n as f32)), tint, g.y + g.h, fade(tint, 0x14));
        }
        Shown::Motion(v) => {
            p.rect(g.x, mid, g.w, 1.0, 0.0, kit::LINE);
            for k in 1..4 {
                p.rect(g.x + g.w * k as f32 / 4.0, g.y, 1.0, g.h, 0.0, GRID);
            }
            let w = g.w / v.len() as f32;
            for (n, [l, r]) in v.iter().enumerate() {
                let (a, b) = (l.min(1.0) * g.h * 0.48, r.min(1.0) * g.h * 0.48);
                p.rect(g.x + n as f32 * w, mid - a, (w - 0.4).max(1.0), a + 0.5, 0.0, tint);
                p.rect(g.x + n as f32 * w, mid, (w - 0.4).max(1.0), b + 0.5, 0.0, fade(tint, 0x90));
            }
        }
        Shown::Sweep(v, bands) => {
            // Low tones at the bottom; dark where the effect takes a tone away, bright where it adds.
            let rows = v.len() / bands;
            let (w, h) = (g.w / rows as f32, g.h / *bands as f32);
            for (n, &db) in v.iter().enumerate() {
                let u = ((db + 15.0) / 21.0).clamp(0.0, 1.0);
                let ink =
                    look::mix(kit::INK0, if u > 0.8 { look::mix(tint, TEXT, (u - 0.8) * 2.0) } else { tint }, u * u);
                let (m, b) = (n / bands, n % bands);
                p.rect(g.x + m as f32 * w, g.y + g.h - (b + 1) as f32 * h, w + 0.4, h + 0.4, 0.0, ink);
            }
        }
    }
}

/// The level lights' colours for a correlation: out of phase, nearly, and fine.
pub(super) fn correlation_ink(c: f32) -> u32 {
    if c < 0.0 {
        OVER
    } else if c < 0.3 {
        HOT
    } else {
        SAFE
    }
}

#[cfg(test)]
mod tests {
    use djsugar_studio::fx::EQ_PARAMS;

    use super::*;

    fn asked(kind: EffectKind, knobs: &[(usize, f32)]) -> Shown {
        let mut spec = EffectSpec::new(kind.clone());
        spec.params = spec.descs().iter().map(|d| d.default).collect();
        for &(n, v) in knobs {
            spec.params[n] = v;
        }
        probe(&kind, &spec, 120.0).expect("it is probed")
    }

    #[test]
    fn a_filter_probe_shows_its_cut_and_a_hard_clip_its_corners() {
        let Shown::Response(v, _) = asked(EffectKind::Filter, &[(1, 500.0), (2, 0.0)]) else { panic!("a response") };
        let at = |f: f32| v[(place_of(f) * (POINTS - 1) as f32) as usize];
        assert!(at(100.0).abs() < 1.5 && at(8000.0) < -30.0, "{} {}", at(100.0), at(8000.0));
        let hard = [(0, 24.0), (1, 1.0), (2, 20_000.0), (4, 0.0)];
        let Shown::Shape(v) = asked(EffectKind::Distortion, &hard) else { panic!("a shape") };
        assert!(v[0] < -0.9 && v[SHAPE - 1] > 0.9, "full either way: {} {}", v[0], v[SHAPE - 1]);
        assert!((v[SHAPE * 3 / 4] - v[SHAPE - 1]).abs() < 0.1, "flat past the corner");
    }

    #[test]
    fn a_delay_probe_shows_its_echoes_where_they_fall() {
        let Shown::Tail(v, secs) = asked(EffectKind::Delay, &[(1, 0.0), (0, 250.0), (2, 0.0), (5, 0.5)]) else {
            panic!("a tail")
        };
        assert!(secs <= 0.75, "one echo a quarter second in needs no more: {secs}");
        let col = |t: f32| (t / secs * v.len() as f32) as usize;
        assert!(v[col(0.25)][0] > 0.05 && v[col(0.12)][0] < 1e-3, "silence, then the echo");
    }

    #[test]
    fn backwards_is_shown_by_a_sound_that_dies_away_and_comes_back_growing() {
        let Shown::Tail(v, secs) = asked(EffectKind::Backwards, &[]) else { panic!("a tail") };
        let at = |t: f32| v[(t / secs * v.len() as f32) as usize][0];
        // At 120 BPM half a beat is a quarter second: it dies away, and its second beat ends with it grown back.
        assert!(at(0.02) > 0.4 && at(0.2) < 0.15, "dying away: {} {}", at(0.02), at(0.2));
        assert!(at(0.5) < 1e-3 && at(0.8) < 0.15 && at(0.97) > 0.4, "{} {} {}", at(0.5), at(0.8), at(0.97));
    }

    #[test]
    fn a_throw_is_shown_thrown_with_its_echoes_where_they_fall() {
        let Shown::Tail(v, secs) = asked(EffectKind::Throw, &[]) else { panic!("a tail") };
        // From side to side: the louder of the two.
        let at = |t: f32| v[(t / secs * v.len() as f32) as usize].into_iter().fold(0.0, f32::max);
        // Three quarters of a beat at 120 BPM: the first echo 375 ms in, the second quieter at 750.
        assert!(secs > 1.0 && at(0.2) < 1e-3, "{secs} {}", at(0.2));
        assert!(at(0.378) > 0.05 && at(0.753) > 0.02 && at(0.753) < at(0.378), "{} {}", at(0.378), at(0.753));
    }

    #[test]
    fn every_effect_has_a_picture_and_two_knobs_to_drag_it_by() {
        for kind in EffectKind::ALL {
            let spec = EffectSpec::new(kind.clone());
            if let Some((a, b)) = pads(kind, &spec) {
                assert!(usize::from(a.max(b)) < spec.descs().len() && a != b, "{kind:?}");
            }
            for (f, g, q) in bands(kind) {
                assert!(spec.descs()[f].max >= 1000.0, "{kind:?}");
                assert!([g, q].into_iter().flatten().all(|n| n < spec.descs().len()), "{kind:?}");
            }
        }
        assert_eq!(bands(&EffectKind::Eq)[3].0, EQ_PARAMS.iter().position(|d| d.name == "Mid 2 freq").unwrap());
    }
}
