//! The built-in instruments: a synth (subtractive, wavetable, FM), a sampler, a drum machine and an 808 bass.

pub mod deep;
mod drums;
pub mod knobs;
pub mod presets;
mod sampler;
mod synth;
pub mod wavetable;

use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub use deep::{DEEP_PARAMS, Deep};
pub use drums::{BASS_PARAMS, Bass808, DRUM_PARAMS, DrumMachine, KEYS as DRUM_KEYS, PARTS as DRUM_PARTS};
pub use sampler::{FIRST_SLICE_KEY, SAMPLER_PARAMS, Sampler};
pub use synth::{SYNTH_PARAMS, Synth};

use self::wavetable::Table;
use crate::fx::Transport;
use crate::param::Desc;
use crate::sample::Bank;

/// Something that plays notes. `render` adds to the buffers, any length at a time, from one thread or another
/// (never two at once); nothing allocates after it is built.
pub trait Instrument: Send + std::fmt::Debug {
    fn note_on(&mut self, key: u8, velocity: f32);
    fn note_off(&mut self, key: u8);
    /// Every sounding note let go at once (stop, loop wrap, seek).
    fn all_off(&mut self);
    /// A sounding note bent (semitones), pressed and slid (0 to 1); instruments without expression ignore it.
    fn expression(&mut self, _key: u8, _bend: f32, _pressure: f32, _slide: f32) {}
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
    fn render(&mut self, left: &mut [f32], right: &mut [f32]);
}

/// Which built-in instrument a track plays, with its knob values (missing ones take their defaults).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InstrumentSpec {
    pub kind: Kind,
    #[serde(default)]
    pub params: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Synth,
    /// A bank sample, whole or cut into slices (frame ranges) that play from key 36 up.
    Sampler {
        sample: u32,
        slices: Vec<(usize, usize)>,
    },
    Drums,
    Bass808,
    /// Wavetables, FM and a modulation matrix; `table` is a bank sample read as a wavetable of its own.
    Deep {
        #[serde(default)]
        table: Option<u32>,
    },
}

impl Kind {
    /// The bank samples it plays.
    pub fn samples(&self) -> Vec<u32> {
        match self {
            Kind::Sampler { sample, .. } => vec![*sample],
            Kind::Deep { table } => table.iter().copied().collect(),
            Kind::Synth | Kind::Drums | Kind::Bass808 => Vec::new(),
        }
    }
}

impl InstrumentSpec {
    pub fn new(kind: Kind) -> Self {
        Self { kind, params: Vec::new() }
    }

    pub fn descs(&self) -> &'static [Desc] {
        match self.kind {
            Kind::Synth => &SYNTH_PARAMS,
            Kind::Sampler { .. } => &SAMPLER_PARAMS,
            Kind::Drums => &DRUM_PARAMS,
            Kind::Bass808 => &BASS_PARAMS,
            Kind::Deep { .. } => &DEEP_PARAMS,
        }
    }

    /// Knob `i`'s value.
    pub fn value(&self, i: usize) -> f32 {
        self.params.get(i).copied().unwrap_or_else(|| self.descs().get(i).map_or(0.0, |d| d.default))
    }

    pub fn build(&self, bank: &Bank, rate: f32) -> Box<dyn Instrument> {
        let mut inst: Box<dyn Instrument> = match &self.kind {
            Kind::Synth => Box::new(Synth::new(rate)),
            Kind::Sampler { sample, slices } => {
                Box::new(Sampler::new(bank.get(*sample).cloned(), slices.clone(), rate))
            }
            Kind::Drums => Box::new(DrumMachine::new(rate)),
            Kind::Bass808 => Box::new(Bass808::new(rate)),
            Kind::Deep { table } => {
                let own = table.and_then(|id| Table::from_sample(bank.get(id)?)).map(Arc::new);
                Box::new(Deep::new(rate, own))
            }
        };
        for i in 0..self.descs().len() {
            inst.set(i, self.value(i));
        }
        inst
    }
}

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
        inst.note_on(key, 1.0);
        assert_no_alloc(|| {
            for (a, b) in l.chunks_mut(64).zip(r.chunks_mut(64)) {
                inst.render(a, b);
            }
        });
        (l, r)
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
}
