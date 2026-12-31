//! A sound whose time and pitch are moved from place to place: each part between two pins plays longer or shorter so
//! that the pins land where they are put, and every moment is raised or lowered by an amount of its own.

use djsugar_stretch::Stretch;

use crate::sample::Sample;

/// Output frames worked at a time: short enough that a pin's place is met to a millisecond or two.
const PART: usize = 64;
/// The most a part is stretched or squeezed: a stroke's ring can be asked for far more than the whole is.
const MOST: f64 = 1_000.0;
/// Seconds between two looks of the stretcher where only pitch moves; four are heard over each other. Shorter than
/// for time, so a note's own pitch does not reach into the next.
const LOOK: f32 = 0.015;

/// Seconds of a hit kept as they were struck, over which it then passes into what rings after it, and in which a hit
/// gives way to the next.
const STRUCK: f32 = 0.035;
const PASS: f32 = 0.012;
const YIELD: f32 = 0.002;

/// Where frames of the sound go: `pins` as (frame, new frame) in order of both, moving on past the ends at the pace
/// of the part beside them.
struct Way {
    pins: Vec<(f64, f64)>,
}

impl Way {
    /// `pins` within a sound of `n` frames, those out of order left out, with its ends pinned where they are not.
    fn new(pins: &[(usize, usize)], n: usize) -> Way {
        let mut all: Vec<(f64, f64)> = Vec::with_capacity(pins.len() + 2);
        for &(a, b) in pins {
            let (a, b) = (a as f64, b as f64);
            let after = |l: &(f64, f64)| a - l.0 >= 1.0 && b - l.1 >= (a - l.0) / MOST && b - l.1 <= (a - l.0) * MOST;
            if a <= n as f64 && all.last().is_none_or(after) {
                all.push((a, b));
            }
        }
        // Outside the pins the sound keeps its own pace; what would start before nothing is squeezed into the room.
        match all.first().copied() {
            Some((a, b)) if a >= 1.0 => {
                let room = b.clamp(a / MOST, a * MOST);
                all.iter_mut().for_each(|p| p.1 += room - b);
                all.insert(0, (0.0, 0.0));
            }
            Some((_, b)) => all.iter_mut().for_each(|p| p.1 -= b),
            None => all.push((0.0, 0.0)),
        }
        let (a, b) = all.last().copied().unwrap_or_default();
        if n as f64 - a >= 1.0 {
            all.push((n as f64, b + n as f64 - a));
        }
        Way { pins: all }
    }

    /// The new frame of old frame `at`.
    fn there(&self, at: f64) -> f64 {
        let i = self.pins.partition_point(|p| p.0 <= at).clamp(1, self.pins.len().max(2) - 1);
        let (Some(a), Some(b)) = (self.pins.get(i - 1), self.pins.get(i)) else { return at };
        a.1 + (at - a.0) * (b.1 - a.1) / (b.0 - a.0).max(1e-9)
    }

    /// The frames the sound has now.
    fn len(&self) -> f64 {
        self.pins.last().map_or(0.0, |p| p.1)
    }

    /// The old frame heard at new frame `at`.
    fn back(&self, at: f64) -> f64 {
        let i = self.pins.partition_point(|p| p.1 <= at).clamp(1, self.pins.len().max(2) - 1);
        let (Some(a), Some(b)) = (self.pins.get(i - 1), self.pins.get(i)) else { return at };
        a.0 + (at - a.1) * (b.0 - a.0) / (b.1 - a.1).max(1e-9)
    }
}

impl Sample {
    /// The sound with each of `pins` (a frame, and the frame it is to be at) in its new place, the parts between them
    /// at the pace that takes and at the pitch they had. Past the outermost pins it keeps its own pace.
    pub fn warped(&self, pins: &[(usize, usize)]) -> Sample {
        let way = Way::new(pins, self.len());
        let st = Stretch::preset_default(2, self.rate as u32);
        self.reshaped(st, &way, |_| 0.0)
    }

    /// As [`Sample::warped`] for sounds that are struck: from each of `hits` (frames, in order) on, the stroke is kept
    /// as it was to the sample, only later or sooner, and what rings after it is stretched. Nothing is smeared, and
    /// nothing is heard before it is struck.
    pub fn struck(&self, pins: &[(usize, usize)], hits: &[usize]) -> Sample {
        let n = self.len();
        let way = Way::new(pins, n);
        let mut cuts: Vec<usize> = [0].into_iter().chain(hits.iter().copied().filter(|h| *h > 0 && *h < n)).collect();
        cuts.push(n);
        cuts.dedup();
        let whole = way.len().round() as usize;
        let mut out = Sample::stereo(self.rate, vec![0.0; whole], vec![0.0; whole]);
        for w in cuts.windows(2) {
            let (a, b) = (way.there(w[0] as f64).round() as usize, way.there(w[1] as f64).round() as usize);
            let made = self.stroke(w[0]..w[1], b.min(whole).saturating_sub(a));
            out.left[a..a + made.len()].copy_from_slice(&made.left);
            out.right[a..a + made.len()].copy_from_slice(&made.right);
        }
        out
    }

    /// One stroke of the sound made `len` frames long.
    fn stroke(&self, r: std::ops::Range<usize>, len: usize) -> Sample {
        let own = self.trimmed(r.start, r.end);
        let n = own.len();
        if len == n || n == 0 || len == 0 {
            return own.trimmed(0, len);
        }
        let of = |secs: f32| ((self.rate * secs) as usize).max(1);
        let (keep, pass, end) = (of(STRUCK), of(PASS), of(YIELD));
        let mut out = own.trimmed(0, len);
        // Too short to ring, or squeezed to its stroke alone, it is only cut off or followed by quiet.
        if n > keep + 4 * pass && len > keep + 2 * pass {
            // The stretcher hears the stroke too, at its own pace, so what rings goes on from it.
            let hop = of(LOOK);
            let ring =
                own.reshaped(Stretch::new(2, 4 * hop, hop), &Way::new(&[(0, 0), (keep, keep), (n, len)], n), |_| 0.0);
            for side in [&mut out.left, &mut out.right] {
                side.resize(len, 0.0);
            }
            for i in 0..len.min(ring.len()).saturating_sub(keep) {
                // Both are the same sound here, so they are passed between on a straight line.
                let t = (i as f32 / pass as f32).min(1.0);
                let at = keep + i;
                let was = |x: &[f32]| if t < 1.0 { x.get(at).copied().unwrap_or(0.0) } else { 0.0 };
                (out.left[at], out.right[at]) =
                    (was(&own.left) * (1.0 - t) + ring.left[at] * t, was(&own.right) * (1.0 - t) + ring.right[at] * t);
            }
        }
        let long = out.len();
        let mut out = out.faded(0, end.min(long));
        for side in [&mut out.left, &mut out.right] {
            side.resize(len, 0.0);
        }
        out
    }

    /// The sound as long as it was, every frame moved by the semitones `by` gives for it.
    pub fn retuned(&self, by: impl Fn(usize) -> f32) -> Sample {
        let hop = (self.rate * LOOK).round().max(16.0) as usize;
        self.reshaped(Stretch::new(2, 4 * hop, hop), &Way::new(&[], self.len()), by)
    }

    fn reshaped(&self, mut st: Stretch, way: &Way, by: impl Fn(usize) -> f32) -> Sample {
        let n = self.len();
        if n == 0 {
            return self.clone();
        }
        // The stretcher is fed half a window ahead of what it plays, and is heard as much later. It starts on silence
        // before the sound, so the first frames are heard in full.
        let (lead, late) = (st.input_latency() as i64, st.output_latency());
        let keep = way.len().round() as usize;
        let feed = |st_from: i64, to: i64, buf: &mut Vec<f32>| {
            buf.clear();
            buf.extend((st_from..to).flat_map(|i| {
                let i = usize::try_from(i).ok().filter(|i| *i < n);
                i.map_or([0.0; 2], |i| [self.left[i], self.right[i]])
            }));
        };
        let mut input = Vec::new();
        feed(-lead, lead, &mut input);
        st.seek(&input, 1.0);
        let mut fed = lead;
        let mut out = Sample::stereo(self.rate, Vec::with_capacity(keep + PART), Vec::with_capacity(keep + PART));
        let mut part = [0.0; 2 * PART];
        for k in 0..(keep + late).div_ceil(PART) {
            let heard = way.back((k * PART) as f64);
            let to = way.back(((k + 1) * PART) as f64).round() as i64 + lead;
            feed(fed, to.max(fed), &mut input);
            fed = to.max(fed);
            st.set_transpose_factor_semitones(by((heard.max(0.0) as usize).min(n - 1)).clamp(-36.0, 36.0), None);
            st.process(&input, &mut part);
            for f in part.as_chunks::<2>().0.iter().skip(late.saturating_sub(k * PART)) {
                out.left.push(f[0]);
                out.right.push(f[1]);
            }
        }
        out.left.truncate(keep);
        out.right.truncate(keep);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const RATE: f32 = 48_000.0;

    fn tone(hz: f32, n: usize) -> Sample {
        Sample::mono(RATE, (0..n).map(|i| (i as f32 * hz * TAU / RATE).sin() * 0.5).collect())
    }

    /// The loudest frame between two.
    fn top(s: &Sample, from: usize, to: usize) -> usize {
        (from..to).max_by(|&a, &b| s.left[a].abs().total_cmp(&s.left[b].abs())).unwrap()
    }

    #[test]
    fn a_way_goes_through_its_pins_and_leaves_out_what_is_out_of_order() {
        let w = Way::new(&[(100, 150), (90, 160), (200, 200)], 300);
        assert_eq!(w.pins, [(0.0, 0.0), (100.0, 150.0), (200.0, 200.0), (300.0, 300.0)]);
        assert_eq!((w.back(75.0), w.back(175.0), w.back(250.0), w.len()), (50.0, 150.0, 250.0, 300.0));
        assert_eq!(Way::new(&[], 10).pins, [(0.0, 0.0), (10.0, 10.0)]);
        // Nothing starts before the sound does.
        assert_eq!(Way::new(&[(0, 20), (50, 70)], 60).pins, [(0.0, 0.0), (50.0, 50.0), (60.0, 60.0)]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn hits_land_where_their_pins_are_put_and_the_rest_moves_with_them() {
        let mut x = vec![0.0; 96_000];
        for at in [12_000usize, 40_000, 70_000] {
            for i in 0..600 {
                x[at + i] = (i as f32 * 0.4).sin() * (-(i as f32) / 120.0).exp();
            }
        }
        let s = Sample::mono(RATE, x);
        let out = s.warped(&[(12_000, 12_000), (40_000, 48_000), (70_000, 72_000)]);
        assert_eq!(out.len(), 98_000);
        for (want, from) in [(12_000, 4_000), (48_000, 30_000), (72_000, 60_000)] {
            let got = top(&out, from, from + 26_000);
            assert!(got.abs_diff(want) < 1_000, "{got} for {want}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_struck_sound_keeps_its_strokes_to_the_sample_at_any_length() {
        let hits = [6_000usize, 30_000, 54_000];
        let mut x = vec![0.0; 78_000];
        for at in hits {
            for i in 0..20_000 {
                x[at + i] = (i as f32 * 0.02).sin() * 0.7 * (-(i as f32) / 6_000.0).exp();
            }
        }
        let s = Sample::mono(RATE, x);
        for ratio in [0.6, 1.0, 1.8] {
            let long = (78_000.0 * ratio) as usize;
            let out = s.struck(&[(0, 0), (78_000, long)], &hits);
            assert_eq!(out.len(), long);
            for at in hits {
                let to = (at as f64 * ratio).round() as usize;
                assert_eq!(out.left[to..to + 1_500], s.left[at..at + 1_500], "{ratio}: the stroke at {at}");
                assert!(out.left[to - 90..to - 2].iter().all(|v| v.abs() < 0.03), "{ratio}: quiet before {at}");
            }
            // What rings is there for as long as the stroke now is, with no jump where it takes over.
            let from = (hits[1] as f64 * ratio) as usize;
            let jump = out.left[from + 1_500..from + 6_000].windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
            assert!(jump < 0.03, "{ratio}: {jump}");
        }
        assert_eq!(s.struck(&[], &hits), s, "left in place, it is the same");
        // Far longer than its strokes are, each still rings until the next.
        let out = s.struck(&[(0, 0), (78_000, 780_000)], &hits);
        assert_eq!(out.len(), 780_000);
        assert!(out.left[60_000 + 20_000..60_000 + 60_000].iter().any(|v| v.abs() > 0.1));
        assert_eq!(s.struck(&[(0, 0), (78_000, 7_000)], &hits).len(), 7_000);
        assert_eq!(s.struck(&[(0, 0), (78_000, 40_000)], &[]).len(), 40_000);
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn time_moves_without_the_pitch_and_pitch_without_the_time() {
        let s = tone(440.0, 96_000);
        let slow = s.warped(&[(0, 0), (48_000, 72_000)]);
        for (from, to) in [(10_000, 60_000), (80_000, 110_000)] {
            let key = crate::pitch::note(&slow, from, to).unwrap();
            assert!((key - 69.0).abs() < 0.1, "{key}");
        }
        let up = s.retuned(|i| if i < 48_000 { 0.0 } else { 3.0 });
        assert_eq!(up.len(), s.len());
        let keys = [(5_000, 42_000), (54_000, 90_000)].map(|(a, b)| crate::pitch::note(&up, a, b).unwrap());
        assert!((keys[0] - 69.0).abs() < 0.1 && (keys[1] - 72.0).abs() < 0.1, "{keys:?}");
        let level = |s: &Sample| (s.left[20_000..90_000].iter().map(|x| x * x).sum::<f32>() / 70_000.0).sqrt();
        assert!((level(&up) / level(&s) - 1.0).abs() < 0.1, "as loud: {} {}", level(&up), level(&s));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn nothing_and_next_to_nothing_come_through() {
        assert!(Sample::mono(RATE, Vec::new()).warped(&[(0, 10)]).is_empty());
        assert_eq!(tone(440.0, 1).warped(&[(0, 0)]).len(), 1);
        assert_eq!(tone(440.0, 50).retuned(|_| 1.0).len(), 50);
    }
}
