//! Names for every knob: a [`ParamId`] says which strip, which part of it and which knob, and packs into a `u32`
//! that MIDI learn mappings and automation lanes keep.

use serde::{Deserialize, Serialize};

/// The part of a strip a parameter belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Slot {
    /// Fader, pan, mute and send levels: see the `STRIP_*` indices.
    Strip,
    /// The track's instrument.
    Source,
    /// The insert effect at this position.
    Insert(u8),
    /// The shape around the track's instrument.
    Shape,
}

pub const STRIP_GAIN: u8 = 0;
pub const STRIP_PAN: u8 = 1;
pub const STRIP_MUTE: u8 = 2;
/// Send `n`'s level is `STRIP_SEND + n`, up to [`STRIP_FX`].
pub const STRIP_SEND: u8 = 3;
/// The strip's inserts as a whole: 1 on, 0 passed by.
pub const STRIP_FX: u8 = 251;
pub const STRIP_SWAP: u8 = 252;
pub const STRIP_FLIP: u8 = 253;
pub const STRIP_TRIM: u8 = 254;
pub const STRIP_WIDTH: u8 = 255;

/// An insert's knobs are its effect's, from 0; these two are the slot's own.
pub const INSERT_ON: u8 = 254;
pub const INSERT_MIX: u8 = 255;

/// Past an instrument's own knobs: semitones every key of it that sounds is moved by, the channel's and the song's.
pub const WHEEL: u8 = 254;
pub const WHEEL_SONG: u8 = 255;

/// A parameter: strip id (a track's or bus's id, 0 for the master), slot, index within the slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ParamId {
    pub strip: u16,
    pub slot: Slot,
    pub index: u8,
}

impl ParamId {
    pub fn new(strip: u16, slot: Slot, index: u8) -> Self {
        Self { strip, slot, index }
    }

    pub fn pack(self) -> u32 {
        let slot = match self.slot {
            Slot::Strip => 0u32,
            Slot::Source => 1,
            Slot::Insert(n) => 2 + u32::from(n.min(252)),
            Slot::Shape => 255,
        };
        (u32::from(self.strip) << 16) | (slot << 8) | u32::from(self.index)
    }

    pub fn unpack(v: u32) -> Self {
        let slot = match (v >> 8) & 0xFF {
            0 => Slot::Strip,
            1 => Slot::Source,
            255 => Slot::Shape,
            n => Slot::Insert((n - 2) as u8),
        };
        Self { strip: (v >> 16) as u16, slot, index: v as u8 }
    }
}

/// What a knob is called and the values it takes, in its own units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Desc {
    pub name: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
}

pub const fn desc(name: &'static str, min: f32, max: f32, default: f32) -> Desc {
    Desc { name, min, max, default }
}

impl Desc {
    /// A 0..1 controller value in this knob's range.
    pub fn from_unit(&self, u: f32) -> f32 {
        self.min + (self.max - self.min) * u.clamp(0.0, 1.0)
    }

    pub fn to_unit(&self, v: f32) -> f32 {
        if self.max > self.min { ((v - self.min) / (self.max - self.min)).clamp(0.0, 1.0) } else { 0.0 }
    }
}

/// A parameter of a project, as [`crate::Project::params`] lists them.
#[derive(Clone, Debug, PartialEq)]
pub struct ParamInfo {
    pub id: ParamId,
    /// The owner (track, bus or effect) and the knob, for the learn list.
    pub label: String,
    pub desc: Desc,
}

/// A strip's own knobs, by index.
pub const STRIP_PARAMS: [(u8, Desc); 8] = [
    (STRIP_GAIN, desc("Volume", -60.0, 6.0, 0.0)),
    (STRIP_PAN, desc("Pan", -1.0, 1.0, 0.0)),
    (STRIP_MUTE, desc("Mute", 0.0, 1.0, 0.0)),
    (STRIP_WIDTH, desc("Width", 0.0, 2.0, 1.0)),
    (STRIP_TRIM, desc("Trim", -24.0, 24.0, 0.0)),
    (STRIP_FLIP, desc("Flip polarity", 0.0, 1.0, 0.0)),
    (STRIP_SWAP, desc("Swap sides", 0.0, 1.0, 0.0)),
    (STRIP_FX, desc("Effects on", 0.0, 1.0, 1.0)),
];
/// A slot's own knobs, by index.
pub const INSERT_PARAMS: [(u8, Desc); 2] =
    [(INSERT_MIX, desc("Mix", 0.0, 1.0, 1.0)), (INSERT_ON, desc("On", 0.0, 1.0, 1.0))];
pub const SEND_PARAM: Desc = desc("Send", -60.0, 6.0, -60.0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_survive_packing() {
        for id in [
            ParamId::new(0, Slot::Strip, STRIP_GAIN),
            ParamId::new(7, Slot::Source, 12),
            ParamId::new(65_535, Slot::Insert(9), 255),
            ParamId::new(3, Slot::Shape, 86),
        ] {
            assert_eq!(ParamId::unpack(id.pack()), id);
        }
    }
}
