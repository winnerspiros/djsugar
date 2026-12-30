//! Smart lists: a typed query (`bpm:120-126 key:8A~ energy>=7 not tag:vocal`), the same query as rows of
//! rules for touch, and saved views with up to five pinned. Callers describe each song as `Facts`.

use std::fmt;

/// What a query can ask of one song; the caller fills what it knows and leaves the rest None or empty.
#[derive(Clone, Debug, Default)]
pub struct Facts<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub genre: &'a str,
    pub bpm: Option<f32>,
    pub key: Option<Key>,
    pub energy: Option<u8>,
    /// Stars, 1 to 5.
    pub rating: Option<u8>,
    /// Times played.
    pub plays: u32,
    pub year: Option<u16>,
    pub tags: &'a [Box<str>],
    pub status: Status,
    pub stems: bool,
    pub lyrics: bool,
    pub cues: bool,
}

/// How far a song is through preparing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Unmapped,
    Mapped,
    Ready,
}

impl Status {
    pub const ALL: [Status; 3] = [Status::Unmapped, Status::Mapped, Status::Ready];

    pub fn word(self) -> &'static str {
        match self {
            Status::Unmapped => "unmapped",
            Status::Mapped => "mapped",
            Status::Ready => "ready",
        }
    }

    fn read(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|x| x.word() == s)
    }
}

/// A key on the wheel: 1 to 12 and minor (A) or major (B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub num: u8,
    pub minor: bool,
}

impl Key {
    /// Reads `8A`, `8b`, `Am`, `F#m`, `Db` or `C`.
    pub fn read(s: &str) -> Option<Self> {
        let s = s.trim();
        let low = s.to_ascii_lowercase();
        if let Some(n) = low.strip_suffix('a').or(low.strip_suffix('b')).and_then(|n| n.parse::<u8>().ok()) {
            return (1..=12).contains(&n).then_some(Key { num: n, minor: low.ends_with('a') });
        }
        let mut c = s.chars();
        let pc: i32 = match c.next()?.to_ascii_uppercase() {
            'C' => 0,
            'D' => 2,
            'E' => 4,
            'F' => 5,
            'G' => 7,
            'A' => 9,
            'B' => 11,
            _ => return None,
        };
        let rest: String = c.collect();
        let (shift, rest) = match rest.chars().next() {
            Some('#') => (1, &rest[1..]),
            Some('b') if rest.len() == 1 || rest[1..].starts_with('m') => (-1, &rest[1..]),
            _ => (0, &rest[..]),
        };
        let minor = match rest {
            "" => false,
            "m" | "min" => true,
            _ => return None,
        };
        let pc = (pc + shift).rem_euclid(12);
        let num = ((pc * 7 + if minor { 4 } else { 7 }) % 12 + 1) as u8;
        Some(Key { num, minor })
    }

    /// Same key, one step either way round the wheel, or the relative major or minor.
    pub fn fits(self, other: Key) -> bool {
        let step = (i16::from(self.num) - i16::from(other.num)).rem_euclid(12);
        (self.minor == other.minor && matches!(step, 0 | 1 | 11)) || (self.num == other.num)
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.num, if self.minor { 'A' } else { 'B' })
    }
}

/// The fields a rule can ask about, in the order the rule builder offers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Text,
    Title,
    Artist,
    Genre,
    Bpm,
    Key,
    Energy,
    Rating,
    Plays,
    Year,
    Tag,
    Status,
    Has,
}

impl Field {
    pub const ALL: [Field; 13] = [
        Field::Text,
        Field::Title,
        Field::Artist,
        Field::Genre,
        Field::Bpm,
        Field::Key,
        Field::Energy,
        Field::Rating,
        Field::Plays,
        Field::Year,
        Field::Tag,
        Field::Status,
        Field::Has,
    ];

    pub fn word(self) -> &'static str {
        match self {
            Field::Text => "text",
            Field::Title => "title",
            Field::Artist => "artist",
            Field::Genre => "genre",
            Field::Bpm => "bpm",
            Field::Key => "key",
            Field::Energy => "energy",
            Field::Rating => "rating",
            Field::Plays => "plays",
            Field::Year => "year",
            Field::Tag => "tag",
            Field::Status => "status",
            Field::Has => "has",
        }
    }

    fn read(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.word() == s)
    }

    /// The ways the rule builder may compare this field.
    pub fn ops(self) -> &'static [Op] {
        match self {
            Field::Bpm => &[Op::Is, Op::Near, Op::Range, Op::AtLeast, Op::AtMost],
            Field::Energy | Field::Rating | Field::Plays | Field::Year => &[Op::Is, Op::Range, Op::AtLeast, Op::AtMost],
            Field::Key => &[Op::Is, Op::Near],
            _ => &[Op::Is],
        }
    }

    /// Values to offer as chips; empty when any text goes.
    pub fn choices(self) -> &'static [&'static str] {
        match self {
            Field::Status => &["unmapped", "mapped", "ready"],
            Field::Has => &["stems", "lyrics", "cues", "key", "bpm", "energy"],
            _ => &[],
        }
    }
}

/// How a rule compares; `Is` on text fields means contains, `Near` is a key that mixes or a tempo within 4 %.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Is,
    Near,
    Range,
    AtLeast,
    AtMost,
}

/// One test on one field.
#[derive(Clone, Debug, PartialEq)]
pub enum Test {
    Text(Field, String),
    Num(Field, f32, f32),
    Bpm(f32, f32),
    Key(Key, bool),
    Status(Status),
    Has(String),
}

/// A parsed query.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    All,
    Test(Test),
    Not(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
}

/// Why a query could not be read, and from which character.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub at: usize,
    pub why: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (at {})", self.why, self.at + 1)
    }
}

impl Expr {
    /// Reads a query; words side by side must all match, `or` and `not`/`-` and brackets as usual.
    pub fn parse(text: &str) -> Result<Expr, Error> {
        let toks = lex(text)?;
        let mut p = Parser { toks, at: 0, end: text.len() };
        let e = p.or()?;
        match p.toks.get(p.at) {
            None => Ok(e),
            Some(t) => Err(Error { at: t.at, why: "unexpected )".into() }),
        }
    }

    pub fn matches(&self, f: &Facts) -> bool {
        match self {
            Expr::All => true,
            Expr::Test(t) => t.matches(f),
            Expr::Not(e) => !e.matches(f),
            Expr::And(v) => v.iter().all(|e| e.matches(f)),
            Expr::Or(v) => v.iter().any(|e| e.matches(f)),
        }
    }

    /// The indices of the items that match, in their order.
    pub fn filter<'a, T>(&self, items: &'a [T], facts: impl Fn(&'a T) -> Facts<'a>) -> Vec<usize> {
        (0..items.len()).filter(|&i| self.matches(&facts(&items[i]))).collect()
    }
}

impl Test {
    fn matches(&self, f: &Facts) -> bool {
        match self {
            Test::Text(field, want) => {
                let has = |s: &str| fold(s).contains(want.as_str());
                match field {
                    Field::Title => has(f.title),
                    Field::Artist => has(f.artist),
                    Field::Genre => has(f.genre),
                    Field::Tag => f.tags.iter().any(|t| fold(t) == *want),
                    _ => has(f.title) || has(f.artist) || has(f.genre) || f.tags.iter().any(|t| has(t)),
                }
            }
            Test::Num(field, lo, hi) => {
                let v = match field {
                    Field::Energy => f.energy.map(f32::from),
                    // An unrated song counts as no stars, so rating<3 finds it.
                    Field::Rating => Some(f32::from(f.rating.unwrap_or(0))),
                    Field::Plays => Some(f.plays as f32),
                    _ => f.year.map(f32::from),
                };
                v.is_some_and(|v| v >= *lo && v <= *hi)
            }
            // A tempo at half or double also fits.
            Test::Bpm(lo, hi) => f.bpm.is_some_and(|b| [b, b * 2.0, b / 2.0].iter().any(|b| b >= lo && b <= hi)),
            Test::Key(k, near) => f.key.is_some_and(|x| if *near { k.fits(x) } else { *k == x }),
            Test::Status(s) => f.status == *s,
            Test::Has(what) => match what.as_str() {
                "stems" => f.stems,
                "lyrics" => f.lyrics,
                "cues" => f.cues,
                "key" => f.key.is_some(),
                "bpm" => f.bpm.is_some(),
                "energy" => f.energy.is_some(),
                "tags" => !f.tags.is_empty(),
                _ => false,
            },
        }
    }
}

fn fold(s: &str) -> String {
    s.to_lowercase()
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Open,
    Close,
    Or,
    And,
    Not,
    Word(String),
}

struct Lexed {
    tok: Tok,
    at: usize,
}

fn lex(text: &str) -> Result<Vec<Lexed>, Error> {
    let mut out = Vec::new();
    let mut it = text.char_indices().peekable();
    while let Some(&(at, c)) = it.peek() {
        if c.is_whitespace() {
            it.next();
            continue;
        }
        if c == '(' || c == ')' {
            it.next();
            out.push(Lexed { tok: if c == '(' { Tok::Open } else { Tok::Close }, at });
            continue;
        }
        if c == '-' {
            it.next();
            out.push(Lexed { tok: Tok::Not, at });
            continue;
        }
        let mut w = String::new();
        let mut quoted = false;
        while let Some(&(_, c)) = it.peek() {
            if c == '"' {
                quoted = !quoted;
            } else if !quoted && (c.is_whitespace() || c == '(' || c == ')') {
                break;
            } else {
                w.push(c);
            }
            it.next();
        }
        if quoted {
            return Err(Error { at, why: "a quote is not closed".into() });
        }
        let tok = match w.to_lowercase().as_str() {
            "or" | "|" => Tok::Or,
            "and" | "&" => Tok::And,
            "not" | "!" => Tok::Not,
            _ => Tok::Word(w),
        };
        out.push(Lexed { tok, at });
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Lexed>,
    at: usize,
    end: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at).map(|t| &t.tok)
    }

    fn here(&self) -> usize {
        self.toks.get(self.at).map_or(self.end, |t| t.at)
    }

    fn or(&mut self) -> Result<Expr, Error> {
        let mut v = vec![self.and()?];
        while self.peek() == Some(&Tok::Or) {
            self.at += 1;
            v.push(self.and()?);
        }
        Ok(if v.len() == 1 { v.remove(0) } else { Expr::Or(v) })
    }

    fn and(&mut self) -> Result<Expr, Error> {
        let mut v = Vec::new();
        loop {
            match self.peek() {
                None | Some(Tok::Close | Tok::Or) => break,
                Some(Tok::And) => self.at += 1,
                _ => v.push(self.not()?),
            }
        }
        Ok(match v.len() {
            0 => Expr::All,
            1 => v.remove(0),
            _ => Expr::And(v),
        })
    }

    fn not(&mut self) -> Result<Expr, Error> {
        let at = self.here();
        match self.toks.get(self.at).map(|t| t.tok.clone()) {
            Some(Tok::Not) => {
                self.at += 1;
                Ok(Expr::Not(Box::new(self.not()?)))
            }
            Some(Tok::Open) => {
                self.at += 1;
                let e = self.or()?;
                if self.peek() != Some(&Tok::Close) {
                    return Err(Error { at, why: "a bracket is not closed".into() });
                }
                self.at += 1;
                Ok(e)
            }
            Some(Tok::Word(w)) => {
                self.at += 1;
                word(&w).map(Expr::Test).map_err(|why| Error { at, why })
            }
            _ => Err(Error { at, why: "something is missing here".into() }),
        }
    }
}

/// One word: `field:value`, `field>=n`, `field<=n`, `field>n`, `field<n`, or plain text.
fn word(w: &str) -> Result<Test, String> {
    let split = w.find([':', '>', '<', '=']).map(|i| (&w[..i], &w[i..]));
    let Some((name, field)) = split.and_then(|(n, rest)| Field::read(&n.to_lowercase()).map(|f| (rest, f))) else {
        return Ok(Test::Text(Field::Text, fold(w)));
    };
    let (op, v) = [">=", "<=", ":", ">", "<", "="]
        .iter()
        .find_map(|op| name.strip_prefix(op).map(|v| (*op, v.trim())))
        .unwrap_or((":", name));
    let bad = || format!("{} cannot be {v}", field.word());
    let num = |s: &str| s.parse::<f32>().map_err(|_| bad());
    let span = |slack: f32| -> Result<(f32, f32), String> {
        Ok(match op {
            ">=" => (num(v)?, f32::INFINITY),
            ">" => (num(v)? + slack, f32::INFINITY),
            "<=" => (f32::NEG_INFINITY, num(v)?),
            "<" => (f32::NEG_INFINITY, num(v)? - slack),
            _ => match v.split_once('-') {
                Some((a, b)) => (num(a)?, num(b)?),
                None => (num(v)?, num(v)?),
            },
        })
    };
    if v.is_empty() {
        return Err(format!("{} needs a value", field.word()));
    }
    Ok(match field {
        Field::Bpm => match v.strip_suffix('~') {
            Some(b) if op == ":" => {
                let b = num(b)?;
                Test::Bpm(b * 0.96, b * 1.04)
            }
            _ => {
                let (lo, hi) = span(0.01)?;
                // A bare tempo is the whole beat: 124 takes 124.0 to 124.99.
                Test::Bpm(lo, if op == ":" && !v.contains('-') { hi + 0.99 } else { hi })
            }
        },
        Field::Energy | Field::Rating | Field::Plays | Field::Year => {
            let (lo, hi) = span(1.0)?;
            Test::Num(field, lo, hi)
        }
        Field::Key => {
            let (k, near) = v.strip_suffix('~').map_or((v, false), |k| (k, true));
            Test::Key(Key::read(k).ok_or_else(bad)?, near)
        }
        Field::Status => Test::Status(Status::read(&v.to_lowercase()).ok_or_else(bad)?),
        Field::Has => Test::Has(v.to_lowercase()),
        _ => Test::Text(field, fold(v)),
    })
}

fn quote(s: &str) -> String {
    if s.is_empty() || s.contains(|c: char| c.is_whitespace() || "()\"".contains(c)) || s.starts_with('-') {
        format!("\"{}\"", s.replace('"', ""))
    } else {
        s.to_string()
    }
}

fn n(v: f32) -> String {
    format!("{}", (v * 100.0).round() / 100.0)
}

impl fmt::Display for Test {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let span = |name: &str, lo: f32, hi: f32| match (lo.is_finite(), hi.is_finite()) {
            (true, false) => format!("{name}>={}", n(lo)),
            (false, true) => format!("{name}<={}", n(hi)),
            _ if lo == hi => format!("{name}:{}", n(lo)),
            _ => format!("{name}:{}-{}", n(lo), n(hi)),
        };
        let s = match self {
            Test::Text(Field::Text, w) => quote(w),
            Test::Text(field, w) => format!("{}:{}", field.word(), quote(w)),
            Test::Num(field, lo, hi) => span(field.word(), *lo, *hi),
            Test::Bpm(lo, hi) if hi.is_finite() && lo.is_finite() && (hi - lo - 0.99).abs() < 1e-3 => {
                format!("bpm:{}", n(*lo))
            }
            Test::Bpm(lo, hi) if lo.is_finite() && hi.is_finite() && (hi / lo - 1.04 / 0.96).abs() < 1e-4 => {
                format!("bpm:{}~", n(lo / 0.96))
            }
            Test::Bpm(lo, hi) => span("bpm", *lo, *hi),
            Test::Key(k, near) => format!("key:{k}{}", if *near { "~" } else { "" }),
            Test::Status(s) => format!("status:{}", s.word()),
            Test::Has(w) => format!("has:{w}"),
        };
        f.write_str(&s)
    }
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let join = |v: &[Expr], sep: &str| {
            v.iter()
                .map(|e| match e {
                    Expr::Or(_) | Expr::And(_) => format!("({e})"),
                    _ => e.to_string(),
                })
                .collect::<Vec<_>>()
                .join(sep)
        };
        match self {
            Expr::All => Ok(()),
            Expr::Test(t) => write!(f, "{t}"),
            Expr::Not(e) => match **e {
                Expr::Test(_) | Expr::Not(_) => write!(f, "-{e}"),
                _ => write!(f, "-({e})"),
            },
            Expr::And(v) => f.write_str(&join(v, " ")),
            Expr::Or(v) => f.write_str(&join(v, " or ")),
        }
    }
}

/// A row in the rule builder.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub field: Field,
    pub op: Op,
    pub value: String,
    pub not: bool,
}

impl Rule {
    pub fn new(field: Field) -> Self {
        Rule { field, op: Op::Is, value: String::new(), not: false }
    }

    /// The rule as query text; None while its value is empty or wrong.
    pub fn text(&self) -> Option<String> {
        let v = self.value.trim();
        let name = self.field.word();
        if v.is_empty() {
            return None;
        }
        let body = match (self.field, self.op) {
            (Field::Text, _) => quote(v),
            (_, Op::Near) => format!("{name}:{v}~"),
            (_, Op::AtLeast) => format!("{name}>={v}"),
            (_, Op::AtMost) => format!("{name}<={v}"),
            _ => format!("{name}:{}", quote(v)),
        };
        let t = word(&body).ok()?;
        Some(format!("{}{t}", if self.not { "-" } else { "" }))
    }

    fn of(t: &Test, not: bool) -> Rule {
        let (field, op, value) = match t {
            Test::Text(f, w) => (*f, Op::Is, w.clone()),
            Test::Status(s) => (Field::Status, Op::Is, s.word().into()),
            Test::Has(w) => (Field::Has, Op::Is, w.clone()),
            Test::Key(k, near) => (Field::Key, if *near { Op::Near } else { Op::Is }, k.to_string()),
            _ => {
                let s = t.to_string();
                let i = s.find([':', '>', '<']).unwrap_or(0);
                let field = Field::read(&s[..i]).unwrap_or(Field::Text);
                let rest = &s[i..];
                let (op, v) = if let Some(v) = rest.strip_prefix(">=") {
                    (Op::AtLeast, v)
                } else if let Some(v) = rest.strip_prefix("<=") {
                    (Op::AtMost, v)
                } else if let Some(v) = rest.strip_prefix(':').and_then(|v| v.strip_suffix('~')) {
                    (Op::Near, v)
                } else {
                    let v = &rest[1..];
                    (if v.contains('-') { Op::Range } else { Op::Is }, v)
                };
                (field, op, v.to_string())
            }
        };
        Rule { field, op, value, not }
    }
}

/// Rows of rules that must all, or any one, hold.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Rules {
    pub any: bool,
    pub rules: Vec<Rule>,
}

impl Rules {
    /// The rows as query text, skipping rows not yet filled in.
    pub fn text(&self) -> String {
        let v: Vec<String> = self.rules.iter().filter_map(Rule::text).collect();
        v.join(if self.any { " or " } else { " " })
    }

    /// The query as rows; None when it nests deeper than rows can show, so it stays text.
    pub fn of(e: &Expr) -> Option<Rules> {
        let one = |e: &Expr| match e {
            Expr::Test(t) => Some(Rule::of(t, false)),
            Expr::Not(x) => match &**x {
                Expr::Test(t) => Some(Rule::of(t, true)),
                _ => None,
            },
            _ => None,
        };
        let (any, v): (bool, &[Expr]) = match e {
            Expr::All => return Some(Rules::default()),
            Expr::And(v) => (false, v),
            Expr::Or(v) => (true, v),
            _ => (false, std::slice::from_ref(e)),
        };
        Some(Rules { any, rules: v.iter().map(one).collect::<Option<_>>()? })
    }
}

/// A saved smart list.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub name: String,
    pub query: String,
    pub pinned: bool,
}

/// Saved views; at most `PINS` pinned, shown first in the order they were pinned.
#[derive(Clone, Debug, PartialEq)]
pub struct Views {
    pub list: Vec<View>,
}

pub const PINS: usize = 5;

impl Default for Views {
    /// A few to start from.
    fn default() -> Self {
        let v = |name: &str, query: &str, pinned| View { name: name.into(), query: query.into(), pinned };
        Views {
            list: vec![
                v("Not mapped yet", "status:unmapped", true),
                v("Peak time", "energy>=7 bpm:124-132", true),
                v("Warm up", "energy<=5", true),
                v("Has stems", "has:stems", false),
                v("No key yet", "-has:key", false),
            ],
        }
    }
}

impl Views {
    /// Adds or replaces the view of that name.
    pub fn put(&mut self, name: &str, query: &str) {
        match self.list.iter_mut().find(|v| v.name == name) {
            Some(v) => v.query = query.into(),
            None => self.list.push(View { name: name.into(), query: query.into(), pinned: false }),
        }
    }

    pub fn remove(&mut self, name: &str) {
        self.list.retain(|v| v.name != name);
    }

    /// Pins or unpins; false when five are pinned already.
    pub fn pin(&mut self, name: &str, on: bool) -> bool {
        if on && self.pinned().count() >= PINS {
            return false;
        }
        let Some(i) = self.list.iter().position(|v| v.name == name) else { return false };
        let mut v = self.list.remove(i);
        v.pinned = on;
        let at = self.pinned().count();
        self.list.insert(at, v);
        true
    }

    pub fn pinned(&self) -> impl Iterator<Item = &View> {
        self.list.iter().filter(|v| v.pinned)
    }

    pub fn get(&self, name: &str) -> Option<&View> {
        self.list.iter().find(|v| v.name == name)
    }

    fn write(&self) -> String {
        let clean = |s: &str| s.replace(['\t', '\n'], " ");
        self.list.iter().map(|v| format!("{}\t{}\t{}\n", u8::from(v.pinned), clean(&v.name), clean(&v.query))).collect()
    }

    fn read(text: &str) -> Views {
        let mut list: Vec<View> = text
            .lines()
            .filter_map(|l| {
                let mut f = l.splitn(3, '\t');
                let pinned = f.next()? == "1";
                Some(View { pinned, name: f.next()?.into(), query: f.next().unwrap_or("").into() })
            })
            .collect();
        let mut pins = 0;
        for v in &mut list {
            v.pinned &= pins < PINS;
            pins += usize::from(v.pinned);
        }
        list.sort_by_key(|v| !v.pinned);
        Views { list }
    }

    /// The kept views, or the starting ones.
    pub fn load() -> Views {
        kept_path().and_then(|p| std::fs::read_to_string(p).ok()).map_or_else(Views::default, |t| Views::read(&t))
    }

    pub fn save(&self) {
        let Some(p) = kept_path() else { return };
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, self.write()).is_ok() {
            let _ = std::fs::rename(tmp, p);
        }
    }
}

fn kept_path() -> Option<std::path::PathBuf> {
    crate::store::dir().map(|d| d.join("views.txt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(tags: &[Box<str>]) -> Facts<'_> {
        Facts {
            title: "Night Drive",
            artist: "Lune",
            genre: "Deep House",
            bpm: Some(124.0),
            key: Key::read("8A"),
            energy: Some(7),
            year: Some(2019),
            tags,
            status: Status::Mapped,
            stems: true,
            ..Facts::default()
        }
    }

    fn hit(q: &str) -> bool {
        let tags: Vec<Box<str>> = vec!["warm".into(), "vocal".into()];
        Expr::parse(q).unwrap().matches(&song(&tags))
    }

    #[test]
    fn stars_and_plays_are_asked_for_and_an_unrated_song_has_none() {
        let tags: Vec<Box<str>> = Vec::new();
        let rated = Facts { rating: Some(4), plays: 3, ..song(&tags) };
        let ask = |q: &str, f: &Facts| Expr::parse(q).unwrap().matches(f);
        assert!(ask("rating>=4", &rated) && ask("plays:1-5", &rated) && !ask("plays>3", &rated));
        assert!(ask("rating<1", &song(&tags)) && !ask("rating>=1", &song(&tags)));
    }

    #[test]
    fn keys_read_both_ways_and_fit() {
        for (name, cam) in
            [("Am", "8A"), ("C", "8B"), ("F#m", "11A"), ("Db", "3B"), ("Cm", "5A"), ("Bbm", "3A"), ("e", "12B")]
        {
            assert_eq!(Key::read(name).unwrap().to_string(), cam, "{name}");
        }
        let k = Key::read("8A").unwrap();
        for f in ["7A", "9A", "8B", "8A"] {
            assert!(k.fits(Key::read(f).unwrap()), "{f}");
        }
        assert!(Key::read("12A").unwrap().fits(Key::read("1A").unwrap()));
        assert!(!k.fits(Key::read("9B").unwrap()));
        assert_eq!(Key::read("13A"), None);
    }

    #[test]
    fn fields_match() {
        assert!(hit("bpm:120-126 key:8A~ energy>=7"));
        assert!(hit("bpm:124") && !hit("bpm:125") && hit("bpm:62"));
        assert!(hit("bpm:128~") && !hit("bpm:132~"));
        assert!(hit("key:9A~") && !hit("key:9A"));
        assert!(hit("key:Am") && !hit("energy>7") && hit("energy<8"));
        assert!(hit("tag:warm") && !hit("tag:war") && hit("genre:house") && hit("year:2010-2019"));
        assert!(hit("status:mapped") && !hit("status:unmapped"));
        assert!(hit("has:stems") && !hit("has:lyrics") && hit("-has:lyrics"));
        assert!(hit("night") && hit("\"night drive\"") && !hit("day"));
    }

    #[test]
    fn logic_and_brackets() {
        assert!(hit("day or night"));
        assert!(!hit("day and night"));
        assert!(hit("not (day or techno) lune"));
        assert!(hit("(energy>=9 or tag:vocal) bpm>=120"));
        assert!(hit("") && hit("   "));
        assert!(hit("--night") && !hit("-night"));
    }

    #[test]
    fn errors_say_where() {
        assert_eq!(Expr::parse("(bpm:120").unwrap_err().at, 0);
        assert_eq!(Expr::parse("a )").unwrap_err().at, 2);
        assert!(Expr::parse("bpm:fast").is_err());
        assert!(Expr::parse("key:H").is_err());
        assert!(Expr::parse("energy>=").is_err());
        assert!(Expr::parse("\"open").is_err());
        assert!(Expr::parse("status:soon").is_err());
        // An unknown field is plain text.
        assert_eq!(Expr::parse("mood:dark").unwrap(), Expr::Test(Test::Text(Field::Text, "mood:dark".into())));
    }

    #[test]
    fn text_round_trips() {
        for q in [
            "bpm:120-126 key:8A~ energy>=7",
            "bpm:124 or bpm:128~",
            "-(tag:vocal or genre:techno) year<=1999",
            "\"night drive\" status:ready has:lyrics",
        ] {
            let e = Expr::parse(q).unwrap();
            assert_eq!(e.to_string(), q);
            assert_eq!(Expr::parse(&e.to_string()).unwrap(), e);
        }
    }

    #[test]
    fn rules_and_text_agree() {
        let e = Expr::parse("bpm:120-126 key:8A~ energy>=7 -tag:vocal").unwrap();
        let r = Rules::of(&e).unwrap();
        assert_eq!(r.rules.len(), 4);
        assert_eq!(r.rules[0].op, Op::Range);
        assert_eq!(r.rules[1].op, Op::Near);
        assert_eq!(r.rules[2].op, Op::AtLeast);
        assert!(r.rules[3].not);
        assert_eq!(Expr::parse(&r.text()).unwrap(), e);
        assert!(Rules::of(&Expr::parse("a (b or c)").unwrap()).is_none());
        let mut r = Rules { any: true, rules: vec![Rule::new(Field::Genre), Rule::new(Field::Bpm)] };
        r.rules[0].value = "disco".into();
        assert_eq!(r.text(), "genre:disco");
        r.rules[1].value = "fast".into();
        assert_eq!(r.text(), "genre:disco");
        r.rules[1].value = "118".into();
        r.rules[1].op = Op::AtLeast;
        assert_eq!(r.text(), "genre:disco or bpm>=118");
    }

    #[test]
    fn filter_keeps_order() {
        let tags: Vec<Box<str>> = Vec::new();
        let items = [100.0, 124.0, 126.0, 140.0];
        let e = Expr::parse("bpm:120-130").unwrap();
        assert_eq!(e.filter(&items, |b| Facts { bpm: Some(*b), tags: &tags, ..Facts::default() }), vec![1, 2]);
    }

    #[test]
    fn views_pin_five_and_keep() {
        let mut v = Views::default();
        v.put("Disco", "genre:disco");
        v.put("Late", "energy>=8");
        assert!(v.pin("Disco", true) && v.pin("Late", true));
        assert!(!v.pin("Has stems", true), "a sixth pin is refused");
        assert_eq!(v.pinned().count(), PINS);
        assert!(v.pin("Warm up", false));
        assert!(v.pin("Has stems", true));
        assert_eq!(v.pinned().last().unwrap().name, "Has stems");
        v.put("Late", "energy>=9");
        v.remove("Disco");
        let back = Views::read(&v.write());
        assert_eq!(back, v);
        assert_eq!(back.get("Late").unwrap().query, "energy>=9");
        let many: String = (0..8).map(|i| format!("1\tv{i}\tbpm:12{i}\n")).collect();
        assert_eq!(Views::read(&many).pinned().count(), PINS);
        for view in &Views::default().list {
            assert!(Expr::parse(&view.query).is_ok(), "{}", view.query);
        }
    }
}
