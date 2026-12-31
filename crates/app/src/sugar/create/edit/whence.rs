//! Where the sound of a document has gone in it: every stretch of what it was opened with, and of what was put in
//! since, is followed through every edit, so that what plays parts of the file, pads and their slices, plays the same
//! sound once the document is kept.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use super::super::pads::Part;
use super::doc::Doc;
use crate::create::pads::{Kit, Source};

/// A stretch of a sound that came into the document, where it is there now, whether it runs backwards, and how many
/// times as long it lasts for being stretched or sped up. Places are frames.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    /// Which sound, by a number no other has.
    of: u64,
    was: Range<f64>,
    now: Range<f64>,
    back: bool,
    slower: f64,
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
    pub fn to(&self, m: usize) -> usize {
        let m = m.clamp(self.was.start, self.was.end) - self.was.start;
        let share = m as f64 / self.was.len().max(1) as f64;
        let at = (if self.back { 1.0 - share } else { share } * self.now.len() as f64).round() as usize;
        self.now.start + at.min(self.now.len())
    }

    /// The same, counted from so many frames before both.
    pub fn later(self, was: usize, now: usize) -> Moved {
        let on = |r: Range<usize>, by: usize| r.start + by..r.end + by;
        Moved { was: on(self.was, was), now: on(self.now, now), back: self.back }
    }
}

impl From<(Range<usize>, Range<usize>)> for Moved {
    fn from((was, now): (Range<usize>, Range<usize>)) -> Moved {
        Moved { was, now, back: false }
    }
}

/// Where each stretch of all that came into a document is now, or was before it was cut out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Whence(Vec<Run>);

/// A part a pad plays, and the stretches of sound that is made of.
pub type Followed = (Part, Whence);

/// Places nearer than this are one.
const NEAR: f64 = 0.01;
/// The share of a loop that has to be as much slower for it to be at another tempo.
const MOST: f64 = 0.9;

fn long(r: &Range<f64>) -> f64 {
    r.end - r.start
}

/// What `a` and `b` have in common; empty when that is nothing.
fn both(a: &Range<f64>, b: &Range<f64>) -> Range<f64> {
    let start = a.start.max(b.start);
    start..a.end.min(b.end).max(start)
}

impl Run {
    /// All `n` frames of a sound that just came in, at `from`.
    fn new(from: f64, n: usize) -> Run {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let (of, n) = (NEXT.fetch_add(1, Ordering::Relaxed), n as f64);
        Run { of, was: 0.0..n, now: from..from + n, back: false, slower: 1.0 }
    }

    /// The part of the run that is at `now`, inside what it has.
    fn at(&self, now: Range<f64>) -> Run {
        Run { was: along(&self.now, &self.was, self.back, &now), now, ..*self }
    }

    /// Where `was`, inside what the run is of, is now.
    fn put(&self, was: &Range<f64>) -> Range<f64> {
        along(&self.was, &self.now, self.back, was)
    }
}

/// Where the span `of` inside `from` is in `to`, laid out in proportion, the other way round when `back`.
fn along(from: &Range<f64>, to: &Range<f64>, back: bool, of: &Range<f64>) -> Range<f64> {
    let share = |x: f64| ((x - from.start) / long(from).max(1e-9)).clamp(0.0, 1.0);
    let (a, b) = (share(of.start), share(of.end));
    let (a, b) = if back { (1.0 - b, 1.0 - a) } else { (a, b) };
    to.start + a * long(to)..to.start + b * long(to)
}

impl Whence {
    /// A sound `n` frames long, all of it where it is.
    pub fn new(n: usize) -> Whence {
        Whence(vec![Run::new(0.0, n)])
    }

    /// Parts every run that `at` is inside of there.
    fn split(&mut self, at: f64) {
        for i in 0..self.0.len() {
            let r = &self.0[i];
            if at > r.now.start + NEAR && at < r.now.end - NEAR {
                let (a, b) = (r.at(r.now.start..at), r.at(at..r.now.end));
                self.0[i] = a;
                self.0.push(b);
            }
        }
    }

    /// Follows the span `r` replaced with `n` frames of its own sound reworked, all of it so many times `slower`: what
    /// was in each of `moved` is where that says, and with none of them all is in proportion. With no frames it is
    /// taken out; an empty span has a new sound put in.
    pub fn replaced(&mut self, r: &Range<usize>, n: usize, moved: &[Moved], slower: f64) {
        let (from, to) = (r.start as f64, r.end as f64);
        let all = [Moved { was: 0..r.len(), now: 0..n, back: false }];
        let moved = if moved.is_empty() || n == 0 { &all[..] } else { moved };
        for m in moved {
            self.split(from + m.was.start as f64);
            self.split(from + m.was.end as f64);
        }
        self.split(from);
        self.split(to);
        for run in &mut self.0 {
            if run.now.start >= to - NEAR {
                let by = n as f64 - (to - from);
                run.now = run.now.start + by..run.now.end + by;
            } else if run.now.start >= from - NEAR {
                let mid = (run.now.start + run.now.end) * 0.5 - from;
                let far = |m: &Moved| (m.was.start as f64 - mid).max(mid - m.was.end as f64).max(0.0);
                let Some(m) = moved.iter().min_by(|a, b| far(a).total_cmp(&far(b))) else { continue };
                let span = |r: &Range<usize>| from + r.start as f64..from + r.end as f64;
                run.now = along(&span(&m.was), &span(&m.now), m.back, &run.now);
                run.back ^= m.back;
                run.slower *= slower;
            }
        }
        // What is put in is taken to be as slow as what it is put among.
        if r.is_empty() && n > 0 {
            let how: Vec<_> = self.0.iter().filter(|r| long(&r.now) > NEAR).map(|r| (long(&r.now), r.slower)).collect();
            self.0.push(Run { slower: slowness(&how).unwrap_or(1.0), ..Run::new(from, n) });
        }
    }

    /// The sound in `r`, to be put in elsewhere.
    pub fn copied(&self, r: &Range<usize>) -> Whence {
        let span = r.start as f64..r.end as f64;
        let runs = self.0.iter().map(|x| (x, both(&x.now, &span))).filter(|(_, b)| long(b) > NEAR);
        let own =
            runs.map(|(x, b)| x.at(b)).map(|x| Run { now: x.now.start - span.start..x.now.end - span.start, ..x });
        Whence(own.collect())
    }

    /// Follows `clip`, `was` frames of sound copied from a document, put in at `at`, `n` frames long now: what of it
    /// is nowhere else in this one any more has come back there.
    pub fn pasted(&mut self, at: usize, n: usize, clip: &Whence, was: usize) {
        for c in &clip.0 {
            let here = along(&(0.0..was as f64), &(at as f64..(at + n) as f64), false, &c.now);
            let gone = |r: &&mut Run| r.of == c.of && long(&r.now) < NEAR && long(&both(&r.was, &c.was)) > NEAR;
            for r in self.0.iter_mut().filter(gone) {
                let part = both(&r.was, &c.was);
                *r = Run { now: along(&c.was, &here, c.back, &part), was: part, back: c.back, slower: c.slower, ..*r };
            }
        }
    }

    /// Follows all but `r` taken away.
    pub fn cropped(&mut self, r: &Range<usize>) {
        let (from, to) = (r.start as f64, r.end as f64);
        self.split(from);
        self.split(to);
        for run in &mut self.0 {
            run.now = run.now.start.clamp(from, to) - from..run.now.end.clamp(from, to) - from;
        }
    }

    /// The stretches of sound that are in the part `of` of a document `n` frames long.
    fn part(&self, of: (f32, f32), n: usize) -> Whence {
        // A share says no nearer than this which frame it is; so little of a stretch is none of it.
        let least = 1.0 + n as f64 * 2e-7;
        let frame = |share: f32| (f64::from(share) * n as f64).round();
        let at = frame(of.0)..frame(of.1);
        let cut = |least: f64| {
            let runs = self.0.iter().map(|r| (r, both(&r.now, &at))).filter(|(_, b)| long(b) > least);
            runs.map(|(r, b)| r.at(b)).collect::<Vec<_>>()
        };
        let most = cut(least);
        Whence(if most.is_empty() { cut(0.0) } else { most })
    }

    /// Where the stretches `of` are in this document, from the first of them to the last, and for each how long it is,
    /// how much slower than at first, and how much slower it was in the document `before`. Where none of them is
    /// left, the place they were at.
    fn find(&self, of: &Whence, before: &Whence) -> (Range<f64>, Vec<(f64, f64, f64)>) {
        let mut out: Option<Range<f64>> = None;
        let (mut gone, mut how) = (None, Vec::new());
        for want in &of.0 {
            for r in self.0.iter().filter(|r| r.of == want.of) {
                let was = both(&r.was, &want.was);
                if long(&was) < NEAR {
                    continue;
                }
                let now = r.put(&was);
                if long(&now) < NEAR {
                    gone.get_or_insert(now.start);
                    continue;
                }
                let mid = (was.start + was.end) * 0.5;
                let then = before.0.iter().find(|b| b.of == r.of && b.was.contains(&mid));
                how.push((long(&was), r.slower, then.map_or(r.slower, |b| b.slower)));
                out = Some(out.map_or(now.clone(), |o| o.start.min(now.start)..o.end.max(now.end)));
            }
        }
        let at = gone.unwrap_or_else(|| self.0.iter().map(|r| r.now.end).fold(0.0, f64::max));
        (out.unwrap_or(at..at), how)
    }

    /// What the frames `r` of the document are made of.
    fn among(&self, r: &Range<f64>) -> Whence {
        let runs = self.0.iter().map(|x| (x, both(&x.now, r))).filter(|(_, b)| long(b) > NEAR);
        Whence(runs.map(|(x, b)| x.at(b)).collect())
    }

    /// How long all of `of` that is in this document lasts here.
    fn lasts(&self, of: &Whence) -> f64 {
        let runs = of.0.iter().flat_map(|o| self.0.iter().filter(move |r| r.of == o.of).map(move |r| (r, o)));
        runs.map(|(r, o)| (r, both(&r.was, &o.was)))
            .filter(|(_, w)| long(w) >= NEAR)
            .map(|(r, w)| long(&r.put(&w)))
            .sum()
    }

    /// Where the frames `r` of the document as it was `then` are now, from the first to the last, and whether nothing
    /// that was beside them then lies among them now; none when nothing is left of them.
    pub fn since(&self, then: &Whence, r: &Range<f64>) -> Option<(Range<f64>, bool)> {
        let of = then.among(r);
        let now = Some(self.find(&of, then).0).filter(|r| long(r) >= NEAR)?;
        let here = self.among(&now);
        let known = then.0.iter().filter(|t| long(&t.now) >= NEAR);
        let of_then =
            known.flat_map(|t| here.0.iter().filter(move |h| h.of == t.of).map(move |h| (h, both(&h.was, &t.was))));
        let all: f64 = of_then.filter(|(_, w)| long(w) >= NEAR).map(|(h, w)| long(&h.put(&w))).sum();
        let own = all - self.lasts(&of) < 1.0;
        Some((now, own))
    }

    /// How many times slower most of the frames `r` of the document as it was `then` are now.
    pub fn slower(&self, then: &Whence, r: &Range<f64>) -> f64 {
        let how = self.find(&then.among(r), then).1;
        slowness(&how.into_iter().map(|(n, now, was)| (n, now / was)).collect::<Vec<_>>()).unwrap_or(1.0)
    }

    /// Whether `other` is of the same sound.
    fn is(&self, other: &Whence) -> bool {
        let same = |(a, b): (&Run, &Run)| {
            a.of == b.of && (a.was.start - b.was.start).abs() < 1.0 && (a.was.end - b.was.end).abs() < 1.0
        };
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(same)
    }
}

/// What most of `how` (each a length and how much slower that is) is slower by; none where no one is most of it.
fn slowness(how: &[(f64, f64)]) -> Option<f64> {
    let all: f64 = how.iter().map(|h| h.0).sum();
    let alike = |by: f64| how.iter().filter(|h| (h.1 / by - 1.0).abs() < 0.01).map(|h| h.0).sum::<f64>();
    how.iter().map(|h| h.1).find(|by| alike(*by) >= all * MOST)
}

/// What pads play of the file a document was opened from or last kept in.
#[derive(Clone, Debug, PartialEq)]
pub struct Played {
    file: PathBuf,
    /// The document as it was then: its length, and what it was made of.
    long: usize,
    whence: Whence,
    /// The parts played then, each with what it is of: one whose sound was cut out would not say itself.
    parts: Vec<Followed>,
    tempos: Vec<Tempo>,
    /// What they played before it was last kept, which an undo of the song has them play again.
    pub before: Option<Box<Played>>,
}

/// The tempo a channel's loop has, and how much slower than at first the loop was that it is for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tempo {
    channel: u16,
    bpm: Option<f32>,
    slower: f64,
    /// It was set by hand since, so it says nothing of how slow the loop was at first.
    by_hand: bool,
}

impl Played {
    pub fn new(file: PathBuf, parts: Vec<Part>, d: &Doc) -> Played {
        let of = |p: Part| (p, d.whence.part(p.part, d.len()));
        Played {
            file,
            long: d.len(),
            whence: d.whence.clone(),
            parts: parts.into_iter().map(of).collect(),
            tempos: Vec::new(),
            before: None,
        }
    }

    /// The part `of`, if it was played then by the same layer of the same pad.
    fn own(&self, of: Part) -> Option<&Followed> {
        self.parts.iter().find(|p| p.0 == of)
    }

    /// What the part `of` the file, which `kit` plays, is made of.
    fn made(&self, kit: &Kit, of: Part) -> Whence {
        if let Some(own) = self.own(of) {
            return own.1.clone();
        }
        // On another pad now, it goes by its part: one that its own pad has no more, or else one all are the same as.
        // All of the file says too little for that.
        let same: Vec<&Followed> = self.parts.iter().filter(|p| p.0.part == of.part && of.part != (0.0, 1.0)).collect();
        let still = |p: &Part| {
            let layer = kit.pads.get(p.pad).and_then(|x| x.layers.get(p.layer));
            p.channel == of.channel && layer.is_some_and(|l| l.part == p.part)
        };
        let left = same.iter().find(|p| p.0.channel == of.channel && !still(&p.0));
        let alike = same.first().filter(|first| of.part.0 == of.part.1 || same.iter().all(|p| p.1.is(&first.1)));
        left.or(alike).map_or_else(|| self.whence.part(of.part, self.long), |p| p.1.clone())
    }

    /// The tempo of the loop in `channel`, or in the one it is a copy of, by the parts `of` it plays.
    fn tempo(&self, channel: u16, of: &[(f32, f32)]) -> Option<Tempo> {
        let by = |c: u16| self.tempos.iter().find(|t| t.channel == c).copied();
        by(channel).or_else(|| self.parts.iter().find(|p| of.contains(&p.0.part)).and_then(|p| by(p.0.channel)))
    }

    /// What is played of `d` once that is kept in `file`: nothing yet, until it is [`Played::put`] on the pads.
    pub fn next(file: PathBuf, d: &Doc) -> Played {
        Played { file, long: d.len(), whence: d.whence.clone(), parts: Vec::new(), tempos: Vec::new(), before: None }
    }

    /// Whether any pad plays it.
    pub fn anywhere(&self) -> bool {
        !self.tempos.is_empty()
    }

    /// Has the pads of `kit`, the channel's by its id, play `next`, where `d` is kept, in place of what they did; what
    /// they play of it is put down there. Whether any played this.
    pub fn put(&self, kit: &mut Kit, channel: u16, d: &Doc, next: &mut Played) -> bool {
        let n = d.len().max(1) as f64;
        let (mut how, mut parts, mut had) = (Vec::new(), Vec::new(), Vec::new());
        for (pad, p) in kit.pads.iter().enumerate() {
            for (layer, l) in p.layers.iter().enumerate() {
                if !matches!(&l.source, Source::File(f) if *f == self.file) {
                    continue;
                }
                let of = Part { channel, pad, layer, part: l.part };
                let made = self.made(kit, of);
                had.push(l.part);
                let (at, slower) = d.whence.find(&made, &self.whence);
                how.extend(slower);
                // One that plays all of the file still does, unless it was a part of it when it was opened.
                if l.part != (0.0, 1.0) || self.own(of).is_some() {
                    parts.push((Part { part: ((at.start / n) as f32, (at.end / n) as f32), ..of }, made));
                }
            }
        }
        let moved = |pad, layer, _| {
            let own = |p: &&Followed| (p.0.pad, p.0.layer) == (pad, layer);
            parts.iter().find(own).map(|p| p.0.part)
        };
        let bpm = |kit: &Kit, file: &PathBuf| kit.loops().iter().find(|l| l.file == *file).and_then(|l| l.bpm);
        let had = self.tempo(channel, &had).unwrap_or(Tempo { channel, bpm: None, slower: 1.0, by_hand: false });
        let by_hand = had.by_hand || (had.bpm.is_some() && had.bpm != bpm(kit, &self.file));
        // The tempo is for the loop as slow as most of it is, or else, or once it is the player's own, it changes by
        // what most of it was slowed since. A loop slower only in part keeps it.
        let all: Vec<_> = how.iter().map(|h| (h.0, h.1)).collect();
        let since: Vec<_> = how.iter().map(|h| (h.0, h.1 / h.2)).collect();
        let by = match slowness(&all).filter(|_| !by_hand) {
            Some(slower) => slower / had.slower,
            None => slowness(&since).unwrap_or(1.0),
        };
        let found = kit.play_instead(&self.file, &next.file, moved, by as f32);
        if found {
            let bpm = bpm(kit, &next.file);
            next.tempos.push(Tempo { channel, bpm, slower: had.slower * by, by_hand });
            next.parts.extend(parts);
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::super::doc::{Piece, whole};
    use super::*;
    use crate::create::pads::Pad;
    use djsugar_studio::Sample;
    use std::path::Path;

    const FOUR: [(f32, f32); 4] = [(0.0, 0.25), (0.25, 0.5), (0.5, 0.75), (0.75, 1.0)];

    fn sound(n: usize) -> Vec<Piece> {
        whole(Sample::mono(1000.0, vec![0.1; n]))
    }

    fn doc() -> Doc {
        Doc::new(Sample::mono(1000.0, vec![0.1; 1000]))
    }

    /// A kit of `parts` of a sound a thousand frames long, what it plays, and the document that is opened from it.
    fn played(parts: &[(f32, f32)]) -> (Kit, Played, Doc) {
        let of = |(pad, part): (usize, &(f32, f32))| Part { channel: 1, pad, layer: 0, part: *part };
        let d = doc();
        let played = Played::new("a.wav".into(), parts.iter().enumerate().map(of).collect(), &d);
        (Kit::slices(Path::new("a.wav"), parts, Some(120.0)), played, d)
    }

    /// The kit of `parts` of a sound a thousand frames long, changed on the pads by `meanwhile` and in the editor by
    /// `edit`, and then kept.
    fn kept(parts: &[(f32, f32)], meanwhile: impl Fn(&mut Kit), edit: impl Fn(&mut Doc)) -> Kit {
        let (mut k, played, mut d) = played(parts);
        meanwhile(&mut k);
        edit(&mut d);
        assert!(played.put(&mut k, 1, &d, &mut Played::next("b.wav".into(), &d)));
        k
    }

    fn near(k: &Kit, want: &[(f32, f32)]) {
        let got: Vec<_> = (0..k.pads.len()).filter_map(|i| k.slice(i)).collect();
        let close = |a: &(f32, f32), b: &(f32, f32)| (a.0 - b.0).abs() < 0.003 && (a.1 - b.1).abs() < 0.003;
        assert!(got.len() == want.len() && got.iter().zip(want).all(|(a, b)| close(a, b)), "{got:?}, not {want:?}");
    }

    fn turn(d: &mut Doc, parts: &[(usize, usize)]) {
        let moved: Vec<Moved> = parts.iter().map(|&(a, b)| Moved { was: a..b, now: a..b, back: true }).collect();
        d.rework(0..1000, sound(1000), &moved, 1.0);
    }

    fn slow(d: &mut Doc, r: Range<usize>) {
        let n = r.len() * 2;
        d.rework(r, sound(n), &[], 2.0);
    }

    #[test]
    fn sound_is_followed_through_cuts_pastes_trims_and_turns() {
        near(
            &kept(&FOUR, |_| {}, |d| d.replace(0..250, Vec::new())),
            &[(0.0, 0.0), (0.0, 1.0 / 3.0), (1.0 / 3.0, 2.0 / 3.0), (2.0 / 3.0, 1.0)],
        );
        let pasted = |d: &mut Doc| d.replace(750..750, sound(250));
        near(&kept(&FOUR, |_| {}, pasted), &[(0.0, 0.2), (0.2, 0.4), (0.4, 0.6), (0.8, 1.0)]);
        near(&kept(&FOUR, |_| {}, |d| d.crop(250..750)), &[(0.0, 0.0), (0.0, 0.5), (0.5, 1.0), (1.0, 1.0)]);
        let trimmed = |d: &mut Doc| {
            d.rework(0..1000, sound(800), &[Moved { was: 100..900, now: 0..800, back: false }], 1.0);
        };
        near(&kept(&FOUR, |_| {}, trimmed), &[(0.0, 0.1875), (0.1875, 0.5), (0.5, 0.8125), (0.8125, 1.0)]);
        near(&kept(&FOUR, |_| {}, |d| turn(d, &[(0, 1000)])), &[FOUR[3], FOUR[2], FOUR[1], FOUR[0]]);
        near(
            &kept(&FOUR, |_| {}, |d| turn(d, &[(0, 125), (125, 1000)])),
            &[(0.0, 1.0), (0.625, 0.875), (0.375, 0.625), (0.125, 0.375)],
        );
    }

    #[test]
    fn a_slice_cut_out_and_pasted_elsewhere_goes_there() {
        let moved = |d: &mut Doc| {
            let clip = d.whence.copied(&(0..250));
            d.replace(0..250, Vec::new());
            d.replace(750..750, sound(250));
            d.whence.pasted(750, 250, &clip, 250);
        };
        near(&kept(&FOUR, |_| {}, moved), &[FOUR[3], FOUR[0], FOUR[1], FOUR[2]]);
        // Copied, it is still where it was.
        let copied = |d: &mut Doc| {
            let clip = d.whence.copied(&(0..250));
            d.replace(1000..1000, sound(250));
            d.whence.pasted(1000, 250, &clip, 250);
        };
        near(&kept(&FOUR, |_| {}, copied), &[(0.0, 0.2), (0.2, 0.4), (0.4, 0.6), (0.6, 0.8)]);
    }

    #[test]
    fn slices_cut_joined_and_copied_meanwhile_go_with_their_sound() {
        let halves = |k: &mut Kit| {
            k.cut_at(0.875);
            k.cut_at(0.125);
        };
        let cut = [(0.0, 0.125), (0.125, 0.25), (0.25, 0.5), (0.5, 0.75), (0.75, 0.875), (0.875, 1.0)];
        let mirrored = |p: &[(f32, f32)]| p.iter().map(|p| (1.0 - p.1, 1.0 - p.0)).collect::<Vec<_>>();
        let back = |d: &mut Doc| turn(d, &[(0, 1000)]);
        near(&kept(&FOUR, halves, |_| {}), &cut);
        near(&kept(&FOUR, halves, back), &mirrored(&cut));
        near(&kept(&FOUR, halves, |d| (back(d), back(d)).0), &cut);
        near(
            &kept(&[(0.0, 1.0)], |k| assert!(k.cut_at(0.5).is_some()), |d| turn(d, &[(0, 500), (500, 1000)])),
            &[(0.0, 0.5), (0.5, 1.0)],
        );
        // Cut anew in two and in three of all four.
        let anew = |parts: &'static [(f32, f32)]| move |k: &mut Kit| assert!(k.recut(parts));
        near(&kept(&FOUR, anew(&[(0.0, 0.5), (0.5, 1.0)]), back), &[(0.5, 1.0), (0.0, 0.5)]);
        let thirds = &[(0.0, 0.333), (0.333, 0.667), (0.667, 1.0)];
        near(&kept(&FOUR, anew(thirds), back), &mirrored(thirds));
        near(
            &kept(&FOUR, |k| k.swap(0, 3), |d| d.replace(750..750, sound(250))),
            &[(0.8, 1.0), (0.2, 0.4), (0.4, 0.6), (0.0, 0.2)],
        );
        // A cut of the shorter of two that overlap.
        let over = |k: &mut Kit| assert!(k.cut_at(0.45).is_some());
        let after = |d: &mut Doc| d.replace(100..100, sound(200));
        near(&kept(&[(0.0, 0.3), (0.25, 0.5)], over, after), &[(0.0, 0.4167), (0.375, 0.5417), (0.5417, 0.5833)]);
    }

    #[test]
    fn a_loop_is_at_another_tempo_when_nearly_all_of_it_is_slower() {
        let middle = [(0.2, 0.45), (0.45, 0.7)];
        let bpm = |k: Kit| k.bpm.unwrap().round();
        assert_eq!(bpm(kept(&middle, |_| {}, |d| slow(d, 200..700))), 60.0, "the loop alone in a longer file");
        assert_eq!(bpm(kept(&middle, |_| {}, |d| slow(d, 200..450))), 120.0, "one slice of two");
        assert_eq!(bpm(kept(&middle, |_| {}, |d| d.crop(200..500))), 120.0, "cut short is not faster");
        assert_eq!(bpm(kept(&middle, |_| {}, |d| (slow(d, 450..700), slow(d, 200..450)).0)), 60.0, "in two goes");
        assert_eq!(bpm(kept(&FOUR, |_| {}, |d| slow(d, 0..970))), 60.0, "all but a hair of it");
        let two = |k: &mut Kit| assert!(k.recut(&[(0.0, 0.5), (0.5, 1.0)]));
        assert_eq!(bpm(kept(&FOUR, two, |d| slow(d, 0..1000))), 60.0, "cut anew meanwhile");
        // A pad with all of the sound is no slower for a part of it being so, and plays all of it.
        let all = |k: &mut Kit| {
            let source = k.pads[0].layers[0].source.clone();
            *k.pad_mut(4) = Pad::of("All", source);
        };
        let k = kept(&middle, all, |d| slow(d, 200..700));
        assert_eq!((k.bpm, k.pads[4].layers[0].part), (Some(120.0), (0.0, 1.0)));
        assert_eq!(bpm(kept(&middle, all, |d| slow(d, 0..1000))), 60.0);
    }

    /// The document as `p` was opened from it.
    fn doc_of(p: &Played) -> Doc {
        Doc { whence: p.whence.clone(), ..doc() }
    }

    /// The document `d` kept, and what of it `k` plays then.
    fn again(k: &mut Kit, was: &Played, d: &Doc, file: &str) -> Played {
        let mut next = Played::next(file.into(), d);
        assert!(was.put(k, 1, d, &mut next));
        next
    }

    #[test]
    fn what_was_put_in_and_what_was_turned_in_pieces_is_followed_from_one_keep_to_the_next() {
        // A bar put in at the end is a sound of its own: a slice over it, or half over it, keeps it.
        let (mut k, first, mut d) = played(&FOUR);
        d.replace(1000..1000, sound(1000));
        let second = again(&mut k, &first, &d, "b.wav");
        assert!(k.recut(&[(0.0, 0.25), (0.25, 0.75), (0.75, 1.0)]));
        d.replace(0..100, Vec::new());
        again(&mut k, &second, &d, "c.wav");
        near(&k, &[(0.0, 400.0 / 1900.0), (400.0 / 1900.0, 1400.0 / 1900.0), (1400.0 / 1900.0, 1.0)]);
        // Turned round in two halves and kept, a slice across the two stays across just what it had.
        let (mut k, first, mut d) = played(&FOUR);
        turn(&mut d, &[(0, 500), (500, 1000)]);
        let second = again(&mut k, &first, &d, "b.wav");
        assert!(k.recut(&[(0.0, 0.25), (0.25, 0.75), (0.75, 1.0)]));
        d.rework(0..1000, sound(1000), &[], 1.0);
        again(&mut k, &second, &d, "c.wav");
        near(&k, &[(0.0, 0.25), (0.25, 0.75), (0.75, 1.0)]);
        // Slowed again in one slice of two, a slow loop is no faster for it.
        let two = [(0.0, 0.5), (0.5, 1.0)];
        let (mut k, first, mut d) = played(&two);
        slow(&mut d, 0..1000);
        let second = again(&mut k, &first, &d, "b.wav");
        assert_eq!(k.bpm, Some(60.0));
        // Kept again with nothing slowed since, it stays; and it is what it was once that is undone and kept.
        let slowed = d.clone();
        d.rework(0..2000, sound(2000), &[], 1.0);
        let third = again(&mut k, &second, &d, "c.wav");
        assert_eq!(k.bpm, Some(60.0));
        let fourth = again(&mut k, &third, &doc_of(&first), "d.wav");
        assert_eq!(k.bpm, Some(120.0));
        let fifth = again(&mut k, &fourth, &slowed, "e.wav");
        slow(&mut d, 0..1000);
        again(&mut k, &fifth, &d, "f.wav");
        assert_eq!(k.bpm, Some(60.0));
    }

    #[test]
    fn a_loop_slowed_slice_by_slice_from_one_keep_to_the_next_ends_at_half_its_tempo() {
        let (mut k, first, at_first) = played(&[(0.0, 0.5), (0.5, 1.0)]);
        let mut d = at_first.clone();
        slow(&mut d, 0..500);
        let second = again(&mut k, &first, &d, "b.wav");
        assert_eq!(k.bpm, Some(120.0));
        slow(&mut d, 1000..1500);
        let third = again(&mut k, &second, &d, "c.wav");
        assert_eq!(k.bpm, Some(60.0));
        let fourth = again(&mut k, &third, &at_first, "d.wav");
        assert_eq!(k.bpm, Some(120.0));
        // One slice cut out and kept, then back while the other is slowed: half of it is not most of it.
        let mut d = at_first.clone();
        d.replace(0..500, Vec::new());
        let fifth = again(&mut k, &fourth, &d, "e.wav");
        let mut d = at_first.clone();
        slow(&mut d, 500..1000);
        again(&mut k, &fifth, &d, "f.wav");
        assert_eq!(k.bpm, Some(120.0));
    }

    #[test]
    fn a_loop_uneven_already_copied_in_or_at_a_tempo_set_by_hand_changes_by_what_is_done_since() {
        let two = [(0.0, 0.5), (0.5, 1.0)];
        let (mut k, first, mut d) = played(&two);
        slow(&mut d, 0..500);
        let second = again(&mut k, &first, &d, "b.wav");
        slow(&mut d, 0..1500);
        let mut other = k.clone();
        again(&mut k, &second, &d, "c.wav");
        assert_eq!(k.bpm, Some(60.0), "all of it twice as long again");
        // Put right by hand after the first, it is not touched by what makes the rest match it.
        let mut e = d.clone();
        e.whence = second.whence.clone();
        slow(&mut e, 1000..1500);
        other.bpm = Some(60.0);
        let third = again(&mut other, &second, &e, "c.wav");
        assert_eq!(other.bpm, Some(60.0));
        slow(&mut e, 0..2000);
        again(&mut other, &third, &e, "d.wav");
        assert_eq!(other.bpm, Some(30.0));
        // A copy of the slowed loop put in and played in place of it is as slow.
        let (mut k, first, mut d) = played(&two);
        slow(&mut d, 0..1000);
        let second = again(&mut k, &first, &d, "b.wav");
        d.replace(2000..2000, sound(2000));
        d.replace(0..2000, Vec::new());
        let third = again(&mut k, &second, &d, "c.wav");
        k.pads[0].layers[0].part = two[0];
        k.pads[1].layers[0].part = two[1];
        again(&mut k, &third, &d, "d.wav");
        assert_eq!(k.bpm, Some(60.0));
    }

    #[test]
    fn a_copied_channel_has_the_tempo_of_the_one_it_is_a_copy_of() {
        let (mut a, first, mut d) = played(&[(0.0, 0.5)]);
        let mut b = Kit::slices(Path::new("a.wav"), &[(0.5, 1.0)], Some(120.0));
        slow(&mut d, 0..500);
        let mut second = Played::next("b.wav".into(), &d);
        assert!(first.put(&mut a, 1, &d, &mut second) && first.put(&mut b, 2, &d, &mut second));
        assert_eq!((a.bpm, b.bpm), (Some(60.0), Some(120.0)));
        let (mut copy, mut third) = (b.clone(), Played::next("c.wav".into(), &d));
        assert!(second.put(&mut b, 2, &d, &mut third) && second.put(&mut copy, 3, &d, &mut third));
        assert_eq!((b.bpm, copy.bpm), (Some(120.0), Some(120.0)));
    }

    #[test]
    fn two_slices_that_have_the_same_left_are_not_taken_for_each_other() {
        let (mut k, first, at_first) = played(&[(0.0, 0.25), (0.125, 0.25)]);
        let mut d = at_first.clone();
        d.replace(0..125, Vec::new());
        let second = again(&mut k, &first, &d, "b.wav");
        assert_eq!(k.slice(0), k.slice(1));
        k.swap(1, 4);
        // On a pad of its own since, it is what is there, which is all of it.
        again(&mut k, &second, &at_first, "c.wav");
        near(&k, &[(0.0, 0.25), (0.125, 0.25)]);
    }

    #[test]
    fn a_share_that_falls_between_frames_takes_nothing_of_the_slice_beside_it() {
        let n = 441_000;
        let at = [0, 100_003, 200_009, 300_007, n];
        let parts: Vec<_> = at.windows(2).map(|w| (w[0] as f32 / n as f32, w[1] as f32 / n as f32)).collect();
        let mut d = Doc::new(Sample::mono(44_100.0, vec![0.1; n]));
        let of = |(pad, part): (usize, &(f32, f32))| Part { channel: 1, pad, layer: 0, part: *part };
        let first = Played::new("a.wav".into(), parts.iter().enumerate().map(of).collect(), &d);
        let mut k = Kit::slices(Path::new("a.wav"), &parts, None);
        let each: Vec<Moved> = at.windows(2).map(|w| Moved { was: w[0]..w[1], now: w[0]..w[1], back: true }).collect();
        d.rework(0..n, sound(n), &each, 1.0);
        again(&mut k, &first, &d, "b.wav");
        near(&k, &parts);
    }

    #[test]
    fn a_pad_with_all_of_the_sound_is_never_taken_for_the_slice_that_was_all_that_was_left() {
        let (mut k, first, at_first) = played(&FOUR);
        *k.pad_mut(5) = Pad::of("All", Source::File("a.wav".into()));
        let mut d = at_first.clone();
        d.crop(250..500);
        let second = again(&mut k, &first, &d, "b.wav");
        assert_eq!((k.slice(1), k.slice(5)), (Some((0.0, 1.0)), Some((0.0, 1.0))));
        again(&mut k, &second, &at_first, "c.wav");
        near(&k, &[FOUR[0], FOUR[1], FOUR[2], FOUR[3], (0.0, 1.0)]);
    }

    #[test]
    fn what_was_cut_out_and_kept_comes_back_to_its_own_pads() {
        let (mut k, first, at_first) = played(&FOUR);
        let mut d = at_first.clone();
        d.replace(0..500, Vec::new());
        let second = again(&mut k, &first, &d, "b.wav");
        near(&k, &[(0.0, 0.0), (0.0, 0.0), (0.0, 0.5), (0.5, 1.0)]);
        assert_eq!(k.cut_at(0.75), Some(4), "and one cut between the two");
        again(&mut k, &second, &at_first, "c.wav");
        near(&k, &[FOUR[0], FOUR[1], FOUR[2], (0.75, 0.875), (0.875, 1.0)]);
        // One half cut out and on another pad since has all of itself back too.
        let (mut k, first, at_first) = played(&FOUR);
        let mut d = at_first.clone();
        d.replace(0..125, Vec::new());
        let second = again(&mut k, &first, &d, "b.wav");
        k.swap(0, 3);
        again(&mut k, &second, &at_first, "c.wav");
        near(&k, &[FOUR[3], FOUR[1], FOUR[2], FOUR[0]]);
        // Two cut out whole, one of them on another pad since: each has its own back.
        let (mut k, first, at_first) = played(&FOUR);
        let mut d = at_first.clone();
        d.replace(0..500, Vec::new());
        let second = again(&mut k, &first, &d, "b.wav");
        k.swap(1, 5);
        again(&mut k, &second, &at_first, "c.wav");
        near(&k, &[FOUR[0], FOUR[2], FOUR[3], FOUR[1]]);
    }

    #[test]
    fn a_pad_given_pasted_sound_plays_it_on_after_the_next_keep() {
        let (mut k, played, mut d) = played(&FOUR);
        d.replace(1000..1000, sound(500));
        let next = again(&mut k, &played, &d, "b.wav");
        k.pads[3].layers[0].part = (0.5, 1.0);
        let same = d.clone();
        let last = again(&mut k, &next, &same, "c.wav");
        assert_eq!(k.slice(3), Some((0.5, 1.0)), "what was pasted too");
        d.replace(0..250, Vec::new());
        let last = again(&mut k, &last, &d, "e.wav");
        let (a, b) = k.slice(3).unwrap();
        assert!((a - 0.4).abs() < 1e-3 && b == 1.0, "{a} {b}");
        // Opened and pasted sound slowed by as much is one tempo, though one was slowed before.
        let was = k.bpm.unwrap();
        d.rework(0..500, sound(750), &[], 1.5);
        let kept = again(&mut k, &last, &d, "f.wav");
        let n = d.len();
        d.rework(0..n, sound(n * 2), &[], 2.0);
        k.pads[0].layers[0].part = (0.0, 1.0);
        again(&mut k, &kept, &d, "g.wav");
        assert!((k.bpm.unwrap() - was / 2.0).abs() < 0.01, "{:?} from {was}", k.bpm);
    }
}
