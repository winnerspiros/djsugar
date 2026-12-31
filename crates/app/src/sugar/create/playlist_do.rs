//! What the SONG section's buttons, lists and keys do: to the chosen clips, a track, a marker's section, the song's
//! time and its arrangements, and a performance launched live.

use super::playlist::{Ar, Ct, Hold, Home, Kn, Lk, Mk, ROWS, SNAPS_OF_SONG, Sg, Tm, Tr};
use super::playlist_perf::{MOTIONS, SYNC};
use super::*;
use crate::create::{SIZES, Track};

impl Create {
    pub(super) fn song_do(&mut self, s: &mut State, g: Sg) {
        match g {
            Sg::Menu(m) => self.list_press(s, m),
            Sg::Row(n) => self.list.hold = Some(Hold::List(self.list.menu_scroll, n)),
            Sg::Shut => self.shut_menu(),
            Sg::Tool(t) => self.list.tool = t,
            Sg::Snap(n) => self.list.snap = usize::from(n).min(SNAPS_OF_SONG.len() - 1),
            Sg::Clip(c) => self.clip_do(s, c),
            Sg::Track(n, t) => self.track_do(s, usize::from(n), t),
            Sg::Marker(n, m) => self.marker_do(s, usize::from(n), m),
            Sg::Time(t) => self.time_do(s, t),
            Sg::Arr(a) => self.arr_do(s, a),
            Sg::Look(l) => self.look_do(l),
            Sg::Pattern(n) => {
                (self.place, self.pattern) = (0, usize::from(n).min(self.project.patterns.len() - 1));
            }
            Sg::Audio => {
                self.place = 1;
                if self.picked.is_none() {
                    say(s, "Pick a sound in Browse, then tap the song where it goes".into());
                    if self.bars.strip.is_some() || !self.list.roomy {
                        self.section = BROWSE;
                    }
                }
            }
            Sg::Knob(id) => (self.place, self.list.target) = (2, Some(id)),
            Sg::Cue(n) => (self.place, self.cue) = (3, usize::from(n)),
            Sg::Auto(a) => self.auto_do(a),
            Sg::Sync(n) => self.list.perf.sync = usize::from(n) % SYNC.len(),
            Sg::Motion(n) => self.list.perf.motion = MOTIONS[usize::from(n) % MOTIONS.len()].1,
            Sg::StopAll => {
                let now = self.stage_now();
                self.list.perf.stop(&mut self.project, now);
            }
            Sg::WriteTake => self.write_take(s),
            Sg::Automate => {
                if let Some(id) = self.list.touched {
                    self.automate(s, id);
                }
            }
            Sg::Header(_) => self.list.hold = Some(Hold::Rows(self.scroll[2])),
            Sg::Light(n) => self.track_do(s, usize::from(n), Tr::Mute),
            Sg::Overview => {
                self.list.hold = Some(Hold::Overview);
                self.song_drag(self.tap.0, self.tap.1);
            }
            Sg::Turn(k) => self.knob_press(k),
            Sg::More(m) => self.more_do(s, m),
            Sg::Type(t) => self.rename(s, Named::Song(t)),
            Sg::Untempo(i) if usize::from(i) < self.project.tempo.len() => {
                self.edit();
                self.project.tempo.remove(usize::from(i));
            }
            Sg::Jump(i) => {
                let (i, tempo) = (usize::from(i), &self.project.tempo);
                // The tempo the song comes from, held to the step before.
                if let Some(&(at, _)) = tempo.get(i).filter(|q| q.0 > 0) {
                    let before = if i > 0 { tempo[i - 1] } else { (0, self.project.bpm) };
                    self.edit();
                    match i > 0 && before.0 == at - 1 {
                        true => self.project.tempo[i - 1].1 = self.project.bpm_at(before.0.saturating_sub(1) as f32),
                        false => self.project.tempo.insert(i, (at - 1, before.1)),
                    }
                }
            }
            Sg::Untempo(_) => {}
        }
    }

    fn knob_press(&mut self, k: Kn) {
        self.take_chosen();
        self.list.hold = Some(Hold::Turn(k));
    }

    /// The playhead while the launcher plays, for when a launch takes hold.
    fn stage_now(&self) -> Option<f32> {
        self.playhead().filter(|_| self.what() == What::Launched)
    }

    /// Launches clip `i` or stops it; stopped, the song starts playing with it.
    pub(super) fn launch_clip(&mut self, s: &mut State, i: usize) {
        self.launch = true;
        let now = self.stage_now();
        self.list.perf.launch(&mut self.project, i, now);
        self.clip = Some(i);
        self.set_off(s, now);
    }

    /// Plays what was just launched when nothing of the launcher sounds yet.
    fn set_off(&mut self, s: &mut State, now: Option<f32>) {
        if now.is_some() || !self.project.clips.iter().any(|c| c.launched) {
            return;
        }
        self.play_from(s, self.plan(false));
    }

    /// LAUNCH pressed: into performance mode, or out of it with everything stopped.
    pub(super) fn launch_mode(&mut self) {
        self.launch ^= true;
        self.shut_menu();
        if !self.launch {
            self.list.perf.stop(&mut self.project, None);
            self.project.stage.clear();
        }
    }

    /// Writes what was launched so far to an arrangement of its own, and opens it.
    fn write_take(&mut self, s: &mut State) {
        let end = |p: &crate::create::Project| p.stage.iter().map(|c| c.at + c.len).max().unwrap_or(0) as f32;
        let now = self.stage_now().or(self.list.perf.last()).unwrap_or(0.0).min(end(&self.project));
        let clips = self.list.perf.take(&self.project, now);
        if clips.is_empty() {
            return say(s, "Nothing has been launched yet: tap clips while Launch is on".into());
        }
        if self.live.as_ref().is_some_and(Live::playing) {
            self.play(s);
        }
        self.launch_mode();
        self.edit();
        let n = self.project.add_arrangement();
        self.project.arrangements[n].name = format!("Performance {}", n + 1);
        self.project.clips = clips;
        (self.clip, self.list.sel, self.launch, self.song) = (None, Vec::new(), false, true);
        self.fit_song();
        say(s, format!("{} holds what you played", self.project.arrangements[n].name));
    }

    /// A tap on a marker: playing starts there, or in performance mode its section is launched.
    pub(super) fn marker_tap(&mut self, s: &mut State, i: usize) {
        let m = &self.project.markers;
        let Some(at) = m.get(i).map(|x| x.at) else { return };
        if !self.launch {
            return self.go(s, at);
        }
        // A chord's flag launches the section it stands in.
        let i = (0..=i).rev().find(|&k| arrange::starts_section(&m[k].name)).unwrap_or(i);
        let Some((from, to)) = self.section_of(i) else { return };
        let now = self.stage_now();
        self.list.perf.scene(&mut self.project, (from, to), now);
        self.set_off(s, now);
    }

    /// The steps from marker `i` to the next that starts a section, or the song's end. A marker that only names a
    /// chord stands inside a section and ends none.
    pub(super) fn section_of(&self, i: usize) -> Option<(u32, u32)> {
        let m = &self.project.markers;
        let from = m.get(i)?.at;
        let next = m[i + 1..].iter().find(|n| arrange::starts_section(&n.name));
        let to = next.map_or(self.project.song_steps(), |n| n.at);
        Some((from, to.max(from + 1)))
    }

    fn clip_do(&mut self, s: &mut State, c: Ct) {
        let v = self.chosen_clips();
        let audio = |c: &Clip| matches!(c.kind, Kind::Audio(_));
        match c {
            Ct::Rename => {
                if let Some(i) = self.clip {
                    self.rename(s, Named::Clip(i));
                }
                return;
            }
            Ct::All => return self.choose((0..self.project.clips.len()).collect(), self.clip),
            Ct::Stretch => {
                self.list.stretch ^= true;
                return;
            }
            Ct::Copy | Ct::Cut => {
                self.list.copied =
                    v.iter().map(|&i| Clip { launched: false, ..self.project.clips[i].clone() }).collect();
                let plays = self.list.copied.iter().filter_map(pattern_of);
                self.list.copied_of = plays.map(|n| (n, self.project.patterns[n].clone())).collect();
                self.list.copied_among = self.project.patterns.len();
                if c == Ct::Cut {
                    self.delete();
                }
                return;
            }
            Ct::Paste => return self.paste_clips(s),
            Ct::Delete => return self.delete(),
            Ct::Double => return self.double(),
            Ct::Split => return self.split_clip(),
            Ct::SplitHere => {
                let at = self.playhead().filter(|_| self.what() == What::Song).unwrap_or(self.cursor as f32);
                self.touch.lane_edit = false;
                return self.cut_at((at * STEP as f32) as u32, |i, _| v.is_empty() || v.contains(&i));
            }
            Ct::SplitBox => {
                self.touch.lane_edit = false;
                return self.cut_box();
            }
            Ct::Find => {
                say(s, "Looking for it...".into());
                return self.look_for_sounds(true);
            }
            Ct::Bounce => return self.bounce(s),
            Ct::Stems => return self.split_stems(s),
            Ct::Halve => return self.right_tempo(s, 0.5),
            Ct::Twice => return self.right_tempo(s, 2.0),
            _ if v.is_empty() => return,
            Ct::Open => {
                if let Some(Kind::Pattern(n)) = self.clip.map(|i| &self.project.clips[i].kind) {
                    self.pattern = *n;
                    let notes = self.project.patterns[*n].notes.get(self.channel).is_some_and(|x| !x.is_empty());
                    self.press(s, Cr::Section(if notes { PIANO } else { RACK }));
                }
                return;
            }
            _ => {}
        }
        self.edit();
        let lead = self.clip.unwrap_or(v[0]);
        let p = &mut self.project;
        let first = p.clips[lead].clone();
        match c {
            Ct::Group if first.group > 0 => v.iter().for_each(|&i| p.clips[i].group = 0),
            Ct::Group => {
                let g = p.clips.iter().map(|c| c.group).max().unwrap_or(0) + 1;
                v.iter().for_each(|&i| p.clips[i].group = g);
            }
            Ct::Unique => {
                p.make_unique(&v);
            }
            Ct::Reverse | Ct::Fit | Ct::Plain => {
                for i in v.into_iter().filter(|&i| audio(&self.project.clips[i])).collect::<Vec<_>>() {
                    self.same_part(i, |q| match c {
                        Ct::Reverse => q.reverse = !first.reverse,
                        Ct::Fit => q.fit = !first.fit,
                        _ => (q.gain, q.clip_pan, q.pitch, q.speed, q.fades) = (1.0, 0.0, 0.0, 1.0, (0, 0)),
                    });
                }
            }
            Ct::Parts => self.split_parts(s, &v),
            Ct::Merge => match p.merge_clips(&v) {
                Some(i) => self.choose(vec![i], Some(i)),
                None => say(s, "Merging needs two or more pattern clips".into()),
            },
            _ => {
                for &i in &v {
                    let q = &mut p.clips[i];
                    match c {
                        Ct::Mute => q.mute = !first.mute,
                        Ct::Colour(n) => q.colour = n,
                        Ct::Curve(n) if audio(q) => q.curve = n,
                        Ct::Take(n) => {
                            if let (Kind::Audio(path), Some(t)) = (&mut q.kind, q.takes.get(usize::from(n))) {
                                path.clone_from(t);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// Gives each channel of the patterns clips `v` play a pattern and a clip of its own, on tracks with room.
    fn split_parts(&mut self, s: &mut State, v: &[usize]) {
        let mut whole: Vec<usize> = v.iter().filter_map(|&i| pattern_of(&self.project.clips[i])).collect();
        whole.sort_unstable();
        whole.dedup();
        let mut made = 0;
        // The last pattern first: splitting one only moves those after it.
        for &n in whole.iter().rev() {
            let own: Vec<usize> =
                v.iter().copied().filter(|&i| pattern_of(&self.project.clips[i]) == Some(n)).collect();
            let parts = self.project.split_pattern(n);
            self.list.perf.renumber(|k| Some(if k > n { k + parts } else { k }));
            let mut track = own.iter().map(|&i| self.project.clips[i].track).max().unwrap_or(0);
            for k in 0..parts {
                let copy =
                    |i: &usize| Clip { kind: Kind::Pattern(n + 1 + k), group: 0, ..self.project.clips[*i].clone() };
                let mut clips: Vec<Clip> = own.iter().map(copy).collect();
                if k == 0 {
                    own.iter().zip(clips).for_each(|(&i, c)| self.project.clips[i] = c);
                    continue;
                }
                let clash = |t: usize| {
                    let over = |a: &Clip, b: &Clip| a.at < b.at + b.len && b.at < a.at + a.len;
                    clips.iter().any(|c| self.project.clips.iter().any(|o| o.track == t && over(o, c)))
                };
                track = (track + 1..).find(|&t| !clash(t)).unwrap_or(track + 1);
                clips.iter_mut().for_each(|c| c.track = track);
                self.project.clips.extend(clips);
            }
            made += parts;
        }
        self.choose(Vec::new(), None);
        say(s, if made > 0 { format!("{made} parts, a track each") } else { "Only one channel plays in it".into() });
    }

    /// Cuts the chosen clips in two on the bar nearest each one's middle; the second halves play on from the cut.
    pub(super) fn split_clip(&mut self) {
        for i in self.chosen_clips() {
            let c = &self.project.clips[i];
            if c.len < 2 {
                continue;
            }
            let cut = self.bar_near(c.at + c.len / 2).clamp(c.at + 1, c.at + c.len - 1) * STEP;
            self.begin();
            self.pin_fills(&[i]);
            self.project.cut_clip(i, cut);
        }
        self.touch.lane_edit = false;
    }

    /// The chosen clips again right after the last of them, chosen in their place.
    pub(super) fn double(&mut self) {
        let v = self.chosen_clips();
        let clips = &self.project.clips;
        let (Some(from), Some(to)) = (
            v.iter().map(|&i| clips[i].at_ticks()).min(),
            v.iter().map(|&i| clips[i].at_ticks() + clips[i].len_ticks()).max(),
        ) else {
            return;
        };
        let copies = v.iter().map(|&i| clips[i].clone()).collect();
        self.put_copies(copies, to - from, 0);
    }

    /// The clips copied, put where the cursor is, on the tracks they came from or the next with room.
    fn paste_clips(&mut self, s: &mut State) {
        let mut copied = self.list.copied.clone();
        copied.retain_mut(|c| match &mut c.kind {
            Kind::Pattern(n) => self.pattern_now(*n).map(|now| *n = now).is_some(),
            _ => true,
        });
        if copied.len() < self.list.copied.len() {
            say(s, "Clips of a pattern that was deleted are left out".into());
        }
        let Some(from) = copied.iter().map(Clip::at_ticks).min() else { return };
        let to = self.cursor * STEP;
        let clash = |rows: usize| {
            copied.iter().any(|c| !self.free(c.track + rows))
                || copied.iter().any(|c| {
                    let (a, b) = (c.at_ticks() - from + to, c.at_ticks() - from + to + c.len_ticks());
                    self.project
                        .clips
                        .iter()
                        .any(|o| o.track == c.track + rows && o.at_ticks() < b && o.at_ticks() + o.len_ticks() > a)
                })
        };
        let rows = (0..).find(|&n| !clash(n)).unwrap_or(0);
        let copies = copied.iter().map(|c| {
            let mut c = c.clone();
            c.set_ticks(c.at_ticks() - from, c.len_ticks(), c.offset_ticks());
            c
        });
        let copies = copies.collect();
        self.put_copies(copies, to, rows);
    }

    /// Where the pattern that was at `n` as clips were copied is now: there still, whatever was done to it, or moved.
    fn pattern_now(&self, n: usize) -> Option<usize> {
        let all = &self.project.patterns;
        let Some(was) = self.list.copied_of.get(&n) else { return (n < all.len()).then_some(n) };
        found_again(all, was, n, self.list.copied_among)
    }

    /// Another project is about to be opened: what was chosen, launched or on its way for this one is let go. A copied
    /// sound can be pasted there; a pattern or a knob is only this one's.
    pub(super) fn song_left(&mut self) {
        self.choose(Vec::new(), None);
        self.shut_menu();
        self.launch = false;
        let list = &mut self.list;
        list.copied.retain(|c| matches!(c.kind, Kind::Audio(_)));
        (list.hold, list.bounce, list.stems, list.target, list.touched) = (None, None, None, None, None);
        list.hits = None;
        (list.perf, list.auto) = Default::default();
        list.unmatched.clear();
    }

    /// Adds `copies` moved on by `by` ticks and `rows` tracks, in groups of their own, and chooses them.
    fn put_copies(&mut self, mut copies: Vec<Clip>, by: u32, rows: usize) {
        self.edit();
        self.regroup(&mut copies);
        for c in &mut copies {
            c.set_ticks(c.at_ticks() + by, c.len_ticks(), c.offset_ticks());
            c.track += rows;
            c.launched = false;
        }
        let from = self.project.clips.len();
        self.project.clips.extend(copies);
        self.choose((from..self.project.clips.len()).collect(), Some(from));
        self.show_clip(from);
    }

    /// Remembers the chosen clips as they are, for a touch that changes them.
    pub(super) fn take_chosen(&mut self) {
        self.list.taken = self.chosen_clips().iter().map(|&k| self.project.clips[k].clone()).collect();
    }

    fn track_do(&mut self, s: &mut State, n: usize, t: Tr) {
        if t == Tr::Rename {
            return self.rename(s, Named::Track(n));
        }
        let on: Vec<usize> = (0..self.project.clips.len()).filter(|&i| self.project.clips[i].track == n).collect();
        if t == Tr::Choose {
            return self.choose(on, None);
        }
        self.edit();
        let p = &mut self.project;
        match t {
            // A group's head takes its tracks with it.
            Tr::Mute | Tr::Solo => {
                let now = p.track(n);
                let end = (n + 1..p.tracks.len()).find(|&k| now.under || !p.tracks[k].under).unwrap_or(p.tracks.len());
                for k in n..end.max(n + 1) {
                    let one = p.track_mut(k);
                    if t == Tr::Mute { one.mute = !now.mute } else { one.solo = !now.solo }
                }
            }
            Tr::Size(z) => p.track_mut(n).size = z.clamp(SIZES.0, SIZES.1),
            Tr::Lock => p.track_mut(n).fixed ^= true,
            Tr::Content => p.track_mut(n).content ^= true,
            Tr::Under if n > 0 => p.track_mut(n).under ^= true,
            Tr::Fold => p.track_mut(n).folded ^= true,
            Tr::Strip(i) => p.track_mut(n).strip = usize::from(i).min(p.strips.len() - 1),
            Tr::Colour(c) => p.track_mut(n).colour = c,
            Tr::Insert => insert_track(p, n, Track::default()),
            Tr::Clone => {
                let twin = p.track(n);
                insert_track(p, n + 1, twin);
                let copies: Vec<Clip> =
                    p.clips.iter().filter(|c| c.track == n).map(|c| Clip { track: n + 1, ..c.clone() }).collect();
                p.clips.extend(copies);
            }
            Tr::Remove => remove_track(p, n),
            Tr::Up if n > 0 => swap_tracks(p, n - 1),
            Tr::Down => swap_tracks(p, n),
            Tr::Up | Tr::Under | Tr::Rename | Tr::Choose => {}
        }
        match t {
            Tr::Remove => self.choose(Vec::new(), None),
            // Clips locked now are chosen no more.
            Tr::Lock => self.choose(self.chosen_clips(), self.clip),
            _ => {}
        }
    }

    fn marker_do(&mut self, s: &mut State, i: usize, m: Mk) {
        let Some((from, to)) = self.section_of(i) else { return };
        match m {
            Mk::Rename => return self.rename(s, Named::Marker(i)),
            Mk::Go => return self.go(s, from),
            _ => {}
        }
        // The sections before and after it: chords' flags between them are passed over.
        let starts = |k: &usize| arrange::starts_section(&self.project.markers[*k].name);
        let (before, after) = ((0..i).rev().find(starts), (i + 1..self.project.markers.len()).find(starts));
        let near = [before.map(|k| self.project.markers[k].at), after.and_then(|k| self.section_of(k)).map(|x| x.1)];
        // The first section has nowhere earlier to go, the last nowhere later: nothing is done, and no step kept.
        if matches!((m, near), (Mk::Earlier, [None, _]) | (Mk::Later, [_, None])) {
            return;
        }
        self.edit();
        let lines: Vec<u32> = [from, to].into_iter().chain(near.into_iter().flatten()).collect();
        if matches!(m, Mk::Double | Mk::Earlier | Mk::Later | Mk::Cut) {
            self.pin_fills(&self.clips_over(&lines));
        }
        let p = &mut self.project;
        match m {
            Mk::Loop => p.looped = Some((from, to)),
            Mk::Double => p.double_time(from, to),
            Mk::Mute => {
                let on = |c: &Clip| (from..to).contains(&c.at);
                let quiet = p.clips.iter().filter(|c| on(c)).all(|c| c.mute);
                p.clips.iter_mut().filter(|c| on(c)).for_each(|c| c.mute = !quiet);
            }
            Mk::Tempo => {
                let bpm = p.bpm_at(from as f32).round();
                let k = p.tempo.partition_point(|q| q.0 < from);
                if p.tempo.get(k).is_none_or(|q| q.0 != from) {
                    p.tempo.insert(k, (from, bpm));
                }
                say(s, format!("{bpm} BPM from here: drag its point in the tempo lane"));
            }
            Mk::Metre => p.step_metre(from, &SIGS),
            Mk::Earlier => {
                if let Some(before) = near[0] {
                    p.move_section((from, to), before);
                }
            }
            Mk::Later => {
                if let Some(end) = near[1] {
                    p.move_section((from, to), end);
                }
            }
            Mk::Cut => p.delete_time(from, to),
            Mk::Remove => {
                p.markers.remove(i);
            }
            _ => {}
        }
        self.choose(Vec::new(), None);
    }

    /// The steps the time commands work over: the loop region, else the cursor's bar.
    fn span(&self) -> (u32, u32) {
        self.project.looped.unwrap_or_else(|| {
            let (from, len) = self.bar_steps_at(self.cursor);
            (from, from + len)
        })
    }

    fn time_do(&mut self, s: &mut State, t: Tm) {
        let (from, to) = self.span();
        if t == Tm::Choose {
            let on = |c: &Clip| c.at < to && c.at + c.len > from;
            let v = self.project.clips.iter().enumerate().filter(|(_, c)| on(c)).map(|(i, _)| i).collect();
            return self.choose(v, None);
        }
        self.edit();
        self.pin_fills(&self.clips_over(&[from, to]));
        match t {
            Tm::Insert => self.project.insert_time(from, to - from),
            Tm::Delete => self.project.delete_time(from, to),
            _ => self.project.double_time(from, to),
        }
        self.choose(Vec::new(), None);
        let bars = f64::from(to - from) / f64::from(self.project.bar_steps().max(1));
        let what = match t {
            Tm::Insert => "put in",
            Tm::Delete => "taken out",
            _ => "doubled",
        };
        say(s, format!("{bars} bars {what}: Undo brings the song back"));
    }

    fn arr_do(&mut self, s: &mut State, a: Ar) {
        self.midi.paused = None;
        let n = self.project.arrangement;
        match a {
            Ar::Rename => return self.rename(s, Named::Arrangement(n)),
            Ar::Open(i) => self.project.open_arrangement(usize::from(i)),
            Ar::Clone => {
                self.edit();
                let p = &mut self.project;
                let (clips, markers, looped) = (p.clips.clone(), p.markers.clone(), p.looped);
                let name = format!("{} copy", p.arrangements[n].name);
                let i = p.add_arrangement();
                (p.clips, p.markers, p.looped) = (clips, markers, looped);
                p.arrangements[i].name = name;
            }
            Ar::Remove if self.project.arrangements.len() > 1 => {
                self.edit();
                let p = &mut self.project;
                p.open_arrangement(if n == 0 { 1 } else { n - 1 });
                p.arrangements.remove(n);
                p.arrangement -= usize::from(p.arrangement > n);
            }
            Ar::Remove => {}
        }
        self.choose(Vec::new(), None);
    }

    fn look_do(&mut self, l: Lk) {
        let mid = self.lanes.r.x + self.lanes.r.w * 0.5;
        match l {
            Lk::Fit => self.fit_song(),
            Lk::Chosen => {
                let v = self.chosen_clips();
                let clips = v.iter().map(|&i| &self.project.clips[i]);
                let from = clips.clone().map(|c| c.at).min().unwrap_or(0);
                let to = clips.map(|c| c.at + c.len).max().unwrap_or(self.project.song_steps());
                self.zoom_to(from as f32, to as f32);
                if let Some(&i) = v.first() {
                    self.show_clip(i);
                }
            }
            Lk::In => self.zoom_at(mid, 1.5),
            Lk::Out => self.zoom_at(mid, 1.0 / 1.5),
            Lk::Row(n) => {
                let h = ROWS[usize::from(n) % ROWS.len()].1;
                self.row_zoom(self.lanes.r.y, h / self.list.row);
            }
            Lk::Knobs => self.list.knobs = Some(!self.clip_knobs_shown()),
            Lk::Crossfade => self.list.crossfade ^= true,
            Lk::Match => self.list.matching ^= true,
        }
    }

    pub(super) fn fit_song(&mut self) {
        self.zoom_to(0.0, self.project.song_steps() as f32);
        self.scroll[2] = 0.0;
    }

    /// Renders the chosen clips alone, off this thread, into one audio clip that takes their place.
    fn bounce(&mut self, s: &mut State) {
        let v: Vec<usize> = self
            .chosen_clips()
            .into_iter()
            .filter(|&i| matches!(self.project.clips[i].kind, Kind::Pattern(_) | Kind::Audio(_)))
            .collect();
        if v.is_empty() || self.list.bounce.is_some() {
            return;
        }
        let clips = &self.project.clips;
        let from = v.iter().map(|&i| clips[i].at).min().unwrap_or(0);
        let to = v.iter().map(|&i| clips[i].end_ticks().div_ceil(STEP)).max().unwrap_or(from + 1);
        let track = v.iter().map(|&i| clips[i].track).min().unwrap_or(0);
        let Some(dir) = crate::create::projects_dir().map(|d| d.join("bounces")) else { return };
        let mut p = self.whole();
        p.clips = v.iter().map(|&i| Clip { mute: false, ..clips[i].clone() }).collect();
        // The master works on it when the song plays, so it is left out here.
        let master = crate::create::Strip::new("Master");
        p.strips[0] = crate::create::Strip { volume: 1.0, ..master };
        let name = format!("{} bounce", stem(std::path::Path::new(&self.clip_name(v[0]))));
        let job = super::playlist::Bounced::default();
        let put = job.clone();
        let label = name.clone();
        std::thread::spawn(move || {
            let got = render_bounce(&p, None, (from, to), &dir, &label);
            if let Ok(mut g) = put.lock() {
                *g = Some(got);
            }
        });
        let clip = Clip::new(track, from, to - from, Kind::Audio(PathBuf::new()));
        let from = v.iter().map(|&i| self.project.clips[i].clone()).collect();
        self.list.bounce = Some((job, from, clip, self.arrangement_open()));
        say(s, format!("Making {name}..."));
    }

    /// Takes a finished bounce: the audio in place of the clips it was made from, which stay muted on their tracks.
    pub(super) fn bounced(&mut self, s: &mut State) {
        // Not under a finger, which holds the clips by their places.
        if self.list.hold.is_some() {
            return;
        }
        let Some((job, ..)) = &self.list.bounce else { return };
        let Some(got) = job.lock().ok().and_then(|mut g| g.take()) else { return };
        let Some((_, v, mut clip, arrangement)) = self.list.bounce.take() else { return };
        let (path, gain) = match got {
            Ok(made) => made,
            Err(e) => return say(s, e),
        };
        let Some(arrangement) = self.arrangement_at(arrangement) else {
            return say(s, format!("What it was made for is gone: the sound is {}", path.display()));
        };
        self.edit();
        self.in_arrangement(arrangement, |c| {
            // Those still there as they were, wherever they are among the clips now.
            for was in v {
                if let Some(c) = c.project.clips.iter_mut().find(|c| **c == was) {
                    c.mute = true;
                }
            }
            clip.track = c.free_track(clip.at, clip.len).max(clip.track);
            (clip.kind, clip.gain) = (Kind::Audio(path), gain);
            c.project.clips.push(clip);
            let i = c.project.clips.len() - 1;
            c.choose(vec![i], Some(i));
        });
        say(s, "Bounced to audio: the clips it was made from are muted".into());
    }

    /// The clips that lie over any of these steps of the song.
    fn clips_over(&self, lines: &[u32]) -> Vec<usize> {
        let over = |c: &Clip| lines.iter().any(|&t| c.at_ticks() < t * STEP && t * STEP < c.end_ticks());
        self.project.clips.iter().enumerate().filter(|(_, c)| over(c)).map(|(i, _)| i).collect()
    }

    /// The patterns as they are, for [`Create::patterns_went`]; None while nothing is launched.
    pub(super) fn launched_patterns(&self) -> Option<Vec<crate::create::Pattern>> {
        self.launch.then(|| self.project.patterns.clone())
    }

    /// The patterns were `was` before an undo: what is launched goes on playing the ones it did, by their places now.
    pub(super) fn patterns_went(&mut self, was: Option<Vec<crate::create::Pattern>>) {
        let Some(was) = was.filter(|was| *was != self.project.patterns) else { return };
        let all = &self.project.patterns;
        let at: Vec<Option<usize>> = was.iter().enumerate().map(|(k, p)| found_again(all, p, k, was.len())).collect();
        let at = |k: usize| at.get(k).copied().flatten();
        self.list.perf.renumber(at);
        self.project.stage.retain_mut(|c| match &mut c.kind {
            Kind::Pattern(k) => at(*k).map(|n| *k = n).is_some(),
            _ => true,
        });
    }

    /// The song open and the number of its arrangement open, for work that ends when others may be.
    pub(super) fn arrangement_open(&self) -> Home {
        (self.history.song(), self.project.arrangements[self.project.arrangement].id)
    }

    /// Where that arrangement is; None when it is gone, or its song is.
    pub(super) fn arrangement_at(&self, (song, id): Home) -> Option<usize> {
        self.project.arrangements.iter().position(|a| a.id == id).filter(|_| self.history.song() == song)
    }

    /// The clips of arrangement `n`, open or not.
    pub(super) fn clips_in(&self, n: usize) -> &[Clip] {
        let p = &self.project;
        if n == p.arrangement { &p.clips } else { p.arrangements.get(n).map_or(&[], |a| &a.clips) }
    }

    /// Has `f` done in arrangement `n`; the one open now is open afterwards.
    pub(super) fn in_arrangement(&mut self, n: usize, f: impl FnOnce(&mut Self)) {
        let open = self.project.arrangement;
        self.project.open_arrangement(n);
        f(self);
        if self.project.arrangement != open {
            self.project.open_arrangement(open);
            self.choose(Vec::new(), None);
        }
    }

    /// What clip `i` plays, by name.
    pub(super) fn clip_name(&self, i: usize) -> String {
        match &self.project.clips[i].kind {
            _ if !self.project.clips[i].name.is_empty() => self.project.clips[i].name.clone(),
            Kind::Pattern(n) => self.project.patterns[*n].name.clone(),
            Kind::Audio(path) => stem(path),
            Kind::Automation { param, .. } => self.knob_name(*param),
            Kind::Cue(_) => "Cue".into(),
        }
    }
}

/// Where in `all` the pattern is that was `was`, at `n` of `among`: told by both its name and its notes, then by one of
/// them, there before elsewhere. Renamed and changed as well, it is told by none having come or gone.
fn found_again(all: &[crate::create::Pattern], was: &crate::create::Pattern, n: usize, among: usize) -> Option<usize> {
    let named = |p: &crate::create::Pattern| p.name == was.name;
    let plays = |p: &crate::create::Pattern| (&p.steps, &p.notes, p.len) == (&was.steps, &was.notes, was.len);
    let find = |is: &dyn Fn(&crate::create::Pattern) -> bool| {
        all.get(n).is_some_and(is).then_some(n).or_else(|| all.iter().position(is))
    };
    let both = |p: &crate::create::Pattern| named(p) && plays(p);
    find(&both).or_else(|| find(&named)).or_else(|| find(&plays)).or((all.len() == among).then_some(n))
}

/// The pattern a clip plays, by its place.
fn pattern_of(c: &Clip) -> Option<usize> {
    if let Kind::Pattern(n) = c.kind { Some(n) } else { None }
}

/// `p`'s clips from step `from` to `to` played into a lossless file in `dir`, as mixer strip `strip` puts them out or,
/// without one, the master. Also the gain a clip of the file needs: a mix over full scale is written lower, so that
/// none of it is cut off.
pub(super) fn render_bounce(
    p: &crate::create::Project,
    strip: Option<usize>,
    (from, to): (u32, u32),
    dir: &std::path::Path,
    name: &str,
) -> Result<(PathBuf, f32), String> {
    use djsugar_studio as studio;
    let err = |e: std::io::Error| format!("{}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(err)?;
    let format = render::Format::Flac(24);
    let rate = format.rate(render::RATE);
    let b = render::to_studio(p, &p.clips, 0, &mut render::Decoded::default());
    let tick = |step: u32| i64::from(step * STEP) * render::TICK;
    let setup = render::setup(rate as f32);
    let target = strip.and_then(|i| b.strips.get(i)).map_or(studio::Target::Master, |&id| studio::Target::Stem(id));
    let out = studio::render(&b.project, &b.bank, &setup, target, (tick(from), tick(to)), 0.0);
    let mut frames: Vec<f32> = out.left.iter().zip(&out.right).flat_map(|(l, r)| [*l, *r]).collect();
    let peak = frames.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak < 1e-4 {
        return Err("Nothing sounds there: nothing to bounce".into());
    }
    // A clip's gain goes no higher.
    let gain = peak.clamp(1.0, 4.0);
    if gain > 1.0 {
        frames.iter_mut().for_each(|v| *v /= gain);
    }
    let clean: String = name.chars().map(|c| if c.is_alphanumeric() || c == ' ' { c } else { '_' }).collect();
    let path = (1..).map(|n| dir.join(format!("{clean} {n}.{}", format.extension()))).find(|f| !f.exists());
    let path = path.unwrap_or_else(|| dir.join(clean));
    djsugar_engine::audio_out::write_file(&path, format, rate, &frames).map_err(err)?;
    Ok((path, gain))
}

/// Opens an empty track at `n`, those from there on moving down.
pub(super) fn insert_track(p: &mut crate::create::Project, n: usize, t: Track) {
    // Put inside a group it is of the group.
    let t = Track { under: t.under || p.track(n).under, ..t };
    p.clips.iter_mut().filter(|c| c.track >= n).for_each(|c| c.track += 1);
    if n < p.tracks.len() {
        p.tracks.insert(n, t);
    } else if t != Track::default() {
        *p.track_mut(n) = t;
    }
}

fn remove_track(p: &mut crate::create::Project, n: usize) {
    p.clips.retain(|c| c.track != n);
    p.clips.iter_mut().filter(|c| c.track > n).for_each(|c| c.track -= 1);
    if n < p.tracks.len() {
        // A group that loses its head goes on under the next of its tracks.
        let gone = p.tracks.remove(n);
        if let Some(t) = p.tracks.get_mut(n).filter(|t| t.under && !gone.under) {
            (t.under, t.folded) = (false, gone.folded);
        }
    }
}

/// Track `n` and the one under it change places.
fn swap_tracks(p: &mut crate::create::Project, n: usize) {
    for c in &mut p.clips {
        if c.track == n || c.track == n + 1 {
            c.track = 2 * n + 1 - c.track;
        }
    }
    p.track_mut(n + 1);
    p.tracks.swap(n, n + 1);
    // The first track has none above to be grouped with.
    p.tracks[0].under = false;
}
