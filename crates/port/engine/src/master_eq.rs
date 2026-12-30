//! The listener's equalizer on the main output: ten peaking bands, bass boost (low shelf, gentle saturation),
//! loudness (a maximizer driving up to [`LOUD_DRIVE_DB`] into a soft clipper, crushed at full, under the master
//! limiter's ceiling) and a virtualizer (mid/side widening, darkened crossfeed); settings glide, off costs nothing.

use std::f32::consts::PI;

use djsugar_control::{Behavior, ControlHandle, ControlRegistry};

/// The group the equalizer's controls are in, and their names.
pub const GROUP: &str = "[Master]";
pub const ON: &str = "eq_on";
pub const BAND_ITEMS: [&str; BANDS] = [
    "eq_band1",
    "eq_band2",
    "eq_band3",
    "eq_band4",
    "eq_band5",
    "eq_band6",
    "eq_band7",
    "eq_band8",
    "eq_band9",
    "eq_band10",
];
pub const PREAMP: &str = "eq_preamp";
pub const BASS: &str = "eq_bass";
pub const LOUDNESS: &str = "eq_loudness";
pub const VIRTUALIZER: &str = "eq_virtualizer";

/// Bands of the graphic equalizer.
pub const BANDS: usize = 10;
/// The bands' centres in Hz, an octave apart.
pub const FREQS: [f32; BANDS] = [31.0, 62.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
/// How far a band reaches either way, in dB.
pub const RANGE_DB: f32 = 12.0;
/// The preamp's reach in dB, down and up.
pub const PREAMP_DB: (f32, f32) = (-12.0, 6.0);
/// The bass boost's shelf at full, in dB.
const BASS_DB: f32 = 12.0;
/// Loudness at full: how hard the music is driven into the clipper, in dB, and the contour lifting its ends.
pub const LOUD_DRIVE_DB: f32 = 22.0;
const LOUD_LOW_DB: f32 = 6.0;
const LOUD_HIGH_DB: f32 = 4.0;
/// Where the loudness clipper flattens out: at the master limiter's ceiling, so the limiter is not left pumping.
const LOUD_CEIL: f32 = crate::engine::LIMIT_CEILING;
/// Coefficients are worked out again every this many frames as the settings glide.
const TICK: usize = 16;
/// How long a change takes to mostly arrive, in seconds.
const GLIDE: f32 = 0.03;
/// The crossfeed's delay at most, in frames: room for 0.3 ms at 192 kHz.
const DELAY: usize = 64;

/// The drive into the loudness clipper for the knob at `v` (0 to 1), in dB: slow at first, as the clipper bites
/// soonest, so each quarter of the knob adds about as much.
pub fn loud_drive_db(v: f32) -> f32 {
    LOUD_DRIVE_DB * v.clamp(0.0, 1.0).powi(2)
}

/// What the listener set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqSet {
    pub on: bool,
    /// Each band's gain in dB, within [`RANGE_DB`].
    pub bands: [f32; BANDS],
    pub preamp_db: f32,
    /// Bass boost, loudness and virtualizer, each 0 to 1.
    pub bass: f32,
    pub loudness: f32,
    pub virtualizer: f32,
}

impl Default for EqSet {
    fn default() -> Self {
        Self { on: false, bands: [0.0; BANDS], preamp_db: 0.0, bass: 0.0, loudness: 0.0, virtualizer: 0.0 }
    }
}

/// The controls the app sets the equalizer by.
#[derive(Debug)]
pub(crate) struct EqControls {
    on: ControlHandle,
    bands: [ControlHandle; BANDS],
    preamp: ControlHandle,
    bass: ControlHandle,
    loudness: ControlHandle,
    virtualizer: ControlHandle,
}

impl EqControls {
    pub(crate) fn new(reg: &ControlRegistry) -> Self {
        let db = f64::from(RANGE_DB);
        let unit = |item| reg.create(GROUP, item, 0.0, 0.0, 1.0, Behavior::Linear);
        Self {
            on: reg.toggle(GROUP, ON),
            bands: BAND_ITEMS.map(|item| reg.create(GROUP, item, 0.0, -db, db, Behavior::Free)),
            preamp: reg.create(GROUP, PREAMP, 0.0, f64::from(PREAMP_DB.0), f64::from(PREAMP_DB.1), Behavior::Free),
            bass: unit(BASS),
            loudness: unit(LOUDNESS),
            virtualizer: unit(VIRTUALIZER),
        }
    }

    /// The settings as the controls hold them now.
    pub(crate) fn read(&self) -> EqSet {
        EqSet {
            on: self.on.get_bool(),
            bands: std::array::from_fn(|i| self.bands[i].get() as f32),
            preamp_db: self.preamp.get() as f32,
            bass: self.bass.get() as f32,
            loudness: self.loudness.get() as f32,
            virtualizer: self.virtualizer.get() as f32,
        }
    }
}

/// A biquad in transposed direct form II, for two channels. With b equal to a it is exactly the identity.
#[derive(Clone, Copy, Debug, Default)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    s: [[f32; 2]; 2],
}

impl Biquad {
    fn set(&mut self, b: [f32; 3], a: [f32; 3]) {
        let n = 1.0 / a[0];
        self.b = b.map(|v| v * n);
        self.a = [a[1] * n, a[2] * n];
    }

    /// RBJ peaking filter.
    fn peak(&mut self, w0: f32, q: f32, db: f32) {
        let a = 10f32.powf(db / 40.0);
        let (sin, cos) = w0.sin_cos();
        let al = sin / (2.0 * q);
        self.set([1.0 + al * a, -2.0 * cos, 1.0 - al * a], [1.0 + al / a, -2.0 * cos, 1.0 - al / a]);
    }

    /// RBJ shelf, low or high, slope 1.
    fn shelf(&mut self, w0: f32, db: f32, low: bool) {
        let a = 10f32.powf(db / 40.0);
        let (sin, cos) = w0.sin_cos();
        let al = sin / 2.0 * 2f32.sqrt();
        let r = 2.0 * a.sqrt() * al;
        let c = if low { cos } else { -cos };
        let (p, m) = (a + 1.0, a - 1.0);
        let b = [a * (p - m * c + r), 2.0 * a * (m - p * c), a * (p - m * c - r)];
        let d = [p + m * c + r, -2.0 * (m + p * c), p + m * c - r];
        if low {
            self.set(b, d);
        } else {
            self.set([b[0], -b[1], b[2]], [d[0], -d[1], d[2]]);
        }
    }

    #[inline]
    fn run(&mut self, x: [f32; 2]) -> [f32; 2] {
        let mut y = [0.0; 2];
        for c in 0..2 {
            let v = self.b[0] * x[c] + self.s[c][0];
            self.s[c][0] = self.b[1] * x[c] - self.a[0] * v + self.s[c][1];
            self.s[c][1] = self.b[2] * x[c] - self.a[1] * v;
            y[c] = v;
        }
        y
    }
}

/// A setting on its way to where it was asked to be.
#[derive(Clone, Copy, Debug, Default)]
struct Glide {
    at: f32,
    to: f32,
}

impl Glide {
    fn step(&mut self, k: f32, near: f32) {
        self.at += (self.to - self.at) * k;
        if (self.to - self.at).abs() < near {
            self.at = self.to;
        }
    }
}

/// The equalizer as it runs, all of it on the stack: nothing is allocated once made.
#[derive(Clone, Debug)]
pub struct MasterEq {
    rate: f32,
    k: f32,
    bands: [Glide; BANDS],
    filters: [Biquad; BANDS],
    preamp: Glide,
    bass: Glide,
    bass_shelf: Biquad,
    /// The lows the warmth is made from, one pole per channel.
    bass_low: [f32; 2],
    bass_pole: f32,
    loudness: Glide,
    loud_low: Biquad,
    loud_high: Biquad,
    /// The drive into the clipper and how much of the clipped sound is heard, both linear and gliding each frame.
    loud_drive: f32,
    loud_drive_to: f32,
    loud_wet: f32,
    loud_wet_to: f32,
    frame_pole: f32,
    virt: Glide,
    delay: [[f32; 2]; DELAY],
    delay_at: usize,
    delay_len: usize,
    cross_low: [f32; 2],
    cross_pole: f32,
    count: usize,
    on: bool,
    /// Off and settled: the sound passes straight through.
    idle: bool,
}

impl MasterEq {
    pub fn new(sample_rate: f64) -> Self {
        let rate = sample_rate.max(8000.0) as f32;
        let pole = |hz: f32| 1.0 - (-2.0 * PI * hz / rate).exp();
        let delay_len = ((0.00027 * rate) as usize).clamp(1, DELAY - 1);
        Self {
            rate,
            k: 1.0 - (-(TICK as f32) / (GLIDE * rate)).exp(),
            bands: [Glide::default(); BANDS],
            filters: [Biquad::default(); BANDS],
            preamp: Glide::default(),
            bass: Glide::default(),
            bass_shelf: Biquad::default(),
            bass_low: [0.0; 2],
            bass_pole: pole(140.0),
            loudness: Glide::default(),
            loud_low: Biquad::default(),
            loud_high: Biquad::default(),
            loud_drive: 1.0,
            loud_drive_to: 1.0,
            loud_wet: 0.0,
            loud_wet_to: 0.0,
            frame_pole: 1.0 - (-1.0 / (GLIDE * rate)).exp(),
            virt: Glide::default(),
            delay: [[0.0; 2]; DELAY],
            delay_at: 0,
            delay_len,
            cross_low: [0.0; 2],
            cross_pole: pole(700.0),
            count: 0,
            on: false,
            idle: true,
        }
    }

    /// Takes the listener's settings; they glide there from where they are.
    pub fn set(&mut self, s: &EqSet) {
        let on = s.on;
        let pick = |v: f32, lo: f32, hi: f32| if on && v.is_finite() { v.clamp(lo, hi) } else { 0.0 };
        for (g, &db) in self.bands.iter_mut().zip(&s.bands) {
            g.to = pick(db, -RANGE_DB, RANGE_DB);
        }
        self.preamp.to = pick(s.preamp_db, PREAMP_DB.0, PREAMP_DB.1);
        self.bass.to = pick(s.bass, 0.0, 1.0);
        self.loudness.to = pick(s.loudness, 0.0, 1.0);
        self.virt.to = pick(s.virtualizer, 0.0, 1.0);
        self.on = on;
        if on {
            self.idle = false;
        }
    }

    /// Whether the sound passes untouched now.
    pub fn idle(&self) -> bool {
        self.idle
    }

    fn settled(&self) -> bool {
        let rest = |g: &Glide| g.at == 0.0 && g.to == 0.0;
        self.bands.iter().all(rest)
            && rest(&self.preamp)
            && rest(&self.bass)
            && rest(&self.loudness)
            && rest(&self.virt)
            && self.loud_wet == 0.0
    }

    /// The settings a step nearer, and the filters worked out for them.
    fn tick(&mut self) {
        let k = self.k;
        let w = |hz: f32, rate: f32| 2.0 * PI * hz.min(rate * 0.45) / rate;
        for i in 0..BANDS {
            let was = self.bands[i].at;
            self.bands[i].step(k, 1e-4);
            if self.bands[i].at != was || self.bands[i].at != 0.0 {
                self.filters[i].peak(w(FREQS[i], self.rate), 1.41, self.bands[i].at);
            }
        }
        self.preamp.step(k, 1e-4);
        self.bass.step(k, 1e-5);
        self.bass_shelf.shelf(w(90.0, self.rate), self.bass.at * BASS_DB, true);
        self.loudness.step(k, 1e-5);
        let a = self.loudness.at;
        self.loud_drive_to = 10f32.powf(loud_drive_db(a) / 20.0);
        self.loud_wet_to = (a * 20.0).min(1.0);
        self.loud_low.shelf(w(100.0, self.rate), a * LOUD_LOW_DB, true);
        self.loud_high.shelf(w(10000.0, self.rate), a * LOUD_HIGH_DB, false);
        self.virt.step(k, 1e-5);
        if !self.on && self.settled() {
            self.idle = true;
            self.clear();
        }
    }

    /// Back to new, its filters emptied, for the next time it is turned on.
    fn clear(&mut self) {
        *self = Self::new(f64::from(self.rate));
    }

    /// One frame through it.
    #[inline]
    pub fn process(&mut self, x: [f32; 2]) -> [f32; 2] {
        if self.idle {
            return x;
        }
        if self.count == 0 {
            // Counted first: a tick that stands it aside leaves it as new, counting from 0.
            self.count = TICK;
            self.tick();
            if self.idle {
                return x;
            }
        }
        self.count -= 1;
        let mut y = x;
        if self.preamp.at != 0.0 {
            let g = 10f32.powf(self.preamp.at / 20.0);
            y = y.map(|v| v * g);
        }
        for i in 0..BANDS {
            if self.bands[i].at != 0.0 {
                y = self.filters[i].run(y);
            }
        }
        let bass = self.bass.at;
        if bass != 0.0 {
            y = self.bass_shelf.run(y);
            // Warmth: the lows bent a little, their harmonics carrying the boost on small speakers.
            let drive = 1.0 + 3.0 * bass;
            for c in 0..2 {
                self.bass_low[c] += (y[c] - self.bass_low[c]) * self.bass_pole;
                let low = self.bass_low[c];
                y[c] += 0.35 * bass * ((low * drive).tanh() / drive - low);
            }
        }
        if self.loud_wet != 0.0 || self.loud_wet_to != 0.0 {
            // Driven into a soft clipper: louder at every turn, square and crushed at full. Both gains move a little
            // each frame, so turning it never clicks; fully back, it fades out to the sound untouched.
            let pole = self.frame_pole;
            self.loud_drive += (self.loud_drive_to - self.loud_drive) * pole;
            self.loud_wet += (self.loud_wet_to - self.loud_wet) * pole;
            if self.loud_wet_to == 0.0 && self.loud_wet < 1e-5 {
                (self.loud_wet, self.loud_drive) = (0.0, 1.0);
            } else {
                let z = self.loud_high.run(self.loud_low.run(y));
                let (g, wet) = (self.loud_drive, self.loud_wet);
                for c in 0..2 {
                    let hot = LOUD_CEIL * (z[c] * g / LOUD_CEIL).tanh();
                    y[c] += (hot - y[c]) * wet;
                }
            }
        }
        let v = self.virt.at;
        if v != 0.0 {
            let (mid, side) = ((y[0] + y[1]) * 0.5, (y[0] - y[1]) * 0.5 * (1.0 + 0.6 * v));
            let wide = [mid + side, mid - side];
            let back = (self.delay_at + DELAY - self.delay_len) % DELAY;
            let late = self.delay[back];
            self.delay[self.delay_at] = wide;
            self.delay_at = (self.delay_at + 1) % DELAY;
            let c = 0.3 * v;
            for ch in 0..2 {
                self.cross_low[ch] += (late[1 - ch] - self.cross_low[ch]) * self.cross_pole;
                y[ch] = (wide[ch] + c * self.cross_low[ch]) / (1.0 + c * 0.5);
            }
        }
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = 48_000.0;

    fn sine(hz: f32, amp: f32, n: usize) -> impl Iterator<Item = [f32; 2]> {
        (0..n).map(move |i| {
            let v = amp * (2.0 * PI * hz * i as f32 / SR as f32).sin();
            [v, v]
        })
    }

    fn on() -> EqSet {
        EqSet { on: true, ..EqSet::default() }
    }

    /// The level out of a steady sine after the settings have settled, in dB against the level in.
    fn gain_db(set: &EqSet, hz: f32) -> f32 {
        let mut eq = MasterEq::new(SR);
        eq.set(set);
        let n = SR as usize;
        let (mut out, mut inp) = (0.0f64, 0.0f64);
        for (i, x) in sine(hz, 0.1, n).enumerate() {
            let y = eq.process(x);
            if i > n / 2 {
                out += f64::from(y[0]).powi(2);
                inp += f64::from(x[0]).powi(2);
            }
        }
        (10.0 * (out / inp).log10()) as f32
    }

    /// A steady sine of `amp` through the equalizer at `rate`, once settled: the level of its own frequency and of
    /// its third harmonic, in dB against the sine in. `hz` should fit whole cycles in half a second.
    fn tone_db(set: &EqSet, hz: f32, amp: f32, rate: f64) -> (f32, f32) {
        let mut eq = MasterEq::new(rate);
        eq.set(set);
        let n = rate as usize;
        let at = |f: f64, i: usize| 2.0 * std::f64::consts::PI * f * i as f64 / rate;
        let (mut one, mut three) = ([0.0f64; 2], [0.0f64; 2]);
        for i in 0..n {
            let v = amp * (at(f64::from(hz), i) as f32).sin();
            let y = f64::from(eq.process([v, v])[0]);
            if i >= n / 2 {
                let (a, b) = (at(f64::from(hz), i), at(3.0 * f64::from(hz), i));
                one = [one[0] + y * a.cos(), one[1] + y * a.sin()];
                three = [three[0] + y * b.cos(), three[1] + y * b.sin()];
            }
        }
        let size = |p: [f64; 2]| 2.0 * p[0].hypot(p[1]) / (n - n / 2) as f64;
        let db = |v: f64| (20.0 * v.log10()) as f32;
        (db(size(one) / f64::from(amp)), db(size(three) / size(one)))
    }

    #[test]
    fn off_and_flat_pass_the_sound_bit_for_bit() {
        for set in [EqSet::default(), on()] {
            let mut eq = MasterEq::new(SR);
            eq.set(&set);
            for x in sine(440.0, 0.5, 4800) {
                assert_eq!(eq.process(x), x, "{set:?}");
            }
        }
        let mut eq = MasterEq::new(SR);
        eq.set(&EqSet::default());
        assert!(eq.idle(), "off costs nothing");
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn each_band_gives_its_gain_at_its_centre() {
        for (i, &hz) in FREQS.iter().enumerate() {
            for db in [-12.0, 6.0, 12.0] {
                let mut set = on();
                set.bands[i] = db;
                let got = gain_db(&set, hz);
                assert!((got - db).abs() < 0.5, "band {hz} Hz at {db} dB gave {got}");
            }
        }
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn everything_at_full_never_clips_after_the_limiter() {
        let mut set = on();
        set.bands = [RANGE_DB; BANDS];
        (set.preamp_db, set.bass, set.loudness, set.virtualizer) = (PREAMP_DB.1, 1.0, 1.0, 1.0);
        let mut eq = MasterEq::new(SR);
        eq.set(&set);
        let mut lim = crate::dsp::Limiter::new(SR, 0.944);
        let mut worst = 0.0f32;
        for x in sine(60.0, 0.9, SR as usize).chain(sine(3000.0, 0.9, SR as usize)) {
            let y = lim.process(eq.process(x));
            assert!(y.iter().all(|v| v.is_finite()));
            worst = worst.max(y[0].abs()).max(y[1].abs());
        }
        assert!(worst <= 1.0, "peaked at {worst}");
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn a_change_glides_without_a_click() {
        // A steady 1 kHz sine, the band under it thrown from 0 to +12 dB and back: no step from one sample to the
        // next is ever larger than the loudest sine's own steepest.
        let amp = 0.2;
        let mut eq = MasterEq::new(SR);
        eq.set(&on());
        let steep = 2.0 * PI * 1000.0 / SR as f32 * amp * 10f32.powf(12.0 / 20.0) * 1.05;
        let mut last = 0.0;
        for (i, x) in sine(1000.0, amp, SR as usize).enumerate() {
            if i % 4800 == 0 {
                let mut set = on();
                set.bands[5] = if (i / 4800) % 2 == 0 { 12.0 } else { 0.0 };
                set.bass = if (i / 4800) % 3 == 0 { 1.0 } else { 0.0 };
                set.virtualizer = 1.0 - set.bass;
                eq.set(&set);
            }
            let y = eq.process(x)[0];
            if i > 0 {
                assert!((y - last).abs() <= steep * 1.6, "a click at {i}: {last} to {y}");
            }
            last = y;
        }
        // Turned off, it fades back to the plain sound and stands aside.
        eq.set(&EqSet::default());
        for x in sine(1000.0, amp, SR as usize / 2) {
            eq.process(x);
        }
        assert!(eq.idle());
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn the_virtualizer_widens_the_sides_and_leaves_mono_whole() {
        let set = EqSet { virtualizer: 1.0, ..on() };
        let mut eq = MasterEq::new(SR);
        eq.set(&set);
        let (mut side_in, mut side_out) = (0.0f32, 0.0f32);
        for i in 0..SR as usize {
            let t = i as f32 / SR as f32;
            let x = [(2.0 * PI * 3000.0 * t).sin() * 0.3, (2.0 * PI * 3000.0 * t + 1.0).sin() * 0.3];
            let y = eq.process(x);
            if i > 24_000 {
                side_in = side_in.max((x[0] - x[1]).abs());
                side_out = side_out.max((y[0] - y[1]).abs());
            }
        }
        assert!(side_out > side_in * 1.1, "sides {side_in} became {side_out}");
        let bass = gain_db(&set, 100.0);
        assert!(bass.abs() < 1.5, "mono is kept: {bass} dB");
    }

    /// Music-like test sound: pink noise beating at 120 bpm under a 55 Hz kick, levelled to -14 LUFS.
    fn music(secs: usize) -> Vec<[f32; 2]> {
        let n = secs * SR as usize;
        let (mut seed, mut b) = (0x2545_f491u32, [[0.0f32; 3]; 2]);
        let mut x: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                let t = i as f32 / SR as f32;
                let beat = (t * 2.0).fract();
                let kick = (2.0 * PI * 55.0 * t).sin() * (-beat * 18.0).exp() * 0.8;
                let mut f = [0.0; 2];
                for (c, b) in b.iter_mut().enumerate() {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    let w = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
                    b[0] = 0.997 * b[0] + 0.029 * w;
                    b[1] = 0.985 * b[1] + 0.032 * w;
                    b[2] = 0.95 * b[2] + 0.048 * w;
                    f[c] = (b[0] + b[1] + b[2] + 0.02 * w) * (0.6 + 0.4 * (1.0 - beat)) + kick;
                }
                f
            })
            .collect();
        let lufs = lufs_of(&x).0;
        let g = 10f32.powf((-14.0 - lufs) / 20.0);
        x.iter_mut().for_each(|f| *f = f.map(|v| v * g));
        x
    }

    /// Integrated loudness and true-ish peak (largest sample) of some sound.
    fn lufs_of(x: &[[f32; 2]]) -> (f32, f32) {
        let mut m = crate::loudness::LoudnessMeter::new(SR);
        x.iter().for_each(|&f| m.push(f));
        let l = m.finish().unwrap();
        (l.lufs, l.peak)
    }

    /// The sound through the equalizer and the master limiter: its loudness, its peak and its largest sample step.
    fn through_master(set: &EqSet, x: &[[f32; 2]]) -> (f32, f32) {
        let mut eq = MasterEq::new(SR);
        eq.set(set);
        let mut lim = crate::dsp::Limiter::new(SR, crate::engine::LIMIT_CEILING);
        let y: Vec<[f32; 2]> = x.iter().map(|&f| lim.process(eq.process(f))).collect();
        assert!(y.iter().flatten().all(|v| v.is_finite()), "{set:?}");
        lufs_of(&y[SR as usize..])
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn loudness_gets_louder_at_every_quarter_and_never_over() {
        let x = music(6);
        let base = through_master(&on(), &x);
        let mut last = base.0;
        for q in 1..=4 {
            let set = EqSet { loudness: q as f32 / 4.0, ..on() };
            let (lufs, peak) = through_master(&set, &x);
            println!("loudness {q}/4: {:+.2} LU, peak {:.2} dBFS", lufs - base.0, 20.0 * peak.log10());
            assert!(lufs > last + 1.0, "quarter {q}: {lufs} LUFS after {last}");
            assert!(peak <= crate::engine::LIMIT_CEILING * 1.001, "quarter {q} peaked at {peak}");
            last = lufs;
        }
        assert!(last - base.0 >= 8.0, "at full only {:+.2} LU", last - base.0);
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn a_loudness_sweep_never_clicks_and_back_at_0_is_untouched() {
        // A quiet 1 kHz sine, the knob thrown about its travel: no sample step beyond the fully driven sine's own
        // steepest, and once back at 0 the sine comes through bit for bit.
        let amp = 0.05;
        let mut eq = MasterEq::new(SR);
        let steep = 2.0 * PI * 1000.0 / SR as f32 * amp * 10f32.powf(LOUD_DRIVE_DB / 20.0) * 1.3;
        let mut last = 0.0;
        for (i, x) in sine(1000.0, amp, 2 * SR as usize).enumerate() {
            if i % 4800 == 0 {
                let q = [0.0, 1.0, 0.25, 0.75, 0.0, 0.5, 1.0, 0.0][(i / 4800) % 8];
                eq.set(&EqSet { loudness: q, ..on() });
            }
            let y = eq.process(x)[0];
            assert!(y.is_finite() && y.abs() <= 1.0);
            if i > 0 {
                assert!((y - last).abs() <= steep, "a click at {i}: {last} to {y}");
            }
            last = y;
        }
        eq.set(&on());
        for x in sine(1000.0, amp, SR as usize / 2) {
            eq.process(x);
        }
        for x in sine(1000.0, amp, 4800) {
            assert_eq!(eq.process(x), x);
        }
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn a_band_lifts_about_an_octave_around_its_centre() {
        let mut set = on();
        set.bands[5] = 12.0;
        for hz in [710.0, 1410.0] {
            let got = tone_db(&set, hz, 0.1, SR).0;
            assert!((got - 6.0).abs() < 0.6, "half an octave off 1 kHz, {hz} Hz gave {got} dB");
        }
        for hz in [250.0, 4000.0] {
            let got = tone_db(&set, hz, 0.1, SR).0;
            assert!(got.abs() < 1.0, "two octaves off 1 kHz, {hz} Hz gave {got} dB");
        }
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn the_bass_boost_is_a_shelf_under_90_hz() {
        // Quiet, so the warmth does not bend it.
        let full = EqSet { bass: 1.0, ..on() };
        for (hz, want, near) in [(20.0, 12.0, 0.5), (90.0, 6.0, 0.6), (180.0, 0.9, 0.4), (1000.0, 0.0, 0.05)] {
            let got = tone_db(&full, hz, 0.003, SR).0;
            assert!((got - want).abs() < near, "full bass at {hz} Hz gave {got} dB, not {want}");
        }
        let half = tone_db(&EqSet { bass: 0.5, ..on() }, 20.0, 0.003, SR).0;
        assert!((half - 6.0).abs() < 0.5, "half the bass knob gave {half} dB");
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn the_warmth_bends_a_loud_bass_a_little_and_leaves_the_mids_clean() {
        let (one, three) = tone_db(&EqSet { bass: 0.5, ..on() }, 40.0, 0.25, SR);
        assert!((one - 5.4).abs() < 0.3, "a loud 40 Hz at half bass came out at {one} dB");
        assert!((-42.0..-36.5).contains(&three), "its third harmonic at {three} dB");
        let (one, _) = tone_db(&EqSet { bass: 1.0, ..on() }, 40.0, 0.25, SR);
        assert!((8.9..9.7).contains(&one), "a loud 40 Hz at full bass came out at {one} dB");
        let (one, three) = tone_db(&EqSet { bass: 1.0, ..on() }, 1000.0, 0.5, SR);
        assert!(one.abs() < 0.1 && three < -60.0, "a loud 1 kHz at full bass: {one} dB, third harmonic {three} dB");
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn a_quarter_of_loudness_drives_the_mids_and_lifts_both_ends() {
        let set = EqSet { loudness: 0.25, ..on() };
        let mid = tone_db(&set, 1000.0, 0.003, SR).0;
        assert!((mid - loud_drive_db(0.25)).abs() < 0.1, "the mids driven {mid} dB");
        let low = tone_db(&set, 30.0, 0.003, SR).0 - mid;
        assert!((low - 1.5).abs() < 0.15, "the lows lifted {low} dB over the mids");
        let high = tone_db(&set, 16000.0, 0.003, SR).0 - mid;
        assert!((high - 0.96).abs() < 0.1, "the highs lifted {high} dB over the mids");
        // Settled, the drive is the knob's.
        let mut eq = MasterEq::new(SR);
        eq.set(&set);
        for x in sine(1000.0, 0.003, SR as usize / 2) {
            eq.process(x);
        }
        let want = 10f32.powf(loud_drive_db(0.25) / 20.0);
        assert!((eq.loud_drive - want).abs() < 1e-4, "drive {} for {want}", eq.loud_drive);
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn a_touch_of_loudness_blends_the_clipped_sound_in_not_past_it() {
        let amp = 0.9;
        let mut eq = MasterEq::new(SR);
        eq.set(&EqSet { loudness: 0.02, ..on() });
        let mut peak = 0.0f32;
        for (i, x) in sine(1000.0, amp, SR as usize / 2).enumerate() {
            let y = eq.process(x);
            if i > SR as usize / 4 {
                peak = peak.max(y[0].abs());
            }
        }
        let clipped = LOUD_CEIL * (amp / LOUD_CEIL).tanh();
        assert!(peak > clipped + 0.02 && peak < amp, "peak {peak}, between {clipped} clipped and {amp} dry");
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn the_preamp_cuts_and_lifts_by_its_db() {
        for db in [-6.0, 6.0] {
            let got = tone_db(&EqSet { preamp_db: db, ..on() }, 1000.0, 0.1, SR).0;
            assert!((got - db).abs() < 0.05, "preamp {db} dB gave {got}");
        }
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn at_32_khz_the_top_band_still_lifts_the_highs() {
        let mut set = on();
        set.bands[BANDS - 1] = 12.0;
        let got = tone_db(&set, 14000.0, 0.1, 32_000.0).0;
        assert!(got > 6.0, "16 kHz band at 32 kHz gave {got} dB at 14 kHz");
    }

    /// A stereo sound, left and right apart.
    fn stereo(i: usize) -> [f32; 2] {
        let t = i as f32 / SR as f32;
        [0.3 * (2.0 * PI * 70.0 * t).sin(), 0.2 * (2.0 * PI * 3000.0 * t).sin()]
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn each_setting_turned_off_fades_out_then_stands_aside() {
        let mut band = on();
        band.bands[2] = 9.0;
        let alone = [
            band,
            EqSet { preamp_db: -6.0, ..on() },
            EqSet { bass: 0.7, ..on() },
            EqSet { loudness: 0.6, ..on() },
            EqSet { virtualizer: 0.8, ..on() },
        ];
        for set in alone {
            let mut eq = MasterEq::new(SR);
            eq.set(&set);
            assert!(!eq.idle(), "on, it works: {set:?}");
            let mut i = 0;
            for _ in 0..SR as usize / 2 {
                eq.process(stereo(i));
                i += 1;
            }
            eq.set(&EqSet::default());
            assert!(!eq.idle(), "turned off, it fades first: {set:?}");
            let shaped = (0..64).filter(|_| {
                i += 1;
                eq.process(stereo(i)) != stereo(i)
            });
            assert!(shaped.count() > 32, "it fades, not stops: {set:?}");
            for _ in 0..SR as usize {
                eq.process(stereo(i));
                i += 1;
            }
            assert!(eq.idle(), "faded out, it stands aside: {set:?}");
            assert_eq!(eq.process(stereo(i)), stereo(i));
        }
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn loudness_turned_off_lets_go_of_a_steady_level_without_a_step() {
        // A level the clipper bends: once the knob is nearly back, the last of the clipped sound fades out, it does
        // not drop away in one step.
        let level = [0.9; 2];
        let mut eq = MasterEq::new(SR);
        eq.set(&EqSet { loudness: 0.5, ..on() });
        for _ in 0..SR as usize / 2 {
            eq.process(level);
        }
        eq.set(&on());
        let mut last = 0.0;
        let mut worst = 0.0f32;
        for i in 0..SR as usize {
            let y = eq.process(level)[0];
            if i > SR as usize / 4 {
                worst = worst.max((y - last).abs());
            }
            last = y;
        }
        assert_eq!(last, 0.9, "back to the level untouched");
        assert!(worst < 1e-4, "a step of {worst}");
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn turned_off_and_on_again_it_starts_as_fresh_as_a_new_one() {
        let mut set = on();
        set.bands[4] = 8.0;
        (set.bass, set.loudness, set.virtualizer) = (0.6, 0.4, 0.7);
        let mut used = MasterEq::new(SR);
        used.set(&set);
        for i in 0..SR as usize / 2 {
            used.process(stereo(i));
        }
        used.set(&EqSet::default());
        for i in 0..SR as usize {
            used.process(stereo(i));
        }
        assert!(used.idle());
        let mut fresh = MasterEq::new(SR);
        used.set(&set);
        fresh.set(&set);
        for i in 0..SR as usize / 4 {
            assert_eq!(used.process(stereo(i)), fresh.process(stereo(i)), "frame {i}");
        }
    }

    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    #[test]
    fn the_virtualizer_widens_with_its_knob_and_crosses_over_a_quarter_millisecond_late() {
        // A click on the left alone, once the knob has settled: how much wider it comes out, and the crossfeed it
        // brings over to the right after the delay.
        let click = |v: f32| {
            let mut eq = MasterEq::new(SR);
            eq.set(&EqSet { virtualizer: v, ..on() });
            for _ in 0..SR as usize / 2 {
                eq.process([0.0; 2]);
            }
            let y: Vec<[f32; 2]> = (0..32).map(|i| eq.process([if i == 0 { 1.0 } else { 0.0 }, 0.0])).collect();
            (y[0][0] - y[0][1], y)
        };
        let late = (0.25e-3 * SR) as usize;
        let ((half, y_half), (full, y_full)) = (click(0.5), click(1.0));
        assert!(1.0 < half && half < full && full < 2.0, "sides {half} at half, {full} at full");
        for y in [&y_half, &y_full] {
            assert!(y[1..late].iter().all(|f| f[1] == 0.0), "nothing crosses before the delay: {y:?}");
            assert!(y[late][1] != 0.0, "the crossfeed comes in at {late}: {y:?}");
        }
        assert!(y_half[late][1].abs() < y_full[late][1].abs(), "more virtualizer, more crossfeed");
    }

    #[test]
    #[cfg_attr(miri, ignore = "matches the library's floats to the bit, which Miri varies on purpose")]
    fn turned_off_with_its_settings_kept_it_stands_aside() {
        // The app turns it off and leaves the knobs where they were.
        let mut set = EqSet { preamp_db: -6.0, bass: 1.0, loudness: 1.0, virtualizer: 1.0, ..on() };
        set.bands[3] = 9.0;
        let mut eq = MasterEq::new(SR);
        eq.set(&set);
        for i in 0..4800 {
            eq.process(stereo(i));
        }
        eq.set(&EqSet { on: false, ..set });
        for i in 0..SR as usize {
            eq.process(stereo(i));
        }
        assert!(eq.idle());
        for i in 0..4800 {
            assert_eq!(eq.process(stereo(i)), stereo(i), "frame {i}");
        }
    }

    #[test]
    fn a_setting_that_is_not_a_number_counts_as_flat() {
        let mut bands = [0.0; BANDS];
        bands[3] = f32::NAN;
        let set = EqSet { bands, preamp_db: f32::INFINITY, bass: f32::NAN, ..on() };
        assert!(gain_db(&set, 1000.0).abs() < 0.01, "{}", gain_db(&set, 1000.0));
    }

    #[test]
    fn a_setting_glides_and_then_lands_on_its_target() {
        let mut g = Glide { at: 0.0, to: 1.0 };
        g.step(0.05, 1e-4);
        assert!(g.at > 0.0 && g.at < 0.1, "a step part way: {}", g.at);
        for _ in 0..1000 {
            g.step(0.05, 1e-4);
        }
        assert_eq!(g.at, 1.0, "landed exactly");
        let mut g = Glide { at: 12.0, to: 0.0 };
        g.step(0.05, 1e-4);
        assert!(g.at > 11.0, "going down glides too: {}", g.at);
    }

    #[test]
    fn the_controls_read_as_the_settings() {
        let reg = ControlRegistry::new();
        let controls = EqControls::new(&reg);
        let c = |item: &str| reg.get(GROUP, item).unwrap();
        c(ON).set_bool(true);
        for (i, item) in BAND_ITEMS.iter().enumerate() {
            c(item).set(i as f64 - 4.0);
        }
        c(PREAMP).set(-3.0);
        c(BASS).set(0.25);
        c(LOUDNESS).set(0.5);
        c(VIRTUALIZER).set(0.75);
        let want = EqSet {
            on: true,
            bands: std::array::from_fn(|i| i as f32 - 4.0),
            preamp_db: -3.0,
            bass: 0.25,
            loudness: 0.5,
            virtualizer: 0.75,
        };
        assert_eq!(controls.read(), want);
    }
}
