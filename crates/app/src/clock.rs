//! How far what eases on screen moves in a frame. Under test it moves by a set step a frame, so a test that
//! counts frames sees the same motion on a quick machine and a slow one.

use std::time::Instant;

/// The step a frame moves by under test: one frame of a 60 Hz screen.
#[cfg(test)]
pub const STEP: f32 = 1.0 / 60.0;

#[cfg(test)]
thread_local! {
    static REAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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
}
