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

/// Draws `c` at most `side` pixels across, centred in the cell at `(x0, y0)` of `out`, RGBA `stride` pixels a row.
pub fn paint(c: char, side: u32, out: &mut [u8], stride: usize, (x0, y0): (usize, usize)) -> bool {
    let Some(g) = font().and_then(|f| glyph(&f, c, side as f32)) else { return false };
    let BitmapData::Png(png) = g.data else { return false };
    let Some(pic) = djsugar_engine::cover::decode(png, side) else { return false };
    let (w, h, side) = (pic.width as usize, pic.height as usize, side as usize);
    let (dx, dy) = (x0 + (side - w.min(side)) / 2, y0 + (side - h.min(side)) / 2);
    for (row, line) in pic.rgba.chunks_exact(w * 4).take(side).enumerate() {
        let at = ((dy + row) * stride + dx) * 4;
        if let Some(to) = out.get_mut(at..at + line.len().min(side * 4)) {
            to.copy_from_slice(&line[..to.len()]);
        }
    }
    true
}
