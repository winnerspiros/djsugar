//! The rest of the room's gear on the stage: speakers from a phone's to a club's line arrays, headphones,
//! DJ decks and mixers, and microphones. Each is a thing to place like a light, tied to the app's real output,
//! deck, controller or input, with the settings it takes there.

use djsugar_engine::Role;
use djsugar_light::place::{Model, Pose};

type V = [f32; 3];

/// The picker's shelves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cat {
    Lights,
    Effects,
    Screens,
    Audio,
    Headphones,
    Dj,
    Mics,
}

impl Cat {
    pub const ALL: [Cat; 7] =
        [Cat::Lights, Cat::Effects, Cat::Screens, Cat::Audio, Cat::Headphones, Cat::Dj, Cat::Mics];

    pub fn label(self) -> &'static str {
        match self {
            Cat::Lights => "LIGHTS",
            Cat::Effects => "EFFECTS",
            Cat::Screens => "SCREENS",
            Cat::Audio => "SPEAKERS",
            Cat::Headphones => "HEADPHONES",
            Cat::Dj => "DJ",
            Cat::Mics => "MICS",
        }
    }
}

/// What a piece of gear does, which says what it can be tied to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    /// Plays an output: a speaker, an amplifier or anything carrying a mix.
    Plays,
    /// Plays the cue mix to the DJ's ears.
    Ears,
    /// Is one of the app's decks, or a controller driving them.
    Deck,
    /// Feeds one of the app's inputs.
    Voice,
}

macro_rules! kinds {
    ($($k:ident: $name:literal, $cat:ident, $job:ident, $model:ident, $scale:literal, $tags:literal;)*) => {
        /// Every piece of gear the picker offers, simplest first on each shelf.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Kind { $($k),* }

        impl Kind {
            pub const ALL: &[Kind] = &[$(Kind::$k),*];

            pub fn name(self) -> &'static str {
                match self { $(Kind::$k => $name),* }
            }

            pub fn cat(self) -> Cat {
                match self { $(Kind::$k => Cat::$cat),* }
            }

            pub fn job(self) -> Job {
                match self { $(Kind::$k => Job::$job),* }
            }

            pub fn model(self) -> Model {
                match self { $(Kind::$k => Model::$model),* }
            }

            /// Its size against its model's, so a phone's speaker is not a PA top's.
            pub fn scale(self) -> f32 {
                match self { $(Kind::$k => $scale),* }
            }

            /// Other words it is found by.
            fn tags(self) -> &'static str {
                match self { $(Kind::$k => $tags),* }
            }

            /// Its name in a kept line.
            pub fn word(self) -> String {
                format!("{self:?}").to_ascii_lowercase()
            }
        }
    };
}

kinds! {
    PhoneSpeaker: "Phone speaker", Audio, Plays, Phone, 1.0, "mobile built in";
    BtSpeaker: "BT speaker", Audio, Plays, Speaker, 0.45, "portable wireless";
    Soundbar: "Soundbar", Audio, Plays, Soundbar, 1.0, "tv home";
    Tv: "TV speakers", Audio, Plays, Soundbar, 0.8, "television hdmi";
    Car: "Car stereo / aux", Audio, Plays, Speaker, 0.5, "aux cable vehicle";
    Bookshelf: "Hi-fi speaker", Audio, Plays, Speaker, 0.7, "stereo 2.0 bookshelf home";
    Centre: "Centre speaker", Audio, Plays, Soundbar, 0.6, "surround 5.1 7.1 center dialogue";
    Surround: "Surround", Audio, Plays, Speaker, 0.55, "surround side rear 5.1 7.1";
    HomeSub: "Home subwoofer", Audio, Plays, Sub, 0.6, "lfe 2.1 5.1 bass";
    PaTop: "PA top", Audio, Plays, Speaker, 1.0, "main full range loudspeaker";
    PaSub: "PA subwoofer", Audio, Plays, Sub, 1.0, "bass low end";
    CardioidSub: "Cardioid sub", Audio, Plays, Sub, 1.1, "bass rear rejection end fired";
    LineArray: "Line array", Audio, Plays, LineArray, 1.0, "flown hang main";
    Fill: "Fill speaker", Audio, Plays, Speaker, 0.7, "front fill out fill lip";
    DelayTower: "Delay tower", Audio, Plays, LineArray, 0.7, "delay far field";
    Wedge: "Floor wedge", Audio, Plays, Wedge, 1.0, "stage monitor foldback";
    BoothMonitor: "Booth monitor", Audio, Plays, Monitor, 1.0, "dj monitor studio";
    Amp: "Amplifier", Audio, Plays, Rack, 1.0, "power amp";
    Processor: "DSP processor", Audio, Plays, Rack, 0.6, "dsp crossover controller";
    Console: "Mixing console", Audio, Plays, Console, 1.0, "foh desk front of house";
    StageBox: "Stage box", Audio, Plays, Rack, 0.8, "snake digital";
    DjHeadphones: "DJ headphones", Headphones, Ears, Headphones, 1.0, "cue over ear cans";
    StudioHeadphones: "Studio headphones", Headphones, Ears, Headphones, 1.05, "cue over ear closed";
    WiredEarbuds: "Wired earbuds", Headphones, Ears, Earbuds, 1.0, "in ear cue";
    UsbHeadphones: "USB headphones", Headphones, Ears, Headphones, 0.95, "usb c cue";
    BtHeadphones: "BT headphones", Headphones, Ears, Headphones, 0.95, "wireless cue";
    BtEarbuds: "BT earbuds", Headphones, Ears, Earbuds, 0.9, "wireless true cue";
    Iem: "In-ear monitors", Headphones, Ears, Earbuds, 1.0, "iem custom cue pack";
    Turntable: "Turntable", Dj, Deck, Turntable, 1.0, "vinyl record deck dvs";
    MediaPlayer: "Media player", Dj, Deck, Player, 1.0, "usb deck cdj";
    DjMixer: "DJ mixer", Dj, Deck, Mixer, 1.0, "club mixer";
    DjController: "DJ controller", Dj, Deck, Controller, 1.0, "all in one midi";
    Laptop: "Laptop", Dj, Deck, Laptop, 1.0, "computer app";
    AppPhone: "Phone running the app", Dj, Deck, Phone, 1.0, "mobile";
    BoothTable: "Booth table", Dj, Deck, Table, 1.0, "dj booth desk";
    WiredMic: "Wired microphone", Mics, Voice, Mic, 1.0, "vocal handheld xlr";
    WirelessMic: "Wireless microphone", Mics, Voice, Mic, 1.0, "radio handheld";
    Receiver: "Wireless receiver", Mics, Voice, Rack, 0.6, "radio mic receiver";
    HeadsetMic: "Headset microphone", Mics, Voice, Headset, 1.0, "head worn";
}

impl Kind {
    pub fn from_word(w: &str) -> Option<Kind> {
        Kind::ALL.iter().copied().find(|k| k.word() == w)
    }

    /// Whether `query` finds it: every word of it in its name, shelf or tags.
    pub fn found_by(self, query: &str) -> bool {
        let hay = format!("{} {} {}", self.name(), self.cat().label(), self.tags()).to_ascii_lowercase();
        query.split_whitespace().all(|w| hay.contains(&w.to_ascii_lowercase()))
    }

    /// How high it usually stands, metres: on a stand, a table, the floor or flown.
    pub fn height(self) -> f32 {
        match self {
            Kind::LineArray => 5.0,
            Kind::DelayTower => 4.0,
            Kind::PaTop => 2.0,
            Kind::Fill | Kind::Bookshelf | Kind::Surround => 1.1,
            Kind::BoothMonitor => 1.1,
            Kind::BtSpeaker | Kind::Soundbar | Kind::Tv | Kind::Centre | Kind::Car | Kind::PhoneSpeaker => 0.8,
            Kind::WiredMic | Kind::WirelessMic | Kind::HeadsetMic => 1.5,
            Kind::BoothTable | Kind::HomeSub | Kind::PaSub | Kind::CardioidSub | Kind::Wedge | Kind::Console => 0.0,
            _ if self.job() == Job::Deck || self.job() == Job::Ears => 0.95,
            _ => 0.8,
        }
    }

    /// Low-end only: a sub takes the crossover's lows, the rest its highs.
    pub fn is_sub(self) -> bool {
        matches!(self, Kind::HomeSub | Kind::PaSub | Kind::CardioidSub)
    }

    /// The spread a speaker covers, across and up and down in radians, and how far it carries in metres;
    /// none for gear that does not sound into the room.
    pub fn coverage(self) -> Option<(f32, f32, f32)> {
        let d = f32::to_radians;
        Some(match self {
            Kind::PhoneSpeaker => (d(120.0), d(120.0), 1.5),
            Kind::BtSpeaker | Kind::Car => (d(120.0), d(80.0), 4.0),
            Kind::Soundbar | Kind::Tv | Kind::Centre => (d(110.0), d(50.0), 5.0),
            Kind::Bookshelf | Kind::Surround => (d(90.0), d(60.0), 6.0),
            Kind::PaTop => (d(90.0), d(50.0), 25.0),
            Kind::LineArray => (d(100.0), d(15.0), 60.0),
            Kind::DelayTower => (d(90.0), d(15.0), 35.0),
            Kind::Fill => (d(100.0), d(40.0), 8.0),
            Kind::Wedge => (d(60.0), d(40.0), 3.0),
            Kind::BoothMonitor => (d(90.0), d(60.0), 3.0),
            Kind::HomeSub | Kind::PaSub => (d(360.0), d(180.0), 20.0),
            Kind::CardioidSub => (d(180.0), d(180.0), 25.0),
            _ => return None,
        })
    }
}

/// Which of an output pair's two channels a speaker plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Both,
    Left,
    Right,
    /// Both summed to one, as a sub or a single box plays.
    Mono,
}

impl Side {
    const ALL: [Side; 4] = [Side::Both, Side::Left, Side::Right, Side::Mono];

    pub fn label(self) -> &'static str {
        match self {
            Side::Both => "L+R",
            Side::Left => "L",
            Side::Right => "R",
            Side::Mono => "Mono",
        }
    }

    fn word(self) -> &'static str {
        match self {
            Side::Both => "lr",
            Side::Left => "l",
            Side::Right => "r",
            Side::Mono => "m",
        }
    }
}

/// What a piece of gear is tied to in the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bind {
    None,
    /// An output mix on a device's channel pair, one or both of its sides.
    Out {
        role: Role,
        pair: u16,
        side: Side,
    },
    /// One of the app's decks, from 0.
    Deck(u8),
    /// A connected controller, by its port's name.
    Controller(String),
    /// One of the engine's inputs, by its place among them: 0 is the microphone, then the auxiliaries.
    Input(u8),
}

impl Bind {
    fn word(&self) -> String {
        match self {
            Bind::None => "-".into(),
            Bind::Out { role, pair, side } => format!("out:{}:{pair}:{}", role.name(), side.word()),
            Bind::Deck(d) => format!("deck:{d}"),
            Bind::Controller(p) => format!("ctl:{p}"),
            Bind::Input(i) => format!("in:{i}"),
        }
    }

    fn from_word(w: &str) -> Bind {
        let f: Vec<&str> = w.splitn(4, ':').collect();
        let at = |i: usize| f.get(i).copied().unwrap_or("");
        match at(0) {
            "out" => {
                let role = Role::from_name(at(1));
                let pair = at(2).parse().ok();
                let side = Side::ALL.into_iter().find(|s| s.word() == at(3));
                match (role, pair, side) {
                    (Some(role), Some(pair), Some(side)) => Bind::Out { role, pair, side },
                    _ => Bind::None,
                }
            }
            "deck" => at(1).parse().map_or(Bind::None, Bind::Deck),
            "ctl" => Bind::Controller(w[4..].to_string()),
            "in" => at(1).parse().map_or(Bind::None, Bind::Input),
            _ => Bind::None,
        }
    }
}

/// A speaker's or input's own settings, kept with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tune {
    pub gain_db: f32,
    pub delay_ms: f32,
    /// Where lows part from highs, Hz; 0 plays the full range.
    pub crossover: f32,
    pub flipped: bool,
    pub limiter: bool,
    /// A microphone's gate threshold, dB; at the floor, open.
    pub gate_db: f32,
    /// A microphone's low cut, Hz; 0 for none.
    pub low_cut: f32,
    /// How much of a microphone goes to the booth monitor, 0 to 1.
    pub monitor: f32,
}

impl Default for Tune {
    fn default() -> Self {
        Tune {
            gain_db: 0.0,
            delay_ms: 0.0,
            crossover: 0.0,
            flipped: false,
            limiter: true,
            gate_db: -80.0,
            low_cut: 0.0,
            monitor: 0.0,
        }
    }
}

/// The lows a sub is given and the highs its tops keep, Hz, when a layout splits them.
pub const SPLIT: f32 = 90.0;
/// The most a speaker is held back, ms: the engine's own limit for an output.
pub const MAX_DELAY_MS: f32 = 1000.0;

impl Tune {
    fn words(&self) -> String {
        format!(
            "{:.1}:{:.2}:{:.0}:{}:{}:{:.0}:{:.0}:{:.2}",
            self.gain_db,
            self.delay_ms,
            self.crossover,
            u8::from(self.flipped),
            u8::from(self.limiter),
            self.gate_db,
            self.low_cut,
            self.monitor
        )
    }

    fn from_words(w: &str) -> Tune {
        let v: Vec<f32> = w.split(':').map(|x| x.parse().unwrap_or(f32::NAN)).collect();
        let d = Tune::default();
        let at = |i: usize, or: f32| v.get(i).copied().filter(|x| x.is_finite()).unwrap_or(or);
        Tune {
            gain_db: at(0, d.gain_db).clamp(-40.0, 12.0),
            delay_ms: at(1, d.delay_ms).clamp(0.0, MAX_DELAY_MS),
            crossover: at(2, d.crossover).clamp(0.0, 400.0),
            flipped: at(3, 0.0) > 0.5,
            limiter: at(4, 1.0) > 0.5,
            gate_db: at(5, d.gate_db).clamp(-80.0, 0.0),
            low_cut: at(6, d.low_cut).clamp(0.0, 300.0),
            monitor: at(7, d.monitor).clamp(0.0, 1.0),
        }
    }
}

/// One piece of gear on the stage.
#[derive(Clone, Debug, PartialEq)]
pub struct Gear {
    pub kind: Kind,
    pub name: String,
    pub at: V,
    pub pose: Pose,
    pub bind: Bind,
    pub tune: Tune,
}

impl Gear {
    /// A new piece of `kind` at `at`, tied to what it most likely is: speakers to the main mix, ears to the
    /// cue, a deck to the first deck, a microphone to the microphone input.
    pub fn new(kind: Kind, name: &str, at: V) -> Gear {
        let bind = match kind.job() {
            Job::Plays if kind == Kind::BoothMonitor => Bind::Out { role: Role::Booth, pair: 0, side: Side::Both },
            Job::Plays if kind == Kind::Wedge => Bind::Out { role: Role::Booth, pair: 0, side: Side::Mono },
            Job::Plays => {
                Bind::Out { role: Role::Master, pair: 0, side: if kind.is_sub() { Side::Mono } else { Side::Both } }
            }
            Job::Ears => Bind::Out { role: Role::Headphones, pair: 0, side: Side::Both },
            Job::Deck if matches!(kind, Kind::DjMixer | Kind::BoothTable | Kind::Laptop | Kind::AppPhone) => Bind::None,
            Job::Deck => Bind::Deck(0),
            Job::Voice => Bind::Input(0),
        };
        let crossover = if kind.is_sub() { SPLIT } else { 0.0 };
        let tune = Tune { crossover, ..Tune::default() };
        let pose = Pose { scale: kind.scale(), ..Pose::default() };
        Gear { kind, name: name.to_string(), at, pose, bind, tune }
    }

    /// The gear as a kept line: its name, then kind, place, pose, binding and settings.
    pub fn row(&self) -> (String, Vec<String>) {
        let p = self.at.map(|v| format!("{v:.3}"));
        let v = vec![
            self.kind.word(),
            p[0].clone(),
            p[1].clone(),
            p[2].clone(),
            self.pose.token(),
            self.bind.word(),
            self.tune.words(),
        ];
        (self.name.clone(), v)
    }

    pub fn from_row(name: &str, v: &[String]) -> Option<Gear> {
        let kind = Kind::from_word(v.first()?)?;
        let num = |i: usize| v.get(i)?.parse::<f32>().ok().filter(|x| x.is_finite());
        let pose = v.get(4).and_then(|t| Pose::from_token(t)).unwrap_or_default();
        let bind = v.get(5).map_or(Bind::None, |w| Bind::from_word(w));
        let tune = v.get(6).map_or_else(Tune::default, |w| Tune::from_words(w));
        Some(Gear { kind, name: name.to_string(), at: [num(1)?, num(2)?, num(3)?], pose, bind, tune })
    }

    /// The model it is drawn as: its own pick, or its kind's.
    pub fn model(&self) -> Model {
        self.pose.model.unwrap_or(self.kind.model())
    }

    /// Where it sounds toward, in the room.
    pub fn facing(&self) -> V {
        self.pose.turn([0.0, 0.0, 1.0])
    }
}

/// The gear as kept rows.
pub fn rows(all: &[Gear]) -> Vec<(String, Vec<String>)> {
    all.iter().map(Gear::row).collect()
}

/// The gear back from kept rows; unreadable ones are dropped.
pub fn from_rows(rows: &[(String, Vec<String>)]) -> Vec<Gear> {
    rows.iter().filter_map(|(n, v)| Gear::from_row(n, v)).collect()
}

/// A name for another of `kind` among `all`: its kind's name and the next number.
pub fn fresh_name(all: &[Gear], kind: Kind) -> String {
    let n = all.iter().filter(|g| g.kind == kind).count() + 1;
    format!("{} {n}", kind.name())
}

/// Sound's speed in air at room temperature, metres a second.
const SOUND: f32 = 343.0;
/// What a delayed speaker waits past the main sound's arrival, ms, so the ear still hears the main first.
const PRECEDENCE_MS: f32 = 8.0;

/// How long a fill or delay speaker should wait so its sound and the mains' arrive together: the mains'
/// extra path over it, plus a little so the mains still lead; zero for a main itself or with no mains.
pub fn suggested_delay_ms(all: &[Gear], i: usize) -> f32 {
    let Some(g) = all.get(i) else { return 0.0 };
    if !matches!(g.kind, Kind::Fill | Kind::DelayTower | Kind::Surround | Kind::Centre) {
        return 0.0;
    }
    let main = |k: Kind| matches!(k, Kind::PaTop | Kind::LineArray | Kind::Bookshelf);
    let near = all
        .iter()
        .filter(|m| main(m.kind))
        .map(|m| ((m.at[0] - g.at[0]).powi(2) + (m.at[1] - g.at[1]).powi(2) + (m.at[2] - g.at[2]).powi(2)).sqrt())
        .min_by(f32::total_cmp);
    match near {
        Some(d) if g.kind == Kind::DelayTower || g.kind == Kind::Fill => d / SOUND * 1000.0 + PRECEDENCE_MS,
        Some(d) => d / SOUND * 1000.0,
        None => 0.0,
    }
}

/// The hold-back each output's speakers ask for, ms, by role and pair: the most any of them is given, as the
/// engine holds a whole output back.
pub fn held_back(all: &[Gear], role: Role, pair: u16) -> f32 {
    all.iter()
        .filter(|g| matches!(g.bind, Bind::Out { role: r, pair: p, .. } if r == role && p == pair))
        .map(|g| g.tune.delay_ms)
        .fold(0.0, f32::max)
}

/// The room layouts a tap places and ties at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Stereo,
    TwoOne,
    FiveOne,
    SevenOne,
    ClubPa,
}

impl Layout {
    pub const ALL: [Layout; 5] = [Layout::Stereo, Layout::TwoOne, Layout::FiveOne, Layout::SevenOne, Layout::ClubPa];

    pub fn label(self) -> &'static str {
        match self {
            Layout::Stereo => "STEREO",
            Layout::TwoOne => "2.1",
            Layout::FiveOne => "5.1",
            Layout::SevenOne => "7.1",
            Layout::ClubPa => "CLUB PA",
        }
    }

    /// The gear it places, each aimed at the listener and tied to its channel: surround channels go in the
    /// usual order across a multichannel device's pairs (front left and right, centre and LFE, sides, rears).
    pub fn gear(self, room: V) -> Vec<Gear> {
        let [w, _, d] = room;
        let ear = [0.0, 1.1, d * 0.1];
        let around = |deg: f32, r: f32, y: f32| {
            let a = deg.to_radians();
            [ear[0] + a.sin() * r, y, ear[2] - a.cos() * r]
        };
        let out = |pair: u16, side: Side| Bind::Out { role: Role::Master, pair, side };
        let mut v: Vec<(Kind, &str, V, Bind)> = Vec::new();
        let home = |v: &mut Vec<(Kind, &'static str, V, Bind)>, sub: bool| {
            v.push((Kind::Bookshelf, "Front left", around(-30.0, 2.6, 1.0), out(0, Side::Left)));
            v.push((Kind::Bookshelf, "Front right", around(30.0, 2.6, 1.0), out(0, Side::Right)));
            if sub {
                v.push((Kind::HomeSub, "Subwoofer", around(-45.0, 2.8, 0.0), out(0, Side::Mono)));
            }
        };
        match self {
            Layout::Stereo => home(&mut v, false),
            Layout::TwoOne => home(&mut v, true),
            Layout::FiveOne | Layout::SevenOne => {
                home(&mut v, false);
                v.push((Kind::Centre, "Centre", around(0.0, 2.6, 0.7), out(1, Side::Left)));
                v.push((Kind::HomeSub, "LFE", around(-45.0, 2.8, 0.0), out(1, Side::Right)));
                let (side, rear) = if self == Layout::SevenOne { (90.0, 150.0) } else { (110.0, 0.0) };
                v.push((Kind::Surround, "Surround left", around(-side, 2.2, 1.2), out(2, Side::Left)));
                v.push((Kind::Surround, "Surround right", around(side, 2.2, 1.2), out(2, Side::Right)));
                if self == Layout::SevenOne {
                    v.push((Kind::Surround, "Rear left", around(-rear, 2.2, 1.2), out(3, Side::Left)));
                    v.push((Kind::Surround, "Rear right", around(rear, 2.2, 1.2), out(3, Side::Right)));
                }
            }
            Layout::ClubPa => {
                let front = -d * 0.32;
                let x = w * 0.36;
                v.push((Kind::PaTop, "Main left", [-x, 2.2, front], out(0, Side::Left)));
                v.push((Kind::PaTop, "Main right", [x, 2.2, front], out(0, Side::Right)));
                v.push((Kind::CardioidSub, "Sub left", [-x, 0.0, front], out(0, Side::Mono)));
                v.push((Kind::CardioidSub, "Sub right", [x, 0.0, front], out(0, Side::Mono)));
                let booth = Bind::Out { role: Role::Booth, pair: 0, side: Side::Left };
                v.push((Kind::BoothMonitor, "Booth left", [-1.1, 1.1, front - 1.0], booth.clone()));
                let booth = Bind::Out { role: Role::Booth, pair: 0, side: Side::Right };
                v.push((Kind::BoothMonitor, "Booth right", [1.1, 1.1, front - 1.0], booth));
                v.push((Kind::BoothTable, "Booth", [0.0, 0.0, front - 1.4], Bind::None));
                v.push((Kind::DjMixer, "Mixer", [0.0, 0.95, front - 1.4], Bind::None));
                v.push((Kind::MediaPlayer, "Deck 1", [-0.55, 0.95, front - 1.4], Bind::Deck(0)));
                v.push((Kind::MediaPlayer, "Deck 2", [0.55, 0.95, front - 1.4], Bind::Deck(1)));
                v.push((Kind::DjHeadphones, "Headphones", [0.25, 0.97, front - 1.15], out(0, Side::Both)));
                if let Some(h) = v.last_mut() {
                    h.3 = Bind::Out { role: Role::Headphones, pair: 0, side: Side::Both };
                }
            }
        }
        let crowd = if self == Layout::ClubPa { [0.0, 1.6, d * 0.2] } else { ear };
        v.into_iter()
            .map(|(k, name, at, bind)| {
                let mut g = Gear::new(k, name, at);
                g.bind = bind;
                let faces_crowd = matches!(k.job(), Job::Plays) && k != Kind::BoothMonitor;
                let to = if faces_crowd { crowd } else { [0.0, at[1], at[2] + 5.0] };
                let to = if k == Kind::BoothMonitor { [0.0, 1.6, at[2] - 0.6] } else { to };
                g.pose.yaw = (to[0] - at[0]).atan2(to[2] - at[2]).rem_euclid(std::f32::consts::TAU);
                g
            })
            .collect()
    }
}

/// The settings a picked piece of gear shows on its control page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Knob {
    Gain,
    Delay,
    Crossover,
    Gate,
    LowCut,
    Monitor,
}

/// Each knob's step, its smallest and largest.
pub fn knob_range(k: Knob) -> (f32, f32, f32) {
    match k {
        Knob::Gain => (1.0, -40.0, 12.0),
        Knob::Delay => (0.5, 0.0, MAX_DELAY_MS),
        Knob::Crossover => (10.0, 0.0, 400.0),
        Knob::Gate => (2.0, -80.0, 0.0),
        Knob::LowCut => (10.0, 0.0, 300.0),
        Knob::Monitor => (0.05, 0.0, 1.0),
    }
}

impl Tune {
    pub fn get(&self, k: Knob) -> f32 {
        match k {
            Knob::Gain => self.gain_db,
            Knob::Delay => self.delay_ms,
            Knob::Crossover => self.crossover,
            Knob::Gate => self.gate_db,
            Knob::LowCut => self.low_cut,
            Knob::Monitor => self.monitor,
        }
    }

    /// Stepped `by` steps, kept in range.
    pub fn step(&mut self, k: Knob, by: i8) {
        let (step, lo, hi) = knob_range(k);
        let v = (self.get(k) + step * f32::from(by)).clamp(lo, hi);
        match k {
            Knob::Gain => self.gain_db = v,
            Knob::Delay => self.delay_ms = v,
            Knob::Crossover => self.crossover = v,
            Knob::Gate => self.gate_db = v,
            Knob::LowCut => self.low_cut = v,
            Knob::Monitor => self.monitor = v,
        }
    }
}

/// The knobs a kind of gear has.
pub fn knobs(k: Kind) -> &'static [Knob] {
    match k.job() {
        Job::Plays => &[Knob::Gain, Knob::Delay, Knob::Crossover],
        Job::Voice => &[Knob::Gate, Knob::LowCut, Knob::Monitor],
        Job::Ears | Job::Deck => &[],
    }
}

/// The next binding of the ones gear of its job can take: through each output's pairs and sides, the decks,
/// the controllers connected, or the inputs.
pub fn next_bind(g: &Gear, outs: &[(Role, u16)], controllers: &[String], by: i32) -> Bind {
    let mut all = vec![Bind::None];
    match g.kind.job() {
        Job::Plays | Job::Ears => {
            for &(role, pair) in outs {
                let sides: &[Side] = if g.kind.job() == Job::Ears { &[Side::Both] } else { &Side::ALL };
                all.extend(sides.iter().map(|&side| Bind::Out { role, pair, side }));
            }
        }
        Job::Deck => {
            all.extend((0..4).map(Bind::Deck));
            all.extend(controllers.iter().cloned().map(Bind::Controller));
        }
        Job::Voice => all.extend((0..9).map(Bind::Input)),
    }
    let now = all.iter().position(|b| *b == g.bind).unwrap_or(0) as i32;
    all[(now + by).rem_euclid(all.len() as i32) as usize].clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gear_kept_reads_back_the_same() {
        let mut g = Gear::new(Kind::DelayTower, "Delay 1", [1.0, 4.0, 12.5]);
        g.tune.delay_ms = 36.5;
        g.bind = Bind::Out { role: Role::Master, pair: 2, side: Side::Right };
        let back = from_rows(&rows(std::slice::from_ref(&g)));
        assert_eq!(back, vec![g]);
        let c = Gear { bind: Bind::Controller("DDJ:1".into()), ..Gear::new(Kind::DjController, "C", [0.0; 3]) };
        assert_eq!(from_rows(&rows(std::slice::from_ref(&c))), vec![c]);
    }

    #[test]
    fn the_picker_finds_gear_by_any_of_its_words() {
        assert!(Kind::CardioidSub.found_by("bass"));
        assert!(Kind::Surround.found_by("7.1"));
        assert!(Kind::Iem.found_by("in-ear"));
        assert!(!Kind::Turntable.found_by("speaker"));
        assert!(Kind::ALL.iter().all(|k| k.found_by("")));
    }

    #[test]
    fn a_five_one_layout_puts_each_channel_on_its_own_side_of_the_pairs() {
        let g = Layout::FiveOne.gear([10.0, 4.0, 10.0]);
        assert_eq!(g.len(), 6);
        let at = |name: &str| g.iter().find(|x| x.name == name).unwrap().bind.clone();
        assert_eq!(at("Centre"), Bind::Out { role: Role::Master, pair: 1, side: Side::Left });
        assert_eq!(at("LFE"), Bind::Out { role: Role::Master, pair: 1, side: Side::Right });
        assert_eq!(at("Surround right"), Bind::Out { role: Role::Master, pair: 2, side: Side::Right });
        assert_eq!(Layout::SevenOne.gear([10.0, 4.0, 10.0]).len(), 8);
    }

    #[test]
    fn a_layout_aims_its_speakers_at_the_listener() {
        let g = Layout::Stereo.gear([10.0, 4.0, 10.0]);
        let ear = [0.0, 1.1, 1.0];
        for s in &g {
            let f = s.facing();
            let to = [ear[0] - s.at[0], ear[2] - s.at[2]];
            assert!(f[0] * to[0] + f[2] * to[1] > 0.0, "{} faces away", s.name);
        }
    }

    #[test]
    fn a_delay_tower_waits_for_the_mains_sound_to_reach_it() {
        let mut all =
            vec![Gear::new(Kind::PaTop, "Main", [0.0, 2.0, 0.0]), Gear::new(Kind::DelayTower, "D", [0.0, 2.0, 34.3])];
        let ms = suggested_delay_ms(&all, 1);
        assert!((ms - (100.0 + PRECEDENCE_MS)).abs() < 0.1);
        assert_eq!(suggested_delay_ms(&all, 0), 0.0);
        all[1].tune.delay_ms = ms;
        assert_eq!(held_back(&all, Role::Master, 0), ms);
    }

    #[test]
    fn binding_steps_through_what_the_gear_can_take() {
        let g = Gear::new(Kind::PaTop, "Main", [0.0; 3]);
        let outs = [(Role::Master, 0), (Role::Booth, 0)];
        let b = next_bind(&g, &outs, &[], 1);
        assert_eq!(b, Bind::Out { role: Role::Master, pair: 0, side: Side::Left });
        let mic = Gear::new(Kind::WiredMic, "Mic", [0.0; 3]);
        assert_eq!(next_bind(&mic, &outs, &[], 1), Bind::Input(1));
        let deck = Gear::new(Kind::Turntable, "TT", [0.0; 3]);
        assert_eq!(next_bind(&deck, &outs, &["Pad".into()], -2), Bind::Controller("Pad".into()));
    }

    #[test]
    fn a_knob_stays_in_its_range() {
        let mut t = Tune::default();
        t.step(Knob::Gain, 100);
        assert_eq!(t.gain_db, 12.0);
        t.step(Knob::Delay, -3);
        assert_eq!(t.delay_ms, 0.0);
    }
}
