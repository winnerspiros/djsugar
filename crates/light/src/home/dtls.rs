//! A DTLS 1.2 client for one suite, PSK with AES-128-GCM, which is what a Hue bridge's entertainment stream
//! takes. Just enough of the handshake to open the channel, with each flight sent again when an answer is lost.

use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes128Gcm, KeyInit};

use super::{io_err, wire};

const VERSION: [u8; 2] = [0xFE, 0xFD];
const SUITE: [u8; 2] = [0x00, 0xA8];
const HANDSHAKE: u8 = 22;
const CHANGE_CIPHER: u8 = 20;
const APP_DATA: u8 = 23;

pub(crate) fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    use hmac::Mac;
    let mut m = <hmac::Hmac<sha2::Sha256> as hmac::digest::KeyInit>::new_from_slice(key).expect("any key length");
    for p in parts {
        m.update(p);
    }
    m.finalize().into_bytes().into()
}

/// The TLS 1.2 pseudo-random function on SHA-256.
pub(crate) fn prf(secret: &[u8], label: &[u8], seed: &[u8], len: usize) -> Vec<u8> {
    let mut a = hmac(secret, &[label, seed]);
    let mut out = Vec::with_capacity(len + 32);
    while out.len() < len {
        out.extend_from_slice(&hmac(secret, &[&a, label, seed]));
        a = hmac(secret, &[&a]);
    }
    out.truncate(len);
    out
}

/// An open channel: records go out sealed under epoch 1.
#[derive(Debug)]
pub struct Channel {
    s: UdpSocket,
    key: [u8; 16],
    salt: [u8; 4],
    seq: u64,
}

struct Hello {
    s: UdpSocket,
    out_seq: u64,
    msg_seq: u16,
    transcript: Vec<u8>,
}

impl Hello {
    fn record(&mut self, kind: u8, body: &[u8]) -> Vec<u8> {
        let mut r = vec![kind, VERSION[0], VERSION[1], 0, 0];
        r.extend_from_slice(&self.out_seq.to_be_bytes()[2..]);
        r.extend_from_slice(&(body.len() as u16).to_be_bytes());
        r.extend_from_slice(body);
        self.out_seq += 1;
        r
    }

    /// A handshake message with the DTLS header, which the transcript also takes when `kept`.
    fn message(&mut self, kind: u8, body: &[u8], kept: bool) -> Vec<u8> {
        let m = handshake(kind, self.msg_seq, body);
        self.msg_seq += 1;
        if kept {
            self.transcript.extend_from_slice(&m);
        }
        m
    }

    /// Sends `flight` and waits for handshake messages until one of `last` arrives, sending again on silence.
    fn exchange(&mut self, flight: &[Vec<u8>], last: &[u8]) -> std::io::Result<Vec<(u8, Vec<u8>)>> {
        let mut got = Vec::new();
        let mut buf = [0u8; 2048];
        for wait in [500, 1000, 2000, 4000] {
            for d in flight {
                self.s.send(d)?;
            }
            self.s.set_read_timeout(Some(Duration::from_millis(wait)))?;
            while let Ok(n) = self.s.recv(&mut buf) {
                for (kind, body) in records(&buf[..n]) {
                    if kind == HANDSHAKE {
                        got.extend(messages(body));
                    } else if kind == 21 {
                        return Err(io_err(format!("the bridge refused the handshake (alert {body:?})")));
                    }
                }
                if got.iter().any(|(k, _)| last.contains(k)) {
                    return Ok(got);
                }
            }
        }
        Err(io_err("the bridge did not answer the handshake"))
    }
}

fn handshake(kind: u8, seq: u16, body: &[u8]) -> Vec<u8> {
    let len = (body.len() as u32).to_be_bytes();
    let mut m = vec![kind, len[1], len[2], len[3]];
    m.extend_from_slice(&seq.to_be_bytes());
    m.extend_from_slice(&[0, 0, 0, len[1], len[2], len[3]]);
    m.extend_from_slice(body);
    m
}

/// The records in one datagram: (content type, fragment).
fn records(mut d: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = Vec::new();
    while d.len() >= 13 {
        let len = u16::from_be_bytes([d[11], d[12]]) as usize;
        let Some(body) = d.get(13..13 + len) else { break };
        out.push((d[0], body));
        d = &d[13 + len..];
    }
    out
}

/// Whole handshake messages in a record, each kept with its header as the transcript needs it.
fn messages(mut r: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let mut out = Vec::new();
    while r.len() >= 12 {
        let len = u32::from_be_bytes([0, r[1], r[2], r[3]]) as usize;
        let Some(m) = r.get(..12 + len) else { break };
        out.push((m[0], m.to_vec()));
        r = &r[12 + len..];
    }
    out
}

fn client_hello(random: &[u8; 32], cookie: &[u8]) -> Vec<u8> {
    let mut b = VERSION.to_vec();
    b.extend_from_slice(random);
    b.push(0);
    b.push(cookie.len() as u8);
    b.extend_from_slice(cookie);
    b.extend_from_slice(&[0, 2, SUITE[0], SUITE[1], 1, 0]);
    b
}

fn sealed(key: &[u8; 16], salt: &[u8; 4], epoch_seq: u64, kind: u8, plain: &[u8]) -> Vec<u8> {
    let explicit = epoch_seq.to_be_bytes();
    let mut nonce = [0u8; 12];
    nonce[..4].copy_from_slice(salt);
    nonce[4..].copy_from_slice(&explicit);
    let mut aad = explicit.to_vec();
    aad.extend_from_slice(&[kind, VERSION[0], VERSION[1]]);
    aad.extend_from_slice(&(plain.len() as u16).to_be_bytes());
    let cipher = Aes128Gcm::new(&(*key).into());
    let body = cipher.encrypt(&nonce.into(), Payload { msg: plain, aad: &aad }).unwrap_or_default();
    let mut r = vec![kind, VERSION[0], VERSION[1]];
    r.extend_from_slice(&explicit);
    r.extend_from_slice(&((8 + body.len()) as u16).to_be_bytes());
    r.extend_from_slice(&explicit);
    r.extend_from_slice(&body);
    r
}

fn opened(key: &[u8; 16], salt: &[u8; 4], kind: u8, head_seq: &[u8], frag: &[u8]) -> Option<Vec<u8>> {
    let (explicit, body) = (frag.get(..8)?, frag.get(8..)?);
    let mut nonce = [0u8; 12];
    nonce[..4].copy_from_slice(salt);
    nonce[4..].copy_from_slice(explicit);
    let mut aad = head_seq.to_vec();
    aad.extend_from_slice(&[kind, VERSION[0], VERSION[1]]);
    aad.extend_from_slice(&(body.len().checked_sub(16)? as u16).to_be_bytes());
    Aes128Gcm::new(&(*key).into()).decrypt(&nonce.into(), Payload { msg: body, aad: &aad }).ok()
}

impl Channel {
    /// Opens a channel to `at` with the PSK `identity` and `psk` bytes.
    pub fn open(at: SocketAddr, identity: &[u8], psk: &[u8]) -> std::io::Result<Channel> {
        let s = UdpSocket::bind((std::net::Ipv4Addr::UNSPECIFIED, 0))?;
        s.connect(at)?;
        let mut random = [0u8; 32];
        rustls_rustcrypto::provider().secure_random.fill(&mut random).map_err(|_| io_err("no random bytes"))?;
        let mut h = Hello { s, out_seq: 0, msg_seq: 0, transcript: Vec::new() };

        let first = h.message(1, &client_hello(&random, &[]), false);
        let first = h.record(HANDSHAKE, &first);
        let mut answers = h.exchange(&[first], &[2, 3])?;
        if let Some((_, verify)) = answers.iter().find(|(k, _)| *k == 3) {
            let cookie = verify.get(15..15 + *verify.get(14).unwrap_or(&0) as usize).unwrap_or_default().to_vec();
            let second = h.message(1, &client_hello(&random, &cookie), true);
            let second = h.record(HANDSHAKE, &second);
            answers = h.exchange(&[second], &[14])?;
        } else {
            // No cookie asked: the first hello is the one the transcript holds.
            h.transcript = handshake(1, 0, &client_hello(&random, &[]));
            if !answers.iter().any(|(k, _)| *k == 14) {
                answers.extend(h.exchange(&[], &[14])?);
            }
        }
        let mut server_random = [0u8; 32];
        for (kind, m) in &answers {
            if *kind == 2 {
                server_random.copy_from_slice(m.get(14..46).ok_or_else(|| io_err("short server hello"))?);
            }
            if matches!(kind, 2 | 12 | 14) {
                h.transcript.extend_from_slice(m);
            }
        }

        let mut pre = (psk.len() as u16).to_be_bytes().to_vec();
        pre.extend(std::iter::repeat_n(0, psk.len()));
        pre.extend_from_slice(&(psk.len() as u16).to_be_bytes());
        pre.extend_from_slice(psk);
        let master = prf(&pre, b"master secret", &[random, server_random].concat(), 48);
        let block = prf(&master, b"key expansion", &[server_random, random].concat(), 40);
        let key: [u8; 16] = block[..16].try_into().unwrap_or_default();
        let server_key: [u8; 16] = block[16..32].try_into().unwrap_or_default();
        let salt: [u8; 4] = block[32..36].try_into().unwrap_or_default();
        let server_salt: [u8; 4] = block[36..40].try_into().unwrap_or_default();

        let mut kx = (identity.len() as u16).to_be_bytes().to_vec();
        kx.extend_from_slice(identity);
        let kx = h.message(16, &kx, true);
        let kx = h.record(HANDSHAKE, &kx);
        let ccs = h.record(CHANGE_CIPHER, &[1]);
        let verify = prf(&master, b"client finished", &wire::sha256(&[&h.transcript]), 12);
        let fin = h.message(20, &verify, true);
        let fin = sealed(&key, &salt, 1 << 48, HANDSHAKE, &fin);

        let want = prf(&master, b"server finished", &wire::sha256(&[&h.transcript]), 12);
        let mut buf = [0u8; 2048];
        for wait in [500, 1000, 2000, 4000] {
            for d in [&kx, &ccs, &fin] {
                h.s.send(d)?;
            }
            h.s.set_read_timeout(Some(Duration::from_millis(wait)))?;
            while let Ok(n) = h.s.recv(&mut buf) {
                let d = &buf[..n];
                let mut at = 0;
                while let Some(head) = d.get(at..at + 13) {
                    let len = u16::from_be_bytes([head[11], head[12]]) as usize;
                    let Some(frag) = d.get(at + 13..at + 13 + len) else { break };
                    if head[0] == 21 && head[3..5] == [0, 0] {
                        return Err(io_err("the bridge refused the key (wrong client key?)"));
                    }
                    if head[0] == HANDSHAKE && head[3..5] == [0, 1] {
                        let plain = opened(&server_key, &server_salt, HANDSHAKE, &head[3..11], frag);
                        if plain.as_deref().and_then(|p| p.get(12..24)) == Some(&want[..]) {
                            h.s.set_read_timeout(None)?;
                            return Ok(Channel { s: h.s, key, salt, seq: 1 });
                        }
                        return Err(io_err("the bridge's finish did not check"));
                    }
                    at += 13 + len;
                }
            }
        }
        Err(io_err("the bridge did not finish the handshake"))
    }

    pub fn send(&mut self, data: &[u8]) -> std::io::Result<()> {
        let r = sealed(&self.key, &self.salt, (1 << 48) | self.seq, APP_DATA, data);
        self.seq += 1;
        self.s.send(&r).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prf_matches_the_published_vector() {
        let secret = wire::unhex("9bbe436ba940f017b17652849a71db35").unwrap();
        let seed = wire::unhex("a0ba9f936cda311827a6f796ffd5198c").unwrap();
        let out = prf(&secret, b"test label", &seed, 16);
        assert_eq!(wire::hex(&out), "e3f229ba727be17b8d122620557cd453");
    }

    #[test]
    fn a_sealed_record_opens() {
        let (key, salt) = ([5u8; 16], [6u8; 4]);
        let r = sealed(&key, &salt, (1 << 48) | 7, APP_DATA, b"hello");
        let (kind, frag) = records(&r)[0];
        assert_eq!(kind, APP_DATA);
        assert_eq!(opened(&key, &salt, APP_DATA, &r[3..11], frag).unwrap(), b"hello");
    }

    #[test]
    fn messages_keep_their_headers() {
        let m = handshake(14, 2, &[]);
        assert_eq!(messages(&m), [(14, m.clone())]);
    }
}
