//! Effects that follow the level: compressor, limiter, ducker, gate and transient shaper.

use super::{Block, Effect, store};
use crate::dsp::{DelayLine, coef, db_to_gain, gain_to_db};
use crate::param::{Desc, desc};

pub const COMP_PARAMS: [Desc; 7] = [
    desc("Threshold", -60.0, 0.0, -18.0),
    desc("Ratio", 1.0, 20.0, 4.0),
    desc("Attack", 0.05, 200.0, 10.0),
    desc("Release", 5.0, 2000.0, 120.0),
    desc("Makeup", 0.0, 24.0, 0.0),
    desc("Knee", 0.0, 24.0, 6.0),
    desc("Mix", 0.0, 1.0, 1.0),
];

/// The gain a compressor curve gives a level (both dB), with a soft knee.
fn curve(level: f32, threshold: f32, ratio: f32, knee: f32) -> f32 {
    let over = level - threshold;
    if 2.0 * over < -knee {
        0.0
    } else if 2.0 * over.abs() <= knee && knee > 0.0 {
        (1.0 / ratio - 1.0) * (over + knee / 2.0).powi(2) / (2.0 * knee)
    } else {
        over * (1.0 / ratio - 1.0)
    }
}

/// The level in dB out of the compressor with knobs `p` (of [`COMP_PARAMS`]) for a steady level in.
pub fn comp_out(p: &[f32], level: f32) -> f32 {
    let at = |i: usize| p.get(i).copied().unwrap_or(COMP_PARAMS[i].default);
    let (threshold, ratio, makeup, knee) = (at(0), at(1).max(1.0), at(4), at(5));
    level + curve(level, threshold, ratio, knee) + makeup
}

/// A feed-forward compressor; with a sidechain it listens to the key instead of its own input.
#[derive(Debug)]
pub struct Compressor {
    rate: f32,
    p: [f32; 7],
    env: f32,
}

impl Compressor {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: COMP_PARAMS.map(|d| d.default), env: 0.0 }
    }
}

impl Effect for Compressor {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &COMP_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [threshold, ratio, attack, release, makeup, knee, mix] = self.p;
        let (a, r) = (coef(attack, self.rate), coef(release, self.rate));
        let makeup = db_to_gain(makeup);
        for i in 0..b.left.len() {
            let (kl, kr) = b.key.map_or((b.left[i], b.right[i]), |(l, r)| (l[i], r[i]));
            let level = kl.abs().max(kr.abs());
            let k = if level > self.env { a } else { r };
            self.env = level + (self.env - level) * k;
            let g = db_to_gain(curve(gain_to_db(self.env), threshold, ratio, knee)) * makeup;
            let w = 1.0 - mix + mix * g;
            b.left[i] *= w;
            b.right[i] *= w;
        }
    }

    fn reset(&mut self) {
        self.env = 0.0;
    }
}

pub const LIMIT_PARAMS: [Desc; 3] =
    [desc("Ceiling", -24.0, 0.0, -0.3), desc("Release", 1.0, 1000.0, 80.0), desc("Gain", 0.0, 24.0, 0.0)];

/// A look-ahead brickwall limiter: gain falls over the look-ahead before a peak arrives, so nothing passes the ceiling.
#[derive(Debug)]
pub struct Limiter {
    rate: f32,
    p: [f32; 3],
    line: DelayLine,
    ahead: usize,
    gain: f32,
    step: f32,
    left: usize,
    floor: f32,
    hold: usize,
}

impl Limiter {
    pub fn new(rate: f32) -> Self {
        let ahead = (rate * 0.0015) as usize;
        Self {
            rate,
            p: LIMIT_PARAMS.map(|d| d.default),
            line: DelayLine::new(ahead + 2),
            ahead,
            gain: 1.0,
            step: 0.0,
            left: 0,
            floor: 1.0,
            hold: 0,
        }
    }
}

impl Effect for Limiter {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &LIMIT_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let ceiling = db_to_gain(self.p[0]);
        let drive = db_to_gain(self.p[2]);
        let rel = coef(self.p[1], self.rate);
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let (x, y) = (*l * drive, *r * drive);
            let peak = x.abs().max(y.abs());
            let need = if peak > ceiling { ceiling / peak } else { 1.0 };
            // Plan a ramp that reaches the new floor when this sample leaves the line.
            if need < self.floor.min(self.gain) {
                self.floor = need;
                self.left = self.ahead.max(1);
                self.step = (need - self.gain) / self.left as f32;
            }
            if need < 1.0 && need <= self.floor * 1.05 {
                self.hold = 2 * self.ahead;
            }
            if self.left > 0 {
                self.gain += self.step;
                self.left -= 1;
                if self.left == 0 {
                    self.gain = self.floor;
                }
            } else if self.hold > 0 {
                self.hold -= 1;
            } else {
                self.gain = 1.0 + (self.gain - 1.0) * rel;
                self.floor = self.gain;
            }
            self.line.write(x, y);
            let g = self.gain.min(1.0);
            *l = (self.line.read(0, self.ahead as f32) * g).clamp(-ceiling, ceiling);
            *r = (self.line.read(1, self.ahead as f32) * g).clamp(-ceiling, ceiling);
        }
    }

    fn reset(&mut self) {
        self.line.clear();
        self.gain = 1.0;
        self.floor = 1.0;
        self.left = 0;
        self.hold = 0;
    }
}

pub const DUCK_PARAMS: [Desc; 4] = [
    desc("Depth", 0.0, 60.0, 12.0),
    desc("Attack", 0.1, 100.0, 2.0),
    desc("Release", 10.0, 1000.0, 180.0),
    desc("Threshold", -60.0, 0.0, -30.0),
];

/// Sidechain pumping: the key's hits push the level down by Depth; with no key it pumps on every beat.
#[derive(Debug)]
pub struct Duck {
    rate: f32,
    p: [f32; 4],
    env: f32,
}

impl Duck {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: DUCK_PARAMS.map(|d| d.default), env: 0.0 }
    }
}

impl Effect for Duck {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &DUCK_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [depth, attack, release, threshold] = self.p;
        let (a, r) = (coef(attack, self.rate), coef(release, self.rate));
        let floor = db_to_gain(threshold);
        let beat_frames = if b.transport.bpm > 0.0 { self.rate as f64 * 60.0 / b.transport.bpm } else { 0.0 };
        for i in 0..b.left.len() {
            let hit = match b.key {
                Some((l, rr)) => f32::from(l[i].abs().max(rr[i].abs()) > floor),
                None if b.transport.playing && beat_frames > 0.0 => {
                    let at = (b.transport.beat.fract() * beat_frames) as usize + i;
                    f32::from((at as f64 % beat_frames) < f64::from(attack) * 0.001 * f64::from(self.rate))
                }
                None => 0.0,
            };
            let k = if hit > self.env { a } else { r };
            self.env = hit + (self.env - hit) * k;
            let g = db_to_gain(-depth * self.env);
            b.left[i] *= g;
            b.right[i] *= g;
        }
    }

    fn reset(&mut self) {
        self.env = 0.0;
    }
}

pub const GATE_PARAMS: [Desc; 5] = [
    desc("Threshold", -80.0, 0.0, -40.0),
    desc("Attack", 0.05, 50.0, 0.5),
    desc("Hold", 0.0, 500.0, 20.0),
    desc("Release", 5.0, 2000.0, 100.0),
    desc("Floor", -80.0, 0.0, -80.0),
];

/// Lets sound through only while it is over the threshold: opened at once, held, then closed slowly.
#[derive(Debug)]
pub struct Gate {
    rate: f32,
    p: [f32; 5],
    gain: f32,
    /// Samples left open after the level fell under.
    held: f32,
}

impl Gate {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: GATE_PARAMS.map(|d| d.default), gain: 0.0, held: 0.0 }
    }
}

impl Effect for Gate {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &GATE_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [threshold, attack, hold, release, floor] = self.p;
        let (open, a, r) = (db_to_gain(threshold), coef(attack, self.rate), coef(release, self.rate));
        let floor = db_to_gain(floor);
        for i in 0..b.left.len() {
            let (kl, kr) = b.key.map_or((b.left[i], b.right[i]), |(l, r)| (l[i], r[i]));
            if kl.abs().max(kr.abs()) >= open {
                self.held = hold * 0.001 * self.rate;
            } else {
                self.held -= 1.0;
            }
            let (to, k) = if self.held > 0.0 { (1.0, a) } else { (0.0, r) };
            self.gain = to + (self.gain - to) * k;
            let g = floor + (1.0 - floor) * self.gain;
            b.left[i] *= g;
            b.right[i] *= g;
        }
    }

    fn reset(&mut self) {
        (self.gain, self.held) = (0.0, 0.0);
    }
}

pub const TRANSIENT_PARAMS: [Desc; 4] = [
    desc("Attack", -1.0, 1.0, 0.0),
    desc("Sustain", -1.0, 1.0, 0.0),
    desc("Speed", 1.0, 50.0, 10.0),
    desc("Output", -24.0, 12.0, 0.0),
];

/// Boosts or tames hits and tails from the gap between a fast and a slow envelope; level-independent.
#[derive(Debug)]
pub struct Transient {
    rate: f32,
    p: [f32; 4],
    fast: f32,
    slow: f32,
}

impl Transient {
    pub fn new(rate: f32) -> Self {
        Self { rate, p: TRANSIENT_PARAMS.map(|d| d.default), fast: 0.0, slow: 0.0 }
    }
}

impl Effect for Transient {
    fn set(&mut self, i: usize, v: f32) {
        store(&mut self.p, &TRANSIENT_PARAMS, i, v);
    }

    fn process(&mut self, b: Block<'_>) {
        let [attack, sustain, speed, out] = self.p;
        let (kf, ks) = (coef(speed * 0.1, self.rate), coef(speed * 10.0, self.rate));
        let out = db_to_gain(out);
        for (l, r) in b.left.iter_mut().zip(b.right.iter_mut()) {
            let x = l.abs().max(r.abs());
            self.fast = x + (self.fast - x) * kf;
            self.slow = x + (self.slow - x) * ks;
            // Over 0 while a hit rises, under 0 while it falls away.
            let d = (gain_to_db(self.fast) - gain_to_db(self.slow)).clamp(-24.0, 24.0);
            let db = if d > 0.0 { attack * d } else { -sustain * d };
            let g = db_to_gain(db.clamp(-24.0, 12.0)) * out;
            *l *= g;
            *r *= g;
        }
    }

    fn reset(&mut self) {
        (self.fast, self.slow) = (0.0, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::testkit::*;
    use crate::fx::{EffectKind, EffectSpec};

    #[test]
    fn the_transient_shaper_lifts_the_hit_not_the_tail() {
        let mut fx = EffectSpec::new(EffectKind::Transient).build(RATE).unwrap();
        fx.set(0, 1.0);
        let mut l: Vec<f32> = (0..48_000).map(|i| if i >= 4800 { 0.3 } else { 0.0 }).collect();
        let mut r = l.clone();
        run(fx.as_mut(), &mut l, &mut r, None);
        assert!(peak(&l[4800..5200]) > 0.45 && (l[47_999] - 0.3).abs() < 0.03);
    }

    #[test]
    fn the_limiter_holds_its_ceiling() {
        let mut lim = Limiter::new(RATE);
        lim.set(0, -6.0);
        let (mut l, mut r) = (sine(100.0, 2.0, 48_000), sine(100.0, 2.0, 48_000));
        run(&mut lim, &mut l, &mut r, None);
        assert!(peak(&l) <= db_to_gain(-6.0) + 1e-6);
        assert!(peak(&l[24_000..]) > db_to_gain(-6.5));
    }

    #[test]
    fn the_compressor_follows_its_ratio() {
        let mut c = Compressor::new(RATE);
        c.set(0, -20.0);
        c.set(1, 4.0);
        c.set(5, 0.0);
        let (mut l, mut r) = (sine(1000.0, 1.0, 48_000), sine(1000.0, 1.0, 48_000));
        run(&mut c, &mut l, &mut r, None);
        // 20 dB over at 4:1 leaves 5 dB over, -15 dBFS peaks.
        let got = gain_to_db(peak(&l[40_000..]));
        assert!((got + 15.0).abs() < 1.0, "{got}");
    }

    #[test]
    fn a_keyed_duck_dips_on_the_key_only() {
        let mut d = Duck::new(RATE);
        let mut key = vec![0.0; 48_000];
        key[24_000..24_100].fill(1.0);
        let (mut l, mut r) = (vec![0.5; 48_000], vec![0.5; 48_000]);
        run(&mut d, &mut l, &mut r, Some((&key, &key)));
        assert!((l[20_000] - 0.5).abs() < 1e-3);
        assert!(l[24_200] < 0.3, "{}", l[24_200]);
    }

    #[test]
    fn the_gate_shuts_quiet_sound_and_opens_on_loud() {
        let mut g = Gate::new(RATE);
        let mut l: Vec<f32> = sine(440.0, 0.001, 48_000);
        l[24_000..].copy_from_slice(&sine(440.0, 0.5, 24_000));
        let mut r = l.clone();
        run(&mut g, &mut l, &mut r, None);
        assert!(peak(&l[12_000..24_000]) < 1e-5, "under the threshold it is shut");
        assert!(peak(&l[30_000..]) > 0.45, "over it, open");
    }

    #[test]
    fn the_drawn_compressor_curve_matches_its_knobs() {
        let c = COMP_PARAMS.map(|d| d.default);
        assert_eq!(comp_out(&c, -40.0), -40.0, "under the knee nothing changes");
        assert!((comp_out(&c, 0.0) - (-18.0 + 18.0 / 4.0)).abs() < 1e-3, "above it the ratio holds");
    }
}
