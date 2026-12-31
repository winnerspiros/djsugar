//! Known keyboards, knob boxes and fader boxes: what their controls do in Create as they come out of the box. Each
//! is a few lines of text (`gear.maps`), and files written the same way by the player come before them.

use std::sync::LazyLock;

use djsugar_controllers::learn::Mode;

/// What a control of a map does; numbers from 0, counted from the bank shown for the eight on show.
#[derive(Clone, Debug, PartialEq)]
pub enum Goal {
    /// A knob of the open channel's instrument.
    Knob(u8),
    Volume(u8),
    Pan(u8),
    Mute(u8),
    Solo(u8),
    Select(u8),
    Send(u8),
    Master,
    /// The open channel's volume and pan.
    Level,
    Balance,
    /// A button's action, by its name.
    Do(String),
}

impl Goal {
    /// Its place among those like it, from 0; none for one there is one of.
    fn nth(&self) -> Option<u8> {
        match self {
            Goal::Knob(n)
            | Goal::Volume(n)
            | Goal::Pan(n)
            | Goal::Mute(n)
            | Goal::Solo(n)
            | Goal::Select(n)
            | Goal::Send(n) => Some(*n),
            Goal::Master | Goal::Level | Goal::Balance | Goal::Do(_) => None,
        }
    }

    /// What it works, in words.
    fn what(&self) -> String {
        match self {
            Goal::Knob(_) => "Knob",
            Goal::Volume(_) => "Volume",
            Goal::Pan(_) => "Pan",
            Goal::Mute(_) => "Mute",
            Goal::Solo(_) => "Solo",
            Goal::Select(_) => "Open channel",
            Goal::Send(_) => "Send",
            Goal::Master => "Master volume",
            Goal::Level => "The open channel's volume",
            Goal::Balance => "The open channel's pan",
            Goal::Do(name) => {
                let mut name = name.clone();
                if let Some(first) = name.get_mut(..1) {
                    first.make_ascii_uppercase();
                }
                return name;
            }
        }
        .to_owned()
    }

    /// Whether it is pressed rather than turned.
    pub fn button(&self) -> bool {
        matches!(self, Goal::Mute(_) | Goal::Solo(_) | Goal::Select(_) | Goal::Do(_))
    }
}

/// How far a control was moved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Moved {
    /// To here, 0 to 1; a button down at 1.
    To(f32),
    /// By this many clicks of an endless knob.
    By(f32),
}

#[derive(Clone, Debug, PartialEq)]
struct Rule {
    kind: u8,
    channel: Option<u8>,
    number: u8,
    goal: Goal,
    mode: Mode,
}

/// One unit's map.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Map {
    pub name: String,
    ports: Vec<String>,
    /// Sent when the unit is found.
    pub hello: Vec<Vec<u8>>,
    rules: Vec<Rule>,
}

/// The numbers `a-b` and `a,b,c` name, together too.
fn numbers(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for part in s.split(',') {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b): (u8, u8) = (a.parse().ok()?, b.parse().ok()?);
        if a > b || b > 127 {
            return None;
        }
        out.extend(a..=b);
    }
    Some(out)
}

/// A line's rules; None when it says nothing we know.
fn rules(line: &str) -> Option<Vec<Rule>> {
    let mut w = line.split_whitespace().peekable();
    let kind = match w.next()? {
        "cc" => 0xb0,
        "note" => 0x90,
        "bend" => 0xe0,
        _ => return None,
    };
    let channel = match w.next_if_eq(&"ch") {
        Some(_) => Some(w.next()?.parse::<u8>().ok().filter(|c| (1..=16).contains(c))? - 1),
        None => None,
    };
    let on = if kind == 0xe0 { vec![0] } else { numbers(w.next()?)? };
    let what = w.next()?;
    if what == "do" {
        let name = w.collect::<Vec<_>>().join(" ");
        let rule = |number| Rule { kind, channel, number, goal: Goal::Do(name.clone()), mode: Mode::Gate };
        return (!name.is_empty()).then(|| on.into_iter().map(rule).collect());
    }
    let first = w.peek().and_then(|x| x.parse::<u8>().ok());
    if first.is_some() {
        w.next();
    }
    let first = first.unwrap_or(1).checked_sub(1)?;
    let mode = match w.next() {
        None => Mode::Absolute,
        Some("endless") => Mode::Relative,
        Some("endless-b") => Mode::Signed,
        Some("endless-c") => Mode::Offset,
        Some(_) => return None,
    };
    let make = |(i, number): (usize, u8)| {
        let n = first.checked_add(i as u8)?;
        let goal = match what {
            "knob" => Goal::Knob(n),
            "volume" => Goal::Volume(n),
            "pan" => Goal::Pan(n),
            "mute" => Goal::Mute(n),
            "solo" => Goal::Solo(n),
            "select" => Goal::Select(n),
            "send" => Goal::Send(n),
            "master" => Goal::Master,
            "level" => Goal::Level,
            "balance" => Goal::Balance,
            _ => return None,
        };
        Some(Rule { kind, channel, number, goal, mode })
    };
    on.into_iter().enumerate().map(make).collect()
}

/// The maps `text` holds, and the lines it says nothing we know on, from 1.
pub fn read(text: &str) -> (Vec<Map>, Vec<usize>) {
    let (mut maps, mut bad): (Vec<Map>, _) = (Vec::new(), Vec::new());
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or_default().trim();
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let known = match (word, maps.last_mut()) {
            ("", _) => true,
            ("name", _) => {
                maps.push(Map { name: rest.trim().to_owned(), ..Map::default() });
                !rest.trim().is_empty()
            }
            ("port", Some(m)) => {
                m.ports.push(rest.trim().to_lowercase());
                !rest.trim().is_empty()
            }
            ("hello", Some(m)) => {
                let bytes: Option<Vec<u8>> = rest.split_whitespace().map(|b| u8::from_str_radix(b, 16).ok()).collect();
                bytes.map(|b| m.hello.push(b)).is_some()
            }
            (_, Some(m)) => rules(line).map(|r| m.rules.extend(r)).is_some(),
            _ => false,
        };
        if !known {
            bad.push(n + 1);
        }
    }
    maps.iter_mut().for_each(|m| m.ports.retain(|p| !p.is_empty()));
    (maps, bad)
}

/// The maps that come with DJ Sugar.
pub fn built_in() -> &'static [Map] {
    static MAPS: LazyLock<Vec<Map>> = LazyLock::new(|| read(include_str!("gear.maps")).0);
    &MAPS
}

/// The map for `port` among `maps`: the one whose words in it are longest.
pub fn find<'a>(maps: impl IntoIterator<Item = &'a Map>, port: &str) -> Option<&'a Map> {
    let port = port.to_lowercase();
    let mut best: Option<(usize, &Map)> = None;
    for m in maps {
        let fit = m.ports.iter().filter(|w| port.contains(w.as_str())).map(String::len).max();
        if let Some(len) = fit.filter(|len| best.is_none_or(|b| *len > b.0)) {
            best = Some((len, m));
        }
    }
    best.map(|b| b.1)
}

impl Map {
    /// What a message asks for; none for a control the map leaves alone, which plays as a key or wheel would.
    pub fn message(&self, [status, a, b]: [u8; 3]) -> Option<(&Goal, Moved)> {
        let (kind, down) = match status & 0xf0 {
            0x80 => (0x90, false),
            0x90 => (0x90, b > 0),
            k => (k, b >= 64),
        };
        let r = self.rules.iter().find(|r| {
            r.kind == kind && r.channel.is_none_or(|c| c == status & 0xf) && (kind == 0xe0 || r.number == a)
        })?;
        let moved = if r.goal.button() {
            Moved::To(f32::from(u8::from(down)))
        } else if let Some(by) = r.mode.turn(b) {
            Moved::By(by)
        } else if kind == 0xe0 {
            Moved::To(f32::from(u16::from(b) << 7 | u16::from(a)) / 16383.0)
        } else {
            Moved::To(f32::from(b) / 127.0)
        };
        Some((&r.goal, moved))
    }

    /// What each of its controls does, in words: the controls, then what they work.
    pub fn says(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        let mut rest = &self.rules[..];
        while let Some(first) = rest.first() {
            // One line's rules stand together, each the next one along.
            let along = |(k, r): (usize, &Rule)| {
                let n = first.goal.nth().map(|n| usize::from(n) + k);
                (r.kind, r.channel) == (first.kind, first.channel)
                    && r.goal.what() == first.goal.what()
                    && r.goal.nth().map(usize::from) == n
                    && (k == 0 || n.is_some())
            };
            let n = rest.iter().enumerate().take_while(|x| along(*x)).count().max(1);
            let (group, after) = rest.split_at(n);
            rest = after;
            let on: Vec<u8> = group.iter().map(|r| r.number).collect();
            let name = |v: u8| match first.kind {
                0x90 => format!("{}{}", super::NAMES[usize::from(v % 12)], i16::from(v) / 12 - 1),
                _ => v.to_string(),
            };
            let row = on.windows(2).all(|w| w[1] == w[0] + 1);
            let numbers = match on[..] {
                [a, .., b] if row => format!("{} to {}", name(a), name(b)),
                _ => on.iter().map(|v| name(*v)).collect::<Vec<_>>().join(", "),
            };
            let channel = first.channel.map_or(String::new(), |c| format!(" ch {}", c + 1));
            let control = match first.kind {
                0xe0 => format!("Bend{channel}"),
                0xb0 => format!("CC {numbers}{channel}"),
                _ => format!("{numbers}{channel}"),
            };
            let place = first.goal.nth().map(|a| match n {
                1 => format!(" {}", a + 1),
                _ => format!(" {} to {}", a + 1, usize::from(a) + n),
            });
            out.push((control, first.goal.what() + &place.unwrap_or_default()));
        }
        out
    }

    /// What shows `goal` at `v` on the unit's own lights and rings.
    pub fn echo(&self, goal: &Goal, v: f32) -> Option<[u8; 3]> {
        let r = self.rules.iter().find(|r| r.goal == *goal && r.kind != 0xe0)?;
        Some([r.kind | r.channel.unwrap_or(0), r.number, (v.clamp(0.0, 1.0) * 127.0).round() as u8])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_maps_that_come_with_it_all_read_and_find_their_ports() {
        let (maps, bad) = read(include_str!("gear.maps"));
        assert!(bad.is_empty(), "lines {bad:?}");
        assert!(maps.iter().all(|m| !m.rules.is_empty()));
        // Those no port finds are named for what they are, to be picked by hand.
        assert!(maps.iter().all(|m| m.ports.is_empty() == m.name.contains(" on CC ")));
        let mut names: Vec<&str> = maps.iter().map(|m| m.name.as_str()).collect();
        names.sort();
        assert!(names.windows(2).all(|w| w[0] != w[1]), "a map is picked by its name");
        let name = |p: &str| find(built_in(), p).map(|m| m.name.as_str());
        assert_eq!(name("nanoKONTROL2 SLIDER/KNOB"), Some("nanoKONTROL2"));
        assert_eq!(name("Launchkey Mini MK3 MIDI 1"), Some("Launchkey"));
        assert_eq!(name("Launch Control XL"), Some("Launch Control XL"));
        assert_eq!(name("Arturia MiniLab mkII"), Some("MiniLab mkII"));
        assert_eq!(name("Digital Piano"), None);
        assert_eq!(name("nanoKONTROL SLIDER/KNOB"), Some("nanoKONTROL"));
        assert_eq!(name("Arturia BeatStep"), Some("BeatStep"));
    }

    #[test]
    fn a_map_moves_the_eight_on_show_and_presses_buttons() {
        let m = find(built_in(), "nanoKONTROL2").unwrap();
        assert_eq!(m.message([0xb0, 3, 127]), Some((&Goal::Volume(3), Moved::To(1.0))));
        assert_eq!(m.message([0xb0, 41, 127]), Some((&Goal::Do("play".into()), Moved::To(1.0))));
        assert_eq!(m.message([0xb0, 49, 0]), Some((&Goal::Mute(1), Moved::To(0.0))));
        assert_eq!(m.message([0xb0, 1 + 100, 5]), None);
        assert_eq!(m.message([0x90, 60, 100]), None, "keys play");
        assert_eq!(m.echo(&Goal::Mute(2), 1.0), Some([0xb0, 50, 127]));
        let says = m.says();
        assert_eq!(says[0], ("CC 0 to 7".into(), "Volume 1 to 8".into()));
        assert!(says.contains(&("CC 41".into(), "Play".into())));
        let says = find(built_in(), "MIDI Mix").unwrap().says();
        assert_eq!(says[1], ("CC 62".into(), "Master volume".into()));
        assert!(says[0].0.starts_with("CC 19, 23, 27") && says.iter().any(|x| x.0 == "C#1" && x.1 == "Bank left"));
    }

    #[test]
    fn a_players_own_file_is_read_and_told_where_it_is_wrong() {
        let text = "name Mine\nport big box\nhello F0 7E F7\ncc ch 3 10,12-13 knob 5 endless\nbend master\ncc 200 knob\nnote 5 fly\ncc 9 do";
        let (maps, bad) = read(text);
        assert_eq!((maps.len(), bad), (1, vec![6, 7, 8]));
        assert_eq!(maps[0].hello, [vec![0xf0, 0x7e, 0xf7]]);
        assert_eq!(maps[0].message([0xb2, 13, 127]), Some((&Goal::Knob(6), Moved::By(-1.0))));
        assert_eq!(maps[0].message([0xb0, 13, 127]), None, "another channel");
        assert_eq!(maps[0].message([0xe4, 127, 127]), Some((&Goal::Master, Moved::To(1.0))));
        assert_eq!(find(&maps, "My BIG BOX 2").map(|m| m.name.as_str()), Some("Mine"));
        assert_eq!(read("cc 1 knob").1, [1], "nothing before a name");
    }
}
