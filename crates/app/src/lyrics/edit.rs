//! The lyrics editor's words: lines and the parts they open, changed with undo and redo, timed by tap, nudge and
//! offset, held against what is heard, and read from and written to LRC (by line or by word), SRT, WebVTT and text.

use std::path::{Path, PathBuf};

use djsugar_engine::lyrics::{self as lrc, Line, Word};

/// The parts a line can open, as the editor offers them in turn.
pub const PARTS: [&str; 7] = ["Intro", "Verse", "Pre-chorus", "Chorus", "Bridge", "Hook", "Outro"];

/// How far a line may sit from where it is heard before the check flags it, in seconds.
pub const OFF: f64 = 0.25;

/// Undo steps kept.
const STEPS: usize = 200;

/// Where the part a line opens is kept in an `.lrc`: `[re:DJ Sugar part <line>|<name>]`.
const PART_TAG: &str = "[re:DJ Sugar part ";

/// One line and the part it opens, if it opens one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub line: Line,
    pub part: Option<String>,
}

impl Row {
    pub fn of(text: &str) -> Self {
        Self { line: Line { text: text.into(), ..Line::default() }, part: None }
    }
}

/// A line, or one word of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Line(usize),
    Word(usize, usize),
}

impl Pick {
    pub fn line(self) -> usize {
        match self {
            Pick::Line(i) | Pick::Word(i, _) => i,
        }
    }
}

/// The words being edited, with what came before each change.
#[derive(Debug, Default)]
pub struct Doc {
    pub rows: Vec<Row>,
    undo: Vec<Vec<Row>>,
    redo: Vec<Vec<Row>>,
    /// Changed since last saved.
    pub changed: bool,
}

/// `text` cut into words, each with the space after it, so they join back into the line.
pub fn pieces(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut gap = true;
    for c in text.chars() {
        if c.is_whitespace() {
            if let Some(w) = out.last_mut() {
                w.push(c);
            }
            gap = true;
        } else {
            if gap || out.is_empty() {
                out.push(String::new());
            }
            gap = false;
            if let Some(w) = out.last_mut() {
                w.push(c);
            }
        }
    }
    out
}

/// Words for `text`, timed from what `old` had: the same times when the count of words holds, else spread by
/// length over the stretch the old words took. None of either: no word times.
fn rewords(old: &Line, text: &str) -> Vec<Word> {
    let new = pieces(text);
    if old.words.is_empty() || new.is_empty() {
        return Vec::new();
    }
    if old.words.len() == new.len() {
        return old.words.iter().zip(new).map(|(w, text)| Word { start: w.start, text }).collect();
    }
    let from = old.words[0].start;
    let last = old.words.last().map_or(from, |w| w.start + lrc::word_length(w.text.trim().chars().count()));
    let to = old.end.unwrap_or(last).max(from);
    spread_words(new, from, to)
}

fn spread_words(new: Vec<String>, from: f64, to: f64) -> Vec<Word> {
    let all: usize = new.iter().map(|w| w.chars().count()).sum::<usize>().max(1);
    let mut before = 0;
    new.into_iter()
        .map(|text| {
            let start = from + (to - from) * before as f64 / all as f64;
            before += text.chars().count();
            Word { start, text }
        })
        .collect()
}

/// `line` with every time moved by `by` seconds, none before the start.
fn moved(line: &mut Line, by: f64) {
    let on = |t: f64| (t + by).max(0.0);
    line.start = line.start.map(on);
    line.end = line.end.map(on);
    for w in &mut line.words {
        w.start = on(w.start);
    }
}

impl Doc {
    pub fn new(rows: Vec<Row>) -> Self {
        Self { rows, ..Self::default() }
    }

    /// Notes the words as they are, before a change.
    fn keep(&mut self) {
        self.undo.push(self.rows.clone());
        if self.undo.len() > STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.changed = true;
    }

    pub fn undo(&mut self) -> bool {
        let Some(was) = self.undo.pop() else { return false };
        self.redo.push(std::mem::replace(&mut self.rows, was));
        self.changed = true;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        self.undo.push(std::mem::replace(&mut self.rows, next));
        self.changed = true;
        true
    }

    pub fn lines(&self) -> Vec<Line> {
        self.rows.iter().map(|r| r.line.clone()).collect()
    }

    /// Takes every line's times from `lines`, one for one: what the aligner or a fix gave back.
    pub fn take_times(&mut self, lines: &[Line]) {
        self.keep();
        for (r, l) in self.rows.iter_mut().zip(lines) {
            r.line.start = l.start;
            r.line.end = l.end;
            r.line.words = if l.words.is_empty() { Vec::new() } else { rewords(l, &r.line.text) };
        }
    }

    pub fn set_text(&mut self, i: usize, text: &str) {
        let Some(r) = self.rows.get(i) else { return };
        if r.line.text == text {
            return;
        }
        self.keep();
        let l = &mut self.rows[i].line;
        l.words = rewords(l, text);
        l.text = text.to_owned();
    }

    /// A new empty line after line `i` (first when there are none), timed between its neighbours. Its place.
    pub fn add(&mut self, i: usize) -> usize {
        self.keep();
        let at = (i + 1).min(self.rows.len());
        let before = at.checked_sub(1).and_then(|b| self.rows[b].line.start);
        let after = self.rows.get(at).and_then(|r| r.line.start);
        let start = match (before, after) {
            (Some(a), Some(b)) => Some((a + b) / 2.0),
            (Some(a), None) => Some(a + 2.0),
            _ => None,
        };
        self.rows.insert(at, Row { line: Line { start, ..Line::default() }, part: None });
        at
    }

    /// Line `i` cut in two before character `at`; the second half starts where its first word does.
    pub fn split(&mut self, i: usize, at: usize) {
        let Some(r) = self.rows.get(i) else { return };
        let chars = r.line.text.chars().count();
        if at == 0 || at >= chars {
            return;
        }
        self.keep();
        let l = self.rows[i].line.clone();
        let head: String = l.text.chars().take(at).collect();
        let tail: String = l.text.chars().skip(at).collect();
        let n = pieces(&head).len();
        let mut first = l.clone();
        let mut second = Line::default();
        if l.words.len() == pieces(&l.text).len() && n < l.words.len() {
            let (a, b) = l.words.split_at(n);
            first.words = a.to_vec();
            second.words = b.to_vec();
            first.end = None;
            second.end = l.end;
            second.start = b.first().map(|w| w.start);
        } else {
            first.words.clear();
            second.start = l.start.zip(self.next_start(i)).map(|(a, b)| a + (b - a) * at as f64 / chars as f64);
        }
        first.text = head.trim_end().to_owned();
        second.text = tail.trim_start().to_owned();
        self.rows[i].line = first;
        self.rows.insert(i + 1, Row { line: second, part: None });
    }

    /// Line `i` and the one after it made one.
    pub fn merge(&mut self, i: usize) {
        if i + 1 >= self.rows.len() {
            return;
        }
        self.keep();
        let next = self.rows.remove(i + 1);
        let l = &mut self.rows[i].line;
        let joined = format!("{} {}", l.text.trim_end(), next.line.text.trim_start());
        if !l.words.is_empty() && !next.line.words.is_empty() {
            if let Some(w) = l.words.last_mut()
                && !w.text.ends_with(char::is_whitespace)
            {
                w.text.push(' ');
            }
            l.words.extend(next.line.words);
            l.end = next.line.end;
        } else {
            l.words.clear();
            l.end = None;
        }
        l.text = joined.trim().to_owned();
        if l.start.is_none() {
            l.start = next.line.start;
        }
    }

    pub fn delete(&mut self, i: usize) {
        if i < self.rows.len() {
            self.keep();
            self.rows.remove(i);
        }
    }

    /// The part line `i` opens, none for none.
    pub fn set_part(&mut self, i: usize, part: Option<&str>) {
        if self.rows.get(i).is_some_and(|r| r.part.as_deref() != part) {
            self.keep();
            self.rows[i].part = part.map(str::to_owned);
        }
    }

    /// The next part in [`PARTS`] for line `i`, after the last none.
    pub fn next_part(&mut self, i: usize) {
        let Some(r) = self.rows.get(i) else { return };
        let k = r.part.as_deref().and_then(|p| PARTS.iter().position(|x| *x == p));
        let next = match k {
            None => Some(PARTS[0]),
            Some(k) => PARTS.get(k + 1).copied(),
        };
        self.set_part(i, next);
    }

    fn next_start(&self, i: usize) -> Option<f64> {
        self.rows[i + 1..].iter().find_map(|r| r.line.start)
    }

    /// When line `i` ends: its own end, else where the next timed line starts.
    pub fn end_of(&self, i: usize) -> Option<f64> {
        let l = &self.rows.get(i)?.line;
        l.end.or_else(|| self.next_start(i))
    }

    /// `pick` set to start at `t`: a line takes its words along; a word stays between its neighbours, and the
    /// first word moves its line too. A line with no word times gets them first when a word is stamped.
    pub fn stamp(&mut self, pick: Pick, t: f64) {
        let t = t.max(0.0);
        match pick {
            Pick::Line(i) => {
                if i < self.rows.len() {
                    self.keep();
                    self.set_at(pick, t);
                }
            }
            Pick::Word(i, w) => {
                let Some(r) = self.rows.get(i) else { return };
                if w >= pieces(&r.line.text).len() {
                    return;
                }
                self.keep();
                let end = self.end_of(i);
                let l = &mut self.rows[i].line;
                if l.words.is_empty() {
                    let from = l.start.unwrap_or(t);
                    l.words = spread_words(pieces(&l.text), from, end.unwrap_or(from + 2.0).max(from));
                }
                l.words[w].start = t;
                // Words before it are not left later than it, nor words after it earlier.
                for x in &mut l.words[..w] {
                    x.start = x.start.min(t);
                }
                for x in &mut l.words[w + 1..] {
                    x.start = x.start.max(t);
                }
                if w == 0 || l.start.is_none_or(|s| s > t) {
                    l.start = Some(l.words[0].start);
                }
            }
        }
    }

    /// When `pick` starts.
    pub fn time_of(&self, pick: Pick) -> Option<f64> {
        let l = &self.rows.get(pick.line())?.line;
        match pick {
            Pick::Line(_) => l.start,
            Pick::Word(_, w) => l.words.get(w).map(|w| w.start),
        }
    }

    /// `pick` put at `t` with no undo step: a line with its words, a word between its neighbours.
    fn set_at(&mut self, pick: Pick, t: f64) {
        let t = t.max(0.0);
        match pick {
            Pick::Line(i) => {
                let Some(l) = self.rows.get_mut(i).map(|r| &mut r.line) else { return };
                match l.start {
                    Some(s) => moved(l, t - s),
                    None => l.start = Some(t),
                }
            }
            Pick::Word(i, w) => {
                let Some(l) = self.rows.get_mut(i).map(|r| &mut r.line) else { return };
                if w >= l.words.len() {
                    return;
                }
                let lo = if w == 0 { 0.0 } else { l.words[w - 1].start };
                let hi = l.words.get(w + 1).map_or(f64::MAX, |x| x.start);
                l.words[w].start = t.clamp(lo, hi);
                if w == 0 {
                    l.start = Some(l.words[0].start);
                }
            }
        }
    }

    /// A drag of a start begins: the words as they were are one undo step, however far it goes.
    pub fn begin_move(&mut self) {
        self.keep();
    }

    /// The start being dragged moved to `t`.
    pub fn move_to(&mut self, pick: Pick, t: f64) {
        self.set_at(pick, t);
    }

    /// `pick` moved by `by` seconds: a line with its words, a word between its neighbours.
    pub fn nudge(&mut self, pick: Pick, by: f64) {
        if let Some(at) = self.time_of(pick) {
            self.keep();
            self.set_at(pick, at + by);
        }
    }

    /// Other words in place of these, as one undo step: a file taken in.
    pub fn keep_rows(&mut self, rows: Vec<Row>) {
        self.keep();
        self.rows = rows;
    }

    /// Every time moved by `by` seconds.
    pub fn offset_all(&mut self, by: f64) {
        if self.rows.iter().all(|r| r.line.start.is_none()) {
            return;
        }
        self.keep();
        for r in &mut self.rows {
            moved(&mut r.line, by);
        }
    }

    /// The lines the check flagged set where they were heard.
    pub fn fix(&mut self, flags: &[Flag]) {
        if flags.is_empty() {
            return;
        }
        self.keep();
        for f in flags {
            if let Some(r) = self.rows.get_mut(f.line) {
                let text = r.line.text.clone();
                r.line = f.fixed.clone();
                r.line.words = rewords(&f.fixed, &text);
                r.line.text = text;
            }
        }
    }

    /// The pick after `pick` for tapping: the next word, or the next line's first word; the next line by line.
    pub fn after(&self, pick: Pick) -> Option<Pick> {
        match pick {
            Pick::Line(i) => (i + 1 < self.rows.len()).then_some(Pick::Line(i + 1)),
            Pick::Word(i, w) => {
                let n = pieces(&self.rows.get(i)?.line.text).len();
                if w + 1 < n {
                    return Some(Pick::Word(i, w + 1));
                }
                (i + 1..self.rows.len())
                    .find(|&k| !pieces(&self.rows[k].line.text).is_empty())
                    .map(|k| Pick::Word(k, 0))
            }
        }
    }
}

/// The ways words are written out and read in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// LRC by line.
    Lrc,
    /// LRC with a time before each word.
    Words,
    Srt,
    Vtt,
    Text,
}

impl Format {
    pub const ALL: [Format; 5] = [Format::Lrc, Format::Words, Format::Srt, Format::Vtt, Format::Text];

    pub fn name(self) -> &'static str {
        match self {
            Format::Lrc => "LRC",
            Format::Words => "LRC BY WORD",
            Format::Srt => "SRT",
            Format::Vtt => "VTT",
            Format::Text => "TEXT",
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Format::Lrc | Format::Words => "lrc",
            Format::Srt => "srt",
            Format::Vtt => "vtt",
            Format::Text => "txt",
        }
    }

    /// The format a file of extension `ext` holding `text` is in.
    fn of(ext: &str, text: &str) -> Self {
        let head = text.trim_start_matches('\u{feff}').trim_start();
        match ext.to_ascii_lowercase().as_str() {
            _ if head.starts_with("WEBVTT") => Format::Vtt,
            "srt" | "vtt" => Format::Srt,
            _ if text.lines().any(|l| l.contains("-->")) => Format::Srt,
            "txt" if !text.lines().any(|l| l.trim_start().starts_with("[0") || l.contains("]<")) => Format::Text,
            _ => Format::Lrc,
        }
    }
}

/// `t` as captions write it: `hh:mm:ss,mmm`, or with a dot for WebVTT.
fn clock(t: f64, dot: bool) -> String {
    let ms = (t.max(0.0) * 1000.0).round() as u64;
    let sep = if dot { '.' } else { ',' };
    format!("{:02}:{:02}:{:02}{sep}{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// A caption time, `hh:mm:ss,mmm`, `mm:ss.mmm` and the like.
fn read_clock(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".");
    let mut t = 0.0;
    for p in s.split(':') {
        t = t * 60.0 + p.trim().parse::<f64>().ok()?;
    }
    t.is_finite().then_some(t)
}

/// Where each timed line's caption ends: its own end, else the next line's start, else a few seconds on.
fn caption_ends(rows: &[Row]) -> Vec<Option<(f64, f64)>> {
    (0..rows.len())
        .map(|i| {
            let s = rows[i].line.start?;
            let next = rows[i + 1..].iter().find_map(|r| r.line.start);
            let e = rows[i].line.end.or(next.map(|n| n.min(s + 8.0))).unwrap_or(s + 4.0);
            Some((s, e.max(s + 0.01)))
        })
        .collect()
}

/// The words as `format` writes them.
pub fn write(rows: &[Row], format: Format) -> String {
    let mut out = String::new();
    match format {
        Format::Lrc | Format::Words => {
            for (i, r) in rows.iter().enumerate() {
                if let Some(p) = &r.part {
                    out.push_str(&format!("{PART_TAG}{i}|{}]\n", p.replace([']', '\n', '|'], " ")));
                }
            }
            let lines: Vec<Line> = rows
                .iter()
                .map(|r| {
                    let mut l = r.line.clone();
                    if format == Format::Lrc {
                        l.words.clear();
                    }
                    l
                })
                .collect();
            out.push_str(&lrc::to_lrc(&lines));
        }
        Format::Srt => {
            let ends = caption_ends(rows);
            for (n, (r, (s, e))) in rows.iter().zip(ends).filter_map(|(r, x)| Some((r, x?))).enumerate() {
                out.push_str(&format!("{}\n{} --> {}\n{}\n\n", n + 1, clock(s, false), clock(e, false), r.line.text));
            }
        }
        Format::Vtt => {
            out.push_str("WEBVTT\n\n");
            for (r, end) in rows.iter().zip(caption_ends(rows)) {
                let Some((s, e)) = end else { continue };
                if let Some(p) = &r.part {
                    out.push_str(&format!("NOTE {p}\n\n"));
                }
                let text = if r.line.words.is_empty() {
                    r.line.text.clone()
                } else {
                    r.line
                        .words
                        .iter()
                        .enumerate()
                        .map(
                            |(k, w)| {
                                if k == 0 { w.text.clone() } else { format!("<{}>{}", clock(w.start, true), w.text) }
                            },
                        )
                        .collect::<String>()
                };
                out.push_str(&format!("{} --> {}\n{}\n\n", clock(s, true), clock(e, true), text.trim_end()));
            }
        }
        Format::Text => {
            for r in rows {
                if let Some(p) = &r.part {
                    out.push_str(&format!("[{p}]\n"));
                }
                out.push_str(&r.line.text);
                out.push('\n');
            }
        }
    }
    out
}

/// A line that only names a part, as `[Chorus]` in plain words.
fn part_named(text: &str) -> Option<String> {
    let inner = text.trim().strip_prefix('[')?.strip_suffix(']')?.trim();
    let ok = !inner.is_empty() && inner.chars().count() <= 30 && !inner.contains(':');
    ok.then(|| inner.to_owned())
}

/// Untimed lines that only name a part become the part of the line after them.
fn parts_from_names(rows: Vec<Row>) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    let mut part = None;
    for mut r in rows {
        if r.line.start.is_none()
            && let Some(p) = part_named(&r.line.text)
        {
            part = Some(p);
            continue;
        }
        if r.line.text.trim().is_empty() && r.line.start.is_none() {
            continue;
        }
        r.part = r.part.or(part.take());
        out.push(r);
    }
    out
}

/// Captions, SRT or WebVTT, as lines: a cue's lines joined, its words timed where WebVTT times them.
fn read_captions(text: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut part = None;
    let mut lines = text.lines().peekable();
    while let Some(l) = lines.next() {
        let l = l.trim();
        if let Some(note) = l.strip_prefix("NOTE") {
            part = Some(note.trim().to_owned()).filter(|p| !p.is_empty());
            continue;
        }
        let Some((a, b)) = l.split_once("-->") else { continue };
        let Some(start) = read_clock(a) else { continue };
        let end = read_clock(b.split_whitespace().next().unwrap_or_default());
        let mut said = Vec::new();
        while let Some(t) = lines.peek().map(|t| t.trim()).filter(|t| !t.is_empty()) {
            said.push(t.to_owned());
            lines.next();
        }
        let joined = said.join(" ");
        let (text, words) = cue_words(&joined, start);
        rows.push(Row { line: Line { start: Some(start), text, words, end }, part: part.take() });
    }
    rows
}

/// A cue's words and their WebVTT times (`<00:01.200>`); other tags dropped.
fn cue_words(cue: &str, start: f64) -> (String, Vec<Word>) {
    let mut words: Vec<Word> = Vec::new();
    let mut text = String::new();
    let mut at = start;
    let mut rest = cue;
    let mut timed = false;
    while !rest.is_empty() {
        match rest.find('<') {
            Some(open) => {
                let piece = &rest[..open];
                text.push_str(piece);
                if !piece.is_empty() {
                    words.push(Word { start: at, text: piece.to_owned() });
                }
                let close = rest[open..].find('>').map_or(rest.len(), |c| open + c + 1);
                if let Some(t) = read_clock(rest[open + 1..close.saturating_sub(1).max(open + 1)].trim()) {
                    at = t;
                    timed = true;
                }
                rest = &rest[close..];
            }
            None => {
                text.push_str(rest);
                words.push(Word { start: at, text: rest.to_owned() });
                rest = "";
            }
        }
    }
    let text = text.trim().to_owned();
    (text, if timed { words } else { Vec::new() })
}

/// The words in a file of extension `ext`, read in whatever of the formats they are.
pub fn read(text: &str, ext: &str) -> Vec<Row> {
    let text = text.trim_start_matches('\u{feff}');
    let rows = match Format::of(ext, text) {
        Format::Srt | Format::Vtt => read_captions(text),
        Format::Text => text.lines().map(Row::of).collect(),
        Format::Lrc | Format::Words => {
            let mut rows: Vec<Row> =
                lrc::parse(text).unwrap_or_default().into_iter().map(|line| Row { line, part: None }).collect();
            for t in text.lines().take(400) {
                let Some((i, name)) =
                    t.trim().strip_prefix(PART_TAG).and_then(|t| t.strip_suffix(']')?.split_once('|'))
                else {
                    continue;
                };
                if let Some(r) = i.parse::<usize>().ok().and_then(|i| rows.get_mut(i)) {
                    r.part = Some(name.to_owned());
                }
            }
            rows
        }
    };
    parts_from_names(rows)
}

/// The `.lrc` kept beside a track.
fn kept_at(track: &Path) -> PathBuf {
    track.with_extension("lrc")
}

/// The words kept for `track`, as the editor opens them.
pub fn kept(track: &Path) -> Vec<Row> {
    std::fs::read_to_string(kept_at(track)).map(|t| read(&t, "lrc")).unwrap_or_default()
}

/// Whether the DJ's own edit is what is kept for `track`: no lyrics found online take its place.
pub fn edited(track: &Path) -> bool {
    std::fs::read_to_string(kept_at(track)).is_ok_and(|t| super::marked(&t, super::EDITED))
}

/// Keeps the DJ's words for `track`, marked as theirs, by word when any word is timed; also as an `.lrc` in the
/// lyrics folder. The text written.
pub fn save(track: &Path, rows: &[Row]) -> String {
    let by_word = rows.iter().any(|r| !r.line.words.is_empty());
    let text = format!("{}\n{}", super::EDITED, write(rows, if by_word { Format::Words } else { Format::Lrc }));
    super::write_whole(&kept_at(track), &text);
    export(track, rows, if by_word { Format::Words } else { Format::Lrc });
    text
}

/// The lyrics folder: the app's own until the files folders name one.
pub fn folder() -> Option<PathBuf> {
    // Hook: crate::mods::lyrics::dir() takes this place once the mods folders are in.
    let d = crate::store::dir()?.join("lyrics");
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

/// The words for `track` written to the lyrics folder in `format`; the file written.
pub fn export(track: &Path, rows: &[Row], format: Format) -> Option<PathBuf> {
    export_in(&folder()?, track, rows, format)
}

pub fn export_in(dir: &Path, track: &Path, rows: &[Row], format: Format) -> Option<PathBuf> {
    let to = dir.join(format!("{}.{}", track.file_stem()?.to_string_lossy(), format.ext()));
    let tmp = to.with_extension("part");
    if std::fs::write(&tmp, write(rows, format)).is_ok() && std::fs::rename(&tmp, &to).is_ok() {
        return Some(to);
    }
    let _ = std::fs::remove_file(tmp);
    None
}

/// A file dropped into the lyrics folder for `track` holding other words than `rows`: one to take in.
pub fn dropped(track: &Path, rows: &[Row]) -> Option<PathBuf> {
    dropped_in(&folder()?, track, rows)
}

pub fn dropped_in(dir: &Path, track: &Path, rows: &[Row]) -> Option<PathBuf> {
    let stem = track.file_stem()?.to_string_lossy().into_owned();
    ["lrc", "txt", "srt", "vtt"].iter().map(|e| dir.join(format!("{stem}.{e}"))).find(|p| {
        // Held against the words as that format writes them: what it can't hold is no difference.
        std::fs::read(p).is_ok_and(|b| {
            let (ext, text) = (p.extension().and_then(|e| e.to_str()).unwrap_or_default(), lrc::decode_text(&b));
            let f = Format::of(ext, &text);
            write(&read(&text, ext), f) != write(rows, f)
        })
    })
}

/// The words in the file at `path`.
pub fn read_file(path: &Path) -> Result<Vec<Row>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    let rows = read(&lrc::decode_text(&bytes), ext);
    if rows.is_empty() { Err("no words in that file".into()) } else { Ok(rows) }
}

/// A line the check found off: how far (heard minus as timed, seconds), how sure (0 to 1), and the line as heard.
#[derive(Clone, Debug, PartialEq)]
pub struct Flag {
    pub line: usize,
    pub by: f64,
    pub sure: f32,
    pub fixed: Line,
}

impl Flag {
    /// In words: early when it shows before it is sung.
    pub fn said(&self) -> String {
        let way = if self.by > 0.0 { "early" } else { "late" };
        format!("{way} by {:.2} s, {:.0}% sure", self.by.abs(), self.sure * 100.0)
    }
}

/// Where singing starts after a rest, from vocal levels (`rate` a second): the moments lines can begin.
pub fn onsets(levels: &[u8], rate: f64) -> Vec<f64> {
    let rest = (0.3 * rate).ceil() as usize;
    let mut out = Vec::new();
    let mut quiet = rest;
    for (i, &v) in levels.iter().enumerate() {
        if v >= super::SUNG {
            if quiet >= rest {
                out.push(i as f64 / rate);
            }
            quiet = 0;
        } else {
            quiet += 1;
        }
    }
    out
}

/// Each timed line held against where its words were `heard` (the aligner's lines, one for one, when it could
/// place them) and against where singing starts (`onsets`): the lines off by more than [`OFF`].
pub fn recheck(rows: &[Row], heard: Option<&[Line]>, onsets: &[f64]) -> Vec<Flag> {
    let heard = heard.filter(|h| h.len() == rows.len());
    let mut flags = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let Some(at) = r.line.start else { continue };
        let by_ear = heard.and_then(|h| h[i].start).map(|h| h - at).filter(|d| d.abs() < 30.0);
        let onset = onsets.iter().map(|o| o - at).filter(|d| d.abs() <= 3.0).min_by(|a, b| a.abs().total_cmp(&b.abs()));
        let (by, sure) = match (by_ear, onset) {
            (Some(e), Some(o)) if (e - o).abs() <= 0.15 => (e, 0.9),
            (Some(e), Some(_)) => (e, 0.6),
            (Some(e), None) => (e, 0.7),
            (None, Some(o)) => (o, 0.4),
            (None, None) => continue,
        };
        if by.abs() <= OFF {
            continue;
        }
        let fixed = match by_ear.and(heard) {
            Some(h) => h[i].clone(),
            None => {
                let mut l = r.line.clone();
                moved(&mut l, by);
                l
            }
        };
        flags.push(Flag { line: i, by, sure, fixed });
    }
    flags
}

/// How "Time it for me" goes about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The aligner places each word.
    Aligner,
    /// The lines are laid over where the vocals sing, by line only.
    Voice,
}

/// The way words in `text` are timed: by the aligner where it can spell them and its model is on hand.
pub fn way(route: djsugar_engine::aligner::Route) -> Way {
    match route {
        djsugar_engine::aligner::Route::Ctc => Way::Aligner,
        djsugar_engine::aligner::Route::Neither => Way::Voice,
    }
}

/// The lines with their times taken off, for timing from scratch.
fn untimed(rows: &[Row]) -> Vec<Line> {
    rows.iter().map(|r| Line { text: r.line.text.clone(), ..Line::default() }).collect()
}

/// Times `rows` from the track at `path`: each word by the aligner, or each line over the vocals where it can't.
/// The lines, and how they were timed. Slow: run it on a thread.
pub fn time_for_me(
    path: &Path,
    rows: &[Row],
    report: djsugar_engine::word_timing::Report,
) -> Result<(Vec<Line>, Way), String> {
    let lines = untimed(rows);
    let words: String = lines.iter().map(|l| format!("{} ", l.text)).collect();
    if way(djsugar_engine::aligner::route(&words)) == Way::Aligner {
        match djsugar_engine::word_timing::time_words(path, &lines, report) {
            Ok(timed) if timed.len() == lines.len() => return Ok((timed, Way::Aligner)),
            Ok(_) => crate::log::note("lyrics editor: the aligner gave back other lines; timed by the vocals"),
            Err(why) => crate::log::note(&format!("lyrics editor: the aligner could not time them: {why}")),
        }
    }
    let levels = vocal_levels(path)?;
    let mut lines = lines;
    if !super::spread(&mut lines, &levels, djsugar_engine::vocals::RATE) {
        return Err("no singing was heard to time the lines by".into());
    }
    Ok((lines, Way::Voice))
}

fn vocal_levels(path: &Path) -> Result<Vec<u8>, String> {
    match djsugar_engine::vocals::cached(path) {
        Some(l) => Ok(l),
        None => djsugar_engine::vocals::analyse(path, None, || true),
    }
}

/// Holds `rows` against the track at `path`: what the aligner hears where it can, and where singing starts.
pub fn check(path: &Path, rows: &[Row], report: djsugar_engine::word_timing::Report) -> Result<Vec<Flag>, String> {
    let lines = untimed(rows);
    let words: String = lines.iter().map(|l| format!("{} ", l.text)).collect();
    let heard = if way(djsugar_engine::aligner::route(&words)) == Way::Aligner {
        djsugar_engine::word_timing::time_words(path, &lines, report)
            .map_err(|why| crate::log::note(&format!("lyrics editor: the check heard no words: {why}")))
            .ok()
    } else {
        None
    };
    let levels = vocal_levels(path)?;
    Ok(recheck(rows, heard.as_deref(), &onsets(&levels, djsugar_engine::vocals::RATE)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timed(lines: &[(f64, &str)]) -> Vec<Row> {
        lines
            .iter()
            .map(|&(s, t)| Row { line: Line { start: Some(s), text: t.into(), ..Line::default() }, part: None })
            .collect()
    }

    fn by_word() -> Vec<Row> {
        let mut rows = timed(&[(1.0, "hello there world"), (4.0, "second line")]);
        rows[0].line.words = vec![
            Word { start: 1.0, text: "hello ".into() },
            Word { start: 1.5, text: "there ".into() },
            Word { start: 2.25, text: "world".into() },
        ];
        rows[0].line.end = Some(3.0);
        rows[0].part = Some("Chorus".into());
        rows
    }

    #[test]
    fn lrc_by_line_and_by_word_read_back_as_written() {
        let rows = by_word();
        assert_eq!(read(&write(&rows, Format::Words), "lrc"), rows, "words, their times and the part come back");
        let plain = read(&write(&rows, Format::Lrc), "lrc");
        assert!(plain.iter().all(|r| r.line.words.is_empty()), "by line keeps no word times");
        assert_eq!(plain[1].line.start, Some(4.0));
        assert_eq!(plain[0].part.as_deref(), Some("Chorus"));
    }

    #[test]
    fn srt_and_vtt_read_back_as_written() {
        let rows = by_word();
        let srt = write(&rows, Format::Srt);
        assert!(srt.contains("00:00:01,000 --> 00:00:03,000"), "{srt}");
        let back = read(&srt, "srt");
        assert_eq!(back.len(), 2);
        assert_eq!((back[0].line.start, back[0].line.text.as_str()), (Some(1.0), "hello there world"));
        let vtt = write(&rows, Format::Vtt);
        assert!(vtt.starts_with("WEBVTT"));
        assert_eq!(read(&vtt, "vtt"), {
            let mut want = rows.clone();
            want[1].line.end = Some(8.0);
            want
        });
    }

    #[test]
    fn plain_text_keeps_its_parts() {
        let rows = read("[Verse]\nfirst\nsecond\n\n[Chorus]\nla la\n", "txt");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].part.as_deref(), Some("Verse"));
        assert_eq!(rows[2].part.as_deref(), Some("Chorus"));
        assert_eq!(read(&write(&rows, Format::Text), "txt"), rows);
    }

    #[test]
    fn tapping_stamps_each_line_then_each_word_in_turn() {
        let mut d = Doc::new(vec![Row::of("one two"), Row::of("three")]);
        let mut at = Some(Pick::Line(0));
        for t in [2.0, 5.0] {
            d.stamp(at.unwrap(), t);
            at = d.after(at.unwrap());
        }
        assert_eq!(d.rows.iter().map(|r| r.line.start).collect::<Vec<_>>(), [Some(2.0), Some(5.0)]);
        assert_eq!(at, None, "past the last line");
        let mut at = Some(Pick::Word(0, 0));
        for t in [2.1, 2.6, 5.2] {
            d.stamp(at.unwrap(), t);
            at = d.after(at.unwrap());
        }
        let starts: Vec<f64> = d.rows.iter().flat_map(|r| r.line.words.iter().map(|w| w.start)).collect();
        assert_eq!(starts, [2.1, 2.6, 5.2]);
        assert_eq!(d.rows[0].line.start, Some(2.1), "the first word moves its line");
        assert!(d.undo());
        assert_eq!(d.rows[1].line.words.len(), 0, "undo takes the last stamp back");
        assert!(d.redo());
        assert_eq!(d.rows[1].line.words[0].start, 5.2);
    }

    #[test]
    fn nudges_move_a_line_with_its_words_and_a_word_between_its_neighbours() {
        let mut d = Doc::new(by_word());
        d.nudge(Pick::Line(0), 0.1);
        assert!((d.rows[0].line.words[2].start - 2.35).abs() < 1e-9);
        d.nudge(Pick::Word(0, 1), -0.01);
        assert!((d.rows[0].line.words[1].start - 1.59).abs() < 1e-9);
        d.nudge(Pick::Word(0, 1), 5.0);
        assert!((d.rows[0].line.words[1].start - 2.35).abs() < 1e-9, "not past the next word");
    }

    #[test]
    fn offset_all_moves_every_time_and_none_before_the_start() {
        let mut d = Doc::new(by_word());
        d.offset_all(-1.5);
        assert_eq!(d.rows[0].line.start, Some(0.0));
        assert_eq!(d.rows[1].line.start, Some(2.5));
        assert!((d.rows[0].line.words[2].start - 0.75).abs() < 1e-9);
        assert_eq!(d.rows[0].line.end, Some(1.5));
    }

    #[test]
    fn lines_split_merge_and_keep_their_word_times() {
        let mut d = Doc::new(by_word());
        d.split(0, 6);
        assert_eq!(d.rows[0].line.text, "hello");
        assert_eq!((d.rows[1].line.text.as_str(), d.rows[1].line.start), ("there world", Some(1.5)));
        d.merge(0);
        assert_eq!(d.rows[0].line.text, "hello there world");
        assert_eq!(d.rows[0].line.words.len(), 3);
        d.set_text(0, "hello there wide world");
        assert_eq!(d.rows[0].line.words.len(), 4, "a word added is timed among the others");
        d.next_part(1);
        assert_eq!(d.rows[1].part.as_deref(), Some(PARTS[0]));
        let at = d.add(1);
        assert_eq!(d.rows[at].line.start, Some(6.0));
        d.delete(at);
        assert_eq!(d.rows.len(), 2);
    }

    #[test]
    fn the_check_flags_a_shifted_line_and_fixes_it() {
        let rows = timed(&[(1.0, "a"), (5.0, "b"), (9.0, "c")]);
        let mut heard = Doc::new(rows.clone()).lines();
        heard[1].start = Some(5.8);
        let onsets = [1.02, 5.79, 9.0];
        let flags = recheck(&rows, Some(&heard), &onsets);
        assert_eq!(flags.len(), 1, "{flags:?}");
        assert_eq!(flags[0].line, 1);
        assert!(flags[0].sure > 0.8 && flags[0].said().starts_with("early by 0.80"));
        let by_voice = recheck(&rows, None, &onsets);
        assert_eq!(by_voice.len(), 1, "the vocals alone find it too, less sure");
        assert!(by_voice[0].sure < 0.5);
        let mut d = Doc::new(rows);
        d.fix(&flags);
        assert_eq!(d.rows[1].line.start, Some(5.8));
    }

    #[test]
    fn singing_starts_after_a_rest() {
        let mut levels = vec![0u8; 100];
        levels[10..20].fill(200);
        levels[21..30].fill(200);
        levels[60..70].fill(200);
        assert_eq!(onsets(&levels, 10.0), [1.0, 6.0], "a short dip is no new start");
    }

    #[test]
    fn words_the_aligner_can_spell_go_to_it_others_to_the_vocals() {
        use djsugar_engine::aligner::Route;
        assert_eq!(way(Route::Ctc), Way::Aligner);
        assert_eq!(way(Route::Neither), Way::Voice);
    }

    #[test]
    fn an_edit_is_kept_marked_and_not_replaced_by_words_found_online() {
        let dir = std::env::temp_dir().join(format!("djsugar-edit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let track = dir.join("song.mp3");
        let rows = by_word();
        super::super::write_whole(&kept_at(&track), "[00:01.00]words from a site\n");
        save(&track, &rows);
        assert!(edited(&track));
        assert_eq!(kept(&track), rows, "the edit reads back as saved");
        let (shown, _) = super::super::find_named(&track, "someone", "song", 10.0, false);
        assert_eq!(shown.lines[0].text, "hello there world", "the edit is what shows");
        super::super::keep_heard_in_part(&track, &[Line { start: Some(0.0), text: "x".into(), ..Line::default() }]);
        assert_eq!(kept(&track), rows, "timing by ear leaves the edit alone");
        let out = export_in(&dir, &track, &rows, Format::Srt).unwrap();
        assert_eq!(dropped_in(&dir, &track, &rows), None, "words just written out are not offered back");
        std::fs::write(&out, "1\n00:00:02,000 --> 00:00:03,000\nnew words\n").unwrap();
        assert_eq!(dropped_in(&dir, &track, &rows), Some(out));
        let _ = std::fs::remove_dir_all(dir);
    }
}
