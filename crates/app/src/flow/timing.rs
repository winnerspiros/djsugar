//! Where a song may come in and how long it plays, as real DJs do it: from Raveform's 22,818 transitions of
//! real mixes, B came in a median 10% into A (90% by 22%, 99% by 35%) and a song played 90% of its span (5th
//! percentile 73%, 1st 65%). Radio, wedding and Greek nights play pop and laiko near whole, so these hold.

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
/// The shortest blend, in seconds: under it the songs are heard together for a moment and it plays as a cut.
pub const BLEND_LEAST: f64 = 8.0;
/// The fewest bars a blend runs: four bars at 97 BPM were 10 s, heard as a cut; a club EQ blend runs 8-16.
pub const BLEND_BARS: f64 = 8.0;

/// A blend's least bars for a song `bar` seconds long: [`BLEND_BARS`], more when they run under [`BLEND_LEAST`].
pub fn blend_least(bar: f64) -> f64 {
    (BLEND_LEAST / bar.max(1e-3) - 1e-6).ceil().max(BLEND_BARS)
}

/// Where A is and where it came in, in its seconds, as the plan is made; Default for a song from its start.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Played {
    pub entered: f64,
    pub now: f64,
    /// Index into [`SETTINGS`]; 0 radio.
    pub setting: u8,
    /// The end of the chorus or drop of A the arc leaves on ([`exit_hook`]), in s; 0 without one.
    pub hook: f64,
}

/// The least share a song's form may let it go at: real DJs' 1st percentile; a chorus ending earlier is passed.
pub const HOOK_LEAST: f64 = PLAYED_LEAST;
/// The most share a chorus end chosen by the arc may lie at: later, a DJ has stayed past the song's hook.
pub const HOOK_MOST: f64 = 0.85;

/// The chorus end A goes out after, of those after `entered` within 65-85% of what is left: the first when the
/// set's arc lifts (a build keeps moving), else the last. 0 for none: the share floor holds.
pub fn exit_hook(hooks: &[f64], entered: f64, length: f64, lift: bool) -> f64 {
    let span = (length - entered).max(1e-3);
    let fits = |t: &f64| (HOOK_LEAST..=HOOK_MOST).contains(&((*t - entered) / span));
    let mut ends = hooks.iter().copied().filter(|&t| t > entered && fits(&t));
    if lift { ends.next() } else { ends.next_back() }.unwrap_or(0.0)
}

/// The earliest a planned mix may leave A however its form or analysis reads: [`PLAYED_LEAST`] of what was left
/// of it when it came in, else just ahead of where it is when that is gone by.
pub fn floor_out(a: &Aura, played: Played) -> f64 {
    (played.entered + PLAYED_LEAST * (a.length - played.entered).max(0.0)).max(played.now + LEAD)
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

/// The earliest A may start going out: [`LEAD`] past where it is, after its second chorus or else after it
/// played [`PLAYED_LEAST`] of what was left of it when it came in; never so late a `bars`-bar window no longer fits.
pub fn earliest_out(a: &Aura, played: Played, bars: f64) -> f64 {
    let least = played.entered + played.least() * (a.length - played.entered).max(0.0);
    // After the chorus the arc chose, as a DJ leaves a song: before the setting's share, never under the floor.
    let hook = played.hook.max(played.entered + HOOK_LEAST * (a.length - played.entered).max(0.0));
    let least = if played.hook > 0.0 { least.min(hook) } else { least };
    let room = (a.heard_end() - bars.max(1.0) * a.bar).max(0.0);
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

/// B's bar over A's, at the window's speeds, within this of 1: the two are tempo-matched and their beats may
/// overlap in phase. Further apart (past the 8% beat-match gap they are left at their own tempos) none overlap.
pub const MATCHED: f64 = 0.02;
/// Bars past A's bar line (a quarter beat) a mix may start and still take it, B that far in; later, B waits for
/// the next line: its downbeat is not skipped.
pub const LINE_LATE: f64 = 0.0625;
/// Seconds before B's heard start a downbeat still counts as heard: an onset rises just before it is measured.
const HEARD_EARLY: f64 = 0.05;
/// Bars short of a downbeat a position still counts as on it (the grid's own rounding).
const ON_LINE: f64 = 0.02;

/// How a mix's start was timed: deck `to` from `at` seconds of its own as deck `from` plays `lead` of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Start {
    pub to: usize,
    pub from: usize,
    pub lead: f64,
    pub at: f64,
}

/// B's first downbeat at or after both its entry `in_at` and its heard start `heard` (s), as `index` (s to bars)
/// and `time` (bars to s) count B's bars: the beat a cut or a swap across a tempo gap lands on A's bar line.
pub fn heard_downbeat(in_at: f64, heard: f64, index: impl Fn(f64) -> f64, time: impl Fn(f64) -> f64) -> f64 {
    let from = in_at.max(heard - HEARD_EARLY);
    time((index(from) - ON_LINE).ceil())
}

/// A's bar line a mix begun at bar `now` (fractional, A's count) starts on: the one just passed if it is
/// under [`LINE_LATE`] bars back (the engine starts B as far in), else the next; `time` gives its seconds.
pub fn bar_line(now: f64, time: impl Fn(f64) -> f64) -> f64 {
    let k = now.floor();
    time(if now - k > LINE_LATE { k + 1.0 } else { k })
}

/// The beat of a grid (its first beat and beat, s) nearest `t`.
pub fn on_beat(t: f64, (first, beat): (f64, f64)) -> f64 {
    if beat <= 0.0 { t } else { first + ((t - first) / beat).round() * beat }
}

/// How far `t` is into its beat of a grid (its first beat and beat, s), 0 to 1.
pub fn beat_frac(t: f64, (first, beat): (f64, f64)) -> f64 {
    if beat <= 0.0 {
        return 0.0;
    }
    let x = (t - first) / beat;
    x - x.floor()
}

/// Tempos apart: B's start (its seconds, on its grid `gb`) and A's second it starts at, so where B is first heard
/// (`heard` gives that second of B's for a start, as the engine's lanes count B's bars) the two grids are in the
/// same phase at A's grid beat `land` (`a_beat` s). B's seconds go to A's at the window's `rate`.
pub fn apart_start(
    first: f64,
    heard: impl Fn(f64) -> f64,
    gb: (f64, f64),
    rate: [f64; 2],
    a_beat: f64,
    land: f64,
) -> (f64, f64) {
    let start = on_beat(first, gb);
    let at = heard(start);
    let in_a = |s: f64| crate::flow::window_bar(s, rate);
    // B's time to its next beat there, in A's seconds; A is put as far before its own beat (mod A's beat).
    let frac = beat_frac(at + 1e-9, gb);
    let to_next = if frac > 1e-6 { in_a((1.0 - frac) * gb.1) } else { 0.0 };
    let before = if a_beat > 0.0 { to_next.rem_euclid(a_beat) } else { 0.0 };
    (start, land - before - in_a(at - start))
}

/// B's start moved `early` of its seconds in so A's window starts on A's `line`, put on B's next whole beat; the
/// second of A's B then starts at moves by as much, so where B is heard on A's bar is kept.
pub fn early_start(start: f64, early: f64, line: f64, (first, beat): (f64, f64), rate: [f64; 2]) -> (f64, f64) {
    let t = start + early;
    let s = if beat <= 0.0 { t } else { first + ((t - first) / beat - 1e-9).ceil() * beat };
    (s, line + crate::flow::window_bar(s - t, rate))
}

/// The line among `lines` nearest B's `start`, if within `reach` seconds of it.
pub fn b_line(start: f64, lines: &[f64], reach: f64) -> Option<f64> {
    let near =
        lines.iter().copied().filter(|l| *l >= 0.0).min_by(|a, b| (a - start).abs().total_cmp(&(b - start).abs()))?;
    ((near - start).abs() <= reach).then_some(near)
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
        let e = earliest_out(&a, Played { entered: 71.0, now: 73.0, setting: 2, hook: 0.0 }, 4.0);
        assert!(e >= 199.0, "{e}");
        // From its start, planned at once: past 65% of it.
        assert!(earliest_out(&a, Played::default(), 4.0) >= 174.0);
        // Radio plays more of it than a club does.
        let radio = earliest_out(&a, Played { entered: 0.0, now: 0.0, setting: 0, hook: 0.0 }, 4.0);
        let club = earliest_out(&a, Played { entered: 0.0, now: 0.0, setting: 2, hook: 0.0 }, 4.0);
        assert!(radio > club && radio >= 0.84 * 269.0 - 1e-6);
    }

    #[test]
    fn a_plan_made_past_its_out_point_starts_ahead_of_where_a_is() {
        // Planned at 207 s with A 3:01 already gone by: the mix starts LEAD on, not at once.
        let a = bare(269.0);
        let e = earliest_out(&a, Played { entered: 174.0, now: 207.0, setting: 2, hook: 0.0 }, 4.0);
        assert!(e >= 213.0 - 1e-9, "{e}");
        // Near the end only what fits is left, never behind where A is.
        let e = earliest_out(&a, Played { entered: 0.0, now: 265.0, setting: 0, hook: 0.0 }, 4.0);
        assert!(e >= 265.0);
        // A chorus ending at 75% lets a song go there, before the radio share; at 30%, at the 65% floor.
        let hook = |hook: f64| earliest_out(&a, Played { entered: 0.0, now: 0.0, setting: 0, hook }, 4.0) / a.length;
        assert!((hook(0.75 * a.length) - 0.75).abs() < 1e-6, "{}", hook(0.75 * a.length));
        assert!((hook(0.3 * a.length) - HOOK_LEAST).abs() < 1e-6);
    }

    #[test]
    fn the_arc_picks_the_first_chorus_to_build_and_the_second_to_hold() {
        // Choruses end at 30%, 50%, 68% and 80% of a 200 s song; a build leaves after the first in 65-85%.
        let hooks = [60.0, 100.0, 136.0, 160.0];
        assert_eq!(exit_hook(&hooks, 0.0, 200.0, true), 136.0);
        assert_eq!(exit_hook(&hooks, 0.0, 200.0, false), 160.0);
        // Past 85% or under 65% is passed over: the share floor holds instead.
        assert_eq!(exit_hook(&[100.0, 180.0], 0.0, 200.0, false), 0.0);
        assert_eq!(exit_hook(&[40.0, 60.0], 0.0, 200.0, true), 0.0);
        assert_eq!(exit_hook(&[], 0.0, 200.0, true), 0.0);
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

    #[test]
    fn a_cut_lands_b_first_heard_downbeat_on_a_bar_line() {
        // B at 100 bpm (2.4 s bars from 0.3 s), its sound starting 4.0 s in; entry planned at its start.
        let index = |t: f64| (t - 0.3) / 2.4;
        let time = |i: f64| 0.3 + i * 2.4;
        assert!((heard_downbeat(0.3, 4.0, index, time) - 5.1).abs() < 1e-9, "past the quiet intro");
        assert!((heard_downbeat(5.1, 0.0, index, time) - 5.1).abs() < 1e-9, "an entry on a downbeat stays");
        assert!((heard_downbeat(5.15, 0.0, index, time) - 7.5).abs() < 1e-9, "never a beat before the entry");
        assert!((heard_downbeat(0.3, 5.12, index, time) - 5.1).abs() < 1e-9, "an onset just after the line");
        // A at 128 bpm: 1.875 s bars from 0.
        let a = |i: f64| i * 1.875;
        assert!((bar_line(10.05, a) - 18.75).abs() < 1e-9, "just past a line: that line");
        assert!((bar_line(10.2, a) - 20.625).abs() < 1e-9, "well past: the next");
    }

    #[test]
    fn apart_b_is_heard_in_phase_with_a_whatever_its_downbeats_and_rate() {
        // B at 120 bpm (grid from 0.13 s), its heard downbeat 150 ms off the grid, bent 5% up; A at 104 bpm.
        let (gb, b_bar, rate) = ((0.13, 0.5), 2.0, [0.0, 0.05]);
        let ga = (0.4, 60.0 / 104.0);
        let line = on_beat(100.0, ga);
        let b_in_a = crate::flow::window_bar(b_bar, rate);
        for k in [0.0, 1.0, 2.5, 0.55, 1.2, 2.38] {
            let (start, lead) = apart_start(5.13 + 0.15, |s| s + k * b_bar, gb, rate, ga.1, line);
            assert!(beat_frac(start + 1e-9, gb) < 1e-6, "B starts on its grid");
            // Where B is first heard: k of its bars after it starts, in A's seconds.
            let heard = lead + k * b_in_a;
            let pos = start + k * b_bar;
            // Each grid's time to its next beat there, in A's seconds, the same (mod A's beat).
            let next = |t: f64, g: (f64, f64)| {
                let d = 1.0 - beat_frac(t, g);
                if d < 1e-6 || d > 1.0 - 1e-6 { 0.0 } else { d }
            };
            let (nb, na) = (next(pos, gb) * gb.1 * b_in_a / b_bar, next(heard, ga) * ga.1);
            let e = (na - nb + ga.1 / 2.0).rem_euclid(ga.1) - ga.1 / 2.0;
            assert!(e.abs() < 1e-6, "k {k}: {:.1} ms apart", e * 1000.0);
            assert!(heard <= line + 1e-9 && heard > line - ga.1, "k {k}: heard within A's beat before the line");
        }
    }

    #[test]
    fn apart_echo_out_b_starts_on_a_whole_beat_and_is_heard_where_it_was() {
        // An echo out, B at 128 bpm bent 6% down to A's 118: B started 0.78 bars further in so A stays on its line.
        let (gb, rate, line) = ((0.21, 60.0 / 128.0), [0.0, -0.06], 200.0);
        for early in [0.78 * 1.875, 1.6 * 1.875, 0.0, 3.0 * 1.875] {
            let (start, lead) = early_start(40.21 + 0.3, early, line, gb, rate);
            assert!(beat_frac(start + 1e-9, gb) < 1e-6, "B starts on a whole beat");
            assert!(
                lead >= line - 1e-9 && lead - line < crate::flow::window_bar(gb.1, rate),
                "within a beat of A's line"
            );
            // B's second at A's line is the one it had there before the snap.
            let at_line = start - (lead - line) / crate::flow::window_bar(1.0, rate);
            assert!((at_line - (40.51 + early)).abs() < 1e-9);
            // A B line within 2 bars takes the start, on A's line; none that near leaves it.
            let lines = [32.21, 41.21, 62.21];
            let bar = 4.0 * gb.1;
            match b_line(start, &lines, 2.0 * bar) {
                Some(l) => assert!(l == 41.21 && (start - l).abs() <= 2.0 * bar),
                None => assert!(lines.iter().all(|l| (start - l).abs() > 2.0 * bar)),
            }
        }
    }

    #[test]
    fn apart_b_is_in_phase_where_its_heard_bars_open_its_fader() {
        // B at 97 bpm in heard bars of 3 and 4 beats (as the engine's lanes count them), A at 120: B's next
        // beat where it is heard is on A's beat, to under 10 ms (it was 74 ms off counted in bars of B's meter).
        use crate::flow::{bar_index, bar_time};
        let gb = (0.1, 60.0 / 97.0);
        let downs: Vec<f64> = (0..40).map(|i| gb.0 + gb.1 * f64::from(7 * (i / 2) + 3 * (i % 2))).collect();
        let ga = (0.25, 0.5);
        for k in [1.0, 2.5, 3.04, 5.75] {
            let heard = |s: f64| bar_time(&downs, bar_index(&downs, s, 4.0 * gb.1) + k, 4.0 * gb.1);
            let (start, lead) = apart_start(10.0, heard, gb, [0.0, 0.0], ga.1, on_beat(60.0, ga));
            let (pos, at) = (heard(start), lead + heard(start) - start);
            let next = |t: f64, g: (f64, f64)| (1.0 - beat_frac(t + 1e-9, g)) % 1.0 * g.1;
            let e = (next(at, ga) - next(pos, gb) + ga.1 / 2.0).rem_euclid(ga.1) - ga.1 / 2.0;
            assert!(e.abs() < 0.010, "k {k}: B {:.1} ms off A's beat", e * 1000.0);
        }
    }

    #[test]
    fn a_start_is_put_on_the_beat_grids_not_the_heard_downbeats() {
        let a = (0.25, 0.5);
        assert!((on_beat(10.37, a) - 10.25).abs() < 1e-9);
        assert!((beat_frac(10.37, a) - 0.24).abs() < 1e-9);
        assert!((on_beat(7.0, (0.0, 0.0)) - 7.0).abs() < 1e-9 && beat_frac(7.0, (0.0, 0.0)) == 0.0);
    }
}
