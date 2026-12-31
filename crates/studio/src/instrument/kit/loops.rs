//! The loops a kit's pads are slices of: cut into them, cut anew, their cuts moved, and their slices told of as the
//! loop played them. Pads with other sounds stay as they are.

use std::path::Path;

use super::{BANK, Kit, Layer, Loop, PADS, Pad, Played, Source};

/// The least a slice is, as a share of its file.
const LEAST: f32 = 1e-3;

impl Kit {
    /// The loop in `file` cut into `parts` (shares of its length), one a pad; `bpm` is its tempo when known.
    pub fn slices(file: &Path, parts: &[(f32, f32)], bpm: Option<f32>) -> Self {
        let pads = parts.iter().take(PADS).enumerate().map(|(i, &part)| Pad {
            layers: vec![Layer { part, ..Layer::new(Source::File(file.to_owned())) }],
            name: (i + 1).to_string(),
            release: 10.0,
            ..Pad::default()
        });
        Self { pads: pads.collect(), cut: Some(file.to_owned()), bpm, fit: bpm.is_some(), more: Vec::new() }
    }

    /// Whether pad `i` is a slice of the open loop, and its part of it.
    pub fn slice(&self, i: usize) -> Option<(f32, f32)> {
        let (file, l) = (self.cut.as_ref()?, self.pads.get(i)?.layers.first()?);
        matches!(&l.source, Source::File(f) if f == file).then_some(l.part)
    }

    /// How many slices the open loop has.
    pub fn sliced(&self) -> usize {
        (0..self.pads.len()).filter(|&i| self.slice(i).is_some()).count()
    }

    /// The part of its file the open loop is.
    pub fn span(&self) -> Option<(f32, f32)> {
        let mut parts = (0..self.pads.len()).filter_map(|i| self.slice(i));
        let first = parts.next()?;
        Some((first.0, parts.next_back().unwrap_or(first).1))
    }

    /// The tempo `source` was played at when it is a loop that follows the song's.
    pub(super) fn tempo_of(&self, source: &Source) -> Option<f32> {
        let Source::File(file) = source else { return None };
        if self.cut.as_ref() == Some(file) {
            return self.bpm.filter(|_| self.fit);
        }
        self.more.iter().find(|l| l.file == *file).and_then(|l| l.bpm.filter(|_| l.fit))
    }

    /// Opens the loop pad `i` is a slice of, to be cut anew; whether another was open.
    pub fn open_loop(&mut self, i: usize) -> bool {
        let Some(Source::File(file)) = self.pads.get(i).and_then(|p| p.layers.first()).map(|l| &l.source) else {
            return false;
        };
        let Some(at) = self.more.iter().position(|l| l.file == *file) else { return false };
        let new = self.more.remove(at);
        self.put_away();
        (self.cut, self.bpm, self.fit) = (Some(new.file), new.bpm, new.fit);
        true
    }

    /// The loop pad `i` is a slice of, open or not.
    pub fn loop_of(&self, i: usize) -> Option<Loop> {
        let Source::File(file) = &self.pads.get(i)?.layers.first()?.source else { return None };
        if self.cut.as_ref() == Some(file) {
            return Some(Loop { file: file.clone(), bpm: self.bpm, fit: self.fit });
        }
        self.more.iter().find(|l| l.file == *file).cloned()
    }

    fn put_away(&mut self) {
        if let Some(file) = self.cut.take() {
            self.more.push(Loop { file, bpm: self.bpm.take(), fit: self.fit });
        }
    }

    /// Puts the slices of `new`, a loop just cut, on the pads with nothing on them, a bank of their own where one is
    /// free, and opens it. The first pad and how many slices found room; none when no pad is free, or that very
    /// loop is on the pads already.
    pub fn add_loop(&mut self, new: Self) -> Option<(usize, usize)> {
        let file = new.cut?;
        if self.cut.as_ref() == Some(&file) || self.more.iter().any(|l| l.file == file) {
            return None;
        }
        let free = |k: &Self, i: usize| k.pads.get(i).is_none_or(|p| p.layers.is_empty());
        let n = new.pads.len();
        let bank = (0..PADS).step_by(BANK).find(|&b| b + n <= PADS && (b..b + n).all(|i| free(self, i)));
        let places: Vec<usize> = (bank.unwrap_or(0)..PADS).filter(|&i| free(self, i)).take(n).collect();
        let first = *places.first()?;
        for (&i, pad) in places.iter().zip(new.pads) {
            // A strip and a key given to an empty pad stay its own.
            let was = self.pad_mut(i);
            *was = Pad { strip: was.strip, key: was.key, ..pad };
        }
        self.put_away();
        (self.cut, self.bpm, self.fit) = (Some(file), new.bpm, new.fit);
        Some((first, places.len()))
    }

    /// Cuts the open loop anew into `parts`; a slice that starts where one did keeps that one's settings. Its slices
    /// stand from where the first did, and other pads stay in their places as far as they are not needed.
    pub fn recut(&mut self, parts: &[(f32, f32)]) {
        let Some(file) = self.cut.clone() else { return };
        let mine: Vec<usize> = (0..self.pads.len()).filter(|&i| self.slice(i).is_some()).collect();
        let old: Vec<Pad> = mine.iter().map(|&i| std::mem::take(&mut self.pads[i])).collect();
        let from = mine.first().copied().unwrap_or(0);
        let mut left = parts.iter();
        for i in from..PADS {
            if self.pads.get(i).is_some_and(|p| !p.layers.is_empty()) {
                continue;
            }
            let Some(&part) = left.next() else { break };
            let same = |o: &&Pad| (o.layers[0].part.0 - part.0).abs() < 1e-4;
            let mut pad = old.iter().find(same).cloned().unwrap_or_else(|| {
                let mut new = Self::slices(&file, &[part], None);
                new.pads.remove(0)
            });
            pad.layers[0].part = part;
            *self.pad_mut(i) = pad;
        }
        // Pads left empty at the end are not there at all, past the first bank's.
        while self.pads.len() > parts.len().min(BANK) && self.pads.last().is_some_and(|p| *p == Pad::default()) {
            self.pads.pop();
        }
        self.number();
    }

    /// The open loop's slices still called by their numbers are called by those they have now.
    fn number(&mut self) {
        let mine: Vec<usize> = (0..self.pads.len()).filter(|&i| self.slice(i).is_some()).collect();
        for (n, i) in mine.into_iter().enumerate() {
            let p = &mut self.pads[i];
            if p.name.parse::<usize>().is_ok() {
                p.name = (n + 1).to_string();
            }
        }
    }

    /// The slice before slice `i`.
    fn before(&self, i: usize) -> Option<usize> {
        (0..i).rev().find(|&k| self.slice(k).is_some())
    }

    /// Cuts the slice under share `at` in two there; the pad that starts there, unless the kit is full or a cut is
    /// there already. The pads after it move up into the first empty one.
    pub fn cut_at(&mut self, at: f32) -> Option<usize> {
        let close = 1e-4;
        let i = (0..self.pads.len()).find(|&i| self.slice(i).is_some_and(|p| at > p.0 + close && at < p.1 - close))?;
        match self.pads[i + 1..].iter().position(|p| p.layers.is_empty()) {
            Some(gap) => drop(self.pads.remove(i + 1 + gap)),
            None if self.pads.len() >= PADS => return None,
            None => {}
        }
        let mut after = self.pads[i].clone();
        self.pads[i].layers[0].part.1 = at;
        after.layers[0].part.0 = at;
        after.key = None;
        self.pads.insert(i + 1, after);
        self.number();
        Some(i + 1)
    }

    /// Takes away the cut slice `i` starts at: it goes to the slice before, whose pad is given. The slices after it
    /// move down; what follows them stays.
    pub fn join(&mut self, i: usize) -> Option<usize> {
        let part = self.slice(i)?;
        let k = self.before(i)?;
        self.pads[k].layers[0].part.1 = part.1;
        self.pads.remove(i);
        let end = (i..self.pads.len()).find(|&n| self.slice(n).is_none());
        if let Some(end) = end.filter(|&n| self.pads[n..].iter().any(|p| !p.layers.is_empty())) {
            self.pads.insert(end, Pad::default());
        }
        self.number();
        Some(k)
    }

    /// Moves the cut slice `i` starts at, kept between its neighbours.
    pub fn move_cut(&mut self, i: usize, at: f32) {
        let Some(part) = self.slice(i) else { return };
        let before = self.before(i);
        let low = before.and_then(|k| self.slice(k)).map_or(0.0, |p| p.0 + LEAST);
        let at = at.clamp(low, (part.1 - LEAST).max(low));
        self.pads[i].layers[0].part.0 = at;
        if let Some(k) = before {
            self.pads[k].layers[0].part.1 = at;
        }
    }

    /// Moves the end of the last slice, kept after its start.
    pub fn move_end(&mut self, at: f32) {
        if let Some(i) = self.before(self.pads.len()) {
            let part = &mut self.pads[i].layers[0].part;
            part.1 = at.min(1.0).max((part.0 + LEAST).min(1.0));
        }
    }

    /// The slices as the open loop played them, its file being `seconds` long, at its own tempo or else at `bpm`.
    pub fn played(&self, seconds: f64, bpm: f64) -> Vec<Played> {
        let beats = seconds * self.bpm.map_or(bpm, f64::from) / 60.0;
        let start = self.span().map_or(0.0, |s| s.0);
        let one = |i: usize| {
            let (a, b) = self.slice(i)?;
            let at = |share: f32| f64::from(share - start) * beats;
            Some(Played { beat: at(a), beats: at(b) - at(a), key: self.key_of(i) })
        };
        (0..self.pads.len()).filter_map(one).collect()
    }

    /// Has every pad that plays the file `was` play `now`, which holds the same sound changed: `longer` is how many
    /// times as long the old one was. Slices stay at the same moments. Whether there was any.
    pub fn play_instead(&mut self, was: &Path, now: &Path, longer: f32) -> bool {
        let mut found = false;
        for l in self.pads.iter_mut().flat_map(|p| &mut p.layers) {
            if !matches!(&l.source, Source::File(f) if f == was) {
                continue;
            }
            found = true;
            l.source = Source::File(now.to_owned());
            if l.part != (0.0, 1.0) {
                // One past the new end is left with the last of the sound.
                let from = (l.part.0 * longer).min(1.0 - LEAST);
                l.part = (from, (l.part.1 * longer).clamp(from + LEAST, 1.0));
            }
        }
        let loops = self.cut.iter_mut().chain(self.more.iter_mut().map(|l| &mut l.file));
        loops.filter(|f| *f == was).for_each(|f| *f = now.to_owned());
        found
    }

    /// The keys of the pads with a sound that is no slice of the open loop.
    pub fn other_keys(&self) -> Vec<u8> {
        let other = |&i: &usize| !self.pads[i].layers.is_empty() && self.slice(i).is_none();
        (0..self.pads.len()).filter(other).map(|i| self.key_of(i)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_are_added_moved_and_taken_away() {
        let mut k = Kit::slices(Path::new("loop.wav"), &[(0.0, 0.5), (0.5, 1.0)], Some(120.0));
        assert_eq!(k.cut_at(0.25), Some(1));
        assert_eq!(k.cut_at(0.25), None, "one is there");
        let parts = |k: &Kit| (0..k.pads.len()).filter_map(|i| k.slice(i)).collect::<Vec<_>>();
        assert_eq!(parts(&k), [(0.0, 0.25), (0.25, 0.5), (0.5, 1.0)]);
        assert_eq!(k.pads[2].name, "3");
        k.move_cut(1, 0.3);
        k.move_cut(2, 0.0);
        assert_eq!(parts(&k)[0], (0.0, 0.3));
        assert!(parts(&k)[1].1 > 0.3 && parts(&k)[1].1 == parts(&k)[2].0, "a cut stays after the one before");
        assert_eq!((k.join(1), k.join(0)), (Some(0), None));
        let mut own = Kit::slices(Path::new("loop.wav"), &[(0.0, 0.5), (0.5, 1.0)], None);
        own.pads[0].key = Some(90);
        assert_eq!((own.cut_at(0.25), own.key_of(0), own.key_of(1)), (Some(1), 90, 37), "a key is one pad's");
        // The end goes no further than the file's, however close to it the last slice starts.
        let mut near = Kit::slices(Path::new("loop.wav"), &[(0.0, 0.9995), (0.9995, 1.0)], None);
        near.move_end(0.2);
        assert_eq!(near.slice(1), Some((0.9995, 1.0)));
        // With its first and last pads emptied, the loop is what is left between them.
        let mut some = Kit::slices(Path::new("loop.wav"), &[(0.0, 0.25), (0.25, 0.5), (0.5, 1.0)], None);
        (some.pads[0], some.pads[2]) = (Pad::default(), Pad::default());
        assert_eq!(some.span(), Some((0.25, 0.5)));
        assert_eq!((k.pads.len(), parts(&k)[0].0, parts(&k)[1].1), (2, 0.0, 1.0));
        // Two seconds at 120 are four beats.
        let k = Kit::slices(Path::new("loop.wav"), &[(0.0, 0.25), (0.25, 1.0)], Some(120.0));
        let p = k.played(2.0, 90.0);
        assert_eq!((p[1].beat, p[1].beats, p[1].key), (1.0, 3.0, 37));
        assert_eq!(k.regions(|_| Some((1, 1000)))[1].bpm, Some(120.0));
        assert_eq!(Kit { bpm: None, ..k.clone() }.played(2.0, 90.0)[1].beat, 0.75);
        let mut k = k;
        k.pads[1].semis = 5.0;
        k.recut(&[(0.125, 0.25), (0.25, 0.5), (0.5, 0.75)]);
        assert_eq!(k.pads.iter().map(|p| p.semis).collect::<Vec<_>>(), [0.0, 5.0, 0.0], "kept where it starts");
        assert_eq!((k.span(), k.played(2.0, 90.0)[1].beat), (Some((0.125, 0.75)), 0.5));
    }

    #[test]
    fn drums_and_another_loop_stay_beside_a_loop_cut_anew() {
        let eight = |file: &str, bpm| {
            let parts: Vec<_> = (0..8).map(|i| (i as f32 / 8.0, (i + 1) as f32 / 8.0)).collect();
            Kit::slices(Path::new(file), &parts, Some(bpm))
        };
        let mut k = eight("a.wav", 120.0);
        *k.pad_mut(9) = Pad::of("Kick", Source::Drum(0));
        assert_eq!((k.sliced(), k.slice(9), k.other_keys()), (8, None, vec![45]));
        assert_eq!(k.played(4.0, 90.0).len(), 8, "a drum is no slice");
        // The second loop takes the next bank, and is the one open.
        assert_eq!(k.add_loop(eight("b.wav", 100.0)), Some((16, 8)));
        assert_eq!((k.sliced(), k.slice(0), k.bpm, k.more.len()), (8, None, Some(100.0), 1));
        assert!(k.add_loop(eight("a.wav", 120.0)).is_none(), "it is there already");
        let r = k.regions(|_| Some((1, 800)));
        assert_eq!((r[0].bpm, r[8].bpm, r[9].bpm), (Some(120.0), None, Some(100.0)), "each at its own tempo");
        // The first is opened by one of its pads, and cut in more: round the drum, up to the second.
        assert!(k.open_loop(3) && !k.open_loop(3));
        let parts: Vec<_> = (0..16).map(|i| (i as f32 / 16.0, (i + 1) as f32 / 16.0)).collect();
        k.recut(&parts);
        assert_eq!((k.sliced(), k.pads[9].name.as_str(), k.pads[10].name.as_str()), (16, "Kick", "10"));
        assert_eq!(k.pads[16].layers[0].source, Source::File("b.wav".into()));
        assert_eq!(k.pads[24].name, "16", "what has no room before them stands after");
        k.recut(&parts[..4]);
        assert_eq!((k.sliced(), k.pads[9].name.as_str(), k.pads.len()), (4, "Kick", 24));
        // One slice more goes into the empty pad after, and one fewer leaves one: the rest stay put.
        assert_eq!(k.cut_at(0.03), Some(1));
        assert_eq!((k.pads[9].name.as_str(), k.pads[16].name.as_str()), ("Kick", "1"));
        assert_eq!(k.join(1), Some(0));
        assert_eq!((k.sliced(), k.pads[9].name.as_str(), k.pads[16].name.as_str()), (4, "Kick", "1"));
        let text = serde_json::to_string(&k).unwrap();
        assert_eq!(serde_json::from_str::<Kit>(&text).unwrap(), k);
        assert_eq!(k.clone().files().filter(|f| *f == Path::new("b.wav")).count(), 9);
    }
}
