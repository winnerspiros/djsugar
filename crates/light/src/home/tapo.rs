//! TP-Link Tapo lamps over the local KLAP protocol: two HTTP handshakes prove the account's e-mail and password
//! to the lamp, then each request is AES-CBC sealed and signed with keys from both seeds. Nothing leaves the LAN.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use super::{Brand, io_err, scaled, wire};
use super::{Lamp, Look};

fn sha1(b: &[u8]) -> [u8; 20] {
    use sha1::Digest;
    sha1::Sha1::digest(b).into()
}

/// The keys a session runs on, all drawn from both seeds and the account's hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Keys {
    key: [u8; 16],
    iv: [u8; 12],
    sig: [u8; 28],
    seq: i32,
}

impl Keys {
    pub(crate) fn new(local: &[u8], remote: &[u8], auth: &[u8; 32]) -> Keys {
        let key = wire::sha256(&[b"lsk", local, remote, auth]);
        let iv = wire::sha256(&[b"iv", local, remote, auth]);
        let sig = wire::sha256(&[b"ldk", local, remote, auth]);
        Keys {
            key: key[..16].try_into().unwrap_or_default(),
            iv: iv[..12].try_into().unwrap_or_default(),
            sig: sig[..28].try_into().unwrap_or([0; 28]),
            seq: i32::from_be_bytes([iv[28], iv[29], iv[30], iv[31]]),
        }
    }

    /// The next request's sequence number and its signed, sealed body.
    pub(crate) fn sealed(&mut self, plain: &[u8]) -> (i32, Vec<u8>) {
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq.to_be_bytes();
        let mut iv = [0u8; 16];
        iv[..12].copy_from_slice(&self.iv);
        iv[12..].copy_from_slice(&seq);
        let body = wire::cbc_encrypt(&self.key, &iv, plain);
        let mut out = wire::sha256(&[&self.sig, &seq, &body]).to_vec();
        out.extend_from_slice(&body);
        (self.seq, out)
    }
}

pub(crate) fn auth_hash(user: &str, password: &str) -> [u8; 32] {
    wire::sha256(&[&sha1(user.as_bytes()), &sha1(password.as_bytes())])
}

#[derive(Debug)]
pub struct Tapo {
    name: String,
    at: SocketAddr,
    cookie: String,
    keys: Keys,
}

impl Tapo {
    pub fn new(ip: IpAddr, name: &str, user: &str, password: &str) -> std::io::Result<Tapo> {
        let at = SocketAddr::new(ip, 80);
        let auth = auth_hash(user, password);
        let mut local = [0u8; 16];
        rustls_rustcrypto::provider().secure_random.fill(&mut local).map_err(|_| io_err("no random bytes"))?;
        let one = wire::http("POST", at, "/app/handshake1", &[], &local)?;
        if one.status != 200 || one.body.len() < 48 {
            return Err(io_err(format!("the lamp refused the first handshake ({})", one.status)));
        }
        let (remote, proof) = one.body.split_at(16);
        if wire::sha256(&[&local, remote, &auth])[..] != proof[..32] {
            return Err(io_err("the lamp does not know this e-mail and password"));
        }
        let cookie = wire::header(&one.headers, "Set-Cookie")
            .and_then(|c| c.split(';').next())
            .ok_or_else(|| io_err("no session cookie"))?
            .to_string();
        let ours = wire::sha256(&[remote, &local, &auth]);
        let two = wire::http("POST", at, "/app/handshake2", &[("Cookie", &cookie)], &ours)?;
        if two.status != 200 {
            return Err(io_err(format!("the lamp refused the second handshake ({})", two.status)));
        }
        Ok(Tapo { name: name.into(), at, cookie, keys: Keys::new(&local, remote, &auth) })
    }
}

pub(crate) fn request(look: Look) -> serde_json::Value {
    if look.is_off() {
        return serde_json::json!({"method": "set_device_info", "params": {"device_on": false}});
    }
    let (h, s, _) = look.color.hsv();
    serde_json::json!({"method": "set_device_info", "params": {"device_on": true, "hue": h.round() as u32,
        "saturation": (s * 100.0).round() as u32, "brightness": scaled(look.level, 1, 100), "color_temp": 0}})
}

impl Lamp for Tapo {
    fn name(&self) -> &str {
        &self.name
    }
    fn latency(&self) -> Duration {
        Brand::Tapo.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Tapo.min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let plain = request(looks.first().copied().unwrap_or(Look::OFF)).to_string();
        let (seq, body) = self.keys.sealed(plain.as_bytes());
        let r = wire::http("POST", self.at, &format!("/app/request?seq={seq}"), &[("Cookie", &self.cookie)], &body)?;
        if r.status == 200 { Ok(()) } else { Err(io_err(format!("the lamp answered {}", r.status))) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_request_moves_the_sequence_and_signs_its_body() {
        let mut k = Keys::new(&[1; 16], &[2; 16], &auth_hash("a@b.c", "pw"));
        let start = k.seq;
        let (seq, body) = k.sealed(b"{}");
        assert_eq!(seq, start.wrapping_add(1));
        assert_eq!(body.len(), 32 + 16);
        assert_eq!(body[..32], wire::sha256(&[&k.sig, &seq.to_be_bytes(), &body[32..]]));
    }
}
