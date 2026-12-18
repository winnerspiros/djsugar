use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use skrifa::font::Font;
use skrifa::{DrawMemory, GlyphId, PathSink, ScalerFont};

use crate::raster::Raster;

pub const ATLAS: usize = 2048;
const WEIGHTS: [f32; 3] = [400.0, 600.0, 800.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Semibold,
    Bold,
}

#[derive(Default)]
struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, _: &[u8]) {
        unreachable!()
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

#[derive(Clone, Copy)]
struct Slot {
    uv: [u16; 4],
    left: i16,
    top: i16,
}

/// Finds a font of the system's for the letters the app's own has none of.
pub type Spare = fn() -> Option<&'static [u8]>;

pub struct Fonts {
    faces: [ScalerFont; 3],
    scale_unit: f32,
    /// The system's font for other scripts and its unit, once a letter wanted it; before that, how to find it.
    spare: Option<(ScalerFont, f32)>,
    find_spare: Option<Spare>,
    cache: HashMap<u64, Option<Slot>, BuildHasherDefault<IdHasher>>,
    /// Each letter's glyph, whether the spare font's, and its advance, by weight: looked up in the font once.
    found: std::cell::RefCell<HashMap<u64, Found, BuildHasherDefault<IdHasher>>>,
    raster: Raster,
    pub(crate) pixels: Vec<u8>,
    shelf: (u16, u16, u16),
    pub(crate) dirty: Option<(usize, usize)>,
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fonts").field("glyphs", &self.cache.len()).finish()
    }
}

struct Outline<'a> {
    r: &'a mut Raster,
    s: f32,
    ox: f32,
    oy: f32,
    start: (f32, f32),
    at: (f32, f32),
}

impl Outline<'_> {
    fn p(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.s + self.ox, self.oy - y * self.s)
    }
}

impl PathSink for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = self.p(x, y);
        self.at = self.start;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.p(x, y);
        self.r.line(self.at, p);
        self.at = p;
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (c, p) = (self.p(x1, y1), self.p(x, y));
        self.r.quad(self.at, c, p);
        self.at = p;
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (c1, c2, p) = (self.p(x1, y1), self.p(x2, y2), self.p(x, y));
        self.r.cubic(self.at, c1, c2, p);
        self.at = p;
    }
    fn close(&mut self) {
        if self.at != self.start {
            self.r.line(self.at, self.start);
        }
        self.at = self.start;
    }
}

/// A letter's glyph, whether it is the spare font's, and how far it moves the pen at one unit of size.
type Found = Option<(GlyphId, bool, f32)>;

pub(crate) struct Run {
    pub uv: [u16; 4],
    pub x: f32,
    pub y: f32,
}

impl Fonts {
    pub fn new(data: &'static [u8]) -> Self {
        let font = Font::new(data, 0).expect("bundled font parses");
        let faces =
            WEIGHTS.map(|w| ScalerFont::unhinted(font.instance_builder().variations([("wght", w)]).build(), None));
        let scale_unit = f32::from(font.units_per_em()).recip();
        Self {
            faces,
            scale_unit,
            spare: None,
            find_spare: None,
            cache: HashMap::default(),
            found: std::cell::RefCell::default(),
            raster: Raster::new(),
            pixels: vec![0; ATLAS * ATLAS],
            shelf: (1, 1, 0),
            dirty: None,
        }
    }

    /// Letters the font has none of are drawn from the one `find` gives, looked for when the first is met.
    #[must_use]
    pub fn with_spare(mut self, find: Spare) -> Self {
        self.find_spare = Some(find);
        self
    }

    /// The glyph for `c`, whether it is the spare font's, and how far it moves the pen at one unit of size.
    fn find(&self, c: char, weight: Weight) -> Option<(GlyphId, bool, f32)> {
        let key = u64::from(u32::from(c)) | (weight as u64) << 32;
        if let Some(&known) = self.found.borrow().get(&key) {
            return known;
        }
        let looked = self.look_up(c, weight);
        self.found.borrow_mut().insert(key, looked);
        looked
    }

    fn look_up(&self, c: char, weight: Weight) -> Option<(GlyphId, bool, f32)> {
        let f = &self.faces[weight as usize];
        if let Some(g) = f.font().charmap().map_unicode(c) {
            return Some((g, false, f.linear_glyph_metrics().h_advance(g) * self.scale_unit));
        }
        let (f, unit) = self.spare.as_ref()?;
        let g = f.font().charmap().map_unicode(c)?;
        Some((g, true, f.linear_glyph_metrics().h_advance(g) * unit))
    }

    /// Has the spare font on hand if `text` holds a letter the app's own lacks.
    fn spare_for(&mut self, text: &str) {
        if self.find_spare.is_none() || text.is_ascii() {
            return;
        }
        let map = self.faces[0].font().charmap();
        if text.chars().all(|c| c.is_whitespace() || map.map_unicode(c).is_some()) {
            return;
        }
        let found = self.find_spare.take().and_then(|find| find()).and_then(|data| Font::new(data, 0));
        self.spare = found.map(|font| {
            let unit = f32::from(font.units_per_em()).recip();
            (ScalerFont::unhinted(font.instance_builder().build(), None), unit)
        });
        // A letter that was missing may be in the spare font.
        self.found.get_mut().clear();
    }

    pub fn width(&self, text: &str, px: f32, weight: Weight) -> f32 {
        text.chars().filter_map(|c| self.find(c, weight)).map(|(.., advance)| advance).sum::<f32>() * px
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn layout(
        &mut self,
        text: &str,
        x: f32,
        baseline: f32,
        px: f32,
        weight: Weight,
        max: f32,
        mut emit: impl FnMut(Run),
    ) -> f32 {
        self.spare_for(text);
        // With no limit there is nothing to measure before drawing.
        let (limit, ellipsis) = if max == f32::INFINITY || self.width(text, px, weight) <= max {
            (f32::INFINITY, false)
        } else {
            (max - self.width("\u{2026}", px, weight), true)
        };
        let s = px * self.scale_unit;
        let mut pen = x;
        for c in text.chars() {
            let adv = self.glyph(c, x, pen, baseline, px, s, weight, &mut emit, limit);
            match adv {
                Some(a) => pen += a,
                None => break,
            }
        }
        if ellipsis {
            pen += self.glyph('\u{2026}', x, pen, baseline, px, s, weight, &mut emit, f32::INFINITY).unwrap_or(0.0);
        }
        pen - x
    }

    #[allow(clippy::too_many_arguments)]
    fn glyph(
        &mut self,
        c: char,
        x: f32,
        pen: f32,
        baseline: f32,
        px: f32,
        s: f32,
        weight: Weight,
        emit: &mut impl FnMut(Run),
        limit: f32,
    ) -> Option<f32> {
        let Some((g, spare, advance)) = self.find(c, weight) else { return Some(0.0) };
        let adv = advance * px;
        if pen + adv - x > limit {
            return None;
        }
        let s = if spare { px * self.spare.as_ref().map_or(self.scale_unit, |(_, unit)| *unit) } else { s };
        let key =
            u64::from(g.to_u32()) | ((px * 4.0).round() as u64) << 16 | (weight as u64) << 40 | u64::from(spare) << 44;
        let slot = match self.cache.get(&key) {
            Some(&slot) => slot,
            None => {
                let slot = self.rasterize(weight, spare, g, s);
                self.cache.insert(key, slot);
                slot
            }
        };
        if let Some(sl) = slot {
            emit(Run { uv: sl.uv, x: pen.round() + f32::from(sl.left), y: baseline.round() - f32::from(sl.top) });
        }
        Some(adv)
    }

    /// The atlas's rows that hold any glyph, from the top.
    pub(crate) fn rows_used(&self) -> usize {
        let (_, sy, sh) = self.shelf;
        (usize::from(sy) + usize::from(sh) + 1).min(ATLAS)
    }

    fn rasterize(&mut self, weight: Weight, spare: bool, g: GlyphId, s: f32) -> Option<Slot> {
        let f = match &self.spare {
            Some((f, _)) if spare => f,
            _ => &self.faces[weight as usize],
        };
        let e = f.linear_glyph_metrics().extents(g)?;
        if e.width <= 0.0 || e.height <= 0.0 {
            return None;
        }
        let x0 = (e.x_bearing * s).floor() - 1.0;
        let x1 = ((e.x_bearing + e.width) * s).ceil() + 1.0;
        let y0 = ((e.y_bearing - e.height) * s).floor() - 1.0;
        let y1 = (e.y_bearing * s).ceil() + 1.0;
        let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
        if w >= ATLAS || h >= ATLAS {
            return None;
        }
        let (mut sx, mut sy, mut sh) = self.shelf;
        if usize::from(sx) + w + 1 > ATLAS {
            sx = 1;
            sy += sh + 1;
            sh = 0;
        }
        if usize::from(sy) + h + 1 > ATLAS {
            self.cache.clear();
            self.pixels.fill(0);
            (sx, sy, sh) = (1, 1, 0);
            self.dirty = Some((0, ATLAS));
        }
        self.raster.reset(w, h);
        let outline = f.outline(g)?;
        outline
            .draw(
                DrawMemory::Scratch,
                &mut Outline { r: &mut self.raster, s, ox: -x0, oy: y1, start: (0.0, 0.0), at: (0.0, 0.0) },
            )
            .ok()?;
        let at = usize::from(sy) * ATLAS + usize::from(sx);
        self.raster.write(&mut self.pixels[at..], ATLAS);
        let rows = (usize::from(sy), usize::from(sy) + h);
        self.dirty = Some(self.dirty.map_or(rows, |(a, b)| (a.min(rows.0), b.max(rows.1))));
        let slot = Slot { uv: [sx, sy, w as u16, h as u16], left: x0 as i16, top: y1 as i16 };
        self.shelf = (sx + w as u16 + 1, sy, sh.max(h as u16));
        Some(slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static FONT: &[u8] = include_bytes!("../../../res/fonts/Inter.ttf");

    #[test]
    fn letters_the_font_lacks_come_from_the_spare() {
        fn spare() -> Option<&'static [u8]> {
            let all = [
                "/usr/share/fonts/opentype/ipafont-gothic/ipag.ttf",
                "/usr/share/fonts/truetype/fonts-japanese-gothic.ttf",
            ];
            all.iter().find_map(|p| std::fs::read(p).ok()).map(|data| &*data.leak())
        }
        if spare().is_none() {
            return;
        }
        let mut plain = Fonts::new(FONT);
        let mut runs = 0;
        plain.layout("\u{3042}\u{6f22}", 0.0, 20.0, 16.0, Weight::Regular, 500.0, |_| runs += 1);
        assert_eq!((runs, plain.width("\u{3042}", 16.0, Weight::Regular)), (0, 0.0));
        let mut f = Fonts::new(FONT).with_spare(spare);
        let wide = f.layout("a\u{3042}\u{6f22}", 0.0, 20.0, 16.0, Weight::Semibold, 500.0, |_| runs += 1);
        assert_eq!(runs, 3);
        assert!(wide > 30.0 && f.width("\u{3042}", 16.0, Weight::Regular) > 10.0, "{wide}");
    }

    #[test]
    fn glyphs_are_cached_once() {
        let mut f = Fonts::new(FONT);
        let mut n = 0;
        f.layout("DJ Sugar", 0.0, 20.0, 16.0, Weight::Regular, f32::INFINITY, |_| n += 1);
        let cached = f.cache.len();
        f.layout("DJ Sugar", 0.0, 20.0, 16.0, Weight::Regular, f32::INFINITY, |_| n += 1);
        assert_eq!(n, 14);
        assert_eq!(f.cache.len(), cached);
        assert!(f.pixels.contains(&255));
    }

    #[test]
    fn long_text_is_cut_with_an_ellipsis() {
        let mut f = Fonts::new(FONT);
        let full = f.width("we drive until the city sleeps", 16.0, Weight::Bold);
        let w = f.layout("we drive until the city sleeps", 0.0, 20.0, 16.0, Weight::Bold, full * 0.5, |_| {});
        assert!(w <= full * 0.5 + 0.01, "{w} > {}", full * 0.5);
        assert!(w > full * 0.3);
    }

    #[test]
    fn bold_is_wider() {
        let f = Fonts::new(FONT);
        assert!(f.width("Sugar", 16.0, Weight::Bold) > f.width("Sugar", 16.0, Weight::Regular));
    }
}
