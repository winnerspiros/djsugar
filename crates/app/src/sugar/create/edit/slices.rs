//! Slices moved in time: brought onto the grid of the song, pulled by hand with the sound between them stretching to
//! follow, or dealt out in a new order.

use std::ops::Range;

use djsugar_studio::Sample;
use djsugar_studio::warp::{Kind, Warp};

use super::super::{Cr, kit};
use super::ops::{Done, Op};
use super::row::{Item, button, plain, stepper};
use super::whence::Moved;
use super::{Act, Ed, Par, Session, doc};
use crate::create::{Project, look};
use kit::Look;

/// The Slice tab's own parts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    /// Where it is cut.
    #[default]
    Cut,
    /// Its markers and regions by name.
    Names,
    /// Slices moved in time.
    Move,
    /// Where they go.
    Send,
    /// The part a sampler goes round.
    Round,
}

impl Part {
    pub const ALL: [Part; 5] = [Part::Cut, Part::Names, Part::Move, Part::Send, Part::Round];

    fn name(self) -> &'static str {
        ["Cut", "Names", "Move", "Send", "Loop"][self as usize]
    }
}

/// Seconds a slice is faded over where another now follows it.
const EDGE: f32 = 0.002;
/// The least a slice is squeezed to, as a share of its length: past that a hit would be on the wrong step.
const LEAST: f64 = 0.35;

/// Where each of `cuts` (rising, the first the start and the last the end) comes out when all of it is played
/// `ratio` times as long and each is brought `share` of the way to the nearest `grid`.
pub fn tightened(cuts: &[usize], ratio: f64, grid: f64, share: f64) -> Vec<usize> {
    let grid = grid.max(1.0);
    let mut out: Vec<f64> = Vec::with_capacity(cuts.len());
    for (i, &c) in cuts.iter().enumerate() {
        let own = c as f64 * ratio;
        let Some(k) = i.checked_sub(1) else {
            out.push(0.0);
            continue;
        };
        let least = out[k] + ((c - cuts[k]) as f64 * ratio * LEAST).max(1.0);
        let mut to = own + ((own / grid).round() * grid - own) * share;
        if to < least {
            // Its place is taken by the one before: it keeps its distance from that.
            to = out[k] + (c - cuts[k]) as f64 * ratio;
        }
        out.push(to);
    }
    out.iter().map(|t| t.round() as usize).collect()
}

/// `s` with each frame of `map` where it is told to be, the sound between stretched to follow.
pub fn bend(s: &Sample, nature: Kind, map: &[(usize, usize)]) -> Done {
    let long = map.last().map_or(0, |m| m.1);
    let path = map.iter().map(|m| (m.0 as f64, m.1 as f64)).collect();
    let mut sound = Warp { map: path, ..Warp::even(nature, s.len(), 1.0, 0.0) }.run(s);
    sound.left.resize(long, 0.0);
    sound.right.resize(long, 0.0);
    Done { moved: map.windows(2).map(|w| Moved::from((w[0].0..w[1].0, w[0].1..w[1].1))).collect(), ..Done::new(sound) }
}

/// The slices of `s` that start at `cuts`, dealt out in an order `seed` gives; never the one they came in.
pub fn shuffled(s: &Sample, cuts: &[usize], seed: u32) -> Done {
    let ends = cuts.iter().copied().skip(1).chain([s.len()]);
    let spans: Vec<Range<usize>> = cuts.iter().copied().zip(ends).map(|(a, b)| a..b).collect();
    let mut order: Vec<usize> = (0..spans.len()).collect();
    let mut r = seed.wrapping_mul(0x9e37_79b9) | 1;
    for i in (1..order.len()).rev() {
        r ^= r << 13;
        r ^= r >> 17;
        r ^= r << 5;
        order.swap(i, r as usize % (i + 1));
    }
    if order.is_sorted() {
        order.rotate_left(1);
    }
    let mut all = doc::silence(s.rate, 0);
    let mut moved = Vec::with_capacity(order.len());
    let edge = (s.rate * EDGE) as usize;
    for k in order {
        let r = spans[k].clone();
        moved.push(Moved::from((r.clone(), all.len()..all.len() + r.len())));
        // A hit starts as it does; only what is cut off is let down.
        let own = s.trimmed(r.start, r.end).faded(0, edge.min(r.len() / 2));
        all.left.extend(own.left);
        all.right.extend(own.right);
    }
    Done { moved, ..Done::new(all) }
}

impl Session {
    /// The tab's buttons: its parts, then those of the one open.
    pub(super) fn slice_tools(&self) -> Vec<Item<'static>> {
        let ed = Cr::Edit;
        let act = |l: &'static str, a: Act| plain(l, ed(Ed::Do(a)));
        let step = |l: String, p: Par| stepper(l, ed(Ed::Step(p, -1)), ed(Ed::Step(p, 1)));
        let v = |p| self.val(p);
        let lit = |on: bool| if on { Look::On(kit::SUGAR) } else { Look::Plain };
        let grid = || step(self.grid().into(), Par::Grid);
        let chip = |p: Part| {
            let look = if p == self.part { Look::On(kit::SUGAR) } else { Look::Quiet };
            button(p.name(), look, ed(Ed::Part(p)))
        };
        let to_keys = || button("Slices to keys", Look::Main(kit::SUGAR), ed(Ed::Keys));
        let mut all: Vec<Item<'static>> = Part::ALL.into_iter().map(chip).collect();
        match self.part {
            Part::Cut => {
                all.extend([
                    plain("Beats", ed(Ed::Beats)),
                    step(format!("Sense {:.0}%", v(Par::Sense)), Par::Sense),
                    plain("Hits", ed(Ed::Hits)),
                    plain("Notes", ed(Ed::Notes)),
                    plain("Pauses", ed(Ed::Pauses)),
                    grid(),
                    plain("Grid", ed(Ed::Grid)),
                    step(format!("{:.0} parts", v(Par::Parts).exp2()), Par::Parts),
                    plain("Even", ed(Ed::Even)),
                    plain("Mark", ed(Ed::Mark)),
                ]);
                if !self.doc().marks.is_empty() {
                    all.extend([plain("Clear", ed(Ed::Unmark)), to_keys()]);
                }
            }
            Part::Names => all.extend([
                plain("Mark", ed(Ed::Mark)),
                plain("Region", ed(Ed::Region)),
                button("Markers", lit(self.flagging), ed(Ed::Flags)),
            ]),
            Part::Move => all.extend([
                button("Pull sound", lit(self.pulling), ed(Ed::Pull)),
                stepper(self.nature.name(), ed(Ed::Kind(-1)), ed(Ed::Kind(1))),
                grid(),
                step(format!("Tight {:.0}%", v(Par::Tight)), Par::Tight),
                plain("Hear", ed(Ed::Try(Act::Tighten))),
                button("Tighten", Look::Main(kit::SUGAR), ed(Ed::Do(Act::Tighten))),
                act("Shuffle", Act::Shuffle),
                button("Work on each", lit(self.each), ed(Ed::Each)),
            ]),
            Part::Send => all.extend([
                to_keys(),
                plain("To pads", ed(Ed::Pads)),
                plain("To channels", ed(Ed::Channels)),
                plain("To the song", ed(Ed::Clips)),
                plain("Save each", ed(Ed::Files)),
            ]),
            Part::Round => all.extend([
                step(format!("Key {}", look::name(v(Par::Root) as u8)), Par::Root),
                button("Loop this", lit(self.doc().looped.is_some()), ed(Ed::SetLoop)),
                act("Smooth loop", Act::Round),
            ]),
        }
        all
    }

    /// The slices of what is picked by where they start, counted from its own start, and its end; none when there is
    /// only one.
    fn cuts(&self) -> Result<Vec<usize>, String> {
        let r = self.span();
        let mut cuts: Vec<usize> = self.doc().regions(&r).iter().map(|s| s.start - r.start).collect();
        if cuts.len() < 2 {
            return Err("Cut it into slices first, with Hits or Beats".into());
        }
        cuts.push(r.len());
        Ok(cuts)
    }

    /// The slices brought to the grid of the song, at its tempo when their own is heard.
    pub(super) fn tighten(&self, song: &Project) -> Result<Op, String> {
        let cuts = self.cuts()?;
        let rate = f64::from(self.doc().rate);
        let mut ratio = self.heard()?.and_then(|h| h.grid).map_or(1.0, |g| g.bpm / f64::from(song.bpm.max(20.0)));
        // Heard at half or twice its tempo, it is still the same beat.
        while ratio > 1.5 {
            ratio *= 0.5;
        }
        while ratio < 0.7 {
            ratio *= 2.0;
        }
        let grid = song.seconds_per_step() * f64::from(self.val(Par::Grid).exp2()) * rate;
        let to = tightened(&cuts, ratio, grid, f64::from(self.val(Par::Tight)) / 100.0);
        Ok(Op::Bend(self.nature, cuts.into_iter().zip(to).collect()))
    }

    /// The slices in another order; a new one each time.
    pub(super) fn shuffle(&self) -> Result<Op, String> {
        let mut cuts = self.cuts()?;
        cuts.pop();
        Ok(Op::Shuffle(cuts, self.hist.id() as u32 + 1))
    }

    /// Marker `i` pulled to `to` with the sound under it, from the marker before to the one after; none when it does
    /// not move.
    pub(super) fn pulled(&self, i: usize, to: usize) -> Option<(Op, Range<usize>)> {
        let d = self.doc();
        let at = *d.marks.get(i)?;
        let from = i.checked_sub(1).map_or(0, |k| d.marks[k]);
        let end = d.marks.get(i + 1).copied().unwrap_or(d.len());
        let (a, b) = ((at - from) as f64 * LEAST, (end - at) as f64 * LEAST);
        let to = to.clamp(from + a.ceil() as usize, end - b.ceil() as usize);
        let map = vec![(0, 0), (at - from, to - from), (end - from, end - from)];
        (to != at && at > from && end > at).then_some((Op::Bend(self.nature, map), from..end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_go_to_the_grid_as_far_as_they_are_asked_to() {
        let cuts = [0, 1_100, 1_950, 3_050, 4_000];
        assert_eq!(tightened(&cuts, 1.0, 1_000.0, 1.0), [0, 1_000, 2_000, 3_000, 4_000]);
        assert_eq!(tightened(&cuts, 1.0, 1_000.0, 0.5), [0, 1_050, 1_975, 3_025, 4_000]);
        assert_eq!(tightened(&cuts, 1.25, 1_250.0, 1.0), [0, 1_250, 2_500, 3_750, 5_000]);
        // Two that would go to one step stay apart, in their order.
        let close = tightened(&[0, 990, 1_090, 3_000], 1.0, 1_000.0, 1.0);
        assert_eq!(close, [0, 1_000, 1_100, 3_000]);
    }

    #[test]
    fn slices_come_in_a_new_order_and_all_of_them() {
        let x: Vec<f32> = (0..4_000).map(|i| (i / 1_000 + 1) as f32 * 0.1).collect();
        let s = Sample::mono(1_000.0, x);
        let mut seen = std::collections::HashSet::new();
        for seed in 0..12 {
            let d = shuffled(&s, &[0, 1_000, 2_000, 3_000], seed);
            let starts: Vec<usize> = d.moved.iter().map(|m| m.now.start).collect();
            assert_eq!((d.sound.len(), starts), (4_000, vec![0, 1_000, 2_000, 3_000]));
            assert!(d.moved.iter().all(|m| s.left[m.was.start + 500] == d.sound.left[m.now.start + 500]));
            let order: Vec<u32> = (0..4).map(|k| (d.sound.left[k * 1_000 + 500] * 10.0).round() as u32).collect();
            assert_ne!(order, [1, 2, 3, 4]);
            let mut all = order.clone();
            all.sort_unstable();
            assert_eq!(all, [1, 2, 3, 4]);
            seen.insert(order);
        }
        assert!(seen.len() > 4, "not the same every time");
    }
}
