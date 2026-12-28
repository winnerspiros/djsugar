//! The room seen through the phone's camera: lamps found by flashing them one at a time, placed in 3D from
//! several views, the room's surfaces fused from depth into a mesh, and how much the crowd moves.

pub mod blob;
pub mod crowd;
pub mod run;
pub mod tsdf;

/// A point or direction in metres: x right, y up, z towards the crowd, as on the stage.
pub type V3 = [f32; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(a: V3) -> V3 {
    let l = dot(a, a).sqrt().max(1e-9);
    [a[0] / l, a[1] / l, a[2] / l]
}

/// A camera's lens in pixels: focal lengths and centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    pub fx: f32,
    pub fy: f32,
    pub cx: f32,
    pub cy: f32,
}

/// Where a camera was: its place and its axes in the room (right, down, forward), as the tracker gave them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub at: V3,
    pub axes: [V3; 3],
}

impl Pose {
    /// A camera at `at` looking at `target`, with the room's up kept up.
    pub fn look_at(at: V3, target: V3) -> Self {
        let f = unit(sub(target, at));
        let up = if f[1].abs() > 0.99 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
        let r = unit(cross(f, up));
        Self { at, axes: [r, cross(f, r), f] }
    }

    /// The room point `p` in the camera's frame: x right, y down, z forward.
    pub fn local(&self, p: V3) -> V3 {
        let d = sub(p, self.at);
        [dot(d, self.axes[0]), dot(d, self.axes[1]), dot(d, self.axes[2])]
    }

    /// The direction in the room that pixel `(u, v)` looks along.
    pub fn ray(&self, lens: &Lens, u: f32, v: f32) -> V3 {
        let (x, y) = ((u - lens.cx) / lens.fx, (v - lens.cy) / lens.fy);
        let [r, d, f] = self.axes;
        unit([0, 1, 2].map(|i| r[i] * x + d[i] * y + f[i]))
    }
}

/// The point nearest every ray `(origin, unit direction)` in the least-squares sense: a lamp seen from several
/// places. `None` with fewer than two rays or when they are all near parallel.
pub fn triangulate(rays: &[(V3, V3)]) -> Option<V3> {
    let (mut a, mut b) = ([[0.0f64; 3]; 3], [0.0f64; 3]);
    for &(o, d) in rays {
        for i in 0..3 {
            for j in 0..3 {
                let m = f64::from(u8::from(i == j)) - f64::from(d[i]) * f64::from(d[j]);
                a[i][j] += m;
                b[i] += m * f64::from(o[j]);
            }
        }
    }
    let det = |m: &[[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(&a);
    if rays.len() < 2 || d.abs() < 1e-6 {
        return None;
    }
    // Cramer's rule: a 3x3 system needs nothing more.
    Some([0, 1, 2].map(|k| {
        let mut m = a;
        for (row, &v) in m.iter_mut().zip(&b) {
            row[k] = v;
        }
        (det(&m) / d) as f32
    }))
}

/// A room's surfaces as triangles, for the stage view to draw and light.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub at: Vec<V3>,
    pub tris: Vec<[u32; 3]>,
}

impl Mesh {
    /// The mesh as bytes, to keep with a venue: counts, then little-endian floats and indices.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + self.at.len() * 12 + self.tris.len() * 12);
        out.extend((self.at.len() as u32).to_le_bytes());
        out.extend((self.tris.len() as u32).to_le_bytes());
        out.extend(self.at.iter().flatten().flat_map(|f| f.to_le_bytes()));
        out.extend(self.tris.iter().flatten().flat_map(|i| i.to_le_bytes()));
        out
    }

    /// A mesh kept by `to_bytes`; `None` when cut short or naming a point it lacks.
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        let word = |i: usize| Some(u32::from_le_bytes(b.get(i * 4..i * 4 + 4)?.try_into().ok()?));
        let (n, t) = (word(0)? as usize, word(1)? as usize);
        if b.len() != 8 + (n + t) * 12 {
            return None;
        }
        let at = (0..n).map(|p| [0, 1, 2].map(|k| f32::from_bits(word(2 + p * 3 + k).unwrap_or(0)))).collect();
        let tris: Vec<[u32; 3]> =
            (0..t).map(|p| [0, 1, 2].map(|k| word(2 + n * 3 + p * 3 + k).unwrap_or(u32::MAX))).collect();
        tris.iter().flatten().all(|&i| (i as usize) < n).then_some(Self { at, tris })
    }

    /// Merges the points in each `cell`-sized cube into one, dropping triangles that collapse: a cheap mesh
    /// for the GPU from a fine scan.
    pub fn decimate(&self, cell: f32) -> Self {
        let mut ids = std::collections::HashMap::new();
        let mut sums: Vec<(V3, f32)> = Vec::new();
        let remap: Vec<u32> = self
            .at
            .iter()
            .map(|p| {
                let key = p.map(|c| (c / cell).floor() as i32);
                let id = *ids.entry(key).or_insert_with(|| {
                    sums.push(([0.0; 3], 0.0));
                    sums.len() as u32 - 1
                });
                let s = &mut sums[id as usize];
                s.0 = [s.0[0] + p[0], s.0[1] + p[1], s.0[2] + p[2]];
                s.1 += 1.0;
                id
            })
            .collect();
        let mut seen = std::collections::HashSet::new();
        let tris = self
            .tris
            .iter()
            .map(|t| t.map(|i| remap[i as usize]))
            .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
            .filter(|t| {
                let mut k = *t;
                k.sort_unstable();
                seen.insert(k)
            })
            .collect();
        Self { at: sums.iter().map(|(s, n)| s.map(|c| c / n)).collect(), tris }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LENS: Lens = Lens { fx: 500.0, fy: 500.0, cx: 320.0, cy: 240.0 };

    fn project(pose: &Pose, p: V3) -> (f32, f32) {
        let c = pose.local(p);
        (LENS.fx * c[0] / c[2] + LENS.cx, LENS.fy * c[1] / c[2] + LENS.cy)
    }

    #[test]
    fn a_lamp_seen_three_times_lands_within_10cm() {
        let lamp = [1.2, 2.6, -1.5];
        let poses = [[0.0, 1.5, 2.0], [1.5, 1.4, 1.5], [-1.0, 1.6, 1.0]].map(|at| Pose::look_at(at, [0.0, 2.0, -1.0]));
        // Each view's blob off by up to 2 px, as a real finder is.
        let rays: Vec<_> = poses
            .iter()
            .zip([(1.5, -2.0), (-2.0, 1.0), (2.0, 2.0)])
            .map(|(p, (du, dv))| {
                let (u, v) = project(p, lamp);
                (p.at, p.ray(&LENS, u + du, v + dv))
            })
            .collect();
        let got = triangulate(&rays).unwrap();
        let miss = dot(sub(got, lamp), sub(got, lamp)).sqrt();
        assert!(miss < 0.1, "{got:?} is {miss} m off");
        assert_eq!(triangulate(&rays[..1]), None);
    }

    #[test]
    fn a_mesh_is_kept_and_thinned() {
        let m = Mesh {
            at: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.01, 0.0, 0.0]],
            tris: vec![[0, 1, 2], [1, 2, 3]],
        };
        assert_eq!(Mesh::from_bytes(&m.to_bytes()), Some(m.clone()));
        assert_eq!(Mesh::from_bytes(&m.to_bytes()[..20]), None);
        let thin = m.decimate(0.1);
        assert_eq!((thin.at.len(), thin.tris.len()), (3, 1));
    }
}
