//! Xiaomi Yeelight lamps: JSON lines over TCP 55443, found by SSDP on 1982. A bulb takes 60 commands a minute;
//! music mode makes it dial back to us and then takes as many as we send, which is what a show needs.

use std::io::Write;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::time::Duration;

use super::{Brand, Found, io_err, scaled, wire};
use super::{Lamp, Look};

pub(crate) const PORT: u16 = 55443;

pub fn discover(wait: Duration) -> Vec<Found> {
    wire::ssdp("wifi_bulb", 1982, wait)
        .into_iter()
        .filter_map(|(ip, headers)| {
            let id = wire::header(&headers, "id")?.to_string();
            let name = wire::header(&headers, "name").filter(|n| !n.is_empty()).unwrap_or("Yeelight").to_string();
            let port =
                wire::header(&headers, "Location").and_then(|l| l.rsplit(':').next()?.parse().ok()).unwrap_or(PORT);
            Some(Found { brand: Brand::Yeelight, ip, port, id, name })
        })
        .collect()
}

#[derive(Debug)]
pub struct Yeelight {
    name: String,
    link: TcpStream,
    music: bool,
    id: u32,
    on: Option<bool>,
}

impl Yeelight {
    /// Connects and, when `music` is asked, turns music mode on so the pace limit falls away.
    pub fn new(ip: IpAddr, port: u16, name: &str, music: bool) -> std::io::Result<Yeelight> {
        let at = SocketAddr::new(ip, port);
        let mut link = TcpStream::connect_timeout(&at, Duration::from_secs(2))?;
        link.set_nodelay(true)?;
        if music {
            let ours = local_ip_toward(ip)?;
            let listen = TcpListener::bind((ours, 0))?;
            let back = listen.local_addr()?.port();
            link.write_all(line(1, "set_music", &serde_json::json!([1, ours.to_string(), back])).as_bytes())?;
            listen.set_nonblocking(false)?;
            let (dialled, _) = accepted(&listen, Duration::from_secs(3))?;
            dialled.set_nodelay(true)?;
            link = dialled;
        }
        Ok(Yeelight { name: name.into(), link, music, id: 2, on: None })
    }

    fn put(&mut self, method: &str, params: serde_json::Value) -> std::io::Result<()> {
        self.id = self.id.wrapping_add(1);
        self.link.write_all(line(self.id, method, &params).as_bytes())
    }
}

/// Our address on the route to `ip`, which the lamp dials in music mode.
fn local_ip_toward(ip: IpAddr) -> std::io::Result<IpAddr> {
    let s = UdpSocket::bind((std::net::Ipv4Addr::UNSPECIFIED, 0))?;
    s.connect((ip, PORT))?;
    Ok(s.local_addr()?.ip())
}

fn accepted(l: &TcpListener, wait: Duration) -> std::io::Result<(TcpStream, SocketAddr)> {
    l.set_nonblocking(true)?;
    let end = std::time::Instant::now() + wait;
    loop {
        match l.accept() {
            Ok(got) => {
                got.0.set_nonblocking(false)?;
                return Ok(got);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && std::time::Instant::now() < end => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Err(io_err("the lamp did not dial back")),
            Err(e) => return Err(e),
        }
    }
}

pub(crate) fn line(id: u32, method: &str, params: &serde_json::Value) -> String {
    format!("{}\r\n", serde_json::json!({"id": id, "method": method, "params": params}))
}

impl Lamp for Yeelight {
    fn name(&self) -> &str {
        &self.name
    }
    fn latency(&self) -> Duration {
        if self.music { Brand::YeelightMusic.latency() } else { Brand::Yeelight.latency() }
    }
    fn min_gap(&self) -> Duration {
        if self.music { Brand::YeelightMusic.min_gap() } else { Brand::Yeelight.min_gap() }
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let look = looks.first().copied().unwrap_or(Look::OFF);
        let on = !look.is_off();
        if self.on != Some(on) {
            self.on = Some(on);
            self.put("set_power", serde_json::json!([if on { "on" } else { "off" }, "sudden", 0]))?;
        }
        if !on {
            return Ok(());
        }
        let c = look.color;
        let rgb = (u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b);
        // Outside music mode one command a look keeps within the limit: colour now, brightness rides with it.
        self.put("set_rgb", serde_json::json!([rgb.max(1), "sudden", 0]))?;
        if self.music {
            self.put("set_bright", serde_json::json!([scaled(look.level, 1, 100), "sudden", 0]))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_one_json_line() {
        let l = line(4, "set_rgb", &serde_json::json!([65280, "sudden", 0]));
        assert!(l.ends_with("\r\n"));
        let v: serde_json::Value = serde_json::from_str(l.trim()).unwrap();
        assert_eq!(v["params"][0], 65280);
    }
}
