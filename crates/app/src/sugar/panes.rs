//! The DJ view's three bands, the waveforms over the decks over the library, and the dividers dragged between
//! them; the sidebar's dragged edge. Plain sums on a few numbers, so a frame of dragging costs what a still one does.

use sugar_layout::Rect;

/// The waveforms, the decks with the mixer, the library.
pub const BANDS: usize = 3;
/// The strip a divider takes between two bands; a band dragged to nothing leaves it to be pulled back by.
pub const DIVIDER: f32 = 6.0;
/// How far into a band a divider still answers, for a finger.
pub const GRAB: f32 = 9.0;
/// A divider let go this close to where it starts out goes there.
pub const SNAP: f32 = 14.0;
/// The view shapes keeping a split each: the wide desktop and the narrow landscape window.
pub const SHAPES: usize = 2;
/// The sidebar's least width: narrower it is shut.
pub const LISTS_LEAST: f32 = 140.0;
/// The sidebar's most width, and at most this share of the library's width.
pub const LISTS_MOST: f32 = 480.0;
pub const LISTS_SHARE: f32 = 0.5;
/// How far each side of the sidebar's edge a finger still catches it: 24 points in all, the least a touch needs,
/// and no more so the rows beside it keep their presses.
pub const LISTS_GRAB: f32 = 12.0;

/// What the last frame laid out for one view shape: the room the bands share, where they start out and the least
/// each is still useful at.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Room {
    pub total: f32,
    pub default: [f32; BANDS],
    pub least: [f32; BANDS],
}

/// The height the bands share in an area of this height.
pub fn usable(h: f32) -> f32 {
    (h - (BANDS - 1) as f32 * DIVIDER).max(0.0).floor()
}

/// Whole pixels summing to `total` exactly: the largest band takes what rounding left over.
fn whole(h: [f32; BANDS], total: f32) -> [f32; BANDS] {
    let mut h = h.map(|v| v.max(0.0).round());
    let big = (0..BANDS).max_by(|&a, &b| h[a].total_cmp(&h[b])).unwrap_or(0);
    let rest: f32 = (0..BANDS).filter(|&n| n != big).map(|n| h[n]).sum();
    if rest > total {
        let k = total / rest.max(1.0);
        h = h.map(|v| (v * k).floor());
        h[big] = 0.0;
    }
    let rest: f32 = (0..BANDS).filter(|&n| n != big).map(|n| h[n]).sum();
    h[big] = total - rest;
    h
}

/// The bands' heights from the kept shares, or the default where none are kept. A band left open but under its least
/// in a smaller window takes its least from the largest, or shuts where that cannot spare it.
pub fn heights(room: &Room, shares: Option<[f32; BANDS]>) -> [f32; BANDS] {
    let Some(sh) = shares else { return whole(room.default, room.total) };
    let mut h = sh.map(|v| v * room.total);
    for n in 0..BANDS {
        if h[n] > 0.0 && h[n] < room.least[n] {
            let big = (0..BANDS).filter(|&m| m != n).max_by(|&a, &b| h[a].total_cmp(&h[b])).unwrap_or(n);
            let want = room.least[n] - h[n];
            if h[big] - want >= room.least[big] {
                h[big] -= want;
                h[n] = room.least[n];
            } else {
                h[big] += h[n];
                h[n] = 0.0;
            }
        }
    }
    whole(h, room.total)
}

/// The shares kept for these heights.
pub fn shares(h: [f32; BANDS]) -> [f32; BANDS] {
    let total: f32 = h.iter().sum();
    h.map(|v| if total > 0.0 { v / total } else { 1.0 / BANDS as f32 })
}

/// Where divider `i` sits, from the top of the room, between band `i` and band `i + 1`.
fn at(h: [f32; BANDS], i: usize) -> f32 {
    h[..=i].iter().sum()
}

/// The heights with divider `i` moved `dy` from where it was over `start`. Its band gives or takes from the
/// neighbour and, that one spent, from the next; a band pulled under its least shuts and gives what it had to
/// the one that grew; a shut band opens only once pulled past its least. Near the start-out split it goes there.
pub fn drag(room: &Room, start: [f32; BANDS], i: usize, dy: f32) -> [f32; BANDS] {
    let total: f32 = start.iter().sum();
    let from = at(start, i);
    let mut to = (from + dy).clamp(0.0, total);
    let home = at(whole(room.default, total), i);
    if (to - home).abs() < SNAP {
        to = home;
    }
    let mut h = start;
    let (gainer, mut amount, givers): (usize, f32, Vec<usize>) =
        if to >= from { (i, to - from, (i + 1..BANDS).collect()) } else { (i + 1, from - to, (0..=i).rev().collect()) };
    for &g in &givers {
        let take = amount.min(h[g]);
        h[g] -= take;
        h[gainer] += take;
        amount -= take;
    }
    if start[gainer] == 0.0 && h[gainer] < room.least[gainer] {
        return start;
    }
    for &g in &givers {
        if h[g] > 0.0 && h[g] < room.least[g] {
            h[gainer] += h[g];
            h[g] = 0.0;
        }
    }
    h
}

/// The bands and the dividers between them, top to bottom, tiling `area` with no gap and no overlap.
pub fn tile(area: Rect, h: [f32; BANDS]) -> ([Rect; BANDS], [Rect; BANDS - 1]) {
    let mut y = area.y;
    let bottom = area.y + area.h;
    let mut bands = [Rect::default(); BANDS];
    let mut dividers = [Rect::default(); BANDS - 1];
    for n in 0..BANDS {
        let bh = if n + 1 == BANDS { bottom - y } else { h[n].min(bottom - y).max(0.0) };
        bands[n] = Rect::new(area.x, y, area.w, bh.max(0.0));
        y += bands[n].h;
        if n + 1 < BANDS {
            let dh = DIVIDER.min(bottom - y).max(0.0);
            dividers[n] = Rect::new(area.x, y, area.w, dh);
            y += dh;
        }
    }
    (bands, dividers)
}

/// Where divider `i` answers a pointer: its strip and a little of each band beside it, never more than half a band.
pub fn grab(bands: &[Rect; BANDS], dividers: &[Rect; BANDS - 1], i: usize) -> Rect {
    let d = dividers[i];
    let up = GRAB.min(bands[i].h * 0.5);
    let down = GRAB.min(bands[i + 1].h * 0.5);
    Rect::new(d.x, d.y - up, d.w, d.h + up + down)
}

/// The sidebar's width dragged to `to`: shut under its least, opened only past it, at the start-out width near it.
pub fn lists_drag(to: f32, most: f32, default: f32) -> f32 {
    if (to - default).abs() < SNAP {
        return default;
    }
    if to < LISTS_LEAST { 0.0 } else { to.min(most).round() }
}

/// The kept splits and the sidebar's width as written to disk.
pub fn written(splits: &[Option<[f32; BANDS]>; SHAPES], lists: Option<f32>) -> String {
    let mut text = String::new();
    for (n, sh) in splits.iter().enumerate() {
        if let Some([a, b, c]) = sh {
            text += &format!("split {n} {a:.4} {b:.4} {c:.4}\n");
        }
    }
    if let Some(w) = lists {
        text += &format!("lists {w:.0}\n");
    }
    text
}

/// What `written` wrote, read back; lines it does not know are passed over.
pub fn read(text: &str) -> ([Option<[f32; BANDS]>; SHAPES], Option<f32>) {
    let mut splits = [None; SHAPES];
    let mut lists = None;
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let num = |n: usize| words.get(n).and_then(|w| w.parse::<f32>().ok()).filter(|v| v.is_finite() && *v >= 0.0);
        match words.first() {
            Some(&"split") => {
                let shape = words.get(1).and_then(|w| w.parse::<usize>().ok()).filter(|&n| n < SHAPES);
                if let (Some(n), Some(a), Some(b), Some(c)) = (shape, num(2), num(3), num(4))
                    && a + b + c > 0.5
                {
                    splits[n] = Some(shares([a, b, c]));
                }
            }
            Some(&"lists") => lists = num(1),
            _ => {}
        }
    }
    (splits, lists)
}

/// The side panel's least width, its tab names still readable, and its most as a share of the band it sits in.
pub const SIDE_LEAST: f32 = 220.0;
pub const SIDE_SHARE: f32 = 0.5;
/// How far either side of the side panel's inner edge a finger takes it: 48 across.
pub const SIDE_GRAB: f32 = 24.0;

/// The side panel's width dragged to `w` in a band `room` wide: never under its least, never over half.
pub fn side_clamp(w: f32, room: f32) -> f32 {
    let most = room * SIDE_SHARE;
    w.clamp(SIDE_LEAST.min(most), most)
}

/// The side panel's width as a line of the panes file, kept beside the split and the sidebar.
pub fn side_written(w: Option<f32>) -> String {
    w.map(|w| format!("side {w:.0}\n")).unwrap_or_default()
}

/// The side panel's width read back from the panes file.
pub fn side_read(text: &str) -> Option<f32> {
    text.lines()
        .find_map(|l| {
            let mut words = l.split_whitespace();
            (words.next() == Some("side")).then(|| words.next()?.parse::<f32>().ok()).flatten()
        })
        .filter(|v| v.is_finite() && *v > 0.0)
}

/// Where the sidebar's edge at `x` answers a press, over the height of `r`.
pub fn lists_grab(x: f32, r: Rect) -> Rect {
    Rect::new(x - LISTS_GRAB, r.y, LISTS_GRAB * 2.0, r.h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: [(f32, f32); 5] =
        [(1920.0, 1080.0), (1280.0, 720.0), (2560.0, 1440.0), (1080.0, 2316.0), (800.0, 600.0)];

    fn room(h: f32) -> Room {
        let total = usable(h);
        let wave = (total * 0.2).round();
        let decks = (total * 0.35).round();
        Room { total, default: [wave, decks, total - wave - decks], least: [34.0, 100.0, 90.0] }
    }

    fn tiles(area: Rect, h: [f32; BANDS]) {
        let (bands, dividers) = tile(area, h);
        let mut y = area.y;
        for n in 0..BANDS {
            assert_eq!(bands[n].y, y, "band {n} starts where the last piece ended");
            assert!(bands[n].h >= 0.0);
            assert_eq!((bands[n].x, bands[n].w), (area.x, area.w));
            y += bands[n].h;
            if n < BANDS - 1 {
                assert_eq!(dividers[n].y, y);
                y += dividers[n].h;
            }
        }
        assert!((y - (area.y + area.h)).abs() < 0.01, "the pieces fill the area: {y} against {}", area.y + area.h);
    }

    #[test]
    fn every_split_and_every_band_gone_tiles_the_area_at_every_size() {
        for (w, h) in SIZES {
            let area = Rect::new(0.0, 40.0, w, h - 40.0);
            let r = room(area.h);
            for mask in 0..8u8 {
                let mut sh = [0.3, 0.3, 0.4];
                for (n, v) in sh.iter_mut().enumerate() {
                    if mask & (1 << n) != 0 {
                        *v = 0.0;
                    }
                }
                let hs = heights(&r, (mask != 7).then_some(sh));
                assert!((hs.iter().sum::<f32>() - r.total).abs() < 0.01, "{w}x{h} {mask}: {hs:?}");
                for (n, v) in hs.iter().enumerate() {
                    if mask & (1 << n) != 0 && mask != 7 {
                        assert_eq!(*v, 0.0, "a band gone stays gone");
                    }
                }
                tiles(area, hs);
            }
            tiles(area, heights(&r, None));
        }
    }

    #[test]
    fn a_drag_gives_one_band_what_its_neighbour_loses() {
        let r = room(1000.0);
        let start = heights(&r, None);
        let h = drag(&r, start, 1, 100.0);
        assert_eq!(h[1] - start[1], 100.0);
        assert_eq!(start[2] - h[2], 100.0);
        assert_eq!(h[0], start[0]);
        let h = drag(&r, start, 0, -40.0);
        assert_eq!((start[0] - h[0], h[1] - start[1], h[2]), (40.0, 40.0, start[2]));
    }

    #[test]
    fn dragged_under_its_least_a_band_shuts_and_opens_again_past_it() {
        let r = room(1000.0);
        let start = heights(&r, None);
        let h = drag(&r, start, 0, -(start[0] - 20.0));
        assert_eq!(h[0], 0.0, "twenty pixels of waveform is less than useful: it shuts");
        assert_eq!(h[1], start[0] + start[1], "and the decks have all it had");
        assert_eq!(drag(&r, h, 0, 20.0), h, "pulled back less than its least it stays shut");
        let back = drag(&r, h, 0, 60.0);
        assert_eq!((back[0], back[1]), (60.0, h[1] - 60.0), "pulled past it, it opens");
    }

    #[test]
    fn a_drag_runs_on_into_the_next_band_and_takes_the_whole_room() {
        let r = room(1000.0);
        let start = heights(&r, None);
        let h = drag(&r, start, 0, 5000.0);
        assert_eq!(h, [r.total, 0.0, 0.0], "the waveforms take the whole room");
        let h = drag(&r, start, 1, -5000.0);
        assert_eq!(h, [0.0, 0.0, r.total], "the library takes the whole room");
    }

    #[test]
    fn near_the_start_out_split_a_divider_goes_there() {
        let r = room(1000.0);
        let start = heights(&r, None);
        let off = drag(&r, start, 1, 200.0);
        assert_eq!(drag(&r, off, 1, -195.0), start);
    }

    #[test]
    fn shares_hold_on_another_window_size_and_read_back() {
        let r = room(1000.0);
        let h = drag(&r, heights(&r, None), 1, 150.0);
        let text = written(&[Some(shares(h)), Some([0.0, 0.5, 0.5])], Some(220.0));
        let (splits, lists) = read(&text);
        assert_eq!(lists, Some(220.0));
        let again = heights(&r, splits[0]);
        for n in 0..BANDS {
            assert!((again[n] - h[n]).abs() <= 1.0, "{again:?} against {h:?}");
        }
        let big = room(2000.0);
        let there = heights(&big, splits[0]);
        assert!((there[2] / big.total - h[2] / r.total).abs() < 0.01, "the library keeps its share");
        assert_eq!(heights(&big, splits[1])[0], 0.0);
        assert_eq!(read("junk\nsplit 9 1 1 1\nsplit 0 nan 1 1\n"), ([None; SHAPES], None));
    }

    #[test]
    fn the_sidebar_shuts_under_its_least_and_stops_at_its_most() {
        assert_eq!(lists_drag(100.0, 400.0, 200.0), 0.0);
        assert_eq!(lists_drag(150.0, 400.0, 200.0), 150.0);
        assert_eq!(lists_drag(205.0, 400.0, 200.0), 200.0);
        assert_eq!(lists_drag(900.0, 400.0, 200.0), 400.0);
    }

    #[test]
    fn the_sidebar_edge_is_big_enough_to_touch() {
        let r = lists_grab(300.0, Rect::new(0.0, 40.0, 900.0, 600.0));
        assert!(r.w >= 24.0 && r.hit(300.0, 300.0), "{r:?}");
    }
}
