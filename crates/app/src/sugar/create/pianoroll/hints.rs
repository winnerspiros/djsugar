//! What each control of the piano roll does, in a line, for the hint bar: said as the pointer comes over it.

use super::super::pianoroll_step::St;
use super::super::pianoroll_tools::{More, Quick, Tool};
use super::{Menu, Mode, Pr};

/// What `t` does and the key that does it too, where one key does on every machine.
pub fn hint(t: Pr) -> (&'static str, &'static str) {
    match t {
        Pr::Grid => (
            "Draw notes, right drag to erase; pull an end for the length, with Shift for all chosen; Alt and the wheel for the level; hold for a box",
            "",
        ),
        Pr::Keys => ("Hear a key; drag to scroll, with Ctrl to zoom", ""),
        Pr::Lane => ("Draw how loud each note is, or what the lane shows", ""),
        Pr::Ruler => ("Tap for the marker, twice to play from it; drag to choose the notes that start there", ""),
        Pr::Overview => ("The whole pattern: drag to the part to see", ""),
        Pr::Seam => ("Drag to give the lane more room, or less", ""),
        Pr::Menu(m) => (menu(m), ""),
        Pr::Mode(m) => mode(m),
        Pr::Modes(m) => (menu(Menu::Mode), mode(m).1),
        Pr::Channel(_) => ("Opens this channel's notes", ""),
        Pr::Snap(_) => ("Notes land on this: a bar down to a sixty-fourth, triplets, or anywhere", ""),
        Pr::Root(_) => ("The song's key starts on this note", ""),
        Pr::Scale(_) => ("The song's scale: its rows are lit", ""),
        Pr::Lock => ("Notes drawn and moved land on the scale", "K"),
        Pr::Chord(_) => ("A touch puts down this whole chord", ""),
        Pr::Voicing(_) => ("How a stamped chord's notes are set out", ""),
        Pr::Offer(_) => ("Puts this chord of the key in at the marker", ""),
        Pr::Next(_) => ("A chord that goes well after the one at the marker", ""),
        Pr::WholeTune => ("Chords, a bass and a melody, each on a channel of its own", ""),
        Pr::Progression(_) => ("Puts in these chords one after another", ""),
        Pr::Feel(_) => ("Shifts and weighs the notes for this feel", ""),
        Pr::Catch => ("Puts in what was last played on the keys, though nothing recorded", ""),
        Pr::Steps => ("Turns the channel's steps into notes", ""),
        Pr::Colour(_) => ("Gives the chosen notes, and new ones, this colour", ""),
        Pr::SameColour => ("Chooses every note of the colour new notes take", ""),
        Pr::Keep => ("Keeps the chosen notes as a phrase for any pattern of any project", ""),
        Pr::KeepMidi => ("Keeps the chosen notes as a MIDI file other programs read", ""),
        Pr::Phrase(_) => ("Puts this phrase in at the marker", ""),
        Pr::Forget => ("A tap then takes away for good, until this is off", ""),
        Pr::Listen => ("Writes a sound down as notes: the channel's sample, or the browser's pick", ""),
        Pr::Quick(q) => quick(q),
        Pr::Tool(tool) => self::tool(tool),
        Pr::Knob(_) => ("Drag or turn the wheel; the notes change as it moves", ""),
        Pr::Reset => ("Puts the tool's knobs back where they start", ""),
        Pr::Another => ("Another idea of the same kind", ""),
        Pr::Done(true) => ("Keeps what the tool did", "Enter"),
        Pr::Done(false) => ("Puts the notes back as they were", "Escape"),
        Pr::Fold(_) => ("Shows every key, the scale's, or only those with notes", ""),
        Pr::Ghosts => ("Shows the other channels' notes behind these", "G"),
        Pr::Names => ("Names the pattern's chords along the ruler", ""),
        Pr::Backdrop => ("Draws the browser's picked sound behind the notes", ""),
        Pr::Follow => ("The view turns the page as the playhead leaves it", ""),
        Pr::Aloud => ("Notes are heard as they are drawn and moved", ""),
        Pr::Typing => ("The computer's letters play notes in at the marker", ""),
        Pr::Replace => ("A take clears the notes it comes to, rather than playing over them", ""),
        Pr::LoopSpan => ("Plays the beats of the chosen notes round and round", "Shift L"),
        Pr::Fit => ("Fits all the notes in view", "F"),
        Pr::LaneKind(_) => ("What the lane under the notes shows and sets", ""),
        Pr::Line => ("A drag in the lane draws a straight line", ""),
        Pr::LaneSize => ("The lane tall, short, or away", ""),
        Pr::Copy => ("Copies the chosen notes, or all", ""),
        Pr::Cut => ("Cuts the chosen notes out, to paste", ""),
        Pr::Paste => ("Puts what was copied in at the marker", ""),
        Pr::Dup => ("Puts the chosen notes again right after themselves", ""),
        Pr::Delete => ("Takes the chosen notes away", "Delete"),
        Pr::All => ("Chooses every note", ""),
        Pr::Invert => ("Chooses the notes that are not chosen", ""),
        Pr::Space(true) => ("Opens a gap as long as the chosen notes, or a bar at the marker", ""),
        Pr::Space(false) => {
            ("Takes out the time the chosen notes take, or a bar at the marker, with every note in it", "")
        }
        Pr::MarkHere => ("Names this place in the pattern, or takes its name away", "M"),
        Pr::Mark(_) => ("A named place: tap to go there, again to name it", "Ctrl Left, Right"),
        Pr::Preset(_) => ("Sets the tool's knobs like this", ""),
        Pr::KeepKnobs => ("Keeps the knobs as they stand, to set them again later", ""),
        Pr::SendTo(_) => ("Sends the chosen notes to this channel", ""),
        Pr::Copying => ("Notes sent to another channel also stay here", ""),
        Pr::FindKey => ("Tells the song's key from its notes, and sets it", ""),
        Pr::Rekey => ("When the key is changed, every channel's notes go with it", ""),
        Pr::Together => ("A drag moves every level by as much, their shape kept", ""),
        Pr::Second => ("Two lanes under the notes, one over the other", ""),
        Pr::Other => ("What the other lane shows and sets", ""),
        Pr::Stretch => ("An end pulled stretches all the chosen notes, their starts too", ""),
        Pr::Zoom(_) => ("That much of the pattern across the view", ""),
        Pr::FromMarker => ("Plays the pattern from the marker", "Shift Space"),
        Pr::Step(t) => match t {
            St::On => ("Notes put in a step at a time, from any keyboard", "Shift T"),
            St::Len(_) => ("How long a step is", ""),
            St::Dot => ("The step half as long again", ""),
            St::Triplet => ("Three steps in the time of two", ""),
            St::Rest => ("A step with nothing in it", "Right"),
            St::Tie => ("The last step lasts one longer", "="),
            St::Back => ("Takes the last step back", "Backspace"),
        },
        // The ground round a list and the list's own say nothing; nor does a button that has no line yet.
        _ => ("", ""),
    }
}

fn menu(m: Menu) -> &'static str {
    match m {
        Menu::Mode => "What a touch does, and what can be done with the chosen notes",
        Menu::Notes => "What can be done with the chosen notes",
        Menu::Channel => "The channel whose notes are open",
        Menu::Snap => "What notes land on",
        Menu::Key => "The song's key and scale",
        Menu::Chord => "Chords: of the key, in a row, or stamped by a touch",
        Menu::Tools => "Everything that changes notes: with knobs, or at once",
        Menu::Ideas => "Chords, melodies and bass lines that fit the song",
        Menu::Phrases => "Phrases kept, to put in anywhere",
        Menu::View => "What is shown, heard and looped",
        Menu::Lane => "What the lane shows, and how it is drawn in",
        Menu::Presets => "Ready-made settings of this tool, and your own",
    }
}

fn mode(m: Mode) -> (&'static str, &'static str) {
    match m {
        Mode::Draw => ("A touch puts a note down; a drag moves it", "P"),
        Mode::Paint => ("A drag lays notes one after another", "B"),
        Mode::Hits => ("A touch puts a drum hit in a cell of the grid, or takes it away; a drag does a row", "N"),
        Mode::Erase => ("A sweep takes away every note it crosses", "D"),
        Mode::Mute => ("A sweep mutes notes, or brings them back", "T"),
        Mode::Slice => ("A line cuts every note it crosses", "C"),
        Mode::Select => ("A drag draws a box round the notes to choose", "E"),
        Mode::Zoom => ("A drag shows that part; a tap comes closer", "Z"),
        Mode::Hear => ("A drag plays the notes it passes", "Y"),
    }
}

fn quick(q: Quick) -> (&'static str, &'static str) {
    match q {
        Quick::Quantize => ("Puts starts and lengths on the snap", ""),
        Quick::Starts => ("Puts only the starts on the snap", "Shift Q"),
        Quick::Legato => ("Draws each note out to the next", ""),
        Quick::Chop => ("Cuts the notes at every snap", ""),
        Quick::Glue => ("Joins notes that touch on a key", ""),
        Quick::Short => ("Makes every note one snap long", "Shift D"),
        Quick::Flip => ("Plays the notes backwards", ""),
        Quick::Double => ("Twice as long and as far apart", ""),
        Quick::Half => ("Half as long and as far apart", ""),
        Quick::Up(1) => ("A semitone up", "Shift Up"),
        Quick::Up(-1) => ("A semitone down", "Shift Down"),
        Quick::Up(by) if by > 0 => ("An octave up", ""),
        Quick::Up(_) => ("An octave down", ""),
        Quick::ToScale => ("Moves the notes onto the song's scale", ""),
        Quick::Mute => ("Mutes the chosen notes, or brings them back", "Alt M"),
        Quick::Carry => ("The chosen notes slide those they are over to their key; with none chosen, new ones do", "S"),
        Quick::Slide => ("The chosen notes glide in from the note before; with none chosen, new ones do", "Shift S"),
        Quick::More(More::InvertUp) => ("Each chord's lowest note goes over its highest", ""),
        Quick::More(More::InvertDown) => ("Each chord's highest note goes under its lowest", ""),
        Quick::More(More::KeyUp) => ("A step up the song's scale", "Alt Up"),
        Quick::More(More::KeyDown) => ("A step down the song's scale", "Alt Down"),
        Quick::More(More::OctaveOver) => ("Every note again an octave higher", ""),
        Quick::More(More::OctaveUnder) => ("Every note again an octave lower", ""),
        Quick::More(More::Tidy) => ("Takes away doubled notes and ends those that run into the next", ""),
        Quick::More(More::Tops) => ("Chooses each chord's highest note: the tune", ""),
        Quick::More(More::Bass) => ("Chooses each chord's lowest note: the bass", ""),
        Quick::More(More::EveryOther) => ("Chooses every other start", ""),
        Quick::More(More::Muted) => ("Chooses the notes that are muted", ""),
        Quick::More(More::Chance) => ("Chooses half of the notes, by chance", ""),
        Quick::More(More::SameKeys) => ("Chooses every note on the keys of the chosen ones: a drum's every hit", ""),
        Quick::More(More::OnBeat) => ("Chooses the notes that start on a beat", ""),
        Quick::More(More::OffBeat) => ("Chooses the notes that start between two beats", ""),
    }
}

fn tool(t: Tool) -> (&'static str, &'static str) {
    match t {
        Tool::Quantize => ("Draws notes to the grid: how far, their ends too, with swing", "Alt Q"),
        Tool::Chop => ("Cuts notes into even pieces, a rhythm, or a fading roll", "Alt U"),
        Tool::Strum => ("Spreads a chord's notes in time, like a hand across strings", "Alt S"),
        Tool::Arp => ("Plays a chord's notes one after another, in an order, over octaves", "Alt A"),
        Tool::Flam => ("Adds quick hits just before or after each note", "Alt F"),
        Tool::Claw => ("Cuts a share out of every so much time, and can close the gaps", "Alt W"),
        Tool::Joins => ("How notes meet: tied, short, or over one another", "Alt L"),
        Tool::Limit => ("Keeps notes between two keys, and can fit them to the scale", "Alt K"),
        Tool::Flip => ("Turns the notes round in time, upside down in key, or both", "Alt Y"),
        Tool::Random => ("Shakes velocity, time, length, pan and pitch by a roll of the dice", "Alt R"),
        Tool::Levels => ("Scales the lane's levels from the first note to the last", "Alt X"),
        Tool::Lfo => ("Draws a wave through the lane's levels", "Alt O"),
        Tool::Riff => ("Makes a riff in the song's key; roll for another", "Alt E"),
        Tool::Props => ("A note's place, length, key and levels as numbers", "Alt P"),
        Tool::Echo => ("Repeats each note later: fading, climbing, from side to side", "Alt D"),
        Tool::Euclid => ("Spreads so many hits evenly over so many steps", "Alt H"),
        Tool::Stretch => ("Draws the notes out in time, or pushes them together", "Alt T"),
        Tool::Harmony => ("Adds a voice a third to an octave away, in the key", "Alt N"),
        Tool::Groove => ("Gives the notes a swing, a shuffle or accents", "Alt G"),
        Tool::Chords => ("Suggests chords that fit what the song plays", "Alt C"),
        Tool::Melody => ("Suggests a melody over the song's chords", "Alt I"),
        Tool::Bass => ("Suggests a bass line under the song's chords", "Alt B"),
        Tool::Voices => ("Adds voices that go with the tune", "Alt V"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{MODES, keys_of};
    use super::*;
    use crate::sugar::create::pianoroll_tools::{CHOOSE, MORE, QUICK};

    #[test]
    fn every_mode_tool_and_command_says_what_it_does_and_names_its_real_key() {
        let mut all: Vec<Pr> = MODES.iter().map(|m| Pr::Mode(m.1)).collect();
        all.extend(Tool::ALL.map(Pr::Tool));
        all.extend(QUICK.iter().map(|q| Pr::Quick(q.1)));
        all.extend(MORE.iter().chain(&CHOOSE).map(|m| Pr::Quick(Quick::More(m.1))));
        all.extend([Pr::Lock, Pr::Ghosts, Pr::LoopSpan, Pr::Fit, Pr::MarkHere, Pr::Delete]);
        for t in all {
            let (says, key) = hint(t);
            assert!(says.len() > 8 && says.len() < 90 && !says.ends_with('.'), "{t:?}: {says}");
            if !key.is_empty() && key != "Delete" {
                assert_eq!(
                    keys_of(t).map(|k| k.replace('+', " ")).as_deref(),
                    Some(key),
                    "{t:?} is said to be on {key}"
                );
            }
        }
        assert_eq!(hint(Pr::Done(true)).1, "Enter");
        assert_eq!(hint(Pr::Away), ("", ""));
    }
}
