//! What each control of the pads does, in the line at a desktop's foot, and the key that does it too.

use super::{Menu, Pd};

pub fn hint(t: Pd) -> (&'static str, &'static str) {
    let say = match t {
        Pd::Hit(_) => {
            return (
                "Plays the pad, harder the higher up; drop a sound here to put it on",
                "Z to V, A to F, Q to R, 1 to 4",
            );
        }
        Pd::Bank(_) => "Sixteen more pads",
        Pd::Page(_) => "What of the pads is shown here",
        Pd::Dial(_) => "Drag to turn, with Shift finely; double tap to put back",
        Pd::Reverse => "Plays the pad backwards",
        Pd::Held => "Plays only while the pad is held, instead of to its end",
        Pd::Mute => "Silences the pad",
        Pd::Solo => "Hears the pad alone",
        Pd::Scope => "Whether the knobs turn this pad, its bank or all of them",
        Pd::Part(_) => "Its level over time, its filter, or what moves its pitch and tone",
        Pd::Curve => "Pull a corner: how it rises, holds, falls and ends",
        Pd::Response => "Drag across for where the filter cuts, up for its resonance",
        Pd::Levels => "All sixteen pads play the chosen one, from soft to hard",
        Pd::Wave => "Pull a cut or an end; two fingers or the wheel look closer",
        Pd::Order => "Which layer plays: by touch, all at once, in turn or at random",
        Pd::Layer(_) => "Opens the layer",
        Pd::AddPicked => "Puts the sound picked in the browser over the pad's others",
        Pd::Turned => "Plays this layer backwards",
        Pd::RemoveLayer => "Takes the layer off the pad",
        Pd::Chop | Pd::ChopOpen => "Cuts the sound at its hits, a slice on each pad",
        Pd::ChopHere => "Cuts the picked sound across the pads that are free",
        Pd::CutHere => "Cuts the chosen slice in two, at the hit inside it",
        Pd::Join => "Joins the slice to the one before",
        Pd::Fit => "Stretches the slices to the song's tempo",
        Pd::Zoom => "Looks closely at the chosen slice, or at the whole loop again",
        Pd::Step(_) | Pd::Cell(..) => "Tap for a hit; drag along to paint, up or down for how loud",
        Pd::Row(_) => "Chooses the pad; drag for the rows below",
        Pd::StepPage => "The next bar of the pattern",
        Pd::Kit(_) => "Puts this kit on the pads; keys, strips and notes stay",
        Pd::Rename => "Type a name for the pad",
        Pd::KeepKit => "Keeps the pads as a kit of your own",
        Pd::EmptyKit => "Takes everything off the pads",
        Pd::File(_) | Pd::Preset(_) => "Plays it on this channel",
        Pd::Keys => "Touch to play: across for the key, up for how hard",
        Pd::Pick(_) | Pd::Shut => "",
        Pd::Menu(m) => match m {
            Menu::Edit => "Swaps, copies, colours or empties the pad, or gives it a channel",
            Menu::Choke => "Pads of a group cut each other off, as hats do",
            Menu::Strip => "The mixer strip this pad goes to",
            Menu::Key => "The key that plays the pad: pick it, or play it",
            Menu::Colour => "The pad's colour",
            Menu::Add => "Puts a drum over the pad's other layers",
            Menu::Change => "Another drum in this layer's place",
            Menu::Filter => "What the filter lets through",
            Menu::Hits => "How many of the loop's hits are cuts",
            Menu::Slice => "Cuts by bars or beats, evenly, or at the file's markers",
            Menu::Tempo => "The loop's own tempo, or how many bars it lasts",
            Menu::Notes => "Writes the slices into the pattern, in their order or another",
            Menu::Fill => "Fills, moves or clears the pad's steps",
            Menu::Beat => "A ready beat on the kick, snare, hat and clap",
            Menu::Roll => "How fast a held pad strikes again and again",
        },
    };
    (say, "")
}
