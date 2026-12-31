//! What every control of Create does, in a line: for the hint bar at a desktop's foot, and on a phone for the control
//! touched while "What is this" is on. With each the key that does it too.

use super::audio_panel::Au;
use super::browser::Br;
use super::browser_files::{self, Sh as File};
use super::export::Ex;
use super::files::{Fl, List};
use super::files_kept::Do;
use super::fxui::{Dm, Fx};
use super::keys::Kk;
use super::midi_panel::Md;
use super::mixer::{self, Mx};
use super::pianoroll;
use super::playlist::{self, Ar, Ct, Lk, Mk, Sg, Tm, Tr};
use super::playlist_menu;
use super::playlist_more::{self, Mo};
use super::rack::{self, Rk};
use super::record::Rc;
use super::shell::Sh;
use super::sound::Sp;
use super::transport::{Sheet, Tp};
use super::wave::Wt;
use super::windows::Wn;
use super::*;
use crate::create::SONG_PITCH;

/// What a control does, and the key that does it too.
pub(super) type Hint = (&'static str, &'static str);

/// What the control `t` does, in a line.
pub(super) fn hint(t: Cr) -> Hint {
    match t {
        Cr::Play => ("Plays from the cursor, or stops", "Space"),
        Cr::Record => ("Records the keys you play and the knobs you turn, while it plays; hold for how", "R"),
        Cr::Click => ("The metronome; hold for its sound", "Ctrl M"),
        Cr::CountIn => ("Counts in before recording starts; hold for how long", "Ctrl P"),
        Cr::Learn => ("Touch a knob, then move a control on your keyboard to join them", "Ctrl Shift K"),
        Cr::Mode => ("Play the open pattern round and round, or the whole song", "L"),
        Cr::Tempo(_) => ("The tempo a step slower or faster", ""),
        Cr::Turn(SONG_PITCH) => ("Moves the whole song up or down, drums left as they are; double tap for none", ""),
        Cr::Turn(_) => ("Drag to turn, with Shift finely; double tap to put back; hold for more", ""),
        Cr::Fader(_) => ("Drag for the level, with Shift finely; double tap for 0 dB", ""),
        Cr::Sig => ("The time signature: beats to a bar and what a beat is", ""),
        Cr::Transport(t) => transport(t),
        Cr::Undo => ("Takes the last change back", "Ctrl Z"),
        Cr::Redo => ("Puts it in again", "Ctrl Y"),
        Cr::Save => {
            ("Keeps the song, dotted while it has edits not kept; the version before it goes to Backups", "Ctrl S")
        }
        Cr::Files => ("Templates, recent songs, every change so far, backups and MIDI files", "Ctrl O"),
        Cr::Export => ("Writes the song out as a sound file", "Ctrl R"),
        Cr::Section(RACK) => ("The channels and their steps", "F6"),
        Cr::Section(PIANO) => ("The open channel's notes", "F7"),
        Cr::Section(SONG) => ("Patterns, audio and automation along the song", "F5"),
        Cr::Section(MIXER) => ("Levels, effects and where each strip goes", "F9"),
        Cr::Section(BROWSE) => ("Sounds, songs, stems and projects to take from", "Alt F8"),
        Cr::Section(_) => ("The open channel's sound", "F8"),
        Cr::More => ("What the bar has no room for: tempo, record settings, files, and the open view's tools", ""),
        Cr::Shield => ("", ""),
        Cr::Pattern(_) => ("The pattern before or after this one", "Page Up, Down"),
        Cr::NewPattern => ("A new, empty pattern", ""),
        Cr::ClonePattern => ("A copy of the open pattern, to change on its own", ""),
        Cr::Channel(_) => ("Opens the channel; Ctrl or Shift tap to choose several; hold for its page", ""),
        Cr::Mute(_) => ("Silences the channel; hold to hear it alone", "M"),
        Cr::Solo => ("Hears the open channel alone", "S"),
        Cr::Step(..) => (
            "Tap a step on or off; drag along to paint, up or down for how loud; hold for all it has, right click to wipe",
            "",
        ),
        Cr::Route(_) => {
            ("Drag up or down for another mixer strip; tap for the list, right click to see it in the mixer", "")
        }
        Cr::RemoveChannel => ("Takes the open channel away, with its steps and notes", ""),
        Cr::AddChannel => ("The picked sound as a new channel", ""),
        Cr::AddClip => ("The picked sound on the song, at the cursor", ""),
        Cr::Fill(_) => ("Puts steps in at even gaps, or moves or clears them", ""),
        Cr::Starter => ("A first beat put in the empty pattern", ""),
        Cr::Beat => ("The next style's drum beat on the first four channels", ""),
        Cr::AutoArrange => ("Grows a whole song from the open pattern", ""),
        Cr::NextSection => ("Adds the next part of the song at its end", ""),
        Cr::StripMute(_) => ("Silences the strip", "M"),
        Cr::StripSolo(_) => ("Hears the strip alone", "S"),
        Cr::BrowseTab(_) => ("Which of your sounds are listed", ""),
        Cr::Item(_) => ("Tap to hear or pick; drag onto a channel, the rack or the song", ""),
        Cr::Find => ("Type to find a sound", ""),
        Cr::Lane => ("Tap with the tool; two fingers or Ctrl and the wheel zoom", ""),
        Cr::Ruler => ("Tap where playing starts; drag for the part that loops", ""),
        Cr::TempoLane => ("Tap to put a tempo here; drag it up or down", ""),
        Cr::Loop => ("Loops the chosen clips, or takes the loop away", ""),
        Cr::Launch => ("Clips start and stop as you tap them, in time", ""),
        Cr::Mark => ("Names this place in the song", ""),
        Cr::Metre => ("Changes the beats to a bar from the cursor on", ""),
        Cr::NewArrangement => ("Another way through the same patterns, beside this one", ""),
        Cr::Rename(Named::Value(_)) => ("Type the value", ""),
        Cr::Rename(_) => ("Type a new name", ""),
        Cr::Shell(t) => shell(t),
        Cr::Win(t) => window(t),
        Cr::Key(t) => keys(t),
        Cr::File(t) => file(t),
        Cr::Sheet(t) => sheet(t),
        Cr::Out(t) => out(t),
        Cr::Midi(t) => midi(t),
        Cr::Browse(t) => browse(t),
        Cr::Roll(t) => pianoroll::hint(t),
        Cr::Song(t) => song(t),
        Cr::Rack(t) => in_rack(t),
        Cr::Mix(t) => mix(t),
        Cr::Fx(t) => fx(t),
        Cr::Sound(t) => sound(t),
        Cr::Wave(t) => (wave(t), ""),
        Cr::Audio(t) => (audio(t), ""),
        Cr::Pads(t) => super::pads::hint(t),
        Cr::Zones(t) => super::zones::hint(t),
        Cr::Edit(t) => super::edit::hints::hint(t),
        Cr::Rec(t) => rec(t),
    }
}

fn shell(t: Sh) -> Hint {
    match t {
        Sh::Tap => ("Tap in time to set the tempo", "Ctrl Shift T"),
        Sh::Scope => ("The master's sound: its wave, its spectrum, its width", ""),
        Sh::Letters => {
            ("Letters play the open channel, Z from C and Q an octave up, louder with Shift", "Ctrl Shift P")
        }
        Sh::Ask => ("Touch anything to be told what it does", "Shift F1"),
    }
}

fn window(t: Wn) -> Hint {
    match t {
        Wn::Bar(_) => ("Drag to put the view anywhere; tap for another in its place, twice to fill the room", ""),
        Wn::Seam(_) => ("Drag to share the room between the views", ""),
        Wn::Edge => ("Drag for the browser's width", ""),
        Wn::Corner(_) => ("Drag for the window's size", ""),
        Wn::Whole(_) => ("All the room for this view, or back", "F12"),
        Wn::Lift(_) => ("Lifts the view out over the others, or docks it again", ""),
        Wn::Out(_) => ("A window of its own, for another screen", ""),
        Wn::Shut(_) => ("Shuts this view", "Ctrl W"),
        Wn::Turn(..) => ("Shows this view here", ""),
        Wn::Menu => ("Several views at once: ways to lay them out, and your own", "Shift F10"),
        Wn::Away => ("", ""),
        Wn::Ready(_) | Wn::Mine(_) => ("Lays the views out like this", ""),
        Wn::Keep => ("Keeps how the views stand now, to come back to", ""),
        Wn::Name(_) => ("A name of your own for this layout", ""),
        Wn::Forget(_) => ("Lets this layout go", ""),
        Wn::Show(_) => ("Every change so far, beside the others", "Ctrl Alt Z"),
        Wn::Column(_) => ("Where the browser stands", ""),
    }
}

fn keys(t: Kk) -> Hint {
    match t {
        Kk::Shut => ("Every command and its keys, to look up, do or change", "F1"),
        Kk::Find => ("Type what you want to do; Enter does the first", "Ctrl K"),
        Kk::Place(_) => ("The commands of one view", ""),
        Kk::Run(_) => ("Does it", ""),
        Kk::Ask(_) => ("Tap, then press the keys you want for it", ""),
        Kk::Back(_) => ("The keys it came with", ""),
        Kk::Clear(_) => ("No keys", ""),
        Kk::Reset => ("Every command on the keys it came with", ""),
    }
}

fn file(t: Fl) -> Hint {
    match t {
        Fl::Row(List::New, _) => ("A new song from this template", ""),
        Fl::Row(List::Recent, _) => ("Opens the song; what is open is kept first", ""),
        Fl::Row(List::Midi, _) => ("Reads the file into the open pattern", ""),
        Fl::Row(List::Steps, _) => ("Goes to just after this change; those after it wait to be done again", ""),
        Fl::Row(List::Backups, _) => ("Opens the version as a song not yet saved", ""),
        Fl::Row(List::Songs, _) => ("Shows the song's patterns", ""),
        Fl::Row(List::Patterns, _) => ("Adds the pattern here, with the channels it plays", ""),
        Fl::More(..) => ("What can be done with it", ""),
        Fl::Do(Do::Open) => ("Opens it", ""),
        Fl::Do(Do::Add) => ("Its channels and patterns join this song, which goes on into it", ""),
        Fl::Do(Do::Pin) => ("Stays first in the list, or no longer", ""),
        Fl::Do(Do::Rename) => ("Gives the file and the song in it a new name", ""),
        Fl::Do(Do::Copy) => ("Another file of the same song", ""),
        Fl::Do(Do::Keep) => ("Puts a copy among the templates, or back among your songs", ""),
        Fl::Do(Do::Start) => ("New song starts from this one", ""),
        Fl::Do(Do::Delete) => {
            ("Takes the file away, a song's to Backups; one opened from elsewhere only leaves the list", "")
        }
        Fl::Shut => ("", ""),
        Fl::New => ("Starts over from the template you picked; what is open is kept first", "Ctrl N"),
        Fl::Every(_) => ("How long edits may wait to be written by themselves", ""),
        Fl::Versions(_) => ("How many earlier versions of each song stay in Backups", ""),
        Fl::Reopen(_) => ("What is there when Create opens", ""),
        Fl::Recover(true) => ("The song as you left it", ""),
        Fl::Recover(false) => ("Leaves it in Backups", ""),
    }
}

fn sheet(t: File) -> Hint {
    match t {
        File::Tab(browser_files::PROJECT) => ("New songs, kept ones and MIDI files", "Ctrl O"),
        File::Tab(browser_files::PARTS) => ("Patterns out of your other songs", ""),
        File::Tab(browser_files::UNDO) => ("Every change so far, to go back to any of them", "Ctrl Alt Z"),
        File::Tab(browser_files::BACKUPS) => ("Earlier versions, autosave and how songs are kept", ""),
        File::Tab(browser_files::EXPORT) => ("The song, its stems or its strips as sound files", "Ctrl R"),
        File::Tab(browser_files::DEVICES) => ("Keyboards, pads and synths Create works with", ""),
        File::Tab(browser_files::TIED) => ("Which control of your gear turns what", ""),
        File::Tab(browser_files::AUDIO) => ("What you hear Create from, and how quickly it answers", ""),
        File::Tab(_) => ("In time with other gear and apps", ""),
        File::Body => ("Drag to scroll", ""),
        File::Close => ("Back to the song", "Escape"),
        File::Version => ("Saves beside the last version, and goes on from there", "Ctrl Shift S"),
        File::Template => ("New songs can start from this one", ""),
        File::Bundle => ("The song and every sound it plays in one file, to hand on", ""),
        File::MidiSong => ("The whole song as a MIDI file", "Ctrl Shift M"),
        File::MidiPattern => ("The open pattern as a MIDI file", ""),
        File::AsSong(_) => ("The file as a song of its own", ""),
    }
}

fn out(t: Ex) -> Hint {
    let say = match t {
        Ex::Range(_) => "How much is written: the song, the loop or the open pattern",
        Ex::Parts(_) => "One file, or one for each strip or channel",
        Ex::Format(_) => "Written in this format too, or not",
        Ex::Quality(_) => "The next quality of this format",
        Ex::Rate(_) => "Samples a second",
        Ex::Tail(_) => "Echoes and rooms ring out past the end, or are cut there",
        Ex::Repeats(_) => "How many times round",
        Ex::Level(_) => "How loud the file is made",
        Ex::Mono => "Both sides in one",
        Ex::Master => "The master's effects heard in the file, or left out",
        Ex::Go => "Writes the files",
        Ex::Stop => "Stops writing; nothing half done is kept",
        Ex::Deck => "Puts the new file on a deck",
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => "",
    };
    (say, "")
}

fn midi(t: Md) -> Hint {
    let say = match t {
        Md::Use(_) => "What the device is for: as its name says, to play Create, or nothing",
        Md::Again => "Looks for gear again",
        Md::Panic => "Every note off, everywhere",
        Md::OnGrid(_) => "Notes recorded land on the grid, or stay as played",
        Md::Replace(_) => "A take goes over what is there, or joins it",
        Md::PadsOpen(_) => "Pads launch clips, or play notes",
        Md::Curve(_) => "How hard you play for how loud",
        Md::Jump(_) => "A knob takes hold at once, or once it meets the value",
        Md::Follow(_) => "Ties follow the open channel, or stay on theirs",
        Md::AddSynth => "A channel whose notes go out to a hardware synth",
        Md::Port(_) => "The output the synth is on",
        Md::Channel(..) => "The synth's MIDI channel",
        Md::Program(..) => "The sound the synth is told to play",
        Md::Forget(_) => "Unties the control",
        Md::ClockTo(_) => "Sends the tempo to this output",
        Md::Nudge(..) => "The clock sent a little earlier or later",
        Md::FollowIn(_) => "Plays in time with this input's clock",
        Md::TimeCode => "Sends where the song is as MIDI time code",
        Md::KeepsOn => "The clock goes on while the song stands",
        Md::Tie(_) => "How the tied control turns its knob",
        Md::Mmc => "Tells tape machines and recorders to start and stop along",
        Md::Buttons(_) => "Which of your gear's own play and record buttons are heard",
        Md::Watch => "Shows the last messages that came in",
        Md::Open(_) => "The device's own page",
        Md::Shut => "Back to the list",
        Md::Only(_) => "The one MIDI channel it is heard on, or all",
        Md::Touch(_) => "How hard this device is played for how loud",
        Md::Knobs(_) => "Its knobs work, or are left alone",
        Md::Zone(_) => "A stretch of its keys that plays a channel of its own",
        Md::Template(_) => "Which gear it is taken for",
        Md::KeepTies => "Keeps what its knobs turn, for another song",
        Md::PutTies(_) => "Its knobs turn what they did when this was kept",
        Md::DropTies(_) => "Lets this set of ties go",
        Md::Hard(_) => "What is sent to the hardware synth",
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => "",
    };
    (say, "")
}

fn browse(t: Br) -> Hint {
    let say = match t {
        Br::Kind(_) | Br::Family(_) => "Lists only these; again for all",
        Br::Kinds => "The kinds of sound to pick from",
        Br::Fits => "Lists only what sits with the song's tempo and key",
        Br::Star => "Keeps the picked sound among the favourites",
        Br::Hear => "Hears the picked sound, or stops it",
        Br::Replace => "The open channel plays the picked sound instead",
        Br::InTime => "Sounds are heard in the song's tempo and key, on its beat",
        Br::Keep => "Keeps the open channel's sound among your own",
        Br::Beat => "Takes the drum pattern out of the picked song",
        Br::SongBeat => "Takes the drum pattern out of the song you picked last",
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => "",
    };
    (say, "")
}

fn song(t: Sg) -> Hint {
    use playlist::Tool;
    use playlist_menu::Menu;
    match t {
        Sg::Tool(tool) => match tool {
            Tool::Draw => ("A tap puts in what is picked; pull an end for the length", "P"),
            Tool::Paint => ("A drag puts it in again and again", "B"),
            Tool::Select => ("A drag chooses clips", "E"),
            Tool::Slice => ("A tap or a drag cuts clips", "C"),
            Tool::Slip => ("A drag moves what a clip plays, not the clip", "S"),
            Tool::Mute => ("A tap silences a clip", "T"),
            Tool::Erase => ("A tap or a drag takes clips away", "D"),
        },
        Sg::Menu(Menu::Tool) => ("What a touch on the song does", ""),
        Sg::Menu(Menu::Snap) | Sg::Snap(_) => ("The grid clips land on", ""),
        Sg::Menu(Menu::Place | Menu::Patterns) => ("What the next touch puts in", ""),
        Sg::Menu(Menu::Clip) => ("What can be done with the chosen clips", ""),
        Sg::Menu(Menu::Fade | Menu::Shape | Menu::Ease | Menu::Rate) => ("The shape of the line, or of the fades", ""),
        Sg::Menu(Menu::Time) => ("Puts bars in or takes them out, on every track", ""),
        Sg::Menu(Menu::Look) => ("How much is shown, and how it moves", ""),
        Sg::Menu(Menu::Arrangement) => ("Other ways through the same patterns", ""),
        Sg::Menu(Menu::Build) => ("Builds the song for you, part by part", ""),
        Sg::Menu(Menu::Launch) => ("When launched clips start, and what follows them", ""),
        Sg::Menu(Menu::More(p)) => match p {
            playlist_more::Page::Choose => ("Chooses clips by what they are", ""),
            playlist_more::Page::Chop => ("Cuts the chosen clips on a grid, a marker or where the sound hits", ""),
            playlist_more::Page::Place => ("Lines the chosen clips up, or fills the song with them", ""),
            playlist_more::Page::Patterns => ("Another pattern for the chosen clips", ""),
            playlist_more::Page::Sources => ("Everything the song plays, and how often", ""),
            playlist_more::Page::Sound => ("The clip by its sound: its level, tempo, bars and sections", ""),
            playlist_more::Page::Loops => ("The best loops in the clip's song", ""),
            playlist_more::Page::Bars => ("How many bars long the clip's sound is", ""),
            playlist_more::Page::Find => ("Type what you want to do to the song; Enter does the first", "Alt K"),
            playlist_more::Page::Chords => ("Chords written along the song, and played", ""),
        },
        Sg::Menu(_) | Sg::Row(_) => ("Tap to pick; drag to scroll", ""),
        Sg::Shut => ("", ""),
        Sg::Clip(c) => clip(c),
        Sg::Track(_, k) => track(k),
        Sg::Marker(_, k) => marker(k),
        Sg::Time(Tm::Insert) => ("Empty bars put in at the cursor", ""),
        Sg::Time(Tm::Delete) => ("Takes the loop's bars out of the song", ""),
        Sg::Time(Tm::Double) => ("The loop's bars again, right after", ""),
        Sg::Time(Tm::Choose) => ("Chooses every clip in the loop", ""),
        Sg::Arr(Ar::Open(_)) => ("Opens this arrangement", ""),
        Sg::Arr(Ar::Rename) => ("Names the arrangement", ""),
        Sg::Arr(Ar::Clone) => ("A copy of the arrangement, to change on its own", ""),
        Sg::Arr(Ar::Remove) => ("Takes the arrangement away", ""),
        Sg::Look(k) => match k {
            Lk::Fit => ("Zooms to the whole song", ""),
            Lk::Chosen => ("Zooms to the chosen clips", ""),
            Lk::In | Lk::Out => ("Zooms in or out", "Ctrl wheel"),
            Lk::Row(_) => ("How tall the tracks are", ""),
            Lk::Knobs => ("The chosen clips' knobs under the song", ""),
            Lk::Crossfade => ("Audio clips laid over one another fade into each other", ""),
            Lk::Match => ("Songs put in are fitted to the tempo and key", ""),
            #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
            _ => ("", ""),
        },
        Sg::Pattern(_) => ("The next touch puts this pattern in", ""),
        Sg::Audio => ("The next touch puts the picked sound in", ""),
        Sg::Knob(_) => ("The next touch puts in a line this knob follows", ""),
        Sg::Cue(_) => ("The next touch puts in a cue for this effect", ""),
        Sg::Auto(_) => ("Changes the open automation's line", ""),
        Sg::Sync(_) => ("When a launched clip starts", ""),
        Sg::Motion(_) => ("What plays once a launched clip ends", ""),
        Sg::StopAll => ("Stops every launched clip", ""),
        Sg::WriteTake => ("Writes what you launched down as clips on the song", ""),
        Sg::Automate => ("A line for the knob you touched last, on the song", ""),
        Sg::Header(_) => ("The track; tap for its menu, double tap to name it", ""),
        Sg::Light(_) => ("Silences the track; hold to hear it alone", ""),
        Sg::Overview => ("The whole song; drag to go along it", ""),
        Sg::Turn(_) => ("Drag to change the chosen clips; double tap to put back", ""),
        Sg::More(m) => more(m),
        Sg::Type(_) => ("Type the number", ""),
        Sg::Jump(_) => ("The tempo changes at once here, or little by little", ""),
        Sg::Untempo(_) => ("Takes this tempo away", ""),
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => ("", ""),
    }
}

fn clip(t: Ct) -> Hint {
    match t {
        Ct::All => ("Chooses every clip", "Ctrl A"),
        Ct::Rename => ("Names the clip", ""),
        Ct::Cut => ("Cuts the chosen clips", "Ctrl X"),
        Ct::Copy => ("Copies the chosen clips", "Ctrl C"),
        Ct::Paste => ("Puts them in at the cursor", "Ctrl V"),
        Ct::Double => ("The chosen clips again, right after", "Ctrl D"),
        Ct::Delete => ("Takes the chosen clips away", "Delete"),
        Ct::Mute => ("Silences the chosen clips, or lets them sound", ""),
        Ct::Group => ("The chosen clips are chosen and moved together", ""),
        Ct::Split => ("Cuts the clips in two", ""),
        Ct::SplitHere => ("Cuts the clips at the cursor", ""),
        Ct::Unique => ("The clip plays a pattern of its own, to change alone", ""),
        Ct::Merge => ("Makes the chosen pattern clips one", ""),
        Ct::Parts => ("A clip for each channel, a track each", ""),
        Ct::Bounce => ("Renders the chosen clips to one sound", ""),
        Ct::Stems => ("Splits the song into drums, bass, voice and the rest", ""),
        Ct::Open => ("Opens what the clip plays", ""),
        Ct::Reverse => ("Plays the sound backwards", ""),
        Ct::Fit => ("Fits the sound to the song's tempo", ""),
        Ct::Stretch => ("Pulling an end stretches the sound", ""),
        Ct::Curve(_) => ("How the fades bend", ""),
        Ct::Take(_) => ("Plays this take of the recording", ""),
        Ct::Colour(_) => ("Colours the clips", ""),
        Ct::Plain => ("The clip's knobs back where they start", ""),
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => ("", ""),
    }
}

fn track(t: Tr) -> Hint {
    let say = match t {
        Tr::Rename => "Names the track",
        Tr::Mute => "Silences the track",
        Tr::Solo => "Hears the track alone",
        Tr::Strip(_) => "The mixer strip its sounds play into",
        Tr::Colour(_) => "Colours the track",
        Tr::Choose => "Chooses every clip on the track",
        Tr::Insert => "An empty track above this one",
        Tr::Clone => "The track again, with its clips",
        Tr::Remove => "Takes the track away, with its clips",
        Tr::Up | Tr::Down => "Moves the track up or down",
        Tr::Size(_) => "How tall the track is",
        Tr::Lock => "Leaves its clips as they are",
        Tr::Content => "Only what it already holds goes on it",
        Tr::Under => "Into the group of the track above, or out of it",
        Tr::Fold => "Folds the group's tracks away, or shows them",
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => "",
    };
    (say, "")
}

fn marker(t: Mk) -> Hint {
    let say = match t {
        Mk::Rename => "Names the marker",
        Mk::Go => "The cursor goes there",
        Mk::Loop => "Loops the part up to the next marker",
        Mk::Double => "The part again, right after",
        Mk::Earlier | Mk::Later => "Trades places with the part before or after",
        Mk::Mute => "Silences the part, or lets it sound",
        Mk::Tempo => "Another tempo from there on",
        Mk::Metre => "Another metre from there on",
        Mk::Cut => "Takes the part out of the song",
        Mk::Remove => "Takes the marker away, not its clips",
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => "",
    };
    (say, "")
}

fn more(t: Mo) -> Hint {
    let say = match t {
        Mo::Alike => "Chooses every clip that plays the same",
        Mo::Muted => "Chooses the silenced clips",
        Mo::Others => "Chooses all the others instead",
        Mo::After => "Chooses what starts at the cursor or later",
        Mo::Source(_) => "Chooses the clips that play it",
        Mo::Chop(_) => "Cuts the chosen clips here",
        Mo::Stutter(_) => "Cuts the clips and has every piece play the first",
        Mo::Join => "Makes clips that play on from one another one again",
        Mo::Snap(_) => "Puts the chosen clips on the grid",
        Mo::Here => "Moves the chosen clips to the cursor",
        Mo::Fill => "The chosen clips again and again, to the end",
        Mo::Play(_) => "The chosen clips play this pattern",
        Mo::Sound => "The chosen clips play the picked sound",
        Mo::Level => "As loud as the sound goes before it clips",
        Mo::Close => "Deletes the clips and closes the gap",
        Mo::Only => "Hears the chosen clips alone",
        Mo::Unmute => "Hears every clip again",
        Mo::Strip => "Cuts the silences out of the chosen clips",
        Mo::Whole => "The chosen clips as long as their patterns",
        Mo::Row(_) => "Lays the chosen clips end to end",
        Mo::Follow => "Draws the clip's loudness as a line for a knob to follow",
        Mo::Marks => "Names the song's sections along the ruler",
        Mo::Loop(_) => "Trims the clip to this loop",
        Mo::Bars(_) => "Fits the sound to the song by this length",
        Mo::Find | Mo::FindOn => "Type what you want to do to the song; Enter does the first",
        Mo::Chords(_) => "Writes these chords along the song, a bar each",
        Mo::PlayChords => "Plays the song's chords on the open channel",
        Mo::PlayBass => "Plays a bass under the song's chords on the open channel",
        Mo::ReadChords => "Names the chords the clip plays along the song",
        Mo::HearChords => "Names the chords heard in the clip's song along the ruler",
        Mo::NoChords => "Takes the chords off the markers again",
        Mo::OnBar => "Starts the clip on a bar of its own song, so its beats fall on the grid",
        Mo::Lead => "Gives the song this clip's own tempo",
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => "",
    };
    (say, if t == Mo::Close { "Shift Delete" } else { "" })
}

fn transport(t: Tp) -> Hint {
    match t {
        Tp::Pause => ("Holds playing where it is, and goes on from there", "Ctrl Space"),
        Tp::Mode(_) => ("Play the open pattern round and round, or the whole song", "L"),
        Tp::Start => ("Back to the start", ""),
        Tp::Clock => ("Where the music is: tap for bars or minutes, drag to move through it", ""),
        Tp::Bpm => ("The tempo: drag up or down, across for hundredths; tap for more, hold to tie it", ""),
        Tp::Open(Sheet::Engine) => ("How hard the engine works, and the voices sounding; tap for what they cost", ""),
        Tp::Open(Sheet::Tempo) => ("The tempo typed, tapped, doubled or halved", ""),
        Tp::Open(Sheet::Metre) => ("Beats to a bar and what a beat is", ""),
        Tp::Open(Sheet::Click) => ("The metronome's sound and level", ""),
        Tp::Open(Sheet::Record) => ("What recording takes, and how it starts", ""),
        Tp::Shut => ("Shuts the sheet", ""),
        Tp::By(_) => ("The tempo by hundredths", ""),
        Tp::Times(_) => ("The tempo doubled or halved", ""),
        Tp::Deck => ("The tempo of the song on the deck", ""),
        Tp::Type => ("Type the tempo", ""),
        Tp::Beats(_) => ("Beats to a bar", ""),
        Tp::Unit(_) => ("What note a beat is", ""),
        Tp::Sig(..) => ("Beats to a bar and what a beat is", ""),
        Tp::Here(_) => ("For the whole song, or from the cursor's bar on", ""),
        Tp::Sound(_) => ("What the metronome sounds like", ""),
        Tp::Split(_) => ("Clicks to a beat", ""),
        Tp::Level => ("How loud the metronome is", ""),
        Tp::Accent => ("The first beat of a bar louder", ""),
        Tp::Only => ("The metronome is heard only while recording", ""),
        Tp::Bars(_) => ("Bars counted in", ""),
        Tp::Every => ("The count-in comes before every play, not only a take", ""),
        Tp::Wait => ("Playing waits for the first key you strike, and starts with it", ""),
        Tp::Notes => ("Recording takes the keys you play", ""),
        Tp::Knobs => ("Recording takes the knobs you turn", ""),
        Tp::Forget => ("Forgets the sound that came late", ""),
    }
}

fn in_rack(t: Rk) -> Hint {
    use rack::Page;
    use rack_arp::Fg;
    match t {
        Rk::Sheet(Page::Pattern) => ("The patterns: pick, move, split, colour", ""),
        Rk::Sheet(Page::Steps) => ("Works on the open channel's steps", ""),
        Rk::Sheet(Page::Play) => ("How the channel plays: chords, arpeggio, echo, swing", ""),
        Rk::Sheet(Page::Arp) => ("The channel's chord and arpeggio", ""),
        Rk::Sheet(Page::Shape) => ("Envelopes, LFOs and a filter around the sound", ""),
        Rk::Sheet(Page::Channel) => ("The channel's strip, group, colour and order", ""),
        Rk::Ground => ("Drag to scroll", ""),
        Rk::Graph => ("Each step's level, pan and pitch as bars", "G"),
        Rk::Lane(_) => ("What the bars show", ""),
        Rk::Bars => ("Draw the value of each step", ""),
        Rk::Sweep(_) => ("Shapes the whole lane at once", ""),
        Rk::Tracker => ("The steps as lines of a tracker", "T"),
        Rk::Cells => ("Tap a cell, then type notes and values", ""),
        Rk::Put => ("Puts a note in under the cursor", ""),
        Rk::Wipe => ("Takes out what is under the cursor", ""),
        Rk::Nudge(_) => ("The value under the cursor up or down", ""),
        Rk::Octave => ("The octave your letter keys play", ""),
        Rk::Skip => ("How far the cursor moves after a note", ""),
        Rk::Flip => ("The pattern's next steps", ""),
        Rk::Sheet(Page::Show) => ("Shows one kind or group of channels, or all", ""),
        Rk::Show(_) => ("Shows these channels alone", ""),
        Rk::Many => ("Tap names to choose several channels", ""),
        Rk::Everyone => ("Chooses every channel shown", ""),
        Rk::Length => ("Drag to change the pattern's length", ""),
        Rk::LongAs(_) => ("Makes the pattern this many bars long", ""),
        Rk::Twice => ("Twice as long, with all in it again", ""),
        Rk::Half => ("Keeps the first half of the pattern", ""),
        Rk::Fit => ("As long as what is in it", ""),
        Rk::SwingAs(_) => ("Sets the song's swing", ""),
        Rk::CardKnob(_) => ("Drag to change the step", ""),
        Rk::CardGo(_) => ("The step beside", ""),
        Rk::CardPlain => ("Puts every value of the step back to plain", ""),
        Rk::CardOff => ("Takes the step off", ""),
        Rk::CardShut => ("Shuts the step's card", ""),
        Rk::Notes(_) => ("Opens the channel's notes", ""),
        Rk::Swing => ("How late the off steps play", ""),
        Rk::Pick(_) => ("Opens the pattern", ""),
        Rk::PatternMove(_) => ("Moves the pattern in the list", ""),
        Rk::PatternSplit => ("A pattern for each channel", ""),
        Rk::PatternColour(_) => ("Colours the pattern and its clips", ""),
        Rk::PatternRemove => ("Takes the pattern away, with its clips", ""),
        Rk::PatternEmpty => ("The first empty pattern", "F4"),
        Rk::PatternPitch(_) => ("Every channel but the drums up or down", ""),
        Rk::Longer(_) => ("The pattern longer or shorter", ""),
        Rk::Turn(_) => ("The steps one to the side, round the end", "Shift Left, Right"),
        Rk::Hits(_) => ("Hits spread as evenly as they go", ""),
        Rk::HitsTurn(_) => ("The even hits turned round", ""),
        Rk::Random => ("Throws the dice for the steps", ""),
        Rk::Invert => ("Steps on go off, steps off go on", "Ctrl I"),
        Rk::Pitch(_) => ("The channel up or down by semitones", "Shift Up, Down"),
        Rk::Cut => ("Cuts the channel's steps", "Ctrl X"),
        Rk::Copy => ("Copies the channel's steps", "Ctrl C"),
        Rk::Paste => ("Puts the copied steps here", "Ctrl V"),
        Rk::Loop(_) => ("The channel goes round fewer steps than the pattern", ""),
        Rk::Burn => ("Writes the repeats out as steps", ""),
        Rk::ToNotes => ("Makes the steps notes, for the piano roll", ""),
        Rk::ToSteps => ("Makes the notes steps", ""),
        Rk::Knob(_) => ("Drag to change how the channel plays", ""),
        Rk::Glide => ("Every note slides from the one before", ""),
        Rk::Figure(Fg::Write) => ("Writes the chord and arpeggio out as notes", ""),
        Rk::Figure(Fg::Copy) => ("Copies the chord and arpeggio, for another channel", ""),
        Rk::Figure(Fg::Clear) => ("Takes the chord and arpeggio off", ""),
        Rk::Figure(Fg::Keys) => ("The keys of the chord: tap one in or out", ""),
        Rk::Figure(Fg::Steps) => ("Draw the arpeggio's own pattern", ""),
        Rk::Figure(_) => ("The chord and arpeggio one key plays", ""),
        Rk::Mono => ("One note at a time", ""),
        Rk::Layer(_) => ("This channel plays along with the open one", ""),
        Rk::Keys => ("Drag the root, the lowest or the highest key", ""),
        Rk::Layering(_) => ("Which of the layers play each note", ""),
        Rk::Own => ("Its own sound beside the layers", ""),
        Rk::NewLayer => ("A channel over this one, for others to join", ""),
        Rk::Shape(_) => ("What is put around the channel's sound", ""),
        Rk::Die(_) => ("What a throw of the dice goes by", ""),
        Rk::DiceBeats => ("More hits on the beat", ""),
        Rk::DiceKeep => ("Throws values, and leaves the steps there", ""),
        Rk::MoreTools => ("The rest of the graph's tools", ""),
        Rk::CopyLine => ("Keeps this lane's line, for another", ""),
        Rk::PasteLine => ("Puts the kept line on this lane", ""),
        Rk::Mute => ("Mutes the channel, and all chosen with it", ""),
        Rk::Solo => ("Only this channel, and all chosen with it", ""),
        Rk::Colour(_) => ("Colours the channel", ""),
        Rk::EachColour => ("Gives each chosen channel its own colour", ""),
        Rk::EachStrip => ("Gives each chosen channel its own mixer strip", ""),
        Rk::InARow => ("Puts them on strips beside each other", ""),
        Rk::NameStrip => ("Names and colours the strip after the channel", ""),
        Rk::GroupMute(_) => ("Mutes the whole group", ""),
        Rk::GroupSolo(_) => ("Only this group is heard", ""),
        Rk::Clone => ("The channel again, with its steps", "Ctrl D"),
        Rk::Move(_) => ("Moves the channel up or down", "Alt Up, Down"),
        Rk::Strip(_) => ("The mixer strip it plays into", ""),
        Rk::NewStrip => ("A mixer strip of its own", ""),
        Rk::Group(_) => ("The group it is shown with", ""),
        Rk::Replace => ("Another sound for the channel", ""),
        Rk::Sort(_) => ("Sorts the channels", ""),
        Rk::Unused => ("Takes away channels nothing plays", ""),
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => ("", ""),
    }
}

fn mix(t: Mx) -> Hint {
    use super::mixer_slots::Act;
    use mixer::Tool;
    match t {
        Mx::Pick(_) => ("Chooses the strip; drag it to another place, or hold it and drag", "Left, Right"),
        Mx::Feed(_) => ("The chosen strip plays into this one, or no longer", ""),
        Mx::Add => ("One more insert after the last", ""),
        Mx::All => ("Fills the mixer up to 125 inserts and the master", ""),
        Mx::Tidy => ("Takes away the inserts nothing uses", ""),
        Mx::Overview => ("Every strip: drag along it to go there, tap to choose one", "Page Up, Down"),
        Mx::Routes => ("What plays into what, as a grid", "R"),
        Mx::Link => ("Strips tapped move together", ""),
        Mx::Compare => ("Kept mixes to go back and forth between", ""),
        Mx::Shut => ("Back to the strips", "Escape"),
        Mx::Tab(_) => ("The chosen strip's effects, sends or colour", ""),
        Mx::Slot(_) | Mx::Row(..) => {
            ("Opens the effect; drag it to any strip, with Ctrl a copy; right click for more", "")
        }
        Mx::SlotOn(_) | Mx::Lamp(..) => ("The effect on or off", ""),
        Mx::Fill | Mx::Plus(_) => ("Adds an effect", "Enter"),
        Mx::Pre(_) => ("The send taken before or after the fader", ""),
        Mx::Unsend(_) => ("Takes the send away", ""),
        Mx::Ask(mixer::Ask::Mixes) => ("Mixes kept by name, to go back to", ""),
        Mx::Mixes(mixer::mixes::Mi::Keep) => ("Keeps every strip, effect and send as they stand", ""),
        Mx::Mixes(mixer::mixes::Mi::Put(_)) => ("Puts this mix back", ""),
        Mx::Mixes(mixer::mixes::Mi::Drop(_)) => ("Lets this mix go", ""),
        Mx::Ask(_) => ("Where the strip's sound goes", ""),
        Mx::To(_) => ("Sends it there", ""),
        Mx::Flip => ("Turns the wave upside down, against another mic", ""),
        Mx::Swap => ("Left and right trade places", ""),
        Mx::FxOff => ("All the strip's effects off, to compare", ""),
        Mx::Colour(_) => ("Colours the strip", ""),
        Mx::Do(Tool::Clone) => ("The strip again, with its effects", "Ctrl D"),
        Mx::Do(Tool::Remove) => ("Takes the strip away", "Delete"),
        Mx::Do(Tool::Left | Tool::Right) => ("Moves the strip", "Alt Left, Right"),
        Mx::Do(Tool::Copy) => ("Copies the strip's effects", "Ctrl C"),
        Mx::Do(Tool::Paste) => ("Puts the copied effects here", "Ctrl V"),
        Mx::Do(Tool::Bounce) => ("The strip as an audio clip on the song, playing in its place", ""),
        Mx::Cross(..) => ("Joins the row to the column, or parts them", ""),
        Mx::Ground(_) => ("Drag to scroll", ""),
        Mx::Loud(_) => ("Measures the master and makes it as loud as it should be", ""),
        Mx::Arm(_) | Mx::ArmAs(Some(mixer::arm::Arm::Out)) => {
            ("With Record on, what the strip plays is kept as a clip on the song", "")
        }
        Mx::ArmAs(Some(mixer::arm::Arm::In)) => ("The input is heard through the strip, and its take plays there", ""),
        Mx::ArmAs(None) => ("Nothing of the strip is recorded", ""),
        Mx::Keys(_) => ("The strip keys an effect on another, or ducks it", ""),
        Mx::Group(_) => ("The group of strips: folded, joined, or taken apart", ""),
        Mx::InStep => ("Every strip waits for the slowest effect, so all play together", ""),
        Mx::Hold => ("How long the meters' peaks stay", ""),
        Mx::Map | Mx::Node(_) => ("What plays into what, drawn as a map", ""),
        Mx::Follow(_) => ("Knobs that follow how loud a sound is", ""),
        Mx::Act(a) => match a {
            Act::On => ("The effect on or off", ""),
            Act::Replace => ("Another effect in its place", ""),
            Act::Out => ("Takes the effect off the strip", ""),
            Act::Copy => ("Keeps a copy to paste on any strip", ""),
            Act::Paste => ("Puts the copied effect after this one", ""),
            Act::Double => ("The effect again, after itself", ""),
            Act::Up | Act::Down => ("Sound goes through it sooner or later", ""),
            Act::Move => ("Picks the strip it goes to", ""),
        },
        Mx::ActShut => ("Shuts the list", "Escape"),
        Mx::Auto(_) => ("Sets levels, sides and room for every part, to hear before you keep it", ""),
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => ("", ""),
    }
}

fn fx(t: Fx) -> Hint {
    let say = match t {
        Fx::Close => return ("Back to the strip", "Escape"),
        Fx::Slot(_) => "Another effect of the strip",
        Fx::Pick => "Another effect for this slot",
        Fx::Kind(0) => "Empties the slot",
        // What the effect is for, where it says; the tile itself is the button.
        Fx::Kind(k) => {
            let kind = djsugar_studio::fx::EffectKind::ALL.get(usize::from(k) - 1);
            match kind.map(djsugar_studio::fx::EffectKind::about) {
                Some(about) if !about.is_empty() => about,
                _ => "Puts this effect in",
            }
        }
        Fx::Shut => "Shuts the list",
        Fx::On => "The effect on or off",
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        Fx::Plug(_) => "The plugin: picked, its window, its knobs",
        Fx::Delta => "Hears only what the effect changes",
        Fx::Other => "Back and forth between two settings",
        Fx::Presets => "Ready-made settings, and your own",
        Fx::Preset(_) => "Takes this setting",
        Fx::Step(_) => "The setting before or after",
        Fx::Keep => "Keeps this setting among your own",
        Fx::Forget(_) => "Takes the kept setting away",
        Fx::Rooms => "The recorded room the reverb plays through, or a made one",
        Fx::Room(_) => "Plays through this room",
        Fx::RoomPicked => "The sound picked in the browser is the room: a clap or a sweep recorded there",
        Fx::Keys | Fx::Key(_) => "What the effect listens to in place of its own strip",
        Fx::Band(_) => "The band whose knobs are shown",
        Fx::Node(_) => "Drag the band; the wheel makes it wider or narrower",
        Fx::Places(_) | Fx::Choose(..) => "Pick one of its settings",
        Fx::Draw => "Draw over the picture",
        Fx::Page => "More knobs",
        Fx::Knobs => "The sound's knobs, or its presets",
        Fx::Part(_) => "Which of the sound's knobs are shown",
        Fx::Plain => "The knobs back as the sound has them",
        Fx::Pad(..) => "Drag across and up: two knobs at once",
        Fx::KeepChain => "Keeps all the strip's effects together",
        Fx::Chains => "The effects you kept together",
        Fx::Chain(_) => "Puts these effects on the strip",
        Fx::Menu(Dm::Type) => "Type the value",
        Fx::Menu(Dm::Reset) => "Back where it starts",
        Fx::Menu(Dm::Automate) => "A line on the song the knob follows",
        Fx::Menu(Dm::Learn) => "Move a control on your gear to join them",
        Fx::Menu(_) => "",
        Fx::Ground => "Drag to scroll",
        Fx::Grip => "Drag a point to shape the hit, with Shift finely; tap to hear it",
        Fx::Bars(_) => "Puts all nine drawbars at once",
        Fx::Env(..) => "Drag the corner: across for how long, up for how much",
        Fx::Columns => "Draw over the knobs as columns",
        Fx::Parts => "The sound's knobs, part by part",
        Fx::Fm(_) => "The FM synth: what each operator does to the others",
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => "",
    };
    (say, "")
}

fn sound(t: Sp) -> Hint {
    let say = match t {
        Sp::Family(_) => "Lists these presets",
        Sp::Preset(_) => "Tap to play the channel with it",
        Sp::Star(_) => "Keeps the preset among the favourites",
        Sp::Starred => "Your favourites",
        Sp::Step(_) => "The preset before or after",
        Sp::Hear => "Hears the channel's sound",
        Sp::Record => "Records a sound for the channel",
        Sp::Wave => "Drag near an end to trim the sound",
        Sp::Reverse => "Plays it backwards",
        Sp::Normalize => "As loud as it goes before it clips",
        Sp::FitTempo => "Stretched to the song's tempo",
        Sp::FitKey => "Moved to the song's key; a single note, an 808 or a kick, to its root",
        Sp::Slicing => "Cuts it on its beats, at its hits, at its markers or where its note changes, a key each",
        Sp::ToPattern => "A note for every slice, in the open pattern",
        Sp::Table => "Makes a synth out of the sound",
        Sp::Pitch(_) => "Up or down by a semitone",
        Sp::FadeIn(_) => "How long it takes to come in",
        Sp::FadeOut(_) => "How long it takes to die away",
        Sp::Gain(_) => "Louder or softer",
        Sp::Reset => "The sound as it was",
        Sp::Tune => "Finds its note, so every key plays in tune",
        Sp::ToNotes => "Writes the tune in it down as notes on a new channel",
        Sp::ToKeys => "Each note in it on its own key of a new channel",
        Sp::InKey => "Puts the drum on the song's root note, or back",
        Sp::ToAudio => "Keeps the note as a sample on a new channel, to cut and stretch",
        Sp::Stems => "Splits the picked song into channels",
        Sp::Keep => "Keeps the sound among your own",
        Sp::Own(_) => "Tap to play the channel with your own sound",
        Sp::Forget(_) => "Lets your own sound go",
        Sp::Tags | Sp::Tag(_) | Sp::Mine(_) => "Lists the presets that have this tag",
        Sp::Clear => "Lists everything again",
        Sp::Untag(_) => "Takes your tag off the preset",
        Sp::More => "More tools for the sound",
        Sp::TrimSilence => "Takes the silence off both ends",
        Sp::Mono => "The same sound on both sides",
        Sp::SwapSides => "Left and right trade places",
        Sp::Invert => "Turns the wave upside down",
        Sp::Level => "Takes out a constant push to one side of the wave",
        Sp::Partials => "Plays the sound at any speed on any key",
        Sp::Grains => "Plays the sound as a cloud of small grains",
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => "",
    };
    (say, "")
}

fn wave(t: Wt) -> &'static str {
    match t {
        Wt::Page => "The synth's wavetables, or its presets",
        Wt::Osc(_) => "The oscillator worked on",
        Wt::Part(_) => "Its table, its copies, the filter, or what moves",
        Wt::Tables => "The tables to pick from",
        Wt::Table(_) => "The oscillator plays this table",
        Wt::Beside(_) => "The table before or after",
        Wt::Draw => "Draw the channel's own table",
        Wt::Import => "Makes a table out of a sound of yours",
        Wt::Take => "Takes the sound picked in the browser",
        Wt::Cut(_) => "How the sound is cut into waves",
        Wt::Keep => "Writes the table to a file",
        Wt::Moved(_) => "What is moved",
        Wt::Mover(_) => "What moves it",
        Wt::On(_) => "Draws the table's waves, one after the other",
    }
}

fn audio(t: Au) -> &'static str {
    match t {
        Au::Out(_) => "The device you hear Create from",
        Au::Pair(_) => "Which of its outputs",
        Au::In(_) => "The input you record from",
        Au::Driver(_) => "How the system is asked for sound",
        Au::Buffer(_) => "Smaller answers your keys sooner, larger never drops out",
        Au::Rate(_) => "Samples a second",
        Au::Again => "Looks for devices again",
        Au::Tone => "A short tone out of the device picked",
        Au::Measure => "Listens for how late the input comes, so takes land in time",
    }
}

fn rec(t: Rc) -> Hint {
    let say = match t {
        Rc::Open => "Records a microphone or an instrument onto the song",
        Rc::Take => "Records from the cursor, or ends the take",
        Rc::Inputs | Rc::Input(_) => "What is recorded",
        Rc::Bounce => "Renders a strip into the editor",
        Rc::Channels => "Which of the device's inputs",
        Rc::Hear => "You hear yourself: never, always, or only while it is kept",
        Rc::Gain(_) => "The input louder or softer",
        Rc::PunchIn | Rc::PunchOut => "Recording starts, or ends, where the part marked on the ruler does",
        Rc::Loop => "Goes round the loop, a take each time",
        Rc::Nudge(_) => "Takes land earlier or later",
        Rc::Measure => "Listens how late the input comes, and makes up for it",
        Rc::Catch => "Opens the last minute that came in, though Record was not pressed",
        Rc::Lost => "Opens a take the app closed on, or that could not be kept",
        Rc::Throughs | Rc::Through(_) => "The strip whose effects you hear yourself through",
        Rc::Takes => "The takes under the song, to pick the best of each part",
        Rc::Lane(super::record::lanes::Ln::All(_)) => "All of it plays from this take",
        Rc::Lane(super::record::lanes::Ln::Hear(_)) => "Hears this take alone; what you chose stays",
        Rc::Lane(super::record::lanes::Ln::Drop(_)) => "Takes this take away; tap twice",
        Rc::Lane(super::record::lanes::Ln::Flat) => "The parts you chose as one sound, the takes kept behind it",
        Rc::Lane(super::record::lanes::Ln::More) => "The next takes",
        Rc::Lane(_) => "Sweep over the part this take is to play; pull an edge to move it",
        Rc::Lead(_) => "Bars played before recording starts",
        Rc::Way => "A take goes in between, over what is there, or on top of it",
        Rc::Wait => "The take begins with the first sound that comes",
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => "",
    };
    (say, "")
}

impl Create {
    /// What stands in the hint line while `t` is under the pointer: a knob's name and value first, as they are now.
    pub(super) fn told(&self, t: Cr, line: &mut String) {
        line.clear();
        let id = match t {
            Cr::Turn(id) => Some(id),
            Cr::Fader(i) => Some(ParamId::new(i as u16, Slot::Strip, STRIP_GAIN)),
            _ => None,
        };
        if let Some((knob, value)) = id.and_then(|id| Some((self.project.knob(id)?, self.knob_value(id)?))) {
            let _ = write!(line, "{}  {value}", knob.desc.name);
        }
    }

    /// A touch on `t` while "What is this" is on: told of in place of done. False when `t` works as ever.
    pub(super) fn explain(&mut self, s: &mut State, t: Cr) -> bool {
        // What opens another part of the screen works on, so all of it can be asked about.
        let opens = matches!(
            t,
            Cr::More
                | Cr::Shield
                | Cr::Win(_)
                | Cr::Key(_)
                | Cr::Section(_)
                | Cr::Files
                | Cr::Export
                | Cr::Sheet(File::Tab(_) | File::Close)
        );
        if !self.shell.asking || opens || matches!(t, Cr::Shell(Sh::Ask)) {
            return false;
        }
        let (words, key) = hint(t);
        if !words.is_empty() {
            let wide = self.bars.strip.is_none() && !key.is_empty();
            say(s, if wide { format!("{words} ({})", self.keys_now(key)) } else { words.to_owned() });
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{paint_at, tap};
    use super::*;

    /// Every control on the screen, in each view and page of the file panel, on a desktop and a phone.
    #[test]
    fn nearly_everything_on_the_screen_says_what_it_does() {
        let (mut all, mut mute) = (0usize, Vec::new());
        for (w, h) in [(1920.0, 1080.0), (890.0, 411.0)] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Create;
            let mut look = |s: &mut State| {
                paint_at(s, w, h);
                for hit in &s.hits {
                    let Target::Create(t) = hit.target else { continue };
                    // Grounds that only stop a touch have nothing to say.
                    if matches!(t, Cr::Shield | Cr::File(Fl::Shut) | Cr::Song(Sg::Shut)) {
                        continue;
                    }
                    all += 1;
                    if hint(t).0.is_empty() {
                        mute.push(format!("{t:?}"));
                    }
                }
            };
            for n in RACK..=BROWSE {
                s.create.section = n;
                look(&mut s);
            }
            for tab in 0..8 {
                s.with_create(|c, _| {
                    c.files = false;
                    c.open_sheet(Some(tab));
                });
                look(&mut s);
            }
        }
        mute.sort();
        mute.dedup();
        assert!(all > 500, "{all} controls");
        // A control another part has just gained may be a line behind; most must never be.
        assert!(mute.len() * 20 < all / 4, "these say nothing: {mute:?}");
    }

    #[test]
    fn asked_what_it_is_a_control_answers_and_does_nothing() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Create;
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Shell(Sh::Ask));
        s.create.bars.more = false;
        for _ in 0..30 {
            paint_at(&mut s, 890.0, 411.0);
        }
        let was = s.create.project.clone();
        tap(&mut s, Cr::Step(0, 1));
        assert_eq!(s.create.project, was);
        assert!(s.toast.as_ref().is_some_and(|t| t.0.starts_with("Tap a step")), "{:?}", s.toast);
        tap(&mut s, Cr::Section(MIXER));
        assert_eq!(s.create.section, MIXER, "the views still open");
        s.with_create(|c, _| c.shell_press(Sh::Ask));
        s.create.section = RACK;
        paint_at(&mut s, 890.0, 411.0);
        tap(&mut s, Cr::Step(0, 1));
        assert_ne!(s.create.project, was, "off again, it works");
    }

    #[test]
    fn a_knob_says_its_name_and_value() {
        let c = Create::default();
        let mut line = String::new();
        c.told(Cr::Fader(0), &mut line);
        assert!(line.starts_with("Level") || line.starts_with("Volume") || line.contains("dB"), "{line}");
        c.told(Cr::Play, &mut line);
        assert!(line.is_empty());
    }

    #[test]
    fn an_effect_in_the_list_says_what_it_is_for() {
        use djsugar_studio::fx::EffectKind;
        let reverb = EffectKind::ALL.iter().position(|k| *k == EffectKind::Reverb).unwrap();
        assert_eq!(hint(Cr::Fx(Fx::Kind(reverb as u8 + 1))).0, "A room, from a booth to a cathedral.");
        assert_eq!(hint(Cr::Fx(Fx::Kind(0))).0, "Empties the slot");
        // Every effect in the list says something, and a place past its end still what the tile does.
        for k in 1..=EffectKind::ALL.len() + 1 {
            assert!(!hint(Cr::Fx(Fx::Kind(k as u8))).0.is_empty(), "{k}");
        }
    }
}
