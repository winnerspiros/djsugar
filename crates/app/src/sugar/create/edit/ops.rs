//! What the editor can do to a span of sound: each [`Op`] is plain data, worked off the screen's thread, so it can
//! be heard first, applied, or done again to another span.

use std::f64::consts::PI;

use djsugar_studio::Sample;
use djsugar_studio::dsp::db_to_gain;
use djsugar_studio::fx::Block;

use super::{repair, spectrum};
use crate::create::{Insert, curve, render};

/// A stem of a split song kept alone, or taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voices {
    Only,
    Without,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// Decibels louder or quieter.
    Gain(f32),
    /// Its loudest sample brought to so many decibels.
    Normalize(f32),
    /// Its loudness brought to so many LUFS, its peaks held under -1 dB.
    Loudness(f32),
    /// On a curve of [`crate::create::CURVES`].
    FadeIn(u8),
    FadeOut(u8),
    Reverse,
    Invert,
    Centre,
    Swap,
    Mono,
    /// The sides 0 (mono) to 2 times as wide.
    Width(f32),
    Silence,
    /// So many times as long at the same pitch, and so many semitones higher at the same length.
    Stretch(f64, f32),
    /// So many times as fast, as a tape is: higher and shorter together.
    Speed(f64),
    /// By a print of the noise; its quietest moments when none was taken.
    Denoise(Option<Box<spectrum::Print>>, f32),
    Declick(f32),
    Declip,
    Dehum,
    /// Quiet parts under so many decibels silenced.
    Gate(f32),
    /// The silence at both ends taken off, under so many decibels.
    TrimEnds(f32),
    /// The pitches between two, and what is outside them, at these gains.
    Band((f32, f32), f32, f32),
    Effect(Box<Insert>),
    Voice(Voices),
}

/// What came of an op: the span's new sound, what rings on past its end, and a word on what was done.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub sound: Sample,
    pub tail: Option<Sample>,
    pub said: Option<String>,
}

/// How long an effect may ring on, the level it is let die to, and what it hears ahead to settle.
const RING: f32 = 6.0;
const DIED: f32 = 1e-4;

impl Op {
    pub fn name(&self) -> &'static str {
        match self {
            Op::Gain(_) => "Gain",
            Op::Normalize(_) => "Normalize",
            Op::Loudness(_) => "Loudness",
            Op::FadeIn(_) => "Fade in",
            Op::FadeOut(_) => "Fade out",
            Op::Reverse => "Reverse",
            Op::Invert => "Invert",
            Op::Centre => "Centre",
            Op::Swap => "Swap sides",
            Op::Mono => "Mono",
            Op::Width(_) => "Width",
            Op::Silence => "Silence",
            Op::Stretch(r, _) if *r == 1.0 => "Pitch",
            Op::Stretch(..) => "Stretch",
            Op::Speed(_) => "Speed",
            Op::Denoise(..) => "Denoise",
            Op::Declick(_) => "Declick",
            Op::Declip => "Repair clipping",
            Op::Dehum => "Remove hum",
            Op::Gate(_) => "Gate",
            Op::TrimEnds(_) => "Trim silence",
            Op::Band(..) => "Spectral edit",
            Op::Effect(i) => crate::create::INSERTS[usize::from(i.kind)],
            Op::Voice(Voices::Only) => "Voice only",
            Op::Voice(Voices::Without) => "No voice",
        }
    }

    /// Seconds of the sound on either side it wants to hear, for its edges to come out as its middle does.
    pub fn margin(&self) -> f32 {
        match self {
            Op::Denoise(..) | Op::Dehum | Op::Effect(_) => 0.5,
            Op::Band(..) | Op::Declick(_) | Op::Declip => 0.1,
            _ => 0.0,
        }
    }

    /// Works the op on `s`, of which `lead` frames ahead and `after` behind are only there to be heard. The sound
    /// given back is the span's alone, its edges joined to what is beside it.
    pub fn run(&self, s: &Sample, lead: usize, after: usize) -> Result<Done, String> {
        let n = s.len() - lead - after;
        let done = |sound| Done { sound, tail: None, said: None };
        if lead + after == 0 {
            return self.work(s.clone());
        }
        if let Op::Effect(i) = self {
            return effect(i, s, lead, after);
        }
        let own = s.trimmed(lead, lead + n);
        let made = self.work(s.clone())?;
        Ok(Done { said: made.said, ..done(seamed(made.sound.trimmed(lead, lead + n), &own, lead > 0, after > 0)) })
    }

    fn work(&self, mut s: Sample) -> Result<Done, String> {
        let mut said = None;
        let n = s.len();
        let both = |s: &mut Sample, f: &dyn Fn(usize, f32) -> f32| {
            for side in [&mut s.left, &mut s.right] {
                side.iter_mut().enumerate().for_each(|(i, x)| *x = f(i, *x));
            }
        };
        let sound = match self {
            Op::Gain(db) => s.gained(db_to_gain(*db), false),
            Op::Normalize(db) => {
                let top = peak(&s);
                said = Some(format!("The peak was {:.1} dB", level(top)));
                if top > 1e-6 { s.gained(db_to_gain(*db) / top, false) } else { s }
            }
            Op::Loudness(lufs) => {
                let r = djsugar_studio::loudness::measure(&s.left, &s.right, s.rate);
                if !r.integrated.is_finite() {
                    return Err("Too short or too quiet to tell its loudness".into());
                }
                let by = (lufs - r.integrated).min(-1.0 - r.true_peak);
                said = Some(format!("{:.1} LUFS, now {:.1}", r.integrated, r.integrated + by));
                s.gained(db_to_gain(by), false)
            }
            Op::FadeIn(c) => {
                both(&mut s, &|i, x| x * curve(*c, i as f32 / n as f32));
                s
            }
            Op::FadeOut(c) => {
                both(&mut s, &|i, x| x * curve(*c, (n - 1 - i) as f32 / n as f32));
                s
            }
            Op::Reverse => s.reversed(),
            Op::Invert => s.gained(-1.0, false),
            Op::Centre => {
                for side in [&mut s.left, &mut s.right] {
                    let mean = side.iter().map(|x| f64::from(*x)).sum::<f64>() / n.max(1) as f64;
                    side.iter_mut().for_each(|x| *x -= mean as f32);
                }
                s
            }
            Op::Swap => Sample { rate: s.rate, left: s.right, right: s.left },
            Op::Mono => widened(s, 0.0),
            Op::Width(w) => widened(s, *w),
            Op::Silence => super::doc::silence(s.rate, n),
            Op::Stretch(ratio, semis) => s.stretched(*ratio, *semis),
            Op::Speed(by) => respeed(&s, *by),
            Op::Denoise(print, db) => {
                let own = || Box::new(spectrum::Print::of(&s, false));
                spectrum::denoise(&s, &print.clone().unwrap_or_else(own), *db)
            }
            Op::Declick(sense) => repair::declick(&s, *sense),
            Op::Declip => {
                let (out, n) = repair::declip(&s);
                if n == 0 {
                    return Err("Nothing here is clipped".into());
                }
                let top = peak(&out);
                said = Some(format!("{n} clipped tops drawn on, up to {:+.1} dB", level(top)));
                out
            }
            Op::Dehum => {
                let (hz, tones) = repair::hum(&s).ok_or("No mains hum was heard here")?;
                said = Some(format!("{hz:.0} Hz hum out, with {} overtones", tones.len() - 1));
                repair::notch(&s, &tones)
            }
            Op::Gate(db) => gated(s, db_to_gain(*db)),
            Op::TrimEnds(db) => {
                let r = sounding(&s, db_to_gain(*db)).ok_or("All of it is under that level")?;
                s.trimmed(r.start, r.end)
            }
            Op::Band(hz, inside, outside) => spectrum::band(&s, *hz, *inside, *outside),
            Op::Effect(i) => return effect(i, &s, 0, 0),
            Op::Voice(v) => voice(&s, *v)?,
        };
        Ok(Done { sound, tail: None, said })
    }
}

pub fn peak(s: &Sample) -> f32 {
    s.left.iter().chain(&s.right).fold(0.0f32, |m, x| m.max(x.abs()))
}

/// `x` in decibels, for reading.
pub fn level(x: f32) -> f32 {
    20.0 * x.max(1e-6).log10()
}

fn widened(mut s: Sample, w: f32) -> Sample {
    for (l, r) in s.left.iter_mut().zip(&mut s.right) {
        let (mid, side) = ((*l + *r) * 0.5, (*l - *r) * 0.5 * w);
        (*l, *r) = (mid + side, mid - side);
    }
    s
}

/// `made` crossed into `own` over a few milliseconds at the ends asked for, so nothing clicks where they meet.
fn seamed(mut made: Sample, own: &Sample, start: bool, end: bool) -> Sample {
    let n = made.len().min(own.len());
    let span = ((made.rate * 0.008) as usize).min(n / 2);
    let mut cross = |i: usize, t: f32| {
        made.left[i] = own.left[i] + (made.left[i] - own.left[i]) * t;
        made.right[i] = own.right[i] + (made.right[i] - own.right[i]) * t;
    };
    for k in 0..span {
        let t = curve(3, k as f32 / span as f32);
        if start {
            cross(k, t);
        }
        if end {
            cross(n - 1 - k, t);
        }
    }
    made
}

/// Taps either side of a point the resampler reads, and the points between two samples its table holds.
const TAPS: usize = 24;
const STEPS: usize = 256;

/// `s` played `by` times as fast through a windowed sinc, what would fold back over half the rate taken out.
pub fn respeed(s: &Sample, by: f64) -> Sample {
    let by = by.clamp(0.05, 20.0);
    let cut = 0.97 / by.max(1.0);
    // Slower taps for a lower cut: as many of its own periods.
    let taps = (TAPS as f64 * by.max(1.0)).ceil() as usize;
    let mut table = vec![0.0f32; (STEPS + 1) * taps * 2];
    for (p, row) in table.chunks_exact_mut(taps * 2).enumerate() {
        let frac = p as f64 / STEPS as f64;
        for (k, w) in row.iter_mut().enumerate() {
            let t = k as f64 - (taps as f64 - 1.0) - frac;
            let x = t / taps as f64;
            let sinc = if t.abs() < 1e-9 { cut } else { (PI * t * cut).sin() / (PI * t) };
            let window = 0.42 + 0.5 * (PI * x).cos() + 0.08 * (2.0 * PI * x).cos();
            *w = if x.abs() >= 1.0 { 0.0 } else { (sinc * window) as f32 };
        }
        let sum: f32 = row.iter().sum();
        row.iter_mut().for_each(|w| *w /= sum);
    }
    let n = (s.len() as f64 / by).round() as usize;
    spectrum::sides(s, |x, _| {
        // Silence on both ends, so no read falls outside.
        let mut own = vec![0.0; taps];
        own.extend_from_slice(x);
        own.resize(x.len() + taps * 2 + 2, 0.0);
        (0..n)
            .map(|i| {
                let at = i as f64 * by;
                let whole = at as usize;
                let f = (at - whole as f64) * STEPS as f64;
                let (p, t) = (f as usize, (f - f.floor()) as f32);
                let near = &own[whole + 1..whole + 1 + taps * 2];
                let (a, b) = (&table[p * taps * 2..][..taps * 2], &table[(p + 1) * taps * 2..][..taps * 2]);
                let mut sum = 0.0;
                for ((v, a), b) in near.iter().zip(a).zip(b) {
                    sum += v * (a + (b - a) * t);
                }
                sum
            })
            .collect()
    })
}

/// How long a gate's look at the level is, and the quiet it leaves alone.
const LOOK: f32 = 0.01;
const SHORT: f32 = 0.05;

/// For each 10 ms of `s`, whether it is louder than `over`; and the frames in each.
fn loud(s: &Sample, over: f32) -> (Vec<bool>, usize) {
    let per = ((s.rate * LOOK) as usize).max(1);
    let blocks = s.left.chunks(per).zip(s.right.chunks(per));
    (blocks.map(|(l, r)| l.iter().chain(r).any(|x| x.abs() > over)).collect(), per)
}

/// The span from the first to the last sound over `over`.
pub fn sounding(s: &Sample, over: f32) -> Option<std::ops::Range<usize>> {
    let first = s.left.iter().zip(&s.right).position(|(l, r)| l.abs().max(r.abs()) > over)?;
    let last = s.left.iter().zip(&s.right).rposition(|(l, r)| l.abs().max(r.abs()) > over)?;
    Some(first..last + 1)
}

fn gated(mut s: Sample, over: f32) -> Sample {
    let (open, per) = loud(&s, over);
    let short = (SHORT / LOOK) as usize;
    let mut i = 0;
    while i < open.len() {
        if open[i] {
            i += 1;
            continue;
        }
        let to = i + open[i..].iter().take_while(|o| !**o).count();
        if to - i >= short {
            let (a, b) = (i * per, (to * per).min(s.len()));
            // Let go over 10 ms after the sound, taken up over 5 before the next.
            let (down, up) = (per as f32, per as f32 * 0.5);
            for k in a..b {
                let out = if i == 0 { 0.0 } else { 1.0 - (k - a) as f32 / down };
                let back = if to == open.len() { 0.0 } else { 1.0 - (b - k) as f32 / up };
                let g = out.max(back).max(0.0);
                s.left[k] *= g;
                s.right[k] *= g;
            }
        }
        i = to;
    }
    s
}

/// Create's effect `ins` over the span, having heard what leads up to it, and what rings on after it.
fn effect(ins: &Insert, s: &Sample, lead: usize, after: usize) -> Result<Done, String> {
    let spec = render::effect(ins).ok_or("Pick an effect first")?;
    let mut fx = spec.build(s.rate).ok_or("That effect plays only in the mixer")?;
    for (i, v) in spec.params.iter().enumerate() {
        fx.set(i, *v);
    }
    let end = s.len() - after;
    let mut out = s.trimmed(0, end);
    let mut run = |s: &mut Sample| {
        for (left, right) in s.left.chunks_mut(256).zip(s.right.chunks_mut(256)) {
            fx.process(Block { left, right, key: None, transport: Default::default() });
        }
    };
    run(&mut out);
    let mut tail = super::doc::silence(s.rate, (s.rate * RING) as usize);
    run(&mut tail);
    let tail = sounding(&tail, DIED).map(|r| {
        let n = r.end;
        tail.trimmed(0, n).faded(0, (n / 4).min((s.rate * 0.05) as usize))
    });
    let own = s.trimmed(lead, end);
    let sound = seamed(out.trimmed(lead, end), &own, lead > 0, false);
    Ok(Done { sound, tail, said: None })
}

/// The singing of `s`, or all but it, split on the chip.
fn voice(s: &Sample, which: Voices) -> Result<Sample, String> {
    let frames: Vec<[f32; 2]> = s.left.iter().zip(&s.right).map(|(l, r)| [*l, *r]).collect();
    let audio = djsugar_engine::Audio::from_slice(s.rate as u32, &frames);
    djsugar_engine::separation::separate_fast(&audio, 0, || true)?;
    let stems = audio.stems().ok_or("The voice could not be split off here")?.clone();
    let names: Vec<String> = stems.info.iter().map(|i| i.name.to_lowercase()).collect();
    let sung = names.iter().position(|n| n.starts_with("voc")).ok_or("No voice was found")?;
    let mut gains = [0.0; djsugar_engine::stems::MAX_STEMS];
    for (k, g) in gains.iter_mut().enumerate().take(stems.count()) {
        *g = f32::from(u8::from((k == sung) == (which == Voices::Only)));
    }
    let out = (0..frames.len()).map(|i| stems.mix(i, &gains, || audio.frame(i)));
    let (left, right) = out.map(|f| (f[0], f[1])).unzip();
    Ok(Sample { rate: s.rate, left, right })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    fn tone(hz: f32, n: usize) -> Sample {
        Sample::mono(RATE, (0..n).map(|i| (i as f32 * hz * std::f32::consts::TAU / RATE).sin() * 0.5).collect())
    }

    fn run(op: Op, s: &Sample) -> Done {
        op.run(s, 0, 0).unwrap()
    }

    #[test]
    fn levels_land_where_they_are_asked_to() {
        let s = tone(997.0, 96_000);
        assert!((level(peak(&run(Op::Normalize(-3.0), &s).sound)) + 3.0).abs() < 0.01);
        assert!((peak(&run(Op::Gain(-6.0), &s).sound) - 0.2506).abs() < 1e-3);
        let l = run(Op::Loudness(-20.0), &s).sound;
        let r = djsugar_studio::loudness::measure(&l.left, &l.right, RATE);
        assert!((r.integrated + 20.0).abs() < 0.1, "{}", r.integrated);
        let loud = run(Op::Loudness(0.0), &s).sound;
        assert!(level(peak(&loud)) < -0.9, "held under the ceiling");
        assert!(Op::Loudness(-14.0).run(&Sample::mono(RATE, vec![0.0; 48_000]), 0, 0).is_err());
    }

    #[test]
    fn sides_swap_sum_and_widen_and_a_lean_is_taken_out() {
        let s = Sample::stereo(RATE, vec![1.0, 0.5], vec![0.0, 0.5]);
        assert_eq!(run(Op::Swap, &s).sound.left, [0.0, 0.5]);
        assert_eq!(run(Op::Mono, &s).sound.right, [0.5, 0.5]);
        assert_eq!(run(Op::Width(2.0), &s).sound.left, [1.5, 0.5]);
        assert_eq!(run(Op::Centre, &s).sound.left, [0.25, -0.25]);
        assert_eq!(run(Op::Invert, &s).sound.left, [-1.0, -0.5]);
    }

    #[test]
    fn fades_reach_nothing_at_their_ends() {
        let s = Sample::mono(RATE, vec![1.0; 100]);
        let i = run(Op::FadeIn(0), &s).sound.left;
        assert!(i[0] == 0.0 && i[50] == 0.5 && i[99] > 0.98);
        let o = run(Op::FadeOut(0), &s).sound.left;
        assert!(o[99] == 0.0 && o[0] > 0.98);
    }

    #[test]
    fn a_tape_run_faster_is_higher_and_shorter_without_folding() {
        let s = tone(1000.0, 48_000);
        let up = respeed(&s, 1.5);
        assert_eq!(up.len(), 32_000);
        let want = tone(1500.0, 32_000);
        let off = up.left[1000..31_000].iter().zip(&want.left[1000..]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(off < 1e-3, "{off}");
        let high = respeed(&tone(15_000.0, 48_000), 2.0);
        assert!(peak(&high.trimmed(1000, 20_000)) < 0.005, "over half the rate it is silent, not folded back");
        let slow = respeed(&s, 0.5);
        assert!((peak(&slow) - 0.5).abs() < 0.01 && slow.len() == 96_000);
    }

    #[test]
    fn the_gate_silences_only_what_is_quiet_for_long() {
        let mut x = vec![0.001; 48_000];
        x[10_000..14_000].fill(0.5);
        x[14_100..20_000].fill(0.5);
        let s = Sample::mono(RATE, x);
        let g = run(Op::Gate(-40.0), &s).sound;
        assert_eq!((g.left[2_000], g.left[40_000]), (0.0, 0.0));
        assert_eq!((g.left[12_000], g.left[14_050]), (0.5, 0.001), "a short gap stays");
        assert_eq!(run(Op::TrimEnds(-40.0), &s).sound.len(), 10_000);
        assert!(Op::TrimEnds(0.0).run(&s, 0, 0).is_err());
    }

    #[test]
    fn a_span_reworked_joins_what_is_beside_it() {
        let s = tone(440.0, 48_000);
        let out = Op::Band((100.0, 1000.0), 0.0, 1.0).run(&s, 10_000, 10_000).unwrap().sound;
        assert_eq!(out.len(), 28_000);
        assert!((out.left[0] - s.left[10_000]).abs() < 1e-4 && (out.left[27_999] - s.left[37_999]).abs() < 1e-3);
        assert!(peak(&out.trimmed(2_000, 26_000)) < 0.005, "and its middle is worked");
    }

    #[test]
    fn a_reverb_rings_on_past_the_span() {
        let kind = crate::create::INSERTS.iter().position(|n| *n == "Reverb").unwrap() as u8;
        let s = tone(440.0, 24_000);
        let d = Op::Effect(Box::new(Insert::new(kind))).run(&s, 4_000, 4_000).unwrap();
        assert_eq!(d.sound.len(), 16_000);
        let tail = d.tail.expect("it rings");
        assert!(tail.len() > 4_800 && peak(&tail) > 0.001);
        assert!(Op::Effect(Box::new(Insert::new(0))).run(&s, 0, 0).is_err(), "no effect picked");
    }
}
