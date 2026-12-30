//! A song's sound drawn inside a clip of the mix and mashup editors: its waveform shaded by band as the decks
//! shade theirs, or one row per stem, with the song's beats, bar numbers and sections over it. The caller says
//! which second of the file lies under each point across, so loops, trims and stretches draw true.

use std::collections::HashMap;
use std::sync::Arc;

use djsugar_engine::OverviewSlice;
use djsugar_engine::songmap::SongMap;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::{ACCENT, AMBER, LABEL, TEXT, colour, fade};
use crate::prepare::mix::{BASS, DRUMS, OTHER, VOCALS};

/// A song's overview as the analysis cache keeps it.
pub type Heard = Arc<[OverviewSlice]>;

const LOW: u32 = ACCENT;
const MID: u32 = AMBER;
const HIGH: u32 = rgb(0x8fd8ff);
/// The width of one waveform column, in points.
const COLUMN: f32 = 2.0;
/// Each stem's row: its bit, its letter and its colour.
pub const STEM_ROWS: [(u8, &str, u32); 4] = [
    (DRUMS, "DRUMS", rgb(0xffd54f)),
    (BASS, "BASS", rgb(0xe8641a)),
    (OTHER, "OTHER", rgb(0x3fae6a)),
    (VOCALS, "VOCALS", rgb(0xcc79a7)),
];

/// Overviews by path, each looked for once; one lookup a frame so a long mix never stalls a frame.
#[derive(Debug, Default)]
pub struct Waves {
    got: HashMap<String, Option<Heard>>,
}

impl Waves {
    /// Reads the first of `paths` not yet looked for from the analysis cache.
    pub fn want<'a>(&mut self, mut paths: impl Iterator<Item = &'a str>) {
        if let Some(path) = paths.find(|p| !p.is_empty() && !self.got.contains_key(*p)) {
            let o = djsugar_engine::cache::overview(std::path::Path::new(path)).filter(|o| !o.is_empty());
            self.got.insert(path.to_string(), o.map(Arc::from));
        }
    }

    pub fn of(&self, path: &str) -> Option<&[OverviewSlice]> {
        self.got.get(path)?.as_deref()
    }

    #[cfg(test)]
    pub fn put(&mut self, path: &str, heard: Heard) {
        self.got.insert(path.to_string(), Some(heard));
    }
}

/// `a` turned towards `b` by `k`, channel by channel.
fn tween(a: u32, b: u32, k: f32) -> u32 {
    let k = k.clamp(0.0, 1.0);
    let ch = |c: u32, s: u32| ((c >> s) & 0xff) as f32;
    (0..4).fold(0, |out, n| out | ((ch(a, n * 8) + (ch(b, n * 8) - ch(a, n * 8)) * k).round() as u32) << (n * 8))
}

/// Peak, body, mids' and highs' shares at a second of a song, 0 to 1: from its overview when the analysis kept
/// one, else eased between the levels of its map's bars.
pub fn sound_at(m: &SongMap, ov: Option<&[OverviewSlice]>, t: f64) -> [f32; 4] {
    if let Some(o) = ov.filter(|o| !o.is_empty() && m.duration > 0.0) {
        let at = ((t / m.duration) * o.len() as f64 - 0.5).clamp(0.0, o.len() as f64 - 1.0);
        let (k, f) = (at as usize, at.fract() as f32);
        let (x, y) = (o[k], o[(k + 1).min(o.len() - 1)]);
        return [0, 1, 2, 3].map(|n| (f32::from(x[n]) + (f32::from(y[n]) - f32::from(x[n])) * f) / 255.0);
    }
    let k = m.bars.partition_point(|b| b.start <= t).saturating_sub(1);
    let (Some(a), b) = (m.bars.get(k), m.bars.get(k + 1)) else { return [0.0; 4] };
    let b = b.unwrap_or(a);
    let f = (((t - a.start) / (b.start - a.start).max(1e-3)) as f32).clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * f) / 100.0;
    let level = mix(a.level, b.level);
    let bands = [0, 1, 2].map(|n| mix(a.bands[n], b.bands[n]).powi(2));
    let all = bands.iter().sum::<f32>();
    let (mids, highs) = if all > 1e-3 { (bands[1] / all, bands[2] / all) } else { (0.35, 0.2) };
    [level, level * (0.55 + 0.04 * f32::from(a.energy)), mids, highs]
}

/// The song's sound in `r`, a column every two points mirrored about the middle: peaks soft, body solid, each
/// shaded from the accent for bass through amber for mids to ice for highs; `alpha` dims a muted lane.
pub fn draw(
    p: &mut Painter,
    m: &SongMap,
    ov: Option<&[OverviewSlice]>,
    second: &dyn Fn(f32) -> f64,
    r: Rect,
    alpha: u8,
) {
    if r.h < 6.0 {
        return;
    }
    let mid = r.y + r.h * 0.5;
    let a = u32::from(alpha);
    let mut x = r.x;
    while x < r.x + r.w {
        let [peak, body, mids, highs] = sound_at(m, ov, second(x + COLUMN * 0.5));
        let ink = tween(tween(LOW, MID, mids * 1.6), HIGH, highs * 2.0);
        let w = COLUMN.min(r.x + r.w - x) - 0.4;
        let (hp, hb) = (peak.clamp(0.02, 1.0) * r.h * 0.5, body.clamp(0.02, 1.0) * r.h * 0.5);
        p.rect(x, mid - hp, w, hp * 2.0, 0.0, fade(ink, 0x60 * a / 255));
        p.rect(x, mid - hb, w, hb * 2.0, 0.0, fade(ink, 0xe8 * a / 255));
        x += COLUMN;
    }
}

/// Each stem's share of a moment: drums by the peaks and highs, bass by the lows, the voice by how much of the
/// bar is sung, the rest by the mids; estimated from the analysis, as stems are not kept as overviews.
fn stem_levels(m: &SongMap, ov: Option<&[OverviewSlice]>, t: f64) -> [f32; 4] {
    let [peak, body, mids, highs] = sound_at(m, ov, t);
    let k = m.bars.partition_point(|b| b.start <= t).saturating_sub(1);
    let sung = m.bars.get(k).map_or(0.0, |b| f32::from(b.vocal) / 100.0);
    let lows = (1.0 - mids - highs).max(0.15);
    [peak * (0.45 + highs * 1.6), body * lows * 1.4, body * mids * 1.6 * (1.0 - sung * 0.5), body * sung * 1.5]
        .map(|v| v.clamp(0.0, 1.0))
}

/// One row per stem in `r`, each in its own colour with its name; stems the clip leaves out are dimmed, and
/// `level` gives each its gain, 1 as it is.
pub fn stems(
    p: &mut Painter,
    m: &SongMap,
    ov: Option<&[OverviewSlice]>,
    second: &dyn Fn(f32) -> f64,
    r: Rect,
    kept: u8,
    level: &dyn Fn(usize) -> f32,
) {
    let rh = r.h / 4.0;
    if rh < 6.0 {
        return;
    }
    for (n, (bit, name, ink)) in STEM_ROWS.iter().enumerate() {
        let row = Rect::new(r.x, r.y + n as f32 * rh, r.w, rh - 1.0);
        let on = kept & bit != 0;
        let gain = level(n).clamp(0.0, 2.0);
        let ink = if on { *ink } else { fade(TEXT, 0x30) };
        p.rect(row.x, row.y, row.w, row.h, 2.0, fade(ink, 0x18));
        let mid = row.y + row.h * 0.5;
        let mut x = row.x;
        while x < row.x + row.w {
            let v = (stem_levels(m, ov, second(x + COLUMN * 0.5))[n] * 2.2 * gain).min(1.0);
            let h = (v * row.h * 0.5).max(0.5);
            p.rect(
                x,
                mid - h,
                COLUMN.min(row.x + row.w - x) - 0.4,
                h * 2.0,
                0.0,
                fade(ink, if on { 0xd0 } else { 0x50 }),
            );
            x += COLUMN;
        }
        // Names at the right end, clear of the clip's own tag at the left.
        if row.h >= 11.0 && row.w > 160.0 {
            let w = p.text_width(LABEL, name);
            p.text(row.x + row.w - w - 6.0, row.y + row.h * 0.5 + 3.5, Style { colour: ink, ..LABEL }, name);
        }
    }
}

/// Where a song's bars and beats fall in `r`: a line every bar, or every 2, 4, 8 bars as they crowd, each fourth
/// brighter and numbered by its bar in the song past `clear` once there is room; beats once `beat_px` points apart.
pub fn grid(p: &mut Painter, m: &SongMap, second: &dyn Fn(f32) -> f64, r: Rect, beat_px: f32, clear: f32) {
    let bar_px = beat_px * 4.0;
    let step = [1, 2, 4, 8, 16, 32].into_iter().find(|s| *s as f32 * bar_px >= 10.0).unwrap_or(64);
    let named = if step as f32 * bar_px >= 28.0 { step } else { step * 4 };
    let beats = beat_px >= 6.0;
    let quarter = (m.bar_seconds() / 4.0).max(1e-3);
    let bar_of = |t: f64| m.bars.partition_point(|b| b.start <= t).saturating_sub(1);
    let mut last: Option<(usize, i64)> = None;
    let mut x = r.x;
    while x < r.x + r.w {
        let t = second(x);
        let k = bar_of(t);
        let beat = m.bars.get(k).map_or(0, |b| ((t - b.start) / quarter).floor() as i64);
        match last {
            Some((lk, _)) if lk != k && k % step == 0 => {
                let strong = k % (step * 4) == 0;
                p.rect(x, r.y, 1.0, r.h, 0.0, fade(TEXT, if strong { 0x48 } else { 0x20 }));
                if k % named == 0 && x > clear && x + 22.0 < r.x + r.w {
                    let n = crate::short::short(format_args!("{}", k + 1));
                    p.text(x + 3.0, r.y + 10.0, Style { colour: fade(TEXT, 0xa0), ..LABEL }, &n);
                }
            }
            Some((lk, lb)) if beats && lk == k && lb != beat => {
                p.rect(x, r.y + r.h * 0.7, 1.0, r.h * 0.3, 0.0, fade(TEXT, 0x18));
            }
            _ => {}
        }
        last = Some((k, beat));
        x += 1.0;
    }
}

/// The song's sections along the foot of `r` as a coloured strip, each named where it is wide enough.
pub fn sections(p: &mut Painter, m: &SongMap, second: &dyn Fn(f32) -> f64, r: Rect) {
    let at = |t: f64| m.sections.iter().position(|s| t >= bar_start(m, s.bar) && t < bar_start(m, s.bar + s.bars));
    let mut x = r.x;
    let mut run: Option<(Option<usize>, f32)> = None;
    let close = |p: &mut Painter, k: Option<usize>, x0: f32, x1: f32| {
        if let Some(sec) = k.and_then(|k| m.sections.get(k)) {
            let ink = colour(sec.kind);
            p.rect(x0, r.y + r.h - 4.0, (x1 - x0 - 1.0).max(1.0), 4.0, 1.0, ink);
            p.rect(x0, r.y, 1.0, r.h, 0.0, fade(ink, 0x90));
            if x1 - x0 > 54.0 && r.h > 30.0 {
                p.text_in(x0 + 3.0, r.y + r.h - 7.0, x1 - x0 - 6.0, Style { colour: ink, ..LABEL }, sec.kind.name());
            }
        }
    };
    while x < r.x + r.w {
        let k = at(second(x));
        match run {
            Some((rk, x0)) if rk != k => {
                close(p, rk, x0, x);
                run = Some((k, x));
            }
            None => run = Some((k, x)),
            _ => {}
        }
        x += 1.0;
    }
    if let Some((rk, x0)) = run {
        close(p, rk, x0, r.x + r.w);
    }
}

fn bar_start(m: &SongMap, bar: u32) -> f64 {
    crate::prepare::mix::check::bar_start(m, bar)
}
