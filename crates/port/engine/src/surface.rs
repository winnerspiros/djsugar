//! A record's own sound, off unless asked for: surface hiss and crackle cut into the groove, so they follow the
//! record's speed and a scratch plays the same pops back and forth, and the platter's rumble while it turns.
//! Levels sit near a clean pressing's: hiss about 60 dB under full level, the odd pop 30 dB under, rumble 70.

use std::sync::atomic::{AtomicBool, Ordering};

static ON: AtomicBool = AtomicBool::new(false);

/// Turns the record's sound on or off on every deck; each fades in or out over 0.2 s.
pub fn set_vinyl_sound(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

pub(crate) fn vinyl_sound() -> bool {
    ON.load(Ordering::Relaxed)
}

const FADE: f32 = 0.2;
const HISS: f32 = 0.001;
const POP: f32 = 0.03;
/// Pops a second of groove at normal speed.
const POPS: f64 = 2.5;
/// Source frames a pop rings over.
const POP_FRAMES: isize = 12;
const RUMBLE: f32 = 0.0003;
/// The platter's turn at 33 1/3, and the motor's hum under it, in Hz.
const TURN_HZ: f64 = 0.555;
const RUMBLE_HZ: f64 = 18.0;

/// A number for groove frame `i` and stream `k`, the same each time the needle passes.
fn hash(i: i64, k: u64) -> u32 {
    let mut x = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ k.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 31;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    (x >> 32) as u32
}

fn unit(h: u32) -> f32 {
    h as f32 / u32::MAX as f32 * 2.0 - 1.0
}

/// One deck's record sound.
#[derive(Clone, Debug, Default)]
pub struct Surface {
    gain: f32,
    /// The rumble's phase, the hiss's high pass and the output's DC block.
    phase: f64,
    hiss: [f32; 2],
    dc: [[f32; 2]; 2],
}

impl Surface {
    /// Whether there is anything to add, with the sound `on` or not.
    pub fn sounding(&self, on: bool) -> bool {
        self.gain > 0.0 || on
    }

    /// The sound, `on` or fading out, at source position `pos` (frames at `src_rate`) moving at `speed` times
    /// normal, `turning` when the platter's motor runs, for one frame at `rate` Hz.
    pub fn frame(&mut self, on: bool, pos: f64, speed: f64, turning: bool, src_rate: f64, rate: f64) -> [f32; 2] {
        let step = 1.0 / (FADE * rate as f32);
        self.gain = if on { (self.gain + step).min(1.0) } else { (self.gain - step).max(0.0) };
        if self.gain == 0.0 {
            *self = Self::default();
            return [0.0; 2];
        }
        let i = pos.floor() as i64;
        let t = (pos - i as f64) as f32;
        // The stylus reads the groove's velocity: still is silent, and each noise's pitch follows the record's.
        let level = speed.abs().min(4.0) as f32;
        let mut out = [0.0f32; 2];
        for (c, o) in out.iter_mut().enumerate() {
            let k = c as u64;
            let white = unit(hash(i, k)) + (unit(hash(i + 1, k)) - unit(hash(i, k))) * t;
            // Hiss sits high: a first difference tilts it up 6 dB an octave.
            *o += (white - self.hiss[c]) * HISS * level;
            self.hiss[c] = white;
        }
        let chance = (POPS / src_rate * u32::MAX as f64) as u32;
        for back in 0..POP_FRAMES {
            let at = i - back as i64;
            if hash(at, 7) < chance {
                // A dust grain: one sharp edge ringing down, one side louder, its size its own.
                let age = back as f32 + t;
                let size = POP * (0.3 + 0.7 * (hash(at, 8) as f32 / u32::MAX as f32));
                let ring = (-age / 3.0).exp() * (age * 1.9).cos();
                let side = hash(at, 9) as f32 / u32::MAX as f32;
                out[0] += ring * size * level * (0.6 + 0.4 * side);
                out[1] += ring * size * level * (1.0 - 0.4 * side);
            }
        }
        if turning {
            self.phase = (self.phase + RUMBLE_HZ / rate).fract();
            let turn = (std::f64::consts::TAU * self.phase * TURN_HZ / RUMBLE_HZ).sin() * 0.3 + 1.0;
            let hum = ((std::f64::consts::TAU * self.phase).sin() * turn) as f32 * RUMBLE;
            out[0] += hum;
            out[1] += hum;
        }
        // Held still, the groove under the stylus is a step, not a sound: block what it leaves.
        for (c, o) in out.iter_mut().enumerate() {
            let [x, y] = &mut self.dc[c];
            let next = *o - *x + 0.999 * *y;
            (*x, *y) = (*o, next);
            *o = next * self.gain;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(x: &[[f32; 2]]) -> f32 {
        (x.iter().map(|f| f[0] * f[0]).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound, interpreted")]
    fn a_record_is_quiet_unless_asked_and_its_pops_come_back_when_scratched_back() {
        let mut s = Surface::default();
        assert!(!s.sounding(false) && !vinyl_sound());
        let play = |s: &mut Surface, on: bool, from: f64, speed: f64| -> Vec<[f32; 2]> {
            (0..192_000).map(|n| s.frame(on, from + n as f64 * speed, speed, true, 48_000.0, 48_000.0)).collect()
        };
        assert_eq!(rms(&play(&mut s, false, 0.0, 1.0)), 0.0);
        let a = play(&mut s, true, 0.0, 1.0);
        let level = rms(&a[24_000..]);
        assert!(level > 1e-4 && level < 0.01, "{level}");
        let peak = a.iter().fold(0.0f32, |m, f| m.max(f[0].abs()));
        assert!(peak > 0.005 && peak < 0.06, "{peak}");
        // Held: only the rumble.
        let held = play(&mut s, true, 1000.0, 0.0);
        assert!(rms(&held[24_000..]) < RUMBLE, "{}", rms(&held[24_000..]));
        // Scratched back over the same seconds, the same pops: each loud frame forwards has one backwards.
        let back = play(&mut s, true, 192_000.0, -1.0);
        let pops = |x: &[[f32; 2]]| -> Vec<usize> { (0..x.len()).filter(|&i| x[i][0].abs() > POP * 0.15).collect() };
        let (ahead, behind) = (pops(&a[24_000..]), pops(&back));
        assert!(!ahead.is_empty());
        assert!(ahead.iter().all(|&i| behind.iter().any(|&j| (168_000 - j as i64 - i as i64).abs() < 16)));
        let gone = play(&mut s, false, 0.0, 1.0);
        assert_eq!(rms(&gone[24_000..]), 0.0);
    }
}
