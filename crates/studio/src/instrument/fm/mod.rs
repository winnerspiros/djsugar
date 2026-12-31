//! The FM synth: six operators, each a wave with a pitch and an envelope of its own, and a matrix in which any of
//! them works on any other or on itself, by pushing its phase, pushing its speed or multiplying its sound. Up to nine
//! copies of a note stand side by side. It runs at twice the rate and is brought back at the end, so bright sounds
//! stay clean all the way up the keyboard.

pub mod patch;
pub mod routing;
mod voice;
pub mod wave;

pub use patch::{FM_PARAMS, GROUPS, KNOBS, at};
pub use voice::turn_of;

pub use super::deep::modulate::bent;

use self::patch::Patch;
use self::voice::{Shared, Voice};
use self::wave::{Drawn, Half};
use super::deep::TICK;
use super::deep::filter::Pair;
use super::{Instrument, VOICES, pick_voice};
use crate::fx::{Block, Effect, EffectKind, EffectSpec, Transport};

/// Voices kept past [`VOICES`], for taken ones to fade in.
const SPARE: usize = 8;
/// Keys remembered as held in mono, to fall back to.
const HELD: usize = 16;
/// Frames that come out of a tick of [`TICK`] at the doubled rate.
const STEP: usize = TICK / 2;
/// Chorus, echo and room: the knob that mixes each in, and its place in the effect.
const EFFECTS: [(EffectKind, usize, usize); 3] =
    [(EffectKind::Chorus, at::CHORUS, 4), (EffectKind::Delay, at::ECHO, 5), (EffectKind::Reverb, at::ROOM, 3)];

#[derive(Debug)]
pub struct Fm {
    rate: f32,
    p: [f32; at::COUNT],
    patch: Patch,
    /// A knob was turned since the patch was worked out.
    stale: bool,
    drawn: Drawn,
    voices: Vec<Voice>,
    count: u64,
    /// Keys down in mono, the newest last.
    held: [u8; HELD],
    held_count: usize,
    transport: Transport,
    fx: Vec<Box<dyn Effect>>,
    half: [Half; 2],
    /// What a wave leaning to one side adds up to, taken off again.
    middle: [f32; 2],
    /// The volume at the end of the last tick.
    volume: f32,
    /// Frames of silence out of the effects since the last voice ended.
    quiet: usize,
}

impl Fm {
    pub fn new(rate: f32) -> Self {
        // Made here, not while the first note waits.
        wave::table();
        let p = FM_PARAMS.map(|d| d.default);
        let patch = Patch::new(&p, rate * 2.0);
        let fx = EFFECTS.iter().filter_map(|(kind, _, _)| EffectSpec::new(kind.clone()).build(rate)).collect();
        let mut s = Self {
            rate,
            p,
            volume: patch.volume,
            patch,
            stale: false,
            drawn: Drawn::default(),
            voices: (0..VOICES + SPARE).map(|_| Voice::new()).collect(),
            count: 0,
            held: [0; HELD],
            held_count: 0,
            transport: Transport::default(),
            fx,
            half: [Half::default(); 2],
            middle: [0.0; 2],
            quiet: usize::MAX / 2,
        };
        (at::CHORUS..at::COUNT).for_each(|i| s.effect(i));
        s
    }

    /// Passes knob `i` on to the effect it belongs to.
    fn effect(&mut self, i: usize) {
        let v = self.p[i];
        let (fx, knob, v) = match i {
            at::CHORUS => (0, 4, v),
            at::ECHO => (1, 5, v * 0.7),
            at::ECHO_BEATS => (1, 1, patch::beats(v)),
            at::ECHO_BACK => (1, 2, v),
            at::ROOM => (2, 3, v * 0.6),
            at::ROOM_SIZE => (2, 0, v),
            _ => return,
        };
        self.fx[fx].set(knob, v);
    }

    /// The knobs as they stand.
    fn refresh(&mut self) {
        if std::mem::take(&mut self.stale) {
            self.patch.read(&self.p, self.rate * 2.0);
        }
        if self.patch.draws() {
            self.drawn.draw(&self.patch.partials);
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
        let i = pick_voice(self.voices.iter().map(|v| (v.is_idle(), v.started)));
        self.voices[i].start(&self.patch, key, velocity, self.count, from);
    }

    fn let_go(&mut self, key: u8) {
        if let Some(i) = self.held[..self.held_count].iter().position(|k| *k == key) {
            self.held.copy_within(i + 1..self.held_count, i);
            self.held_count -= 1;
        }
    }

    /// Frames the effects may be silent for before they sound again.
    fn gap(&self) -> usize {
        let seconds = if self.p[at::ECHO] > 0.0 {
            4.1
        } else if self.p[at::ROOM] > 0.0 || self.p[at::CHORUS] > 0.0 {
            0.3
        } else {
            // What the filters on the way out still hold.
            0.01
        };
        (seconds * self.rate) as usize
    }

    fn sounding(&mut self, key: u8) -> impl Iterator<Item = &mut Voice> {
        self.voices.iter_mut().filter(move |v| v.key == key && v.held)
    }
}

impl Instrument for Fm {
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
                (v.key, v.to, v.velocity, v.started, v.held) = (key, f32::from(key), velocity, count, true);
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
        self.sounding(key).for_each(|v| v.hurry(by));
    }

    fn note_off(&mut self, key: u8) {
        if self.patch.mode != 0 {
            self.let_go(key);
            if let Some(back) = self.held[..self.held_count].last().copied()
                && let Some(v) = self.single().filter(|v| v.held)
            {
                // Back to the key still down.
                (v.key, v.to) = (back, f32::from(back));
                return;
            }
        }
        self.sounding(key).for_each(Voice::release);
    }

    fn all_off(&mut self) {
        self.held_count = 0;
        self.voices.iter_mut().filter(|v| v.held).for_each(Voice::release);
    }

    fn expression(&mut self, key: u8, bend: f32, pressure: f32, slide: f32) {
        for v in self.sounding(key) {
            (v.bend, v.pressure, v.slide) = (bend, pressure.clamp(0.0, 1.0), slide.clamp(0.0, 1.0));
        }
    }

    fn pan(&mut self, key: u8, pan: f32) {
        self.sounding(key).for_each(|v| v.pan = pan.clamp(-1.0, 1.0));
    }

    fn transport(&mut self, t: Transport) {
        self.transport = t;
    }

    fn idle(&self) -> bool {
        self.quiet >= self.gap() && self.voices.iter().all(Voice::is_idle)
    }

    fn set(&mut self, index: usize, value: f32) {
        let Some(d) = FM_PARAMS.get(index) else { return };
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
            return;
        }
        let eased = 1.0 - (-std::f32::consts::TAU * 6.0 / self.rate).exp();
        for (left, right) in left.chunks_mut(STEP).zip(right.chunks_mut(STEP)) {
            let n = left.len();
            let shared = Shared {
                patch: &self.patch,
                drawn: &self.drawn,
                rate: self.rate * 2.0,
                bpm: if self.transport.bpm > 0.0 { self.transport.bpm as f32 } else { 120.0 },
            };
            let mut fast: Pair = [[0.0; TICK]; 2];
            let mut any = false;
            for v in self.voices.iter_mut().filter(|v| !v.is_idle()) {
                v.run(&shared, &mut fast, n * 2);
                any = true;
            }
            let mut x = [[0.0; STEP]; 2];
            for (c, x) in x.iter_mut().enumerate() {
                for (x, two) in x[..n].iter_mut().zip(fast[c].as_chunks::<2>().0) {
                    let y = self.half[c].one(two[0], two[1]);
                    self.middle[c] += (y - self.middle[c]) * eased;
                    *x = y - self.middle[c];
                }
            }
            for (fx, (_, mix, _)) in self.fx.iter_mut().zip(&EFFECTS) {
                if self.p[*mix] > 0.0 {
                    let [l, r] = &mut x;
                    fx.process(Block { left: &mut l[..n], right: &mut r[..n], key: None, transport: self.transport });
                }
            }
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
    use super::patch::{FREQUENCY, OPS, PHASE, RATIOS, RING};
    use super::*;
    use crate::rt_guard::assert_no_alloc;

    const RATE: f32 = 48_000.0;

    /// One plain sine at the note's pitch, heard at once and held, and the knobs given.
    fn fm(knobs: &[(usize, f32)]) -> Fm {
        let mut s = Fm::new(RATE);
        let plain = (0..OPS).flat_map(|o| {
            [(at::op(o, at::ATTACK), 0.0), (at::op(o, at::SUSTAIN), 1.0), (at::op(o, at::VELOCITY), 0.0)]
        });
        for (i, v) in plain.chain([(at::depth(0, 1), 0.0)]).chain(knobs.iter().copied()) {
            s.set(i, v);
        }
        s
    }

    fn ratio(times: f32) -> f32 {
        RATIOS.iter().position(|r| r.1 == times).expect("a ratio there is") as f32
    }

    fn render(s: &mut Fm, frames: usize, block: usize) -> [Vec<f32>; 2] {
        let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
        assert_no_alloc(|| {
            for (l, r) in l.chunks_mut(block).zip(r.chunks_mut(block)) {
                s.render(l, r);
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

    /// A second of `key` once it has settled.
    fn note(knobs: &[(usize, f32)], key: u8) -> Vec<f32> {
        let mut s = fm(knobs);
        s.note_on(key, 1.0);
        render(&mut s, 4800, 64);
        let [l, _] = render(&mut s, 48_000, 64);
        l
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_note_sounds_at_its_pitch_and_then_falls_silent() {
        let mut s = fm(&[]);
        assert!(s.idle());
        s.note_on(69, 1.0);
        let [l, r] = render(&mut s, 24_000, 64);
        assert_eq!(l, r, "one copy is in the middle");
        assert!(at_hz(&l[4800..], 440.0) > 0.1 && at_hz(&l[4800..], 880.0) < 1e-4);
        s.note_off(69);
        render(&mut s, 48_000, 64);
        assert!(s.idle());
        assert_eq!(peak(&render(&mut s, 480, 64)[0]), 0.0);
        // Blocks of any size give the same sound.
        let of = |block: usize| {
            let mut s = fm(&[(at::depth(0, 1), 0.5)]);
            s.note_on(57, 1.0);
            render(&mut s, 4800, block)
        };
        let (a, b) = (of(16), of(480));
        assert!(a[0].iter().zip(&b[0]).all(|(a, b)| (a - b).abs() < 1e-3));
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn each_way_of_working_on_another_makes_the_tones_it_should() {
        let second = (at::op(1, at::RATIO), ratio(3.5));
        let by = |way: u8, v: f32| [second, (at::way(0, 1), f32::from(way)), (at::depth(0, 1), v)];
        let near = |x: &[f32], times: f32| at_hz(x, 440.0 * times);
        // Phase, one radian: Bessel's J1(1) / J0(1) between a side tone and the note.
        let x = note(&by(PHASE, (1.0f32 / 12.0).sqrt()), 69);
        assert!((near(&x, 4.5) / near(&x, 1.0) - 0.575).abs() < 0.01, "{}", near(&x, 4.5) / near(&x, 1.0));
        // Speed moved by 3.5 times the note's by a tone 3.5 times as high is one radian too.
        let x = note(&by(FREQUENCY, (3.5f32 / 8.0).sqrt()), 69);
        assert!((near(&x, 4.5) / near(&x, 1.0) - 0.575).abs() < 0.01, "{}", near(&x, 4.5) / near(&x, 1.0));
        // Rung through and through, only the sum and the difference are left.
        let x = note(&by(RING, 1.0), 69);
        assert!(near(&x, 1.0) < 1e-3 && (near(&x, 4.5) / near(&x, 2.5) - 1.0).abs() < 0.01);
        // Half rung, half of the note is.
        let half = note(&by(RING, 0.5), 69);
        assert!((near(&half, 1.0) / near(&note(&[], 69), 1.0) - 0.5).abs() < 0.01);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn an_operator_working_on_itself_fills_in_its_harmonics() {
        for way in [PHASE, FREQUENCY] {
            let x = note(&[(at::way(0, 0), f32::from(way)), (at::depth(0, 0), 0.5)], 57);
            let of = |n: f32| at_hz(&x, 220.0 * n);
            assert!(
                of(1.0) > of(2.0) && of(2.0) > of(3.0) && of(3.0) > 1e-3,
                "way {way}: {} {} {}",
                of(1.0),
                of(2.0),
                of(3.0)
            );
        }
        // Rung by itself it is an octave up, its middle taken off.
        let x = note(&[(at::way(0, 0), f32::from(RING)), (at::depth(0, 0), 1.0)], 57);
        assert!(at_hz(&x, 440.0) > 0.05 && at_hz(&x, 220.0) < 1e-3);
        assert!((x.iter().sum::<f32>() / x.len() as f32).abs() < 1e-3);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn high_notes_stay_clean_however_hard_they_are_pushed() {
        // 2.8 kHz pushed by a tone seven times as high, hard: everything heard must be a harmonic of the note.
        let hot = [(at::op(1, at::RATIO), ratio(7.0)), (at::depth(0, 1), 1.0)];
        let key = 101;
        let hz = crate::dsp::key_to_hz(f32::from(key));
        for wave in [0.0, 2.0] {
            let x = note(&[&hot[..], &[(at::op(1, at::WAVE), wave), (at::op(0, at::WAVE), wave)]].concat(), key);
            let own = (1..=7).map(|n| at_hz(&x, hz * n as f32)).fold(0.0f32, f32::max);
            for k in 0..150 {
                let f = 100.0 + 131.0 * k as f32;
                if (f / hz - (f / hz).round()).abs() * hz > 40.0 {
                    let other = at_hz(&x, f);
                    assert!(other < own * 0.01, "wave {wave}: {other} at {f} Hz beside {own}");
                }
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn each_operator_has_an_envelope_of_its_own() {
        // Two an octave apart: the first dies at once, the second comes late, then fades as it is held.
        let second = [(at::op(1, at::OUT), 0.8), (at::op(1, at::RATIO), ratio(2.0)), (at::op(1, at::DELAY), 0.27)];
        let first = [(at::op(0, at::SUSTAIN), 0.0), (at::op(0, at::DECAY), 0.2), (at::op(1, at::FADE), 0.7)];
        let mut s = fm(&[&second[..], &first, &[(at::op(1, at::DECAY), 0.0)]].concat());
        s.note_on(69, 1.0);
        let [x, _] = render(&mut s, 96_000, 64);
        let level = |hz: f32, from: usize| at_hz(&x[from..from + 4800], hz);
        assert!(level(440.0, 0) > 0.01 && level(880.0, 0) < 1e-3, "the first alone: {}", level(440.0, 0));
        assert!(level(440.0, 14_400) < 1e-3 && level(880.0, 14_400) > 0.05, "the second alone");
        let (soon, later) = (level(880.0, 24_000), level(880.0, 48_000));
        assert!(later > 1e-3 && later < soon * 0.6, "it fades: {soon} {later}");
        render(&mut s, 480_000, 64);
        assert!(s.idle(), "faded out, the voice is free though the key is down");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn velocity_and_the_keyboard_work_on_each_operator() {
        let bright = |vel: f32, key: u8, scale: f32| {
            let push = [(at::depth(0, 1), 0.2), (at::op(1, at::VELOCITY), 1.0), (at::op(1, at::KEY), scale)];
            let mut s = fm(&push);
            s.note_on(key, vel);
            let [x, _] = render(&mut s, 24_000, 64);
            let hz = crate::dsp::key_to_hz(f32::from(key));
            at_hz(&x[4800..], hz * 2.0) / at_hz(&x[4800..], hz)
        };
        assert!(bright(1.0, 60, 0.0) > bright(0.3, 60, 0.0) * 2.0, "harder is brighter, not louder");
        assert!((bright(1.0, 72, 0.0) / bright(1.0, 48, 0.0) - 1.0).abs() < 0.05);
        assert!(bright(1.0, 48, -0.8) > bright(1.0, 72, -0.8) * 2.0, "and darker up the keyboard when asked");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn copies_stand_apart_in_pitch_and_place_and_are_as_loud_as_one() {
        let power = |x: &[f32]| x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32;
        let one = note(&[], 57);
        let mut s = fm(&[(at::COPIES, 7.0), (at::DETUNE, 30.0)]);
        s.note_on(57, 1.0);
        let [l, r] = render(&mut s, 96_000, 64);
        let ratio = (power(&l) + power(&r)) * 0.5 / power(&one);
        assert!((0.6..1.6).contains(&ratio), "{ratio}");
        assert!(l.iter().zip(&r).any(|(l, r)| (l - r).abs() > 0.05), "wide");
        let edge = 220.0 * (30.0f32 / 1200.0).exp2();
        assert!(at_hz(&l, edge).max(at_hz(&r, edge)) > at_hz(&one, 220.0) * 0.1, "the outermost is 30 cents up");
        let mut s = fm(&[(at::COPIES, 7.0), (at::WIDTH, 0.0)]);
        s.note_on(57, 1.0);
        let [l, r] = render(&mut s, 9600, 64);
        assert_eq!(l, r, "closed, they are in the middle");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_fixed_operator_keeps_its_pitch_and_an_offset_beats() {
        let fixed = [(at::op(0, at::RATIO), 0.0), (at::op(0, at::OFFSET), 0.5)];
        for key in [40, 80] {
            assert!(at_hz(&note(&fixed, key), 625.0) > 0.1, "{key}");
        }
        assert!(at_hz(&note(&[(at::op(0, at::OFFSET), -0.2)], 69), 400.0) > 0.1);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn everything_on_at_once_neither_allocates_nor_blasts() {
        let mut knobs = vec![(at::COPIES, 9.0), (at::CHORUS, 0.5), (at::ECHO, 0.4), (at::ROOM, 0.4)];
        for t in 0..OPS {
            knobs.extend((0..OPS).flat_map(|f| [(at::way(t, f), ((t + f) % 3) as f32), (at::depth(t, f), 0.9)]));
            let own = [(at::WAVE, 3.0 * t as f32), (at::LEAN, 0.8), (at::FOLD, 0.7), (at::OUT, 1.0), (at::KEY, 1.0)];
            knobs.extend(own.map(|(k, v)| (at::op(t, k), v)));
        }
        knobs.extend([(at::FILTER, 9.0), (at::RESONANCE, 1.0), (at::VIBRATO, 1.0), (at::BRIGHT, 2.0)]);
        let mut s = fm(&knobs);
        for key in 20..50 {
            s.note_on(key * 2, 1.0);
            s.expression(key * 2, 0.3, 0.5, 1.0);
            let x = render(&mut s, 700, 512);
            assert!(x.iter().all(|x| x.iter().all(|v| v.is_finite()) && peak(x) < 24.0), "{key}: {}", peak(&x[0]));
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_voice_taken_for_a_new_note_does_not_click() {
        let mut s = fm(&(0..OPS).map(|o| (at::op(o, at::ATTACK), 0.2)).collect::<Vec<_>>());
        for i in 0..VOICES as u8 {
            s.note_on(24 + i, 1.0);
            render(&mut s, 777, 64);
        }
        let [calm, _] = render(&mut s, 9600, 64);
        let mut worst = 0.0f32;
        for i in 0..20 {
            s.note_on(24 + i, 1.0);
            worst = worst.max(jump(&render(&mut s, 500, 64)[0]));
        }
        assert!(worst < jump(&calm) * 1.6, "{worst} {}", jump(&calm));
        assert_eq!(s.voices.iter().filter(|v| v.is_live()).count(), VOICES);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn mono_falls_back_to_the_key_still_down() {
        for mode in [1.0, 2.0] {
            let mut s = fm(&[(at::MODE, mode)]);
            s.note_on(57, 1.0);
            render(&mut s, 4800, 64);
            s.note_on(69, 1.0);
            let [x, _] = render(&mut s, 24_000, 64);
            assert!(at_hz(&x, 440.0) > 10.0 * at_hz(&x, 220.0), "one voice, at the new key");
            s.note_off(69);
            let [x, _] = render(&mut s, 24_000, 64);
            assert!(at_hz(&x, 220.0) > 0.05, "back to the first");
            s.note_off(57);
            render(&mut s, 48_000, 64);
            assert!(s.idle());
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn slid_notes_glide() {
        let mut spec = crate::instrument::InstrumentSpec::new(crate::instrument::Kind::Fm);
        spec.slide();
        let mut s = fm(&[(at::MODE, spec.value(at::MODE)), (at::GLIDE, spec.value(at::GLIDE))]);
        s.note_on(57, 1.0);
        render(&mut s, 4800, 64);
        s.note_on(69, 1.0);
        let [x, _] = render(&mut s, 1920, 64);
        assert!(at_hz(&x, 440.0) < 0.05, "still on its way");
        render(&mut s, 24_000, 64);
        let [x, _] = render(&mut s, 24_000, 64);
        assert!(at_hz(&x, 440.0) > 0.1);
    }

    #[test]
    fn a_turn_is_drawn_as_it_is_heard() {
        let mut p = FM_PARAMS.map(|d| d.default);
        let mut y = [0.0; 64];
        turn_of(&p, 2, &mut y);
        assert!(y[0].abs() < 1e-6 && (y[16] - 1.0).abs() < 1e-4 && (y[48] + 1.0).abs() < 1e-4, "a sine");
        p[at::op(2, at::START)] = 0.25;
        p[at::op(2, at::LEAN)] = 0.6;
        turn_of(&p, 2, &mut y);
        let above = y.iter().filter(|v| **v > 0.0).count();
        assert!(y[0] < 0.0 && (12..17).contains(&above), "started later and hurrying its first half: {} {above}", y[0]);
    }

    /// Two notes over each other and let go, with `p` as they are: a third of a second in all.
    fn phrase(p: &[f32]) -> Vec<f32> {
        let mut s = Fm::new(16_000.0);
        p.iter().enumerate().for_each(|(i, v)| s.set(i, *v));
        s.transport(Transport { bpm: 120.0, beat: 0.0, playing: true });
        let mut out = Vec::new();
        s.note_on(45, 0.6);
        out.extend(render(&mut s, 1600, 64).concat());
        s.note_on(52, 0.9);
        out.extend(render(&mut s, 1200, 64).concat());
        s.note_off(52);
        s.note_off(45);
        out.extend(render(&mut s, 2400, 64).concat());
        out
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_knob_is_heard() {
        let mut p = FM_PARAMS.map(|d| d.default).to_vec();
        let mut put = |i: usize, v: f32| p[i] = v;
        for t in 0..OPS {
            (0..OPS).for_each(|f| put(at::depth(t, f), 0.15));
            let own = [(at::OUT, 0.5), (at::ATTACK, 0.1), (at::DECAY, 0.15), (at::DELAY, 0.05), (at::SUSTAIN, 0.6)];
            own.into_iter().for_each(|(k, v)| put(at::op(t, k), v));
        }
        put(at::op(0, at::WAVE), wave::DRAWN as f32);
        (0..wave::PARTIALS).for_each(|n| put(at::PARTIAL + n, 0.4));
        put(at::FILTER, 2.0);
        for (i, v) in [(at::CUTOFF, 80.0), (at::OPEN, 1.0), (at::OPEN_ATTACK, 0.1), (at::OPEN_DECAY, 0.15)] {
            put(i, v);
        }
        for l in [at::LFO1, at::LFO2] {
            put(l + 1, 3.5);
            put(l + 3, 0.1);
        }
        for (i, v) in [(at::LFO1_CUTOFF, 0.3), (at::VIBRATO, 0.4), (at::DROP, 5.0), (at::COPIES, 3.0)] {
            put(i, v);
        }
        for (i, v) in [(at::GLIDE, 0.15), (at::CHORUS, 0.4), (at::ECHO, 0.4), (at::ECHO_BEATS, 1.0), (at::ROOM, 0.4)] {
            put(i, v);
        }
        let plain = phrase(&p);
        assert_eq!(plain, phrase(&p), "the same every time");
        let lost: Vec<_> = std::thread::scope(|s| {
            let (p, plain) = (&p, &plain);
            let jobs: Vec<_> = (0..8)
                .map(|part| {
                    s.spawn(move || {
                        let mine = FM_PARAMS.iter().enumerate().skip(part).step_by(8);
                        mine.filter(|(i, d)| {
                            ![d.min, d.max, (d.min + d.max) * 0.5].into_iter().any(|v| {
                                let mut turned = p.clone();
                                turned[*i] = v;
                                phrase(&turned).iter().zip(plain).any(|(a, b)| (a - b).abs() > 1e-3)
                            })
                        })
                        .map(|x| x.1.name)
                        .collect::<Vec<_>>()
                    })
                })
                .collect();
            jobs.into_iter().flat_map(|j| j.join().expect("played")).collect()
        });
        assert!(lost.is_empty(), "{lost:?} do nothing");
    }
}
