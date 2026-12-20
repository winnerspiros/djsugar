//! How far what eases on screen moves in a frame. Under test it moves by a set step a frame, so a test that
//! counts frames sees the same motion on a quick machine and a slow one.

use std::time::Instant;

/// The step a frame moves by under test: one frame of a 60 Hz screen.
#[cfg(test)]
pub const STEP: f32 = 1.0 / 60.0;

#[cfg(test)]
thread_local! {
    static REAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static NOW: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// The time timers and a finger's speed are read against. Under test it stands still but for each frame painted
/// and what the test lets pass, so a slow runner sees the same fades, holds and flicks as a quick one.
pub fn now() -> Instant {
    #[cfg(test)]
    if !REAL.get() {
        return NOW.get().unwrap_or_else(|| {
            let now = Instant::now();
            NOW.set(Some(now));
            now
        });
    }
    Instant::now()
}

/// How long ago `at` was on [`now`].
pub fn elapsed(at: Instant) -> std::time::Duration {
    now().saturating_duration_since(at)
}

/// A frame is painted: under test the clock moves on by [`STEP`].
pub fn frame() {
    #[cfg(test)]
    pass(std::time::Duration::from_secs_f32(STEP));
}

/// Lets `d` pass on [`now`]: on the wall clock by sleeping, under test at once.
pub fn pass(d: std::time::Duration) {
    #[cfg(test)]
    if !REAL.get() {
        NOW.set(Some(now() + d));
        return;
    }
    std::thread::sleep(d);
}

/// Seconds since `last`, at most `most`. Under test it is [`STEP`] unless the test asked for the wall clock.
pub fn since(last: Instant, most: f32) -> f32 {
    #[cfg(test)]
    if !REAL.get() {
        return STEP.min(most);
    }
    last.elapsed().as_secs_f32().min(most)
}

/// For a test that truly measures time: frames on this thread move by the wall clock again.
#[cfg(test)]
pub fn real() {
    REAL.set(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_under_test_moves_by_the_step_however_long_it_took() {
        let long_ago = Instant::now() - std::time::Duration::from_secs(1);
        assert_eq!(since(long_ago, 0.05), STEP);
        assert_eq!(since(Instant::now(), 0.05), STEP, "a frame drawn at once still moves");
        real();
        assert_eq!(since(long_ago, 0.05), 0.05, "on the wall clock a long frame is held to the most");
    }

    #[test]
    fn the_test_clock_moves_only_by_frames_and_what_is_let_pass() {
        let at = now();
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert_eq!(elapsed(at), std::time::Duration::ZERO, "a slow runner's sleep does not count");
        frame();
        pass(std::time::Duration::from_millis(100));
        assert_eq!(elapsed(at), std::time::Duration::from_secs_f32(STEP) + std::time::Duration::from_millis(100));
    }
}
