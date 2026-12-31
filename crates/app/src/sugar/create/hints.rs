//! What every control of Create does, in a line: for the hint bar at a desktop's foot, and on a phone for the control
//! touched while "What is this" is on. With each the key that does it too.

use super::audio_panel::Au;
use super::browser::Br;
use super::browser_files::{self, Sh as File};
use super::edit::{Act, Ed, Lane};
use super::export::Ex;
use super::files::{Fl, List};
use super::files_kept::Do;
use super::fxui::{Dm, Fx};
use super::keys::Kk;
use super::midi_panel::Md;
use super::mixer::{self, Mx};
use super::pianoroll::{self, Pr};
use super::pianoroll_tools::Quick;
use super::playlist::{self, Ar, Ct, Lk, Mk, Sg, Tm, Tr};
use super::playlist_menu;
use super::playlist_more::{self, Mo};
use super::rack::{self, Rk};
use super::record::Rc;
use super::shell::Sh;
use super::sound::Sp;
use super::wave::Wt;
use super::windows::Wn;
use super::*;
use crate::create::{SONG_PITCH, TEMPO as TEMPO_ID};

/// What a control does, and the key that does it too.
pub(super) type Hint = (&'static str, &'static str);

/// What the control `t` does, in a line.
pub(super) fn hint(t: Cr) -> Hint {
    match t {
        Cr::Play => ("Plays from the cursor, or stops", "Space"),
        Cr::Record => ("Records the keys you play, and the knobs you turn, while it plays", "R"),
        Cr::Click => ("The metronome", "Ctrl M"),
        Cr::CountIn => ("Counts a bar before recording starts", "Ctrl P"),
        Cr::Learn => ("Touch a knob, then move a control on your keyboard to join them", "Ctrl Shift K"),
        Cr::Mode => ("Play the open pattern round and round, or the whole song", "L"),
        Cr::Tempo(_) => ("The tempo a step slower or faster", ""),
        Cr::Turn(id) if id == TEMPO_ID => ("Drag for the tempo, with Shift finely; hold to type it", ""),
        Cr::Turn(SONG_PITCH) => ("Moves the whole song up or down, drums left as they are; double tap for none", ""),
        Cr::Turn(_) => ("Drag to turn, with Shift finely; double tap to put back; hold for more", ""),
        Cr::Fader(_) => ("Drag for the level, with Shift finely; double tap for 0 dB", ""),
        Cr::Sig => ("Beats to a bar", ""),
        Cr::Undo => ("Takes the last change back", "Ctrl Z"),
        Cr::Redo => ("Puts it in again", "Ctrl Y"),
        Cr::Save => ("Keeps the song; the version before it goes to Backups", "Ctrl S"),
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
        Cr::Roll(t) => roll(t),
        Cr::Song(t) => song(t),
        Cr::Rack(t) => in_rack(t),
        Cr::Mix(t) => mix(t),
        Cr::Fx(t) => fx(t),
        Cr::Sound(t) => sound(t),
        Cr::Wave(t) => (wave(t), ""),
        Cr::Audio(t) => (audio(t), ""),
        Cr::Pads(t) => super::pads::hint(t),
        Cr::Edit(t) => edit(t),
        Cr::Rec(t) => rec(t),
    }
}

fn shell(t: Sh) -> Hint {
    match t {
        Sh::Tap => ("Tap in time to set the tempo", "Ctrl Shift T"),
        Sh::Scope => ("The master's sound: its wave, its spectrum, its width", ""),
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
        Fl::Do(Do::Delete) => ("Takes the file away; a song's last version stays in Backups", ""),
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

fn roll(t: Pr) -> Hint {
    use pianoroll::Menu;
    match t {
        Pr::Grid => ("Draw notes; pull an end for the length; hold for a box", ""),
        Pr::Keys => ("Hear a key; drag to scroll, with Ctrl to zoom", ""),
        Pr::Ruler => ("Where playing starts and pasted notes go", ""),
        Pr::Overview => ("The whole pattern; drag to go along it", ""),
        Pr::Lane => ("Draw how loud each note is, or what the lane shows", ""),
        Pr::Seam => ("Drag for the lane's height", ""),
        Pr::Menu(Menu::Mode) | Pr::Mode(_) => ("What a touch on the notes does", "P, B, D, T, C, E, Z, Y"),
        Pr::Menu(Menu::Notes) => ("What can be done with the chosen notes", ""),
        Pr::Menu(Menu::Channel) | Pr::Channel(_) => ("The channel whose notes these are", ""),
        Pr::Menu(Menu::Snap) | Pr::Snap(_) => ("The grid notes land on", ""),
        Pr::Menu(Menu::Key) | Pr::Root(_) | Pr::Scale(_) => ("The key and scale the lit rows are of", ""),
        Pr::Menu(Menu::Chord) | Pr::Chord(_) => ("A touch puts in a whole chord", ""),
        Pr::Menu(Menu::Tools) | Pr::Tool(_) => ("Works on the chosen notes, or all of them", ""),
        Pr::Menu(Menu::Phrases) => ("Phrases you kept, and MIDI files", ""),
        Pr::Menu(Menu::View) => ("What is shown, and how it moves", ""),
        Pr::Menu(Menu::Lane) | Pr::LaneKind(_) => ("What the lane under the notes shows", "[ and ]"),
        Pr::Away | Pr::List => ("", ""),
        Pr::Lock => ("Notes drawn and moved land in the scale", ""),
        Pr::Voicing(_) => ("How the chord's notes are laid out", ""),
        Pr::Offer(_) => ("Puts this chord of the key in at the marker", ""),
        Pr::Progression(_) => ("Puts these chords in, a bar each", ""),
        Pr::Feel(_) => ("Moves and accents the notes as a player would", ""),
        Pr::Catch => ("Keeps what you just played, though it was not recorded", ""),
        Pr::Steps => ("Makes the channel's steps notes", ""),
        Pr::Colour(_) => ("Colours the chosen notes, and new ones", ""),
        Pr::SameColour => ("Chooses every note of this colour", ""),
        Pr::Keep => ("Keeps the chosen notes as a phrase", ""),
        Pr::Phrase(_) => ("Puts the phrase in at the marker", ""),
        Pr::Forget => ("Phrases tapped are taken away", ""),
        Pr::Listen => ("Writes down the notes heard in a sound", ""),
        Pr::Quick(q) => quick(q),
        Pr::Knob(_) => ("Drag to change what the tool does; you hear it at once", ""),
        Pr::Reset => ("The tool's knobs back where they start", ""),
        Pr::Done(true) => ("Keeps what the tool did", "Enter"),
        Pr::Done(false) => ("The notes as they were", "Escape"),
        Pr::Fold(_) => ("Shows more of the list, or less", ""),
        Pr::Ghosts => ("Shows the other channels' notes behind these", ""),
        Pr::Follow => ("The view goes along as it plays", ""),
        Pr::Aloud => ("Notes sound as you draw and move them", ""),
        Pr::Typing => ("Your letter keys play notes", ""),
        Pr::Fit => ("Zooms to all the notes, or the chosen ones", ""),
        Pr::Line => ("Drags in the lane draw a straight line", ""),
        Pr::LaneSize => ("The lane tall, short or away", ""),
        Pr::Copy => ("Copies the chosen notes", "Ctrl C"),
        Pr::Cut => ("Cuts the chosen notes", "Ctrl X"),
        Pr::Paste => ("Puts them in at the marker", "Ctrl V"),
        Pr::Dup => ("The chosen notes again, right after", "Ctrl D"),
        Pr::Delete => ("Takes the chosen notes away", "Delete"),
        Pr::All => ("Chooses every note", "Ctrl A"),
        Pr::Invert => ("Chooses the others instead", ""),
        Pr::Next(_) => ("A chord that goes well after the one at the marker", ""),
        Pr::WholeTune => ("Chords, a bass and a melody, each on a channel", ""),
        Pr::KeepMidi => ("Keeps the notes as a MIDI file", ""),
        Pr::Another => ("The tool's next idea", ""),
        Pr::Names => ("The chords' names along the ruler", ""),
        Pr::Backdrop => ("The picked sound drawn behind the notes", ""),
        Pr::Replace => ("A take clears the notes it comes to", ""),
        Pr::LoopSpan => ("Goes round the chosen notes while it plays", ""),
        Pr::Space(_) => ("Puts time in, or takes it out", ""),
        Pr::MarkHere | Pr::Mark(_) => ("A named place in the pattern", ""),
        Pr::Preset(_) => ("The tool's knobs as this was kept", ""),
        Pr::KeepKnobs => ("Keeps the tool's knobs as they stand", ""),
        Pr::SendTo(_) => ("Moves the chosen notes to this channel", ""),
        Pr::Copying => ("A copy of the notes stays behind", ""),
        Pr::FindKey => ("Tells the song's key from its notes", ""),
        Pr::Rekey => ("Notes go along when the key is changed", ""),
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => ("", ""),
    }
}

fn quick(q: Quick) -> Hint {
    match q {
        Quick::Quantize => ("Puts starts and ends on the grid", ""),
        Quick::Starts => ("Puts the starts on the grid", ""),
        Quick::Legato => ("Each note lasts until the next", ""),
        Quick::Chop => ("Cuts the notes on the grid", ""),
        Quick::Glue => ("Joins notes that touch", ""),
        Quick::Short => ("Makes the notes short", ""),
        Quick::Flip => ("Turns the notes round, first to last", ""),
        Quick::Double | Quick::Half => ("Twice as long, or half", ""),
        Quick::Up(_) => ("Moves the notes up or down", "Shift Up, Down"),
        Quick::ToScale => ("Moves each note to the nearest in the scale", ""),
        Quick::Mute => ("Silences the chosen notes, or lets them sound", ""),
        Quick::Slide => ("The chosen notes bend those that sound to their pitch", ""),
        _ => ("Works on the chosen notes, or all of them", ""),
    }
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
            Sg::Type(_) => ("Type the number", ""),
        Sg::Jump(_) => ("The tempo changes at once here, or little by little", ""),
        Sg::Untempo(_) => ("Takes this tempo away", ""),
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
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => "",
    };
    (say, if t == Mo::Close { "Shift Delete" } else { "" })
}

fn in_rack(t: Rk) -> Hint {
    use rack::Page;
    use rack_arp::Fg;
    match t {
        Rk::Sheet(Page::Pattern) => ("The patterns: pick, move, split, colour", ""),
        Rk::Sheet(Page::Steps) => ("Works on the open channel's steps", ""),
        Rk::Sheet(Page::Play) => ("How the channel plays: chords, arpeggio, echo, swing", ""),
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
        Rk::Filter => ("Shows one group of channels, or all", ""),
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
        Rk::Colour(_) => ("Colours the channel", ""),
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
    use mixer::Tool;
    match t {
        Mx::Pick(_) => ("Chooses the strip; its effects and sends are beside", "Left, Right"),
        Mx::Feed(_) => ("The chosen strip plays into this one, or no longer", ""),
        Mx::Add => ("A new strip", ""),
        Mx::Routes => ("What plays into what, as a grid", "R"),
        Mx::Link => ("Strips tapped move together", ""),
        Mx::Compare => ("Kept mixes to go back and forth between", ""),
        Mx::Shut => ("Back to the strips", "Escape"),
        Mx::Tab(_) => ("The chosen strip's effects, sends or colour", ""),
        Mx::Slot(_) => ("Opens the effect; drag it to another place", ""),
        Mx::SlotOn(_) => ("The effect on or off", ""),
        Mx::Fill => ("Adds an effect", "Enter"),
        Mx::Pre(_) => ("The send taken before or after the fader", ""),
        Mx::Unsend(_) => ("Takes the send away", ""),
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
        Mx::Cross(..) => ("Joins the row to the column, or parts them", ""),
        Mx::Ground(_) => ("Drag to scroll", ""),
        Mx::Loud(_) => ("Measures the master and makes it as loud as it should be", ""),
        Mx::Follow(_) => ("Knobs that follow a sound, and the strip's time", ""),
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
        Fx::Kind(_) => "Puts this effect in",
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
        Sp::FitKey => "Moved to the song's key",
        Sp::Slicing => "Cuts it where it hits, or evenly, a key each",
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

fn edit(t: Ed) -> Hint {
    match t {
        Ed::Channel => ("Opens the channel's sound in the audio editor", ""),
        Ed::Clip => ("Opens the clip's sound in the audio editor", ""),
        Ed::Done => ("Leaves the editor", "Escape"),
        Ed::Play => ("Hears the selection, or from the cursor", "Space"),
        Ed::Loop => ("Round and round", ""),
        Ed::Rec => ("Records into the editor", ""),
        Ed::Spectrum => ("Shows how high and low the sound is, not how loud", ""),
        Ed::Snap => ("The selection lands on hits, beats or quiet crossings", ""),
        Ed::Zoom => ("Zooms to the selection, or to all", ""),
        Ed::All => ("Selects all of it", "Ctrl A"),
        Ed::History => ("Every change to the sound", ""),
        Ed::Go(_) => ("Goes to just after this change", ""),
        Ed::Tab(_) => ("Another set of tools", ""),
        Ed::Wave => ("Drag to select; two fingers or the wheel zoom", ""),
        Ed::Overview => ("The whole sound; drag to go along it", ""),
        Ed::Cut => ("Cuts the selection", "Ctrl X"),
        Ed::Copy => ("Copies the selection", "Ctrl C"),
        Ed::Paste => ("Puts it in at the cursor", "Ctrl V"),
        Ed::PasteMix => ("Lays it over what is there", ""),
        Ed::Delete => ("Takes the selection out", "Delete"),
        Ed::Crop => ("Keeps only the selection", ""),
        Ed::Do(act) => act_hint(act),
        Ed::Try(_) => ("Hears what it would do, without doing it", ""),
        Ed::Step(..) => ("Less or more of it", ""),
        Ed::Curve => ("How the fade bends", ""),
        Ed::Effect(_) => ("The effect before or after", ""),
        Ed::Knob(_) => ("Drag to turn the effect's knob", ""),
        Ed::KnobPage => ("More of its knobs", ""),
        Ed::Preset(_) => ("The effect's ready-made settings", ""),
        Ed::Draw(Lane::Volume) => ("Draw the volume over the sound", ""),
        Ed::Draw(Lane::Pan) => ("Draw left and right over the sound", ""),
        Ed::Draw(Lane::Pitch) => ("Draw higher and lower over the sound", ""),
        Ed::Each => ("Works on each slice by itself", ""),
        Ed::Again => ("The last thing done, once more here", ""),
        Ed::More => ("More of these tools", ""),
        Ed::Learn => ("The selection is only noise: takes its print, to clean by", ""),
        Ed::Mark | Ed::Unmark => ("A mark at the cursor, or no longer", ""),
        Ed::Beats | Ed::Hits | Ed::Notes | Ed::Grid => ("Marks where the sound should be cut", ""),
        Ed::SetLoop => ("A held note goes round the selection", ""),
        Ed::Like => ("Other sounds can be matched to this one's tone", ""),
        Ed::Scrub => ("Drag the sound under your finger to hear it", ""),
        Ed::Picked => ("Opens the picked song", ""),
        Ed::Bounce(_) => ("Opens the song as this strip plays it", ""),
        Ed::Keys => ("The keys that work here", ""),
        Ed::Channels => ("Works on both sides, or on one", ""),
        Ed::Keep => ("The channel or clip plays the edited sound", "Ctrl S"),
        Ed::NewChannel => ("The sound on a channel of its own", ""),
        Ed::ToSong => ("The sound on the song, at the cursor", ""),
        Ed::ToFile => ("Writes the sound to a file", ""),
        Ed::Kind(_) => ("What the sound is, so stretching suits it", ""),
        Ed::Vowels => ("A voice moved in pitch keeps its own character", ""),
        Ed::Pad => ("Opens the chosen pad's sound", ""),
        Ed::Quantize => ("Pulls the marked hits onto the grid", ""),
        Ed::Warp => ("Dragging a marker moves the sound under it in time", ""),
        Ed::Tune => ("The notes of the tune, to drag to other keys", ""),
        Ed::InKey => ("Every note to the nearest of the key", ""),
        Ed::InTune => ("Every note right in tune", ""),
        Ed::Region => ("Names what is selected as a part", ""),
        Ed::Flags | Ed::FlagPage => ("The markers and parts, as a list", ""),
        Ed::Flag(_) => ("Goes there", ""),
        Ed::Unflag(_) => ("Takes the marker away", ""),
        Ed::Files => ("Each part a file of its own", ""),
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => ("", ""),
    }
}

fn act_hint(t: Act) -> Hint {
    let say = match t {
        Act::Gain => "Louder or softer",
        Act::Normalize => "As loud as it goes before it clips",
        Act::Loudness => "To an even loudness",
        Act::FadeIn => "Comes in",
        Act::FadeOut => "Dies away",
        Act::Reverse => "Turns it round",
        Act::Invert => "Turns the wave upside down",
        Act::Centre => "Takes out a constant push to one side of the wave",
        Act::Swap => "Left and right trade places",
        Act::Mono => "Both sides the same",
        Act::Width => "Wider or narrower",
        Act::Silence => "Makes it silent",
        Act::Stretch => "Longer or shorter at the same pitch",
        Act::Speed => "Faster and higher, or slower and lower",
        Act::FitTempo => "To the song's tempo",
        Act::FitKey => "To the song's key",
        Act::Denoise => "Takes the learned noise out",
        Act::Declick => "Takes clicks out",
        Act::Declip => "Mends peaks that were cut off",
        Act::Dehum => "Takes mains hum out",
        Act::Gate => "Silences what is softer than a level",
        Act::TrimEnds => "Takes the silence off both ends",
        Act::Erase => "Takes only the boxed notes or noise out",
        Act::Isolate => "Keeps only what is in the box",
        Act::BoxGain => "Only the box louder or softer",
        Act::Effect => "Runs it through the effect",
        Act::Match => "Gives it the tone kept from the other sound",
        Act::Round => "Blends the loop's ends so it goes round without a click",
        Act::Drawn => "Applies the drawn line",
        Act::Voice => "Keeps only the voice",
        Act::NoVoice => "Takes the voice out",
        #[allow(unreachable_patterns, reason = "a control added elsewhere is still read")]
        _ => "",
    };
    (say, "")
}

fn rec(t: Rc) -> Hint {
    let say = match t {
        Rc::Open => "Records a microphone or an instrument onto the song",
        Rc::Take => "Records from the cursor, or ends the take",
        Rc::Inputs | Rc::Input(_) => "What is recorded",
        Rc::Bounce => "Renders a strip into the editor",
        Rc::Channels => "Which of the device's inputs",
        Rc::Hear => "You hear yourself through the strip",
        Rc::Gain(_) => "The input louder or softer",
        Rc::PunchIn | Rc::PunchOut => "Recording starts or ends at the cursor by itself",
        Rc::Loop => "Goes round the loop, a take each time",
        Rc::Nudge(_) => "Takes land earlier or later",
        Rc::Measure => "Listens how late the input comes, and makes up for it",
        Rc::Catch => "Keeps what came in before you pressed Record",
        Rc::Throughs | Rc::Through(_) => "The strip whose effects you hear yourself through",
        Rc::Takes => "The takes under the song, to pick the best of each part",
        Rc::Lane(_) => "Drag over the part this take plays",
        Rc::Whole(_) => "The whole of this take",
        Rc::LanePage => "The next takes",
        Rc::KeepPlayed => "Lets go of takes nothing plays",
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
}
