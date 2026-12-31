//! Undo and redo: the project as it was before each edit. A step keeps only what its edit changed and shares the
//! rest with the step before it, so hundreds of steps of a big song take little memory. Each step is named by what
//! changed, for a list to jump in.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Arrangement, Channel, Clip, Kind, Pattern, Project, Strip};

/// Steps kept each way.
const MOST: usize = 500;

/// The project in shared parts.
#[derive(Clone, Debug)]
struct Kept {
    /// Which of the songs opened it is of.
    song: usize,
    /// All that is small, its big lists empty.
    rest: Arc<Project>,
    channels: Arc<[Arc<Channel>]>,
    patterns: Arc<[Arc<Pattern>]>,
    strips: Arc<[Arc<Strip>]>,
    clips: Arc<[Clip]>,
    arrangements: Arc<[Arc<Arrangement>]>,
}

/// Whether two parts are alike: at once when they are one, as steps beside each other mostly share them.
fn same<T: PartialEq + ?Sized>(a: &Arc<T>, b: &Arc<T>) -> bool {
    Arc::ptr_eq(a, b) || **a == **b
}

/// `now` with every item `was` has already shared, whichever place it had; `was` itself when nothing changed.
fn shared<T: Clone + PartialEq>(now: &[T], was: Option<&Arc<[Arc<T>]>>) -> Arc<[Arc<T>]> {
    let Some(was) = was else { return now.iter().cloned().map(Arc::new).collect() };
    if was.len() == now.len() && was.iter().zip(now).all(|(a, b)| **a == *b) {
        return was.clone();
    }
    let keep = |(i, x): (usize, &T)| {
        // In its own place, or one along after something was put in or taken out before it.
        let near = [Some(i), i.checked_sub(1), Some(i + 1)].into_iter().flatten().filter_map(|k| was.get(k));
        near.into_iter().find(|w| ***w == *x).cloned().unwrap_or_else(|| Arc::new(x.clone()))
    };
    now.iter().enumerate().map(keep).collect()
}

/// The project's small parts: all but the lists kept apart, and the launcher's clips, which are no edit.
fn rest_of(p: &Project) -> Project {
    Project {
        name: p.name.clone(),
        about: p.about.clone(),
        markers: p.markers.clone(),
        tracks: p.tracks.clone(),
        mixes: p.mixes.clone(),
        plugins: p.plugins.clone(),
        impulses: p.impulses.clone(),
        tempo: p.tempo.clone(),
        metre: p.metre.clone(),
        zones: p.zones.clone(),
        ties: p.ties.clone(),
        channels: Vec::new(),
        patterns: Vec::new(),
        clips: Vec::new(),
        arrangements: Vec::new(),
        strips: Vec::new(),
        stage: Vec::new(),
        ..*p
    }
}

impl Kept {
    fn new(p: &Project, song: usize, was: Option<&Kept>) -> Self {
        let rest = rest_of(p);
        Kept {
            song,
            rest: was.filter(|w| *w.rest == rest).map_or_else(|| Arc::new(rest), |w| w.rest.clone()),
            channels: shared(&p.channels, was.map(|w| &w.channels)),
            patterns: shared(&p.patterns, was.map(|w| &w.patterns)),
            strips: shared(&p.strips, was.map(|w| &w.strips)),
            clips: was
                .filter(|w| w.clips[..] == p.clips[..])
                .map_or_else(|| p.clips.as_slice().into(), |w| w.clips.clone()),
            arrangements: shared(&p.arrangements, was.map(|w| &w.arrangements)),
        }
    }

    /// Whether it is what `other` is.
    fn same(&self, other: &Kept) -> bool {
        self.song == other.song
            && same(&self.rest, &other.rest)
            && same(&self.channels, &other.channels)
            && same(&self.patterns, &other.patterns)
            && same(&self.strips, &other.strips)
            && same(&self.clips, &other.clips)
            && same(&self.arrangements, &other.arrangements)
    }

    /// Makes `p` this again, the launcher playing on.
    fn restore(&self, p: &mut Project) {
        let all = |x: &Arc<[Arc<Pattern>]>| x.iter().map(|x| (**x).clone()).collect();
        *p = Project {
            channels: self.channels.iter().map(|x| (**x).clone()).collect(),
            patterns: all(&self.patterns),
            strips: self.strips.iter().map(|x| (**x).clone()).collect(),
            clips: self.clips.to_vec(),
            arrangements: self.arrangements.iter().map(|x| (**x).clone()).collect(),
            stage: std::mem::take(&mut p.stage),
            ..(*self.rest).clone()
        };
    }

    /// What the edit from this to `after` was, in a few words.
    fn change(&self, after: &Kept) -> String {
        let (a, b) = (&*self.rest, &*after.rest);
        if self.song != after.song {
            return format!("Opened {}", b.name);
        }
        if !same(&self.channels, &after.channels) {
            return changed(&self.channels, &after.channels, "channel", |c| &c.name, channel_change);
        }
        if !same(&self.patterns, &after.patterns) {
            let names = |c: usize| after.channels.get(c).map_or("", |c| c.name.as_str());
            return changed(
                &self.patterns,
                &after.patterns,
                "pattern",
                |p| &p.name,
                |a, b| pattern_change(a, b, names),
            );
        }
        if !same(&self.strips, &after.strips) {
            return changed(&self.strips, &after.strips, "strip", |s| &s.name, strip_change);
        }
        if a.arrangement != b.arrangement || self.arrangements.len() != after.arrangements.len() {
            return "Arrangement".into();
        }
        if !same(&self.clips, &after.clips) {
            return clips_change(&self.clips, &after.clips);
        }
        let what = [
            (a.bpm != b.bpm || a.tempo != b.tempo, "Tempo"),
            (a.sig != b.sig || a.metre != b.metre, "Time signature"),
            (a.pitch != b.pitch, "Song pitch"),
            (a.swing != b.swing, "Swing"),
            (a.compensate != b.compensate, "Delay compensation"),
            (a.zones != b.zones, "Keyboard zones"),
            (a.ties != b.ties, "Tied controls"),
            (a.plugins != b.plugins, "Plugin sound"),
            (a.markers != b.markers, "Markers"),
            (a.looped != b.looped, "Loop"),
            (a.tracks != b.tracks, "Tracks"),
            (a.root != b.root || a.scale != b.scale, "Scale"),
            (a.mixes != b.mixes, "Kept mixes"),
            (a.name != b.name, "Project name"),
        ];
        what.iter().find(|w| w.0).map_or("Edit", |w| w.1).into()
    }
}

/// An edit to a list of named things: one added or removed, their order, or what `f` finds in the one changed.
fn changed<T: PartialEq>(
    a: &[Arc<T>],
    b: &[Arc<T>],
    what: &str,
    name: impl Fn(&T) -> &str,
    f: impl Fn(&T, &T) -> String,
) -> String {
    let lone = |x: &[Arc<T>], y: &[Arc<T>]| {
        let odd = x.iter().find(|i| !y.iter().any(|j| same(i, j)));
        odd.or(x.last()).map(|i| name(i).to_owned()).unwrap_or_default()
    };
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Less => return format!("Add {}", titled(what, &lone(b, a))),
        std::cmp::Ordering::Greater => return format!("Remove {}", titled(what, &lone(a, b))),
        std::cmp::Ordering::Equal => {}
    }
    let mut odd = a.iter().zip(b).filter(|(x, y)| x != y);
    let Some((x, y)) = odd.next() else { return format!("Edit {what}") };
    if a.iter().any(|i| **i == **y) && b.iter().any(|i| **i == **x) {
        return format!("Move {what}s");
    }
    match odd.count() {
        0 => f(x, y),
        n => format!("Edit {} {what}s", n + 1),
    }
}

/// "channel Lead", but "Pattern 2" for one that says what it is.
fn titled(what: &str, name: &str) -> String {
    if name.to_lowercase().starts_with(what) { name.to_owned() } else { format!("{what} {name}") }
}

fn channel_change(a: &Channel, b: &Channel) -> String {
    let what = [
        (a.name != b.name, "renamed"),
        (a.sound != b.sound, "sound"),
        (a.volume != b.volume, "volume"),
        (a.pan != b.pan, "pan"),
        (a.pitch != b.pitch, "pitch"),
        (a.mute != b.mute, "mute"),
        (a.solo != b.solo, "solo"),
        (a.strip != b.strip, "routing"),
        (a.knobs != b.knobs, "knob"),
        (a.play != b.play, "playing"),
        (a.layers != b.layers, "layers"),
    ];
    format!("{} {}", b.name, what.iter().find(|w| w.0).map_or("look", |w| w.1))
}

fn pattern_change<'a>(a: &Pattern, b: &Pattern, channel: impl Fn(usize) -> &'a str) -> String {
    let row = |i: usize| {
        (a.steps.get(i) != b.steps.get(i) || a.hits.get(i) != b.hits.get(i), a.notes.get(i) != b.notes.get(i))
    };
    let rows: Vec<(usize, bool, bool)> =
        (0..b.steps.len()).map(|i| (i, row(i).0, row(i).1)).filter(|r| r.1 || r.2).collect();
    match rows[..] {
        _ if a.len != b.len => format!("{} length", b.name),
        [(c, steps, _)] => format!("{} {}, {}", channel(c), if steps { "steps" } else { "notes" }, b.name),
        [] if a.name != b.name => format!("Rename {}", b.name),
        [] if a.loops != b.loops => format!("{} loop lengths", b.name),
        _ => format!("Edit {}", b.name),
    }
}

fn strip_change(a: &Strip, b: &Strip) -> String {
    let what = [
        (a.name != b.name, "renamed"),
        (a.volume != b.volume, "volume"),
        (a.pan != b.pan, "pan"),
        (a.mute != b.mute, "mute"),
        (a.solo != b.solo, "solo"),
        (a.inserts != b.inserts, "effects"),
        (a.sends != b.sends || a.output != b.output, "routing"),
        (a.width != b.width || a.flip != b.flip || a.swap != b.swap, "stereo"),
        (a.trim != b.trim, "trim"),
        (a.delay != b.delay, "delay"),
        (a.group != b.group, "group"),
        (a.followers != b.followers, "followers"),
    ];
    format!("{} {}", b.name, what.iter().find(|w| w.0).map_or("look", |w| w.1))
}

fn clips_change(a: &[Clip], b: &[Clip]) -> String {
    let name = |c: &Clip| match c.kind {
        Kind::Pattern(_) => "clip",
        Kind::Audio(_) => "audio clip",
        Kind::Automation { .. } => "automation clip",
        Kind::Cue(_) => "cue",
    };
    let count = |n: usize, c: Option<&Clip>| match (n, c) {
        (1, Some(c)) => name(c).to_owned(),
        _ => format!("{n} clips"),
    };
    if b.len() > a.len() {
        return format!("Add {}", count(b.len() - a.len(), b.last()));
    }
    if a.len() > b.len() {
        let gone = a.iter().zip(b).find(|(x, y)| x != y).map_or(a.last(), |(x, _)| Some(x));
        return format!("Remove {}", count(a.len() - b.len(), gone));
    }
    let odd: Vec<(&Clip, &Clip)> = a.iter().zip(b).filter(|(x, y)| x != y).collect();
    let placed = |c: &Clip| (c.track, c.at, c.fine.0);
    let long = |c: &Clip| (c.len, c.fine.1, c.offset, c.fine.2);
    let verb = match () {
        () if odd.iter().any(|(x, y)| long(x) != long(y)) => "Resize",
        () if odd.iter().any(|(x, y)| placed(x) != placed(y)) => "Move",
        () => "Edit",
    };
    format!("{verb} {}", count(odd.len(), odd.first().map(|o| o.1)))
}

/// The project and the steps back and forward from it.
#[derive(Debug, Default)]
pub struct History {
    back: Vec<Kept>,
    ahead: Vec<Kept>,
    /// When each edit was made: those that stand, then those undone from the first.
    made: Vec<Instant>,
    /// Which song is open, by a number of its own for each opened: going back over the opening of one changes it.
    pub song: usize,
    /// Counts every change here, for a list drawn from it to know when it is old.
    pub stamp: u64,
    /// The last number given to one.
    newest: usize,
}

impl History {
    /// Another song takes this one's place, kept as the step back from it.
    pub fn another(&mut self) {
        self.newest += 1;
        self.song = self.newest;
    }

    /// The project as it is now, of the song open.
    fn kept(&self, now: &Project, was: Option<&Kept>) -> Kept {
        Kept::new(now, self.song, was)
    }

    /// Keeps `before` as the step back from an edit about to be made.
    pub fn keep(&mut self, before: &Project) {
        self.stamp += 1;
        let last = self.back.last();
        let kept = self.kept(before, last);
        // The same song opened again is another one: its first step is its own.
        if last.is_none_or(|l| l.song != kept.song || !l.same(&kept)) {
            self.back.push(kept);
            if self.back.len() > MOST {
                self.back.remove(0);
                self.made.remove(0);
            }
        }
        self.ahead.clear();
        // The edit about to be made is the last there is.
        self.made.truncate(self.back.len() - 1);
        self.made.push(crate::clock::now());
    }

    /// Back over the last edit; false when there is none. Kept steps that changed nothing are passed over.
    pub fn undo(&mut self, now: &mut Project) -> bool {
        self.stamp += 1;
        let here = self.kept(now, self.back.last());
        while let Some(k) = self.back.pop() {
            if !k.same(&here) {
                k.restore(now);
                self.song = k.song;
                self.ahead.push(here);
                return true;
            }
            self.made.remove(self.back.len());
        }
        false
    }

    /// Back over the edit just begun, which may have changed nothing so far: never over the one before it.
    pub fn take_back(&mut self, now: &mut Project) {
        let here = self.here(now);
        if self.back.last().is_some_and(|k| k.same(&here)) {
            self.back.pop();
            self.made.truncate(self.back.len());
            self.stamp += 1;
        } else {
            self.undo(now);
        }
    }

    pub fn redo(&mut self, now: &mut Project) -> bool {
        let Some(k) = self.ahead.pop() else { return false };
        self.stamp += 1;
        let here = self.kept(now, Some(&k));
        k.restore(now);
        self.song = k.song;
        self.back.push(here);
        true
    }

    /// The project as it is, sharing with a step beside it.
    fn here(&self, now: &Project) -> Kept {
        self.kept(now, self.back.last().or(self.ahead.last()))
    }

    /// How many edits can be undone, and done again.
    pub fn depth(&self) -> (usize, usize) {
        (self.back.len(), self.ahead.len())
    }

    /// Every edit, oldest first, in a few words each, and how many of them stand: the rest are undone.
    pub fn list(&self, now: &Project) -> (Vec<String>, usize) {
        let here = self.here(now);
        let states: Vec<&Kept> = self.back.iter().chain([&here]).chain(self.ahead.iter().rev()).collect();
        let named = |w: &[&Kept]| if w[0].same(w[1]) { String::from("No change") } else { w[0].change(w[1]) };
        (states.windows(2).map(named).collect(), self.back.len())
    }

    /// How long ago edit `i` of [`History::list`] was made.
    pub fn since(&self, i: usize) -> Duration {
        self.made.get(i).map(|t| crate::clock::elapsed(*t)).unwrap_or_default()
    }

    /// Goes to where the first `n` edits of [`History::list`] stand; false when it is there.
    pub fn jump(&mut self, n: usize, now: &mut Project) -> bool {
        let n = n.min(self.back.len() + self.ahead.len());
        if n == self.back.len() {
            return false;
        }
        self.stamp += 1;
        // One state at a time from one pile to the other, the project itself read only at the end.
        let mut here = self.here(now);
        while self.back.len() > n {
            let Some(k) = self.back.pop() else { break };
            self.ahead.push(std::mem::replace(&mut here, k));
        }
        while self.back.len() < n {
            let Some(k) = self.ahead.pop() else { break };
            self.back.push(std::mem::replace(&mut here, k));
        }
        here.restore(now);
        self.song = here.song;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Insert, Note, Sound};
    use super::*;

    #[test]
    fn an_edit_begun_is_taken_back_and_never_the_one_before_it() {
        let (mut p, mut h) = (Project::default(), History::default());
        h.keep(&p);
        (p.bpm, h.song) = (140.0, 1);
        h.keep(&p);
        h.take_back(&mut p);
        assert_eq!((p.bpm, h.song, h.list(&p).1, h.made.len()), (140.0, 1, 1, 1), "it changed nothing yet");
        h.keep(&p);
        p.bpm = 150.0;
        h.take_back(&mut p);
        assert_eq!((p.bpm, h.song), (140.0, 1));
    }

    #[test]
    fn a_song_opened_again_as_it_was_is_not_the_one_before_it_after_an_undo() {
        let (mut h, mut p) = (History::default(), Project::default());
        h.keep(&p);
        h.another();
        let open = h.song;
        h.keep(&p);
        p.bpm = 99.0;
        assert!(h.undo(&mut p));
        assert_eq!((h.song, p.bpm), (open, Project::default().bpm));
        assert!(h.undo(&mut p) && h.song != open, "the one before it is saved to its own file, alike as they are");
        assert!(!h.undo(&mut p));
    }

    #[test]
    fn undo_and_redo_walk_the_edits() {
        let (mut p, mut h) = (Project::default(), History::default());
        h.keep(&p);
        p.bpm = 140.0;
        h.keep(&p);
        p.add_pattern();
        assert!(h.undo(&mut p) && p.patterns.len() == 1 && p.bpm == 140.0);
        assert!(h.undo(&mut p) && p.bpm == 124.0);
        assert!(!h.undo(&mut p));
        assert!(h.redo(&mut p) && p.bpm == 140.0);
        h.keep(&p);
        p.bpm = 90.0;
        assert!(!h.redo(&mut p), "an edit drops the steps ahead");
    }

    #[test]
    fn every_edit_keeps_when_it_was_made() {
        let (mut p, mut h) = (Project::default(), History::default());
        for n in 0..MOST + 5 {
            h.keep(&p);
            p.bpm = 60.0 + n as f32 * 0.1;
        }
        assert_eq!((h.made.len(), h.back.len()), (MOST, MOST));
        h.made[2] -= Duration::from_secs(600);
        assert!(h.since(2) >= Duration::from_secs(600) && h.since(1) < Duration::from_secs(600));
        // It stays with its edit undone and done again; a new edit drops those ahead, and one of nothing is let go.
        h.jump(1, &mut p);
        assert!(h.since(2) >= Duration::from_secs(600));
        h.jump(4, &mut p);
        h.keep(&p);
        assert!(h.undo(&mut p) && h.made.len() == h.back.len() + h.ahead.len());
        assert!(h.since(2) >= Duration::from_secs(600));
        h.keep(&p);
        assert_eq!(h.made.len(), h.back.len());
    }

    #[test]
    fn a_step_that_changed_nothing_is_passed_over() {
        let (mut p, mut h) = (Project::default(), History::default());
        h.keep(&p);
        p.bpm = 140.0;
        h.keep(&p);
        assert!(h.undo(&mut p));
        assert_eq!(p.bpm, 124.0);
    }

    #[test]
    fn every_kind_of_edit_comes_back_whole_and_is_named() {
        type Edit = (&'static str, fn(&mut Project));
        let edits: [Edit; 12] = [
            ("Kick steps, Pattern 1", |p| p.patterns[0].steps[0][1] = 90),
            ("Bass notes, Pattern 1", |p| p.patterns[0].notes[4].push(Note::new(0, 24, 40, 90))),
            ("Add channel Lead", |p| _ = p.add_channel("Lead", Sound::Preset(2))),
            ("Bass volume", |p| p.channels[4].volume = 0.2),
            ("Drums effects", |p| p.strips[1].inserts[0] = Insert::new(2)),
            ("Tempo", |p| p.tempo.push((16, 90.0))),
            ("Add clip", |p| p.clips.push(Clip::new(1, 16, 16, Kind::Pattern(0)))),
            ("Move clip", |p| p.clips[1].at = 32),
            ("Resize clip", |p| p.clips[1].len = 8),
            ("Arrangement", |p| _ = p.add_arrangement()),
            ("Remove channel Snare", |p| p.remove_channel(1)),
            ("Markers", |p| p.toggle_marker(16)),
        ];
        let (mut p, mut h) = (Project::default(), History::default());
        let mut states = vec![p.clone()];
        for (_, f) in edits {
            h.keep(&p);
            f(&mut p);
            states.push(p.clone());
        }
        let (names, at) = h.list(&p);
        assert_eq!((names, at), (edits.iter().map(|e| e.0.to_owned()).collect(), edits.len()));
        for want in states.iter().rev().skip(1) {
            assert!(h.undo(&mut p));
            assert_eq!(&p, want);
        }
        assert!(h.jump(7, &mut p));
        assert_eq!((&p, h.list(&p).1), (&states[7], 7));
        assert!(h.jump(0, &mut p) && h.list(&p).0[0] == edits[0].0, "named the same with every edit undone");
        assert!(h.jump(2, &mut p) && p == states[2] && h.jump(99, &mut p) && p == states[12]);
        for n in 0..=12 {
            h.jump(n, &mut p);
            let names = h.list(&p).0;
            assert!(names.iter().zip(&edits).all(|(a, b)| a == b.0), "at {n}: {names:?}");
        }
    }

    #[test]
    fn a_step_shares_what_its_edit_left_alone() {
        let (mut p, mut h) = (Project::default(), History::default());
        for _ in 0..50 {
            p.add_pattern();
        }
        h.keep(&p);
        p.patterns[7].steps[0][3] = 80;
        h.keep(&p);
        let (a, b) = (&h.back[0], &h.back[1]);
        let own = a.patterns.iter().zip(b.patterns.iter()).filter(|(x, y)| !Arc::ptr_eq(x, y)).count();
        assert_eq!(own, 1, "only the pattern edited is kept again");
        assert!(Arc::ptr_eq(&a.channels, &b.channels) && Arc::ptr_eq(&a.clips, &b.clips));
    }

    #[test]
    fn it_knows_which_song_undo_came_to() {
        let (mut p, mut h) = (Project::default(), History::default());
        let first = h.song;
        h.keep(&p);
        p.bpm = 99.0;
        h.keep(&p);
        h.another();
        p = Project { bpm: 140.0, ..Project::default() };
        let second = h.song;
        h.keep(&p);
        p.bpm = 141.0;
        assert!(h.undo(&mut p) && first != second && h.song == second);
        assert!(h.undo(&mut p) && p.bpm == 99.0 && h.song == first);
        assert!(h.redo(&mut p) && h.song == second);
        assert!(h.jump(0, &mut p) && h.song == first);
        // One just like the song it takes the place of is another all the same.
        let (mut p, mut h) = (Project::default(), History::default());
        h.keep(&p);
        h.another();
        let second = h.song;
        h.keep(&p);
        p.bpm = 90.0;
        assert!(h.undo(&mut p) && h.song == second);
    }

    #[test]
    fn undoing_leaves_the_launcher_playing() {
        let (mut p, mut h) = (Project::default(), History::default());
        h.keep(&p);
        p.bpm = 99.0;
        p.stage.push(Clip::new(0, 0, 16, Kind::Pattern(0)));
        assert!(h.undo(&mut p) && p.stage.len() == 1);
    }
}
