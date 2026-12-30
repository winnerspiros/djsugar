//! What Prepare keeps per song beyond `store::Saved` (grid, hot cues, loops, colours, key): the DJ's marks, cue
//! names, memory cues, intro and outro, a comment and whether edits go into the file's own tags; and the
//! shortlist. One tab separated file beside `tracks.tsv`; the tag categories and the shortlist head it.

use std::collections::HashMap;

use super::marks::{Mark, tag_word};

/// The categories a new library starts with; the DJ adds more.
pub const CATEGORIES: [&str; 4] = ["Genre", "Vibe", "Situation", "Parts"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    /// Tags, the DJ's own energy and ready; changed in batches with undo by `marks::Marks`.
    pub mark: Mark,
    /// Each hot cue's name, A to H; empty for none.
    pub names: [String; 8],
    /// Memory cues, in seconds, in order.
    pub memory: Vec<f64>,
    /// Where the intro and the outro run, in seconds.
    pub intro: Option<(f64, f64)>,
    pub outro: Option<(f64, f64)>,
    pub comment: String,
    /// The comment, key and tempo are written into the file's tags too.
    pub write: bool,
}

#[derive(Debug)]
pub struct Notes {
    pub(super) tracks: HashMap<String, Note>,
    pub cats: Vec<String>,
    /// Songs held for later, in the order they were held.
    pub(super) shortlist: Vec<String>,
    pub rev: u64,
}

impl Default for Notes {
    fn default() -> Self {
        Self { tracks: HashMap::new(), cats: CATEGORIES.map(String::from).to_vec(), shortlist: Vec::new(), rev: 0 }
    }
}

const FILE: &str = "prep-notes.tsv";
/// Where marks were kept before they joined the notes.
const OLD_MARKS: &str = "prepare-marks.txt";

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
        let tags: Vec<String> = self.mark.tags.iter().map(|t| esc(t)).collect();
        format!(
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            esc(key),
            names.join("|"),
            memory.join(","),
            span(self.intro),
            span(self.outro),
            self.mark.energy.map_or(String::new(), |e| e.to_string()),
            u8::from(self.mark.ready),
            tags.join(","),
            u8::from(self.write),
            esc(&self.comment),
            self.mark.rating.map_or(String::new(), |r| r.to_string())
        )
    }

    fn parse(line: &str) -> Option<(String, Self)> {
        let f: Vec<&str> = line.split('\t').collect();
        // Notes kept before stars came have ten fields.
        let (rating, f) = if f.len() == 11 { (f[10], &f[..10]) } else { ("", &f[..]) };
        let [key, names, memory, intro, outro, energy, ready, tags, write, comment] = f[..] else { return None };
        let mut n = Self::default();
        for (slot, v) in n.names.iter_mut().zip(names.split('|')) {
            *slot = unesc(v);
        }
        n.memory = memory.split(',').filter_map(|v| v.parse().ok()).collect();
        n.intro = unspan(intro);
        n.outro = unspan(outro);
        n.mark.energy = energy.parse().ok().map(|e: u8| e.clamp(1, 10));
        n.mark.ready = ready == "1";
        n.mark.rating = rating.parse().ok().map(|r: u8| r.clamp(1, 5));
        n.mark.tags = tags.split(',').filter(|t| !t.is_empty()).map(|t| tag_word(&unesc(t))).collect();
        n.write = write == "1";
        n.comment = unesc(comment);
        Some((unesc(key), n))
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl Notes {
    /// Reads the kept file; marks kept by an older version in their own file are folded in once.
    pub fn open() -> Self {
        let Some(d) = crate::store::dir() else { return Self::default() };
        let mut n = Self::parse(&std::fs::read_to_string(d.join(FILE)).unwrap_or_default());
        let old = d.join(OLD_MARKS);
        if let Ok(text) = std::fs::read_to_string(&old) {
            n.fold_old_marks(&text);
            n.saved();
            let _ = std::fs::remove_file(old);
        }
        n
    }

    fn fold_old_marks(&mut self, text: &str) {
        for l in text.lines() {
            match l.split('\t').collect::<Vec<_>>().as_slice() {
                ["M", p, e, r, tags] => {
                    let tags = tags.split(',').filter(|t| !t.is_empty()).map(tag_word).collect();
                    let m = Mark {
                        tags,
                        energy: e.parse().ok().map(|e: u8| e.clamp(1, 10)),
                        ready: *r == "1",
                        rating: None,
                    };
                    self.set_mark(p, m);
                }
                ["S", p] if !self.shortlist.iter().any(|x| x == p) => self.shortlist.push((*p).to_string()),
                _ => {}
            }
        }
    }

    pub(super) fn parse(text: &str) -> Self {
        let mut n = Self::default();
        for line in text.lines() {
            if let Some(cats) = line.strip_prefix("#cats\t") {
                n.cats = cats.split('|').map(unesc).filter(|c| !c.is_empty()).collect();
            } else if let Some(p) = line.strip_prefix("#short\t") {
                n.shortlist.push(unesc(p));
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

    /// Sets a song's marks without writing the file; the caller saves once for a batch.
    pub(super) fn set_mark(&mut self, key: &str, mark: Mark) {
        let n = self.tracks.entry(key.to_string()).or_default();
        n.mark = mark;
        if n.is_empty() {
            self.tracks.remove(key);
        }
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

    pub(super) fn text(&self) -> String {
        let cats: Vec<String> = self.cats.iter().map(|c| esc(c)).collect();
        let mut out = format!("#cats\t{}\n", cats.join("|"));
        for p in &self.shortlist {
            out.push_str(&format!("#short\t{}\n", esc(p)));
        }
        let mut keys: Vec<&String> = self.tracks.keys().collect();
        keys.sort();
        for k in keys {
            out.push_str(&self.tracks[k].line(k));
        }
        out
    }

    pub(super) fn saved(&mut self) {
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
        let mark =
            Mark { tags: vec!["late-night".into(), "peak".into()], energy: Some(7), ready: true, rating: Some(4) };
        let mut n = Note { mark, write: true, ..Note::default() };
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
    fn old_marks_fold_into_the_notes() {
        let mut ns = Notes::default();
        ns.fold_old_marks("M\t/a.mp3\t8\t1\twarm,peak\nS\t/b.mp3\nS\t/b.mp3\n");
        let back = Notes::parse(&ns.text());
        assert_eq!(
            back.get("/a.mp3").mark,
            Mark { tags: vec!["warm".into(), "peak".into()], energy: Some(8), ready: true, rating: None }
        );
        assert_eq!(back.shortlist, vec!["/b.mp3".to_string()]);
    }

    #[test]
    fn a_note_kept_before_stars_came_still_reads() {
        let back = Notes::parse("/a.mp3\t\t\t\t\t6\t1\tpeak\t0\thi\n");
        let n = back.get("/a.mp3");
        assert_eq!((n.mark.energy, n.mark.ready, n.mark.rating, n.comment.as_str()), (Some(6), true, None, "hi"));
    }

    #[test]
    fn an_emptied_note_is_dropped_and_none_counts_as_a_change() {
        let mut ns = Notes::default();
        ns.put("a", Note::default());
        assert_eq!(ns.rev, 0);
        ns.put("a", Note { comment: "x".into(), ..Note::default() });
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
