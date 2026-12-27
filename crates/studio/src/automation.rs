//! Automation: a lane of points per parameter, joined by straight lines and read in samples while playing.

use serde::{Deserialize, Serialize};

use crate::param::ParamId;
use crate::tempo::{TempoMap, Tick};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub tick: Tick,
    pub value: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    pub param: ParamId,
    /// In tick order.
    pub points: Vec<Point>,
    #[serde(default = "on")]
    pub enabled: bool,
}

fn on() -> bool {
    true
}

impl Lane {
    pub fn new(param: ParamId) -> Self {
        Self { param, points: Vec::new(), enabled: true }
    }

    /// Adds a point, replacing one at the same tick.
    pub fn put(&mut self, tick: Tick, value: f32) {
        match self.points.binary_search_by_key(&tick, |p| p.tick) {
            Ok(i) => self.points[i].value = value,
            Err(i) => self.points.insert(i, Point { tick, value }),
        }
    }

    /// The lane's points in samples, for the audio thread.
    pub(crate) fn compile(&self, tempo: &TempoMap) -> Option<Compiled> {
        if !self.enabled || self.points.is_empty() {
            return None;
        }
        let points = self.points.iter().map(|p| (tempo.sample_at(p.tick as f64), p.value)).collect();
        Some(Compiled { param: self.param, points })
    }
}

/// A lane in samples.
#[derive(Clone, Debug)]
pub(crate) struct Compiled {
    pub param: ParamId,
    pub points: Vec<(f64, f32)>,
}

impl Compiled {
    pub fn value_at(&self, sample: f64) -> f32 {
        let p = &self.points;
        let i = p.partition_point(|q| q.0 <= sample);
        if i == 0 {
            return p[0].1;
        }
        if i == p.len() {
            return p[i - 1].1;
        }
        let (a, b) = (p[i - 1], p[i]);
        let t = ((sample - a.0) / (b.0 - a.0).max(1e-9)) as f32;
        a.1 + (b.1 - a.1) * t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::param::Slot;

    #[test]
    fn lanes_join_points_with_lines() {
        let mut lane = Lane::new(ParamId::new(1, Slot::Strip, 0));
        lane.put(crate::PPQ, 1.0);
        lane.put(0, 0.0);
        lane.put(2 * crate::PPQ, -1.0);
        let c = lane.compile(&TempoMap::new(120.0)).unwrap();
        assert_eq!(c.value_at(-5.0), 0.0);
        assert!((c.value_at(12_000.0) - 0.5).abs() < 1e-6);
        assert!((c.value_at(36_000.0)).abs() < 1e-6);
        assert_eq!(c.value_at(1e9), -1.0);
    }
}
