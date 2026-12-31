//! MIDI learn: arm a parameter by its id, move a knob, key or pad, and that control drives the parameter from then
//! on. Bindings are kept as plain text lines, one per binding, and values come out from 0 to 1 scaled to the range.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// What on the gear drives a binding, channels counted from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Control {
        channel: u8,
        number: u8,
    },
    /// A controller sent as a high byte on `number` and a low byte on `number + 32`.
    Wide {
        channel: u8,
        number: u8,
    },
    Note {
        channel: u8,
        note: u8,
    },
    Bend {
        channel: u8,
    },
    Pressure {
        channel: u8,
    },
    /// How hard one key or pad is held down.
    Touch {
        channel: u8,
        note: u8,
    },
    /// A program change: a press with no release.
    Program {
        channel: u8,
        number: u8,
    },
    /// A numbered parameter past the controllers (NRPN), sent as its number and then its value.
    Numbered {
        channel: u8,
        number: u16,
    },
}

/// How the control's messages become the parameter's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The position as sent; a note's velocity.
    Absolute,
    /// Endless encoders: 1 to 63 up, 127 down to 64 down.
    Relative,
    /// Each press flips between off and on.
    Toggle,
    /// On while held.
    Gate,
    /// Endless encoders whose bit 64 means down: 1 to 63 up, 65 to 127 down by 1 to 63.
    Signed,
    /// Endless encoders about 64: 65 up by one, 63 down by one.
    Offset,
}

impl Mode {
    pub const ALL: [Mode; 6] = [Mode::Absolute, Mode::Relative, Mode::Toggle, Mode::Gate, Mode::Signed, Mode::Offset];

    /// How far an endless encoder's byte turns; none for the other modes.
    pub fn turn(self, v: u8) -> Option<f32> {
        let v = f32::from(v & 0x7F);
        match self {
            Mode::Relative => Some(if v < 64.0 { v } else { v - 128.0 }),
            Mode::Signed => Some(if v < 64.0 { v } else { 64.0 - v }),
            Mode::Offset => Some(v - 64.0),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub source: Source,
    pub param: String,
    pub mode: Mode,
    pub low: f32,
    pub high: f32,
    /// From -1 to 1 how the travel is bent: over 0 the control starts slow, under 0 fast, both ends staying put.
    pub bend: f32,
    /// The device it is on, as the caller names it; empty for any.
    pub port: String,
}

/// Travel `u` bent by `by`, and back when `undo`.
fn bent(u: f32, by: f32, undo: bool) -> f32 {
    let p = 4f32.powf(if undo { -by } else { by });
    if by == 0.0 { u } else { u.powf(p) }
}

impl Binding {
    /// The value for the control at `u`, 0 to 1.
    fn value(&self, u: f32) -> f32 {
        self.low + bent(u, self.bend, false) * (self.high - self.low)
    }

    /// Where the control stands for `value`. A range may run backwards, for a control turned the other way.
    pub fn place(&self, value: f32) -> f32 {
        let span = if self.high == self.low { 1.0 } else { self.high - self.low };
        bent(((value - self.low) / span).clamp(0.0, 1.0), self.bend, true)
    }

    /// It as a line of text, which [`Binding::parse`] reads.
    pub fn line(&self) -> String {
        let src = match self.source {
            Source::Control { channel, number } => format!("cc {channel} {number}"),
            Source::Wide { channel, number } => format!("wide {channel} {number}"),
            Source::Note { channel, note } => format!("note {channel} {note}"),
            Source::Bend { channel } => format!("bend {channel}"),
            Source::Pressure { channel } => format!("pressure {channel}"),
            Source::Touch { channel, note } => format!("touch {channel} {note}"),
            Source::Program { channel, number } => format!("program {channel} {number}"),
            Source::Numbered { channel, number } => format!("nrpn {channel} {number}"),
        };
        let mode = ["absolute", "relative", "toggle", "gate", "signed", "offset"][self.mode as usize];
        format!("{}\t{src}\t{mode}\t{}\t{}\t{}\t{}", self.param, self.low, self.high, self.bend, self.port)
    }

    pub fn parse(line: &str) -> Option<Self> {
        let mut f = line.split('\t');
        let (param, src, mode) = (f.next()?, f.next()?, f.next()?);
        let low = f.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let high = f.next().and_then(|v| v.parse().ok()).unwrap_or(1.0);
        let bend =
            f.next().and_then(|v| v.parse::<f32>().ok()).filter(|b| b.is_finite()).unwrap_or(0.0).clamp(-1.0, 1.0);
        let port = f.next().unwrap_or_default().to_owned();
        let mut s = src.split(' ');
        let kind = s.next()?;
        let mut n = || s.next().and_then(|v| v.parse::<u16>().ok());
        let channel = n()?.min(15) as u8;
        let mut seven = || n().map(|v| v.min(127) as u8);
        let source = match kind {
            "cc" => Source::Control { channel, number: seven()? },
            "wide" => Source::Wide { channel, number: seven()?.min(31) },
            "note" => Source::Note { channel, note: seven()? },
            "touch" => Source::Touch { channel, note: seven()? },
            "program" => Source::Program { channel, number: seven()? },
            "nrpn" => Source::Numbered { channel, number: n()?.min(16_383) },
            "bend" => Source::Bend { channel },
            "pressure" => Source::Pressure { channel },
            _ => return None,
        };
        let mode = match mode {
            "relative" => Mode::Relative,
            "toggle" => Mode::Toggle,
            "gate" => Mode::Gate,
            "signed" => Mode::Signed,
            "offset" => Mode::Offset,
            _ => Mode::Absolute,
        };
        Some(Binding { source, param: param.to_string(), mode, low, high, bend, port })
    }
}

#[derive(Clone, Debug)]
struct First {
    param: String,
    port: String,
    source: Source,
    value: u8,
}

/// The bindings, the one being learned, and each parameter's last value (for relative and toggle modes).
#[derive(Debug, Default)]
pub struct Learn {
    armed: Option<String>,
    /// The binding just learned from a controller below 32, made wide if its low byte follows.
    fresh: Option<usize>,
    bindings: Vec<Binding>,
    values: HashMap<String, f32>,
    /// High bytes still waiting for their low ones, by device, channel and controller.
    high_bytes: HashMap<(u64, u8, u8), u8>,
    /// By device and channel the numbered parameter spoken of (its high and low byte) and its value's high byte.
    numbered: HashMap<(u64, u8), [u8; 3]>,
    /// The parameter just learned, by which control of which device, and what that sent then: its next message tells
    /// an endless one.
    first: Option<First>,
    /// What was learned turned out an endless one, or one of two bytes, since [`Learn::told`] was last asked.
    told: bool,
    /// One control may drive several parameters: learning it again adds to what it does.
    pub several: bool,
}

impl Learn {
    /// The next control moved is bound to `param`, replacing what drove it before.
    pub fn arm(&mut self, param: &str) {
        self.armed = Some(param.to_string());
        self.fresh = None;
    }

    pub fn cancel(&mut self) {
        self.armed = None;
    }

    pub fn armed(&self) -> Option<&str> {
        self.armed.as_deref()
    }

    pub fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    pub fn forget(&mut self, param: &str) {
        self.bindings.retain(|b| b.param != param);
        self.fresh = None;
    }

    /// Sets how `param`'s control is read and the range it covers.
    pub fn set_mode(&mut self, param: &str, mode: Mode, low: f32, high: f32) {
        for b in self.bindings.iter_mut().filter(|b| b.param == param) {
            (b.mode, b.low, b.high) = (mode, low, high);
        }
    }

    /// Tells the current value of a parameter changed elsewhere, so relative and toggle moves start from it.
    pub fn set_value(&mut self, param: &str, value: f32) {
        self.values.insert(param.to_string(), value);
    }

    /// Takes one whole MIDI message from any device: see [`Learn::from`].
    pub fn message(&mut self, m: &[u8]) -> Vec<(String, f32)> {
        self.from("", m)
    }

    /// The value a message on a device's channel completes for a numbered parameter, 0 to 1, and which that is.
    fn number(&mut self, on: (u64, u8), d1: u8, d2: u8) -> Option<(u16, f32)> {
        let n = self.numbered.entry(on).or_insert([0x7f, 0x7f, 0]);
        match d1 {
            99 => n[0] = d2,
            98 => n[1] = d2,
            // A registered one is spoken of instead.
            100 | 101 => *n = [0x7f, 0x7f, 0],
            6 => n[2] = d2,
            _ => {}
        }
        let number = u16::from(n[0]) << 7 | u16::from(n[1]);
        // All ones is none at all.
        (matches!(d1, 6 | 38) && number != 0x3fff).then(|| {
            let v =
                if d1 == 6 { f32::from(d2) / 127.0 } else { f32::from(u16::from(n[2]) << 7 | u16::from(d2)) / 16383.0 };
            (number, v)
        })
    }

    /// An endless knob sends the same few steps again and again, which no other knob does: tells which kind it is.
    fn tell_endless(&mut self, port: &str, source: Source, v: u8) {
        let Some(first) = self.first.take_if(|f| f.source == source && f.port == port) else { return };
        if v != first.value {
            return;
        }
        let mode = match v {
            1..=7 | 121..=127 => Mode::Relative,
            57..=63 | 65..=71 => Mode::Offset,
            _ => return,
        };
        // One that turned out to send two bytes is a fader, however slowly it goes.
        let it = |b: &&mut Binding| b.param == first.param && b.source == source && b.mode == Mode::Absolute;
        for b in self.bindings.iter_mut().filter(it) {
            (b.mode, self.told) = (mode, true);
        }
    }

    /// Whether a control learned turned out otherwise than it began since this was last asked: it is to be saved anew.
    pub fn told(&mut self) -> bool {
        std::mem::take(&mut self.told)
    }

    /// Takes one whole MIDI message from the device `port`: learns from it while armed, else gives each bound
    /// parameter's new value.
    pub fn from(&mut self, port: &str, m: &[u8]) -> Vec<(String, f32)> {
        let Some(&status) = m.first().filter(|s| (0x80..0xF0).contains(*s)) else { return Vec::new() };
        let channel = status & 0xF;
        let device = {
            let mut h = std::hash::DefaultHasher::new();
            port.hash(&mut h);
            h.finish()
        };
        let (d1, d2) = (m.get(1).copied().unwrap_or(0), m.get(2).copied().unwrap_or(0));
        if status & 0xF0 == 0xB0
            && (32..64).contains(&d1)
            && let Some(i) = self.fresh
            && self.bindings[i].source == (Source::Control { channel, number: d1 - 32 })
            && self.bindings[i].port == port
        {
            (self.fresh, self.told) = (None, true);
            self.bindings[i].source = Source::Wide { channel, number: d1 - 32 };
            return Vec::new();
        }
        // Its low byte comes right after it or not at all: another control of the device in between is just that.
        let other = |i: &usize| {
            let b = &self.bindings[*i];
            b.port == port && b.source != (Source::Control { channel, number: d1 })
        };
        if status & 0xF0 == 0xB0 && self.fresh.as_ref().is_some_and(other) {
            self.fresh = None;
        }
        let numbered = if status & 0xF0 == 0xB0 { self.number((device, channel), d1, d2) } else { None };
        if status & 0xF0 == 0xB0 {
            self.tell_endless(port, Source::Control { channel, number: d1 }, d2);
        }
        if let Some(param) = self.armed.take() {
            let (source, mode) = match status & 0xF0 {
                0xB0 if let Some((number, _)) = numbered => (Source::Numbered { channel, number }, Mode::Absolute),
                // The number to come, and what tells every note to stop, are no control's own.
                0xB0 if matches!(d1, 98..=101 | 120..) => {
                    self.armed = Some(param);
                    return Vec::new();
                }
                0xA0 => (Source::Touch { channel, note: d1 }, Mode::Absolute),
                0xC0 => (Source::Program { channel, number: d1 }, Mode::Toggle),
                0x90 if d2 > 0 => (Source::Note { channel, note: d1 }, Mode::Toggle),
                0xB0 => (Source::Control { channel, number: d1 }, Mode::Absolute),
                0xE0 => (Source::Bend { channel }, Mode::Absolute),
                0xD0 => (Source::Pressure { channel }, Mode::Absolute),
                _ => {
                    self.armed = Some(param);
                    return Vec::new();
                }
            };
            let several = self.several;
            self.bindings.retain(|b| b.param != param && (several || b.source != source || b.port != port));
            let first = || First { param: param.clone(), port: port.to_owned(), source, value: d2 };
            self.first = matches!(source, Source::Control { .. }).then(first);
            self.fresh =
                (matches!(source, Source::Control { number, .. } if number < 32)).then_some(self.bindings.len());
            let port = port.to_owned();
            self.bindings.push(Binding { source, param, mode, low: 0.0, high: 1.0, bend: 0.0, port });
            return Vec::new();
        }
        let mut out = Vec::new();
        for b in self.bindings.iter().filter(|b| b.port.is_empty() || port.is_empty() || b.port == port) {
            let last = self.values.get(&b.param).map_or(0.0, |v| b.place(*v));
            let unit = match (b.source, status & 0xF0) {
                (Source::Control { channel: c, number }, 0xB0) if c == channel && number == d1 => match b.mode {
                    Mode::Relative | Mode::Signed | Mode::Offset => {
                        b.mode.turn(d2).map(|step| (last + step / 127.0).clamp(0.0, 1.0))
                    }
                    Mode::Toggle => (d2 >= 64).then_some(if last >= 0.5 { 0.0 } else { 1.0 }),
                    Mode::Gate => Some(if d2 >= 64 { 1.0 } else { 0.0 }),
                    Mode::Absolute => Some(f32::from(d2) / 127.0),
                },
                (Source::Wide { channel: c, number }, 0xB0) if c == channel && number == d1 => {
                    self.high_bytes.insert((device, c, number), d2);
                    Some(f32::from(d2) / 127.0)
                }
                (Source::Wide { channel: c, number }, 0xB0) if c == channel && number + 32 == d1 => {
                    let high = self.high_bytes.get(&(device, c, number)).copied().unwrap_or(0);
                    Some(f32::from(u16::from(high) << 7 | u16::from(d2)) / 16383.0)
                }
                (Source::Note { channel: c, note }, 0x80 | 0x90) if c == channel && note == d1 => {
                    let down = status & 0xF0 == 0x90 && d2 > 0;
                    match b.mode {
                        Mode::Toggle => down.then_some(if last >= 0.5 { 0.0 } else { 1.0 }),
                        Mode::Absolute => down.then_some(f32::from(d2) / 127.0),
                        _ => Some(if down { 1.0 } else { 0.0 }),
                    }
                }
                (Source::Bend { channel: c }, 0xE0) if c == channel => {
                    Some(f32::from(u16::from(d2) << 7 | u16::from(d1)) / 16383.0)
                }
                (Source::Pressure { channel: c }, 0xD0) if c == channel => Some(f32::from(d1) / 127.0),
                (Source::Touch { channel: c, note }, 0xA0) if c == channel && note == d1 => Some(f32::from(d2) / 127.0),
                (Source::Program { channel: c, number }, 0xC0) if c == channel && number == d1 => match b.mode {
                    Mode::Toggle => Some(if last >= 0.5 { 0.0 } else { 1.0 }),
                    _ => Some(1.0),
                },
                (Source::Numbered { channel: c, number }, 0xB0) if c == channel => {
                    numbered.filter(|n| n.0 == number).map(|n| n.1)
                }
                _ => None,
            };
            if let Some(u) = unit {
                out.push((b.param.clone(), b.value(u)));
            }
        }
        for (param, v) in &out {
            self.values.insert(param.clone(), *v);
        }
        out
    }

    /// What lights or moves the controls bound to `param` on the device `port` (any, when empty) to show `value` (in
    /// its range): rings, motor faders, pads.
    pub fn echo(&self, port: &str, param: &str, value: f32) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let there = |b: &&Binding| b.param == param && (b.port.is_empty() || port.is_empty() || b.port == port);
        for b in self.bindings.iter().filter(there) {
            let unit = b.place(value);
            let seven = (unit * 127.0).round() as u8;
            match b.source {
                Source::Control { channel, number } => out.push(vec![0xB0 | channel, number, seven]),
                Source::Wide { channel, number } => {
                    let v = (unit * 16383.0).round() as u16;
                    out.push(vec![0xB0 | channel, number, (v >> 7) as u8]);
                    out.push(vec![0xB0 | channel, number + 32, v as u8 & 0x7F]);
                }
                Source::Note { channel, note } => {
                    out.push(vec![0x90 | channel, note, if unit > 0.5 { 0x7F } else { 0 }])
                }
                Source::Numbered { channel, number } => {
                    let v = (unit * 16383.0).round() as u16;
                    let bytes = [
                        (99, (number >> 7) as u8),
                        (98, number as u8 & 0x7F),
                        (6, (v >> 7) as u8),
                        (38, v as u8 & 0x7F),
                    ];
                    out.extend(bytes.map(|(cc, b)| vec![0xB0 | channel, cc, b]));
                }
                Source::Bend { .. } | Source::Pressure { .. } | Source::Touch { .. } | Source::Program { .. } => {}
            }
        }
        out
    }

    /// Changes binding `n` as it is asked to be.
    pub fn change(&mut self, n: usize, change: impl FnOnce(&mut Binding)) {
        if let Some(b) = self.bindings.get_mut(n) {
            change(b);
        }
    }

    /// Has `new` be all the bindings there are. One just learned is still told from what its control sends next.
    pub fn put(&mut self, new: Vec<Binding>) {
        let fresh = self.fresh.map(|i| self.bindings[i].param.clone());
        self.fresh = fresh.and_then(|p| new.iter().position(|b| b.param == p));
        self.bindings = new;
    }

    /// Whether a message of the device `port` is from a control that is bound, whatever comes of it.
    pub fn drives(&self, port: &str, m: &[u8]) -> bool {
        let (Some(&status), d1) = (m.first(), m.get(1).copied().unwrap_or(0)) else { return false };
        let ch = status & 0xF;
        self.bindings.iter().filter(|b| b.port.is_empty() || port.is_empty() || b.port == port).any(|b| {
            let (kind, on) = match b.source {
                Source::Control { channel, number } => (0xB0, channel == ch && number == d1),
                Source::Wide { channel, number } => (0xB0, channel == ch && (number == d1 || number + 32 == d1)),
                Source::Note { channel, note } => (0x90, channel == ch && note == d1),
                Source::Bend { channel } => (0xE0, channel == ch),
                Source::Pressure { channel } => (0xD0, channel == ch),
                Source::Touch { channel, note } => (0xA0, channel == ch && note == d1),
                Source::Program { channel, number } => (0xC0, channel == ch && number == d1),
                Source::Numbered { channel, .. } => (0xB0, channel == ch && matches!(d1, 6 | 38 | 98 | 99)),
            };
            on && (kind == status & 0xF0 || kind == 0x90 && status & 0xF0 == 0x80)
        })
    }

    pub fn save(&self) -> String {
        self.bindings.iter().map(|b| b.line() + "\n").collect()
    }

    /// Reads what [`Learn::save`] wrote; lines it does not understand are skipped.
    pub fn load(text: &str) -> Self {
        Learn { bindings: text.lines().filter_map(Binding::parse).collect(), ..Self::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bound_value_is_echoed_to_its_control() {
        let mut l = Learn::default();
        l.arm("vol");
        l.message(&[0xB2, 7, 10]);
        l.arm("mute");
        l.message(&[0x91, 36, 100]);
        assert_eq!(l.echo("", "vol", 1.0), vec![vec![0xB2, 7, 127]]);
        assert_eq!(l.echo("", "mute", 1.0), vec![vec![0x91, 36, 127]]);
        assert_eq!(l.echo("", "pan", 1.0), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn a_moved_knob_drives_the_armed_parameter() {
        let mut l = Learn::default();
        l.arm("studio.synth.cutoff");
        assert!(l.message(&[0xB2, 74, 10]).is_empty());
        assert_eq!(l.armed(), None);
        assert_eq!(l.message(&[0xB2, 74, 127]), [("studio.synth.cutoff".to_string(), 1.0)]);
        assert!(l.message(&[0xB3, 74, 127]).is_empty());
    }

    #[test]
    fn a_low_byte_after_learning_makes_the_binding_wide() {
        let mut l = Learn::default();
        l.arm("mix.volume");
        l.message(&[0xB0, 7, 3]);
        l.message(&[0xB0, 39, 0]);
        assert_eq!(l.bindings()[0].source, Source::Wide { channel: 0, number: 7 });
        l.message(&[0xB0, 7, 3]);
        assert_eq!(l.bindings()[0].mode, Mode::Absolute);
        // Two knobs whose numbers happen to be so far apart are two knobs.
        let mut two = Learn::default();
        two.arm("a");
        for m in [[0xB0, 7, 3], [0xB0, 20, 1], [0xB0, 39, 5]] {
            two.message(&m);
        }
        assert_eq!(two.bindings()[0].source, Source::Control { channel: 0, number: 7 });
        l.message(&[0xB0, 7, 127]);
        let v = l.message(&[0xB0, 39, 127]);
        assert_eq!(v, [("mix.volume".to_string(), 1.0)]);
    }

    #[test]
    fn notes_toggle_and_encoders_step() {
        let mut l = Learn::default();
        l.arm("mute");
        l.message(&[0x99, 36, 100]);
        assert_eq!(l.message(&[0x99, 36, 90])[0].1, 1.0);
        assert!(l.message(&[0x89, 36, 0]).is_empty());
        assert_eq!(l.message(&[0x99, 36, 90])[0].1, 0.0);
        l.arm("pan");
        l.message(&[0xB0, 80, 1]);
        l.set_mode("pan", Mode::Relative, -1.0, 1.0);
        l.set_value("pan", 0.0);
        let up = l.message(&[0xB0, 80, 10])[0].1;
        assert!((up - 20.0 / 127.0).abs() < 1e-6, "{up}");
        let down = l.message(&[0xB0, 80, 118])[0].1;
        assert!(down.abs() < 1e-6, "{down}");
    }

    #[test]
    fn encoders_of_each_kind_and_a_backwards_range() {
        assert_eq!([Mode::Relative, Mode::Signed, Mode::Offset].map(|m| m.turn(127).unwrap()), [-1.0, -63.0, 63.0]);
        assert_eq!([Mode::Relative, Mode::Signed, Mode::Offset].map(|m| m.turn(65).unwrap()), [-63.0, -1.0, 1.0]);
        let mut l = Learn::default();
        l.arm("vol");
        l.message(&[0xB0, 40, 1]);
        l.set_mode("vol", Mode::Absolute, 1.0, 0.0);
        assert_eq!(l.message(&[0xB0, 40, 127])[0].1, 0.0);
        assert_eq!(l.echo("", "vol", 0.0), vec![vec![0xB0, 40, 127]], "shown turned the same way");
        l.set_mode("vol", Mode::Offset, 0.0, 1.0);
        assert_eq!(Learn::load(&l.save()).bindings(), l.bindings());
    }

    #[test]
    fn learning_again_replaces_and_survives_saving() {
        let mut l = Learn::default();
        l.arm("a");
        l.message(&[0xE0, 0, 64]);
        l.arm("b");
        l.message(&[0xE0, 0, 64]);
        l.arm("a");
        l.message(&[0x80, 1, 0]);
        l.message(&[0xD5, 3]);
        assert_eq!(l.bindings().len(), 2);
        l.set_mode("a", Mode::Gate, 0.0, 2.0);
        let back = Learn::load(&(l.save() + "junk line\n"));
        assert_eq!(back.bindings(), l.bindings());
        assert_eq!(back.bindings()[1].source, Source::Pressure { channel: 5 });
    }

    #[test]
    fn two_devices_sending_the_same_control_drive_two_things() {
        let mut l = Learn::default();
        for (port, param) in [("left", "a"), ("right", "b")] {
            l.arm(param);
            l.from(port, &[0xB0, 7, 10]);
        }
        assert_eq!(l.from("left", &[0xB0, 7, 127]), [("a".to_string(), 1.0)]);
        assert_eq!(l.from("right", &[0xB0, 7, 0]), [("b".to_string(), 0.0)]);
        assert!(l.from("third", &[0xB0, 7, 0]).is_empty());
        assert_eq!(l.echo("right", "a", 1.0), Vec::<Vec<u8>>::new(), "only its own device is told");
        l.change(0, |b| b.port.clear());
        assert_eq!(l.from("third", &[0xB0, 7, 127]).len(), 1, "from any device");
        // One control for several things when it is asked for, else it moves over.
        l.several = true;
        l.arm("c");
        l.from("right", &[0xB0, 7, 1]);
        assert_eq!(l.from("right", &[0xB0, 7, 127]).len(), 3);
        l.several = false;
        l.arm("d");
        l.from("right", &[0xB0, 7, 1]);
        assert_eq!(l.bindings().iter().map(|b| b.param.as_str()).collect::<Vec<_>>(), ["a", "d"]);
        assert_eq!(Learn::load(&l.save()).bindings(), l.bindings());
    }

    #[test]
    fn endless_knobs_are_told_from_others_as_they_are_learned() {
        let learned = |bytes: &[u8]| {
            let mut l = Learn::default();
            l.arm("x");
            bytes.iter().for_each(|b| drop(l.message(&[0xB0, 40, *b])));
            l.bindings()[0].mode
        };
        // A fader sending the same on another device stays one.
        let mut l = Learn::default();
        for (port, param, sent) in [("a", "fader", &[9][..]), ("b", "knob", &[1, 1][..])] {
            l.arm(param);
            sent.iter().for_each(|b| drop(l.from(port, &[0xB0, 7, *b])));
        }
        assert_eq!([l.bindings()[0].mode, l.bindings()[1].mode], [Mode::Absolute, Mode::Relative]);
        assert!(l.told() && !l.told());
        assert_eq!(learned(&[1, 1]), Mode::Relative);
        assert_eq!(learned(&[127, 127]), Mode::Relative);
        assert_eq!(learned(&[65, 65]), Mode::Offset);
        assert_eq!(learned(&[1, 2, 3, 3]), Mode::Absolute, "a knob turned slowly from its end");
        assert_eq!(learned(&[127, 0, 127]), Mode::Absolute, "a button");
    }

    #[test]
    fn every_kind_of_message_can_be_learned() {
        let mut l = Learn::default();
        l.arm("fine");
        // A numbered parameter: only its value names the control.
        for m in [[0xB3, 99, 2], [0xB3, 98, 5], [0xB3, 6, 10]] {
            l.message(&m);
        }
        assert_eq!(l.bindings()[0].source, Source::Numbered { channel: 3, number: 261 });
        l.message(&[0xB3, 6, 127]);
        assert_eq!(l.message(&[0xB3, 38, 127]), [("fine".to_string(), 1.0)]);
        l.message(&[0xB3, 98, 6]);
        assert!(l.message(&[0xB3, 6, 127]).is_empty(), "another number");
        assert_eq!(l.echo("", "fine", 1.0)[3], [0xB3, 38, 127]);
        // Another device speaking of another number between is not in the way.
        for (port, m) in [("a", [0xB3, 99, 2]), ("a", [0xB3, 98, 5]), ("b", [0xB3, 99, 0]), ("b", [0xB3, 98, 9])] {
            l.from(port, &m);
        }
        assert_eq!(l.from("a", &[0xB3, 6, 127]).len(), 1);
        l.arm("hold");
        l.message(&[0xA0, 40, 9]);
        assert_eq!(l.message(&[0xA0, 40, 127])[0].1, 1.0);
        l.arm("next");
        l.message(&[0xB0, 123, 0]);
        assert_eq!(l.armed(), Some("next"), "all notes off is no control");
        l.message(&[0xC1, 4]);
        assert_eq!([l.message(&[0xC1, 4])[0].1, l.message(&[0xC1, 4])[0].1], [1.0, 0.0]);
        assert_eq!(Learn::load(&l.save()).bindings(), l.bindings());
    }

    #[test]
    fn a_bound_control_is_known_by_all_it_sends() {
        let mut l = Learn::default();
        for (param, m) in [("a", [0xE2, 0, 9]), ("b", [0x91, 40, 9])] {
            l.arm(param);
            l.from("box", &m);
        }
        for m in [[0xE2, 5, 5], [0x91, 40, 0], [0x81, 40, 0]] {
            assert!(l.drives("box", &m) && !l.drives("other", &m), "{m:x?}");
        }
        assert!(!l.drives("box", &[0x91, 41, 9]) && !l.drives("box", &[0xE1, 0, 0]) && !l.drives("box", &[]));
    }

    #[test]
    fn a_bent_range_keeps_its_ends_and_is_shown_where_it_stands() {
        let mut l = Learn::default();
        l.arm("cut");
        l.message(&[0xB0, 74, 9]);
        l.change(0, |b| (b.low, b.high, b.bend) = (0.2, 0.8, 0.5));
        let at = |l: &mut Learn, v| l.message(&[0xB0, 74, v])[0].1;
        assert!((at(&mut l, 0) - 0.2).abs() < 1e-6 && (at(&mut l, 127) - 0.8).abs() < 1e-6);
        let mid = at(&mut l, 64);
        assert!(mid < 0.4, "slow at first: {mid}");
        assert_eq!(l.echo("", "cut", mid), [[0xB0, 74, 64]]);
        assert_eq!(Learn::load(&l.save()).bindings(), l.bindings());
    }
}
