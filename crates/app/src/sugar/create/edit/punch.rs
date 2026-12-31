//! Recording over the open sound: it plays up to the place and on after it, and the take goes in there to the frame,
//! in place of what was or on top of it. Going round, every time through is a take, each a step of the history.

use std::ops::Range;
use std::path::PathBuf;

use djsugar_studio::Sample;
use sugar_ui::Painter;

use super::doc::{Doc, Piece, length, silence, whole};
use super::{Ed, Session, ops};
use crate::state::State;
use crate::sugar::create::{Create, kit, say};
use crate::sugar::fade;

/// Where a take recorded in the editor goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Way {
    /// In at the cursor, what follows moved on, or in place of the selection whatever its length; nothing plays.
    #[default]
    Insert,
    /// In place of what was there, which is silent meanwhile.
    Replace,
    /// On top of what is there, which is heard.
    Layer,
}

impl Way {
    pub const ALL: [(Way, &'static str); 3] =
        [(Way::Insert, "Insert"), (Way::Replace, "Replace"), (Way::Layer, "Layer")];

    pub fn label(self) -> &'static str {
        Self::ALL[self as usize].1
    }

    pub fn next(self) -> Way {
        Self::ALL[(self as usize + 1) % Self::ALL.len()].0
    }
}

/// Seconds over which a take and what was there give way to one another.
const CROSS: f64 = 0.005;
/// The least of a take worth keeping, in seconds.
const LEAST: f64 = 0.1;
/// How much of a take may be missing at its end for it to count as whole, in seconds.
const SHORT: f64 = 0.03;

/// When things happened, to find a take in what came in: the main mix's frame the sound began to play at and its
/// rate, the input's rate, and the seconds the input lies behind the mix.
#[derive(Clone, Copy, Debug)]
pub struct Times {
    pub began: u64,
    pub out: f64,
    pub rate: f64,
    pub behind: f64,
}

/// A take being recorded over the open sound. What plays meanwhile is counted in frames of its own, from the start
/// of the lead.
#[derive(Debug)]
pub struct Over {
    /// The sound as it was: every take goes into this one.
    doc: Doc,
    way: Way,
    from: usize,
    /// The frame after the last kept; none records on until stopped.
    to: Option<usize>,
    /// Frames played before the place.
    lead: usize,
    looped: bool,
    /// Frames of the beats counted where the lead reaches back past the sound's start, and beats to a bar.
    beat: (usize, usize),
}

/// The first or last [`CROSS`] of `pieces` brought up from nothing, or down to it.
fn eased(rate: f32, pieces: &[Piece], up: bool) -> Vec<Piece> {
    let mut d = Doc { rate, pieces: pieces.to_vec(), ..Doc::default() };
    let n = ((f64::from(rate) * CROSS) as usize).min(d.len());
    let r = if up { 0..n } else { d.len() - n..d.len() };
    let mut x = d.read(r.clone());
    for i in 0..n {
        let g = (i as f32 + 0.5) / n as f32;
        let g = if up { g } else { 1.0 - g };
        (x.left[i], x.right[i]) = (x.left[i] * g, x.right[i] * g);
    }
    d.replace(r, whole(x));
    d.pieces
}

impl Over {
    /// Of what comes in over `sel` of `doc`, or on from `cursor`; `lead` seconds are played first, `beat` is a beat's
    /// seconds and the beats to a bar. None where there is nothing to record over.
    pub fn new(
        (doc, sel, cursor): (&Doc, Option<Range<usize>>, usize),
        way: Way,
        lead: f64,
        beat: (f64, usize),
        looped: bool,
    ) -> Option<Over> {
        if doc.is_empty() || way == Way::Insert {
            return None;
        }
        let rate = f64::from(doc.rate);
        let (from, to) = match sel {
            Some(r) => (r.start, Some(r.end)),
            // Round the whole sound, when there is no part of it to go round.
            None if looped => (0, Some(doc.len())),
            None => (cursor.min(doc.len()), None),
        };
        if to == Some(from) {
            return None;
        }
        let beat = ((beat.0 * rate).round().max(1.0) as usize, beat.1.max(1));
        Some(Over { doc: doc.clone(), way, from, to, lead: (lead * rate).round() as usize, looped, beat })
    }

    pub fn rate(&self) -> f32 {
        self.doc.rate
    }

    pub fn looped(&self) -> bool {
        self.looped
    }

    /// The frames kept, as what plays is counted.
    pub fn kept(&self) -> Range<usize> {
        self.lead..self.to.map_or(usize::MAX, |to| self.lead + to - self.from)
    }

    /// What plays meanwhile, and the part of it gone round: the lead, what is heard at the place, and after it.
    pub fn guide(&self) -> (Vec<Piece>, Range<usize>) {
        let (d, early) = (&self.doc, self.lead.saturating_sub(self.from));
        let mut out = whole(self.count(early));
        let before = d.slice(self.from + early - self.lead..self.from);
        let to = self.to.unwrap_or(d.len());
        // Half a bar more, so the way out is heard too.
        let after = if self.looped { Vec::new() } else { d.slice(to..to + self.beat.0 * self.beat.1 / 2) };
        if self.way == Way::Layer {
            out.extend(before);
            out.extend(d.slice(self.from..to));
            out.extend(after);
        } else {
            out.extend(eased(d.rate, &before, false));
            out.extend(whole(silence(d.rate, to - self.from)));
            out.extend(eased(d.rate, &after, true));
        }
        let n = length(&out);
        (out, 0..n)
    }

    /// `n` frames that end where the sound starts, with a click on each beat before the place.
    fn count(&self, n: usize) -> Sample {
        let mut s = silence(self.doc.rate, n);
        let (every, bar) = self.beat;
        for k in 1..=self.lead / every {
            let at = self.lead - k * every;
            let hz = if k % bar == 0 { 1_760.0 } else { 1_320.0 };
            for i in 0..((s.rate * 0.04) as usize).min(n.saturating_sub(at)) {
                let t = i as f32 / s.rate;
                let v = (t * hz * std::f32::consts::TAU).sin() * (-t * 90.0).exp() * 0.35;
                (s.left[at + i], s.right[at + i]) = (v, v);
            }
        }
        s
    }

    /// The frame of the sound at `at` of what plays; none while the lead is still before its start.
    pub fn place(&self, at: usize) -> Option<usize> {
        (self.from + at).checked_sub(self.lead)
    }

    /// Whether, `played` frames in, the take is over and the way out was heard a little.
    pub fn over(&self, played: f64) -> bool {
        !self.looped && self.to.is_some() && played > (self.kept().end + self.beat.0) as f64
    }

    /// The takes in `x`, whose first frame the input counted as `first`: one, or each whole time round.
    pub fn takes(&self, (x, first): (&[[f32; 2]], u64), t: Times) -> Vec<Sample> {
        let rate = f64::from(self.doc.rate);
        let len = self.to.map(|to| to - self.from);
        let mut out = Vec::new();
        for k in 0.. {
            let round = k * (self.lead + len.unwrap_or(0));
            // The input's frame, from its first kept, that came as the place was heard.
            let heard = t.began as f64 / t.out + (self.lead + round) as f64 / rate;
            let at = (heard + t.behind) * t.rate - first as f64;
            let here = x.len() as f64 - at;
            let want = len.map_or(here, |n| n as f64 / rate * t.rate);
            let whole = here >= want - SHORT * t.rate;
            if here < LEAST * t.rate || !whole && !out.is_empty() {
                break;
            }
            let (a, n) = (at.round() as i64, want.min(here).round() as usize);
            let side = |c: usize| -> Vec<f32> {
                let get = |i: usize| usize::try_from(a + i as i64).ok().and_then(|i| x.get(i)).map_or(0.0, |f| f[c]);
                (0..n).map(get).collect()
            };
            let mut s = Sample { rate: self.doc.rate, left: side(0), right: side(1) };
            if t.rate != rate {
                s = ops::respeed(&s, t.rate / rate);
            }
            if let Some(len) = len.filter(|_| whole) {
                s.left.resize(len, 0.0);
                s.right.resize(len, 0.0);
            }
            out.push(s);
            if !self.looped || !whole {
                break;
            }
        }
        out
    }

    /// The sound with `take` in it, and where it lies.
    pub fn put(&self, take: &Sample) -> (Doc, Range<usize>) {
        let (n, rate) = (take.len(), self.doc.rate);
        let mut d = self.doc.clone();
        let r = self.from..(self.from + n).min(d.len());
        let old = d.read(r.clone());
        let ramp = ((f64::from(rate) * CROSS) as usize).clamp(1, (n / 2).max(1)) as f32;
        let mix = |old: &[f32], new: &[f32]| -> Vec<f32> {
            let each = new.iter().enumerate().map(|(i, x)| {
                let g = ((i.min(n - 1 - i) as f32 + 0.5) / ramp).min(1.0);
                let keep = if self.way == Way::Layer { 1.0 } else { 1.0 - g };
                old.get(i).copied().unwrap_or(0.0) * keep + x * g
            });
            each.collect()
        };
        let made = Sample { rate, left: mix(&old.left, &take.left), right: mix(&old.right, &take.right) };
        let pieces = Doc::new(made);
        // Past the end the sound grows, and no mark moves for it.
        let more = pieces.slice(r.len()..n);
        d.replace(r.clone(), pieces.slice(0..r.len()));
        d.pieces.extend(more);
        (d, self.from..self.from + n)
    }
}

impl Session {
    /// The takes made over the sound, each a step from it as it was, the last in place.
    pub(super) fn put_takes(&mut self, over: &Over, takes: &[Sample]) {
        for (k, take) in takes.iter().enumerate() {
            let (d, r) = over.put(take);
            self.push(if takes.len() > 1 { format!("Take {}", k + 1) } else { "Take".into() }, d);
            (self.sel, self.band) = (Some(r), None);
        }
        // Several wait in the list to be heard and picked from.
        self.list = takes.len() > 1;
    }

    /// The place being recorded over, with what came in so far: `at` is the frame of what plays now, and
    /// `columns(from, per, n)` the levels of `n` columns, `from` seconds before now and `per` seconds each.
    pub(in super::super) fn growing(
        &self,
        p: &mut Painter,
        over: &Over,
        at: usize,
        mut columns: impl FnMut(f64, f64, usize) -> Vec<f32>,
    ) {
        let wave = self.wave;
        let inside = |x: f32| x.clamp(wave.x, wave.x + wave.w);
        let end = over.to.unwrap_or(over.doc.len());
        let (a, b) = (inside(self.x_of(over.from)), inside(self.x_of(end.max(over.from))));
        p.rect(a, wave.y, (b - a).max(1.0), wave.h, 0.0, fade(kit::REC, 0x18));
        let edge = self.x_of(over.from);
        if edge >= wave.x && edge <= wave.x + wave.w {
            p.rect(edge - 1.0, wave.y, 2.0, wave.h, 0.0, kit::REC);
        }
        let Some(now) = over.place(at).filter(|n| *n > over.from) else { return };
        let here = inside(self.x_of(now.min(end)));
        let n = ((here - a) / 2.0) as usize;
        if n == 0 {
            return;
        }
        let secs = |x: f32| (now as f64 - (self.from + f64::from(x - wave.x) * self.per)) / f64::from(over.rate());
        let from = secs(a);
        let per = (from - secs(here)) / n as f64;
        let mid = wave.y + wave.h * 0.5;
        for (i, v) in columns(from, per, n).iter().enumerate() {
            let h = (v.min(1.0) * wave.h * 0.45).max(0.5);
            p.rect(a + i as f32 * 2.0, mid - h, 1.5, h * 2.0, 0.0, kit::REC);
        }
    }
}

impl Create {
    /// What a take would be recorded over in the open editor, after `bars` of the song's own length; none when it is
    /// put in as it comes.
    pub(in super::super) fn ed_over(&self, way: Way, bars: u32, looped: bool) -> Option<Over> {
        let e = self.editor.open.as_deref()?;
        let p = &self.project;
        let bar = f64::from(p.bar_steps()) * p.seconds_per_step();
        let beats = usize::from(p.sig.0.max(1));
        Over::new((e.doc(), e.sel.clone(), e.cursor), way, bar * f64::from(bars), (bar / beats as f64, beats), looped)
    }

    #[cfg(test)]
    pub(in super::super) fn edit_pick(&mut self, r: Range<usize>) {
        self.editor.open.as_deref_mut().unwrap().sel = Some(r);
    }

    #[cfg(test)]
    pub(in super::super) fn edit_sound(&self) -> Sample {
        let d = self.editor.open.as_deref().unwrap().doc();
        d.read(0..d.len())
    }

    #[cfg(test)]
    pub(in super::super) fn edit_steps(&self) -> Vec<String> {
        self.editor.open.as_deref().unwrap().hist.labels().map(str::to_owned).collect()
    }

    /// Whether the editor's sound is still being worked on, and no take can go into it.
    pub(in super::super) fn ed_working(&self) -> bool {
        self.editor.opening.is_some() || self.editor.open.as_deref().is_some_and(|e| e.job.is_some())
    }

    pub(in super::super) fn ed_put(&mut self, s: &mut State, over: &Over, takes: &[Sample], safe: Option<PathBuf>) {
        let Some(e) = self.editor.open.as_deref_mut() else { return };
        e.safe.extend(safe);
        e.put_takes(over, takes);
        say(
            s,
            match takes.len() {
                1 => "The take is in, and picked".into(),
                n => format!("{n} takes: pick one in the list"),
            },
        );
    }

    /// A press in the editor while a take is recorded over its sound: only looking goes on, and Play or Done end the
    /// take. True when that is all there is to it.
    pub(super) fn ed_held(&mut self, s: &mut State, t: Ed) -> bool {
        if !self.rec.over() || matches!(t, Ed::Spectrum | Ed::Zoom | Ed::Overview | Ed::Rec) {
            return false;
        }
        if matches!(t, Ed::Play | Ed::Done) {
            self.rec_end(s);
        } else {
            say(s, "Recording: stop first".into());
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn over(way: Way, sel: Option<Range<usize>>, lead: f64, looped: bool) -> Over {
        let mut doc = Doc::new(Sample::mono(RATE, vec![0.25; 96_000]));
        doc.marks = vec![30_000, 60_000];
        Over::new((&doc, sel, 48_000), way, lead, (0.5, 4), looped).unwrap()
    }

    #[test]
    fn what_plays_is_silent_at_the_place_when_it_is_replaced_and_whole_when_layered() {
        let o = over(Way::Replace, Some(24_000..48_000), 0.25, false);
        let (g, all) = o.guide();
        let s = super::super::doc::join(RATE, &g);
        assert_eq!((all, o.kept()), (0..12_000 + 24_000 + 48_000, 12_000..36_000));
        assert!(s.left[..11_700].iter().all(|x| *x == 0.25) && s.left[12_000..36_000].iter().all(|x| *x == 0.0));
        assert_eq!(s.left[37_000], 0.25, "after it, on it goes");
        assert!(s.left.windows(2).all(|w| (w[1] - w[0]).abs() < 0.01), "and no click");
        assert_eq!((o.place(0), o.place(12_000)), (Some(12_000), Some(24_000)));
        let s = over(Way::Layer, Some(24_000..48_000), 0.25, true).guide().0;
        assert!(length(&s) == 36_000 && super::super::doc::join(RATE, &s).left.iter().all(|x| *x == 0.25));
        assert!(Over::new((&Doc::default(), None, 0), Way::Replace, 1.0, (0.5, 4), false).is_none(), "nothing there");
    }

    #[test]
    fn a_lead_from_before_the_sound_counts_its_beats() {
        let o = over(Way::Replace, Some(12_000..48_000), 2.0, false);
        let s = super::super::doc::join(RATE, &o.guide().0);
        // Two seconds in: the first three beats are counted, the last quarter second is the sound's own start.
        for beat in [0, 24_000, 48_000, 72_000] {
            assert!(s.left[beat..beat + 480].iter().any(|x| x.abs() > 0.1), "beat at {beat}");
            assert!(s.left[beat + 10_000] == 0.0);
        }
        assert_eq!((s.left[84_000 + 100], o.place(83_999), o.place(84_000)), (0.25, None, Some(0)));
    }

    #[test]
    fn each_whole_time_round_is_a_take_in_time() {
        let o = over(Way::Replace, Some(24_000..48_000), 0.25, true);
        // The mix had played 5000 frames as the lead began; the input lies 20 ms behind and began to be kept at 700.
        let t = Times { began: 5_000, out: 48_000.0, rate: 44_100.0, behind: 0.02 };
        let mut x = vec![[0.0; 2]; 80_000];
        let round = 36_000.0 / 48_000.0;
        for k in 0..2 {
            // A click half way into the place.
            let at = 5_000.0 / 48_000.0 + 0.25 + 0.25 + round * f64::from(k) + 0.02;
            x[(at * 44_100.0).round() as usize - 700] = [0.8, 0.8];
        }
        let got = o.takes((&x, 700), t);
        assert_eq!(got.iter().map(Sample::len).collect::<Vec<_>>(), [24_000, 24_000], "the third was cut short");
        for s in &got {
            let top = (0..s.len()).max_by(|a, b| s.left[*a].abs().total_cmp(&s.left[*b].abs())).unwrap();
            assert!(top.abs_diff(12_000) <= 1, "{top}");
        }
        let short = o.takes((&x[..30_000], 700), t);
        assert!(short.len() == 1 && short[0].len() < 24_000, "stopped in the first, what there is counts");
        assert!(o.takes((&x[..2_000], 700), t).is_empty());
    }

    #[test]
    fn a_take_goes_in_where_it_was_played_and_nothing_else_moves() {
        let take = Sample::mono(RATE, vec![0.5; 24_000]);
        let (d, r) = over(Way::Replace, Some(24_000..48_000), 0.0, false).put(&take);
        let s = d.read(0..96_000);
        assert_eq!((r, d.len(), d.marks.clone()), (24_000..48_000, 96_000, vec![30_000, 60_000]));
        assert_eq!((s.left[23_999], s.left[36_000], s.left[48_000]), (0.25, 0.5, 0.25));
        assert!(s.left.windows(2).all(|w| (w[1] - w[0]).abs() < 0.01), "in and out without a click");
        let (d, _) = over(Way::Layer, Some(24_000..48_000), 0.0, false).put(&take);
        assert_eq!(d.read(0..96_000).left[36_000], 0.75);
        // Played on past the end from the cursor, the sound grows.
        let o = over(Way::Replace, None, 0.0, false);
        let (d, r) = o.put(&Sample::mono(RATE, vec![0.5; 60_000]));
        assert_eq!((d.len(), r, d.marks), (108_000, 48_000..108_000, vec![30_000, 60_000]));
        assert!(!o.over(1e9), "from the cursor it goes on until stopped");
    }
}
