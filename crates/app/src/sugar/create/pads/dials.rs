//! The knobs of a pad and its layers: what each is called, how far it goes, how it reads and what it turns.

use djsugar_studio::instrument::region::{Pass, Tone};

use crate::create::pads::Pad;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dial {
    Level,
    Pan,
    Pitch,
    Tone,
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
    /// How much a soft touch turns the pad down.
    Touch,
    Speed,
    Cutoff,
    Resonance,
    /// The pad's movement: how it comes and goes, and how far it takes the pitch and the filter.
    Rise,
    Fall,
    ToPitch,
    ToFilter,
    Rate,
    WavePitch,
    WaveFilter,
    WaveLevel,
    LayerLevel,
    LayerPitch,
    LayerPan,
    /// The softest touch the layer answers to.
    From,
}

pub const PAD: [Dial; 7] = [Dial::Level, Dial::Pan, Dial::Pitch, Dial::Speed, Dial::Attack, Dial::Release, Dial::Tone];
pub const LAYER: [Dial; 4] = [Dial::LayerLevel, Dial::LayerPitch, Dial::LayerPan, Dial::From];
pub const LEVEL: [Dial; 6] = [Dial::Attack, Dial::Hold, Dial::Decay, Dial::Sustain, Dial::Release, Dial::Touch];
pub const FILTER: [Dial; 2] = [Dial::Cutoff, Dial::Resonance];
pub const MOVE: [Dial; 8] = [
    Dial::Rise,
    Dial::Fall,
    Dial::ToPitch,
    Dial::ToFilter,
    Dial::Rate,
    Dial::WavePitch,
    Dial::WaveFilter,
    Dial::WaveLevel,
];

/// How a dial's way round is laid out: evenly, with its low end spread, or by ratio.
#[derive(Clone, Copy, PartialEq)]
enum Law {
    Even,
    Low,
    Ratio,
}

/// A dial's name, its least and most, how it is laid out, and where it starts.
type Spec = (&'static str, f32, f32, Law, f32);

fn spec(d: Dial) -> Spec {
    use Law::{Even, Low, Ratio};
    match d {
        Dial::Level | Dial::LayerLevel => ("Level", -36.0, 12.0, Even, 0.0),
        Dial::Pan | Dial::LayerPan => ("Pan", -1.0, 1.0, Even, 0.0),
        Dial::Pitch | Dial::LayerPitch => ("Pitch", -24.0, 24.0, Even, 0.0),
        Dial::Tone => ("Tone", -1.0, 1.0, Even, 0.0),
        Dial::Attack => ("Attack", 0.0, 1000.0, Low, 0.0),
        Dial::Hold => ("Hold", 0.0, 1000.0, Low, 0.0),
        Dial::Decay => ("Decay", 0.0, 5000.0, Low, 0.0),
        Dial::Sustain => ("Sustain", 0.0, 1.0, Even, 0.0),
        Dial::Release => ("Release", 1.0, 3000.0, Low, 60.0),
        Dial::Touch => ("Touch", 0.0, 1.0, Even, 1.0),
        Dial::Speed => ("Speed", 0.25, 4.0, Ratio, 1.0),
        Dial::Cutoff => ("Cutoff", 20.0, 20_000.0, Ratio, OPEN.cutoff),
        Dial::Resonance => ("Resonance", 0.0, 1.0, Even, OPEN.resonance),
        Dial::Rise => ("Rise", 0.0, 1000.0, Low, 0.0),
        Dial::Fall => ("Fall", 1.0, 5000.0, Low, 100.0),
        Dial::ToPitch => ("To pitch", -48.0, 48.0, Even, 0.0),
        Dial::ToFilter => ("To filter", -96.0, 96.0, Even, 0.0),
        Dial::Rate => ("LFO rate", 0.05, 20.0, Ratio, 5.0),
        Dial::WavePitch => ("Vibrato", 0.0, 12.0, Even, 0.0),
        Dial::WaveFilter => ("Wobble", 0.0, 48.0, Even, 0.0),
        Dial::WaveLevel => ("Tremolo", 0.0, 1.0, Even, 0.0),
        Dial::From => ("From touch", 1.0, 127.0, Even, 1.0),
    }
}

/// What a filter set by hand starts from.
pub const OPEN: Tone = Tone { pass: Pass::Low, cutoff: 20_000.0, resonance: 0.2 };

pub fn name(d: Dial) -> &'static str {
    spec(d).0
}

/// Where dial `d` of `pad` starts: a cutoff where its filter takes nothing away, or least.
pub fn start(d: Dial, pad: &Pad) -> f32 {
    match pad.heard_tone().map(|t| t.pass) {
        Some(Pass::High) if d == Dial::Cutoff => 20.0,
        Some(Pass::Band | Pass::Notch) if d == Dial::Cutoff => 1000.0,
        _ => spec(d).4,
    }
}

/// How far round a dial at `v` is.
pub fn unit(d: Dial, v: f32) -> f32 {
    let (_, lo, hi, law, _) = spec(d);
    match law {
        Law::Even => (v - lo) / (hi - lo),
        Law::Low => ((v - lo) / (hi - lo)).max(0.0).cbrt(),
        Law::Ratio => (v.max(lo) / lo).ln() / (hi / lo).ln(),
    }
    .clamp(0.0, 1.0)
}

/// Where a dial's light starts from: its middle when it goes both ways.
pub fn lit_from(d: Dial) -> f32 {
    let (_, lo, ..) = spec(d);
    if lo < 0.0 {
        unit(d, 0.0)
    } else if d == Dial::Speed {
        unit(d, 1.0)
    } else {
        0.0
    }
}

/// The value a place `u` on a dial gives: whole semitones and the like, unless turned finely.
pub fn value(d: Dial, u: f32, fine: bool) -> f32 {
    let (_, lo, hi, law, _) = spec(d);
    let u = u.clamp(0.0, 1.0);
    let v = match law {
        Law::Even => lo + (hi - lo) * u,
        Law::Low => lo + (hi - lo) * u.powi(3),
        Law::Ratio => lo * (hi / lo).powf(u),
    };
    let to = |by: f32| (v / by).round() * by;
    match d {
        Dial::From => v.round(),
        Dial::Pitch | Dial::LayerPitch | Dial::ToPitch | Dial::ToFilter if fine => to(0.01),
        Dial::Pitch | Dial::LayerPitch | Dial::ToPitch | Dial::ToFilter => v.round(),
        Dial::Pan | Dial::LayerPan | Dial::Tone if v.abs() < 0.03 => 0.0,
        Dial::Speed if (v - 1.0).abs() < 0.03 && !fine => 1.0,
        Dial::Speed => to(0.01),
        Dial::Level | Dial::LayerLevel | Dial::WavePitch => to(0.1),
        _ => v,
    }
}

pub fn said(d: Dial, v: f32) -> String {
    let semis = |v: f32| if v.fract().abs() < 0.005 { format!("{v:+.0}") } else { format!("{v:+.2}") };
    match d {
        Dial::Level | Dial::LayerLevel => format!("{v:+.1} dB"),
        Dial::Pan | Dial::LayerPan if v == 0.0 => "Middle".into(),
        Dial::Pan | Dial::LayerPan => format!("{} {:.0}", if v < 0.0 { "L" } else { "R" }, v.abs() * 100.0),
        Dial::Pitch | Dial::LayerPitch | Dial::ToPitch | Dial::ToFilter => semis(v),
        Dial::Decay if v < 1.0 => "Whole".into(),
        Dial::Attack | Dial::Hold | Dial::Decay | Dial::Release | Dial::Rise | Dial::Fall if v >= 1000.0 => {
            format!("{:.1} s", v / 1000.0)
        }
        Dial::Attack | Dial::Hold | Dial::Decay | Dial::Release | Dial::Rise | Dial::Fall => format!("{v:.0} ms"),
        Dial::Tone if v == 0.0 => "Open".into(),
        Dial::Tone => format!("{} {:.0}", if v < 0.0 { "Dark" } else { "Thin" }, v.abs() * 100.0),
        Dial::Cutoff if v >= 1000.0 => format!("{:.1} kHz", v / 1000.0),
        Dial::Cutoff => format!("{v:.0} Hz"),
        Dial::Rate => format!("{v:.1} Hz"),
        Dial::Speed | Dial::Sustain | Dial::Touch | Dial::Resonance | Dial::WaveLevel => format!("{:.0}%", v * 100.0),
        Dial::WavePitch => format!("{v:.1}"),
        Dial::WaveFilter | Dial::From => format!("{v:.0}"),
    }
}

/// What dial `d` of `pad` and its `layer` stands at, put to `to` first when that is given.
pub fn turn(pad: &mut Pad, layer: usize, d: Dial, to: Option<f32>) -> f32 {
    let slot = match d {
        Dial::Tone => {
            if let Some(v) = to {
                (pad.tone, pad.filter) = (v, None);
            }
            return tone(pad);
        }
        Dial::Cutoff | Dial::Resonance => {
            let mut t = pad.heard_tone().unwrap_or(OPEN);
            if let Some(v) = to {
                *(if d == Dial::Cutoff { &mut t.cutoff } else { &mut t.resonance }) = v;
                pad.filter = Some(t);
            }
            return if d == Dial::Cutoff { t.cutoff } else { t.resonance };
        }
        Dial::From => {
            if let Some(v) = to {
                pad.touch_from(layer, v as u8);
            }
            return pad.layers.get(layer).map_or(1.0, |l| f32::from(l.from));
        }
        Dial::LayerLevel | Dial::LayerPitch | Dial::LayerPan => {
            let Some(l) = pad.layers.get_mut(layer) else { return 0.0 };
            match d {
                Dial::LayerLevel => &mut l.gain,
                Dial::LayerPitch => &mut l.semis,
                _ => &mut l.pan,
            }
        }
        Dial::Level => &mut pad.gain,
        Dial::Pan => &mut pad.pan,
        Dial::Pitch => &mut pad.semis,
        Dial::Attack => &mut pad.attack,
        Dial::Hold => &mut pad.hold,
        Dial::Decay => &mut pad.decay,
        Dial::Sustain => &mut pad.sustain,
        Dial::Release => &mut pad.release,
        Dial::Touch => &mut pad.touch,
        Dial::Speed => &mut pad.speed,
        Dial::Rise => &mut pad.motion.envelope.attack,
        Dial::Fall => &mut pad.motion.envelope.decay,
        Dial::ToPitch => &mut pad.motion.pitch,
        Dial::ToFilter => &mut pad.motion.cutoff,
        Dial::Rate => &mut pad.motion.rate,
        Dial::WavePitch => &mut pad.motion.wobble,
        Dial::WaveFilter => &mut pad.motion.sweep,
        Dial::WaveLevel => &mut pad.motion.tremble,
    };
    if let Some(v) = to {
        *slot = v;
    }
    *slot
}

/// Where the tone knob stands for a pad's filter, set by hand or not: down for a dulled one, up for a thinned one.
fn tone(pad: &Pad) -> f32 {
    match pad.filter {
        Some(Tone { pass: Pass::Low, cutoff, .. }) => (cutoff / 20_000.0).log2() / 8.0,
        Some(Tone { pass: Pass::High, cutoff, .. }) => (cutoff / 20.0).log2() / 8.0,
        Some(_) => 0.0,
        None => pad.tone,
    }
    .clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dial_reads_back_what_it_is_turned_to() {
        let all = [&PAD[..], &LAYER, &LEVEL, &FILTER, &MOVE].concat();
        for d in all {
            let (_, lo, hi, _, start) = spec(d);
            for k in 0..=10 {
                let v = value(d, k as f32 / 10.0, false);
                assert!((lo - 1e-3..=hi * 1.0001 + 1e-3).contains(&v), "{d:?} at {v}");
                assert!((value(d, unit(d, v), true) - v).abs() < 0.11 + v.abs() * 0.01, "{d:?} at {v}");
                assert!(!said(d, v).is_empty() && !name(d).is_empty());
            }
            let mut pad = Pad::of("Kick", crate::create::pads::Source::Drum(0));
            pad.add(crate::create::pads::Source::Drum(1));
            assert!((turn(&mut pad, 0, d, None) - start).abs() < 1e-3, "{d:?} starts at {start}");
            let to = value(d, 0.7, false);
            let to = if d == Dial::From { 90.0 } else { to };
            assert!((turn(&mut pad, 1, d, Some(to)) - to).abs() < 1e-2, "{d:?}");
            assert!((turn(&mut pad, 1, d, None) - to).abs() < 1e-2, "{d:?}");
        }
    }

    #[test]
    fn the_tone_and_the_filter_are_one() {
        let mut p = Pad::default();
        turn(&mut p, 0, Dial::Tone, Some(-0.5));
        assert!((turn(&mut p, 0, Dial::Cutoff, None) - 1250.0).abs() < 1.0);
        turn(&mut p, 0, Dial::Cutoff, Some(5000.0));
        assert!((turn(&mut p, 0, Dial::Tone, None) + 0.25).abs() < 1e-3);
        turn(&mut p, 0, Dial::Tone, Some(0.0));
        assert!(p.heard_tone().is_none());
    }
}
