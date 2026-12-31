//! Skins: `.djsskin` files (a zip holding `skin.txt` and pictures) that recolour and reshape the DJ screens, the
//! player, or both. Data only; every value is checked, text kept readable, and what is missing stays Default.

pub mod colour;
pub mod picture;
pub mod store;

use sugar_ui::{Black, Inks, rgb};

use crate::mods::manifest::{Manifest, quoted};
use crate::mods::zip;

/// The newest `format` this app reads.
pub const FORMAT: u32 = 1;
/// The most the preview is kept at, a side.
const PREVIEW: u32 = 256;

/// The two sides of the app a skin is chosen for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Dj,
    Player,
}

impl Part {
    pub const BOTH: [Part; 2] = [Part::Dj, Part::Player];

    fn key(self) -> &'static str {
        match self {
            Part::Dj => "dj",
            Part::Player => "player",
        }
    }
}

/// What a slot's colour is drawn as: the ground others sit on, words, or marks and controls.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    Ground,
    Text,
    Mark,
}

/// A colour of the app's a skin may change: its key under the part's section, the colour Default has, the app's
/// other colours that go with it, and what it is.
struct Slot {
    part: Part,
    key: &'static str,
    colour: u32,
    also: &'static [u32],
    role: Role,
    note: &'static str,
}

const fn slot(
    part: Part,
    key: &'static str,
    colour: u32,
    also: &'static [u32],
    role: Role,
    note: &'static str,
) -> Slot {
    Slot { part, key, colour, also, role, note }
}

use Part::{Dj, Player};
use Role::{Ground, Mark, Text};

const SLOTS: [Slot; 35] = [
    slot(Dj, "background", 0x0e0e10, &[0x101112, 0x101012, 0x120f14], Ground, "behind everything"),
    slot(Dj, "well", 0x0d0d0e, &[0x0c0c0c, 0x0b0b0d, 0x09080b], Ground, "sunken areas: meters, waveforms"),
    slot(Dj, "panel", 0x1a1a1c, &[0x1c1c20, 0x1a171d], Ground, "decks, mixer, cards"),
    slot(Dj, "control", 0x161618, &[0x141417], Ground, "buttons at rest"),
    slot(Dj, "raised", 0x232326, &[0x2b2b2b, 0x26262b, 0x2a2a30, 0x27232c], Ground, "menus and lifted controls"),
    slot(
        Dj,
        "pressed",
        0x2c2c2f,
        &[0x3a3a3d, 0x46464d, 0x38333f],
        Ground,
        "a control held down, a row under the pointer",
    ),
    slot(Dj, "border", 0x353538, &[0x3a3a40, 0x3e3e42, 0x39343f], Mark, "hairline frames"),
    slot(Dj, "separator", 0x28282b, &[0x242028], Mark, "lines between parts"),
    slot(Dj, "text", 0xf2f2f7, &[0xe8e8e8, 0xf4f1f6], Text, "words"),
    slot(Dj, "dim", 0x8e8e93, &[0xb0b0b0, 0x8a8a90, 0x8b8b93, 0xb2acba], Text, "secondary words"),
    slot(Dj, "faint", 0x55555c, &[0x555555, 0x55555a, 0x8a8394], Text, "hints"),
    slot(Dj, "accent", 0xff4fa8, &[], Mark, "what is on or picked"),
    slot(Dj, "automix", 0x30c158, &[], Mark, "Automix, and the vocals stem"),
    slot(Dj, "deck.a", 0x3a8dff, &[], Mark, "deck A"),
    slot(Dj, "deck.b", 0xf0443a, &[], Mark, "deck B"),
    slot(Dj, "deck.c", 0xffb340, &[], Mark, "deck C"),
    slot(Dj, "deck.d", 0xb07cff, &[], Mark, "deck D"),
    slot(Dj, "stem.drums", 0x4a9eff, &[], Mark, "drums stem"),
    slot(Dj, "stem.bass", 0xff5a5f, &[], Mark, "bass stem"),
    slot(Dj, "stem.other", 0xffa23a, &[], Mark, "instruments stem"),
    slot(Dj, "wave.low", 0xa8380e, &[], Mark, "waveform lows"),
    slot(Dj, "wave.mid", 0xe8621a, &[], Mark, "waveform mids"),
    slot(Dj, "wave.high", 0xf5a02a, &[], Mark, "waveform highs"),
    slot(Dj, "wave.top", 0xffd98a, &[], Mark, "waveform peaks"),
    slot(Dj, "meter.low", 0x85c85b, &[], Mark, "level meter, safe"),
    slot(Dj, "meter.mid", 0xfca001, &[], Mark, "level meter, near the top"),
    slot(Dj, "meter.high", 0xea2a4e, &[], Mark, "level meter, at the top"),
    slot(Dj, "good", 0x00e676, &[], Mark, "all is well"),
    slot(Dj, "bad", 0xff6b6b, &[], Mark, "something is wrong"),
    slot(Dj, "warn", 0xffd54f, &[], Mark, "take care"),
    slot(Player, "background", 0x08080b, &[0x1a1626], Ground, "behind the player's pages"),
    slot(Player, "panel", 0x111114, &[0x2c2640], Ground, "the player's sheets and rows"),
    slot(Player, "text", 0xf4f4f7, &[], Text, "words, lyrics sung now"),
    slot(Player, "soft", 0xb9b9c4, &[0xd8d0ff], Text, "secondary words, lyrics to come"),
    slot(Player, "faint", 0x7d7d8a, &[], Text, "hints, the progress bar's rest"),
];

/// The colours, darks and sizes one part is drawn with.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// By [`SLOTS`] place; only the part's own slots mean anything.
    colours: Vec<u32>,
    pub black: Black,
    pub radius: f32,
    pub line: f32,
    pub text: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self { colours: SLOTS.iter().map(|s| s.colour).collect(), black: Black::Off, radius: 1.0, line: 1.0, text: 1.0 }
    }
}

impl Look {
    /// What the painter draws this look with: only the colours that differ from Default are swapped.
    pub fn inks(&self, part: Part) -> Inks {
        let mut swaps = Vec::new();
        for (s, &c) in SLOTS.iter().zip(&self.colours).filter(|(s, _)| s.part == part) {
            if c != s.colour {
                swaps.extend([s.colour].iter().chain(s.also).map(|&from| (rgb(from) & 0xff_ffff, rgb(c) & 0xff_ffff)));
            }
        }
        Inks { swaps, black: self.black, radius: self.radius, line: self.line, text: self.text }
    }

    /// The colour of the part's slot `key`.
    pub fn colour(&self, part: Part, key: &str) -> Option<u32> {
        SLOTS.iter().position(|s| s.part == part && s.key == key).map(|i| self.colours[i])
    }

    /// Words and marks moved until each stands apart from every ground of its part as far as the rules ask, or
    /// as far as Default has it where Default itself stands closer (its faint hints).
    fn keep_readable(&mut self, part: Part) {
        let grounds: Vec<usize> =
            (0..SLOTS.len()).filter(|&i| SLOTS[i].part == part && SLOTS[i].role == Ground).collect();
        for i in (0..SLOTS.len()).filter(|&i| SLOTS[i].part == part && SLOTS[i].role != Ground) {
            let least: f32 = if SLOTS[i].role == Text { 4.5 } else { 3.0 };
            let pairs: Vec<(u32, f32)> = grounds
                .iter()
                .map(|&g| (self.colours[g], least.min(colour::contrast(SLOTS[i].colour, SLOTS[g].colour) * 0.99)))
                .collect();
            self.colours[i] = colour::readable(self.colours[i], &pairs);
        }
    }
}

/// Which parts a skin is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Covers {
    Dj,
    Player,
    Both,
}

impl Covers {
    pub fn has(self, part: Part) -> bool {
        matches!((self, part), (Covers::Both, _) | (Covers::Dj, Part::Dj) | (Covers::Player, Part::Player))
    }
}

/// A skin read and checked: nothing in it can be out of range.
#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    pub name: String,
    pub author: String,
    pub version: String,
    pub covers: Covers,
    pub dj: Look,
    pub player: Look,
    pub preview: Option<picture::Picture>,
    /// The preview as it came, for writing the skin out again.
    preview_file: Option<(String, Vec<u8>)>,
    /// What was passed over: values that did not read, keys this app does not know.
    pub notes: Vec<String>,
}

impl Default for Skin {
    fn default() -> Self {
        Self {
            name: "Default".into(),
            author: "DJ Sugar".into(),
            version: "1".into(),
            covers: Covers::Both,
            dj: Look::default(),
            player: Look::default(),
            preview: None,
            preview_file: None,
            notes: Vec::new(),
        }
    }
}

/// `a` as a version, `1.2.3` read as numbers, to compare with another.
pub(crate) fn version(a: &str) -> Vec<u32> {
    a.trim().trim_start_matches('v').split('.').map(|p| p.trim().parse().unwrap_or(0)).collect()
}

/// The slots a skin is told apart by at a glance, for each part: grounds first, then its marks.
const SWATCH: [[&str; 5]; 2] =
    [["background", "panel", "accent", "deck.a", "deck.b"], ["background", "panel", "text", "soft", "faint"]];

impl Skin {
    /// The part's main colours, for a strip of swatches.
    pub fn swatch(&self, part: Part) -> [u32; 5] {
        let look = self.look(part);
        SWATCH[part as usize].map(|k| look.colour(part, k).unwrap_or(0))
    }

    pub fn look(&self, part: Part) -> &Look {
        match part {
            Part::Dj => &self.dj,
            Part::Player => &self.player,
        }
    }

    /// Reads a `.djsskin`'s bytes; refused whole only when it is no skin, broken, or made for a newer app.
    pub fn open(bytes: &[u8]) -> Result<Skin, String> {
        let files = zip::list(bytes, &zip::SKIN)?;
        let manifest = ["skin.txt", "skin.toml"]
            .iter()
            .find_map(|n| files.iter().find(|e| e.name.eq_ignore_ascii_case(n)))
            .ok_or("no skin.txt inside: this is not a skin")?;
        let m = Manifest::parse(&zip::read(bytes, manifest)?);
        let format = m.get("format").map_or(Some(1), |f| f.parse::<u32>().ok()).ok_or("its format is not a number")?;
        if format > FORMAT {
            return Err(format!("made for format {format}; this app reads up to {FORMAT}. Update the app"));
        }
        if let Some(min) = m.get("min_app")
            && version(min) > version(env!("CARGO_PKG_VERSION"))
        {
            return Err(format!("needs DJ Sugar {min} or newer"));
        }
        let mut skin = Skin::from_manifest(&m);
        if let Some(name) = m.get("images.preview") {
            match files.iter().find(|e| e.name.eq_ignore_ascii_case(name)) {
                Some(e) => {
                    let raw = zip::read(bytes, e)?;
                    match picture::decode(raw.clone(), PREVIEW) {
                        Ok(p) => (skin.preview, skin.preview_file) = (Some(p), Some((e.name.clone(), raw))),
                        Err(why) => skin.notes.push(format!("preview: {why}")),
                    }
                }
                None => skin.notes.push(format!("preview: {name} is not inside")),
            }
        }
        Ok(skin)
    }

    /// The skin a manifest describes, Default wherever it says nothing or something that does not read.
    pub fn from_manifest(m: &Manifest) -> Skin {
        let mut skin = Skin::default();
        let text = |k: &str, most: usize| m.get(k).map(|v| v.chars().take(most).collect::<String>());
        skin.name = text("name", 48).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "Unnamed".into());
        skin.author = text("author", 64).unwrap_or_default();
        skin.version = text("version", 16).unwrap_or_default();
        skin.covers = match m.get("part").map(str::to_ascii_lowercase).as_deref() {
            Some("dj") => Covers::Dj,
            Some("player") => Covers::Player,
            _ => Covers::Both,
        };
        let known = ["format", "min_app", "name", "author", "version", "part", "description", "images.preview"];
        for key in m.keys() {
            let kept = known.contains(&key)
                || Part::BOTH.iter().any(|p| {
                    let Some(k) = key.strip_prefix(p.key()).and_then(|k| k.strip_prefix('.')) else { return false };
                    ["black", "corner_radius", "line_weight", "font_scale"].contains(&k)
                        || SLOTS.iter().any(|s| s.part == *p && s.key == k)
                });
            if !kept {
                skin.notes.push(format!("{key}: not a key this app knows"));
            }
        }
        for part in Part::BOTH {
            let look = match part {
                Part::Dj => &mut skin.dj,
                Part::Player => &mut skin.player,
            };
            for (i, s) in SLOTS.iter().enumerate().filter(|(_, s)| s.part == part) {
                let key = format!("{}.{}", part.key(), s.key);
                if let Some(v) = m.get(&key) {
                    match colour::parse(v) {
                        Some(c) => look.colours[i] = c,
                        None => skin.notes.push(format!("{key}: {v:?} is not a colour")),
                    }
                }
            }
            let at = |k: &str| format!("{}.{k}", part.key());
            look.black = match m.get(&at("black")).map(str::to_ascii_lowercase).as_deref() {
                Some("greys" | "grays" | "yes" | "true") => Black::Greys,
                Some("dark" | "all") => Black::Dark,
                _ => Black::Off,
            };
            look.radius = m.number(&at("corner_radius"), 0.0, 2.0).unwrap_or(1.0);
            look.line = m.number(&at("line_weight"), 0.5, 2.0).unwrap_or(1.0);
            look.text = m.number(&at("font_scale"), 0.9, 1.15).unwrap_or(1.0);
            look.keep_readable(part);
        }
        skin
    }

    /// The skin as a `skin.txt`: every key this app reads, with what it does, so it is a whole starting point.
    pub fn text(&self) -> String {
        let covers = match self.covers {
            Covers::Dj => "dj",
            Covers::Player => "player",
            Covers::Both => "both",
        };
        let mut t = format!(
            "# A DJ Sugar skin. Colours: #rgb, #rrggbb, #rrggbbaa, rgb(), hsl(). Missing keys stay Default.\n\
             format = {FORMAT}\nname = {}\nauthor = {}\nversion = {}\n# dj, player or both\npart = {covers}\n",
            quoted(&self.name),
            quoted(&self.author),
            quoted(&self.version),
        );
        if let Some((name, _)) = &self.preview_file {
            t += &format!(
                "\n[images]\n# PNG, JPEG or WebP, any size: shown in the skin list\npreview = {}\n",
                quoted(name)
            );
        }
        for part in Part::BOTH {
            let look = self.look(part);
            let black = match look.black {
                Black::Off => "off",
                Black::Greys => "greys",
                Black::Dark => "dark",
            };
            t += &format!(
                "\n[{}]\n# off, greys (dark greys drawn pure black) or dark (any dark fill black)\nblack = {black}\n\
                 # corner rounding 0 to 2, line weight 0.5 to 2, text size 0.9 to 1.15, times the app's own\n\
                 corner_radius = {}\nline_weight = {}\nfont_scale = {}\n",
                part.key(),
                look.radius,
                look.line,
                look.text,
            );
            for (s, c) in SLOTS.iter().zip(&look.colours).filter(|(s, _)| s.part == part) {
                t += &format!("{} = #{c:06x}  # {}\n", s.key, s.note);
            }
        }
        t
    }

    /// The skin as a `.djsskin` file.
    pub fn package(&self) -> Vec<u8> {
        let text = self.text();
        let mut files: Vec<(&str, &[u8])> = vec![("skin.txt", text.as_bytes())];
        if let Some((name, bytes)) = &self.preview_file {
            files.push((name, bytes));
        }
        zip::write(&files)
    }
}

/// The skins that come with the app, as `.djsskin` packages built from their folders under `res/skins`.
pub const BUILT_IN: [(&str, &[u8]); 3] = [
    ("default", include_bytes!("../../../../res/skins/default/skin.txt")),
    ("oled", include_bytes!("../../../../res/skins/oled/skin.txt")),
    ("donut", include_bytes!("../../../../res/skins/donut/skin.txt")),
];

/// The built-in skin with this id, read by the same loader as any other.
pub fn built_in(id: &str) -> Option<Skin> {
    let (_, text) = BUILT_IN.iter().find(|b| b.0 == id)?;
    Skin::open(&zip::write(&[("skin.txt", text)])).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_colour_of_the_app_goes_with_two_slots_of_a_part() {
        let mut seen = Vec::new();
        for s in &SLOTS {
            for &c in std::iter::once(&s.colour).chain(s.also) {
                assert!(!seen.contains(&(s.part, c)), "{:06x} is in two of {:?}'s slots", c, s.part);
                seen.push((s.part, c));
            }
        }
    }

    fn skin(text: &str) -> Skin {
        Skin::from_manifest(&Manifest::parse(text.as_bytes()))
    }

    #[test]
    fn the_default_skin_file_is_exactly_the_built_in_look() {
        let d = built_in("default").unwrap();
        assert_eq!((d.dj.clone(), d.player.clone()), (Look::default(), Look::default()));
        assert!(d.notes.is_empty(), "{:?}", d.notes);
        assert_eq!(d.dj.inks(Part::Dj), Inks::default());
        assert_eq!(d.player.inks(Part::Player), Inks::default());
        assert_eq!(d.text(), String::from_utf8_lossy(BUILT_IN[0].1), "res/skins/default/skin.txt is Default's text()");
    }

    #[test]
    fn true_oled_draws_dark_greys_black_on_both_sides() {
        let o = built_in("oled").unwrap();
        assert_eq!(o.name, "True OLED");
        assert_eq!(o.dj.inks(Part::Dj).black, Black::Greys);
        assert_eq!(o.player.inks(Part::Player).black, Black::Dark);
        assert!(o.notes.is_empty(), "{:?}", o.notes);
    }

    #[test]
    fn sugar_donut_reads_cleanly_and_keeps_every_colour_it_names() {
        let d = built_in("donut").unwrap();
        assert_eq!(d.name, "Sugar Donut");
        assert!(d.notes.is_empty(), "{:?}", d.notes);
        let m = Manifest::parse(BUILT_IN[2].1);
        let mut moved = Vec::new();
        for part in Part::BOTH {
            for s in SLOTS.iter().filter(|s| s.part == part) {
                let Some(v) = m.get(&format!("{}.{}", part.key(), s.key)) else { continue };
                let want = colour::parse(v).unwrap();
                let got = d.look(part).colour(part, s.key).unwrap();
                if got != want {
                    moved.push(format!("{}.{} {want:06x} to {got:06x}", part.key(), s.key));
                }
            }
        }
        assert!(moved.is_empty(), "the readability guard moved {moved:?}");
    }

    /// Writes each built-in as a `.djsskin`, Sugar Donut with its preview, to the folder in DJSUGAR_PACK_SKINS.
    #[test]
    fn the_built_in_skins_pack_into_files_that_read_back() {
        let preview = include_bytes!("../../../../res/skins/donut/preview.png");
        for (id, text) in BUILT_IN {
            let (file, text) = match id {
                "donut" => {
                    ("sugar-donut", format!("{}\n[images]\npreview = preview.png\n", String::from_utf8_lossy(text)))
                }
                "oled" => ("true-oled", String::from_utf8_lossy(text).into_owned()),
                _ => (id, String::from_utf8_lossy(text).into_owned()),
            };
            let mut inside: Vec<(&str, &[u8])> = vec![("skin.txt", text.as_bytes())];
            if id == "donut" {
                inside.push(("preview.png", preview));
            }
            let skin = Skin::open(&zip::write(&inside)).unwrap();
            assert!(skin.notes.is_empty() && (id != "donut" || skin.preview.is_some()), "{id}: {:?}", skin.notes);
            let bytes = skin.package();
            let again = Skin::open(&bytes).unwrap();
            assert_eq!((&again.name, &again.dj, &again.player), (&skin.name, &skin.dj, &skin.player));
            if let Some(dir) = std::env::var_os("DJSUGAR_PACK_SKINS") {
                std::fs::write(std::path::Path::new(&dir).join(format!("{file}.djsskin")), bytes).unwrap();
            }
        }
    }

    #[test]
    fn a_five_line_skin_changes_only_what_it_names() {
        let s = skin("name = Mint\n[dj]\naccent = #3fb\nbackground = rgb(0, 20, 30)\n");
        assert_eq!(s.dj.colour(Part::Dj, "accent"), Some(0x33ffbb));
        assert_eq!(s.dj.colour(Part::Dj, "panel"), Some(0x1a1a1c));
        let swaps = s.dj.inks(Part::Dj).swaps;
        assert!(swaps.contains(&(rgb(0xff4fa8) & 0xff_ffff, rgb(0x33ffbb) & 0xff_ffff)));
        assert!(!swaps.iter().any(|w| w.0 == rgb(0x1a1a1c) & 0xff_ffff));
        assert_eq!(s.player, Look::default());
    }

    #[test]
    fn text_the_same_as_its_ground_is_made_readable() {
        let s = skin(
            "[dj]\nbackground = #ffffff\npanel = #ffffff\ncontrol = #fff\nraised = #fff\nwell = #fff\npressed=#fff\ntext = #ffffff\ndim = #fefefe\n",
        );
        for k in ["text", "dim"] {
            let c = s.dj.colour(Part::Dj, k).unwrap();
            assert!(colour::contrast(c, 0xffffff) >= 4.5, "{k} {c:06x}");
        }
        let s = skin("[player]\nbackground = #000\npanel = #000\ntext = #000\n");
        assert!(colour::contrast(s.player.colour(Part::Player, "text").unwrap(), 0) >= 4.5);
    }

    #[test]
    fn sizes_are_kept_in_their_ranges_and_nonsense_is_noted() {
        let s = skin(
            "[dj]\ncorner_radius = 99\nline_weight = 0\nfont_scale = 5\naccent = banana\nshader = x.wgsl\n[script]\nrun = rm\n",
        );
        assert_eq!((s.dj.radius, s.dj.line, s.dj.text), (2.0, 0.5, 1.15));
        assert_eq!(s.dj.colour(Part::Dj, "accent"), Some(0xff4fa8));
        assert_eq!(s.notes.len(), 3, "{:?}", s.notes);
    }

    #[test]
    fn a_skin_for_a_newer_app_is_refused_with_why() {
        let z = zip::write(&[("skin.txt", b"format = 9")]);
        assert!(Skin::open(&z).unwrap_err().contains("format 9"));
        let z = zip::write(&[("skin.txt", b"min_app = 999.0")]);
        assert!(Skin::open(&z).unwrap_err().contains("999"));
        assert!(Skin::open(&zip::write(&[("x.txt", b"")])).is_err());
    }

    #[test]
    fn a_skin_written_out_reads_back_the_same() {
        let s = skin(
            "name = \"Loud # one\"\nauthor = me\npart = dj\n[dj]\naccent = #0f0\nblack = greys\ncorner_radius = 0.5\n",
        );
        let back = Skin::open(&s.package()).unwrap();
        assert_eq!((back.name.as_str(), back.covers, back.dj.clone()), ("Loud # one", Covers::Dj, s.dj.clone()));
    }

    #[test]
    fn every_default_colour_belongs_to_one_slot_of_its_part() {
        for part in Part::BOTH {
            let all: Vec<u32> = SLOTS
                .iter()
                .filter(|s| s.part == part)
                .flat_map(|s| [s.colour].into_iter().chain(s.also.iter().copied()))
                .collect();
            for (i, c) in all.iter().enumerate() {
                assert!(!all[i + 1..].contains(c), "{c:06x}");
            }
        }
    }

    #[test]
    fn the_app_palette_is_what_the_slots_say() {
        use crate::theme;
        let d = Look::default();
        for (key, c) in
            [("background", theme::BACKDROP), ("panel", theme::PANEL), ("text", theme::TEXT), ("accent", theme::ACCENT)]
        {
            assert_eq!(rgb(d.colour(Part::Dj, key).unwrap()), c, "{key}");
        }
        assert_eq!(rgb(d.colour(Part::Player, "text").unwrap()), crate::listen::glass::TEXT);
        assert_eq!(rgb(d.colour(Part::Player, "background").unwrap()), crate::listen::glass::NIGHT);
        assert_eq!(rgb(d.colour(Part::Dj, "deck.a").unwrap()), crate::sugar::DECK[0]);
    }

    #[test]
    fn random_manifests_never_panic_and_always_stay_readable() {
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for _ in 0..400 {
            let (ground, ink) = (next() & 0xffffff, next() & 0xffffff);
            let mut t = format!("[dj]\ntext = #{ink:06x}\ndim = #{:06x}\n", next() & 0xffffff);
            for k in ["background", "well", "panel", "control", "raised", "pressed"] {
                t += &format!("{k} = #{ground:06x}\n");
            }
            t += &format!("black = {}\ncorner_radius = {}\n", next() % 3, next() % 9);
            let s = skin(&t);
            for k in ["text", "dim"] {
                let c = s.dj.colour(Part::Dj, k).unwrap();
                assert!(colour::contrast(c, ground as u32) >= 4.4, "{t}");
            }
        }
    }
}
