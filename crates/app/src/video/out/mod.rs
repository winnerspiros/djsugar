//! Venue screens: TVs, projectors, LED walls and pixel matrices fed a picture of their own, laid from layers
//! (the music videos, clips, visualizers, words) through an effect chain that follows the beat and the song's parts.

pub mod comp;
pub mod display;
#[cfg(target_os = "android")]
mod display_droid;
#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "ios")))]
pub mod display_window;
#[cfg(target_os = "linux")]
mod display_x11;
pub mod follow;
pub mod fx;
pub mod jpeg;
pub mod led;
pub mod look;
pub mod qr;
pub mod record;
pub mod rig;
pub mod screen;
pub mod text;
pub mod viz;
pub mod warp;
pub mod web;

use crate::lights::{Music, Part};

/// A picture as RGBA bytes, row after row, kept and drawn into in place so no frame allocates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

impl Frame {
    #[cfg(test)]
    pub fn new(w: u32, h: u32) -> Self {
        Self { w, h, px: vec![0; (w * h * 4) as usize] }
    }

    /// Sized to `w` by `h`, reusing the bytes it holds when they suffice.
    pub fn fit(&mut self, w: u32, h: u32) {
        if (self.w, self.h) != (w, h) {
            (self.w, self.h) = (w, h);
            self.px.resize((w * h * 4) as usize, 0);
        }
    }

    pub fn clear(&mut self, rgb: [u8; 3]) {
        for p in self.px.as_chunks_mut::<4>().0.iter_mut() {
            p.copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }

    pub fn get(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y.min(self.h - 1) * self.w + x.min(self.w - 1)) * 4) as usize;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }

    pub fn set(&mut self, x: u32, y: u32, c: [u8; 4]) {
        if x < self.w && y < self.h {
            let i = ((y * self.w + x) * 4) as usize;
            self.px[i..i + 4].copy_from_slice(&c);
        }
    }

    /// The colour at `u`, `v` (0 to 1 across), blended from the four pixels round it.
    pub fn sample(&self, u: f32, v: f32) -> [u8; 4] {
        let (fx, fy) = ((u * self.w as f32 - 0.5).max(0.0), (v * self.h as f32 - 0.5).max(0.0));
        let (x, y) = (fx as u32, fy as u32);
        let (ax, ay) = (fx.fract(), fy.fract());
        let (a, b, c, d) = (self.get(x, y), self.get(x + 1, y), self.get(x, y + 1), self.get(x + 1, y + 1));
        std::array::from_fn(|k| {
            let top = f32::from(a[k]) * (1.0 - ax) + f32::from(b[k]) * ax;
            let foot = f32::from(c[k]) * (1.0 - ax) + f32::from(d[k]) * ax;
            (top * (1.0 - ay) + foot * ay) as u8
        })
    }
}

/// What the screens read of the music each frame: the lights' reading plus the words they may show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feel {
    pub music: Music,
    /// Seconds since the screens started, for motion that runs between songs.
    pub time: f32,
    /// Eight bands of the sound now, lows first, each 0 to 1.
    pub bands: [f32; 8],
    pub title: String,
    pub artist: String,
    /// The lyric line sung now, where the song has them.
    pub lyric: String,
    /// The lights are blacked out.
    pub dark: bool,
}

impl Feel {
    /// How far through the beat, 0 on it.
    pub fn phase(&self) -> f32 {
        self.music.beat.fract() as f32
    }

    /// A hit on each beat that falls away through it: 1 on the beat, 0 by its end.
    pub fn kick(&self) -> f32 {
        if self.music.playing { (1.0 - self.phase()).powi(3) } else { 0.0 }
    }

    /// How hard the part pushes, 0 a break to 1 a drop, with the song's own energy (1 to 10) in.
    pub fn push(&self) -> f32 {
        let part = match self.music.part {
            Part::Break => 0.2,
            Part::Groove => 0.5,
            Part::Build => 0.7,
            Part::Drop => 1.0,
        };
        let energy = if self.music.energy == 0 { 0.6 } else { f32::from(self.music.energy.min(10)) / 10.0 };
        (part * 0.7 + energy * 0.3).clamp(0.0, 1.0)
    }

    /// Bands from the lights' two readings when no finer spectrum is there.
    pub fn bands_from_music(m: &Music) -> [f32; 8] {
        let (low, mid) = (m.low.clamp(0.0, 1.0), m.vocal.clamp(0.0, 1.0));
        std::array::from_fn(|i| {
            let t = i as f32 / 7.0;
            (low * (1.0 - t) + mid * t * 0.8 + m.level * 0.2).clamp(0.0, 1.0)
        })
    }
}
