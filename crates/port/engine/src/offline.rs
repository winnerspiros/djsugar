//! The engine on a clock it is handed: with [`enable`] called before it starts, its timer (a machine without a
//! sound device plays on one) renders only the frames [`run`] asks for and hands them back, [`CHANNELS`] samples a
//! frame: the master first, then each deck's tap (`[Master],deck_tap`) from channel 6, two a deck.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// Samples a frame in what [`run`] gives.
pub const CHANNELS: usize = crate::engine::OUTPUT_CHANNELS;

static ON: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Pump {
    /// Frames asked for and not yet rendered.
    asked: usize,
    /// Rendered frames, interleaved stereo, not yet taken.
    out: Vec<f32>,
    /// Timers running on this clock.
    timers: usize,
}

static PUMP: Mutex<Pump> = Mutex::new(Pump { asked: 0, out: Vec::new(), timers: 0 });
static MOVED: Condvar = Condvar::new();

/// Puts the engine's timer on [`run`]'s clock; call before the engine starts.
pub fn enable() {
    ON.store(true, Ordering::Relaxed);
}

/// Whether the engine runs on [`run`]'s clock.
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Renders `frames` (rounded up to whole blocks) and gives them out, [`CHANNELS`] samples a frame. While no timer
/// runs (the output resting on silence) it gives silence.
pub fn run(frames: usize) -> Vec<f32> {
    let Ok(mut p) = PUMP.lock() else { return vec![0.0; frames * CHANNELS] };
    if p.timers == 0 {
        return vec![0.0; frames * CHANNELS];
    }
    p.asked += frames;
    MOVED.notify_all();
    while p.out.len() < frames * CHANNELS {
        let (next, waited) = match MOVED.wait_timeout(p, Duration::from_secs(10)) {
            Ok(r) => r,
            Err(_) => return vec![0.0; frames * CHANNELS],
        };
        p = next;
        if waited.timed_out() || p.timers == 0 {
            let mut out = std::mem::take(&mut p.out);
            out.resize(frames * CHANNELS, 0.0);
            p.asked = 0;
            return out;
        }
    }
    let rest = p.out.split_off(frames * CHANNELS);
    std::mem::replace(&mut p.out, rest)
}

/// A timer on this clock: blocks until frames are asked for or `running` says stop; true to render a block.
pub(crate) fn wait(running: &AtomicBool) -> bool {
    let Ok(mut p) = PUMP.lock() else { return false };
    while p.asked == 0 {
        if !running.load(Ordering::Relaxed) {
            return false;
        }
        p = match MOVED.wait_timeout(p, Duration::from_millis(50)) {
            Ok((p, _)) => p,
            Err(_) => return false,
        };
    }
    true
}

/// A timer on this clock hands over a rendered block.
pub(crate) fn give(block: &[f32]) {
    if let Ok(mut p) = PUMP.lock() {
        p.out.extend_from_slice(block);
        p.asked = p.asked.saturating_sub(block.len() / CHANNELS);
        MOVED.notify_all();
    }
}

/// A timer starts (`true`) or stops on this clock.
pub(crate) fn timer(start: bool) {
    if let Ok(mut p) = PUMP.lock() {
        if start {
            p.timers += 1;
        } else {
            p.timers = p.timers.saturating_sub(1);
        }
        MOVED.notify_all();
    }
}
