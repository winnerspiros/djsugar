//! What an output stream does off its callback, decided here apart from any platform: how late its sound is
//! heard from a timestamp, when a lost stream is reopened and when its path is given up, and when an idle
//! low-latency stream is paused to save power. Our own after Oboe's AudioStream::calculateLatencyMillis and its
//! disconnect handling; the idle pause is ours.

use std::time::{Duration, Instant};

/// How far behind what is written the speaker is, in frames, from a timestamp saying `heard_frame` was heard at
/// `heard_ns`, `written` frames written and the clock now at `now_ns`. None for a timestamp that cannot be right:
/// from the future, too old, or past what was written.
pub(crate) fn frames_ahead(written: i64, heard_frame: i64, heard_ns: i64, now_ns: i64, rate: f64) -> Option<f64> {
    let age = now_ns - heard_ns;
    // A stale timestamp (the stream paused or the path rerouting) says nothing about now.
    if heard_frame < 0 || !(0..=1_000_000_000).contains(&age) || heard_frame > written {
        return None;
    }
    let now_heard = heard_frame as f64 + age as f64 * 1e-9 * rate;
    Some((written as f64 - now_heard).max(0.0))
}

/// What to do with a stream that was lost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reopen {
    /// At once: a route change wants the new device now.
    Now,
    /// After this long: it was lost again straight after reopening.
    After(Duration),
    /// Not on this path again: it keeps dying, so the next path is taken for the rest of the session.
    GiveUp,
}

/// Losses this close together are one path failing, not the world changing around it.
const BURST: Duration = Duration::from_secs(10);
const GIVE_UP_AFTER: usize = 4;

pub(crate) struct Restarts {
    losses: [Option<Instant>; GIVE_UP_AFTER],
    next: usize,
}

impl Restarts {
    pub(crate) const fn new() -> Self {
        Restarts { losses: [None; GIVE_UP_AFTER], next: 0 }
    }

    pub(crate) fn lost(&mut self, now: Instant) -> Reopen {
        self.losses[self.next] = Some(now);
        self.next = (self.next + 1) % GIVE_UP_AFTER;
        let recent = self.losses.iter().flatten().filter(|&&t| now.duration_since(t) < BURST).count();
        match recent {
            0 | 1 => Reopen::Now,
            n if n >= GIVE_UP_AFTER => Reopen::GiveUp,
            n => Reopen::After(Duration::from_millis(50 << (n - 2))),
        }
    }
}

/// What to do with an output that may be idle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Idle {
    Keep,
    Pause,
    Resume,
}

/// Silent this long with nothing wanting sound, a low-latency stream is paused: kept running it holds the DSP
/// and the CPU awake for silence.
pub(crate) const IDLE: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(crate) struct Idler {
    quiet_since: Option<Instant>,
    paused: bool,
}

impl Idler {
    /// `wanted`: a deck plays, a preview or an input runs, or something was just asked of the sound.
    /// `silent`: the stream's last callbacks were all silence.
    pub(crate) fn tick(&mut self, now: Instant, wanted: bool, silent: bool) -> Idle {
        if wanted {
            self.quiet_since = None;
            return if std::mem::take(&mut self.paused) { Idle::Resume } else { Idle::Keep };
        }
        if self.paused {
            return Idle::Keep;
        }
        if !silent {
            self.quiet_since = None;
            return Idle::Keep;
        }
        if now.duration_since(*self.quiet_since.get_or_insert(now)) >= IDLE {
            self.paused = true;
            return Idle::Pause;
        }
        Idle::Keep
    }

    pub(crate) fn paused(&self) -> bool {
        self.paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latency_is_what_is_written_past_what_is_heard_now() {
        // 9600 written, 4800 heard 10 ms ago at 48 kHz: 480 more heard since, 4320 still to come.
        let ahead = frames_ahead(9600, 4800, 0, 10_000_000, 48_000.0).unwrap();
        assert!((ahead - 4320.0).abs() < 1e-6);
        assert_eq!(frames_ahead(9600, 4800, 20, 10, 48_000.0), None);
        assert_eq!(frames_ahead(9600, 4800, 0, 2_000_000_000, 48_000.0), None);
        assert_eq!(frames_ahead(100, 4800, 0, 10, 48_000.0), None);
        assert_eq!(frames_ahead(4800, 4800, 0, 500_000_000, 48_000.0), Some(0.0));
    }

    #[test]
    fn a_loss_reopens_at_once_and_a_path_that_keeps_dying_is_given_up() {
        let t = Instant::now();
        let mut r = Restarts::new();
        assert_eq!(r.lost(t), Reopen::Now);
        assert_eq!(r.lost(t + Duration::from_secs(60)), Reopen::Now);
        assert_eq!(r.lost(t + Duration::from_secs(61)), Reopen::After(Duration::from_millis(50)));
        assert_eq!(r.lost(t + Duration::from_secs(62)), Reopen::After(Duration::from_millis(100)));
        assert_eq!(r.lost(t + Duration::from_secs(63)), Reopen::GiveUp);
        let mut r = Restarts::new();
        for i in 0..10 {
            assert_eq!(r.lost(t + Duration::from_secs(30 * i)), Reopen::Now);
        }
    }

    #[test]
    fn silence_with_nothing_wanted_pauses_and_anything_wanted_resumes_at_once() {
        let t = Instant::now();
        let mut i = Idler::default();
        assert_eq!(i.tick(t, false, true), Idle::Keep);
        assert_eq!(i.tick(t + IDLE / 2, false, false), Idle::Keep);
        assert_eq!(i.tick(t + IDLE, false, true), Idle::Keep);
        assert_eq!(i.tick(t + IDLE * 2, false, true), Idle::Pause);
        assert!(i.paused());
        assert_eq!(i.tick(t + IDLE * 3, false, true), Idle::Keep);
        assert_eq!(i.tick(t + IDLE * 3, true, true), Idle::Resume);
        assert_eq!(i.tick(t + IDLE * 3, true, true), Idle::Keep);
        assert!(!i.paused());
    }
}
