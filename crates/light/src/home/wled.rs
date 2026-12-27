//! WLED strips fed every pixel in real time over DDP (UDP 4048). Zones are spread along the strip.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::Duration;

use super::{Brand, wire};
use super::{Lamp, Look};

const PORT: u16 = 4048;
/// Pixels a DDP packet carries; longer strips go in several.
const PER_PACKET: usize = 480;

#[derive(Debug)]
pub struct Wled {
    name: String,
    to: SocketAddr,
    s: UdpSocket,
    pixels: usize,
    zones: usize,
    seq: u8,
}

impl Wled {
    /// `pixels` is read from the strip's `/json/info` (`leds.count`) by [`Wled::count`].
    pub fn new(ip: IpAddr, name: &str, pixels: usize, zones: usize) -> std::io::Result<Wled> {
        let zones = zones.clamp(1, pixels.max(1));
        Ok(Wled { name: name.into(), to: (ip, PORT).into(), s: wire::udp()?, pixels: pixels.max(1), zones, seq: 0 })
    }

    pub fn count(ip: IpAddr) -> std::io::Result<usize> {
        let r = wire::http("GET", (ip, 80).into(), "/json/info", &[], &[])?.json()?;
        r["leds"]["count"].as_u64().map(|n| n as usize).ok_or_else(|| super::io_err("no pixel count"))
    }
}

/// One DDP packet: version 1, push on the last, RGB 8-bit, display id 1.
pub(crate) fn ddp(seq: u8, offset: usize, rgb: &[u8], last: bool) -> Vec<u8> {
    let mut p = Vec::with_capacity(10 + rgb.len());
    p.push(0x40 | if last { 0x01 } else { 0 });
    p.push(seq & 0x0F);
    p.push(0x0B);
    p.push(1);
    p.extend_from_slice(&(offset as u32).to_be_bytes());
    p.extend_from_slice(&(rgb.len() as u16).to_be_bytes());
    p.extend_from_slice(rgb);
    p
}

impl Lamp for Wled {
    fn name(&self) -> &str {
        &self.name
    }
    fn zones(&self) -> usize {
        self.zones
    }
    fn latency(&self) -> Duration {
        Brand::Wled.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Wled.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let mut rgb = Vec::with_capacity(self.pixels * 3);
        for i in 0..self.pixels {
            let zone = i * self.zones / self.pixels;
            let c = looks.get(zone).or(looks.last()).copied().unwrap_or(Look::OFF).shown();
            rgb.extend_from_slice(&[c.r, c.g, c.b]);
        }
        self.seq = self.seq % 15 + 1;
        let chunks = rgb.chunks(PER_PACKET * 3).count();
        for (n, chunk) in rgb.chunks(PER_PACKET * 3).enumerate() {
            self.s.send_to(&ddp(self.seq, n * PER_PACKET * 3, chunk, n + 1 == chunks), self.to)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ddp_packet_carries_offset_and_length() {
        let p = ddp(3, 1440, &[1, 2, 3], true);
        assert_eq!(&p[..10], &[0x41, 3, 0x0B, 1, 0, 0, 5, 160, 0, 3]);
    }
}
