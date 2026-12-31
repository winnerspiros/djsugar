//! Mending in the spectrum: a cough, a ring or a chair in a box of time and pitch lowered to what is heard either
//! side of it, and the echo of a room taken out from under what is said in it.

use std::ops::Range;

use djsugar_studio::Sample;

use super::spectrum::{rework, sides, window};

/// Seconds of sound either side of a box that tell what belongs in it.
pub(super) const BESIDE: f32 = 0.35;

/// The mean power by bin of `x`'s windows that lie wholly in `r`; none when there is no room for one.
fn power(x: &[f32], n: usize, r: Range<usize>) -> Option<Vec<f32>> {
    let (mut sum, mut count) = (vec![0.0f32; n / 2 + 1], 0.0f32);
    let half = (n / 2) as isize;
    rework(x.get(r.clone())?, n, |at, spec| {
        if at >= half && at + half <= r.len() as isize {
            count += 1.0;
            sum.iter_mut().zip(spec).for_each(|(s, c)| *s += c.norm_sqr());
        }
    });
    sum.iter_mut().for_each(|s| *s /= count.max(1.0));
    (count > 0.0).then_some(sum)
}

/// `s` between `lead` and `after` frames from its ends with the pitches `lo..hi` (in Hz) no louder than the sound
/// before and after is there, passing from the one to the other. None without sound on either side to go by.
pub fn heal(s: &Sample, (lead, after): (usize, usize), (lo, hi): (f32, f32)) -> Option<Sample> {
    let n = window(s.rate);
    let end = s.len() - after;
    let beside = |x: &[f32]| (power(x, n, 0..lead), power(x, n, end..x.len()));
    if lead < n && after < n {
        return None;
    }
    let bin = s.rate / n as f32;
    let (first, last) = ((lo / bin).floor() as usize, (hi / bin).ceil() as usize);
    Some(sides(s, |x, _| {
        let (before, behind) = match beside(x) {
            (Some(a), Some(b)) => (a, b),
            (Some(a), None) | (None, Some(a)) => (a.clone(), a),
            (None, None) => return x.to_vec(),
        };
        rework(x, n, |at, spec| {
            let t = (at - lead as isize) as f32 / (end - lead).max(1) as f32;
            // A window half over an edge is lowered by half as much there.
            let edge = (n / 2) as f32 / (end - lead).max(1) as f32;
            let inside = ((t + edge) / edge).min((1.0 + edge - t) / edge).clamp(0.0, 1.0);
            if inside <= 0.0 {
                return;
            }
            let t = t.clamp(0.0, 1.0);
            for (k, c) in spec.iter_mut().enumerate().take(last + 1).skip(first) {
                let want = before[k] + (behind[k] - before[k]) * t;
                let gain = (want / c.norm_sqr().max(1e-20)).sqrt().min(1.0);
                *c *= 1.0 + (gain - 1.0) * inside;
            }
        })
    }))
}

/// A room is taken to fall by 60 dB in this long, and its echo to be apart from the sound itself after so long.
const FALLS: f32 = 0.6;
const APART: f32 = 0.05;
/// The least that is left of any pitch, so the quiet between words is not a hole.
const LEFT: f32 = 0.08;

/// `s` with the echo of the room it was made in lowered by `share` (0 to 1): what is no louder than a moment ago's
/// sound dying away is the room, not the voice.
pub fn dry(s: &Sample, share: f32) -> Sample {
    let n = window(s.rate);
    let hop = (n / 4) as f32 / s.rate;
    let late = (APART / hop).ceil().max(1.0) as usize;
    let fallen = 10f32.powf(-6.0 * late as f32 * hop / FALLS);
    let share = share.clamp(0.0, 1.0);
    sides(s, |x, _| {
        let bins = n / 2 + 1;
        // Each pitch's level, evened a little, for the last few looks round and round.
        let mut past = vec![0.0f32; bins * (late + 1)];
        let mut gains = vec![1.0f32; bins];
        let mut look = 0;
        rework(x, n, |_, spec| {
            let (now, then) = (look % (late + 1), (look + 1) % (late + 1));
            let before = (look + late) % (late + 1);
            for (k, c) in spec.iter_mut().enumerate() {
                let own = c.norm_sqr();
                past[now * bins + k] = 0.5 * own + 0.5 * past[before * bins + k];
                let room = past[then * bins + k] * fallen * 1.5;
                let want = (1.0 - share * room / own.max(1e-20)).max(0.0).sqrt().max(1.0 - share * (1.0 - LEFT));
                // Opened at once, shut over a few looks, so words begin whole and nothing flutters.
                gains[k] = if want > gains[k] { want } else { gains[k] + (want - gains[k]) * 0.6 };
                *c *= gains[k];
            }
            look += 1;
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const RATE: f32 = 48_000.0;

    fn level(x: &[f32]) -> f32 {
        10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).max(1e-12).log10()
    }

    #[test]
    fn a_ring_in_a_box_goes_and_the_tone_through_it_stays() {
        let tone = |hz: f32, i: usize| (i as f32 * hz * TAU / RATE).sin() * 0.3;
        let clean: Vec<f32> = (0..96_000).map(|i| tone(300.0, i)).collect();
        let mut x = clean.clone();
        (40_000..56_000).for_each(|i| x[i] += tone(2_500.0, i));
        let s = Sample::mono(RATE, x);
        // The box's own margins: from 38 000 to 58 000, with sound either side.
        let out = heal(&s, (38_000, 38_000), (100.0, 5_000.0)).unwrap();
        let off: Vec<f32> = out.left[42_000..54_000].iter().zip(&clean[42_000..54_000]).map(|(a, b)| a - b).collect();
        assert!(level(&off) < -45.0, "{} dB of it left", level(&off));
        assert!((level(&out.left[42_000..54_000]) - level(&clean[42_000..54_000])).abs() < 0.3);
        assert!(heal(&s, (0, 0), (100.0, 5_000.0)).is_none(), "nothing beside it to go by");
    }

    #[test]
    fn a_rooms_tail_is_lowered_and_the_word_before_it_kept() {
        let mut noise = djsugar_studio::dsp::Noise::default();
        let mut turn = 0.0f32;
        // Half a second of voice, then its echo falling 60 dB in 0.6 s.
        let x: Vec<f32> = (0..72_000)
            .map(|i| {
                turn += 220.0 / RATE;
                let voice = (turn * TAU).sin() * 0.4 + noise.white() * 0.05;
                let t = (i as f32 - 24_000.0).max(0.0) / RATE;
                if i < 24_000 { voice } else { voice * 0.5 * 10f32.powf(-3.0 * t / FALLS) }
            })
            .collect();
        let s = Sample::mono(RATE, x);
        let out = dry(&s, 1.0);
        let fell = |r: Range<usize>| level(&s.left[r.clone()]) - level(&out.left[r]);
        assert!(fell(4_000..23_000) < 2.0, "the word: {} dB", fell(4_000..23_000));
        assert!(fell(30_000..45_000) > 8.0, "the room: {} dB", fell(30_000..45_000));
        assert!(dry(&s, 0.0).left.iter().zip(&s.left).all(|(a, b)| (a - b).abs() < 1e-4));
    }
}
