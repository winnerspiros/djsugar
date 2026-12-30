//! The video effects a layer's picture runs through, each with up to four settings, and the automation that moves
//! a setting with the beat, a hit or the song's part.

use super::{Feel, Frame};
use crate::lights::Part;

/// One effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Brightness,
    Contrast,
    Saturation,
    Hue,
    Invert,
    Tint,
    Posterize,
    Pixelate,
    Mirror,
    Kaleido,
    Zoom,
    Rotate,
    RgbSplit,
    Trail,
    Strobe,
    Vignette,
    Edges,
    Scanlines,
}

impl Kind {
    pub const ALL: [Self; 18] = [
        Self::Brightness,
        Self::Contrast,
        Self::Saturation,
        Self::Hue,
        Self::Invert,
        Self::Tint,
        Self::Posterize,
        Self::Pixelate,
        Self::Mirror,
        Self::Kaleido,
        Self::Zoom,
        Self::Rotate,
        Self::RgbSplit,
        Self::Trail,
        Self::Strobe,
        Self::Vignette,
        Self::Edges,
        Self::Scanlines,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Brightness => "Brightness",
            Self::Contrast => "Contrast",
            Self::Saturation => "Colour",
            Self::Hue => "Hue",
            Self::Invert => "Invert",
            Self::Tint => "Tint",
            Self::Posterize => "Posterize",
            Self::Pixelate => "Pixelate",
            Self::Mirror => "Mirror",
            Self::Kaleido => "Kaleido",
            Self::Zoom => "Zoom",
            Self::Rotate => "Rotate",
            Self::RgbSplit => "RGB split",
            Self::Trail => "Trail",
            Self::Strobe => "Strobe",
            Self::Vignette => "Vignette",
            Self::Edges => "Edges",
            Self::Scanlines => "Scanlines",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name))
    }

    /// The names of its settings and where each starts, every one 0 to 1.
    pub fn params(self) -> &'static [(&'static str, f32)] {
        match self {
            Self::Brightness => &[("Amount", 0.5)],
            Self::Contrast => &[("Amount", 0.5)],
            Self::Saturation => &[("Amount", 0.5)],
            Self::Hue => &[("Turn", 0.0)],
            Self::Invert | Self::Edges => &[("Mix", 1.0)],
            Self::Tint => &[("Hue", 0.6), ("Mix", 0.5)],
            Self::Posterize => &[("Steps", 0.3)],
            Self::Pixelate => &[("Size", 0.2)],
            Self::Mirror => &[("Way", 0.0)],
            Self::Kaleido => &[("Sides", 0.3), ("Turn", 0.0)],
            Self::Zoom => &[("Amount", 0.0)],
            Self::Rotate => &[("Turn", 0.0)],
            Self::RgbSplit => &[("Spread", 0.2)],
            Self::Trail => &[("Hold", 0.6)],
            Self::Strobe => &[("Rate", 0.5), ("Mix", 1.0)],
            Self::Vignette => &[("Amount", 0.5)],
            Self::Scanlines => &[("Amount", 0.4), ("Lines", 0.5)],
        }
    }

    /// Moves pixels about, so it reads from a copy of the picture.
    fn moves(self) -> bool {
        matches!(self, Self::Pixelate | Self::Mirror | Self::Kaleido | Self::Zoom | Self::Rotate | Self::RgbSplit)
            || self == Self::Edges
    }
}

/// How an automated setting moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Sine,
    Saw,
    Square,
    /// Jumps up on each beat and falls away.
    Hit,
    /// Follows the loudness.
    Level,
    /// Follows the lows.
    Lows,
    /// Low in a break, high on a drop.
    Part,
    /// A new random value each period.
    Random,
}

impl Shape {
    pub const ALL: [Self; 8] =
        [Self::Sine, Self::Saw, Self::Square, Self::Hit, Self::Level, Self::Lows, Self::Part, Self::Random];

    pub fn name(self) -> &'static str {
        match self {
            Self::Sine => "Sine",
            Self::Saw => "Saw",
            Self::Square => "Square",
            Self::Hit => "Beat hit",
            Self::Level => "Loudness",
            Self::Lows => "Lows",
            Self::Part => "Song part",
            Self::Random => "Random",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name))
    }
}

/// A setting moved by the music: by `depth` round its own value, once every `beats`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Auto {
    pub param: usize,
    pub shape: Shape,
    pub beats: f32,
    pub depth: f32,
    /// Only in this part of the song, when set.
    pub only: Option<Part>,
}

impl Auto {
    /// The offset it adds now, -depth to depth for the swinging shapes, 0 to depth for the rest.
    pub fn value(&self, f: &Feel) -> f32 {
        if self.only.is_some_and(|p| p != f.music.part) {
            return 0.0;
        }
        let beats = self.beats.max(1.0 / 16.0);
        let t = if f.music.playing { (f.music.beat / f64::from(beats)).fract() as f32 } else { f.time * 0.25 % 1.0 };
        let v = match self.shape {
            Shape::Sine => (t * std::f32::consts::TAU).sin(),
            Shape::Saw => t * 2.0 - 1.0,
            Shape::Square => {
                if t < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            Shape::Hit => (1.0 - t).powi(3),
            Shape::Level => f.music.level,
            Shape::Lows => f.music.low,
            Shape::Part => f.push(),
            Shape::Random => {
                let n = (f.music.beat / f64::from(beats)).floor() as u32;
                hash(n) * 2.0 - 1.0
            }
        };
        v * self.depth
    }
}

/// A number 0 to 1 from `n`, the same each time.
pub fn hash(n: u32) -> f32 {
    let mut x = n.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 65535.0
}

/// An effect as placed in a chain.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub kind: Kind,
    pub on: bool,
    pub params: [f32; 4],
    pub autos: Vec<Auto>,
}

impl Effect {
    pub fn new(kind: Kind) -> Self {
        let mut params = [0.0; 4];
        for (p, (_, v)) in params.iter_mut().zip(kind.params()) {
            *p = *v;
        }
        Self { kind, on: true, params, autos: Vec::new() }
    }

    /// The settings now, automation added and kept 0 to 1.
    pub fn now(&self, f: &Feel) -> [f32; 4] {
        let mut p = self.params;
        for a in &self.autos {
            if let Some(v) = p.get_mut(a.param) {
                *v += a.value(f);
            }
        }
        p.map(|v| v.clamp(0.0, 1.0))
    }
}

/// Runs `chain` over `img` in place; `copy` is the scratch the moving effects read from and `trail` holds what
/// the trail leaves.
pub fn run(chain: &[Effect], img: &mut Frame, copy: &mut Frame, trail: &mut Frame, f: &Feel) {
    for e in chain.iter().filter(|e| e.on) {
        let p = e.now(f);
        if e.kind.moves() {
            copy.fit(img.w, img.h);
            copy.px.copy_from_slice(&img.px);
        }
        apply(e.kind, p, img, copy, trail, f);
    }
}

fn luma(c: &[u8]) -> f32 {
    (0.2126 * f32::from(c[0]) + 0.7152 * f32::from(c[1]) + 0.0722 * f32::from(c[2])) / 255.0
}

fn put(c: &mut [u8], rgb: [f32; 3]) {
    for k in 0..3 {
        c[k] = (rgb[k] * 255.0).clamp(0.0, 255.0) as u8;
    }
}

fn get(c: &[u8]) -> [f32; 3] {
    [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0]
}

/// A hue 0 to 1 at full colour.
pub fn hue_rgb(h: f32) -> [f32; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    match h as u32 {
        0 => [1.0, x, 0.0],
        1 => [x, 1.0, 0.0],
        2 => [0.0, 1.0, x],
        3 => [0.0, x, 1.0],
        4 => [x, 0.0, 1.0],
        _ => [1.0, 0.0, x],
    }
}

/// Turns the colour round the grey axis by `turn` of a circle.
fn rotate_hue(c: [f32; 3], turn: f32) -> [f32; 3] {
    let a = turn * std::f32::consts::TAU;
    let (s, k) = (a.sin(), a.cos());
    let t = (1.0 - k) / 3.0;
    let r = 3f32.sqrt().recip() * s;
    let m = [[k + t, t - r, t + r], [t + r, k + t, t - r], [t - r, t + r, k + t]];
    std::array::from_fn(|i| m[i][0] * c[0] + m[i][1] * c[1] + m[i][2] * c[2])
}

fn apply(kind: Kind, p: [f32; 4], img: &mut Frame, src: &Frame, trail: &mut Frame, f: &Feel) {
    let (w, h) = (img.w, img.h);
    let per_pixel = |img: &mut Frame, op: &dyn Fn([f32; 3]) -> [f32; 3]| {
        for c in img.px.as_chunks_mut::<4>().0.iter_mut() {
            let v = op(get(c));
            put(c, v);
        }
    };
    let remap = |img: &mut Frame, at: &dyn Fn(f32, f32) -> (f32, f32)| {
        for y in 0..h {
            for x in 0..w {
                let (u, v) = at((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                img.set(x, y, src.sample(u.clamp(0.0, 1.0), v.clamp(0.0, 1.0)));
            }
        }
    };
    match kind {
        Kind::Brightness => {
            let g = p[0] * 2.0;
            per_pixel(img, &|c| c.map(|v| v * g));
        }
        Kind::Contrast => {
            let g = p[0] * 2.0;
            per_pixel(img, &|c| c.map(|v| (v - 0.5) * g + 0.5));
        }
        Kind::Saturation => {
            let g = p[0] * 2.0;
            per_pixel(img, &|c| {
                let l = luma(&[(c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8]);
                c.map(|v| l + (v - l) * g)
            });
        }
        Kind::Hue => per_pixel(img, &|c| rotate_hue(c, p[0])),
        Kind::Invert => per_pixel(img, &|c| c.map(|v| v + (1.0 - 2.0 * v) * p[0])),
        Kind::Tint => {
            let t = hue_rgb(p[0]);
            per_pixel(img, &|c| {
                let l = (c[0] * 0.2126 + c[1] * 0.7152 + c[2] * 0.0722).min(1.0);
                std::array::from_fn(|k| c[k] * (1.0 - p[1]) + l * t[k] * p[1])
            });
        }
        Kind::Posterize => {
            let steps = 2.0 + (p[0] * 14.0).round();
            per_pixel(img, &|c| c.map(|v| (v * (steps - 1.0)).round() / (steps - 1.0)));
        }
        Kind::Pixelate => {
            let cells = (w as f32 * (1.0 - p[0] * 0.95)).max(2.0);
            let rows = cells * h as f32 / w as f32;
            remap(img, &|u, v| (((u * cells).floor() + 0.5) / cells, ((v * rows).floor() + 0.5) / rows));
        }
        Kind::Mirror => {
            let way = (p[0] * 3.0).round() as u32;
            remap(img, &|u, v| match way {
                0 => (0.5 - (u - 0.5).abs(), v),
                1 => (u, 0.5 - (v - 0.5).abs()),
                2 => (0.5 - (u - 0.5).abs(), 0.5 - (v - 0.5).abs()),
                _ => (1.0 - u, v),
            });
        }
        Kind::Kaleido => {
            let sides = 2.0 + (p[0] * 10.0).round();
            let seg = std::f32::consts::TAU / sides;
            let turn = p[1] * std::f32::consts::TAU;
            let aspect = w as f32 / h as f32;
            remap(img, &|u, v| {
                let (x, y) = ((u - 0.5) * aspect, v - 0.5);
                let r = x.hypot(y);
                let mut a = (y.atan2(x) + turn).rem_euclid(seg);
                if a > seg * 0.5 {
                    a = seg - a;
                }
                (0.5 + r * a.cos() / aspect, 0.5 + r * a.sin())
            });
        }
        Kind::Zoom => {
            let k = 1.0 / (1.0 + p[0] * 2.0);
            remap(img, &|u, v| (0.5 + (u - 0.5) * k, 0.5 + (v - 0.5) * k));
        }
        Kind::Rotate => {
            let a = p[0] * std::f32::consts::TAU;
            let (s, c) = a.sin_cos();
            let aspect = w as f32 / h as f32;
            remap(img, &|u, v| {
                let (x, y) = ((u - 0.5) * aspect, v - 0.5);
                (0.5 + (x * c - y * s) / aspect, 0.5 + x * s + y * c)
            });
        }
        Kind::RgbSplit => {
            let d = p[0] * 0.05 * (0.4 + f.kick());
            for y in 0..h {
                for x in 0..w {
                    let (u, v) = ((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                    let r = src.sample((u - d).clamp(0.0, 1.0), v)[0];
                    let g = src.sample(u, v);
                    let b = src.sample((u + d).clamp(0.0, 1.0), v)[2];
                    img.set(x, y, [r, g[1], b, 255]);
                }
            }
        }
        Kind::Trail => {
            trail.fit(w, h);
            let hold = p[0] * 0.95;
            for (c, t) in img.px.as_chunks_mut::<4>().0.iter_mut().zip(trail.px.as_chunks_mut::<4>().0.iter_mut()) {
                for k in 0..3 {
                    let kept = f32::from(t[k]) * hold;
                    let v = f32::from(c[k]).max(kept);
                    c[k] = v as u8;
                    t[k] = c[k];
                }
            }
        }
        Kind::Strobe => {
            let per_beat = [0.25, 0.5, 1.0, 2.0, 4.0][(p[0] * 4.0).round() as usize];
            let on = if f.music.playing {
                (f.music.beat * f64::from(per_beat)).fract() < 0.5
            } else {
                (f.time * per_beat * 2.0).fract() < 0.5
            };
            if !on {
                per_pixel(img, &|c| c.map(|v| v * (1.0 - p[1])));
            }
        }
        Kind::Vignette => {
            let aspect = w as f32 / h as f32;
            for y in 0..h {
                for x in 0..w {
                    let (u, v) = (((x as f32 + 0.5) / w as f32 - 0.5) * aspect, (y as f32 + 0.5) / h as f32 - 0.5);
                    let k = (1.0 - (u * u + v * v) * p[0] * 2.5).clamp(0.0, 1.0);
                    let i = ((y * w + x) * 4) as usize;
                    for c in &mut img.px[i..i + 3] {
                        *c = (f32::from(*c) * k) as u8;
                    }
                }
            }
        }
        Kind::Edges => {
            for y in 0..h {
                for x in 0..w {
                    let l = |dx: i32, dy: i32| {
                        let px = (x as i32 + dx).clamp(0, w as i32 - 1) as u32;
                        let py = (y as i32 + dy).clamp(0, h as i32 - 1) as u32;
                        luma(&src.get(px, py))
                    };
                    let gx = l(1, 0) - l(-1, 0);
                    let gy = l(0, 1) - l(0, -1);
                    let e = (gx.hypot(gy) * 2.0).min(1.0);
                    let s = src.get(x, y);
                    let c = get(&s).map(|v| v * (1.0 - p[0]) + e * p[0]);
                    let i = ((y * w + x) * 4) as usize;
                    put(&mut img.px[i..i + 4], c);
                }
            }
        }
        Kind::Scanlines => {
            let gap = 2 + (p[1] * 6.0) as u32;
            for y in (0..h).filter(|y| y % gap == 0) {
                let row = &mut img.px[(y * w * 4) as usize..((y + 1) * w * 4) as usize];
                for c in row.as_chunks_mut::<4>().0.iter_mut() {
                    for v in &mut c[..3] {
                        *v = (f32::from(*v) * (1.0 - p[0])) as u8;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grey(v: u8) -> Frame {
        let mut f = Frame::new(8, 8);
        f.clear([v, v, v]);
        f
    }

    fn feel_on(beat: f64) -> Feel {
        let mut f = Feel::default();
        f.music.playing = true;
        f.music.beat = beat;
        f
    }

    #[test]
    fn every_effect_starts_at_settings_that_leave_room_to_move() {
        for k in Kind::ALL {
            let e = Effect::new(k);
            assert_eq!(e.params.len(), 4);
            assert!(!k.params().is_empty(), "{k:?} has a setting");
            assert_eq!(Kind::of(k.name()), Some(k));
        }
    }

    #[test]
    fn brightness_at_half_leaves_the_picture_as_it_was() {
        let mut img = grey(100);
        run(&[Effect::new(Kind::Brightness)], &mut img, &mut Frame::default(), &mut Frame::default(), &Feel::default());
        assert_eq!(img.get(3, 3)[0], 100);
    }

    #[test]
    fn invert_turns_black_white() {
        let mut img = grey(0);
        run(&[Effect::new(Kind::Invert)], &mut img, &mut Frame::default(), &mut Frame::default(), &Feel::default());
        assert_eq!(img.get(0, 0)[..3], [255, 255, 255]);
    }

    #[test]
    fn a_beat_hit_is_full_on_the_beat_and_gone_by_its_end() {
        let a = Auto { param: 0, shape: Shape::Hit, beats: 1.0, depth: 0.5, only: None };
        assert!((a.value(&feel_on(4.0)) - 0.5).abs() < 1e-4);
        assert!(a.value(&feel_on(4.99)) < 0.01);
    }

    #[test]
    fn automation_kept_to_a_part_does_nothing_in_another() {
        let a = Auto { param: 0, shape: Shape::Square, beats: 1.0, depth: 1.0, only: Some(Part::Drop) };
        let mut f = feel_on(0.1);
        assert_eq!(a.value(&f), 0.0);
        f.music.part = Part::Drop;
        assert_eq!(a.value(&f), 1.0);
    }

    #[test]
    fn automated_settings_stay_between_nought_and_one() {
        let mut e = Effect::new(Kind::Zoom);
        e.autos.push(Auto { param: 0, shape: Shape::Saw, beats: 2.0, depth: 5.0, only: None });
        for b in 0..16 {
            let p = e.now(&feel_on(f64::from(b) * 0.25));
            assert!((0.0..=1.0).contains(&p[0]));
        }
    }

    #[test]
    fn strobe_darkens_the_back_half_of_each_beat() {
        let mut e = Effect::new(Kind::Strobe);
        e.params[0] = 0.5;
        let mut img = grey(200);
        run(&[e.clone()], &mut img, &mut Frame::default(), &mut Frame::default(), &feel_on(1.2));
        assert_eq!(img.get(0, 0)[0], 200, "lit in the front half");
        run(&[e], &mut img, &mut Frame::default(), &mut Frame::default(), &feel_on(1.7));
        assert_eq!(img.get(0, 0)[0], 0, "dark in the back half");
    }

    #[test]
    fn a_trail_keeps_a_fading_echo_of_what_was_lit() {
        let (mut copy, mut trail) = (Frame::default(), Frame::default());
        let mut lit = grey(200);
        run(&[Effect::new(Kind::Trail)], &mut lit, &mut copy, &mut trail, &Feel::default());
        let mut dark = grey(0);
        run(&[Effect::new(Kind::Trail)], &mut dark, &mut copy, &mut trail, &Feel::default());
        let v = dark.get(0, 0)[0];
        assert!(v > 50 && v < 200, "echo at {v}");
    }

    #[test]
    fn a_mirror_folds_the_left_half_over_the_right() {
        let mut img = Frame::new(8, 2);
        for x in 0..4 {
            img.set(x, 0, [255, 0, 0, 255]);
            img.set(x, 1, [255, 0, 0, 255]);
        }
        run(&[Effect::new(Kind::Mirror)], &mut img, &mut Frame::default(), &mut Frame::default(), &Feel::default());
        assert!(img.get(7, 0)[0] > 200, "right edge shows the left");
    }

    #[test]
    fn hue_turned_a_whole_circle_is_back_where_it_began() {
        let c = rotate_hue([0.8, 0.2, 0.1], 1.0);
        assert!((c[0] - 0.8).abs() < 1e-3 && (c[1] - 0.2).abs() < 1e-3);
    }
}
