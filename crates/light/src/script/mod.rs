//! Per-song light scripts: cues on the beat grid written from the song map, stems, lyric
//! lines and mix events, edited by hand, saved, and played back with busking on top.

pub mod busk;
pub mod style;

use crate::fx::{Effect, Layer, Section, Shape, Show, hue};
use crate::patch::Patch;
use busk::Busk;
use style::{Family, Style};

/// One stretch of the song map, in beats from the first downbeat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub start: f64,
    pub end: f64,
    pub section: Section,
    /// 0..=1 mean energy of the stretch.
    pub energy: f32,
}

/// A mix moment from Flow, at a beat of this song.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mix {
    Start,
    BassSwap,
    Drop,
    End,
}

/// Stem envelopes, `per_beat` values a beat, each 0..=1.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stems {
    pub per_beat: u32,
    pub kick: Vec<f32>,
    pub snare: Vec<f32>,
    pub hats: Vec<f32>,
    pub vocal: Vec<f32>,
    pub bass: Vec<f32>,
}

/// Stem levels at one moment.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Levels {
    pub kick: f32,
    pub snare: f32,
    pub hats: f32,
    pub vocal: f32,
    pub bass: f32,
}

impl Stems {
    pub fn at(&self, beat: f64) -> Levels {
        let i = (beat.max(0.0) * f64::from(self.per_beat.max(1))) as usize;
        let get = |v: &[f32]| v.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        Levels {
            kick: get(&self.kick),
            snare: get(&self.snare),
            hats: get(&self.hats),
            vocal: get(&self.vocal),
            bass: get(&self.bass),
        }
    }
}

/// Everything the writer reads about one song.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Song {
    pub bpm: f32,
    pub beats_per_bar: u32,
    pub genre: String,
    pub spans: Vec<Span>,
    /// Sung lines as (start, end) beats.
    pub lines: Vec<(f64, f64)>,
    pub mixes: Vec<(f64, Mix)>,
}

/// What a cue does from its beat for its length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    /// A look family and two colours (hues 0..1) for a section.
    Look { family: Family, hue: f32, accent: f32, section: Section, energy: f32 },
    /// Intensity, strobe and speed rising 0..1 across the cue.
    Ramp,
    /// All dark, the breath before a drop.
    Blackout,
    /// Full flash and strobe burst on a downbeat, falling off across the cue.
    Hit,
    /// A sung line: washes follow the vocal.
    Lyric,
    /// A Flow mix moment.
    Mix(Mix),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cue {
    pub beat: f64,
    pub length: f64,
    pub act: Act,
}

impl Cue {
    fn covers(&self, beat: f64) -> bool {
        beat >= self.beat && beat < self.beat + self.length.max(0.0)
    }

    fn progress(&self, beat: f64) -> f32 {
        ((beat - self.beat) / self.length.max(1e-6)).clamp(0.0, 1.0) as f32
    }
}

/// The script state at one beat, before it becomes layers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    pub beat: f64,
    pub family: Family,
    pub hue: f32,
    pub accent: f32,
    pub section: Section,
    pub energy: f32,
    /// 0..1 through a build.
    pub ramp: f32,
    pub blackout: bool,
    /// 1 on a drop's downbeat, falling to 0.
    pub hit: f32,
    pub lyric: bool,
    /// The latest mix moment and how far past it, in beats.
    pub mix: Option<(Mix, f64)>,
    /// Movement speed multiplier.
    pub speed: f32,
}

/// Beats of dark before each drop.
const BREATH: f64 = 1.0;
/// Beats a drop hit falls off over.
const HIT: f64 = 4.0;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Script {
    pub cues: Vec<Cue>,
    /// True once the DJ changed it, so a fresh song map does not overwrite it.
    pub edited: bool,
}

impl Script {
    /// Writes the script for a song, choosing looks by its genre and the learned style.
    pub fn write(song: &Song, style: &Style) -> Self {
        let mut cues = Vec::new();
        let seed = song.genre.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
        let base = (seed % 1000) as f32 / 1000.0;
        for (n, s) in song.spans.iter().enumerate() {
            let length = (s.end - s.start).max(0.0);
            let family = style.pick(&song.genre, s.section, s.energy);
            let turn = match s.section {
                Section::Drop => 0.0,
                Section::Break => 0.55,
                _ => 0.12 * n as f32,
            };
            let hue = (base + turn).rem_euclid(1.0);
            let accent = (hue + if s.energy > 0.6 { 0.5 } else { 0.18 }).rem_euclid(1.0);
            cues.push(Cue {
                beat: s.start,
                length,
                act: Act::Look { family, hue, accent, section: s.section, energy: s.energy },
            });
            match s.section {
                Section::Build => cues.push(Cue { beat: s.start, length, act: Act::Ramp }),
                Section::Drop => {
                    let bar = f64::from(song.beats_per_bar.max(1));
                    let down = (s.start / bar).round() * bar;
                    cues.push(Cue { beat: (down - BREATH).max(0.0), length: BREATH.min(down), act: Act::Blackout });
                    cues.push(Cue { beat: down, length: HIT, act: Act::Hit });
                }
                _ => {}
            }
        }
        for &(a, b) in &song.lines {
            cues.push(Cue { beat: a, length: (b - a).max(0.0), act: Act::Lyric });
        }
        for &(at, m) in &song.mixes {
            let length = if m == Mix::Drop { HIT } else { 16.0 };
            cues.push(Cue { beat: at, length, act: Act::Mix(m) });
            if m == Mix::Drop {
                cues.push(Cue { beat: (at - BREATH).max(0.0), length: BREATH.min(at), act: Act::Blackout });
                cues.push(Cue { beat: at, length: HIT, act: Act::Hit });
            }
        }
        cues.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        Self { cues, edited: false }
    }

    /// Moves a cue, snapped to `grid` beats (a quarter beat is 0.25), and keeps the order.
    pub fn shift(&mut self, index: usize, beat: f64, grid: f64) {
        let Some(c) = self.cues.get_mut(index) else { return };
        let g = grid.max(1e-3);
        c.beat = ((beat / g).round() * g).max(0.0);
        self.cues.sort_by(|a, b| a.beat.total_cmp(&b.beat));
        self.edited = true;
    }

    pub fn insert(&mut self, cue: Cue) {
        let at = self.cues.partition_point(|c| c.beat <= cue.beat);
        self.cues.insert(at, cue);
        self.edited = true;
    }

    pub fn remove(&mut self, index: usize) -> Option<Cue> {
        (index < self.cues.len()).then(|| {
            self.edited = true;
            self.cues.remove(index)
        })
    }

    /// The script state at `beat`.
    pub fn at(&self, beat: f64) -> Moment {
        let mut m = Moment {
            beat,
            family: Family::Pulse,
            hue: 0.08,
            accent: 0.58,
            section: Section::Intro,
            energy: 0.3,
            ramp: 0.0,
            blackout: false,
            hit: 0.0,
            lyric: false,
            mix: None,
            speed: 1.0,
        };
        for c in self.cues.iter().take_while(|c| c.beat <= beat) {
            match c.act {
                Act::Look { family, hue, accent, section, energy } if c.covers(beat) => {
                    (m.family, m.hue, m.accent, m.section, m.energy) = (family, hue, accent, section, energy);
                }
                Act::Ramp if c.covers(beat) => m.ramp = c.progress(beat),
                Act::Blackout if c.covers(beat) => m.blackout = true,
                Act::Hit if c.covers(beat) => {
                    m.hit = 1.0 - c.progress(beat);
                    m.blackout = false;
                }
                Act::Lyric if c.covers(beat) => m.lyric = true,
                Act::Mix(x) => m.mix = Some((x, beat - c.beat)),
                _ => {}
            }
        }
        m.speed = match m.section {
            Section::Break | Section::Intro | Section::Outro => 0.35,
            Section::Build => 1.0 + 3.0 * m.ramp,
            _ => 0.6 + m.energy,
        };
        m
    }

    /// The show to run at `beat` for an output `latency_ms` behind: it runs that far ahead so
    /// light lands with the sound. Busking sits on top.
    pub fn show(&self, patch: &Patch, song: &Song, beat: f64, latency_ms: f32, busk: &Busk) -> (Moment, Show) {
        let m = busk.over(self.at(lead_beat(beat, song.bpm, latency_ms)));
        let mut layers = build(patch, &m);
        busk.add(patch, &m, &mut layers);
        let show = Show { layers, manual: busk.manual.clone(), master: busk.master, blackout: m.blackout };
        (m, show)
    }
}

/// The beat an output must show now, given its latency in milliseconds.
pub fn lead_beat(beat: f64, bpm: f32, latency_ms: f32) -> f64 {
    beat + f64::from(latency_ms.max(0.0) / 1000.0 * bpm.max(1.0) / 60.0)
}

/// Turns a moment into effect layers for the patch's fixture kinds.
pub fn build(patch: &Patch, m: &Moment) -> Vec<Layer> {
    use crate::fixture::Kind;
    let of = |want: &[Kind]| -> Vec<usize> {
        (0..patch.fixtures.len()).filter(|&i| want.contains(&patch.fixtures[i].definition.kind)).collect()
    };
    let washes = of(&[Kind::Par, Kind::Dimmer, Kind::Other, Kind::Effect]);
    let bars = of(&[Kind::Bar]);
    let movers = of(&[Kind::MovingHead, Kind::Scanner]);
    let strobes = of(&[Kind::Strobe]);
    let smoke = of(&[Kind::Smoke]);
    let all: Vec<usize> = (0..patch.fixtures.len()).collect();
    let layer = |effect, fixtures: &[usize], amount: f32| Layer { effect, fixtures: fixtures.to_vec(), amount };
    let (a, b) = (hue(m.hue), hue(m.accent));
    let s = m.speed.max(0.05);
    let mut out = vec![layer(Effect::Color(a), &all, 1.0)];
    match m.family {
        Family::Mood => {
            out.push(layer(Effect::Color(b), &movers, 1.0));
            out.push(layer(
                Effect::Move { shape: Shape::Circle, size: 0.25, beats: 32.0 / s, spread: 1.0 },
                &movers,
                1.0,
            ));
            out.push(layer(Effect::Rainbow { bars: 16.0, spread: 0.2 }, &bars, 0.5));
        }
        Family::Pulse => {
            out.push(layer(Effect::Swap { a, b }, &washes, 1.0));
            out.push(layer(Effect::KickPulse { floor: 0.3 }, &washes, 1.0));
            out.push(layer(Effect::Chase { per_beat: s, bounce: true, color: b }, &bars, 1.0));
            out.push(layer(
                Effect::Move { shape: Shape::Eight, size: 0.4, beats: 16.0 / s, spread: 0.25 },
                &movers,
                1.0,
            ));
        }
        Family::Sweep => {
            out.push(layer(Effect::Color(b), &movers, 1.0));
            out.push(layer(Effect::Move { shape: Shape::Sweep, size: 0.8, beats: 8.0 / s, spread: 0.5 }, &movers, 1.0));
            out.push(layer(Effect::Rainbow { bars: 8.0 / s, spread: 1.0 }, &bars, 1.0));
            out.push(layer(Effect::KickPulse { floor: 0.5 }, &washes, 1.0));
        }
        Family::Hard => {
            out.push(layer(Effect::Rainbow { bars: 4.0, spread: 0.5 }, &washes, 1.0));
            out.push(layer(Effect::KickPulse { floor: 0.1 }, &washes, 1.0));
            out.push(layer(Effect::Chase { per_beat: 2.0 * s, bounce: false, color: [1.0; 3] }, &bars, 1.0));
            out.push(layer(
                Effect::Move { shape: Shape::Circle, size: 0.7, beats: 4.0 / s, spread: 0.5 },
                &movers,
                1.0,
            ));
            out.push(layer(Effect::BeatFlash { decay: 0.25 }, &strobes, 1.0));
        }
    }
    if m.ramp > 0.0 {
        out.push(layer(Effect::Chase { per_beat: 1.0 + 7.0 * m.ramp, bounce: true, color: b }, &washes, m.ramp));
        out.push(layer(Effect::Strobe { rate: m.ramp }, &strobes, (m.ramp * 2.0 - 1.0).max(0.0)));
        out.push(layer(Effect::Fog { level: 0.4 + 0.5 * m.ramp }, &smoke, 1.0));
    }
    if m.lyric && m.family != Family::Hard {
        out.push(layer(Effect::VocalGlow, &washes, 0.5));
    }
    if let Some((mix, since)) = m.mix {
        let fade = (1.0 - since / 16.0).clamp(0.0, 1.0) as f32;
        match mix {
            Mix::Start => {
                out.push(layer(Effect::Move { shape: Shape::Sweep, size: 0.5, beats: 8.0, spread: 1.0 }, &movers, fade))
            }
            Mix::BassSwap => out.push(layer(Effect::Swap { a: b, b: a }, &all, fade)),
            Mix::Drop | Mix::End => {}
        }
    }
    if m.hit > 0.0 {
        out.push(layer(Effect::Color([1.0; 3]), &all, m.hit * m.hit));
        out.push(layer(Effect::BeatFlash { decay: 1.0 }, &all, m.hit));
        out.push(layer(Effect::Strobe { rate: 1.0 }, &strobes, m.hit));
        out.push(layer(Effect::Fog { level: 0.3 }, &smoke, 1.0));
    }
    out
}

fn section_name(s: Section) -> &'static str {
    match s {
        Section::Intro => "intro",
        Section::Verse => "verse",
        Section::Build => "build",
        Section::Drop => "drop",
        Section::Break => "break",
        Section::Outro => "outro",
    }
}

fn section_of(n: &str) -> Option<Section> {
    Some(match n {
        "intro" => Section::Intro,
        "verse" => Section::Verse,
        "build" => Section::Build,
        "drop" => Section::Drop,
        "break" => Section::Break,
        "outro" => Section::Outro,
        _ => return None,
    })
}

fn mix_name(m: Mix) -> &'static str {
    match m {
        Mix::Start => "start",
        Mix::BassSwap => "bass",
        Mix::Drop => "drop",
        Mix::End => "end",
    }
}

fn mix_of(n: &str) -> Option<Mix> {
    Some(match n {
        "start" => Mix::Start,
        "bass" => Mix::BassSwap,
        "drop" => Mix::Drop,
        "end" => Mix::End,
        _ => return None,
    })
}

impl Script {
    /// The script as JSON, for saving next to the song's map.
    pub fn to_json(&self) -> String {
        use serde_json::json;
        let cues: Vec<_> = self
            .cues
            .iter()
            .map(|c| {
                let act = match c.act {
                    Act::Look { family, hue, accent, section, energy } => json!({
                        "look": family.name(), "hue": hue, "accent": accent,
                        "section": section_name(section), "energy": energy
                    }),
                    Act::Ramp => json!({ "ramp": true }),
                    Act::Blackout => json!({ "blackout": true }),
                    Act::Hit => json!({ "hit": true }),
                    Act::Lyric => json!({ "lyric": true }),
                    Act::Mix(m) => json!({ "mix": mix_name(m) }),
                };
                json!({ "beat": c.beat, "length": c.length, "act": act })
            })
            .collect();
        json!({ "edited": self.edited, "cues": cues }).to_string()
    }

    /// Reads a saved script; unknown cues are skipped.
    pub fn from_json(text: &str) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let num = |v: &serde_json::Value, k: &str| v.get(k).and_then(serde_json::Value::as_f64);
        let cues = v
            .get("cues")?
            .as_array()?
            .iter()
            .filter_map(|c| {
                let a = c.get("act")?;
                let act = if let Some(f) = a.get("look").and_then(|x| x.as_str()) {
                    Act::Look {
                        family: Family::of(f)?,
                        hue: num(a, "hue")? as f32,
                        accent: num(a, "accent")? as f32,
                        section: section_of(a.get("section")?.as_str()?)?,
                        energy: num(a, "energy")? as f32,
                    }
                } else if let Some(m) = a.get("mix").and_then(|x| x.as_str()) {
                    Act::Mix(mix_of(m)?)
                } else if a.get("ramp").is_some() {
                    Act::Ramp
                } else if a.get("blackout").is_some() {
                    Act::Blackout
                } else if a.get("hit").is_some() {
                    Act::Hit
                } else if a.get("lyric").is_some() {
                    Act::Lyric
                } else {
                    return None;
                };
                Some(Cue { beat: num(c, "beat")?, length: num(c, "length")?, act })
            })
            .collect();
        Some(Self { cues, edited: v.get("edited").and_then(serde_json::Value::as_bool).unwrap_or(false) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song() -> Song {
        let span = |start, end, section, energy| Span { start, end, section, energy };
        Song {
            bpm: 128.0,
            beats_per_bar: 4,
            genre: "techno".into(),
            spans: vec![
                span(0.0, 32.0, Section::Intro, 0.3),
                span(32.0, 64.0, Section::Build, 0.6),
                span(64.0, 128.0, Section::Drop, 0.95),
                span(128.0, 160.0, Section::Break, 0.2),
            ],
            lines: vec![(130.0, 138.0)],
            mixes: vec![(150.0, Mix::BassSwap)],
        }
    }

    fn patch() -> Patch {
        let mut p = Patch::default();
        p.add(crate::patch::tests::rgbw_par(), 0, 0, "Par".into());
        p
    }

    fn level(s: &Script, beat: f64) -> f32 {
        let song = song();
        let (m, show) = s.show(&patch(), &song, beat, 0.0, &Busk::default());
        let music = crate::fx::Music {
            beat,
            beats_per_bar: 4,
            section: m.section,
            energy: m.energy,
            kick: 0.5,
            vocal: 0.5,
            mix: None,
        };
        show.looks(1, &music)[0].dimmer
    }

    #[test]
    fn the_drop_lands_on_the_downbeat_after_a_breath_of_dark() {
        let s = Script::write(&song(), &Style::default());
        assert!(s.at(63.5).blackout);
        assert!(level(&s, 63.5) < 0.01);
        let m = s.at(64.0);
        assert!(!m.blackout && m.hit > 0.99 && m.section == Section::Drop);
        assert!(level(&s, 64.0) > 0.99);
    }

    #[test]
    fn a_build_ramps_and_a_break_slows() {
        let s = Script::write(&song(), &Style::default());
        let (early, late) = (s.at(34.0), s.at(62.0));
        assert!(late.ramp > early.ramp && late.speed > early.speed);
        let b = s.at(140.0);
        assert!(b.family == Family::Mood && b.speed < 0.5 && b.ramp == 0.0);
        assert!(s.at(132.0).lyric);
        assert_eq!(s.at(152.0).mix.map(|m| m.0), Some(Mix::BassSwap));
    }

    #[test]
    fn edits_snap_to_the_grid_and_survive_saving() {
        let mut s = Script::write(&song(), &Style::default());
        s.shift(0, 3.13, 0.25);
        s.insert(Cue { beat: 96.0, length: 1.0, act: Act::Blackout });
        assert!(s.edited && s.cues.iter().any(|c| c.beat == 3.25));
        let back = Script::from_json(&s.to_json()).unwrap();
        assert_eq!(back, s);
        assert!(back.at(96.5).blackout);
    }

    #[test]
    fn latency_runs_the_show_ahead() {
        assert!((lead_beat(10.0, 120.0, 500.0) - 11.0).abs() < 1e-9);
        let s = Script::write(&song(), &Style::default());
        let (m, _) = s.show(&patch(), &song(), 63.0, 500.0, &Busk::default());
        assert!(m.hit > 0.0, "half a second at 128 BPM reaches the drop");
    }
}
