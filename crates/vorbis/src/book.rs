//! Code books: Huffman codes made for how often each entry comes, over scalars or over small vectors of whole numbers.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::bits::Bits;

/// The whole numbers a vector's places take: `side` of them around 0, `step` apart.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lattice {
    pub side: i32,
    pub step: i32,
}

impl Lattice {
    /// The entry of the vector nearest `v`, which is left with what the entry does not say.
    pub(crate) fn take(self, v: &mut [i32]) -> usize {
        let (mut entry, mut place) = (0, 1);
        for x in v {
            // Halves away from 0 stay on this side: what is left is then never past half a step.
            let near = (x.abs() + self.step / 2) / self.step * x.signum();
            *x -= near * self.step;
            entry += (near + self.side / 2) as usize * place;
            place *= self.side as usize;
        }
        entry
    }
}

#[derive(Debug)]
pub(crate) struct Book {
    /// Values an entry stands for: what the decoder reads at once.
    pub dims: usize,
    pub lattice: Option<Lattice>,
    /// Each entry's code, its first bit lowest, and how many bits it has.
    codes: Vec<(u32, u8)>,
}

/// Longer codes than this no decoder has to take.
const LONGEST: u8 = 32;

impl Book {
    /// The book for entries that come `counts` times each. One that never came can still be written.
    pub(crate) fn new(dims: usize, lattice: Option<Lattice>, counts: &[f64]) -> Book {
        let total: f64 = counts.iter().sum::<f64>().max(1.0);
        // Out of a million at most, no code grows past 32 bits.
        let weights: Vec<u64> = counts.iter().map(|c| 1 + (c / total * 1e6) as u64).collect();
        let lens = lengths(&weights);
        let codes = starts(&lens).into_iter().zip(lens).map(|(c, l)| (c.reverse_bits(), l)).collect();
        Book { dims, lattice, codes }
    }

    pub(crate) fn entries(&self) -> usize {
        self.codes.len()
    }

    /// The bits entry `i` takes.
    pub(crate) fn cost(&self, i: usize) -> u32 {
        u32::from(self.codes[i].1)
    }

    pub(crate) fn put(&self, b: &mut Bits, i: usize) {
        let (code, len) = self.codes[i];
        b.put(code, u32::from(len));
    }

    /// The book as the stream's third header tells it.
    pub(crate) fn header(&self, b: &mut Bits) {
        b.put(0x56_4342, 24);
        b.put(self.dims as u32, 16);
        b.put(self.entries() as u32, 24);
        b.put(0, 2); // lengths in any order, every entry used
        for &(_, len) in &self.codes {
            b.put(u32::from(len) - 1, 5);
        }
        let Some(Lattice { side, step }) = self.lattice else { return b.put(0, 4) };
        b.put(1, 4);
        b.put(whole(-(side / 2) * step), 32);
        b.put(whole(step), 32);
        let bits = u32::BITS - (side as u32 - 1).leading_zeros();
        b.put(bits - 1, 4);
        b.put(0, 1); // each place on its own, not added to the one before
        for i in 0..side {
            b.put(i as u32, bits);
        }
    }
}

/// A whole number in Vorbis's own float: 21 bits of it, the exponent for a plain integer, the sign on top.
fn whole(x: i32) -> u32 {
    x.unsigned_abs() | 788 << 21 | u32::from(x < 0) << 31
}

/// Huffman's code lengths for entries of these weights.
fn lengths(weights: &[u64]) -> Vec<u8> {
    let n = weights.len();
    let mut heap: BinaryHeap<_> = weights.iter().enumerate().map(|(i, &w)| Reverse((w, i))).collect();
    let mut above = vec![0usize; 2 * n - 1];
    for node in n..2 * n - 1 {
        let (Some(Reverse(a)), Some(Reverse(b))) = (heap.pop(), heap.pop()) else { break };
        (above[a.1], above[b.1]) = (node, node);
        heap.push(Reverse((a.0 + b.0, node)));
    }
    let mut depth = vec![0u8; 2 * n - 1];
    for i in (0..2 * n - 2).rev() {
        depth[i] = depth[above[i]] + 1;
    }
    depth.truncate(n);
    debug_assert!(depth.iter().all(|d| (1..=LONGEST).contains(d)));
    depth
}

/// The codes the decoder will give entries of these lengths, first bit highest: each the lowest one still free.
fn starts(lens: &[u8]) -> Vec<u32> {
    // Free subtrees from the left: where each starts, and how deep its root is.
    let mut free = vec![(0u32, 0u8)];
    lens.iter()
        .map(|&len| {
            let i = free.iter().position(|f| f.1 <= len).expect("a Huffman code has room for all its entries");
            let (code, root) = free[i];
            // The left branch is taken all the way down; every right one passed stays free.
            free.splice(i..=i, (root + 1..=len).rev().map(|d| (code | 1 << (LONGEST - d), d)));
            code
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequent_entries_are_short_and_no_code_starts_another() {
        let counts = [50.0, 1.0, 0.0, 200.0, 13.0, 13.0, 900.0];
        let b = Book::new(1, None, &counts);
        assert!(b.cost(6) < b.cost(0) && b.cost(0) < b.cost(2));
        // Counted whole, as a float's powers are not exact everywhere (Miri rounds them loosely).
        let room: u64 = b.codes.iter().filter(|c| c.1 > 0).map(|c| 1u64 << (32 - u32::from(c.1))).sum();
        assert_eq!(room, 1 << 32, "the code is full");
        for (i, &(a, n)) in b.codes.iter().enumerate() {
            for (k, &(c, m)) in b.codes.iter().enumerate() {
                let low = (1u64 << n.min(m)) - 1;
                assert!(i == k || u64::from(a) & low != u64::from(c) & low, "{i} and {k}");
            }
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri")]
    #[test]
    fn a_far_off_entry_still_has_a_code_no_longer_than_a_decoder_takes() {
        let counts: Vec<f64> = (0..200).map(|i| 1.6f64.powi(i)).collect();
        assert!((0..200).all(|i| Book::new(1, None, &counts).cost(i) <= 32));
    }

    #[test]
    fn a_vector_is_its_entry_and_what_is_left() {
        let l = Lattice { side: 5, step: 31 };
        let mut v = [-62, 40, 15, -16];
        let e = l.take(&mut v);
        assert_eq!((e, v), ((3 * 5 + 2 * 25 + 125), [0, 9, 15, 15]));
    }
}
