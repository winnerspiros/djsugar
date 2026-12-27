//! TP-Link Kasa bulbs and plugs: JSON scrambled by a running XOR, over UDP port 9999. Newer Tapo models speak
//! the encrypted protocol in `tapo`.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::Duration;

use super::{Brand, Found, scaled, wire};
use super::{Lamp, Look};

const PORT: u16 = 9999;

pub(crate) fn scrambled(plain: &[u8]) -> Vec<u8> {
    let mut key = 171u8;
    plain
        .iter()
        .map(|b| {
            key ^= b;
            key
        })
        .collect()
}

pub(crate) fn unscrambled(data: &[u8]) -> Vec<u8> {
    let mut key = 171u8;
    data.iter()
        .map(|b| {
            let p = key ^ b;
            key = *b;
            p
        })
        .collect()
}

pub fn discover(wait: Duration) -> Vec<Found> {
    let Ok(s) = wire::udp() else { return Vec::new() };
    let ask = scrambled(br#"{"system":{"get_sysinfo":{}}}"#);
    wire::gather(&s, &ask, (wire::BROADCAST, PORT).into(), wait)
        .into_iter()
        .filter_map(|(from, b)| {
            let v: serde_json::Value = serde_json::from_slice(&unscrambled(&b)).ok()?;
            let info = &v["system"]["get_sysinfo"];
            let id = info["deviceId"].as_str().or(info["mic_mac"].as_str())?.to_string();
            let name = info["alias"].as_str().unwrap_or("Kasa").to_string();
            Some(Found { brand: Brand::Kasa, ip: from.ip(), port: PORT, id, name })
        })
        .collect()
}

/// A colour bulb, or a plug that only switches.
#[derive(Debug)]
pub struct Kasa {
    name: String,
    to: SocketAddr,
    s: UdpSocket,
    plug: bool,
}

impl Kasa {
    pub fn new(ip: IpAddr, name: &str, plug: bool) -> std::io::Result<Kasa> {
        Ok(Kasa { name: name.into(), to: (ip, PORT).into(), s: wire::udp()?, plug })
    }
}

pub(crate) fn command(look: Look, plug: bool) -> serde_json::Value {
    let on = u8::from(!look.is_off());
    if plug {
        return serde_json::json!({"system": {"set_relay_state": {"state": on}}});
    }
    let (h, s, _) = look.color.hsv();
    serde_json::json!({"smartlife.iot.smartbulb.lightingservice": {"transition_light_state": {
        "on_off": on, "hue": h.round() as u32, "saturation": (s * 100.0).round() as u32,
        "brightness": scaled(look.level, 1, 100), "color_temp": 0, "transition_period": 0, "ignore_default": 1
    }}})
}

impl Lamp for Kasa {
    fn name(&self) -> &str {
        &self.name
    }
    fn latency(&self) -> Duration {
        Brand::Kasa.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Kasa.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let look = looks.first().copied().unwrap_or(Look::OFF);
        let packet = scrambled(command(look, self.plug).to_string().as_bytes());
        self.s.send_to(&packet, self.to).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scramble_undoes_itself() {
        let plain = br#"{"system":{"get_sysinfo":{}}}"#;
        assert_eq!(scrambled(plain)[..2], [0xd0, 0xf2]);
        assert_eq!(unscrambled(&scrambled(plain)), plain);
    }
}
