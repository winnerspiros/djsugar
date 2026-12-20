//! Core ML on Apple devices: a model's `.mlpackage` (an fp16 ML program made with coremltools), run with every
//! compute unit allowed, so the Neural Engine where there is one. Not built yet: it needs a thin objc2 bridge to
//! `MLModel` (compile, load, predict on `MLMultiArray`s) and a Mac to test on. Until then it refuses every model.

use std::path::Path;

use crate::{Backend, Kind, Session, Spec};

#[derive(Debug)]
pub struct CoreMl;

impl Backend for CoreMl {
    fn kind(&self) -> Kind {
        Kind::CoreMl
    }

    fn open(&self, spec: &Spec, _: &Path) -> Result<Box<dyn Session>, String> {
        Err(format!("{}: Core ML is not built into this app yet", spec.name))
    }
}
