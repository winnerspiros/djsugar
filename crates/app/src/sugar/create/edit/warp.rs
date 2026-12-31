//! Time and pitch bent inside a sound: its hits pulled to other places, its notes to other keys, all in one pass of
//! the studio's stretcher, so no seam is heard.

use djsugar_studio::Sample;
use djsugar_studio::warp::{Kind, Warp};

use super::whence::Moved;

/// A place in the sound and where it goes, in frames.
pub type Pull = (usize, usize);

/// A note's frames and how far it is moved, in semitones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shift {
    pub from: usize,
    pub to: usize,
    pub by: f32,
}

/// Seconds a note glides to its new key out of the one before.
const GLIDE: f32 = 0.03;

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

/// Where what lies between the places of `pulls` goes in a sound of `n` frames made `end` long.
pub fn moved(n: usize, end: usize, pulls: &[Pull]) -> Vec<Moved> {
    let all = ordered(n, end, pulls);
    all.windows(2).map(|w| Moved { was: w[0].0..w[1].0, now: w[0].1..w[1].1, back: false }).collect()
}

/// `s` made `end` frames long with each of `pulls` in its new place.
pub fn pulled(s: &Sample, end: usize, pulls: &[Pull], kind: Kind) -> Sample {
    let map = ordered(s.len(), end, pulls).into_iter().map(|(a, b)| (a as f64, b as f64)).collect();
    Warp { kind, map, pitch: Vec::new(), vowels: None }.run(s)
}

/// `s` with each of `notes` on its new key and all between them as it was.
pub fn tuned(s: &Sample, notes: &[Shift], vowels: bool) -> Sample {
    let glide = f64::from(GLIDE * s.rate);
    let mut pitch: Vec<(f64, f32)> = Vec::with_capacity(notes.len() * 4);
    for n in notes {
        let from = n.from as f64;
        match pitch.last().copied() {
            // Joined to the note before, it glides from that one's key.
            Some((at, _)) if at + glide >= from => {
                pitch.pop();
                pitch.push((from + glide.min((n.to - n.from) as f64 * 0.5), n.by));
            }
            _ => pitch.extend([(from - 1.0, 0.0), (from, n.by)]),
        }
        pitch.extend([(n.to as f64, n.by), (n.to as f64 + 1.0, 0.0)]);
    }
    let map = vec![(0.0, 0.0), (s.len() as f64, s.len() as f64)];
    Warp { kind: Kind::Voice, map, pitch, vowels: vowels.then_some(0.0) }.run(s)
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
        for kind in [Kind::Drums, Kind::Music] {
            let out = pulled(&s, 48_000, &pulls, kind);
            assert!(out.len().abs_diff(48_000) <= 1);
            for (_, to) in pulls {
                let near = |a: usize, b: usize| out.left[a..b].iter().fold(0.0f32, |m, x| m.max(x.abs()));
                assert!(near(to - 200, to + 600) > 3.0 * near(to - 2_600, to - 1_400), "{kind:?}: a hit at {to}");
            }
        }
    }

    #[test]
    fn a_part_ends_where_its_hits_were_pulled_to() {
        let moved = moved(1_000, 2_000, &[(250, 800), (500, 1_000)]);
        let at: Vec<_> = moved.iter().map(|m| (m.was.clone(), m.now.clone())).collect();
        assert_eq!(at, [(0..250, 0..800), (250..500, 800..1_000), (500..1_000, 1_000..2_000)]);
    }

    #[test]
    fn a_note_is_moved_and_the_ones_beside_it_stay() {
        let mut x = tone(220.0, 24_000);
        x.extend(tone(330.0, 24_000));
        x.extend(tone(220.0, 24_000));
        let s = Sample::mono(RATE, x);
        for vowels in [false, true] {
            let out = tuned(&s, &[Shift { from: 24_000, to: 48_000, by: 2.0 }], vowels);
            assert!(out.len().abs_diff(s.len()) <= 1);
            let at = |a: usize| pitch(&out.left[a..a + 14_400]);
            assert!((at(5_000) - 220.0).abs() < 3.0 && (at(53_000) - 220.0).abs() < 3.0);
            assert!((at(29_000) - 330.0 * 2f32.powf(2.0 / 12.0)).abs() < 4.0, "{}", at(29_000));
        }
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
