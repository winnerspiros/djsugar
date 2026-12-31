//! A reverb that plays every sound through the answer of a space: a made one, or any recording of one.
//!
//! The answer is cut into short parts and long ones, each multiplied as spectra with the sound that is as old as the
//! part. A long part's work is spread over the time until it is heard, so no block pays for it alone.

use std::ops::Range;
use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use super::kit::{Glide, Pole, Ring, mix};
use super::{Block, Effect, MOST, store};
use crate::dsp::{Noise, fast_exp2, fast_sin};
use crate::param::{Desc, desc};
use crate::sample::Sample;

pub const SPACE_PARAMS: [Desc; 7] = [
    desc("Space", 0.0, 5.0, 1.0),
    desc("Decay", 0.1, 4.0, 1.8),
    desc("Damping", 0.0, 1.0, 0.35),
    desc("Pre-delay", 0.0, 200.0, 12.0),
    desc("Low cut", 20.0, 1000.0, 90.0),
    desc("Width", 0.0, 1.0, 1.0),
    desc("Mix", 0.0, 1.0, 0.25),
];

/// The spaces a [`Space`] can make when no recording is picked.
pub const SPACES: [&str; 6] = ["Room", "Hall", "Church", "Spring", "Gated", "Reverse"];

/// A short part's frames, which is also how late the wet sound is: the least pre-delay there is.
pub(super) const SHORT: usize = 256;
/// Short parts to a long one, and the short parts there are: the time two long ones take to be ready.
const TICKS: usize = 16;
const LONG: usize = SHORT * TICKS;
const SHORTS: usize = 2 * TICKS;
/// The longest answer, in seconds.
const LONGEST: f32 = 4.0;

/// Rows of spectra, their real and imaginary numbers apart so sums of products run several at once.
#[derive(Debug)]
pub(super) struct Spectra {
    bins: usize,
    re: Vec<f32>,
    im: Vec<f32>,
}

impl Spectra {
    pub(super) fn new(rows: usize, bins: usize) -> Self {
        Self { bins, re: vec![0.0; rows * bins], im: vec![0.0; rows * bins] }
    }

    fn row(&self, i: usize) -> (&[f32], &[f32]) {
        let r = i * self.bins..(i + 1) * self.bins;
        (&self.re[r.clone()], &self.im[r])
    }

    fn put(&mut self, i: usize, x: &[Complex32]) {
        let r = i * self.bins..(i + 1) * self.bins;
        for ((re, im), x) in self.re[r.clone()].iter_mut().zip(&mut self.im[r]).zip(x) {
            (*re, *im) = (x.re, x.im);
        }
    }

    /// Adds the product of two rows to row `i`.
    fn add(&mut self, i: usize, (ar, ai): (&[f32], &[f32]), (br, bi): (&[f32], &[f32])) {
        let n = self.bins;
        let r = i * n..(i + 1) * n;
        let (sr, si) = (&mut self.re[r.clone()], &mut self.im[r]);
        let (ar, ai, br, bi) = (&ar[..n], &ai[..n], &br[..n], &bi[..n]);
        for k in 0..n {
            sr[k] += ar[k] * br[k] - ai[k] * bi[k];
            si[k] += ar[k] * bi[k] + ai[k] * br[k];
        }
    }

    fn clear(&mut self) {
        self.re.fill(0.0);
        self.im.fill(0.0);
    }
}

/// A transform there and back over twice `size` frames.
pub(super) struct Transform {
    size: usize,
    there: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
    pub(super) time: Vec<f32>,
    spectrum: Vec<Complex32>,
    scratch: Vec<Complex32>,
}

impl std::fmt::Debug for Transform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transform").field("size", &self.size).finish_non_exhaustive()
    }
}

impl Transform {
    pub(super) fn new(size: usize) -> Self {
        let mut plan = RealFftPlanner::<f32>::new();
        let (there, back) = (plan.plan_fft_forward(2 * size), plan.plan_fft_inverse(2 * size));
        let scratch = vec![Complex32::default(); there.get_scratch_len().max(back.get_scratch_len())];
        Self { size, time: there.make_input_vec(), spectrum: there.make_output_vec(), scratch, there, back }
    }

    /// The spectrum of `time`, times `gain`, into row `i` of `to`.
    pub(super) fn forward(&mut self, to: &mut Spectra, i: usize) {
        // The lengths are the plan's own, which is all it could fail on.
        let _ = self.there.process_with_scratch(&mut self.time, &mut self.spectrum, &mut self.scratch);
        to.put(i, &self.spectrum);
    }

    /// Row `i` of `from` back as sound: its later half, which has all of the past in it.
    fn inverse(&mut self, from: &Spectra, i: usize, out: &mut [f32]) {
        let (re, im) = from.row(i);
        for ((x, re), im) in self.spectrum.iter_mut().zip(re).zip(im) {
            *x = Complex32::new(*re, *im);
        }
        // A real sound's first and last bins have no imaginary part; rounding may have left some.
        self.spectrum[0].im = 0.0;
        self.spectrum[self.size].im = 0.0;
        let _ = self.back.process_with_scratch(&mut self.spectrum, &mut self.time, &mut self.scratch);
        out.copy_from_slice(&self.time[self.size..]);
    }
}

/// Which answer a part of the sound goes through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Plays {
    Old,
    New,
    Both,
}

/// The sound against one length of part.
#[derive(Debug)]
pub(super) struct Stage {
    fft: Transform,
    /// The last two parts' worth of sound, by side.
    pub(super) past: [Vec<f32>; 2],
    /// The right side's, whole, for when its turn comes.
    whole: Vec<f32>,
    /// The spectra of the sound, newest at `at`, by age and side.
    heard: Spectra,
    ages: usize,
    at: usize,
    /// What the answer that plays makes of it, and what the next one does while the two change over; both sides each.
    sum: [Spectra; 2],
    pub(super) out: [Vec<f32>; 2],
    spare: Vec<f32>,
}

impl Stage {
    pub(super) fn new(size: usize, ages: usize) -> Self {
        Self {
            fft: Transform::new(size),
            past: [0, 1].map(|_| vec![0.0; 2 * size]),
            whole: vec![0.0; 2 * size],
            heard: Spectra::new(2 * ages, size + 1),
            ages,
            at: 0,
            sum: [0, 1].map(|_| Spectra::new(2, size + 1)),
            out: [0, 1].map(|_| vec![0.0; size]),
            spare: vec![0.0; size],
        }
    }

    /// The newest part of side `ch` as a spectrum; side 0 first, which moves on to the next place.
    pub(super) fn hear(&mut self, ch: usize) {
        if ch == 0 {
            self.at = (self.at + 1) % self.ages;
            self.sum.iter_mut().for_each(Spectra::clear);
            self.whole.copy_from_slice(&self.past[1]);
            self.fft.time.copy_from_slice(&self.past[0]);
            self.past.iter_mut().for_each(|p| p.copy_within(self.fft.size.., 0));
        } else {
            self.fft.time.copy_from_slice(&self.whole);
        }
        self.fft.forward(&mut self.heard, 2 * self.at + ch);
    }

    /// Adds parts `parts` of answer `which`, both sides in turn, against the sound as old as each.
    pub(super) fn multiply(&mut self, which: usize, answer: &Spectra, parts: Range<usize>) {
        for p in parts {
            let age = p / 2;
            let row = 2 * ((self.at + self.ages - age) % self.ages) + p % 2;
            self.sum[which].add(p % 2, self.heard.row(row), answer.row(p));
        }
    }

    /// Side `ch` as sound: from the old answer, the new one, or over the part from one to the other.
    pub(super) fn sound(&mut self, ch: usize, plays: Plays) {
        let which = usize::from(plays == Plays::New);
        self.fft.inverse(&self.sum[which], ch, &mut self.out[ch]);
        if plays == Plays::Both {
            self.fft.inverse(&self.sum[1], ch, &mut self.spare);
            let step = 1.0 / self.spare.len() as f32;
            for (i, (o, new)) in self.out[ch].iter_mut().zip(&self.spare).enumerate() {
                *o = mix(*o, *new, (i as f32 + 0.5) * step);
            }
        }
    }

    pub(super) fn clear(&mut self) {
        self.heard.clear();
        self.sum.iter_mut().for_each(Spectra::clear);
        self.past.iter_mut().chain(&mut self.out).for_each(|v| v.fill(0.0));
    }
}

/// A space's answer in parts, both sides in turn, and how many of each length there are.
#[derive(Debug)]
struct Answer {
    short: Spectra,
    long: Spectra,
    shorts: usize,
    longs: usize,
}

/// What an answer is made from.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Plan {
    space: usize,
    decay: f32,
    damping: f32,
}

/// Makes an answer a part at a time beside the one that plays.
#[derive(Debug)]
struct Maker {
    plan: Plan,
    /// The next short part to make, of `count`.
    at: usize,
    count: usize,
    gain: f32,
    noise: Noise,
    dull: Pole,
    /// Short parts gathered into a long one, by side.
    long: [Vec<f32>; 2],
    fft: [Transform; 2],
    /// Sides of a gathered long part still to be turned into spectra.
    owed: usize,
}

impl Maker {
    fn start(&mut self, plan: Plan, rate: f32, recorded: Option<&Sample>) {
        let frames = recorded.map_or(plan.frames(rate), Sample::len).clamp(1, (LONGEST * rate) as usize);
        (self.plan, self.at, self.count, self.owed) = (plan, 0, frames.div_ceil(SHORT), 0);
        self.noise = Noise::default();
        self.dull.clear();
        // As much power as comes in, however long the answer.
        let power: f32 = match recorded {
            Some(s) => {
                let sides = s.left.iter().chain(&s.right).take(2 * frames).map(|v| v * v).sum::<f32>() * 0.5;
                sides.max(1e-9)
            }
            None => {
                let looks = 256;
                let one = frames as f32 / rate / looks as f32;
                // White noise from -1 to 1 has a third of full power.
                (0..looks).map(|i| plan.level((i as f32 + 0.5) * one).powi(2)).sum::<f32>() * one * rate / 3.0
            }
        };
        self.gain = 0.5 / power.max(1e-9).sqrt();
    }

    /// The next step towards `to`; true once it is whole.
    fn step(&mut self, rate: f32, recorded: Option<&Sample>, to: &mut Answer) -> bool {
        if self.owed > 0 {
            let ch = 2 - self.owed;
            let q = (self.at.div_ceil(TICKS)) - 1 - SHORTS / TICKS;
            let t = &mut self.fft[1];
            t.time[..LONG].copy_from_slice(&self.long[ch]);
            t.time[LONG..].fill(0.0);
            t.forward(&mut to.long, 2 * q + ch);
            self.owed -= 1;
            return self.owed == 0 && self.at >= self.count;
        }
        for _ in 0..4 {
            let mut part = [[0.0; SHORT]; 2];
            self.part(rate, recorded, &mut part);
            let p = self.at;
            self.at += 1;
            if p < SHORTS {
                for (ch, part) in part.iter().enumerate() {
                    let t = &mut self.fft[0];
                    t.time[..SHORT].copy_from_slice(part);
                    t.time[SHORT..].fill(0.0);
                    t.forward(&mut to.short, 2 * p + ch);
                }
            } else {
                let k = p % TICKS;
                for (long, part) in self.long.iter_mut().zip(&part) {
                    if k == 0 {
                        long.fill(0.0);
                    }
                    long[k * SHORT..(k + 1) * SHORT].copy_from_slice(part);
                }
                if k + 1 == TICKS || self.at == self.count {
                    self.owed = 2;
                }
            }
            if self.at == self.count {
                (to.shorts, to.longs) = (self.count.min(SHORTS), self.count.saturating_sub(SHORTS).div_ceil(TICKS));
                return self.owed == 0;
            }
            if self.owed > 0 {
                break;
            }
        }
        false
    }

    /// The answer's sound in the part in hand, scaled for a transform there and back.
    fn part(&mut self, rate: f32, recorded: Option<&Sample>, out: &mut [[f32; SHORT]; 2]) {
        let from = self.at * SHORT;
        let size = if self.at < SHORTS { SHORT } else { LONG };
        let gain = self.gain / (2 * size) as f32;
        let t = from as f32 / rate;
        let plan = self.plan;
        if let Some(s) = recorded {
            for (out, x) in out.iter_mut().zip([&s.left, &s.right]) {
                for (o, x) in out.iter_mut().zip(x.iter().skip(from)) {
                    *o = x * gain;
                }
            }
            return;
        }
        if plan.space == 3 {
            for i in 0..SHORT {
                let t = t + i as f32 / rate;
                (out[0][i], out[1][i]) = (plan.spring(t, 0.0) * gain, plan.spring(t, 0.35) * gain);
            }
        } else {
            // Few echoes at first, then more and more of them, as loud together.
            let thick: f32 = [0.05, 0.02, 0.03, 0.0, 0.01, 0.01][plan.space];
            for i in 0..SHORT {
                let t = t + i as f32 / rate;
                let many = ((t / thick.max(1e-6)).powi(2) + 0.02).min(1.0);
                let level = gain * plan.level(t) / many.sqrt();
                for out in out.iter_mut() {
                    let here = self.noise.white();
                    out[i] = if 0.5 + 0.5 * self.noise.white() < many { here * level } else { 0.0 };
                }
            }
        }
        if plan.damping == 0.0 {
            return;
        }
        // The highs go first: a low pass that closes as the space rings out.
        let gone = (t / plan.decay).min(1.0);
        self.dull.set(18_000.0 * fast_exp2(-7.0 * plan.damping * gone), rate);
        let [l, r] = out;
        for (l, r) in l.iter_mut().zip(r) {
            [*l, *r] = self.dull.low([*l, *r]);
        }
    }
}

impl Plan {
    /// The answer's length in frames.
    fn frames(&self, rate: f32) -> usize {
        let seconds = match self.space {
            4 => self.decay * 0.3 + 0.02,
            5 => self.decay * 0.5,
            _ => self.decay * 1.1,
        };
        (seconds * rate) as usize
    }

    /// The level `t` seconds in.
    fn level(&self, t: f32) -> f32 {
        // 60 dB down by the decay.
        let fall = |t: f32| fast_exp2(-9.966 * t / self.decay);
        match self.space {
            1 => fall(t) * (t / 0.012).min(1.0),
            2 => fall(t) * (t / 0.06).min(1.0),
            4 => {
                // Held, then shut in 20 ms.
                let end = self.decay * 0.3;
                (1.0 - 0.5 * t / end).max(0.0) * (1.0 - (t - end) / 0.02).clamp(0.0, 1.0)
            }
            5 => {
                let end = self.decay * 0.5;
                fast_exp2(-6.0 * (1.0 - t / end)) * ((end - t) / 0.004).clamp(0.0, 1.0)
            }
            _ => fall(t),
        }
    }

    /// A spring tank `t` seconds in: every echo a whoop, since a spring carries the highs slower than the lows.
    fn spring(&self, t: f32, apart: f32) -> f32 {
        let mut sum = 0.0;
        for (k, every) in [0.037f32, 0.043].into_iter().enumerate() {
            let every = every * (1.0 + 0.04 * apart);
            // Each time round the whoop is longer; echoes older than three rounds have rung out.
            let round = (t / every) as i32;
            for n in (round - 3).max(0)..=round {
                let since = t - n as f32 * every;
                let long = every * (0.9 + 0.35 * n as f32).min(3.4);
                let u = since / long;
                if u < 1.0 {
                    // Rising from 200 Hz to 4.5 kHz, the phase being the sum of the pitch so far.
                    let turns = long * (200.0 * u + 4300.0 * u * u * u / 3.0) + apart + k as f32 * 0.2;
                    sum += fast_sin(turns) * fast_sin(0.5 * u) * if n % 2 == 0 { 1.0 } else { -1.0 };
                }
            }
        }
        sum * fast_exp2(-9.966 * t / self.decay)
    }
}

/// Reverb by convolution, in six made spaces or in any recorded one, which plays as it was recorded: Space, Decay and
/// Damping shape the made ones.
#[derive(Debug)]
pub struct Space {
    rate: f32,
    p: [f32; 7],
    recorded: Option<Sample>,
    before: [Ring; 2],
    by: Glide,
    short: Stage,
    long: Stage,
    /// The long parts' sound that plays now; the next is being made in `long.out`.
    playing: [Vec<f32>; 2],
    /// Frames into the short part in hand, and that part's place in the long one.
    fill: usize,
    tick: usize,
    answers: [Answer; 2],
    maker: Maker,
    made: Option<Plan>,
    /// The second answer is being made.
    busy: bool,
    /// The second answer is whole, and what the short and the long parts play while it takes the first one's place.
    ready: bool,
    plays: [Plays; 2],
    cut: Pole,
    wet: Glide,
}

impl Space {
    pub fn new(rate: f32) -> Self {
        Self::with(rate, None)
    }

    /// Plays through a recorded space's answer when there is one.
    pub fn with(rate: f32, recorded: Option<&Sample>) -> Self {
        let recorded = recorded.filter(|s| !s.is_empty()).map(|s| s.at_rate(rate));
        let longs = ((LONGEST * rate) as usize).div_ceil(SHORT).saturating_sub(SHORTS).div_ceil(TICKS);
        let answer = || Answer {
            short: Spectra::new(2 * SHORTS, SHORT + 1),
            long: Spectra::new(2 * longs, LONG + 1),
            shorts: 0,
            longs: 0,
        };
        Self {
            rate,
            p: SPACE_PARAMS.map(|d| d.default),
            recorded,
            before: [0, 1].map(|_| Ring::new((rate * 0.2) as usize + 8)),
            by: Glide::default(),
            short: Stage::new(SHORT, SHORTS),
            long: Stage::new(LONG, longs + 1),
            playing: [0, 1].map(|_| vec![0.0; LONG]),
            fill: 0,
            tick: 0,
            answers: [answer(), answer()],
            maker: Maker {
                plan: Plan { space: 0, decay: 1.0, damping: 0.0 },
                at: 0,
                count: 0,
                gain: 1.0,
                noise: Noise::default(),
                dull: Pole::default(),
                long: [0, 1].map(|_| vec![0.0; LONG]),
                fft: [Transform::new(SHORT), Transform::new(LONG)],
                owed: 0,
            },
            made: None,
            busy: false,
            ready: false,
            plays: [Plays::Old; 2],
            cut: Pole::default(),
            wet: Glide::default(),
        }
    }

    fn plan(&self) -> Plan {
        Plan { space: self.p[0].round() as usize, decay: self.p[1], damping: self.p[2] }
    }

    /// Makes a little more of the answer the knobs ask for.
    fn make(&mut self) {
        if !self.busy && !self.ready && self.made != Some(self.plan()) {
            self.maker.start(self.plan(), self.rate, self.recorded.as_ref());
            self.busy = true;
        }
        if self.busy && self.maker.step(self.rate, self.recorded.as_ref(), &mut self.answers[1]) {
            (self.busy, self.ready) = (false, true);
        }
    }

    /// The new answer in the old one's place.
    fn take(&mut self) {
        self.answers.swap(0, 1);
        self.made = Some(self.maker.plan);
        self.ready = false;
        self.plays = [Plays::Old; 2];
    }

    /// A short part of sound is whole: its own echoes now, and a share of the long parts' work. A new answer comes in
    /// over one short part, then over the first long one begun after it, so nothing jumps.
    fn part(&mut self) {
        self.plays[0] = match self.plays[0] {
            Plays::Old if self.ready => Plays::Both,
            Plays::Old => Plays::Old,
            _ => Plays::New,
        };
        let step = (self.tick + 1) % TICKS;
        if step == 0 && self.plays[0] == Plays::New {
            self.plays[1] = Plays::Both;
        }
        let [short, long] = self.plays;
        for (short, long) in self.short.past.iter().zip(&mut self.long.past) {
            long[LONG + self.tick * SHORT..][..SHORT].copy_from_slice(&short[SHORT..]);
        }
        self.short.hear(0);
        self.short.hear(1);
        for (which, a) in self.answers.iter().enumerate() {
            if short == Plays::Both || which == usize::from(short == Plays::New) {
                self.short.multiply(which, &a.short, 0..2 * a.shorts);
            }
        }
        self.short.sound(0, short);
        self.short.sound(1, short);
        if self.tick == 0 {
            std::mem::swap(&mut self.playing, &mut self.long.out);
        }
        // The long part that ends with this tick is worked on from now until the one after next needs it.
        match step {
            0 | 1 => self.long.hear(step),
            s if s < TICKS - 2 => {
                for (which, a) in self.answers.iter().enumerate().take(if long == Plays::Both { 2 } else { 1 }) {
                    let (steps, all) = (TICKS - 4, 2 * a.longs);
                    self.long.multiply(which, &a.long, (s - 2) * all / steps..(s - 1) * all / steps);
                }
            }
            s => self.long.sound(s + 2 - TICKS, long),
        }
        self.tick = step;
        if step == TICKS - 1 && long == Plays::Both {
            self.take();
        }
    }
}

impl Effect for Space {
    fn set(&mut self, i: usize, v: f32) {
        if store(&mut self.p, &SPACE_PARAMS, i, v) && i == 4 {
            self.cut.set(self.p[4], self.rate);
        }
    }

    fn prepare(&mut self) {
        while self.made != Some(self.plan()) {
            self.make();
            if self.ready {
                self.take();
            }
        }
    }

    fn process(&mut self, b: Block<'_>) {
        let n = b.left.len();
        let [_, _, _, pre, _, width, wet] = self.p;
        self.make();
        let by = self.by.to((pre * 0.001 * self.rate - SHORT as f32).max(0.0).round(), n).past(n);
        let mut x = [[0.0; MOST]; 2];
        for ((line, side), x) in self.before.iter_mut().zip([&*b.left, &*b.right]).zip(&mut x) {
            line.put(side);
            line.read(by, &mut x[..n]);
        }
        let mut from = 0;
        while from < n {
            let m = (n - from).min(SHORT - self.fill);
            for ch in 0..2 {
                self.short.past[ch][SHORT + self.fill..][..m].copy_from_slice(&x[ch][from..from + m]);
                // The long parts' sound runs a short part behind the tick it was swapped in at.
                let at = (self.tick + TICKS - 1) % TICKS * SHORT + self.fill;
                let (short, long) = (&self.short.out[ch][self.fill..][..m], &self.playing[ch][at..][..m]);
                for ((x, s), l) in x[ch][from..from + m].iter_mut().zip(short).zip(long) {
                    *x = s + l;
                }
            }
            self.fill += m;
            from += m;
            if self.fill == SHORT {
                self.fill = 0;
                self.part();
            }
        }
        let wet = self.wet.to(wet, n);
        for i in 0..n {
            let [l, r] = self.cut.high([x[0][i], x[1][i]]);
            let (m, s) = (0.5 * (l + r), 0.5 * (l - r) * width);
            b.left[i] = mix(b.left[i], m + s, wet.at(i));
            b.right[i] = mix(b.right[i], m - s, wet.at(i));
        }
    }

    fn reset(&mut self) {
        self.before.iter_mut().for_each(Ring::clear);
        self.short.clear();
        self.long.clear();
        self.playing.iter_mut().for_each(|p| p.fill(0.0));
        self.cut.clear();
    }

    fn tail(&self) -> usize {
        let answer = self.recorded.as_ref().map_or(self.plan().frames(self.rate), Sample::len);
        answer + 2 * LONG + (self.p[3] * 0.001 * self.rate) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    /// All wet, no pre-delay, nothing cut.
    const OPEN: [(usize, f32); 3] = [(3, 0.0), (4, 20.0), (6, 1.0)];

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_recorded_space_answers_as_plain_convolution_does() {
        // Spikes in every kind of part: short ones, the first long one, the last.
        let n = 60_000;
        let spikes =
            [(0usize, 1.0f32), (100, -0.5), (5000, 0.4), (8191, 0.3), (8192, 0.7), (20_000, -0.6), (59_999, 0.5)];
        let mut left = vec![0.0; n];
        spikes.iter().for_each(|&(at, v)| left[at] = v);
        let right: Vec<f32> = left.iter().map(|v| -v).collect();
        let mut fx = Space::with(RATE, Some(&Sample::stereo(RATE, left, right)));
        OPEN.iter().for_each(|&(i, v)| fx.set(i, v));
        fx.prepare();
        let mut noise = Noise::default();
        let x: Vec<f32> = (0..100_000).map(|i| if i < 30_000 { noise.white() * 0.3 } else { 0.0 }).collect();
        let (mut l, mut r) = (x.clone(), x.clone());
        // In uneven blocks, as live notes cut them.
        let mut at = 0;
        for k in 0.. {
            let to = (at + [64, 17, 64, 40][k % 4]).min(l.len());
            if at == to {
                break;
            }
            let transport = crate::fx::Transport::default();
            fx.process(Block { left: &mut l[at..to], right: &mut r[at..to], key: None, transport });
            at = to;
        }
        let power: f32 = spikes.iter().map(|s| s.1 * s.1).sum();
        let mut plain = Pole::default();
        plain.set(20.0, RATE);
        let want: Vec<f32> = (0..x.len())
            .map(|t| {
                let y: f32 = spikes.iter().filter(|s| t >= s.0 + SHORT).map(|&(at, v)| x[t - at - SHORT] * v).sum();
                plain.high([y * 0.5 / power.sqrt(), 0.0])[0]
            })
            .collect();
        let off = l.iter().zip(&want).map(|(a, b)| (a - b).powi(2)).sum::<f32>();
        let all = want.iter().map(|v| v * v).sum::<f32>();
        assert!(off < all * 1e-4, "{off} of {all}");
        assert!(l.iter().zip(&r).all(|(a, b)| (a + b).abs() < 1e-4), "each side has its own answer");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn every_space_has_its_shape_and_the_same_power() {
        let mut noise = Noise::default();
        let hiss: Vec<f32> = (0..144_000).map(|_| noise.white() * 0.3).collect();
        let power = |x: &[f32]| 10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).max(1e-12).log10();
        for (space, name) in SPACES.iter().enumerate() {
            let mut knobs = OPEN.to_vec();
            knobs.extend([(0, space as f32), (1, 1.0), (2, 0.0)]);
            let mut fx = made(EffectKind::Space, &knobs);
            let out = through(fx.as_mut(), &impulse(72_000)).0;
            let at = |s: f32| power(&out[(s * RATE) as usize..][..2400]);
            match *name {
                "Gated" => assert!(at(0.2) > at(0.05) - 6.0 && at(0.4) < at(0.2) - 40.0, "{name}"),
                "Reverse" => assert!(at(0.4) > at(0.1) + 15.0 && at(0.6) < at(0.4) - 40.0, "{name}"),
                _ => {
                    let fell = at(0.75) - at(0.25);
                    assert!((fell + 30.0).abs() < 6.0, "{name} falls 30 dB in half its decay: {fell}");
                }
            }
            fx.reset();
            let out = through(fx.as_mut(), &hiss).0;
            let gap = power(&out[96_000..]) - power(&hiss);
            assert!((-12.0..0.0).contains(&gap), "{name}: {gap} dB");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_new_space_comes_in_while_playing_without_a_click() {
        let mut fx = made(EffectKind::Space, &[(1, 4.0), (6, 1.0)]);
        let x = sine(200.0, 0.3, 96_000);
        let _ = through(fx.as_mut(), &x);
        fx.set(0, 4.0);
        fx.set(1, 0.4);
        let out = through(fx.as_mut(), &x).0;
        let step = out.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.05, "{step}");
        // The short one has taken over: silence follows soon.
        let after = through(fx.as_mut(), &vec![0.0; 24_000]).0;
        assert!(peak(&after[20_000..]) < 1e-4, "{}", peak(&after[20_000..]));
    }
}
