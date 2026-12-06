//! Cuts what a MIDI port delivers into single messages. Android hands over bytes as they came in a USB packet:
//! several messages at once, running status (later messages without their status byte), and a SysEx split over
//! many packets. Other systems give one whole message at a time, which passes through unchanged.

/// Bytes a message with this status carries after it.
fn data_len(status: u8) -> usize {
    match status & 0xF0 {
        0xC0 | 0xD0 => 1,
        0x80..=0xE0 => 2,
        _ => match status {
            0xF1 | 0xF3 => 1,
            0xF2 => 2,
            _ => 0,
        },
    }
}

/// What a port has sent so far of a message not yet whole.
#[derive(Default)]
pub struct Splitter {
    message: Vec<u8>,
    running: Option<u8>,
    sysex: bool,
}

impl Splitter {
    /// Takes the bytes of one delivery and gives each message they complete to `out`.
    pub fn feed(&mut self, bytes: &[u8], mut out: impl FnMut(&[u8])) {
        for &b in bytes {
            if b >= 0xF8 {
                // Clock and other real-time bytes may come between any two others.
                out(&[b]);
                continue;
            }
            if self.sysex {
                self.message.push(b);
                if b == 0xF7 {
                    self.sysex = false;
                    out(&self.message);
                    self.message.clear();
                }
                if b < 0x80 || b == 0xF7 {
                    continue;
                }
                // A status byte ends a SysEx that never got its end; the byte starts the next message.
                self.message.clear();
                self.sysex = false;
            }
            if b >= 0x80 {
                self.message.clear();
                self.message.push(b);
                self.running = (b < 0xF0).then_some(b);
                if b == 0xF0 {
                    self.sysex = true;
                    continue;
                }
            } else if self.message.is_empty() {
                // Running status: the last channel status goes on.
                let Some(status) = self.running else { continue };
                self.message.push(status);
                self.message.push(b);
            } else {
                self.message.push(b);
            }
            if self.message.len() == 1 + data_len(self.message[0]) {
                out(&self.message);
                self.message.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(parts: &[&[u8]]) -> Vec<Vec<u8>> {
        let mut s = Splitter::default();
        let mut got = Vec::new();
        for p in parts {
            s.feed(p, |m| got.push(m.to_vec()));
        }
        got
    }

    #[test]
    fn cuts_packed_running_and_split_messages() {
        // A fader's two halves in one delivery, the second by running status.
        assert_eq!(split(&[&[0xB0, 0x13, 0x40, 0x33, 0x05]]), [vec![0xB0, 0x13, 0x40], vec![0xB0, 0x33, 0x05]]);
        // Two whole messages, then one cut in two.
        assert_eq!(
            split(&[&[0x90, 0x0B, 0x7F, 0x80, 0x0B, 0x00, 0xB6], &[0x1F, 0x10]]),
            [vec![0x90, 0x0B, 0x7F], vec![0x80, 0x0B, 0x00], vec![0xB6, 0x1F, 0x10]]
        );
        // A SysEx over two deliveries with a clock tick inside; a program change has one data byte.
        assert_eq!(
            split(&[&[0xF0, 0x00, 0x40], &[0xF8, 0x05, 0xF7, 0xC1, 0x03]]),
            [vec![0xF8], vec![0xF0, 0x00, 0x40, 0x05, 0xF7], vec![0xC1, 0x03]]
        );
        // One whole message, as other systems give it, passes unchanged.
        assert_eq!(split(&[&[0xE0, 0x00, 0x40]]), [vec![0xE0, 0x00, 0x40]]);
    }
}
