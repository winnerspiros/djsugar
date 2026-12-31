//! The floor: the quantizer's step along the spectrum, drawn as straight lines in decibels between fixed posts.

/// Heights a post can have, and how many of the decoder's 256 steps of 0.547 dB lie between two of them.
pub(crate) const HEIGHTS: i32 = 64;
const STEPS: i32 = 4;
/// Decibels between two heights.
const RISE: f32 = 0.546_875 * STEPS as f32;
/// The loudest step the decoder's table has is 0 dB.
const TOP: f32 = 255.0 * 0.546_875;
/// Posts told together, each batch in a code book of its own.
pub(crate) const BATCH: usize = 8;

/// The Bark scale: about as many critical bands lie under `hz`.
pub(crate) fn bark(hz: f32) -> f32 {
    13.0 * (0.000_76 * hz).atan() + 3.5 * (hz / 7500.0).powi(2).atan()
}

#[derive(Debug)]
pub(crate) struct Floor {
    lines: usize,
    /// Where the posts stand, in the order they are told: both ends, then always the middle of what is left.
    pub posts: Vec<usize>,
    /// The posts told before each one that stand nearest on its left and right.
    near: Vec<(usize, usize)>,
    /// The posts from left to right.
    pub along: Vec<usize>,
}

/// One block's floor: each post's height, what is told of it, and whether a line ends there.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Heights {
    pub y: Vec<i32>,
    pub told: Vec<i32>,
    used: Vec<bool>,
}

impl Floor {
    /// Posts about `gap` critical bands apart for `lines` lines of sound at `rate`, `least` lines between two.
    pub(crate) fn new(lines: usize, rate: u32, gap: f32, least: usize) -> Floor {
        let hz = |line: usize| line as f32 * rate as f32 / 2.0 / lines as f32;
        let mut at = vec![0];
        let mut last = 0;
        for line in 1..=lines {
            if line - last >= least && lines - line >= least && bark(hz(line)) - bark(hz(last)) >= gap {
                at.push(line);
                last = line;
            }
        }
        at.push(lines);
        let mut order = vec![0, at.len() - 1];
        let mut spans = std::collections::VecDeque::from([(0, at.len() - 1)]);
        while let Some((a, b)) = spans.pop_front() {
            let mid = usize::midpoint(a, b);
            if mid > a {
                order.push(mid);
                spans.extend([(a, mid), (mid, b)]);
            }
        }
        let posts: Vec<usize> = order.into_iter().map(|i| at[i]).collect();
        let near = (0..posts.len())
            .map(|i| {
                let told = 0..i.max(2);
                let left = told.clone().filter(|&k| posts[k] < posts[i]).max_by_key(|&k| posts[k]).unwrap_or(0);
                (left, told.filter(|&k| posts[k] > posts[i]).min_by_key(|&k| posts[k]).unwrap_or(1))
            })
            .collect();
        let mut along: Vec<usize> = (0..posts.len()).collect();
        along.sort_by_key(|&i| posts[i]);
        Floor { lines, posts, near, along }
    }

    /// The posts past the two ends, in the batches they are told in.
    pub(crate) fn batches(&self) -> impl Iterator<Item = std::ops::Range<usize>> {
        let n = self.posts.len();
        (2..n).step_by(BATCH).map(move |a| a..(a + BATCH).min(n))
    }

    /// Heights for a step of `db[i]` decibels of full scale at the `i`th post from the left. A post about one height
    /// from the line it stands on is left on it, which costs next to nothing to tell.
    pub(crate) fn fit(&self, db: &[f32]) -> Heights {
        let n = self.posts.len();
        let mut want = vec![0; n];
        for (&i, db) in self.along.iter().zip(db) {
            want[i] = ((db + TOP) / RISE).round().clamp(0.0, (HEIGHTS - 1) as f32) as i32;
        }
        let mut h = Heights { y: want.clone(), told: want, used: vec![false; n] };
        (h.used[0], h.used[1]) = (true, true);
        for i in 2..n {
            let (on, rise) = self.on_line(&h.y, i);
            let off = h.y[i] - on;
            // The decoder rounds toward the line's start: one height more that way is no more than the rounding.
            if off.abs() <= 1 || off == 2 * rise {
                (h.y[i], h.told[i]) = (on, 0);
                continue;
            }
            let (under, over) = (on, HEIGHTS - on);
            let both = under.min(over);
            // Up and down in turn as long as there is room both ways, then on alone where there is still some.
            h.told[i] = match off {
                1.. if off < both => 2 * off,
                1.. => off + under,
                _ if -off <= both => -2 * off - 1,
                _ => -off + over - 1,
            };
            let (a, b) = self.near[i];
            (h.used[a], h.used[b], h.used[i]) = (true, true, true);
        }
        h
    }

    /// Where the line between the posts told before passes post `i`, and which way it goes there: 1, 0 or -1.
    fn on_line(&self, y: &[i32], i: usize) -> (i32, i32) {
        let (a, b) = self.near[i];
        let (x, x0, x1) = (self.posts[i] as i32, self.posts[a] as i32, self.posts[b] as i32);
        let rise = y[b] - y[a];
        (y[a] + rise.signum() * (rise.abs() * (x - x0) / (x1 - x0)), rise.signum())
    }

    /// The step at every line, exactly as the decoder draws it.
    pub(crate) fn draw(&self, h: &Heights, table: &[f32; 256], out: &mut Vec<f32>) {
        out.clear();
        let ends = self.along.iter().filter(|&&i| h.used[i]).map(|&i| (self.posts[i] as i32, h.y[i] * STEPS));
        let mut from: Option<(i32, i32)> = None;
        for (x1, y1) in ends {
            if let Some((x0, y0)) = from {
                let (dx, dy) = (x1 - x0, y1 - y0);
                // Whole numbers round toward the line's start, whichever way it goes.
                out.extend((0..dx).map(|x| table[(y0 + dy.signum() * (dy.abs() * x / dx)) as usize]));
            }
            from = Some((x1, y1));
        }
        debug_assert_eq!(out.len(), self.lines);
    }
}

/// The decoder's 256 steps, from -139.5 dB up to full scale.
pub(crate) fn table() -> [f32; 256] {
    std::array::from_fn(|i| 10f64.powf((i as f64 - 255.0) * 0.546_875 / 20.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a decoder makes of the numbers told, by the rules of the Vorbis I specification.
    fn read(f: &Floor, told: &[i32]) -> Vec<i32> {
        let mut y = told[..2].to_vec();
        for (i, &val) in told.iter().enumerate().skip(2) {
            let on = f.on_line(&y, i).0;
            let (under, over) = (on, HEIGHTS - on);
            y.push(if val >= 2 * under.min(over) {
                if over > under { val - under + on } else { on - val + over - 1 }
            } else if val % 2 == 1 {
                on - (val + 1) / 2
            } else {
                on + val / 2
            });
        }
        y
    }

    #[test]
    fn a_decoder_reads_the_heights_that_were_drawn() {
        let f = Floor::new(1024, 48_000, 0.7, 4);
        assert!((25..50).contains(&f.posts.len()), "{} posts", f.posts.len());
        let mut seed = 3u32;
        for _ in 0..300 {
            let db: Vec<f32> = f
                .posts
                .iter()
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    -(((seed >> 16) % 150) as f32)
                })
                .collect();
            let h = f.fit(&db);
            assert!(h.told.iter().all(|t| (0..HEIGHTS).contains(t)));
            assert_eq!(read(&f, &h.told), h.y);
        }
    }

    #[test]
    fn a_straight_slope_costs_little_more_than_its_ends() {
        let f = Floor::new(1024, 48_000, 0.7, 4);
        let db: Vec<f32> = f.along.iter().map(|&i| -20.0 - f.posts[i] as f32 / 1024.0 * 60.0).collect();
        let h = f.fit(&db);
        assert!(h.told[2..].iter().filter(|&&t| t != 0).count() <= 5, "{:?}", h.told);
        let mut step = Vec::new();
        f.draw(&h, &table(), &mut step);
        for (x, s) in step.iter().enumerate() {
            let want = -20.0 - x as f32 / 1024.0 * 60.0;
            assert!((20.0 * s.log10() - want).abs() < 5.5, "line {x}");
        }
    }
}
