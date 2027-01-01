//! Everyday lights: the phone's torch and home lamps of many makes reached over the local network
//! (or a maker's cloud where nothing local exists). Each is a [`Lamp`] fed one [`Look`] per zone.

pub mod dtls;
pub mod elgato;
pub mod govee;
pub mod hub;
pub mod hue;
pub mod kasa;
pub mod lanway;
pub mod lifx;
pub mod micloud;
pub mod miio;
pub mod nanoleaf;
pub mod smartthings;
pub mod tapo;
pub mod torch;
pub mod tuya;
pub mod twinkly;
pub mod wire;
pub mod wiz;
pub mod wled;
pub mod yeelight;

use std::net::IpAddr;
use std::time::{Duration, Instant};

use crate::fx::{Music, Show};

/// A colour, 8 bits a channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const BLACK: Rgb = Rgb { r: 0, g: 0, b: 0 };
    pub const WHITE: Rgb = Rgb { r: 255, g: 255, b: 255 };

    pub const fn new(r: u8, g: u8, b: u8) -> Rgb {
        Rgb { r, g, b }
    }

    /// Hue in degrees 0..360, saturation and value 0..=1.
    pub fn hsv(self) -> (f32, f32, f32) {
        let (r, g, b) = (f32::from(self.r) / 255.0, f32::from(self.g) / 255.0, f32::from(self.b) / 255.0);
        let max = r.max(g).max(b);
        let span = max - r.min(g).min(b);
        let hue = if span <= 0.0 {
            0.0
        } else if max == r {
            60.0 * ((g - b) / span).rem_euclid(6.0)
        } else if max == g {
            60.0 * ((b - r) / span + 2.0)
        } else {
            60.0 * ((r - g) / span + 4.0)
        };
        (hue, if max <= 0.0 { 0.0 } else { span / max }, max)
    }

    /// CIE 1931 xy of the colour on sRGB primaries, the white point for black.
    pub fn xy(self) -> (f32, f32) {
        let lin = |c: u8| {
            let c = f32::from(c) / 255.0;
            if c > 0.04045 { ((c + 0.055) / 1.055).powf(2.4) } else { c / 12.92 }
        };
        let (r, g, b) = (lin(self.r), lin(self.g), lin(self.b));
        let x = r * 0.4124 + g * 0.3576 + b * 0.1805;
        let y = r * 0.2126 + g * 0.7152 + b * 0.0722;
        let z = r * 0.0193 + g * 0.1192 + b * 0.9505;
        let sum = x + y + z;
        if sum <= 0.0 { (0.3127, 0.3290) } else { (x / sum, y / sum) }
    }
}

/// What one zone of a light shows at one moment: a colour and a level 0..=1 on top of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub color: Rgb,
    pub level: f32,
}

impl Look {
    pub const OFF: Look = Look { color: Rgb::BLACK, level: 0.0 };

    pub fn new(color: Rgb, level: f32) -> Look {
        Look { color, level: level.clamp(0.0, 1.0) }
    }

    /// The colour scaled by the level, for lights that take one colour and no dimmer.
    pub fn shown(self) -> Rgb {
        let k = self.level.clamp(0.0, 1.0);
        let s = |c: u8| (f32::from(c) * k).round() as u8;
        Rgb::new(s(self.color.r), s(self.color.g), s(self.color.b))
    }

    pub fn is_off(self) -> bool {
        self.level <= 0.0 || self.color == Rgb::BLACK
    }
}

/// Any everyday light. A show asks each output for its zones, its lead and its pace, then sends.
pub trait Lamp: Send {
    /// A name for the light as the user knows it.
    fn name(&self) -> &str;

    /// How many separately coloured zones the light has.
    fn zones(&self) -> usize {
        1
    }

    /// How long a sent look takes to show: the show samples that far ahead.
    fn latency(&self) -> Duration;

    /// The shortest gap between two sends the light keeps up with.
    fn min_gap(&self) -> Duration;

    /// Shows one look per zone; fewer looks than zones repeat the last.
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()>;

    /// A cheap read that waits for the lamp's answer, to time the way there; `None` where there is none.
    fn probe(&mut self) -> Option<std::io::Result<()>> {
        None
    }

    /// Whether a send can wait on the lamp; one that never does is sent to in the same frame.
    fn waits(&self) -> bool {
        true
    }

    /// Whether the looks go through the maker's cloud rather than the home network.
    fn via_cloud(&self) -> bool {
        false
    }

    /// Why the looks still go through the cloud, in one plain line, when the fast way cannot work.
    fn slow_reason(&self) -> Option<&'static str> {
        None
    }
}

impl<O: Lamp + ?Sized> Lamp for Box<O> {
    fn name(&self) -> &str {
        (**self).name()
    }
    fn zones(&self) -> usize {
        (**self).zones()
    }
    fn latency(&self) -> Duration {
        (**self).latency()
    }
    fn min_gap(&self) -> Duration {
        (**self).min_gap()
    }
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        (**self).send(looks)
    }
    fn probe(&mut self) -> Option<std::io::Result<()>> {
        (**self).probe()
    }
    fn waits(&self) -> bool {
        (**self).waits()
    }
    fn via_cloud(&self) -> bool {
        (**self).via_cloud()
    }
    fn slow_reason(&self) -> Option<&'static str> {
        (**self).slow_reason()
    }
}

/// The makes and ways in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Brand {
    Torch,
    Hue,
    HueStream,
    Yeelight,
    YeelightMusic,
    Miio,
    SmartThings,
    Lifx,
    Wiz,
    Govee,
    Tuya,
    Nanoleaf,
    Kasa,
    Tapo,
    Elgato,
    Wled,
    Twinkly,
    HomeAssistant,
}

/// What the user must do or give before a found light obeys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pairing {
    /// Works as found.
    None,
    /// Press the button on the bridge, then pair within 30 s.
    PressLink,
    /// Hold the power button 5-7 s until the lights flash, then pair.
    HoldPower,
    /// Turn on local network control in the maker's phone app once.
    AllowLan,
    /// A device key or token, read from the maker's cloud account.
    DeviceKey,
    /// The maker's account e-mail and password, used only on the local network.
    Account,
    /// A personal access token made on the service's site.
    Token,
}

impl Brand {
    /// The gap between sends the make keeps up with without dropping or refusing.
    pub fn min_gap(self) -> Duration {
        let ms = match self {
            Brand::Wled | Brand::Twinkly | Brand::HueStream | Brand::Nanoleaf => 20,
            Brand::Torch | Brand::Lifx | Brand::YeelightMusic => 50,
            Brand::Wiz | Brand::Govee | Brand::Kasa | Brand::Elgato => 100,
            Brand::Hue | Brand::Tuya | Brand::HomeAssistant | Brand::Tapo => 150,
            // 60 commands a minute is what a bulb takes outside music mode, over LAN or miIO alike.
            Brand::Yeelight | Brand::Miio => 1000,
            Brand::SmartThings => 1500,
        };
        Duration::from_millis(ms)
    }

    /// How long a sent look takes to show, network and lamp together.
    pub fn latency(self) -> Duration {
        let ms = match self {
            Brand::Wled => 25,
            Brand::Twinkly => 40,
            Brand::HueStream | Brand::Nanoleaf => 40,
            // The torch's switch is timed on every send; this floor only covers the first.
            Brand::Torch => 20,
            Brand::Lifx | Brand::Wiz | Brand::Govee | Brand::YeelightMusic | Brand::Kasa | Brand::Elgato => 60,
            Brand::Hue | Brand::Yeelight | Brand::Tuya | Brand::Miio | Brand::Tapo => 120,
            Brand::HomeAssistant => 200,
            Brand::SmartThings => 600,
        };
        Duration::from_millis(ms)
    }

    pub fn pairing(self) -> Pairing {
        match self {
            Brand::Hue | Brand::HueStream => Pairing::PressLink,
            Brand::Nanoleaf => Pairing::HoldPower,
            Brand::Yeelight | Brand::YeelightMusic | Brand::Govee => Pairing::AllowLan,
            Brand::Miio | Brand::Tuya => Pairing::DeviceKey,
            Brand::Tapo => Pairing::Account,
            Brand::SmartThings | Brand::HomeAssistant => Pairing::Token,
            _ => Pairing::None,
        }
    }
}

/// A light heard on the network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub brand: Brand,
    pub ip: IpAddr,
    pub port: u16,
    /// The maker's id for it where the answer carried one.
    pub id: String,
    pub name: String,
}

/// Asks the network for every kind of lamp at once and gathers who answers within `wait`.
pub fn discover(wait: Duration) -> Vec<Found> {
    type Scan = fn(Duration) -> Vec<Found>;
    let scans: [(&str, Scan); 10] = [
        ("yeelight", yeelight::discover),
        ("lifx", lifx::discover),
        ("wiz", wiz::discover),
        ("govee", govee::discover),
        ("kasa", kasa::discover),
        ("tuya", tuya::discover),
        ("miio", miio::discover),
        ("twinkly", twinkly::discover),
        ("mdns", mdns_lamps),
        ("hue", hue::discover_ssdp),
    ];
    log::info!("lamps: listening {} ms for every make", wait.as_millis());
    let mut all: Vec<Found> = torch::with_multicast(|| {
        std::thread::scope(|s| {
            let runs: Vec<_> = scans.iter().map(|&(name, scan)| (name, s.spawn(move || scan(wait)))).collect();
            runs.into_iter()
                .flat_map(|(name, r)| {
                    let got = r.join().unwrap_or_default();
                    for f in &got {
                        log::info!("lamps: {name} heard {:?} {} at {}:{}", f.brand, f.name, f.ip, f.port);
                    }
                    if got.is_empty() {
                        log::info!("lamps: {name} heard nothing");
                    }
                    got
                })
                .collect()
        })
    });
    all.sort_by_key(|f| (f.ip, f.port));
    all.dedup_by(|a, b| a.ip == b.ip && a.brand == b.brand);
    log::info!("lamps: {} heard in all", all.len());
    all
}

/// The makes that announce themselves over multicast DNS.
fn mdns_lamps(wait: Duration) -> Vec<Found> {
    const SERVICES: [(&str, Brand); 5] = [
        ("_hue._tcp.local", Brand::Hue),
        ("_nanoleafapi._tcp.local", Brand::Nanoleaf),
        ("_elg._tcp.local", Brand::Elgato),
        ("_wled._tcp.local", Brand::Wled),
        ("_home-assistant._tcp.local", Brand::HomeAssistant),
    ];
    let names: Vec<&str> = SERVICES.iter().map(|s| s.0).collect();
    wire::mdns(&names, wait)
        .into_iter()
        .filter_map(|(service, name, ip, port)| {
            let brand = SERVICES.iter().find(|s| s.0 == service)?.1;
            Some(Found { brand, ip, port, id: name.clone(), name })
        })
        .collect()
}

/// An output kept to its pace: a look sent too soon is held and goes out once the gap has passed, so the latest
/// look always lands and the lamp is never flooded.
#[derive(Debug)]
pub struct Paced<O> {
    pub out: O,
    last: Option<Instant>,
    held: Option<Vec<Look>>,
    shown: Vec<Look>,
}

impl<O: Lamp> Paced<O> {
    pub fn new(out: O) -> Paced<O> {
        Paced { out, last: None, held: None, shown: Vec::new() }
    }

    /// Offers looks at `now`; returns whether they went out. Unchanged looks are not sent again.
    pub fn offer(&mut self, looks: &[Look], now: Instant) -> std::io::Result<bool> {
        if looks == self.shown.as_slice() && self.held.is_none() {
            return Ok(false);
        }
        if self.last.is_some_and(|t| now.saturating_duration_since(t) < self.out.min_gap()) {
            self.held = Some(looks.to_vec());
            return Ok(false);
        }
        self.held = None;
        self.last = Some(now);
        self.shown = looks.to_vec();
        self.out.send(looks).map(|()| true)
    }

    /// Sends a held look once its gap has passed.
    pub fn flush(&mut self, now: Instant) -> std::io::Result<bool> {
        match self.held.take() {
            Some(looks) => self.offer(&looks, now),
            None => Ok(false),
        }
    }
}

/// The newest looks waiting for a lamp's thread and when they came, whether a send failed, whether the owner left,
/// and whether the way to the lamp should be timed again.
#[derive(Default)]
struct Slot {
    looks: Option<(Vec<Look>, Instant)>,
    failed: bool,
    gone: bool,
    recheck: bool,
}

/// Delays the median and the spread are taken over.
const KEPT: usize = 9;
/// Probes timed on connecting and after a recheck.
const PROBES: usize = 5;
/// How often an idle lamp is timed again.
const CHECK_EVERY: Duration = Duration::from_secs(10);

/// Recent send-to-answer delays.
#[derive(Default)]
struct Delays(std::collections::VecDeque<Duration>);

impl Delays {
    fn push(&mut self, d: Duration) {
        if self.0.len() == KEPT {
            self.0.pop_front();
        }
        self.0.push_back(d);
    }

    /// The median and the 90th percentile.
    fn median_p90(&self) -> (Duration, Duration) {
        let mut v: Vec<Duration> = self.0.iter().copied().collect();
        v.sort();
        (v[v.len() / 2], v[(v.len() * 9).div_ceil(10).saturating_sub(1)])
    }
}

/// Times `go`; a success counts toward the delays.
fn timed(delays: &mut Delays, go: impl FnOnce() -> Option<std::io::Result<()>>) -> Option<bool> {
    let began = Instant::now();
    let ok = go()?.is_ok();
    if ok {
        delays.push(began.elapsed());
    }
    Some(ok)
}

/// A lamp driven from its own thread: a send only leaves the newest looks there, older unsent ones are dropped.
/// Cheap reads time the way to the lamp; the show samples that much ahead, so changes land on the beat.
pub struct Worker {
    name: String,
    zones: usize,
    /// The lamp's own lead and gap in microseconds and whether it goes through the cloud, as its thread last saw.
    spec: std::sync::Arc<Spec>,
    slot: std::sync::Arc<(std::sync::Mutex<Slot>, std::sync::Condvar)>,
    /// The median delay and the spread to its 90th percentile in microseconds, 0 until measured.
    lands: std::sync::Arc<[std::sync::atomic::AtomicU64; 2]>,
    told: bool,
    /// A lamp that never waits, sent to here.
    direct: Option<Box<dyn Lamp>>,
}

/// What a lamp says of its way, kept fresh by its thread: a bulb that moves from the cloud to the LAN changes it.
#[derive(Default)]
struct Spec {
    latency: std::sync::atomic::AtomicU64,
    gap: std::sync::atomic::AtomicU64,
    cloud: std::sync::atomic::AtomicBool,
    why: std::sync::Mutex<Option<&'static str>>,
}

impl Spec {
    fn of(out: &dyn Lamp) -> Spec {
        let s = Spec::default();
        s.take(out);
        s
    }

    fn take(&self, out: &dyn Lamp) {
        let us = |d: Duration| u64::try_from(d.as_micros()).unwrap_or(u64::MAX);
        self.latency.store(us(out.latency()), std::sync::atomic::Ordering::Relaxed);
        self.gap.store(us(out.min_gap()), std::sync::atomic::Ordering::Relaxed);
        // Release: a reader that sees the new way also sees its latency and gap above.
        self.cloud.store(out.via_cloud(), std::sync::atomic::Ordering::Release);
    }

    fn read(&self, f: &std::sync::atomic::AtomicU64) -> Duration {
        Duration::from_micros(f.load(std::sync::atomic::Ordering::Relaxed))
    }
}

impl Worker {
    pub fn spawn(mut out: Box<dyn Lamp>) -> Worker {
        let slot = std::sync::Arc::new((std::sync::Mutex::new(Slot::default()), std::sync::Condvar::new()));
        let lands = std::sync::Arc::new([std::sync::atomic::AtomicU64::new(0), std::sync::atomic::AtomicU64::new(0)]);
        let mut w = Worker {
            name: out.name().to_string(),
            zones: out.zones(),
            spec: std::sync::Arc::new(Spec::of(out.as_ref())),
            slot: slot.clone(),
            lands: lands.clone(),
            told: false,
            direct: None,
        };
        if !out.waits() {
            w.direct = Some(out);
            return w;
        }
        let spec = w.spec.clone();
        std::thread::spawn(move || {
            let mut gap = out.min_gap().max(Duration::from_millis(50));
            let mut cloud = out.via_cloud();
            let mut delays = Delays::default();
            let mut probes = PROBES;
            let mut last = Instant::now();
            let mut net = torch::network_changes();
            let mut why = None;
            loop {
                let job = {
                    let mut s = slot.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    loop {
                        if s.gone {
                            return;
                        }
                        if std::mem::take(&mut s.recheck) {
                            probes = PROBES;
                        }
                        if let Some(l) = s.looks.take() {
                            break Some(l);
                        }
                        let idle = last.elapsed();
                        if probes > 0 && idle >= gap || idle >= CHECK_EVERY {
                            break None;
                        }
                        let wait = if probes > 0 { gap - idle } else { CHECK_EVERY - idle };
                        s = slot.1.wait_timeout(s, wait).unwrap_or_else(std::sync::PoisonError::into_inner).0;
                    }
                };
                // Probes only fill time no change wants; a lamp that cannot be read is timed by its sends.
                let probed = job.is_none();
                let ok = match job {
                    None => {
                        probes = probes.saturating_sub(1);
                        timed(&mut delays, || out.probe()).unwrap_or_else(|| {
                            probes = 0;
                            true
                        })
                    }
                    // Looks that waited out a whole gap behind a slow send would land late: skipped.
                    Some((_, came)) if came.elapsed() >= gap => true,
                    Some((looks, _)) => timed(&mut delays, || Some(out.send(&looks))).is_some_and(|ok| ok),
                };
                last = Instant::now();
                let lan = out.via_cloud() != cloud;
                // Another network, or the bulb found on the LAN after the cloud, is another way to it: timed afresh.
                if lan || (probed && net != std::mem::replace(&mut net, torch::network_changes())) {
                    if lan {
                        cloud = !cloud;
                        spec.take(out.as_ref());
                        gap = out.min_gap().max(Duration::from_millis(50));
                    }
                    delays = Delays::default();
                    probes = PROBES;
                    lands.iter().for_each(|l| l.store(0, std::sync::atomic::Ordering::Relaxed));
                }
                if !delays.0.is_empty() {
                    let (median, p90) = delays.median_p90();
                    let us = |d: Duration| u64::try_from(d.as_micros()).unwrap_or(u64::MAX);
                    lands[0].store(us(median).max(1), std::sync::atomic::Ordering::Relaxed);
                    lands[1].store(us(p90 - median), std::sync::atomic::Ordering::Relaxed);
                }
                slot.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).failed |= !ok;
                if out.slow_reason() != why {
                    why = out.slow_reason();
                    *spec.why.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = why;
                }
            }
        });
        w
    }

    fn measured(&self, i: usize) -> Duration {
        Duration::from_micros(self.lands[i].load(std::sync::atomic::Ordering::Relaxed))
    }

    /// The measured send-to-answer delay, once, the first time there is one.
    pub fn newly_measured(&mut self) -> Option<Duration> {
        let d = self.measured(0);
        if self.told || d.is_zero() {
            return None;
        }
        self.told = true;
        Some(d)
    }

    /// Whether the looks go through the maker's cloud now.
    pub fn via_cloud(&self) -> bool {
        match &self.direct {
            Some(out) => out.via_cloud(),
            None => self.spec.cloud.load(std::sync::atomic::Ordering::Acquire),
        }
    }

    /// Times the way to the lamp again, as after a change of network.
    pub fn recheck(&self) {
        self.slot.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).recheck = true;
        self.slot.1.notify_one();
    }
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.slot.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).gone = true;
        self.slot.1.notify_one();
    }
}

impl Lamp for Worker {
    fn name(&self) -> &str {
        &self.name
    }
    fn zones(&self) -> usize {
        self.zones
    }
    /// The lamp's own lead, or the measured median delay when longer.
    fn latency(&self) -> Duration {
        self.spec.read(&self.spec.latency).max(self.measured(0))
    }
    /// A lamp whose delay swings by more than half of it gets fewer, bigger changes.
    fn min_gap(&self) -> Duration {
        let gap = self.spec.read(&self.spec.gap);
        if self.measured(1) > self.measured(0) / 2 { gap * 2 } else { gap }
    }
    fn via_cloud(&self) -> bool {
        Worker::via_cloud(self)
    }
    fn slow_reason(&self) -> Option<&'static str> {
        match &self.direct {
            Some(out) => out.slow_reason(),
            None => *self.spec.why.lock().unwrap_or_else(std::sync::PoisonError::into_inner),
        }
    }
    /// Never waits on the lamp; an error is the failure of an earlier send.
    fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
        if let Some(out) = &mut self.direct {
            return out.send(looks);
        }
        let mut s = self.slot.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        s.looks = Some((looks.to_vec(), Instant::now()));
        self.slot.1.notify_one();
        if std::mem::take(&mut s.failed) { Err(io_err(format!("{} did not answer", self.name))) } else { Ok(()) }
    }
}

/// Returns to the app, counted: a bulb on the cloud looks for the LAN again after each.
static WOKEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub(crate) fn woken() -> u32 {
    WOKEN.load(std::sync::atomic::Ordering::Relaxed)
}

/// Lights of mixed makes run from one show. The show is a function of time ahead and zone; each light is asked
/// for the moment its look will actually be seen, so slow and fast lamps flash on the same beat.
#[derive(Default)]
pub struct Rig {
    pub lights: Vec<Paced<Worker>>,
}

impl std::fmt::Debug for Rig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.lights.iter().map(|l| l.out.name())).finish()
    }
}

impl Rig {
    /// Adds a light; its sends run on a thread of its own, so a slow lamp never holds the caller.
    pub fn add(&mut self, out: Box<dyn Lamp>) {
        self.lights.push(Paced::new(Worker::spawn(out)));
    }

    /// Times every lamp's way again, as after the network changed or the app came back.
    pub fn recheck(&self) {
        WOKEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.lights.iter().for_each(|l| l.out.recheck());
    }

    /// One step: `show(ahead, zone, zones)` gives the look due `ahead` from now. Lights that fail are named back.
    pub fn tick(&mut self, now: Instant, show: &dyn Fn(Duration, usize, usize) -> Look) -> Vec<String> {
        let mut failed = Vec::new();
        for light in &mut self.lights {
            let (ahead, zones) = (light.out.latency(), light.out.zones().max(1));
            let looks: Vec<Look> = (0..zones).map(|z| show(ahead, z, zones)).collect();
            if light.offer(&looks, now).is_err() {
                failed.push(light.out.name().to_string());
            }
        }
        failed
    }
}

impl From<&crate::patch::Look> for Look {
    /// A fixture's look as a lamp shows it: the colour at the dimmer's level; movement has no meaning here.
    fn from(l: &crate::patch::Look) -> Look {
        let [r, g, b] = l.color.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
        Look::new(Rgb::new(r, g, b), l.dimmer)
    }
}

impl Rig {
    /// Every zone of every light, in order: the show sees them as that many fixtures.
    pub fn zones(&self) -> usize {
        self.lights.iter().map(|l| l.out.zones().max(1)).sum()
    }

    /// One step of the shared effect engine's `show`. `music(ahead)` is the music `ahead` from now, so each lamp
    /// shows the beat it will be seen on; `clock` runs strobes on lamps quick enough for them.
    pub fn play(
        &mut self,
        now: Instant,
        clock: Duration,
        show: &Show,
        music: &dyn Fn(Duration) -> Music,
    ) -> Vec<String> {
        let total = self.zones();
        self.play_looks(now, clock, &|ahead| show.looks(total, &music(ahead)))
    }

    /// As [`Rig::play`], with `looks(ahead)` giving every zone's look due `ahead` from now.
    pub fn play_looks(
        &mut self,
        now: Instant,
        clock: Duration,
        looks: &dyn Fn(Duration) -> Vec<crate::patch::Look>,
    ) -> Vec<String> {
        self.play_looks_but(now, clock, looks, &[])
    }

    /// As [`Rig::play_looks`], sending nothing to the lamps marked in `quiet`: they are not touched at all.
    pub fn play_looks_but(
        &mut self,
        now: Instant,
        clock: Duration,
        looks: &dyn Fn(Duration) -> Vec<crate::patch::Look>,
        quiet: &[bool],
    ) -> Vec<String> {
        let mut base = 0;
        let mut failed = Vec::new();
        for (i, light) in self.lights.iter_mut().enumerate() {
            let zones = light.out.zones().max(1);
            if quiet.get(i).copied().unwrap_or(false) {
                base += zones;
                continue;
            }
            let all = looks(light.out.latency());
            let Some(all) = all.get(base..base + zones) else { continue };
            let looks: Vec<Look> = all
                .iter()
                .map(|l| {
                    let mut look = Look::from(l);
                    if l.strobe > 0.0 && light.out.min_gap() <= Duration::from_millis(50) {
                        let hz = 2.0 + 10.0 * l.strobe.clamp(0.0, 1.0);
                        if (clock.as_secs_f32() * hz).fract() >= 0.5 {
                            look.level = 0.0;
                        }
                    }
                    look
                })
                .collect();
            base += zones;
            if light.offer(&looks, now).is_err() {
                failed.push(light.out.name().to_string());
            }
        }
        failed
    }
}

/// Puts a level 0..=1 on a scale of `lo..=hi`.
pub(crate) fn scaled(level: f32, lo: u32, hi: u32) -> u32 {
    lo + ((hi - lo) as f32 * level.clamp(0.0, 1.0)).round() as u32
}

pub(crate) fn io_err(e: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::other(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Counter(usize, Duration);

    impl Lamp for Counter {
        fn name(&self) -> &str {
            "counter"
        }
        fn latency(&self) -> Duration {
            self.1
        }
        fn min_gap(&self) -> Duration {
            Duration::from_millis(100)
        }
        fn send(&mut self, _: &[Look]) -> std::io::Result<()> {
            self.0 += 1;
            Ok(())
        }
    }

    #[test]
    fn a_look_too_soon_is_held_until_its_gap() {
        let t = Instant::now();
        let mut p = Paced::new(Counter(0, Duration::ZERO));
        let red = [Look::new(Rgb::new(255, 0, 0), 1.0)];
        let blue = [Look::new(Rgb::new(0, 0, 255), 1.0)];
        assert!(p.offer(&red, t).unwrap());
        assert!(!p.offer(&red, t + Duration::from_millis(10)).unwrap());
        assert!(!p.offer(&blue, t + Duration::from_millis(20)).unwrap());
        assert!(!p.flush(t + Duration::from_millis(50)).unwrap());
        assert!(p.flush(t + Duration::from_millis(120)).unwrap());
        assert_eq!(p.out.0, 2);
        assert_eq!(p.shown, blue);
    }

    struct Slow(std::sync::Arc<std::sync::atomic::AtomicUsize>);

    impl Lamp for Slow {
        fn name(&self) -> &str {
            "slow"
        }
        fn latency(&self) -> Duration {
            Duration::ZERO
        }
        fn min_gap(&self) -> Duration {
            Duration::ZERO
        }
        fn send(&mut self, _: &[Look]) -> std::io::Result<()> {
            std::thread::sleep(Duration::from_millis(300));
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "times a lamp's real delays, which Miri runs far slower than asked")]
    fn a_slow_lamp_never_holds_the_tick_and_gets_the_newest_look() {
        let sent = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut rig = Rig::default();
        rig.add(Box::new(Slow(sent.clone())));
        let t = Instant::now();
        for i in 0..20u8 {
            let began = Instant::now();
            rig.tick(t + Duration::from_millis(u64::from(i)), &|_, _, _| Look::new(Rgb::new(i, 0, 0), 1.0));
            assert!(began.elapsed() < Duration::from_millis(5), "tick {i} took {:?}", began.elapsed());
        }
        std::thread::sleep(Duration::from_millis(900));
        let n = sent.load(std::sync::atomic::Ordering::Relaxed);
        assert!((1..=3).contains(&n), "the looks in between were dropped, {n} sent");
    }

    struct Late(std::sync::Arc<std::sync::Mutex<Vec<(Instant, u8)>>>);

    impl Lamp for Late {
        fn name(&self) -> &str {
            "late"
        }
        fn latency(&self) -> Duration {
            Duration::ZERO
        }
        fn min_gap(&self) -> Duration {
            Duration::ZERO
        }
        fn send(&mut self, looks: &[Look]) -> std::io::Result<()> {
            self.0.lock().unwrap().push((Instant::now(), looks[0].color.r));
            std::thread::sleep(Duration::from_millis(300));
            Ok(())
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "times a lamp's real delays, which Miri runs far slower than asked")]
    fn a_change_goes_out_early_by_the_measured_delay() {
        let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut rig = Rig::default();
        rig.add(Box::new(Late(sent.clone())));
        let t0 = Instant::now();
        let beat = t0 + Duration::from_millis(2400);
        let tick = Duration::from_millis(10);
        let mut longest = tick;
        let mut last = Instant::now();
        while Instant::now() < beat + Duration::from_millis(100) {
            let now = Instant::now();
            longest = longest.max(now - last);
            last = now;
            rig.tick(now, &|ahead, _, _| {
                let at = now + ahead - t0;
                let r = if now + ahead >= beat { 200 } else { (at.as_millis() / 330).min(3) as u8 };
                Look::new(Rgb::new(r, 0, 0), 1.0)
            });
            std::thread::sleep(tick);
        }
        let measured = rig.lights[0].out.newly_measured().expect("the delay was measured");
        assert!(measured >= Duration::from_millis(300), "measured {measured:?}");
        let went = sent.lock().unwrap().iter().find(|s| s.1 == 200).map(|s| s.0).expect("the change went out");
        let early = beat.duration_since(went);
        assert!(early.abs_diff(measured) <= 2 * longest, "sent {early:?} early for a {measured:?} delay");
    }

    struct Probed(std::sync::Arc<std::sync::atomic::AtomicU64>, std::sync::Arc<std::sync::Mutex<Vec<Duration>>>);

    impl Lamp for Probed {
        fn name(&self) -> &str {
            "probed"
        }
        fn latency(&self) -> Duration {
            Duration::ZERO
        }
        fn min_gap(&self) -> Duration {
            Duration::from_millis(50)
        }
        fn send(&mut self, _: &[Look]) -> std::io::Result<()> {
            Ok(())
        }
        fn probe(&mut self) -> Option<std::io::Result<()>> {
            let t = Instant::now();
            std::thread::sleep(Duration::from_millis(self.0.load(std::sync::atomic::Ordering::Relaxed)));
            self.1.lock().unwrap().push(t.elapsed());
            Some(Ok(()))
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "times a lamp's real delays, which Miri runs far slower than asked")]
    fn the_delay_is_timed_on_connecting_and_follows_a_change() {
        let delay = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(100));
        let slept = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut w = Worker::spawn(Box::new(Probed(delay.clone(), slept.clone())));
        let within = |d: Duration, at_least: u64| {
            let s = slept.lock().unwrap();
            let longest = s.iter().max().copied().unwrap_or_default();
            d >= Duration::from_millis(at_least) && d <= longest + Duration::from_millis(5)
        };
        std::thread::sleep(Duration::from_millis(900));
        let seeded = w.newly_measured().expect("five probes seed the delay");
        assert!(within(seeded, 100), "seeded {seeded:?}");
        assert!(w.newly_measured().is_none(), "told once");
        delay.store(250, std::sync::atomic::Ordering::Relaxed);
        w.recheck();
        // Five probes of 250 ms take about 1.3 s; a busy runner is given up to 5 s before the median must have moved.
        let until = Instant::now() + Duration::from_secs(5);
        while !within(w.latency(), 250) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(within(w.latency(), 250), "the median follows the new delay, got {:?}", w.latency());
    }

    /// Reached through the cloud until its first probe, then on the LAN.
    struct Moves(bool);
    impl Lamp for Moves {
        fn name(&self) -> &str {
            "moves"
        }
        fn latency(&self) -> Duration {
            Duration::ZERO
        }
        fn min_gap(&self) -> Duration {
            Duration::from_millis(if self.0 { 400 } else { 50 })
        }
        fn send(&mut self, _: &[Look]) -> std::io::Result<()> {
            Ok(())
        }
        fn probe(&mut self) -> Option<std::io::Result<()>> {
            self.0 = false;
            Some(Ok(()))
        }
        fn via_cloud(&self) -> bool {
            self.0
        }
    }

    #[test]
    fn a_bulb_found_on_the_lan_later_is_run_that_way() {
        let w = Worker::spawn(Box::new(Moves(true)));
        assert!(w.via_cloud());
        let end = Instant::now() + Duration::from_secs(5);
        while w.via_cloud() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!w.via_cloud(), "the next probe moved it to the LAN");
        assert_eq!(w.spec.read(&w.spec.gap), Duration::from_millis(50));
    }

    #[test]
    fn each_light_is_asked_for_the_moment_it_shows() {
        let mut rig = Rig::default();
        rig.add(Box::new(Counter(0, Duration::from_millis(30))));
        let asked = std::sync::Mutex::new(Vec::new());
        rig.tick(Instant::now(), &|ahead, _, _| {
            asked.lock().unwrap().push(ahead);
            Look::OFF
        });
        assert_eq!(*asked.lock().unwrap(), [Duration::from_millis(30)]);
    }

    #[test]
    fn the_shared_show_lights_each_zone_as_a_fixture() {
        let mut rig = Rig::default();
        rig.add(Box::new(Counter(0, Duration::from_millis(40))));
        rig.add(Box::new(Counter(0, Duration::ZERO)));
        let show = Show {
            layers: vec![crate::fx::Layer {
                effect: crate::fx::Effect::Color([1.0, 0.0, 0.0]),
                fixtures: vec![0, 1],
                amount: 1.0,
            }],
            master: 1.0,
            ..Show::default()
        };
        let asked = std::sync::Mutex::new(Vec::new());
        let music = |ahead: Duration| {
            asked.lock().unwrap().push(ahead);
            Music {
                beat: ahead.as_secs_f64() * 2.0,
                beats_per_bar: 4,
                section: crate::fx::Section::Drop,
                energy: 1.0,
                kick: 0.0,
                vocal: 0.0,
                mix: None,
            }
        };
        assert!(rig.play(Instant::now(), Duration::ZERO, &show, &music).is_empty());
        assert_eq!(*asked.lock().unwrap(), [Duration::from_millis(40), Duration::ZERO]);
        assert_eq!(rig.lights[0].shown, [Look::new(Rgb::new(255, 0, 0), 1.0)]);
    }

    #[test]
    fn every_make_has_a_pace_and_a_lead() {
        for b in [Brand::Torch, Brand::Hue, Brand::Yeelight, Brand::SmartThings, Brand::Wled] {
            assert!(b.min_gap() >= Duration::from_millis(8));
            assert!(b.latency() > Duration::ZERO);
        }
        assert_eq!(Brand::Hue.pairing(), Pairing::PressLink);
    }
}
