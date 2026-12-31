//! An echo that comes back backwards: each beat of the sound turned round and played after itself.

use super::kit::{Glide, Line, Pair};
use super::presets::Preset;
use super::{Block, Effect, MOST, store};
use crate::param::{Desc, desc};

pub const BACKWARDS_PARAMS: [Desc; 5] = [
    desc("Time", 50.0, 2000.0, 500.0),
    desc("Beats", 0.0, 4.0, 1.0),
    desc("Feedback", 0.0, 0.9, 0.0),
    desc("Tone", 500.0, 20_000.0, 20_000.0),
    desc("Mix", 0.0, 1.0, 0.5),
];

pub(super) const BACKWARDS_PRESETS: &[Preset] = &[
    Preset { name: "A beat back", knobs: &[] },
    Preset { name: "Half a beat", knobs: &[(1, 0.5)] },
    Preset { name: "Ghost before the word", knobs: &[(1, 2.0), (2, 0.4), (3, 3000.0), (4, 0.35)] },
    Preset { name: "Swirl", knobs: &[(1, 0.25), (2, 0.6), (4, 0.4)] },
    Preset { name: "Mostly backwards", knobs: &[(1, 1.0), (4, 0.85)] },
    Preset { name: "Out of time", knobs: &[(0, 1200.0), (1, 0.0), (2, 0.3)] },
];

/// The longest piece turned round, in seconds; a slow song's longer ones are halved until they fit.
const LONGEST: f32 = 2.0;
/// The longest a piece fades into the next, in seconds, and the part of a short piece that may be fade.
const FADE: f32 = 0.01;
const FADE_PART: usize = 8;

/// Plays the sound in pieces, each one backwards right after it was heard: a hit swells up to where it began, a
/// word is said from its end. Beats sets a piece's length in time with the song and on its beat (at 0, Time sets
/// it in ms); with Feedback a piece goes round again, the right way round the second time.
#[derive(Debug)]
pub struct Backwards {
    rate: f32,
    p: [f32; 5],
    line: Line,
    /// Frames the piece now playing has played, and the one before it while it fades out.
    age: usize,
    old: usize,
    /// Frames into the fade between the two, and the fade's length: no fade once they are the same.
    fade: usize,
    over: usize,
    /// Frames until the next piece starts, and the length of a piece.
    until: usize,
    len: usize,
    /// What came out last, for Feedback, and Tone's memory.
    back: Pair,
    low: Pair,
    mix: Glide,
}

impl Backwards {
    pub fn new(rate: f32) -> Self {
        let longest = (LONGEST * rate) as usize;
        Self {
            rate,
            p: BACKWARDS_PARAMS.map(|d| d.default),
            // The read runs back as fast as the write runs on: a piece ends twice its length behind.
            line: Line::new(2 * (longest + 2 * (FADE * rate) as usize + MOST + 4)),
            age: 0,
            old: 0,
            fade: 0,
            over: 0,
            until: 0,
            len: longest / 4,
            back: [0.0; 2],
            low: [0.0; 2],
            mix: Glide::default(),
        }
    }
}

impl Effect for Backwards {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &BACKWARDS_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [time, beats, feedback, tone, mix] = self.p;
        let n = b.left.len();
        let t = b.transport;
        let longest = (LONGEST * self.rate) as usize;
        let in_time = beats > 0.0 && t.bpm > 0.0;
        let asked = if in_time { f64::from(beats) * 60.0 / t.bpm } else { f64::from(time) * 0.001 };
        let asked = asked * f64::from(self.rate);
        // In time, a piece too long to hold is halved until it fits: half as long, and still on the beat.
        let halves = if in_time { (asked / longest as f64).log2().ceil().max(0.0) } else { 0.0 };
        let (asked, grid) = ((asked * (-halves).exp2()) as usize, f64::from(beats) * (-halves).exp2());
        self.len = asked.clamp((0.02 * self.rate) as usize, longest);
        self.until = self.until.min(self.len);
        if in_time && t.playing && asked.abs_diff(self.len) <= 1 && grid > 0.0 {
            // A piece starts on the song's own beats: where the next one lies from here.
            let part = (t.beat / grid).rem_euclid(1.0);
            let until = ((1.0 - part) * self.len as f64) as usize;
            let apart = until.abs_diff(self.until);
            if apart.min(self.len - apart.min(self.len)) > MOST / 2 {
                self.until = until;
            }
        }
        // At the knob's top Tone lets everything through.
        let a = if tone >= 19_999.0 { 1.0 } else { 1.0 - (-std::f32::consts::TAU * tone / self.rate).exp() };
        let mix = self.mix.to(mix, n);
        for i in 0..n {
            let dry = [b.left[i], b.right[i]];
            self.line.push([dry[0] + self.back[0] * feedback, dry[1] + self.back[1] * feedback]);
            // The next piece starts when it is due, or when the knobs made this one too long; it waits for a fade
            // still going on to end, and its own fade keeps the length it starts with.
            if (self.until == 0 || self.age > self.len + MOST) && self.fade >= self.over {
                (self.old, self.age, self.fade, self.until) = (self.age, 0, 0, self.len);
                self.over = (self.len / FADE_PART).min((FADE * self.rate) as usize).max(1);
            }
            // From the frame before the newest back, two frames further each frame.
            let mut wet = self.line.whole(2 * self.age + 1);
            if self.fade < self.over {
                let g = (self.fade + 1) as f32 / self.over as f32;
                let g = g * g * (3.0 - 2.0 * g);
                let was = self.line.whole(2 * self.old + 1);
                wet = [was[0] + (wet[0] - was[0]) * g, was[1] + (wet[1] - was[1]) * g];
                self.old += 1;
                self.fade += 1;
            }
            self.age += 1;
            self.until = self.until.saturating_sub(1);
            for (low, wet) in self.low.iter_mut().zip(wet) {
                *low = if a < 1.0 { *low + (wet - *low) * a } else { wet };
            }
            self.back = self.low;
            let m = mix.at(i);
            b.left[i] = dry[0] + (self.back[0] - dry[0]) * m;
            b.right[i] = dry[1] + (self.back[1] - dry[1]) * m;
        }
    }

    fn reset(&mut self) {
        self.line.clear();
        (self.age, self.old, self.fade, self.over, self.until) = (0, 0, 0, 0, 0);
        (self.back, self.low) = ([0.0; 2], [0.0; 2]);
    }

    fn tail(&self) -> usize {
        // A piece is heard up to twice its length after it went in, and once more for each time round; and no
        // sound is left within reach of the longest piece, for a knob turned while all is quiet.
        let rounds = if self.p[2] > 0.001 { 1.0 + (0.001f32.ln() / self.p[2].ln()).ceil() } else { 1.0 };
        let reach = (2.0 * LONGEST + 4.0 * FADE) * self.rate + (4 * MOST) as f32;
        ((2 * self.len + MOST) as f32 * rounds).clamp(reach, 30.0 * self.rate) as usize
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::testkit::*;
    use crate::fx::{Block, EffectKind, MOST, Transport};

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_beat_of_the_song_comes_back_turned_round_on_the_next() {
        // A falling burst on the first beat at 120 BPM, then nothing.
        let mut x = vec![0.0; 72_000];
        for (i, v) in x[..20_000].iter_mut().enumerate() {
            *v = (i as f32 * 0.05).cos() * (1.0 - i as f32 / 20_000.0);
        }
        let out = through(made(EffectKind::Backwards, &[(4, 1.0)]).as_mut(), &x).0;
        assert!(peak(&out[..24_000]) < 1e-6, "nothing of it before the beat is over: {}", peak(&out[..24_000]));
        for j in (500..24_000).step_by(7) {
            assert_eq!(out[24_000 + j], x[23_999 - j], "frame {j}");
        }
        assert!(peak(&out[48_500..]) == 0.0, "once, without Feedback: {}", peak(&out[48_500..]));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn out_of_time_two_hits_change_places_and_feedback_puts_them_back() {
        // Half a second a piece: a loud hit, then a quiet one.
        let mut x = vec![0.0; 96_000];
        (x[1000], x[3000]) = (1.0, 0.5);
        let out = through(made(EffectKind::Backwards, &[(1, 0.0), (2, 0.5), (4, 1.0)]).as_mut(), &x).0;
        assert_eq!((out[44_999], out[46_999]), (0.5, 1.0), "the quiet one first");
        // What came out goes in again half as loud, and is turned round again.
        assert_eq!((out[48_999], out[50_999]), (0.5, 0.25), "the loud one first again");
        let rest: f32 = out[..48_000].iter().map(|v| v * v).sum();
        assert!((rest - 1.25).abs() < 1e-6, "{rest}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_piece_fades_into_the_next_and_feedback_stays_bounded() {
        // 53.3 Hz: where one piece ends and the next begins the wave stands 0.3 of a turn apart.
        let x = sine(53.3, 0.5, 192_000);
        let out = through(made(EffectKind::Backwards, &[(4, 1.0)]).as_mut(), &x).0;
        let step = out.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.008 && peak(&out[48_000..]) > 0.45, "{step} {}", peak(&out[48_000..]));
        let out = through(made(EffectKind::Backwards, &[(1, 0.25), (2, 0.9), (4, 1.0)]).as_mut(), &x).0;
        assert!(out.iter().all(|v| v.is_finite()) && peak(&out) < 5.0, "{}", peak(&out));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_piece_too_long_for_a_slow_song_is_halved_and_stays_on_the_beat() {
        // Four beats at 60 BPM are four seconds: two are played, from the song's every other beat. The song is
        // half a beat in, so the next of those lies 72 000 frames on.
        let mut fx = made(EffectKind::Backwards, &[(1, 4.0), (4, 1.0)]);
        let (mut l, mut r) = (vec![0.0; 192_000], vec![0.0; 192_000]);
        (l[1000], r[1000]) = (1.0, 1.0);
        for (k, (l, r)) in l.chunks_mut(MOST).zip(r.chunks_mut(MOST)).enumerate() {
            let transport = Transport { bpm: 60.0, beat: 0.5 + (k * MOST) as f64 / 48_000.0, playing: true };
            fx.process(Block { left: l, right: r, key: None, transport });
        }
        let at = l.iter().position(|v| *v != 0.0);
        assert_eq!((at, l[142_999]), (Some(142_999), 1.0), "as far before the beat as it was after the start");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn time_thrown_about_makes_no_click() {
        let mut fx = made(EffectKind::Backwards, &[(1, 0.0), (4, 1.0)]);
        let (mut l, mut r) = (sine(53.3, 0.5, 192_000), sine(53.3, 0.5, 192_000));
        for (k, (l, r)) in l.chunks_mut(MOST).zip(r.chunks_mut(MOST)).enumerate() {
            fx.set(0, [50.0, 500.0, 120.0, 2000.0, 60.0][k / 7 % 5]);
            run(fx.as_mut(), l, r, None);
        }
        // The wave moves 0.0035 a frame at its steepest, and the shortest fade adds 0.005 between two pieces.
        let step = l.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.009 && peak(&l[96_000..]) > 0.3, "{step} {}", peak(&l[96_000..]));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn tone_darkens_what_comes_back() {
        let x = sine(6000.0, 0.5, 96_000);
        let heard = |tone: f32| {
            let out = through(made(EffectKind::Backwards, &[(3, tone), (4, 1.0)]).as_mut(), &x).0;
            level_at(&out[60_000..70_000], 6000.0)
        };
        let (open, dark) = (heard(20_000.0), heard(1000.0));
        assert!((open - 0.5).abs() < 0.01 && dark < 0.1, "{open} {dark}");
    }
}
