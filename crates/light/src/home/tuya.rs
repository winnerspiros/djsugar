//! Tuya (Smart Life) lamps, local protocol 3.3: framed packets over TCP 6668, JSON sealed with the device's local
//! key in AES-ECB. Lamps announce themselves on UDP 6667, sealed with a key every Tuya device shares.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::time::Duration;

use super::{Brand, Found, io_err, scaled, wire};
use super::{Lamp, Look};

const PORT: u16 = 6668;
const CONTROL: u32 = 7;

fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for b in data {
        c ^= u32::from(*b);
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

pub(crate) fn framed(seq: u32, cmd: u32, payload: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(24 + payload.len());
    p.extend_from_slice(&0x0000_55AAu32.to_be_bytes());
    p.extend_from_slice(&seq.to_be_bytes());
    p.extend_from_slice(&cmd.to_be_bytes());
    p.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
    p.extend_from_slice(payload);
    let crc = crc32(&p);
    p.extend_from_slice(&crc.to_be_bytes());
    p.extend_from_slice(&0x0000_AA55u32.to_be_bytes());
    p
}

pub fn discover(wait: Duration) -> Vec<Found> {
    let Ok(s) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 6667)) else { return Vec::new() };
    let key = wire::md5(&[b"yGAdlopoPVldABfn"]);
    wire::heard(&s, wait)
        .into_iter()
        .filter_map(|(from, b)| {
            let body = b.get(20..b.len().checked_sub(8)?)?;
            let plain = wire::ecb(&key, body, false)?;
            let v: serde_json::Value = serde_json::from_slice(&plain).ok()?;
            let id = v["gwId"].as_str()?.to_string();
            let ip = v["ip"].as_str().and_then(|s| s.parse().ok()).unwrap_or(from.ip());
            Some(Found { brand: Brand::Tuya, ip, port: PORT, name: format!("Tuya {id}"), id })
        })
        .collect()
}

#[derive(Debug)]
pub struct Tuya {
    name: String,
    link: TcpStream,
    id: String,
    key: [u8; 16],
    seq: u32,
}

impl Tuya {
    /// `id` from discovery, `key` the 16-character local key from the account.
    pub fn new(ip: IpAddr, name: &str, id: &str, key: &str) -> std::io::Result<Tuya> {
        let key: [u8; 16] = key.as_bytes().try_into().map_err(|_| io_err("a local key is 16 characters"))?;
        let link = TcpStream::connect_timeout(&SocketAddr::new(ip, PORT), Duration::from_secs(2))?;
        link.set_nodelay(true)?;
        link.set_nonblocking(true)?;
        Ok(Tuya { name: name.into(), link, id: id.into(), key, seq: 0 })
    }
}

/// Colour as the lamps take it: hue 0-360, saturation and value 0-1000, four hex digits each.
pub(crate) fn hsv_hex(look: Look) -> String {
    let (h, s, v) = look.color.hsv();
    let v = v * look.level.clamp(0.0, 1.0);
    format!("{:04x}{:04x}{:04x}", h.round() as u32 % 360, (s * 1000.0) as u32, scaled(v, 10, 1000))
}

pub(crate) fn control(key: &[u8; 16], id: &str, seq: u32, look: Look, t: u64) -> Vec<u8> {
    let dps = if look.is_off() {
        serde_json::json!({"20": false})
    } else {
        serde_json::json!({"20": true, "21": "colour", "24": hsv_hex(look)})
    };
    let json = serde_json::json!({"devId": id, "uid": id, "t": t.to_string(), "dps": dps}).to_string();
    let mut payload = b"3.3".to_vec();
    payload.extend_from_slice(&[0; 12]);
    payload.extend(wire::ecb(key, json.as_bytes(), true).unwrap_or_default());
    framed(seq, CONTROL, &payload)
}

impl Lamp for Tuya {
    fn name(&self) -> &str {
        &self.name
    }
    fn latency(&self) -> Duration {
        Brand::Tuya.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Tuya.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let look = looks.first().copied().unwrap_or(Look::OFF);
        self.seq += 1;
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut drain = [0u8; 256];
        while self.link.read(&mut drain).is_ok_and(|n| n > 0) {}
        self.link.write_all(&control(&self.key, &self.id, self.seq, look, t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::Rgb;

    #[test]
    fn crc_is_the_common_one() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn a_frame_opens_and_closes_with_the_marks() {
        let p = control(b"0123456789abcdef", "dev", 5, Look::new(Rgb::new(255, 0, 0), 1.0), 1);
        assert_eq!(&p[..4], &[0, 0, 0x55, 0xAA]);
        assert_eq!(&p[p.len() - 4..], &[0, 0, 0xAA, 0x55]);
        assert_eq!(u32::from_be_bytes([p[12], p[13], p[14], p[15]]) as usize, p.len() - 16);
        assert_eq!(&p[16..19], b"3.3");
        assert_eq!(hsv_hex(Look::new(Rgb::new(255, 0, 0), 1.0)), "000003e803e8");
    }
}
