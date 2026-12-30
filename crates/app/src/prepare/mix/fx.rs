//! The mix's effects run offline on a lane or the master: small ones of the DJ moves, and every effect of the
//! decks' units through a rack of the engine's own, its knobs and band sends moved as the clip's lines say.

use djsugar_engine::Rack;
use djsugar_engine::dsp::{Biquad, SweepFilter};

use super::{Effect, EffectClip, value_at};

const UNIT: &str = "[EffectRack1_EffectUnit1]";
const SLOT: &str = "[EffectRack1_EffectUnit1_Effect1]";
const BANDS: [&str; 3] = ["band_low", "band_mid", "band_high"];

/// Beats an echo or brake rings on after its clip ends.
pub const TAIL_BEATS: f64 = 8.0;
/// Longest echo or roll, in seconds.
const MEMORY_SECONDS: f64 = 4.0;

impl std::fmt::Debug for Fx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fx").field("clip", &self.clip).field("run", &self.run).finish_non_exhaustive()
    }
}

pub struct Fx {
    clip: EffectClip,
    rate: f64,
    delay: Vec<[f32; 2]>,
    at: usize,
    /// Frames since the clip began.
    run: usize,
    filter: SweepFilter,
    noise: Biquad,
    seed: u32,
    /// Brake: where it reads, back in its memory.
    read: f64,
    gate: f32,
    /// A unit effect's rack, made when it first sounds.
    rack: Option<Box<Rack>>,
}

impl Fx {
    pub fn new(clip: EffectClip, rate: u32, seed: u64) -> Self {
        let rate = f64::from(rate);
        Fx {
            clip,
            rate,
            delay: vec![[0.0; 2]; (MEMORY_SECONDS * rate) as usize],
            at: 0,
            run: 0,
            filter: SweepFilter::new(rate),
            noise: Biquad::highpass(rate, 200.0, 0.7),
            seed: (seed as u32) | 1,
            read: 0.0,
            gate: 1.0,
            rack: None,
        }
    }

    pub fn clip(&self) -> &EffectClip {
        &self.clip
    }

    /// Plays `buf` through the unit, its knobs set as the clip's lines are at `bar`.
    fn unit(&mut self, n: u8, buf: &mut [[f32; 2]], bar: f64, bpm: f64) {
        let rate = self.rate;
        let rack = self.rack.get_or_insert_with(|| {
            let r = Box::new(Rack::new(rate));
            r.set(SLOT, "loaded_effect", f64::from(n) + 1.0);
            r.set(UNIT, "group_[Master]_enable", 1.0);
            r
        });
        let c = &self.clip;
        let inside = bar < c.bars;
        rack.set(SLOT, "enabled", if inside { 1.0 } else { 0.0 });
        rack.set(SLOT, "meta", f64::from(value_at(&c.amount, bar, 0.5).clamp(0.0, 1.0)));
        rack.set(SLOT, "beats", f64::from(c.beats).clamp(0.0, 4.0));
        for (k, p) in c.params.iter().enumerate().filter(|(_, p)| !p.is_empty()) {
            rack.set(SLOT, &format!("parameter{}", k + 1), f64::from(value_at(p, bar, 0.5).clamp(0.0, 1.0)));
        }
        for (b, p) in BANDS.iter().zip(&c.bands) {
            rack.set(UNIT, b, f64::from(value_at(p, bar, 1.0).clamp(0.0, 1.0)));
        }
        rack.process(buf, 60.0 / bpm);
        self.run += buf.len();
    }

    /// Works on `buf`, which starts `bar` bars into the clip and lasts `bars`, at `bpm`.
    pub fn process(&mut self, buf: &mut [[f32; 2]], bar: f64, bars: f64, bpm: f64) {
        // A tempo read from a broken file can be no number at all; the beat length must still be one.
        let bpm = if bpm.is_finite() && bpm > 0.0 { bpm } else { 120.0 };
        if let Effect::Unit(n) = self.clip.effect {
            return self.unit(n, buf, bar, bpm);
        }
        let len = self.delay.len();
        let beat = (60.0 / bpm * self.rate * f64::from(self.clip.beats)).clamp(16.0, len as f64 - 1.0) as usize;
        let inside = bar < self.clip.bars;
        let n = buf.len().max(1) as f64;
        for (i, x) in buf.iter_mut().enumerate() {
            let b = bar + bars * i as f64 / n;
            let amount = if b < self.clip.bars { value_at(&self.clip.amount, b, 1.0).clamp(0.0, 1.0) } else { 0.0 };
            let fb = self.clip.feedback.clamp(0.0, 0.95);
            *x = match self.clip.effect {
                Effect::Echo => {
                    let d = self.delay[(self.at + len - beat) % len];
                    self.delay[self.at] = [x[0] * amount + d[0] * fb, x[1] * amount + d[1] * fb];
                    [x[0] + d[0], x[1] + d[1]]
                }
                Effect::EchoOut => {
                    let d = self.delay[(self.at + len - beat) % len];
                    let feed = if self.run < beat { 1.0 } else { 0.0 };
                    self.delay[self.at] = [x[0] * feed + d[0] * fb, x[1] * feed + d[1] * fb];
                    let dry = if inside { 1.0 - amount } else { 0.0 };
                    [x[0] * dry + d[0], x[1] * dry + d[1]]
                }
                Effect::Filter => {
                    self.filter.set(if inside { f64::from(amount) } else { 0.5 });
                    self.filter.process(*x)
                }
                Effect::Noise => {
                    self.seed ^= self.seed << 13;
                    self.seed ^= self.seed >> 17;
                    self.seed ^= self.seed << 5;
                    let w = self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
                    if self.run % 64 == 0 {
                        self.noise.set_highpass(self.rate, 200.0 * 40f64.powf(f64::from(amount)), 0.7);
                    }
                    let y = self.noise.process([w, w])[0] * amount * 0.25;
                    [x[0] + y, x[1] + y]
                }
                Effect::Roll => {
                    let slice = (beat >> (amount * 3.0).round() as u32).max(16);
                    if self.run < beat {
                        self.delay[self.run] = *x;
                    }
                    if inside && amount > 0.0 && self.run >= slice { self.delay[self.run % slice] } else { *x }
                }
                Effect::Brake => {
                    self.delay[self.at] = *x;
                    let total = (self.clip.bars * 4.0 * 60.0 / bpm * self.rate).max(1.0);
                    let speed =
                        (1.0 - self.run as f64 / total).max(0.0) * f64::from(amount) + (1.0 - f64::from(amount));
                    self.read += 1.0 - speed;
                    let back = self.read.min(len as f64 - 2.0);
                    let pos = (self.at as f64 - back).rem_euclid(len as f64);
                    let (k, f) = (pos.floor() as usize, (pos - pos.floor()) as f32);
                    let (a, c) = (self.delay[k % len], self.delay[(k + 1) % len]);
                    let y = [a[0] + (c[0] - a[0]) * f, a[1] + (c[1] - a[1]) * f];
                    if inside { [y[0] * speed as f32, y[1] * speed as f32] } else { *x }
                }
                Effect::Gate => {
                    let off = inside && (self.run % beat) >= beat / 2;
                    let want = if off { 1.0 - amount } else { 1.0 };
                    // About 2 ms to move, so the cut does not click.
                    self.gate += (want - self.gate) * (1.0 - (-1.0 / (0.002 * self.rate)).exp() as f32);
                    [x[0] * self.gate, x[1] * self.gate]
                }
                Effect::Unit(_) => *x,
            };
            self.at = (self.at + 1) % len;
            self.run += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tempo_that_is_no_number_does_not_stop_the_mix() {
        let clip = EffectClip::new(Effect::Echo, 0.0, 4.0);
        let mut fx = Fx::new(clip, 48_000, 1);
        let mut buf = vec![[0.5f32; 2]; 512];
        for bpm in [f64::NAN, f64::INFINITY, 0.0, -10.0] {
            fx.process(&mut buf, 0.0, 0.01, bpm);
        }
        assert!(buf.iter().all(|x| x[0].is_finite() && x[1].is_finite()));
    }
}
