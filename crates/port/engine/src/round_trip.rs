//! Measures how long sound takes from the speakers back into an input (output latency + air + input latency), so what a looper or a recording takes from a microphone
//! lines up with the beat the DJ played to. A probe of white noise plays on the main output; what the input heard is cross-correlated with it, and the strongest peak
//! is the delay. Noise has one sharp correlation peak, so echoes and a quiet room still give one answer, and a weak peak means the input never heard the probe.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;

/// Seconds of noise the probe plays.
pub const PROBE_SECONDS: f64 = 0.25;
/// Seconds of input listened to after the probe starts: delays up to this
/// less the probe are found.
pub const LISTEN_SECONDS: f64 = 1.0;
/// Probe level: well below full scale, loud enough for a laptop microphone.
const LEVEL: f32 = 0.25;
/// How far above the correlation's typical size the peak must stand.
const CLEAR: f32 = 8.0;

/// The probe: the same noise every time, for `rate` frames per second.
pub fn probe(rate: u32) -> Vec<f32> {
    let mut seed = 0x9e37_79b9u32;
    (0..(PROBE_SECONDS * f64::from(rate)) as usize)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * LEVEL
        })
        .collect()
}

/// Seconds between one output's probe and the next's when several are timed at once.
pub const STAGGER_SECONDS: f64 = 0.15;
/// Seconds of input listened to for `n` outputs at once: Bluetooth's half second of delay fits after the last.
pub fn listen_seconds(n: usize) -> f64 {
    PROBE_SECONDS + STAGGER_SECONDS * n.saturating_sub(1) as f64 + 0.9
}

/// Output `k`'s probe when several are timed at once: noise of its own, kept to 300 Hz..6 kHz, which a phone
/// speaker plays and Bluetooth's codecs carry; so each is found in one recording of all of them.
pub fn probe_for(rate: u32, k: usize) -> Vec<f32> {
    let n = (PROBE_SECONDS * f64::from(rate)) as usize;
    let mut seed = 0x9e37_79b9u32 ^ (k as u32 + 1).wrapping_mul(0x85eb_ca6b);
    let mut v: Vec<Complex32> = (0..n.next_power_of_two())
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            Complex32::new(seed as f32 / u32::MAX as f32 * 2.0 - 1.0, 0.0)
        })
        .collect();
    let len = v.len();
    let mut planner = FftPlanner::<f32>::new();
    planner.plan_fft_forward(len).process(&mut v);
    let hz = |i: usize| i.min(len - i) as f64 * f64::from(rate) / len as f64;
    for (i, c) in v.iter_mut().enumerate() {
        if !(300.0..6_000.0).contains(&hz(i)) {
            *c = Complex32::default();
        }
    }
    planner.plan_fft_inverse(len).process(&mut v);
    let peak = v[..n].iter().map(|c| c.re.abs()).fold(1e-9, f32::max);
    // Faded in and out over 5 ms, so no click starts or ends it.
    let fade = (rate / 200) as usize;
    (0..n).map(|i| v[i].re / peak * LEVEL * (i.min(n - 1 - i) as f32 / fade as f32).min(1.0)).collect()
}

/// Where each of `probes` (output `k`'s started `k` staggers in) is heard in one recording of them all, in
/// frames from the start of the recording; `None` for one not clearly heard.
pub fn delays(probes: &[Vec<f32>], heard: &[f32], rate: u32) -> Vec<Option<f64>> {
    let step = (STAGGER_SECONDS * f64::from(rate)) as usize;
    probes.iter().enumerate().map(|(k, p)| delay_fine(p, heard.get(k * step..)?)).collect()
}

/// The delay in whole frames from `sent` to where it shows up in `heard`, or `None` if `heard` doesn't clearly
/// hold it: [`delay_fine`] rounded.
pub fn delay(sent: &[f32], heard: &[f32]) -> Option<usize> {
    delay_fine(sent, heard).map(|d| d.round() as usize)
}

/// The delay in frames, to a small part of one, from `sent` to where it shows up in `heard`, or `None` if
/// `heard` doesn't clearly hold it. Of peaks near the strongest, the first: the direct sound, not a louder echo
/// off a wall. A parabola through the peak and its neighbours places it between frames.
pub fn delay_fine(sent: &[f32], heard: &[f32]) -> Option<f64> {
    if sent.is_empty() || heard.len() < sent.len() {
        return None;
    }
    let n = (heard.len() + sent.len()).next_power_of_two();
    let mut planner = FftPlanner::<f32>::new();
    let (fwd, inv) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(n));
    let spectrum = |x: &[f32]| {
        let mut v: Vec<Complex32> = x.iter().map(|&s| Complex32::new(s, 0.0)).collect();
        v.resize(n, Complex32::default());
        fwd.process(&mut v);
        v
    };
    let (s, mut h) = (spectrum(sent), spectrum(heard));
    for (h, s) in h.iter_mut().zip(&s) {
        *h *= s.conj();
    }
    inv.process(&mut h);
    let lags = &h[..=heard.len() - sent.len()];
    let (at, peak) = lags.iter().map(|c| c.re.abs()).enumerate().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let typical = lags.iter().map(|c| c.re.abs()).sum::<f32>() / lags.len() as f32;
    let mut first = lags[..at].iter().position(|c| c.re.abs() > peak * 0.6).unwrap_or(at);
    // That peak's top, not its rising edge.
    while first < at && lags[first + 1].re.abs() >= lags[first].re.abs() {
        first += 1;
    }
    if peak <= typical * CLEAR {
        return None;
    }
    // Signed, so a speaker wired the other way round peaks the same.
    let sign = lags[first].re.signum();
    let y = |i: usize| f64::from(lags.get(i).map_or(0.0, |c| c.re * sign));
    let (a, b, c) = (if first > 0 { y(first - 1) } else { y(first) }, y(first), y(first + 1));
    let bend = a - 2.0 * b + c;
    let off = if bend < 0.0 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };
    Some(first as f64 + off)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    /// What a microphone hears: the probe `late` frames in, at `gain`, with
    /// an echo and room noise.
    fn room(late: usize, gain: f32, noise: f32) -> Vec<f32> {
        let p = probe(RATE);
        let mut heard = vec![0.0; (LISTEN_SECONDS * f64::from(RATE)) as usize];
        for (i, s) in p.iter().enumerate() {
            heard[late + i] += s * gain;
            heard[late + 900 + i] += s * gain * 0.4;
        }
        let mut seed = 7u32;
        for h in &mut heard {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *h += (seed as f32 / u32::MAX as f32 - 0.5) * noise;
        }
        heard
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn finds_the_delay_through_echo_and_noise() {
        let p = probe(RATE);
        for late in [0, 64, 1_234, 9_600, 30_000] {
            assert_eq!(delay(&p, &room(late, 0.05, 0.02)), Some(late));
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn several_outputs_found_in_one_recording() {
        // A phone speaker, a USB card and three Bluetooth speakers, from 10 ms to 480 ms late, quieter by far.
        let delays_in = [480, 2_000, 9_600, 17_000, 23_040];
        let gains = [0.3, 0.2, 0.08, 0.05, 0.1];
        let probes: Vec<_> = (0..delays_in.len()).map(|k| probe_for(RATE, k)).collect();
        let step = (STAGGER_SECONDS * f64::from(RATE)) as usize;
        let mut heard = vec![0.0; (listen_seconds(delays_in.len()) * f64::from(RATE)) as usize];
        for (k, p) in probes.iter().enumerate() {
            for (i, s) in p.iter().enumerate() {
                heard[k * step + delays_in[k] + i] += s * gains[k];
                heard[k * step + delays_in[k] + 700 + i] += s * gains[k] * 0.5;
            }
        }
        let mut seed = 3u32;
        for h in &mut heard {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            *h += (seed as f32 / u32::MAX as f32 - 0.5) * 0.02;
        }
        let found: Vec<_> = delays(&probes, &heard, RATE).into_iter().map(|d| d.map(|d| d.round() as usize)).collect();
        assert_eq!(found, delays_in.map(Some).to_vec());
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_deaf_input_gives_no_answer() {
        assert_eq!(delay(&probe(RATE), &room(1000, 0.0, 0.02)), None);
        assert_eq!(delay(&probe(RATE), &[0.0; 100]), None);
    }

    /// `x` played `late` frames later, `late` any part of a frame: shifted in phase, so nothing is lost between
    /// frames.
    fn shifted(x: &[f32], late: f64, len: usize) -> Vec<f32> {
        let n = len.next_power_of_two();
        let mut v: Vec<Complex32> = x.iter().map(|&s| Complex32::new(s, 0.0)).collect();
        v.resize(n, Complex32::default());
        let mut planner = FftPlanner::<f32>::new();
        planner.plan_fft_forward(n).process(&mut v);
        for (i, c) in v.iter_mut().enumerate() {
            let k = if i <= n / 2 { i as f64 } else { i as f64 - n as f64 };
            let turn = -std::f64::consts::TAU * k * late / n as f64;
            *c *= Complex32::from_polar(1.0 / n as f32, turn as f32);
        }
        planner.plan_fft_inverse(n).process(&mut v);
        v[..len].iter().map(|c| c.re).collect()
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_delay_between_frames_is_found_to_a_hundredth_of_a_millisecond_through_echo_and_noise() {
        let p = probe_for(RATE, 0);
        let len = (LISTEN_SECONDS * f64::from(RATE)) as usize;
        let mut worst = 0.0f64;
        for late in [37.25, 1_234.5, 9_600.8, 21_001.33] {
            let direct = shifted(&p, late, len);
            let echo = shifted(&p, late + 811.4, len);
            let mut seed = 11u32;
            let heard: Vec<f32> = direct
                .iter()
                .zip(&echo)
                .map(|(d, e)| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    d * 0.05 + e * 0.04 + (seed as f32 / u32::MAX as f32 - 0.5) * 0.02
                })
                .collect();
            let found = delay_fine(&p, &heard).expect("heard");
            worst = worst.max((found - late).abs());
        }
        let ms = worst / f64::from(RATE) * 1000.0;
        assert!(ms < 0.01, "off by {ms:.4} ms");
    }
}
