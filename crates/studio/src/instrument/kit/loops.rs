//! The loops a kit's pads are slices of: cut into them, cut anew, their cuts moved, and their slices told of as the
//! loop played them. Pads with other sounds stay as they are.

use std::path::{Path, PathBuf};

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

    /// The part of its file the open loop is, whichever pads its slices are on.
    pub fn span(&self) -> Option<(f32, f32)> {
        let parts = (0..self.pads.len()).filter_map(|i| self.slice(i));
        parts.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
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

    /// Every loop the pads have slices of, in the order of their files, whichever is open.
    pub fn loops(&self) -> Vec<Loop> {
        let open = self.cut.iter().map(|f| Loop { file: f.clone(), bpm: self.bpm, fit: self.fit });
        let mut all: Vec<Loop> = open.chain(self.more.iter().cloned()).filter(|l| self.plays(&l.file)).collect();
        all.sort_by(|a, b| a.file.cmp(&b.file));
        all
    }

    fn plays(&self, file: &Path) -> bool {
        self.pads.iter().flat_map(|p| &p.layers).any(|l| matches!(&l.source, Source::File(f) if f == file))
    }

    fn put_away(&mut self) {
        if let Some(file) = self.cut.take() {
            self.more.push(Loop { file, bpm: self.bpm.take(), fit: self.fit });
        }
    }

    /// Puts the slices of `new`, a loop just cut, on the pads with nothing on them, a bank of their own where one is
    /// free, and opens it. The first pad and how many slices found room; none when no pad is free, or one
    /// plays that very sound: it would be taken for a slice.
    pub fn add_loop(&mut self, new: Self) -> Option<(usize, usize)> {
        let file = new.cut?;
        // Loops whose slices are all gone from the pads are forgotten.
        let gone = |f: &PathBuf| !self.plays(f);
        let (open, kept) = (self.cut.as_ref().is_some_and(gone), self.loops());
        self.more.retain(|l| kept.contains(l));
        if open {
            (self.cut, self.bpm, self.fit) = (None, None, false);
        }
        if self.plays(&file) {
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

    /// The pads the open loop's slices are on, in order.
    fn places(&self) -> Vec<usize> {
        (0..self.pads.len()).filter(|&i| self.slice(i).is_some()).collect()
    }

    /// How many slices the open loop has room for: its own pads and those with nothing on them.
    pub fn room(&self) -> usize {
        let taken = self.pads.iter().enumerate().filter(|(i, p)| !p.layers.is_empty() && self.slice(*i).is_none());
        PADS - taken.count()
    }

    /// Puts `slices` on the pads the open loop is on, in order: with more of them, on free ones too, those after its
    /// first before those ahead of it. No other pad moves. False, and nothing done, when they do not all fit.
    fn lay(&mut self, slices: Vec<Pad>) -> bool {
        let mut on = self.places();
        let from = on.first().copied().unwrap_or(0);
        let free = |i: &usize| self.pads.get(*i).is_none_or(|p| p.layers.is_empty());
        // What an empty pad was given, the slice that comes onto it takes.
        let given = |i: usize| self.pads.get(i).map_or((None, None), |p| (p.strip, p.key));
        let short = slices.len().saturating_sub(on.len());
        let more: Vec<usize> = (from..PADS).chain((0..from).rev()).filter(free).take(short).collect();
        if more.len() < short {
            return false;
        }
        let mut places: Vec<_> =
            on.drain(..).map(|i| (i, (None, None))).chain(more.into_iter().map(|i| (i, given(i)))).collect();
        places.sort_unstable();
        for &(i, _) in &places {
            *self.pad_mut(i) = Pad::default();
        }
        for ((i, (strip, key)), pad) in places.into_iter().zip(slices) {
            *self.pad_mut(i) = Pad { strip: pad.strip.or(strip), key: pad.key.or(key), ..pad };
        }
        // Pads left empty at the end are not there at all.
        while self.pads.last().is_some_and(|p| *p == Pad::default()) {
            self.pads.pop();
        }
        self.number();
        true
    }

    /// Cuts the open loop anew into `parts`; a slice that starts where one did keeps that one's settings, and one
    /// that starts inside another its strip, colour and what it cuts off. False, and nothing done, when there are not pads enough for them.
    pub fn recut(&mut self, parts: &[(f32, f32)]) -> bool {
        let Some(file) = self.cut.clone() else { return false };
        let new = Self::slices(&file, parts, None).pads.into_iter().zip(parts).map(|(new, &part)| {
            let same = |i: &usize| self.slice(*i).is_some_and(|p| (p.0 - part.0).abs() < 1e-4);
            let over = |i: &usize| self.slice(*i).is_some_and(|p| (p.0..p.1).contains(&part.0));
            let like = |i: usize| {
                let was = &self.pads[i];
                Pad { strip: was.strip, colour: was.colour, choke: was.choke, cuts: was.cuts, ..new.clone() }
            };
            let places = self.places();
            let mut pad = match places.iter().find(|i| same(i)) {
                Some(&i) => self.pads[i].clone(),
                None => places.iter().find(|i| over(i)).map_or_else(|| new.clone(), |&i| like(i)),
            };
            pad.layers[0].part = part;
            pad
        });
        let new: Vec<Pad> = new.collect();
        self.lay(new)
    }

    /// The open loop's slices still called by their numbers are called by those they have now.
    fn number(&mut self) {
        for (n, i) in self.places().into_iter().enumerate() {
            let p = &mut self.pads[i];
            if p.name.parse::<usize>().is_ok() {
                p.name = (n + 1).to_string();
            }
        }
    }

    /// Cuts the first slice over share `at`: see [`Kit::cut_slice`].
    pub fn cut_at(&mut self, at: f32) -> Option<usize> {
        let i = self.places().into_iter().find(|&i| self.over(i, at))?;
        self.cut_slice(i, at)
    }

    /// Whether slice `i` can be cut at share `at`.
    fn over(&self, i: usize, at: f32) -> bool {
        let close = 1e-4;
        self.slice(i).is_some_and(|p| at > p.0 + close && at < p.1 - close)
    }

    /// Cuts slice `i` in two at share `at`; the pad that starts there, unless no pad is free or a cut is there
    /// already. The slices after it move up; other pads stay.
    pub fn cut_slice(&mut self, i: usize, at: f32) -> Option<usize> {
        let on = self.places();
        let n = on.iter().position(|&k| k == i).filter(|_| self.over(i, at))?;
        let mut all: Vec<Pad> = on.iter().map(|&i| self.pads[i].clone()).collect();
        let mut after = all[n].clone();
        all[n].layers[0].part.1 = at;
        after.layers[0].part.0 = at;
        after.key = None;
        all.insert(n + 1, after);
        self.lay(all).then(|| self.places()[n + 1])
    }

    /// The slice that comes before slice `i` in the loop, whichever pad it is on.
    fn earlier(&self, i: usize) -> Option<usize> {
        // An empty one that starts with it is before it.
        let place = |k: usize| self.slice(k).map(|p| (p.0, p.1, k));
        let order = |a: &(f32, f32, usize), b: &(f32, f32, usize)| {
            a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2))
        };
        let own = place(i)?;
        let all = self.places().into_iter().filter_map(place).filter(|p| order(p, &own).is_lt());
        all.max_by(order).map(|p| p.2)
    }

    /// Takes away the cut slice `i` starts at: it goes to the slice before it in the loop, whose pad is given. The
    /// slices after it move down; other pads stay.
    pub fn join(&mut self, i: usize) -> Option<usize> {
        let (part, before) = (self.slice(i)?, self.earlier(i)?);
        let on = self.places();
        let gone = on.iter().position(|&k| k == i)?;
        let into = on.iter().position(|&k| k == before)?;
        let mut all: Vec<Pad> = on.iter().map(|&i| self.pads[i].clone()).collect();
        all[into].layers[0].part.1 = part.1.max(all[into].layers[0].part.1);
        all.remove(gone);
        self.lay(all).then(|| on[into - usize::from(into > gone)])
    }

    /// Moves the cut slice `i` starts at, kept between its neighbours: the one before it in the loop ends there too,
    /// unless there is a gap between the two.
    pub fn move_cut(&mut self, i: usize, at: f32) {
        let Some(part) = self.slice(i) else { return };
        // The one that ends where it starts goes along; else it is kept from what ends before it.
        let ends = |k: &(usize, (f32, f32))| k.1.0 < part.0 && k.1.1 <= part.0 + 1e-5;
        let all = self.places().into_iter().filter_map(|k| Some((k, self.slice(k)?))).filter(ends);
        let before = all.max_by(|a, b| a.1.1.total_cmp(&b.1.1));
        let touches = before.filter(|(_, p)| (p.1 - part.0).abs() < 1e-5);
        let low = match (touches, before) {
            (Some((_, p)), _) => p.0 + LEAST,
            (None, Some((_, p))) => p.1,
            _ => 0.0,
        };
        let at = at.clamp(low, (part.1 - LEAST).max(low));
        self.pads[i].layers[0].part.0 = at;
        if let Some((k, _)) = touches {
            self.pads[k].layers[0].part.1 = at;
        }
    }

    /// The pad of the loop's last slice.
    pub fn last_slice(&self) -> Option<usize> {
        let end = |i: usize| self.slice(i).map_or(0.0, |p| p.1);
        self.places().into_iter().max_by(|a, b| end(*a).total_cmp(&end(*b)))
    }

    /// Moves the end of the last slice, kept after its start.
    pub fn move_end(&mut self, at: f32) {
        if let Some(i) = self.last_slice() {
            let part = &mut self.pads[i].layers[0].part;
            part.1 = at.min(1.0).max((part.0 + LEAST).min(1.0));
        }
    }

    /// The slices in the order the open loop played them, its file being `seconds` long, at its own tempo or else at `bpm`.
    pub fn played(&self, seconds: f64, bpm: f64) -> Vec<Played> {
        let beats = seconds * self.bpm.map_or(bpm, f64::from) / 60.0;
        let start = self.span().map_or(0.0, |s| s.0);
        let one = |i: usize| {
            let (a, b) = self.slice(i)?;
            let at = |share: f32| f64::from(share - start) * beats;
            Some(Played { beat: at(a), beats: at(b) - at(a), key: self.key_of(i) })
        };
        // One that is on several pads is played on the first.
        let first = |i: &usize| (0..*i).all(|k| self.slice(k) != self.slice(*i));
        let mut all: Vec<Played> = self.places().into_iter().filter(first).filter_map(one).collect();
        all.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        all
    }

    /// Has every pad that plays the file `was` play `now`, which holds the same sound changed: `moved` says for a pad,
    /// its layer and the part it played which it plays now, none for the same, and `slower` how many times as long the loop
    /// lasts. Whether there was any.
    pub fn play_instead(
        &mut self,
        was: &Path,
        now: &Path,
        moved: impl Fn(usize, usize, (f32, f32)) -> Option<(f32, f32)>,
        slower: f32,
    ) -> bool {
        let mut found = false;
        for (i, p) in self.pads.iter_mut().enumerate() {
            for (k, l) in p.layers.iter_mut().enumerate() {
                if matches!(&l.source, Source::File(f) if f == was) {
                    found = true;
                    l.source = Source::File(now.to_owned());
                    l.part = moved(i, k, l.part).unwrap_or(l.part);
                }
            }
        }
        let slower = slower.max(0.01);
        if self.cut.as_deref() == Some(was) {
            (self.cut, self.bpm) = (Some(now.to_owned()), self.bpm.map(|b| b / slower));
        }
        for l in self.more.iter_mut().filter(|l| l.file == was) {
            (l.file, l.bpm) = (now.to_owned(), l.bpm.map(|b| b / slower));
        }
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
        let mut fine = k.clone();
        (fine.pads[1].strip, fine.pads[1].choke, fine.pads[1].key) = (Some(3), 2, Some(90));
        fine.recut(&[(0.0, 0.25), (0.25, 0.3), (0.3, 0.5), (0.5, 1.0)]);
        let of = |i: usize| (fine.pads[i].strip, fine.pads[i].choke, fine.pads[i].key);
        assert_eq!(
            [of(0), of(1), of(2), of(3)],
            [(None, 0, None), (Some(3), 2, Some(90)), (Some(3), 2, None), (None, 0, None)]
        );
        // Of two pads on the same part, the one asked for is cut.
        let mut two = k.clone();
        *two.pad_mut(9) = two.pads[0].clone();
        assert_eq!((two.cut_slice(9, 0.1), two.slice(0)), (Some(9), k.slice(0)));
        assert_eq!((two.slice(3), two.slice(9)), (Some((0.0, 0.1)), Some((0.1, 0.25))));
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
    fn slices_out_of_order_or_with_one_gone_are_still_one_loop() {
        let four = [(0.0, 0.25), (0.25, 0.5), (0.5, 0.75), (0.75, 1.0)];
        let mut k = Kit::slices(Path::new("a.wav"), &four, Some(120.0));
        k.swap(0, 3);
        assert_eq!((k.span(), k.last_slice()), (Some((0.0, 1.0)), Some(0)));
        let p = k.played(2.0, 120.0);
        assert_eq!((p[0].beat, p[0].key, p[3].key), (0.0, 39, 36), "told in the loop's order");
        k.move_cut(1, 0.3);
        assert_eq!((k.slice(3), k.slice(1)), (Some((0.0, 0.3)), Some((0.3, 0.5))));
        k.move_end(0.9);
        assert_eq!(k.slice(0), Some((0.75, 0.9)));
        // It joins what comes before it in the loop, on the last pad, which then is one pad down.
        assert_eq!((k.join(1), k.sliced()), (Some(2), 3));
        assert_eq!((k.slice(2), k.slice(1), k.slice(0)), (Some((0.0, 0.5)), Some((0.5, 0.75)), Some((0.75, 0.9))));
        let mut gone = Kit::slices(Path::new("a.wav"), &[(0.0, 0.0), (0.0, 0.5), (0.5, 1.0)], None);
        assert_eq!((gone.join(1), gone.sliced(), gone.slice(0)), (Some(0), 2, Some((0.0, 0.5))), "an emptied one goes");
        // An empty pad's own strip and key are the slice's that comes onto it.
        (k.pad_mut(3).strip, k.pad_mut(3).key) = (Some(2), Some(70));
        k.cut_at(0.2);
        assert_eq!((k.sliced(), k.pads[3].strip, k.key_of(3)), (4, Some(2), 70));
        // One on two pads is cut on the pad that was taken hold of, and the one before it follows.
        let mut k = Kit::slices(Path::new("a.wav"), &four, None);
        *k.pad_mut(5) = k.pads[1].clone();
        k.move_cut(5, 0.2);
        assert_eq!((k.slice(5), k.slice(0)), (Some((0.2, 0.5)), Some((0.0, 0.2))));
        k.move_cut(5, 0.35);
        k.move_cut(5, 0.3);
        assert_eq!((k.slice(5), k.slice(0)), (Some((0.3, 0.5)), Some((0.0, 0.3))), "right and back again");
        // The slice before an emptied pad keeps its end, and the one after goes no further back than that.
        let mut k = Kit::slices(Path::new("a.wav"), &four, None);
        k.pads[2] = Pad::default();
        k.move_cut(3, 0.7);
        assert_eq!((k.slice(1), k.slice(3)), (Some((0.25, 0.5)), Some((0.7, 1.0))));
        k.move_cut(3, 0.1);
        assert_eq!(k.slice(3), Some((0.5, 1.0)));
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
        // The first is opened by one of its pads, and cut in more: round the drum and the second.
        assert!(k.open_loop(3) && !k.open_loop(3));
        let parts: Vec<_> = (0..16).map(|i| (i as f32 / 16.0, (i + 1) as f32 / 16.0)).collect();
        assert!(k.recut(&parts));
        assert_eq!((k.sliced(), k.pads[9].name.as_str(), k.pads[10].name.as_str()), (16, "Kick", "10"));
        assert_eq!((&k.pads[16].layers[0].source, k.pads[24].name.as_str()), (&Source::File("b.wav".into()), "16"));
        // More than there are pads for leaves all as it was.
        let was = k.clone();
        let many: Vec<_> = (0..PADS).map(|i| (i as f32 / 64.0, (i + 1) as f32 / 64.0)).collect();
        assert_eq!((k.room(), k.recut(&many), k == was), (PADS - 9, false, true));
        assert!(k.recut(&parts[..8]));
        assert_eq!((k.sliced(), k.pads[9].name.as_str(), k.pads.len()), (8, "Kick", 24));
        // One slice more and one fewer: the drum and the other loop stay on their keys.
        assert_eq!((k.cut_at(0.03), k.slice(8).is_some()), (Some(1), true));
        assert_eq!((k.cut_at(0.01), k.slice(9), k.slice(10).is_some()), (Some(1), None, true));
        assert_eq!((k.pads[9].name.as_str(), k.pads[16].name.as_str()), ("Kick", "1"));
        assert_eq!((k.join(1), k.join(1), k.join(0)), (Some(0), Some(0), None));
        assert_eq!((k.sliced(), k.pads[9].name.as_str(), k.pads[16].name.as_str()), (8, "Kick", "1"));
        // Ahead of its first slice there is room too, once there is none after.
        let mut last = Kit::default();
        *last.pad_mut(47) = Pad::of("Kick", Source::Drum(0));
        last.add_loop(eight("a.wav", 120.0)).unwrap();
        last.swap(0, 47);
        assert!(last.recut(&many[..60]) && last.sliced() == 60);
        let text = serde_json::to_string(&k).unwrap();
        assert_eq!(serde_json::from_str::<Kit>(&text).unwrap(), k);
        assert_eq!(k.clone().files().filter(|f| *f == Path::new("b.wav")).count(), 9);
        // Whichever is open, they are the same loops; and one taken off the pads can be put on again.
        let mut other = k.clone();
        assert!(other.open_loop(16) && other != k && other.loops() == k.loops());
        for p in &mut k.pads[..9] {
            *p = Pad::default();
        }
        assert_eq!(k.loops().len(), 1);
        assert_eq!(k.add_loop(eight("a.wav", 90.0)).map(|x| x.1), Some(8));
        assert_eq!((k.bpm, k.more.len()), (Some(90.0), 1));
        // The file changed: the parts go where they are told, and a loop twice as long is half as fast.
        let of = |i: usize, _, _| (i < 8).then(|| (i as f32 / 16.0, (i + 1) as f32 / 16.0));
        assert!(k.play_instead(Path::new("a.wav"), Path::new("c.wav"), of, 2.0));
        assert_eq!((k.bpm, k.span()), (Some(45.0), Some((0.0, 0.5))));
    }
}
