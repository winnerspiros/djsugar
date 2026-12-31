//! MIDI learn: arm a parameter by its id, move a knob, key or pad, and that control drives the parameter from then
//! on. Bindings are kept as plain text lines, one per binding, and values come out from 0 to 1 scaled to the range.

use std::collections::HashMap;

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
}

impl Binding {
    fn line(&self) -> String {
        let src = match self.source {
            Source::Control { channel, number } => format!("cc {channel} {number}"),
            Source::Wide { channel, number } => format!("wide {channel} {number}"),
            Source::Note { channel, note } => format!("note {channel} {note}"),
            Source::Bend { channel } => format!("bend {channel}"),
            Source::Pressure { channel } => format!("pressure {channel}"),
        };
        let mode = ["absolute", "relative", "toggle", "gate", "signed", "offset"][self.mode as usize];
        format!("{}\t{src}\t{mode}\t{}\t{}", self.param, self.low, self.high)
    }

    fn parse(line: &str) -> Option<Self> {
        let mut f = line.split('\t');
        let (param, src, mode) = (f.next()?, f.next()?, f.next()?);
        let low = f.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let high = f.next().and_then(|v| v.parse().ok()).unwrap_or(1.0);
        let mut s = src.split(' ');
        let kind = s.next()?;
        let mut n = || s.next().and_then(|v| v.parse::<u8>().ok());
        let channel = n()?.min(15);
        let source = match kind {
            "cc" => Source::Control { channel, number: n()?.min(127) },
            "wide" => Source::Wide { channel, number: n()?.min(31) },
            "note" => Source::Note { channel, note: n()?.min(127) },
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
        Some(Binding { source, param: param.to_string(), mode, low, high })
    }
}

/// The bindings, the one being learned, and each parameter's last value (for relative and toggle modes).
#[derive(Debug, Default)]
pub struct Learn {
    armed: Option<String>,
    /// The binding just learned from a controller below 32, made wide if its low byte follows.
    fresh: Option<usize>,
    bindings: Vec<Binding>,
    values: HashMap<String, f32>,
    high_bytes: HashMap<(u8, u8), u8>,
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

    /// Takes one whole MIDI message: learns from it while armed, else gives each bound parameter's new value.
    pub fn message(&mut self, m: &[u8]) -> Vec<(String, f32)> {
        let Some(&status) = m.first().filter(|s| (0x80..0xF0).contains(*s)) else { return Vec::new() };
        let channel = status & 0xF;
        let (d1, d2) = (m.get(1).copied().unwrap_or(0), m.get(2).copied().unwrap_or(0));
        if status & 0xF0 == 0xB0
            && (32..64).contains(&d1)
            && let Some(i) = self.fresh.take()
            && self.bindings[i].source == (Source::Control { channel, number: d1 - 32 })
        {
            self.bindings[i].source = Source::Wide { channel, number: d1 - 32 };
            return Vec::new();
        }
        if let Some(param) = self.armed.take() {
            let (source, mode) = match status & 0xF0 {
                0x90 if d2 > 0 => (Source::Note { channel, note: d1 }, Mode::Toggle),
                0xB0 => (Source::Control { channel, number: d1 }, Mode::Absolute),
                0xE0 => (Source::Bend { channel }, Mode::Absolute),
                0xD0 => (Source::Pressure { channel }, Mode::Absolute),
                _ => {
                    self.armed = Some(param);
                    return Vec::new();
                }
            };
            self.bindings.retain(|b| b.param != param && b.source != source);
            self.fresh =
                (matches!(source, Source::Control { number, .. } if number < 32)).then_some(self.bindings.len());
            self.bindings.push(Binding { source, param, mode, low: 0.0, high: 1.0 });
            return Vec::new();
        }
        let mut out = Vec::new();
        for b in &self.bindings {
            let last = self.values.get(&b.param).map_or(0.0, |v| ((v - b.low) / (b.high - b.low)).clamp(0.0, 1.0));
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
                    self.high_bytes.insert((c, number), d2);
                    Some(f32::from(d2) / 127.0)
                }
                (Source::Wide { channel: c, number }, 0xB0) if c == channel && number + 32 == d1 => {
                    let high = self.high_bytes.get(&(c, number)).copied().unwrap_or(0);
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
                _ => None,
            };
            if let Some(u) = unit {
                out.push((b.param.clone(), b.low + u * (b.high - b.low)));
            }
        }
        for (param, v) in &out {
            self.values.insert(param.clone(), *v);
        }
        out
    }

    /// What lights or moves the controls bound to `param` to show `value` (in its range): rings, motor faders, pads.
    pub fn echo(&self, param: &str, value: f32) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for b in self.bindings.iter().filter(|b| b.param == param) {
            // A range may run backwards, for a control turned the other way.
            let span = if b.high == b.low { 1.0 } else { b.high - b.low };
            let unit = ((value - b.low) / span).clamp(0.0, 1.0);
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
                Source::Bend { .. } | Source::Pressure { .. } => {}
            }
        }
        out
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
        assert_eq!(l.echo("vol", 1.0), vec![vec![0xB2, 7, 127]]);
        assert_eq!(l.echo("mute", 1.0), vec![vec![0x91, 36, 127]]);
        assert_eq!(l.echo("pan", 1.0), Vec::<Vec<u8>>::new());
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
        l.message(&[0xB0, 7, 64]);
        l.message(&[0xB0, 39, 0]);
        assert_eq!(l.bindings()[0].source, Source::Wide { channel: 0, number: 7 });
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
        assert_eq!(l.echo("vol", 0.0), vec![vec![0xB0, 40, 127]], "shown turned the same way");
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
}
