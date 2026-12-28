//! The listener's word on the last transition, a thumb up or down, kept for the transition AI's bandit, and
//! the Flow status line the player shows under its chip.

use std::sync::Mutex;

/// Thumbs given and not yet taken by the bandit, newest last; each -1 down to 1 up.
static GIVEN: Mutex<Vec<f32>> = Mutex::new(Vec::new());
/// The most kept before the oldest are dropped, so a bandit that never takes them holds little.
const KEPT: usize = 64;

/// The listener's reward for the last transition, -3 (thumb held down) to 3 (held up): a thumb held longer
/// is taken as that many thumbs, so the learners weigh it so. One word a mix: the same again is let be.
pub fn flow_feedback(reward: f32) {
    use super::taste::Word;
    let r = if reward.is_finite() { reward.clamp(-3.0, 3.0).round() } else { 0.0 };
    let word = if r == 0.0 { Word::NoMix } else { super::taste::with(true, |t| t.thumb(r, super::taste::now())) };
    let on = match word {
        Word::Same => return,
        Word::Changed => "in place of the word before on that mix",
        Word::Learnt => "learnt for that mix in such pairs",
        Word::NoMix => "no Flow mix to learn it on",
    };
    let mut g = GIVEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for _ in 0..(r.abs() as usize).max(1) {
        if g.len() >= KEPT {
            g.remove(0);
        }
        g.push(r.signum() * f32::from(r != 0.0));
    }
    drop(g);
    if r != 0.0 {
        super::journal::outcome(&super::Outcome::Thumbs(r > 0.0));
    }
    crate::log::note(&format!("flow: feedback {r:+.1} on the last transition, {on}"));
}

/// Every reward given since last taken, oldest first, for the bandit to learn from.
pub fn take() -> Vec<f32> {
    std::mem::take(&mut *GIVEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// The status line under the chip: the next song, how it comes in, and how long until; `short` leaves the song
/// out for a narrow screen. Once the mix is under way it says so.
pub fn status(next: &str, technique: &str, left_secs: f64, short: bool) -> String {
    if left_secs <= 0.0 {
        return if short { format!("{technique} now") } else { format!("mixing into {next} - {technique}") };
    }
    let s = left_secs.ceil() as u64;
    let when = format!("in {}:{:02}", s / 60, s % 60);
    if short { format!("{technique} {when}") } else { format!("next: {next} - {technique} {when}") }
}

/// What a deck about to be mixed in still lacks of being fully ready.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ready {
    pub decoded: bool,
    pub grid: bool,
    pub key: bool,
    pub stems: bool,
    pub lyrics: bool,
    /// Sections and sung bars read, and Flow's profile of the song (genre, mood) come.
    pub structure: bool,
    pub perception: bool,
}

impl Ready {
    /// The parts missing, by name, for the log; empty when all are there.
    pub fn missing(&self) -> Vec<&'static str> {
        let parts = [
            (self.decoded, "audio"),
            (self.grid, "beat grid"),
            (self.key, "key"),
            (self.stems, "stems"),
            (self.lyrics, "timed lyrics"),
            (self.structure, "structure"),
            (self.perception, "perception"),
        ];
        parts.iter().filter(|(have, _)| !have).map(|(_, n)| *n).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_and_missing_read_well() {
        assert_eq!(status("Song", "long blend", 41.2, false), "next: Song - long blend in 0:42");
        assert_eq!(status("Song", "drop cut", 0.0, true), "drop cut now");
        let r = Ready { decoded: true, key: true, ..Ready::default() };
        assert_eq!(r.missing(), vec!["beat grid", "stems", "timed lyrics", "structure", "perception"]);
    }

    #[test]
    fn feedback_is_clamped_and_taken_once() {
        take();
        flow_feedback(9.0);
        flow_feedback(-1.0);
        flow_feedback(-2.0);
        assert_eq!(take(), vec![1.0, 1.0, 1.0, -1.0, -1.0, -1.0], "a held thumb counts as up to three");
        assert!(take().is_empty());
    }
}
