//! More that is done to the song's clips from their lists: chosen by what they play or where they lie; chopped on
//! a grid or where their sound hits, stuttered, and joined again; put on the snap, repeated to the end of the loop
//! region or the song, deleted with the gap closed; given something else to play; audio brought up to full level.

use super::pianoroll_chords::{KNOWN, named, offered};
use super::playlist::{Ct, Sg, Tm, Tr};
use super::playlist_menu::{Menu, Row, more, row, tint};
use super::playlist_wave::Peaks;
use super::*;
use crate::create::{MOST_STEPS, Marker, NAMES, Note, Pattern, Point, Project};
use crate::flow::structure::{self, Label, Structure};
use djsugar_studio::onsets::Onsets;
use djsugar_studio::sample::Sample;
use std::path::Path;

/// The lists opened from a clip's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Choose,
    Chop,
    Place,
    Patterns,
    /// Everything the song plays, each once, with how many clips play it.
    Sources,
    /// The loops Flow found in the leading clip's song, the best first.
    Loops,
    /// How many bars long the leading clip's sound is said to be.
    Bars,
    /// Everything the song's lists do, narrowed by the words typed.
    Find,
    /// Progressions of the song's key to write along it as markers, and those markers' chords played.
    Chords,
}

/// The lines a chopped clip is cut on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grid {
    Bar,
    Beat,
    Half,
    Step,
    Snap,
    /// The song's markers: a long take falls into its sections.
    Marks,
    /// The two ends of the loop region.
    Region,
    /// Where the sound of an audio clip hits: a drum, a note struck.
    Hits,
    /// Where the sections of a library song start, as Flow read its form.
    Sections,
}

/// The order clips are laid end to end in: as they come, the last first, or by chance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Kept,
    Back,
    Mixed,
}

const GRIDS: [(&str, Grid); 9] = [
    ("On every bar", Grid::Bar),
    ("On every beat", Grid::Beat),
    ("On every half beat", Grid::Half),
    ("On every step", Grid::Step),
    ("On the snap", Grid::Snap),
    ("On every marker", Grid::Marks),
    ("At the loop region's ends", Grid::Region),
    ("On every hit of its sound", Grid::Hits),
    ("On the sections of its song", Grid::Sections),
];

/// The song the leading clip plays with its form, where Flow has read one, and when that was looked up: once as
/// the clip is chosen, and again now and then while there is none.
pub type Form = Option<(PathBuf, Option<Arc<Structure>>, std::time::Instant)>;
/// The lengths in bars a loop can be said to have, and the tempos that may give it.
const BARS: [u8; 6] = [1, 2, 4, 8, 16, 32];
const LOOP_TEMPOS: (f64, f64) = (40.0, 300.0);
/// How many of a song's loops are offered.
const LOOPS: usize = 12;
/// The seconds before a form that was not there is looked for again.
const LOOK_AGAIN: f32 = 5.0;

/// Sounds being listened to for their hits, off this thread: the frames found in each, and the clips that asked as
/// they were then.
pub type Listening = (Found, Vec<Clip>);
type Found = Arc<Mutex<Option<Vec<(Vec<usize>, PathBuf)>>>>;
/// How readily a hit is taken, of 1: where the audio editor starts.
const SENSE: f32 = 0.6;
/// The shortest piece a cut on a hit leaves, in ticks.
const LEAST: u32 = STEP / 4;

/// A silence this long, in seconds, is cut out of a clip; shorter ones are the breath between its sounds.
const QUIET: f64 = 0.3;
/// The seconds kept before a sound for its attack, and after it for its tail to die away.
const BEFORE: f64 = 0.02;
const AFTER: f64 = 0.1;
/// The seconds of a sound looked at at a time for silence.
const LOOK: f64 = 0.01;

/// The points a line from a sound's loudness has to a step at most, and in all; the tenth of a second or so its
/// level takes to fall by half once the sound has gone; how near the line stays to what was heard.
const ENVELOPE: (usize, usize) = (4, 2048);
const FALL: f64 = 0.1;
const NEAR: f32 = 0.03;

/// The words typed to find an action, kept while its list is open, and Enter pressed on them.
#[derive(Debug, Default)]
pub struct Finder {
    pub(super) query: String,
    run: bool,
}
/// The most actions found are listed: more words find fewer.
const FOUND: usize = 60;

/// Progressions written a bar a chord, as steps of the key from 0: those of a major key, and of a minor one.
const PROGRESSIONS: [[[usize; 4]; 6]; 2] = [
    [[0, 4, 5, 3], [0, 5, 3, 4], [5, 3, 0, 4], [0, 3, 4, 3], [1, 4, 0, 5], [0, 3, 5, 4]],
    [[0, 5, 2, 6], [0, 6, 5, 6], [0, 3, 4, 0], [0, 5, 3, 4], [0, 2, 6, 5], [5, 6, 0, 0]],
];
/// The key a chord played from the markers is laid about, and how hard it is struck.
const CHORD_KEY: i32 = 55;
const CHORD_VEL: u8 = 92;

/// The most clips one press makes: more than that was not meant, and would only slow the song.
const MOST: usize = 2048;
/// As loud as a clip's gain goes.
const LOUDEST: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mo {
    /// Chooses every clip that plays what the leading one does; the muted ones; all but the chosen; those that
    /// start at the cursor or after it.
    Alike,
    Muted,
    Others,
    After,
    /// The clips of one thing the song plays, by its place in [`sources`]; a pattern is also the one placed next.
    Source(u16),
    /// Every clip but the chosen muted, the chosen heard: the chosen clips alone. And every clip heard again.
    Only,
    Unmute,
    Chop(Grid),
    /// Chopped, and every piece plays what the first does: a stutter.
    Stutter(Grid),
    /// The chosen clips that play on from one another made one again.
    Join,
    /// The chosen audio clips cut to where there is something to hear: their silences gone.
    Strip,
    /// The chosen clips' starts put on the snap, their ends as well when true.
    Snap(bool),
    /// The chosen clips moved so the first of them starts at the cursor.
    Here,
    /// The chosen pattern clips as long as their patterns are now, played from their start.
    Whole,
    /// The chosen clips of each track laid end to end from where the first starts.
    Row(Order),
    /// The chosen clips again and again, to the end of the loop region or of the song.
    Fill,
    /// The chosen pattern clips play this pattern; the chosen audio clips the sound picked in Browse.
    Play(u16),
    Sound,
    /// The chosen audio clips as loud as their sound goes before it clips.
    Level,
    /// The leading audio clip's loudness drawn as a line under it, of the knob picked to be placed.
    Follow,
    /// Markers on the song where the sections of the leading clip's song start.
    Marks,
    /// The leading clip trimmed to one of its song's loops, by its place among the best.
    Loop(u8),
    /// The chosen audio clips' sounds said to be so many bars long, and fitted to the song by that.
    Bars(u8),
    /// The chosen clips deleted, and what comes after them on their tracks moved up to where they were.
    Close,
    /// The list of everything the song's lists do, found by typing: opened anew, or typed on in.
    Find,
    FindOn,
    /// A progression of the song's key written along it as markers, a bar a chord; and the chords the markers
    /// name played on the open channel, as a clip of a pattern of its own.
    Chords(u8),
    PlayChords,
    /// The chords the leading pattern clip plays, bar by bar, written on the markers.
    ReadChords,
}

impl Create {
    pub(super) fn more_do(&mut self, s: &mut State, m: Mo) {
        let v = self.chosen_clips();
        let clips = &self.project.clips;
        let all = 0..clips.len();
        let found = match m {
            Mo::Alike => {
                let Some(lead) = self.clip.and_then(|i| clips.get(i)) else { return };
                all.filter(|&i| same(&clips[i].kind, &lead.kind)).collect()
            }
            Mo::Muted => all.filter(|&i| clips[i].mute).collect(),
            Mo::Others => all.filter(|i| !v.contains(i)).collect(),
            Mo::After => all.filter(|&i| clips[i].at >= self.cursor).collect(),
            Mo::Source(n) => return self.choose_source(s, usize::from(n)),
            Mo::Find | Mo::FindOn => return self.find_action(s, m == Mo::FindOn),
            Mo::Chords(n) => return self.write_chords(s, usize::from(n)),
            Mo::PlayChords => return self.play_chords(s),
            Mo::ReadChords => return self.read_chords(s),
            Mo::Only | Mo::Unmute => return self.mute_but(s, if m == Mo::Only { &v } else { &[] }, m == Mo::Only),
            _ if v.is_empty() => return,
            Mo::Chop(g) => return self.chop_clips(s, &v, g, false),
            Mo::Stutter(g) => return self.chop_clips(s, &v, g, true),
            Mo::Join => return self.join_clips(s, &v),
            Mo::Strip => return self.cut_silences(s, &v),
            Mo::Snap(ends) => return self.clips_on_snap(s, &v, ends),
            Mo::Here => return self.clips_at_cursor(s, &v),
            Mo::Whole => return self.whole_patterns(s, &v),
            Mo::Row(order) => return self.clips_in_a_row(s, &v, order),
            Mo::Fill => return self.fill_with_clips(s, &v),
            Mo::Play(n) => return self.swap_source(s, &v, &Kind::Pattern(usize::from(n))),
            Mo::Sound => {
                let Some((_, path)) = self.picked.clone() else { return };
                return self.swap_source(s, &v, &Kind::Audio(path));
            }
            Mo::Level => return self.level_clips(s, &v),
            Mo::Follow => return self.line_from_sound(s),
            Mo::Marks => return self.mark_sections(s),
            Mo::Loop(n) => return self.keep_loop(s, usize::from(n)),
            Mo::Bars(n) => return self.bars_long(s, &v, n),
            Mo::Close => return self.close_gap(s, &v),
        };
        self.choose(found, self.clip);
        say(s, clips_of(self.chosen_clips().len()) + " chosen");
    }

    /// Mutes every clip but `heard` when `others`, and has `heard` heard; else every clip is heard again. Clips of
    /// locked tracks are left as they are.
    fn mute_but(&mut self, s: &mut State, heard: &[usize], others: bool) {
        let clips = &self.project.clips;
        let wrong: Vec<usize> = (0..clips.len())
            .filter(|&i| self.free(clips[i].track) && clips[i].mute != (others && !heard.contains(&i)))
            .collect();
        if wrong.is_empty() || (others && heard.is_empty()) {
            return say(s, if others { "They are the only ones heard already" } else { "No clip is muted" }.into());
        }
        self.edit();
        for &i in &wrong {
            self.project.clips[i].mute ^= true;
        }
        say(s, if others { clips_of(heard.len()) + " heard alone" } else { "Every clip is heard again".into() });
    }

    /// Chooses the clips that play source `n` of the song and shows the first; a pattern is also what the next
    /// touch places, in the song or not.
    fn choose_source(&mut self, s: &mut State, n: usize) {
        let clips = &self.project.clips;
        let Some((kind, _)) = sources(&self.project).into_iter().nth(n) else { return };
        let on: Vec<usize> = (0..clips.len()).filter(|&i| same(&clips[i].kind, &kind)).collect();
        let name = self.kind_name(s, &kind);
        if let Kind::Pattern(k) = kind {
            (self.place, self.pattern) = (0, k);
        }
        let Some(&first) = on.first() else {
            return say(s, format!("{name} is not in the song yet: the next touch places it"));
        };
        self.choose(on, Some(first));
        self.show_clip(first);
        say(s, format!("{}: {} chosen", name, clips_of(self.chosen_clips().len())));
    }

    /// What a clip of `kind` is called when it has no name of its own.
    fn kind_name(&self, s: &State, kind: &Kind) -> String {
        self.clip_look(s, &Clip::new(0, 0, 1, kind.clone())).0.into_owned()
    }

    /// Cuts each of clips `v` on every line of `grid` that crosses it, and chooses the pieces.
    fn chop_clips(&mut self, s: &mut State, v: &[usize], grid: Grid, again: bool) {
        match grid {
            Grid::Hits => return self.find_hits(s, v),
            Grid::Sections => return self.cut_sections(s, v),
            _ => {}
        }
        let (p, snap) = (&self.project, self.move_snap());
        // A line has no start to play again from.
        let whole = |i: &&usize| !again || !matches!(p.clips[**i].kind, Kind::Automation { .. });
        let cuts: Vec<(usize, Vec<u32>)> =
            v.iter().filter(whole).map(|&i| (i, cuts(p, &p.clips[i], grid, snap))).collect();
        self.cut_all(s, &cuts, again);
    }

    /// The bars a progression is written over, in steps: the loop region, else four bars from the cursor's.
    fn chord_bars(&self) -> Vec<u32> {
        let p = &self.project;
        let (from, to) = p.looped.unwrap_or_else(|| {
            let from = p.bar_start(self.cursor);
            (from, from + 4 * p.bar_steps().max(1))
        });
        let bars = p.beats(i64::from(from), i64::from(to)).into_iter().filter(|b| b.1).map(|b| b.0 as u32);
        bars.take(64).collect()
    }

    /// Writes progression `n` of the song's key along it: a marker a bar named by its chord, round and round over
    /// the loop region or four bars from the cursor. A marker already there keeps its name before the chord.
    fn write_chords(&mut self, s: &mut State, n: usize) {
        let Some(names) = progressions(&self.project).into_iter().nth(n) else { return };
        let bars = self.chord_bars();
        if bars.is_empty() {
            return;
        }
        self.edit();
        let markers = &mut self.project.markers;
        for (k, &at) in bars.iter().enumerate() {
            let chord = &names[k % names.len()];
            match markers.iter_mut().find(|m| m.at == at) {
                Some(m) => m.name = format!("{} {chord}", section_of(&m.name)).trim_start().to_owned(),
                None => {
                    let i = markers.partition_point(|m| m.at < at);
                    markers.insert(i, Marker { at, name: chord.clone() });
                }
            }
        }
        say(s, format!("{}, a bar each: Build > Chords plays them", names.join("  ")));
    }

    /// Names the chord the leading pattern clip plays in each of its bars on a marker there: what its tuned
    /// channels sound together, drums left out. A bar with no chord to name is left as it is.
    fn read_chords(&mut self, s: &mut State) {
        let p = &self.project;
        let Some(c) = self.clip.and_then(|i| p.clips.get(i)) else { return };
        let Kind::Pattern(n) = c.kind else { return };
        let Some(pat) = p.patterns.get(n) else { return };
        let round = pat.ticks().max(1);
        let tuned = |ch: usize| p.channels.get(ch).is_some_and(|x| !matches!(x.sound, Sound::Drum(_) | Sound::Kit(_)));
        let bars: Vec<(u32, u32)> = {
            let lines = p.beats(i64::from(c.at), i64::from(c.at + c.len)).into_iter().filter(|b| b.1);
            let starts: Vec<u32> = lines.map(|b| b.0 as u32).collect();
            starts.iter().enumerate().map(|(k, &a)| (a, starts.get(k + 1).copied().unwrap_or(c.at + c.len))).collect()
        };
        let mut found: Vec<(u32, String)> = Vec::new();
        for (from, to) in bars {
            // The bar as the pattern counts its own time, which comes round along the clip.
            let start = (from.saturating_sub(c.at) * STEP + c.offset_ticks()) % round;
            let len = (to - from) * STEP;
            let sounds = |note: &&Note| {
                let at = (note.at % round + round - start) % round;
                at < len || at + note.len > round
            };
            let keys = (0..pat.notes.len()).filter(|&ch| tuned(ch)).flat_map(|ch| pat.notes[ch].iter().filter(sounds));
            if let Some(name) = named(keys.map(|x| x.pitch)) {
                found.push((from, name));
            }
        }
        if found.is_empty() {
            return say(s, "No chord to name in it: two keys or more of a tuned channel make one".into());
        }
        self.edit();
        let markers = &mut self.project.markers;
        for (at, chord) in &found {
            match markers.iter_mut().find(|m| m.at == *at) {
                Some(m) => m.name = format!("{} {chord}", section_of(&m.name)).trim_start().to_owned(),
                None => {
                    let i = markers.partition_point(|m| m.at < *at);
                    markers.insert(i, Marker { at: *at, name: chord.clone() });
                }
            }
        }
        say(s, format!("{} bars named by their chords", found.len()));
    }

    /// Plays the chords the markers name on the open channel: a pattern of its own, each chord held to the next
    /// marker and laid near the one before it, on a clip under the song from the first chord on.
    fn play_chords(&mut self, s: &mut State) {
        let p = &self.project;
        let end = p.looped.map_or(p.song_steps(), |l| l.1).max(p.markers.last().map_or(0, |m| m.at + p.bar_steps()));
        let held: Vec<(u32, u32, Chord)> = p
            .markers
            .iter()
            .enumerate()
            .filter_map(|(i, m)| Some((m.at, p.markers.get(i + 1).map_or(end, |n| n.at), chord_of(&m.name)?)))
            .collect();
        let Some(&(first, ..)) = held.first() else {
            return say(s, "No marker names a chord yet: write a progression, or name markers Am, F, C7".into());
        };
        let last = held.iter().map(|h| h.1).max().unwrap_or(first).min(first + MOST_STEPS);
        let (mut notes, mut about) = (Vec::new(), CHORD_KEY);
        for &(from, to, (root, steps)) in held.iter().filter(|h| h.0 < last) {
            let keys = voiced(root, steps, about);
            about = keys.iter().sum::<i32>() / keys.len().max(1) as i32;
            let len = (to.min(last) - from).max(1) * STEP;
            notes.extend(keys.iter().map(|&k| Note::new((from - first) * STEP, len, k.clamp(0, 127) as u8, CHORD_VEL)));
        }
        let (channel, track) = (self.channel, self.free_track(first, last - first));
        self.edit();
        let p = &mut self.project;
        let n = p.add_pattern();
        p.patterns[n].name = "Chords".into();
        p.patterns[n].resize(last - first);
        if let Some(slot) = p.patterns[n].notes.get_mut(channel) {
            *slot = notes;
        }
        p.clips.push(Clip::new(track, first, last - first, Kind::Pattern(n)));
        let i = p.clips.len() - 1;
        let name = p.channels.get(channel).map_or(String::new(), |c| c.name.clone());
        self.choose(vec![i], Some(i));
        self.show_clip(i);
        say(s, format!("{} chords on {name}: open the clip to play them your way", held.len()));
    }

    /// Opens the list of everything the song's lists do, to be narrowed by typing; `on` keeps the words typed.
    fn find_action(&mut self, s: &mut State, on: bool) {
        if !on {
            self.list.finder.query.clear();
        }
        let g = self.lanes.r;
        let at = if self.list.menu.is_some() { self.list.menu_at } else { (g.x + 24.0, g.y + 8.0) };
        self.open_menu(Menu::More(Page::Find), at);
        self.rename(s, Named::Action);
        s.caret = crate::edit::Caret::end(&self.list.finder.query);
    }

    /// Typing in the finder ended with `text`: by Enter when `keep`, which does the first thing found.
    pub(super) fn found(&mut self, text: String, keep: bool) {
        self.list.finder = Finder { query: text, run: keep };
    }

    /// The finder each frame: its words as they are typed, typing ended when its list is shut, and Enter doing
    /// the first thing found.
    fn finder_tick(&mut self, s: &mut State) {
        let open = self.list.menu == Some(Menu::More(Page::Find));
        match &self.naming {
            Some((Named::Action, _)) if !open => self.typed_end(false),
            Some((Named::Action, text)) if *text != self.list.finder.query => self.list.finder.query.clone_from(text),
            _ => {}
        }
        if std::mem::take(&mut self.list.finder.run) && open {
            let first = self.found_rows(s).into_iter().next();
            self.shut_menu();
            if let Some(row) = first {
                self.press(s, row.act);
            }
        }
    }

    /// Everything the song's lists do that has every word typed in its name, each called by the lists it is found
    /// through, in their order.
    fn found_rows(&self, s: &State) -> Vec<Row> {
        let words: Vec<String> = self.list.finder.query.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let track = self.clip.and_then(|i| self.project.clips.get(i)).map_or(0, |c| c.track);
        let tops = [
            ("Clip", Menu::Clip),
            ("Time", Menu::Time),
            ("View", Menu::Look),
            ("Build", Menu::Build),
            ("Arrangement", Menu::Arrangement),
            ("Tool", Menu::Tool),
            ("Snap", Menu::Snap),
            ("Launch", Menu::Launch),
            ("Track", Menu::Track(track.min(usize::from(u16::MAX)) as u16)),
        ];
        let mut out = Vec::new();
        for (name, menu) in tops {
            self.gather(s, (name, menu, 0), &words, &mut out);
        }
        out
    }

    /// Adds to `out` the rows of list `menu`, reached by `path`, and of the lists it opens, that have all `words`.
    fn gather(&self, s: &State, (path, menu, depth): (&str, Menu, u8), words: &[String], out: &mut Vec<Row>) {
        for r in self.rows_of(s, menu) {
            if out.len() >= FOUND {
                return;
            }
            match r.act {
                Cr::Song(Sg::Menu(sub)) => {
                    // Every knob, pattern and sound has a list of its own to be picked from.
                    let long = matches!(
                        sub,
                        Menu::Knobs(_)
                            | Menu::KnobsOf(..)
                            | Menu::Patterns
                            | Menu::More(Page::Find | Page::Sources | Page::Patterns)
                    );
                    if depth < 2 && !long {
                        // A clip's own lists go by their names alone: "Chop", "Place".
                        let name = r.label.trim_end_matches(" >");
                        let path = if path == "Clip" { name.to_owned() } else { format!("{path}: {name}") };
                        self.gather(s, (&path, sub, depth + 1), words, out);
                    }
                }
                Cr::Song(Sg::More(Mo::Find | Mo::FindOn)) => {}
                _ => {
                    // Without its key: the words are what is looked for here.
                    let label = format!("{path}: {}", r.label.split("  (").next().unwrap_or(&r.label));
                    let low = label.to_lowercase();
                    if words.iter().all(|w| low.contains(w.as_str())) {
                        out.push(Row { label, ..r });
                    }
                }
            }
        }
    }

    /// Each frame: hits found are cut on, and the form of the leading clip's song is looked up as the clip changes.
    pub(super) fn more_tick(&mut self, s: &mut State) {
        self.hits_tick(s);
        self.finder_tick(s);
        let lead = self.clip.and_then(|i| self.project.clips.get(i));
        let Some(Kind::Audio(path)) = lead.map(|c| &c.kind) else { return };
        let now = crate::clock::now();
        let known = self.list.form.as_ref().is_some_and(|(of, form, since)| {
            of == path && (form.is_some() || (now - *since).as_secs_f32() < LOOK_AGAIN)
        });
        if !known {
            self.list.form = Some((path.clone(), structure::cached(path).map(Arc::new), now));
        }
    }

    /// Whether the sections of clip `c`'s song are known.
    fn has_form(&self, c: &Clip) -> bool {
        matches!((&c.kind, &self.list.form), (Kind::Audio(path), Some((of, Some(_), _))) if path == of)
    }

    /// Clip `c`'s song as Flow read its form, its sound, and the frames of it the clip plays a step.
    fn heard_form(&mut self, c: &Clip) -> Option<(Arc<Structure>, Arc<Peaks>, f64)> {
        let Kind::Audio(path) = &c.kind else { return None };
        let form = self.list.form.as_ref().filter(|f| f.0 == *path)?.1.clone()?;
        let (w, bpm) = self.list.waves.get(path, c.fit);
        let w = w?;
        let per = playlist_wave::frames_per_step(&self.project, c, &w, bpm);
        Some((form, w, per))
    }

    /// Cuts the audio clips among `v` whose song's form is known where its sections start, and calls each piece
    /// by its section: a song falls into its intro, verses and drops, to be arranged anew.
    fn cut_sections(&mut self, s: &mut State, v: &[usize]) {
        let mut cuts = Vec::new();
        for &i in v {
            let c = self.project.clips[i].clone();
            if let Some((form, w, per)) = self.heard_form(&c) {
                cuts.push((i, section_cuts(&c, &form, &w, per).into_iter().map(|x| x.0).collect()));
            }
        }
        if cuts.is_empty() {
            return say(s, "Its sound is still being read: try again".into());
        }
        if !self.cut_all(s, &cuts, false) {
            return;
        }
        for i in self.chosen_clips() {
            let c = self.project.clips[i].clone();
            let Some((form, w, per)) = self.heard_form(&c).filter(|_| c.name.is_empty()) else { continue };
            if let Some(label) = label_at(&c, c.at_ticks() + c.len_ticks() / 2, &form, &w, per) {
                self.project.clips[i].name = label.short().into();
            }
        }
    }

    /// Puts a marker on the song where each section of the leading clip's song starts in it, named as the section.
    fn mark_sections(&mut self, s: &mut State) {
        let Some(c) = self.clip.and_then(|i| self.project.clips.get(i)).cloned() else { return };
        let Some((form, w, per)) = self.heard_form(&c) else {
            return say(s, "Its sound is still being read: try again".into());
        };
        // The section it starts in, then each that starts inside it.
        let mut marks: Vec<(u32, Label)> =
            label_at(&c, c.at_ticks() + LEAST, &form, &w, per).map(|l| (c.at_ticks(), l)).into_iter().collect();
        marks.extend(section_cuts(&c, &form, &w, per));
        let marks: Vec<(u32, Label)> = marks.into_iter().map(|(t, l)| ((t + STEP / 2) / STEP, l)).collect();
        let fresh: Vec<&(u32, Label)> =
            marks.iter().filter(|m| !self.project.markers.iter().any(|x| x.at == m.0)).collect();
        if fresh.is_empty() {
            return say(s, "Its sections are marked already".into());
        }
        self.edit();
        for &&(at, label) in &fresh {
            let k = self.project.markers.partition_point(|x| x.at < at);
            self.project.markers.insert(k, Marker { at, name: label.short().into() });
        }
        say(s, format!("{} markers, one a section", fresh.len()));
    }

    /// Trims the leading clip to loop `n` of its song, the best first: it stays where it starts and plays the loop
    /// once, ready to be repeated along the song.
    fn keep_loop(&mut self, s: &mut State, n: usize) {
        let Some((i, c)) = self.clip.and_then(|i| Some((i, self.project.clips.get(i)?.clone()))) else { return };
        let Some((form, w, per)) = self.heard_form(&c) else {
            return say(s, "Its sound is still being read: try again".into());
        };
        let Some(lp) = best_loops(&form).into_iter().nth(n) else { return };
        let frames = |bar: usize| form.seconds(bar) * f64::from(w.rate());
        let (from, to) = (frames(lp.from).max(0.0), frames(lp.from + lp.bars).min(w.frames() as f64));
        // Backwards it is played from its end.
        let first = if c.reverse { w.frames() as f64 - to } else { from };
        let ticks = |f: f64| (f / per.max(1e-9) * f64::from(STEP)).round().max(0.0) as u32;
        if to <= from || ticks(to - from) == 0 {
            return say(s, "That loop is past the end of the sound".into());
        }
        self.edit();
        let c = &mut self.project.clips[i];
        // Fitted with no tempo of its own it filled its length, whatever that was: it keeps the speed it had.
        if c.fit && c.tempo == 0.0 {
            c.tempo = (15.0 * f64::from(w.rate()) * f64::from(c.speed) / per.max(1e-9)) as f32;
        }
        c.set_ticks(c.at_ticks(), ticks(to - from), ticks(first));
        c.fades = (0, 0);
        say(s, format!("{} bars from bar {}: Place repeats it along the song", lp.bars, lp.from + 1));
    }

    /// Takes the sound of each audio clip among `v` to be `bars` bars long where the clip stands: its tempo follows
    /// from its length, and fitted to the song it takes the steps of that many bars, whatever was heard in it.
    fn bars_long(&mut self, s: &mut State, v: &[usize], bars: u8) {
        let mut now = Vec::new();
        for &i in v {
            let c = &self.project.clips[i];
            let Kind::Audio(path) = &c.kind else { continue };
            let (Some(w), heard) = self.list.waves.get(path, c.fit) else { continue };
            let Some((bpm, steps)) = loop_tempo(&self.project, c, &w, bars) else { continue };
            // The steps the whole sound takes as the clip plays it now.
            let was = w.frames() as f64 / playlist_wave::frames_per_step(&self.project, c, &w, heard).max(1e-9);
            now.push((i, bpm, steps / was.max(1e-9)));
        }
        let Some(&(_, bpm, _)) = now.first() else {
            return say(s, "Its sound is still being read: try again".into());
        };
        self.edit();
        for &(i, bpm, by) in &now {
            let c = &mut self.project.clips[i];
            let scaled = |t: u32| (f64::from(t) * by).round() as u32;
            c.set_ticks(c.at_ticks(), scaled(c.len_ticks()), scaled(c.offset_ticks()));
            c.fades = (scaled(c.fades.0 * STEP) / STEP, scaled(c.fades.1 * STEP) / STEP);
            (c.fit, c.tempo, c.speed) = (true, bpm, 1.0);
        }
        say(s, format!("{bars} bars long: {bpm:.1} BPM, in time with the song"));
    }

    /// Cuts each clip at its ticks of the song in `cuts`, and chooses the pieces; with `again` every piece plays
    /// from where its clip did. False when nothing was cut.
    fn cut_all(&mut self, s: &mut State, cuts: &[(usize, Vec<u32>)], again: bool) -> bool {
        let pieces = cuts.iter().map(|c| c.1.len() + 1).sum::<usize>();
        if pieces == cuts.len() {
            say(s, "Nothing there to cut it on".into());
            return false;
        }
        if pieces > MOST {
            say(s, format!("That is {pieces} pieces: pick wider lines"));
            return false;
        }
        self.edit();
        let clips = &mut self.project.clips;
        let before = clips.len();
        for (i, cuts) in cuts {
            let (from, made) = (clips[*i].offset_ticks(), clips.len());
            // From the last cut back, so the piece left at `i` is always the one still to cut.
            for &t in cuts.iter().rev() {
                if let Some((a, b)) = clips[*i].halves(t.saturating_sub(clips[*i].at_ticks())) {
                    clips[*i] = a;
                    clips.push(b);
                }
            }
            if again {
                clips[made..].iter_mut().for_each(|c| c.set_ticks(c.at_ticks(), c.len_ticks(), from));
            }
        }
        let mut all: Vec<usize> = cuts.iter().map(|c| c.0).collect();
        all.extend(before..self.project.clips.len());
        self.choose(all, self.clip);
        say(s, format!("{pieces} pieces"));
        true
    }

    /// Makes one clip of each run among clips `v` that plays on from piece to piece, as a chop left them or as a
    /// pattern laid end to end comes round.
    fn join_clips(&mut self, s: &mut State, v: &[usize]) {
        let p = &self.project;
        let mut order = v.to_vec();
        order.sort_by_key(|&i| (p.clips[i].track, p.clips[i].at_ticks()));
        // Each run becomes its first piece; the rest of it goes.
        let (mut runs, mut gone): (Vec<(usize, Clip)>, Vec<usize>) = (Vec::new(), Vec::new());
        for &i in &order {
            let whole = runs.last().and_then(|(_, a)| glued(p, a, &p.clips[i]));
            match (whole, runs.last_mut()) {
                (Some(whole), Some(run)) => {
                    run.1 = whole;
                    gone.push(i);
                }
                _ => runs.push((i, p.clips[i].clone())),
            }
        }
        if gone.is_empty() {
            return say(s, "None of them plays on from another".into());
        }
        self.edit();
        let left = runs.len();
        for (i, c) in runs {
            self.project.clips[i] = c;
        }
        let stays = |i: &usize| !gone.contains(i);
        let moved = |i: usize| i - gone.iter().filter(|&&g| g < i).count();
        let chosen: Vec<usize> = v.iter().copied().filter(stays).map(moved).collect();
        let lead = self.clip.filter(stays).map(moved);
        let mut at = 0;
        self.project.clips.retain(|_| {
            at += 1;
            !gone.contains(&(at - 1))
        });
        self.choose(chosen, lead);
        say(s, format!("{} joined into {left}", clips_of(v.len())));
    }

    /// Cuts the silences out of the audio clips among `v`: each becomes the stretches of it with something to hear,
    /// read from the waveform kept for drawing it. A stem or a take falls into its phrases.
    fn cut_silences(&mut self, s: &mut State, v: &[usize]) {
        let (mut parts, mut unread) = (Vec::new(), false);
        for &i in v {
            let c = &self.project.clips[i];
            let Kind::Audio(path) = &c.kind else { continue };
            let (Some(w), bpm) = self.list.waves.get(path, c.fit) else {
                unread = true;
                continue;
            };
            let per = playlist_wave::frames_per_step(&self.project, c, &w, bpm);
            let heard = sounding(c, &w, per);
            if heard != [(c.at_ticks(), c.end_ticks())] {
                parts.push((i, heard));
            }
        }
        let pieces = parts.iter().map(|p| p.1.len()).sum::<usize>();
        if parts.is_empty() || pieces > MOST {
            let none = if unread { "Its sound is still being read: try again" } else { "No silence in it to cut out" };
            return say(s, if pieces > MOST { format!("That is {pieces} pieces: too many") } else { none.into() });
        }
        self.edit();
        let before = self.project.clips.len();
        let mut gone = Vec::new();
        for (i, heard) in &parts {
            let whole = self.project.clips[*i].clone();
            let mut kept = heard.iter().map(|&(from, to)| part(&whole, from, to));
            match kept.next() {
                Some(first) => self.project.clips[*i] = first,
                None => gone.push(*i),
            }
            self.project.clips.extend(kept);
        }
        let mut all: Vec<usize> = parts.iter().map(|p| p.0).filter(|i| !gone.contains(i)).collect();
        all.extend(before..self.project.clips.len());
        // A clip with nothing to hear at all goes whole; those after it move up a place.
        gone.sort_unstable();
        for &i in gone.iter().rev() {
            self.project.clips.remove(i);
            all.iter_mut().filter(|k| **k > i).for_each(|k| *k -= 1);
        }
        self.choose(all, None);
        say(s, format!("{pieces} pieces with something to hear"));
    }

    /// Has the sounds of the audio clips among `v` listened to for their hits, off this thread.
    fn find_hits(&mut self, s: &mut State, v: &[usize]) {
        if self.list.hits.is_some() {
            return say(s, "Still listening for the last ones".into());
        }
        let sound = |c: &Clip| if let Kind::Audio(path) = &c.kind { Some(path.clone()) } else { None };
        let asked: Vec<Clip> =
            v.iter().map(|&i| self.project.clips[i].clone()).filter(|c| sound(c).is_some()).collect();
        let mut files: Vec<PathBuf> = asked.iter().filter_map(sound).collect();
        files.sort_unstable();
        files.dedup();
        if files.is_empty() {
            return say(s, "Only a sound has hits to cut on".into());
        }
        let found = Found::default();
        let put = found.clone();
        let listen = move || {
            let hits = files.into_iter().map(|f| (hits_of(&f), f)).collect();
            if let Ok(mut g) = put.lock() {
                *g = Some(hits);
            }
        };
        if std::thread::Builder::new().name("create-hits".into()).spawn(listen).is_err() {
            return say(s, "No room to listen for its hits just now".into());
        }
        self.list.hits = Some((found, asked));
        say(s, "Listening for its hits...".into());
    }

    /// Takes the hits found since the last frame and cuts on them the clips that asked, where they still stand as
    /// they did.
    pub(super) fn hits_tick(&mut self, s: &mut State) {
        let Some((found, asked)) = &self.list.hits else { return };
        if found.lock().map_or(true, |g| g.is_none()) {
            return;
        }
        // How long each sound is comes with its picture: one still being read is waited for.
        let waves = &mut self.list.waves;
        let unread = |c: &Clip| matches!(&c.kind, Kind::Audio(path) if waves.get(path, c.fit).0.is_none());
        if asked.iter().any(unread) && waves.busy() {
            return;
        }
        let Some((found, asked)) = self.list.hits.take() else { return };
        let Some(found) = found.lock().ok().and_then(|mut g| g.take()) else { return };
        let mut cuts: Vec<(usize, Vec<u32>)> = Vec::new();
        for was in &asked {
            let free = |i: &usize| !cuts.iter().any(|c| c.0 == *i) && self.project.clips[*i] == *was;
            let Some(i) = (0..self.project.clips.len()).find(free) else { continue };
            let Kind::Audio(path) = &was.kind else { continue };
            let Some((hits, _)) = found.iter().find(|f| f.1 == *path) else { continue };
            let (Some(w), bpm) = self.list.waves.get(path, was.fit) else { continue };
            let per = playlist_wave::frames_per_step(&self.project, was, &w, bpm);
            cuts.push((i, hit_cuts(was, hits, w.frames(), per)));
        }
        self.cut_all(s, &cuts, false);
    }

    /// Moves the starts of clips `v` to the nearest line of the snap; with `ends`, their ends too.
    fn clips_on_snap(&mut self, s: &mut State, v: &[usize], ends: bool) {
        let snap = self.move_snap().max(1);
        let near = |t: u32| (t + snap / 2) / snap * snap;
        let placed = |c: &Clip| {
            let at = near(c.at_ticks());
            (at, if ends { near(c.end_ticks()).saturating_sub(at).max(snap) } else { c.len_ticks() })
        };
        let clips = &self.project.clips;
        let off: Vec<usize> =
            v.iter().copied().filter(|&i| placed(&clips[i]) != (clips[i].at_ticks(), clips[i].len_ticks())).collect();
        if off.is_empty() {
            return say(s, "On the snap already".into());
        }
        self.edit();
        for &i in &off {
            let c = &mut self.project.clips[i];
            let (at, len) = placed(c);
            c.set_ticks(at, len, c.offset_ticks());
        }
        say(s, clips_of(off.len()) + " put on the snap");
    }

    /// Moves clips `v` together so the earliest starts at the cursor: a long way is one tap, not a drag across
    /// the song.
    fn clips_at_cursor(&mut self, s: &mut State, v: &[usize]) {
        let clips = &self.project.clips;
        let (from, to) = (v.iter().map(|&i| clips[i].at_ticks()).min().unwrap_or(0), self.cursor * STEP);
        if from == to {
            return say(s, "They start at the cursor already".into());
        }
        self.edit();
        for &i in v {
            let c = &mut self.project.clips[i];
            c.set_ticks(c.at_ticks() - from + to, c.len_ticks(), c.offset_ticks());
        }
        if let Some(i) = self.clip {
            self.show_clip(i);
        }
    }

    /// Gives the pattern clips among `v` the length their patterns have now, from the pattern's start: a pattern
    /// made longer or shorter since its clips were put down is heard whole again.
    fn whole_patterns(&mut self, s: &mut State, v: &[usize]) {
        let p = &self.project;
        let whole = |i: &usize| match p.clips[*i].kind {
            Kind::Pattern(n) => Some((*i, p.patterns.get(n)?.ticks())),
            _ => None,
        };
        let odd: Vec<(usize, u32)> = v
            .iter()
            .filter_map(whole)
            .filter(|&(i, len)| (p.clips[i].len_ticks(), p.clips[i].offset_ticks()) != (len, 0))
            .collect();
        if odd.is_empty() {
            return say(s, "As long as its pattern already".into());
        }
        self.edit();
        for &(i, len) in &odd {
            let c = &mut self.project.clips[i];
            c.set_ticks(c.at_ticks(), len, 0);
        }
        say(s, clips_of(odd.len()) + " as long as the pattern");
    }

    /// Lays clips `v` end to end on each of their tracks, from where the first of them starts: as they come, the
    /// last first, or shuffled. The slices of a break become another break; pieces left apart close up.
    fn clips_in_a_row(&mut self, s: &mut State, v: &[usize], order: Order) {
        let clips = &self.project.clips;
        let mut tracks: Vec<usize> = v.iter().map(|&i| clips[i].track).collect();
        tracks.sort_unstable();
        tracks.dedup();
        let mut dice = Dice::new();
        let mut moves: Vec<(usize, u32)> = Vec::new();
        for t in tracks {
            let mut row: Vec<usize> = v.iter().copied().filter(|&i| clips[i].track == t).collect();
            row.sort_by_key(|&i| clips[i].at_ticks());
            let Some(mut at) = row.first().map(|&i| clips[i].at_ticks()) else { continue };
            match order {
                Order::Kept => {}
                Order::Back => row.reverse(),
                Order::Mixed => dice.shuffle(&mut row),
            }
            for i in row {
                moves.push((i, at));
                at += clips[i].len_ticks();
            }
        }
        moves.retain(|&(i, at)| clips[i].at_ticks() != at);
        if moves.is_empty() {
            return say(s, "They lie that way already".into());
        }
        self.edit();
        for &(i, at) in &moves {
            let c = &mut self.project.clips[i];
            c.set_ticks(at, c.len_ticks(), c.offset_ticks());
        }
        say(s, clips_of(v.len()) + " end to end");
    }

    /// Where filling stops, in ticks, and what ends there: the loop region when it goes on past tick `to`, else
    /// the song.
    fn fill_end(&self, to: u32) -> (u32, &'static str) {
        let p = &self.project;
        match p.looped.map(|l| l.1 * STEP).filter(|&e| e > to) {
            Some(end) => (end, "loop region"),
            None => (p.song_steps() * STEP, "song"),
        }
    }

    /// Clips `v` again right after themselves, as often as it takes to reach the end; the last round is cut there.
    fn fill_with_clips(&mut self, s: &mut State, v: &[usize]) {
        let clips = &self.project.clips;
        let from = v.iter().map(|&i| clips[i].at_ticks()).min().unwrap_or(0);
        let to = v.iter().map(|&i| clips[i].end_ticks()).max().unwrap_or(0);
        let (end, what) = self.fill_end(to);
        let turn = to - from;
        if turn == 0 || end <= to {
            return say(s, "They reach the song's end: set a loop region past them to fill it".into());
        }
        let rounds = (end - to).div_ceil(turn);
        if rounds as usize * v.len() > MOST {
            return say(s, format!("That is {} clips: choose a longer stretch", rounds as usize * v.len()));
        }
        self.edit();
        let before = self.project.clips.len();
        for k in 1..=rounds {
            let mut copies: Vec<Clip> = v.iter().map(|&i| self.project.clips[i].clone()).collect();
            self.regroup(&mut copies);
            for mut c in copies {
                let at = c.at_ticks() + k * turn;
                if at >= end {
                    continue;
                }
                c.set_ticks(at, c.len_ticks(), c.offset_ticks());
                c.launched = false;
                let c = match c.halves(end - at) {
                    Some(cut) => cut.0,
                    None => c,
                };
                self.project.clips.push(c);
            }
        }
        let mut all = v.to_vec();
        all.extend(before..self.project.clips.len());
        self.choose(all, self.clip);
        say(s, format!("Repeated {rounds} times, to the end of the {what}"));
    }

    /// Clips `v` of `to`'s kind play it instead, each for as long as it did.
    fn swap_source(&mut self, s: &mut State, v: &[usize], to: &Kind) {
        let other = |c: &Clip| match (&c.kind, to) {
            (Kind::Pattern(a), Kind::Pattern(b)) => a != b && *b < self.project.patterns.len(),
            (Kind::Audio(a), Kind::Audio(b)) => a != b,
            _ => false,
        };
        let on: Vec<usize> = v.iter().copied().filter(|&i| other(&self.project.clips[i])).collect();
        if on.is_empty() {
            return;
        }
        self.edit();
        for &i in &on {
            let c = &mut self.project.clips[i];
            c.kind = to.clone();
            // The takes were of the sound it played, and so was the tempo found in it.
            c.takes.clear();
            c.tempo = 0.0;
            self.match_clip(s, i);
        }
        let name = self.clip_name(on[0]);
        say(s, format!("{} now {} {name}", clips_of(on.len()), if on.len() == 1 { "plays" } else { "play" }));
    }

    /// Gives the audio clips among `v` the gain that takes their sound's loudest sample to full level.
    fn level_clips(&mut self, s: &mut State, v: &[usize]) {
        let (mut gains, mut unread) = (Vec::new(), false);
        for &i in v {
            let Kind::Audio(path) = &self.project.clips[i].kind else { continue };
            let now = self.project.clips[i].gain;
            match self.list.waves.get(path, false).0.map(|w| w.top()) {
                Some(top) if top > 0.0 && (full(top) - now).abs() > 1e-3 => gains.push((i, full(top))),
                Some(_) => {}
                None => unread = true,
            }
        }
        let Some(&(_, gain)) = gains.first() else {
            return say(
                s,
                if unread { "Its sound is still being read: try again" } else { "At full level already" }.into(),
            );
        };
        self.edit();
        for &(i, g) in &gains {
            self.project.clips[i].gain = g;
        }
        let db = 20.0 * gain.log10();
        say(s, if gains.len() == 1 { format!("Gain {db:+.1} dB") } else { clips_of(gains.len()) + " at full level" });
    }

    /// Draws the leading audio clip's loudness as a line: an automation clip as long as it, on a free track, of
    /// the knob picked to be placed, high where the sound is loud. Turned upside down it ducks what it rides under
    /// the sound.
    fn line_from_sound(&mut self, s: &mut State) {
        let Some(c) = self.clip.and_then(|i| self.project.clips.get(i)).cloned() else { return };
        let Kind::Audio(path) = &c.kind else { return };
        let (Some(w), bpm) = self.list.waves.get(path, c.fit) else {
            return say(s, "Its sound is still being read: try again".into());
        };
        let per = playlist_wave::frames_per_step(&self.project, &c, &w, bpm);
        let secs = per / f64::from(w.rate()).max(1.0);
        let points = envelope(&c, &w, per, secs);
        let id = self.target();
        if points.is_empty() || self.project.knob(id).is_none() {
            return say(s, "Nothing to hear in it".into());
        }
        self.edit();
        let mut line = Clip::new(self.free_track(c.at, c.len + 1), c.at, c.len, Kind::Automation { param: id, points });
        line.set_ticks(c.at_ticks(), c.len_ticks(), 0);
        self.project.clips.push(line);
        let i = self.project.clips.len() - 1;
        self.choose(vec![i], Some(i));
        self.show_clip(i);
        say(s, format!("{} follows its loudness: Shapes > Upside down ducks it", self.knob_name(id)));
    }

    /// Deletes clips `v` and moves what comes later on each of their tracks earlier by the room they leave: no gap
    /// stays, and nothing is moved onto a clip that reached under one of them.
    fn close_gap(&mut self, s: &mut State, v: &[usize]) {
        self.edit();
        let clips = &mut self.project.clips;
        let span = |c: &Clip| (c.at_ticks(), c.end_ticks());
        let gone: Vec<(usize, (u32, u32))> = v.iter().map(|&i| (clips[i].track, span(&clips[i]))).collect();
        let mut at = 0;
        clips.retain(|_| {
            at += 1;
            !v.contains(&(at - 1))
        });
        let mut tracks: Vec<usize> = gone.iter().map(|g| g.0).collect();
        tracks.sort_unstable();
        tracks.dedup();
        for t in tracks {
            let kept: Vec<(u32, u32)> = clips.iter().filter(|c| c.track == t).map(span).collect();
            let room = apart(gone.iter().filter(|g| g.0 == t).map(|g| g.1).collect(), &kept);
            for c in clips.iter_mut().filter(|c| c.track == t) {
                let by: u32 = room.iter().filter(|r| r.1 <= c.at_ticks()).map(|r| r.1 - r.0).sum();
                c.set_ticks(c.at_ticks() - by, c.len_ticks(), c.offset_ticks());
            }
        }
        self.choose(Vec::new(), None);
        say(s, clips_of(v.len()) + " deleted, the gap closed");
    }

    /// The rows a clip's own list gets from here.
    pub(super) fn more_clip_rows(&self) -> Vec<Row> {
        let p = &self.project;
        let Some(lead) = self.clip.and_then(|i| p.clips.get(i)) else { return Vec::new() };
        let mut out = vec![
            more("Choose", Menu::More(Page::Choose)),
            more("Chop", Menu::More(Page::Chop)),
            more("Place", Menu::More(Page::Place)),
        ];
        match &lead.kind {
            Kind::Pattern(_) if p.patterns.len() > 1 => {
                out.push(more("Play another pattern", Menu::More(Page::Patterns)));
            }
            Kind::Audio(path) => {
                out.push(row("Full level", false, Sg::More(Mo::Level)));
                out.push(row("A line from its loudness", false, Sg::More(Mo::Follow)));
                if self.list.waves.peek(path).is_some() {
                    out.push(more("Its length in bars", Menu::More(Page::Bars)));
                }
                if self.has_form(lead) {
                    out.push(row("Mark its sections on the song", false, Sg::More(Mo::Marks)));
                    out.push(more("Its loops", Menu::More(Page::Loops)));
                }
                if let Some((name, _)) = self.picked.as_ref().filter(|x| x.1 != *path) {
                    out.push(row(format!("Play {name} instead"), false, Sg::More(Mo::Sound)));
                }
            }
            _ => {}
        }
        out
    }

    pub(super) fn more_rows(&self, s: &State, page: Page) -> Vec<Row> {
        let p = &self.project;
        let lead = self.clip.and_then(|i| p.clips.get(i));
        match page {
            Page::Choose => {
                let mut v = vec![row("Every clip  (Ctrl+A)", false, Sg::Clip(Ct::All))];
                if let Some(c) = lead {
                    v.extend([
                        row("Clips that play the same  (Shift+C)", false, Sg::More(Mo::Alike)),
                        row("All but these  (Shift+I)", false, Sg::More(Mo::Others)),
                        row(
                            "Clips of its track",
                            false,
                            Sg::Track(c.track.min(usize::from(u16::MAX)) as u16, Tr::Choose),
                        ),
                    ]);
                }
                v.push(more("By what they play", Menu::More(Page::Sources)));
                let what = if p.looped.is_some() { "the loop region" } else { "the cursor's bar" };
                if lead.is_some() {
                    v.push(row("Mute all but these", false, Sg::More(Mo::Only)));
                }
                if p.clips.iter().any(|c| c.mute) {
                    v.push(row("Unmute every clip", false, Sg::More(Mo::Unmute)));
                }
                v.extend([
                    row("Muted clips", false, Sg::More(Mo::Muted)),
                    row("Clips from the cursor on", false, Sg::More(Mo::After)),
                    row(format!("Clips in {what}"), false, Sg::Time(Tm::Choose)),
                ]);
                v
            }
            Page::Chop => {
                let audio = lead.is_some_and(|c| matches!(c.kind, Kind::Audio(_)));
                let lines = GRIDS.iter().filter(|g| match g.1 {
                    // With the snap off its lines are a tick apart: nothing to chop on.
                    Grid::Snap => self.move_snap() >= STEP / 2,
                    Grid::Marks => !p.markers.is_empty(),
                    Grid::Region => p.looped.is_some(),
                    Grid::Hits => audio,
                    Grid::Sections => lead.is_some_and(|c| self.has_form(c)),
                    _ => true,
                });
                let mut v: Vec<Row> = lines.map(|&(l, g)| row(l, false, Sg::More(Mo::Chop(g)))).collect();
                if audio {
                    v.push(row("Cut out its silences", false, Sg::More(Mo::Strip)));
                }
                if self.list.sel.len() > 1 {
                    v.push(row("Join what plays on", false, Sg::More(Mo::Join)));
                }
                if lead.is_some_and(|c| matches!(c.kind, Kind::Pattern(_) | Kind::Audio(_))) {
                    let rows = [("beat", Grid::Beat), ("half beat", Grid::Half), ("step", Grid::Step)];
                    v.extend(rows.map(|(l, g)| row(format!("Stutter by the {l}"), false, Sg::More(Mo::Stutter(g)))));
                }
                v
            }
            Page::Place => {
                let to = self.chosen_clips().iter().filter_map(|&i| p.clips.get(i)).map(Clip::end_ticks).max();
                let mut v = vec![
                    row("Start on the snap  (Q)", false, Sg::More(Mo::Snap(false))),
                    row("Start and end on the snap  (Shift+Q)", false, Sg::More(Mo::Snap(true))),
                    row("Start at the cursor", false, Sg::More(Mo::Here)),
                ];
                if lead.is_some_and(|c| matches!(c.kind, Kind::Pattern(_))) {
                    v.push(row("As long as its pattern", false, Sg::More(Mo::Whole)));
                }
                if self.list.sel.len() > 1 {
                    v.extend([
                        row("End to end", false, Sg::More(Mo::Row(Order::Kept))),
                        row("End to end, the last first", false, Sg::More(Mo::Row(Order::Back))),
                        row("End to end, shuffled", false, Sg::More(Mo::Row(Order::Mixed))),
                    ]);
                }
                // What makes more of them, then what takes them away, last.
                let end = self.fill_end(to.unwrap_or(0)).1;
                v.extend([
                    row(format!("Repeat to the end of the {end}"), false, Sg::More(Mo::Fill)),
                    row("Delete and close the gap  (Shift+Del)", false, Sg::More(Mo::Close)),
                ]);
                v
            }
            Page::Chords => {
                let mut v: Vec<Row> = progressions(p)
                    .into_iter()
                    .enumerate()
                    .map(|(n, names)| row(names.join("  "), false, Sg::More(Mo::Chords(n as u8))))
                    .collect();
                if lead.is_some_and(|c| matches!(c.kind, Kind::Pattern(_))) {
                    v.push(row("Name the chords this clip plays", false, Sg::More(Mo::ReadChords)));
                }
                if p.markers.iter().any(|m| chord_of(&m.name).is_some()) {
                    let on = p.channels.get(self.channel).map_or("", |c| c.name.as_str());
                    v.push(row(format!("Play the markers' chords on {on}"), false, Sg::More(Mo::PlayChords)));
                }
                v
            }
            Page::Find => {
                let caret = if matches!(self.naming, Some((Named::Action, _))) { "|" } else { "" };
                let typed = format!("Find: {}{caret}", self.list.finder.query);
                let mut v = vec![row(typed, false, Sg::More(Mo::FindOn))];
                v.extend(self.found_rows(s));
                v
            }
            Page::Bars => {
                let Some(c) = lead else { return Vec::new() };
                let Kind::Audio(path) = &c.kind else { return Vec::new() };
                let Some(w) = self.list.waves.peek(path) else { return Vec::new() };
                let fits = BARS.iter().filter_map(|&n| Some((n, loop_tempo(p, c, &w, n)?.0)));
                fits.map(|(n, bpm)| {
                    let on = c.fit && (c.tempo - bpm).abs() < 0.05;
                    let bars = if n == 1 { "1 bar".into() } else { format!("{n} bars") };
                    row(format!("{bars}: {bpm:.1} BPM"), on, Sg::More(Mo::Bars(n)))
                })
                .collect()
            }
            Page::Loops => {
                let form = lead.filter(|c| self.has_form(c)).and_then(|_| self.list.form.as_ref()?.1.as_ref());
                let loops = form.map_or(Vec::new(), |f| best_loops(f));
                let named = |n: usize, lp: &structure::Loop| {
                    let of = match lp.take {
                        structure::Take::Full => "",
                        structure::Take::Drums => ", good for its drums",
                        structure::Take::Instrumental => ", good without its voice",
                        structure::Take::Acapella => ", good for its voice",
                    };
                    row(format!("{} bars from bar {}{of}", lp.bars, lp.from + 1), false, Sg::More(Mo::Loop(n as u8)))
                };
                loops.iter().enumerate().map(|(n, lp)| named(n, lp)).collect()
            }
            Page::Sources => {
                let all = sources(p).into_iter().enumerate().take(usize::from(u16::MAX));
                all.map(|(n, (kind, count))| {
                    let label = format!("{}  x{count}", self.kind_name(s, &kind));
                    let colour = if let Kind::Pattern(k) = kind { tint(p.patterns[k].colour) } else { 0 };
                    let on = lead.is_some_and(|c| same(&c.kind, &kind));
                    Row { tint: colour, ..row(label, on, Sg::More(Mo::Source(n as u16))) }
                })
                .collect()
            }
            Page::Patterns => {
                let now = lead.and_then(|c| if let Kind::Pattern(n) = c.kind { Some(n) } else { None });
                let rows = p.patterns.iter().enumerate().take(usize::from(u16::MAX));
                rows.map(|(i, x)| Row {
                    tint: tint(x.colour),
                    ..row(&*x.name, now == Some(i), Sg::More(Mo::Play(i as u16)))
                })
                .collect()
            }
        }
    }
}

/// Chance for a shuffle, new at every press.
struct Dice(u64);

impl Dice {
    fn new() -> Self {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        Dice(now.map_or(1, |d| d.as_nanos() as u64) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// `v` in an order it did not have, each as likely as another.
    fn shuffle(&mut self, v: &mut [usize]) {
        let was = v.to_vec();
        for k in (1..v.len()).rev() {
            v.swap(k, (self.next() % (k as u64 + 1)) as usize);
        }
        if v == was.as_slice() {
            v.rotate_left(1);
        }
    }
}

/// "1 clip", "3 clips".
fn clips_of(n: usize) -> String {
    format!("{n} clip{}", if n == 1 { "" } else { "s" })
}

/// The progressions offered in the song's key, each as the names of its four chords.
fn progressions(p: &Project) -> Vec<Vec<String>> {
    let chords = offered(p.root, p.scale).0;
    let minor = chords.first().is_some_and(|c| c.name.ends_with('m'));
    let named = |steps: &[usize; 4]| steps.iter().filter_map(|&d| Some(chords.get(d)?.name.clone())).collect();
    PROGRESSIONS[usize::from(minor)].iter().map(named).filter(|names: &Vec<String>| names.len() == 4).collect()
}

/// A chord: its root from C and its steps over it.
type Chord = (u8, &'static [u8]);

/// The key a word starts with, from C ("F#", "Bb", "A"), and what comes after it.
fn key_of(word: &str) -> Option<(u8, &str)> {
    let letter = word.chars().next().filter(|c| ('A'..='G').contains(c))?;
    let natural = NAMES.iter().position(|n| n.len() == 1 && n.starts_with(letter))? as i32;
    let (bent, rest) = match word[1..].chars().next() {
        Some('#') => (1, &word[2..]),
        Some('b') => (-1, &word[2..]),
        _ => (0, &word[1..]),
    };
    Some(((natural + bent).rem_euclid(12) as u8, rest))
}

/// The chord a marker's name ends in ("Am", "Verse F#m7", "Bb"; "C/E" is C whatever its bass).
fn chord_of(name: &str) -> Option<Chord> {
    let word = name.split_whitespace().next_back()?;
    let (chord, bass) = word.split_once('/').map_or((word, None), |(c, b)| (c, Some(b)));
    if bass.is_some_and(|b| !matches!(key_of(b), Some((_, "")))) {
        return None;
    }
    let (root, rest) = key_of(chord)?;
    Some((root, KNOWN.iter().find(|k| k.1 == rest)?.0))
}

/// A marker's name without the chord it ends in: the section it names, if any.
fn section_of(name: &str) -> &str {
    match (chord_of(name), name.rsplit_once(char::is_whitespace)) {
        (Some(_), Some((section, _))) => section.trim_end(),
        (Some(_), None) => "",
        _ => name,
    }
}

/// The keys of the chord of `steps` over `root` (from C), turned and set in the octave that brings them nearest
/// to `about`, so one chord leads into the next with little movement.
fn voiced(root: u8, steps: &[u8], about: i32) -> Vec<i32> {
    let close: Vec<i32> = steps.iter().map(|&s| 48 + i32::from(root) + i32::from(s)).collect();
    let middle = |keys: &[i32]| keys.iter().sum::<i32>() / keys.len().max(1) as i32;
    let mut best = close.clone();
    for turn in 0..close.len() {
        for octave in [-12, 0, 12] {
            let mut keys: Vec<i32> = close.iter().map(|k| k + octave).collect();
            keys[..turn].iter_mut().for_each(|k| *k += 12);
            keys.sort_unstable();
            if (middle(&keys) - about).abs() < (middle(&best) - about).abs() {
                best = keys;
            }
        }
    }
    best
}

/// What a clip plays, to tell the clips of one thing by: a pattern's or an FX device's place, a file, a knob.
#[derive(PartialEq, Eq, Hash)]
enum Plays<'a> {
    Pattern(usize),
    Audio(&'a Path),
    Knob(ParamId),
    Cue(usize),
}

fn plays(kind: &Kind) -> Plays<'_> {
    match kind {
        Kind::Pattern(n) => Plays::Pattern(*n),
        Kind::Audio(path) => Plays::Audio(path),
        Kind::Automation { param, .. } => Plays::Knob(*param),
        Kind::Cue(d) => Plays::Cue(*d),
    }
}

/// Whether two clips play the same thing: one pattern, one file, one device's cue, or ride one knob.
fn same(a: &Kind, b: &Kind) -> bool {
    plays(a) == plays(b)
}

/// Clips `a` and `b` as one, when `b` starts where `a` ends on its track and plays on from where `a` stops (a
/// pattern may have come round), alike in all else: the inverse of a cut.
fn glued(p: &Project, a: &Clip, b: &Clip) -> Option<Clip> {
    // A fade where they meet was made to be heard: such two stay apart.
    let meet = a.track == b.track && b.at_ticks() == a.end_ticks() && (a.fades.1, b.fades.0) == (0, 0);
    if !meet || !same(&a.kind, &b.kind) {
        return None;
    }
    let (la, lb) = (a.len_ticks(), b.len_ticks());
    let mut whole = a.clone();
    whole.set_ticks(a.at_ticks(), la + lb, a.offset_ticks());
    whole.fades.1 = b.fades.1;
    match (&a.kind, &b.kind) {
        (Kind::Automation { param, points: first }, Kind::Automation { points: second, .. }) => {
            let share = la as f32 / (la + lb) as f32;
            let mut points: Vec<Point> = first.iter().map(|q| Point { at: q.at * share, ..*q }).collect();
            let rest = second.iter().map(|q| Point { at: share + q.at * (1.0 - share), ..*q });
            // Where a cut left a point on each side of it, the later one carries the line on.
            let seam = |x: &Point, y: &Point| (x.at - y.at).abs() < 1e-5 && x.level == y.level;
            if let (Some(x), Some(y)) = (points.last(), rest.clone().next())
                && seam(x, &y)
            {
                points.pop();
            }
            points.extend(rest);
            whole.kind = Kind::Automation { param: *param, points };
        }
        _ => {
            let turn = match a.kind {
                Kind::Pattern(n) => p.patterns.get(n).map_or(0, Pattern::ticks),
                _ => 0,
            };
            let (stops, starts) = (a.offset_ticks() + la, b.offset_ticks());
            if stops != starts && (turn == 0 || stops % turn != starts % turn) {
                return None;
            }
        }
    }
    // `b` with what joining changes laid over it is the whole clip only when nothing else of it differs.
    let mut like = b.clone();
    (like.at, like.len, like.offset, like.fine) = (whole.at, whole.len, whole.offset, whole.fine);
    (like.fades, like.kind) = (whole.fades, whole.kind.clone());
    (like == whole).then_some(whole)
}

/// What the song can play, each once with how many clips play it: every pattern, then the sounds, knobs and cues
/// its clips have, in the order they first come. One pass over the clips, however many there are.
fn sources(p: &Project) -> Vec<(Kind, usize)> {
    let mut out: Vec<(Kind, usize)> = (0..p.patterns.len()).map(|n| (Kind::Pattern(n), 0)).collect();
    let mut places: HashMap<Plays, usize> = HashMap::new();
    for c in &p.clips {
        let n = match &c.kind {
            Kind::Pattern(n) => *n,
            kind => *places.entry(plays(kind)).or_insert_with(|| {
                out.push((
                    match kind {
                        Kind::Automation { param, .. } => Kind::Automation { param: *param, points: Vec::new() },
                        kind => kind.clone(),
                    },
                    0,
                ));
                out.len() - 1
            }),
        };
        if let Some(of) = out.get_mut(n) {
            of.1 += 1;
        }
    }
    out
}

/// The ticks of the song inside clip `c` that `grid`'s lines fall on, in order; bars and beats follow the metre
/// lane, the snap is `snap` ticks.
fn cuts(p: &Project, c: &Clip, grid: Grid, snap: u32) -> Vec<u32> {
    let (from, to) = (c.at_ticks(), c.end_ticks());
    let every = |g: u32| (from / g + 1..to.div_ceil(g)).map(|k| k * g).collect();
    match grid {
        Grid::Bar | Grid::Beat => {
            let beats = p.beats(i64::from(from / STEP), i64::from(to.div_ceil(STEP)));
            let lines = beats.iter().filter(|b| b.1 || grid == Grid::Beat).map(|b| b.0 as u32 * STEP);
            lines.filter(|t| (from + 1..to).contains(t)).collect()
        }
        Grid::Half => every(PPQ / 2),
        Grid::Step => every(STEP),
        Grid::Snap if snap >= STEP / 2 => every(snap),
        Grid::Marks => p.markers.iter().map(|m| m.at * STEP).filter(|t| (from + 1..to).contains(t)).collect(),
        Grid::Region => {
            let ends = p.looped.map_or([0, 0], |l| [l.0 * STEP, l.1 * STEP]);
            ends.into_iter().filter(|t| (from + 1..to).contains(t)).collect()
        }
        // Hits are listened for and sections looked up first: see `Create::find_hits` and `cut_sections`.
        Grid::Snap | Grid::Hits | Grid::Sections => Vec::new(),
    }
}

/// The frames of the file at `path` where a hit starts; none when it will not decode.
fn hits_of(path: &Path) -> Vec<usize> {
    let Ok(t) = sugar_decode::file(path) else { return Vec::new() };
    let (left, right) = t.frames.iter().map(|f| (f[0], f[1])).unzip();
    Onsets::find(&Sample::stereo(t.rate as f32, left, right)).at(SENSE)
}

/// The ticks of the song inside clip `c` where the hits at frames `hits` of its file are heard, the file `frames`
/// long and played `per` frames a step. Those too near an end or each other for a piece between are left out.
fn hit_cuts(c: &Clip, hits: &[usize], frames: usize, per: f64) -> Vec<u32> {
    let (from, to) = (f64::from(c.at_ticks()), f64::from(c.end_ticks()));
    let least = f64::from(LEAST);
    let heard = |&h: &usize| {
        // Backwards, the end of the file is heard first.
        let played = if c.reverse { frames.checked_sub(h)? } else { h };
        let t = from + (played as f64 / per.max(1e-9) * f64::from(STEP) - f64::from(c.offset_ticks())).round();
        (t >= from + least && t + least <= to).then_some(t as u32)
    };
    let mut out: Vec<u32> = hits.iter().filter_map(heard).collect();
    out.sort_unstable();
    out.dedup_by(|later, kept| *later - *kept < LEAST);
    out
}

/// The stretches of `spans` that none of `kept` lies over, joined where they meet, in order.
fn apart(mut spans: Vec<(u32, u32)>, kept: &[(u32, u32)]) -> Vec<(u32, u32)> {
    spans.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (mut from, to) in spans {
        from = from.max(out.last().map_or(0, |l| l.1));
        let mut over: Vec<(u32, u32)> = kept.iter().copied().filter(|k| k.0 < to && k.1 > from).collect();
        over.sort_unstable();
        for (a, z) in over.into_iter().chain([(to, to)]) {
            if a > from {
                match out.last_mut().filter(|l| l.1 == from) {
                    Some(l) => l.1 = a,
                    None => out.push((from, a)),
                }
            }
            from = from.max(z);
        }
    }
    out
}

/// The loudness of clip `c` along its length as the points of a line, 0 to 1 of its loudest: the loudest sample of
/// each stretch, falling away as a sound dies once it has gone, and only the points the shape needs. `w` is its
/// sound, played `per` frames a step, a step `secs` seconds long.
fn envelope(c: &Clip, w: &Peaks, per: f64, secs: f64) -> Vec<Point> {
    let steps = f64::from(c.len_ticks()) / f64::from(STEP);
    let count = ((steps * ENVELOPE.0 as f64).ceil() as usize).clamp(1, ENVELOPE.1);
    let each = steps * per / count as f64;
    let first = f64::from(c.offset_ticks()) / f64::from(STEP) * per;
    // What is left of the level after one point's time with nothing heard.
    let fall = 0.5f64.powf(steps * secs / count as f64 / FALL) as f32;
    let mut level = 0.0f32;
    let mut moves: Vec<(f32, f32)> = Vec::with_capacity(count + 1);
    for k in 0..=count {
        let (a, b) = ((first + k as f64 * each) as usize, (first + (k + 1) as f64 * each) as usize);
        let (a, b) = if c.reverse { (w.frames().saturating_sub(b), w.frames().saturating_sub(a)) } else { (a, b) };
        let [low, high] = if b > a { w.span(a, b) } else { [0.0, 0.0] };
        level = high.max(-low).max(level * fall);
        moves.push((k as f32 / count as f32, level));
    }
    let top = moves.iter().fold(0.0f32, |m, x| m.max(x.1));
    if top <= 0.0 {
        return Vec::new();
    }
    moves.iter_mut().for_each(|m| m.1 /= top);
    let kept = djsugar_studio::automation::thinned(&moves, NEAR);
    kept.into_iter().map(|(at, level)| Point::new(at, level)).collect()
}

/// The stretches of clip `c` with something to hear, as ticks of the song: silences of [`QUIET`] seconds or more
/// are left out, a little kept before each sound and after it. `w` is its sound, played `per` frames a step.
fn sounding(c: &Clip, w: &Peaks, per: f64) -> Vec<(u32, u32)> {
    let rate = f64::from(w.rate()).max(1.0);
    let look = (rate * LOOK).max(1.0);
    let first = f64::from(c.offset_ticks()) / f64::from(STEP) * per;
    let count = (f64::from(c.len_ticks()) / f64::from(STEP) * per / look).ceil() as usize;
    let loud = |k: usize| {
        let (a, b) = ((first + k as f64 * look) as usize, (first + (k + 1) as f64 * look) as usize);
        // Backwards the end of the file is heard first.
        let (a, b) = if c.reverse { (w.frames().saturating_sub(b), w.frames().saturating_sub(a)) } else { (a, b) };
        b > a && w.span(a, b) != [0.0, 0.0]
    };
    let looks = |secs: f64| (secs / LOOK).round() as usize;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for k in (0..count).filter(|&k| loud(k)) {
        match runs.last_mut() {
            // The room kept round two sounds may meet as well: then they are one.
            Some(run) if k < run.1 + looks(QUIET).max(looks(BEFORE) + looks(AFTER)) => run.1 = k + 1,
            _ => runs.push((k, k + 1)),
        }
    }
    let tick = |k: usize| c.at_ticks() + (k as f64 * look / per.max(1e-9) * f64::from(STEP)).round() as u32;
    let stretch = |&(from, to): &(usize, usize)| {
        let (from, to) = (tick(from.saturating_sub(looks(BEFORE))), tick((to + looks(AFTER)).min(count)));
        (from, to.min(c.end_ticks()))
    };
    runs.iter().map(stretch).filter(|r| r.1 > r.0).collect()
}

/// The stretch of clip `c` from tick `from` to `to` of the song, playing what the clip does there.
fn part(c: &Clip, from: u32, to: u32) -> Clip {
    let ends = c.halves(to.saturating_sub(c.at_ticks())).map_or_else(|| c.clone(), |h| h.0);
    ends.halves(from.saturating_sub(c.at_ticks())).map_or(ends, |h| h.1)
}

/// The tempo the sound `w` of clip `c` has when the whole of it is `bars` bars of the metre where the clip stands,
/// and the steps those bars are; none when that is no tempo a loop has.
fn loop_tempo(p: &Project, c: &Clip, w: &Peaks, bars: u8) -> Option<(f32, f64)> {
    let secs = w.frames() as f64 / f64::from(w.rate()).max(1.0);
    let (n, d) = p.sig_at(c.at);
    let steps = f64::from(bars) * f64::from(n) * 16.0 / f64::from(d.max(1));
    // A beat is four steps.
    let bpm = steps / 4.0 * 60.0 / secs.max(1e-3);
    (LOOP_TEMPOS.0..=LOOP_TEMPOS.1).contains(&bpm).then_some((bpm as f32, steps))
}

/// The loops Flow found in a song, the best first, as many as are offered.
fn best_loops(form: &Structure) -> Vec<structure::Loop> {
    let mut loops = form.loops.clone();
    loops.sort_by(|a, b| b.score.total_cmp(&a.score));
    loops.truncate(LOOPS);
    loops
}

/// The ticks of the song inside clip `c` where a section of its song starts, each with the section, the song read
/// as `form` and heard as `w`, the clip playing `per` frames of it a step.
fn section_cuts(c: &Clip, form: &Structure, w: &Peaks, per: f64) -> Vec<(u32, Label)> {
    let frame = |bar: usize| (form.seconds(bar) * f64::from(w.rate())).max(0.0) as usize;
    // Backwards a section is entered at its end.
    let starts: Vec<usize> = form.sections.iter().map(|x| frame(if c.reverse { x.to } else { x.from })).collect();
    let cuts = hit_cuts(c, &starts, w.frames(), per);
    cuts.into_iter().filter_map(|t| Some((t, label_at(c, t + LEAST, form, w, per)?))).collect()
}

/// The section of its song clip `c` plays at tick `tick` of the song.
fn label_at(c: &Clip, tick: u32, form: &Structure, w: &Peaks, per: f64) -> Option<Label> {
    let played = f64::from(tick.saturating_sub(c.at_ticks()) + c.offset_ticks()) / f64::from(STEP) * per;
    let frame = if c.reverse { w.frames() as f64 - played } else { played };
    form.at(frame / f64::from(w.rate()).max(1.0)).map(|x| x.label)
}

/// The gain that takes a sound whose loudest sample is `top` to full level, as far as a clip's gain goes.
fn full(top: f32) -> f32 {
    (1.0 / top.max(1e-6)).min(LOUDEST)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{paint_at, tap};
    use super::*;

    const DESK: (f32, f32) = (1600.0, 1000.0);
    const SHIFT: Mods = Mods { ctrl: false, shift: true, alt: false, meta: false };
    const CTRL: Mods = Mods { ctrl: true, shift: false, alt: false, meta: false };
    const NONE: Mods = Mods { ctrl: false, shift: false, alt: false, meta: false };

    fn song(clips: Vec<Clip>) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = SONG;
        s.create.project.clips = clips;
        paint_at(&mut s, DESK.0, DESK.1);
        s
    }

    /// The row that does `m` picked by touch from the list `menu`, which holds it.
    fn pick(s: &mut State, menu: Menu, m: Mo) {
        s.create.open_menu(menu, (300.0, 200.0));
        paint_at(s, DESK.0, DESK.1);
        let act = Cr::Song(Sg::More(m));
        let n = s.create.list.rows.iter().position(|r| r.act == act).unwrap_or_else(|| panic!("{m:?} is in {menu:?}"));
        tap(s, Cr::Song(Sg::Row(n as u16)));
        paint_at(s, DESK.0, DESK.1);
    }

    fn places(s: &State) -> Vec<(usize, u32, u32)> {
        let mut v: Vec<_> = s.create.project.clips.iter().map(|c| (c.track, c.at_ticks(), c.len_ticks())).collect();
        v.sort_unstable();
        v
    }

    fn pattern(track: usize, at: u32, len: u32) -> Clip {
        Clip::new(track, at, len, Kind::Pattern(0))
    }

    #[test]
    fn a_clip_is_chopped_on_bars_beats_and_the_snap_and_its_pieces_play_on() {
        let mut s = song(vec![pattern(0, 8, 40), pattern(1, 0, 16)]);
        s.create.choose(vec![0], Some(0));
        pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Bar));
        assert_eq!(places(&s), [(0, 192, 192), (0, 384, 384), (0, 768, 384), (1, 0, 384)], "cut at bars 2 and 3");
        let offsets: Vec<u32> =
            s.create.project.clips.iter().filter(|c| c.track == 0).map(Clip::offset_ticks).collect();
        assert_eq!(offsets.iter().copied().max(), Some(576), "each piece plays on from where it was cut");
        assert_eq!(s.create.chosen_clips().len(), 3, "the pieces are chosen, for the next thing done to them");
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(places(&s), [(0, 192, 960), (1, 0, 384)], "one step back for the whole chop");

        // A bar of three beats from step 16: beats and bars follow the metre.
        s.create.project.metre = vec![(16, (3, 4))];
        s.create.choose(vec![0], Some(0));
        pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Bar));
        let starts: Vec<u32> = places(&s).iter().filter(|c| c.0 == 0).map(|c| c.1 / STEP).collect();
        assert_eq!(starts, [8, 16, 28, 40], "bars of three beats after the change");
        s.create_key(Key::Char('z'), CTRL);
        s.create.choose(vec![1], Some(1));
        pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Beat));
        assert_eq!(places(&s).iter().filter(|c| c.0 == 1).count(), 4, "a bar of four is four beats");

        // The song's markers, where it has any.
        assert!(!s.create.more_rows(&s, Page::Chop).iter().any(|r| r.act == Cr::Song(Sg::More(Mo::Chop(Grid::Marks)))));
        s.create.project.markers =
            [0, 12, 30, 48].iter().map(|&at| crate::create::Marker { at, name: "Part".into() }).collect();
        s.create.choose(vec![0], Some(0));
        pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Marks));
        let starts: Vec<u32> = places(&s).iter().filter(|c| c.0 == 0).map(|c| c.1 / STEP).collect();
        assert_eq!(starts, [8, 12, 30], "a piece a section; the markers at its ends cut nothing");
        s.create_key(Key::Char('z'), CTRL);

        // The loop region's two ends: what is inside it becomes a clip of its own.
        s.create.project.looped = Some((12, 20));
        s.create.choose(vec![0, 1], Some(0));
        pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Region));
        let starts: Vec<u32> = places(&s).iter().filter(|c| c.0 == 0).map(|c| c.1 / STEP).collect();
        assert_eq!(starts, [8, 12, 20]);
        assert_eq!(places(&s).iter().filter(|c| c.0 == 1).count(), 4, "a piece neither end crosses is left as it is");
        s.create_key(Key::Char('z'), CTRL);
        s.create.project.looped = None;

        // The snap's own lines, and none when it is off.
        s.create.list.snap = 2;
        s.create.choose(vec![0], Some(0));
        pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Snap));
        assert_eq!(places(&s).iter().filter(|c| c.0 == 0).count(), 5, "half notes over ten beats");
        s.create.list.snap = super::super::playlist::SNAPS_OF_SONG.len() - 1;
        assert!(!s.create.more_rows(&s, Page::Chop).iter().any(|r| r.act == Cr::Song(Sg::More(Mo::Chop(Grid::Snap)))));
    }

    /// The lists of this file as pictures on a landscape phone and a desktop, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn more_shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let sizes = [("phone", 2316u32, 1080u32, 2.6f32), ("upright", 1080, 2316, 2.6), ("desktop", 1920, 1080, 1.0)];
        for (tag, w, h, scale) in sizes {
            let pages = [
                ("clip", Menu::Clip),
                ("choose", Menu::More(Page::Choose)),
                ("chop", Menu::More(Page::Chop)),
                ("place", Menu::More(Page::Place)),
                ("patterns", Menu::More(Page::Patterns)),
                ("find", Menu::More(Page::Find)),
            ];
            for (name, menu) in pages {
                let size = (w as f32 / scale, h as f32 / scale);
                let mut s = State::new(None, |_| None, None, 48_000);
                s.view = View::Create;
                s.create.section = SONG;
                s.create.project = crate::create::template(2);
                let audio = Clip::new(1, 16, 32, Kind::Audio("Break.wav".into()));
                s.create.project.clips = vec![pattern(0, 0, 16), audio, pattern(0, 32, 16), pattern(2, 16, 48)];
                for n in ["Verse", "Chorus", "Fill"] {
                    let k = s.create.project.add_pattern();
                    s.create.project.patterns[k].name = n.into();
                }
                paint_at(&mut s, size.0, size.1);
                let lead = if name == "patterns" { 0 } else { 1 };
                s.create.choose(vec![lead, 2], Some(lead));
                s.create.list.finder.query = "end".into();
                s.create.open_menu(menu, (size.0 * 0.3, size.1 * 0.25));
                // As it stands once it has faded in.
                s.create.list.menu_since = None;
                paint_at(&mut s, size.0, size.1);
                super::super::tests::shot(&mut s, (w, h, scale), &format!("{dir}/more_{name}_{tag}.ppm"));
            }
        }
    }

    /// Every action of this file on songs made by chance, with clips chosen by chance: none may leave a clip of no
    /// length, choose a clip that is not there, or change the song in more or less than one step of undo.
    #[test]
    fn whatever_is_done_to_whatever_song_is_one_step_of_undo_and_leaves_it_whole() {
        use structure::{Loop, Section, Take};
        let dir = std::env::temp_dir().join(format!("create-whatever-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("take.wav");
        // Six seconds with a second of silence in them, read as a song of three sections with a loop.
        let voice = |i: usize| if (16_000..24_000).contains(&i) { 0.0 } else { (i as f32 * 0.3).sin() * 0.4 };
        let flat: Vec<f32> = (0..8_000 * 6).flat_map(|i| [voice(i); 2]).collect();
        std::fs::write(&real, crate::sounds::wav(2, 8_000, &flat)).unwrap();
        let part = |from, to, label| Section {
            from,
            to,
            label,
            confidence: 1.0,
            group: 0,
            energy: 0.5,
            vocal: 0.0,
            edge: None,
            lines: (0, 0),
        };
        let sections = vec![part(0, 1, Label::Intro), part(1, 2, Label::Verse), part(2, 3, Label::Drop)];
        let loops = vec![Loop { from: 1, bars: 1, take: Take::Full, score: 0.9 }];
        let form = Arc::new(Structure { bar: 2.0, first: 0.0, sections, loops, ..Structure::default() });
        let mut s = song(Vec::new());
        s.create.list.waves.get(&real, false);
        let from = std::time::Instant::now();
        while s.create.list.waves.busy() && from.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            s.create.list.waves.collect();
        }
        assert!(s.create.list.waves.peek(&real).is_some(), "the take is read");
        s.create.list.form = Some((real.clone(), Some(form), crate::clock::now()));
        s.create.project.add_pattern();
        s.create.project.add_pattern();
        s.create.project.patterns[1].resize(32);
        let mut dice = Dice(0x5eed_1234_abcd_ef01);
        let mut roll = |n: u64| (dice.next() >> 11) % n;
        let grids =
            [Grid::Bar, Grid::Beat, Grid::Half, Grid::Step, Grid::Snap, Grid::Marks, Grid::Region, Grid::Sections];
        let orders = [Order::Kept, Order::Back, Order::Mixed];
        let mut decoded = render::Decoded::default();
        let mut changed = 0;
        for round in 0..900 {
            let kind = |k: u64, n: u64| match k {
                0 | 1 => Kind::Pattern(n as usize % 3),
                2 => Kind::Audio(if n % 3 == 0 { "nowhere/b.wav".into() } else { real.clone() }),
                _ => Kind::Automation {
                    param: ParamId::new(n as u16 % 2, Slot::Strip, STRIP_GAIN),
                    points: (0..n % 4).map(|q| crate::create::Point::new(q as f32 / 4.0, 0.5)).collect(),
                },
            };
            let clips: Vec<Clip> = (0..1 + roll(12))
                .map(|_| {
                    let mut c = Clip::new(roll(4) as usize, 0, 1, kind(roll(4), roll(8)));
                    c.set_ticks(roll(96 * 24) as u32, 1 + roll(48 * 24) as u32, roll(8 * 24) as u32);
                    (c.group, c.mute, c.fit, c.reverse) = (roll(3) as u32, roll(4) == 0, roll(3) == 0, roll(5) == 0);
                    c.fades = (roll(3) as u32, roll(3) as u32);
                    c
                })
                .collect();
            let p = &mut s.create.project;
            p.clips = clips;
            p.tracks.clear();
            p.track_mut(1).fixed = roll(4) == 0;
            p.looped = (roll(2) == 0).then(|| (roll(40) as u32, 40 + roll(80) as u32));
            p.markers = (0..roll(4)).map(|k| Marker { at: 8 + 24 * k as u32, name: "Part".into() }).collect();
            p.metre = if roll(3) == 0 { vec![(32, (3, 4))] } else { Vec::new() };
            s.create.history = crate::create::History::default();
            (s.create.cursor, s.create.list.snap) = (roll(120) as u32, roll(8) as usize);
            s.create.picked = (roll(2) == 0).then(|| ("B".into(), "nowhere/b.wav".into()));
            let all = s.create.project.clips.len();
            let chosen: Vec<usize> = (0..all).filter(|_| roll(2) == 0).collect();
            let lead = chosen.first().copied();
            s.create.choose(chosen, lead);
            let m = match roll(31) {
                0 => Mo::Alike,
                1 => Mo::Muted,
                2 => Mo::Others,
                3 => Mo::After,
                4 => Mo::Source(roll(7) as u16),
                5..=7 => Mo::Chop(grids[roll(grids.len() as u64) as usize]),
                8 => Mo::Stutter(grids[roll(4) as usize]),
                9 => Mo::Join,
                10 => Mo::Strip,
                11 => Mo::Snap(roll(2) == 0),
                12 => Mo::Here,
                13 => Mo::Whole,
                14 => Mo::Row(orders[roll(3) as usize]),
                15 => Mo::Fill,
                16 => Mo::Play(roll(4) as u16),
                17 => Mo::Sound,
                18 => Mo::Level,
                19 => Mo::Marks,
                20 => Mo::Loop(roll(3) as u8),
                21 => Mo::Bars(1 << roll(5)),
                22 => Mo::Chop(Grid::Sections),
                23 => Mo::Strip,
                24 => Mo::Loop(0),
                25 => Mo::Follow,
                26 => Mo::Only,
                27 => Mo::Unmute,
                28 => Mo::Chords(roll(6) as u8),
                29 => Mo::PlayChords,
                _ => Mo::Close,
            };
            let before = s.create.project.clone();
            s.with_create(|c, s| c.more_do(s, m));
            let after = s.create.project.clone();
            let n = after.clips.len();
            let what = format!("round {round}: {m:?}");
            assert!(after.clips.iter().all(|c| c.len_ticks() >= 1), "{what} left a clip of no length");
            assert!(s.create.chosen_clips().iter().all(|&i| i < n), "{what} chose a clip that is not there");
            assert!(s.create.chosen_clips().windows(2).all(|w| w[0] < w[1]), "{what} chose a clip twice");
            if after != before {
                changed += 1;
                // And it can still be played: the engine's project is made of it.
                drop(render::to_studio(&after, &render::clips(&after, What::Song), 0, &mut decoded));
                s.create_key(Key::Char('z'), CTRL);
                assert!(s.create.project == before, "{what}: one undo did not bring the song back");
                s.create_key(Key::Char('y'), CTRL);
                assert!(s.create.project == after, "{what}: redo did not do it again");
            } else {
                s.create_key(Key::Char('z'), CTRL);
                assert!(s.create.project == before, "{what} changed nothing but kept a step of undo");
            }
        }
        assert!(changed > 250, "only {changed} of the rounds did anything: the dice are not trying much");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The same for what the song's own lists do to clips, tracks, markers and time: whatever changes the song is
    /// one step of undo, and nothing is left chosen that is not there.
    #[test]
    fn the_songs_own_lists_keep_to_one_step_of_undo_on_songs_made_by_chance() {
        use super::super::playlist::Mk;
        let mut s = song(Vec::new());
        s.create.project.add_pattern();
        s.create.project.add_pattern();
        s.create.list.matching = false;
        let mut dice = Dice(0x0dd5_eed5_7777_0001);
        let mut roll = |n: u64| (dice.next() >> 11) % n;
        let (mut changed, mut idle) = (0, Vec::new());
        let mut decoded = render::Decoded::default();
        for round in 0..1500 {
            let kind = |k: u64, n: u64| match k {
                0 | 1 => Kind::Pattern(n as usize % 3),
                2 => Kind::Audio(if n % 2 == 0 { "nowhere/a.wav" } else { "nowhere/b.wav" }.into()),
                _ => Kind::Automation {
                    param: ParamId::new(n as u16 % 2, Slot::Strip, STRIP_GAIN),
                    points: (0..n % 4).map(|q| crate::create::Point::new(q as f32 / 4.0, 0.5)).collect(),
                },
            };
            let clips: Vec<Clip> = (0..roll(12))
                .map(|_| {
                    let mut c = Clip::new(roll(5) as usize, 0, 1, kind(roll(4), roll(8)));
                    c.set_ticks(roll(96 * 24) as u32, 1 + roll(48 * 24) as u32, roll(8 * 24) as u32);
                    (c.group, c.mute, c.fit, c.tempo) =
                        (roll(3) as u32, roll(4) == 0, roll(3) == 0, [0.0, 87.0][roll(2) as usize]);
                    c.fades = (roll(3) as u32, roll(3) as u32);
                    c
                })
                .collect();
            let p = &mut s.create.project;
            p.clips = clips;
            p.tracks.clear();
            for t in 0..roll(5) as usize {
                let track = p.track_mut(t);
                (track.fixed, track.under, track.folded) = (roll(5) == 0, t > 0 && roll(3) == 0, roll(4) == 0);
            }
            p.looped = (roll(2) == 0).then(|| (roll(40) as u32, 40 + roll(80) as u32));
            p.markers = (0..roll(4)).map(|k| Marker { at: 8 + 24 * k as u32, name: "Part".into() }).collect();
            p.metre = if roll(3) == 0 { vec![(32, (3, 4))] } else { Vec::new() };
            p.tempo = if roll(3) == 0 { vec![(16, 140.0)] } else { Vec::new() };
            s.create.history = crate::create::History::default();
            (s.create.cursor, s.create.list.snap) = (roll(120) as u32, roll(8) as usize);
            let all = s.create.project.clips.len();
            let chosen: Vec<usize> = (0..all).filter(|_| roll(2) == 0).collect();
            let lead = chosen.first().copied();
            s.create.choose(chosen, lead);
            s.create.list.copied = s.create.project.clips.iter().take(roll(3) as usize).cloned().collect();
            let n = roll(6) as u16;
            let g = match roll(49) {
                0 => Sg::Clip(Ct::All),
                1 => Sg::Clip(Ct::Cut),
                2 => Sg::Clip(Ct::Copy),
                3 | 4 => Sg::Clip(Ct::Paste),
                5 | 6 => Sg::Clip(Ct::Double),
                7 => Sg::Clip(Ct::Delete),
                8 => Sg::Clip(Ct::Mute),
                9 => Sg::Clip(Ct::Group),
                10 | 11 => Sg::Clip(Ct::Split),
                12 | 13 => Sg::Clip(Ct::SplitHere),
                14 => Sg::Clip(Ct::Unique),
                15 | 16 => Sg::Clip(Ct::Merge),
                17 | 18 => Sg::Clip(Ct::Parts),
                19 => Sg::Clip(Ct::Reverse),
                20 => Sg::Clip(Ct::Fit),
                21 => Sg::Clip(Ct::Halve),
                22 => Sg::Clip(Ct::Twice),
                23 => Sg::Clip(Ct::Curve(roll(4) as u8)),
                24 => Sg::Clip(Ct::Colour(roll(9) as u8)),
                25 => Sg::Clip(Ct::Plain),
                26 => Sg::Track(n, Tr::Mute),
                27 => Sg::Track(n, Tr::Solo),
                28 => Sg::Track(n, Tr::Colour(roll(9) as u8)),
                29 => Sg::Track(n, Tr::Choose),
                30 | 31 => Sg::Track(n, Tr::Insert),
                32 | 33 => Sg::Track(n, Tr::Clone),
                34 | 35 => Sg::Track(n, Tr::Remove),
                36 => Sg::Track(n, Tr::Up),
                37 => Sg::Track(n, Tr::Down),
                38 => Sg::Track(n, Tr::Size(50 + roll(200) as u8)),
                39 => Sg::Track(n, [Tr::Lock, Tr::Content, Tr::Under, Tr::Fold][roll(4) as usize]),
                40 => Sg::Marker(n % 4, [Mk::Loop, Mk::Double, Mk::Earlier, Mk::Later][roll(4) as usize]),
                41 => Sg::Marker(n % 4, [Mk::Mute, Mk::Tempo, Mk::Metre, Mk::Cut][roll(4) as usize]),
                42 => Sg::Marker(n % 4, Mk::Remove),
                43 | 44 => Sg::Time(Tm::Insert),
                45 | 46 => Sg::Time(Tm::Delete),
                47 => Sg::Time(Tm::Double),
                _ => Sg::Time(Tm::Choose),
            };
            let before = s.create.project.clone();
            s.with_create(|c, s| c.song_do(s, g));
            let after = s.create.project.clone();
            let what = format!("round {round}: {g:?}");
            assert!(after.clips.iter().all(|c| c.len_ticks() >= 1), "{what} left a clip of no length");
            assert!(
                s.create.chosen_clips().iter().all(|&i| i < after.clips.len()),
                "{what} chose a clip that is not there"
            );
            s.create_key(Key::Char('z'), CTRL);
            if after != before {
                changed += 1;
                drop(render::to_studio(&after, &render::clips(&after, What::Song), 0, &mut decoded));
                assert!(s.create.project == before, "{what}: one undo did not bring the song back");
                s.create_key(Key::Char('y'), CTRL);
                assert!(s.create.project == after, "{what}: redo did not do it again");
            } else if s.create.project != before {
                idle.push(what);
            }
        }
        assert!(changed > 400, "only {changed} of the rounds did anything");
        assert!(idle.is_empty(), "undo after these changed a song they had left alone: {idle:?}");
    }

    /// A finger put down anywhere on songs made by chance, with any tool, moved about and lifted: the song is whole
    /// after it, and as it was or one undo from that.
    #[test]
    fn a_finger_doing_anything_on_the_song_leaves_it_whole_and_one_undo_from_where_it_was() {
        use super::super::playlist::TOOLS_OF_SONG;
        let mut s = song(Vec::new());
        s.create.project.add_pattern();
        s.create.project.add_pattern();
        s.create.list.matching = false;
        let mut dice = Dice(0xf1e2_d3c4_b5a6_9788);
        let mut roll = |n: u64| (dice.next() >> 11) % n.max(1);
        let mut decoded = render::Decoded::default();
        let mut changed = 0;
        for round in 0..700 {
            let kind = |k: u64, n: u64| match k {
                0 | 1 => Kind::Pattern(n as usize % 3),
                2 => Kind::Audio(if n % 2 == 0 { "nowhere/a.wav" } else { "nowhere/b.wav" }.into()),
                _ => Kind::Automation {
                    param: ParamId::new(n as u16 % 2, Slot::Strip, STRIP_GAIN),
                    points: (0..n % 4).map(|q| crate::create::Point::new(q as f32 / 4.0, 0.5)).collect(),
                },
            };
            let clips: Vec<Clip> = (0..roll(14))
                .map(|_| {
                    let mut c =
                        Clip::new(roll(5) as usize, roll(40) as u32, 1 + roll(24) as u32, kind(roll(4), roll(8)));
                    (c.group, c.mute, c.fades) = (roll(3) as u32, roll(5) == 0, (roll(3) as u32, roll(3) as u32));
                    c
                })
                .collect();
            let p = &mut s.create.project;
            p.clips = clips;
            p.tracks.clear();
            for t in 0..roll(5) as usize {
                let track = p.track_mut(t);
                (track.fixed, track.under, track.folded) = (roll(6) == 0, t > 0 && roll(4) == 0, roll(5) == 0);
            }
            p.looped = (roll(2) == 0).then(|| (roll(20) as u32, 20 + roll(30) as u32));
            p.markers = (0..roll(4)).map(|k| Marker { at: 8 + 16 * k as u32, name: "Part".into() }).collect();
            p.tempo = if roll(3) == 0 { vec![(16, 140.0)] } else { Vec::new() };
            s.create.history = crate::create::History::default();
            s.create.shut_menu();
            (s.create.naming, s.create.launch, s.create.section) = (None, false, SONG);
            (s.create.list.tool, s.create.list.snap) = (TOOLS_OF_SONG[roll(7) as usize].1, roll(8) as usize);
            (s.create.song_x, s.create.song_px) = (roll(8) as f32, [4.0, 10.0, 24.0][roll(3) as usize]);
            let all = s.create.project.clips.len();
            let chosen: Vec<usize> = (0..all).filter(|_| roll(3) == 0).collect();
            let lead = chosen.first().copied();
            s.create.choose(chosen, lead);
            let (w, h) = if roll(2) == 0 { (915.0, 412.0) } else { DESK };
            paint_at(&mut s, w, h);
            let g = s.create.lanes.r;
            let mut at = (g.x - 80.0 + roll(g.w as u64 + 80) as f32, g.y - 70.0 + roll(g.h as u64 + 70) as f32);
            let before = s.create.project.clone();
            s.pointer_down(1, at.0, at.1);
            for _ in 0..roll(4) {
                at = (at.0 + roll(400) as f32 - 200.0, at.1 + roll(160) as f32 - 80.0);
                s.pointer_move(1, at.0, at.1);
            }
            s.pointer_up(1, at.1);
            paint_at(&mut s, w, h);
            let after = s.create.project.clone();
            let what = format!("round {round}: {:?} from {at:?}", s.create.list.tool);
            assert!(after.clips.iter().all(|c| c.len_ticks() >= 1), "{what} left a clip of no length");
            assert!(
                s.create.chosen_clips().iter().all(|&i| i < after.clips.len()),
                "{what} chose a clip that is not there"
            );
            if after != before {
                changed += 1;
                drop(render::to_studio(&after, &render::clips(&after, What::Song), 0, &mut decoded));
                s.create_key(Key::Char('z'), CTRL);
                assert!(s.create.project == before, "{what}: one undo did not bring the song back");
            }
        }
        assert!(changed > 150, "only {changed} of the touches did anything");
    }

    /// A dozen things done one after another to each of 120 songs made by chance (touches, keys, this file's actions
    /// and the song's own): the song stays whole after each, and undo, pressed until nothing is left, brings back
    /// the song it began as.
    #[test]
    fn a_session_of_anything_is_undone_step_by_step_to_the_song_it_began_with() {
        use super::super::playlist::{Mk, TOOLS_OF_SONG};
        const CTRL_SHIFT: Mods = Mods { ctrl: true, shift: true, alt: false, meta: false };
        let mut s = song(Vec::new());
        s.create.project.add_pattern();
        s.create.project.add_pattern();
        s.create.list.matching = false;
        let mut dice = Dice(0xabad_1dea_0f00_d001);
        let mut roll = |n: u64| (dice.next() >> 11) % n.max(1);
        let keys = [
            (Key::Char('a'), CTRL),
            (Key::Char('c'), CTRL),
            (Key::Char('x'), CTRL),
            (Key::Char('v'), CTRL),
            (Key::Char('b'), CTRL),
            (Key::Char('g'), CTRL),
            (Key::Char('g'), CTRL_SHIFT),
            (Key::Char('u'), CTRL),
            (Key::Char('e'), CTRL),
            (Key::Char('z'), CTRL),
            (Key::Char('y'), CTRL),
            (Key::Char('m'), SHIFT),
            (Key::Char('c'), SHIFT),
            (Key::Char('i'), SHIFT),
            (Key::Char('q'), NONE),
            (Key::Char('q'), SHIFT),
            (Key::Delete, NONE),
            (Key::Delete, SHIFT),
            (Key::Left, SHIFT),
            (Key::Right, SHIFT),
            (Key::Up, SHIFT),
            (Key::Down, SHIFT),
            (Key::Left, NONE),
            (Key::Right, NONE),
            (Key::Home, NONE),
            (Key::End, NONE),
            (Key::Escape, NONE),
        ];
        let grids = [Grid::Bar, Grid::Beat, Grid::Half, Grid::Step, Grid::Snap, Grid::Marks, Grid::Region];
        for session in 0..120 {
            let kind = |k: u64, n: u64| match k {
                0 | 1 => Kind::Pattern(n as usize % 3),
                2 => Kind::Audio(if n % 2 == 0 { "nowhere/a.wav" } else { "nowhere/b.wav" }.into()),
                _ => Kind::Automation {
                    param: ParamId::new(n as u16 % 2, Slot::Strip, STRIP_GAIN),
                    points: (0..n % 4).map(|q| crate::create::Point::new(q as f32 / 4.0, 0.5)).collect(),
                },
            };
            let clips: Vec<Clip> = (0..roll(10))
                .map(|_| {
                    let mut c =
                        Clip::new(roll(5) as usize, roll(40) as u32, 1 + roll(24) as u32, kind(roll(4), roll(8)));
                    (c.group, c.mute, c.fades) = (roll(3) as u32, roll(5) == 0, (roll(3) as u32, roll(3) as u32));
                    c
                })
                .collect();
            let p = &mut s.create.project;
            p.clips = clips;
            p.tracks.clear();
            p.track_mut(roll(4) as usize).fixed = roll(4) == 0;
            p.looped = (roll(2) == 0).then(|| (roll(20) as u32, 20 + roll(30) as u32));
            p.markers = (0..roll(4)).map(|k| Marker { at: 8 + 16 * k as u32, name: "Part".into() }).collect();
            s.create.history = crate::create::History::default();
            s.create.shut_menu();
            (s.create.naming, s.create.launch, s.create.section) = (None, false, SONG);
            (s.create.song_x, s.create.song_px, s.create.cursor) = (0.0, 10.0, roll(60) as u32);
            s.create.choose(Vec::new(), None);
            s.create.list.copied.clear();
            let (w, h) = if roll(2) == 0 { (915.0, 412.0) } else { DESK };
            paint_at(&mut s, w, h);
            let began = s.create.project.clone();
            let mut done = Vec::new();
            for _ in 0..12 {
                let n = roll(6) as u16;
                let op = match roll(10) {
                    0..=2 => {
                        s.create.list.tool = TOOLS_OF_SONG[roll(7) as usize].1;
                        let g = s.create.lanes.r;
                        let mut at =
                            (g.x - 80.0 + roll(g.w as u64 + 80) as f32, g.y - 70.0 + roll(g.h as u64 + 70) as f32);
                        s.pointer_down(1, at.0, at.1);
                        for _ in 0..roll(3) {
                            at = (at.0 + roll(300) as f32 - 150.0, at.1 + roll(120) as f32 - 60.0);
                            s.pointer_move(1, at.0, at.1);
                        }
                        s.pointer_up(1, at.1);
                        format!("a touch with {:?} to {at:?}", s.create.list.tool)
                    }
                    3..=5 => {
                        let (key, mods) = keys[roll(keys.len() as u64) as usize];
                        s.create_key(key, mods);
                        format!("{key:?} {mods:?}")
                    }
                    6 | 7 => {
                        let m = match roll(12) {
                            0 => Mo::Chop(grids[roll(grids.len() as u64) as usize]),
                            1 => Mo::Stutter(grids[roll(4) as usize]),
                            2 => Mo::Join,
                            3 => Mo::Snap(roll(2) == 0),
                            4 => Mo::Here,
                            5 => Mo::Whole,
                            6 => Mo::Row([Order::Kept, Order::Back, Order::Mixed][roll(3) as usize]),
                            7 => Mo::Fill,
                            8 => Mo::Play(roll(3) as u16),
                            9 => Mo::Close,
                            10 => Mo::Others,
                            _ => [Mo::Source(roll(5) as u16), Mo::Only, Mo::Unmute][roll(3) as usize],
                        };
                        s.with_create(|c, s| c.more_do(s, m));
                        format!("{m:?}")
                    }
                    _ => {
                        let g = match roll(16) {
                            0 => Sg::Clip(Ct::Paste),
                            1 => Sg::Clip(Ct::Double),
                            2 => Sg::Clip(Ct::Split),
                            3 => Sg::Clip(Ct::SplitHere),
                            4 => Sg::Clip(Ct::Merge),
                            5 => Sg::Clip(Ct::Parts),
                            6 => Sg::Clip(Ct::Unique),
                            7 => Sg::Track(n, Tr::Insert),
                            8 => Sg::Track(n, Tr::Clone),
                            9 => Sg::Track(n, Tr::Remove),
                            10 => Sg::Track(n, [Tr::Up, Tr::Down, Tr::Lock, Tr::Mute][roll(4) as usize]),
                            11 => Sg::Marker(n % 4, [Mk::Double, Mk::Earlier, Mk::Later, Mk::Cut][roll(4) as usize]),
                            12 => Sg::Time(Tm::Insert),
                            13 => Sg::Time(Tm::Delete),
                            14 => Sg::Time(Tm::Double),
                            _ => Sg::Time(Tm::Choose),
                        };
                        s.with_create(|c, s| c.song_do(s, g));
                        format!("{g:?}")
                    }
                };
                done.push(op);
                paint_at(&mut s, w, h);
                let clips = &s.create.project.clips;
                let what = format!("session {session}, after {done:?}");
                assert!(clips.iter().all(|c| c.len_ticks() >= 1), "{what}: a clip of no length");
                assert!(
                    s.create.chosen_clips().iter().all(|&i| i < clips.len()),
                    "{what}: a clip chosen that is not there"
                );
            }
            for _ in 0..40 {
                s.create_key(Key::Char('z'), CTRL);
            }
            assert!(
                s.create.project == began,
                "session {session}: undo to the end is not where it began, after {done:?}"
            );
        }
    }

    #[test]
    fn deleted_clips_leave_no_gap_and_nothing_lands_on_a_clip_that_lay_under_them() {
        assert_eq!(apart(vec![(10, 20), (20, 30), (50, 60)], &[]), [(10, 30), (50, 60)]);
        assert_eq!(apart(vec![(10, 30), (15, 40)], &[(0, 12), (20, 25), (38, 90)]), [(12, 20), (25, 38)]);
        assert_eq!(apart(vec![(10, 20)], &[(5, 25)]), []);
        let mut s = song(vec![
            pattern(0, 0, 16),
            pattern(0, 16, 16),
            pattern(0, 32, 16),
            pattern(0, 64, 8),
            pattern(1, 0, 16),
            pattern(1, 8, 16),
            pattern(1, 48, 16),
            pattern(2, 40, 16),
        ]);
        // Track 0 loses bars 2 and 3; track 1 a clip that another reaches half under.
        s.create.choose(vec![1, 2, 4], Some(1));
        pick(&mut s, Menu::More(Page::Place), Mo::Close);
        let steps = |s: &State| places(s).iter().map(|c| (c.0, c.1 / STEP, c.2 / STEP)).collect::<Vec<_>>();
        assert_eq!(
            steps(&s),
            [(0, 0, 16), (0, 32, 8), (1, 0, 16), (1, 40, 16), (2, 40, 16)],
            "two bars closed on the first track; half a bar on the second, where a clip lay under the one deleted"
        );
        assert!(s.create.chosen_clips().is_empty());
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(s.create.project.clips.len(), 8, "one step back");
        s.create.choose(vec![0], Some(0));
        assert!(s.create_key(Key::Delete, SHIFT));
        assert_eq!(steps(&s)[..3], [(0, 0, 16), (0, 16, 16), (0, 48, 8)]);
    }

    #[test]
    fn a_stutter_plays_the_start_of_the_clip_again_on_every_line() {
        let line = Kind::Automation { param: ParamId::new(1, Slot::Strip, STRIP_GAIN), points: Vec::new() };
        let mut sound = Clip::new(0, 6, 10, Kind::Audio("a.wav".into()));
        sound.offset = 5;
        let mut s = song(vec![sound, pattern(1, 0, 8), Clip::new(2, 0, 16, line)]);
        s.create.choose(vec![0, 1, 2], Some(0));
        pick(&mut s, Menu::More(Page::Chop), Mo::Stutter(Grid::Beat));
        let heard = |s: &State, t: usize| -> Vec<(u32, u32, u32)> {
            let on = s.create.project.clips.iter().filter(|c| c.track == t);
            let mut v: Vec<_> = on.map(|c| (c.at, c.len, c.offset)).collect();
            v.sort_unstable();
            v
        };
        assert_eq!(heard(&s, 0), [(6, 2, 5), (8, 4, 5), (12, 4, 5)], "each piece from where the clip started");
        assert_eq!(heard(&s, 1), [(0, 4, 0), (4, 4, 0)]);
        assert_eq!(heard(&s, 2), [(0, 16, 0)], "a line has no start to play again: it is left whole");
        assert_eq!(s.create.chosen_clips().len(), 5, "the pieces are chosen");
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(s.create.project.clips.len(), 3);
        // The loop region goes round all the chosen clips, not only the first.
        s.create.choose(vec![0, 1], Some(0));
        tap(&mut s, Cr::Loop);
        assert_eq!(s.create.project.looped, Some((0, 16)));
        tap(&mut s, Cr::Loop);
        assert_eq!(s.create.project.looped, None, "and off again");
    }

    #[test]
    fn chosen_clips_are_laid_end_to_end_as_they_come_backwards_or_shuffled() {
        let on = |s: &State, t: usize| -> Vec<(u32, u32)> {
            let mut v: Vec<_> = s.create.project.clips.iter().filter(|c| c.track == t).map(|c| (c.at, c.len)).collect();
            v.sort_unstable();
            v
        };
        let mut s =
            song(vec![pattern(0, 4, 2), pattern(0, 10, 6), pattern(0, 20, 3), pattern(0, 40, 8), pattern(1, 9, 5)]);
        s.create.choose(vec![0, 1, 2, 4], Some(0));
        pick(&mut s, Menu::More(Page::Place), Mo::Row(Order::Kept));
        assert_eq!(on(&s, 0), [(4, 2), (6, 6), (12, 3), (40, 8)], "from where the first started; one not chosen stays");
        assert_eq!(on(&s, 1), [(9, 5)], "alone on its track it has nowhere to go");
        pick(&mut s, Menu::More(Page::Place), Mo::Row(Order::Back));
        assert_eq!(on(&s, 0), [(4, 3), (7, 6), (13, 2), (40, 8)], "the last first");
        for _ in 0..8 {
            let before = on(&s, 0);
            pick(&mut s, Menu::More(Page::Place), Mo::Row(Order::Mixed));
            let now = on(&s, 0);
            assert_ne!(now, before, "another order every time");
            assert!(now[..3].windows(2).all(|w| w[0].0 + w[0].1 == w[1].0) && now[0].0 == 4, "end to end: {now:?}");
            let mut lens: Vec<u32> = now[..3].iter().map(|c| c.1).collect();
            lens.sort_unstable();
            assert_eq!(lens, [2, 3, 6], "the same clips");
        }
        // Already so, nothing is kept for undo.
        s.create.choose(vec![3, 4], Some(3));
        pick(&mut s, Menu::More(Page::Place), Mo::Row(Order::Kept));
        s.create.choose(vec![0, 1, 2], Some(0));
        for _ in 0..10 {
            s.create_key(Key::Char('z'), CTRL);
        }
        assert_eq!(on(&s, 0), [(4, 2), (10, 6), (20, 3), (40, 8)], "ten steps back: as it began");
    }

    #[test]
    fn an_action_is_found_by_typing_part_of_its_name_and_done_by_enter_or_a_tap() {
        let mut s = song(vec![pattern(0, 0, 16), pattern(1, 0, 16)]);
        s.create.choose(vec![0], Some(0));
        let labels = |s: &State| s.create.list.rows.iter().map(|r| r.label.clone()).collect::<Vec<_>>();
        assert!(s.create_key(Key::Char('k'), CTRL));
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(s.create.list.menu, Some(Menu::More(Page::Find)));
        assert!(s.create_typing(), "what is typed now goes to the finder");
        assert!(labels(&s).len() > 40, "with nothing typed, all there is to do: {}", labels(&s).len());
        s.create.typed_mut().push_str("stut Half");
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(labels(&s), ["Find: stut Half|", "Chop: Stutter by the half beat"], "every word, in any case");
        // Enter does the first thing found.
        s.create.typed_end(true);
        paint_at(&mut s, DESK.0, DESK.1);
        assert_eq!(s.create.project.clips.iter().filter(|c| c.track == 0).count(), 8, "stuttered by the half beat");
        assert!(s.create.list.menu.is_none() && !s.create_typing());
        s.create_key(Key::Char('z'), CTRL);

        // A tap on a row does that row and no other; the words typed stay until the list shuts.
        s.create.choose(vec![1], Some(1));
        s.create_key(Key::Char('k'), CTRL);
        s.create.typed_mut().push_str("mute");
        paint_at(&mut s, DESK.0, DESK.1);
        let rows = labels(&s);
        assert_eq!(rows[0], "Find: mute|", "opened anew, the old words are gone");
        let n = rows.iter().position(|l| l == "Track: Mute").expect("the track's own mute among them");
        assert!(n > 1, "{rows:?}");
        tap(&mut s, Cr::Song(Sg::Row(n as u16)));
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(
            s.create.project.track(1).mute && !s.create.project.clips[1].mute,
            "the track, not the clip found first"
        );
        assert!(s.create.list.menu.is_none() && !s.create_typing());

        // Shut by a touch beside it, nothing is done and typing ends.
        let before = s.create.project.clone();
        s.create_key(Key::Char('k'), CTRL);
        s.create.typed_mut().push_str("delete");
        paint_at(&mut s, DESK.0, DESK.1);
        tap(&mut s, Cr::Song(Sg::Shut));
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(s.create.project == before && s.create.list.menu.is_none() && !s.create_typing());
    }

    #[test]
    fn chords_are_written_along_the_song_as_markers_and_played_on_a_channel() {
        assert_eq!(chord_of("Am"), Some((9, &[0, 3, 7][..])));
        assert_eq!(chord_of("Verse F#m7"), Some((6, &[0, 3, 7, 10][..])));
        assert_eq!((chord_of("Bb"), chord_of("Cb")), (Some((10, &[0, 4, 7][..])), Some((11, &[0, 4, 7][..]))));
        assert_eq!((chord_of("Drop"), chord_of("Build"), chord_of("Intro"), chord_of("")), (None, None, None, None));
        assert_eq!((section_of("Verse Am"), section_of("Am"), section_of("Drop")), ("Verse", "", "Drop"));
        // One chord leads into the next: C to F moves a tone or two, not a fourth.
        let c = voiced(0, &[0, 4, 7], CHORD_KEY);
        let f = voiced(5, &[0, 4, 7], c.iter().sum::<i32>() / 3);
        assert_eq!((c, f), (vec![52, 55, 60], vec![53, 57, 60]));

        let mut s = song(vec![pattern(0, 0, 64)]);
        (s.create.project.root, s.create.project.scale) = (0, 1);
        s.create.project.markers = vec![Marker { at: 16, name: "Verse".into() }];
        s.create.cursor = 3;
        let rows: Vec<String> = s.create.more_rows(&s, Page::Chords).into_iter().map(|r| r.label).collect();
        assert_eq!(rows[0], "C  G  Am  F", "the first of C major's: {rows:?}");
        assert_eq!(rows.len(), 6, "nothing to play until a marker names a chord");
        pick(&mut s, Menu::More(Page::Chords), Mo::Chords(0));
        let names = |s: &State| s.create.project.markers.iter().map(|m| (m.at, m.name.clone())).collect::<Vec<_>>();
        let named = |v: &[(u32, &str)]| v.iter().map(|x| (x.0, x.1.to_owned())).collect::<Vec<_>>();
        assert_eq!(
            names(&s),
            named(&[(0, "C"), (16, "Verse G"), (32, "Am"), (48, "F")]),
            "a bar each from the cursor's"
        );
        // Over the loop region it goes round, and a chord written before is written over.
        s.create.project.looped = Some((0, 96));
        pick(&mut s, Menu::More(Page::Chords), Mo::Chords(1));
        let now = names(&s);
        assert_eq!(now, named(&[(0, "C"), (16, "Verse Am"), (32, "F"), (48, "G"), (64, "C"), (80, "Am")]));

        // Played on the open channel: a pattern of its own, each chord held to the next marker.
        s.create.project.add_channel("Keys", Sound::Synth { wave: 0, attack: 4, release: 80, glide: 0 });
        let keys = s.create.project.channels.len() - 1;
        s.create.channel = keys;
        pick(&mut s, Menu::More(Page::Chords), Mo::PlayChords);
        let clip = s.create.project.clips.last().unwrap().clone();
        let Kind::Pattern(n) = clip.kind else { panic!("a pattern clip") };
        assert_eq!((clip.track, clip.at, clip.len, n), (1, 0, 96, s.create.project.patterns.len() - 1));
        let pat = &s.create.project.patterns[n];
        assert_eq!((pat.name.as_str(), pat.len), ("Chords", 96));
        let heard: Vec<(u32, u32, u8)> = pat.notes[keys].iter().map(|x| (x.at / STEP, x.len / STEP, x.pitch)).collect();
        assert_eq!(heard.len(), 18, "six triads");
        assert_eq!(heard[..6], [(0, 16, 52), (0, 16, 55), (0, 16, 60), (16, 16, 52), (16, 16, 57), (16, 16, 60)]);
        assert!(pat.notes.iter().enumerate().all(|(c, x)| c == keys || x.is_empty()), "on no other channel");
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(s.create.project.patterns.len(), n, "one step: the pattern and its clip");
        // Read back from the clip it made, bar by bar: the same chords, on markers that had none.
        s.create_key(Key::Char('y'), CTRL);
        s.create.project.markers.clear();
        s.create.choose(vec![1], Some(1));
        pick(&mut s, Menu::More(Page::Chords), Mo::ReadChords);
        let read = named(&[(0, "C/E"), (16, "Am/E"), (32, "F"), (48, "G"), (64, "C/G"), (80, "Am")]);
        assert_eq!(names(&s), read, "as they are turned, the bass after the stroke");
        assert_eq!((chord_of("C/E"), chord_of("Am/E"), chord_of("C/x")), (chord_of("C"), chord_of("Am"), None));
        // A clip of drums has no chord in it, and says so.
        let drums = s.create.project.markers.len();
        s.create.choose(vec![0], Some(0));
        pick(&mut s, Menu::More(Page::Chords), Mo::ReadChords);
        assert_eq!(s.create.project.markers.len(), drums);
        // In a minor key the progressions are the minor ones.
        (s.create.project.root, s.create.project.scale) = (9, 2);
        assert_eq!(s.create.more_rows(&s, Page::Chords)[0].label, "Am  F  C  G");
    }

    #[test]
    fn a_sounds_loudness_is_drawn_as_a_line_under_it() {
        let dir = std::env::temp_dir().join(format!("create-follow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("kick.wav");
        // A hit at the start of each of four seconds, dying away in a quarter of one.
        let hit = |i: usize| {
            let t = (i % 8_000) as f32 / 8_000.0;
            (i as f32 * 0.4).sin() * (-t * 16.0).exp() * 0.5
        };
        let flat: Vec<f32> = (0..8_000 * 4).flat_map(|i| [hit(i); 2]).collect();
        std::fs::write(&path, crate::sounds::wav(2, 8_000, &flat)).unwrap();
        let mut s = song(vec![Clip::new(0, 8, 32, Kind::Audio(path)), pattern(1, 0, 64)]);
        s.create.project.bpm = 120.0;
        let from = std::time::Instant::now();
        while s.create.list.waves.busy() && from.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            paint_at(&mut s, DESK.0, DESK.1);
        }
        s.create.choose(vec![0], Some(0));
        let rides = s.create.target();
        pick(&mut s, Menu::Clip, Mo::Follow);
        let line = s.create.project.clips.last().unwrap().clone();
        let Kind::Automation { param, points } = &line.kind else { panic!("a line: {:?}", line.kind) };
        assert_eq!(
            (*param, line.track, line.at, line.len),
            (rides, 2, 8, 32),
            "under it, on the first track free there"
        );
        assert_eq!(s.create.clip, Some(2), "and it is the one open, to be turned upside down or given another knob");
        let at = |f: f32| crate::create::level_at(points, f);
        // Each second is a quarter of the clip: loud at its start, all but gone before the next.
        for k in 0..4 {
            let start = k as f32 * 0.25;
            assert!(at(start + 0.004) > 0.7, "the hit at {start}: {}", at(start + 0.004));
            assert!(at(start + 0.2) < 0.15, "died away after it: {}", at(start + 0.2));
        }
        assert!(points.len() < 60, "only the points its shape needs: {}", points.len());
        assert!(points.windows(2).all(|p| p[0].at <= p[1].at) && points.iter().all(|p| (0.0..=1.0).contains(&p.level)));
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(s.create.project.clips.len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_loop_said_to_be_so_many_bars_long_is_fitted_to_the_song_by_its_length() {
        let dir = std::env::temp_dir().join(format!("create-bars-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("loop.wav");
        // Four seconds: two bars at 120 BPM, one at 60.
        let flat: Vec<f32> = (0..8_000 * 4).flat_map(|i| [(i as f32 * 0.3).sin() * 0.4; 2]).collect();
        std::fs::write(&path, crate::sounds::wav(2, 8_000, &flat)).unwrap();
        let mut lp = Clip::new(0, 16, 32, Kind::Audio(path));
        (lp.speed, lp.fades) = (1.0, (4, 8));
        let mut s = song(vec![lp, pattern(1, 0, 16)]);
        s.create.project.bpm = 120.0;
        assert!(s.create.more_rows(&s, Page::Bars).is_empty(), "not read yet, there is no length to go by");
        let from = std::time::Instant::now();
        while s.create.list.waves.busy() && from.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            paint_at(&mut s, DESK.0, DESK.1);
        }
        s.create.choose(vec![0, 1], Some(0));
        let labels: Vec<String> = s.create.more_rows(&s, Page::Bars).into_iter().map(|r| r.label).collect();
        assert_eq!(labels, ["1 bar: 60.0 BPM", "2 bars: 120.0 BPM", "4 bars: 240.0 BPM"], "8 bars would be 480 BPM");
        pick(&mut s, Menu::More(Page::Bars), Mo::Bars(1));
        let c = s.create.project.clips[0].clone();
        assert_eq!((c.fit, c.tempo, c.at, c.len, c.fades), (true, 60.0, 16, 16, (2, 4)), "one bar of the song");
        assert!(s.create.more_rows(&s, Page::Bars)[0].on, "and the list shows which it is taken as");
        pick(&mut s, Menu::More(Page::Bars), Mo::Bars(4));
        let c = s.create.project.clips[0].clone();
        assert_eq!((c.tempo, c.len), (240.0, 64), "four bars, from one: four times the steps");
        // In three four a bar is twelve steps, and the same sound a faster loop for as many bars.
        s.create.project.sig = (3, 4);
        pick(&mut s, Menu::More(Page::Bars), Mo::Bars(2));
        let c = s.create.project.clips[0].clone();
        assert_eq!((c.tempo, c.len), (90.0, 24));
        for _ in 0..3 {
            s.create_key(Key::Char('z'), CTRL);
        }
        let c = s.create.project.clips[0].clone();
        assert_eq!((c.fit, c.len, c.fades), (false, 32, (4, 8)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_silences_are_cut_out_of_a_sound_and_what_is_heard_stays_where_it_was() {
        let dir = std::env::temp_dir().join(format!("create-strip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, hush) = (dir.join("take.wav"), dir.join("hush.wav"));
        // A phrase for a second, two of silence, two phrases a breath apart to the fifth second, then nothing.
        let sung = |t: f32| (0.0..1.0).contains(&t) || (3.0..3.5).contains(&t) || (3.6..5.0).contains(&t);
        let voice = |i: usize| {
            let t = i as f32 / 44_100.0;
            if sung(t) { (t * 220.0 * std::f32::consts::TAU).sin() * 0.5 } else { 0.0 }
        };
        let flat: Vec<f32> = (0..44_100 * 8).flat_map(|i| [voice(i); 2]).collect();
        std::fs::write(&path, crate::sounds::wav(2, 44_100, &flat)).unwrap();
        std::fs::write(&hush, crate::sounds::wav(2, 44_100, &vec![0.0; 44_100 * 2])).unwrap();
        let take = Clip::new(0, 16, 64, Kind::Audio(path));
        let mut s = song(vec![take.clone(), pattern(1, 0, 16), Clip::new(2, 0, 8, Kind::Audio(hush))]);
        // A step is an eighth of a second.
        s.create.project.bpm = 120.0;
        let from = std::time::Instant::now();
        while s.create.list.waves.busy() && from.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            paint_at(&mut s, DESK.0, DESK.1);
        }
        s.create.choose(vec![0, 1, 2], Some(0));
        pick(&mut s, Menu::More(Page::Chop), Mo::Strip);
        let heard: Vec<Clip> = s.create.project.clips.iter().filter(|c| c.track == 0).cloned().collect();
        let secs = |t: u32| (f64::from(t) / f64::from(STEP) - 16.0) * 0.125;
        let spans: Vec<(f64, f64)> = heard.iter().map(|c| (secs(c.at_ticks()), secs(c.end_ticks()))).collect();
        let near = |a: f64, b: f64| (a - b).abs() < 0.02;
        assert_eq!(spans.len(), 2, "the breath of a tenth of a second is no silence: {spans:?}");
        assert!(near(spans[0].0, 0.0) && near(spans[0].1, 1.1), "the first phrase and its tail: {spans:?}");
        assert!(near(spans[1].0, 2.98) && near(spans[1].1, 5.1), "the other two, from just before: {spans:?}");
        for c in &heard {
            assert_eq!(c.offset_ticks(), c.at_ticks() - take.at_ticks(), "each plays what the clip played there");
        }
        assert_eq!(
            s.create.project.clips.len(),
            3,
            "the pattern is left whole; the clip of nothing but silence is gone"
        );
        assert_eq!(s.create.chosen_clips().len(), 2);
        // Nothing more to cut out keeps no step: one undo brings it all back.
        pick(&mut s, Menu::More(Page::Chop), Mo::Strip);
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(s.create.project.clips[0], take);
        assert_eq!(s.create.project.clips.len(), 3);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_library_song_is_cut_and_marked_where_its_sections_start() {
        use structure::Section;
        let dir = std::env::temp_dir().join(format!("create-form-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("song.wav");
        // 32 seconds at 120 BPM: an intro and a verse of four bars, a drop of eight.
        let flat: Vec<f32> = (0..8_000 * 32).flat_map(|i| [(i as f32 * 0.3).sin() * 0.4; 2]).collect();
        std::fs::write(&path, crate::sounds::wav(2, 8_000, &flat)).unwrap();
        let part = |from, to, label| Section {
            from,
            to,
            label,
            confidence: 1.0,
            group: 0,
            energy: 0.5,
            vocal: 0.0,
            edge: None,
            lines: (0, 0),
        };
        let sections = vec![part(0, 4, Label::Intro), part(4, 8, Label::Verse), part(8, 16, Label::Drop)];
        let lp = |from, bars, take, score| structure::Loop { from, bars, take, score };
        let loops = vec![lp(4, 2, structure::Take::Full, 0.6), lp(8, 8, structure::Take::Drums, 0.9)];
        let form = Arc::new(Structure { bar: 2.0, first: 0.0, sections, loops, ..Structure::default() });
        let mut s = song(vec![Clip::new(0, 16, 256, Kind::Audio(path.clone())), pattern(1, 0, 16)]);
        s.create.project.bpm = 120.0;
        let from = std::time::Instant::now();
        while s.create.list.waves.busy() && from.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            paint_at(&mut s, DESK.0, DESK.1);
        }
        s.create.choose(vec![0], Some(0));
        paint_at(&mut s, DESK.0, DESK.1);
        let asks = |s: &State, m: Mo| s.create.more_clip_rows().iter().any(|r| r.act == Cr::Song(Sg::More(m)));
        assert!(!asks(&s, Mo::Marks), "a song Flow has not read has no sections to offer");
        s.create.list.form = Some((path.clone(), Some(form.clone()), crate::clock::now()));
        assert!(asks(&s, Mo::Marks));

        pick(&mut s, Menu::Clip, Mo::Marks);
        let marks: Vec<(u32, &str)> = s.create.project.markers.iter().map(|m| (m.at, m.name.as_str())).collect();
        assert_eq!(marks, [(16, "Intro"), (80, "Verse"), (144, "Drop")], "eight seconds are four bars of the song");
        pick(&mut s, Menu::Clip, Mo::Marks);
        assert_eq!(s.create.project.markers.len(), 3, "marked already, nothing is put twice");

        pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Sections));
        let pieces = |s: &State| {
            let on = s.create.project.clips.iter().filter(|c| c.track == 0);
            let mut v: Vec<(u32, u32, String)> = on.map(|c| (c.at, c.len, c.name.clone())).collect();
            v.sort();
            v
        };
        let named = |v: &[(u32, u32, &str)]| v.iter().map(|x| (x.0, x.1, x.2.to_owned())).collect::<Vec<_>>();
        assert_eq!(pieces(&s), named(&[(16, 64, "Intro"), (80, 64, "Verse"), (144, 128, "Drop")]));
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(pieces(&s), named(&[(16, 256, "")]), "the cut and the names are one step");

        // Its loops, the best first: the clip is trimmed to one and stays where it starts.
        s.create.choose(vec![0], Some(0));
        assert_eq!(s.create.more_rows(&s, Page::Loops)[0].label, "8 bars from bar 9, good for its drums");
        pick(&mut s, Menu::More(Page::Loops), Mo::Loop(0));
        let c = s.create.project.clips[0].clone();
        assert_eq!((c.at, c.len, c.offset), (16, 128, 128), "the eight bars of the drop, from the clip's start");
        pick(&mut s, Menu::More(Page::Loops), Mo::Loop(1));
        let c = s.create.project.clips[0].clone();
        assert_eq!((c.at, c.len, c.offset), (16, 32, 64), "two bars of the verse");
        s.create_key(Key::Char('z'), CTRL);
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(pieces(&s), named(&[(16, 256, "")]));
        // Fitted with no tempo known it filled its length: trimmed, it keeps the speed that gave it.
        s.create.project.clips[0].fit = true;
        pick(&mut s, Menu::More(Page::Loops), Mo::Loop(1));
        let c = s.create.project.clips[0].clone();
        assert_eq!((c.len, c.offset, c.tempo), (32, 64, 120.0));
        s.create_key(Key::Char('z'), CTRL);
        s.create.project.clips[0].fit = false;

        // Played backwards the drop comes first, and each piece is still called by what is heard in it.
        s.create.project.clips[0].reverse = true;
        s.create.choose(vec![0], Some(0));
        pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Sections));
        assert_eq!(pieces(&s), named(&[(16, 128, "Drop"), (144, 64, "Verse"), (208, 64, "Intro")]));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn hits_become_cuts_where_the_clip_plays_them_forwards_or_backwards() {
        // 1000 frames a step; the clip starts two steps into the file and is six steps long.
        let mut c = Clip::new(0, 10, 6, Kind::Audio("a.wav".into()));
        c.offset = 2;
        let hits = [0, 1900, 3000, 3100, 5500, 7990, 9000];
        let cuts = |c: &Clip| hit_cuts(c, &hits, 10_000, 1000.0);
        assert_eq!(
            cuts(&c),
            [11 * STEP, 13 * STEP + 12],
            "those inside it, one for two a breath apart, none at its ends"
        );
        c.reverse = true;
        assert_eq!(cuts(&c), [12 * STEP + 12, 14 * STEP + 22], "the file's end first: 4500 and 6900 frames into it");
    }

    #[test]
    fn an_audio_clip_is_chopped_where_its_sound_hits() {
        let dir = std::env::temp_dir().join(format!("create-hits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("drums.wav");
        // A drum every half second for two seconds, each dying away in a tenth.
        let drum = |i: usize| {
            let t = (i % 22_050) as f32 / 44_100.0;
            (t * 180.0 * std::f32::consts::TAU).sin() * (-t * 40.0).exp() * 0.8
        };
        let flat: Vec<f32> = (0..88_200).flat_map(|i| [drum(i); 2]).collect();
        std::fs::write(&path, crate::sounds::wav(2, 44_100, &flat)).unwrap();
        let mut s = song(vec![Clip::new(0, 16, 16, Kind::Audio(path)), pattern(1, 0, 64)]);
        // A step is an eighth of a second, so a drum every four steps.
        s.create.project.bpm = 120.0;
        let wait = |s: &mut State| {
            let from = std::time::Instant::now();
            while (s.create.list.waves.busy() || s.create.list.hits.is_some()) && from.elapsed().as_secs() < 30 {
                std::thread::sleep(std::time::Duration::from_millis(2));
                paint_at(s, DESK.0, DESK.1);
            }
        };
        wait(&mut s);
        s.create.choose(vec![0, 1], Some(0));
        pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Hits));
        wait(&mut s);
        let drums: Vec<(usize, u32, u32)> = places(&s).into_iter().filter(|c| c.0 == 0).collect();
        assert_eq!(drums.len(), 4, "{drums:?}");
        for (k, d) in drums.iter().enumerate() {
            assert!(d.1.abs_diff((16 + 4 * k as u32) * STEP) <= 2, "piece {k} starts on its drum: {drums:?}");
        }
        assert_eq!(s.create.project.clips.len(), 5, "the pattern clip chosen with it is left whole");
        assert_eq!(s.create.chosen_clips().len(), 4);
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(s.create.project.clips.len(), 2);
        // A pattern clip has no such row.
        s.create.choose(vec![1], Some(1));
        assert!(!s.create.more_rows(&s, Page::Chop).iter().any(|r| r.act == Cr::Song(Sg::More(Mo::Chop(Grid::Hits)))));
        assert!(!s.create.moving());
        s.create.list.hits = Some((Arc::default(), Vec::new()));
        assert!(s.create.moving(), "the view keeps coming round while a sound is listened to");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_chop_that_cuts_nothing_or_far_too_much_leaves_the_song_as_it_is() {
        let mut s = song(vec![pattern(0, 0, 16), pattern(1, 0, 4096)]);
        s.create.choose(vec![0], Some(0));
        pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Bar));
        assert_eq!(s.create.project.clips.len(), 2, "a bar long, it has no bar line inside");
        s.create.choose(vec![1], Some(1));
        pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Step));
        assert_eq!(s.create.project.clips.len(), 2, "4096 pieces is not what anybody meant");
        assert!(s.toast.as_ref().is_some_and(|t| t.0.contains("4096")), "and it says why");
        let before = s.create.project.clips.clone();
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(s.create.project.clips, before, "nothing was kept for undo, as nothing changed");
    }

    #[test]
    fn clips_are_chosen_by_what_they_play_by_mute_from_the_cursor_and_the_other_way_round() {
        let ride = |n| Kind::Automation { param: ParamId::new(n, Slot::Strip, STRIP_GAIN), points: Vec::new() };
        let mut s = song(vec![
            pattern(0, 0, 16),
            Clip::new(1, 0, 16, Kind::Audio("a.wav".into())),
            pattern(0, 32, 16),
            Clip::new(1, 32, 16, Kind::Audio("b.wav".into())),
            Clip::new(2, 0, 16, ride(1)),
            Clip::new(2, 16, 16, ride(2)),
            Clip::new(2, 48, 16, ride(1)),
        ]);
        s.create.project.add_pattern();
        s.create.project.clips.push(Clip::new(3, 0, 16, Kind::Pattern(1)));
        s.create.project.clips[3].mute = true;
        for (lead, alike) in [(0, vec![0, 2]), (1, vec![1]), (4, vec![4, 6]), (7, vec![7])] {
            s.create.choose(vec![lead], Some(lead));
            pick(&mut s, Menu::More(Page::Choose), Mo::Alike);
            assert_eq!(s.create.chosen_clips(), alike, "what plays the same as clip {lead}");
            assert_eq!(s.create.clip, Some(lead), "the one asked from still leads");
        }
        s.create.choose(vec![0, 2], Some(0));
        assert!(s.create_key(Key::Char('I'), SHIFT));
        assert_eq!(s.create.chosen_clips(), [1, 3, 4, 5, 6, 7], "all but the two");
        pick(&mut s, Menu::More(Page::Choose), Mo::Muted);
        assert_eq!(s.create.chosen_clips(), [3]);
        s.create.cursor = 32;
        pick(&mut s, Menu::More(Page::Choose), Mo::After);
        assert_eq!(s.create.chosen_clips(), [2, 3, 6], "those that start at bar 3 or later");

        // The chosen alone: every other clip muted in one step, and all heard again in another.
        s.create.choose(vec![1, 4], Some(1));
        pick(&mut s, Menu::More(Page::Choose), Mo::Only);
        let muted = |s: &State| s.create.project.clips.iter().map(|c| c.mute).collect::<Vec<_>>();
        assert_eq!(muted(&s), [true, false, true, true, false, true, true, true]);
        pick(&mut s, Menu::More(Page::Choose), Mo::Only);
        pick(&mut s, Menu::More(Page::Choose), Mo::Unmute);
        assert!(muted(&s).iter().all(|m| !m));
        s.create_key(Key::Char('z'), CTRL);
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(muted(&s), [false, false, false, true, false, false, false, false], "two steps, as they were");

        // A locked track's clips are never chosen, so nothing done next can change them.
        s.create.project.track_mut(0).fixed = true;
        pick(&mut s, Menu::More(Page::Choose), Mo::After);
        assert_eq!(s.create.chosen_clips(), [3, 6]);
        // In a group, the whole group comes along.
        (s.create.project.clips[4].group, s.create.project.clips[5].group) = (1, 1);
        s.create.choose(vec![6], Some(6));
        pick(&mut s, Menu::More(Page::Choose), Mo::Alike);
        assert_eq!(s.create.chosen_clips(), [4, 5, 6]);
    }

    #[test]
    fn pieces_that_play_on_from_one_another_are_joined_into_the_clip_they_were() {
        let ride = Kind::Automation {
            param: ParamId::new(1, Slot::Strip, STRIP_GAIN),
            points: vec![Point::new(0.0, 0.2), Point::new(0.3, 0.9), Point::new(1.0, 0.1)],
        };
        let mut sound = Clip::new(0, 4, 32, Kind::Audio("a.wav".into()));
        (sound.fades, sound.offset, sound.gain) = ((4, 3), 3, 0.7);
        let line = Clip::new(1, 0, 32, ride);
        let mut s = song(vec![sound.clone(), line.clone(), pattern(2, 0, 16), pattern(2, 16, 16), pattern(3, 32, 16)]);
        for i in [0, 1] {
            s.create.choose(vec![i], Some(i));
            pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Beat));
            assert_eq!(s.create.chosen_clips().len(), 8);
            pick(&mut s, Menu::More(Page::Chop), Mo::Join);
            assert_eq!(s.create.project.clips.len(), 5, "eight pieces, one clip again");
            assert_eq!(s.create.chosen_clips(), [i]);
        }
        assert_eq!(s.create.project.clips[0], sound, "as it was: its fades, where it plays from, its gain");
        let Kind::Automation { points, .. } = &s.create.project.clips[1].kind else { panic!("a line") };
        let Kind::Automation { points: was, .. } = &line.kind else { panic!("a line") };
        for k in 0..=64 {
            let f = k as f32 / 64.0;
            let (now, then) = (crate::create::level_at(points, f), crate::create::level_at(was, f));
            assert!((now - then).abs() < 1e-3, "the line at {f}: {now} for {then}");
        }

        // A piece turned by hand since is not of the run any more: what is before it joins, and what is after.
        s.create.choose(vec![0], Some(0));
        pick(&mut s, Menu::More(Page::Chop), Mo::Chop(Grid::Bar));
        let third = s.create.project.clips.iter().position(|c| c.track == 0 && c.at == 16).unwrap();
        s.create.project.clips[third].gain = 0.2;
        s.create.choose((0..s.create.project.clips.len()).collect(), None);
        pick(&mut s, Menu::More(Page::Chop), Mo::Join);
        assert_eq!(places(&s)[..2], [(0, 4 * STEP, 12 * STEP), (0, 16 * STEP, 16 * STEP)], "bars 2 on are apart still");
        // A pattern laid end to end comes round where the next clip starts: one long clip of it; another track's
        // clip stays its own.
        assert_eq!(places(&s)[3..], [(1, 0, 32 * STEP), (2, 0, 32 * STEP), (3, 32 * STEP, 16 * STEP)]);
        let n = s.create.project.clips.len();
        pick(&mut s, Menu::More(Page::Chop), Mo::Join);
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(s.create.project.clips.len(), n + 1, "nothing more to join kept no step: undo took the join back");
    }

    #[test]
    fn everything_the_song_plays_is_listed_once_with_its_clips_to_choose() {
        let ride = |n| Kind::Automation {
            param: ParamId::new(n, Slot::Strip, STRIP_GAIN),
            points: vec![crate::create::Point::new(0.5, 0.5)],
        };
        let mut s = song(vec![
            pattern(0, 0, 16),
            Clip::new(1, 0, 16, Kind::Audio("loops/Break.wav".into())),
            pattern(0, 400, 16),
            Clip::new(2, 0, 16, ride(1)),
            Clip::new(1, 32, 16, Kind::Audio("loops/Break.wav".into())),
            Clip::new(2, 16, 16, ride(1)),
        ]);
        let fill = s.create.project.add_pattern();
        s.create.project.patterns[fill].name = "Fill".into();
        let rows: Vec<String> = s.create.more_rows(&s, Page::Sources).into_iter().map(|r| r.label).collect();
        let break_row = rows.iter().position(|l| l == "Break  x2").expect("the sound, once, with its two clips");
        assert_eq!(
            rows.iter().filter(|l| l.ends_with("x2")).count(),
            3,
            "the pattern, the sound and the knob: {rows:?}"
        );
        assert!(rows.contains(&"Fill  x0".to_owned()), "a pattern nothing plays yet is there to be placed");
        pick(&mut s, Menu::More(Page::Sources), Mo::Source(break_row as u16));
        assert_eq!(s.create.chosen_clips(), [1, 4]);
        pick(&mut s, Menu::More(Page::Sources), Mo::Source(0));
        assert_eq!(s.create.chosen_clips(), [0, 2]);
        pick(&mut s, Menu::More(Page::Sources), Mo::Source(fill as u16));
        assert_eq!((s.create.place, s.create.pattern), (0, fill), "the next touch places it");
        assert_eq!(s.create.chosen_clips(), [0, 2], "and what was chosen stays");
    }

    #[test]
    fn clips_off_the_grid_are_put_on_the_snap_by_their_starts_or_both_ends() {
        let mut s = song(vec![pattern(0, 0, 16), pattern(1, 0, 16), pattern(2, 16, 16)]);
        s.create.list.snap = 3;
        s.create.project.clips[0].set_ticks(100, 400, 7);
        s.create.project.clips[1].set_ticks(40, 300, 0);
        s.create.choose(vec![0, 1, 2], Some(0));
        pick(&mut s, Menu::More(Page::Place), Mo::Snap(false));
        assert_eq!(places(&s), [(0, 96, 400), (1, 0, 300), (2, 384, 384)], "starts to the nearest beat, lengths kept");
        assert_eq!(s.create.project.clips[0].offset_ticks(), 7, "and what it plays from");
        assert!(s.create_key(Key::Char('Q'), SHIFT));
        assert_eq!(places(&s), [(0, 96, 384), (1, 0, 288), (2, 384, 384)], "ends to the nearest beat as well");
        s.create_key(Key::Char('z'), CTRL);
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(places(&s), [(0, 100, 400), (1, 40, 300), (2, 384, 384)]);
        s.create_key(Key::Char('y'), CTRL);
        s.create_key(Key::Char('y'), CTRL);

        // A pattern made longer since: its clips take its length, each from the pattern's start.
        s.create.project.patterns[0].resize(32);
        s.create.project.clips[2].offset = 4;
        s.create.choose(vec![1, 2], Some(2));
        pick(&mut s, Menu::More(Page::Place), Mo::Whole);
        assert_eq!(places(&s), [(0, 96, 384), (1, 0, 768), (2, 384, 768)]);
        assert_eq!(s.create.project.clips[2].offset, 0);
        pick(&mut s, Menu::More(Page::Place), Mo::Whole);
        s.create_key(Key::Char('z'), CTRL);
        s.create.project.patterns[0].resize(16);
        s.create.project.clips[2].offset = 0;
        assert_eq!(places(&s), [(0, 96, 384), (1, 0, 288), (2, 384, 384)], "asked twice, one step to take back");

        // To the cursor, together: the earliest starts there and the others keep their distance from it.
        s.create.cursor = 64;
        s.create.choose(vec![0, 2], Some(2));
        pick(&mut s, Menu::More(Page::Place), Mo::Here);
        assert_eq!(places(&s), [(0, 64 * STEP, 384), (1, 0, 288), (2, 64 * STEP + 288, 384)]);
        pick(&mut s, Menu::More(Page::Place), Mo::Here);
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(places(&s), [(0, 96, 384), (1, 0, 288), (2, 384, 384)], "there already kept no step");
        s.create.choose(vec![0, 1, 2], Some(0));

        // On the grid already, nothing is kept for undo; a clip shorter than half the snap stays one snap long.
        assert!(s.create_key(Key::Char('q'), NONE));
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(places(&s), [(0, 96, 400), (1, 0, 300), (2, 384, 384)], "the undo took back the ends, not a no-op");
        s.create.project.clips[2].set_ticks(390, 20, 0);
        s.create.choose(vec![2], Some(2));
        pick(&mut s, Menu::More(Page::Place), Mo::Snap(true));
        assert_eq!(places(&s)[2], (2, 384, 96));
    }

    #[test]
    fn the_chosen_clips_are_repeated_to_the_end_of_the_loop_region_or_the_song() {
        let mut s = song(vec![pattern(0, 0, 16), pattern(1, 8, 16), pattern(2, 0, 160)]);
        (s.create.project.clips[0].group, s.create.project.clips[1].group) = (1, 1);
        s.create.project.looped = Some((0, 60));
        s.create.choose(vec![0], Some(0));
        assert_eq!(s.create.chosen_clips(), [0, 1], "the group of two, a bar and a half from end to end");
        pick(&mut s, Menu::More(Page::Place), Mo::Fill);
        let on = |s: &State, t: usize| -> Vec<(u32, u32)> {
            let mut v: Vec<_> = s.create.project.clips.iter().filter(|c| c.track == t).map(|c| (c.at, c.len)).collect();
            v.sort_unstable();
            v
        };
        assert_eq!(
            on(&s, 0),
            [(0, 16), (24, 16), (48, 12)],
            "again every bar and a half, the last cut at the loop's end"
        );
        assert_eq!(on(&s, 1), [(8, 16), (32, 16), (56, 4)]);
        let groups: Vec<u32> = s.create.project.clips.iter().filter(|c| c.track == 0).map(|c| c.group).collect();
        assert!(groups.iter().all(|&g| g > 0) && groups[0] != groups[1] && groups[1] != groups[2], "{groups:?}");
        assert_eq!(s.create.chosen_clips().len(), 6, "all of them chosen");
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(s.create.project.clips.len(), 3);

        // No loop region past them: to the end of the song.
        s.create.project.looped = Some((0, 8));
        s.create.choose(vec![0], Some(0));
        pick(&mut s, Menu::More(Page::Place), Mo::Fill);
        assert_eq!(on(&s, 0).last(), Some(&(144, 16)), "bar 10 is the song's last");
        assert_eq!(on(&s, 1).last(), Some(&(152, 8)), "cut where the song ends");
        // Reaching the end already, there is nothing to fill.
        let n = s.create.project.clips.len();
        s.create.choose(vec![2], Some(2));
        pick(&mut s, Menu::More(Page::Place), Mo::Fill);
        assert_eq!(s.create.project.clips.len(), n);
    }

    #[test]
    fn chosen_clips_play_another_pattern_or_the_sound_picked_instead() {
        let audio = |t, name: &str| Clip::new(t, 0, 32, Kind::Audio(name.into()));
        let mut s = song(vec![pattern(0, 0, 16), pattern(0, 16, 8), audio(1, "a.wav"), audio(2, "b.wav")]);
        s.create.list.matching = false;
        let n = s.create.project.add_pattern();
        s.create.project.patterns[n].name = "Fill".into();
        s.create.project.clips[2].takes = vec!["a.wav".into(), "a2.wav".into()];
        s.create.choose(vec![0, 1, 2], Some(0));
        s.create.open_menu(Menu::Clip, (300.0, 200.0));
        paint_at(&mut s, DESK.0, DESK.1);
        let rows = &s.create.list.rows;
        assert!(rows.iter().any(|r| r.act == Cr::Song(Sg::Menu(Menu::More(Page::Patterns)))), "offered for a pattern");
        pick(&mut s, Menu::More(Page::Patterns), Mo::Play(n as u16));
        let kinds = |s: &State| s.create.project.clips.iter().map(|c| c.kind.clone()).collect::<Vec<_>>();
        assert_eq!(kinds(&s)[..3], [Kind::Pattern(n), Kind::Pattern(n), Kind::Audio("a.wav".into())]);
        assert_eq!(places(&s)[..2], [(0, 0, 384), (0, 384, 192)], "each as long as it was");

        // Audio takes the sound picked in Browse; the row is there only when one is picked that it does not play.
        s.create.choose(vec![2, 3], Some(2));
        assert!(!s.create.more_clip_rows().iter().any(|r| r.act == Cr::Song(Sg::More(Mo::Sound))));
        s.create.picked = Some(("Break".into(), "b.wav".into()));
        pick(&mut s, Menu::Clip, Mo::Sound);
        assert_eq!(kinds(&s)[2..], [Kind::Audio("b.wav".into()), Kind::Audio("b.wav".into())]);
        assert!(s.create.project.clips[2].takes.is_empty(), "the takes of the old sound go with it");
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(s.create.project.clips[2].takes.len(), 2);
    }

    #[test]
    fn an_audio_clip_is_brought_to_full_level_by_its_loudest_sample() {
        assert_eq!((full(0.5), full(1.0), full(0.25), full(0.0)), (2.0, 1.0, LOUDEST, LOUDEST));
        let dir = std::env::temp_dir().join(format!("create-level-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("quiet.wav");
        let flat: Vec<f32> = (0..44_100).flat_map(|i| [(i as f32 * 0.05).sin() * 0.8; 2]).collect();
        std::fs::write(&path, crate::sounds::wav(2, 44_100, &flat)).unwrap();
        let mut s = song(vec![Clip::new(0, 0, 16, Kind::Audio(path)), pattern(1, 0, 16)]);
        let from = std::time::Instant::now();
        while s.create.list.waves.busy() && from.elapsed().as_secs() < 20 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            s.create.list.waves.collect();
        }
        s.create.choose(vec![0, 1], Some(0));
        pick(&mut s, Menu::Clip, Mo::Level);
        let gain = s.create.project.clips[0].gain;
        assert!((gain - 1.25).abs() < 0.01, "0.8 at its loudest: {gain}");
        assert_eq!(s.create.project.clips[1].gain, 1.0, "a pattern clip has no level of its own");
        // Asked again it is there already, and keeps no step: one undo takes the gain back.
        pick(&mut s, Menu::Clip, Mo::Level);
        s.create_key(Key::Char('z'), CTRL);
        assert_eq!(s.create.project.clips[0].gain, 1.0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
