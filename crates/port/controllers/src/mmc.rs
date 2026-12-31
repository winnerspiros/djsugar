//! The transport buttons of gear: MIDI Machine Control, as keyboards, recorders and consoles send it, and the plain
//! Start, Continue and Stop of drum machines.

/// What a transport button asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transport {
    Play,
    Stop,
    Pause,
    Record,
    RecordOff,
    Back,
    On,
    /// To this many seconds from the start.
    Locate(f64),
    /// The real-time messages a clock goes with: from the start, from here, and stopped.
    Start,
    Continue,
    Halt,
}

/// The first byte of every SysEx, and the ones that make it a machine command to any device, after its number.
const SYSEX: u8 = 0xF0;
const REAL_TIME: u8 = 0x7F;
const COMMAND: u8 = 0x06;
const LOCATE: u8 = 0x44;
/// Frames to the second, by the two bits over a time's hours.
const RATES: [f64; 4] = [24.0, 25.0, 30.0 / 1.001, 30.0];

/// What one whole message asks for, if it is a transport button's.
pub fn read(m: &[u8]) -> Option<Transport> {
    Some(match *m {
        [0xFA] => Transport::Start,
        [0xFB] => Transport::Continue,
        [0xFC] => Transport::Halt,
        [SYSEX, REAL_TIME, _, COMMAND, LOCATE, _, 0x01, h, min, s, f, ..] => {
            let rate = RATES[usize::from(h >> 5 & 3)];
            let whole = f64::from(h & 0x1F) * 3600.0 + f64::from(min & 0x3F) * 60.0 + f64::from(s & 0x3F);
            Transport::Locate(whole + f64::from(f & 0x1F) / rate)
        }
        [SYSEX, REAL_TIME, _, COMMAND, command, ..] => match command {
            0x01 => Transport::Stop,
            // Play, and play once what came before is done.
            0x02 | 0x03 => Transport::Play,
            0x04 => Transport::On,
            0x05 => Transport::Back,
            0x06 => Transport::Record,
            0x07 => Transport::RecordOff,
            0x09 => Transport::Pause,
            _ => return None,
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every device.
    const ALL: u8 = 0x7F;

    #[test]
    fn a_keyboards_transport_buttons_are_understood() {
        let command = |c| read(&[SYSEX, REAL_TIME, ALL, COMMAND, c, 0xF7]);
        assert_eq!(
            [command(1), command(2), command(6)].map(Option::unwrap),
            [Transport::Stop, Transport::Play, Transport::Record]
        );
        assert_eq!(command(0x40), None);
        // A minute, two seconds and five frames at 25 to the second.
        let at = read(&[SYSEX, REAL_TIME, 3, COMMAND, LOCATE, 6, 1, 0x20, 1, 2, 5, 0, 0xF7]);
        assert_eq!(at, Some(Transport::Locate(62.2)));
        assert_eq!(read(&[0xFA]), Some(Transport::Start));
        for m in [&[0xF8][..], &[0x90, 60, 1], &[], &[SYSEX, 0x7E, ALL, COMMAND, 1, 0xF7]] {
            assert_eq!(read(m), None, "{m:x?}");
        }
    }
}
