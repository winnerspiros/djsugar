//! Each keyboard as a player of its own: how a device is read, kept for every project, and which channels its keys
//! play here, kept with the project. Keys can be split in stretches, two stretches over the same keys sound together.

use std::path::PathBuf;
use std::sync::Arc;

use super::Project;
use super::gear::{self, Map};
use super::keys::{Aim, CURVES};

/// What a port is known by from one day to the next: its name with its own number, as an interface has several, but
/// without what the system numbers anew each time it is plugged in (ALSA's "24:0" after it, Windows' "2- " before).
pub fn port_key(port: &str) -> String {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut name = port.trim();
    if let Some((rest, last)) = name.rsplit_once(' ')
        && last.split_once(':').is_some_and(|(a, b)| digits(a) && digits(b))
    {
        name = rest.trim_end();
    }
    if let Some((first, rest)) = name.split_once("- ")
        && digits(first)
    {
        name = rest;
    }
    // A tab would end it where it is kept.
    name.replace(['\t', '\n'], " ")
}

/// What a stretch of a keyboard's keys plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum To {
    /// Whichever channel is open.
    #[default]
    Open,
    /// This channel, by the id it keeps as the rack is moved about.
    Channel(u16),
    /// The rack's first sixteen channels, each by the MIDI channel of its place.
    Each,
}

/// The keys `low` to `high` of a device, played `shift` semitones up.
#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    /// The device, as [`port_key`] names its port.
    pub device: String,
    pub low: u8,
    pub high: u8,
    pub shift: i8,
    pub to: To,
}

/// Semitones a stretch can be moved either way.
pub const SHIFT: i8 = 48;
/// Stretches a device can have.
pub const ZONES: usize = 8;

impl Zone {
    pub fn new(port: &str) -> Zone {
        Zone { device: port_key(port), low: 0, high: 127, shift: 0, to: To::Open }
    }

    /// The key heard for `key`; none for one outside the stretch or moved off the keyboard.
    pub fn plays(&self, key: u8) -> Option<u8> {
        let to = i16::from(key) + i16::from(self.shift);
        (self.low..=self.high).contains(&key).then(|| u8::try_from(to).ok().filter(|k| *k < 128)).flatten()
    }
}

impl Project {
    /// The places among `zones` of those of the device on `port`.
    pub fn zones_of(&self, port: &str) -> Vec<usize> {
        let key = port_key(port);
        self.zones.iter().enumerate().filter(|z| z.1.device == key).map(|z| z.0).collect()
    }

    /// Gives the device on `port` one more stretch. The first covers every key; the next takes the upper half of the
    /// last one's keys, or lies over them when `over`.
    pub fn add_zone(&mut self, port: &str, over: bool) -> bool {
        let ours = self.zones_of(port);
        let Some(&last) = ours.last() else {
            self.zones.push(Zone::new(port));
            return true;
        };
        let z = &mut self.zones[last];
        if ours.len() >= ZONES || (!over && z.high == z.low) {
            return false;
        }
        let mut new = z.clone();
        if !over {
            // Middle C parts a whole keyboard, as hands do; else the middle of what there is.
            let at = if z.low < 60 && z.high > 60 { 60 } else { z.low + (z.high - z.low).div_ceil(2) };
            (z.high, new.low) = (at - 1, at);
        }
        self.zones.insert(last + 1, new);
        true
    }
}

/// Which map a device's knobs and buttons work by.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Template {
    /// The one its name finds, if any.
    #[default]
    Auto,
    None,
    Named(String),
}

/// How one device is read, in every project.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// As [`port_key`] names it.
    pub key: String,
    /// Only this MIDI channel, from 0, is played; none for all.
    pub only: Option<u8>,
    /// Its own of [`CURVES`]; none for the one all keyboards have.
    pub curve: Option<u8>,
    /// Its knobs and buttons work Create.
    pub knobs: bool,
    pub template: Template,
}

impl Device {
    fn new(key: String) -> Device {
        Device { key, only: None, curve: None, knobs: true, template: Template::Auto }
    }
}

/// Every device set up, those left as they come out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Devices(Vec<Device>);

fn file() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("create-devices.tsv"))
}

impl Devices {
    pub fn parse(text: &str) -> Devices {
        let mut all = Vec::new();
        for l in text.lines() {
            let mut w = l.split('\t');
            let Some(key) = w.next().filter(|k| !k.is_empty()) else { continue };
            let mut d = Device::new(key.to_owned());
            for word in w {
                let (what, v) = word.split_once('=').unwrap_or((word, ""));
                let n = v.parse::<u8>().ok();
                match what {
                    "channel" => d.only = n.filter(|n| (1..=16).contains(n)).map(|n| n - 1),
                    "curve" => d.curve = n.filter(|n| usize::from(*n) < CURVES.len()),
                    "no knobs" => d.knobs = false,
                    "no template" => d.template = Template::None,
                    "template" if !v.is_empty() => d.template = Template::Named(v.to_owned()),
                    _ => {}
                }
            }
            all.push(d);
        }
        Devices(all)
    }

    pub fn text(&self) -> String {
        let line = |d: &Device| {
            let mut t = d.key.clone();
            if let Some(c) = d.only {
                t += &format!("\tchannel={}", c + 1);
            }
            if let Some(c) = d.curve {
                t += &format!("\tcurve={c}");
            }
            if !d.knobs {
                t += "\tno knobs";
            }
            match &d.template {
                Template::Auto => {}
                Template::None => t += "\tno template",
                Template::Named(n) => t += &format!("\ttemplate={n}"),
            }
            t + "\n"
        };
        self.0.iter().map(line).collect()
    }

    pub fn load() -> Devices {
        Devices::parse(&file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default())
    }

    /// The device on `port`, as it comes if it was never set up.
    pub fn of(&self, port: &str) -> Device {
        let key = port_key(port);
        self.0.iter().find(|d| d.key == key).cloned().unwrap_or_else(|| Device::new(key))
    }

    /// Sets the device on `port` up, kept for the next time.
    pub fn set(&mut self, port: &str, change: impl FnOnce(&mut Device)) {
        let mut d = self.of(port);
        change(&mut d);
        self.0.retain(|x| x.key != d.key);
        if d != Device::new(d.key.clone()) {
            self.0.push(d);
        }
        if let Some(f) = file().filter(|_| !cfg!(test)) {
            let _ = std::fs::write(f, self.text());
        }
    }

    /// The map the device on `port` works by, among `maps`.
    pub fn map<'a>(&self, port: &str, maps: &'a [Map]) -> Option<&'a Map> {
        match self.of(port).template {
            Template::Auto => gear::find(maps, port),
            Template::None => None,
            Template::Named(n) => maps.iter().find(|m| m.name == n),
        }
    }
}

/// Where a stretch's keys sound, for the MIDI threads.
#[derive(Clone, Debug, PartialEq)]
enum Sounds {
    /// Where the open channel does, pads on the rack.
    Open,
    One(Option<Aim>),
    Each([Option<Aim>; 16]),
}

/// A device as the MIDI threads know it.
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    key: String,
    pub only: Option<u8>,
    pub curve: Option<u8>,
    /// Its knobs and buttons work Create, and so play nothing.
    pub knobs: bool,
    /// Set for a device whose map was picked.
    pub map: Option<Option<Arc<Map>>>,
    zones: Vec<(Zone, Sounds)>,
}

impl Seat {
    pub fn is(&self, key: &str) -> bool {
        self.key == key
    }

    /// Whether each MIDI channel is a player of its own, so notes on many are no MPE instrument's.
    pub fn parts(&self) -> bool {
        self.zones.iter().any(|z| z.0.to == To::Each)
    }

    /// Every place MIDI channel `c` of it plays, one for each channel of the rack.
    pub fn all(&self, c: u8, open: impl Fn(u8) -> Option<Aim>) -> Vec<Aim> {
        if self.zones.is_empty() {
            return open(0).into_iter().collect();
        }
        let mut out: Vec<Aim> = Vec::new();
        for (_, to) in &self.zones {
            let aim = match to {
                Sounds::Open => open(0),
                Sounds::One(a) => *a,
                Sounds::Each(all) => all[usize::from(c & 0xf)],
            };
            out.extend(aim.filter(|a| out.iter().all(|x| x.channel != a.channel)));
        }
        out
    }

    /// Where `key` of a message on MIDI channel `c` sounds, `open` told for the stretches that play what is open.
    pub fn aims(&self, c: u8, key: u8, open: impl Fn(u8) -> Option<Aim>) -> Vec<Aim> {
        if self.zones.is_empty() {
            return open(key).into_iter().collect();
        }
        let mut out = Vec::new();
        for (z, to) in &self.zones {
            let Some(key) = z.plays(key) else { continue };
            let aim = match to {
                Sounds::Open => open(key),
                Sounds::One(a) => a.map(|a| Aim { key, ..a }),
                Sounds::Each(all) => all[usize::from(c & 0xf)].map(|a| Aim { key, ..a }),
            };
            // Two stretches meeting on one key of one channel are one note.
            out.extend(aim.filter(|a| !out.contains(a)));
        }
        out
    }
}

/// The devices of `d` and of `p`'s zones, ready to be played from; channel `n` of `p` is on `tracks[n]`.
pub fn seats(p: &Project, tracks: &[Option<u16>], d: &Devices, maps: &[Map]) -> Vec<Seat> {
    let mut keys: Vec<&String> = d.0.iter().map(|x| &x.key).chain(p.zones.iter().map(|z| &z.device)).collect();
    keys.sort();
    keys.dedup();
    let at = |c: usize| {
        let track = tracks.get(c).copied().flatten()?;
        Some(Aim { channel: c as u16, track, key: 0 })
    };
    let sounds = |to: To| match to {
        To::Open => Sounds::Open,
        // One taken out of the rack since: what is open plays.
        To::Channel(id) => match p.channels.iter().position(|c| c.id == id) {
            Some(c) => Sounds::One(at(c)),
            None => Sounds::Open,
        },
        To::Each => Sounds::Each(std::array::from_fn(at)),
    };
    let seat = |key: &String| {
        let known = d.0.iter().find(|x| x.key == *key);
        let map = match known.map(|x| &x.template) {
            None | Some(Template::Auto) => None,
            Some(Template::None) => Some(None),
            Some(Template::Named(n)) => Some(maps.iter().find(|m| m.name == *n).cloned().map(Arc::new)),
        };
        Seat {
            key: key.clone(),
            only: known.and_then(|x| x.only),
            curve: known.and_then(|x| x.curve),
            knobs: known.is_none_or(|x| x.knobs),
            map,
            zones: p.zones.iter().filter(|z| z.device == *key).map(|z| (z.clone(), sounds(z.to))).collect(),
        }
    };
    keys.into_iter().map(seat).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_is_known_again_and_told_from_its_neighbour() {
        assert_eq!(port_key("Launchkey:Launchkey MIDI 1 24:0"), "Launchkey:Launchkey MIDI 1");
        assert_ne!(port_key("mio4 MIDI 1 20:0"), port_key("mio4 MIDI 2 20:1"));
        assert_eq!(port_key("2- Keystation 61"), port_key("3- Keystation 61"));
        assert_ne!(port_key("Keystation 61"), port_key("Keystation 49"));
    }

    #[test]
    fn how_a_device_is_read_is_kept_and_one_left_alone_is_not() {
        let mut d = Devices::default();
        d.set("Keystation 61 MIDI 1", |x| (x.only, x.curve) = (Some(2), Some(1)));
        d.set("Knob box", |x| (x.knobs, x.template) = (false, Template::Named("MPK mini".into())));
        assert_eq!(Devices::parse(&d.text()), d);
        assert_eq!(d.of("Keystation 61 MIDI 1").only, Some(2));
        assert_eq!(Devices::parse("X\tchannel=17\tcurve=99\tjunk\n\n").of("X"), Device::new(port_key("X")));
        let maps = gear::built_in();
        assert_eq!(d.map("Knob box", maps).map(|m| m.name.as_str()), Some("MPK mini"));
        d.set("nanoKONTROL2", |x| x.template = Template::None);
        assert_eq!(d.map("nanoKONTROL2", maps), None);
        for p in ["Keystation 61 MIDI 1", "Knob box", "nanoKONTROL2"] {
            d.set(p, |x| *x = Device::new(x.key.clone()));
        }
        assert!(d.text().is_empty());
        assert!(d.map("nanoKONTROL2", maps).is_some());
    }

    #[test]
    fn a_split_keyboard_plays_a_channel_with_each_hand_and_layers_sound_together() {
        let mut p = Project::default();
        for (n, c) in p.channels.iter_mut().enumerate() {
            c.id = n as u16 + 10;
        }
        let tracks: Vec<_> = (0..p.channels.len()).map(|n| Some(n as u16 + 100)).collect();
        assert!(p.add_zone("Keys", false) && p.add_zone("Keys", false));
        let ours = p.zones_of("Keys");
        assert_eq!((p.zones[ours[0]].high, p.zones[ours[1]].low), (59, 60));
        (p.zones[0].to, p.zones[0].shift) = (To::Channel(14), 12);
        let open = |key| Some(Aim { channel: 1, track: 101, key });
        let play = |p: &Project, c, key| {
            let all = seats(p, &tracks, &Devices::default(), &[]);
            let s = all.iter().find(|s| s.is(&port_key("Keys"))).unwrap();
            s.aims(c, key, open).iter().map(|a| (a.channel, a.key)).collect::<Vec<_>>()
        };
        assert_eq!(play(&p, 0, 40), [(4, 52)], "the left hand, an octave up");
        assert_eq!(play(&p, 0, 60), [(1, 60)], "the right hand plays what is open");
        let all = seats(&p, &tracks, &Devices::default(), &[]);
        let to: Vec<u16> = all[0].all(0, open).iter().map(|a| a.channel).collect();
        assert_eq!(to, [4, 1], "its wheels go to both");
        assert!(p.add_zone("Keys", true));
        p.zones[2].to = To::Each;
        assert_eq!(play(&p, 2, 72), [(1, 72), (2, 72)]);
        assert_eq!(play(&p, 1, 72), [(1, 72)], "the same note twice is one");
        assert!(play(&p, 15, 40) == [(4, 52)] && play(&p, 15, 72) == [(1, 72)], "no channel there");
        // The channel taken away: its keys go to what is open.
        p.channels.remove(4);
        assert_eq!(play(&p, 0, 40), [(1, 52)]);
        while p.add_zone("Keys", true) {}
        assert_eq!(p.zones_of("Keys").len(), ZONES);
        assert!(p.zones_of("Other").is_empty());
    }
}
