//! Slide notes: none sounds itself, but the notes of its group that sound as it starts are carried to its key over
//! its length, each voice on its own, so chords slide and tails go on.

/// A note or a slide in any one count of time, both ends told.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Held {
    pub at: u64,
    pub end: u64,
    pub key: u8,
    /// Slides move only notes of their own group.
    pub group: u32,
    /// Bend in semitones, pan and modulation: as a note starts, and where a slide takes it.
    pub bend: f32,
    pub pan: f32,
    pub modulation: f32,
}

impl Held {
    fn levels(&self) -> [f32; 3] {
        [self.bend, self.pan, self.modulation]
    }
}

/// One note on its way: from `at` to `end` its bend, pan and modulation go evenly from `from` to `to`, but no
/// further than `stop`, where the note ends or another slide takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ramp {
    /// The note's place in the list given.
    pub note: usize,
    pub at: u64,
    pub end: u64,
    pub stop: u64,
    pub from: [f32; 3],
    pub to: [f32; 3],
}

/// The most a step of a ramp moves: a tenth of a semitone, and a 32nd of the pan or modulation.
const FINE: [f32; 3] = [10.0, 32.0, 32.0];

impl Ramp {
    /// Bend, pan and modulation at `t`.
    pub fn level(&self, t: u64) -> [f32; 3] {
        let u = (t.saturating_sub(self.at) as f64 / (self.end - self.at).max(1) as f64).min(1.0) as f32;
        std::array::from_fn(|i| if u >= 1.0 { self.to[i] } else { self.from[i] + (self.to[i] - self.from[i]) * u })
    }

    /// The times it is told at, no nearer each other than `least` and close enough that no step is heard, with the
    /// levels then.
    pub fn steps(self, least: u64) -> impl Iterator<Item = (u64, [f32; 3])> {
        let span = (self.end - self.at).max(1);
        let far = (0..3).map(|i| (self.to[i] - self.from[i]).abs() * FINE[i]).fold(0.0, f32::max);
        let n = (far.ceil() as u64).min(span / least.max(1)).max(u64::from(far > 0.0));
        (1..=n)
            .map(move |i| self.at + span * i / n)
            .take_while(move |&t| t < self.stop)
            .map(move |t| (t, self.level(t)))
    }
}

/// How `slides` move `notes`, both in order of their starts. Slides that start together take a chord lowest to
/// lowest; notes past the last of them keep their distance from the note it takes, so one slide moves a whole chord.
pub fn ramps(notes: &[Held], slides: &[Held]) -> Vec<Ramp> {
    let mut out: Vec<Ramp> = Vec::new();
    // The notes that may still sound, and the last ramp of each.
    let mut on: Vec<(usize, Option<usize>)> = Vec::new();
    let mut next = 0;
    let mut slides = slides.to_vec();
    slides.sort_by_key(|s| (s.at, s.group, s.key));
    for chord in slides.chunk_by(|a, b| (a.at, a.group) == (b.at, b.group)) {
        let (at, group) = (chord[0].at, chord[0].group);
        while notes.get(next).is_some_and(|n| n.at <= at) {
            on.push((next, None));
            next += 1;
        }
        on.retain(|&(n, _)| notes[n].end > at);
        let now = |&(n, last): &(usize, Option<usize>)| match last {
            Some(r) => out[r].level(at),
            None => notes[n].levels(),
        };
        let mut moved: Vec<(usize, usize, [f32; 3])> =
            on.iter().enumerate().filter(|(_, o)| notes[o.0].group == group).map(|(k, o)| (k, o.0, now(o))).collect();
        let height = |&(_, n, l): &(usize, usize, [f32; 3])| f32::from(notes[n].key) + l[0];
        moved.sort_by(|a, b| height(a).total_cmp(&height(b)));
        let mut far = 0.0;
        for (i, m @ &(k, n, from)) in moved.iter().enumerate() {
            let s = chord[i.min(chord.len() - 1)];
            if i < chord.len() {
                far = f32::from(s.key) + s.bend - height(m);
            }
            let last = &mut on[k].1;
            if let Some(r) = last {
                out[*r].stop = out[*r].stop.min(at);
            }
            *last = Some(out.len());
            let to = [from[0] + far, s.pan, s.modulation];
            out.push(Ramp { note: n, at, end: s.end.max(at + 1), stop: notes[n].end, from, to });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(at: u64, end: u64, key: u8) -> Held {
        Held { at, end, key, group: 0, bend: 0.0, pan: 0.0, modulation: 0.0 }
    }

    /// Which note each ramp moves, from which bend to which.
    fn bends(r: &[Ramp]) -> Vec<(usize, f32, f32)> {
        r.iter().map(|r| (r.note, r.from[0], r.to[0])).collect()
    }

    #[test]
    fn a_slide_carries_what_sounds_and_no_other() {
        let notes = [held(0, 100, 60), held(100, 300, 62), held(250, 400, 70)];
        let r = ramps(&notes, &[held(150, 200, 67)]);
        assert_eq!(bends(&r), [(1, 0.0, 5.0)], "the first has ended, the last not begun");
        assert_eq!((r[0].at, r[0].end, r[0].stop), (150, 200, 300));
        assert_eq!((r[0].level(175)[0], r[0].level(200)[0], r[0].level(280)[0]), (2.5, 5.0, 5.0), "and it stays");
        assert!(ramps(&notes, &[Held { group: 1, ..held(150, 200, 67) }]).is_empty(), "another colour's slide");
        assert!(ramps(&[], &[held(0, 9, 60)]).is_empty() && ramps(&notes, &[]).is_empty());
    }

    #[test]
    fn a_chord_goes_as_one_or_note_by_note() {
        let chord = [held(0, 100, 60), held(0, 100, 64), held(0, 100, 67)];
        assert_eq!(bends(&ramps(&chord, &[held(50, 60, 65)])), [(0, 0.0, 5.0), (1, 0.0, 5.0), (2, 0.0, 5.0)]);
        let r = ramps(&chord, &[held(50, 60, 71), held(50, 60, 59), held(50, 60, 62)]);
        assert_eq!(bends(&r), [(0, 0.0, -1.0), (1, 0.0, -2.0), (2, 0.0, 4.0)], "lowest to lowest");
        let r = ramps(&chord, &[held(50, 60, 59), held(50, 60, 66)]);
        assert_eq!(bends(&r)[2], (2, 0.0, 2.0), "the one left over goes with the one under it");
    }

    #[test]
    fn a_slide_takes_over_from_another_where_that_one_is() {
        let r = ramps(&[held(0, 100, 60)], &[held(10, 30, 70), held(20, 40, 60)]);
        assert_eq!(bends(&r), [(0, 0.0, 10.0), (0, 5.0, 0.0)]);
        assert_eq!((r[0].stop, r[1].stop), (20, 100));
        assert!(r[0].steps(1).all(|(t, _)| t < 20));
        let last = r[1].steps(1).last().unwrap();
        assert_eq!((last.0, last.1[0]), (40, 0.0), "it arrives");
    }

    #[test]
    fn steps_are_small_and_never_crowd() {
        let to = Held { pan: 1.0, modulation: 0.5, ..held(0, 48_000, 72) };
        let slow = ramps(&[held(0, 96_000, 60)], &[to])[0];
        let got: Vec<_> = slow.steps(64).collect();
        assert_eq!(got.len(), 120);
        assert!(got.windows(2).all(|w| w[1].1[0] - w[0].1[0] <= 0.101 && w[1].0 - w[0].0 >= 64));
        assert_eq!(got.last().unwrap().1, [12.0, 1.0, 0.5]);
        let quick = ramps(&[held(0, 9000, 60)], &[held(0, 640, 84)])[0];
        assert_eq!(quick.steps(64).count(), 10);
        let still = ramps(&[held(0, 9000, 60)], &[held(0, 640, 60)])[0];
        assert_eq!(still.steps(64).count(), 0, "nowhere to go, nothing told");
    }
}
