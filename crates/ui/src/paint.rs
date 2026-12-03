use bytemuck::{Pod, Zeroable};

use crate::text::{ATLAS, Fonts, Weight};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Quad {
    pub rect: [f32; 4],
    pub radius: f32,
    pub border: f32,
    pub soft: f32,
    pub radial: f32,
    pub fill: u32,
    pub stroke: u32,
    pub fill2: u32,
    pub arc: u32,
}

fn turns(a: f32) -> u32 {
    (a.rem_euclid(1.0) * 65535.0).round() as u32
}

pub const fn rgb(hex: u32) -> u32 {
    rgba(hex << 8 | 0xff)
}

pub const fn rgba(hex: u32) -> u32 {
    hex.swap_bytes()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub px: f32,
    pub weight: Weight,
    pub colour: u32,
}

impl Style {
    pub const fn new(px: f32, weight: Weight, colour: u32) -> Self {
        Self { px, weight, colour }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Glyph {
    pub pos: [f32; 2],
    pub uv: [u16; 4],
    pub colour: u32,
}

/// A picture from the picture texture: where on screen, where in the texture, corner radius, and a tint whose
/// alpha fades it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Pic {
    pub rect: [f32; 4],
    pub uv: [u16; 4],
    pub radius: f32,
    pub tint: u32,
}

/// A pane of glass over what was drawn before it: where, its corner radius, how much of it is there, how far
/// its rim bends what shows through and how wide that rim is; the colour it takes, and its shadow's strength.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Pane {
    pub rect: [f32; 4],
    pub radius: f32,
    pub there: f32,
    pub bend: f32,
    pub curve: f32,
    pub tint: u32,
    pub shade: u32,
    /// Two drops that run into the pane: where, how large, and from how far off they join it.
    pub drops: [[f32; 4]; 2],
}

#[derive(Debug)]
pub struct Painter {
    quads: Vec<Quad>,
    panes: Vec<Pane>,
    /// The panes that come between two layers: after which layer, and which panes.
    sheets: Vec<(usize, std::ops::Range<u32>)>,
    glyphs: Vec<Glyph>,
    pics: Vec<Pic>,
    layers: Vec<(u32, u32, u32)>,
    scale: f32,
    pub fonts: Fonts,
    pub pictures: crate::Pictures,
    /// Dark greys are drawn black: on an OLED screen the pixels behind panels go off.
    pub oled: bool,
}

/// `c` as black when it is an opaque grey dark enough to be a panel's or the backdrop's.
fn blackened(c: u32) -> u32 {
    let [r, g, b, a] = c.to_le_bytes();
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    if a == 0xff && hi <= 0x26 && hi - lo <= 8 { u32::from_le_bytes([0, 0, 0, a]) } else { c }
}

impl Painter {
    pub fn new(fonts: Fonts) -> Self {
        Self {
            quads: Vec::new(),
            panes: Vec::new(),
            sheets: Vec::new(),
            glyphs: Vec::new(),
            pics: Vec::new(),
            layers: Vec::new(),
            scale: 1.0,
            fonts,
            pictures: crate::Pictures::default(),
            oled: false,
        }
    }

    pub fn begin(&mut self, scale: f32) {
        self.quads.clear();
        self.panes.clear();
        self.sheets.clear();
        self.glyphs.clear();
        self.pics.clear();
        self.layers.clear();
        self.pictures.tick();
        self.scale = scale;
    }

    pub fn text(&mut self, x: f32, baseline: f32, style: Style, text: &str) -> f32 {
        self.text_in(x, baseline, f32::INFINITY, style, text)
    }

    pub fn text_in(&mut self, x: f32, baseline: f32, max: f32, style: Style, text: &str) -> f32 {
        let s = self.scale;
        let glyphs = &mut self.glyphs;
        let colour = style.colour;
        let w = self.fonts.layout(text, x * s, baseline * s, style.px * s, style.weight, max * s, |r| {
            glyphs.push(Glyph { pos: [r.x, r.y], uv: r.uv, colour });
        });
        w / s
    }

    pub fn text_width(&self, style: Style, text: &str) -> f32 {
        self.fonts.width(text, style.px, style.weight)
    }

    pub fn layer(&mut self) {
        self.layers.push(self.counts());
    }

    fn counts(&self) -> (u32, u32, u32) {
        (self.quads.len() as u32, self.pics.len() as u32, self.glyphs.len() as u32)
    }

    /// Each layer's shapes, pictures and glyphs, drawn in that order.
    pub(crate) fn spans(&self) -> impl Iterator<Item = [std::ops::Range<u32>; 3]> + '_ {
        let ends = self.layers.iter().copied().chain([self.counts()]);
        let starts = [(0, 0, 0)].into_iter().chain(self.layers.iter().copied());
        starts.zip(ends).map(|(a, b)| [a.0..b.0, a.1..b.1, a.2..b.2])
    }

    /// A pane of glass over everything drawn so far; what is drawn next lies on it. Panes asked for one after
    /// another share one look at what is behind them. `tint`'s alpha is how much of its own colour the glass has.
    #[allow(clippy::too_many_arguments)]
    pub fn glass(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, tint: u32, shade: u32, there: f32) {
        let s = self.scale;
        let n = self.panes.len() as u32;
        let bare = self.layers.last() == Some(&self.counts());
        let layers = self.layers.len();
        match self.sheets.last_mut() {
            Some((layer, panes)) if bare && *layer == layers => panes.end = n + 1,
            _ => {
                self.layer();
                self.sheets.push((self.layers.len(), n..n + 1));
            }
        }
        let curve = (radius.min(w.min(h) * 0.5) * 0.7).clamp(4.0, 20.0) * s;
        self.panes.push(Pane {
            rect: [x * s, y * s, w * s, h * s],
            radius: radius * s,
            there: there.clamp(0.0, 1.0),
            bend: curve * 1.6,
            curve,
            tint,
            shade,
            drops: [[0.0; 4]; 2],
        });
    }

    /// A bead of glass, round all over, that bends everything behind it as a lens does.
    pub fn bead(&mut self, x: f32, y: f32, radius: f32, tint: u32, shade: u32) {
        self.glass(x - radius, y - radius, radius * 2.0, radius * 2.0, radius, tint, shade, 1.0);
        self.lens();
    }

    /// Makes the glass last asked for bend what is behind it as a lens does, round all over.
    pub fn lens(&mut self) {
        if let Some(p) = self.panes.last_mut() {
            (p.curve, p.bend) = (p.radius, p.radius * 0.8);
        }
    }

    /// A drop of the same glass that runs into the pane last asked for once within `join` of it. A pane takes
    /// two; more are left out.
    pub fn drop(&mut self, x: f32, y: f32, radius: f32, join: f32) {
        let s = self.scale;
        if let Some(free) = self.panes.last_mut().and_then(|p| p.drops.iter_mut().find(|d| d[2] <= 0.0)) {
            *free = [x * s, y * s, radius * s, join * s];
        }
    }

    pub fn panes(&self) -> &[Pane] {
        &self.panes
    }

    /// The panes to draw before the span that follows `layers` layers.
    pub(crate) fn sheet(&self, layers: usize) -> Option<std::ops::Range<u32>> {
        self.sheets.iter().find(|s| s.0 == layers).map(|s| s.1.clone())
    }

    pub fn pics(&self) -> &[Pic] {
        &self.pics
    }

    /// Draws the picture kept as `key` over the rectangle, above the layer's shapes; false when there is none.
    #[allow(clippy::too_many_arguments)]
    pub fn picture(&mut self, key: u64, x: f32, y: f32, w: f32, h: f32, radius: f32, tint: u32) -> bool {
        let Some(uv) = self.pictures.find(key) else { return false };
        let s = self.scale;
        self.pics.push(Pic { rect: [x * s, y * s, w * s, h * s], uv, radius: radius * s, tint });
        true
    }

    pub fn glyphs(&self) -> &[Glyph] {
        &self.glyphs
    }

    /// Rows of the glyph atlas to upload; all of it for a `fresh` texture, as after the GPU is recreated.
    pub(crate) fn atlas_update(&mut self, fresh: bool) -> Option<(usize, &[u8])> {
        let (a, b) = if fresh {
            self.fonts.dirty.take();
            Some((0, ATLAS))
        } else {
            self.fonts.dirty.take()
        }?;
        Some((a, &self.fonts.pixels[a * ATLAS..b * ATLAS]))
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, fill: u32) {
        self.outlined(x, y, w, h, radius, fill, 0.0, 0);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn outlined(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, fill: u32, border: f32, stroke: u32) {
        let s = self.scale;
        let fill = if self.oled { blackened(fill) } else { fill };
        self.quads.push(Quad {
            rect: [x * s, y * s, w * s, h * s],
            radius: radius * s,
            border: border * s,
            fill,
            stroke,
            ..Quad::default()
        });
    }

    /// Vertical gradient from `top` to `bottom`.
    #[allow(clippy::too_many_arguments)]
    pub fn gradient(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        top: u32,
        bottom: u32,
        border: f32,
        stroke: u32,
    ) {
        self.outlined(x, y, w, h, radius, top, border, stroke);
        let bottom = if self.oled { blackened(bottom) } else { bottom };
        self.last().fill2 = bottom | u32::from(bottom == 0);
    }

    /// Radial gradient disc from `centre` colour to `edge` colour.
    pub fn disc(&mut self, cx: f32, cy: f32, r: f32, centre: u32, edge: u32) {
        self.rect(cx - r, cy - r, r * 2.0, r * 2.0, r, centre);
        let q = self.last();
        q.fill2 = edge | u32::from(edge == 0);
        q.radial = 1.0;
    }

    /// Soft blurred shape: shadows and neon glow.
    #[allow(clippy::too_many_arguments)]
    pub fn glow(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, blur: f32, colour: u32) {
        self.rect(x, y, w, h, radius, colour);
        self.last().soft = blur * self.scale;
    }

    /// Ring segment of width `thick`, starting at `start` turns clockwise from 12 o'clock for `sweep` turns.
    #[allow(clippy::too_many_arguments)]
    pub fn arc(&mut self, cx: f32, cy: f32, r: f32, thick: f32, start: f32, sweep: f32, colour: u32) {
        if sweep <= 0.0 {
            return;
        }
        self.outlined(cx - r, cy - r, r * 2.0, r * 2.0, r, 0, thick, colour);
        self.last().arc = turns(start) | ((sweep.min(1.0) * 65535.0).round() as u32) << 16;
    }

    /// Filled pie wedge, as `arc` but solid.
    pub fn pie(&mut self, cx: f32, cy: f32, r: f32, start: f32, sweep: f32, colour: u32) {
        if sweep <= 0.0 {
            return;
        }
        self.rect(cx - r, cy - r, r * 2.0, r * 2.0, r, colour);
        self.last().arc = turns(start) | ((sweep.min(1.0) * 65535.0).round() as u32) << 16;
    }

    /// Straight line of width `w` between two points, drawn as a rotated-free thin quad series.
    pub fn line(&mut self, (x0, y0): (f32, f32), (x1, y1): (f32, f32), w: f32, colour: u32) {
        let (dx, dy) = (x1 - x0, y1 - y0);
        let n = (dx.abs().max(dy.abs()) / (w * 0.75).max(0.5)).ceil().max(1.0) as usize;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            self.rect(x0 + dx * t - w * 0.5, y0 + dy * t - w * 0.5, w, w, w * 0.5, colour);
        }
    }

    fn last(&mut self) -> &mut Quad {
        self.quads.last_mut().expect("pushed")
    }

    pub fn quads(&self) -> &[Quad] {
        &self.quads
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_pack_as_rgba_bytes() {
        assert_eq!(rgb(0x112233).to_le_bytes(), [0x11, 0x22, 0x33, 0xff]);
        assert_eq!(rgba(0x11223344).to_le_bytes(), [0x11, 0x22, 0x33, 0x44]);
    }

    #[test]
    fn quad_is_48_bytes() {
        assert_eq!(size_of::<Quad>(), 48);
    }

    #[test]
    fn panes_one_after_another_share_a_sheet() {
        let mut p = Painter::new(Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        p.begin(1.0);
        p.rect(0.0, 0.0, 9.0, 9.0, 0.0, 0);
        p.glass(0.0, 0.0, 4.0, 4.0, 1.0, 0, 0, 1.0);
        p.glass(4.0, 0.0, 4.0, 4.0, 1.0, 0, 0, 1.0);
        p.rect(0.0, 0.0, 1.0, 1.0, 0.0, 0);
        p.glass(0.0, 4.0, 4.0, 4.0, 1.0, 0, 0, 1.0);
        assert_eq!(size_of::<Pane>(), 72);
        p.drop(1.0, 1.0, 2.0, 3.0);
        p.drop(1.0, 1.0, 2.0, 3.0);
        p.drop(9.0, 9.0, 2.0, 3.0);
        assert_eq!(p.panes()[2].drops[1], [1.0, 1.0, 2.0, 3.0]);
        assert_eq!(p.sheet(0), None);
        assert_eq!(p.sheet(1), Some(0..2));
        assert_eq!(p.sheet(2), Some(2..3));
        assert_eq!(p.spans().count(), 3);
    }

    #[test]
    fn glyph_is_20_bytes() {
        assert_eq!(size_of::<Glyph>(), 20);
    }

    #[test]
    fn begin_keeps_capacity() {
        let mut p = Painter::new(Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        p.begin(2.0);
        p.rect(1.0, 2.0, 3.0, 4.0, 0.0, 0);
        let cap = p.quads.capacity();
        p.begin(1.0);
        assert!(p.quads().is_empty());
        assert_eq!(p.quads.capacity(), cap);
    }
}
