//! What the makes share on the wire: a small plain HTTP client for lamps on the local network, an HTTPS agent for
//! clouds, UDP ask-and-gather, SSDP and a multicast DNS browser.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use super::io_err;

/// A lamp's local HTTP answer: status and body.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
    pub headers: String,
}

impl Reply {
    pub fn json(&self) -> std::io::Result<serde_json::Value> {
        serde_json::from_slice(&self.body).map_err(io_err)
    }
}

/// One plain HTTP/1.1 ask on a fresh connection; lamps keep few sockets and drop idle ones.
pub fn http(method: &str, at: SocketAddr, path: &str, headers: &[(&str, &str)], body: &[u8]) -> std::io::Result<Reply> {
    let mut s = TcpStream::connect_timeout(&at, Duration::from_secs(2))?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    s.set_nodelay(true)?;
    let mut head =
        format!("{method} {path} HTTP/1.1\r\nHost: {at}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes())?;
    s.write_all(body)?;
    let mut all = Vec::new();
    s.read_to_end(&mut all)?;
    parsed(&all)
}

fn parsed(all: &[u8]) -> std::io::Result<Reply> {
    let end = all.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| io_err("no HTTP header"))?;
    let headers = String::from_utf8_lossy(&all[..end]).into_owned();
    let status = headers.split(' ').nth(1).and_then(|s| s.parse().ok()).ok_or_else(|| io_err("no HTTP status"))?;
    let mut body = all[end + 4..].to_vec();
    if headers.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        body = unchunked(&body);
    }
    Ok(Reply { status, body, headers })
}

fn unchunked(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(eol) = b.windows(2).position(|w| w == b"\r\n") {
        let size = std::str::from_utf8(&b[..eol]).ok().and_then(|s| usize::from_str_radix(s.trim(), 16).ok());
        let Some(size) = size.filter(|n| *n > 0) else { break };
        let start = eol + 2;
        out.extend_from_slice(&b[start..(start + size).min(b.len())]);
        b = &b[(start + size + 2).min(b.len())..];
    }
    out
}

/// A header's value, matched without case.
pub fn header<'a>(headers: &'a str, name: &str) -> Option<&'a str> {
    headers.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// One agent for the clouds, Mozilla's roots built in.
pub fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| built(10))
}

/// An agent that hands back each redirect itself, for logins whose cookies ride on the hops.
pub fn agent_stepwise() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| built(0))
}

fn built(redirects: u32) -> ureq::Agent {
    let roots: Vec<_> =
        webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().map(|c| ureq::tls::Certificate::from_der(c.as_ref())).collect();
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(Arc::new(rustls_rustcrypto::provider()))
        .root_certs(ureq::tls::RootCerts::new_with_certs(&roots))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(8)))
        .http_status_as_error(false)
        .max_redirects(redirects)
        .build()
        .into()
}

/// A UDP socket that may broadcast, bound to any free port and, on a phone, to its Wi-Fi.
pub fn udp() -> std::io::Result<UdpSocket> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    s.set_broadcast(true)?;
    super::torch::on_wifi(&s);
    Ok(s)
}

/// A TCP connection tied to the Wi-Fi network: unbound, Android sends it over mobile data whenever the Wi-Fi
/// has no internet or is weak, and a lamp at home is never reached.
pub fn tcp(at: SocketAddr, wait: Duration) -> std::io::Result<TcpStream> {
    let s =
        socket2::Socket::new(socket2::Domain::for_address(at), socket2::Type::STREAM, Some(socket2::Protocol::TCP))?;
    super::torch::on_wifi(&s);
    s.connect_timeout(&at.into(), wait)?;
    Ok(s.into())
}

/// Sends `ask` to `to` and gathers every answer that arrives within `wait`.
pub fn gather(s: &UdpSocket, ask: &[u8], to: SocketAddr, wait: Duration) -> Vec<(SocketAddr, Vec<u8>)> {
    if s.send_to(ask, to).is_err() {
        return Vec::new();
    }
    heard(s, wait)
}

/// Every datagram heard on `s` within `wait`.
pub fn heard(s: &UdpSocket, wait: Duration) -> Vec<(SocketAddr, Vec<u8>)> {
    let end = Instant::now() + wait;
    let mut got = Vec::new();
    let mut buf = [0u8; 2048];
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() || s.set_read_timeout(Some(left)).is_err() {
            return got;
        }
        match s.recv_from(&mut buf) {
            Ok((n, from)) => got.push((from, buf[..n].to_vec())),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return got,
            Err(_) => {}
        }
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { B64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

pub fn unb64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0);
    for ch in s.bytes().filter(|&c| c != b'=') {
        acc = (acc << 6) | B64.iter().position(|&x| x == ch)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

pub const BROADCAST: Ipv4Addr = Ipv4Addr::BROADCAST;
pub const SSDP: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);

/// An SSDP search for `target` on `port`; each answer's headers by sender.
pub fn ssdp(target: &str, port: u16, wait: Duration) -> Vec<(IpAddr, String)> {
    let Ok(s) = udp() else { return Vec::new() };
    let ask = format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: {SSDP}:{port}\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {target}\r\n\r\n"
    );
    gather(&s, ask.as_bytes(), (SSDP, port).into(), wait)
        .into_iter()
        .map(|(from, b)| (from.ip(), String::from_utf8_lossy(&b).into_owned()))
        .collect()
}

/// Browses multicast DNS for `services`: (service, instance, address, port) for each one heard.
pub fn mdns(services: &[&str], wait: Duration) -> Vec<(String, String, IpAddr, u16)> {
    let Ok(s) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else { return Vec::new() };
    let mut ask = vec![0, 0, 0, 0, 0, services.len() as u8, 0, 0, 0, 0, 0, 0];
    for name in services {
        put_name(&mut ask, name);
        // PTR, class IN asking for a unicast answer.
        ask.extend_from_slice(&[0, 12, 0x80, 1]);
    }
    let mut found = Vec::new();
    for (from, packet) in gather(&s, &ask, (Ipv4Addr::new(224, 0, 0, 251), 5353).into(), wait) {
        found.extend(mdns_answers(&packet, services, from.ip()));
    }
    found.sort();
    found.dedup();
    found
}

fn put_name(out: &mut Vec<u8>, name: &str) {
    for part in name.split('.').filter(|p| !p.is_empty()) {
        out.push(part.len() as u8);
        out.extend_from_slice(part.as_bytes());
    }
    out.push(0);
}

/// Reads a possibly compressed DNS name at `at`; the name and the offset after it.
fn name_at(p: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut parts = Vec::new();
    let mut after = None;
    for _ in 0..32 {
        let len = *p.get(at)? as usize;
        if len == 0 {
            return Some((parts.join("."), after.unwrap_or(at + 1)));
        }
        if len & 0xC0 == 0xC0 {
            after.get_or_insert(at + 2);
            at = ((len & 0x3F) << 8) | *p.get(at + 1)? as usize;
            continue;
        }
        parts.push(String::from_utf8_lossy(p.get(at + 1..at + 1 + len)?).into_owned());
        at += 1 + len;
    }
    None
}

/// Pairs each PTR answer for one of `services` with its SRV port and the sender's address.
fn mdns_answers(p: &[u8], services: &[&str], from: IpAddr) -> Vec<(String, String, IpAddr, u16)> {
    let count = |i: usize| p.get(i..i + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]) as usize);
    let records = count(6) + count(8) + count(10);
    let mut at = 12;
    for _ in 0..count(4) {
        let Some((_, next)) = name_at(p, at) else { return Vec::new() };
        at = next + 4;
    }
    let (mut ptrs, mut ports, mut addrs) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..records {
        let Some((owner, next)) = name_at(p, at) else { break };
        let Some(head) = p.get(next..next + 10) else { break };
        let kind = u16::from_be_bytes([head[0], head[1]]);
        let len = u16::from_be_bytes([head[8], head[9]]) as usize;
        let data = next + 10;
        match kind {
            12 => {
                if let Some((target, _)) = name_at(p, data) {
                    ptrs.push((owner, target));
                }
            }
            33 => {
                if let Some(b) = p.get(data + 4..data + 6) {
                    ports.push((owner, u16::from_be_bytes([b[0], b[1]])));
                }
            }
            1 if len == 4 => {
                if let Some(b) = p.get(data..data + 4) {
                    addrs.push(IpAddr::from([b[0], b[1], b[2], b[3]]));
                }
            }
            _ => {}
        }
        at = data + len;
    }
    let ip = addrs.first().copied().unwrap_or(from);
    ptrs.into_iter()
        .filter(|(service, _)| services.iter().any(|s| s.eq_ignore_ascii_case(service)))
        .map(|(service, instance)| {
            let port = ports.iter().find(|(o, _)| o.eq_ignore_ascii_case(&instance)).map_or(80, |p| p.1);
            let short = instance.strip_suffix(&format!(".{service}")).unwrap_or(&instance).to_string();
            (service, short, ip, port)
        })
        .collect()
}

/// AES-128 in CBC mode with PKCS#7 padding, which miIO and Tapo both speak.
pub fn cbc_encrypt(key: &[u8; 16], iv: &[u8; 16], data: &[u8]) -> Vec<u8> {
    use aes::cipher::{BlockCipherEncrypt, KeyInit};
    let aes = aes::Aes128::new(key.into());
    let pad = 16 - data.len() % 16;
    let mut plain = data.to_vec();
    plain.resize(data.len() + pad, pad as u8);
    let mut chain = *iv;
    let mut out = Vec::with_capacity(plain.len());
    for block in plain.as_chunks::<16>().0 {
        let mut b = aes::Block::default();
        for i in 0..16 {
            b[i] = block[i] ^ chain[i];
        }
        aes.encrypt_block(&mut b);
        chain.copy_from_slice(&b);
        out.extend_from_slice(&b);
    }
    out
}

pub fn cbc_decrypt(key: &[u8; 16], iv: &[u8; 16], data: &[u8]) -> Option<Vec<u8>> {
    use aes::cipher::{BlockCipherDecrypt, KeyInit};
    if data.is_empty() || !data.len().is_multiple_of(16) {
        return None;
    }
    let aes = aes::Aes128::new(key.into());
    let mut chain = *iv;
    let mut out = Vec::with_capacity(data.len());
    for block in data.as_chunks::<16>().0 {
        let mut b = aes::Block::from(*block);
        aes.decrypt_block(&mut b);
        out.extend((0..16).map(|i| b[i] ^ chain[i]));
        chain.copy_from_slice(block);
    }
    unpadded(out)
}

/// AES-128 in ECB mode with PKCS#7 padding, as Tuya speaks.
pub fn ecb(key: &[u8; 16], data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
    let aes = aes::Aes128::new(key.into());
    let mut buf = data.to_vec();
    if encrypt {
        let pad = 16 - data.len() % 16;
        buf.resize(data.len() + pad, pad as u8);
    } else if buf.is_empty() || !buf.len().is_multiple_of(16) {
        return None;
    }
    for block in buf.as_chunks_mut::<16>().0 {
        let b = <&mut aes::Block>::from(block);
        if encrypt { aes.encrypt_block(b) } else { aes.decrypt_block(b) }
    }
    if encrypt { Some(buf) } else { unpadded(buf) }
}

fn unpadded(mut v: Vec<u8>) -> Option<Vec<u8>> {
    let pad = *v.last()? as usize;
    if pad == 0 || pad > 16 || pad > v.len() {
        return None;
    }
    v.truncate(v.len() - pad);
    Some(v)
}

pub fn md5(parts: &[&[u8]]) -> [u8; 16] {
    use md5::Digest;
    let mut h = md5::Md5::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(b64(b"Man"), "TWFu");
        assert_eq!(b64(b"Ma"), "TWE=");
        assert_eq!(unb64("TWE=").unwrap(), b"Ma");
    }

    #[test]
    fn a_chunked_body_is_joined() {
        let r = parsed(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n")
            .unwrap();
        assert_eq!((r.status, r.body.as_slice()), (200, b"Wikipedia".as_slice()));
    }

    #[test]
    fn cbc_and_ecb_come_back_as_they_went() {
        let (key, iv) = ([7u8; 16], [9u8; 16]);
        for n in [0, 5, 16, 33] {
            let data: Vec<u8> = (0..n as u8).collect();
            assert_eq!(cbc_decrypt(&key, &iv, &cbc_encrypt(&key, &iv, &data)).unwrap(), data);
            assert_eq!(ecb(&key, &ecb(&key, &data, true).unwrap(), false).unwrap(), data);
        }
    }

    #[test]
    fn aes_matches_the_standard_vector() {
        // FIPS-197 appendix C.1, one block, so no padding is involved in the first 16 bytes.
        let key: [u8; 16] = unhex("000102030405060708090a0b0c0d0e0f").unwrap().try_into().unwrap();
        let plain = unhex("00112233445566778899aabbccddeeff").unwrap();
        assert_eq!(hex(&ecb(&key, &plain, true).unwrap()[..16]), "69c4e0d86a7b0430d8cdb78070b4c55a");
    }

    #[test]
    fn a_service_answer_gives_instance_and_port() {
        let mut p = vec![0, 0, 0x84, 0, 0, 0, 0, 2, 0, 0, 0, 1];
        put_name(&mut p, "_wled._tcp.local");
        p.extend_from_slice(&[0, 12, 0, 1, 0, 0, 0, 120]);
        let mut target = Vec::new();
        target.push(4);
        target.extend_from_slice(b"desk");
        target.extend_from_slice(&[0xC0, 12]);
        p.extend_from_slice(&(target.len() as u16).to_be_bytes());
        let instance_at = p.len();
        p.extend_from_slice(&target);
        p.extend_from_slice(&[0xC0, instance_at as u8, 0, 33, 0, 1, 0, 0, 0, 120, 0, 8, 0, 0, 0, 0, 0, 80, 0xC0, 12]);
        p.extend_from_slice(&[0xC0, instance_at as u8, 0, 1, 0, 1, 0, 0, 0, 120, 0, 4, 10, 0, 0, 7]);
        let got = mdns_answers(&p, &["_wled._tcp.local"], IpAddr::from([1, 1, 1, 1]));
        assert_eq!(got, [("_wled._tcp.local".into(), "desk".into(), IpAddr::from([10, 0, 0, 7]), 80)]);
    }
}
