//! A console channel in one slot: gate, equalizer, compressor and a little drive.

use super::kit::{Glide, Over, bend};
use super::presets::Preset;
use super::{Block, Compressor, Effect, Eq, Gate, store};
use crate::dsp::db_to_gain;
use crate::param::{Desc, desc};

pub const STRIP_PARAMS: [Desc; 17] = [
    desc("Low cut", 10.0, 1000.0, 10.0),
    desc("Gate threshold", -80.0, 0.0, -80.0),
    desc("Low freq", 20.0, 1000.0, 100.0),
    desc("Low gain", -24.0, 24.0, 0.0),
    desc("Mid freq", 40.0, 16_000.0, 1000.0),
    desc("Mid gain", -24.0, 24.0, 0.0),
    desc("Mid Q", 0.1, 10.0, 1.0),
    desc("High freq", 1000.0, 20_000.0, 8000.0),
    desc("High gain", -24.0, 24.0, 0.0),
    desc("Threshold", -60.0, 0.0, -18.0),
    desc("Ratio", 1.0, 20.0, 3.0),
    desc("Attack", 0.05, 200.0, 10.0),
    desc("Release", 5.0, 2000.0, 120.0),
    desc("Makeup", 0.0, 24.0, 0.0),
    desc("Drive", 0.0, 24.0, 0.0),
    desc("Order", 0.0, 1.0, 0.0),
    desc("Output", -24.0, 12.0, 0.0),
];

/// Which of a [`Strip`]'s two middle parts comes first.
pub const STRIP_ORDERS: [&str; 2] = ["EQ, then comp", "Comp, then EQ"];

pub(super) const STRIP_PRESETS: &[Preset] = &[
    Preset {
        name: "Vocal",
        knobs: &[
            (0, 90.0),
            (1, -55.0),
            (2, 150.0),
            (3, -2.0),
            (4, 3000.0),
            (5, 2.0),
            (7, 10_000.0),
            (8, 3.0),
            (9, -22.0),
            (10, 3.5),
            (11, 8.0),
            (13, 4.0),
            (14, 2.0),
        ],
    },
    Preset {
        name: "Kick",
        knobs: &[
            (0, 30.0),
            (1, -40.0),
            (2, 60.0),
            (3, 4.0),
            (4, 350.0),
            (5, -5.0),
            (6, 1.4),
            (7, 4000.0),
            (8, 3.0),
            (9, -16.0),
            (10, 4.0),
            (11, 25.0),
            (12, 80.0),
            (13, 3.0),
        ],
    },
    Preset {
        name: "Snare",
        knobs: &[
            (0, 90.0),
            (1, -38.0),
            (2, 200.0),
            (3, 3.0),
            (4, 500.0),
            (5, -3.0),
            (7, 7000.0),
            (8, 4.0),
            (10, 4.0),
            (11, 12.0),
            (12, 100.0),
            (13, 3.0),
        ],
    },
    Preset {
        name: "Bass",
        knobs: &[
            (0, 30.0),
            (2, 80.0),
            (3, 2.0),
            (4, 800.0),
            (5, 2.0),
            (7, 5000.0),
            (8, -2.0),
            (9, -24.0),
            (10, 5.0),
            (11, 20.0),
            (12, 150.0),
            (13, 5.0),
            (14, 5.0),
        ],
    },
    Preset {
        name: "Guitar",
        knobs: &[(0, 80.0), (4, 300.0), (5, -2.0), (7, 9000.0), (8, 2.0), (9, -20.0), (10, 2.5), (13, 2.0)],
    },
    Preset {
        name: "Drum bus",
        knobs: &[
            (2, 70.0),
            (3, 1.5),
            (7, 10_000.0),
            (8, 2.0),
            (9, -14.0),
            (10, 2.0),
            (11, 30.0),
            (12, 100.0),
            (13, 2.0),
            (14, 3.0),
            (15, 1.0),
        ],
    },
];

/// Where each of the first knobs goes: the part it belongs to (gate, equalizer, compressor) and its place there.
const WIRES: [(usize, usize); 14] =
    [(1, 0), (0, 0), (1, 1), (1, 2), (1, 3), (1, 4), (1, 5), (1, 9), (1, 10), (2, 0), (2, 1), (2, 2), (2, 3), (2, 4)];

/// What a mixing desk has on every channel, in the order it has them: a gate to shut out what is between the hits, a
/// low cut and three bands of EQ, a compressor, and the desk's own drive. One slot instead of four, with its knobs on
/// one page; the equalizer and compressor can change places.
#[derive(Debug)]
pub struct Strip {
    p: [f32; 17],
    gate: Gate,
    eq: Eq,
    comp: Compressor,
    over: Over,
    drive: Glide,
    share: Glide,
    out: Glide,
    late: usize,
}

impl Strip {
    pub fn new(rate: f32) -> Self {
        let mut fx = Self {
            p: STRIP_PARAMS.map(|d| d.default),
            gate: Gate::new(rate),
            eq: Eq::new(rate),
            comp: Compressor::new(rate),
            over: Over::new(),
            drive: Glide::default(),
            share: Glide::default(),
            out: Glide::default(),
            late: 0,
        };
        for i in 0..WIRES.len() {
            fx.set(i, fx.p[i]);
        }
        fx.late = fx.gate.latency() + fx.eq.latency() + fx.comp.latency() + Over::LATENCY;
        fx
    }
}

impl Effect for Strip {
    fn set(&mut self, i: usize, v: f32) {
        if !store(&mut self.p, &STRIP_PARAMS, i, v) {
            return;
        }
        let Some(&(part, knob)) = WIRES.get(i) else { return };
        let part: &mut dyn Effect = match part {
            0 => &mut self.gate,
            1 => &mut self.eq,
            _ => &mut self.comp,
        };
        part.set(knob, self.p[i]);
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let transport = b.transport;
        let mut run = |fx: &mut dyn Effect| {
            fx.process(Block { left: &mut *b.left, right: &mut *b.right, key: None, transport });
        };
        run(&mut self.gate);
        if self.p[15] < 0.5 {
            run(&mut self.eq);
            run(&mut self.comp);
        } else {
            run(&mut self.comp);
            run(&mut self.eq);
        }
        let db = self.p[14];
        let gain = db_to_gain(db);
        // As a desk's channel does when pushed: half the drive is taken back off, and the first few dB fade it in.
        let (drive, share) = (self.drive.to(gain, n), self.share.to((db / 6.0).min(1.0), n));
        let (back, out) = (1.0 / gain.sqrt(), self.out.to(db_to_gain(self.p[16]), n));
        for (ch, x) in [b.left, b.right].into_iter().enumerate() {
            self.over.run(ch, x, |four| {
                if db > 0.0 || !share.is_silent() {
                    for (j, v) in four.iter_mut().enumerate() {
                        let i = j / 4;
                        *v += (bend(*v * drive.at(i)) * back - *v) * share.at(i);
                    }
                }
            });
            for (i, x) in x.iter_mut().enumerate() {
                *x *= out.at(i);
            }
        }
    }

    fn reset(&mut self) {
        self.gate.reset();
        self.eq.reset();
        self.comp.reset();
        self.over.clear();
    }

    fn latency(&self) -> usize {
        self.late
    }

    fn tail(&self) -> usize {
        self.gate.tail().max(self.comp.tail()) + self.late
    }

    fn reduction(&self) -> f32 {
        self.comp.reduction()
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// Hits and a hum between them, loud enough for every part to have work, with nothing above what the drive's
    /// oversampling lets through.
    fn drums() -> Vec<f32> {
        let (low, mid, high, hum) = (
            sine(180.0, 0.4, 48_000),
            sine(2500.0, 0.3, 48_000),
            sine(7000.0, 0.2, 48_000),
            sine(100.0, 0.004, 48_000),
        );
        (0..48_000).map(|i| (-((i % 12_000) as f32) / 900.0).exp() * (low[i] + mid[i] + high[i]) + hum[i]).collect()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_strip_is_its_parts_in_a_row_either_way_round() {
        let x = drums();
        let (gate, eq, comp) = (
            [(0, -30.0)],
            [(0, 60.0), (1, 120.0), (2, 5.0), (3, 2000.0), (4, -4.0), (5, 2.0), (9, 6000.0), (10, 6.0)],
            [(0, -24.0), (1, 6.0), (2, 3.0), (3, 60.0), (4, 5.0)],
        );
        let strip = [
            (0, 60.0),
            (1, -30.0),
            (2, 120.0),
            (3, 5.0),
            (4, 2000.0),
            (5, -4.0),
            (6, 2.0),
            (7, 6000.0),
            (8, 6.0),
            (9, -24.0),
            (10, 6.0),
            (11, 3.0),
            (12, 60.0),
            (13, 5.0),
        ];
        for order in [0.0, 1.0] {
            let mut whole = made(EffectKind::Strip, &[&strip[..], &[(15, order)]].concat());
            let out = through(whole.as_mut(), &x).0;
            let mut parts = [made(EffectKind::Eq, &eq), made(EffectKind::Compressor, &comp)];
            if order == 1.0 {
                parts.swap(0, 1);
            }
            let mut want = through(made(EffectKind::Gate, &gate).as_mut(), &x).0;
            for part in &mut parts {
                want = through(part.as_mut(), &want).0;
            }
            let late = whole.latency();
            let off = out[late..].iter().zip(&want).fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
            assert!(off < 3e-3 && peak(&want) > 0.3, "{order}: {off}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn untouched_it_only_levels_and_drive_adds_overtones_at_about_the_level() {
        let x = sine(1000.0, 0.1, 24_000);
        let plain = through(made(EffectKind::Strip, &[]).as_mut(), &x).0;
        assert!((level_at(&plain[12_000..], 1000.0) - 0.1).abs() < 0.001 && level_at(&plain[12_000..], 3000.0) < 1e-5);
        let hot = through(made(EffectKind::Strip, &[(14, 24.0)]).as_mut(), &x).0;
        let (first, third) = (level_at(&hot[12_000..], 1000.0), level_at(&hot[12_000..], 3000.0));
        assert!((0.1..0.3).contains(&first) && third > 0.01, "{first} {third}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_meter_shows_what_the_compressor_takes() {
        let mut fx = made(EffectKind::Strip, &[(9, -30.0), (10, 8.0)]);
        let _ = through(fx.as_mut(), &sine(1000.0, 0.5, 24_000));
        assert!(fx.reduction() < -10.0, "{}", fx.reduction());
    }
}
