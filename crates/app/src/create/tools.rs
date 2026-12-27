//! Note and step tools: quantize, chop, strum, arpeggiate, flip, legato, humanize, transpose, duplicate,
//! and the rack's fills and rotations. Each works on the notes picked, or on all of them when none is.

use super::{Note, SCALES};

/// The note tools, in the order the piano roll shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Quantize,
    Chop,
    Strum,
    Arpeggiate,
    Flip,
    Legato,
    Humanize,
    Duplicate,
    Down12,
    Down1,
    Up1,
    Up12,
}

pub const TOOLS: [(&str, Tool); 12] = [
    ("QUANTIZE", Tool::Quantize),
    ("CHOP", Tool::Chop),
    ("STRUM", Tool::Strum),
    ("ARP", Tool::Arpeggiate),
    ("FLIP", Tool::Flip),
    ("LEGATO", Tool::Legato),
    ("HUMANIZE", Tool::Humanize),
    ("DUPLICATE", Tool::Duplicate),
    ("-OCT", Tool::Down12),
    ("-1", Tool::Down1),
    ("+1", Tool::Up1),
    ("+OCT", Tool::Up12),
];

/// The places in `notes` a tool works on: `picked` alone, else all.
fn chosen(notes: &[Note], picked: Option<usize>) -> Vec<usize> {
    match picked {
        Some(i) if i < notes.len() => vec![i],
        _ => (0..notes.len()).collect(),
    }
}

/// A small, repeatable spread from a seed, -1 to 1.
fn jitter(seed: u32) -> f32 {
    let mut x = seed.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x % 2001) as f32 / 1000.0 - 1.0
}

/// Moves pitch by `by` semitones, within 0..=127.
fn shift(n: &mut Note, by: i32) {
    n.pitch = (i32::from(n.pitch) + by).clamp(0, 127) as u8;
}

/// Runs `tool` over `notes` with `grid` ticks to a snap; returns the note picked afterwards.
pub fn apply(tool: Tool, notes: &mut Vec<Note>, picked: Option<usize>, grid: u32) -> Option<usize> {
    let grid = grid.max(1);
    let at = chosen(notes, picked);
    if at.is_empty() {
        return picked;
    }
    match tool {
        Tool::Quantize => {
            for &i in &at {
                let n = &mut notes[i];
                n.at = (n.at + grid / 2) / grid * grid;
                n.len = ((n.len + grid / 2) / grid * grid).max(grid);
            }
        }
        Tool::Chop => {
            let mut out = Vec::new();
            for &i in &at {
                let n = notes[i];
                let mut t = n.at;
                while t < n.at + n.len {
                    out.push(Note { at: t, len: grid.min(n.at + n.len - t), ..n });
                    t += grid;
                }
            }
            drop_at(notes, &at);
            notes.extend(out);
            return None;
        }
        Tool::Strum => {
            // Notes starting together are spread upwards, a sixth of the grid apart.
            let step = (grid / 6).max(1);
            let before: Vec<Note> = notes.clone();
            for &i in &at {
                let n = before[i];
                let below = at.iter().filter(|&&j| before[j].at == n.at && before[j].pitch < n.pitch).count() as u32;
                notes[i].at += below * step;
                notes[i].len = notes[i].len.saturating_sub(below * step).max(step);
            }
        }
        Tool::Arpeggiate => {
            // A chord becomes a rising run of grid-long notes over its length.
            let mut out = Vec::new();
            let mut starts: Vec<u32> = at.iter().map(|&i| notes[i].at).collect();
            starts.sort_unstable();
            starts.dedup();
            for s in starts {
                let mut chord: Vec<Note> = at.iter().map(|&i| notes[i]).filter(|n| n.at == s).collect();
                chord.sort_by_key(|n| n.pitch);
                let end = chord.iter().map(|n| n.at + n.len).max().unwrap_or(s);
                let mut t = s;
                let mut k = 0;
                while t < end {
                    out.push(Note { at: t, len: grid.min(end - t), ..chord[k % chord.len()] });
                    t += grid;
                    k += 1;
                }
            }
            drop_at(notes, &at);
            notes.extend(out);
            return None;
        }
        Tool::Flip => {
            let from = at.iter().map(|&i| notes[i].at).min().unwrap_or(0);
            let to = at.iter().map(|&i| notes[i].at + notes[i].len).max().unwrap_or(0);
            for &i in &at {
                let n = &mut notes[i];
                n.at = from + to - (n.at + n.len);
            }
        }
        Tool::Legato => {
            for &i in &at {
                let n = notes[i];
                let next = at.iter().map(|&j| notes[j].at).filter(|&t| t > n.at).min();
                if let Some(t) = next {
                    notes[i].len = t - n.at;
                }
            }
        }
        Tool::Humanize => {
            let spread = (grid / 8).max(1) as f32;
            for &i in &at {
                let n = &mut notes[i];
                let seed = n.at ^ (u32::from(n.pitch) << 20);
                n.at = (n.at as f32 + jitter(seed) * spread).max(0.0) as u32;
                n.vel = (f32::from(n.vel) + jitter(seed ^ 0x5555) * 12.0).clamp(1.0, 127.0) as u8;
            }
        }
        Tool::Duplicate => {
            let from = at.iter().map(|&i| notes[i].at).min().unwrap_or(0);
            let to = at.iter().map(|&i| notes[i].at + notes[i].len).max().unwrap_or(0);
            let by = (to - from).div_ceil(grid) * grid;
            let copies: Vec<Note> = at.iter().map(|&i| Note { at: notes[i].at + by, ..notes[i] }).collect();
            notes.extend(copies);
            return picked.map(|_| notes.len() - 1);
        }
        Tool::Down12 | Tool::Down1 | Tool::Up1 | Tool::Up12 => {
            let by = match tool {
                Tool::Down12 => -12,
                Tool::Down1 => -1,
                Tool::Up1 => 1,
                _ => 12,
            };
            for &i in &at {
                shift(&mut notes[i], by);
            }
        }
    }
    picked
}

/// Takes the notes at `at` out of `notes`.
fn drop_at(notes: &mut Vec<Note>, at: &[usize]) {
    let mut i = 0;
    notes.retain(|_| {
        i += 1;
        !at.contains(&(i - 1))
    });
}

/// Moves notes out of the scale to its nearest step below.
pub fn to_scale(notes: &mut [Note], picked: Option<usize>, root: u8, scale: usize) {
    for i in chosen(notes, picked) {
        while !super::in_scale(notes[i].pitch, root, scale.min(SCALES.len() - 1)) && notes[i].pitch > 0 {
            notes[i].pitch -= 1;
        }
    }
}

/// The rack's step tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    Every(u8),
    Left,
    Right,
    Clear,
}

pub const FILLS: [(&str, Fill); 6] = [
    ("FILL 2", Fill::Every(2)),
    ("FILL 4", Fill::Every(4)),
    ("FILL 8", Fill::Every(8)),
    ("< ROTATE", Fill::Left),
    ("ROTATE >", Fill::Right),
    ("CLEAR", Fill::Clear),
];

/// Runs a step tool on one channel's steps.
pub fn fill(steps: &mut [u8], f: Fill) {
    match f {
        Fill::Every(n) => {
            for (k, v) in steps.iter_mut().enumerate() {
                *v = if k % usize::from(n.max(1)) == 0 { 100 } else { 0 };
            }
        }
        Fill::Left if !steps.is_empty() => steps.rotate_left(1),
        Fill::Right if !steps.is_empty() => steps.rotate_right(1),
        Fill::Clear => steps.fill(0),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(at: u32, len: u32, pitch: u8) -> Note {
        Note { at, len, pitch, vel: 100, slide: false }
    }

    #[test]
    fn quantize_puts_notes_on_the_grid() {
        let mut v = vec![n(13, 20, 60), n(30, 3, 62)];
        apply(Tool::Quantize, &mut v, None, 24);
        assert_eq!((v[0].at, v[0].len, v[1].at, v[1].len), (24, 24, 24, 24));
    }

    #[test]
    fn chop_and_arpeggiate_cut_into_grid_notes() {
        let mut v = vec![n(0, 96, 60)];
        apply(Tool::Chop, &mut v, None, 24);
        assert_eq!(v.len(), 4);
        let mut c = vec![n(0, 96, 64), n(0, 96, 60), n(0, 96, 67)];
        apply(Tool::Arpeggiate, &mut c, None, 24);
        let p: Vec<u8> = c.iter().map(|n| n.pitch).collect();
        assert_eq!(p, [60, 64, 67, 60]);
    }

    #[test]
    fn strum_legato_flip_and_transpose() {
        let mut c = vec![n(0, 96, 60), n(0, 96, 64)];
        apply(Tool::Strum, &mut c, None, 24);
        assert_eq!((c[0].at, c[1].at), (0, 4));
        let mut l = vec![n(0, 10, 60), n(48, 10, 62)];
        apply(Tool::Legato, &mut l, None, 24);
        assert_eq!(l[0].len, 48);
        let mut f = vec![n(0, 24, 60), n(72, 24, 62)];
        apply(Tool::Flip, &mut f, None, 24);
        assert_eq!((f[0].at, f[1].at), (72, 0));
        apply(Tool::Up12, &mut f, Some(1), 24);
        assert_eq!((f[0].pitch, f[1].pitch), (60, 74));
    }

    #[test]
    fn duplicate_humanize_and_scale() {
        let mut v = vec![n(0, 20, 61)];
        apply(Tool::Duplicate, &mut v, None, 24);
        assert_eq!(v[1].at, 24);
        apply(Tool::Humanize, &mut v, None, 24);
        assert!(v.iter().all(|n| n.vel > 80 && n.at < 30));
        to_scale(&mut v, None, 0, 1);
        assert!(v.iter().all(|n| n.pitch == 60));
    }

    #[test]
    fn fills_and_rotations() {
        let mut s = [0u8; 8];
        fill(&mut s, Fill::Every(4));
        assert_eq!(s, [100, 0, 0, 0, 100, 0, 0, 0]);
        fill(&mut s, Fill::Right);
        assert_eq!(s[1], 100);
        fill(&mut s, Fill::Clear);
        assert!(s.iter().all(|&v| v == 0));
    }
}
