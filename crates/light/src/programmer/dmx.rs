//! Attribute levels into DMX: each fixture's channels in mode order, 16-bit where the mode has fine
//! channels, colours mixed for its emitters, then laid into universes at its address.

use std::collections::BTreeMap;

use super::color::{self, Emitters};
use super::{Attribute, Values};
use crate::fixture::{Function, Mode};
use crate::patch::{Patch, shutter};
use crate::{Frame, SLOTS};

fn word(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0).round() as u16
}

fn slot(ranges: &[crate::fixture::Range], want: Function, index: f32, default: u8) -> u8 {
    let pick: Vec<_> = ranges.iter().filter(|r| r.function == want).collect();
    let pick = if pick.is_empty() { ranges.iter().collect() } else { pick };
    let i = index.max(0.0).round() as usize;
    match pick.get(i) {
        Some(r) => r.from,
        None if pick.is_empty() && i > 0 => 255,
        None => default,
    }
}

/// Channel values of one mode; attributes left out keep the channel's default, dimmer 0.
pub fn channels(mode: &Mode, v: &Values, invert_pan: bool, invert_tilt: bool) -> Vec<u8> {
    let has = |f: Function| mode.find(f).is_some();
    let get = |a: Attribute| v.get(&a).copied();
    let e = Emitters {
        rgb: has(Function::Red) && has(Function::Green) && has(Function::Blue),
        white: has(Function::White),
        amber: has(Function::Amber),
        uv: has(Function::Uv),
        cmy: has(Function::Cyan) || has(Function::Magenta) || has(Function::Yellow),
    };
    let dim = get(Attribute::Dimmer).unwrap_or(0.0).clamp(0.0, 1.0);
    let scale = if has(Function::Dimmer) { 1.0 } else { dim };
    let rgb = [Attribute::Red, Attribute::Green, Attribute::Blue].map(|a| get(a).unwrap_or(1.0));
    let m = color::mix(e, rgb, get(Attribute::White), get(Attribute::Amber), get(Attribute::Uv).unwrap_or(0.0));
    let flip = |x: f32, inv: bool| if inv { 1.0 - x } else { x };
    let mut out: Vec<u8> = mode.channels.iter().map(|c| c.default).collect();
    for (i, c) in mode.channels.iter().enumerate() {
        let fine = c.fine_of.is_some();
        let wide = |x: f32| {
            let w = word(x);
            if fine { w as u8 } else { (w >> 8) as u8 }
        };
        let lit = |x: f32| wide(x * scale);
        let level = |a: Attribute| get(a).map(wide);
        out[i] = match c.function {
            Function::Dimmer => Some(wide(dim)),
            Function::Red => Some(lit(m.red)),
            Function::Green => Some(lit(m.green)),
            Function::Blue => Some(lit(m.blue)),
            Function::White => Some(lit(m.white)),
            Function::Amber => Some(lit(m.amber)),
            Function::Uv => Some(lit(m.uv)),
            Function::Cyan => Some(wide(m.cyan)),
            Function::Magenta => Some(wide(m.magenta)),
            Function::Yellow => Some(wide(m.yellow)),
            Function::ColorWheel if !fine && !e.rgb && !e.cmy => color::wheel(&c.ranges, rgb),
            Function::Pan => get(Attribute::Pan).map(|x| wide(flip(x, invert_pan))),
            Function::Tilt => get(Attribute::Tilt).map(|x| wide(flip(x, invert_tilt))),
            Function::Zoom => level(Attribute::Zoom),
            Function::Focus => level(Attribute::Focus),
            Function::Iris => level(Attribute::Iris),
            Function::Frost => level(Attribute::Frost),
            Function::GoboRotation => level(Attribute::GoboRotation),
            Function::Gobo if !fine => get(Attribute::Gobo).map(|x| slot(&c.ranges, Function::Gobo, x, c.default)),
            Function::Prism if !fine => get(Attribute::Prism).map(|x| slot(&c.ranges, Function::Prism, x, c.default)),
            Function::Control if !fine => {
                get(Attribute::Control).map(|x| slot(&c.ranges, Function::Control, x, c.default))
            }
            Function::Strobe | Function::Shutter if !fine => Some(shutter(c, get(Attribute::Strobe).unwrap_or(0.0))),
            _ => None,
        }
        .unwrap_or(out[i]);
    }
    out
}

/// Universes for the levels of each patched fixture; fixtures with no levels stay dark.
pub fn render(patch: &Patch, levels: &BTreeMap<usize, Values>) -> BTreeMap<u16, Frame> {
    let empty = Values::new();
    let mut frames: BTreeMap<u16, Frame> = BTreeMap::new();
    for (i, f) in patch.fixtures.iter().enumerate() {
        let v = channels(f.mode(), levels.get(&i).unwrap_or(&empty), f.invert_pan, f.invert_tilt);
        let frame = frames.entry(f.universe).or_insert([0; SLOTS]);
        let start = usize::from(f.address.max(1)) - 1;
        let n = v.len().min(SLOTS.saturating_sub(start));
        frame[start..start + n].copy_from_slice(&v[..n]);
    }
    frames
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::fixture::{Channel, Definition, Kind, Range};
    use crate::patch::tests::rgbw_par;

    fn ch(function: Function, fine_of: Option<usize>, ranges: Vec<Range>) -> Channel {
        Channel { name: format!("{function:?}"), function, fine_of, default: 0, ranges }
    }

    fn range(from: u8, function: Function, label: &str) -> Range {
        Range { from, to: from + 9, function, label: label.into(), color: crate::fixture::named_color(label) }
    }

    fn spot() -> Arc<Definition> {
        let mode = Mode {
            name: "pro".into(),
            channels: vec![
                ch(Function::Pan, None, vec![]),
                ch(Function::Pan, Some(0), vec![]),
                ch(Function::Tilt, None, vec![]),
                ch(Function::Tilt, Some(2), vec![]),
                ch(Function::Dimmer, None, vec![]),
                ch(
                    Function::ColorWheel,
                    None,
                    vec![range(0, Function::ColorWheel, "white"), range(10, Function::ColorWheel, "red")],
                ),
                ch(Function::Gobo, None, vec![range(0, Function::Gobo, "open"), range(20, Function::Gobo, "dots")]),
                ch(Function::Prism, None, vec![]),
                ch(Function::Iris, None, vec![]),
                ch(Function::Zoom, None, vec![]),
                ch(Function::Zoom, Some(9), vec![]),
            ],
        };
        Arc::new(Definition {
            manufacturer: "Generic".into(),
            name: "Spot".into(),
            kind: Kind::MovingHead,
            pan_degrees: Some(540.0),
            tilt_degrees: Some(270.0),
            modes: vec![mode],
        })
    }

    #[test]
    fn a_spot_gets_fine_position_wheel_colour_and_slots() {
        let mut p = Patch::default();
        p.add(spot(), 0, 0, "S".into());
        p.fixtures[0].invert_tilt = true;
        let v: Values = [
            (Attribute::Pan, 0.5),
            (Attribute::Tilt, 0.25),
            (Attribute::Dimmer, 1.0),
            (Attribute::Red, 1.0),
            (Attribute::Green, 0.1),
            (Attribute::Blue, 0.0),
            (Attribute::Gobo, 1.0),
            (Attribute::Prism, 1.0),
            (Attribute::Zoom, 0.5),
        ]
        .into();
        let f = &render(&p, &[(0, v)].into())[&0];
        assert_eq!(&f[..11], &[0x80, 0x00, 0xbf, 0xff, 255, 14, 20, 255, 0, 0x80, 0x00]);
    }

    #[test]
    fn rgbw_without_levels_is_dark_and_scales_by_its_dimmer_channel() {
        let mut p = Patch::default();
        p.add(rgbw_par(), 0, 0, "A".into());
        p.add(rgbw_par(), 0, 0, "B".into());
        let v: Values =
            [(Attribute::Dimmer, 0.5), (Attribute::Red, 1.0), (Attribute::Green, 0.5), (Attribute::Blue, 0.5)].into();
        let f = &render(&p, &[(1, v)].into())[&0];
        assert_eq!(&f[..12], &[0, 0, 0, 0, 255, 0, 128, 128, 0, 0, 128, 0]);
    }

    #[test]
    fn fixtures_without_a_dimmer_dim_their_emitters() {
        let mode = Mode {
            name: "3ch".into(),
            channels: vec![
                ch(Function::Red, None, vec![]),
                ch(Function::Green, None, vec![]),
                ch(Function::Blue, None, vec![]),
            ],
        };
        let v: Values = [(Attribute::Dimmer, 0.5), (Attribute::Blue, 0.0)].into();
        assert_eq!(channels(&mode, &v, false, false), vec![128, 128, 0]);
    }

    #[test]
    fn a_control_channel_rests_until_a_macro_is_picked() {
        let mode = Mode {
            name: "2ch".into(),
            channels: vec![
                ch(Function::Dimmer, None, vec![]),
                ch(
                    Function::Control,
                    None,
                    vec![range(0, Function::Control, "no function"), range(200, Function::Control, "reset")],
                ),
            ],
        };
        assert_eq!(channels(&mode, &Values::new(), false, false), vec![0, 0]);
        let v: Values = [(Attribute::Control, 1.0)].into();
        assert_eq!(channels(&mode, &v, false, false), vec![0, 200]);
    }
}
