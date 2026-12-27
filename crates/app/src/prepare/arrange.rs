//! A set put in order along its energy curve: each join scored by its chemistry, the fit to the curve and the
//! transition weights Flow learnt from the owner's plays and skips, with the reasons for every place.

use super::chem::{self, Curve};
use super::set::{Pick, Set, Song, find};
use crate::flow::sequence;

/// How much Flow's learnt opinion of a step counts beside the chemistry of the join.
const LEARNT: f32 = 0.35;
/// How much being near the wished energy counts at each place.
const CURVE: f32 = 0.45;
/// Rounds of swaps tried after the first pass; enough for sets of a hundred songs on a phone.
const ROUNDS: usize = 8;

/// What the new order is and why: the score per join before and after, and one line per place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub before: f32,
    pub after: f32,
    pub learnt: bool,
    pub why: Vec<String>,
}

pub(super) fn flow_song(p: &Pick) -> sequence::Song {
    let t = &p.traits;
    sequence::Song {
        key: p.song.path.clone(),
        artist: t.artist.clone(),
        genre: t.genre.clone(),
        bpm: t.bpm,
        tone: t.key,
        energy: t.energy,
        bright: t.bright,
        dense: t.dense,
        sung: t.sung,
        dynamic: t.dynamic,
        title: p.song.title.clone(),
        who: p.song.artist.clone(),
        secs: p.seconds as f32,
        family: sequence::family(&t.genre),
        ..sequence::Song::default()
    }
}

fn slot(c: Curve) -> usize {
    match c {
        Curve::Rising => 0,
        Curve::Hold => 1,
        Curve::Falling => 2,
    }
}

/// The scores every order is weighed by, worked out once: joins under each curve, Flow's view, curve fit.
struct Table {
    n: usize,
    link: Vec<[f32; 3]>,
    flow: Vec<Option<f32>>,
    fit: Vec<f32>,
    curve: Vec<usize>,
}

impl Table {
    fn new(set: &Set, pool: &[Pick], idx: &[Option<usize>], learnt: Option<&sequence::State>) -> Table {
        let n = set.songs.len();
        let songs: Vec<Option<sequence::Song>> = idx.iter().map(|i| i.map(|k| flow_song(&pool[k]))).collect();
        let mut link = vec![[0.4; 3]; n * n];
        let mut flow = vec![None; n * n];
        for a in 0..n {
            for b in (0..n).filter(|&b| b != a) {
                if let (Some(x), Some(y)) = (idx[a], idx[b]) {
                    for c in [Curve::Rising, Curve::Hold, Curve::Falling] {
                        link[a * n + b][slot(c)] = chem::quick(&pool[x].traits, &pool[y].traits, c);
                    }
                }
                if let (Some(st), Some(x), Some(y)) = (learnt, &songs[a], &songs[b]) {
                    flow[a * n + b] = Some(sequence::follows(st, x, y));
                }
            }
        }
        let fit = (0..n * n)
            .map(|k| {
                let (song, place) = (k / n, k % n);
                idx[song]
                    .map_or(0.0, |p| CURVE * (1.0 - (pool[p].traits.energy - wished(set, place)).abs() * 2.0).max(0.0))
            })
            .collect();
        let curve = (0..n).map(|k| slot(set.curve(k))).collect();
        Table { n, link, flow, fit, curve }
    }

    fn step(&self, k: usize, a: usize, b: usize) -> f32 {
        let j = a * self.n + b;
        self.link[j][self.curve[k]] + LEARNT * self.flow[j].unwrap_or(0.5)
    }

    fn score(&self, order: &[usize]) -> f32 {
        let fit: f32 = order.iter().enumerate().map(|(k, &s)| self.fit[s * self.n + k]).sum();
        fit + order.windows(2).enumerate().map(|(k, w)| self.step(k, w[0], w[1])).sum::<f32>()
    }
}

/// The energy the set wants at `place`.
fn wished(set: &Set, place: usize) -> f32 {
    set.shape.at(place as f32 / (set.songs.len().max(2) - 1) as f32)
}

/// Swaps of two free songs kept while they raise the score.
fn climb(t: &Table, order: &mut [usize], free: &[usize]) -> f32 {
    let mut best = t.score(order);
    for _ in 0..ROUNDS {
        let mut better = false;
        for (k, &i) in free.iter().enumerate() {
            for &j in &free[k + 1..] {
                order.swap(i, j);
                let s = t.score(order);
                if s > best + 1e-4 {
                    best = s;
                    better = true;
                } else {
                    order.swap(i, j);
                }
            }
        }
        if !better {
            break;
        }
    }
    best
}

/// The set's songs in the order that best follows its curve, pinned songs where they are, and the reasons.
pub fn arrange(set: &Set, pool: &[Pick], learnt: Option<&sequence::State>) -> (Vec<Song>, Report) {
    let n = set.songs.len();
    let idx: Vec<Option<usize>> = set.songs.iter().map(|s| find(s, pool)).collect();
    let t = Table::new(set, pool, &idx, learnt);
    let free: Vec<usize> = (0..n).filter(|&i| !set.songs[i].pinned).collect();
    let mut kept: Vec<usize> = (0..n).collect();
    let before = t.score(&kept);
    // Greedy from the curve's start, then swaps; the set as it was is climbed too and the better kept.
    let mut order: Vec<usize> = Vec::with_capacity(n);
    let mut left = free.clone();
    for place in 0..n {
        if set.songs[place].pinned {
            order.push(place);
            continue;
        }
        let gain = |c: usize| t.fit[c * n + place] + order.last().map_or(0.0, |&a| t.step(place - 1, a, c));
        let Some(&pick) = left.iter().max_by(|&&x, &&y| gain(x).total_cmp(&gain(y)).then(y.cmp(&x))) else { break };
        left.retain(|&f| f != pick);
        order.push(pick);
    }
    let greedy = climb(&t, &mut order, &free);
    let stay = climb(&t, &mut kept, &free);
    let (order, after) = if stay >= greedy { (kept, stay) } else { (order, greedy) };
    let per = |s: f32| s / (n.max(1) as f32 * (1.0 + CURVE + LEARNT));
    let why = (0..n).map(|k| reason(set, pool, &idx, &t, &order, k)).collect();
    let report = Report { before: per(before), after: per(after), learnt: t.flow.iter().any(Option::is_some), why };
    (order.into_iter().map(|i| set.songs[i].clone()).collect(), report)
}

fn reason(set: &Set, pool: &[Pick], idx: &[Option<usize>], t: &Table, order: &[usize], k: usize) -> String {
    let song = order[k];
    let Some(p) = idx[song] else { return "not mapped yet: put where it harms the flow least".into() };
    let tr = &pool[p].traits;
    let want = wished(set, k);
    let energy = format!("energy {:.0} where the curve wants {:.0}", tr.energy * 100.0, want * 100.0);
    let pinned = if set.songs[song].pinned { "pinned here; " } else { "" };
    let Some(prev) = k.checked_sub(1).map(|j| order[j]) else { return format!("{pinned}opens the set: {energy}") };
    let Some(q) = idx[prev] else { return format!("{pinned}{energy}") };
    let a = &pool[q].traits;
    let (_, stretch, half) = chem::tempo(a.bpm, tr.bpm);
    let tempo = format!("{stretch:+.1}% tempo{}", if half { " in half time" } else { "" });
    let flow = t.flow[prev * t.n + song].map_or(String::new(), |f| format!(", Flow rates the step {:.0}", f * 100.0));
    format!("{pinned}{}, {tempo}, {energy}{flow}", chem::key_move(a.key, tr.key).0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::chem::Traits;
    use crate::prepare::set::Shape;

    fn pick(i: usize, energy: f32, bpm: f32) -> Pick {
        let song = Song::new(&format!("/x/{i}.mp3"), &format!("A{i}"), &format!("T{i}"));
        let traits = Traits { bpm, energy, artist: format!("A{i}"), ..Traits::default() };
        Pick { song, traits, map: None, seconds: 200.0 }
    }

    #[test]
    fn a_warm_up_climbs_keeps_its_pins_and_says_why() {
        let pool: Vec<Pick> = [0.9, 0.2, 0.6, 0.4, 0.8].iter().enumerate().map(|(i, &e)| pick(i, e, 124.0)).collect();
        let mut set = Set::new("x");
        set.shape = Shape::WarmUp;
        set.songs = pool.iter().map(|p| p.song.clone()).collect();
        set.songs[2].pinned = true;
        let (songs, r) = arrange(&set, &pool, None);
        assert_eq!(songs[2].title, "T2", "a pinned song stays");
        assert_eq!(songs.len(), 5);
        let e: Vec<f32> = songs.iter().map(|s| pool[find(s, &pool).unwrap()].traits.energy).collect();
        assert!(e[0] < e[4], "the energy rises along a warm up: {e:?}");
        assert!(r.after >= r.before, "{r:?}");
        assert_eq!(r.why.len(), 5);
        assert!(r.why[0].starts_with("opens the set"), "{:?}", r.why);
        assert!(r.why[2].starts_with("pinned here"), "{:?}", r.why);
        assert!(!r.learnt, "no Flow state handed in");
    }

    #[test]
    fn flows_learnt_weights_are_read_when_handed_in() {
        let pool: Vec<Pick> = (0..4).map(|i| pick(i, 0.3 + i as f32 * 0.1, 120.0 + i as f32)).collect();
        let mut set = Set::new("x");
        set.songs = pool.iter().rev().map(|p| p.song.clone()).collect();
        let st = sequence::State::default();
        let (_, r) = arrange(&set, &pool, Some(&st));
        assert!(r.learnt && r.why[1].contains("Flow rates the step"), "{r:?}");
    }
}
