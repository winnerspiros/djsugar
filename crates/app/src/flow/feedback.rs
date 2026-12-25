//! The listener's word on the last transition, a thumb up or down, kept for the transition AI's bandit, and
//! the Flow status line the player shows under its chip.

use std::sync::Mutex;

/// Thumbs given and not yet taken by the bandit, newest last; each -1 down to 1 up.
static GIVEN: Mutex<Vec<f32>> = Mutex::new(Vec::new());
/// The most kept before the oldest are dropped, so a bandit that never takes them holds little.
const KEPT: usize = 64;

/// The listener's reward for the last transition, -1 (thumb down) to 1 (thumb up).
pub fn flow_feedback(reward: f32) {
    let r = if reward.is_finite() { reward.clamp(-1.0, 1.0) } else { 0.0 };
    let mut g = GIVEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if g.len() >= KEPT {
        g.remove(0);
    }
    g.push(r);
    crate::log::note(&format!("flow: feedback {r:+.1} on the last transition"));
}

/// Every reward given since last taken, oldest first, for the bandit to learn from.
pub fn take() -> Vec<f32> {
    std::mem::take(&mut *GIVEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

/// The status line under the chip: the next song, how it comes in, and when on the playing song's clock.
pub fn status(next: &str, technique: &str, at_secs: f64) -> String {
    let s = at_secs.max(0.0) as u64;
    format!("next: {next} - {technique} at {}:{:02}", s / 60, s % 60)
}

/// What a deck about to be mixed in still lacks of being fully ready.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ready {
    pub decoded: bool,
    pub grid: bool,
    pub key: bool,
    pub stems: bool,
    pub lyrics: bool,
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
        ];
        parts.iter().filter(|(have, _)| !have).map(|(_, n)| *n).collect()
    }
}

/// Songs got fully ready ahead of the one playing.
pub const DEPTH: usize = 3;

/// The songs to get ready next, in order: the planner's hints first, then the line, each once, at most
/// [`DEPTH`]. Mobile data is no reason to wait: the owner wants songs got on any network.
pub fn queue(hints: &[usize], line: &[usize]) -> Vec<usize> {
    let mut v: Vec<usize> = Vec::with_capacity(DEPTH);
    for &i in hints.iter().chain(line) {
        if v.len() == DEPTH {
            break;
        }
        if !v.contains(&i) {
            v.push(i);
        }
    }
    v
}

/// Whether heavy analysis (stems, grid) may run now on the background cores: not while the phone is hot
/// or its battery low and not charging.
pub fn may_analyse(hot: bool, battery: Option<f32>, charging: bool) -> bool {
    !hot && (charging || battery.is_none_or(|b| b > 0.15))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_takes_hints_first_without_repeats() {
        assert_eq!(queue(&[7, 3], &[3, 4, 5]), vec![7, 3, 4]);
        assert_eq!(queue(&[], &[1]), vec![1]);
    }

    #[test]
    fn status_and_missing_read_well() {
        assert_eq!(status("Song", "long blend", 161.4), "next: Song - long blend at 2:41");
        let r = Ready { decoded: true, key: true, ..Ready::default() };
        assert_eq!(r.missing(), vec!["beat grid", "stems", "timed lyrics"]);
        assert!(!may_analyse(true, None, true) && may_analyse(false, Some(0.1), true));
    }

    #[test]
    fn feedback_is_clamped_and_taken_once() {
        take();
        flow_feedback(3.0);
        flow_feedback(-1.0);
        assert_eq!(take(), vec![1.0, -1.0]);
        assert!(take().is_empty());
    }
}
