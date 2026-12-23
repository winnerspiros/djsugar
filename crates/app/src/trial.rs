//! A timed run on a test phone with no one at it (Firebase Test Lab's game loop): the activity, started for the loop,
//! leaves a mark in the app's folder; the app then keeps its log, plays the first song found on the phone, and notes
//! how long that took to be heard and what a search costs. The activity ends the run and hands the log back.

use std::time::{Duration, Instant};

/// The mark's name, beside the log.
#[cfg(target_os = "android")]
const MARK: &str = "loop";

/// How long the library is given to find a song put on the phone before a built-in one is played.
const FIND_FOR: Duration = Duration::from_secs(25);
/// The run waits this long after the app starts before asking for a song: the launch's own work settles first.
const SETTLE: Duration = Duration::from_secs(6);
/// After the song is heard, the DJ view is shown this much later, so both views' frames are counted.
const DJ_AFTER: Duration = Duration::from_secs(60);
/// The glass run (scenario 4) keeps the Library this long from the start, for 30 of its 10 s frame counts, then
/// shows the song's video, and the decks at `GLASS_DJ`.
const GLASS_FOR: Duration = Duration::from_secs(320);
const GLASS_DJ: Duration = Duration::from_secs(400);
/// The scenario whose stretches are the glass run's.
const GLASS: u8 = 4;

/// Whether this launch is a test loop's.
pub fn marked() -> bool {
    #[cfg(target_os = "android")]
    {
        crate::android::app().and_then(|a| a.external_data_path()).is_some_and(|d| d.join(MARK).is_file())
    }
    #[cfg(not(target_os = "android"))]
    {
        std::env::var_os("DJSUGAR_LOOP").is_some()
    }
}

/// The scenario the loop was started with, written in the mark (1 when it says none).
pub fn scenario() -> u8 {
    #[cfg(target_os = "android")]
    let said = crate::android::app()
        .and_then(|a| a.external_data_path())
        .and_then(|d| std::fs::read_to_string(d.join(MARK)).ok());
    #[cfg(not(target_os = "android"))]
    let said = std::env::var("DJSUGAR_LOOP").ok();
    said.and_then(|s| s.trim().parse().ok()).unwrap_or(1)
}

/// What the run has done so far.
#[derive(Debug)]
pub struct Trial {
    began: Instant,
    /// The deck and when the song was asked of it.
    asked: Option<(usize, Instant)>,
    heard: Option<Instant>,
    searched: bool,
    shown_dj: bool,
    /// The glass run's, and whether its video was shown.
    glass: bool,
    shown_video: bool,
}

/// The next thing the run does, worked out from where it stands.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Wait,
    /// Plays the library's song at this index; `found` is whether it was a file on the phone.
    Play(usize, bool),
    /// The song is heard: this long after it was asked for.
    Heard(Duration),
    Search,
    /// The song is played again with its video over the whole Library.
    Video,
    ShowDj,
}

impl Trial {
    pub fn new(now: Instant, scenario: u8) -> Self {
        let glass = scenario == GLASS;
        Self { began: now, asked: None, heard: None, searched: false, shown_dj: false, glass, shown_video: false }
    }

    /// The step due at `now`, given the index of the first song on the phone (if any), the number of songs, and
    /// whether the asked deck is sounding.
    pub fn step(&mut self, now: Instant, found: Option<usize>, songs: usize, sounding: impl Fn(usize) -> bool) -> Step {
        let since = now.saturating_duration_since(self.began);
        let Some((deck, at)) = self.asked else {
            if since < SETTLE {
                return Step::Wait;
            }
            return match found {
                Some(i) => Step::Play(i, true),
                None if since >= FIND_FOR && songs > 0 => Step::Play(0, false),
                None => Step::Wait,
            };
        };
        let Some(heard) = self.heard else {
            if sounding(deck) {
                self.heard = Some(now);
                return Step::Heard(now.saturating_duration_since(at));
            }
            return Step::Wait;
        };
        if !self.searched {
            self.searched = true;
            return Step::Search;
        }
        if self.glass && !self.shown_video && since >= GLASS_FOR {
            self.shown_video = true;
            return Step::Video;
        }
        let dj = if self.glass { since >= GLASS_DJ } else { now.saturating_duration_since(heard) >= DJ_AFTER };
        if !self.shown_dj && dj {
            self.shown_dj = true;
            return Step::ShowDj;
        }
        Step::Wait
    }

    /// Notes that a song was asked of `deck` at `now`.
    pub fn asked(&mut self, deck: usize, now: Instant) {
        self.asked = Some((deck, now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_the_song_found_then_times_it_then_searches_then_shows_the_decks() {
        let t0 = Instant::now();
        let mut t = Trial::new(t0, 1);
        assert_eq!(t.step(t0 + Duration::from_secs(1), Some(3), 10, |_| false), Step::Wait);
        assert_eq!(t.step(t0 + SETTLE, Some(3), 10, |_| false), Step::Play(3, true));
        t.asked(1, t0 + SETTLE);
        assert_eq!(t.step(t0 + SETTLE + Duration::from_secs(1), Some(3), 10, |_| false), Step::Wait);
        let heard = t0 + SETTLE + Duration::from_millis(1500);
        assert_eq!(t.step(heard, Some(3), 10, |d| d == 1), Step::Heard(Duration::from_millis(1500)));
        assert_eq!(t.step(heard, Some(3), 10, |_| true), Step::Search);
        assert_eq!(t.step(heard + Duration::from_secs(1), Some(3), 10, |_| true), Step::Wait);
        assert_eq!(t.step(heard + DJ_AFTER, Some(3), 10, |_| true), Step::ShowDj);
        assert_eq!(t.step(heard + DJ_AFTER * 2, Some(3), 10, |_| true), Step::Wait);
    }

    #[test]
    fn the_glass_run_keeps_the_library_then_shows_the_video_then_the_decks() {
        let t0 = Instant::now();
        let mut t = Trial::new(t0, GLASS);
        assert_eq!(t.step(t0 + SETTLE, Some(0), 1, |_| false), Step::Play(0, true));
        t.asked(0, t0 + SETTLE);
        assert_eq!(t.step(t0 + SETTLE, Some(0), 1, |_| true), Step::Heard(Duration::ZERO));
        assert_eq!(t.step(t0 + SETTLE, Some(0), 1, |_| true), Step::Search);
        assert_eq!(t.step(t0 + SETTLE + DJ_AFTER, Some(0), 1, |_| true), Step::Wait);
        assert_eq!(t.step(t0 + GLASS_FOR, Some(0), 1, |_| true), Step::Video);
        assert_eq!(t.step(t0 + GLASS_FOR, Some(0), 1, |_| true), Step::Wait);
        assert_eq!(t.step(t0 + GLASS_DJ, Some(0), 1, |_| true), Step::ShowDj);
    }

    #[test]
    fn plays_a_built_in_song_when_none_is_found_in_time() {
        let t0 = Instant::now();
        let mut t = Trial::new(t0, 1);
        assert_eq!(t.step(t0 + SETTLE, None, 4, |_| false), Step::Wait);
        assert_eq!(t.step(t0 + FIND_FOR, None, 4, |_| false), Step::Play(0, false));
        let mut empty = Trial::new(t0, 1);
        assert_eq!(empty.step(t0 + FIND_FOR, None, 0, |_| false), Step::Wait);
    }
}
