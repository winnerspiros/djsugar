//! Twinkly strings and curtains: found by a UDP hello on 5555, signed in over the local REST API, put in
//! real-time mode and fed every pixel over UDP 7777. The sign-in lasts hours; it is renewed before it lapses.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::{Brand, Found, Lamp, Look, io_err, wire};

const HELLO: u16 = 5555;
const FRAMES: u16 = 7777;
/// Pixel bytes one real-time packet carries.
const PER_PACKET: usize = 900;
/// The token lasts four hours; signing in again after three keeps it fresh.
const RENEW: Duration = Duration::from_secs(3 * 3600);

pub fn discover(wait: Duration) -> Vec<Found> {
    let Ok(s) = wire::udp() else { return Vec::new() };
    wire::gather(&s, b"\x01discover", (wire::BROADCAST, HELLO).into(), wait)
        .into_iter()
        .filter_map(|(from, b)| {
            let name = hello(&b)?;
            Some(Found { brand: Brand::Twinkly, ip: from.ip(), port: 80, id: name.clone(), name })
        })
        .collect()
}

/// The name in a hello answer: the address backwards, "OK", then the name ended by a zero.
fn hello(b: &[u8]) -> Option<String> {
    let rest = b.get(4..)?.strip_prefix(b"OK")?;
    let end = rest.iter().position(|&c| c == 0).unwrap_or(rest.len());
    Some(String::from_utf8_lossy(&rest[..end]).into_owned())
}

#[derive(Debug)]
pub struct Twinkly {
    name: String,
    ip: IpAddr,
    s: UdpSocket,
    /// The token as sent over HTTP and as the eight bytes each packet starts with.
    token: (String, Vec<u8>),
    signed: Instant,
    pixels: usize,
    /// Four bytes a pixel, white first, on RGBW strings.
    white: bool,
    zones: usize,
}

impl Twinkly {
    pub fn new(ip: IpAddr, name: &str) -> std::io::Result<Twinkly> {
        let token = sign_in(ip)?;
        let g = wire::http("GET", (ip, 80).into(), "/xled/v1/gestalt", &[], &[])?.json()?;
        let pixels = g["number_of_led"].as_u64().ok_or_else(|| io_err("no pixel count"))? as usize;
        let white = g["led_profile"].as_str() == Some("RGBW");
        let zones = pixels.clamp(1, 10);
        let t = Twinkly { name: name.into(), ip, s: wire::udp()?, token, signed: Instant::now(), pixels, white, zones };
        t.realtime()?;
        Ok(t)
    }

    fn realtime(&self) -> std::io::Result<()> {
        let auth = [("X-Auth-Token", self.token.0.as_str()), ("Content-Type", "application/json")];
        let r = wire::http("POST", (self.ip, 80).into(), "/xled/v1/led/mode", &auth, br#"{"mode":"rt"}"#)?;
        if r.status == 200 { Ok(()) } else { Err(io_err(format!("real-time mode refused ({})", r.status))) }
    }

    fn bytes(&self, looks: &[Look]) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels * 4);
        for i in 0..self.pixels {
            let zone = i * self.zones / self.pixels.max(1);
            let c = looks.get(zone).or(looks.last()).copied().unwrap_or(Look::OFF).shown();
            if self.white {
                let w = c.r.min(c.g).min(c.b);
                out.extend_from_slice(&[w, c.r - w, c.g - w, c.b - w]);
            } else {
                out.extend_from_slice(&[c.r, c.g, c.b]);
            }
        }
        out
    }
}

/// Signs in with a random challenge and confirms the answer; the token comes back.
fn sign_in(ip: IpAddr) -> std::io::Result<(String, Vec<u8>)> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos().to_be_bytes();
    let challenge = wire::sha256(&[b"twinkly", &now]);
    let ask = serde_json::json!({ "challenge": wire::b64(&challenge) }).to_string();
    let json = [("Content-Type", "application/json")];
    let at: SocketAddr = (ip, 80).into();
    let r = wire::http("POST", at, "/xled/v1/login", &json, ask.as_bytes())?.json()?;
    let token = r["authentication_token"].as_str().ok_or_else(|| io_err("sign-in refused"))?.to_string();
    let answer = serde_json::json!({ "challenge-response": r["challenge-response"] }).to_string();
    let auth = [("X-Auth-Token", token.as_str()), json[0]];
    wire::http("POST", at, "/xled/v1/verify", &auth, answer.as_bytes())?;
    let raw = wire::unb64(&token).filter(|b| b.len() == 8).ok_or_else(|| io_err("odd token"))?;
    Ok((token, raw))
}

/// Real-time packets of protocol 3: the token, two zeros and the packet's number, then pixel bytes.
fn packets(token: &[u8], bytes: &[u8]) -> Vec<Vec<u8>> {
    bytes
        .chunks(PER_PACKET)
        .enumerate()
        .map(|(n, chunk)| {
            let mut p = Vec::with_capacity(12 + chunk.len());
            p.push(3);
            p.extend_from_slice(token);
            p.extend_from_slice(&[0, 0, n as u8]);
            p.extend_from_slice(chunk);
            p
        })
        .collect()
}

impl Lamp for Twinkly {
    fn name(&self) -> &str {
        &self.name
    }
    fn zones(&self) -> usize {
        self.zones
    }
    fn latency(&self) -> Duration {
        Brand::Twinkly.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Twinkly.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        if self.signed.elapsed() >= RENEW {
            self.token = sign_in(self.ip)?;
            self.signed = Instant::now();
            self.realtime()?;
        }
        let to = SocketAddr::from((self.ip, FRAMES));
        for p in packets(&self.token.1, &self.bytes(looks)) {
            self.s.send_to(&p, to)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hello_answer_gives_the_name() {
        let b = [40, 1, 168, 192, b'O', b'K', b'T', b'w', b'i', b'n', b'k', b'l', b'y', b'_', b'A', 0];
        assert_eq!(hello(&b).as_deref(), Some("Twinkly_A"));
        assert_eq!(hello(b"\x01discover"), None);
    }

    #[test]
    fn long_strings_split_into_numbered_packets() {
        let p = packets(&[1, 2, 3, 4, 5, 6, 7, 8], &[9; 1000]);
        assert_eq!(p.len(), 2);
        assert_eq!(&p[1][..12], &[3, 1, 2, 3, 4, 5, 6, 7, 8, 0, 0, 1]);
        assert_eq!((p[0].len(), p[1].len()), (912, 112));
    }
}
