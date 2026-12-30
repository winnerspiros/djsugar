//! A screen's picture laid from layers, the bottom first: each layer's source drawn, run through its effects,
//! then blended over what is below at its opacity; the scene's own effects go over the whole.

use super::fx::{self, Effect};
use super::text::Letters;
use super::{Feel, Frame, viz};

/// Words a layer shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Words {
    /// The song playing, its artist under it.
    Song,
    /// The line being sung, where the song has lyrics.
    Lyric,
    /// Fixed words: the DJ's name, a venue's, a message.
    Own(String),
}

/// Where words sit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Top,
    Middle,
    Foot,
}

/// What a layer draws.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// The music videos as the player mixes them.
    Music,
    /// A clip from a file, looped; `beats` holds a loop to that many beats of the music, so it lands on the bar.
    Clip {
        path: String,
        beats: Option<f32>,
    },
    Visual(viz::Kind),
    Words {
        what: Words,
        place: Place,
        size: f32,
    },
    Colour([u8; 3]),
}

impl Source {
    pub fn name(&self) -> String {
        match self {
            Self::Music => "Music videos".into(),
            Self::Clip { path, .. } => {
                std::path::Path::new(path).file_stem().map_or_else(|| path.clone(), |s| s.to_string_lossy().into())
            }
            Self::Visual(k) => k.name().into(),
            Self::Words { what: Words::Song, .. } => "Song title".into(),
            Self::Words { what: Words::Lyric, .. } => "Lyrics".into(),
            Self::Words { what: Words::Own(t), .. } => t.clone(),
            Self::Colour(_) => "Colour".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    Normal,
    Add,
    Screen,
    Multiply,
    Difference,
    Lighten,
    /// Only what is brighter than black shows: for words and visualizers over video.
    Key,
}

impl Blend {
    pub const ALL: [Self; 7] =
        [Self::Normal, Self::Add, Self::Screen, Self::Multiply, Self::Difference, Self::Lighten, Self::Key];

    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Add => "Add",
            Self::Screen => "Screen",
            Self::Multiply => "Multiply",
            Self::Difference => "Difference",
            Self::Lighten => "Lighten",
            Self::Key => "Key",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name))
    }

    fn mix(self, under: u8, over: u8, a: f32) -> u8 {
        let (b, o) = (f32::from(under) / 255.0, f32::from(over) / 255.0);
        let v = match self {
            Self::Normal | Self::Key => o,
            Self::Add => (b + o).min(1.0),
            Self::Screen => 1.0 - (1.0 - b) * (1.0 - o),
            Self::Multiply => b * o,
            Self::Difference => (b - o).abs(),
            Self::Lighten => b.max(o),
        };
        ((b + (v - b) * a) * 255.0).round() as u8
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub source: Source,
    pub blend: Blend,
    pub opacity: f32,
    pub on: bool,
    pub fx: Vec<Effect>,
}

impl Layer {
    pub fn new(source: Source) -> Self {
        let blend = match source {
            Source::Words { .. } => Blend::Key,
            Source::Visual(_) => Blend::Screen,
            _ => Blend::Normal,
        };
        Self { source, blend, opacity: 1.0, on: true, fx: Vec::new() }
    }
}

/// A look a screen shows: layers and the effects over them all.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub name: String,
    pub layers: Vec<Layer>,
    pub fx: Vec<Effect>,
}

impl Scene {
    /// Only the music video, unchanged: a display's GPU draws it whole from the decoder.
    pub fn plain_music(&self) -> bool {
        let on: Vec<&Layer> = self.layers.iter().filter(|l| l.on).collect();
        let plain = |l: &Layer| l.source == Source::Music && l.fx.iter().all(|e| !e.on) && l.opacity >= 1.0;
        on.len() == 1 && plain(on[0]) && self.fx.iter().all(|e| !e.on)
    }
}

impl Default for Scene {
    fn default() -> Self {
        Self { name: "Music videos".into(), layers: vec![Layer::new(Source::Music)], fx: Vec::new() }
    }
}

/// The pictures from outside for this frame, one a layer (empty where it has none).
pub type Inputs<'a> = &'a [Option<&'a Frame>];

/// What a scene is drawn with, kept between frames so drawing allocates nothing once warm.
#[derive(Debug, Default)]
pub struct Comp {
    pub out: Frame,
    layer: Frame,
    copy: Frame,
    trails: Vec<Frame>,
    pub letters: Letters,
}

impl Comp {
    /// Draws `scene` at `w` by `h`; `inputs` holds each layer's outside picture, by layer.
    pub fn draw(&mut self, scene: &Scene, (w, h): (u32, u32), feel: &Feel, inputs: Inputs) -> &Frame {
        self.out.fit(w, h);
        self.out.clear([0; 3]);
        self.layer.fit(w, h);
        self.trails.resize_with(scene.layers.len() + 1, Frame::default);
        for (i, l) in scene.layers.iter().enumerate().filter(|(_, l)| l.on && l.opacity > 0.0) {
            let shown = self.source(&l.source, feel, inputs.get(i).copied().flatten());
            if !shown {
                continue;
            }
            let trail = &mut self.trails[i];
            fx::run(&l.fx, &mut self.layer, &mut self.copy, trail, feel);
            for (b, o) in self.out.px.as_chunks_mut::<4>().0.iter_mut().zip(self.layer.px.as_chunks::<4>().0.iter()) {
                let a = if l.blend == Blend::Key {
                    l.opacity * f32::from(o[0].max(o[1]).max(o[2])) / 255.0
                } else {
                    l.opacity
                };
                for k in 0..3 {
                    b[k] = l.blend.mix(b[k], o[k], a);
                }
            }
        }
        let last = self.trails.len() - 1;
        fx::run(&scene.fx, &mut self.out, &mut self.copy, &mut self.trails[last], feel);
        &self.out
    }

    /// Draws a layer's source into the layer frame; false when it has nothing to show.
    fn source(&mut self, s: &Source, feel: &Feel, input: Option<&Frame>) -> bool {
        let img = &mut self.layer;
        match s {
            Source::Music | Source::Clip { .. } => {
                let Some(pic) = input.filter(|p| p.w > 0 && p.h > 0) else { return false };
                cover(pic, img);
            }
            Source::Visual(k) => viz::draw(*k, img, feel),
            Source::Colour(c) => img.clear(*c),
            Source::Words { what, place, size } => {
                img.clear([0; 3]);
                let px = (img.h as f32 * size.clamp(0.03, 0.5)) as u16;
                let line = f32::from(px) * 1.25;
                let lines: [&str; 2] = match what {
                    Words::Song => [&feel.title, &feel.artist],
                    Words::Lyric => [&feel.lyric, ""],
                    Words::Own(t) => [t, ""],
                };
                let n = lines.iter().filter(|l| !l.is_empty()).count() as f32;
                if n == 0.0 {
                    return false;
                }
                let top = match place {
                    Place::Top => line,
                    Place::Middle => (img.h as f32 - line * n) * 0.5 + line * 0.8,
                    Place::Foot => img.h as f32 - line * (n - 0.2) - line * 0.3,
                };
                let room = img.w as f32 * 0.92;
                let cx = img.w as f32 * 0.5;
                for (k, t) in lines.iter().filter(|l| !l.is_empty()).enumerate() {
                    let (px, grey) = if k == 0 { (px, 255) } else { ((f32::from(px) * 0.7) as u16, 200) };
                    self.letters.centred(img, t, (cx, top + line * k as f32), px, room, [grey; 3]);
                }
            }
        }
        true
    }
}

/// Draws `pic` filling `out`, cut at the sides or top to keep its shape.
pub fn cover(pic: &Frame, out: &mut Frame) {
    let (pa, oa) = (pic.w as f32 / pic.h as f32, out.w as f32 / out.h as f32);
    let (sx, sy) = if pa > oa { (oa / pa, 1.0) } else { (1.0, pa / oa) };
    let (w, h) = (out.w as f32, out.h as f32);
    for y in 0..out.h {
        let v = 0.5 + ((y as f32 + 0.5) / h - 0.5) * sy;
        for x in 0..out.w {
            let u = 0.5 + ((x as f32 + 0.5) / w - 0.5) * sx;
            let c = pic.sample(u, v);
            out.set(x, y, c);
        }
    }
}

/// Converts a decoded picture (8-bit luma and interleaved chroma, NV12) to RGB into `out`, sized to fit
/// within `most` pixels wide, sampling rather than reading every pixel.
pub fn from_nv12(f: &sugar_ui::VideoFrame, most: u32, out: &mut Frame) -> bool {
    if f.luma.is_empty() || f.width == 0 || f.height == 0 || f.sample != 1 {
        return false;
    }
    let w = f.width.min(most);
    let h = (f.height * w / f.width).max(1);
    out.fit(w, h);
    let (ls, cs) = (f.luma_stride as usize, f.chroma_stride as usize);
    for y in 0..h {
        let sy = (y * f.height / h) as usize;
        for x in 0..w {
            let sx = (x * f.width / w) as usize;
            let l = f32::from(*f.luma.get(sy * ls + sx).unwrap_or(&0));
            let ci = (sy / 2) * cs + (sx / 2) * 2;
            let (cb, cr) = (f.chroma.get(ci).copied().unwrap_or(128), f.chroma.get(ci + 1).copied().unwrap_or(128));
            let (yy, u, v) = ((l - 16.0) * 1.164, f32::from(cb) - 128.0, f32::from(cr) - 128.0);
            let c = |v: f32| v.clamp(0.0, 255.0) as u8;
            out.set(x, y, [c(yy + 1.793 * v), c(yy - 0.213 * u - 0.533 * v), c(yy + 2.112 * u), 255]);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(c: [u8; 3]) -> Frame {
        let mut f = Frame::new(4, 4);
        f.clear(c);
        f
    }

    #[test]
    fn a_layer_at_half_opacity_lies_halfway_over_the_one_below() {
        let scene = Scene {
            name: "t".into(),
            layers: vec![
                Layer::new(Source::Colour([0, 0, 0])),
                Layer { opacity: 0.5, ..Layer::new(Source::Colour([200, 200, 200])) },
            ],
            fx: vec![],
        };
        let mut c = Comp::default();
        let out = c.draw(&scene, (4, 4), &Feel::default(), &[]);
        assert_eq!(out.get(1, 1)[0], 100);
    }

    #[test]
    fn a_music_layer_with_no_video_leaves_the_screen_black_not_stuck() {
        let mut c = Comp::default();
        let out = c.draw(&Scene::default(), (4, 4), &Feel::default(), &[None]);
        assert_eq!(out.get(0, 0)[..3], [0, 0, 0]);
    }

    #[test]
    fn the_music_video_fills_the_screen_when_given() {
        let red = solid([255, 0, 0]);
        let mut c = Comp::default();
        let out = c.draw(&Scene::default(), (8, 4), &Feel::default(), &[Some(&red)]);
        assert_eq!(out.get(7, 3)[..3], [255, 0, 0]);
    }

    #[test]
    fn keyed_words_show_the_video_round_the_letters() {
        let green = solid([0, 200, 0]);
        let scene = Scene {
            name: "t".into(),
            layers: vec![
                Layer::new(Source::Music),
                Layer::new(Source::Words { what: Words::Own("DJ".into()), place: Place::Middle, size: 0.4 }),
            ],
            fx: vec![],
        };
        let mut c = Comp::default();
        let out = c.draw(&scene, (64, 36), &Feel::default(), &[Some(&green)]);
        assert_eq!(out.get(0, 0)[..3], [0, 200, 0], "video in the corner");
        assert!(out.px.as_chunks::<4>().0.iter().any(|p| p[0] > 200), "white letters over it");
    }

    #[test]
    fn the_song_title_layer_is_empty_when_nothing_plays() {
        let scene = Scene {
            name: "t".into(),
            layers: vec![Layer::new(Source::Words { what: Words::Song, place: Place::Foot, size: 0.1 })],
            fx: vec![],
        };
        let mut c = Comp::default();
        let out = c.draw(&scene, (32, 18), &Feel::default(), &[]);
        assert!(out.px.as_chunks::<4>().0.iter().all(|p| p[0] == 0));
    }

    #[test]
    fn every_blend_of_black_over_a_colour_at_nought_keeps_the_colour() {
        for b in Blend::ALL {
            assert_eq!(b.mix(120, 0, 0.0), 120, "{b:?}");
            assert_eq!(Blend::of(b.name()), Some(b));
        }
    }

    #[test]
    fn grey_video_converts_to_grey() {
        let f = sugar_ui::VideoFrame {
            width: 4,
            height: 4,
            luma: vec![126; 16],
            luma_stride: 4,
            chroma: vec![128; 8],
            chroma_stride: 4,
            colours: Default::default(),
            sample: 1,
            low: false,
            fresh: true,
            bars: [0.0; 4],
            hardware: None,
        };
        let mut out = Frame::default();
        assert!(from_nv12(&f, 64, &mut out));
        let p = out.get(1, 1);
        assert!((i32::from(p[0]) - 128).abs() < 3 && p[0] == p[2], "{p:?}");
    }
}
