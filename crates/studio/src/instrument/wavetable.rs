//! Wavetables: single cycles in a row that a synth morphs through. Every cycle is kept at harmonic limits half an
//! octave apart, so a note is read from one with nothing above what the ear hears, and at eight points or more a
//! cycle of its highest harmonic, so reading between points stays clean.

use std::f32::consts::{PI, TAU};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use realfft::RealFftPlanner;

use crate::dsp::Noise;
use crate::sample::Sample;

mod more;
mod sheet;

pub use sheet::{CYCLE, Cut, FRAMES, Shape, Sheet, Tool};

use sheet::Cuts;

/// The harmonics each level keeps, and its length as a power of two.
const LEVELS: [(usize, u32); 18] = [
    (512, 12),
    (362, 12),
    (256, 11),
    (181, 11),
    (128, 10),
    (90, 10),
    (64, 9),
    (45, 9),
    (32, 9),
    (23, 9),
    (16, 8),
    (11, 8),
    (8, 8),
    (6, 8),
    (4, 8),
    (3, 8),
    (2, 8),
    (1, 8),
];
const HARMONICS: usize = LEVELS[0].0;
/// Points a cycle is worked out at.
const POINTS: usize = 1 << LEVELS[0].1;

/// Where each level starts in a frame, each one point longer than its length so the last reads on to the first.
const STARTS: [usize; LEVELS.len() + 1] = {
    let mut out = [0; LEVELS.len() + 1];
    let mut i = 0;
    while i < LEVELS.len() {
        out[i + 1] = out[i] + (1 << LEVELS[i].1) + 1;
        i += 1;
    }
    out
};
const FRAME: usize = STARTS[LEVELS.len()];

/// The loudness every cycle is brought to (a saw's), unless its peak would pass full scale.
const RMS: f32 = 0.577;

/// The names of the ready-made tables, with the one made from a sample among them: a song keeps them by place, so
/// new ones go at the end.
pub const TABLES: [&str; 29] = [
    "Basic",
    "Pulse",
    "Sync",
    "Vowels",
    "Drawbars",
    "Metal",
    "Digital",
    "Formant",
    "Comb",
    "FM soft",
    "FM bright",
    "Growl",
    "Strings",
    "Brass",
    "Harmonics",
    "Fold",
    "Own table",
    "Choir",
    "Glass",
    "Reese",
    "Chip",
    "Hollow",
    "Tines",
    "Robot",
    "Saw to square",
    "Octaves",
    "Phase",
    "Thunder",
    "Comb filter",
];
/// The table made from a sample or drawn, in [`TABLES`].
pub const OWN: usize = 16;

/// The sine and cosine part of each harmonic from 1; 0 is unused.
pub(super) type Spectrum = [[f32; 2]; HARMONICS + 1];

/// The Fourier transforms cycles are made and read with.
pub(super) struct Fourier(RealFftPlanner<f32>);

impl Fourier {
    fn new() -> Self {
        Self(RealFftPlanner::new())
    }

    /// The harmonics of one cycle.
    pub(super) fn analyse(&mut self, cycle: &[f32], out: &mut Spectrum) {
        let n = cycle.len();
        let plan = self.0.plan_fft_forward(n);
        let (mut x, mut bins) = (cycle.to_vec(), plan.make_output_vec());
        *out = [[0.0; 2]; HARMONICS + 1];
        if plan.process(&mut x, &mut bins).is_ok() {
            for (o, b) in out.iter_mut().zip(&bins).skip(1).take((n / 2).saturating_sub(1)) {
                *o = [-2.0 * b.im / n as f32, 2.0 * b.re / n as f32];
            }
        }
    }

    /// Adds one frame to a table: `s` at every level, brought to [`RMS`] when `even`.
    fn frame(&mut self, s: &Spectrum, even: bool, data: &mut Vec<f32>) {
        let at = data.len();
        data.resize(at + FRAME, 0.0);
        let frame = &mut data[at..];
        for (level, (top, bits)) in LEVELS.into_iter().enumerate() {
            let plan = self.0.plan_fft_inverse(1 << bits);
            let mut bins = plan.make_input_vec();
            for (b, [sin, cos]) in bins.iter_mut().zip(s).skip(1).take(top) {
                (b.re, b.im) = (cos * 0.5, -sin * 0.5);
            }
            let out = &mut frame[STARTS[level]..STARTS[level + 1]];
            let n = out.len() - 1;
            // Only sizes that do not fit fail, and these are made to.
            let _ = plan.process(&mut bins, &mut out[..n]);
            out[n] = out[0];
        }
        let top = &frame[..POINTS];
        let rms = (top.iter().map(|v| v * v).sum::<f32>() / POINTS as f32).sqrt();
        let peak = top.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        if even && peak > 1e-6 {
            let g = (RMS / rms).min(1.0 / peak);
            frame.iter_mut().for_each(|v| *v *= g);
        }
    }
}

/// One wavetable: its frames one after the other, each at every level.
pub struct Table {
    frames: usize,
    data: Vec<f32>,
}

impl std::fmt::Debug for Table {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "wavetable of {} frames", self.frames)
    }
}

impl Table {
    pub(super) fn new(frames: usize, spectrum: impl FnMut(&mut Fourier, f32, &mut Spectrum)) -> Self {
        Self::made(frames, true, spectrum)
    }

    fn made(frames: usize, even: bool, mut spectrum: impl FnMut(&mut Fourier, f32, &mut Spectrum)) -> Self {
        let mut f = Fourier::new();
        let mut s = [[0.0; 2]; HARMONICS + 1];
        let mut data = Vec::with_capacity(frames * FRAME);
        for i in 0..frames {
            s.fill([0.0; 2]);
            spectrum(&mut f, i as f32 / (frames - 1).max(1) as f32, &mut s);
            f.frame(&s, even, &mut data);
        }
        Self { frames, data }
    }

    /// Frames of a wave written as a function of how far through the table (0 to 1) and of the phase (0 to 1).
    fn drawn(frames: usize, wave: impl Fn(f32, f32) -> f32) -> Self {
        Self::new(frames, |f, t, s| {
            let cycle: Vec<f32> = (0..POINTS).map(|i| wave(t, i as f32 / POINTS as f32)).collect();
            f.analyse(&cycle, s);
        })
    }

    /// Frames given by each harmonic's strength.
    fn partials(frames: usize, level: impl Fn(f32, f32) -> f32) -> Self {
        Self::new(frames, |_, t, s| {
            for (h, v) in s.iter_mut().enumerate().skip(1) {
                v[0] = level(t, h as f32);
            }
        })
    }

    pub fn frames(&self) -> usize {
        self.frames
    }

    /// The level for a tone that has room for `harmonics` below the highest pitch allowed.
    pub fn level(harmonics: f32) -> usize {
        LEVELS.iter().position(|l| l.0 as f32 <= harmonics).unwrap_or(LEVELS.len() - 1)
    }

    /// Frame `frame` at `level`: a power of two of points, and the first again.
    #[inline]
    pub fn cycle(&self, frame: usize, level: usize) -> &[f32] {
        let at = frame.min(self.frames - 1) * FRAME;
        &self.data[at + STARTS[level]..at + STARTS[level + 1]]
    }

    /// The sine, triangle, saw and square, in that order, as strong as they are drawn.
    pub fn basic() -> &'static Table {
        static T: OnceLock<Table> = OnceLock::new();
        T.get_or_init(|| {
            Table::made(4, false, |_, t, s| {
                for (h, v) in s.iter_mut().enumerate().skip(1) {
                    let (n, odd) = (h as f32, h % 2 == 1);
                    v[0] = match (t * 3.0).round() as u32 {
                        0 => f32::from(h == 1),
                        1 if odd => (if h % 4 == 1 { 8.0 } else { -8.0 }) / (PI * n).powi(2),
                        2 => 2.0 / (PI * n),
                        3 if odd => 4.0 / (PI * n),
                        _ => 0.0,
                    };
                }
            })
        })
    }

    /// The ready-made tables after [`Table::basic`], made on first use.
    pub fn ready() -> &'static [Table] {
        static T: OnceLock<Vec<Table>> = OnceLock::new();
        T.get_or_init(|| {
            // Made side by side: a phone's first synth is not kept waiting for all of them in turn.
            std::thread::scope(|s| {
                let made: Vec<_> = makers().map(|m| s.spawn(m)).collect();
                made.into_iter().zip(makers()).map(|(t, m)| t.join().unwrap_or_else(|_| m())).collect()
            })
        })
    }

    /// A table made from a sound: cut every 2048 frames when it is a whole number of those (as wavetable files
    /// are), else single cycles taken along it at its own pitch.
    pub fn from_sample(sample: &Sample) -> Option<Self> {
        let cuts = Cuts::find(sample, Cut::Auto)?;
        Some(Self::new(cuts.frames(FRAMES), |f, t, s| f.analyse(&cuts.cycle(t), s)))
    }

    /// [`Table::from_sample`] for a sound more than one instrument, or the screen, reads: made once while any holds it.
    pub fn of(sample: &Arc<Sample>) -> Option<Arc<Self>> {
        static MADE: Mutex<Vec<(Weak<Sample>, Weak<Table>)>> = Mutex::new(Vec::new());
        let find = |made: &[(Weak<Sample>, Weak<Table>)]| {
            made.iter().find(|m| std::ptr::eq(m.0.as_ptr(), Arc::as_ptr(sample))).and_then(|m| m.1.upgrade())
        };
        let lock = || MADE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(t) = find(&lock()) {
            return Some(t);
        }
        let t = Arc::new(Self::from_sample(sample)?);
        let mut made = lock();
        // Held weakly, a sound's place is not taken by another while its entry stands.
        made.retain(|m| m.1.strong_count() > 0);
        made.push((Arc::downgrade(sample), Arc::downgrade(&t)));
        Some(t)
    }

    /// The ready-made table at place `i` of [`TABLES`]; none for the sample's own.
    pub fn named(i: usize) -> Option<&'static Table> {
        match i {
            0 => Some(Self::basic()),
            OWN => None,
            i => Self::ready().get(place(i)),
        }
    }
}

/// Where table `i` of [`TABLES`] stands among [`Table::ready`]: after the first, past the sample's own.
pub(super) const fn place(i: usize) -> usize {
    if i > OWN { i - 2 } else { i - 1 }
}

/// The length in frames of the cycle a sound repeats at, from where it is loudest.
fn period(x: &[f32], rate: f32) -> Option<f32> {
    const WINDOW: usize = 2048;
    let (short, long) = ((rate / 1200.0) as usize, (rate / 40.0) as usize);
    if x.len() < WINDOW + long + 2 {
        return None;
    }
    let power = |a: usize| x[a..a + WINDOW].iter().map(|v| v * v).sum::<f32>();
    let last = x.len() - WINDOW - long - 2;
    let at = (0..=last).step_by(WINDOW / 2).max_by(|&a, &b| power(a).total_cmp(&power(b)))?;
    let near = |lag: usize| {
        let (a, b) = (&x[at..at + WINDOW], &x[at + lag..at + lag + WINDOW]);
        let (dot, energy) = a.iter().zip(b).fold((0.0f32, 1e-9f32), |(d, e), (p, q)| (d + p * q, e + p * p + q * q));
        2.0 * dot / energy
    };
    let score: Vec<f32> = (short..=long).map(near).collect();
    let best = score.iter().copied().fold(f32::MIN, f32::max);
    if best < 0.3 {
        return None;
    }
    // The first peak nearly as good as the best: later ones are its multiples.
    let i = (1..score.len() - 1)
        .find(|&i| score[i] > best * 0.93 && score[i] >= score[i - 1] && score[i] >= score[i + 1])?;
    let (a, b, c) = (score[i - 1], score[i], score[i + 1]);
    let bend = a - 2.0 * b + c;
    let fine = if bend.abs() > 1e-9 { 0.5 * (a - c) / bend } else { 0.0 };
    Some((short + i) as f32 + fine)
}

/// A resonance's height at `hz`.
fn bump(hz: f32, centre: f32, width: f32) -> f32 {
    1.0 / (1.0 + ((hz - centre) / width).powi(2))
}

/// The first three resonances of the vowels A, E, I, O and U, in Hz.
pub(super) const VOWELS: [[f32; 3]; 5] = [
    [730.0, 1090.0, 2440.0],
    [530.0, 1840.0, 2480.0],
    [270.0, 2290.0, 3010.0],
    [570.0, 840.0, 2410.0],
    [300.0, 870.0, 2240.0],
];

/// Between the vowels, `t` from 0 (A) to 1 (U).
pub(super) fn vowel(t: f32) -> [f32; 3] {
    let x = t.clamp(0.0, 1.0) * 4.0;
    let i = (x as usize).min(3);
    std::array::from_fn(|k| VOWELS[i][k] + (VOWELS[i + 1][k] - VOWELS[i][k]) * (x - i as f32))
}

fn sine(cycles: f32) -> f32 {
    (TAU * cycles).sin()
}

/// How each of [`TABLES`] but the first and the sample's own is made, in their order.
fn makers() -> impl Iterator<Item = fn() -> Table> {
    MAKERS.into_iter().chain(more::MAKERS)
}

/// How those before the sample's own are made.
const MAKERS: [fn() -> Table; OWN - 1] = [
    // Pulse: from a square to a sliver.
    || {
        Table::new(12, |_, t, s| {
            let width = 0.5 - 0.47 * t;
            for (h, v) in s.iter_mut().enumerate().skip(1) {
                let (n, a) = (h as f32, TAU * h as f32 * width);
                *v = [(1.0 - a.cos()) * 2.0 / (PI * n), a.sin() * 2.0 / (PI * n)];
            }
        })
    },
    // Sync: a saw restarted by a slower one.
    || Table::drawn(12, |t, p| 1.0 - 2.0 * (p * (1.0 + 5.0 * t)).fract()),
    || {
        Table::partials(9, |t, n| {
            let hz = n * 110.0;
            let f = vowel(t);
            (bump(hz, f[0], 90.0) + 0.6 * bump(hz, f[1], 120.0) + 0.35 * bump(hz, f[2], 180.0) + 0.01) / n.sqrt()
        })
    },
    // Drawbars: an organ's, pulled out from the lowest up.
    || {
        Table::partials(8, |t, n| {
            const BARS: [f32; 8] = [1.0, 2.0, 3.0, 4.0, 6.0, 8.0, 10.0, 12.0];
            BARS.iter()
                .position(|b| *b == n)
                .map_or(0.0, |i| (0.5 + t * 7.5 - i as f32).clamp(0.0, 1.0) * 0.9f32.powi(i as i32))
        })
    },
    // Metal: a few far-apart harmonics, climbing.
    || {
        Table::partials(8, |t, n| {
            const SET: [f32; 7] = [1.0, 5.0, 9.0, 14.0, 21.0, 31.0, 44.0];
            let at = SET.iter().position(|b| *b == n);
            at.map_or(0.0, |i| (-((i as f32 - t * 6.0) / 1.8).powi(2)).exp() + 0.3 * f32::from(i == 0))
        })
    },
    // Digital: harmonics drawn at random, easing from one draw to the next.
    || {
        Table::new(12, |_, t, s| {
            let x = t * 3.0;
            let (i, f) = ((x as usize).min(2), x - (x as usize).min(2) as f32);
            let mut dice = Noise::default();
            for (h, v) in s.iter_mut().enumerate().skip(1) {
                let draws: [f32; 4] = std::array::from_fn(|_| dice.white());
                let hit = |d: f32| if d > 0.2 || h == 1 { (d.abs() + 0.2) / (h as f32).powf(0.8) } else { 0.0 };
                v[0] = hit(draws[i]) * (1.0 - f) + hit(draws[i + 1]) * f;
            }
        })
    },
    // Formant: one narrow resonance climbing over a saw.
    || {
        Table::partials(16, |t, n| {
            let centre = 32f32.powf(t);
            (0.12 + 2.5 * bump(n, centre, 0.6 + centre * 0.12)) / n.sqrt() * (-n / 160.0).exp()
        })
    },
    // Comb: a saw with gaps that spread.
    || Table::partials(12, |t, n| (PI * n * (0.5 - 0.42 * t)).sin().abs() * 2.0 / (PI * n)),
    || Table::drawn(8, |t, p| sine(p + t * 0.9 * sine(p))),
    || Table::drawn(8, |t, p| sine(p + t * 0.55 * sine(3.0 * p) + t * 0.2 * sine(7.0 * p))),
    // Growl: a sine bent by itself and folded over.
    || {
        Table::drawn(16, |t, p| {
            let body = sine(p + (0.15 + 0.5 * t) * sine(2.0 * p + 0.35 * t * sine(p)));
            (body * (1.0 + 4.0 * t)).sin() * (0.8 + 0.2 * sine(5.0 * p) * t)
        })
    },
    // Strings: a saw through a wooden body, its harmonics out of step.
    || {
        Table::new(8, |_, t, s| {
            let mut dice = Noise::default();
            for (h, v) in s.iter_mut().enumerate().skip(1) {
                let hz = h as f32 * 196.0;
                let body = 0.4 + bump(hz, 290.0, 60.0) + 0.8 * bump(hz, 460.0, 90.0) + 1.2 * bump(hz, 2600.0, 900.0);
                let a = body / (h as f32).powf(1.5 - 0.6 * t);
                let turn = PI * dice.white() * 0.6;
                *v = [a * turn.cos(), a * turn.sin()];
            }
        })
    },
    // Brass: the harder it is blown, the higher its harmonics reach.
    || {
        Table::partials(8, |t, n| {
            let reach = 1.2 + 14.0 * t * t;
            (-(n - 1.0) / reach).exp() * (0.55 + 0.45 * bump(n, 5.0, 3.0))
        })
    },
    || Table::partials(16, |t, n| (-((n - 1.0 - t * 15.0) / 0.45).powi(2)).exp()),
    || Table::drawn(12, |t, p| (sine(p) * (1.0 + t * 9.0)).sin()),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_never_holds_more_than_the_note_has_room_for() {
        for room in [0.5f32, 1.0, 2.7, 5.9, 100.0, 511.0, 9000.0] {
            let h = LEVELS[Table::level(room)].0 as f32;
            assert!(h <= room.max(1.0) && h * 1.5 >= room.min(512.0), "{room}: {h}");
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_table_is_even_in_loudness_and_closes_on_itself() {
        assert_eq!(TABLES[OWN], "Own table");
        for (i, name) in TABLES.iter().enumerate().skip(1).filter(|t| t.0 != OWN) {
            let t = Table::named(i).unwrap();
            for frame in 0..t.frames() {
                for (level, (_, bits)) in LEVELS.iter().enumerate() {
                    let c = t.cycle(frame, level);
                    assert!(c.len() == (1 << bits) + 1 && c[0] == c[c.len() - 1], "{name}");
                }
                let c = t.cycle(frame, 0);
                let rms = (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt();
                let peak = c.iter().fold(0.0f32, |m, v| m.max(v.abs()));
                assert!((0.1..0.71).contains(&rms) && peak <= 1.001, "{name} {frame}: {rms} {peak}");
            }
        }
        assert_eq!(Table::ready().len() + 2, TABLES.len());
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_sounds_table_is_made_once_while_it_is_held() {
        let s = Arc::new(Sheet::default().sample(48_000.0));
        let a = Table::of(&s).unwrap();
        assert!(Arc::ptr_eq(&a, &Table::of(&s).unwrap()));
        assert!(!Arc::ptr_eq(&a, &Table::of(&Arc::new((*s).clone())).unwrap()));
        let gone = Arc::downgrade(&a);
        drop(a);
        assert!(gone.upgrade().is_none(), "nothing is kept for no one");
        assert!(Table::of(&s).is_some());
    }

    #[test]
    fn a_saw_runs_from_top_to_bottom_once_a_cycle() {
        let c = Table::basic().cycle(2, 0);
        assert!((c[1024] - 0.5).abs() < 0.01 && (c[3072] + 0.5).abs() < 0.01, "{} {}", c[1024], c[3072]);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_table_from_a_recording_finds_its_pitch() {
        let rate = 48_000.0;
        let x: Vec<f32> =
            (0..48_000).map(|i| sine(i as f32 * 130.0 / rate) + 0.5 * sine(i as f32 * 260.0 / rate)).collect();
        let p = period(&x, rate).unwrap();
        assert!((p - rate / 130.0).abs() < 0.5, "{p}");
        let t = Table::from_sample(&Sample::mono(rate, x)).unwrap();
        assert_eq!(t.frames(), FRAMES);
        let mut s = [[0.0; 2]; HARMONICS + 1];
        Fourier::new().analyse(&t.cycle(16, 0)[..POINTS], &mut s);
        let size = |h: usize| s[h][0].hypot(s[h][1]);
        assert!((size(2) / size(1) - 0.5).abs() < 0.03 && size(3) < size(1) * 0.02);
        assert!(Table::from_sample(&Sample::mono(rate, vec![0.0; 100])).is_none());
        assert_eq!(Table::from_sample(&Sample::mono(rate, vec![0.5; 4096])).unwrap().frames(), 2);
    }
}
