//! Streaming ACN (E1.31): DMX data packets on multicast groups and universe discovery.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};

/// The UDP port of E1.31.
pub const PORT: u16 = 5568;
/// The universe number discovery packets are sent on.
pub const DISCOVERY_UNIVERSE: u16 = 64214;
const ACN_ID: &[u8; 12] = b"ASC-E1.17\0\0\0";
const ROOT_DATA: u32 = 0x0000_0004;
const ROOT_EXTENDED: u32 = 0x0000_0008;
const FRAME_DATA: u32 = 0x0000_0002;
const FRAME_DISCOVERY: u32 = 0x0000_0002;
const DISCOVERY_LIST: u32 = 0x0000_0001;

/// The multicast group a universe is sent to.
pub fn group(universe: u16) -> Ipv4Addr {
    let [hi, lo] = universe.to_be_bytes();
    Ipv4Addr::new(239, 255, hi, lo)
}

fn flags_len(len: usize) -> [u8; 2] {
    (0x7000 | (len as u16 & 0x0fff)).to_be_bytes()
}

fn root(cid: &[u8; 16], vector: u32, rest: usize) -> Vec<u8> {
    let mut p = vec![0x00, 0x10, 0x00, 0x00];
    p.extend_from_slice(ACN_ID);
    p.extend_from_slice(&flags_len(22 + rest));
    p.extend_from_slice(&vector.to_be_bytes());
    p.extend_from_slice(cid);
    p
}

fn name64(name: &str) -> [u8; 64] {
    let mut n = [0u8; 64];
    let b = name.as_bytes();
    let len = b.len().min(63);
    n[..len].copy_from_slice(&b[..len]);
    n
}

/// Who sends: a component id fixed per install and a name shown by receivers.
#[derive(Debug, Clone)]
pub struct Source {
    pub cid: [u8; 16],
    pub name: String,
    pub priority: u8,
}

impl Source {
    /// A data packet for one universe with start code zero.
    pub fn data(&self, universe: u16, sequence: u8, data: &[u8]) -> Vec<u8> {
        let slots = data.len().min(crate::SLOTS);
        let dmp = 10 + 1 + slots;
        let framing = 77 + dmp;
        let mut p = root(&self.cid, ROOT_DATA, framing);
        p.extend_from_slice(&flags_len(framing));
        p.extend_from_slice(&FRAME_DATA.to_be_bytes());
        p.extend_from_slice(&name64(&self.name));
        p.push(self.priority.min(200));
        p.extend_from_slice(&[0, 0]);
        p.push(sequence);
        p.push(0);
        p.extend_from_slice(&universe.to_be_bytes());
        p.extend_from_slice(&flags_len(dmp));
        p.extend_from_slice(&[0x02, 0xa1, 0x00, 0x00, 0x00, 0x01]);
        p.extend_from_slice(&(slots as u16 + 1).to_be_bytes());
        p.push(0);
        p.extend_from_slice(&data[..slots]);
        p
    }

    /// One page of the universe discovery list (up to 512 universes a page).
    pub fn discovery(&self, page: u8, last: u8, universes: &[u16]) -> Vec<u8> {
        let mut list: Vec<u16> = universes.iter().copied().take(512).collect();
        list.sort_unstable();
        let layer = 8 + 2 * list.len();
        let framing = 74 + layer;
        let mut p = root(&self.cid, ROOT_EXTENDED, framing);
        p.extend_from_slice(&flags_len(framing));
        p.extend_from_slice(&FRAME_DISCOVERY.to_be_bytes());
        p.extend_from_slice(&name64(&self.name));
        p.extend_from_slice(&[0; 4]);
        p.extend_from_slice(&flags_len(layer));
        p.extend_from_slice(&DISCOVERY_LIST.to_be_bytes());
        p.push(page);
        p.push(last);
        for u in list {
            p.extend_from_slice(&u.to_be_bytes());
        }
        p
    }
}

/// A source seen by universe discovery and the universes it sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub cid: [u8; 16],
    pub name: String,
    pub universes: Vec<u16>,
}

/// Reads a discovery packet; None for anything else.
pub fn read_discovery(p: &[u8]) -> Option<Seen> {
    if p.len() < 120 || &p[4..16] != ACN_ID {
        return None;
    }
    let vec_at = |at: usize| u32::from_be_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]]);
    if vec_at(18) != ROOT_EXTENDED || vec_at(40) != FRAME_DISCOVERY || vec_at(114) != DISCOVERY_LIST {
        return None;
    }
    let cid: [u8; 16] = p[22..38].try_into().ok()?;
    let name = {
        let n = &p[44..108];
        let end = n.iter().position(|&c| c == 0).unwrap_or(64);
        String::from_utf8_lossy(&n[..end]).into_owned()
    };
    let universes = p[120..].as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect();
    Some(Seen { cid, name, universes })
}

/// Sends universes to their multicast groups, or all to one receiver when unicast.
#[derive(Debug)]
pub struct Sender {
    socket: UdpSocket,
    source: Source,
    unicast: Option<Ipv4Addr>,
    sequences: std::collections::HashMap<u16, u8>,
}

impl Sender {
    pub fn new(source: Source, unicast: Option<Ipv4Addr>) -> std::io::Result<Self> {
        let socket = crate::home::wire::udp()?;
        socket.set_multicast_ttl_v4(8)?;
        Ok(Self { socket, source, unicast, sequences: std::collections::HashMap::new() })
    }

    fn to(&self, universe: u16) -> SocketAddr {
        SocketAddr::from((self.unicast.unwrap_or_else(|| group(universe)), PORT))
    }

    pub fn send(&mut self, universe: u16, frame: &crate::Frame) -> std::io::Result<()> {
        let seq = self.sequences.entry(universe).or_insert(0);
        *seq = seq.wrapping_add(1);
        let p = self.source.data(universe, *seq, frame);
        self.socket.send_to(&p, self.to(universe)).map(drop)
    }

    /// Announces the universes sent, as receivers expect every ten seconds.
    pub fn announce(&self, universes: &[u16]) -> std::io::Result<()> {
        let pages: Vec<&[u16]> = universes.chunks(512).collect();
        let last = pages.len().saturating_sub(1) as u8;
        for (i, page) in pages.iter().enumerate() {
            let p = self.source.discovery(i as u8, last, page);
            self.socket.send_to(&p, self.to(DISCOVERY_UNIVERSE))?;
        }
        Ok(())
    }
}

/// Listens on the discovery group for `wait` and returns every source heard.
pub fn discover(wait: std::time::Duration) -> std::io::Result<Vec<Seen>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT))?;
    socket.join_multicast_v4(&group(DISCOVERY_UNIVERSE), &Ipv4Addr::UNSPECIFIED)?;
    let end = std::time::Instant::now() + wait;
    let mut seen: Vec<Seen> = Vec::new();
    let mut buf = [0u8; 1144];
    while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
        socket.set_read_timeout(Some(left.max(std::time::Duration::from_millis(1))))?;
        let Ok(n) = socket.recv(&mut buf) else { break };
        if let Some(s) = read_discovery(&buf[..n]) {
            match seen.iter_mut().find(|o| o.cid == s.cid) {
                Some(o) => {
                    for u in s.universes {
                        if !o.universes.contains(&u) {
                            o.universes.push(u);
                        }
                    }
                }
                None => seen.push(s),
            }
        }
    }
    Ok(seen)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> Source {
        Source { cid: [7; 16], name: "Sugar".into(), priority: 100 }
    }

    #[test]
    fn a_data_packet_is_638_bytes_for_a_full_universe() {
        let p = source().data(1, 3, &[0; 512]);
        assert_eq!(p.len(), 638);
        assert_eq!(&p[16..18], &[0x72, 0x6e]);
        assert_eq!(&p[38..40], &[0x72, 0x58]);
        assert_eq!(p[108], 100);
        assert_eq!(p[111], 3);
        assert_eq!(&p[113..115], &[0, 1]);
        assert_eq!(&p[123..125], &[0x02, 0x01]);
    }

    #[test]
    fn a_data_packet_matches_one_built_by_hand() {
        let mut want = vec![0x00, 0x10, 0x00, 0x00];
        want.extend_from_slice(b"ASC-E1.17\0\0\0");
        want.extend_from_slice(&[0x70, 0x70, 0x00, 0x00, 0x00, 0x04]);
        want.extend_from_slice(&[7; 16]);
        want.extend_from_slice(&[0x70, 0x5a, 0x00, 0x00, 0x00, 0x02]);
        want.extend_from_slice(b"Sugar");
        want.extend_from_slice(&[0; 59]);
        // Priority, sync address, sequence, options, universe.
        want.extend_from_slice(&[100, 0x00, 0x00, 9, 0x00, 0x00, 0x05]);
        want.extend_from_slice(&[0x70, 0x0d, 0x02, 0xa1, 0x00, 0x00, 0x00, 0x01, 0x00, 0x03]);
        want.extend_from_slice(&[0x00, 0xff, 0x40]);
        assert_eq!(source().data(5, 9, &[255, 64]), want);
    }

    #[test]
    fn discovery_reads_back_what_was_announced() {
        let p = source().discovery(0, 0, &[9, 2, 4]);
        let seen = read_discovery(&p).unwrap();
        assert_eq!(seen.name, "Sugar");
        assert_eq!(seen.universes, vec![2, 4, 9]);
    }

    #[test]
    fn universes_map_to_their_groups() {
        assert_eq!(group(1), Ipv4Addr::new(239, 255, 0, 1));
        assert_eq!(group(DISCOVERY_UNIVERSE), Ipv4Addr::new(239, 255, 250, 214));
    }
}
