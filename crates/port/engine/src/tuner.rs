//! How deep an output's queue is kept, from its dry runs: a burst more at once after each, a burst less only
//! after long steady play, never again below a size that ran dry, and as deep as it goes while the first song
//! loads. Plain arithmetic, so it runs in the audio callback without allocating, locking or calling the system.

/// Seconds the queue stays deep after the first song has settled: the phone's stalls trail the loading.
const DEEP_TAIL: f64 = 2.0;
/// Seconds without a dry run before a grown queue is tried a burst shorter.
const SHRINK_AFTER: f64 = 120.0;
/// Seconds after a shrink in which a dry run makes the size before it the floor.
const PROBATION: f64 = 10.0;
/// Callbacks at the start whose dry runs are the stream starting, not a short queue (as Oboe's tuner waits).
const IDLE: u32 = 8;

pub(crate) struct Tuner {
    burst: i32,
    lowest: i32,
    highest: i32,
    /// Whether the queue is shortened again after steady play (not on the phone's bursty effects path).
    shrinks: bool,
    rate: f64,
    /// The size the dry runs have set, if they have.
    short: Option<i32>,
    /// The shortest size known to hold.
    floor: i32,
    /// Frames since the last dry run or shrink.
    clean: i64,
    shrunk: bool,
    deep: bool,
    linger: i64,
    xruns: i32,
    idle: u32,
}

impl Tuner {
    /// A queue of `burst`-frame bursts in `capacity` frames, kept `bottom` bursts deep at least and `top`
    /// bursts short of full, as the device's quirks ask.
    pub(crate) fn new(burst: i32, capacity: i32, bottom: i32, top: i32, shrinks: bool, rate: f64) -> Self {
        let burst = burst.max(1);
        let lowest = (burst * bottom).max(burst * 2).min(capacity);
        let highest = (capacity - burst * top).max(lowest);
        let (short, floor, clean, shrunk, deep, linger, xruns) = (None, 0, 0, false, false, 0, 0);
        Self { burst, lowest, highest, shrinks, rate, short, floor, clean, shrunk, deep, linger, xruns, idle: IDLE }
    }

    /// The size to open at: one to two bursts.
    pub(crate) fn start(&self) -> i32 {
        self.lowest
    }

    fn size(&self) -> i32 {
        self.short.unwrap_or(self.lowest)
    }

    /// After a callback of `frames`, with the stream's dry run count and whether the first song still loads:
    /// whether it ran dry since the last call, and the size to set if it changes.
    pub(crate) fn step(&mut self, frames: i32, xruns: i32, loading: bool) -> (bool, Option<i32>) {
        let mut set = None;
        self.clean += i64::from(frames);
        let dry = xruns > self.xruns;
        if self.idle > 0 {
            self.idle -= 1;
            self.xruns = xruns;
        } else if dry {
            self.xruns = xruns;
            // Dry soon after a shrink: back to the size before it, the shortest this device holds.
            let back = std::mem::take(&mut self.shrunk) && self.clean < (PROBATION * self.rate) as i64;
            if back {
                self.floor = self.size() + self.burst;
            }
            self.clean = 0;
            let more = if back { self.floor } else { self.size().max(self.floor) + self.burst };
            if more <= self.highest {
                self.short = Some(more);
                set = (!self.deep).then_some(more);
            }
        } else if self.shrinks && !self.deep && self.clean > (SHRINK_AFTER * self.rate) as i64 {
            let less = self.size() - self.burst;
            if self.short.is_some() && less >= self.lowest.max(self.floor) {
                self.short = Some(less);
                self.shrunk = true;
                set = Some(less);
            }
            self.clean = 0;
        }
        if loading {
            self.linger = (DEEP_TAIL * self.rate) as i64;
        } else if self.deep {
            self.linger -= i64::from(frames);
        }
        let want = loading || self.linger > 0;
        if want != self.deep {
            self.deep = want;
            set = Some(if want { self.highest } else { self.size() });
        }
        (dry, set)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    /// A tuner past its first callbacks.
    fn started(burst: i32, capacity: i32, bottom: i32, top: i32, shrinks: bool) -> Tuner {
        let mut t = Tuner::new(burst, capacity, bottom, top, shrinks, RATE);
        for _ in 0..IDLE {
            t.step(burst, 0, false);
        }
        t
    }

    #[test]
    fn dry_runs_while_the_stream_starts_leave_the_queue_short() {
        let mut t = Tuner::new(96, 3072, 1, 0, true, RATE);
        assert_eq!(t.step(96, 3, false), (true, None));
        assert_eq!(t.size(), 192);
    }

    #[test]
    fn opens_at_two_bursts_and_keeps_clear_of_the_quirky_edges() {
        assert_eq!(Tuner::new(96, 3072, 1, 0, true, RATE).start(), 192);
        let exynos = Tuner::new(96, 3072, 3, 1, true, RATE);
        assert_eq!(exynos.start(), 288);
        assert_eq!(exynos.highest, 2976);
    }

    #[test]
    fn grows_a_burst_at_each_dry_run_and_stops_at_the_capacity() {
        let mut t = started(96, 480, 1, 0, true);
        assert_eq!(t.step(96, 1, false), (true, Some(288)));
        assert_eq!(t.step(96, 1, false), (false, None));
        assert_eq!(t.step(96, 2, false).1, Some(384));
        assert_eq!(t.step(96, 3, false).1, Some(480));
        assert_eq!(t.step(96, 4, false), (true, None));
    }

    #[test]
    fn shrinks_after_steady_play_but_not_below_a_size_that_ran_dry() {
        let mut t = started(96, 3072, 1, 0, true);
        t.step(96, 1, false);
        t.step(96, 2, false);
        assert_eq!(t.size(), 384);
        let minutes = (SHRINK_AFTER * RATE) as i32 + 1;
        assert_eq!(t.step(minutes, 2, false).1, Some(288));
        // Dry again at once: 384 is what this phone holds, and it is not shortened past it again.
        assert_eq!(t.step(96, 3, false).1, Some(384));
        assert_eq!(t.step(minutes, 3, false).1, None);
        assert_eq!(t.size(), 384);
    }

    #[test]
    fn the_effects_path_only_grows() {
        let mut t = started(960, 9600, 1, 0, false);
        t.step(960, 1, false);
        assert_eq!(t.step((SHRINK_AFTER * RATE) as i32 + 1, 1, false).1, None);
    }

    #[test]
    fn deep_while_the_first_song_loads_and_a_while_after() {
        let mut t = started(96, 3072, 1, 0, true);
        assert_eq!(t.step(96, 0, true).1, Some(3072));
        // A dry run while deep is kept for later, not set over the deep queue.
        assert_eq!(t.step(96, 1, true), (true, None));
        assert_eq!(t.step(96, 1, false).1, None);
        assert_eq!(t.step((DEEP_TAIL * RATE) as i32, 1, false).1, Some(288));
    }
}
