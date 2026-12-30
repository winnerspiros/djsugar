//! Fitting the parts of a mashup to each other: how two layered songs agree in tempo and key, the shift that
//! brings one to the other's key, the place that lays one's phrases on the other's, and the mix templates.

use djsugar_engine::key::Key;
use djsugar_engine::songmap::SongMap;

use super::{Clip, FadeShape, Mix, SongClip, Span, shifted};
use crate::prepare::chem;

/// How two layered songs agree: the tempo stretch one needs to meet the other, each key as heard, and the
/// key's fit in words and from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    pub stretch: f32,
    pub keys: (Option<Key>, Option<Key>),
    pub key_words: &'static str,
    pub key_score: f32,
}

/// How `clip` sits against `base`, each by its map: tempo in percent off the base's, keys after the shifts.
pub fn fit(clip: &SongClip, map: &SongMap, base: &SongClip, base_map: &SongMap) -> Fit {
    let stretch = if map.bpm > 0.0 { (base_map.bpm / map.bpm - 1.0) * 100.0 } else { 0.0 };
    let keys = (shifted(map.key, clip.shift), shifted(base_map.key, base.shift));
    let (key_words, key_score) = chem::key_move(keys.1, keys.0);
    Fit { stretch, keys, key_words, key_score }
}

/// The shift from -6 to 6 semitones that puts `map`'s key best against `base_key`, the smaller shift on a tie;
/// none when a key is not known.
pub fn key_match(map: &SongMap, base_key: Option<Key>) -> Option<i8> {
    base_key?;
    map.key?;
    (-6i8..=6).max_by(|&a, &b| {
        let s = |x: i8| chem::key_move(base_key, shifted(map.key, x)).1;
        s(a).total_cmp(&s(b)).then(b.unsigned_abs().cmp(&a.unsigned_abs()))
    })
}

/// The bars of a song's sections, counted from the start of the part a clip plays.
fn phrase_bars(clip: &SongClip, map: &SongMap) -> Vec<f64> {
    let from = match clip.span {
        Span::Bars(a, _) => f64::from(a),
        Span::Seconds(a, _) => map.bars.partition_point(|b| b.start <= a).saturating_sub(1) as f64,
    };
    map.sections.iter().map(|s| f64::from(s.bar) - from).filter(|&b| b >= 0.0).collect()
}

/// The mix bar nearest `clip`'s place where one of its phrases starts on one of `base`'s; on the eight-bar
/// grid when neither song has sections.
pub fn align(clip: &SongClip, map: &SongMap, base: &SongClip, base_map: &SongMap) -> f64 {
    let own = phrase_bars(clip, map);
    let theirs: Vec<f64> = phrase_bars(base, base_map).iter().map(|b| base.at + b).collect();
    let mut best = ((clip.at / 8.0).round() * 8.0).max(0.0);
    let mut gap = f64::MAX;
    for t in &theirs {
        for o in own.iter().chain([&0.0]) {
            let at = t - o;
            if at >= 0.0 && (at - clip.at).abs() < gap {
                (best, gap) = (at, (at - clip.at).abs());
            }
        }
    }
    best
}

/// One-press shapes for a ready mix: the fades every join gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    /// Long equal-power blends of sixteen bars.
    Smooth,
    /// Quick cuts on the beat.
    Cuts,
    /// Straight eight-bar fades.
    Straight,
}

pub const TEMPLATES: [(Template, &str); 3] =
    [(Template::Smooth, "SMOOTH BLENDS"), (Template::Cuts, "QUICK CUTS"), (Template::Straight, "STRAIGHT FADES")];

/// Gives every song clip of `mix` that blends with another the template's fades; clips playing alone keep theirs.
pub fn apply(mix: &mut Mix, t: Template) {
    let (bars, shape) = match t {
        Template::Smooth => (16.0, FadeShape::Equal),
        Template::Cuts => (0.25, FadeShape::Fast),
        Template::Straight => (8.0, FadeShape::Line),
    };
    for lane in &mut mix.lanes {
        for c in &mut lane.clips {
            if let Clip::Song(s) = c {
                for f in [&mut s.fade_in, &mut s.fade_out] {
                    if f.bars > 0.0 {
                        (f.bars, f.shape) = (bars, shape);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use djsugar_engine::phrases::PhraseKind;
    use djsugar_engine::songmap::Section;

    fn map(bpm: f32, tonic: u8, sections: &[u32]) -> SongMap {
        let mut m = SongMap::guess(bpm, Some(Key { tonic, minor: true }), 200.0);
        m.sections = sections
            .iter()
            .map(|&bar| Section {
                bar,
                bars: 8,
                start: 0.0,
                end: 0.0,
                kind: PhraseKind::Verse,
                sure: 90,
                group: 0,
                energy: 5,
                vocal: 50,
            })
            .collect();
        m
    }

    #[test]
    fn the_key_match_brings_a_song_to_the_same_key_by_the_smallest_shift() {
        let base = Key { tonic: 9, minor: true };
        assert_eq!(key_match(&map(124.0, 7, &[]), Some(base)), Some(2));
        assert_eq!(key_match(&map(124.0, 9, &[]), Some(base)), Some(0));
        assert_eq!(key_match(&map(124.0, 9, &[]), None), None);
    }

    #[test]
    fn the_fit_says_the_stretch_and_the_keys_as_heard_after_the_shift() {
        let mut voice = SongClip::new("v", "", "", Span::Bars(0, 16), 0.0);
        voice.shift = 2;
        let music = SongClip::new("m", "", "", Span::Bars(0, 16), 0.0);
        let f = fit(&voice, &map(120.0, 7, &[]), &music, &map(126.0, 9, &[]));
        assert!((f.stretch - 5.0).abs() < 0.01);
        assert_eq!(f.keys.0, f.keys.1);
        assert_eq!(f.key_words, "same key");
    }

    #[test]
    fn aligning_lays_the_nearest_phrase_of_a_song_on_one_of_the_other() {
        let base = SongClip::new("m", "", "", Span::Bars(0, 64), 0.0);
        let voice = SongClip::new("v", "", "", Span::Bars(4, 40), 13.0);
        let at = align(&voice, &map(124.0, 0, &[4, 12]), &base, &map(124.0, 0, &[0, 16, 32]));
        assert_eq!(at, 16.0, "the voice's phrase at its own start lands on the base's bar 16");
    }

    #[test]
    fn a_template_gives_blending_songs_its_fades_and_leaves_hard_starts() {
        let mut m = Mix::new("t", 124.0);
        let mut a = SongClip::new("a", "", "", Span::Bars(0, 32), 0.0);
        a.fade_out.bars = 8.0;
        m.lanes.push(super::super::Lane { clips: vec![Clip::Song(a)], ..Default::default() });
        apply(&mut m, Template::Smooth);
        let Clip::Song(a) = &m.lanes[0].clips[0] else { unreachable!() };
        assert_eq!((a.fade_in.bars, a.fade_out.bars), (0.0, 16.0));
        assert_eq!(a.fade_out.shape, FadeShape::Equal);
    }
}
