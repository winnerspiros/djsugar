//! What the track editor keeps per song beyond `store::Saved` (grid, hot cues, loops, colours, key): cue names,
//! memory cues, intro and outro, energy, a comment and whether edits go into the file's own tags. One tab
//! separated file beside `tracks.tsv`; the tag categories head it.

use std::collections::HashMap;

/// The categories a new library starts with; the DJ adds more.
pub const CATEGORIES: [&str; 4] = ["Genre", "Vibe", "Situation", "Parts"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    /// Each hot cue's name, A to H; empty for none.
    pub names: [String; 8],
    /// Memory cues, in seconds, in order.
    pub memory: Vec<f64>,
    /// Where the intro and the outro run, in seconds.
    pub intro: Option<(f64, f64)>,
    pub outro: Option<(f64, f64)>,
    /// 1 to 10; 0 for not given.
    pub energy: u8,
    pub comment: String,
    /// The comment, key and tempo are written into the file's tags too.
    pub write: bool,
}

#[derive(Debug)]
pub struct Notes {
    tracks: HashMap<String, Note>,
    pub cats: Vec<String>,
    pub rev: u64,
}

impl Default for Notes {
    fn default() -> Self {
        Self { tracks: HashMap::new(), cats: CATEGORIES.map(String::from).to_vec(), rev: 0 }
    }
}

const FILE: &str = "prep-notes.tsv";

/// Escapes what splits the file's fields: tabs, lines, bars and commas.
fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\t' => o.push_str("\\t"),
            '\n' => o.push_str("\\n"),
            '|' => o.push_str("\\p"),
            ',' => o.push_str("\\c"),
            c => o.push(c),
        }
    }
    o
}

fn unesc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('t') => o.push('\t'),
            Some('n') => o.push('\n'),
            Some('p') => o.push('|'),
            Some('c') => o.push(','),
            Some(c) => o.push(c),
            None => {}
        }
    }
    o
}

fn span(v: Option<(f64, f64)>) -> String {
    v.map_or_else(|| "-".into(), |(a, b)| format!("{a:.3},{b:.3}"))
}

fn unspan(s: &str) -> Option<(f64, f64)> {
    let (a, b) = s.split_once(',')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

impl Note {
    fn line(&self, key: &str) -> String {
        let names: Vec<String> = self.names.iter().map(|n| esc(n)).collect();
        let memory: Vec<String> = self.memory.iter().map(|m| format!("{m:.3}")).collect();
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            esc(key),
            names.join("|"),
            memory.join(","),
            span(self.intro),
            span(self.outro),
            self.energy,
            u8::from(self.write),
            esc(&self.comment)
        )
    }

    fn parse(line: &str) -> Option<(String, Self)> {
        let f: Vec<&str> = line.split('\t').collect();
        let [key, names, memory, intro, outro, energy, write, comment] = f[..] else { return None };
        let mut n = Self::default();
        for (slot, v) in n.names.iter_mut().zip(names.split('|')) {
            *slot = unesc(v);
        }
        n.memory = memory.split(',').filter_map(|v| v.parse().ok()).collect();
        n.intro = unspan(intro);
        n.outro = unspan(outro);
        n.energy = energy.parse().unwrap_or(0).min(10);
        n.write = write == "1";
        n.comment = unesc(comment);
        Some((unesc(key), n))
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl Notes {
    pub fn open() -> Self {
        let text = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join(FILE)).ok()).unwrap_or_default();
        Self::parse(&text)
    }

    fn parse(text: &str) -> Self {
        let mut n = Self::default();
        for line in text.lines() {
            if let Some(cats) = line.strip_prefix("#cats\t") {
                n.cats = cats.split('|').map(unesc).filter(|c| !c.is_empty()).collect();
            } else if let Some((k, v)) = Note::parse(line) {
                n.tracks.insert(k, v);
            }
        }
        n
    }

    pub fn get(&self, key: &str) -> Note {
        self.tracks.get(key).cloned().unwrap_or_default()
    }

    pub fn put(&mut self, key: &str, note: Note) {
        if self.tracks.get(key).map_or(note.is_empty(), |n| *n == note) {
            return;
        }
        if note.is_empty() {
            self.tracks.remove(key);
        } else {
            self.tracks.insert(key.to_string(), note);
        }
        self.saved();
    }

    pub fn add_category(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() || name.contains(':') || self.cats.iter().any(|c| c.eq_ignore_ascii_case(name)) {
            return false;
        }
        self.cats.push(name.to_string());
        self.saved();
        true
    }

    fn text(&self) -> String {
        let cats: Vec<String> = self.cats.iter().map(|c| esc(c)).collect();
        let mut out = format!("#cats\t{}\n", cats.join("|"));
        let mut keys: Vec<&String> = self.tracks.keys().collect();
        keys.sort();
        for k in keys {
            out.push_str(&self.tracks[k].line(k));
        }
        out
    }

    fn saved(&mut self) {
        self.rev += 1;
        let Some(d) = crate::store::dir() else { return };
        let text = self.text();
        std::thread::spawn(move || {
            static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _one = WRITING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = std::fs::create_dir_all(&d);
            let tmp = d.join(format!("{FILE}.new"));
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(tmp, d.join(FILE));
            }
        });
    }
}

/// A tag's category and value from its library name, "Vibe: dark"; one with no category is free.
pub fn split_tag(name: &str) -> (Option<&str>, &str) {
    match name.split_once(": ") {
        Some((c, v)) if !c.is_empty() && !v.is_empty() => (Some(c), v),
        _ => (None, name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_comes_back_as_it_was_kept_odd_characters_and_all() {
        let mut ns = Notes::default();
        let mut n = Note { energy: 7, write: true, ..Note::default() };
        n.names[0] = "Drop | big, loud".into();
        n.names[7] = "tab\there".into();
        n.memory = vec![12.5, 64.0];
        n.intro = Some((0.0, 15.25));
        n.outro = Some((180.0, 200.0));
        n.comment = "two\nlines \\ back".into();
        ns.put("/music/a\tb.mp3", n.clone());
        assert!(ns.add_category("Crowd"));
        assert!(!ns.add_category("crowd"), "a category is named once");
        assert!(!ns.add_category("a: b"), "a colon would split its tags");
        let back = Notes::parse(&ns.text());
        assert_eq!(back.get("/music/a\tb.mp3"), n);
        assert_eq!(back.cats.last().map(String::as_str), Some("Crowd"));
    }

    #[test]
    fn an_emptied_note_is_dropped_and_none_counts_as_a_change() {
        let mut ns = Notes::default();
        ns.put("a", Note::default());
        assert_eq!(ns.rev, 0);
        ns.put("a", Note { energy: 3, ..Note::default() });
        ns.put("a", Note::default());
        assert_eq!(ns.rev, 2);
        assert!(!ns.text().contains("\na\t"));
    }

    #[test]
    fn tags_split_into_category_and_value() {
        assert_eq!(split_tag("Vibe: dark"), (Some("Vibe"), "dark"));
        assert_eq!(split_tag("warm up"), (None, "warm up"));
        assert_eq!(split_tag(": x"), (None, ": x"));
    }
}
