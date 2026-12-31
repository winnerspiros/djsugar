//! A wave drawn by hand for the deep synth: one turn of it with a finger, or how loud each of its harmonics is, and
//! up to eight such frames for the synth's position knob to pass through. Each stroke is kept as a wavetable file of
//! its own, so undo goes back to the one before.

use std::f32::consts::TAU;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use djsugar_studio::instrument::wavetable::OWN;
use djsugar_studio::instrument::{Kind, deep};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::fxui::{Fx, Over};
use super::fxui_pics::trace;
use super::kit::{self, S1, S2};
use super::{Cr, Create, SMALL, TOUCH, chip, fade, hit, say, sound};
use crate::create::{Sound, look, pads};
use crate::state::{State, Target};

/// Points of a frame, as wavetable files have them; the most frames; and the harmonics that are drawn as bars.
const POINTS: usize = 2048;
const FRAMES: usize = 8;
const BARS: usize = 32;

/// What a press on the drawing board touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wv {
    /// The board opened, or shut.
    Open,
    Shut,
    /// The board itself, drawn on.
    Draw,
    /// Whether it shows harmonics instead of the wave.
    Bars(bool),
    /// The frame made one of [`SHAPES`].
    Shape(u8),
    Smooth,
    /// A frame to draw on, one more after it like it, and it taken away.
    Frame(u8),
    More,
    Less,
}

const SHAPES: [&str; 5] = ["Sine", "Triangle", "Saw", "Square", "Dice"];

/// The frames as they stand, and how they are shown.
#[derive(Debug, Default)]
pub(super) struct Drawing {
    /// The file the frames are those of, and the channel they are drawn for.
    of: Option<PathBuf>,
    on: usize,
    frames: Vec<Vec<f32>>,
    at: usize,
    bars: bool,
    /// How loud each harmonic of the open frame is, against its loudest.
    levels: [f32; BARS],
    board: Rect,
    pen: Option<(f32, f32)>,
}

/// One turn of `f`, a function of 0 to 1.
fn turn(f: impl Fn(f32) -> f32) -> Vec<f32> {
    (0..POINTS).map(|i| f(i as f32 / POINTS as f32)).collect()
}

fn shape(n: u8) -> Vec<f32> {
    match n {
        0 => turn(|x| (TAU * x).sin()),
        1 => turn(|x| 1.0 - 4.0 * ((x + 0.25).fract() - 0.5).abs()),
        2 => turn(|x| 1.0 - 2.0 * x),
        _ => turn(|x| if x < 0.5 { 1.0 } else { -1.0 }),
    }
}

/// How loud each of the first harmonics of `wave` is, against the loudest of them.
fn levels(wave: &[f32]) -> [f32; BARS] {
    let mut out = [0.0; BARS];
    for (h, v) in out.iter_mut().enumerate() {
        let step = TAU * (h + 1) as f32 / POINTS as f32;
        let (sin, cos) = wave.iter().enumerate().fold((0.0f32, 0.0f32), |(s, c), (i, x)| {
            let (a, b) = (step * i as f32).sin_cos();
            (s + x * a, c + x * b)
        });
        *v = sin.hypot(cos);
    }
    let most = out.iter().copied().fold(1e-3, f32::max);
    // What sixteen bits leave of nothing is nothing, or a bar pulled down would bring it up.
    out.map(|v| if v < most * 2e-3 { 0.0 } else { v / most })
}

/// The wave whose harmonics are `levels`.
fn built(levels: &[f32; BARS]) -> Vec<f32> {
    let mut out = vec![0.0f32; POINTS];
    for (h, v) in levels.iter().enumerate().filter(|v| *v.1 > 0.0) {
        let step = TAU * (h + 1) as f32 / POINTS as f32;
        out.iter_mut().enumerate().for_each(|(i, o)| *o += v * (step * i as f32).sin());
    }
    level_out(&mut out);
    out
}

/// Takes the standing part out of `wave` and brings its peak to one.
fn level_out(wave: &mut [f32]) {
    let mean = wave.iter().sum::<f32>() / wave.len().max(1) as f32;
    wave.iter_mut().for_each(|v| *v -= mean);
    let peak = wave.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak > 1e-4 {
        wave.iter_mut().for_each(|v| *v /= peak);
    }
}

impl Drawing {
    fn frame(&mut self) -> &mut Vec<f32> {
        if self.frames.is_empty() {
            self.frames.push(shape(2));
        }
        self.at = self.at.min(self.frames.len() - 1);
        &mut self.frames[self.at]
    }

    fn weigh(&mut self) {
        let of = levels(self.frame());
        self.levels = of;
    }

    /// Takes the frames in the wavetable file at `path`, or starts with a saw.
    fn read(&mut self, path: Option<&Path>) {
        self.of = path.map(Path::to_owned);
        self.frames = path
            .and_then(pads::read)
            .filter(|s| s.len().is_multiple_of(POINTS) && (1..=FRAMES).contains(&(s.len() / POINTS)))
            .map_or_else(|| vec![shape(2)], |s| s.left.as_chunks::<POINTS>().0.iter().map(|c| c.to_vec()).collect());
        self.at = 0;
        self.weigh();
    }

    /// A stroke of the pen from `from` to `to` on the board.
    fn stroke(&mut self, from: (f32, f32), to: (f32, f32)) {
        let b = self.board;
        let count = if self.bars { BARS } else { POINTS };
        let place = |x: f32| (((x - b.x) / b.w.max(1.0) * count as f32).max(0.0) as usize).min(count - 1);
        let (a, z) = (place(from.0), place(to.0));
        let bars = self.bars;
        let mut put = |n: usize, y: f32| {
            let up = (1.0 - (y - b.y) / b.h.max(1.0)).clamp(0.0, 1.0);
            // A bar's height is the root of its level, so quiet harmonics have room.
            if bars { self.levels[n] = up * up } else { self.frames[self.at][n] = up * 2.0 - 1.0 }
        };
        for n in a.min(z)..=a.max(z) {
            // A fast finger skips places: they take the line it went along.
            let u = if a == z { 1.0 } else { (n as f32 - a as f32) / (z as f32 - a as f32) };
            put(n, from.1 + (to.1 - from.1) * u);
        }
        if bars {
            let wave = built(&self.levels);
            *self.frame() = wave;
        }
    }

    /// The frames as a wavetable file.
    fn file(&self) -> Vec<u8> {
        let mut all = self.frames.clone();
        all.iter_mut().for_each(|f| level_out(f));
        crate::sounds::wav(1, 44_100, &all.concat())
    }
}

impl Create {
    /// Whether a wave can be drawn for the open channel's instrument.
    pub(super) fn draws_wave(&self) -> bool {
        self.project.channels[self.channel].spec().is_some_and(|s| matches!(s.kind, Kind::Deep { .. }))
    }

    /// The table of its own the open channel plays, if it has one.
    fn wave_file(&self) -> Option<PathBuf> {
        match &self.project.channels[self.channel].sound {
            Sound::Table(p) => Some(p.clone()),
            _ => None,
        }
    }

    /// Keeps the frames as the open channel's own table, heard at once.
    fn keep_wave(&mut self, s: &mut State) {
        let Some(dir) = sound::own_dir("waves") else { return say(s, "No room to keep it".to_owned()) };
        let file = self.fx.wave.file();
        let mut h = DefaultHasher::new();
        file.hash(&mut h);
        let path = dir.join(format!("wave-{:016x}.wav", h.finish()));
        // The same wave is the same file.
        if !path.exists()
            && let Err(e) = std::fs::write(&path, file)
        {
            return say(s, format!("Could not keep it: {e}"));
        }
        self.fx.wave.of = Some(path.clone());
        let Some(spec) = self.project.channels[self.channel].spec() else { return };
        let ch = &mut self.project.channels[self.channel];
        if !matches!(ch.sound, Sound::Table(_)) {
            // It plays on with every knob as it was, its first oscillator on the wave drawn.
            let mut all: Vec<f32> = (0..spec.descs().len()).map(|i| spec.value(i)).collect();
            all[deep::at::OSC + deep::at::TABLE] = OWN as f32;
            all[deep::at::OSC + deep::at::POSITION] = 0.0;
            ch.knobs = all;
        }
        ch.sound = Sound::Table(path);
        self.start(s);
        self.audition();
    }

    pub(super) fn wave_press(&mut self, s: &mut State, t: Wv) {
        match t {
            Wv::Open => {
                let of = self.wave_file();
                self.fx.wave.read(of.as_deref());
                self.fx.wave.on = self.channel;
                self.show(Over::Wave);
                return;
            }
            Wv::Shut => return self.fx.over = Over::None,
            Wv::Bars(on) => {
                self.fx.wave.bars = on;
                return self.fx.wave.weigh();
            }
            Wv::Frame(n) => {
                self.fx.wave.at = usize::from(n);
                return self.fx.wave.weigh();
            }
            Wv::Draw => {
                self.edit();
                self.fx.wave.frame();
                self.fx.wave.pen = Some(self.tap);
                return self.fx.wave.stroke(self.tap, self.tap);
            }
            _ => {}
        }
        self.edit();
        let w = &mut self.fx.wave;
        match t {
            Wv::Shape(4) => {
                // Loud low harmonics and fewer the higher, thrown anew each time.
                let mut seed = sound::stamp() ^ w.levels.iter().fold(7, |a, v| a * 31 + u64::from(v.to_bits()));
                let levels = std::array::from_fn(|h| {
                    seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    let v = (seed >> 40) as f32 / (1u64 << 24) as f32;
                    if h > 0 && v < 0.45 { 0.0 } else { v / (h + 1) as f32 }
                });
                *w.frame() = built(&levels);
            }
            Wv::Shape(n) => *w.frame() = shape(n),
            Wv::Smooth => {
                let f = w.frame();
                for _ in 0..2 {
                    let was = f.clone();
                    const NEAR: usize = 16;
                    for (i, v) in f.iter_mut().enumerate() {
                        let near = (0..=NEAR * 2).map(|k| was[(i + POINTS + k - NEAR) % POINTS]);
                        *v = near.sum::<f32>() / (NEAR * 2 + 1) as f32;
                    }
                }
            }
            Wv::More if w.frames.len() < FRAMES => {
                let like = w.frame().clone();
                w.at += 1;
                w.frames.insert(w.at, like);
            }
            Wv::Less if w.frames.len() > 1 => {
                w.frames.remove(w.at);
                w.at = w.at.min(w.frames.len() - 1);
            }
            _ => {}
        }
        w.weigh();
        self.keep_wave(s);
    }

    pub(super) fn wave_drag(&mut self, x: f32, y: f32) {
        if let Some(from) = self.fx.wave.pen.replace((x, y)) {
            self.fx.wave.stroke(from, (x, y));
        }
    }

    /// The pen lifted: what was drawn is kept and heard.
    pub(super) fn wave_release(&mut self, s: &mut State) {
        if self.fx.wave.pen.take().is_some() {
            self.fx.wave.weigh();
            self.keep_wave(s);
        }
    }

    pub(super) fn wave_board(&mut self, p: &mut Painter, s: &mut State, r: Rect, tint: u32) {
        // Undone or done again under the board, or another channel opened, it is what plays now that is shown and drawn on.
        let now = self.wave_file();
        if self.fx.wave.pen.is_none() && (self.fx.wave.of != now || self.fx.wave.on != self.channel) {
            let at = self.fx.wave.at;
            self.fx.wave.read(now.as_deref());
            self.fx.wave.on = self.channel;
            self.fx.wave.at = at.min(self.fx.wave.frames.len() - 1);
            self.fx.wave.weigh();
        }
        let w = &self.fx.wave;
        let mut chips: Vec<(String, bool, Wv)> = vec![
            ("Back".to_owned(), false, Wv::Shut),
            ("Wave".to_owned(), !w.bars, Wv::Bars(false)),
            ("Harmonics".to_owned(), w.bars, Wv::Bars(true)),
        ];
        chips.extend(SHAPES.iter().zip(0..).map(|(n, k)| ((*n).to_owned(), false, Wv::Shape(k))));
        chips.push(("Smooth".to_owned(), false, Wv::Smooth));
        let several = w.frames.len() > 1;
        if several {
            chips.extend((0..w.frames.len()).map(|n| (format!("{}", n + 1), n == w.at, Wv::Frame(n as u8))));
        }
        if w.frames.len() < FRAMES {
            chips.push(("Add a frame".to_owned(), false, Wv::More));
        }
        if several {
            chips.push(("Take it away".to_owned(), false, Wv::Less));
        }
        let (mut x, mut y) = (r.x, r.y);
        for (label, on, t) in chips {
            let wide = (p.text_width(kit::LABEL, &label) + 24.0).max(TOUCH);
            if x + wide > r.x + r.w && x > r.x {
                (x, y) = (r.x, y + TOUCH + S1);
            }
            x = chip(p, s, Rect::new(x, y, wide, TOUCH), &label, on, Cr::Fx(Fx::Wave(t))) + S1;
        }
        y += TOUCH + S2;
        let b = Rect::new(r.x, y, r.w, (r.y + r.h - y).max(TOUCH));
        kit::well(p, b);
        let g = Rect::new(b.x + S1, b.y + S1, b.w - S1 * 2.0, b.h - S1 * 2.0);
        self.fx.wave.board = g;
        hit(s, b, Target::Create(Cr::Fx(Fx::Wave(Wv::Draw))));
        let w = &self.fx.wave;
        if w.bars {
            let bw = g.w / BARS as f32;
            let number = Style { colour: kit::TEXT3, ..kit::CAPTION };
            for (h, v) in w.levels.iter().enumerate() {
                let (x, up) = (g.x + h as f32 * bw, v.sqrt() * g.h);
                p.rect(x + 1.0, g.y, bw - 2.0, g.h, kit::R1, fade(kit::INK3, 0x60));
                p.rect(x + 1.0, g.y + g.h - up, bw - 2.0, up, kit::R1, tint);
                if (h + 1) % 4 == 0 || h == 0 {
                    kit::centred(p, Rect::new(x - 8.0, g.y, bw + 16.0, 12.0), number, &format!("{}", h + 1));
                }
            }
            return;
        }
        p.rect(g.x, g.y + g.h * 0.5, g.w, 1.0, 0.0, kit::LINE);
        for q in 1..4 {
            p.rect(g.x + g.w * q as f32 / 4.0, g.y, 1.0, g.h, 0.0, kit::LINE_SOFT);
        }
        let n = (g.w / 3.0).max(32.0) as usize;
        let line = |p: &mut Painter, f: &[f32], ink: u32, under: u32| {
            let at = |k: usize| g.y + g.h * (0.5 - 0.5 * f[(k * POINTS / n).min(POINTS - 1)].clamp(-1.0, 1.0));
            trace(p, g, n, at, ink, g.y + g.h * 0.5, under);
        };
        // The next frame shows through, where it is on the way to.
        if let Some(next) = w.frames.get(w.at + 1) {
            line(p, next, fade(look::HEAD, 0x28), 0);
        }
        if let Some(f) = w.frames.get(w.at) {
            line(p, f, tint, fade(tint, 0x20));
        }
        if w.of.is_none() {
            let hint = Rect::new(g.x, g.y + g.h - 24.0, g.w, 14.0);
            kit::centred(p, hint, SMALL, "Draw one turn of the wave with a finger");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::paint_at;
    use super::*;
    use crate::state::View;
    use djsugar_studio::instrument::InstrumentSpec;

    fn open() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = super::super::SOUND;
        let c = s.create.channel;
        let spec = InstrumentSpec::new(Kind::Deep { table: None });
        s.create.project.set_sound(c, Sound::Studio(spec));
        s.create.fx.knobs = true;
        s
    }

    fn press(s: &mut State, t: Wv) {
        s.create_press(Cr::Fx(Fx::Wave(t)), (0.0, 0.0));
        s.create_release(Cr::Fx(Fx::Wave(t)), (0.0, 0.0));
    }

    fn table(s: &State) -> PathBuf {
        match &s.create.project.channels[s.create.channel].sound {
            Sound::Table(p) => p.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn harmonics_are_read_from_a_wave_and_make_it_again() {
        let saw = levels(&shape(2));
        assert!((saw[0] - 1.0).abs() < 1e-3 && (saw[3] - 0.25).abs() < 0.01, "{saw:?}");
        let again = levels(&built(&saw));
        assert!(saw.iter().zip(&again).all(|(a, b)| (a - b).abs() < 0.01));
        let sine = levels(&shape(0));
        assert!(sine[1..].iter().all(|v| *v < 1e-3));
    }

    #[test]
    fn a_wave_drawn_is_the_synths_own_table_and_undo_takes_a_stroke_back() {
        let dir = std::env::temp_dir().join(format!("create-waves-{}", std::process::id()));
        crate::store::keep_in(Some(dir.clone()));
        let mut s = open();
        paint_at(&mut s, 890.0, 411.0);
        press(&mut s, Wv::Open);
        for (w, h) in [(411.0, 890.0), (1920.0, 1080.0), (890.0, 411.0)] {
            paint_at(&mut s, w, h);
            let r = s.rect_of(Target::Create(Cr::Fx(Fx::Wave(Wv::Draw)))).expect("the board");
            assert!(r.h >= 96.0 && r.w > 200.0, "{r:?}");
        }
        press(&mut s, Wv::Shape(0));
        let sine = table(&s);
        let spec = s.create.project.channels[s.create.channel].spec().unwrap();
        assert_eq!(spec.value(deep::at::OSC + deep::at::TABLE), OWN as f32);
        // A stroke across the first quarter, at the bottom.
        let b = s.create.fx.wave.board;
        let t = Cr::Fx(Fx::Wave(Wv::Draw));
        s.create_press(t, (b.x, b.y + b.h));
        s.create_drag(t, b.x + b.w * 0.25, b.y + b.h);
        s.create_release(t, (b.x + b.w * 0.25, b.y + b.h));
        assert_ne!(table(&s), sine);
        assert!(s.create.fx.wave.frames[0][100] < -0.95 && s.create.fx.wave.frames[0][1024].abs() < 0.05);
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert_eq!(table(&s), sine);
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.fx.wave.frames[0][512] > 0.95, "the board shows it again");
        // Undone to where nothing was drawn, the board starts again too; and another channel's is its own.
        s.create_press(Cr::Undo, (0.0, 0.0));
        assert!(matches!(s.create.project.channels[s.create.channel].sound, Sound::Studio(_)));
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.fx.wave.frames[0][512].abs() < 0.6, "the saw it starts with, not the sine undone");
        press(&mut s, Wv::Shape(0));
        let first = s.create.channel;
        let other = Sound::Studio(InstrumentSpec::new(Kind::Deep { table: None }));
        s.create.channel = s.create.project.add_channel("Other", other);
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.fx.wave.frames[0][512].abs() < 0.6);
        s.create.channel = first;
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create.fx.wave.frames[0][512] > 0.95);
        // Two frames, the second with only its third harmonic.
        press(&mut s, Wv::More);
        press(&mut s, Wv::Bars(true));
        paint_at(&mut s, 890.0, 411.0);
        let b = s.create.fx.wave.board;
        let bar = |n: f32| b.x + b.w * (n + 0.5) / BARS as f32;
        for (n, y) in [(0.0, b.y + b.h), (2.0, b.y)] {
            s.create_press(t, (bar(n), y));
            s.create_release(t, (bar(n), y));
        }
        let kept = pads::read(&table(&s)).unwrap();
        assert_eq!(kept.len(), POINTS * 2);
        let second = levels(&kept.left[POINTS..]);
        assert!((second[2] - 1.0).abs() < 1e-3 && second[0] < 0.01, "{second:?}");
        assert!(levels(&kept.left[..POINTS])[2] < 0.01, "the first is as it was");
        press(&mut s, Wv::Less);
        assert_eq!(s.create.fx.wave.frames.len(), 1);
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
