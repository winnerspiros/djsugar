//! Phones as microphones over the local network: the game opens a room that says where it is once a second,
//! a phone finds it and sends its microphone in small numbered packets of 16-bit voice at [`pitch::RATE`].
//! Each phone joins as a [`Voice`]; late packets are dropped rather than played out of order.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use super::pitch::{self, Down};
use super::voice::Voice;

/// The room's port for voices; the beacon goes out on the next one.
pub const PORT: u16 = 47_310;
const BEACON: &[u8; 4] = b"DJSK";
const VOICE: &[u8; 4] = b"DJSV";
/// Samples in one packet: 20 ms.
const PACKET: usize = 320;

/// A packet of voice: tag, number, the phone's name, then the samples.
pub fn packet(seq: u32, name: &str, samples: &[f32]) -> Vec<u8> {
    let name = &name.as_bytes()[..name.len().min(40)];
    let mut out = Vec::with_capacity(9 + name.len() + samples.len() * 2);
    out.extend_from_slice(VOICE);
    out.extend_from_slice(&seq.to_le_bytes());
    out.push(name.len() as u8);
    out.extend_from_slice(name);
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

/// Reads a packet: its number, name and samples.
pub fn unpack(bytes: &[u8]) -> Option<(u32, String, Vec<f32>)> {
    let rest = bytes.strip_prefix(VOICE)?;
    let seq = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?);
    let len = usize::from(*rest.get(4)?);
    let name = String::from_utf8_lossy(rest.get(5..5 + len)?).into_owned();
    let samples =
        rest[5 + len..].as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32767.0).collect();
    Some((seq, name, samples))
}

/// A room phones can sing into. New phones arrive on [`Room::joined`].
pub struct Room {
    stop: Arc<AtomicBool>,
    joined: Receiver<Voice>,
    pub port: u16,
}

impl Room {
    /// Opens the room on `port` (0 for any free one, as tests do).
    pub fn open(port: u16) -> Result<Self, String> {
        let socket =
            UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).map_err(|e| format!("Could not open the room: {e}"))?;
        let port = socket.local_addr().map_err(|e| e.to_string())?.port();
        socket.set_read_timeout(Some(Duration::from_millis(200))).map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        let (tell, joined) = channel();
        std::thread::Builder::new()
            .name("karaoke room".into())
            .spawn({
                let stop = stop.clone();
                move || listen(&socket, port, &stop, &tell)
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { stop, joined, port })
    }

    /// Phones that joined since the last call.
    pub fn joined(&self) -> Vec<Voice> {
        self.joined.try_iter().collect()
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

type Seat = (SocketAddr, u32, rtrb::Producer<f32>);

fn listen(socket: &UdpSocket, port: u16, stop: &Arc<AtomicBool>, tell: &Sender<Voice>) {
    let beacon = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok();
    if let Some(b) = &beacon {
        let _ = b.set_broadcast(true);
    }
    let mut said = Instant::now() - Duration::from_secs(2);
    let mut seats: Vec<Seat> = Vec::new();
    let mut buf = [0u8; 2048];
    while !stop.load(Ordering::Acquire) {
        if said.elapsed() >= Duration::from_secs(1) {
            said = Instant::now();
            if let Some(b) = &beacon {
                let mut msg = BEACON.to_vec();
                msg.extend_from_slice(&port.to_le_bytes());
                let _ = b.send_to(&msg, (Ipv4Addr::BROADCAST, PORT + 1));
            }
        }
        let Ok((n, from)) = socket.recv_from(&mut buf) else { continue };
        let Some((seq, name, samples)) = unpack(&buf[..n]) else { continue };
        let seat = match seats.iter().position(|s| s.0 == from) {
            Some(i) => i,
            None => {
                let (voice, tx) = Voice::fed(name, pitch::RATE);
                if tell.send(voice).is_err() {
                    return;
                }
                seats.push((from, seq.wrapping_sub(1), tx));
                seats.len() - 1
            }
        };
        let (_, last, tx) = &mut seats[seat];
        // A packet older than the last one played is too late to use.
        if seq.wrapping_sub(*last) as i32 <= 0 {
            continue;
        }
        *last = seq;
        for s in samples {
            let _ = tx.push(s);
        }
    }
}

/// Waits up to `wait` for a room's beacon and gives its address.
pub fn find_room(wait: Duration) -> Option<SocketAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT + 1)).ok()?;
    socket.set_read_timeout(Some(Duration::from_millis(250))).ok()?;
    let end = Instant::now() + wait;
    let mut buf = [0u8; 64];
    while Instant::now() < end {
        let Ok((n, from)) = socket.recv_from(&mut buf) else { continue };
        if n >= 6 && &buf[..4] == BEACON {
            return Some(SocketAddr::new(from.ip(), u16::from_le_bytes([buf[4], buf[5]])));
        }
    }
    None
}

/// This device as a microphone for a room: its voice goes to `room` until dropped.
pub struct Mic {
    stop: Arc<AtomicBool>,
}

impl Mic {
    pub fn start(room: SocketAddr, name: String, device: &str) -> Result<Self, String> {
        let mut voice = Voice::open(device)?;
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|e| e.to_string())?;
        let stop = Arc::new(AtomicBool::new(false));
        std::thread::Builder::new()
            .name("karaoke mic".into())
            .spawn({
                let stop = stop.clone();
                move || {
                    let mut down = Down::new(voice.rate);
                    let (mut raw, mut out, mut seq) = (Vec::new(), Vec::new(), 0u32);
                    while !stop.load(Ordering::Acquire) {
                        std::thread::sleep(Duration::from_millis(10));
                        raw.clear();
                        voice.take(&mut raw);
                        down.push(&raw, &mut out);
                        while out.len() >= PACKET {
                            seq = seq.wrapping_add(1);
                            let _ = socket.send_to(&packet(seq, &name, &out[..PACKET]), room);
                            out.drain(..PACKET);
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self { stop })
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packet_reads_back() {
        let (seq, name, s) = unpack(&packet(7, "Nino", &[0.0, 0.5, -1.0])).expect("reads");
        assert_eq!((seq, name.as_str(), s.len()), (7, "Nino", 3));
        assert!((s[1] - 0.5).abs() < 1e-4 && s[2] == -1.0);
        assert!(unpack(b"nope").is_none());
    }

    #[cfg_attr(miri, ignore = "times its wait on the wall clock, which Miri runs far slower")]
    #[test]
    fn a_phone_joins_the_room_and_late_packets_are_dropped() {
        let room = Room::open(0).expect("opens");
        let to = SocketAddr::from((Ipv4Addr::LOCALHOST, room.port));
        let phone = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("binds");
        for seq in [1u32, 2, 1, 3] {
            phone.send_to(&packet(seq, "Giorgi", &[0.25; PACKET]), to).expect("sent");
        }
        let start = Instant::now();
        let mut got = Vec::new();
        let mut voices = Vec::new();
        while start.elapsed() < Duration::from_secs(5) && got.len() < PACKET * 3 {
            voices.extend(room.joined());
            for v in &mut voices {
                v.take(&mut got);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(voices.len(), 1);
        assert_eq!(voices[0].name, "Giorgi");
        std::thread::sleep(Duration::from_millis(100));
        voices[0].take(&mut got);
        assert_eq!(got.len(), PACKET * 3, "the repeated packet 1 was dropped");
    }
}
