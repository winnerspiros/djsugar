//! Playbacks: cue stacks run on executors with a master fader and a priority, merged highest
//! intensity first and latest otherwise; chases on the beat, cues on song time, submasters on top.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{CueStack, Follow};
use crate::programmer::preset::Presets;
use crate::programmer::{Attribute, Programmer, Values, resolve};

/// How an executor runs its stack.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    /// Go, back and follows step through the cues.
    Stack,
    /// One cue every `beats` on the beat grid, the first `crossfade` share of each step fading.
    Chase { beats: f64, crossfade: f32 },
}

/// Where a running stack is.
#[derive(Debug, Clone, PartialEq)]
struct Run {
    cue: usize,
    started: f64,
    /// What the stack showed when this cue went, faded from.
    from: BTreeMap<usize, Values>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Executor {
    pub stack: CueStack,
    /// Higher overrides lower outright, intensity included.
    pub priority: i32,
    pub master: f32,
    pub mode: Mode,
    #[serde(skip)]
    run: Option<Run>,
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Part way from one look to the next; fixtures in only one fade their intensity from or to dark.
fn blend(from: &BTreeMap<usize, Values>, to: &BTreeMap<usize, Values>, p: f32) -> BTreeMap<usize, Values> {
    let fixtures: BTreeSet<usize> = from.keys().chain(to.keys()).copied().collect();
    let mut out = BTreeMap::new();
    for f in fixtures {
        let (a, b) = (from.get(&f), to.get(&f));
        let attrs: BTreeSet<Attribute> = a.into_iter().chain(b).flat_map(|v| v.keys().copied()).collect();
        let mut v = Values::new();
        for attr in attrs {
            let dark = (attr == Attribute::Dimmer).then_some(0.0);
            let (sa, eb) = (a.and_then(|x| x.get(&attr)).copied(), b.and_then(|x| x.get(&attr)).copied());
            if let (Some(s), Some(e)) = (sa.or(dark).or(eb), eb.or(dark).or(sa)) {
                v.insert(attr, if attr.snaps() { e } else { lerp(s, e, p) });
            }
        }
        out.insert(f, v);
    }
    out
}

impl Executor {
    pub fn new(stack: CueStack) -> Self {
        Self { stack, priority: 0, master: 1.0, mode: Mode::Stack, run: None }
    }

    pub fn current(&self) -> Option<usize> {
        self.run.as_ref().map(|r| r.cue)
    }

    /// When the running cue went, which decides who wins between equal priorities.
    pub fn started(&self) -> Option<f64> {
        self.run.as_ref().map(|r| r.started)
    }

    pub fn goto(&mut self, cue: usize, now: f64, presets: &Presets) {
        if cue >= self.stack.cues.len() {
            return;
        }
        let from = if self.run.is_some() { self.levels(now, presets) } else { BTreeMap::new() };
        self.run = Some(Run { cue, started: now, from });
    }

    /// The next cue; the first when stopped. Stays on the last.
    pub fn go(&mut self, now: f64, presets: &Presets) {
        let next = self.current().map_or(0, |c| c + 1);
        self.goto(next, now, presets);
    }

    pub fn back(&mut self, now: f64, presets: &Presets) {
        if let Some(c) = self.current() {
            self.goto(c.saturating_sub(1), now, presets);
        }
    }

    pub fn release(&mut self) {
        self.run = None;
    }

    /// Fires follows that are due; call every frame.
    pub fn tick(&mut self, now: f64, presets: &Presets) {
        for _ in 0..self.stack.cues.len() {
            let Some(r) = &self.run else { return };
            let c = &self.stack.cues[r.cue];
            let due = match c.follow {
                Some(Follow::Wait(s)) => r.started + f64::from(s),
                Some(Follow::Done) => r.started + f64::from(c.timing.total()),
                None => return,
            };
            let next = r.cue + 1;
            if now < due || next >= self.stack.cues.len() {
                return;
            }
            self.goto(next, due, presets);
        }
    }

    /// Follows the song: the last cue whose time has passed runs, none before the first.
    pub fn timecode(&mut self, song: f64, now: f64, presets: &Presets) {
        let at = self.stack.cues.iter().rposition(|c| c.timecode.is_some_and(|t| t <= song));
        match at {
            Some(i) if self.current() != Some(i) => self.goto(i, now, presets),
            None if self.stack.cues.iter().any(|c| c.timecode.is_some()) => self.release(),
            _ => {}
        }
    }

    /// The stack's levels at `now`, fades and delays applied, before effects and the master.
    fn levels(&self, now: f64, presets: &Presets) -> BTreeMap<usize, Values> {
        let Some(r) = &self.run else { return BTreeMap::new() };
        let cue = &self.stack.cues[r.cue];
        let target = resolve(&self.stack.state(r.cue), presets);
        let t = (now - r.started) as f32;
        let done = t >= cue.timing.total();
        let mut out = BTreeMap::new();
        let fixtures: BTreeSet<usize> = target.keys().chain(r.from.keys()).copied().collect();
        for f in fixtures {
            let (to, from) = (target.get(&f), r.from.get(&f));
            let attrs: BTreeSet<Attribute> = to.into_iter().chain(from).flat_map(|v| v.keys().copied()).collect();
            let mut v = Values::new();
            for a in attrs {
                let (fade, delay) = cue.timing.of(a);
                let p = if t < delay {
                    0.0
                } else if fade <= 0.0 {
                    1.0
                } else {
                    ((t - delay) / fade).min(1.0)
                };
                let start = from.and_then(|x| x.get(&a)).copied();
                let end = to.and_then(|x| x.get(&a)).copied();
                let dark = (a == Attribute::Dimmer).then_some(0.0);
                let level = match (start.or(dark), end.or(dark)) {
                    (Some(s), Some(e)) if a.snaps() => Some(if t >= delay { e } else { s }),
                    (Some(s), Some(e)) => Some(lerp(s, e, p)),
                    (None, e) => e,
                    (s, None) => s.filter(|_| !done),
                };
                if let Some(l) = level {
                    v.insert(a, l);
                }
            }
            out.insert(f, v);
        }
        out
    }

    fn chase(&self, beat: f64, presets: &Presets, beats: f64, crossfade: f32) -> BTreeMap<usize, Values> {
        let n = self.stack.cues.len();
        if n == 0 || self.run.is_none() || beats <= 0.0 {
            return BTreeMap::new();
        }
        let steps = beat / beats;
        let step = steps.floor().rem_euclid(n as f64) as usize;
        let frac = steps.rem_euclid(1.0) as f32;
        let own = |i: usize| resolve(&self.stack.cues[i].values, presets);
        let now = own(step);
        if crossfade > 0.0 && frac < crossfade {
            return blend(&own((step + n - 1) % n), &now, frac / crossfade);
        }
        now
    }

    /// What the executor puts out at `now` and `beat`: levels, effects, then its master on intensity.
    pub fn output(&self, now: f64, beat: f64, presets: &Presets) -> BTreeMap<usize, Values> {
        let mut out = match self.mode {
            Mode::Stack => self.levels(now, presets),
            Mode::Chase { beats, crossfade } => self.chase(beat, presets, beats, crossfade),
        };
        if let (Mode::Stack, Some(r)) = (self.mode, &self.run) {
            for e in self.stack.effects(r.cue) {
                e.apply(&mut out, beat);
            }
        }
        for v in out.values_mut() {
            if let Some(d) = v.get_mut(&Attribute::Dimmer) {
                *d *= self.master.clamp(0.0, 1.0);
            }
        }
        out
    }
}

/// A fader that limits the intensity of some fixtures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Submaster {
    pub name: String,
    pub fixtures: Vec<usize>,
    pub level: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Playbacks {
    pub executors: Vec<Executor>,
    pub submasters: Vec<Submaster>,
    pub grand_master: f32,
    pub blackout: bool,
}

impl Default for Playbacks {
    fn default() -> Self {
        Self { executors: Vec::new(), submasters: Vec::new(), grand_master: 1.0, blackout: false }
    }
}

impl Playbacks {
    pub fn tick(&mut self, now: f64, presets: &Presets) {
        for e in &mut self.executors {
            e.tick(now, presets);
        }
    }

    /// Runs every executor with song times to the song position.
    pub fn timecode(&mut self, song: f64, now: f64, presets: &Presets) {
        for e in &mut self.executors {
            e.timecode(song, now, presets);
        }
    }

    /// The merged look: per fixture, the highest priority holding a value wins; among equals
    /// intensity goes to the highest and the rest to the latest cue. The programmer sits on top.
    pub fn output(&self, now: f64, beat: f64, presets: &Presets, programmer: &Programmer) -> BTreeMap<usize, Values> {
        let mut runs: Vec<(i32, f64, BTreeMap<usize, Values>)> = self
            .executors
            .iter()
            .filter_map(|e| Some((e.priority, e.started()?, e.output(now, beat, presets))))
            .collect();
        runs.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut out: BTreeMap<usize, Values> = BTreeMap::new();
        let mut owner: BTreeMap<(usize, Attribute), i32> = BTreeMap::new();
        for (priority, _, levels) in runs {
            for (f, v) in levels {
                let to = out.entry(f).or_default();
                for (a, l) in v {
                    let was = owner.insert((f, a), priority);
                    let held = to.get(&a).copied().filter(|_| was == Some(priority));
                    let l = match held {
                        Some(h) if a == Attribute::Dimmer => h.max(l),
                        _ => l,
                    };
                    to.insert(a, l);
                }
            }
        }
        for (f, v) in programmer.output(presets, beat) {
            out.entry(f).or_default().extend(v);
        }
        for s in &self.submasters {
            for f in &s.fixtures {
                if let Some(d) = out.get_mut(f).and_then(|v| v.get_mut(&Attribute::Dimmer)) {
                    *d *= s.level.clamp(0.0, 1.0);
                }
            }
        }
        let gm = if self.blackout { 0.0 } else { self.grand_master.clamp(0.0, 1.0) };
        for v in out.values_mut() {
            if let Some(d) = v.get_mut(&Attribute::Dimmer) {
                *d *= gm;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cues::tests::cue;
    use crate::cues::{Cue, Timing};
    use crate::programmer::Value;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn stack(cues: Vec<Cue>) -> CueStack {
        CueStack { cues, ..CueStack::default() }
    }

    fn dim(out: &BTreeMap<usize, Values>, f: usize) -> f32 {
        out.get(&f).and_then(|v| v.get(&Attribute::Dimmer)).copied().unwrap_or(0.0)
    }

    #[test]
    fn cues_fade_with_family_delays_and_snap_slots() {
        let p = Presets::default();
        let mut c2 = cue(2.0, 0, &[(Attribute::Dimmer, 0.0), (Attribute::Red, 0.0), (Attribute::Gobo, 2.0)]);
        c2.timing = Timing { fade: 2.0, delay: 0.0, families: [(crate::programmer::Family::Color, (1.0, 1.0))].into() };
        let mut x = Executor::new(stack(vec![cue(1.0, 0, &[(Attribute::Dimmer, 1.0), (Attribute::Red, 1.0)]), c2]));
        x.go(0.0, &p);
        assert_eq!(dim(&x.output(0.0, 0.0, &p), 0), 1.0);
        x.go(10.0, &p);
        let at = |t| x.output(t, 0.0, &p)[&0].clone();
        assert!(close(at(11.0)[&Attribute::Dimmer], 0.5));
        assert!(close(at(10.5)[&Attribute::Red], 1.0) && close(at(11.5)[&Attribute::Red], 0.5));
        assert_eq!(at(10.0)[&Attribute::Gobo], 2.0);
        x.back(20.0, &p);
        assert_eq!(x.current(), Some(0));
        x.master = 0.5;
        assert!(close(dim(&x.output(30.0, 0.0, &p), 0), 0.5));
    }

    #[test]
    fn fixtures_leaving_fade_out_and_new_ones_fade_in() {
        let p = Presets::default();
        let mut c2 = cue(2.0, 1, &[(Attribute::Dimmer, 1.0), (Attribute::Pan, 0.3)]);
        c2.block = true;
        c2.timing.fade = 1.0;
        let mut x = Executor::new(stack(vec![cue(1.0, 0, &[(Attribute::Dimmer, 1.0), (Attribute::Tilt, 0.1)]), c2]));
        x.go(0.0, &p);
        x.go(5.0, &p);
        let half = x.output(5.5, 0.0, &p);
        assert!(close(dim(&half, 0), 0.5) && close(dim(&half, 1), 0.5));
        assert_eq!(half[&1][&Attribute::Pan], 0.3);
        assert_eq!(half[&0][&Attribute::Tilt], 0.1);
        let end = x.output(6.0, 0.0, &p);
        assert!(!end[&0].contains_key(&Attribute::Tilt) && dim(&end, 0) == 0.0);
    }

    #[test]
    fn follows_chain_and_stop_on_the_last_cue() {
        let p = Presets::default();
        let mut a = cue(1.0, 0, &[(Attribute::Dimmer, 1.0)]);
        a.follow = Some(Follow::Wait(2.0));
        let mut b = cue(2.0, 0, &[(Attribute::Dimmer, 0.5)]);
        b.follow = Some(Follow::Done);
        b.timing.fade = 1.0;
        let mut c = cue(3.0, 0, &[(Attribute::Dimmer, 0.2)]);
        c.follow = Some(Follow::Wait(0.0));
        let mut x = Executor::new(stack(vec![a, b, c]));
        x.go(0.0, &p);
        x.tick(1.0, &p);
        assert_eq!(x.current(), Some(0));
        x.tick(3.5, &p);
        assert_eq!((x.current(), x.started()), (Some(2), Some(3.0)));
        x.tick(9.0, &p);
        assert_eq!(x.current(), Some(2));
    }

    #[test]
    fn chases_step_on_the_beat_and_crossfade() {
        let p = Presets::default();
        let cues = (0..3).map(|i| cue(f64::from(i), i as usize, &[(Attribute::Dimmer, 1.0)])).collect();
        let mut x = Executor::new(stack(cues));
        x.mode = Mode::Chase { beats: 1.0, crossfade: 0.5 };
        assert!(x.output(0.0, 0.0, &p).is_empty());
        x.go(0.0, &p);
        let o = x.output(0.0, 1.75, &p);
        assert_eq!((dim(&o, 0), dim(&o, 1)), (0.0, 1.0));
        let o = x.output(0.0, 3.25, &p);
        assert!(close(dim(&o, 0), 0.5) && close(dim(&o, 2), 0.5));
    }

    #[test]
    fn song_time_picks_the_cue_and_seeking_back_releases() {
        let p = Presets::default();
        let mut cues: Vec<_> = (0..3).map(|i| cue(f64::from(i), 0, &[(Attribute::Dimmer, 0.3)])).collect();
        for (i, c) in cues.iter_mut().enumerate() {
            c.timecode = Some(10.0 * (i + 1) as f64);
        }
        let mut x = Executor::new(stack(cues));
        x.timecode(25.0, 1.0, &p);
        assert_eq!(x.current(), Some(1));
        x.timecode(26.0, 2.0, &p);
        assert_eq!(x.started(), Some(1.0));
        x.timecode(5.0, 3.0, &p);
        assert_eq!(x.current(), None);
    }

    #[test]
    fn intensity_is_highest_takes_precedence_others_latest_and_priority_overrides() {
        let p = Presets::default();
        let one = |d, pan| cue(1.0, 0, &[(Attribute::Dimmer, d), (Attribute::Pan, pan)]);
        let executors = vec![Executor::new(stack(vec![one(0.8, 0.1)])), Executor::new(stack(vec![one(0.4, 0.9)]))];
        let mut pb = Playbacks { executors, ..Playbacks::default() };
        pb.executors[0].go(1.0, &p);
        pb.executors[1].go(0.0, &p);
        let mut prog = Programmer::default();
        let o = pb.output(5.0, 0.0, &p, &prog);
        assert_eq!((dim(&o, 0), o[&0][&Attribute::Pan]), (0.8, 0.1));
        pb.executors[1].priority = 1;
        let o = pb.output(5.0, 0.0, &p, &prog);
        assert_eq!((dim(&o, 0), o[&0][&Attribute::Pan]), (0.4, 0.9));
        pb.submasters.push(Submaster { name: "front".into(), fixtures: vec![0], level: 0.5 });
        pb.grand_master = 0.5;
        prog.selection.order = vec![0];
        prog.set(Attribute::Dimmer, Value::Level(1.0));
        assert!(close(dim(&pb.output(5.0, 0.0, &p, &prog), 0), 0.25));
        pb.blackout = true;
        assert_eq!(dim(&pb.output(5.0, 0.0, &p, &prog), 0), 0.0);
    }
}
