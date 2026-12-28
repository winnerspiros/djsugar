//! Words of any script in a to z and the apostrophe, as a CTC aligner trained on romanized speech reads them:
//! Greek as modern Greek says it; Cyrillic, Georgian, Armenian, Hebrew, Arabic, Hangul and kana letter
//! by letter, kanji by one reading each, hanzi by pinyin; Latin without accents. Indian scripts and Thai are left out.

/// How a song's Han characters are read: as Japanese kanji, or as Chinese in Mandarin pinyin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Han {
    Japanese,
    Chinese,
}

impl Han {
    /// The reading for a song whose words are `text`: Chinese where most letters are Han and none kana (Cantonese
    /// too: on 11 Cantopop songs pinyin placed lines as well as jyutping), else Japanese.
    pub fn of(text: &str) -> Self {
        use crate::route::{Script, main_script, script};
        let kana = text.chars().any(|c| script(c) == Some(Script::Kana));
        if main_script(text) == Some(Script::Han) && !kana { Han::Chinese } else { Han::Japanese }
    }
}

/// `word` in lower-case Latin letters, as said, its Han characters read as Japanese kanji.
pub fn spell(word: &str) -> String {
    spell_as(word, Han::Japanese)
}

/// `word` in lower-case Latin letters, as said, its Han characters read as `han` says.
pub fn spell_as(word: &str, han: Han) -> String {
    let said: String;
    let word = if word.chars().any(greek) {
        said = romanize(word);
        &said
    } else {
        word
    };
    let mut out = String::with_capacity(word.len());
    if han == Han::Chinese {
        for c in word.chars() {
            match pinyin(c) {
                Some(p) => out.push_str(p),
                None => letter(c, &mut out),
            }
        }
        return out;
    }
    if word.chars().any(|c| kanji(c) || hiragana(c).is_some()) {
        japanese(word, &mut out);
        return out;
    }
    for c in word.chars() {
        letter(c, &mut out);
    }
    out
}

/// A word in Greek letters as Latin ones, the way modern Greek says it: digraphs as their one sound, accents off.
/// Other words come back as they are.
fn romanize(word: &str) -> String {
    let plain: Vec<char> = word.chars().map(unaccented).collect();
    if !plain.iter().any(|&c| greek(c)) {
        return word.to_owned();
    }
    let raw: Vec<char> = word.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
    let at = |i: usize| plain.get(i).copied().unwrap_or(' ');
    // Two vowels said apart, not as one sound: a diaeresis on the second (Ταϊλάνδη), or the accent on the first
    // and none on the second (τσάι, ρολόι).
    let apart = |i: usize| {
        let second = raw.get(i + 1).copied().unwrap_or(' ');
        matches!(at(i + 1), 'ι' | 'υ')
            && (DIAERESIS.contains(&second) || (raw[i] != plain[i] && second == plain[i + 1]))
    };
    let mut out = String::with_capacity(word.len() * 2);
    let mut i = 0;
    while i < plain.len() {
        let (c, next, first) = (plain[i], at(i + 1), i == 0);
        let pair = match (c, next) {
            ('α' | 'ε' | 'ο' | 'υ', 'ι' | 'υ') if apart(i) => None,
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

/// Greek vowels with a diaeresis, monotonic and polytonic.
const DIAERESIS: [char; 10] = [
    '\u{3ca}', '\u{390}', '\u{3cb}', '\u{3b0}', '\u{1fd2}', '\u{1fd3}', '\u{1fd7}', '\u{1fe2}', '\u{1fe3}', '\u{1fe7}',
];

/// Whether `c` is a Greek letter.
fn greek(c: char) -> bool {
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
        c => greek_base(c),
    }
}

/// Hiragana ぁ (U+3041) to ゖ (U+3096) by Hepburn. The small ya, yu, yo and vowels join the kana before them and the
/// small tsu doubles the next consonant ([`kana`]).
const KANA: [&str; 86] = [
    "a", "a", "i", "i", "u", "u", "e", "e", "o", "o", "ka", "ga", "ki", "gi", "ku", "gu", "ke", "ge", "ko", "go", "sa",
    "za", "shi", "ji", "su", "zu", "se", "ze", "so", "zo", "ta", "da", "chi", "ji", "", "tsu", "zu", "te", "de", "to",
    "do", "na", "ni", "nu", "ne", "no", "ha", "ba", "pa", "hi", "bi", "pi", "fu", "bu", "pu", "he", "be", "pe", "ho",
    "bo", "po", "ma", "mi", "mu", "me", "mo", "ya", "ya", "yu", "yu", "yo", "yo", "ra", "ri", "ru", "re", "ro", "wa",
    "wa", "i", "e", "o", "n", "vu", "ka", "ke",
];

/// Kanji of the jōyō and jinmeiyō lists, a line each: the kanji, its first on reading and its first kun reading
/// ("-" for none), from Unicode's Unihan database (kJapaneseOn, kJapaneseKun; Unicode License v3).
const KANJI: &str = include_str!("kanji.txt");

/// A kanji's (on, kun) readings, empty where it has none; None for one not listed.
fn readings(c: char) -> Option<(&'static str, &'static str)> {
    static TABLE: std::sync::OnceLock<std::collections::HashMap<char, (&'static str, &'static str)>> =
        std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let none = |r: &'static str| if r == "-" { "" } else { r };
        KANJI
            .lines()
            .filter_map(|l| {
                let mut parts = l.split(' ');
                let k = parts.next()?.chars().next()?;
                Some((k, (none(parts.next()?), none(parts.next()?))))
            })
            .collect()
    });
    table.get(&c).copied()
}

/// Unihan's first Mandarin reading of each hanzi without its tone (Unicode License v3), the same table the catalogue
/// search spells names by: `hanzi.bin` holds each character's index into `SYLLABLES`, from 1.
#[allow(dead_code)]
#[path = "../../net/src/han.rs"]
mod han;
static HANZI: &[u8] = include_bytes!("../../net/src/hanzi.bin");

/// A hanzi's Mandarin syllable without its tone; None for one without a reading or not a hanzi.
fn pinyin(c: char) -> Option<&'static str> {
    let n = match u32::from(c) {
        n @ 0x3400..=0x4DBF => n - 0x3400,
        n @ 0x4E00..=0x9FFF => n - 0x4E00 + 0x19C0,
        _ => return None,
    } as usize;
    let i = u16::from_le_bytes([*HANZI.get(2 * n)?, *HANZI.get(2 * n + 1)?]) as usize;
    han::SYLLABLES.get(i.checked_sub(1)?).copied()
}

/// Whether `c` is a kanji (or 々, which repeats the one before).
fn kanji(c: char) -> bool {
    matches!(u32::from(c), 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF) || c == '々'
}

/// `c` as hiragana, katakana given as the same sound's hiragana; None for anything else.
fn hiragana(c: char) -> Option<char> {
    match u32::from(c) {
        0x3041..=0x3096 => Some(c),
        0x30A1..=0x30F6 => char::from_u32(u32::from(c) - 0x60),
        _ => None,
    }
}

/// Kana `s` by Hepburn onto `out`: the long mark ー repeats the vowel before, other letters go as [`letter`] says.
fn kana(s: &[char], out: &mut String) {
    let mut double = false;
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        i += 1;
        if c == 'ー' {
            if let Some(v) = out.chars().rev().find(|v| "aeiou".contains(*v)) {
                out.push(v);
            }
            continue;
        }
        let Some(h) = hiragana(c) else {
            letter(c, out);
            continue;
        };
        if h == 'っ' {
            double = true;
            continue;
        }
        let mut r = KANA[(u32::from(h) - 0x3041) as usize].to_string();
        match s.get(i).copied().and_then(hiragana) {
            // kya, sha, cho: a small ya, yu or yo after an i-kana.
            Some(n @ ('ゃ' | 'ゅ' | 'ょ')) if r.len() >= 2 && r.ends_with('i') => {
                r.pop();
                if !matches!(r.as_str(), "sh" | "ch" | "j") {
                    r.push('y');
                }
                r.push(KANA[(u32::from(n) - 0x3041) as usize].chars().last().unwrap_or('a'));
                i += 1;
            }
            // fa, ti, she, wi: a small vowel after a kana it changes.
            Some(n @ ('ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ'))
                if matches!(r.as_str(), "fu" | "vu" | "te" | "de" | "u" | "tsu" | "shi" | "ji" | "chi") =>
            {
                if r == "u" {
                    r = "w".into();
                } else {
                    r.pop();
                }
                r.push_str(KANA[(u32::from(n) - 0x3041) as usize]);
                i += 1;
            }
            _ => {}
        }
        if double && r.chars().next().is_some_and(|f| !"aeioun".contains(f)) {
            let first = if r.starts_with("ch") { 't' } else { r.chars().next().unwrap_or('t') };
            r.insert(0, first);
        }
        double = false;
        out.push_str(&r);
    }
}

/// A kun reading `reading` before its okurigana, `after` spelled: without the end the okurigana repeats (taka-i), else
/// without a verb's last mora (aru-kou).
fn stem<'a>(reading: &'a str, after: &str) -> &'a str {
    for n in (1..reading.len().min(after.len() + 1)).rev() {
        if reading.is_char_boundary(reading.len() - n) && after.starts_with(&reading[reading.len() - n..]) {
            return &reading[..reading.len() - n];
        }
    }
    for m in ["tsu", "ku", "gu", "su", "nu", "bu", "mu", "ru", "u"] {
        if reading.len() > m.len() && reading.ends_with(m) {
            return &reading[..reading.len() - m.len()];
        }
    }
    reading
}

/// A Japanese word onto `out`: kana by Hepburn; each kanji by one reading, its kun reading when it stands alone
/// (before its okurigana: [`stem`]), else its on reading as in a compound. A word ending in the particle は or へ
/// says it wa or e. Kanji not listed are left out.
fn japanese(word: &str, out: &mut String) {
    let chars: Vec<char> = word.chars().collect();
    let from = out.len();
    let mut i = 0;
    let mut prev = None;
    while i < chars.len() {
        let mut j = i;
        if kanji(chars[i]) {
            while j < chars.len() && kanji(chars[j]) {
                j += 1;
            }
            let mut oku_end = j;
            while oku_end < chars.len() && matches!(u32::from(chars[oku_end]), 0x3041..=0x309F) {
                oku_end += 1;
            }
            let mut after = String::new();
            kana(&chars[j..oku_end], &mut after);
            let alone = j - i == 1;
            for &k in &chars[i..j] {
                let k = if k == '々' { prev.unwrap_or(k) } else { k };
                let (on, kun) = readings(k).unwrap_or(("", ""));
                let r = if alone && !kun.is_empty() {
                    if after.is_empty() { kun } else { stem(kun, &after) }
                } else if on.is_empty() {
                    kun
                } else {
                    on
                };
                out.push_str(r);
                prev = Some(k);
            }
        } else {
            while j < chars.len() && !kanji(chars[j]) {
                j += 1;
            }
            kana(&chars[i..j], out);
        }
        i = j;
    }
    let letters: Vec<char> = chars.iter().copied().filter(|c| c.is_alphanumeric()).collect();
    if letters.len() > 1 && out.len() >= from + 2 {
        match letters.last() {
            Some('は') if out.ends_with("ha") => out.replace_range(out.len() - 2.., "wa"),
            Some('へ') if out.ends_with("he") => out.replace_range(out.len() - 2.., "e"),
            _ => {}
        }
    }
}

/// Latin letters U+00C0 to U+017F without their marks; '.' for those spelled otherwise.
const LATIN: &[u8; 192] =
    b"aaaaaa.ceeeeiiii.nooooo..uuuuy..aaaaaa.ceeeeiiii.nooooo..uuuuy.yaaaaaaccccccccdd..eeeeeeeeeegggg\
gggghh..iiiiiiiii...jjkk.llllll....nnnnnn...oooooo..rrrrrrsssssssstttt..uuuuuuuuuuuuwwyyyzzzzzz.";

/// Russian letters а to я.
const CYRILLIC: [&str; 32] = [
    "a", "b", "v", "g", "d", "e", "zh", "z", "i", "y", "k", "l", "m", "n", "o", "p", "r", "s", "t", "u", "f", "kh",
    "ts", "ch", "sh", "shch", "", "y", "", "e", "yu", "ya",
];

/// Georgian letters ა (U+10D0) to ჶ (U+10F6); Mtavruli capitals (U+1C90 on) are the same letters. Ejectives
/// without their mark: an aligner hears k and k' alike.
const GEORGIAN: [&str; 39] = [
    "a", "b", "g", "d", "e", "v", "z", "t", "i", "k", "l", "m", "n", "o", "p", "zh", "r", "s", "t", "u", "p", "k",
    "gh", "q", "sh", "ch", "ts", "dz", "ts", "ch", "kh", "j", "h", "e", "y", "w", "q", "o", "f",
];

/// Armenian letters ա (U+0561) to ֆ (U+0586); capitals are 0x30 below.
const ARMENIAN: [&str; 38] = [
    "a", "b", "g", "d", "e", "z", "e", "y", "t", "zh", "i", "l", "kh", "ts", "k", "h", "dz", "gh", "ch", "m", "y", "n",
    "sh", "o", "ch", "p", "j", "r", "s", "v", "t", "r", "ts", "w", "p", "k", "o", "f",
];

/// Hebrew letters א (U+05D0) to ת (U+05EA).
const HEBREW: [&str; 27] = [
    "", "b", "g", "d", "h", "v", "z", "kh", "t", "y", "kh", "k", "l", "m", "m", "n", "n", "s", "", "f", "p", "ts",
    "ts", "k", "r", "sh", "t",
];

/// Arabic letters ء (U+0621) to ي (U+064A).
const ARABIC: [&str; 42] = [
    "", "a", "a", "w", "i", "y", "a", "b", "h", "t", "th", "j", "h", "kh", "d", "dh", "r", "z", "s", "sh", "s", "d",
    "t", "z", "", "gh", "", "", "", "", "", "", "f", "q", "k", "l", "m", "n", "h", "w", "a", "y",
];

/// Hangul syllables' parts: first consonant, vowel, last consonant.
const LEAD: [&str; 19] =
    ["g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p", "h"];
const VOWEL: [&str; 21] = [
    "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we", "wi", "yu", "eu",
    "ui", "i",
];
const TAIL: [&str; 28] = [
    "", "k", "k", "k", "n", "n", "n", "t", "l", "l", "l", "l", "l", "l", "l", "l", "m", "p", "p", "t", "t", "ng", "t",
    "t", "k", "t", "p", "t",
];

/// Pushes `c` as Latin letters, nothing when it has none.
fn letter(c: char, out: &mut String) {
    let lower = c.to_lowercase().next().unwrap_or(c);
    let code = u32::from(c);
    let low = u32::from(lower);
    let s: &str = match code {
        _ if lower.is_ascii_lowercase() || lower == '\'' => {
            out.push(lower);
            return;
        }
        0x2019 | 0x2BC => "'",
        0xC0..=0x17F => match LATIN[(low.max(0xC0) - 0xC0) as usize] {
            b'.' => match lower {
                'æ' => "ae",
                'œ' => "oe",
                'ß' => "ss",
                'þ' => "th",
                'ð' | 'đ' => "d",
                'ø' => "o",
                'ħ' => "h",
                'ı' => "i",
                'ĳ' => "ij",
                'ł' | 'ŀ' => "l",
                'ŋ' => "ng",
                'ŧ' => "t",
                'ſ' => "s",
                _ => "",
            },
            b => {
                out.push(b as char);
                return;
            }
        },
        0x218..=0x21B => ["s", "t"][((code - 0x218) / 2) as usize],
        0x1EA0..=0x1EF9 => match lower {
            'ạ'..='ặ' => "a",
            'ẹ'..='ệ' => "e",
            'ỉ' | 'ị' => "i",
            'ọ'..='ợ' => "o",
            'ụ'..='ự' => "u",
            'ỳ'..='ỹ' => "y",
            _ => "",
        },
        0x1A0 | 0x1A1 => "o",
        0x1AF | 0x1B0 => "u",
        0x400..=0x52F => match lower {
            'а'..='я' => CYRILLIC[(low - 0x430) as usize],
            'ё' => "yo",
            'є' => "ye",
            'і' => "i",
            'ї' => "yi",
            'ђ' => "dj",
            'ј' => "j",
            'љ' => "lj",
            'њ' => "nj",
            'ћ' => "c",
            'џ' => "dz",
            'ў' => "u",
            'ѓ' => "gj",
            'ќ' => "kj",
            'ѕ' => "dz",
            'ґ' => "g",
            _ => "",
        },
        0x10D0..=0x10F6 => GEORGIAN[(code - 0x10D0) as usize],
        0x1C90..=0x1CB6 => GEORGIAN[(code - 0x1C90) as usize],
        0x561..=0x586 => ARMENIAN[(code - 0x561) as usize],
        0x531..=0x556 => ARMENIAN[(code - 0x531) as usize],
        0x587 => "ev",
        0x5D0..=0x5EA => HEBREW[(code - 0x5D0) as usize],
        0x621..=0x64A => ARABIC[(code - 0x621) as usize],
        0x67E => "p",
        0x686 => "ch",
        0x698 => "zh",
        0x6A9 => "k",
        0x6AF => "g",
        0x6CC => "y",
        0xAC00..=0xD7A3 => {
            let n = (code - 0xAC00) as usize;
            out.push_str(LEAD[n / 588]);
            out.push_str(VOWEL[n % 588 / 28]);
            out.push_str(TAIL[n % 28]);
            return;
        }
        _ => "",
    };
    out.push_str(s);
}

/// A Greek letter in lower case without accents, breathings, diaeresis or iota subscript, and its variant forms
/// (ϐ, ϑ, ϕ, ϖ, ϱ, ϲ, ϵ) as the plain letter; anything else as it is.
pub fn greek_base(c: char) -> char {
    const GROUPS: [char; 7] = ['α', 'ε', 'η', 'ι', 'ο', 'υ', 'ω'];
    let code = u32::from(c);
    match code {
        // Seven letters with breathings, eight forms each in lower then in upper case.
        0x1F00..=0x1F6F => GROUPS[((code - 0x1F00) / 16) as usize],
        0x1F70..=0x1F7D => GROUPS[((code - 0x1F70) / 2) as usize],
        0x1F80..=0x1F8F | 0x1FB0..=0x1FBC => 'α',
        0x1F90..=0x1F9F | 0x1FC2..=0x1FC4 | 0x1FC6..=0x1FC7 | 0x1FCA..=0x1FCC => 'η',
        0x1FC8 | 0x1FC9 => 'ε',
        0x1FA0..=0x1FAF | 0x1FF2..=0x1FF4 | 0x1FF6..=0x1FF7 | 0x1FFA..=0x1FFC => 'ω',
        0x1FF8 | 0x1FF9 => 'ο',
        0x1FD0..=0x1FDB | 0x1FBE => 'ι',
        0x1FE0..=0x1FE3 | 0x1FE6..=0x1FEB => 'υ',
        0x1FE4 | 0x1FE5 | 0x1FEC | 0x3F1 => 'ρ',
        0x386 | 0x3AC => 'α',
        0x388 | 0x3AD | 0x3F5 => 'ε',
        0x389 | 0x3AE => 'η',
        0x38A | 0x3AA | 0x3AF | 0x3CA | 0x390 => 'ι',
        0x38C | 0x3CC => 'ο',
        0x38E | 0x3AB | 0x3CB | 0x3CD | 0x3B0 => 'υ',
        0x38F | 0x3CE => 'ω',
        0x3D0 => 'β',
        0x3D1 | 0x3F4 => 'θ',
        0x3D2..=0x3D4 => 'υ',
        0x3D5 => 'φ',
        0x3D6 => 'π',
        0x3F2 | 0x3F9 => 'σ',
        0x3F0 => 'κ',
        _ => c.to_lowercase().next().unwrap_or(c),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn han_is_read_as_chinese_unless_kana_or_another_script_leads() {
        assert_eq!(Han::of("月亮代表我的心"), Han::Chinese);
        assert_eq!(Han::of("我唔想佢走"), Han::Chinese);
        assert_eq!(Han::of("上を向いて歩こう"), Han::Japanese);
        assert_eq!(Han::of("キラキラ星"), Han::Japanese);
        assert_eq!(Han::of("사랑 愛"), Han::Japanese);
    }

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
    fn greek_vowels_said_apart_stay_apart() {
        assert_eq!(spell("Ταϊλάνδη"), "tailandi");
        assert_eq!(spell("τσάι"), "tsai");
        assert_eq!(spell("ρολόι"), "roloi");
        assert_eq!(spell("κοροϊδεύω"), "koroidevo");
        assert_eq!(spell("ΠΑΪΔΑΚΙΑ"), "paidakia");
        assert_eq!(spell("παιδί"), "pedi");
        assert_eq!(spell("ούτε"), "ute");
    }

    #[test]
    fn reads_polytonic_greek_as_modern() {
        assert_eq!(romanize("ὥρα"), "ora");
        assert_eq!(romanize("ᾄδω"), "ado");
    }

    fn letters(ranges: &[std::ops::RangeInclusive<u32>]) -> Vec<char> {
        ranges.iter().cloned().flatten().filter_map(char::from_u32).filter(|c| c.is_alphabetic()).collect()
    }

    fn plain(s: &str) -> bool {
        !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase())
    }

    #[test]
    fn spells_every_greek_letter() {
        // The basic block's letters (with tonos and diaeresis) and the whole of polytonic Greek Extended.
        for c in letters(&[0x386..=0x3CE, 0x3D0..=0x3D6, 0x3F0..=0x3F2, 0x1F00..=0x1FFC]) {
            let s = spell(&c.to_string());
            assert!(plain(&s), "{c} (U+{:04X}) spelled {s:?}", u32::from(c));
        }
    }

    #[test]
    fn spells_every_georgian_letter() {
        for c in letters(&[0x10D0..=0x10F6, 0x1C90..=0x1CB6]) {
            let s = spell(&c.to_string());
            assert!(plain(&s), "{c} (U+{:04X}) spelled {s:?}", u32::from(c));
        }
    }

    #[test]
    fn spells_greek_words_as_said() {
        assert_eq!(spell("Παγκόσμια"), "pangosmia");
        assert_eq!(spell("ΑΥΓΗ"), "avyi");
        // Polytonic spellings read as the modern ones.
        assert_eq!(spell("ἀγάπη"), "aghapi");
        assert_eq!(spell("ᾠδή"), "odi");
        assert_eq!(spell("Ῥόδος"), "rodos");
    }

    #[test]
    fn spells_georgian_words_in_either_case() {
        assert_eq!(spell("საქართველო"), "sakartvelo");
        assert_eq!(spell("ᲡᲐᲥᲐᲠᲗᲕᲔᲚᲝ"), "sakartvelo");
        assert_eq!(spell("გაუმარჯოს"), "gaumarjos");
        assert_eq!(spell("წყალი"), "tsqali");
    }

    #[test]
    fn spells_other_scripts_and_drops_marks() {
        assert_eq!(spell("Земфира"), "zemfira");
        assert_eq!(spell("Їжак"), "yizhak");
        assert_eq!(spell("Հայաստան"), "hayastan");
        assert_eq!(spell("שלום"), "shlvm");
        assert_eq!(spell("حبيبي"), "hbyby");
        assert_eq!(spell("사랑"), "sarang");
        assert_eq!(spell("Ćevapčići!"), "cevapcici");
        assert_eq!(spell("Straße"), "strasse");
        assert_eq!(spell("Tiếng Việt"), "tiengviet");
        assert_eq!(spell("don’t"), "don't");
        assert_eq!(spell("สวัสดี"), "");
    }

    #[test]
    fn spells_japanese_as_sung() {
        assert_eq!(spell("上を向いて歩こう"), "ueomuitearukou");
        assert_eq!(spell("涙がこぼれないように"), "namidagakoborenaiyouni");
        assert_eq!(spell("キラキラ星"), "kirakirahoshi");
        assert_eq!(spell("ちょっと待って"), "chottomatte");
        assert_eq!(spell("高い"), "takai");
        assert_eq!(spell("ラーメン"), "raamen");
        assert_eq!(spell("君は"), "kimiwa");
        assert_eq!(spell("一つ"), "hitotsu");
        assert_eq!(spell("人々"), "jinjin");
        assert_eq!(spell("ティッシュ"), "tisshu");
    }

    #[test]
    fn spells_chinese_in_pinyin() {
        assert_eq!(spell_as("月亮代表我的心", Han::Chinese), "yueliangdaibiaowodexin");
        assert_eq!(spell_as("我爱你,", Han::Chinese), "woaini");
        assert_eq!(spell_as("佢哋喺度", Han::Chinese), "qudiexidu");
        assert_eq!(spell_as("OK吗", Han::Chinese), "okma");
        // Every hanzi of the main block has a reading but ten old two-syllable unit signs (兙, 兡, 瓧...).
        let unread: Vec<char> =
            ('\u{4E00}'..='\u{9FA5}').filter(|c| !plain(&spell_as(&c.to_string(), Han::Chinese))).collect();
        assert_eq!(unread.len(), 10, "{unread:?}");
    }

    #[test]
    fn a_songs_han_reading_follows_its_language() {
        assert_eq!(Han::of("月亮代表我的心"), Han::Chinese);
        assert_eq!(Han::of("我唔想佢走"), Han::Chinese);
        assert_eq!(Han::of("上を向いて歩こう"), Han::Japanese);
        assert_eq!(Han::of("Hello"), Han::Japanese);
        // A Japanese song keeps its kanji readings.
        assert_eq!(spell_as("高い", Han::of("高い空")), "takai");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn spells_every_kana_and_listed_kanji() {
        for c in
            letters(&[0x3042..=0x3093, 0x30A2..=0x30F3]).into_iter().filter(|c| !"っッゃゅょャュョゎヮ".contains(*c))
        {
            let s = spell(&c.to_string());
            assert!(plain(&s), "{c} (U+{:04X}) spelled {s:?}", u32::from(c));
        }
        for line in KANJI.lines() {
            let k = line.chars().next().unwrap();
            assert!(plain(&spell(&k.to_string())), "{line}");
        }
    }
}
