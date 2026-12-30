//! How a light stands on the stage: its turn, its size and the model it is drawn as, kept as one short word
//! so the plan, the 3D view and saved rigs agree.

use crate::fixture::{Definition, Function, Kind};

type V = [f32; 3];

/// What a light is drawn as, in the plan and in 3D.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Model {
    Par,
    /// A moving head with gobos: a narrow, hard beam.
    Spot,
    /// A moving head washing a wide soft beam.
    Wash,
    Scanner,
    Strobe,
    Blinder,
    Bar,
    Laser,
    Smoke,
    Hazer,
    /// A theatre lamp on a dimmer: fresnel or profile.
    Fresnel,
    /// A rotating effect light: derby, moonflower or gobo spinner.
    Effect,
    MirrorBall,
    Flame,
    Spark,
    Confetti,
    Bulb,
    Strip,
    Panels,
    /// A flat key light on a stand.
    KeyLight,
    /// A table lamp switched by a smart plug.
    Lamp,
    /// The phone itself, its torch the light.
    Phone,
    Screen,
    /// A full-range box: a PA top, a hi-fi or a Bluetooth speaker.
    Speaker,
    Sub,
    /// A hung column of curved boxes.
    LineArray,
    Wedge,
    Monitor,
    Soundbar,
    /// An amplifier, processor, receiver or stage box in a rack case.
    Rack,
    Console,
    Headphones,
    /// Earbuds or in-ear monitors in their case.
    Earbuds,
    Turntable,
    Player,
    Mixer,
    Controller,
    Laptop,
    Table,
    /// A microphone on its stand.
    Mic,
    Headset,
}

/// The models a DMX fixture can be shown as.
pub const DMX: [Model; 13] = {
    use Model::*;
    [Par, Spot, Wash, Scanner, Strobe, Blinder, Bar, Laser, Smoke, Hazer, Fresnel, Effect, MirrorBall]
};

/// The models a home lamp can be shown as.
pub const LAMPS: [Model; 5] = [Model::Bulb, Model::Strip, Model::Panels, Model::KeyLight, Model::Lamp];

/// The models a special effect device can be shown as.
pub const SPECIAL: [Model; 7] =
    [Model::Laser, Model::Strobe, Model::Smoke, Model::Hazer, Model::Flame, Model::Spark, Model::Confetti];

/// The models audio, DJ and microphone gear is drawn as.
pub const GEAR: [Model; 18] = {
    use Model::*;
    [
        Speaker, Sub, LineArray, Wedge, Monitor, Soundbar, Rack, Console, Headphones, Earbuds, Turntable, Player,
        Mixer, Controller, Laptop, Table, Mic, Headset,
    ]
};

impl Model {
    pub fn label(self) -> &'static str {
        match self {
            Model::Par => "Par can",
            Model::Spot => "Spot head",
            Model::Wash => "Wash head",
            Model::Scanner => "Scanner",
            Model::Strobe => "Strobe",
            Model::Blinder => "Blinder",
            Model::Bar => "LED bar",
            Model::Laser => "Laser",
            Model::Smoke => "Smoke machine",
            Model::Hazer => "Hazer",
            Model::Fresnel => "Fresnel",
            Model::Effect => "Rotating effect",
            Model::MirrorBall => "Mirror ball",
            Model::Flame => "Flame",
            Model::Spark => "Spark fountain",
            Model::Confetti => "Confetti",
            Model::Bulb => "Bulb",
            Model::Strip => "LED strip",
            Model::Panels => "Light panels",
            Model::KeyLight => "Key light",
            Model::Lamp => "Table lamp",
            Model::Phone => "Phone",
            Model::Screen => "Screen",
            Model::Speaker => "PA speaker",
            Model::Sub => "Subwoofer",
            Model::LineArray => "Line array",
            Model::Wedge => "Floor wedge",
            Model::Monitor => "Studio monitor",
            Model::Soundbar => "Soundbar",
            Model::Rack => "Rack unit",
            Model::Console => "Mixing console",
            Model::Headphones => "Headphones",
            Model::Earbuds => "Earbuds",
            Model::Turntable => "Turntable",
            Model::Player => "Media player",
            Model::Mixer => "DJ mixer",
            Model::Controller => "DJ controller",
            Model::Laptop => "Laptop",
            Model::Table => "Booth table",
            Model::Mic => "Microphone",
            Model::Headset => "Headset mic",
        }
    }

    /// Its name in a saved rig.
    pub fn word(self) -> &'static str {
        match self {
            Model::Par => "par",
            Model::Spot => "spot",
            Model::Wash => "wash",
            Model::Scanner => "scanner",
            Model::Strobe => "strobe",
            Model::Blinder => "blinder",
            Model::Bar => "bar",
            Model::Laser => "laser",
            Model::Smoke => "smoke",
            Model::Hazer => "hazer",
            Model::Fresnel => "fresnel",
            Model::Effect => "effect",
            Model::MirrorBall => "mirrorball",
            Model::Flame => "flame",
            Model::Spark => "spark",
            Model::Confetti => "confetti",
            Model::Bulb => "bulb",
            Model::Strip => "strip",
            Model::Panels => "panels",
            Model::KeyLight => "keylight",
            Model::Lamp => "lamp",
            Model::Phone => "phone",
            Model::Screen => "screen",
            Model::Speaker => "speaker",
            Model::Sub => "sub",
            Model::LineArray => "linearray",
            Model::Wedge => "wedge",
            Model::Monitor => "monitor",
            Model::Soundbar => "soundbar",
            Model::Rack => "rack",
            Model::Console => "console",
            Model::Headphones => "headphones",
            Model::Earbuds => "earbuds",
            Model::Turntable => "turntable",
            Model::Player => "player",
            Model::Mixer => "mixer",
            Model::Controller => "controller",
            Model::Laptop => "laptop",
            Model::Table => "table",
            Model::Mic => "mic",
            Model::Headset => "headset",
        }
    }

    pub fn from_word(w: &str) -> Option<Model> {
        DMX.iter()
            .chain(&LAMPS)
            .chain(&SPECIAL)
            .chain(&GEAR)
            .chain(&[Model::Phone, Model::Screen])
            .copied()
            .find(|m| m.word() == w)
    }

    /// Whether it stands on the floor rather than hanging from the truss.
    pub fn stands(self) -> bool {
        matches!(
            self,
            Model::Smoke
                | Model::Hazer
                | Model::Flame
                | Model::Spark
                | Model::Confetti
                | Model::KeyLight
                | Model::Lamp
                | Model::Sub
                | Model::Wedge
                | Model::Console
                | Model::Table
                | Model::Mic
        )
    }

    /// The model a library fixture looks most like: its kind first, then its name and channels.
    pub fn infer(d: &Definition) -> Model {
        let name = d.name.as_bytes();
        let has =
            |words: &[&str]| words.iter().any(|w| name.windows(w.len()).any(|s| s.eq_ignore_ascii_case(w.as_bytes())));
        let gobo = d.modes.iter().any(|m| m.find(Function::Gobo).is_some());
        match d.kind {
            Kind::Par if has(&["blinder", "molefay"]) => Model::Blinder,
            Kind::Par if has(&["fresnel", "profile", "ellipsoidal", "pc "]) => Model::Fresnel,
            Kind::MovingHead if has(&["wash"]) || !gobo => Model::Wash,
            Kind::MovingHead => Model::Spot,
            Kind::Scanner => Model::Scanner,
            Kind::Strobe if has(&["blinder"]) => Model::Blinder,
            Kind::Strobe => Model::Strobe,
            Kind::Bar => Model::Bar,
            Kind::Laser => Model::Laser,
            Kind::Smoke if has(&["haze"]) => Model::Hazer,
            Kind::Smoke => Model::Smoke,
            Kind::Dimmer => Model::Fresnel,
            Kind::Effect if has(&["mirror"]) => Model::MirrorBall,
            Kind::Effect => Model::Effect,
            _ if has(&["blinder"]) => Model::Blinder,
            _ => Model::Par,
        }
    }
}

/// A light's turn in radians (yaw about the vertical, pitch across, roll along its front), its size and the
/// model chosen for it, none meaning the one its kind gives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub scale: f32,
    pub model: Option<Model>,
}

impl Default for Pose {
    fn default() -> Self {
        Pose { yaw: 0.0, pitch: 0.0, roll: 0.0, scale: 1.0, model: None }
    }
}

/// The smallest and largest a light is drawn, as shares of its own size.
pub const SCALE: (f32, f32) = (0.4, 3.0);

/// The word a pose is kept after in a rig's line.
const TOKEN: &str = "@pose";

impl Pose {
    /// `v` in the light's own frame turned into the room's: roll, then pitch, then yaw.
    pub fn turn(&self, v: V) -> V {
        let (sr, cr) = self.roll.sin_cos();
        let v = [v[0] * cr - v[1] * sr, v[0] * sr + v[1] * cr, v[2]];
        let (sp, cp) = self.pitch.sin_cos();
        let v = [v[0], v[1] * cp - v[2] * sp, v[1] * sp + v[2] * cp];
        let (sy, cy) = self.yaw.sin_cos();
        [v[0] * cy + v[2] * sy, v[1], -v[0] * sy + v[2] * cy]
    }

    /// A direction in the room seen in the light's own frame: the turn taken back.
    pub fn unturn(&self, v: V) -> V {
        let (sy, cy) = self.yaw.sin_cos();
        let v = [v[0] * cy - v[2] * sy, v[1], v[0] * sy + v[2] * cy];
        let (sp, cp) = self.pitch.sin_cos();
        let v = [v[0], v[1] * cp + v[2] * sp, -v[1] * sp + v[2] * cp];
        let (sr, cr) = self.roll.sin_cos();
        [v[0] * cr + v[1] * sr, -v[0] * sr + v[1] * cr, v[2]]
    }

    pub fn is_default(&self) -> bool {
        *self == Pose::default()
    }

    /// Turned by `by` radians about the vertical, kept in one turn.
    pub fn yawed(self, by: f32) -> Pose {
        Pose { yaw: (self.yaw + by).rem_euclid(std::f32::consts::TAU), ..self }
    }

    /// Grown by `by` times, kept between the smallest and largest drawn.
    pub fn scaled(self, by: f32) -> Pose {
        Pose { scale: (self.scale * by).clamp(SCALE.0, SCALE.1), ..self }
    }

    /// The pose as one word for a saved line.
    pub fn token(&self) -> String {
        let model = self.model.map_or("-", Model::word);
        format!("{TOKEN}:{:.4}:{:.4}:{:.4}:{:.3}:{model}", self.yaw, self.pitch, self.roll, self.scale)
    }

    /// A pose read back from its word, or none when the word is not one.
    pub fn from_token(s: &str) -> Option<Pose> {
        let mut it = s.strip_prefix(TOKEN)?.strip_prefix(':')?.split(':');
        let mut num = || it.next()?.parse::<f32>().ok().filter(|v| v.is_finite());
        let (yaw, pitch, roll, scale) = (num()?, num()?, num()?, num()?);
        let model = it.next().and_then(Model::from_word);
        Some(Pose { yaw, pitch, roll, scale: scale.clamp(SCALE.0, SCALE.1), model })
    }

    /// Whether a saved word is a pose rather than a channel.
    pub fn is_token(s: &str) -> bool {
        s.starts_with(TOKEN)
    }
}

/// `v` to the nearest `step`.
pub fn snap(v: f32, step: f32) -> f32 {
    if step <= 0.0 { v } else { (v / step).round() * step }
}

/// A point on the floor plan put on the grid, and onto the nearest truss row within `reach` metres: its
/// height and depth taken from the row, so a light dropped by a truss hangs from it.
pub fn snap_to(at: V, step: f32, truss: &[(V, V)], reach: f32) -> V {
    let mut out = [snap(at[0], step), at[1], snap(at[2], step)];
    let near = truss
        .iter()
        .filter(|(a, b)| at[0] >= a[0].min(b[0]) - reach && at[0] <= a[0].max(b[0]) + reach)
        .map(|(a, _)| ((a[2] - at[2]).abs(), a))
        .filter(|(d, _)| *d < reach)
        .min_by(|x, y| x.0.total_cmp(&y.0));
    if let Some((_, a)) = near {
        out[1] = a[1] - 0.3;
        out[2] = a[2];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pose_with_no_turn_leaves_a_direction_as_it_was() {
        let v = Pose::default().turn([0.3, -0.8, 0.5]);
        assert!((v[0] - 0.3).abs() < 1e-6 && (v[1] + 0.8).abs() < 1e-6 && (v[2] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_quarter_yaw_turns_the_front_to_the_side_and_a_half_roll_turns_down_to_up() {
        let q = Pose { yaw: std::f32::consts::FRAC_PI_2, ..Pose::default() }.turn([0.0, 0.0, 1.0]);
        assert!((q[0] - 1.0).abs() < 1e-5 && q[2].abs() < 1e-5, "{q:?}");
        let up = Pose { roll: std::f32::consts::PI, ..Pose::default() }.turn([0.0, -1.0, 0.0]);
        assert!((up[1] - 1.0).abs() < 1e-5, "a floor-standing light shines up: {up:?}");
    }

    #[test]
    fn unturning_takes_a_turn_back() {
        let p = Pose { yaw: 0.7, pitch: -0.3, roll: 1.1, ..Pose::default() };
        let v = p.unturn(p.turn([0.2, -0.9, 0.4]));
        assert!((v[0] - 0.2).abs() < 1e-5 && (v[1] + 0.9).abs() < 1e-5 && (v[2] - 0.4).abs() < 1e-5, "{v:?}");
    }

    #[test]
    fn a_pose_kept_as_a_word_reads_back_the_same() {
        let p = Pose { yaw: 1.25, pitch: -0.5, roll: 3.0, scale: 1.5, model: Some(Model::MirrorBall) };
        let back = Pose::from_token(&p.token()).unwrap();
        assert!((back.yaw - 1.25).abs() < 1e-3 && back.scale == 1.5 && back.model == Some(Model::MirrorBall));
        assert_eq!(Pose::from_token("@pose:0:0:0:1:-").unwrap(), Pose::default());
        assert!(Pose::from_token("Dimmer").is_none() && !Pose::is_token("Red"));
    }

    #[test]
    fn size_and_turn_stay_in_their_range() {
        assert_eq!(Pose::default().scaled(100.0).scale, SCALE.1);
        assert_eq!(Pose::default().scaled(0.0).scale, SCALE.0);
        assert!((Pose::default().yawed(-0.5).yaw - (std::f32::consts::TAU - 0.5)).abs() < 1e-5);
    }

    #[test]
    fn a_light_dropped_by_a_truss_hangs_from_it_and_others_keep_to_the_grid() {
        let truss = [([-4.0, 4.2, -3.0], [4.0, 4.2, -3.0])];
        let hung = snap_to([1.13, 3.0, -2.8], 0.25, &truss, 0.5);
        assert_eq!((hung[0], hung[2]), (1.25, -3.0));
        assert!((hung[1] - 3.9).abs() < 1e-5);
        let free = snap_to([1.13, 0.0, 2.0], 0.25, &truss, 0.5);
        assert_eq!(free, [1.25, 0.0, 2.0]);
    }

    #[test]
    fn every_model_has_a_word_that_reads_back_and_a_name() {
        for m in DMX.iter().chain(&LAMPS).chain(&SPECIAL).chain(&GEAR).chain(&[Model::Phone, Model::Screen]) {
            assert_eq!(Model::from_word(m.word()), Some(*m));
            assert!(!m.label().is_empty());
        }
    }

    #[test]
    fn a_library_fixture_is_shown_as_what_it_is() {
        let base = (*crate::patch::tests::rgbw_par()).clone();
        let made = |kind: Kind, name: &str| Model::infer(&Definition { kind, name: name.into(), ..base.clone() });
        assert_eq!(made(Kind::Par, "Molefay Blinder 4"), Model::Blinder);
        assert_eq!(made(Kind::MovingHead, "Beam Wash 7"), Model::Wash);
        assert_eq!(made(Kind::Smoke, "Hazer 900"), Model::Hazer);
        assert_eq!(made(Kind::Effect, "Mirror Ball Motor"), Model::MirrorBall);
        assert_eq!(made(Kind::Bar, "Pixel Bar"), Model::Bar);
    }
}
