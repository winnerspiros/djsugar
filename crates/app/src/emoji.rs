//! The system's own colour emoji: pictures read from its emoji font, mapped once and decoded only when drawn.

use std::sync::{Mutex, OnceLock};

use skrifa::MetadataProvider;
use skrifa::bitmap::{BitmapData, BitmapGlyph, BitmapStrikes};
use skrifa::instance::Size;

/// Where emoji fonts lie on Android (the maker's first), Linux and macOS.
const FONTS: [&str; 5] = [
    "/system/fonts/SamsungColorEmoji.ttf",
    "/system/fonts/NotoColorEmoji.ttf",
    "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
    "/usr/share/fonts/noto/NotoColorEmoji.ttf",
    "/System/Library/Fonts/Apple Color Emoji.ttc",
];

fn font() -> Option<skrifa::FontRef<'static>> {
    static DATA: OnceLock<Option<&'static [u8]>> = OnceLock::new();
    let data = (*DATA.get_or_init(|| FONTS.iter().find_map(|p| crate::mapped(p))))?;
    skrifa::FontRef::from_index(data, 0).ok()
}

fn glyph(f: &skrifa::FontRef<'static>, c: char, px: f32) -> Option<BitmapGlyph<'static>> {
    let id = f.charmap().map(c)?;
    BitmapStrikes::new(f).glyph_for_size(Size::new(px), id)
}

/// Whether the font has `c` as a picture of its own shape: one it lacks would show as an empty box, and one the
/// maker draws on a tile (a sign or button) flies about as a box.
pub fn has(c: char) -> bool {
    static SEEN: Mutex<Vec<(char, bool)>> = Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(&(_, ok)) = seen.iter().find(|s| s.0 == c) {
        return ok;
    }
    let ok = font().and_then(|f| glyph(&f, c, 64.0)).is_some_and(|g| match g.data {
        BitmapData::Png(png) => {
            djsugar_engine::cover::decode(png, 32).is_some_and(|p| !tiled(&p.rgba, p.width as usize))
        }
        _ => false,
    });
    seen.push((c, ok));
    ok
}

/// Whether the RGBA picture `w` wide fills its own bounds to the edges, as a tile does: each side of its opaque
/// bounds at least 55% opaque along it, where a round or free shape only touches them in places.
fn tiled(rgba: &[u8], w: usize) -> bool {
    let h = rgba.len() / (w * 4).max(1);
    let solid = |x: usize, y: usize| rgba[(y * w + x) * 4 + 3] >= 128;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in (0..w).filter(|&x| solid(x, y)) {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    if x0 > x1 || y0 > y1 {
        return false;
    }
    let share = |n: usize, len: usize| n * 100 >= len * 55;
    let (cols, rows) = (x1 - x0 + 1, y1 - y0 + 1);
    let along = |y: usize| (x0..=x1).filter(|&x| solid(x, y)).count();
    let down = |x: usize| (y0..=y1).filter(|&y| solid(x, y)).count();
    share(along(y0), cols) && share(along(y1), cols) && share(down(x0), rows) && share(down(x1), rows)
}

/// Clear pixels kept round each emoji in its cell, so a cell read between texels never takes its neighbour's.
pub const PAD: usize = 3;

/// Draws `c` centred in the `side`-pixel cell at `(x0, y0)` of `out`, RGBA `stride` pixels a row, inside its pad.
pub fn paint(c: char, side: u32, out: &mut [u8], stride: usize, at: (usize, usize)) -> bool {
    let inner = side.saturating_sub(2 * PAD as u32);
    let Some(g) = font().and_then(|f| glyph(&f, c, inner as f32)) else { return false };
    let BitmapData::Png(png) = g.data else { return false };
    let Some(pic) = djsugar_engine::cover::decode(png, inner) else { return false };
    put(&pic.rgba, pic.width as usize, side as usize, out, stride, at);
    true
}

/// Copies the `w`-wide picture into the middle of the cell, at most its inside, its pad left clear.
fn put(rgba: &[u8], w: usize, side: usize, out: &mut [u8], stride: usize, (x0, y0): (usize, usize)) {
    let inner = side.saturating_sub(2 * PAD);
    let h = rgba.len() / (w * 4).max(1);
    let (dx, dy) = (x0 + (side - w.min(inner)) / 2, y0 + (side - h.min(inner)) / 2);
    for (row, line) in rgba.chunks_exact(w * 4).take(inner).enumerate() {
        let at = ((dy + row) * stride + dx) * 4;
        if let Some(to) = out.get_mut(at..at + line.len().min(inner * 4)) {
            to.copy_from_slice(&line[..to.len()]);
        }
    }
}

#[cfg(test)]
mod tests {
    /// A 32-pixel RGBA picture opaque where `inside` says.
    fn picture(inside: impl Fn(f32, f32) -> bool) -> Vec<u8> {
        (0..32 * 32)
            .flat_map(|i| [0, 0, 0, if inside((i % 32) as f32 + 0.5, (i / 32) as f32 + 0.5) { 255 } else { 0 }])
            .collect()
    }

    #[test]
    fn a_rounded_tile_counts_as_a_box_and_a_round_face_does_not() {
        let tile = picture(|x, y| {
            let (dx, dy) = ((x - 16.0).abs() - 9.0, (y - 16.0).abs() - 9.0);
            dx.max(0.0).hypot(dy.max(0.0)) <= 5.0
        });
        assert!(super::tiled(&tile, 32));
        let face = picture(|x, y| (x - 16.0).hypot(y - 16.0) <= 14.0);
        assert!(!super::tiled(&face, 32));
        let heart = picture(|x, y| {
            let (u, v) = ((x - 16.0) / 13.0, (16.0 - y) / 13.0 + 0.3);
            (u * u + v * v - 1.0).powi(3) - u * u * v * v * v <= 0.0
        });
        assert!(!super::tiled(&heart, 32));
        assert!(!super::tiled(&[0; 32 * 32 * 4], 32), "an empty picture is no tile");
    }

    #[test]
    fn a_cell_keeps_its_edge_clear_even_for_a_picture_too_big() {
        let (side, stride) = (64, 128);
        let mut out = vec![0u8; stride * side * 4];
        super::put(&vec![255u8; 80 * 80 * 4], 80, side, &mut out, stride, (64, 0));
        let alpha = |x: usize, y: usize| out[(y * stride + x) * 4 + 3];
        for k in 0..side {
            for (x, y) in [(64 + k, 0), (64 + k, side - 1), (64, k), (127, k), (64 + k, 2), (66, k)] {
                assert_eq!(alpha(x, y), 0, "edge pixel {x},{y}");
            }
        }
        assert_eq!(alpha(96, 32), 255);
        assert!((0..side).all(|y| alpha(63, y) == 0), "nothing spills into the cell beside");
    }
}
