//! A decoded set score (flow-train/data/recreate/SCHEMA.md) rebuilt on the engine: each layer on a deck of its
//! own, engines of [`NUM_DECKS`] decks run side by side for more layers, and each deck's post-fader output kept.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use djsugar_control::ControlRegistry;
use djsugar_engine::engine::{Command, Engine, EngineInput, MIX_CHANNELS, OUTPUT_CHANNELS};
use djsugar_engine::{
    deck_group, effect_group, effect_unit_group, eq_group, quick_effect_group, Track, FX_DECKS, NUM_DECKS,
};
use serde_json::Value;

/// What a layer plays of its song, in the order the per-stem renders are named.
pub const STEMS: [&str; 6] = ["full", "vocals", "drums", "bass", "other", "sample"];

/// The stem index the score's `samples` play as.
const SAMPLE_STEM: usize = 5;

/// The curves a layer can carry, in [`Layer::curves`] order, with the value each holds when absent (NaN: the
/// effect's own default is left alone).
const CURVES: [(&str, f64); 15] = [
    ("gain", 1.0),
    ("eq_low", 0.0),
    ("eq_mid", 0.0),
    ("eq_high", 0.0),
    ("filter", 0.0),
    ("echo", 0.0),
    ("reverb", 0.0),
    // Semitones on top of the layer's `pitch`, riding with the tempo: a key ramp inside a segment.
    ("pitch", 0.0),
    ("gate", 0.0),
    ("flanger", 0.0),
    ("phaser", 0.0),
    // Echo repeat time in beats (1/16 to 4, powers of two as the slot's beat switch has them).
    ("echo_time", f64::NAN),
    // Echo feedback, 0 to 1 (fx.echo Feedback).
    ("echo_feedback", f64::NAN),
    // Reverb decay, 0 to 1 (fx.reverb Decay).
    ("reverb_decay", f64::NAN),
    // Gate length in beats (1/16 to 1).
    ("gate_beats", f64::NAN),
];

/// The index of the `pitch` curve in [`CURVES`].
const PITCH: usize = 7;
const ECHO_TIME: usize = 11;
const ECHO_FEEDBACK: usize = 12;
const REVERB_DECAY: usize = 13;
const GATE_BEATS: usize = 14;

/// A hand on the deck's transport at mix second `t`, as the app's buttons and jog do it.
#[derive(Debug, PartialEq)]
pub enum Event {
    /// `[ChannelN],brake`: the deck slows to a stop over about `seconds`.
    Brake { t: f64, seconds: f64, factor: f64 },
    /// `[ChannelN],spinback`: the record is pulled back, then stops, over about `seconds`.
    Backspin { t: f64, seconds: f64, factor: f64 },
    /// `[ChannelN],scratch2`: the jog drives the deck at `rate` (song seconds a second, negative backwards) from
    /// the curve's first point to its last; then the deck is back where the segment has it (slip).
    Scratch { rate: Curve },
}

impl Event {
    fn span(&self) -> (f64, f64) {
        match self {
            Event::Brake { t, seconds, .. } | Event::Backspin { t, seconds, .. } => (*t, t + seconds),
            Event::Scratch { rate } => (rate.0.first().map_or(0.0, |p| p.0), rate.0.last().map_or(0.0, |p| p.0)),
        }
    }
}

/// The deck runs this much quieter and its output is scaled back up, so loud songs stay under the taps' soft clip.
const HEADROOM: f64 = 0.25;

/// The longest stretch rendered with one set of control values while a curve moves (the engine ramps each block).
const STEP: usize = 128;

/// The key shift the engine's stretcher reaches, in semitones either way.
const PITCH_RANGE: f64 = djsugar_engine::MAX_KEY_SHIFT;

/// A stretch of the song played from `song_t0` at `mix_t0` for `dur` mix seconds, `rate` song seconds a second at
/// its start, ramping in a straight line to `rate_end` at its end (a tempo ride inside the segment).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub song_t0: f64,
    pub mix_t0: f64,
    pub dur: f64,
    pub rate: f64,
    pub rate_end: f64,
}

impl Segment {
    fn end(&self) -> f64 {
        self.mix_t0 + self.dur
    }

    #[cfg(test)]
    fn rate_at(&self, t: f64) -> f64 {
        self.rate + (self.rate_end - self.rate) * ((t - self.mix_t0) / self.dur).clamp(0.0, 1.0)
    }

    /// The song second heard at `t`: the integral of the ramping rate.
    fn song_at(&self, t: f64) -> f64 {
        let x = t - self.mix_t0;
        self.song_t0 + x * (self.rate + (self.rate_end - self.rate) * x / (2.0 * self.dur))
    }

    fn ramps(&self) -> bool {
        self.rate_end != self.rate
    }
}

/// Mix seconds and values, linear between points and held past the ends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Curve(Vec<(f64, f64)>);

impl Curve {
    pub fn at(&self, t: f64) -> Option<f64> {
        let p = &self.0;
        let i = p.partition_point(|q| q.0 <= t);
        match (i.checked_sub(1).map(|k| p[k]), p.get(i)) {
            (Some((t0, v0)), Some(&(t1, v1))) => Some(v0 + (v1 - v0) * (t - t0) / (t1 - t0)),
            (Some(q), None) | (None, Some(&q)) => Some(q.1),
            (None, None) => None,
        }
    }

    fn moves(&self) -> bool {
        self.0.windows(2).any(|w| w[0].1 != w[1].1)
    }

    fn read(v: Option<&Value>) -> Curve {
        let mut p: Vec<(f64, f64)> = v
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|q| Some((q.get(0)?.as_f64()?, q.get(1)?.as_f64()?)))
            .collect();
        p.sort_by(|a, b| a.0.total_cmp(&b.0));
        p.dedup_by(|b, a| b.0 <= a.0);
        Curve(p)
    }
}

#[derive(Debug)]
pub struct Layer {
    /// The audio the deck plays: the song, or its separated stem.
    pub file: PathBuf,
    /// Index into [`STEMS`].
    pub stem: usize,
    pub segments: Vec<Segment>,
    /// Semitones, through the key lock's stretcher.
    pub pitch: f64,
    pub curves: [Curve; CURVES.len()],
    /// Crossfader side, as `[ChannelN],orientation`: 0 left, 1 through (not on the crossfader), 2 right.
    pub orientation: f64,
    pub events: Vec<Event>,
}

impl Layer {
    fn value(&self, curve: usize, t: f64) -> f64 {
        self.curves[curve].at(t).unwrap_or(CURVES[curve].1)
    }

    /// The segment playing at `t`.
    fn playing(&self, t: f64) -> Option<usize> {
        let i = self.segments.partition_point(|s| s.mix_t0 <= t);
        i.checked_sub(1).filter(|&k| t < self.segments[k].end())
    }
}

#[derive(Debug)]
pub struct Score {
    pub rate: u32,
    pub seconds: f64,
    pub layers: Vec<Layer>,
    /// `[Master],crossfader`, -1 (left) to 1 (right); 0 when absent.
    pub crossfader: Curve,
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

fn layer(v: &Value, dir: &Path) -> Result<Vec<Layer>, String> {
    let file = v.get("file").and_then(Value::as_str).ok_or("a layer without \"file\"")?;
    let stem_name = v.get("stem").and_then(Value::as_str).unwrap_or("full");
    let stem = STEMS.iter().position(|s| *s == stem_name).ok_or(format!("unknown stem \"{stem_name}\""))?;
    let mut segments = Vec::new();
    for s in v.get("segments").and_then(Value::as_array).into_iter().flatten() {
        let n = |i: usize| s.get(i).and_then(Value::as_f64).ok_or(format!("{file}: a segment is 4 or 5 numbers"));
        let rate = n(3)?;
        let rate_end = s.get(4).map_or(Ok(rate), |_| n(4))?;
        let seg = Segment { song_t0: n(0)?, mix_t0: n(1)?, dur: n(2)?, rate, rate_end };
        // A rate below 0 plays the stretch backwards (a reverse); both ends run the same way.
        let fine = |r: f64| r != 0.0 && r.abs() <= 2.0 && (r > 0.0) == (seg.rate > 0.0);
        if !fine(seg.rate) || !fine(seg.rate_end) || seg.dur <= 0.0 || seg.song_t0 < 0.0 {
            return Err(format!(
                "{file}: segment {seg:?} needs dur > 0, song_t0 >= 0 and rates in [-2, 0) or (0, 2], one way"
            ));
        }
        segments.push(seg);
    }
    segments.sort_by(|a, b| a.mix_t0.total_cmp(&b.mix_t0));
    let pitch = num(v, "pitch").unwrap_or(0.0);
    if pitch.abs() > PITCH_RANGE {
        return Err(format!("{file}: pitch {pitch} is past the engine's {PITCH_RANGE} semitones"));
    }
    let none = Value::Null;
    let curves = v.get("curves").unwrap_or(&none);
    let curves = CURVES.map(|(name, _)| Curve::read(curves.get(name)));
    if !curves[9].0.is_empty() && !curves[10].0.is_empty() {
        return Err(format!("{file}: flanger and phaser share the deck's last effect slot; use one per layer"));
    }
    let orientation = match v.get("xfader") {
        None => 1.0,
        Some(Value::String(s)) => match s.as_str() {
            "left" | "L" => 0.0,
            "right" | "R" => 2.0,
            "through" | "center" | "C" => 1.0,
            _ => return Err(format!("{file}: xfader \"{s}\" is not left, right or through")),
        },
        Some(x) => x.as_f64().filter(|o| [0.0, 1.0, 2.0].contains(o)).ok_or(format!("{file}: xfader {x}"))?,
    };
    let mut events = Vec::new();
    for e in v.get("events").and_then(Value::as_array).into_iter().flatten() {
        let kind = e.get("type").and_then(Value::as_str).unwrap_or("");
        let t = num(e, "t");
        let seconds = num(e, "seconds").unwrap_or(1.0).clamp(0.05, 30.0);
        events.push(match (kind, t) {
            ("brake", Some(t)) => Event::Brake { t, seconds, factor: djsugar_engine::ramp::brake_factor(seconds) },
            ("backspin", Some(t)) => {
                Event::Backspin { t, seconds, factor: djsugar_engine::ramp::spinback_factor(seconds) }
            }
            ("scratch", _) => {
                let rate = Curve::read(e.get("rate"));
                if rate.0.len() < 2 || rate.0.iter().any(|p| p.1.abs() > 100.0) {
                    return Err(format!("{file}: a scratch needs 2+ rate points within +-100"));
                }
                Event::Scratch { rate }
            }
            _ => return Err(format!("{file}: event {e} is not a brake, backspin or scratch with a time")),
        });
    }
    events.sort_by(|a, b| a.span().0.total_cmp(&b.span().0));
    let path = Path::new(file);
    let file: PathBuf = if path.is_absolute() { path.into() } else { dir.join(path) };
    // Overlapping segments (a stab over the song's own run) each take the first lane free when they start: a deck
    // more with the same file and curves, only where they overlap.
    let mut lanes: Vec<Vec<Segment>> = Vec::new();
    for seg in segments {
        match lanes.iter_mut().find(|l| l.last().is_none_or(|p| seg.mix_t0 >= p.end() - 1e-9)) {
            Some(l) => l.push(seg),
            None => lanes.push(vec![seg]),
        }
    }
    Ok(lanes
        .into_iter()
        .enumerate()
        .map(|(i, segments)| Layer {
            file: file.clone(),
            stem,
            segments,
            pitch,
            curves: curves.clone(),
            orientation,
            events: if i == 0 { std::mem::take(&mut events) } else { Vec::new() },
        })
        .collect())
}

/// The score's `samples` (sampler pad one-shots: {file, t, gain?, seconds?}) as layers, one per file and run of
/// triggers that don't overlap, played through on the crossfader.
fn samples(v: &Value, dir: &Path) -> Result<Vec<Layer>, String> {
    let mut hits: Vec<(String, f64, f64, f64)> = Vec::new();
    for x in v.get("samples").and_then(Value::as_array).into_iter().flatten() {
        let file = x.get("file").and_then(Value::as_str).ok_or("a sample without \"file\"")?;
        let t = num(x, "t").ok_or(format!("sample {file} without \"t\""))?;
        let dur = num(x, "seconds").unwrap_or(4.0);
        if t < 0.0 || dur <= 0.0 {
            return Err(format!("sample {file} at {t} for {dur} s"));
        }
        hits.push((file.to_string(), t, dur, num(x, "gain").unwrap_or(1.0).clamp(0.0, 4.0)));
    }
    hits.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut out: Vec<Layer> = Vec::new();
    for (file, t, dur, gain) in hits {
        let path = Path::new(&file);
        let path = if path.is_absolute() { path.into() } else { dir.join(path) };
        let free = out.iter_mut().find(|l| l.file == path && l.segments.last().is_none_or(|s| s.end() <= t + 1e-9));
        let l = match free {
            Some(l) => l,
            None => {
                out.push(Layer {
                    file: path,
                    stem: SAMPLE_STEM,
                    segments: Vec::new(),
                    pitch: 0.0,
                    curves: Default::default(),
                    orientation: 1.0,
                    events: Vec::new(),
                });
                out.last_mut().unwrap()
            }
        };
        l.segments.push(Segment { song_t0: 0.0, mix_t0: t, dur, rate: 1.0, rate_end: 1.0 });
        l.curves[0].0.extend([(t, gain), (t + dur - 1e-4, gain)]);
    }
    Ok(out)
}

/// Reads a score; relative file names are taken from `dir`, the score's folder.
pub fn parse(json: &str, dir: &Path) -> Result<Score, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| format!("score: {e}"))?;
    let layers = v
        .get("layers")
        .and_then(Value::as_array)
        .ok_or("a score without \"layers\"")?
        .iter()
        .map(|l| layer(l, dir))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let mut layers = layers;
    layers.extend(samples(&v, dir)?);
    let end = layers.iter().flat_map(|l| &l.segments).map(Segment::end).fold(0.0, f64::max);
    Ok(Score {
        rate: num(&v, "rate").unwrap_or(44_100.0) as u32,
        seconds: num(&v, "seconds").unwrap_or(end),
        layers,
        crossfader: Curve::read(v.get("crossfader")),
    })
}

/// One engine and its registry, playing up to [`NUM_DECKS`] layers.
struct Rig {
    reg: Arc<ControlRegistry>,
    engine: Box<Engine>,
    input: EngineInput,
    buf: Vec<f32>,
}

impl Rig {
    fn put(&self, group: &str, item: &str, v: f64) {
        match self.reg.get(group, item) {
            Some(c) => c.set(v),
            None => eprintln!("no control [{group}],{item}"),
        }
    }
}

/// Where a layer plays: its rig, its deck there, and the segment it played last.
struct Seat {
    rig: usize,
    deck: usize,
    playing: Option<usize>,
    /// Song seconds the deck is at, as far as the score knows.
    at: f64,
    /// Events already started (brakes, backspins), and whether the jog holds the deck (a scratch).
    fired: Vec<bool>,
    scratching: bool,
}

/// The slots of a deck's own effect unit (echo, reverb, gate, then flanger or phaser), with the curve of each.
const SENDS: [(usize, usize, &str); 5] =
    [(0, 5, "Echo"), (1, 6, "Reverb"), (2, 8, "Gate"), (3, 9, "Flanger"), (3, 10, "Phaser")];

/// Loads every layer and sets the mixer flat: no auto gain, no crossfader, the taps after the faders.
fn seat(score: &Score, tracks: &[Arc<Track>]) -> Result<(Vec<Rig>, Vec<Seat>), String> {
    let rate = f64::from(score.rate);
    // A layer with an echo or reverb send needs a deck with an effect unit of its own; the others take the rest.
    let mut free: Vec<[bool; NUM_DECKS]> = Vec::new();
    let mut seats = Vec::with_capacity(score.layers.len());
    for l in &score.layers {
        let fx = SENDS.iter().any(|&(_, curve, _)| !l.curves[curve].0.is_empty());
        let decks = if fx { 0..FX_DECKS } else { 0..NUM_DECKS };
        let open = free.iter().enumerate().find_map(|(r, f)| decks.clone().rev().find(|&d| f[d]).map(|d| (r, d)));
        let (rig, deck) = open.unwrap_or_else(|| {
            free.push([true; NUM_DECKS]);
            (free.len() - 1, decks.end - 1)
        });
        free[rig][deck] = false;
        seats.push(Seat { rig, deck, playing: None, at: -1.0, fired: vec![false; l.events.len()], scratching: false });
    }
    let mut rigs: Vec<Rig> = free
        .iter()
        .map(|_| {
            let reg = ControlRegistry::new();
            let (engine, input) = Engine::new(&reg, rate);
            Rig { reg, engine: Box::new(engine), input, buf: Vec::new() }
        })
        .collect();
    for (s, t) in seats.iter().zip(tracks) {
        rigs[s.rig]
            .input
            .send(Command::Load { deck: s.deck, track: Arc::clone(t) })
            .map_err(|_| "the engine took no load")?;
    }
    // Loading resets each deck's EQ and effects, so the settings come after it.
    for r in &mut rigs {
        r.put("[ReplayGain]", "ReplayGainEnabled", 0.0);
        r.put("[Master]", "deck_tap", 2.0);
        r.buf.resize(512 * OUTPUT_CHANNELS, 0.0);
        for _ in 0..4 {
            r.engine.process(&mut r.buf, OUTPUT_CHANNELS);
        }
    }
    for (s, l) in seats.iter().zip(&score.layers) {
        let r = &rigs[s.rig];
        let ch = deck_group(s.deck);
        for (item, v) in [
            ("orientation", l.orientation),
            ("volume", 1.0),
            ("rateRange", 1.0),
            ("rate", 0.0),
            ("sync_enabled", 0.0),
            ("quantize", 0.0),
        ] {
            r.put(&ch, item, v);
        }
        r.put(&ch, "keylock", f64::from(u8::from(l.pitch != 0.0 || !l.curves[PITCH].0.is_empty())));
        r.put(&ch, "pitch", l.pitch);
        // A stage none of the layer's curves move is switched off, so the layer plays exactly as its file.
        let used = |c: &[usize]| f64::from(u8::from(c.iter().any(|&k| !l.curves[k].0.is_empty())));
        r.put(&eq_group(s.deck), "enabled", used(&[1, 2, 3]));
        r.put(&quick_effect_group(s.deck), "enabled", used(&[4]));
        let unit = effect_unit_group(s.deck);
        r.put(&unit, "mix", 1.0);
        r.put(&unit, &format!("group_{ch}_enable"), used(&SENDS.map(|(_, c, _)| c)));
        for (slot, curve, effect) in SENDS {
            let kind = djsugar_engine::AVAILABLE_EFFECTS.iter().position(|e| *e == effect).ok_or("no such effect")?;
            let used = !l.curves[curve].0.is_empty();
            // Slot 3 is the flanger's or the phaser's: the one the layer leaves empty doesn't unload the other.
            if used || !(slot == 3 && SENDS.iter().any(|&(o, c, _)| o == 3 && c != curve && !l.curves[c].0.is_empty()))
            {
                r.put(&effect_group(s.deck, slot), "loaded_effect", if used { (kind + 1) as f64 } else { 0.0 });
            }
        }
    }
    Ok((rigs, seats))
}

/// Sets a layer's deck for the stretch ending at `t`: its transport when a segment starts or ends at `from`, its
/// curves at `t` (the engine ramps to them over the stretch).
fn steer(r: &Rig, s: &mut Seat, l: &Layer, duration: f64, from: f64, t: f64) {
    let ch = deck_group(s.deck);
    let now = l.playing(from);
    if now != s.playing {
        match now.map(|k| l.segments[k]) {
            Some(seg) => {
                let at = seg.song_at(from);
                if (at - s.at).abs() > 1e-3 || s.playing.is_none() {
                    r.put(&ch, "playposition", at / duration);
                }
                r.put(&ch, "play", 1.0);
            }
            None => r.put(&ch, "play", 0.0),
        }
        s.playing = now;
    }
    if let Some(k) = s.playing {
        let seg = l.segments[k];
        // The rate over the stretch is its mean, so the deck lands where the ramp's integral says.
        let mean = (seg.song_at(t) - seg.song_at(from)) / (t - from).max(1e-9);
        r.put(&ch, "reverse", f64::from(u8::from(seg.rate < 0.0)));
        r.put(&ch, "rate", mean.abs() - 1.0);
        s.at = seg.song_at(t);
    }
    if !l.curves[PITCH].0.is_empty() {
        r.put(&ch, "pitch", (l.pitch + l.value(PITCH, t)).clamp(-PITCH_RANGE, PITCH_RANGE));
    }
    let db = |c: usize| 10f64.powf(l.value(c, t) / 20.0).min(4.0);
    r.put(&ch, "pregain", (l.value(0, t) * HEADROOM).clamp(0.0, 4.0));
    for (k, c) in [1, 2, 3].into_iter().enumerate() {
        r.put(&eq_group(s.deck), &format!("parameter{}", k + 1), db(c));
    }
    r.put(&quick_effect_group(s.deck), "super1", 0.5 + 0.5 * l.value(4, t).clamp(-1.0, 1.0));
    for (slot, curve, _) in SENDS {
        if l.curves[curve].0.is_empty() {
            continue;
        }
        let group = effect_group(s.deck, slot);
        let v = l.value(curve, t).clamp(0.0, 1.0);
        r.put(&group, "enabled", f64::from(u8::from(v > 0.0)));
        r.put(&group, "meta", v);
        // The effect's own knobs: echo time and feedback, reverb decay, gate length. Loading the effect resets
        // them, so they are set on every stretch.
        let own = |c: usize| Some(l.value(c, t)).filter(|x| x.is_finite());
        match curve {
            5 => {
                if let Some(b) = own(ECHO_TIME) {
                    r.put(&group, "beats", b.clamp(1.0 / 16.0, 4.0));
                }
                if let Some(f) = own(ECHO_FEEDBACK) {
                    r.put(&group, "parameter2", f.clamp(0.0, 1.0));
                }
            }
            6 => {
                if let Some(d) = own(REVERB_DECAY) {
                    r.put(&group, "parameter1", d.clamp(0.0, 1.0));
                }
            }
            8 => {
                if let Some(b) = own(GATE_BEATS) {
                    r.put(&group, "beats", b.clamp(1.0 / 16.0, 1.0));
                }
            }
            _ => {}
        }
    }
    // Transport hands: brakes and backspins start once; a scratch holds the jog, then lets the deck slip back.
    for (k, e) in l.events.iter().enumerate() {
        let (a, b) = e.span();
        match e {
            Event::Brake { factor, .. } | Event::Backspin { factor, .. } => {
                if !s.fired[k] && from >= a - 1e-9 && from < b {
                    s.fired[k] = true;
                    let item = if matches!(e, Event::Brake { .. }) { "brake" } else { "spinback" };
                    r.put(&ch, item, *factor);
                }
            }
            Event::Scratch { rate } => {
                if from >= a && from < b {
                    r.put(&ch, "scratch2_enable", 1.0);
                    r.put(&ch, "scratch2", rate.at(from).unwrap_or(0.0));
                    s.scratching = true;
                } else if s.scratching && from >= b && from < b + 0.5 {
                    s.scratching = false;
                    r.put(&ch, "scratch2_enable", 0.0);
                    r.put(&ch, "scratch2", 0.0);
                    if let Some(seg) = s.playing.map(|k| l.segments[k]) {
                        r.put(&ch, "playposition", seg.song_at(from) / duration);
                    }
                }
            }
        }
    }
}

/// Renders the score, handing `sink` each stretch as every layer's own stereo frames, in layer order.
pub fn render(
    score: &Score,
    tracks: &[Arc<Track>],
    mut sink: impl FnMut(&[Vec<[f32; 2]>]) -> Result<(), String>,
) -> Result<(), String> {
    let (mut rigs, mut seats) = seat(score, tracks)?;
    let rate = f64::from(score.rate);
    let frame = |t: f64| (t * rate).round() as usize;
    let mut edges: Vec<usize> =
        score.layers.iter().flat_map(|l| &l.segments).flat_map(|s| [frame(s.mix_t0), frame(s.end())]).collect();
    edges.extend(score.layers.iter().flat_map(|l| &l.events).flat_map(|e| {
        let (a, b) = e.span();
        [frame(a), frame(b)]
    }));
    let frames = frame(score.seconds);
    edges.push(frames);
    edges.sort_unstable();
    edges.dedup();
    let moving = score.crossfader.moves()
        || score.layers.iter().any(|l| {
            l.curves.iter().any(Curve::moves) || l.segments.iter().any(Segment::ramps) || !l.events.is_empty()
        });
    let late = djsugar_engine::dsp::Limiter::new(rate, 1.0).latency();
    let mut out: Vec<Vec<[f32; 2]>> = vec![Vec::new(); score.layers.len()];
    let (mut f, mut dropped) = (0, 0);
    while f < frames + late {
        let edge = edges.iter().copied().find(|&e| e > f).unwrap_or(usize::MAX);
        let n = edge.min(f + if moving { STEP } else { 4096 }).min(frames + late) - f;
        let (from, t) = (f as f64 / rate, (f + n) as f64 / rate);
        for ((s, l), track) in seats.iter_mut().zip(&score.layers).zip(tracks) {
            steer(&rigs[s.rig], s, l, track.duration.max(1e-3), from, t);
        }
        if let Some(x) = score.crossfader.at(t) {
            for r in &rigs {
                r.put("[Master]", "crossfader", x.clamp(-1.0, 1.0));
            }
        }
        for r in &mut rigs {
            r.buf.resize(n * OUTPUT_CHANNELS, 0.0);
            r.engine.process(&mut r.buf, OUTPUT_CHANNELS);
        }
        let skip = late.saturating_sub(dropped).min(n);
        dropped += skip;
        for (s, o) in seats.iter().zip(&mut out) {
            o.clear();
            let at = MIX_CHANNELS + 2 * s.deck;
            o.extend(
                rigs[s.rig]
                    .buf
                    .as_chunks::<OUTPUT_CHANNELS>()
                    .0
                    .iter()
                    .skip(skip)
                    .map(|x| [x[at], x[at + 1]].map(|v| v / HEADROOM as f32)),
            );
        }
        sink(&out)?;
        f += n;
    }
    for r in &mut rigs {
        r.input.collect_garbage();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_score_reads_layers_with_jumps_and_curves() {
        let s = parse(
            r#"{"rate": 48000, "layers": [{"file": "a.flac", "stem": "vocals", "pitch": -1,
            "segments": [[30, 8, 4, 1.02], [10, 0, 8, 1.0], [30, 12, 2, 1.02]],
            "curves": {"gain": [[0, 0], [2, 1]], "filter": [[5, -1]]}}]}"#,
            Path::new("/sets/x"),
        )
        .unwrap();
        let l = &s.layers[0];
        assert_eq!((s.rate, s.seconds, l.stem, l.pitch), (48_000, 14.0, 1, -1.0));
        assert_eq!(l.file, Path::new("/sets/x/a.flac"));
        assert_eq!(l.segments[0].mix_t0, 0.0);
        assert_eq!(
            (l.playing(7.9), l.playing(8.0), l.playing(13.9), l.playing(14.0)),
            (Some(0), Some(1), Some(2), None)
        );
        assert!((l.segments[1].song_at(10.0) - 32.04).abs() < 1e-9);
        assert_eq!((l.value(0, 1.0), l.value(0, 9.0), l.value(4, 0.0), l.value(1, 3.0)), (0.5, 1.0, -1.0, 0.0));
    }

    #[test]
    fn overlapping_segments_take_a_deck_more_and_reversed_play_is_read() {
        let dir = Path::new(".");
        let one = |seg: &str| parse(&format!(r#"{{"layers": [{{"file": "a", "segments": {seg}}}]}}"#), dir);
        assert_eq!(one("[[0, 0, 4, 1], [10, 3, 4, 1], [20, 8, 1, 1]]").unwrap().layers.len(), 2);
        assert!(one("[[8, 0, 4, -1]]").is_ok());
        assert!(one("[[8, 0, 4, -1, 1]]").is_err());
        assert_eq!(one("[[0, 0, 4, 1], [10, 4, 4, 1]]").unwrap().layers.len(), 1);
        assert!(one("[[0, 0, 4, 1, 2.5]]").is_err());
    }

    #[test]
    fn a_ramping_segment_lands_where_its_rate_integrates_to() {
        let s = parse(r#"{"layers": [{"file": "a", "segments": [[10, 0, 4, 1.0, 1.5]], "curves": {"pitch": [[0, 0], [4, 12]]}}]}"#, Path::new("."))
            .unwrap();
        let (seg, l) = (s.layers[0].segments[0], &s.layers[0]);
        assert!(seg.ramps() && (seg.rate_at(2.0) - 1.25).abs() < 1e-9);
        // 4 s from 1.0 to 1.5: 5 song seconds.
        assert!((seg.song_at(4.0) - 15.0).abs() < 1e-9);
        assert_eq!(l.value(PITCH, 2.0), 6.0);
    }

    #[test]
    fn a_score_reads_dj_hands_samples_and_the_crossfader() {
        let s = parse(
            r#"{"crossfader": [[0, -1], [4, 1]],
            "layers": [{"file": "a", "xfader": "left", "segments": [[0, 0, 20, 1]],
              "curves": {"gate": [[2, 0.8]], "phaser": [[3, 0.5]], "echo_time": [[0, 0.75]], "reverb_decay": [[0, 0.9]]},
              "events": [{"type": "scratch", "rate": [[9, 1], [9.2, -2], [9.4, 1]]},
                         {"type": "brake", "t": 18, "seconds": 2}, {"type": "backspin", "t": 12, "seconds": 1}]}],
            "samples": [{"file": "horn.wav", "t": 1, "seconds": 2}, {"file": "horn.wav", "t": 2, "gain": 0.5},
                        {"file": "horn.wav", "t": 8}]}"#,
            Path::new("/s"),
        )
        .unwrap();
        let l = &s.layers[0];
        assert_eq!((l.orientation, s.crossfader.at(2.0)), (0.0, Some(0.0)));
        assert_eq!((l.value(8, 2.5), l.value(10, 0.0), l.value(ECHO_TIME, 1.0)), (0.8, 0.5, 0.75));
        assert!(l.value(ECHO_FEEDBACK, 1.0).is_nan());
        let spans: Vec<_> = l.events.iter().map(Event::span).collect();
        assert_eq!(spans, [(9.0, 9.4), (12.0, 13.0), (18.0, 20.0)]);
        assert!(matches!(l.events[2], Event::Brake { factor, .. } if factor > 0.0));
        // The second horn overlaps the first: a layer of its own; the third fits back on the first.
        let horns: Vec<_> = s.layers[1..].iter().map(|l| (l.stem, l.segments.len())).collect();
        assert_eq!(horns, [(SAMPLE_STEM, 2), (SAMPLE_STEM, 1)]);
        assert_eq!((s.layers[2].value(0, 3.0), s.seconds), (0.5, 20.0));
    }

    #[test]
    fn flanger_with_phaser_and_a_bad_scratch_are_refused() {
        let one = |extra: &str| {
            parse(&format!(r#"{{"layers": [{{"file": "a", "segments": [[0, 0, 4, 1]], {extra}}}]}}"#), Path::new("."))
        };
        assert!(one(r#""curves": {"flanger": [[0, 1]], "phaser": [[0, 1]]}"#).unwrap_err().contains("slot"));
        assert!(one(r#""events": [{"type": "scratch", "rate": [[1, 1]]}]"#).is_err());
        assert!(one(r#""events": [{"type": "brake"}]"#).is_err());
        assert!(one(r#""xfader": "up""#).is_err());
    }

    #[test]
    fn every_send_rides_its_own_curve() {
        let names: Vec<&str> = SENDS.iter().map(|&(_, c, _)| CURVES[c].0).collect();
        assert_eq!(names, ["echo", "reverb", "gate", "flanger", "phaser"]);
    }
}
