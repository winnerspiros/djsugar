//! Qwen's byte-level BPE: enough of it to read what the model writes and to
//! spell the words the aligner is given (each word on its own, which is how
//! the aligner reads them, so no pre-tokenizer pattern is needed).

use std::collections::HashMap;

#[derive(Debug)]
pub struct Tokenizer {
    ids: HashMap<String, u32>,
    pieces: Vec<String>,
    ranks: HashMap<(String, String), usize>,
    /// Ids at or past this are special tokens.
    pub special: u32,
    named: HashMap<String, u32>,
    byte_char: [char; 256],
    char_byte: HashMap<char, u8>,
}

/// GPT-2's map from bytes to printable characters.
fn byte_chars() -> [char; 256] {
    let mut printable: Vec<u32> = (u32::from('!')..=u32::from('~')).chain(0xA1..=0xAC).chain(0xAE..=0xFF).collect();
    let mut map = ['\0'; 256];
    let mut extra = 0;
    for b in 0..256u32 {
        let c = if printable.contains(&b) {
            b
        } else {
            extra += 1;
            255 + extra
        };
        map[b as usize] = char::from_u32(c).unwrap_or('?');
    }
    printable.clear();
    map
}

impl Tokenizer {
    /// From the published `vocab.json`, `merges.txt` and
    /// `tokenizer_config.json`.
    pub fn from_files(vocab: &[u8], merges: &[u8], config: &[u8]) -> Result<Self, String> {
        let vocab: HashMap<String, u32> = serde_json::from_slice(vocab).map_err(|e| e.to_string())?;
        let merges = std::str::from_utf8(merges).map_err(|e| e.to_string())?;
        let ranks = merges
            .lines()
            .filter(|l| !l.starts_with("#version"))
            .filter_map(|l| l.split_once(' '))
            .enumerate()
            .map(|(i, (a, b))| ((a.to_owned(), b.to_owned()), i))
            .collect();
        let special = vocab.values().max().map_or(0, |m| m + 1);
        let mut pieces = vec![String::new(); special as usize];
        for (p, &i) in &vocab {
            pieces[i as usize] = p.clone();
        }
        // Special tokens live in the tokenizer config, not the vocabulary.
        let config: serde_json::Value = serde_json::from_slice(config).map_err(|e| e.to_string())?;
        let named = config["added_tokens_decoder"]
            .as_object()
            .map(|m| {
                m.iter().filter_map(|(id, t)| Some((t["content"].as_str()?.to_owned(), id.parse().ok()?))).collect()
            })
            .unwrap_or_default();
        let byte_char = byte_chars();
        let char_byte = byte_char.iter().enumerate().map(|(b, &c)| (c, b as u8)).collect();
        Ok(Tokenizer { ids: vocab, pieces, ranks, special, named, byte_char, char_byte })
    }

    pub fn special_id(&self, name: &str) -> Option<u32> {
        self.named.get(name).copied()
    }

    /// The text of ordinary tokens; special ones are skipped.
    pub fn decode(&self, ids: &[u32]) -> String {
        let mut bytes = Vec::new();
        for &id in ids {
            if let Some(p) = self.pieces.get(id as usize) {
                bytes.extend(p.chars().filter_map(|c| self.char_byte.get(&c)));
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// One word (with its leading space, if any) to tokens.
    pub fn encode_word(&self, word: &str) -> Vec<u32> {
        let mut parts: Vec<String> = word.bytes().map(|b| self.byte_char[b as usize].to_string()).collect();
        while parts.len() > 1 {
            let best = (0..parts.len() - 1)
                .filter_map(|i| self.ranks.get(&(parts[i].clone(), parts[i + 1].clone())).map(|&r| (r, i)))
                .min();
            let Some((_, i)) = best else { break };
            let joined = format!("{}{}", parts[i], parts[i + 1]);
            parts[i] = joined;
            parts.remove(i + 1);
        }
        parts.iter().filter_map(|p| self.ids.get(p).copied()).collect()
    }

    /// A word with no space before it, split as Qwen's pre-tokenizer splits
    /// such text (contractions apart, digits one by one, letter runs with
    /// one leading mark), each piece then spelled.
    pub fn encode_pieces(&self, word: &str) -> Vec<u32> {
        const SUFFIXES: [&str; 7] = ["'s", "'t", "'re", "'ve", "'m", "'ll", "'d"];
        let chars: Vec<char> = word.chars().collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            let rest: String = chars[i..].iter().collect::<String>().to_lowercase();
            let start = i;
            if let Some(s) = SUFFIXES.iter().find(|s| rest.starts_with(*s)) {
                i += s.chars().count();
            } else if chars[i].is_numeric() {
                i += 1;
            } else if chars[i].is_alphabetic()
                || (i + 1 < chars.len() && !chars[i].is_alphanumeric() && chars[i + 1].is_alphabetic())
            {
                i += 1;
                while i < chars.len() && chars[i].is_alphabetic() {
                    i += 1;
                }
            } else {
                while i < chars.len() && !chars[i].is_alphanumeric() {
                    i += 1;
                }
            }
            let piece: String = chars[start..i].iter().collect();
            out.extend(self.encode_word(&piece));
        }
        out
    }

    /// Text split at spaces, each word spelled with its space, as the
    /// pre-tokenizer does for plain words.
    pub fn encode(&self, text: &str) -> Vec<u32> {
        let mut out = Vec::new();
        for (i, w) in text.split(' ').enumerate() {
            if w.is_empty() {
                continue;
            }
            let w = if i == 0 { w.to_owned() } else { format!(" {w}") };
            out.extend(self.encode_word(&w));
        }
        out
    }
}
