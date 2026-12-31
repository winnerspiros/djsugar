//! How what a guess missed is told: Rice codes, each stretch of a block with the parameter that suits it best.

use crate::bits::Bits;

/// A block is cut into at most 2^this stretches.
const FINEST: u32 = 6;
/// The largest parameter: past 14 a block's parameters take five bits each in place of four.
const LARGEST: usize = 30;
const SMALL: usize = 14;

/// The stretches' parameters, and the bits all of it takes.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    cuts: u32,
    of: Vec<u8>,
    pub(crate) bits: u64,
}

/// A number with its sign as one without: 0, -1, 1, -2, 2 and so on.
fn folded(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}

/// The cheapest way to tell `missed`, of a block of `n` samples whose first are told as they are.
pub(crate) fn plan(missed: &[i32], n: usize) -> Plan {
    let first = n - missed.len();
    // Every stretch is as long, and the first has room for the samples told as they are.
    let cuts = (0..=FINEST).rev().find(|c| n.is_multiple_of(1 << c) && n >> c > first.max(15)).unwrap_or(0);
    let long = n >> cuts;
    // The exact cost of each stretch by parameter, in 64 bits: the loudest block cannot run over.
    let mut cost: Vec<[u64; LARGEST + 1]> = Vec::with_capacity(1 << cuts);
    let mut rest = missed;
    for i in 0..1usize << cuts {
        let (here, after) = rest.split_at((if i == 0 { long - first } else { long }).min(rest.len()));
        rest = after;
        let mut c: [u64; LARGEST + 1] = std::array::from_fn(|p| here.len() as u64 * (p as u64 + 1));
        for run in here.chunks(16) {
            // Sixteen numbers under 2^31 over 2^p each fit 35 bits, so they are added in 64.
            for v in run {
                let u = u64::from(folded(*v));
                c.iter_mut().enumerate().for_each(|(p, c)| *c += u >> p);
            }
        }
        cost.push(c);
    }
    let mut best = Plan { bits: u64::MAX, ..Plan::default() };
    for cuts in (0..=cuts).rev() {
        let pick = |most: usize, told: u64| {
            let of = cost.iter().map(|c| (0..=most).min_by_key(|&p| c[p]).unwrap_or(0));
            let of: Vec<u8> = of.map(|p| p as u8).collect();
            let bits = of.iter().zip(&cost).map(|(p, c)| c[usize::from(*p)] + told).sum::<u64>() + 6;
            Plan { cuts, of, bits }
        };
        for p in [pick(SMALL, 4), pick(LARGEST, 5)] {
            if p.bits < best.bits {
                best = p;
            }
        }
        // Two neighbours told as one cost what both cost.
        cost = cost.chunks(2).map(|two| std::array::from_fn(|p| two.iter().map(|c| c[p]).sum())).collect();
    }
    best
}

impl Plan {
    pub(crate) fn put(&self, b: &mut Bits, missed: &[i32], n: usize) {
        let wide = self.of.iter().any(|&p| usize::from(p) > SMALL);
        b.put(u32::from(wide), 2);
        b.put(self.cuts, 4);
        let (long, first) = (n >> self.cuts, n - missed.len());
        let mut rest = missed;
        for (i, &p) in self.of.iter().enumerate() {
            let (here, after) = rest.split_at(if i == 0 { long - first } else { long });
            rest = after;
            b.put(u32::from(p), if wide { 5 } else { 4 });
            here.iter().for_each(|v| b.rice(folded(*v), u32::from(p)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_costs_what_it_says_for_the_quietest_and_the_loudest() {
        for top in [0, 1, 40, 70_000, 1 << 24, (1 << 30) - 1] {
            let mut seed = 11u32;
            let missed: Vec<i32> = (0..4088)
                .map(|i| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let v = (i64::from(seed as i32) * i64::from(top)) >> 31;
                    // Loud in one half, quiet in the other.
                    if i < 2000 { v as i32 } else { v as i32 / 64 }
                })
                .collect();
            let p = plan(&missed, 4096);
            let mut b = Bits::default();
            p.put(&mut b, &missed, 4096);
            b.put(1, 1);
            b.align();
            let told = b.bytes.len() as u64 * 8;
            assert!((p.bits + 1..=p.bits + 8).contains(&told), "{top}: {} against {told}", p.bits);
            let each = (f64::from(top).log2().max(0.0) + 2.0) * 4096.0;
            assert!((p.bits as f64) < each + 1000.0, "{top}: {} bits", p.bits);
        }
    }
}
