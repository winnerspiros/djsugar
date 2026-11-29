//! When each word is sung: Qwen3-ForcedAligner reads the sound and the
//! words, with two timestamp slots after each, in one pass; each slot's
//! answer is a multiple of 80 ms (times put back in order by [`repair`]
//! can fall between). No writing, so it costs about what the recognizer's
//! prompt does.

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
    encoder: Encoder,
    decoder: Decoder,
    tokens: Tokenizer,
    kernel: Kernel,
    mel: Mel,
    pool: rayon::ThreadPool,
    stamp: u32,
    step: f64,
}

impl std::fmt::Debug for Aligner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Aligner({} kernel, {} threads)", self.kernel.name(), self.pool.current_num_threads())
    }
}

impl Aligner {
    /// Load as [`crate::Recognizer::load`] does.
    pub fn load(path: &Path, threads: usize) -> Result<Self, String> {
        let pool = crate::pool(threads, "align")?;
        let kernel = Kernel::default();
        let crate::Parts { config, cfg, tokens, encoder, decoder } =
            pool.install(|| crate::load_parts(path, &kernel))?;
        let top: serde_json::Value = serde_json::from_slice(&config).map_err(|e| e.to_string())?;
        let stamp = top["timestamp_token_id"].as_u64().ok_or("config lacks timestamp_token_id")? as u32;
        let step = top["timestamp_segment_time"].as_f64().unwrap_or(80.0) / 1000.0;
        Ok(Aligner { encoder, decoder, tokens, kernel, mel: Mel::new(cfg.mels), pool, stamp, step })
    }

    pub fn bytes(&self) -> usize {
        self.encoder.bytes() + self.decoder.bytes()
    }

    /// Place `words` (as [`words`] splits text) in 16 kHz mono `sound`.
    /// Sound longer than the classes reach (400 s) is not placed.
    pub fn align(&self, sound: &[f32], words: &[String]) -> Vec<Placed> {
        if words.is_empty() || sound.len() < crate::features::HOP {
            return Vec::new();
        }
        self.pool.install(|| {
            let k = &self.kernel;
            let d = &self.decoder;
            let frames = Mel::frames(sound.len());
            let audio = self.encoder.forward(k, &self.mel.picture(sound), frames);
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
            let mut cache = d.single_pass();
            // Only the timestamp slots are scored.
            let slots: Vec<usize> =
                ids.iter().enumerate().filter(|&(_, &t)| t == self.stamp).map(|(i, _)| before + i).collect();
            let picked = d.forward(k, x, &mut cache, &slots);
            let scores = d.logits(k, &picked);
            let classes = scores.len() / slots.len().max(1);
            // Repaired in whole milliseconds, as the reference does.
            let ms = (self.step * 1000.0).round() as i64;
            let raw: Vec<i64> = scores.chunks_exact(classes).map(|s| crate::argmax(s) as i64 * ms).collect();
            let fixed = repair(&raw);
            words
                .iter()
                .enumerate()
                .map(|(i, w)| Placed {
                    word: w.clone(),
                    start: fixed[2 * i] as f64 / 1000.0,
                    end: fixed[2 * i + 1] as f64 / 1000.0,
                })
                .collect()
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
