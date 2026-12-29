//! The offline scorer as a boosted tree ensemble (`flow_scorer.trees`, written by odj's `to_trees.py` from the
//! sklearn GBDT): a flat node table walked per tree, summed and squashed; nothing is allocated per score.

/// A node: `feature` is `LEAF` on leaves, whose `value` is the leaf's score; otherwise x <= `value` goes `left`.
#[derive(Clone, Copy, Debug)]
struct Node {
    feature: u32,
    value: f32,
    left: u32,
    right: u32,
}

const LEAF: u32 = u32::MAX;

/// The table as released when this was built; a newer one fetched from the `npu` release is read first.
pub const BUILT_IN: &[u8] = include_bytes!("../../../../res/models/flow_scorer.trees");

#[derive(Debug)]
pub struct Trees {
    features: usize,
    base: f64,
    roots: Vec<u32>,
    nodes: Vec<Node>,
}

impl Trees {
    /// Reads the file's bytes; None where they are not a whole, consistent table.
    pub fn parse(b: &[u8]) -> Option<Self> {
        let u32_at = |o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?));
        if b.get(..4)? != b"DJGB" || u32_at(4)? != 1 {
            return None;
        }
        let (features, trees, count) = (u32_at(8)? as usize, u32_at(12)? as usize, u32_at(16)? as usize);
        let base = f64::from_le_bytes(b.get(20..28)?.try_into().ok()?);
        let roots = (0..trees).map(|i| u32_at(28 + 4 * i)).collect::<Option<Vec<_>>>()?;
        let at = 28 + 4 * trees;
        let nodes = (0..count)
            .map(|i| {
                let o = at + 16 * i;
                Some(Node {
                    feature: u32_at(o)?,
                    value: f32::from_bits(u32_at(o + 4)?),
                    left: u32_at(o + 8)?,
                    right: u32_at(o + 12)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let inside = |i: u32| (i as usize) < count;
        let sound = nodes
            .iter()
            .all(|n| n.feature == LEAF || ((n.feature as usize) < features && inside(n.left) && inside(n.right)));
        (sound && roots.iter().all(|&r| inside(r)) && b.len() == at + 16 * count).then_some(Self {
            features,
            base,
            roots,
            nodes,
        })
    }

    pub fn features(&self) -> usize {
        self.features
    }

    /// P(the positive class) for one row; a row shorter than the model's input scores 0.
    pub fn score(&self, x: &[f32]) -> f32 {
        if x.len() < self.features {
            return 0.0;
        }
        (1.0 / (1.0 + (-(self.base + self.lift(x))).exp())) as f32
    }

    /// The trees' sum for one row: its log odds over the table's base rate (0 for a short row).
    pub fn lift(&self, x: &[f32]) -> f64 {
        if x.len() < self.features {
            return 0.0;
        }
        let mut sum = 0.0;
        for &root in &self.roots {
            let mut n = self.nodes[root as usize];
            // Children are checked on load; the step cap guards a table with a loop in it.
            for _ in 0..self.nodes.len() {
                if n.feature == LEAF {
                    break;
                }
                let next = if x[n.feature as usize] <= n.value { n.left } else { n.right };
                n = self.nodes[next as usize];
            }
            sum += f64::from(n.value);
        }
        sum
    }

    /// The table's log odds for one row: its base rate plus the trees' sum.
    pub fn logit(&self, x: &[f32]) -> f64 {
        self.base + self.lift(x)
    }
}

/// One-vs-rest tables, one per class (`DJGM`: a count, then each `DJGB` table after its length), read as a softmax
/// over the classes' log odds: the technique and overlap priors that `technique_train.py` writes.
#[derive(Debug)]
pub struct Classes(Vec<Trees>);

impl Classes {
    pub fn parse(b: &[u8]) -> Option<Self> {
        let u32_at = |o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?) as usize);
        if b.get(..4)? != b"DJGM" || u32_at(4)? != 1 {
            return None;
        }
        let (mut at, mut out) = (12, Vec::new());
        for _ in 0..u32_at(8)? {
            let n = u32_at(at)?;
            out.push(Trees::parse(b.get(at + 4..at + 4 + n)?)?);
            at += 4 + n;
        }
        let one = out.first()?.features;
        (at == b.len() && out.iter().all(|t| t.features == one)).then_some(Self(out))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn features(&self) -> usize {
        self.0.first().map_or(0, Trees::features)
    }

    /// Each class's share for one row, summing to 1; empty for a row shorter than the tables' input.
    pub fn softmax(&self, x: &[f32]) -> Vec<f32> {
        if x.len() < self.features() {
            return Vec::new();
        }
        let l: Vec<f64> = self.0.iter().map(|t| t.logit(x)).collect();
        let top = l.iter().copied().fold(f64::MIN, f64::max);
        let e: Vec<f64> = l.iter().map(|v| (v - top).exp()).collect();
        let sum: f64 = e.iter().sum();
        e.iter().map(|v| (v / sum) as f32).collect()
    }

    /// [`Self::softmax`] into `out` (one slot a class, at most 16), allocating nothing; zeros for a short row.
    pub fn softmax_into(&self, x: &[f32], out: &mut [f32]) {
        out.fill(0.0);
        let n = self.0.len().min(out.len()).min(16);
        if x.len() < self.features() || n == 0 {
            return;
        }
        let mut l = [0f64; 16];
        for (v, t) in l.iter_mut().zip(&self.0[..n]) {
            *v = t.logit(x);
        }
        let top = l[..n].iter().copied().fold(f64::MIN, f64::max);
        let mut sum = 0.0;
        for v in &mut l[..n] {
            *v = (*v - top).exp();
            sum += *v;
        }
        for (o, v) in out.iter_mut().zip(&l[..n]) {
            *o = (v / sum) as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(nodes: &[(u32, f32, u32, u32)], roots: &[u32], base: f64) -> Vec<u8> {
        let mut b = b"DJGB".to_vec();
        for v in [1, 2, roots.len() as u32, nodes.len() as u32] {
            b.extend(v.to_le_bytes());
        }
        b.extend(base.to_le_bytes());
        roots.iter().for_each(|r| b.extend(r.to_le_bytes()));
        for &(f, v, l, r) in nodes {
            [f, v.to_bits(), l, r].iter().for_each(|x| b.extend(x.to_le_bytes()));
        }
        b
    }

    #[test]
    fn walks_and_sums_the_trees() {
        let b = table(&[(0, 0.5, 1, 2), (LEAF, 1.0, 0, 0), (LEAF, -1.0, 0, 0), (LEAF, 0.5, 0, 0)], &[0, 3], -0.5);
        let t = Trees::parse(&b).expect("table");
        let p = |s: f64| (1.0 / (1.0 + (-s).exp())) as f32;
        assert!((t.score(&[0.2, 0.0]) - p(1.0)).abs() < 1e-7);
        assert!((t.score(&[0.9, 0.0]) - p(-1.0)).abs() < 1e-7);
        assert!(Trees::parse(&b[..b.len() - 1]).is_none());
        assert!(Trees::parse(&table(&[(0, 0.5, 1, 9)], &[0], 0.0)).is_none());
    }

    /// The built-in table against onnxruntime's probabilities for the sklearn model.
    #[test]
    fn matches_the_trained_model() {
        let t = Trees::parse(BUILT_IN).expect("flow_scorer.trees reads");
        let rows: [([f32; 18], f32); 4] = [
            (
                [
                    0.02, 0.4, 0.85, 0.05, -1.5, 0.8, -0.3, -2.0, 0.1, 2.5, 0.02, -1.0, -6.0, -18.0, 10.2, -5.2, -20.0,
                    10.3,
                ],
                0.352_948_43,
            ),
            (
                [0.3, 0.1, 0.2, 0.5, 6.0, -4.0, 2.0, 5.0, -0.6, 7.0, -0.2, 4.0, -3.0, -25.0, 9.5, -7.0, -20.0, 8.9],
                0.045_378_03,
            ),
            (
                [1.0, 0.0, 0.6, 0.1, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -8.0, -15.0, 10.8, -8.0, -15.0, 10.8],
                0.346_444_25,
            ),
            (
                [0.0, 0.5, 0.95, 0.0, -0.2, 0.1, 0.0, 0.3, 0.02, 1.2, 0.01, 0.5, -4.0, -22.0, 9.9, -3.9, -21.7, 9.92],
                0.687_720_4,
            ),
        ];
        for (x, want) in rows {
            assert!((t.score(&x) - want).abs() < 1e-6, "{} vs {want}", t.score(&x));
        }
    }
}
