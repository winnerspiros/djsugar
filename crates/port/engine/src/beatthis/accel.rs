//! Beat This!'s chunks off a phone: Core ML (the Neural Engine) on Apple's devices, ONNX Runtime's GPU providers on
//! a desktop, each from the parts the app fetched for it; the CPU (rten) where neither opens.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use super::{Chunks, CHUNK, MELS};

/// The beat model's name for [`djsugar_infer`]: `beatthis.mlmodelc` on Apple, `beatthis.gpu.onnx` on a desktop.
pub(super) const NAME: &str = "beatthis";

static DIR: OnceLock<PathBuf> = OnceLock::new();

/// None while not tried with the parts on hand, Some(None) once every accelerator refused or failed.
static STATE: Mutex<Option<Option<Arc<Part>>>> = Mutex::new(None);

/// Runs the beat model's chunks on this device's accelerator, with the part in `dir`, from the next track on.
pub(super) fn set_dir(dir: PathBuf) {
    let _ = DIR.set(dir);
}

/// Whether every accelerator refused the part, or there is no part for this device.
pub(super) fn refused() -> bool {
    let tried = matches!(&*STATE.lock().unwrap_or_else(PoisonError::into_inner), Some(None));
    tried || DIR.get().is_none_or(|d| !on_hand(d, &accelerators()))
}

/// This device's backends but the CPU, which is the crate's own path.
fn accelerators() -> Vec<Box<dyn djsugar_infer::Backend>> {
    djsugar_infer::backends().into_iter().filter(|b| b.kind() != djsugar_infer::Kind::Rten).collect()
}

/// Whether a part for one of `backends` is in `dir`.
fn on_hand(dir: &std::path::Path, backends: &[Box<dyn djsugar_infer::Backend>]) -> bool {
    backends.iter().any(|b| dir.join(b.kind().file(NAME)).exists())
}

struct Part {
    session: Box<dyn djsugar_infer::Session>,
    chip: &'static str,
    proven: AtomicBool,
    _loaded: crate::held::Loaded,
}

/// The part on its accelerator, opened once its file is on hand; None where there is none or it refused.
pub(super) fn part() -> Option<Arc<dyn Chunks>> {
    let mut state = STATE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(kept) = &*state {
        return kept.clone().map(|p| p as Arc<dyn Chunks>);
    }
    let dir = DIR.get()?;
    let spec = djsugar_infer::Spec { name: NAME.into(), inputs: vec![vec![1, CHUNK, MELS]] };
    let backends = accelerators();
    if !on_hand(dir, &backends) {
        return None;
    }
    let began = std::time::Instant::now();
    let check = |s: &dyn djsugar_infer::Session| {
        let out = s.run(&[(&[1, CHUNK, MELS], &vec![0.0; CHUNK * MELS])])?;
        match &out[..] {
            [b, d] if b.len() == CHUNK && d.len() == CHUNK => Ok(()),
            _ => Err(format!("it gave {} outputs, not beat and downbeat", out.len())),
        }
    };
    let opened = djsugar_infer::open(&spec, dir, &backends, None, &check);
    let part = match opened {
        Ok(o) => {
            let kind = o.session.kind();
            let chip = if kind == djsugar_infer::Kind::CoreMl { "Core ML" } else { "ONNX Runtime" };
            let on_disk = [dir.join(kind.file(NAME))];
            let _loaded = crate::held::Loaded::new("Beat This!", chip, crate::held::file_bytes(&on_disk));
            crate::note(&format!("beats: Beat This! on {chip}, loaded in {} ms", began.elapsed().as_millis()));
            Some(Arc::new(Part { session: o.session, chip, proven: AtomicBool::new(false), _loaded }))
        }
        Err(e) => {
            crate::note(&format!("beats: no accelerator took Beat This!, the CPU finds the beats: {e}"));
            None
        }
    };
    *state = Some(part.clone());
    part.map(|p| p as Arc<dyn Chunks>)
}

impl Chunks for Part {
    fn run(&self, mel: &[f32]) -> Result<(Vec<f32>, Vec<f32>), String> {
        match self.session.run(&[(&[1, CHUNK, MELS], mel)])?.as_mut_slice() {
            [b, d] => Ok((std::mem::take(b), std::mem::take(d))),
            _ => Err("not two outputs".into()),
        }
    }

    fn chip(&self) -> &'static str {
        self.chip
    }

    fn proven(&self) -> bool {
        self.proven.load(Ordering::Relaxed)
    }

    fn prove(&self) {
        self.proven.store(true, Ordering::Relaxed);
    }

    fn give_up(&self, why: &str) {
        crate::note(&format!("beats: {} is given up for Beat This! until the app starts again: {why}", self.chip));
        *STATE.lock().unwrap_or_else(PoisonError::into_inner) = Some(None);
    }
}
