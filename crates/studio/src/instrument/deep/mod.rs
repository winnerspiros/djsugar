//! The deep synth: four wavetable oscillators that can push each other's phase (FM) or ring together, a sub and
//! noise, two filters, three envelopes, four LFOs, a matrix that lets any of them move nearly any knob, and dirt,
//! chorus, echo and a room behind it all.

pub mod filter;
pub mod modulate;
pub mod osc;
pub mod patch;
mod voice;

use std::sync::Arc;

pub use patch::{DEEP_PARAMS, GROUPS, KNOBS, at};

use self::filter::{Pair, soft};
use self::patch::Patch;
use self::voice::{Shared, Voice};
use super::wavetable::{OWN, Table};
use super::{Instrument, VOICES};
use crate::dsp::coef;
use crate::fx::{Block, Effect, EffectKind, EffectSpec, Transport};

/// The most frames between two looks at the knobs' sources.
pub const TICK: usize = 32;
/// Voices kept past [`VOICES`], for taken ones to fade in.
const SPARE: usize = 8;
/// Keys remembered as held in mono, to fall back to.
const HELD: usize = 16;

/// Where chorus, echo and room keep their knobs in [`Deep::fx`], and their mix knob in the effect.
const EFFECTS: [(EffectKind, usize, usize); 3] =
    [(EffectKind::Chorus, at::CHORUS, 4), (EffectKind::Delay, at::ECHO, 5), (EffectKind::Reverb, at::ROOM, 3)];

#[derive(Debug)]
pub struct Deep {
    rate: f32,
    p: [f32; at::COUNT],
    patch: Patch,
    /// A knob was turned since the patch was worked out.
    stale: bool,
    voices: Vec<Voice>,
    count: u64,
    /// Keys down in mono, the newest last.
    held: [u8; HELD],
    held_count: usize,
    basic: &'static Table,
    ready: &'static [Table],
    own: Option<Arc<Table>>,
    transport: Transport,
    /// The song's place is new since the last sound.
    told: bool,
    turns: [f64; patch::LFOS],
    fx: Vec<Box<dyn Effect>>,
    tilt: [f32; 2],
    /// The volume at the end of the last tick.
    volume: f32,
    /// Frames of silence out of the effects since the last voice ended.
    quiet: usize,
}

impl Deep {
    /// With `own` as the table made from a sample.
    pub fn new(rate: f32, own: Option<Arc<Table>>) -> Self {
        Self::with(rate, Table::ready(), own)
    }

    /// The same synth with none of the ready-made tables but the basic one.
    pub fn basic(rate: f32) -> Self {
        Self::with(rate, &[], None)
    }

    fn with(rate: f32, ready: &'static [Table], own: Option<Arc<Table>>) -> Self {
        let p = DEEP_PARAMS.map(|d| d.default);
        let fx = EFFECTS.iter().filter_map(|(kind, _, _)| EffectSpec::new(kind.clone()).build(rate)).collect();
        let mut s = Self {
            rate,
            p,
            patch: Patch::new(&p, rate),
            stale: false,
            voices: (0..VOICES + SPARE).map(|_| Voice::new()).collect(),
            count: 0,
            held: [0; HELD],
            held_count: 0,
            basic: Table::basic(),
            ready,
            own,
            transport: Transport::default(),
            told: false,
            turns: [0.0; patch::LFOS],
            fx,
            tilt: [0.0; 2],
            volume: 0.0,
            quiet: usize::MAX / 2,
        };
        s.volume = s.patch.volume;
        for i in at::CHORUS..at::COUNT {
            s.effect(i);
        }
        s
    }

    /// Passes knob `i` on to the effect it belongs to.
    fn effect(&mut self, i: usize) {
        let v = self.p[i];
        let (fx, knob, v) = match i {
            at::CHORUS => (0, 4, v),
            at::CHORUS_RATE => (0, 0, v.exp2()),
            at::ECHO => (1, 5, v * 0.7),
            at::ECHO_BEATS => (1, 1, patch::echo_beats(v)),
            at::ECHO_BACK => (1, 2, v),
            at::ROOM => (2, 3, v * 0.6),
            at::ROOM_SIZE => (2, 0, v),
            _ => return,
        };
        self.fx[fx].set(knob, v);
    }

    fn table(&self, i: usize) -> &Table {
        match i {
            0 => self.basic,
            OWN => self.own.as_deref().unwrap_or(self.basic),
            i => self.ready.get(super::wavetable::place(i)).unwrap_or(self.basic),
        }
    }

    /// The knobs as they stand.
    fn refresh(&mut self) {
        if std::mem::take(&mut self.stale) {
            self.patch.read(&self.p, self.rate);
        }
    }

    /// The voice playing in mono.
    fn single(&mut self) -> Option<&mut Voice> {
        self.voices.iter_mut().filter(|v| v.is_live()).max_by_key(|v| v.started)
    }

    fn begin(&mut self, key: u8, velocity: f32) {
        let live = self.voices.iter().filter(|v| v.is_live());
        let from = live.clone().max_by_key(|v| v.started).map(|v| v.pitch).filter(|_| self.patch.glide >= 1.0);
        if live.count() >= VOICES
            // One already let go is missed the least, then the oldest.
            && let Some(v) = self.voices.iter_mut().filter(|v| v.is_live()).min_by_key(|v| (v.held, v.started))
        {
            v.take();
        }
        let free = self.voices.iter().position(Voice::is_idle);
        let i = free.unwrap_or_else(|| super::pick_voice(self.voices.iter().map(|v| (false, v.started))));
        self.voices[i].start(&self.patch, key, velocity, self.count, from);
    }

    fn let_go(&mut self, key: u8) {
        if let Some(i) = self.held[..self.held_count].iter().position(|k| *k == key) {
            self.held.copy_within(i + 1..self.held_count, i);
            self.held_count -= 1;
        }
    }

    /// Moves the free-running LFOs on by `n` frames, in step with the song while it plays.
    fn free_run(&mut self, n: usize) {
        let t = self.transport;
        for (turns, l) in self.turns.iter_mut().zip(&self.patch.lfo).filter(|(_, l)| l.used && l.mode == 0) {
            let bpm = if t.bpm > 0.0 { t.bpm } else { 120.0 };
            if l.beats == 0.0 {
                *turns += f64::from(l.rate.exp2()) * n as f64 / f64::from(self.rate);
                continue;
            }
            if self.told && t.playing {
                *turns = t.beat / f64::from(l.beats);
            }
            *turns += bpm / 60.0 / f64::from(l.beats) * n as f64 / f64::from(self.rate);
        }
        self.told = false;
    }

    /// Dirt, tilt, chorus, echo and room on what the voices made.
    fn finish(&mut self, x: &mut Pair, n: usize) {
        let (dirt, tilt) = (self.p[at::DIRT], self.p[at::TILT]);
        if dirt > 0.0 {
            // A single note goes in at 0.4, so a chord has room before it is squashed.
            let (up, down) = (0.4 + 9.2 * dirt * dirt, 2.5 / (1.0 + 3.0 * dirt));
            x.iter_mut().flat_map(|x| &mut x[..n]).for_each(|v| *v = soft(*v * up) * down);
        }
        if tilt != 0.0 {
            // The lows and highs either side of 800 Hz, one up and one down.
            let (k, high) = (coef(0.2, self.rate), (tilt * 2.0).exp2());
            for (x, s) in x.iter_mut().zip(&mut self.tilt) {
                for v in &mut x[..n] {
                    *s = *v + (*s - *v) * k;
                    *v = *s / high + (*v - *s) * high;
                }
            }
        }
        for (fx, (_, mix, _)) in self.fx.iter_mut().zip(&EFFECTS) {
            if self.p[*mix] > 0.0 {
                let [l, r] = x;
                fx.process(Block { left: &mut l[..n], right: &mut r[..n], key: None, transport: self.transport });
            }
        }
    }

    /// Frames the effects may be silent for before they sound again.
    fn gap(&self) -> usize {
        let seconds = if self.p[at::ECHO] > 0.0 {
            4.1
        } else if self.p[at::ROOM] > 0.0 || self.p[at::CHORUS] > 0.0 {
            0.3
        } else {
            0.0
        };
        (seconds * self.rate) as usize
    }
}

impl Instrument for Deep {
    fn note_on(&mut self, key: u8, velocity: f32) {
        self.refresh();
        self.count += 1;
        if self.idle() {
            self.volume = self.patch.volume;
        }
        self.quiet = 0;
        if self.patch.mode == 0 {
            self.begin(key, velocity);
            return;
        }
        self.let_go(key);
        if self.held_count == HELD {
            self.held.copy_within(1.., 0);
            self.held_count -= 1;
        }
        self.held[self.held_count] = key;
        self.held_count += 1;
        let legato = self.patch.mode == 2;
        let count = self.count;
        match self.single() {
            Some(v) if v.held || !legato => {
                let again = !(legato && v.held);
                // On from the pitch heard, with nothing else of the note before.
                v.pitch += v.bend;
                (v.bend, v.pressure, v.slide, v.pan, v.joined) = (0.0, 0.0, 0.0, 0.0, true);
                (v.key, v.to, v.velocity, v.started, v.held) = (key, f32::from(key), velocity, count, true);
                // Nothing of the last note's own stays with the next.
                (v.pan, v.bend, v.pressure, v.slide) = (0.0, 0.0, 0.0, 0.0);
                if again {
                    v.gate();
                }
            }
            old => {
                if let Some(v) = old {
                    v.take();
                }
                self.begin(key, velocity);
            }
        }
    }

    fn hurry(&mut self, key: u8, by: f32) {
        self.voices.iter_mut().filter(|v| v.key == key && v.held).for_each(|v| v.hurry(by));
    }

    fn note_off(&mut self, key: u8) {
        // Forgotten whatever the mode is now, or a key let go in another would seem to be down for good.
        self.let_go(key);
        if self.patch.mode != 0 {
            // The one voice's own key: a chord held from before mono was turned on has voices of its own to let go.
            if let Some(back) = self.held[..self.held_count].last().copied()
                && let Some(v) = self.single().filter(|v| v.held && v.key == key)
            {
                // Back to the key still down, which is let go at its own speed when its turn comes.
                (v.key, v.to) = (back, f32::from(back));
                v.hurry(0.0);
                return;
            }
        }
        for v in self.voices.iter_mut().filter(|v| v.key == key && v.held) {
            v.release();
        }
    }

    fn all_off(&mut self) {
        self.held_count = 0;
        self.voices.iter_mut().filter(|v| v.held).for_each(Voice::release);
    }

    fn expression(&mut self, key: u8, bend: f32, pressure: f32, slide: f32) {
        for v in self.voices.iter_mut().filter(|v| v.key == key && v.held) {
            if v.joined {
                v.pitch -= bend - v.bend;
            }
            (v.bend, v.pressure, v.slide) = (bend, pressure.clamp(0.0, 1.0), slide.clamp(0.0, 1.0));
        }
    }

    fn pan(&mut self, key: u8, pan: f32) {
        for v in self.voices.iter_mut().filter(|v| v.key == key && v.held) {
            v.pan = pan.clamp(-1.0, 1.0);
        }
    }

    fn transport(&mut self, t: Transport) {
        self.transport = t;
        self.told = true;
    }

    fn idle(&self) -> bool {
        self.quiet >= self.gap() && self.voices.iter().all(Voice::is_idle)
    }

    fn voices(&self) -> usize {
        self.voices.iter().filter(|v| !v.is_idle()).count()
    }

    fn set(&mut self, index: usize, value: f32) {
        let Some(d) = DEEP_PARAMS.get(index) else { return };
        let v = value.clamp(d.min, d.max);
        if v == self.p[index] || v.is_nan() {
            return;
        }
        if v == 0.0
            && let Some(fx) = EFFECTS.iter().position(|e| e.1 == index)
        {
            // Turned off: what it holds is not to come back when it is turned on again.
            self.fx[fx].reset();
        }
        self.p[index] = v;
        self.stale = true;
        self.effect(index);
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.refresh();
        if self.idle() {
            self.volume = self.patch.volume;
            self.free_run(left.len());
            return;
        }
        for (left, right) in left.chunks_mut(TICK).zip(right.chunks_mut(TICK)) {
            let n = left.len();
            self.free_run(n);
            let mut x: Pair = [[0.0; TICK]; 2];
            let mut voices = std::mem::take(&mut self.voices);
            let shared = Shared {
                patch: &self.patch,
                tables: std::array::from_fn(|o| self.table(self.patch.osc[o].table)),
                basic: self.basic,
                rate: self.rate,
                bpm: if self.transport.bpm > 0.0 { self.transport.bpm as f32 } else { 120.0 },
                turns: self.turns,
            };
            let mut any = false;
            for v in voices.iter_mut().filter(|v| !v.is_idle()) {
                v.run(&shared, &mut x, n);
                any = true;
            }
            self.voices = voices;
            self.finish(&mut x, n);
            let loud = any || x.iter().any(|x| x[..n].iter().any(|v| v.abs() > 1e-5));
            self.quiet = if loud { 0 } else { self.quiet.saturating_add(n) };
            let (from, to) = (self.volume, self.patch.volume);
            let step = (to - from) / n as f32;
            for (out, x) in [left, right].into_iter().zip(&x) {
                for (i, (o, x)) in out.iter_mut().zip(x).enumerate() {
                    *o += x * (from + step * (i + 1) as f32);
                }
            }
            self.volume = to;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::patch::{OSCS, source, target};
    use super::*;
    use crate::rt_guard::assert_no_alloc;

    const RATE: f32 = 48_000.0;

    fn osc(o: usize, k: usize) -> usize {
        at::OSC + o * at::PER_OSC + k
    }

    /// A synth with these knobs turned.
    fn deep(knobs: &[(usize, f32)]) -> Deep {
        let mut d = Deep::new(RATE, None);
        // One plain oscillator, straight out at once.
        let plain = [(osc(0, at::ROUTE), 3.0), (at::ENV + at::ATTACK, 0.0), (at::ENV + at::SUSTAIN, 1.0)];
        for &(i, v) in plain.iter().chain(knobs) {
            d.set(i, v);
        }
        d
    }

    fn row(r: usize, source: usize, by: usize, target: usize, amount: f32) -> [(usize, f32); 4] {
        let i = at::ROW + r * at::PER_ROW;
        [(i, source as f32), (i + 1, by as f32), (i + 2, target as f32), (i + 3, amount)]
    }

    fn render(d: &mut Deep, frames: usize, block: usize) -> [Vec<f32>; 2] {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        assert_no_alloc(|| {
            for (l, r) in l.chunks_mut(block).zip(r.chunks_mut(block)) {
                d.render(l, r);
            }
        });
        [l, r]
    }

    /// How strong `hz` is in `x`.
    fn at_hz(x: &[f32], hz: f32) -> f32 {
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (i, v) in x.iter().enumerate() {
            let hann = 1.0 - (std::f64::consts::TAU * i as f64 / x.len() as f64).cos();
            let (s, c) = (std::f64::consts::TAU * f64::from(hz) * i as f64 / f64::from(RATE)).sin_cos();
            re += f64::from(*v) * c * hann;
            im += f64::from(*v) * s * hann;
        }
        (2.0 * re.hypot(im) / x.len() as f64) as f32
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    fn jump(x: &[f32]) -> f32 {
        x.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn everything_on_at_once_neither_allocates_nor_blasts() {
        let mut knobs = vec![(at::CHORUS, 0.5), (at::ECHO, 0.4), (at::ROOM, 0.4), (at::DIRT, 0.3), (at::TILT, 0.2)];
        for o in 0..OSCS {
            let warp = o as f32 * 2.0 + 1.0;
            knobs.extend([(osc(o, at::TABLE), 3.0 * o as f32), (osc(o, at::UNISON), 7.0), (osc(o, at::LEVEL), 0.6)]);
            knobs.extend([(osc(o, at::WARP), warp), (osc(o, at::BEND), 0.4), (osc(o, at::ROUTE), o as f32)]);
        }
        knobs.extend((0..OSCS * OSCS).map(|i| (at::FM + i, 0.7)));
        knobs.extend([
            (at::SUB_LEVEL, 0.5),
            (at::NOISE_LEVEL, 0.3),
            (at::FILTER, 9.0),
            (at::FILTER + at::PER_FILTER, 10.0),
        ]);
        for r in 0..patch::ROWS {
            knobs.extend(row(r, 1 + r, 8, 1 + r * 5, 0.5));
        }
        let mut d = deep(&knobs);
        for key in 30..60 {
            d.note_on(key, 0.8);
            d.expression(key, 0.3, 0.5, 0.5);
            let x = render(&mut d, 700, 512);
            assert!(x.iter().all(|x| x.iter().all(|v| v.is_finite()) && peak(x) < 12.0), "{key}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_note_sounds_at_its_pitch_and_then_falls_silent() {
        let mut d = deep(&[]);
        assert!(d.idle());
        d.note_on(69, 1.0);
        let [l, r] = render(&mut d, 24_000, 64);
        assert_eq!(l, r, "one oscillator is in the middle");
        let (first, second) = (at_hz(&l, 440.0), at_hz(&l, 880.0));
        assert!(first > 0.05 && (second / first - 0.5).abs() < 0.02, "a saw: {first} {second}");
        assert!(at_hz(&l, 660.0) < first * 1e-3);
        d.note_off(69);
        render(&mut d, 48_000, 64);
        assert!(d.idle());
        assert_eq!(peak(&render(&mut d, 480, 64)[0]), 0.0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn one_oscillator_pushing_another_makes_side_tones() {
        // Two sines, B at twice A's pitch pushing it by one radian: Bessel's J1(1) / J0(1) between side and carrier.
        let sine = [(osc(0, at::POSITION), 0.0), (osc(1, at::RATIO), 2.5), (at::FM + 1, 1.0)];
        let mut d = deep(&sine);
        d.note_on(69, 1.0);
        let [x, _] = render(&mut d, 48_000, 64);
        let ratio = at_hz(&x[4800..], 440.0 * 3.5) / at_hz(&x[4800..], 440.0);
        assert!((ratio - 0.440 / 0.765).abs() < 0.02, "{ratio}");
        // The same in a ring of two goes a frame at a time and still sounds the note.
        let mut d = deep(&[&sine[..], &[(at::FM + OSCS, 0.5)]].concat());
        assert!({
            d.note_on(69, 1.0);
            d.patch.ring
        });
        let [x, _] = render(&mut d, 48_000, 64);
        assert!(at_hz(&x[4800..], 440.0) > 0.03);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_matrix_moves_a_knob_by_a_source_and_a_second_scales_it() {
        let fall = |by: usize, macro1: f32| {
            let level = target::OSC + target::OSC_LEVEL;
            let mut d = deep(&[&row(0, source::ALWAYS, by, level, -1.0)[..], &[(at::MACRO, macro1)]].concat());
            d.note_on(57, 1.0);
            peak(&render(&mut d, 9600, 64)[0][4800..])
        };
        let full = fall(source::MACRO, 0.0);
        assert!(full > 0.1);
        assert!((fall(source::MACRO, 0.32) / full - 0.5).abs() < 0.02, "half of the level's square");
        assert_eq!(fall(0, 0.0), 0.0);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn an_lfo_in_beats_keeps_to_the_song() {
        let lfo = [(at::LFO + at::SHAPE, 4.0), (at::LFO + at::BEATS, 8.0), (at::LFO + at::RUN, 0.0)];
        let mut d = deep(&[&lfo[..], &row(0, source::LFO, 0, target::VOLUME, 1.0)].concat());
        d.note_on(57, 1.0);
        // A square of one beat is up for its first half; at 120 a beat is 24,000 frames.
        let level = |d: &mut Deep, beat: f64| {
            d.transport(Transport { bpm: 120.0, beat, playing: true });
            render(d, 256, 64);
            peak(&render(d, 1024, 64)[0])
        };
        assert!(level(&mut d, 7.1) > 0.2);
        assert!(level(&mut d, 7.6) < 0.01);
        assert!(level(&mut d, 3.2) > 0.2);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn mono_falls_back_to_the_key_still_down() {
        for mode in [1.0, 2.0] {
            let mut d = deep(&[(at::MODE, mode)]);
            d.note_on(57, 1.0);
            render(&mut d, 4800, 64);
            d.note_on(69, 1.0);
            let [x, _] = render(&mut d, 24_000, 64);
            assert!(at_hz(&x, 440.0) > 10.0 * at_hz(&x, 220.0), "one voice, at the new key");
            d.note_off(69);
            let [x, _] = render(&mut d, 24_000, 64);
            assert!(at_hz(&x, 220.0) > 0.05, "back to the first");
            d.note_off(57);
            render(&mut d, 48_000, 64);
            assert!(d.idle());
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn glide_slides_from_the_last_key() {
        let mut d = deep(&[(at::MODE, 2.0), (at::GLIDE, 0.2)]);
        d.note_on(57, 1.0);
        render(&mut d, 4800, 64);
        d.note_on(69, 1.0);
        let [x, _] = render(&mut d, 1920, 64);
        assert!(at_hz(&x, 440.0) < 0.05, "still on its way");
        render(&mut d, 48_000, 64);
        let [x, _] = render(&mut d, 24_000, 64);
        assert!(at_hz(&x, 440.0) > 0.1);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_voice_taken_for_a_new_note_does_not_click() {
        // Low sines: any step in the sound stands out.
        let mut d = deep(&[(osc(0, at::POSITION), 0.0), (at::ENV + at::ATTACK, 0.2)]);
        for i in 0..VOICES as u8 {
            d.note_on(24 + i, 1.0);
            render(&mut d, 777, 64);
        }
        let [calm, _] = render(&mut d, 9600, 64);
        let mut worst = 0.0f32;
        for i in 0..20 {
            d.note_on(24 + i, 1.0);
            worst = worst.max(jump(&render(&mut d, 500, 64)[0]));
        }
        assert!(worst < jump(&calm) * 1.6, "{worst} {}", jump(&calm));
        assert_eq!(d.voices.iter().filter(|v| v.is_live()).count(), VOICES);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_echo_is_heard_after_the_note_and_forgotten_once_turned_off() {
        let mut d = deep(&[(at::ECHO, 1.0), (at::ECHO_BEATS, 8.0), (at::ENV + at::RELEASE, 0.0)]);
        d.transport(Transport { bpm: 120.0, beat: 0.0, playing: false });
        d.note_on(57, 1.0);
        render(&mut d, 2400, 64);
        d.note_off(57);
        assert!(peak(&render(&mut d, 20_000, 64)[0][2000..]) < 1e-4 && !d.idle(), "between the note and its echo");
        assert!(peak(&render(&mut d, 4800, 64)[0]) > 0.05);
        d.set(at::ECHO, 0.0);
        d.set(at::ECHO, 1.0);
        assert!(peak(&render(&mut d, 48_000, 64)[0]) < 1e-4);
    }
}
