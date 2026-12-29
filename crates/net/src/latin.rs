//! Names in other scripts written in Latin letters as the catalogues spell them ("Κατερίνα Λιόλιου" is
//! "Katerina Lioliou", "Земфира" is "Zemfira"): one catalogue knows a song only so, another only natively.

/// `s` with its Greek, Cyrillic, Georgian, Armenian, Hebrew, Arabic, Thai, Hangul, kana and Chinese characters
/// spelled in Latin and accents dropped: hanzi as toneless pinyin, a word each, and among kana as kanji read in names.
pub fn latin(s: &str) -> String {
    spell(s, true, None)
}

/// The ways `s` may be spelled in Latin: [`latin`], and for hanzi without kana also as a Japanese name reads them,
/// since nothing tells a kanji-only Japanese name from a Chinese one.
pub fn readings(s: &str) -> Vec<String> {
    let mut out = vec![latin(s)];
    if s.chars().any(is_han) && !s.chars().any(|c| kana(c).is_some()) {
        let japanese = spell(s, true, Some(true));
        if japanese != out[0] {
            out.push(japanese);
        }
    }
    out
}

/// Whether two names are one in Latin letters: in any of their [`readings`], one's bare letters equal or hold
/// the other's as whole words, so a catalogue's romanized name meets the native one, and "Iavnana" is not
/// "Nana".
pub fn same_name(a: &str, b: &str) -> bool {
    let worded = |s: &str| readings(s).iter().map(|r| words(r, &bare)).filter(|w| !w.is_empty()).collect::<Vec<_>>();
    let (a, b) = (worded(a), worded(b));
    a.iter().any(|x| b.iter().any(|y| holds(x, y) || holds(y, x)))
}

/// `s` cut into its words, each made bare by `fold`; those left with no letters dropped.
fn words(s: &str, fold: &dyn Fn(&str) -> String) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).map(fold).filter(|w| !w.is_empty()).collect()
}

/// Whether the words `x` hold all the letters of `y`, beginning and ending where words of `x` do: "Zhou Jie
/// Lun" holds "Zhoujielun" and "Nana (Live)" holds "Nana", but "Iavnana" does not hold "Nana".
fn holds(x: &[String], y: &[String]) -> bool {
    let (whole, part) = (x.concat(), y.concat());
    if part.is_empty() {
        return false;
    }
    let mut bounds = vec![0];
    bounds.extend(x.iter().scan(0, |at, w| {
        *at += w.len();
        Some(*at)
    }));
    whole.match_indices(part.as_str()).any(|(at, _)| bounds.contains(&at) && bounds.contains(&(at + part.len())))
}

/// As [`same_name`], and also as Georgian is written in Latin either way (q or k for one letter, kh or x, gh
/// or g, w or ts), give or take a letter in eight as it is typed by hand.
pub fn same_spelled(a: &str, b: &str) -> bool {
    let folded = |s: &str| bare(s).replace("kh", "k").replace(['x', 'q'], "k").replace("gh", "g").replace('w', "ts");
    let (x, y) = (words(&latin(a), &folded), words(&latin(b), &folded));
    let held = |x: &[String], y: &[String]| y.concat().chars().count() >= 4 && holds(x, y);
    let (whole_x, whole_y) = (x.concat(), y.concat());
    same_name(a, b)
        || (!whole_x.is_empty() && !whole_y.is_empty() && (held(&x, &y) || held(&y, &x) || near(&whole_x, &whole_y)))
}

/// Whether `a` becomes `b` by at most a letter in eight changed, added or dropped.
fn near(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut last = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let was = row[j + 1];
            row[j + 1] = (last + usize::from(ca != cb)).min(row[j] + 1).min(was + 1);
            last = was;
        }
    }
    row[b.len()] <= a.len().max(b.len()) / 8
}

/// As [`latin`], but Greek left as it is, for callers with their own Greek spelling.
pub fn other_scripts(s: &str) -> String {
    spell(s, false, None)
}

/// Spells `s`; `japanese` forces how hanzi are read, else kana among them say Japanese.
fn spell(s: &str, greek: bool, japanese: Option<bool>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    let mut pending =
        Pending { japanese: japanese.unwrap_or_else(|| s.chars().any(|c| kana(c).is_some())), ..Pending::default() };
    while let Some(c) = chars.next() {
        let upper = c.is_uppercase();
        let lower = c.to_lowercase().next().unwrap_or(c);
        let next = chars.peek().map(|n| n.to_lowercase().next().unwrap_or(*n));
        if !greek || !is_greek(lower) {
            other(c, lower, next, upper, &mut chars, &mut out, &mut pending);
            continue;
        }
        let pair = match (lower, next) {
            ('ο' | 'ό', Some('υ' | 'ύ')) => Some("ou"),
            ('μ', Some('π')) if out.is_empty() || out.ends_with(' ') => Some("b"),
            _ => None,
        };
        let spelled = if let Some(p) = pair {
            chars.next();
            p
        } else {
            match lower {
                'α' | 'ά' => "a",
                'β' => "v",
                'γ' => "g",
                'δ' => "d",
                'ε' | 'έ' => "e",
                'ζ' => "z",
                'η' | 'ή' => "i",
                'θ' => "th",
                'ι' | 'ί' | 'ϊ' | 'ΐ' => "i",
                'κ' => "k",
                'λ' => "l",
                'μ' => "m",
                'ν' => "n",
                'ξ' => "x",
                'ο' | 'ό' => "o",
                'π' => "p",
                'ρ' => "r",
                'σ' | 'ς' => "s",
                'τ' => "t",
                'υ' | 'ύ' | 'ϋ' | 'ΰ' => "y",
                'φ' => "f",
                'χ' => "h",
                'ψ' => "ps",
                'ω' | 'ώ' => "o",
                _ => {
                    out.push(c);
                    continue;
                }
            }
        };
        put(&mut out, spelled, upper);
    }
    out
}

/// Whether `s` has letters of a script other than Latin that [`latin`] spells in Latin ones.
pub fn non_latin(s: &str) -> bool {
    s.chars().any(|c| c.is_alphabetic() && c >= '\u{250}' && !('\u{1e00}'..='\u{1eff}').contains(&c)) && latin(s) != s
}

fn is_greek(c: char) -> bool {
    matches!(c, 'α'..='ω' | 'ά' | 'έ' | 'ή' | 'ί' | 'ϊ' | 'ΐ' | 'ό' | 'ύ' | 'ϋ' | 'ΰ' | 'ώ')
}

/// Pushes `s`, its first letter in capitals when the letter it spells was one.
fn put(out: &mut String, s: &str, upper: bool) {
    let mut letters = s.chars();
    if let Some(first) = letters.next() {
        if upper {
            out.extend(first.to_uppercase());
        } else {
            out.push(first);
        }
        out.extend(letters);
    }
}

/// What a letter leaves for the next: a doubled consonant (kana's small tsu), a Thai vowel written before
/// the consonant it follows in speech, or a kanji whose word goes on; and whether kanji are read as Japanese.
#[derive(Default)]
struct Pending {
    double: bool,
    thai_vowel: &'static str,
    kanji_run: bool,
    japanese: bool,
}

/// Each hanzi's index into the syllables of han.rs from 1, as two bytes: U+3400 to U+4DBF, then U+4E00 to U+9FFF.
static HANZI: &[u8] = include_bytes!("hanzi.bin");

fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF)
}

/// A hanzi's Mandarin syllable without its tone.
fn pinyin(c: char) -> Option<&'static str> {
    let n = match c as u32 {
        n @ 0x3400..=0x4DBF => n - 0x3400,
        n @ 0x4E00..=0x9FFF => n - 0x4E00 + 0x19C0,
        _ => return None,
    } as usize;
    let i = u16::from_le_bytes([*HANZI.get(2 * n)?, *HANZI.get(2 * n + 1)?]) as usize;
    crate::han::SYLLABLES.get(i.checked_sub(1)?).copied()
}

/// A kanji as names read it; a kun reading after another kanji of its word starts voiced, as in "Yamada".
fn kanji(c: char, first: bool) -> Option<String> {
    let at = crate::han::KANJI.binary_search_by_key(&c, |k| k.0).ok()?;
    let mut reading: Vec<char> = crate::han::KANJI[at].1.chars().collect();
    if let Some(lead) = reading.first_mut().filter(|_| !first) {
        let n = *lead as u32;
        let voiced = match n {
            0x304B..=0x3062 => (n - 0x304B) % 2 == 0,
            0x3064..=0x3069 => (n - 0x3064) % 2 == 0,
            0x306F..=0x307D => (n - 0x306F) % 3 == 0,
            _ => false,
        };
        if voiced {
            *lead = char::from_u32(n + 1).unwrap_or(*lead);
        }
    }
    Some(spell(&reading.into_iter().collect::<String>(), false, None))
}

/// Spells a hanzi into `out` apart from the letters around it: in Chinese a word each, among kana each run
/// of kanji one word. Pushes it unchanged when it has no reading.
fn han(c: char, next: Option<char>, out: &mut String, pending: &mut Pending) {
    let first = !std::mem::take(&mut pending.kanji_run);
    let spelled = if pending.japanese { kanji(c, first) } else { pinyin(c).map(str::to_owned) };
    let Some(spelled) = spelled else {
        out.push(c);
        return;
    };
    if (first || !pending.japanese) && out.chars().next_back().is_some_and(char::is_alphanumeric) {
        out.push(' ');
    }
    out.push_str(&spelled);
    pending.kanji_run = pending.japanese && next.is_some_and(is_han);
    if next.is_some_and(|n| n.is_alphanumeric() && !is_han(n)) {
        out.push(' ');
    }
}

/// Latin letters U+00C0 to U+017F without their marks; '*' for those spelled in two letters, '.' for signs.
const LATIN_BASE: &str = concat!(
    "AAAAAA*CEEEEIIIIDNOOOOO.OUUUUY**aaaaaa*ceeeeiiiidnooooo.ouuuuy*y",
    "AaAaAaCcCcCcCcDdDdEeEeEeEeEeGgGgGgGgHhHhIiIiIiIiIi**JjKkkLlLlLlLlLlNnNnNnnNnOoOoOo**RrRrRrSsSsSsSsTtTtTt",
    "UuUuUuUuUuUuWwYyYZzZzZzs",
);

const CYRILLIC: [&str; 32] = [
    "a", "b", "v", "g", "d", "e", "zh", "z", "i", "y", "k", "l", "m", "n", "o", "p", "r", "s", "t", "u", "f", "kh",
    "ts", "ch", "sh", "shch", "", "y", "", "e", "yu", "ya",
];

const GEORGIAN: [&str; 33] = [
    "a", "b", "g", "d", "e", "v", "z", "t", "i", "k", "l", "m", "n", "o", "p", "zh", "r", "s", "t", "u", "p", "k",
    "gh", "q", "sh", "ch", "ts", "dz", "ts", "ch", "kh", "j", "h",
];

const ARMENIAN: [&str; 38] = [
    "a", "b", "g", "d", "e", "z", "e", "y", "t", "zh", "i", "l", "kh", "ts", "k", "h", "dz", "gh", "ch", "m", "y", "n",
    "sh", "o", "ch", "p", "j", "r", "s", "v", "t", "r", "ts", "v", "p", "k", "o", "f",
];

const HEBREW: [&str; 27] = [
    "", "b", "g", "d", "h", "v", "z", "kh", "t", "y", "kh", "k", "l", "m", "m", "n", "n", "s", "", "f", "p", "ts",
    "ts", "k", "r", "sh", "t",
];

const ARABIC: [&str; 42] = [
    "", "a", "a", "w", "i", "y", "a", "b", "h", "t", "th", "j", "h", "kh", "d", "dh", "r", "z", "s", "sh", "s", "d",
    "t", "z", "", "gh", "", "", "", "", "", "", "f", "q", "k", "l", "m", "n", "h", "w", "a", "y",
];

const THAI: [&str; 46] = [
    "k", "kh", "kh", "kh", "kh", "kh", "ng", "ch", "ch", "ch", "s", "ch", "y", "d", "t", "th", "th", "th", "n", "d",
    "t", "th", "th", "th", "n", "b", "p", "ph", "f", "ph", "f", "ph", "m", "y", "r", "rue", "l", "lue", "w", "s", "s",
    "s", "h", "l", "", "h",
];

const KANA: [&str; 86] = [
    "a", "a", "i", "i", "u", "u", "e", "e", "o", "o", "ka", "ga", "ki", "gi", "ku", "gu", "ke", "ge", "ko", "go", "sa",
    "za", "shi", "ji", "su", "zu", "se", "ze", "so", "zo", "ta", "da", "chi", "ji", "", "tsu", "zu", "te", "de", "to",
    "do", "na", "ni", "nu", "ne", "no", "ha", "ba", "pa", "hi", "bi", "pi", "fu", "bu", "pu", "he", "be", "pe", "ho",
    "bo", "po", "ma", "mi", "mu", "me", "mo", "ya", "ya", "yu", "yu", "yo", "yo", "ra", "ri", "ru", "re", "ro", "wa",
    "wa", "i", "e", "o", "n", "vu", "ka", "ke",
];

const HANGUL_LEAD: [&str; 19] =
    ["g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p", "h"];
const HANGUL_VOWEL: [&str; 21] = [
    "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we", "wi", "yu", "eu",
    "ui", "i",
];
const HANGUL_TAIL: [&str; 28] = [
    "", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "l", "l", "l", "p", "l", "m", "p", "p", "t", "t", "ng", "t",
    "t", "k", "t", "p", "t",
];

/// A kana's index in the hiragana block, katakana taken as the hiragana they sound as.
fn kana(c: char) -> Option<u32> {
    match c as u32 {
        n @ 0x3041..=0x3096 => Some(n - 0x3041),
        n @ 0x30A1..=0x30F6 => Some(n - 0x30A1),
        _ => None,
    }
}

/// Spells `c`, a letter of a script other than Greek, in Latin into `out`; pushes it unchanged when it has none.
fn other(
    c: char,
    lower: char,
    next: Option<char>,
    upper: bool,
    chars: &mut std::iter::Peekable<std::str::Chars>,
    out: &mut String,
    pending: &mut Pending,
) {
    let code = c as u32;
    let spelled: &str = match code {
        0xC0..=0x17F => match LATIN_BASE.as_bytes()[(code - 0xC0) as usize] {
            b'.' => {
                out.push(c);
                return;
            }
            b'*' => match lower {
                'æ' => "ae",
                'þ' => "th",
                'ß' => "ss",
                'ĳ' => "ij",
                _ => "oe",
            },
            b => {
                out.push(b as char);
                return;
            }
        },
        0x218..=0x21B => ["S", "s", "T", "t"][(code - 0x218) as usize],
        0x400..=0x45F => match lower {
            'а'..='я' => CYRILLIC[(lower as u32 - 0x430) as usize],
            'ё' => "e",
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
            _ => "",
        },
        0x490 | 0x491 => "g",
        0x10D0..=0x10F0 => GEORGIAN[(code - 0x10D0) as usize],
        0x1C90..=0x1CB0 => GEORGIAN[(code - 0x1C90) as usize],
        0x531..=0x556 | 0x561..=0x587 => {
            let low = lower as u32;
            if low == 0x587 {
                "ev"
            } else if low == 0x578 && next == Some('ւ') {
                chars.next();
                "u"
            } else {
                ARMENIAN[(low - 0x561) as usize]
            }
        }
        0x5B0..=0x5C7 | 0x64B..=0x65F | 0x670 => "",
        0x5D0..=0x5EA => HEBREW[(code - 0x5D0) as usize],
        0x621..=0x64A => ARABIC[(code - 0x621) as usize],
        0x67E => "p",
        0x686 => "ch",
        0x698 => "zh",
        0x6A9 => "k",
        0x6AF => "g",
        0x6CC => "y",
        0xE01..=0xE2E => {
            let consonant = THAI[(code - 0xE01) as usize];
            put(out, consonant, false);
            out.push_str(std::mem::take(&mut pending.thai_vowel));
            return;
        }
        0xE40..=0xE44 => {
            pending.thai_vowel = ["e", "ae", "o", "ai", "ai"][(code - 0xE40) as usize];
            return;
        }
        0xE30..=0xE3A => ["a", "a", "a", "am", "i", "i", "ue", "ue", "u", "u", ""][(code - 0xE30) as usize],
        0xE45..=0xE4E => "",
        0xAC00..=0xD7A3 => {
            let n = (code - 0xAC00) as usize;
            put(out, HANGUL_LEAD[n / 588], false);
            out.push_str(HANGUL_VOWEL[n % 588 / 28]);
            out.push_str(HANGUL_TAIL[n % 28]);
            return;
        }
        0x30FC => "",
        _ if is_han(c) => {
            han(c, next, out, pending);
            return;
        }
        _ => match kana(c) {
            Some(0x22) => {
                pending.double = true;
                return;
            }
            Some(k) => {
                let syllable = KANA[k as usize];
                let small = next.and_then(kana).filter(|n| matches!(n, 0x42 | 0x44 | 0x46));
                if pending.double {
                    pending.double = false;
                    out.push(if syllable.starts_with("ch") { 't' } else { syllable.chars().next().unwrap_or('k') });
                }
                if let Some(small) = small.filter(|_| syllable.len() >= 2 && syllable.ends_with('i')) {
                    chars.next();
                    let stem = &syllable[..syllable.len() - 1];
                    out.push_str(stem);
                    let vowel = KANA[small as usize];
                    if matches!(stem, "sh" | "ch" | "j") {
                        out.push_str(&vowel[1..]);
                    } else {
                        out.push_str(vowel);
                    }
                    return;
                }
                syllable
            }
            None => {
                out.push(c);
                return;
            }
        },
    };
    put(out, spelled, upper);
}

/// A name for comparing: in Latin letters, lower case, letters and digits alone ("ch" as Greeklish's "h"), and
/// "ae", "oe" and "ue" as the "a", "o" and "u" they stand for ("Mueller" is "Müller").
pub fn bare(s: &str) -> String {
    latin(s)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .replace("ch", "h")
        .replace("ae", "a")
        .replace("oe", "o")
        .replace("ue", "u")
}

#[cfg(test)]
mod tests {
    use super::{bare, latin};

    #[test]
    fn greek_is_spelled_as_the_catalogues_do() {
        assert_eq!(latin("Κατερίνα Λιόλιου - Λογαριασμός"), "Katerina Lioliou - Logariasmos");
        assert_eq!(bare("Δεν Έχει Να Πάει Πουθενά"), bare("Den Ehei Na Paei Pouthena"));
    }

    #[test]
    fn other_scripts_are_spelled_as_the_catalogues_do() {
        assert_eq!(latin("Земфира"), "Zemfira");
        assert_eq!(latin("Жуки - Щастя"), "Zhuki - Shchastya");
        assert_eq!(latin("Хабиб Ягодка малинка"), "Khabib Yagodka malinka");
        assert_eq!(latin("Бели Ђурђевак"), "Beli Djurdjevak");
        assert_eq!(latin("მგზავრები"), "mgzavrebi");
        assert_eq!(latin("შენ"), "shen");
        assert_eq!(latin("あいみょん"), "aimyon");
        assert_eq!(latin("きゃりーぱみゅぱみゅ"), "kyaripamyupamyu");
        assert_eq!(latin("ずっと"), "zutto");
        assert_eq!(latin("방탄소년단"), "bangtansonyeondan");
        assert_eq!(latin("Արամ"), "Aram");
        assert_eq!(latin("שלום"), "shlvm");
        assert_eq!(latin("Straße Łódź Øre Ærø Œuvre Þór"), "Strasse Lodz Ore Aero Oeuvre Thor");
    }

    #[test]
    fn a_name_matches_its_native_and_latin_spellings() {
        assert_eq!(bare("Müller"), bare("Mueller"));
        assert_eq!(bare("Müller"), bare("Muller"));
        assert_eq!(bare("Земфира"), bare("Zemfira"));
        assert_eq!(bare("あいみょん"), bare("Aimyon"));
        assert_eq!(bare("방탄소년단"), bare("Bangtansonyeondan"));
        assert_eq!(bare("ნინო"), bare("Nino"));
        assert!(super::non_latin("Земфира") && super::non_latin("Νύχτα") && !super::non_latin("Beyoncé"));
        assert!(super::non_latin("周杰伦"));
    }

    #[test]
    fn chinese_is_spelled_in_pinyin_a_word_each() {
        assert_eq!(latin("周杰倫"), "zhou jie lun");
        assert_eq!(latin("周杰伦"), "zhou jie lun");
        assert_eq!(latin("邓紫棋 - 光年之外"), "deng zi qi - guang nian zhi wai");
        assert_eq!(latin("G.E.M.邓紫棋"), "G.E.M.deng zi qi");
        assert_eq!(bare("周杰倫"), bare("Zhou Jielun"));
    }

    #[test]
    fn kanji_among_kana_are_read_as_japanese_names() {
        assert_eq!(latin("宇多田ヒカル"), "utada hikaru");
        assert_eq!(bare("宇多田ヒカル"), bare("Utada Hikaru"));
        assert_eq!(latin("山田さん"), "yamada san");
        // Without kana nothing tells Japanese from Chinese, so a Japanese name is read in pinyin.
        assert_eq!(latin("米津玄師"), "mi jin xuan shi");
    }

    #[test]
    fn a_kanji_only_name_matches_its_romaji_and_its_pinyin() {
        assert_eq!(super::readings("宇多田"), ["yu duo tian", "utada"]);
        assert!(super::same_name("宇多田", "Utada") && super::same_name("Utada", "宇多田"));
        assert!(super::same_name("周杰倫", "Zhou Jielun") && super::same_name("Земфира", "Zemfira Live"));
        assert!(!super::same_name("宇多田", "Yonezu") && !super::same_name("Земфира", "Zivert"));
        assert_eq!(super::readings("Utada"), ["Utada"]);
    }

    #[test]
    fn georgian_matches_however_it_is_written_in_latin() {
        use super::same_spelled;
        assert!(same_spelled("საქართველოა", "Sakartveloa") && same_spelled("Saqartveloa", "Sakartveloa"));
        assert!(same_spelled("გააზაფხულის ხანძარი", "Gazafkhulis Khandzari") && same_spelled("Mt'vare", "მთვარე"));
        assert!(same_spelled("Мгзавреби", "მგზავრები") && same_spelled("Xandzari", "Khandzari"));
        assert!(!same_spelled("მთვარე", "Me Movigone") && !same_spelled("Isev da Isev", "Isev movida tovli"));
    }

    #[test]
    fn a_name_holds_another_only_as_whole_words() {
        use super::{same_name, same_spelled};
        // akordebi.ge's "Iavnana" by Mgzavrebi was taken for their "Nana": one line of another song.
        assert!(!same_spelled("Iavnana", "Nana") && !same_spelled("იავნანა", "Nana") && !same_name("Iavnana", "Nana"));
        assert!(!same_spelled("Nana", "Ananke") && !same_name("Banana Split", "Nana"));
        assert!(
            same_spelled("ნანა", "Nana")
                && same_spelled("Nana (Live)", "Nana")
                && same_name("Nana - Remastered", "Nana")
        );
        assert!(same_spelled("Mgzavrebi & Friends", "მგზავრები") && same_name("Zhou Jie Lun", "Zhoujielun"));
    }
}
