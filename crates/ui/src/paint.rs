use bytemuck::{Pod, Zeroable};

use crate::frame::mix;
use crate::text::{ATLAS, Fonts, Weight};

/// The kind of a deck's moving waveform: see [`Painter::wave`].
const WAVE: f32 = -6.0;
/// The kinds of a triangle, and of a plain box turned about its middle: see [`Painter::tri`] and [`Painter::line`].
const WEDGE: f32 = -3.0;
const TURNED: f32 = 0.25;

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

/// What differed first between a frame and the one before it, put in words only when the log is written.
#[derive(Clone, Copy, Debug)]
pub enum Change {
    Shape(usize, usize, Quad),
    Count(usize, usize),
    Other(usize, usize),
}

impl std::fmt::Display for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Shape(i, n, q) => write!(f, "shape {i} of {n} {q:?}"),
            Self::Count(now, was) => write!(f, "{now} shapes, were {was}"),
            Self::Other(glyphs, pics) => write!(f, "not the shapes: {glyphs} glyphs, {pics} pictures"),
        }
    }
}

/// Which pipeline draws a quad: the lean one for plain shapes, one for the music's pictures of each look, or the
/// one for every other shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Plain,
    Shapes,
    Scene(u32),
}

impl Quad {
    /// Where it is drawn, padded and turned as quad.wgsl does: left, top, right and bottom.
    pub(crate) fn bounds(&self) -> [f32; 4] {
        let pad = 1.0 + self.soft;
        let [x, y, w, h] = self.rect;
        let (mut hx, mut hy) = (w * 0.5 + pad, h * 0.5 + pad);
        if self.radial == TURNED {
            let part = |s: u32| f32::from((self.stroke >> s) as u16 as i16).abs() / 32767.0;
            let (c, s) = (part(0), part(16));
            (hx, hy) = (hx * c + hy * s, hx * s + hy * c);
        }
        let (cx, cy) = (x + w * 0.5, y + h * 0.5);
        [cx - hx, cy - hy, cx + hx, cy + hy]
    }

    fn class(&self) -> Class {
        if self.radial == WAVE || (0.0..=1.0).contains(&self.radial) {
            Class::Plain
        } else if self.radial > 1.5 {
            Class::Scene(((self.radial - 2.0) / 10.0).max(0.0) as u32)
        } else {
            Class::Shapes
        }
    }
}

/// `span` of `quads` as runs drawn by one pipeline each, with which.
pub(crate) fn runs(quads: &[Quad], span: std::ops::Range<u32>) -> impl Iterator<Item = (Class, std::ops::Range<u32>)> {
    let mut at = span.start;
    std::iter::from_fn(move || {
        let class = quads.get(at as usize).filter(|_| at < span.end)?.class();
        let from = at;
        while at < span.end && quads[at as usize].class() == class {
            at += 1;
        }
        Some((class, from..at))
    })
}

/// Two lengths in pixels as the shaders' two half floats.
fn pack_px(x: f32, y: f32) -> u32 {
    u32::from(half(x)) | u32::from(half(y)) << 16
}

/// A float as a half float, near enough for pixels: to a pixel up to 2048 and under 65504 in size.
fn half(v: f32) -> u16 {
    let b = v.clamp(-65504.0, 65504.0).to_bits();
    let sign = (b >> 16 & 0x8000) as u16;
    let exp = (b >> 23 & 0xff) as i32 - 127 + 15;
    if exp <= 0 {
        return sign;
    }
    let mant = (b & 0x7f_ffff) + 0x1000;
    let (exp, mant) = if mant > 0x7f_ffff { (exp + 1, 0) } else { (exp, mant) };
    sign | (exp.min(30) as u16) << 10 | (mant >> 13) as u16
}

/// `area` (left, top, right, bottom) cut to `clip` (x, y, width, height), or none when nothing is left.
fn cut_to(area: [f32; 4], [x, y, w, h]: [f32; 4]) -> Option<[f32; 4]> {
    let c = [area[0].max(x), area[1].max(y), area[2].min(x + w), area[3].min(y + h)];
    (c[2] - c[0] >= 0.5 && c[3] - c[1] >= 0.5).then_some(c)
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
    /// The glyph's turn about its corner, as cosine and sine in signed sixteenths of one; the two shorter than
    /// one together, the glyph is blurred, the farther the shorter.
    pub turn: [i16; 2],
}

/// Upright.
const UPRIGHT: [i16; 2] = [i16::MAX, 0];

/// A picture from the picture texture: where on screen, where in the texture, corner radius, and a tint whose
/// alpha fades it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Pic {
    pub rect: [f32; 4],
    pub uv: [u16; 4],
    pub radius: f32,
    pub tint: u32,
    /// For a video: the second layer it is mixed with and how, as [`Vj::pack`] makes it; zeros draw it alone.
    /// For a picture: how far it is turned about its middle, in radians as the bits of an f32.
    pub vj: [u32; 2],
}

/// How two videos are laid together in one pass, and what is done to the picture, each 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vj {
    /// One of the `VJ_*` mixes.
    pub mode: u8,
    /// How far the second video is in, 0 the first alone, 1 the second.
    pub amount: f32,
    /// How far the colour drains toward the picture's own grey: a filter's sweep, never a cast.
    pub drain: f32,
    /// How much of a soft trail of the picture lies over it, as an echo rings: never brighter than the picture.
    pub ghost: f32,
    pub zoom: f32,
    pub shake: f32,
    /// A hit's lift of the picture's light, its blacks and whites kept where they are: no white wash.
    pub lift: f32,
    pub glitch: f32,
    /// Picks the shake's way and the glitch's rows, changed on each hit.
    pub seed: u8,
}

pub const VJ_ALONE: u8 = 1;
pub const VJ_FADE: u8 = 2;
pub const VJ_LUMA: u8 = 3;
pub const VJ_SCREEN: u8 = 5;
pub const VJ_WIPE: u8 = 7;
pub const VJ_RADIAL: u8 = 8;
pub const VJ_DIAGONAL: u8 = 9;
pub const VJ_BARS: u8 = 10;
pub const VJ_SPLIT: u8 = 11;
pub const VJ_PIP: u8 = 12;

impl Vj {
    /// One video with nothing done to it: drawn the plain way.
    pub fn plain(&self) -> bool {
        let fx = [self.drain, self.ghost, self.zoom, self.shake, self.lift, self.glitch];
        self.mode == VJ_ALONE && fx.iter().all(|&v| v <= 0.0)
    }

    /// Two words for the shader: mode, amount, drain, ghost; zoom, shake, lift, glitch with the seed in the top bits
    /// of the shake's byte left to the glitch's.
    pub fn pack(&self) -> [u32; 2] {
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        let first = u32::from(self.mode) | b(self.amount) << 8 | b(self.drain) << 16 | b(self.ghost) << 24;
        let glitch = (b(self.glitch) >> 2) | u32::from(self.seed & 3) << 6;
        [first, b(self.zoom) | b(self.shake) << 8 | b(self.lift) << 16 | glitch << 24]
    }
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

/// A frame of video as phones decode it: a brightness plane and a colour plane at half size with the two colour
/// differences side by side, each row `stride` bytes apart.
#[derive(Clone, Debug, Default)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub luma: Vec<u8>,
    pub luma_stride: u32,
    pub chroma: Vec<u8>,
    pub chroma_stride: u32,
    /// Its colours as the decoder describes them: SDR unless told otherwise.
    pub colours: crate::hdr::Described,
    /// Bytes a sample: 1, or 2 for 10-bit video held in 16-bit words (little-endian).
    pub sample: u8,
    /// With 2 bytes a sample: the 10 bits are the low ones (planar 10-bit), not the high ones (P010).
    pub low: bool,
    /// Not yet on the GPU.
    pub fresh: bool,
    /// The black bars the picture is zoomed past: top, foot, left and right as fractions of the picture.
    pub bars: [f32; 4],
    /// The picture left in the decoder's own buffer, read there by the GPU; the planes are then empty.
    pub hardware: Option<HardwareFrame>,
}

/// A decoded picture in an `AHardwareBuffer` (on Windows, a D3D11 texture's shared NT handle) of `size`, from
/// `origin` on. The buffer goes back to the decoder once the last clone of `hold` is dropped.
#[derive(Clone)]
pub struct HardwareFrame {
    pub buffer: std::ptr::NonNull<std::ffi::c_void>,
    /// Names the buffer for as long as it lives, so its import is kept: a handle's value may come back.
    pub key: u64,
    /// 10-bit samples in 16-bit words (P010) rather than 8-bit NV12, where the buffer does not tell.
    pub deep: bool,
    pub size: (u32, u32),
    pub origin: (u32, u32),
    pub hold: std::sync::Arc<dyn std::any::Any + Send + Sync>,
    /// The lines its black bars are looked for on, read by the GPU when asked.
    pub look: Option<crate::look::Look>,
}

#[allow(unsafe_code, reason = "a hardware buffer is reference counted and may be used from any thread")]
// SAFETY: the pointer is only read, and the buffer it names stays alive while `hold` does.
unsafe impl Send for HardwareFrame {}

/// Set by a renderer that reads [`HardwareFrame`]s: on phones whose GPU imports hardware buffers.
pub(crate) static TAKES_HARDWARE_FRAMES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether decoders may hand their pictures as [`HardwareFrame`]s rather than planes.
pub fn takes_hardware_frames() -> bool {
    TAKES_HARDWARE_FRAMES.load(std::sync::atomic::Ordering::Relaxed)
}

/// The LUID of the adapter the renderer draws on, which a decoder's D3D11 device must be made on.
#[cfg(target_os = "windows")]
pub(crate) static ADAPTER_LUID: std::sync::OnceLock<[u8; 8]> = std::sync::OnceLock::new();

/// The renderer's adapter LUID, once a renderer that imports D3D11 textures has started.
#[cfg(target_os = "windows")]
pub fn adapter_luid() -> Option<[u8; 8]> {
    ADAPTER_LUID.get().copied()
}

/// The file left while a picture is first drawn in place.
pub(crate) static IN_PLACE_MARK: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Keeps the in-place mark at `path`; true when the last run's mark was still there, so it ended while drawing.
pub fn mark_in_place_at(path: std::path::PathBuf) -> bool {
    let left = path.exists();
    if left {
        let _ = std::fs::remove_file(&path);
    }
    let _ = IN_PLACE_MARK.set(path);
    left
}

impl std::fmt::Debug for HardwareFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HardwareFrame").field("size", &self.size).field("origin", &self.origin).finish()
    }
}

#[derive(Debug)]
pub struct Painter {
    quads: Vec<Quad>,
    panes: Vec<Pane>,
    /// The panes that come between two layers: after which layer, and which panes.
    sheets: Vec<(usize, std::ops::Range<u32>, bool)>,
    glyphs: Vec<Glyph>,
    pics: Vec<Pic>,
    layers: Vec<(u32, u32, u32)>,
    scale: f32,
    /// What the screen is cleared to before anything is drawn.
    ground: u32,
    pub fonts: Fonts,
    pub pictures: crate::Pictures,
    /// The frames of the two videos that can be shown at once, copied to the GPU when fresh.
    pub videos: [Option<VideoFrame>; 2],
    /// The skin drawn with: colours swapped, darks made black, sizes scaled.
    pub inks: crate::Inks,
    pub(crate) waves: crate::wave::Tracks,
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
            ground: 0,
            fonts,
            pictures: crate::Pictures::default(),
            videos: [None, None],
            inks: crate::Inks::default(),
            waves: crate::wave::Tracks::default(),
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
        self.ground = 0;
        self.fonts.wiped = false;
    }

    /// Paints a frame with `draw`, again when the glyph atlas filled and was emptied partway: letters placed
    /// before that point at wiped space, and on a still screen they would stay wrong until something moved.
    /// Pixels a design point is drawn at this frame.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn frame(&mut self, scale: f32, mut draw: impl FnMut(&mut Self)) {
        self.begin(scale);
        draw(self);
        if self.fonts.wiped {
            self.begin(scale);
            self.fonts.grow = true;
            draw(self);
            self.fonts.grow = false;
        }
    }

    /// The colour under everything: the screen is cleared to it, which costs a phone's GPU nothing, where a
    /// box of it the size of the screen is a screen filled twice.
    pub fn floor(&mut self, fill: u32) {
        self.ground = self.inks.fill(fill);
    }

    /// Moves all that was painted this frame `dx`, `dy` pixels: the page laid inside the screen's safe area.
    pub fn shift(&mut self, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        for q in &mut self.quads {
            (q.rect[0], q.rect[1]) = (q.rect[0] + dx, q.rect[1] + dy);
        }
        for g in &mut self.glyphs {
            g.pos = [g.pos[0] + dx, g.pos[1] + dy];
        }
        for p in &mut self.pics {
            (p.rect[0], p.rect[1]) = (p.rect[0] + dx, p.rect[1] + dy);
        }
        for p in &mut self.panes {
            (p.rect[0], p.rect[1]) = (p.rect[0] + dx, p.rect[1] + dy);
            for d in p.drops.iter_mut().filter(|d| d[2] > 0.0) {
                (d[0], d[1]) = (d[0] + dx, d[1] + dy);
            }
        }
    }

    /// How far this frame's painting has got, for [`Self::fade_since`] to touch only what comes after.
    pub fn mark(&self) -> (usize, usize) {
        (self.quads.len(), self.glyphs.len())
    }

    /// Moves the shapes and words painted since `mark` by `(dx, dy)` and keeps a share `k` of their strength.
    pub fn fade_since(&mut self, mark: (usize, usize), (dx, dy): (f32, f32), k: f32) {
        if k >= 1.0 && dx == 0.0 && dy == 0.0 {
            return;
        }
        let k = k.clamp(0.0, 1.0);
        let dim = |c: u32| c & 0x00ff_ffff | (((c >> 24) as f32 * k) as u32) << 24;
        let from = mark.0.min(self.quads.len());
        for q in &mut self.quads[from..] {
            (q.rect[0], q.rect[1]) = (q.rect[0] + dx, q.rect[1] + dy);
            q.fill = dim(q.fill);
            // Light's, a triangle's and a turned line's words hold places, not colours.
            if q.radial > -6.5 && q.radial != WEDGE && q.radial != TURNED {
                (q.stroke, q.fill2) = (dim(q.stroke), dim(q.fill2));
            }
        }
        let from = mark.1.min(self.glyphs.len());
        for g in &mut self.glyphs[from..] {
            g.pos = [g.pos[0] + dx, g.pos[1] + dy];
            g.colour = dim(g.colour);
        }
    }

    pub fn ground(&self) -> u32 {
        self.ground
    }

    pub fn text(&mut self, x: f32, baseline: f32, style: Style, text: &str) -> f32 {
        self.text_in(x, baseline, f32::INFINITY, style, text)
    }

    pub fn text_in(&mut self, x: f32, baseline: f32, max: f32, style: Style, text: &str) -> f32 {
        self.text_soft(x, baseline, max, style, text, 0.0)
    }

    /// [`Self::text_in`] out of focus, blurred `soft` far: words that are not the ones to read now, and the
    /// light a bright word throws about itself.
    pub fn text_soft(&mut self, x: f32, baseline: f32, max: f32, style: Style, text: &str, soft: f32) -> f32 {
        let s = self.scale;
        let glyphs = &mut self.glyphs;
        let (colour, px) = (self.inks.ink(style.colour), style.px * self.inks.text);
        // The blur is told by the turn's length, as the shader reads it.
        let soft = (soft * s).clamp(0.0, 48.0);
        let turn = if soft > 0.05 { [(32767.0 / (1.0 + soft / 16.0)) as i16, 0] } else { UPRIGHT };
        let w = self.fonts.layout(text, x * s, baseline * s, px * s, style.weight, max * s, |r| {
            glyphs.push(Glyph { pos: [r.x, r.y], uv: r.uv, colour, turn });
        });
        w / s
    }

    /// [`Self::text`] seen through `room` from `x`, moved `shift` left: what runs past a side is left out, and what
    /// nears a side it runs past fades over `edge`, so a long line slides by rather than being cut.
    #[allow(clippy::too_many_arguments)]
    pub fn text_through(&mut self, x: f32, baseline: f32, room: f32, shift: f32, edge: f32, style: Style, text: &str) {
        let s = self.scale;
        let wide = self.text_width(style, text);
        let (lo, hi, edge) = (x * s, (x + room) * s, (edge * s).max(1.0));
        let (past_lo, past_hi) = (shift > 0.5, wide - shift > room + 0.5);
        let (glyphs, colour) = (&mut self.glyphs, self.inks.ink(style.colour));
        let px = style.px * self.inks.text * s;
        self.fonts.layout(text, (x - shift) * s, baseline * s, px, style.weight, f32::INFINITY, |r| {
            let mid = r.x + f32::from(r.uv[2]) * 0.5;
            let mut k: f32 = if mid < lo || mid > hi { 0.0 } else { 1.0 };
            if past_lo {
                k = k.min((mid - lo) / edge);
            }
            if past_hi {
                k = k.min((hi - mid) / edge);
            }
            let a = ((colour >> 24) as f32 * k.clamp(0.0, 1.0)) as u32;
            if a > 0 {
                glyphs.push(Glyph { pos: [r.x, r.y], uv: r.uv, colour: colour & 0x00ff_ffff | a << 24, turn: UPRIGHT });
            }
        });
    }

    /// Glyphs drawn into the atlas and times it was emptied since this was last asked.
    pub fn glyphs_made(&mut self) -> (u32, u32) {
        std::mem::take(&mut self.fonts.made)
    }

    pub fn text_width(&self, style: Style, text: &str) -> f32 {
        self.fonts.width(text, style.px * self.inks.text, style.weight)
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
        let bare = self.layers.last() == Some(&self.counts());
        self.pane(bare, [x, y, w, h], radius, tint, shade, there);
    }

    /// A pane of glass laid with the frosted ones last asked for, under what was drawn since: it shares their
    /// look at what is behind them, so a page's buttons cost one look between them. For glass that nothing drawn
    /// since lies behind; with no such panes to join it is a pane like any other.
    #[allow(clippy::too_many_arguments)]
    pub fn glass_with(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, tint: u32, shade: u32, there: f32) {
        self.pane(true, [x, y, w, h], radius, tint, shade, there);
    }

    /// A flat sheet of frost over everything drawn so far, with no curve or rim: for bars that run to the edges
    /// of what they cover, where a lit rim would read as a seam. `tint`'s alpha is how much of its colour it has.
    pub fn frost(&mut self, x: f32, y: f32, w: f32, h: f32, tint: u32) {
        self.glass(x, y, w, h, 0.0, tint, 0, 1.0);
        if let Some(p) = self.panes.last_mut() {
            (p.curve, p.bend) = (0.0, 0.0);
        }
    }

    fn pane(&mut self, join: bool, [x, y, w, h]: [f32; 4], radius: f32, tint: u32, shade: u32, there: f32) {
        let s = self.scale;
        let n = self.panes.len() as u32;
        let layers = self.layers.len();
        match self.sheets.last_mut() {
            Some((layer, panes, false)) if join && *layer == layers => panes.end = n + 1,
            _ => {
                self.layer();
                self.sheets.push((self.layers.len(), n..n + 1, false));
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

    /// Makes the glass last asked for clear, with no frost in it, and a share `k` of the way to a lens. What is
    /// behind it is seen sharp, so it is asked for by itself, after what it lies over.
    pub fn clear(&mut self, k: f32) {
        let k = k.clamp(0.0, 1.0);
        if let Some(p) = self.panes.last_mut() {
            p.curve += (p.radius - p.curve) * k;
            p.bend += (p.radius * 0.8 - p.bend) * k;
        }
        if let Some(s) = self.sheets.last_mut() {
            s.2 = true;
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

    /// A fingerprint of everything this frame would draw, so a frame like the last need not be drawn again.
    pub fn fingerprint(&self, clear: u32) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325 ^ u64::from(clear);
        mix(&mut h, bytemuck::cast_slice(&self.quads));
        mix(&mut h, bytemuck::cast_slice(&self.glyphs));
        mix(&mut h, bytemuck::cast_slice(&self.pics));
        mix(&mut h, bytemuck::cast_slice(&self.panes));
        mix(&mut h, bytemuck::cast_slice(&self.waves.places));
        mix(&mut h, bytemuck::cast_slice(&self.waves.print()));
        for (n, r, c) in &self.sheets {
            mix(&mut h, bytemuck::cast_slice(&[*n as u64, u64::from(r.start), u64::from(r.end), u64::from(*c)]));
        }
        for (a, b, c) in &self.layers {
            mix(&mut h, bytemuck::cast_slice(&[*a, *b, *c]));
        }
        h
    }

    /// Compares this frame's shapes with `last`, keeping these in it: where the first difference lies.
    pub(crate) fn first_change(&self, last: &mut Vec<u8>) -> Change {
        let now: &[u8] = bytemuck::cast_slice(&self.quads);
        let size = std::mem::size_of::<Quad>();
        let at = now.iter().zip(last.iter()).position(|(a, b)| a != b).map(|i| i / size);
        let told = match at {
            Some(i) => Change::Shape(i, self.quads.len(), self.quads[i]),
            None if now.len() != last.len() => Change::Count(now.len() / size, last.len() / size),
            None => Change::Other(self.glyphs.len(), self.pics.len()),
        };
        last.clear();
        last.extend_from_slice(now);
        told
    }

    /// Whether a video has brought a picture the GPU does not hold yet.
    pub(crate) fn video_waiting(&self) -> bool {
        self.videos.iter().flatten().any(|f| f.fresh)
    }

    /// Whether glyphs or pictures wait to be sent to the GPU.
    pub(crate) fn uploads_waiting(&self) -> bool {
        self.fonts.dirty.is_some() || self.pictures.stale()
    }

    pub fn panes(&self) -> &[Pane] {
        &self.panes
    }

    /// Whether any glass this frame is clear.
    pub(crate) fn any_clear(&self) -> bool {
        self.sheets.iter().any(|s| s.2)
    }

    /// The panes of glass laid after shape `quad` was drawn, which so lie over it.
    pub fn panes_over(&self, quad: usize) -> impl Iterator<Item = &Pane> {
        let span = self.layers.iter().filter(|l| l.0 as usize <= quad).count();
        self.sheets.iter().filter(move |s| s.0 > span).flat_map(|s| &self.panes[s.1.start as usize..s.1.end as usize])
    }

    /// The panes to draw before the span that follows `layers` layers.
    pub(crate) fn sheet(&self, layers: usize) -> Option<(std::ops::Range<u32>, bool)> {
        self.sheets.iter().find(|s| s.0 == layers).map(|s| (s.1.clone(), s.2))
    }

    /// Draws the part `cut` (left, top, width, height in its pixels) of the picture kept as `key`; false when
    /// there is none.
    pub fn picture_cut(
        &mut self,
        key: u64,
        cut: [u16; 4],
        (x, y, w, h): (f32, f32, f32, f32),
        turn: f32,
        tint: u32,
    ) -> bool {
        let Some(uv) = self.pictures.find(key) else { return false };
        let s = self.scale;
        let uv = [uv[0] + cut[0], uv[1] + cut[1], cut[2], cut[3]];
        let vj = [turn.to_bits(), 0];
        self.pics.push(Pic { rect: [x * s, y * s, w * s, h * s], uv, radius: 0.0, tint, vj });
        true
    }

    pub fn pics(&self) -> &[Pic] {
        &self.pics
    }

    /// Draws the picture kept as `key` over the rectangle, above the layer's shapes; false when there is none.
    #[allow(clippy::too_many_arguments)]
    pub fn picture(&mut self, key: u64, x: f32, y: f32, w: f32, h: f32, radius: f32, tint: u32) -> bool {
        let Some(uv) = self.pictures.find(key) else { return false };
        let s = self.scale;
        self.pics.push(Pic { rect: [x * s, y * s, w * s, h * s], uv, radius: radius * s, tint, vj: [0; 2] });
        true
    }

    /// Draws the frame of video `layer` over the rectangle, cut to fill it as a cover does, faded by `tint`'s
    /// alpha; false when that video has no frame yet. A negative `radius` feathers the edges that far instead.
    #[allow(clippy::too_many_arguments)]
    pub fn video(&mut self, layer: usize, x: f32, y: f32, w: f32, h: f32, radius: f32, tint: u32) -> bool {
        self.video_as(layer, [x, y, w, h], radius, tint, (false, false))
    }

    /// Draws the frame of video `layer` blown up to fill the rectangle as a soft ground, its texels spread wide
    /// and darkened toward the edges, for a sharp picture of the same frame to lie on; its corners `radius` round.
    pub fn video_ground(&mut self, layer: usize, [x, y, w, h]: [f32; 4], radius: f32, tint: u32) -> bool {
        self.video_as(layer, [x, y, w, h], radius.max(0.0), tint, (true, false))
    }

    /// Draws the frame of video `layer` cut to fill the rectangle as [`Self::video`] does, but softened to a haze
    /// for words to lie on, its bright parts held down most, its edges eased out `feather` far into what is beneath.
    pub fn video_soft(&mut self, layer: usize, [x, y, w, h]: [f32; 4], feather: f32, tint: u32) -> bool {
        self.video_as(layer, [x, y, w, h], -feather.max(0.0), tint, (true, true))
    }

    /// The size of the frame video `layer` shows, once it has one.
    pub fn video_size(&self, layer: usize) -> Option<(u32, u32)> {
        self.videos.get(layer).and_then(Option::as_ref).map(|f| (f.width, f.height))
    }

    /// Draws videos `layers` (first, then second) laid together as `vj` says in one pass, both cut to fill the
    /// rectangle; with one of them lacking a frame, the other is drawn alone with the look kept.
    pub fn video_vj(&mut self, layers: [usize; 2], [x, y, w, h]: [f32; 4], radius: f32, tint: u32, vj: Vj) -> bool {
        let has = |l: usize| self.videos.get(l).is_some_and(Option::is_some);
        let (first, vj) = match (has(layers[0]), has(layers[1])) {
            (true, true) => (layers[0], vj),
            (a, b) if a || b => (if a { layers[0] } else { layers[1] }, Vj { mode: VJ_ALONE, ..vj }),
            _ => return false,
        };
        if !self.video_as(first, [x, y, w, h], radius, tint, (false, false)) {
            return false;
        }
        if let Some(pic) = self.pics.last_mut() {
            let mut packed = vj.pack();
            // The second layer rides on the mode's top bit.
            packed[0] |= u32::from(layers[1] != first && layers[1] & 1 == 1) << 7;
            pic.vj = packed;
        }
        true
    }

    fn video_as(&mut self, layer: usize, [x, y, w, h]: [f32; 4], radius: f32, tint: u32, how: (bool, bool)) -> bool {
        let (soft, words) = how;
        let Some(f) = self.videos.get(layer).and_then(Option::as_ref) else { return false };
        let (fw, fh) = (f.width as f32, f.height as f32);
        if fw < 2.0 || fh < 2.0 || w <= 0.0 || h <= 0.0 {
            return false;
        }
        // The picture inside the bars the mask follows fills the box, zoomed in as they come and out as they
        // go: drawn see-through, they showed whatever lay beneath (the cover) where they were.
        let [top, foot, left, right] = f.bars.map(|b| b.clamp(0.0, 0.5));
        let (ix, iy) = (left * fw, top * fh);
        let (iw, ih) = ((fw - ix - right * fw).max(2.0), (fh - iy - foot * fh).max(2.0));
        let k = (w / iw).max(h / ih);
        let (cw, ch) = ((w / k).min(iw), (h / k).min(ih));
        let (cx, cy) = ((ix + (iw - cw) * 0.5) as u16, (iy + (ih - ch) * 0.5) as u16);
        let uv = [
            0x8000 | cx,
            (u16::from(soft) << 15) | ((layer as u16 & 1) << 14) | cy,
            (u16::from(words) << 15) | cw as u16,
            ch as u16,
        ];
        let s = self.scale;
        // How tall it is on the screen: a picture too small to see its bars in has none looked for.
        if let Some(l) = f.hardware.as_ref().and_then(|h| h.look.as_ref()) {
            l.to.drawn(h * s);
        }
        self.pics.push(Pic { rect: [x * s, y * s, w * s, h * s], uv, radius: radius * s, tint, vj: [0; 2] });
        true
    }

    pub fn glyphs(&self) -> &[Glyph] {
        &self.glyphs
    }

    /// Rows of the glyph atlas to upload; all of it for a `fresh` texture, as after the GPU is recreated.
    pub(crate) fn atlas_update(&mut self, fresh: bool) -> Option<(usize, &[u8])> {
        // A new texture starts blank, so only the rows glyphs were put in need sending.
        let (a, b) = if fresh {
            self.fonts.dirty.take();
            Some((0, self.fonts.rows_used()))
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
        let k = &self.inks;
        let radius =
            if radius > 0.0 && k.radius != 1.0 { (radius * k.radius).min(w.min(h).max(0.0) * 0.5) } else { radius };
        self.quads.push(Quad {
            rect: [x * s, y * s, w * s, h * s],
            radius: radius * s,
            border: border * k.line * s,
            fill: k.fill(fill),
            stroke: k.ink(stroke),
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
        let bottom = self.inks.fill(bottom);
        self.last().fill2 = bottom | u32::from(bottom == 0);
    }

    /// A box of `top` to `bottom` that comes in from nothing at its left to all there at its right, eased at
    /// both ends: one colour running into another with no line between.
    pub fn seam(&mut self, x: f32, y: f32, w: f32, h: f32, top: u32, bottom: u32) {
        self.gradient(x, y, w, h, 0.0, top, bottom, 0.0, 0);
        self.last().radial = -5.0;
    }

    /// A deck's moving waveform in `slot`: columns a design point wide, each four bars about the middle line for the
    /// entry under it, the half before the middle faded. Its entries go to the GPU once a track; a frame moves them.
    pub fn wave(&mut self, slot: usize, w: crate::Wave<'_>) {
        let s = self.scale;
        let [x, y, width, h] = w.area;
        let cols = width.floor();
        self.waves.hold(slot, w.detail);
        self.waves.places[slot] = crate::wave::Place::new(s, &w);
        let inks = w.inks.map(|c| self.inks.ink(c) & 0x00ff_ffff);
        let ink = |n: usize| inks[n];
        self.rect(x, y, cols, h, 0.0, ink(0) | 0xff00_0000);
        let q = self.last();
        q.stroke = ink(1) | 0xff00_0000;
        q.fill2 = ink(2) | 0xff00_0000;
        q.arc = slot as u32;
        q.radius = ink(3) as f32;
        q.radial = WAVE;
    }

    /// Radial gradient disc from `centre` colour to `edge` colour.
    pub fn disc(&mut self, cx: f32, cy: f32, r: f32, centre: u32, edge: u32) {
        self.rect(cx - r, cy - r, r * 2.0, r * 2.0, r, centre);
        let edge = self.inks.fill(edge);
        let q = self.last();
        q.fill2 = edge | u32::from(edge == 0);
        q.radial = 1.0;
    }

    /// Gives the shape just drawn a border `width` wide in `colour`.
    pub fn rim(&mut self, width: f32, colour: u32) {
        let s = self.scale;
        let (width, colour) = (width * self.inks.line, self.inks.ink(colour));
        let q = self.last();
        q.border = width * s;
        q.stroke = colour;
    }

    /// Soft blurred shape: shadows and neon glow.
    #[allow(clippy::too_many_arguments)]
    pub fn glow(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, blur: f32, colour: u32) {
        self.rect(x, y, w, h, radius, colour);
        self.last().soft = blur * self.scale;
    }

    /// Whether the music's pictures are among the shapes painted.
    pub fn has_scene(&self) -> bool {
        self.quads.iter().any(|q| matches!(q.class(), Class::Scene(_)))
    }

    /// Music drawn by the GPU as light over what lies behind: `look` is the picture and its finish, `levels` are
    /// bass, middle, top and beat, and `middle` is how far down the box the picture's middle lies.
    #[allow(clippy::too_many_arguments)]
    pub fn scene(
        &mut self,
        (x, y, w, h): (f32, f32, f32, f32),
        radius: f32,
        (look, post): (u32, u32),
        seed: f32,
        time: f32,
        levels: [f32; 4],
        colours: [u32; 3],
        middle: f32,
    ) {
        self.rect(x, y, w, h, radius, colours[0]);
        let q = self.last();
        q.stroke = colours[1] & 0x00ff_ffff | ((middle.clamp(0.02, 1.0) * 255.0) as u32) << 24;
        q.fill2 = colours[2] | 1;
        q.border = time;
        q.radial = 2.0 + (look % 20 * 10 + post % 10) as f32 + seed.clamp(0.0, 0.999);
        q.arc = u32::from_le_bytes(levels.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8));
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

    /// Straight line of width `w` between two points, its ends rounded: one box, turned about its middle by the
    /// shader, so a long slanting line costs only the pixels it covers.
    pub fn line(&mut self, (x0, y0): (f32, f32), (x1, y1): (f32, f32), w: f32, colour: u32) {
        let (dx, dy) = (x1 - x0, y1 - y0);
        let long = dx.hypot(dy);
        let (cx, cy) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        // Upright, it is a plain box as it is.
        if dx.abs() < 1e-3 {
            return self.rect(cx - w * 0.5, cy - long * 0.5 - w * 0.5, w, long + w, w * 0.5, colour);
        }
        self.rect(cx - long * 0.5 - w * 0.5, cy - w * 0.5, long + w, w, w * 0.5, colour);
        if dy.abs() >= 1e-3 {
            let q = self.last();
            let part = |v: f32| (v * 32767.0).round() as i16 as u16;
            q.stroke = u32::from(part(dx / long)) | u32::from(part(dy / long)) << 16;
            q.radial = TURNED;
        }
    }

    /// A film of clear glass from `top` to `bottom`, denser toward its edge, its rim lit by `rim` where it
    /// catches the light and all but gone elsewhere.
    #[allow(clippy::too_many_arguments)]
    pub fn film(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, top: u32, bottom: u32, rim: u32) {
        self.gradient(x, y, w, h, radius, top, bottom, 0.0, rim);
        self.last().radial = -2.0;
    }

    /// A soap bubble about (`cx`, `cy`), `rw` by `rh` from its middle, with a breath of `tint`: `depth` in 0..1
    /// is how near it is, `lean` in -1..1 which way the light is shifted, and `age` runs the colours in its film.
    #[allow(clippy::too_many_arguments)]
    pub fn bubble(&mut self, cx: f32, cy: f32, rw: f32, rh: f32, tint: u32, depth: f32, lean: (f32, f32), age: f32) {
        self.rect(cx - rw, cy - rh, rw * 2.0, rh * 2.0, 0.0, tint);
        let part = |v: f32| ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * 65535.0).round() as u32;
        let q = self.last();
        q.stroke = 0x00ff_ffff | ((depth.clamp(0.0, 1.0) * 255.0) as u32) << 24;
        (q.border, q.arc, q.radial) = (age, part(lean.0) | part(lean.1) << 16, -4.0);
    }

    /// A filled triangle, its corners rounded by `round`: one quad, whatever its size.
    pub fn tri(&mut self, c: [(f32, f32); 3], round: f32, colour: u32) {
        let mid = ((c[0].0 + c[1].0 + c[2].0) / 3.0, (c[0].1 + c[1].1 + c[2].1) / 3.0);
        // Pulled in toward the middle by the rounding, which the shader grows back out all round.
        let c = c.map(|(x, y)| {
            let (dx, dy) = (mid.0 - x, mid.1 - y);
            let l = dx.hypot(dy).max(1e-3);
            (x + dx / l * round * 1.6, y + dy / l * round * 1.6)
        });
        let (x0, x1) = (c[0].0.min(c[1].0).min(c[2].0) - round - 1.0, c[0].0.max(c[1].0).max(c[2].0) + round + 1.0);
        let (y0, y1) = (c[0].1.min(c[1].1).min(c[2].1) - round - 1.0, c[0].1.max(c[1].1).max(c[2].1) + round + 1.0);
        let (w, h) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
        let packed = c.map(|(x, y)| {
            let part = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u32;
            part((x - x0) / w) | part((y - y0) / h) << 16
        });
        self.rect(x0, y0, w, h, round, colour);
        let q = self.last();
        (q.stroke, q.fill2, q.arc, q.radial) = (packed[0], packed[1], packed[2], WEDGE);
    }

    /// A stretch of soft light from `a` to `b`, `w` from its axis at each end and lying at `t` of its beam's
    /// length, added to what lies behind and cut to `clip`: a beam drawn as a few costs only the pixels near it.
    pub fn beam(&mut self, a: (f32, f32), b: (f32, f32), w: (f32, f32), t: (f32, f32), colour: u32, clip: [f32; 4]) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let n = dx.hypot(dy).max(1e-3);
        let (nx, ny) = (-dy / n, dx / n);
        let (ox, oy) = ((w.0.max(w.1) + 1.0) * nx.abs(), (w.0.max(w.1) + 1.0) * ny.abs());
        let area = [a.0.min(b.0) - ox, a.1.min(b.1) - oy, a.0.max(b.0) + ox, a.1.max(b.1) + oy];
        let Some([x0, y0, x1, y1]) = cut_to(area, clip) else { return };
        let s = self.scale;
        let at = |(x, y): (f32, f32)| pack_px((x - x0) * s, (y - y0) * s);
        let code = |v: f32| (v.clamp(0.0, 1.0) * 1023.0).round() as u32;
        self.rect(x0, y0, x1 - x0, y1 - y0, 0.0, colour);
        let q = self.last();
        (q.stroke, q.fill2, q.arc, q.radial) = (at(a), at(b), pack_px(w.0 * s, w.1 * s), -7.0);
        q.border = (code(t.0) << 10 | code(t.1)) as f32;
    }

    /// A soft glow on the ellipse about `c` with axes `u` and `v`, its heart `heart` hard, added to what lies
    /// behind and cut to `clip`: a lens's bloom, or a pool of light on the floor in perspective.
    pub fn halo(&mut self, c: (f32, f32), u: (f32, f32), v: (f32, f32), heart: f32, colour: u32, clip: [f32; 4]) {
        let (hx, hy) = (u.0.abs() + v.0.abs() + 1.0, u.1.abs() + v.1.abs() + 1.0);
        let Some([x0, y0, x1, y1]) = cut_to([c.0 - hx, c.1 - hy, c.0 + hx, c.1 + hy], clip) else { return };
        let s = self.scale;
        self.rect(x0, y0, x1 - x0, y1 - y0, 0.0, colour);
        let q = self.last();
        (q.stroke, q.fill2, q.arc) =
            (pack_px(u.0 * s, u.1 * s), pack_px(v.0 * s, v.1 * s), pack_px((c.0 - x0) * s, (c.1 - y0) * s));
        (q.border, q.radial) = (heart.clamp(0.0, 1.0), -8.0);
    }

    /// Prepare's ground of a sun over a neon floor, `beats` its clock (wrapping at 64) and `levels` bass,
    /// middle, top and the beat's hit, in `sky`, `sun` and `lines`.
    pub fn vapor(&mut self, (x, y, w, h): (f32, f32, f32, f32), beats: f32, levels: [f32; 4], colours: [u32; 3]) {
        self.rect(x, y, w, h, 0.0, colours[0]);
        let q = self.last();
        (q.stroke, q.fill2, q.border, q.radial) = (colours[1], colours[2] | 1, beats.rem_euclid(64.0), -9.0);
        q.arc = u32::from_le_bytes(levels.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8));
    }

    /// Two notes beamed, drawn as one shape about (`cx`, `cy`), `u` from its middle to its edge.
    pub fn note(&mut self, cx: f32, cy: f32, u: f32, colour: u32) {
        self.rect(cx - u, cy - u, u * 2.0, u * 2.0, 0.0, colour);
        self.last().radial = -1.0;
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
    fn a_frame_like_the_last_has_its_fingerprint() {
        let frame = |p: &mut Painter, x: f32| {
            p.begin(1.0);
            p.rect(x, 10.0, 50.0, 20.0, 4.0, 0xff20_3040);
            p.fingerprint(0)
        };
        let mut p = Painter::new(Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let a = frame(&mut p, 10.0);
        assert_eq!(a, frame(&mut p, 10.0));
        assert_ne!(a, frame(&mut p, 11.0));
        frame(&mut p, 10.0);
        assert_ne!(a, p.fingerprint(1), "the ground colour counts");
    }

    #[test]
    fn letters_drawn_before_the_atlas_fills_keep_their_own_place() {
        let style = |px: f32| Style { px, weight: Weight::Regular, colour: 0xffff_ffff };
        let line = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
        // Many sizes, as lines in other scripts at every size of the app would ask for.
        let sizes = |from: f32, n: usize| (0..n).map(move |i| from + i as f32);
        let draw = |p: &mut Painter, from: f32, n: usize| {
            for px in sizes(from, n) {
                p.text(0.0, px, style(px), line);
            }
        };
        // Each glyph's place must hold ink, and no other glyph's: wiped space is blank, reused space is shared.
        let wrong = |p: &Painter| {
            let mut uv: Vec<[u16; 4]> = p.glyphs().iter().map(|g| g.uv).collect();
            uv.sort_unstable();
            uv.dedup();
            let ink = |u: &[u16; 4]| {
                let row = |y: usize| &p.fonts.pixels[y * ATLAS + usize::from(u[0])..][..usize::from(u[2])];
                (usize::from(u[1])..usize::from(u[1] + u[3])).any(|y| row(y).iter().any(|&a| a > 0))
            };
            let meet = |a: &[u16; 4], b: &[u16; 4]| {
                a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
            };
            uv.iter().enumerate().any(|(i, a)| !ink(a) || uv[i + 1..].iter().any(|b| meet(a, b)))
        };
        let fresh = || Painter::new(Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        // The first frame fills more than half the atlas; the next, as big, fills it partway through.
        let mut p = fresh();
        p.begin(1.0);
        let mut n = 0;
        while p.fonts.rows_used() < ATLAS * 6 / 10 {
            n += 1;
            p.text(0.0, 30.0 + n as f32, style(30.0 + n as f32), line);
        }
        p.begin(1.0);
        draw(&mut p, 30.25, n);
        assert!(p.fonts.wiped, "the second frame fills the atlas");
        assert!(wrong(&p), "a frame painted once points at wiped space");
        let mut p = fresh();
        p.frame(1.0, |p| draw(p, 31.0, n));
        p.frame(1.0, |p| draw(p, 30.25, n));
        assert!(!wrong(&p), "every glyph drawn has its own place in the atlas");
        assert_eq!(p.glyphs().len(), n * line.len());
        // One frame alone needs more letters than the whole atlas holds: it grows, and the last ones keep ink.
        let mut p = fresh();
        p.fonts.most = 8 * ATLAS;
        p.frame(1.0, |p| draw(p, 30.5, 2 * n));
        assert!(p.fonts.height > ATLAS, "the atlas grew");
        assert!(!wrong(&p), "a frame bigger than the atlas still has every glyph in place");
        assert_eq!(p.glyphs().len(), 2 * n * line.len());
    }

    #[cfg(feature = "wgpu")]
    #[test]
    fn the_shaders_are_sound() {
        use wgpu::naga::{front::wgsl, valid};
        let all = [
            ("quad", include_str!("quad.wgsl")),
            ("glyph", include_str!("glyph.wgsl")),
            ("glass", include_str!("glass.wgsl")),
            ("blur", include_str!("blur.wgsl")),
            ("pic", include_str!("pic.wgsl")),
            ("post", include_str!("post.wgsl")),
        ];
        for (name, text) in all {
            let module = wgsl::parse_str(text).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(text)));
            let mut check = valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::empty());
            check.validate(&module).unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(text)));
        }
    }

    /// Every look's own pipeline writes out as SPIR-V: Vulkan phones compile it so, and a slip there only panics
    /// on the pipelines' thread, leaving the pictures blank.
    #[cfg(all(feature = "wgpu", target_os = "linux"))]
    #[test]
    fn every_look_writes_out_for_vulkan() {
        use wgpu::naga::{back::pipeline_constants, back::spv, front::wgsl, valid};
        let module = wgsl::parse_str(include_str!("quad.wgsl")).unwrap();
        let mut check = valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::empty());
        let info = check.validate(&module).unwrap();
        for (look, high) in (0..20).chain([1000]).flat_map(|n| [(n, false), (n, true)]) {
            let constants = [("LOOK".to_string(), f64::from(look)), ("HDR".to_string(), f64::from(u8::from(high)))];
            let constants = constants.into_iter().collect();
            let (m, i) = pipeline_constants::process_overrides(&module, &info, None, &constants).unwrap();
            let stage = Some(spv::PipelineOptions {
                shader_stage: wgpu::naga::ShaderStage::Fragment,
                entry_point: "fs_scene".into(),
            });
            spv::write_vec(&m, &i, &spv::Options::default(), stage.as_ref()).unwrap();
        }
    }

    /// Each pass of the pictures' light writes out as SPIR-V too.
    #[cfg(all(feature = "wgpu", target_os = "linux"))]
    #[test]
    fn the_light_passes_write_out_for_vulkan() {
        use wgpu::naga::{back::spv, front::wgsl, valid};
        let module = wgsl::parse_str(include_str!("post.wgsl")).unwrap();
        let mut check = valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::empty());
        let info = check.validate(&module).unwrap();
        let stages = [("vs", wgpu::naga::ShaderStage::Vertex)].into_iter().chain(
            ["fs_bright", "fs_down", "fs_up", "fs_rays", "fs_finish"].map(|e| (e, wgpu::naga::ShaderStage::Fragment)),
        );
        for (entry_point, shader_stage) in stages {
            let stage = Some(spv::PipelineOptions { shader_stage, entry_point: entry_point.into() });
            spv::write_vec(&module, &info, &spv::Options::default(), stage.as_ref()).unwrap();
        }
    }

    #[test]
    fn a_video_is_cut_as_it_always_was_and_its_ground_is_marked_soft() {
        let mut p = Painter::new(Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        p.begin(1.0);
        p.videos[1] = Some(VideoFrame { width: 1280, height: 534, ..Default::default() });
        assert_eq!(p.video_size(1), Some((1280, 534)));
        assert!(p.video(1, 10.0, 20.0, 300.0, 300.0, 12.0, 0xffff_ffff));
        assert!(p.video_ground(1, [0.0, 0.0, 1080.0, 2316.0], 0.0, 0xff40_4040));
        assert!(!p.video(0, 0.0, 0.0, 10.0, 10.0, 0.0, 0xffff_ffff), "no frame, nothing drawn");
        assert!(!p.video_waiting(), "a frame the GPU holds asks for no drawing");
        p.videos[1].as_mut().unwrap().fresh = true;
        assert!(p.video_waiting(), "a new one does, though the page around it stands still");
        let pics = p.pics();
        // A square card takes the middle of a wide frame, as before the ground was added.
        assert_eq!(
            pics[0],
            Pic {
                rect: [10.0, 20.0, 300.0, 300.0],
                uv: [0x8000 | 373, 1 << 14, 534, 534],
                radius: 12.0,
                tint: 0xffff_ffff,
                vj: [0; 2],
            }
        );
        // Blown up to an upright phone's height, the ground is the frame's middle 249 texels.
        assert_eq!(pics[1].uv, [0x8000 | 515, 1 << 15 | 1 << 14, 249, 534]);
    }

    #[test]
    fn two_videos_are_laid_together_in_one_picture_and_one_alone_keeps_its_look() {
        let mut p = Painter::new(Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        p.videos[0] = Some(VideoFrame { width: 1280, height: 720, ..Default::default() });
        p.videos[1] = Some(VideoFrame { width: 640, height: 360, ..Default::default() });
        let look = Vj { mode: VJ_WIPE, amount: 0.5, lift: 1.0, ..Vj::default() };
        assert!(p.video_vj([0, 1], [0.0, 0.0, 300.0, 200.0], 0.0, 0xffff_ffff, look));
        assert_eq!(p.pics().len(), 1, "one pass, one picture");
        let vj = p.pics()[0].vj;
        assert_eq!(
            (vj[0] & 127, (vj[0] >> 7) & 1, (vj[0] >> 8) & 255, (vj[1] >> 16) & 255),
            (u32::from(VJ_WIPE), 1, 128, 255)
        );
        p.videos[1] = None;
        assert!(p.video_vj([0, 1], [0.0, 0.0, 300.0, 200.0], 0.0, 0xffff_ffff, look));
        assert_eq!(p.pics()[1].vj[0] & 127, u32::from(VJ_ALONE), "the second gone, the first alone");
        assert!(
            !Vj { mode: VJ_ALONE, zoom: 0.2, ..Vj::default() }.plain()
                && Vj { mode: VJ_ALONE, ..Vj::default() }.plain()
        );
    }

    #[test]
    fn a_video_softened_under_words_is_cut_as_the_sharp_one_and_feathered() {
        let mut p = Painter::new(Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        p.begin(2.0);
        p.videos[0] = Some(VideoFrame { width: 1280, height: 534, ..Default::default() });
        assert!(p.video_soft(0, [10.0, 20.0, 300.0, 300.0], 28.0, 0xff9a_9a9a));
        let pics = p.pics();
        assert_eq!(pics[0].uv, [0x8000 | 373, 1 << 15, 1 << 15 | 534, 534]);
        assert_eq!(pics[0].radius, -56.0, "the feather is a negative radius, in pixels");
    }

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
    fn glass_laid_with_the_last_shares_its_sheet() {
        let mut p = Painter::new(Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        p.begin(1.0);
        p.glass(0.0, 0.0, 10.0, 10.0, 2.0, 0, 0, 1.0);
        p.rect(0.0, 0.0, 4.0, 4.0, 0.0, 0);
        p.glass_with(20.0, 0.0, 10.0, 10.0, 2.0, 0, 0, 1.0);
        assert_eq!(p.sheet(1), Some((0..2, false)));
        // A clear pane is looked through by itself, and what comes after it starts anew.
        p.glass(0.0, 0.0, 10.0, 10.0, 2.0, 0, 0, 1.0);
        p.clear(1.0);
        p.glass_with(20.0, 0.0, 10.0, 10.0, 2.0, 0, 0, 1.0);
        assert_eq!(p.sheet(2), Some((2..3, true)));
        assert_eq!(p.sheet(3), Some((3..4, false)));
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
        assert_eq!(p.sheet(1), Some((0..2, false)));
        assert_eq!(p.sheet(2), Some((2..3, false)));
        assert_eq!(p.spans().count(), 3);
    }

    #[test]
    fn a_scrolling_wave_moves_its_place_not_its_shapes() {
        let mut p = Painter::new(Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let detail = vec![[200, 10, 20, 30]; 5000];
        let mut frame = |start: f64| {
            p.begin(2.0);
            let w = crate::Wave {
                detail: &detail,
                area: [0.0, 0.0, 800.0, 90.0],
                start,
                step: 0.5,
                inks: [0; 4],
                bands: true,
            };
            p.wave(1, w);
            (p.quads().to_vec(), p.waves.places, p.fingerprint(0))
        };
        let (a, at, fa) = frame(100.0);
        let (b, bt, fb) = frame(100.25);
        assert_eq!(bytemuck::cast_slice::<Quad, u8>(&a), bytemuck::cast_slice::<Quad, u8>(&b));
        assert_eq!(a.len(), 1);
        assert_ne!(at[1], bt[1]);
        assert_ne!(fa, fb, "a moved wave is a frame to draw");
    }

    #[test]
    fn quads_run_by_the_pipeline_that_draws_them() {
        let kinds = [0.0, 1.0, WAVE, -5.0, -4.0, 2.5, 84.95, 84.5, 0.0];
        let quads: Vec<Quad> = kinds.iter().map(|&radial| Quad { radial, ..Quad::default() }).collect();
        let all: Vec<_> = runs(&quads, 0..9).collect();
        let (plain, shapes) = (Class::Plain, Class::Shapes);
        assert_eq!(
            all,
            [(plain, 0..3), (shapes, 3..5), (Class::Scene(0), 5..6), (Class::Scene(8), 6..8), (plain, 8..9)]
        );
        assert_eq!(runs(&quads, 2..4).collect::<Vec<_>>(), [(plain, 2..3), (shapes, 3..4)]);
        assert_eq!(runs(&quads, 3..3).count(), 0);
    }

    #[test]
    fn a_slanting_line_is_one_turned_shape_that_fading_leaves_straight() {
        let mut p = Painter::new(Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        p.begin(2.0);
        p.line((10.0, 10.0), (40.0, 50.0), 2.0, rgb(0xffffff));
        p.tri([(0.0, 0.0), (9.0, 0.0), (0.0, 9.0)], 0.0, rgb(0xffffff));
        p.line((5.0, 5.0), (5.0, 25.0), 2.0, rgb(0xffffff));
        let was = p.quads().to_vec();
        assert_eq!(was.len(), 3);
        // Fifty points long and its round ends past both, at two pixels a point.
        assert_eq!(was[0].rect, [50.0 - 52.0, 60.0 - 2.0, 104.0, 4.0]);
        let [x0, y0, x1, y1] = was[0].bounds();
        assert!(x0 < 19.0 && y0 < 19.0 && x1 > 81.0 && y1 > 101.0 && x1 - x0 < 72.0, "{:?}", was[0].bounds());
        assert_eq!(was[2].rect, [8.0, 8.0, 4.0, 44.0]);
        p.fade_since((0, 0), (0.0, 0.0), 0.5);
        for (a, b) in was.iter().zip(p.quads()).take(2) {
            assert_eq!((a.stroke, a.fill2, a.arc), (b.stroke, b.fill2, b.arc), "its places hold");
            assert_eq!(b.fill >> 24, 0x7f);
        }
    }

    #[test]
    fn glyph_is_24_bytes() {
        assert_eq!(size_of::<Glyph>(), 24);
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
