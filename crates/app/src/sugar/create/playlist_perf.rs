//! Performance mode: clips launched by hand while the music plays. A launch waits for the next bar (or beat, or
//! four bars) and is laid on a timeline of its own, `Project::stage`, before that moment comes, so the engine
//! starts it to the sample however late the screen is drawn. What was played can be written to an arrangement.

use crate::create::{Clip, Kind, Project, STEP};

/// When a launch takes hold: at once, or on the next of these many steps (0 the song's bar), by name.
pub const SYNC: [(&str, u32); 6] =
    [("Next bar", 0), ("Next beat", 4), ("Next half bar", 8), ("Next 2 bars", 32), ("Next 4 bars", 64), ("At once", 1)];

/// What a track does when its clip has played.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    #[default]
    Loop,
    Once,
    /// On to the track's next clip, round to the first.
    Next,
    Random,
}

pub const MOTIONS: [(&str, Motion); 4] = [
    ("Loop the clip", Motion::Loop),
    ("Play it once", Motion::Once),
    ("Then the next one", Motion::Next),
    ("Then any of the track's", Motion::Random),
];

/// How far ahead of the playhead the timeline is laid, and how near its end it is laid on.
const AHEAD: u32 = 64 * 16;
const NEAR: u32 = 16 * 16;
/// The least a launch is laid ahead, in steps: the time a new graph takes to reach the engine.
const LEAD: f32 = 0.5;

/// A track playing: the clips it goes through and where on the timeline the next one starts.
#[derive(Clone, Debug)]
struct Voice {
    track: usize,
    clips: Vec<Clip>,
    /// The one laid next, and the one it was launched with.
    k: usize,
    first: usize,
    motion: Motion,
    from: u32,
    next: u32,
}

impl Voice {
    /// Lays the voice's clips on `out` until `until`.
    fn lay(&mut self, until: u32, seed: &mut u32, out: &mut Vec<Clip>) {
        while self.next < until {
            let Some(c) = self.clips.get(self.k) else { return };
            let mut c = c.clone();
            let len = c.len.max(1);
            c.set_ticks(self.next * STEP, len * STEP, c.offset_ticks());
            out.push(c);
            self.next += len;
            match self.motion {
                Motion::Loop => {}
                Motion::Once => self.k = self.clips.len(),
                Motion::Next => self.k = (self.k + 1) % self.clips.len(),
                Motion::Random => {
                    *seed ^= *seed << 13;
                    *seed ^= *seed >> 17;
                    *seed ^= *seed << 5;
                    self.k = *seed as usize % self.clips.len();
                }
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct Perf {
    voices: Vec<Voice>,
    /// Of [`SYNC`], and what a track launched from now on does when its clip has played.
    pub sync: usize,
    pub motion: Motion,
    /// Where the timeline is laid to.
    horizon: u32,
    /// What the playhead has gone past, cut from the timeline and kept to be written down.
    played: Vec<Clip>,
    /// The timeline has been played, so the next play starts a new one.
    ran: bool,
    /// Where the playhead was last seen on it.
    last: f32,
    seed: u32,
}

impl Perf {
    /// Whether a launch waits for nothing.
    pub fn at_once(&self) -> bool {
        SYNC[self.sync % SYNC.len()].1 == 1
    }

    /// The step a launch made at `now` takes hold on.
    fn point(&self, p: &Project, now: f32) -> u32 {
        let q = match SYNC[self.sync % SYNC.len()].1 {
            0 => p.bar_steps(),
            q => q,
        };
        ((now + LEAD).max(0.0) as u32 / q.max(1) + 1) * q.max(1)
    }

    /// Ends what plays on `track` at `q`.
    fn end(&mut self, p: &mut Project, track: usize, q: u32) {
        self.voices.retain(|v| v.track != track);
        p.stage.retain(|c| c.track != track || c.at < q);
        for c in p.stage.iter_mut().filter(|c| c.track == track && c.at + c.len > q) {
            c.resize((q - c.at) * STEP);
        }
        for c in p.clips.iter_mut().filter(|c| c.track == track) {
            c.launched = false;
        }
    }

    /// Starts clip `i` in place of what its track plays, or stops it when it is the one playing; `now` is the
    /// playhead, None while stopped.
    pub fn launch(&mut self, p: &mut Project, i: usize, now: Option<f32>) {
        let Some(c) = p.clips.get(i) else { return };
        let (track, on) = (c.track, c.launched);
        let q = now.map_or(0, |t| self.point(p, t));
        if now.is_none() && self.ran {
            self.rewind(p);
        }
        self.end(p, track, q);
        if on {
            return;
        }
        p.clips[i].launched = true;
        self.start(p, i, q, now);
    }

    fn start(&mut self, p: &mut Project, i: usize, q: u32, now: Option<f32>) {
        let track = p.clips[i].track;
        let mut row: Vec<usize> = (0..p.clips.len()).filter(|&k| p.clips[k].track == track).collect();
        row.sort_by_key(|&k| p.clips[k].at);
        let marching = matches!(self.motion, Motion::Next | Motion::Random);
        let row = if marching { row } else { vec![i] };
        let clips = row.iter().map(|&k| Clip { launched: false, mute: false, ..p.clips[k].clone() }).collect();
        let k = row.iter().position(|&k| k == i).unwrap_or(0);
        let mut v = Voice { track, clips, k, first: k, motion: self.motion, from: q, next: q };
        self.horizon = self.horizon.max(now.map_or(0, |t| t as u32) + AHEAD);
        self.seed |= 0x9e37_79b9;
        // The others too: the timeline is laid as far for each, or one laid on by its own would fall silent.
        for v in self.voices.iter_mut().chain([&mut v]) {
            v.lay(self.horizon, &mut self.seed, &mut p.stage);
        }
        self.voices.push(v);
    }

    /// Patterns were moved, split or taken away: each is now `at` its new place, None for one that is gone. A track
    /// playing one of those stops.
    pub fn renumber(&mut self, at: impl Fn(usize) -> Option<usize>) {
        let moved = |c: &mut Clip| match &mut c.kind {
            Kind::Pattern(k) => at(*k).map(|n| *k = n).is_some(),
            _ => true,
        };
        self.voices.retain_mut(|v| v.clips.iter_mut().all(moved));
        self.played.retain_mut(moved);
    }

    /// Launches the clips that start in steps `from..to`, the first on each track, as one scene; every other
    /// track stops.
    pub fn scene(&mut self, p: &mut Project, (from, to): (u32, u32), now: Option<f32>) {
        let mut first: Vec<usize> = Vec::new();
        for (i, c) in p.clips.iter().enumerate().filter(|(_, c)| (from..to).contains(&c.at) && !c.mute) {
            match first.iter_mut().find(|k| p.clips[**k].track == c.track) {
                Some(k) if p.clips[*k].at <= c.at => {}
                Some(k) => *k = i,
                None => first.push(i),
            }
        }
        self.stop(p, now);
        let q = now.map_or(0, |t| self.point(p, t));
        for i in first {
            p.clips[i].launched = true;
            self.start(p, i, q, now);
        }
    }

    /// Stops every track on the next point.
    pub fn stop(&mut self, p: &mut Project, now: Option<f32>) {
        if now.is_none() && self.ran {
            self.rewind(p);
        }
        let q = now.map_or(0, |t| self.point(p, t));
        let mut tracks: Vec<usize> = self.voices.iter().map(|v| v.track).collect();
        tracks.extend(p.clips.iter().filter(|c| c.launched).map(|c| c.track));
        for t in tracks {
            self.end(p, t, q);
        }
    }

    /// Back to the timeline's start, what is launched playing from there.
    fn rewind(&mut self, p: &mut Project) {
        (self.horizon, self.ran) = (0, false);
        p.stage.clear();
        self.played.clear();
        let mut voices = std::mem::take(&mut self.voices);
        for v in &mut voices {
            (v.from, v.next, v.k) = (0, 0, v.first);
            v.lay(AHEAD, &mut self.seed, &mut p.stage);
        }
        self.horizon = AHEAD;
        self.voices = voices;
    }

    /// Before each play: a timeline already played is laid anew.
    pub fn starting(&mut self, p: &mut Project) {
        if self.ran {
            self.rewind(p);
        }
    }

    /// Lays the timeline on ahead of the playhead, puts what it passed away, and turns off the lights of clips
    /// that have ended.
    pub fn tick(&mut self, p: &mut Project, now: f32) {
        (self.ran, self.last) = (true, now);
        for v in &self.voices {
            if v.k >= v.clips.len() && now >= v.next as f32 {
                for c in p.clips.iter_mut().filter(|c| c.track == v.track) {
                    c.launched = false;
                }
            }
        }
        self.voices.retain(|v| v.k < v.clips.len() || now < v.next as f32);
        if now as u32 + NEAR < self.horizon {
            return;
        }
        let gone = |c: &Clip| ((c.at + c.len) as f32) < now - 1.0;
        self.played.extend(p.stage.extract_if(.., |c| gone(c)));
        self.horizon = now as u32 + AHEAD;
        for v in &mut self.voices {
            v.lay(self.horizon, &mut self.seed, &mut p.stage);
        }
    }

    /// Where track `track`'s clip started or will: negative while it waits, in steps from `now`.
    pub fn since(&self, track: usize, now: f32) -> Option<f32> {
        self.voices.iter().find(|v| v.track == track).map(|v| now - v.from as f32)
    }

    /// Lights the clips that play again after an undo put them back as they were at some other moment.
    pub fn relight(&self, p: &mut Project) {
        for c in &mut p.clips {
            let on = |v: &Voice| {
                let first = &v.clips[v.first];
                v.track == c.track && first.at_ticks() == c.at_ticks() && first.kind == c.kind
            };
            c.launched = self.voices.iter().any(on);
        }
    }

    /// Where the playhead was last seen on a timeline that has been played.
    pub fn last(&self) -> Option<f32> {
        self.ran.then_some(self.last)
    }

    /// What was played up to `now`, as clips from the start.
    pub fn take(&self, p: &Project, now: f32) -> Vec<Clip> {
        let end = now.max(0.0) as u32;
        let there = |c: &&Clip| !matches!(c.kind, Kind::Pattern(n) if n >= p.patterns.len());
        let all = self.played.iter().chain(&p.stage).filter(there);
        let mut out: Vec<Clip> = all.filter(|c| c.at < end).cloned().collect();
        for c in &mut out {
            c.resize(c.len_ticks().min((end - c.at) * STEP));
        }
        out.sort_by_key(|c| (c.at, c.track));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song() -> Project {
        let clip = |track, at, len| Clip::new(track, at, len, Kind::Pattern(0));
        Project { clips: vec![clip(0, 0, 16), clip(1, 0, 32), clip(0, 64, 16)], ..Project::default() }
    }

    fn row(p: &Project, track: usize) -> Vec<(u32, u32)> {
        p.stage.iter().filter(|c| c.track == track).map(|c| (c.at, c.len)).collect()
    }

    #[test]
    fn a_launch_waits_for_the_bar_and_takes_over_its_track() {
        let (mut p, mut f) = (song(), Perf::default());
        f.launch(&mut p, 0, None);
        assert_eq!(row(&p, 0)[..3], [(0, 16), (16, 16), (32, 16)], "looped from the start");
        f.tick(&mut p, 20.0);
        f.launch(&mut p, 2, Some(20.0));
        assert_eq!(row(&p, 0)[..3], [(0, 16), (16, 16), (32, 16)], "the next one on the next bar");
        assert!(!p.clips[0].launched && p.clips[2].launched);
        f.launch(&mut p, 1, Some(20.0));
        assert_eq!(row(&p, 1)[0], (32, 32), "both together");
        p.clips.iter_mut().for_each(|c| c.launched = !c.launched);
        f.relight(&mut p);
        assert_eq!(p.clips.iter().map(|c| c.launched).collect::<Vec<_>>(), [false, true, true]);
        f.sync = 1;
        f.launch(&mut p, 1, Some(41.0));
        assert_eq!(row(&p, 1), [(32, 12)], "launched again, it stops on the next beat");
        assert!(!p.clips[1].launched);
    }

    #[test]
    fn a_launched_line_that_is_stopped_keeps_its_shape_until_then() {
        use crate::create::{Point, level_at};
        let param = djsugar_studio::param::ParamId::new(1, djsugar_studio::param::Slot::Strip, 0);
        let points = vec![Point::new(0.0, 0.0), Point::new(1.0, 1.0)];
        let clips = vec![Clip::new(0, 0, 64, Kind::Automation { param, points })];
        let (mut p, mut f) = (Project { clips, ..Project::default() }, Perf::default());
        f.launch(&mut p, 0, None);
        f.tick(&mut p, 10.0);
        f.stop(&mut p, Some(10.0));
        let half = |c: &Clip| match &c.kind {
            Kind::Automation { points, .. } => (c.len, level_at(points, 8.0 / c.len as f32)),
            _ => unreachable!(),
        };
        assert_eq!(half(&p.stage[0]), (16, 0.125), "an eighth of the way up at step 8, as it was");
        assert_eq!(half(&f.take(&p, 12.0)[0]), (12, 0.125), "and as it is written down");
    }

    #[test]
    fn a_loop_goes_on_however_late_another_is_launched() {
        let (mut p, mut f) = (song(), Perf::default());
        f.launch(&mut p, 0, None);
        let mut now = 0.0;
        for k in 1..60 {
            now = k as f32 * 100.0;
            f.tick(&mut p, now);
            f.launch(&mut p, 1, Some(now));
        }
        let laid = f.take(&p, now + 200.0);
        let mut at = 0;
        for c in laid.iter().filter(|c| c.track == 0) {
            assert_eq!(c.at, at, "no gap in the loop");
            at = c.at + c.len;
        }
        assert!(at as f32 >= now + 200.0, "to {at}");
    }

    #[test]
    fn launched_patterns_keep_their_numbers_as_others_come_and_go() {
        let mut p = song();
        p.add_pattern();
        p.add_pattern();
        (p.clips[0].kind, p.clips[1].kind) = (Kind::Pattern(1), Kind::Pattern(2));
        let mut f = Perf::default();
        f.launch(&mut p, 0, None);
        f.launch(&mut p, 1, None);
        f.tick(&mut p, 2000.0);
        p.remove_pattern(1);
        f.renumber(|k| (k != 1).then(|| k - usize::from(k > 1)));
        f.starting(&mut p);
        assert!(!p.stage.is_empty() && p.stage.iter().all(|c| c.kind == Kind::Pattern(1) && c.track == 1));
        // One that is not there is never written down.
        p.patterns.truncate(1);
        assert!(f.take(&p, 64.0).is_empty());
    }

    #[test]
    fn a_launch_too_near_the_bar_takes_the_one_after() {
        let (p, f) = (song(), Perf::default());
        assert_eq!((f.point(&p, 15.0), f.point(&p, 15.8), f.point(&p, 16.0)), (16, 32, 32));
    }

    #[test]
    fn once_ends_next_marches_and_a_long_set_is_laid_on() {
        let (mut p, mut f) = (song(), Perf { motion: Motion::Once, ..Perf::default() });
        f.launch(&mut p, 0, None);
        assert_eq!(row(&p, 0), [(0, 16)]);
        f.tick(&mut p, 17.0);
        assert!(!p.clips[0].launched, "its light goes with it");
        f.motion = Motion::Next;
        p.clips[2].len = 8;
        f.launch(&mut p, 0, Some(17.0));
        assert_eq!(row(&p, 0)[1..4], [(32, 16), (48, 8), (56, 16)], "one after the other, round again");
        let end = |p: &Project| p.stage.iter().map(|c| c.at + c.len).max().unwrap();
        let was = end(&p);
        f.tick(&mut p, was as f32 - 20.0);
        assert!(end(&p) >= was + NEAR, "laid on before it runs out");
        assert!(p.stage.iter().all(|c| c.at + c.len >= was - 21), "what has passed is put away");
        let all = f.take(&p, 64.0);
        assert_eq!(all.iter().map(|c| (c.at, c.len)).collect::<Vec<_>>(), [(0, 16), (32, 16), (48, 8), (56, 8)]);
    }

    #[test]
    fn a_scene_launches_its_first_clips_and_stops_the_rest() {
        let (mut p, mut f) = (song(), Perf::default());
        f.launch(&mut p, 1, None);
        f.scene(&mut p, (64, 128), None);
        assert_eq!(p.clips.iter().map(|c| c.launched).collect::<Vec<_>>(), [false, false, true]);
        assert!(row(&p, 1).is_empty() && !row(&p, 0).is_empty());
        f.tick(&mut p, 30.0);
        f.starting(&mut p);
        assert_eq!(row(&p, 0)[0], (0, 16), "played again from the top");
        f.stop(&mut p, None);
        assert!(p.stage.is_empty());
    }
}
