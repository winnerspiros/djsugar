//! Models on a Snapdragon NPU. The aligner: its encoder and its text model compiled for the phone's Hexagon generation,
//! run by ONNX Runtime's QNN provider. Fixed shapes, as the NPU needs: a piece of up to [`FRAMES`] mel frames,
//! up to [`TOKENS`] embeddings; padding is masked (encoder) or after every real row (causal text model).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use half::f16;
use ort::session::Session;
use ort::value::TensorRef;

/// Mel frames a piece is padded to: 32 s, whole attention windows.
pub const FRAMES: usize = 3200;
/// Encoder tokens of a full piece: 13 for each 100 frames.
pub const AUDIO: usize = FRAMES / 100 * 13;
/// Rows the text model takes.
pub const TOKENS: usize = 768;

/// A model compiled for the NPU, ready to run.
pub struct Part(Mutex<Session>);

static COOL: AtomicBool = AtomicBool::new(false);
static LOADS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether parts opened from now on run in the NPU's sustained mode rather than in bursts: a hot phone slows
/// every core, so the app asks for it once the system says the phone is warm.
pub fn set_cool(on: bool) {
    COOL.store(on, Ordering::Relaxed);
}

/// How each part opened since the last call was loaded, one line each, for the log.
pub fn take_loads() -> Vec<String> {
    std::mem::take(&mut *LOADS.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

impl Part {
    /// `name` in `dir`, with the runtime and QNN libraries; Err where the NPU refuses it, so the CPU takes over.
    /// The compiled model is kept as `<name>.ctx` and loaded from then on, or made again where it won't load.
    pub fn open(dir: &Path, name: &str) -> Result<Self, String> {
        static RUNTIME: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();
        let env = RUNTIME.get_or_init(|| runtime(dir)).as_ref().map_err(Clone::clone)?;
        let kept = dir.join(format!("{name}.ctx"));
        let cool = COOL.load(Ordering::Relaxed);
        let (mode, said) = if cool {
            (ort::ep::qnn::PerformanceMode::SustainedHighPerformance, "sustained")
        } else {
            (ort::ep::qnn::PerformanceMode::Burst, "burst")
        };
        let began = std::time::Instant::now();
        let loaded = |how: String| {
            let line = format!("{name}: {how} in {} ms, {said} mode", began.elapsed().as_millis());
            LOADS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(line);
        };
        let session = |file: &Path, keep: bool| -> Result<Session, String> {
            let qnn = ort::ep::qnn::QNN::default()
                .with_backend_path(dir.join("libQnnHtp.so").to_string_lossy())
                .with_performance_mode(mode)
                .build()
                .error_on_failure();
            let mut b = Session::builder(env).map_err(|e| e.to_string())?;
            if keep {
                for (key, value) in [
                    ("ep.context_enable", "1".into()),
                    ("ep.context_embed_mode", "1".into()),
                    ("ep.context_file_path", kept.to_string_lossy()),
                ] {
                    b = b.with_config_entry(key, value).map_err(|e| e.to_string())?;
                }
            }
            b.with_execution_providers([qnn])
                .map_err(|e| e.to_string())?
                .commit_from_file(file)
                .map_err(|e| e.to_string())
        };
        let mut refused = String::new();
        if kept.is_file() {
            match session(&kept, false) {
                Ok(s) => {
                    loaded("from its kept compiled context".into());
                    return Ok(Part(Mutex::new(s)));
                }
                Err(e) => {
                    refused = format!(", the kept one refused ({e})");
                    let _ = std::fs::remove_file(&kept);
                }
            }
        }
        let part = Part(Mutex::new(session(&dir.join(name), true)?));
        let saved = if kept.is_file() { "kept for the next launch" } else { "not kept" };
        loaded(format!("compiled from ONNX{refused}, {saved}"));
        Ok(part)
    }

    /// The first output for these inputs, each its shape and values.
    pub fn run(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<f32>, String> {
        let mut s = self.0.lock().map_err(|e| e.to_string())?;
        let values = inputs
            .iter()
            .map(|(shape, data)| TensorRef::from_array_view((shape.to_vec(), *data)).map(Into::into))
            .collect::<Result<Vec<ort::session::SessionInputValue<'_>>, _>>()
            .map_err(|e| e.to_string())?;
        let out = s.run(&values[..]).map_err(|e| e.to_string())?;
        let (_, all) = out[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        Ok(all.to_vec())
    }

    /// As [`Self::run`], every output in order. A part built in half floats gets and gives them as such.
    pub fn run_all(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
        let s = self.0.lock().map_err(|e| e.to_string())?;
        let names: Vec<String> = s.inputs().iter().map(|i| i.name().to_owned()).collect();
        drop(s);
        let named: Vec<_> = names.iter().zip(inputs).map(|(n, (sh, d))| (n.as_str(), *sh, *d)).collect();
        self.run_named(&named)
    }

    /// Inputs by name (a compiled part may list them in another order), every output in order (it renames those).
    pub fn run_named(&self, inputs: &[(&str, &[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
        use ort::value::TensorElementType::Float16;
        let mut s = self.0.lock().map_err(|e| e.to_string())?;
        let half = |name: &str| s.inputs().iter().any(|i| i.name() == name && i.dtype().tensor_type() == Some(Float16));
        let values = inputs
            .iter()
            .map(|&(name, shape, data)| {
                let v: ort::session::SessionInputValue<'_> = if half(name) {
                    let v: Vec<f16> = data.iter().map(|&x| f16::from_f32(x)).collect();
                    ort::value::Tensor::from_array((shape.to_vec(), v)).map_err(|e| e.to_string())?.into()
                } else {
                    TensorRef::from_array_view((shape.to_vec(), data)).map_err(|e| e.to_string())?.into()
                };
                Ok((std::borrow::Cow::Borrowed(name), v))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let out = s.run(values).map_err(|e| e.to_string())?;
        (0..out.len())
            .map(|k| {
                let o = &out[k];
                match o.try_extract_tensor::<f16>() {
                    Ok((_, v)) => Ok(v.iter().map(|x| x.to_f32()).collect()),
                    Err(_) => o.try_extract_tensor::<f32>().map(|(_, v)| v.to_vec()).map_err(|e| e.to_string()),
                }
            })
            .collect()
    }
}

/// ONNX Runtime from `dir`, once a process: QNN's libraries first, dependencies before what needs them, as QNN
/// finds its stub by name.
fn runtime(dir: &Path) -> Result<ort::environment::Environment, String> {
    let stub = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|f| f.file_name().to_string_lossy().into_owned())
        .find(|n| n.starts_with("libQnnHtpV") && n.ends_with("Stub.so"))
        .ok_or("no NPU stub")?;
    for name in ["libQnnSystem.so", "libQnnHtp.so", &stub] {
        ort::util::preload_dylib(dir.join(name)).map_err(|e| format!("{name}: {e:?}"))?;
    }
    ort::init_from(dir.join("libonnxruntime.so")).map_err(|e| e.to_string())?.build().map_err(|e| e.to_string())
}

pub struct Npu {
    encoder: Part,
    text: Part,
    /// What each output row is wide.
    width: usize,
}

impl std::fmt::Debug for Npu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Npu")
    }
}

impl std::fmt::Debug for Part {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Part")
    }
}

impl Npu {
    /// The aligner's two parts, `audio.onnx` and `text.onnx`, from `dir`.
    pub fn load(dir: &Path, width: usize) -> Result<Self, String> {
        Ok(Npu { encoder: Part::open(dir, "audio.onnx")?, text: Part::open(dir, "text.onnx")?, width })
    }

    /// `[mels][frames]` of at most [`FRAMES`] to the text model's `[tokens][width]` for its `tokens` real rows.
    pub fn encode(&self, mel: &[f32], mels: usize, frames: usize, tokens: usize) -> Result<Vec<f32>, String> {
        if frames > FRAMES || tokens > AUDIO {
            return Err("piece too long for the NPU".into());
        }
        let mut padded = vec![0.0f32; mels * FRAMES];
        for (to, from) in padded.as_chunks_mut::<FRAMES>().0.iter_mut().zip(mel.chunks_exact(frames)) {
            to[..frames].copy_from_slice(from);
        }
        let keep: Vec<f32> = (0..AUDIO).map(|i| f32::from(u8::from(i < tokens))).collect();
        let mut all = self.encoder.run(&[(&[1, 1, mels, FRAMES], &padded), (&[1, AUDIO], &keep)])?;
        all.truncate(tokens * self.width);
        Ok(all)
    }

    /// The text model's last hidden rows, normed, for `rows` embeddings `[rows][width]` of at most [`TOKENS`].
    pub fn text(&self, embeds: &[f32]) -> Result<Vec<f32>, String> {
        let rows = embeds.len() / self.width;
        if rows > TOKENS {
            return Err("too many words for the NPU".into());
        }
        let mut padded = vec![0.0f32; TOKENS * self.width];
        padded[..embeds.len()].copy_from_slice(embeds);
        let mut all = self.text.run(&[(&[1, TOKENS, self.width], &padded)])?;
        all.truncate(embeds.len());
        Ok(all)
    }
}
