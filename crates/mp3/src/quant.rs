//! One granule of a channel: its lines rounded with a step for each band, and its side information and codes.

use crate::bits::Bits;
use crate::tables::{LINBITS, QUADS, pairs};

pub(crate) const LINES: usize = 576;
/// The most a line can be: 15 and 13 extra bits.
const MOST: f32 = (15 + 8191) as f32;
/// What is added before a line's size is rounded down: a little under half, as the bits saved are worth more.
const ROUND: f32 = 0.37;
/// The tables a region whose lines stay under 16 can take, smallest first.
const SMALL: [usize; 13] = [1, 2, 3, 5, 6, 7, 8, 9, 10, 11, 12, 13, 15];
/// The bits of a band's scale factor in the lower and in the upper bands, by the four-bit number that says so.
const SCALE_BITS: [(u32, u32); 16] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (0, 3),
    (3, 0),
    (1, 1),
    (1, 2),
    (1, 3),
    (2, 1),
    (2, 2),
    (2, 3),
    (3, 1),
    (3, 2),
    (3, 3),
    (4, 2),
    (4, 3),
];
/// What one bit adds to the scale factors of the highest bands, where most sounds ask for finer steps.
const PRESET: [u32; 22] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0];
/// How much coarser than it asks the highest band may be told, in quarters of a doubling.
const LAST: i32 = 8;
/// The most a granule may take: its length is told in 12 bits.
const LONGEST: usize = 4095;

/// How a granule is cut in time: whole, or in three, or whole beside one in three.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Cut {
    #[default]
    Long,
    /// The one before three short ones, falling as steeply as they do.
    Start,
    Short,
    Stop,
}

/// The lines of a granule in the order they are told, with where each band begins. A granule cut in three tells each
/// band's lines three times over, a window after another.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bands<'a> {
    pub(crate) cut: Cut,
    /// The bands' edges among the lines as they are told, in short granules three to a band.
    pub(crate) edges: &'a [usize],
    /// The long bands' edges, which the regions of codes are cut at.
    pub(crate) long: &'a [usize; 23],
}

impl Bands<'_> {
    fn short(&self) -> bool {
        self.cut == Cut::Short
    }

    /// The first of the bands whose scale factors have the second of the two widths, and the first with none.
    fn halves(&self) -> (usize, usize) {
        if self.short() { (18, 36) } else { (11, 21) }
    }
}

/// How coarse each band of a granule is, set by what the ear lets pass. Steps are told in quarters of a doubling.
#[derive(Clone, Debug)]
pub(crate) struct Shape {
    gain: i32,
    /// Quarters of a doubling one scale factor makes its band finer by: two, or four.
    unit: i32,
    factors: Vec<u32>,
    preset: bool,
    windows: [u32; 3],
    widths: usize,
}

impl Shape {
    /// The shape for steps of at most `want[band]`, in quarters of a doubling, those of hidden bands as they come.
    pub(crate) fn new(want: &[(i32, bool)], b: Bands<'_>) -> Shape {
        let (half, end) = b.halves();
        let top = want.iter().map(|w| w.0).max().unwrap_or(0);
        // The highest band has no factor to be finer by. When it is heard the rest give way, up to a point: as it is
        // the widest, noise there is as loud as in all of them.
        let last = want[end..].iter().filter(|w| !w.1).map(|w| w.0 + LAST).min();
        let gain = last.map_or(top, |l| l.min(top));
        // A window that is quieter than the rest as a whole is lifted as one.
        let mut windows = [0u32; 3];
        if b.short() {
            for (w, lift) in windows.iter_mut().enumerate() {
                let top = want.iter().skip(w).step_by(3).map(|w| w.0).max().unwrap_or(gain);
                *lift = ((gain - top) / 8).clamp(0, 7) as u32;
            }
        }
        let under = |k: usize| match want[k] {
            (_, true) => 0,
            (w, false) => gain - w - if b.short() { 8 * windows[k % 3] as i32 } else { 0 },
        };
        let most = |k: usize| if k < half { 15 } else { 7 };
        // Finer than asked costs bits all over: steps of half a doubling do unless some band lies too far down.
        let unit = if (0..end).any(|k| under(k) > 2 * most(k) + 2) { 4 } else { 2 };
        let mut factors: Vec<u32> = (0..end).map(|k| ((under(k) + unit / 2) / unit).clamp(0, most(k)) as u32).collect();
        let preset = !b.short() && (half..end).all(|k| want[k].1 || factors[k] >= PRESET[k]);
        if preset {
            (half..end).for_each(|k| factors[k] = factors[k].saturating_sub(PRESET[k]));
        }
        let bits = |f: &[u32]| f.iter().max().map_or(0, |m| u32::BITS - m.leading_zeros());
        let need = (bits(&factors[..half]), bits(&factors[half..]));
        let takes = |w: usize| SCALE_BITS[w].0 as usize * half + SCALE_BITS[w].1 as usize * (end - half);
        let fits = (0..16).filter(|&w| SCALE_BITS[w].0 >= need.0 && SCALE_BITS[w].1 >= need.1);
        let widths = fits.min_by_key(|&w| takes(w)).unwrap_or(15);
        Shape { gain, unit, factors, preset, windows, widths }
    }

    /// The bits its scale factors take.
    fn bits(&self, b: Bands<'_>) -> usize {
        let ((low, high), (half, end)) = (SCALE_BITS[self.widths], b.halves());
        low as usize * half + high as usize * (end - half)
    }

    /// Band `k`'s step when all are `coarser` than asked, in quarters of a doubling.
    fn step(&self, k: usize, coarser: i32, short: bool) -> i32 {
        let factor = self.factors.get(k).map_or(0, |f| f + if self.preset { PRESET[k] } else { 0 });
        self.gain + coarser - self.unit * factor as i32 - if short { 8 * self.windows[k % 3] as i32 } else { 0 }
    }
}

/// A granule ready to be told.
#[derive(Clone, Debug)]
pub(crate) struct Granule {
    ix: [i32; LINES],
    gain: u32,
    cut: Cut,
    shape: Shape,
    /// Lines in pairs, and where the quadruples stop.
    big: usize,
    count1_end: usize,
    tables: [usize; 3],
    regions: (u32, u32),
    /// Start of the second and third region.
    starts: (usize, usize),
    quads: usize,
    /// The bits the pairs take.
    pairs: usize,
    /// All it takes beside its side information.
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

/// The cheapest table for a region and its bits.
fn best_table(ix: &[i32]) -> (usize, usize) {
    let most = ix.iter().map(|v| v.abs()).max().unwrap_or(0);
    if most == 0 {
        return (0, 0);
    }
    let of = |table: usize| -> Option<usize> { ix.chunks(2).map(|p| pair_bits(table, p[0].abs(), p[1].abs())).sum() };
    let cheapest = |tables: &mut dyn Iterator<Item = usize>| {
        tables.filter_map(|t| of(t).map(|b| (t, b))).min_by_key(|t| t.1).unwrap_or((0, usize::MAX))
    };
    if most < 16 {
        // Tables too small for the largest line are out, and so are those far larger than it.
        let holds = |t: &usize| pairs(*t).is_some_and(|p| p.side as i32 > most);
        return cheapest(&mut SMALL.into_iter().filter(holds));
    }
    // Two families of codes, each with just enough extra bits for the largest line.
    let enough = |from: usize| (from..from + 8).find(|&t| most < 15 + (1 << LINBITS[t]));
    cheapest(&mut [enough(16), enough(24)].into_iter().flatten())
}

fn quad_index(q: &[i32]) -> usize {
    q.iter().fold(0, |a, v| (a << 1) | usize::from(*v != 0))
}

impl Granule {
    /// `xr` rounded with `shape`'s steps, all `coarser` than it asks; none if a line is past what can be told.
    pub(crate) fn new(
        xr: &[f32; LINES],
        pow: &[f32; LINES],
        shape: &Shape,
        coarser: i32,
        b: Bands<'_>,
    ) -> Option<Granule> {
        let gain = (shape.gain + coarser).clamp(0, 255) as u32;
        let coarser = gain as i32 - shape.gain;
        let mut ix = [0i32; LINES];
        let mut over = false;
        for (k, w) in b.edges.windows(2).enumerate() {
            let scale = 2f32.powf(-0.1875 * (shape.step(k, coarser, b.short()) - 210) as f32);
            for i in w[0]..w[1] {
                let v = pow[i] * scale + ROUND;
                over |= v > MOST;
                ix[i] = if xr[i] < 0.0 { -(v as i32) } else { v as i32 };
            }
        }
        (!over).then(|| Self::code(ix, gain, shape.clone(), b)).filter(|g| g.bits <= LONGEST)
    }

    /// Nothing at all: what a silent granule is.
    pub(crate) fn silent(b: Bands<'_>) -> Granule {
        let shape = Shape { gain: 210, unit: 2, factors: Vec::new(), preset: false, windows: [0; 3], widths: 0 };
        Self::code([0; LINES], 210, shape, b)
    }

    fn code(ix: [i32; LINES], gain: u32, shape: Shape, b: Bands<'_>) -> Granule {
        let mut end = ix.iter().rposition(|&v| v != 0).map_or(0, |i| i + 1);
        end += end % 2;
        let mut big = end;
        while big >= 4 && ix[big - 4..big].iter().all(|v| v.abs() <= 1) {
            big -= 4;
        }
        // A granule beside or of short windows has two regions, cut where the standard says.
        let (regions, s1, s2) = if b.cut == Cut::Long {
            let inside = b.long.iter().filter(|&&e| e > 0 && e < big).count();
            let r0 = (inside / 3).min(15);
            let r1 = (inside * 2 / 3).saturating_sub(r0 + 1).min(7);
            ((r0 as u32, r1 as u32), b.long[r0 + 1].min(big), b.long[r0 + r1 + 2].min(big))
        } else {
            ((0, 0), 36.min(big), big)
        };
        let (t0, b0) = best_table(&ix[..s1]);
        let (t1, b1) = best_table(&ix[s1..s2]);
        let (t2, b2) = best_table(&ix[s2..big]);
        // A quadruple past the last line has room up to the granule's end.
        let quad_bits = |t: usize| -> usize {
            ix[big..end]
                .chunks(4)
                .map(|q| usize::from(QUADS[t][quad_index(q)].1) + q.iter().filter(|v| **v != 0).count())
                .sum()
        };
        let (qa, qb) = (quad_bits(0), quad_bits(1));
        let pairs = b0.saturating_add(b1).saturating_add(b2);
        Granule {
            bits: pairs.saturating_add(qa.min(qb)).saturating_add(shape.bits(b)),
            pairs,
            ix,
            gain,
            cut: b.cut,
            shape,
            big,
            count1_end: end,
            tables: [t0, t1, t2],
            regions,
            starts: (s1, s2),
            quads: usize::from(qb < qa),
        }
    }

    /// Cuts a whole granule's codes into the three regions that take the fewest bits.
    pub(crate) fn tidy(&mut self, long: &[usize; 23]) {
        if self.cut != Cut::Long || self.big == 0 {
            return;
        }
        let edges = long.map(|e| e.min(self.big));
        // By table, the bits up to each edge, beyond reach from a band on that has a line too large for it.
        let tables: Vec<usize> = SMALL.into_iter().chain(16..32).collect();
        let upto = |&t: &usize| {
            let mut sum = [0usize; 23];
            for (k, w) in edges.windows(2).enumerate() {
                let band = self.ix[w[0]..w[1]].chunks(2).map(|p| pair_bits(t, p[0].abs(), p[1].abs()));
                sum[k + 1] = sum[k] + band.sum::<Option<usize>>().unwrap_or(1 << 20);
            }
            sum
        };
        let sums: Vec<[usize; 23]> = tables.iter().map(upto).collect();
        let cheapest = |a: usize, b: usize| {
            if self.ix[edges[a]..edges[b]].iter().all(|v| *v == 0) {
                return (0, 0);
            }
            sums.iter().zip(&tables).map(|(s, t)| (s[b] - s[a], *t)).min().unwrap_or((usize::MAX, 0))
        };
        let mut best = (self.pairs, None);
        for r0 in 0..16 {
            let first = cheapest(0, r0 + 1);
            for r1 in 0..8.min(21 - r0) {
                let (from, end) = (r0 + 1, r0 + r1 + 2);
                let (second, third) = (cheapest(from, end), cheapest(end, 22));
                let all = first.0 + second.0 + third.0;
                if all < best.0 {
                    let tables = [first.1, second.1, third.1];
                    best = (all, Some((tables, (r0 as u32, r1 as u32), (edges[from], edges[end]))));
                }
            }
        }
        if let (pairs, Some((tables, regions, starts))) = best {
            self.bits -= self.pairs - pairs;
            (self.pairs, self.tables, self.regions, self.starts) = (pairs, tables, regions, starts);
        }
    }

    pub(crate) fn side(&self, b: &mut Bits) {
        b.put(self.bits as u32, 12);
        b.put((self.big / 2) as u32, 9);
        b.put(self.gain, 8);
        b.put(self.shape.widths as u32, 4);
        b.put(u32::from(self.cut != Cut::Long), 1);
        if self.cut == Cut::Long {
            self.tables.iter().for_each(|t| b.put(*t as u32, 5));
            b.put(self.regions.0, 4);
            b.put(self.regions.1, 3);
        } else {
            b.put(
                match self.cut {
                    Cut::Start => 1,
                    Cut::Stop => 3,
                    _ => 2,
                },
                2,
            );
            b.put(0, 1); // the low bands are cut like the rest
            self.tables[..2].iter().for_each(|t| b.put(*t as u32, 5));
            self.shape.windows.iter().for_each(|w| b.put(*w, 3));
        }
        b.put(u32::from(self.shape.preset), 1);
        b.put(u32::from(self.shape.unit == 4), 1);
        b.put(self.quads as u32, 1);
    }

    pub(crate) fn main(&self, b: &mut Bits) {
        let (low, high) = SCALE_BITS[self.shape.widths];
        let half = if self.cut == Cut::Short { 18 } else { 11 };
        for (k, f) in self.shape.factors.iter().enumerate() {
            b.put(*f, if k < half { low } else { high });
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shape_keeps_within_a_quarter_of_a_doubling_of_what_was_asked() {
        let long: [usize; 23] = std::array::from_fn(|i| (i * i * 576 / 484).next_multiple_of(2).min(576));
        let b = Bands { cut: Cut::Long, edges: &long, long: &long };
        let want: Vec<(i32, bool)> = (0..22).map(|k| (180 - (k * 7) % 11, false)).collect();
        let s = Shape::new(&want, b);
        for (k, (w, _)) in want.iter().enumerate().take(21) {
            assert!((s.step(k, 0, false) - w).abs() <= 1, "band {k}: {} for {w}", s.step(k, 0, false));
        }
        // Far apart, the steps go by a whole doubling, and by fewer bits where the upper bands ask for more.
        let far: Vec<(i32, bool)> = (0..22).map(|k| (200 - 2 * k, k == 21)).collect();
        let s = Shape::new(&far, b);
        assert!(s.preset && s.bits(b) < 11 * 4 + 10 * 3, "{s:?}");
        // A silent band asks for nothing, however fine a step would suit it.
        let mut gap = want.clone();
        gap[15] = (-60, true);
        let s = Shape::new(&gap, b);
        assert!(s.unit == 2 && s.factors[15] == 0, "{s:?}");
    }
}
