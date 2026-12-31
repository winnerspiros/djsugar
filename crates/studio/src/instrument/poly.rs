//! What the newer synths have in common: voices given to notes and taken back, mono and legato with their glide, a
//! note's pan and expression, a chorus and the volume. A synth itself is a [`Model`]: its knobs worked out, and how
//! one of its voices sounds.

use super::deep::TICK;
use super::deep::filter::Pair;
use super::held::Held;
use super::{Instrument, VOICES, pick_voice};
use crate::fx::{Block, Effect, EffectKind, EffectSpec, Transport};
use crate::param::Desc;

/// Voices kept past [`VOICES`], for taken ones to fade in, and the frames they fade in.
const SPARE: usize = 8;
const FADE: f32 = 96.0;
/// The chorus's mix knob.
const CHORUS_MIX: usize = 4;

/// Where the knobs every synth has stand among its own.
#[derive(Clone, Copy, Debug)]
pub struct Common {
    /// Poly, mono and legato.
    pub mode: usize,
    pub glide: usize,
    pub chorus: usize,
    pub volume: usize,
}

/// What a tick is played with.
#[derive(Clone, Copy, Debug)]
pub struct Tick {
    pub rate: f32,
    pub bpm: f32,
    /// Its frames, no more than [`TICK`].
    pub n: usize,
}

/// A synth: its knobs worked out, and how a voice of it sounds.
pub trait Model: Send + std::fmt::Debug {
    type Voice: Send + std::fmt::Debug;
    const PARAMS: &'static [Desc];
    const COMMON: Common;

    /// Works the knobs out again; allocates nothing.
    fn read(&mut self, knobs: &[f32], rate: f32);
    fn voice() -> Self::Voice;
    /// Makes `v` ready for a new note, then sets its envelopes off.
    fn start(&self, v: &mut Self::Voice);
    /// Sets the envelopes of `v` off again from where they are.
    fn gate(&self, v: &mut Self::Voice);
    fn release(&self, v: &mut Self::Voice);
    /// The release of `v` goes `1 + by` times as fast.
    fn hurry(&self, v: &mut Self::Voice, by: f32);
    /// Adds a tick of `v` to the silence in `out`, and says how loud it stands at its end; none once the note is over.
    fn run(&self, v: &mut Self::Voice, note: &Note, t: Tick, out: &mut Pair) -> Option<f32>;
}

/// The note a voice plays, whatever the synth.
#[derive(Clone, Copy, Debug, Default)]
pub struct Note {
    pub key: u8,
    /// The key is down.
    pub held: bool,
    pub started: u64,
    /// Where the pitch slides to, and is.
    to: f32,
    pub pitch: f32,
    pub velocity: f32,
    pan: f32,
    /// Semitones; pressure and slide 0 to 1.
    pub bend: f32,
    pub pressure: f32,
    pub slide: f32,
    /// Its first tick: gains start where they stand, not from the last note's.
    pub fresh: bool,
    sounding: bool,
    /// Frames left of the fade of one that was taken.
    dying: Option<f32>,
    /// Each side's gain at the end of the last tick.
    side: [f32; 2],
}

impl Note {
    /// Sounding and not on its way out for another note.
    fn live(&self) -> bool {
        self.sounding && self.dying.is_none()
    }

    /// Fades out at once: its place is wanted.
    fn take(&mut self) {
        (self.held, self.dying) = (false, Some(FADE));
    }

    /// Slides on towards its key.
    fn slide_on(&mut self, glide: f32, frames: f32) {
        if self.pitch != self.to {
            let k = if glide < 1.0 { 0.0 } else { (-3.0 * frames / glide).exp() };
            self.pitch = self.to + (self.pitch - self.to) * k;
            if (self.pitch - self.to).abs() < 1e-3 {
                self.pitch = self.to;
            }
        }
    }

    /// Adds what its voice made to `out`, gliding to `loud` and to where it is panned.
    fn place(&mut self, x: &Pair, loud: f32, out: &mut Pair, n: usize) {
        let frames = n as f32;
        let fade = self.dying.as_mut().map_or(1.0, |left| {
            *left -= frames;
            (*left / FADE).max(0.0)
        });
        let side = [(1.0 - self.pan).min(1.0) * loud * fade, (1.0 + self.pan).min(1.0) * loud * fade];
        let was = if self.fresh { side } else { self.side };
        for ((out, x), (was, to)) in out.iter_mut().zip(x).zip(was.into_iter().zip(side)) {
            let step = (to - was) / frames;
            for (i, (o, x)) in out[..n].iter_mut().zip(x).enumerate() {
                *o += x * (was + step * (i + 1) as f32);
            }
        }
        (self.side, self.fresh) = (side, false);
    }
}

#[derive(Debug)]
pub struct Poly<M: Model> {
    rate: f32,
    p: Vec<f32>,
    model: M,
    /// A knob was turned since the model read them.
    stale: bool,
    voices: Vec<(Note, M::Voice)>,
    count: u64,
    held: Held,
    transport: Transport,
    chorus: Option<Box<dyn Effect>>,
    /// The volume at the end of the last tick.
    volume: f32,
    /// Frames of silence since the last voice ended.
    quiet: usize,
}

impl<M: Model> Poly<M> {
    pub fn new(rate: f32, mut model: M) -> Self {
        let p: Vec<f32> = M::PARAMS.iter().map(|d| d.default).collect();
        model.read(&p, rate);
        let mut s = Self {
            rate,
            p,
            model,
            stale: false,
            voices: (0..VOICES + SPARE).map(|_| (Note::default(), M::voice())).collect(),
            count: 0,
            held: Held::default(),
            transport: Transport::default(),
            chorus: EffectSpec::new(EffectKind::Chorus).build(rate),
            volume: 0.0,
            quiet: usize::MAX / 2,
        };
        s.volume = s.loud();
        s
    }

    fn mode(&self) -> u8 {
        self.p[M::COMMON.mode].round() as u8
    }

    fn glide(&self) -> f32 {
        super::knobs::seconds(self.p[M::COMMON.glide]) * self.rate
    }

    fn loud(&self) -> f32 {
        let v = self.p[M::COMMON.volume];
        if v <= -60.0 { 0.0 } else { crate::dsp::db_to_gain(v) }
    }

    fn refresh(&mut self) {
        if std::mem::take(&mut self.stale) {
            self.model.read(&self.p, self.rate);
        }
    }

    /// The voices of `key` still held down.
    fn down(&mut self, key: u8) -> impl Iterator<Item = &mut (Note, M::Voice)> {
        self.voices.iter_mut().filter(move |v| v.0.key == key && v.0.held)
    }

    fn begin(&mut self, key: u8, velocity: f32) {
        let live = self.voices.iter().filter(|v| v.0.live());
        let from = live.clone().max_by_key(|v| v.0.started).map(|v| v.0.pitch).filter(|_| self.glide() >= 1.0);
        if live.count() >= VOICES
            // One already let go is missed the least, then the oldest.
            && let Some(v) = self.voices.iter_mut().filter(|v| v.0.live()).min_by_key(|v| (v.0.held, v.0.started))
        {
            v.0.take();
        }
        let i = pick_voice(self.voices.iter().map(|v| (!v.0.sounding, v.0.started)));
        let (note, voice) = &mut self.voices[i];
        let to = f32::from(key);
        *note = Note {
            key,
            held: true,
            started: self.count,
            to,
            pitch: from.unwrap_or(to),
            velocity,
            fresh: true,
            sounding: true,
            ..Note::default()
        };
        self.model.start(voice);
    }

    /// Frames the chorus may be silent for before it sounds again.
    fn gap(&self) -> usize {
        if self.p[M::COMMON.chorus] > 0.0 { (0.3 * self.rate) as usize } else { 0 }
    }
}

impl<M: Model> Instrument for Poly<M> {
    fn note_on(&mut self, key: u8, velocity: f32) {
        self.refresh();
        self.count += 1;
        if self.idle() {
            self.volume = self.loud();
        }
        self.quiet = 0;
        let velocity = velocity.clamp(0.0, 1.0);
        let mode = self.mode();
        if mode == 0 {
            return self.begin(key, velocity);
        }
        self.held.press(key);
        let (legato, count) = (mode == 2, self.count);
        let single = self.voices.iter_mut().filter(|v| v.0.live()).max_by_key(|v| v.0.started);
        match single {
            Some((note, voice)) if note.held || !legato => {
                let again = !(legato && note.held);
                (note.key, note.to, note.velocity, note.started, note.held) =
                    (key, f32::from(key), velocity, count, true);
                // Nothing of the last note's own stays with the next.
                (note.pan, note.bend, note.pressure, note.slide) = (0.0, 0.0, 0.0, 0.0);
                if again {
                    self.model.gate(voice);
                }
            }
            old => {
                if let Some((note, _)) = old {
                    note.take();
                }
                self.begin(key, velocity);
            }
        }
    }

    fn hurry(&mut self, key: u8, by: f32) {
        for (note, voice) in &mut self.voices {
            if note.key == key && note.held {
                self.model.hurry(voice, by);
            }
        }
    }

    fn note_off(&mut self, key: u8) {
        // Forgotten whatever the mode is now, or a key let go in another would seem to be down for good.
        let back = self.held.lift(key);
        // The one voice's own key: a chord held from before mono was turned on has voices of its own to let go.
        let single = self.voices.iter_mut().filter(|v| v.0.live()).max_by_key(|v| v.0.started);
        if self.p[M::COMMON.mode] >= 0.5
            && let Some(back) = back
            && let Some((note, voice)) = single.filter(|v| v.0.held && v.0.key == key)
        {
            // Back to the key still down, which is let go at its own speed when its turn comes.
            (note.key, note.to) = (back, f32::from(back));
            self.model.hurry(voice, 0.0);
            return;
        }
        for (note, voice) in self.voices.iter_mut().filter(|v| v.0.key == key && v.0.held) {
            note.held = false;
            self.model.release(voice);
        }
    }

    fn all_off(&mut self) {
        self.held.clear();
        for (note, voice) in self.voices.iter_mut().filter(|v| v.0.held) {
            note.held = false;
            self.model.release(voice);
        }
    }

    fn expression(&mut self, key: u8, bend: f32, pressure: f32, slide: f32) {
        for (note, _) in self.down(key) {
            (note.bend, note.pressure, note.slide) = (bend, pressure.clamp(0.0, 1.0), slide.clamp(0.0, 1.0));
        }
    }

    fn pan(&mut self, key: u8, pan: f32) {
        self.down(key).for_each(|v| v.0.pan = pan.clamp(-1.0, 1.0));
    }

    fn transport(&mut self, t: Transport) {
        self.transport = t;
    }

    fn idle(&self) -> bool {
        self.quiet >= self.gap() && self.voices.iter().all(|v| !v.0.sounding)
    }

    fn set(&mut self, index: usize, value: f32) {
        let Some(d) = M::PARAMS.get(index) else { return };
        let v = value.clamp(d.min, d.max);
        if v == self.p[index] || v.is_nan() {
            return;
        }
        if index == M::COMMON.chorus
            && let Some(fx) = &mut self.chorus
        {
            if v == 0.0 {
                // What it holds is not to come back when it is turned on again.
                fx.reset();
            }
            fx.set(CHORUS_MIX, v);
        }
        self.p[index] = v;
        self.stale = true;
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        self.refresh();
        let to = self.loud();
        if self.idle() {
            self.volume = to;
            return;
        }
        let bpm = if self.transport.bpm > 0.0 { self.transport.bpm as f32 } else { 120.0 };
        let glide = self.glide();
        for (left, right) in left.chunks_mut(TICK).zip(right.chunks_mut(TICK)) {
            let t = Tick { rate: self.rate, bpm, n: left.len() };
            let n = t.n;
            let mut x: Pair = [[0.0; TICK]; 2];
            let mut any = false;
            for (note, voice) in self.voices.iter_mut().filter(|v| v.0.sounding) {
                any = true;
                note.slide_on(glide, n as f32);
                let mut own: Pair = [[0.0; TICK]; 2];
                let loud = self.model.run(voice, note, t, &mut own);
                note.place(&own, loud.unwrap_or(0.0), &mut x, n);
                if loud.is_none() || note.dying.is_some_and(|left| left <= 0.0) {
                    (note.sounding, note.held, note.dying) = (false, false, None);
                }
            }
            if self.p[M::COMMON.chorus] > 0.0
                && let Some(fx) = &mut self.chorus
            {
                let [l, r] = &mut x;
                fx.process(Block { left: &mut l[..n], right: &mut r[..n], key: None, transport: self.transport });
            }
            let loud = any || x.iter().any(|x| x[..n].iter().any(|v| v.abs() > 1e-5));
            self.quiet = if loud { 0 } else { self.quiet.saturating_add(n) };
            let step = (to - self.volume) / n as f32;
            for (out, x) in [left, right].into_iter().zip(&x) {
                for (i, (o, x)) in out.iter_mut().zip(x).enumerate() {
                    *o += x * (self.volume + step * (i + 1) as f32);
                }
            }
            self.volume = to;
        }
    }
}
