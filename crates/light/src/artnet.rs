//! Art-Net 4: DMX frames, node polling and timecode over UDP port 6454.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};

/// The UDP port every Art-Net node listens on.
pub const PORT: u16 = 6454;
const ID: &[u8; 8] = b"Art-Net\0";
const VERSION: u16 = 14;
const OP_POLL: u16 = 0x2000;
const OP_POLL_REPLY: u16 = 0x2100;
const OP_DMX: u16 = 0x5000;
const OP_TIMECODE: u16 = 0x9700;
const OP_TOD_REQUEST: u16 = 0x8000;
const OP_TOD_DATA: u16 = 0x8100;
const OP_TOD_CONTROL: u16 = 0x8200;
const OP_RDM: u16 = 0x8300;

/// A 15-bit Art-Net port address: net (7 bits), subnet (4) and universe (4).
pub fn port_address(net: u8, subnet: u8, universe: u8) -> u16 {
    (u16::from(net & 0x7f) << 8) | (u16::from(subnet & 0x0f) << 4) | u16::from(universe & 0x0f)
}

fn header(op: u16) -> Vec<u8> {
    let mut p = ID.to_vec();
    p.extend_from_slice(&op.to_le_bytes());
    p
}

/// An ArtDmx packet carrying `data` (2..=512 channels, padded to an even length).
pub fn dmx(sequence: u8, address: u16, data: &[u8]) -> Vec<u8> {
    let mut len = data.len().clamp(2, crate::SLOTS);
    len += len % 2;
    let mut p = header(OP_DMX);
    p.extend_from_slice(&VERSION.to_be_bytes());
    p.push(sequence);
    p.push(0);
    p.extend_from_slice(&(address & 0x7fff).to_le_bytes());
    p.extend_from_slice(&(len as u16).to_be_bytes());
    let start = p.len();
    p.resize(start + len, 0);
    let n = data.len().min(len);
    p[start..start + n].copy_from_slice(&data[..n]);
    p
}

/// An ArtPoll asking every node to answer with an ArtPollReply.
pub fn poll() -> Vec<u8> {
    let mut p = header(OP_POLL);
    p.extend_from_slice(&VERSION.to_be_bytes());
    p.extend_from_slice(&[0x02, 0x00]);
    p
}

/// Frame rates Art-Net timecode carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rate {
    Film,
    Ebu,
    Drop,
    Smpte,
}

/// An ArtTimeCode packet for hours:minutes:seconds:frames.
pub fn timecode(rate: Rate, hours: u8, minutes: u8, seconds: u8, frames: u8) -> Vec<u8> {
    let mut p = header(OP_TIMECODE);
    p.extend_from_slice(&VERSION.to_be_bytes());
    p.extend_from_slice(&[0, 0, frames, seconds, minutes, hours, rate as u8]);
    p
}

/// An ArtTodRequest asking nodes for the RDM devices they found on these port addresses (same net).
pub fn tod_request(addresses: &[u16]) -> Vec<u8> {
    let mut p = header(OP_TOD_REQUEST);
    p.extend_from_slice(&VERSION.to_be_bytes());
    p.resize(21, 0);
    let net = addresses.first().map_or(0, |a| (a >> 8) as u8 & 0x7f);
    let list: Vec<u8> = addresses.iter().filter(|a| (*a >> 8) as u8 & 0x7f == net).take(32).map(|a| *a as u8).collect();
    p.extend_from_slice(&[net, 0, list.len() as u8]);
    p.extend_from_slice(&list);
    p
}

/// An ArtTodControl telling a node to run RDM discovery again on one port address.
pub fn tod_flush(address: u16) -> Vec<u8> {
    let mut p = header(OP_TOD_CONTROL);
    p.extend_from_slice(&VERSION.to_be_bytes());
    p.resize(21, 0);
    p.extend_from_slice(&[(address >> 8) as u8 & 0x7f, 0x01, address as u8]);
    p
}

/// The port address and device ids in one ArtTodData block.
pub fn tod_data(p: &[u8]) -> Option<(u16, Vec<crate::rdm::Uid>)> {
    if p.len() < 28 || &p[..8] != ID || u16::from_le_bytes([p[8], p[9]]) != OP_TOD_DATA {
        return None;
    }
    let address = (u16::from(p[21] & 0x7f) << 8) | u16::from(p[23]);
    let n = usize::from(p[27]);
    let uids =
        p[28..].as_chunks::<6>().0.iter().take(n).map(|c| c.iter().fold(0, |u, &b| (u << 8) | u64::from(b))).collect();
    Some((address, uids))
}

/// An ArtRdm carrying one RDM packet (start code included) to a port address.
pub fn rdm(address: u16, packet: &[u8]) -> Vec<u8> {
    let mut p = header(OP_RDM);
    p.extend_from_slice(&VERSION.to_be_bytes());
    p.push(1);
    p.resize(21, 0);
    p.extend_from_slice(&[(address >> 8) as u8 & 0x7f, 0, address as u8]);
    p.extend_from_slice(packet.strip_prefix(&[0xcc]).unwrap_or(packet));
    p
}

/// The port address and RDM packet (start code put back) of an ArtRdm.
pub fn read_rdm(p: &[u8]) -> Option<(u16, Vec<u8>)> {
    if p.len() < 25 || &p[..8] != ID || u16::from_le_bytes([p[8], p[9]]) != OP_RDM {
        return None;
    }
    let mut packet = vec![0xcc];
    packet.extend_from_slice(&p[24..]);
    Some(((u16::from(p[21] & 0x7f) << 8) | u16::from(p[23]), packet))
}

/// RDM through one port of an Art-Net node: its device list asked for, then requests sent one by one.
#[derive(Debug)]
pub struct RdmNet {
    socket: UdpSocket,
    node: SocketAddr,
    pub address: u16,
    transaction: u8,
}

impl RdmNet {
    pub fn open(node: Ipv4Addr, address: u16) -> std::io::Result<Self> {
        let socket =
            UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT)).or_else(|_| UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)))?;
        Ok(Self { socket, node: SocketAddr::from((node, PORT)), address, transaction: 0 })
    }

    fn heard(&self, wait: std::time::Duration, mut keep: impl FnMut(&[u8]) -> bool) {
        let end = std::time::Instant::now() + wait;
        let mut buf = [0u8; 1024];
        while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
            if self.socket.set_read_timeout(Some(left.max(std::time::Duration::from_millis(1)))).is_err() {
                return;
            }
            match self.socket.recv(&mut buf) {
                Ok(n) if !keep(&buf[..n]) => return,
                Ok(_) => {}
                Err(_) => return,
            }
        }
    }

    /// The devices the node found on its port, asked for and gathered within `wait`.
    pub fn devices(&self, wait: std::time::Duration) -> std::io::Result<Vec<crate::rdm::Uid>> {
        self.socket.send_to(&tod_request(&[self.address]), self.node)?;
        let mut found = Vec::new();
        self.heard(wait, |p| {
            if let Some((a, uids)) = tod_data(p)
                && a == self.address
            {
                for u in uids {
                    if !found.contains(&u) {
                        found.push(u);
                    }
                }
            }
            true
        });
        found.sort_unstable();
        Ok(found)
    }
}

impl crate::rdm::Ask for RdmNet {
    fn ask(&mut self, packet: &[u8]) -> Option<Vec<u8>> {
        self.socket.send_to(&rdm(self.address, packet), self.node).ok()?;
        let want = u16::from_be_bytes([*packet.get(21)?, *packet.get(22)?]);
        let mut got = None;
        self.heard(std::time::Duration::from_millis(800), |p| {
            let answer = read_rdm(p).filter(|(a, _)| *a == self.address);
            if let Some((_, packet)) = answer
                && let Some((_, pid, data)) = crate::rdm::response(&packet)
                && pid == want
            {
                got = Some(data.to_vec());
                return false;
            }
            true
        });
        got
    }

    fn uid(&self) -> crate::rdm::Uid {
        crate::rdm::CONTROLLER
    }

    fn next(&mut self) -> u8 {
        self.transaction = self.transaction.wrapping_add(1);
        self.transaction
    }
}

/// A node that answered a poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub ip: Ipv4Addr,
    pub short_name: String,
    pub long_name: String,
    /// Port addresses of its outputs.
    pub outputs: Vec<u16>,
}

fn text(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// Reads an ArtPollReply; None for any other packet.
pub fn poll_reply(p: &[u8]) -> Option<Node> {
    if p.len() < 207 || &p[..8] != ID || u16::from_le_bytes([p[8], p[9]]) != OP_POLL_REPLY {
        return None;
    }
    let ip = Ipv4Addr::new(p[10], p[11], p[12], p[13]);
    let net = p[18];
    let sub = p[19];
    let ports = usize::from(p[173].min(4));
    let outputs = (0..ports).filter(|&i| p[174 + i] & 0x80 != 0).map(|i| port_address(net, sub, p[190 + i])).collect();
    Some(Node { ip, short_name: text(&p[26..44]), long_name: text(&p[44..108]), outputs })
}

/// Sends universes to one node (unicast) or to the broadcast address.
#[derive(Debug)]
pub struct Sender {
    socket: UdpSocket,
    to: SocketAddr,
    sequence: u8,
}

impl Sender {
    pub fn new(to: Ipv4Addr) -> std::io::Result<Self> {
        let socket = crate::home::wire::udp()?;
        Ok(Self { socket, to: SocketAddr::from((to, PORT)), sequence: 0 })
    }

    pub fn send(&mut self, address: u16, frame: &crate::Frame) -> std::io::Result<()> {
        self.sequence = self.sequence.checked_add(1).unwrap_or(1);
        self.socket.send_to(&dmx(self.sequence, address, frame), self.to)?;
        Ok(())
    }

    pub fn send_raw(&self, packet: &[u8]) -> std::io::Result<()> {
        self.socket.send_to(packet, self.to).map(drop)
    }
}

/// Broadcasts a poll and gathers the replies that arrive within `wait`.
pub fn discover(wait: std::time::Duration) -> std::io::Result<Vec<Node>> {
    let socket =
        UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT)).or_else(|_| UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)))?;
    socket.set_broadcast(true)?;
    socket.send_to(&poll(), (Ipv4Addr::BROADCAST, PORT))?;
    let end = std::time::Instant::now() + wait;
    let mut nodes: Vec<Node> = Vec::new();
    let mut buf = [0u8; 1024];
    while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
        socket.set_read_timeout(Some(left.max(std::time::Duration::from_millis(1))))?;
        match socket.recv(&mut buf) {
            Ok(n) => {
                if let Some(node) = poll_reply(&buf[..n])
                    && !nodes.contains(&node)
                {
                    nodes.push(node);
                }
            }
            Err(_) => break,
        }
    }
    Ok(nodes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dmx_packet_has_the_published_layout() {
        let p = dmx(7, port_address(1, 2, 3), &[255, 128, 1]);
        assert_eq!(&p[..8], b"Art-Net\0");
        assert_eq!(&p[8..10], &[0x00, 0x50]);
        assert_eq!(&p[10..12], &[0, 14]);
        assert_eq!(p[12], 7);
        assert_eq!(&p[14..16], &[0x23, 0x01]);
        assert_eq!(&p[16..18], &[0, 4]);
        assert_eq!(&p[18..], &[255, 128, 1, 0]);
    }

    #[test]
    fn a_dmx_packet_matches_one_built_by_hand() {
        let want = [
            b'A', b'r', b't', b'-', b'N', b'e', b't', 0, // ID
            0x00, 0x50, // OpDmx, low byte first
            0x00, 0x0e, // protocol 14
            0x01, 0x00, // sequence, physical
            0x12, 0x01, // SubUni, Net: net 1, subnet 1, universe 2
            0x00, 0x04, // length, high byte first
            0xff, 0x00, 0x80, 0x00,
        ];
        assert_eq!(dmx(1, port_address(1, 1, 2), &[255, 0, 128]), want);
    }

    #[test]
    fn a_poll_reply_names_the_node_and_its_outputs() {
        let mut p = vec![0u8; 239];
        p[..8].copy_from_slice(ID);
        p[8..10].copy_from_slice(&OP_POLL_REPLY.to_le_bytes());
        p[10..14].copy_from_slice(&[10, 0, 0, 9]);
        p[18] = 0;
        p[19] = 1;
        p[26..30].copy_from_slice(b"Node");
        p[173] = 2;
        p[174] = 0x80;
        p[175] = 0x80;
        p[190] = 0;
        p[191] = 5;
        let node = poll_reply(&p).unwrap();
        assert_eq!(node.ip, Ipv4Addr::new(10, 0, 0, 9));
        assert_eq!(node.short_name, "Node");
        assert_eq!(node.outputs, vec![0x10, 0x15]);
    }

    #[test]
    fn timecode_carries_the_fields_in_order() {
        let p = timecode(Rate::Smpte, 1, 2, 3, 4);
        assert_eq!(&p[14..], &[4, 3, 2, 1, 3]);
    }

    #[test]
    fn rdm_rides_inside_art_net_and_comes_back_out() {
        let packet = crate::rdm::get(0x0102_0304_0506, 7, 1, crate::rdm::DEVICE_INFO);
        let wrapped = rdm(port_address(1, 2, 3), &packet);
        assert_eq!(wrapped[24], 0x01);
        assert_eq!(read_rdm(&wrapped), Some((0x0123, packet)));
    }

    #[test]
    fn a_table_of_devices_lists_every_id() {
        let mut p = header(OP_TOD_DATA);
        p.resize(28, 0);
        p[21] = 1;
        p[23] = 0x23;
        p[27] = 2;
        p.extend_from_slice(&[0, 1, 0, 0, 0, 9, 0x4a, 0x4c, 0, 0, 0, 1]);
        assert_eq!(tod_data(&p), Some((0x0123, vec![0x0001_0000_0009, 0x4a4c_0000_0001])));
        let q = tod_request(&[0x0123, 0x0124]);
        assert_eq!(&q[21..], &[1, 0, 2, 0x23, 0x24]);
    }
}
