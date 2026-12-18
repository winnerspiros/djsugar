//! Two fingers on the song's page: spread apart they pull the music video open to the whole screen, pinched
//! together they give it back to the page. The picture follows the fingers, then settles at one end.

/// How far apart the fingers must spread, as a share of where they started, for the video to fill the window.
const WHOLE: f32 = 1.6;
/// A spread or pinch past this share decides the way on release, whatever is nearer.
const DECIDES: f32 = 1.15;

/// Two fingers down together, where each started and where each is now.
#[derive(Clone, Copy, Debug)]
pub struct Pinch {
    pub ids: [u64; 2],
    start: [(f32, f32); 2],
    now: [(f32, f32); 2],
    /// Whether the video covered the window when the fingers came down.
    pub from_whole: bool,
    /// Whether a video showed on the page when they came down: without one the fingers move nothing.
    pub video: bool,
}

/// How many times the fingers' present distance is their starting one: above one spread, below pinched.
pub fn ratio(start: [(f32, f32); 2], now: [(f32, f32); 2]) -> f32 {
    let gap = |p: [(f32, f32); 2]| (p[0].0 - p[1].0).hypot(p[0].1 - p[1].1);
    // Fingers landing almost on each other give no distance to measure against.
    let from = gap(start).max(24.0);
    gap(now) / from
}

impl Pinch {
    pub fn new(a: (u64, (f32, f32)), b: (u64, (f32, f32)), from_whole: bool, video: bool) -> Self {
        Self { ids: [a.0, b.0], start: [a.1, b.1], now: [a.1, b.1], from_whole, video }
    }

    /// A finger of the two moved; others are not this gesture's.
    pub fn moved(&mut self, id: u64, at: (f32, f32)) -> bool {
        let Some(i) = self.ids.iter().position(|&k| k == id) else { return false };
        self.now[i] = at;
        true
    }

    pub fn ratio(&self) -> f32 {
        ratio(self.start, self.now)
    }

    /// How far grown the video is under the fingers: 0 where it stands on the page, 1 the whole window.
    pub fn follow(&self) -> f32 {
        let r = self.ratio();
        if self.from_whole { (r - 1.0 / WHOLE) / (1.0 - 1.0 / WHOLE) } else { (r - 1.0) / (WHOLE - 1.0) }
            .clamp(0.0, 1.0)
    }

    /// Let go: whether the video ends up over the whole window. A clear spread or pinch goes its way; a small
    /// one goes back to where it was, which is then also the nearer end.
    pub fn settle(&self) -> bool {
        let r = self.ratio();
        if self.from_whole { r > 1.0 / DECIDES } else { r > DECIDES }
    }
}

#[cfg(test)]
mod tests {
    use super::{Pinch, ratio};

    fn two(from_whole: bool) -> Pinch {
        Pinch::new((1, (400.0, 1000.0)), (2, (600.0, 1000.0)), from_whole, true)
    }

    #[test]
    fn the_ratio_is_the_spread_of_the_fingers() {
        assert!((ratio([(0.0, 0.0), (100.0, 0.0)], [(-50.0, 0.0), (150.0, 0.0)]) - 2.0).abs() < 1e-5);
        assert!((ratio([(0.0, 0.0), (0.0, 100.0)], [(0.0, 25.0), (0.0, 75.0)]) - 0.5).abs() < 1e-5);
        // Fingers landing on one spot do not make a small move look huge.
        assert!(ratio([(10.0, 10.0), (10.0, 10.0)], [(0.0, 10.0), (20.0, 10.0)]) < 1.0);
    }

    #[test]
    fn the_video_follows_a_spread_and_settles_at_the_nearer_end() {
        let mut g = two(false);
        assert_eq!(g.follow(), 0.0);
        assert!(!g.moved(9, (0.0, 0.0)), "a third finger is not the gesture's");
        g.moved(1, (350.0, 1000.0));
        g.moved(2, (650.0, 1000.0));
        assert!((g.follow() - 0.5 / 0.6).abs() < 1e-4, "a spread of half grows it most of the way");
        assert!(g.settle());
        g.moved(1, (390.0, 1000.0));
        g.moved(2, (610.0, 1000.0));
        assert!(g.follow() > 0.0 && !g.settle(), "a spread of a tenth follows, and falls back");
        g.moved(2, (800.0, 1000.0));
        assert_eq!(g.follow(), 1.0);
        // Pinched in from the whole window, it shrinks with the fingers and goes back on a clear pinch.
        let mut g = two(true);
        assert_eq!(g.follow(), 1.0);
        g.moved(1, (450.0, 1000.0));
        g.moved(2, (550.0, 1000.0));
        assert!(!g.settle());
        assert!(g.follow() < 0.01);
        g.moved(1, (410.0, 1000.0));
        g.moved(2, (590.0, 1000.0));
        assert!(g.follow() < 1.0 && g.settle(), "a pinch of a tenth keeps it whole");
    }
}
