//! How far a rebuild sounds from the real mix: log spectra at three resolutions compared band by band, as the mean
//! difference in dB over the bins either side holds above a floor.

use realfft::RealFftPlanner;

/// Bands as names and edges in Hz.
pub const BANDS: [(&str, f64, f64); 5] = [
    ("sub", 0.0, 120.0),
    ("low", 120.0, 400.0),
    ("mid", 400.0, 2_500.0),
    ("high", 2_500.0, 8_000.0),
    ("air", 8_000.0, f64::INFINITY),
];

/// Transform sizes: short for attacks and cuts, long for the bass's pitch.
const SIZES: [usize; 3] = [512, 2048, 8192];

/// Levels below this read as this, so silence against near silence counts as close.
const FLOOR_DB: f32 = -80.0;

/// Seconds a stretch of [`Distance::windows`] covers.
pub const WINDOW: f64 = 10.0;

#[derive(Debug)]
pub struct Distance {
    /// Mean dB difference per band of [`BANDS`], averaged over the sizes.
    pub bands: [f64; BANDS.len()],
    /// The same over every bin.
    pub all: f64,
    /// Over every bin, per [`WINDOW`] seconds, at the middle size.
    pub windows: Vec<f64>,
}

/// Sums of differences and counts, a band each, then the total.
#[derive(Clone, Copy, Default)]
struct Tally {
    sum: f64,
    bins: u64,
}

impl Tally {
    fn add(&mut self, d: f32) {
        self.sum += f64::from(d);
        self.bins += 1;
    }

    fn mean(self) -> f64 {
        if self.bins == 0 {
            0.0
        } else {
            self.sum / self.bins as f64
        }
    }
}

/// Mono sums of interleaved stereo.
pub fn mono(x: &[[f32; 2]]) -> Vec<f32> {
    x.iter().map(|s| 0.5 * (s[0] + s[1])).collect()
}

/// The distance from `real` to `rebuilt`, both mono at `rate`, over the shorter's length.
pub fn distance(real: &[f32], rebuilt: &[f32], rate: u32) -> Distance {
    let len = real.len().min(rebuilt.len());
    let mut planner = RealFftPlanner::<f32>::new();
    let mut per_size = Vec::new();
    let mut windows = Vec::new();
    for (k, &n) in SIZES.iter().enumerate() {
        let fft = planner.plan_fft_forward(n);
        let hann: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos()).collect();
        let scale = 2.0 / hann.iter().sum::<f32>();
        let band_of: Vec<usize> = (0..=n / 2)
            .map(|b| {
                let hz = b as f64 * f64::from(rate) / n as f64;
                BANDS.iter().position(|q| hz < q.2).unwrap_or(BANDS.len() - 1)
            })
            .collect();
        let (mut a, mut b) = (fft.make_input_vec(), fft.make_input_vec());
        let (mut fa, mut fb) = (fft.make_output_vec(), fft.make_output_vec());
        let mut tally = [Tally::default(); BANDS.len() + 1];
        let mut per_window: Vec<Tally> = Vec::new();
        let hop = n / 4;
        let mut at = 0;
        while at + n <= len {
            for (i, w) in hann.iter().enumerate() {
                a[i] = real[at + i] * w;
                b[i] = rebuilt[at + i] * w;
            }
            if fft.process(&mut a, &mut fa).is_err() || fft.process(&mut b, &mut fb).is_err() {
                break;
            }
            let window = ((at + n / 2) as f64 / f64::from(rate) / WINDOW) as usize;
            if k == 1 && per_window.len() <= window {
                per_window.resize(window + 1, Tally::default());
            }
            for ((x, y), &band) in fa.iter().zip(&fb).zip(&band_of) {
                let db = |c: &realfft::num_complex::Complex<f32>| {
                    (20.0 * (c.norm() * scale).max(1e-9).log10()).max(FLOOR_DB)
                };
                let (dx, dy) = (db(x), db(y));
                if dx <= FLOOR_DB && dy <= FLOOR_DB {
                    continue;
                }
                let d = (dx - dy).abs();
                tally[band].add(d);
                tally[BANDS.len()].add(d);
                if k == 1 {
                    per_window[window].add(d);
                }
            }
            at += hop;
        }
        if k == 1 {
            windows = per_window.into_iter().map(Tally::mean).collect();
        }
        per_size.push(tally.map(Tally::mean));
    }
    let mean = |i: usize| per_size.iter().map(|t| t[i]).sum::<f64>() / per_size.len() as f64;
    Distance { bands: std::array::from_fn(mean), all: mean(BANDS.len()), windows }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, level: f32, secs: f32) -> Vec<f32> {
        (0..(secs * 44_100.0) as usize)
            .map(|i| level * (std::f32::consts::TAU * hz * i as f32 / 44_100.0).sin())
            .collect()
    }

    #[test]
    fn the_same_audio_is_at_no_distance_and_a_level_change_shows_in_its_band() {
        let x: Vec<f32> = tone(80.0, 0.3, 3.0).iter().zip(tone(3_000.0, 0.1, 3.0)).map(|(a, b)| a + b).collect();
        let same = distance(&x, &x, 44_100);
        assert!(same.all < 1e-6, "{same:?}");
        let quieter: Vec<f32> = tone(80.0, 0.15, 3.0).iter().zip(tone(3_000.0, 0.1, 3.0)).map(|(a, b)| a + b).collect();
        let d = distance(&x, &quieter, 44_100);
        assert!((d.bands[0] - 6.0).abs() < 1.5, "{d:?}");
        assert!(d.bands[3] < 1.0, "{d:?}");
        assert_eq!(d.windows.len(), 1);
    }
}
