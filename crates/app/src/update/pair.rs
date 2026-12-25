//! Wireless debugging's pairing, as `adb pair` does it, from the phone itself: TLS 1.3 with the app's adb key in
//! a certificate, SPAKE2 (BoringSSL's, on edwards25519) over the 6-digit code and the TLS session's exported key,
//! then each side's key sent sealed with AES-128-GCM.

use super::adb::{Io, Key};
use curve25519_dalek::edwards::{CompressedEdwardsY, EdwardsPoint};
use curve25519_dalek::traits::Identity;
use num_bigint::BigUint;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use sha2::{Digest, Sha256, Sha512};
use std::io::{Read, Write};
use std::sync::Arc;

/// The order of edwards25519's prime subgroup.
fn order() -> BigUint {
    (BigUint::from(1u32) << 252) + "27742317777372353535851937790883648493".parse::<BigUint>().unwrap_or_default()
}

/// BoringSSL's points M and N: the first entries (x, y little-endian) of its precomputed tables.
const M_XY: [u8; 64] = hex(
    b"c8a663c597f1ee40ab6242ee256f326c752ca7d3bd323b1e119cbd04a9786f455ada7e4bf6ddd9adb6626d32131c6b5c51a1e347a3478f53cfcf441b88eed12e",
);
const N_XY: [u8; 64] = hex(
    b"201bc5b343177110441e73b3ae3fbf9ff544c8138fd101c28a1a6dea4d005d6e10e3df0ae37d8e7a99b5fe74b44672103dbddcbd06af680d71329a11693bc778",
);

const fn hex(s: &[u8; 128]) -> [u8; 64] {
    let mut out = [0u8; 64];
    let mut i = 0;
    while i < 64 {
        out[i] = digit(s[2 * i]) << 4 | digit(s[2 * i + 1]);
        i += 1;
    }
    out
}

const fn digit(c: u8) -> u8 {
    if c >= b'a' { c - b'a' + 10 } else { c - b'0' }
}

fn point(xy: &[u8; 64]) -> EdwardsPoint {
    let mut y = [0u8; 32];
    y.copy_from_slice(&xy[32..]);
    y[31] |= (xy[0] & 1) << 7;
    CompressedEdwardsY(y).decompress().unwrap_or_else(EdwardsPoint::identity)
}

/// `k·p` for a whole integer `k`, not reduced: the points may carry a small-order part, as BoringSSL's do.
fn mul(p: &EdwardsPoint, k: &BigUint) -> EdwardsPoint {
    let mut r = EdwardsPoint::identity();
    for i in (0..k.bits()).rev() {
        r = r + r;
        if k.bit(i) {
            r += p;
        }
    }
    r
}

fn le(b: &[u8]) -> BigUint {
    BigUint::from_bytes_le(b)
}

/// One side of SPAKE2: alice is the client, and masks with M.
pub struct Spake {
    alice: bool,
    private: BigUint,
    scalar: BigUint,
    hash: [u8; 64],
    pub msg: [u8; 32],
}

const CLIENT: &[u8] = b"adb pair client\0";
const SERVER: &[u8] = b"adb pair server\0";

impl Spake {
    pub fn new(alice: bool, password: &[u8], random64: &[u8; 64]) -> Spake {
        let l = order();
        let private = (le(random64) % &l) << 3;
        let hash: [u8; 64] = Sha512::digest(password).into();
        let mut scalar = le(&hash) % &l;
        // BoringSSL's "password scalar hack": multiples of the order are added until the low three bits are 0.
        for (bit, times) in [(0, 1u32), (1, 2), (2, 4)] {
            if scalar.bit(bit) {
                scalar += &l * times;
            }
        }
        let (mine, _) = if alice { (M_XY, N_XY) } else { (N_XY, M_XY) };
        let p = curve25519_dalek::constants::ED25519_BASEPOINT_POINT;
        let msg = (mul(&p, &private) + mul(&point(&mine), &scalar)).compress().to_bytes();
        Spake { alice, private, scalar, hash, msg }
    }

    /// The shared key from the other side's message; None for a message that is no point.
    pub fn finish(&self, theirs: &[u8]) -> Option<[u8; 64]> {
        let q = CompressedEdwardsY(theirs.try_into().ok()?).decompress()?;
        let peer = if self.alice { N_XY } else { M_XY };
        let dh = mul(&(q - mul(&point(&peer), &self.scalar)), &self.private).compress().to_bytes();
        let mut sha = Sha512::new();
        let mut put = |d: &[u8]| {
            sha.update((d.len() as u64).to_le_bytes());
            sha.update(d);
        };
        let (a, b, am, bm) =
            if self.alice { (CLIENT, SERVER, &self.msg[..], theirs) } else { (CLIENT, SERVER, theirs, &self.msg[..]) };
        for d in [a, b, am, bm, &dh[..], &self.hash[..]] {
            put(d);
        }
        Some(sha.finalize().into())
    }
}

/// AES-128-GCM keyed from the SPAKE2 key by HKDF-SHA256, each way its own counter as the nonce.
pub struct Seal {
    key: aes_gcm::Aes128Gcm,
    sent: u64,
    read: u64,
}

impl Seal {
    pub fn new(material: &[u8]) -> Seal {
        use aes_gcm::KeyInit;
        let mut k = [0u8; 16];
        let _ = hkdf::Hkdf::<Sha256>::new(None, material).expand(b"adb pairing_auth aes-128-gcm key", &mut k);
        Seal { key: aes_gcm::Aes128Gcm::new(&k.into()), sent: 0, read: 0 }
    }

    fn nonce(n: u64) -> aes_gcm::Nonce<aes_gcm::aead::consts::U12> {
        let mut b = [0u8; 12];
        b[..8].copy_from_slice(&n.to_le_bytes());
        b.into()
    }

    pub fn seal(&mut self, data: &[u8]) -> Vec<u8> {
        use aes_gcm::aead::Aead;
        self.sent += 1;
        self.key.encrypt(&Self::nonce(self.sent - 1), data).unwrap_or_default()
    }

    pub fn open(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        use aes_gcm::aead::Aead;
        self.read += 1;
        self.key.decrypt(&Self::nonce(self.read - 1), data).ok()
    }
}

/// DER, by hand: a tag with its length.
fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    let n = body.len();
    if n < 128 {
        v.push(n as u8);
    } else {
        let len: Vec<u8> = n.to_be_bytes().into_iter().skip_while(|&b| b == 0).collect();
        v.push(0x80 | len.len() as u8);
        v.extend(len);
    }
    v.extend(body);
    v
}

fn int(b: &[u8]) -> Vec<u8> {
    let mut b: Vec<u8> = b.iter().copied().skip_while(|&x| x == 0).collect();
    if b.first().is_none_or(|&x| x & 0x80 != 0) {
        b.insert(0, 0);
    }
    tlv(0x02, &b)
}

const SHA256_RSA: &[u8] = &[0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b, 0x05, 0x00];
const RSA: &[u8] = &[0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00];
const SHA256_INFO: [u8; 19] =
    [0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00, 0x04, 0x20];

/// A self-signed certificate of the adb key, as adb's own (CN=Adb): adbd knows the key inside, not the name.
pub fn certificate(key: &Key) -> Vec<u8> {
    let name = tlv(0x30, &tlv(0x31, &tlv(0x30, &[&[0x06, 0x03, 0x55, 0x04, 0x03][..], &tlv(0x0c, b"Adb")].concat())));
    let rsa = tlv(0x30, &[int(&key.n.to_bytes_be()), int(&[1, 0, 1])].concat());
    let mut bits = vec![0];
    bits.extend(rsa);
    let spki = tlv(0x30, &[tlv(0x30, RSA), tlv(0x03, &bits)].concat());
    let validity = tlv(0x30, &[tlv(0x17, b"250101000000Z"), tlv(0x17, b"491231235959Z")].concat());
    let tbs = tlv(
        0x30,
        &[tlv(0xa0, &int(&[2])), int(&[1]), tlv(0x30, SHA256_RSA), name.clone(), validity, name, spki].concat(),
    );
    let mut sig = vec![0];
    sig.extend(key.pkcs1(&SHA256_INFO, &Sha256::digest(&tbs)));
    tlv(0x30, &[tbs, tlv(0x30, SHA256_RSA), tlv(0x03, &sig)].concat())
}

/// RSA-PSS with SHA-256 and a 32-byte salt, TLS 1.3's signature for an RSA key.
fn pss(key: &Key, msg: &[u8]) -> Vec<u8> {
    let k = 256;
    let salt = random::<32>();
    let h = Sha256::new().chain_update([0u8; 8]).chain_update(Sha256::digest(msg)).chain_update(salt).finalize();
    let mut db = vec![0u8; k - 33];
    db[k - 33 - 33] = 1;
    db[k - 33 - 32..].copy_from_slice(&salt);
    let mut mask = Vec::with_capacity(db.len() + 32);
    for c in 0u32.. {
        if mask.len() >= db.len() {
            break;
        }
        mask.extend(Sha256::new().chain_update(h).chain_update(c.to_be_bytes()).finalize());
    }
    db.iter_mut().zip(&mask).for_each(|(d, m)| *d ^= m);
    db[0] &= 0x7f;
    db.extend(h);
    db.push(0xbc);
    key.raw(&db)
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    b
}

#[derive(Debug)]
struct AnyServer;

/// Any certificate of adbd's: pairing proves the peer by the code, and the connection is to the phone itself.
impl ServerCertVerifier for AnyServer {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        use SignatureScheme as S;
        vec![S::RSA_PSS_SHA256, S::RSA_PSS_SHA384, S::RSA_PSS_SHA512, S::ECDSA_NISTP256_SHA256, S::ED25519]
    }
}

#[derive(Debug)]
struct Signs(Arc<Key>);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("adb key")
    }
}

impl rustls::sign::SigningKey for Signs {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn rustls::sign::Signer>> {
        offered.contains(&SignatureScheme::RSA_PSS_SHA256).then(|| Box::new(Signs(self.0.clone())) as _)
    }

    fn algorithm(&self) -> rustls::SignatureAlgorithm {
        rustls::SignatureAlgorithm::RSA
    }
}

impl rustls::sign::Signer for Signs {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        Ok(pss(&self.0, message))
    }

    fn scheme(&self) -> SignatureScheme {
        SignatureScheme::RSA_PSS_SHA256
    }
}

#[derive(Debug)]
struct Mine(Arc<rustls::sign::CertifiedKey>);

impl rustls::client::ResolvesClientCert for Mine {
    fn resolve(&self, _: &[&[u8]], _: &[SignatureScheme]) -> Option<Arc<rustls::sign::CertifiedKey>> {
        Some(self.0.clone())
    }

    fn has_certs(&self) -> bool {
        true
    }
}

type Tls = rustls::StreamOwned<rustls::ClientConnection, Box<dyn Io>>;

/// A TLS 1.3 client over `io`, showing the adb key's certificate, its handshake done.
fn client(io: Box<dyn Io>, key: &Key) -> std::io::Result<Tls> {
    let err = |e: rustls::Error| std::io::Error::other(e.to_string());
    let key = Arc::new(key.clone());
    let certified =
        rustls::sign::CertifiedKey::new(vec![CertificateDer::from(certificate(&key))], Arc::new(Signs(key)));
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(err)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyServer))
        .with_client_cert_resolver(Arc::new(Mine(Arc::new(certified))));
    let name = ServerName::try_from("127.0.0.1").map_err(|e| std::io::Error::other(e.to_string()))?;
    let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(err)?;
    let mut tls = rustls::StreamOwned::new(conn, io);
    while tls.conn.is_handshaking() {
        tls.conn.complete_io(&mut tls.sock)?;
    }
    Ok(tls)
}

/// The adb connection taken over by TLS after adbd asked for it (STLS).
pub fn tls(io: Box<dyn Io>, key: &Key) -> std::io::Result<Box<dyn Io>> {
    Ok(Box::new(client(io, key)?))
}

fn packet(tls: &mut Tls, kind: u8, body: &[u8]) -> std::io::Result<()> {
    let mut h = vec![1, kind];
    h.extend((body.len() as u32).to_be_bytes());
    h.extend(body);
    tls.write_all(&h)?;
    tls.flush()
}

fn unpack(tls: &mut Tls, kind: u8) -> std::io::Result<Vec<u8>> {
    let mut h = [0u8; 6];
    tls.read_exact(&mut h)?;
    let n = u32::from_be_bytes([h[2], h[3], h[4], h[5]]) as usize;
    if h[0] != 1 || h[1] != kind || n == 0 || n > 16384 {
        return Err(std::io::Error::other("the phone's pairing answer was not understood"));
    }
    let mut b = vec![0; n];
    tls.read_exact(&mut b)?;
    Ok(b)
}

/// Pairs with wireless debugging's pairing port at `addr` using the 6-digit `code`: Ok once the phone keeps
/// the app's key, so later connections need no code.
pub fn pair(addr: &str, code: &str, key: &Key) -> std::io::Result<()> {
    let tcp = std::net::TcpStream::connect_timeout(
        &addr.parse().map_err(|_| std::io::ErrorKind::InvalidInput)?,
        std::time::Duration::from_secs(3),
    )?;
    tcp.set_read_timeout(Some(std::time::Duration::from_secs(20)))?;
    let mut tls = client(Box::new(tcp), key)?;
    let exported = tls
        .conn
        .export_keying_material([0u8; 64], b"adb-label\0", None)
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    let password = [code.trim().as_bytes(), &exported].concat();
    let spake = Spake::new(true, &password, &random::<64>());
    packet(&mut tls, 0, &spake.msg)?;
    let theirs = unpack(&mut tls, 0)?;
    let shared =
        spake.finish(&theirs).ok_or_else(|| std::io::Error::other("the phone's pairing answer was no point"))?;
    let mut seal = Seal::new(&shared);
    let mut info = vec![0u8; 8192];
    let public = key.public();
    info[1..1 + public.len()].copy_from_slice(public.as_bytes());
    packet(&mut tls, 1, &seal.seal(&info))?;
    let back = unpack(&mut tls, 1)?;
    match seal.open(&back) {
        Some(peer) if peer.len() == 8192 => Ok(()),
        _ => Err(std::io::Error::other("wrong pairing code")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m_and_n_are_boringssls_points_from_their_seeds() {
        for (seed, xy) in
            [(&b"edwards25519 point generation seed (M)"[..], M_XY), (b"edwards25519 point generation seed (N)", N_XY)]
        {
            let mut v: [u8; 32] = Sha256::digest(seed).into();
            let found = loop {
                if let Some(p) = CompressedEdwardsY(v).decompress() {
                    break p;
                }
                v = Sha256::digest(v).into();
            };
            assert_eq!(found, point(&xy));
        }
    }

    #[test]
    fn both_sides_reach_one_key_only_with_one_code() {
        let a = Spake::new(true, b"123456", &[7; 64]);
        let b = Spake::new(false, b"123456", &[9; 64]);
        let c = Spake::new(false, b"654321", &[9; 64]);
        assert_eq!(a.finish(&b.msg), b.finish(&a.msg));
        assert_ne!(a.finish(&c.msg), c.finish(&a.msg));
    }

    #[test]
    fn sealed_opens_in_order() {
        let (mut a, mut b) = (Seal::new(&[1; 64]), Seal::new(&[1; 64]));
        let x = a.seal(b"one");
        let y = a.seal(b"two");
        assert_eq!(b.open(&x).as_deref(), Some(&b"one"[..]));
        assert_eq!(b.open(&y).as_deref(), Some(&b"two"[..]));
    }
}
