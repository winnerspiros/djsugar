//! Everyday lights: the phone's torch, the screen, and home lamps of many makes reached over the local network
//! (or a maker's cloud where nothing local exists). Each is a [`Lamp`] fed one [`Look`] per zone.

pub mod dtls;
pub mod elgato;
pub mod govee;
pub mod hub;
pub mod hue;
pub mod kasa;
pub mod lifx;
pub mod micloud;
pub mod miio;
pub mod nanoleaf;
pub mod screen;
pub mod smartthings;
pub mod tapo;
pub mod torch;
pub mod tuya;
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
}

/// The makes and ways in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Brand {
    Torch,
    Screen,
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
            Brand::Screen => 8,
            Brand::Wled | Brand::HueStream | Brand::Nanoleaf => 20,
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
            Brand::Screen => 16,
            Brand::Wled => 25,
            Brand::HueStream | Brand::Nanoleaf => 40,
            Brand::Lifx | Brand::Wiz | Brand::Govee | Brand::YeelightMusic | Brand::Kasa | Brand::Elgato => 60,
            Brand::Torch => 70,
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
    let scans: [(&str, Scan); 9] = [
        ("yeelight", yeelight::discover),
        ("lifx", lifx::discover),
        ("wiz", wiz::discover),
        ("govee", govee::discover),
        ("kasa", kasa::discover),
        ("tuya", tuya::discover),
        ("miio", miio::discover),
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
    gap: Duration,
    last: Option<Instant>,
    held: Option<Vec<Look>>,
    shown: Vec<Look>,
}

impl<O: Lamp> Paced<O> {
    pub fn new(out: O) -> Paced<O> {
        let gap = out.min_gap();
        Paced { out, gap, last: None, held: None, shown: Vec::new() }
    }

    /// Offers looks at `now`; returns whether they went out. Unchanged looks are not sent again.
    pub fn offer(&mut self, looks: &[Look], now: Instant) -> std::io::Result<bool> {
        if looks == self.shown.as_slice() && self.held.is_none() {
            return Ok(false);
        }
        if self.last.is_some_and(|t| now.saturating_duration_since(t) < self.gap) {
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

/// Lights of mixed makes run from one show. The show is a function of time ahead and zone; each light is asked
/// for the moment its look will actually be seen, so slow and fast lamps flash on the same beat.
#[derive(Default)]
pub struct Rig {
    pub lights: Vec<Paced<Box<dyn Lamp>>>,
}

impl std::fmt::Debug for Rig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.lights.iter().map(|l| l.out.name())).finish()
    }
}

impl Rig {
    pub fn add(&mut self, out: Box<dyn Lamp>) {
        self.lights.push(Paced::new(out));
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
        let mut base = 0;
        let mut failed = Vec::new();
        for light in &mut self.lights {
            let zones = light.out.zones().max(1);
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
        for b in [Brand::Torch, Brand::Hue, Brand::Yeelight, Brand::SmartThings, Brand::Wled, Brand::Screen] {
            assert!(b.min_gap() >= Duration::from_millis(8));
            assert!(b.latency() > Duration::ZERO);
        }
        assert_eq!(Brand::Hue.pairing(), Pairing::PressLink);
    }
}
