//! A channel's shape around any built-in instrument: each note sounds on an instrument of its own, so it can be
//! limited in voices, glide from the last key, and pass through a filter with envelopes, LFOs and tracking of its own.

mod envelope;
pub mod knobs;

pub use envelope::{Env, Times, wave};
pub use knobs::{KNOBS, PARAMS, PARTS, at};

use self::knobs::{CUTOFF, HIGH, LOW, PAN, PITCH, RESONANCE, SYNC_BEATS, VOLUME, part};
use super::knobs::seconds;
use super::{Instrument, One, Own};
use crate::dsp::{Svf, fast_exp2, fast_log2, key_to_hz};
use crate::fx::Transport;

/// Frames an inner instrument renders at a time, and those between two looks at the envelopes and LFOs.
const BLOCK: usize = 64;
const TICK: usize = 16;
/// Milliseconds a note cut by another fades over.
const CUT: f32 = 4.0;
/// Instruments kept past the most voices, for those fading as others take their place.
const SPARE: usize = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Life {
    /// Free: nothing of it is heard, though its instrument may still have to ring out.
    #[default]
    Free,
    Held,
    /// Its key is up.
    Released,
    /// Cut by another.
    Cut,
}

#[derive(Debug)]
struct Voice {
    inst: Box<dyn Instrument>,
    life: Life,
    /// The key it stands for, and the one its instrument was struck on.
    key: u8,
    struck: u8,
    velocity: f32,
    started: u64,
    /// Semitones still to glide.
    glide: f32,
    /// Joined on to the note before and not heard since: its own bend is glided to from the pitch heard.
    joined: bool,
    /// The wheel, pressure and slide of its note, and its own pan.
    bend: f32,
    pressure: f32,
    slide: f32,
    pan: f32,
    hurry: f32,
    envs: [Env; PARTS.len()],
    /// Where each LFO stands, in turns, and the seconds it has run.
    turns: [f64; PARTS.len()],
    age: f32,
    filter: [Svf; 2],
    tuned: (f32, f32),
    /// What is left of it as it is cut, and the gains its last frame had.
    left: f32,
    gains: Option<(f32, f32)>,
    /// The bend its instrument was last told.
    told: f32,
}

impl Voice {
    fn new(inst: Box<dyn Instrument>) -> Self {
        Self {
            inst,
            life: Life::Free,
            key: 0,
            struck: 0,
            velocity: 0.0,
            started: 0,
            glide: 0.0,
            joined: false,
            bend: 0.0,
            pressure: 0.0,
            slide: 0.0,
            pan: 0.0,
            hurry: 0.0,
            envs: Default::default(),
            turns: [0.0; PARTS.len()],
            age: 0.0,
            filter: [Svf::default(); 2],
            tuned: (0.0, 0.0),
            left: 1.0,
            gains: None,
            told: 0.0,
        }
    }

    fn tell(&mut self, bend: f32) {
        self.told = bend;
        self.inst.expression(self.struck, bend, self.pressure, self.slide);
    }

    /// No more of it is heard; its instrument is let go of.
    fn free(&mut self) {
        self.life = Life::Free;
        self.inst.all_off();
    }

    fn cut(&mut self) {
        if self.life != Life::Free {
            self.life = Life::Cut;
        }
    }

    fn sounding(&self) -> bool {
        matches!(self.life, Life::Held | Life::Released)
    }
}

/// Where a voice's parts stand at one look.
#[derive(Clone, Copy, Debug)]
struct Look {
    volume: f32,
    /// Octaves.
    cutoff: f32,
    resonance: f32,
    pitch: f32,
    pan: f32,
}

/// The instruments a shape of these knobs is made with; none for an instrument played as it is.
pub(crate) fn made(values: &[f32]) -> usize {
    let d = PARAMS[at::VOICES];
    let voices = values.get(at::VOICES).map_or(d.default, |v| v.clamp(d.min, d.max)).round() as usize;
    if values.is_empty() { 0 } else { voices + SPARE }
}

/// See the module.
#[derive(Debug)]
pub struct Shaped {
    rate: f32,
    p: [f32; at::COUNT],
    times: [Times; PARTS.len()],
    voices: Vec<Voice>,
    count: u64,
    last: Option<u8>,
    /// The keys down in the order they were struck, for one voice to go back to.
    down: [u8; 32],
    downs: usize,
    /// What the instrument glides and keeps to one voice by, done here in its place, and where those knobs stand.
    own: Own,
    knobs: (f32, f32),
    /// The LFOs that run on under every note.
    free: [f64; PARTS.len()],
    transport: Transport,
}

impl Shaped {
    /// `make` gives an instrument for each voice; `values` are the knobs, a missing one at its default. Only as many
    /// are made as they ask for, and turning up the voices later finds no more. `own` is how the instrument glides
    /// by itself, and where its knobs for it stand.
    pub(super) fn new(
        rate: f32,
        values: &[f32],
        (own, knobs): (Own, (f32, f32)),
        mut make: impl FnMut() -> Box<dyn Instrument>,
    ) -> Self {
        let mut s = Self {
            rate,
            p: PARAMS.map(|d| d.default),
            times: Default::default(),
            voices: Vec::new(),
            count: 0,
            last: None,
            down: [0; 32],
            downs: 0,
            own,
            knobs,
            free: [0.0; PARTS.len()],
            transport: Transport { bpm: 120.0, beat: 0.0, playing: false },
        };
        for (i, &v) in values.iter().enumerate() {
            s.turn(i, v);
        }
        s.read();
        s.voices = (0..made(&s.p)).map(|_| Voice::new(make())).collect();
        s
    }

    fn turn(&mut self, i: usize, v: f32) {
        if let Some(d) = PARAMS.get(i) {
            self.p[i] = v.clamp(d.min, d.max);
        }
    }

    fn read(&mut self) {
        for (i, t) in self.times.iter_mut().enumerate() {
            *t = Times::read(&self.p[part(i, 0)..part(i + 1, 0)]);
        }
    }

    fn pick(&self, k: usize) -> usize {
        self.p[k].round() as usize
    }

    /// Whether the volume follows an envelope, so a note lasts as long as that and not as its instrument.
    fn enveloped(&self) -> bool {
        self.p[part(VOLUME, at::AMOUNT)] >= 0.5
    }

    /// 0 for many notes, 1 for one struck anew, 2 for one joined: by the shape, or as the instrument is by itself.
    fn mode(&self) -> usize {
        let (glide, one) = self.knobs;
        match (self.pick(at::MODE), self.own.one) {
            (mode, _) if mode > 0 => mode,
            (_, One::Always) => 2,
            (_, One::Gliding) if glide > 0.0 => 2,
            (_, One::Mode(_)) => one.round() as usize,
            (_, One::Voices(_)) if one < 1.5 => 1 + usize::from(glide > 0.0),
            _ => 0,
        }
    }

    /// Notes that sound at once.
    fn most(&self) -> usize {
        let own = match self.own.one {
            One::Voices(_) => (self.knobs.1.round() as usize).max(1),
            _ => usize::MAX,
        };
        self.pick(at::VOICES).min(self.voices.len() - SPARE).min(own)
    }

    /// The seconds a glide takes, 0 for none, and whether only joined notes do.
    fn glide(&self) -> (f32, bool) {
        match self.p[at::GLIDE] {
            g if g > 0.0 => (seconds(g), self.pick(at::GLIDE_WHEN) == 1),
            _ => ((self.own.time)(self.knobs.0), self.mode() == 2),
        }
    }

    /// The semitones a new note on `key` starts away from it, at the one before.
    fn distance(&self, key: u8, joined: bool) -> f32 {
        let (time, only) = self.glide();
        let glides = time > 0.0 && (joined || !only);
        self.last.filter(|_| glides).map_or(0.0, |l| f32::from(l) - f32::from(key))
    }

    fn press(&mut self, key: u8) {
        self.lift(key);
        if self.downs == self.down.len() {
            self.down.copy_within(1.., 0);
            self.downs -= 1;
        }
        self.down[self.downs] = key;
        self.downs += 1;
    }

    fn lift(&mut self, key: u8) {
        if let Some(i) = self.down[..self.downs].iter().position(|&k| k == key) {
            self.down.copy_within(i + 1..self.downs, i);
            self.downs -= 1;
        }
    }

    /// The voice a new note takes: one quite silent, one free but ringing, or the one furthest out.
    fn place(&self) -> usize {
        let v = &self.voices;
        let silent = v.iter().position(|v| v.life == Life::Free && v.inst.idle());
        silent.or_else(|| v.iter().position(|v| v.life == Life::Free)).unwrap_or_else(|| {
            let rank = |v: &Voice| (v.life != Life::Cut, v.life == Life::Held, v.started);
            (0..v.len()).min_by_key(|&i| rank(&v[i])).unwrap_or(0)
        })
    }

    /// Past the limit, the note let go first or else the oldest is cut.
    fn make_room(&mut self) {
        let most = self.most();
        while self.voices.iter().filter(|v| v.sounding()).count() >= most {
            let sounding = self.voices.iter_mut().filter(|v| v.sounding());
            let Some(oldest) = sounding.min_by_key(|v| (v.life == Life::Held, v.started)) else { return };
            oldest.cut();
        }
    }

    fn strike(&mut self, key: u8, velocity: f32, joined: bool) {
        let glide = self.distance(key, joined);
        self.count += 1;
        let i = self.place();
        let v = &mut self.voices[i];
        if v.life != Life::Free {
            v.free();
        }
        (v.life, v.key, v.struck, v.velocity) = (Life::Held, key, key, velocity);
        (v.started, v.glide, v.age, v.left, v.gains) = (self.count, glide, 0.0, 1.0, None);
        (v.bend, v.pressure, v.slide, v.pan, v.hurry, v.told) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        v.joined = false;
        v.envs.iter_mut().for_each(Env::start);
        v.turns = [0.0; PARTS.len()];
        v.filter.iter_mut().for_each(Svf::reset);
        v.tuned = (0.0, 0.0);
        v.inst.note_on(key, velocity);
        self.last = Some(key);
        for (_, v) in self.voices.iter_mut().enumerate().filter(|(k, _)| *k != i) {
            v.inst.beside(key, velocity);
        }
    }

    /// The held note taken over to `key` without being struck again; false when none is.
    fn join(&mut self, key: u8) -> bool {
        let glides = self.glide().0 > 0.0;
        let Some(v) = self.voices.iter_mut().filter(|v| v.life == Life::Held).max_by_key(|v| v.started) else {
            return false;
        };
        // On from the pitch heard, with nothing else of the note before.
        v.glide = if glides { v.glide + v.bend + f32::from(v.key) - f32::from(key) } else { 0.0 };
        (v.key, v.bend, v.pressure, v.slide, v.pan) = (key, 0.0, 0.0, 0.0, 0.0);
        v.joined = glides;
        v.tell(v.told);
        self.last = Some(key);
        true
    }

    /// The one voice goes to `key`: joined on, or struck anew after the one before is cut.
    fn alone(&mut self, key: u8, velocity: f32, joined: bool) {
        if self.mode() == 2 && self.join(key) {
            return;
        }
        self.voices.iter_mut().for_each(Voice::cut);
        self.strike(key, velocity, joined);
    }

    /// How much a note on `v`'s key and at its velocity quickens the envelopes.
    fn fast(p: &[f32; at::COUNT], v: &Voice) -> f32 {
        let key = (f32::from(v.key) - p[at::MIDDLE]) / 12.0 * p[at::KEY_TIME];
        fast_exp2(key + (v.velocity - 0.5) * 4.0 * p[at::TOUCH_TIME])
    }

    /// Where the parts of voice `i` stand `n` frames on.
    fn look(&mut self, i: usize, n: usize) -> Look {
        let (p, dt) = (&self.p, n as f32 / self.rate);
        let v = &mut self.voices[i];
        let fast = Self::fast(p, v);
        v.age += dt;
        let mut env = [0.0f32; PARTS.len()];
        let mut lfo = [0.0f32; PARTS.len()];
        for k in 0..PARTS.len() {
            let hurry = if v.life == Life::Released { 1.0 + v.hurry } else { 1.0 };
            env[k] = v.envs[k].step(&self.times[k], dt, fast * hurry);
            let depth = p[part(k, at::LFO)];
            if depth == 0.0 {
                continue;
            }
            let turns = if p[part(k, at::FREE)] >= 0.5 { self.free[k] } else { v.turns[k] };
            let rise = seconds(p[part(k, at::RISE)]);
            let risen = if rise > 0.0 { (v.age / rise).min(1.0) } else { 1.0 };
            lfo[k] = wave(p[part(k, at::WAVE)].round() as usize, turns) * depth * risen;
            v.turns[k] += f64::from(dt) * Self::pace(p, k, self.transport.bpm);
        }
        let amount = |k: usize| p[part(k, at::AMOUNT)];
        let key = f32::from(v.key) - p[at::MIDDLE];
        // From one end of the keyboard to the other, and from the softest touch to the hardest.
        let (across, touch) = (key / 60.0, v.velocity * 2.0 - 1.0);
        let held = if amount(VOLUME) >= 0.5 { env[VOLUME] } else { 1.0 };
        let depth = p[part(VOLUME, at::LFO)];
        Look {
            volume: held * (1.0 - 0.5 * (depth - lfo[VOLUME])) * (1.0 + across * p[at::KEY_VOLUME]).clamp(0.0, 2.0),
            cutoff: env[CUTOFF] * amount(CUTOFF)
                + lfo[CUTOFF]
                + key / 12.0 * p[at::KEY_CUTOFF]
                + touch * p[at::TOUCH_CUTOFF] * 0.5,
            resonance: env[RESONANCE] * amount(RESONANCE)
                + lfo[RESONANCE]
                + across * p[at::KEY_RESONANCE]
                + touch * p[at::TOUCH_RESONANCE],
            pitch: env[PITCH] * amount(PITCH) + lfo[PITCH],
            pan: env[PAN] * amount(PAN) + lfo[PAN] + across * p[at::KEY_PAN] + touch * p[at::TOUCH_PAN],
        }
    }

    /// The turns a second LFO `k` makes.
    fn pace(p: &[f32; at::COUNT], k: usize, bpm: f64) -> f64 {
        match SYNC_BEATS[(p[part(k, at::SYNC)].round() as usize).min(SYNC_BEATS.len() - 1)] {
            0.0 => f64::from(p[part(k, at::RATE)]).exp2(),
            beats => bpm / 60.0 / beats,
        }
    }

    /// Voice `i` over up to [`BLOCK`] frames.
    fn sound(&mut self, i: usize, left: &mut [f32], right: &mut [f32]) {
        let n = left.len();
        let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        let (enveloped, kind) = (self.enveloped(), self.pick(at::FILTER));
        let slide = (-4.6 * n as f32 / (self.glide().0 * self.rate).max(1.0)).exp();
        let mut looks = [None; BLOCK / TICK];
        let ticks = n.div_ceil(TICK);
        for (t, look) in looks[..ticks].iter_mut().enumerate() {
            *look = Some(self.look(i, TICK.min(n - t * TICK)));
        }
        let v = &mut self.voices[i];
        // The pitch moves a block at a time, told only when it does.
        let pitch = looks[0].map_or(0.0, |k: Look| k.pitch);
        v.joined = false;
        let bend = v.bend + v.glide + pitch + f32::from(v.key) - f32::from(v.struck);
        v.glide = if v.glide.abs() < 0.005 { 0.0 } else { v.glide * slide };
        if bend != v.told {
            v.tell(bend);
        }
        v.inst.render(&mut l[..n], &mut r[..n]);
        for (t, look) in looks[..ticks].iter().flatten().enumerate() {
            let at = t * TICK..(t * TICK + TICK).min(n);
            let (l, r) = (&mut l[at.clone()], &mut r[at.clone()]);
            if kind > 0 {
                let key = (self.p[at::CUTOFF] + (look.cutoff + v.slide * 4.0) * 12.0).clamp(LOW, HIGH);
                let res = (self.p[at::RESONANCE] + look.resonance).clamp(0.0, 1.0);
                let hz = key_to_hz(key).min(self.rate * 0.45);
                if v.tuned != (hz, res) {
                    v.tuned = (hz, res);
                    // Of a steep pair only the second rings.
                    let steep = kind == 2 || kind == 4;
                    v.filter[0].set(hz, if steep { res * 0.3 } else { res }, self.rate);
                    v.filter[1].set(hz, res, self.rate);
                }
                run(&mut v.filter, kind, l, r);
            }
            let len = l.len();
            let fade = if v.life == Life::Cut { len as f32 / (CUT * 0.001 * self.rate) } else { 0.0 };
            v.left = (v.left - fade).max(0.0);
            let (level, pan) = (look.volume * v.left, (v.pan + look.pan).clamp(-1.0, 1.0));
            // The side it leans to stays as it is, the other falls.
            let to = (level * (1.0 - pan).min(1.0), level * (1.0 + pan).min(1.0));
            // A new note's first moment is its own: an envelope starts from nought, the rest where they are.
            let from = v.gains.replace(to).unwrap_or(if enveloped { (0.0, 0.0) } else { to });
            let per = 1.0 / len as f32;
            for (k, (l, r)) in l.iter_mut().zip(r).enumerate() {
                let x = (k + 1) as f32 * per;
                left[at.start + k] += *l * (from.0 + (to.0 - from.0) * x);
                right[at.start + k] += *r * (from.1 + (to.1 - from.1) * x);
            }
        }
        let over = match v.life {
            Life::Cut => v.left <= 0.0,
            Life::Released if enveloped => v.envs[VOLUME].done(),
            Life::Released => v.inst.idle(),
            // One that ends by itself, as a hit does.
            _ => v.inst.idle(),
        };
        if over {
            v.free();
        }
    }

    /// A free voice's instrument rings out unheard, so the next note finds it silent.
    fn ring_out(v: &mut Voice, n: usize) {
        let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        v.inst.render(&mut l[..n], &mut r[..n]);
    }
}

/// Both sides through the filters, by a place in [`knobs::FILTERS`] past the first.
fn run(f: &mut [Svf; 2], kind: usize, l: &mut [f32], r: &mut [f32]) {
    match kind {
        1 => f[1].process(l, r, |o| o.low),
        2 => {
            f[0].process(l, r, |o| o.low);
            f[1].process(l, r, |o| o.low);
        }
        3 => f[1].process(l, r, |o| o.high),
        4 => {
            f[0].process(l, r, |o| o.high);
            f[1].process(l, r, |o| o.high);
        }
        5 => f[1].process(l, r, |o| o.band),
        _ => f[1].process(l, r, |o| o.low + o.high),
    }
}

/// How loud filter `kind` lets `hz` through, cut at `key` with resonance `res`, in dB: for a picture of it.
pub fn response(kind: usize, key: f32, res: f32, hz: f32) -> f32 {
    // The analogue filter the digital one is made after.
    let w = hz / key_to_hz(key);
    let one = |res: f32| {
        let k = 2.0 - 1.98 * res.clamp(0.0, 1.0);
        let (re, im) = (1.0 - w * w, k * w);
        1.0 / (re * re + im * im).max(1e-12).sqrt()
    };
    let gain = match kind {
        0 => 1.0,
        1 => one(res),
        2 => one(res * 0.3) * one(res),
        3 => one(res) * w * w,
        4 => one(res * 0.3) * one(res) * w.powi(4),
        5 => one(res) * w,
        _ => one(res) * (1.0 - w * w).abs(),
    };
    6.020_6 * fast_log2(gain.max(1e-6))
}

impl Instrument for Shaped {
    fn note_on(&mut self, key: u8, velocity: f32) {
        let key = key.min(127);
        let joined = self.downs > 0;
        self.press(key);
        if self.mode() > 0 {
            return self.alone(key, velocity, joined);
        }
        self.make_room();
        self.strike(key, velocity, joined);
    }

    fn note_off(&mut self, key: u8) {
        self.lift(key);
        let enveloped = self.enveloped();
        let Some(i) = self.voices.iter().position(|v| v.life == Life::Held && v.key == key) else { return };
        // One voice goes back to the key still down.
        if self.mode() > 0 && self.downs > 0 {
            let (back, velocity) = (self.down[self.downs - 1], self.voices[i].velocity);
            return self.alone(back, velocity, true);
        }
        let v = &mut self.voices[i];
        v.life = Life::Released;
        v.envs.iter_mut().for_each(Env::release);
        // Under an envelope of its own the note is held until that is through.
        if !enveloped {
            v.inst.note_off(v.struck);
        }
    }

    fn hurry(&mut self, key: u8, by: f32) {
        for v in self.voices.iter_mut().filter(|v| v.life == Life::Held && v.key == key) {
            v.hurry = by;
            v.inst.hurry(v.struck, by);
        }
    }

    fn all_off(&mut self) {
        self.downs = 0;
        for v in self.voices.iter_mut().filter(|v| v.life == Life::Held) {
            v.life = Life::Released;
            v.envs.iter_mut().for_each(Env::release);
        }
        if !self.enveloped() {
            self.voices.iter_mut().for_each(|v| v.inst.all_off());
        }
    }

    fn expression(&mut self, key: u8, bend: f32, pressure: f32, slide: f32) {
        for v in self.voices.iter_mut().filter(|v| v.life == Life::Held && v.key == key) {
            // What a joined note is bent by is on its way still, as its key is.
            let back = if v.joined { bend - v.bend } else { 0.0 };
            v.glide -= back;
            let was = v.told - v.bend;
            (v.bend, v.pressure, v.slide) = (bend, pressure.clamp(0.0, 1.0), slide.clamp(0.0, 1.0));
            v.tell(was + bend - back);
        }
    }

    fn pan(&mut self, key: u8, pan: f32) {
        self.voices.iter_mut().filter(|v| v.life == Life::Held && v.key == key).for_each(|v| v.pan = pan);
    }

    fn transport(&mut self, t: Transport) {
        self.transport = t;
        self.voices.iter_mut().for_each(|v| v.inst.transport(t));
    }

    fn idle(&self) -> bool {
        self.voices.iter().all(|v| v.life == Life::Free && v.inst.idle())
    }

    fn latency(&self) -> usize {
        self.voices.first().map_or(0, |v| v.inst.latency())
    }

    fn set(&mut self, index: usize, value: f32) {
        match index {
            i if self.own.glide == Some(i) => self.knobs.0 = value,
            i if self.own.one.knob() == Some(i) => self.knobs.1 = value,
            _ => self.voices.iter_mut().for_each(|v| v.inst.set(index, value)),
        }
    }

    fn shape(&mut self, index: usize, value: f32) {
        self.turn(index, value);
        self.read();
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (left, right) in left.chunks_mut(BLOCK).zip(right.chunks_mut(BLOCK)) {
            for i in 0..self.voices.len() {
                match self.voices[i].life {
                    Life::Free if self.voices[i].inst.idle() => {}
                    Life::Free => Self::ring_out(&mut self.voices[i], left.len()),
                    _ => self.sound(i, left, right),
                }
            }
            for k in 0..PARTS.len() {
                let dt = left.len() as f64 / f64::from(self.rate);
                self.free[k] = match SYNC_BEATS[(self.pick(part(k, at::SYNC))).min(SYNC_BEATS.len() - 1)] {
                    // In time it stands where the song does.
                    beats if beats > 0.0 && self.transport.playing => self.transport.beat / beats,
                    _ => self.free[k] + dt * Self::pace(&self.p, k, self.transport.bpm),
                };
            }
        }
    }
}

#[cfg(test)]
mod tests;
