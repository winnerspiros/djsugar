//! Where the sound a document was opened with has gone in it: every stretch of it is followed through every edit, so
//! that what plays parts of the file, pads and their slices, plays the same sound once the document is kept.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::super::pads::Part;
use super::doc::Doc;
use crate::create::pads::{Kit, Source};

/// A stretch of the sound as it was opened, where it is in the document now, whether it runs backwards there, and how
/// many times as long it lasts for being stretched or sped up. Places are frames.
#[derive(Clone, Debug, PartialEq)]
struct Run {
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

/// A part a pad plays, and what it is of the sound as it was opened.
pub type Followed = (Part, Vec<Range<f64>>);

/// Where all of the sound as it was opened is now, in the order it was then.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Whence(Vec<Run>);

/// Places nearer than this are one.
const NEAR: f64 = 0.01;
/// Where sound put in since is said to have been: past any place of the sound opened, and no two the same.
const NEW: u64 = 10_000_000_000;
static NEXT: AtomicU64 = AtomicU64::new(NEW);
/// The share of a loop that has to be as much slower for it to be at another tempo.
const MOST: f64 = 0.9;

fn long(r: &Range<f64>) -> f64 {
    r.end - r.start
}

/// What two ranges have in common.
fn shared(a: &Range<f64>, b: &Range<f64>) -> Option<Range<f64>> {
    Some(a.start.max(b.start)..a.end.min(b.end)).filter(|r| long(r) >= NEAR)
}

impl Run {
    /// The part of the run that `now` is of what it has now.
    fn part(&self, now: Range<f64>) -> Run {
        let share = |x: f64| (x - self.now.start) / long(&self.now).max(1e-9);
        let (mut a, mut b) = (share(now.start), share(now.end));
        if self.back {
            (a, b) = (1.0 - b, 1.0 - a);
        }
        let was = |u: f64| self.was.start + u * long(&self.was);
        Run { was: was(a)..was(b), now, ..*self }
    }

    /// The same with what is and what was the other way about.
    fn turned(&self) -> Run {
        Run { was: self.now.clone(), now: self.was.clone(), ..*self }
    }
}

impl Whence {
    /// A sound `n` frames long, all of it where it is.
    pub fn new(n: usize) -> Whence {
        let all = 0.0..n as f64;
        Whence(vec![Run { was: all.clone(), now: all, back: false, slower: 1.0 }])
    }

    /// Parts every run that `at` is inside of there.
    fn split(&mut self, at: f64) {
        let mut out = Vec::with_capacity(self.0.len() + 1);
        for r in self.0.drain(..) {
            if at > r.now.start + NEAR && at < r.now.end - NEAR {
                let (a, b) = (r.part(r.now.start..at), r.part(at..r.now.end));
                out.extend(if r.back { [b, a] } else { [a, b] });
            } else {
                out.push(r);
            }
        }
        self.0 = out;
    }

    /// Follows the span `r` replaced with `n` frames of its own sound reworked, all of it so many times `slower`: what
    /// was in each of `moved` is where that says, and with none of them all is in proportion. With no frames it is
    /// taken out.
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
            if run.now.start >= to - NEAR && (to > from || run.now.start >= from - NEAR) {
                let by = n as f64 - (to - from);
                run.now = run.now.start + by..run.now.end + by;
            } else if run.now.end > from + NEAR || (run.now.start >= from - NEAR && to > from) {
                let mid = (run.now.start + run.now.end) * 0.5 - from;
                let holds = |m: &&Moved| (m.was.start as f64..=m.was.end as f64).contains(&mid);
                let far = |m: &Moved| (m.was.start as f64 - mid).max(mid - m.was.end as f64).max(0.0);
                let near = || moved.iter().min_by(|a, b| far(a).total_cmp(&far(b)));
                let Some(m) = moved.iter().find(holds).or_else(near) else { continue };
                let (was, now) = (m.was.start as f64..m.was.end as f64, m.now.start as f64..m.now.end as f64);
                let put = |x: f64| {
                    let share = ((x - from - was.start) / long(&was).max(1e-9)).clamp(0.0, 1.0);
                    from + now.start + long(&now) * if m.back { 1.0 - share } else { share }
                };
                let (a, b) = (put(run.now.start), put(run.now.end));
                run.now = a.min(b)..a.max(b);
                run.back ^= m.back;
                run.slower *= slower;
            }
        }
        if r.is_empty() && n > 0 {
            // Sound of another kind is followed too, from where it was put in.
            let was = NEXT.fetch_add(n as u64 + 1, Ordering::Relaxed) as f64;
            self.0.push(Run { was: was..was + n as f64, now: from..from + n as f64, back: false, slower: 1.0 });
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

    /// Where the frames `of` of the sound as it was are now, from the first of them to the last. Where none is
    /// left, the place they were at.
    fn now(&self, of: &[Range<f64>]) -> Range<f64> {
        let mut out: Option<Range<f64>> = None;
        let mut gone = None;
        let both = self.0.iter().flat_map(|r| of.iter().filter_map(move |o| Some((r, shared(o, &r.was)?))));
        for (r, was) in both {
            let now = r.turned().part(was).was;
            if long(&now) < NEAR {
                gone.get_or_insert(now);
                continue;
            }
            out = Some(out.map_or(now.clone(), |o| o.start.min(now.start)..o.end.max(now.end)));
        }
        let at = || self.0.iter().rfind(|r| r.was.start < NEW as f64).map_or(0.0, |r| r.now.end);
        out.or(gone.map(|g| g.start..g.start)).unwrap_or_else(|| at()..at())
    }

    /// The pieces that are at `of` of the sound as it was: how long each is, and how much slower than it was `then`.
    fn paces(&self, then: &Whence, of: &[Range<f64>]) -> Vec<(f64, f64)> {
        let old = then.0.iter().filter(|t| long(&t.now) >= NEAR);
        let was = old.flat_map(|t| of.iter().filter_map(move |o| Some((t, shared(o, &t.was)?))));
        was.flat_map(|(t, was)| {
            self.0.iter().filter_map(move |r| Some((long(&shared(&was, &r.was)?), r.slower / t.slower)))
        })
        .collect()
    }

    /// How many times slower most of the frames `r` of the document as it was `then` are now.
    pub fn slower(&self, then: &Whence, r: &Range<f64>) -> f64 {
        slowness(&self.paces(then, &then.before(r)))
    }

    /// Where the frames `r` of the document as it was `then` are now, from the first to the last, and whether nothing
    /// that was beside them then lies among them now; none when nothing is left of them.
    pub fn since(&self, then: &Whence, r: &Range<f64>) -> Option<(Range<f64>, bool)> {
        // How long what was at `was` lasts now in run `m`, and where.
        let lies = |m: &Run, was: &Range<f64>| {
            let was = shared(&m.was, was)?;
            Some(m.turned().part(was).was).filter(|now| long(now) >= NEAR)
        };
        let (mut out, mut own): (Option<Range<f64>>, _) = (None, 0.0);
        for was in then.0.iter().filter_map(|t| Some(t.part(shared(&t.now, r)?).was)) {
            for now in self.0.iter().filter_map(|m| lies(m, &was)) {
                own += long(&now);
                out = Some(out.map_or(now.clone(), |o| o.start.min(now.start)..o.end.max(now.end)));
            }
        }
        let out = out?;
        let among = self.0.iter().filter_map(|m| Some((m, m.part(shared(&m.now, &out)?).was)));
        let known = then.0.iter().filter(|t| long(&t.now) >= NEAR);
        let all: f64 = among
            .flat_map(|(m, was)| known.clone().filter_map(move |t| lies(m, &shared(&t.was, &was)?)))
            .map(|now| long(&now))
            .sum();
        Some((out, all - own < 1.0))
    }

    /// Where the frames `now` of the document came from, piece by piece: places of the sound as it was opened, and of
    /// what was put in since.
    fn before(&self, now: &Range<f64>) -> Vec<Range<f64>> {
        let part = |r: &Run| Some(shared(&r.now, now)?).map(|now| r.part(now).was);
        self.0.iter().filter_map(part).collect()
    }
}

/// What most of `how` (each a length and how much slower that is) is slower by; 1 where no one is most of it.
fn slowness(how: &[(f64, f64)]) -> f64 {
    let all: f64 = how.iter().map(|h| h.0).sum();
    let alike = |by: f64| how.iter().filter(|h| (h.1 / by - 1.0).abs() < 0.01).map(|h| h.0).sum::<f64>();
    how.iter().map(|h| h.1).find(|by| alike(*by) >= all * MOST).unwrap_or(1.0)
}

/// What pads play of the file a document was opened from or last kept in.
#[derive(Clone, Debug, PartialEq)]
pub struct Played {
    file: PathBuf,
    /// The document as it was then: its length, and where it had come from.
    long: usize,
    whence: Whence,
    /// The parts played then, and what each is of the sound as it was opened, which one cut out would not say itself.
    parts: Vec<Followed>,
}

impl Played {
    pub fn new(file: PathBuf, parts: Vec<Part>, d: &Doc) -> Played {
        let n = d.len() as f64;
        let of = |p: Part| (p, vec![f64::from(p.part.0) * n..f64::from(p.part.1) * n]);
        Played { file, long: d.len(), whence: d.whence.clone(), parts: parts.into_iter().map(of).collect() }
    }

    /// What `part` of the file is of the sound as it was opened.
    fn first(&self, of: Part) -> Vec<Range<f64>> {
        let same = |p: &Part| p.part == of.part;
        let own = |p: &Part| same(p) && (p.channel, p.pad, p.layer) == (of.channel, of.pad, of.layer);
        let known = self.parts.iter().find(|p| own(&p.0)).or_else(|| self.parts.iter().find(|p| same(&p.0)));
        let n = self.long as f64;
        known.map_or_else(|| self.whence.before(&(f64::from(of.part.0) * n..f64::from(of.part.1) * n)), |p| p.1.clone())
    }

    /// Has the pads of `kit`, the channel's by its id, play `file`, where `d` is kept, in place of what they did;
    /// `kept` is given each part with what it is of the sound as it was opened. Whether any played it.
    pub fn put(&self, kit: &mut Kit, channel: u16, d: &Doc, file: &Path, kept: &mut Vec<Followed>) -> bool {
        // One that plays all of the file still does.
        let whole = |p: (f32, f32)| p == (0.0, 1.0) && !self.parts.iter().any(|k| k.0.part == p);
        let n = d.len().max(1) as f64;
        let (mut paces, mut parts) = (Vec::new(), Vec::new());
        for (pad, p) in kit.pads.iter().enumerate() {
            for (layer, l) in p.layers.iter().enumerate() {
                if !matches!(&l.source, Source::File(f) if *f == self.file) {
                    continue;
                }
                let of = Part { channel, pad, layer, part: l.part };
                let first = self.first(of);
                let at = d.whence.now(&first);
                paces.extend(d.whence.paces(&self.whence, &first));
                if !whole(l.part) {
                    let part = ((at.start / n) as f32, (at.end / n) as f32);
                    parts.push((Part { part, ..of }, first));
                }
            }
        }
        let slower = slowness(&paces);
        let moved = |pad, layer, _| {
            let own = |p: &&Followed| (p.0.pad, p.0.layer) == (pad, layer);
            parts.iter().find(own).map(|p| p.0.part)
        };
        let found = kit.play_instead(&self.file, file, moved, slower as f32);
        kept.extend(parts);
        found
    }

    /// The same once `d` is kept in `file`, `parts` as [`Played::put`] gave them.
    pub fn kept(file: PathBuf, d: &Doc, parts: Vec<Followed>) -> Played {
        Played { file, long: d.len(), whence: d.whence.clone(), parts }
    }
}

#[cfg(test)]
mod tests {
    use super::super::doc::{Piece, whole};
    use super::*;
    use crate::create::pads::Pad;
    use djsugar_studio::Sample;

    const FOUR: [(f32, f32); 4] = [(0.0, 0.25), (0.25, 0.5), (0.5, 0.75), (0.75, 1.0)];

    fn sound(n: usize) -> Vec<Piece> {
        whole(Sample::mono(1000.0, vec![0.1; n]))
    }

    fn doc() -> Doc {
        Doc::new(Sample::mono(1000.0, vec![0.1; 1000]))
    }

    fn played(parts: &[(f32, f32)]) -> (Kit, Played) {
        let of = |(pad, part): (usize, &(f32, f32))| Part { channel: 1, pad, layer: 0, part: *part };
        let parts_of = parts.iter().enumerate().map(of).collect();
        (Kit::slices(Path::new("a.wav"), parts, Some(120.0)), Played::new("a.wav".into(), parts_of, &doc()))
    }

    /// The kit of `parts` of a sound a thousand frames long, changed on the pads by `meanwhile` and in the editor by
    /// `edit`, and then kept.
    fn kept(parts: &[(f32, f32)], meanwhile: impl Fn(&mut Kit), edit: impl Fn(&mut Doc)) -> Kit {
        let ((mut k, played), mut d) = (played(parts), doc());
        meanwhile(&mut k);
        edit(&mut d);
        assert!(played.put(&mut k, 1, &d, Path::new("b.wav"), &mut Vec::new()));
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

    #[test]
    fn what_was_cut_out_and_kept_comes_back_to_its_own_pads() {
        let ((mut k, first), at_first) = (played(&FOUR), doc());
        let mut d = at_first.clone();
        d.replace(0..500, Vec::new());
        let mut parts = Vec::new();
        first.put(&mut k, 1, &d, Path::new("b.wav"), &mut parts);
        near(&k, &[(0.0, 0.0), (0.0, 0.0), (0.0, 0.5), (0.5, 1.0)]);
        let second = Played::kept("b.wav".into(), &d, parts);
        assert_eq!(k.cut_at(0.75), Some(4), "and one cut between the two");
        assert!(second.put(&mut k, 1, &at_first, Path::new("c.wav"), &mut Vec::new()));
        near(&k, &[FOUR[0], FOUR[1], FOUR[2], (0.75, 0.875), (0.875, 1.0)]);
    }

    #[test]
    fn a_pad_given_pasted_sound_plays_it_on_after_the_next_keep() {
        let ((mut k, played), mut d) = (played(&FOUR), doc());
        d.replace(1000..1000, sound(500));
        let mut parts = Vec::new();
        assert!(played.put(&mut k, 1, &d, Path::new("b.wav"), &mut parts));
        let next = Played::kept("b.wav".into(), &d, parts);
        k.pads[3].layers[0].part = (0.5, 1.0);
        let mut parts = Vec::new();
        let same = d.clone();
        assert!(next.put(&mut k, 1, &same, Path::new("c.wav"), &mut parts));
        assert_eq!(k.slice(3), Some((0.5, 1.0)), "what was pasted too");
        let last = Played::kept("c.wav".into(), &same, parts);
        d.replace(0..250, Vec::new());
        assert!(last.put(&mut k, 1, &d, Path::new("e.wav"), &mut Vec::new()));
        let (a, b) = k.slice(3).unwrap();
        assert!((a - 0.4).abs() < 1e-3 && b == 1.0, "{a} {b}");
        // Opened and pasted sound slowed by as much is one tempo, though one was slowed before.
        let was = k.bpm.unwrap();
        d.rework(0..500, sound(750), &[], 1.5);
        let kept = Played::kept("e.wav".into(), &d, Vec::new());
        let n = d.len();
        d.rework(0..n, sound(n * 2), &[], 2.0);
        k.pads[0].layers[0].part = (0.0, 1.0);
        assert!(kept.put(&mut k, 1, &d, Path::new("f.wav"), &mut Vec::new()));
        assert!((k.bpm.unwrap() - was / 2.0).abs() < 0.01, "{:?} from {was}", k.bpm);
    }
}
