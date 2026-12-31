//! Audio the project plays: decoded samples held by id, with slicing and keylock time-stretch done off the audio thread.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use djsugar_stretch::Stretch;

use crate::onsets::Onsets;
use crate::sinc;

/// Stereo audio, one buffer per channel.
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub rate: f32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

impl Sample {
    pub fn stereo(rate: f32, left: Vec<f32>, right: Vec<f32>) -> Self {
        let n = left.len().min(right.len());
        let (mut left, mut right) = (left, right);
        left.truncate(n);
        right.truncate(n);
        Self { rate, left, right }
    }

    pub fn mono(rate: f32, data: Vec<f32>) -> Self {
        Self { rate, right: data.clone(), left: data }
    }

    /// From interleaved frames of `channels` (the first two are kept).
    pub fn interleaved(rate: f32, data: &[f32], channels: usize) -> Self {
        let ch = channels.max(1);
        let left = data.chunks_exact(ch).map(|f| f[0]).collect();
        let right = data.chunks_exact(ch).map(|f| f[ch.min(2) - 1]).collect();
        Self { rate, left, right }
    }

    pub fn len(&self) -> usize {
        self.left.len()
    }

    pub fn is_empty(&self) -> bool {
        self.left.is_empty()
    }

    /// Played `ratio` times as long with its pitch moved `semitones`, through the decks' keylock stretcher.
    pub fn stretched(&self, ratio: f64, semitones: f32) -> Self {
        let ratio = ratio.clamp(0.05, 20.0);
        let mut st = Stretch::preset_default(2, self.rate as u32);
        st.set_transpose_factor_semitones(semitones, None);
        let lead = st.input_latency();
        // Room behind for the stretcher's own output delay.
        let after = lead + (st.output_latency() as f64 / ratio).ceil() as usize;
        let n = self.len();
        // Silence ahead and behind fills the stretcher's window, so the first and last frames are heard too.
        let mut input = vec![0.0; 2 * (lead + n + after)];
        for i in 0..n {
            input[2 * (lead + i)] = self.left[i];
            input[2 * (lead + i) + 1] = self.right[i];
        }
        st.seek(&input[..2 * lead], 1.0);
        let body = &input[2 * lead..];
        let frames = ((body.len() / 2) as f64 * ratio).round() as usize;
        let mut out = vec![0.0; 2 * frames];
        st.process(body, &mut out);
        let skip = (lead as f64 * ratio).round() as usize + st.output_latency();
        let keep = (n as f64 * ratio).round() as usize;
        let take = |c: usize| (0..keep).map(|i| out.get(2 * (skip + i) + c).copied().unwrap_or(0.0)).collect();
        Self { rate: self.rate, left: take(0), right: take(1) }
    }

    /// Resampled to `rate`, for audio recorded at another rate.
    pub fn at_rate(&self, rate: f32) -> Self {
        if (rate - self.rate).abs() < 0.5 || self.is_empty() {
            return Self { rate, ..self.clone() };
        }
        let step = f64::from(self.rate / rate);
        let [left, right] = sinc::whole([&self.left, &self.right], step, (self.len() as f64 / step) as usize);
        Self { rate, left, right }
    }

    /// Frames `from..to` only (clamped).
    pub fn trimmed(&self, from: usize, to: usize) -> Self {
        let to = to.min(self.len());
        let from = from.min(to);
        Self { rate: self.rate, left: self.left[from..to].to_vec(), right: self.right[from..to].to_vec() }
    }

    /// Played backwards.
    pub fn reversed(&self) -> Self {
        let back = |b: &[f32]| b.iter().rev().copied().collect();
        Self { rate: self.rate, left: back(&self.left), right: back(&self.right) }
    }

    /// Faded in over `fade_in` frames and out over `fade_out`, on an equal-power curve.
    pub fn faded(mut self, fade_in: usize, fade_out: usize) -> Self {
        let n = self.len();
        let curve = |i: usize, span: usize| (std::f32::consts::FRAC_PI_2 * i as f32 / span as f32).sin();
        for i in 0..fade_in.min(n) {
            let g = curve(i, fade_in);
            self.left[i] *= g;
            self.right[i] *= g;
        }
        for i in 0..fade_out.min(n) {
            let g = curve(i, fade_out);
            self.left[n - 1 - i] *= g;
            self.right[n - 1 - i] *= g;
        }
        self
    }

    /// Scaled by `gain`; with `normalize`, first brought to a peak of 0.98.
    pub fn gained(mut self, gain: f32, normalize: bool) -> Self {
        let peak = self.left.iter().chain(&self.right).fold(0.0f32, |m, x| m.max(x.abs()));
        let g = if normalize && peak > 1e-6 { 0.98 / peak * gain } else { gain };
        for x in self.left.iter_mut().chain(self.right.iter_mut()) {
            *x *= g;
        }
        self
    }

    /// Slices of `per` beats each, a beat being `beat` frames long.
    pub fn beat_slices(&self, beat: f64, per: f64) -> Vec<(usize, usize)> {
        let step = (beat * per).max(64.0);
        let n = ((self.len() as f64 / step).round() as usize).clamp(1, 128);
        (0..n).map(|i| ((i as f64 * step) as usize, (((i + 1) as f64 * step) as usize).min(self.len()))).collect()
    }

    /// `n` equal slices.
    pub fn even_slices(&self, n: usize) -> Vec<(usize, usize)> {
        let n = n.max(1);
        (0..n).map(|i| (i * self.len() / n, (i + 1) * self.len() / n)).collect()
    }

    /// Slices that start where the level jumps (drum hits, notes): `sense` 0..1, higher finds more.
    pub fn onset_slices(&self, sense: f32) -> Vec<(usize, usize)> {
        Onsets::find(self).slices(sense)
    }
}

/// `s` at `rate`: itself if it is there already, else made once and handed out again for as long as `s` is kept.
/// Not for the audio thread.
pub fn at_rate(s: &Arc<Sample>, rate: f32) -> Arc<Sample> {
    type Made = (Weak<Sample>, u32, Arc<Sample>);
    static MADE: Mutex<Vec<Made>> = Mutex::new(Vec::new());
    if (s.rate - rate).abs() < 0.5 {
        return s.clone();
    }
    let find = |made: &mut Vec<Made>| {
        made.retain(|m| m.0.strong_count() > 0);
        let own = |m: &&Made| std::ptr::eq(m.0.as_ptr(), Arc::as_ptr(s)) && m.1 == rate.to_bits();
        made.iter().find(own).map(|m| m.2.clone())
    };
    if let Some(got) = MADE.lock().ok().and_then(|mut m| find(&mut m)) {
        return got;
    }
    let new = Arc::new(s.at_rate(rate));
    if let Ok(mut m) = MADE.lock() {
        // Another thread may have made it meanwhile: the same one goes to all.
        if let Some(got) = find(&mut m) {
            return got;
        }
        m.push((Arc::downgrade(s), rate.to_bits(), new.clone()));
    }
    new
}

/// The samples a project's clips and samplers name, by id. Shared with the audio thread through `Arc`s.
#[derive(Clone, Debug, Default)]
pub struct Bank {
    samples: HashMap<u32, Arc<Sample>>,
}

impl Bank {
    /// Keeps a sample already shared elsewhere (a cache of decoded files) under `id`.
    pub fn put(&mut self, id: u32, s: Arc<Sample>) {
        self.samples.insert(id, s);
    }

    pub fn insert(&mut self, id: u32, s: Sample) -> Arc<Sample> {
        let s = Arc::new(s);
        self.samples.insert(id, s.clone());
        s
    }

    pub fn get(&self, id: u32) -> Option<&Arc<Sample>> {
        self.samples.get(&id)
    }

    /// An id no sample has yet.
    pub fn free_id(&self) -> u32 {
        self.samples.keys().max().map_or(1, |m| m + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_reverse_fade_and_gain_edit_the_audio() {
        let s = Sample::mono(1000.0, (0..1000).map(|i| i as f32 / 1000.0).collect());
        let t = s.trimmed(100, 600);
        assert_eq!((t.len(), t.left[0]), (500, 0.1));
        let r = t.reversed();
        assert!((r.left[0] - 0.599).abs() < 1e-6);
        let f = r.faded(100, 100);
        assert_eq!((f.left[0], f.left[499]), (0.0, 0.0));
        assert!((f.left[250] - 0.349).abs() < 1e-3, "the middle is untouched");
        let g = f.gained(1.0, true);
        let peak = g.left.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!((peak - 0.98).abs() < 1e-4);
    }

    #[test]
    fn beat_slices_cut_on_the_beat() {
        let s = Sample::mono(1000.0, vec![0.1; 4000]);
        let sl = s.beat_slices(500.0, 1.0);
        assert_eq!(sl.len(), 8);
        assert_eq!(sl[1], (500, 1000));
        assert_eq!(sl[7].1, 4000);
    }

    fn clicks(rate: f32, at: &[usize], len: usize) -> Sample {
        let mut d = vec![0.0; len];
        for &a in at {
            for (i, v) in d[a..(a + 400).min(len)].iter_mut().enumerate() {
                *v = (1.0 - i as f32 / 400.0) * (i as f32 * 0.3).sin();
            }
        }
        Sample::mono(rate, d)
    }

    #[test]
    fn onsets_find_each_hit() {
        let s = clicks(48_000.0, &[4800, 24_000, 40_000], 48_000);
        let sl = s.onset_slices(0.5);
        assert_eq!(sl.len(), 4, "{sl:?}");
        for (got, want) in sl[1..].iter().zip([4800, 24_000, 40_000]) {
            assert!(got.0.abs_diff(want) < 600, "{sl:?}");
        }
        assert_eq!(s.even_slices(4)[3], (36_000, 48_000));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn stretching_keeps_hits_in_place_at_the_new_length() {
        let rate = 48_000.0;
        let s = clicks(rate, &[12_000], 48_000);
        let st = s.stretched(2.0, 0.0);
        assert_eq!(st.len(), 96_000);
        let peak = st.left.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).map(|p| p.0).unwrap();
        assert!(peak.abs_diff(24_000) < 1500, "hit at {peak}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn resampling_keeps_the_duration() {
        let s = Sample::mono(44_100.0, vec![0.5; 44_100]);
        let r = s.at_rate(48_000.0);
        assert!(r.len().abs_diff(48_000) <= 1);
        assert!((r.left[1000] - 0.5).abs() < 1e-5);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_shared_sample_changes_rate_once() {
        let s = Arc::new(Sample::mono(44_100.0, vec![0.5; 441]));
        let (a, b) = (at_rate(&s, 48_000.0), at_rate(&s, 48_000.0));
        assert!(Arc::ptr_eq(&a, &b) && !Arc::ptr_eq(&a, &at_rate(&s, 96_000.0)));
        assert!(Arc::ptr_eq(&s, &at_rate(&s, 44_100.0)));
    }
}
