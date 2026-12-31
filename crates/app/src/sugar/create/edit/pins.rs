//! What pads play of a sound open in the editor: each part is pinned to its sound and followed through every edit,
//! so that once the sound is kept each pad plays what it did, and a loop that was slowed has its new tempo.

use std::ops::Range;
use std::path::{Path, PathBuf};

use super::super::pads::Part;
use super::doc::Doc;
use crate::create::pads::{Kit, Source};

/// A part of the document that stays with its sound: where it is, whether it runs backwards now, and how many times
/// as long it lasts for being stretched or sped up, not cut.
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub at: Range<usize>,
    pub back: bool,
    pub slower: f64,
}

/// What pads play of a file, as it was when the document was opened or last kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Played {
    file: PathBuf,
    /// The parts, each with the way round and the slowness its pin had then.
    parts: Vec<(Part, bool, f64)>,
    /// The whole document's own slowness then.
    slower: f64,
}

/// Where a part is after an edit, and how many times as long it lasts for being slower; none of it for a part with
/// nothing left to hear.
type Now = ((f32, f32), Option<f64>);

/// Two shares this near are the same place.
const NEAR: f32 = 1e-5;

impl Played {
    pub fn new(file: PathBuf, parts: Vec<Part>) -> Played {
        Played { file, parts: parts.into_iter().map(|p| (p, false, 1.0)).collect(), slower: 1.0 }
    }

    /// The pins that follow the parts in a document `n` frames long.
    pub fn pins(&self, n: usize) -> Vec<Pin> {
        let frame = |share: f32| ((f64::from(share) * n as f64).round() as usize).min(n);
        let pin = |(p, ..): &(Part, bool, f64)| Pin { at: frame(p.part.0)..frame(p.part.1), back: false, slower: 1.0 };
        self.parts.iter().map(pin).collect()
    }

    /// The same once `d` is kept in `file`.
    pub fn kept(&self, d: &Doc, file: PathBuf) -> Played {
        let parts = self.parts.iter().zip(&d.pins);
        let parts = parts.map(|((p, ..), pin)| (Part { part: share(d, pin), ..*p }, pin.back, pin.slower)).collect();
        Played { file, parts, slower: d.slower }
    }

    /// Where the part `of` is in `d`, and how much slower. A part no pad had when the document was opened goes with
    /// the one it was cut from, or else with what is about it.
    fn now(&self, d: &Doc, of: Part) -> Now {
        let same = |p: &Part| p.part == of.part;
        let own = |p: &Part| same(p) && (p.channel, p.pad, p.layer) == (of.channel, of.pad, of.layer);
        let at = self.parts.iter().position(|p| own(&p.0)).or_else(|| self.parts.iter().position(|p| same(&p.0)));
        let slower = |i: usize| (!d.pins[i].at.is_empty()).then(|| d.pins[i].slower / self.parts[i].2);
        if let Some(i) = at.filter(|i| *i < d.pins.len()) {
            return (share(d, &d.pins[i]), slower(i));
        }
        let (a, b) = of.part;
        let holds = |p: &Part| p.part.0 <= a + NEAR && b <= p.part.1 + NEAR && p.part.1 - p.part.0 > NEAR;
        if let Some(i) = self.parts.iter().take(d.pins.len()).position(|p| holds(&p.0)) {
            let (was, now) = (self.parts[i].0.part, share(d, &d.pins[i]));
            let into = |x: f32| ((x - was.0) / (was.1 - was.0)).clamp(0.0, 1.0);
            let (u, v) =
                if d.pins[i].back != self.parts[i].1 { (1.0 - into(b), 1.0 - into(a)) } else { (into(a), into(b)) };
            let put = |x: f32| now.0 + (now.1 - now.0) * x;
            return ((put(u), put(v)), slower(i));
        }
        // Between the ends of others, in proportion; where several were in one place, a start goes with the last of
        // them and an end with the first.
        let mut places = vec![(0.0, 0.0), (1.0, 1.0)];
        for ((p, ..), pin) in self.parts.iter().zip(&d.pins) {
            let now = share(d, pin);
            places.extend([(p.part.0, now.0), (p.part.1, now.1)]);
        }
        places.sort_unstable_by(|x, y| x.0.total_cmp(&y.0).then(x.1.total_cmp(&y.1)));
        let along = |before: Option<&(f32, f32)>, after: Option<&(f32, f32)>, x: f32| match (before, after) {
            (Some(p), Some(q)) if q.0 - p.0 > NEAR => p.1 + (q.1 - p.1) * ((x - p.0) / (q.0 - p.0)).clamp(0.0, 1.0),
            (Some(p), _) | (None, Some(p)) => p.1,
            (None, None) => x,
        };
        let i = places.partition_point(|p| p.0 <= a);
        let start = along(i.checked_sub(1).and_then(|i| places.get(i)), places.get(i), a);
        let i = places.partition_point(|p| p.0 < b);
        let end = match places.get(i).filter(|p| p.0 == b) {
            Some(p) => p.1,
            None => along(i.checked_sub(1).and_then(|i| places.get(i)), places.get(i), b),
        };
        ((start.min(end), start.max(end)), None)
    }

    /// Has the pads of `kit`, the channel's by its id, play `file`, where `d` is kept, in place of what they did.
    /// Whether any played it.
    pub fn put(&self, kit: &mut Kit, channel: u16, d: &Doc, file: &Path) -> bool {
        let whole = |p: (f32, f32)| p == (0.0, 1.0);
        let mut slower: Vec<f64> = Vec::new();
        for (pad, p) in kit.pads.iter().enumerate() {
            for (layer, l) in p.layers.iter().enumerate() {
                if matches!(&l.source, Source::File(f) if *f == self.file) {
                    let part = Part { channel, pad, layer, part: l.part };
                    let by = if whole(l.part) && !self.has(part) {
                        Some(d.slower / self.slower)
                    } else {
                        self.now(d, part).1
                    };
                    slower.extend(by);
                }
            }
        }
        // Only a loop all of whose slices are as much slower is at another tempo.
        let by = slower.first().copied().unwrap_or(1.0);
        let by = if slower.iter().all(|x| (x / by - 1.0).abs() < 0.01) { by } else { 1.0 };
        let moved = |pad, layer, part| {
            let of = Part { channel, pad, layer, part };
            // One that plays all of the sound still does.
            (!whole(part) || self.has(of)).then(|| self.now(d, of).0)
        };
        kit.play_instead(&self.file, file, moved, by as f32)
    }

    fn has(&self, of: Part) -> bool {
        self.parts.iter().any(|p| p.0 == of)
    }
}

/// The part of `d` pin `p` is, as shares of it.
fn share(d: &Doc, p: &Pin) -> (f32, f32) {
    let of = |at: usize| (at as f64 / d.len().max(1) as f64) as f32;
    (of(p.at.start), of(p.at.end))
}

#[cfg(test)]
mod tests {
    use super::super::doc::{Moved, whole};
    use super::*;
    use crate::create::pads::Pad;
    use djsugar_studio::Sample;

    const FOUR: [(f32, f32); 4] = [(0.0, 0.25), (0.25, 0.5), (0.5, 0.75), (0.75, 1.0)];

    fn sound(n: usize) -> Vec<super::super::doc::Piece> {
        whole(Sample::mono(1000.0, vec![0.1; n]))
    }

    /// The kit of `parts` of a sound a thousand frames long, changed in the pads by `meanwhile` and in the editor by
    /// `edit`, and then kept.
    fn kept(parts: &[(f32, f32)], meanwhile: impl Fn(&mut Kit), edit: impl Fn(&mut Doc)) -> Kit {
        let mut k = Kit::slices(Path::new("a.wav"), parts, Some(120.0));
        let of = |(pad, part): (usize, &(f32, f32))| Part { channel: 1, pad, layer: 0, part: *part };
        let played = Played::new("a.wav".into(), parts.iter().enumerate().map(of).collect());
        let mut d = Doc::new(Sample::mono(1000.0, vec![0.1; 1000]));
        d.pins = played.pins(1000);
        meanwhile(&mut k);
        edit(&mut d);
        assert!(played.put(&mut k, 1, &d, Path::new("b.wav")));
        assert_eq!(played.kept(&d, "b.wav".into()).pins(d.len()).len(), parts.len());
        k
    }

    fn near(k: &Kit, want: &[(f32, f32)]) {
        let got: Vec<_> = (0..k.pads.len()).filter_map(|i| k.slice(i)).collect();
        let close = |a: &(f32, f32), b: &(f32, f32)| (a.0 - b.0).abs() < 0.003 && (a.1 - b.1).abs() < 0.003;
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| close(a, b)), "{got:?}, not {want:?}");
    }

    fn back(d: &mut Doc) {
        let n = d.len();
        d.rework(0..n, sound(n), &[Moved { was: 0..n, now: 0..n, back: true }]);
    }

    #[test]
    fn a_slice_cut_in_two_meanwhile_stays_in_its_half() {
        let halves = |k: &mut Kit| {
            k.cut_at(0.875);
            k.cut_at(0.125);
        };
        let cut = [(0.0, 0.125), (0.125, 0.25), (0.25, 0.5), (0.5, 0.75), (0.75, 0.875), (0.875, 1.0)];
        near(&kept(&FOUR, halves, |_| {}), &cut);
        let round: Vec<_> = cut.iter().map(|p| (1.0 - p.1, 1.0 - p.0)).collect();
        near(&kept(&FOUR, halves, back), &round);
        near(&kept(&FOUR, halves, |d| (back(d), back(d)).0), &cut);
        // With sound put in ahead of the last, both halves of it are after that.
        let later = |d: &mut Doc| d.replace(750..750, sound(250));
        let want = [(0.0, 0.1), (0.1, 0.2), (0.2, 0.4), (0.4, 0.6), (0.8, 0.9), (0.9, 1.0)];
        near(&kept(&FOUR, halves, later), &want);
    }

    #[test]
    fn a_part_across_others_goes_between_where_they_went_and_one_copied_goes_with_its_twin() {
        let across = |k: &mut Kit| k.pads[1].layers[0].part = (0.375, 0.625);
        near(&kept(&FOUR, across, |_| {}), &[FOUR[0], (0.375, 0.625), FOUR[2], FOUR[3]]);
        let swapped = |k: &mut Kit| k.swap(0, 3);
        let gap = |d: &mut Doc| d.replace(750..750, sound(250));
        near(&kept(&FOUR, swapped, gap), &[(0.8, 1.0), (0.2, 0.4), (0.4, 0.6), (0.0, 0.2)]);
    }

    #[test]
    fn a_loop_is_at_another_tempo_when_all_of_its_slices_are_slower() {
        let middle = [(0.2, 0.45), (0.45, 0.7)];
        let twice = |r: Range<usize>| {
            move |d: &mut Doc| {
                d.slowed(&r, 2.0);
                let n = r.len() * 2;
                d.rework(r.clone(), sound(n), &[]);
            }
        };
        assert_eq!(kept(&middle, |_| {}, twice(200..700)).bpm, Some(60.0), "the loop alone in a longer file");
        assert_eq!(kept(&middle, |_| {}, twice(200..450)).bpm, Some(120.0), "one slice of two");
        assert_eq!(kept(&middle, |_| {}, |d| d.crop(200..500)).bpm, Some(120.0), "cut short is not faster");
        // In two goes, each slice by itself.
        let halves = |d: &mut Doc| {
            twice(450..700)(d);
            twice(200..450)(d);
        };
        assert_eq!(kept(&middle, |_| {}, halves).bpm, Some(60.0));
        // A pad with all of the sound is no slower for a part of it being so, and plays all of it.
        let all = |k: &mut Kit| {
            let source = k.pads[0].layers[0].source.clone();
            *k.pad_mut(4) = Pad::of("All", source);
        };
        let k = kept(&middle, all, twice(200..700));
        assert_eq!((k.bpm, k.pads[4].layers[0].part), (Some(120.0), (0.0, 1.0)));
        assert_eq!(kept(&middle, all, twice(0..1000)).bpm, Some(60.0));
    }
}
