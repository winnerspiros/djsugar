//! How an instrument's knobs are laid out and shown: sections, the names of choices, values with their units.
//! The newer instruments keep pitches, times and rates in units the ear hears as even steps, so a knob, a
//! controller and an automation line all move them alike; the text shows Hz and ms.

use crate::dsp::key_to_hz;
use crate::param::{Desc, desc};

/// How a knob's value reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shown {
    Plain,
    /// Whole numbers.
    Whole,
    /// One of these, by its place.
    Choice(&'static [&'static str]),
    /// 0 to 1 (or -1 to 1) as a share of a hundred.
    Percent,
    /// Left to right, -1 to 1.
    Pan,
    /// A key, shown as the frequency it sounds.
    Pitch,
    /// A key by its name; none at 0.
    Key,
    /// 0 to 1 for no time to ten seconds, see [`seconds`].
    Time,
    /// Octaves above one a second, shown in Hz.
    Rate,
    Hz,
    /// -1 to 1 for a little to a lot below or above, see [`offset`].
    Offset,
    Milliseconds,
    /// Milliseconds from one string to the next, up or down across them.
    Strum,
    Decibels,
    Cents,
    Semitones,
    /// Semitones with cents after the point.
    Fine,
    Octaves,
    /// A key by its name, C4 the middle one.
    Key,
    /// 0 to 1 for a whole turn, in degrees.
    Turn,
    Times,
}

/// The seconds a [`Shown::Time`] knob stands for.
pub fn seconds(t: f32) -> f32 {
    10.0 * t * t * t
}

/// The Hz a [`Shown::Offset`] knob stands for: finely near none, 5 kHz at its ends.
pub fn offset(t: f32) -> f32 {
    5000.0 * t * t * t
}

/// A knob and how it reads.
#[derive(Clone, Copy, Debug)]
pub struct Knob {
    pub desc: Desc,
    pub shown: Shown,
}

pub const fn knob(name: &'static str, min: f32, max: f32, default: f32, shown: Shown) -> Knob {
    Knob { desc: desc(name, min, max, default), shown }
}

/// A knob that steps through `list`.
pub const fn choice(name: &'static str, list: &'static [&'static str], default: usize) -> Knob {
    knob(name, 0.0, (list.len() - 1) as f32, default as f32, Shown::Choice(list))
}

/// Knobs that belong together: `count` of them from `first`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Group {
    pub name: &'static str,
    pub first: usize,
    pub count: usize,
}

/// The knobs' names and ranges alone.
pub const fn descs<const N: usize>(knobs: &[Knob; N]) -> [Desc; N] {
    let mut out = [knobs[0].desc; N];
    let mut i = 0;
    while i < N {
        out[i] = knobs[i].desc;
        i += 1;
    }
    out
}

/// Sections one after the other, by their names and sizes.
pub const fn groups<const N: usize>(sizes: [(&'static str, usize); N]) -> [Group; N] {
    let mut out = [Group { name: "", first: 0, count: 0 }; N];
    let (mut i, mut at) = (0, 0);
    while i < N {
        out[i] = Group { name: sizes[i].0, first: at, count: sizes[i].1 };
        at += sizes[i].1;
        i += 1;
    }
    out
}

/// A number with as many decimals as three figures take.
fn figures(v: f32) -> String {
    match v.abs() {
        a if a >= 99.95 => format!("{v:.0}"),
        a if a >= 9.995 => format!("{v:.1}"),
        _ => format!("{v:.2}"),
    }
}

fn hz(v: f32) -> String {
    if v >= 999.5 { format!("{} kHz", figures(v / 1000.0)) } else { format!("{} Hz", figures(v)) }
}

fn ms(v: f32) -> String {
    if v >= 999.5 { format!("{} s", figures(v / 1000.0)) } else { format!("{} ms", figures(v)) }
}

impl Shown {
    pub fn text(self, v: f32) -> String {
        match self {
            Shown::Plain => figures(v),
            Shown::Whole => format!("{v:.0}"),
            Shown::Choice(list) => list.get(v.round().max(0.0) as usize).copied().unwrap_or("").to_owned(),
            Shown::Percent => format!("{:.0}%", v * 100.0),
            Shown::Pan => match (v * 100.0).round() as i32 {
                0 => "Centre".to_owned(),
                p if p < 0 => format!("{} left", -p),
                p => format!("{p} right"),
            },
            Shown::Pitch => hz(key_to_hz(v)),
            Shown::Key if v < 0.5 => "None".to_owned(),
            Shown::Key => {
                let names = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
                let key = v.round() as usize;
                format!("{}{}", names[key % 12], key as i32 / 12 - 1)
            }
            Shown::Time => ms(seconds(v) * 1000.0),
            Shown::Rate => hz(v.exp2()),
            Shown::Hz => hz(v),
            Shown::Offset => format!("{}{}", if v < 0.0 { "-" } else { "+" }, hz(offset(v.abs()))),
            Shown::Milliseconds => ms(v),
            Shown::Strum if v.abs() < 0.5 => "All at once".to_owned(),
            Shown::Strum => format!("{:.0} ms {}", v.abs(), if v < 0.0 { "down" } else { "up" }),
            Shown::Decibels if v <= -60.0 => "Off".to_owned(),
            Shown::Decibels => format!("{v:+.1} dB"),
            Shown::Cents => format!("{v:+.0} cents"),
            Shown::Semitones => format!("{v:+.0} semitones"),
            Shown::Fine => format!("{v:+.2} semitones"),
            Shown::Octaves => format!("{v:+.1} octaves"),
            Shown::Key => {
                let k = v.round().clamp(0.0, 127.0) as usize;
                let names = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
                format!("{}{}", names[k % 12], k as i32 / 12 - 1)
            }
            Shown::Turn => format!("{:.0} degrees", v * 360.0),
            Shown::Times => format!("x{}", figures(v)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_read_in_their_units() {
        assert_eq!(Shown::Pitch.text(69.0), "440 Hz");
        assert_eq!(Shown::Pitch.text(117.0), "7.04 kHz");
        assert_eq!(Shown::Time.text(0.1), "10.0 ms");
        assert_eq!(Shown::Time.text(1.0), "10.0 s");
        assert_eq!(Shown::Rate.text(1.0), "2.00 Hz");
        assert_eq!(Shown::Offset.text(-0.1), "-5.00 Hz");
        assert_eq!(Shown::Offset.text(1.0), "+5.00 kHz");
        assert_eq!(Shown::Pan.text(-0.25), "25 left");
        assert_eq!(Shown::Choice(&["A", "B"]).text(1.0), "B");
        assert_eq!(Shown::Decibels.text(-60.0), "Off");
        assert_eq!((Shown::Key.text(60.0), Shown::Key.text(61.0)), ("C4".into(), "C#4".into()));
        assert_eq!((Shown::Key.text(60.0), Shown::Key.text(0.0)), ("C4".into(), "None".into()));
        assert_eq!((Shown::Strum.text(-12.0), Shown::Strum.text(0.0)), ("12 ms down".into(), "All at once".into()));
        assert_eq!(groups([("a", 3), ("b", 2)])[1], Group { name: "b", first: 3, count: 2 });
    }
}
