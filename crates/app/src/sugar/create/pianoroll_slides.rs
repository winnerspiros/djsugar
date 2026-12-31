//! Slides in the piano roll: notes not heard themselves that carry those sounding under them to their key, drawn
//! with the way each note they carry goes.

use djsugar_studio::slides::{Held, Ramp, ramps};
use sugar_layout::Rect;
use sugar_ui::Painter;

use super::kit;
use super::pianoroll::Roll;
use crate::create::{Note, look};
use crate::sugar::fade;

/// The way every note of `notes` that a slide carries goes: each with the note's place, in time order.
pub fn ways(notes: &[Note]) -> Vec<Ramp> {
    if !notes.iter().any(|n| n.carry && !n.mute) {
        return Vec::new();
    }
    let held = |n: &Note| {
        let (at, end) = (u64::from(n.at), u64::from(n.at + n.len));
        let (bend, pan) = (f32::from(n.fine) / 100.0, f32::from(n.pan) / 64.0);
        Held { at, end, key: n.pitch, group: n.colour.into(), bend, pan, modulation: 0.0 }
    };
    let mut places: Vec<usize> = (0..notes.len()).filter(|&i| !notes[i].mute && !notes[i].carry).collect();
    places.sort_by_key(|&i| (notes[i].at, notes[i].pitch));
    let mut heard: Vec<Held> = places.iter().map(|&i| held(&notes[i])).collect();
    // A key struck again ends the note before on it, as it does when played.
    let mut next = [u64::MAX; 128];
    for n in heard.iter_mut().rev() {
        let again = &mut next[usize::from(n.key & 127)];
        n.end = n.end.min(*again);
        *again = n.at;
    }
    let slides: Vec<Held> = notes.iter().filter(|n| n.carry && !n.mute).map(held).collect();
    let mut out = ramps(&heard, &slides);
    out.iter_mut().for_each(|r| r.note = places[r.note]);
    out
}

/// The middle of the row `key` is in, between two rows for a pitch between two keys.
fn height(roll: &Roll, key: f32) -> f32 {
    let row = |k: f32| f32::from(roll.rows.of[k.clamp(0.0, 127.0) as usize]) + 0.5;
    let (lo, hi) = (row(key.floor()), row(key.ceil()));
    roll.grid.y_of(lo + (hi - lo) * key.fract())
}

/// The part of the line from `a` to `b` inside `r`.
fn within(r: Rect, a: (f32, f32), b: (f32, f32)) -> Option<((f32, f32), (f32, f32))> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut from, mut to) = (0.0f32, 1.0f32);
    for (by, room) in [(-dx, a.0 - r.x), (dx, r.x + r.w - a.0), (-dy, a.1 - r.y), (dy, r.y + r.h - a.1)] {
        if by == 0.0 {
            if room < 0.0 {
                return None;
            }
        } else if by < 0.0 {
            from = from.max(room / by);
        } else {
            to = to.min(room / by);
        }
    }
    let at = |t: f32| (a.0 + dx * t, a.1 + dy * t);
    (from <= to).then(|| (at(from), at(to)))
}

/// The ways of carried notes over the grid: each on its way, then held where it was taken.
pub fn draw(p: &mut Painter, roll: &Roll, notes: &[Note], hue: impl Fn(&Note) -> u32) {
    let g = roll.grid;
    for w in ways(notes) {
        let n = &notes[w.note];
        let key = |t: u64| f32::from(n.pitch) + w.level(t)[0];
        let there = w.end.min(w.stop);
        let place = |t: u64| (g.x_of(t as f32), height(roll, key(t)));
        let ink = look::mix(hue(n), look::HEAD, 0.55);
        if let Some((a, b)) = within(g.r, place(w.at), place(there)) {
            p.line(a, b, 2.0, ink);
        }
        if w.stop > there
            && let Some((a, b)) = within(g.r, place(there), place(w.stop))
        {
            p.line(a, b, 1.5, fade(ink, 0x90));
        }
    }
}

/// A slide in its block `b`: hollow, as it is not heard, with a rise through it.
pub fn block(p: &mut Painter, b: Rect, n: &Note, tint: u32, chosen: bool) {
    let (ink, r) = (if n.mute { fade(tint, 0x70) } else { tint }, kit::R1.min(b.h * 0.3).min(b.w * 0.5));
    let body = if n.mute { 0 } else { look::mix(kit::INK2, tint, 0.24) };
    let (edge, line) = if chosen { (1.5, look::HEAD) } else { (1.0, ink) };
    p.outlined(b.x, b.y, b.w, b.h, r, body, edge, line);
    if b.w > 9.0 && b.h > 7.0 {
        let w = b.w.min(b.h * 2.0) - 4.0;
        p.tri([(b.x + 2.0, b.y + b.h - 2.0), (b.x + 2.0 + w, b.y + b.h - 2.0), (b.x + 2.0 + w, b.y + 2.0)], 0.5, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create::STEP;

    #[test]
    fn the_ways_are_of_heard_notes_of_the_slides_colour() {
        let n = |at: u32, len: u32, key: u8| Note::new(at * STEP, len * STEP, key, 100);
        let slide = Note { carry: true, ..n(2, 2, 67) };
        let red = Note { colour: 1, ..n(0, 8, 50) };
        let muted = Note { mute: true, ..n(0, 8, 40) };
        assert!(ways(&[n(0, 8, 60), red]).is_empty());
        let w = ways(&[slide, muted, red, n(0, 8, 60), n(6, 1, 60)]);
        assert_eq!(w.len(), 1);
        assert_eq!((w[0].note, w[0].to[0], w[0].stop), (3, 7.0, u64::from(6 * STEP)), "till its key is struck again");
        assert!(ways(&[Note { mute: true, ..slide }, n(0, 8, 60)]).is_empty());
    }

    #[test]
    fn a_line_is_cut_to_the_grid() {
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert_eq!(within(r, (-5.0, 5.0), (15.0, 5.0)), Some(((0.0, 5.0), (10.0, 5.0))));
        assert_eq!(within(r, (2.0, 2.0), (4.0, 4.0)), Some(((2.0, 2.0), (4.0, 4.0))));
        assert_eq!(within(r, (-5.0, 12.0), (15.0, 12.0)), None);
        assert_eq!(within(r, (-10.0, 5.0), (5.0, 20.0)), None, "past the corner");
    }
}
