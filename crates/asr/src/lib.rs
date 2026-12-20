//! Places words in sound: Qwen3-ForcedAligner, on int8 kernels chosen for this CPU (or the phone's NPU), with
//! threads fitted to the machine's fast cores.

pub mod aligner;
pub mod ctc;
pub mod device;
pub mod features;
pub mod gpu;
pub mod linear;
pub mod model;
#[cfg(target_os = "android")]
pub mod npu;
pub mod quant;
pub mod roman;
pub mod route;
pub mod tokenizer;
pub mod weights;

use device::Device;
use linear::Kernel;
use model::{Config, Decoder, Encoder};
use std::path::Path;
use tokenizer::Tokenizer;
use weights::Source;

/// What to run on this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub threads: usize,
}

impl Plan {
    /// As many threads as the machine has fast cores.
    pub fn for_device(d: &Device) -> Self {
        Plan { threads: d.fast_cores.max(1) }
    }
}

/// What a model file holds: the published checkpoint's settings, its
/// tokenizer, and the two networks.
pub(crate) struct Parts {
    pub config: Vec<u8>,
    pub cfg: Config,
    pub tokens: Tokenizer,
    pub encoder: Option<Encoder>,
    pub decoder: Decoder,
}

/// A model from `path`, a file [`pack`] wrote; without `layers`, only what is read around the networks (the
/// tokenizer, the embedding table and the head), as where an NPU runs the networks themselves.
pub(crate) fn load_parts(path: &Path, kernel: &Kernel, layers: bool) -> Result<Parts, String> {
    let mut src = Source::packed(path)?;
    let config = src.file("config.json")?;
    let cfg = Config::parse(&config)?;
    let tokens =
        Tokenizer::from_files(&src.file("vocab.json")?, &src.file("merges.txt")?, &src.file("tokenizer_config.json")?)?;
    let encoder = if layers { Some(Encoder::load(kernel, &mut src, &cfg)?) } else { None };
    let decoder = Decoder::load(kernel, &mut src, &cfg, layers)?;
    Ok(Parts { config, cfg, tokens, encoder, decoder })
}

/// Pack the published checkpoint in `dir` into the one file `to`, each
/// layer at the bits `bits` names for it (4 to 8; see [`quant`]).
pub fn pack(dir: &Path, to: &Path, bits: weights::Bits) -> Result<(), String> {
    let part = to.with_extension("part");
    let mut src = Source::checkpoint(dir, &part, bits)?;
    let kernel = Kernel::default();
    let cfg = Config::parse(&src.file("config.json")?)?;
    for f in ["vocab.json", "merges.txt", "tokenizer_config.json"] {
        src.file(f)?;
    }
    Encoder::load(&kernel, &mut src, &cfg)?;
    Decoder::load(&kernel, &mut src, &cfg, true)?;
    src.finish()?;
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

static THREAD_START: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// What each model thread runs first, such as lowering its priority so the audio and the screen come first.
pub fn on_thread_start(f: fn()) {
    let _ = THREAD_START.set(f);
}

/// A worker pool of `threads`.
pub(crate) fn pool(threads: usize, name: &'static str) -> Result<rayon::ThreadPool, String> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .thread_name(move |i| format!("{name}-{i}"))
        .start_handler(|_| {
            if let Some(f) = THREAD_START.get() {
                f();
            }
        })
        .build()
        .map_err(|e| e.to_string())
}

pub(crate) fn argmax(v: &[f32]) -> usize {
    let mut best = 0;
    for (i, &x) in v.iter().enumerate() {
        if x > v[best] {
            best = i;
        }
    }
    best
}
