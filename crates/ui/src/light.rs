//! The music's pictures in high range: drawn into a half-float picture, their bright parts spread by a bloom chain
//! and by rays from the key light through a haze the bass thickens, then tone mapped onto the page. What each tier
//! pays for, the sizes of its pictures, and the choice of tier from the GPU's measured time.

use crate::Quad;
use crate::frame::srgb_to_linear;

/// How much of the light's work frames can afford, from least to most.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    /// Drawn straight onto the page at half size each way, tone mapped in the pictures' own shader.
    Bare,
    /// In high range at three quarters size, a four-level bloom from a quarter of the screen, rays from an eighth.
    Lean,
    /// In high range at full size, a five-level bloom from half the screen, rays from a quarter, edges smoothed.
    #[default]
    Full,
}

/// The GPU time a frame may take at 120 Hz with room left for the page, in ms.
const BUDGET: f32 = 6.0;
/// Under this share of the budget for long enough, a frame can afford the tier above.
const RISE: f32 = 0.45;
/// Seconds over the budget before stepping down.
const DOWN: f32 = 0.25;
/// Seconds well under it before stepping up, at first; doubled each time a step up had to be taken back.
const CALM: f32 = 3.0;
const CALMEST: f32 = CALM * 16.0;
/// The most one reading counts for, so that one after a long pause does not step at once.
const LONGEST: f32 = 0.5;

impl Tier {
    /// How many times smaller each way the pictures are drawn at this tier.
    pub(crate) fn shrink(self) -> f32 {
        match self {
            Tier::Bare => 2.0,
            Tier::Lean => 4.0 / 3.0,
            Tier::Full => 1.0,
        }
    }

    /// Whether the pictures go through the high-range picture and its passes.
    pub(crate) fn high(self) -> bool {
        self != Tier::Bare
    }

    /// Halvings from the screen to the bloom's first level, and its levels.
    fn bloom(self) -> (u32, usize) {
        if self == Tier::Full { (1, 5) } else { (2, 4) }
    }

    fn down(self) -> Self {
        if self == Tier::Full { Tier::Lean } else { Tier::Bare }
    }

    fn up(self) -> Self {
        if self == Tier::Bare { Tier::Lean } else { Tier::Full }
    }
}

/// Picks the tier from the GPU's time: down soon after frames go over the budget, up only after a long calm.
#[derive(Clone, Copy, Debug)]
pub struct Tiers {
    tier: Tier,
    over: f32,
    under: f32,
    calm: f32,
    /// Whether the last step was up, so that a step straight back down makes the next wait longer.
    rose: bool,
}

impl Default for Tiers {
    fn default() -> Self {
        Self { tier: Tier::Full, over: 0.0, under: 0.0, calm: CALM, rose: false }
    }
}

impl Tiers {
    pub fn tier(&self) -> Tier {
        self.tier
    }

    /// Takes the GPU's time over `frames` frames that drew the pictures, in ns, read over the last `secs` seconds,
    /// and gives the tier to draw at.
    pub fn heed(&mut self, frames: u32, ns: u64, secs: f32) -> Tier {
        if frames == 0 {
            return self.tier;
        }
        let ms = ns as f32 / frames as f32 / 1e6;
        let secs = secs.clamp(0.0, LONGEST);
        if ms > BUDGET {
            (self.over, self.under) = (self.over + secs, 0.0);
            if self.over >= DOWN && self.tier != Tier::Bare {
                (self.tier, self.over) = (self.tier.down(), 0.0);
                if self.rose {
                    self.calm = (self.calm * 2.0).min(CALMEST);
                }
                self.rose = false;
            }
        } else if ms < BUDGET * RISE {
            (self.over, self.under) = (0.0, self.under + secs);
            if self.under >= self.calm && self.tier != Tier::Full {
                (self.tier, self.under, self.rose) = (self.tier.up(), 0.0, true);
            }
        } else {
            (self.over, self.under) = (0.0, 0.0);
        }
        self.tier
    }
}

/// The sizes of the pictures a tier draws into for a screen of `size`: the high-range picture, each bloom level
/// from the largest, and the rays' picture, which is as large as the second level and drawn from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) scene: (u32, u32),
    pub(crate) levels: Vec<(u32, u32)>,
}

impl Plan {
    /// For a screen of `size` at `tier`, the pictures drawn `shrink` times smaller again on a hot phone.
    pub(crate) fn new((w, h): (u32, u32), tier: Tier, shrink: u32) -> Self {
        let by = tier.shrink() * shrink.max(1) as f32;
        let scene = (((w as f32 / by).ceil() as u32).max(1), ((h as f32 / by).ceil() as u32).max(1));
        let (first, count) = tier.bloom();
        let levels = (0..count as u32).map(|n| ((w >> (first + n)).max(1), (h >> (first + n)).max(1))).collect();
        Self { scene, levels }
    }

    pub(crate) fn rays(&self) -> (u32, u32) {
        self.levels[1]
    }
}

/// What post.wgsl's passes are told: see `Light` there.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Lit {
    at: [f32; 4],
    levels: [f32; 4],
    key: [f32; 4],
    more: [f32; 4],
}

/// Where the pictures' key light stands, in their own units: above and to the left, beyond the top.
const KEY: (f32, f32) = (-0.35, -1.55);

impl Lit {
    /// From the last of the music's pictures in `quads` on a window of `size`; `turn` takes a window's pixel to
    /// the screen's picture's.
    pub(crate) fn new(quads: &[Quad], size: (u32, u32), tier: Tier, turn: impl Fn((f32, f32)) -> (f32, f32)) -> Self {
        let Some(q) = quads.iter().rev().find(|q| q.radial > 1.5) else { return Self::default() };
        let [x, y, w, h] = q.rect;
        let middle = f32::from(q.stroke.to_le_bytes()[3]) / 255.0;
        let side = (w.min(h) * 0.5).max(1.0);
        let t = q.border;
        let key = (KEY.0 + 0.08 * (t * 0.07).sin(), KEY.1);
        let (lx, ly) = turn((x + w * 0.5 + key.0 * side, y + middle * h + key.1 * side));
        let (sw, sh) = turn_size(size, &turn);
        let levels = q.arc.to_le_bytes().map(|b| f32::from(b) / 255.0);
        let [r, g, b, _] = q.fill.to_le_bytes().map(|c| srgb_to_linear(f64::from(c) / 255.0) as f32);
        // The key's colour as the pictures' shader lights them: the cover's own, two thirds white.
        let keyed = [r, g, b].map(|c| (c + (1.0 - c) * 0.6) * (0.85 + levels[3] * 0.6));
        let bloom = if tier == Tier::Full { 0.12 } else { 0.14 };
        let haze = 0.025 + 0.16 * levels[0] * levels[0] + 0.04 * levels[3];
        Self {
            at: [lx / sw, ly / sh, 0.25 + 0.45 * levels[0], t],
            levels,
            key: [keyed[0], keyed[1], keyed[2], bloom],
            more: [f32::from(u8::from(tier == Tier::Full)), 1.0, 0.5, haze],
        }
    }
}

/// The size of the screen's picture: the window's, turned.
fn turn_size((w, h): (u32, u32), turn: &impl Fn((f32, f32)) -> (f32, f32)) -> (f32, f32) {
    let (a, b) = turn((0.0, 0.0));
    let (c, d) = turn((w as f32, h as f32));
    ((a - c).abs().max(1.0), (b - d).abs().max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One reading of `ms` a frame over ten frames, taken over `secs`.
    fn read(t: &mut Tiers, ms: u64, secs: f32) -> Tier {
        t.heed(10, ms * 10_000_000, secs)
    }

    #[test]
    fn a_slow_gpu_steps_down_soon_and_back_up_only_after_a_calm() {
        let mut t = Tiers::default();
        assert_eq!(read(&mut t, 9, 0.1), Tier::Full, "a moment over budget is not enough");
        assert_eq!(read(&mut t, 9, 0.2), Tier::Lean, "a quarter second over it is");
        assert_eq!(read(&mut t, 9, 0.25), Tier::Bare);
        assert_eq!(read(&mut t, 9, 0.25), Tier::Bare, "nothing below bare");
        assert_eq!(read(&mut t, 4, 5.0), Tier::Bare, "within budget but not well under it: kept");
        for _ in 0..4 {
            assert_eq!(read(&mut t, 2, 0.5), Tier::Bare);
        }
        assert_eq!(read(&mut t, 2, 60.0), Tier::Bare, "a reading after a long pause counts for half a second");
        assert_eq!(read(&mut t, 2, 0.5), Tier::Lean, "three seconds well under it: up one");
        assert_eq!(t.heed(0, 0, 1.0), Tier::Lean, "no frames, no change");
    }

    #[test]
    fn a_step_up_taken_straight_back_waits_twice_as_long_next_time() {
        let mut t = Tiers::default();
        read(&mut t, 9, 0.25);
        let calm = |t: &mut Tiers, secs: f32| (0..(secs * 2.0) as u32).map(|_| read(t, 2, 0.5)).last();
        assert_eq!(calm(&mut t, CALM), Some(Tier::Full));
        assert_eq!(read(&mut t, 9, 0.25), Tier::Lean, "too dear after all");
        assert_eq!(calm(&mut t, CALM), Some(Tier::Lean), "the calm asked for has doubled");
        assert_eq!(calm(&mut t, CALM), Some(Tier::Full));
        // Hovering about the budget, now over and now under, never flips the tier each frame.
        let mut flips = 0;
        for n in 0..2000 {
            let was = t.tier();
            read(&mut t, if n % 2 == 0 { 7 } else { 2 }, 0.2);
            flips += u32::from(t.tier() != was);
        }
        assert_eq!(flips, 0);
    }

    #[test]
    fn each_tier_draws_smaller_pictures_than_the_one_above() {
        let screen = (1080, 2316);
        let full = Plan::new(screen, Tier::Full, 1);
        assert_eq!(full.scene, screen);
        assert_eq!(full.levels, [(540, 1158), (270, 579), (135, 289), (67, 144), (33, 72)]);
        assert_eq!(full.rays(), (270, 579), "rays from a quarter of the screen");
        let lean = Plan::new(screen, Tier::Lean, 1);
        assert_eq!(lean.scene, (810, 1737));
        assert_eq!(lean.levels, [(270, 579), (135, 289), (67, 144), (33, 72)], "the bloom at half the full's size");
        assert_eq!(Plan::new(screen, Tier::Lean, 2).scene, (405, 869), "a hot phone shrinks it again");
        let px = |p: &Plan| p.scene.0 * p.scene.1 + p.levels.iter().map(|l| l.0 * l.1).sum::<u32>();
        assert!(px(&lean) * 3 < px(&full) * 2, "the lean tier draws under two thirds of the full's pixels");
        assert!(Tier::Full.high() && Tier::Lean.high() && !Tier::Bare.high());
    }

    #[test]
    fn the_rays_come_from_the_key_light_above_the_picture_and_thicken_with_the_bass() {
        let mut q = Quad { rect: [0.0, 0.0, 1000.0, 2000.0], radial: 2.4, ..Default::default() };
        q.stroke = 0x8000_0000;
        q.arc = u32::from_le_bytes([255, 0, 0, 0]);
        let lit = Lit::new(&[q], (1000, 2000), Tier::Full, |p| p);
        assert!(lit.at[0] > 0.2 && lit.at[0] < 0.5, "left of the middle: {:?}", lit.at);
        assert!(lit.at[1] < 0.2, "near or beyond the top: {:?}", lit.at);
        q.arc = 0;
        let calm = Lit::new(&[q], (1000, 2000), Tier::Full, |p| p);
        assert!(lit.at[2] > calm.at[2] && lit.more[3] > calm.more[3], "rays and haze grow with the bass");
        assert_eq!(lit.more[0], 1.0, "edges smoothed at the full tier");
        assert_eq!(Lit::new(&[q], (1000, 2000), Tier::Lean, |p| p).more[0], 0.0);
        let turned = Lit::new(&[q], (1000, 2000), Tier::Full, |(x, y)| (2000.0 - y, x));
        assert!((turned.at[0] - (1.0 - calm.at[1])).abs() < 1e-4, "a turned screen turns the light with it");
        assert_eq!(Lit::new(&[], (10, 10), Tier::Full, |p| p), Lit::default(), "no pictures, nothing lit");
    }
}
