//! Xiaomi Mi Home lamps over miIO: UDP 54321, packets sealed with the device's 16-byte token (shown in the
//! maker's cloud account). A hello gives the device id and its clock, which every packet must carry.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use super::micloud::Session;
use super::{Brand, Found, io_err, scaled, wire};
use super::{Lamp, Look};

const PORT: u16 = 54321;

fn hello() -> [u8; 32] {
    let mut p = [0xFF; 32];
    p[..4].copy_from_slice(&[0x21, 0x31, 0x00, 0x20]);
    p
}

pub fn discover(wait: Duration) -> Vec<Found> {
    let Ok(s) = wire::udp() else {
        log::warn!("lamps: miio could not open a UDP socket");
        return Vec::new();
    };
    wire::gather(&s, &hello(), (wire::BROADCAST, PORT).into(), wait)
        .into_iter()
        .filter(|(_, b)| b.len() >= 32 && b[..2] == [0x21, 0x31])
        .map(|(from, b)| {
            let id = u32::from_be_bytes([b[8], b[9], b[10], b[11]]).to_string();
            Found { brand: Brand::Miio, ip: from.ip(), port: PORT, name: format!("Mi {id}"), id }
        })
        .collect()
}

/// A packet sealed with `token` for device `id` at device time `stamp`.
pub(crate) fn sealed(token: &[u8; 16], id: u32, stamp: u32, json: &[u8]) -> Vec<u8> {
    let key = wire::md5(&[token]);
    let iv = wire::md5(&[&key, token]);
    let body = wire::cbc_encrypt(&key, &iv, json);
    let mut p = Vec::with_capacity(32 + body.len());
    p.extend_from_slice(&[0x21, 0x31]);
    p.extend_from_slice(&((32 + body.len()) as u16).to_be_bytes());
    p.extend_from_slice(&[0; 4]);
    p.extend_from_slice(&id.to_be_bytes());
    p.extend_from_slice(&stamp.to_be_bytes());
    p.extend_from_slice(token);
    p.extend_from_slice(&body);
    let sum = wire::md5(&[&p]);
    p[16..32].copy_from_slice(&sum);
    p
}

/// The JSON inside a packet from the device, opened with `token`.
pub(crate) fn opened(token: &[u8; 16], p: &[u8]) -> Option<Vec<u8>> {
    let key = wire::md5(&[token]);
    let iv = wire::md5(&[&key, token]);
    wire::cbc_decrypt(&key, &iv, p.get(32..)?)
}

/// How a bulb takes commands: newer ones only by spec properties, older ones by named methods.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Speech {
    Spec,
    Methods,
}

#[derive(Debug)]
pub struct Miio {
    name: String,
    s: UdpSocket,
    token: [u8; 16],
    id: u32,
    stamp: u32,
    since: Instant,
    seq: u32,
    shown: Shown,
    speech: Speech,
    at: IpAddr,
}

impl Miio {
    /// `token` as the 32 hex digits the account shows. After the hello (see `greeted`) the bulb is asked
    /// which speech it takes.
    pub fn new(ip: IpAddr, name: &str, token: &str, did: Option<u32>) -> std::io::Result<Miio> {
        let token: [u8; 16] =
            wire::unhex(token).and_then(|t| t.try_into().ok()).ok_or_else(|| io_err("a token is 32 hex digits"))?;
        let s = wire::udp()?;
        s.connect(SocketAddr::new(ip, PORT))?;
        let (at, b) = greeted(&s, ip, did).ok_or_else(|| {
            log::warn!("mi bulb {ip}: no hello on UDP {PORT}, asked directly and by broadcast");
            io_err("the bulb did not answer on this network")
        })?;
        if at != ip {
            log::info!("mi bulb: answered from {at}, not {ip}");
            s.connect(SocketAddr::new(at, PORT))?;
        }
        s.set_read_timeout(Some(Duration::from_millis(1500)))?;
        let n = b.len();
        let id = u32::from_be_bytes([b[8], b[9], b[10], b[11]]);
        let stamp = u32::from_be_bytes([b[12], b[13], b[14], b[15]]);
        log::info!("mi bulb {ip}: hello from device {id} ({n} bytes)");
        let mut m = Miio {
            name: name.into(),
            s,
            token,
            id,
            stamp,
            since: Instant::now(),
            seq: 0,
            shown: Shown::default(),
            speech: Speech::Spec,
            at,
        };
        let power = serde_json::json!([{"did": id.to_string(), "siid": 2, "piid": 1}]);
        m.speech = match m.ask("get_properties", power) {
            Ok(v) => spoken(&v),
            Err(e) => {
                log::warn!("mi bulb {ip}: no answer to the token ({e}); is it this bulb's token?");
                return Err(io_err("the bulb ignored the token: sign in again or check the token"));
            }
        };
        log::info!("mi bulb {ip}: speaks {:?}", m.speech);
        m.s.set_nonblocking(true)?;
        Ok(m)
    }

    fn packet(&mut self, method: &str, params: serde_json::Value) -> Vec<u8> {
        self.seq += 1;
        let json = serde_json::json!({"id": self.seq, "method": method, "params": params}).to_string();
        let stamp = self.stamp.wrapping_add(self.since.elapsed().as_secs() as u32);
        sealed(&self.token, self.id, stamp, json.as_bytes())
    }

    /// A call whose answer is awaited, for setup only.
    fn ask(&mut self, method: &str, params: serde_json::Value) -> std::io::Result<serde_json::Value> {
        let p = self.packet(method, params);
        self.s.send(&p)?;
        let mut b = [0u8; 1024];
        let n = self.s.recv(&mut b)?;
        let json = opened(&self.token, &b[..n]).ok_or_else(|| io_err("the answer did not open with the token"))?;
        serde_json::from_slice(&json).map_err(io_err)
    }

    /// Asks the bulb to take the LAN protocol too; true when it says it will.
    fn allow_lan(&mut self) -> bool {
        let waits = self.s.set_nonblocking(false).is_ok();
        let said = waits
            && matches!(self.ask("set_ps", serde_json::json!(["cfg_lan_ctrl", "1"])), Ok(v) if v["result"][0] == "ok");
        self.s.set_nonblocking(true).is_ok() && said
    }

    fn call(&mut self, method: &str, params: serde_json::Value) -> std::io::Result<()> {
        let p = self.packet(method, params);
        self.s.send(&p).map(drop)?;
        // Answers are drained, not awaited: a show does not stall on a lamp.
        let mut b = [0u8; 512];
        while self.s.recv(&mut b).is_ok() {}
        Ok(())
    }
}

/// The bulb's hello and where it came from: asked directly with ever longer waits (a bulb waking from idle
/// drops the first), then by broadcast to all and to the subnet, known by its device id where the cloud gave
/// one, so a bulb the router gave a new address is still found.
fn greeted(s: &UdpSocket, ip: IpAddr, did: Option<u32>) -> Option<(IpAddr, Vec<u8>)> {
    let mut b = [0u8; 64];
    for wait in [800, 1500, 2500] {
        s.set_read_timeout(Some(Duration::from_millis(wait))).ok()?;
        if s.send(&hello()).is_ok()
            && let Ok(n) = s.recv(&mut b)
            && n >= 32
        {
            return Some((ip, b[..n].to_vec()));
        }
    }
    let open = wire::udp().ok()?;
    let subnet = match super::yeelight::local_ip_toward(ip) {
        Ok(IpAddr::V4(me)) => std::net::Ipv4Addr::from(me.to_bits() | 0xFF),
        _ => wire::BROADCAST,
    };
    let ours =
        |from: &SocketAddr, p: &[u8]| p.len() >= 32 && did.map_or(from.ip() == ip, |d| p[8..12] == d.to_be_bytes());
    [wire::BROADCAST, subnet, wire::BROADCAST].into_iter().find_map(|to| {
        let heard = wire::gather(&open, &hello(), (to, PORT).into(), Duration::from_millis(1500));
        heard.into_iter().find(|(from, p)| ours(from, p)).map(|(from, p)| (from.ip(), p))
    })
}

/// How often a bulb run through the cloud is tried on the LAN again.
const LAN_EVERY: Duration = Duration::from_secs(30);

type Dialled = std::sync::mpsc::Receiver<std::io::Result<super::yeelight::Yeelight>>;

/// A spec bulb reached through the signed-in account when this network does not reach it. Its probes try the
/// LAN off the lamp's thread now and then; once the bulb answers there, the looks go that way.
#[derive(Debug)]
pub struct Cloud {
    name: String,
    session: Session,
    did: u32,
    shown: Shown,
    ip: IpAddr,
    lan: Option<super::yeelight::Yeelight>,
    dialling: Option<Dialled>,
    tried: Option<std::time::Instant>,
}

impl Cloud {
    /// Takes the LAN once a try has reached the bulb; starts another try when the last is old enough.
    fn try_lan(&mut self) {
        if let Some(rx) = &self.dialling {
            match rx.try_recv() {
                Ok(Ok(y)) => {
                    log::info!("mi bulb {}: reached on the LAN now, music mode", self.ip);
                    self.lan = Some(y);
                    self.dialling = None;
                }
                Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => self.dialling = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
            return;
        }
        if self.lan.is_some() || self.tried.is_some_and(|t| t.elapsed() < LAN_EVERY) {
            return;
        }
        self.tried = Some(std::time::Instant::now());
        let (tx, rx) = std::sync::mpsc::channel();
        let (ip, name) = (self.ip, self.name.clone());
        std::thread::spawn(move || {
            let _ = tx.send(super::yeelight::Yeelight::new(ip, super::yeelight::PORT, &name, true));
        });
        self.dialling = Some(rx);
    }
}

impl Lamp for Cloud {
    fn name(&self) -> &str {
        &self.name
    }
    /// A floor only: the measured way through the cloud sets the real lead.
    fn latency(&self) -> Duration {
        self.lan.as_ref().map_or(Duration::from_millis(150), Lamp::latency)
    }
    fn min_gap(&self) -> Duration {
        self.lan.as_ref().map_or(Duration::from_millis(400), Lamp::min_gap)
    }
    fn via_cloud(&self) -> bool {
        self.lan.is_none()
    }
    fn probe(&mut self) -> Option<std::io::Result<()>> {
        self.try_lan();
        if let Some(y) = &mut self.lan {
            return y.probe();
        }
        Some(self.session.get_properties(&serde_json::json!([{"did": self.did.to_string(), "siid": 2, "piid": 1}])))
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        self.try_lan();
        if let Some(y) = &mut self.lan {
            match y.send(looks) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    log::info!("mi bulb {}: lost on the LAN ({e}), back through the cloud", self.ip);
                    self.lan = None;
                    self.shown = Shown::default();
                }
            }
        }
        let look = looks.first().copied().unwrap_or(Look::OFF);
        match command(Speech::Spec, self.did, &mut self.shown, look) {
            Some((_, props)) => self.session.set_properties(&props).inspect_err(|_| self.shown = Shown::default()),
            None => Ok(()),
        }
    }
}

/// Which speech an answer to a spec property read shows: a property read with code 0, or else named methods.
pub(crate) fn spoken(v: &serde_json::Value) -> Speech {
    if v["result"][0]["code"] == 0 { Speech::Spec } else { Speech::Methods }
}

/// What a lamp is showing as far as we last told it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shown {
    on: Option<bool>,
    rgb: Option<u32>,
    ct: Option<u32>,
    bright: Option<u32>,
}

/// Colours this close to grey are sent as white temperature, which the bulb shows far brighter.
fn white_of(c: super::Rgb) -> Option<u32> {
    let (lo, hi) = (c.r.min(c.g).min(c.b), c.r.max(c.g).max(c.b));
    (hi > 0 && u32::from(hi - lo) * 100 / u32::from(hi) < 12)
        .then(|| 2700 + 3800 * u32::from(c.b) / (u32::from(c.r) + u32::from(c.b)).max(1))
}

/// One thing to change on the bulb.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Power(bool),
    Rgb(u32),
    Ct(u32),
    Bright(u32),
}

/// What differs between what the bulb shows and `look`, most needed first: power, colour, brightness.
pub(crate) fn changes(was: &Shown, look: Look) -> Vec<Change> {
    let on = !look.is_off();
    let mut out = Vec::new();
    if was.on != Some(on) {
        out.push(Change::Power(on));
    }
    if !on {
        return out;
    }
    let c = look.color;
    match white_of(c) {
        Some(k) if was.ct != Some(k) => out.push(Change::Ct(k)),
        Some(_) => {}
        None => {
            let rgb = ((u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b)).max(1);
            if was.rgb != Some(rgb) {
                out.push(Change::Rgb(rgb));
            }
        }
    }
    let b = scaled(look.level, 1, 100);
    if was.bright != Some(b) {
        out.push(Change::Bright(b));
    }
    out
}

impl Shown {
    fn take(&mut self, c: Change) {
        match c {
            Change::Power(on) => self.on = Some(on),
            Change::Rgb(v) => (self.rgb, self.ct) = (Some(v), None),
            Change::Ct(k) => (self.ct, self.rgb) = (Some(k), None),
            Change::Bright(b) => self.bright = Some(b),
        }
    }
}

/// The call that makes the changes. Spec bulbs take them all in one; method bulbs one a send, as they take
/// about one command a second, so a look is reached over a few sends with the most needed first.
pub(crate) fn command(
    speech: Speech,
    did: u32,
    was: &mut Shown,
    look: Look,
) -> Option<(&'static str, serde_json::Value)> {
    let all = changes(was, look);
    let first = *all.first()?;
    if speech == Speech::Methods {
        was.take(first);
        let (m, v) = match first {
            Change::Power(on) => ("set_power", serde_json::json!(if on { "on" } else { "off" })),
            Change::Rgb(v) => ("set_rgb", v.into()),
            Change::Ct(k) => ("set_ct_abx", k.into()),
            Change::Bright(b) => ("set_bright", b.into()),
        };
        return Some((m, serde_json::json!([v, "sudden", 0])));
    }
    let props = all
        .into_iter()
        .map(|c| {
            was.take(c);
            let (piid, value) = match c {
                Change::Power(on) => (1, serde_json::json!(on)),
                Change::Bright(b) => (2, b.into()),
                Change::Ct(k) => (3, k.into()),
                Change::Rgb(v) => (4, v.into()),
            };
            serde_json::json!({"did": did.to_string(), "siid": 2, "piid": piid, "value": value})
        })
        .collect();
    Some(("set_properties", serde_json::Value::Array(props)))
}

impl Lamp for Miio {
    fn name(&self) -> &str {
        &self.name
    }
    fn latency(&self) -> Duration {
        Brand::Miio.latency()
    }
    fn min_gap(&self) -> Duration {
        Brand::Miio.min_gap()
    }
    fn probe(&mut self) -> Option<std::io::Result<()>> {
        let power = serde_json::json!([{"did": self.id.to_string(), "siid": 2, "piid": 1}]);
        let mut b = [0u8; 512];
        while self.s.recv(&mut b).is_ok() {}
        let asked = self.s.set_nonblocking(false).and_then(|()| self.ask("get_properties", power).map(drop));
        Some(self.s.set_nonblocking(true).and(asked))
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        let look = looks.first().copied().unwrap_or(Look::OFF);
        match command(self.speech, self.id, &mut self.shown, look) {
            Some((m, p)) => self.call(m, p),
            None => Ok(()),
        }
    }
}

/// How a bulb was reached: over the home network, or through the account's cloud.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Local,
    Cloud,
}

/// A Mi or Yeelight bulb by the fastest way it answers. Signed in, the cloud first gives the bulb's current
/// token and address and asks it to take the LAN protocol; then the LAN protocol in music mode, then miIO
/// with the token, then the account's cloud, which reaches the bulb wherever it is.
pub fn mi_bulb(
    ip: IpAddr,
    name: &str,
    token: &str,
    cloud: Option<(Session, &str)>,
) -> std::io::Result<(Box<dyn Lamp>, Route)> {
    let (mut ip, mut token) = (ip, token.to_string());
    let did = cloud.as_ref().and_then(|(_, d)| d.parse::<u32>().ok());
    let mut asked = false;
    if let Some((session, did)) = &cloud {
        match session.devices().map(|all| all.into_iter().find(|d| d.did == *did)) {
            Ok(Some(d)) => {
                log::info!("mi bulb {ip}: the account says it is {}", if d.online { "online" } else { "offline" });
                if d.token.len() == 32 {
                    token = d.token;
                }
                if let Ok(at) = d.ip.parse() {
                    ip = at;
                }
                if d.online {
                    let said = session.rpc(did, "set_ps", serde_json::json!(["cfg_lan_ctrl", "1"]));
                    asked = matches!(&said, Ok(v) if v["result"][0] == "ok" || v[0] == "ok");
                    log::info!(
                        "mi bulb {ip}: LAN control asked through the cloud: {}",
                        said.map_or_else(|e| e.to_string(), |v| v.to_string())
                    );
                }
            }
            Ok(None) => log::info!("mi bulb {ip}: not in the account's device list"),
            Err(e) => log::info!("mi bulb {ip}: device list not read again ({e})"),
        }
    }
    let music = |ip| super::yeelight::Yeelight::new(ip, super::yeelight::PORT, name, true);
    // A bulb told to take the LAN protocol opens its port a few seconds later: asked again then.
    let waits: &[u64] = if asked { &[0, 2, 3, 4] } else { &[0] };
    for (i, &wait) in waits.iter().enumerate() {
        std::thread::sleep(Duration::from_secs(wait));
        match music(ip) {
            Ok(y) => {
                log::info!("mi bulb {ip}: LAN control in music mode");
                return Ok((Box::new(y), Route::Local));
            }
            Err(e) => log::info!("mi bulb {ip}: no LAN control on TCP {} ({e}), try {}", super::yeelight::PORT, i + 1),
        }
    }
    let mut m = match Miio::new(ip, name, &token, did) {
        Ok(m) => m,
        Err(e) => {
            let (Some((session, _)), Some(did)) = (cloud, did) else { return Err(e) };
            log::info!("mi bulb {ip}: not reached on this network ({e}), through the account's cloud");
            let mut c = Cloud {
                name: name.into(),
                session,
                did,
                shown: Shown::default(),
                ip,
                lan: None,
                dialling: None,
                tried: Some(std::time::Instant::now()),
            };
            c.send(&[Look::new(super::Rgb::WHITE, 1.0)])?;
            return Ok((Box::new(c), Route::Cloud));
        }
    };
    if m.allow_lan() {
        match music(m.at) {
            Ok(y) => {
                log::info!("mi bulb {ip}: LAN control turned on, music mode");
                return Ok((Box::new(y), Route::Local));
            }
            Err(e) => log::info!("mi bulb {ip}: LAN control said yes but music mode failed: {e}"),
        }
    }
    log::info!("mi bulb {ip}: over miIO, {:?}", m.speech);
    Ok((Box::new(m), Route::Local))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hello_dropped_once_is_asked_again() {
        let bulb = UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = bulb.local_addr().unwrap();
        let answer = std::thread::spawn(move || {
            let mut b = [0u8; 64];
            bulb.recv_from(&mut b).unwrap();
            let (_, from) = bulb.recv_from(&mut b).unwrap();
            bulb.send_to(&[0x21, 0x31, 0, 0x20, 0, 0, 0, 0, 0, 0, 0, 7].repeat(3)[..32], from).unwrap();
        });
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        s.connect(at).unwrap();
        let (from, got) = greeted(&s, at.ip(), None).unwrap();
        assert_eq!(from, at.ip());
        answer.join().unwrap();
        assert_eq!(u32::from_be_bytes([got[8], got[9], got[10], got[11]]), 7);
    }

    #[test]
    fn a_sealed_packet_opens_with_the_same_token() {
        let token = [3u8; 16];
        let p = sealed(&token, 0x0102_0304, 99, br#"{"id":1}"#);
        assert_eq!(u16::from_be_bytes([p[2], p[3]]) as usize, p.len());
        assert_eq!(&p[8..12], &[1, 2, 3, 4]);
        let mut check = p.clone();
        check[16..32].copy_from_slice(&token);
        assert_eq!(wire::md5(&[&check]), p[16..32]);
        assert_eq!(opened(&token, &p).unwrap(), br#"{"id":1}"#);
    }

    #[test]
    fn a_saved_packet_is_sealed_byte_for_byte() {
        // Sealed apart from this code with a reference AES-CBC and MD5.
        let token = wire::unhex("00112233445566778899aabbccddeeff").unwrap().try_into().unwrap();
        let body = br#"{"id":1,"method":"set_rgb","params":[16711680,"sudden",0]}"#;
        let want = "21310060000000000a1b2c3d5f0000012818a2e3cb3b65e542b60212b1c8c05ca5516ec6151955dc2bb2d43e7c84c1\
                    83828e517a1a204fc1ba398a982dff24651552ba6ed19ec33652501defcfa4f5c4c31c39c53a4a95be5ffbcd833439f5bd";
        assert_eq!(wire::hex(&sealed(&token, 0x0a1b_2c3d, 0x5f00_0001, body)), want);
    }

    #[test]
    fn a_method_bulb_gets_one_command_a_send_most_needed_first() {
        let mut was = Shown::default();
        let red = Look::new(super::super::Rgb::new(255, 0, 0), 1.0);
        let names: Vec<_> = std::iter::from_fn(|| command(Speech::Methods, 7, &mut was, red)).collect();
        assert_eq!(names.iter().map(|c| c.0).collect::<Vec<_>>(), ["set_power", "set_rgb", "set_bright"]);
        assert_eq!(names[1].1[0], 0xFF0000);
        assert_eq!(names[2].1[0], 100);
        let white = Look::new(super::super::Rgb::new(255, 250, 240), 1.0);
        let (m, p) = command(Speech::Methods, 7, &mut was, white).unwrap();
        assert_eq!((m, p[0].as_u64().unwrap() > 2700), ("set_ct_abx", true));
        assert!(command(Speech::Methods, 7, &mut was, white).is_none());
        assert_eq!(command(Speech::Methods, 7, &mut was, Look::OFF).unwrap().1[0], "off");
        assert_eq!(Brand::Miio.min_gap(), Duration::from_secs(1));
    }

    #[test]
    fn a_spec_bulb_gets_the_whole_look_in_one_call_by_its_properties() {
        let mut was = Shown::default();
        let red = Look::new(super::super::Rgb::new(255, 0, 0), 0.5);
        let (m, p) = command(Speech::Spec, 123_456_789, &mut was, red).unwrap();
        assert_eq!(m, "set_properties");
        let piids: Vec<_> = p.as_array().unwrap().iter().map(|x| x["piid"].as_u64().unwrap()).collect();
        assert_eq!(piids, [1, 4, 2]);
        assert_eq!(
            (p[0]["value"].clone(), p[1]["value"].clone(), p[2]["value"].clone()),
            (true.into(), 0xFF0000.into(), 51.into())
        );
        assert!(p.as_array().unwrap().iter().all(|x| x["siid"] == 2 && x["did"] == "123456789"));
        assert!(command(Speech::Spec, 123_456_789, &mut was, red).is_none());
        let (_, off) = command(Speech::Spec, 123_456_789, &mut was, Look::OFF).unwrap();
        assert_eq!(off, serde_json::json!([{"did": "123456789", "siid": 2, "piid": 1, "value": false}]));
    }

    #[test]
    fn recorded_answers_tell_a_spec_bulb_from_a_method_bulb() {
        // Sealed apart from this code with a reference AES-CBC and MD5, as the bulb answers.
        let token = wire::unhex("00112233445566778899aabbccddeeff").unwrap().try_into().unwrap();
        let spec = "2131008000000000075bcd155f0000108743e568915a57def492a949255753f295d444d970e45e453f755f0301fb09fd3e\
                    256b96dcd3c67443340bc16878fdbb030088d1193dd8eb9295fca5cab1735c55d630977b6b8f51afd000171c5912ec9cb2\
                    cd4fccc64f9074f8db79834116d02157cd70682e2bcd69ef7a3d0c151e8b";
        let methods = "2131006000000000075bcd155f000010576fafb7209adda06f85c34941f06ffb43b0e742c5568ddce215d727d285dce0\
                       bb12fc1c1db6f6f1ed5b25b75d572f4d2ace2a3e7f4bb21eb2c5fa7ead71cb66cd658175bf3a2cf69030f4f0d1fa742d";
        let read = |hex: &str| -> serde_json::Value {
            serde_json::from_slice(&opened(&token, &wire::unhex(hex).unwrap()).unwrap()).unwrap()
        };
        assert_eq!(spoken(&read(spec)), Speech::Spec);
        assert_eq!(read(spec)["result"][0]["value"], true);
        assert_eq!(spoken(&read(methods)), Speech::Methods);
    }

    #[test]
    fn a_saved_spec_call_is_sealed_byte_for_byte() {
        let token = wire::unhex("00112233445566778899aabbccddeeff").unwrap().try_into().unwrap();
        let body =
            br#"{"id":1,"method":"set_properties","params":[{"did":"123456789","siid":2,"piid":1,"value":true}]}"#;
        let want = "2131009000000000075bcd155f00000106d446b1279324230fee31d3e7fae450a5516ec6151955dc2bb2d43e7c84c1\
                    8309b14dd441464c308862d0fc4ac85e4736433b2f5d69e5bc127d5add36d9ba44fb9be51168059a4097b2f22309d0ba\
                    a8a58909da0ba77bc21b6defba20247d23284bd36af797b3086a7e12613cfc5336c8f2b61e64680bb3efcc3bb88afa379e";
        assert_eq!(wire::hex(&sealed(&token, 123_456_789, 0x5f00_0001, body)), want);
    }
}
