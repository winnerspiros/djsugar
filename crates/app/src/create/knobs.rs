//! Every knob of the project by name: where it stands for a dial, MIDI learn and automation, and what the engine is
//! told when it moves. A [`ParamId`] here names places in this project: a strip's fader, pan, sends and slots, a
//! channel's own knobs and its instrument's as that channel's source, and the song's tempo.

use djsugar_studio::automation::Scale;
use djsugar_studio::instrument::shape;
use djsugar_studio::param::{
    Desc, INSERT_MIX, INSERT_ON, ParamId, STRIP_FLIP, STRIP_FX, STRIP_GAIN, STRIP_MUTE, STRIP_PAN, STRIP_SEND,
    STRIP_SWAP, STRIP_TRIM, STRIP_WIDTH, Slot, desc,
};

use djsugar_studio::project::MOST_DELAY;

use super::outside::control;
use super::{Insert, KNOBS, Project, Sound, render};

/// How much later than the rest a strip plays: a knob of ours, which the engine takes in a new build. It lies past
/// the last send.
pub const STRIP_DELAY: u8 = STRIP_FX - 1;
/// A channel's own knobs, and where its instrument's start.
pub const CHANNEL_VOLUME: u8 = 0;
pub const CHANNEL_PAN: u8 = 1;
pub const CHANNEL_PITCH: u8 = 2;
pub const CHANNEL_KNOB: u8 = 8;
/// The song's tempo.
pub const TEMPO: ParamId = ParamId { strip: u16::MAX, slot: Slot::Strip, index: 0 };
/// What every channel that plays a tune is moved by, drums left as they are.
pub const SONG_PITCH: ParamId = ParamId { strip: u16::MAX, slot: Slot::Strip, index: 1 };

/// Whether knob `id` is the whole song's, on no strip or channel.
pub fn of_song(id: ParamId) -> bool {
    id.strip == u16::MAX
}

/// Whether knob `id` is on a channel: its own, its instrument's or its shape's.
pub fn of_channel(id: ParamId) -> bool {
    matches!(id.slot, Slot::Source | Slot::Shape)
}

const LEVEL: Desc = desc("Volume", 0.0, 1.0, 0.8);
const SEND: Desc = desc("Send", 0.0, 1.0, 0.8);
const PAN: Desc = desc("Pan", -1.0, 1.0, 0.0);
const PITCH: Desc = desc("Pitch", -24.0, 24.0, 0.0);
const SONG_PITCHES: Desc = desc("Song pitch", -12.0, 12.0, 0.0);
const TEMPOS: Desc = desc("Tempo", 60.0, 200.0, 120.0);
const MUTE: Desc = desc("Mute", 0.0, 1.0, 0.0);
const FLIP: Desc = desc("Flip polarity", 0.0, 1.0, 0.0);
const SWAP: Desc = desc("Swap sides", 0.0, 1.0, 0.0);
const EFFECTS: Desc = desc("Effects on", 0.0, 1.0, 1.0);
const WIDTH: Desc = desc("Width", 0.0, 2.0, 1.0);
const DELAY: Desc = desc("Delay", -MOST_DELAY, MOST_DELAY, 0.0);
const TRIM: Desc = desc("Trim", -24.0, 24.0, 0.0);
const MIX: Desc = desc("Mix", 0.0, 1.0, 1.0);
const ON: Desc = desc("On", 0.0, 1.0, 1.0);

/// A knob's name and values, and how a place on it (0 to 1) reads them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Knob {
    pub desc: Desc,
    pub scale: Scale,
}

impl Knob {
    fn new(desc: Desc) -> Self {
        Knob { desc, scale: Scale::Units }
    }

    /// Laid out by ratio when `curve` says so and the values allow it.
    fn curved(desc: Desc, curve: bool) -> Self {
        let ratio = curve && desc.min > 0.0;
        Knob { desc, scale: if ratio { Scale::Ratio } else { Scale::Units } }
    }

    /// The value at `place`, 0 to 1.
    pub fn value(&self, place: f32) -> f32 {
        match self.scale {
            Scale::Ratio => {
                let (a, b) = (self.desc.min, self.desc.max);
                (a * (b / a).powf(place.clamp(0.0, 1.0))).clamp(a, b)
            }
            _ => self.desc.from_unit(place),
        }
    }

    pub fn place(&self, value: f32) -> f32 {
        match self.scale {
            Scale::Ratio => {
                let (a, b) = (self.desc.min, self.desc.max);
                (value.clamp(a, b) / a).ln() / (b / a).ln()
            }
            _ => self.desc.to_unit(value),
        }
    }
}

fn switch(on: bool) -> f32 {
    f32::from(u8::from(on))
}

impl Project {
    /// What knob `id` is; none for one the project does not have.
    pub fn knob(&self, id: ParamId) -> Option<Knob> {
        let level = |desc| Knob { desc, scale: Scale::Level };
        if of_song(id) {
            let desc = [TEMPOS, SONG_PITCHES].get(usize::from(id.index)).filter(|_| id.slot == Slot::Strip)?;
            return Some(Knob::new(*desc));
        }
        if id.slot == Slot::Source {
            let ch = self.channels.get(usize::from(id.strip))?;
            return Some(match id.index {
                CHANNEL_VOLUME => level(LEVEL),
                CHANNEL_PAN => Knob::new(PAN),
                CHANNEL_PITCH => Knob::new(PITCH),
                n if let Sound::Midi(m) = &ch.sound => {
                    let cc = n.checked_sub(CHANNEL_KNOB)?;
                    m.value(cc)?;
                    Knob::new(control(cc))
                }
                n => {
                    let (spec, i) = (ch.spec()?, usize::from(n.checked_sub(CHANNEL_KNOB)?));
                    Knob::curved(*spec.descs().get(i)?, spec.curve(i))
                }
            });
        }
        if id.slot == Slot::Shape {
            self.channels.get(usize::from(id.strip))?.spec()?;
            return shape::PARAMS.get(usize::from(id.index)).copied().map(Knob::new);
        }
        let s = self.strips.get(usize::from(id.strip))?;
        if let Slot::Insert(k) = id.slot {
            let ins = s.inserts.get(usize::from(k)).filter(|i| !i.is_empty())?;
            return match id.index {
                INSERT_MIX => Some(Knob::new(MIX)),
                INSERT_ON => Some(Knob::new(ON)),
                n => {
                    let spec = render::effect(self, ins);
                    let d = spec.descs().get(usize::from(n)).filter(|_| usize::from(n) < KNOBS)?;
                    Some(Knob::curved(*d, spec.curve(usize::from(n))))
                }
            };
        }
        Some(match id.index {
            STRIP_GAIN => level(LEVEL),
            STRIP_PAN => Knob::new(PAN),
            STRIP_MUTE => Knob::new(MUTE),
            STRIP_WIDTH => Knob::new(WIDTH),
            STRIP_TRIM => Knob::new(TRIM),
            STRIP_DELAY => Knob::new(DELAY),
            STRIP_FLIP => Knob::new(FLIP),
            STRIP_SWAP => Knob::new(SWAP),
            STRIP_FX => Knob::new(EFFECTS),
            n => {
                s.sends.get(usize::from(n - STRIP_SEND))?;
                level(SEND)
            }
        })
    }

    /// Where knob `id` stands, 0 to 1 over its travel, as a dial shows it.
    pub fn learned(&self, id: ParamId) -> Option<f32> {
        let knob = self.knob(id)?;
        if of_song(id) {
            return Some(knob.place(if id == TEMPO { self.bpm } else { self.pitch }));
        }
        let n = usize::from(id.strip);
        let value = match (id.slot, id.index) {
            (Slot::Source, CHANNEL_VOLUME) => self.channels[n].volume,
            (Slot::Source, CHANNEL_PAN) => self.channels[n].pan,
            (Slot::Source, CHANNEL_PITCH) => self.channels[n].pitch,
            (Slot::Source, k) => match &self.channels[n].sound {
                Sound::Midi(m) => m.value(k - CHANNEL_KNOB)?,
                _ => self.channels[n].spec()?.value(usize::from(k - CHANNEL_KNOB)),
            },
            (Slot::Shape, k) => self.channels[n].shaped(usize::from(k)),
            (Slot::Insert(k), index) => {
                let ins = &self.strips[n].inserts[usize::from(k)];
                match index {
                    INSERT_MIX => ins.mix,
                    INSERT_ON => switch(!ins.off),
                    k => knob.desc.from_unit(ins.knobs[usize::from(k)]),
                }
            }
            (Slot::Strip, index) => {
                let s = &self.strips[n];
                match index {
                    STRIP_GAIN => s.volume,
                    STRIP_PAN => s.pan,
                    STRIP_MUTE => switch(s.mute),
                    STRIP_WIDTH => s.width,
                    STRIP_TRIM => s.trim,
                    STRIP_DELAY => s.delay,
                    STRIP_FLIP => switch(s.flip),
                    STRIP_SWAP => switch(s.swap),
                    STRIP_FX => switch(!s.fx_off),
                    k => s.sends[usize::from(k - STRIP_SEND)].level,
                }
            }
        };
        Some(knob.place(value))
    }

    /// Puts knob `id` at `place`, 0 to 1 over its travel; one the project does not have is left out.
    pub fn set_learned(&mut self, id: ParamId, place: f32) {
        let Some(knob) = self.knob(id) else { return };
        let v = knob.value(place);
        if of_song(id) {
            *(if id == TEMPO { &mut self.bpm } else { &mut self.pitch }) = v;
            return;
        }
        let n = usize::from(id.strip);
        match (id.slot, id.index) {
            (Slot::Source, CHANNEL_VOLUME) => self.channels[n].volume = v,
            (Slot::Source, CHANNEL_PAN) => self.channels[n].pan = v,
            (Slot::Source, CHANNEL_PITCH) => self.channels[n].pitch = v,
            (Slot::Source, k) => match &mut self.channels[n].sound {
                Sound::Midi(m) => m.turn(k - CHANNEL_KNOB, v),
                _ => self.channels[n].turn(usize::from(k - CHANNEL_KNOB), v),
            },
            (Slot::Shape, k) => self.channels[n].turn_shape(usize::from(k), v),
            (Slot::Insert(k), index) => {
                let ins = &mut self.strips[n].inserts[usize::from(k)];
                match index {
                    INSERT_MIX => ins.mix = v,
                    INSERT_ON => ins.off = v < 0.5,
                    k => ins.knobs[usize::from(k)] = knob.desc.to_unit(v),
                }
            }
            (Slot::Strip, index) => {
                let s = &mut self.strips[n];
                match index {
                    STRIP_GAIN => s.volume = v,
                    STRIP_PAN => s.pan = v,
                    STRIP_MUTE => s.mute = v >= 0.5,
                    STRIP_WIDTH => s.width = v,
                    STRIP_TRIM => s.trim = v,
                    STRIP_DELAY => s.delay = v,
                    STRIP_FLIP => s.flip = v >= 0.5,
                    STRIP_SWAP => s.swap = v >= 0.5,
                    STRIP_FX => s.fx_off = v < 0.5,
                    k => s.sends[usize::from(k - STRIP_SEND)].level = v,
                }
            }
        }
    }

    /// Where knob `id` starts, as [`Project::learned`] gives it: a double tap puts it there.
    pub fn start(&self, id: ParamId) -> f32 {
        let Some(knob) = self.knob(id) else { return 0.5 };
        let own = match (id.slot, id.index) {
            (Slot::Source, k) if k >= CHANNEL_KNOB => {
                let mut plain = self.channels[usize::from(id.strip)].clone();
                plain.knobs.clear();
                plain.spec().map(|s| s.value(usize::from(k - CHANNEL_KNOB)))
            }
            (Slot::Insert(k), i) if i < INSERT_ON => {
                let ins = &self.strips[usize::from(id.strip)].inserts[usize::from(k)];
                Some(knob.desc.from_unit(Insert::new(ins.kind).knobs[usize::from(i)]))
            }
            _ => None,
        };
        knob.place(own.unwrap_or(knob.desc.default))
    }

    /// What knob `id` is called, with what it is on.
    pub fn knob_label(&self, id: ParamId) -> Option<String> {
        let knob = self.knob(id)?.desc.name;
        let n = usize::from(id.strip);
        Some(match id.slot {
            _ if of_song(id) => knob.into(),
            Slot::Source | Slot::Shape => format!("{} {knob}", self.channels[n].name),
            Slot::Insert(k) => {
                let ins = &self.strips[n].inserts[usize::from(k)];
                format!("{} {} {knob}", self.strips[n].name, render::effect(self, ins).kind.name())
            }
            Slot::Strip if (STRIP_SEND..STRIP_DELAY).contains(&id.index) => {
                let to = self.strips[n].sends[usize::from(id.index - STRIP_SEND)].to;
                format!("{} to {}", self.strips[n].name, self.strips.get(to).map_or("", |s| s.name.as_str()))
            }
            Slot::Strip => format!("{} {knob}", self.strips[n].name),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::SendTo;
    use super::*;

    /// Every knob of a project with a bit of everything.
    fn all(p: &Project) -> Vec<ParamId> {
        let n = p.strips.len().max(p.channels.len()) as u16;
        let slots = [Slot::Strip, Slot::Source, Slot::Shape, Slot::Insert(0), Slot::Insert(9)];
        let ids =
            (0..n).flat_map(|s| slots.into_iter().flat_map(move |t| (0..=255).map(move |i| ParamId::new(s, t, i))));
        ids.chain([TEMPO, SONG_PITCH]).filter(|&id| p.knob(id).is_some()).collect()
    }

    /// A shape's knob is its channel's: it must not turn the mixer strip of the same number.
    #[test]
    fn a_shape_is_no_strip_knob() {
        let mut p = Project::default();
        let (id, was) = (ParamId::new(1, Slot::Shape, STRIP_GAIN), p.strips[1].volume);
        for place in [0.0, 1.0] {
            p.set_learned(id, place);
            assert_eq!(p.strips[1].volume, was);
        }
        assert!(p.knob_label(id).is_none_or(|l| l.starts_with(&p.channels[1].name)));
    }

    #[test]
    fn every_knob_shows_where_it_was_put_and_has_a_start_and_a_name() {
        let mut p = Project::default();
        p.strips[1].inserts[0] = Insert::new(2);
        p.strips[1].inserts[9] = Insert::new(14);
        p.strips[1].sends = vec![SendTo { to: 3, level: 0.5, pre: false }];
        let ids = all(&p);
        assert!(ids.len() > 150, "{}", ids.len());
        for id in ids {
            for place in [0.0, 0.25, 1.0] {
                p.set_learned(id, place);
                let got = p.learned(id).unwrap();
                let is_switch = [MUTE, FLIP, SWAP, EFFECTS, ON].contains(&p.knob(id).unwrap().desc);
                let want = if is_switch { place.round() } else { place };
                assert!((got - want).abs() < 1e-3, "{id:?} at {place} shows {got}");
            }
            assert!((0.0..=1.0).contains(&p.start(id)), "{id:?}");
            assert!(p.knob_label(id).is_some_and(|l| !l.is_empty()));
        }
        assert_eq!(p.learned(ParamId::new(1, Slot::Insert(5), 0)), None, "an empty slot has no knobs");
        p.set_learned(ParamId::new(999, Slot::Strip, STRIP_GAIN), 0.0);
    }

    #[test]
    fn a_frequency_is_laid_out_by_ratio() {
        let k = Knob::curved(desc("Freq", 20.0, 20_000.0, 1000.0), true);
        assert!((k.value(1.0 / 3.0) - 200.0).abs() < 0.1 && (k.place(2000.0) - 2.0 / 3.0).abs() < 1e-5);
    }
}
