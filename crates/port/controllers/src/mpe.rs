//! MPE: each sounding note on a channel of its own, so bend, pressure and slide (controller 74) move one note.
//! Zones are set by the MPE configuration message (RPN 6) on channel 1 (lower) or 16 (upper).

/// What one played note does, as the instrument says it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Expression {
    Start {
        channel: u8,
        note: u8,
        velocity: f32,
    },
    /// `pitch` in semitones, the note's bend included.
    Move {
        channel: u8,
        note: u8,
        pitch: f32,
        pressure: f32,
        slide: f32,
    },
    End {
        channel: u8,
        note: u8,
    },
    /// The zones changed: member channels in the lower and upper zone.
    Zones {
        lower: u8,
        upper: u8,
    },
}

#[derive(Clone, Copy, Default)]
struct Channel {
    note: Option<u8>,
    bend: f32,
    pressure: f32,
    slide: f32,
    range: f32,
    rpn: (u8, u8),
}

/// Follows the notes of an MPE instrument.
pub struct Mpe {
    lower: u8,
    upper: u8,
    channels: [Channel; 16],
}

impl Default for Mpe {
    fn default() -> Self {
        let mut m = Mpe { lower: 15, upper: 0, channels: [Channel::default(); 16] };
        m.set_ranges();
        m
    }
}

impl Mpe {
    /// The messages that set an instrument to these zones, with a 48 semitone bend on member channels.
    pub fn configure(lower: u8, upper: u8) -> Vec<[u8; 3]> {
        let mut out = Vec::new();
        for (master, members) in [(0u8, lower.min(15)), (15, upper.min(15 - lower.min(15)))] {
            out.extend([[0xB0 | master, 101, 0], [0xB0 | master, 100, 6], [0xB0 | master, 6, members]]);
        }
        for ch in 1..=lower.min(15) {
            out.extend([[0xB0 | ch, 101, 0], [0xB0 | ch, 100, 0], [0xB0 | ch, 6, 48]]);
        }
        out
    }

    fn is_member(&self, ch: u8) -> bool {
        (1..=self.lower).contains(&ch) || (self.upper > 0 && (15 - self.upper..15).contains(&ch))
    }

    fn set_ranges(&mut self) {
        for ch in 0..16u8 {
            self.channels[usize::from(ch)].range = if self.is_member(ch) { 48.0 } else { 2.0 };
        }
    }

    pub fn message(&mut self, m: &[u8]) -> Option<Expression> {
        let status = *m.first()?;
        if !(0x80..0xF0).contains(&status) {
            return None;
        }
        let channel = status & 0xF;
        let (d1, d2) = (m.get(1).copied().unwrap_or(0), m.get(2).copied().unwrap_or(0));
        let c = &mut self.channels[usize::from(channel)];
        match status & 0xF0 {
            0x90 if d2 > 0 => {
                (c.note, c.bend, c.pressure, c.slide) = (Some(d1), 0.0, 0.0, 0.0);
                return Some(Expression::Start { channel, note: d1, velocity: f32::from(d2) / 127.0 });
            }
            0x80 | 0x90 => {
                return (c.note == Some(d1)).then(|| {
                    c.note = None;
                    Expression::End { channel, note: d1 }
                });
            }
            0xE0 => c.bend = (f32::from(u16::from(d2) << 7 | u16::from(d1)) - 8192.0) / 8192.0,
            0xD0 => c.pressure = f32::from(d1) / 127.0,
            0xB0 => match d1 {
                74 => c.slide = f32::from(d2) / 127.0,
                101 => c.rpn.0 = d2,
                100 => c.rpn.1 = d2,
                6 => {
                    let rpn = c.rpn;
                    match rpn {
                        (0, 0) => c.range = f32::from(d2),
                        (0, 6) if channel == 0 || channel == 15 => {
                            if channel == 0 {
                                self.lower = d2.min(15);
                                self.upper = self.upper.min(15 - self.lower);
                            } else {
                                self.upper = d2.min(15);
                                self.lower = self.lower.min(15 - self.upper);
                            }
                            self.set_ranges();
                            return Some(Expression::Zones { lower: self.lower, upper: self.upper });
                        }
                        _ => return None,
                    }
                }
                _ => return None,
            },
            _ => return None,
        }
        let c = self.channels[usize::from(channel)];
        let note = c.note?;
        Some(Expression::Move {
            channel,
            note,
            pitch: f32::from(note) + c.bend * c.range,
            pressure: c.pressure,
            slide: c.slide,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_channel_bends_its_own_note() {
        let mut m = Mpe::default();
        assert!(matches!(m.message(&[0x91, 60, 100]), Some(Expression::Start { channel: 1, note: 60, .. })));
        m.message(&[0x92, 64, 100]);
        let Some(Expression::Move { note, pitch, .. }) = m.message(&[0xE1, 0, 0x48]) else { panic!() };
        assert_eq!(note, 60);
        assert!((pitch - 66.0).abs() < 1e-3, "{pitch}");
        let Some(Expression::Move { pitch, pressure, .. }) = m.message(&[0xD2, 127]) else { panic!() };
        assert_eq!((pitch, pressure), (64.0, 1.0));
        assert_eq!(m.message(&[0x81, 60, 0]), Some(Expression::End { channel: 1, note: 60 }));
        assert_eq!(m.message(&[0x81, 60, 0]), None);
    }

    #[test]
    fn configuration_sets_the_zones_it_announces() {
        let mut m = Mpe::default();
        let mut last = None;
        for msg in Mpe::configure(7, 7) {
            last = m.message(&msg).or(last);
        }
        assert_eq!(last, Some(Expression::Zones { lower: 7, upper: 7 }));
        assert!(m.is_member(1) && m.is_member(7) && m.is_member(8) && m.is_member(14));
        assert!(!m.is_member(0) && !m.is_member(15));
        assert_eq!(m.channels[3].range, 48.0);
    }
}
