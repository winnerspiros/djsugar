//! When each word is sung: Qwen3-ForcedAligner reads the sound and the words, with two timestamp slots after
//! each, in one pass; each slot's answer is a multiple of 80 ms (times put back in order by `repair` can fall
//! between). No writing, so it costs about what the recognizer's prompt does.

use crate::features::Mel;
use crate::linear::Kernel;
use crate::model::{Decoder, Encoder};
use crate::tokenizer::Tokenizer;
use std::path::Path;

/// The languages the aligner was trained on.
pub const LANGUAGES: [&str; 11] = [
    "Chinese",
    "Cantonese",
    "English",
    "German",
    "Spanish",
    "French",
    "Italian",
    "Portuguese",
    "Russian",
    "Korean",
    "Japanese",
];

/// A word and where it was sung, in seconds from the start of the sound.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub word: String,
    pub start: f64,
    pub end: f64,
}

pub struct Aligner {
    /// None where the NPU runs the networks: their weights, most of the file, are then never read.
    encoder: Option<Encoder>,
    decoder: Decoder,
    tokens: Tokenizer,
    kernel: Kernel,
    mel: Mel,
    pool: rayon::ThreadPool,
    stamp: u32,
    step: f64,
    #[cfg(target_os = "android")]
    npu: Option<crate::npu::Npu>,
}

impl std::fmt::Debug for Aligner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Aligner({} kernel, {} threads)", self.kernel.name(), self.pool.current_num_threads())
    }
}

impl Aligner {
    /// Load from a file [`crate::pack`] wrote, on `threads`. Without `cpu`, the networks' weights are left in the
    /// file, as only `use_npu` can then run it: on a phone they were 5 s of reading and most of a gigabyte.
    pub fn load(path: &Path, threads: usize, cpu: bool) -> Result<Self, String> {
        let pool = crate::pool(threads, "align")?;
        let kernel = Kernel::default();
        let crate::Parts { config, cfg, tokens, encoder, decoder } =
            pool.install(|| crate::load_parts(path, &kernel, cpu))?;
        let top: serde_json::Value = serde_json::from_slice(&config).map_err(|e| e.to_string())?;
        let stamp = top["timestamp_token_id"].as_u64().ok_or("config lacks timestamp_token_id")? as u32;
        let step = top["timestamp_segment_time"].as_f64().unwrap_or(80.0) / 1000.0;
        Ok(Aligner {
            encoder,
            decoder,
            tokens,
            kernel,
            mel: Mel::new(cfg.mels),
            pool,
            stamp,
            step,
            #[cfg(target_os = "android")]
            npu: None,
        })
    }

    /// Runs on the NPU from now on, with the parts and libraries in `dir`; Err, and the CPU kept, where it can't.
    #[cfg(target_os = "android")]
    pub fn use_npu(&mut self, dir: &Path) -> Result<(), String> {
        self.npu = Some(crate::npu::Npu::load(dir, self.decoder.cfg.hidden)?);
        Ok(())
    }

    /// Whether pieces go to the NPU.
    pub fn on_npu(&self) -> bool {
        #[cfg(target_os = "android")]
        return self.npu.is_some();
        #[cfg(not(target_os = "android"))]
        false
    }

    /// The encoder's rows for a piece, on the NPU where there is one. A piece it refuses is not run on the CPU:
    /// there it took minutes a song, so the words go to Whisper instead.
    fn encode(&self, mel: &[f32], frames: usize) -> Result<Vec<f32>, String> {
        #[cfg(target_os = "android")]
        if let Some(n) = &self.npu {
            let c = &self.decoder.cfg;
            return n.encode(mel, c.mels, frames, c.tokens(frames));
        }
        let encoder = self.encoder.as_ref().ok_or("the aligner was loaded for an NPU")?;
        Ok(encoder.forward(&self.kernel, mel, frames))
    }

    /// The text model's normed rows at `slots`.
    fn text(&self, x: Vec<f32>, slots: &[usize]) -> Result<Vec<f32>, String> {
        let h = self.decoder.cfg.hidden;
        #[cfg(target_os = "android")]
        if let Some(n) = &self.npu {
            let all = n.text(&x)?;
            return Ok(slots.iter().flat_map(|&r| all[r * h..][..h].iter().copied()).collect());
        }
        if self.encoder.is_none() {
            return Err("the aligner was loaded for an NPU".into());
        }
        let _ = h;
        Ok(self.decoder.forward(&self.kernel, x, &mut self.decoder.single_pass(), slots))
    }

    pub fn bytes(&self) -> usize {
        self.encoder.as_ref().map_or(0, Encoder::bytes) + self.decoder.bytes()
    }

    /// Place `words` (as [`words`] splits text) in 16 kHz mono `sound`.
    /// Sound longer than the classes reach (400 s) is not placed. Err where the NPU refused the piece.
    pub fn align(&self, sound: &[f32], words: &[String]) -> Result<Vec<Placed>, String> {
        if words.is_empty() || sound.len() < crate::features::HOP {
            return Ok(Vec::new());
        }
        self.pool.install(|| {
            let k = &self.kernel;
            let d = &self.decoder;
            let frames = Mel::frames(sound.len());
            let audio = self.encode(&self.mel.picture(sound), frames)?;
            let c = &d.cfg;
            let mut ids = vec![c.audio_start];
            let mut x = Vec::new();
            d.embed(&ids, &mut x);
            x.extend_from_slice(&audio);
            ids = vec![c.audio_end];
            for w in words {
                ids.extend(self.tokens.encode_pieces(w));
                ids.extend([self.stamp, self.stamp]);
            }
            d.embed(&ids, &mut x);
            let before = 1 + audio.len() / c.hidden;
            // Only the timestamp slots are scored.
            let slots: Vec<usize> =
                ids.iter().enumerate().filter(|&(_, &t)| t == self.stamp).map(|(i, _)| before + i).collect();
            let picked = self.text(x, &slots)?;
            let scores = d.logits(k, &picked);
            let classes = scores.len() / slots.len().max(1);
            // Repaired in whole milliseconds, as the reference does.
            let ms = (self.step * 1000.0).round() as i64;
            let raw: Vec<i64> = scores.chunks_exact(classes).map(|s| crate::argmax(s) as i64 * ms).collect();
            let fixed = repair(&raw);
            Ok(words
                .iter()
                .enumerate()
                .map(|(i, w)| Placed {
                    word: w.clone(),
                    start: fixed[2 * i] as f64 / 1000.0,
                    end: fixed[2 * i + 1] as f64 / 1000.0,
                })
                .collect())
        })
    }
}

fn kept(c: char) -> bool {
    c == '\'' || c.is_alphanumeric()
}

fn cjk(c: char) -> bool {
    matches!(u32::from(c), 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x20000..=0x2A6DF | 0x2A700..=0x2CEAF | 0xF900..=0xFAFF)
}

fn kana(c: char) -> bool {
    matches!(u32::from(c), 0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F)
}

/// A word in Greek letters as Latin ones, the way modern Greek says it, so the aligner, which never learned
/// Greek, hears it as a language it did: digraphs as their one sound, accents off. Other words come back as
/// they are.
pub fn romanize(word: &str) -> String {
    let plain: Vec<char> = word.chars().map(unaccented).collect();
    if !plain.iter().any(|&c| greek(c)) {
        return word.to_owned();
    }
    let at = |i: usize| plain.get(i).copied().unwrap_or(' ');
    let mut out = String::with_capacity(word.len() * 2);
    let mut i = 0;
    while i < plain.len() {
        let (c, next, first) = (plain[i], at(i + 1), i == 0);
        let pair = match (c, next) {
            ('ο', 'υ') => Some("u"),
            ('α', 'ι') => Some("e"),
            ('ε' | 'ο' | 'υ', 'ι') => Some("i"),
            ('μ', 'π') => Some(if first { "b" } else { "mb" }),
            ('ν', 'τ') => Some(if first { "d" } else { "nd" }),
            ('γ', 'κ') => Some(if first { "g" } else { "ng" }),
            ('γ', 'γ') => Some("ng"),
            ('τ', 'σ' | 'ς') => Some("ts"),
            ('τ', 'ζ') => Some("dz"),
            ('α', 'υ') if voiceless(at(i + 2)) => Some("af"),
            ('ε', 'υ') if voiceless(at(i + 2)) => Some("ef"),
            ('α', 'υ') => Some("av"),
            ('ε', 'υ') => Some("ev"),
            _ => None,
        };
        if let Some(p) = pair {
            out.push_str(p);
            i += 2;
            continue;
        }
        let soft = matches!(next, 'ε' | 'ι' | 'η' | 'υ');
        match c {
            'α' => out.push('a'),
            'β' => out.push('v'),
            'γ' if soft => out.push('y'),
            'γ' => out.push_str("gh"),
            'δ' => out.push('d'),
            'ε' => out.push('e'),
            'ζ' => out.push('z'),
            'η' | 'ι' | 'υ' => out.push('i'),
            'θ' => out.push_str("th"),
            'κ' => out.push('k'),
            'λ' => out.push('l'),
            'μ' => out.push('m'),
            'ν' => out.push('n'),
            'ξ' => out.push('x'),
            'ο' | 'ω' => out.push('o'),
            'π' => out.push('p'),
            'ρ' => out.push('r'),
            'σ' | 'ς' => out.push('s'),
            'τ' => out.push('t'),
            'φ' => out.push('f'),
            'χ' => out.push('h'),
            'ψ' => out.push_str("ps"),
            c => out.push(c),
        }
        i += 1;
    }
    out
}

/// Whether `c` is a Greek letter.
pub fn greek(c: char) -> bool {
    matches!(u32::from(c), 0x370..=0x3FF | 0x1F00..=0x1FFF)
}

/// Whether αυ or ευ before `c` sounds af or ef.
fn voiceless(c: char) -> bool {
    matches!(c, 'θ' | 'κ' | 'ξ' | 'π' | 'σ' | 'ς' | 'τ' | 'φ' | 'χ' | 'ψ' | ' ')
}

/// A Greek letter in lower case without its accent or diaeresis.
fn unaccented(c: char) -> char {
    match c.to_lowercase().next().unwrap_or(c) {
        'ά' | 'ᾶ' | 'ὰ' | 'ἀ' | 'ἁ' => 'α',
        'έ' | 'ὲ' | 'ἐ' | 'ἑ' => 'ε',
        'ή' | 'ῆ' | 'ὴ' | 'ἠ' | 'ἡ' => 'η',
        'ί' | 'ϊ' | 'ΐ' | 'ῖ' | 'ὶ' | 'ἰ' | 'ἱ' => 'ι',
        'ό' | 'ὸ' | 'ὀ' | 'ὁ' => 'ο',
        'ύ' | 'ϋ' | 'ΰ' | 'ῦ' | 'ὺ' | 'ὐ' | 'ὑ' => 'υ',
        'ώ' | 'ῶ' | 'ὼ' | 'ὠ' | 'ὡ' => 'ω',
        c => crate::roman::greek_base(c),
    }
}

/// Text to the words the aligner places: punctuation dropped, split at
/// spaces, each CJK character (and, for Japanese, each kana) on its own.
pub fn words(text: &str, language: &str) -> Vec<String> {
    let japanese = language.eq_ignore_ascii_case("japanese");
    let mut out = Vec::new();
    for seg in text.split_whitespace() {
        let mut buf = String::new();
        for c in seg.chars().filter(|&c| kept(c)) {
            if cjk(c) || (japanese && kana(c)) {
                if !buf.is_empty() {
                    out.push(std::mem::take(&mut buf));
                }
                out.push(c.to_string());
            } else {
                buf.push(c);
            }
        }
        if !buf.is_empty() {
            out.push(buf);
        }
    }
    out
}

/// Times that run backwards are model slips: keep the longest run that only
/// goes forward, and fill the rest from its neighbours (the nearer one for
/// one or two slips, evenly between them for more), as the reference does.
fn repair(t: &[i64]) -> Vec<i64> {
    let n = t.len();
    if n == 0 {
        return Vec::new();
    }
    let (mut best, mut parent) = (vec![1usize; n], vec![usize::MAX; n]);
    for i in 1..n {
        for j in 0..i {
            if t[j] <= t[i] && best[j] + 1 > best[i] {
                best[i] = best[j] + 1;
                parent[i] = j;
            }
        }
    }
    let top = *best.iter().max().unwrap_or(&1);
    let mut i = best.iter().position(|&b| b == top).unwrap_or(0);
    let mut normal = vec![false; n];
    loop {
        normal[i] = true;
        if parent[i] == usize::MAX {
            break;
        }
        i = parent[i];
    }
    let mut out = t.to_vec();
    let mut i = 0;
    while i < n {
        if normal[i] {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < n && !normal[j] {
            j += 1;
        }
        let left = (0..i).rev().find(|&k| normal[k]).map(|k| out[k]);
        let right = (j..n).find(|&k| normal[k]).map(|k| out[k]);
        let count = j - i;
        for (k, slot) in out.iter_mut().enumerate().take(j).skip(i) {
            *slot = match (left, right) {
                (Some(l), Some(r)) if count <= 2 => {
                    if k + 1 - i <= j - k {
                        l
                    } else {
                        r
                    }
                }
                (Some(l), Some(r)) => {
                    let step = (r - l) as f64 / (count + 1) as f64;
                    (l as f64 + step * (k - i + 1) as f64) as i64
                }
                (Some(l), None) => l,
                (None, Some(r)) => r,
                (None, None) => *slot,
            };
        }
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run with `QASR_ALIGNER` naming a packed aligner, as `~/qasr/models/packed/qwen3-forced-aligner-0.6b.bin`.
    #[test]
    #[ignore = "a model file of one's own"]
    fn loads_for_an_npu_without_the_networks() {
        let Some(path) = std::env::var_os("QASR_ALIGNER").map(std::path::PathBuf::from) else { return };
        let t = std::time::Instant::now();
        let light = Aligner::load(&path, 1, false).unwrap();
        let (light_ms, light_mb) = (t.elapsed().as_millis(), light.bytes() >> 20);
        assert!(light.align(&vec![0.1; 32_000], &["la".to_owned()]).is_err(), "never run on the CPU");
        drop(light);
        let t = std::time::Instant::now();
        let full = Aligner::load(&path, 1, true).unwrap();
        println!(
            "for an NPU {light_ms} ms, {light_mb} MB; whole {} ms, {} MB",
            t.elapsed().as_millis(),
            full.bytes() >> 20
        );
        assert!(light_mb * 4 < full.bytes() >> 20);
    }

    #[test]
    fn splits_like_the_reference() {
        assert_eq!(words("Hello, world! It's 2 o'clock.", "English"), ["Hello", "world", "It's", "2", "o'clock"]);
        assert_eq!(words("我爱DJ Sugar", "Chinese"), ["我", "爱", "DJ", "Sugar"]);
    }

    #[test]
    fn repairs_slips() {
        assert_eq!(repair(&[1, 2, 9, 3, 4]), [1, 2, 2, 3, 4]);
        assert_eq!(repair(&[0, 10, 1, 1, 1, 20]), [0, 0, 1, 1, 1, 20]);
        assert_eq!(repair(&[0, 30, 31, 32, 1, 2, 3, 4, 40]), [0, 0, 0, 0, 1, 2, 3, 4, 40]);
        assert_eq!(repair(&[0, 80, 81, 82, 40, 41, 42, 43, 90]), [0, 10, 20, 30, 40, 41, 42, 43, 90]);
        // Milliseconds, as the reference repairs them: 2480 + 520 / 4 * k.
        assert_eq!(
            repair(&[2480, 9000, 9080, 9160, 3000, 3080, 3160, 3240]),
            [2480, 2610, 2740, 2870, 3000, 3080, 3160, 3240]
        );
        assert_eq!(repair(&[5, 6, 7]), [5, 6, 7]);
    }
}

#[cfg(test)]
mod romanize_tests {
    use super::romanize;

    #[test]
    fn greek_is_written_as_it_is_said() {
        assert_eq!(romanize("Παγκόσμια"), "pangosmia");
        assert_eq!(romanize("ψεύτη"), "psefti");
        assert_eq!(romanize("μπαίνω"), "beno");
        assert_eq!(romanize("ντουλάπα"), "dulapa");
        assert_eq!(romanize("αυγή"), "avyi");
        assert_eq!(romanize("Hello"), "Hello");
    }

    #[test]
    fn reads_polytonic_greek_as_modern() {
        assert_eq!(romanize("ὥρα"), "ora");
        assert_eq!(romanize("ᾄδω"), "ado");
    }
}
