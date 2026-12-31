//! The project's file: JSON of a numbered format, older ones read and brought up to it. Written whole beside itself
//! first, so a full disk or a crash leaves the file that was there.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use djsugar_studio::automation::Ease;
use djsugar_studio::figure::{self, Arp, Does, Spread, Strum};
use djsugar_studio::fx::PluginRef;
use djsugar_studio::instrument::InstrumentSpec;
use djsugar_studio::instrument::presets::PRESETS;
use djsugar_studio::instrument::shape;
use djsugar_studio::param::{ParamId, STRIP_GAIN, Slot};
use serde_json::{Value, json};

use super::devices::{SHIFT, To, Zone};
use super::pulse;
use super::rack::{
    Channel, DRUMS, Hit, Layering, MOST_STEPS, MidiOut, Note, OWN_KEYS, Pattern, Play, Run, Sound, Voicing,
};
use super::song::{CURVES, Clip, Kind, Point, Track};
use super::strips::{Ear, MIXES, Mix, NOWHERE, Strip};
use super::{Arrangement, COLOURS, Marker, NOTE_COLOURS, PPQ, Project, SCALES, STEP, sound, tables};

/// The newest format this build reads: 2 has automation of any knob, tracks, and slots by effect name; 3 the ready
/// kits' drums and all else pads were given with them, which builds before it would leave out.
pub const VERSION: u64 = 3;

/// Why a project was not opened.
#[derive(Debug, PartialEq, Eq)]
pub enum LoadError {
    Read(String),
    /// Not a project's file.
    Other,
    /// Written by a newer build.
    Newer(u64),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Read(e) => f.write_str(e),
            Self::Other => f.write_str("it is not a Create project"),
            Self::Newer(_) => f.write_str("it was saved by a newer DJ Sugar"),
        }
    }
}

/// Looks into a file's object, with what stands in for a value that is missing or odd.
trait Look {
    fn num(&self, k: &str, or: f32) -> f32;
    fn int(&self, k: &str) -> u64;
    fn text(&self, k: &str) -> String;
    fn on(&self, k: &str) -> bool;
    fn list(&self, k: &str) -> &[Value];
    fn colour(&self) -> u8;
}

impl Look for Value {
    fn num(&self, k: &str, or: f32) -> f32 {
        self.get(k).and_then(Value::as_f64).map_or(or, |x| x as f32)
    }

    fn int(&self, k: &str) -> u64 {
        self.get(k).and_then(Value::as_u64).unwrap_or(0)
    }

    fn text(&self, k: &str) -> String {
        self.get(k).and_then(Value::as_str).unwrap_or_default().to_owned()
    }

    fn on(&self, k: &str) -> bool {
        self.get(k).and_then(Value::as_bool).unwrap_or(false)
    }

    fn list(&self, k: &str) -> &[Value] {
        self.get(k).and_then(Value::as_array).map_or(&[], Vec::as_slice)
    }

    fn colour(&self) -> u8 {
        self.int("colour").min(COLOURS.len() as u64 - 1) as u8
    }
}

fn whole(v: &Value) -> Option<u32> {
    v.as_u64().map(|x| x.min(u64::from(u32::MAX)) as u32)
}

/// Item `i` of a list of whole numbers, within `a..=b`; `or` when it is missing.
fn item(v: &Value, i: usize, or: i64, (a, b): (i64, i64)) -> i64 {
    v.get(i).and_then(Value::as_i64).unwrap_or(or).clamp(a, b)
}

fn list<T>(of: &[T], f: impl Fn(&T) -> Value) -> Value {
    Value::Array(of.iter().map(f).collect())
}

impl Sound {
    fn to_json(&self) -> Value {
        match self {
            Sound::Drum(n) => json!({"drum": n}),
            Sound::Synth { wave, attack, release, glide } => {
                json!({"wave": wave, "attack": attack, "release": release, "glide": glide})
            }
            Sound::Bass808 => json!({"808": true}),
            Sound::Sample(p, e) if e.is_plain() => json!({"sample": p.to_string_lossy()}),
            Sound::Sample(p, e) => json!({"sample": p.to_string_lossy(), "edit": e.to_json()}),
            Sound::Kit(k) => json!({"kit": k}),
            Sound::Zones(m) => json!({"zones": m}),
            Sound::Multi(p, n) => json!({"multi": p.to_string_lossy(), "of": n}),
            Sound::Table(p) => json!({"table": p.to_string_lossy()}),
            Sound::Wave(w) => json!({"wavetable": tables::to_text(w)}),
            Sound::Partials(p) => json!({"partials": p.to_string_lossy()}),
            Sound::Grains(p) => json!({"grains": p.to_string_lossy()}),
            Sound::Preset(n) => json!({"preset": PRESETS[usize::from(*n).min(PRESETS.len() - 1)].name}),
            Sound::Studio(spec) => json!({"studio": spec}),
            Sound::Plugin(p) => json!({"plugin": p}),
            Sound::Midi(m) => {
                json!({"midi": {"port": m.port, "channel": m.channel, "program": m.program, "bank": m.bank, "knobs": m.controls}})
            }
        }
    }

    fn from_json(v: &Value) -> Self {
        if let Some(p) = v.get("sample").and_then(Value::as_str) {
            Sound::Sample(p.into(), v.get("edit").map(sound::Edit::from_json).unwrap_or_default())
        } else if let Some(k) = v.get("kit") {
            Sound::Kit(serde_json::from_value(k.clone()).unwrap_or_default())
        } else if let Some(m) = v.get("zones") {
            Sound::Zones(serde_json::from_value(m.clone()).unwrap_or_default())
        } else if let Some(p) = v.get("multi").and_then(Value::as_str) {
            Sound::Multi(p.into(), v.int("of") as u16)
        } else if let Some(p) = v.get("table").and_then(Value::as_str) {
            Sound::Table(p.into())
        } else if let Some(cycles) = v.get("wavetable") {
            Sound::Wave(Arc::new(tables::from_text(cycles).unwrap_or_default()))
        } else if let Some(p) = v.get("partials").and_then(Value::as_str) {
            Sound::Partials(p.into())
        } else if let Some(p) = v.get("grains").and_then(Value::as_str) {
            Sound::Grains(p.into())
        } else if let Some(name) = v.get("preset").and_then(Value::as_str) {
            Sound::Preset(PRESETS.iter().position(|p| p.name == name).unwrap_or(0) as u16)
        } else if let Some(spec) =
            v.get("studio").and_then(|s| serde_json::from_value::<InstrumentSpec>(s.clone()).ok())
        {
            Sound::Studio(spec)
        } else if let Some(p) = v.get("plugin").and_then(|p| serde_json::from_value::<PluginRef>(p.clone()).ok()) {
            Sound::Plugin(p)
        } else if let Some(m) = v.get("midi") {
            let small = |k: &str| m.get(k).and_then(Value::as_u64);
            Sound::Midi(MidiOut {
                port: m.text("port"),
                channel: m.int("channel").min(15) as u8,
                program: small("program").map(|n| n.min(127) as u8),
                bank: small("bank").map(|n| n.min(16_383) as u16),
                controls: match m.get("knobs") {
                    Some(_) => m.list("knobs").iter().filter_map(control).collect(),
                    // Kept before it had any: those a new one has.
                    None => MidiOut::on("").controls,
                },
            })
        } else if v.get("wave").is_some() {
            Sound::Synth {
                wave: v.int("wave") as u8,
                attack: v.int("attack") as u16,
                release: v.int("release") as u16,
                glide: v.get("glide").and_then(Value::as_u64).unwrap_or(80) as u16,
            }
        } else if v.get("808").is_some() {
            Sound::Bass808
        } else {
            Sound::Drum(v.int("drum").min(DRUMS.len() as u64 - 1) as u8)
        }
    }
}

impl Play {
    fn to_json(self) -> Value {
        json!({
            "arp": self.arp.name(), "arp_step": self.arp_step, "octaves": self.octaves, "echoes": self.echoes,
            "echo_step": self.echo_step, "echo_fall": self.echo_fall, "echo_pitch": self.echo_pitch, "gate": self.gate,
            "cut": self.cut, "mono": self.mono, "swing": self.swing, "shift": self.shift, "chord": self.chord_name(),
            "voices": self.voices,
            "glide": self.glide, "root": self.root, "track": self.track, "track_mid": self.track_mid,
            "voicing": self.voicing.to_json(), "run": self.run.to_json(),
            "follow": self.follow, "keys": [self.keys.0, self.keys.1], "layering": self.layering.name(),
            "own": self.own,
        })
    }

    fn from_json(v: &Value) -> Self {
        let (d, arp, chord) = (Play::default(), v.text("arp"), v.text("chord"));
        let int = |k: &str, or: i64, a: i64, b: i64| v.get(k).and_then(Value::as_i64).unwrap_or(or).clamp(a, b);
        let (layering, keys) = (v.text("layering"), v.list("keys"));
        let key = |n: usize, or: u8| keys.get(n).and_then(Value::as_u64).map_or(or, |k| k.min(127) as u8);
        Play {
            arp: Arp::ALL.into_iter().find(|a| a.name() == arp).unwrap_or_default(),
            arp_step: int("arp_step", d.arp_step.into(), i64::from(PPQ) / 16, i64::from(PPQ) * 4) as u32,
            octaves: int("octaves", 1, 1, 4) as u8,
            echoes: int("echoes", 0, 0, 16) as u8,
            echo_step: int("echo_step", d.echo_step.into(), 1, i64::from(PPQ) * 4) as u32,
            echo_fall: v.num("echo_fall", d.echo_fall).clamp(0.0, 1.0),
            echo_pitch: int("echo_pitch", 0, -24, 24) as i8,
            gate: int("gate", 0, 0, 200) as u8,
            cut: int("cut", 0, 0, 99) as u8,
            mono: v.on("mono"),
            follow: v.on("follow"),
            swing: v.num("swing", 1.0).clamp(0.0, 1.0),
            shift: int("shift", 0, -i64::from(STEP), i64::from(STEP)) as i32,
            chord: Play::CHORDS.iter().position(|c| c.0 == chord).unwrap_or(0) as u8,
            voices: int("voices", 0, 0, 64) as u8,
            glide: v.on("glide"),
            root: int("root", 60, 0, 127) as u8,
            track: std::array::from_fn(|i| {
                let by = v.get("track").and_then(|t| t.get(i)).and_then(Value::as_f64).unwrap_or(0.0);
                (by as f32).clamp(-1.0, 1.0)
            }),
            track_mid: int("track_mid", 60, 0, 127) as u8,
            voicing: v.get("voicing").map(Voicing::from_json).unwrap_or_default(),
            run: v.get("run").map(Run::from_json).unwrap_or_default(),
            keys: (key(0, 0), key(1, 127)),
            layering: Layering::ALL.into_iter().find(|l| l.name() == layering).unwrap_or_default(),
            own: v.get("own").and_then(Value::as_bool).unwrap_or(true),
        }
    }
}

/// The one of `all` called what `v` holds at `k`, or the default.
fn called<T: Copy + Default>(v: &Value, k: &str, all: &[T], name: fn(T) -> &'static str) -> T {
    let text = v.text(k);
    all.iter().copied().find(|t| name(*t) == text).unwrap_or_default()
}

/// The whole number at `k`, kept within `least` and `most`.
fn within(v: &Value, k: &str, or: i64, least: i64, most: i64) -> i64 {
    v.get(k).and_then(Value::as_i64).unwrap_or(or).clamp(least, most)
}

impl Voicing {
    fn to_json(self) -> Value {
        let l = self.lay;
        json!({
            "turn": l.turn, "spread": l.spread.name(), "bass": l.bass, "level": l.level, "own": self.own,
            "strum": self.strum, "way": self.way.name(), "tilt": self.tilt,
        })
    }

    fn from_json(v: &Value) -> Self {
        let turns = i64::from(figure::TURNS);
        Voicing {
            lay: figure::Voicing {
                turn: within(v, "turn", 0, -turns, turns) as i8,
                spread: called(v, "spread", &Spread::ALL, Spread::name),
                bass: v.on("bass"),
                level: v.on("level"),
            },
            own: v.int("own") as u32 & ((1 << OWN_KEYS) - 1),
            strum: within(v, "strum", 0, 0, i64::from(PPQ)) as u32,
            way: called(v, "way", &Strum::ALL, Strum::name),
            tilt: v.num("tilt", 0.0).clamp(-1.0, 1.0),
        }
    }
}

impl Run {
    fn to_json(self) -> Value {
        let steps = self.steps().iter().map(
            |s| json!({ "does": s.does.name(), "level": s.level, "shift": s.shift, "glide": s.glide, "hits": s.hits }),
        );
        json!({
            "repeats": self.repeats, "gate": self.gate, "restart": self.restart, "hold": self.hold,
            "steps": steps.collect::<Vec<_>>(),
        })
    }

    fn from_json(v: &Value) -> Self {
        let mut run = Run {
            repeats: within(v, "repeats", 1, 1, i64::from(Run::REPEATS)) as u8,
            gate: within(v, "gate", 100, 5, 200) as u8,
            restart: v.get("restart").and_then(Value::as_bool).unwrap_or(true),
            hold: v.on("hold"),
            ..Run::default()
        };
        let shift = i64::from(figure::SHIFT);
        for (to, s) in run.steps.iter_mut().zip(v.list("steps")) {
            *to = figure::Step {
                does: called(s, "does", &Does::ALL, Does::name),
                level: within(s, "level", 100, 1, 100) as u8,
                shift: within(s, "shift", 0, -shift, shift) as i8,
                glide: s.on("glide"),
                hits: within(s, "hits", 1, 1, figure::HITS.into()) as u8,
            };
            run.count += 1;
        }
        run
    }
}

impl Channel {
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "id": self.id, "name": self.name, "sound": self.sound.to_json(), "volume": self.volume, "pan": self.pan,
            "mute": self.mute, "solo": self.solo, "strip": self.strip, "colour": self.colour, "group": self.group,
            "knobs": self.knobs, "pitch": self.pitch, "layers": self.layers, "outputs": self.outputs,
        });
        if self.play != Play::default() {
            v["play"] = self.play.to_json();
        }
        let turned = shape::PARAMS.iter().zip(&self.shape).filter(|(d, v)| **v != d.default);
        let turned: serde_json::Map<String, Value> = turned.map(|(d, v)| (d.name.to_owned(), json!(v))).collect();
        if !turned.is_empty() {
            v["shape"] = Value::Object(turned);
        }
        v
    }

    pub fn from_json(v: &Value) -> Self {
        let knobs: Vec<f32> = v.list("knobs").iter().filter_map(Value::as_f64).map(|x| x as f32).collect();
        let shaped =
            |all: &Value| shape::PARAMS.iter().map(|d| all.num(d.name, d.default).clamp(d.min, d.max)).collect();
        Channel {
            id: v.int("id").min(65_535) as u16,
            volume: v.num("volume", 0.8).clamp(0.0, 1.0),
            pan: v.num("pan", 0.0).clamp(-1.0, 1.0),
            mute: v.on("mute"),
            solo: v.on("solo"),
            strip: v.int("strip") as usize,
            colour: v.colour(),
            group: v.text("group"),
            knobs,
            shape: v.get("shape").map(shaped).unwrap_or_default(),
            pitch: v.num("pitch", 0.0).clamp(-24.0, 24.0),
            layers: v.list("layers").iter().filter_map(Value::as_u64).map(|l| l as usize).collect(),
            outputs: v.list("outputs").iter().filter_map(Value::as_u64).map(|l| l as usize).collect(),
            play: v.get("play").map(Play::from_json).unwrap_or_default(),
            ..Channel::new(&v.text("name"), Sound::from_json(v.get("sound").unwrap_or(&Value::Null)))
        }
    }
}

impl Note {
    pub(crate) fn to_json(self) -> Value {
        json!([
            self.at,
            self.len,
            self.pitch,
            self.vel,
            // How it joins the others: false alone, true gliding in, 2 carrying them.
            if self.carry { json!(2) } else { json!(self.slide) },
            self.mute,
            self.chance,
            self.pan,
            self.fine,
            self.modulation,
            self.release,
            self.colour,
            self.mod_y,
        ])
    }

    pub(crate) fn from_json(v: &Value) -> Option<Self> {
        v.as_array()?;
        let on = |i: usize| v.get(i).and_then(Value::as_bool).unwrap_or(false);
        let ticks = i64::from(u32::MAX / 2);
        Some(Note {
            slide: on(4),
            carry: v.get(4).and_then(Value::as_u64) == Some(2),
            mute: on(5),
            chance: item(v, 6, 100, (1, 100)) as u8,
            pan: item(v, 7, 0, (-64, 63)) as i8,
            fine: item(v, 8, 0, (-100, 100)) as i8,
            modulation: item(v, 9, 0, (0, 127)) as u8,
            release: item(v, 10, 64, (0, 127)) as u8,
            colour: item(v, 11, 0, (0, NOTE_COLOURS.len() as i64 - 1)) as u8,
            mod_y: item(v, 12, 0, (0, 127)) as u8,
            ..Note::new(
                item(v, 0, 0, (0, ticks)) as u32,
                item(v, 1, 1, (1, ticks)) as u32,
                item(v, 2, 0, (0, 127)) as u8,
                item(v, 3, 0, (0, 127)) as u8,
            )
        })
    }
}

impl Pattern {
    fn to_json(&self) -> Value {
        // Only the steps that have something besides velocity: [step, pan, fine, pitch, shift, modulation, chance,
        // release, mod_y].
        let hits = |row: &Vec<Hit>| {
            let odd = row.iter().enumerate().filter(|(_, h)| **h != Hit::default());
            Value::Array(
                odd.map(|(k, h)| {
                    json!([k, h.pan, h.fine, h.pitch, h.shift, h.modulation, h.chance, h.release, h.mod_y])
                })
                .collect(),
            )
        };
        json!({
            "name": self.name, "len": self.len, "steps": self.steps, "colour": self.colour, "loops": self.loops,
            "notes": list(&self.notes, |row| list(row, |n| n.to_json())), "hits": list(&self.hits, hits),
            "marks": list(&self.marks, |m| json!([m.at, m.name])),
        })
    }

    /// A pattern of `n` channels.
    fn from_json(v: &Value, n: usize) -> Self {
        let mut p = Pattern::new(v.text("name"), n, (v.int("len") as u32).clamp(1, MOST_STEPS));
        p.colour = v.colour();
        for (row, from) in p.steps.iter_mut().zip(v.list("steps")) {
            for (step, v) in row.iter_mut().zip(from.as_array().into_iter().flatten()) {
                *step = v.as_u64().unwrap_or(0).min(127) as u8;
            }
        }
        for (row, from) in p.notes.iter_mut().zip(v.list("notes")) {
            row.extend(from.as_array().into_iter().flatten().filter_map(Note::from_json));
        }
        let mark = |m: &Value| Some(Marker { at: whole(m.get(0)?)?, name: m.get(1)?.as_str()?.to_owned() });
        p.marks = v.list("marks").iter().filter_map(mark).collect();
        p.marks.sort_by_key(|m| m.at);
        for (n, from) in p.loops.iter_mut().zip(v.list("loops")) {
            *n = whole(from).unwrap_or(0).min(MOST_STEPS);
        }
        for (c, from) in v.list("hits").iter().enumerate().take(n) {
            for h in from.as_array().into_iter().flatten() {
                let Some(k) = h.get(0).and_then(Value::as_u64).filter(|&k| k < u64::from(p.len)) else { continue };
                *p.hit_mut(c, k as usize) = Hit {
                    pan: item(h, 1, 0, (-64, 63)) as i8,
                    fine: item(h, 2, 0, (-100, 100)) as i8,
                    pitch: item(h, 3, 0, (-60, 60)) as i8,
                    shift: item(h, 4, 0, (-i64::from(STEP), i64::from(STEP))) as i8,
                    modulation: item(h, 5, 0, (0, 127)) as u8,
                    chance: item(h, 6, 100, (1, 100)) as u8,
                    release: item(h, 7, 64, (0, 127)) as u8,
                    mod_y: item(h, 8, 0, (0, 127)) as u8,
                };
            }
        }
        p
    }
}

/// One of a hardware synth's knobs as it is kept: its controller and where it stands, if it was turned.
fn control(v: &Value) -> Option<(u8, Option<f32>)> {
    let n = u8::try_from(v.get(0)?.as_u64()?).ok().filter(|n| *n < super::outside::CONTROLS)?;
    Some((n, v.get(1).and_then(Value::as_f64).map(|x| (x as f32).clamp(0.0, 127.0))))
}

impl Zone {
    fn to_json(&self) -> Value {
        let to = match self.to {
            To::Open => json!("open"),
            To::Each => json!("each"),
            To::Channel(id) => json!(id),
        };
        json!({"device": self.device, "low": self.low, "high": self.high, "shift": self.shift, "to": to})
    }

    fn from_json(v: &Value) -> Option<Self> {
        let low = v.int("low").min(127) as u8;
        let to = match v.get("to") {
            Some(Value::String(s)) if s == "each" => To::Each,
            Some(Value::Number(n)) => To::Channel(u16::try_from(n.as_u64()?).ok()?),
            _ => To::Open,
        };
        let device = Some(v.text("device")).filter(|d| !d.is_empty())?;
        let shift = v.num("shift", 0.0).clamp(-f32::from(SHIFT), f32::from(SHIFT)) as i8;
        let high = v.get("high").and_then(Value::as_u64).unwrap_or(127).min(127) as u8;
        Some(Zone { device, low, high: high.max(low), shift, to })
    }
}

impl Point {
    fn to_json(self) -> Value {
        match self.ease == Ease::LINE {
            true => json!([self.at, self.level]),
            false => json!([self.at, self.level, self.ease]),
        }
    }

    fn from_json(v: &Value) -> Option<Self> {
        let unit = |i: usize| v.get(i).and_then(Value::as_f64).map(|x| (x as f32).clamp(0.0, 1.0));
        let ease = v.get(2).and_then(|e| serde_json::from_value(e.clone()).ok()).unwrap_or_default();
        Some(Point { ease, ..Point::new(unit(0)?, unit(1)?) })
    }
}

impl Clip {
    pub fn to_json(&self) -> Value {
        let kind = match &self.kind {
            Kind::Pattern(i) => json!({"pattern": i}),
            Kind::Audio(p) => json!({"audio": p.to_string_lossy()}),
            Kind::Automation { param, points } => {
                json!({"param": param.pack(), "points": list(points, |p| p.to_json())})
            }
            Kind::Cue(d) => json!({"cue": d}),
        };
        let mut v = json!({
            "track": self.track, "at": self.at, "len": self.len, "kind": kind, "offset": self.offset,
            "colour": self.colour, "mute": self.mute, "group": self.group,
        });
        if !self.name.is_empty() {
            v["name"] = json!(self.name);
        }
        if self.fine != (0, 0, 0) {
            v["fine"] = json!([self.fine.0, self.fine.1, self.fine.2]);
        }
        if matches!(self.kind, Kind::Audio(_)) {
            v["fades"] = json!([self.fades.0, self.fades.1, self.curve]);
            v["reverse"] = json!(self.reverse);
            v["fit"] = json!(self.fit);
            v["tempo"] = json!(self.tempo);
            v["gain"] = json!(self.gain);
            v["pan"] = json!(self.clip_pan);
            v["pitch"] = json!(self.pitch);
            v["speed"] = json!(self.speed);
            v["takes"] = list(&self.takes, |t| json!(t.to_string_lossy()));
        }
        v
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let k = v.get("kind")?;
        let kind = if let Some(i) = k.get("pattern").and_then(Value::as_u64) {
            Kind::Pattern(i as usize)
        } else if let Some(p) = k.get("audio").and_then(Value::as_str) {
            Kind::Audio(p.into())
        } else if let Some(d) = k.get("cue").and_then(Value::as_u64) {
            Kind::Cue(d as usize)
        } else {
            let mut points: Vec<Point> = k.list("points").iter().filter_map(Point::from_json).collect();
            points.sort_by(|a, b| a.at.total_cmp(&b.at));
            // Format 1 rode only a strip's fader.
            let param = k.get("param").and_then(Value::as_u64).map(|n| ParamId::unpack(n as u32));
            let param = param.unwrap_or_else(|| ParamId::new(k.int("strip") as u16, Slot::Strip, STRIP_GAIN));
            Kind::Automation { param, points }
        };
        let steps = |k: &str| v.int(k).min(u64::from(u32::MAX / STEP / 4)) as u32;
        let fine = |i: usize| v.get("fine").map_or(0, |f| item(f, i, 0, (0, i64::from(STEP) - 1)) as u8);
        let mut c = Clip::new(v.int("track").min(9999) as usize, steps("at"), steps("len"), kind);
        c.fine = (fine(0), fine(1), fine(2));
        if c.len_ticks() == 0 {
            c.len = 1;
        }
        c.offset = steps("offset");
        c.colour = v.colour();
        c.mute = v.on("mute");
        c.group = v.int("group") as u32;
        let fade = |i: usize| v.get("fades").and_then(|a| a.get(i)).and_then(whole).unwrap_or(0);
        c.fades = (fade(0).min(c.len), fade(1).min(c.len));
        c.curve = fade(2).min(CURVES.len() as u32 - 1) as u8;
        c.reverse = v.on("reverse");
        c.fit = v.on("fit");
        c.tempo = v.num("tempo", 0.0);
        c.tempo = if c.tempo > 0.0 { c.tempo.clamp(20.0, 400.0) } else { 0.0 };
        c.name = v.text("name");
        c.gain = v.num("gain", 1.0).clamp(0.0, 4.0);
        c.clip_pan = v.num("pan", 0.0).clamp(-1.0, 1.0);
        c.pitch = v.num("pitch", 0.0).clamp(-24.0, 24.0);
        c.speed = v.num("speed", 1.0).clamp(0.25, 4.0);
        c.takes = v.list("takes").iter().filter_map(Value::as_str).map(PathBuf::from).collect();
        Some(c)
    }
}

impl Project {
    /// The format of its file: no newer than what is in it, so that builds before this one open what they can play.
    fn version(&self) -> u64 {
        if self.channels.iter().any(|c| matches!(&c.sound, Sound::Kit(k) if !k.is_plain())) { VERSION } else { 2 }
    }

    pub fn to_json(&self) -> Value {
        let arrangement = |id: u32, name: &str, clips: &[Clip], markers: &[Marker], looped: Option<(u32, u32)>| {
            json!({
                "id": id, "name": name, "clips": list(clips, Clip::to_json),
                "markers": list(markers, |m| json!([m.at, m.name])), "loop": looped,
            })
        };
        let arrangements = self.arrangements.iter().enumerate().map(|(i, a)| match i == self.arrangement {
            true => arrangement(a.id, &a.name, &self.clips, &self.markers, self.looped),
            false => arrangement(a.id, &a.name, &a.clips, &a.markers, a.looped),
        });
        json!({
            "version": self.version(), "name": self.name, "about": self.about, "bpm": self.bpm, "pitch": self.pitch, "sig": self.sig,
            "swing": self.swing, "root": self.root, "scale": self.scale, "compensate": self.compensate,
            "channels": list(&self.channels, Channel::to_json), "patterns": list(&self.patterns, Pattern::to_json),
            "arrangements": arrangements.collect::<Vec<_>>(), "open": self.arrangement,
            "tempo": self.tempo, "metre": list(&self.metre, |m| json!([m.0, m.1.0, m.1.1])),
            "strips": list(&self.strips, Strip::to_json), "plugins": self.plugins, "mixes": list(&self.mixes, Mix::to_json),
            "impulses": list(&self.impulses, |p| json!(p.to_string_lossy())), "zones": list(&self.zones, Zone::to_json), "ties": self.ties,
            "tracks": list(&self.tracks, |t| {
                json!({
                    "name": t.name, "colour": t.colour, "mute": t.mute, "solo": t.solo, "strip": t.strip,
                    "size": t.size, "fixed": t.fixed, "content": t.content, "under": t.under, "folded": t.folded,
                })
            }),
        })
    }

    pub fn from_json(v: &Value) -> Option<Project> {
        let channels: Vec<Channel> = v.list("channels").iter().map(Channel::from_json).collect();
        let patterns: Vec<Pattern> = v.list("patterns").iter().map(|p| Pattern::from_json(p, channels.len())).collect();
        if channels.is_empty() || patterns.is_empty() {
            return None;
        }
        let mut strips: Vec<Strip> = v.list("strips").iter().map(Strip::from_json).collect();
        if strips.is_empty() {
            strips.push(Strip::new("Master"));
        }
        let clips = |v: &Value| v.list("clips").iter().filter_map(Clip::from_json).collect::<Vec<_>>();
        let pair = |x: &Value| Some((whole(x.get(0)?)?, whole(x.get(1)?)?)).filter(|(a, b)| b > a);
        let arrangement = |a: &Value| Arrangement {
            id: a.int("id") as u32,
            name: a.text("name"),
            clips: clips(a),
            markers: {
                let marker = |m: &Value| Some(Marker { at: whole(m.get(0)?)?, name: m.get(1)?.as_str()?.to_owned() });
                a.list("markers").iter().filter_map(marker).collect()
            },
            looped: a.get("loop").and_then(pair),
        };
        let mut arrangements: Vec<Arrangement> = v.list("arrangements").iter().map(arrangement).collect();
        if arrangements.is_empty() {
            // The oldest files keep one arrangement's clips at the top.
            arrangements.push(Arrangement { name: "Arrangement 1".into(), clips: clips(v), ..Arrangement::default() });
        }
        super::number_arrangements(&mut arrangements);
        let open = (v.int("open") as usize).min(arrangements.len() - 1);
        let out = std::mem::take(&mut arrangements[open]);
        (arrangements[open].id, arrangements[open].name) = (out.id, out.name.clone());
        let track = |t: &Value| Track {
            name: t.text("name"),
            colour: t.colour(),
            mute: t.on("mute"),
            solo: t.on("solo"),
            strip: t.int("strip") as usize,
            size: t.num("size", 100.0).clamp(50.0, 250.0) as u8,
            fixed: t.on("fixed"),
            content: t.on("content"),
            under: t.on("under"),
            folded: t.on("folded"),
        };
        let point = |q: &Value| Some((whole(q.get(0)?)?, q.get(1)?.as_f64()? as f32)).map(|q| (q.0, pulse::tempo(q.1)));
        let mut tempo: Vec<(u32, f32)> = v.list("tempo").iter().filter_map(point).collect();
        tempo.sort_by_key(|q| q.0);
        tempo.dedup_by_key(|q| q.0);
        let sig = |m: &Value, i: usize| (item(m, i, 4, (1, 16)) as u8, item(m, i + 1, 4, (1, 16)) as u8);
        let mut metre: Vec<(u32, (u8, u8))> =
            v.list("metre").iter().filter_map(|m| Some((whole(m.get(0)?)?, sig(m, 1)))).collect();
        metre.sort_by_key(|m| m.0);
        metre.dedup_by_key(|m| m.0);
        let mut p = Project {
            name: v.text("name"),
            about: v.text("about"),
            bpm: pulse::tempo(v.num("bpm", 124.0)),
            pitch: v.num("pitch", 0.0).clamp(-12.0, 12.0),
            sig: v.get("sig").map_or((4, 4), |s| sig(s, 0)),
            swing: v.num("swing", 0.0).clamp(0.0, 1.0),
            channels,
            patterns,
            clips: out.clips,
            markers: out.markers,
            looped: out.looped,
            arrangements,
            arrangement: open,
            stage: Vec::new(),
            strips,
            tracks: v.list("tracks").iter().map(track).collect(),
            plugins: v.list("plugins").iter().filter_map(|p| serde_json::from_value(p.clone()).ok()).collect(),
            mixes: v.list("mixes").iter().take(MIXES).map(Mix::from_json).collect(),
            impulses: v.list("impulses").iter().filter_map(Value::as_str).map(PathBuf::from).collect(),
            root: (v.int("root") % 12) as u8,
            scale: (v.int("scale") as usize).min(SCALES.len() - 1),
            compensate: v.get("compensate").and_then(Value::as_bool).unwrap_or(true),
            tempo,
            metre,
            zones: v.list("zones").iter().filter_map(Zone::from_json).collect(),
            ties: v.list("ties").iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        };
        p.mend();
        Some(p)
    }

    /// Puts right every place that names something the project does not have.
    pub(super) fn mend(&mut self) {
        self.give_ids();
        let (channels, patterns, strips) = (self.channels.len(), self.patterns.len(), self.strips.len());
        for (i, c) in self.channels.iter_mut().enumerate() {
            c.strip = c.strip.min(strips - 1);
            c.layers.retain(|&l| l < channels && l != i);
            let own = c.strip;
            c.outputs.iter_mut().filter(|o| **o >= strips).for_each(|o| *o = own);
            c.pad_strips(|s| (s < strips).then_some(s));
        }
        for s in &mut self.strips {
            s.sends.retain(|x| x.to < strips);
            let there = |e: Ear| match e {
                Ear::Channel(c) => c < channels,
                Ear::Strip(s) => s < strips,
            };
            s.followers.retain(|f| there(f.from));
            if s.output != NOWHERE && s.output >= strips {
                s.output = 0;
            }
            for ins in &mut s.inserts {
                ins.key = ins.key.filter(|&k| there(k));
                ins.plugin = ins.plugin.filter(|&p| usize::from(p) < self.plugins.len());
                ins.impulse = ins.impulse.filter(|&p| usize::from(p) < self.impulses.len());
            }
        }
        for t in &mut self.tracks {
            t.strip = t.strip.min(strips - 1);
        }
        for c in self.all_clips().flatten() {
            if let Kind::Pattern(p) = &mut c.kind {
                *p = (*p).min(patterns - 1);
            }
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        write_whole(path, &self.to_json())
    }

    pub fn load(path: &Path) -> Result<Project, LoadError> {
        let bytes = std::fs::read(path).map_err(|e| LoadError::Read(e.to_string()))?;
        let v: Value = serde_json::from_slice(&bytes).map_err(|_| LoadError::Other)?;
        match v.int("version") {
            n if n > VERSION => Err(LoadError::Newer(n)),
            _ => Project::from_json(&v).ok_or(LoadError::Other),
        }
    }
}

/// Writes `v` to `path`: beside it first, so what was there stays whole until all of it is down.
pub fn write_whole(path: &Path, v: &Value) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    std::fs::write(&part, serde_json::to_vec(v)?)?;
    std::fs::rename(&part, path)
}

/// `name` as a file can be called.
pub fn file_name(name: &str) -> String {
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || " -()".contains(c) { c } else { '_' }).collect();
    if safe.trim().is_empty() { "Untitled".into() } else { safe.trim().to_owned() }
}

/// Keeps the file at `path` in a Backups folder beside it before it is written over or taken away, `now` in seconds;
/// the oldest of its backups past `most` go.
pub fn back_up(path: &Path, now: u64, most: usize) -> std::io::Result<PathBuf> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    back_up_as(path, &stem, now, most)
}

/// [`back_up`] among the versions of the song called `stem`.
pub fn back_up_as(path: &Path, stem: &str, now: u64, most: usize) -> std::io::Result<PathBuf> {
    let dir = path.with_file_name("Backups");
    std::fs::create_dir_all(&dir)?;
    let to = dir.join(format!("{stem}~{now}.json"));
    std::fs::copy(path, &to)?;
    prune(&dir, stem, most)?;
    Ok(to)
}

/// Keeps `p`, which has no file of its own, among the versions of the song by its name in `dir`'s Backups.
pub fn keep_version(dir: &Path, p: &Project, now: u64, most: usize) -> std::io::Result<PathBuf> {
    let (dir, stem) = (dir.join("Backups"), file_name(&p.name));
    let to = dir.join(format!("{stem}~{now}.json"));
    p.save(&to)?;
    prune(&dir, &stem, most)?;
    Ok(to)
}

/// Takes away the oldest versions of the song called `stem` in `dir` past `most`.
fn prune(dir: &Path, stem: &str, most: usize) -> std::io::Result<()> {
    let ours = |p: &PathBuf| p.file_stem().and_then(|s| s.to_str()?.rsplit_once('~')).is_some_and(|s| s.0 == stem);
    let mut kept: Vec<PathBuf> = std::fs::read_dir(dir)?.flatten().map(|e| e.path()).filter(ours).collect();
    // The times are of one length, so by name is by age.
    kept.sort();
    for old in kept.iter().rev().skip(most) {
        std::fs::remove_file(old)?;
    }
    Ok(())
}

/// The next free version of `path` beside it: "Song.json" to "Song v2.json", "Song v2.json" to "Song v3.json".
pub fn next_version(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let numbered = stem.rsplit_once(" v").and_then(|(s, n)| Some((s.to_owned(), n.parse::<u32>().ok()?)));
    let (base, n) = numbered.unwrap_or((stem, 1));
    let name = |n: u32| path.with_file_name(format!("{base} v{n}.json"));
    (n.saturating_add(1)..).map(name).find(|p| !p.exists()).unwrap_or_else(|| path.to_owned())
}

/// Where projects are kept.
pub fn projects_dir() -> Option<PathBuf> {
    crate::store::dir().map(|d| d.join("create"))
}

#[cfg(test)]
mod tests {
    use super::super::pads;
    use super::super::{Follow, Insert, SendTo};
    use super::*;
    use djsugar_studio::fx::PluginFormat;
    use djsugar_studio::instrument::Kind as Inst;

    /// A project with every kind of thing in it, none at its default.
    fn full() -> Project {
        let mut p = Project::default();
        p.patterns[0].notes[4].push(Note::new(STEP * 3, STEP, 36, 90));
        let cut = sound::Edit { fade_out: 40, slicing: sound::Slicing::Hits, fit_key: true, ..sound::Edit::default() };
        p.add_channel("Kit", Sound::Sample("/music/a.wav".into(), cut));
        p.add_channel("Pad", Sound::Preset(17));
        p.add_channel("Drum pads", Sound::Kit(pads::Kit::drums()));
        p.add_channel("Piano", Sound::Multi("/music/piano.sf2".into(), 3));
        p.add_channel("Voice synth", Sound::Table("/music/voice.wav".into()));
        let mut sheet = djsugar_studio::instrument::wavetable::Sheet::default();
        sheet.duplicate(0);
        sheet.draw(1, (0.0, -1.0), (0.5, 0.25));
        p.add_channel("Drawn", Sound::Wave(Arc::new(sheet)));
        let mut map = pads::Map::default();
        map.add("Low", pads::Source::File("/music/low.wav".into()), 36);
        map.add("High", pads::Source::Of { file: "/music/piano.sf2".into(), preset: 1, sound: 4 }, 72);
        p.add_channel("Own keys", Sound::Zones(map));
        p.add_channel("Voice cloud", Sound::Grains("/music/voice.wav".into()));
        p.add_channel("Voice apart", Sound::Partials("/music/voice.wav".into()));
        p.add_channel("Own", Sound::Studio(InstrumentSpec { params: vec![1.5], ..InstrumentSpec::new(Inst::Bass808) }));
        let midi = MidiOut {
            port: "Minitaur".into(),
            channel: 3,
            program: Some(7),
            bank: Some(130),
            controls: vec![(74, Some(90.25)), (1, None)],
        };
        p.add_channel("Hard", Sound::Midi(midi));
        let plugin = PluginRef {
            format: PluginFormat::Clap,
            file: "/p/x.clap".into(),
            id: "x".into(),
            state: Some(vec![1, 2]),
            knobs: vec![4],
        };
        p.add_channel("Out", Sound::Plugin(plugin.clone()));
        p.channels[1].solo = true;
        p.channels.last_mut().unwrap().outputs = vec![2, 3];
        p.channels[0].sound = Sound::Bass808;
        let ch = &mut p.channels[4];
        ch.turn(3, 1.0);
        (ch.colour, ch.group, ch.pitch, ch.layers) = (3, "Low".into(), -1.5, vec![5]);
        ch.play = Play {
            arp: Arp::UpDown,
            arp_step: 12,
            octaves: 2,
            echoes: 3,
            echo_step: 36,
            echo_fall: 0.5,
            echo_pitch: 12,
            gate: 150,
            cut: 2,
            mono: true,
            swing: 0.25,
            shift: -5,
            chord: 11,
            voices: 3,
            glide: true,
            root: 48,
            track: [0.5, -1.0, 0.25],
            track_mid: 64,
            voicing: Voicing {
                lay: figure::Voicing { turn: -2, spread: Spread::Wide, bass: true, level: true },
                own: 0b1001_0001,
                strum: 6,
                way: Strum::Both,
                tilt: -0.25,
            },
            run: {
                let mut run = Run { repeats: 3, gate: 60, restart: false, hold: true, count: 5, ..Run::default() };
                run.steps[1] = figure::Step { does: Does::Tie, level: 30, shift: -7, glide: true, hits: 3 };
                run
            },
            follow: true,
            keys: (20, 100),
            layering: Layering::Random,
            own: false,
        };
        ch.turn_shape(2, shape::PARAMS[2].max);
        ch.turn_shape(shape::PARAMS.len() - 1, shape::PARAMS[shape::PARAMS.len() - 1].min);
        let pat = &mut p.patterns[0];
        pat.notes[4][0] = Note {
            slide: true,
            mute: true,
            chance: 40,
            pan: -20,
            fine: 30,
            modulation: 90,
            mod_y: 70,
            release: 10,
            colour: 4,
            ..pat.notes[4][0]
        };
        *pat.hit_mut(1, 4) =
            Hit { pan: 9, fine: -8, pitch: 7, shift: -6, modulation: 5, mod_y: 6, chance: 44, release: 100 };
        (pat.loops[2], pat.colour) = (12, 5);
        p.clips.push(Clip { offset: 3, colour: 2, ..Clip::new(1, 16, 16, Kind::Audio("/music/b.flac".into())) });
        let points = vec![Point { ease: Ease::Steps(3), ..Point::new(0.0, 0.2) }, Point::new(1.0, 0.9)];
        let param = ParamId::new(1, Slot::Insert(0), 2);
        p.clips.push(Clip { mute: true, group: 7, ..Clip::new(2, 0, 32, Kind::Automation { param, points }) });
        p.clips.push(Clip {
            fades: (2, 4),
            curve: 3,
            reverse: true,
            fit: true,
            tempo: 93.5,
            name: "Hook".into(),
            gain: 0.5,
            clip_pan: -0.5,
            pitch: 2.5,
            speed: 1.25,
            fine: (1, 2, 3),
            takes: vec!["/music/b.flac".into(), "/t/2.opus".into()],
            ..p.clips[1].clone()
        });
        p.toggle_marker(32);
        p.looped = Some((16, 48));
        p.add_arrangement();
        p.clips.push(Clip::new(0, 8, 16, Kind::Pattern(0)));
        p.open_arrangement(0);
        *p.track_mut(1) = Track {
            name: "Vox".into(),
            colour: 1,
            mute: true,
            solo: true,
            strip: 3,
            size: 150,
            fixed: true,
            content: true,
            under: true,
            folded: true,
        };
        p.strips[1].inserts[0] =
            Insert { off: true, mix: 0.5, delta: true, key: Some(Ear::Channel(0)), ..Insert::new(3) };
        p.strips[1].inserts[0].knobs[2] = 0.25;
        p.strips[1].inserts[4].plugin = Some(p.add_plugin(plugin));
        p.strips[1].inserts[5].impulse = Some(p.add_impulse("/rooms/hall.wav".into()));
        p.strips[1].inserts[5].kind = 4;
        p.strips[1].sends = vec![SendTo { to: 3, level: 0.5, pre: true }];
        (p.strips[1].output, p.strips[3].output) = (2, NOWHERE);
        let follow = Follow::new(Ear::Channel(0), Slot::Insert(0), 1, 0.9, 0.1);
        let back = Follow {
            quiet: -30.0,
            loud: -3.0,
            attack: 5.0,
            release: 90.0,
            from: Ear::Strip(3),
            formula: "level * a".into(),
            abc: [0.1, 0.2, 0.3],
            ..follow.clone()
        };
        (p.strips[2].followers, p.strips[2].delay, p.compensate) = (vec![follow, back], -12.5, false);
        (p.strips[2].solo, p.strips[2].width, p.strips[2].trim) = (true, 1.5, -3.0);
        (p.sig, p.swing, p.about) = ((3, 4), 0.3, "For Ana".into());
        p.tempo = vec![(16, 128.0), (64, 140.0)];
        p.metre = vec![(32, (7, 8))];
        p.keep_mix("As it is");
        let bass = To::Channel(p.channels[4].id);
        p.zones.push(Zone { high: 59, shift: -12, to: bass, ..Zone::new("Keys") });
        p.ties = vec!["65536\tcc 0 74\tabsolute\t0\t1\t0\tKeys".into()];
        p.zones.push(Zone { low: 60, to: To::Each, ..Zone::new("Keys") });
        p
    }

    #[test]
    fn a_project_comes_back_as_it_was_kept() {
        let p = full();
        let text = p.to_json().to_string();
        assert_eq!(Project::from_json(&serde_json::from_str(&text).unwrap()).unwrap(), p);
    }

    #[test]
    fn an_older_file_loads_with_its_fader_automation() {
        let mut v = Project::default().to_json();
        let o = v.as_object_mut().unwrap();
        o.retain(|k, _| !["version", "tempo", "metre", "arrangements", "tracks", "swing"].contains(&k.as_str()));
        o.insert(
            "clips".into(),
            json!([{"track": 1, "at": 0, "len": 16, "kind": {"strip": 2, "points": [[0.0, 0.1], [1.0, 1.0]]}}]),
        );
        let back = Project::from_json(&v).unwrap();
        assert_eq!((back.tempo.len(), back.metre.len(), back.swing), (0, 0, 0.0));
        let points = vec![Point::new(0.0, 0.1), Point::new(1.0, 1.0)];
        assert_eq!(back.clips[0].kind, Kind::Automation { param: ParamId::new(2, Slot::Strip, STRIP_GAIN), points });
        assert!(back.clips[0].takes.is_empty() && back.clips[0].gain == 1.0);
    }

    #[test]
    fn a_damaged_file_opens_with_what_can_be_read() {
        let mut v = full().to_json();
        v["channels"][0]["strip"] = json!(99);
        v["channels"][4]["layers"] = json!([4, 5, 99]);
        v["patterns"][0]["steps"] = json!([[300, "x", 5]]);
        v["patterns"][0]["notes"] = json!([[["a"], 3, [0, 0, 500, 500]]]);
        v["arrangements"][0]["clips"][0]["kind"]["pattern"] = json!(77);
        v["strips"][1]["sends"] = json!([[99, 0.5], [2]]);
        let p = Project::from_json(&v).unwrap();
        assert_eq!((p.channels[0].strip, &p.channels[4].layers[..]), (3, &[5][..]));
        assert_eq!(
            (p.patterns[0].steps[0][..3].to_vec(), p.patterns[0].steps.len()),
            (vec![127, 0, 5], p.channels.len())
        );
        assert_eq!(p.patterns[0].notes[0][1], Note::new(0, 1, 127, 127));
        assert_eq!((&p.clips[0].kind, p.strips[1].sends.len()), (&Kind::Pattern(0), 0));
        assert!(Project::from_json(&json!({"channels": []})).is_none());
    }

    #[test]
    fn a_saved_song_keeps_versions_and_backups_and_refuses_newer_files() {
        let dir = std::env::temp_dir().join(format!("create-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(file_name(" My: song "), "My_ song");
        let p = Project::default();

        let song = dir.join("Song.json");
        for n in 0..12 {
            std::fs::write(&song, n.to_string()).unwrap();
            back_up(&song, 1_000_000_000 + n, 10).unwrap();
        }
        let mut kept: Vec<PathBuf> =
            std::fs::read_dir(dir.join("Backups")).unwrap().map(|e| e.unwrap().path()).collect();
        kept.sort();
        assert_eq!((kept.len(), std::fs::read_to_string(&kept[0]).unwrap()), (10, "2".to_owned()), "the last ten");
        std::fs::remove_file(&song).unwrap();
        assert_eq!(next_version(&song), dir.join("Song v2.json"));
        p.save(&dir.join("Song v3.json")).unwrap();
        assert_eq!(next_version(&dir.join("Song v2.json")), dir.join("Song v4.json"));
        let mut v = p.to_json();
        assert_eq!(v.int("version"), 2, "older builds open it");
        let mut q = p.clone();
        q.add_channel("808", Sound::Kit(super::super::kits::ready(0).unwrap()));
        assert_eq!(q.to_json().int("version"), 3, "they would lose its drums");
        let mut drums = pads::Kit::drums();
        q.channels.last_mut().unwrap().sound = Sound::Kit(drums.clone());
        assert_eq!(q.to_json().int("version"), 2);
        let mut both = drums.clone();
        both.add_loop(pads::Kit::slices(Path::new("a.wav"), &[(0.0, 0.5), (0.5, 1.0)], Some(120.0))).unwrap();
        q.channels.last_mut().unwrap().sound = Sound::Kit(both);
        assert_eq!(q.to_json().int("version"), 3, "or stretch its drums with the loop beside them");
        drums.pads[2].key = Some(60);
        q.channels.last_mut().unwrap().sound = Sound::Kit(drums);
        assert_eq!(q.to_json().int("version"), 3, "or play it on another key");
        assert_eq!(Project::from_json(&q.to_json()), Some(q));
        v["version"] = json!(VERSION + 1);
        std::fs::write(&song, v.to_string()).unwrap();
        assert_eq!(Project::load(&song), Err(LoadError::Newer(VERSION + 1)));
        std::fs::write(&song, "[1").unwrap();
        assert_eq!(Project::load(&song), Err(LoadError::Other));
        assert!(!dir.join("Song v3.json.part").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
