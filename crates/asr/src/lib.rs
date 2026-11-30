//! Hears words in sound: Qwen3-ASR (1.7B, or 0.6B where memory or speed is
//! short), on int8 kernels chosen for this CPU, with as many threads as it
//! has fast cores. The machine is probed first and the model fitted to it.

pub mod aligner;
pub mod device;
pub mod features;
pub mod gpu;
pub mod linear;
pub mod model;
#[cfg(target_os = "android")]
pub mod npu;
pub mod quant;
pub mod tokenizer;
pub mod weights;

use device::{Device, Int8};
use features::{Mel, RATE};
use linear::Kernel;
use model::{Config, Decoder, Encoder};
use std::path::Path;
use tokenizer::Tokenizer;
use weights::Source;

/// The languages Qwen3-ASR names (and can be told to expect).
pub const LANGUAGES: [&str; 30] = [
    "Chinese",
    "English",
    "Cantonese",
    "Arabic",
    "German",
    "French",
    "Spanish",
    "Portuguese",
    "Indonesian",
    "Italian",
    "Korean",
    "Russian",
    "Thai",
    "Vietnamese",
    "Japanese",
    "Turkish",
    "Hindi",
    "Malay",
    "Dutch",
    "Swedish",
    "Danish",
    "Finnish",
    "Polish",
    "Czech",
    "Filipino",
    "Persian",
    "Greek",
    "Romanian",
    "Hungarian",
    "Macedonian",
];

/// Which recognizer to fetch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// Qwen3-ASR-1.7B: the accurate one, a 1.8 GB file (7-bit weights).
    Large,
    /// Qwen3-ASR-0.6B: a 0.8 GB file (8-bit weights), two to three times
    /// quicker.
    Small,
}

impl Size {
    pub fn repo(self) -> &'static str {
        match self {
            Size::Large => "Qwen/Qwen3-ASR-1.7B",
            Size::Small => "Qwen/Qwen3-ASR-0.6B",
        }
    }

    /// Peak resident bytes while hearing two minutes at once: the weights
    /// as int8 (1.95 GB and 0.75 GB) and the attention cache and working
    /// buffers.
    pub fn footprint(self) -> u64 {
        match self {
            Size::Large => 2_800 << 20,
            Size::Small => 1_400 << 20,
        }
    }
}

/// What to run on this machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub size: Size,
    pub threads: usize,
}

impl Plan {
    /// The large model when it fits beside everything else in memory and the
    /// CPU has int8 dot products (or enough cores to make up for them).
    pub fn for_device(d: &Device) -> Self {
        let room = d.available.or(d.memory.map(|m| m / 2)).unwrap_or(0);
        let fits = room >= Size::Large.footprint() + (1 << 30);
        let quick = d.int8 >= Int8::Dot || d.fast_cores >= 6;
        Plan { size: if fits && quick { Size::Large } else { Size::Small }, threads: d.fast_cores.max(1) }
    }
}

/// What was heard.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transcript {
    /// The language the model named, or the one it was told.
    pub language: String,
    pub text: String,
    pub took: Took,
}

/// Seconds spent in each stage, and tokens written.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Took {
    pub encode: f32,
    pub prompt: f32,
    pub write: f32,
    pub tokens: usize,
}

/// A loaded recognizer.
pub struct Recognizer {
    encoder: Encoder,
    decoder: Decoder,
    tokens: Tokenizer,
    kernel: Kernel,
    mel: Mel,
    pool: rayon::ThreadPool,
    special: Special,
}

impl std::fmt::Debug for Recognizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Recognizer({} kernel, {} threads)", self.kernel.name(), self.pool.current_num_threads())
    }
}

#[derive(Debug, Clone, Copy)]
struct Special {
    im_start: u32,
    im_end: u32,
    end_of_text: u32,
    asr_text: u32,
    newline: u32,
}

/// What a model file holds: the published checkpoint's settings, its
/// tokenizer, and the two networks.
pub(crate) struct Parts {
    pub config: Vec<u8>,
    pub cfg: Config,
    pub tokens: Tokenizer,
    pub encoder: Encoder,
    pub decoder: Decoder,
}

/// A model from `path`, a file [`pack`] wrote.
pub(crate) fn load_parts(path: &Path, kernel: &Kernel) -> Result<Parts, String> {
    let mut src = Source::packed(path)?;
    let config = src.file("config.json")?;
    let cfg = Config::parse(&config)?;
    let tokens =
        Tokenizer::from_files(&src.file("vocab.json")?, &src.file("merges.txt")?, &src.file("tokenizer_config.json")?)?;
    let encoder = Encoder::load(kernel, &mut src, &cfg)?;
    let decoder = Decoder::load(kernel, &mut src, &cfg)?;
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
    Decoder::load(&kernel, &mut src, &cfg)?;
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

impl Recognizer {
    /// Load from a file [`pack`] wrote.
    pub fn load(path: &Path, threads: usize) -> Result<Self, String> {
        let pool = pool(threads, "asr")?;
        let kernel = Kernel::default();
        let Parts { cfg, tokens, encoder, decoder, .. } = pool.install(|| load_parts(path, &kernel))?;
        let id = |s: &str| tokens.special_id(s).ok_or(format!("tokenizer lacks {s}"));
        let special = Special {
            im_start: id("<|im_start|>")?,
            im_end: id("<|im_end|>")?,
            end_of_text: id("<|endoftext|>")?,
            asr_text: id("<asr_text>")?,
            newline: *tokens.encode_word("\n").first().ok_or("no newline token")?,
        };
        Ok(Recognizer { encoder, decoder, tokens, kernel, mel: Mel::new(cfg.mels), pool, special })
    }

    pub fn kernel(&self) -> &str {
        self.kernel.name()
    }

    pub fn bytes(&self) -> usize {
        self.encoder.bytes() + self.decoder.bytes()
    }

    /// Transcribe 16 kHz mono sound. `language`, when given (one of
    /// [`LANGUAGES`]), is told to the model rather than guessed. `stop` is
    /// asked between tokens and ends early when it says so.
    pub fn transcribe(&self, sound: &[f32], language: Option<&str>, stop: &(dyn Fn() -> bool + Sync)) -> Transcript {
        self.pool.install(|| self.run(sound, language, stop))
    }

    /// The audio vectors alone, `[tokens][hidden]` (for timing and tests).
    pub fn encode(&self, sound: &[f32]) -> Vec<f32> {
        self.pool.install(|| {
            let frames = Mel::frames(sound.len());
            self.encoder.forward(&self.kernel, &self.mel.picture(sound), frames)
        })
    }

    /// The encoder's convolutions and positions alone (for checking).
    pub fn encode_front(&self, sound: &[f32]) -> Vec<f32> {
        self.pool.install(|| {
            let frames = Mel::frames(sound.len());
            self.encoder.front(&self.kernel, &self.mel.picture(sound), frames).0
        })
    }

    fn prompt(&self, language: Option<&str>) -> (Vec<u32>, Vec<u32>) {
        let s = self.special;
        let t = &self.tokens;
        let cfg = &self.decoder.cfg;
        let mut head = vec![s.im_start];
        head.extend(t.encode_word("system"));
        head.extend([s.newline, s.im_end, s.newline, s.im_start]);
        head.extend(t.encode_word("user"));
        head.extend([s.newline, cfg.audio_start]);
        let mut tail = vec![cfg.audio_end, s.im_end, s.newline, s.im_start];
        tail.extend(t.encode_word("assistant"));
        tail.push(s.newline);
        if let Some(l) = language {
            tail.extend(t.encode(&format!("language {l}")));
            tail.push(s.asr_text);
        }
        (head, tail)
    }

    /// The prompt's ids with `audio` placeholders, as the processor builds it.
    pub fn prompt_ids(&self, audio: usize, language: Option<&str>) -> Vec<u32> {
        let (mut head, tail) = self.prompt(language);
        head.extend(std::iter::repeat_n(self.decoder.cfg.audio_token, audio));
        head.extend(tail);
        head
    }

    fn run(&self, sound: &[f32], language: Option<&str>, stop: &(dyn Fn() -> bool + Sync)) -> Transcript {
        let k = &self.kernel;
        let frames = Mel::frames(sound.len());
        if frames == 0 {
            return Transcript::default();
        }
        let clock = std::time::Instant::now();
        let audio = self.encoder.forward(k, &self.mel.picture(sound), frames);
        let encode = clock.elapsed().as_secs_f32();
        let (head, tail) = self.prompt(language);
        let mut x = Vec::new();
        self.decoder.embed(&head, &mut x);
        x.extend_from_slice(&audio);
        self.decoder.embed(&tail, &mut x);
        let rows = x.len() / self.decoder.cfg.hidden;
        let mut cache = self.decoder.cache();
        let mut last = self.decoder.forward(k, x, &mut cache, &[rows - 1]);
        let prompt = clock.elapsed().as_secs_f32() - encode;
        let budget = 48 + sound.len() * 12 / RATE;
        let mut said: Vec<u32> = Vec::new();
        while said.len() < budget && !stop() {
            let logits = self.decoder.logits(k, &last);
            let next = argmax(&logits) as u32;
            if next == self.special.im_end || next == self.special.end_of_text {
                break;
            }
            said.push(next);
            if looping(&mut said) {
                break;
            }
            let mut e = Vec::new();
            self.decoder.embed(&[next], &mut e);
            last = self.decoder.forward(k, e, &mut cache, &[0]);
        }
        let write = clock.elapsed().as_secs_f32() - encode - prompt;
        Transcript { took: Took { encode, prompt, write, tokens: said.len() }, ..self.parse(&said, language) }
    }

    fn parse(&self, ids: &[u32], language: Option<&str>) -> Transcript {
        let (meta, text) = match ids.iter().position(|&i| i == self.special.asr_text) {
            Some(p) => (&ids[..p], &ids[p + 1..]),
            None if language.is_some() => (&[][..], ids),
            None => (&[][..], ids),
        };
        let meta = self.tokens.decode(meta);
        let named = meta.lines().find_map(|l| l.trim().strip_prefix("language ")).map(|l| l.trim().to_owned());
        let language = language.map(str::to_owned).or(named).unwrap_or_default();
        if language.eq_ignore_ascii_case("none") {
            return Transcript::default();
        }
        Transcript { language, text: self.tokens.decode(text).trim().to_owned(), took: Took::default() }
    }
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

/// Decoding that has fallen into a loop: the last few tokens repeated 20
/// times over. The repeats are cut back to one and decoding stops, as the
/// reference cleans its output, without spending the tokens first.
fn looping(said: &mut Vec<u32>) -> bool {
    const TIMES: usize = 20;
    for n in 1..=20 {
        if said.len() < n * TIMES {
            break;
        }
        let tail = &said[said.len() - n * TIMES..];
        if tail.chunks_exact(n).all(|c| c == &tail[..n]) {
            let keep = said.len() - n * (TIMES - 1);
            said.truncate(keep);
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_a_loop_and_keeps_one_round() {
        let mut said = vec![1, 2];
        said.extend([7, 8, 9].repeat(20));
        assert!(looping(&mut said));
        assert_eq!(said, vec![1, 2, 7, 8, 9]);
        let mut fine = vec![5; 19];
        assert!(!looping(&mut fine));
    }

    #[test]
    fn small_machines_get_the_small_model() {
        let phone =
            Device { fast_cores: 4, cores: 8, memory: Some(4 << 30), available: Some(1_500 << 20), int8: Int8::Dot };
        assert_eq!(Plan::for_device(&phone).size, Size::Small);
        let flagship =
            Device { fast_cores: 6, cores: 8, memory: Some(12 << 30), available: Some(6 << 30), int8: Int8::Matrix };
        assert_eq!(Plan::for_device(&flagship), Plan { size: Size::Large, threads: 6 });
    }
}
