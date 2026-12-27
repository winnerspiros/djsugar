//! Picking fixtures: by tap, group, odd and even, parts, and as a grid laid out from where they hang.
//! The order things were picked in matters, since fans and effects run along it.

use serde::{Deserialize, Serialize};

use crate::patch::Patch;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    /// Patch indices in the order picked.
    pub order: Vec<usize>,
}

impl Selection {
    pub fn contains(&self, f: usize) -> bool {
        self.order.contains(&f)
    }

    /// A tap: picks the fixture, or drops it when already picked.
    pub fn toggle(&mut self, f: usize) {
        match self.order.iter().position(|&x| x == f) {
            Some(i) => {
                self.order.remove(i);
            }
            None => self.order.push(f),
        }
    }

    /// Adds fixtures not already picked, keeping their order.
    pub fn add(&mut self, fixtures: impl IntoIterator<Item = usize>) {
        for f in fixtures {
            if !self.contains(f) {
                self.order.push(f);
            }
        }
    }

    pub fn add_group(&mut self, patch: &Patch, name: &str) {
        self.add(patch.group(name));
    }

    /// Keeps every `every`th picked fixture starting at `from`: (2, 0) odd, (2, 1) even.
    pub fn every(&mut self, every: usize, from: usize) {
        let every = every.max(1);
        self.order =
            self.order.iter().enumerate().filter(|(i, _)| i % every == from % every).map(|(_, &f)| f).collect();
    }

    pub fn first(&mut self) {
        self.order.truncate(1);
    }

    pub fn last(&mut self) {
        if let Some(&f) = self.order.last() {
            self.order = vec![f];
        }
    }

    /// Keeps part `k` of `parts` equal runs: (2, 0) is the left half, (3, 2) the last third.
    pub fn part(&mut self, parts: usize, k: usize) {
        let parts = parts.max(1);
        let n = self.order.len();
        let (from, to) = (n * k / parts, n * (k + 1) / parts);
        self.order = self.order.get(from..to.min(n)).map(<[usize]>::to_vec).unwrap_or_default();
    }

    /// Picks every fixture of the patch that is not picked, and drops those that are.
    pub fn invert(&mut self, patch: &Patch) {
        self.order = (0..patch.fixtures.len()).filter(|f| !self.contains(*f)).collect();
    }

    /// Reorders the pick along one axis of the rig (0 x, 1 y, 2 z), so fans run across the stage.
    pub fn sort_by_axis(&mut self, patch: &Patch, axis: usize) {
        let at = |f: usize| patch.fixtures.get(f).map_or(0.0, |x| x.position[axis.min(2)]);
        self.order.sort_by(|a, b| at(*a).total_cmp(&at(*b)));
    }

    /// The picked fixtures laid out in rows and columns from their positions; fixtures closer than
    /// `tolerance` metres on an axis share a row or column. Rows run along `down`, columns `across`.
    pub fn grid(&self, patch: &Patch, across: usize, down: usize, tolerance: f32) -> Grid {
        let at = |f: usize, axis: usize| patch.fixtures.get(f).map_or(0.0, |x| x.position[axis.min(2)]);
        let lines = |axis: usize| {
            let mut v: Vec<f32> = self.order.iter().map(|&f| at(f, axis)).collect();
            v.sort_by(f32::total_cmp);
            let mut out: Vec<f32> = Vec::new();
            for x in v {
                if out.last().is_none_or(|l| x - l > tolerance) {
                    out.push(x);
                }
            }
            out
        };
        let (cols, rows) = (lines(across), lines(down));
        let index = |lines: &[f32], x: f32| lines.iter().rposition(|l| x >= l - tolerance * 0.5).unwrap_or(0);
        let mut cells = vec![vec![None; cols.len()]; rows.len()];
        for &f in &self.order {
            let (r, c) = (index(&rows, at(f, down)), index(&cols, at(f, across)));
            cells[r][c].get_or_insert(f);
        }
        Grid { cells }
    }
}

/// Fixtures by row and column; holes where the rig has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    pub cells: Vec<Vec<Option<usize>>>,
}

impl Grid {
    /// The fixtures row by row, the order a wipe across the rig wants.
    pub fn rows(&self) -> Vec<usize> {
        self.cells.iter().flatten().flatten().copied().collect()
    }

    /// The fixtures column by column.
    pub fn columns(&self) -> Vec<usize> {
        let width = self.cells.first().map_or(0, Vec::len);
        (0..width).flat_map(|c| self.cells.iter().filter_map(move |r| r[c])).collect()
    }
}

/// How fixtures along a selection share out a fan or an effect's phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Spread {
    /// This many fixtures in a row move as one.
    pub blocks: usize,
    /// The pattern repeats every this many slots.
    pub groups: usize,
    /// Splits the run into this many parts, every second one mirrored.
    pub wings: usize,
}

impl Spread {
    /// Slot of fixture `i` of `n` and how many slots there are.
    pub fn slot(&self, i: usize, n: usize) -> (usize, usize) {
        let blocks = self.blocks.max(1);
        let (mut k, mut count) = (i / blocks, n.div_ceil(blocks));
        if self.groups > 0 && count > self.groups {
            (k, count) = (k % self.groups, self.groups);
        }
        let wings = self.wings.max(1);
        if wings > 1 {
            let per = count.div_ceil(wings).max(1);
            let wing = k / per;
            k %= per;
            if wing % 2 == 1 {
                k = per - 1 - k;
            }
            count = per;
        }
        (k, count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch::tests::rgbw_par;

    fn rig(points: &[[f32; 3]]) -> Patch {
        let mut p = Patch::default();
        for (i, &at) in points.iter().enumerate() {
            let f = p.add(rgbw_par(), 0, 0, format!("P{i}"));
            p.fixtures[f].position = at;
            p.fixtures[f].groups = vec![if i % 2 == 0 { "front".into() } else { "back".into() }];
        }
        p
    }

    #[test]
    fn taps_groups_and_subsets() {
        let p = rig(&[[0.0; 3]; 6]);
        let mut s = Selection::default();
        s.toggle(3);
        s.add_group(&p, "front");
        assert_eq!(s.order, vec![3, 0, 2, 4]);
        s.toggle(3);
        assert_eq!(s.order, vec![0, 2, 4]);
        s.invert(&p);
        assert_eq!(s.order, vec![1, 3, 5]);
        let mut odd = s.clone();
        odd.every(2, 0);
        assert_eq!(odd.order, vec![1, 5]);
        s.every(2, 1);
        assert_eq!(s.order, vec![3]);
        let mut all = Selection { order: (0..6).collect() };
        all.part(3, 2);
        assert_eq!(all.order, vec![4, 5]);
        all.last();
        assert_eq!(all.order, vec![5]);
        let mut all = Selection { order: vec![2, 1] };
        all.first();
        assert_eq!(all.order, vec![2]);
    }

    #[test]
    fn positions_order_the_pick_and_lay_out_a_grid() {
        let p = rig(&[[2.0, 1.0, 0.0], [0.0, 1.0, 0.0], [1.0, 3.0, 0.0], [0.02, 3.0, 0.0], [2.0, 3.0, 0.0]]);
        let mut s = Selection { order: vec![0, 1, 2, 3, 4] };
        let g = s.grid(&p, 0, 1, 0.1);
        assert_eq!(g.cells, vec![vec![Some(1), None, Some(0)], vec![Some(3), Some(2), Some(4)]]);
        assert_eq!(g.rows(), vec![1, 0, 3, 2, 4]);
        assert_eq!(g.columns(), vec![1, 3, 2, 0, 4]);
        s.sort_by_axis(&p, 0);
        assert_eq!(s.order, vec![1, 3, 2, 0, 4]);
    }

    #[test]
    fn spreads_share_slots_in_blocks_groups_and_wings() {
        let slots = |s: Spread, n| (0..n).map(|i| s.slot(i, n).0).collect::<Vec<_>>();
        assert_eq!(slots(Spread::default(), 4), vec![0, 1, 2, 3]);
        assert_eq!(slots(Spread { blocks: 2, ..Spread::default() }, 4), vec![0, 0, 1, 1]);
        assert_eq!(slots(Spread { groups: 2, ..Spread::default() }, 5), vec![0, 1, 0, 1, 0]);
        assert_eq!(slots(Spread { wings: 2, ..Spread::default() }, 6), vec![0, 1, 2, 2, 1, 0]);
        assert_eq!(Spread { wings: 3, ..Spread::default() }.slot(2, 6), (1, 2));
    }
}
