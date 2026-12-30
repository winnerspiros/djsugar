//! The rig and its show: fixtures in the lighting crate's patch, groups, and each frame's looks worked out from
//! the music (auto), the hands on the controls (manual), or both with the hands on top (hybrid). Frames go out
//! over Art-Net, sACN and USB; everyday lamps and the torch follow the same show.

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use djsugar_light::fixture::{Channel, Definition, Function, Kind, Mode as Layout};
use djsugar_light::home::{self, Brand, Found as Heard, Lamp, Pairing, Rig, micloud, miio};
use djsugar_light::output::{Output, Router};
use djsugar_light::patch::{Fixture, Look, Patch};
use djsugar_light::{artnet, fx, gdtf, ofl, sacn, usb};

pub mod gear;
pub mod room;
mod rig;
pub mod spots;
pub use rig::Undo;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Auto,
    Manual,
    /// The show runs and whatever the hands hold wins.
    Hybrid,
}

/// The auto show's drive; `Follow` takes it from the energy heard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Preset {
    #[default]
    Follow,
    Lounge,
    House,
    Techno,
    Festival,
}

impl Preset {
    pub const ALL: [Self; 5] = [Self::Follow, Self::Lounge, Self::House, Self::Techno, Self::Festival];

    pub fn name(self) -> &'static str {
        match self {
            Self::Follow => "FOLLOW",
            Self::Lounge => "LOUNGE",
            Self::House => "HOUSE",
            Self::Techno => "TECHNO",
            Self::Festival => "FESTIVAL",
        }
    }

    /// The energy the show is run at, 0 to 1, for an energy heard of 1 to 10 (0 unknown).
    fn energy(self, heard: u8) -> f32 {
        match self {
            Self::Follow if heard == 0 => 0.6,
            Self::Follow => f32::from(heard.min(10)) / 10.0,
            Self::Lounge => 0.3,
            Self::House => 0.6,
            Self::Techno => 0.8,
            Self::Festival => 1.0,
        }
    }
}

/// The section of the song under way, as the auto show reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    Groove,
    Build,
    Drop,
    Break,
}

/// What the music is doing this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Music {
    pub playing: bool,
    pub bpm: f32,
    /// Beats since the grid's first, with the fraction through the current one.
    pub beat: f64,
    pub part: Part,
    pub energy: u8,
    /// Loudness now, 0 to 1.
    pub level: f32,
    /// A mix between two songs is under way.
    pub mixing: bool,
    /// The low band and the vocal band now, 0 to 1, and whether the key is minor where known.
    pub low: f32,
    pub vocal: f32,
    pub minor: Option<bool>,
    /// The beat the part began on, and the next part and the beat it begins on, where the song's map says.
    pub part_at: f64,
    pub next: Option<(Part, f64)>,
    /// The effect playing loudest as the torch reads it, and how much of it (0 to 1).
    pub fx: Option<(crate::torchshow::Fx, f32)>,
    /// Seconds from a beat written to it being heard: the audio buffer, the device and the route's hold-back.
    pub heard: f32,
}

impl Music {
    /// The beat `ahead` from now.
    fn beat_in(&self, ahead: Duration) -> f64 {
        self.beat + ahead.as_secs_f64() * f64::from(self.bpm) / 60.0
    }

    /// The music `ahead` from now as the effect engine reads it; between songs the show stands still.
    fn engine(&self, ahead: Duration, preset: Preset) -> fx::Music {
        let quiet = fx::Music {
            beat: 0.0,
            beats_per_bar: 4,
            section: fx::Section::Intro,
            energy: 0.2,
            kick: 0.0,
            vocal: 0.3,
            mix: None,
        };
        if !self.playing {
            return quiet;
        }
        let beat = self.beat_in(ahead);
        // The kick lands on the beat in the music this plays; its stem is not heard here.
        let kick = (1.0 - beat.rem_euclid(1.0) as f32).powi(3);
        let section = match self.part {
            Part::Groove => fx::Section::Verse,
            Part::Build => fx::Section::Build,
            Part::Drop => fx::Section::Drop,
            Part::Break => fx::Section::Break,
        };
        fx::Music {
            beat,
            section,
            energy: preset.energy(self.energy),
            kick,
            vocal: self.level * 0.6,
            mix: self.mixing.then_some(0.5),
            ..quiet
        }
    }
}

/// What the hands set; `held` says which of them hybrid lays over the show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hands {
    pub dim: f32,
    pub hue: f32,
    pub sat: f32,
    pub pan: f32,
    pub tilt: f32,
    pub strobe: f32,
    /// Dimmer, colour, position, strobe.
    pub held: [bool; 4],
}

impl Default for Hands {
    fn default() -> Self {
        Self { dim: 1.0, hue: 0.92, sat: 0.8, pan: 0.0, tilt: 0.0, strobe: 0.0, held: [false; 4] }
    }
}

pub const SCENES: usize = 8;

/// How long a test flash keeps a fixture lit.
pub const TEST_FOR: Duration = Duration::from_millis(1200);

/// The sorts a rig starts with before any library is fetched: short label and name.
pub const STARTERS: [(&str, &str); 4] =
    [("PAR", "Par"), ("HEAD", "Moving head"), ("STROBE", "Strobe"), ("BAR", "LED bar")];

/// A starter as most fixtures of its sort lay out their channels.
fn starter(n: usize) -> Definition {
    use Function::*;
    let (kind, jobs): (Kind, &[Function]) = match n {
        0 => (Kind::Par, &[Dimmer, Red, Green, Blue, White, Strobe]),
        1 => (Kind::MovingHead, &[Pan, Pan, Tilt, Tilt, Dimmer, Red, Green, Blue, Strobe, PanTiltSpeed]),
        2 => (Kind::Strobe, &[Dimmer, Strobe]),
        _ => (Kind::Bar, &[Dimmer, Red, Green, Blue, Red, Green, Blue, Red, Green, Blue, Red, Green, Blue]),
    };
    let channels = jobs
        .iter()
        .enumerate()
        .map(|(i, &f)| {
            // A second pan or tilt in a row is the fine half of the first.
            let fine = i > 0 && matches!(f, Pan | Tilt) && jobs[i - 1] == f;
            let name = if fine { format!("{f:?} fine") } else { format!("{f:?}") };
            Channel { name, function: f, fine_of: fine.then(|| i - 1), default: 0, ranges: Vec::new() }
        })
        .collect::<Vec<_>>();
    let mode = Layout { name: format!("{}ch", channels.len()), channels };
    Definition {
        manufacturer: "Generic".into(),
        name: STARTERS[n.min(3)].1.into(),
        kind,
        pan_degrees: None,
        tilt_degrees: None,
        modes: vec![mode],
    }
}

/// Whether a fixture moves, which says how the stage draws its beam.
pub fn moves(f: &Fixture) -> bool {
    matches!(f.definition.kind, Kind::MovingHead | Kind::Scanner)
}

/// Where the patch's universes are sent.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// Art-Net to every node on the network.
    Broadcast,
    /// Art-Net to one node: its address and name.
    Node(Ipv4Addr, String),
    /// sACN to the universes' multicast groups.
    Sacn,
    /// A USB widget; the first one carries universe 1, the next universe 2.
    Usb(PathBuf),
}

impl Out {
    pub fn name(&self) -> String {
        match self {
            Out::Broadcast => "ART-NET ALL".into(),
            Out::Node(ip, name) => format!("{} {ip}", name.to_uppercase()),
            Out::Sacn => "SACN".into(),
            Out::Usb(p) => format!("USB {}", p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()),
        }
    }
}

/// The fixture library, fetched on demand.
#[derive(Debug, Default)]
pub enum Library {
    #[default]
    Absent,
    Fetching,
    Failed(String),
    Ready(Vec<Arc<Definition>>),
}

/// What the words typed in Lighting are for.
#[derive(Clone, Debug, PartialEq)]
pub enum Typing {
    /// A search of the library by maker and model.
    Find,
    /// A new name for a group.
    Group(usize),
    /// The `n`th thing a lamp asks before it obeys.
    Secret(Heard, usize),
    /// A box of the Mi bulb sign-in.
    Mi(MiField),
    /// A new name for a lamp.
    Lamp(usize),
    /// A box of the gear page: the custom fixture's maker, name or mode.
    Gear(u8),
}

/// The boxes of the Mi bulb sign-in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiField {
    User,
    Password,
    /// The captcha's letters or the code the account sent.
    Answer,
    Ip,
    Token,
}

/// Where adding a Mi bulb is: the account sign-in, what the account asks, the bulbs to pick, or by hand.
#[derive(Debug, Default)]
pub enum MiStep {
    #[default]
    Closed,
    Account,
    /// Waiting on the account or the bulb; the words say for what.
    Busy(String),
    /// The captcha picture as a painter key, its size and pixels.
    Captcha(u64, usize, usize, Arc<[u8]>),
    /// A code was sent by e-mail or by text.
    Code(&'static str),
    /// The account's lights listed, to tap one.
    Bulbs,
    Manual,
}

/// The Mi bulb flow: sign in with the account (Europe first), tap a bulb, see it flash; or IP and token by hand.
#[derive(Debug, Default)]
pub struct MiForm {
    pub step: MiStep,
    pub region: usize,
    pub user: String,
    pub password: String,
    pub answer: String,
    pub ip: String,
    pub token: String,
    pub bulbs: Vec<micloud::CloudDevice>,
    login: Option<micloud::Login>,
    /// The account signed in this run, for bulbs this network does not reach; never saved.
    session: Option<micloud::Session>,
}

impl MiForm {
    pub fn get(&self, f: MiField) -> &str {
        match f {
            MiField::User => &self.user,
            MiField::Password => &self.password,
            MiField::Answer => &self.answer,
            MiField::Ip => &self.ip,
            MiField::Token => &self.token,
        }
    }

    fn set(&mut self, f: MiField, text: String) {
        let to = match f {
            MiField::User => &mut self.user,
            MiField::Password => &mut self.password,
            MiField::Answer => &mut self.answer,
            MiField::Ip => &mut self.ip,
            MiField::Token => &mut self.token,
        };
        *to = text.trim().to_string();
    }
}

/// Whether typed words are a device token.
fn is_token(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What a lamp of a make asks for, in order, when its pairing needs words.
pub fn asks(brand: Brand) -> &'static [&'static str] {
    match brand {
        Brand::Tuya => &["Local key of the device"],
        Brand::Tapo => &["Account e-mail", "Account password"],
        Brand::HomeAssistant => &["Long-lived access token"],
        Brand::SmartThings => &["Personal access token"],
        _ => &[],
    }
}

/// How to get a found lamp to obey, in a line.
pub fn hint(brand: Brand) -> &'static str {
    if brand == Brand::Miio {
        return "Mi bulb: tap ADD and sign in with your Mi account";
    }
    match brand.pairing() {
        Pairing::None => "Ready: tap ADD",
        Pairing::PressLink => "Press the bridge's link button, then PAIR within 30 s",
        Pairing::HoldPower => "Hold its power button 5-7 s until it flashes, then PAIR",
        Pairing::AllowLan => "Turn on LAN control in the maker's phone app once, then ADD",
        Pairing::DeviceKey => "Needs the device key from the maker's account: tap KEY",
        Pairing::Account => "Needs the maker's account sign-in, used on this network only",
        Pairing::Token => "Needs an access token made on the service's site: tap TOKEN",
    }
}

/// The button a found lamp's pairing starts with.
pub fn action(brand: Brand) -> &'static str {
    if brand == Brand::Miio {
        return "ADD";
    }
    match brand.pairing() {
        Pairing::None | Pairing::AllowLan => "ADD",
        Pairing::PressLink | Pairing::HoldPower => "PAIR",
        Pairing::DeviceKey => "KEY",
        Pairing::Account => "SIGN IN",
        Pairing::Token => "TOKEN",
    }
}

pub fn brand_name(brand: Brand) -> &'static str {
    match brand {
        Brand::Torch => "Torch",
        Brand::Hue | Brand::HueStream => "Hue",
        Brand::Yeelight | Brand::YeelightMusic => "Yeelight",
        Brand::Miio => "Mi Home",
        Brand::SmartThings => "SmartThings",
        Brand::Lifx => "LIFX",
        Brand::Wiz => "WiZ",
        Brand::Govee => "Govee",
        Brand::Tuya => "Tuya",
        Brand::Nanoleaf => "Nanoleaf",
        Brand::Kasa => "Kasa",
        Brand::Tapo => "Tapo",
        Brand::Elgato => "Elgato",
        Brand::Wled => "WLED",
        Brand::Twinkly => "Twinkly",
        Brand::HomeAssistant => "Home Assistant",
    }
}

/// Work done off the frame, handed back.
enum Done {
    Nodes(Vec<artnet::Node>),
    Heard(Vec<Heard>),
    Lamps(Brand, Result<Vec<Box<dyn Lamp>>, String>),
    /// The account's next step, with the sign-in to go on from.
    Mi(Option<micloud::Login>, Result<micloud::Step, String>),
    /// A Mi bulb picked in the flow or kept, opened: its name, address, token and device id for keeping.
    MiBulb([String; 4], Result<(Box<dyn Lamp>, miio::Route), String>),
    Library(Result<Vec<Definition>, String>),
    Gdtf(Result<Option<Definition>, String>),
    /// The Mi account and bulbs kept from before, read off the screen's thread: the system's vault and the file
    /// took 16 ms of the first tick.
    Kept(Option<micloud::Session>, Vec<(String, Vec<String>)>),
}

/// Opens a found lamp with what the user gave for it.
fn connect(f: &Heard, said: &[String]) -> std::io::Result<Vec<Box<dyn Lamp>>> {
    use djsugar_light::home::yeelight;
    use djsugar_light::home::{
        elgato, govee, hub, hue, kasa, lifx, nanoleaf, smartthings, tapo, tuya, twinkly, wiz, wled,
    };
    let s = |n: usize| said.get(n).map_or("", String::as_str);
    let one = |l: Box<dyn Lamp>| vec![l];
    Ok(match f.brand {
        Brand::Hue | Brand::HueStream => {
            let paired = hue::pair(f.ip)?;
            let (lamps, areas) = hue::lamps(f.ip, &paired.user)?;
            match areas.first() {
                Some(area) => one(Box::new(hue::Stream::new(f.ip, &paired, area)?)),
                None => lamps
                    .iter()
                    .map(|(id, name)| Box::new(hue::Bulb::new(f.ip, &paired.user, id, name)) as Box<dyn Lamp>)
                    .collect(),
            }
        }
        Brand::Nanoleaf => one(Box::new(nanoleaf::Nanoleaf::new(f.ip, &f.name, &nanoleaf::pair(f.ip)?)?)),
        Brand::Yeelight | Brand::YeelightMusic => one(Box::new(yeelight::Yeelight::new(f.ip, f.port, &f.name, true)?)),
        Brand::Miio => one(miio::mi_bulb(f.ip, &f.name, s(0), None)?.0),
        Brand::Tuya => one(Box::new(tuya::Tuya::new(f.ip, &f.name, &f.id, s(0))?)),
        Brand::Tapo => one(Box::new(tapo::Tapo::new(f.ip, &f.name, s(0), s(1))?)),
        Brand::Lifx => one(Box::new(lifx::Lifx::new(f.ip, &f.name)?)),
        Brand::Wiz => one(Box::new(wiz::Wiz::new(f.ip, &f.name)?)),
        Brand::Govee => one(Box::new(govee::Govee::new(f.ip, &f.name)?)),
        Brand::Kasa => one(Box::new(kasa::Kasa::new(f.ip, &f.name, false)?)),
        Brand::Elgato => one(Box::new(elgato::Elgato::new(f.ip, f.port, &f.name, false))),
        Brand::Wled => {
            let pixels = wled::Wled::count(f.ip)?;
            one(Box::new(wled::Wled::new(f.ip, &f.name, pixels, pixels.clamp(1, 10))?))
        }
        Brand::Twinkly => one(Box::new(twinkly::Twinkly::new(f.ip, &f.name)?)),
        Brand::HomeAssistant => {
            let at = (f.ip, f.port).into();
            let lights = hub::lights(at, s(0))?;
            lights.iter().map(|(id, name)| Box::new(hub::Hub::new(at, s(0), id, name)) as Box<dyn Lamp>).collect()
        }
        Brand::SmartThings => {
            let lights = smartthings::lights(s(0))?;
            lights
                .iter()
                .map(|(id, name)| Box::new(smartthings::SmartThings::new(s(0), id, name)) as Box<dyn Lamp>)
                .collect()
        }
        Brand::Torch => Vec::new(),
    })
}

/// A component id for sACN, the same for every send of this run.
fn cid() -> [u8; 16] {
    use std::hash::BuildHasher;
    let h = std::collections::hash_map::RandomState::new();
    let mut id = [0; 16];
    id[..8].copy_from_slice(&h.hash_one(1u8).to_le_bytes());
    id[8..].copy_from_slice(&h.hash_one(2u8).to_le_bytes());
    id
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

pub struct Lights {
    pub patch: Patch,
    /// The lead song's script, which leads the auto show while it is there.
    pub script: Option<crate::lightsong::Lit>,
    pub style: djsugar_light::script::style::Style,
    /// Group names in the order shown; a fixture's first group is the one it is shown in.
    pub groups: Vec<String>,
    /// The group the hands act on; none for all.
    pub only: Option<u8>,
    pub picked: Option<usize>,
    pub mode: Mode,
    pub preset: Preset,
    pub hands: Hands,
    pub master: f32,
    pub blackout: bool,
    pub flash_beat: bool,
    pub scenes: [Option<Hands>; SCENES],
    pub scene: Option<usize>,
    /// Outputs the patch is sent to, and whether the lamps follow the show.
    pub outs: Vec<Out>,
    pub lamps_on: bool,
    router: Router,
    /// The outputs and last universe the router was laid out for.
    routed: Option<(Vec<Out>, u16)>,
    pub nodes: Vec<artnet::Node>,
    pub ports: Vec<PathBuf>,
    pub searching: bool,
    /// Lamps added, their makes alongside, and the patch the show sees their zones as.
    pub rig: Rig,
    pub brands: Vec<Brand>,
    /// Each lamp's name, role, cap and place in the show, alongside.
    pub sets: Vec<crate::lamps::Setting>,
    /// The lamps' own show and the pads held over it.
    pub live: crate::lampshow::Live,
    lamp_patch: Patch,
    pub heard: Vec<Heard>,
    pub hearing: bool,
    /// Lamps being opened now, by make.
    pub pairing: Vec<Brand>,
    pub library: Library,
    /// Shown in place of the fixture list: the library, or the add picker.
    pub browsing: bool,
    pub adding: bool,
    pub find: String,
    /// A library fixture picked, by index, and its mode.
    pub chosen: Option<(usize, usize)>,
    pub typing: Option<Typing>,
    pub text: String,
    said: Vec<String>,
    pub mi: MiForm,
    /// The Mi bulbs kept from before were opened again.
    reopened: bool,
    /// Kept bulbs being opened again at launch: they join without a test flash.
    reopening: Vec<String>,
    /// Lamps that were in the show this run; one kept out since launch is never sent anything.
    lit: std::collections::HashSet<String>,
    /// The last thing worth telling: an error or what was done.
    pub note: String,
    jobs: (Sender<Done>, Receiver<Done>),
    pub starters: Vec<Arc<Definition>>,
    /// The page shown: fixtures, patch, live, stage, output, lamps.
    pub page: u8,
    pub flat: bool,
    /// Camera turn and lift of the 3D stage, in radians.
    pub orbit: (f32, f32),
    /// How near the 3D stage's eye is, as a share of a preset's distance, and where a wheel is easing it to.
    pub zoom: f32,
    pub zoom_to: f32,
    /// Two fingers on the 3D stage: which, the gap between them and the zoom when they met.
    pub stage_pinch: Option<([u64; 2], f32, f32)>,
    /// The looks worked out last, one per fixture.
    pub looks: Vec<Look>,
    pub music: Music,
    /// When the rig came up, the clock strobes flash by.
    pub born: Instant,
    /// The show view (else the setup pages), and what the settings page holds.
    pub perform: bool,
    /// The full console drawn instead of either.
    pub console: bool,
    /// The lamps' live panel drawn instead.
    pub lamp_live: bool,
    pub set: Setup,
    /// A movement laid over the show by a pad, and the haze level.
    pub motion: Option<Motion>,
    pub fog: f32,
    /// A fixture (or with `true` a lamp) lit white for a moment so it can be found in the room.
    pub test: Option<(bool, usize, Instant)>,
    /// The pad bank shown, and how fast pad movements run (0 to 1).
    pub bank: u8,
    pub speed: f32,
    /// The setup rail had no room for back and next, so they are drawn over the page.
    pub footer_over: bool,
    /// When the last frame went out, so the outputs keep the frame rate set.
    sent: Option<Instant>,
    /// Outputs that refused the last frame, by name.
    pub failing: Vec<String>,
    /// The special effects, their channels laid over the patch's in every frame sent.
    pub sfx: crate::sfx::Fx,
    pub gear: gear::Gear,
    /// The universes as last made, effects included.
    pub frames: std::collections::BTreeMap<u16, djsugar_light::Frame>,
    /// Steps undo takes back, last last.
    pub undo: Vec<Undo>,
    /// Where home lamps and effect devices stand on the stage, by name.
    pub spots: Vec<spots::Spot>,
    /// The audio, DJ and microphone gear on the stage.
    pub room: Vec<room::Gear>,
    /// The add menu's shelf and what was typed to find gear.
    pub shelf: room::Cat,
    pub query: String,
    /// The thing picked on the stage, and the menu it opened.
    pub sel: Option<spots::Obj>,
    pub menu: Option<spots::Menu>,
    /// The add menu, open where the stage was held.
    pub adding_at: Option<(f32, f32)>,
    /// The handle being dragged.
    pub grip: Option<spots::Grab>,
    /// Moves keep to the grid and hang from the truss.
    pub snap: bool,
    /// Channels of fixtures held from the stage over the show: fixture, channel, value.
    pub holds: Vec<(u16, u16, u8)>,
    /// The most the torch may be lit for the heat and the battery, when that was last read, and its strengths.
    torch_top: (f32, Option<Instant>, i32),
    /// The fixtures as last written, and whether none were ever kept, so a found lamp replaces the starters.
    kept: Vec<(String, Vec<String>)>,
    fresh: bool,
}

/// What the settings page holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setup {
    /// Frames a second sent to the outputs.
    pub fps: u8,
    /// The fastest strobe allowed, 0 to 1 of the fixture's range.
    pub strobe_cap: f32,
    /// Keeps strobes slow and full-white flashes off, for rooms with people sensitive to flicker.
    pub guard: bool,
    /// Lights stay dark until the music plays.
    pub auto_start: bool,
    /// The phone's torch may flash faster than three times a second; the flicker guard overrides it.
    pub fast_torch: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self { fps: 40, strobe_cap: 1.0, guard: false, auto_start: false, fast_torch: false }
    }
}

impl Setup {
    pub const RATES: [u8; 4] = [20, 30, 40, 44];

    /// The strobe a look may use under the cap and the guard.
    pub fn strobe(&self, asked: f32) -> f32 {
        asked.min(if self.guard { self.strobe_cap.min(0.3) } else { self.strobe_cap })
    }

    /// Flashes a second the torch's show plans.
    pub fn torch_rate(&self) -> f32 {
        if self.fast_torch && !self.guard { crate::torchshow::FAST_RATE } else { crate::torchshow::SAFE_RATE }
    }
}

/// Movements a pad lays over the moving heads, in time with the beat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Circle,
    Sweep,
    Tilt,
    Crowd,
}

impl Motion {
    pub const ALL: [Self; 4] = [Self::Circle, Self::Sweep, Self::Tilt, Self::Crowd];

    pub fn name(self) -> &'static str {
        match self {
            Self::Circle => "CIRCLE",
            Self::Sweep => "SWEEP",
            Self::Tilt => "TILT",
            Self::Crowd => "CROWD",
        }
    }

    /// Pan and tilt at `beat` for the `i`th fixture; neighbours move in opposite phase.
    pub fn at(self, beat: f64, i: usize) -> (f32, f32) {
        let phase = if i % 2 == 0 { 0.0 } else { std::f32::consts::PI };
        let a = (beat as f32 / 4.0) * std::f32::consts::TAU + phase;
        match self {
            Self::Circle => (a.cos() * 0.5, a.sin() * 0.4),
            Self::Sweep => (a.sin() * 0.8, -0.2),
            Self::Tilt => (0.0, a.sin() * 0.6),
            Self::Crowd => ((a * 0.5).sin() * 0.3, -0.6),
        }
    }
}

impl Default for Lights {
    fn default() -> Self {
        let mut l = Self {
            patch: Patch::default(),
            script: None,
            style: crate::lightsong::style(),
            groups: vec!["Front".into(), "Back".into(), "Floor".into()],
            only: None,
            picked: None,
            mode: Mode::Auto,
            preset: Preset::Follow,
            hands: Hands::default(),
            master: 1.0,
            blackout: false,
            flash_beat: false,
            scenes: [None; SCENES],
            scene: None,
            outs: Vec::new(),
            lamps_on: true,
            router: Router::default(),
            routed: None,
            nodes: Vec::new(),
            ports: Vec::new(),
            searching: false,
            rig: Rig::default(),
            brands: Vec::new(),
            sets: Vec::new(),
            live: crate::lampshow::Live::new(crate::lampshow::Show::from_text(&crate::store::load_lamp_show())),
            lamp_patch: Patch::default(),
            heard: Vec::new(),
            hearing: false,
            pairing: Vec::new(),
            library: Library::Absent,
            browsing: false,
            adding: false,
            find: String::new(),
            chosen: None,
            typing: None,
            text: String::new(),
            said: Vec::new(),
            mi: MiForm::default(),
            reopened: false,
            reopening: Vec::new(),
            lit: std::collections::HashSet::new(),
            note: String::new(),
            jobs: channel(),
            starters: (0..STARTERS.len()).map(|n| Arc::new(starter(n))).collect(),
            page: 0,
            flat: false,
            orbit: (0.5, 0.35),
            zoom: 1.0,
            zoom_to: 1.0,
            stage_pinch: None,
            looks: Vec::new(),
            music: Music::default(),
            born: crate::clock::now(),
            perform: false,
            console: false,
            lamp_live: false,
            set: Setup::default(),
            motion: None,
            fog: 0.0,
            test: None,
            bank: 0,
            speed: 0.5,
            footer_over: false,
            sent: None,
            failing: Vec::new(),
            sfx: crate::sfx::Fx::load(),
            gear: gear::Gear::load(),
            frames: std::collections::BTreeMap::new(),
            undo: Vec::new(),
            spots: spots::from_rows(&crate::store::load_stage()),
            room: room::from_rows(&crate::store::load_room()),
            shelf: room::Cat::Lights,
            query: String::new(),
            sel: None,
            menu: None,
            adding_at: None,
            grip: None,
            snap: true,
            holds: Vec::new(),
            torch_top: (1.0, None, 1),
            kept: Vec::new(),
            fresh: false,
        };
        // A starting rig: four pars on the front truss, two heads at the back, a strobe and a bar.
        for i in 0..4 {
            l.add_starter(0, [-3.0 + 2.0 * i as f32, 4.0, 1.0], 0);
        }
        l.add_starter(1, [-2.0, 4.5, -1.5], 1);
        l.add_starter(1, [2.0, 4.5, -1.5], 1);
        l.add_starter(2, [0.0, 4.5, -1.5], 1);
        l.add_starter(3, [0.0, 0.2, -2.0], 2);
        l.load_rig();
        l.take_switches(&crate::store::load_lighting());
        l
    }
}

/// HSV to red-green-blue, all 0 to 1.
pub fn hue(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let f = h - h.floor();
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match h as u8 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

impl Lights {
    /// The lighting switches the owner set, as `key=value` lines kept between runs.
    pub fn switches_text(&self) -> String {
        let s = &self.set;
        format!(
            "lamps_on={}\nauto_start={}\nguard={}\nfps={}\nstrobe_cap={:.2}\nfast_torch={}\n",
            u8::from(self.lamps_on),
            u8::from(s.auto_start),
            u8::from(s.guard),
            s.fps,
            s.strobe_cap,
            u8::from(s.fast_torch)
        )
    }

    /// Takes kept switches back; a missing or unreadable line leaves that switch as it is.
    pub fn take_switches(&mut self, text: &str) {
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            let (k, v) = (k.trim(), v.trim());
            let yes = v == "1";
            match k {
                "lamps_on" => self.lamps_on = yes,
                "auto_start" => self.set.auto_start = yes,
                "guard" => self.set.guard = yes,
                "fast_torch" => self.set.fast_torch = yes,
                "fps" => self.set.fps = v.parse().ok().filter(|f| Setup::RATES.contains(f)).unwrap_or(self.set.fps),
                "strobe_cap" => {
                    self.set.strobe_cap = v.parse::<f32>().map_or(self.set.strobe_cap, |c| c.clamp(0.1, 1.0));
                }
                _ => {}
            }
        }
    }

    /// Keeps the switches, so the next launch comes back exactly as the owner left them.
    pub fn keep_switches(&self) {
        crate::store::save_lighting(&self.switches_text());
    }

    /// Lamps to leave untouched now: out of the show and never in it since launch, nor being tested.
    fn quiet_lamps(&mut self) -> Vec<bool> {
        let tested = self.test.and_then(|(lamp, i, _)| lamp.then_some(i));
        for (i, s) in self.sets.iter().enumerate() {
            if s.on || tested == Some(i) {
                self.lit.insert(s.key.clone());
            }
        }
        self.sets.iter().map(|s| !self.lit.contains(&s.key)).collect()
    }

    /// Patches a fixture of a definition at the first free channels, in a new universe when the last is full.
    pub fn add(&mut self, definition: Arc<Definition>, mode: usize, at: [f32; 3], group: usize) -> usize {
        let n = self.patch.fixtures.iter().filter(|f| f.definition.name == definition.name).count() + 1;
        let universe = self.patch.fixtures.iter().map(|f| f.universe).max().unwrap_or(0);
        let name = format!("{} {n}", definition.name);
        let i = self.patch.add(definition, mode, universe, name);
        let f = &mut self.patch.fixtures[i];
        f.position = at;
        f.groups = self.groups.get(group).cloned().into_iter().collect();
        i
    }

    pub fn add_starter(&mut self, n: usize, at: [f32; 3], group: usize) -> usize {
        let d = self.starters[n.min(self.starters.len() - 1)].clone();
        self.add(d, 0, at, group)
    }

    /// Somewhere on the front truss for a fixture just added.
    pub fn next_spot(&self) -> [f32; 3] {
        [-4.0 + (self.patch.fixtures.len() as f32 * 1.3) % 8.0, 4.0, 0.0]
    }

    /// The group a fixture is shown in, by index.
    pub fn group_of(&self, i: usize) -> Option<usize> {
        let first = self.patch.fixtures.get(i)?.groups.first()?;
        self.groups.iter().position(|g| g == first)
    }

    /// Steps a fixture on to the next group.
    pub fn next_group(&mut self, i: usize) {
        let next = self.group_of(i).map_or(0, |g| (g + 1) % self.groups.len().max(1));
        if let (Some(f), Some(g)) = (self.patch.fixtures.get_mut(i), self.groups.get(next)) {
            f.groups = vec![g.clone()];
        }
    }

    /// Gives group `n` a new name, in every fixture as well; an empty name or one taken is refused.
    pub fn rename(&mut self, n: usize, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() || self.groups.iter().any(|g| g == name) || n >= self.groups.len() {
            return false;
        }
        let old = std::mem::replace(&mut self.groups[n], name.to_owned());
        for g in self.patch.fixtures.iter_mut().flat_map(|f| f.groups.iter_mut()) {
            if *g == old {
                name.clone_into(g);
            }
        }
        true
    }

    pub fn add_group(&mut self) {
        let mut n = self.groups.len() + 1;
        while self.groups.iter().any(|g| *g == format!("Group {n}")) {
            n += 1;
        }
        self.groups.push(format!("Group {n}"));
    }

    /// The fixtures whose channels cross another's or run past the universe's end.
    pub fn clashes(&self) -> Vec<usize> {
        let mut out: Vec<usize> = self.patch.clashes().into_iter().flat_map(|(a, b)| [a, b]).collect();
        for (i, f) in self.patch.fixtures.iter().enumerate() {
            if f.address + f.footprint() > 513 {
                out.push(i);
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Moves the picked fixture by universes and channels, kept inside the universe.
    pub fn shift(&mut self, universe: i32, address: i32) {
        if let Some(f) = self.picked.and_then(|i| self.patch.fixtures.get_mut(i)) {
            f.universe = (i32::from(f.universe) + universe).clamp(0, 63) as u16;
            let top = 513 - i32::from(f.footprint());
            f.address = (i32::from(f.address) + address).clamp(1, top.max(1)) as u16;
        }
    }

    /// Puts the picked fixture's first channel at `address` of `universe`, kept inside the universe.
    pub fn place(&mut self, universe: u16, address: u16) {
        if let Some(f) = self.picked.and_then(|i| self.patch.fixtures.get_mut(i)) {
            f.universe = universe;
            f.address = address.clamp(1, 513u16.saturating_sub(f.footprint()).max(1));
        }
    }

    pub fn remove(&mut self) {
        if let Some(i) = self.picked.filter(|&i| i < self.patch.fixtures.len()) {
            self.patch.fixtures.remove(i);
            self.forget_thing(spots::Obj::Fixture(i as u16));
            self.picked = None;
        }
    }

    /// Recalls a scene, or keeps the hands in it when the pad is empty.
    pub fn scene_pad(&mut self, n: usize) {
        match self.scenes[n] {
            Some(h) => self.hands = h,
            None => {
                let mut h = self.hands;
                h.held = [true; 4];
                self.scenes[n] = Some(h);
            }
        }
        self.scene = Some(n);
    }

    /// Each fixture's look for this frame.
    pub fn frame(&mut self, m: Music) {
        self.music = m;
        self.live.step(&m, self.preset);
        let ours = |i: usize| self.only.is_none_or(|g| self.group_of(i) == Some(usize::from(g)));
        let looks = self.looks_of(&self.patch, &ours, Duration::ZERO);
        self.looks = looks;
    }

    /// The looks of a patch due `ahead` from now: the auto show unless manual, the hands over the fixtures
    /// `ours` takes, then the beat flash, the master and blackout.
    /// Whether the `i`th fixture (or lamp zone) is being test-flashed now.
    fn tested(&self, lamps: bool, i: usize) -> bool {
        let Some((lamp, n, since)) = self.test else { return false };
        if lamp != lamps || crate::clock::now().duration_since(since) >= TEST_FOR {
            return false;
        }
        if !lamps {
            return n == i;
        }
        let zones: Vec<usize> = self.rig.lights.iter().map(|l| l.out.zones()).collect();
        let first: usize = zones.iter().take(n).sum();
        (first..first + zones.get(n).copied().unwrap_or(0)).contains(&i)
    }

    /// Lights a fixture, or with `lamp` a lamp, white for a moment.
    pub fn test_flash(&mut self, lamp: bool, i: usize) {
        self.test = Some((lamp, i, crate::clock::now()));
    }

    /// The looks over the next `beats`, at `steps` even moments: what the auto script will send.
    pub fn lanes(&self, beats: f32, steps: usize) -> Vec<Vec<Look>> {
        let beat = 60.0 / self.music.bpm.max(60.0);
        let all = |_: usize| true;
        (0..steps)
            .map(|k| {
                let ahead = Duration::from_secs_f32(beat * beats * k as f32 / steps as f32);
                self.looks_of(&self.patch, &all, ahead)
            })
            .collect()
    }

    fn looks_of(&self, patch: &Patch, ours: &dyn Fn(usize) -> bool, ahead: Duration) -> Vec<Look> {
        let m = self.music.engine(ahead, self.preset);
        let layers = match &self.script {
            _ if self.mode == Mode::Manual => Vec::new(),
            Some(lit) => djsugar_light::script::build(patch, &lit.script.at(m.beat)),
            None => fx::auto(patch, &m),
        };
        let show = fx::Show { layers, manual: Vec::new(), master: 1.0, blackout: false };
        let mut looks = show.looks(patch.fixtures.len(), &m);
        let h = self.hands;
        let hand = Look {
            dimmer: h.dim,
            color: hue(h.hue, h.sat, 1.0),
            pan: h.pan,
            tilt: h.tilt,
            strobe: h.strobe,
            ..Look::default()
        };
        let flash = (1.0 - self.music.beat_in(ahead).rem_euclid(1.0) as f32 * 4.0).max(0.0);
        for (i, look) in looks.iter_mut().enumerate() {
            match self.mode {
                Mode::Manual if ours(i) => *look = hand,
                Mode::Manual => *look = Look { dimmer: 0.0, ..hand },
                Mode::Hybrid if ours(i) => {
                    let [d, c, p, s] = h.held;
                    if d {
                        look.dimmer = h.dim;
                    }
                    if c {
                        look.color = hand.color;
                    }
                    if p {
                        (look.pan, look.tilt) = (h.pan, h.tilt);
                    }
                    if s {
                        look.strobe = h.strobe;
                    }
                }
                Mode::Hybrid | Mode::Auto => {}
            }
            if self.flash_beat && self.music.playing {
                look.dimmer = look.dimmer.max(flash);
            }
            if let Some(m) = self.motion.filter(|_| ours(i)) {
                let beat = self.music.beat_in(ahead) * f64::from(0.25 + self.speed * 1.75);
                (look.pan, look.tilt) = m.at(beat, i);
            }
            look.fog = look.fog.max(self.fog);
            look.strobe = self.set.strobe(look.strobe);
            look.dimmer = (look.dimmer * self.master).clamp(0.0, 1.0);
            if self.tested(std::ptr::eq(patch, &self.lamp_patch), i) {
                *look = Look { dimmer: 1.0, color: [1.0; 3], strobe: 0.0, ..*look };
            }
            if self.blackout || (self.set.auto_start && !self.music.playing && self.test.is_none()) {
                *look = Look { dimmer: 0.0, color: [0.0; 3], strobe: 0.0, ..*look };
            }
        }
        looks
    }

    /// The colour the pixel strips show: the rig's looks averaged, or the home lamps' when nothing is patched.
    fn pixel_colour(&self) -> [f32; 3] {
        let lamps;
        let looks = if self.looks.is_empty() {
            lamps = self.lamp_looks();
            &lamps
        } else {
            &self.looks
        };
        let mut sum = [0.0; 3];
        for l in looks {
            for (s, c) in sum.iter_mut().zip(l.color) {
                *s += c * l.dimmer.clamp(0.0, 1.0);
            }
        }
        sum.map(|s| s / looks.len().max(1) as f32)
    }

    /// Every universe's channels from the looks of this frame.
    pub fn dmx(&self) -> std::collections::BTreeMap<u16, djsugar_light::Frame> {
        self.patch.render(&self.looks)
    }

    /// The outputs offered: Art-Net to all, sACN, each node heard and each USB port seen.
    pub fn offered(&self) -> Vec<Out> {
        let mut v = vec![Out::Broadcast, Out::Sacn];
        v.extend(self.nodes.iter().map(|n| Out::Node(n.ip, n.short_name.clone())));
        v.extend(self.ports.iter().cloned().map(Out::Usb));
        v
    }

    pub fn toggle(&mut self, out: Out) {
        match self.outs.iter().position(|o| *o == out) {
            Some(i) => {
                self.outs.remove(i);
            }
            None => self.outs.push(out),
        }
    }

    /// Lays out the router for the outputs on and the universes patched.
    fn reroute(&mut self, last: u16) {
        let mut router = Router::default();
        let mut usb = 0;
        let mut failed = Vec::new();
        let source = sacn::Source { cid: cid(), name: "DJ Sugar".into(), priority: 100 };
        for out in &self.outs {
            for u in 0..=last {
                let made: std::io::Result<Box<dyn Output>> = match out {
                    Out::Broadcast => artnet::Sender::new(Ipv4Addr::BROADCAST).map(|s| Box::new(s) as _),
                    Out::Node(ip, _) => artnet::Sender::new(*ip).map(|s| Box::new(s) as _),
                    Out::Sacn => sacn::Sender::new(source.clone(), None).map(|s| Box::new(s) as _),
                    Out::Usb(_) if u != usb => continue,
                    Out::Usb(p) => usb::Serial::open(p).map(|s| Box::new(s) as _),
                };
                match made {
                    Ok(o) => router.route(u, o),
                    Err(e) => failed.push(format!("{}: {e}", out.name())),
                }
            }
            if matches!(out, Out::Usb(_)) {
                usb += 1;
            }
        }
        if !failed.is_empty() {
            self.note = failed.join(", ");
        }
        self.router = router;
        self.routed = Some((self.outs.clone(), last));
    }

    /// Asks the network for Art-Net nodes and looks for USB widgets.
    pub fn find_nodes(&mut self) {
        self.ports = usb::ports();
        if self.searching {
            return;
        }
        self.searching = true;
        let tx = self.jobs.0.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Done::Nodes(artnet::discover(Duration::from_secs(1)).unwrap_or_default()));
        });
    }

    /// Asks the network for every make of lamp.
    pub fn find_lamps(&mut self) {
        if self.hearing {
            return;
        }
        self.hearing = true;
        let tx = self.jobs.0.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Done::Heard(home::discover(Duration::from_secs(3))));
        });
    }

    /// Starts on a found lamp: opened at once, or the first thing it asks is typed.
    pub fn start_pairing(&mut self, found: Heard) {
        if found.brand == Brand::Miio {
            self.open_mi(Some(found.ip));
        } else if asks(found.brand).is_empty() {
            self.open_lamp(found, Vec::new());
        } else {
            self.said.clear();
            self.begin_typing(Typing::Secret(found, 0));
        }
    }

    /// A service reached through its cloud with an account's token.
    pub fn start_cloud(&mut self, brand: Brand) {
        let ip = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
        self.start_pairing(Heard { brand, ip, port: 0, id: String::new(), name: String::new() });
    }

    /// Opens the Mi bulb flow at the sign-in, or by hand for a bulb heard at `ip`.
    pub fn open_mi(&mut self, ip: Option<IpAddr>) {
        let region = self.mi.region;
        self.mi = MiForm {
            step: MiStep::Account,
            region,
            ip: ip.map(|i| i.to_string()).unwrap_or_default(),
            ..MiForm::default()
        };
        log::info!("mi bulb: add flow opened{}", ip.map(|i| format!(" for {i}")).unwrap_or_default());
    }

    pub fn close_mi(&mut self) {
        if matches!(self.typing, Some(Typing::Mi(_))) {
            self.typed_end(false);
        }
        let region = self.mi.region;
        self.mi = MiForm { region, ..MiForm::default() };
    }

    /// A box of the flow tapped: the box typed in before keeps its words.
    pub fn mi_box(&mut self, f: MiField) {
        self.typed_end_quiet();
        self.begin_typing(Typing::Mi(f));
    }

    pub fn mi_manual(&mut self) {
        self.typed_end_quiet();
        self.mi.step = MiStep::Manual;
    }

    /// The flow's main button: sign in, send the captcha or code, or open the bulb typed by hand.
    pub fn mi_go(&mut self) {
        if let Some(Typing::Mi(_)) = self.typing {
            self.typed_end_quiet();
        }
        let tx = self.jobs.0.clone();
        let answer = std::mem::take(&mut self.mi.answer);
        match &self.mi.step {
            MiStep::Account => {
                if self.mi.user.is_empty() || self.mi.password.is_empty() {
                    self.note = "Type your Mi account e-mail and password".into();
                    return;
                }
                let region = micloud::Region::ALL[self.mi.region % micloud::Region::ALL.len()];
                let (user, password) = (self.mi.user.clone(), std::mem::take(&mut self.mi.password));
                self.mi.step = MiStep::Busy(format!("Signing in on the {} server", region.name()));
                std::thread::spawn(move || {
                    let got = match micloud::Login::start(&user, &password, region) {
                        Ok((l, step)) => Done::Mi(Some(l), Ok(step)),
                        Err(e) => Done::Mi(None, Err(e.to_string())),
                    };
                    let _ = tx.send(got);
                });
            }
            MiStep::Captcha(..) | MiStep::Code(_) => {
                let Some(mut login) = self.mi.login.take() else {
                    self.mi.step = MiStep::Account;
                    return;
                };
                let code = matches!(self.mi.step, MiStep::Code(_));
                self.mi.step = MiStep::Busy(if code { "Checking the code" } else { "Checking the letters" }.into());
                std::thread::spawn(move || {
                    let got = if code { login.code(&answer) } else { login.captcha(&answer) };
                    let _ = tx.send(Done::Mi(Some(login), got.map_err(|e| e.to_string())));
                });
            }
            MiStep::Manual => {
                let Ok(ip) = self.mi.ip.parse::<IpAddr>() else {
                    self.note = "Type the bulb's address, like 192.168.1.40".into();
                    return;
                };
                if !is_token(&self.mi.token) {
                    self.note = "A token is 32 letters and digits (0-9, a-f)".into();
                    return;
                }
                let token = self.mi.token.clone();
                self.open_mi_bulb(ip, "Mi bulb".into(), token, String::new());
            }
            MiStep::Closed | MiStep::Busy(_) | MiStep::Bulbs => {}
        }
    }

    /// A bulb of the account tapped: opened at the address this network heard it at, else the account's.
    pub fn mi_pick(&mut self, i: usize) {
        let Some(d) = self.mi.bulbs.get(i).cloned() else { return };
        if !d.on_wifi() {
            self.note = format!("{} is a Bluetooth bulb: only a Mi hub reaches it", d.name);
            return;
        }
        let heard = self.heard.iter().find(|h| h.brand == Brand::Miio && h.id == d.did).map(|h| h.ip);
        let Some(ip) = heard.or_else(|| d.ip.parse().ok()) else {
            self.note = format!("{} has no address on this network", d.name);
            return;
        };
        self.open_mi_bulb(ip, d.name, d.token, d.did);
    }

    fn open_mi_bulb(&mut self, ip: IpAddr, name: String, token: String, did: String) {
        self.mi.step = MiStep::Busy(format!("Connecting to {name}"));
        self.spawn_mi(ip, name, token, did);
    }

    fn spawn_mi(&mut self, ip: IpAddr, name: String, token: String, did: String) {
        log::info!("mi bulb: opening {name} at {ip}");
        let tx = self.jobs.0.clone();
        let cloud = self.mi.session.clone().filter(|_| !did.is_empty());
        std::thread::spawn(move || {
            let got = miio::mi_bulb(ip, &name, &token, cloud.map(|c| (c, did.as_str()))).map_err(|e| e.to_string());
            let _ = tx.send(Done::MiBulb([name, ip.to_string(), token, did], got));
        });
    }

    /// The Mi account and bulbs kept from before, read in the background ([`Done::Kept`]): the vault's unsealing
    /// held the first tick.
    fn reopen_mi(&mut self) {
        self.reopened = true;
        let (tx, signed) = (self.jobs.0.clone(), self.mi.session.is_some());
        std::thread::spawn(move || {
            let session = (!signed)
                .then(|| crate::google::open_other("mi_account").and_then(|t| micloud::Session::from_kept(&t)))
                .flatten();
            let _ = tx.send(Done::Kept(session, crate::store::load_mi_bulbs()));
        });
    }

    /// The Mi bulbs added before, opened again in the background, with the account kept for them.
    fn reopen_kept(&mut self, session: Option<micloud::Session>, bulbs: Vec<(String, Vec<String>)>) {
        if self.mi.session.is_none() {
            self.mi.session = session;
        }
        for (name, kept) in bulbs {
            self.reopening.push(name.clone());
            if let [ip, token, rest @ ..] = kept.as_slice()
                && let Ok(ip) = ip.parse()
            {
                let did = rest.first().cloned().unwrap_or_default();
                self.spawn_mi(ip, name, token.clone(), did);
            }
        }
    }

    /// A Mi step come back from the account.
    fn mi_done(&mut self, login: Option<micloud::Login>, got: Result<micloud::Step, String>) {
        self.mi.login = login;
        self.mi.step = match got {
            Ok(micloud::Step::Devices(all)) => {
                let mut lights: Vec<_> = all.into_iter().filter(micloud::CloudDevice::is_light).collect();
                lights.sort_by_key(|d| (!d.on_wifi(), !d.online, d.room.clone(), d.name.clone()));
                log::info!("mi bulb: the account lists {} lights", lights.len());
                self.mi.session = self.mi.login.take().map(|l| l.session());
                if let Some(s) = &self.mi.session
                    && !crate::google::seal_other("mi_account", &s.to_kept())
                {
                    log::info!("mi bulb: the account is kept only until the app closes");
                }
                if lights.is_empty() {
                    self.note = "No lights on this server: try another region".into();
                    MiStep::Account
                } else {
                    self.mi.bulbs = lights;
                    MiStep::Bulbs
                }
            }
            Ok(micloud::Step::Captcha(image)) => match djsugar_engine::cover::decode(&image, 480) {
                Some(c) => {
                    use std::hash::BuildHasher;
                    let key = std::collections::hash_map::RandomState::new().hash_one(&image) | 1;
                    MiStep::Captcha(key, c.width as usize, c.height as usize, c.rgba.into())
                }
                None => {
                    self.note = "The account sent a captcha that could not be shown: try again later".into();
                    MiStep::Account
                }
            },
            Ok(micloud::Step::Code(by)) => MiStep::Code(by),
            Err(e) => {
                log::warn!("mi bulb: sign-in stopped: {e}");
                self.note = format!("Mi account: {e}");
                self.mi.login = None;
                MiStep::Account
            }
        };
    }

    fn open_lamp(&mut self, found: Heard, said: Vec<String>) {
        self.pairing.push(found.brand);
        let tx = self.jobs.0.clone();
        std::thread::spawn(move || {
            let got = connect(&found, &said).map_err(|e| e.to_string());
            let _ = tx.send(Done::Lamps(found.brand, got));
        });
    }

    pub fn add_lamp(&mut self, brand: Brand, lamp: Box<dyn Lamp>) {
        self.first_lamp(brand);
        self.sets.push(crate::lamps::kept_for(lamp.name()));
        self.rig.add(lamp);
        self.brands.push(brand);
        self.relamp();
    }

    pub fn add_torch(&mut self) {
        match home::torch::Torch::open() {
            Some(t) => {
                self.torch_top.2 = t.steps();
                self.add_lamp(Brand::Torch, Box::new(t));
            }
            None => self.note = "This device has no torch".into(),
        }
    }

    pub fn remove_lamp(&mut self, i: usize) {
        if let Some(u) = self.take_lamp(i) {
            self.push(u);
        }
    }

    /// Names lamp `i` anew; an empty name is refused.
    pub fn rename_lamp(&mut self, i: usize, name: &str) -> bool {
        let name: String = name.chars().filter(|c| !c.is_control()).collect();
        let Some(set) = self.sets.get_mut(i).filter(|_| !name.trim().is_empty()) else { return false };
        set.name = name.trim().to_owned();
        crate::lamps::keep(&self.sets);
        true
    }

    /// Changes lamp `i`'s setting and keeps it.
    pub fn set_lamp(&mut self, i: usize, change: impl FnOnce(&mut crate::lamps::Setting)) {
        if let Some(set) = self.sets.get_mut(i) {
            change(set);
            crate::lamps::keep(&self.sets);
        }
    }

    /// The lamp each zone belongs to, in zone order.
    fn zone_owners(&self) -> Vec<usize> {
        self.rig.lights.iter().enumerate().flat_map(|(i, l)| std::iter::repeat_n(i, l.out.zones().max(1))).collect()
    }

    /// Changes the lamp show and keeps it.
    pub fn set_show(&mut self, change: impl FnOnce(&mut crate::lampshow::Show)) {
        change(&mut self.live.show);
        crate::store::save_lamp_show(&self.live.show.to_text());
    }

    /// Each lamp's place in the show and, through the cloud, the fastest strobe its measured way allows.
    fn lamp_places(&self) -> Vec<crate::lampshow::Place> {
        let places = crate::lamps::places(&self.sets);
        self.rig
            .lights
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let (at, of) = places.get(i).copied().flatten().unwrap_or((0, 1));
                let cap = l.out.via_cloud().then(|| 0.5 / l.out.min_gap().max(l.out.latency() / 2).as_secs_f32());
                crate::lampshow::Place { at, of, cap }
            })
            .collect()
    }

    /// Whether a strobe asked for now runs slower on a lamp reached through the cloud.
    pub fn strobe_held_back(&self) -> bool {
        self.lamp_places().iter().any(|p| self.live.strobe_hz(&self.music, p.cap).is_some_and(|(a, r)| r < a))
    }

    /// The lamps' looks due `ahead`: the hands in manual, else the lamp show; held to each lamp's cap and dark for
    /// a lamp out of the show.
    fn lamp_show(&self, owners: &[usize], places: &[crate::lampshow::Place], ahead: Duration) -> Vec<Look> {
        let mut looks = self.looks_of(&self.lamp_patch, &|_| self.only.is_none(), ahead);
        if self.mode != Mode::Manual {
            let beat = self.music.beat_in(ahead);
            let secs = (crate::clock::now().duration_since(self.born) + ahead).as_secs_f64();
            for (z, look) in looks.iter_mut().enumerate() {
                let Some(&place) = owners.get(z).and_then(|&i| places.get(i)) else { continue };
                let tested = self.tested(true, z);
                let dark = self.blackout || (self.set.auto_start && !self.music.playing && self.test.is_none());
                let torch = owners.get(z).and_then(|&i| self.torch_steps(i));
                *look = match (torch, self.live.look(&self.music, beat, secs, place)) {
                    _ if tested => *look,
                    _ if dark => Look { dimmer: 0.0, strobe: 0.0, ..*look },
                    (Some(steps), _) => self.torch_look(steps, ahead),
                    (None, l) => Look { dimmer: (l.dimmer * self.master).clamp(0.0, 1.0), ..l },
                };
            }
        }
        for (look, set) in looks.iter_mut().zip(owners.iter().map(|&i| self.sets.get(i))) {
            match set {
                Some(set) if !set.on => *look = Look { dimmer: 0.0, strobe: 0.0, ..*look },
                Some(set) => look.dimmer = look.dimmer.min(set.cap),
                None => {}
            }
        }
        looks
    }

    /// The strengths of lamp `i` when it is the phone's torch.
    fn torch_steps(&self, i: usize) -> Option<i32> {
        (self.brands.get(i) == Some(&Brand::Torch)).then_some(self.torch_top.2)
    }

    /// The torch due `ahead`: white only, sampled where the beat is heard as it lights, and held to the heat and
    /// the battery.
    fn torch_look(&self, steps: i32, ahead: Duration) -> Look {
        let m = &self.music;
        let beat = m.beat + crate::torchshow::lead(ahead, m.heard) * f64::from(m.bpm) / 60.0;
        let level = crate::torchshow::level(m, beat, steps, self.set.torch_rate()) * self.torch_top.0;
        Look { dimmer: (level * self.master).clamp(0.0, 1.0), color: [1.0; 3], strobe: 0.0, ..Look::default() }
    }

    /// The lamp zone that is the phone's torch, for the stage to draw as the phone.
    pub fn phone_zone(&self) -> Option<usize> {
        let i = self.brands.iter().position(|&b| b == Brand::Torch)?;
        self.zone_owners().iter().position(|&o| o == i)
    }

    /// What each lamp zone shows now, for the stage to draw: dark while the lamps do not follow the show.
    pub fn lamp_looks(&self) -> Vec<Look> {
        let n = self.lamp_patch.fixtures.len();
        if !self.lamps_on || n == 0 {
            return vec![Look::default(); n];
        }
        self.lamp_show(&self.zone_owners(), &self.lamp_places(), Duration::ZERO)
    }

    /// The lamps' zones as pars, so the show lights them as a wash.
    fn relamp(&mut self) {
        let par = self.starters[0].clone();
        let mut p = Patch::default();
        for z in 0..self.rig.zones() {
            p.add(par.clone(), 0, 0, format!("Lamp {z}"));
        }
        self.lamp_patch = p;
    }

    /// Fetches the fixture library the first time, then reads it from where it was kept.
    pub fn open_library(&mut self) {
        self.browsing = true;
        if matches!(self.library, Library::Fetching | Library::Ready(_)) {
            return;
        }
        self.library = Library::Fetching;
        let tx = self.jobs.0.clone();
        std::thread::spawn(move || {
            let got = (|| -> Result<Vec<Definition>, String> {
                let dir = crate::store::dir().ok_or_else(|| "there is nowhere to keep it".to_string())?;
                let dir = dir.join("lights").join("library");
                if !dir.join("fixtures").is_dir() {
                    ofl::fetch(&dir).map_err(|e| e.to_string())?;
                }
                let defs = ofl::load_dir(&dir);
                if defs.is_empty() { Err("no fixtures in it".into()) } else { Ok(defs) }
            })();
            let _ = tx.send(Done::Library(got));
        });
    }

    /// Library fixtures whose maker and model hold every word of the search, at most `most`.
    pub fn hits(&self, most: usize) -> Vec<usize> {
        let Library::Ready(defs) = &self.library else { return Vec::new() };
        let words: Vec<String> = self.find.split_whitespace().map(str::to_lowercase).collect();
        (0..defs.len())
            .filter(|&i| {
                let name = format!("{} {}", defs[i].manufacturer, defs[i].name).to_lowercase();
                words.iter().all(|w| name.contains(w.as_str()))
            })
            .take(most)
            .collect()
    }

    pub fn definition(&self, i: usize) -> Option<&Arc<Definition>> {
        match &self.library {
            Library::Ready(defs) => defs.get(i),
            _ => None,
        }
    }

    /// Patches the library fixture picked, in its mode.
    pub fn add_chosen(&mut self) {
        let Some((i, mode)) = self.chosen else { return };
        if let Some(d) = self.definition(i).cloned() {
            let group = self.only.map_or(0, usize::from);
            self.picked = Some(self.add(d, mode, self.next_spot(), group));
        }
    }

    /// Asks for a fixture package file and patches what it holds.
    pub fn import_gdtf(&mut self) {
        let Some(dir) = crate::store::dir().map(|d| d.join("lights").join("imported")) else {
            self.note = "There is nowhere to keep it".into();
            return;
        };
        let tx = self.jobs.0.clone();
        std::thread::spawn(move || {
            let got = crate::choose::open(&dir, crate::choose::Kind::Fixture).and_then(|p| {
                p.map(|p| std::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| gdtf::parse(&b))).transpose()
            });
            let _ = tx.send(Done::Gdtf(got));
        });
    }

    pub fn begin_typing(&mut self, t: Typing) {
        self.text = match &t {
            Typing::Find => self.find.clone(),
            Typing::Group(n) => self.groups.get(*n).cloned().unwrap_or_default(),
            Typing::Secret(..) => String::new(),
            Typing::Mi(f) => self.mi.get(*f).to_string(),
            Typing::Lamp(i) => self.sets.get(*i).map(|s| s.name.clone()).unwrap_or_default(),
            Typing::Gear(n) => self.gear.field(*n).clone(),
        };
        self.typing = Some(t);
    }

    /// What the words typed do as they change: the library search follows them.
    pub fn typed(&mut self) {
        if self.typing == Some(Typing::Find) {
            self.find.clone_from(&self.text);
            self.chosen = None;
        }
    }

    /// Keeps the words of a Mi box without going on.
    fn typed_end_quiet(&mut self) {
        if let Some(Typing::Mi(f)) = self.typing.take() {
            let text = std::mem::take(&mut self.text);
            self.mi.set(f, text);
        }
    }

    /// Ends the typing: kept, the words are used.
    pub fn typed_end(&mut self, keep: bool) {
        let Some(t) = self.typing.take() else { return };
        let text = std::mem::take(&mut self.text);
        if !keep {
            return;
        }
        match t {
            Typing::Find => {}
            Typing::Mi(f) => {
                self.mi.set(f, text);
                let ready = match f {
                    MiField::User => false,
                    MiField::Password => !self.mi.user.is_empty(),
                    MiField::Answer => true,
                    MiField::Ip => !self.mi.token.is_empty(),
                    MiField::Token => !self.mi.ip.is_empty(),
                };
                if ready {
                    self.mi_go();
                }
            }
            Typing::Group(n) => {
                if !self.rename(n, &text) {
                    self.note = "That name is empty or taken".into();
                }
            }
            Typing::Lamp(i) => {
                if !self.rename_lamp(i, &text) {
                    self.note = "A lamp needs a name".into();
                }
            }
            Typing::Gear(n) => *self.gear.field(n) = text.trim().to_string(),
            Typing::Secret(found, step) => {
                self.said.push(text.trim().to_owned());
                if step + 1 < asks(found.brand).len() {
                    self.typing = Some(Typing::Secret(found, step + 1));
                } else {
                    let said = std::mem::take(&mut self.said);
                    self.open_lamp(found, said);
                }
            }
        }
    }

    fn take_done(&mut self) {
        while let Ok(done) = self.jobs.1.try_recv() {
            match done {
                Done::Nodes(n) => {
                    self.note = format!("{} Art-Net node{} found", n.len(), plural(n.len()));
                    self.nodes = n;
                    self.searching = false;
                }
                Done::Heard(h) => {
                    self.note = format!("{} lamp{} heard", h.len(), plural(h.len()));
                    self.heard = h;
                    self.hearing = false;
                }
                Done::Lamps(brand, got) => {
                    if let Some(i) = self.pairing.iter().position(|&b| b == brand) {
                        self.pairing.remove(i);
                    }
                    let name = brand_name(brand);
                    match got {
                        Ok(lamps) if lamps.is_empty() => self.note = format!("{name}: no lamps"),
                        Ok(lamps) => {
                            self.note = format!("{name}: {} lamp{} added", lamps.len(), plural(lamps.len()));
                            for l in lamps {
                                self.add_lamp(brand, l);
                            }
                        }
                        Err(e) => self.note = format!("{name}: {e}"),
                    }
                }
                Done::Mi(login, got) => self.mi_done(login, got),
                Done::MiBulb([name, ip, token, did], Ok((lamp, route))) => {
                    let again = self.reopening.iter().position(|n| *n == name).map(|k| self.reopening.remove(k));
                    self.add_lamp(Brand::Miio, lamp);
                    if again.is_some() {
                        // Back at launch: joined quietly, lit only by the show if the owner left it in.
                        log::info!("mi bulb: {name} back {route:?}, nothing sent to it until the show asks");
                    } else {
                        log::info!("mi bulb: {name} added {route:?}, test flash");
                        self.test_flash(true, self.rig.lights.len() - 1);
                    }
                    let mut kept = crate::store::load_mi_bulbs();
                    kept.retain(|(n, k)| *n != name && k.first() != Some(&ip));
                    let via = if route == miio::Route::Local { "Wi-Fi" } else { "internet" };
                    self.note = format!("{name}: Connected via {via}");
                    kept.push((name, vec![ip, token, did]));
                    crate::store::save_mi_bulbs(&kept);
                    self.close_mi();
                }
                Done::MiBulb([name, ..], Err(e)) => {
                    log::warn!("mi bulb: {name} did not open: {e}");
                    if matches!(self.mi.step, MiStep::Busy(_)) {
                        self.note = format!("{name}: {e}");
                        self.mi.step = if self.mi.bulbs.is_empty() { MiStep::Manual } else { MiStep::Bulbs };
                    }
                }
                Done::Library(Ok(defs)) => {
                    self.note = format!("{} fixture types", defs.len());
                    self.library = Library::Ready(defs.into_iter().map(Arc::new).collect());
                }
                Done::Library(Err(e)) => self.library = Library::Failed(e),
                Done::Gdtf(Ok(Some(d))) => {
                    self.note = format!("Imported {} {}", d.manufacturer, d.name);
                    let d = Arc::new(d);
                    if let Library::Ready(defs) = &mut self.library {
                        defs.push(d.clone());
                    }
                    self.picked = Some(self.add(d, 0, self.next_spot(), 0));
                }
                Done::Gdtf(Ok(None)) => {}
                Done::Gdtf(Err(e)) => self.note = format!("Could not import it: {e}"),
                Done::Kept(session, bulbs) => self.reopen_kept(session, bulbs),
            }
        }
    }

    /// Takes in work done and sends this frame to the outputs on and to the lamps.
    pub fn tick(&mut self) {
        if !self.reopened {
            self.reopen_mi();
        }
        self.take_done();
        let now = crate::clock::now();
        let gap = Duration::from_secs(1) / u32::from(self.set.fps.max(1));
        // A kill goes out at once, not at the next frame due.
        let due = std::mem::take(&mut self.sfx.urgent) || self.sent.is_none_or(|t| now.duration_since(t) >= gap);
        if due {
            self.sent = Some(now);
            let mut frames = self.dmx();
            self.sfx.tick(now, &mut frames);
            self.gear.lay_pixels(self.pixel_colour(), &mut frames);
            self.lay_holds(&mut frames);
            self.gear.fixes.fix(&mut frames);
            self.frames = frames;
        }
        if !self.outs.is_empty() {
            let patched = self.patch.fixtures.iter().map(|f| f.universe).max().unwrap_or(0);
            let pixels = self.gear.pixels.iter().map(|p| p.universe + p.universes().saturating_sub(1) as u16).max();
            let last = patched.max(self.sfx.last_universe().unwrap_or(0)).max(pixels.unwrap_or(0));
            if self.routed.as_ref().is_none_or(|(o, l)| *o != self.outs || *l != last) {
                self.reroute(last);
            }
            if due {
                let errors = self.router.send(&self.frames, now);
                self.failing = errors.iter().map(ToString::to_string).collect();
                if let Some(e) = errors.first() {
                    self.note = format!("Output: {e}");
                }
            }
        } else if self.routed.is_some() {
            self.router = Router::default();
            self.routed = None;
        }
        if self.brands.contains(&Brand::Torch) && self.torch_top.1.is_none_or(|t| now.duration_since(t).as_secs() >= 2)
        {
            use djsugar_engine::background::{charging, heat_felt};
            let (heat, battery, plugged) = (heat_felt(), crate::ahead::battery(), charging());
            let top = crate::torchshow::budget(heat, battery, plugged);
            if top < self.torch_top.0 {
                self.note = crate::torchshow::held_why(heat, battery, plugged).unwrap_or_default().into();
            }
            self.torch_top = (top, Some(now), self.torch_top.2);
            home::torch::allow_fast(self.set.fast_torch && !self.set.guard);
        }
        if self.lamps_on && !self.rig.lights.is_empty() {
            let (owners, places, quiet) = (self.zone_owners(), self.lamp_places(), self.quiet_lamps());
            let mut rig = std::mem::take(&mut self.rig);
            let clock = now.duration_since(self.born);
            let failed = rig.play_looks_but(now, clock, &|ahead| self.lamp_show(&owners, &places, ahead), &quiet);
            for l in &mut rig.lights {
                if let Some(d) = l.out.newly_measured() {
                    let name = l.out.name().to_lowercase();
                    crate::log::note(&format!(
                        "{name}: lands {} ms after sending, sent that much early",
                        d.as_millis()
                    ));
                }
            }
            self.rig = rig;
            if !failed.is_empty() {
                self.note = format!("No answer from {}", failed.join(", "));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lamp that counts what reaches it.
    struct Counted(Arc<std::sync::atomic::AtomicUsize>);
    impl Lamp for Counted {
        fn name(&self) -> &str {
            "counted"
        }
        fn latency(&self) -> Duration {
            Duration::ZERO
        }
        fn min_gap(&self) -> Duration {
            Duration::ZERO
        }
        fn waits(&self) -> bool {
            false
        }
        fn send(&mut self, _: &[home::Look]) -> std::io::Result<()> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(())
        }
    }

    /// A fresh launch with `kept` switches and one lamp in or out of the show; what reached the lamp.
    fn launched(kept: &str, in_show: bool) -> usize {
        let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut l = Lights::default();
        l.take_switches(kept);
        l.add_lamp(Brand::Miio, Box::new(Counted(sent.clone())));
        l.sets[0].on = in_show;
        for k in 0..4 {
            l.frame(Music { playing: true, bpm: 120.0, beat: f64::from(k), energy: 6, ..Default::default() });
            l.sent = None;
            l.tick();
        }
        sent.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[test]
    fn what_the_owner_switched_off_stays_off_after_a_restart() {
        let was = Lights { lamps_on: false, set: Setup { auto_start: true, ..Setup::default() }, ..Lights::default() };
        let kept = was.switches_text();
        let mut back = Lights::default();
        back.take_switches(&kept);
        assert!(!back.lamps_on && back.set.auto_start, "the switches come back as left: {kept}");
        assert_eq!(launched(&kept, true), 0, "the show was off: nothing is sent to the lamp");
        assert_eq!(launched("", false), 0, "a lamp kept out of the show gets no power or colour at launch");
        assert!(launched("", true) > 0, "a lamp left in the show lights again");
        assert!(launched("lamps_on=1\nfps=999\n", true) > 0, "a bad line leaves the rest");
    }

    #[test]
    fn the_kept_mi_account_and_bulbs_are_read_off_the_first_tick() {
        let mut l = Lights::default();
        l.reopen_mi();
        assert!(l.reopened && l.mi.session.is_none(), "the first tick reads nothing itself");
        let got = l.jobs.1.recv_timeout(Duration::from_secs(5)).expect("the reading comes back as a job");
        let Done::Kept(session, bulbs) = got else { panic!("another job came back") };
        l.reopen_kept(session, bulbs);
        assert!(l.mi.session.is_none(), "none kept in a test");
    }

    #[test]
    fn the_mi_flow_signs_in_from_the_password_box_and_checks_a_typed_token() {
        assert!(is_token("00112233445566778899aabbccddeeff"));
        assert!(!is_token("me@example.com"));
        let mut l = Lights::default();
        l.open_mi(None);
        assert!(matches!(l.mi.step, MiStep::Account));
        assert_eq!(micloud::Region::ALL[l.mi.region], micloud::Region::Europe, "Europe is picked first");
        l.mi_go();
        assert!(matches!(l.mi.step, MiStep::Account), "nothing is sent without the e-mail and password");
        l.begin_typing(Typing::Mi(MiField::User));
        l.text = " me@example.com ".into();
        l.typed_end(true);
        assert_eq!(l.mi.user, "me@example.com");
        assert!(matches!(l.mi.step, MiStep::Account), "the e-mail alone waits for the password");
        l.mi_manual();
        l.mi.ip = "192.0.2.9".into();
        l.begin_typing(Typing::Mi(MiField::Token));
        l.text = "not a token".into();
        l.typed_end(true);
        assert!(matches!(l.mi.step, MiStep::Manual));
        assert!(l.note.contains("32"), "{}", l.note);
        l.close_mi();
        assert!(matches!(l.mi.step, MiStep::Closed) && l.mi.user.is_empty());
        let heard =
            Heard { brand: Brand::Miio, ip: [192, 0, 2, 9].into(), port: 54321, id: "7".into(), name: "Mi 7".into() };
        l.start_pairing(heard);
        assert_eq!((matches!(l.mi.step, MiStep::Account), l.mi.ip.as_str()), (true, "192.0.2.9"));
        assert_eq!(action(Brand::Miio), "ADD");
    }

    #[test]
    fn a_bluetooth_bulb_of_the_account_is_told_and_not_opened() {
        let mut l = Lights::default();
        l.open_mi(None);
        l.mi.bulbs = vec![micloud::CloudDevice {
            name: "Hall".into(),
            model: "yeelink.light.mbulb3".into(),
            did: "blt.3.abc".into(),
            ip: String::new(),
            token: String::new(),
            room: "Hall".into(),
            online: true,
        }];
        l.mi.step = MiStep::Bulbs;
        l.mi_pick(0);
        assert!(matches!(l.mi.step, MiStep::Bulbs));
        assert!(l.note.contains("Bluetooth"), "{}", l.note);
    }

    #[test]
    fn new_fixtures_are_patched_after_each_other_without_a_clash() {
        let l = Lights::default();
        assert_eq!(l.patch.fixtures[0].address, 1);
        assert_eq!(l.patch.fixtures[1].address, 7);
        assert!(l.clashes().is_empty());
    }

    #[test]
    fn a_fixture_moved_over_another_is_told() {
        let mut l = Lights { picked: Some(1), ..Lights::default() };
        l.shift(0, -3);
        assert_eq!(l.clashes(), vec![0, 1]);
    }

    #[test]
    fn a_full_universe_goes_on_in_the_next() {
        let mut l = Lights::default();
        for _ in 0..60 {
            l.add_starter(3, [0.0; 3], 0);
        }
        assert!(l.patch.fixtures.iter().any(|f| f.universe == 1));
        assert!(l.clashes().is_empty());
    }

    #[test]
    fn blackout_puts_every_channel_dark() {
        let mut l = Lights { blackout: true, ..Lights::default() };
        l.frame(Music { playing: true, bpm: 128.0, ..Music::default() });
        assert!(l.looks.iter().all(|k| k.dimmer == 0.0 && k.strobe == 0.0));
        let par = &l.patch.fixtures[0];
        let u = l.dmx()[&par.universe];
        assert!(u[usize::from(par.address) - 1..][..6].iter().all(|&c| c == 0));
    }

    #[test]
    fn hybrid_keeps_the_show_but_a_held_colour_wins() {
        let mut l = Lights { mode: Mode::Hybrid, ..Lights::default() };
        l.hands.hue = 0.33;
        l.hands.sat = 1.0;
        l.hands.held[1] = true;
        let m = Music { playing: true, bpm: 124.0, beat: 8.5, ..Music::default() };
        l.frame(m);
        assert_eq!(l.looks[0].color, hue(0.33, 1.0, 1.0));
        l.mode = Mode::Auto;
        l.frame(m);
        assert_ne!(l.looks[0].color, hue(0.33, 1.0, 1.0));
    }

    #[test]
    fn the_drop_strobes_and_the_beat_pulses() {
        let mut l = Lights::default();
        let m = Music { playing: true, bpm: 128.0, energy: 9, part: Part::Drop, ..Music::default() };
        l.frame(Music { beat: 4.0, ..m });
        let strobe = l.patch.fixtures.iter().position(|f| f.definition.kind == Kind::Strobe).unwrap();
        assert!(l.looks[strobe].strobe > 0.5);
        let on = l.looks[0].dimmer;
        l.frame(Music { beat: 4.9, ..m });
        assert!(l.looks[0].dimmer < on, "brightest on the beat");
    }

    #[test]
    fn flash_on_beat_lights_the_beat_in_manual() {
        let mut l = Lights { mode: Mode::Manual, ..Lights::default() };
        l.hands.dim = 0.0;
        l.flash_beat = true;
        l.frame(Music { playing: true, beat: 2.0, ..Music::default() });
        assert!(l.looks[0].dimmer > 0.9);
        l.frame(Music { playing: true, beat: 2.5, ..Music::default() });
        assert!(l.looks[0].dimmer < 0.01);
    }

    #[test]
    fn an_empty_scene_keeps_the_hands_and_gives_them_back() {
        let mut l = Lights::default();
        l.hands.hue = 0.5;
        l.scene_pad(3);
        l.hands.hue = 0.1;
        l.scene_pad(3);
        assert_eq!(l.hands.hue, 0.5);
    }

    #[test]
    fn a_head_sends_its_position_in_sixteen_bits() {
        let mut l = Lights { mode: Mode::Manual, ..Lights::default() };
        (l.hands.pan, l.hands.tilt) = (1.0, -1.0);
        l.frame(Music::default());
        let h = l.patch.fixtures.iter().find(|f| moves(f)).unwrap();
        let u = l.dmx()[&h.universe];
        let a = usize::from(h.address) - 1;
        assert_eq!(&u[a..a + 4], &[255, 255, 0, 0]);
    }

    #[test]
    fn a_renamed_group_keeps_its_fixtures() {
        let mut l = Lights::default();
        l.begin_typing(Typing::Group(1));
        l.text = "Truss".into();
        l.typed_end(true);
        assert_eq!(l.groups[1], "Truss");
        assert_eq!(l.group_of(4), Some(1));
        assert!(!l.rename(0, "Truss"), "a name taken is refused");
        l.next_group(4);
        assert_eq!(l.patch.fixtures[4].groups, vec!["Floor".to_string()]);
    }

    #[test]
    fn the_library_is_searched_by_maker_and_model() {
        let mut l = Lights::default();
        let def = |maker: &str, name: &str| {
            Arc::new(Definition { manufacturer: maker.into(), name: name.into(), ..starter(0) })
        };
        l.library = Library::Ready(vec![def("Acme", "Spot 7"), def("Acme", "Wash 3"), def("Other", "Spot 9")]);
        l.begin_typing(Typing::Find);
        l.text = "acme spot".into();
        l.typed();
        assert_eq!(l.hits(10), vec![0]);
        l.chosen = Some((0, 0));
        l.add_chosen();
        assert_eq!(l.patch.fixtures.last().unwrap().definition.name, "Spot 7");
    }

    #[test]
    fn a_lamp_that_asks_for_words_is_opened_after_them() {
        let mut l = Lights::default();
        let ip = [192, 0, 2, 1].into();
        l.start_pairing(Heard { brand: Brand::Tapo, ip, port: 80, id: String::new(), name: "Desk".into() });
        for word in ["me@example.com", "secret"] {
            assert!(matches!(l.typing, Some(Typing::Secret(..))));
            l.text = word.into();
            l.typed_end(true);
        }
        assert!(l.typing.is_none());
        assert_eq!(l.pairing, vec![Brand::Tapo]);
    }

    #[test]
    fn an_output_picked_is_routed_and_dropped_again() {
        let mut l = Lights::default();
        l.toggle(Out::Broadcast);
        l.frame(Music::default());
        l.tick();
        assert!(l.routed.is_some());
        l.toggle(Out::Broadcast);
        l.tick();
        assert!(l.routed.is_none());
    }
}
