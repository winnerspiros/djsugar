//! A multi-sample made by hand: zones over the keys and touches, each playing a sound of its own.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::kit::Source;
use super::region::Region;

/// The most zones a map has.
pub const ZONES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zone {
    pub name: String,
    pub source: Source,
    /// How it is played; its `sample` is given as it is built.
    pub region: Region,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Map {
    pub zones: Vec<Zone>,
}

/// Lays `zones` out by their roots: each reaches halfway to its neighbours, and those of one root share the touches
/// in the order they have them now, a set taking turns staying together.
pub(super) fn spread<'a>(zones: impl Iterator<Item = &'a mut Region>) {
    let mut zones: Vec<&mut Region> = zones.collect();
    zones.sort_by_key(|r| (r.root, r.velocities));
    let roots: Vec<u8> = zones.iter().filter_map(|r| r.root).collect();
    for set in zones.chunk_by_mut(|a, b| a.root == b.root) {
        let Some(root) = set[0].root else { continue };
        let below = roots.iter().rev().find(|r| **r < root);
        let above = roots.iter().find(|r| **r > root);
        let half = |a: u8, b: u8| ((u16::from(a) + u16::from(b)) / 2) as u8;
        let keys = (below.map_or(0, |b| half(*b, root) + 1), above.map_or(127, |a| half(root, *a)));
        let layers = set.chunk_by(|a, b| a.velocities == b.velocities).count();
        let level = |k: usize| (k * 127 / layers) as u8;
        for (k, layer) in set.chunk_by_mut(|a, b| a.velocities == b.velocities).enumerate() {
            for r in layer {
                (r.keys, r.velocities) = (keys, (level(k) + 1, level(k + 1).max(level(k) + 1)));
            }
        }
    }
}

impl Map {
    /// Puts a sound whose own pitch is `root` on the map: over the half of the zone there that is nearer to it, or
    /// for the harder touches of one with the same root. Its place, or none when the map is full.
    pub fn add(&mut self, name: &str, source: Source, root: u8) -> Option<usize> {
        if self.zones.len() >= ZONES {
            return None;
        }
        let root = root.min(127);
        let mut new = Region { root: Some(root), ..Region::default() };
        let near = |r: &Region| r.root.map_or(0, |o| o.abs_diff(root));
        let there = self.zones.iter_mut().map(|z| &mut z.region).filter(|r| (r.keys.0..=r.keys.1).contains(&root));
        if let Some(old) = there.min_by_key(|r| near(r)) {
            (new.keys, new.velocities) = (old.keys, old.velocities);
            let was = old.root.unwrap_or(root);
            if was == root {
                let half = (old.velocities.0 / 2 + old.velocities.1 / 2).max(old.velocities.0);
                if half < old.velocities.1 {
                    (old.velocities.1, new.velocities.0) = (half, half + 1);
                }
            } else if old.keys.0 < old.keys.1 {
                // Parted between the two roots, as near halfway as leaves each a key.
                let half = ((u16::from(was) + u16::from(root)) / 2) as u8;
                let half = half.clamp(old.keys.0, old.keys.1 - 1);
                if was < root {
                    (old.keys.1, new.keys.0) = (half, half + 1);
                } else {
                    (new.keys.1, old.keys.0) = (half, half + 1);
                }
            }
            // A zone of one key has none to give: the new sound lies over it.
        }
        self.zones.push(Zone { name: name.to_owned(), source, region: new });
        Some(self.zones.len() - 1)
    }

    pub fn spread(&mut self) {
        spread(self.zones.iter_mut().map(|z| &mut z.region));
    }

    /// Moves zone `i` by keys and touches, whole: it stops at the edges.
    pub fn shift(&mut self, i: usize, keys: i32, touches: i32) {
        let Some(r) = self.zones.get_mut(i).map(|z| &mut z.region) else { return };
        let moved = |(a, b): (u8, u8), by: i32, least: i32| {
            // What a file may say out of range is brought in first.
            let a = i32::from(a).clamp(least, 127);
            let b = i32::from(b).clamp(a, 127);
            let by = by.clamp(least - a, 127 - b);
            ((a + by) as u8, (b + by) as u8)
        };
        (r.keys, r.velocities) = (moved(r.keys, keys, 0), moved(r.velocities, touches, 1));
    }

    /// Zones over the same keys and touches as zone `i` play one after another, or all at once again.
    pub fn take_turns(&mut self, i: usize) {
        let Some(r) = self.zones.get(i).map(|z| z.region.clone()) else { return };
        let same = |z: &&mut Zone| (z.region.keys, z.region.velocities) == (r.keys, r.velocities);
        let n = self.zones.iter_mut().filter(same).count().min(255) as u8;
        for (k, z) in self.zones.iter_mut().filter(same).enumerate() {
            z.region.turn = (r.turn.is_none() && n > 1).then_some((k.min(254) as u8, n));
        }
    }

    /// Takes zone `i` away; those it took turns with go on taking theirs among themselves.
    pub fn remove(&mut self, i: usize) {
        if i < self.zones.len() {
            self.zones.remove(i);
            self.settle_turns();
        }
    }

    /// Numbers the turns again after zones were moved or taken away: a set is the zones in turn over the same
    /// keys and touches, and one left alone plays every time.
    pub fn settle_turns(&mut self) {
        let place = |z: &Zone| (z.region.keys, z.region.velocities);
        for i in 0..self.zones.len() {
            if self.zones[i].region.turn.is_none() {
                continue;
            }
            let here = place(&self.zones[i]);
            let set = |z: &&mut Zone| z.region.turn.is_some() && place(z) == here;
            let n = self.zones.iter_mut().filter(set).count().min(255) as u8;
            for (k, z) in self.zones.iter_mut().filter(set).enumerate() {
                z.region.turn = (n > 1).then_some((k.min(254) as u8, n));
            }
        }
    }

    /// The zones that answer to `key` struck at `velocity` (1 to 127), the last put down first.
    pub fn at(&self, key: u8, velocity: u8) -> impl Iterator<Item = usize> + '_ {
        let within = |(a, b): (u8, u8), v: u8| (a..=b).contains(&v);
        let hit = move |z: &Zone| within(z.region.keys, key) && within(z.region.velocities, velocity);
        (0..self.zones.len()).rev().filter(move |&i| hit(&self.zones[i]))
    }

    /// Every place that names a file, to be read or changed.
    pub fn files(&mut self) -> impl Iterator<Item = &mut PathBuf> {
        self.zones.iter_mut().filter_map(|z| z.source.file_mut())
    }

    /// The zones as a sampler's regions, `find` giving a source's place in the bank.
    pub fn regions(&self, mut find: impl FnMut(&Source) -> Option<u32>) -> Vec<Region> {
        self.zones.iter().filter_map(|z| Some(Region { sample: find(&z.source)?, ..z.region.clone() })).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(n: &str) -> Source {
        Source::File(n.into())
    }

    fn map(roots: &[u8]) -> Map {
        let mut m = Map::default();
        for r in roots {
            m.add("a", file("a.wav"), *r).unwrap();
        }
        m
    }

    fn places(m: &Map) -> Vec<((u8, u8), (u8, u8))> {
        m.zones.iter().map(|z| (z.region.keys, z.region.velocities)).collect()
    }

    #[test]
    fn a_sound_put_down_shares_the_zone_under_it() {
        let m = map(&[60, 72, 48, 60]);
        assert_eq!(
            places(&m),
            [((55, 66), (1, 63)), ((67, 127), (1, 127)), ((0, 54), (1, 127)), ((55, 66), (64, 127)),]
        );
        assert_eq!(m.at(60, 100).collect::<Vec<_>>(), [3]);
        // As many as wanted on one key: no zone is ever turned inside out.
        let m = map(&[60; 40]);
        assert!(places(&m).iter().all(|(k, v)| k.0 <= k.1 && v.0 <= v.1), "{:?}", places(&m));
        let m = map(&(0..128).map(|k| (k * 37 % 128) as u8).collect::<Vec<_>>());
        assert!(places(&m).iter().all(|(k, v)| k.0 <= k.1 && v.0 <= v.1), "{:?}", places(&m));
    }

    #[test]
    fn a_zone_of_one_key_is_lain_over_and_no_range_is_ever_turned_inside_out() {
        // One key wide with its root elsewhere, as a hand can make it: a new sound on that key lies over it.
        for (keys, was, root) in [((60, 60), 50, 60), ((0, 0), 5, 0), ((127, 127), 100, 127), ((40, 41), 90, 40)] {
            let mut m = map(&[was]);
            m.zones[0].region.keys = keys;
            let i = m.add("b", file("b.wav"), root).unwrap();
            assert!(
                places(&m).iter().all(|(k, v)| k.0 <= k.1 && v.0 <= v.1),
                "{keys:?} {was} {root}: {:?}",
                places(&m)
            );
            assert!(m.at(root, 100).any(|z| z == i), "{keys:?} {was} {root}: the new one answers on its key");
        }
        // Ranges a file got wrong are brought in as a zone is moved, with no panic.
        let mut m = map(&[60]);
        m.zones[0].region.velocities = (0, 127);
        m.shift(0, 3, 5);
        assert_eq!(places(&m), [((0, 127), (1, 127))], "the whole keyboard has nowhere to go");
        m.zones[0].region.velocities = (90, 20);
        m.shift(0, 0, -200);
        assert_eq!(m.zones[0].region.velocities, (1, 1));
    }

    #[test]
    fn zones_left_of_a_set_in_turn_take_their_turns_among_themselves() {
        let mut m = map(&[60, 72]);
        for _ in 0..2 {
            m.zones.push(m.zones[0].clone());
        }
        m.take_turns(0);
        let turns = |m: &Map| m.zones.iter().map(|z| z.region.turn).collect::<Vec<_>>();
        assert_eq!(turns(&m), [Some((0, 3)), None, Some((1, 3)), Some((2, 3))]);
        m.remove(2);
        assert_eq!(turns(&m), [Some((0, 2)), None, Some((1, 2))]);
        // One dragged away from the set plays every time, and so does the one left alone.
        m.shift(2, 12, 0);
        m.settle_turns();
        assert_eq!(turns(&m), [None, None, None]);
        m.remove(9);
        assert_eq!(m.zones.len(), 3);
    }

    #[test]
    fn zones_spread_between_their_roots_and_move_within_the_keys() {
        let mut m = map(&[60, 72, 60]);
        m.zones[0].region.keys = (0, 0);
        m.zones[1].region.root = Some(71);
        m.spread();
        assert_eq!(places(&m), [((0, 65), (1, 63)), ((66, 127), (1, 127)), ((0, 65), (64, 127))]);
        m.shift(1, -100, 5);
        m.shift(0, 10, 100);
        assert_eq!(places(&m)[..2], [((10, 75), (65, 127)), ((0, 61), (1, 127))]);
        m.zones[2].region = Region { root: Some(61), ..m.zones[0].region.clone() };
        m.take_turns(2);
        assert_eq!(m.zones.iter().map(|z| z.region.turn).collect::<Vec<_>>(), [Some((0, 2)), None, Some((1, 2))]);
        m.take_turns(0);
        assert!(m.zones.iter().all(|z| z.region.turn.is_none()));
        let r = m.regions(|_| Some(7));
        assert!(r.len() == 3 && r.iter().all(|r| r.sample == 7));
        let text = serde_json::to_string(&m).unwrap();
        assert_eq!(serde_json::from_str::<Map>(&text).unwrap(), m);
    }
}
