//! What the ear lets pass: how loud the quantizer's noise may be along the spectrum of a block. The MP3 encoder
//! asks here too.

use crate::floor::bark;

/// A masker's reach: its level falls this fast toward lower and higher tones, in dB a critical band.
const DOWN: f32 = 27.0;
const UP: f32 = 11.0;
/// How far noise is held under a tone, which gains as much a band toward the top, and under noise, in dB.
const UNDER_TONE: f32 = 17.0;
const UNDER_TONE_RISE: f32 = 0.35;
const UNDER_NOISE: f32 = 9.0;
/// Decibels the mean of the logs lies under the log of the mean: for plain noise, and for a clear tone.
const FLAT: f32 = 5.5;
const PEAKED: f32 = 17.0;
/// The most the lines may stand over their step, in dB: what the largest code book can tell.
const REACH: f32 = 60.0;
/// The loudness full scale is taken to play at, in dB SPL.
const FULL_SCALE: f32 = 105.0;

#[derive(Debug)]
struct Band {
    from: usize,
    to: usize,
    /// How far noise stays under a tone and under noise here, and the noise a line may always have, in dB.
    under_tone: f32,
    under_noise: f32,
    quiet: f32,
}

/// How a spectrum's bands hide noise in themselves and in one another.
#[derive(Debug)]
pub struct Mask {
    bands: Vec<Band>,
    /// By band heard, then by band masking: the share of its power that masks.
    spread: Vec<Vec<f32>>,
}

/// What it takes for a tone at `hz` to be heard in silence, in dB SPL.
fn silence(hz: f32) -> f32 {
    let k = (hz / 1000.0).max(0.05);
    3.64 * k.powf(-0.8) - 6.5 * (-0.6 * (k - 3.3).powi(2)).exp() + 0.001 * k.powi(4)
}

/// The same for noise under noise at `band` critical bands: further in the bass, where roughness is heard, and less
/// at the very top.
fn under_noise(band: f32) -> f32 {
    let (deep, high) = (18.0 * (-(band / 8.5).powi(2)).exp(), 5.0 * ((band - 19.0) / 2.5).clamp(0.0, 1.0));
    UNDER_NOISE + deep - high
}

impl Mask {
    /// Bands between each two of `posts`, up to 64 of them, for the lines of a transform of sound at `rate`: scaled so
    /// that a tone's line is about as high as the tone.
    pub fn new(posts: &[usize], rate: u32) -> Mask {
        let lines = posts[posts.len() - 1] as f32;
        let hz = |line: f32| line * rate as f32 / 2.0 / lines;
        let bands: Vec<Band> = posts
            .windows(2)
            .map(|w| {
                let mid = hz(usize::midpoint(w[0], w[1]) as f32 + 0.5);
                Band {
                    from: w[0],
                    to: w[1],
                    under_tone: (UNDER_TONE + UNDER_TONE_RISE * bark(mid)).max(under_noise(bark(mid)) + 3.0),
                    under_noise: under_noise(bark(mid)),
                    quiet: (silence(mid) - FULL_SCALE).min(-70.0),
                }
            })
            .collect();
        let mid = |b: &Band| bark(hz((b.from + b.to) as f32 / 2.0));
        let spread = bands
            .iter()
            .map(|to| {
                let reach = |from: &Band| {
                    let d = mid(to) - mid(from);
                    10f32.powf(-0.1 * if d > 0.0 { UP * d } else { -DOWN * d })
                };
                bands.iter().map(reach).collect()
            })
            .collect();
        Mask { bands, spread }
    }

    /// For each band, in dB of full scale, the noise a line may have unheard and the band's loudest line.
    pub fn noise(&self, lines: &[f32]) -> impl Iterator<Item = (f32, f32)> {
        // Each band's power, already lowered to the noise it hides, and its loudest line.
        let mut hides = [0.0f32; 64];
        let mut loudest = [0.0f32; 64];
        for (i, b) in self.bands.iter().enumerate() {
            let n = (b.to - b.from) as f32;
            let (mut sum, mut log, mut top) = (0.0f32, 0.0f32, 0.0f32);
            for x in &lines[b.from..b.to] {
                let p = x * x + 1e-20;
                sum += p;
                log += p.log2();
                top = top.max(p);
            }
            let mean = sum / n;
            let gap = 10.0 * mean.log10() - log / n * std::f32::consts::LOG10_2 * 10.0;
            let tone = ((gap - FLAT) / (PEAKED - FLAT)).clamp(0.0, 1.0);
            let under = tone * b.under_tone + (1.0 - tone) * b.under_noise;
            hides[i] = mean * 10f32.powf(-0.1 * under);
            loudest[i] = 10.0 * top.log10();
        }
        self.bands.iter().zip(&self.spread).enumerate().map(move |(i, (band, spread))| {
            let p: f32 = spread.iter().zip(&hides).map(|(s, h)| s * h).sum();
            ((10.0 * p.log10()).max(band.quiet), loudest[i])
        })
    }

    /// The quantizer's step in dB at each post of a block of `lines`, all noise `finer` dB under what just passes.
    pub(crate) fn steps(&self, lines: &[f32], finer: f32, out: &mut Vec<f32>) {
        // Noise spread evenly over a step has a twelfth of its square. A post stands between two bands.
        let mut before = None;
        out.clear();
        for (noise, loudest) in self.noise(lines) {
            let step = (noise - finer + 10.8).max(loudest - REACH);
            out.push(before.map_or(step, |b| (b + step) / 2.0));
            before = Some(step);
        }
        out.extend(before);
    }
}

/// Stretches of sound that one is held against to tell whether it is sudden.
pub const PAST: usize = 6;

/// Whether something starts so suddenly that a long window would smear noise out ahead of it, in any stretch of `x`
/// of `N` samples past the first [`PAST`]. The first sample is the one before them all.
pub fn sudden<const N: usize>(x: &[f32]) -> bool {
    // What is new in each: the difference of neighbours leaves the bass out, which has no edges.
    let mut before = x[0];
    let power: Vec<f32> = x[1..]
        .as_chunks::<N>()
        .0
        .iter()
        .map(|s| s.iter().map(|v| (v - std::mem::replace(&mut before, *v)).powi(2)).sum())
        .collect();
    (PAST..power.len()).any(|i| power[i] > 10.0 * power[i - PAST..i].iter().sum::<f32>() / PAST as f32 + 1e-5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_is_sudden_wherever_it_falls_and_a_tone_is_not() {
        for at in 6 * 96..15 * 96 {
            let x: Vec<f32> = (0..=15 * 96).map(|i| if i > at { 0.5 } else { 0.0 }).collect();
            assert!(sudden::<96>(&x), "{at}");
        }
        let tone: Vec<f32> = (0..=15 * 96).map(|i| (i as f32 * 0.2).sin()).collect();
        assert!(!sudden::<96>(&tone));
    }
}
