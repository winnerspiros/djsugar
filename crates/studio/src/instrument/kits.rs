//! Drum kits ready to play: sixteen pads on the General MIDI drum keys, so a beat written for one plays on every
//! other, their sounds made from the designed drums.

use super::kit::{BANK, Kit, Pad, Source};
use super::presets::PRESETS;
use crate::sample::Sample;

/// A pad of a ready kit: which preset, decibels, semitones, and where its tone stands.
type Hit = (&'static str, f32, f32, f32);

/// What each pad of a bank is for, from C1 up.
pub const PLACES: [&str; BANK] = [
    "Kick",
    "Rim",
    "Snare",
    "Clap",
    "Snare 2",
    "Floor tom",
    "Closed hat",
    "Low tom",
    "Pedal hat",
    "Mid tom",
    "Open hat",
    "High tom",
    "Top tom",
    "Crash",
    "Percussion",
    "Ride",
];
/// The hats, which cut each other off.
const HATS: [usize; 3] = [6, 8, 10];

const KITS: [(&str, [Hit; BANK]); 8] = [
    (
        "808",
        [
            ("Kick 808", 0.0, 0.0, 0.0),
            ("Rim shot", -2.0, 2.0, 0.0),
            ("Snare 808", 0.0, 0.0, 0.0),
            ("Clap 909", -1.0, -1.0, 0.0),
            ("Snare 808", -1.0, 4.0, 0.0),
            ("Conga", 0.0, -14.0, 0.0),
            ("Hat closed", 0.0, 0.0, 0.0),
            ("Conga", 0.0, -9.0, 0.0),
            ("Hat closed", -3.0, -3.0, 0.0),
            ("Conga", 0.0, -4.0, 0.0),
            ("Hat open", 0.0, 0.0, 0.0),
            ("Conga", 0.0, 1.0, 0.0),
            ("Conga", 0.0, 6.0, 0.0),
            ("Crash", -2.0, -4.0, 0.0),
            ("Cowbell", 0.0, 0.0, 0.0),
            ("Ride", 0.0, 0.0, 0.0),
        ],
    ),
    (
        "909",
        [
            ("Kick 909", 0.0, 0.0, 0.0),
            ("Rim shot", 0.0, 0.0, 0.0),
            ("Snare 909", 0.0, 0.0, 0.0),
            ("Clap 909", 0.0, 0.0, 0.0),
            ("Snare 909", -1.0, 3.0, 0.1),
            ("Tom low", 0.0, -5.0, 0.0),
            ("Hat closed", 1.0, 2.0, 0.0),
            ("Tom low", 0.0, 0.0, 0.0),
            ("Hat closed", -2.0, 0.0, 0.0),
            ("Tom high", 0.0, -2.0, 0.0),
            ("Hat open", 1.0, 2.0, 0.0),
            ("Tom high", 0.0, 2.0, 0.0),
            ("Tom high", 0.0, 6.0, 0.0),
            ("Crash", 0.0, 0.0, 0.0),
            ("Shaker", 0.0, 0.0, 0.0),
            ("Ride", 0.0, 2.0, 0.0),
        ],
    ),
    (
        "House",
        [
            ("Kick house", 0.0, 0.0, 0.0),
            ("Rim shot", -1.0, 3.0, 0.0),
            ("Snare tight", -1.0, 0.0, 0.0),
            ("Clap 909", 0.0, 1.0, 0.0),
            ("Clap tight", -2.0, 2.0, 0.0),
            ("Tom low", -1.0, -3.0, 0.0),
            ("Hat noise", 1.0, 0.0, 0.0),
            ("Tom low", -1.0, 2.0, 0.0),
            ("Shaker", 0.0, 0.0, 0.0),
            ("Tom high", -1.0, 0.0, 0.0),
            ("Hat open", 0.0, 1.0, 0.15),
            ("Tom high", -1.0, 4.0, 0.0),
            ("Conga", 0.0, 3.0, 0.0),
            ("Crash", -1.0, 2.0, 0.0),
            ("Conga", 0.0, 0.0, 0.0),
            ("Ride", 0.0, 0.0, 0.1),
        ],
    ),
    (
        "Trap",
        [
            ("Kick 808", 1.0, -2.0, 0.0),
            ("Rim shot", 0.0, 5.0, 0.0),
            ("Snare trap", 0.0, 0.0, 0.0),
            ("Clap tight", 0.0, 0.0, 0.0),
            ("Snap", 0.0, 0.0, 0.0),
            ("Kick sub", 0.0, 0.0, 0.0),
            ("Hat closed", 0.0, 4.0, 0.1),
            ("Tom low", 0.0, -2.0, 0.0),
            ("Tick", 0.0, 0.0, 0.0),
            ("Tom high", 0.0, 0.0, 0.0),
            ("Hat open", -1.0, 4.0, 0.1),
            ("Tom high", 0.0, 5.0, 0.0),
            ("Laser", -2.0, 0.0, 0.0),
            ("Crash", -1.0, 0.0, 0.0),
            ("Blip", -2.0, 0.0, 0.0),
            ("Cowbell", -1.0, 5.0, 0.0),
        ],
    ),
    (
        "Live room",
        [
            ("Kick live", 0.0, 0.0, 0.0),
            ("Rim shot", -1.0, -2.0, 0.0),
            ("Snare 909", -1.0, -2.0, -0.1),
            ("Clap 909", -3.0, 0.0, -0.1),
            ("Snare tight", 0.0, -2.0, 0.0),
            ("Tom low", 0.0, -4.0, 0.0),
            ("Hat closed", -1.0, -2.0, 0.0),
            ("Tom low", 0.0, 0.0, 0.0),
            ("Hat closed", -4.0, -5.0, 0.0),
            ("Tom high", 0.0, -3.0, 0.0),
            ("Hat open", -1.0, -2.0, 0.0),
            ("Tom high", 0.0, 0.0, 0.0),
            ("Tom high", 0.0, 4.0, 0.0),
            ("Crash", 0.0, -2.0, 0.0),
            ("Cowbell", -2.0, -3.0, 0.0),
            ("Ride", 0.0, -2.0, 0.0),
        ],
    ),
    (
        "Hard",
        [
            ("Kick hard", 0.0, 0.0, 0.0),
            ("Rim shot", 1.0, 0.0, 0.0),
            ("Snare trap", 0.0, -3.0, 0.0),
            ("Clap 909", 1.0, -2.0, 0.0),
            ("Snare 909", 0.0, 0.0, 0.1),
            ("Kick hard", -2.0, 5.0, 0.0),
            ("Hat noise", 1.0, 0.0, 0.15),
            ("Tom low", 0.0, -4.0, 0.0),
            ("Hat closed", 0.0, 5.0, 0.0),
            ("Tom low", 0.0, 3.0, 0.0),
            ("Hat open", 1.0, 3.0, 0.1),
            ("Tom high", 0.0, 3.0, 0.0),
            ("Laser", 0.0, -5.0, 0.0),
            ("Crash", 1.0, 3.0, 0.0),
            ("Laser", -1.0, 7.0, 0.0),
            ("Ride", 1.0, 4.0, 0.0),
        ],
    ),
    (
        "Dusty",
        [
            ("Kick live", 0.0, -2.0, -0.35),
            ("Rim shot", -1.0, -4.0, -0.25),
            ("Snare tight", 0.0, -3.0, -0.25),
            ("Snap", 0.0, -2.0, -0.2),
            ("Clap tight", -2.0, -3.0, -0.3),
            ("Tom low", 0.0, -6.0, -0.3),
            ("Hat noise", 0.0, 0.0, -0.15),
            ("Tom low", 0.0, -2.0, -0.3),
            ("Shaker", -1.0, -3.0, -0.2),
            ("Conga", 0.0, -3.0, -0.25),
            ("Hat open", -1.0, -5.0, -0.2),
            ("Conga", 0.0, 0.0, -0.25),
            ("Conga", 0.0, 4.0, -0.25),
            ("Crash", -2.0, -6.0, -0.25),
            ("Tick", 0.0, -5.0, -0.2),
            ("Ride", -1.0, -5.0, -0.2),
        ],
    ),
    (
        "Hands and wood",
        [
            ("Kick sub", 0.0, 2.0, 0.0),
            ("Clave", 0.0, 0.0, 0.0),
            ("Conga", 0.0, 0.0, 0.0),
            ("Clap tight", 0.0, 0.0, 0.0),
            ("Snap", 0.0, 0.0, 0.0),
            ("Conga", 0.0, -9.0, 0.0),
            ("Shaker", 0.0, 0.0, 0.0),
            ("Conga", 0.0, -5.0, 0.0),
            ("Shaker", -3.0, 5.0, 0.0),
            ("Conga", 0.0, 3.0, 0.0),
            ("Hat noise", -2.0, 0.0, 0.0),
            ("Conga", 0.0, 7.0, 0.0),
            ("Clave", -1.0, -7.0, 0.0),
            ("Crash", -4.0, 5.0, 0.2),
            ("Cowbell", 0.0, 0.0, 0.0),
            ("Cowbell", -1.0, 7.0, 0.0),
        ],
    ),
];

/// The ready kits' names, in order.
pub fn names() -> impl ExactSizeIterator<Item = &'static str> {
    KITS.iter().map(|k| k.0)
}

/// Ready kit `n`, each pad named for what it is.
pub fn ready(n: usize) -> Option<Kit> {
    let (_, hits) = KITS.get(n)?;
    let mut kit = Kit::default();
    for (i, (&(what, gain, semis, tone), place)) in hits.iter().zip(PLACES).enumerate() {
        let choke = u8::from(HATS.contains(&i));
        *kit.pad_mut(i) = Pad { gain, semis, tone, choke, ..Pad::of(place, Source::Made(what.to_owned())) };
    }
    Some(kit)
}

/// The longest a made drum rings, in seconds: a crash takes most of it.
const RINGS: usize = 10;

/// One hit of the drum preset called `name` as a sample; none when there is no such preset.
pub fn made(name: &str, rate: f32) -> Option<Sample> {
    let preset = PRESETS.iter().find(|p| p.name == name)?;
    let mut drum = preset.spec().build(&crate::Bank::default(), rate);
    drum.note_on(preset.audition_key(), 1.0);
    let (mut left, mut right) = (Vec::new(), Vec::new());
    while !drum.idle() && left.len() < RINGS * rate as usize {
        let from = left.len();
        left.resize(from + 512, 0.0);
        right.resize(from + 512, 0.0);
        drum.render(&mut left[from..], &mut right[from..]);
    }
    Some(Sample::stereo(rate, left, right))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
    fn every_ready_kit_has_sixteen_pads_that_sound() {
        let mut made_once = std::collections::HashMap::new();
        for (n, name) in names().enumerate() {
            let kit = ready(n).unwrap();
            assert_eq!(kit.pads.iter().filter(|p| !p.layers.is_empty()).count(), BANK, "{name}");
            for p in &kit.pads {
                let Source::Made(of) = &p.layers[0].source else { panic!("a preset") };
                let peak = made_once.entry(of.clone()).or_insert_with(|| {
                    let s = made(of, 48_000.0).unwrap_or_else(|| panic!("{of} is a preset"));
                    assert!(s.len() < RINGS * 48_000, "{of} ends");
                    s.left.iter().fold(0.0f32, |m, v| m.max(v.abs()))
                });
                assert!((0.05..=1.5).contains(peak), "{name}: {of} peaks at {peak}");
            }
            assert_eq!(kit.pads.iter().filter(|p| p.choke == 1).count(), 3);
        }
        assert!(ready(names().len()).is_none() && made("No such drum", 48_000.0).is_none());
    }
}
