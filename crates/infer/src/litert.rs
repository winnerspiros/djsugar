//! LiteRT's GPU delegate for Android phones without a Snapdragon NPU, on a model's fp16 `.tflite`. Not built yet: it
//! needs a small -sys crate over LiteRT's C API, loaded at run time as ONNX Runtime is, the GPU delegate with its
//! program cache, then the NPU accelerator where offered. Until then it refuses every model, so the CPU takes them.

use std::path::Path;

use crate::{Backend, Kind, Session, Spec};

#[derive(Debug)]
pub struct LiteRtGpu;

impl Backend for LiteRtGpu {
    fn kind(&self) -> Kind {
        Kind::LiteRtGpu
    }

    fn open(&self, spec: &Spec, _: &Path) -> Result<Box<dyn Session>, String> {
        Err(format!("{}: LiteRT is not built into this app yet", spec.name))
    }
}
