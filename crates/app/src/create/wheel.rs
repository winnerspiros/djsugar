//! The pitch wheel of a MIDI file read as slides: where it goes from one key's pitch to another's under held notes,
//! a slide note takes them there. What it does between, a vibrato or a scoop that comes back, is no slide.

use super::{Note, STEP};

/// The wheel has come to rest once it stands still this long, in ticks.
const REST: u32 = STEP / 2;
/// How near a whole semitone it is on it.
const NEAR: f32 = 0.03;
/// Notes looked back over for one still held.
const BACK: usize = 512;

/// One MIDI channel's wheel while its track is read.
pub(super) struct Wheel {
    /// The semitones it reaches each way, and which of the numbered settings a data message sets.
    reach: f32,
    number: [u8; 2],
    /// Where it was turned, and to how many semitones.
    turns: Vec<(u32, f32)>,
}

impl Default for Wheel {
    fn default() -> Self {
        Wheel { reach: 2.0, number: [127; 2], turns: Vec::new() }
    }
}

impl Wheel {
    pub(super) fn event(&mut self, at: u32, kind: u8, a: u8, b: u8) {
        match (kind, a) {
            (0xe0, _) => {
                let v = f32::from(u16::from(b) << 7 | u16::from(a));
                let to = (v - 8192.0) / 8192.0 * self.reach;
                // Of several turns on one tick the last one counts.
                match self.turns.last_mut() {
                    Some(t) if t.0 == at => t.1 = to,
                    _ => self.turns.push((at, to)),
                }
            }
            (0xb0, 101) => self.number[0] = b,
            (0xb0, 100) => self.number[1] = b,
            // These number settings of another kind.
            (0xb0, 98 | 99) => self.number = [127; 2],
            (0xb0, 6) if self.number == [0, 0] => self.reach = f32::from(b.clamp(1, 96)),
            _ => {}
        }
    }

    /// `notes`, in order of their starts, with the slides the wheel makes of them.
    pub(super) fn slide(&self, notes: &mut Vec<Note>) {
        if self.turns.iter().all(|t| t.1 == 0.0) || notes.is_empty() {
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
        // Where it comes to rest on a key's pitch: since when, till when, and the semitones it is off.
        let mut rests: Vec<(u32, u32, i32)> = vec![(0, self.turns[0].0, 0)];
        for (i, &(at, to)) in self.turns.iter().enumerate() {
            let next = self.turns.get(i + 1).map_or(u32::MAX, |t| t.0);
            // Cut short by the end of the notes, or by the next one, it was on its way to the nearest key.
            let short = !held(next.saturating_sub(1)) || struck(next);
            let still = next - at >= REST && (to - to.round()).abs() < NEAR;
            if !(short || still) {
                continue;
            }
            let to = to.round() as i32;
            match rests.last_mut() {
                Some(r) if r.2 == to => r.1 = next,
                _ => rests.push((at, next, to)),
            }
        }
        let mut slides = Vec::new();
        for w in rests.windows(2) {
            let ((_, from, _), (to, _, off)) = (w[0], w[1]);
            let on = notes[..before(from)].iter().rev().take(BACK);
            // One slide takes a whole chord with it by its lowest note.
            let Some(n) = on.filter(|n| n.at < from && n.at + n.len > from).min_by_key(|n| n.pitch) else { continue };
            let key = (i32::from(n.pitch) + off).clamp(0, 127) as u8;
            slides.push(Note { carry: true, ..Note::new(from, to.saturating_sub(from).max(1), key, n.vel) });
        }
        // A note struck with the wheel already turned sounds that far off its key.
        for n in &mut *notes {
            let i = rests.partition_point(|r| r.0 <= n.at);
            if let Some(&(_, till, off)) = i.checked_sub(1).map(|i| &rests[i])
                && n.at < till
            {
                n.pitch = (i32::from(n.pitch) + off).clamp(0, 127) as u8;
            }
        }
        notes.extend(slides);
        notes.sort_by_key(|n| (n.at, n.pitch));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `notes` become under a wheel turned at each of `turns`, a reach of 24 set first.
    fn read(turns: &[(u32, f32)], notes: &[(u32, u32, u8)]) -> Vec<(u32, u32, u8, bool)> {
        let mut w = Wheel::default();
        [(101, 0), (100, 0), (6, 24)].iter().for_each(|&(a, b)| w.event(0, 0xb0, a, b));
        for &(at, to) in turns {
            let [lo, hi] = super::super::midi::wheel(to);
            w.event(at, 0xe0, lo, hi);
        }
        let mut v = notes.iter().map(|&(at, len, key)| Note::new(at, len, key, 90)).collect();
        w.slide(&mut v);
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
