//! Network MIDI (RTP-MIDI, RFC 6295, with the AppleMIDI session exchange): another computer invites this one by
//! address and port, both keep their clocks in step, and MIDI messages travel in RTP packets over UDP. The control
//! socket takes `port`, the data socket `port + 1`; messages go without a recovery journal.

use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::time::Instant;

/// The port network MIDI peers try first.
pub const PORT: u16 = 5004;

/// A session exchange packet.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    Invite { token: u32, ssrc: u32, name: String },
    Accept { token: u32, ssrc: u32, name: String },
    Refuse { token: u32, ssrc: u32 },
    Bye { token: u32, ssrc: u32 },
    Sync { ssrc: u32, count: u8, times: [u64; 3] },
}

impl Control {
    pub fn read(b: &[u8]) -> Option<Self> {
        if b.len() < 4 || b[..2] != [0xFF, 0xFF] {
            return None;
        }
        let u32_at = |i: usize| b.get(i..i + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]));
        if &b[2..4] == b"CK" {
            let at = |i: usize| b.get(i..i + 8).map(|s| u64::from_be_bytes(s.try_into().unwrap_or([0; 8])));
            return Some(Control::Sync { ssrc: u32_at(4)?, count: *b.get(8)?, times: [at(12)?, at(20)?, at(28)?] });
        }
        let (token, ssrc) = (u32_at(8)?, u32_at(12)?);
        let name = || {
            let rest = b.get(16..).unwrap_or(&[]);
            String::from_utf8_lossy(rest.split(|&c| c == 0).next().unwrap_or(&[])).into_owned()
        };
        Some(match &b[2..4] {
            b"IN" => Control::Invite { token, ssrc, name: name() },
            b"OK" => Control::Accept { token, ssrc, name: name() },
            b"NO" => Control::Refuse { token, ssrc },
            b"BY" => Control::Bye { token, ssrc },
            _ => return None,
        })
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut b = vec![0xFF, 0xFF];
        let head = |b: &mut Vec<u8>, cmd: &[u8; 2], token: u32, ssrc: u32| {
            b.extend_from_slice(cmd);
            b.extend_from_slice(&2u32.to_be_bytes());
            b.extend_from_slice(&token.to_be_bytes());
            b.extend_from_slice(&ssrc.to_be_bytes());
        };
        match self {
            Control::Invite { token, ssrc, name } | Control::Accept { token, ssrc, name } => {
                head(&mut b, if matches!(self, Control::Invite { .. }) { b"IN" } else { b"OK" }, *token, *ssrc);
                b.extend_from_slice(name.as_bytes());
                b.push(0);
            }
            Control::Refuse { token, ssrc } => head(&mut b, b"NO", *token, *ssrc),
            Control::Bye { token, ssrc } => head(&mut b, b"BY", *token, *ssrc),
            Control::Sync { ssrc, count, times } => {
                b.extend_from_slice(b"CK");
                b.extend_from_slice(&ssrc.to_be_bytes());
                b.extend_from_slice(&[*count, 0, 0, 0]);
                for t in times {
                    b.extend_from_slice(&t.to_be_bytes());
                }
            }
        }
        b
    }
}

/// Bytes a MIDI 1.0 message with this status carries after it; `None` for SysEx, read to its end byte.
fn data_len(status: u8) -> Option<usize> {
    match status {
        0xF0 => None,
        0xC0..=0xDF | 0xF1 | 0xF3 => Some(1),
        0x80..=0xEF | 0xF2 => Some(2),
        _ => Some(0),
    }
}

/// An RTP packet carrying `messages`, all at `time` (in 100 microsecond steps).
pub fn packet(seq: u16, time: u32, ssrc: u32, messages: &[&[u8]]) -> Vec<u8> {
    let mut list = Vec::new();
    for (i, m) in messages.iter().enumerate() {
        if i > 0 {
            list.push(0);
        }
        list.extend_from_slice(m);
    }
    let mut b = vec![0x80, 0x61];
    b.extend_from_slice(&seq.to_be_bytes());
    b.extend_from_slice(&time.to_be_bytes());
    b.extend_from_slice(&ssrc.to_be_bytes());
    let n = list.len().min(0x0FFF);
    if n > 15 {
        b.extend_from_slice(&[0x80 | (n >> 8) as u8, n as u8]);
    } else {
        b.push(n as u8);
    }
    b.extend_from_slice(&list[..n]);
    b
}

/// The MIDI messages in an RTP packet; the journal, if any, is skipped.
pub fn messages(b: &[u8], mut out: impl FnMut(&[u8])) {
    if b.len() < 13 || b[0] >> 6 != 2 {
        return;
    }
    let flags = b[12];
    let (len, mut i) = if flags & 0x80 != 0 {
        (usize::from(flags & 0xF) << 8 | usize::from(*b.get(13).unwrap_or(&0)), 14)
    } else {
        (usize::from(flags & 0xF), 13)
    };
    let end = (i + len).min(b.len());
    let mut first = flags & 0x20 == 0;
    let mut running = None;
    while i < end {
        if !first {
            while i < end && b[i] & 0x80 != 0 {
                i += 1;
            }
            i += 1;
        }
        first = false;
        if i >= end {
            break;
        }
        let start = i;
        let status = if b[i] & 0x80 != 0 {
            i += 1;
            b[start]
        } else if let Some(s) = running {
            s
        } else {
            return;
        };
        if status < 0xF0 {
            running = Some(status);
        } else if status < 0xF8 {
            running = None;
        }
        match data_len(status) {
            Some(n) => {
                let stop = (i + n).min(end);
                let mut m = vec![status];
                m.extend_from_slice(&b[i..stop]);
                out(&m);
                i = stop;
            }
            None => {
                let stop = b[i..end].iter().position(|&c| c == 0xF7).map_or(end, |p| i + p + 1);
                out(&b[start..stop]);
                i = stop;
            }
        }
    }
}

/// One network MIDI endpoint that peers connect to.
pub struct Session {
    control: UdpSocket,
    data: UdpSocket,
    name: String,
    ssrc: u32,
    start: Instant,
    seq: u16,
    peers: Vec<(u32, SocketAddr)>,
}

impl Session {
    /// Listens on `port` and `port + 1` for invitations, shown to peers as `name`.
    pub fn open(port: u16, name: &str) -> io::Result<Self> {
        let control = UdpSocket::bind(("0.0.0.0", port))?;
        let data = UdpSocket::bind(("0.0.0.0", port.wrapping_add(1)))?;
        control.set_nonblocking(true)?;
        data.set_nonblocking(true)?;
        let start = Instant::now();
        let ssrc = std::process::id().rotate_left(16) ^ start.elapsed().subsec_nanos() ^ u32::from(port);
        Ok(Session { control, data, name: name.to_string(), ssrc, start, seq: 0, peers: Vec::new() })
    }

    /// The peers connected, by the address their data comes from.
    pub fn peers(&self) -> impl Iterator<Item = SocketAddr> + '_ {
        self.peers.iter().map(|p| p.1)
    }

    fn now(&self) -> u64 {
        (self.start.elapsed().as_micros() / 100) as u64
    }

    /// Answers the session exchange and gives each MIDI message that arrived; call it often.
    pub fn poll(&mut self, mut out: impl FnMut(&[u8])) {
        let mut buf = [0u8; 1500];
        for on_data in [false, true] {
            loop {
                let socket = if on_data { &self.data } else { &self.control };
                let Ok((n, from)) = socket.recv_from(&mut buf) else { break };
                let got = &buf[..n];
                match Control::read(got) {
                    Some(Control::Invite { token, ssrc, .. }) => {
                        let ok = Control::Accept { token, ssrc: self.ssrc, name: self.name.clone() };
                        let _ = socket.send_to(&ok.bytes(), from);
                        if on_data {
                            self.peers.retain(|p| p.0 != ssrc);
                            self.peers.push((ssrc, from));
                        }
                    }
                    Some(Control::Sync { count, mut times, .. }) if count < 2 => {
                        times[usize::from(count) + 1] = self.now();
                        let _ =
                            socket.send_to(&Control::Sync { ssrc: self.ssrc, count: count + 1, times }.bytes(), from);
                    }
                    Some(Control::Bye { ssrc, .. }) => self.peers.retain(|p| p.0 != ssrc),
                    Some(_) => {}
                    None if on_data => messages(got, &mut out),
                    None => {}
                }
            }
        }
    }

    /// Sends messages to every connected peer at once.
    pub fn send(&mut self, messages: &[&[u8]]) {
        if self.peers.is_empty() {
            return;
        }
        self.seq = self.seq.wrapping_add(1);
        let p = packet(self.seq, self.now() as u32, self.ssrc, messages);
        for (_, to) in &self.peers {
            let _ = self.data.send_to(&p, to);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        for (_, to) in &self.peers {
            let bye = Control::Bye { token: 0, ssrc: self.ssrc }.bytes();
            let _ = self.data.send_to(&bye, to);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn control_packets_read_back() {
        let all = [
            Control::Invite { token: 7, ssrc: 9, name: "Studio".into() },
            Control::Accept { token: 7, ssrc: 1, name: String::new() },
            Control::Refuse { token: 1, ssrc: 2 },
            Control::Bye { token: 3, ssrc: 4 },
            Control::Sync { ssrc: 5, count: 1, times: [10, 20, 0] },
        ];
        for c in all {
            assert_eq!(Control::read(&c.bytes()), Some(c));
        }
        assert_eq!(Control::read(b"\x80\x61"), None);
    }

    #[test]
    fn messages_survive_a_packet_with_running_status_and_sysex() {
        let long: Vec<u8> = [0xF0].into_iter().chain(1..30).chain([0xF7]).collect();
        let sent: [&[u8]; 4] = [&[0x90, 60, 100], &[0xF8], &long, &[0xB1, 7, 3]];
        let mut got = Vec::new();
        messages(&packet(1, 2, 3, &sent), |m| got.push(m.to_vec()));
        assert_eq!(got, sent.map(<[u8]>::to_vec));
        let short = [0x80, 0x61, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 7, 0x90, 60, 1, 0, 61, 2];
        got.clear();
        messages(&short, |m| got.push(m.to_vec()));
        assert_eq!(got, [vec![0x90, 60, 1], vec![0x90, 61, 2]]);
    }

    #[test]
    fn a_peer_is_taken_in_and_hears_what_is_sent() {
        let (mut session, port) = (5100..5200)
            .step_by(2)
            .find_map(|p| Session::open(p, "DJ Sugar").ok().map(|s| (s, p)))
            .expect("two free ports");
        let peer_control = UdpSocket::bind("127.0.0.1:0").unwrap();
        let peer_data = UdpSocket::bind("127.0.0.1:0").unwrap();
        peer_data.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let invite = Control::Invite { token: 42, ssrc: 77, name: "Peer".into() }.bytes();
        peer_control.send_to(&invite, ("127.0.0.1", port)).unwrap();
        peer_data.send_to(&invite, ("127.0.0.1", port + 1)).unwrap();
        let note = packet(1, 0, 77, &[&[0x91, 64, 90]]);
        peer_data.send_to(&note, ("127.0.0.1", port + 1)).unwrap();
        let mut got = Vec::new();
        for _ in 0..200 {
            session.poll(|m| got.push(m.to_vec()));
            if !got.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(got, [vec![0x91, 64, 90]]);
        assert_eq!(session.peers().count(), 1);
        let mut buf = [0u8; 256];
        let (n, _) = peer_data.recv_from(&mut buf).unwrap();
        assert!(matches!(Control::read(&buf[..n]), Some(Control::Accept { token: 42, .. })));
        session.send(&[&[0xFA]]);
        let (n, _) = peer_data.recv_from(&mut buf).unwrap();
        let mut heard = Vec::new();
        messages(&buf[..n], |m| heard.push(m.to_vec()));
        assert_eq!(heard, [vec![0xFA]]);
    }
}
