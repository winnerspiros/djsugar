//! A hardware synth's knobs: the MIDI controllers a channel sends it, by the names the MIDI standard gives them.

use std::sync::LazyLock;

use djsugar_studio::param::{Desc, desc};

use super::MidiOut;

/// Controllers a synth can be sent; those past them tell it to stop.
pub const CONTROLS: u8 = 120;

/// The controllers the standard names, and where each starts.
const NAMED: [(u8, &str, u8); 38] = [
    (0, "Bank", 0),
    (1, "Mod wheel", 0),
    (2, "Breath", 0),
    (4, "Foot", 0),
    (5, "Glide time", 0),
    (7, "Volume", 100),
    (8, "Balance", 64),
    (10, "Pan", 64),
    (11, "Expression", 127),
    (12, "Effect 1", 0),
    (13, "Effect 2", 0),
    (16, "General 1", 0),
    (17, "General 2", 0),
    (18, "General 3", 0),
    (19, "General 4", 0),
    (64, "Pedal", 0),
    (65, "Glide on", 0),
    (66, "Sostenuto", 0),
    (67, "Soft pedal", 0),
    (68, "Legato", 0),
    (69, "Hold 2", 0),
    (70, "Variation", 64),
    (71, "Resonance", 64),
    (72, "Release", 64),
    (73, "Attack", 64),
    (74, "Cutoff", 64),
    (75, "Decay", 64),
    (76, "Vibrato rate", 64),
    (77, "Vibrato depth", 64),
    (78, "Vibrato delay", 64),
    (79, "Sound 10", 64),
    (80, "General 5", 0),
    (81, "General 6", 0),
    (91, "Reverb", 40),
    (92, "Tremolo", 0),
    (93, "Chorus", 0),
    (94, "Detune", 0),
    (95, "Phaser", 0),
];

/// Controller `n`'s name and values.
pub fn control(n: u8) -> Desc {
    static NAMES: LazyLock<Vec<(String, u8)>> = LazyLock::new(|| {
        let one = |n: u8| match NAMED.iter().find(|x| x.0 == n) {
            Some((_, name, start)) => ((*name).to_owned(), *start),
            None => (format!("CC {n}"), 0),
        };
        (0..CONTROLS).map(one).collect()
    });
    let (name, start) = &NAMES[usize::from(n.min(CONTROLS - 1))];
    desc(name, 0.0, 127.0, f32::from(*start))
}

/// The knobs a new channel for a synth starts with.
const FIRST: [u8; 8] = [74, 71, 73, 75, 72, 1, 91, 93];

impl MidiOut {
    /// A synth on `port`, left sounding as it does: none of its knobs is sent until it is turned.
    pub fn on(port: &str) -> MidiOut {
        MidiOut { port: port.to_owned(), controls: FIRST.map(|n| (n, None)).to_vec(), ..MidiOut::default() }
    }

    /// Where controller `n` stands, if it is one of its knobs: where it was turned to, or where such start.
    pub fn value(&self, n: u8) -> Option<f32> {
        let (_, v) = self.controls.iter().find(|c| c.0 == n)?;
        Some(v.unwrap_or(control(n).default))
    }

    /// Turns controller `n` to `v`: between two steps too, so many small turns come to a large one.
    pub fn turn(&mut self, n: u8, v: f32) {
        if let Some(c) = self.controls.iter_mut().find(|c| c.0 == n) {
            c.1 = Some(v.clamp(0.0, 127.0));
        }
    }

    /// Puts controller `n` among its knobs, in order, or takes it away.
    pub fn toggle(&mut self, n: u8) {
        match self.controls.iter().position(|c| c.0 == n) {
            Some(i) => drop(self.controls.remove(i)),
            None if n < CONTROLS => self.controls.push((n, None)),
            None => {}
        }
    }

    /// Whether both have the same knobs, wherever they stand.
    pub fn same_knobs(&self, other: &MidiOut) -> bool {
        self.controls.iter().map(|c| c.0).eq(other.controls.iter().map(|c| c.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_synths_knobs_say_nothing_until_turned() {
        let mut m = MidiOut::on("Synth");
        assert!(m.controls.iter().all(|c| c.1.is_none()));
        assert_eq!((control(74).name, control(3).name, control(200).name), ("Cutoff", "CC 3", "CC 119"));
        assert_eq!((m.value(74), m.value(3)), (Some(64.0), None));
        m.turn(74, 99.6);
        m.toggle(3);
        m.turn(3, 400.0);
        assert_eq!((m.value(74), m.value(3)), (Some(99.6), Some(127.0)));
        assert!(!m.same_knobs(&MidiOut::on("Synth")));
        m.toggle(3);
        assert!(m.same_knobs(&MidiOut::on("Other")));
    }
}
