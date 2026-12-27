//! Colour mixing: a wanted colour onto the emitters a fixture really has (RGB, RGBW, RGBA,
//! RGBWA+UV, CMY flags) or, failing those, the wheel slot that looks closest.

use crate::fixture::Range;

/// Which emitters or filters a fixture mixes with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Emitters {
    pub rgb: bool,
    pub white: bool,
    pub amber: bool,
    pub uv: bool,
    pub cmy: bool,
}

/// Levels 0..=1 for each emitter or flag.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Mix {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
    pub white: f32,
    pub amber: f32,
    pub uv: f32,
    pub cyan: f32,
    pub magenta: f32,
    pub yellow: f32,
}

/// The amber emitter as red and green.
const AMBER: [f32; 2] = [1.0, 0.55];

/// Mixes `rgb`; `white` and `amber` set by hand replace the share worked out from the colour.
pub fn mix(e: Emitters, rgb: [f32; 3], white: Option<f32>, amber: Option<f32>, uv: f32) -> Mix {
    let [mut r, mut g, mut b] = rgb.map(|c| c.clamp(0.0, 1.0));
    let mut m = Mix { uv: if e.uv { uv } else { 0.0 }, ..Mix::default() };
    if e.cmy {
        (m.cyan, m.magenta, m.yellow) = (1.0 - r, 1.0 - g, 1.0 - b);
    }
    if !e.rgb {
        m.white = if e.white { white.unwrap_or((r + g + b) / 3.0) } else { 0.0 };
        return m;
    }
    if e.white {
        m.white = white.unwrap_or_else(|| {
            let w = r.min(g).min(b);
            (r, g, b) = (r - w, g - w, b - w);
            w
        });
    }
    if e.amber {
        m.amber = amber.unwrap_or_else(|| {
            let a = r.min(g / AMBER[1]);
            (r, g) = (r - a * AMBER[0], (g - a * AMBER[1]).max(0.0));
            a
        });
    }
    (m.red, m.green, m.blue) = (r, g, b);
    m
}

/// How far apart two colours look: brightness-weighted, so near-white slots don't win for every pastel.
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let w = [0.3, 0.59, 0.11];
    let luma = |c: [f32; 3]| (0..3).map(|i| c[i] * w[i]).sum::<f32>();
    let chroma = (0..3).map(|i| (a[i] - b[i]).powi(2) * (1.0 + w[i])).sum::<f32>();
    chroma + (luma(a) - luma(b)).powi(2)
}

/// The DMX value of the wheel slot closest to `rgb`, among ranges that name a colour.
pub fn wheel(ranges: &[Range], rgb: [f32; 3]) -> Option<u8> {
    ranges
        .iter()
        .filter_map(|r| Some((distance(r.color?, rgb), r)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, r)| r.from + (r.to - r.from) / 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{Function, named_color};

    const RGB: Emitters = Emitters { rgb: true, white: false, amber: false, uv: false, cmy: false };

    #[test]
    fn white_and_amber_take_their_share_from_the_colour() {
        let m = mix(Emitters { white: true, ..RGB }, [1.0, 0.6, 0.2], None, None, 0.0);
        assert!((m.white - 0.2).abs() < 1e-6 && (m.red - 0.8).abs() < 1e-6 && m.blue == 0.0);
        let m = mix(Emitters { amber: true, ..RGB }, [1.0, 0.55, 0.0], None, None, 0.0);
        assert!((m.amber - 1.0).abs() < 1e-6 && m.red.abs() < 1e-6 && m.green.abs() < 1e-6);
        let m = mix(Emitters { white: true, amber: true, uv: true, ..RGB }, [1.0, 1.0, 1.0], Some(0.5), Some(0.0), 0.7);
        assert_eq!((m.white, m.amber, m.uv, m.red), (0.5, 0.0, 0.7, 1.0));
        let m = mix(RGB, [0.3, 0.2, 0.1], None, None, 1.0);
        assert_eq!((m.red, m.uv), (0.3, 0.0));
    }

    #[test]
    fn cmy_subtracts_and_white_only_fixtures_follow_brightness() {
        let m = mix(Emitters { cmy: true, ..Emitters::default() }, [1.0, 0.0, 0.5], None, None, 0.0);
        assert_eq!((m.cyan, m.magenta, m.yellow), (0.0, 1.0, 0.5));
        let m = mix(Emitters { white: true, ..Emitters::default() }, [1.0, 0.5, 0.0], None, None, 0.0);
        assert_eq!(m.white, 0.5);
    }

    #[test]
    fn the_wheel_slot_nearest_the_colour_is_chosen() {
        let slot = |from, name: &str| Range {
            from,
            to: from + 9,
            function: Function::ColorWheel,
            label: name.into(),
            color: named_color(name),
        };
        let ranges = vec![slot(0, "white"), slot(10, "red"), slot(20, "amber"), slot(30, "blue")];
        assert_eq!(wheel(&ranges, [0.9, 0.1, 0.1]), Some(14));
        assert_eq!(wheel(&ranges, [1.0, 0.5, 0.1]), Some(24));
        assert_eq!(wheel(&ranges, [0.95, 0.95, 1.0]), Some(4));
        assert_eq!(wheel(&ranges, [0.1, 0.2, 0.8]), Some(34));
        assert_eq!(wheel(&[], [1.0; 3]), None);
    }
}
