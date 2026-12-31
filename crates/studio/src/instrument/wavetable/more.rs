//! The ready-made tables that came after the one made from a sample.

use std::f32::consts::{PI, TAU};

use super::{OWN, TABLES, Table, bump, sine, vowel};
use crate::dsp::Noise;

/// How each of [`TABLES`] past [`OWN`] is made.
pub(super) const MAKERS: [fn() -> Table; TABLES.len() - OWN - 1] = [
    // Choir: the vowels sung by many, their harmonics out of step and breathing at the top.
    || {
        Table::new(16, |_, t, s| {
            let mut dice = Noise::default();
            let f = vowel(1.0 - t);
            for (h, v) in s.iter_mut().enumerate().skip(1) {
                let hz = h as f32 * 165.0;
                let mouth = bump(hz, f[0], 130.0) + 0.7 * bump(hz, f[1], 160.0) + 0.4 * bump(hz, f[2], 260.0);
                let a = (mouth + 0.03 + 0.12 * bump(hz, 3300.0, 500.0)) / (h as f32).powf(0.7);
                let turn = PI * dice.white();
                *v = [a * turn.cos(), a * turn.sin()];
            }
        })
    },
    // Glass: thin partials high over a pure tone, the ringing set climbing.
    || {
        Table::partials(12, |t, n| {
            let shard = |at: f32, wide: f32| (-((n - at) / wide).powi(2)).exp();
            let up = t * 9.0;
            f32::from(n == 1.0)
                + 0.45 * shard(4.0 + up, 0.6)
                + 0.35 * shard(11.0 + up * 1.5, 0.8)
                + 0.2 * shard(23.0, 0.7)
        })
    },
    // Reese: two saws in one cycle, one sliding against the other.
    || {
        Table::new(16, |_, t, s| {
            for (h, v) in s.iter_mut().enumerate().skip(1) {
                let (n, turn) = (h as f32, PI * 0.94 * t * h as f32);
                *v = [(1.0 + turn.cos()) / (PI * n), turn.sin() / (PI * n)];
            }
        })
    },
    // Chip: a triangle of ever fewer steps.
    || {
        Table::drawn(8, |t, p| {
            let steps = 2.0 + ((1.0 - t) * 7.0).round();
            let tri = 1.0 - 4.0 * ((p + 0.25).fract() - 0.5).abs();
            (tri * steps).round() / steps
        })
    },
    // Hollow: odd harmonics alone, from a reed's few to a buzz.
    || {
        Table::partials(
            10,
            |t, n| if n % 2.0 == 1.0 { (-(n - 1.0) / (2.0 + 40.0 * t * t)).exp() / n.powf(0.4) } else { 0.0 },
        )
    },
    // Tines: a struck bar's sine with the ring of its overtone let in.
    || Table::drawn(10, |t, p| sine(p + 0.32 * t * sine(p)) + t * 0.35 * sine(7.0 * p + 0.2 * t * sine(2.0 * p))),
    // Robot: a buzz spoken through two moving mouths.
    || {
        Table::partials(16, |t, n| {
            let (low, high) = (3.0 + 7.0 * (PI * t).sin(), 9.0 + 16.0 * t);
            0.4 / n + (1.3 * bump(n, low, 0.9) + 0.9 * bump(n, high, 1.4)) * (-n / 60.0).exp()
        })
    },
    // Saw to square: the even harmonics taken away.
    || Table::partials(9, |t, n| if n % 2.0 == 0.0 { (1.0 - t) / n } else { (1.0 + t) / n }),
    // Octaves: the same tone handed up from octave to octave.
    || {
        Table::partials(13, |t, n| {
            let octave = n.log2();
            if octave.fract() == 0.0 { (-((octave - t * 5.0) / 0.9).powi(2)).exp() } else { 0.0 }
        })
    },
    // Phase: a cosine read ever faster at its start, as the first digital synths bent it.
    || {
        Table::drawn(16, |t, p| {
            let knee = 0.5 - 0.46 * t;
            let bent = if p < knee { 0.5 * p / knee } else { 0.5 + 0.5 * (p - knee) / (1.0 - knee) };
            -(TAU * bent).cos()
        })
    },
    // Thunder: a low growl under noise that is the same each time round.
    || {
        Table::new(12, |_, t, s| {
            let mut dice = Noise::default();
            for (h, v) in s.iter_mut().enumerate().skip(1) {
                let (n, turn) = (h as f32, PI * dice.white());
                let a =
                    (dice.white().abs() + 0.1) * (-n / (3.0 + 90.0 * t * t)).exp() + if h <= 2 { 0.8 / n } else { 0.0 };
                *v = [a * turn.cos(), a * turn.sin()];
            }
        })
    },
    // Comb filter: a saw against its own echo, the notches sweeping down through it.
    || {
        Table::partials(16, |t, n| {
            let late = 0.5 * 0.04f32.powf(t);
            (1.0 + 0.9 * (TAU * n * late).cos()).max(0.0) / n
        })
    },
];
