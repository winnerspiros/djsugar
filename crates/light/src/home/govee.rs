//! Govee lamps on the LAN API: multicast scan on 4001, answers on 4002, commands on 4003. The lamp's own
//! "LAN control" switch must be on.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::Duration;

use super::{Brand, Found, scaled, wire};
use super::{Lamp, Look};

const PORT: u16 = 4003;

pub fn discover(wait: Duration) -> Vec<Found> {
    let Ok(s) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 4002)) else { return Vec::new() };
    let ask = br#"{"msg":{"cmd":"scan","data":{"account_topic":"reserve"}}}"#;
    wire::gather(&s, ask, (wire::SSDP, 4001).into(), wait)
        .into_iter()
        .filter_map(|(from, b)| {
            let v: serde_json::Value = serde_json::from_slice(&b).ok()?;
            let d = &v["msg"]["data"];
            let id = d["device"].as_str()?.to_string();
            let ip = d["ip"].as_str().and_then(|s| s.parse().ok()).unwrap_or(from.ip());
            let name = format!("Govee {}", d["sku"].as_str().unwrap_or(""));
            Some(Found { brand: Brand::Govee, ip, port: PORT, id, name })
        })
        .collect()
}

#[derive(Debug)]
pub struct Govee {
    name: String,
    to: SocketAddr,
    s: UdpSocket,
    on: Option<bool>,
}

impl Govee {
    pub fn new(ip: IpAddr, name: &str) -> std::io::Result<Govee> {
        Ok(Govee { name: name.into(), to: (ip, PORT).into(), s: wire::udp()?, on: None })
    }

    fn put(&self, cmd: &str, data: serde_json::Value) -> std::io::Result<()> {
        let msg = serde_json::json!({"msg": {"cmd": cmd, "data": data}});
        self.s.send_to(msg.to_string().as_bytes(), self.to).map(drop)
    }
}

impl Lamp for Govee {
    fn name(&self) -> &str {
        &self.name
    }
    fn latency(&self) -> Duration {
        Brand::Govee.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Govee.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let look = looks.first().copied().unwrap_or(Look::OFF);
        let on = !look.is_off();
        if self.on != Some(on) {
            self.on = Some(on);
            self.put("turn", serde_json::json!({"value": u8::from(on)}))?;
        }
        if !on {
            return Ok(());
        }
        let c = look.color;
        self.put("colorwc", serde_json::json!({"color": {"r": c.r, "g": c.g, "b": c.b}, "colorTemInKelvin": 0}))?;
        self.put("brightness", serde_json::json!({"value": scaled(look.level, 1, 100)}))
    }
}
