//! Control surfaces spoken to by protocol rather than by a mapping file: Mackie Control (and its HUI elder), and
//! pad grids lit by note velocity. [`profile`] tells from a port's name which one a device is; anything else is a
//! keyboard or pad unit read through MIDI learn, or a DJ controller with a mapping of its own.

/// How a device is driven.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Mackie,
    Hui,
    Grid(Layout),
    Keys,
}

/// Where a grid's pads sit: note numbers counted from the bottom left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// 8 by 8, note `11 + 10 * row + column`.
    Tens,
    /// 8 by 8, note `row * 8 + column`.
    Eights,
}

/// The profile for a port by its name, `None` for gear without one.
pub fn profile(port: &str) -> Option<Profile> {
    let name = port.to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if any(&["mackie", "mcu", "x-touch", "platform m", "qcon", "faderport"]) {
        Some(Profile::Mackie)
    } else if any(&["hui"]) {
        Some(Profile::Hui)
    } else if any(&["launchpad", "lpx midi", "lpminimk3 midi", "lppromk3 midi"]) {
        Some(Profile::Grid(Layout::Tens))
    } else if any(&["apc mini", "apc key"]) {
        Some(Profile::Grid(Layout::Eights))
    } else if any(&["keystation", "keylab", "oxygen", "mpk", "launchkey", "microkey", "nanokey", "komplete", "mpd"]) {
        Some(Profile::Keys)
    } else {
        None
    }
}

/// What a Mackie Control surface sends. Strips count from 0; strip 8 is the master fader.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mackie {
    Fader { strip: u8, value: f32 },
    Touch { strip: u8, down: bool },
    Knob { strip: u8, step: i8 },
    Jog { step: i8 },
    Button { id: u8, down: bool },
}

fn signed(v: u8) -> i8 {
    let n = (v & 0x3F) as i8;
    if v & 0x40 != 0 { -n } else { n }
}

impl Mackie {
    pub fn read(m: &[u8]) -> Option<Self> {
        match *m {
            [s, lo, hi] if s & 0xF0 == 0xE0 && s & 0xF < 9 => {
                Some(Mackie::Fader { strip: s & 0xF, value: f32::from(u16::from(hi) << 7 | u16::from(lo)) / 16383.0 })
            }
            [0x90, n, v] if (0x68..0x71).contains(&n) => Some(Mackie::Touch { strip: n - 0x68, down: v >= 64 }),
            [0x90, n, v] => Some(Mackie::Button { id: n, down: v >= 64 }),
            [0xB0, c, v] if (0x10..0x18).contains(&c) => Some(Mackie::Knob { strip: c - 0x10, step: signed(v) }),
            [0xB0, 0x3C, v] => Some(Mackie::Jog { step: signed(v) }),
            _ => None,
        }
    }

    /// Moves a motor fader.
    /// Whether a message only tells that a fader is touched or let go of, before it moves.
    pub fn touches([status, a, _]: [u8; 3]) -> bool {
        matches!((status, a), (0x90, 0x68..=0x70))
    }

    /// Whether a message is of a knob or the wheel, which send steps with bit 64 set for down.
    /// A few at a time: a knob sending its place, as a box with only the name does, is told from it by a value no
    /// hand steps by.
    pub fn steps([status, a, v]: [u8; 3]) -> bool {
        matches!((status, a), (0xB0, 0x10..=0x17 | 0x3C)) && matches!(v & 0x3F, 1..=15)
    }

    pub fn fader(strip: u8, value: f32) -> [u8; 3] {
        let v = (value.clamp(0.0, 1.0) * 16383.0).round() as u16;
        [0xE0 | strip.min(8), v as u8 & 0x7F, (v >> 7) as u8]
    }

    /// Lights a button: off, on, or blinking.
    pub fn light(id: u8, on: bool, blink: bool) -> [u8; 3] {
        [
            0x90,
            id & 0x7F,
            if blink {
                1
            } else if on {
                0x7F
            } else {
                0
            },
        ]
    }

    /// Sets a knob's ring of lights: `mode` 0 dot, 1 boost and cut, 2 wrap, 3 spread; `value` 0 to 1.
    pub fn ring(strip: u8, mode: u8, value: f32) -> [u8; 3] {
        let pos = 1 + (value.clamp(0.0, 1.0) * 10.0).round() as u8;
        [0xB0, 0x30 + strip.min(7), (mode & 3) << 4 | pos]
    }

    /// Digit `at` of the time display, from the right; `dot` lights the point after it.
    pub fn digit(at: u8, c: char, dot: bool) -> [u8; 3] {
        let code = if c.is_ascii_digit() { c as u8 } else { b' ' };
        [0xB0, 0x40 + at.min(9), code | if dot { 0x40 } else { 0 }]
    }

    /// A strip's level meter, 0 to 1.
    pub fn meter(strip: u8, level: f32) -> [u8; 2] {
        [0xD0, strip.min(7) << 4 | (level.clamp(0.0, 1.0) * 12.0).round() as u8]
    }

    /// Writes `text` to the display from cell `at` (56 cells a line, two lines); `extender` for side units.
    pub fn display(at: u8, text: &str, extender: bool) -> Vec<u8> {
        let mut m = vec![0xF0, 0x00, 0x00, 0x66, if extender { 0x15 } else { 0x14 }, 0x12, at.min(111)];
        m.extend(
            text.chars()
                .take(112 - usize::from(at.min(111)))
                .map(|c| if c.is_ascii() && c >= ' ' { c as u8 } else { b'?' }),
        );
        m.push(0xF7);
        m
    }
}

/// What a HUI surface sends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HuiEvent {
    /// The surface checks the host is there; answer with [`Hui::PONG`].
    Ping,
    Fader {
        strip: u8,
        value: f32,
    },
    Switch {
        zone: u8,
        port: u8,
        down: bool,
    },
    Knob {
        strip: u8,
        step: i8,
    },
}

/// Reads a HUI surface, which sends faders and switches as pairs of controller messages.
#[derive(Debug, Default)]
pub struct Hui {
    zone: u8,
    high: [u8; 8],
}

impl Hui {
    pub const PONG: [u8; 3] = [0x90, 0x00, 0x7F];

    pub fn read(&mut self, m: &[u8]) -> Option<HuiEvent> {
        match *m {
            [0x90, 0, 0] => Some(HuiEvent::Ping),
            [0xB0, 0x0F, z] => {
                self.zone = z;
                None
            }
            [0xB0, 0x2F, v] => Some(HuiEvent::Switch { zone: self.zone, port: v & 0xF, down: v & 0x40 != 0 }),
            [0xB0, c, v] if c < 8 => {
                self.high[usize::from(c)] = v;
                None
            }
            [0xB0, c, v] if (0x20..0x28).contains(&c) => {
                let high = self.high[usize::from(c - 0x20)];
                Some(HuiEvent::Fader {
                    strip: c - 0x20,
                    value: f32::from(u16::from(high) << 7 | u16::from(v)) / 16383.0,
                })
            }
            [0xB0, c, v] if (0x40..0x48).contains(&c) => {
                let n = (v & 0x3F) as i8;
                Some(HuiEvent::Knob { strip: c - 0x40, step: if v & 0x40 != 0 { n } else { -n } })
            }
            _ => None,
        }
    }

    pub fn fader(strip: u8, value: f32) -> [[u8; 3]; 2] {
        let v = (value.clamp(0.0, 1.0) * 16383.0).round() as u16;
        let s = strip.min(7);
        [[0xB0, s, (v >> 7) as u8], [0xB0, 0x20 + s, v as u8 & 0x7F]]
    }

    pub fn light(zone: u8, port: u8, on: bool) -> [[u8; 3]; 2] {
        [[0xB0, 0x0C, zone & 0x7F], [0xB0, 0x2C, (if on { 0x40 } else { 0 }) | (port & 0xF)]]
    }
}

/// What puts a grid into the mode its pads are read and lit in, by its port's name; empty when it starts in it.
pub fn hello(port: &str) -> Vec<u8> {
    let name = port.to_ascii_lowercase();
    let device = match () {
        () if name.contains("launchpad x") || name.contains("lpx") => 0x0C,
        () if name.contains("launchpad mini mk3") || name.contains("lpminimk3") => 0x0D,
        () if name.contains("launchpad pro mk3") || name.contains("lppromk3") => 0x0E,
        () => return Vec::new(),
    };
    vec![0xF0, 0x00, 0x20, 0x29, 0x02, device, 0x0E, 0x01, 0xF7]
}

/// The buttons round a grid's pads, counted from the left and from the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top(u8),
    Side(u8),
}

impl Layout {
    /// The button beside the pads a message is, and whether it goes down.
    pub fn edge(self, [status, n, v]: [u8; 3]) -> Option<(Edge, bool)> {
        let on = v > 0 && status & 0xF0 != 0x80;
        let edge = match (self, status & 0xF0, n) {
            (Layout::Tens, 0xB0, 91..=98) => Edge::Top(n - 91),
            (Layout::Tens, 0xB0, 104..=111) => Edge::Top(n - 104),
            (Layout::Tens, _, 19..=89) if n % 10 == 9 => Edge::Side(8 - n / 10),
            (Layout::Eights, 0x80 | 0x90, 64..=71) => Edge::Top(n - 64),
            (Layout::Eights, 0x80 | 0x90, 100..=107) => Edge::Top(n - 100),
            (Layout::Eights, 0x80 | 0x90, 82..=89) => Edge::Side(n - 82),
            (Layout::Eights, 0x80 | 0x90, 112..=119) => Edge::Side(n - 112),
            _ => return None,
        };
        Some((edge, on))
    }

    /// Lights a button beside the pads, by each number the makes of this layout give it.
    pub fn light_edge(self, e: Edge, colour: u8) -> Vec<[u8; 3]> {
        let c = colour & 0x7F;
        match (self, e) {
            (Layout::Tens, Edge::Top(n)) => vec![[0xB0, 91 + n.min(7), c], [0xB0, 104 + n.min(7), c]],
            (Layout::Tens, Edge::Side(n)) => {
                let at = 89 - 10 * n.min(7);
                vec![[0xB0, at, c], [0x90, at, c]]
            }
            // These have one colour: lit or not.
            (Layout::Eights, Edge::Top(n)) => vec![[0x90, 64 + n.min(7), c.min(1)], [0x90, 100 + n.min(7), c.min(1)]],
            (Layout::Eights, Edge::Side(n)) => vec![[0x90, 82 + n.min(7), c.min(1)], [0x90, 112 + n.min(7), c.min(1)]],
        }
    }

    /// The pad (row, column) a note is, rows from the bottom.
    pub fn pad(self, note: u8) -> Option<(u8, u8)> {
        match self {
            Layout::Tens => {
                let (row, col) = (note / 10, note % 10);
                if (1..=8).contains(&row) && (1..=8).contains(&col) { Some((row - 1, col - 1)) } else { None }
            }
            Layout::Eights => (note < 64).then_some((note / 8, note % 8)),
        }
    }

    /// Lights a pad in the grid's own colour number (velocity).
    pub fn light(self, row: u8, col: u8, colour: u8) -> [u8; 3] {
        let (row, col) = (row.min(7), col.min(7));
        let note = match self {
            Layout::Tens => 11 + 10 * row + col,
            Layout::Eights => row * 8 + col,
        };
        [0x90, note, colour & 0x7F]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_names_give_profiles() {
        assert_eq!(profile("X-Touch INT"), Some(Profile::Mackie));
        assert_eq!(profile("Launchpad X LPX MIDI"), Some(Profile::Grid(Layout::Tens)));
        assert_eq!(profile("APC mini mk2"), Some(Profile::Grid(Layout::Eights)));
        assert_eq!(profile("MPK mini 3"), Some(Profile::Keys));
        assert_eq!(profile("DDJ-FLX4"), None);
    }

    #[test]
    fn mackie_reads_what_it_writes() {
        let Some(Mackie::Fader { strip: 3, value }) = Mackie::read(&Mackie::fader(3, 0.5)) else { panic!() };
        assert!((value - 0.5).abs() < 1e-3);
        assert_eq!(Mackie::read(&[0x90, 0x69, 0x7F]), Some(Mackie::Touch { strip: 1, down: true }));
        assert_eq!(Mackie::read(&[0xB0, 0x12, 0x43]), Some(Mackie::Knob { strip: 2, step: -3 }));
        assert_eq!(Mackie::read(&[0xB0, 0x3C, 0x01]), Some(Mackie::Jog { step: 1 }));
        assert_eq!(Mackie::light(0x5E, true, false), [0x90, 0x5E, 0x7F]);
        assert_eq!(Mackie::ring(0, 1, 1.0), [0xB0, 0x30, 0x1B]);
        assert_eq!(Mackie::meter(2, 1.0), [0xD0, 0x2C]);
        assert_eq!(Mackie::display(0, "Hi", false), [0xF0, 0, 0, 0x66, 0x14, 0x12, 0, b'H', b'i', 0xF7]);
    }

    #[test]
    fn hui_pairs_bytes_and_zones() {
        let mut h = Hui::default();
        assert_eq!(h.read(&[0x90, 0, 0]), Some(HuiEvent::Ping));
        let [a, b] = Hui::fader(2, 1.0);
        assert_eq!(h.read(&a), None);
        assert_eq!(h.read(&b), Some(HuiEvent::Fader { strip: 2, value: 1.0 }));
        let [z, p] = Hui::light(0x0E, 3, true);
        h.read(&[0xB0, 0x0F, z[2]]);
        assert_eq!(h.read(&[0xB0, 0x2F, p[2]]), Some(HuiEvent::Switch { zone: 0x0E, port: 3, down: true }));
    }

    #[test]
    fn grid_pads_round_trip() {
        for layout in [Layout::Tens, Layout::Eights] {
            for (r, c) in [(0, 0), (7, 7), (3, 5)] {
                assert_eq!(layout.pad(layout.light(r, c, 5)[1]), Some((r, c)));
            }
        }
        assert_eq!(Layout::Tens.pad(19), None);
        for layout in [Layout::Tens, Layout::Eights] {
            for e in [Edge::Top(0), Edge::Top(7), Edge::Side(0), Edge::Side(7)] {
                for m in layout.light_edge(e, 1) {
                    assert_eq!(layout.edge(m), Some((e, true)), "{layout:?} {m:?}");
                }
            }
        }
        assert_eq!(Layout::Tens.edge([0x90, 45, 1]), None, "a pad is no edge");
        assert_eq!(hello("Launchpad X LPX MIDI")[5], 0x0C);
        assert!(hello("APC mini mk2").is_empty());
    }
}
