//! Filters that move, and ones that sing: a sweeping filter, vowels and strings that ring along.

use super::kit::{Glide, Pole, Ring, Turn, bend, blend, follow, mix};
use super::vocoder::CHORD;
use super::{Block, Effect, MOST, store};
use crate::dsp::{Svf, coef, db_to_gain, fast_sin, key_to_hz};
use crate::param::{Desc, desc};

pub const FILTER_PARAMS: [Desc; 9] = [
    desc("Mode", 0.0, 2.0, 0.0),
    desc("Cutoff", 20.0, 20_000.0, 2000.0),
    desc("Resonance", 0.0, 1.0, 0.3),
    desc("LFO beats", 0.0, 16.0, 0.0),
    desc("LFO depth", 0.0, 6.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
    desc("Slope", 0.0, 1.0, 0.0),
    desc("Drive", 0.0, 24.0, 0.0),
    desc("Follow depth", -6.0, 6.0, 0.0),
];

pub const FILTER_MODES: [&str; 3] = ["Low pass", "High pass", "Band pass"];
pub const SLOPES: [&str; 2] = ["12 dB", "24 dB"];

/// Frames between two looks at where a filter has moved to.
const STEP: usize = 16;

/// The steeper slope's second stage hardly rings: the resonance is the first one's alone.
const SECOND: f32 = 0.08;

/// The gain in dB the filter with knobs `p` (of [`FILTER_PARAMS`]) gives at each of `freqs` while it stands still.
pub fn filter_curve(p: &[f32], freqs: &[f32], out: &mut [f32]) {
    let at = |i: usize| p.get(i).copied().unwrap_or(FILTER_PARAMS[i].default);
    let stages = [damp(at(2)), damp(SECOND)];
    let stages = if at(6) >= 0.5 { &stages[..] } else { &stages[..1] };
    for (o, f) in out.iter_mut().zip(freqs) {
        let x = f / at(1);
        let power = stages.iter().map(|k| {
            let above = match at(0).round() as u32 {
                1 => x.powi(4),
                2 => (k * x).powi(2),
                _ => 1.0,
            };
            above / ((1.0 - x * x).powi(2) + (k * x).powi(2))
        });
        *o = 10.0 * power.product::<f32>().max(1e-12).log10();
    }
}

/// [`Svf::set`]'s damping for a resonance.
fn damp(resonance: f32) -> f32 {
    2.0 - 1.98 * resonance
}

/// A resonant low, high or band pass whose cutoff can sweep with the beat and follow the level.
#[derive(Debug)]
pub struct Filter {
    rate: f32,
    p: [f32; 9],
    svf: [Svf; 2],
    turn: Turn,
    env: f32,
    drive: Glide,
    wet: Glide,
}

impl Filter {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: FILTER_PARAMS.map(|d| d.default),
            svf: [Svf::default(); 2],
            turn: Turn::default(),
            env: 0.0,
            drive: Glide::default(),
            wet: Glide::default(),
        }
    }
}

impl Effect for Filter {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &FILTER_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [mode, cut, res, period, depth, wet, slope, drive, follows] = self.p;
        let n = b.left.len();
        let mut dry = [[0.0; MOST]; 2];
        dry[0][..n].copy_from_slice(b.left);
        dry[1][..n].copy_from_slice(b.right);
        // The sidechain's level, when there is one, else its own.
        let mut level = [0.0; MOST];
        if follows != 0.0 {
            let (kl, kr) = b.key.unwrap_or((b.left, b.right));
            let (up, down) = (coef(4.0, self.rate), coef(160.0, self.rate));
            for (o, (l, r)) in level.iter_mut().zip(kl.iter().zip(kr)) {
                self.env = follow(self.env, l.abs().max(r.abs()), up, down);
                *o = self.env.min(1.0);
            }
        }
        if drive > 0.0 {
            let g = self.drive.to(db_to_gain(drive), n);
            // Half of the level it adds is taken back.
            let back = db_to_gain(-0.5 * drive);
            for (i, (l, r)) in b.left.iter_mut().zip(b.right.iter_mut()).enumerate() {
                (*l, *r) = (bend(*l * g.at(i)) * back, bend(*r * g.at(i)) * back);
            }
        }
        let phase = self.turn.over(0.0, period, &b.transport, n, self.rate);
        let stages = if slope >= 0.5 { 2 } else { 1 };
        for from in (0..n).step_by(STEP) {
            let to = (from + STEP).min(n);
            let lfo = if period > 0.0 { fast_sin(phase.at(from)) * depth } else { 0.0 };
            let hz = (cut * (lfo + level[from] * follows).exp2()).clamp(20.0, 20_000.0);
            for (f, res) in self.svf[..stages].iter_mut().zip([res, SECOND]) {
                f.set(hz, res, self.rate);
                let (l, r) = (&mut b.left[from..to], &mut b.right[from..to]);
                match mode.round() as u32 {
                    1 => f.process(l, r, |o| o.high),
                    2 => {
                        let k = damp(res);
                        f.process(l, r, |o| o.band * k);
                    }
                    _ => f.process(l, r, |o| o.low),
                }
            }
        }
        let wet = self.wet.to(wet, n);
        blend(b.left, &dry[0], wet);
        blend(b.right, &dry[1], wet);
    }

    fn reset(&mut self) {
        self.svf.iter_mut().for_each(Svf::reset);
        self.env = 0.0;
    }

    fn tail(&self) -> usize {
        9600
    }
}

pub const VOWEL_PARAMS: [Desc; 7] = [
    desc("Vowel", 0.0, 1.0, 0.0),
    desc("Formant", -12.0, 12.0, 0.0),
    desc("Resonance", 0.0, 1.0, 0.6),
    desc("LFO beats", 0.0, 16.0, 0.0),
    desc("Sweep", 0.0, 1.0, 0.5),
    desc("Follow", -1.0, 1.0, 0.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

/// The mouth's three resonances for A, E, I, O and U: frequencies in Hz and gains in dB.
const MOUTHS: [[(f32, f32); 3]; 5] = [
    [(700.0, 0.0), (1150.0, -5.0), (2650.0, -12.0)],
    [(430.0, 0.0), (1750.0, -8.0), (2550.0, -12.0)],
    [(290.0, 0.0), (2050.0, -12.0), (2900.0, -15.0)],
    [(430.0, 0.0), (820.0, -6.0), (2600.0, -20.0)],
    [(330.0, 0.0), (640.0, -12.0), (2500.0, -26.0)],
];

/// Makes a sound sing A, E, I, O, U and everything between, by hand, to the beat or louder to brighter.
#[derive(Debug)]
pub struct Vowel {
    rate: f32,
    p: [f32; 7],
    mouth: [Svf; 3],
    turn: Turn,
    env: f32,
    wet: Glide,
}

impl Vowel {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            p: VOWEL_PARAMS.map(|d| d.default),
            mouth: [Svf::default(); 3],
            turn: Turn::default(),
            env: 0.0,
            wet: Glide::default(),
        }
    }
}

impl Effect for Vowel {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &VOWEL_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [vowel, size, res, beats, sweep, follows, wet] = self.p;
        let n = b.left.len();
        for (l, r) in b.left.iter().zip(b.right.iter()) {
            self.env = follow(self.env, l.abs().max(r.abs()), coef(6.0, self.rate), coef(180.0, self.rate));
        }
        let phase = self.turn.over(0.0, beats, &b.transport, n, self.rate);
        let lfo = if beats > 0.0 { (0.5 - 0.5 * fast_sin(phase.at(0) + 0.25)) * sweep } else { 0.0 };
        let at = (vowel + lfo + follows * self.env.min(1.0)).clamp(0.0, 1.0) * (MOUTHS.len() - 1) as f32;
        let i = (at as usize).min(MOUTHS.len() - 2);
        let (part, moved) = (at - i as f32, (size / 12.0).exp2());
        let mut sum = [[0.0; MOST]; 2];
        for (k, f) in self.mouth.iter_mut().enumerate() {
            let ((fa, ga), (fb, gb)) = (MOUTHS[i][k], MOUTHS[i + 1][k]);
            // Between two mouths, by ratio.
            let hz = fa * (fb / fa).powf(part) * moved;
            let sharp = 0.75 + 0.22 * res;
            f.set(hz, sharp, self.rate);
            let gain = db_to_gain(mix(ga, gb, part)) * damp(sharp) * 3.0;
            let (mut l, mut r) = ([0.0; MOST], [0.0; MOST]);
            l[..n].copy_from_slice(b.left);
            r[..n].copy_from_slice(b.right);
            // Neighbours turned over, so they do not cancel between them.
            let gain = if k == 1 { -gain } else { gain };
            f.process(&mut l[..n], &mut r[..n], |o| o.band * gain);
            for i in 0..n {
                sum[0][i] += l[i];
                sum[1][i] += r[i];
            }
        }
        let wet = self.wet.to(wet, n);
        for i in 0..n {
            b.left[i] = mix(b.left[i], sum[0][i], wet.at(i));
            b.right[i] = mix(b.right[i], sum[1][i], wet.at(i));
        }
    }

    fn reset(&mut self) {
        self.mouth.iter_mut().for_each(Svf::reset);
        self.env = 0.0;
    }

    fn tail(&self) -> usize {
        9600
    }
}

pub const RESONATOR_PARAMS: [Desc; 7] = [
    desc("Note", 24.0, 84.0, 48.0),
    desc("Chord", 0.0, 7.0, 2.0),
    desc("Decay", 0.05, 10.0, 1.5),
    desc("Damping", 0.0, 1.0, 0.3),
    desc("Width", 0.0, 1.0, 0.6),
    desc("Mix", 0.0, 1.0, 0.5),
    desc("Output", -24.0, 24.0, 0.0),
];

/// The lowest string: an octave under the lowest root.
const LOWEST: f32 = 12.0;

/// One string: a delay as long as its wave, a little darker every time round.
#[derive(Debug)]
struct Wire {
    line: Ring,
    far: Glide,
    low: f32,
}

/// Four strings tuned to a chord that ring along with whatever is played at them.
#[derive(Debug)]
pub struct Resonator {
    rate: f32,
    p: [f32; 7],
    wires: [Wire; 4],
    direct: Pole,
    wet: Glide,
    out: Glide,
}

impl Resonator {
    pub fn new(rate: f32) -> Self {
        let longest = (rate / key_to_hz(LOWEST)) as usize + 8;
        let mut r = Self {
            rate,
            p: RESONATOR_PARAMS.map(|d| d.default),
            wires: std::array::from_fn(|_| Wire { line: Ring::new(longest), far: Glide::default(), low: 0.0 }),
            direct: Pole::default(),
            wet: Glide::default(),
            out: Glide::default(),
        };
        r.direct.set(25.0, rate);
        r
    }
}

impl Effect for Resonator {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &RESONATOR_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [note, chord, decay, damping, width, wet, out] = self.p;
        let n = b.left.len();
        let mut x = [0.0; MOST];
        for i in 0..n {
            x[i] = self.direct.high([0.5 * (b.left[i] + b.right[i]), 0.0])[0];
        }
        let mut sum = [[0.0; MOST]; 2];
        let pole = damping * 0.7;
        // The pole holds the sound back a little too: that comes off the delay, or the string would be flat.
        let late = pole / (1.0 - pole);
        for (k, (wire, over)) in self.wires.iter_mut().zip(CHORD[chord.round() as usize]).enumerate() {
            let period = self.rate / key_to_hz(note.round() + over);
            let gain = 10f32.powf(-3.0 * period / (decay * self.rate));
            let far = wire.far.to((period - late).max(4.0), n);
            let lean = width * [-0.6, 0.6, -1.0, 1.0][k];
            let level = 0.9 * (1.0 - gain * gain).powf(0.35);
            let (gl, gr) = (level * (1.0 - lean).min(1.0), level * (1.0 + lean).min(1.0));
            let mut from = 0;
            while from < n {
                // No more than the string is long at a time.
                let most = (far.at(from).min(far.at(n - 1)) as usize).saturating_sub(3).max(1);
                let to = (from + most).min(n);
                let mut y = [0.0; MOST];
                let y = &mut y[..to - from];
                wire.line.sweep(far.after(from), y);
                for (i, y) in y.iter_mut().enumerate() {
                    wire.low = *y + (wire.low - *y) * pole;
                    *y = wire.low * gain + x[from + i];
                    sum[0][from + i] += wire.low * gl;
                    sum[1][from + i] += wire.low * gr;
                }
                wire.line.put(y);
                from = to;
            }
        }
        let (wet, out) = (self.wet.to(wet, n), self.out.to(db_to_gain(out), n));
        for i in 0..n {
            b.left[i] = mix(b.left[i], sum[0][i] * out.at(i), wet.at(i));
            b.right[i] = mix(b.right[i], sum[1][i] * out.at(i), wet.at(i));
        }
    }

    fn reset(&mut self) {
        for w in &mut self.wires {
            w.line.clear();
            w.low = 0.0;
        }
        self.direct.clear();
    }

    fn tail(&self) -> usize {
        (self.p[2] * self.rate) as usize + 4800
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::EffectKind;
    use crate::fx::testkit::*;

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_filter_sounds_as_it_is_drawn() {
        for (mode, name) in FILTER_MODES.iter().enumerate() {
            for slope in [0.0, 1.0] {
                let p = [mode as f32, 1000.0, 0.5, 0.0, 0.0, 1.0, slope];
                let knobs: Vec<_> = p.iter().copied().enumerate().collect();
                let freqs = [250.0, 1000.0, 3000.0];
                let mut drawn = [0.0; 3];
                filter_curve(&p, &freqs, &mut drawn);
                for (hz, want) in freqs.into_iter().zip(drawn) {
                    let mut fx = made(EffectKind::Filter, &knobs);
                    let got =
                        20.0 * (level_at(&through(fx.as_mut(), &sine(hz, 0.25, 9600)).0[4800..], hz) / 0.25).log10();
                    assert!((got - want).abs() < 0.5, "{} {slope} at {hz}: {got} drawn {want}", name);
                }
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_louder_sound_opens_a_following_filter() {
        let loss = |amp: f32| {
            let mut fx = made(EffectKind::Filter, &[(1, 300.0), (8, 5.0)]);
            level_at(&through(fx.as_mut(), &sine(2000.0, amp, 9600)).0[4800..], 2000.0) / amp
        };
        assert!(loss(0.9) > 0.7 && loss(0.01) < 0.05, "{} {}", loss(0.9), loss(0.01));
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn each_vowel_lifts_its_own_resonances() {
        let level = |vowel: f32, hz: f32| {
            let mut fx = made(EffectKind::Vowel, &[(0, vowel)]);
            level_at(&through(fx.as_mut(), &sine(hz, 0.25, 9600)).0[4800..], hz)
        };
        assert!(level(0.0, 700.0) > 2.0 * level(0.5, 700.0), "A opens where I is shut");
        assert!(level(0.5, 2050.0) > 2.0 * level(0.75, 2050.0), "I is bright where O is not");
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn the_strings_ring_in_tune_for_their_decay() {
        let mut fx = made(EffectKind::Resonator, &[(0, 57.0), (1, 0.0), (2, 1.0), (4, 0.0), (5, 1.0)]);
        let out = through(fx.as_mut(), &impulse(72_000)).0;
        // A3's string, not one 15 cents either side of it.
        let tail = &out[4800..52_800];
        let at = |hz: f32| level_at(tail, hz);
        assert!(at(220.0) > 2.0 * at(221.9) && at(220.0) > 2.0 * at(218.1), "{} {}", at(220.0), at(221.9));
        let part = |s: usize| level_at(&out[s..s + 4800], 220.0);
        let fell = 20.0 * (part(4800 + 38_400) / part(4800)).log10();
        assert!((fell + 48.0).abs() < 6.0, "0.8 of its decay on it is 48 dB down: {fell}");
    }
}
