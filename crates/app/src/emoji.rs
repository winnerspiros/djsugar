//! The system's own colour emoji: pictures read from its emoji font, mapped once and decoded only when drawn.

use std::sync::OnceLock;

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

/// Whether the font has `c` as a picture: one it lacks would show as an empty box.
pub fn has(c: char) -> bool {
    font().and_then(|f| glyph(&f, c, 64.0)).is_some_and(|g| matches!(g.data, BitmapData::Png(_)))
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
