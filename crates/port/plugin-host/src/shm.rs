//! The block of memory DJ Sugar and a helper share: a header of atomics, then the input and output audio, one channel after the other. Who may touch what, and when: - DJ Sugar writes the input, the frame count
//! and the transport, then bumps `seq_in`. It only does so while the helper is idle (`seq_out == seq_in`). - The helper reads them after it sees the new `seq_in`, writes the output, then sets `seq_out` to
//! that number. - DJ Sugar reads the output only once `seq_out` has caught up. The release/acquire pairs on the two counters order every other access, so the audio buffers themselves need no locks.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use memmap2::MmapMut;

/// "DJ Sugar P" in ASCII, so a helper can tell it was handed the right file.
pub const MAGIC: u64 = 0x6f70_656e_444a_2050;
/// Bumped whenever the layout below changes.
pub const VERSION: u32 = 7;
/// Two channels: decks and the main mix are stereo.
pub const CHANNELS: usize = 2;
/// Channels going in: the sound, then the sidechain.
const INPUTS: usize = 2 * CHANNELS;
/// Stereo outputs beside the first that a plugin may have (a drum machine's single drums).
pub const EXTRAS: usize = 15;
const OUTPUTS: usize = (1 + EXTRAS) * CHANNELS;
/// Parameters a slot can set without a round trip.
pub const MAX_PARAMS: usize = 32;
/// MIDI events one block can carry (notes for an instrument).
pub const MAX_EVENTS: usize = 128;

/// Shared state, at the start of the mapping.
#[repr(C)]
pub struct Header {
    pub magic: AtomicU64,
    pub version: AtomicU32,
    pub max_frames: AtomicU32,
    pub sample_rate: AtomicU32,
    /// Frames in the block `seq_in` names.
    pub frames: AtomicU32,
    /// Block DJ Sugar last handed over.
    pub seq_in: AtomicU64,
    /// Block the helper last finished.
    pub seq_out: AtomicU64,
    /// The routed deck's tempo, as `f64` bits.
    pub bpm: AtomicU64,
    /// Beat position at the start of the block, as `f64` bits.
    pub beat: AtomicU64,
    pub playing: AtomicU32,
    /// The metre, beats in the high half and the note one is in the low; 0 for none told. Then the beat its bar
    /// starts on, as `f64` bits.
    pub meter: AtomicU32,
    pub bar: AtomicU64,
    /// 1 while a file is written: the plugin may take its time.
    pub offline: AtomicU32,
    /// 1 when the block brings a sidechain.
    pub side: AtomicU32,
    /// How long the helper took over the last block, in nanoseconds.
    pub process_ns: AtomicU64,
    /// Parameter values, as `f32` bits.
    pub params: [AtomicU32; MAX_PARAMS],
    /// MIDI events for this block: `events_len` of `events`, each the frame
    /// it falls on in the high 32 bits and the three MIDI bytes below.
    pub events_len: AtomicU32,
    pub events: [AtomicU64; MAX_EVENTS],
    /// DJ Sugar asks for the plugin's own window: 1 open, 0 closed. The
    /// helper's main thread follows it.
    pub editor: AtomicU32,
    /// What the helper did about it: 0 closed, 1 open, 2 the plugin has no
    /// window of its own (or it failed to open). Closing the window sets 0.
    pub editor_shown: AtomicU32,
    /// DJ Sugar asks for the plugin's state: [`STATE_SAVE`] (write it to the helper's state file)
    /// or [`STATE_LOAD`] (read it from there), then bumps `state_asked`. The helper's main thread
    /// does it, stores `state_ok` (1 done, 0 failed) and sets `state_done` to `state_asked`.
    pub state_cmd: AtomicU32,
    pub state_asked: AtomicU32,
    pub state_done: AtomicU32,
    pub state_ok: AtomicU32,
    /// The parameters' values as the plugin has them now, in its own ranges, as `f32`
    /// bits: its window or a loaded sound can change them behind DJ Sugar's back. The
    /// helper's main thread writes them now and then and bumps `values_seq` after.
    pub values: [AtomicU32; MAX_PARAMS],
    pub values_seq: AtomicU32,
    /// Each value as the plugin words it ("2.4 kHz"), UTF-8 filled up with zeros; written before `values_seq`.
    pub texts: [[AtomicU64; TEXT / 8]; MAX_PARAMS],
    /// The parameter last moved in the plugin's own window, and a count that changes with each move.
    pub touched: AtomicU32,
    pub touches: AtomicU32,
    /// Frames the plugin holds the sound back by, as it says now.
    pub latency: AtomicU32,
    /// Frames it may ring for, or [`TAIL_UNKNOWN`]; `u32::MAX` for ever.
    pub tail: AtomicU32,
}

/// The longest text of a value, in bytes.
pub const TEXT: usize = 24;
pub const TAIL_UNKNOWN: u32 = u32::MAX - 1;

/// `Header::state_cmd`: write the plugin's state to the state file.
pub const STATE_SAVE: u32 = 1;
/// `Header::state_cmd`: bring the plugin back to the state in the state file.
pub const STATE_LOAD: u32 = 2;
/// `Header::state_cmd`: load the plugin's own preset the state file names
/// (a reference from a preset list, see `client::presets`).
pub const STATE_PRESET: u32 = 3;

/// One MIDI message at a frame of the block (a note for an instrument).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Midi {
    pub frame: u32,
    pub data: [u8; 3],
}

impl Midi {
    pub fn note_on(frame: u32, channel: u8, key: u8, velocity: u8) -> Self {
        Self { frame, data: [0x90 | (channel & 15), key & 127, velocity & 127] }
    }

    pub fn note_off(frame: u32, channel: u8, key: u8) -> Self {
        Self { frame, data: [0x80 | (channel & 15), key & 127, 0] }
    }

    /// How key `key` alone is played from here on: `value` runs from 0 to 1 ([`Expression`]). It takes the place of
    /// a MIDI message under the status bytes, so every event keeps its turn.
    pub fn expression(frame: u32, key: u8, kind: Expression, value: f32) -> Self {
        let v = (value.clamp(0.0, 1.0) * 16_383.0).round() as u16;
        let key = u16::from(key & 127) << 9 | (v & 0x1FF);
        Self { frame, data: [(kind as u8) << 5 | (v >> 9) as u8, (key >> 8) as u8, key as u8] }
    }

    /// The expression it is, as (key, kind, value 0 to 1).
    pub fn as_expression(&self) -> Option<(u8, Expression, f32)> {
        let [a, b, c] = self.data;
        let kind = *Expression::ALL.get(usize::from(a >> 5))?;
        let low = u16::from(b) << 8 | u16::from(c);
        let v = u16::from(a & 31) << 9 | (low & 0x1FF);
        Some(((low >> 9) as u8, kind, f32::from(v) / 16_383.0))
    }

    /// An expression as the MIDI message nearest to it, for a plugin that knows no better: the wheel (which it takes
    /// for two semitones each way) and the timbre controller move every note alike. Other messages stay as they are.
    pub fn plain(&self) -> Self {
        let Some((key, kind, v)) = self.as_expression() else { return *self };
        let seven = |v: f32| (v * 127.0).round() as u8;
        let data = match kind {
            Expression::Bend => {
                let wheel = (((v - 0.5) * 2.0 * BEND / 2.0).clamp(-1.0, 1.0) * 8191.0 + 8192.0) as u16;
                [0xE0, (wheel & 127) as u8, (wheel >> 7) as u8]
            }
            Expression::Pressure => [0xA0, key, seven(v)],
            Expression::Slide => [0xB0, 74, seven(v)],
            Expression::Pan => [0xB0, 10, seven(v)],
        };
        Self { frame: self.frame, data }
    }

    /// The note it starts, as (channel, key, velocity 0..1); a note-on
    /// with velocity 0 is a note-off, as in MIDI.
    pub fn as_note_on(&self) -> Option<(u8, u8, f32)> {
        (self.data[0] & 0xf0 == 0x90 && self.data[2] > 0)
            .then(|| (self.data[0] & 15, self.data[1], self.data[2] as f32 / 127.0))
    }

    /// The note it ends, as (channel, key).
    pub fn as_note_off(&self) -> Option<(u8, u8)> {
        let kind = self.data[0] & 0xf0;
        (kind == 0x80 || (kind == 0x90 && self.data[2] == 0)).then(|| (self.data[0] & 15, self.data[1]))
    }

    pub fn pack(&self) -> u64 {
        ((self.frame as u64) << 32) | ((self.data[0] as u64) << 16) | ((self.data[1] as u64) << 8) | self.data[2] as u64
    }

    pub fn unpack(v: u64) -> Self {
        Self { frame: (v >> 32) as u32, data: [(v >> 16) as u8, (v >> 8) as u8, v as u8] }
    }
}

/// How far [`Expression::Bend`] reaches each way, in semitones.
pub const BEND: f32 = 48.0;

/// What a player does to one sounding note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expression {
    /// 0.5 is unbent, the ends [`BEND`] semitones away.
    Bend,
    Pressure,
    Slide,
    /// 0 left, 1 right.
    Pan,
}

impl Expression {
    const ALL: [Self; 4] = [Self::Bend, Self::Pressure, Self::Slide, Self::Pan];
}

/// One shared mapping, from either side.
pub struct Shm {
    map: MmapMut,
    max_frames: usize,
}

/// Bytes a mapping for `max_frames` takes.
pub fn size_for(max_frames: usize) -> usize {
    std::mem::size_of::<Header>() + (INPUTS + OUTPUTS) * max_frames * std::mem::size_of::<f32>()
}

impl Shm {
    /// Creates the file at `path` and maps it (DJ Sugar's side).
    pub fn create(path: &Path, max_frames: usize, sample_rate: u32) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).create_new(true).open(path)?;
        file.set_len(size_for(max_frames) as u64)?;
        let shm = Self::map(&file, max_frames)?;
        let h = shm.header();
        h.max_frames.store(max_frames as u32, Ordering::Relaxed);
        h.sample_rate.store(sample_rate, Ordering::Relaxed);
        h.tail.store(TAIL_UNKNOWN, Ordering::Relaxed);
        h.version.store(VERSION, Ordering::Relaxed);
        h.magic.store(MAGIC, Ordering::Release);
        Ok(shm)
    }

    /// Maps a file DJ Sugar created (the helper's side).
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let len = file.metadata()?.len() as usize;
        if len < std::mem::size_of::<Header>() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "too short"));
        }
        // Read the header first to learn the buffer size.
        let shm = Self::map(&file, 0)?;
        let h = shm.header();
        if h.magic.load(Ordering::Acquire) != MAGIC || h.version.load(Ordering::Relaxed) != VERSION {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "not an DJ Sugar plugin block, or another version"));
        }
        let max_frames = h.max_frames.load(Ordering::Relaxed) as usize;
        if len < size_for(max_frames) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "too short"));
        }
        Ok(Self { map: shm.map, max_frames })
    }

    fn map(file: &File, max_frames: usize) -> io::Result<Self> {
        // SAFETY: the file is ours (DJ Sugar creates it with create_new, the
        // helper is handed its path); nothing else resizes it.
        let map = unsafe { MmapMut::map_mut(file)? };
        Ok(Self { map, max_frames })
    }

    pub fn header(&self) -> &Header {
        // SAFETY: the mapping is page-aligned and at least a Header long, and
        // every field is an atomic, so shared references are fine.
        unsafe { &*(self.map.as_ptr() as *const Header) }
    }

    pub fn max_frames(&self) -> usize {
        self.max_frames
    }

    fn channel(&self, output: bool, ch: usize) -> *mut f32 {
        let i = if output { INPUTS + ch } else { ch };
        assert!(ch < if output { OUTPUTS } else { INPUTS });
        // SAFETY: in bounds by `size_for`; the header size is a multiple of 8.
        unsafe { (self.map.as_ptr().add(std::mem::size_of::<Header>()) as *mut f32).add(i * self.max_frames) }
    }

    /// Copies `data` into input (or output) channel `ch`; input [`CHANNELS`] and up are the sidechain's,
    /// and output [`CHANNELS`] and up the extra outputs', two each.
    pub fn write(&self, output: bool, ch: usize, data: &[f32]) {
        assert!(data.len() <= self.max_frames);
        // SAFETY: in bounds; only the side the protocol allows writes now.
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), self.channel(output, ch), data.len()) }
    }

    /// Copies input (or output) channel `ch` into `data`.
    pub fn read(&self, output: bool, ch: usize, data: &mut [f32]) {
        assert!(data.len() <= self.max_frames);
        // SAFETY: as in `write`.
        unsafe { std::ptr::copy_nonoverlapping(self.channel(output, ch), data.as_mut_ptr(), data.len()) }
    }
}

/// Stores an `f32` in an atomic as its bits.
pub fn store_f32(a: &AtomicU32, v: f32) {
    a.store(v.to_bits(), Ordering::Relaxed);
}

pub fn load_f32(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Ordering::Relaxed))
}

pub fn store_f64(a: &AtomicU64, v: f64) {
    a.store(v.to_bits(), Ordering::Relaxed);
}

pub fn load_f64(a: &AtomicU64) -> f64 {
    f64::from_bits(a.load(Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_expression_travels_as_one_event_and_stands_in_as_midi() {
        for kind in Expression::ALL {
            for (key, v) in [(0, 0.0), (127, 1.0), (64, 0.5), (99, 0.123)] {
                let e = Midi::unpack(Midi::expression(77, key, kind, v).pack());
                let (k, what, value) = e.as_expression().unwrap();
                assert_eq!((e.frame, k, what), (77, key, kind));
                assert!((value - v).abs() < 1e-4);
                assert!(e.as_note_on().is_none() && e.as_note_off().is_none());
            }
        }
        assert!(Midi::note_on(0, 3, 60, 100).as_expression().is_none());
        assert_eq!(Midi::note_on(0, 3, 60, 100).plain().data, [0x93, 60, 100]);
        // Half the wheel for one semitone up.
        let up = Midi::expression(0, 60, Expression::Bend, 0.5 + 0.5 / BEND).plain().data;
        assert_eq!(up[0], 0xE0);
        let wheel = i32::from(up[2]) << 7 | i32::from(up[1]);
        assert!((wheel - 12_288).abs() < 20, "{wheel}");
        assert_eq!(Midi::expression(0, 60, Expression::Pressure, 1.0).plain().data, [0xA0, 60, 127]);
    }
}
