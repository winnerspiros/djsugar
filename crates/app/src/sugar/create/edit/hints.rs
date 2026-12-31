//! What each control of the audio editor does, for the line that tells it, and the editor's keys.

use super::{Act, Ed, Pick};

/// What `t` does, in a line, and the key that does it too.
pub fn hint(t: Ed) -> (&'static str, &'static str) {
    match t {
        Ed::Channel | Ed::Clip | Ed::Picked | Ed::Bounce(_) => ("Opens it in the audio editor", ""),
        Ed::Done => ("Leaves the editor; what is not kept is asked about first", ""),
        Ed::Play => ("Plays what is picked, or on from the cursor", "Space"),
        Ed::Loop => ("Plays it round and round", "L"),
        Ed::Rec => ("Records in at the cursor, or over what is picked", "R"),
        Ed::Spectrum => ("The wave, its spectrum, or both", "S"),
        Ed::Snap => ("What an edge goes to: where the sound crosses zero, a beat, a mark, or nothing", ""),
        Ed::Zoom => ("What is picked across the whole width, or all of the sound", "Z"),
        Ed::All => ("Picks all of it", "Ctrl A"),
        Ed::History => ("Every step so far; tap one to go back to it", "Ctrl Z"),
        Ed::Wave => {
            ("Drag to pick, twice for the part between marks; Shift pulls the nearer end; two fingers zoom", "")
        }
        Ed::Scrub => ("Drag to hear the sound under your finger, as a tape by hand", ""),
        Ed::Overview => ("Drag to move along the sound", ""),
        Ed::Cut => ("Takes out what is picked, to be pasted", "Ctrl X"),
        Ed::Copy => ("Copies what is picked, to be pasted here or in another sound", "Ctrl C"),
        Ed::Paste => ("Puts it in at the cursor, or in place of what is picked", "Ctrl V"),
        Ed::Over => ("Puts it over what is there; nothing after it moves", "Ctrl B"),
        Ed::PasteMix => ("Adds it to what sounds there", "Ctrl Shift V"),
        Ed::Repeat => ("Plays what is picked once more after itself; press again for more", "Ctrl D"),
        Ed::Blank => ("Puts in silence as long as what is picked, or a beat of the song", ""),
        Ed::Delete => ("Takes out what is picked and closes up", "Delete"),
        Ed::Crop => ("Keeps only what is picked", "Ctrl T"),
        Ed::Gaps => ("No silence is left longer than the gap beside it", ""),
        Ed::Smooth => ("Cuts and pastes do not click; with a longer time, the two parts blend into one another", ""),
        Ed::Side => ("Work goes to both sides, or only the left or the right", ""),
        Ed::Curve => ("How a fade goes: one bend, or slow at both ends", ""),
        Ed::Turn(_) => ("Drag for the value, with Shift finely; double tap to put it back", ""),
        Ed::Draw(false) => ("Tap points for the volume over the sound; tap one again to take it away", ""),
        Ed::Draw(true) => ("Tap points for left and right over the sound", ""),
        Ed::Each => ("Work goes to each slice by itself", ""),
        Ed::Again => ("The last work once more, on what is picked now", "Ctrl G"),
        Ed::Mark => ("Puts a mark at the cursor, or takes the one there away", "M"),
        Ed::Keep => ("Puts the sound back where it came from", "Ctrl S"),
        Ed::NewChannel => ("A channel that plays what is picked", ""),
        Ed::ToSong => ("What is picked as a clip at the song's cursor", ""),
        Ed::ToFile => ("What is picked as a file in the library", ""),
        Ed::Pick(p) => match p {
            Pick::Half => ("Half as much picked", "["),
            Pick::Double => ("Twice as much picked", "]"),
            Pick::Along(by) if by < 0 => ("Picks as much again before it", ","),
            Pick::Along(_) => ("Picks as much again after it", "."),
            Pick::Part(by) if by < 0 => ("Picks the part between marks before this one", "Shift Tab"),
            Pick::Part(_) => ("Picks the part between marks after this one", "Tab"),
            Pick::Step => ("Picks that much of the song's time from the cursor", ""),
            Pick::Rest => ("Picks from here to the end", ""),
            Pick::Before => ("Picks from the start to here", ""),
        },
        Ed::First => ("Buttons only play their work until this is off: try the values, then put it on", "H"),
        Ed::Try(_) => ("Hears it first; nothing is changed", ""),
        Ed::Do(a) => work(a),
        _ => ("", ""),
    }
}

fn work(a: Act) -> (&'static str, &'static str) {
    let what = match a {
        Act::Gain => "Louder or quieter by the decibels beside it",
        Act::Normalize => "Brings the loudest moment to the peak beside it",
        Act::Loudness => "Brings it to a loudness as streaming services measure it, never clipping",
        Act::FadeIn => "Fades in over what is picked; or pull the round handle over the sound",
        Act::FadeOut => "Fades out over what is picked; or pull the round handle over the sound",
        Act::Reverse => "Plays it backwards",
        Act::Invert => "Turns the wave upside down",
        Act::Centre => "Takes out a DC offset, and follows one that wanders",
        Act::Even => "Brings the quieter side up to the louder",
        Act::Swap => "Left goes right and right goes left",
        Act::Mono => "The same sound on both sides",
        Act::Width => "Narrower under 100%, wider over it",
        Act::Silence => return ("Silences what is picked; nothing moves", "Shift Delete"),
        Act::TrimEnds => "Takes the silence off both ends",
        _ => "",
    };
    (what, "")
}

/// The editor's keys, as the list of keys shows them.
pub const KEYS: &[(&str, &str)] = &[
    ("Ctrl X, C, V", "Cut, copy, paste"),
    ("Ctrl B", "Paste over"),
    ("Ctrl Shift V", "Mix in"),
    ("Ctrl D", "Repeat"),
    ("Ctrl T", "Crop"),
    ("Ctrl G", "The last work again"),
    ("Shift Delete", "Silence"),
    ("Shift arrows", "Pull the pick's end"),
    ("Alt arrows", "By one frame"),
    ("[ and ]", "Halve, double the pick"),
    (", and .", "Back, on by its length"),
    ("Tab", "Next part"),
    ("M", "Mark"),
    ("S, Z", "Spectrum, zoom"),
    ("H", "Hear first"),
    ("Up, Down", "Taller, lower wave"),
];
