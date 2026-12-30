//! Keeps lined-up outputs lined up as a device's own delay changes mid-set (a Bluetooth speaker switching codec
//! or growing its buffer): each route's reported delay is watched against what it was when the hold-backs were
//! set, and the hold-backs moved by the change, which the routes' lines slew to without a click.

use std::collections::VecDeque;

/// Reports kept per route; their middle one is taken, so one odd report moves nothing.
const KEEP: usize = 15;
/// Seconds a route's delay must move by before the hold-backs follow.
const MOVED: f64 = 0.002;

/// The hold-backs as last set, and each route's reported delay then.
#[derive(Debug, Clone)]
pub struct Retime {
    base: Vec<Option<f64>>,
    held: Vec<f64>,
    joins: Vec<bool>,
    seen: Vec<VecDeque<f64>>,
    /// The shift last acted on, per route.
    applied: Vec<f64>,
}

impl Retime {
    /// Starts from hold-backs `held`, routes not in `joins` (the DJ's cue) left alone.
    pub fn new(held: &[f64], joins: &[bool]) -> Self {
        let n = held.len();
        Retime {
            base: vec![None; n],
            held: held.to_vec(),
            joins: (0..n).map(|i| joins.get(i).copied().unwrap_or(true)).collect(),
            seen: vec![VecDeque::with_capacity(KEEP); n],
            applied: vec![0.0; n],
        }
    }

    /// Takes one round of reports ([`crate::reported`]); the new hold-backs when a route's delay has moved.
    pub fn hear(&mut self, reported: &[Option<f64>]) -> Option<Vec<f64>> {
        let mut shift = vec![0.0; self.held.len()];
        for (i, seen) in self.seen.iter_mut().enumerate() {
            let Some(r) = reported.get(i).copied().flatten() else { continue };
            if seen.len() == KEEP {
                seen.pop_front();
            }
            seen.push_back(r);
            if seen.len() < KEEP {
                continue;
            }
            let mut sorted: Vec<f64> = seen.iter().copied().collect();
            sorted.sort_by(f64::total_cmp);
            let middle = sorted[KEEP / 2];
            shift[i] = middle - *self.base[i].get_or_insert(middle);
        }
        let moved = shift.iter().zip(&self.applied).zip(&self.joins).any(|((s, a), j)| *j && (s - a).abs() > MOVED);
        if !moved {
            return None;
        }
        self.applied.clone_from(&shift);
        Some(shifted(&self.held, &shift, &self.joins))
    }
}

/// Hold-backs `held` once each route is heard `shift` seconds later than when they were set: the routes that
/// join keep arriving together, the latest of them held back by nothing.
pub fn shifted(held: &[f64], shift: &[f64], joins: &[bool]) -> Vec<f64> {
    let joined = |i: usize| joins.get(i).copied().unwrap_or(true);
    let s = |i: usize| shift.get(i).copied().unwrap_or(0.0);
    let lift = (0..held.len()).filter(|&i| joined(i)).map(|i| s(i) - held[i]).fold(f64::NEG_INFINITY, f64::max);
    (0..held.len())
        .map(|i| if joined(i) { (held[i] - s(i) + lift).clamp(0.0, crate::output::MAX_ROUTE_DELAY) } else { held[i] })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bluetooth_speaker_growing_its_delay_holds_the_others_back_by_as_much() {
        // Phone speaker held 170 ms for a Bluetooth speaker at 180 ms; the speaker's codec moves it to 230 ms.
        let held = shifted(&[0.170, 0.0], &[0.0, 0.050], &[]);
        assert!((held[0] - 0.220).abs() < 1e-9 && held[1] == 0.0, "{held:?}");
        // Falling to 40 ms: the phone is held back 30 ms only.
        let held = shifted(&[0.170, 0.0], &[0.0, -0.140], &[]);
        assert!((held[0] - 0.030).abs() < 1e-9 && held[1] == 0.0, "{held:?}");
    }

    #[test]
    fn the_cue_keeps_its_hold_back_whatever_the_mains_do() {
        let held = shifted(&[0.170, 0.0, 0.0], &[0.0, 0.050, 0.020], &[true, true, false]);
        assert!((held[0] - 0.220).abs() < 1e-9 && held[2] == 0.0, "{held:?}");
    }

    #[test]
    fn hold_backs_follow_a_lasting_change_and_not_a_jittery_report() {
        let mut r = Retime::new(&[0.170, 0.0], &[]);
        let mut moved = None;
        for k in 0..KEEP * 2 {
            // The ring's fill wobbles a millisecond either way, one report in five far off.
            let jitter = if k % 5 == 0 { 0.040 } else { 0.001 * (k % 2) as f64 };
            moved = moved.or(r.hear(&[Some(0.010), Some(0.180 + jitter)]));
        }
        assert_eq!(moved, None, "nothing lasting moved");
        for _ in 0..KEEP {
            moved = r.hear(&[Some(0.010), Some(0.230)]).or(moved);
        }
        let held = moved.expect("a lasting 50 ms change is followed");
        assert!((held[0] - 0.220).abs() < 0.002 && held[1] == 0.0, "{held:?}");
    }
}
