//! Open Sound Control messages over UDP, for lighting software that takes beats and cues.

use std::net::{SocketAddr, UdpSocket};

#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Int(i32),
    Float(f32),
    Text(String),
}

fn pad(p: &mut Vec<u8>) {
    while p.len() % 4 != 0 {
        p.push(0);
    }
}

fn string(p: &mut Vec<u8>, s: &str) {
    p.extend_from_slice(s.as_bytes());
    p.push(0);
    pad(p);
}

pub fn message(address: &str, args: &[Arg]) -> Vec<u8> {
    let mut p = Vec::new();
    string(&mut p, address);
    let tags: String = std::iter::once(',')
        .chain(args.iter().map(|a| match a {
            Arg::Int(_) => 'i',
            Arg::Float(_) => 'f',
            Arg::Text(_) => 's',
        }))
        .collect();
    string(&mut p, &tags);
    for a in args {
        match a {
            Arg::Int(i) => p.extend_from_slice(&i.to_be_bytes()),
            Arg::Float(f) => p.extend_from_slice(&f.to_be_bytes()),
            Arg::Text(s) => string(&mut p, s),
        }
    }
    p
}

fn read_string(p: &[u8], at: &mut usize) -> Option<String> {
    let rest = p.get(*at..)?;
    let end = rest.iter().position(|&b| b == 0)?;
    let s = String::from_utf8(rest[..end].to_vec()).ok()?;
    *at += (end + 4) & !3;
    Some(s)
}

/// Reads a message: its address and arguments.
pub fn parse(p: &[u8]) -> Option<(String, Vec<Arg>)> {
    let mut at = 0;
    let address = read_string(p, &mut at)?;
    let tags = read_string(p, &mut at)?;
    let mut args = Vec::new();
    for t in tags.strip_prefix(',')?.chars() {
        let four = |at: usize| -> Option<[u8; 4]> { p.get(at..at + 4)?.try_into().ok() };
        args.push(match t {
            'i' => Arg::Int(i32::from_be_bytes(four(at)?)),
            'f' => Arg::Float(f32::from_be_bytes(four(at)?)),
            's' => Arg::Text(read_string(p, &mut at)?),
            _ => return None,
        });
        if t != 's' {
            at += 4;
        }
    }
    Some((address, args))
}

/// Sends messages to one listener.
#[derive(Debug)]
pub struct Sender {
    socket: UdpSocket,
    to: SocketAddr,
}

impl Sender {
    pub fn new(to: SocketAddr) -> std::io::Result<Self> {
        let socket = UdpSocket::bind(if to.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" })?;
        Ok(Self { socket, to })
    }

    pub fn send(&self, address: &str, args: &[Arg]) -> std::io::Result<()> {
        self.socket.send_to(&message(address, args), self.to).map(drop)
    }

    /// The beat out: count in the bar, tempo, and the song section's name.
    pub fn beat(&self, beat: i32, bpm: f32, section: &str) -> std::io::Result<()> {
        self.send("/beat", &[Arg::Int(beat), Arg::Float(bpm), Arg::Text(section.to_owned())])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_reads_back() {
        let args = vec![Arg::Int(3), Arg::Float(128.0), Arg::Text("drop".into())];
        let m = message("/beat", &args);
        assert_eq!(m.len() % 4, 0);
        assert_eq!(&m[..8], b"/beat\0\0\0");
        assert_eq!(parse(&m), Some(("/beat".to_owned(), args)));
    }
}
