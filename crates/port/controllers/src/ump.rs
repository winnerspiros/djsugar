//! Universal MIDI Packets (MIDI 2.0): cutting a word stream into packets, the MIDI 2.0 channel voice messages, and
//! translation both ways between UMP and MIDI 1.0 bytes, so a MIDI 2.0 port and a MIDI 1.0 mapping meet.

/// Words a packet takes, told by the message type in its first word.
pub fn words(first: u32) -> usize {
    match first >> 28 {
        0x0..=0x2 | 0x6 | 0x7 => 1,
        0x3 | 0x4 | 0x8..=0xA => 2,
        0xB | 0xC => 3,
        _ => 4,
    }
}

/// One packet of one to four words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    pub words: [u32; 4],
    pub len: u8,
}

impl Packet {
    pub fn new(w: &[u32]) -> Self {
        let mut words = [0; 4];
        words[..w.len()].copy_from_slice(w);
        Self { words, len: w.len() as u8 }
    }

    pub fn kind(&self) -> u8 {
        (self.words[0] >> 28) as u8
    }

    pub fn group(&self) -> u8 {
        ((self.words[0] >> 24) & 0xF) as u8
    }

    pub fn as_slice(&self) -> &[u32] {
        &self.words[..self.len as usize]
    }
}

/// The whole packets in `stream`; a packet cut short at the end is left out.
pub fn packets(stream: &[u32]) -> Vec<Packet> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < stream.len() {
        let n = words(stream[i]);
        if i + n > stream.len() {
            break;
        }
        out.push(Packet::new(&stream[i..i + n]));
        i += n;
    }
    out
}

/// Widens or narrows a value between bit depths so that zero, centre and full scale stay where they are.
pub fn scale(value: u32, from: u32, to: u32) -> u32 {
    if from >= to {
        return value >> (from - to);
    }
    let shift = to - from;
    let shifted = value << shift;
    if value <= 1 << (from - 1) {
        return shifted;
    }
    let bits = from - 1;
    let low = value & ((1 << bits) - 1);
    let mut repeat = if shift > bits { low << (shift - bits) } else { low >> (bits - shift) };
    let mut out = shifted;
    while repeat != 0 {
        out |= repeat;
        repeat >>= bits;
    }
    out
}

/// A MIDI 2.0 channel voice message (message type 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voice {
    NoteOff { channel: u8, note: u8, velocity: u16, attribute: (u8, u16) },
    NoteOn { channel: u8, note: u8, velocity: u16, attribute: (u8, u16) },
    PolyPressure { channel: u8, note: u8, value: u32 },
    Control { channel: u8, index: u8, value: u32 },
    Registered { channel: u8, bank: u8, index: u8, value: u32 },
    Assignable { channel: u8, bank: u8, index: u8, value: u32 },
    Program { channel: u8, program: u8, bank: Option<(u8, u8)> },
    Pressure { channel: u8, value: u32 },
    PitchBend { channel: u8, value: u32 },
    NotePitchBend { channel: u8, note: u8, value: u32 },
}

impl Voice {
    pub fn read(p: &Packet) -> Option<Self> {
        if p.kind() != 4 {
            return None;
        }
        let w = p.words[0];
        let (status, channel, b, c, data) =
            ((w >> 20) & 0xF, ((w >> 16) & 0xF) as u8, ((w >> 8) & 0x7F) as u8, (w & 0xFF) as u8, p.words[1]);
        let attribute = (c, data as u16);
        Some(match status {
            0x8 => Voice::NoteOff { channel, note: b, velocity: (data >> 16) as u16, attribute },
            0x9 => Voice::NoteOn { channel, note: b, velocity: (data >> 16) as u16, attribute },
            0xA => Voice::PolyPressure { channel, note: b, value: data },
            0xB => Voice::Control { channel, index: b, value: data },
            0x2 => Voice::Registered { channel, bank: b, index: c & 0x7F, value: data },
            0x3 => Voice::Assignable { channel, bank: b, index: c & 0x7F, value: data },
            0xC => Voice::Program {
                channel,
                program: (data >> 24) as u8 & 0x7F,
                bank: (c & 1 == 1).then_some(((data >> 8) as u8 & 0x7F, data as u8 & 0x7F)),
            },
            0xD => Voice::Pressure { channel, value: data },
            0xE => Voice::PitchBend { channel, value: data },
            0x6 => Voice::NotePitchBend { channel, note: b, value: data },
            _ => return None,
        })
    }

    pub fn packet(self, group: u8) -> Packet {
        let head = |status: u32, channel: u8, b: u8, c: u8| {
            4 << 28
                | u32::from(group & 0xF) << 24
                | status << 20
                | u32::from(channel & 0xF) << 16
                | u32::from(b & 0x7F) << 8
                | u32::from(c)
        };
        let (w0, w1) = match self {
            Voice::NoteOff { channel, note, velocity, attribute } => {
                (head(0x8, channel, note, attribute.0), u32::from(velocity) << 16 | u32::from(attribute.1))
            }
            Voice::NoteOn { channel, note, velocity, attribute } => {
                (head(0x9, channel, note, attribute.0), u32::from(velocity) << 16 | u32::from(attribute.1))
            }
            Voice::PolyPressure { channel, note, value } => (head(0xA, channel, note, 0), value),
            Voice::Control { channel, index, value } => (head(0xB, channel, index, 0), value),
            Voice::Registered { channel, bank, index, value } => (head(0x2, channel, bank, index & 0x7F), value),
            Voice::Assignable { channel, bank, index, value } => (head(0x3, channel, bank, index & 0x7F), value),
            Voice::Program { channel, program, bank } => {
                let (valid, (msb, lsb)) = bank.map_or((0, (0, 0)), |b| (1, b));
                (head(0xC, channel, 0, valid), u32::from(program & 0x7F) << 24 | u32::from(msb) << 8 | u32::from(lsb))
            }
            Voice::Pressure { channel, value } => (head(0xD, channel, 0, 0), value),
            Voice::PitchBend { channel, value } => (head(0xE, channel, 0, 0), value),
            Voice::NotePitchBend { channel, note, value } => (head(0x6, channel, note, 0), value),
        };
        Packet::new(&[w0, w1])
    }
}

/// Bytes a MIDI 1.0 message with this status carries after it.
fn data_len(status: u8) -> usize {
    match status {
        0xC0..=0xDF | 0xF1 | 0xF3 => 1,
        0x80..=0xEF | 0xF2 => 2,
        _ => 0,
    }
}

/// Wraps one whole MIDI 1.0 message in packets of `group`: voice as type 2, system as type 1, SysEx as type 3.
pub fn from_midi1(group: u8, message: &[u8], out: &mut Vec<Packet>) {
    let Some(&status) = message.first() else { return };
    let g = u32::from(group & 0xF) << 24;
    if status == 0xF0 {
        let body: Vec<u8> = message[1..].iter().copied().filter(|&b| b < 0x80).collect();
        let chunks: Vec<&[u8]> = if body.is_empty() { vec![&body[..]] } else { body.chunks(6).collect() };
        let last = chunks.len() - 1;
        for (i, chunk) in chunks.iter().enumerate() {
            let form = match (i == 0, i == last) {
                (true, true) => 0,
                (true, false) => 1,
                (false, false) => 2,
                (false, true) => 3,
            };
            let mut b = [0u8; 6];
            b[..chunk.len()].copy_from_slice(chunk);
            let w0 = 3 << 28 | g | form << 20 | (chunk.len() as u32) << 16 | u32::from(b[0]) << 8 | u32::from(b[1]);
            let w1 = u32::from_be_bytes([b[2], b[3], b[4], b[5]]);
            out.push(Packet::new(&[w0, w1]));
        }
        return;
    }
    let kind = if status >= 0xF0 { 1 } else { 2 };
    let d1 = message.get(1).copied().unwrap_or(0);
    let d2 = message.get(2).copied().unwrap_or(0);
    out.push(Packet::new(&[kind << 28 | g | u32::from(status) << 16 | u32::from(d1) << 8 | u32::from(d2)]));
}

/// Turns packets back into MIDI 1.0 bytes, joining SysEx per group and narrowing MIDI 2.0 values.
#[derive(Default)]
pub struct ToMidi1 {
    sysex: [Vec<u8>; 16],
}

impl ToMidi1 {
    pub fn packet(&mut self, p: &Packet, mut out: impl FnMut(&[u8])) {
        let w = p.words[0];
        match p.kind() {
            1 | 2 => {
                let status = (w >> 16) as u8;
                let bytes = [status, (w >> 8) as u8 & 0x7F, w as u8 & 0x7F];
                out(&bytes[..1 + data_len(status)]);
            }
            3 => {
                let form = (w >> 20) & 0xF;
                let n = (((w >> 16) & 0xF) as usize).min(6);
                let b1 = p.words[1].to_be_bytes();
                let data = [(w >> 8) as u8, w as u8, b1[0], b1[1], b1[2], b1[3]];
                let buf = &mut self.sysex[p.group() as usize];
                if form <= 1 {
                    buf.clear();
                    buf.push(0xF0);
                }
                buf.extend_from_slice(&data[..n]);
                if form == 0 || form == 3 {
                    buf.push(0xF7);
                    out(buf);
                    buf.clear();
                }
            }
            4 => {
                if let Some(v) = Voice::read(p) {
                    down(v, out);
                }
            }
            _ => {}
        }
    }
}

/// A MIDI 2.0 voice message as the nearest MIDI 1.0 messages.
fn down(v: Voice, mut out: impl FnMut(&[u8])) {
    let seven = |x: u32| scale(x, 32, 7) as u8;
    let param = |out: &mut dyn FnMut(&[u8]), ch: u8, numbers: [u8; 2], bank: u8, index: u8, value: u32| {
        let wide = scale(value, 32, 14);
        for (cc, d) in [(numbers[0], bank), (numbers[1], index), (6, (wide >> 7) as u8), (38, wide as u8 & 0x7F)] {
            out(&[0xB0 | ch, cc, d]);
        }
    };
    match v {
        Voice::NoteOff { channel, note, velocity, .. } => out(&[0x80 | channel, note, (velocity >> 9) as u8]),
        Voice::NoteOn { channel, note, velocity, .. } => out(&[0x90 | channel, note, ((velocity >> 9) as u8).max(1)]),
        Voice::PolyPressure { channel, note, value } => out(&[0xA0 | channel, note, seven(value)]),
        Voice::Control { channel, index, value } => out(&[0xB0 | channel, index, seven(value)]),
        Voice::Registered { channel, bank, index, value } => param(&mut out, channel, [101, 100], bank, index, value),
        Voice::Assignable { channel, bank, index, value } => param(&mut out, channel, [99, 98], bank, index, value),
        Voice::Program { channel, program, bank } => {
            if let Some((msb, lsb)) = bank {
                out(&[0xB0 | channel, 0, msb]);
                out(&[0xB0 | channel, 32, lsb]);
            }
            out(&[0xC0 | channel, program]);
        }
        Voice::Pressure { channel, value } => out(&[0xD0 | channel, seven(value)]),
        Voice::PitchBend { channel, value } => {
            let wide = scale(value, 32, 14);
            out(&[0xE0 | channel, wide as u8 & 0x7F, (wide >> 7) as u8]);
        }
        Voice::NotePitchBend { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(message: &[u8]) -> Vec<Vec<u8>> {
        let mut ps = Vec::new();
        from_midi1(3, message, &mut ps);
        let mut back = Vec::new();
        let mut t = ToMidi1::default();
        for p in &ps {
            assert_eq!(p.group(), 3);
            t.packet(p, |b| back.push(b.to_vec()));
        }
        back
    }

    #[test]
    fn packet_lengths_follow_the_message_type() {
        let stream = [0x2090_3C64, 0x4090_3C00, 0xFFFF_0000, 0x0000_0000, 0x5000_0000, 1, 2, 3, 0x1000_F800];
        let ps = packets(&stream);
        assert_eq!(ps.iter().map(|p| p.len).collect::<Vec<_>>(), [1, 2, 1, 4, 1]);
        assert_eq!(packets(&[0x4090_3C00]).len(), 0);
    }

    #[test]
    fn scaling_keeps_ends_and_centre() {
        assert_eq!(scale(0, 7, 32), 0);
        assert_eq!(scale(64, 7, 32), 0x8000_0000);
        assert_eq!(scale(127, 7, 32), u32::MAX);
        assert_eq!(scale(127, 7, 16), 0xFFFF);
        assert_eq!(scale(0x2000, 14, 32), 0x8000_0000);
        assert_eq!(scale(u32::MAX, 32, 7), 127);
    }

    #[test]
    fn midi1_messages_survive_the_trip() {
        for m in [&[0x93u8, 60, 100][..], &[0xC1, 5], &[0xE0, 0, 64], &[0xF8], &[0xF2, 1, 2], &[0xF1, 0x23]] {
            assert_eq!(round(m), vec![m.to_vec()]);
        }
    }

    #[test]
    fn sysex_is_cut_into_sixes_and_joined_again() {
        let long: Vec<u8> = [0xF0].into_iter().chain(0..20).chain([0xF7]).collect();
        let mut ps = Vec::new();
        from_midi1(0, &long, &mut ps);
        assert_eq!(ps.len(), 4);
        assert_eq!(round(&long), vec![long.clone()]);
        assert_eq!(round(&[0xF0, 0xF7]), vec![vec![0xF0, 0xF7]]);
    }

    #[test]
    fn midi2_voice_reads_back_and_narrows() {
        let msgs = [
            Voice::NoteOn { channel: 2, note: 64, velocity: 0xFFFF, attribute: (3, 0x1234) },
            Voice::Control { channel: 0, index: 74, value: 0x8000_0000 },
            Voice::Program { channel: 9, program: 7, bank: Some((1, 2)) },
            Voice::Registered { channel: 1, bank: 0, index: 0, value: u32::MAX },
            Voice::NotePitchBend { channel: 4, note: 50, value: 7 },
        ];
        for v in msgs {
            assert_eq!(Voice::read(&v.packet(5)), Some(v));
        }
        let mut got = Vec::new();
        let mut t = ToMidi1::default();
        for v in msgs {
            t.packet(&v.packet(0), |b| got.push(b.to_vec()));
        }
        assert_eq!(got[0], [0x92, 64, 127]);
        assert_eq!(got[1], [0xB0, 74, 64]);
        assert_eq!(&got[2..5], [vec![0xB9, 0, 1], vec![0xB9, 32, 2], vec![0xC9, 7]]);
        assert_eq!(&got[5..9], [vec![0xB1, 101, 0], vec![0xB1, 100, 0], vec![0xB1, 6, 127], vec![0xB1, 38, 127]]);
        assert_eq!(got.len(), 9);
    }

    #[test]
    fn a_soft_midi2_note_stays_a_note_on() {
        let mut got = Vec::new();
        let v = Voice::NoteOn { channel: 0, note: 1, velocity: 3, attribute: (0, 0) };
        ToMidi1::default().packet(&v.packet(0), |b| got.push(b.to_vec()));
        assert_eq!(got, [vec![0x90, 1, 1]]);
    }
}
