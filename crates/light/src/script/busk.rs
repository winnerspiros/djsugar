//! Busking over the script: the DJ's held pads and faders win over the written cues.

use super::Moment;
use super::style::Family;
use crate::fx::{Effect, Layer};
use crate::patch::{Look, Patch};

#[derive(Debug, Clone, PartialEq)]
pub struct Busk {
    /// A family held instead of the script's.
    pub family: Option<Family>,
    /// A hue held instead of the script's.
    pub hue: Option<f32>,
    /// Movement speed times this.
    pub speed: f32,
    pub strobe: bool,
    pub blackout: bool,
    /// Held full-white flash on everything.
    pub flash: bool,
    pub master: f32,
    /// Fixtures set by hand, by patch index.
    pub manual: Vec<Option<Look>>,
}

impl Default for Busk {
    fn default() -> Self {
        Self {
            family: None,
            hue: None,
            speed: 1.0,
            strobe: false,
            blackout: false,
            flash: false,
            master: 1.0,
            manual: Vec::new(),
        }
    }
}

impl Busk {
    /// The script's moment with the held choices put over it.
    pub fn over(&self, mut m: Moment) -> Moment {
        if let Some(f) = self.family {
            m.family = f;
        }
        if let Some(h) = self.hue {
            m.accent = (h + m.accent - m.hue).rem_euclid(1.0);
            m.hue = h;
        }
        m.speed *= self.speed.max(0.0);
        m.blackout = (m.blackout && !self.flash) || self.blackout;
        m
    }

    /// Layers for held pads, put over the script's layers.
    pub fn add(&self, patch: &Patch, m: &Moment, layers: &mut Vec<Layer>) {
        let all: Vec<usize> = (0..patch.fixtures.len()).collect();
        if self.strobe {
            layers.push(Layer {
                effect: Effect::Strobe { rate: 0.6 + 0.4 * m.energy },
                fixtures: all.clone(),
                amount: 1.0,
            });
        }
        if self.flash {
            layers.push(Layer { effect: Effect::Color([1.0; 3]), fixtures: all.clone(), amount: 1.0 });
            layers.push(Layer { effect: Effect::BeatFlash { decay: 2.0 }, fixtures: all, amount: 1.0 });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::Script;

    #[test]
    fn held_pads_win_over_the_script() {
        let m = Script::default().at(0.0);
        let b = Busk { family: Some(Family::Hard), hue: Some(0.5), blackout: true, speed: 2.0, ..Busk::default() };
        let o = b.over(m);
        assert_eq!(o.family, Family::Hard);
        assert!(o.blackout && (o.hue - 0.5).abs() < 1e-6 && (o.speed - 2.0 * m.speed).abs() < 1e-6);
        let flash = Busk { flash: true, ..Busk::default() };
        assert!(!flash.over(Moment { blackout: true, ..m }).blackout);
    }
}
