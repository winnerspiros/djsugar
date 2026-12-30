//! A screen in the venue: what it is, where it stands on the stage, the gear it is reached through, the size and
//! rate of its picture, and the look it shows.

use super::comp::Scene;
use super::warp::Warp;

/// What a screen is; each is drawn as itself on the stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A TV or display on a stand or the wall.
    Tv,
    /// A projector and the surface it throws onto.
    Projector,
    /// An LED wall of cabinets, fed HDMI through its processor.
    LedWall,
    /// A grid of LED pixels fed directly over the network.
    Matrix,
    /// A monitor on the booth, facing the DJ.
    Booth,
}

impl Kind {
    pub const ALL: [Self; 5] = [Self::Tv, Self::Projector, Self::LedWall, Self::Matrix, Self::Booth];

    pub fn name(self) -> &'static str {
        match self {
            Self::Tv => "TV",
            Self::Projector => "Projector",
            Self::LedWall => "LED wall",
            Self::Matrix => "LED matrix",
            Self::Booth => "Booth monitor",
        }
    }

    /// Its usual size in metres, and its picture in pixels.
    pub fn usual(self) -> ([f32; 2], (u32, u32)) {
        match self {
            Self::Tv => ([1.44, 0.81], (1920, 1080)),
            Self::Projector => ([4.0, 2.25], (1920, 1080)),
            Self::LedWall => ([5.0, 2.5], (1536, 768)),
            Self::Matrix => ([1.6, 0.8], (32, 16)),
            Self::Booth => ([0.6, 0.34], (1280, 720)),
        }
    }

    /// The fastest it is fed: a matrix over the network needs little, a wall shows every frame.
    pub fn usual_rate(self) -> u32 {
        match self {
            Self::Matrix => 40,
            Self::Booth => 30,
            _ => 60,
        }
    }
}

/// The gear a screen's picture goes out through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output {
    /// Shown only on the stage here, not sent anywhere.
    None,
    /// A second display: HDMI, USB-C, a wireless display the system mirrors to, or a desktop monitor; by its
    /// index among the displays found, 0 the first that is not this one.
    Display(u32),
    /// A page any TV, tablet or laptop on the network opens, served from here on this port.
    Web(u16),
    /// LED pixels over DDP, the protocol pixel controllers take, at this address.
    Ddp(String),
    /// LED pixels over Art-Net from this universe, three channels a pixel.
    ArtNet { host: String, universe: u16 },
}

impl Output {
    pub fn name(&self) -> String {
        match self {
            Self::None => "Stage only".into(),
            Self::Display(n) => format!("Display {}", n + 1),
            Self::Web(port) => format!("Web page :{port}"),
            Self::Ddp(h) => format!("DDP {h}"),
            Self::ArtNet { host, universe } => format!("Art-Net {host} u{universe}"),
        }
    }
}

/// How an LED matrix's pixels are wired, from its first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wiring {
    /// Each row runs back the way the last came.
    pub snake: bool,
    /// Runs down columns rather than along rows.
    pub columns: bool,
    /// The first pixel is at the foot, not the top.
    pub from_foot: bool,
    pub from_right: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub name: String,
    pub kind: Kind,
    /// Where its middle stands, in metres, as the stage measures: across, up, toward the crowd.
    pub at: [f32; 3],
    /// Turned about the upright, in radians; 0 faces the crowd.
    pub turn: f32,
    pub size: [f32; 2],
    pub pixels: (u32, u32),
    /// Frames a second at most.
    pub rate: u32,
    pub output: Output,
    pub warp: Warp,
    pub wiring: Wiring,
    /// Most of full brightness an LED output is let go to, to spare eyes and power.
    pub brightness: f32,
    /// Shows the program's look, or its own.
    pub own: Option<Scene>,
    pub on: bool,
}

impl Screen {
    pub fn new(kind: Kind, name: &str) -> Self {
        let (size, pixels) = kind.usual();
        let at = match kind {
            Kind::Booth => [0.0, 1.2, 3.5],
            Kind::Matrix => [0.0, 1.0, 1.5],
            _ => [0.0, 2.5 + size[1] * 0.5, -3.0],
        };
        Self {
            name: name.into(),
            kind,
            at,
            turn: if kind == Kind::Booth { std::f32::consts::PI } else { 0.0 },
            size,
            pixels,
            rate: kind.usual_rate(),
            output: Output::None,
            warp: Warp::default(),
            wiring: Wiring { snake: kind == Kind::Matrix, ..Wiring::default() },
            brightness: if kind == Kind::Matrix { 0.6 } else { 1.0 },
            own: None,
            on: true,
        }
    }

    /// The picture drawn for its own output and preview: an LED matrix at its own pixels, the rest held to at
    /// most `most` pixels wide when drawn here.
    pub fn draw_size(&self, most: u32) -> (u32, u32) {
        let (w, h) = self.pixels;
        if w <= most { (w.max(1), h.max(1)) } else { (most, (h * most / w).max(1)) }
    }

    /// Its four corners in the room, top left first as the crowd sees it.
    pub fn corners(&self) -> [[f32; 3]; 4] {
        let (s, c) = self.turn.sin_cos();
        let (hw, hh) = (self.size[0] * 0.5, self.size[1] * 0.5);
        let side = |dx: f32, dy: f32| [self.at[0] + dx * c, self.at[1] + dy, self.at[2] - dx * s];
        [side(-hw, hh), side(hw, hh), side(hw, -hh), side(-hw, -hh)]
    }

    /// Frames are due this often.
    pub fn every(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f32(1.0 / self.rate.clamp(1, 120) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_screen_starts_at_a_sensible_size_and_rate() {
        for k in Kind::ALL {
            let s = Screen::new(k, k.name());
            assert!(s.size[0] > s.size[1], "{k:?} is wider than tall");
            assert!((1..=60).contains(&s.rate));
        }
    }

    #[test]
    fn a_matrix_is_drawn_at_its_own_pixels_and_a_wall_held_down() {
        assert_eq!(Screen::new(Kind::Matrix, "m").draw_size(320), (32, 16));
        assert_eq!(Screen::new(Kind::Tv, "t").draw_size(320), (320, 180));
    }

    #[test]
    fn a_screen_facing_the_crowd_has_its_left_corner_on_the_left() {
        let c = Screen::new(Kind::Tv, "t").corners();
        assert!(c[0][0] < c[1][0] && c[0][1] > c[3][1]);
    }

    #[test]
    fn every_output_names_itself() {
        assert_eq!(Output::Web(8090).name(), "Web page :8090");
        assert_eq!(Output::Display(0).name(), "Display 1");
    }
}
