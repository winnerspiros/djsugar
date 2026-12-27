//! RDM (E1.20): packets and the binary-search discovery of responder ids on a DMX line.

/// A 48-bit RDM id: manufacturer (16 bits) then device (32 bits).
pub type Uid = u64;
pub const BROADCAST: Uid = 0xffff_ffff_ffff;
const START: u8 = 0xcc;
const SUB_START: u8 = 0x01;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Discovery = 0x10,
    Get = 0x20,
    Set = 0x30,
}

pub const DISC_UNIQUE_BRANCH: u16 = 0x0001;
pub const DISC_MUTE: u16 = 0x0002;
pub const DISC_UN_MUTE: u16 = 0x0003;
pub const DEVICE_INFO: u16 = 0x0060;
pub const DEVICE_LABEL: u16 = 0x0082;
pub const DMX_START_ADDRESS: u16 = 0x00f0;
pub const IDENTIFY_DEVICE: u16 = 0x1000;

fn uid_bytes(u: Uid) -> [u8; 6] {
    let b = u.to_be_bytes();
    [b[2], b[3], b[4], b[5], b[6], b[7]]
}

fn uid_from(b: &[u8]) -> Uid {
    b.iter().take(6).fold(0, |u, &x| (u << 8) | Uid::from(x))
}

/// A request packet, checksum included.
pub fn request(to: Uid, from: Uid, transaction: u8, class: Class, pid: u16, data: &[u8]) -> Vec<u8> {
    let data = &data[..data.len().min(231)];
    let mut p = vec![START, SUB_START, 24 + data.len() as u8];
    p.extend_from_slice(&uid_bytes(to));
    p.extend_from_slice(&uid_bytes(from));
    p.extend_from_slice(&[transaction, 1, 0, 0, 0, class as u8]);
    p.extend_from_slice(&pid.to_be_bytes());
    p.push(data.len() as u8);
    p.extend_from_slice(data);
    let sum: u16 = p.iter().map(|&b| u16::from(b)).fold(0, u16::wrapping_add);
    p.extend_from_slice(&sum.to_be_bytes());
    p
}

/// The id range a unique-branch request asks about.
pub fn branch(from: Uid, lower: Uid, upper: Uid) -> Vec<u8> {
    let mut d = uid_bytes(lower).to_vec();
    d.extend_from_slice(&uid_bytes(upper));
    request(BROADCAST, from, 0, Class::Discovery, DISC_UNIQUE_BRANCH, &d)
}

/// A response packet's parameter id and data, when its checksum holds.
pub fn response(p: &[u8]) -> Option<(Uid, u16, &[u8])> {
    let len = usize::from(*p.get(2)?);
    if p.first() != Some(&START) || len < 24 || p.len() < len + 2 {
        return None;
    }
    let sum: u16 = p[..len].iter().map(|&b| u16::from(b)).fold(0, u16::wrapping_add);
    if sum != u16::from_be_bytes([p[len], p[len + 1]]) {
        return None;
    }
    Some((uid_from(&p[9..15]), u16::from_be_bytes([p[21], p[22]]), &p[24..len]))
}

/// Decodes a reply to a unique-branch request; None for silence or a collision.
pub fn branch_reply(p: &[u8]) -> Option<Uid> {
    let at = p.iter().position(|&b| b == 0xaa)? + 1;
    let e = p.get(at..at + 16)?;
    let bytes: Vec<u8> = e.as_chunks::<2>().0.iter().map(|c| c[0] & c[1]).collect();
    let sum: u16 = e[..12].iter().map(|&b| u16::from(b)).fold(0, u16::wrapping_add);
    (u16::from_be_bytes([bytes[6], bytes[7]]) == sum).then(|| uid_from(&bytes[..6]))
}

/// Encodes a responder's reply to a unique-branch request.
pub fn encode_branch_reply(uid: Uid) -> Vec<u8> {
    let mut p = vec![0xfe; 7];
    p.push(0xaa);
    let enc: Vec<u8> = uid_bytes(uid).iter().flat_map(|&b| [b | 0xaa, b | 0x55]).collect();
    let sum: u16 = enc.iter().map(|&b| u16::from(b)).fold(0, u16::wrapping_add);
    p.extend_from_slice(&enc);
    p.extend(sum.to_be_bytes().iter().flat_map(|&b| [b | 0xaa, b | 0x55]));
    p
}

/// What a line answers to a branch question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Silence,
    One(Uid),
    Collision,
}

/// A DMX line that can ask the discovery questions (a USB widget, an Art-Net node).
pub trait Line {
    fn branch(&mut self, lower: Uid, upper: Uid) -> Answer;
    fn mute(&mut self, uid: Uid) -> bool;
    fn unmute_all(&mut self);
}

/// Finds every responder on a line by halving the id space at each collision.
pub fn discover(line: &mut dyn Line) -> Vec<Uid> {
    line.unmute_all();
    let mut found = Vec::new();
    let mut todo = vec![(0, BROADCAST - 1)];
    while let Some((lo, hi)) = todo.pop() {
        match line.branch(lo, hi) {
            Answer::Silence => {}
            Answer::One(u) => {
                if line.mute(u) {
                    if !found.contains(&u) {
                        found.push(u);
                    }
                    todo.push((lo, hi));
                }
            }
            Answer::Collision if lo < hi => {
                let mid = lo + (hi - lo) / 2;
                todo.push((mid + 1, hi));
                todo.push((lo, mid));
            }
            Answer::Collision => {}
        }
    }
    found.sort_unstable();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Bench {
        devices: Vec<Uid>,
        muted: Vec<Uid>,
    }

    impl Line for Bench {
        fn branch(&mut self, lower: Uid, upper: Uid) -> Answer {
            let hits: Vec<Uid> = self
                .devices
                .iter()
                .copied()
                .filter(|u| (lower..=upper).contains(u) && !self.muted.contains(u))
                .collect();
            match hits.as_slice() {
                [] => Answer::Silence,
                [u] => branch_reply(&encode_branch_reply(*u)).map_or(Answer::Collision, Answer::One),
                _ => Answer::Collision,
            }
        }
        fn mute(&mut self, uid: Uid) -> bool {
            self.muted.push(uid);
            true
        }
        fn unmute_all(&mut self) {
            self.muted.clear();
        }
    }

    #[test]
    fn every_responder_is_found() {
        let devices = vec![0x4a4c_0000_0001, 0x4a4c_0000_0002, 0x0001_8000_0000, 0x7fff_ffff_fffe];
        let mut bench = Bench { devices: devices.clone(), muted: Vec::new() };
        let mut want = devices;
        want.sort_unstable();
        assert_eq!(discover(&mut bench), want);
    }

    #[test]
    fn a_request_checks_out() {
        let p = request(0x0102_0304_0506, 0x0a0b_0c0d_0e0f, 3, Class::Get, DEVICE_INFO, &[]);
        assert_eq!(p.len(), 26);
        assert_eq!(p[2], 24);
        let (from, pid, data) = response(&p).unwrap();
        assert_eq!((from, pid, data.len()), (0x0a0b_0c0d_0e0f, DEVICE_INFO, 0));
    }
}
