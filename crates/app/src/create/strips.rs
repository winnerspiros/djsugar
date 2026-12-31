//! The mixer's part of the project: strips, their insert slots and sends, and moving them about with everything that
//! names them kept pointing right.

use std::path::PathBuf;
use std::sync::Arc;

use djsugar_studio::fx::{EffectKind, PluginRef};
use djsugar_studio::param::{ParamId, STRIP_SEND, Slot};
use djsugar_studio::project::MOST_DELAY;
use serde_json::{Value, json};

use super::knobs::{STRIP_DELAY, of_song};
use super::rack::carried;
use super::{COLOURS, Group, Project, render};

/// The most knobs an insert has.
pub const KNOBS: usize = 32;
/// The insert slots of a strip.
pub const SLOTS: usize = 10;

/// Effect `kind` by its place in the studio's list, 1 for the first; none for an empty slot.
pub fn effect_kind(kind: u8) -> Option<&'static EffectKind> {
    EffectKind::ALL.get(usize::from(kind).checked_sub(1)?)
}

pub fn insert_name(kind: u8) -> &'static str {
    effect_kind(kind).map_or("Off", EffectKind::name)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Insert {
    /// 0 for an empty slot, else [`effect_kind`]'s place.
    pub kind: u8,
    /// Each of the effect's knobs, 0 to 1 over its range.
    pub knobs: [f32; KNOBS],
    /// Passed by.
    pub off: bool,
    /// How much of it is heard against what goes in, 0 to 1; or, with `delta`, only what it changes.
    pub mix: f32,
    pub delta: bool,
    /// What keys it instead of its own sound.
    pub key: Option<Ear>,
    /// The outside effect it is, of [`Project::plugins`], instead of `kind`.
    pub plugin: Option<u16>,
    /// The recording of a space it plays through, of [`Project::impulses`], where its effect takes one.
    pub impulse: Option<u16>,
}

impl Insert {
    /// Effect `kind` with its knobs where the effect starts them.
    pub fn new(kind: u8) -> Self {
        let mut knobs = [0.5; KNOBS];
        for (k, d) in knobs.iter_mut().zip(render::insert_descs(kind)) {
            *k = d.to_unit(d.default);
        }
        Insert { kind, knobs, off: false, mix: 1.0, delta: false, key: None, plugin: None, impulse: None }
    }

    pub fn is_empty(&self) -> bool {
        self.kind == 0 && self.plugin.is_none()
    }

    /// An effect goes into the file by its name, so the studio's list can grow; its knobs in their places.
    pub fn to_json(self) -> Value {
        let n = if self.plugin.is_some() { KNOBS } else { render::insert_descs(self.kind).len().min(KNOBS) };
        json!({
            "fx": effect_kind(self.kind).map(EffectKind::name), "knobs": self.knobs[..n], "off": self.off,
            "mix": self.mix, "delta": self.delta, "plugin": self.plugin, "impulse": self.impulse,
            "key": self.key.and_then(Ear::channel), "key_strip": self.key.and_then(Ear::strip),
        })
    }

    /// From [`Insert::to_json`], or from the older list of a kind's number and its knobs.
    pub fn from_json(v: &Value) -> Self {
        let unit = |v: &Value| v.as_f64().map(|x| (x as f32).clamp(0.0, 1.0));
        let put = |ins: &mut Insert, knobs: &[Value]| {
            for (k, v) in ins.knobs.iter_mut().zip(knobs) {
                *k = unit(v).unwrap_or(*k);
            }
        };
        if let Some(old) = v.as_array() {
            let kind = old.first().and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 14.0) as u8;
            let mut ins = Insert::new(kind);
            put(&mut ins, old.get(1..).unwrap_or_default());
            return ins;
        }
        let name = v.get("fx").and_then(Value::as_str);
        let kind = EffectKind::ALL.iter().position(|k| Some(k.name()) == name).map_or(0, |n| n as u8 + 1);
        let mut ins = Insert::new(kind);
        put(&mut ins, v.get("knobs").and_then(Value::as_array).map_or(&[], Vec::as_slice));
        let on = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        (ins.off, ins.delta) = (on("off"), on("delta"));
        ins.mix = v.get("mix").and_then(unit).unwrap_or(1.0);
        let place = |k: &str| v.get(k).and_then(Value::as_u64).map(|n| n as usize);
        ins.key = place("key").map(Ear::Channel).or(place("key_strip").map(Ear::Strip));
        ins.plugin = v.get("plugin").and_then(Value::as_u64).map(|n| n as u16);
        ins.impulse = v.get("impulse").and_then(Value::as_u64).map(|n| n as u16);
        ins
    }
}

/// Some of a strip's sound sent to another strip as well as to its output.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SendTo {
    pub to: usize,
    pub level: f32,
    /// Before the fader, so it plays on with the fader down.
    pub pre: bool,
}

/// What a [`Follow`] or a slot's sidechain listens to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ear {
    /// A channel's own sound, muted or not.
    Channel(usize),
    /// A strip after its fader.
    Strip(usize),
}

impl Ear {
    pub fn channel(self) -> Option<usize> {
        if let Ear::Channel(c) = self { Some(c) } else { None }
    }

    pub fn strip(self) -> Option<usize> {
        if let Ear::Strip(s) = self { Some(s) } else { None }
    }

    /// The same one where `channel` and `strip` say each place went; none when it is gone.
    pub fn moved(
        self,
        channel: impl Fn(usize) -> Option<usize>,
        strip: impl Fn(usize) -> Option<usize>,
    ) -> Option<Self> {
        match self {
            Ear::Channel(c) => channel(c).map(Ear::Channel),
            Ear::Strip(s) => strip(s).map(Ear::Strip),
        }
    }
}

/// A knob of a strip, or of one of its effects, that follows how loud something plays.
#[derive(Clone, Debug, PartialEq)]
pub struct Follow {
    pub from: Ear,
    /// The knob, as a [`ParamId`] of this strip names it.
    pub slot: Slot,
    pub index: u8,
    /// Where the knob stands while nothing plays, and while it plays at `loud`; 0 to 1 over its travel.
    pub low: f32,
    pub high: f32,
    /// Decibels: below the first nothing moves, from the second up the knob is all the way there.
    pub quiet: f32,
    pub loud: f32,
    /// Milliseconds on the way there and back.
    pub attack: f32,
    pub release: f32,
    /// Instead of the loudness alone: where between `low` (0) and `high` (1) the knob stands, as a
    /// [`djsugar_studio::fx::Formula`] with three knobs of its own.
    pub formula: String,
    pub abc: [f32; 3],
}

impl Follow {
    /// Knob `index` of `slot` going from `low` to `high` as `from` plays: there at once, back over an eighth.
    pub fn new(from: Ear, slot: Slot, index: u8, low: f32, high: f32) -> Self {
        Follow {
            from,
            slot,
            index,
            low,
            high,
            quiet: -40.0,
            loud: -6.0,
            attack: 2.0,
            release: 150.0,
            formula: String::new(),
            abc: [0.5; 3],
        }
    }

    fn to_json(&self) -> Value {
        let (kind, n) = match self.from {
            Ear::Channel(c) => ("channel", c),
            Ear::Strip(s) => ("strip", s),
        };
        json!({
            kind: n, "knob": ParamId::new(0, self.slot, self.index).pack(), "low": self.low, "high": self.high,
            "quiet": self.quiet, "loud": self.loud, "attack": self.attack, "release": self.release,
            "formula": self.formula, "abc": self.abc,
        })
    }

    fn from_json(v: &Value) -> Option<Self> {
        let at = |k: &str| v.get(k).and_then(Value::as_u64).map(|n| n as usize);
        let from = at("channel").map(Ear::Channel).or(at("strip").map(Ear::Strip))?;
        let id = ParamId::unpack(at("knob")? as u32);
        if id.slot == Slot::Source {
            return None;
        }
        let new = Follow::new(from, id.slot, id.index, 0.0, 1.0);
        let num =
            |k: &str, d: f32, (a, b): (f32, f32)| v.get(k).and_then(Value::as_f64).map_or(d, |x| x as f32).clamp(a, b);
        Some(Follow {
            low: num("low", new.low, (0.0, 1.0)),
            high: num("high", new.high, (0.0, 1.0)),
            quiet: num("quiet", new.quiet, (-80.0, 0.0)),
            loud: num("loud", new.loud, (-80.0, 6.0)),
            attack: num("attack", new.attack, (0.0, 5000.0)),
            release: num("release", new.release, (0.0, 5000.0)),
            formula: v.get("formula").and_then(Value::as_str).unwrap_or_default().to_owned(),
            abc: std::array::from_fn(|i| {
                let v = v.get("abc").and_then(|a| a.get(i)).and_then(Value::as_f64);
                v.map_or(new.abc[i], |x| x as f32).clamp(0.0, 1.0)
            }),
            ..new
        })
    }
}

/// The output of a strip heard only through its sends.
pub const NOWHERE: usize = usize::MAX;

#[derive(Clone, Debug, PartialEq)]
pub struct Strip {
    /// What the engine knows it by, so an edit leaves it sounding: given by the project (0 is the master's), kept as it moves about.
    pub id: u16,
    pub name: String,
    /// Of [`COLOURS`]; 0 takes one by its place.
    pub colour: u8,
    /// Decibels before the inserts, -24 to 24.
    pub trim: f32,
    pub volume: f32,
    pub pan: f32,
    /// 0 mono, 1 as it is, 2 twice as wide.
    pub width: f32,
    /// Upside down, and left for right.
    pub flip: bool,
    pub swap: bool,
    pub mute: bool,
    /// Ear alone, with what plays into it.
    pub solo: bool,
    pub fx_off: bool,
    pub inserts: [Insert; SLOTS],
    pub sends: Vec<SendTo>,
    /// The strip it plays into: 0 the master, [`NOWHERE`] none.
    pub output: usize,
    /// Milliseconds it plays later than the rest, or earlier below 0; up to [`MOST_DELAY`].
    pub delay: f32,
    /// Whether it holds a group of the strips that play into it.
    pub group: Group,
    pub followers: Vec<Follow>,
}

impl Strip {
    pub fn new(name: &str) -> Self {
        Strip {
            id: 0,
            name: name.into(),
            colour: 0,
            trim: 0.0,
            volume: 0.8,
            pan: 0.0,
            width: 1.0,
            flip: false,
            swap: false,
            mute: false,
            solo: false,
            fx_off: false,
            inserts: [Insert::new(0); SLOTS],
            sends: Vec::new(),
            output: 0,
            delay: 0.0,
            group: Group::No,
            followers: Vec::new(),
        }
    }

    /// Whether a sidechain or a follower of this strip listens to `ear`.
    pub fn hears(&self, ear: Ear) -> bool {
        self.followers.iter().any(|f| f.from == ear) || self.inserts.iter().any(|i| i.key == Some(ear))
    }

    pub fn to_json(&self) -> Value {
        let last = self.inserts.iter().rposition(|i| !i.is_empty()).map_or(0, |k| k + 1);
        json!({
            "id": self.id, "name": self.name, "colour": self.colour, "trim": self.trim, "volume": self.volume, "pan": self.pan,
            "width": self.width, "flip": self.flip, "swap": self.swap, "mute": self.mute, "solo": self.solo,
            "fx_off": self.fx_off, "inserts": self.inserts[..last].iter().copied().map(Insert::to_json).collect::<Vec<_>>(),
            "sends": self.sends.iter().map(|x| json!([x.to, x.level, x.pre])).collect::<Vec<_>>(),
            "output": (self.output != NOWHERE).then_some(self.output), "delay": self.delay, "group": self.group.number(),
            "followers": self.followers.iter().map(Follow::to_json).collect::<Vec<_>>(),
        })
    }

    pub fn from_json(v: &Value) -> Self {
        let mut st = Strip::new(v.get("name").and_then(Value::as_str).unwrap_or_default());
        let num = |k: &str, d: f32| v.get(k).and_then(Value::as_f64).map_or(d, |x| x as f32);
        let on = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        st.colour = num("colour", 0.0).clamp(0.0, COLOURS.len() as f32 - 1.0) as u8;
        st.id = num("id", 0.0).clamp(0.0, 65_535.0) as u16;
        st.trim = num("trim", 0.0).clamp(-24.0, 24.0);
        st.volume = num("volume", 0.8).clamp(0.0, 1.0);
        st.pan = num("pan", 0.0).clamp(-1.0, 1.0);
        st.width = num("width", 1.0).clamp(0.0, 2.0);
        st.delay = num("delay", 0.0).clamp(-MOST_DELAY, MOST_DELAY);
        st.group = Group::from_number(num("group", 0.0) as i64);
        let followers = v.get("followers").and_then(Value::as_array).into_iter().flatten();
        st.followers = followers.filter_map(Follow::from_json).collect();
        (st.flip, st.swap, st.fx_off) = (on("flip"), on("swap"), on("fx_off"));
        (st.mute, st.solo) = (on("mute"), on("solo"));
        for (slot, i) in st.inserts.iter_mut().zip(v.get("inserts").and_then(Value::as_array).into_iter().flatten()) {
            *slot = Insert::from_json(i);
        }
        let send = |a: &Value| {
            let level = (a.get(1)?.as_f64()? as f32).clamp(0.0, 1.0);
            let pre = a.get(2).and_then(Value::as_bool).unwrap_or(false);
            Some(SendTo { to: a.get(0)?.as_u64()? as usize, level, pre })
        };
        // Older files have one send of their own name.
        let old = v.get("send").and_then(send);
        st.sends = v.get("sends").and_then(Value::as_array).into_iter().flatten().filter_map(send).chain(old).collect();
        st.output = match v.get("output") {
            None => 0,
            Some(o) => o.as_u64().map_or(NOWHERE, |o| o as usize),
        };
        st
    }
}

/// The mixer as it once stood, kept with the project under a name.
#[derive(Clone, Debug)]
pub struct Mix {
    pub name: String,
    strips: Arc<[Strip]>,
    /// What each channel was known by, for the slots that name one by place.
    channels: Arc<[u16]>,
}

/// The same at once when they are one, as every copy of a project shares them: it is compared every frame.
impl PartialEq for Mix {
    fn eq(&self, other: &Self) -> bool {
        let one = Arc::ptr_eq(&self.strips, &other.strips) && Arc::ptr_eq(&self.channels, &other.channels);
        self.name == other.name && (one || (self.strips == other.strips && self.channels == other.channels))
    }
}

impl Mix {
    pub fn to_json(&self) -> Value {
        let strips: Vec<Value> = self.strips.iter().map(Strip::to_json).collect();
        json!({"name": self.name, "strips": strips, "channels": self.channels[..]})
    }

    pub fn from_json(v: &Value) -> Self {
        let of = |k: &str| v.get(k).and_then(Value::as_array).into_iter().flatten();
        Mix {
            name: v.get("name").and_then(Value::as_str).unwrap_or_default().to_owned(),
            strips: of("strips").map(Strip::from_json).collect(),
            channels: of("channels").map(|c| c.as_u64().unwrap_or(0) as u16).collect(),
        }
    }
}

/// The most mixes a project keeps.
pub const MIXES: usize = 16;

impl Project {
    /// Keeps the mixer as it stands under `name`, over one of that name or after the others; its place. None when
    /// there is no room for one more.
    pub fn keep_mix(&mut self, name: &str) -> Option<usize> {
        let channels = self.channels.iter().map(|c| c.id).collect();
        let mix = Mix { name: name.to_owned(), strips: self.strips.as_slice().into(), channels };
        let there = self.mixes.iter().position(|m| m.name == name);
        match there {
            Some(n) => self.mixes[n] = mix,
            None if self.mixes.len() < MIXES => self.mixes.push(mix),
            None => return None,
        }
        there.or(self.mixes.len().checked_sub(1))
    }

    /// Puts the strips back as mix `n` has them, wherever they are now: all but their names, colours and what plays
    /// into them. Strips added since stay as they are; ways to strips that are gone are left out.
    pub fn recall_mix(&mut self, n: usize) {
        let Some(mix) = self.mixes.get(n).cloned() else { return };
        // From the place a strip or channel had then to the one it has now.
        let strip = |k: usize| {
            let id = mix.strips.get(k)?.id;
            self.strips.iter().position(|s| s.id == id)
        };
        let channel = |k: usize| {
            let id = mix.channels.get(k)?;
            self.channels.iter().position(|c| c.id == *id)
        };
        let put: Vec<(usize, Strip)> = (0..mix.strips.len())
            .filter_map(|k| {
                let (at, mut s) = (strip(k)?, mix.strips[k].clone());
                s.sends.retain_mut(|x| strip(x.to).map(|to| x.to = to).is_some());
                s.output = if s.output == NOWHERE { NOWHERE } else { strip(s.output).unwrap_or(0) };
                s.inserts.iter_mut().for_each(|i| i.key = i.key.and_then(|k| k.moved(channel, strip)));
                s.followers.retain_mut(|f| f.from.moved(channel, strip).map(|k| f.from = k).is_some());
                Some((at, s))
            })
            .collect();
        for (at, s) in put {
            let now = &mut self.strips[at];
            let (name, colour) = (std::mem::take(&mut now.name), now.colour);
            *now = Strip { name, colour, ..s };
        }
        // With a strip added since on the way, one put back may lead round to itself.
        for i in 1..self.strips.len() {
            let round: Vec<usize> = (0..self.strips.len()).filter(|&to| !self.can_route(i, to)).collect();
            let s = &mut self.strips[i];
            s.sends.retain(|x| !round.contains(&x.to));
            if round.contains(&s.output) {
                s.output = 0;
            }
        }
    }

    /// Lets go of what keys strip `i`'s slots where that is not here, or waits for this strip: effects brought from
    /// another strip or another project name places that may be neither.
    pub fn settle_keys(&mut self, i: usize) {
        for k in 0..SLOTS {
            let keeps = match self.strips[i].inserts[k].key {
                Some(Ear::Channel(c)) => c < self.channels.len(),
                Some(Ear::Strip(s)) => self.can_route(s, i),
                None => true,
            };
            if !keeps {
                self.strips[i].inserts[k].key = None;
            }
        }
    }

    /// A place for `plugin` in the project's list, its own when it is there already with the same state.
    pub fn add_plugin(&mut self, plugin: PluginRef) -> u16 {
        let n = self.plugins.iter().position(|p| *p == plugin).unwrap_or_else(|| {
            self.plugins.push(plugin);
            self.plugins.len() - 1
        });
        n as u16
    }

    /// A place for the recording of a space at `path`, its own when it is there already.
    pub fn add_impulse(&mut self, path: PathBuf) -> u16 {
        let n = self.impulses.iter().position(|p| *p == path).unwrap_or_else(|| {
            self.impulses.push(path);
            self.impulses.len() - 1
        });
        n as u16
    }

    /// A strip after the last, into the master; its place.
    pub fn add_strip(&mut self, name: &str) -> usize {
        self.strips.push(Strip::new(name));
        self.give_ids();
        self.strips.len() - 1
    }

    /// Strip `i` again right after itself, with its effects and sends; its place. The master's copy is a strip.
    pub fn clone_strip(&mut self, i: usize) -> usize {
        let Some(st) = self.strips.get(i) else { return i };
        let copy = Strip { id: 0, name: format!("{} copy", st.name), solo: false, ..st.clone() };
        self.strips.push(copy);
        self.give_ids();
        let last = self.strips.len() - 1;
        self.move_strip(last, i + 1);
        i + 1
    }

    /// A plain strip after strip `i` and the group it may hold, to play what `i` put out in its stead: it goes where
    /// `i` goes, sends what `i` sends, and what followed `i` or was keyed by it listens to it. `i` is muted. Its place.
    pub fn stand_in(&mut self, i: usize, name: &str) -> usize {
        let Some(st) = self.strips.get_mut(i) else { return i };
        // What it plays has been through the fader, which a send before the fader has not.
        let fader = st.volume.max(0.001);
        let sends = st.sends.iter().map(|x| match x.pre {
            true => SendTo { level: (x.level / fader).min(1.0), ..*x },
            false => *x,
        });
        let new = Strip {
            volume: 1.0,
            colour: st.colour,
            solo: st.solo,
            output: st.output,
            sends: sends.collect(),
            ..Strip::new(name)
        };
        (st.mute, st.solo) = (true, false);
        self.strips.push(new);
        self.give_ids();
        let place = self.members(i).into_iter().max().unwrap_or(i).max(i) + 1;
        self.move_strip(self.strips.len() - 1, place);
        for s in &mut self.strips {
            let ears =
                s.followers.iter_mut().map(|f| &mut f.from).chain(s.inserts.iter_mut().filter_map(|x| x.key.as_mut()));
            ears.filter(|e| **e == Ear::Strip(i)).for_each(|e| *e = Ear::Strip(place));
        }
        // Moves of the fader are in the sound already; those of a send go with the send.
        self.aim_automation(|id| match id.slot {
            Slot::Strip if usize::from(id.strip) == i && (STRIP_SEND..STRIP_DELAY).contains(&id.index) => {
                Some(ParamId { strip: place as u16, ..id })
            }
            _ => Some(id),
        });
        place
    }

    /// Takes strip `i` away: what played into it plays into the master, sends to it go. The master stays.
    pub fn remove_strip(&mut self, i: usize) {
        if i == 0 || i >= self.strips.len() {
            return;
        }
        self.strips.remove(i);
        self.replace_strips(|k| (k != i).then(|| k - usize::from(k > i)));
    }

    /// Strip `from` carried to place `to`, every way into and out of it kept. The master stays first.
    pub fn move_strip(&mut self, from: usize, to: usize) {
        let n = self.strips.len();
        if from == 0 || from >= n || to == from {
            return;
        }
        let to = to.clamp(1, n - 1);
        let st = self.strips.remove(from);
        self.strips.insert(to, st);
        self.replace_strips(|k| Some(carried(k, from, to)));
    }

    /// Every place a strip is named, put to where `at` says it went; none where it is gone.
    fn replace_strips(&mut self, at: impl Fn(usize) -> Option<usize>) {
        for st in &mut self.strips {
            st.sends.retain_mut(|x| at(x.to).map(|k| x.to = k).is_some());
            st.followers.retain_mut(|f| f.from.moved(Some, &at).map(|k| f.from = k).is_some());
            st.inserts.iter_mut().for_each(|i| i.key = i.key.and_then(|k| k.moved(Some, &at)));
            if st.output != NOWHERE {
                st.output = at(st.output).unwrap_or(0);
            }
        }
        for c in &mut self.channels {
            c.strip = at(c.strip).unwrap_or(0);
            // A place in the list is an output's number, so one whose strip is gone goes with the channel.
            let own = c.strip;
            c.outputs.iter_mut().for_each(|o| *o = at(*o).unwrap_or(own));
            c.pad_strips(&at);
        }
        for t in &mut self.tracks {
            t.strip = at(t.strip).unwrap_or(0);
        }
        self.aim_automation(|id| match id.slot {
            Slot::Strip | Slot::Insert(_) if !of_song(id) => {
                at(usize::from(id.strip)).map(|k| ParamId { strip: k as u16, ..id })
            }
            _ => Some(id),
        });
    }

    /// Slot `from` of strip `i` carried to slot `to`, those between moving up.
    pub fn move_insert(&mut self, i: usize, from: usize, to: usize) {
        let Some(st) = self.strips.get_mut(i).filter(|s| from.max(to) < s.inserts.len()) else { return };
        if from < to {
            st.inserts[from..=to].rotate_left(1);
        } else {
            st.inserts[to..=from].rotate_right(1);
        }
        for f in &mut st.followers {
            if let Slot::Insert(k) = f.slot {
                f.slot = Slot::Insert(carried(usize::from(k), from, to) as u8);
            }
        }
        self.aim_automation(|id| match id.slot {
            Slot::Insert(k) if usize::from(id.strip) == i => {
                Some(ParamId { slot: Slot::Insert(carried(usize::from(k), from, to) as u8), ..id })
            }
            _ => Some(id),
        });
    }

    pub fn remove_send(&mut self, i: usize, k: usize) {
        let Some(st) = self.strips.get_mut(i).filter(|s| k < s.sends.len()) else { return };
        st.sends.remove(k);
        // The level's index after that; none for the send's own.
        let left = |slot: Slot, index: u8| match usize::from(index.saturating_sub(STRIP_SEND)) {
            n if slot != Slot::Strip || !(STRIP_SEND..STRIP_DELAY).contains(&index) || n < k => Some(index),
            n if n == k => None,
            _ => Some(index - 1),
        };
        st.followers.retain_mut(|f| left(f.slot, f.index).map(|n| f.index = n).is_some());
        self.aim_automation(|id| match usize::from(id.strip) == i {
            true => left(id.slot, id.index).map(|index| ParamId { index, ..id }),
            false => Some(id),
        });
    }

    /// Whether strip `from` can play into strip `to` without its sound coming back to it.
    pub fn can_route(&self, from: usize, to: usize) -> bool {
        if from == 0 || from >= self.strips.len() || to >= self.strips.len() {
            return false;
        }
        let mut seen = vec![to];
        let mut next = 0;
        while let Some(&at) = seen.get(next) {
            if at == from {
                return false;
            }
            next += 1;
            // The master plays into nothing.
            let Some(st) = self.strips.get(at).filter(|_| at > 0) else { continue };
            // A strip that listens to this one waits for it, too.
            let listeners = self.strips.iter().enumerate().filter(|(_, s)| s.hears(Ear::Strip(at))).map(|(k, _)| k);
            for k in st.sends.iter().map(|x| x.to).chain([st.output]).chain(listeners) {
                if !seen.contains(&k) {
                    seen.push(k);
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use djsugar_studio::param::STRIP_GAIN;

    use super::super::{Clip, Kind, Point};
    use super::*;
    use crate::create::TEMPO;

    fn aimed(p: &Project) -> Vec<ParamId> {
        let of = |c: &Clip| match c.kind {
            Kind::Automation { param, .. } => Some(param),
            _ => None,
        };
        p.clips.iter().filter_map(of).collect()
    }

    fn riding(ids: &[ParamId]) -> Project {
        let mut p = Project::default();
        let ride = |&param| Clip::new(1, 0, 16, Kind::Automation { param, points: vec![Point::new(0.0, 0.5)] });
        p.clips = ids.iter().map(ride).collect();
        p
    }

    #[test]
    fn a_moved_strip_keeps_its_routes_and_automation_and_a_removed_one_takes_them() {
        let gain = |n| ParamId::new(n, Slot::Strip, STRIP_GAIN);
        let mut p = riding(&[gain(1), gain(3), TEMPO]);
        p.strips[2].sends = vec![SendTo { to: 3, level: 0.5, pre: false }];
        p.track_mut(1).strip = 3;
        p.move_strip(3, 1);
        assert_eq!((p.strips[1].name.as_str(), p.strips[3].sends[0].to, p.track(1).strip), ("FX", 1, 1));
        assert_eq!((aimed(&p), p.channels[0].strip), (vec![gain(2), gain(1), TEMPO], 2));
        p.remove_strip(1);
        assert_eq!((aimed(&p), p.strips[2].sends.len(), p.track(1).strip), (vec![gain(1), TEMPO], 0, 0));
        assert_eq!(p.clone_strip(1), 2);
        assert_eq!(
            (p.strips[2].name.as_str(), p.channels[4].strip),
            ("Drums copy", 3),
            "the bass plays on into its own"
        );
    }

    #[test]
    fn automation_follows_a_moved_slot_and_a_send_taken_out() {
        let slot = |k| ParamId::new(1, Slot::Insert(k), 0);
        let send = |k| ParamId::new(1, Slot::Strip, STRIP_SEND + k);
        let mut p = riding(&[slot(0), slot(2), send(0), send(1)]);
        p.strips[1].sends = vec![SendTo { to: 2, level: 0.5, pre: false }, SendTo { to: 3, level: 0.6, pre: false }];
        p.strips[1].inserts[0] = Insert::new(3);
        p.move_insert(1, 0, 2);
        p.remove_send(1, 0);
        assert_eq!((aimed(&p), p.strips[1].inserts[2].kind), (vec![slot(2), slot(1), send(0)], 3));
        assert_eq!(p.strips[1].sends[0].to, 3);
    }

    #[test]
    fn a_kept_mix_comes_back_to_the_strips_wherever_they_are() {
        let mut p = Project::default();
        p.strips[1].volume = 0.3;
        p.strips[1].sends = vec![SendTo { to: 3, level: 0.5, pre: true }, SendTo { to: 2, level: 0.4, pre: false }];
        p.strips[2].inserts[1] = Insert { key: Some(Ear::Channel(0)), ..Insert::new(6) };
        assert_eq!((p.keep_mix("Verse"), p.keep_mix("Drop"), p.keep_mix("Verse")), (Some(0), Some(1), Some(0)));
        // The strips moved and one gone, the kick last, the drums louder and into a new strip.
        p.move_strip(3, 1);
        p.remove_strip(3);
        p.move_channel(0, 4);
        let new = p.add_strip("New");
        (p.strips[2].volume, p.strips[2].output, p.strips[2].name) = (1.0, new, "Drums!".into());
        p.strips[2].sends.clear();
        p.recall_mix(0);
        let s = &p.strips[2];
        assert_eq!((s.name.as_str(), s.volume, s.output), ("Drums!", 0.3, 0));
        assert_eq!(s.sends, [SendTo { to: 1, level: 0.5, pre: true }], "the way to the strip that is gone is too");
        assert_eq!(p.strips[new].name, "New");
        p = Project::default();
        p.strips[2].inserts[1] = Insert { key: Some(Ear::Channel(0)), ..Insert::new(6) };
        p.keep_mix("A");
        p.move_channel(0, 4);
        p.strips[2].inserts[1].key = None;
        p.recall_mix(0);
        assert_eq!(p.strips[2].inserts[1].key, Some(Ear::Channel(4)), "keyed by the kick, where it is now");
    }

    #[test]
    fn a_strip_that_stands_in_for_another_goes_where_it_went() {
        let mut p = Project::default();
        (p.strips[1].volume, p.strips[1].output, p.strips[1].solo) = (0.5, 3, true);
        p.strips[1].sends = vec![SendTo { to: 2, level: 0.4, pre: false }, SendTo { to: 3, level: 0.3, pre: true }];
        p.strips[2].followers = vec![Follow::new(Ear::Strip(1), Slot::Strip, 0, 1.0, 0.2)];
        p.strips[2].inserts[0] = Insert { key: Some(Ear::Strip(1)), ..Insert::new(6) };
        assert_eq!(p.stand_in(1, "Drums audio"), 2);
        let (old, new) = (&p.strips[1], &p.strips[2]);
        assert!(old.mute && !old.solo && !new.mute && new.solo);
        assert_eq!((new.name.as_str(), new.volume, new.output), ("Drums audio", 1.0, 4));
        let sends: Vec<_> = new.sends.iter().map(|x| (x.to, x.level)).collect();
        assert_eq!(sends, [(3, 0.4), (4, 0.6)]);
        assert_eq!((p.strips[3].followers[0].from, p.strips[3].inserts[0].key), (Ear::Strip(2), Some(Ear::Strip(2))));
        // One that holds a group: after all that is in it, which still plays into it.
        let mut p = Project::default();
        p.strips[1].group = Group::Open;
        p.strips[2].output = 1;
        assert_eq!((p.stand_in(1, "Group audio"), p.members(1)), (3, vec![2]));
    }

    #[test]
    fn a_recalled_mix_never_leads_round() {
        let mut p = Project::default();
        p.strips[1].output = 2;
        p.keep_mix("A");
        p.strips[1].output = 0;
        let new = p.add_strip("New");
        p.strips[2].output = new;
        p.strips[new].output = 1;
        p.recall_mix(0);
        assert!((1..p.strips.len()).all(|i| p.strips[i].output == 0 || p.can_route(i, p.strips[i].output)));
    }

    #[test]
    fn a_route_that_comes_back_is_refused() {
        let mut p = Project::default();
        p.strips[1].output = 2;
        p.strips[2].sends = vec![SendTo { to: 3, level: 0.5, pre: false }];
        assert!(p.can_route(1, 3) && !p.can_route(3, 1) && !p.can_route(2, 2) && !p.can_route(0, 1));
    }

    #[test]
    fn a_strip_keys_an_effect_on_another_wherever_the_two_go() {
        let mut p = Project::default();
        p.strips[2].inserts[0] = Insert { key: Some(Ear::Strip(1)), ..Insert::new(6) };
        assert!(!p.can_route(2, 1), "the drums cannot wait for the bass that waits for them");
        assert_eq!(Insert::from_json(&p.strips[2].inserts[0].to_json()), p.strips[2].inserts[0]);
        p.keep_mix("A");
        p.move_strip(3, 1);
        assert_eq!(p.strips[3].inserts[0].key, Some(Ear::Strip(2)));
        p.strips[3].inserts[0].key = None;
        p.recall_mix(0);
        assert_eq!(p.strips[3].inserts[0].key, Some(Ear::Strip(2)), "where the drums are now");
        p.remove_strip(2);
        assert_eq!(p.strips[2].inserts[0].key, None);
    }

    #[test]
    fn effects_brought_to_a_strip_drop_keys_it_cannot_hear() {
        let mut p = Project::default();
        let keyed = |k| Insert { key: Some(k), ..Insert::new(6) };
        p.strips[1].output = 2;
        let brought = [Ear::Strip(9), Ear::Strip(2), Ear::Strip(1), Ear::Channel(40), Ear::Strip(3), Ear::Channel(0)];
        for (slot, k) in p.strips[1].inserts.iter_mut().zip(brought) {
            *slot = keyed(k);
        }
        p.settle_keys(1);
        let left: Vec<_> = p.strips[1].inserts[..6].iter().map(|x| x.key).collect();
        assert_eq!(left, [None, None, None, None, Some(Ear::Strip(3)), Some(Ear::Channel(0))]);
        assert!(p.can_route(1, 2), "it still plays where it did");
    }

    #[test]
    fn an_older_files_inserts_and_send_are_read() {
        let v = json!({"name": "Old", "inserts": [[3.0, 0.25, 0.5], [0.0]], "send": [2, 0.4]});
        let s = Strip::from_json(&v);
        assert_eq!((s.inserts[0].kind, s.inserts[0].knobs[0], s.output), (3, 0.25, 0));
        assert_eq!(s.sends, [SendTo { to: 2, level: 0.4, pre: false }]);
    }

    #[test]
    fn followers_and_plugin_outputs_go_along_with_what_they_name() {
        let mut p = Project::default();
        let on = |from, slot, index| Follow::new(from, slot, index, 1.0, 0.2);
        p.strips[2].inserts[0] = Insert::new(3);
        p.strips[2].sends = vec![SendTo { to: 3, level: 0.5, pre: false }, SendTo { to: 0, level: 0.5, pre: false }];
        p.strips[2].followers = vec![
            on(Ear::Channel(1), Slot::Insert(0), 2),
            on(Ear::Strip(1), Slot::Strip, STRIP_GAIN),
            on(Ear::Strip(3), Slot::Strip, STRIP_SEND + 1),
        ];
        p.channels[4].outputs = vec![3, 1];
        assert!(!p.can_route(2, 1), "the bass's strip waits for the drums'");
        assert!(p.can_route(1, 2));
        p.move_insert(2, 0, 3);
        p.remove_send(2, 0);
        p.move_channel(1, 0);
        p.move_strip(3, 1);
        let f = &p.strips[3].followers;
        assert_eq!((f[0].from, f[0].slot), (Ear::Channel(0), Slot::Insert(3)));
        assert_eq!((f[1].from, f[2].from, f[2].index), (Ear::Strip(2), Ear::Strip(1), STRIP_SEND));
        assert_eq!(p.channels[4].outputs, [1, 2]);
        p.remove_strip(1);
        assert_eq!(p.strips[2].followers.len(), 2);
        assert_eq!(p.channels[4].outputs, [p.channels[4].strip, 1], "the first output's strip is gone");
        p.remove_channel(0);
        assert_eq!(p.strips[2].followers.len(), 1);
    }

    #[test]
    fn a_pads_strip_goes_along_with_it() {
        let mut p = Project::default();
        let mut kit = super::super::pads::Kit::drums();
        (kit.pads[0].strip, kit.pads[2].strip) = (Some(1), Some(3));
        let c = p.add_channel("Pads", super::super::Sound::Kit(kit));
        let strips = |p: &Project| match &p.channels[c].sound {
            super::super::Sound::Kit(k) => (k.pads[0].strip, k.pads[2].strip),
            _ => (None, None),
        };
        p.move_strip(3, 1);
        assert_eq!(strips(&p), (Some(2), Some(1)));
        p.remove_strip(1);
        assert_eq!(strips(&p), (Some(1), None), "gone, it goes with its channel again");
    }
}
