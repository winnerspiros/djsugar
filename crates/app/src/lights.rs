//! The rig and its show: fixtures patched into DMX universes, groups, and each frame's looks worked out
//! from the music (auto), the hands on the controls (manual), or both with the hands on top (hybrid).

use std::net::UdpSocket;
use std::time::Duration;

/// What a fixture is, which says how many channels it takes and what they mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Dimmer, red, green, blue, white, strobe.
    Par,
    /// Pan, tilt (16-bit each), dimmer, red, green, blue, strobe, speed.
    Head,
    /// Dimmer, rate.
    Strobe,
    /// Dimmer then four red-green-blue cells.
    Bar,
}

impl Kind {
    pub const ALL: [Self; 4] = [Self::Par, Self::Head, Self::Strobe, Self::Bar];

    pub fn channels(self) -> u16 {
        match self {
            Self::Par => 6,
            Self::Head => 10,
            Self::Strobe => 2,
            Self::Bar => 13,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Par => "Par",
            Self::Head => "Moving head",
            Self::Strobe => "Strobe",
            Self::Bar => "LED bar",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Par => "PAR",
            Self::Head => "HEAD",
            Self::Strobe => "STROBE",
            Self::Bar => "BAR",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fixture {
    pub name: String,
    pub kind: Kind,
    /// Universe from 0, first channel from 1.
    pub universe: u16,
    pub address: u16,
    pub group: u8,
    /// Where it hangs in the room, in metres: across, up, and from the back wall toward the floor's front.
    pub at: [f32; 3],
}

/// A node that answered a search on the network.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub name: String,
    pub ip: [u8; 4],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Auto,
    Manual,
    /// The show runs and whatever the hands hold wins.
    Hybrid,
}

/// The auto show's character; `Follow` picks one from the tempo and energy heard.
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

    /// The one to play for a tempo and an energy of 1 to 10 (0 unknown).
    fn chosen(self, bpm: f32, energy: u8) -> Self {
        if self != Self::Follow {
            return self;
        }
        match (bpm, energy) {
            (b, _) if b > 0.0 && b < 105.0 => Self::Lounge,
            (_, e) if e >= 9 => Self::Festival,
            (b, _) if b >= 128.0 => Self::Techno,
            _ => Self::House,
        }
    }

    /// Base hue, hue step between groups, and how hard it moves (0 to 1).
    fn palette(self) -> (f32, f32, f32) {
        match self {
            Self::Lounge => (0.07, 0.04, 0.25),
            Self::House => (0.88, 0.18, 0.6),
            Self::Techno => (0.6, 0.5, 0.8),
            Self::Festival | Self::Follow => (0.95, 0.33, 1.0),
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
}

/// One fixture's look this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub dim: f32,
    pub rgb: [f32; 3],
    /// -1 to 1 each, the middle straight down.
    pub pan: f32,
    pub tilt: f32,
    /// Strobe rate 0 to 1.
    pub strobe: f32,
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

pub struct Lights {
    pub fixtures: Vec<Fixture>,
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
    pub found: Vec<Found>,
    pub searching: bool,
    pub search: Option<std::sync::mpsc::Receiver<Vec<Found>>>,
    /// Art-Net out to every node found (or broadcast with none).
    pub output: bool,
    pub socket: Option<UdpSocket>,
    pub sent: u8,
    /// The page shown: fixtures, patch, live, stage.
    pub page: u8,
    pub flat: bool,
    /// Camera turn and lift of the 3D stage, in radians.
    pub orbit: (f32, f32),
    /// The looks drawn last, one per fixture.
    pub looks: Vec<Look>,
    pub music: Music,
    /// When the rig came up, the clock strobes flash by.
    pub born: std::time::Instant,
}

impl Default for Lights {
    fn default() -> Self {
        let mut l = Self {
            fixtures: Vec::new(),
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
            found: Vec::new(),
            searching: false,
            search: None,
            output: false,
            socket: None,
            sent: 0,
            page: 2,
            flat: false,
            orbit: (0.5, 0.35),
            looks: Vec::new(),
            music: Music::default(),
            born: crate::clock::now(),
        };
        // A starting rig: four pars on the front truss, two heads at the back, a strobe and a bar.
        for i in 0..4 {
            l.add(Kind::Par, [-3.0 + 2.0 * i as f32, 4.0, 1.0], 0);
        }
        l.add(Kind::Head, [-2.0, 4.5, -1.5], 1);
        l.add(Kind::Head, [2.0, 4.5, -1.5], 1);
        l.add(Kind::Strobe, [0.0, 4.5, -1.5], 1);
        l.add(Kind::Bar, [0.0, 0.2, -2.0], 2);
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
    /// Patches a new fixture at the first free channels, in a new universe when the last is full.
    pub fn add(&mut self, kind: Kind, at: [f32; 3], group: u8) {
        let n = self.fixtures.iter().filter(|f| f.kind == kind).count() + 1;
        let (universe, address) = self.free(kind.channels());
        self.fixtures.push(Fixture { name: format!("{} {n}", kind.name()), kind, universe, address, group, at });
    }

    fn free(&self, need: u16) -> (u16, u16) {
        let last = self.fixtures.iter().map(|f| f.universe).max().unwrap_or(0);
        let end = self.fixtures.iter().filter(|f| f.universe == last).map(|f| f.address + f.kind.channels()).max();
        match end {
            Some(e) if e + need - 1 > 512 => (last + 1, 1),
            Some(e) => (last, e),
            None => (0, 1),
        }
    }

    /// The fixtures whose channels cross another's.
    pub fn clashes(&self) -> Vec<usize> {
        let span = |f: &Fixture| (f.address, f.address + f.kind.channels() - 1);
        (0..self.fixtures.len())
            .filter(|&i| {
                let (a, b) = span(&self.fixtures[i]);
                self.fixtures.iter().enumerate().any(|(j, g)| {
                    let (c, d) = span(g);
                    j != i && g.universe == self.fixtures[i].universe && a <= d && c <= b
                }) || b > 512
            })
            .collect()
    }

    /// Moves the picked fixture by `by` channels or universes, kept inside the universe.
    pub fn shift(&mut self, universe: i32, address: i32) {
        if let Some(f) = self.picked.and_then(|i| self.fixtures.get_mut(i)) {
            f.universe = (i32::from(f.universe) + universe).clamp(0, 63) as u16;
            let top = 513 - i32::from(f.kind.channels());
            f.address = (i32::from(f.address) + address).clamp(1, top) as u16;
        }
    }

    pub fn remove(&mut self) {
        if let Some(i) = self.picked.filter(|&i| i < self.fixtures.len()) {
            self.fixtures.remove(i);
            self.picked = None;
        }
    }

    /// Recalls a scene, or keeps the hands in it when the pad is empty.
    pub fn scene_pad(&mut self, n: usize) {
        match self.scenes[n] {
            Some(h) => {
                self.hands = h;
                self.scene = Some(n);
            }
            None => {
                let mut h = self.hands;
                h.held = [true; 4];
                self.scenes[n] = Some(h);
                self.scene = Some(n);
            }
        }
    }

    /// Each fixture's look for this frame.
    pub fn frame(&mut self, m: Music) {
        self.music = m;
        let looks: Vec<Look> = (0..self.fixtures.len()).map(|i| self.look(i, m)).collect();
        self.looks = looks;
    }

    fn look(&self, i: usize, m: Music) -> Look {
        let f = &self.fixtures[i];
        if self.blackout {
            return Look::default();
        }
        let ours = self.only.is_none_or(|g| g == f.group);
        let hands = self.hands;
        let by_hand = Look {
            dim: hands.dim,
            rgb: hue(hands.hue, hands.sat, 1.0),
            pan: hands.pan,
            tilt: hands.tilt,
            strobe: hands.strobe,
        };
        let mut look = match self.mode {
            Mode::Manual if ours => by_hand,
            Mode::Manual => Look { dim: 0.0, ..by_hand },
            Mode::Auto | Mode::Hybrid => self.show(i, m),
        };
        if self.mode == Mode::Hybrid && ours {
            let [d, c, p, s] = hands.held;
            if d {
                look.dim = hands.dim;
            }
            if c {
                look.rgb = by_hand.rgb;
            }
            if p {
                (look.pan, look.tilt) = (hands.pan, hands.tilt);
            }
            if s {
                look.strobe = hands.strobe;
            }
        }
        if self.flash_beat && m.playing {
            let k = (1.0 - m.beat.fract() as f32 * 4.0).max(0.0);
            look.dim = look.dim.max(k);
        }
        look.dim *= self.master;
        look
    }

    /// The auto show: colour turns each bar, the beat pulses, builds speed up, drops hit with strobe and white.
    fn show(&self, i: usize, m: Music) -> Look {
        let f = &self.fixtures[i];
        let preset = self.preset.chosen(m.bpm, m.energy);
        let (base, step, drive) = preset.palette();
        if !m.playing {
            // Between songs: a slow breathing glow in the base colour.
            return Look { dim: 0.25, rgb: hue(base, 0.7, 1.0), ..Look::default() };
        }
        let beat = m.beat as f32;
        let bar = (m.beat / 4.0).floor() as f32;
        let frac = beat.fract();
        let energy = if m.energy == 0 { 0.6 } else { f32::from(m.energy) / 10.0 };
        let pulse = (1.0 - frac).powf(2.0 + 4.0 * drive);
        let group = f32::from(f.group);
        let mut h = base + step * group + if drive > 0.5 { bar * 0.125 } else { bar * 0.02 };
        let mut sat = 0.85;
        let mut dim = 0.35 + 0.65 * energy * (0.4 + 0.6 * pulse);
        let mut strobe = 0.0;
        let sweep = beat * std::f32::consts::PI * 0.25 + i as f32;
        let (mut pan, mut tilt) = (sweep.sin() * drive, (sweep * 0.5).cos() * 0.5 * drive);
        match m.part {
            Part::Groove => {}
            Part::Build => {
                // Rising: chases quicken toward the drop.
                let chase = ((beat * 2.0).floor() as usize + i) % 2 == 0;
                dim = if chase { 0.9 } else { 0.2 };
                (pan, tilt) = (pan * 0.3, -0.6);
            }
            Part::Drop => {
                dim = 0.5 + 0.5 * pulse;
                if f.kind == Kind::Strobe || (frac < 0.12 && i % 2 == 0) {
                    strobe = 0.6 + 0.4 * drive;
                }
                if frac < 0.08 {
                    sat = 0.0;
                }
            }
            Part::Break => {
                dim = 0.3 + 0.1 * (beat * 0.25).sin();
                h = base + 0.55;
                (pan, tilt) = (pan * 0.3, tilt * 0.3);
            }
        }
        if f.kind == Kind::Strobe && m.part != Part::Drop {
            dim = 0.0;
        }
        if m.mixing {
            // Two songs at once: the room shares both palettes, half and half.
            h += if i % 2 == 0 { 0.0 } else { 0.5 };
        }
        Look { dim: (dim * (0.6 + 0.4 * m.level.max(0.3))).min(1.0), rgb: hue(h, sat, 1.0), pan, tilt, strobe }
    }

    /// Every universe's 512 channels from the looks of this frame.
    pub fn dmx(&self) -> Vec<[u8; 512]> {
        let count = self.fixtures.iter().map(|f| usize::from(f.universe) + 1).max().unwrap_or(0);
        let mut out = vec![[0u8; 512]; count];
        let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        for (f, l) in self.fixtures.iter().zip(&self.looks) {
            let [r, g, b] = l.rgb;
            let v = match f.kind {
                Kind::Par => vec![byte(l.dim), byte(r), byte(g), byte(b), 0, byte(l.strobe)],
                Kind::Head => {
                    let wide = |v: f32| ((v * 0.5 + 0.5).clamp(0.0, 1.0) * 65535.0) as u16;
                    let (pa, ti) = (wide(l.pan).to_be_bytes(), wide(l.tilt).to_be_bytes());
                    vec![pa[0], pa[1], ti[0], ti[1], byte(l.dim), byte(r), byte(g), byte(b), byte(l.strobe), 0]
                }
                Kind::Strobe => vec![byte(l.dim), byte(l.strobe)],
                Kind::Bar => {
                    let mut v = vec![byte(l.dim)];
                    for _ in 0..4 {
                        v.extend([byte(r), byte(g), byte(b)]);
                    }
                    v
                }
            };
            let start = usize::from(f.address.max(1)) - 1;
            let u = &mut out[usize::from(f.universe)];
            for (k, b) in v.into_iter().enumerate() {
                if let Some(c) = u.get_mut(start + k) {
                    *c = b;
                }
            }
        }
        out
    }

    /// Asks the network for Art-Net nodes; their answers arrive over the next second.
    pub fn discover(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.searching = true;
        self.search = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(poll().unwrap_or_default());
        });
    }

    /// Takes in search answers and sends this frame's channels when output is on.
    pub fn tick(&mut self) {
        if let Some(found) = self.search.as_ref().and_then(|r| r.try_recv().ok()) {
            self.found = found;
            self.searching = false;
            self.search = None;
        }
        if !self.output {
            return;
        }
        if self.socket.is_none() {
            self.socket = UdpSocket::bind("0.0.0.0:0").ok().filter(|s| s.set_broadcast(true).is_ok());
        }
        let Some(sock) = &self.socket else { return };
        self.sent = self.sent.wrapping_add(1).max(1);
        let to: Vec<String> = if self.found.is_empty() {
            vec!["255.255.255.255:6454".into()]
        } else {
            self.found.iter().map(|f| format!("{}.{}.{}.{}:6454", f.ip[0], f.ip[1], f.ip[2], f.ip[3])).collect()
        };
        for (n, u) in self.dmx().iter().enumerate() {
            let packet = art_dmx(self.sent, n as u16, u);
            for t in &to {
                let _ = sock.send_to(&packet, t);
            }
        }
    }
}

const ART: &[u8; 8] = b"Art-Net\0";

/// An ArtDmx packet: one universe's channels.
fn art_dmx(sequence: u8, universe: u16, data: &[u8; 512]) -> Vec<u8> {
    let mut p = Vec::with_capacity(530);
    p.extend_from_slice(ART);
    p.extend_from_slice(&0x5000u16.to_le_bytes());
    p.extend_from_slice(&[0, 14, sequence, 0]);
    p.extend_from_slice(&universe.to_le_bytes());
    p.extend_from_slice(&512u16.to_be_bytes());
    p.extend_from_slice(data);
    p
}

/// Broadcasts an ArtPoll and reads the replies for a second.
fn poll() -> std::io::Result<Vec<Found>> {
    let sock = UdpSocket::bind("0.0.0.0:0")?;
    sock.set_broadcast(true)?;
    sock.set_read_timeout(Some(Duration::from_millis(200)))?;
    let mut ask = ART.to_vec();
    ask.extend_from_slice(&0x2000u16.to_le_bytes());
    ask.extend_from_slice(&[0, 14, 0, 0]);
    sock.send_to(&ask, "255.255.255.255:6454")?;
    let mut found = Vec::new();
    let mut buf = [0u8; 600];
    let end = crate::clock::now() + Duration::from_secs(1);
    while crate::clock::now() < end {
        if let Ok((n, _)) = sock.recv_from(&mut buf)
            && let Some(f) = reply(&buf[..n])
            && !found.contains(&f)
        {
            found.push(f);
        }
    }
    Ok(found)
}

/// A node's name and address from its ArtPollReply.
fn reply(b: &[u8]) -> Option<Found> {
    if b.len() < 108 || &b[..8] != ART || u16::from_le_bytes([b[8], b[9]]) != 0x2100 {
        return None;
    }
    let short = &b[26..44];
    let name: String = short.iter().take_while(|&&c| c != 0).map(|&c| char::from(c)).collect();
    Some(Found { name: if name.is_empty() { "Art-Net node".into() } else { name }, ip: [b[10], b[11], b[12], b[13]] })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_fixtures_are_patched_after_each_other_without_a_clash() {
        let l = Lights::default();
        assert_eq!(l.fixtures[0].address, 1);
        assert_eq!(l.fixtures[1].address, 7);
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
            l.add(Kind::Bar, [0.0; 3], 0);
        }
        assert!(l.fixtures.iter().any(|f| f.universe == 1));
        assert!(l.clashes().is_empty());
    }

    #[test]
    fn blackout_puts_every_channel_dark() {
        let mut l = Lights { blackout: true, ..Lights::default() };
        l.frame(Music { playing: true, bpm: 128.0, ..Music::default() });
        assert!(l.looks.iter().all(|k| k.dim == 0.0 && k.strobe == 0.0));
        let par = &l.fixtures[0];
        let u = l.dmx()[usize::from(par.universe)];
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
        assert_eq!(l.looks[0].rgb, hue(0.33, 1.0, 1.0));
        l.mode = Mode::Auto;
        l.frame(m);
        assert_ne!(l.looks[0].rgb, hue(0.33, 1.0, 1.0));
    }

    #[test]
    fn the_drop_strobes_and_the_beat_pulses() {
        let mut l = Lights::default();
        let m = Music { playing: true, bpm: 128.0, energy: 9, part: Part::Drop, ..Music::default() };
        l.frame(Music { beat: 4.0, ..m });
        let strobe = l.fixtures.iter().position(|f| f.kind == Kind::Strobe).unwrap();
        assert!(l.looks[strobe].strobe > 0.5);
        let on = l.looks[0].dim;
        l.frame(Music { beat: 4.9, ..m });
        assert!(l.looks[0].dim < on, "brightest on the beat");
    }

    #[test]
    fn flash_on_beat_lights_the_beat_in_manual() {
        let mut l = Lights { mode: Mode::Manual, ..Lights::default() };
        l.hands.dim = 0.0;
        l.flash_beat = true;
        l.frame(Music { playing: true, beat: 2.0, ..Music::default() });
        assert!(l.looks[0].dim > 0.9);
        l.frame(Music { playing: true, beat: 2.5, ..Music::default() });
        assert!(l.looks[0].dim < 0.01);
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
        let h = l.fixtures.iter().find(|f| f.kind == Kind::Head).unwrap();
        let u = l.dmx()[usize::from(h.universe)];
        let a = usize::from(h.address) - 1;
        assert_eq!(&u[a..a + 4], &[255, 255, 0, 0]);
    }

    #[test]
    fn a_poll_reply_names_its_node() {
        let mut b = vec![0u8; 239];
        b[..8].copy_from_slice(ART);
        b[8..10].copy_from_slice(&0x2100u16.to_le_bytes());
        b[10..14].copy_from_slice(&[10, 0, 0, 7]);
        b[26..30].copy_from_slice(b"Node");
        assert_eq!(reply(&b), Some(Found { name: "Node".into(), ip: [10, 0, 0, 7] }));
        assert_eq!(art_dmx(1, 2, &[0; 512]).len(), 530);
    }
}
