//! Depth maps fused into a grid of signed distances to the nearest surface (a TSDF), and the surface read back
//! out as triangles: a point per cell the surface crosses and a quad per crossed edge (surface nets), which
//! needs no case tables and gives the same room.

use super::{Lens, Mesh, Pose, V3};

/// A cube of the room cut into voxels, each holding a distance to the surface and how many looks agreed.
#[derive(Clone, Debug)]
pub struct Grid {
    pub origin: V3,
    pub voxel: f32,
    pub n: [usize; 3],
    dist: Vec<f32>,
    weight: Vec<f32>,
}

impl Grid {
    /// A grid from `origin` that is `n` voxels of `voxel` metres on each side.
    pub fn new(origin: V3, voxel: f32, n: [usize; 3]) -> Self {
        let all = n[0] * n[1] * n[2];
        Self { origin, voxel, n, dist: vec![1.0; all], weight: vec![0.0; all] }
    }

    fn idx(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.n[1] + y) * self.n[0] + x
    }

    fn centre(&self, x: usize, y: usize, z: usize) -> V3 {
        let at = [x, y, z];
        [0, 1, 2].map(|i| self.origin[i] + (at[i] as f32 + 0.5) * self.voxel)
    }

    /// Fuses one depth map (metres along the lens's axis, 0 where unknown), `w` pixels wide, seen from `pose`.
    pub fn fuse(&mut self, depth: &[f32], w: usize, lens: &Lens, pose: &Pose) {
        let h = depth.len() / w.max(1);
        let band = self.voxel * 3.0;
        for z in 0..self.n[2] {
            for y in 0..self.n[1] {
                for x in 0..self.n[0] {
                    let c = pose.local(self.centre(x, y, z));
                    if c[2] <= 0.05 {
                        continue;
                    }
                    let (u, v) = (lens.fx * c[0] / c[2] + lens.cx, lens.fy * c[1] / c[2] + lens.cy);
                    if u < 0.0 || v < 0.0 || u >= w as f32 || v >= h as f32 {
                        continue;
                    }
                    let d = depth[v as usize * w + u as usize];
                    let sdf = d - c[2];
                    if d <= 0.0 || sdf < -band {
                        continue;
                    }
                    let i = self.idx(x, y, z);
                    let (old, wt) = (self.dist[i], self.weight[i]);
                    self.dist[i] = (old * wt + (sdf / band).min(1.0)) / (wt + 1.0);
                    self.weight[i] = (wt + 1.0).min(64.0);
                }
            }
        }
    }

    /// The surfaces fused so far, only where every corner around them was seen.
    pub fn mesh(&self) -> Mesh {
        let [nx, ny, nz] = self.n;
        let seen = |x: usize, y: usize, z: usize| self.weight[self.idx(x, y, z)] > 0.0;
        let mut point = vec![u32::MAX; nx * ny * nz];
        let mut m = Mesh::default();
        for z in 0..nz.saturating_sub(1) {
            for y in 0..ny.saturating_sub(1) {
                for x in 0..nx.saturating_sub(1) {
                    let corner = |k: usize| (x + (k & 1), y + ((k >> 1) & 1), z + (k >> 2));
                    if !(0..8).all(|k| {
                        let (a, b, c) = corner(k);
                        seen(a, b, c)
                    }) {
                        continue;
                    }
                    let d: Vec<f32> = (0..8)
                        .map(|k| {
                            let (a, b, c) = corner(k);
                            self.dist[self.idx(a, b, c)]
                        })
                        .collect();
                    let (mut sum, mut cuts) = ([0.0f32; 3], 0.0);
                    for (a, b) in EDGES {
                        if (d[a] < 0.0) != (d[b] < 0.0) {
                            let t = d[a] / (d[a] - d[b]);
                            for (i, s) in sum.iter_mut().enumerate() {
                                let (pa, pb) = (((a >> i) & 1) as f32, ((b >> i) & 1) as f32);
                                *s += pa + (pb - pa) * t;
                            }
                            cuts += 1.0;
                        }
                    }
                    if cuts > 0.0 {
                        let c = self.centre(x, y, z);
                        point[self.idx(x, y, z)] = m.at.len() as u32;
                        m.at.push([0, 1, 2].map(|i| c[i] + self.voxel * sum[i] / cuts));
                    }
                }
            }
        }
        // A quad joins the four cells around each grid edge the surface crosses.
        for z in 1..nz.saturating_sub(1) {
            for y in 1..ny.saturating_sub(1) {
                for x in 1..nx.saturating_sub(1) {
                    let here = self.dist[self.idx(x, y, z)];
                    for axis in 0..3 {
                        let mut o = [x, y, z];
                        o[axis] += 1;
                        let i = self.idx(o[0], o[1], o[2]);
                        if self.weight[i] <= 0.0 || (here < 0.0) == (self.dist[i] < 0.0) {
                            continue;
                        }
                        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
                        let cell = |da: usize, db: usize| {
                            let mut c = [x, y, z];
                            c[a] -= da;
                            c[b] -= db;
                            point[self.idx(c[0], c[1], c[2])]
                        };
                        let q = [cell(0, 0), cell(1, 0), cell(1, 1), cell(0, 1)];
                        if q.contains(&u32::MAX) {
                            continue;
                        }
                        let q = if here < 0.0 { q } else { [q[0], q[3], q[2], q[1]] };
                        m.tris.extend([[q[0], q[1], q[2]], [q[0], q[2], q[3]]]);
                    }
                }
            }
        }
        m
    }
}

/// The 12 edges of a cell by its corners, corner bits being x, y and z.
const EDGES: [(usize, usize); 12] =
    [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)];

#[cfg(test)]
mod tests {
    use super::*;

    /// The distance along the lens axis from inside a box room to its walls, for every pixel.
    fn box_depth(room: V3, pose: &Pose, lens: &Lens, w: usize, h: usize) -> Vec<f32> {
        (0..w * h)
            .map(|i| {
                let r = pose.ray(lens, (i % w) as f32 + 0.5, (i / w) as f32 + 0.5);
                let t = (0..3)
                    .map(|k| {
                        let wall = if r[k] > 0.0 { room[k] } else { 0.0 };
                        if r[k].abs() < 1e-6 { f32::MAX } else { (wall - pose.at[k]) / r[k] }
                    })
                    .fold(f32::MAX, f32::min);
                t * super::super::dot(r, pose.axes[2])
            })
            .collect()
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_box_room_comes_back_as_its_walls() {
        let room = [4.0, 2.5, 3.0];
        let lens = Lens { fx: 40.0, fy: 40.0, cx: 40.0, cy: 30.0 };
        let mut g = Grid::new([-0.2; 3], 0.05, [88, 58, 68]);
        let eye = [2.0, 1.3, 1.5];
        let looks =
            [[4.0, 1.3, 1.5], [0.0, 1.3, 1.5], [2.0, 1.3, 3.0], [2.0, 1.3, 0.0], [2.0, 2.5, 1.6], [2.0, 0.0, 1.6]];
        let looks = looks.iter().chain(&[[4.0, 2.5, 3.0], [0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [0.0, 2.5, 3.0]]);
        for &target in looks {
            let p = Pose::look_at(eye, target);
            g.fuse(&box_depth(room, &p, &lens, 80, 60), 80, &lens, &p);
        }
        let m = g.mesh();
        assert!(m.tris.len() > 1000, "{} triangles", m.tris.len());
        let off = |p: &V3| (0..3).map(|k| p[k].abs().min((room[k] - p[k]).abs())).fold(f32::MAX, f32::min);
        let worst = m.at.iter().map(off).fold(0.0, f32::max);
        assert!(worst < 0.05, "a point {worst} m from any wall");
        let thin = m.decimate(0.2);
        assert!(thin.tris.len() * 4 < m.tris.len() && thin.at.iter().map(off).fold(0.0, f32::max) < 0.15);
    }
}
