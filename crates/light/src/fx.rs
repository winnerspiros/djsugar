//! The effect engine: chases, colour, movement and strobe layers timed by the beat grid,
//! and an automatic show that picks them from the song's sections, energy, stems and mixes.

use crate::patch::{Look, Patch};

/// Where a song is, from the song map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Intro,
    Verse,
    Build,
    Drop,
    Break,
    Outro,
}

/// What the music is doing this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Music {
    /// Beats since the song's first downbeat, from the beat grid.
    pub beat: f64,
    pub beats_per_bar: u32,
    pub section: Section,
    /// 0..=1 from the energy curve.
    pub energy: f32,
    /// Stem levels 0..=1 this frame.
    pub kick: f32,
    pub vocal: f32,
    /// Progress 0..=1 of a mix from one song into the next, when one runs.
    pub mix: Option<f32>,
}

impl Music {
    fn phase(&self) -> f32 {
        self.beat.rem_euclid(1.0) as f32
    }

    fn bar(&self) -> f64 {
        self.beat / f64::from(self.beats_per_bar.max(1))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Circle,
    Eight,
    Sweep,
    Tilt,
}

/// One effect over some fixtures.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// One fixture lit at a time, stepping `per_beat` times a beat; `bounce` runs back and forth.
    Chase { per_beat: f32, bounce: bool, color: [f32; 3] },
    /// Hues rolling across the fixtures, one turn every `bars`.
    Rainbow { bars: f32, spread: f32 },
    /// A fixed colour for everything.
    Color([f32; 3]),
    /// Alternates two colours on each beat.
    Swap { a: [f32; 3], b: [f32; 3] },
    /// Pan/tilt figure of `size` (0..=1) over `beats`, phase spread across fixtures.
    Move { shape: Shape, size: f32, beats: f32, spread: f32 },
    /// A flash on every beat that falls off by `decay` beats.
    BeatFlash { decay: f32 },
    /// Fixture strobe at `rate`.
    Strobe { rate: f32 },
    /// Dimmer following the kick stem.
    KickPulse { floor: f32 },
    /// Dimmer following the vocal stem.
    VocalGlow,
    /// Smoke at `level`.
    Fog { level: f32 },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub effect: Effect,
    /// Patch indices it acts on, in effect order.
    pub fixtures: Vec<usize>,
    /// 0..=1 mix of the layer over what is under it.
    pub amount: f32,
}

/// Hue 0..1 at full saturation to RGB.
pub fn hue(h: f32) -> [f32; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    match h as u32 {
        0 => [1.0, x, 0.0],
        1 => [x, 1.0, 0.0],
        2 => [0.0, 1.0, x],
        3 => [0.0, x, 1.0],
        4 => [x, 0.0, 1.0],
        _ => [1.0, 0.0, x],
    }
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

impl Layer {
    fn apply(&self, m: &Music, looks: &mut [Look]) {
        let n = self.fixtures.len().max(1);
        let t = self.amount.clamp(0.0, 1.0);
        for (k, &i) in self.fixtures.iter().enumerate() {
            let Some(l) = looks.get_mut(i) else { continue };
            let at = k as f32 / n as f32;
            match self.effect {
                Effect::Chase { per_beat, bounce, color } => {
                    let step = (m.beat * f64::from(per_beat)).floor() as i64;
                    let cycle = if bounce && n > 1 { 2 * n as i64 - 2 } else { n as i64 };
                    let mut s = step.rem_euclid(cycle) as usize;
                    if s >= n {
                        s = cycle as usize - s;
                    }
                    let on = if s == k { 1.0 } else { 0.0 };
                    l.dimmer += (on - l.dimmer) * t;
                    l.color = mix3(l.color, color, t);
                }
                Effect::Rainbow { bars, spread } => {
                    let h = (m.bar() / f64::from(bars.max(0.01))) as f32 + at * spread;
                    l.color = mix3(l.color, hue(h), t);
                }
                Effect::Color(c) => l.color = mix3(l.color, c, t),
                Effect::Swap { a, b } => {
                    let even = (m.beat.floor() as i64 + k as i64).rem_euclid(2) == 0;
                    l.color = mix3(l.color, if even { a } else { b }, t);
                }
                Effect::Move { shape, size, beats, spread } => {
                    let p = ((m.beat / f64::from(beats.max(0.25))) as f32 + at * spread) * std::f32::consts::TAU;
                    let (x, y) = match shape {
                        Shape::Circle => (p.cos(), p.sin()),
                        Shape::Eight => (p.sin(), (2.0 * p).sin()),
                        Shape::Sweep => (p.sin(), 0.0),
                        Shape::Tilt => (0.0, p.sin()),
                    };
                    l.pan += (x * size - l.pan) * t;
                    l.tilt += (y * size - l.tilt) * t;
                }
                Effect::BeatFlash { decay } => {
                    let v = (1.0 - m.phase() / decay.max(0.05)).max(0.0);
                    l.dimmer += (v - l.dimmer) * t;
                }
                Effect::Strobe { rate } => l.strobe = rate * t,
                Effect::KickPulse { floor } => {
                    let v = floor + (1.0 - floor) * m.kick.clamp(0.0, 1.0);
                    l.dimmer += (v - l.dimmer) * t;
                }
                Effect::VocalGlow => {
                    let v = m.vocal.clamp(0.0, 1.0);
                    l.dimmer += (v - l.dimmer) * t;
                }
                Effect::Fog { level } => l.fog = level * t,
            }
        }
    }
}

/// Runs layers over a base look; manual looks set per fixture win over everything.
#[derive(Debug, Clone, Default)]
pub struct Show {
    pub layers: Vec<Layer>,
    pub manual: Vec<Option<Look>>,
    pub master: f32,
    pub blackout: bool,
}

impl Show {
    pub fn looks(&self, fixtures: usize, m: &Music) -> Vec<Look> {
        let mut looks = vec![Look { dimmer: 1.0, ..Look::default() }; fixtures];
        for layer in &self.layers {
            layer.apply(m, &mut looks);
        }
        for (l, manual) in looks.iter_mut().zip(&self.manual) {
            if let Some(o) = manual {
                *l = *o;
            }
        }
        let master = if self.blackout { 0.0 } else { self.master.clamp(0.0, 1.0) };
        for l in &mut looks {
            l.dimmer = l.dimmer.clamp(0.0, 1.0) * master;
            if master == 0.0 {
                l.strobe = 0.0;
            }
        }
        looks
    }
}

/// The automatic show: layers chosen from the patch's fixture kinds and the music.
pub fn auto(patch: &Patch, m: &Music) -> Vec<Layer> {
    use crate::fixture::Kind;
    let of = |want: &[Kind]| -> Vec<usize> {
        (0..patch.fixtures.len()).filter(|&i| want.contains(&patch.fixtures[i].definition.kind)).collect()
    };
    let washes = of(&[Kind::Par, Kind::Bar, Kind::Dimmer, Kind::Other, Kind::Effect]);
    let movers = of(&[Kind::MovingHead, Kind::Scanner]);
    let strobes = of(&[Kind::Strobe]);
    let smoke = of(&[Kind::Smoke]);
    let all: Vec<usize> = (0..patch.fixtures.len()).collect();
    let song = (m.beat / 256.0).floor() as f32;
    let base = hue(song * 0.37 + m.energy * 0.1);
    let other = hue(song * 0.37 + 0.5);
    let layer = |effect, fixtures: &Vec<usize>, amount| Layer { effect, fixtures: fixtures.clone(), amount };
    let mut out = Vec::new();
    match m.section {
        Section::Intro | Section::Outro => {
            out.push(layer(Effect::Color(base), &all, 1.0));
            out.push(layer(Effect::VocalGlow, &washes, 0.4));
            out.push(layer(Effect::Move { shape: Shape::Sweep, size: 0.3, beats: 32.0, spread: 0.5 }, &movers, 1.0));
        }
        Section::Verse => {
            out.push(layer(Effect::Swap { a: base, b: other }, &washes, 1.0));
            out.push(layer(Effect::KickPulse { floor: 0.4 }, &washes, m.energy));
            out.push(layer(Effect::Color(other), &movers, 1.0));
            out.push(layer(Effect::Move { shape: Shape::Eight, size: 0.4, beats: 16.0, spread: 0.25 }, &movers, 1.0));
        }
        Section::Build => {
            let rate = (m.beat.rem_euclid(16.0) / 16.0) as f32;
            out.push(layer(Effect::Color(base), &all, 1.0));
            out.push(layer(Effect::Chase { per_beat: 1.0 + 3.0 * rate, bounce: true, color: base }, &washes, 1.0));
            out.push(layer(
                Effect::Move { shape: Shape::Tilt, size: 0.2 + 0.6 * rate, beats: 2.0, spread: 0.0 },
                &movers,
                1.0,
            ));
            out.push(layer(Effect::Fog { level: 0.6 }, &smoke, 1.0));
        }
        Section::Drop => {
            out.push(layer(Effect::Rainbow { bars: 4.0, spread: 0.5 }, &all, 1.0));
            out.push(layer(Effect::KickPulse { floor: 0.15 }, &washes, 1.0));
            out.push(layer(Effect::Move { shape: Shape::Circle, size: 0.7, beats: 4.0, spread: 0.5 }, &movers, 1.0));
            out.push(layer(Effect::BeatFlash { decay: 0.3 }, &strobes, 1.0));
            if m.energy > 0.8 {
                out.push(layer(Effect::Strobe { rate: m.energy }, &strobes, 1.0));
            }
            out.push(layer(Effect::Fog { level: 0.3 }, &smoke, 1.0));
        }
        Section::Break => {
            out.push(layer(Effect::Color(other), &all, 1.0));
            out.push(layer(Effect::VocalGlow, &washes, 0.7));
            out.push(layer(Effect::Move { shape: Shape::Circle, size: 0.2, beats: 32.0, spread: 1.0 }, &movers, 1.0));
        }
    }
    if let Some(p) = m.mix {
        let swell = (p * std::f32::consts::PI).sin();
        out.push(layer(Effect::Color(other), &all, swell * 0.6));
        out.push(layer(Effect::Move { shape: Shape::Sweep, size: 0.5, beats: 8.0, spread: 1.0 }, &movers, swell));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn music(beat: f64, section: Section) -> Music {
        Music { beat, beats_per_bar: 4, section, energy: 0.9, kick: 1.0, vocal: 0.0, mix: None }
    }

    fn chase(per_beat: f32, bounce: bool) -> Layer {
        Layer { effect: Effect::Chase { per_beat, bounce, color: [1.0; 3] }, fixtures: vec![0, 1, 2], amount: 1.0 }
    }

    fn lit(show: &Show, beat: f64) -> Vec<bool> {
        show.looks(3, &music(beat, Section::Verse)).iter().map(|l| l.dimmer > 0.5).collect()
    }

    #[test]
    fn a_chase_steps_with_the_beat_and_bounces() {
        let show = Show { layers: vec![chase(1.0, true)], master: 1.0, ..Show::default() };
        let order: Vec<usize> = (0..5).map(|b| lit(&show, b as f64 + 0.5).iter().position(|&x| x).unwrap()).collect();
        assert_eq!(order, [0, 1, 2, 1, 0]);
    }

    #[test]
    fn blackout_and_manual_looks_win() {
        let mut show = Show { layers: vec![chase(1.0, false)], master: 1.0, ..Show::default() };
        show.manual = vec![None, None, Some(Look { dimmer: 1.0, ..Look::default() })];
        assert_eq!(lit(&show, 0.0), [true, false, true]);
        show.blackout = true;
        assert_eq!(lit(&show, 0.0), [false, false, false]);
    }

    #[test]
    fn a_drop_moves_heads_and_strobes() {
        let mut p = Patch::default();
        p.add(crate::patch::tests::rgbw_par(), 0, 0, "Par".into());
        let layers = auto(&p, &music(0.0, Section::Drop));
        assert!(layers.iter().any(|l| matches!(l.effect, Effect::Strobe { .. })));
        let show = Show { layers, master: 1.0, ..Show::default() };
        let l = show.looks(1, &music(0.0, Section::Drop));
        assert!(l[0].dimmer > 0.9);
    }

    #[test]
    fn hues_turn_round() {
        assert_eq!(hue(0.0), [1.0, 0.0, 0.0]);
        assert_eq!(hue(0.5), [0.0, 1.0, 1.0]);
    }
}
