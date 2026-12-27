//! WiZ bulbs: JSON over UDP port 38899, no pairing.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::Duration;

use super::{Brand, Found, scaled, wire};
use super::{Lamp, Look};

const PORT: u16 = 38899;

pub fn discover(wait: Duration) -> Vec<Found> {
    let Ok(s) = wire::udp() else { return Vec::new() };
    let ask = br#"{"method":"getSystemConfig","params":{}}"#;
    wire::gather(&s, ask, (wire::BROADCAST, PORT).into(), wait)
        .into_iter()
        .filter_map(|(from, b)| {
            let v: serde_json::Value = serde_json::from_slice(&b).ok()?;
            let mac = v["result"]["mac"].as_str()?.to_string();
            Some(Found { brand: Brand::Wiz, ip: from.ip(), port: PORT, name: format!("WiZ {mac}"), id: mac })
        })
        .collect()
}

#[derive(Debug)]
pub struct Wiz {
    name: String,
    to: SocketAddr,
    s: UdpSocket,
}

impl Wiz {
    pub fn new(ip: IpAddr, name: &str) -> std::io::Result<Wiz> {
        Ok(Wiz { name: name.into(), to: (ip, PORT).into(), s: wire::udp()? })
    }
}

/// The command for one look; the bulb dims 10..=100 and takes off as its own state.
pub(crate) fn pilot(look: Look) -> String {
    if look.is_off() {
        return r#"{"method":"setPilot","params":{"state":false}}"#.into();
    }
    let c = look.color;
    let dim = scaled(look.level, 10, 100);
    format!(r#"{{"method":"setPilot","params":{{"state":true,"r":{},"g":{},"b":{},"dimming":{dim}}}}}"#, c.r, c.g, c.b)
}

impl Lamp for Wiz {
    fn name(&self) -> &str {
        &self.name
    }
    fn latency(&self) -> Duration {
        Brand::Wiz.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Wiz.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let look = looks.first().copied().unwrap_or(Look::OFF);
        self.s.send_to(pilot(look).as_bytes(), self.to).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::Rgb;

    #[test]
    fn a_look_becomes_a_pilot() {
        let v: serde_json::Value = serde_json::from_str(&pilot(Look::new(Rgb::new(1, 2, 3), 0.5))).unwrap();
        assert_eq!(v["params"]["dimming"], 55);
        assert_eq!(v["params"]["b"], 3);
        assert!(pilot(Look::OFF).contains("false"));
    }
}
