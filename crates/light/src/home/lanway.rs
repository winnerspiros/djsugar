//! Moves a Mi bulb run through the cloud onto the home network by itself: whenever the phone is on Wi-Fi next
//! to the bulb, the bulb is found, asked once to take LAN control and dialled in music mode, else over miIO.

use std::net::IpAddr;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::Lamp;
use super::micloud::Session;

/// The first wait after a miss and the longest one.
pub(crate) const FIRST: Duration = Duration::from_secs(10);
pub(crate) const MOST: Duration = Duration::from_secs(300);

/// When to look again: soon after a change, then ever further apart, so a far bulb costs few tries.
#[derive(Debug)]
pub(crate) struct Backoff {
    wait: Duration,
    due: Option<Instant>,
}

impl Backoff {
    pub(crate) fn new() -> Self {
        Backoff { wait: FIRST, due: None }
    }

    pub(crate) fn due(&self, now: Instant) -> bool {
        self.due.is_none_or(|d| now >= d)
    }

    /// A try missed: the next waits the current wait, the one after twice that, up to [`MOST`].
    pub(crate) fn missed(&mut self, now: Instant) -> Duration {
        let w = self.wait;
        self.due = Some(now + w);
        self.wait = (w * 2).min(MOST);
        w
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::new();
    }
}

/// Whether `bulb` sits in the phone's subnet `me/prefix`.
pub(crate) fn same_net(me: IpAddr, prefix: u8, bulb: IpAddr) -> bool {
    match (me, bulb) {
        (IpAddr::V4(a), IpAddr::V4(b)) => {
            let p = u32::from(prefix.min(32));
            let mask = if p == 0 { 0 } else { u32::MAX << (32 - p) };
            a.to_bits() & mask == b.to_bits() & mask
        }
        _ => false,
    }
}

/// The device id a Yeelight search answer carries (`id: 0x000000001234abcd`), as a number.
pub(crate) fn ssdp_id(headers: &str) -> Option<u64> {
    let id = super::wire::header(headers, "id")?;
    u64::from_str_radix(id.trim_start_matches("0x").trim_start_matches("0X"), 16).ok()
}

/// Whether the bulb's answer to `set_ps` through the cloud is a yes.
pub(crate) fn said_ok(v: &serde_json::Value) -> bool {
    v[0] == "ok" || v["result"][0] == "ok" || v == "ok"
}

/// Bulbs that took LAN control this run, so it is asked once only.
static ACCEPTED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

pub(crate) fn accepted(did: u32) -> bool {
    ACCEPTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&did)
}

pub(crate) fn remember(did: u32) {
    let mut all = ACCEPTED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !all.contains(&did) {
        all.push(did);
    }
}

/// Why a bulb is still run through the cloud.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The phone is not on Wi-Fi.
    NoWifi,
    /// The account says the bulb is offline.
    Offline,
    /// The bulb's address is outside the phone's Wi-Fi.
    Apart,
    /// Same network, yet nothing reaches the bulb: the router keeps them apart.
    Isolated,
    /// The bulb answered the search but refused the fast way.
    Refused,
}

impl Why {
    /// The one plain line for the owner when the fast way cannot work; `None` when it will come by itself.
    pub fn words(self) -> Option<&'static str> {
        match self {
            Why::NoWifi => None,
            Why::Offline => Some("the bulb is offline: check it has power"),
            Why::Apart => Some("the bulb is on another network: put the phone on the bulb's Wi-Fi"),
            Why::Isolated => Some(
                "your router keeps the bulb apart from the phone: turn off Device Isolation for it in the Deco app",
            ),
            Why::Refused => Some("the bulb refuses Wi-Fi control, so it runs through the cloud"),
        }
    }
}

/// The world a search reaches through; tests hand in fakes.
pub(crate) trait Ways: Send + Sync {
    /// The phone's Wi-Fi address and prefix length; `None` off Wi-Fi.
    fn phone(&self, bulb: IpAddr) -> Option<(IpAddr, u8)>;
    /// The bulb as the account lists it now: address, token, online.
    fn listed(&self) -> Option<(IpAddr, String, bool)>;
    /// The bulb's address as a Yeelight search heard it on this network.
    fn heard(&self) -> Option<IpAddr>;
    /// Asks the bulb through the cloud to take LAN control; true when it says yes.
    fn allow_lan(&self) -> bool;
    /// Opens the bulb at `ip` the fast way.
    fn dial(&self, ip: IpAddr, token: &str) -> Result<Box<dyn Lamp>, String>;
}

pub(crate) enum Outcome {
    Fast(Box<dyn Lamp>, IpAddr),
    Slow(Why, IpAddr, String),
}

/// One search: the account's address and token, the phone's Wi-Fi, the search on it, LAN control, the dial.
pub(crate) fn find(w: &dyn Ways, did: u32, ip: IpAddr, token: &str, asked: &mut bool) -> Outcome {
    let (mut ip, mut token) = (ip, token.to_string());
    if let Some((at, t, online)) = w.listed() {
        if at != ip {
            log::info!("mi bulb {did}: the account now gives {at} (was {ip})");
            ip = at;
        }
        if t.len() == 32 {
            token = t;
        }
        if !online {
            log::info!("mi bulb {did}: offline in the account, stays on the cloud");
            return Outcome::Slow(Why::Offline, ip, token);
        }
    }
    let Some((me, prefix)) = w.phone(ip) else {
        log::info!("mi bulb {did}: the phone is not on Wi-Fi, stays on the cloud");
        return Outcome::Slow(Why::NoWifi, ip, token);
    };
    let heard = w.heard();
    if let Some(at) = heard {
        ip = at;
    }
    let near = heard.is_some() || same_net(me, prefix, ip);
    let by = if heard.is_some() { "heard on Wi-Fi" } else { "from the account" };
    log::info!("mi bulb {did}: phone {me}/{prefix}, bulb {ip} ({by}), same network: {near}");
    if !near {
        return Outcome::Slow(Why::Apart, ip, token);
    }
    if !*asked {
        *asked = true;
        let ok = w.allow_lan();
        log::info!("mi bulb {did}: LAN control asked through the cloud: {}", if ok { "yes" } else { "no answer" });
    }
    match w.dial(ip, &token) {
        Ok(lamp) => Outcome::Fast(lamp, ip),
        Err(e) => {
            log::info!("mi bulb {did}: not reached at {ip} ({e})");
            Outcome::Slow(if heard.is_some() { Why::Refused } else { Why::Isolated }, ip, token)
        }
    }
}

/// A cloud bulb's climb to the LAN: searches off the lamp's thread, keeps the LAN lamp once found, drops it
/// when Wi-Fi leaves.
pub(crate) struct Climb {
    did: u32,
    ways: Arc<dyn Ways>,
    ip: IpAddr,
    token: String,
    asked: bool,
    backoff: Backoff,
    finding: Option<Receiver<(Outcome, bool)>>,
    pub(crate) lan: Option<Box<dyn Lamp>>,
    why: Option<Why>,
    misses: u32,
    seen: u32,
}

impl std::fmt::Debug for Climb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Climb({}, lan: {}, {:?})", self.did, self.lan.is_some(), self.why)
    }
}

/// Searches a reason is shown after: the first misses are often the bulb still opening its port.
const SURE_AFTER: u32 = 3;

impl Climb {
    /// The first search runs after [`FIRST`]: the open just tried every way.
    pub(crate) fn new(did: u32, ways: Arc<dyn Ways>, ip: IpAddr, token: String, asked: bool, now: Instant) -> Self {
        let mut backoff = Backoff::new();
        backoff.missed(now);
        let seen = changes();
        Climb { did, ways, ip, token, asked, backoff, finding: None, lan: None, why: None, misses: 0, seen }
    }

    /// Takes a finished search, drops the LAN when Wi-Fi left, and starts a search when one is due. `changes`
    /// counts network changes and returns to the app.
    pub(crate) fn step(&mut self, now: Instant, changes: u32) {
        let moved = changes != std::mem::replace(&mut self.seen, changes);
        if let Some(rx) = &self.finding {
            match rx.try_recv() {
                Ok((o, asked)) => {
                    self.finding = None;
                    self.asked |= asked;
                    self.settle(o, now);
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.finding = None;
                    self.backoff.missed(now);
                }
            }
        }
        if moved {
            if self.lan.is_some() && self.ways.phone(self.ip).is_none() {
                log::info!("mi bulb {}: Wi-Fi left, back through the cloud", self.did);
                self.lan = None;
                self.why = Some(Why::NoWifi);
            }
            if self.lan.is_none() {
                log::info!("mi bulb {}: the network changed, looking for the bulb on Wi-Fi now", self.did);
                self.backoff.reset();
            }
        }
        if self.lan.is_some() || !self.backoff.due(now) {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (ways, did, ip, token, mut asked) = (self.ways.clone(), self.did, self.ip, self.token.clone(), self.asked);
        std::thread::spawn(move || {
            let o = find(ways.as_ref(), did, ip, &token, &mut asked);
            let _ = tx.send((o, asked));
        });
        self.finding = Some(rx);
    }

    fn settle(&mut self, o: Outcome, now: Instant) {
        match o {
            Outcome::Fast(lamp, ip) => {
                log::info!("mi bulb {}: on the fast Wi-Fi way at {ip} now", self.did);
                self.ip = ip;
                self.lan = Some(lamp);
                self.why = None;
                self.misses = 0;
                self.backoff.reset();
            }
            Outcome::Slow(why, ip, token) => {
                (self.ip, self.token) = (ip, token);
                self.misses += 1;
                self.why = Some(why);
                let w = self.backoff.missed(now);
                log::info!("mi bulb {}: stays on the cloud ({why:?}), next look in {} s", self.did, w.as_secs());
            }
        }
    }

    /// The LAN way failed a send: back to the cloud, looked for again soon.
    pub(crate) fn lost(&mut self, now: Instant) {
        self.lan = None;
        self.backoff.reset();
        self.backoff.missed(now);
    }

    /// The plain line for the owner, once the misses make it sure.
    pub(crate) fn reason(&self) -> Option<&'static str> {
        match self.why? {
            Why::Isolated | Why::Refused if self.misses < SURE_AFTER => None,
            w => w.words(),
        }
    }
}

/// Network changes and returns to the app, which each call for a fresh search.
pub(crate) fn changes() -> u32 {
    super::torch::network_changes().wrapping_add(super::woken())
}

/// The real ways: the account, the phone's Wi-Fi and the bulb itself.
pub(crate) struct Real {
    pub(crate) session: Session,
    pub(crate) did: u32,
    pub(crate) name: String,
}

impl Ways for Real {
    fn phone(&self, bulb: IpAddr) -> Option<(IpAddr, u8)> {
        super::torch::wifi_address(bulb)
    }
    fn listed(&self) -> Option<(IpAddr, String, bool)> {
        let did = self.did.to_string();
        let d = self.session.devices().ok()?.into_iter().find(|d| d.did == did)?;
        Some((d.ip.parse().ok()?, d.token, d.online))
    }
    fn heard(&self) -> Option<IpAddr> {
        heard(self.did)
    }
    fn allow_lan(&self) -> bool {
        let said = self.session.rpc(&self.did.to_string(), "set_ps", serde_json::json!(["cfg_lan_ctrl", "1"]));
        let ok = matches!(&said, Ok(v) if said_ok(v));
        if ok {
            remember(self.did);
        }
        ok
    }
    fn dial(&self, ip: IpAddr, token: &str) -> Result<Box<dyn Lamp>, String> {
        match super::yeelight::Yeelight::new(ip, super::yeelight::PORT, &self.name, true) {
            Ok(y) => Ok(Box::new(y)),
            Err(e) => {
                log::info!("mi bulb {}: no LAN control at {ip} ({e}), miIO next", self.did);
                super::miio::Miio::new(ip, &self.name, token, Some(self.did))
                    .map(|m| Box::new(m) as Box<dyn Lamp>)
                    .map_err(|m| format!("LAN control: {e}; miIO: {m}"))
            }
        }
    }
}

/// The bulb `did` found by a Yeelight search on the phone's Wi-Fi.
pub(crate) fn heard(did: u32) -> Option<IpAddr> {
    let all = super::torch::with_multicast(|| super::wire::ssdp("wifi_bulb", 1982, Duration::from_millis(1500)));
    all.into_iter().find(|(_, h)| ssdp_id(h) == Some(u64::from(did))).map(|(ip, _)| ip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    struct Fast;
    impl Lamp for Fast {
        fn name(&self) -> &str {
            "fast"
        }
        fn latency(&self) -> Duration {
            Duration::from_millis(5)
        }
        fn min_gap(&self) -> Duration {
            Duration::ZERO
        }
        fn send(&mut self, _: &[super::super::Look]) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct Fake {
        wifi: AtomicBool,
        isolated: AtomicBool,
        searched: AtomicU32,
        asked: AtomicU32,
    }

    impl Ways for Fake {
        fn phone(&self, _: IpAddr) -> Option<(IpAddr, u8)> {
            self.wifi.load(Ordering::SeqCst).then(|| ("10.1.68.20".parse().unwrap(), 22))
        }
        fn listed(&self) -> Option<(IpAddr, String, bool)> {
            self.searched.fetch_add(1, Ordering::SeqCst);
            Some(("10.1.70.9".parse().unwrap(), "00112233445566778899aabbccddeeff".into(), true))
        }
        fn heard(&self) -> Option<IpAddr> {
            None
        }
        fn allow_lan(&self) -> bool {
            self.asked.fetch_add(1, Ordering::SeqCst);
            true
        }
        fn dial(&self, _: IpAddr, _: &str) -> Result<Box<dyn Lamp>, String> {
            if self.isolated.load(Ordering::SeqCst) { Err("no route".into()) } else { Ok(Box::new(Fast)) }
        }
    }

    fn settled(c: &mut Climb, now: Instant, changes: u32) {
        c.step(now, changes);
        let end = Instant::now() + Duration::from_secs(5);
        while c.finding.is_some() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
            c.step(now, changes);
        }
    }

    fn climb(fake: &Arc<Fake>, now: Instant) -> Climb {
        let ip = "10.1.68.50".parse().unwrap();
        let mut c = Climb::new(7, fake.clone(), ip, String::new(), false, now);
        c.seen = 0;
        c
    }

    #[test]
    fn joining_wifi_moves_the_bulb_onto_the_lan_and_leaving_drops_it() {
        let fake = Arc::new(Fake::default());
        let t0 = Instant::now();
        let mut c = climb(&fake, t0);
        settled(&mut c, t0, 0);
        assert_eq!(fake.searched.load(Ordering::SeqCst), 0, "no search before the first wait");
        settled(&mut c, t0 + FIRST, 0);
        assert!(c.lan.is_none() && c.why == Some(Why::NoWifi) && c.reason().is_none(), "off Wi-Fi it waits quietly");
        fake.wifi.store(true, Ordering::SeqCst);
        settled(&mut c, t0 + FIRST, 1);
        assert!(c.lan.is_some(), "joining Wi-Fi searches at once and takes the LAN");
        assert_eq!(fake.asked.load(Ordering::SeqCst), 1);
        fake.wifi.store(false, Ordering::SeqCst);
        settled(&mut c, t0 + FIRST, 2);
        assert!(c.lan.is_none() && c.why == Some(Why::NoWifi), "Wi-Fi gone: back on the cloud");
        fake.wifi.store(true, Ordering::SeqCst);
        settled(&mut c, t0 + FIRST, 3);
        assert!(c.lan.is_some(), "back on Wi-Fi: fast again");
        assert_eq!(fake.asked.load(Ordering::SeqCst), 1, "LAN control is asked once a run");
    }

    #[test]
    fn misses_back_off_to_five_minutes_and_name_the_router() {
        let fake = Arc::new(Fake::default());
        fake.wifi.store(true, Ordering::SeqCst);
        fake.isolated.store(true, Ordering::SeqCst);
        let t0 = Instant::now();
        let mut c = climb(&fake, t0);
        let mut at = t0 + FIRST;
        let mut waits = Vec::new();
        for _ in 0..7 {
            settled(&mut c, at, 0);
            let before = fake.searched.load(Ordering::SeqCst);
            settled(&mut c, at + Duration::from_secs(1), 0);
            assert_eq!(fake.searched.load(Ordering::SeqCst), before, "no search before the wait is out");
            let due = c.backoff.due.unwrap();
            waits.push((due - at).as_secs());
            at = due;
        }
        assert_eq!(waits, [20, 40, 80, 160, 300, 300, 300], "the open's own miss took the first 10 s");
        assert_eq!(c.why, Some(Why::Isolated));
        assert!(c.reason().unwrap().contains("Device Isolation"));
    }

    #[test]
    fn the_subnet_check_reads_the_prefix() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert!(same_net(ip("192.168.68.20"), 22, ip("192.168.70.9")), "a /22 mesh spans four /24s");
        assert!(!same_net(ip("192.168.68.20"), 24, ip("192.168.70.9")));
        assert!(!same_net(ip("10.0.0.2"), 8, ip("192.168.1.2")));
        assert!(same_net(ip("10.0.0.2"), 0, ip("192.168.1.2")));
    }

    #[test]
    fn a_search_answer_gives_the_bulb_id() {
        let answer = "HTTP/1.1 200 OK\r\nCache-Control: max-age=3600\r\nLocation: yeelight://10.1.68.50:55443\r\n\
                      id: 0x0000000012d687b3\r\nmodel: color\r\nsupport: get_prop set_music\r\n";
        assert_eq!(ssdp_id(answer), Some(316_049_331));
        assert_eq!(ssdp_id("Location: x\r\n"), None);
        assert!(said_ok(&serde_json::json!(["ok"])) && !said_ok(&serde_json::json!({"code": -1})));
    }
}
