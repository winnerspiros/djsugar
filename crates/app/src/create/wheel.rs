//! The pitch wheel of a MIDI file read as slides: where it goes from one pitch to another under held notes, a slide
//! note takes them there. What it does between, a vibrato or a scoop that comes back, is no slide.

use super::{Note, STEP};

/// The wheel has come to rest once it stands still this long, in ticks.
const REST: u32 = STEP / 2;
/// How near two pitches are one, and from how far apart going from one to the other is a slide, in semitones.
const NEAR: f32 = 0.03;
const APART: f32 = 0.5;
/// Notes looked back over for one still held.
const BACK: usize = 512;

/// `n` put `off` semitones off its key: on the nearest one, and fine of it.
fn off_key(n: Note, off: f32) -> Note {
    let whole = off.round();
    let pitch = (i32::from(n.pitch) + whole as i32).clamp(0, 127) as u8;
    Note { pitch, fine: ((off - whole) * 100.0).round() as i8, ..n }
}

/// `notes`, in order of their starts, with the slides made of them by a wheel that `turns` to so many semitones at
/// each tick.
pub(super) fn slide(turns: &[(u32, f32)], notes: &mut Vec<Note>) {
    if turns.iter().all(|t| t.1 == 0.0) || notes.is_empty() {
        return;
    }
    let ends: Vec<u32> = notes
        .iter()
        .scan(0, |last, n| {
            *last = (n.at + n.len).max(*last);
            Some(*last)
        })
        .collect();
    let before = |t: u32| notes.partition_point(|n| n.at <= t);
    let held = |t: u32| before(t).checked_sub(1).is_some_and(|i| ends[i] > t);
    let struck = |t: u32| notes.binary_search_by_key(&t, |n| n.at).is_ok();
    // Where it comes to rest: since when, till when, and the semitones it is off.
    let mut rests: Vec<(u32, u32, f32)> = vec![(0, turns[0].0, 0.0)];
    for (i, &(at, to)) in turns.iter().enumerate() {
        let next = turns.get(i + 1).map_or(u32::MAX, |t| t.0);
        let short = !held(next.saturating_sub(1)) || struck(next);
        let to = if next - at >= REST || short && struck(at) {
            to
        } else if short {
            // Cut short by the end of the notes, or by the next one, it was on its way to the nearest key.
            to.round()
        } else {
            continue;
        };
        match rests.last_mut() {
            Some(r) if (r.2 - to).abs() < NEAR => r.1 = next,
            _ => rests.push((at, next, to)),
        }
    }
    let mut slides = Vec::new();
    for w in rests.windows(2) {
        let ((_, from, was), (to, _, off)) = (w[0], w[1]);
        if (off - was).abs() < APART {
            continue;
        }
        let on = notes[..before(from)].iter().rev().take(BACK);
        // One slide takes a whole chord with it by its lowest note.
        let Some(n) = on.filter(|n| n.at < from && n.at + n.len > from).min_by_key(|n| n.pitch) else { continue };
        slides.push(off_key(Note { carry: true, at: from, len: to.saturating_sub(from).max(1), ..*n }, off));
    }
    // A note struck with the wheel already turned sounds that far off its key.
    for n in &mut *notes {
        let i = rests.partition_point(|r| r.0 <= n.at);
        if let Some(&(_, till, off)) = i.checked_sub(1).map(|i| &rests[i])
            && n.at < till
        {
            *n = off_key(*n, off);
        }
    }
    notes.extend(slides);
    notes.sort_by_key(|n| (n.at, n.pitch));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `notes` become under a wheel turned at each of `turns`.
    fn read(turns: &[(u32, f32)], notes: &[(u32, u32, u8)]) -> Vec<(u32, u32, u8, bool)> {
        let mut v = notes.iter().map(|&(at, len, key)| Note::new(at, len, key, 90)).collect();
        slide(turns, &mut v);
        v.iter().map(|n| (n.at, n.len, n.pitch, n.carry)).collect()
    }

    #[test]
    fn a_turn_to_another_key_is_a_slide_and_one_back_another() {
        let up = [(48, 1.0), (54, 3.0), (60, 5.0), (96, 2.0), (102, 0.0)];
        let got = read(&up, &[(0, 192, 60), (0, 192, 67)]);
        let notes = [(0, 192, 60, false), (0, 192, 67, false)];
        assert_eq!(got[..2], notes);
        assert_eq!(got[2..], [(48, 12, 65, true), (96, 6, 60, true)], "by the lowest of the chord");
    }

    #[test]
    fn a_vibrato_is_no_slide_and_a_note_struck_off_its_key_is_on_another() {
        let shake: Vec<(u32, f32)> = (0..32).map(|i| (i * 3, [0.3, 0.0, -0.3, 0.0][i as usize % 4])).collect();
        assert_eq!(read(&shake, &[(0, 96, 60)]), [(0, 96, 60, false)]);
        // Two under as it is struck, then up to its own key.
        let scoop = [(0, -2.0), (24, -1.0), (30, 0.0)];
        assert_eq!(read(&scoop, &[(0, 96, 60)]), [(0, 96, 58, false), (24, 6, 60, true)]);
    }

    #[test]
    fn a_slide_cut_short_by_the_notes_end_still_gets_there() {
        let cut = [(24, 1.0), (30, 2.5), (36, 3.8), (48, 0.0)];
        let got = read(&cut, &[(0, 48, 60), (48, 24, 62)]);
        assert_eq!(got, [(0, 48, 60, false), (24, 12, 64, true), (48, 24, 62, false)], "and the next note is plain");
    }
}
