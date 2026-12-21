//! Whether DJ Sugar's own CTC aligner ([`crate::ctc`]) places a song's words, from the scripts its lyrics are
//! written in: it does for every script it can spell, Whisper follows the rest.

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

/// Where a song's words go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The CTC aligner, the words spelled by [`crate::roman::spell`].
    Ctc,
    /// Neither: the words are left to Whisper.
    Neither,
}

/// Where `text`'s words go: to the CTC aligner when `ctc` (its model is at hand) and nine letters in ten can be
/// spelled, else to Whisper.
pub fn route(text: &str, ctc: bool) -> Route {
    let han = crate::roman::Han::of(text);
    let letters = text.chars().filter(|c| script(*c).is_some()).count();
    let spelled =
        text.chars().filter(|c| script(*c).is_some() && !crate::roman::spell_as(&c.to_string(), han).is_empty());
    // Every language Qwen3-ForcedAligner learned too: lines within 0.3 s on songs' vocals, CTC against Qwen on the
    // NPU, Russian 61/56%, Korean 56/44, Chinese 66/2, Cantonese 32/0, Italian 48/40, Portuguese 53/48, Japanese 56/5.
    if ctc && letters > 0 && spelled.count() * 10 >= letters * 9 { Route::Ctc } else { Route::Neither }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_to_ctc_only_when_its_model_is_at_hand() {
        assert_eq!(route("საქართველო", true), Route::Ctc);
        assert_eq!(route("Σ' αγαπώ", true), Route::Ctc);
        assert_eq!(route("Dziś prawdziwych", true), Route::Ctc);
        // Without it everything goes to Whisper.
        assert_eq!(route("Hello there", false), Route::Neither);
        assert_eq!(route("月亮代表我的心", false), Route::Neither);
        // Scripts nothing here spells go to Whisper even with it.
        assert_eq!(route("สวัสดี", true), Route::Neither);
        assert_eq!(route("...", true), Route::Neither);
    }

    #[test]
    fn every_language_goes_to_the_ctc_aligner_when_it_is_at_hand() {
        for t in [
            "Hello there",
            "Über den Wolken",
            "Señor, ¿dónde estás?",
            "Ça plane pour moi",
            "Più bella cosa",
            "Não há mão",
            "Группа крови на рукаве",
            "사랑해요",
            "月亮代表我的心",
            "我爱你 你爱我",
            "我唔想佢走",
            "上を向いて歩こう 涙がこぼれないように",
            "キラキラ星",
        ] {
            assert_eq!(route(t, true), Route::Ctc, "{t}");
        }
    }

    #[test]
    fn the_main_script_is_the_most_letters() {
        assert_eq!(main_script("Gamarjoba საქართველო"), Some(Script::Georgian));
        assert_eq!(main_script("123 !"), None);
    }
}
