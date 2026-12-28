//! The lamps' own show: one effect at a time over a palette and a mood, run from the beat, the song's sections
//! and its low and vocal bands, with strobe, blackout and flash pads held over it.

use crate::lights::{Music, Part, Preset};
use djsugar_light::patch::Look;

/// How fast a strobe flashes: a quarter, half or whole beat, or a free rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rate {
    Quarter,
    Half,
    Beat,
    Hz(f32),
}

impl Rate {
    pub const STEPS: [Self; 3] = [Self::Quarter, Self::Half, Self::Beat];
    pub const FREE: [f32; 3] = [4.0, 8.0, 12.0];

    /// Flashes a second at `bpm`.
    pub fn hz(self, bpm: f32) -> f32 {
        let beats = bpm.max(1.0) / 60.0;
        match self {
            Self::Quarter => beats * 4.0,
            Self::Half => beats * 2.0,
            Self::Beat => beats,
            Self::Hz(h) => h.clamp(0.5, 25.0),
        }
    }

    /// Flashes a beat, for the rates that follow the beat.
    fn per_beat(self) -> Option<f64> {
        match self {
            Self::Quarter => Some(4.0),
            Self::Half => Some(2.0),
            Self::Beat => Some(1.0),
            Self::Hz(_) => None,
        }
    }

    pub fn name(self) -> String {
        match self {
            Self::Quarter => "1/4".into(),
            Self::Half => "1/2".into(),
            Self::Beat => "1".into(),
            Self::Hz(h) => format!("{h:.0} HZ"),
        }
    }

    fn parse(s: &str) -> Option<Self> {
        match s {
            "1/4" => Some(Self::Quarter),
            "1/2" => Some(Self::Half),
            "1" => Some(Self::Beat),
            _ => s.strip_suffix(" HZ")?.parse().ok().map(Self::Hz),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    Pulse,
    Chase,
    Rainbow,
    Breathe,
    /// A colour a bar, and a colour a phrase.
    Bar,
    Phrase,
    /// A white burst as the drop lands.
    Drop,
    Sparkle,
    /// Brightness from the low band, and from the vocal band.
    Bass,
    Vocal,
    Fade,
    Static,
    Strobe(Rate),
}

impl Effect {
    pub const ALL: [Self; 13] = [
        Self::Pulse,
        Self::Chase,
        Self::Rainbow,
        Self::Breathe,
        Self::Bar,
        Self::Phrase,
        Self::Drop,
        Self::Sparkle,
        Self::Bass,
        Self::Vocal,
        Self::Fade,
        Self::Static,
        Self::Strobe(Rate::Half),
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Pulse => "PULSE",
            Self::Chase => "CHASE",
            Self::Rainbow => "RAINBOW",
            Self::Breathe => "BREATHE",
            Self::Bar => "PER BAR",
            Self::Phrase => "PER PHRASE",
            Self::Drop => "DROP HIT",
            Self::Sparkle => "SPARKLE",
            Self::Bass => "BASS",
            Self::Vocal => "VOCAL",
            Self::Fade => "FADE",
            Self::Static => "STATIC",
            Self::Strobe(_) => "STROBE",
        }
    }

    /// The same effect whatever its rate, as the pads show it.
    pub fn same(self, other: Self) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }
}

/// The palettes every show has.
pub const BUILT: [(&str, &[[f32; 3]]); 6] = [
    ("PARTY", &[[1.0, 0.0, 0.4], [0.0, 0.6, 1.0], [1.0, 0.8, 0.0], [0.5, 0.0, 1.0]]),
    ("SUNSET", &[[1.0, 0.3, 0.0], [1.0, 0.0, 0.3], [1.0, 0.6, 0.1], [0.6, 0.0, 0.5]]),
    ("OCEAN", &[[0.0, 0.4, 1.0], [0.0, 0.9, 0.8], [0.1, 0.1, 0.9], [0.3, 0.8, 1.0]]),
    ("FOREST", &[[0.1, 0.8, 0.2], [0.6, 0.9, 0.0], [0.0, 0.5, 0.3], [0.9, 0.7, 0.2]]),
    ("NEON", &[[1.0, 0.0, 1.0], [0.0, 1.0, 0.3], [0.0, 1.0, 1.0], [1.0, 1.0, 0.0]]),
    ("FIRE", &[[1.0, 0.1, 0.0], [1.0, 0.4, 0.0], [1.0, 0.7, 0.1], [0.8, 0.0, 0.0]]),
];

/// The most colours a custom palette holds.
pub const CUSTOM_MOST: usize = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mood {
    /// Read from the energy and the key.
    #[default]
    Auto,
    Chill,
    Party,
    Warm,
    Cool,
}

impl Mood {
    pub const ALL: [Self; 5] = [Self::Auto, Self::Chill, Self::Party, Self::Warm, Self::Cool];

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "AUTO",
            Self::Chill => "CHILL",
            Self::Party => "PARTY",
            Self::Warm => "WARM",
            Self::Cool => "COOL",
        }
    }

    /// The mood the music sets: low energy calms, high energy parties, else a minor key cools and a major warms.
    fn of(m: &Music) -> Self {
        match (m.energy, m.minor) {
            (1..=4, _) => Self::Chill,
            (8.., _) => Self::Party,
            (_, Some(true)) => Self::Cool,
            (_, Some(false)) => Self::Warm,
            _ => Self::Party,
        }
    }
}

/// What the lamps show, as set and kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Show {
    pub effect: Effect,
    /// A built-in palette, then the custom ones.
    pub palette: usize,
    pub custom: Vec<Vec<[f32; 3]>>,
    pub mood: Mood,
    pub intensity: f32,
    /// How fast the effect runs against the beat.
    pub speed: f32,
    /// Turns to another style as the song's section changes.
    pub auto: bool,
    /// The strobe pad's rate.
    pub strobe: Rate,
}

impl Default for Show {
    fn default() -> Self {
        Self {
            effect: Effect::Pulse,
            palette: 0,
            custom: Vec::new(),
            mood: Mood::Auto,
            intensity: 0.8,
            speed: 1.0,
            auto: false,
            strobe: Rate::Half,
        }
    }
}

pub const SPEEDS: [f32; 4] = [0.5, 1.0, 2.0, 4.0];

fn hex(c: [f32; 3]) -> String {
    let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("{r:02x}{g:02x}{b:02x}")
}

fn unhex(s: &str) -> Option<[f32; 3]> {
    let v = u32::from_str_radix(s, 16).ok().filter(|_| s.len() == 6)?;
    Some([v >> 16, (v >> 8) & 0xff, v & 0xff].map(|b| b as f32 / 255.0))
}

impl Show {
    pub fn palettes(&self) -> usize {
        BUILT.len() + self.custom.len()
    }

    pub fn palette_name(&self, i: usize) -> String {
        BUILT.get(i).map_or_else(|| format!("MINE {}", i + 1 - BUILT.len()), |p| p.0.to_string())
    }

    pub fn colours(&self, i: usize) -> &[[f32; 3]] {
        let c = match i.checked_sub(BUILT.len()) {
            None => BUILT[i].1,
            Some(k) => self.custom.get(k).map_or(BUILT[0].1, Vec::as_slice),
        };
        if c.is_empty() { BUILT[0].1 } else { c }
    }

    pub fn to_text(&self) -> String {
        let effect = self.effect.name();
        let mut t = format!(
            "effect={effect}\nstrobe={}\npalette={}\nmood={}\nintensity={:.2}\nspeed={:.2}\nauto={}\n",
            self.strobe.name(),
            self.palette,
            self.mood.name(),
            self.intensity,
            self.speed,
            u8::from(self.auto)
        );
        if let Effect::Strobe(r) = self.effect {
            t += &format!("effect_rate={}\n", r.name());
        }
        for c in &self.custom {
            t += &format!("custom={}\n", c.iter().map(|&c| hex(c)).collect::<Vec<_>>().join(" "));
        }
        t
    }

    pub fn from_text(text: &str) -> Self {
        let mut s = Self::default();
        let mut rate = None;
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            match k {
                "effect" => s.effect = Effect::ALL.into_iter().find(|e| e.name() == v).unwrap_or(s.effect),
                "effect_rate" => rate = Rate::parse(v),
                "strobe" => s.strobe = Rate::parse(v).unwrap_or(s.strobe),
                "palette" => s.palette = v.parse().unwrap_or(0),
                "mood" => s.mood = Mood::ALL.into_iter().find(|m| m.name() == v).unwrap_or_default(),
                "intensity" => s.intensity = v.parse::<f32>().unwrap_or(0.8).clamp(0.0, 1.0),
                "speed" => s.speed = v.parse::<f32>().unwrap_or(1.0).clamp(0.25, 4.0),
                "auto" => s.auto = v == "1",
                "custom" => s.custom.push(v.split(' ').filter_map(unhex).take(CUSTOM_MOST).collect()),
                _ => {}
            }
        }
        if let (Effect::Strobe(_), Some(r)) = (s.effect, rate) {
            s.effect = Effect::Strobe(r);
        }
        s.palette = s.palette.min(s.palettes() - 1);
        s
    }
}

/// Pads that act only while held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub strobe: bool,
    pub blackout: bool,
    pub flash: bool,
}

/// The show running: what is set, what is held, and what the song has done so far.
#[derive(Clone, Debug, Default)]
pub struct Live {
    pub show: Show,
    pub held: Held,
    part: Part,
    /// The beat the last drop landed on.
    drop_at: Option<f64>,
    turns: usize,
}

/// The effects auto turns between in a groove, by show style.
fn grooves(preset: Preset, energy: u8) -> &'static [Effect] {
    match preset {
        Preset::Lounge => &[Effect::Fade, Effect::Breathe, Effect::Phrase],
        Preset::House => &[Effect::Pulse, Effect::Bar, Effect::Bass],
        Preset::Techno => &[Effect::Chase, Effect::Sparkle, Effect::Bass],
        Preset::Festival => &[Effect::Rainbow, Effect::Pulse, Effect::Sparkle],
        Preset::Follow if (1..=4).contains(&energy) => grooves(Preset::Lounge, 0),
        Preset::Follow if energy >= 8 => grooves(Preset::Festival, 0),
        Preset::Follow => grooves(Preset::House, 0),
    }
}

/// A steady pseudo-random 0 to 1 for a step and a lamp.
fn noise(step: i64, lamp: usize) -> f32 {
    let mut x = (step as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (lamp as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
    x ^= x >> 31;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 29;
    (x >> 40) as f32 / (1u64 << 24) as f32
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

/// Where a lamp stands in the show and how fast it may flash.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub at: usize,
    pub of: usize,
    /// The most flashes a second the lamp's way allows; none on a quick link.
    pub cap: Option<f32>,
}

impl Live {
    pub fn new(show: Show) -> Self {
        Self { show, ..Self::default() }
    }

    /// Follows the song: notes the beat a drop lands on and, with auto on, turns the style at each new section.
    pub fn step(&mut self, m: &Music, preset: Preset) {
        if !m.playing || m.part == self.part {
            return;
        }
        self.part = m.part;
        if m.part == Part::Drop {
            self.drop_at = Some(m.beat);
        }
        if self.show.auto {
            self.turns += 1;
            self.show.effect = match m.part {
                Part::Drop => Effect::Drop,
                Part::Build => Effect::Chase,
                Part::Break => Effect::Breathe,
                Part::Groove => {
                    let all = grooves(preset, m.energy);
                    all[self.turns % all.len()]
                }
            };
        }
    }

    /// The mood in force now.
    pub fn mood(&self, m: &Music) -> Mood {
        if self.show.mood == Mood::Auto { Mood::of(m) } else { self.show.mood }
    }

    /// The strobe running now: the held pad's, else the effect's.
    fn rate(&self) -> Option<Rate> {
        match self.show.effect {
            _ if self.held.strobe => Some(self.show.strobe),
            Effect::Strobe(r) => Some(r),
            _ => None,
        }
    }

    /// The strobe asked for now, in flashes a second, and what a lamp capped at `cap` runs it at.
    pub fn strobe_hz(&self, m: &Music, cap: Option<f32>) -> Option<(f32, f32)> {
        let asked = self.rate()?.hz(m.bpm.max(60.0)) * self.show.speed;
        Some((asked, cap.map_or(asked, |c| asked.min(c))))
    }

    /// Whether a strobe is lit now: on the beat, or by the clock at the capped rate.
    fn flashing(&self, m: &Music, beat: f64, secs: f64, cap: Option<f32>) -> bool {
        let (Some(rate), Some((asked, run))) = (self.rate(), self.strobe_hz(m, cap)) else { return false };
        match rate.per_beat() {
            Some(k) if run >= asked => (beat * k * f64::from(self.show.speed)).fract() < 0.5,
            _ => (secs * f64::from(run)).fract() < 0.5,
        }
    }

    /// The look of a lamp at `place`, at `beat` of the song and `secs` of the clock.
    pub fn look(&self, m: &Music, beat: f64, secs: f64, place: Place) -> Look {
        let dark = Look { dimmer: 0.0, color: [0.0; 3], strobe: 0.0, ..Look::default() };
        if self.held.blackout {
            return dark;
        }
        let white = Look { dimmer: 1.0, color: [1.0; 3], ..dark };
        if self.held.flash {
            return white;
        }
        let mood = self.mood(m);
        let level = self.show.intensity
            * match mood {
                Mood::Chill => 0.6,
                Mood::Party => 1.0,
                _ => 0.85,
            };
        if self.held.strobe || matches!(self.show.effect, Effect::Strobe(_)) {
            let on = self.flashing(m, beat, secs, place.cap);
            return if on { Look { dimmer: level, ..white } } else { dark };
        }
        let calm = if mood == Mood::Chill { 0.5 } else { 1.0 };
        let b = beat * f64::from(self.show.speed * calm);
        let (step, f) = (b.floor() as i64, b.fract() as f32);
        let (bar, phrase) = (b.div_euclid(4.0) as usize, b.div_euclid(32.0) as usize);
        let pal = self.show.colours(self.show.palette);
        let pick = |k: usize| pal[k % pal.len()];
        let (at, of) = (place.at, place.of.max(1));
        let one = of == 1;
        let (colour, amount) = match self.show.effect {
            Effect::Pulse => (pick(bar), 0.25 + 0.75 * (1.0 - f) * (1.0 - f)),
            Effect::Chase if one => (pick(bar), 0.6 + 0.4 * (1.0 - f)),
            Effect::Chase => (pick(bar), if step.rem_euclid(of as i64) as usize == at { 1.0 } else { 0.15 }),
            Effect::Rainbow if one => (crate::lights::hue((step as f32 / 8.0).fract(), 1.0, 1.0), 1.0),
            Effect::Rainbow => (crate::lights::hue((b as f32 / 8.0 + at as f32 / of as f32).fract(), 1.0, 1.0), 1.0),
            Effect::Breathe => {
                let wave = 0.5 - 0.5 * (std::f32::consts::TAU * (b / 8.0).fract() as f32).cos();
                (pick(phrase), 0.2 + 0.8 * wave)
            }
            Effect::Bar => (pick(bar + at), 1.0),
            Effect::Phrase => (pick(phrase + at), 1.0),
            Effect::Drop => match self.drop_at.map(|d| beat - d) {
                Some(since) if (0.0..2.0).contains(&since) => (mix([1.0; 3], pick(bar), (since / 2.0) as f32), 1.0),
                _ => (pick(bar), 0.25 + 0.75 * (1.0 - f) * (1.0 - f)),
            },
            Effect::Sparkle => {
                let half = (b * 2.0).floor() as i64;
                let k = (noise(half, at) * pal.len() as f32) as usize;
                let lit = if one {
                    0.4 + 0.6 * noise(half, 99)
                } else if noise(half, at + 7) < 0.4 {
                    1.0
                } else {
                    0.1
                };
                (pick(k), lit)
            }
            Effect::Bass => (pick(bar), 0.1 + 0.9 * m.low.clamp(0.0, 1.0)),
            Effect::Vocal => (pick(phrase), 0.1 + 0.9 * m.vocal.clamp(0.0, 1.0)),
            Effect::Fade => {
                let t = b / 16.0 + if one { 0.0 } else { at as f64 / of as f64 };
                let k = t.floor() as usize;
                (mix(pick(k), pick(k + 1), t.fract() as f32), 1.0)
            }
            Effect::Static => (pick(0), 1.0),
            Effect::Strobe(_) => (pick(0), 1.0),
        };
        let tint = match mood {
            Mood::Warm => mix(colour, [1.0, 0.55, 0.15], 0.35),
            Mood::Cool => mix(colour, [0.15, 0.45, 1.0], 0.35),
            Mood::Chill => mix(colour, [1.0; 3], 0.2),
            Mood::Party | Mood::Auto => colour,
        };
        let amount = if m.playing { amount } else { 0.3 };
        Look { dimmer: (level * amount).clamp(0.0, 1.0), color: tint, ..dark }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing() -> Music {
        Music { playing: true, bpm: 120.0, energy: 6, low: 0.7, vocal: 0.5, ..Music::default() }
    }

    const ONE: Place = Place { at: 0, of: 1, cap: None };

    /// The looks of one lamp over `beats`, ten a beat.
    fn run(live: &Live, m: &Music, beats: usize, place: Place) -> Vec<Look> {
        (0..beats * 10)
            .map(|k| {
                let beat = k as f64 / 10.0;
                live.look(m, beat, beat / 2.0, place)
            })
            .collect()
    }

    #[test]
    fn each_effect_lights_a_single_lamp_and_moves() {
        for effect in Effect::ALL {
            let mut live = Live::default();
            live.show.effect = effect;
            let mut m = playing();
            m.part = Part::Drop;
            live.step(&m, Preset::House);
            let looks = run(&live, &m, 64, ONE);
            assert!(looks.iter().any(|l| l.dimmer > 0.2), "{effect:?} lights the lamp");
            let changes = looks.windows(2).filter(|w| w[0] != w[1]).count();
            assert!(changes > 0 || effect == Effect::Static, "{effect:?} moves on one lamp");
        }
    }

    #[test]
    fn on_one_lamp_a_chase_changes_colour_a_bar_and_a_sweep_steps() {
        let mut live = Live::default();
        live.show.effect = Effect::Chase;
        let m = playing();
        let colour = |beat: f64| live.look(&m, beat, 0.0, ONE).color;
        assert_eq!(colour(0.0), colour(3.5), "one colour through the bar");
        assert_ne!(colour(0.0), colour(4.0), "the next bar another");
        assert!(live.look(&m, 0.0, 0.0, ONE).dimmer > 0.5, "the only lamp is never left dark");
        live.show.effect = Effect::Rainbow;
        assert_ne!(live.look(&m, 0.0, 0.0, ONE).color, live.look(&m, 1.0, 0.0, ONE).color);
    }

    #[test]
    fn a_drop_lands_white_then_fades_to_the_palette() {
        let mut live = Live::default();
        live.show.effect = Effect::Drop;
        let mut m = playing();
        live.step(&m, Preset::House);
        m.part = Part::Drop;
        m.beat = 16.0;
        live.step(&m, Preset::House);
        assert_eq!(live.look(&m, 16.0, 0.0, ONE).color, [1.0; 3]);
        assert_ne!(live.look(&m, 20.0, 0.0, ONE).color, [1.0; 3]);
    }

    #[test]
    fn switching_the_effect_mid_song_leaves_no_dark_frame() {
        let mut live = Live::default();
        let m = playing();
        let mut dark = 0;
        for (k, effect) in Effect::ALL.into_iter().filter(|e| !matches!(e, Effect::Strobe(_))).enumerate() {
            live.show.effect = effect;
            for n in 0..7 {
                let beat = k as f64 * 0.7 + f64::from(n) * 0.1;
                for at in 0..3 {
                    dark += usize::from(live.look(&m, beat, 0.0, Place { at, of: 3, cap: None }).dimmer <= 0.0);
                }
            }
        }
        assert_eq!(dark, 0);
    }

    #[test]
    fn a_held_strobe_flashes_and_stops_on_release() {
        let mut live = Live::default();
        live.show.effect = Effect::Static;
        let m = playing();
        live.held.strobe = true;
        let held = run(&live, &m, 4, ONE);
        assert!(held.iter().any(|l| l.dimmer == 0.0) && held.iter().any(|l| l.dimmer > 0.5));
        live.held.strobe = false;
        assert!(run(&live, &m, 4, ONE).iter().all(|l| l.dimmer > 0.5), "steady again once let go");
    }

    #[test]
    fn a_cloud_link_holds_the_strobe_to_its_cap_and_the_lan_runs_full() {
        let mut live = Live::default();
        live.show.effect = Effect::Strobe(Rate::Quarter);
        let m = playing();
        assert_eq!(live.strobe_hz(&m, Some(2.0)), Some((8.0, 2.0)));
        let flips = |cap| {
            let looks: Vec<Look> = (0..1000).map(|k| live.look(&m, k as f64 * 0.002, k as f64 * 0.001, cap)).collect();
            looks.windows(2).filter(|w| w[0].dimmer != w[1].dimmer).count()
        };
        assert!(flips(Place { cap: Some(2.0), ..ONE }) <= 4, "two flashes a second at most");
        assert!(flips(ONE) >= 14, "eight a second on the LAN");
    }

    #[test]
    fn auto_turns_the_style_at_each_section() {
        let mut live = Live::default();
        live.show.auto = true;
        let mut m = playing();
        for (part, want) in [(Part::Build, Effect::Chase), (Part::Drop, Effect::Drop), (Part::Break, Effect::Breathe)] {
            m.part = part;
            live.step(&m, Preset::House);
            assert_eq!(live.show.effect, want);
        }
        m.part = Part::Groove;
        live.step(&m, Preset::House);
        assert!(grooves(Preset::House, 6).contains(&live.show.effect));
    }

    #[test]
    fn the_mood_reads_the_energy_and_the_key() {
        let mut m = playing();
        m.energy = 3;
        assert_eq!(Mood::of(&m), Mood::Chill);
        m.energy = 9;
        assert_eq!(Mood::of(&m), Mood::Party);
        (m.energy, m.minor) = (6, Some(true));
        assert_eq!(Mood::of(&m), Mood::Cool);
        m.minor = Some(false);
        assert_eq!(Mood::of(&m), Mood::Warm);
    }

    #[test]
    fn the_show_settings_come_back_as_kept() {
        let show = Show {
            effect: Effect::Strobe(Rate::Hz(12.0)),
            palette: 6,
            custom: vec![vec![[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]],
            mood: Mood::Cool,
            intensity: 0.5,
            speed: 2.0,
            auto: true,
            strobe: Rate::Quarter,
        };
        assert_eq!(Show::from_text(&show.to_text()), show);
        assert_eq!(Show::from_text(""), Show::default());
    }
}
