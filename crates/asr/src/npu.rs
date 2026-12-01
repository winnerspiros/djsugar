//! The aligner on a Snapdragon NPU: its encoder and its text model compiled for the phone's Hexagon generation,
//! run by ONNX Runtime's QNN provider. Fixed shapes, as the NPU needs: a piece of up to [`FRAMES`] mel frames,
//! up to [`TOKENS`] embeddings; padding is masked (encoder) or after every real row (causal text model).

use std::path::Path;
use std::sync::Mutex;

use ort::session::Session;
use ort::value::TensorRef;

/// Mel frames a piece is padded to: 32 s, whole attention windows.
pub const FRAMES: usize = 3200;
/// Encoder tokens of a full piece: 13 for each 100 frames.
pub const AUDIO: usize = FRAMES / 100 * 13;
/// Rows the text model takes.
pub const TOKENS: usize = 768;

pub struct Npu {
    encoder: Mutex<Session>,
    text: Mutex<Session>,
    /// What each output row is wide.
    width: usize,
}

impl std::fmt::Debug for Npu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Npu")
    }
}

impl Npu {
    /// Loads from `dir`: `libonnxruntime.so` and the QNN libraries, `audio.onnx` and `text.onnx` with what they
    /// refer to. Err where any is missing or the NPU refuses them, so the CPU takes over.
    pub fn load(dir: &Path, width: usize) -> Result<Self, String> {
        let e = |e: ort::Error| e.to_string();
        // QNN finds its stub by name: loaded first from `dir`, dependencies before what needs them.
        let stub = std::fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|f| f.file_name().to_string_lossy().into_owned())
            .find(|n| n.starts_with("libQnnHtpV") && n.ends_with("Stub.so"))
            .ok_or("no NPU stub")?;
        for name in ["libQnnSystem.so", "libQnnHtp.so", &stub] {
            ort::util::preload_dylib(dir.join(name)).map_err(|e| format!("{name}: {e:?}"))?;
        }
        let env = ort::init_from(dir.join("libonnxruntime.so")).map_err(|e| e.to_string())?.build().map_err(e)?;
        let qnn = ort::ep::qnn::QNN::default()
            .with_backend_path(dir.join("libQnnHtp.so").to_string_lossy())
            .with_performance_mode(ort::ep::qnn::PerformanceMode::Burst)
            .build()
            .error_on_failure();
        let open = |name: &str| -> Result<Session, String> {
            Session::builder(&env)
                .map_err(e)?
                .with_execution_providers([qnn.clone()])
                .map_err(|e| e.to_string())?
                .commit_from_file(dir.join(name))
                .map_err(e)
        };
        Ok(Npu { encoder: Mutex::new(open("audio.onnx")?), text: Mutex::new(open("text.onnx")?), width })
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
        let mut s = self.encoder.lock().map_err(|e| e.to_string())?;
        let mel = TensorRef::from_array_view(([1usize, 1, mels, FRAMES], &padded[..])).map_err(|e| e.to_string())?;
        let keep = TensorRef::from_array_view(([1usize, AUDIO], &keep[..])).map_err(|e| e.to_string())?;
        let out = s.run(ort::inputs![mel, keep]).map_err(|e| e.to_string())?;
        let (_, all) = out[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        Ok(all[..tokens * self.width].to_vec())
    }

    /// The text model's last hidden rows, normed, for `rows` embeddings `[rows][width]` of at most [`TOKENS`].
    pub fn text(&self, embeds: &[f32]) -> Result<Vec<f32>, String> {
        let rows = embeds.len() / self.width;
        if rows > TOKENS {
            return Err("too many words for the NPU".into());
        }
        let mut padded = vec![0.0f32; TOKENS * self.width];
        padded[..embeds.len()].copy_from_slice(embeds);
        let mut s = self.text.lock().map_err(|e| e.to_string())?;
        let x = TensorRef::from_array_view(([1usize, TOKENS, self.width], &padded[..])).map_err(|e| e.to_string())?;
        let out = s.run(ort::inputs![x]).map_err(|e| e.to_string())?;
        let (_, all) = out[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
        Ok(all[..embeds.len()].to_vec())
    }
}
