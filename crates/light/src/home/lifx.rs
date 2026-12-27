//! LIFX bulbs and strips: binary packets over UDP port 56700. Colour is hue, saturation, brightness and kelvin.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::Duration;

use super::{Brand, Found, wire};
use super::{Lamp, Look};

const PORT: u16 = 56700;
const GET_SERVICE: u16 = 2;
const STATE_SERVICE: u16 = 3;
const SET_POWER: u16 = 117;
const SET_COLOR: u16 = 102;

/// A packet: 36-byte header then payload. `tagged` addresses every bulb.
pub(crate) fn packet(kind: u16, tagged: bool, seq: u8, payload: &[u8]) -> Vec<u8> {
    let size = (36 + payload.len()) as u16;
    let mut p = Vec::with_capacity(size as usize);
    p.extend_from_slice(&size.to_le_bytes());
    // Protocol 1024, addressable, tagged for broadcast.
    let flags: u16 = 1024 | 0x1000 | if tagged { 0x2000 } else { 0 };
    p.extend_from_slice(&flags.to_le_bytes());
    p.extend_from_slice(&0x5355_4741u32.to_le_bytes());
    p.extend_from_slice(&[0; 8]);
    p.extend_from_slice(&[0; 6]);
    p.push(0);
    p.push(seq);
    p.extend_from_slice(&[0; 8]);
    p.extend_from_slice(&kind.to_le_bytes());
    p.extend_from_slice(&[0; 2]);
    p.extend_from_slice(payload);
    p
}

pub fn discover(wait: Duration) -> Vec<Found> {
    let Ok(s) = wire::udp() else { return Vec::new() };
    wire::gather(&s, &packet(GET_SERVICE, true, 0, &[]), (wire::BROADCAST, PORT).into(), wait)
        .into_iter()
        .filter(|(_, b)| b.len() >= 36 && u16::from_le_bytes([b[32], b[33]]) == STATE_SERVICE)
        .map(|(from, b)| {
            let id = wire::hex(&b[8..14]);
            Found { brand: Brand::Lifx, ip: from.ip(), port: PORT, name: format!("LIFX {id}"), id }
        })
        .collect()
}

#[derive(Debug)]
pub struct Lifx {
    name: String,
    to: SocketAddr,
    s: UdpSocket,
    seq: u8,
    on: Option<bool>,
}

impl Lifx {
    pub fn new(ip: IpAddr, name: &str) -> std::io::Result<Lifx> {
        Ok(Lifx { name: name.into(), to: (ip, PORT).into(), s: wire::udp()?, seq: 0, on: None })
    }

    fn put(&mut self, kind: u16, payload: &[u8]) -> std::io::Result<()> {
        self.seq = self.seq.wrapping_add(1);
        self.s.send_to(&packet(kind, false, self.seq, payload), self.to).map(drop)
    }
}

/// SetColor's payload: reserved byte, HSBK, then a zero fade so the beat lands sharp.
pub(crate) fn color(look: Look) -> [u8; 13] {
    let (h, s, _) = look.color.hsv();
    let mut p = [0u8; 13];
    p[1..3].copy_from_slice(&((h / 360.0 * 65535.0) as u16).to_le_bytes());
    p[3..5].copy_from_slice(&((s * 65535.0) as u16).to_le_bytes());
    let (_, _, v) = look.color.hsv();
    p[5..7].copy_from_slice(&((v * look.level.clamp(0.0, 1.0) * 65535.0) as u16).to_le_bytes());
    p[7..9].copy_from_slice(&3500u16.to_le_bytes());
    p
}

impl Lamp for Lifx {
    fn name(&self) -> &str {
        &self.name
    }
    fn latency(&self) -> Duration {
        Brand::Lifx.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Lifx.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let look = looks.first().copied().unwrap_or(Look::OFF);
        let on = !look.is_off();
        if self.on != Some(on) {
            self.on = Some(on);
            let level: u16 = if on { 65535 } else { 0 };
            self.put(SET_POWER, &level.to_le_bytes())?;
        }
        if on { self.put(SET_COLOR, &color(look)) } else { Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::Rgb;

    #[test]
    fn the_header_is_as_the_bulbs_read_it() {
        let p = packet(GET_SERVICE, true, 0, &[]);
        assert_eq!(p.len(), 36);
        assert_eq!(&p[..4], &[36, 0, 0x00, 0x34]);
        assert_eq!(u16::from_le_bytes([p[32], p[33]]), GET_SERVICE);
    }

    #[test]
    fn full_red_is_hue_zero_full_saturation() {
        let c = color(Look::new(Rgb::new(255, 0, 0), 1.0));
        assert_eq!(&c[1..7], &[0, 0, 255, 255, 255, 255]);
    }
}
