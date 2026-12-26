//! Flow's lyric index and lyric links: each song's lines and words with times, beats, confidence, role, kind and
//! rhyme, then the links between two songs' words (title drop, shared hook, answer, rhyme...) and the lyric moves
//! they make possible, with their timings. Features only: the policy chooses; no word with unconfirmed time is used.

use std::collections::HashMap;

use djsugar_engine::lyrics as lrc;
use djsugar_engine::phrases::{Phrase, PhraseKind};
use sugar_analysis::Grid;

/// Size of the hashed bag-of-words line vector, used until a sentence model fills the slot.
pub const HASH_DIM: usize = 64;
/// Beats in a bar when the song's own bars are not known.
const BAR: f64 = 4.0;

/// What a song brings to its lyric index.
#[derive(Clone, Copy, Debug)]
pub struct Song<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub lines: &'a [lrc::Line],
    /// The word times were held against the singing (the lyrics carry the checked tag).
    pub checked: bool,
    pub grid: Option<Grid>,
    /// The song's own bars: seconds long, and where the first starts.
    pub bars: Option<(f64, f64)>,
    pub phrases: &'a [Phrase],
    /// The vocal stem's level, `rate` values a second, when the stems are kept.
    pub vocal: Option<(&'a [f32], f64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Greek,
    Latin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Repeated, inside a chorus section.
    Hook,
    /// Repeated outside a chorus.
    Refrain,
    Verse,
    /// Short and repeated: "yeah", "oh".
    AdLib,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Question,
    Call,
    Statement,
}

#[derive(Clone, Debug)]
pub struct Word {
    pub text: Box<str>,
    /// Lower case, no accents, final sigma folded, Greeklish read as Greek sound.
    pub norm: Box<str>,
    pub stem: Box<str>,
    pub t0: f64,
    pub t1: f64,
    /// 0 when the time is not confirmed: such words are never cut on.
    pub conf: f32,
    pub beat: Option<f64>,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub text: Box<str>,
    pub t0: f64,
    pub t1: f64,
    pub beat0: Option<f64>,
    pub words: Vec<Word>,
    pub lang: Lang,
    pub role: Role,
    /// Lines with the same words share a group.
    pub group: Option<usize>,
    pub repeats: usize,
    pub kind: Kind,
    pub content: Vec<Box<str>>,
    pub first_rhyme: Box<str>,
    pub last_rhyme: Box<str>,
    /// The rhyme key is only a short ending (a vowel), so a match is weak.
    pub last_rhyme_weak: bool,
    /// Line vector: hashed bag of words, or a sentence model's embedding once one runs.
    pub emb: Vec<f32>,
    /// How much the vocal stem is heard over the line, 0 to 1; None without stems.
    pub vocal: Option<f32>,
    /// Timing confidence of the line as a whole.
    pub conf: f32,
}

/// One song's lyric index.
#[derive(Clone, Debug)]
pub struct Index {
    pub title: Box<str>,
    pub title_stems: Vec<Box<str>>,
    pub lang: Lang,
    pub lines: Vec<Line>,
    pub names: Vec<Box<str>>,
    pub theme: Vec<Box<str>>,
    pub grid: Option<Grid>,
    pub bars: Option<(f64, f64)>,
}

const STOP_EN: &[&str] = &[
    "the", "a", "an", "and", "or", "but", "to", "of", "in", "on", "at", "for", "with", "is", "are", "was", "be", "i",
    "you", "me", "my", "your", "we", "it", "that", "this", "so", "oh", "yeah", "baby", "love", "just", "all", "do",
    "don't", "im", "i'm", "can", "na", "la", "no", "not", "up", "like", "get", "got", "now", "he", "she",
];
const STOP_EL: &[&str] = &[
    "και",
    "να",
    "το",
    "τα",
    "την",
    "τη",
    "τον",
    "του",
    "της",
    "των",
    "με",
    "σε",
    "σου",
    "μου",
    "που",
    "θα",
    "δε",
    "δεν",
    "μη",
    "μην",
    "η",
    "ο",
    "οι",
    "ενα",
    "μια",
    "εγω",
    "εσυ",
    "για",
    "απο",
    "αν",
    "κι",
    "ειναι",
    "αγαπη",
    "μωρο",
    "ολα",
    "τι",
    "πως",
    "σαν",
    "ειν",
    "στο",
    "στη",
    "στην",
    "στα",
    "τους",
];
const ASK_EN: &[&str] =
    &["who", "what", "where", "when", "why", "how", "do", "does", "did", "can", "will", "are", "is"];
const ASK_EL: &[&str] = &["ποιος", "ποια", "ποιο", "τι", "που", "ποτε", "γιατι", "πως", "ποσο"];
const CALL: &[&str] = &[
    "tell",
    "come",
    "hey",
    "let",
    "give",
    "take",
    "show",
    "say",
    "look",
    "listen",
    "πες",
    "ελα",
    "δωσ",
    "δωσε",
    "παρε",
    "κοιτα",
    "ακου",
    "μη",
    "μην",
    "πεσ",
];

fn is_greek(c: char) -> bool {
    matches!(c, '\u{0370}'..='\u{03FF}' | '\u{1F00}'..='\u{1FFF}')
}

/// Strips Greek accents, noting which vowel held the stress, and folds final sigma.
fn fold_greek(word: &str) -> (String, Option<usize>) {
    let mut out = String::new();
    let mut stress = None;
    for (i, c) in word.chars().flat_map(char::to_lowercase).enumerate() {
        let (base, stressed) = match c {
            'ά' => ('α', true),
            'έ' => ('ε', true),
            'ή' => ('η', true),
            'ί' | 'ΐ' => ('ι', true),
            'ό' => ('ο', true),
            'ύ' | 'ΰ' => ('υ', true),
            'ώ' => ('ω', true),
            'ϊ' => ('ι', false),
            'ϋ' => ('υ', false),
            'ς' => ('σ', false),
            c => (c, false),
        };
        if stressed {
            stress = Some(i);
        }
        out.push(base);
    }
    (out, stress)
}

/// Greek letters to a sound string, one char a sound; the stressed vowel's sound index comes back too.
fn greek_sound(word: &str) -> (String, Option<usize>) {
    let (w, stress) = fold_greek(word);
    let c: Vec<char> = w.chars().collect();
    let mut out = String::new();
    let mut at = None;
    let mut i = 0;
    while i < c.len() {
        let next = c.get(i + 1).copied();
        let pair = next.map(|n| (c[i], n));
        let (sound, used) = match pair {
            Some(('ο', 'υ')) => ("u", 2),
            Some(('α', 'ι')) => ("e", 2),
            Some(('ε' | 'ο' | 'υ', 'ι')) => ("i", 2),
            Some(('α', 'υ')) => ("av", 2),
            Some(('ε', 'υ')) => ("ev", 2),
            Some(('μ', 'π')) => ("b", 2),
            Some(('ν', 'τ')) => ("d", 2),
            Some(('γ', 'κ' | 'γ')) => ("g", 2),
            Some(('τ', 'σ')) => ("c", 2),
            _ => (
                match c[i] {
                    'α' => "a",
                    'ε' => "e",
                    'η' | 'ι' | 'υ' => "i",
                    'ο' | 'ω' => "o",
                    'β' => "v",
                    'γ' => "g",
                    'δ' => "d",
                    'ζ' => "z",
                    'θ' => "t",
                    'κ' => "k",
                    'λ' => "l",
                    'μ' => "m",
                    'ν' => "n",
                    'ξ' => "ks",
                    'π' => "p",
                    'ρ' => "r",
                    'σ' => "s",
                    'τ' => "t",
                    'φ' => "f",
                    'χ' => "h",
                    'ψ' => "ps",
                    _ => "",
                },
                1,
            ),
        };
        if stress.is_some_and(|s| s >= i && s < i + used) {
            at = Some(out.len());
        }
        out.push_str(sound);
        i += used;
    }
    (out, at)
}

/// Greeklish (Greek written in Latin letters) to the same sound string as [`greek_sound`].
fn greeklish_sound(word: &str) -> String {
    let w = word.to_lowercase();
    let mut s = w.as_str().to_owned();
    for (from, to) in [
        ("ou", "u"),
        ("ai", "e"),
        ("ei", "i"),
        ("oi", "i"),
        ("mp", "b"),
        ("nt", "d"),
        ("gk", "g"),
        ("gg", "g"),
        ("th", "t"),
        ("ch", "h"),
        ("ts", "c"),
        ("x", "h"),
        ("w", "o"),
        ("y", "i"),
        ("u", "i"),
        ("q", "k"),
    ] {
        s = s.replace(from, to);
    }
    s.chars().filter(char::is_ascii_alphabetic).collect()
}

/// A rough English sound string: common spellings of one vowel sound folded together.
fn english_sound(word: &str) -> String {
    let w: String = word.to_lowercase().chars().filter(char::is_ascii_alphabetic).collect();
    let mut s = w;
    if s.len() > 3 && s.ends_with('e') && !s.ends_with("ee") {
        s.pop();
        s.push('E');
    }
    for (from, to) in [
        ("igh", "I"),
        ("ough", "o"),
        ("tion", "Sn"),
        ("ph", "f"),
        ("ck", "k"),
        ("ee", "i"),
        ("ea", "i"),
        ("ie", "I"),
        ("oo", "u"),
        ("ou", "W"),
        ("ow", "W"),
        ("ai", "A"),
        ("ay", "A"),
        ("oa", "o"),
        ("y", "I"),
        ("c", "k"),
    ] {
        s = s.replace(from, to);
    }
    s
}

fn vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'A' | 'E' | 'I' | 'O' | 'U' | 'W')
}

/// The rhyme key: the sound from the stressed vowel (or, without a stress mark, the last vowel group) to the end.
fn rhyme_key(word: &str, greeklish: bool) -> (String, bool) {
    let (sound, at) = if word.chars().any(is_greek) {
        greek_sound(word)
    } else if greeklish {
        (greeklish_sound(word), None)
    } else {
        (english_sound(word), None)
    };
    let c: Vec<char> = sound.chars().collect();
    let from = at.unwrap_or_else(|| {
        let mut i = c.len();
        while i > 0 && !vowel(c[i - 1]) {
            i -= 1;
        }
        while i > 1 && vowel(c[i - 2]) {
            i -= 1;
        }
        i.saturating_sub(1)
    });
    let key: String = c.get(from..).unwrap_or_default().iter().collect();
    let weak = key.chars().count() < 2;
    (key, weak)
}

/// Lower case and accent free, Greeklish kept as letters: the form words are matched by.
fn norm(word: &str) -> String {
    let w: String = word.chars().filter(|c| c.is_alphanumeric() || *c == '\'').collect();
    if w.chars().any(is_greek) { fold_greek(&w).0 } else { w.to_lowercase() }
}

/// A small suffix stripper, so that "φυλακή" and "φυλακές", "dance" and "dancing" meet.
fn stem(norm: &str) -> String {
    let greek = norm.chars().any(is_greek);
    let ends: &[&str] = if greek {
        &[
            "ισμενοσ",
            "ουμαι",
            "ομαστε",
            "οντασ",
            "ησεισ",
            "ουσα",
            "ουν",
            "εισ",
            "ουσ",
            "ων",
            "εσ",
            "ασ",
            "οσ",
            "ου",
            "η",
            "α",
            "ο",
            "ι",
            "ε",
            "ω",
            "σ",
        ]
    } else {
        &["ing", "in'", "ed", "es", "s", "'s", "e", "y"]
    };
    let n = norm.chars().count();
    for end in ends {
        let e = end.chars().count();
        if norm.ends_with(end) && n >= e + 3 {
            return norm.chars().take(n - e).collect();
        }
    }
    norm.to_owned()
}

fn stop(norm: &str) -> bool {
    STOP_EN.contains(&norm) || STOP_EL.contains(&norm) || norm.chars().count() < 3
}

fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// Hashed bag of stems and letter trigrams, unit length.
fn bag(stems: &[Box<str>]) -> Vec<f32> {
    let mut v = vec![0.0f32; HASH_DIM];
    for s in stems {
        v[(hash(s) % HASH_DIM as u64) as usize] += 1.0;
        let c: Vec<char> = s.chars().collect();
        for t in c.windows(3) {
            let t: String = t.iter().collect();
            v[(hash(&t) % HASH_DIM as u64) as usize] += 0.3;
        }
    }
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
    v
}

fn cos(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn beat_of(grid: Option<Grid>, t: f64) -> Option<f64> {
    grid.filter(|g| g.bpm > 0.0).map(|g| (t - g.first_beat) * g.bpm / 60.0)
}

fn time_of(grid: Grid, beat: f64) -> f64 {
    grid.first_beat + beat * 60.0 / grid.bpm
}

/// The vocal stem's mean level over `t0..t1` against its loud level for the song, 0 to 1.
fn heard(vocal: Option<(&[f32], f64)>, t0: f64, t1: f64) -> Option<f32> {
    let (level, rate) = vocal?;
    if level.is_empty() || rate <= 0.0 {
        return None;
    }
    let mut sorted: Vec<f32> = level.to_vec();
    sorted.sort_by(f32::total_cmp);
    let loud = sorted[sorted.len() * 9 / 10].max(1e-6);
    let i0 = ((t0 * rate) as usize).min(level.len() - 1);
    let i1 = ((t1 * rate) as usize).clamp(i0 + 1, level.len());
    let mean = level[i0..i1].iter().sum::<f32>() / (i1 - i0) as f32;
    Some((mean / loud).min(1.0))
}

fn kind_of(text: &str, norms: &[String]) -> Kind {
    let t = text.trim_end();
    let first = norms.first().map(String::as_str).unwrap_or_default();
    if t.ends_with('?') || t.ends_with(';') || ASK_EL.contains(&first) || (ASK_EN.contains(&first) && t.contains('?')) {
        Kind::Question
    } else if CALL.contains(&first)
        || (ASK_EN.contains(&first) && norms.len() <= 6 && first.len() <= 4 && t.ends_with('!'))
    {
        Kind::Call
    } else {
        Kind::Statement
    }
}

/// How alike two lines are: shared words over all words.
fn same_words(a: &[String], b: &[String]) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let shared = a.iter().filter(|w| b.contains(w)).count() + b.iter().filter(|w| a.contains(w)).count();
    shared as f32 / (a.len() + b.len()) as f32
}

impl Index {
    pub fn build(song: &Song) -> Self {
        let greek_chars: usize = song.lines.iter().map(|l| l.text.chars().filter(|c| is_greek(*c)).count()).sum();
        let latin_chars: usize =
            song.lines.iter().map(|l| l.text.chars().filter(char::is_ascii_alphabetic).count()).sum();
        let lang =
            if greek_chars > latin_chars || song.title.chars().any(is_greek) { Lang::Greek } else { Lang::Latin };
        let timed = song.checked && song.lines.iter().any(|l| !l.words.is_empty());
        let mut lines = Vec::new();
        let mut norms_all = Vec::new();
        for (n, l) in song.lines.iter().enumerate() {
            let Some(t0) = l.start else { continue };
            let next = song.lines.get(n + 1).and_then(|x| x.start);
            let t1 = l.end.or(next).unwrap_or(t0 + 4.0).max(t0);
            let pieces: Vec<(f64, &str)> = if l.words.is_empty() {
                l.text.split_whitespace().map(|w| (t0, w)).collect()
            } else {
                l.words.iter().map(|w| (w.start, w.text.as_str())).collect()
            };
            let line_lang = if l.text.chars().any(is_greek) { Lang::Greek } else { Lang::Latin };
            let greeklish = lang == Lang::Greek && line_lang == Lang::Latin;
            let vocal = heard(song.vocal, t0, t1);
            let mut words = Vec::new();
            for (i, (start, text)) in pieces.iter().enumerate() {
                let n = norm(text);
                if n.is_empty() {
                    continue;
                }
                let end = pieces.get(i + 1).map_or(t1, |p| p.0).max(*start);
                let n = if greeklish { greeklish_sound(&n) } else { n };
                let agree = heard(song.vocal, *start, end).map_or(0.8, |v| 0.4 + 0.6 * v);
                let conf = if timed && !l.words.is_empty() { agree } else { 0.0 };
                let beat = beat_of(song.grid, *start);
                words.push(Word {
                    text: text.trim().into(),
                    stem: stem(&n).into(),
                    norm: n.into(),
                    t0: *start,
                    t1: end,
                    conf,
                    beat,
                });
            }
            let norms: Vec<String> = words.iter().map(|w| w.norm.to_string()).collect();
            let content: Vec<Box<str>> = words.iter().filter(|w| !stop(&w.norm)).map(|w| w.stem.clone()).collect();
            let (first_rhyme, _) = words.first().map(|w| rhyme_key(&w.text, greeklish)).unwrap_or_default();
            let (last_rhyme, last_rhyme_weak) =
                words.last().map_or((String::new(), true), |w| rhyme_key(&w.text, greeklish));
            let emb = bag(&content);
            let kind = kind_of(&l.text, &norms);
            let line_conf = vocal.map_or(0.7, |v| 0.3 + 0.7 * v) * if timed { 1.0 } else { 0.8 };
            norms_all.push(norms);
            lines.push(Line {
                text: l.text.as_str().into(),
                t0,
                t1,
                beat0: beat_of(song.grid, t0),
                words,
                lang: line_lang,
                role: Role::Verse,
                group: None,
                repeats: 1,
                kind,
                content,
                first_rhyme: first_rhyme.into(),
                last_rhyme: last_rhyme.into(),
                last_rhyme_weak,
                emb,
                vocal,
                conf: line_conf,
            });
        }
        group_lines(&mut lines, &norms_all, song.phrases);
        let mut counts: HashMap<Box<str>, usize> = HashMap::new();
        let mut names = Vec::new();
        for l in &lines {
            for s in &l.content {
                *counts.entry(s.clone()).or_default() += 1;
            }
            for w in l.words.iter().skip(1) {
                let capital = w.text.chars().next().is_some_and(char::is_uppercase);
                if capital && !stop(&w.norm) && !names.contains(&w.stem) {
                    names.push(w.stem.clone());
                }
            }
        }
        // The artist singing their own name is a name too, for a name link to a song that says it.
        for a in song.artist.split_whitespace().map(norm).filter(|n| !n.is_empty() && !stop(n)) {
            let st: Box<str> = stem(&a).into();
            if !names.contains(&st) && lines.iter().any(|l| l.words.iter().any(|w| w.stem == st)) {
                names.push(st);
            }
        }
        let mut theme: Vec<(Box<str>, usize)> = counts.into_iter().collect();
        theme.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let title_stems =
            song.title.split_whitespace().map(norm).filter(|n| !stop(n)).map(|n| stem(&n).into()).collect();
        Index {
            title: song.title.into(),
            title_stems,
            lang,
            lines,
            names,
            theme: theme.into_iter().take(5).map(|t| t.0).collect(),
            grid: song.grid,
            bars: song.bars,
        }
    }

    /// The song vector: the mean of its repeated lines (or all lines when none repeat).
    pub fn song_emb(&self) -> Vec<f32> {
        let pick: Vec<&Line> = self.lines.iter().filter(|l| l.repeats > 1).collect();
        let pick = if pick.is_empty() { self.lines.iter().collect() } else { pick };
        let dim = pick.first().map_or(0, |l| l.emb.len());
        let mut v = vec![0.0f32; dim];
        for l in pick.iter().filter(|l| l.emb.len() == dim) {
            v.iter_mut().zip(&l.emb).for_each(|(a, b)| *a += b);
        }
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if n > 0.0 {
            v.iter_mut().for_each(|x| *x /= n);
        }
        v
    }

    /// The first safe cut at or after `t`: a bar line (or `t` without a grid) inside no line of confirmed or
    /// line-timed singing, so a word is never cut in the middle.
    pub fn safe_cut(&self, t: f64) -> f64 {
        let inside = |x: f64| self.lines.iter().any(|l| x > l.t0 + 1e-3 && x < l.t1 - 1e-3);
        let Some(g) = self.grid.filter(|g| g.bpm > 0.0) else {
            let mut x = t;
            while let Some(l) = self.lines.iter().find(|l| x > l.t0 + 1e-3 && x < l.t1 - 1e-3) {
                x = l.t1;
            }
            return x;
        };
        let (per, at) = self.bar_beats(g);
        let mut bar = ((beat_of(Some(g), t).unwrap_or(0.0) - at) / per).ceil();
        for _ in 0..512 {
            let x = time_of(g, at + bar * per);
            if !inside(x) {
                return x;
            }
            bar += 1.0;
        }
        t
    }

    fn bar_start(&self, t: f64) -> f64 {
        match self.grid.filter(|g| g.bpm > 0.0) {
            Some(g) => {
                let (per, at) = self.bar_beats(g);
                time_of(g, at + ((beat_of(Some(g), t).unwrap_or(0.0) - at) / per).floor() * per)
            }
            None => t,
        }
    }

    /// Beats a bar on `g`, and the beat a bar starts on: the song's own bars, else bars of four from its first beat.
    fn bar_beats(&self, g: Grid) -> (f64, f64) {
        let own = self.bars.filter(|b| b.0 > 0.0).map(|(len, first)| {
            let per = (len * g.bpm / 60.0).round().max(1.0);
            (per, beat_of(Some(g), first).unwrap_or(0.0).rem_euclid(per))
        });
        own.unwrap_or((BAR, 0.0))
    }

    fn beat_len(&self) -> Option<f64> {
        self.grid.filter(|g| g.bpm > 0.0).map(|g| 60.0 / g.bpm)
    }
}

fn group_lines(lines: &mut [Line], norms: &[Vec<String>], phrases: &[Phrase]) {
    let mut group = vec![None; lines.len()];
    let mut next = 0;
    for i in 0..lines.len() {
        if group[i].is_some() {
            continue;
        }
        let alike: Vec<usize> =
            (i + 1..lines.len()).filter(|&j| group[j].is_none() && same_words(&norms[i], &norms[j]) > 0.8).collect();
        for j in alike {
            let g = *group[i].get_or_insert(next);
            group[j] = Some(g);
        }
        if group[i] == Some(next) {
            next += 1;
        }
    }
    let in_chorus = |t: f64| {
        phrases
            .iter()
            .rev()
            .find(|p| p.start <= t)
            .is_some_and(|p| matches!(p.kind, PhraseKind::Chorus | PhraseKind::Drop))
    };
    for (i, l) in lines.iter_mut().enumerate() {
        l.group = group[i];
        l.repeats = group[i].map_or(1, |g| group.iter().filter(|x| **x == Some(g)).count());
        l.role = match (l.repeats > 1, l.content.is_empty() || norms[i].len() <= 2, in_chorus(l.t0)) {
            (true, true, _) => Role::AdLib,
            (true, false, true) => Role::Hook,
            (true, false, false) => Role::Refrain,
            _ => Role::Verse,
        };
    }
}

/// How rare a word is over the library, from how many songs hold it; empty, it judges by length alone.
#[derive(Clone, Debug, Default)]
pub struct Rarity {
    songs: HashMap<Box<str>, u32>,
    total: u32,
}

impl Rarity {
    pub fn add(&mut self, index: &Index) {
        self.total += 1;
        let mut seen: Vec<&str> = index.lines.iter().flat_map(|l| l.content.iter().map(|s| &**s)).collect();
        seen.sort();
        seen.dedup();
        for s in seen {
            *self.songs.entry(s.into()).or_default() += 1;
        }
    }

    /// 0 (in every song) to 1 (in none).
    pub fn of(&self, stem: &str) -> f32 {
        if self.total < 20 {
            return (stem.chars().count() as f32 / 8.0).min(1.0);
        }
        let n = f64::from(*self.songs.get(stem).unwrap_or(&0));
        let idf = ((f64::from(self.total) + 1.0) / (n + 1.0)).ln() / (f64::from(self.total) + 1.0).ln();
        idf.clamp(0.0, 1.0) as f32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    TitleDrop,
    SharedHook,
    Answer,
    Continuation,
    Rhyme,
    Name,
    Theme,
}

/// Where a link sits in one song.
#[derive(Clone, Debug)]
pub struct Spot {
    pub line: usize,
    /// The linked words, `first..last` inclusive; None when the whole line is the link.
    pub words: Option<(usize, usize)>,
    pub t0: f64,
    pub t1: f64,
    pub beat0: Option<f64>,
    pub role: Role,
    pub kind: Kind,
    /// The words' time is confirmed, so cuts may be placed on them.
    pub word_timed: bool,
}

/// A lyric link from A (outgoing) to B (incoming).
#[derive(Clone, Debug)]
pub struct Link {
    pub kind: LinkKind,
    pub a: Spot,
    pub b: Spot,
    /// Evidence for the link alone, 0 to 1.
    pub score: f32,
    /// Evidence times timing and singing confidence and language agreement.
    pub conf: f32,
    /// Raw features beside the score, for the policy.
    pub similarity: f32,
    pub rarity: f32,
    pub same_lang: bool,
}

fn spot(index: &Index, line: usize, words: Option<(usize, usize)>) -> Spot {
    let l = &index.lines[line];
    let (t0, t1, word_timed) = match words {
        Some((i, j)) => (l.words[i].t0, l.words[j].t1, l.words[i..=j].iter().all(|w| w.conf > 0.0)),
        None => (l.t0, l.t1, !l.words.is_empty() && l.words.iter().all(|w| w.conf > 0.0)),
    };
    Spot { line, words, t0, t1, beat0: beat_of(index.grid, t0), role: l.role, kind: l.kind, word_timed }
}

fn confidence(a: &Index, sa: &Spot, b: &Index, sb: &Spot, score: f32) -> (f32, bool) {
    let side = |ix: &Index, s: &Spot| {
        let l = &ix.lines[s.line];
        let w = s.words.map_or(l.conf, |(i, j)| {
            let c = l.words[i..=j].iter().map(|w| w.conf).fold(1.0f32, f32::min);
            if c > 0.0 { c } else { l.conf * 0.6 }
        });
        w * l.vocal.map_or(1.0, |v| 0.5 + 0.5 * v)
    };
    let same = a.lines[sa.line].lang == b.lines[sb.line].lang;
    // Lines in different scripts of one song language (Greeklish against Greek) still sound alike.
    let agree = if same {
        1.0
    } else if a.lang == b.lang {
        0.9
    } else {
        0.8
    };
    (score * side(a, sa) * side(b, sb) * agree, same)
}

/// Longest run of shared content stems between two lines: (start in a, start in b, length).
fn shared_run(a: &Line, b: &Line) -> Option<(usize, usize, usize)> {
    let mut best = None;
    for i in 0..a.words.len() {
        for j in 0..b.words.len() {
            let mut n = 0;
            while i + n < a.words.len() && j + n < b.words.len() && a.words[i + n].stem == b.words[j + n].stem {
                n += 1;
            }
            let has_content = (0..n).any(|k| !stop(&a.words[i + k].norm));
            if has_content && best.is_none_or(|(_, _, m)| n > m) {
                best = Some((i, j, n));
            }
        }
    }
    best
}

/// Every lyric link from A into B, best first, judged with an empty [`Rarity`].
pub fn links(a: &Index, b: &Index) -> Vec<Link> {
    links_with(a, b, &Rarity::default())
}

/// Every lyric link from A into B, best first; most of a link's weight is in its features, for the policy.
pub fn links_with(a: &Index, b: &Index, rarity: &Rarity) -> Vec<Link> {
    let mut out = Vec::new();
    let mut push = |kind, sa: Spot, sb: Spot, score: f32, similarity: f32, rare: f32| {
        let (conf, same_lang) = confidence(a, &sa, b, &sb, score);
        out.push(Link { kind, a: sa, b: sb, score, conf, similarity, rarity: rare, same_lang });
    };
    let b_title_line = b
        .lines
        .iter()
        .position(|l| !b.title_stems.is_empty() && b.title_stems.iter().all(|t| l.words.iter().any(|w| &w.stem == t)));
    for (i, la) in a.lines.iter().enumerate() {
        if !b.title_stems.is_empty() {
            let n = b.title_stems.len();
            let at = la.words.windows(n).position(|w| w.iter().zip(&b.title_stems).all(|(w, t)| &w.stem == t));
            if let Some(p) = at {
                let rare = b.title_stems.iter().map(|t| rarity.of(t)).fold(0.0f32, f32::max);
                let bl = b_title_line.unwrap_or(0);
                if bl < b.lines.len() {
                    let score = (0.7 + 0.1 * n as f32 + 0.2 * rare).min(1.0);
                    push(LinkKind::TitleDrop, spot(a, i, Some((p, p + n - 1))), spot(b, bl, None), score, 1.0, rare);
                }
            }
        }
        for (j, lb) in b.lines.iter().enumerate() {
            let sim = cos(&la.emb, &lb.emb);
            if let Some((p, q, n)) = shared_run(la, lb) {
                let rare = (p..p + n).map(|k| rarity.of(&la.words[k].stem)).fold(0.0f32, f32::max);
                let hook = if matches!(lb.role, Role::Hook | Role::Refrain) { 1.0 } else { 0.7 };
                let score = ((0.45 + 0.15 * n as f32) * (0.5 + 0.5 * rare) * hook).min(0.95);
                push(
                    LinkKind::SharedHook,
                    spot(a, i, Some((p, p + n - 1))),
                    spot(b, j, Some((q, q + n - 1))),
                    score,
                    sim,
                    rare,
                );
            }
            if matches!(la.kind, Kind::Question | Kind::Call) && lb.kind == Kind::Statement {
                let starts_reply = lb.words.first().is_some_and(|w| {
                    matches!(
                        &*w.norm,
                        "i" | "i'm" | "εγω" | "yes" | "no" | "ναι" | "οχι" | "because" | "γιατι" | "cause"
                    )
                });
                let score = (0.3 + 0.6 * sim.max(0.0) + if starts_reply { 0.2 } else { 0.0 }).min(1.0);
                push(LinkKind::Answer, spot(a, i, None), spot(b, j, None), score, sim, 0.0);
            }
            if sim > 0.3 {
                push(LinkKind::Continuation, spot(a, i, None), spot(b, j, None), sim, sim, 0.0);
            }
            if !la.last_rhyme.is_empty() && (la.last_rhyme == lb.last_rhyme || la.last_rhyme == lb.first_rhyme) {
                let weak = la.last_rhyme_weak || lb.last_rhyme_weak;
                let len = la.last_rhyme.chars().count() as f32;
                let score = ((0.3 + 0.08 * len) * if weak { 0.6 } else { 1.0 }).min(0.8);
                let wa = la.words.len().saturating_sub(1);
                let wb = if la.last_rhyme == lb.last_rhyme { lb.words.len().saturating_sub(1) } else { 0 };
                push(LinkKind::Rhyme, spot(a, i, Some((wa, wa))), spot(b, j, Some((wb, wb))), score, sim, 0.0);
            }
        }
    }
    for name in a.names.iter().filter(|n| b.names.contains(*n)) {
        let find = |ix: &Index| {
            ix.lines.iter().enumerate().find_map(|(i, l)| l.words.iter().position(|w| &w.stem == name).map(|p| (i, p)))
        };
        if let (Some((i, p)), Some((j, q))) = (find(a), find(b)) {
            push(LinkKind::Name, spot(a, i, Some((p, p))), spot(b, j, Some((q, q))), 0.7, 1.0, rarity.of(name));
        }
    }
    let shared_theme: Vec<&str> = a.theme.iter().filter(|t| b.theme.contains(*t)).map(|t| &**t).collect();
    if !shared_theme.is_empty() && !a.lines.is_empty() && !b.lines.is_empty() {
        let sim = cos(&a.song_emb(), &b.song_emb());
        let score = (0.15 + 0.1 * shared_theme.len() as f32 + 0.2 * sim.max(0.0)).min(0.6);
        push(LinkKind::Theme, spot(a, 0, None), spot(b, 0, None), score, sim, 0.0);
    }
    out.sort_by(|x, y| y.conf.total_cmp(&x.conf));
    out.truncate(64);
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    /// Loop-roll A's linked word and land B on the same word.
    WordBridge,
    /// A's question or call ends; cut to B's answering line.
    AnswerCut,
    /// Echo on A's last word, A out, B in under the tail.
    EchoThrow,
    /// B's vocal stem over A's instrumental before B is fully in.
    AcapellaTease,
    /// A's refrain into B's refrain.
    RefrainSwap,
    /// Both vocals at once.
    DoubleVocal,
}

/// A lyric move the policy may choose, timed. Times in A are A's seconds, in B B's seconds.
#[derive(Clone, Debug)]
pub struct Action {
    pub kind: ActionKind,
    /// The link it is built on, in the slice given to [`lyric_actions`].
    pub link: usize,
    /// When on A the move begins (the roll, the echo, the tease).
    pub a_from: f64,
    /// When on A B starts playing, and A's last sound may be cut: never inside a word.
    pub a_switch: f64,
    /// Where in B playback starts at `a_switch`.
    pub b_cue: f64,
    /// How long the words at the move last, in beats of A, when there is a grid.
    pub word_beats: Option<f64>,
    /// How far the move's word is off A's beat, 0 to 0.5.
    pub off_beat: Option<f64>,
    /// Seconds both vocals sound together.
    pub overlap: f64,
    /// B's tempo over A's, for the policy's tempo and key checks.
    pub tempo_ratio: Option<f64>,
    pub conf: f32,
}

/// The lyric moves each link allows, with their times; a move needing word times is only offered on confirmed ones.
pub fn lyric_actions(a: &Index, b: &Index, links: &[Link]) -> Vec<Action> {
    let beat = a.beat_len();
    let tempo_ratio = a.grid.zip(b.grid).filter(|(x, _)| x.bpm > 0.0).map(|(x, y)| y.bpm / x.bpm);
    let mut out = Vec::new();
    for (n, l) in links.iter().enumerate() {
        if l.kind == LinkKind::Theme {
            continue;
        }
        let a_line = &a.lines[l.a.line];
        let b_line = &b.lines[l.b.line];
        let make = |kind, a_from: f64, a_switch: f64, b_cue: f64, overlap: f64, conf: f32| Action {
            kind,
            link: n,
            a_from,
            a_switch,
            b_cue,
            word_beats: beat.map(|bt| (l.a.t1 - l.a.t0) / bt),
            off_beat: on_beat.map(|b| (b - b.round()).abs()),
            overlap,
            tempo_ratio,
            conf,
        };
        // The move's beat: its first word's, else its line's, else the link's start.
        let first_word = l.a.words.and_then(|(i, _)| a_line.words.get(i)).and_then(|w| w.beat);
        let on_beat = first_word.or(if l.a.words.is_none() { a_line.beat0 } else { None }).or(l.a.beat0);
        // Rare shared words make a word move surer; a weak link alone makes every move less so.
        let evidence = (0.6 + 0.4 * l.score) * (0.85 + 0.15 * l.rarity);
        let b_bar = b.bar_start(l.b.t0);
        if l.a.word_timed && l.b.word_timed && l.a.words.is_some() {
            let switch = a.safe_cut(l.a.t1);
            out.push(make(ActionKind::WordBridge, l.a.t0, switch, b_bar, 0.0, l.conf * evidence));
        }
        if l.kind == LinkKind::Answer && l.a.kind != Kind::Statement {
            let switch = a.safe_cut(a_line.t1);
            out.push(make(ActionKind::AnswerCut, a_line.t0, switch, b_bar, 0.0, l.conf));
        }
        if let Some(last) = a_line.words.last().filter(|w| w.conf > 0.0) {
            let switch = a.safe_cut(last.t1);
            out.push(make(ActionKind::EchoThrow, last.t0, switch, b_bar, 0.0, l.conf * 0.9));
        }
        if matches!(l.a.role, Role::Hook | Role::Refrain) && matches!(l.b.role, Role::Hook | Role::Refrain) {
            let last = a.lines.iter().rposition(|x| x.group.is_some() && x.group == a_line.group && x.t0 >= a_line.t0);
            let end = last.map_or(a_line.t1, |i| a.lines[i].t1);
            let switch = a.safe_cut(end);
            out.push(make(ActionKind::RefrainSwap, a_line.t0, switch, b_bar, 0.0, l.conf));
        }
        if let Some(gap) = vocal_gap(a, a_line.t1, b_line.t1 - b_line.t0) {
            let len = b_line.t1 - b_line.t0;
            let start = a.safe_cut(gap);
            out.push(make(ActionKind::AcapellaTease, start, a.safe_cut(start + len), b_bar, 0.0, l.conf * 0.8));
        }
        // Two voices at once only in one language, the more alike the lines the surer.
        if l.kind != LinkKind::Answer && tempo_ratio.is_some() && l.same_lang {
            let len = (a_line.t1 - a_line.t0).min(b_line.t1 - b_line.t0);
            let a_bar = a.bar_start(a_line.t0);
            out.push(make(
                ActionKind::DoubleVocal,
                a_bar,
                a.safe_cut(a_line.t1),
                b_bar,
                len,
                l.conf * 0.7 * (0.5 + 0.5 * l.similarity),
            ));
        }
    }
    // Best first; at equal confidence the one with less singing over singing, then the stronger (earlier) link.
    out.sort_by(|x, y| y.conf.total_cmp(&x.conf).then(x.overlap.total_cmp(&y.overlap)).then(x.link.cmp(&y.link)));
    out
}

/// The first stretch after `from` with no singing in A, long enough for `len` seconds of B's line.
fn vocal_gap(a: &Index, from: f64, len: f64) -> Option<f64> {
    let mut t = from;
    for l in a.lines.iter().filter(|l| l.t1 > from) {
        if l.t0 - t >= len {
            return Some(t);
        }
        t = t.max(l.t1);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(t: f64, text: &str) -> lrc::Line {
        let words = text
            .split_whitespace()
            .enumerate()
            .map(|(i, w)| lrc::Word { start: t + i as f64 * 0.5, text: format!("{w} ") })
            .collect::<Vec<_>>();
        let end = Some(t + words.len() as f64 * 0.5);
        lrc::Line { start: Some(t), text: text.into(), words, end }
    }

    fn song<'a>(title: &'a str, lines: &'a [lrc::Line], checked: bool) -> Song<'a> {
        Song {
            title,
            artist: "",
            lines,
            checked,
            grid: Some(Grid { bpm: 120.0, first_beat: 0.0 }),
            bars: None,
            phrases: &[],
            vocal: None,
        }
    }

    #[test]
    fn greek_rhyme_is_stress_aware() {
        assert_eq!(rhyme_key("φυλακή", false).0, rhyme_key("κλειδί", false).0);
        assert_ne!(rhyme_key("καρδιά", false).0, rhyme_key("φυλακή", false).0);
        assert_eq!(greeklish_sound("agapi"), greek_sound("αγάπη").0);
        assert_eq!(rhyme_key("night", false).0, rhyme_key("light", false).0);
    }

    #[test]
    fn refrain_and_question() {
        let l = [
            line(0.0, "Who is gonna save me?"),
            line(4.0, "Dancing in the moonlight"),
            line(8.0, "Dancing in the moonlight"),
        ];
        let ix = Index::build(&song("x", &l, true));
        assert_eq!(ix.lines[0].kind, Kind::Question);
        assert_eq!(ix.lines[1].role, Role::Refrain);
        assert_eq!(ix.lines[1].repeats, 2);
    }

    #[test]
    fn title_drop_and_shared_hook() {
        let a = [line(0.0, "We keep dancing in the moonlight tonight")];
        let b = [line(2.0, "Moonlight shines on everyone")];
        let ia = Index::build(&song("A", &a, true));
        let ib = Index::build(&song("Moonlight", &b, true));
        let found = links(&ia, &ib);
        assert!(found.iter().any(|l| l.kind == LinkKind::TitleDrop));
        assert!(found.iter().any(|l| l.kind == LinkKind::SharedHook && l.a.word_timed));
        let acts = lyric_actions(&ia, &ib, &found);
        let bridge = acts.iter().find(|x| x.kind == ActionKind::WordBridge).unwrap();
        assert!(bridge.a_switch >= ia.lines[0].t1 - 1e-9, "never cut mid-word");
    }

    #[test]
    fn unchecked_words_make_no_word_moves() {
        let a = [line(0.0, "dancing in the moonlight")];
        let b = [line(2.0, "moonlight again")];
        let ia = Index::build(&song("A", &a, false));
        let ib = Index::build(&song("B", &b, false));
        let found = links(&ia, &ib);
        assert!(found.iter().all(|l| !l.a.word_timed));
        let acts = lyric_actions(&ia, &ib, &found);
        assert!(acts.iter().all(|x| !matches!(x.kind, ActionKind::WordBridge | ActionKind::EchoThrow)));
    }

    #[test]
    fn safe_cut_skips_singing() {
        let a = [line(0.0, "one two three four five six seven eight nine ten")];
        let ia = Index::build(&song("A", &a, true));
        let cut = ia.safe_cut(1.0);
        assert!(cut >= ia.lines[0].t1 - 1e-9);
        assert!((cut / 2.0).fract().abs() < 1e-9, "on a bar line");
    }
}
