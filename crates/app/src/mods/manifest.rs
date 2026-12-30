//! The text files inside the app's formats: `key = value` lines under `[section]` heads, `#` starting a note.

/// The most a manifest may be, in bytes, lines and letters of one value.
const MOST: usize = 64 << 10;
const LINES: usize = 4000;
const VALUE: usize = 512;

/// A manifest's values by their full key, `section.key`, all in lower case; later lines win.
#[derive(Debug, Default, PartialEq)]
pub struct Manifest {
    pairs: Vec<(String, String)>,
}

fn word(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

impl Manifest {
    /// Reads `bytes`; lines that are not a key and value are passed over, never an error.
    pub fn parse(bytes: &[u8]) -> Self {
        let text = String::from_utf8_lossy(&bytes[..bytes.len().min(MOST)]);
        let (mut section, mut pairs) = (String::new(), Vec::<(String, String)>::new());
        for line in text.lines().take(LINES) {
            let line = line.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with(['#', ';']) {
                continue;
            }
            if let Some(head) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                let head = head.trim().to_ascii_lowercase();
                section = if word(&head) { head } else { "?".into() };
                continue;
            }
            let Some((k, v)) = line.split_once(['=', ':']) else { continue };
            let k = k.trim().to_ascii_lowercase();
            if !word(&k) || section == "?" {
                continue;
            }
            let key = if section.is_empty() { k } else { format!("{section}.{k}") };
            let v = value(v.trim());
            pairs.retain(|p| p.0 != key);
            pairs.push((key, v));
        }
        Self { pairs }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.pairs.iter().find(|p| p.0 == key).map(|p| p.1.as_str()).filter(|v| !v.is_empty())
    }

    /// The keys, in the order given.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.pairs.iter().map(|p| p.0.as_str())
    }

    /// A number at `key`, kept within `lo..=hi`; none when it is missing or not a finite number.
    pub fn number(&self, key: &str, lo: f32, hi: f32) -> Option<f32> {
        let v: f32 = self.get(key)?.trim_end_matches(['x', '%']).trim().parse().ok()?;
        v.is_finite().then(|| v.clamp(lo, hi))
    }
}

/// A value with its quotes taken off, or its trailing note when it has none.
fn value(v: &str) -> String {
    let v = match v.strip_prefix('"').and_then(|v| v.split_once('"')) {
        Some((inside, _)) => inside,
        None => v.split_once(" #").map_or(v, |x| x.0).trim(),
    };
    v.chars().filter(|c| !c.is_control()).take(VALUE).collect()
}

/// The text a manifest writes for `value`: quoted when a note mark or spaces at its ends would be lost.
pub fn quoted(value: &str) -> String {
    let clean: String = value.chars().filter(|c| !c.is_control() && *c != '"').take(VALUE).collect();
    if clean.contains('#') || clean.trim() != clean { format!("\"{clean}\"") } else { clean }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_take_their_section_and_notes_are_left_out() {
        let m = Manifest::parse(b"name = Night  # mine\n[dj]\naccent = #ff00aa\n[dj.deck]\na: \"#0af\"\n; note\n");
        assert_eq!(m.get("name"), Some("Night"));
        assert_eq!(m.get("dj.accent"), Some("#ff00aa"));
        assert_eq!(m.get("dj.deck.a"), Some("#0af"));
    }

    #[test]
    fn broken_lines_and_heads_are_passed_over() {
        let m = Manifest::parse(b"just words\n[bad head!]\nx = 1\n[ok]\n= 2\ny=3\n\xff\xfe\n");
        assert_eq!(m.get("x"), None);
        assert_eq!(m.get("ok.y"), Some("3"));
    }

    #[test]
    fn numbers_are_kept_within_their_range() {
        let m = Manifest::parse(b"a = 9\nb = -1\nc = nan\nd = 1.1x\n");
        assert_eq!(m.number("a", 0.5, 2.0), Some(2.0));
        assert_eq!(m.number("b", 0.5, 2.0), Some(0.5));
        assert_eq!(m.number("c", 0.5, 2.0), None);
        assert_eq!(m.number("d", 0.5, 2.0), Some(1.1));
    }

    #[test]
    fn a_quoted_value_reads_back_whole() {
        let v = quoted(" a # b ");
        assert_eq!(Manifest::parse(format!("k = {v}").as_bytes()).get("k"), Some(" a # b "));
    }

    #[test]
    fn random_bytes_never_panic() {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        for n in 0..2000 {
            let bytes: Vec<u8> = (0..n % 400)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    b"[]=:#\"\n ab.;\xff"[(x % 13) as usize]
                })
                .collect();
            let m = Manifest::parse(&bytes);
            for k in m.keys() {
                let _ = m.number(k, 0.0, 1.0);
            }
        }
    }
}
