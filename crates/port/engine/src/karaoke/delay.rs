//! The singer's delay: clicks are played, the microphone hears them back, and the lag that lines the heard
//! onsets up with the clicks best is the time between singing and the game hearing it, taken off each frame.

/// Clicks in a calibration, one every [`GAP`] seconds after a [`LEAD`] of silence.
pub const CLICKS: usize = 8;
pub const GAP: f64 = 0.5;
pub const LEAD: f64 = 0.5;
/// The longest delay looked for, in seconds.
const LONGEST: f64 = 0.6;

/// The calibration's clicks at `rate`: short bursts of a 1 kHz tone.
pub fn clicks(rate: u32) -> Vec<f32> {
    let total = ((LEAD + GAP * CLICKS as f64 + LONGEST) * f64::from(rate)) as usize;
    let mut out = vec![0.0; total];
    let burst = (0.02 * f64::from(rate)) as usize;
    for c in 0..CLICKS {
        let at = ((LEAD + GAP * c as f64) * f64::from(rate)) as usize;
        for (i, s) in out[at..at + burst].iter_mut().enumerate() {
            let fade = 1.0 - i as f32 / burst as f32;
            *s = 0.8 * fade * (std::f32::consts::TAU * 1_000.0 * i as f32 / rate as f32).sin();
        }
    }
    out
}

/// The delay in seconds from what the microphone heard while [`clicks`] played (same rate, from the same
/// start), or `None` when no clicks came through.
pub fn measure(heard: &[f32], rate: u32) -> Option<f64> {
    // The level in 1 ms steps, then how much it rises into each next step.
    let step = (rate / 1_000).max(1) as usize;
    let level: Vec<f32> = heard.chunks(step).map(|c| c.iter().map(|x| x.abs()).fold(0.0, f32::max)).collect();
    let rise: Vec<f32> = level.windows(2).map(|w| (w[1] - w[0]).max(0.0)).collect();
    let loudest = rise.iter().copied().fold(0.0, f32::max);
    if loudest < 0.01 {
        return None;
    }
    let lead = (LEAD * 1_000.0) as usize;
    let gap = (GAP * 1_000.0) as usize;
    let (mut best, mut best_lag) = (0.0f32, 0usize);
    for lag in 0..(LONGEST * 1_000.0) as usize {
        let sum: f32 = (0..CLICKS).filter_map(|c| rise.get(lead + gap * c + lag)).sum();
        if sum > best {
            (best, best_lag) = (sum, lag);
        }
    }
    // At least half the clicks must have been heard.
    (best >= loudest * CLICKS as f32 * 0.25).then(|| (best_lag + 1) as f64 / 1_000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delayed_quieter_copy_gives_its_delay() {
        let rate = 48_000;
        let played = clicks(rate);
        let lag = (0.137 * f64::from(rate)) as usize;
        let mut heard = vec![0.0; played.len()];
        let mut seed = 9u32;
        for (i, h) in heard.iter_mut().enumerate() {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = ((seed >> 9) as f32 / (1u32 << 23) as f32 - 0.5) * 0.02;
            *h = noise + if i >= lag { played[i - lag] * 0.3 } else { 0.0 };
        }
        let got = measure(&heard, rate).expect("heard");
        assert!((got - 0.137).abs() < 0.003, "{got}");
        assert!(measure(&vec![0.0; played.len()], rate).is_none());
    }
}
