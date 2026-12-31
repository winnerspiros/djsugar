//! A looper pedal: a few beats played once are caught and go round, in time with the song, with more laid over them.

use super::kit::{Glide, Pair};
use super::presets::Preset;
use super::{Block, Effect, store};
use crate::dsp::db_to_gain;
use crate::param::{Desc, desc};

pub const LOOP_PARAMS: [Desc; 5] = [
    desc("Does", 0.0, 3.0, 0.0),
    desc("Beats", 1.0, 16.0, 4.0),
    desc("Loop gain", -24.0, 6.0, 0.0),
    desc("Keep", 0.0, 1.0, 1.0),
    desc("Dry", 0.0, 1.0, 1.0),
];

/// What a [`Looper`] does: the places of its first knob.
pub const LOOP_DOES: [&str; 4] = ["Stop", "Record", "Play", "Overdub"];

pub(super) const LOOP_PRESETS: &[Preset] = &[
    Preset { name: "One bar", knobs: &[] },
    Preset { name: "Two bars", knobs: &[(1, 8.0)] },
    Preset { name: "Four bars", knobs: &[(1, 16.0)] },
    Preset { name: "One beat, fading layers", knobs: &[(1, 1.0), (3, 0.7)] },
    Preset { name: "Loop under the take", knobs: &[(2, -6.0)] },
];

const STOP: usize = 0;
const RECORD: usize = 1;
const OVERDUB: usize = 3;
/// The longest loop, in seconds: sixteen beats at 60 beats a minute.
const LONGEST: f32 = 16.0;
/// Frames a take runs on past its end, laid over its start so the loop closes without a click.
const SEAM: usize = 256;
/// Frames the loop may stand off the song before it is put back on the beat.
const ADRIFT: f64 = 48.0;

/// Turn Does to Record and play: the next Beats beats are caught, then go round on their own, starting on the same
/// beat of the song each time. Overdub lays what is played over them, Stop silences the loop and keeps it, Play
/// brings it back. Its switch can be learnt by a pedal or drawn as automation.
#[derive(Debug)]
pub struct Looper {
    rate: f32,
    p: [f32; 5],
    held: Vec<Pair>,
    /// The loop's length in frames and in beats; nothing held while it is 0.
    len: usize,
    beats: f64,
    /// Where in the loop the next frame is.
    at: usize,
    /// Frames of the take under way still to come, its seam with them.
    taking: usize,
    /// What Does was in the last block.
    did: usize,
    /// The beat when the song is stopped: it goes on at the last tempo.
    beat: f64,
    bpm: f64,
    level: Glide,
    dry: Glide,
}

impl Looper {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: LOOP_PARAMS.map(|d| d.default),
            held: vec![[0.0; 2]; (LONGEST * rate) as usize + SEAM],
            len: 0,
            beats: 0.0,
            at: 0,
            taking: 0,
            did: STOP,
            beat: 0.0,
            bpm: 120.0,
            level: Glide::default(),
            dry: Glide::default(),
        }
    }

    /// Where in a loop of `len` frames and `beats` beats the beat `beat` falls.
    fn place(beat: f64, beats: f64, len: usize) -> usize {
        ((beat / beats).rem_euclid(1.0) * len as f64) as usize % len
    }
}

/// A layered frame: as it is up to full level, and bent over towards twice that above it. Layer on layer stays
/// within bounds, and what is under full level is not worn by being laid over again and again.
#[inline]
fn bounded(x: f32) -> f32 {
    let over = x.abs() - 1.0;
    if over <= 0.0 { x } else { (1.0 + over / (1.0 + over)).copysign(x) }
}

impl Effect for Looper {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &LOOP_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [does, beats, gain, keep, dry] = self.p;
        let (n, does) = (b.left.len(), does.round() as usize);
        if b.transport.bpm > 0.0 {
            self.bpm = b.transport.bpm;
        }
        if b.transport.playing {
            self.beat = b.transport.beat;
        }
        let per_frame = self.bpm / 60.0 / f64::from(self.rate);
        if does == RECORD && self.did != RECORD {
            // A new take: as long as the beats asked for, or as the memory goes, laid out from this beat of the song.
            let beats = f64::from((beats * 4.0).round() / 4.0);
            let most = self.held.len() - SEAM;
            self.len = ((beats / per_frame).round() as usize).clamp(SEAM * 2, most);
            self.beats = self.len as f64 * per_frame;
            self.at = Self::place(self.beat, self.beats, self.len);
            self.taking = self.len + SEAM;
        } else if self.len > 0 && self.taking == 0 && b.transport.playing {
            // The song jumped or changed its tempo: the loop goes back onto its beat.
            let due = Self::place(self.beat, self.beats, self.len);
            let off = (due as f64 - self.at as f64).abs();
            if off.min(self.len as f64 - off) > ADRIFT {
                self.at = due;
            }
        }
        self.did = does;
        self.beat += per_frame * n as f64;
        let sounds = self.len > 0 && does != STOP;
        let level = self.level.to(if sounds { db_to_gain(gain) } else { 0.0 }, n);
        let dry = self.dry.to(dry, n);
        if self.len == 0 {
            for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
                (*l, *r) = (*l * dry.at(i), *r * dry.at(i));
            }
            return;
        }
        for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
            let (live, held) = ([*l, *r], &mut self.held[self.at]);
            let mut out = [0.0; 2];
            if self.taking > SEAM {
                *held = live;
            } else if self.taking > 0 {
                // Past its end the take fades out over its own start: there the newest frame, then the first ones.
                let old = 1.0 - self.taking as f32 / SEAM as f32;
                *held = [held[0] * old + live[0] * (1.0 - old), held[1] * old + live[1] * (1.0 - old)];
            } else {
                out = *held;
                if does == OVERDUB {
                    *held = [bounded(held[0] * keep + live[0]), bounded(held[1] * keep + live[1])];
                }
            }
            self.taking = self.taking.saturating_sub(1);
            self.at = if self.at + 1 == self.len { 0 } else { self.at + 1 };
            *l = live[0] * dry.at(i) + out[0] * level.at(i);
            *r = live[1] * dry.at(i) + out[1] * level.at(i);
        }
    }

    fn reset(&mut self) {
        // The loop is what was played, not a state: it stays, and finds its beat again. Half a take is no loop.
        if std::mem::take(&mut self.taking) > 0 {
            self.len = 0;
        }
    }

    fn tail(&self) -> usize {
        if self.len > 0 && self.p[0].round() as usize != STOP { usize::MAX } else { 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::testkit::*;
    use crate::fx::{EffectKind, MOST};

    /// One beat at the tests' tempo.
    const BEAT: usize = 24_000;

    fn hiss(n: usize) -> Vec<f32> {
        let mut noise = crate::dsp::Noise::default();
        (0..n).map(|_| noise.white() * 0.3).collect()
    }

    /// Plays `x` through a looper of one beat with no dry sound, turning Does at the frames given.
    fn played(x: &[f32], turns: &[(usize, f32)], knobs: &[(usize, f32)]) -> (Vec<f32>, Box<dyn Effect>) {
        let mut fx = made(EffectKind::Looper, &[&[(1, 1.0), (4, 0.0)], knobs].concat());
        let mut out = x.to_vec();
        let mut from = 0;
        for &(at, does) in turns.iter().chain(&[(x.len(), 0.0)]) {
            let (mut l, mut r) = (x[from..at].to_vec(), x[from..at].to_vec());
            // As the song goes on: the blocks know their beat.
            for (k, (l, r)) in l.chunks_mut(MOST).zip(r.chunks_mut(MOST)).enumerate() {
                let beat = (from + k * MOST) as f64 / BEAT as f64;
                let transport = crate::fx::Transport { bpm: 120.0, beat, playing: true };
                fx.process(Block { left: l, right: r, key: None, transport });
            }
            out[from..at].copy_from_slice(&l);
            if at < x.len() {
                fx.set(0, does);
            }
            from = at;
        }
        (out, fx)
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_beat_played_once_goes_round_as_it_was() {
        let x = hiss(4 * BEAT);
        let (out, fx) = played(&x, &[(0, 1.0)], &[]);
        // Silent while it is caught, then the same beat again and again, but for the seam at its start.
        assert!(peak(&out[..BEAT + SEAM]) == 0.0 && fx.tail() == usize::MAX);
        for turn in 1..4 {
            let (again, first) = (&out[turn * BEAT + SEAM..(turn + 1) * BEAT], &x[SEAM..BEAT]);
            assert!(again == first, "turn {turn}");
        }
        // In the seam the beat's end runs on into its start.
        let k = SEAM / 4;
        let want = x[k] * 0.25 + x[BEAT + k] * 0.75;
        assert!((out[2 * BEAT + k] - want).abs() < 1e-6 && out[2 * BEAT] == x[BEAT]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_take_begun_off_the_beat_still_lies_on_it() {
        let x = hiss(4 * BEAT);
        let late = BEAT / 4;
        let (out, _) = played(&x, &[(late, 1.0)], &[]);
        // What was played before the take's start is the end of it, caught a beat later.
        assert!(out[3 * BEAT..3 * BEAT + late] == x[BEAT..BEAT + late]);
        assert!(out[3 * BEAT + late + SEAM..4 * BEAT] == x[late + SEAM..BEAT]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn overdub_lays_more_over_it_and_stop_keeps_it() {
        // A low note for a beat, a high one over it in the next, then nothing: both go round.
        let mut x = vec![0.0; 8 * BEAT];
        x[..BEAT + SEAM].copy_from_slice(&sine(200.0, 0.2, BEAT + SEAM));
        x[BEAT + SEAM..2 * BEAT].copy_from_slice(&sine(500.0, 0.2, BEAT - SEAM));
        let turns = [(0, 1.0), (BEAT + SEAM, 3.0), (2 * BEAT, 2.0), (4 * BEAT, 0.0), (6 * BEAT, 2.0)];
        let (out, _) = played(&x, &turns, &[]);
        let both = |from: usize| (level_at(&out[from..from + BEAT], 200.0), level_at(&out[from..from + BEAT], 500.0));
        let (low, high) = both(3 * BEAT);
        assert!((low - 0.2).abs() < 0.01 && (high - 0.2).abs() < 0.01, "{low} {high}");
        assert!(peak(&out[4 * BEAT + MOST..6 * BEAT]) == 0.0, "stopped");
        let (low, high) = both(7 * BEAT);
        assert!((low - 0.2).abs() < 0.01 && (high - 0.2).abs() < 0.01, "back as it was: {low} {high}");
        // With half kept, the first layer is half as loud after one turn of overdub.
        let (out, _) = played(&x, &turns[..3], &[(3, 0.5)]);
        let low = level_at(&out[3 * BEAT..4 * BEAT], 200.0);
        assert!((low - 0.1).abs() < 0.01, "{low}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn it_closes_without_a_click_and_goes_round_with_the_song_stopped() {
        // A note that does not fit the beat a whole number of times.
        let x = sine(441.3, 0.5, 6 * BEAT);
        let (out, _) = played(&x, &[(0, 1.0)], &[]);
        let step = out[2 * BEAT..5 * BEAT].windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.04, "{step}");
        let mut fx = made(EffectKind::Looper, &[(0, 1.0), (1, 1.0), (4, 0.0)]);
        let (mut l, mut r) = (hiss(3 * BEAT), vec![0.0; 3 * BEAT]);
        let x = l.clone();
        for (l, r) in l.chunks_mut(MOST).zip(r.chunks_mut(MOST)) {
            fx.process(Block { left: l, right: r, key: None, transport: crate::fx::Transport::default() });
        }
        assert!(l[2 * BEAT + SEAM..3 * BEAT] == x[SEAM..BEAT]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn layers_are_not_worn_by_more_layers_and_their_sum_stays_in_bounds() {
        // A note caught, then twelve turns of overdub with nothing played: it is still exactly what it was.
        let mut x = vec![0.0; 16 * BEAT];
        x[..BEAT + SEAM].copy_from_slice(&sine(200.0, 0.6, BEAT + SEAM));
        let (out, _) = played(&x, &[(0, 1.0), (BEAT + SEAM, 3.0), (14 * BEAT, 2.0)], &[]);
        assert!(out[15 * BEAT + SEAM..16 * BEAT] == out[2 * BEAT + SEAM..3 * BEAT]);
        // The same note laid over itself on every turn settles under twice full level: where one more layer of
        // 0.9 bends back to what was there, at 1.6.
        let x = sine(200.0, 0.9, 16 * BEAT);
        let (out, _) = played(&x, &[(0, 1.0), (BEAT + SEAM, 3.0)], &[]);
        assert!((peak(&out[15 * BEAT..]) - 1.6).abs() < 0.01, "{}", peak(&out[15 * BEAT..]));
        assert_eq!([0.5, -1.0, 2.0, -1e9].map(bounded), [0.5, -1.0, 1.5, -2.0]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_take_cut_short_leaves_no_loop() {
        let mut fx = made(EffectKind::Looper, &[(0, 1.0), (1, 1.0)]);
        let _ = through(fx.as_mut(), &hiss(BEAT / 2));
        fx.reset();
        fx.set(0, 2.0);
        let out = through(fx.as_mut(), &vec![0.0; 2 * BEAT]).0;
        assert!(peak(&out) == 0.0 && fx.tail() == 0);
    }
}
