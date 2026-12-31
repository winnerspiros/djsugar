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
    /// Glides straight to the next change's tempo instead of holding until it.
    #[serde(default)]
    pub ramp: bool,
}

/// A time signature from `tick` on, which starts a bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meter {
    pub tick: Tick,
    pub beats: u32,
    /// The note a beat is: 4 a quarter, 8 an eighth.
    pub unit: u32,
}

impl Meter {
    /// Ticks in a beat of this metre.
    pub fn beat(&self) -> Tick {
        (PPQ * 4 / Tick::from(self.unit.max(1))).max(1)
    }

    pub fn bar(&self) -> Tick {
        self.beat() * Tick::from(self.beats.max(1))
    }
}

/// A bar of the song.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bar {
    /// From 0.
    pub index: i64,
    pub start: Tick,
    /// Shorter than its metre's when the next metre cuts in.
    pub len: Tick,
    pub meter: Meter,
}

/// A span of one tempo or one glide, ready to convert.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Span {
    /// Its first sample.
    start: f64,
    /// Samples a tick lasts at its start.
    per: f64,
    /// How much of its starting tempo it gains a tick; 0 holds.
    slope: f64,
}

/// Tempo changes and time signatures in tick order, the first of each at tick 0.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TempoMap {
    changes: Vec<Change>,
    #[serde(default)]
    meters: Vec<Meter>,
    /// The song's own tick at tick 0, where only part of it is played: what follows the beat counts from the song's
    /// start.
    #[serde(default)]
    pub origin: Tick,
    /// The song's tick a bar starts at in the time signature playing begins in: at tick 0 it may be inside a bar.
    #[serde(default)]
    pub bar: Tick,
    #[serde(skip)]
    spans: Vec<Span>,
    #[serde(skip)]
    rate: f64,
}

impl Default for TempoMap {
    fn default() -> Self {
        Self::new(120.0)
    }
}

const COMMON: Meter = Meter { tick: 0, beats: 4, unit: 4 };

impl TempoMap {
    pub fn new(bpm: f64) -> Self {
        let mut m = Self {
            origin: 0,
            bar: 0,
            changes: vec![Change { tick: 0, bpm, ramp: false }],
            meters: vec![COMMON],
            spans: Vec::new(),
            rate: 0.0,
        };
        m.prepare(48_000.0);
        m
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn meters(&self) -> &[Meter] {
        &self.meters
    }

    /// Sets the tempo from `tick` on, held until the next change, replacing a change already there.
    pub fn set(&mut self, tick: Tick, bpm: f64) {
        self.put(tick, bpm, false);
    }

    /// Sets the tempo at `tick`, from where it glides to the next change's.
    pub fn glide(&mut self, tick: Tick, bpm: f64) {
        self.put(tick, bpm, true);
    }

    fn put(&mut self, tick: Tick, bpm: f64, ramp: bool) {
        let c = Change { tick: tick.max(0), bpm: bpm.clamp(10.0, 999.0), ramp };
        match self.changes.binary_search_by_key(&c.tick, |c| c.tick) {
            Ok(i) => self.changes[i] = c,
            Err(i) => self.changes.insert(i, c),
        }
        self.prepare(self.rate);
    }

    /// Takes the change at `tick` away; the first one stays.
    pub fn remove(&mut self, tick: Tick) -> bool {
        let there = self.changes.iter().position(|c| c.tick == tick && tick > 0);
        if let Some(i) = there {
            self.changes.remove(i);
            self.prepare(self.rate);
        }
        there.is_some()
    }

    /// Takes the time signature at `tick` away; the first one stays.
    pub fn remove_meter(&mut self, tick: Tick) -> bool {
        let there = self.meters.iter().position(|m| m.tick == tick && tick > 0);
        if let Some(i) = there {
            self.meters.remove(i);
        }
        there.is_some()
    }

    /// Sets the time signature from `tick` on, replacing one already there.
    pub fn set_meter(&mut self, tick: Tick, beats: u32, unit: u32) {
        let m = Meter { tick: tick.max(0), beats: beats.clamp(1, 64), unit: unit.clamp(1, 64) };
        match self.meters.binary_search_by_key(&m.tick, |m| m.tick) {
            Ok(i) => self.meters[i] = m,
            Err(i) => self.meters.insert(i, m),
        }
    }

    /// Computes each change's start in samples at `rate`; call after loading.
    pub fn prepare(&mut self, rate: f64) {
        if self.changes.first().is_none_or(|c| c.tick != 0) {
            self.changes.insert(0, Change { tick: 0, bpm: 120.0, ramp: false });
        }
        if self.meters.first().is_none_or(|m| m.tick != 0) {
            self.meters.insert(0, COMMON);
        }
        self.rate = rate;
        self.spans.clear();
        let mut start = 0.0;
        for (i, c) in self.changes.iter().enumerate() {
            let next = self.changes.get(i + 1);
            let slope = next.filter(|n| c.ramp && n.tick > c.tick);
            let slope = slope.map_or(0.0, |n| (n.bpm / c.bpm - 1.0) / (n.tick - c.tick) as f64);
            let span = Span { start, per: rate * 60.0 / (c.bpm * PPQ as f64), slope };
            self.spans.push(span);
            if let Some(n) = next {
                start = span.sample((n.tick - c.tick) as f64);
            }
        }
    }

    fn at(&self, tick: Tick) -> usize {
        self.changes.partition_point(|c| c.tick <= tick).saturating_sub(1)
    }

    /// The sample `tick` falls on (fractional).
    pub fn sample_at(&self, tick: f64) -> f64 {
        let i = self.at(tick.floor() as Tick);
        self.spans[i].sample(tick - self.changes[i].tick as f64)
    }

    /// [`TempoMap::sample_at`] for many ticks near each other: it looks where it last was first.
    pub(crate) fn clock(&self) -> impl FnMut(Tick) -> f64 {
        let mut i = 0;
        move |tick| {
            let (c, next) = (self.changes[i].tick, self.changes.get(i + 1));
            if tick < c || next.is_some_and(|n| n.tick <= tick) {
                i = self.at(tick);
            }
            self.spans[i].sample((tick - self.changes[i].tick) as f64)
        }
    }

    /// The tick at `sample` (fractional).
    pub fn tick_at(&self, sample: f64) -> f64 {
        let i = self.spans.partition_point(|s| s.start <= sample).saturating_sub(1);
        self.changes[i].tick as f64 + self.spans[i].tick(sample)
    }

    /// The sample rate the map converts for.
    pub fn rate(&self) -> f64 {
        self.rate
    }

    pub fn bpm_at(&self, tick: Tick) -> f64 {
        let i = self.at(tick);
        let c = self.changes[i];
        c.bpm * (1.0 + self.spans[i].slope * (tick - c.tick).max(0) as f64)
    }

    pub fn meter_at(&self, tick: Tick) -> Meter {
        self.meters[self.meters.partition_point(|m| m.tick <= tick).saturating_sub(1)]
    }

    /// The bar `tick` is in; before the song, bars of its first metre count back.
    pub fn bar_at(&self, tick: Tick) -> Bar {
        let mut index = 0;
        for (i, m) in self.meters.iter().enumerate() {
            let (bar, end) = (m.bar(), self.meters.get(i + 1).map_or(Tick::MAX, |n| n.tick));
            if tick < end {
                let n = (tick - m.tick).div_euclid(bar);
                let start = m.tick + n * bar;
                return Bar { index: index + n, start, len: bar.min(end - start), meter: *m };
            }
            index += (end - m.tick + bar - 1) / bar;
        }
        Bar { index, start: tick, len: self.bar(), meter: self.meters[0] }
    }

    /// Ticks in the first bar.
    pub fn bar(&self) -> Tick {
        self.meters[0].bar()
    }
}

impl Span {
    /// The sample `ticks` after its start.
    fn sample(&self, ticks: f64) -> f64 {
        self.start + self.per * if self.slope == 0.0 { ticks } else { (self.slope * ticks).ln_1p() / self.slope }
    }

    /// Ticks from its start to `sample`.
    fn tick(&self, sample: f64) -> f64 {
        let t = (sample - self.start) / self.per;
        if self.slope == 0.0 { t } else { (self.slope * t).exp_m1() / self.slope }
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

    #[test]
    fn a_glide_passes_through_every_tempo_and_converts_both_ways() {
        let mut m = TempoMap::new(120.0);
        m.glide(0, 120.0);
        m.set(8 * PPQ, 60.0);
        assert_eq!((m.bpm_at(0), m.bpm_at(4 * PPQ), m.bpm_at(8 * PPQ), m.bpm_at(20 * PPQ)), (120.0, 90.0, 60.0, 60.0));
        // Beats over tempo gliding 120 to 60: 8 beats last 8 ln 2 seconds.
        assert!((m.sample_at((8 * PPQ) as f64) - 8.0 * 2f64.ln() * 48_000.0).abs() < 1e-6);
        for s in [0.0, 1000.5, 96_000.0, 250_000.25, 900_000.0] {
            assert!((m.sample_at(m.tick_at(s)) - s).abs() < 1e-5, "{s}");
        }
    }

    #[test]
    fn bars_follow_the_metre_changes() {
        let mut m = TempoMap::new(120.0);
        let bar = 4 * PPQ;
        m.set_meter(2 * bar, 7, 8);
        m.set_meter(2 * bar + 5 * PPQ, 3, 4);
        assert_eq!(m.bar_at(bar + 1), Bar { index: 1, start: bar, len: bar, meter: COMMON });
        let b = m.bar_at(2 * bar + 4 * PPQ);
        assert_eq!((b.index, b.start, b.len), (3, 2 * bar + 7 * PPQ / 2, 3 * PPQ / 2), "cut short by the next metre");
        assert_eq!(m.bar_at(2 * bar + 5 * PPQ).index, 4);
        assert_eq!(m.bar_at(-1).index, -1);
        assert_eq!(m.meter_at(3 * bar).beats, 7);
    }
}
