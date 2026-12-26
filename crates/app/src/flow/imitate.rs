//! Seams real DJs played, as a table to imitate: for a plan, the nearest real seams by where A is left and B
//! entered give the overlap lengths to try and a prior over a plan's length and entry. Built offline by
//! `odj/flow-research/imitate/seams.py` from djmix/transitions; the overlap is read from the cue points, not the
//! warp's span, which runs about 15 bars long.

use super::{Aura, Plan};
use std::sync::OnceLock;

const TABLE: &str = include_str!("../../../../res/models/flow_seams.tsv");
/// How many nearest seams a pair draws from.
const K: usize = 64;

/// One real seam: overlap in bars (negative is a gap), where A is left and B entered as shares of each, and the
/// pitch the DJ moved B by in semitones, and the share of B's overlap held on a loop or roll.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seam {
    pub ov: f32,
    pub a_out: f32,
    pub b_in: f32,
    pub key: i8,
    pub stall: f32,
}

pub fn table() -> &'static [Seam] {
    static T: OnceLock<Vec<Seam>> = OnceLock::new();
    T.get_or_init(|| TABLE.lines().skip(1).filter_map(parse).collect())
}

fn parse(l: &str) -> Option<Seam> {
    let mut f = l.split('\t').map(str::parse::<f32>);
    let mut n = || f.next()?.ok();
    Some(Seam { ov: n()?, a_out: n()?, b_in: n()?, key: n()? as i8, stall: n()? })
}

/// B's entry as a share of its length.
fn entry(b: &Aura, p: &Plan) -> f32 {
    if b.length > 0.0 { (p.in_at / b.length).clamp(0.0, 1.0) as f32 } else { 0.0 }
}

/// A's exit as a share of its length.
fn exit(a: &Aura, p: &Plan) -> f32 {
    if a.length > 0.0 { (p.out_at / a.length).clamp(0.0, 1.0) as f32 } else { 1.0 }
}

/// Real seams of at most this many bars overlap are cuts.
const CUT_BARS: f32 = 2.0;

/// The K seams nearest where A is left and B entered, as shares of each, among the cuts or among the rest.
pub fn near(a_out: f32, b_in: f32, cut: bool) -> Vec<&'static Seam> {
    let mut v: Vec<(f32, &Seam)> = table()
        .iter()
        .filter(|s| (s.ov <= CUT_BARS) == cut)
        .map(|s| ((s.a_out - a_out).abs() + 2.0 * (s.b_in - b_in).abs(), s))
        .collect();
    let k = K.min(v.len());
    if k == 0 {
        return Vec::new();
    }
    v.select_nth_unstable_by(k - 1, |x, y| x.0.total_cmp(&y.0));
    v.truncate(k);
    v.into_iter().map(|(_, s)| s).collect()
}

/// Overlap lengths in bars drawn from the nearest real seams, on whole bars of at least one.
pub fn lengths(a: &Aura, b: &Aura, p: &Plan, n: usize, seed: &mut u64) -> Vec<f64> {
    let near = near(exit(a, p), entry(b, p), p.kind.cut());
    if near.is_empty() {
        return Vec::new();
    }
    (0..n)
        .map(|_| {
            *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let s = near[(*seed >> 33) as usize % near.len()];
            f64::from(s.ov.round().clamp(1.0, 64.0))
        })
        .collect()
}

/// Log share of the nearest real seams whose overlap is within a factor of 1.5 of the plan's, against a half
/// share: 0 for a common length, down to about -1.6 for one real DJs rarely play there; 0 without a table.
pub fn prior(a: &Aura, b: &Aura, p: &Plan) -> f32 {
    let near = near(exit(a, p), entry(b, p), p.kind.cut());
    if near.is_empty() {
        return 0.0;
    }
    let bars = p.bars.max(0.5) as f32;
    let hit = near.iter().filter(|s| (s.ov.max(0.5) / bars).ln().abs() < 1.5f32.ln()).count();
    (hit as f32 / near.len() as f32 / 0.5).clamp(0.2, 1.0).ln()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_reads_and_varies() {
        let t = table();
        assert!(t.len() > 1000, "{}", t.len());
        let short = t.iter().filter(|s| s.ov <= 2.0).count();
        let long = t.iter().filter(|s| s.ov >= 16.0).count();
        assert!(short * 10 > t.len() && long * 10 > t.len(), "{short} {long} of {}", t.len());
    }

    #[test]
    fn near_takes_k() {
        assert_eq!(near(0.9, 0.1, false).len(), K);
        assert!(near(0.5, 0.5, true).iter().all(|s| s.ov <= CUT_BARS));
        assert!(near(0.5, 0.5, false).iter().all(|s| s.ov > CUT_BARS));
    }
}
