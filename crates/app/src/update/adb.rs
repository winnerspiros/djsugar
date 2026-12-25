//! A small adb client: the app talks to the phone's own adbd on 127.0.0.1 (open after `adb tcpip 5555`, until
//! the phone restarts) to start the install helper again with no PC and no Wi-Fi. Its RSA key is its own; the
//! phone asks once to allow it, as for a computer.

use num_bigint::BigUint;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

const CNXN: u32 = 0x4e58_4e43;
const AUTH: u32 = 0x4854_5541;
const OPEN: u32 = 0x4e45_504f;
const OKAY: u32 = 0x5941_4b4f;
const WRTE: u32 = 0x4554_5257;
const CLSE: u32 = 0x4553_4c43;
const STLS: u32 = 0x534c_5453;
const VERSION: u32 = 0x0100_0001;
const MAX: u32 = 256 * 1024;
const BITS: usize = 2048;

/// An RSA key as adbd wants: the modulus and the private exponent (the public one is 65537).
#[derive(Clone)]
pub struct Key {
    pub(super) n: BigUint,
    d: BigUint,
}

/// A byte stream adb messages go over: plain TCP, or TLS for wireless debugging.
pub trait Io: Read + Write + Send {}
impl<T: Read + Write + Send> Io for T {}

/// Fills `b` from the system's secure random source, on every OS (Windows has no /dev/urandom).
pub(super) fn fill(b: &mut [u8]) -> std::io::Result<()> {
    rustls_rustcrypto::provider().secure_random.fill(b).map_err(|_| std::io::Error::other("no secure random source"))
}

fn random(bytes: usize) -> std::io::Result<Vec<u8>> {
    let mut v = vec![0; bytes];
    fill(&mut v)?;
    Ok(v)
}

const SMALL: [u32; 24] = [3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71, 73, 79, 83, 89, 97];

/// Miller-Rabin with 24 random bases, after the small primes.
fn prime(p: &BigUint) -> std::io::Result<bool> {
    if SMALL.iter().any(|&s| (p % s) == BigUint::from(0u32)) {
        return Ok(false);
    }
    let one = BigUint::from(1u32);
    let less = p - &one;
    let twos = less.trailing_zeros().unwrap_or(0);
    let odd = &less >> twos;
    'bases: for _ in 0..24 {
        let a = BigUint::from_bytes_be(&random(p.bits() as usize / 8)?) % (p - 3u32) + 2u32;
        let mut x = a.modpow(&odd, p);
        if x == one || x == less {
            continue;
        }
        for _ in 1..twos {
            x = x.modpow(&BigUint::from(2u32), p);
            if x == less {
                continue 'bases;
            }
        }
        return Ok(false);
    }
    Ok(true)
}

fn half_prime() -> std::io::Result<BigUint> {
    loop {
        let mut b = random(BITS / 16)?;
        b[0] |= 0xc0;
        *b.last_mut().unwrap_or(&mut 0) |= 1;
        let p = BigUint::from_bytes_be(&b);
        if (&p - 1u32) % 65537u32 != BigUint::from(0u32) && prime(&p)? {
            return Ok(p);
        }
    }
}

impl Key {
    /// The app's key, made once (a few seconds) and kept in `dir`.
    pub fn load(dir: &Path) -> std::io::Result<Key> {
        let at = dir.join("adbkey");
        if let Ok(text) = std::fs::read_to_string(&at) {
            let mut l = text.lines().filter_map(|l| BigUint::parse_bytes(l.as_bytes(), 16));
            if let (Some(n), Some(d)) = (l.next(), l.next()) {
                return Ok(Key { n, d });
            }
        }
        let (p, q) = (half_prime()?, half_prime()?);
        let phi = (&p - 1u32) * (&q - 1u32);
        let d = BigUint::from(65537u32).modinv(&phi).ok_or(std::io::ErrorKind::InvalidData)?;
        let key = Key { n: p * q, d };
        std::fs::write(&at, format!("{:x}\n{:x}\n", key.n, key.d))?;
        Ok(key)
    }

    /// adbd's token signed as OpenSSL's RSA_sign with SHA-1 does: the token taken as the digest.
    pub fn sign(&self, token: &[u8]) -> Vec<u8> {
        const SHA1: [u8; 15] =
            [0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2b, 0x0e, 0x03, 0x02, 0x1a, 0x05, 0x00, 0x04, 0x14];
        self.pkcs1(&SHA1, token)
    }

    /// A PKCS #1 v1.5 signature of `digest`, behind its algorithm's `prefix`.
    pub(super) fn pkcs1(&self, prefix: &[u8], digest: &[u8]) -> Vec<u8> {
        let k = BITS / 8;
        let mut em = vec![0xff; k];
        em[0] = 0;
        em[1] = 1;
        let tail = prefix.len() + digest.len();
        em[k - tail - 1] = 0;
        em[k - tail..k - digest.len()].copy_from_slice(prefix);
        em[k - digest.len()..].copy_from_slice(digest);
        self.raw(&em)
    }

    /// The private operation on a whole encoded block.
    pub(super) fn raw(&self, em: &[u8]) -> Vec<u8> {
        pad(BigUint::from_bytes_be(em).modpow(&self.d, &self.n).to_bytes_be(), BITS / 8)
    }

    /// The public key in Android's own layout, base64, with a name: what the phone shows and keeps.
    pub fn public(&self) -> String {
        let words = BITS / 32;
        let n0 = self.n.to_u32_digits()[0];
        let mut inv = 1u32;
        for _ in 0..5 {
            inv = inv.wrapping_mul(2u32.wrapping_sub(n0.wrapping_mul(inv)));
        }
        let rr = (BigUint::from(1u32) << (2 * BITS)) % &self.n;
        let mut raw = Vec::with_capacity(8 + words * 8 + 4);
        raw.extend((words as u32).to_le_bytes());
        raw.extend(inv.wrapping_neg().to_le_bytes());
        for v in [&self.n, &rr] {
            let mut le = v.to_bytes_le();
            le.resize(words * 4, 0);
            raw.extend(le);
        }
        raw.extend(65537u32.to_le_bytes());
        format!("{} djsugar@phone", base64(&raw))
    }
}

fn pad(mut v: Vec<u8>, k: usize) -> Vec<u8> {
    while v.len() < k {
        v.insert(0, 0);
    }
    v
}

fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in b.chunks(3) {
        let n =
            (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            s.push(if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

fn send(s: &mut dyn Io, cmd: u32, a0: u32, a1: u32, data: &[u8]) -> std::io::Result<()> {
    let sum = data.iter().map(|&b| u32::from(b)).fold(0u32, u32::wrapping_add);
    let mut m = Vec::with_capacity(24 + data.len());
    for w in [cmd, a0, a1, data.len() as u32, sum, !cmd] {
        m.extend(w.to_le_bytes());
    }
    m.extend(data);
    s.write_all(&m)
}

fn take(s: &mut dyn Io) -> std::io::Result<(u32, u32, u32, Vec<u8>)> {
    let mut h = [0u8; 24];
    s.read_exact(&mut h)?;
    let w = |i: usize| u32::from_le_bytes([h[i * 4], h[i * 4 + 1], h[i * 4 + 2], h[i * 4 + 3]]);
    if w(3) > MAX {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; w(3) as usize];
    s.read_exact(&mut data)?;
    Ok((w(0), w(1), w(2), data))
}

/// Connects and signs in: by key on a plain port, where the phone asks once to allow it, so up to a minute
/// goes by; by TLS with the paired key on wireless debugging's port.
fn connect(addr: &str, key: &Key) -> std::io::Result<Box<dyn Io>> {
    let tcp = TcpStream::connect_timeout(
        &addr.parse().map_err(|_| std::io::ErrorKind::InvalidInput)?,
        Duration::from_secs(3),
    )?;
    tcp.set_read_timeout(Some(Duration::from_secs(60)))?;
    let mut s: Box<dyn Io> = Box::new(tcp);
    send(&mut *s, CNXN, VERSION, MAX, b"host::\0")?;
    let mut signed = false;
    loop {
        let (cmd, a0, _, data) = take(&mut *s)?;
        match cmd {
            CNXN => return Ok(s),
            AUTH if a0 == 1 && !signed => {
                signed = true;
                send(&mut *s, AUTH, 2, 0, &key.sign(&data))?;
            }
            AUTH if a0 == 1 => send(&mut *s, AUTH, 3, 0, format!("{}\0", key.public()).as_bytes())?,
            STLS => {
                send(&mut *s, STLS, a0, 0, &[])?;
                s = super::pair::tls(s, key)?;
            }
            _ => return Err(std::io::Error::other(format!("adbd said {cmd:08x}"))),
        }
    }
}

/// Runs `cmd` in a shell on the phone over adbd at `addr`: what it printed.
pub fn shell(addr: &str, key: &Key, cmd: &str) -> std::io::Result<String> {
    service(addr, key, &format!("shell:{cmd}"))
}

/// Opens one of adbd's services (`shell:…`, `tcpip:5555`) and reads it to its end.
pub fn service(addr: &str, key: &Key, what: &str) -> std::io::Result<String> {
    let mut s = connect(addr, key)?;
    send(&mut *s, OPEN, 1, 0, format!("{what}\0").as_bytes())?;
    let mut out = Vec::new();
    loop {
        let (c, a0, _, data) = match take(&mut *s) {
            Ok(m) => m,
            // tcpip restarts adbd, which ends the stream mid-way.
            Err(_) if !out.is_empty() => break,
            Err(e) => return Err(e),
        };
        match c {
            WRTE => {
                out.extend(data);
                send(&mut *s, OKAY, 1, a0, &[])?;
            }
            CLSE => break,
            OKAY => {}
            _ => return Err(std::io::Error::other(format!("adbd said {c:08x}"))),
        }
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_pads_as_the_standard() {
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
    }

    #[test]
    fn a_small_key_signs_and_checks() {
        let (p, q) = (BigUint::from(61u32), BigUint::from(53u32));
        let n = &p * &q;
        let d = BigUint::from(17u32).modinv(&BigUint::from(3120u32)).unwrap();
        let m = BigUint::from(65u32);
        assert_eq!(m.modpow(&d, &n).modpow(&BigUint::from(17u32), &n), m);
        assert!(
            prime(&BigUint::from(1_000_000_007u32)).unwrap() && !prime(&BigUint::from(1_000_000_011u64 * 3)).unwrap()
        );
    }
}
