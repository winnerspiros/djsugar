//! One granule's lines quantised to fit its bits, and its side information and Huffman codes.

use crate::bits::Bits;
use crate::tables::{LINBITS, QUADS, pairs};

const LINES: usize = 576;
/// The most a line can be: 15 and 13 extra bits.
const MOST: i32 = 15 + 8191;
/// The tables a region whose lines stay under 16 can take, smallest first.
const SMALL: [usize; 13] = [1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15];

pub(crate) struct Granule {
    ix: [i32; LINES],
    gain: u32,
    /// Lines in pairs, and where the quadruples stop.
    big: usize,
    count1_end: usize,
    tables: [usize; 3],
    regions: (u32, u32),
    /// Start of the second and third region.
    starts: (usize, usize),
    quads: usize,
    pub(crate) bits: usize,
}

/// The bits a pair costs in `table`, or none if it cannot hold it.
fn pair_bits(table: usize, x: i32, y: i32) -> Option<usize> {
    let p = pairs(table)?;
    let lin = LINBITS[table];
    let cap = |v: i32| if lin > 0 { v < 15 + (1 << lin) } else { v < p.side as i32 };
    if !cap(x) || !cap(y) {
        return None;
    }
    let (cx, cy) = (x.min(15) as usize, y.min(15) as usize);
    let esc = |v: i32| if lin > 0 && v >= 15 { lin as usize } else { 0 };
    Some(usize::from(p.codes[cx * p.side + cy].1) + usize::from(x != 0) + usize::from(y != 0) + esc(x) + esc(y))
}

fn region_bits(table: usize, ix: &[i32]) -> Option<usize> {
    ix.chunks(2).map(|p| pair_bits(table, p[0].abs(), p[1].abs())).sum()
}

/// The cheapest table for a region and its bits.
fn best_table(ix: &[i32]) -> (usize, usize) {
    let most = ix.iter().map(|v| v.abs()).max().unwrap_or(0);
    if most == 0 {
        return (0, 0);
    }
    let pick: Vec<usize> = if most < 16 { SMALL.to_vec() } else { (16..32).collect() };
    pick.into_iter()
        .filter_map(|t| region_bits(t, ix).map(|b| (t, b)))
        .min_by_key(|&(_, b)| b)
        .unwrap_or((0, usize::MAX))
}

fn quad_index(q: &[i32]) -> usize {
    q.iter().fold(0, |a, v| (a << 1) | usize::from(*v != 0))
}

impl Granule {
    /// `xr` quantised at `gain`, from its magnitudes to the power 3/4 (`pow`); none if a line overflows.
    fn quantise(xr: &[f32; LINES], pow: &[f32; LINES], gain: u32) -> Option<[i32; LINES]> {
        let scale = 2f32.powf(-(gain as f32 - 210.0) * 0.1875);
        let mut ix = [0i32; LINES];
        for ((q, &x), &a) in ix.iter_mut().zip(xr).zip(pow) {
            let v = (a * scale + 0.4054).floor();
            if v > MOST as f32 {
                return None;
            }
            *q = if x < 0.0 { -(v as i32) } else { v as i32 };
        }
        Some(ix)
    }

    fn code(ix: [i32; LINES], gain: u32, bands: &[usize; 23]) -> Granule {
        let mut end = ix.iter().rposition(|&v| v != 0).map_or(0, |i| i + 1);
        end += end % 2;
        let mut big = end;
        while big >= 4 && ix[big - 4..big].iter().all(|v| v.abs() <= 1) {
            big -= 4;
        }
        let count1_end = end;
        let inside = bands.iter().filter(|&&b| b > 0 && b < big).count();
        let r0 = (inside / 3).min(15);
        let r1 = (inside * 2 / 3).saturating_sub(r0 + 1).min(7);
        let s1 = bands[r0 + 1].min(big);
        let s2 = bands[r0 + r1 + 2].min(big);
        let (t0, b0) = best_table(&ix[..s1]);
        let (t1, b1) = best_table(&ix[s1..s2]);
        let (t2, b2) = best_table(&ix[s2..big]);
        let quad_bits = |t: usize| -> usize {
            ix[big..count1_end]
                .chunks(4)
                .map(|q| usize::from(QUADS[t][quad_index(q)].1) + q.iter().filter(|v| **v != 0).count())
                .sum()
        };
        let (qa, qb) = (quad_bits(0), quad_bits(1));
        let quads = usize::from(qb < qa);
        let bits = b0.saturating_add(b1).saturating_add(b2).saturating_add(qa.min(qb));
        Granule {
            ix,
            gain,
            big,
            count1_end,
            tables: [t0, t1, t2],
            regions: (r0 as u32, r1 as u32),
            starts: (s1, s2),
            quads,
            bits,
        }
    }

    /// The finest quantisation of `xr` whose codes fit in `budget` bits.
    pub(crate) fn fit(xr: &[f32; LINES], bands: &[usize; 23], budget: usize) -> Granule {
        let pow = xr.map(|x| x.abs().powf(0.75));
        let fits = |gain: u32| {
            Self::quantise(xr, &pow, gain).map(|ix| Self::code(ix, gain, bands)).filter(|g| g.bits <= budget)
        };
        let (mut lo, mut hi) = (0u32, 255u32);
        let mut best = fits(hi).unwrap_or_else(|| Self::code([0; LINES], hi, bands));
        while lo < hi {
            let mid = (lo + hi) / 2;
            match fits(mid) {
                Some(g) => {
                    best = g;
                    hi = mid;
                }
                None => lo = mid + 1,
            }
        }
        best
    }

    pub(crate) fn side(&self, b: &mut Bits) {
        b.put(self.bits as u32, 12);
        b.put((self.big / 2) as u32, 9);
        b.put(self.gain, 8);
        b.put(0, 4); // no scale factors
        b.put(0, 1); // long blocks only
        for t in self.tables {
            b.put(t as u32, 5);
        }
        b.put(self.regions.0, 4);
        b.put(self.regions.1, 3);
        b.put(0, 1);
        b.put(0, 1);
        b.put(self.quads as u32, 1);
    }

    pub(crate) fn main(&self, b: &mut Bits) {
        for i in (0..self.big).step_by(2) {
            let t = if i < self.starts.0 {
                self.tables[0]
            } else if i < self.starts.1 {
                self.tables[1]
            } else {
                self.tables[2]
            };
            let Some(p) = pairs(t) else { continue };
            let lin = LINBITS[t];
            let (x, y) = (self.ix[i], self.ix[i + 1]);
            let (ax, ay) = (x.abs(), y.abs());
            let (code, len) = p.codes[ax.min(15) as usize * p.side + ay.min(15) as usize];
            b.put(code, u32::from(len));
            for (v, a) in [(x, ax), (y, ay)] {
                if lin > 0 && a >= 15 {
                    b.put((a - 15) as u32, lin);
                }
                if a != 0 {
                    b.put(u32::from(v < 0), 1);
                }
            }
        }
        for q in self.ix[self.big..self.count1_end].chunks(4) {
            let (code, len) = QUADS[self.quads][quad_index(q)];
            b.put(code, u32::from(len));
            for &v in q.iter().filter(|v| **v != 0) {
                b.put(u32::from(v < 0), 1);
            }
        }
    }
}
