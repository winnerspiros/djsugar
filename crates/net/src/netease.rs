//! NetEase Cloud Music: synced lyrics without a key, for what LRCLIB lacks. A search by artist and title, the hit nearest the
//! track's length, then that song's LRC with the credit lines NetEase puts ahead of the words left out.

use std::time::Duration;

use serde_json::Value;

use crate::http::{agent, read};
use crate::{Error, Result};

const API: &str = "https://music.163.com/api";
const TIMEOUT: Duration = Duration::from_secs(12);
/// Seconds a hit's length may differ from the track's and still count.
const SLACK: f64 = 4.0;
/// What a credit line starts with: lyricist, composer, arranger, producer.
const CREDITS: [&str; 4] = ["\u{4f5c}\u{8bcd}", "\u{4f5c}\u{66f2}", "\u{7f16}\u{66f2}", "\u{5236}\u{4f5c}\u{4eba}"];

/// Synced lyrics for a track as LRC text; None when NetEase has none timed for it.
pub fn find(artist: &str, title: &str, seconds: f64) -> Result<Option<String>> {
    if title.trim().is_empty() {
        return Ok(None);
    }
    let q = crate::soundcloud::encode(format!("{} {}", artist.trim(), title.trim()).trim());
    let hits = get(&format!("{API}/search/get?s={q}&type=1&limit=10"))?;
    let Some(id) = pick(&hits, title, seconds) else { return Ok(None) };
    let v = get(&format!("{API}/song/lyric/v1?id={id}&lv=-1&yv=1"))?;
    // Timed word by word where somebody has done that, else line by line.
    let worded = v["yrc"]["lyric"].as_str().and_then(|t| crate::worded::lrc(t, crate::worded::Kind::Yrc));
    Ok(worded.or_else(|| v["lrc"]["lyric"].as_str().map(clean).filter(|t| !t.is_empty())))
}

fn get(url: &str) -> Result<Value> {
    get_from(url, "https://music.163.com")
}

/// A service's JSON answer, asked for as its own site would.
pub(crate) fn get_from(url: &str, site: &str) -> Result<Value> {
    let call = agent()
        .get(url)
        .header("User-Agent", "Mozilla/5.0")
        .header("Referer", site)
        .config()
        .timeout_connect(Some(crate::REACH_LYRICS))
        .timeout_global(Some(TIMEOUT))
        .build()
        .call();
    match read(call)? {
        (200..=299, body) => serde_json::from_str(&body).map_err(|_| Error::Parse("not JSON")),
        (s, _) => Err(Error::Status(s)),
    }
}

/// The first hit named as the track whose length is the track's (any length when that is unknown).
fn pick(v: &Value, title: &str, seconds: f64) -> Option<u64> {
    let near =
        |h: &&Value| seconds <= 0.0 || h["duration"].as_f64().is_some_and(|ms| (ms / 1000.0 - seconds).abs() <= SLACK);
    let named = |h: &&Value| h["name"].as_str().is_some_and(|n| named(n, title));
    v["result"]["songs"].as_array()?.iter().filter(named).find(near)?["id"].as_u64()
}

/// Whether a search hit called `found` is the song called `title`: one's words hold the other's, once case,
/// accents, brackets, punctuation and writing are left out ("Βενζίνη" is "Venzini"), a letter or two apart.
/// Searches answer with whatever song is near, so length alone takes another song where the right one is missing.
pub(crate) fn named(found: &str, title: &str) -> bool {
    let (f, t) = (words(found), words(title));
    if f.is_empty() || t.is_empty() {
        return false;
    }
    if crate::latin::non_latin(found) != crate::latin::non_latin(title) && crate::latin::same_name(found, title) {
        return true;
    }
    let holds = |a: &[String], b: &[String]| b.iter().all(|w| a.iter().any(|v| near(v, w)));
    // A found name inside the title must still be most of it ("Love" is not "Love Me Again").
    holds(&f, &t) || (holds(&t, &f) && f.len() >= t.len().min(2))
}

/// A name's words in plain Latin letters as they sound, before any bracket.
fn words(s: &str) -> Vec<String> {
    let head = crate::latin::other_scripts(s.split(['(', '[']).next().unwrap_or(s)).to_lowercase();
    // Greek pairs that make one sound.
    let head =
        [("ού", "ou"), ("ου", "ou"), ("αύ", "av"), ("αυ", "av"), ("εύ", "ef"), ("ευ", "ef"), ("μπ", "b"), ("ντ", "d")]
            .iter()
            .fold(head, |h, (from, to)| h.replace(from, to));
    let mut out = String::new();
    for c in head.chars() {
        match c {
            c if c.is_ascii_alphanumeric() => out.push(c),
            c if c.is_alphanumeric() => out.push_str(sound(c)),
            _ => out.push(' '),
        }
    }
    // Spellings that sound alike: b and v, y and i, w and o, h (Greeklish η) and i, x and ks.
    let out = out.replace("ks", "x").replace("ch", "x").replace("th", "8");
    let alike = |c: char| match c {
        'b' => 'v',
        'y' | 'h' => 'i',
        'w' => 'o',
        c => c,
    };
    out.split_whitespace().map(|w| w.chars().map(alike).collect()).filter(|w: &String| !w.is_empty()).collect()
}

/// A Greek or accented Latin letter as Latin.
fn sound(c: char) -> &'static str {
    const GREEK: [(&str, &str); 24] = [
        ("αά", "a"),
        ("β", "v"),
        ("γ", "g"),
        ("δ", "d"),
        ("εέ", "e"),
        ("ζ", "z"),
        ("ηή", "i"),
        ("θ", "th"),
        ("ιίϊΐ", "i"),
        ("κ", "k"),
        ("λ", "l"),
        ("μ", "m"),
        ("ν", "n"),
        ("ξ", "x"),
        ("οό", "o"),
        ("π", "p"),
        ("ρ", "r"),
        ("σς", "s"),
        ("τ", "t"),
        ("υύϋΰ", "i"),
        ("φ", "f"),
        ("χ", "x"),
        ("ψ", "ps"),
        ("ωώ", "o"),
    ];
    const LATIN: [(&str, &str); 7] =
        [("àáâãäå", "a"), ("èéêë", "e"), ("ìíîï", "i"), ("òóôõö", "o"), ("ùúûü", "u"), ("ýÿ", "y"), ("ñ", "n")];
    GREEK.iter().chain(LATIN.iter()).find(|(from, _)| from.contains(c)).map_or("", |(_, to)| to)
}

/// Words a letter apart (two in longer words), as transliterations differ.
fn near(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let allowed = if a.len().min(b.len()) >= 6 { 2 } else { usize::from(a.len().min(b.len()) >= 4) };
    if a.len().abs_diff(b.len()) > allowed {
        return false;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (prev + usize::from(ca != cb)).min(row[j] + 1).min(row[j + 1] + 1);
            prev = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()] <= allowed
}

/// Whether a line's words are a credit, not sung.
pub(crate) fn credit(words: &str) -> bool {
    CREDITS.iter().any(|c| words.trim_start().starts_with(c))
}

/// The timed lines with words in them, credits left out.
pub(crate) fn clean(lrc: &str) -> String {
    let keep = |l: &&str| {
        let words = l.rsplit(']').next().unwrap_or("").trim();
        l.starts_with('[') && l.as_bytes().get(1).is_some_and(u8::is_ascii_digit) && !words.is_empty() && !credit(words)
    };
    lrc.lines().map(str::trim).filter(keep).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_by_length_and_drops_credits() {
        let v = serde_json::json!({"result": {"songs": [{"id": 1, "name": "X", "duration": 480_040}, {"id": 2, "name": "X (Live)", "duration": 320_357}, {"id": 3, "name": "Y", "duration": 100_000}]}});
        assert_eq!(pick(&v, "x", 320.0), Some(2));
        assert_eq!(pick(&v, "x", 0.0), Some(1));
        assert_eq!(pick(&v, "x", 100.0), None);
        assert!(named("Βενζίνη στα Σεντόνια", "Κατερίνα Λιολιού - Βενζινη στα σεντονια - Official Audio Release"));
        assert!(!named("Σ' αγαπώ", "Βενζίνη στα σεντόνια"));
        assert!(!named("Love", "Love Me Again"));
        assert!(named("Venzini Sta Sentonia", "Βενζίνη στα σεντόνια"));
        // A kanji-only title found under its Japanese reading, and a Chinese one under its pinyin.
        assert!(named("Utada", "宇多田") && named("宇多田", "Utada") && named("Guang Nian Zhi Wai", "光年之外"));
        assert!(named("Pagkosmia Mera Psefti", "Παγκόσμια μέρα ψεύτη"));
        assert!(!named("Pagkosmia Mera Psefti", "Βενζίνη στα σεντόνια"));
        assert!(!named("Logariasmos", "Βενζίνη στα σεντόνια"));
        assert!(named("One More Time (Radio Edit)", "One More Time"));
        let lrc = "[00:00.00] \u{4f5c}\u{8bcd} : Someone\n[00:04.13]\n[00:31.13]One more time\nloose";
        assert_eq!(clean(lrc), "[00:31.13]One more time");
    }

    #[test]
    #[ignore = "network"]
    fn live_lookup() {
        let l = find("Daft Punk", "One More Time", 320.0).unwrap().unwrap();
        assert!(l.contains(">One <") && l.contains(">more <"), "{l}");
    }
}
