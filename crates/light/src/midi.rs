//! MIDI out to lighting desks and software: beat clock, timecode, notes and controllers
//! for cues, and MIDI Show Control. Bytes only; the app's MIDI ports send them.

pub const CLOCK: u8 = 0xf8;
pub const START: u8 = 0xfa;
pub const CONTINUE: u8 = 0xfb;
pub const STOP: u8 = 0xfc;

pub fn note_on(channel: u8, note: u8, velocity: u8) -> [u8; 3] {
    [0x90 | (channel & 0x0f), note & 0x7f, velocity & 0x7f]
}

pub fn note_off(channel: u8, note: u8) -> [u8; 3] {
    [0x80 | (channel & 0x0f), note & 0x7f, 0]
}

pub fn control(channel: u8, controller: u8, value: u8) -> [u8; 3] {
    [0xb0 | (channel & 0x0f), controller & 0x7f, value & 0x7f]
}

/// Song position in sixteenth notes.
pub fn song_position(sixteenths: u16) -> [u8; 3] {
    let s = sixteenths & 0x3fff;
    [0xf2, (s & 0x7f) as u8, (s >> 7) as u8]
}

/// MIDI Show Control commands for lighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    Go = 0x01,
    Stop = 0x02,
    Resume = 0x03,
    Fire = 0x07,
}

/// A MIDI Show Control message to `device` (0x7f for all) for a cue number such as "12.5".
pub fn show_control(device: u8, command: Show, cue: &str) -> Vec<u8> {
    let mut m = vec![0xf0, 0x7f, device & 0x7f, 0x02, 0x01, command as u8];
    m.extend(cue.bytes().filter(|b| b.is_ascii_digit() || *b == b'.'));
    m.push(0xf7);
    m
}

/// Timecode frame rates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fps {
    F24 = 0,
    F25 = 1,
    F30Drop = 2,
    F30 = 3,
}

/// The eight quarter-frame messages that carry one timecode.
pub fn quarter_frames(fps: Fps, h: u8, m: u8, s: u8, f: u8) -> [[u8; 2]; 8] {
    let hours = (h & 0x1f) | ((fps as u8) << 5);
    let parts = [f, s, m, hours];
    std::array::from_fn(|i| {
        let v = parts[i / 2];
        let nibble = if i % 2 == 0 { v & 0x0f } else { v >> 4 };
        [0xf1, ((i as u8) << 4) | nibble]
    })
}

/// Counts the 24-a-beat clock ticks due between two beat positions.
#[derive(Debug, Clone, Default)]
pub struct Clock {
    sent: Option<i64>,
}

impl Clock {
    pub fn ticks(&mut self, beat: f64) -> usize {
        let now = (beat * 24.0).floor() as i64;
        let due = self.sent.map_or(1, |s| (now - s).clamp(0, 96)) as usize;
        if due > 0 {
            self.sent = Some(now);
        }
        due
    }

    /// Forget the position, as after a jump or a stop.
    pub fn reset(&mut self) {
        self.sent = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_sends_24_ticks_a_beat() {
        let mut c = Clock::default();
        assert_eq!(c.ticks(0.0), 1);
        let total: usize = (1..=100).map(|i| c.ticks(f64::from(i) / 100.0)).sum();
        assert_eq!(total, 24);
    }

    #[test]
    fn timecode_and_show_control_bytes() {
        let q = quarter_frames(Fps::F25, 1, 2, 3, 20);
        assert_eq!(q[0], [0xf1, 0x04]);
        assert_eq!(q[1], [0xf1, 0x11]);
        assert_eq!(q[7], [0xf1, 0x72]);
        assert_eq!(show_control(1, Show::Go, "12.5"), [0xf0, 0x7f, 1, 2, 1, 1, b'1', b'2', b'.', b'5', 0xf7]);
    }
}
