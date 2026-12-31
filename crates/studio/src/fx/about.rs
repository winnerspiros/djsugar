//! What each effect is for, in a sentence: for the picker, a hint, or a search.

use super::EffectKind;

impl EffectKind {
    /// One sentence on what the effect does to a sound; empty for a plugin, which says that itself.
    pub fn about(&self) -> &'static str {
        use EffectKind as K;
        match self {
            K::Distortion => "Overdrive: a soft or hard clip, folding or steps, with a tone knob.",
            K::Filter => "A low, high or band pass that a slow wave, the level or a sidechain can move.",
            K::Delay => "Echoes in time with the song, from side to side if asked, that can duck under the sound.",
            K::Reverb => "A room, from a booth to a cathedral.",
            K::Chorus => "Copies that drift in pitch, for width and shimmer; or a true vibrato.",
            K::Compressor => "Evens out loud and quiet; with a sidechain one sound ducks under another.",
            K::Phaser => "Sweeping notches, two to twelve of them, free or in time.",
            K::Flanger => "A jet's sweep, from a very short echo that moves.",
            K::Gate => "Shuts out what is quieter than a threshold: the noise between the hits.",
            K::Limiter => "Nothing gets over the ceiling; it looks ahead, so it need not distort.",
            K::Clipper => "Shaves the peaks off for loudness, hard or soft.",
            K::Width => "Wider or narrower, with the bass kept in the centre.",
            K::Transient => "More or less attack and sustain on every hit.",
            K::Eq => "A low cut, two shelves and two bells.",
            K::Duck => "Turns the sound down while the sidechain plays: the bass that pumps with the kick.",
            K::ParamEq => "Seven bands of any shape, for both sides, one side, the middle or the sides.",
            K::Multiband => "Three compressors: one for the lows, one for the middle, one for the highs.",
            K::DeEss => "Turns the hiss of an S down.",
            K::Air => "Adds a sparkle on top that was not there.",
            K::Bass => "More bass: louder lows, a note an octave under, and overtones small speakers can play.",
            K::Crush => "Fewer bits and a lower rate: old samplers and video games.",
            K::Tape => "A tape machine: soft saturation, wow, flutter, age and hiss.",
            K::Amp => "A guitar or bass amplifier with its speaker.",
            K::Shaper => "A distortion whose curve you draw yourself.",
            K::Plate => "A steel plate's reverb: thick from the first moment, and bright.",
            K::Shimmer => "A hall whose tail climbs, an octave at a time.",
            K::Taps => "Up to eight echoes, each with its own time, level and side.",
            K::Bands => "An echo of its own for the lows, the middle and the highs.",
            K::Tremolo => "The level, or the side the sound is on, moved by a slow wave in time.",
            K::Rotary => "A speaker that turns, slowly or fast.",
            K::StepGate => "Sixteen steps that gate the sound, or move a filter, in time.",
            K::Beat => "Stutter, reverse, tape stop, half speed and scratch, by the beat.",
            K::PitchShift => "Any sound higher or lower, with a second one beside it for harmonies.",
            K::Tune => "Brings a voice onto the notes of a key, gently or hard.",
            K::FreqShift => "Moves every frequency by as many Hz: metal, and echoes that climb for ever.",
            K::Tuner => "Shows the note played.",
            K::Vocoder => "A voice speaks through a chord: the robot voice.",
            K::Vowel => "A filter that says A, E, I, O and U.",
            K::Resonator => "Strings that ring along with the sound, tuned to a chord.",
            K::Stereo => "Swaps, flips, delays or turns the sides; widens a mono sound; takes an offset out.",
            K::Space => "A real space, or any recording, played through as a reverb.",
            K::Graphic => "Ten sliders, an octave apart.",
            K::LiveEq => "An equalizer whose bands act only when the sound gets loud there.",
            K::LinearEq => "EQ 7 with no shift of phase, for a master.",
            K::Hush => "Learns a steady noise and takes it away while the music plays.",
            K::Loud => "Louder and fuller, with one knob.",
            K::Replay => "Each step of a loop played from an earlier one: a beat cut up and put together anew.",
            K::Grain => "The sound just heard comes back as a cloud of grains; Freeze holds it.",
            K::Smear => "Turns a hit into a chirp, with every frequency left as loud as it was.",
            K::Imager => "Width for the lows, the middle and the highs apart.",
            K::Heat => "Saturation for the lows, the middle and the highs apart.",
            K::Double => "Copies beside a take, as if it had been played twice.",
            K::Strip => "A mixing desk's channel: gate, EQ, compressor and drive on one page.",
            K::Vinyl => "A record: crackle, dust, hum, warp and the narrow sound of an old pressing.",
            K::Blur => "Every frequency rings on after it was played; Freeze holds it for good.",
            K::Rig => "A guitar's whole chain: gate, compressor, amp, chorus, echo and room.",
            K::Pump => "The pumping of a kick on the sidechain, without the kick.",
            K::Rider => "Rides a voice's level so that every word is as loud.",
            K::Tilt => "One knob of tone: brighter or darker.",
            K::Formant => "A smaller or a larger voice, on the same notes.",
            K::Dehum => "Takes mains hum and its overtones out.",
            K::Tame => "Finds what rings in a sound and turns only that down.",
            K::Carve => "Makes room for the sidechain's sound, only at the frequencies it uses.",
            K::Opto => "A leveler of two knobs, with a gentle grip and a release that remembers.",
            K::Harmony => "Up to two voices that sing along in key.",
            K::Looper => "A looper pedal: catch a few beats, let them go round, lay more over them.",
            K::Sweep => "The DJ's filter on one knob.",
            K::Rise => "A build-up on one knob.",
            K::Voice => "A recorded voice made ready: cleaned, levelled, brightened, doubled, in a room.",
            K::Drums => "A drum bus: punch, glue, dirt, tone, clip and room, a knob each.",
            K::Master => "A finished sound for the whole mix: smoothed, toned, widened and made loud.",
            K::Lows => "A bass line or an 808 made to hold the song up on any speaker.",
            K::Lush => "A lead or a pad made wide and deep.",
            K::Sift => "Tells hits from notes: turn the drums of a loop down, or keep only them.",
            K::Throw => "Throws a word or a hit into an echo that rings on.",
            K::Backwards => "Each beat of the sound turned round and played after itself.",
            K::Warp => "Two curves drawn over a few beats: how loud the sound is, and how far back it is heard.",
            _ => "",
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::fx::EffectKind;

    #[test]
    fn the_effects_say_what_they_are_for_in_one_short_sentence() {
        let said: Vec<&str> = EffectKind::ALL.iter().map(EffectKind::about).filter(|s| !s.is_empty()).collect();
        // One that joins the list without a sentence shows nothing; all of these have theirs.
        assert!(said.len() >= 76, "{}", said.len());
        for s in &said {
            let first = s.chars().next().unwrap();
            assert!(first.is_uppercase() && s.ends_with('.') && s.len() <= 96, "{s}");
        }
        let mut sorted = said.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), said.len(), "no two say the same");
    }
}
