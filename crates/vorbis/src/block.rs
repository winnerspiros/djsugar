//! One block at a time: windowed, transformed, measured, rounded to whole numbers, and told with the code books.

use crate::bits::Bits;
use crate::book::{Book, Lattice};
use crate::floor::{self, BATCH, Floor, HEIGHTS, Heights};
use crate::mask::Mask;
use crate::mdct::Mdct;
use crate::{LONG, SHORT};

/// Which of the blocks around a long one's place, itself in the middle, are cut into short ones.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Shape {
    pub was_short: bool,
    pub short: bool,
    pub next_short: bool,
}

/// A block ready to be told.
#[derive(Debug)]
pub(crate) struct Block {
    pub shape: Shape,
    /// The samples decoded once it is in.
    pub end: u64,
    /// Each channel's floor; none where it is silent.
    floors: [Option<Heights>; 2],
    /// Both channels' lines in steps of their floors, coupled, in turn, up to the last that is not 0.
    lines: Vec<i16>,
}

/// Values told as one part, all of one kind.
const PART: usize = 32;
/// The largest number a line may be, so that the difference of two still fits the coarse book.
const MOST: f32 = 1000.0;

/// A kind of part: the largest number in it, how many are told at once, and how fast they are taken to get rarer
/// before the books are made.
struct Kind {
    top: i32,
    dims: usize,
    fade: f64,
}

const fn kind(top: i32, dims: usize, fade: f64) -> Kind {
    Kind { top, dims, fade }
}

/// The kinds after the silent one. Two of a size differ in what their books learn; the last is told coarsely first.
const KINDS: [Kind; 11] = [
    kind(1, 4, 0.3),
    kind(1, 4, 0.7),
    kind(2, 4, 0.45),
    kind(2, 4, 0.9),
    kind(4, 2, 0.8),
    kind(4, 2, 1.6),
    kind(7, 2, 1.8),
    kind(7, 2, 3.0),
    kind(15, 2, 4.0),
    kind(15, 2, 8.0),
    kind(15, 2, 30.0),
];
const COARSE: Lattice = Lattice { side: 133, step: 31 };
/// Kinds with the silent one, and what a code for two parts' kinds chooses from.
const ALL: usize = KINDS.len() + 1;

/// What a packet is made of: plain bits, or an entry of a book.
enum Sign {
    Bits(u32, u32),
    Entry(usize, usize),
}

/// All that goes with one of the two block lengths.
#[derive(Debug)]
struct Size {
    lines: usize,
    mdct: Mdct,
    floor: Floor,
    mask: Mask,
    /// The lines that are told: those under the highest pitch kept.
    kept: usize,
    /// The first of its floor's books, one for each batch of posts.
    books: usize,
}

impl Size {
    fn new(lines: usize, rate: u32, top: f32, books: usize, (gap, least): (f32, usize)) -> Size {
        let floor = Floor::new(lines, rate, gap, least);
        let along: Vec<usize> = floor.along.iter().map(|&i| floor.posts[i]).collect();
        let part = PART / 2;
        Size {
            lines,
            mdct: Mdct::new(lines),
            mask: Mask::new(&along, rate),
            floor,
            kept: ((top / (rate as f32 / 2.0) * lines as f32) as usize).next_multiple_of(part).min(lines),
            books,
        }
    }
}

/// The rising half of a window `n` samples long.
fn slope(n: usize) -> Vec<f32> {
    let half = std::f32::consts::FRAC_PI_2;
    (0..n).map(|i| (half * (half * (i as f32 + 0.5) / n as f32).sin().powi(2)).sin()).collect()
}

#[derive(Debug)]
pub(crate) struct Coder {
    long: Size,
    short: Size,
    /// The rising slopes of a long and of a short window.
    slopes: [Vec<f32>; 2],
    books: Vec<Book>,
    /// How often each entry of each book is taken to come before any sound was heard, adding up to 1.
    guess: Vec<Vec<f64>>,
    /// The first of the books for the kinds of parts, the coarse one after them.
    parts: usize,
    table: [f32; 256],
    finer: f32,
    work: Work,
}

/// Room kept between blocks.
#[derive(Debug, Default)]
struct Work {
    windowed: Vec<f32>,
    lines: [Vec<f32>; 2],
    db: Vec<f32>,
    steps: Vec<f32>,
    whole: [Vec<i32>; 2],
}

impl Coder {
    pub(crate) fn new(rate: u32, kbits: u32) -> Coder {
        // Above this the bits are better spent on what is heard.
        let top = (15_000.0 + 30.0 * kbits as f32).min(20_500.0);
        let long = Size::new(LONG, rate, top, 1, (0.7, 4));
        let short = Size::new(SHORT, rate, top, 1 + long.floor.batches().count(), (1.4, 2));
        let parts = short.books + short.floor.batches().count();
        let even = |v: Vec<f64>| {
            let sum: f64 = v.iter().sum();
            v.into_iter().map(|x| x / sum).collect::<Vec<_>>()
        };
        // The book of kinds, the floors', the parts', and the coarse one.
        let mut guess = vec![even(vec![1.0; ALL * ALL])];
        let height = |t: i32| if t == 0 { 1.0 } else { 0.4 * (-f64::from(t) / 5.0).exp() };
        guess.resize(parts, even((0..HEIGHTS).map(height).collect()));
        let place = |side: i32, i: i32, fade: f64| (-f64::from((i - side / 2).abs()) / fade).exp();
        for k in &KINDS {
            let side = 2 * k.top + 1;
            let of = |e: i32| (0..k.dims as u32).map(|d| place(side, e / side.pow(d) % side, k.fade)).product();
            guess.push(even((0..side.pow(k.dims as u32)).map(of).collect()));
        }
        guess.push(even((0..COARSE.side).map(|i| place(COARSE.side, i, 3.0)).collect()));
        let books = guess.iter().enumerate().map(|(i, g)| Book::new(shape_of(i, parts).0, shape_of(i, parts).1, g));
        Coder {
            books: books.collect(),
            long,
            short,
            slopes: [slope(LONG), slope(SHORT)],
            parts,
            guess,
            table: floor::table(),
            finer: (kbits as f32 - 128.0) / 14.0,
            work: Work::default(),
        }
    }

    /// Codes the long block whose place is the first `2 * LONG` samples of `x`, or the short ones that stand there:
    /// each with where its middle lies from that place's middle. Noise is held `finer` dB further down than usual.
    pub(crate) fn code(&mut self, x: [&[f32]; 2], shape: Shape, finer: f32) -> Vec<(i64, Block)> {
        if !shape.short {
            return vec![(0, self.one(x, shape, finer))];
        }
        (0..LONG / SHORT)
            .map(|i| {
                let mid = (LONG + SHORT) / 2 + i * SHORT;
                let here = x.map(|x| &x[mid - SHORT..]);
                (mid as i64 - LONG as i64, self.one(here, shape, finer))
            })
            .collect()
    }

    fn one(&mut self, x: [&[f32]; 2], shape: Shape, finer: f32) -> Block {
        let size = if shape.short { &mut self.short } else { &mut self.long };
        let (n, w) = (size.lines, &mut self.work);
        let mut floors = [None, None];
        for ch in 0..2 {
            w.windowed.clear();
            w.windowed.extend_from_slice(&x[ch][..2 * n]);
            let (left, right) = w.windowed.split_at_mut(n);
            // Beside a short block a long one's slope is as steep as the short one's, in the middle of its own.
            let rise = |half: &mut dyn Iterator<Item = &mut f32>, steep: bool| {
                let slope = &self.slopes[usize::from(steep || shape.short)];
                let flat = (n - slope.len()) / 2;
                for (i, v) in half.enumerate() {
                    *v *= if i < flat { 0.0 } else { slope.get(i - flat).copied().unwrap_or(1.0) };
                }
            };
            rise(&mut left.iter_mut(), shape.was_short);
            rise(&mut right.iter_mut().rev(), shape.next_short);
            let lines = &mut w.lines[ch];
            lines.resize(n, 0.0);
            size.mdct.forward(&w.windowed, lines);
            let whole = &mut w.whole[ch];
            whole.clear();
            if lines[..size.kept].iter().all(|v| v.abs() < 1e-6) {
                whole.resize(size.kept, 0);
                continue;
            }
            size.mask.steps(lines, self.finer + finer, &mut w.db);
            let heights = size.floor.fit(&w.db);
            size.floor.draw(&heights, &self.table, &mut w.steps);
            // A little over half a step still rounds down: the bits saved are worth more than the error, near 0 most.
            let near = |(v, step): (&f32, &f32)| {
                let q = (v.abs() / step).min(MOST);
                ((q + if q < 1.0 { 0.34 } else { 0.42 }) as i32) * if *v < 0.0 { -1 } else { 1 }
            };
            whole.extend(lines.iter().zip(&w.steps).take(size.kept).map(near));
            floors[ch] = Some(heights);
        }
        let mut lines: Vec<i16> =
            w.whole[0].iter().zip(&w.whole[1]).flat_map(|(&l, &r)| couple(l, r)).map(|v| v as i16).collect();
        lines.truncate(lines.iter().rposition(|&v| v != 0).map_or(0, |i| i + 1).next_multiple_of(PART));
        Block { shape, end: 0, floors, lines }
    }

    fn size(&self, block: &Block) -> &Size {
        if block.shape.short { &self.short } else { &self.long }
    }

    /// Everything that goes into `block`'s packet, in order.
    fn signs(&self, block: &Block, mut put: impl FnMut(Sign)) {
        let (size, shape) = (self.size(block), block.shape);
        put(Sign::Bits(0, 1));
        put(Sign::Bits(u32::from(!shape.short), 1));
        if !shape.short {
            put(Sign::Bits(u32::from(!shape.was_short), 1));
            put(Sign::Bits(u32::from(!shape.next_short), 1));
        }
        for h in &block.floors {
            put(Sign::Bits(u32::from(h.is_some()), 1));
            let Some(h) = h else { continue };
            for &y in &h.y[..2] {
                put(Sign::Bits(y as u32, (HEIGHTS - 1).ilog2() + 1));
            }
            for (k, batch) in size.floor.batches().enumerate() {
                h.told[batch].iter().for_each(|&t| put(Sign::Entry(size.books + k, t as usize)));
            }
        }
        if block.floors.iter().all(Option::is_none) {
            return;
        }
        let parts = 2 * size.kept / PART;
        let mut told = block.lines.as_chunks::<PART>().0.iter().map(|p| (self.kind_of(p), p.map(i32::from)));
        let mut coarse = Vec::new();
        for at in (0..parts).step_by(2) {
            let two = [told.next(), told.next()];
            let of = |i: usize| two[i].as_ref().map_or(0, |t| t.0);
            put(Sign::Entry(0, of(0) * ALL + of(1)));
            for (k, mut part) in two.into_iter().flatten().filter(|t| t.0 > 0) {
                debug_assert!(at < parts);
                if k == KINDS.len() {
                    let last = self.parts + KINDS.len();
                    part.iter_mut().for_each(|v| put(Sign::Entry(last, COARSE.take(std::slice::from_mut(v)))));
                    coarse.push(part);
                } else {
                    self.fine(k, &mut part, &mut put);
                }
            }
        }
        // What the coarse book left goes in a second round.
        coarse.iter_mut().for_each(|part| self.fine(KINDS.len(), part, &mut put));
    }

    /// Tells a part with the book of kind `k`.
    fn fine(&self, k: usize, part: &mut [i32; PART], put: &mut impl FnMut(Sign)) {
        let b = self.parts + k - 1;
        let Some(lattice) = self.books[b].lattice else { return };
        part.chunks_exact_mut(self.books[b].dims).for_each(|v| put(Sign::Entry(b, lattice.take(v))));
    }

    /// The kind that tells `part` in the fewest bits.
    fn kind_of(&self, part: &[i16; PART]) -> usize {
        let top = part.iter().map(|v| i32::from(v.abs())).max().unwrap_or(0);
        if top == 0 {
            return 0;
        }
        let cost = |k: &usize| {
            let mut bits = 0;
            let mut count = |s: Sign| {
                if let Sign::Entry(b, e) = s {
                    bits += self.books[b].cost(e);
                }
            };
            self.fine(*k, &mut part.map(i32::from), &mut count);
            bits
        };
        (1..KINDS.len()).filter(|k| KINDS[k - 1].top >= top).min_by_key(cost).unwrap_or(KINDS.len())
    }

    /// The bits `block`'s packet takes.
    pub(crate) fn cost(&self, block: &Block) -> u32 {
        let mut bits = 0;
        self.signs(block, |s| {
            bits += match s {
                Sign::Bits(_, n) => n,
                Sign::Entry(b, e) => self.books[b].cost(e),
            };
        });
        bits
    }

    /// Makes the books anew for what `blocks` hold.
    pub(crate) fn learn(&mut self, blocks: &[Block]) {
        // The second round's counts come from kinds chosen with the first one's books.
        for _ in 0..2 {
            let mut counts: Vec<Vec<f64>> = self.guess.iter().map(|g| vec![0.0; g.len()]).collect();
            for b in blocks {
                self.signs(b, |s| {
                    if let Sign::Entry(b, e) = s {
                        counts[b][e] += 1.0;
                    }
                });
            }
            for (i, (count, guess)) in counts.iter_mut().zip(&self.guess).enumerate() {
                // The rest of the sound may hold what this did not: the guess keeps a small say.
                let say = 20.0 + 0.02 * count.iter().sum::<f64>();
                count.iter_mut().zip(guess).for_each(|(c, g)| *c += say * g);
                let (dims, lattice) = shape_of(i, self.parts);
                self.books[i] = Book::new(dims, lattice, count);
            }
        }
    }

    pub(crate) fn packet(&self, block: &Block) -> Vec<u8> {
        let mut b = Bits::default();
        self.signs(block, |s| match s {
            Sign::Bits(v, n) => b.put(v, n),
            Sign::Entry(book, e) => self.books[book].put(&mut b, e),
        });
        b.into_bytes()
    }

    /// The stream's third header: the books, and how floors, lines and blocks are told with them.
    pub(crate) fn header(&self) -> Vec<u8> {
        let mut b = Bits::default();
        b.text(b"\x05vorbis");
        b.put(self.books.len() as u32 - 1, 8);
        self.books.iter().for_each(|k| k.header(&mut b));
        b.put(0, 6 + 16); // the one time transform there is
        let sizes = [&self.short, &self.long];
        b.put(1, 6);
        for s in sizes {
            let batches: Vec<_> = s.floor.batches().collect();
            b.put(1, 16);
            b.put(batches.len() as u32, 5);
            (0..batches.len()).for_each(|i| b.put(i as u32, 4));
            for (i, posts) in batches.iter().enumerate() {
                debug_assert!(posts.len() <= BATCH);
                b.put(posts.len() as u32 - 1, 3);
                b.put(0, 2);
                b.put((s.books + i) as u32 + 1, 8);
            }
            b.put(3, 2); // heights four of the table's steps apart
            let wide = s.lines.ilog2();
            b.put(wide, 4);
            s.floor.posts[2..].iter().for_each(|&x| b.put(x as u32, wide));
        }
        b.put(1, 6);
        for s in sizes {
            b.put(2, 16);
            b.put(0, 24);
            b.put(2 * s.kept as u32, 24);
            b.put(PART as u32 - 1, 24);
            b.put(ALL as u32 - 1, 6);
            b.put(0, 8);
            // The rounds each kind has: none for silence, two for the last.
            for k in 0..ALL {
                b.put(
                    if k == 0 {
                        0
                    } else if k == KINDS.len() {
                        3
                    } else {
                        1
                    },
                    4,
                );
            }
            (0..KINDS.len() - 1).for_each(|k| b.put((self.parts + k) as u32, 8));
            b.put((self.parts + KINDS.len()) as u32, 8);
            b.put((self.parts + KINDS.len() - 1) as u32, 8);
        }
        b.put(1, 6);
        for i in 0..2 {
            b.put(0, 16);
            b.put(0, 1);
            b.put(1, 1); // one pair of channels, the second told beside the first
            b.put(0, 8);
            b.put(0, 1);
            b.put(1, 1);
            b.put(0, 2);
            b.put(0, 8);
            b.put(i, 8);
            b.put(i, 8);
        }
        b.put(1, 6);
        for i in 0..2 {
            b.put(i, 1);
            b.put(0, 32);
            b.put(i, 8);
        }
        b.put(1, 1);
        b.into_bytes()
    }
}

/// What book `i` tells at once and of what values, the kinds' books starting at `parts`.
fn shape_of(i: usize, parts: usize) -> (usize, Option<Lattice>) {
    match i.checked_sub(parts) {
        None => (if i == 0 { 2 } else { 1 }, None),
        Some(k) => KINDS.get(k).map_or((1, Some(COARSE)), |k| (k.dims, Some(Lattice { side: 2 * k.top + 1, step: 1 }))),
    }
}

/// Two channels' numbers as the larger of them and how far the other is from it, which the decoder takes apart again.
fn couple(l: i32, r: i32) -> [i32; 2] {
    let (big, apart) = if l.abs() > r.abs() { (l, l - r) } else { (r, l - r) };
    [big, if big > 0 { apart } else { -apart }]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pair_comes_apart_again_by_the_decoders_rule() {
        for l in -9..=9 {
            for r in -9..=9 {
                let [m, a] = couple(l, r);
                let got = match (m > 0, a > 0) {
                    (true, true) => (m, m - a),
                    (true, false) => (m + a, m),
                    (false, true) => (m, m + a),
                    (false, false) => (m - a, m),
                };
                assert_eq!(got, (l, r));
            }
        }
    }
}
