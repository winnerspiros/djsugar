//! The waves an operator can play, the one drawn by its partials, and the way back from the doubled rate the
//! operators run at.

use std::f32::consts::{PI, TAU};
use std::sync::OnceLock;

use crate::dsp::fast_sin;
use crate::instrument::wavetable::Table;

/// Partials of the drawn wave.
pub const PARTIALS: usize = 16;
/// The names of the waves: the first is worked out, those up to the drawn one read from a table.
pub const WAVES: [&str; 16] = [
    "Sine",
    "Triangle",
    "Saw",
    "Square",
    "Pulse",
    "Half sine",
    "Two humps",
    "Round",
    "Twice",
    "Octave",
    "Pipes",
    "Hollow",
    "Reed",
    "Glass",
    "Drawn",
    "Noise",
];
pub const DRAWN: usize = 14;
pub const NOISE: usize = 15;

/// The waves between the sine and the drawn one, a frame each.
pub fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        // Partials for the plain shapes, whose corners a drawn cycle would blur.
        let level = |wave: usize, n: usize| {
            let (h, odd) = (n as f32, n % 2 == 1);
            let of = |list: &[(usize, f32)]| list.iter().find(|x| x.0 == n).map_or(0.0, |x| x.1);
            match wave {
                1 if odd => (if n % 4 == 1 { 1.0 } else { -1.0 }) / (h * h),
                2 => 1.0 / h,
                3 if odd => 1.0 / h,
                4 => (PI * h * 0.14).sin() / h,
                10 => of(&[(1, 1.0), (2, 0.8), (3, 0.6), (4, 0.5), (6, 0.35), (8, 0.4)]),
                11 => of(&[(1, 1.0), (3, 0.75), (5, 0.5), (7, 0.3), (9, 0.12)]),
                // A reed's own hum about the eighth partial.
                12 => (1.0 / h + 0.35 * (-((h - 8.0) / 3.0).powi(2)).exp()) * (-h / 24.0).exp(),
                13 => of(&[(1, 1.0), (4, 0.45), (7, 0.2), (11, 0.3), (13, 0.12)]),
                _ => 0.0,
            }
        };
        let shape = |wave: usize, x: f32| {
            let (s, twice) = ((TAU * x).sin(), (2.0 * TAU * x).sin());
            let first = x < 0.5;
            match wave {
                5 => s.max(0.0),
                6 => s.abs(),
                7 => s * s.abs(),
                8 if first => twice,
                9 if first => twice.abs(),
                _ => 0.0,
            }
        };
        const FRAMES: usize = DRAWN - 1;
        const POINTS: usize = 2048;
        Table::new(FRAMES, |f, t, s| {
            let wave = 1 + (t * (FRAMES - 1) as f32).round() as usize;
            if (5..=9).contains(&wave) {
                let cycle: Vec<f32> = (0..POINTS).map(|i| shape(wave, i as f32 / POINTS as f32)).collect();
                // Its mean is left out: a push that never lets up would put a note out of tune.
                f.analyse(&cycle, s);
            } else {
                // The pulse stands about its middle, so its partials all start at their top.
                let part = usize::from(wave == 4);
                s.iter_mut().enumerate().skip(1).for_each(|(n, v)| v[part] = level(wave, n));
            }
        })
    })
}

/// How many partials each keeping of the drawn wave has.
const KEPT: [usize; 6] = [16, 11, 7, 4, 2, 1];
const LONG: usize = 1024;

/// The wave made of the user's own partials, kept with fewer and fewer of them for higher notes.
#[derive(Debug)]
pub struct Drawn {
    of: [f32; PARTIALS],
    data: Vec<f32>,
}

impl Default for Drawn {
    /// A sine.
    fn default() -> Self {
        let mut d = Self { of: [0.0; PARTIALS], data: vec![0.0; KEPT.len() * (LONG + 1)] };
        let mut one = [0.0; PARTIALS];
        one[0] = 1.0;
        d.draw(&one);
        d
    }
}

impl Drawn {
    /// Works the wave out again when its partials have changed; allocates nothing.
    pub fn draw(&mut self, partials: &[f32; PARTIALS]) {
        if self.of == *partials {
            return;
        }
        self.of = *partials;
        self.data.fill(0.0);
        for (n, level) in partials.iter().enumerate().filter(|x| *x.1 != 0.0) {
            let step = (n + 1) as f32 / LONG as f32;
            for (cycle, _) in self.data.chunks_mut(LONG + 1).zip(KEPT).filter(|x| x.1 > n) {
                cycle.iter_mut().enumerate().for_each(|(i, v)| *v += level * fast_sin(i as f32 * step));
            }
        }
        let whole = &self.data[..LONG];
        let rms = (whole.iter().map(|v| v * v).sum::<f32>() / LONG as f32).sqrt();
        let peak = whole.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        if peak > 0.0 {
            // As loud as the other waves, unless that would pass full scale.
            let g = (0.577 / rms).min(1.0 / peak);
            self.data.iter_mut().for_each(|v| *v *= g);
        }
    }

    /// The wave for a tone with room for `harmonics`.
    pub fn cycle(&self, harmonics: f32) -> &[f32] {
        let k = KEPT.iter().position(|&n| n as f32 <= harmonics).unwrap_or(KEPT.len() - 1);
        &self.data[k * (LONG + 1)..(k + 1) * (LONG + 1)]
    }
}

/// Halves the rate of one side: two chains of all-passes, a frame apart, that agree up to 20 kHz of 48 and cancel
/// from 28 on, 75 dB down. It holds the sound back by two frames.
#[derive(Clone, Copy, Debug, Default)]
pub struct Half {
    /// What went in and came out last at each link of the chains.
    into: [f32; 6],
    out: [f32; 6],
}

const LINKS: [f32; 6] = [0.066_717_64, 0.235_756_23, 0.442_080_92, 0.634_518_8, 0.795_174_2, 0.932_632_8];

impl Half {
    /// One frame for two.
    #[inline]
    pub fn one(&mut self, first: f32, second: f32) -> f32 {
        let mut x = [second, first];
        for (i, k) in LINKS.into_iter().enumerate() {
            let y = self.into[i] + k * (x[i % 2] - self.out[i]);
            (self.into[i], self.out[i]) = (x[i % 2], y);
            x[i % 2] = y;
        }
        0.5 * (x[0] + x[1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_wave_has_its_own_shape_about_the_middle() {
        let t = table();
        assert_eq!(t.frames(), DRAWN - 1);
        let mut seen: Vec<Vec<f32>> = Vec::new();
        for frame in 0..t.frames() {
            let c = t.cycle(frame, 0);
            let n = (c.len() - 1) as f32;
            let mean = c[1..].iter().sum::<f32>() / n;
            let rms = (c[1..].iter().map(|v| v * v).sum::<f32>() / n).sqrt();
            assert!(mean.abs() < 1e-4, "{}: {mean}", WAVES[frame + 1]);
            assert!((0.3..0.62).contains(&rms), "{}: {rms}", WAVES[frame + 1]);
            for (k, other) in seen.iter().enumerate() {
                let apart = c.iter().zip(other).map(|(a, b)| (a - b).powi(2)).sum::<f32>() / n;
                assert!(apart > 1e-3, "{} is {}", WAVES[frame + 1], WAVES[k + 1]);
            }
            seen.push(c.to_vec());
        }
        // The two halves of a full-wave hum are alike; a half sine's are not.
        let c = t.cycle(5, 0);
        assert!((c[100] - c[100 + (c.len() - 1) / 2]).abs() < 1e-2);
    }

    #[test]
    fn the_drawn_wave_is_the_sum_of_its_partials_with_fewer_for_high_notes() {
        let mut d = Drawn::default();
        assert!((d.cycle(16.0)[LONG / 4] - 0.816).abs() < 1e-3, "a sine as loud as the other waves");
        let mut p = [0.0; PARTIALS];
        (p[0], p[15]) = (1.0, 0.5);
        d.draw(&p);
        let (all, few) = (d.cycle(20.0), d.cycle(12.0));
        let wave = |i: usize| (TAU * i as f32 / LONG as f32).sin();
        let g = few[LONG / 4];
        assert!(few.iter().enumerate().all(|(i, v)| (v - g * wave(i)).abs() < 1e-4), "the sixteenth is left out");
        assert!((all[LONG / 64] - g * (wave(LONG / 64) + 0.5)).abs() < 1e-4);
        assert_eq!(all[0], all[LONG]);
        d.draw(&[0.0; PARTIALS]);
        assert!(d.cycle(16.0).iter().all(|v| *v == 0.0), "none drawn is silence");
    }

    #[test]
    fn halving_the_rate_keeps_what_is_heard_and_loses_what_would_fold() {
        let gain = |hz: f32| {
            let mut h = Half::default();
            let x = |i: usize| fast_sin((f64::from(hz) * i as f64 / 96_000.0).fract() as f32);
            let y: Vec<f32> = (0..4096).map(|i| h.one(x(2 * i), x(2 * i + 1))).skip(1024).collect();
            (2.0 * y.iter().map(|v| v * v).sum::<f32>() / y.len() as f32).sqrt()
        };
        for hz in [100.0, 1000.0, 10_000.0, 19_500.0] {
            assert!((gain(hz) - 1.0).abs() < 0.01, "{hz}: {}", gain(hz));
        }
        for hz in [28_500.0, 40_000.0, 47_000.0] {
            assert!(gain(hz) < 3e-4, "{hz}: {}", gain(hz));
        }
    }
}
