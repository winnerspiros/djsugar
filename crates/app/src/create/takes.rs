//! Takes and comps: the pieces of one performance on a track, each playing one of the takes recorded over it, all in
//! step because every take's file starts at the same place of the song.

use std::path::{Path, PathBuf};

use djsugar_studio::Sample;

use super::render::{TICK, tempo_map};
use super::{Clip, Kind, Project};

/// Seconds over which one take gives way to the next where they meet in a comp, so no join clicks.
pub const CROSS: f64 = 0.008;

/// The clips of one performance and the takes they choose from. Ticks count from the song's start.
#[derive(Clone, Debug, PartialEq)]
pub struct Stack {
    pub track: usize,
    /// By where they start.
    pub clips: Vec<usize>,
    pub takes: Vec<PathBuf>,
    pub from: u32,
    pub to: u32,
    /// Where every take's file starts.
    pub origin: u32,
}

/// A part of a comp, in ticks of the song, and the take that plays there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub from: u32,
    pub to: u32,
    pub take: usize,
}

/// Where the file of `c` starts on the song; none before its start.
fn origin(c: &Clip) -> Option<u32> {
    c.at_ticks().checked_sub(c.offset_ticks())
}

fn file(c: &Clip) -> Option<&PathBuf> {
    if let Kind::Audio(path) = &c.kind { Some(path) } else { None }
}

/// Whether two clips play their files alike, whichever files those are.
fn alike(a: &Clip, b: &Clip) -> bool {
    a.track == b.track
        && origin(a).is_some()
        && origin(a) == origin(b)
        && (a.reverse, a.fit) == (false, false)
        && (b.reverse, b.fit) == (false, false)
        && (a.pitch, a.speed) == (b.pitch, b.speed)
}

/// Whether `b` goes on where `a` ends, in the same performance: only which take plays changes there.
pub fn seam(a: &Clip, b: &Clip) -> bool {
    file(a).is_some()
        && file(b).is_some()
        && a.end_ticks() == b.at_ticks()
        && alike(a, b)
        && (a.fades.1, b.fades.0) == (0, 0)
        && (a.kind != b.kind || (a.gain, a.clip_pan) != (b.gain, b.clip_pan))
}

impl Project {
    /// The performance clip `i` is a piece of: every clip of its track in step with it that shares a take with it, or
    /// with one that does. None when it is no audio clip played forwards at a speed of its own.
    pub fn stack(&self, i: usize) -> Option<Stack> {
        let c = self.clips.get(i).filter(|c| file(c).is_some() && alike(c, c))?;
        let near: Vec<usize> = (0..self.clips.len()).filter(|&k| alike(&self.clips[k], c)).collect();
        let files = |k: usize| self.clips[k].takes.iter().chain(file(&self.clips[k]));
        let mut clips = vec![i];
        let mut seen = 0;
        while seen < clips.len() {
            let from = clips[seen];
            let shares = |k: &&usize| files(**k).any(|f| files(from).any(|g| f == g));
            let more: Vec<usize> = near.iter().filter(|k| !clips.contains(k)).filter(shares).copied().collect();
            clips.extend(more);
            seen += 1;
        }
        // The longest list first: it is in the order they were recorded.
        clips.sort_by_key(|&k| (std::cmp::Reverse(self.clips[k].takes.len()), self.clips[k].at_ticks()));
        let mut takes: Vec<PathBuf> = Vec::new();
        for f in clips.iter().flat_map(|&k| files(k)) {
            if !takes.contains(f) {
                takes.push(f.clone());
            }
        }
        clips.sort_by_key(|&k| self.clips[k].at_ticks());
        let to = clips.iter().map(|&k| self.clips[k].end_ticks()).max()?;
        Some(Stack { track: c.track, from: self.clips[clips[0]].at_ticks(), to, origin: origin(c)?, clips, takes })
    }

    /// What plays in `s`, part after part.
    pub fn comp(&self, s: &Stack) -> Vec<Part> {
        let part = |&k: &usize| {
            let c = &self.clips[k];
            let take = s.takes.iter().position(|t| file(c) == Some(t)).unwrap_or_default();
            Part { from: c.at_ticks(), to: c.end_ticks(), take }
        };
        s.clips.iter().map(part).collect()
    }

    /// Take `take` of the performance clip `i` is of plays from tick `from` to `to`, its clips cut there and those
    /// that play on from one another joined. Gives a clip that plays it, or the first there is.
    pub fn comp_take(&mut self, i: usize, take: usize, (from, to): (u32, u32)) -> usize {
        let Some(s) = self.stack(i) else { return i };
        let Some(path) = s.takes.get(take).filter(|_| to > from) else { return i };
        for &k in &s.clips {
            self.clips[k].takes.clone_from(&s.takes);
        }
        let all = self.cut_stack(&s, (from, to));
        for &k in &all {
            let c = &mut self.clips[k];
            if c.at_ticks() >= from && c.end_ticks() <= to {
                c.kind = Kind::Audio(path.clone());
            }
        }
        self.join_takes(all);
        let at = from.max(s.from);
        let here = |c: &Clip| c.track == s.track && origin(c) == Some(s.origin) && c.takes == s.takes;
        let over = |c: &Clip| here(c) && (c.at_ticks()..c.end_ticks()).contains(&at);
        // Over a gap none plays: then any piece of it.
        self.clips.iter().position(over).or_else(|| self.clips.iter().position(here)).unwrap_or(i)
    }

    /// Cuts the pieces of `s` at both ticks; the pieces there are then.
    fn cut_stack(&mut self, s: &Stack, (from, to): (u32, u32)) -> Vec<usize> {
        let mut all = s.clips.clone();
        for edge in [from, to] {
            for n in 0..all.len() {
                if self.cut_clip(all[n], edge) {
                    all.push(self.clips.len() - 1);
                }
            }
        }
        all
    }

    /// The performance `s` silent from tick `from` to `to`.
    pub fn hush(&mut self, s: &Stack, (from, to): (u32, u32)) {
        for k in self.cut_stack(s, (from, to)) {
            let c = &mut self.clips[k];
            c.mute |= c.at_ticks() >= from && c.end_ticks() <= to;
        }
    }

    /// Adds `files` to the takes of performance `s` clip `i` is of, the last of them playing over all the ticks
    /// `(from, to)`, which may lie between its pieces and run on past its end. Gives the clip that plays it.
    pub fn add_takes(&mut self, i: usize, s: &Stack, files: Vec<PathBuf>, (from, to): (u32, u32)) -> usize {
        let Some(last) = files.last().cloned() else { return i };
        for &k in &s.clips {
            self.clips[k].takes = s.takes.iter().chain(&files).cloned().collect();
        }
        let mut under = self.cut_stack(s, (from, to));
        under.retain(|&k| self.clips[k].at_ticks() >= from && self.clips[k].end_ticks() <= to);
        under.sort_by_key(|&k| self.clips[k].at_ticks());
        // One piece in place of all that was there; it fades where they did, if they began or ended the performance.
        let mut c = self.clips[under.first().copied().unwrap_or(i)].clone();
        let ends = |k: Option<&usize>| k.map_or((0, 0), |&k| self.clips[k].fades);
        let fades = (if c.at_ticks() == from { ends(under.first()).0 } else { 0 }, ends(under.last()).1);
        c.set_ticks(from, to - from, from - s.origin);
        (c.kind, c.fades) = (Kind::Audio(last), (fades.0.min(c.len), fades.1.min(c.len)));
        let Some(&at) = under.first() else {
            self.clips.push(c);
            return self.clips.len() - 1;
        };
        self.clips[at] = c;
        let mut gone = under[1..].to_vec();
        gone.sort_unstable();
        gone.iter().rev().for_each(|&k| drop(self.clips.remove(k)));
        at - gone.iter().filter(|&&k| k < at).count()
    }

    /// Joins those of clips `all` that play on from the one before as if never cut.
    fn join_takes(&mut self, mut all: Vec<usize>) {
        all.sort_by_key(|&k| self.clips[k].at_ticks());
        let mut gone = Vec::new();
        let mut last: Option<usize> = None;
        for k in all {
            let glued = last.filter(|&a| {
                let (a, b) = (&self.clips[a], &self.clips[k]);
                let same = |c: &Clip| (c.gain, c.clip_pan, c.mute, c.group, c.colour, c.curve);
                a.end_ticks() == b.at_ticks()
                    && a.kind == b.kind
                    && alike(a, b)
                    && same(a) == same(b)
                    && a.name == b.name
                    && (a.fades.1, b.fades.0) == (0, 0)
            });
            match glued {
                Some(a) => {
                    let (at, offset) = (self.clips[a].at_ticks(), self.clips[a].offset_ticks());
                    let (end, out) = (self.clips[k].end_ticks(), self.clips[k].fades.1);
                    self.clips[a].set_ticks(at, end - at, offset);
                    self.clips[a].fades.1 = out;
                    gone.push(k);
                }
                None => last = Some(k),
            }
        }
        gone.sort_unstable();
        gone.iter().rev().for_each(|&k| drop(self.clips.remove(k)));
    }

    /// Takes `take` out of the performance clip `i` is of; where it played, the one before it does (or the next).
    /// Its file stays, for undo. False when it is the only one.
    pub fn drop_take(&mut self, i: usize, take: usize) -> bool {
        let Some(s) = self.stack(i).filter(|s| s.takes.len() > 1 && take < s.takes.len()) else { return false };
        let mut takes = s.takes.clone();
        let gone = takes.remove(take);
        let instead = takes[take.saturating_sub(1)].clone();
        for &k in &s.clips {
            let c = &mut self.clips[k];
            c.takes.clone_from(&takes);
            if c.kind == Kind::Audio(gone.clone()) {
                c.kind = Kind::Audio(instead.clone());
            }
        }
        self.join_takes(s.clips);
        true
    }

    /// The pieces of `s` as spans of its takes' files, in seconds, with how loud each plays: what [`flat`] takes.
    pub fn parts(&self, s: &Stack) -> Vec<(PathBuf, (f64, f64), f32)> {
        let map = tempo_map(self, 0);
        let at = |tick: u32| map.sample_at(f64::from(tick) * TICK as f64) / map.rate();
        let zero = at(s.origin);
        let heard = s.clips.iter().map(|&k| &self.clips[k]).filter(|c| !c.mute);
        let part = |c: &Clip| {
            let into = |tick: u32| (at(tick) - zero) * f64::from(c.speed);
            let span = (into(c.at_ticks()), into(c.end_ticks()));
            Some((file(c)?.clone(), span, c.gain))
        };
        heard.filter_map(part).collect()
    }

    /// One clip playing `path`, the performance `s` written out by [`flat`], in place of its pieces; the takes it was
    /// made of stay behind it. Gives the clip.
    pub fn flatten(&mut self, s: &Stack, path: PathBuf) -> usize {
        let first = s.clips[0];
        let mut c = self.clips[first].clone();
        c.set_ticks(s.from, s.to - s.from, s.from - s.origin);
        c.takes.clone_from(&s.takes);
        c.takes.push(path.clone());
        (c.kind, c.gain, c.mute) = (Kind::Audio(path), 1.0, false);
        c.fades = (c.fades.0, self.clips[s.clips[s.clips.len() - 1]].fades.1);
        let mut gone = s.clips.clone();
        gone.sort_unstable();
        gone.iter().rev().for_each(|&k| drop(self.clips.remove(k)));
        self.clips.push(c);
        self.clips.len() - 1
    }
}

/// `parts` one after another in one sound at `rate`, each where it lies, giving way to the next over [`CROSS`].
pub fn flat(
    parts: &[(PathBuf, (f64, f64), f32)],
    rate: f32,
    read: impl Fn(&Path) -> Result<Sample, String>,
) -> Result<Sample, String> {
    let at = |secs: f64| (secs * f64::from(rate)).round().max(0.0) as usize;
    let end = parts.iter().map(|p| at(p.1.1)).max().unwrap_or(0);
    let mut out = Sample { rate, left: vec![0.0; end], right: vec![0.0; end] };
    let cross = at(CROSS).max(1);
    let mut files: Vec<(&PathBuf, Sample)> = Vec::new();
    for (i, (path, (a, b), gain)) in parts.iter().enumerate() {
        if !files.iter().any(|f| f.0 == path) {
            let s = read(path)?;
            files.push((path, if s.rate == rate { s } else { s.at_rate(rate) }));
        }
        let Some((_, s)) = files.iter().find(|f| f.0 == path) else { continue };
        let (a, b) = (at(*a), at(*b));
        let next = parts.get(i + 1).is_some_and(|n| at(n.1.0) == b);
        let before = i > 0 && at(parts[i - 1].1.1) == a;
        for k in a..(b + if next { cross } else { 0 }).min(s.len()).min(end) {
            let up = if before { ((k - a) as f32 / cross as f32).min(1.0) } else { 1.0 };
            let down = if k >= b { 1.0 - (k - b) as f32 / cross as f32 } else { 1.0 };
            let g = gain * up * down;
            (out.left[k], out.right[k]) = (out.left[k] + s.left[k] * g, out.right[k] + s.right[k] * g);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::STEP;
    use super::*;

    /// A clip from step 4 to 36 of take B, cut from a file that starts at step 2, with a punch already in it.
    fn project() -> Project {
        let mut p = Project { bpm: 120.0, clips: Vec::new(), ..Project::default() };
        p.clips.push(Clip::new(0, 0, 64, Kind::Pattern(0)));
        let mut c = Clip::new(1, 4, 32, Kind::Audio("/a.opus".into()));
        (c.offset, c.fades) = (2, (1, 1));
        p.clips.push(c);
        p.cut_clip(1, 20 * STEP);
        p.clips[2].takes = ["/a.opus", "/b.opus", "/c.opus"].map(PathBuf::from).to_vec();
        p.clips[2].kind = Kind::Audio("/b.opus".into());
        p
    }

    fn comp(p: &Project) -> Vec<(u32, u32, usize)> {
        let i = p.clips.iter().position(|c| c.track == 1).unwrap();
        let s = p.stack(i).unwrap();
        p.comp(&s).into_iter().map(|c| (c.from / STEP, c.to / STEP, c.take)).collect()
    }

    #[test]
    fn the_pieces_of_one_performance_are_found_with_all_its_takes() {
        let mut p = project();
        let s = p.stack(1).unwrap();
        assert_eq!((s.clips.clone(), s.takes.len(), s.from, s.to, s.origin), (vec![1, 2], 3, 96, 864, 48));
        assert_eq!(p.stack(2), Some(s), "from any of them");
        assert_eq!(comp(&p), [(4, 20, 0), (20, 36, 1)]);
        assert!(p.stack(0).is_none() && p.stack(9).is_none(), "a pattern has no takes");
        // In step, but another sound; and the same sound, but not in step.
        p.clips.push(Clip { offset: 38, ..Clip::new(1, 40, 8, Kind::Audio("/z.opus".into())) });
        p.clips.push(Clip::new(1, 50, 8, Kind::Audio("/a.opus".into())));
        assert_eq!(p.stack(1).unwrap().clips, [1, 2]);
        p.clips[1].reverse = true;
        assert!(p.stack(1).is_none(), "played backwards, takes do not line up");
    }

    #[test]
    fn a_part_of_a_take_is_swept_into_the_comp_and_what_plays_on_is_one_clip_again() {
        let mut p = project();
        let i = p.comp_take(1, 2, (12 * STEP, 24 * STEP));
        assert_eq!(comp(&p), [(4, 12, 0), (12, 24, 2), (24, 36, 1)]);
        assert_eq!((p.clips[i].at, p.clips[i].kind.clone()), (12, Kind::Audio("/c.opus".into())));
        assert!(p.clips[1..].iter().all(|c| c.takes.len() == 3 && c.at - c.offset == 2), "all in step");
        let i = p.comp_take(i, 1, (12 * STEP, 24 * STEP));
        assert_eq!(comp(&p), [(4, 12, 0), (12, 36, 1)], "joined to what plays on");
        p.comp_take(i, 0, (0, 99 * STEP));
        assert_eq!((comp(&p), p.clips.len()), (vec![(4, 36, 0)], 2));
        assert_eq!(p.clips[1].fades, (1, 1), "the ends fade as they did");
        assert_eq!(p.clips[0], Clip::new(0, 0, 64, Kind::Pattern(0)), "nothing else moves");
    }

    #[test]
    fn a_new_take_plays_over_the_gaps_in_a_comp_too_and_past_its_end() {
        let mut p = project();
        // The first piece ends early now: nothing plays from 12 to 20.
        p.clips[1].len = 8;
        let s = p.stack(1).unwrap();
        let (gap, mut all) = (p.clone(), p.clone());
        let i = all.add_takes(2, &s, vec!["/d.opus".into()], (4 * STEP, 40 * STEP));
        assert_eq!((comp(&all), all.clips.len()), (vec![(4, 40, 3)], 2));
        assert_eq!((all.clips[i].take_of(), all.clips[i].fades, all.clips[i].offset), (Some((4, 4)), (1, 1), 2));
        let mut p = gap;
        let i = p.add_takes(2, &s, vec!["/d.opus".into()], (13 * STEP, 18 * STEP));
        assert_eq!(comp(&p), [(4, 12, 0), (13, 18, 3), (20, 36, 1)], "in the gap, it lies there");
        assert_eq!((p.clips[i].at, p.clips[i].fades), (13, (0, 0)));
    }

    #[test]
    fn a_take_dropped_gives_its_place_to_the_one_before() {
        let mut p = project();
        assert!(p.drop_take(2, 1));
        assert_eq!((comp(&p), p.stack(1).unwrap().takes.len()), (vec![(4, 36, 0)], 2));
        assert!(p.drop_take(1, 0) && !p.drop_take(1, 0), "the last one stays");
        assert_eq!(p.clips[1].kind, Kind::Audio("/c.opus".into()));
    }

    #[test]
    fn a_comp_written_out_is_what_was_heard_without_a_click_and_keeps_its_takes() {
        let mut p = project();
        p.clips[2].gain = 0.5;
        let s = p.stack(1).unwrap();
        let parts = p.parts(&s);
        // An eighth of a second a step, counted from step 2.
        assert_eq!(parts.iter().map(|q| q.1).collect::<Vec<_>>(), [(0.25, 2.25), (2.25, 4.25)]);
        let mut fast = p.clone();
        fast.clips[1..].iter_mut().for_each(|c| c.speed = 2.0);
        assert_eq!(fast.parts(&s)[1].1, (4.5, 8.5), "twice as fast, twice as much of the file");
        let read = |f: &Path| -> Result<Sample, String> {
            Ok(Sample::mono(8_000.0, vec![if f == Path::new("/a.opus") { 0.4 } else { -0.4 }; 8_000 * 5]))
        };
        let x = flat(&parts, 8_000.0, read).unwrap();
        assert_eq!((x.len(), x.left[1_999], x.left[2_000]), (34_000, 0.0, 0.4));
        assert!((x.left[17_999] - 0.4).abs() < 1e-6 && (x.left[18_100] + 0.2).abs() < 1e-6);
        assert!(x.left[17_000..19_000].windows(2).all(|w| (w[1] - w[0]).abs() < 0.02), "across the join");
        assert!(flat(&parts, 8_000.0, |_| Err("gone".into())).is_err());
        let i = p.flatten(&s, "/comp.wav".into());
        let c = &p.clips[i];
        assert_eq!((c.at, c.len, c.offset, c.gain, c.fades, c.take_of()), (4, 32, 2, 1.0, (1, 1), Some((4, 4))));
        assert_eq!(p.clips.len(), 2);
    }

    #[test]
    fn a_sweep_where_nothing_plays_changes_nothing_and_stays_with_its_own_clips() {
        let mut p = Project { clips: vec![Clip::new(0, 0, 16, Kind::Pattern(0))], ..Project::default() };
        for at in [16, 48] {
            let mut c = Clip::new(1, at, 16, Kind::Audio("/a".into()));
            c.offset = at - 16;
            c.takes = vec!["/a".into(), "/b".into()];
            p.clips.push(c);
        }
        let was = p.clone();
        let step = |s: u32| s * crate::create::STEP;
        assert_eq!((p.comp_take(1, 1, (step(80), step(64))), &p), (1, &was), "past its end");
        let k = p.comp_take(2, 1, (step(36), step(44)));
        assert!(k > 0 && p.clips[k].track == 1, "over the gap: {k}");
    }
}
