//! Which aligner places a song's words, from the script and letters its lyrics are written in: Qwen3-ForcedAligner
//! for the eleven languages it learned ([`crate::aligner::LANGUAGES`]), a CTC model ([`crate::ctc`]) for the rest.

/// The writing systems told apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Script {
    Latin,
    Cyrillic,
    Greek,
    Georgian,
    Armenian,
    Hebrew,
    Arabic,
    Han,
    Kana,
    Hangul,
    Thai,
    Indic,
    Other,
}

/// The script of a letter; None for what isn't one.
pub fn script(c: char) -> Option<Script> {
    if !c.is_alphabetic() {
        return None;
    }
    Some(match u32::from(c) {
        0x41..=0x24F | 0x1E00..=0x1EFF => Script::Latin,
        0x400..=0x52F | 0x1C80..=0x1C8F => Script::Cyrillic,
        0x370..=0x3FF | 0x1F00..=0x1FFF => Script::Greek,
        0x10A0..=0x10FF | 0x1C90..=0x1CBF | 0x2D00..=0x2D2F => Script::Georgian,
        0x530..=0x58F => Script::Armenian,
        0x590..=0x5FF => Script::Hebrew,
        0x600..=0x6FF | 0x750..=0x77F | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => Script::Arabic,
        0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => Script::Kana,
        0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => Script::Hangul,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2CEAF => Script::Han,
        0xE00..=0xE7F => Script::Thai,
        0x900..=0xDFF => Script::Indic,
        _ => Script::Other,
    })
}

/// The script most of `text`'s letters are in.
pub fn main_script(text: &str) -> Option<Script> {
    let mut counts: Vec<(Script, usize)> = Vec::new();
    for s in text.chars().filter_map(script) {
        match counts.iter_mut().find(|(k, _)| *k == s) {
            Some((_, n)) => *n += 1,
            None => counts.push((s, 1)),
        }
    }
    counts.into_iter().max_by_key(|&(_, n)| n).map(|(s, _)| s)
}

/// Letters only languages Qwen3-ForcedAligner didn't learn write: Ukrainian, Belarusian, Serbian and Macedonian
/// Cyrillic; Polish, Czech, Slovak, Turkish, Romanian, Hungarian, the Nordic and Baltic languages, Croatian,
/// Vietnamese and Icelandic in Latin.
const ELSEWHERE: &str = "іїєґўђјљњћџѓќѕ\
ąęłńśźżćěřůčšžťďňľĺŕğışțőűåøæāēīūķļņėįųđþðơư";

/// What only one of the learned languages writes, and which.
const MARKS: [(&str, &str); 6] = [
    ("äöüß", "German"),
    ("ñ¿¡", "Spanish"),
    ("çœëêîûÿâ", "French"),
    ("ãõ", "Portuguese"),
    ("ìòù", "Italian"),
    ("嘅咗冇唔佢啲嘢哋喺乜嚟噉", "Cantonese"),
];

/// The language of `text` among [`crate::aligner::LANGUAGES`], from its scripts and letters; None when it reads
/// as another language. Plain Latin letters read as English: nothing tells, and the aligner hears them so.
pub fn language(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    let has = |set: &str| lower.chars().any(|c| set.contains(c));
    match main_script(text)? {
        Script::Kana => Some("Japanese"),
        Script::Han if lower.chars().any(|c| script(c) == Some(Script::Kana)) => Some("Japanese"),
        Script::Han if has(MARKS[5].0) => Some("Cantonese"),
        Script::Han => Some("Chinese"),
        Script::Hangul => Some("Korean"),
        Script::Cyrillic if has(ELSEWHERE) => None,
        Script::Cyrillic => Some("Russian"),
        Script::Latin if has(ELSEWHERE) || lower.chars().any(|c| matches!(u32::from(c), 0x1EA0..=0x1EF9)) => None,
        Script::Latin => Some(MARKS[..5].iter().find(|(m, _)| has(m)).map_or("English", |&(_, l)| l)),
        _ => None,
    }
}

/// Qwen3-ForcedAligner's languages the CTC aligner places better, as measured within 0.3 s: JamendoLyrics' words
/// (English, Spanish, French, German) 94.8% against Qwen's 73%; 42 Japanese songs' lines 56% against 44% with Qwen
/// cut at the right lines (5% in the NPU's 30 s pieces). Its others stay with Qwen until measured.
pub const CTC_BETTER: [&str; 5] = ["English", "Spanish", "French", "German", "Japanese"];

/// Where a song's words go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Qwen3-ForcedAligner, told this language.
    Qwen(&'static str),
    /// The CTC aligner, the words spelled by [`crate::roman::spell`].
    Ctc,
    /// Neither: the words are left to Whisper.
    Neither,
}

/// Where `text`'s words go: to the CTC aligner when `ctc` (its model is at hand), nine letters in ten can be
/// spelled, and the language is not one Qwen3-ForcedAligner places better; else to Qwen in a language it learned. Without it, as before there was one: text mostly in
/// scripts Qwen reads (Greek given romanized) still goes to Qwen, other scripts to neither.
pub fn route(text: &str, ctc: bool) -> Route {
    let letters = text.chars().filter(|c| script(*c).is_some()).count();
    let spelled = text.chars().filter(|c| script(*c).is_some() && !crate::roman::spell(&c.to_string()).is_empty());
    let ctc = ctc && letters > 0 && spelled.count() * 10 >= letters * 9;
    if let Some(l) = language(text) {
        return if ctc && CTC_BETTER.contains(&l) { Route::Ctc } else { Route::Qwen(l) };
    }
    if ctc {
        return Route::Ctc;
    }
    if qwen_reads(text) { Route::Qwen("") } else { Route::Neither }
}

/// Whether Qwen3-ForcedAligner can be given `text` at all: nine letters in ten in scripts it learned or Greek.
fn qwen_reads(text: &str) -> bool {
    let (mut letters, mut known) = (0usize, 0usize);
    for s in text.chars().filter_map(script) {
        letters += 1;
        if matches!(s, Script::Latin | Script::Cyrillic | Script::Greek | Script::Han | Script::Kana | Script::Hangul) {
            known += 1;
        }
    }
    letters > 0 && known * 10 >= letters * 9
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_the_learned_languages() {
        assert_eq!(language("I will always love you"), Some("English"));
        assert_eq!(language("Über den Wolken muss die Freiheit"), Some("German"));
        assert_eq!(language("Señor, ¿dónde estás?"), Some("Spanish"));
        assert_eq!(language("Ça plane pour moi"), Some("French"));
        assert_eq!(language("Não há mão"), Some("Portuguese"));
        assert_eq!(language("Più bella cosa non c'è, però"), Some("Italian"));
        assert_eq!(language("Группа крови на рукаве"), Some("Russian"));
        assert_eq!(language("月亮代表我的心"), Some("Chinese"));
        assert_eq!(language("我唔想佢走"), Some("Cantonese"));
        assert_eq!(language("上を向いて歩こう"), Some("Japanese"));
        assert_eq!(language("사랑해요"), Some("Korean"));
    }

    #[test]
    fn other_languages_are_none() {
        for t in [
            "Σ' αγαπώ",
            "გაუმარჯოს",
            "Ой у лузі червона калина",
            "Dziś prawdziwych cyganów już nie ma",
            "Kiş güneşi",
            "Tiếng Việt",
            "שלום",
            "حبيبي",
            "Հայաստան",
            "สวัสดี",
        ] {
            assert_eq!(language(t), None, "{t}");
        }
    }

    #[test]
    fn routes_to_ctc_only_when_its_model_is_at_hand() {
        assert_eq!(route("Hello there", false), Route::Qwen("English"));
        assert_eq!(route("Группа крови", true), Route::Qwen("Russian"));
        assert_eq!(route("사랑해요", true), Route::Qwen("Korean"));
        assert_eq!(route("月亮代表我的心", true), Route::Qwen("Chinese"));
        assert_eq!(route("საქართველო", true), Route::Ctc);
        assert_eq!(route("Σ' αγαπώ", true), Route::Ctc);
        assert_eq!(route("Dziś prawdziwych", true), Route::Ctc);
        // Without it, what Qwen was given before it still is, and the rest goes to Whisper.
        assert_eq!(route("Σ' αγαπώ", false), Route::Qwen(""));
        assert_eq!(route("Dziś prawdziwych", false), Route::Qwen(""));
        assert_eq!(route("Ой у лузі червона калина", false), Route::Qwen(""));
        assert_eq!(route("საქართველო", false), Route::Neither);
        // Scripts nothing here spells go to Whisper even with it.
        assert_eq!(route("สวัสดี", true), Route::Neither);
        assert_eq!(route("...", true), Route::Neither);
    }

    #[test]
    fn the_languages_the_ctc_aligner_places_better_go_to_it() {
        assert_eq!(route("Hello there", true), Route::Ctc);
        assert_eq!(route("Über den Wolken", true), Route::Ctc);
        assert_eq!(route("Señor, ¿dónde estás?", true), Route::Ctc);
        assert_eq!(route("Ça plane pour moi", true), Route::Ctc);
        assert_eq!(route("Più bella cosa", true), Route::Qwen("Italian"));
        assert_eq!(route("上を向いて歩こう 涙がこぼれないように", true), Route::Ctc);
        assert_eq!(route("キラキラ星", true), Route::Ctc);
        // Without it Japanese still goes to Qwen, and Chinese stays with it.
        assert_eq!(route("上を向いて歩こう", false), Route::Qwen("Japanese"));
        assert_eq!(route("月亮代表我的心", true), Route::Qwen("Chinese"));
    }

    #[test]
    fn the_main_script_is_the_most_letters() {
        assert_eq!(main_script("Gamarjoba საქართველო"), Some(Script::Georgian));
        assert_eq!(main_script("123 !"), None);
    }
}
