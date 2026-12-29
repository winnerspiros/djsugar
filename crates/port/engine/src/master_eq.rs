//! The listener's equalizer on the main output: ten peaking bands, bass boost (low shelf and gentle saturation),
//! loudness (equal-loudness lift growing as the music gets quieter) and a virtualizer (mid/side widening with a
//! delayed, darkened crossfeed). Settings glide, so nothing clicks; off and settled it costs nothing.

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
/// Loudness at its deepest: the lows and highs lifted this much for very quiet music.
const LOUD_LOW_DB: f32 = 10.0;
const LOUD_HIGH_DB: f32 = 4.0;
/// Coefficients are worked out again every this many frames as the settings glide.
const TICK: usize = 16;
/// How long a change takes to mostly arrive, in seconds.
const GLIDE: f32 = 0.03;
/// The crossfeed's delay at most, in frames: room for 0.3 ms at 192 kHz.
const DELAY: usize = 64;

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
    /// Mean square of the music, slow, and what loudness last asked of it (0 to 1).
    level: f32,
    level_pole: f32,
    loud_amount: Glide,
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
            level: 0.0,
            level_pole: pole(1.0 / (2.0 * PI * 0.4)),
            loud_amount: Glide::default(),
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
            && self.loud_amount.at == 0.0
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
        // Quieter music needs more of the lows and highs to sound as full (the equal-loudness contours): none at
        // -12 dBFS mean and up, all of it by -48.
        let db = 10.0 * self.level.max(1e-10).log10();
        self.loud_amount.to = self.loudness.at * ((-12.0 - db) / 36.0).clamp(0.0, 1.0);
        if self.loudness.at == 0.0 {
            self.loud_amount.to = 0.0;
        }
        self.loud_amount.step(k * 0.25, 1e-5);
        let a = self.loud_amount.at;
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
            self.tick();
            self.count = TICK;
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
        let m = (y[0] * y[0] + y[1] * y[1]) * 0.5;
        self.level += (m - self.level) * self.level_pole;
        if self.loud_amount.at != 0.0 {
            y = self.loud_high.run(self.loud_low.run(y));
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
    fn loudness_lifts_quiet_music_more_than_loud() {
        let set = EqSet { loudness: 1.0, ..on() };
        let lift = |amp: f32| {
            let mut eq = MasterEq::new(SR);
            eq.set(&set);
            let mut peak = 0.0f32;
            for (i, x) in sine(50.0, amp, 2 * SR as usize).enumerate() {
                let y = eq.process(x);
                if i > SR as usize {
                    peak = peak.max(y[0].abs());
                }
            }
            20.0 * (peak / amp).log10()
        };
        let (quiet, loud) = (lift(0.005), lift(0.5));
        assert!(quiet > 5.0 && loud < 1.0, "quiet +{quiet} dB, loud +{loud} dB");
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
}
