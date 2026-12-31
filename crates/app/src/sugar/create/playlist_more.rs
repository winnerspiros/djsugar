//! More that is done to the song's clips from their lists: chosen by what they play or where they lie; chopped on
//! a grid, where their sound hits or its song's sections start, stuttered, joined again; placed, repeated, laid end
//! to end; audio by its level, silences, loops and length in bars. Chords and the finder have files of their own.

use super::playlist::{Ct, Home, Sg, Tm, Tr};
use super::playlist_menu::{Menu, Row, more, row, tint};
use super::playlist_wave::Peaks;
use super::*;
use crate::create::{Pattern, Point, Project};
use crate::flow::structure::{self, Label, Structure};
use djsugar_studio::onsets::Onsets;
use djsugar_studio::sample::Sample;
use std::path::Path;

mod chords;
mod find;

pub use find::Finder;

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
    /// What is done with the leading audio clip by its sound: its level, tempo, bars, sections and loops.
    Sound,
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
pub type Listening = (Found, Vec<Clip>, Home);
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
/// A sound whose loudest sample is under this, of 1, is too faint in the kept waveform to tell its silences from.
const FAINT: f32 = 0.06;

/// The points a line from a sound's loudness has to a step at most, and in all; the tenth of a second or so its
/// level takes to fall by half once the sound has gone; how near the line stays to what was heard.
const ENVELOPE: (usize, usize) = (4, 2048);
const FALL: f64 = 0.1;
const NEAR: f32 = 0.03;

/// The most clips one press makes: more than that was not meant, and would only slow the song.
const MOST: usize = 2048;
/// As loud as a clip's gain goes.
const LOUDEST: f32 = 2.0;

/// What the lists of this file do: to the chosen clips, the leading one, or the song.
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
    /// The chosen audio clips of the leading clip's song started on the nearest bar line of the song itself.
    OnBar,
    /// The project given the leading audio clip's own tempo: the song follows the sound.
    Lead,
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
    /// The roots of the markers' chords played low on the open channel: the bass under them.
    PlayBass,
    /// The chords taken off the markers again: a marker that only named a chord goes, a section keeps its name.
    NoChords,
    /// The chords heard in the leading audio clip's song, as Flow kept each bar's pitches, written on markers.
    HearChords,
    /// The chords the leading pattern clip plays, bar by bar, written on the markers.
    ReadChords,
}

impl Create {
    /// Does `m`. What chooses clips is done here; the rest each have a function of their own.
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
            Mo::PlayChords | Mo::PlayBass => return self.play_chords(s, m == Mo::PlayBass),
            Mo::NoChords => return self.clear_chords(s),
            Mo::HearChords => return self.hear_chords(s),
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
            Mo::OnBar => return self.start_on_bar(s, &v),
            Mo::Lead => return self.follow_clip(s),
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
        let mut marks: Vec<(u32, Label)> = marks.into_iter().map(|(t, l)| ((t + STEP / 2) / STEP, l)).collect();
        marks.dedup_by_key(|m| m.0);
        // A marker that only names a chord takes the section's name before it; one with a name keeps it.
        let mut markers = self.project.markers.clone();
        let named = marks.iter().filter(|m| chords::name_section(&mut markers, m.0, m.1.short())).count();
        if named == 0 {
            return say(s, "Its sections are marked already".into());
        }
        self.edit();
        self.project.markers = markers;
        say(s, format!("{named} markers, one a section"));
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

    /// Starts the audio clips among `v` whose song's form is known on the bar line of that song nearest to where
    /// they start in it now: what they play from moves by less than half a bar, where they stand and how long they
    /// are stay. Fitted to the tempo, the song's bars then fall on the song's.
    fn start_on_bar(&mut self, s: &mut State, v: &[usize]) {
        let mut moved = Vec::new();
        for &i in v {
            let c = self.project.clips[i].clone();
            let Some((form, w, per)) = self.heard_form(&c).filter(|_| !c.reverse) else { continue };
            let ticks = |secs: f64| secs * f64::from(w.rate()) / per.max(1e-9) * f64::from(STEP);
            let (first, bar) = (ticks(form.first), ticks(form.bar).max(1.0));
            let bars = ((f64::from(c.offset_ticks()) - first) / bar).round().max(if first < 0.0 { 1.0 } else { 0.0 });
            let on = (first + bars * bar).round().max(0.0) as u32;
            if on != c.offset_ticks() {
                moved.push((i, on));
            }
        }
        if moved.is_empty() {
            return say(s, "It starts on a bar of its song already".into());
        }
        self.edit();
        for &(i, on) in &moved {
            let c = &mut self.project.clips[i];
            c.set_ticks(c.at_ticks(), c.len_ticks(), on);
        }
        say(s, clips_of(moved.len()) + " started on a bar of the song");
    }

    /// Gives the song the leading audio clip's own tempo, as it was said or the library or a listen knows it: the
    /// clip then plays at its own speed, with the steps that takes, and everything else is made to it. The key
    /// stays the song's: the piano roll's own key button moves the notes with it.
    fn follow_clip(&mut self, s: &mut State) {
        let Some(i) = self.clip.filter(|&i| matches!(self.project.clips[i].kind, Kind::Audio(_))) else { return };
        let Kind::Audio(path) = self.project.clips[i].kind.clone() else { return };
        let said = self.project.clips[i].tempo;
        let tempo = Some(said).filter(|t| *t > 0.0).or_else(|| self.own_tempo(&path));
        let tempo = tempo.filter(|t| (LOOP_TEMPOS.0..=LOOP_TEMPOS.1).contains(&f64::from(*t)));
        let Some(bpm) = tempo else {
            return say(s, "Its tempo is not known yet: try again when it has been listened to".into());
        };
        // It is given the steps the same sound takes at the new tempo and plain speed: by what a step played of it
        // till now, as its picture is drawn; with its sound not read or not listened to yet, by its own speed and
        // the song's tempo.
        let answered = self.list.waves.heard(&path).is_some();
        let c = &self.project.clips[i];
        let by = match self.list.waves.get(&path, c.fit) {
            (Some(w), heard) if !c.fit || c.tempo > 0.0 || answered => {
                let was = playlist_wave::frames_per_step(&self.project, c, &w, heard);
                was * f64::from(bpm) / (15.0 * f64::from(w.rate())).max(1e-9)
            }
            _ => {
                let old = f64::from(self.project.bpm_at(c.at as f32)).max(1.0);
                f64::from(c.speed) * if c.fit { 1.0 } else { f64::from(bpm) / old }
            }
        };
        self.edit();
        let p = &mut self.project;
        let c = &mut p.clips[i];
        let scaled = |t: u32| (f64::from(t) * by).round() as u32;
        c.set_ticks(c.at_ticks(), scaled(c.len_ticks()).max(1), scaled(c.offset_ticks()));
        c.fades = (scaled(c.fades.0 * STEP) / STEP, scaled(c.fades.1 * STEP) / STEP);
        (c.fit, c.tempo, c.speed) = (true, bpm, 1.0);
        p.bpm = bpm;
        let later = if p.tempo.is_empty() { "" } else { "; the tempo lane's own changes still stand" };
        say(s, format!("The song is at {bpm:.0} BPM, as it is{later}"));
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
        self.pin_fills(&cuts.iter().map(|c| c.0).collect::<Vec<_>>());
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
        let (mut parts, mut unread, mut faint) = (Vec::new(), false, false);
        for &i in v {
            let c = &self.project.clips[i];
            let Kind::Audio(path) = &c.kind else { continue };
            let (Some(w), bpm) = self.list.waves.get(path, c.fit) else {
                unread = true;
                continue;
            };
            // Nothing at all in it is silence for certain; next to nothing is not told from it.
            if w.top() > 0.0 && w.top() < FAINT {
                faint = true;
                continue;
            }
            let per = playlist_wave::frames_per_step(&self.project, c, &w, bpm);
            let heard = sounding(c, &w, per);
            if heard != [(c.at_ticks(), c.end_ticks())] {
                parts.push((i, heard));
            }
        }
        let pieces = parts.iter().map(|p| p.1.len()).sum::<usize>();
        if parts.is_empty() || pieces > MOST {
            let none = match (unread, faint) {
                (true, _) => "Its sound is still being read: try again",
                (_, true) => "Too faint a sound to tell its silences from",
                _ => "No silence in it to cut out",
            };
            return say(s, if pieces > MOST { format!("That is {pieces} pieces: too many") } else { none.into() });
        }
        self.edit();
        self.pin_fills(&parts.iter().map(|p| p.0).collect::<Vec<_>>());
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
        self.list.hits = Some((found, asked, self.arrangement_open()));
        say(s, "Listening for its hits...".into());
    }

    /// Takes the hits found since the last frame and cuts on them the clips that asked, where they still stand as
    /// they did.
    pub(super) fn hits_tick(&mut self, s: &mut State) {
        // Not under a finger, which holds clips by their places: the cuts wait for it to lift.
        if self.list.hold.is_some() {
            return;
        }
        let Some((found, asked, _)) = &self.list.hits else { return };
        if found.lock().map_or(true, |g| g.is_none()) {
            return;
        }
        // How long each sound is comes with its picture: one still being read is waited for.
        let waves = &mut self.list.waves;
        let unread = |c: &Clip| matches!(&c.kind, Kind::Audio(path) if waves.get(path, c.fit).0.is_none());
        if asked.iter().any(unread) && waves.busy() {
            return;
        }
        let Some((found, asked, home)) = self.list.hits.take() else { return };
        let Some(found) = found.lock().ok().and_then(|mut g| g.take()) else { return };
        // Asked in another arrangement or another song, they are not cut here, whatever looks the same.
        if self.arrangement_at(home) != Some(self.project.arrangement) {
            return say(s, "The clip that asked for its hits is not in this arrangement".into());
        }
        let mut cuts: Vec<(usize, Vec<u32>)> = Vec::new();
        for was in &asked {
            let same = |i: &usize| !cuts.iter().any(|c| c.0 == *i) && self.project.clips[*i] == *was;
            let Some(i) = (0..self.project.clips.len()).find(same).filter(|_| self.free(was.track)) else { continue };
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
            c.resize(len);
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
        // Less than a step of room is the song's end rounded up, no room to fill.
        if turn == 0 || end < to + STEP {
            return say(s, "They reach the song's end: set a loop region past them to fill it".into());
        }
        let rounds = (end - to).div_ceil(turn);
        if rounds as usize * v.len() > MOST {
            return say(s, format!("That is {} clips: choose a longer stretch", rounds as usize * v.len()));
        }
        self.edit();
        self.pin_fills(v);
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
            // The takes were of the sound it played, and so were the tempo found in it and the fit and pitch that
            // brought it to the song: another sound starts plain, and is fitted as one put down is.
            if matches!(c.kind, Kind::Audio(_)) {
                (c.fit, c.tempo, c.pitch, c.speed) = (false, 0.0, 0.0, 1.0);
                c.takes.clear();
            }
            c.kind = to.clone();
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
            Kind::Audio(_) => out.push(more("Its sound", Menu::More(Page::Sound))),
            _ => {}
        }
        out
    }

    /// The rows of list `page`, for the song and the clips chosen as they are now.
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
                v.extend([
                    row("Muted clips", false, Sg::More(Mo::Muted)),
                    row("Clips from the cursor on", false, Sg::More(Mo::After)),
                    row(format!("Clips in {what}"), false, Sg::Time(Tm::Choose)),
                ]);
                // Then what is done with a choice of clips to hear it by itself.
                if lead.is_some() {
                    v.push(row("Mute all but these", false, Sg::More(Mo::Only)));
                }
                if p.clips.iter().any(|c| c.mute) {
                    v.push(row("Unmute every clip", false, Sg::More(Mo::Unmute)));
                }
                v
            }
            Page::Sound => {
                let Some(lead) = lead else { return Vec::new() };
                let Kind::Audio(path) = &lead.kind else { return Vec::new() };
                // The tempo it is taken to have is said where the song can take it.
                let own = if lead.tempo > 0.0 { format!(": {:.0} BPM", lead.tempo) } else { String::new() };
                let mut out = vec![
                    row("Full level", false, Sg::More(Mo::Level)),
                    row("A line from its loudness", false, Sg::More(Mo::Follow)),
                    row(format!("The song takes its tempo{own}"), false, Sg::More(Mo::Lead)),
                ];
                if self.list.waves.peek(path).is_some() {
                    out.push(more("Its length in bars", Menu::More(Page::Bars)));
                }
                if self.has_form(lead) {
                    if !lead.reverse {
                        out.push(row("Start on a bar of its song", false, Sg::More(Mo::OnBar)));
                    }
                    out.push(row("Mark its sections on the song", false, Sg::More(Mo::Marks)));
                    out.push(more("Its loops", Menu::More(Page::Loops)));
                }
                if let Some((name, _)) = self.picked.as_ref().filter(|x| x.1 != *path) {
                    out.push(row(format!("Play {name} instead"), false, Sg::More(Mo::Sound)));
                }
                out
            }
            Page::Chop => {
                let audio = lead.is_some_and(|c| matches!(c.kind, Kind::Audio(_)));
                let lines = GRIDS.iter().filter(|g| match g.1 {
                    // With the snap off its lines are a tick apart: nothing to chop on.
                    Grid::Snap => self.move_snap() >= STEP / 2,
                    Grid::Marks => p.markers.iter().any(|m| arrange::starts_section(&m.name)),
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
            Page::Chords => self.chord_rows(lead),
            Page::Find => self.finder_rows(s),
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
            // A line with no points is the knob's middle all along: nothing to join a drawn one to.
            let (end, start) = (first.last()?, second.first()?);
            let share = la as f32 / (la + lb) as f32;
            let mut points: Vec<Point> = first.iter().map(|q| Point { at: q.at * share, ..*q }).collect();
            let mut rest: Vec<Point> =
                second.iter().map(|q| Point { at: share + q.at * (1.0 - share), ..*q }).collect();
            // Each side held its level to where they meet: a point there keeps that, where the side had none.
            if end.at < 1.0 - 1e-5 {
                points.push(Point::new(share, end.level));
            }
            if start.at > 1e-5 {
                rest.insert(0, Point::new(share, start.level));
            }
            // Where both sides have the same point there, as a cut leaves them, the later one carries the line on.
            let seam = |x: &Point, y: &Point| (x.at - y.at).abs() < 1e-5 && x.level == y.level;
            if let (Some(x), Some(y)) = (points.last(), rest.first())
                && seam(x, y)
            {
                points.pop();
            }
            points.extend(rest);
            whole.kind = Kind::Automation { param: *param, points };
        }
        _ => {
            // A pattern comes round whole only when no channel of it has a loop of its own.
            let whole_round = |x: &Pattern| if x.loops.iter().all(|&l| l == 0) { x.ticks() } else { 0 };
            let turn = match a.kind {
                Kind::Pattern(n) => p.patterns.get(n).map_or(0, whole_round),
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
        // The markers that start sections: one that only names a chord stands inside one.
        Grid::Marks => {
            let starts = p.markers.iter().filter(|m| arrange::starts_section(&m.name)).map(|m| m.at * STEP);
            starts.filter(|t| (from + 1..to).contains(t)).collect()
        }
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

/// The tick of the song at which clip `c` plays frame `frame` of its file, `frames` long and played `per` frames a
/// step; it may lie before the clip or after it.
fn heard_at(c: &Clip, frame: usize, frames: usize, per: f64) -> Option<f64> {
    // Backwards, the end of the file is heard first.
    let played = if c.reverse { frames.checked_sub(frame)? } else { frame };
    let into = (played as f64 / per.max(1e-9) * f64::from(STEP) - f64::from(c.offset_ticks())).round();
    Some(f64::from(c.at_ticks()) + into)
}

/// The ticks of the song inside clip `c` where the hits at frames `hits` of its file are heard, the file `frames`
/// long and played `per` frames a step. Those too near an end or each other for a piece between are left out.
fn hit_cuts(c: &Clip, hits: &[usize], frames: usize, per: f64) -> Vec<u32> {
    let (from, to) = (f64::from(c.at_ticks()), f64::from(c.end_ticks()));
    let least = f64::from(LEAST);
    let heard = |&h: &usize| {
        let t = heard_at(c, h, frames, per)?;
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
        // The last point is the clip's end: what sounds after it is not the clip's.
        let [low, high] = if b > a && k < count { w.span(a, b) } else { [0.0, 0.0] };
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
mod tests;
