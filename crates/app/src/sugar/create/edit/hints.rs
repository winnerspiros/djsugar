//! What each of the editor's controls does, in a line, and the keys that do the same.

use super::{Act, Ed};

/// The editor's column in the list of keys.
pub const KEYS: &[(&str, &str)] = &[
    ("Ctrl X, C, V", "Cut, copy, paste"),
    ("Ctrl Shift V", "Mix in"),
    ("Ctrl T", "Keep only the part"),
    ("Ctrl A", "Pick all"),
    ("Ctrl G", "The last work again"),
    ("Ctrl S", "Keep"),
    ("Shift Delete", "Silence the part"),
    ("Ctrl Left, Right", "Marker to marker"),
    ("M, N", "Marker, region"),
    ("F", "List of markers"),
    ("S, B", "Spectrum, brush"),
    ("Z", "Zoom to the part"),
    ("L, R", "Loop, record"),
    ("1 to 8", "The tabs"),
];

/// What `t` does, in a line, and the key that does it too.
pub fn hint(t: Ed) -> (&'static str, &'static str) {
    match t {
        Ed::Channel | Ed::Clip | Ed::Picked | Ed::Bounce(_) => ("Opens it in the audio editor", ""),
        Ed::Play => ("Plays what is picked, or on from the cursor", "Space"),
        Ed::Loop => ("Goes round what is picked", "L"),
        Ed::Rec => ("Records in at the cursor", "R"),
        Ed::Spectrum => ("The wave, its spectrum, or both", "S"),
        Ed::Snap => ("What a cut goes to: nothing, a zero crossing, a beat or a marker", ""),
        Ed::Zoom => ("What is picked over the whole width, or all of it", "Z"),
        Ed::Wave => ("Drag to pick a part; double tap picks a slice; two fingers zoom", ""),
        Ed::Scrub => ("Drag to hear it under your hand; pull a flag to move its marker", ""),
        Ed::Kind(_) => ("What the sound is: each kind is stretched in its own way", ""),
        Ed::Vowels => ("A voice keeps its size when its pitch moves", ""),
        Ed::Draw(_) => ("Tap to put points over the sound; tap one again to take it away", ""),
        Ed::Try(_) => ("Plays what would come out, and changes nothing", ""),
        Ed::Rest(_) => ("Plays only what would be taken out", ""),
        Ed::Learn => ("Pick a part with only the noise in it first", ""),
        Ed::Changing => ("For wind, traffic or a fan: the noise is followed as it changes", ""),
        Ed::Brush(false) => ("Drag a box over the spectrum", ""),
        Ed::Brush(true) => ("Paint over what you want to change in the spectrum", "B"),
        Ed::Overtones => ("Takes the note's overtones along with it", ""),
        Ed::Scale(_) => ("How the pitches stand: every octave alike, as the ear hears, or every Hertz alike", ""),
        Ed::Mark => ("Puts a marker at the cursor, or takes the one there away", "M"),
        Ed::Region => ("Names what is picked, or every slice", "N"),
        Ed::Flags => ("Every marker and region by name", "F"),
        Ed::Beats => ("Cuts on each beat heard", ""),
        Ed::Hits => ("Cuts where something is struck; Sense for more or fewer", ""),
        Ed::Notes => ("Cuts where a tune's notes change", ""),
        Ed::Pauses => ("Cuts where the sound comes back after a silence", ""),
        Ed::Grid => ("Cuts at even steps of the song's tempo", ""),
        Ed::Even => ("Cuts into so many parts of one length", ""),
        Ed::Pull => ("Pull a flag and the sound under it comes along", ""),
        Ed::Each => ("What you do next is done to each slice by itself", ""),
        Ed::Keys => ("Each slice on a key of its own, with the notes that play them back", ""),
        Ed::Channels => ("Each slice a channel, with the steps that play them back", ""),
        Ed::Clips => ("Each slice a clip on the song", ""),
        Ed::Files => ("Each region or slice a file in the library", ""),
        Ed::Keep => ("Puts it back where it came from", "Ctrl S"),
        Ed::Again => ("The last work once more, on what is picked now", "Ctrl G"),
        Ed::Do(a) => (work(a), ""),
        _ => ("", ""),
    }
}

fn work(a: Act) -> &'static str {
    match a {
        Act::Stretch => "Gives it the length and pitch set here",
        Act::FitTempo => "Brings its beat to the song's tempo",
        Act::FitBeats => "Makes it last whole beats of the song",
        Act::FitKey => "Brings it to the song's key",
        Act::Speed => "Faster and higher together, as a tape is",
        Act::Denoise => "Lowers the noise and leaves the sound",
        Act::Declick => "Takes out clicks and draws what was under them",
        Act::Decrackle => "Takes the crackle out of an old record",
        Act::Declip => "Draws tops that were cut flat on past the cut",
        Act::Dehum => "Finds the hum of the mains and its overtones, and takes them out",
        Act::Depop => "Takes the thump of breath from under a voice",
        Act::Deroom => "Lowers the ring of the room it was recorded in",
        Act::Redraw => "Draws a damaged spot anew from the sound beside it",
        Act::Close => "Makes long silences short",
        Act::Erase => "Takes what is picked out of the sound",
        Act::Isolate => "Keeps only what is picked",
        Act::Blend => "Brings what is picked down to the sound just before and after it",
        Act::BoxGain => "Makes what is picked louder or quieter",
        Act::Tighten => "Brings every slice to the song's steps",
        Act::Shuffle => "Deals the slices out in a new order",
        Act::Round => "Leads the loop's end into its start",
        _ => "",
    }
}
