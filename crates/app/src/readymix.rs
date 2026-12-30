//! A ready mix from Prepare played on the decks as it was made: its loads, starts, tempos and control lanes at
//! their bars, with Automix and Flow planning nothing meanwhile. A hand on a control takes that control over.
//! A rendered mix with its cue sheet beside it shows the song playing at the time.

use std::collections::HashSet;
use std::path::Path;

use djsugar_engine::automation::{LaneClock, Points};
use sugar_engine::Command;

use crate::prepare::mix::live::{self, DECKS, Do, Step};
use crate::prepare::mix::{Clip, Mix};
use crate::state::{State, Target, entry_key};

/// How far ahead of its first point a lane goes to the engine, in bars.
const LEAD: f64 = 0.25;
/// The longest step the mix's clock takes in one frame, in seconds: a stalled frame is no jump in the mix.
const MOST_STEP: f64 = 0.25;

/// A ready mix under way.
#[derive(Debug)]
pub struct Run {
    pub name: String,
    mix: Mix,
    steps: Vec<Step>,
    next: usize,
    /// Mix seconds heard; held while a deck due to start is still loading.
    secs: f64,
    /// The controls a hand took, and the decks taken whole or for their tempo.
    taken: HashSet<(String, String)>,
    decks: [bool; DECKS],
    tempos: [bool; DECKS],
    /// The collection's song each deck was given, and the second of it to cue once loaded.
    song: [Option<usize>; DECKS],
    cue: [Option<f64>; DECKS],
    bpm: [Option<f64>; DECKS],
    /// The rate last sent each deck for that tempo.
    rated: [Option<f64>; DECKS],
    /// The bars songs start at, and the songs' titles in that order.
    starts: Vec<f64>,
    titles: Vec<String>,
    /// Automix was on when the mix began: it goes on after the mix's last song.
    resume: bool,
    /// When the State last moved the clock on.
    last: Option<std::time::Instant>,
}

/// What a ready mix's steps need of the decks, for the State to do.
#[derive(Debug, PartialEq)]
pub enum Act {
    Load(usize, usize),
    Play(usize, bool),
    KeyLock(usize, bool),
    Seek(usize, f64),
    Set(String, String, f64),
    Lane(String, String, Box<Points>),
}

impl Run {
    pub fn new(mix: Mix, resume: bool) -> (Self, Vec<String>) {
        let (steps, left) = live::plan(&mix, &crate::prepare::mix::check::Kept);
        let mut loads: Vec<(f64, String)> = Vec::new();
        for s in &steps {
            if let Do::Load { title, .. } = &s.what {
                loads.push((s.bar, title.clone()));
            }
        }
        let starts = steps.iter().filter(|s| s.what == Do::Start).map(|s| s.bar).collect();
        let run = Run {
            name: mix.name.clone(),
            mix,
            steps,
            next: 0,
            secs: 0.0,
            taken: HashSet::new(),
            decks: [false; DECKS],
            tempos: [false; DECKS],
            song: [None; DECKS],
            cue: [None; DECKS],
            bpm: [None; DECKS],
            rated: [None; DECKS],
            starts,
            titles: loads.into_iter().map(|l| l.1).collect(),
            resume,
            last: None,
        };
        (run, left)
    }

    /// The mix bar now heard.
    pub fn bar(&self) -> f64 {
        self.mix.bar_at(self.secs)
    }

    /// Song n of m playing, its title, and the bars to the next song's start.
    pub fn progress(&self) -> (usize, usize, Option<&str>, Option<f64>) {
        let bar = self.bar();
        let n = self.steps[..self.next].iter().filter(|s| s.what == Do::Start).count();
        let title = n.checked_sub(1).and_then(|k| self.titles.get(k)).map(String::as_str);
        (n, self.starts.len(), title, self.starts.iter().find(|&&b| b > bar).map(|b| b - bar))
    }

    /// The Automix button's words while the mix runs.
    pub fn label(&self) -> String {
        let (n, m, _, join) = self.progress();
        let join = join.map_or(String::new(), |b| format!(" · next in {:.0} bars", b.ceil()));
        format!("Mix {}: {n}/{m}{join}", self.name)
    }

    /// The control under a hand is the DJ's from now on: its lane and the mix's later moves of it.
    pub fn hand(&mut self, group: &str, item: &str) {
        self.taken.insert((group.into(), item.into()));
    }

    /// The steps due by `bar` and not taken, from the next not yet done; a start waits for its deck's song.
    fn due(&mut self, bar: f64, ready: impl Fn(usize) -> bool) -> Vec<Step> {
        let mut out = Vec::new();
        while let Some(s) = self.steps.get(self.next) {
            let soon = if matches!(s.what, Do::Lane { .. }) { s.bar - LEAD } else { s.bar };
            if soon > bar {
                break;
            }
            if s.what == Do::Start && s.deck.is_some_and(|d| !self.decks[d] && !ready(d)) {
                break;
            }
            self.next += 1;
            let mine = s.deck.is_some_and(|d| self.decks[d] || (self.tempos[d] && matches!(s.what, Do::Tempo(_))));
            let held = match &s.what {
                Do::Set { group, item, .. } | Do::Lane { group, item, .. } => {
                    self.taken.contains(&(group.clone(), item.clone()))
                }
                _ => false,
            };
            if !mine && !held {
                out.push(s.clone());
            }
        }
        out
    }

    /// Moves the clock on by `dt` seconds unless a start waits, and gives what is due as acts on the decks.
    /// `ready` tells whether a deck's song is loaded and cued; `find` the collection's song for a path.
    pub fn step(&mut self, dt: f64, ready: impl Fn(usize) -> bool, find: impl Fn(&str) -> Option<usize>) -> Vec<Act> {
        let waits = self.steps.get(self.next).is_some_and(|s| {
            s.what == Do::Start && s.bar <= self.bar() && s.deck.is_some_and(|d| !self.decks[d] && !ready(d))
        });
        if !waits && self.next > 0 {
            self.secs += dt.clamp(0.0, MOST_STEP);
        }
        let bar = self.bar();
        let mut acts = Vec::new();
        for s in self.due(bar, &ready) {
            let d = s.deck.unwrap_or(0);
            match s.what {
                Do::Load { path, at, key_lock, .. } => {
                    if let Some(i) = find(&path) {
                        self.song[d] = Some(i);
                        self.cue[d] = Some(at);
                        (self.bpm[d], self.rated[d]) = (None, None);
                        acts.push(Act::Load(d, i));
                        acts.push(Act::KeyLock(d, key_lock));
                    }
                }
                Do::Start => acts.push(Act::Play(d, true)),
                Do::Stop => acts.push(Act::Play(d, false)),
                Do::Tempo(bpm) => self.bpm[d] = Some(bpm),
                Do::Seek(at) => acts.push(Act::Seek(d, at)),
                Do::Set { group, item, value } => acts.push(Act::Set(group, item, value)),
                Do::Lane { group, item, points } => {
                    let mut p = Points::new();
                    for (b, v, shape) in points {
                        p.push(((b - bar) * 4.0).max(0.0), v, shape);
                    }
                    acts.push(Act::Lane(group, item, Box::new(p)));
                }
                Do::Sample(_) | Do::Hook(..) => {}
            }
        }
        acts
    }

    /// Whether every step is done.
    pub fn done(&self) -> bool {
        self.next >= self.steps.len()
    }

    /// The second deck `d`'s song is to be cued at, once, as it comes loaded.
    pub fn take_cue(&mut self, d: usize) -> Option<f64> {
        self.cue.get_mut(d)?.take()
    }

    /// Whether deck `d` still waits to be cued.
    pub fn cueing(&self, d: usize) -> bool {
        self.cue.get(d).is_some_and(Option::is_some)
    }

    /// The rate deck `d` is to be sent for the mix's tempo, its song at `own` bpm: none once sent, or the DJ's.
    fn rate(&mut self, d: usize, own: f64) -> Option<f64> {
        let want = self.bpm[d].filter(|_| !self.tempos[d] && own > 0.0).map(|b| b / own - 1.0)?;
        (self.rated[d] != Some(want)).then(|| *self.rated[d].insert(want))
    }

    pub fn song(&self, d: usize) -> Option<usize> {
        self.song.get(d).copied().flatten()
    }
}

/// The mix's songs that are neither in the collection nor on this device.
pub fn missing(mix: &Mix, have: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in mix.lanes.iter().filter(|l| !l.mute).flat_map(|l| &l.clips) {
        if let Clip::Song(s) = c
            && !have(&s.path)
            && !Path::new(&s.path).exists()
            && !out.contains(&s.title)
        {
            out.push(if s.title.is_empty() { s.path.clone() } else { s.title.clone() });
        }
    }
    out
}

/// A rendered mix's songs: each one's start in seconds, title and artist.
pub type Chapters = Vec<(f64, String, String)>;

/// A rendered mix's songs from the cue sheet beside it.
pub fn chapters(file: &Path) -> Chapters {
    let Ok(text) = std::fs::read_to_string(file.with_extension("cue")) else { return Vec::new() };
    let mut out: Vec<(f64, String, String)> = Vec::new();
    let mut track: Option<(String, String)> = None;
    let quoted = |l: &str| l.split_once('"').map(|(_, r)| r.trim_end().trim_end_matches('"').to_string());
    for line in text.lines().map(str::trim) {
        if line.starts_with("TRACK ") {
            track = Some(Default::default());
        } else if let Some(t) = track.as_mut() {
            if line.starts_with("TITLE ") {
                t.0 = quoted(line).unwrap_or_default();
            } else if line.starts_with("PERFORMER ") {
                t.1 = quoted(line).unwrap_or_default();
            } else if let Some(at) = line.strip_prefix("INDEX 01 ") {
                let n: Vec<f64> = at.split(':').filter_map(|x| x.trim().parse().ok()).collect();
                if let [m, s, f] = n[..] {
                    let (title, artist) = track.take().unwrap_or_default();
                    out.push((m * 60.0 + s + f / 75.0, title, artist));
                }
            }
        }
    }
    out
}

/// The song of `list` playing at `seconds`.
pub fn chapter_at(list: &[(f64, String, String)], seconds: f64) -> Option<&(f64, String, String)> {
    list.iter().rev().find(|c| c.0 <= seconds)
}

/// The control under a hand on target `t`, as the mix moves it.
fn control_of(t: Target) -> Option<(String, String)> {
    Some(match t {
        Target::Knob(d, 3) => (djsugar_engine::quick_effect_group(d), "super1".into()),
        Target::Knob(d, k) if k < 3 => (djsugar_engine::eq_group(d), format!("parameter{}", 3 - k)),
        Target::Volume(d) => (djsugar_engine::deck_group(d), "volume".into()),
        Target::Crossfader => ("[Master]".into(), "crossfader".into()),
        _ => return None,
    })
}

impl State {
    /// Plays a ready mix on the decks as it was made, Automix and Flow off meanwhile. Songs not on this device
    /// are named, and the mix's rendered file offered on Automix's list when there is one.
    pub fn play_ready_mix(&mut self, mix: Mix) {
        let gone = missing(&mix, |p| self.entries.iter().any(|e| e.path().is_some_and(|x| x == Path::new(p))));
        if !gone.is_empty() {
            let rendered = self.rendered_of(&mix.name);
            let offer = if let Some(i) = rendered {
                let e = &self.entries[i];
                self.queue.insert(0, (entry_key(e), vec![e.title.to_string(), e.artist.to_string()]));
                self.queue_saved();
                "; its rendered file is first on Automix's list instead"
            } else {
                "; export it to play it as one file"
            };
            self.status = Some(format!("Not on this device: {}{offer}", gone.join(", ")));
            crate::log::note(&format!("the ready mix \"{}\" lacks {} songs", mix.name, gone.len()));
            return;
        }
        let resume = self.auto.is_some();
        if resume {
            self.toggle_auto();
        }
        let (run, left) = Run::new(mix, resume);
        crate::log::note(&format!(
            "the ready mix \"{}\" plays on the decks as made: {} songs",
            run.name,
            run.starts.len()
        ));
        if !left.is_empty() {
            self.status = Some(left.join("; "));
        }
        self.toast = Some((format!("Playing the mix {} on the decks", run.name), crate::clock::now()));
        self.readymix = Some(Box::new(run));
        self.view = crate::state::View::Dj;
    }

    /// The collection's rendered file of the mix `name`: the one whose cue sheet has that title.
    fn rendered_of(&self, name: &str) -> Option<usize> {
        let line = format!("TITLE \"{}\"", name.replace('"', "'"));
        self.entries.iter().position(|e| {
            e.path().is_some_and(|p| std::fs::read_to_string(p.with_extension("cue")).is_ok_and(|t| t.contains(&line)))
        })
    }

    /// Ends the mix where it is: the decks and every control are the DJ's.
    pub fn hand_over_mix(&mut self) {
        if let Some(r) = self.readymix.take() {
            djsugar_engine::automation::clear_lane(None);
            crate::log::note(&format!("the ready mix \"{}\" is handed over at bar {:.0}", r.name, r.bar()));
        }
    }

    /// A hand on a control while the mix runs takes that control over, a play, cue or platter the whole deck,
    /// the tempo fader the deck's tempo.
    pub(crate) fn ready_mix_hand(&mut self, t: Target) {
        let Some(r) = self.readymix.as_mut() else { return };
        match t {
            Target::Play(d) | Target::Cue(d) | Target::Jog(d) if d < DECKS => r.decks[d] = true,
            Target::Rate(d) if d < DECKS => r.tempos[d] = true,
            _ => {
                if let Some((g, i)) = control_of(t) {
                    r.hand(&g, &i);
                }
            }
        }
    }

    /// Each frame: the mix's due steps done on the decks, its songs cued and at its tempo as they load; at its
    /// end Automix goes on if it was on. Rendered mixes show the song playing.
    pub(crate) fn ready_mix_step(&mut self) {
        self.chapter_titles();
        let Some(mut r) = self.readymix.take() else { return };
        let now = crate::clock::now();
        let dt = r.last.replace(now).map_or(0.0, |t| now.duration_since(t).as_secs_f64());
        for d in 0..DECKS {
            let loaded = self.decks[d].loaded.as_ref().filter(|_| !self.decks[d].loading);
            let Some((rate, grid)) = loaded.map(|l| (f64::from(l.rate), l.grid)) else { continue };
            if r.cueing(d)
                && let Some(at) = r.take_cue(d)
            {
                self.send(Command::Seek(d, at * rate));
            }
            if let Some(own) = grid.map(|g| g.bpm)
                && let Some(rate) = r.rate(d, own)
            {
                self.send(Command::Rate(d, rate));
            }
        }
        let ready = |d: usize| {
            let k = &self.decks[d];
            k.loaded.is_some() && !k.loading && r.song(d).is_some()
        };
        let entries = &self.entries;
        let find = |p: &str| entries.iter().position(|e| e.path().is_some_and(|x| x == Path::new(p)));
        let ready_now: [bool; DECKS] = std::array::from_fn(|d| ready(d) && !r.cueing(d));
        let acts = r.step(dt, |d| ready_now[d], find);
        for a in acts {
            match a {
                Act::Load(d, i) => self.load_deck(d, i),
                Act::Play(d, on) => self.send(Command::Play(d, on)),
                Act::KeyLock(d, on) => self.send(Command::KeyLock(d, on)),
                Act::Seek(d, at) => {
                    let rate = self.decks[d].loaded.as_ref().map_or(0.0, |l| f64::from(l.rate));
                    self.send(Command::Seek(d, at * rate));
                }
                Act::Set(g, i, v) => {
                    if let Some(c) = self.control.as_deref() {
                        c.put(&g, &i, v);
                    }
                }
                Act::Lane(g, i, p) => {
                    crate::state::send_lane(&g, &i, LaneClock::Now, *p);
                }
            }
        }
        let playing = (0..DECKS).any(|d| self.telemetry.decks[d].playing);
        if r.done() && !playing {
            crate::log::note(&format!("the ready mix \"{}\" has played to its end", r.name));
            if r.resume {
                self.toggle_auto();
            }
            return;
        }
        self.readymix = Some(r);
    }

    /// A deck playing a rendered mix with a cue sheet beside it is titled with the song heard.
    fn chapter_titles(&mut self) {
        for d in 0..self.decks.len() {
            let n = self.decks[d].load_number;
            let Some(l) = self.decks[d].loaded.as_ref() else { continue };
            if self.chapters[d].as_ref().is_none_or(|c| c.0 != n) {
                let list = l.entry.path().map(chapters).unwrap_or_default();
                self.chapters[d] = Some((n, list));
            }
            let secs = self.decks[d].seconds(self.telemetry.decks[d].position);
            let Some((_, title, artist)) = self.chapters[d].as_ref().and_then(|c| chapter_at(&c.1, secs)).cloned()
            else {
                continue;
            };
            if let Some(l) = self.decks[d].loaded.as_mut()
                && *l.entry.title != *title
            {
                l.entry.title = title.into();
                l.entry.artist = artist.into();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prepare::mix::{Control, Lane, Point, Shape, SongClip, Span};

    fn two_songs() -> Mix {
        let mut mix = Mix::new("Night", 120.0);
        let mut a = SongClip::new("/nowhere/a.mp3", "Ann", "First", Span::Bars(0, 32), 0.0);
        let wobble = |k: usize, v: f32| Point { bar: k as f64 * 0.5, value: v, shape: Shape::Line };
        a.eq[0] = (0..48).map(|k| wobble(k, -((k % 6) as f32))).collect();
        *a.auto_mut(Control::Volume) = (0..48).map(|k| wobble(k, 1.0 - (k % 4) as f32 * 0.1)).collect();
        let b = SongClip::new("/nowhere/b.mp3", "Bob", "Second", Span::Bars(0, 32), 16.0);
        mix.lanes = vec![
            Lane { clips: vec![Clip::Song(a)], ..Lane::default() },
            Lane { clips: vec![Clip::Song(b)], ..Lane::default() },
        ];
        mix
    }

    fn songs_of(mix: &Mix) -> (State, Vec<usize>) {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.entries.clear();
        let mut ids = Vec::new();
        for c in mix.lanes.iter().flat_map(|l| &l.clips) {
            if let Clip::Song(c) = c {
                ids.push(s.entries.len());
                s.entries.push(crate::library::file(c.path.clone().into(), &c.title, &c.artist, "Music"));
            }
        }
        (s, ids)
    }

    #[test]
    fn a_ready_mix_sent_to_the_decks_loads_its_songs_with_their_titles() {
        let mix = two_songs();
        let (mut s, ids) = songs_of(&mix);
        s.play_ready_mix(mix);
        s.ready_mix_step();
        let r = s.readymix.as_ref().expect("the mix runs");
        assert_eq!(r.song(0), Some(ids[0]));
        assert_eq!(&*s.entries[ids[0]].title, "First");
        assert_eq!(&*s.entries[ids[0]].artist, "Ann");
        assert!(s.decks[0].loading, "deck 1 is loading the first song");
        assert!(r.label().starts_with("Mix Night: 0/2"), "{}", r.label());
    }

    #[test]
    fn while_a_mix_runs_automix_and_flow_plan_nothing() {
        let mix = two_songs();
        let (mut s, _) = songs_of(&mix);
        s.queue.push(("x".into(), vec!["Queued".into()]));
        s.toggle_auto();
        assert!(s.auto.is_some());
        s.settings.set(crate::settings::Opt::MixFlow, 1);
        s.play_ready_mix(mix);
        assert!(s.auto.is_none(), "classic automix is off while the mix runs");
        assert!(!s.flow_on(), "flow is off while the mix runs");
        s.tick();
        assert!(s.auto.is_none() && !s.flow_on());
        s.hand_over_mix();
        assert!(s.readymix.is_none());
    }

    #[test]
    fn touching_a_decks_eq_ends_only_that_lane() {
        let (mut r, _) = Run::new(two_songs(), false);
        let all = |_| true;
        let find = |p: &str| Some(usize::from(p.ends_with("b.mp3")));
        let first = r.step(0.0, all, find);
        assert!(first.contains(&Act::Load(0, 0)));
        let eq = djsugar_engine::eq_group(0);
        r.hand(&eq, "parameter1");
        let mut later = Vec::new();
        for _ in 0..200 {
            later.extend(r.step(0.25, all, find));
        }
        let lane = |g: &str, i: &str| later.iter().any(|a| matches!(a, Act::Lane(x, y, _) if x == g && y == i));
        assert!(!lane(&eq, "parameter1"), "the low EQ the hand is on moves no more");
        assert!(lane(&djsugar_engine::deck_group(0), "volume"), "the fader's lane plays on");
        assert!(later.contains(&Act::Load(1, 1)) && later.contains(&Act::Play(1, true)), "the next song comes in");
    }

    #[test]
    fn a_start_waits_for_its_song_to_load() {
        let (mut r, _) = Run::new(two_songs(), false);
        let find = |_: &str| Some(0);
        r.step(0.0, |_| false, find);
        for _ in 0..8 {
            assert!(r.step(0.25, |_| false, find).is_empty());
        }
        assert!(r.bar().abs() < 1e-9, "the mix's clock holds");
        assert!(r.step(0.25, |_| true, find).contains(&Act::Play(0, true)));
    }

    #[test]
    fn a_rendered_mix_file_shows_the_song_playing_at_a_time() {
        let dir = std::env::temp_dir().join(format!("djsugar-readymix-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("night.flac");
        let list = [
            crate::prepare::mix::export::Entry { seconds: 0.0, artist: "Ann".into(), title: "First".into() },
            crate::prepare::mix::export::Entry { seconds: 95.5, artist: "Bob".into(), title: "Second \"B\"".into() },
        ];
        let cue = crate::prepare::mix::export::cue_sheet("night.flac", "Night", "Me", &list, "FLAC");
        std::fs::write(file.with_extension("cue"), cue).unwrap();
        let c = chapters(&file);
        assert_eq!(chapter_at(&c, 30.0).map(|c| c.1.as_str()), Some("First"));
        assert_eq!(chapter_at(&c, 100.0).map(|c| (c.1.as_str(), c.2.as_str())), Some(("Second 'B'", "Bob")));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn songs_not_on_this_device_are_named() {
        let mix = two_songs();
        let gone = missing(&mix, |p| p.ends_with("a.mp3"));
        assert_eq!(gone, vec!["Second".to_string()]);
        let (mut s, _) = songs_of(&mix);
        s.entries.truncate(1);
        s.play_ready_mix(mix);
        assert!(s.readymix.is_none());
        assert!(s.status.as_deref().is_some_and(|t| t.contains("Not on this device: Second")), "{:?}", s.status);
    }

    /// The DJ screen mid-mix as pictures, written where READYMIX_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn shots() {
        let Ok(dir) = std::env::var("READYMIX_SHOTS") else { return };
        let dir = std::path::Path::new(&dir);
        std::fs::create_dir_all(dir).unwrap();
        for (name, size) in [("desktop", (1920.0, 1080.0, 1.0)), ("phone", (2316.0 / 1.18, 1080.0 / 1.18, 1.18))] {
            let mix = two_songs();
            let (mut s, ids) = songs_of(&mix);
            s.play_ready_mix(mix);
            for (d, i) in ids.into_iter().enumerate() {
                s.decks[d].loaded = Some(crate::state::tests::song_of(&s, i, 90));
                s.decks[d].loading = false;
                s.telemetry.decks[d].playing = true;
                s.telemetry.decks[d].position = 44_100.0 * (20.0 + 30.0 * d as f64);
            }
            let r = s.readymix.as_mut().unwrap();
            r.step(0.0, |_| true, |p: &str| Some(usize::from(p.ends_with("b.mp3"))));
            r.secs = r.mix.seconds(18.0);
            r.step(0.0, |_| true, |p: &str| Some(usize::from(p.ends_with("b.mp3"))));
            crate::games::karaoke::tests::shot(&mut s, size, &dir.join(format!("{name}.ppm")));
        }
    }
}
