//! The spectrum on the screen: its scale of pitches, the brush under a finger, and what is picked shown just as the
//! work on it takes it.

use std::ops::Range;

use sugar_layout::Rect;
use sugar_ui::Painter;

use super::super::{Cr, kit};
use super::paint::{Mask, Stroke};
use super::row::{Item, button, plain, stepper};
use super::view::PAINT;
use super::{Act, Ed, Grab, PICTURE, Par, Session, spectrum};
use crate::sugar::fade;
use kit::Look;

/// The name of what is picked among the app's pictures, before the spectrum's own.
const VEIL: u64 = PICTURE - 1;
/// How wide and high it is worked out, blown up to the view.
const FINE: (usize, usize) = (240, 160);
/// How far a brush moves before its way is taken down again.
const STEP: f32 = 3.0;

/// The note nearest `hz`, and how far off it is when that is far.
pub(super) fn pitch_of(hz: f32) -> String {
    let key = 69.0 + 12.0 * (hz.max(1.0) / 440.0).log2();
    let near = key.round().clamp(0.0, 127.0);
    let cents = (key - near) * 100.0;
    let off = if cents.abs() < 5.0 { String::new() } else { format!(" {cents:+.0}") };
    format!("{hz:.0} Hz, {}{off}", crate::create::look::name(near as u8))
}

impl Session {
    /// Whether touches on the sound paint its spectrum.
    pub(super) fn painting(&self) -> bool {
        self.tab == PAINT && self.spectral && self.brush
    }

    /// What is picked of the spectrum: what was painted, else the box.
    pub(super) fn mask(&self) -> Option<Mask> {
        // A box lies over what is picked: with nothing picked there is none.
        let band = self.band.filter(|_| self.strokes.is_empty() && self.sel.is_some());
        Some(Mask { band, strokes: self.strokes.clone(), overtones: self.overtones }).filter(|m| !m.is_empty())
    }

    /// The part of the sound that was painted over.
    pub(super) fn painted(&self) -> Option<Range<usize>> {
        let n = self.doc().len() as f64;
        let (a, b) = Mask { strokes: self.strokes.clone(), ..Mask::default() }.span()?;
        let (a, b) = (a.clamp(0.0, n) as usize, b.clamp(0.0, n).ceil() as usize);
        (b > a + 1).then_some(a..b)
    }

    fn spot(&self, x: f32, y: f32) -> (f64, f32) {
        let (lo, hi) = self.sight.seen;
        (self.from + f64::from(x - self.wave.x) * self.per, lo + self.height_at(y) * (hi - lo))
    }

    pub(super) fn brush_down(&mut self, x: f32, y: f32) {
        let size = self.val(Par::Brush);
        let (lo, hi) = self.sight.seen;
        let reach = (f64::from(size) * self.per, size / self.wave.h.max(1.0) * (hi - lo));
        (self.sel, self.band) = (None, None);
        self.strokes.push(Stroke { points: vec![self.spot(x, y)], reach, sight: self.sight });
        self.grab = Some(Grab::Brush);
    }

    pub(super) fn brush_on(&mut self, x: f32, y: f32) {
        let to = self.spot(x, y);
        let (per, tall) = (self.per, self.wave.h / (self.sight.seen.1 - self.sight.seen.0));
        let Some(points) = self.strokes.last_mut().map(|s| &mut s.points) else { return };
        let far = |p: &(f64, f32)| (((to.0 - p.0) / per) as f32).hypot((to.1 - p.1) * tall);
        if points.last().is_none_or(|p| far(p) >= STEP) {
            points.push(to);
        }
    }

    /// The view brought to what is picked, in pitch too when that is a box; all of it when nothing is.
    pub(super) fn closer(&mut self) {
        let Some(r) = self.sel.clone() else {
            (self.sight.seen, self.tall) = ((0.0, 1.0), 1.0);
            return self.view(0.0, 0.0);
        };
        self.zoom_to(&r);
        if let Some((lo, hi)) = self.band.filter(|_| self.spectral) {
            let (lo, hi) = (self.sight.height(lo), self.sight.height(hi));
            let air = (hi - lo) * 0.25;
            self.sight.show(lo - air, hi + air);
        }
    }

    /// Takes down the pitch at a tap on the spectrum and how loud it is there.
    pub(super) fn listen_at(&mut self, (x, y): (f32, f32)) {
        if !self.spectral || !self.wave.hit(x, y) {
            return;
        }
        let hz = self.sight.at(self.height_at(y));
        let d = self.doc();
        let read = |at: i64, n: usize| {
            let from = at.max(0) as usize;
            let s = d.read(from..(at + n as i64).max(0) as usize);
            let mut x = vec![0.0; n];
            let skip = ((from as i64 - at) as usize).min(n);
            x[skip..].iter_mut().zip(s.left.iter().zip(&s.right)).for_each(|(x, (l, r))| *x = (l + r) * 0.5);
            x
        };
        self.probe = Some((hz, spectrum::level(read, d.rate, self.frame_at(x) as i64, hz)));
    }

    /// The tab's buttons: how it is picked, what is done to it, and how the picture shows it.
    pub(super) fn paint_tools(&self) -> Vec<Item<'static>> {
        let ed = Cr::Edit;
        let act = |l: &'static str, a: Act| plain(l, ed(Ed::Do(a)));
        let step = |l: String, p: Par| stepper(l, ed(Ed::Step(p, -1)), ed(Ed::Step(p, 1)));
        let v = |p| self.val(p);
        let chip = |on: bool| if on { Look::On(kit::SUGAR) } else { Look::Quiet };
        let mut all = vec![
            button("Box", chip(!self.brush), ed(Ed::Brush(false))),
            button("Brush", chip(self.brush), ed(Ed::Brush(true))),
        ];
        if self.brush {
            all.push(step(format!("Size {:.0}", v(Par::Brush)), Par::Brush));
        }
        let over = if self.overtones { Look::On(kit::SUGAR) } else { Look::Plain };
        all.push(button("Overtones", over, ed(Ed::Overtones)));
        if self.mask().is_some() {
            all.push(plain("Let go", ed(Ed::Unpaint)));
        }
        let look = match v(Par::Look) as i8 {
            0 => "Even look".into(),
            n if n < 0 => format!("Sharp time {}", -n),
            n => format!("Sharp pitch {n}"),
        };
        all.extend([
            plain("Hear it", ed(Ed::Try(Act::Isolate))),
            button("Erase", Look::Main(kit::SUGAR), ed(Ed::Do(Act::Erase))),
            act("Blend in", Act::Blend),
            step(format!("{:+.0} dB", v(Par::BoxGain)), Par::BoxGain),
            act("Set level", Act::BoxGain),
            act("Only this", Act::Isolate),
            stepper(self.sight.scale.name(), ed(Ed::Scale(-1)), ed(Ed::Scale(1))),
            step(look, Par::Look),
            step(format!("{:.0} dB deep", v(Par::Depth)), Par::Depth),
        ]);
        all
    }

    /// What is picked, washed white over the picture just as strongly as it will be worked on.
    pub(super) fn veiled(&mut self, p: &mut Painter, wave: Rect) {
        // A box without overtones is told by its frame.
        let Some(mask) = self.mask().filter(|m| m.overtones || !m.strokes.is_empty()) else {
            self.veil = None;
            return;
        };
        let of = (mask, self.span(), self.from, self.per, self.sight);
        let (w, h) = FINE;
        if self.veil.as_ref() != Some(&of) || !p.picture(VEIL, wave.x, wave.y, wave.w, wave.h, 0.0, u32::MAX) {
            p.pictures.set(VEIL, w, h, &self.veil_of(&of.0, &of.1));
            self.veil = Some(of);
            p.picture(VEIL, wave.x, wave.y, wave.w, wave.h, 0.0, u32::MAX);
        }
    }

    fn veil_of(&self, mask: &Mask, span: &Range<usize>) -> Vec<u8> {
        let (w, h) = FINE;
        let rate = self.doc().rate;
        let n = spectrum::window(rate);
        let bin = rate / n as f32;
        let mut much = vec![0.0f32; n / 2 + 1];
        let rows: Vec<usize> = (0..h)
            .map(|y| ((self.sight.at(1.0 - (y as f32 + 0.5) / h as f32) / bin).round() as usize).min(n / 2))
            .collect();
        let mut px = vec![0u8; w * h * 4];
        for x in 0..w {
            let at = self.from + (x as f64 + 0.5) / w as f64 * f64::from(self.wave.w) * self.per;
            if mask.strokes.is_empty() && !span.contains(&(at.max(0.0) as usize)) {
                continue;
            }
            mask.weigh(at, bin, (2.0 * bin, n as f64 / 4.0), &mut much);
            for (y, k) in rows.iter().enumerate() {
                let a = (much[*k] * 150.0) as u8;
                px[(y * w + x) * 4..][..4].copy_from_slice(&[a, a, a, a]);
            }
        }
        px
    }

    /// Pitches along the left edge, the round ones first and as many as there is room for.
    pub(super) fn pitches(&self, p: &mut Painter, wave: Rect) {
        const ROUND: [f32; 3] = [1.0, 5.0, 2.0];
        const REST: [f32; 6] = [3.0, 4.0, 7.0, 1.5, 6.0, 8.0];
        let of = |parts: &'static [f32]| parts.iter().flat_map(|m| [100.0, 1_000.0, 10_000.0, 10.0].map(|d| d * m));
        let mut placed: Vec<f32> = Vec::new();
        for hz in of(&ROUND).chain(of(&REST)) {
            let y = wave.y + (1.0 - self.sight.shown(hz)) * wave.h;
            if y < wave.y + 22.0 || y > wave.y + wave.h - 10.0 || placed.iter().any(|o| (o - y).abs() < 24.0) {
                continue;
            }
            placed.push(y);
            let label = if hz >= 1_000.0 { format!("{}k", hz / 1_000.0) } else { format!("{hz}") };
            let w = p.text_width(kit::CAPTION, &label);
            p.rect(wave.x, y - 0.5, 6.0, 1.0, 0.0, fade(kit::TEXT, 0xa0));
            p.rect(wave.x + 8.0, y - 7.0, w + 6.0, 14.0, kit::R1, fade(kit::INK0, 0xa0));
            p.text(wave.x + 11.0, y + 3.5, sugar_ui::Style { colour: kit::TEXT, ..kit::CAPTION }, &label);
        }
    }
}
