//! What each of the piano roll's tools does, in a line, for the hint bar, with the key that opens it.

use super::super::pianoroll_tools::Tool;

/// What `t` does, and its key.
pub fn tool_hint(t: Tool) -> (&'static str, &'static str) {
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
    use super::super::{Pr, keys_of};
    use super::*;

    #[test]
    fn every_tool_says_what_it_does_and_names_its_real_key() {
        for t in Tool::ALL {
            let (says, key) = tool_hint(t);
            assert!(says.len() > 8 && says.len() < 90 && !says.ends_with('.'), "{t:?}: {says}");
            // The hint bar writes a key's parts with a space between, the roll's lists with a plus.
            let real = keys_of(Pr::Tool(t)).map(|k| k.replace('+', " "));
            assert_eq!(real.as_deref(), Some(key), "{t:?} is said to be on {key}");
        }
    }
}
