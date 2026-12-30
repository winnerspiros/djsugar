//! The patch: which fixture sits at which universe and address, in which groups, and
//! how a fixture's wanted look turns into its channel values.

use crate::fixture::{Definition, Function, Mode};
use crate::{Frame, SLOTS};
use std::collections::BTreeMap;
use std::sync::Arc;

/// What a fixture should show, independent of its channel layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    /// 0..=1.
    pub dimmer: f32,
    /// Linear RGB, each 0..=1.
    pub color: [f32; 3],
    /// Pan and tilt across the fixture's travel, -1..=1 with 0 at the middle.
    pub pan: f32,
    pub tilt: f32,
    /// 0 for a steady beam, else strobe rate 0..=1 (slow to fast).
    pub strobe: f32,
    pub zoom: f32,
    /// A gobo slot, 0 for open.
    pub gobo: u8,
    pub fog: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self { dimmer: 0.0, color: [1.0; 3], pan: 0.0, tilt: 0.0, strobe: 0.0, zoom: 0.5, gobo: 0, fog: 0.0 }
    }
}

#[derive(Debug, Clone)]
pub struct Fixture {
    pub name: String,
    pub definition: Arc<Definition>,
    pub mode: usize,
    /// Zero-based universe and one-based start address.
    pub universe: u16,
    pub address: u16,
    pub groups: Vec<String>,
    /// Where it hangs, in metres, for the 3D view and spatial effects.
    pub position: [f32; 3],
    pub invert_pan: bool,
    pub invert_tilt: bool,
    /// Its turn, size and model on the stage.
    pub pose: crate::place::Pose,
}

impl Fixture {
    pub fn mode(&self) -> &Mode {
        &self.definition.modes[self.mode.min(self.definition.modes.len() - 1)]
    }

    pub fn footprint(&self) -> u16 {
        self.mode().channels.len() as u16
    }

    fn span(&self) -> (u32, u32) {
        let start = u32::from(self.universe) * SLOTS as u32 + u32::from(self.address);
        (start, start + u32::from(self.footprint()))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Patch {
    pub fixtures: Vec<Fixture>,
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn word(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0).round() as u16
}

fn nearest_color(ranges: &[crate::fixture::Range], want: [f32; 3]) -> Option<u8> {
    let dist = |c: [f32; 3]| (0..3).map(|i| (c[i] - want[i]).powi(2)).sum::<f32>();
    ranges
        .iter()
        .filter_map(|r| Some((dist(r.color?), r)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, r)| r.from + (r.to - r.from) / 2)
}

/// The channel values of one mode for a look, in mode order.
pub fn values(mode: &Mode, look: &Look, invert_pan: bool, invert_tilt: bool) -> Vec<u8> {
    let has = |f: Function| mode.find(f).is_some();
    let rgb = has(Function::Red) && has(Function::Green) && has(Function::Blue);
    let mixer = has(Function::Dimmer);
    let level = if mixer { 1.0 } else { look.dimmer };
    let [r, g, b] = look.color.map(|c| c * level);
    let white = if has(Function::White) && rgb { r.min(g).min(b) } else { 0.0 };
    let amber = if has(Function::Amber) && rgb { (r - b).min(g * 2.0).max(0.0) * 0.5 } else { 0.0 };
    let pan = if invert_pan { -look.pan } else { look.pan } * 0.5 + 0.5;
    let tilt = if invert_tilt { -look.tilt } else { look.tilt } * 0.5 + 0.5;
    let mut out: Vec<u8> = mode.channels.iter().map(|c| c.default).collect();
    for (i, c) in mode.channels.iter().enumerate() {
        let fine = c.fine_of.is_some();
        let set16 = |v: f32| {
            let w = word(v);
            if fine { w as u8 } else { (w >> 8) as u8 }
        };
        out[i] = match c.function {
            Function::Dimmer => set16(look.dimmer),
            Function::Red => byte(r - white),
            Function::Green => byte(g - white),
            Function::Blue => byte(b - white),
            Function::White if rgb => byte(white),
            Function::White => byte(level * look.color.iter().sum::<f32>() / 3.0),
            Function::Amber => byte(amber),
            Function::Cyan => byte(1.0 - look.color[0]),
            Function::Magenta => byte(1.0 - look.color[1]),
            Function::Yellow => byte(1.0 - look.color[2]),
            Function::ColorWheel if !rgb && !fine => nearest_color(&c.ranges, look.color).unwrap_or(c.default),
            Function::Pan => set16(pan),
            Function::Tilt => set16(tilt),
            Function::Zoom | Function::Focus => set16(look.zoom),
            Function::Fog => byte(look.fog),
            Function::Gobo if !fine => {
                let slots: Vec<_> = c.ranges.iter().filter(|r| r.function == Function::Gobo).collect();
                slots.get(usize::from(look.gobo)).map_or(c.default, |r| r.from)
            }
            Function::Strobe | Function::Shutter if !fine => shutter(c, look.strobe),
            _ => out[i],
        };
    }
    out
}

pub(crate) fn shutter(c: &crate::fixture::Channel, strobe: f32) -> u8 {
    if strobe > 0.0
        && let Some(r) = c.ranges.iter().find(|r| r.function == Function::Strobe)
    {
        return r.from + ((f32::from(r.to - r.from)) * strobe.clamp(0.0, 1.0)) as u8;
    }
    let open = c.ranges.iter().find(|r| {
        let l = r.label.to_ascii_lowercase();
        l.contains("open") || l.contains("on")
    });
    match (open, c.function) {
        (Some(r), _) => r.from,
        (None, Function::Strobe) => 0,
        (None, _) => 255,
    }
}

impl Patch {
    /// The first free address in `universe` with room for `channels`, else the next universe's.
    pub fn free_address(&self, mut universe: u16, channels: u16) -> (u16, u16) {
        let channels = channels.min(SLOTS as u16);
        loop {
            let mut used: Vec<(u16, u16)> = self
                .fixtures
                .iter()
                .filter(|f| f.universe == universe)
                .map(|f| (f.address, f.address + f.footprint()))
                .collect();
            used.sort_unstable();
            let mut at = 1;
            for (s, e) in used {
                if at + channels <= s {
                    break;
                }
                at = at.max(e);
            }
            if usize::from(at + channels) <= SLOTS + 1 {
                return (universe, at);
            }
            universe += 1;
        }
    }

    /// Patches a fixture at the next free address and returns its index.
    pub fn add(&mut self, definition: Arc<Definition>, mode: usize, universe: u16, name: String) -> usize {
        let mut f = Fixture {
            name,
            definition,
            mode,
            universe,
            address: 1,
            groups: Vec::new(),
            position: [0.0; 3],
            invert_pan: false,
            invert_tilt: false,
            pose: crate::place::Pose::default(),
        };
        (f.universe, f.address) = self.free_address(universe, f.footprint());
        self.fixtures.push(f);
        self.fixtures.len() - 1
    }

    /// Pairs of fixtures whose channels overlap.
    pub fn clashes(&self) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for (i, a) in self.fixtures.iter().enumerate() {
            for (j, b) in self.fixtures.iter().enumerate().skip(i + 1) {
                let (a0, a1) = a.span();
                let (b0, b1) = b.span();
                if a0 < b1 && b0 < a1 {
                    out.push((i, j));
                }
            }
        }
        out
    }

    pub fn group(&self, name: &str) -> Vec<usize> {
        (0..self.fixtures.len()).filter(|&i| self.fixtures[i].groups.iter().any(|g| g == name)).collect()
    }

    /// Every group name in patch order.
    pub fn groups(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for g in self.fixtures.iter().flat_map(|f| &f.groups) {
            if !out.contains(g) {
                out.push(g.clone());
            }
        }
        out
    }

    /// Universes of channel values for one look per fixture.
    pub fn render(&self, looks: &[Look]) -> BTreeMap<u16, Frame> {
        let mut frames: BTreeMap<u16, Frame> = BTreeMap::new();
        for (f, look) in self.fixtures.iter().zip(looks) {
            let v = values(f.mode(), look, f.invert_pan, f.invert_tilt);
            let frame = frames.entry(f.universe).or_insert([0; SLOTS]);
            let start = usize::from(f.address.max(1)) - 1;
            let n = v.len().min(SLOTS.saturating_sub(start));
            frame[start..start + n].copy_from_slice(&v[..n]);
        }
        frames
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fixture::{Channel, Kind, Range};

    fn ch(name: &str, function: Function, fine_of: Option<usize>, ranges: Vec<Range>) -> Channel {
        Channel { name: name.into(), function, fine_of, default: 0, ranges }
    }

    pub(crate) fn rgbw_par() -> Arc<Definition> {
        let mode = Mode {
            name: "6ch".into(),
            channels: vec![
                ch("Dimmer", Function::Dimmer, None, vec![]),
                ch("Red", Function::Red, None, vec![]),
                ch("Green", Function::Green, None, vec![]),
                ch("Blue", Function::Blue, None, vec![]),
                ch("White", Function::White, None, vec![]),
                ch(
                    "Strobe",
                    Function::Strobe,
                    None,
                    vec![
                        Range { from: 0, to: 9, function: Function::Shutter, label: "Open".into(), color: None },
                        Range { from: 10, to: 255, function: Function::Strobe, label: "Strobe".into(), color: None },
                    ],
                ),
            ],
        };
        Arc::new(Definition {
            manufacturer: "Generic".into(),
            name: "RGBW Par".into(),
            kind: Kind::Par,
            pan_degrees: None,
            tilt_degrees: None,
            modes: vec![mode],
        })
    }

    fn head() -> Arc<Definition> {
        let mode = Mode {
            name: "16bit".into(),
            channels: vec![
                ch("Pan", Function::Pan, None, vec![]),
                ch("Pan fine", Function::Pan, Some(0), vec![]),
                ch("Tilt", Function::Tilt, None, vec![]),
            ],
        };
        Arc::new(Definition {
            manufacturer: "Generic".into(),
            name: "Head".into(),
            kind: Kind::MovingHead,
            pan_degrees: Some(540.0),
            tilt_degrees: Some(270.0),
            modes: vec![mode],
        })
    }

    #[test]
    fn fixtures_are_given_free_addresses_and_clashes_are_found() {
        let mut p = Patch::default();
        let a = p.add(rgbw_par(), 0, 0, "A".into());
        let b = p.add(rgbw_par(), 0, 0, "B".into());
        assert_eq!(p.fixtures[a].address, 1);
        assert_eq!(p.fixtures[b].address, 7);
        assert!(p.clashes().is_empty());
        p.fixtures[b].address = 4;
        assert_eq!(p.clashes(), vec![(0, 1)]);
        p.fixtures[b].address = 510;
        let c = p.add(rgbw_par(), 0, 0, "C".into());
        assert_eq!(p.fixtures[c].address, 7);
        let d = p.add(head(), 0, 0, "D".into());
        assert_eq!((p.fixtures[d].universe, p.fixtures[d].address), (0, 13));
    }

    #[test]
    fn a_look_becomes_channel_values() {
        let mut p = Patch::default();
        p.add(rgbw_par(), 0, 0, "A".into());
        p.add(head(), 0, 0, "B".into());
        let par = Look { dimmer: 1.0, color: [1.0, 0.5, 0.5], strobe: 0.5, ..Look::default() };
        let mover = Look { pan: 0.5, tilt: -1.0, ..Look::default() };
        let f = &p.render(&[par, mover])[&0];
        assert_eq!(&f[..6], &[255, 128, 0, 0, 128, 132]);
        assert_eq!(&f[6..9], &[0xbf, 0xff, 0]);
        let still = Look { dimmer: 1.0, ..Look::default() };
        assert_eq!(values(p.fixtures[0].mode(), &still, false, false)[5], 0);
    }
}
