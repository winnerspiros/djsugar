//! The deck's key-lock stretcher run on a whole sound at once, off the audio thread: a captured sample brought to
//! another song's tempo and key before it plays.

use djsugar_stretch::Stretch;

/// `frames` played `speed` times as fast and `semitones` higher, as long as that takes; the stretcher's latency
/// is taken off both ends.
pub fn stretch(frames: &[[f32; 2]], rate: u32, speed: f64, semitones: f64) -> Vec<[f32; 2]> {
    if frames.is_empty() || !(speed.is_finite() && speed > 0.0) {
        return frames.to_vec();
    }
    let mut s = Stretch::preset_default(2, rate);
    s.set_transpose_factor_semitones(semitones as f32, None);
    let (lat_in, lat_out) = (s.input_latency(), s.output_latency());
    let mut input: Vec<f32> = frames.iter().flat_map(|f| *f).collect();
    input.resize(input.len() + 2 * lat_in, 0.0);
    let n_in = input.len() / 2;
    let n_out = ((n_in as f64 / speed).round() as usize).max(lat_out + 1);
    let mut out = vec![0.0f32; 2 * n_out];
    s.process(&input, &mut out);
    let want = (frames.len() as f64 / speed).round() as usize;
    out.as_chunks::<2>().0.iter().skip(lat_out).take(want).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_stretch_keeps_its_new_length_and_sound() {
        let frames: Vec<[f32; 2]> = (0..48_000).map(|i| [(i as f32 * 0.06).sin() * 0.5; 2]).collect();
        let out = stretch(&frames, 48_000, 0.5, 0.0);
        assert!((out.len() as i64 - 96_000).abs() < 2);
        assert!(out.iter().any(|f| f[0].abs() > 0.1));
    }
}
