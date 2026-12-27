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
    let mut d = Vec::with_capacity(frame.len() + 1);
    d.push(0);
    d.extend_from_slice(&frame[..frame.len().min(crate::SLOTS)]);
    pro_message(SEND_DMX, &d)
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
}

impl Serial {
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let port = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
        Ok(Self { port })
    }

    pub fn send(&mut self, frame: &crate::Frame) -> std::io::Result<()> {
        self.port.write_all(&pro_dmx(frame))
    }

    pub fn write_message(&mut self, label: u8, data: &[u8]) -> std::io::Result<()> {
        self.port.write_all(&pro_message(label, data))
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
}
