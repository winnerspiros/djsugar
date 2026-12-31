//! The built-in instruments: a synth (subtractive, wavetable, FM), a sampler, a drum machine and an 808 bass; the deep
//! synth with the trio and the bass in front of it; strings and bars worked out from how they move; a drawbar
//! organ; one drum designed from the ground up; an electric piano; and a piano.

mod bass;
pub mod deep;
pub mod drum;
mod drums;
pub mod epiano;
mod front;
pub mod kit;
pub mod knobs;
pub mod multi;
pub mod organ;
pub mod piano;
pub mod presets;
pub mod region;
pub mod sampler;
pub mod shape;
mod struck;
mod synth;
mod trio;
pub mod wavetable;

use std::sync::Arc;

use std::ops::Range;

use serde::{Deserialize, Serialize};

pub use deep::{DEEP_PARAMS, Deep};
pub use drums::{
    BASS_PARAMS, Bass808, DRUM_PARAMS, DrumMachine, KEYS as DRUM_KEYS, PARTS as DRUM_PARTS, hit as drum_hit,
};
pub use region::Region;
pub use sampler::{FIRST_SLICE_KEY, SAMPLER_PARAMS, Sampler};
pub use synth::{SYNTH_PARAMS, Synth};

use self::knobs::{Group, Knob, Shown};
use self::wavetable::Table;
use crate::fx::Transport;
use crate::mixer::Stereo;
use crate::param::Desc;
use crate::sample::Bank;

/// Something that plays notes. `render` adds to the buffers, any length at a time, from one thread or another
/// (never two at once); nothing allocates after it is built.
pub trait Instrument: Send + std::fmt::Debug {
    fn note_on(&mut self, key: u8, velocity: f32);
    fn note_off(&mut self, key: u8);
    /// A note about to be let go is to fade `1 + by` times as fast; those that ring by themselves ignore it.
    fn hurry(&mut self, _key: u8, _by: f32) {}
    /// Every sounding note let go at once (stop, loop wrap, seek).
    fn all_off(&mut self);
    /// A note was struck on another of this same instrument, one a voice: what it silences or counts here follows.
    fn beside(&mut self, _key: u8, _velocity: f32) {}
    /// A sounding note bent (semitones), pressed and slid (0 to 1); instruments without expression ignore it.
    fn expression(&mut self, _key: u8, _bend: f32, _pressure: f32, _slide: f32) {}
    /// The MIDI channel, 0 to 15, the next note of `key` goes out on; only plugins have more than one.
    fn channel(&mut self, _key: u8, _channel: u8) {}
    /// A sounding note placed left (-1) to right (1); instruments without voices of their own ignore it.
    fn pan(&mut self, _key: u8, _pan: f32) {}
    /// Where the song is, told before each step's notes; instruments with nothing in time with it ignore it.
    fn transport(&mut self, _t: Transport) {}
    /// No voice sounds, so `render` would add nothing until the next note.
    fn idle(&self) -> bool {
        false
    }
    /// Frames its sound comes late.
    fn latency(&self) -> usize {
        0
    }
    /// Turns knob `index`, while voices sound too.
    fn set(&mut self, index: usize, value: f32);
    /// Turns knob `index` of the shape around it ([`shape::KNOBS`]); one played plain has none.
    fn shape(&mut self, _index: usize, _value: f32) {}
    fn render(&mut self, left: &mut [f32], right: &mut [f32]);
    /// [`Instrument::render`] over the frames `at` of `out`, for an instrument with several outputs: those past the
    /// first are added to `extras` as far as there are any, the rest to `out`.
    fn render_split(&mut self, out: &mut Stereo, _extras: &mut [Stereo], at: Range<usize>) {
        self.render(&mut out.l[at.clone()], &mut out.r[at]);
    }
}

/// Which built-in instrument a track plays, with its knob values (missing ones take their defaults).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InstrumentSpec {
    pub kind: Kind,
    #[serde(default)]
    pub params: Vec<f32>,
    /// The knobs of the [`shape`] its notes pass through; empty plays it plain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shape: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Synth,
    /// A bank sample, whole or cut into slices (frame ranges) that play from key 36 up.
    Sampler {
        sample: u32,
        slices: Vec<(usize, usize)>,
    },
    /// Regions of bank samples on their own keys and velocities: a multi-sample, pads or slices.
    Zones {
        regions: Vec<Region>,
    },
    Drums,
    Bass808,
    /// Wavetables, FM and a modulation matrix; `table` is a bank sample read as a wavetable of its own.
    Deep {
        #[serde(default)]
        table: Option<u32>,
    },
    /// Three oscillators, a filter and an LFO: quick to set.
    Trio,
    /// One deep voice: 808s, plucked, acid, growling and wobbling basses.
    Bass,
    /// Plucked strings, struck bars, bells and glasses, modelled.
    Struck,
    /// Tone wheels behind nine drawbars, with percussion, vibrato and a turning speaker.
    Organ,
    /// One designed drum: a kick, a snare, a clap, a hat, a cymbal, a tom or a bleep.
    Drum,
    /// An electric piano: tines, reeds or a clavinet's strings in front of a pickup.
    Epiano,
    /// A piano from its strings: a grand, an upright or a honky-tonk.
    Piano,
}

impl Kind {
    /// The bank samples it plays.
    pub fn samples(&self) -> Vec<u32> {
        match self {
            Kind::Sampler { sample, .. } => vec![*sample],
            Kind::Deep { table } => table.iter().copied().collect(),
            Kind::Zones { regions } => {
                let mut ids: Vec<u32> = regions.iter().map(|r| r.sample).collect();
                ids.sort_unstable();
                ids.dedup();
                ids
            }
            _ => Vec::new(),
        }
    }
}

impl InstrumentSpec {
    pub fn new(kind: Kind) -> Self {
        Self { kind, params: Vec::new(), shape: Vec::new() }
    }

    pub fn descs(&self) -> &'static [Desc] {
        match self.kind {
            Kind::Synth => &SYNTH_PARAMS,
            Kind::Sampler { .. } | Kind::Zones { .. } => &SAMPLER_PARAMS,
            Kind::Drums => &DRUM_PARAMS,
            Kind::Bass808 => &BASS_PARAMS,
            Kind::Deep { .. } => &DEEP_PARAMS,
            Kind::Trio => &trio::PARAMS,
            Kind::Bass => &bass::PARAMS,
            Kind::Struck => &struck::PARAMS,
            Kind::Organ => &organ::PARAMS,
            Kind::Drum => &drum::PARAMS,
            Kind::Epiano => &epiano::PARAMS,
            Kind::Piano => &piano::PARAMS,
        }
    }

    /// The knobs with how they read, for those that say; the rest read as plain numbers.
    fn knobs(&self) -> &'static [Knob] {
        match self.kind {
            Kind::Deep { .. } => &deep::KNOBS,
            Kind::Trio => &trio::KNOBS,
            Kind::Bass => &bass::KNOBS,
            Kind::Struck => &struck::KNOBS,
            Kind::Organ => &organ::KNOBS,
            Kind::Drum => &drum::KNOBS,
            Kind::Epiano => &epiano::KNOBS,
            Kind::Piano => &piano::KNOBS,
            _ => &[],
        }
    }

    /// The knobs by section, in order; none for an instrument with a single one.
    pub fn groups(&self) -> &'static [Group] {
        match self.kind {
            Kind::Deep { .. } => &deep::GROUPS,
            Kind::Trio => &trio::GROUPS,
            Kind::Bass => &bass::GROUPS,
            Kind::Struck => &struck::GROUPS,
            Kind::Organ => &organ::GROUPS,
            Kind::Drum => &drum::GROUPS,
            Kind::Epiano => &epiano::GROUPS,
            Kind::Piano => &piano::GROUPS,
            Kind::Sampler { .. } | Kind::Zones { .. } => &sampler::GROUPS,
            _ => &[],
        }
    }

    /// How knob `i` reads.
    pub fn shown(&self, i: usize) -> Shown {
        match self.kind {
            Kind::Synth => synth::SHOWN.get(i).copied(),
            Kind::Sampler { .. } | Kind::Zones { .. } => sampler::SHOWN.get(i).copied(),
            Kind::Drums => [Shown::Decibels, Shown::Semitones, Shown::Times].get(i % 3).copied(),
            Kind::Bass808 => BASS_SHOWN.get(i).copied(),
            _ => self.knobs().get(i).map(|k| k.shown),
        }
        .unwrap_or(Shown::Plain)
    }

    /// The names knob `i` steps through, if it is a choice.
    pub fn choices(&self, i: usize) -> Option<&'static [&'static str]> {
        match self.shown(i) {
            Shown::Choice(list) => Some(list),
            _ => None,
        }
    }

    /// Whether knob `i` is laid out by ratio, as frequencies and long times are, rather than by distance.
    pub fn curve(&self, i: usize) -> bool {
        matches!(self.shown(i), Shown::Hz | Shown::Milliseconds)
            && self.descs().get(i).is_some_and(|d| d.min > 0.0 && d.max / d.min >= 40.0)
    }

    /// Value `v` of knob `i` as shown, with its unit.
    pub fn text(&self, i: usize, v: f32) -> String {
        self.shown(i).text(v)
    }

    /// Makes notes slide into each other, for a pattern with slid notes, unless its own glide already does.
    pub fn slide(&mut self) {
        let knobs: &[(usize, f32)] = match self.kind {
            Kind::Synth => &[(synth::GLIDE, 80.0)],
            Kind::Deep { .. } => &[(deep::at::GLIDE, 0.2), (deep::at::MODE, 2.0)],
            Kind::Trio => &[(trio::GLIDE, 0.2), (trio::MODE, 2.0)],
            Kind::Bass => &[(bass::GLIDE, 0.2)],
            _ => return,
        };
        if self.value(knobs[0].0) > 0.0 {
            return;
        }
        self.params = (0..self.descs().len()).map(|i| self.value(i)).collect();
        for &(i, v) in knobs {
            self.params[i] = v;
        }
    }

    /// Knob `i`'s value.
    pub fn value(&self, i: usize) -> f32 {
        self.params.get(i).copied().unwrap_or_else(|| self.descs().get(i).map_or(0.0, |d| d.default))
    }

    /// The shape's knob `i`; none where it is played plain.
    pub fn shaped(&self, i: usize) -> Option<f32> {
        let d = shape::PARAMS.get(i).filter(|_| !self.shape.is_empty())?;
        Some(self.shape.get(i).copied().unwrap_or(d.default))
    }

    pub fn build(&self, bank: &Bank, rate: f32) -> Box<dyn Instrument> {
        match self.shape.is_empty() {
            true => self.plain(bank, rate),
            false => {
                let own = self.own();
                let mut alone = self.clone();
                alone.params = (0..self.descs().len()).map(|i| if own.owns(i) { 0.0 } else { self.value(i) }).collect();
                let at = |i: Option<usize>| i.map_or(0.0, |i| self.value(i));
                let knobs = (at(own.glide), at(own.one.knob()));
                Box::new(shape::Shaped::new(rate, &self.shape, (own, knobs), || alone.plain(bank, rate)))
            }
        }
    }

    /// The knobs it glides and keeps to one voice by, which a shape around it takes over.
    fn own(&self) -> Own {
        let millis: fn(f32) -> f32 = |v| v * 0.001;
        let (glide, time, one) = match self.kind {
            Kind::Synth => (Some(synth::GLIDE), millis, One::Gliding),
            Kind::Sampler { .. } | Kind::Zones { .. } => {
                (Some(sampler::knob::GLIDE), millis, One::Voices(sampler::knob::VOICES))
            }
            Kind::Bass808 => (Some(drums::BASS_GLIDE), millis, One::Always),
            Kind::Deep { .. } => (Some(deep::at::GLIDE), knobs::seconds as fn(f32) -> f32, One::Mode(deep::at::MODE)),
            Kind::Trio => (Some(trio::GLIDE), knobs::seconds as fn(f32) -> f32, One::Mode(trio::MODE)),
            Kind::Bass => (Some(bass::GLIDE), knobs::seconds as fn(f32) -> f32, One::Always),
            _ => (None, millis, One::Never),
        };
        Own { glide, time, one }
    }

    /// The instrument alone.
    fn plain(&self, bank: &Bank, rate: f32) -> Box<dyn Instrument> {
        let mut inst: Box<dyn Instrument> = match &self.kind {
            Kind::Synth => Box::new(Synth::new(rate)),
            Kind::Sampler { sample, slices } => Box::new(Sampler::new(bank.get(*sample).cloned(), slices, rate)),
            Kind::Zones { regions } => Box::new(Sampler::of(regions, bank, rate)),
            Kind::Drums => Box::new(DrumMachine::new(rate)),
            Kind::Bass808 => Box::new(Bass808::new(rate)),
            Kind::Deep { table } => {
                let own = table.and_then(|id| Table::from_sample(bank.get(id)?)).map(Arc::new);
                Box::new(Deep::new(rate, own))
            }
            Kind::Trio => Box::new(trio::new(rate)),
            Kind::Bass => Box::new(bass::new(rate)),
            Kind::Struck => Box::new(struck::Struck::new(rate)),
            Kind::Organ => Box::new(organ::Organ::new(rate)),
            Kind::Drum => Box::new(drum::Drum::new(rate)),
            Kind::Epiano => Box::new(epiano::Epiano::new(rate)),
            Kind::Piano => Box::new(piano::Piano::new(rate)),
        };
        for i in 0..self.descs().len() {
            inst.set(i, self.value(i));
        }
        inst
    }
}

/// How an instrument glides and keeps to one voice by knobs of its own.
#[derive(Clone, Copy, Debug)]
struct Own {
    glide: Option<usize>,
    /// Its glide knob in seconds.
    time: fn(f32) -> f32,
    one: One,
}

/// When an instrument plays one note at a time.
#[derive(Clone, Copy, Debug)]
enum One {
    Never,
    Always,
    /// While it glides.
    Gliding,
    /// By a knob of many, one struck anew or one joined.
    Mode(usize),
    /// By how many voices a knob leaves it.
    Voices(usize),
}

impl One {
    fn knob(self) -> Option<usize> {
        match self {
            One::Mode(i) | One::Voices(i) => Some(i),
            _ => None,
        }
    }
}

impl Own {
    fn owns(&self, i: usize) -> bool {
        self.glide == Some(i) || self.one.knob() == Some(i)
    }
}

/// How the 808's knobs read.
const BASS_SHOWN: [Shown; BASS_PARAMS.len()] =
    [Shown::Semitones, Shown::Milliseconds, Shown::Percent, Shown::Milliseconds, Shown::Semitones, Shown::Decibels];

/// Voices an instrument keeps; the oldest is taken when all sound.
pub const VOICES: usize = 16;

/// Picks the voice for a new note: a free one, or else the one sounding longest.
pub(crate) fn pick_voice(voices: impl Iterator<Item = (bool, u64)>) -> usize {
    let mut oldest = (0, u64::MAX);
    for (i, (free, started)) in voices.enumerate() {
        if free {
            return i;
        }
        if started < oldest.1 {
            oldest = (i, started);
        }
    }
    oldest.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rt_guard::assert_no_alloc;

    fn play(inst: &mut dyn Instrument, key: u8, frames: usize) -> (Vec<f32>, Vec<f32>) {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        assert_no_alloc(|| {
            inst.note_on(key, 1.0);
            for (a, b) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                inst.render(a, b);
            }
        });
        (l, r)
    }

    #[test]
    fn a_key_let_go_fast_or_slow_fades_so_and_the_next_note_is_plain() {
        let rate = 16_000.0;
        let mut bank = Bank::default();
        let tone = (0..32_000).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
        bank.insert(1, crate::Sample::mono(rate, tone));
        for kind in [
            Kind::Synth,
            Kind::Deep { table: None },
            Kind::Sampler { sample: 1, slices: Vec::new() },
            Kind::Struck,
            Kind::Epiano,
            Kind::Piano,
        ] {
            let mut spec = InstrumentSpec::new(kind);
            spec.params = (0..spec.descs().len()).map(|i| spec.value(i)).collect();
            let release =
                spec.descs().iter().position(|d| ["release", "damp"].iter().any(|w| d.name.to_lowercase().contains(w)));
            let release = release.expect("a release knob");
            // A fifth of a second or so, on whichever travel the knob has.
            spec.params[release] = if spec.descs()[release].max > 1.0 { 200.0 } else { 0.3 };
            let mut inst = spec.build(&bank, rate);
            let mut tail = |by: Option<f32>| {
                play(inst.as_mut(), 60, 3200);
                if let Some(by) = by {
                    inst.hurry(60, by);
                }
                inst.note_off(60);
                let (mut l, mut r) = (vec![0.0; 1600], vec![0.0; 1600]);
                for (a, b) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                    inst.render(a, b);
                }
                let left = l[800..].iter().map(|x| x * x).sum::<f32>();
                inst.all_off();
                let mut rest = (vec![0.0; 64], vec![0.0; 64]);
                (0..500).for_each(|_| inst.render(&mut rest.0, &mut rest.1));
                left
            };
            let (plain, fast, slow, after) = (tail(None), tail(Some(3.0)), tail(Some(-0.75)), tail(None));
            assert!(fast < plain * 0.2 && slow > plain * 1.3, "{:?}: {fast} {plain} {slow}", spec.kind);
            assert!((after / plain - 1.0).abs() < 0.3, "{:?}: {after} after {plain}", spec.kind);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_instrument_plays_a_notes_own_pan_bend_and_modulations_and_the_next_note_plain() {
        let rate = 24_000.0;
        let mut bank = Bank::default();
        let tone = (0..24_000).map(|i| (i as f32 * 0.1).sin() * 0.5).collect();
        bank.insert(1, crate::Sample::mono(rate, tone));
        let kinds = [
            Kind::Synth,
            Kind::Sampler { sample: 1, slices: Vec::new() },
            Kind::Drums,
            Kind::Bass808,
            Kind::Deep { table: None },
            Kind::Trio,
            Kind::Bass,
            Kind::Struck,
            Kind::Organ,
            Kind::Drum,
            Kind::Epiano,
            Kind::Piano,
        ];
        for kind in kinds {
            let key = if kind == Kind::Drums { 38 } else { 48 };
            let spec = InstrumentSpec::new(kind);
            // Bend, pressure, slide, and pan of one note; what it plays on each side.
            let play = |of: [f32; 4]| {
                let mut inst = spec.build(&bank, rate);
                let (mut l, mut r) = (vec![0.0; 9600], vec![0.0; 9600]);
                crate::rt_guard::assert_no_alloc(|| {
                    inst.note_on(key, 0.6);
                    inst.expression(key, of[0], of[1], of[2]);
                    inst.pan(key, of[3]);
                    for (a, b) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                        inst.render(a, b);
                    }
                });
                assert!(l.iter().chain(&r).all(|x| x.is_finite() && x.abs() < 4.0), "{:?} {of:?}", spec.kind);
                (l, r)
            };
            let loud = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>().sqrt();
            let (l, r) = play([0.0; 4]);
            for of in [[0.5, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]] {
                let gap: Vec<f32> = play(of).0.iter().zip(&l).map(|(a, b)| a - b).collect();
                assert!(loud(&gap) > loud(&l) * 0.02, "{:?} does not hear {of:?}", spec.kind);
            }
            let (left, right) = play([0.0, 0.0, 0.0, -1.0]);
            let was = loud(&r) / loud(&l);
            assert!(loud(&right) < loud(&left) * was * 0.3, "{:?} is not panned", spec.kind);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_plain_note_after_a_bent_bright_one_is_plain() {
        let rate = 24_000.0;
        for kind in [Kind::Drums, Kind::Bass808, Kind::Organ, Kind::Drum, Kind::Epiano, Kind::Struck, Kind::Piano] {
            let key = if kind == Kind::Drums { 50 } else { 48 };
            let spec = InstrumentSpec::new(kind);
            let turns = |first: bool| {
                let mut inst = spec.build(&Bank::default(), rate);
                let (mut l, mut r) = (vec![0.0; 48_000], vec![0.0; 48_000]);
                if first {
                    inst.note_on(key, 1.0);
                    inst.expression(key, 7.0, 0.0, 1.0);
                    inst.render(&mut l[..2400], &mut r[..2400]);
                    inst.note_off(key);
                    (0..40).for_each(|_| inst.render(&mut l, &mut r));
                }
                l.fill(0.0);
                r.fill(0.0);
                inst.note_on(key, 1.0);
                inst.render(&mut l[..2400], &mut r[..2400]);
                l[..2400].windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f32
            };
            let (alone, after) = (turns(false), turns(true));
            assert!((after - alone).abs() <= alone * 0.15 + 2.0, "{:?}: {after} turns, {alone} alone", spec.kind);
        }
    }

    /// The strongest frequency, by counting rising zero crossings.
    fn pitch(x: &[f32], rate: f32) -> f32 {
        let c = x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        c as f32 * rate / x.len() as f32
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_instrument_sounds_without_allocating() {
        let rate = 48_000.0;
        let mut bank = Bank::default();
        bank.insert(1, crate::Sample::mono(rate, (0..24_000).map(|i| (i as f32 * 0.05).sin()).collect()));
        let kinds = [
            Kind::Synth,
            Kind::Sampler { sample: 1, slices: Vec::new() },
            Kind::Drums,
            Kind::Bass808,
            Kind::Deep { table: Some(1) },
            Kind::Trio,
            Kind::Bass,
            Kind::Struck,
            Kind::Organ,
            Kind::Drum,
            Kind::Epiano,
            Kind::Piano,
        ];
        for k in kinds {
            let mut inst = InstrumentSpec::new(k.clone()).build(&bank, rate);
            let (l, _) = play(inst.as_mut(), 36, 9600);
            let peak = l.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!(peak > 0.05 && peak.is_finite(), "{k:?}: {peak}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn synth_modes_play_the_note_asked() {
        let rate = 48_000.0;
        for mode in 0..3 {
            let mut s = Synth::new(rate);
            s.set(0, mode as f32);
            s.set(7, 20_000.0);
            s.set(5, 0.0);
            s.set(3, 0.0);
            let (l, _) = play(&mut s, 69, 48_000);
            let hz = pitch(&l[4800..], rate);
            assert!((hz - 440.0).abs() < 6.0, "mode {mode}: {hz} Hz");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn synth_with_glide_slides_one_voice_to_the_next_note() {
        let rate = 48_000.0;
        let mut s = Synth::new(rate);
        s.set(16, 30.0);
        play(&mut s, 57, 4800);
        let (l, _) = play(&mut s, 69, 48_000);
        assert!((pitch(&l[9600..], rate) - 440.0).abs() < 8.0, "it reaches the new note");
        assert_eq!(s.voices.iter().filter(|v| !v.amp.is_idle()).count(), 1, "one voice slid, none started");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn an_mpe_bend_moves_only_its_own_note() {
        let rate = 48_000.0;
        let mut s = Synth::new(rate);
        s.set(0, 0.0);
        s.set(1, 3.0);
        s.set(7, 20_000.0);
        s.note_on(57, 1.0);
        s.expression(57, 12.0, 1.0, 0.0);
        s.expression(60, -12.0, 0.0, 0.0);
        let (mut l, mut r) = (vec![0.0; 48_000], vec![0.0; 48_000]);
        for (a, b) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
            s.render(a, b);
        }
        let hz = pitch(&l[4800..], rate);
        assert!((hz - 440.0).abs() < 6.0, "an octave up from 220 Hz: {hz} Hz");
        assert!(s.voices.iter().any(|v| v.key == 57 && v.pressure == 1.0));
        assert!(!s.voices.iter().any(|v| v.bend < 0.0), "a key not sounding is left alone");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_pitched_instrument_is_carried_by_a_slide_and_starts_the_next_note_plain() {
        let mut bank = Bank::default();
        // A second of A3, to be played from its own key.
        let tone = |i: i32| (i as f32 * 220.0 / 48_000.0 * std::f32::consts::TAU).sin() * 0.5;
        bank.insert(1, crate::Sample::mono(48_000.0, (0..96_000).map(tone).collect()));
        let sampler = Kind::Sampler { sample: 1, slices: Vec::new() };
        let kinds = [Kind::Synth, Kind::Deep { table: None }, Kind::Trio, Kind::Bass, Kind::Bass808, sampler];
        for kind in kinds.into_iter().chain([Kind::Organ, Kind::Piano, Kind::Epiano, Kind::Struck]) {
            let mut inst = InstrumentSpec::new(kind.clone()).build(&bank, 48_000.0);
            let mut heard = |key: Option<u8>, bend: Option<f32>| {
                if let Some(k) = key {
                    inst.note_on(k, 0.8);
                }
                let (mut l, mut r) = (vec![0.0; 24_000], vec![0.0; 24_000]);
                for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                    bend.iter().for_each(|b| inst.expression(57, *b, 0.0, 0.0));
                    inst.render(l, r);
                }
                if key.is_none() {
                    inst.note_off(57);
                    (0..1500).for_each(|_| inst.render(&mut [0.0; 64], &mut [0.0; 64]));
                }
                crate::pitch::note(&crate::Sample::mono(48_000.0, l), 4800, 24_000)
            };
            let (plain, up, next) = (heard(Some(57), None), heard(None, Some(7.0)), heard(Some(57), None));
            let (Some(plain), Some(up), Some(next)) = (plain, up, next) else {
                panic!("{kind:?}: {plain:?}, {up:?}, {next:?}")
            };
            // An octave heard for another is the ear's doing, not the slide's.
            let off = |x: f32| (x + 6.0).rem_euclid(12.0) - 6.0;
            assert!(off(up - plain - 7.0).abs() < 0.3, "{kind:?}: carried a fifth up, {plain} to {up}");
            assert!(off(next - plain).abs() < 0.3, "{kind:?}: the next note is plain, {plain} then {next}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_panned_note_sounds_on_its_side() {
        let mut s = Synth::new(48_000.0);
        s.note_on(60, 1.0);
        s.pan(60, -1.0);
        let (mut l, mut r) = (vec![0.0; 4800], vec![0.0; 4800]);
        s.render(&mut l, &mut r);
        assert!(l.iter().any(|v| v.abs() > 0.01) && r.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn voices_are_stolen_oldest_first() {
        assert_eq!(pick_voice([(false, 5), (true, 0), (false, 1)].into_iter()), 1);
        assert_eq!(pick_voice([(false, 5), (false, 2), (false, 9)].into_iter()), 1);
    }

    #[test]
    fn bass_808_slides_to_its_note() {
        let rate = 48_000.0;
        let mut b = Bass808::new(rate);
        let (l, _) = play(&mut b, 45, 24_000);
        let hz = pitch(&l[9600..], rate);
        assert!((hz - 110.0).abs() < 4.0, "{hz}");
    }

    /// Two notes over each other and let go, with `params` as they are: a third of a second in all.
    fn phrase(kind: &Kind, params: &[f32]) -> Vec<f32> {
        let rate = 16_000.0;
        let mut inst = InstrumentSpec { params: params.to_vec(), ..InstrumentSpec::new(kind.clone()) }
            .build(&Bank::default(), rate);
        inst.transport(Transport { bpm: 120.0, beat: 0.0, playing: true });
        let mut out = Vec::new();
        let mut run = |inst: &mut dyn Instrument, frames: usize| {
            let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
            for (l, r) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                inst.render(l, r);
            }
            out.extend(l);
            out.extend(r);
        };
        inst.note_on(45, 0.6);
        run(inst.as_mut(), 1600);
        inst.note_on(52, 0.9);
        run(inst.as_mut(), 1200);
        inst.note_off(52);
        inst.note_off(45);
        run(inst.as_mut(), 2400);
        out
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_knob_of_the_new_synths_is_heard() {
        use deep::{at, patch};
        let mut on = InstrumentSpec::new(Kind::Deep { table: None });
        let put = |s: &mut InstrumentSpec, knobs: &[(usize, f32)]| {
            s.params = (0..s.descs().len()).map(|i| s.value(i)).collect();
            knobs.iter().for_each(|&(i, v)| s.params[i] = v);
        };
        // Everything the deep synth has, each part a little.
        let mut knobs = vec![(at::SERIES, 0.0), (at::SUB_LEVEL, 0.5), (at::NOISE_LEVEL, 0.5), (at::GLIDE, 0.15)];
        for o in 0..patch::OSCS {
            let at = at::OSC + o * at::PER_OSC;
            let own = [(at::TABLE, 1.0), (at::POSITION, 0.4), (at::RANDOM, 0.2), (at::WARP, 1.0), (at::BEND, 0.3)];
            let more = [(at::UNISON, 3.0), (at::LEVEL, 0.5), (at::ROUTE, (o % 2) as f32), (at::RING, 0.2)];
            knobs.extend(own.iter().chain(&more).map(|&(k, v)| (at + k, v)));
        }
        knobs.extend((0..16).map(|i| (at::FM + i, 0.4)));
        for f in 0..patch::FILTERS {
            let own = [(0, 2.0), (at::CUTOFF, 80.0), (at::DRIVE, 0.4), (at::SWEEP, 1.0), (at::MIX, 0.8)];
            knobs.extend(own.iter().map(|&(k, v)| (at::FILTER + f * at::PER_FILTER + k, v)));
        }
        for e in 0..patch::ENVS {
            let own = [(at::DELAY, 0.05), (at::ATTACK, 0.1), (at::HOLD, 0.08), (at::DECAY, 0.15), (at::SUSTAIN, 0.5)];
            knobs.extend(own.iter().map(|&(k, v)| (at::ENV + e * at::PER_ENV + k, v)));
        }
        for l in 0..patch::LFOS {
            let own = [(at::SHAPE, 7.0), (at::RATE, 3.5), (at::RISE, 0.1)];
            knobs.extend(own.iter().map(|&(k, v)| (at::LFO + l * at::PER_LFO + k, v)));
        }
        knobs.extend((0..16).map(|i| (at::STEP + i, if i % 3 == 0 { 0.7 } else { -0.4 })));
        knobs.extend((0..4).map(|i| (at::MACRO + i, 0.5)));
        for r in 0..patch::ROWS {
            // LFOs, macros and the envelopes in turn, onto the levels, filters and pitch.
            let source = [4, 5, 6, 7, 15, 16, 17, 18, 3, 2, 9, 8][r];
            let target = [7, 14, 21, 28, 48, 51, 54, 55, 1, 2, 3, 5][r];
            let own = [source as f32, 0.0, target as f32, 0.3];
            knobs.extend(own.iter().enumerate().map(|(k, &v)| (at::ROW + r * at::PER_ROW + k, v)));
        }
        knobs.extend([(at::CHORUS, 0.4), (at::ECHO, 0.4), (at::ECHO_BEATS, 1.0), (at::ROOM, 0.4)]);
        put(&mut on, &knobs);

        let mut trio = InstrumentSpec::new(Kind::Trio);
        let own = [(18, 3.0), (20, 1.0), (21, 0.3), (34, 3.5), (36, 0.2), (37, 0.2), (38, 0.2), (40, 0.15), (42, 0.3)];
        put(&mut trio, &own);
        let mut bass = InstrumentSpec::new(Kind::Bass);
        let own = [(2, 0.5), (4, 0.5), (7, 1.0), (11, 0.5), (15, 1.0), (18, 0.0), (19, 3.5), (20, 0.3), (26, 0.5)];
        put(&mut bass, &own);

        for spec in [on, trio, bass] {
            assert_eq!(spec.groups().iter().map(|g| g.count).sum::<usize>(), spec.descs().len());
            let plain = phrase(&spec.kind, &spec.params);
            assert_eq!(plain, phrase(&spec.kind, &spec.params), "the same every time");
            assert!(plain.iter().all(|v| v.is_finite()) && plain.iter().any(|v| v.abs() > 0.02));
            for (i, d) in spec.descs().iter().enumerate() {
                let heard = [d.min, d.max, (d.min + d.max) * 0.5].into_iter().any(|v| {
                    let mut turned = spec.params.clone();
                    turned[i] = v;
                    let x = phrase(&spec.kind, &turned);
                    x.iter().zip(&plain).any(|(a, b)| (a - b).abs() > 1e-3)
                });
                assert!(heard, "{:?}: {} does nothing", spec.kind, d.name);
                assert!(!spec.text(i, d.default).is_empty());
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_plain_note_joined_to_a_panned_bent_one_is_plain() {
        let rate = 24_000.0;
        let mut bank = Bank::default();
        bank.insert(1, crate::Sample::mono(rate, (0..96_000).map(|i| (i as f32 * 0.07).sin() * 0.5).collect()));
        let kinds = [
            Kind::Synth,
            Kind::Deep { table: None },
            Kind::Trio,
            Kind::Bass,
            Kind::Bass808,
            Kind::Sampler { sample: 1, slices: Vec::new() },
            Kind::Organ,
            Kind::Epiano,
            Kind::Piano,
        ];
        for kind in kinds {
            let mut spec = InstrumentSpec::new(kind);
            spec.slide();
            if matches!(spec.kind, Kind::Sampler { .. }) {
                spec.params = (0..spec.descs().len()).map(|i| spec.value(i)).collect();
                (spec.params[sampler::knob::VOICES], spec.params[sampler::knob::GLIDE]) = (1.0, 20.0);
            }
            // The pianos ring a voice a key: there it is the same key struck again.
            let next = if matches!(spec.kind, Kind::Epiano | Kind::Piano) { 48 } else { 50 };
            let run = |bent: bool| {
                let mut inst = spec.build(&bank, rate);
                let (mut l, mut r) = (vec![0.0; 26_400], vec![0.0; 26_400]);
                inst.note_on(48, 0.8);
                if bent {
                    inst.expression(48, 5.0, 0.0, 0.0);
                    inst.pan(48, -1.0);
                }
                inst.render(&mut l[..2400], &mut r[..2400]);
                inst.note_on(next, 0.8);
                for (l, r) in l[2400..].chunks_mut(64).zip(r[2400..].chunks_mut(64)) {
                    inst.render(l, r);
                }
                // Once it is there: a glide takes its time.
                (l[21_600..].to_vec(), r[21_600..].to_vec())
            };
            let loud = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>().sqrt();
            let turns = |x: &[f32]| x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f32;
            let ((l, r), (pl, pr)) = (run(true), run(false));
            let (is, was) = (loud(&r) / loud(&l), loud(&pr) / loud(&pl));
            assert!((is / was - 1.0).abs() < 0.15, "{:?} is still panned: {is} for {was}", spec.kind);
            let (is, was) = (turns(&l), turns(&pl));
            assert!((is - was).abs() <= was * 0.06 + 1.0, "{:?} is still bent: {is} turns for {was}", spec.kind);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn joined_notes_bent_alike_go_on_without_a_jump() {
        let rate = 48_000.0;
        let mut bank = Bank::default();
        bank.insert(1, crate::Sample::mono(rate, (0..96_000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect()));
        let sampler = Kind::Sampler { sample: 1, slices: Vec::new() };
        for kind in [Kind::Synth, Kind::Deep { table: None }, Kind::Bass808, sampler] {
            let mut spec = InstrumentSpec::new(kind);
            spec.slide();
            if matches!(spec.kind, Kind::Sampler { .. }) {
                spec.params = (0..spec.descs().len()).map(|i| spec.value(i)).collect();
                (spec.params[sampler::knob::VOICES], spec.params[sampler::knob::GLIDE]) = (1.0, 80.0);
            }
            // Joined to the very same key and bend, the pitch stays where it is, from the first moment.
            let hz = |bend: f32| {
                let mut inst = spec.build(&bank, rate);
                let (mut l, mut r) = (vec![0.0; 14_400], vec![0.0; 14_400]);
                for (l, r) in l.chunks_mut(9600).zip(r.chunks_mut(9600)) {
                    inst.note_on(69, 0.8);
                    inst.expression(69, bend, 0.0, 0.0);
                    l.chunks_mut(64).zip(r.chunks_mut(64)).for_each(|(l, r)| inst.render(l, r));
                }
                let turns = |x: &[f32]| x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f32;
                (turns(&l[7200..9600]), turns(&l[9600..12_000]))
            };
            let (before, after) = hz(7.0);
            assert!((before - after).abs() <= before * 0.06 + 1.0, "{:?}: {before} turns, then {after}", spec.kind);
        }
    }

    #[test]
    fn a_piano_note_that_waits_for_a_voice_keeps_what_it_was_given() {
        let mut inst = InstrumentSpec::new(Kind::Piano).build(&Bank::default(), 24_000.0);
        let (mut l, mut r) = (vec![0.0; 2400], vec![0.0; 2400]);
        (40..64).for_each(|key| inst.note_on(key, 0.1));
        inst.render(&mut l[..64], &mut r[..64]);
        inst.note_on(76, 1.0);
        inst.pan(76, -1.0);
        (40..64).for_each(|key| inst.note_off(key));
        for _ in 0..10 {
            l.fill(0.0);
            r.fill(0.0);
            inst.render(&mut l, &mut r);
        }
        let loud = |x: &[f32]| x.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!(loud(&l) > 0.01 && loud(&r) < loud(&l) * 0.2, "{} {}", loud(&l), loud(&r));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn slid_notes_glide_on_every_synth_that_can() {
        for kind in [Kind::Synth, Kind::Deep { table: None }, Kind::Trio, Kind::Bass] {
            let mut spec = InstrumentSpec::new(kind);
            spec.slide();
            let mut inst = spec.build(&Bank::default(), 48_000.0);
            play(inst.as_mut(), 45, 9600);
            // An octave up, on its way: neither key yet.
            let (l, _) = play(inst.as_mut(), 57, 1200);
            let hz = pitch(&l, 48_000.0);
            assert!(hz < 215.0, "{:?}: {hz}", spec.kind);
        }
        let mut drums = InstrumentSpec::new(Kind::Drums);
        drums.slide();
        assert!(drums.params.is_empty());
    }
}
