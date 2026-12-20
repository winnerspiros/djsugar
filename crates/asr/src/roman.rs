//! Words of any script in a to z and the apostrophe, as a CTC aligner trained on romanized speech reads them:
//! Greek as [`crate::aligner::romanize`] says it; Cyrillic, Georgian, Armenian, Hebrew, Arabic and Hangul letter by
//! letter; Latin without accents. Han, kana, Indian scripts and Thai are left out, so such words aren't placed.

/// `word` in lower-case Latin letters, as said.
pub fn spell(word: &str) -> String {
    let greek: String;
    let word = if word.chars().any(crate::aligner::greek) {
        greek = crate::aligner::romanize(&word.chars().map(greek_base).collect::<String>());
        &greek
    } else {
        word
    };
    let mut out = String::with_capacity(word.len());
    for c in word.chars() {
        letter(c, &mut out);
    }
    out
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
        assert_eq!(spell("愛"), "");
    }
}
