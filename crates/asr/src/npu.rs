//! The aligner on a fixed-shape backend: its encoder and its text model, compiled for the phone's NPU (or exported for
//! another backend of [`djsugar_infer`]). Fixed shapes: a piece of up to [`FRAMES`] mel frames, up to [`TOKENS`]
//! embeddings; padding is masked (encoder) or after every real row (causal text model).

use std::path::Path;

#[cfg(target_os = "android")]
pub use djsugar_infer::qnn::{Part, set_cool, take_loads};
use djsugar_infer::{Backend, Session, Spec};

/// Mel frames a piece is padded to: 32 s, whole attention windows.
pub const FRAMES: usize = 3200;
/// Encoder tokens of a full piece: 13 for each 100 frames.
pub const AUDIO: usize = FRAMES / 100 * 13;
/// Rows the text model takes.
pub const TOKENS: usize = 768;

#[derive(Debug)]
pub struct Npu {
    encoder: Box<dyn Session>,
    text: Box<dyn Session>,
    /// What each output row is wide.
    width: usize,
}

impl Npu {
    /// The aligner's two parts, `audio` and `text`, from `dir` on the first of `backends` that opens each. The
    /// pick is remembered in `dir`, which holds the parts made for this device class.
    pub fn load(dir: &Path, mels: usize, width: usize, backends: &[Box<dyn Backend>]) -> Result<Self, String> {
        let device = dir.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let picks = djsugar_infer::Picks::new(dir.join("picks"), &device);
        let open = |name: &str, inputs| {
            let spec = Spec { name: name.into(), inputs };
            djsugar_infer::open(&spec, dir, backends, Some(&picks), &|_| Ok(())).map(|o| o.session)
        };
        let encoder = open("audio", vec![vec![1, 1, mels, FRAMES], vec![1, AUDIO]])?;
        let text = open("text", vec![vec![1, TOKENS, width]])?;
        Ok(Npu { encoder, text, width })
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
        let mut all = first(self.encoder.run(&[(&[1, 1, mels, FRAMES], &padded), (&[1, AUDIO], &keep)])?)?;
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
        let mut all = first(self.text.run(&[(&[1, TOKENS, self.width], &padded)])?)?;
        all.truncate(embeds.len());
        Ok(all)
    }
}

fn first(outputs: Vec<Vec<f32>>) -> Result<Vec<f32>, String> {
    outputs.into_iter().next().ok_or_else(|| "the model gave nothing".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use djsugar_infer::Kind;

    /// Gives back the first input's values as its one output.
    #[derive(Debug)]
    struct Echo;

    impl Session for Echo {
        fn run(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
            for (shape, data) in inputs {
                assert_eq!(shape.iter().product::<usize>(), data.len());
            }
            Ok(vec![inputs[0].1.to_vec()])
        }

        fn kind(&self) -> Kind {
            Kind::Rten
        }
    }

    #[derive(Debug)]
    struct Opens;

    impl Backend for Opens {
        fn kind(&self) -> Kind {
            Kind::Rten
        }

        fn open(&self, spec: &Spec, _: &Path) -> Result<Box<dyn Session>, String> {
            assert!(spec.name == "audio" || spec.name == "text");
            Ok(Box::new(Echo))
        }
    }

    fn npu(width: usize) -> Npu {
        let dir = std::env::temp_dir().join(format!("djsugar-asr-npu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let n = Npu::load(&dir, 2, width, &[Box::new(Opens)]).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        n
    }

    #[test]
    fn a_piece_is_padded_to_the_fixed_shape_and_cut_back() {
        let n = npu(3);
        let mel = [1.0, 2.0, 3.0, 4.0];
        let out = n.encode(&mel, 2, 2, 2).unwrap();
        assert_eq!(out, [1.0, 2.0, 0.0, 0.0, 0.0, 0.0]);
        assert!(n.encode(&mel, 2, FRAMES + 1, 2).is_err());
        let rows = [5.0; 6];
        assert_eq!(n.text(&rows).unwrap(), rows);
        assert!(n.text(&vec![0.0; (TOKENS + 1) * 3]).is_err());
    }

    #[test]
    fn nothing_to_open_leaves_the_cpu() {
        let dir = std::env::temp_dir();
        assert!(Npu::load(&dir, 2, 3, &[]).is_err());
    }
}
