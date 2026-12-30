//! The gear behind the rig: custom fixtures built and kept, RDM scans and addressing, pixel strips and
//! matrices, per-channel fixes on the way out, a MIDI controller learned, and ILDA lasers on DACs.
//! Slow work runs on its own threads and comes back through one channel.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use djsugar_light::fixture::{Definition, Function, Kind};
use djsugar_light::laser::{self, Dac, Safety};
use djsugar_light::merge::{Curve, Processor, Slot};
use djsugar_light::midimap::{Action, Event, Map};
use djsugar_light::pixel::{Corner, Layout, Order, Picture};
use djsugar_light::rdm::{self, Ask, DeviceInfo, Uid};
use djsugar_light::{Frame, artnet, builder, usb};

/// The jobs a channel may do, in the order the builder steps them.
pub const JOBS: [Function; 20] = {
    use Function::*;
    [
        Dimmer, Red, Green, Blue, White, Amber, Uv, ColorWheel, Pan, Tilt, Strobe, Shutter, Gobo, Prism, Zoom, Focus,
        Fog, Speed, Control, Other,
    ]
};
pub const KINDS: [Kind; 10] = {
    use Kind::*;
    [Par, MovingHead, Scanner, Strobe, Bar, Laser, Smoke, Dimmer, Effect, Other]
};
pub const CURVES: [Curve; 5] = [Curve::Linear, Curve::Square, Curve::Root, Curve::Smooth, Curve::Switch];
pub const CAPS: [Option<u8>; 4] = [None, Some(191), Some(128), Some(64)];
pub const ORDERS: [Order; 9] =
    [Order::Rgb, Order::Grb, Order::Brg, Order::Rbg, Order::Gbr, Order::Bgr, Order::Rgbw, Order::Grbw, Order::Mono];
pub const CORNERS: [Corner; 4] = [Corner::TopLeft, Corner::TopRight, Corner::BottomLeft, Corner::BottomRight];

/// The controls a MIDI controller can be taught, in the order the learn screen lists them.
pub fn actions() -> Vec<Action> {
    let mut a = vec![Action::Master, Action::Blackout, Action::Go(0), Action::Back(0)];
    a.extend((0..4).map(Action::Fader));
    a.extend((0..4).map(Action::Flash));
    a.extend((0..4).map(Action::Toggle));
    a.extend((0..3).map(Action::Effect));
    a.push(Action::Level("dimmer".into()));
    a
}

pub fn action_name(a: &Action) -> String {
    match a {
        Action::Master => "Master".into(),
        Action::Blackout => "Blackout".into(),
        Action::Tap => "Tap".into(),
        Action::Go(_) => "Go".into(),
        Action::Back(_) => "Back".into(),
        Action::Fader(n) => format!("Fader {}", n + 1),
        Action::Flash(n) => format!("Flash {}", n + 1),
        Action::Toggle(n) => format!("Scene {}", n + 1),
        Action::Effect(n) => format!("Effect pad {}", n + 1),
        Action::Level(l) => format!("Selected {l}"),
    }
}

/// The builder's form: a fixture being made, channel by channel.
#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    pub maker: String,
    pub name: String,
    pub kind: usize,
    pub mode: String,
    /// Each channel's job, and whether it is the fine byte of the one before.
    pub channels: Vec<(Function, bool)>,
    pub picked: usize,
}

impl Default for Form {
    fn default() -> Self {
        Form {
            maker: "My".into(),
            name: "Fixture".into(),
            kind: 0,
            mode: "Default".into(),
            channels: vec![
                (Function::Dimmer, false),
                (Function::Red, false),
                (Function::Green, false),
                (Function::Blue, false),
            ],
            picked: 0,
        }
    }
}

impl Form {
    /// The form in the builder's text, which is how it is kept and read back.
    pub fn text(&self) -> String {
        let job = |f: Function| {
            format!("{f:?}").chars().fold(String::new(), |mut s, c| {
                if c.is_uppercase() && !s.is_empty() {
                    s.push(' ');
                }
                s.push(c.to_ascii_lowercase());
                s
            })
        };
        let kind = job_kind(KINDS[self.kind % KINDS.len()]);
        let mut t = format!("manufacturer: {}\nname: {}\nkind: {kind}\nmode: {}\n", self.maker, self.name, self.mode);
        for &(f, fine) in &self.channels {
            t += &job(f);
            if fine {
                t += " fine";
            }
            t += "\n";
        }
        t
    }

    pub fn definition(&self) -> Result<Definition, String> {
        builder::parse(&self.text())
    }

    /// The form of a fixture there is: its first mode, ranges dropped.
    pub fn of(d: &Definition) -> Form {
        let m = d.modes.first();
        Form {
            maker: d.manufacturer.clone(),
            name: format!("{} copy", d.name),
            kind: KINDS.iter().position(|&k| k == d.kind).unwrap_or(0),
            mode: m.map_or("Default".into(), |m| m.name.clone()),
            channels: m.map_or(Vec::new(), |m| m.channels.iter().map(|c| (c.function, c.fine_of.is_some())).collect()),
            picked: 0,
        }
    }
}

fn job_kind(k: Kind) -> &'static str {
    match k {
        Kind::Par => "par",
        Kind::MovingHead => "moving head",
        Kind::Scanner => "scanner",
        Kind::Strobe => "strobe",
        Kind::Bar => "bar",
        Kind::Laser => "laser",
        Kind::Smoke => "smoke",
        Kind::Dimmer => "dimmer",
        Kind::Effect => "effect",
        Kind::Other => "other",
    }
}

/// Where an RDM device was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Via {
    Usb(PathBuf),
    Node(Ipv4Addr, u16),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub uid: Uid,
    pub via: Via,
    pub info: Option<DeviceInfo>,
    pub model: String,
    pub identify: bool,
}

/// A change asked of one device.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    Address(u16),
    Personality(u8),
    Identify(bool),
}

enum Done {
    Found(Vec<Device>),
    Changed(Uid, Change, bool),
    Dacs(Vec<Dac>),
    Laser(Result<Vec<laser::Frame>, String>),
}

/// What a laser stream thread is told; the thread reads it every frame.
#[derive(Debug, Default)]
struct Beam {
    armed: AtomicBool,
    frame: Mutex<laser::Frame>,
}

pub struct Gear {
    pub tab: u8,
    pub form: Form,
    pub customs: Vec<Arc<Definition>>,
    pub devices: Vec<Device>,
    pub scanning: bool,
    pub pixels: Vec<Layout>,
    pub pixel: usize,
    pub fixes: Processor,
    pub midi: Map,
    /// The port the controller was last heard on, where its lights are sent.
    pub port: Option<String>,
    /// What each lit action showed last, so only changes are sent back.
    lit: BTreeMap<String, bool>,
    pub dacs: Vec<Dac>,
    pub dac: usize,
    pub safety: Safety,
    pub show: Vec<laser::Frame>,
    pub confirming: bool,
    /// The first action the learn screen lists.
    pub first: usize,
    /// The controllers' monitor was turned on for the map, and learning told to them.
    pub watching: bool,
    pub told_learning: bool,
    beam: Option<Arc<Beam>>,
    /// The frame handed to the beam last and whether the show was lit then.
    played: (usize, bool),
    pub note: String,
    jobs: (Sender<Done>, Receiver<Done>),
}

impl Default for Gear {
    fn default() -> Self {
        Gear {
            tab: 0,
            form: Form::default(),
            customs: Vec::new(),
            devices: Vec::new(),
            scanning: false,
            pixels: Vec::new(),
            pixel: 0,
            fixes: Processor::default(),
            midi: Map::default(),
            port: None,
            lit: BTreeMap::new(),
            dacs: Vec::new(),
            dac: 0,
            safety: Safety::default(),
            show: vec![circle()],
            confirming: false,
            first: 0,
            watching: false,
            told_learning: false,
            beam: None,
            played: (usize::MAX, false),
            note: String::new(),
            jobs: channel(),
        }
    }
}

/// A circle in the upper half, the laser's test picture.
pub fn circle() -> laser::Frame {
    (0..400)
        .map(|n| {
            let a = n as f32 / 400.0 * std::f32::consts::TAU;
            let (x, y) = ((a.cos() * 12_000.0) as i16, (a.sin() * 8_000.0 + 16_000.0) as i16);
            laser::Point { x, y, rgb: [0, 40_000, 0] }
        })
        .collect()
}

fn dir(part: &str) -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("lights").join(part))
}

fn file_name(d: &Definition) -> String {
    let s: String = format!("{} {}", d.manufacturer, d.name)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    format!("{s}.txt")
}

impl Gear {
    /// What was kept: custom fixtures, pixel layouts, channel fixes and the MIDI map.
    pub fn load() -> Gear {
        let mut g = Gear::default();
        if let Some(d) = dir("custom") {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                if let Ok(def) =
                    std::fs::read_to_string(e.path()).map_err(|e| e.to_string()).and_then(|t| builder::parse(&t))
                {
                    g.customs.push(Arc::new(def));
                }
            }
        }
        g.customs.sort_by(|a, b| (&a.manufacturer, &a.name).cmp(&(&b.manufacturer, &b.name)));
        let rows = crate::store::load_gear();
        g.pixels = rows.iter().filter(|(k, _)| k == "pixels").filter_map(|(_, f)| read_layout(f)).collect();
        for (k, f) in &rows {
            match k.as_str() {
                "slot" => {
                    if let Some((u, i, s)) = read_slot(f) {
                        g.fixes.slots.insert((u, i), s);
                    }
                }
                "swap" => {
                    let n: Vec<u16> = f.iter().filter_map(|v| v.parse().ok()).collect();
                    if let [ua, sa, ub, sb] = n[..] {
                        g.fixes.swaps.push(((ua, sa), (ub, sb)));
                    }
                }
                "midi" => g.midi = f.first().and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default(),
                _ => {}
            }
        }
        g
    }

    pub fn save(&self) {
        let mut rows: Vec<(String, Vec<String>)> =
            self.pixels.iter().map(|l| ("pixels".into(), write_layout(l))).collect();
        rows.extend(
            self.fixes
                .slots
                .iter()
                .filter(|(_, s)| **s != Slot::default())
                .map(|(&(u, i), s)| ("slot".into(), write_slot(u, i, s))),
        );
        rows.extend(
            self.fixes
                .swaps
                .iter()
                .map(|&((ua, sa), (ub, sb))| ("swap".into(), [ua, sa, ub, sb].map(|v| v.to_string()).to_vec())),
        );
        rows.push(("midi".into(), vec![serde_json::to_string(&self.midi).unwrap_or_default()]));
        crate::store::save_gear(&rows);
    }

    /// Keeps the form's fixture as a text file and among the custom fixtures; the made definition comes back.
    pub fn keep_form(&mut self) -> Result<Arc<Definition>, String> {
        let def = self.form.definition()?;
        let d = dir("custom").ok_or("There is nowhere to keep it")?;
        std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        std::fs::write(d.join(file_name(&def)), builder::write(&def)).map_err(|e| e.to_string())?;
        let def = Arc::new(def);
        self.customs.retain(|c| (&c.manufacturer, &c.name) != (&def.manufacturer, &def.name));
        self.customs.push(def.clone());
        Ok(def)
    }

    /// The builder's boxes: maker, name, mode.
    pub fn field(&mut self, n: u8) -> &mut String {
        match n {
            0 => &mut self.form.maker,
            1 => &mut self.form.name,
            _ => &mut self.form.mode,
        }
    }

    pub fn step_job(&mut self, by: i8) {
        if let Some(c) = self.form.channels.get_mut(self.form.picked) {
            let at = JOBS.iter().position(|&j| j == c.0).unwrap_or(0) as i32;
            c.0 = JOBS[(at + i32::from(by)).rem_euclid(JOBS.len() as i32) as usize];
        }
    }

    pub fn add_channel(&mut self) {
        if self.form.channels.len() < 64 {
            let at = (self.form.picked + 1).min(self.form.channels.len());
            self.form.channels.insert(at, (Function::Dimmer, false));
            self.form.picked = at;
        }
    }

    pub fn drop_channel(&mut self) {
        if self.form.channels.len() > 1 && self.form.picked < self.form.channels.len() {
            self.form.channels.remove(self.form.picked);
            self.form.picked = self.form.picked.min(self.form.channels.len() - 1);
        }
    }

    /// Asks every USB widget and Art-Net node for its RDM devices, with each one's info.
    pub fn scan(&mut self, ports: Vec<PathBuf>, nodes: Vec<(Ipv4Addr, u16)>) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        self.note = "Looking for RDM devices...".into();
        let tx = self.jobs.0.clone();
        std::thread::spawn(move || {
            let mut found = Vec::new();
            for p in ports {
                let Ok(mut s) = usb::Serial::open_rdm(&p) else { continue };
                let mut line = usb::ProLine::new(rdm::CONTROLLER, |m: &[u8]| s.exchange(m, Duration::from_millis(60)));
                for uid in rdm::discover(&mut line) {
                    found.push(described(&mut line, uid, Via::Usb(p.clone())));
                }
            }
            for (ip, address) in nodes {
                let Ok(mut net) = artnet::RdmNet::open(ip, address) else { continue };
                for uid in net.devices(Duration::from_secs(2)).unwrap_or_default() {
                    found.push(described(&mut net, uid, Via::Node(ip, address)));
                }
            }
            let _ = tx.send(Done::Found(found));
        });
    }

    /// Sends one change to a device found before.
    pub fn change(&mut self, i: usize, c: Change) {
        let Some(d) = self.devices.get(i).cloned() else { return };
        let tx = self.jobs.0.clone();
        std::thread::spawn(move || {
            let ok = with_line(&d.via, |line| match c {
                Change::Address(a) => line.set_address(d.uid, a),
                Change::Personality(p) => line.set_personality(d.uid, p),
                Change::Identify(on) => line.identify(d.uid, on),
            });
            let _ = tx.send(Done::Changed(d.uid, c, ok));
        });
    }

    /// Addresses one after another from 1 for the devices that report their size, by place in the list.
    pub fn plan(&self) -> Vec<(usize, u16)> {
        let sized: Vec<(Uid, u16)> = self.devices.iter().filter_map(|d| Some((d.uid, d.info?.footprint))).collect();
        rdm::plan_addresses(&sized, 1)
            .into_iter()
            .filter_map(|(uid, at)| Some((self.devices.iter().position(|d| d.uid == uid)?, at)))
            .collect()
    }

    /// Gives every device found an address of its own.
    pub fn auto_address(&mut self) {
        let plan = self.plan();
        let sized = self.devices.iter().filter(|d| d.info.is_some()).count();
        if plan.len() < sized {
            self.note = format!("{} devices do not fit one universe", sized - plan.len());
        }
        for (i, at) in plan {
            self.change(i, Change::Address(at));
        }
    }

    pub fn add_layout(&mut self, matrix: bool, universe: u16) {
        let mut l = Layout::strip(if matrix { 16 } else { 60 }, Order::Grb, universe, 1);
        if matrix {
            (l.width, l.height, l.snake) = (16, 8, true);
        }
        self.pixels.push(l);
        self.pixel = self.pixels.len() - 1;
    }

    /// The pixels lit with the show's colour, written over the frames.
    pub fn lay_pixels(&self, colour: [f32; 3], frames: &mut BTreeMap<u16, Frame>) {
        if !self.pixels.is_empty() {
            djsugar_light::pixel::map(&Picture::filled(1, 1, colour), &self.pixels, frames);
        }
    }

    /// A fixture's channels on the wire: universe and zero-based slot of each.
    pub fn slots(f: &djsugar_light::patch::Fixture) -> Vec<(u16, u16)> {
        let start = f.address.max(1) - 1;
        (0..f.mode().channels.len() as u16).map(|i| (f.universe, start + i)).collect()
    }

    /// Trades a fixture's pan and tilt slots, coarse and fine, or puts them back.
    pub fn swap_pan_tilt(&mut self, f: &djsugar_light::patch::Fixture) {
        let slots = Gear::slots(f);
        let find = |job: Function, fine: bool| {
            f.mode().channels.iter().position(|c| c.function == job && c.fine_of.is_some() == fine).map(|i| slots[i])
        };
        for fine in [false, true] {
            if let (Some(p), Some(t)) = (find(Function::Pan, fine), find(Function::Tilt, fine)) {
                let had = self.fixes.swaps.len();
                self.fixes.swaps.retain(|&s| s != (p, t));
                if self.fixes.swaps.len() == had {
                    self.fixes.swaps.push((p, t));
                }
            }
        }
    }

    pub fn swapped(&self, f: &djsugar_light::patch::Fixture) -> bool {
        let slots = Gear::slots(f);
        self.fixes.swaps.iter().any(|(a, b)| slots.contains(a) && slots.contains(b))
    }

    /// Takes what the MIDI controller sent: learnt, or turned into what it means.
    pub fn heard(&mut self, port: &str, bytes: &[u8]) -> Option<Event> {
        let learning = self.midi.learning().is_some();
        let e = self.midi.handle(bytes);
        if learning && self.midi.learning().is_none() {
            self.port = Some(port.to_string());
            self.note = "Learnt".into();
            self.lit.clear();
            self.save();
        }
        if e.is_some() {
            self.port = Some(port.to_string());
        }
        e
    }

    /// The messages that light the controller's pads as the show changes.
    pub fn feedback(&mut self, on: &[(Action, bool)]) -> Vec<[u8; 3]> {
        let mut out = Vec::new();
        for (a, lit) in on {
            let key = format!("{a:?}");
            if self.lit.get(&key) != Some(lit)
                && let Some(m) = self.midi.feedback(a, *lit)
            {
                self.lit.insert(key, *lit);
                out.push(m);
            }
        }
        out
    }

    pub fn find_dacs(&mut self) {
        let tx = self.jobs.0.clone();
        self.note = "Listening for laser DACs...".into();
        std::thread::spawn(move || {
            let _ = tx.send(Done::Dacs(laser::discover(Duration::from_millis(1500)).unwrap_or_default()));
        });
    }

    /// Asks for an ILDA file and plays it once read.
    pub fn load_ilda(&mut self) {
        let Some(d) = dir("laser") else { return };
        let tx = self.jobs.0.clone();
        std::thread::spawn(move || {
            let got = crate::choose::open(&d, crate::choose::Kind::Laser).and_then(|p| {
                let p = p.ok_or("No file picked")?;
                laser::read_ilda(&std::fs::read(p).map_err(|e| e.to_string())?)
            });
            let _ = tx.send(Done::Laser(got));
        });
    }

    pub fn armed(&self) -> bool {
        self.beam.as_ref().is_some_and(|b| b.armed.load(Ordering::Relaxed))
    }

    /// Starts the stream to the picked DAC; it stops when disarmed or the DAC is lost.
    pub fn arm(&mut self) {
        let Some(dac) = self.dacs.get(self.dac).cloned() else {
            self.note = "Find a DAC first".into();
            return;
        };
        self.disarm();
        let beam = Arc::new(Beam { armed: AtomicBool::new(true), frame: Mutex::new(Vec::new()) });
        let (b, safety) = (beam.clone(), self.safety);
        std::thread::spawn(move || {
            let Ok(mut d) = laser::EtherDream::open(dac, &safety) else {
                b.armed.store(false, Ordering::Relaxed);
                return;
            };
            while b.armed.load(Ordering::Relaxed) {
                let frame = b.frame.lock().map(|f| f.clone()).unwrap_or_default();
                match d.feed(&frame) {
                    Ok(0) => std::thread::sleep(Duration::from_millis(5)),
                    Ok(_) if !d.last.stopped => {}
                    _ => break,
                }
            }
            let _ = d.halt();
            b.armed.store(false, Ordering::Relaxed);
        });
        self.beam = Some(beam);
    }

    pub fn disarm(&mut self) {
        if let Some(b) = self.beam.take() {
            b.armed.store(false, Ordering::Relaxed);
        }
    }

    /// Takes in work done and hands the laser its next frame, dark unless the show is lit.
    pub fn tick(&mut self, beat: f64, lit: bool) {
        while let Ok(d) = self.jobs.1.try_recv() {
            match d {
                Done::Found(found) => {
                    self.scanning = false;
                    self.note = format!("{} RDM device{} found", found.len(), if found.len() == 1 { "" } else { "s" });
                    self.devices = found;
                }
                Done::Changed(uid, c, ok) => {
                    let Some(d) = self.devices.iter_mut().find(|d| d.uid == uid) else { continue };
                    self.note = if ok { "Done".into() } else { format!("{:012x} did not answer", uid) };
                    if ok {
                        match (c, d.info.as_mut()) {
                            (Change::Address(a), Some(i)) => i.address = a,
                            (Change::Personality(p), Some(i)) => i.personality = p,
                            (Change::Identify(on), _) => d.identify = on,
                            _ => {}
                        }
                    }
                }
                Done::Dacs(d) => {
                    self.note = format!("{} laser DAC{} heard", d.len(), if d.len() == 1 { "" } else { "s" });
                    self.dacs = d;
                    self.dac = self.dac.min(self.dacs.len().saturating_sub(1));
                }
                Done::Laser(Ok(frames)) => {
                    self.note =
                        format!("{} laser frame{} read", frames.len(), if frames.len() == 1 { "" } else { "s" });
                    self.show = frames;
                    self.played.0 = usize::MAX;
                }
                Done::Laser(Err(e)) => self.note = e,
            }
        }
        let Some(b) = &self.beam else { return };
        if !b.armed.load(Ordering::Relaxed) {
            self.beam = None;
            return;
        }
        let n = if self.show.is_empty() { 0 } else { (beat.max(0.0) as usize) % self.show.len() };
        if (n, lit) != self.played {
            self.played = (n, lit);
            let shown = self.show.get(n).filter(|_| lit).map(|f| self.safety.apply(f));
            let frame = shown.unwrap_or_else(|| vec![laser::Point::blank(0, 0); 64]);
            if let Ok(mut f) = b.frame.lock() {
                *f = frame;
            }
        }
    }
}

fn described(line: &mut dyn Ask, uid: Uid, via: Via) -> Device {
    let info = line.device_info(uid);
    let model = line.read(uid, rdm::DEVICE_MODEL_DESCRIPTION).map(|d| rdm::text(&d)).unwrap_or_default();
    Device { uid, via, info, model, identify: false }
}

fn with_line(via: &Via, act: impl FnOnce(&mut dyn Ask) -> bool) -> bool {
    match via {
        Via::Usb(p) => {
            let Ok(mut s) = usb::Serial::open_rdm(p) else { return false };
            act(&mut usb::ProLine::new(rdm::CONTROLLER, |m: &[u8]| s.exchange(m, Duration::from_millis(60))))
        }
        Via::Node(ip, a) => artnet::RdmNet::open(*ip, *a).is_ok_and(|mut n| act(&mut n)),
    }
}

fn write_layout(l: &Layout) -> Vec<String> {
    let o = ORDERS.iter().position(|&x| x == l.order).unwrap_or(0);
    let c = CORNERS.iter().position(|&x| x == l.start).unwrap_or(0);
    let mut row: Vec<String> =
        [l.width, l.height, o, c, usize::from(l.snake), usize::from(l.vertical)].iter().map(usize::to_string).collect();
    row.extend([l.universe.to_string(), l.address.to_string(), l.per_universe.to_string(), l.limit.to_string()]);
    row
}

fn read_layout(f: &[String]) -> Option<Layout> {
    let n = |i: usize| f.get(i)?.parse::<usize>().ok();
    let mut l = Layout::strip(n(0)?.max(1), *ORDERS.get(n(2)?)?, f.get(6)?.parse().ok()?, f.get(7)?.parse().ok()?);
    l.height = n(1)?.max(1);
    l.start = *CORNERS.get(n(3)?)?;
    (l.snake, l.vertical) = (n(4)? == 1, n(5)? == 1);
    l.per_universe = n(8)?;
    l.limit = f.get(9)?.parse().ok().filter(|v: &f32| v.is_finite())?;
    Some(l)
}

fn write_slot(u: u16, i: u16, s: &Slot) -> Vec<String> {
    let curve = CURVES.iter().position(|&c| c == s.curve).unwrap_or(0);
    let opt = |v: Option<u8>| v.map_or("-".into(), |v| v.to_string());
    vec![u.to_string(), i.to_string(), curve.to_string(), opt(s.cap), u8::from(s.invert).to_string(), opt(s.park)]
}

fn read_slot(f: &[String]) -> Option<(u16, u16, Slot)> {
    let opt = |i: usize| f.get(i).and_then(|v| v.parse::<u8>().ok());
    let s = Slot {
        curve: *CURVES.get(f.get(2)?.parse::<usize>().ok()?)?,
        cap: opt(3),
        invert: f.get(4)? == "1",
        park: opt(5),
        ..Slot::default()
    };
    Some((f.first()?.parse().ok()?, f.get(1)?.parse().ok()?, s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builder_form_makes_the_fixture_it_shows() {
        let mut g = Gear::default();
        g.form.picked = 0;
        g.add_channel();
        g.step_job(-1);
        assert_eq!(g.form.channels[1].0, Function::Other);
        g.form.channels[1] = (Function::Dimmer, true);
        let d = g.form.definition().unwrap();
        assert_eq!(d.modes[0].channels.len(), 5);
        assert_eq!(d.modes[0].channels[1].fine_of, Some(0));
        assert_eq!(Form::of(&d).channels, g.form.channels);
    }

    #[test]
    fn layouts_and_fixes_are_kept_as_rows_and_read_back() {
        let mut l = Layout::strip(30, Order::Rgbw, 2, 101);
        (l.height, l.snake, l.start, l.limit) = (4, true, Corner::BottomRight, 0.5);
        assert_eq!(read_layout(&write_layout(&l)), Some(l));
        let s = Slot { curve: Curve::Square, cap: Some(128), invert: true, park: None, ..Slot::default() };
        assert_eq!(read_slot(&write_slot(1, 7, &s)), Some((1, 7, s)));
    }

    #[test]
    fn a_learnt_pad_is_lit_only_when_its_state_changes() {
        let mut g = Gear::default();
        g.midi.learn(Action::Blackout);
        assert_eq!(g.heard("pads", &[0x90, 36, 127]), None);
        assert_eq!(g.port.as_deref(), Some("pads"));
        assert_eq!(g.heard("pads", &[0x90, 36, 127]), Some(Event::Press(Action::Blackout, true)));
        assert_eq!(g.feedback(&[(Action::Blackout, true)]), vec![[0x90, 36, 127]]);
        assert!(g.feedback(&[(Action::Blackout, true)]).is_empty());
        assert_eq!(g.feedback(&[(Action::Blackout, false)]), vec![[0x90, 36, 0]]);
    }

    #[test]
    fn auto_addressing_packs_devices_after_each_other() {
        let info = |footprint| DeviceInfo {
            model: 1,
            category: 0,
            software: 0,
            footprint,
            personality: 1,
            personalities: 1,
            address: 1,
            sensors: 0,
        };
        let dev = |uid, f| Device {
            uid,
            via: Via::Node(Ipv4Addr::LOCALHOST, 0),
            info: Some(info(f)),
            model: String::new(),
            identify: false,
        };
        let mut g = Gear { devices: vec![dev(7, 8), dev(3, 16)], ..Gear::default() };
        g.devices[1].info = None;
        g.devices.push(dev(9, 16));
        assert_eq!(g.plan(), vec![(0, 1), (2, 9)]);
    }
}
