//! Stage lighting: DMX512 frames sent over Art-Net, sACN or USB interfaces, fixture
//! definitions read from open libraries, a patch of fixtures and a show driven by the music.
//! `home` drives everyday lamps and the phone's torch from the same show.

pub mod artnet;
pub mod builder;
pub mod cues;
pub mod fixture;
pub mod fx;
pub mod gdtf;
pub mod home;
pub mod laser;
pub mod merge;
pub mod midi;
pub mod midimap;
pub mod ofl;
pub mod osc;
pub mod output;
pub mod patch;
pub mod pixel;
pub mod place;
pub mod programmer;
pub mod rdm;
pub mod sacn;
pub mod script;
pub mod show;
pub mod special;
pub mod stage;
pub mod usb;
mod zip;

/// Channels in one DMX512 universe.
pub const SLOTS: usize = 512;

/// One universe of channel levels, slot 1 at index 0.
pub type Frame = [u8; SLOTS];
