//! C, the learned per-bar move model (`flow_c.trees`, odj's `c_export.py` from C v5): P(each of [`MOVES`]) for a
//! deck at a bar of a transition, from the pair and both songs' band levels. Flow asks it where a blend's basses
//! swap; without the table the rule (half way, on a 4-bar line) stays. Inputs: docs/flow/AI_DJ.md, C on device.

use super::technique::{self, Class};
use super::trees::Classes;
use super::{Aura, Kind, Plan};
use std::sync::OnceLock;

/// The moves, in the model's output order.
pub const MOVES: [&str; 11] = [
    "none",
    "fader_up",
    "fader_down",
    "low_up",
    "low_down",
    "mid_up",
    "mid_down",
    "high_up",
    "high_down",
    "filter_on",
    "filter_off",
];
const LOW_UP: usize = 3;
const LOW_DOWN: usize = 4;
pub const NF: usize = 19;
/// Bars either side of the window the median band level is taken over (training: the decode's span).
const PAD: i32 = 4;
/// The most bars a window's median is taken over; longer windows are read in their first bars only.
const MOST: usize = 72;

const BUILT_IN: &[u8] = include_bytes!("../../../../res/models/flow_c.trees");

/// The table, None where it does not read as C's 11 moves over its 19 inputs.
pub fn model() -> Option<&'static Classes> {
    static C: OnceLock<Option<Classes>> = OnceLock::new();
    C.get_or_init(|| parse(BUILT_IN)).as_ref()
}

pub fn parse(b: &[u8]) -> Option<Classes> {
    Classes::parse(b).filter(|c| c.len() == MOVES.len() && c.features() == NF)
}

/// The technique class one-hot index, as the labels name them (cut, fade, EQ blend, filter, echo).
fn tech(k: Kind) -> usize {
    match technique::class(k).0 {
        Class::Cut => 0,
        Class::Fade => 1,
        Class::EqBlend => 2,
        Class::Filter => 3,
        Class::Echo => 4,
    }
}

/// `c_eval.fold`: the tempo ratio's distance from 1, 2 or 1/2 in octaves.
fn fold(a: f64, b: f64) -> f32 {
    if !(40.0..220.0).contains(&a) || !(40.0..220.0).contains(&b) {
        return 0.0;
    }
    [1.0, 2.0, 0.5].iter().map(|k| (b / a * k).log2().abs()).fold(f64::MAX, f64::min) as f32
}

/// A bar's low, mid and high levels in dB; None outside the song.
fn bands(s: &Aura, start: f64, k: i32) -> Option<[f32; 3]> {
    let t = start + f64::from(k) * s.bar;
    let i = ((t - s.first) / s.bar.max(1e-3)).floor();
    if i < 0.0 || t >= s.length {
        return None;
    }
    let b = s.bars.get(i as usize)?;
    let db = |v: f32| 20.0 * v.max(1e-4).log10();
    let mid = (1.0 - b.bass - b.bright).max(0.0);
    Some([db(b.energy * b.bass), db(b.energy * mid), db(b.energy * b.bright)])
}

/// One deck's band levels over the window, and their median per band.
struct Deck {
    from: i32,
    n: usize,
    rows: [Option<[f32; 3]>; MOST],
    median: [f32; 3],
}

impl Deck {
    fn of(s: &Aura, start: f64, from: i32, to: i32) -> Self {
        let n = ((to - from).max(0) as usize).min(MOST);
        let mut rows = [None; MOST];
        for (j, r) in rows.iter_mut().take(n).enumerate() {
            *r = bands(s, start, from + j as i32);
        }
        let mut median = [0.0; 3];
        for (g, m) in median.iter_mut().enumerate() {
            let mut v = [0f32; MOST];
            let mut c = 0;
            for r in rows.iter().take(n).flatten() {
                v[c] = r[g];
                c += 1;
            }
            let v = &mut v[..c];
            v.sort_by(f32::total_cmp);
            // numpy's median: the middle one, or the mean of the middle two.
            *m = match c {
                0 => 0.0,
                c if c % 2 == 1 => v[c / 2],
                c => 0.5 * (v[c / 2 - 1] + v[c / 2]),
            };
        }
        Deck { from, n, rows, median }
    }

    fn rel(&self, k: i32) -> [f32; 3] {
        let j = k - self.from;
        let r = (j >= 0 && (j as usize) < self.n).then(|| self.rows[j as usize]).flatten();
        r.map_or([0.0; 3], |r| [r[0] - self.median[0], r[1] - self.median[1], r[2] - self.median[2]])
    }
}

/// What C reads of a plan: the pair's inputs and both decks' bands over the window.
pub struct Seam {
    head: [f32; 10],
    ovb: f32,
    decks: [Deck; 2],
}

impl Seam {
    pub fn of(a: &Aura, b: &Aura, p: &Plan) -> Self {
        let x = technique::input(a, b, p);
        let mut head = [0f32; 10];
        head[tech(p.kind)] = 1.0;
        head[5] = fold(a.bpm, b.bpm);
        head[6] = x[7];
        head[7] = x[4];
        head[8] = x[5];
        let ovb = p.bars as f32;
        let to = p.bars.ceil() as i32 + PAD;
        Seam { head, ovb, decks: [Deck::of(a, p.out_at, -PAD, to), Deck::of(b, p.in_at, -PAD, to)] }
    }

    /// The model's input row for deck `d` (0 A, 1 B) at bar `k` from B's entry.
    pub fn row(&self, d: usize, k: i32) -> [f32; NF] {
        let kb = k as f32;
        let (own, oth) = (self.decks[d].rel(k), self.decks[1 - d].rel(k));
        let mut x = [0f32; NF];
        x[..4].copy_from_slice(&[d as f32, kb, kb - self.ovb, self.ovb]);
        x[4..9].copy_from_slice(&self.head[..5]);
        x[9..13].copy_from_slice(&self.head[5..9]);
        x[13..16].copy_from_slice(&own);
        x[16..].copy_from_slice(&oth);
        x
    }
}

/// The bar a blend's basses swap on by `c`: of the window's 4-bar lines (every bar line in one under 8 bars), the
/// one where C most expects A's lows out and B's in. None without the model or a line inside the window.
pub fn swap_with(c: Option<&Classes>, a: &Aura, b: &Aura, p: &Plan, rule: f64) -> Option<f64> {
    let c = c?;
    let step = if p.bars < 8.0 { 1 } else { 4 };
    let last = p.bars.ceil() as i32 - 1;
    if last < step {
        return None;
    }
    let seam = Seam::of(a, b, p);
    let mut out = [0f32; MOVES.len()];
    let mut odds = |k: i32| {
        c.softmax_into(&seam.row(0, k), &mut out);
        let down = out[LOW_DOWN];
        c.softmax_into(&seam.row(1, k), &mut out);
        down + out[LOW_UP]
    };
    let mut best = (rule, None);
    for k in (step..=last).step_by(step as usize) {
        let s = odds(k);
        // The rule's own line wins a tie.
        if best.1.is_none_or(|v| s > v || (s == v && f64::from(k) == rule)) {
            best = (f64::from(k), Some(s));
        }
    }
    best.1.map(|_| best.0)
}

/// [`swap_with`] by the shipped table.
pub fn swap(a: &Aura, b: &Aura, p: &Plan, rule: f64) -> Option<f64> {
    swap_with(model(), a, b, p, rule)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_table() {
        let c = model().expect("flow_c.trees reads as C");
        assert_eq!((c.len(), c.features()), (11, NF));
        assert!(parse(&BUILT_IN[..BUILT_IN.len() - 1]).is_none());
    }

    /// The table against the pickle's probabilities on training rows (`c_export.py` checked 400, max 2e-6).
    #[test]
    fn matches_the_trained_model() {
        let v: serde_json::Value = serde_json::from_str(include_str!("c_parity.json")).expect("fixture");
        let c = model().expect("table");
        let rows = v["rows"].as_array().expect("rows");
        assert!(rows.len() >= 20);
        let mut out = [0f32; 11];
        for r in rows {
            let x: Vec<f32> = r["x"].as_array().expect("x").iter().map(|x| x.as_f64().expect("f") as f32).collect();
            c.softmax_into(&x, &mut out);
            for (got, want) in out.iter().zip(r["p"].as_array().expect("p")) {
                let want = want.as_f64().expect("p") as f32;
                assert!((got - want).abs() < 1e-4, "{got} vs {want}");
            }
        }
    }

    /// A table of C's shape whose only opinion is A's lows out on bar 12.
    fn lows_out_on_12() -> Classes {
        let table = |nodes: &[(u32, f32, u32, u32)]| {
            let mut b = b"DJGB".to_vec();
            for v in [1, NF as u32, 1, nodes.len() as u32] {
                b.extend(v.to_le_bytes());
            }
            b.extend(0f64.to_le_bytes());
            b.extend(0u32.to_le_bytes());
            for &(f, v, l, r) in nodes {
                [f, v.to_bits(), l, r].iter().for_each(|x| b.extend(x.to_le_bytes()));
            }
            b
        };
        const L: u32 = u32::MAX;
        let mut b = b"DJGM".to_vec();
        b.extend(1u32.to_le_bytes());
        b.extend((MOVES.len() as u32).to_le_bytes());
        for c in 0..MOVES.len() {
            let t = if c == LOW_DOWN {
                table(&[(1, 11.5, 1, 2), (L, -5.0, 0, 0), (1, 12.5, 3, 4), (L, 5.0, 0, 0), (L, -5.0, 0, 0)])
            } else {
                table(&[(L, 0.0, 0, 0)])
            };
            b.extend((t.len() as u32).to_le_bytes());
            b.extend(t);
        }
        parse(&b).expect("fake C")
    }

    fn pair() -> (Aura, Aura) {
        let bars: Vec<_> = (0..96)
            .map(|i| super::super::Bar { energy: if i < 80 { 0.9 } else { 0.4 }, bass: 0.4, bright: 0.2, vocal: 0.0 })
            .collect();
        let a = Aura { bpm: 124.0, grid: true, confidence: 0.9, bars, ..super::super::timing::tests::bare(192.0) };
        (a.clone(), a)
    }

    #[test]
    fn swaps_where_c_says_and_falls_back_without_it() {
        let (a, b) = pair();
        let p = Plan { bars: 16.0, ..super::super::shape(&a, &b, Kind::LongBlend, &mut 3) };
        assert_eq!(swap_with(None, &a, &b, &p, 8.0), None);
        assert_eq!(swap_with(Some(&lows_out_on_12()), &a, &b, &p, 8.0), Some(12.0));
        let short = Plan { bars: 2.0, ..p };
        assert_eq!(swap_with(Some(&lows_out_on_12()), &a, &b, &short, 1.0), Some(1.0));
    }

    /// Flow's blends take the shipped C's bar: on a 4-bar line inside the window.
    #[test]
    fn flow_plans_by_the_shipped_model() {
        let (a, b) = pair();
        let mut p = super::super::shape(&a, &b, Kind::LongBlend, &mut 3);
        let c = swap(&a, &b, &p, p.swap).expect("C is shipped");
        super::super::craft::learned_swap(&a, &b, &mut p, [None, None]);
        assert_eq!(p.swap, c);
        assert!(c % 4.0 == 0.0 && c >= 4.0 && c < p.bars, "{c} of {}", p.bars);
    }

    #[test]
    fn folds_tempo_as_trained() {
        assert!(fold(120.0, 120.0).abs() < 1e-6);
        assert!((fold(120.0, 126.0) - (1.05f64).log2() as f32).abs() < 1e-6);
        assert!((fold(70.0, 140.0)).abs() < 1e-6);
        assert_eq!(fold(0.0, 120.0), 0.0);
    }
}
