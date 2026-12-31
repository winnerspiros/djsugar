//! The audio editor's document: sound held as pieces of shared buffers, so a cut, a paste or an undo moves
//! pointers and never the sound itself, with markers and a loop that stay on the sound they were put on.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use djsugar_studio::Sample;

use crate::create::cue::{Cues, Looped, Part};

/// Frames to one entry of a buffer's peaks.
const BLOCK: usize = 256;

/// The lowest and highest sample of each side.
pub type Peak = [f32; 4];
const NONE: Peak = [f32::MAX, f32::MIN, f32::MAX, f32::MIN];

fn widen(p: &mut Peak, q: Peak) {
    *p = [p[0].min(q[0]), p[1].max(q[1]), p[2].min(q[2]), p[3].max(q[3])];
}

/// Sound that never changes, with its peaks for drawing.
#[derive(Debug)]
pub struct Buf {
    pub s: Sample,
    peaks: Vec<Peak>,
}

impl Buf {
    pub fn new(s: Sample) -> Arc<Buf> {
        let side = |b: &[f32]| b.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &x| (lo.min(x), hi.max(x)));
        let blocks = s.left.chunks(BLOCK).zip(s.right.chunks(BLOCK));
        let peaks = blocks.map(|(l, r)| (side(l), side(r))).map(|(l, r)| [l.0, l.1, r.0, r.1]).collect();
        Arc::new(Buf { s, peaks })
    }

    /// The peak over `from..to`; from the blocks when the span is wide, which reach over its ends by up to one.
    fn peak(&self, from: usize, to: usize) -> Peak {
        let mut p = NONE;
        if to - from >= BLOCK * 2 {
            for q in &self.peaks[from / BLOCK..to.div_ceil(BLOCK).min(self.peaks.len())] {
                widen(&mut p, *q);
            }
        } else {
            for (l, r) in self.s.left[from..to].iter().zip(&self.s.right[from..to]) {
                widen(&mut p, [*l, *l, *r, *r]);
            }
        }
        p
    }
}

/// `len` frames of a buffer from its frame `from`.
#[derive(Clone, Debug)]
pub struct Piece {
    pub buf: Arc<Buf>,
    pub from: usize,
    pub len: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Doc {
    /// 0 while nothing has been put in.
    pub rate: f32,
    pub pieces: Vec<Piece>,
    /// Frames, in order, each once.
    pub marks: Vec<usize>,
    /// The names of the marks that have one, by their frame.
    pub names: BTreeMap<usize, String>,
    /// Stretches with a name, in order of where they start.
    pub parts: Vec<Part>,
    /// The part a sampler goes round while a key is held.
    pub looped: Option<Looped>,
    /// Parts something else plays, such as a loop's slices: each stays with its sound through every edit, and one
    /// whose sound is cut out is empty where the cut was.
    pub pins: Vec<Range<usize>>,
    /// How many times as long as at first the sound lasts by having been stretched or sped up, not cut.
    pub slower: f64,
}

/// Sound inside a span that was reworked: where it was in the span, where it is now, and whether it runs backwards.
#[derive(Clone, Debug, PartialEq)]
pub struct Moved {
    pub was: Range<usize>,
    pub now: Range<usize>,
    pub back: bool,
}

impl Moved {
    /// Where the place `m` of the old span is now, as near as it can be.
    fn to(&self, m: usize) -> usize {
        let m = m.clamp(self.was.start, self.was.end) - self.was.start;
        let share = m as f64 / self.was.len().max(1) as f64;
        let at = (if self.back { 1.0 - share } else { share } * self.now.len() as f64).round() as usize;
        self.now.start + at.min(self.now.len())
    }
}

impl PartialEq for Doc {
    /// The same pieces of the same buffers, not the same sound.
    fn eq(&self, o: &Doc) -> bool {
        let same = |a: &Piece, b: &Piece| Arc::ptr_eq(&a.buf, &b.buf) && (a.from, a.len) == (b.from, b.len);
        self.marks == o.marks
            && self.names == o.names
            && self.parts == o.parts
            && self.looped == o.looped
            && self.pieces.len() == o.pieces.len()
            && self.pieces.iter().zip(&o.pieces).all(|(a, b)| same(a, b))
    }
}

/// The pieces of `all` between frames `r`.
fn cut(all: &[Piece], r: &Range<usize>) -> Vec<Piece> {
    let mut at = 0;
    let mut out = Vec::new();
    for p in all {
        let (a, b) = (r.start.max(at), r.end.min(at + p.len));
        if a < b {
            out.push(Piece { buf: p.buf.clone(), from: p.from + a - at, len: b - a });
        }
        at += p.len;
    }
    out
}

pub fn length(pieces: &[Piece]) -> usize {
    pieces.iter().map(|p| p.len).sum()
}

impl Doc {
    pub fn new(s: Sample) -> Doc {
        let rate = s.rate;
        Doc { rate, pieces: whole(s), slower: 1.0, ..Doc::default() }
    }

    pub fn len(&self) -> usize {
        length(&self.pieces)
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    pub fn secs(&self, frames: usize) -> f64 {
        frames as f64 / f64::from(self.rate.max(1.0))
    }

    fn clamped(&self, r: Range<usize>) -> Range<usize> {
        let n = self.len();
        r.start.min(n)..r.end.clamp(r.start.min(n), n)
    }

    pub fn slice(&self, r: Range<usize>) -> Vec<Piece> {
        cut(&self.pieces, &self.clamped(r))
    }

    /// The sound of `r`, in one buffer.
    pub fn read(&self, r: Range<usize>) -> Sample {
        join(self.rate, &self.slice(r))
    }

    /// `r` replaced with `new`. Marks after it move with the sound; those inside it are kept at the same share of
    /// it when it was reworked, and go when it was taken out.
    pub fn replace(&mut self, r: Range<usize>, new: Vec<Piece>) {
        let r = self.clamped(r);
        let (was, now) = (r.len(), length(&new));
        let mut pieces = cut(&self.pieces, &(0..r.start));
        let tail = cut(&self.pieces, &(r.end..self.len()));
        pieces.extend(new);
        pieces.extend(tail);
        self.pieces = pieces;
        // Where a place in the old sound is now; none for one that was cut out.
        let to = |m: usize| match m {
            m if m >= r.end => Some(m - was + now),
            m if m > r.start && now == 0 => None,
            m if m > r.start => Some(r.start + ((m - r.start) as f64 * now as f64 / was as f64) as usize),
            m => Some(m),
        };
        for p in &mut self.pins {
            let start = to(p.start).unwrap_or(r.start);
            // What is put in where a part ends is not of it.
            let end = if p.end == r.start { p.end } else { to(p.end).unwrap_or(r.start) };
            *p = start.min(end)..end;
        }
        self.marks = self.marks.iter().filter_map(|m| to(*m)).collect();
        self.marks.dedup();
        self.names = std::mem::take(&mut self.names).into_iter().filter_map(|(m, n)| Some((to(m)?, n))).collect();
        let span = |s: &Range<usize>| {
            let (a, b) = (to(s.start).unwrap_or(r.start), to(s.end).unwrap_or(r.start));
            (b > a + 1).then_some(a..b)
        };
        self.looped = self.looped.take().and_then(|l| Some(Looped { span: span(&l.span)?, ..l }));
        self.parts = self.parts.drain(..).filter_map(|p| Some(Part { span: span(&p.span)?, ..p })).collect();
    }

    /// `r` replaced with `new`, the same sound reworked, in which what was in each of `moved` is now where that says;
    /// with none, all of it is in proportion.
    pub fn rework(&mut self, r: Range<usize>, new: Vec<Piece>, moved: &[Moved]) {
        let r = self.clamped(r);
        let before = self.pins.clone();
        self.replace(r.clone(), new);
        let inside = |p: &Range<usize>| p.start >= r.start && p.end <= r.end;
        for (p, was) in self.pins.iter_mut().zip(before).filter(|(_, was)| inside(was)) {
            let (a, b) = (was.start - r.start, was.end - r.start);
            let from = moved.iter().find(|m| m.was.end > a).or(moved.last());
            let end = moved.iter().find(|m| m.was.end >= b).or(moved.last());
            if let (Some(from), Some(end)) = (from, end) {
                let (x, y) = (r.start + from.to(a), r.start + end.to(b));
                *p = x.min(y)..x.max(y);
            }
        }
    }

    /// Only `r` kept.
    pub fn crop(&mut self, r: Range<usize>) {
        let r = self.clamped(r);
        self.pieces = cut(&self.pieces, &r);
        self.marks.retain(|m| r.contains(m));
        self.marks.iter_mut().for_each(|m| *m -= r.start);
        let to = |m: usize| m.clamp(r.start, r.end) - r.start;
        self.pins.iter_mut().for_each(|p| *p = to(p.start)..to(p.end));
        let names = self.names.range(r.clone()).map(|(m, n)| (m - r.start, n.clone())).collect();
        self.names = names;
        let span = |s: &Range<usize>| {
            let (a, b) = (s.start.max(r.start), s.end.min(r.end));
            (b > a + 1).then(|| a - r.start..b - r.start)
        };
        self.looped = self.looped.take().and_then(|l| Some(Looped { span: span(&l.span)?, ..l }));
        self.parts = self.parts.drain(..).filter_map(|p| Some(Part { span: span(&p.span)?, ..p })).collect();
    }

    /// All that is marked in it, to be written with it. A mark on the very start parts nothing.
    pub fn cues(&self) -> Cues {
        Cues {
            marks: self.marks.iter().copied().filter(|m| *m > 0).collect(),
            names: self.names.clone(),
            parts: self.parts.clone(),
            looped: self.looped.clone(),
        }
    }

    /// Takes in what is marked in the file it was read from, as far as it goes.
    pub fn mark_as(&mut self, c: Cues) {
        let n = self.len();
        self.marks = c.marks;
        self.marks.retain(|m| *m < n);
        self.names = c.names;
        self.names.retain(|m, _| *m < n);
        self.parts = c.parts;
        self.parts.retain(|p| p.span.end <= n);
        self.looped = c.looped.filter(|l| l.span.end <= n);
    }

    /// `s` summed onto the sound from `at`, the document made longer where it reaches past the end.
    pub fn mix(&mut self, at: usize, s: &Sample) {
        let (n, to) = (self.len(), at + s.len());
        if to > n {
            self.pieces.extend(whole(silence(self.rate, to - n)));
        }
        let mut under = self.read(at..to);
        for (a, b) in under.left.iter_mut().zip(&s.left).chain(under.right.iter_mut().zip(&s.right)) {
            *a += b;
        }
        self.replace(at..to, whole(under));
    }

    /// Puts a mark at `at`, or takes the one within `near` frames of it away.
    pub fn toggle_mark(&mut self, at: usize, near: usize) {
        let i = self.marks.partition_point(|&m| m < at);
        let close = |k: usize| self.marks.get(k).is_some_and(|m| m.abs_diff(at) <= near);
        if close(i) {
            self.marks.remove(i);
        } else if i > 0 && close(i - 1) {
            self.marks.remove(i - 1);
        } else {
            self.marks.insert(i, at.min(self.len()));
        }
        self.known();
    }

    /// A mark that went takes its name along.
    fn known(&mut self) {
        let marks = &self.marks;
        self.names.retain(|m, _| marks.binary_search(m).is_ok());
    }

    /// Mark `i` put at frame `to` under its own name; no further than its neighbours.
    pub fn move_mark(&mut self, i: usize, to: usize) {
        let Some(&was) = self.marks.get(i) else { return };
        let lo = i.checked_sub(1).map_or(0, |k| self.marks[k] + 1);
        let hi = self.marks.get(i + 1).map_or(self.len(), |m| m - 1);
        let to = to.clamp(lo, hi.max(lo));
        self.marks[i] = to;
        if let Some(name) = self.names.remove(&was) {
            self.names.insert(to, name);
        }
    }

    /// The marks inside `r` put at `to`, one for one and with their names when they are as many.
    pub fn place_marks(&mut self, r: &Range<usize>, to: &[usize]) {
        let was: Vec<usize> = self.marks.iter().copied().filter(|m| *m > r.start && *m < r.end).collect();
        let same = was.len() == to.len();
        let names: Vec<_> = was.iter().zip(to).filter_map(|(m, to)| Some((*to, self.names.get(m)?.clone()))).collect();
        self.set_marks(r, to.iter().copied());
        if same {
            self.names.extend(names);
        }
    }

    /// `span` named as a part of its own, in place of one there already.
    pub fn name_part(&mut self, span: Range<usize>, name: String) {
        self.parts.retain(|p| p.span != span);
        let i = self.parts.partition_point(|p| (p.span.start, p.span.end) < (span.start, span.end));
        self.parts.insert(i, Part { span, name });
    }

    /// What `span` is called: its part's name, or that of the mark it starts on.
    pub fn name_of(&self, span: &Range<usize>) -> Option<&str> {
        let part = self.parts.iter().find(|p| p.span == *span).map(|p| p.name.as_str());
        part.or_else(|| self.names.get(&span.start).map(String::as_str)).filter(|n| !n.is_empty())
    }

    /// The marks inside `r` replaced with `marks`.
    pub fn set_marks(&mut self, r: &Range<usize>, marks: impl IntoIterator<Item = usize>) {
        self.marks.retain(|m| !r.contains(m));
        self.marks.extend(marks.into_iter().filter(|m| r.contains(m)));
        self.marks.sort_unstable();
        self.marks.dedup();
        self.known();
    }

    /// The spans between the marks inside `r`, its own ends included.
    pub fn regions(&self, r: &Range<usize>) -> Vec<Range<usize>> {
        let inside = self.marks.iter().copied().filter(|m| *m > r.start && *m < r.end);
        let edges: Vec<usize> = [r.start].into_iter().chain(inside).chain([r.end]).collect();
        edges.windows(2).map(|w| w[0]..w[1]).filter(|r| !r.is_empty()).collect()
    }

    /// The span between marks that `at` is in.
    pub fn region_at(&self, at: usize) -> Range<usize> {
        let i = self.marks.partition_point(|&m| m <= at);
        let from = i.checked_sub(1).map_or(0, |k| self.marks[k]);
        from..self.marks.get(i).copied().unwrap_or(self.len())
    }

    /// The peaks of `n` columns of `per` frames each from frame `from`; empty columns past the end are flat.
    pub fn columns(&self, from: f64, per: f64, n: usize, out: &mut Vec<Peak>) {
        out.clear();
        out.resize(n, NONE);
        let mut at = 0;
        for p in &self.pieces {
            let first = (((at as f64 - from) / per).floor().max(0.0)) as usize;
            for (i, col) in out.iter_mut().enumerate().skip(first) {
                let a = (from + i as f64 * per).max(0.0) as usize;
                let b = ((from + (i + 1) as f64 * per).max(0.0) as usize).max(a + 1);
                if a >= at + p.len {
                    break;
                }
                let (a, b) = (a.max(at), b.min(at + p.len));
                if a < b {
                    widen(col, p.buf.peak(p.from + a - at, p.from + b - at));
                }
            }
            at += p.len;
        }
        for c in out {
            if c[0] > c[1] {
                *c = [0.0; 4];
            }
        }
    }

    /// The nearest frame to `at`, within `reach`, where the sound crosses zero going up; `at` when there is none.
    pub fn zero_near(&self, at: usize, reach: usize) -> usize {
        let from = at.saturating_sub(reach);
        let s = self.read(from..at + reach + 1);
        let sum = |i: usize| s.left[i] + s.right[i];
        let crossings = (1..s.len()).filter(|&i| sum(i - 1) <= 0.0 && sum(i) > 0.0);
        crossings.map(|i| from + i).min_by_key(|i| i.abs_diff(at)).unwrap_or(at)
    }
}

/// A sample as pieces: one, or none when it is empty.
pub fn whole(s: Sample) -> Vec<Piece> {
    let len = s.len();
    if len == 0 { Vec::new() } else { vec![Piece { buf: Buf::new(s), from: 0, len }] }
}

pub fn silence(rate: f32, frames: usize) -> Sample {
    Sample { rate, left: vec![0.0; frames], right: vec![0.0; frames] }
}

/// Pieces copied into one sample.
pub fn join(rate: f32, pieces: &[Piece]) -> Sample {
    let n = length(pieces);
    let (mut left, mut right) = (Vec::with_capacity(n), Vec::with_capacity(n));
    for p in pieces {
        left.extend_from_slice(&p.buf.s.left[p.from..p.from + p.len]);
        right.extend_from_slice(&p.buf.s.right[p.from..p.from + p.len]);
    }
    Sample { rate, left, right }
}

/// The most steps kept, and the most sound (in bytes) the undone and past ones may hold.
const STEPS: usize = 200;
const HELD: usize = if cfg!(any(target_os = "android", target_os = "ios")) { 256 << 20 } else { 2 << 30 };

/// Every state the document has been in, each with what made it.
#[derive(Debug)]
pub struct History {
    /// Each with a number of its own, never given twice.
    steps: Vec<(String, Doc, u64)>,
    at: usize,
    made: u64,
}

impl History {
    pub fn new(label: &str, doc: Doc) -> History {
        History { steps: vec![(label.to_owned(), doc, 0)], at: 0, made: 0 }
    }

    pub fn now(&self) -> &Doc {
        &self.steps[self.at].1
    }

    /// The number of the state now, to tell what was made of it.
    pub fn id(&self) -> u64 {
        self.steps[self.at].2
    }

    /// A new state after this one; what was undone goes, and the oldest go once they hold too much sound.
    pub fn push(&mut self, label: String, doc: Doc) {
        self.steps.truncate(self.at + 1);
        self.made += 1;
        self.steps.push((label, doc, self.made));
        while self.steps.len() > 2 && (self.steps.len() > STEPS || self.held() > HELD) {
            self.steps.remove(0);
        }
        self.at = self.steps.len() - 1;
    }

    /// Bytes of sound kept by all states together, each buffer once.
    fn held(&self) -> usize {
        let mut seen = std::collections::HashSet::new();
        let bufs = self.steps.iter().flat_map(|s| &s.1.pieces).map(|p| &p.buf);
        bufs.filter(|b| seen.insert(Arc::as_ptr(b))).map(|b| b.s.len() * 8).sum()
    }

    /// Goes to state `i` of [`History::labels`]; false when already there or there is none.
    pub fn go(&mut self, i: usize) -> bool {
        let moved = i < self.steps.len() && i != self.at;
        if moved {
            self.at = i;
        }
        moved
    }

    pub fn at(&self) -> usize {
        self.at
    }

    pub fn labels(&self) -> impl ExactSizeIterator<Item = &str> {
        self.steps.iter().map(|s| s.0.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(n: usize) -> Sample {
        Sample::mono(1000.0, (0..n).map(|i| i as f32).collect())
    }

    fn heard(d: &Doc) -> Vec<f32> {
        d.read(0..d.len()).left
    }

    #[test]
    fn cuts_and_pastes_move_sound_and_marks_without_copying_it() {
        let mut d = Doc::new(ramp(10));
        (d.marks, d.pins) = (vec![2, 5, 8], vec![0..4, 4..5, 5..10]);
        let clip = d.slice(3..6);
        d.replace(3..6, Vec::new());
        assert_eq!(heard(&d), [0.0, 1.0, 2.0, 6.0, 7.0, 8.0, 9.0]);
        assert_eq!(d.marks, [2, 5], "the one cut out goes, the one after moves");
        assert_eq!(d.pins, [0..3, 3..3, 3..7], "a part cut out is empty where the cut was");
        d.replace(1..1, clip.clone());
        assert_eq!(heard(&d), [0.0, 3.0, 4.0, 5.0, 1.0, 2.0, 6.0, 7.0, 8.0, 9.0]);
        assert!(Arc::ptr_eq(&d.pieces[0].buf, &clip[0].buf), "still the same buffer");
        assert_eq!(d.marks, [5, 8]);
        d.crop(4..8);
        assert_eq!((heard(&d), d.marks.clone()), (vec![1.0, 2.0, 6.0, 7.0], vec![1]));
    }

    #[test]
    fn the_loop_stays_on_its_sound_and_goes_with_it() {
        let looped = |span| Some(Looped { span, root: 60 });
        let mut d = Doc::new(ramp(100));
        d.looped = looped(20..60);
        d.replace(0..10, Vec::new());
        assert_eq!(d.looped, looped(10..50));
        d.replace(0..20, whole(ramp(40)));
        assert_eq!(d.looped, looped(20..70));
        d.crop(30..60);
        assert_eq!(d.looped, looped(0..30));
        d.replace(0..30, Vec::new());
        assert_eq!(d.looped, None);
    }

    #[test]
    fn names_and_parts_go_with_their_sound() {
        let mut d = Doc::new(ramp(100));
        d.marks = vec![20, 50, 80];
        d.names = BTreeMap::from([(20, "A".into()), (80, "C".into())]);
        d.name_part(50..90, "Late".into());
        d.name_part(10..40, "Early".into());
        d.replace(0..10, Vec::new());
        assert_eq!((d.names.get(&10).unwrap().as_str(), d.names.get(&70).unwrap().as_str()), ("A", "C"));
        assert_eq!(d.parts.iter().map(|p| p.span.clone()).collect::<Vec<_>>(), [0..30, 40..80]);
        assert_eq!((d.name_of(&(40..80)), d.name_of(&(10..40)), d.name_of(&(40..70))), (Some("Late"), Some("A"), None));
        d.move_mark(0, 60);
        assert_eq!((d.marks[0], d.names.get(&39).unwrap().as_str()), (39, "A"), "no further than the next");
        d.toggle_mark(39, 2);
        assert_eq!(d.names.len(), 1, "its name went with it");
        d.place_marks(&(30..90), &[42, 71]);
        assert_eq!((d.marks.clone(), d.names.get(&71).unwrap().as_str()), (vec![42, 71], "C"));
        d.crop(70..90);
        assert_eq!((d.marks.clone(), d.names.get(&1).unwrap().as_str()), (vec![1], "C"));
        assert_eq!(d.parts, [Part { span: 0..10, name: "Late".into() }]);
        let mut again = Doc::new(ramp(20));
        again.mark_as(d.cues());
        assert_eq!((again.marks, again.names, again.parts), (d.marks, d.names, d.parts));
    }

    #[test]
    fn parts_stay_with_their_sound_when_it_is_trimmed_turned_round_or_worked_in_pieces() {
        let mut d = Doc::new(ramp(100));
        d.pins = vec![10..40, 40..90, 95..100];
        let moved = |was, now, back| Moved { was, now, back };
        let was = d.clone();
        d.rework(0..100, whole(ramp(80)), &[moved(10..90, 0..80, false)]);
        assert_eq!(d.pins, [0..30, 30..80, 80..80], "ends taken off move the rest along");
        d = was.clone();
        d.rework(0..100, whole(ramp(100)), &[moved(0..100, 0..100, true)]);
        assert_eq!(d.pins, [60..90, 10..60, 0..5], "turned round, each is where its sound went");
        d = was.clone();
        let halves = [moved(0..40, 0..10, false), moved(40..100, 10..70, false)];
        d.rework(0..100, whole(ramp(70)), &halves);
        assert_eq!(d.pins, [3..10, 10..60, 65..70], "each piece as it was worked");
        d = was;
        d.replace(40..40, whole(ramp(5)));
        assert_eq!(d.pins, [10..40, 45..95, 100..105], "put in between two, it is neither's");
    }

    #[test]
    fn a_reworked_span_keeps_its_marks_at_their_share() {
        let mut d = Doc::new(ramp(100));
        d.marks = vec![20, 30, 60];
        d.replace(20..40, whole(ramp(40)));
        assert_eq!(d.marks, [20, 40, 80]);
    }

    #[test]
    fn mixing_past_the_end_makes_it_longer() {
        let mut d = Doc::new(Sample::mono(1000.0, vec![1.0; 4]));
        d.mix(2, &Sample::mono(1000.0, vec![0.5; 4]));
        assert_eq!(heard(&d), [1.0, 1.0, 1.5, 1.5, 0.5, 0.5]);
    }

    #[test]
    fn columns_show_the_same_peaks_from_blocks_and_from_samples() {
        let s = Sample::mono(1000.0, (0..40_000).map(|i| if i == 20_100 { 1.0 } else { 0.1 }).collect());
        let mut d = Doc::new(s);
        let cut = d.slice(0..100);
        d.replace(50..50, cut);
        let mut cols = Vec::new();
        for (per, n) in [(1000.0, 41), (100.0, 401), (0.5, 100)] {
            d.columns(0.0, per, n, &mut cols);
            if per > 1.0 {
                let top = cols.iter().position(|c| c[1] == 1.0).expect("the spike shows");
                assert_eq!(top, (20_200.0 / per) as usize);
            }
            assert!(cols[1..n - 2].iter().all(|c| c[0] == 0.1), "at {per}");
        }
        d.columns(39_000.0, 1000.0, 5, &mut cols);
        assert_eq!(cols[4], [0.0; 4], "past the end is flat");
    }

    #[test]
    fn marks_toggle_and_part_a_span_into_regions() {
        let mut d = Doc::new(ramp(100));
        for m in [50, 20] {
            d.toggle_mark(m, 2);
        }
        d.toggle_mark(51, 2);
        d.toggle_mark(70, 2);
        assert_eq!(d.marks, [20, 70]);
        assert_eq!(d.regions(&(10..100)), [10..20, 20..70, 70..100]);
        assert_eq!((d.region_at(5), d.region_at(20), d.region_at(99)), (0..20, 20..70, 70..100));
    }

    #[test]
    fn an_edge_goes_to_the_zero_crossing_beside_it() {
        let s = Sample::mono(1000.0, (0..200).map(|i| (i as f32 * 0.1 - 0.05).sin()).collect());
        let d = Doc::new(s);
        let at = d.zero_near(70, 40);
        let v = heard(&d);
        assert!(v[at - 1] <= 0.0 && v[at] > 0.0 && at.abs_diff(70) < 10, "{at}");
    }

    #[test]
    fn history_steps_back_forward_and_drops_what_was_undone() {
        let mut h = History::new("Open", Doc::new(ramp(3)));
        h.push("Cut".into(), Doc::new(ramp(2)));
        assert!(h.go(0) && h.now().len() == 3 && !h.go(9));
        h.push("Reverse".into(), Doc::new(ramp(3)));
        assert_eq!(h.labels().collect::<Vec<_>>(), ["Open", "Reverse"]);
        for _ in 0..STEPS + 5 {
            h.push("Gain".into(), Doc::new(ramp(1)));
        }
        assert_eq!((h.labels().len(), h.at()), (STEPS, STEPS - 1));
    }
}
