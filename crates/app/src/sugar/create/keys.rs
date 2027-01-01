//! Everything Create does from the keyboard, in one list: found by name, done from there, and put on other keys.

use std::sync::LazyLock;
use std::time::Instant;

use sugar_layout::Rect;
use sugar_ui::{Painter, Style};

use super::kit::{self, CAPTION, Icon, LABEL, Look, R1, S1, S2, S3, S4, SMALL, SUGAR, TEXT, TOUCH};
use super::*;
use crate::chord::Chord;
use crate::create::look;

/// Where a command works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum At {
    All,
    Rack,
    Piano,
    Song,
    Mixer,
    Wave,
}

const PLACES: [(At, &str); 6] = [
    (At::All, "Everywhere"),
    (At::Rack, "Rack"),
    (At::Piano, "Piano"),
    (At::Song, "Song"),
    (At::Mixer, "Mixer"),
    (At::Wave, "Sound editor"),
];

/// How a command is done.
#[derive(Clone, Copy)]
enum Act {
    /// By the view itself, given the key the command ships with.
    Key,
    /// As its button is pressed.
    Press(Cr),
    Do(fn(&mut Create, &mut State)),
}

struct Command {
    at: At,
    name: &'static str,
    /// The keys it ships with, as [`Chord::parse`] reads them; none when empty.
    keys: &'static str,
    act: Act,
}

/// What a press in the list touched; commands by their place in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kk {
    /// The list opened or shut, its search, and the place it is kept to (0 for all).
    Shut,
    Find,
    Place(u8),
    /// A command done; its keys asked for, put back as they were, or taken away.
    Run(u16),
    Ask(u16),
    Back(u16),
    Clear(u16),
    /// Every command on the keys it came with.
    Reset,
}

/// The list's own state, one field of [`Create`].
#[derive(Debug, Default)]
pub struct Keys {
    pub(super) open: bool,
    since: Option<Instant>,
    find: String,
    pub(super) finding: bool,
    place: u8,
    scroll: f32,
    room: f32,
    /// The command whose new keys are waited for, and what came of the last.
    asking: Option<u16>,
    /// A command is done for what it is called: its keys mean only that, whatever takes keys at the moment.
    pub(super) by_name: bool,
    told: String,
}

const fn key(at: At, name: &'static str, keys: &'static str) -> Command {
    Command { at, name, keys, act: Act::Key }
}

const fn press(at: At, name: &'static str, keys: &'static str, t: Cr) -> Command {
    Command { at, name, keys, act: Act::Press(t) }
}

const fn act(at: At, name: &'static str, keys: &'static str, f: fn(&mut Create, &mut State)) -> Command {
    Command { at, name, keys, act: Act::Do(f) }
}

static COMMANDS: LazyLock<Vec<Command>> = LazyLock::new(|| {
    use At::{All, Mixer, Piano, Rack, Song, Wave};
    vec![
        key(All, "Play or stop", "space"),
        act(All, "Play from the start", "shift+space", |c, s| {
            if c.live.as_ref().is_some_and(crate::create::live::Live::playing) {
                c.press(s, Cr::Play);
            }
            c.cursor = 0;
            c.press(s, Cr::Play);
        }),
        press(All, "Record", "r", Cr::Record),
        press(All, "Metronome", "ctrl+m", Cr::Click),
        press(All, "Count in", "ctrl+p", Cr::CountIn),
        key(All, "Pattern or song", "l"),
        key(All, "Tap the tempo", "ctrl+shift+t"),
        press(All, "Letters play the channel", "ctrl+shift+p", Cr::Shell(shell::Sh::Letters)),
        act(All, "Letters an octave down", "ctrl+shift+pagedown", |c, s| c.letters_octave(s, -1)),
        act(All, "Letters an octave up", "ctrl+shift+pageup", |c, s| c.letters_octave(s, 1)),
        press(All, "Learn a control", "ctrl+shift+k", Cr::Learn),
        key(All, "Undo", "ctrl+z"),
        key(All, "Redo", "ctrl+y"),
        press(All, "Every change so far", "ctrl+alt+z", Cr::Win(windows::Wn::Show(windows::CHANGES))),
        key(All, "Save", "ctrl+s"),
        key(All, "Save a version", "ctrl+shift+s"),
        press(All, "Files", "ctrl+o", Cr::Files),
        act(All, "New song", "ctrl+n", |c, s| c.new_song(s)),
        press(All, "Export", "ctrl+r", Cr::Export),
        press(All, "Song to a MIDI file", "ctrl+shift+m", Cr::Sheet(browser_files::Sh::MidiSong)),
        key(All, "Song", "f5"),
        key(All, "Rack", "f6"),
        key(All, "Piano", "f7"),
        key(All, "Sound", "f8"),
        key(All, "Mixer", "f9"),
        act(All, "Browser", "alt+f8", Create::browser_to),
        act(All, "One view, or more", "f10", |c, _| c.one_or_more()),
        act(All, "This view alone, for now", "f12", |c, _| c.fill_this()),
        press(All, "Windows", "shift+f10", Cr::Win(windows::Wn::Menu)),
        key(All, "Next view", "tab"),
        key(All, "View before", "shift+tab"),
        key(All, "Shut this view", "ctrl+w"),
        press(All, "Next pattern", "ctrl+pagedown", Cr::Pattern(1)),
        press(All, "Pattern before", "ctrl+pageup", Cr::Pattern(-1)),
        press(All, "New pattern", "ctrl+shift+n", Cr::NewPattern),
        press(All, "Clone the pattern", "ctrl+shift+d", Cr::ClonePattern),
        press(All, "Find a sound", "ctrl+f", Cr::Find),
        press(All, "Add the picked sound as a channel", "", Cr::AddChannel),
        press(All, "Add the picked sound to the song", "", Cr::AddClip),
        press(All, "Arrange a whole song", "", Cr::AutoArrange),
        press(All, "Add the next section", "", Cr::NextSection),
        press(All, "What is this", "shift+f1", Cr::Shell(shell::Sh::Ask)),
        press(All, "Shortcuts", "f1", Cr::Key(Kk::Shut)),
        act(All, "Find a command", "ctrl+k", |c, s| c.find_command(s)),
        key(Rack, "Channel above", "up"),
        key(Rack, "Channel below", "down"),
        key(Rack, "Move the channel up", "alt+up"),
        key(Rack, "Move the channel down", "alt+down"),
        key(Rack, "Steps up a semitone", "shift+up"),
        key(Rack, "Steps down a semitone", "shift+down"),
        key(Rack, "Steps up an octave", "ctrl+up"),
        key(Rack, "Steps down an octave", "ctrl+down"),
        key(Rack, "Steps round to the left", "shift+left"),
        key(Rack, "Steps round to the right", "shift+right"),
        key(Rack, "Pattern before", "pageup"),
        key(Rack, "Next pattern", "pagedown"),
        key(Rack, "First empty pattern", "f4"),
        key(Rack, "Copy the steps", "ctrl+c"),
        key(Rack, "Cut the steps", "ctrl+x"),
        key(Rack, "Paste steps", "ctrl+v"),
        key(Rack, "Invert the steps", "ctrl+i"),
        key(Rack, "Clone the channel", "ctrl+d"),
        key(Rack, "Rename the channel", "f2"),
        key(Rack, "Mute", "m"),
        key(Rack, "Solo", "s"),
        key(Rack, "Choose all shown", "ctrl+a"),
        key(Rack, "Name a group for the chosen", "alt+g"),
        key(Rack, "A strip for each", "ctrl+l"),
        key(Rack, "Strips in a row", "ctrl+shift+l"),
        key(Rack, "Remove the chosen channels", "ctrl+delete"),
        key(Rack, "Graph", "g"),
        key(Rack, "Tracker", "t"),
        key(Rack, "The channel's tools", "enter"),
        press(Rack, "Remove the channel", "", Cr::RemoveChannel),
        press(Rack, "A drum beat in the next style", "", Cr::Beat),
        key(Piano, "Draw", "p"),
        key(Piano, "Paint", "b"),
        key(Piano, "Erase", "d"),
        key(Piano, "Mute", "t"),
        key(Piano, "Slice", "c"),
        key(Piano, "Select", "e"),
        key(Piano, "Zoom", "z"),
        key(Piano, "Hear", "y"),
        key(Piano, "Fit the notes in view", "f"),
        key(Piano, "Drum hits", "n"),
        key(Piano, "Play from the marker", "shift+space"),
        key(Piano, "Zoom back", "shift+z"),
        key(Piano, "Zoom to the chosen notes", "shift+f"),
        key(Piano, "Slide notes", "s"),
        key(Piano, "Glide notes", "shift+s"),
        key(Piano, "Step input", "shift+t"),
        key(Piano, "Lock", "k"),
        key(Piano, "Other channels' notes", "g"),
        key(Piano, "Up a semitone", "shift+up"),
        key(Piano, "Down a semitone", "shift+down"),
        key(Piano, "Up an octave", "ctrl+up"),
        key(Piano, "Down an octave", "ctrl+down"),
        key(Piano, "Up along the key", "alt+up"),
        key(Piano, "Down along the key", "alt+down"),
        key(Piano, "Notes earlier", "shift+left"),
        key(Piano, "Notes later", "shift+right"),
        key(Piano, "Notes round to the left", "ctrl+shift+left"),
        key(Piano, "Notes round to the right", "ctrl+shift+right"),
        key(Piano, "Marker back", "left"),
        key(Piano, "Marker on", "right"),
        key(Piano, "To the start", "home"),
        key(Piano, "Zoom in", "pageup"),
        key(Piano, "Zoom out", "pagedown"),
        key(Piano, "Lane before", "["),
        key(Piano, "Next lane", "]"),
        key(Piano, "All notes", "ctrl+a"),
        key(Piano, "Choose the others", "ctrl+i"),
        key(Piano, "Copy", "ctrl+c"),
        key(Piano, "Cut", "ctrl+x"),
        key(Piano, "Paste", "ctrl+v"),
        key(Piano, "Double", "ctrl+d"),
        key(Piano, "Delete", "delete"),
        key(Piano, "Quantize", "ctrl+shift+q"),
        key(Piano, "Quantize the starts", "shift+q"),
        key(Piano, "Shorten", "shift+d"),
        key(Piano, "Legato", "ctrl+l"),
        key(Piano, "Chop", "ctrl+u"),
        key(Piano, "Glue", "ctrl+g"),
        key(Piano, "Type notes on the letters", "ctrl+t"),
        key(Piano, "Mute the notes", "alt+m"),
        key(Piano, "Quantize tool", "alt+q"),
        key(Piano, "Chop tool", "alt+u"),
        key(Piano, "Strum tool", "alt+s"),
        key(Piano, "Arpeggio tool", "alt+a"),
        key(Piano, "Flam tool", "alt+f"),
        key(Piano, "Claw tool", "alt+w"),
        key(Piano, "Joins tool", "alt+l"),
        key(Piano, "Limit tool", "alt+k"),
        key(Piano, "Flip tool", "alt+y"),
        key(Piano, "Random tool", "alt+r"),
        key(Piano, "Levels tool", "alt+x"),
        key(Piano, "LFO tool", "alt+o"),
        key(Piano, "Riff tool", "alt+e"),
        key(Piano, "Note properties", "alt+p"),
        key(Piano, "Echo tool", "alt+d"),
        key(Piano, "Euclid tool", "alt+h"),
        key(Piano, "Stretch tool", "alt+t"),
        key(Piano, "Harmony tool", "alt+n"),
        key(Piano, "Groove tool", "alt+g"),
        key(Piano, "Chords that fit", "alt+c"),
        key(Piano, "A melody that fits", "alt+i"),
        key(Piano, "A bass line that fits", "alt+b"),
        key(Piano, "Voices for the tune", "alt+v"),
        key(Piano, "Loop the chosen notes", "shift+l"),
        key(Piano, "Name this place", "m"),
        key(Piano, "To the next named place", "ctrl+right"),
        key(Piano, "To the named place before", "ctrl+left"),
        key(Piano, "Take the chosen notes' time out", "ctrl+delete"),
        key(Song, "Find what the song can do", "alt+k"),
        key(Song, "Draw", "p"),
        key(Song, "Paint", "b"),
        key(Song, "Select", "e"),
        key(Song, "Slice", "c"),
        key(Song, "Slip", "s"),
        key(Song, "Mute", "t"),
        key(Song, "Erase", "d"),
        key(Song, "Next snap", "q"),
        key(Song, "Snap before", "shift+q"),
        key(Song, "Fit the song, or what is chosen", "z"),
        key(Song, "Back a bar", "left"),
        key(Song, "On a bar", "right"),
        key(Song, "To the start", "home"),
        key(Song, "To the end", "end"),
        key(Song, "Zoom in", "pageup"),
        key(Song, "Zoom out", "pagedown"),
        key(Song, "Clips earlier", "shift+left"),
        key(Song, "Clips later", "shift+right"),
        key(Song, "Clips up a track", "shift+up"),
        key(Song, "Clips down a track", "shift+down"),
        key(Song, "All clips", "ctrl+a"),
        key(Song, "Choose all alike", "shift+c"),
        key(Song, "Choose the others", "shift+i"),
        key(Song, "Copy", "ctrl+c"),
        key(Song, "Cut", "ctrl+x"),
        key(Song, "Paste", "ctrl+v"),
        key(Song, "Double", "ctrl+d"),
        key(Song, "Group", "ctrl+g"),
        key(Song, "Merge", "ctrl+shift+g"),
        key(Song, "Make unique", "ctrl+u"),
        key(Song, "Split at the cursor", "ctrl+e"),
        key(Song, "Bounce to audio", "ctrl+j"),
        key(Song, "Mute the clips", "shift+m"),
        key(Song, "Delete", "delete"),
        key(Song, "Delete and close the gap", "shift+delete"),
        press(Song, "Loop the chosen clips", "alt+l", Cr::Loop),
        press(Song, "Name this place", "alt+t", Cr::Mark),
        press(Song, "Launch clips by hand", "alt+p", Cr::Launch),
        press(Song, "Another arrangement", "", Cr::NewArrangement),
        key(Mixer, "Strip before", "left"),
        key(Mixer, "Next strip", "right"),
        key(Mixer, "Up 1 dB", "up"),
        key(Mixer, "Down 1 dB", "down"),
        key(Mixer, "Move the strip left", "alt+left"),
        key(Mixer, "Move the strip right", "alt+right"),
        key(Mixer, "The master", "home"),
        key(Mixer, "The last strip", "end"),
        key(Mixer, "Eight strips back", "pageup"),
        key(Mixer, "Eight strips along", "pagedown"),
        key(Mixer, "Mute", "m"),
        key(Mixer, "Solo", "s"),
        key(Mixer, "Routing", "r"),
        key(Mixer, "Add an effect", "enter"),
        key(Mixer, "Copy the effects", "ctrl+c"),
        key(Mixer, "Paste effects", "ctrl+v"),
        key(Mixer, "Clone the strip", "ctrl+d"),
        key(Mixer, "Remove the strip", "delete"),
        key(Wave, "Play", "space"),
        key(Wave, "Record", "r"),
        key(Wave, "Loop", "l"),
        key(Wave, "Add a marker", "m"),
        key(Wave, "Zoom", "z"),
        key(Wave, "Spectrum", "s"),
        key(Wave, "All of it", "ctrl+a"),
        key(Wave, "Cut", "ctrl+x"),
        key(Wave, "Copy", "ctrl+c"),
        key(Wave, "Paste", "ctrl+v"),
        key(Wave, "Paste mixed in", "ctrl+shift+v"),
        key(Wave, "Keep only this part", "ctrl+t"),
        key(Wave, "Silence", "shift+delete"),
        key(Wave, "Delete", "delete"),
        key(Wave, "The last change again", "ctrl+g"),
        key(Wave, "Keep the sound", "ctrl+s"),
        key(Wave, "Paste over", "ctrl+b"),
        key(Wave, "Repeat", "ctrl+d"),
        key(Wave, "Half as much picked", "["),
        key(Wave, "Twice as much picked", "]"),
        key(Wave, "Pick as much before", ","),
        key(Wave, "Pick as much after", "."),
        key(Wave, "Part before", "shift+tab"),
        key(Wave, "Next part", "tab"),
        key(Wave, "Marker before", "ctrl+left"),
        key(Wave, "Next marker", "ctrl+right"),
        key(Wave, "Pull the end earlier", "shift+left"),
        key(Wave, "Pull the end later", "shift+right"),
        key(Wave, "Pull the end far earlier", "ctrl+shift+left"),
        key(Wave, "Pull the end far later", "ctrl+shift+right"),
        key(Wave, "Name a part", "n"),
        key(Wave, "Markers and parts", "f"),
        key(Wave, "Brush", "b"),
        key(Wave, "Hear first", "h"),
        key(Wave, "Taller wave", "up"),
        key(Wave, "Lower wave", "down"),
    ]
});

impl Command {
    fn shipped(&self) -> Option<Chord> {
        Chord::parse(self.keys)
    }

    /// The name its keys are kept under.
    fn id(&self) -> String {
        format!("{}/{}", PLACES[self.at as usize].1, self.name)
    }
}

impl Create {
    /// The keys command `n` is on now.
    fn chord_of(&self, n: usize) -> Option<Chord> {
        let c = &COMMANDS[n];
        if self.shelf.choices.keys.is_empty() {
            return c.shipped();
        }
        let id = c.id();
        match self.shelf.choices.keys.iter().find(|k| k.0 == id) {
            Some((_, own)) => Chord::parse(own),
            None => c.shipped(),
        }
    }

    /// The keys that do what `shipped` did when it was written down, for the hint bar.
    pub(super) fn keys_now(&self, shipped: &str) -> String {
        let plain = |c: Chord| c.chips().join(" ");
        let n = COMMANDS.iter().position(|c| c.shipped().is_some_and(|c| plain(c) == shipped));
        match n {
            Some(n) if !self.shelf.choices.keys.is_empty() => self.chord_of(n).map(plain).unwrap_or_default(),
            _ => shipped.to_owned(),
        }
    }

    /// Where the keys go now, before they mean what they do everywhere.
    pub(super) fn place(&self) -> At {
        match self.section {
            _ if self.files => At::All,
            _ if self.editing() => At::Wave,
            RACK => At::Rack,
            PIANO => At::Piano,
            SONG => At::Song,
            MIXER => At::Mixer,
            _ => At::All,
        }
    }

    /// Whether letters are notes now, not commands.
    fn plays_letters(&self) -> bool {
        match self.place() {
            At::Rack => self.rack.tracker.on,
            At::Piano => self.roll.typing || self.roll.steps.on,
            _ => false,
        }
    }

    pub(super) fn key(&mut self, s: &mut State, key: Key, m: Mods) -> bool {
        if !self.keys.open {
            self.keys.asking = None;
        }
        if let Some(n) = self.keys.asking {
            self.put_on_keys(usize::from(n), key, m);
            return true;
        }
        if key == Key::Escape && self.keys.open {
            self.keys.open = false;
            return true;
        }
        let chord = Chord::of(key, m);
        let letter = matches!(key, Key::Char(_)) && !m.ctrl && !m.alt && !m.meta;
        if letter && self.plays_letters() && self.shell_key(s, key, m) {
            return true;
        }
        if letter && self.letters_down(s, key, m) {
            return true;
        }
        let here = self.place();
        let on = |at: At| (0..COMMANDS.len()).find(|&n| COMMANDS[n].at == at && self.chord_of(n) == Some(chord));
        if let Some(n) = on(here).or_else(|| on(At::All)) {
            // Its own keys go through as they came: a view may read more into them.
            if matches!(COMMANDS[n].act, Act::Key) && COMMANDS[n].shipped() == Some(chord) {
                // The view's own command was taken off these keys, so the view is not to read them.
                let off = |c: &Command| c.at == here && c.shipped() == Some(chord);
                self.keys.by_name = COMMANDS[n].at != here && COMMANDS.iter().any(off);
                let done = self.shell_key(s, key, m);
                self.keys.by_name = false;
                return done;
            }
            return self.run(s, n);
        }
        // Keys a command was taken off do nothing now.
        let left = |c: &Command| (c.at == here || c.at == At::All) && c.shipped() == Some(chord);
        COMMANDS.iter().any(left) || self.shell_key(s, key, m)
    }

    fn run(&mut self, s: &mut State, n: usize) -> bool {
        let c = &COMMANDS[n];
        if c.at == At::Wave && !self.editing() {
            say(s, "Open a sound in the editor first".into());
            return true;
        }
        // One of a view's is done in it, wherever the list was opened.
        let at = match c.at {
            At::Rack => Some(RACK),
            At::Piano => Some(PIANO),
            At::Song => Some(SONG),
            At::Mixer => Some(MIXER),
            At::All | At::Wave => None,
        };
        if let Some(n) = at {
            (self.section, self.files) = (n, false);
        }
        match c.act {
            Act::Press(t) => {
                self.press(s, t);
                self.grab = None;
            }
            Act::Do(f) => f(self, s),
            Act::Key => {
                let Some(d) = c.shipped() else { return false };
                self.keys.by_name = c.at != At::Wave;
                let done = self.shell_key(s, d.key, Mods { shift: d.shift, ctrl: d.ctrl, alt: d.alt, meta: d.meta });
                self.keys.by_name = false;
                return done;
            }
        }
        self.clamp();
        true
    }

    /// The keys pressed for command `n`: Escape leaves them, what had them in the same place has none now.
    fn put_on_keys(&mut self, n: usize, key: Key, m: Mods) {
        self.keys.asking = None;
        self.keys.told.clear();
        if key == Key::Escape {
            return;
        }
        let chord = Chord::of(key, m);
        if chord.reserved(false) {
            self.keys.told = format!("{} is the system's own", chord.shown());
            return;
        }
        let at = COMMANDS[n].at;
        let meets = |o: At| o == at || o == At::All || at == At::All;
        let had = (0..COMMANDS.len()).find(|&o| o != n && meets(COMMANDS[o].at) && self.chord_of(o) == Some(chord));
        // A view's own keys may stand before those meant for everywhere; only one of a kind gives way.
        if let Some(o) = had.filter(|&o| COMMANDS[o].at == at) {
            self.set_keys(o, Some(None));
            self.keys.told = format!("{} has no keys now", COMMANDS[o].name);
        } else if let Some(o) = had {
            let place = PLACES[if at == At::All { COMMANDS[o].at } else { at } as usize].1;
            self.keys.told = format!("In {place} they do {}", COMMANDS[if at == At::All { o } else { n }].name);
        }
        self.set_keys(n, Some(Some(chord)));
        self.shelf.choices.save();
    }

    /// Command `n` on `to`: other keys, none, or those it came with.
    fn set_keys(&mut self, n: usize, to: Option<Option<Chord>>) {
        let id = COMMANDS[n].id();
        let keys = &mut self.shelf.choices.keys;
        keys.retain(|k| k.0 != id);
        if let Some(to) = to.filter(|t| *t != COMMANDS[n].shipped()) {
            keys.push((id, to.map(Chord::save).unwrap_or_default()));
        }
    }

    /// Ctrl+K: the list with its search open.
    pub(super) fn find_command(&mut self, s: &mut State) {
        s.caret = crate::edit::Caret::end("");
        self.keys.find.clear();
        (self.keys.open, self.keys.finding, self.keys.place, self.keys.scroll) = (true, true, 0, 0.0);
        (self.keys.since, self.finding) = (Some(crate::clock::now()), false);
    }

    pub(super) fn find_keys(&mut self) -> &mut String {
        self.keys.scroll = 0.0;
        &mut self.keys.find
    }

    pub(super) fn found_keys(&self) -> &str {
        &self.keys.find
    }

    /// Enter in the search: the first command found is done, on the next frame, with the whole of the state there.
    pub(super) fn keys_found(&mut self, keep: bool) {
        self.keys.finding = false;
        if keep && let Some(&n) = self.keys_shown().first() {
            self.keys.open = false;
            self.keys_due = Some(n);
        }
    }

    pub(super) fn keys_tick(&mut self, s: &mut State) {
        if let Some(n) = self.keys_due.take() {
            self.run(s, n);
        }
    }

    /// The browser: opened beside the views when it is away, and its search typed in.
    fn browser_to(&mut self, s: &mut State) {
        if self.has_column() {
            self.press(s, Cr::Find);
        } else {
            self.section = BROWSE;
        }
    }

    pub(super) fn keys_press(&mut self, s: &mut State, t: Kk) {
        if !matches!(t, Kk::Find) {
            self.keys.finding = false;
        }
        match t {
            Kk::Shut => {
                self.keys.open ^= true;
                (self.keys.asking, self.keys.since) = (None, Some(crate::clock::now()));
                self.keys.find.clear();
                self.keys.told.clear();
            }
            Kk::Find => {
                (self.keys.finding, self.finding) = (true, false);
                s.caret = crate::edit::Caret::end(&self.keys.find);
            }
            Kk::Place(n) => (self.keys.place, self.keys.scroll) = (n, 0.0),
            // Done when the finger lifts, so the list can be dragged by its rows.
            Kk::Run(_) => self.grab = Some(Grab::Level(self.keys.scroll)),
            Kk::Ask(n) => {
                self.keys.asking = if self.keys.asking == Some(n) { None } else { Some(n) };
                self.keys.told.clear();
            }
            Kk::Back(n) | Kk::Clear(n) => {
                self.set_keys(usize::from(n), matches!(t, Kk::Clear(_)).then_some(None));
                self.keys.asking = None;
                self.shelf.choices.save();
            }
            Kk::Reset => {
                self.shelf.choices.keys.clear();
                self.shelf.choices.save();
                self.keys.told = "Every command is on its own keys again".into();
            }
        }
    }

    pub(super) fn keys_drag(&mut self, from: f32, dy: f32) {
        self.keys.scroll = (from - dy).clamp(0.0, self.keys.room);
    }

    pub(super) fn keys_tap(&mut self, s: &mut State, t: Kk) {
        if let Kk::Run(n) = t {
            self.keys.open = false;
            self.run(s, usize::from(n));
        }
    }

    /// A wheel anywhere while the list is open scrolls it.
    pub(super) fn keys_wheel(&mut self, dy: f32) -> bool {
        if self.keys.open {
            self.keys.scroll = (self.keys.scroll - dy).clamp(0.0, self.keys.room);
        }
        self.keys.open
    }

    pub(super) fn keys_move(&self) -> bool {
        self.keys_due.is_some() || self.keys.since.is_some_and(|t| crate::clock::elapsed(t) < kit::OPEN)
    }

    /// The commands the search and the place leave, those whose name starts with what is typed first.
    fn keys_shown(&self) -> Vec<usize> {
        let find = self.keys.find.trim().to_lowercase();
        let words: Vec<&str> = find.split_whitespace().collect();
        let mut out: Vec<(bool, usize)> = Vec::new();
        for (n, c) in COMMANDS.iter().enumerate() {
            let place = PLACES[c.at as usize].1;
            if self.keys.place > 0 && self.keys.place != c.at as u8 + 1 {
                continue;
            }
            let all = format!("{} {} {}", c.name, place, self.chord_of(n).map(Chord::shown).unwrap_or_default());
            let all = all.to_lowercase();
            if words.iter().all(|w| all.contains(w)) {
                out.push((!find.is_empty() && !all.starts_with(&find), n));
            }
        }
        out.sort_by_key(|o| o.0);
        out.into_iter().map(|o| o.1).collect()
    }

    /// The list in a sheet over `r`.
    pub(super) fn keys_sheet(&mut self, p: &mut Painter, s: &mut State, r: Rect) {
        if !self.keys.open {
            return;
        }
        let t = |k: Kk| Target::Create(Cr::Key(k));
        hit(s, r, t(Kk::Shut));
        p.layer();
        let mark = p.mark();
        let (w, h) = ((r.w - S4).min(1080.0), (r.h - S4).min(760.0));
        let at = Rect::new(r.x + (r.w - w) * 0.5, r.y + (r.h - h) * 0.5, w, h);
        kit::sheet(p, at);
        hit(s, at, Target::Create(Cr::Shield));
        let step = if s.fingered { TOUCH } else { 34.0 };
        let close = Rect::new(at.x + w - S1 - TOUCH, at.y + S1, TOUCH, TOUCH);
        kit::icon_button(p, s, close, Icon::Close, Look::Quiet, t(Kk::Shut));
        let title = if w > 700.0 { 110.0 } else { 0.0 };
        if title > 0.0 {
            p.text(at.x + S4, at.y + 33.0, kit::TITLE, "Shortcuts");
        }
        let find = Rect::new(at.x + S4 + title, at.y + S2, (w - title - S4 - TOUCH - S2).min(420.0), 40.0);
        let words = (self.keys.find.as_str(), "Find a command");
        kit::field(p, s, find, Icon::Search, words, self.keys.finding, t(Kk::Find));
        let x = find.x + find.w + S3;
        let room = close.x - x;
        if !self.shelf.choices.keys.is_empty() && room > 130.0 {
            let b = Rect::new(x, find.y, 130.0, 40.0);
            kit::small_tool(p, s, b, (Some(Icon::Undo), "Put all back"), Look::Quiet, t(Kk::Reset));
        }
        let told = Rect::new(x + 138.0, find.y, room - 146.0, 40.0);
        if told.w > 100.0 {
            p.text_in(told.x, told.y + 24.0, told.w, SMALL, &self.keys.told);
        }
        // The places, as many as there is room for a side.
        let tab = ((w - 2.0 * S4) / (PLACES.len() + 1) as f32).min(120.0);
        for n in 0..=PLACES.len() {
            let name = if n == 0 { "All" } else { PLACES[n - 1].1 };
            let look = if usize::from(self.keys.place) == n { Look::On(SUGAR) } else { Look::Quiet };
            let b = Rect::new(at.x + S4 + n as f32 * tab, at.y + 56.0, tab - S1, 36.0);
            kit::small(p, s, b, name, look, t(Kk::Place(n as u8)));
        }
        let list = Rect::new(at.x + S3, at.y + 100.0, w - 2.0 * S3, h - 100.0 - S2);
        p.rect(at.x + 1.0, list.y - 1.0, w - 2.0, 1.0, 0.0, kit::LINE_SOFT);
        let shown = self.keys_shown();
        if shown.is_empty() {
            return kit::empty(p, list, Icon::Search, "Nothing found", "Try fewer letters, or All");
        }
        let columns = ((list.w / 330.0) as usize).clamp(1, 3);
        let col = list.w / columns as f32;
        // Places follow one another under their names, unless what is found comes best first.
        let headed = self.keys.find.trim().is_empty() && self.keys.place == 0;
        let (mut y, mut k, mut last) = (list.y + S1 - self.keys.scroll, 0usize, None);
        for &n in &shown {
            let place = COMMANDS[n].at;
            if headed && last != Some(place) {
                if k > 0 {
                    y += step;
                }
                (k, last) = (0, Some(place));
                if kit::within(list, Rect::new(list.x, y, list.w, 30.0)) {
                    p.text(list.x + S2, y + 20.0, Style { colour: SUGAR, ..LABEL }, PLACES[place as usize].1);
                }
                y += 30.0;
            } else if k == columns {
                (k, y) = (0, y + step);
            }
            let row = Rect::new(list.x + k as f32 * col, y, col - S1, step);
            k += 1;
            if kit::within(list, row) {
                self.key_row(p, s, row, n, headed || self.keys.place > 0);
            }
        }
        self.keys.room = (y + step + self.keys.scroll - list.y - list.h + S2).max(0.0);
        self.keys.scroll = self.keys.scroll.min(self.keys.room);
        let k = self.keys.since.map_or(1.0, |t| kit::ease(t, kit::OPEN));
        p.fade_since(mark, (0.0, (1.0 - k) * -S4), k);
    }

    /// Command `n` in row `r`: its name, done by a tap, and its keys, tapped to put it on others.
    fn key_row(&self, p: &mut Painter, s: &mut State, r: Rect, n: usize, placed: bool) {
        let t = |k: Kk| Target::Create(Cr::Key(k));
        let c = &COMMANDS[n];
        let run = t(Kk::Run(n as u16));
        kit::row(p, s, Rect::new(r.x, r.y + 1.0, r.w, r.h - 2.0), false, run);
        hit(s, r, run);
        let mid = r.y + r.h * 0.5;
        let (chord, shipped) = (self.chord_of(n), c.shipped());
        let asked = self.keys.asking == Some(n as u16);
        let keys = match (asked, chord) {
            (true, _) => "Press the keys".to_owned(),
            (_, Some(c)) => c.shown(),
            _ => "Set".to_owned(),
        };
        let kw = (p.text_width(CAPTION, &keys) + S4).max(34.0);
        let mut x = r.x + r.w - S1 - kw;
        let b = Rect::new(x, mid - 11.0, kw, 22.0);
        let ask = t(Kk::Ask(n as u16));
        let edge = look::mix(kit::LINE, SUGAR, if asked { 1.0 } else { kit::lift(s, ask) });
        if asked || chord.is_some() || s.lit(run) || s.lit(ask) {
            p.outlined(b.x, b.y, b.w, b.h, R1, kit::INK3, 1.0, edge);
        }
        let ink = match (asked || chord != shipped, chord) {
            (true, _) => SUGAR,
            (_, Some(_)) => TEXT,
            _ => kit::TEXT3,
        };
        kit::centred(p, b, Style { colour: ink, ..CAPTION }, &keys);
        hit(s, Rect::new(b.x - S1, r.y, b.w + S2, r.h), ask);
        if asked {
            let side = |x: f32| Rect::new(x, r.y, 34.0, r.h);
            if chord != shipped {
                x -= 38.0;
                kit::small_mark(p, s, side(x), Icon::Undo, Look::Quiet, t(Kk::Back(n as u16)));
            }
            if chord.is_some() {
                x -= 38.0;
                kit::small_mark(p, s, side(x), Icon::Delete, Look::Quiet, t(Kk::Clear(n as u16)));
            }
        }
        let end = p.text_in(r.x + S2, mid + 4.0, x - r.x - S4, kit::BODY, c.name) + r.x + S3;
        if !placed && end + 60.0 < x {
            p.text_in(end, mid + 4.0, x - end - S1, Style { colour: kit::TEXT3, ..SMALL }, PLACES[c.at as usize].1);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::tests::{paint_at, tap};
    use super::*;

    const DESK: (f32, f32) = (1920.0, 1080.0);

    fn desk() -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, DESK.0, DESK.1);
        s
    }

    /// Does the command called `name`, as its keys would.
    pub fn at_command(s: &mut State, name: &str) {
        let n = COMMANDS.iter().position(|c| c.name == name).unwrap_or_else(|| panic!("{name}"));
        s.with_create(|c, s| c.run(s, n));
    }

    fn at(name: &str) -> u16 {
        COMMANDS.iter().position(|c| c.id() == name).unwrap_or_else(|| panic!("{name}")) as u16
    }

    const NONE: Mods = Mods { shift: false, ctrl: false, alt: false, meta: false };
    const CTRL: Mods = Mods { ctrl: true, ..NONE };

    #[test]
    fn with_the_tracker_open_a_command_by_name_is_not_a_key_of_its() {
        let mut s = desk();
        (s.create.section, s.create.rack.tracker.on, s.create.channel) = (RACK, true, 1);
        let at = |s: &State| format!("{:?}", s.create.rack.tracker);
        let was = at(&s);
        at_command(&mut s, "Channel below");
        assert_eq!((s.create.channel, at(&s)), (2, was));
        at_command(&mut s, "Graph");
        assert!(s.create.rack.graph && !s.create.rack.tracker.on, "the graph is shown in its place");
    }

    #[test]
    fn a_command_done_from_the_list_does_that_and_nothing_else() {
        let (mut s, dir) = super::super::files::tests::state("commands");
        paint_at(&mut s, DESK.0, DESK.1);
        // Keys asked for, then another command tapped instead: the next key is no answer.
        s.with_create(|c, s| c.keys_press(s, Kk::Shut));
        let called = |name: &str| COMMANDS.iter().position(|c| c.name == name).unwrap() as u16;
        s.with_create(|c, s| c.keys_press(s, Kk::Ask(called("Undo"))));
        s.with_create(|c, s| c.keys_tap(s, Kk::Run(called("Rack"))));
        s.create_key(Key::Space, NONE);
        assert!(s.create.shelf.choices.keys.is_empty());
        // One for the sound editor with nothing open there leaves the song alone.
        s.create.section = SONG;
        let was = s.create.project.clone();
        s.create.list.sel = vec![0];
        for n in (0..COMMANDS.len()).filter(|&n| COMMANDS[n].at == At::Wave) {
            s.with_create(|c, s| c.run(s, n));
        }
        assert!(s.create.project == was && s.create.path.is_none());
        // Letters that are notes for now are still commands by name.
        (s.create.section, s.create.roll.typing) = (PIANO, true);
        for (n, c) in COMMANDS.iter().enumerate().filter(|(_, c)| c.at == At::Piano && c.keys.len() == 1) {
            s.with_create(|c, s| c.run(s, n));
            assert!(s.create.roll.typing, "{}", c.name);
        }
        let notes = |p: &crate::create::Project| p.patterns.iter().map(|q| q.notes.clone()).collect::<Vec<_>>();
        assert_eq!(notes(&s.create.project), notes(&was), "none was typed as a note");
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tab_in_the_tracker_goes_across_it() {
        let mut s = desk();
        (s.create.section, s.create.rack.tracker.on) = (RACK, true);
        let at = |s: &State| format!("{:?}", s.create.rack.tracker);
        let was = at(&s);
        assert!(s.create_key(Key::Tab, NONE));
        assert!(at(&s) != was && s.create.section == RACK);
    }

    #[test]
    fn every_command_has_its_own_name_and_keys_in_its_place() {
        for (n, c) in COMMANDS.iter().enumerate() {
            assert_eq!(c.shipped().is_none(), c.keys.is_empty(), "{} is on {:?}", c.name, c.keys);
            assert!(c.shipped().is_some() || !matches!(c.act, Act::Key), "{} can be done", c.name);
            assert!(c.shipped().is_none_or(|k| !k.reserved(false)), "{}", c.name);
            for o in &COMMANDS[n + 1..] {
                assert_ne!(c.id(), o.id());
                assert!(c.at != o.at || c.keys.is_empty() || c.keys != o.keys, "{} and {}", c.name, o.name);
            }
        }
    }

    /// Done by the rack and the roll once the work on them is merged with this.
    const AWAITED: [&str; 9] =
        ["ctrl+a", "alt+g", "ctrl+l", "ctrl+shift+l", "ctrl+delete", "n", "shift+space", "shift+z", "shift+f"];

    #[test]
    fn each_views_keys_are_all_taken_by_it() {
        for c in COMMANDS.iter().filter(|c| matches!(c.act, Act::Key)) {
            if AWAITED.contains(&c.keys) && matches!(c.at, At::Rack | At::Piano) {
                continue;
            }
            let mut s = desk();
            let section = match c.at {
                At::Wave => continue,
                At::Piano => PIANO,
                At::Song => SONG,
                At::Mixer => MIXER,
                At::All | At::Rack => RACK,
            };
            s.create.stand_for_test(2, section);
            // Something chosen, for the keys that need it.
            s.create.project.clips.push(Clip::new(0, 0, 16, Kind::Pattern(0)));
            s.create.choose(vec![0], Some(0));
            let k = c.shipped().unwrap();
            let m = Mods { shift: k.shift, ctrl: k.ctrl, alt: k.alt, meta: k.meta };
            assert!(s.with_create(|c, s| c.shell_key(s, k.key, m)), "{} on {}", c.id(), c.keys);
        }
    }

    #[test]
    fn a_command_is_found_by_its_name_and_done() {
        let mut s = desk();
        assert!(s.create_key(Key::Char('k'), CTRL));
        assert!(s.typing() && s.create.keys.open);
        s.type_text("next pat");
        paint_at(&mut s, DESK.0, DESK.1);
        let n = s.create.project.patterns.len();
        s.create.project.add_pattern();
        s.key(Key::Enter, NONE);
        paint_at(&mut s, DESK.0, DESK.1);
        assert!(!s.create.keys.open && !s.typing());
        assert_eq!((n, s.create.pattern), (1, 1));
        // From the list with a tap; one of another view's is done there.
        assert!(s.create_key(Key::F(1), NONE));
        paint_at(&mut s, DESK.0, DESK.1);
        tap(&mut s, Cr::Key(Kk::Place(4)));
        paint_at(&mut s, DESK.0, DESK.1);
        tap(&mut s, Cr::Key(Kk::Run(at("Song/Erase"))));
        assert_eq!((s.create.section, s.create.keys.open), (SONG, false));
    }

    #[test]
    fn a_command_moves_to_other_keys_and_back() {
        let (mut s, dir) = super::super::files::tests::state("keys");
        paint_at(&mut s, DESK.0, DESK.1);
        let ask = |s: &mut State, name: &str, key: Key, m: Mods| {
            if !s.create.keys.open {
                s.with_create(|c, s| c.keys_press(s, Kk::Shut));
            }
            s.with_create(|c, s| c.keys_press(s, Kk::Ask(at(name))));
            assert!(s.create_key(key, m));
        };
        ask(&mut s, "Everywhere/Undo", Key::Char('u'), CTRL);
        s.create.keys.open = false;
        let was = s.create.project.bpm;
        s.create.edit();
        s.create.project.bpm = 77.0;
        assert!(s.create_key(Key::Char('z'), CTRL), "its old keys are taken, for nothing");
        assert_eq!(s.create.project.bpm, 77.0);
        assert!(s.create_key(Key::Char('u'), CTRL));
        assert_eq!(s.create.project.bpm, was);
        // As the chips name them: Ctrl on most systems, Cmd on a Mac.
        let chips = |c: Chord| c.chips().join(" ");
        assert_eq!(
            s.create.keys_now(&chips(Chord::char('z').ctrl())),
            chips(Chord::char('u').ctrl()),
            "the hints say so"
        );
        // What had the keys has none; kept for next time; Escape changes nothing.
        ask(&mut s, "Everywhere/Redo", Key::Char('u'), CTRL);
        assert_eq!(s.create.chord_of(at("Everywhere/Undo").into()), None);
        ask(&mut s, "Everywhere/Save", Key::Escape, NONE);
        assert_eq!(s.create.keys_now("Ctrl S"), "Ctrl S");
        let kept = crate::create::keeper::Choices::load();
        assert_eq!(kept.keys, s.create.shelf.choices.keys);
        s.with_create(|c, s| c.keys_press(s, Kk::Back(at("Everywhere/Undo"))));
        assert_eq!(s.create.keys_now("Ctrl Z"), "Ctrl Z");
        s.with_create(|c, s| c.keys_press(s, Kk::Reset));
        assert!(s.create.shelf.choices.keys.is_empty());
        crate::store::keep_in(None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn letters_typed_as_notes_are_not_commands() {
        let mut s = desk();
        s.create.section = PIANO;
        s.create.roll.typing = true;
        paint_at(&mut s, DESK.0, DESK.1);
        let was = s.create.project.patterns[0].notes[4].len();
        s.create_key(Key::Char('r'), NONE);
        assert_eq!((s.create.project.patterns[0].notes[4].len(), s.create.recording), (was + 1, false));
        s.create.roll.typing = false;
        s.create_key(Key::Char('r'), NONE);
        assert!(s.create.recording);
    }

    #[test]
    fn the_list_scrolls_to_its_end_on_every_screen() {
        for (w, h) in [DESK, (890.0, 411.0), (412.0, 915.0)] {
            let mut s = desk();
            s.fingered = w < 1000.0;
            s.with_create(|c, s| c.keys_press(s, Kk::Shut));
            paint_at(&mut s, w, h);
            assert!(s.create.keys_wheel(-90_000.0));
            paint_at(&mut s, w, h);
            let last = Target::Create(Cr::Key(Kk::Run(COMMANDS.len() as u16 - 1)));
            let r = s.rect_of(last).expect("the last command shows");
            assert!(r.y + r.h <= h && r.x + r.w <= w);
        }
    }

    /// The list, a search in it and keys asked for, written where CREATE_SHOTS names.
    #[test]
    #[ignore = "writes pictures"]
    fn keys_shots() {
        let Ok(dir) = std::env::var("CREATE_SHOTS") else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (tag, size) in [("desk", (1920, 1080, 1.0)), ("phone", (2316, 1080, 2.6))] {
            for (name, find, ask) in [("all", "", None), ("find", "pattern", None), ("ask", "", Some(3))] {
                let mut s = desk();
                s.fingered = tag == "phone";
                s.with_create(|c, s| c.keys_press(s, Kk::Shut));
                s.create.keys.since = None;
                (s.create.keys.find, s.create.keys.asking) = (find.into(), ask);
                super::super::tests::shot(&mut s, size, &format!("{dir}/keys-{tag}-{name}.ppm"));
            }
            // The letters playing, the song with edits not kept.
            let mut s = desk();
            s.fingered = tag == "phone";
            (s.create.letters.on, s.create.dirty) = (true, true);
            super::super::tests::shot(&mut s, size, &format!("{dir}/keys-{tag}-letters.ppm"));
        }
    }
}
