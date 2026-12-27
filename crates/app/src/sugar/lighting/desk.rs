//! The desk behind the pro pages: the programmer, the preset pools, cue stacks on executors and
//! the undo history, merged over the auto show each frame.

use std::collections::BTreeMap;

use djsugar_light::cues::playback::{Executor, Playbacks};
use djsugar_light::cues::{CueStack, Timing};
use djsugar_light::programmer::phaser::{Effect, Shape, resting};
use djsugar_light::programmer::preset::Presets;
use djsugar_light::programmer::select::Spread;
use djsugar_light::programmer::{Attribute, Family, Programmer, Value, Values};

use djsugar_light::patch::Look;

/// Slots in each preset pool.
pub const POOL: usize = 12;
/// Playbacks on faders, then the bump pads of the busking page; the main cue list is executor 0.
pub const FADERS: usize = 8;
pub const PADS: usize = 16;
const UNDO: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pool {
    Color,
    Position,
    Beam,
    Effect,
}

impl Pool {
    pub const ALL: [Pool; 4] = [Pool::Color, Pool::Position, Pool::Beam, Pool::Effect];

    pub fn name(self) -> &'static str {
        match self {
            Pool::Color => "COLOUR",
            Pool::Position => "POSITION",
            Pool::Beam => "BEAM",
            Pool::Effect => "EFFECT",
        }
    }

    pub fn of(family: Family) -> Pool {
        match family {
            Family::Color => Pool::Color,
            Family::Position => Pool::Position,
            Family::Beam | Family::Intensity => Pool::Beam,
        }
    }

    /// The preset number of slot `n`; effects keep their own pool.
    fn id(self, n: usize) -> u32 {
        let base = match self {
            Pool::Color => 1000,
            Pool::Position => 2000,
            Pool::Beam => 3000,
            Pool::Effect => 4000,
        };
        base + n as u32
    }

    fn family(self) -> Family {
        match self {
            Pool::Color => Family::Color,
            Pool::Position => Family::Position,
            Pool::Beam | Pool::Effect => Family::Beam,
        }
    }
}

/// Where a store lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dest {
    Slot(Pool, usize),
    /// The next number of the main cue list.
    Cue,
    Fader(usize),
    Pad(usize),
}

/// What undo brings back.
#[derive(Clone)]
struct Kept {
    programmer: Programmer,
    presets: Presets,
    stacks: Vec<CueStack>,
    effects: Vec<Option<Vec<Effect>>>,
}

pub struct Desk {
    pub programmer: Programmer,
    pub presets: Presets,
    pub playbacks: Playbacks,
    /// The effect pool: whole sets of effects, laid on the selection when recalled.
    pub effects: Vec<Option<Vec<Effect>>>,
    pub storing: bool,
    /// Edits stay off the rig: the programmer is left out of the output.
    pub blind: bool,
    /// Encoders and the position pad move a tenth as far.
    pub fine: bool,
    /// Encoders spread their change across the selection in its order.
    pub fan: bool,
    pub spread: Spread,
    /// Cue fades and follows hold where they are; effects keep the beat.
    pub paused: bool,
    /// Show seconds, held while paused.
    pub clock: f64,
    pub family: Family,
    /// 0 hue and saturation, 1 emitters, 2 wheel slots.
    pub colour: u8,
    /// The effect of the programmer being edited.
    pub fx: usize,
    /// The row picked in the cue list.
    pub cue: usize,
    /// First rows shown of the long lists: fixture bar, sheet, cues.
    pub first: [usize; 3],
    /// Bump pads light while held instead of latching.
    pub flash_pads: bool,
    /// The page menu of a short screen is open.
    pub menu: bool,
    /// Executors lit by a held flash, with the master they had.
    pub flashing: Vec<(usize, f32)>,
    pub last_preset: Option<u32>,
    /// What the desk put out last frame, by fixture.
    pub out: BTreeMap<usize, Values>,
    pub said: Option<(String, std::time::Instant)>,
    /// Frames a second, smoothed.
    pub rate: f32,
    last: Option<std::time::Instant>,
    undo: Vec<Kept>,
}

impl Default for Desk {
    fn default() -> Self {
        let mut playbacks = Playbacks::default();
        let named = |name: String| CueStack { name, ..CueStack::default() };
        playbacks.executors.push(Executor::new(named("Main".into())));
        for n in 0..FADERS + PADS {
            let mut e = Executor::new(named(String::new()));
            e.master = if n < FADERS { 0.0 } else { 1.0 };
            playbacks.executors.push(e);
        }
        Self {
            programmer: Programmer::default(),
            presets: Presets::default(),
            playbacks,
            effects: vec![None; POOL],
            storing: false,
            blind: false,
            fine: false,
            fan: false,
            spread: Spread::default(),
            paused: false,
            clock: 0.0,
            family: Family::Intensity,
            colour: 0,
            fx: 0,
            cue: 0,
            first: [0; 3],
            flash_pads: false,
            menu: false,
            flashing: Vec::new(),
            last_preset: None,
            out: BTreeMap::new(),
            said: None,
            rate: 0.0,
            last: None,
            undo: Vec::new(),
        }
    }
}

/// The executor of fader `n` and of pad `n`.
pub fn fader(n: usize) -> usize {
    1 + n
}

pub fn pad(n: usize) -> usize {
    1 + FADERS + n
}

impl Desk {
    fn say(&mut self, words: String) {
        self.said = Some((words, crate::clock::now()));
    }

    fn keep(&mut self) {
        let k = Kept {
            programmer: self.programmer.clone(),
            presets: self.presets.clone(),
            stacks: self.playbacks.executors.iter().map(|e| e.stack.clone()).collect(),
            effects: self.effects.clone(),
        };
        self.undo.push(k);
        if self.undo.len() > UNDO {
            self.undo.remove(0);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn undo(&mut self) {
        let Some(k) = self.undo.pop() else { return };
        self.programmer = k.programmer;
        self.presets = k.presets;
        for (e, s) in self.playbacks.executors.iter_mut().zip(k.stacks) {
            if e.stack != s {
                e.release();
                e.stack = s;
            }
        }
        self.effects = k.effects;
        self.say("Undone".into());
    }

    /// Advances the show clock to now and fires follows.
    pub fn tick(&mut self, beat: f64, master: f32, blackout: bool) {
        let now = crate::clock::now();
        let dt = self.last.map_or(0.0, |l| now.duration_since(l).as_secs_f64());
        self.last = Some(now);
        if dt > 0.0 {
            self.rate += (1.0 / dt as f32 - self.rate) * 0.1;
        }
        self.step(dt, beat, master, blackout);
    }

    /// Advances the show clock by `dt` seconds.
    pub fn step(&mut self, dt: f64, beat: f64, master: f32, blackout: bool) {
        if !self.paused {
            self.clock += dt.max(0.0);
        }
        self.playbacks.grand_master = master;
        self.playbacks.blackout = blackout;
        self.playbacks.tick(self.clock, &self.presets);
        let blind = Programmer { highlight: self.programmer.highlight, ..Programmer::default() };
        let programmer = if self.blind { &blind } else { &self.programmer };
        self.out = self.playbacks.output(self.clock, beat, &self.presets, programmer);
    }

    /// Lays what the desk puts out over the auto show's looks.
    pub fn lay(&self, looks: &mut [Look]) {
        for (&f, v) in &self.out {
            let Some(l) = looks.get_mut(f) else { continue };
            let get = |a: Attribute| v.get(&a).copied();
            if let Some(d) = get(Attribute::Dimmer) {
                l.dimmer = d;
            }
            let white = get(Attribute::White).unwrap_or(0.0);
            for (k, a) in [Attribute::Red, Attribute::Green, Attribute::Blue].into_iter().enumerate() {
                if let Some(c) = get(a) {
                    l.color[k] = (c + white).min(1.0);
                }
            }
            if let Some(p) = get(Attribute::Pan) {
                l.pan = p * 2.0 - 1.0;
            }
            if let Some(t) = get(Attribute::Tilt) {
                l.tilt = t * 2.0 - 1.0;
            }
            if let Some(s) = get(Attribute::Strobe) {
                l.strobe = s;
            }
        }
    }

    /// The level shown for `a` of fixture `f`: the programmer's, else the output's, else resting.
    pub fn level(&self, f: usize, a: Attribute) -> f32 {
        let own = self.programmer.values.get(&f).and_then(|v| v.get(&a)).and_then(|v| match *v {
            Value::Level(l) => Some(l),
            Value::Preset(id) => self.presets.level(id, f, a),
        });
        own.or_else(|| self.out.get(&f).and_then(|v| v.get(&a)).copied()).unwrap_or_else(|| resting(a))
    }

    /// Whether the programmer holds `a` for fixture `f`.
    pub fn touched(&self, f: usize, a: Attribute) -> bool {
        self.programmer.values.get(&f).is_some_and(|v| v.contains_key(&a))
    }

    /// The first selected fixture's level, what an encoder shows.
    pub fn shown(&self, a: Attribute) -> Option<f32> {
        self.programmer.selection.order.first().map(|&f| self.level(f, a))
    }

    /// Turns an encoder: every selected fixture moves by `by`, or by its share of it when fanning.
    pub fn nudge(&mut self, a: Attribute, by: f32) {
        let by = if self.fine { by * 0.1 } else { by };
        let order = self.programmer.selection.order.clone();
        let n = order.len();
        for (i, &f) in order.iter().enumerate() {
            let share = if self.fan {
                let (k, count) = self.spread.slot(i, n);
                if count > 1 { k as f32 / (count - 1) as f32 * 2.0 - 1.0 } else { 0.0 }
            } else {
                1.0
            };
            let to = (self.level(f, a) + by * share).clamp(0.0, 1.0);
            self.programmer.values.entry(f).or_default().insert(a, Value::Level(to));
        }
    }

    /// Sets `a` on the selection outright.
    pub fn set(&mut self, a: Attribute, v: f32) {
        self.programmer.set(a, Value::Level(v));
    }

    pub fn set_colour(&mut self, rgb: [f32; 3]) {
        self.programmer.set_color(rgb);
        self.programmer.release(Attribute::White);
    }

    /// The position pad: pan and tilt set where the finger is, spread when fanning.
    pub fn aim(&mut self, pan: f32, tilt: f32) {
        if !self.fan {
            self.set(Attribute::Pan, pan);
            self.set(Attribute::Tilt, tilt);
            return;
        }
        let width = (pan - 0.5).abs() * 2.0;
        self.programmer.fan(Attribute::Pan, 0.5 - width * 0.5, 0.5 + width * 0.5, self.spread);
        self.set(Attribute::Tilt, tilt);
    }

    /// A tap on a fixture of the bar.
    pub fn pick(&mut self, f: usize) {
        self.programmer.selection.toggle(f);
        self.programmer.highlight = None;
    }

    /// Picks a group, or drops it when all of it is picked already.
    pub fn pick_all(&mut self, fixtures: Vec<usize>) {
        let s = &mut self.programmer.selection;
        if !fixtures.is_empty() && fixtures.iter().all(|f| s.contains(*f)) {
            s.order.retain(|f| !fixtures.contains(f));
        } else {
            s.add(fixtures);
        }
    }

    pub fn invert(&mut self, count: usize) {
        let s = &mut self.programmer.selection;
        s.order = (0..count).filter(|f| !s.contains(*f)).collect();
    }

    /// The first clear drops the selection, the second every value and effect.
    pub fn clear(&mut self) {
        let had = !self.programmer.selection.order.is_empty();
        if !had && !self.programmer.values.is_empty() {
            self.keep();
        }
        self.programmer.clear();
        self.storing = false;
        self.fx = 0;
        self.say(if had { "Selection dropped".into() } else { "Programmer cleared".into() });
    }

    /// A tap on a pool slot: stores into it while storing, else recalls it on the selection.
    pub fn slot(&mut self, pool: Pool, n: usize) {
        if self.storing {
            return self.store(Dest::Slot(pool, n));
        }
        if pool == Pool::Effect {
            let Some(Some(fx)) = self.effects.get(n).cloned() else { return };
            let order = self.programmer.selection.order.clone();
            self.programmer.effects = fx
                .into_iter()
                .map(|e| if order.is_empty() { e } else { Effect { fixtures: order.clone(), ..e } })
                .collect();
            self.fx = 0;
            return self.say(format!("Effect {} on", n + 1));
        }
        let id = pool.id(n);
        if self.presets.presets.contains_key(&id) {
            self.presets.apply(id, &mut self.programmer);
            self.last_preset = Some(id);
        }
    }

    pub fn filled(&self, pool: Pool, n: usize) -> bool {
        match pool {
            Pool::Effect => self.effects.get(n).is_some_and(Option::is_some),
            _ => self.presets.presets.contains_key(&pool.id(n)),
        }
    }

    /// A colour that stands for a pool slot: its stored colour, if any.
    pub fn slot_colour(&self, pool: Pool, n: usize) -> Option<[f32; 3]> {
        if pool != Pool::Color {
            return None;
        }
        let p = self.presets.presets.get(&pool.id(n))?;
        let v = p.fixtures.values().next().unwrap_or(&p.universal);
        let c = |a: Attribute| v.get(&a).copied().unwrap_or(1.0);
        Some([c(Attribute::Red), c(Attribute::Green), c(Attribute::Blue)])
    }

    /// Stores the programmer's touched values at `to`.
    pub fn store(&mut self, to: Dest) {
        self.storing = false;
        if self.programmer.values.is_empty() && self.programmer.effects.is_empty() {
            return self.say("Nothing in the programmer to store".into());
        }
        self.keep();
        let words = match to {
            Dest::Slot(Pool::Effect, n) => {
                if self.programmer.effects.is_empty() {
                    self.undo.pop();
                    return self.say("No effect running to store".into());
                }
                self.effects[n] = Some(self.programmer.effects.clone());
                format!("Stored effect {}", n + 1)
            }
            Dest::Slot(pool, n) => {
                let name = format!("{} {}", pool.name(), n + 1);
                self.presets.record(pool.id(n), &name, Some(pool.family()), &self.programmer);
                self.last_preset = Some(pool.id(n));
                format!("Stored {}", name.to_lowercase())
            }
            Dest::Cue => {
                let stack = &mut self.playbacks.executors[0].stack;
                let number = stack.cues.last().map_or(1.0, |c| (c.number + 1.0).floor());
                let timing = Timing { fade: 2.0, ..Timing::default() };
                self.cue = stack.record(number, &self.programmer, &self.presets, timing);
                format!("Stored cue {number}")
            }
            Dest::Fader(n) | Dest::Pad(n) => {
                let (e, what) = if matches!(to, Dest::Fader(_)) { (fader(n), "fader") } else { (pad(n), "pad") };
                let stack = &mut self.playbacks.executors[e].stack;
                let number = stack.cues.last().map_or(1.0, |c| c.number + 1.0);
                stack.record(number, &self.programmer, &self.presets, Timing::default());
                format!("Stored on {what} {}", n + 1)
            }
        };
        self.say(words);
    }

    /// Writes the programmer back into what it came from: the last preset recalled, else the cue running.
    pub fn update(&mut self) {
        if self.programmer.values.is_empty() {
            return self.say("Nothing in the programmer to update".into());
        }
        self.keep();
        if let Some(id) = self.last_preset
            && self.presets.update(id, &self.programmer)
        {
            return self.say("Preset updated".into());
        }
        let main = &mut self.playbacks.executors[0];
        let Some(c) = main.current().and_then(|i| main.stack.cues.get_mut(i)) else {
            self.undo.pop();
            return self.say("No cue running to update".into());
        };
        for (&f, v) in &self.programmer.values {
            c.values.entry(f).or_default().extend(v.iter().map(|(&a, &x)| (a, x)));
        }
        if !self.programmer.effects.is_empty() {
            c.effects = Some(self.programmer.effects.clone());
        }
        let n = c.number;
        self.say(format!("Cue {n} updated"));
    }

    pub fn go(&mut self) {
        self.paused = false;
        let main = &mut self.playbacks.executors[0];
        main.go(self.clock, &self.presets);
        if let Some(i) = main.current() {
            self.cue = i;
        }
    }

    pub fn back(&mut self) {
        let main = &mut self.playbacks.executors[0];
        main.back(self.clock, &self.presets);
        if let Some(i) = main.current() {
            self.cue = i;
        }
    }

    /// Runs the cue list from its picked row.
    pub fn goto(&mut self, i: usize) {
        self.cue = i;
        self.playbacks.executors[0].goto(i, self.clock, &self.presets);
    }

    /// A fader moved: up from nothing starts its stack, down to nothing lets it go.
    pub fn fade_to(&mut self, e: usize, level: f32) {
        let Some(x) = self.playbacks.executors.get_mut(e) else { return };
        let was = x.master;
        x.master = level.clamp(0.0, 1.0);
        if was <= 0.0 && x.master > 0.0 && x.current().is_none() {
            x.goto(0, self.clock, &self.presets);
        } else if x.master <= 0.0 {
            x.release();
        }
    }

    /// GO on an executor: the next cue, the first when idle.
    pub fn exec_go(&mut self, e: usize) {
        if let Some(x) = self.playbacks.executors.get_mut(e) {
            x.go(self.clock, &self.presets);
        }
    }

    /// A pad: latches its look on and off, or lights it while held.
    pub fn bump(&mut self, e: usize) {
        if self.storing {
            return self.store(Dest::Pad(e - pad(0)));
        }
        if self.flash_pads {
            return self.flash(e);
        }
        let Some(x) = self.playbacks.executors.get_mut(e) else { return };
        if x.current().is_some() {
            x.release();
        } else {
            x.goto(0, self.clock, &self.presets);
        }
    }

    /// Lights an executor at full while a finger holds it.
    pub fn flash(&mut self, e: usize) {
        let Some(x) = self.playbacks.executors.get_mut(e) else { return };
        if x.stack.cues.is_empty() || self.flashing.iter().any(|f| f.0 == e) {
            return;
        }
        self.flashing.push((e, if x.current().is_some() { x.master } else { -1.0 }));
        x.master = 1.0;
        if x.current().is_none() {
            x.goto(0, self.clock, &self.presets);
        }
    }

    pub fn unflash(&mut self, e: usize) {
        let Some(i) = self.flashing.iter().position(|f| f.0 == e) else { return };
        let (_, was) = self.flashing.swap_remove(i);
        let Some(x) = self.playbacks.executors.get_mut(e) else { return };
        if was < 0.0 {
            x.release();
            if e < pad(0) {
                x.master = 0.0;
            }
        } else {
            x.master = was;
        }
    }

    /// Adds an effect on `a` over the selection, timed in beats.
    pub fn add_effect(&mut self, a: Attribute, shape: Shape) {
        let order = self.programmer.selection.order.clone();
        if order.is_empty() {
            return self.say("Pick fixtures for the effect first".into());
        }
        let mut e = Effect::new(a, order, shape);
        e.phase = 360.0;
        e.spread = self.spread;
        if matches!(a, Attribute::Pan | Attribute::Tilt) {
            (e.low, e.high, e.relative) = (0.35, 0.65, true);
        }
        self.programmer.effects.push(e);
        self.fx = self.programmer.effects.len() - 1;
    }

    /// A circle of every selected head around where it points.
    pub fn add_circle(&mut self) {
        let order = self.programmer.selection.order.clone();
        if order.is_empty() {
            return self.say("Pick fixtures for the effect first".into());
        }
        for mut e in Effect::circle(order, 0.12, 4.0) {
            e.phase = 360.0;
            e.spread = self.spread;
            self.programmer.effects.push(e);
        }
        self.fx = self.programmer.effects.len() - 1;
    }

    pub fn effect(&mut self) -> Option<&mut Effect> {
        self.programmer.effects.get_mut(self.fx)
    }

    pub fn drop_effect(&mut self) {
        if self.fx < self.programmer.effects.len() {
            self.programmer.effects.remove(self.fx);
            self.fx = self.fx.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picked(n: usize) -> Desk {
        let mut d = Desk::default();
        d.pick_all((0..n).collect());
        d
    }

    #[test]
    fn encoders_move_the_selection_and_fan_it_in_order() {
        let mut d = picked(3);
        d.nudge(Attribute::Dimmer, 0.5);
        assert!((0..3).all(|f| (d.level(f, Attribute::Dimmer) - 0.5).abs() < 1e-6));
        d.fine = true;
        d.nudge(Attribute::Dimmer, 0.5);
        assert!((d.level(0, Attribute::Dimmer) - 0.55).abs() < 1e-6, "fine moves a tenth");
        (d.fine, d.fan) = (false, true);
        d.nudge(Attribute::Pan, 0.2);
        let pans: Vec<f32> = (0..3).map(|f| d.level(f, Attribute::Pan)).collect();
        assert!((pans[0] - 0.3).abs() < 1e-6 && (pans[1] - 0.5).abs() < 1e-6 && (pans[2] - 0.7).abs() < 1e-6);
    }

    #[test]
    fn a_stored_preset_is_recalled_and_undone() {
        let mut d = picked(2);
        d.set_colour([1.0, 0.0, 0.5]);
        d.storing = true;
        d.slot(Pool::Color, 3);
        assert!(d.filled(Pool::Color, 3) && !d.storing);
        assert_eq!(d.slot_colour(Pool::Color, 3), Some([1.0, 0.0, 0.5]));
        d.clear();
        d.clear();
        assert!(d.programmer.values.is_empty());
        d.pick(1);
        d.slot(Pool::Color, 3);
        assert_eq!(d.programmer.values[&1][&Attribute::Red], Value::Preset(Pool::Color.id(3)));
        d.undo();
        assert!(!d.programmer.values.is_empty(), "the second clear is taken back");
        d.undo();
        assert!(!d.filled(Pool::Color, 3), "then the store");
    }

    #[test]
    fn cues_go_back_and_hold_their_fade_while_paused() {
        let mut d = picked(1);
        d.set(Attribute::Dimmer, 1.0);
        d.store(Dest::Cue);
        d.set(Attribute::Dimmer, 0.2);
        d.store(Dest::Cue);
        d.clear();
        d.clear();
        assert_eq!(d.playbacks.executors[0].stack.cues.len(), 2);
        d.go();
        d.step(5.0, 0.0, 1.0, false);
        assert!((d.out[&0][&Attribute::Dimmer] - 1.0).abs() < 1e-4);
        d.go();
        d.step(0.2, 0.0, 1.0, false);
        d.paused = true;
        let held = d.out[&0][&Attribute::Dimmer];
        assert!(held < 1.0 && held > 0.2, "part way through the fade: {held}");
        d.step(0.2, 0.0, 1.0, false);
        assert_eq!(d.out[&0][&Attribute::Dimmer], held);
        d.back();
        assert_eq!(d.cue, 0);
    }

    #[test]
    fn a_flash_lights_a_pad_only_while_held_and_blind_keeps_edits_off_the_rig() {
        let mut d = picked(1);
        d.set(Attribute::Dimmer, 0.8);
        d.store(Dest::Pad(2));
        d.clear();
        d.clear();
        d.flash(pad(2));
        d.step(0.1, 0.0, 1.0, false);
        assert!((d.out[&0][&Attribute::Dimmer] - 0.8).abs() < 1e-4);
        d.unflash(pad(2));
        d.step(0.1, 0.0, 1.0, false);
        assert!(!d.out.contains_key(&0));
        d.pick(0);
        d.set(Attribute::Dimmer, 0.4);
        d.blind = true;
        d.step(0.1, 0.0, 1.0, false);
        assert!(!d.out.contains_key(&0));
        d.blind = false;
        d.step(0.1, 0.0, 0.5, false);
        assert!((d.out[&0][&Attribute::Dimmer] - 0.2).abs() < 1e-4, "under the grand master");
    }

    #[test]
    fn faders_start_and_release_their_stack() {
        let mut d = picked(1);
        d.set(Attribute::Dimmer, 1.0);
        d.store(Dest::Fader(0));
        d.clear();
        d.clear();
        d.fade_to(fader(0), 0.5);
        d.step(0.1, 0.0, 1.0, false);
        assert!((d.out[&0][&Attribute::Dimmer] - 0.5).abs() < 1e-4);
        d.fade_to(fader(0), 0.0);
        d.step(0.1, 0.0, 1.0, false);
        assert!(!d.out.contains_key(&0));
    }

    #[test]
    fn effects_run_over_the_selection_and_go_to_the_pool() {
        let mut d = picked(4);
        d.add_effect(Attribute::Dimmer, Shape::Sine);
        d.step(0.0, 0.25, 1.0, false);
        let lv: Vec<f32> = (0..4).map(|f| d.out[&f][&Attribute::Dimmer]).collect();
        assert!(lv.windows(2).any(|w| (w[0] - w[1]).abs() > 0.1), "phase spread: {lv:?}");
        d.store(Dest::Slot(Pool::Effect, 0));
        d.clear();
        d.clear();
        d.pick(2);
        d.slot(Pool::Effect, 0);
        assert_eq!(d.programmer.effects[0].fixtures, vec![2]);
    }
}
