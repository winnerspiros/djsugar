//! Ready-made ways to wire the six operators: which work on which, and which are heard.

use super::patch::OPS;

/// A wiring: who works on whom as (worked on, working), and the operators heard, all counted from 0.
#[derive(Clone, Copy, Debug)]
pub struct Routing {
    pub name: &'static str,
    pub links: &'static [(usize, usize)],
    /// The operator that feeds back, into itself or one over it.
    pub back: Option<(usize, usize)>,
    pub heard: &'static [usize],
}

const fn of(name: &'static str, heard: &'static [usize], links: &'static [(usize, usize)]) -> Routing {
    Routing { name, links, back: None, heard }
}

const fn fed(
    name: &'static str,
    heard: &'static [usize],
    links: &'static [(usize, usize)],
    back: (usize, usize),
) -> Routing {
    Routing { name, links, back: Some(back), heard }
}

/// Where the thirty-two layouts of the six-operator keyboards of the eighties start among [`ROUTINGS`], in their
/// order, which banks of their sounds name by number.
pub const CLASSIC: usize = 14;

pub const ROUTINGS: [Routing; CLASSIC + 32] = [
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
    fed("Classic 1", &[0, 2], &[(0, 1), (4, 5), (3, 4), (2, 3)], (5, 5)),
    fed("Classic 2", &[0, 2], &[(0, 1), (4, 5), (3, 4), (2, 3)], (1, 1)),
    fed("Classic 3", &[0, 3], &[(1, 2), (0, 1), (4, 5), (3, 4)], (5, 5)),
    fed("Classic 4", &[0, 3], &[(1, 2), (0, 1), (4, 5), (3, 4)], (5, 3)),
    fed("Classic 5", &[0, 2, 4], &[(0, 1), (2, 3), (4, 5)], (5, 5)),
    fed("Classic 6", &[0, 2, 4], &[(0, 1), (2, 3), (4, 5)], (5, 4)),
    fed("Classic 7", &[0, 2], &[(0, 1), (2, 3), (4, 5), (2, 4)], (5, 5)),
    fed("Classic 8", &[0, 2], &[(0, 1), (2, 3), (4, 5), (2, 4)], (3, 3)),
    fed("Classic 9", &[0, 2], &[(0, 1), (2, 3), (4, 5), (2, 4)], (1, 1)),
    fed("Classic 10", &[0, 3], &[(1, 2), (0, 1), (3, 4), (3, 5)], (2, 2)),
    fed("Classic 11", &[0, 3], &[(1, 2), (0, 1), (3, 4), (3, 5)], (5, 5)),
    fed("Classic 12", &[0, 2], &[(0, 1), (2, 3), (2, 4), (2, 5)], (1, 1)),
    fed("Classic 13", &[0, 2], &[(0, 1), (2, 3), (2, 4), (2, 5)], (5, 5)),
    fed("Classic 14", &[0, 2], &[(0, 1), (3, 4), (3, 5), (2, 3)], (5, 5)),
    fed("Classic 15", &[0, 2], &[(0, 1), (3, 4), (3, 5), (2, 3)], (1, 1)),
    fed("Classic 16", &[0], &[(0, 1), (2, 3), (0, 2), (4, 5), (0, 4)], (5, 5)),
    fed("Classic 17", &[0], &[(0, 1), (2, 3), (0, 2), (4, 5), (0, 4)], (1, 1)),
    fed("Classic 18", &[0], &[(0, 1), (0, 2), (4, 5), (3, 4), (0, 3)], (2, 2)),
    fed("Classic 19", &[0, 3, 4], &[(1, 2), (0, 1), (3, 5), (4, 5)], (5, 5)),
    fed("Classic 20", &[0, 1, 3], &[(0, 2), (1, 2), (3, 4), (3, 5)], (2, 2)),
    fed("Classic 21", &[0, 1, 3, 4], &[(0, 2), (1, 2), (3, 5), (4, 5)], (2, 2)),
    fed("Classic 22", &[0, 2, 3, 4], &[(0, 1), (2, 5), (3, 5), (4, 5)], (5, 5)),
    fed("Classic 23", &[0, 1, 3, 4], &[(1, 2), (3, 5), (4, 5)], (5, 5)),
    fed("Classic 24", &[0, 1, 2, 3, 4], &[(2, 5), (3, 5), (4, 5)], (5, 5)),
    fed("Classic 25", &[0, 1, 2, 3, 4], &[(3, 5), (4, 5)], (5, 5)),
    fed("Classic 26", &[0, 1, 3], &[(1, 2), (3, 4), (3, 5)], (5, 5)),
    fed("Classic 27", &[0, 1, 3], &[(1, 2), (3, 4), (3, 5)], (2, 2)),
    fed("Classic 28", &[0, 2, 5], &[(0, 1), (3, 4), (2, 3)], (4, 4)),
    fed("Classic 29", &[0, 1, 2, 4], &[(2, 3), (4, 5)], (5, 5)),
    fed("Classic 30", &[0, 1, 2, 5], &[(3, 4), (2, 3)], (4, 4)),
    fed("Classic 31", &[0, 1, 2, 3, 4], &[(4, 5)], (5, 5)),
    fed("Classic 32", &[0, 1, 2, 3, 4, 5], &[], (5, 5)),
];

impl Routing {
    /// Whether operator `from` works on `to`, feeding back or not.
    pub fn joins(&self, to: usize, from: usize) -> bool {
        self.back == Some((to, from)) || self.links.contains(&(to, from))
    }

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
                assert!(
                    other.name != r.name && (other.links, other.heard, other.back) != (r.links, r.heard, r.back),
                    "{}",
                    r.name
                );
            }
        }
        for r in &ROUTINGS[CLASSIC..] {
            let works = |o: usize| r.links.iter().any(|l| l.1 == o);
            assert!((0..OPS).all(|o| r.heard.contains(&o) != works(o)), "{}: all six have work", r.name);
            assert!(r.back.is_some_and(|(to, from)| to == from || r.heard.contains(&from)), "{}", r.name);
        }
        assert_eq!(ROUTINGS[4].heights(), [Some(0), Some(1), Some(2), Some(3), Some(0), Some(1)]);
        assert_eq!(ROUTINGS[10].heights(), [Some(0), Some(1), Some(1), Some(2), Some(3), None]);
    }
}
