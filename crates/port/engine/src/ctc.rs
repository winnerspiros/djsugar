//! A CTC aligner's network on the CPU through rten, for [`djsugar_asr::ctc`]: one fixed window of 16 kHz sound,
//! `[1, samples]`, in; `[1, frames, classes]` scores out. An NPU part of the same shapes goes before it in the
//! aligner's list, and this takes the windows that part refuses.

use djsugar_asr::ctc::Emitter;
use rten::{Model, ValueView};
use std::path::Path;

pub struct RtenCtc {
    model: Model,
    window: usize,
    classes: usize,
}

fn fault(e: impl std::fmt::Display) -> String {
    format!("the CTC model failed: {e}")
}

impl RtenCtc {
    /// The model at `path`, reading `window` samples at a time into `classes` scores a frame (the vocabulary's
    /// length): both as the model was exported, which the first run checks.
    pub fn load(path: &Path, window: usize, classes: usize) -> Result<Self, String> {
        let model = Model::load(crate::packed::read(path)?).map_err(fault)?;
        Ok(RtenCtc { model, window, classes })
    }
}

/// `row` as log-chances: the model may give raw scores or log-chances already, which this leaves as they are.
pub fn log_softmax(row: &mut [f32]) {
    let top = row.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let sum: f32 = row.iter().map(|&x| (x - top).exp()).sum();
    let norm = top + sum.ln();
    row.iter_mut().for_each(|x| *x -= norm);
}

impl Emitter for RtenCtc {
    fn window(&self) -> usize {
        self.window
    }

    fn classes(&self) -> usize {
        self.classes
    }

    fn run(&self, sound: &[f32]) -> Result<Vec<f32>, String> {
        let input = ValueView::from_shape([1, sound.len()], sound).map_err(fault)?;
        let out = self.model.run_one(input.into(), None).map_err(fault)?;
        let (shape, mut scores): ([usize; 3], Vec<f32>) = out.into_shape_vec().map_err(fault)?;
        if shape[2] != self.classes {
            return Err(format!("the CTC model scores {} classes, its vocabulary has {}", shape[2], self.classes));
        }
        scores.chunks_exact_mut(self.classes).for_each(log_softmax);
        Ok(scores)
    }

    fn name(&self) -> &str {
        "CPU"
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn scores_become_log_chances_and_log_chances_stay() {
        let mut row = [1.0f32, 2.0, 3.0];
        super::log_softmax(&mut row);
        let total: f32 = row.iter().map(|x| x.exp()).sum();
        assert!((total - 1.0).abs() < 1e-6);
        let once = row;
        super::log_softmax(&mut row);
        assert!(row.iter().zip(once).all(|(a, b)| (a - b).abs() < 1e-6));
    }
}
