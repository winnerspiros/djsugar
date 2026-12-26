//! Where a deck is in its bar and its phrase, for the counter in the deck's title row.

use djsugar_engine::phrases::{Phrase, PhraseKind};
use sugar_analysis::Grid;

/// Bars a phrase is taken to have when none were found in the track.
const PLAIN: i64 = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Count {
    /// The beat of the bar, 0 the downbeat, and the bar's beats (4 without heard bars).
    pub beat: u8,
    pub beats: u8,
    /// The bar of its four, counted from the phrase's start.
    pub bar: u8,
    /// Bars until the next phrase, this one included; 0 when nothing follows.
    pub left: u32,
    /// What follows, when the track's phrases are known.
    pub next: Option<PhraseKind>,
}

/// The name of a phrase as the counter writes it.
pub fn name(kind: PhraseKind) -> &'static str {
    match kind {
        PhraseKind::Intro => "INTRO",
        PhraseKind::Build => "BUILD",
        PhraseKind::Drop => "DROP",
        PhraseKind::Breakdown => "BREAK",
        PhraseKind::Outro => "OUTRO",
        PhraseKind::Chorus => "CHORUS",
        PhraseKind::Verse => "VERSE",
    }
}

/// The colour a phrase is marked with along a track's overview.
pub fn colour(kind: PhraseKind) -> u32 {
    match kind {
        PhraseKind::Intro | PhraseKind::Outro => 0x5a_8d_ff,
        PhraseKind::Build => 0xf5_a0_2a,
        PhraseKind::Drop | PhraseKind::Chorus => 0xff_4f_a8,
        PhraseKind::Breakdown => 0x3c_cf_6e,
        PhraseKind::Verse => 0x8e_8e_93,
    }
}

/// The count at `frame` of a track with `grid`; phrases start on the bar nearest to their time.
/// The bars are the track's `downs` (seconds, any length) when it has two or more, else every four beats.
pub fn count(grid: &Grid, rate: u32, frame: f64, phrases: &[Phrase], downs: &[f64]) -> Option<Count> {
    let per = grid.beat_frames(rate);
    if !per.is_finite() || per <= 0.0 {
        return None;
    }
    let beat = ((frame - grid.first_beat) / per + 1e-6).floor() as i64;
    let secs = frame / f64::from(rate);
    let nominal = per * 4.0 / f64::from(rate);
    let (bar, in_bar, beats) = if downs.len() >= 2 {
        let x = crate::flow::bar_index(downs, secs + 1e-6, nominal).floor();
        let (start, end) = (crate::flow::bar_time(downs, x, nominal), crate::flow::bar_time(downs, x + 1.0, nominal));
        let beats = ((end - start) * f64::from(rate) / per).round().clamp(1.0, 32.0) as i64;
        (x as i64, (((secs - start) * f64::from(rate) / per + 1e-6).floor() as i64).clamp(0, beats - 1), beats)
    } else {
        (beat.div_euclid(4), beat.rem_euclid(4), 4)
    };
    let bar_of = |seconds: f64| {
        if downs.len() >= 2 {
            crate::flow::bar_index(downs, seconds, per * 4.0 / f64::from(rate)).round() as i64
        } else {
            ((seconds * f64::from(rate) - grid.first_beat) / per / 4.0).round() as i64
        }
    };
    let starts: Vec<(i64, PhraseKind)> = phrases.iter().map(|p| (bar_of(p.start), p.kind)).collect();
    let (from, until) = match starts.iter().rposition(|&(b, _)| b <= bar) {
        Some(n) => (starts[n].0, starts.get(n + 1).copied()),
        None if starts.is_empty() => (bar.div_euclid(PLAIN) * PLAIN, None),
        None => (bar, starts.first().copied()),
    };
    let left = match until {
        Some((b, _)) => b - bar,
        None if starts.is_empty() => from + PLAIN - bar,
        None => 0,
    };
    Some(Count {
        beat: in_bar as u8,
        beats: beats as u8,
        bar: (bar - from).rem_euclid(4) as u8,
        left: left.max(0) as u32,
        next: until.map(|(_, kind)| kind),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn grid() -> Grid {
        // 120 beats a minute: a beat is half a second, a bar two.
        Grid { bpm: 120.0, first_beat: 0.0 }
    }

    fn at(seconds: f64, phrases: &[Phrase]) -> Count {
        count(&grid(), RATE, seconds * f64::from(RATE), phrases, &[]).unwrap()
    }

    #[test]
    fn counts_beats_and_plain_phrases_of_eight_bars() {
        assert_eq!(at(0.0, &[]), Count { beat: 0, beats: 4, bar: 0, left: 8, next: None });
        assert_eq!(at(1.6, &[]), Count { beat: 3, beats: 4, bar: 0, left: 8, next: None });
        assert_eq!(at(14.0, &[]), Count { beat: 0, beats: 4, bar: 3, left: 1, next: None });
        assert_eq!(at(16.0, &[]).left, 8);
    }

    #[test]
    fn counts_down_to_the_next_phrase() {
        let phrase = |start, kind| Phrase { start, kind, energy: 0 };
        let found = [phrase(0.0, PhraseKind::Intro), phrase(8.1, PhraseKind::Drop)];
        assert_eq!(at(6.5, &found), Count { beat: 1, beats: 4, bar: 3, left: 1, next: Some(PhraseKind::Drop) });
        assert_eq!(at(8.0, &found), Count { beat: 0, beats: 4, bar: 0, left: 0, next: None });
        assert_eq!(name(PhraseKind::Drop), "DROP");
    }

    #[test]
    fn counts_before_the_first_beat_and_refuses_no_tempo() {
        let late = Grid { bpm: 120.0, first_beat: 48_000.0 };
        assert_eq!(count(&late, RATE, 0.0, &[], &[]).unwrap().beat, 2);
        assert!(count(&Grid { bpm: 0.0, first_beat: 0.0 }, RATE, 0.0, &[], &[]).is_none());
    }

    #[test]
    fn counts_in_the_heard_bars() {
        // Bars of nine half-second beats from 0: 2.3 s is the fifth beat of the first bar, 5 s the second bar.
        let downs: Vec<f64> = (0..8).map(|k| f64::from(k) * 4.5).collect();
        let c = count(&grid(), RATE, 2.3 * f64::from(RATE), &[], &downs).unwrap();
        assert_eq!((c.beat, c.beats, c.bar), (4, 9, 0));
        let c = count(&grid(), RATE, 5.0 * f64::from(RATE), &[], &downs).unwrap();
        assert_eq!((c.beat, c.bar), (1, 1));
    }
}
