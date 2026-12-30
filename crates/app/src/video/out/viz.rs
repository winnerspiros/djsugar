//! Visualizers drawn from the sound and the song's map: each beat, part and drop shows, never a random wobble.
//! All draw into a kept frame pixel by pixel, so they cost nothing to set up and allocate nothing.

use super::fx::{hash, hue_rgb};
use super::{Feel, Frame};
use crate::lights::Part;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Bars of the bands from the floor, mirrored up and down.
    Spectrum,
    /// A ring that swells with the lows and spikes with the bands.
    Ring,
    /// Rings flying out of the middle, one born on each beat.
    Tunnel,
    /// Soft colour fields that flow, faster as the part pushes.
    Plasma,
    /// Stars rushing past, faster on a drop.
    Stars,
    /// A grid of cells lit on the beat in turn.
    Grid,
    /// Rolling lines whose height follows the bands.
    Waves,
    /// One flash of the part's colour on each beat, the room-filler for LED walls.
    Pulse,
}

impl Kind {
    pub const ALL: [Self; 8] =
        [Self::Spectrum, Self::Ring, Self::Tunnel, Self::Plasma, Self::Stars, Self::Grid, Self::Waves, Self::Pulse];

    pub fn name(self) -> &'static str {
        match self {
            Self::Spectrum => "Spectrum",
            Self::Ring => "Ring",
            Self::Tunnel => "Tunnel",
            Self::Plasma => "Plasma",
            Self::Stars => "Stars",
            Self::Grid => "Grid",
            Self::Waves => "Waves",
            Self::Pulse => "Pulse",
        }
    }

    pub fn of(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name))
    }
}

/// The colour a part leans to, turned slowly by the bar, and darker for a minor key.
pub fn colour(f: &Feel, shift: f32) -> [f32; 3] {
    let base = match f.music.part {
        Part::Break => 0.62,
        Part::Groove => 0.52,
        Part::Build => 0.08,
        Part::Drop => 0.85,
    };
    let bar = (f.music.beat / 16.0) as f32 * 0.03;
    let c = hue_rgb(base + bar + shift);
    let k = if f.music.minor == Some(true) { 0.85 } else { 1.0 };
    c.map(|v| v * k)
}

fn px(c: [f32; 3], k: f32) -> [u8; 4] {
    let v = |x: f32| (x * k * 255.0).clamp(0.0, 255.0) as u8;
    [v(c[0]), v(c[1]), v(c[2]), 255]
}

/// The band under `t`, 0 to 1 across the lows to highs.
fn band(f: &Feel, t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0) * 7.0;
    let (i, a) = (x as usize, x.fract());
    f.bands[i] * (1.0 - a) + f.bands[(i + 1).min(7)] * a
}

/// Draws `kind` over the whole of `img`.
pub fn draw(kind: Kind, img: &mut Frame, f: &Feel) {
    let (w, h) = (img.w, img.h);
    let (wf, hf) = (w as f32, h as f32);
    let aspect = wf / hf.max(1.0);
    let (kick, push) = (f.kick(), f.push());
    let beat = if f.music.playing { f.music.beat as f32 } else { f.time * 2.0 };
    let main = colour(f, 0.0);
    let other = colour(f, 0.33);
    for y in 0..h {
        let v = (y as f32 + 0.5) / hf;
        for x in 0..w {
            let u = (x as f32 + 0.5) / wf;
            let (cx, cy) = ((u - 0.5) * aspect, v - 0.5);
            let c = match kind {
                Kind::Spectrum => {
                    let cols = 32.0;
                    let col = (u * cols).floor();
                    let gap = (u * cols).fract() < 0.18;
                    let height = band(f, col / cols) * (0.35 + 0.15 * kick);
                    let d = (v - 0.5).abs();
                    if !gap && d < height {
                        let c = if d > height - 0.02 { other } else { main };
                        px(c, 0.4 + 0.6 * (1.0 - d / height.max(1e-3)))
                    } else {
                        [0, 0, 0, 255]
                    }
                }
                Kind::Ring => {
                    let r = cx.hypot(cy);
                    let a = cy.atan2(cx) / std::f32::consts::TAU + 0.5;
                    let spike = band(f, (a * 2.0 - 1.0).abs()) * 0.12;
                    let radius = 0.18 + f.music.low * 0.08 + kick * 0.03 + spike;
                    let d = (r - radius).abs();
                    let glow = (0.012 / (d + 0.004)).min(1.0);
                    px(if r < radius { other } else { main }, glow + if r < radius { kick * 0.15 } else { 0.0 })
                }
                Kind::Tunnel => {
                    let r = cx.hypot(cy).max(1e-3);
                    let depth = 0.25 / r + beat;
                    let ring = depth.fract();
                    let a = (cy.atan2(cx) / std::f32::consts::TAU + 0.5 + beat * 0.02) * 12.0;
                    let lit = (1.0 - (ring - 0.5).abs() * 6.0).max(0.0) * (0.5 + 0.5 * (a.fract() < 0.5) as u8 as f32);
                    let fade = (r * 2.5).min(1.0);
                    let hue = colour(f, depth.floor() * 0.05);
                    px(hue, lit * fade * (0.6 + 0.4 * push))
                }
                Kind::Plasma => {
                    let t = f.time * (0.3 + push * 1.2) + beat * 0.05;
                    let s = (cx * 6.0 + t).sin() + (cy * 7.0 - t * 1.3).sin() + ((cx + cy) * 5.0 + t * 0.7).sin();
                    let k = (s / 3.0 * 0.5 + 0.5).clamp(0.0, 1.0);
                    let c: [f32; 3] = std::array::from_fn(|i| main[i] * k + other[i] * (1.0 - k));
                    px(c, 0.45 + 0.35 * kick + 0.2 * f.music.level)
                }
                Kind::Stars => {
                    let cells = 18.0;
                    let speed = 0.2 + push * 0.8;
                    let mut lit: f32 = 0.0;
                    for layer in 0..3u32 {
                        let z = ((f.time * speed + layer as f32 / 3.0) % 1.0).max(0.02);
                        let (sx, sy) = (cx / z, cy / z);
                        let (gx, gy) = ((sx * cells).floor(), (sy * cells).floor());
                        let n = hash((gx as i32 as u32).wrapping_mul(73_856_093) ^ (gy as i32 as u32) ^ layer << 20);
                        if n > 0.93 {
                            let (fx, fy) = ((sx * cells).fract() - 0.5, (sy * cells).fract() - 0.5);
                            lit = lit.max((1.0 - fx.hypot(fy) * 3.0).max(0.0) * (1.0 - z));
                        }
                    }
                    px([1.0, 1.0, 1.0].map(|c: f32| c * 0.7 + main[0] * 0.3), lit + kick * 0.05)
                }
                Kind::Grid => {
                    let (gx, gy) = ((u * 8.0) as u32, (v * 4.5) as u32);
                    let cell = gx + gy * 8;
                    let on = cell % 4 == (beat as u32) % 4 || hash(cell ^ (beat as u32) << 8) > 1.0 - push * 0.4;
                    let (fx, fy) = ((u * 8.0).fract(), (v * 4.5).fract());
                    let edge = fx < 0.06 || fy < 0.06;
                    if edge {
                        [0, 0, 0, 255]
                    } else if on {
                        px(if cell % 2 == 0 { main } else { other }, 0.3 + 0.7 * kick)
                    } else {
                        px(main, 0.05)
                    }
                }
                Kind::Waves => {
                    let mut lit: f32 = 0.0;
                    for line in 0..5u32 {
                        let t = line as f32 / 4.0;
                        let amp = band(f, t) * 0.25 + 0.02;
                        let y0 = 0.5 + ((u * (3.0 + t * 4.0) + f.time * (0.5 + t)) * std::f32::consts::TAU).sin() * amp;
                        let d = (v - y0).abs();
                        lit = lit.max((0.006 / (d + 0.003)).min(1.0) * (0.4 + 0.6 * t));
                    }
                    px(main, lit)
                }
                Kind::Pulse => {
                    let r = cx.hypot(cy);
                    px(main, kick * (1.0 - r * 0.8).max(0.2) * (0.5 + 0.5 * push))
                }
            };
            img.set(x, y, c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(img: &Frame) -> u64 {
        img.px.as_chunks::<4>().0.iter().map(|p| u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2])).sum()
    }

    fn feel(beat: f64, level: f32) -> Feel {
        let mut f = Feel::default();
        f.music.playing = true;
        f.music.beat = beat;
        f.music.level = level;
        f.music.low = level;
        f.bands = [level; 8];
        f
    }

    #[test]
    fn every_visualizer_draws_something_on_a_loud_beat() {
        for k in Kind::ALL {
            let mut img = Frame::new(64, 36);
            draw(k, &mut img, &feel(8.0, 0.9));
            assert!(lit(&img) > 0, "{k:?} drew nothing");
            assert_eq!(Kind::of(k.name()), Some(k));
        }
    }

    #[test]
    fn the_spectrum_stands_taller_when_the_music_is_louder() {
        let (mut quiet, mut loud) = (Frame::new(64, 36), Frame::new(64, 36));
        draw(Kind::Spectrum, &mut quiet, &feel(8.5, 0.2));
        draw(Kind::Spectrum, &mut loud, &feel(8.5, 0.9));
        assert!(lit(&loud) > lit(&quiet) * 2);
    }

    #[test]
    fn the_pulse_flashes_on_the_beat_and_is_dark_before_the_next() {
        let (mut on, mut off) = (Frame::new(32, 18), Frame::new(32, 18));
        draw(Kind::Pulse, &mut on, &feel(4.0, 0.5));
        draw(Kind::Pulse, &mut off, &feel(4.95, 0.5));
        assert!(lit(&on) > lit(&off) * 10);
    }

    #[test]
    fn a_drop_and_a_break_have_different_colours() {
        let mut f = feel(0.0, 0.5);
        f.music.part = Part::Drop;
        let drop = colour(&f, 0.0);
        f.music.part = Part::Break;
        assert_ne!(drop, colour(&f, 0.0));
    }
}
