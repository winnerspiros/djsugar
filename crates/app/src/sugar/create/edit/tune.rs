//! A tune's notes moved to other keys, all in one pass of the studio's stretcher, so no seam is heard.

use djsugar_studio::warp::{Kind, Warp};
use djsugar_studio::{Sample, pitch};

/// A note's frames, the key it is sung at (cents after the point) and how far it is moved, in semitones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shift {
    pub from: usize,
    pub to: usize,
    pub key: f32,
    pub by: f32,
}

/// Seconds a note glides to its new key out of the one before.
const GLIDE: f32 = 0.03;
/// Seconds between two looks at a note that wavers, the looks one is evened with on each side, and the semitones it
/// may waver: further off, something else was heard.
const LOOK: f32 = 0.01;
const RAMP: usize = 2;
const WAVER: f32 = 3.0;

/// How far each look (every `hop` frames of the note) at `n` is off its key, and the frame it is at.
fn wavers(n: &Shift, line: &[Option<f32>], hop: usize) -> Vec<(usize, f32)> {
    let mut off = 0.0;
    let looks = n.from.div_ceil(hop)..n.to.div_ceil(hop).min(line.len());
    let raw: Vec<(usize, f32)> = looks
        .map(|i| {
            // Where no pitch is heard, as in a consonant, it goes on as it was.
            off = line[i].map(|k| k - n.key).filter(|o| o.abs() < WAVER).unwrap_or(off);
            (i * hop, off)
        })
        .collect();
    let even = |i: usize| {
        let near = &raw[i.saturating_sub(RAMP)..(i + RAMP + 1).min(raw.len())];
        near.iter().map(|o| o.1).sum::<f32>() / near.len() as f32
    };
    raw.iter().enumerate().map(|(i, o)| (o.0, even(i))).collect()
}

/// `s` with each of `notes` on its new key, `steady` (0 to 1) of its wavering taken out, and all between them as it
/// was.
pub fn tuned(s: &Sample, notes: &[Shift], steady: f32, vowels: bool) -> Sample {
    let hop = ((LOOK * s.rate) as usize).max(1);
    let line = if steady > 0.0 { pitch::contour(s, hop) } else { Vec::new() };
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
        let begun = pitch.last().map_or(from, |p| p.0);
        let looks = wavers(n, &line, hop).into_iter().map(|(at, off)| (at as f64, n.by - off * steady));
        pitch.extend(looks.filter(|(at, _)| *at > begun && *at < n.to as f64));
        pitch.extend([(n.to as f64, n.by), (n.to as f64 + 1.0, 0.0)]);
    }
    let map = vec![(0.0, 0.0), (s.len() as f64, s.len() as f64)];
    Warp { kind: Kind::Voice, map, pitch, vowels: vowels.then_some(0.0) }.run(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn tone(hz: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| (i as f32 * hz * std::f32::consts::TAU / RATE).sin() * 0.4).collect()
    }

    /// Waves a second in `x`, by its crossings.
    fn pitch(x: &[f32]) -> f32 {
        let up = x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        up as f32 * RATE / x.len() as f32
    }

    #[test]
    fn a_note_is_moved_and_the_ones_beside_it_stay() {
        let mut x = tone(220.0, 24_000);
        x.extend(tone(330.0, 24_000));
        x.extend(tone(220.0, 24_000));
        let s = Sample::mono(RATE, x);
        for vowels in [false, true] {
            let out = tuned(&s, &[Shift { from: 24_000, to: 48_000, key: 64.0, by: 2.0 }], 0.0, vowels);
            assert!(out.len().abs_diff(s.len()) <= 1);
            let at = |a: usize| pitch(&out.left[a..a + 14_400]);
            assert!((at(5_000) - 220.0).abs() < 3.0 && (at(53_000) - 220.0).abs() < 3.0);
            assert!((at(29_000) - 330.0 * 2f32.powf(2.0 / 12.0)).abs() < 4.0, "{}", at(29_000));
        }
    }

    #[test]
    fn steadied_a_wavering_note_holds_still_on_its_key() {
        let mut turn = 0.0f32;
        let x = (0..96_000).map(|i| {
            let key = 60.0 + 0.4 * (i as f32 * 5.0 * std::f32::consts::TAU / RATE).sin();
            turn += 440.0 * ((key - 69.0) / 12.0).exp2() / RATE;
            (turn.fract() * std::f32::consts::TAU).sin() * 0.5
        });
        let s = Sample::mono(RATE, x.collect());
        let out = tuned(&s, &[Shift { from: 0, to: 96_000, key: 60.0, by: 2.0 }], 1.0, true);
        let line = |s: &Sample| -> Vec<f32> { pitch::contour(s, 480)[30..170].iter().flatten().copied().collect() };
        let sway = |x: &[f32]| x.iter().copied().fold(f32::MIN, f32::max) - x.iter().copied().fold(f32::MAX, f32::min);
        let (was, now) = (line(&s), line(&out));
        assert!(sway(&was) > 0.5 && sway(&now) < sway(&was) * 0.5, "{} to {}", sway(&was), sway(&now));
        let mean = now.iter().sum::<f32>() / now.len() as f32;
        assert!((mean - 62.0).abs() < 0.1, "{mean}");
    }
}
