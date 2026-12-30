//! A skin as the painter applies it: colours swapped for others, dark greys made black, sizes scaled.

/// Which dark colours a skin draws pure black, for OLED screens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Black {
    #[default]
    Off,
    /// Opaque greys dark enough to be a panel's or the backdrop's.
    Greys,
    /// Any opaque fill that dark, tinted or not: the player's grounds take the cover's colour.
    Dark,
}

/// What a skin changes in every frame painted; the default changes nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct Inks {
    /// Colours (alpha left out) and what they become; the alpha drawn with is kept.
    pub swaps: Vec<(u32, u32)>,
    pub black: Black,
    /// Corner radii, borders and text sizes, as multiples of the app's own.
    pub radius: f32,
    pub line: f32,
    pub text: f32,
}

impl Default for Inks {
    fn default() -> Self {
        Self { swaps: Vec::new(), black: Black::Off, radius: 1.0, line: 1.0, text: 1.0 }
    }
}

impl Inks {
    /// `c` as the skin draws it: swapped when it is one of the skin's colours, its alpha kept.
    pub fn ink(&self, c: u32) -> u32 {
        let rgb = c & 0x00ff_ffff;
        match self.swaps.iter().find(|s| s.0 == rgb) {
            Some(&(_, to)) => to & 0x00ff_ffff | c & 0xff00_0000,
            None => c,
        }
    }

    /// A filled area's colour: swapped, then made black when it is as dark as the skin blackens.
    pub fn fill(&self, c: u32) -> u32 {
        let c = self.ink(c);
        let [r, g, b, a] = c.to_le_bytes();
        let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
        let dark = a == 0xff && hi <= 0x26;
        let black = match self.black {
            Black::Off => false,
            Black::Greys => dark && hi - lo <= 8,
            Black::Dark => dark,
        };
        if black { u32::from_le_bytes([0, 0, 0, a]) } else { c }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rgb, rgba};

    #[test]
    fn the_default_changes_no_colour() {
        let k = Inks::default();
        for c in [rgb(0x1a1a1c), rgba(0xff4fa880), 0, rgb(0xffffff)] {
            assert_eq!((k.ink(c), k.fill(c)), (c, c));
        }
    }

    #[test]
    fn a_swapped_colour_keeps_the_alpha_it_was_drawn_with() {
        let k = Inks { swaps: vec![(rgb(0xff4fa8) & 0xffffff, rgb(0x00ff00))], ..Inks::default() };
        assert_eq!(k.ink(rgba(0xff4fa840)), rgba(0x00ff0040));
        assert_eq!(k.ink(rgb(0xff4fa9)), rgb(0xff4fa9));
    }

    #[test]
    fn greys_go_black_but_tinted_darks_only_when_asked() {
        let greys = Inks { black: Black::Greys, ..Inks::default() };
        let dark = Inks { black: Black::Dark, ..Inks::default() };
        assert_eq!(greys.fill(rgb(0x1a1a1c)), rgb(0));
        assert_eq!(greys.fill(rgb(0x200f22)), rgb(0x200f22));
        assert_eq!(dark.fill(rgb(0x200f22)), rgb(0));
        assert_eq!(dark.fill(rgba(0x1a1a1c80)), rgba(0x1a1a1c80));
        assert_eq!(dark.ink(rgb(0x1a1a1c)), rgb(0x1a1a1c));
    }
}
