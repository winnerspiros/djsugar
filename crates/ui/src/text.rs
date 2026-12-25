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

/// Finds a font of the system's that has a letter the fonts on hand lack, or None when the system has none.
pub type Spare = fn(char) -> Option<&'static [u8]>;

/// Whether the font in `data` (the first of a collection) has a glyph for `c`.
pub fn has_letter(data: &'static [u8], c: char) -> bool {
    Font::new(data, 0).is_some_and(|f| f.charmap().map_unicode(c).is_some())
}

/// How many of the system's fonts are held at most: each is mapped, not read, but each costs a parse.
const SPARES: usize = 6;

pub struct Fonts {
    faces: [ScalerFont; 3],
    scale_unit: f32,
    /// The system's fonts for other scripts, each with its unit, taken as letters wanted them, and how to find more.
    spares: Vec<(ScalerFont, f32)>,
    find_spare: Option<Spare>,
    /// Letters no font of the system's has, so they are asked for once.
    missing: std::collections::HashSet<char>,
    cache: HashMap<u64, Option<Slot>, BuildHasherDefault<IdHasher>>,
    /// Each letter's glyph, whether the spare font's, and its advance, by weight: looked up in the font once.
    found: std::cell::RefCell<HashMap<u64, Found, BuildHasherDefault<IdHasher>>>,
    /// The same for ASCII, looked up when the fonts are made: most words on screen are these, and an index is
    /// cheaper than a map. No spare font is ever taken for ASCII, so this never goes stale.
    ascii: Box<[[Found; 128]; 3]>,
    raster: Raster,
    pub(crate) pixels: Vec<u8>,
    shelf: (u16, u16, u16),
    pub(crate) dirty: Option<(usize, usize)>,
    /// Set when the atlas filled and was emptied since the frame began: letters placed before then are gone.
    pub(crate) wiped: bool,
    /// Set while a frame is painted again after a wipe: a frame that alone needs more than the atlas holds grows
    /// it by another `ATLAS` rows, up to `most`, instead of wiping letters it already placed.
    pub(crate) grow: bool,
    /// Rows the atlas has now, and the most it may have (the GPU's largest texture side).
    pub(crate) height: usize,
    pub(crate) most: usize,
    /// Glyphs drawn into the atlas and times it was emptied, since last taken: letters drawn again each frame
    /// (a size that keeps changing, an atlas too small for the page) show here as layout time.
    pub(crate) made: (u32, u32),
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

/// A letter's glyph, which font has it (0 the app's own, then each spare from 1), and how far it moves the pen at
/// one unit of size.
type Found = Option<(GlyphId, u8, f32)>;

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
        let mut fonts = Self {
            faces,
            scale_unit,
            spares: Vec::new(),
            find_spare: None,
            missing: Default::default(),
            cache: HashMap::default(),
            found: std::cell::RefCell::default(),
            ascii: Box::new([[None; 128]; 3]),
            raster: Raster::new(),
            pixels: vec![0; ATLAS * ATLAS],
            shelf: (1, 1, 0),
            dirty: None,
            wiped: false,
            grow: false,
            height: ATLAS,
            most: 2 * ATLAS,
            made: (0, 0),
        };
        for (w, weight) in [Weight::Regular, Weight::Semibold, Weight::Bold].into_iter().enumerate() {
            for c in 0..128u8 {
                fonts.ascii[w][usize::from(c)] = fonts.look_up(char::from(c), weight);
            }
        }
        fonts
    }

    /// Letters the font has none of are drawn from fonts `find` gives, each looked for when its first letter is met.
    #[must_use]
    pub fn with_spare(mut self, find: Spare) -> Self {
        self.find_spare = Some(find);
        self
    }

    /// The glyph for `c`, whether it is the spare font's, and how far it moves the pen at one unit of size.
    fn find(&self, c: char, weight: Weight) -> Found {
        if c.is_ascii() {
            return self.ascii[weight as usize][c as usize];
        }
        let key = u64::from(u32::from(c)) | (weight as u64) << 32;
        if let Some(&known) = self.found.borrow().get(&key) {
            return known;
        }
        let looked = self.look_up(c, weight);
        self.found.borrow_mut().insert(key, looked);
        looked
    }

    fn look_up(&self, c: char, weight: Weight) -> Found {
        let f = &self.faces[weight as usize];
        if let Some(g) = f.font().charmap().map_unicode(c) {
            return Some((g, 0, f.linear_glyph_metrics().h_advance(g) * self.scale_unit));
        }
        for (n, (f, unit)) in self.spares.iter().enumerate() {
            if let Some(g) = f.font().charmap().map_unicode(c) {
                return Some((g, n as u8 + 1, f.linear_glyph_metrics().h_advance(g) * unit));
            }
        }
        // A letter nothing has is the font's own missing-letter box, so a line of them is never blank. Joiners
        // and little pictures are left out instead: a box where a heart was meant reads as a fault.
        let unseen = c.is_whitespace()
            || c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{206f}' | '\u{2600}'..='\u{27bf}'
            | '\u{2b00}'..='\u{2bff}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{1f000}'..='\u{1faff}'
            | '\u{e0000}'..='\u{e007f}');
        (!unseen).then(|| (GlyphId::NOTDEF, 0, f.linear_glyph_metrics().h_advance(GlyphId::NOTDEF) * self.scale_unit))
    }

    /// Has a font on hand for each letter of `text` the fonts held lack, asking the system once per letter.
    fn spare_for(&mut self, text: &str) {
        let Some(find) = self.find_spare else { return };
        if text.is_ascii() {
            return;
        }
        let mut took = false;
        for c in text.chars() {
            if c.is_ascii() || c.is_whitespace() || self.known(c) || self.missing.contains(&c) || self.has(c) {
                continue;
            }
            let font = find(c).and_then(|data| Font::new(data, 0)).filter(|f| f.charmap().map_unicode(c).is_some());
            match font {
                Some(font) if self.spares.len() < SPARES => {
                    let unit = f32::from(font.units_per_em()).recip();
                    self.spares.push((ScalerFont::unhinted(font.instance_builder().build(), None), unit));
                    took = true;
                }
                _ => {
                    self.missing.insert(c);
                }
            }
        }
        if took {
            // Letters that were boxes may be in the font taken.
            self.found.get_mut().clear();
        }
    }

    /// Whether `c` was already found in a font held, which a map lookup tells without asking each font's charmap.
    fn known(&self, c: char) -> bool {
        let key = u64::from(u32::from(c)) | (Weight::Regular as u64) << 32;
        matches!(self.found.borrow().get(&key), Some(Some((g, ..))) if *g != GlyphId::NOTDEF)
    }

    /// Whether a font held has `c`.
    fn has(&self, c: char) -> bool {
        let held = |f: &ScalerFont| f.font().charmap().map_unicode(c).is_some();
        held(&self.faces[0]) || self.spares.iter().any(|(f, _)| held(f))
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
        let s = match spare {
            0 => s,
            n => px * self.spares.get(usize::from(n) - 1).map_or(self.scale_unit, |(_, unit)| *unit),
        };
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
        (usize::from(sy) + usize::from(sh) + 1).min(self.height)
    }

    fn rasterize(&mut self, weight: Weight, spare: u8, g: GlyphId, s: f32) -> Option<Slot> {
        let f = match usize::from(spare).checked_sub(1).and_then(|n| self.spares.get(n)) {
            Some((f, _)) => f,
            None => &self.faces[weight as usize],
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
        self.made.0 += 1;
        let (mut sx, mut sy, mut sh) = self.shelf;
        if usize::from(sx) + w + 1 > ATLAS {
            sx = 1;
            sy += sh + 1;
            sh = 0;
        }
        if usize::from(sy) + h + 1 > self.height && self.grow && self.height + ATLAS <= self.most {
            self.height += ATLAS;
            self.pixels.resize(self.height * ATLAS, 0);
        }
        if usize::from(sy) + h + 1 > self.height {
            self.cache.clear();
            self.pixels.fill(0);
            (sx, sy, sh) = (1, 1, 0);
            self.dirty = Some((0, self.height));
            self.wiped = true;
            self.made.1 += 1;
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

/// A line of words broken at spaces into rows: each row's bytes in the line, three at most. Kept by value, so
/// breaking a line again each frame asks for no memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rows {
    ends: [(usize, usize); 3],
    n: usize,
}

impl Rows {
    /// Each row's bytes, its spaces trimmed off.
    pub fn iter(&self) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        self.ends[..self.n].iter().map(|&(a, b)| a..b)
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }
}

/// `text`'s bytes `a..b` without the spaces at either end.
fn trimmed(text: &str, a: usize, b: usize) -> (usize, usize) {
    let t = &text[a..b];
    let lead = t.len() - t.trim_start().len();
    (a + lead, a + lead + t.trim().len())
}

/// Breaks `text` into as few rows as fit in `room`, up to `most` (one to three), each broken at a space so that
/// the rows come out as near one width as can be; `wide` measures a piece. A line that fits stays whole; one that
/// fits in no number of rows is given the most and the narrowest widest row, for the caller to set smaller.
pub fn balanced(text: &str, room: f32, most: usize, wide: impl Fn(&str) -> f32) -> Rows {
    let mut rows = Rows { ends: [(0, 0); 3], n: 1 };
    rows.ends[0] = trimmed(text, 0, text.len());
    if rows.ends[0].0 == rows.ends[0].1 {
        rows.n = 0;
        return rows;
    }
    let row = |a: usize, b: usize| {
        let (a, b) = trimmed(text, a, b);
        wide(&text[a..b])
    };
    if most < 2 || row(0, text.len()) <= room {
        return rows;
    }
    let spaces = || text.char_indices().filter(|c| c.1 == ' ').map(|c| c.0);
    let mut best = f32::INFINITY;
    for s in spaces() {
        let w = row(0, s).max(row(s + 1, text.len()));
        if w < best && row(0, s) > 0.0 && row(s + 1, text.len()) > 0.0 {
            best = w;
            rows.ends[..2].copy_from_slice(&[trimmed(text, 0, s), trimmed(text, s + 1, text.len())]);
            rows.n = 2;
        }
    }
    if most < 3 || best <= room {
        return rows;
    }
    for i in spaces() {
        let first = row(0, i);
        if first == 0.0 || first >= best {
            continue;
        }
        for j in spaces().filter(|&j| j > i + 1) {
            let (mid, last) = (row(i + 1, j), row(j + 1, text.len()));
            let w = first.max(mid).max(last);
            if w < best && mid > 0.0 && last > 0.0 {
                best = w;
                rows.ends = [trimmed(text, 0, i), trimmed(text, i + 1, j), trimmed(text, j + 1, text.len())];
                rows.n = 3;
            }
        }
    }
    rows
}

/// How far left a line `wide` across is moved in `room` so that the place `at` along it, where the singing has
/// come to, stays in sight: not at all while it fits, else the singing held a little left of the middle, the
/// line's ends never brought in past the room's.
pub fn slide(wide: f32, room: f32, at: f32) -> f32 {
    if wide <= room {
        return 0.0;
    }
    (at - room * 0.4).clamp(0.0, wide - room)
}

#[cfg(test)]
mod tests {
    use super::*;

    static FONT: &[u8] = include_bytes!("../../../res/fonts/Inter.ttf");

    #[test]
    fn letters_the_font_lacks_come_from_the_spare() {
        fn spare(_: char) -> Option<&'static [u8]> {
            let all = [
                "/usr/share/fonts/opentype/ipafont-gothic/ipag.ttf",
                "/usr/share/fonts/truetype/fonts-japanese-gothic.ttf",
            ];
            all.iter().find_map(|p| std::fs::read(p).ok()).map(|data| &*data.leak())
        }
        if spare('a').is_none() {
            return;
        }
        let mut runs = 0;
        let mut f = Fonts::new(FONT).with_spare(spare);
        let wide = f.layout("a\u{3042}\u{6f22}", 0.0, 20.0, 16.0, Weight::Semibold, 500.0, |_| runs += 1);
        assert_eq!(runs, 3);
        assert!(wide > 30.0 && f.width("\u{3042}", 16.0, Weight::Regular) > 10.0, "{wide}");
    }

    #[test]
    fn each_script_is_drawn_from_a_font_that_has_it_and_a_letter_none_has_is_a_box() {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        // The app's own font stands in for a system font that has Georgian: what matters is which letters ask.
        fn finder(c: char) -> Option<&'static [u8]> {
            ASKED.fetch_add(1, Relaxed);
            ('\u{10d0}'..='\u{10ff}').contains(&c).then_some(FONT)
        }
        let mut f = Fonts::new(FONT).with_spare(finder);
        let mut runs = 0;
        // Inter lacks Georgian, so with the made-up finder each letter is still boxed (the stand-in lacks it too),
        // but each is asked for only once, however often the line is drawn.
        for _ in 0..3 {
            f.layout("ჩემთან", 0.0, 20.0, 16.0, Weight::Regular, f32::INFINITY, |_| runs += 1);
        }
        assert_eq!(ASKED.load(Relaxed), 6);
        assert_eq!(runs, 18, "a letter no font has draws as a box, never as nothing");
        assert!(f.width("ჩემთან", 16.0, Weight::Regular) > 30.0);
        // Joiners and marks of no width stay unseen.
        assert_eq!(f.width("\u{200d}\u{fe0f}", 16.0, Weight::Regular), 0.0);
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

    fn rows_of(text: &str, room: f32, most: usize) -> Vec<String> {
        let f = Fonts::new(FONT);
        let r = balanced(text, room, most, |t| f.width(t, 16.0, Weight::Bold));
        r.iter().map(|b| text[b].to_owned()).collect()
    }

    #[test]
    fn a_line_that_fits_stays_whole() {
        let f = Fonts::new(FONT);
        let line = "Το σηκώνει και μετά";
        assert_eq!(rows_of(line, f.width(line, 16.0, Weight::Bold) + 1.0, 3), [line]);
        assert!(rows_of("   ", 100.0, 3).is_empty());
    }

    #[test]
    fn a_long_line_breaks_into_rows_near_one_width() {
        let f = Fonts::new(FONT);
        let greek = "Βάζω τα χέρια στον κώλο και την πιάνω και το σηκώνει και μετά το ρίχνει κάτω";
        let full = f.width(greek, 16.0, Weight::Bold);
        let two = rows_of(greek, full * 0.6, 3);
        assert_eq!(two.len(), 2);
        assert_eq!(two.join(" "), greek);
        let w: Vec<f32> = two.iter().map(|r| f.width(r, 16.0, Weight::Bold)).collect();
        assert!(w.iter().all(|&w| w <= full * 0.6), "{w:?}");
        let three = rows_of(greek, full * 0.4, 3);
        assert_eq!(three.len(), 3);
        assert_eq!(three.join(" "), greek);
        // Georgian, set from the spare font or not at all, still breaks at its spaces.
        let georgian = "მე შენ მიყვარხარ ძალიან ძალიან";
        assert_eq!(rows_of(georgian, 0.0, 2).join(" "), georgian);
        let mixed = "Σ' αγαπώ baby, μείνε εδώ tonight";
        let full = f.width(mixed, 16.0, Weight::Bold);
        let rows = rows_of(mixed, full * 0.7, 2);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows.join(" "), mixed);
        // One word too long for the room stays one row: it is set smaller, never cut.
        assert_eq!(rows_of("Supercalifragilistic", 10.0, 3).len(), 1);
    }

    #[test]
    fn a_line_slides_only_when_it_runs_past_the_room() {
        assert_eq!(slide(100.0, 200.0, 90.0), 0.0);
        assert_eq!(slide(400.0, 200.0, 10.0), 0.0);
        assert_eq!(slide(400.0, 200.0, 180.0), 100.0);
        assert_eq!(slide(400.0, 200.0, 400.0), 200.0);
        let mut was = 0.0;
        for at in 0..=400 {
            let now = slide(400.0, 200.0, at as f32);
            assert!(now >= was && (at as f32) - now >= 0.0 && (at as f32) - now <= 200.0);
            was = now;
        }
    }

    #[test]
    fn bold_is_wider() {
        let f = Fonts::new(FONT);
        assert!(f.width("Sugar", 16.0, Weight::Bold) > f.width("Sugar", 16.0, Weight::Regular));
    }

    /// How long laying out a line takes once its glyphs are in the atlas, as the painter does each frame.
    #[test]
    #[ignore = "a timing, not a check"]
    fn how_long_a_line_takes_to_lay_out() {
        fn spare(_: char) -> Option<&'static [u8]> {
            None
        }
        let mut f = Fonts::new(FONT).with_spare(spare);
        let lines = [
            ("ascii", "Midnight Drive (Extended Club Mix) - The Sugar Band"),
            ("accents", "D\u{e9}j\u{e0} vu \u{e0} Montr\u{e9}al - Bj\u{f6}rk \u{c5}ngstr\u{f6}m Kr\u{e4}ftig"),
            (
                "cyrillic",
                "\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442} \u{43c}\u{438}\u{440} \u{43d}\u{43e}\u{447}\u{44c}",
            ),
        ];
        for (name, line) in lines {
            let mut n = 0usize;
            f.layout(line, 0.0, 20.0, 16.0, Weight::Regular, 300.0, |_| ());
            let rounds = 20_000;
            let t = std::time::Instant::now();
            for _ in 0..rounds {
                f.layout(line, 0.0, 20.0, 16.0, Weight::Regular, 300.0, |_| n += 1);
                f.layout(line, 0.0, 20.0, 16.0, Weight::Semibold, f32::INFINITY, |_| n += 1);
            }
            let per = t.elapsed().as_nanos() as f64 / (2.0 * f64::from(rounds) * line.chars().count() as f64);
            println!("{name}: {per:.1} ns per letter ({n} glyphs)");
        }
    }
}
