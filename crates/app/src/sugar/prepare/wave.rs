//! Songs' sound drawn over time: one song's waveform and its sections, and two songs stacked on a shared bar grid
//! as a join or a mashup lays them, the bars counted from where the two meet.

use std::sync::Arc;

use djsugar_engine::OverviewSlice;
use djsugar_engine::songmap::SongMap;
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, rgb};

use super::{ACCENT, AMBER, LABEL, TEXT, colour, fade};
use crate::theme;

/// A song's overview as the analysis cache keeps it.
pub(super) type Heard = Arc<[OverviewSlice]>;

/// A song's overview from the analysis cache, if it has one.
pub(super) fn heard(path: &str) -> Option<Heard> {
    djsugar_engine::cache::overview(std::path::Path::new(path)).filter(|o| !o.is_empty()).map(Arc::from)
}

pub(super) fn bar_second(m: &SongMap, bar: u32) -> f64 {
    m.bars.get(bar as usize).map_or(m.duration, |b| b.start)
}

/// The second of song `m` at bar `bar`, between bars too; before its first and past its last, its tempo goes on.
pub(super) fn second_at(m: &SongMap, bar: f64) -> f64 {
    let last = m.bars.len().saturating_sub(1);
    let k = (bar.floor().max(0.0) as usize).min(last);
    let start = m.bars.get(k).map_or(0.0, |b| b.start);
    start + (bar - k as f64) * m.bar_seconds()
}

/// One of the songs [`pair`] stacks: its map, its overview, and its bar where the shared grid's bar 0 is.
pub(super) struct Side<'a> {
    pub map: &'a SongMap,
    pub heard: Option<&'a [OverviewSlice]>,
    pub at: f64,
    /// Its title, written at the left of its row.
    pub name: &'a str,
    pub ink: u32,
}

/// Two songs on one bar grid in `r`, `from` to `to` in the grid's bars: a ruler of bars counted from 0, a line
/// every bar and a stronger one every 4 and 16, each song's sections over its waveform in its own row, and the
/// bars outside a song left dark. Returns each row's rectangle.
pub(super) fn pair(p: &mut Painter, sides: [&Side; 2], from: f64, to: f64, r: Rect) -> [Rect; 2] {
    let top = 14.0;
    let gap = 4.0;
    let row = ((r.h - top - gap) * 0.5).max(8.0);
    let x_of = |bar: f64| r.x + ((bar - from) / (to - from).max(1e-3)) as f32 * r.w;
    let rows = [Rect::new(r.x, r.y + top, r.w, row), Rect::new(r.x, r.y + top + row + gap, r.w, row)];
    p.rect(r.x, r.y + top, r.w, r.h - top, 6.0, theme::WELL);
    ruler(p, from, to, Rect::new(r.x, r.y + top, r.w, r.h - top), r.y + 10.0);
    for (s, row) in sides.into_iter().zip(rows) {
        let m = s.map;
        let second = |x: f32| second_at(m, s.at + from + f64::from((x - r.x) / r.w) * (to - from));
        let (start, end) = (x_of(-s.at).max(r.x), x_of(m.bars.len() as f64 - s.at).min(r.x + r.w));
        if end <= start {
            continue;
        }
        let body = Rect::new(start, row.y + 7.0, end - start, row.h - 9.0);
        parts(p, m, &second, Rect::new(start, row.y + 1.0, end - start, 4.0));
        wave(p, m, s.heard, &second, body);
        for sec in &m.sections {
            let x = x_of(f64::from(sec.bar) - s.at);
            if x >= start && x + 30.0 < end {
                let name = sec.kind.name().to_uppercase();
                p.text(x + 3.0, row.y + 15.0, Style { colour: fade(colour(sec.kind), 0xe0), ..LABEL }, &name);
            }
        }
        let nw = p.text_width(LABEL, s.name).min(row.w * 0.4) + 18.0;
        p.rect(r.x + 4.0, row.y + row.h - 17.0, nw, 14.0, 4.0, fade(theme::WELL, 0xd0));
        p.text_in(r.x + 10.0, row.y + row.h - 7.0, nw - 10.0, Style { colour: s.ink, ..LABEL }, s.name);
    }
    rows
}

/// The bar lines over `r`, `from` to `to` in bars: one every bar and stronger every 4 and 16, numbered at
/// `label_y` as often as they fit.
pub(super) fn ruler(p: &mut Painter, from: f64, to: f64, r: Rect, label_y: f32) {
    let x_of = |bar: f64| r.x + ((bar - from) / (to - from).max(1e-3)) as f32 * r.w;
    let per = r.w / (to - from).max(1.0) as f32;
    let every = [1, 2, 4, 8, 16].into_iter().find(|&n| per * n as f32 >= 26.0).unwrap_or(32);
    let mut bar = from.ceil() as i64;
    while (bar as f64) <= to {
        let x = x_of(bar as f64);
        let strong = bar % 16 == 0;
        let alpha = if strong {
            0x50
        } else if bar % 4 == 0 {
            0x2a
        } else {
            0x10
        };
        p.rect(x - 0.5, r.y, 1.0, r.h, 0.0, fade(TEXT, alpha));
        if bar % every == 0 && x + 20.0 < r.x + r.w {
            let label = Style { colour: if strong || bar == 0 { TEXT } else { fade(TEXT, 0x90) }, ..LABEL };
            p.text(x + 2.0, label_y, label, &bar.to_string());
        }
        bar += 1;
    }
}

/// The bass, mids and highs of a waveform column, mixed by their shares of its power.
const LOW: u32 = ACCENT;
const MID: u32 = AMBER;
const HIGH: u32 = rgb(0x8fd8ff);
/// The width of one waveform column, in points.
const COLUMN: f32 = 2.0;

/// `a` turned towards `b` by `k`, channel by channel.
fn tween(a: u32, b: u32, k: f32) -> u32 {
    let k = k.clamp(0.0, 1.0);
    let ch = |c: u32, s: u32| ((c >> s) & 0xff) as f32;
    (0..4).fold(0, |out, n| out | ((ch(a, n * 8) + (ch(b, n * 8) - ch(a, n * 8)) * k).round() as u32) << (n * 8))
}

/// Peak, body, mids' and highs' shares at a second of a song, 0 to 1: from its overview when the analysis
/// kept one, else eased between the levels of its map's bars.
fn sound_at(m: &SongMap, ov: Option<&[OverviewSlice]>, t: f64) -> [f32; 4] {
    if let Some(o) = ov.filter(|o| !o.is_empty() && m.duration > 0.0) {
        let at = ((t / m.duration) * o.len() as f64 - 0.5).clamp(0.0, o.len() as f64 - 1.0);
        let (k, f) = (at as usize, at.fract() as f32);
        let (x, y) = (o[k], o[(k + 1).min(o.len() - 1)]);
        return [0, 1, 2, 3].map(|n| (f32::from(x[n]) + (f32::from(y[n]) - f32::from(x[n])) * f) / 255.0);
    }
    let k = m.bars.partition_point(|b| b.start <= t).saturating_sub(1);
    let (Some(a), b) = (m.bars.get(k), m.bars.get(k + 1)) else { return [0.0; 4] };
    let b = b.unwrap_or(a);
    let span = (b.start - a.start).max(1e-3);
    let f = (((t - a.start) / span) as f32).clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * f) / 100.0;
    let level = mix(a.level, b.level);
    let bands = [0, 1, 2].map(|n| mix(a.bands[n], b.bands[n]).powi(2));
    let all = bands.iter().sum::<f32>();
    let (mids, highs) = if all > 1e-3 { (bands[1] / all, bands[2] / all) } else { (0.35, 0.2) };
    [level, level * (0.55 + 0.04 * f32::from(a.energy)), mids, highs]
}

/// A song's sound in `r`, a column every two points mirrored about the middle: the peaks soft, the body solid,
/// each shaded from the accent for bass through amber for mids to ice for highs.
pub(super) fn wave(p: &mut Painter, m: &SongMap, ov: Option<&[OverviewSlice]>, second: &dyn Fn(f32) -> f64, r: Rect) {
    if r.h < 6.0 {
        return;
    }
    let mid = r.y + r.h * 0.5;
    let mut x = r.x;
    while x < r.x + r.w {
        let [peak, body, mids, highs] = sound_at(m, ov, second(x + COLUMN * 0.5));
        let ink = tween(tween(LOW, MID, mids * 1.6), HIGH, highs * 2.0);
        let w = COLUMN.min(r.x + r.w - x) - 0.4;
        let (hp, hb) = (peak.clamp(0.02, 1.0) * r.h * 0.5, body.clamp(0.02, 1.0) * r.h * 0.5);
        p.rect(x, mid - hp, w, hp * 2.0, 0.0, fade(ink, 0x50));
        p.rect(x, mid - hb, w, hb * 2.0, 0.0, fade(ink, 0xe0));
        x += COLUMN;
    }
}

/// The song's sections as a thin coloured rule along `r`, the parts it does not play left out.
pub(super) fn parts(p: &mut Painter, m: &SongMap, second: &dyn Fn(f32) -> f64, r: Rect) {
    let (from, to) = (second(r.x), second(r.x + r.w));
    let per = f64::from(r.w) / (to - from).max(1e-3);
    for sec in &m.sections {
        let (a, b) = (bar_second(m, sec.bar), bar_second(m, sec.bar + sec.bars));
        let (a, b) = (a.max(from), b.min(to));
        if b > a {
            let x = r.x + ((a - from) * per) as f32;
            p.rect(x, r.y, (((b - a) * per) as f32 - 1.0).max(1.0), r.h, 1.0, colour(sec.kind));
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// An overview as the analysis keeps one, beating over the map's levels, for the pictures.
    pub(in super::super) fn made_heard(m: &SongMap) -> Heard {
        (0..256)
            .map(|k| {
                let level = sound_at(m, None, m.duration * k as f64 / 256.0)[0];
                let peak = (level * (0.7 + 0.3 * ((k * 7919) % 13) as f32 / 13.0)).min(1.0);
                let v = |x: f32| (x * 255.0) as u8;
                [v(peak), v(peak * 0.62), (60 + (k * 37) % 120) as u8, (20 + (k * 53) % 90) as u8]
            })
            .collect()
    }

    #[test]
    fn the_waveform_follows_the_analysis_overview_between_its_slices() {
        let m = super::super::made_map(0);
        let o: [OverviewSlice; 2] = [[0; 4], [255; 4]];
        let at = |k: f64| sound_at(&m, Some(&o), m.duration * k)[0];
        assert_eq!((at(0.0), at(1.0)), (0.0, 1.0));
        assert!((at(0.5) - 0.5).abs() < 0.01, "eased between slices, {}", at(0.5));
        assert!(sound_at(&m, None, m.duration * 0.5)[0] > 0.0, "without one the map's bars stand in");
    }

    #[test]
    fn a_bar_between_bars_or_past_the_end_keeps_the_songs_tempo() {
        let m = super::super::made_map(2);
        let bar = m.bar_seconds();
        assert!((second_at(&m, 4.5) - (m.bars[4].start + bar * 0.5)).abs() < 1e-9);
        let last = m.bars.len() - 1;
        assert!((second_at(&m, last as f64 + 2.0) - (m.bars[last].start + bar * 2.0)).abs() < 1e-9);
        assert!(second_at(&m, -1.0) < m.bars[0].start);
    }
}
