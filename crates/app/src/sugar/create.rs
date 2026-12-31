//! The Create view: a beat made from a channel rack of steps, a piano roll of notes, a playlist of clips over
//! bars and a mixer of strips, with the library and its stems to take sounds from. Played and exported offline.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use djsugar_studio::instrument::{InstrumentSpec, Kind as Inst};
use djsugar_studio::param::{ParamId, STRIP_GAIN, Slot};
use sugar_layout::Rect;
use sugar_ui::{Painter, Style, Weight, rgb};

use super::{fade, hit};

mod astray;
mod audio_panel;
mod browser;
mod browser_beat;
mod browser_files;
mod edit;
mod export;
mod files;
mod files_kept;
mod fxui;
mod fxui_bars;
mod fxui_fm;
mod fxui_grips;
mod fxui_pics;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod fxui_plug;
mod fxui_shape;
mod fxui_synth;
mod hardware;
mod hints;
mod keys;
mod kit;
mod letters;
mod midi;
mod midi_device;
mod midi_panel;
mod midi_tied;
mod midi_touch;
mod mixer;
mod mixer_auto;
mod mixer_follow;
mod mixer_many;
mod mixer_slots;
mod pads;
mod pianoroll;
mod pianoroll_chords;
mod pianoroll_lanes;
mod pianoroll_listen;
mod pianoroll_phrases;
mod pianoroll_play;
mod pianoroll_slides;
mod pianoroll_step;
mod pianoroll_suggest;
mod pianoroll_tools;
mod pianoroll_touch;
mod pianoroll_view;
mod playlist;
mod playlist_auto;
mod playlist_do;
mod playlist_draw;
mod playlist_match;
mod playlist_menu;
mod playlist_more;
mod playlist_perf;
#[cfg(test)]
mod playlist_tests;
mod playlist_wave;
mod rack;
mod rack_arp;
mod rack_card;
mod rack_dice;
mod rack_drop;
mod rack_graph;
mod rack_pick;
mod rack_shape;
mod rack_steps;
mod rack_tracker;
mod record;
mod shell;
mod sound;
mod sound_keep;
mod sound_shelf;
mod style;
pub(crate) mod style_canvas;
mod style_controls;
mod style_icons;
mod style_marks;
mod transport;
mod wave;
mod wave_draw;
pub(crate) mod windows;
mod zones;
use crate::create::arrange;
use crate::create::ideas;
use crate::create::live::Live;
use crate::create::live::Plan;
use crate::create::pulse;
use crate::create::render::{self, What};
use crate::create::{COLOURS, CURVES, Clip, DRUMS, History, Kind, Note, PPQ, Project, STEP, Sound, WAVES};
use crate::state::{Key, Mods, State, Target, View};

use style_marks::mark_of;

use kit::{BODY, Icon, LABEL, Look, SMALL, SUGAR, TEXT, TOUCH};
const DIM: u32 = kit::TEXT2;
const SECTIONS: [&str; 6] = ["Rack", "Piano", "Song", "Mixer", "Sound", "Browse"];
const SECTION_MARKS: [Icon; 6] = [Icon::Rack, Icon::Piano, Icon::Song, Icon::Mixer, Icon::Sound, Icon::Browse];
const RACK: u8 = 0;
const PIANO: u8 = 1;
const SONG: u8 = 2;
const MIXER: u8 = 3;
const SOUND: u8 = 4;
const BROWSE: u8 = 5;
/// Wider than this, the browser keeps a column of its own.
const WIDE: f32 = 1000.0;
/// From this wide, the transport has room for the view switcher too, so it takes no row of its own.
const ONE_BAR: f32 = 1840.0;
/// The tempo's number in the display.
const TEMPO_W: f32 = 58.0;
/// In the transport: the switch between pattern and song, the clock and the engine's meter.
const MODE_W: f32 = 112.0;
const CLOCK_W: f32 = 118.0;
const ENGINE_W: f32 = 76.0;
const ROW: f32 = 48.0;
/// From this wide, each rack row has its own volume knob and route.
const RACK_WIDE: f32 = 1100.0;
/// Held this long still on empty rows, a touch draws a lasso instead of a note.
const LONG_PRESS: std::time::Duration = std::time::Duration::from_millis(400);
const SIGS: [(u8, u8); 5] = [(4, 4), (3, 4), (6, 8), (7, 8), (5, 4)];
/// The ruler over the playlist: dragged along for the loop region, tapped for where playing starts.
const RULER: f32 = 34.0;
// The song view's own marks: the loop, the sections, the tempo and an effect's cue.
const LOOP: u32 = kit::LOWS;
const MARK: u32 = kit::AUDIO;
const TEMPO: u32 = kit::AUTO;
const CUE: u32 = kit::DRUMS;
/// How deep folders are looked through for MIDI files, and how many entries at most.
const MIDI_DEPTH: usize = 3;
const MIDI_LOOK: usize = 4000;
const STEM_NAMES: [&str; 4] = ["drums", "bass", "other", "vocals"];
/// The tempo lane's height and the tempos its bottom and top show.
const TEMPO_ROW: f32 = 30.0;
const TEMPO_LO: f32 = 60.0;
const TEMPO_HI: f32 = 200.0;

/// The tempo at height `y` of the tempo lane `r`.
fn tempo_of(r: Rect, y: f32) -> f32 {
    (TEMPO_LO + (r.y + r.h - y) / r.h.max(1.0) * (TEMPO_HI - TEMPO_LO)).clamp(TEMPO_LO, TEMPO_HI)
}

/// What a press in Create touched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cr {
    Play,
    /// Keys played on a MIDI keyboard go into the pattern.
    Record,
    /// The next knob touched is bound to the next control moved on a MIDI keyboard.
    Learn,
    Mode,
    Tempo(i8),
    Sig,
    Undo,
    Redo,
    Save,
    Export,
    Section(u8),
    Pattern(i8),
    NewPattern,
    ClonePattern,
    Channel(usize),
    Mute(usize),
    Route(usize),
    Step(usize, u16),
    RemoveChannel,
    /// In the PIANO section.
    Roll(pianoroll::Pr),
    Lane,
    Fader(usize),
    StripMute(usize),
    /// Any knob of the project: drawn with [`fxui::dial`], turned by a drag or the wheel, put back by a double tap.
    Turn(ParamId),
    /// In the mixer, and in an effect's panel.
    Mix(mixer::Mx),
    Fx(fxui::Fx),
    BrowseTab(u8),
    Item(usize),
    AddChannel,
    AddClip,
    Fill(u8),
    /// The open arrangement grown into a whole song from the pattern shown, or the next section added.
    AutoArrange,
    NextSection,
    /// The open channel heard alone.
    Solo,
    StripSolo(usize),
    /// The metronome, and a bar of it before playing while recording.
    Click,
    CountIn,
    /// The playlist's ruler: a drag sets the loop region, a tap where playing starts.
    Ruler,
    Mark,
    /// Clears the loop region, or loops the chosen clip when there is none.
    Loop,
    NewArrangement,
    /// Taps on clips launch them, looped from the bar, in place of the song.
    Launch,
    /// The panel of templates, recent projects and MIDI files, and its parts.
    Files,
    /// On a phone, the panel of the transport's less used buttons and the tools the bar has no room for.
    More,
    /// The MORE panel's ground, which a tap goes no further than.
    Shield,
    /// The file panel's own.
    File(files::Fl),
    /// The browser's search, typed into.
    Find,
    /// In the rack: the sheet at its side, the graph editor and the tools.
    Rack(rack::Rk),
    /// In the SOUND section: the open channel's preset or sample edit.
    Sound(sound::Sp),
    /// The wavetable page of the SOUND section.
    Wave(wave::Wt),
    /// The pads, slices and multi-samples of the SOUND section.
    Pads(pads::Pd),
    Zones(zones::Zn),
    /// An empty pattern's invite: the starter beat put in its steps.
    Starter,
    /// The next style's beat.
    Beat,
    /// The song's tempo lane under the ruler, and a metre change stepped at the cursor's bar.
    TempoLane,
    Metre,
    /// In the browser, the FILE sheet, its export page and its pages for gear.
    Browse(browser::Br),
    Sheet(browser_files::Sh),
    Out(export::Ex),
    Midi(midi_panel::Md),
    Audio(audio_panel::Au),
    /// The rest of the SONG section: its lists, tools, tracks and knobs.
    Song(playlist::Sg),
    /// A name touched, to type a new one over it.
    Rename(Named),
    /// The audio editor, and the recorder.
    Edit(edit::Ed),
    Rec(record::Rc),
    /// The shell's own: the tempo tapped, two views, the master's picture, the keys.
    Shell(shell::Sh),
    /// How the views stand, and the list of commands and their keys.
    Win(windows::Wn),
    Key(keys::Kk),
    /// The transport's own: pause, the clock, the tempo's number, its sheets and what stands in them.
    Transport(transport::Tp),
}

/// What a new name is typed for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Named {
    /// A marker of the open pattern, in the piano roll.
    RollMark(usize),
    Strip(usize),
    Track(usize),
    Marker(usize),
    Arrangement(usize),
    Clip(usize),
    /// A knob's value rather than a name.
    Value(ParamId),
    Channel(usize),
    Pattern(usize),
    /// A group channel `n` goes in, with those chosen beside it; and the `n`th group there is, named anew.
    Group(usize),
    /// A pad of the open channel's kit.
    Pad(usize),
    /// What is typed to find one of the song's actions by its name: no name of anything.
    Action,
    /// The formula of a strip's follower.
    Formula(usize, usize),
    /// A marker or part of the sound in the editor.
    Flag(usize),
    /// A number of the song's.
    Song(playlist::Typed),
    /// Words the presets are searched for, and a tag of the player's own for preset `n`.
    Presets,
    Tag(usize),
    /// A mix kept in the mixer.
    Mix(usize),
    /// The kept song, or template, of a row in the file panel.
    File(files::List, usize),
    Crowd(u8),
    /// One of the player's own layouts of the views.
    Layout(usize),
}

/// Whether two fingers on `t` zoom and move the song view, or the piano roll's.
fn pans(t: Cr) -> bool {
    use pianoroll::Pr;
    let roll = matches!(t, Cr::Roll(Pr::Grid | Pr::Keys | Pr::Ruler));
    roll || matches!(t, Cr::Lane | Cr::Ruler | Cr::TempoLane | Cr::Edit(edit::Ed::Wave) | Cr::Pads(pads::Pd::Wave))
}

/// Two fingers on the song when they met: whether one is over the other, the gap between them, the zoom each way,
/// and the step and track under their middle.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pinch {
    down: bool,
    gap: f32,
    px: f32,
    row: f32,
    step: f32,
    track: f32,
}

/// Something held and moved.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    Level(f32),
    /// Two knobs turned at once by a picture dragged across and up.
    Pair(f32, f32),
}

/// What the playlist was last drawn as, to turn a touch into ticks and rows.
#[derive(Clone, Copy, Debug, Default)]
struct Grid {
    r: Rect,
    /// Pixels to a step.
    px: f32,
    /// Steps and rows scrolled off.
    x0: f32,
    row: f32,
}

impl Grid {
    fn step_at(&self, x: f32) -> f32 {
        (x - self.r.x) / self.px + self.x0
    }
}

/// Create's own state, one field of `State`.
#[derive(Debug)]
pub struct Create {
    pub project: Project,
    history: History,
    section: u8,
    pattern: usize,
    channel: usize,
    song: bool,
    place: usize,
    /// The effect device an FX cue clip placed fires.
    cue: usize,
    /// The rack's fills are shown.
    roll: Box<pianoroll::Roll>,
    clip: Option<usize>,
    browse: u8,
    /// The insert whose knobs are open: its strip and slot.
    insert: Option<(usize, u8)>,
    picked: Option<(String, PathBuf)>,
    /// The library's stems as (name, file), found when the tab is opened.
    stems: Vec<(String, PathBuf)>,
    path: Option<PathBuf>,
    /// The studio playing in the main mix, made at the first play.
    live: Option<Live>,
    /// The screen's end of what plays beside the studio: the editor's sound and the input heard back.
    booth: Option<record::booth::Desk>,
    recording: bool,
    /// Whether a touch on a control waits for one of the gear's to tie it to.
    learning: bool,
    midi: Box<midi::Desk>,
    browser: Box<browser::Browser>,
    sheet: browser_files::Sheet,
    cards: audio_panel::Panel,
    out: export::Sheet,
    tap: (f32, f32),
    grab: Option<Grab>,
    lanes: Grid,
    scroll: [f32; 4],
    song_x: f32,
    song_px: f32,
    /// The song's step playing starts from, and the metronome and count-in.
    cursor: u32,
    click: bool,
    count_in: bool,
    launch: bool,
    /// The browser's search, and whether keys type into it.
    pub(crate) find: String,
    pub(crate) finding: bool,
    /// What is being renamed, and its name as typed so far.
    naming: Option<(Named, String)>,
    /// The file panel is open, with the MIDI files as last looked for and the rest of what it lists.
    files: bool,
    midis: Vec<PathBuf>,
    shelf: Box<files::Shelf>,
    /// An edit not yet in the autosave.
    dirty: bool,
    ruler: Rect,
    panel: sound::Panel,
    wave: Box<wave::Page>,
    pads: Box<pads::Panel>,
    zones: Box<zones::Panel>,
    editor: edit::Editor,
    rec: record::Recorder,
    /// The next beat its button gives; keys heard lately.
    beat: usize,
    capture: ideas::Capture,
    desk: Box<mixer::Desk>,
    shell: Box<shell::Shell>,
    letters: Box<letters::Letters>,
    windows: Box<windows::Desk>,
    keys: Box<keys::Keys>,
    /// A command found by its name, done on the next frame.
    keys_due: Option<usize>,
    transport: Box<transport::Transport>,
    /// The effect panel, the watched strip's sound, and what the open effect was heard to do.
    fx: Box<fxui::Panel>,
    ear: Box<fxui_pics::Ear>,
    past: fxui_pics::Past,
    probe: fxui_pics::Probe,
    heard_note: fxui_synth::Heard,
    /// Shift is held, for finer drags.
    fine_drag: bool,
    touch: Box<SongTouch>,
    bars: Box<Bars>,
    list: Box<playlist::List>,
    /// A sound lifted out of the docked browser, on its way to the rack or the song.
    carry: Option<Box<rack_drop::Carry>>,
    rack: Box<rack::Panel>,
}

/// How the bars ease, what a phone's bar holds, and where each view was last laid out.
#[derive(Debug, Default)]
struct Bars {
    areas: [Rect; 4],
    /// The section painted last, and the one before it and when it changed, for the new one to slide in.
    was: Option<u8>,
    swap: Option<(u8, std::time::Instant)>,
    /// The phone's MORE panel: whether open, and when it last opened or shut; when the files panel opened.
    more: bool,
    more_at: Option<std::time::Instant>,
    files_at: Option<std::time::Instant>,
    /// On a phone, the bar's room a section's tools go in, and those that did not fit, for the MORE panel.
    strip: Option<Rect>,
    spill: Vec<(std::ops::Range<usize>, bool, Cr)>,
    spilt: String,
    /// Where a passing message goes, by its top and the width it is centred in: under the bars, or in the bar's own
    /// empty stretch.
    notice: (Rect, Option<Rect>),
    /// Kept between frames so painting one allocates nothing: the browser's rows and a line of text.
    line: String,
    /// The song's bar starts.
    starts: Vec<i64>,
}

/// The song's tempo lane as last drawn, two fingers zooming the song, and whether the touch now down changed
/// the song as it landed, so that a pinch it turns into takes that back.
#[derive(Debug, Default)]
struct SongTouch {
    tempo_lane: Rect,
    pinch: Option<Pinch>,
    lane_edit: bool,
}

impl Default for Create {
    fn default() -> Self {
        Create {
            project: Project::default(),
            history: History::default(),
            section: RACK,
            pattern: 0,
            channel: 4,
            song: false,
            place: 0,
            cue: 0,
            roll: Box::default(),
            clip: None,
            browse: 0,
            insert: None,
            picked: None,
            stems: Vec::new(),
            path: None,
            live: None,
            booth: None,
            recording: false,
            learning: false,
            midi: Box::new(midi::Desk::kept()),
            browser: Box::default(),
            sheet: Default::default(),
            cards: Default::default(),
            out: Default::default(),
            tap: (0.0, 0.0),
            grab: None,
            lanes: Grid::default(),
            scroll: [0.0; 4],
            song_x: 0.0,
            song_px: 8.0,
            cursor: 0,
            click: false,
            count_in: false,
            launch: false,
            find: String::new(),
            finding: false,
            naming: None,
            files: false,
            midis: Vec::new(),
            shelf: Box::default(),
            dirty: false,
            ruler: Rect::new(0.0, 0.0, 0.0, 0.0),
            panel: sound::Panel::default(),
            wave: Box::default(),
            pads: Box::default(),
            zones: Box::default(),
            editor: edit::Editor::default(),
            rec: record::Recorder::default(),
            beat: 0,
            capture: ideas::Capture::default(),
            desk: Box::default(),
            shell: Box::default(),
            letters: Box::default(),
            windows: Box::default(),
            keys: Box::default(),
            keys_due: None,
            transport: Box::new(transport::Transport::kept()),
            fx: Box::default(),
            ear: Box::default(),
            past: Default::default(),
            probe: Default::default(),
            heard_note: Default::default(),
            fine_drag: false,
            bars: Box::default(),
            touch: Box::default(),
            list: Box::default(),
            carry: None,
            rack: Box::default(),
        }
    }
}

/// The sounds the browser offers before the library's own.
fn sounds() -> &'static [(String, Sound)] {
    static SOUNDS: std::sync::LazyLock<Vec<(String, Sound)>> = std::sync::LazyLock::new(|| {
        let mut v: Vec<(String, Sound)> =
            DRUMS.iter().enumerate().map(|(i, d)| ((*d).to_owned(), Sound::Drum(i as u8))).collect();
        for (name, wave, attack, release) in
            [("Sub bass", 0, 2, 60), ("Saw lead", 1, 5, 120), ("Square pluck", 2, 1, 40), ("Soft pad", 3, 300, 600)]
        {
            v.push((name.to_owned(), Sound::Synth { wave, attack, release, glide: 80 }));
        }
        v.push(("808".to_owned(), Sound::Bass808));
        v.push(("Wavetable synth".to_owned(), Sound::Studio(crate::create::rack::moving_table())));
        // The studio's synths as they start, to be made into anything with their knobs.
        for (name, kind) in [
            ("Boom", Inst::Boom),
            ("Deep synth", Inst::Deep { table: None }),
            ("FM synth", Inst::Fm),
            ("Analog synth", Inst::Analog),
            ("Trio", Inst::Trio),
            ("Additive synth", Inst::Partials { image: None }),
            ("Bass synth", Inst::Bass),
            ("Strings and bars", Inst::Struck),
            ("Tone wheel organ", Inst::Organ),
            ("Piano", Inst::Piano),
            ("Electric piano", Inst::Epiano),
            ("Drum designer", Inst::Drum),
        ] {
            v.push((name.to_owned(), Sound::Studio(InstrumentSpec::new(kind))));
        }
        v.push(("Drum pads".to_owned(), Sound::Kit(crate::create::pads::Kit::drums())));
        v.push(("Multi-sample".to_owned(), Sound::Multi(PathBuf::new(), 0)));
        let presets = djsugar_studio::instrument::presets::PRESETS.iter().enumerate();
        v.extend(presets.map(|(i, p)| (p.name.to_owned(), Sound::Preset(i as u16))));
        let kits = crate::create::kits::names().enumerate();
        v.extend(
            kits.filter_map(|(n, name)| Some((format!("{name} pads"), Sound::Kit(crate::create::kits::ready(n)?)))),
        );
        v
    });
    &SOUNDS
}

/// Where files for Create are looked for: its projects, the exports, the library's folders and the downloads.
fn own_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> =
        crate::create::projects_dir().into_iter().chain([crate::prepare::mix::export::default_dir()]).collect();
    dirs.extend(crate::library::roots());
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join("Downloads"));
    }
    if cfg!(target_os = "android") {
        dirs.push("/storage/emulated/0/Download".into());
    }
    dirs
}

impl Create {
    /// Whether it changes while nothing is touched: a render under way or the playhead running.
    pub fn moving(&self) -> bool {
        self.out.busy()
            || self.sheet.busy()
            || self.cards.busy()
            || self.browser.busy()
            || self.midi_waiting()
            || self.midi.panel.busy()
            || self.finger_down()
            || self.live.as_ref().is_some_and(|l| l.listen().at().is_some())
            || self.list.waves.busy()
            || self.list.bounce.is_some()
            || self.list.astray.is_some()
            || self.list.stems.is_some()
            || self.list.pan.moving()
            || self.live.as_ref().is_some_and(Live::loading)
            || self.list.ahead.as_ref().is_some_and(render::Decoded::busy)
            || self.list.hits.is_some()
            || self.panel.busy()
            || self.wave.busy()
            || self.heard_note.busy()
            || self.windows_move()
            || self.keys_move()
            || self.transport_moves()
            || self.pads.busy()
            || self.zones.busy()
            || self.desk.busy()
            || self.rec.busy()
            || self.editor.busy()
            || self.booth.as_ref().is_some_and(|b| b.playing().is_some())
            || self.live.as_ref().is_some_and(Live::playing)
            || self.roll.busy()
    }

    fn edit(&mut self) {
        self.history.keep(&self.project);
        self.dirty = true;
    }

    /// How playing goes now: from the cursor or around the loop region, with the click and count-in set.
    fn plan(&self, starting: bool) -> Plan {
        let taking = self.rec.span();
        let lead = if starting && self.counts() { self.count_steps() } else { 0 };
        let (click, sound) = (self.clicks(), self.transport.ways.click);
        Plan { region: taking.or(self.project.looped), from: self.cursor, click, sound, lead, part: self.roll.part }
    }

    /// The words typed now: a new name, else the browser's search.
    pub(crate) fn typed(&self) -> &str {
        match &self.naming {
            Some(n) => &n.1,
            None if self.keys.finding => self.found_keys(),
            None => &self.find,
        }
    }

    pub(crate) fn typed_mut(&mut self) -> &mut String {
        if self.naming.is_none() && self.keys.finding {
            return self.find_keys();
        }
        self.naming.as_mut().map_or(&mut self.find, |n| &mut n.1)
    }

    /// Typing ends: a new name is taken when `keep`, unless it is blank.
    pub(crate) fn typed_end(&mut self, keep: bool) {
        self.finding = false;
        let Some((what, text)) = self.naming.take() else {
            if self.keys.finding {
                self.keys_found(keep);
            }
            return;
        };
        if what == Named::Action {
            return self.found(text, keep);
        }
        let name = text.trim();
        if keep && what == Named::Presets {
            return self.search_presets(name);
        }
        // A formula taken out whole leaves the loudness alone.
        if !keep || (name.is_empty() && !matches!(what, Named::Formula(..))) {
            return;
        }
        if let Named::Tag(n) = what {
            return self.tag_preset(n, name);
        }
        if let Named::Flag(_) = what {
            return self.ed_named(name);
        }
        if let Named::File(list, i) = what {
            return self.file_renamed(list, i, name);
        }
        if let Named::Layout(i) = what {
            return self.layout_renamed(i, name);
        }
        // A value looked at and left as it is shown is not rounded to that, nor is a clip given its pattern's name.
        let shown = match what {
            Named::Value(id) => self.knob_value(id),
            Named::Song(t) => self.song_value(t),
            Named::Clip(i) if i < self.project.clips.len() => Some(self.clip_name(i)),
            _ => None,
        };
        if shown.as_deref() == Some(name) {
            return;
        }
        self.edit();
        let slot = match what {
            Named::Strip(i) => self.project.strips.get_mut(i).map(|s| &mut s.name),
            Named::Track(i) => Some(&mut self.project.track_mut(i).name),
            Named::Marker(i) => self.project.markers.get_mut(i).map(|m| &mut m.name),
            Named::RollMark(i) => {
                self.project.patterns.get_mut(self.pattern).and_then(|p| p.marks.get_mut(i)).map(|m| &mut m.name)
            }
            Named::Clip(i) => self.project.clips.get_mut(i).map(|c| &mut c.name),
            Named::Action => None,
            Named::Arrangement(i) => self.project.arrangements.get_mut(i).map(|a| &mut a.name),
            Named::Value(id) => return self.knob_typed(id, name),
            Named::Song(t) => return self.song_typed(t, name),
            Named::Channel(i) => self.project.channels.get_mut(i).map(|c| &mut c.name),
            Named::Pattern(i) => self.project.patterns.get_mut(i).map(|p| &mut p.name),
            Named::Group(i) => return self.group_typed(i, name),
            Named::Crowd(n) => return self.crowd_typed(n, name),
            Named::Pad(i) => match self.project.channels.get_mut(self.channel).map(|c| &mut c.sound) {
                Some(Sound::Kit(kit)) => kit.pads.get_mut(i).map(|p| &mut p.name),
                _ => None,
            },
            Named::Formula(i, n) => {
                self.project.strips.get_mut(i).and_then(|s| s.followers.get_mut(n)).map(|f| &mut f.formula)
            }
            Named::Flag(_) => None,
            Named::Presets | Named::Tag(_) => None,
            Named::Mix(i) => self.project.mixes.get_mut(i).map(|m| &mut m.name),
            Named::File(..) | Named::Layout(_) => None,
        };
        if let Some(slot) = slot {
            name.clone_into(slot);
        }
    }

    /// Starts typing a new name over the old one.
    fn rename(&mut self, s: &mut State, what: Named) {
        // Another name typed so far is taken first.
        if self.naming.is_some() {
            self.typed_end(true);
        }
        let old = match what {
            Named::Strip(i) => self.project.strips.get(i).map(|s| s.name.clone()),
            Named::Track(i) => Some(self.project.track(i).name),
            Named::Marker(i) => self.project.markers.get(i).map(|m| m.name.clone()),
            Named::RollMark(i) => {
                self.project.patterns.get(self.pattern).and_then(|p| p.marks.get(i)).map(|m| m.name.clone())
            }
            Named::Clip(i) => (i < self.project.clips.len()).then(|| self.clip_name(i)),
            Named::Action => Some(self.list.finder.query.clone()),
            Named::Arrangement(i) => self.project.arrangements.get(i).map(|a| a.name.clone()),
            Named::Value(id) => self.knob_value(id),
            Named::Song(t) => self.song_value(t),
            Named::Channel(i) => self.project.channels.get(i).map(|c| c.name.clone()),
            Named::Pattern(i) => self.project.patterns.get(i).map(|p| p.name.clone()),
            Named::Group(i) => self.project.channels.get(i).map(|c| c.group.clone()),
            Named::Pad(i) => match self.project.channels.get(self.channel).map(|c| &c.sound) {
                Some(Sound::Kit(kit)) => kit.pads.get(i).map(|p| p.name.clone()),
                _ => None,
            },
            Named::Formula(i, n) => {
                self.project.strips.get(i).and_then(|s| s.followers.get(n)).map(|f| f.formula.clone())
            }
            Named::Flag(i) => self.ed_flag_name(i),
            Named::Presets => Some(self.panel.shelf.words.clone()),
            Named::Tag(_) => Some(String::new()),
            Named::Mix(i) => self.project.mixes.get(i).map(|m| m.name.clone()),
            Named::File(list, i) => self.file_called(list, i),
            Named::Crowd(n) => rack_pick::groups(&self.project).into_iter().nth(usize::from(n)),
            Named::Layout(i) => self.mine().nth(i).map(|d| d.0.clone()),
        };
        let Some(old) = old else { return };
        // The whole old name is chosen, so the first letter typed replaces it.
        s.caret = crate::edit::Caret { anchor: 0, at: old.chars().count() };
        self.naming = Some((what, old));
    }

    #[cfg(test)]
    fn history_len(&self) -> usize {
        self.history.list(&self.project).1
    }

    /// `name` of `what` as it is shown: as typed so far with a caret after it, while it is being renamed.
    fn named<'a>(&'a self, what: Named, name: &'a str) -> Cow<'a, str> {
        match &self.naming {
            Some((w, typed)) if *w == what => Cow::Owned(format!("{typed}|")),
            _ => Cow::Borrowed(name),
        }
    }

    fn notes(&mut self) -> Option<&mut Vec<Note>> {
        self.project.patterns.get_mut(self.pattern)?.notes.get_mut(self.channel)
    }

    fn clamp(&mut self) {
        let p = &self.project;
        self.pattern = self.pattern.min(p.patterns.len() - 1);
        self.channel = self.channel.min(p.channels.len() - 1);
        self.clip = self.clip.filter(|&i| i < p.clips.len());
        self.list.sel.retain(|&i| i < p.clips.len());
        self.roll_clamp();
    }

    /// The steps the playhead is at, while the studio plays.
    fn playhead(&self) -> Option<f32> {
        self.live.as_ref()?.step()
    }

    /// The FX cue clips under the song's playhead: clip, device and seconds left of it.
    pub(crate) fn fx_cues(&self) -> Vec<(usize, usize, f32)> {
        let Some(at) = self.playhead().filter(|_| self.what() == What::Song) else { return Vec::new() };
        let secs = self.project.seconds_per_step() as f32;
        let clips = self.project.clips.iter().enumerate();
        clips
            .filter_map(|(i, c)| {
                let (from, to) = (c.at as f32, (c.at + c.len) as f32);
                let Kind::Cue(d) = c.kind else { return None };
                (from <= at && at < to).then_some((i, d, (to - at) * secs))
            })
            .collect()
    }

    fn what(&self) -> What {
        if self.launch && (!self.project.stage.is_empty() || self.project.clips.iter().any(|c| c.launched)) {
            What::Launched
        } else if self.song {
            What::Song
        } else {
            What::Pattern(self.pattern)
        }
    }

    /// The project with its plugins' sounds as they are now, to save or write out.
    pub(super) fn whole(&self) -> Project {
        let mut p = self.project.clone();
        if let Some(live) = &self.live {
            live.keep_plugins(&mut p);
        }
        p
    }

    /// The knob a touch on `t` names for MIDI learn.
    fn learnable(&self, t: Cr) -> Option<ParamId> {
        Some(match t {
            Cr::Fader(i) => ParamId::new(i as u16, Slot::Strip, STRIP_GAIN),
            Cr::Turn(id) => id,
            Cr::Mix(mixer::Mx::Lamp(i, k)) => mixer_slots::light_of(i, k),
            Cr::Mix(mixer::Mx::SlotOn(k)) => mixer_slots::light_of(self.desk.strip, k),
            Cr::Transport(transport::Tp::Bpm) => crate::create::TEMPO,
            _ => return None,
        })
    }

    /// Plays as `plan` says from its start, at once if it plays already.
    fn play_from(&mut self, s: &mut State, plan: Plan) {
        if self.what() == What::Launched {
            self.list.perf.starting(&mut self.project);
        }
        let what = self.what();
        if !self.start(s) {
            return;
        }
        self.strips_begin(s, &plan);
        if let Some(live) = &mut self.live {
            live.plan(plan);
            live.sync(mixer_auto::played(&mut self.desk.auto, &self.project, self.history.song), what);
            live.play();
            self.started();
        }
    }

    /// The studio in the main mix with keyboards playing it, made the first time.
    fn start(&mut self, s: &mut State) -> bool {
        if self.live.is_none() {
            let ahead = self.sounds_ahead();
            let (live, voice) = Live::start_with(&self.project, self.what(), s.out_rate as f32, ahead);
            let (desk, voice) = record::booth::open(voice, live.telemetry().clone(), s.out_rate as f32);
            if !s.set_voice(Some(voice)) {
                say(s, "The sound is not running".into());
                return false;
            }
            (self.live, self.booth) = (Some(live), Some(desk));
            self.hear_gear(s);
        }
        true
    }

    /// Keeps the studio playing the project as edited, and takes a finished export: told of and looked for.
    fn refresh(&mut self, s: &mut State) {
        self.clamp();
        self.keys_ready(s);
        self.take_moves(s);
        self.take_keys();
        self.echo(s);
        self.surface(s);
        self.song_tick(s);
        let clock = s.clock_in();
        if clock.is_some_and(|c| c.running) {
            self.start(s);
        }
        if let Some(live) = &mut self.live
            && let Some(bpm) = live.follow(clock, f64::from(self.project.bpm))
        {
            self.project.bpm = bpm as f32;
        }
        let what = self.what();
        let (plan, under_way) = (self.plan(false), self.under_way());
        if let Some(live) = &mut self.live {
            // Only the click and the pattern's part follow while playing: the start and count-in hold until the next
            // play.
            let held = if under_way { live.planned() } else { plan };
            live.plan(Plan { click: plan.click, sound: plan.sound, part: plan.part, ..held });
        }
        if let Some(moved) = self.live.as_mut().and_then(|l| l.plugin_windows(&self.project)) {
            if moved.edit {
                self.edit();
            }
            self.project = moved.project;
        }
        if let Some(live) = &mut self.live {
            live.sync(
                self.rec.heard(mixer_auto::played(&mut self.desk.auto, &self.project, self.history.song), self.clip),
                what,
            );
        }
        self.transport_tick();
        self.aim_keys();
        self.sound_tick(s);
        self.wave_tick(s);
        self.roll_tick();
        self.roll_heard(s);
        self.pads_tick(s);
        self.zones_tick(s);
        self.ed_tick(s);
        self.rec_tick(s);
        self.desk_tick(s);
        self.files_tick(s);
        self.keys_tick(s);
        self.export_tick(s);
        self.sheet_tick(s);
        self.cards_tick();
        self.browser_tick(s);
    }

    fn press(&mut self, s: &mut State, t: Cr) {
        // Where the finger came down, whatever the gear presses meanwhile.
        let (at, fine) = (self.tap, self.fine_drag);
        self.refresh(s);
        let view = self.section;
        self.finger_up(s);
        (self.tap, self.fine_drag) = (at, fine);
        if self.section != view {
            self.work_at(at);
        }
        self.shell.told = self.explain(s, t);
        if !self.shell.told && !self.learn_touch(t) {
            self.press_now(s, t);
        }
    }

    /// Whether `t` stood for a channel taken away since the picture it is on was drawn.
    fn gone(&self, t: Cr) -> bool {
        let there = self.project.channels.len();
        matches!(t, Cr::Channel(c) | Cr::Mute(c) | Cr::Route(c) | Cr::Step(c, _) if c >= there)
    }

    fn press_now(&mut self, s: &mut State, t: Cr) {
        (self.grab, self.fx.grip, self.touch.lane_edit, self.midi.edited) = (None, None, false, false);
        self.rack_let_go();
        if self.gone(t) {
            return;
        }
        // Another finger resting on a row meant the row as it was before this.
        if !matches!(t, Cr::Channel(_) | Cr::Mute(_) | Cr::Route(_) | Cr::Step(..)) {
            s.fingers_spent(|t| {
                matches!(t, Target::Create(Cr::Channel(_) | Cr::Mute(_) | Cr::Route(_) | Cr::Step(..)))
            });
        }
        // A touch anywhere takes the name typed so far.
        // (The words that find an action are no name: a touch picks from the list, it does not press Enter.)
        if let Some(what) = self.naming.as_ref().map(|n| n.0) {
            self.windows.stirred = false;
            self.typed_end(what != Named::Action);
            if self.windows.stirred
                && matches!(t, Cr::Win(windows::Wn::Mine(_) | windows::Wn::Name(_) | windows::Wn::Forget(_)))
            {
                return;
            }
            // The lists of files are in another order now: what was touched is not what is there.
            if matches!((what, t), (Named::File(..), Cr::File(_))) {
                self.shelf.moved = true;
                return;
            }
        }
        // An open tool of the roll is kept by whatever else is pressed; an undo only puts its notes back.
        if !matches!(t, Cr::Roll(_) | Cr::Play | Cr::Click | Cr::More | Cr::Shield) && self.roll_leave(t == Cr::Undo) {
            return;
        }
        if let Some(id) = self.learnable(t) {
            self.turned(id);
        }
        if self.song_press(s, t) {
            return self.clamp();
        }
        match t {
            Cr::Roll(t) => self.roll_press(s, t),
            Cr::Sound(t) => self.sound_press(s, t),
            Cr::Wave(t) => self.wave_press(s, t),
            Cr::Rack(t) => self.rack_press(s, t),
            Cr::Pads(t) => self.pads_press(s, t),
            Cr::Zones(t) => self.zones_press(s, t),
            Cr::Edit(t) => self.ed_press(s, t),
            Cr::Rec(t) => self.rec_press(s, t),
            Cr::Shell(t) => self.shell_press(t),
            Cr::Win(t) => self.win_press(s, t),
            Cr::Key(t) => self.keys_press(s, t),
            Cr::Transport(t) => self.transport_press(s, t),
            Cr::Play => self.play(s),
            Cr::Record => {
                self.recording = !self.recording;
                self.start(s);
            }
            Cr::Learn => {
                self.learning = !self.learning;
                self.links().cancel();
                self.start(s);
            }
            Cr::Mode => self.song = !self.song,
            Cr::Tempo(by) => {
                self.edit();
                self.project.bpm = pulse::tempo((self.project.bpm + f32::from(by)).round());
            }
            Cr::Sig => self.open_transport(s, transport::Sheet::Metre, t),
            Cr::Undo | Cr::Redo if self.ed_undo(t == Cr::Undo) => {}
            Cr::Undo => {
                let lanes = self.lanes_mark();
                let launched = self.launched_patterns();
                let was = self.history.song;
                self.dirty |= self.history.undo(&mut self.project);
                self.lanes_find(lanes);
                self.patterns_went(launched);
                self.panel.keeping = None;
                self.song_changed(was);
                self.roll.sel.clear();
                self.list.sel.clear();
                self.list.perf.relight(&mut self.project);
            }
            Cr::Redo => {
                let lanes = self.lanes_mark();
                let launched = self.launched_patterns();
                let was = self.history.song;
                self.dirty |= self.history.redo(&mut self.project);
                self.lanes_find(lanes);
                self.patterns_went(launched);
                self.panel.keeping = None;
                self.song_changed(was);
                self.roll.sel.clear();
                self.list.sel.clear();
                self.list.perf.relight(&mut self.project);
            }
            Cr::Save => self.save(s),
            Cr::Shield => {}
            Cr::More => {
                self.bars.more ^= true;
                self.bars.more_at = Some(crate::clock::now());
            }
            Cr::Files => self.open_sheet(None),
            Cr::Starter => {
                self.edit();
                let demo = crate::create::template(1).patterns.swap_remove(0);
                let pat = &mut self.project.patterns[self.pattern];
                for (row, from) in pat.steps.iter_mut().zip(&demo.steps) {
                    row.iter_mut().zip(from.iter().cycle()).for_each(|(v, &d)| *v = d);
                }
            }
            Cr::File(f) => self.file_press(s, f),
            Cr::Solo => {
                self.edit();
                let c = self.channel;
                self.project.channels[c].solo ^= true;
            }
            Cr::StripSolo(i) => {
                self.edit();
                self.project.strips[i].solo ^= true;
            }
            Cr::Click => self.click ^= true,
            Cr::CountIn => self.count_in ^= true,
            Cr::AutoArrange => {
                self.edit();
                arrange::auto_arrange(&mut self.project, self.pattern);
                self.choose(Vec::new(), None);
                self.fit_song();
                say(s, "A song grown from the pattern: press Undo to go back".into());
            }
            Cr::NextSection => {
                self.edit();
                let name = arrange::add_next(&mut self.project, self.pattern);
                self.clip = Some(self.project.clips.len() - 1);
                say(s, format!("{name} added at the end"));
            }
            Cr::Mark => {
                self.edit();
                self.project.toggle_marker(self.cursor);
            }
            Cr::Loop => {
                self.edit();
                // Round all the chosen clips.
                let v = self.chosen_clips();
                let clips = v.iter().filter_map(|&i| self.project.clips.get(i));
                let ends = clips.clone().map(|c| c.at).min().zip(clips.map(|c| c.end_ticks().div_ceil(STEP)).max());
                self.project.looped = match (self.project.looped, ends) {
                    (None, Some(ends)) => Some(ends),
                    _ => None,
                };
            }
            Cr::NewArrangement => {
                self.unpause();
                self.edit();
                self.project.add_arrangement();
                self.choose(Vec::new(), None);
            }
            Cr::Launch => self.launch_mode(),
            Cr::Find => {
                self.finding ^= true;
                self.scroll[3] = 0.0;
            }
            Cr::Export => self.open_sheet(Some(browser_files::EXPORT)),
            // Pressed when the finger lifts, so the page can be dragged along by them.
            Cr::Out(_) | Cr::Midi(_) | Cr::Audio(_) => self.grab = Some(Grab::Level(self.sheet.scroll)),
            Cr::Sheet(t) => self.sheet_press(s, t),
            Cr::Browse(t) => self.browser_press(s, t),
            Cr::Metre => {
                self.edit();
                self.project.step_metre(self.cursor, &SIGS);
            }
            Cr::Section(n) => {
                self.section = n;
                self.bring_up(n);
                self.roll.centre |= n == PIANO;
                if n == BROWSE {
                    self.browse_tab(s, self.browse);
                }
            }
            Cr::BrowseTab(n) => self.browse_tab(s, n),
            Cr::Pattern(by) => {
                let n = self.project.patterns.len() as isize;
                self.pattern = (self.pattern as isize + by as isize).rem_euclid(n) as usize;
            }
            Cr::NewPattern => {
                self.edit();
                self.pattern = self.project.add_pattern();
            }
            Cr::ClonePattern => {
                self.edit();
                self.pattern = self.project.clone_pattern(self.pattern);
            }
            Cr::Channel(c) => self.channel_press(s, c),
            // Muted when the finger lifts: held, it is soloed instead.
            Cr::Mute(_) => self.grab = Some(Grab::Level(self.scroll[0])),
            Cr::Route(c) => self.route_press(c),
            Cr::Fader(i) => self.fader_press(i),
            Cr::Turn(id) => {
                self.turn_press(id);
                self.pick_turn(id);
            }
            Cr::Mix(m) => self.mix_press(s, m),
            Cr::Fx(t) => self.fx_press(s, t),
            Cr::Rename(what) => self.rename(s, what),
            Cr::StripMute(i) => {
                self.edit();
                self.project.strips[i].mute ^= true;
            }
            Cr::Step(c, k) => self.step_press(c, usize::from(k)),
            Cr::RemoveChannel => self.remove_channels(),
            Cr::Beat => self.beat(),
            Cr::Fill(k) => self.rack_fill(usize::from(k)),
            // The song's own: `song_press` took them.
            Cr::Lane | Cr::Ruler | Cr::TempoLane | Cr::Song(_) => {}
            // Taken when the finger lifts, so the list can be dragged along and a row dragged out of it.
            Cr::Item(_) => self.grab = Some(Grab::Level(self.scroll[3])),
            Cr::AddChannel => self.take(s, false),
            Cr::AddClip => self.add_clip(s),
        }
        self.clamp();
    }

    /// Lays the next style's beat over the first four channels' steps, the drums of a new project.
    fn beat(&mut self) {
        self.edit();
        let (_, rows) = ideas::BEATS[self.beat % ideas::BEATS.len()];
        self.beat += 1;
        let p = &mut self.project.patterns[self.pattern];
        for (steps, row) in p.steps.iter_mut().zip(rows) {
            for (i, v) in steps.iter_mut().enumerate() {
                *v = row[i % 16];
            }
        }
    }

    fn find_stems(&mut self, s: &State) {
        if self.browse != 2 {
            return;
        }
        self.stems = s
            .entries
            .iter()
            .filter_map(|e| {
                let p = e.path()?;
                match djsugar_engine::stems::find(p)? {
                    djsugar_engine::stems::StemSource::Files(f) => Some((e.title.to_string(), f)),
                    djsugar_engine::stems::StemSource::NiStem(_) => None,
                }
            })
            .flat_map(|(t, f)| {
                f.into_iter().zip(STEM_NAMES).map(move |(p, n)| (format!("{t} - {n}"), p)).collect::<Vec<_>>()
            })
            .collect();
    }

    fn delete(&mut self) {
        if self.section == SONG {
            let gone = self.chosen_clips();
            if !gone.is_empty() {
                self.edit();
                gone.iter().rev().for_each(|&i| drop(self.project.clips.remove(i)));
                self.choose(Vec::new(), None);
            }
        } else if self.section == PIANO {
            self.roll_do(pianoroll::Pr::Delete);
        }
    }

    fn drag(&mut self, t: Cr, x: f32, y: f32) {
        if self.song_drag(x, y) || self.rack_drag(t, x, y) {
            return;
        }
        let (dx, dy) = (x - self.tap.0, y - self.tap.1);
        match (t, self.grab) {
            (Cr::Roll(t), _) => self.roll_drag(t, x, y),
            (Cr::Win(t), _) => self.win_drag(t, (x, y)),
            (Cr::Key(keys::Kk::Run(_)), Some(Grab::Level(from))) => self.keys_drag(from, dy),
            (Cr::Transport(t), _) => self.transport_drag(t, (dx, dy)),
            (Cr::Sound(sound::Sp::Wave), _) => self.sound_drag(x),
            (Cr::Wave(t), _) => self.wave_drag(t, (x, y)),
            (Cr::Pads(t), _) => self.pads_drag(t, x, y),
            (Cr::Zones(t), _) => self.zones_drag(t, x, y),
            (Cr::Sound(sound::Sp::Preset(_) | sound::Sp::Own(_)), Some(Grab::Level(from))) => {
                self.presets_drag(from, dy)
            }
            (Cr::Edit(t), _) => self.ed_drag(t, x, y),
            (Cr::Rec(record::Rc::Lane(record::lanes::Ln::Sweep(_))), _) => self.lanes_drag(x),
            (Cr::Fader(_), Some(Grab::Level(_))) => self.fader_drag(dy),
            (Cr::Turn(id), Some(Grab::Level(v))) => {
                self.turn_drag(id, v, (dx, dy));
                self.pick_turned(id);
            }
            (Cr::Mix(m), _) => self.mix_drag(m, x, y),
            (Cr::Fx(t), _) => self.fx_drag(t, x, y),
            (Cr::Item(_), Some(Grab::Level(from))) => self.scroll[3] = (from - dy).max(0.0),
            (Cr::File(f), Some(Grab::Level(from))) => self.file_drag(f, from, dy),
            (Cr::Sheet(browser_files::Sh::Body) | Cr::Out(_) | Cr::Midi(_) | Cr::Audio(_), Some(Grab::Level(from))) => {
                self.sheet.scroll = (from - dy).max(0.0);
            }
            (Cr::Rack(_) | Cr::Channel(_) | Cr::Mute(_), Some(Grab::Level(from))) => {
                self.scroll[0] = (from - dy).max(0.0);
            }
            _ => {}
        }
    }

    /// A finger lifted: a tap on what was already chosen takes it away, a tap on a mixer control steps it.
    fn release(&mut self, s: &mut State, t: Cr, at: (f32, f32)) -> bool {
        if let Some(c) = self.carry.take() {
            self.grab = None;
            self.put_down(s, *c, at);
            return true;
        }
        if let Cr::Win(t) = t {
            self.win_release(t, at);
            return true;
        }
        if let Cr::Pads(t) = t {
            return self.pads_release(s, t, at);
        }
        if let Cr::Zones(t) = t {
            return self.zones_release(t);
        }
        if let Cr::Edit(t) = t {
            self.ed_release(s, t, at);
            return true;
        }
        if let Cr::Rec(record::Rc::Lane(record::lanes::Ln::Sweep(_))) = t {
            self.lanes_release(at.0);
            return true;
        }
        if self.touch.pinch.take().is_some() {
            (self.grab, self.list.hold) = (None, None);
            return true;
        }
        if let Some(done) = self.song_release(s, at) {
            return done;
        }
        let still = (at.0 - self.tap.0).hypot(at.1 - self.tap.1) < 6.0;
        if let Cr::Mix(m) = t {
            self.mix_release(s, m, still);
            return true;
        }
        if let Cr::Wave(t) = t {
            self.wave_release(s, t, still);
            return true;
        }
        if let Cr::Transport(t) = t {
            self.transport_release(s, t, still);
            return true;
        }
        if self.rack_release(s, t, still) {
            return true;
        }
        if let Cr::Roll(t) = t {
            return self.roll_release(t, at);
        }
        if t == Cr::Fx(fxui::Fx::Grip) {
            self.grip_release(s);
            return true;
        }
        let grab = self.grab.take();
        if !still {
            return grab.is_some();
        }
        match (t, grab) {
            (Cr::Mute(c), Some(_)) if c < self.project.channels.len() => {
                self.edit();
                self.project.channels[c].mute ^= true;
            }
            (Cr::Sound(t), _) => self.sound_release(s, t),
            (Cr::Fx(fxui::Fx::Fm(fxui_fm::Fm::Route(n))), _) => self.fm_pick(n),
            (Cr::Item(i), Some(_)) => self.browse_tap(s, i),
            (Cr::Out(t), _) => self.export_press(s, t),
            (Cr::Midi(t), _) => self.midi_press(s, t),
            (Cr::Audio(t), _) => self.audio_press(s, t),
            (Cr::File(f), _) => self.file_tap(s, f),
            (Cr::Key(k), Some(_)) => self.keys_tap(s, k),
            _ => {}
        }
        self.clamp();
        true
    }

    /// What `key` does on the keys everything ships with: see [`Create::key`].
    fn shell_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        // The views first, wherever keys go, as no view has a use for these.
        let view = match key {
            Key::F(5) => Some(SONG),
            Key::F(6) => Some(RACK),
            Key::F(7) => Some(PIANO),
            Key::F(8) => Some(SOUND),
            Key::F(9) => Some(MIXER),
            _ => None,
        };
        if let Some(n) = view {
            (self.section, self.files) = (n, false);
            return true;
        }
        match key {
            Key::Escape if self.windows_shut() => {}
            Key::Escape if self.list.menu.is_none() && !self.files && self.lanes_key() => {}
            Key::Escape if self.shell.asking => self.shell.asking = false,
            // The tracker's own Tab goes from column to column.
            Key::Tab
                if !m.ctrl
                    && !m.alt
                    && !self.editing()
                    && (self.keys.by_name || self.place() != keys::At::Rack || !self.rack.tracker.on) =>
            {
                return self.next_view(m.shift);
            }
            Key::Char('w') if m.ctrl => return self.shut_this(),
            Key::Escape if self.transport_shut() => {}
            Key::Space if m.ctrl => self.press(s, Cr::Transport(transport::Tp::Pause)),
            Key::Char('t') if m.ctrl && m.shift => self.shell_press(shell::Sh::Tap),
            _ => return self.view_key(s, key, m),
        }
        true
    }

    fn view_key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        if self.ed_key(s, key, m) {
            return true;
        }
        // With its list on the screen, the browser is walked by the arrows.
        if self.section == BROWSE && !self.files && self.browser_key(s, key) {
            return true;
        }
        if self.section == RACK && !self.files && self.rack_key(s, key, m) {
            return true;
        }
        let pads = self.section == SOUND && !self.files && self.pads_open() && !self.knobs_shown() && !self.editing();
        if pads && !(m.ctrl || m.alt || m.meta) && self.pads_key(s, key) {
            return true;
        }
        if self.section == PIANO && !self.files && self.roll_key(s, key, m) {
            return true;
        }
        if self.song_key(s, key, m) {
            return true;
        }
        match key {
            Key::Space => self.press(s, Cr::Play),
            Key::Char('z') if m.ctrl && m.shift => self.press(s, Cr::Redo),
            Key::Char('z') if m.ctrl => self.press(s, Cr::Undo),
            Key::Char('y') if m.ctrl => self.press(s, Cr::Redo),
            Key::Char('s') if m.ctrl && m.shift => self.save_version(s),
            Key::Char('s') if m.ctrl => self.save(s),
            Key::Escape if self.shelf.menu.is_some() => self.shelf.menu = None,
            Key::Escape if self.files => self.files = false,
            Key::Char('l') if !m.ctrl => self.press(s, Cr::Mode),
            Key::Escape if self.wave_back() || self.fx_back(s) => {}
            _ if self.section == MIXER && self.mixer_key(s, key, m) => {}
            Key::Delete | Key::Backspace => self.delete(),
            Key::Char(c @ '1'..='5') if !m.ctrl => self.section = c as u8 - b'1',
            _ => return false,
        }
        self.clamp();
        true
    }

    fn wheel(&mut self, x: f32, y: f32, dy: f32, m: Mods) -> bool {
        if self.section == windows::CHANGES && !self.bars.areas[3].hit(x, y) {
            self.file_wheel((x, y), dy);
            return true;
        }
        if self.files && !self.bars.areas[3].hit(x, y) {
            self.sheet.wheel(dy);
            self.file_wheel((x, y), dy);
            return true;
        }
        if self.section == SOUND && self.hardware_shown() && !self.bars.areas[3].hit(x, y) {
            self.sheet.wheel(dy);
            return true;
        }
        if self.rack_wheel(x, y, dy)
            || self.ed_wheel(x, y, dy, m.ctrl)
            || self.pads_wheel(x, y, dy)
            || self.wave_wheel(x, y, dy)
            || self.strip_wheel(x, y, dy)
            || self.sound_wheel(x, y, dy)
            || self.section == MIXER && self.mix_wheel(x, y, dy)
        {
            return true;
        }
        let Some(n) = self.bars.areas.iter().position(|a| a.hit(x, y)) else { return false };
        match n {
            1 => self.roll_wheel(x, y, dy, m),
            _ => self.scroll[n] = (self.scroll[n] - dy).max(0.0),
        }
        true
    }

    fn paint(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        p.rect(r.x, r.y, r.w, r.h, 0.0, kit::INK1);
        self.bars.areas = [Rect::new(0.0, 0.0, 0.0, 0.0); 4];
        // Wide, the browser stands docked in its own column and leaves the switcher.
        let wide = r.w >= WIDE;
        self.settle(wide);
        if let Some(was) = self.bars.was.filter(|&w| w != self.section) {
            self.bars.swap = Some((was, crate::clock::now()));
        }
        self.bars.was = Some(self.section);
        let slide = self.bars.swap.map(|(from, at)| (from, kit::ease(at, kit::SLIDE)));
        let glide = slide.map_or(f32::from(self.section), |(from, k)| {
            f32::from(from) + (f32::from(self.section) - f32::from(from)) * k
        });
        self.bars.strip = None;
        self.bars.spill.clear();
        self.bars.spilt.clear();
        let body = if wide { self.desk_bar(p, s, r, glide) } else { self.phone_bar(p, s, r, glide) };
        // A phone's bar has room where a page puts no tools; else it goes under the bars, and a page's own tools.
        let down = if wide || self.files { 2.0 * TOUCH } else { kit::S2 };
        let empty = self.bars.strip.filter(|st| !self.has_tools() && st.y < body.y);
        let empty = empty.map(|st| Rect::new(st.x, st.y + kit::S2, st.w, TOUCH));
        self.bars.notice = (Rect::new(r.x, body.y + down, r.w, TOUCH), empty);
        let mark = p.mark();
        if self.files {
            self.draw_sheet(p, s, body);
            let k = self.bars.files_at.map_or(1.0, |at| kit::ease(at, kit::OPEN));
            p.fade_since(mark, (0.0, (1.0 - k) * kit::S4), k);
        } else {
            self.views(p, s, body);
        }
        if self.files {
            self.windows_clear();
        }
        // A new section slides in from the side it lies on as it fades up.
        if let Some((from, k)) = slide {
            let side = if self.section > from { 1.0 } else { -1.0 };
            if !self.split_now() {
                p.fade_since(mark, ((1.0 - k) * side * kit::S5, 0.0), k);
            }
            if k >= 1.0 {
                self.bars.swap = None;
            }
        }
        if !wide {
            self.count_badge(p, body);
            self.more_panel(p, s, r, body.y);
        }
        self.left_card(p, s, body);
        self.transport_sheet(p, s, r);
        if !self.menu_afar() {
            self.draw_knob_menu(p, s, r);
        }
        self.carried(p, s);
        self.layouts(p, s, r);
        self.keys_sheet(p, s, r);
        self.touches_seen(s);
        self.draw_ties(p, s);
    }

    /// The open section in `body`.
    fn view(&mut self, p: &mut Painter, s: &mut State, body: Rect) {
        match self.section {
            RACK => self.rack(p, s, body),
            PIANO => self.piano_roll(p, s, body),
            SONG => self.song(p, s, body),
            MIXER => self.mixer(p, s, body),
            SOUND if self.editing() => self.ed_paint(p, s, body),
            SOUND if self.pads_open() && !self.knobs_shown() => self.pads_section(p, s, body),
            SOUND => self.sound_section(p, s, body),
            windows::CHANGES => self.changes_view(p, s, body),
            _ => self.browser(p, s, body),
        }
    }

    /// A desktop's bars: the transport, the docked browser, and the view switcher where the transport has no room
    /// for it; returns the room under them.
    fn desk_bar(&mut self, p: &mut Painter, s: &mut State, r: Rect, glide: f32) -> Rect {
        let mut y = r.y + self.transport(p, s, r, glide);
        let r = if r.h >= 640.0 {
            let foot = Rect::new(r.x, r.y + r.h - shell::FOOT, r.w, shell::FOOT);
            self.foot(p, s, foot);
            Rect::new(r.x, r.y, r.w, r.h - shell::FOOT)
        } else {
            r
        };
        let body = self.browser_column(p, s, Rect::new(r.x, y, r.w, r.y + r.h - y));
        if r.w < ONE_BAR {
            let tw = ((SECTIONS.len() - 1) as f32 * 104.0).min(body.w - 2.0 * kit::S2 - TOUCH);
            let bar = Rect::new(body.x + kit::S2, y + 6.0, tw, kit::SWITCHER - kit::S3);
            self.switcher(p, s, bar, SECTIONS.len() - 1, glide);
            self.windows_button(p, s, Rect::new(bar.x + tw, bar.y, TOUCH, bar.h));
            // The master stands past the switcher, where a wider bar has it in the transport.
            let x = bar.x + tw + TOUCH + kit::S4;
            let end = body.x + body.w - kit::S2;
            // Narrower still, the engine's meter has no place in the transport either and stands before it.
            let engine = Target::Create(Cr::Transport(transport::Tp::Open(transport::Sheet::Engine)));
            let meter = if s.rect_of(engine).is_some() { 0.0 } else { ENGINE_W + kit::S2 };
            let w = Self::master_width(end - x - meter);
            self.master_well(p, s, end - w, y, w, false);
            if meter > 0.0 {
                self.engine_well(p, s, Rect::new(end - w - meter, y, ENGINE_W, TOUCH));
            }
            y += kit::SWITCHER;
        }
        Rect::new(body.x, y, body.w, r.y + r.h - y)
    }

    /// The switch between the first `shown` sections in `r`; where the browser is docked, it is left out.
    fn switcher(&self, p: &mut Painter, s: &mut State, r: Rect, shown: usize, glide: f32) {
        let items = SECTIONS.iter().zip(SECTION_MARKS).take(shown).map(|(&l, m)| (Some(m), l));
        // Beside the sections, a view with no tab leaves the last one lit.
        let last = self.windows.main_of(self.section, shown);
        let glide = if last == self.section { glide.min(shown as f32 - 1.0) } else { f32::from(last) };
        let on = (usize::from(last), glide);
        kit::marked_tabs(p, s, r, items, on, |n| Target::Create(Cr::Section(n as u8)));
    }

    /// A phone's one bar: play and record, the sections, the open section's tools in the room left, undo and
    /// MORE for the rest. Too narrow for the tools beside them, they take a second row. Returns the room under.
    fn phone_bar(&mut self, p: &mut Painter, s: &mut State, r: Rect, glide: f32) -> Rect {
        let row = TOUCH + 2.0 * kit::S1;
        let y = r.y + kit::S1;
        let roomy = r.w >= 640.0;
        let play = Rect::new(r.x + kit::S2, y, TOUCH, TOUCH);
        let rec = Rect::new(play.x + TOUCH + kit::S1, y, TOUCH, TOUCH);
        let x = if roomy { rec.x + TOUCH + kit::S2 } else { rec.x };
        let more = Rect::new(r.x + r.w - kit::S2 - TOUCH, y, TOUCH, TOUCH);
        let undo = Rect::new(more.x - kit::S1 - TOUCH, y, TOUCH, TOUCH);
        let tw = (SECTIONS.len() as f32 * 50.0 + kit::S1).min(more.x - kit::S1 - x);
        let right = if roomy { undo.x } else { more.x } - kit::S2;
        let room = right - (x + tw + kit::S2);
        let (strip, h) = if room >= 3.0 * TOUCH {
            (Rect::new(x + tw + kit::S2, y, room, TOUCH), row)
        } else {
            let h = if self.has_tools() { 2.0 * row } else { row };
            (Rect::new(r.x + kit::S2, y + row, r.w - 2.0 * kit::S2, TOUCH), h)
        };
        p.rect(r.x, r.y, r.w, h, 0.0, kit::INK2);
        p.rect(r.x, r.y + h - 1.0, r.w, 1.0, 0.0, kit::INK0);
        self.play_button(p, s, play);
        if roomy {
            self.record_button(p, s, rec);
            let label = (Some(Icon::Undo), "Undo");
            kit::tool(p, s, undo, label, Look::Quiet, Target::Create(Cr::Undo));
        }
        self.switcher(p, s, Rect::new(x, y, tw, TOUCH), SECTIONS.len(), glide);
        let look = if self.bars.more { Look::On(SUGAR) } else { Look::Quiet };
        kit::tool(p, s, more, (Some(Icon::More), "More"), look, Target::Create(Cr::More));
        self.bars.strip = Some(strip);
        Rect::new(r.x, r.y + h, r.w, r.h - h)
    }

    /// Where a passing message `w` wide goes over Create: its top, and the width it is centred in.
    pub(super) fn notice_room(&self, w: f32) -> Rect {
        let (under, empty) = self.bars.notice;
        empty.filter(|e| w <= e.w).unwrap_or(under)
    }

    /// Whether what is open has a row of tools: a phone held upright keeps room for them only then.
    fn has_tools(&self) -> bool {
        match self.section {
            _ if self.files => false,
            RACK | PIANO | SONG => true,
            MIXER => self.insert.is_none_or(|(i, _)| i >= self.project.strips.len()),
            _ => self.editing(),
        }
    }

    /// Play, solid in its own green while the studio runs.
    fn play_button(&self, p: &mut Painter, s: &mut State, r: Rect) {
        let playing = self.playhead().is_some();
        let (mark, look) = match () {
            () if playing => (Icon::Stop, Look::Main(kit::PLAY)),
            // It plays once a key is struck, or on from where it is held.
            () if self.waiting() || self.head().is_some() => (Icon::Play, Look::On(kit::PLAY)),
            () => (Icon::Play, Look::Plain),
        };
        kit::icon_button(p, s, r, mark, look, Target::Create(Cr::Play));
    }

    /// Playing held where it is: lit while it is, and nothing to hold while nothing plays.
    fn pause_button(&self, p: &mut Painter, s: &mut State, r: Rect) {
        let held = self.playhead().is_none() && self.head().is_some();
        let look = if held { Look::On(kit::PLAY) } else { Look::Plain };
        kit::icon_button(p, s, r, Icon::Pause, look, Target::Create(Cr::Transport(transport::Tp::Pause)));
    }

    /// What Play plays: the open pattern round and round, or the song.
    fn mode_switch(&self, p: &mut Painter, s: &mut State, r: Rect) {
        let items = [(Some(Icon::Pattern), "Pattern"), (Some(Icon::Song), "Song")];
        let on = usize::from(self.song);
        kit::marked_tabs(p, s, r, items.into_iter(), (on, on as f32), |n| {
            Target::Create(Cr::Transport(transport::Tp::Mode(n == 1)))
        });
    }

    fn record_button(&self, p: &mut Painter, s: &mut State, r: Rect) {
        let look = if self.recording { Look::Main(kit::REC) } else { Look::Plain };
        kit::icon_button(p, s, r, Icon::Rec, look, Target::Create(Cr::Record));
    }

    /// The transport's less used switches and the project's buttons, as each stands now: `f` is given its word,
    /// how it is drawn and what it does. Counting in, the beats to go stand on the count-in.
    fn actions(&self) -> [(Cow<'static, str>, Look, Cr); 7] {
        let lit = |on: bool, tint: u32| if on { Look::On(tint) } else { Look::Quiet };
        let beat = 16.0 / f32::from(self.project.sig.1.max(1));
        let left = self.live.as_ref().and_then(Live::counting);
        let count = left.map_or(Cow::Borrowed("Count in"), |c| format!("{} to go", (c / beat).ceil()).into());
        let armed = self.armed();
        [
            ("Click".into(), lit(self.click, SUGAR), Cr::Click),
            (count, lit(self.count_in, SUGAR), Cr::CountIn),
            (if armed { "Move it" } else { "Learn" }.into(), lit(self.learning, kit::NOTE), Cr::Learn),
            ("Tap".into(), Look::Quiet, Cr::Shell(shell::Sh::Tap)),
            ("Save".into(), Look::Quiet, Cr::Save),
            ("Files".into(), Look::Quiet, Cr::Files),
            (if self.out.busy() { "Writing" } else { "Export" }.into(), Look::Main(SUGAR), Cr::Export),
        ]
    }

    /// The tempo between its steps, and the metre after them, along `r` from its left; returns where they end.
    fn tempo_set(&self, p: &mut Painter, s: &mut State, r: Rect, gap: f32) -> f32 {
        let step = |x: f32| Rect::new(x, r.y, TOUCH, r.h);
        kit::icon_button(p, s, step(r.x), Icon::Minus, Look::Quiet, Target::Create(Cr::Tempo(-1)));
        let w = TEMPO_W;
        let x = r.x + TOUCH;
        self.tempo_number(p, s, Rect::new(x, r.y, w, r.h));
        kit::icon_button(p, s, step(x + w), Icon::Plus, Look::Quiet, Target::Create(Cr::Tempo(1)));
        let sig = step(x + w + TOUCH + gap);
        let mut line = String::with_capacity(8);
        let _ = write!(line, "{}/{}", self.project.sig.0, self.project.sig.1);
        let (d, _) = kit::face(p, s, sig, Look::Quiet, Target::Create(Cr::Sig));
        kit::centred(p, Rect::new(d.x, r.y + 4.0, d.w, 24.0), kit::TITLE, &line);
        kit::centred(p, Rect::new(d.x, r.y + 28.0, d.w, 12.0), kit::CAPTION, "Metre");
        hit(s, sig, Target::Create(Cr::Sig));
        sig.x + sig.w
    }

    /// The MORE panel dropped under a phone's bar, easing open and shut: the clock, tempo, metre, what plays, the
    /// engine and the master, the transport's less used buttons, and the open section's tools the bar had no room
    /// for. A tap beside it shuts it.
    fn more_panel(&mut self, p: &mut Painter, s: &mut State, r: Rect, top: f32) {
        let k = self.bars.more_at.map_or(1.0, |at| kit::ease(at, kit::OPEN));
        let k = if self.bars.more { k } else { 1.0 - k };
        if k <= 0.0 && !self.bars.more {
            return;
        }
        if self.bars.more {
            hit(s, r, Target::Create(Cr::More));
        }
        let mut items: Vec<(Cow<'static, str>, Look, Cr)> = Vec::new();
        if r.w < 640.0 {
            let rec = if self.recording { Look::On(kit::REC) } else { Look::Quiet };
            items.extend([("Record".into(), rec, Cr::Record), ("Undo".into(), Look::Quiet, Cr::Undo)]);
        }
        let held = self.playhead().is_none() && self.head().is_some();
        let pause = if held { Look::On(kit::PLAY) } else { Look::Quiet };
        items.push(("Pause".into(), pause, Cr::Transport(transport::Tp::Pause)));
        items.push(("Start".into(), Look::Quiet, Cr::Transport(transport::Tp::Start)));
        items.push(("Redo".into(), Look::Quiet, Cr::Redo));
        items.extend(self.actions());
        let asks = if self.shell.asking { Look::On(SUGAR) } else { Look::Quiet };
        items.push(("Shortcuts".into(), Look::Quiet, Cr::Key(keys::Kk::Shut)));
        items.push(("Explain".into(), asks, Cr::Shell(shell::Sh::Ask)));
        let spill = std::mem::take(&mut self.bars.spill);
        let spilt = std::mem::take(&mut self.bars.spilt);
        let w = (r.w - 2.0 * kit::S2).min(640.0);
        let x = r.x + r.w - kit::S2 - w;
        // Seven to a row, or eleven with a phone on its side, all as wide, so the panel reads as one block of keys;
        // a long word takes two.
        let per = if w >= 600.0 { 11 } else { 7 };
        let cell = (w - 2.0 * kit::S2) / per as f32;
        let place = |p: &Painter, from: f32, words: &mut dyn Iterator<Item = &str>| {
            let (mut n, mut y) = (0, from);
            let mut at = |word| {
                // A word may fill its cell to the edges before it takes the next one.
                let span = if kit::tool_width(p, Some(Icon::More), word, true) > cell + kit::S1 + 2.0 { 2 } else { 1 };
                if n + span > per {
                    (n, y) = (0, y + 52.0);
                }
                n += span;
                Rect::new(x + kit::S2 + (n - span) as f32 * cell, y, cell * span as f32 - 2.0, TOUCH)
            };
            words.map(&mut at).collect::<Vec<_>>()
        };
        // The clock, tempo, mode and engine take one line or two, and the master one under them.
        let line = TOUCH + kit::S1;
        let lines = if per == 7 { 3.0 } else { 2.0 };
        let own = place(p, top + lines * line + kit::S2, &mut items.iter().map(|i| &*i.0));
        let low = own.last().map_or(top, |b| b.y + 52.0);
        let theirs = place(p, low + kit::S5, &mut spill.iter().map(|i| &spilt[i.0.clone()]));
        let end = theirs.last().map_or(low, |b| b.y + 52.0);
        // Its own layer, so the words of what lies under it stay under it.
        p.layer();
        let mark = p.mark();
        let sheet = Rect::new(x, top, w, end + kit::S1 - top);
        kit::sheet(p, sheet);
        hit(s, sheet, Target::Create(Cr::Shield));
        let (left, right) = (x + kit::S2, x + w - kit::S2);
        let y = top + kit::S1;
        let clock = Rect::new(left, y, CLOCK_W, TOUCH);
        kit::well(p, clock);
        self.position(p, s, clock);
        let end = self.tempo_set(p, s, Rect::new(clock.x + CLOCK_W + kit::S1, y, w, TOUCH), kit::S1);
        let (x2, y2) = if per == 7 { (left, y + line) } else { (end + kit::S2, y) };
        self.mode_switch(p, s, Rect::new(x2, y2, MODE_W, TOUCH));
        self.engine_well(p, s, Rect::new(right - ENGINE_W, y2, ENGINE_W, TOUCH));
        self.master_well(p, s, left, y2 + line, right - left, true);
        for (b, (label, look, t)) in own.into_iter().zip(&items) {
            kit::tool(p, s, b, (mark_of(*t).map(|m| m.0), label), *look, Target::Create(*t));
        }
        if !spill.is_empty() {
            p.rect(x + 1.0, low + 2.0, w - 2.0, 1.0, 0.0, kit::LINE_SOFT);
            p.text(x + kit::S3, low + 18.0, kit::CAPTION, SECTIONS[usize::from(self.section)]);
        }
        for (b, (label, on, t)) in theirs.into_iter().zip(&spill) {
            let look = if *on { Look::On(SUGAR) } else { Look::Quiet };
            let face = (mark_of(*t).map(|m| m.0), &spilt[label.clone()]);
            kit::tool(p, s, b, face, look, Target::Create(*t));
        }
        (self.bars.spill, self.bars.spilt) = (spill, spilt);
        p.fade_since(mark, (0.0, (1.0 - k) * -kit::S4), k);
    }

    /// The transport and project bar; returns its height. Playing at the left, the display (where, tempo, metre),
    /// the view switcher in the room between when there is enough, and the project at the right.
    fn transport(&mut self, p: &mut Painter, s: &mut State, r: Rect, glide: f32) -> f32 {
        let h = kit::BAR;
        p.rect(r.x, r.y, r.w, h, 0.0, kit::INK2);
        p.rect(r.x, r.y + h - 1.0, r.w, 1.0, 0.0, kit::INK0);
        let y = r.y + (h - TOUCH) * 0.5;
        let actions = self.actions();
        let word = |p: &Painter, t: Cr, l: &str| kit::tool_width(p, mark_of(t).map(|m| m.0), l, true);
        let wide = |p: &Painter, of: &[(Cow<'static, str>, Look, Cr)]| -> f32 {
            of.iter().map(|(l, _, t)| word(p, *t, l) + 2.0).sum()
        };
        let (left, own) = actions.split_at(4);
        // The display gives way first: the position, then the air between the groups.
        let set = 3.0 * TOUCH + kit::S1 + TEMPO_W;
        let runs = 3.0 * (TOUCH + kit::S1) + MODE_W + kit::S1;
        let fixed = runs + wide(p, left) + set + 2.0 * TOUCH + wide(p, own) + 2.0 * kit::S2;
        let spare = r.w - fixed;
        let clock = if spare >= 3.0 * kit::S2 + CLOCK_W { CLOCK_W } else { 0.0 };
        let engine = if spare - clock >= 4.0 * kit::S2 + ENGINE_W { ENGINE_W + kit::S1 } else { 0.0 };
        let group = ((spare - clock - engine) / 4.0).clamp(1.0, kit::S4);
        let tool = |p: &mut Painter, s: &mut State, x: &mut f32, (label, look, t): &(Cow<'static, str>, Look, Cr)| {
            let mark = mark_of(*t).map(|m| m.0);
            let w = word(p, *t, label);
            kit::tool(p, s, Rect::new(*x, y, w, TOUCH), (mark, label), *look, Target::Create(*t));
            *x += w + 2.0;
        };
        let mut x = r.x + kit::S2;
        self.play_button(p, s, Rect::new(x, y, TOUCH, TOUCH));
        self.pause_button(p, s, Rect::new(x + TOUCH + kit::S1, y, TOUCH, TOUCH));
        self.record_button(p, s, Rect::new(x + 2.0 * (TOUCH + kit::S1), y, TOUCH, TOUCH));
        x += 3.0 * (TOUCH + kit::S1);
        self.mode_switch(p, s, Rect::new(x, y, MODE_W, TOUCH));
        x += MODE_W + kit::S1;
        for a in left {
            tool(p, s, &mut x, a);
        }
        x += group - 2.0;
        let well = Rect::new(x, y, clock + set, TOUCH);
        kit::well(p, well);
        if clock > 0.0 {
            self.position(p, s, Rect::new(x, y, clock, TOUCH));
            p.rect(x + clock - 1.0, y + 10.0, 1.0, TOUCH - 20.0, 0.0, kit::LINE);
        }
        x = self.tempo_set(p, s, Rect::new(x + clock, y, set, TOUCH), kit::S1);
        if engine > 0.0 {
            self.engine_well(p, s, Rect::new(x + kit::S1, y, ENGINE_W, TOUCH));
            x += engine;
        }
        let mut bx = r.x + r.w - kit::S2 - 2.0 * (TOUCH + 2.0) - wide(p, own) + 2.0;
        if r.w >= ONE_BAR {
            let tw = 5.0 * 92.0;
            let split = TOUCH + kit::S1;
            // In the middle of the bar when nothing is in its way, else next to the display.
            let mid = r.x + (r.w - tw) * 0.5;
            let at = if mid >= x + group && mid + tw + split + group <= bx { mid } else { x + group };
            self.switcher(p, s, Rect::new(at, y + 4.0, tw, 40.0), SECTIONS.len() - 1, glide);
            self.windows_button(p, s, Rect::new(at + tw + kit::S1, y, TOUCH, TOUCH));
            let from = at + tw + split + group;
            self.master_well(p, s, from, y, bx - group - from, false);
        }
        for (label, t) in [("Undo", Cr::Undo), ("Redo", Cr::Redo)] {
            tool(p, s, &mut bx, &(label.into(), Look::Quiet, t));
        }
        for a in own {
            tool(p, s, &mut bx, a);
        }
        h
    }

    /// A row of tool buttons along the top of `r`, onto more rows when narrow; on a phone they stand in the bar's
    /// room instead and those past it wait in the MORE panel. Where the last ended, and the height taken.
    fn tool_row(&mut self, p: &mut Painter, s: &mut State, r: Rect, items: &[(&str, bool, Cr)]) -> (f32, f32) {
        tool_row(&mut self.bars, p, s, r, items)
    }
}

/// What a sound is known by in lists: its mark, its colour and its kind's word.
fn sound_mark(sound: &Sound) -> (Icon, u32, &'static str) {
    use djsugar_studio::instrument::presets::{Family, PRESETS};
    match sound {
        Sound::Drum(_) => (Icon::Drum, kit::DRUMS, "Drum"),
        Sound::Bass808 => (Icon::Bass, kit::LOWS, "808"),
        Sound::Synth { wave, .. } => (Icon::Sound, kit::NOTE, WAVES[usize::from(*wave).min(WAVES.len() - 1)]),
        Sound::Preset(n) => {
            let family = PRESETS[usize::from(*n).min(PRESETS.len() - 1)].family;
            match family {
                Family::Bass => (Icon::Bass, kit::LOWS, "Bass"),
                Family::Lead => (Icon::Sound, kit::NOTE, "Lead"),
                Family::Keys => (Icon::Keys, kit::AUDIO, "Keys"),
                Family::Pad => (Icon::Pad, kit::NOTE, "Pad"),
                Family::Pluck => (Icon::Pluck, kit::AUTO, "Pluck"),
                Family::Bell => (Icon::Bell, kit::AUTO, "Bell"),
                Family::Kit => (Icon::Drum, kit::DRUMS, "Kit"),
                Family::Strings => (Icon::Pad, kit::LOWS, "Strings"),
                Family::Fx => (Icon::Wand, kit::AUTO, "Effect"),
                Family::Drum => (Icon::Drum, kit::DRUMS, "Drum"),
            }
        }
        Sound::Sample(..) => (Icon::Sound, kit::AUDIO, "Sample"),
        Sound::Studio(spec) => match spec.kind {
            Inst::Boom => (Icon::Bass, kit::LOWS, "Boom"),
            Inst::Bass808 => (Icon::Bass, kit::LOWS, "808"),
            Inst::Bass => (Icon::Bass, kit::LOWS, "Bass"),
            Inst::Drum | Inst::Drums => (Icon::Drum, kit::DRUMS, "Drum"),
            Inst::Organ | Inst::Piano | Inst::Epiano => (Icon::Keys, kit::AUDIO, "Keys"),
            Inst::Struck => (Icon::Pluck, kit::AUTO, "Pluck"),
            _ => (Icon::Sound, kit::NOTE, "Synth"),
        },
        Sound::Kit(_) => (Icon::Rack, kit::DRUMS, "Pads"),
        Sound::Multi(..) => (Icon::Keys, kit::AUDIO, "Keys"),
        Sound::Zones(_) => (Icon::Keys, kit::AUDIO, "Zones"),
        Sound::Table(_) | Sound::Wave(_) => (Icon::Bass, kit::NOTE, "Table"),
        Sound::Partials(_) => (Icon::Spectrum, kit::NOTE, "Partials"),
        Sound::Grains(_) => (Icon::Steps, kit::NOTE, "Grains"),
        Sound::Plugin(_) => (Icon::Link, kit::NOTE, "Plugin"),
        Sound::Midi(_) => (Icon::Learn, kit::NOTE, "MIDI"),
    }
}

/// `word` with its first letter a capital.
fn capital(word: &str) -> String {
    let mut word = word.to_owned();
    if let Some(first) = word.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    word
}

/// A file's name without its folder or ending.
fn stem(p: &std::path::Path) -> String {
    p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn say(s: &mut State, text: String) {
    s.toast = Some((text, crate::clock::now()));
}

/// Where chips for `labels` stand along `r`, a row after another as they wrap.
fn lay<'a>(p: &Painter, r: Rect, labels: impl Iterator<Item = &'a str>) -> Vec<Rect> {
    let mut f = Flow::new(r);
    labels.map(|l| f.next(p, l)).collect()
}

/// Chips set along a rect one after another, onto a new row when the next would pass its end.
struct Flow {
    r: Rect,
    x: f32,
    y: f32,
}

impl Flow {
    fn new(r: Rect) -> Self {
        Self { r, x: r.x + 8.0, y: r.y + 4.0 }
    }

    fn next(&mut self, p: &Painter, label: &str) -> Rect {
        let w = (p.text_width(LABEL, label) + 20.0).max(TOUCH);
        if self.x + w > self.r.x + self.r.w - 8.0 && self.x > self.r.x + 8.0 {
            (self.x, self.y) = (self.r.x + 8.0, self.y + TOUCH + 4.0);
        }
        let b = Rect::new(self.x, self.y, w, TOUCH);
        self.x += w + 6.0;
        b
    }
}

/// `n` written into `line`, for a number painted each frame without a fresh String.
fn number(line: &mut String, n: usize) -> &str {
    line.clear();
    let _ = write!(line, "{n}");
    line
}

/// A row of tools (see [`Create::tool_row`]), a hairline between one group and the next; where the last ended, and
/// the height taken.
fn tool_row(bars: &mut Bars, p: &mut Painter, s: &mut State, r: Rect, items: &[(&str, bool, Cr)]) -> (f32, f32) {
    let look = |on: bool| if on { Look::On(SUGAR) } else { Look::Quiet };
    let face = |label, t| (mark_of(t).map(|m| m.0), label);
    if let Some(st) = bars.strip.take() {
        let mut x = st.x;
        for (k, &(label, on, t)) in items.iter().enumerate() {
            let w = kit::tool_width(p, mark_of(t).map(|m| m.0), label, true);
            if x + w > st.x + st.w {
                for &(l, on, t) in &items[k..] {
                    let from = bars.spilt.len();
                    bars.spilt.push_str(l);
                    bars.spill.push((from..bars.spilt.len(), on, t));
                }
                break;
            }
            kit::tool(p, s, Rect::new(x, st.y, w, TOUCH), face(label, t), look(on), Target::Create(t));
            x += w + 2.0;
        }
        return (x, 0.0);
    }
    let left = r.x + kit::S2;
    let wide =
        |p: &Painter, label, mark: Option<(Icon, _)>| kit::tool_width(p, mark.map(|m| m.0), label, false).max(TOUCH);
    // Where only the air inside the buttons keeps them from one line, those with some to spare give a little up.
    let spare = |w: f32| w >= TOUCH + kit::S2;
    let (mut all, mut gives, mut last) = (0.0, 0.0, None);
    for &(label, _, t) in items {
        let mark = mark_of(t);
        let of = mark.map_or(last, |m| Some(m.1));
        let w = wide(p, label, mark);
        all += w + 2.0 + if last.is_some() && of != last { kit::S3 } else { 0.0 };
        gives += if spare(w) { 1.0 } else { 0.0 };
        last = of;
    }
    let over = all - 2.0 - (r.w - 2.0 * kit::S2);
    let less = if over > 0.0 && over <= gives * kit::S2 { over / gives } else { 0.0 };
    let (mut x, mut y, mut group) = (left, r.y, None);
    for &(label, on, t) in items {
        let mark = mark_of(t);
        let w = wide(p, label, mark);
        let w = if spare(w) { w - less } else { w };
        let of = mark.map_or(group, |m| Some(m.1));
        let apart = if group.is_some() && of != group { kit::S3 } else { 0.0 };
        if x + apart + w > r.x + r.w - kit::S2 + 0.5 && x > left {
            (x, y) = (left, y + TOUCH);
        } else if apart > 0.0 {
            p.rect(x + kit::S1, y + 16.0, 1.0, 16.0, 0.0, kit::LINE);
            x += apart;
        }
        group = of;
        kit::tool(p, s, Rect::new(x, y + 6.0, w, 36.0), face(label, t), look(on), Target::Create(t));
        x += w + 2.0;
    }
    (x, y + TOUCH - r.y)
}

/// A button by itself, lit when on, with the mark it is known by; returns where it ends.
fn chip(p: &mut Painter, s: &mut State, r: Rect, label: &str, on: bool, t: Cr) -> f32 {
    let look = if on { Look::On(SUGAR) } else { Look::Plain };
    // An arrow written as a sign is drawn as one.
    let sign = match label {
        "<" => Some(Icon::Left),
        ">" => Some(Icon::Right),
        "-" => Some(Icon::Minus),
        "+" => Some(Icon::Plus),
        _ => None,
    };
    match sign {
        Some(mark) => kit::icon_button(p, s, r, mark, look, Target::Create(t)),
        None => kit::tool(p, s, r, (mark_of(t).map(|m| m.0), label), look, Target::Create(t)),
    }
    r.x + r.w
}

pub fn draw(p: &mut Painter, s: &mut State, r: Rect) {
    let mut c = std::mem::take(&mut s.create);
    c.refresh(s);
    c.paint(p, s, r);
    s.create = c;
}

impl State {
    fn with_create<R>(&mut self, f: impl FnOnce(&mut Create, &mut State) -> R) -> R {
        let mut c = std::mem::take(&mut self.create);
        let r = f(&mut c, self);
        self.create = c;
        r
    }

    pub(crate) fn create_press(&mut self, t: Cr, at: (f32, f32)) {
        self.create.tap = at;
        if !self.create.windows_covered() {
            self.create.work_at(at);
        }
        self.create.fine_drag = self.wheel_mods.shift;
        self.create.roll.mouse = !self.fingered;
        // A second finger on the song zooms and moves it with the first, which then edits nothing.
        if let [a, b] = self.fingers_on(|t| matches!(t, Target::Create(c) if pans(c)))[..]
            && pans(t)
            && (self.create.editing() || matches!(t, Cr::Pads(_)))
        {
            if matches!(t, Cr::Pads(_)) {
                return self.create.pads_pinch(a, b);
            }
            self.create.ed_pinch(a, b);
            return;
        }
        if let [a, b] = self.fingers_on(|t| matches!(t, Target::Create(c) if pans(c)))[..]
            && pans(t)
            && matches!(self.create.section, SONG | PIANO)
        {
            self.create.pinch_starts();
            self.create.pinch(a, b);
            return;
        }
        self.with_create(|c, s| c.press(s, t));
    }

    pub(crate) fn create_drag(&mut self, t: Cr, x: f32, y: f32) {
        if self.create.shell.told {
            return;
        }
        if let [a, b] = self.fingers_on(|t| matches!(t, Target::Create(c) if pans(c)))[..]
            && pans(t)
        {
            if matches!(t, Cr::Pads(_)) {
                return self.create.pads_pinch(a, b);
            }
            if self.create.editing() {
                return self.create.ed_pinch(a, b);
            }
            if self.create.pinch(a, b) {
                return;
            }
        }
        if let Cr::Item(i) = t
            && self.with_create(|c, s| c.lift(s, i, (x, y)))
        {
            return;
        }
        self.create.roll.mods = self.wheel_mods;
        self.create.drag(t, x, y);
    }

    /// Create is not on the screen: no key it held for a touch sounds on.
    pub(crate) fn create_quiet(&mut self) {
        if self.create.roll.sounding() {
            self.create.roll_silence();
        }
        self.create.pads_quiet();
    }

    /// Whether holding `t`, or a right click on it, does something of its own.
    pub(crate) fn create_holds(t: Cr) -> bool {
        use playlist::Sg;
        let song = matches!(t, Cr::Lane | Cr::Ruler | Cr::Song(Sg::Header(_) | Sg::Light(_) | Sg::Turn(_)));
        let roll = matches!(t, Cr::Roll(pianoroll::Pr::Grid | pianoroll::Pr::Lane));
        let mix = matches!(t, Cr::Mix(m) if Create::mix_holds(m));
        song || roll
            || mix
            || Create::transport_holds(t)
            || matches!(t, Cr::Mute(_) | Cr::Turn(_) | Cr::Fader(_))
            || Create::rack_holds(t)
    }

    /// `t` held at `at`, or right clicked: the finger lifting then does nothing more.
    pub(crate) fn create_hold(&mut self, t: Cr, at: (f32, f32)) {
        if self.create.shell.told {
            return;
        }
        self.with_create(|c, s| match t {
            t if c.gone(t) => {}
            Cr::Turn(id) => {
                c.grab = None;
                c.knob_menu(s, t, id);
            }
            Cr::Fader(i) => {
                c.grab = None;
                c.knob_menu(s, t, ParamId::new(i as u16, Slot::Strip, STRIP_GAIN));
            }
            _ if Create::transport_holds(t) => {
                c.grab = None;
                c.transport_hold(s, t);
            }
            Cr::Lane | Cr::Ruler | Cr::Song(_) => {
                c.grab = None;
                c.song_hold(s, t, at);
            }
            Cr::Roll(t) => {
                c.roll.mods = s.wheel_mods;
                if s.right_clicked() { c.roll_click(t, at) } else { c.roll_held() }
            }
            Cr::Mix(m) => c.mix_hold(s, m, at),
            Cr::Mute(i) => {
                c.grab = None;
                c.edit();
                c.project.channels[i].solo ^= true;
            }
            _ => {
                c.grab = None;
                c.rack_hold(s, t);
            }
        });
    }

    /// The middle button pressed on the piano roll's notes: they move with it until it is let go.
    pub(crate) fn create_pan(&mut self, x: f32, y: f32) {
        if self.over(x, y) == Some(Target::Create(Cr::Roll(pianoroll::Pr::Grid))) {
            self.create.roll_pan((x, y));
        }
    }

    /// The mouse moves with its right or middle button held: true while that sweeps or moves notes.
    pub(crate) fn create_side_move(&mut self, x: f32, y: f32) -> bool {
        // Off the window it has no place.
        let on = self.create.roll.side && self.view == View::Create && self.create.section == PIANO;
        if !on {
            // The notes left the screen under it: it is not to go on once they are back.
            self.create.roll_side_up();
        } else if x.is_finite() && y.is_finite() {
            self.create.roll_side((x, y));
        }
        on
    }

    /// The right or middle button is let go of.
    pub(crate) fn create_side_up(&mut self) {
        self.create.roll_side_up();
    }

    /// A trackpad's pinch over the song zooms it about the pointer.
    pub(crate) fn create_pinch(&mut self, x: f32, y: f32, by: f32) -> bool {
        if self.view == View::Create && self.create.ed_zoom(x, y, 1.0 + by) {
            return true;
        }
        if self.view == View::Create && self.create.section == PIANO && self.create.bars.areas[1].hit(x, y) {
            self.create.roll_zoom((x, y), (1.0 + by).max(0.01));
            return true;
        }
        let over = self.view == View::Create && self.create.section == SONG && self.create.bars.areas[2].hit(x, y);
        if over {
            self.create.zoom_at(x, (1.0 + by).max(0.01));
        }
        over
    }

    pub(crate) fn create_release(&mut self, t: Cr, at: (f32, f32)) -> bool {
        self.let_go = Some(Box::new((Target::Create(t), crate::clock::now())));
        if self.create.shell.told {
            return true;
        }
        self.with_create(|c, s| c.release(s, t, at))
    }

    /// Whether something in Create eases: a section sliding in, a panel opening or shutting, a button let go.
    /// Each such frame moves it, so it wants every refresh the screen has.
    pub(crate) fn create_moving(&self) -> bool {
        let busy = |at: Option<std::time::Instant>, d| at.is_some_and(|t| crate::clock::elapsed(t) < d);
        let c = &self.create;
        c.list.pan.moving()
            || busy(c.bars.swap.map(|s| s.1), kit::SLIDE)
            || busy(c.bars.more_at, kit::OPEN)
            || busy(c.bars.files_at, kit::OPEN)
            || (c.section == PIANO && c.roll.gliding())
            || busy(self.let_go.as_ref().map(|g| g.1), kit::PRESS)
    }

    pub(crate) fn create_wheel(&mut self, x: f32, y: f32, dy: f32) -> bool {
        if self.view != View::Create {
            return false;
        }
        let m = self.wheel_mods;
        if self.create.keys_wheel(dy) || self.create.windows_covered() {
            return true;
        }
        self.create.work_at((x, y));
        // Over a knob the wheel turns it, finer with Shift; over a fader only with Ctrl, as there it scrolls.
        let over = match self.over(x, y) {
            Some(Target::Create(t)) => Some(t),
            _ => None,
        };
        match over {
            Some(Cr::Turn(id)) => {
                self.create.pick_turn(id);
                self.create.turn_wheel(id, dy, m.shift);
                self.create.pick_turned(id);
            }
            Some(Cr::Transport(transport::Tp::Bpm)) => self.create.tempo_wheel(dy, m.shift),
            Some(Cr::Fader(i)) if m.ctrl => {
                self.create.turn_wheel(ParamId::new(i as u16, Slot::Strip, STRIP_GAIN), dy, m.shift);
            }
            Some(Cr::Fx(fxui::Fx::Node(b))) => self.create.node_wheel(b, dy),
            Some(_) if self.create.fx_listing() => self.create.fx_wheel(dy),
            _ => return self.create.song_wheel((x, y), dy, m) || self.create.wheel(x, y, dy, m),
        }
        true
    }

    /// A double tap on a knob or fader of Create puts it back where it starts.
    pub(crate) fn create_reset(&mut self, t: Cr) {
        match t {
            Cr::Turn(id) => {
                self.create.turn_back(id);
                self.create.pick_back(id);
            }
            Cr::Fader(i) => self.create.turn_back(ParamId::new(i as u16, Slot::Strip, STRIP_GAIN)),
            _ => {}
        }
    }

    /// Whether what is typed goes to the browser's search.
    pub(crate) fn create_typing(&self) -> bool {
        self.view == View::Create && (self.create.finding || self.create.keys.finding || self.create.naming.is_some())
    }

    /// A key let go: the note it held in Create ends.
    pub(crate) fn create_key_up(&mut self, key: Key) {
        if let Key::Char(c) = key
            && self.view == View::Create
        {
            self.create.roll_key_up(c);
        }
    }

    /// The keys of Create: Space plays, Ctrl+Z undoes, Ctrl+S saves; the piano roll has its own.
    pub(crate) fn create_key(&mut self, key: Key, m: Mods) -> bool {
        self.view == View::Create
            && self.with_create(|c, s| {
                let now = |c: &Create| (c.history.depth(), c.project.clips.len());
                let was = now(c);
                let done = c.key(s, key, m);
                // What the mouse holds of the song may be gone or elsewhere: it lets go.
                if c.list.hold.is_some() && now(c) != was {
                    (c.list.hold, c.touch.lane_edit) = (None, false);
                }
                if done {
                    c.rack_let_go();
                    s.fingers_spent(|t| {
                        matches!(
                            t,
                            Target::Create(Cr::Channel(_) | Cr::Mute(_) | Cr::Route(_) | Cr::Step(..) | Cr::Rack(_))
                        )
                    });
                }
                done
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The browser's sound `name` made a channel, shown as it opens.
    pub(super) fn add_sound(s: &mut State, name: &str) {
        let sound = sounds().iter().find(|x| x.0 == name).unwrap_or_else(|| panic!("{name} is offered")).1.clone();
        s.create.new_channel(name, rack_drop::Browsed::Sound(sound));
        s.create.section = SOUND;
    }

    thread_local! {
        /// The size the screen was last painted at, for a tap to open MORE and paint it again.
        pub(super) static SIZE: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((0.0, 0.0)) };
    }

    pub(super) fn paint_at(s: &mut State, w: f32, h: f32) -> Painter {
        SIZE.set((w, h));
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        p.begin(2.6);
        super::super::paint(&mut p, s, w, h);
        p
    }

    /// A tap on `t`; on a phone, through MORE when it waits there.
    pub(super) fn tap(s: &mut State, t: Cr) {
        if s.rect_of(Target::Create(t)).is_none() && s.rect_of(Target::Create(Cr::More)).is_some() {
            tap(s, Cr::More);
            let (w, h) = SIZE.get();
            paint_at(s, w, h);
        }
        let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} is on the screen"));
        let at = (r.x + r.w * 0.5, r.y + r.h * 0.5);
        s.create_press(t, at);
        s.create_release(t, at);
    }

    #[test]
    fn the_transport_buttons_never_cover_each_other() {
        for (w, h) in [(915.0, 412.0), (800.0, 360.0), (412.0, 915.0), (1920.0, 1080.0)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            paint_at(&mut s, w, h);
            let bar = s.rect_of(Target::Create(Cr::Play)).expect("the transport is drawn");
            let row: Vec<Rect> = s
                .hits
                .iter()
                .filter(|h| matches!(h.target, Target::Create(_)) && (h.rect.y - bar.y).abs() < 1.0)
                .map(|h| h.rect)
                .collect();
            for (i, a) in row.iter().enumerate() {
                for b in &row[i + 1..] {
                    let apart = a.x + a.w <= b.x + 0.5 || b.x + b.w <= a.x + 0.5;
                    assert!(apart, "at {w}: {a:?} covers {b:?}");
                }
            }
            for t in [Cr::Record, Cr::Learn, Cr::Export] {
                tap(&mut s, t);
                let r = s.rect_of(Target::Create(t)).unwrap_or_else(|| panic!("{t:?} at {w}"));
                assert!(r.w >= TOUCH && r.x + r.w <= w + 0.5, "{t:?} at {w}: {r:?}");
            }
        }
    }

    /// A button or two too many for a line does not cost the notes a second one.
    #[test]
    fn a_tool_row_a_little_too_wide_closes_up() {
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        p.begin(1.0);
        let mut s = State::new(None, |_| None, None, 48_000);
        let items = [("Undo", false, Cr::Undo), ("Redo", false, Cr::Redo), ("Save", false, Cr::Save)];
        let mut bars = Bars::default();
        let mut row = |w: f32| tool_row(&mut bars, &mut p, &mut s, Rect::new(0.0, 0.0, w, 400.0), &items);
        let (end, _) = row(900.0);
        assert_eq!(row(end + kit::S2 - 14.0).1, TOUCH, "14 too few: one line");
        assert_eq!(row(end + kit::S2 - 60.0).1, 2.0 * TOUCH, "60 too few: two");
    }

    /// What Create says for a moment stands under its bars, clear of the buttons at its foot.
    #[test]
    fn a_passing_message_stands_under_the_bars() {
        for (w, h) in [(915.0, 412.0), (412.0, 915.0), (1920.0, 1080.0)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            paint_at(&mut s, w, h);
            let bar = s.rect_of(Target::Create(Cr::Play)).expect("the transport is drawn");
            let top = s.create.notice_room(200.0).y;
            assert!(top >= bar.y + bar.h && top < h * 0.35, "at {w}: {top} under {bar:?}");
        }
        // A page without tools leaves the bar of a phone lying down empty beside the sections.
        let mut s = State::new(None, |_| None, None, 48_000);
        (s.view, s.create.section) = (View::Create, BROWSE);
        paint_at(&mut s, 915.0, 412.0);
        let room = s.create.notice_room(200.0);
        assert!(s.create.notice_room(900.0).y > room.y, "one too long for it goes under the bars");
        let taken = |hit: &crate::state::Hit| {
            let (x, y, b) = (room.x + room.w * 0.5, room.y + 18.0, hit.rect);
            matches!(hit.target, Target::Create(_)) && x > b.x && x < b.x + b.w && y > b.y && y < b.y + b.h
        };
        assert!(!s.hits.iter().any(taken), "nothing to press under {room:?}");
    }

    /// On a phone every view's controls are a finger wide; strips dragged along may be lower.
    #[test]
    fn what_a_finger_presses_on_a_phone_is_big_enough() {
        for t in 0..4 {
            for n in RACK..=BROWSE {
                let mut s = State::new(None, |_| None, None, 48_000);
                (s.view, s.fingered) = (View::Create, true);
                s.create.project = crate::create::template(t);
                s.create.section = n;
                paint_at(&mut s, 890.0, 411.0);
                paint_at(&mut s, 890.0, 411.0);
                for h in &s.hits {
                    let Target::Create(c) = h.target else { continue };
                    let long =
                        matches!(c, Cr::Ruler | Cr::TempoLane | Cr::Roll(pianoroll::Pr::Ruler | pianoroll::Pr::Seam));
                    let least = if long { 20.0 } else { 34.0 };
                    assert!(h.rect.w.min(h.rect.h) >= least, "view {n}, template {t}: {c:?} {:?}", h.rect);
                }
            }
        }
    }

    /// A phone held upright keeps a row for tools on the pages that draw some, and gives it to the others.
    #[test]
    fn a_page_without_tools_has_no_empty_row_for_them() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.project = crate::create::template(3);
        for (section, insert, files) in [
            (RACK, None, false),
            (PIANO, None, false),
            (SONG, None, false),
            (MIXER, None, false),
            (MIXER, Some((0, 0)), false),
            (SOUND, None, false),
            (BROWSE, None, false),
            (RACK, None, true),
        ] {
            (s.create.section, s.create.insert, s.create.files) = (section, insert, files);
            paint_at(&mut s, 412.0, 915.0);
            let drawn = s.create.bars.strip.is_none();
            assert_eq!(s.create.has_tools(), drawn, "section {section}, effect {insert:?}, files {files}");
        }
    }

    /// A phone's bars, the transport, the sections and the open section's tools, take a fifth of its height
    /// at most, and a section switched to slides in over frames, not at once.
    #[test]
    fn a_phone_keeps_its_bars_to_a_fifth_and_eases_between_sections() {
        for (w, h) in [(890.0, 411.0), (412.0, 915.0)] {
            for n in [RACK, PIANO, SONG] {
                let mut s = State::new(None, |_| None, None, 48_000);
                s.view = View::Create;
                s.create.section = n;
                paint_at(&mut s, w, h);
                let from = s.rect_of(Target::Create(Cr::Play)).expect("the bar is drawn").y - kit::S1;
                // The song's ruler is its timeline, not a bar over it.
                let at = if n == SONG { s.create.ruler } else { s.create.bars.areas[usize::from(n)] };
                let top = at.y - from;
                assert!(top <= (h - from) * 0.2, "{w}x{h} section {n}: the bars take {top} of {}", h - from);
            }
        }
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Section(SONG));
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.create_moving(), "the song slides in, paced at every refresh");
        for _ in 0..30 {
            paint_at(&mut s, 890.0, 411.0);
        }
        assert!(!s.create_moving(), "it settles");
    }

    #[test]
    fn every_section_is_drawn_on_a_landscape_phone_and_desktop() {
        for (w, h) in [(890.0, 411.0), (1600.0, 1000.0)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            for n in 0..SECTIONS.len() as u8 {
                if n == BROWSE && w >= WIDE {
                    continue;
                }
                paint_at(&mut s, w, h);
                tap(&mut s, Cr::Section(n));
                paint_at(&mut s, w, h);
                assert_eq!(s.create.section, n, "{w}: section {n} opens");
                let small = s
                    .hits
                    .iter()
                    .filter(|h| matches!(h.target, Target::Create(Cr::Play | Cr::Section(_) | Cr::Undo)))
                    .find(|h| h.rect.w < 40.0 || h.rect.h < 36.0 || h.rect.x + h.rect.w > w + 0.5);
                assert!(small.is_none(), "{w}: big enough to touch and on the screen: {small:?}");
            }
        }
    }

    #[test]
    fn steps_toggle_and_undo_brings_them_back() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, 1200.0, 800.0);
        assert_eq!(s.create.project.patterns[0].steps[0][1], 0);
        tap(&mut s, Cr::Step(0, 1));
        assert_eq!(s.create.project.patterns[0].steps[0][1], 100, "a tap puts a step on");
        paint_at(&mut s, 1200.0, 800.0);
        tap(&mut s, Cr::Step(0, 1));
        assert_eq!(s.create.project.patterns[0].steps[0][1], 0, "and a tap again takes it off");
        s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(s.create.project.patterns[0].steps[0][1], 100, "undo puts it back");
    }

    #[test]
    fn a_name_touched_is_typed_over_and_kept_by_enter_or_a_touch_elsewhere() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = MIXER;
        let none = Mods::default();
        s.create.mix_press(&mut State::new(None, |_| None, None, 48_000), mixer::Mx::Tab(2));
        s.create.desk.strip = 1;
        paint_at(&mut s, 1200.0, 1000.0);
        tap(&mut s, Cr::Rename(Named::Strip(1)));
        assert!(s.typing(), "keys go to the name");
        for c in "Kit".chars() {
            s.key(Key::Char(c), none);
        }
        s.key(Key::Enter, none);
        assert_eq!(s.create.project.strips[1].name, "Kit", "the old name was chosen whole, so typing replaced it");
        tap(&mut s, Cr::Rename(Named::Strip(1)));
        s.key(Key::Char('s'), none);
        s.key(Key::Escape, none);
        assert_eq!((s.typing(), s.create.project.strips[1].name.as_str()), (false, "Kit"));
        s.create.desk.strip = 2;
        paint_at(&mut s, 1200.0, 1000.0);
        tap(&mut s, Cr::Rename(Named::Strip(2)));
        s.key(Key::Char('B'), none);
        paint_at(&mut s, 1200.0, 1000.0);
        tap(&mut s, Cr::StripMute(1));
        assert_eq!(s.create.project.strips[2].name, "B", "a touch elsewhere takes it");
        assert!(s.create.project.strips[1].mute);
    }

    #[test]
    fn the_fills_work_from_their_buttons() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::Rack(rack::Rk::Sheet(rack::Page::Steps)));
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::Fill(1));
        let ch = s.create.channel;
        let on = s.create.project.patterns[0].steps[ch].iter().filter(|&&v| v > 0).count();
        assert_eq!(on, 4, "Fill 4 lights every fourth step");
    }

    #[test]
    fn the_beat_button_puts_the_next_styles_beat_in() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        let at = |s: &mut State, t: Cr| {
            paint_at(s, 915.0, 412.0);
            tap(s, t);
        };
        at(&mut s, Cr::Rack(rack::Rk::Sheet(rack::Page::Steps)));
        at(&mut s, Cr::Beat);
        assert_eq!(s.create.project.patterns[0].steps[0][0], 110, "the house kick on the one");
        at(&mut s, Cr::Undo);
        assert_eq!(s.create.project.patterns[0].steps[0][0], 100, "and undo takes it out");
    }

    #[test]
    fn solo_click_and_count_in_work_from_their_buttons() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::Rack(rack::Rk::Sheet(rack::Page::Steps)));
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::Solo);
        assert!(s.create.project.channels[s.create.channel].solo);
        tap(&mut s, Cr::Click);
        tap(&mut s, Cr::CountIn);
        assert!(s.create.click && s.create.count_in);
        s.create.recording = true;
        let plan = s.create.plan(true);
        assert_eq!((plan.click, plan.lead), (true, 16), "a bar counted in while recording");
        s.create.recording = false;
    }

    #[test]
    fn the_browser_search_keeps_matching_sounds_and_picks_them_by_their_place() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.section = BROWSE;
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::Find);
        assert!(s.typing());
        s.type_text("808");
        s.key(Key::Enter, Mods::default());
        assert!(!s.create.finding && s.create.find == "808");
        paint_at(&mut s, 915.0, 412.0);
        let shown: Vec<_> = s.hits.iter().filter(|h| matches!(h.target, Target::Create(Cr::Item(_)))).collect();
        assert!(shown.len() >= 2, "the 808 and its presets");
        let named = |i: usize| s.create.browsed(&s, i).unwrap();
        assert_eq!(named(0), ("808".into(), rack_drop::Browsed::Sound(Sound::Bass808)));
        assert_eq!(named(1).0, "808 long");
    }

    #[test]
    fn the_file_panel_starts_from_templates() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::Files);
        paint_at(&mut s, 915.0, 412.0);
        tap(&mut s, Cr::File(files::Fl::Row(files::List::New, 2)));
        assert_eq!(s.create.project.bpm, 140.0);
        assert!(!s.create.files);
        s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(s.create.project.bpm, 124.0, "a template undoes");
    }
    #[test]
    fn an_empty_project_invites_a_beat_in_one_tap() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.project = crate::create::template(0);
        for (w, h) in [(890.0, 411.0), (1600.0, 1000.0)] {
            paint_at(&mut s, w, h);
            let r = s.rect_of(Target::Create(Cr::Starter)).expect("the invite is shown");
            assert!(r.w >= TOUCH && r.h >= TOUCH && r.x + r.w <= w + 0.5, "{w}: {r:?}");
        }
        tap(&mut s, Cr::Starter);
        assert!(s.create.project.patterns[0].steps[0].iter().any(|&v| v > 0), "the beat is in");
        paint_at(&mut s, 890.0, 411.0);
        assert!(s.rect_of(Target::Create(Cr::Starter)).is_none(), "and the invite goes");
        s.create_key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
        assert!(s.create.project.patterns[0].steps.iter().flatten().all(|&v| v == 0), "it undoes");
    }

    /// From nothing to a file: a beat, a melody over it, a strip turned down, and the song written out.
    #[test]
    fn a_beat_then_a_melody_then_a_mix_exports_headless() {
        let (w, h) = (890.0, 411.0);
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        s.create.project = crate::create::template(0);
        paint_at(&mut s, w, h);
        tap(&mut s, Cr::Starter);
        paint_at(&mut s, w, h);
        tap(&mut s, Cr::Section(PIANO));
        paint_at(&mut s, w, h);
        let (g, grid) = (s.create.roll.grid, Cr::Roll(pianoroll::Pr::Grid));
        for k in 0..4 {
            let at = (g.r.x + g.px * (k as f32 * 4.0 + 0.5), g.r.y + g.row * (k as f32 + 1.5));
            s.create_press(grid, at);
            s.create_release(grid, at);
            paint_at(&mut s, w, h);
        }
        let ch = s.create.channel;
        assert!(s.create.project.patterns[0].notes[ch].len() >= 4, "the melody is drawn");
        tap(&mut s, Cr::Section(MIXER));
        paint_at(&mut s, w, h);
        let out = s.hits.iter().find(|t| matches!(t.target, Target::Create(_)) && t.rect.y + t.rect.h > h + 0.5);
        assert!(out.is_none(), "the mixer fits the phone: {out:?}");
        let r = s.rect_of(Target::Create(Cr::Fader(1))).expect("the drums' fader");
        assert!(r.w >= TOUCH && r.h >= TOUCH, "a fader big enough to hold: {r:?}");
        let before = s.create.project.strips[1].volume;
        s.create_press(Cr::Fader(1), (r.x + r.w * 0.5, r.y + r.h * 0.5));
        s.create_drag(Cr::Fader(1), r.x + r.w * 0.5, r.y + r.h * 0.5 + 40.0);
        s.create_release(Cr::Fader(1), (r.x + r.w * 0.5, r.y + r.h * 0.5 + 40.0));
        assert!(s.create.project.strips[1].volume < before, "the drums come down");
        let dir = std::env::temp_dir().join(format!("create-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (o, job) = (crate::create::export::Options::default(), crate::create::export::Job::default());
        let out = crate::create::export::export(&s.create.project, &o, 0, &dir, &job).unwrap();
        assert!(std::fs::metadata(&out[0]).unwrap().len() > 10_000, "a second or more of sound");
        let pcm = render::render(&s.create.project, What::Song, 48_000);
        assert!(pcm.iter().any(|v| v.abs() > 0.01) && pcm.iter().all(|v| v.is_finite()), "heard, never broken");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A busy project painted while scrolled: each frame of each view must stay well inside a frame's time.
    #[test]
    fn scrolling_the_playlist_piano_and_mixer_stays_fast() {
        // A speed budget: llvm-cov's counters (it sets LLVM_PROFILE_FILE) slow every line, so there it says nothing.
        if std::env::var_os("LLVM_PROFILE_FILE").is_some() {
            return;
        }
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        for _ in 0..12 {
            s.create.project.add_channel("Lead", Sound::Synth { wave: 0, attack: 4, release: 80, glide: 0 });
        }
        for c in 0..s.create.project.channels.len() {
            let notes = (0..64).map(|i| Note::new(i * STEP, STEP, 40 + (i % 36) as u8, 100)).collect();
            s.create.project.patterns[0].notes[c] = notes;
        }
        s.create.project.clips =
            (0..400u32).map(|i| Clip::new((i % 8) as usize, (i / 8) * 16, 16, Kind::Pattern(0))).collect();
        let budget = if cfg!(debug_assertions) { 16.0 } else { 4.0 };
        // This thread's own CPU time, not the wall clock: other tests and other builds on the machine take cores
        // and preempt this one, which says nothing of what a frame costs. The best of a few rounds drops the
        // rounds whose caches another process emptied; the work each round does is the same.
        let wall = std::time::Instant::now();
        let cpu_ms =
            || djsugar_engine::thread_cpu_ns().map_or_else(|| wall.elapsed().as_secs_f64() * 1e3, |n| n as f64 / 1e6);
        // Windows counts a thread's time in 15.6 ms ticks: twenty frames of some 4 ms read up to 0.8 ms a frame off,
        // so there a round paints enough frames to take tens of ticks.
        let frames = if cfg!(windows) { 120 } else { 20 };
        // One painter for every frame, as the app keeps one: a new one per frame would lay out and rasterize every
        // letter again into an empty glyph atlas, work no frame on screen does.
        let mut p = paint_at(&mut s, 890.0, 411.0);
        let mut paint = |s: &mut State, w: f32, h: f32| {
            SIZE.set((w, h));
            p.begin(2.6);
            super::super::paint(&mut p, s, w, h);
        };
        for (w, h) in [(890.0, 411.0), (1920.0, 1080.0)] {
            for n in [PIANO, SONG, MIXER, RACK] {
                s.create.section = n;
                paint(&mut s, w, h);
                let ms = (0..5)
                    .map(|_| {
                        let t = cpu_ms();
                        for f in 0..frames {
                            s.create_wheel(w * 0.5, h * 0.6, if f % 2 == 0 { -40.0 } else { 20.0 });
                            paint(&mut s, w, h);
                        }
                        (cpu_ms() - t) / f64::from(frames)
                    })
                    .fold(f64::INFINITY, f64::min);
                eprintln!("create paint: section {n} at {w}: {ms:.2} ms a frame");
                assert!(ms < budget, "section {n} at {w}: {ms:.1} ms a frame");
            }
        }
    }

    /// The rack and piano roll as pictures at phone landscape and desktop sizes, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn rack_shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (tag, w, h, scale) in [("phone", 2316u32, 1080u32, 2.6f32), ("desktop", 1920, 1080, 1.0)] {
            use rack::Page;
            for (name, section, sheet) in [
                ("rack", RACK, None),
                ("rack-graph", RACK, None),
                ("rack-tracker", RACK, None),
                ("rack-pattern", RACK, Some(Page::Pattern)),
                ("rack-steps", RACK, Some(Page::Steps)),
                ("rack-play", RACK, Some(Page::Play)),
                ("rack-arp", RACK, Some(Page::Arp)),
                ("rack-arp-steps", RACK, Some(Page::Arp)),
                ("rack-shape", RACK, Some(Page::Shape)),
                ("rack-filter", RACK, Some(Page::Shape)),
                ("rack-channel", RACK, Some(Page::Channel)),
                ("rack-many", RACK, Some(Page::Channel)),
                ("rack-show", RACK, Some(Page::Show)),
                ("rack-card", RACK, None),
                ("piano", PIANO, None),
            ] {
                let mut s = State::new(None, |_| None, None, 48_000);
                s.view = View::Create;
                let c = &mut s.create;
                c.section = section;
                c.channel = 4;
                let pat = &mut c.project.patterns[0];
                for (k, (at, len, pitch)) in
                    [(0, 3, 36), (4, 2, 43), (6, 2, 41), (8, 4, 39), (12, 2, 36), (14, 2, 34)].into_iter().enumerate()
                {
                    pat.notes[4].push(Note::new(at * STEP, len * STEP, pitch, 70 + k as u8 * 9));
                    pat.notes[3].push(Note::new(at * STEP, STEP, pitch + 12, 90));
                }
                c.roll.sel = vec![1, 2, 3];
                c.roll.lane_size = 0.2;
                if section == RACK {
                    pat_for_shots(c, name, sheet);
                }
                let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
                p.begin(scale);
                super::super::paint(&mut p, &mut s, w as f32 / scale, h as f32 / scale);
                let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
                gpu.render(&mut p, 0);
                gpu.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for c in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[c[2], c[1], c[0]]);
                        }
                    }
                    std::fs::write(format!("{dir}/{name}_{tag}.ppm"), out).unwrap();
                });
            }
        }
    }

    /// The SOUND page's presets narrowed by tags, as pictures where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn preset_shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (tag, w, h, scale) in [("phone", 2316u32, 1080u32, 2.6f32), ("desktop", 1920, 1080, 1.0)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            (s.create.section, s.create.channel) = (SOUND, 4);
            s.create.project.channels[4].sound = Sound::Preset(17);
            for (name, t) in [
                ("", sound::Sp::Family(11)),
                ("-tags", sound::Sp::Tags),
                ("-tagged", sound::Sp::Tag(0)),
                ("-narrowed", sound::Sp::Tags),
            ] {
                s.create_press(Cr::Sound(t), (0.0, 0.0));
                shot(&mut s, (w, h, scale), &format!("{dir}/presets{name}_{tag}.ppm"));
            }
        }
    }

    /// The rack's shots: a pattern with loops, hits, groups and colours in it, and the part `name` names open.
    fn pat_for_shots(c: &mut Create, name: &str, sheet: Option<rack::Page>) {
        let n = c.project.add_channel("Rim", Sound::Drum(2));
        let pat = &mut c.project.patterns[0];
        (0..16).for_each(|k| pat.steps[n][k] = if k % 3 == 0 { 60 + 4 * k as u8 } else { 0 });
        pat.loops[n] = 5;
        for (k, pan) in [(2, -40), (6, 20), (10, 63)] {
            pat.hit_mut(2, k).pan = pan;
        }
        c.project.clone_pattern(0);
        c.project.patterns[1].colour = 6;
        c.project.channels[2].group = "Tops".into();
        c.project.channels[n].colour = 5;
        c.channel = if name == "rack-tracker" || sheet == Some(rack::Page::Arp) { 4 } else { 2 };
        if sheet == Some(rack::Page::Shape) {
            c.channel = 4;
            c.rack_press_for_shots(name);
        }
        if name == "rack-play" {
            c.channel = 4;
            let play = &mut c.project.channels[4].play;
            (play.octaves, play.run.gate) = (2, 60);
            (play.echoes, play.root, play.keys) = (3, 48, (36, 84));
            c.project.channels[4].layers = vec![1];
        }
        c.rack.for_shots(name, sheet);
        if sheet == Some(rack::Page::Arp) {
            let play = &mut c.project.channels[4].play;
            crate::create::figures::STAMPS[1].put(play);
            crate::create::figures::ARPS[7].put(play);
            play.run.steps[3].does = djsugar_studio::figure::Does::Tie;
            play.run.steps[8] = djsugar_studio::figure::Step { hits: 3, level: 70, ..play.run.steps[8] };
            c.rack.show_from(if name == "rack-arp" { 0.0 } else { 520.0 });
        }
        match name {
            "rack-card" => c.card_open(2, 6),
            "rack-many" => {
                c.rack.picks.many = true;
                for k in [0, 1] {
                    c.pick_tap(k);
                }
            }
            _ => {}
        }
    }

    /// The screen of `w` by `h` pixels at `scale` as a picture at `path`.
    pub(super) fn shot(s: &mut State, (w, h, scale): (u32, u32, f32), path: &str) {
        let mut p = Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../../res/fonts/Inter.ttf")));
        p.begin(scale);
        super::super::paint(&mut p, s, w as f32 / scale, h as f32 / scale);
        let mut gpu = sugar_ui::Renderer::offscreen(w, h).expect("a software GPU");
        gpu.render(&mut p, 0);
        gpu.read(|px| {
            let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
            for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                for c in row[..px.width as usize * 4].chunks(4) {
                    out.extend_from_slice(&[c[2], c[1], c[0]]);
                }
            }
            std::fs::write(path, out).unwrap();
        });
    }

    /// Every section as pictures at the phone's landscape size and a desktop's, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (tag, w, h, scale) in [("phone", 2316u32, 1080u32, 2.6f32), ("desktop", 1920, 1080, 1.0)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            s.create.project = crate::create::template(3);
            let pr = &mut s.create.project;
            for (i, k) in [0u32, 3, 4, 7, 8, 11, 12, 14].into_iter().enumerate() {
                pr.patterns[0].notes[4].push(Note::new(k * STEP, STEP * 2, [48, 51, 55, 53][i % 4], 70 + 6 * i as u8));
            }
            for t in 0..4usize {
                for b in 0..6u32 {
                    if (t as u32 + b) % 3 != 2 {
                        pr.clips.push(Clip::new(t, b * 16, 16, Kind::Pattern(0)));
                    }
                }
            }
            // One past the sections is the phone's MORE panel open over the song.
            for n in 0..=SECTIONS.len() as u8 {
                let lw = w as f32 / scale;
                if n >= BROWSE && lw >= WIDE {
                    continue;
                }
                let more = usize::from(n) == SECTIONS.len();
                (s.create.section, s.create.bars.more, s.create.bars.was) = (if more { SONG } else { n }, more, None);
                s.create.channel = 4;
                s.create.roll.centre = true;
                let name = SECTIONS.get(usize::from(n)).map_or("more".into(), |l| l.to_lowercase());
                shot(&mut s, (w, h, scale), &format!("{dir}/{tag}-{name}.ppm"));
            }
        }
    }
}
