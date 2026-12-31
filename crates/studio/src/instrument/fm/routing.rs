//! Ready-made ways to wire the six operators: which work on which, and which are heard.

use super::patch::OPS;

/// A wiring: who works on whom as (worked on, working), and the operators heard, all counted from 0.
#[derive(Clone, Copy, Debug)]
pub struct Routing {
    pub name: &'static str,
    pub links: &'static [(usize, usize)],
    pub heard: &'static [usize],
}

const fn of(name: &'static str, heard: &'static [usize], links: &'static [(usize, usize)]) -> Routing {
    Routing { name, links, heard }
}

pub const ROUTINGS: [Routing; 14] = [
    of("One pair", &[0], &[(0, 1)]),
    of("Pair and a bell", &[0, 2], &[(0, 1), (2, 3)]),
    of("Three pairs", &[0, 2, 4], &[(0, 1), (2, 3), (4, 5)]),
    of("Two stacks", &[0, 3], &[(0, 1), (1, 2), (3, 4), (4, 5)]),
    of("Stack and pair", &[0, 4], &[(0, 1), (1, 2), (2, 3), (4, 5)]),
    of("One tall stack", &[0], &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 5)]),
    of("Five on one", &[0], &[(0, 1), (0, 2), (0, 3), (0, 4), (0, 5)]),
    of("One on five", &[0, 1, 2, 3, 4], &[(0, 5), (1, 5), (2, 5), (3, 5), (4, 5)]),
    of("Two branches", &[0], &[(0, 1), (1, 2), (0, 3), (3, 4), (3, 5)]),
    of("Shared head", &[0, 1], &[(0, 2), (1, 2), (2, 3), (3, 4), (3, 5)]),
    of("Diamond", &[0], &[(0, 1), (0, 2), (1, 3), (2, 3), (3, 4)]),
    of("Stack and three", &[0, 3, 4, 5], &[(0, 1), (1, 2)]),
    of("Round of three", &[0], &[(0, 1), (1, 2), (2, 0)]),
    of("Six by themselves", &[0, 1, 2, 3, 4, 5], &[]),
];

impl Routing {
    /// How many operators stand between each and what is heard: 0 for one that is, `None` for one left out.
    pub fn heights(&self) -> [Option<usize>; OPS] {
        let mut out = [None; OPS];
        self.heard.iter().for_each(|&o| out[o] = Some(0));
        for _ in 0..OPS {
            for &(to, from) in self.links {
                if let Some(h) = out[to].filter(|_| !self.heard.contains(&from)) {
                    out[from] = out[from].max(Some(h + 1)).min(Some(OPS - 1));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_wiring_is_its_own_and_ends_in_something_heard() {
        for (n, r) in ROUTINGS.iter().enumerate() {
            let used = r.heights();
            assert!(r.links.iter().all(|&(t, f)| t < OPS && f < OPS && used[t].is_some() && used[f].is_some()));
            for other in &ROUTINGS[..n] {
                assert!(other.name != r.name && (other.links, other.heard) != (r.links, r.heard), "{}", r.name);
            }
        }
        assert_eq!(ROUTINGS[4].heights(), [Some(0), Some(1), Some(2), Some(3), Some(0), Some(1)]);
        assert_eq!(ROUTINGS[10].heights(), [Some(0), Some(1), Some(1), Some(2), Some(3), None]);
    }
}
