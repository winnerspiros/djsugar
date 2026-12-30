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

pub const SUPPORTED_PARAMETERS: u16 = 0x0050;
pub const DEVICE_MODEL_DESCRIPTION: u16 = 0x0080;
pub const MANUFACTURER_LABEL: u16 = 0x0081;
pub const SOFTWARE_VERSION_LABEL: u16 = 0x00c0;
pub const DMX_PERSONALITY: u16 = 0x00e0;
pub const DMX_PERSONALITY_DESCRIPTION: u16 = 0x00e1;
pub const SENSOR_DEFINITION: u16 = 0x0200;
pub const SENSOR_VALUE: u16 = 0x0201;
pub const DEVICE_HOURS: u16 = 0x0400;
pub const LAMP_HOURS: u16 = 0x0401;
pub const RESET_DEVICE: u16 = 0x1001;

/// What a responder says about itself in DEVICE_INFO.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceInfo {
    pub model: u16,
    pub category: u16,
    pub software: u32,
    pub footprint: u16,
    /// One-based personality in use and how many it has.
    pub personality: u8,
    pub personalities: u8,
    /// One-based start address; 0xffff when it takes no DMX.
    pub address: u16,
    pub sensors: u8,
}

impl DeviceInfo {
    pub fn read(d: &[u8]) -> Option<Self> {
        let w = |i: usize| Some(u16::from_be_bytes([*d.get(i)?, *d.get(i + 1)?]));
        Some(Self {
            model: w(2)?,
            category: w(4)?,
            software: u32::from_be_bytes(d.get(6..10)?.try_into().ok()?),
            footprint: w(10)?,
            personality: *d.get(12)?,
            personalities: *d.get(13)?,
            address: w(14)?,
            sensors: *d.get(18)?,
        })
    }
}

/// A SET of the start address.
pub fn set_address(to: Uid, from: Uid, transaction: u8, address: u16) -> Vec<u8> {
    request(to, from, transaction, Class::Set, DMX_START_ADDRESS, &address.clamp(1, 512).to_be_bytes())
}

/// A SET of the personality (one-based), which changes the channel count.
pub fn set_personality(to: Uid, from: Uid, transaction: u8, personality: u8) -> Vec<u8> {
    request(to, from, transaction, Class::Set, DMX_PERSONALITY, &[personality.max(1)])
}

/// Turns the identify light on or off.
pub fn identify(to: Uid, from: Uid, transaction: u8, on: bool) -> Vec<u8> {
    request(to, from, transaction, Class::Set, IDENTIFY_DEVICE, &[u8::from(on)])
}

/// A GET with no data.
pub fn get(to: Uid, from: Uid, transaction: u8, pid: u16) -> Vec<u8> {
    request(to, from, transaction, Class::Get, pid, &[])
}

/// Text answers (labels, model, software) with trailing zeros dropped.
pub fn text(d: &[u8]) -> String {
    String::from_utf8_lossy(d).trim_end_matches('\0').trim().to_string()
}

/// Personality number, footprint and name from a DMX_PERSONALITY_DESCRIPTION answer.
pub fn personality_description(d: &[u8]) -> Option<(u8, u16, String)> {
    Some((*d.first()?, u16::from_be_bytes([*d.get(1)?, *d.get(2)?]), text(d.get(3..)?)))
}

/// This controller's own id: the development manufacturer code, as gear that is not registered uses.
pub const CONTROLLER: Uid = 0x7fff_0d15_0001;

/// A line that carries RDM requests to single devices and brings their answers back.
pub trait Ask {
    /// Sends one request and returns the parameter data of a matching answer.
    fn ask(&mut self, packet: &[u8]) -> Option<Vec<u8>>;
    fn uid(&self) -> Uid;
    /// The next transaction number.
    fn next(&mut self) -> u8;

    fn read(&mut self, to: Uid, pid: u16) -> Option<Vec<u8>> {
        let (from, t) = (self.uid(), self.next());
        self.ask(&get(to, from, t, pid))
    }

    fn device_info(&mut self, to: Uid) -> Option<DeviceInfo> {
        DeviceInfo::read(&self.read(to, DEVICE_INFO)?)
    }

    fn set_address(&mut self, to: Uid, address: u16) -> bool {
        let (from, t) = (self.uid(), self.next());
        self.ask(&set_address(to, from, t, address)).is_some()
    }

    fn set_personality(&mut self, to: Uid, personality: u8) -> bool {
        let (from, t) = (self.uid(), self.next());
        self.ask(&set_personality(to, from, t, personality)).is_some()
    }

    fn identify(&mut self, to: Uid, on: bool) -> bool {
        let (from, t) = (self.uid(), self.next());
        self.ask(&identify(to, from, t, on)).is_some()
    }
}

/// Start addresses for found devices, packed one after another from `first` and never across a universe.
/// Devices that cannot fit are left out.
pub fn plan_addresses(devices: &[(Uid, u16)], first: u16) -> Vec<(Uid, u16)> {
    let mut at = first.clamp(1, 512);
    let mut out = Vec::new();
    for &(uid, footprint) in devices {
        if footprint == 0 {
            continue;
        }
        if u32::from(at) + u32::from(footprint) - 1 > 512 {
            continue;
        }
        out.push((uid, at));
        at += footprint;
        if at > 512 {
            at = 512;
        }
    }
    out
}

/// The library mode matching what a device reports: same name if any, else the same channel count.
pub fn mode_for(def: &crate::fixture::Definition, footprint: u16, name: &str) -> Option<usize> {
    let squash = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    let by_name = def.modes.iter().position(|m| {
        !name.is_empty() && squash(&m.name) == squash(name) && m.channels.len() == usize::from(footprint)
    });
    by_name.or_else(|| def.modes.iter().position(|m| m.channels.len() == usize::from(footprint)))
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

    #[test]
    fn device_info_reads_its_footprint_and_address() {
        let mut d = vec![1, 0, 0, 7, 1, 1, 0, 0, 0, 3, 0, 16, 2, 4, 0, 33, 0, 0, 1];
        let i = DeviceInfo::read(&d).unwrap();
        assert_eq!((i.model, i.footprint, i.personality, i.personalities, i.address, i.sensors), (7, 16, 2, 4, 33, 1));
        d.truncate(10);
        assert_eq!(DeviceInfo::read(&d), None);
    }

    #[test]
    fn found_devices_get_addresses_one_after_another() {
        let plan = plan_addresses(&[(1, 16), (2, 0), (3, 500), (4, 8)], 1);
        assert_eq!(plan, [(1, 1), (4, 17)]);
    }

    #[test]
    fn a_set_address_carries_the_new_start() {
        let p = set_address(5, 6, 1, 101);
        let (_, pid, data) = response(&p).unwrap();
        assert_eq!((pid, data), (DMX_START_ADDRESS, &[0u8, 101][..]));
        assert_eq!(p[20], Class::Set as u8);
    }
}
