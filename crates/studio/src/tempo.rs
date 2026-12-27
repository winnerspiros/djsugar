//! Musical time: ticks at [`PPQ`] per beat, and the tempo map that turns them into samples and back.

use serde::{Deserialize, Serialize};

/// A position in ticks.
pub type Tick = i64;
/// Ticks per beat (a quarter note).
pub const PPQ: Tick = 960;

/// A tempo from `tick` on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub tick: Tick,
    pub bpm: f64,
}

/// Tempo changes in tick order; the first is at tick 0. Steps, not ramps, so every span converts exactly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TempoMap {
    changes: Vec<Change>,
    /// Beats per bar.
    pub meter: u32,
    #[serde(skip)]
    starts: Vec<f64>,
    #[serde(skip)]
    rate: f64,
}

impl Default for TempoMap {
    fn default() -> Self {
        Self::new(120.0)
    }
}

impl TempoMap {
    pub fn new(bpm: f64) -> Self {
        let mut m = Self { changes: vec![Change { tick: 0, bpm }], meter: 4, starts: Vec::new(), rate: 0.0 };
        m.prepare(48_000.0);
        m
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// Sets the tempo from `tick` on, replacing a change already there.
    pub fn set(&mut self, tick: Tick, bpm: f64) {
        let bpm = bpm.clamp(10.0, 999.0);
        let tick = tick.max(0);
        match self.changes.binary_search_by_key(&tick, |c| c.tick) {
            Ok(i) => self.changes[i].bpm = bpm,
            Err(i) => self.changes.insert(i, Change { tick, bpm }),
        }
        let rate = self.rate;
        self.prepare(rate);
    }

    /// Computes each change's start in samples at `rate`; call after loading.
    pub fn prepare(&mut self, rate: f64) {
        if self.changes.first().is_none_or(|c| c.tick != 0) {
            self.changes.insert(0, Change { tick: 0, bpm: 120.0 });
        }
        self.rate = rate;
        self.starts.clear();
        let mut at = 0.0;
        for (i, c) in self.changes.iter().enumerate() {
            if i > 0 {
                let p = self.changes[i - 1];
                at += (c.tick - p.tick) as f64 * Self::per_tick(p.bpm, rate);
            }
            self.starts.push(at);
        }
    }

    fn per_tick(bpm: f64, rate: f64) -> f64 {
        rate * 60.0 / (bpm * PPQ as f64)
    }

    fn segment_of_tick(&self, tick: Tick) -> usize {
        self.changes.partition_point(|c| c.tick <= tick).saturating_sub(1)
    }

    /// The sample `tick` falls on (fractional).
    pub fn sample_at(&self, tick: f64) -> f64 {
        let i = self.segment_of_tick(tick.floor() as Tick);
        let c = self.changes[i];
        self.starts[i] + (tick - c.tick as f64) * Self::per_tick(c.bpm, self.rate)
    }

    /// The tick at `sample` (fractional).
    pub fn tick_at(&self, sample: f64) -> f64 {
        let i = self.starts.partition_point(|&s| s <= sample).saturating_sub(1);
        let c = self.changes[i];
        c.tick as f64 + (sample - self.starts[i]) / Self::per_tick(c.bpm, self.rate)
    }

    /// The sample rate the map converts for.
    pub fn rate(&self) -> f64 {
        self.rate
    }

    pub fn bpm_at(&self, tick: Tick) -> f64 {
        self.changes[self.segment_of_tick(tick)].bpm
    }

    /// Ticks in one bar.
    pub fn bar(&self) -> Tick {
        PPQ * Tick::from(self.meter.max(1))
    }
}

/// Moves every second step of `grid` ticks later by `amount` (0 straight, 1 a full half step).
pub fn swing(tick: Tick, grid: Tick, amount: f32) -> Tick {
    if grid <= 0 || amount <= 0.0 {
        return tick;
    }
    let pair = 2 * grid;
    let within = tick.rem_euclid(pair);
    if within < grid {
        return tick;
    }
    let shift = (f64::from(amount.min(1.0)) * grid as f64 * 0.5).round() as Tick;
    // Off-step notes keep their offset from the step they sit on.
    tick + shift
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_beat_at_120_is_half_a_second() {
        let m = TempoMap::new(120.0);
        assert_eq!(m.sample_at(PPQ as f64), 24_000.0);
        assert_eq!(m.tick_at(24_000.0), PPQ as f64);
    }

    #[test]
    fn changes_convert_both_ways() {
        let mut m = TempoMap::new(120.0);
        m.set(4 * PPQ, 60.0);
        // Four beats at 120 (2 s) then two at 60 (2 s).
        assert!((m.sample_at((6 * PPQ) as f64) - 192_000.0).abs() < 1e-6);
        for s in [0.0, 1000.5, 96_000.0, 150_000.25] {
            assert!((m.sample_at(m.tick_at(s)) - s).abs() < 1e-6);
        }
        assert_eq!(m.bpm_at(5 * PPQ), 60.0);
    }

    #[test]
    fn swing_moves_only_off_steps() {
        let g = PPQ / 4;
        assert_eq!(swing(0, g, 0.5), 0);
        assert_eq!(swing(g, g, 0.5), g + g / 4);
        assert_eq!(swing(2 * g, g, 1.0), 2 * g);
        assert_eq!(swing(g, g, 0.0), g);
    }
}
