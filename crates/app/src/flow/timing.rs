//! Where a song may come in and how long it plays before it goes, as real DJs do it.
//!
//! The shares are measured on Raveform's 22,818 confident transitions of real DJ mixes (a song chained in
//! as B, then out as A in the same mix: 11,214 of them), as shares of how far into the song A went out:
//! B came in a median 10% in, 90% by 22%, 95% by 27%, 99% by 35%; between coming in and going out a song
//! played 90% of that span at the median, 73% at the 5th percentile and 65% at the 1st. Radio, wedding and
//! Greek nights play pop and laiko near whole (intro or first verse in, out after the last chorus), so the
//! shares are kept as they are and not loosened for shorter songs.

use super::Aura;

/// Past this share of B, B is never cued: under 1% of real DJs' entries lie later.
pub const IN_MOST: f64 = 0.35;
/// What Flow plays for, as the setting offers it: how much of each song it plays.
pub const SETTINGS: [&str; 3] = ["Radio", "Party", "Club"];
/// The least share played per setting, from Raveform's played shares: radio its 25th percentile (songs near
/// whole), party its 5th, club its 1st (DJs' own floor).
const PLAYED_BY_SETTING: [f64; 3] = [0.84, 0.73, 0.65];
/// The share of B a real entry is mostly within (half of them); later costs, up to [`IN_LATE`].
const IN_MEDIAN: f64 = 0.10;
/// 95% of real entries are within this share.
const IN_LATE: f64 = 0.27;
/// The least share of what is left of a song after it came in that it plays before it starts to go out, the
/// club floor; [`Played::setting`] raises it.
pub const PLAYED_LEAST: f64 = 0.65;
/// Seconds ahead of where A is that a mix may be planned to start, so a plan never starts as it arms.
pub const LEAD: f64 = 6.0;

/// Where A is and where it came in, in its seconds, as the plan is made; Default for a song from its start.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Played {
    pub entered: f64,
    pub now: f64,
    /// Index into [`SETTINGS`]; 0 radio.
    pub setting: u8,
}

impl Played {
    /// The least share of a song played before it goes, for the setting.
    pub fn least(self) -> f64 {
        PLAYED_BY_SETTING[usize::from(self.setting).min(PLAYED_BY_SETTING.len() - 1)].max(PLAYED_LEAST)
    }
}

/// What an entry `in_at` seconds into `b` costs, 0 within the median share, 1 at the 95th, 3 at the cap.
pub fn in_cost(b: &Aura, in_at: f64) -> f32 {
    if b.length <= 0.0 {
        return 0.0;
    }
    let s = in_at / b.length;
    let c = if s <= IN_MEDIAN {
        0.0
    } else if s <= IN_LATE {
        (s - IN_MEDIAN) / (IN_LATE - IN_MEDIAN)
    } else {
        1.0 + 2.0 * (s - IN_LATE) / (IN_MOST - IN_LATE)
    };
    c as f32
}

/// Whether `b` may come in `in_at` seconds in: never past [`IN_MOST`] of it.
pub fn in_ok(b: &Aura, in_at: f64) -> bool {
    b.length <= 0.0 || in_at <= b.length * IN_MOST + 1e-6
}

/// The earliest A may start going out: [`LEAD`] past where it is, and after it played [`PLAYED_LEAST`] of
/// what was left of it when it came in; never so late a `bars`-bar window no longer fits.
pub fn earliest_out(a: &Aura, played: Played, bars: f64) -> f64 {
    let least = played.entered + played.least() * (a.length - played.entered).max(0.0);
    let room = (a.length - bars.max(1.0) * a.bar).max(0.0);
    (played.now + LEAD).max(least).min(room.max(played.now))
}

/// The next musical line at or after `t` in `a`: a phrase's start or end, else an 8-bar line of a heard grid,
/// else a bar, else `t` itself.
pub fn next_line(a: &Aura, t: f64) -> f64 {
    let phrase = a.phrases.iter().map(|p| p.start).filter(|&s| s >= t - 1e-3).reduce(f64::min);
    if let Some(s) = phrase {
        return s;
    }
    if a.bar > 0.0 && a.grid {
        let line = a.bar * 8.0;
        let at = a.first + ((t - a.first) / line).ceil().max(0.0) * line;
        if at + a.bar <= a.length {
            return at;
        }
        return a.first + ((t - a.first) / a.bar).ceil().max(0.0) * a.bar;
    }
    t
}

/// Whether a cut's window, ending at `end` seconds into `a`, ends on a section line A's form knows: a cut
/// only lands where a section ends, never on a guessed bar.
pub fn on_section_end(a: &Aura, end: f64) -> bool {
    let near = (a.bar * 0.5).max(0.25);
    a.phrases.iter().any(|p| p.start > 0.0 && (p.start - end).abs() <= near) || (a.length - end).abs() <= near
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::flow::{Bar, Edge};

    /// A song with no profile heard: 120 bpm guessed, no grid, no phrases, as `flow_log_0426` had them.
    pub(crate) fn bare(length: f64) -> Aura {
        Aura {
            bpm: 120.0,
            grid: false,
            confidence: 0.0,
            key: None,
            bar: 2.0,
            meter: 4,
            first: 0.0,
            length,
            bars: vec![Bar { energy: 0.0, bass: 0.0, bright: 0.0, vocal: 0.0 }; 4],
            phrases: Vec::new(),
            lufs: None,
            intro: Edge::Beat,
            outro: Edge::Beat,
            genre: None,
            stems: false,
        }
    }

    #[test]
    fn ores_mikres_never_comes_in_at_2_53() {
        // The log's drop cut brought B in at 173 s of 269 s; real DJs' entries stop at 35%, 94 s.
        let b = bare(269.0);
        assert!(!in_ok(&b, 173.0));
        assert!(in_ok(&b, 24.0) && in_ok(&b, 0.0));
        assert!(in_cost(&b, 0.0) == 0.0 && in_cost(&b, 44.0) > 0.0 && in_cost(&b, 90.0) > in_cost(&b, 44.0));
    }

    #[test]
    fn a_song_plays_most_of_itself_before_it_goes() {
        let a = bare(269.0);
        // Came in at 71 s, planned at 73 s: not out before 71 + 0.65 x 198 = 200 s.
        let e = earliest_out(&a, Played { entered: 71.0, now: 73.0, setting: 2 }, 4.0);
        assert!(e >= 199.0, "{e}");
        // From its start, planned at once: past 65% of it.
        assert!(earliest_out(&a, Played::default(), 4.0) >= 174.0);
        // Radio plays more of it than a club does.
        let radio = earliest_out(&a, Played { entered: 0.0, now: 0.0, setting: 0 }, 4.0);
        let club = earliest_out(&a, Played { entered: 0.0, now: 0.0, setting: 2 }, 4.0);
        assert!(radio > club && radio >= 0.84 * 269.0 - 1e-6);
    }

    #[test]
    fn a_plan_made_past_its_out_point_starts_ahead_of_where_a_is() {
        // Planned at 207 s with A 3:01 already gone by: the mix starts LEAD on, not at once.
        let a = bare(269.0);
        let e = earliest_out(&a, Played { entered: 174.0, now: 207.0, setting: 2 }, 4.0);
        assert!(e >= 213.0 - 1e-9, "{e}");
        // Near the end only what fits is left, never behind where A is.
        let e = earliest_out(&a, Played { entered: 0.0, now: 265.0, setting: 0 }, 4.0);
        assert!(e >= 265.0);
    }

    #[test]
    fn cuts_land_only_on_section_ends_a_form_knows() {
        let a = bare(269.0);
        assert!(!on_section_end(&a, 148.0));
        assert!(on_section_end(&a, 269.0));
        let mut b = bare(200.0);
        b.phrases = vec![djsugar_engine::phrases::Phrase {
            start: 150.0,
            kind: djsugar_engine::phrases::PhraseKind::Outro,
            energy: 0,
        }];
        assert!(on_section_end(&b, 150.5) && !on_section_end(&b, 140.0));
        assert_eq!(next_line(&b, 120.0), 150.0);
        assert_eq!(next_line(&a, 120.3), 120.3);
    }
}
