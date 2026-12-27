//! Xiaomi Mi Home lamps over miIO: UDP 54321, packets sealed with the device's 16-byte token (shown in the
//! maker's cloud account). A hello gives the device id and its clock, which every packet must carry.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use super::{Brand, Found, io_err, scaled, wire};
use super::{Lamp, Look};

const PORT: u16 = 54321;

fn hello() -> [u8; 32] {
    let mut p = [0xFF; 32];
    p[..4].copy_from_slice(&[0x21, 0x31, 0x00, 0x20]);
    p
}

pub fn discover(wait: Duration) -> Vec<Found> {
    let Ok(s) = wire::udp() else { return Vec::new() };
    wire::gather(&s, &hello(), (wire::BROADCAST, PORT).into(), wait)
        .into_iter()
        .filter(|(_, b)| b.len() >= 32 && b[..2] == [0x21, 0x31])
        .map(|(from, b)| {
            let id = u32::from_be_bytes([b[8], b[9], b[10], b[11]]).to_string();
            Found { brand: Brand::Miio, ip: from.ip(), port: PORT, name: format!("Mi {id}"), id }
        })
        .collect()
}

/// A packet sealed with `token` for device `id` at device time `stamp`.
pub(crate) fn sealed(token: &[u8; 16], id: u32, stamp: u32, json: &[u8]) -> Vec<u8> {
    let key = wire::md5(&[token]);
    let iv = wire::md5(&[&key, token]);
    let body = wire::cbc_encrypt(&key, &iv, json);
    let mut p = Vec::with_capacity(32 + body.len());
    p.extend_from_slice(&[0x21, 0x31]);
    p.extend_from_slice(&((32 + body.len()) as u16).to_be_bytes());
    p.extend_from_slice(&[0; 4]);
    p.extend_from_slice(&id.to_be_bytes());
    p.extend_from_slice(&stamp.to_be_bytes());
    p.extend_from_slice(token);
    p.extend_from_slice(&body);
    let sum = wire::md5(&[&p]);
    p[16..32].copy_from_slice(&sum);
    p
}

#[cfg(test)]
fn opened(token: &[u8; 16], p: &[u8]) -> Option<Vec<u8>> {
    let key = wire::md5(&[token]);
    let iv = wire::md5(&[&key, token]);
    wire::cbc_decrypt(&key, &iv, p.get(32..)?)
}

#[derive(Debug)]
pub struct Miio {
    name: String,
    s: UdpSocket,
    token: [u8; 16],
    id: u32,
    stamp: u32,
    since: Instant,
    seq: u32,
    on: Option<bool>,
}

impl Miio {
    /// `token` as the 32 hex digits the account shows.
    pub fn new(ip: IpAddr, name: &str, token: &str) -> std::io::Result<Miio> {
        let token: [u8; 16] =
            wire::unhex(token).and_then(|t| t.try_into().ok()).ok_or_else(|| io_err("a token is 32 hex digits"))?;
        let s = wire::udp()?;
        s.connect(SocketAddr::new(ip, PORT))?;
        s.send(&hello())?;
        s.set_read_timeout(Some(Duration::from_secs(2)))?;
        let mut b = [0u8; 64];
        let n = s.recv(&mut b)?;
        if n < 32 {
            return Err(io_err("no hello from the device"));
        }
        let id = u32::from_be_bytes([b[8], b[9], b[10], b[11]]);
        let stamp = u32::from_be_bytes([b[12], b[13], b[14], b[15]]);
        s.set_nonblocking(true)?;
        Ok(Miio { name: name.into(), s, token, id, stamp, since: Instant::now(), seq: 0, on: None })
    }

    fn call(&mut self, method: &str, params: serde_json::Value) -> std::io::Result<()> {
        self.seq += 1;
        let json = serde_json::json!({"id": self.seq, "method": method, "params": params}).to_string();
        let stamp = self.stamp.wrapping_add(self.since.elapsed().as_secs() as u32);
        self.s.send(&sealed(&self.token, self.id, stamp, json.as_bytes())).map(drop)?;
        // Answers are drained, not awaited: a show does not stall on a lamp.
        let mut b = [0u8; 512];
        while self.s.recv(&mut b).is_ok() {}
        Ok(())
    }
}

impl Lamp for Miio {
    fn name(&self) -> &str {
        &self.name
    }
    fn latency(&self) -> Duration {
        Brand::Miio.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Miio.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let look = looks.first().copied().unwrap_or(Look::OFF);
        let on = !look.is_off();
        if self.on != Some(on) {
            self.on = Some(on);
            self.call("set_power", serde_json::json!([if on { "on" } else { "off" }, "sudden", 0]))?;
        }
        if !on {
            return Ok(());
        }
        let c = look.color;
        let rgb = ((u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b)).max(1);
        self.call("set_rgb", serde_json::json!([rgb, "sudden", 0]))?;
        self.call("set_bright", serde_json::json!([scaled(look.level, 1, 100), "sudden", 0]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sealed_packet_opens_with_the_same_token() {
        let token = [3u8; 16];
        let p = sealed(&token, 0x0102_0304, 99, br#"{"id":1}"#);
        assert_eq!(u16::from_be_bytes([p[2], p[3]]) as usize, p.len());
        assert_eq!(&p[8..12], &[1, 2, 3, 4]);
        let mut check = p.clone();
        check[16..32].copy_from_slice(&token);
        assert_eq!(wire::md5(&[&check]), p[16..32]);
        assert_eq!(opened(&token, &p).unwrap(), br#"{"id":1}"#);
    }
}
