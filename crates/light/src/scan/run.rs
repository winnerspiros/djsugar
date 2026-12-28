//! A room scan run frame by frame: each lamp flashed in turn and looked for, the rays to it gathered from every
//! place the phone stood, depth fused into the room, and the result kept per venue as one file.

use super::blob::{self, Grey};
use super::tsdf::Grid;
use super::{Lens, Mesh, Pose, V3, dot, triangulate, unit};

/// Where the tracker had the phone and the depth it saw, metres along the lens axis, 0 unknown.
#[derive(Clone, Debug)]
pub struct Depth {
    pub w: usize,
    pub metres: Vec<f32>,
    pub lens: Lens,
}

/// A small grey camera frame with its lens, and where a tracker can tell, the pose and depth that go with it.
#[derive(Clone, Debug)]
pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub grey: Vec<u8>,
    pub lens: Lens,
    pub pose: Option<Pose>,
    pub depth: Option<Depth>,
}

impl Frame {
    pub fn grey(&self) -> Grey<'_> {
        Grey { w: self.w, h: self.h, px: &self.grey }
    }
}

/// A lens of about 70 degrees across, for a camera that tells nothing of its own.
pub fn plain_lens(w: usize, h: usize) -> Lens {
    let f = w as f32 / (2.0 * 35f32.to_radians().tan());
    Lens { fx: f, fy: f, cx: w as f32 / 2.0, cy: h as f32 / 2.0 }
}

/// The box a room is taken to be with no tracker: 5 m square and 2.6 m high, the phone at its front at eye
/// height looking in.
pub const BOX: (V3, V3) = ([-2.5, 0.0, -2.5], [2.5, 2.6, 2.5]);

/// Where the phone is taken to stand in the box.
pub fn box_pose() -> Pose {
    Pose::look_at([0.0, 1.4, 2.0], [0.0, 1.4, -2.5])
}

/// Frames waited after a lamp is told to light before its lit frame is taken, and before the next dark one.
const LAG: u32 = 12;
const SETTLE: u32 = 6;
/// Looks a lamp needs from places this far apart before it is placed from them.
const LOOKS: usize = 3;
const APART: f32 = 0.4;
/// Directions the phone may face, for the coverage shown.
const FACINGS: usize = 12;

#[derive(Clone, Debug)]
enum Step {
    Dark(u32),
    Lit(u32, Vec<u8>),
}

/// What a scan has found of one lamp: the rays seen to it and where it was placed, if yet.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub rays: Vec<(V3, V3)>,
    pub at: Option<V3>,
}

/// A scan under way over `lamps` lamps.
#[derive(Clone, Debug)]
pub struct Scan {
    pub lamps: Vec<Found>,
    turn: usize,
    step: Step,
    grid: Grid,
    fused: usize,
    facing: [bool; FACINGS],
    tracked: bool,
}

impl Scan {
    pub fn new(lamps: usize) -> Self {
        let (lo, hi) = BOX;
        let voxel = 0.1;
        let n = [0, 1, 2].map(|i| ((hi[i] - lo[i]) / voxel).ceil() as usize + 2);
        Self {
            lamps: vec![Found::default(); lamps],
            turn: 0,
            step: Step::Dark(0),
            grid: Grid::new([lo[0] - voxel, lo[1] - voxel, lo[2] - voxel], voxel, n),
            fused: 0,
            facing: [false; FACINGS],
            tracked: false,
        }
    }

    /// The lamp being flashed now.
    pub fn turn(&self) -> usize {
        self.turn
    }

    /// Takes the next frame; `light(i, on)` lights lamp `i` or lets it go dark.
    pub fn feed(&mut self, f: &Frame, light: &mut dyn FnMut(usize, bool)) {
        if let Some(pose) = &f.pose {
            self.tracked = true;
            let ahead = pose.axes[2];
            let turn = ahead[0].atan2(-ahead[2]).rem_euclid(std::f32::consts::TAU);
            self.facing[(turn / std::f32::consts::TAU * FACINGS as f32) as usize % FACINGS] = true;
            if let Some(d) = &f.depth {
                self.grid.fuse(&d.metres, d.w, &d.lens, pose);
                self.fused += 1;
            }
        }
        if self.lamps.is_empty() {
            return;
        }
        self.step = match std::mem::replace(&mut self.step, Step::Dark(0)) {
            Step::Dark(n) if n < SETTLE => Step::Dark(n + 1),
            Step::Dark(_) => {
                light(self.turn, true);
                Step::Lit(0, f.grey.clone())
            }
            Step::Lit(n, dark) if n < LAG => Step::Lit(n + 1, dark),
            Step::Lit(_, dark) => {
                light(self.turn, false);
                self.saw(f, &dark);
                self.turn = (self.turn + 1) % self.lamps.len();
                Step::Dark(0)
            }
        };
    }

    fn saw(&mut self, f: &Frame, dark: &[u8]) {
        let Some(b) = blob::find(Grey { w: f.w, h: f.h, px: dark }, f.grey()) else { return };
        let pose = f.pose.unwrap_or_else(box_pose);
        let ray = (pose.at, pose.ray(&f.lens, b.u, b.v));
        let lamp = &mut self.lamps[self.turn];
        if f.pose.is_none() {
            lamp.at = exit(ray);
            return;
        }
        let far = |a: V3, b: V3| dot(super::sub(a, b), super::sub(a, b)).sqrt();
        if lamp.rays.iter().all(|r| far(r.0, ray.0) >= APART) {
            lamp.rays.push(ray);
        }
        if lamp.rays.len() >= LOOKS {
            lamp.at = triangulate(&lamp.rays);
        }
    }

    /// How far along the scan is, 0 to 1: half for the directions faced, half for the lamps placed.
    pub fn progress(&self) -> f32 {
        let placed = self.lamps.iter().filter(|l| l.at.is_some()).count() as f32 / self.lamps.len().max(1) as f32;
        if !self.tracked {
            return placed;
        }
        0.5 * self.coverage() + 0.5 * placed
    }

    /// The share of directions around the room the phone has faced.
    pub fn coverage(&self) -> f32 {
        self.facing.iter().filter(|&&f| f).count() as f32 / FACINGS as f32
    }

    /// The room as scanned: the fused surfaces, or with too few depth looks the plain box.
    pub fn finish(&self) -> Room {
        let mesh = if self.fused >= 3 { self.grid.mesh().decimate(0.15) } else { box_mesh(BOX) };
        Room { mesh, lamps: self.lamps.iter().map(|l| l.at).collect() }
    }
}

/// Where a ray from inside the box leaves it: a lamp seen with no tracker is on a wall or the ceiling.
fn exit((o, d): (V3, V3)) -> Option<V3> {
    let (lo, hi) = BOX;
    let d = unit(d);
    let t = (0..3)
        .filter(|&i| d[i].abs() > 1e-6)
        .map(|i| ((if d[i] > 0.0 { hi[i] } else { lo[i] }) - o[i]) / d[i])
        .fold(f32::INFINITY, f32::min);
    t.is_finite().then(|| [0, 1, 2].map(|i| o[i] + d[i] * t))
}

/// A box's floor and four walls, open above so a view from over it sees in.
pub fn box_mesh((lo, hi): (V3, V3)) -> Mesh {
    let at = (0..8).map(|i| [0, 1, 2].map(|k| if (i >> k) & 1 == 1 { hi[k] } else { lo[k] })).collect();
    let quads = [[0, 1, 5, 4], [0, 4, 6, 2], [1, 3, 7, 5], [0, 2, 3, 1], [4, 5, 7, 6]];
    let tris = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
    Mesh { at, tris }
}

/// A scanned room: its surfaces and each lamp's place, in the order the lamps were flashed.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    pub mesh: Mesh,
    pub lamps: Vec<Option<V3>>,
}

const MAGIC: &[u8; 4] = b"DJSR";

impl Room {
    /// The room as bytes: a mark, the lamps (NaN where unplaced), then the mesh.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend((self.lamps.len() as u32).to_le_bytes());
        for l in &self.lamps {
            out.extend(l.unwrap_or([f32::NAN; 3]).iter().flat_map(|f| f.to_le_bytes()));
        }
        out.extend(self.mesh.to_bytes());
        out
    }

    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        let rest = b.strip_prefix(MAGIC)?;
        let n = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let body = rest.get(4..4 + n.checked_mul(12)?)?;
        let lamps = body
            .as_chunks::<12>()
            .0
            .iter()
            .map(|c| {
                let p = [0, 1, 2].map(|k| f32::from_le_bytes([c[k * 4], c[k * 4 + 1], c[k * 4 + 2], c[k * 4 + 3]]));
                p.iter().all(|v| v.is_finite()).then_some(p)
            })
            .collect();
        Some(Self { lamps, mesh: Mesh::from_bytes(&rest[4 + n * 12..])? })
    }

    /// The file a venue's scan is kept in under `dir`, by its name.
    pub fn path(dir: &std::path::Path, venue: &str) -> std::path::PathBuf {
        let name: String = venue.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
        dir.join(format!("{name}.room"))
    }

    pub fn save(&self, dir: &std::path::Path, venue: &str) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        std::fs::write(Self::path(dir, venue), self.to_bytes())
    }

    pub fn load(dir: &std::path::Path, venue: &str) -> Option<Self> {
        Self::from_bytes(&std::fs::read(Self::path(dir, venue)).ok()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 160;
    const H: usize = 120;

    /// What the camera at `pose` sees: a dim room, and each lit lamp as a bright spot where it projects.
    fn shot(pose: &Pose, lamps: &[V3], lit: Option<usize>) -> Frame {
        let lens = plain_lens(W, H);
        let mut grey: Vec<u8> = (0..W * H).map(|i| 50 + (i * 7919 % 5) as u8).collect();
        if let Some(c) = lit.map(|i| pose.local(lamps[i])).filter(|c| c[2] > 0.1) {
            let (x, y) = (lens.fx * c[0] / c[2] + lens.cx, lens.fy * c[1] / c[2] + lens.cy);
            for (i, p) in grey.iter_mut().enumerate() {
                let (u, v) = ((i % W) as f32 + 0.5, (i / W) as f32 + 0.5);
                *p = p.saturating_add((180.0 * (-((u - x).powi(2) + (v - y).powi(2)) / 6.0).exp()) as u8);
            }
        }
        // The back wall 4.5 m off along the view, for the depth looks.
        let depth = Depth { w: W, metres: vec![4.5; W * H], lens };
        Frame { w: W, h: H, grey, lens, pose: Some(*pose), depth: Some(depth) }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_scan_of_synthetic_frames_places_each_lamp_and_is_kept_per_venue() {
        let lamps = [[-1.0, 2.3, -2.0], [1.2, 2.0, -1.5]];
        let target = [0.0, 1.8, -2.0];
        let places = [[-1.0, 1.4, 1.8], [0.0, 1.5, 2.0], [1.0, 1.4, 1.8], [1.6, 1.3, 1.0]];
        let mut scan = Scan::new(lamps.len());
        let mut lit = None;
        for at in places {
            let pose = Pose::look_at(at, target);
            for _ in 0..2 * (SETTLE + LAG + 2) as usize {
                let f = shot(&pose, &lamps, lit);
                scan.feed(&f, &mut |i, on| lit = on.then_some(i));
            }
        }
        for (got, want) in scan.lamps.iter().zip(lamps) {
            let got = got.at.expect("placed");
            let miss = dot(super::super::sub(got, want), super::super::sub(got, want)).sqrt();
            assert!(miss < 0.15, "{got:?} is {miss} m from {want:?}");
        }
        assert!(scan.progress() > 0.5 && scan.coverage() > 0.0);
        let room = scan.finish();
        assert!(!room.mesh.tris.is_empty());
        let dir = std::env::temp_dir().join(format!("djsugar-room-{}", std::process::id()));
        room.save(&dir, "Club 7").unwrap();
        assert_eq!(Room::load(&dir, "Club 7"), Some(room));
        assert_eq!(Room::load(&dir, "Elsewhere"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn with_no_tracker_a_lamp_lands_on_the_box() {
        let lamp = [0.8, 2.6, -1.0];
        let mut scan = Scan::new(1);
        let mut lit = None;
        for _ in 0..SETTLE + LAG + 3 {
            let mut f = shot(&box_pose(), &[lamp], lit);
            (f.pose, f.depth) = (None, None);
            scan.feed(&f, &mut |i, on| lit = on.then_some(i));
        }
        let got = scan.lamps[0].at.expect("placed on the box");
        assert!((got[1] - 2.6).abs() < 0.01 && (got[0] - 0.8).abs() < 0.2, "{got:?}");
        assert_eq!(scan.finish().mesh, box_mesh(BOX));
    }
}
