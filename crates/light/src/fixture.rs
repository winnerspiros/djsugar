//! The fixture model every library is read into: modes made of channels with known jobs.

/// What a channel does, as far as the show needs to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Function {
    Dimmer,
    Red,
    Green,
    Blue,
    White,
    Amber,
    Uv,
    Cyan,
    Magenta,
    Yellow,
    ColorTemperature,
    ColorWheel,
    Pan,
    Tilt,
    PanTiltSpeed,
    Strobe,
    Shutter,
    Gobo,
    GoboRotation,
    Prism,
    Zoom,
    Focus,
    Iris,
    Frost,
    Effect,
    EffectSpeed,
    Speed,
    Fog,
    Fan,
    Control,
    Other,
}

/// A run of DMX values with one meaning, as libraries describe them.
#[derive(Debug, Clone, PartialEq)]
pub struct Range {
    pub from: u8,
    pub to: u8,
    pub function: Function,
    /// The library's own words for it (a gobo or colour name, "strobe slow to fast").
    pub label: String,
    /// A colour this range shows, as linear RGB, when it is a wheel slot.
    pub color: Option<[f32; 3]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    pub name: String,
    pub function: Function,
    /// Index in the mode of the coarse channel this one refines (16-bit pairs).
    pub fine_of: Option<usize>,
    pub default: u8,
    pub ranges: Vec<Range>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mode {
    pub name: String,
    pub channels: Vec<Channel>,
}

impl Mode {
    /// The first coarse channel with this job.
    pub fn find(&self, f: Function) -> Option<usize> {
        self.channels.iter().position(|c| c.function == f && c.fine_of.is_none())
    }

    /// The fine channel paired with `coarse`, if the mode has one.
    pub fn fine(&self, coarse: usize) -> Option<usize> {
        self.channels.iter().position(|c| c.fine_of == Some(coarse))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Par,
    MovingHead,
    Scanner,
    Strobe,
    Bar,
    Laser,
    Smoke,
    Dimmer,
    Effect,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    pub manufacturer: String,
    pub name: String,
    pub kind: Kind,
    /// Full pan and tilt travel in degrees, when the library says.
    pub pan_degrees: Option<f32>,
    pub tilt_degrees: Option<f32>,
    pub modes: Vec<Mode>,
}

/// Linear RGB for a colour name the libraries use.
pub fn named_color(name: &str) -> Option<[f32; 3]> {
    let n = name.trim().to_ascii_lowercase();
    let c = match n.as_str() {
        "red" => [1.0, 0.0, 0.0],
        "green" => [0.0, 1.0, 0.0],
        "blue" => [0.0, 0.0, 1.0],
        "white" | "open" => [1.0, 1.0, 1.0],
        "amber" => [1.0, 0.55, 0.0],
        "orange" => [1.0, 0.4, 0.0],
        "yellow" => [1.0, 1.0, 0.0],
        "cyan" | "light blue" => [0.0, 1.0, 1.0],
        "magenta" | "pink" => [1.0, 0.0, 1.0],
        "purple" | "violet" | "lavender" => [0.5, 0.0, 1.0],
        "uv" | "ultraviolet" => [0.3, 0.0, 0.6],
        _ => return None,
    };
    Some(c)
}

/// Parses `#rrggbb` into linear-ish RGB.
pub fn hex_color(s: &str) -> Option<[f32; 3]> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8].map(|b| f32::from(b) / 255.0))
}
