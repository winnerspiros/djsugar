//! What lies behind glass, as both renderers make it: the part of the screen the panes look at, the passes that
//! blur it, and when the pictures for it are made anew or let go.

use crate::Pane;

/// How often the scene is halved: a light frost, about twelve pixels wide.
pub(crate) const HALVES: usize = 3;
/// Which of the halved pictures the panes look through, after the smaller ones were doubled back into it.
pub(crate) const SEEN: usize = 1;

/// How long a window's size has to rest before the pictures behind glass are made at exactly it: while a window is
/// dragged to a new size, larger ones are used in part, as making them anew is a stall at each size.
pub(crate) const RESIZE_REST: std::time::Duration = std::time::Duration::from_millis(300);
/// The pictures made while the size moves are this many pixels larger, rounded up, so a growing window outgrows
/// them only every so often.
const RESIZE_SLACK: u32 = 256;

/// How many texels round the part looked at are copied from the screen too: the halving reads one beyond it.
const MARGIN: u32 = 12;

/// How far beyond its edge a pane looks: its bend, and the width of the frost.
const REACH: f32 = 40.0;

/// How long the pictures behind glass are kept with no pane: making them again is four pictures the size of the
/// screen, a stall of a frame or more on a phone.
const KEPT: std::time::Duration = std::time::Duration::from_secs(20);

/// The part of a window of `size` that `panes` look at, as x, y, width and height in whole pixels.
pub(crate) fn looked_at(panes: &[Pane], (w, h): (u32, u32)) -> [u32; 4] {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, 0.0f32, 0.0f32);
    for p in panes {
        let reach = REACH + p.bend;
        // A pane's drops lie outside its own edge.
        let drops = p.drops.iter().filter(|d| d[2] > 0.0);
        let boxes = drops.map(|d| [d[0] - d[2], d[1] - d[2], d[2] * 2.0, d[2] * 2.0]).chain([p.rect]);
        for [x, y, pw, ph] in boxes {
            (x0, y0) = (x0.min(x - reach), y0.min(y - reach));
            (x1, y1) = (x1.max(x + pw + reach), y1.max(y + ph + reach));
        }
    }
    let (x0, y0) = ((x0.max(0.0) as u32).min(w), (y0.max(0.0) as u32).min(h));
    let (x1, y1) = ((x1.max(0.0).ceil() as u32).min(w), (y1.max(0.0).ceil() as u32).min(h));
    [x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)]
}

/// `part` of the window, in the pixels of a picture halved `times` and of `size`, a few more taken on each side.
fn halved([x, y, w, h]: [u32; 4], times: u32, size: (u32, u32)) -> [u32; 4] {
    let (x0, y0) = ((x >> times).saturating_sub(2), (y >> times).saturating_sub(2));
    let (x1, y1) = ((((x + w) >> times) + 3).min(size.0), (((y + h) >> times) + 3).min(size.1));
    [x0.min(size.0), y0.min(size.1), x1.saturating_sub(x0), y1.saturating_sub(y0)]
}

/// What the shaders are told of a picture `cap` big whose top left `used` is in use: the share of the picture it
/// is, and the last place within it to sample, so nothing beyond it bleeds in.
pub(crate) fn fit(cap: (u32, u32), used: (u32, u32)) -> [f32; 4] {
    let (cw, ch) = (cap.0.max(1) as f32, cap.1.max(1) as f32);
    let (uw, uh) = (used.0.max(1) as f32, used.1.max(1) as f32);
    [uw / cw, uh / ch, (uw - 0.5) / cw, (uh - 0.5) / ch]
}

/// The size in use of the scene of `size` halved `times`.
pub(crate) fn halved_size(size: (u32, u32), times: usize) -> (u32, u32) {
    (size.0 >> times, size.1 >> times)
}

/// The part of the screen copied into the scene for the part `seen` to be blurred, with the texels the first
/// halving samples round its edge; none when it is empty.
pub(crate) fn copied([x, y, w, h]: [u32; 4], size: (u32, u32)) -> Option<[u32; 4]> {
    let (x0, y0) = (x.saturating_sub(MARGIN), y.saturating_sub(MARGIN));
    let (x1, y1) = ((x + w + MARGIN).min(size.0), (y + h + MARGIN).min(size.1));
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
}

/// One pass of the frost: from picture `from` to picture `to` (0 the scene, n the scene halved n times), doubling
/// back when `up`, over `within` of the target, of which `used` is in use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) up: bool,
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) used: (u32, u32),
    pub(crate) within: [u32; 4],
}

/// The frost's passes over the part `seen` of a scene of `size`: halved down to the smallest, then doubled back to
/// the one the panes look through. Only that part is worked on: a bar of glass costs a bar's worth, not a page's.
pub(crate) fn frost(seen: [u32; 4], size: (u32, u32)) -> impl Iterator<Item = Step> {
    let step = move |up, from, to: usize| {
        let used = halved_size(size, to);
        Step { up, from, to, used, within: halved(seen, to as u32, used) }
    };
    let down = (1..=HALVES).map(move |n| step(false, n - 1, n));
    down.chain((SEEN + 1..HALVES).rev().map(move |n| step(true, n + 1, n)))
}

/// When the pictures behind glass are made and let go.
#[derive(Debug, Default)]
pub(crate) struct Keeping {
    /// Since when no frame had a pane: the pictures are kept a while, as glass comes and goes with a page's sheets.
    unused: Option<std::time::Instant>,
    /// When the window's size last changed under the pictures.
    moved: Option<std::time::Instant>,
    /// How often the pictures behind glass were made.
    pub(crate) rebuilt: u32,
}

impl Keeping {
    /// For a frame with panes at `size`, given the pictures had (how big, and how much in use): the size to make
    /// them at anew, or none while they do.
    pub(crate) fn remake(&mut self, had: Option<((u32, u32), (u32, u32))>, size: (u32, u32)) -> Option<(u32, u32)> {
        self.unused = None;
        if had.is_some_and(|(_, used)| used != size) {
            self.moved = Some(std::time::Instant::now());
        }
        let resting = self.moved.is_none_or(|at| at.elapsed() >= RESIZE_REST);
        let outgrown =
            |(cap, _): ((u32, u32), (u32, u32))| cap.0 < size.0 || cap.1 < size.1 || (resting && cap != size);
        if had.is_some_and(|h| !outgrown(h)) {
            return None;
        }
        self.rebuilt += 1;
        let up = |n: u32| if resting { n } else { n.next_multiple_of(RESIZE_SLACK) };
        Some((up(size.0), up(size.1)))
    }

    /// For a frame with no pane: whether the pictures have gone unused long enough to be let go.
    pub(crate) fn rest(&mut self) -> bool {
        self.unused.get_or_insert_with(std::time::Instant::now).elapsed() >= KEPT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(rect: [f32; 4]) -> Pane {
        Pane { rect, radius: 20.0, there: 1.0, bend: 16.0, curve: 10.0, tint: 0, shade: 0, drops: [[0.0; 4]; 2] }
    }

    #[test]
    fn a_bar_of_glass_is_blurred_as_a_bar() {
        let seen = looked_at(&[pane([100.0, 1800.0, 800.0, 120.0])], (1080, 2400));
        assert_eq!(seen, [44, 1744, 912, 232]);
        // Halved, it still covers what the pane looks at, and stays within the picture.
        let [x, y, w, h] = halved(seen, 2, (270, 600));
        assert!(x * 4 <= 44 && (x + w) * 4 >= 44 + 912 && y * 4 <= 1744 && (y + h) * 4 >= 1744 + 232);
        assert!(x + w <= 270 && y + h <= 600);
    }

    #[test]
    fn glass_at_the_edge_stays_on_the_page() {
        assert_eq!(looked_at(&[pane([-30.0, 2300.0, 1200.0, 200.0])], (1080, 2400)), [0, 2244, 1080, 156]);
        assert_eq!(looked_at(&[], (1080, 2400))[2..], [0, 0]);
    }

    #[test]
    fn the_frost_halves_three_times_and_doubles_back_once() {
        let steps: Vec<_> = frost([0, 0, 64, 64], (1080, 2400)).map(|s| (s.up, s.from, s.to)).collect();
        assert_eq!(steps, [(false, 0, 1), (false, 1, 2), (false, 2, 3), (true, 3, 2)]);
    }
}
