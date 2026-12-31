//! What the editor can do to a span of sound: each [`Op`] is plain data, worked off the screen's thread, so it can
//! be heard first, applied, or done again to another span.

use djsugar_studio::Sample;
use djsugar_studio::dsp::db_to_gain;
use djsugar_studio::fx::{Block, EffectKind, EffectSpec, MOST};
use djsugar_studio::loudness::{BANDS, match_eq, measure};
use djsugar_studio::onsets::Onsets;

use super::fades::Fade;
use super::tune::Curve;
use super::{heal, level, mouth, repair, spectrum};
use crate::create::curve;

/// A stem of a split song kept alone, or taken out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voices {
    Only,
    Without,
}

/// What stays as it was while time and pitch move: a voice's size, and drums' strokes, of which the clearest are
/// taken by this sense (0 to 1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Keep {
    pub voice: bool,
    pub hits: Option<f32>,
}

/// Levels drawn over the sound: points of a frame and a height, 0 to 1, straight between them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    /// A half is as it is, nothing silence, the top 12 dB louder.
    pub volume: Vec<(usize, f32)>,
    /// A half is the middle, nothing all left, the top all right.
    pub pan: Vec<(usize, f32)>,
}

impl Drawn {
    pub fn is_empty(&self) -> bool {
        self.volume.is_empty() && self.pan.is_empty()
    }

    fn put_on(&self, s: &mut Sample) {
        along(&self.volume, s.len(), |i, y| {
            let g = (2.0 * y) * (2.0 * y);
            s.left[i] *= g;
            s.right[i] *= g;
        });
        along(&self.pan, s.len(), |i, y| {
            let p = 2.0 * y - 1.0;
            s.left[i] *= 1.0 - p.max(0.0);
            s.right[i] *= 1.0 + p.min(0.0);
        });
    }
}

/// Hands `f` the height of `points` at each of the first `n` frames; nothing when there are none.
fn along(points: &[(usize, f32)], n: usize, mut f: impl FnMut(usize, f32)) {
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return };
    (0..first.0.min(n)).for_each(|i| f(i, first.1));
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let step = (b.1 - a.1) / (b.0 - a.0).max(1) as f32;
        (a.0..b.0.min(n)).for_each(|i| f(i, a.1 + step * (i - a.0) as f32));
    }
    (last.0.min(n)..n).for_each(|i| f(i, last.1));
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// Decibels louder or quieter.
    Gain(f32),
    /// Its loudest sample brought to so many decibels.
    Normalize(f32),
    /// Its loudness brought to so many LUFS, its peaks held under -1 dB.
    Loudness(f32),
    Fade(Fade),
    Reverse,
    Invert,
    /// Its DC offset taken out, followed where it wanders.
    Centre,
    /// The quieter side brought up to the louder.
    Even,
    Swap,
    Mono,
    /// The sides 0 (mono) to 2 times as wide.
    Width(f32),
    Silence,
    /// So many times as long at the same pitch, and so many semitones higher at the same length.
    Stretch(f64, f32, Keep),
    /// Each of these frames put at another, the sound between them stretched to it.
    Warp(Vec<(usize, usize)>, Keep),
    /// Every moment moved by the semitones a curve has for it.
    Tune(Curve),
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
    /// The pitches between two brought down to how loud they are before and after.
    Heal((f32, f32)),
    /// So much of the room's echo out.
    Dry(f32),
    /// A voice's sharp esses softened, and its pops on the microphone taken down.
    Esses,
    Pops,
    Effect(Box<EffectSpec>),
    /// Its tone brought so much of the way (0 to 1) to a sound with this spectrum.
    Match(Box<[f32; BANDS.len()]>, f32),
    /// Its end led into its start by what comes before the start, so it goes round without a click.
    Round,
    /// The volume and pan drawn over the whole sound.
    Shape(Box<Drawn>),
    Voice(Voices),
}

/// What came of an op: the span's new sound, what rings on past its end, and a word on what was done.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub sound: Sample,
    pub tail: Option<Sample>,
    pub said: Option<String>,
    /// Where each part begins now, when it was worked a part at a time.
    pub starts: Vec<usize>,
    /// Which frames went where, when it was warped.
    pub pins: Option<Vec<(usize, usize)>>,
}

impl Done {
    fn new(sound: Sample) -> Done {
        Done { sound, tail: None, said: None, starts: Vec::new(), pins: None }
    }

    /// Only one side's work, the other as it was in `own`.
    pub fn on_side(mut self, right: bool, own: Sample) -> Result<Done, String> {
        if self.sound.len() != own.len() {
            return Err("That changes how long it is, so it goes on both sides".into());
        }
        if right {
            self.sound.left = own.left;
        } else {
            self.sound.right = own.right;
        }
        if let Some(t) = &mut self.tail {
            if right { &mut t.left } else { &mut t.right }.fill(0.0);
        }
        Ok(self)
    }
}

/// How long an effect may ring on, the level it is let die to, and what it hears ahead to settle.
const RING: f32 = 6.0;
const DIED: f32 = 1e-4;

/// Why a box that takes in all of the sound cannot be healed.
const ALONE: &str = "Leave some of the sound before or after the box: it is mended from that";

impl Op {
    pub fn name(&self) -> &'static str {
        match self {
            Op::Gain(_) => "Gain",
            Op::Normalize(_) => "Normalize",
            Op::Loudness(_) => "Loudness",
            Op::Fade(f) if f.out => "Fade out",
            Op::Fade(_) => "Fade in",
            Op::Reverse => "Reverse",
            Op::Invert => "Invert",
            Op::Centre => "DC offset",
            Op::Even => "Even sides",
            Op::Swap => "Swap sides",
            Op::Mono => "Mono",
            Op::Width(_) => "Width",
            Op::Silence => "Silence",
            Op::Stretch(r, ..) if *r == 1.0 => "Pitch",
            Op::Warp(..) => "Warp",
            Op::Tune(_) => "Tune notes",
            Op::Stretch(..) => "Stretch",
            Op::Speed(_) => "Speed",
            Op::Denoise(..) => "Denoise",
            Op::Declick(_) => "Declick",
            Op::Declip => "Repair clipping",
            Op::Dehum => "Remove hum",
            Op::Gate(_) => "Gate",
            Op::TrimEnds(_) => "Trim silence",
            Op::Band(..) => "Spectral edit",
            Op::Heal(_) => "Heal",
            Op::Dry(_) => "Dry room",
            Op::Esses => "Soften esses",
            Op::Pops => "Take out pops",
            Op::Effect(i) => i.kind.name(),
            Op::Match(..) => "Match",
            Op::Round => "Smooth loop",
            Op::Shape(_) => "Drawn levels",
            Op::Voice(Voices::Only) => "Voice only",
            Op::Voice(Voices::Without) => "No voice",
        }
    }

    /// Whether it is worked on all of the sound, whatever is picked.
    pub fn whole(&self) -> bool {
        matches!(self, Op::Shape(_) | Op::Warp(..) | Op::Tune(_))
    }

    /// Seconds of the sound on either side it wants to hear, for its edges to come out as its middle does.
    pub fn margin(&self) -> f32 {
        match self {
            Op::Heal(_) => heal::BESIDE,
            Op::Denoise(..) | Op::Dehum | Op::Dry(_) | Op::Esses | Op::Pops | Op::Effect(_) | Op::Match(..) => 0.5,
            Op::Round => ROUND,
            Op::Band(..) | Op::Declick(_) | Op::Declip => 0.1,
            _ => 0.0,
        }
    }

    /// Works the op on `s`, of which `lead` frames ahead and `after` behind are only there to be heard. The sound
    /// given back is the span's alone, its edges joined to what is beside it.
    pub fn run(&self, s: &Sample, lead: usize, after: usize) -> Result<Done, String> {
        let n = s.len() - lead - after;
        if lead + after == 0 {
            return self.work(s.clone());
        }
        match self {
            Op::Effect(i) => return effect(i, s, lead, after),
            Op::Match(to, share) => return effect(&matched(&s.trimmed(lead, lead + n), to, *share), s, lead, after),
            Op::Round => return round(s, lead, after),
            Op::Heal(_) if lead + after == 0 => {}
            Op::Heal(hz) => {
                let made = heal::heal(s, (lead, after), *hz).ok_or(ALONE)?;
                let own = s.trimmed(lead, lead + n);
                return Ok(Done::new(seamed(made.trimmed(lead, lead + n), &own, lead > 0, after > 0)));
            }
            _ => {}
        }
        let own = s.trimmed(lead, lead + n);
        let made = self.work(s.clone())?;
        let sound = seamed(made.sound.trimmed(lead, lead + n), &own, lead > 0, after > 0);
        Ok(Done { said: made.said, ..Done::new(sound) })
    }

    /// Works the op on each part of a sound by itself, as `read` gives them, and lays them one after another again,
    /// each ringing on over the next. A part it has nothing to do to stays as it is.
    pub fn each(&self, rate: f32, parts: usize, read: impl Fn(usize) -> Sample) -> Result<Done, String> {
        let mut all = super::doc::silence(rate, 0);
        let (mut starts, mut tails, mut failed) = (Vec::with_capacity(parts), Vec::new(), Vec::new());
        for k in 0..parts {
            let own = read(k);
            let done = match self.run(&own, 0, 0) {
                Ok(d) => d,
                Err(e) => {
                    failed.push(e);
                    Done::new(own)
                }
            };
            starts.push(all.len());
            all.left.extend(done.sound.left);
            all.right.extend(done.sound.right);
            tails.extend(done.tail.map(|t| (all.len(), t)));
        }
        if failed.len() == parts {
            return Err(failed.pop().unwrap_or_default());
        }
        let n = all.len();
        let over = tails.iter().map(|(at, t)| (at + t.len()).saturating_sub(n)).max().unwrap_or(0);
        let mut ring = super::doc::silence(rate, over);
        for (at, t) in &tails {
            for i in 0..t.len() {
                let (to, k) = if at + i < n { (&mut all, at + i) } else { (&mut ring, at + i - n) };
                to.left[k] += t.left[i];
                to.right[k] += t.right[i];
            }
        }
        Ok(Done { tail: (over > 0).then_some(ring), said: Some(format!("{parts} slices")), starts, ..Done::new(all) })
    }

    fn work(&self, mut s: Sample) -> Result<Done, String> {
        let mut said = None;
        let n = s.len();
        let sound = match self {
            Op::Gain(db) => s.gained(db_to_gain(*db), false),
            Op::Normalize(db) => {
                let top = peak(&s);
                said = Some(format!("The peak was {:.1} dB", level(top)));
                if top > 1e-6 { s.gained(db_to_gain(*db) / top, false) } else { s }
            }
            Op::Loudness(lufs) => {
                let r = measure(&s.left, &s.right, s.rate);
                if !r.integrated.is_finite() {
                    return Err("Too short or too quiet to tell its loudness".into());
                }
                let by = (lufs - r.integrated).min(-1.0 - r.true_peak);
                said = Some(format!("{:.1} LUFS, now {:.1}", r.integrated, r.integrated + by));
                s.gained(db_to_gain(by), false)
            }
            Op::Fade(f) => {
                f.put_on(&mut s);
                s
            }
            Op::Reverse => s.reversed(),
            Op::Invert => s.gained(-1.0, false),
            Op::Centre => {
                let (out, was, wandered) =
                    level::centred(s).ok_or("No DC offset here: it stands on its middle line")?;
                let how = if wandered { ", and it wandered: it was followed" } else { "" };
                said = Some(format!("The offset was {:+.2}%{how}", was * 100.0));
                out
            }
            Op::Even => {
                let (out, by) = level::evened(s)?;
                let side = if by > 0.0 { "right" } else { "left" };
                said = Some(format!("The {side} was {:.1} dB quieter", by.abs()));
                out
            }
            Op::Swap => Sample { rate: s.rate, left: s.right, right: s.left },
            Op::Mono => widened(s, 0.0),
            Op::Width(w) => widened(s, *w),
            Op::Silence => super::doc::silence(s.rate, n),
            Op::Stretch(ratio, semis, keep) => match keep.hits {
                // Drums are tuned as a tape is, which leaves their strokes sharp, and then given their length.
                Some(sense) => {
                    let by = f64::from(semis / 12.0).exp2();
                    let s = if *semis == 0.0 { s } else { respeed(&s, by) };
                    let (n, hits) = (s.len(), Onsets::find(&s).at(sense));
                    s.struck(&[(0, 0), (n, (n as f64 * by * ratio).round() as usize)], &hits)
                }
                None => {
                    let made = s.stretched(*ratio, *semis);
                    if keep.voice && *semis != 0.0 { sized(made, -*semis)? } else { made }
                }
            },
            Op::Warp(pins, keep) => {
                let sound = match keep.hits {
                    Some(sense) => {
                        // What is dragged is struck too; a hit heard right beside a mark is that mark.
                        let near = (s.rate * 0.03) as usize;
                        let mut hits = Onsets::find(&s).at(sense);
                        hits.retain(|h| pins.iter().all(|p| p.0.abs_diff(*h) > near));
                        hits.extend(pins.iter().map(|p| p.0));
                        hits.sort_unstable();
                        s.struck(pins, &hits)
                    }
                    None => s.warped(pins),
                };
                return Ok(Done { pins: Some(pins.clone()), ..Done::new(sound) });
            }
            Op::Tune(c) => c.put_on(&s),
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
            Op::Match(to, share) => return effect(&matched(&s, to, *share), &s, 0, 0),
            Op::Round => return round(&s, 0, 0),
            Op::Heal(_) => return Err(ALONE.into()),
            Op::Dry(share) => heal::dry(&s, *share),
            Op::Esses => mouth::esses(&s).ok_or("No sharp esses were heard here")?,
            Op::Pops => mouth::pops(&s).ok_or("No pops were heard here")?,
            Op::Shape(d) => {
                d.put_on(&mut s);
                s
            }
            Op::Voice(v) => voice(&s, *v)?,
        };
        Ok(Done { said, ..Done::new(sound) })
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

/// `s` played `by` times as fast: read as if it had been taken at that much higher a rate.
pub fn respeed(s: &Sample, by: f64) -> Sample {
    let as_if = Sample { rate: (f64::from(s.rate) * by.clamp(0.05, 20.0)) as f32, ..s.clone() };
    as_if.at_rate(s.rate)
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

/// One of Create's effects over the span, having heard what leads up to it, and what rings on after it.
fn effect(spec: &EffectSpec, s: &Sample, lead: usize, after: usize) -> Result<Done, String> {
    let mut fx = spec.build(s.rate).ok_or("That effect plays only in the mixer")?;
    // What it holds back is run out of it, and taken off its start.
    let late = fx.latency();
    let end = s.len() - after;
    let ring = (s.rate * RING) as usize;
    let mut out = s.trimmed(0, end);
    for side in [&mut out.left, &mut out.right] {
        side.resize(end + late + ring, 0.0);
    }
    for (left, right) in out.left.chunks_mut(MOST).zip(out.right.chunks_mut(MOST)) {
        fx.process(Block { left, right, key: None, transport: Default::default() });
    }
    let own = s.trimmed(lead, end);
    let sound = seamed(out.trimmed(late + lead, late + end), &own, lead > 0, false);
    let tail = out.trimmed(late + end, late + end + ring);
    let tail = sounding(&tail, DIED).map(|r| {
        let n = r.end;
        tail.trimmed(0, n).faded(0, (n / 4).min((s.rate * 0.05) as usize))
    });
    Ok(Done { tail, ..Done::new(sound) })
}

/// A voice's size moved by `semis`, its notes left where they are: what its pitch moved along is put back.
fn sized(s: Sample, semis: f32) -> Result<Sample, String> {
    let mut spec = EffectSpec::new(EffectKind::Formant);
    if let Some(size) = spec.params.first_mut() {
        *size = semis.clamp(-12.0, 12.0);
    }
    Ok(effect(&spec, &s, 0, 0)?.sound)
}

/// The EQ that brings `s` to a spectrum.
fn matched(s: &Sample, to: &[f32; BANDS.len()], share: f32) -> EffectSpec {
    match_eq(&measure(&s.left, &s.right, s.rate).spectrum, to, share)
}

/// The most of a loop's end that leads into its start, in seconds.
const ROUND: f32 = 0.05;

fn round(s: &Sample, lead: usize, after: usize) -> Result<Done, String> {
    let n = s.len() - lead - after;
    let span = lead.min(n / 2);
    if span < 16 {
        return Err("There is no sound before it to lead into its start: pick a part further in".into());
    }
    let mut out = s.trimmed(lead, lead + n);
    for i in 0..span {
        // Equal power: the two are seldom in step.
        let (b, a) = (std::f32::consts::FRAC_PI_2 * (i + 1) as f32 / span as f32).sin_cos();
        let (to, from) = (n - span + i, lead - span + i);
        out.left[to] = out.left[to] * a + s.left[from] * b;
        out.right[to] = out.right[to] * a + s.right[from] * b;
    }
    Ok(Done::new(out))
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
    use djsugar_studio::fx::EffectKind;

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
    fn a_tape_run_faster_is_higher_and_shorter_without_folding() {
        let s = tone(1000.0, 48_000);
        let up = respeed(&s, 1.5);
        assert_eq!(up.len(), 32_000);
        let want = tone(1500.0, 32_000);
        let off = up.left[1000..31_000].iter().zip(&want.left[1000..]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(off < 2e-3, "{off}");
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
    fn a_loop_smoothed_ends_where_its_start_begins() {
        let s = Sample::mono(RATE, (0..48_000).map(|i| (i as f32 * 0.0313).sin() * 0.5).collect());
        let jump = |x: &Sample| (x.left[x.len() - 1] - x.left[0]).abs();
        let own = s.trimmed(10_000, 30_100);
        let out = Op::Round.run(&s.trimmed(7_600, 30_100), 2_400, 0).unwrap().sound;
        assert!(out.len() == own.len() && jump(&own) > 0.1 && jump(&out) < 0.02, "{} to {}", jump(&own), jump(&out));
        assert!(Op::Round.run(&own, 0, 0).is_err(), "nothing leads into it");
    }

    #[test]
    fn a_dull_sound_is_matched_to_a_bright_one() {
        let mut n = djsugar_studio::dsp::Noise::default();
        let bright = Sample::mono(RATE, (0..96_000).map(|_| n.white() * 0.2).collect());
        let mut low = 0.0;
        let dull = |x: &f32| {
            low += (x - low) * 0.15;
            low
        };
        let dull = Sample::mono(RATE, bright.left.iter().map(dull).collect());
        let tone = |s: &Sample| measure(&s.left, &s.right, RATE).spectrum;
        let top = |t: &[f32; BANDS.len()]| t[25] - t[12];
        let to = tone(&bright);
        let out = run(Op::Match(Box::new(to), 1.0), &dull).sound;
        let (before, after, want) = (top(&tone(&dull)), top(&tone(&out)), top(&to));
        assert!((after - want).abs() < (before - want).abs() * 0.5, "{before} to {after}, wanted {want}");
    }

    #[test]
    fn levels_drawn_go_on_the_sound_straight_between_their_points() {
        let s = Sample::mono(RATE, vec![0.2; 100]);
        let drawn = Drawn { volume: vec![(20, 0.5), (60, 0.0)], pan: vec![(0, 1.0)] };
        let out = run(Op::Shape(Box::new(drawn)), &s).sound;
        assert_eq!((out.right[0], out.right[20], out.right[80]), (0.2, 0.2, 0.0));
        assert!((out.right[40] - 0.05).abs() < 1e-6, "half way down is a quarter as loud");
        assert!(out.left.iter().all(|x| *x == 0.0), "all to the right");
    }

    #[test]
    fn each_part_is_worked_by_itself_and_rings_over_the_next() {
        let parts = [vec![0.1; 1_000], vec![0.4; 500], vec![0.0; 300]];
        let read = |k: usize| Sample::mono(RATE, parts[k].clone());
        let d = Op::Normalize(0.0).each(RATE, 3, read).unwrap();
        assert_eq!(d.starts, [0, 1_000, 1_500]);
        assert!((d.sound.left[10] - 1.0).abs() < 1e-4 && (d.sound.left[1_200] - 1.0).abs() < 1e-4);
        let d = Op::Speed(2.0).each(RATE, 3, read).unwrap();
        assert_eq!((d.starts, d.sound.len()), (vec![0, 500, 750], 900));
        let d = Op::TrimEnds(-20.0).each(RATE, 3, read).unwrap();
        assert_eq!(d.sound.len(), 1_800, "a silent part it can do nothing to stays");
        assert!(Op::Declip.each(RATE, 3, read).is_err(), "nothing to do to any");
        let d = Op::Effect(Box::new(EffectSpec::new(EffectKind::Reverb))).each(RATE, 3, read).unwrap();
        assert!(d.sound.left[1_700].abs() > 1e-4 && d.tail.is_some(), "the last, silent, hears the others ring");
    }

    #[test]
    fn a_reverb_rings_on_past_the_span() {
        let s = tone(440.0, 24_000);
        let d = Op::Effect(Box::new(EffectSpec::new(EffectKind::Reverb))).run(&s, 4_000, 4_000).unwrap();
        assert_eq!(d.sound.len(), 16_000);
        let tail = d.tail.expect("it rings");
        assert!(tail.len() > 4_800 && peak(&tail) > 0.001);
    }

    #[test]
    fn an_effect_that_holds_the_sound_back_leaves_it_in_time() {
        let mut x = vec![0.0; 24_000];
        x[9_000] = 0.5;
        let s = Sample::mono(RATE, x);
        for kind in EffectKind::ALL.iter().filter(|k| matches!(k, EffectKind::Limiter | EffectKind::Multiband)) {
            let d = Op::Effect(Box::new(EffectSpec::new(kind.clone()))).run(&s, 1_000, 0).unwrap();
            let top = (0..d.sound.len()).max_by(|a, b| d.sound.left[*a].abs().total_cmp(&d.sound.left[*b].abs()));
            assert!(top.unwrap().abs_diff(8_000) <= 1, "{} at {top:?}", kind.name());
        }
    }
}
