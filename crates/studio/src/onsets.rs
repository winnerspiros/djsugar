//! Finds the hits in a sound (drums, notes, syllables) and cuts it at them: the level's rise in five bands,
//! each hit moved to where its attack begins, on a zero crossing.

use crate::dsp::{Biquad, Shape};
use crate::sample::Sample;

/// The bands' upper edges in Hz; the last goes on to the top.
const EDGES: [f32; 4] = [160.0, 640.0, 2500.0, 7000.0];
const BANDS: usize = EDGES.len() + 1;
/// Seconds a step of the level is.
const HOP: f32 = 0.0025;
/// Steps the level before and from a hit are taken over.
const BEFORE: usize = 6;
const FROM: usize = 3;
/// The least time between two hits, in seconds.
const GAP: f32 = 0.045;
/// How far below the loudest a band's level still counts, as its share of the power.
const FLOOR: f32 = 1e-5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// The frame it starts at.
    pub at: usize,
    /// How clear it is, from how far the level rises and how loud it gets: 1 is the clearest in the sound.
    pub clear: f32,
}

/// The hits of a sound, found once; how many are taken is chosen as often as wanted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Onsets {
    hits: Vec<Hit>,
    len: usize,
}

/// Each step's level in each band, on a logarithmic scale from the floor up.
fn levels(s: &Sample, hop: usize) -> Vec<[f32; BANDS]> {
    let mut split = [Biquad::default(); BANDS];
    for (k, f) in split.iter_mut().enumerate() {
        match k {
            0 => f.set(Shape::LowPass, EDGES[0], 0.7, 0.0, s.rate),
            _ if k == BANDS - 1 => f.set(Shape::HighPass, EDGES[k - 1], 0.7, 0.0, s.rate),
            _ => {
                let (lo, hi) = (EDGES[k - 1], EDGES[k]);
                let middle = (lo * hi).sqrt();
                f.set(Shape::BandPass, middle, middle / (hi - lo), 0.0, s.rate);
            }
        }
    }
    let mut out: Vec<[f32; BANDS]> = s
        .left
        .chunks_exact(hop)
        .zip(s.right.chunks_exact(hop))
        .map(|(l, r)| {
            let mut power = [0.0f32; BANDS];
            for (l, r) in l.iter().zip(r) {
                let x = (l + r) * 0.5;
                for (p, f) in power.iter_mut().zip(&mut split) {
                    *p += f.run(0, x).powi(2);
                }
            }
            power
        })
        .collect();
    let top = out.iter().flatten().copied().fold(0.0f32, f32::max).max(1e-12);
    for p in out.iter_mut().flatten() {
        *p = (1.0 + *p / (top * FLOOR)).log10();
    }
    out
}

impl Onsets {
    pub fn find(s: &Sample) -> Self {
        let hop = ((s.rate * HOP) as usize).max(8);
        let level = levels(s, hop);
        let n = level.len();
        let mean = |band: usize, from: usize, to: usize| {
            level[from..to].iter().map(|l| l[band]).sum::<f32>() / (to - from).max(1) as f32
        };
        // Before the sound there is silence, so one that starts at once rises too.
        let rise: Vec<f32> = (0..n)
            .map(|h| {
                (0..BANDS)
                    .map(|b| {
                        let before = if h == 0 { 0.0 } else { mean(b, h.saturating_sub(BEFORE), h) };
                        (mean(b, h, (h + FROM).min(n)) - before).max(0.0)
                    })
                    .sum()
            })
            .collect();
        let gap = ((GAP / HOP) as usize).max(1);
        let around = (0.3 / HOP) as usize;
        let most = rise.iter().copied().fold(0.0f32, f32::max).max(1e-6);
        let mut hits: Vec<Hit> = Vec::new();
        // The mean rise about each step, kept as the window slides.
        let mut total: f32 = rise.iter().take(around).sum();
        for h in 0..n {
            if h + around < n {
                total += rise[h + around];
            }
            if h > around {
                total -= rise[h - around - 1];
            }
            let width = (h + around + 1).min(n) - h.saturating_sub(around);
            let near = &rise[h.saturating_sub(gap)..(h + gap).min(n)];
            let top = near.iter().copied().fold(0.0f32, f32::max);
            let own = rise[h];
            if own <= 0.0 || own < top || own < 1.6 * total / width as f32 || own < 0.04 * most {
                continue;
            }
            let (at, peak) = attack(s, h * hop, hop);
            // Two steps as high as each other are one hit.
            if hits.last().is_some_and(|last| at < last.at + gap * hop) {
                continue;
            }
            hits.push(Hit { at, clear: own * peak.powf(0.3) });
        }
        let top = hits.iter().map(|h| h.clear).fold(1e-6f32, f32::max);
        hits.iter_mut().for_each(|h| h.clear /= top);
        Self { hits, len: s.len() }
    }

    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }

    /// How clear a hit must be at `sense` (0 the clearest hits only, 1 all of them).
    fn least(sense: f32) -> f32 {
        0.5 * (1.0 - sense.clamp(0.0, 1.0)).powf(1.5) + 0.04
    }

    /// The frames of the hits taken at `sense`.
    pub fn at(&self, sense: f32) -> Vec<usize> {
        let least = Self::least(sense);
        self.hits.iter().filter(|h| h.clear >= least).map(|h| h.at).collect()
    }

    /// The clearest `n` hits, in the order they come.
    pub fn clearest(&self, n: usize) -> Vec<usize> {
        let mut by: Vec<&Hit> = self.hits.iter().collect();
        by.sort_by(|a, b| b.clear.total_cmp(&a.clear));
        let mut at: Vec<usize> = by.iter().take(n).map(|h| h.at).collect();
        at.sort_unstable();
        at
    }

    /// The sound cut at the hits taken at `sense`; what comes before the first is a slice of its own.
    pub fn slices(&self, sense: f32) -> Vec<(usize, usize)> {
        cut(&self.at(sense), self.len, self.len / 1000)
    }
}

/// Where the attack of a hit heard about frame `at` begins: before its loudest moment, where the level first
/// comes near it, then back to the last zero crossing. Also its loudest sample.
fn attack(s: &Sample, at: usize, hop: usize) -> (usize, f32) {
    let mix = |i: usize| s.left[i] + s.right[i];
    let from = at.saturating_sub(2 * hop);
    let to = (at + 4 * hop).min(s.len());
    let peak = (from..to).map(|i| mix(i).abs()).fold(0.0f32, f32::max);
    let before = (at.saturating_sub(6 * hop)..from).map(|i| mix(i).abs()).fold(0.0f32, f32::max);
    let start = (from..to).find(|&i| mix(i).abs() > before + 0.15 * (peak - before).max(0.0)).unwrap_or(at);
    (crossing(s, start, hop), peak)
}

/// The last frame up to `within` before `at` where the sound crosses zero (or is silent), else `at`.
pub fn crossing(s: &Sample, at: usize, within: usize) -> usize {
    let mix = |i: usize| s.left[i] + s.right[i];
    let at = at.min(s.len().saturating_sub(1));
    (at.saturating_sub(within).max(1)..=at).rev().find(|&i| mix(i - 1) * mix(i) <= 0.0).unwrap_or(at)
}

/// The ranges between `starts` in a sound `len` long. Closer than `least` to the sound's start, the first cut is
/// the start itself.
pub fn cut(starts: &[usize], len: usize, least: usize) -> Vec<(usize, usize)> {
    let mut at: Vec<usize> = starts.iter().copied().filter(|&a| a > least && a < len).collect();
    at.push(0);
    at.sort_unstable();
    at.dedup();
    at.iter().enumerate().map(|(i, &a)| (a, at.get(i + 1).copied().unwrap_or(len))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::Noise;

    /// Bursts of noise and tone at `at` (frames, level) over a bed of quiet noise.
    fn beat(at: &[(usize, f32)], len: usize) -> Sample {
        let (mut noise, mut bed) = (Noise::default(), Noise::default());
        let mut d: Vec<f32> = (0..len).map(|_| bed.white() * 0.002).collect();
        for (k, &(a, level)) in at.iter().enumerate() {
            for i in 0..12_000.min(len - a) {
                let fall = (-(i as f32) / 2500.0).exp() * level;
                let tone = (i as f32 * if k % 2 == 0 { 0.008 } else { 0.03 }).sin();
                d[a + i] += fall * if k % 3 == 0 { tone } else { noise.white() };
            }
        }
        Sample::mono(48_000.0, d)
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_hit_is_found_where_its_attack_begins() {
        let at = [(0, 0.9), (12_000, 0.5), (24_000, 0.8), (30_000, 0.4), (36_000, 0.9), (60_000, 0.7), (72_000, 0.6)];
        let on = Onsets::find(&beat(&at, 96_000));
        let got = on.at(0.8);
        assert_eq!(got.len(), at.len(), "{:?}", on.hits());
        for (g, w) in got.iter().zip(&at) {
            assert!(g.abs_diff(w.0) < 150, "{g} against {}", w.0);
        }
        let slices = on.slices(0.8);
        assert_eq!((slices.len(), slices[0].0, slices[6].1), (7, 0, 96_000));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_lower_sense_keeps_the_clearest_hits() {
        let on = Onsets::find(&beat(&[(6000, 0.9), (20_000, 0.02), (40_000, 0.9)], 60_000));
        let (few, all) = (on.at(0.0), on.at(1.0));
        assert!(few.len() < all.len() && all.len() >= 3, "{:?}", on.hits());
        assert_eq!(on.clearest(2).len(), 2);
        assert!(on.clearest(2).iter().all(|c| few.contains(c)));
    }

    #[test]
    fn silence_and_a_steady_tone_have_no_hits_inside() {
        assert!(Onsets::find(&Sample::mono(48_000.0, vec![0.0; 9600])).hits().is_empty());
        let tone = Sample::mono(48_000.0, (0..9600).map(|i| (i as f32 * 0.05).sin()).collect());
        assert!(Onsets::find(&tone).at(1.0).iter().all(|&a| a < 200), "{:?}", Onsets::find(&tone));
        assert!(Onsets::find(&Sample::mono(48_000.0, Vec::new())).slices(0.5) == [(0, 0)]);
    }

    #[test]
    fn cuts_share_the_whole_sound() {
        assert_eq!(cut(&[300, 100, 300, 5000], 1000, 10), [(0, 100), (100, 300), (300, 1000)]);
        assert_eq!(cut(&[4, 500], 1000, 10), [(0, 500), (500, 1000)]);
    }
}
