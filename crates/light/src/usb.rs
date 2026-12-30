//! USB DMX interfaces. Widgets speaking the framed "Pro" protocol (ENTTEC Pro, DMXKing)
//! show up as serial ports on desktops; on Android, and for the plain FTDI and uDMX
//! interfaces, the app's USB host layer runs the transfers listed here.

use std::io::Write;
use std::path::{Path, PathBuf};

const START: u8 = 0x7e;
const END: u8 = 0xe7;
/// Pro protocol message labels.
pub const SEND_DMX: u8 = 6;
pub const SEND_RDM: u8 = 7;
pub const SEND_RDM_DISCOVERY: u8 = 11;
pub const RECEIVED: u8 = 5;
/// Two-universe widgets (DMXKing ultraDMX Pro): DMX out of port A and port B.
pub const SEND_DMX_A: u8 = 100;
pub const SEND_DMX_B: u8 = 101;

/// A Pro protocol message.
pub fn pro_message(label: u8, data: &[u8]) -> Vec<u8> {
    let len = data.len().min(600) as u16;
    let mut p = vec![START, label];
    p.extend_from_slice(&len.to_le_bytes());
    p.extend_from_slice(&data[..usize::from(len)]);
    p.push(END);
    p
}

/// A Pro protocol DMX output message: start code zero, then the channels.
pub fn pro_dmx(frame: &[u8]) -> Vec<u8> {
    pro_dmx_with(SEND_DMX, frame)
}

/// A DMX output message under any send label, for widgets with more than one port.
pub fn pro_dmx_with(label: u8, frame: &[u8]) -> Vec<u8> {
    let mut d = Vec::with_capacity(frame.len() + 1);
    d.push(0);
    d.extend_from_slice(&frame[..frame.len().min(crate::SLOTS)]);
    pro_message(label, &d)
}

/// RDM through a Pro widget: the host layer writes a message and hands back what came in before a
/// short timeout (some tens of milliseconds), so discovery and addressing run on a USB line too.
pub struct ProLine<F: FnMut(&[u8]) -> Vec<u8>> {
    pub exchange: F,
    /// This controller's own RDM id.
    pub uid: crate::rdm::Uid,
    transaction: u8,
}

impl<F: FnMut(&[u8]) -> Vec<u8>> std::fmt::Debug for ProLine<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProLine").field("uid", &self.uid).finish()
    }
}

impl<F: FnMut(&[u8]) -> Vec<u8>> ProLine<F> {
    pub fn new(uid: crate::rdm::Uid, exchange: F) -> Self {
        Self { exchange, uid, transaction: 0 }
    }

    fn turn(&mut self) -> u8 {
        self.transaction = self.transaction.wrapping_add(1);
        self.transaction
    }

    fn received(bytes: &[u8]) -> Option<&[u8]> {
        let mut rest = bytes;
        while let Some((label, data, used)) = read_pro(rest) {
            if label == RECEIVED && !data.is_empty() {
                return Some(&data[1..]);
            }
            rest = &rest[used..];
        }
        None
    }
}

impl<F: FnMut(&[u8]) -> Vec<u8>> crate::rdm::Ask for ProLine<F> {
    fn ask(&mut self, packet: &[u8]) -> Option<Vec<u8>> {
        let reply = (self.exchange)(&pro_message(SEND_RDM, packet));
        let (_, pid, data) = crate::rdm::response(Self::received(&reply)?)?;
        (pid == u16::from_be_bytes([*packet.get(21)?, *packet.get(22)?])).then(|| data.to_vec())
    }

    fn uid(&self) -> crate::rdm::Uid {
        self.uid
    }

    fn next(&mut self) -> u8 {
        self.turn()
    }
}

impl<F: FnMut(&[u8]) -> Vec<u8>> crate::rdm::Line for ProLine<F> {
    fn branch(&mut self, lower: crate::rdm::Uid, upper: crate::rdm::Uid) -> crate::rdm::Answer {
        use crate::rdm::Answer;
        let reply = (self.exchange)(&pro_message(SEND_RDM_DISCOVERY, &crate::rdm::branch(self.uid, lower, upper)));
        match Self::received(&reply) {
            None => Answer::Silence,
            Some(d) => crate::rdm::branch_reply(d).map_or(Answer::Collision, Answer::One),
        }
    }

    fn mute(&mut self, uid: crate::rdm::Uid) -> bool {
        let t = self.turn();
        let p = crate::rdm::request(uid, self.uid, t, crate::rdm::Class::Discovery, crate::rdm::DISC_MUTE, &[]);
        crate::rdm::Ask::ask(self, &p).is_some()
    }

    fn unmute_all(&mut self) {
        let t = self.turn();
        let p = crate::rdm::request(
            crate::rdm::BROADCAST,
            self.uid,
            t,
            crate::rdm::Class::Discovery,
            crate::rdm::DISC_UN_MUTE,
            &[],
        );
        (self.exchange)(&pro_message(SEND_RDM, &p));
    }
}

/// Splits one complete Pro message off the front of `buf`: its label and data.
pub fn read_pro(buf: &[u8]) -> Option<(u8, &[u8], usize)> {
    let at = buf.iter().position(|&b| b == START)?;
    let b = &buf[at..];
    let len = usize::from(u16::from_le_bytes([*b.get(2)?, *b.get(3)?]));
    if *b.get(4 + len)? != END {
        return None;
    }
    Some((b[1], &b[4..4 + len], at + 5 + len))
}

/// The kinds of USB interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interface {
    /// Framed protocol: ENTTEC DMX USB Pro and Pro Mk2, DMXKing ultraDMX and eDMX USB.
    Pro,
    /// A bare FTDI chip the host drives at 250 kbaud with a break per frame (ENTTEC Open DMX).
    OpenDmx,
    /// The uDMX family, written with vendor control requests.
    Udmx,
}

/// USB vendor and product ids each interface comes as.
pub const IDS: &[(u16, u16, Interface)] = &[
    (0x0403, 0x6001, Interface::Pro),
    (0x0403, 0x6001, Interface::OpenDmx),
    (0x0403, 0x6015, Interface::Pro),
    (0x16c0, 0x05dc, Interface::Udmx),
];

/// One USB transfer for the host layer to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transfer {
    /// A host-to-device vendor control request.
    Control { request_type: u8, request: u8, value: u16, index: u16, data: Vec<u8> },
    /// Bytes for the first bulk OUT endpoint.
    Bulk(Vec<u8>),
}

fn ftdi(request: u8, value: u16) -> Transfer {
    Transfer::Control { request_type: 0x40, request, value, index: 0, data: Vec::new() }
}

const FTDI_RESET: u8 = 0;
const FTDI_FLOW: u8 = 2;
const FTDI_BAUD: u8 = 3;
const FTDI_DATA: u8 = 4;
/// Eight data bits, no parity, two stop bits.
const EIGHT_N_TWO: u16 = 0x1008;
const BREAK: u16 = 0x4000;

/// Transfers that ready an FTDI-based interface after it is opened.
pub fn setup(interface: Interface) -> Vec<Transfer> {
    match interface {
        Interface::Udmx => Vec::new(),
        Interface::Pro => vec![ftdi(FTDI_RESET, 0), ftdi(FTDI_FLOW, 0)],
        Interface::OpenDmx => vec![
            ftdi(FTDI_RESET, 0),
            ftdi(FTDI_RESET, 1),
            ftdi(FTDI_RESET, 2),
            ftdi(FTDI_BAUD, 12),
            ftdi(FTDI_DATA, EIGHT_N_TWO),
            ftdi(FTDI_FLOW, 0),
        ],
    }
}

/// Transfers that put one frame on the wire.
pub fn send(interface: Interface, frame: &crate::Frame) -> Vec<Transfer> {
    match interface {
        Interface::Pro => vec![Transfer::Bulk(pro_dmx(frame))],
        Interface::OpenDmx => {
            let mut data = vec![0u8];
            data.extend_from_slice(frame);
            vec![ftdi(FTDI_DATA, EIGHT_N_TWO | BREAK), ftdi(FTDI_DATA, EIGHT_N_TWO), Transfer::Bulk(data)]
        }
        Interface::Udmx => vec![Transfer::Control {
            request_type: 0x40,
            request: 2,
            value: crate::SLOTS as u16,
            index: 0,
            data: frame.to_vec(),
        }],
    }
}

/// A Pro protocol widget opened as a serial port.
#[derive(Debug)]
pub struct Serial {
    port: std::fs::File,
    label: u8,
}

impl Serial {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let port = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
        Ok(Self { port, label: SEND_DMX })
    }

    /// Opens one port of a two-universe widget: 0 for A, 1 for B.
    pub fn open_port(path: &Path, which: u8) -> std::io::Result<Self> {
        let mut s = Self::open(path)?;
        s.label = if which == 0 { SEND_DMX_A } else { SEND_DMX_B };
        Ok(s)
    }

    pub fn send(&mut self, frame: &crate::Frame) -> std::io::Result<()> {
        self.port.write_all(&pro_dmx_with(self.label, frame))
    }

    pub fn write_message(&mut self, label: u8, data: &[u8]) -> std::io::Result<()> {
        self.port.write_all(&pro_message(label, data))
    }

    /// Opens a widget for RDM, its reads giving up at once when nothing has come.
    pub fn open_rdm(path: &Path) -> std::io::Result<Self> {
        let mut o = std::fs::OpenOptions::new();
        o.read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.custom_flags(if cfg!(target_os = "macos") { 0x4 } else { 0o4000 });
        }
        #[cfg(not(unix))]
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            format!("RDM on {} needs a Unix serial port", path.display()),
        ));
        #[cfg(unix)]
        Ok(Self { port: o.open(path)?, label: SEND_DMX })
    }

    /// Writes one message and gathers what comes back until a whole message has or `wait` ends.
    pub fn exchange(&mut self, message: &[u8], wait: std::time::Duration) -> Vec<u8> {
        use std::io::Read;
        let mut got = Vec::new();
        if self.port.write_all(message).is_err() {
            return got;
        }
        let end = std::time::Instant::now() + wait;
        let mut buf = [0u8; 600];
        while std::time::Instant::now() < end && read_pro(&got).is_none() {
            match self.port.read(&mut buf) {
                Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
                _ => std::thread::sleep(std::time::Duration::from_millis(2)),
            }
        }
        got
    }
}

/// Serial ports a USB widget may be on.
pub fn ports() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    {
        let prefixes: &[&str] =
            if cfg!(target_os = "macos") { &["cu.usbserial", "cu.usbmodem"] } else { &["ttyUSB", "ttyACM"] };
        for e in std::fs::read_dir("/dev").into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if prefixes.iter().any(|p| name.starts_with(p)) {
                out.push(e.path());
            }
        }
    }
    #[cfg(windows)]
    for n in 1..=32 {
        let p = PathBuf::from(format!(r"\\.\COM{n}"));
        if std::fs::OpenOptions::new().read(true).write(true).open(&p).is_ok() {
            out.push(p);
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pro_frame_is_wrapped_and_read_back() {
        let mut frame = [0u8; crate::SLOTS];
        frame[0] = 9;
        let m = pro_dmx(&frame);
        assert_eq!(&m[..5], &[0x7e, 6, 0x01, 0x02, 0]);
        assert_eq!(m.len(), 518);
        let (label, data, used) = read_pro(&m).unwrap();
        assert_eq!((label, data[1], used), (6, 9, 518));
        assert_eq!(read_pro(&m[..100]), None);
    }

    #[test]
    fn a_bare_ftdi_frame_starts_with_a_break() {
        let t = send(Interface::OpenDmx, &[0; crate::SLOTS]);
        assert_eq!(t.len(), 3);
        assert!(matches!(t[0], Transfer::Control { value: 0x5008, .. }));
        assert!(matches!(&t[2], Transfer::Bulk(d) if d.len() == 513));
    }

    #[test]
    fn rdm_discovery_runs_over_a_pro_widget() {
        use crate::rdm::{Line, Uid, discover, encode_branch_reply};
        let devices: Vec<Uid> = vec![0x4a4c_0000_0005, 0x4a4c_0000_0009];
        let mut muted: Vec<Uid> = Vec::new();
        let mut line = ProLine::new(0x7a70_0000_0001, |m: &[u8]| {
            let (label, data, _) = read_pro(m).unwrap();
            let lower = |d: &[u8], at: usize| d[at..at + 6].iter().fold(0, |u, &b| (u << 8) | Uid::from(b));
            let answer = |d: Vec<u8>| {
                let mut r = vec![0];
                r.extend(d);
                pro_message(RECEIVED, &r)
            };
            if label == SEND_RDM_DISCOVERY {
                let (lo, hi) = (lower(data, 24), lower(data, 30));
                let hits: Vec<_> = devices.iter().filter(|u| (lo..=hi).contains(*u) && !muted.contains(u)).collect();
                return match hits.as_slice() {
                    [] => Vec::new(),
                    [u] => answer(encode_branch_reply(**u)),
                    _ => answer(vec![0xfe, 0xaa, 0x13, 0x77]),
                };
            }
            let to = lower(data, 3);
            match u16::from_be_bytes([data[21], data[22]]) {
                crate::rdm::DISC_MUTE if devices.contains(&to) => {
                    muted.push(to);
                    answer(crate::rdm::request(1, to, 0, crate::rdm::Class::Discovery, crate::rdm::DISC_MUTE, &[0, 0]))
                }
                crate::rdm::DISC_UN_MUTE => {
                    muted.clear();
                    Vec::new()
                }
                _ => Vec::new(),
            }
        });
        assert_eq!(discover(&mut line), devices);
        assert!(!line.mute(0x1234));
    }

    #[test]
    fn the_second_port_has_its_own_label() {
        assert_eq!(pro_dmx_with(SEND_DMX_B, &[1, 2])[1], 101);
    }
}
