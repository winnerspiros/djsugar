//! Voices that sing along in key: a third above, a fifth below, each on the right note of the scale.

use super::kit::{Glide, Late, Ramp};
use super::pitch::{IN_SCALE, nearest};
use super::presets::Preset;
use super::{Block, Effect, MOST, Tune, store};
use crate::param::{Desc, desc};

pub const HARMONY_PARAMS: [Desc; 9] = [
    desc("Key", 0.0, 11.0, 0.0),
    desc("Scale", 0.0, 9.0, 1.0),
    desc("Voice 1 sings", 0.0, 10.0, 6.0),
    desc("Voice 1", 0.0, 1.0, 0.6),
    desc("Voice 2 sings", 0.0, 10.0, 8.0),
    desc("Voice 2", 0.0, 1.0, 0.0),
    desc("Spread", 0.0, 1.0, 0.6),
    desc("Speed", 0.0, 400.0, 40.0),
    desc("Lead", 0.0, 1.0, 1.0),
];

/// What a voice of a [`Harmony`] sings against the lead.
pub const INTERVALS: [&str; 11] = [
    "An octave below",
    "A sixth below",
    "A fifth below",
    "A fourth below",
    "A third below",
    "The same note",
    "A third above",
    "A fourth above",
    "A fifth above",
    "A sixth above",
    "An octave above",
];

/// About how many semitones each of [`INTERVALS`] is. The note of the scale nearest to that far from the lead's is
/// sung, so a third is major or minor as the key has it; the fractions break ties the way the key does.
const REACHES: [f32; 11] = [-12.0, -8.6, -6.9, -5.1, -3.6, 0.0, 3.6, 5.1, 6.9, 8.6, 12.0];

pub(super) const HARMONY_PRESETS: &[Preset] = &[
    Preset { name: "A third above", knobs: &[] },
    Preset { name: "Thirds either side", knobs: &[(4, 4.0), (5, 0.5), (6, 1.0)] },
    Preset { name: "Third and fifth", knobs: &[(5, 0.5), (6, 0.8)] },
    Preset { name: "An octave under", knobs: &[(2, 0.0), (6, 0.0)] },
    Preset { name: "Choir", knobs: &[(3, 0.7), (4, 1.0), (5, 0.6), (6, 1.0), (7, 80.0)] },
    Preset { name: "Doubled in tune", knobs: &[(2, 5.0), (3, 0.5), (6, 0.0), (7, 0.0)] },
];

/// Tune's knobs, by place.
const KEY: usize = 0;
const SCALE: usize = 1;
const SPEED: usize = 2;
const SEMITONES: usize = 4;

/// One voice singing along.
#[derive(Debug)]
struct Singer {
    tune: Tune,
    /// The note of the scale the lead was last heard on, and how far from it this voice sings, in semitones.
    held: f32,
    moves: f32,
    /// Left and right.
    gains: [Glide; 2],
    /// At nothing, played out and cleared.
    rests: bool,
}

/// Up to two voices beside the lead, each a chosen interval away and always on a note of the key: where a fixed
/// shift would sing a wrong major third, these sing the minor one the scale has there. The voices are the lead
/// itself, moved period by period, so they keep its character and its words. Set Key and Scale to the song's.
#[derive(Debug)]
pub struct Harmony {
    p: [f32; 9],
    singers: [Singer; 2],
    lead: Late,
    level: Glide,
    late: usize,
}

impl Harmony {
    pub fn new(rate: f32) -> Self {
        let singers = [0, 1].map(|_| Singer {
            tune: Tune::new(rate),
            held: 0.0,
            moves: 0.0,
            gains: [Glide::default(); 2],
            rests: true,
        });
        let late = singers[0].tune.latency();
        Self { p: HARMONY_PARAMS.map(|d| d.default), singers, lead: Late::new(late), level: Glide::default(), late }
    }
}

impl Effect for Harmony {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &HARMONY_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [key, scale, .., spread, speed, lead] = self.p;
        let n = b.left.len();
        let (root, notes) = (key.round() as i32, IN_SCALE[scale.round() as usize]);
        let mut sung = [[0.0; MOST]; 2];
        for (v, singer) in self.singers.iter_mut().enumerate() {
            let (interval, level) = (self.p[2 + 2 * v].round() as usize, self.p[3 + 2 * v]);
            // The first voice to the left, the second to the right.
            let side = spread * if v == 0 { -1.0 } else { 1.0 };
            let [left, right] = &mut singer.gains;
            let gains: [Ramp; 2] =
                [left.to(level * (1.0 - side).min(1.0), n), right.to(level * (1.0 + side).min(1.0), n)];
            if gains.iter().all(Ramp::is_silent) {
                if !singer.rests {
                    singer.tune.reset();
                    singer.rests = true;
                }
                continue;
            }
            singer.rests = false;
            // The note heard in the last block: the lead's place in the scale, and this voice's place from there.
            let heard = singer.tune.pitch();
            if heard > 0.0 {
                singer.held = nearest(heard, root, notes, singer.held);
                singer.moves = nearest(singer.held + REACHES[interval], root, notes, f32::NAN) - singer.held;
            }
            for (knob, value) in [(KEY, key), (SCALE, scale), (SPEED, speed), (SEMITONES, singer.moves)] {
                singer.tune.set(knob, value);
            }
            let (mut l, mut r) = ([0.0; MOST], [0.0; MOST]);
            l[..n].copy_from_slice(b.left);
            r[..n].copy_from_slice(b.right);
            singer.tune.process(Block { left: &mut l[..n], right: &mut r[..n], key: None, transport: b.transport });
            for i in 0..n {
                sung[0][i] += l[i] * gains[0].at(i);
                sung[1][i] += r[i] * gains[1].at(i);
            }
        }
        let level = self.level.to(lead, n);
        for (ch, x) in [b.left, b.right].into_iter().enumerate() {
            let mut dry = [0.0; MOST];
            self.lead.run(ch, x, &mut dry);
            for (i, x) in x.iter_mut().enumerate() {
                *x = dry[i] * level.at(i) + sung[ch][i];
            }
        }
    }

    fn reset(&mut self) {
        for singer in &mut self.singers {
            singer.tune.reset();
            (singer.held, singer.moves) = (0.0, 0.0);
        }
        self.lead.clear();
    }

    fn latency(&self) -> usize {
        self.late
    }

    fn tail(&self) -> usize {
        2 * self.late
    }

    fn pitch(&self) -> f32 {
        self.singers.iter().find(|s| !s.rests).map_or(0.0, |s| s.tune.pitch())
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// A sung note: a tone with its overtones, each quieter than the last.
    fn voice(key: f32, n: usize) -> Vec<f32> {
        let hz = 440.0 * ((key - 69.0) / 12.0).exp2();
        let mut x = vec![0.0; n];
        for h in 1..=10 {
            x.iter_mut().zip(sine(hz * h as f32, 0.3 / h as f32, n)).for_each(|(x, s)| *x += s);
        }
        x
    }

    /// The note the first voice sings alone, by ear, to a lead on `key`.
    fn sings(key: f32, knobs: &[(usize, f32)]) -> f32 {
        let mut fx = made(EffectKind::Harmony, &[&[(3, 1.0), (6, 0.0), (7, 0.0), (8, 0.0)], knobs].concat());
        let out = through(fx.as_mut(), &voice(key, 48_000)).0;
        let mut ear = made(EffectKind::Tuner, &[]);
        let _ = through(ear.as_mut(), &out[24_000..]);
        ear.pitch()
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_third_is_major_or_minor_as_the_key_has_it() {
        // In C major: over C an E, over D an F, over A a C.
        for (lead, third) in [(60.0, 64.0), (62.0, 65.0), (69.0, 72.0)] {
            assert!((sings(lead, &[]) - third).abs() < 0.1, "{lead}: {}", sings(lead, &[]));
        }
        // In A minor the third over A is C, in A major C sharp.
        assert!((sings(57.0, &[(0, 9.0), (1, 2.0)]) - 60.0).abs() < 0.1);
        assert!((sings(57.0, &[(0, 9.0), (1, 1.0)]) - 61.0).abs() < 0.1);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn every_interval_lands_on_the_scale() {
        // To a G in C major, from an octave below to an octave above.
        let notes = [55.0, 59.0, 60.0, 62.0, 64.0, 67.0, 71.0, 72.0, 74.0, 76.0, 79.0];
        for (interval, note) in notes.into_iter().enumerate() {
            let got = sings(67.0, &[(2, interval as f32)]);
            assert!((got - note).abs() < 0.1, "{interval}: {got} for {note}");
        }
        // Where the scale has no clean fourth or fifth it sings the one it has: B over F, F over B.
        assert!((sings(65.0, &[(2, 7.0)]) - 71.0).abs() < 0.1 && (sings(59.0, &[(2, 8.0)]) - 65.0).abs() < 0.1);
        // A lead a third of a semitone flat is answered in tune.
        assert!((sings(59.7, &[]) - 64.0).abs() < 0.1, "{}", sings(59.7, &[]));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_voices_stand_to_the_sides_and_without_them_the_lead_is_only_late() {
        let x = voice(60.0, 48_000);
        let mut fx = made(EffectKind::Harmony, &[(3, 1.0), (5, 1.0), (6, 1.0), (8, 0.0)]);
        let (l, r) = through(fx.as_mut(), &x);
        let (mut left, mut right) = (made(EffectKind::Tuner, &[]), made(EffectKind::Tuner, &[]));
        let _ = (through(left.as_mut(), &l[24_000..]), through(right.as_mut(), &r[24_000..]));
        assert!(
            (left.pitch() - 64.0).abs() < 0.1 && (right.pitch() - 67.0).abs() < 0.1,
            "{} {}",
            left.pitch(),
            right.pitch()
        );
        assert!((fx.pitch() - 60.0).abs() < 0.05);
        let mut alone = made(EffectKind::Harmony, &[(3, 0.0)]);
        let (out, _) = through(alone.as_mut(), &x);
        let late = alone.latency();
        assert!(out[late..].iter().zip(&x).all(|(a, b)| a == b) && alone.pitch() == 0.0);
    }
}
