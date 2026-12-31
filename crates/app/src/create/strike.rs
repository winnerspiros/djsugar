//! What a key played live sets off: the channel's own sound and those of the channels layered under it, each moved
//! by its root key and pitch, as its written notes are. Its chord, arpeggio and echoes are the engine's to make.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use super::rack::Layering;
use super::{Project, play};

/// One note told to the engine.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strike {
    pub channel: u16,
    pub track: u16,
    pub key: u8,
    pub velocity: f32,
    /// Semitones off its key.
    pub bend: f32,
}

/// A channel a key reaches.
#[derive(Clone, Debug, PartialEq)]
struct Reach {
    channel: u16,
    track: u16,
    /// The lowest and the highest key it answers to.
    keys: (u8, u8),
    moved: (i8, f32),
    /// Its place among the layers, if it is one.
    layer: Option<usize>,
}

/// All the channels the keys of one reach.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reaches {
    all: Vec<Reach>,
    layering: Layering,
    layers: usize,
}

impl Reaches {
    /// What the keys of channel `c` of `p` reach, by the engine's `tracks`.
    pub fn of(p: &Project, c: usize, tracks: &[Option<u16>]) -> Reaches {
        let Some(ch) = p.channels.get(c) else { return Reaches::default() };
        let own = ch.sounds().then_some((c, None));
        let under = ch.layers.iter().enumerate().filter(|(_, l)| **l != c).map(|(i, &l)| (l, Some(i)));
        let reach = |(n, layer): (usize, Option<usize>)| {
            let (to, track) = (p.channels.get(n)?, tracks.get(n).copied().flatten()?);
            Some(Reach { channel: n as u16, track, keys: to.play.keys, moved: play::moved(p, n, to.pitched()), layer })
        };
        Reaches {
            all: own.into_iter().chain(under).filter_map(reach).collect(),
            layering: ch.play.layering,
            layers: ch.layers.len(),
        }
    }

    /// The notes `key` struck at `velocity` sets off, the `turn`th struck.
    pub fn strikes(&self, key: u8, velocity: f32, turn: u64) -> Vec<Strike> {
        let luck = play::shuffled(turn, u64::from(key));
        let mut out = Vec::new();
        for r in self.all.iter().filter(|r| (r.keys.0..=r.keys.1).contains(&key)) {
            let share = r.layer.map_or(1.0, |i| self.layering.share((i, self.layers), velocity, turn, luck));
            if share > 0.0 {
                out.push(Strike {
                    channel: r.channel,
                    track: r.track,
                    key: key.saturating_add_signed(r.moved.0).min(127),
                    velocity: velocity * share,
                    bend: r.moved.1,
                });
            }
        }
        out
    }
}

/// The keys held and what each set off, to let go of just that.
#[derive(Debug, Default)]
pub struct Held {
    /// By the channel played, or the pads, and the key.
    keys: HashMap<(u16, u8), Vec<Strike>>,
}

impl Held {
    /// `key` of `on` goes down and sets off `strikes`; `put` is told of each.
    pub fn down(&mut self, on: (u16, u8), strikes: Vec<Strike>, mut put: impl FnMut(&Strike)) {
        strikes.iter().for_each(&mut put);
        self.keys.insert(on, strikes);
    }

    /// `key` of `on` comes up; `put` is told of each note no other key still holds.
    pub fn up(&mut self, on: (u16, u8), mut put: impl FnMut(&Strike)) {
        let Some(gone) = self.keys.remove(&on) else { return };
        let held = |s: &Strike| self.keys.values().flatten().any(|h| (h.track, h.key) == (s.track, s.key));
        gone.iter().filter(|s| !held(s)).for_each(&mut put);
    }

    /// The key held that sounds `key` on `track`.
    pub fn of(&self, track: u16, key: u8) -> Option<(u16, u8)> {
        let sounds = |v: &Vec<Strike>| v.iter().any(|s| (s.track, s.key) == (track, key));
        self.keys.iter().find(|(_, v)| sounds(v)).map(|(on, _)| *on)
    }

    /// What `key` of `on` sounds.
    pub fn sounding(&self, on: (u16, u8)) -> &[Strike] {
        self.keys.get(&on).map_or(&[], Vec::as_slice)
    }
}

/// Counts the notes struck, so that layers take turns.
#[derive(Debug, Default)]
pub struct Turns(AtomicU64);

impl Turns {
    pub fn next(&self) -> u64 {
        self.0.fetch_add(1, Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::create::{Play, Sound};

    fn song() -> (Project, Vec<Option<u16>>) {
        let mut p = Project::default();
        for c in 3..5 {
            p.set_sound(c, Sound::Preset(0));
        }
        let tracks = (0..p.channels.len()).map(|c| Some(c as u16 + 10)).collect();
        (p, tracks)
    }

    fn keys(p: &Project, c: usize, tracks: &[Option<u16>], key: u8, vel: f32, turn: u64) -> Vec<(u16, u8)> {
        Reaches::of(p, c, tracks).strikes(key, vel, turn).iter().map(|s| (s.channel, s.key)).collect()
    }

    #[test]
    fn a_key_reaches_the_layers_by_their_ranges_and_as_the_layering_says() {
        let (mut p, t) = song();
        p.channels[4].layers = vec![3, 2];
        assert_eq!(keys(&p, 4, &t, 60, 0.8, 0), [(4, 60), (3, 60), (2, 60)]);
        p.channels[4].play.own = false;
        p.channels[3].play.keys = (0, 59);
        assert_eq!(keys(&p, 4, &t, 60, 0.8, 0), [(2, 60)], "split: the third is for the keys below");
        p.channels[3].play.keys = (0, 127);
        p.channels[4].play.layering = Layering::Turns;
        assert_eq!([0, 1, 2].map(|n| keys(&p, 4, &t, 60, 0.8, n)[0].0), [3, 2, 3]);
        p.channels[4].play.layering = Layering::Touch;
        assert_eq!(keys(&p, 4, &t, 60, 1.0, 0), [(2, 60)], "struck hard, the last alone");
        let between = Reaches::of(&p, 4, &t).strikes(60, 0.5, 0);
        let power: f32 = between.iter().map(|s| (s.velocity / 0.5).powi(2)).sum();
        assert!(between.len() == 2 && (power - 1.0).abs() < 1e-3, "between, both as loud as one");
        // With no layers left, a channel plays itself.
        p.channels[4].layers.clear();
        assert_eq!(keys(&p, 4, &t, 60, 1.0, 0), [(4, 60)]);
    }

    #[test]
    fn a_key_is_moved_by_root_and_pitch_and_its_chord_is_the_written_keys() {
        let (mut p, t) = song();
        let play = &mut p.channels[4].play;
        (play.root, play.chord) = (48, Play::CHORDS.iter().position(|c| c.0 == "Major").unwrap() as u8);
        p.channels[4].pitch = 0.5;
        let got = Reaches::of(&p, 4, &t).strikes(60, 1.0, 0);
        // Half a semitone up is a key up and half down again.
        assert_eq!(got.iter().map(|s| (s.key, s.bend)).collect::<Vec<_>>(), [(73, -0.5)]);
        // A chord of the song's scale is that of the key played, not of the one it is moved to.
        let in_key = Play::CHORDS.len() as u8 - 1;
        let play = &mut p.channels[4].play;
        (play.root, play.chord) = (55, in_key);
        p.channels[4].pitch = 0.0;
        (p.root, p.scale) = (0, 1);
        let (moved, plain) = (play::live_figure(&p, 4), p.channels[4].play.figure((0, 1), 0.0, true));
        assert_eq!(moved.chord.on[(62 + 5) % 12], plain.chord.on[62 % 12]);
    }

    #[test]
    fn a_key_let_go_leaves_the_notes_another_still_holds() {
        let s = |key| Strike { channel: 0, track: 0, key, velocity: 1.0, bend: 0.0 };
        let (mut h, mut off) = (Held::default(), Vec::new());
        h.down((0, 60), vec![s(60), s(64)], |_| {});
        h.down((0, 64), vec![s(64), s(67)], |_| {});
        assert_eq!(h.sounding((0, 60)).len(), 2);
        h.up((0, 60), |s| off.push(s.key));
        assert_eq!(off, [60]);
        h.up((0, 64), |s| off.push(s.key));
        assert_eq!(off, [60, 64, 67]);
        h.up((0, 64), |_| panic!("already up"));
    }
}
