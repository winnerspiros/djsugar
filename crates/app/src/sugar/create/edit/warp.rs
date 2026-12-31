//! Time and pitch bent inside a sound: its hits pulled to other places, its notes to other keys, all in one pass of
//! the stretcher so no seam is heard; and drums moved a hit at a time, their attacks untouched.

use djsugar_engine::stretch::Stretch;
use djsugar_studio::Sample;

/// A place in the sound and where it goes, in frames.
pub type Pull = (usize, usize);

/// A note's frames, its key, and how far it is moved, in semitones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shift {
    pub from: usize,
    pub to: usize,
    pub key: f32,
    pub by: f32,
}

/// The stretcher's window and step in seconds: shorter than for a whole song, for a voice's quick notes.
const BLOCK: f32 = 0.08;
const STEP: f32 = 0.02;
/// Seconds of sound handed over at a time, and those a note glides to its new key and back in.
const TURN: f32 = 0.005;
const GLIDE: f32 = 0.03;

/// The source frame heard at each frame of the result, by `pulls` in order of both.
struct Road<'a> {
    pulls: &'a [Pull],
    at: usize,
}

impl Road<'_> {
    fn new(pulls: &[Pull]) -> Road<'_> {
        Road { pulls, at: 0 }
    }

    /// Asked for later and later frames.
    fn source(&mut self, out: usize) -> f64 {
        while self.at + 2 < self.pulls.len() && out >= self.pulls[self.at + 1].1 {
            self.at += 1;
        }
        let (a, b) = (self.pulls[self.at], self.pulls[self.at + 1]);
        let slope = (b.0 - a.0) as f64 / (b.1 - a.1).max(1) as f64;
        a.0 as f64 + (out as f64 - a.1 as f64) * slope
    }
}

/// `pulls` with the sound's own ends, each place after the last on both sides; what would run back is left out.
fn ordered(n: usize, end: usize, pulls: &[Pull]) -> Vec<Pull> {
    let mut all = vec![(0, 0)];
    for &(a, b) in pulls {
        let last = all[all.len() - 1];
        if a > last.0 && b > last.1 && a < n && b < end {
            all.push((a, b));
        }
    }
    all.push((n, end));
    all
}

/// Semitones the sound is moved by at source frame `at`; notes glide in and out.
fn moved(notes: &[Shift], at: f64, rate: f32) -> f32 {
    let glide = f64::from(GLIDE * rate);
    let i = notes.partition_point(|n| (n.from as f64) <= at);
    let Some(n) = i.checked_sub(1).and_then(|k| notes.get(k)).filter(|n| at < n.to as f64) else { return 0.0 };
    // Joined to the note before, it glides from that one's key.
    let before = i.checked_sub(2).and_then(|k| notes.get(k)).filter(|b| b.to + glide as usize >= n.from);
    let from = before.map_or(n.by, |b| b.by);
    from + (n.by - from) * ((at - n.from as f64) / glide).min(1.0) as f32
}

/// `s` made `end` frames long with each of `pulls` in its new place and each of `notes` on its new key.
pub fn bend(s: &Sample, end: usize, pulls: &[Pull], notes: &[Shift]) -> Sample {
    let (n, rate) = (s.len(), s.rate);
    if n == 0 || end == 0 {
        return super::doc::silence(rate, end);
    }
    let pulls = ordered(n, end, pulls);
    let hop = ((rate * STEP) as usize).max(16);
    let mut st = Stretch::new(2, hop * (BLOCK / STEP) as usize, hop);
    let (ahead, behind) = (st.input_latency(), st.output_latency());
    // Frame `i` of the sound, silence off its ends.
    let frame = |i: i64| usize::try_from(i).ok().filter(|k| *k < n).map_or([0.0; 2], |k| [s.left[k], s.right[k]]);
    let read = |from: i64, to: i64, x: &mut Vec<f32>| {
        x.clear();
        x.extend((from..to).flat_map(frame));
    };
    let mut road = Road::new(&pulls);
    let mut x = Vec::new();
    // What is heard was taken in `ahead` frames before, and comes out `behind` frames after.
    let mut took = ahead as i64;
    read(took - 2 * ahead as i64, took, &mut x);
    st.set_transpose_factor_semitones(moved(notes, 0.0, rate), None);
    st.seek(&x, 1.0);
    let turn = ((rate * TURN) as usize).max(16);
    let mut raw = vec![0.0f32; 2 * (end + behind)];
    let mut at = 0;
    for out in raw.chunks_mut(2 * turn) {
        let to = at + out.len() / 2;
        let next = road.source(to).round() as i64 + ahead as i64;
        read(took, next.max(took), &mut x);
        took = next.max(took);
        st.set_transpose_factor_semitones(moved(notes, road.source(to), rate), None);
        st.process(&x, out);
        at = to;
    }
    let side = |c: usize| (0..end).map(|i| raw[2 * (behind + i) + c]).collect();
    Sample { rate, left: side(0), right: side(1) }
}

/// Seconds a cut hit is let go over.
const LET_GO: f32 = 0.006;

/// As [`bend`] for drums: from each place to the next the sound is played as it is, cut short with a quick fade
/// where the next comes sooner, and its end drawn out where it comes later.
pub fn drums(s: &Sample, end: usize, pulls: &[Pull]) -> Sample {
    let pulls = ordered(s.len(), end, pulls);
    let mut out = super::doc::silence(s.rate, end);
    let fade = ((s.rate * LET_GO) as usize).max(1);
    for w in pulls.windows(2) {
        let (from, to) = (w[0], w[1]);
        let (own, room) = (to.0 - from.0, to.1 - from.1);
        let part = s.trimmed(from.0, to.0);
        let made = if room > own + fade {
            // The second half rings longer: attacks stay in the first.
            let half = own / 2;
            let tail = part.trimmed(half, own).stretched((room - half) as f64 / (own - half).max(1) as f64, 0.0);
            let mut all = part.trimmed(0, half);
            all.left.extend(tail.left);
            all.right.extend(tail.right);
            let join = fade.min(half);
            for k in 0..join {
                // Led from the sound itself into what was drawn out of it.
                let t = k as f32 / join as f32;
                let i = half + k;
                if i < own && i < all.len() {
                    all.left[i] = part.left[i] * (1.0 - t) + all.left[i] * t;
                    all.right[i] = part.right[i] * (1.0 - t) + all.right[i] * t;
                }
            }
            all
        } else {
            part
        };
        let n = room.min(made.len());
        // Cut where the sound had more to say.
        let cut = if made.len() > room { fade.min(n) } else { 0 };
        for i in 0..n {
            let g = if i + cut >= n { (n - i) as f32 / cut as f32 } else { 1.0 };
            out.left[from.1 + i] = made.left[i] * g;
            out.right[from.1 + i] = made.right[i] * g;
        }
    }
    out
}

/// Where each of `marks` goes on a grid of `step` frames, `pull` of the way (0 to 1): the sound first brought from
/// its own tempo to the song's, `fit` times as long. Two marks that want one place keep their order.
pub fn onto_grid(marks: &[usize], step: f64, fit: f64, pull: f64) -> Vec<Pull> {
    let mut out: Vec<Pull> = Vec::with_capacity(marks.len());
    for &m in marks {
        let own = m as f64 * fit;
        let to = own + ((own / step).round() * step - own) * pull;
        let least = out.last().map_or(0, |p| p.1 + (step * 0.1) as usize);
        out.push((m, (to.round() as usize).max(least)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn tone(hz: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * hz * std::f32::consts::TAU / RATE).sin() * 0.4).collect()
    }

    fn hits(at: &[usize], n: usize) -> Sample {
        let mut x = vec![0.0; n];
        for &a in at {
            for i in 0..3_000.min(n - a) {
                x[a + i] += (i as f32 * 0.2).cos() * 0.8 * (-(i as f32) / 600.0).exp();
            }
        }
        Sample::mono(RATE, x)
    }

    /// Waves a second in `x`, by its crossings.
    fn pitch(x: &[f32]) -> f32 {
        let up = x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        up as f32 * RATE / x.len() as f32
    }

    #[test]
    fn hits_land_where_they_are_pulled_to() {
        let s = hits(&[0, 13_000, 23_000, 37_000], 48_000);
        let pulls = [(13_000, 12_000), (23_000, 24_000), (37_000, 36_000)];
        for out in [bend(&s, 48_000, &pulls, &[]), drums(&s, 48_000, &pulls)] {
            assert_eq!(out.len(), 48_000);
            for (_, to) in pulls {
                let near = |a: usize, b: usize| out.left[a..b].iter().fold(0.0f32, |m, x| m.max(x.abs()));
                assert!(near(to - 200, to + 600) > 3.0 * near(to - 2_600, to - 1_400), "a hit at {to}");
            }
        }
        // As drums, the attack is the sound's own to the last sample.
        let d = drums(&s, 48_000, &pulls);
        assert_eq!(d.left[12_000..14_000], s.left[13_000..15_000]);
    }

    #[test]
    fn left_in_place_it_is_the_same_length_and_pitch() {
        let s = Sample::mono(RATE, tone(440.0, 48_000));
        let out = bend(&s, 48_000, &[], &[]);
        assert!((pitch(&out.left[6_000..42_000]) - 440.0).abs() < 2.0);
        // In place to a few samples: the tone lines up with itself.
        let off =
            out.left[10_000..38_000].iter().zip(&s.left[10_000..]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(off < 0.08, "{off}");
    }

    #[test]
    fn a_note_is_moved_and_the_ones_beside_it_stay() {
        let mut x = tone(220.0, 24_000);
        x.extend(tone(330.0, 24_000));
        x.extend(tone(220.0, 24_000));
        let s = Sample::mono(RATE, x);
        let up = [Shift { from: 24_000, to: 48_000, key: 64.0, by: 2.0 }];
        let out = bend(&s, s.len(), &[], &up);
        let at = |a: usize| pitch(&out.left[a..a + 14_400]);
        assert!((at(5_000) - 220.0).abs() < 3.0 && (at(53_000) - 220.0).abs() < 3.0);
        assert!((at(29_000) - 330.0 * 2f32.powf(2.0 / 12.0)).abs() < 4.0, "{}", at(29_000));
    }

    #[test]
    fn marks_go_to_the_grid_part_of_the_way_and_keep_their_order() {
        assert_eq!(onto_grid(&[1_100, 1_900], 1_000.0, 1.0, 1.0), [(1_100, 1_000), (1_900, 2_000)]);
        assert_eq!(onto_grid(&[1_100], 1_000.0, 1.0, 0.5), [(1_100, 1_050)]);
        assert_eq!(onto_grid(&[500, 1_000], 1_000.0, 2.0, 1.0), [(500, 1_000), (1_000, 2_000)]);
        let close = onto_grid(&[900, 1_050, 1_100], 1_000.0, 1.0, 1.0);
        assert!(close.windows(2).all(|w| w[0].1 < w[1].1), "{close:?}");
    }
}
