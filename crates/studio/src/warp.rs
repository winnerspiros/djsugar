//! Time and pitch drawn anew, off the audio thread: any place of a sound comes out where it is wanted, its pitch
//! steady or gliding, and its vowels where they were or somewhere of their own. A phase vocoder that turns both sides
//! as one, so what stood in the middle stays there, and that plays each hit as it was recorded, stretching what
//! lies between.

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use crate::onsets::Onsets;
use crate::sample::Sample;
use crate::{pitch, sinc};

/// What a sound is, for how it is best taken apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// Anything: chords, songs, loops.
    #[default]
    Music,
    /// One voice, spoken or sung, or one instrument that plays a note at a time.
    Voice,
    /// Drums and other short hits.
    Drums,
    /// Pads and long drones, and for making a moment last a minute.
    Smooth,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Music, Kind::Voice, Kind::Drums, Kind::Smooth];

    pub fn name(self) -> &'static str {
        ["Music", "Voice", "Drums", "Smooth"][self as usize]
    }

    /// Seconds looked at together: long tells close notes apart, short keeps what happens in its place.
    fn window(self) -> f32 {
        [0.085, 0.053, 0.021, 0.25][self as usize]
    }

    /// How readily something struck is taken for a hit, 0 to 1; none are looked for in what has none.
    fn hits(self) -> Option<f32> {
        [Some(0.45), Some(0.35), Some(0.8), None][self as usize]
    }
}

/// A sound's new time and pitch.
#[derive(Clone, Debug, PartialEq)]
pub struct Warp {
    pub kind: Kind,
    /// Frames of the sound and where each comes out, both rising, straight between; the first and last are its ends.
    pub map: Vec<(f64, f64)>,
    /// Semitones higher at frames of the sound, straight between and level beyond them.
    pub pitch: Vec<(f64, f32)>,
    /// Semitones the vowels (the outline of the spectrum) are moved from where they were; none goes with the pitch,
    /// as a tape's does.
    pub vowels: Option<f32>,
}

impl Warp {
    /// The whole of a sound `len` long played `ratio` times as long and `semis` higher.
    pub fn even(kind: Kind, len: usize, ratio: f64, semis: f32) -> Warp {
        let to = (len as f64 * ratio.clamp(0.05, 100.0)).max(1.0);
        Warp { kind, map: vec![(0.0, 0.0), (len as f64, to)], pitch: vec![(0.0, semis)], vowels: None }
    }

    fn semis(&self, at: f64) -> f32 {
        along(&self.pitch, at)
    }
}

/// The height of `points` at `x`: straight between them, level beyond, nothing when there are none.
fn along(points: &[(f64, f32)], x: f64) -> f32 {
    let i = points.partition_point(|p| p.0 <= x);
    match (i.checked_sub(1).map(|k| points[k]), points.get(i)) {
        (Some(a), Some(b)) => a.1 + (b.1 - a.1) * ((x - a.0) / (b.0 - a.0).max(1e-9)) as f32,
        (Some(p), None) => p.1,
        (None, Some(p)) => p.1,
        (None, None) => 0.0,
    }
}

/// A place on a path of `(from, to)` points, by its first or, turned `back`, by its second; beyond the ends it goes
/// on a frame for a frame.
fn place(path: &[(f64, f64)], x: f64, back: bool) -> f64 {
    let turned = |p: (f64, f64)| if back { (p.1, p.0) } else { p };
    let i = path.partition_point(|p| turned(*p).0 <= x);
    let (Some(a), Some(b)) = (i.checked_sub(1).map(|k| turned(path[k])), path.get(i).map(|p| turned(*p))) else {
        let end = turned(if i == 0 { path[0] } else { path[path.len() - 1] });
        return end.1 + x - end.0;
    };
    a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0).max(1e-9)
}

/// Frames between two places the pitch is read at while it glides.
const GLIDE: f64 = 480.0;
/// The share of the way between two hits that may be played as it was; the rest takes up the stretch.
const KEPT: f64 = 0.7;
/// How much louder a pitch is after a hit than before for the hit to be what is heard there.
const NEW: f32 = 4.0;

/// A stretch about a hit that is played as it was recorded, from one place to another of what comes out.
#[derive(Clone, Copy, Debug)]
struct Pin {
    hit: f64,
    from: f64,
    to: f64,
}

/// `path` bent so that about each of `hits` it goes a frame for a frame, up to `reach` before and after.
fn pinned(path: &[(f64, f64)], hits: &[usize], reach: f64) -> (Vec<(f64, f64)>, Vec<Pin>) {
    let end = path[path.len() - 1];
    let own: Vec<(f64, f64)> =
        hits.iter().map(|h| *h as f64).filter(|h| *h < end.0).map(|h| (h, place(path, h, false))).collect();
    // What two neighbours may keep between them.
    let room = |a: (f64, f64), b: (f64, f64)| (b.0 - a.0).min(b.1 - a.1).max(0.0) * KEPT * 0.5;
    let mut out = vec![path[0]];
    let mut pins = Vec::with_capacity(own.len());
    let mut knots = path[1..].iter().copied().peekable();
    let ahead = |out: &[(f64, f64)], p: (f64, f64)| out.last().is_none_or(|l| p.0 > l.0 + 1e-6 && p.1 > l.1 + 1e-6);
    for (i, &h) in own.iter().enumerate() {
        let before = i.checked_sub(1).map_or((h.0 - path[0].0).min(h.1 - path[0].1), |k| room(own[k], h));
        let after = own.get(i + 1).map_or_else(|| room(h, end), |n| room(h, *n));
        let (before, after) = (before.clamp(0.0, reach), after.clamp(0.0, reach));
        let (a, b) = ((h.0 - before, h.1 - before), (h.0 + after, h.1 + after));
        while let Some(k) = knots.next_if(|k| k.0 < b.0) {
            if k.0 < a.0 - 1.0 && k.1 < a.1 - 1.0 && ahead(&out, k) {
                out.push(k);
            }
        }
        for p in [a, b] {
            if ahead(&out, p) {
                out.push(p);
            }
        }
        pins.push(Pin { hit: h.0, from: a.1, to: b.1 });
    }
    for k in knots {
        if ahead(&out, k) {
            out.push(k);
        }
    }
    // The end is the end, whatever was kept before it.
    if out.last() != Some(&end) {
        while out.len() > 1 && out.last().is_some_and(|l| l.0 >= end.0 || l.1 >= end.1) {
            out.pop();
        }
        out.push(end);
    }
    (out, pins)
}

/// Windows of one length taken apart and put together again.
struct Looks {
    n: usize,
    there: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
    window: Vec<f32>,
    time: Vec<f32>,
    scratch: Vec<Complex32>,
}

impl Looks {
    fn new(n: usize) -> Looks {
        let mut plan = RealFftPlanner::<f32>::new();
        let (there, back) = (plan.plan_fft_forward(n), plan.plan_fft_inverse(n));
        let scratch = there.get_scratch_len().max(back.get_scratch_len());
        let turn = std::f32::consts::TAU / n as f32;
        Looks {
            n,
            window: (0..n).map(|i| 0.5 - 0.5 * (i as f32 * turn).cos()).collect(),
            time: vec![0.0; n],
            scratch: vec![Complex32::default(); scratch],
            there,
            back,
        }
    }

    /// The spectrum of the window of `x` about frame `mid`; what lies outside the sound is silence.
    fn at(&mut self, x: &[f32], mid: isize, out: &mut [Complex32]) {
        let start = mid - (self.n / 2) as isize;
        let from = start.clamp(0, x.len() as isize) as usize;
        let to = (start + self.n as isize).clamp(from as isize, x.len() as isize) as usize;
        self.time.fill(0.0);
        let skip = (from as isize - start).max(0) as usize;
        if to > from {
            for ((t, x), w) in self.time[skip..].iter_mut().zip(&x[from..to]).zip(&self.window[skip..]) {
                *t = x * w;
            }
        }
        // The lengths are the plan's own, which is all it could fail on.
        let _ = self.there.process_with_scratch(&mut self.time, out, &mut self.scratch);
    }

    /// Adds `spec` to `out` about frame `mid`, `scale` times as loud.
    fn put(&mut self, spec: &mut [Complex32], out: &mut [f32], mid: isize, scale: f32) {
        (spec[0].im, spec[self.n / 2].im) = (0.0, 0.0);
        let _ = self.back.process_with_scratch(spec, &mut self.time, &mut self.scratch);
        let start = mid - (self.n / 2) as isize;
        let skip = (-start).clamp(0, self.n as isize) as usize;
        let from = (start.max(0) as usize).min(out.len());
        for ((o, t), w) in out[from..].iter_mut().zip(&self.time[skip..]).zip(&self.window[skip..]) {
            *o += t * w * scale;
        }
    }
}

/// The outline of a spectrum's levels, for vowels to be moved by.
struct Outline {
    /// Bins from one overtone to the next, or a little more.
    wide: usize,
    top: Vec<f32>,
    sums: Vec<f32>,
    line: Vec<f32>,
}

impl Outline {
    fn new(bins: usize, wide: usize) -> Outline {
        Outline { wide: wide.max(1), top: vec![0.0; bins], sums: vec![0.0; bins + 1], line: vec![0.0; bins] }
    }

    /// Reads the outline of `power`: over the overtones' tops, smoothed twice.
    fn read(&mut self, power: &[f32]) {
        let (n, half) = (power.len(), self.wide.div_ceil(2));
        // The loudest within reach, block by block forwards and back: two looks a bin however wide it is.
        let block = 2 * half + 1;
        let (ahead, behind) = (&mut self.top, &mut self.line);
        for k in 0..n {
            ahead[k] = if k % block == 0 { power[k] } else { ahead[k - 1].max(power[k]) };
        }
        for k in (0..n).rev() {
            behind[k] = if k + 1 == n || (k + 1) % block == 0 { power[k] } else { behind[k + 1].max(power[k]) };
        }
        for k in 0..n {
            self.sums[k] = behind[k.saturating_sub(half)].max(ahead[(k + half).min(n - 1)]).sqrt();
        }
        self.top.copy_from_slice(&self.sums[..n]);
        for _ in 0..2 {
            let mut sum = 0.0;
            self.sums[0] = 0.0;
            for (k, v) in self.top.iter().enumerate() {
                sum += v;
                self.sums[k + 1] = sum;
            }
            for (k, l) in self.top.iter_mut().enumerate() {
                let (a, b) = (k.saturating_sub(half), (k + half + 1).min(n));
                *l = (self.sums[b] - self.sums[a]) / (b - a) as f32;
            }
        }
        // Far under the loudest it is taken to be level: nothing is made of silence.
        let floor = self.top.iter().fold(0.0f32, |m, v| m.max(*v)) * 1e-3 + 1e-9;
        self.line.iter_mut().zip(&self.top).for_each(|(l, t)| *l = t + floor);
    }

    /// How much louder bin `k` is to be for the outline to stand `by` times as high as it did.
    fn gain(&self, k: usize, by: f32) -> f32 {
        let at = (k as f32 / by).min((self.line.len() - 1) as f32);
        let i = at as usize;
        let next = self.line[(i + 1).min(self.line.len() - 1)];
        ((self.line[i] + (next - self.line[i]) * (at - i as f32)) / self.line[k]).clamp(0.05, 20.0)
    }
}

/// Bins from one overtone to the next in `s`, a little over; for a sound with no one note, 200 Hz.
fn apart(s: &Sample, n: usize) -> usize {
    let mut keys: Vec<u8> = pitch::tune(s).iter().map(|t| t.key).collect();
    keys.sort_unstable();
    let hz = keys.get(keys.len() * 3 / 4).map_or(180.0, |k| 440.0 * 2f32.powf((f32::from(*k) - 69.0) / 12.0));
    (1.1 * hz.clamp(80.0, 800.0) * n as f32 / s.rate).round() as usize
}

impl Warp {
    /// `s` in its new time and pitch.
    pub fn run(&self, s: &Sample) -> Sample {
        let silence = |n: usize| Sample { rate: s.rate, left: vec![0.0; n], right: vec![0.0; n] };
        let Some(&(_, long)) = self.map.last().filter(|_| self.map.len() > 1 && !s.is_empty()) else {
            return silence(0);
        };
        let long = long.round().max(0.0) as usize;
        let glides = self.pitch.windows(2).any(|w| w[0].1 != w[1].1);
        let turned = |at: f64| 2f64.powf(f64::from(self.semis(at)) / 12.0);
        let still = !glides && turned(0.0) == 1.0;
        // A higher pitch is a longer sound read faster: what comes out of the stretch, by the frame of the sound
        // and by the frame of the whole.
        let mut stretch = vec![self.map[0]];
        let mut read = vec![(self.map[0].1, self.map[0].1)];
        for w in self.map.windows(2) {
            let (a, b) = (w[0], w[1]);
            let steps = if glides { ((b.0 - a.0) / GLIDE).ceil().max(1.0) as usize } else { 1 };
            for k in 1..=steps {
                let t = k as f64 / steps as f64;
                let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                let was = stretch[stretch.len() - 1];
                let from = read[read.len() - 1].0;
                let u = was.1 + (y - from) * (turned(was.0) + turned(x)) * 0.5;
                stretch.push((x, u));
                read.push((y, u));
            }
        }
        let made = self.vocode(s, &stretch);
        if still {
            let mut out = made;
            out.left.resize(long, 0.0);
            out.right.resize(long, 0.0);
            return out;
        }
        let both = [&made.left[..], &made.right[..]];
        let [left, right] = if glides {
            sinc::along(both, |i| place(&read, i as f64, false), long)
        } else {
            sinc::whole(both, turned(0.0), long)
        };
        Sample { rate: s.rate, left, right }
    }

    /// The sound with its time bent along `path`, its pitch as it was.
    fn vocode(&self, s: &Sample, path: &[(f64, f64)]) -> Sample {
        let n = ((s.rate * self.kind.window() / 256.0).round() as usize * 256).max(256);
        let (hop, bins) = (n / 4, n / 2 + 1);
        let hits = self.kind.hits().map_or_else(Vec::new, |sense| Onsets::find(s).at(sense));
        let (path, pins) = pinned(path, &hits, n as f64 * 0.5);
        let long = path[path.len() - 1].1.ceil().max(1.0) as usize;
        let mut looks = Looks::new(n);
        let sides = [&s.left[..], &s.right[..]];
        let two = s.left != s.right;
        let count = if two { 2 } else { 1 };
        let blank = || [vec![Complex32::default(); bins], vec![Complex32::default(); bins]];
        // This window, the last one, and the one a hop of the sound before this.
        let (mut now, mut last, mut before) = (blank(), blank(), blank());
        let mut spec = vec![Complex32::default(); bins];
        // How far each pitch is turned from how it was recorded, the same for both sides.
        let mut turns = vec![Complex32::new(1.0, 0.0); bins];
        let (mut power, mut loud) = (vec![0.0f32; bins], vec![0.0f32; bins]);
        let mut peaks: Vec<(usize, Complex32)> = Vec::with_capacity(bins / 2);
        let mut outline = self.vowels.map(|v| (v, Outline::new(bins, apart(s, n))));
        let mut out = [vec![0.0f32; long], vec![0.0f32; if two { long } else { 0 }]];
        // Hann in and out, four deep, sums to one and a half.
        let scale = 1.0 / (1.5 * n as f32);
        let mut was: Option<isize> = None;
        let (mut pin, mut inside) = (0, None);
        let mut mid = -(n as isize / 2);
        while mid < (long + n / 2) as isize {
            // A hair over the half, so a frame for a frame is not once two and once none.
            let at = (place(&path, mid as f64, true) + 0.5 + 1e-6).floor() as isize;
            for c in 0..count {
                looks.at(sides[c], at, &mut now[c]);
            }
            power.fill(0.0);
            for side in &now[..count] {
                power.iter_mut().zip(side).for_each(|(p, x)| *p += x.norm_sqr());
            }
            while pins.get(pin).is_some_and(|p| mid as f64 > p.to) {
                pin += 1;
            }
            let held = pins.get(pin).filter(|p| mid as f64 >= p.from - 0.5).map(|p| p.hit as isize);
            let follows = was == Some(at - hop as isize);
            if was.is_some() && !(follows && held.is_some() && held == inside) {
                tops(&power, &mut peaks);
                if follows {
                    // Each goes on as it is turned already.
                    peaks.iter_mut().for_each(|(k, t)| *t = turns[*k]);
                } else {
                    for c in 0..count {
                        looks.at(sides[c], at - hop as isize, &mut before[c]);
                    }
                    for (k, t) in &mut peaks {
                        // Where it was let go, less where it was here a hop ago: it goes on from the one as from
                        // the other.
                        let to: Complex32 = (0..count).map(|c| last[c][*k] * before[c][*k].conj()).sum();
                        let size = to.norm_sqr().sqrt();
                        *t = if size > 1e-20 { turns[*k] * to / size } else { turns[*k] };
                    }
                }
                spread(&power, &peaks, &mut turns);
            }
            if let Some(hit) = held.filter(|_| held != inside) {
                // What the hit brings starts as it was recorded; what sounds on through it goes on.
                loud.fill(0.0);
                for c in 0..count {
                    looks.at(sides[c], hit + n as isize / 4, &mut before[c]);
                    loud.iter_mut().zip(&before[c]).for_each(|(l, x)| *l += x.norm_sqr());
                    looks.at(sides[c], hit - n as isize / 2, &mut before[c]);
                }
                for (k, turn) in turns.iter_mut().enumerate() {
                    let quiet: f32 = before[..count].iter().map(|b| b[k].norm_sqr()).sum();
                    if self.kind == Kind::Drums || loud[k] > quiet * NEW {
                        *turn = Complex32::new(1.0, 0.0);
                    }
                }
            }
            inside = held;
            let by = outline.as_mut().map(|(v, o)| {
                o.read(&power);
                // Read faster afterwards, the outline will rise with the pitch: it is brought down as far first.
                2f32.powf((*v - self.semis(at as f64)) / 12.0)
            });
            for c in 0..count {
                spec.iter_mut().zip(&now[c]).zip(&turns).for_each(|((y, x), t)| *y = x * t);
                if let (Some(by), Some((_, o))) = (by, &outline) {
                    spec.iter_mut().enumerate().for_each(|(k, y)| *y *= o.gain(k, by));
                }
                looks.put(&mut spec, &mut out[c], mid, scale);
            }
            std::mem::swap(&mut now, &mut last);
            was = Some(at);
            mid += hop as isize;
        }
        let [left, right] = out;
        let right = if two { right } else { left.clone() };
        Sample { rate: s.rate, left, right }
    }
}

/// The bins louder than two to either side.
fn tops(power: &[f32], out: &mut Vec<(usize, Complex32)>) {
    out.clear();
    let near = |k: usize, by: isize| k.checked_add_signed(by).and_then(|i| power.get(i)).copied().unwrap_or(0.0);
    for (k, &p) in power.iter().enumerate() {
        if p > near(k, -1) && p >= near(k, 1) && p > near(k, -2) && p >= near(k, 2) {
            out.push((k, Complex32::default()));
        }
    }
}

/// Every bin turned as the peak it belongs to, up to the quietest between two.
fn spread(power: &[f32], peaks: &[(usize, Complex32)], turns: &mut [Complex32]) {
    let mut from = 0;
    for (i, (k, turn)) in peaks.iter().enumerate() {
        let to = peaks.get(i + 1).map_or(power.len(), |next| {
            (k + 1..next.0).min_by(|a, b| power[*a].total_cmp(&power[*b])).unwrap_or(next.0)
        });
        turns[from..to].fill(*turn);
        from = to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const RATE: f32 = 48_000.0;

    fn tone(hz: f32, n: usize, level: f32) -> Vec<f32> {
        (0..n)
            .map(|i| (f64::from(hz) * i as f64 / f64::from(RATE) * std::f64::consts::TAU).sin() as f32 * level)
            .collect()
    }

    /// The level of `x` at `hz` and of all else, in dB.
    fn split(x: &[f32], hz: f32) -> (f32, f32) {
        let (mut a, mut b, mut all) = (0.0f64, 0.0f64, 0.0f64);
        let mut norm = 0.0f64;
        for (i, v) in x.iter().enumerate() {
            let w = 0.5 - 0.5 * (f64::from(TAU) * i as f64 / x.len() as f64).cos();
            let (sin, cos) = (std::f64::consts::TAU * f64::from(hz) * i as f64 / f64::from(RATE)).sin_cos();
            let v = f64::from(*v);
            (a, b) = (a + v * w * cos, b + v * w * sin);
            all += v * v * w * w;
            norm += w * w;
        }
        let sum = x.len() as f64 * 0.5;
        let (a, b) = (2.0 * a / sum, 2.0 * b / sum);
        let own = (a * a + b * b) * 0.5;
        let db = |p: f64| 10.0 * p.max(1e-12).log10() as f32;
        (db(own), db(all / norm - own))
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn left_as_it_is_it_is_the_same_sound() {
        let mut noise = crate::dsp::Noise::default();
        let mut side = || (0..30_000).map(|_| noise.white() * 0.3).collect::<Vec<f32>>();
        let s = Sample::stereo(RATE, side(), side());
        for kind in Kind::ALL {
            let out = Warp::even(kind, s.len(), 1.0, 0.0).run(&s);
            let off = out.left.iter().zip(&s.left).chain(out.right.iter().zip(&s.right));
            let worst = off.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(out.len() == s.len() && worst < 1e-3, "{}: {worst}", kind.name());
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_tone_stays_clean_at_any_length_and_its_sides_stay_together() {
        let left = tone(440.0, 48_000, 0.5);
        let right: Vec<f32> = left.iter().map(|x| x * -0.5).collect();
        let s = Sample::stereo(RATE, left, right);
        for kind in Kind::ALL {
            for ratio in [0.6, 1.37, 3.0] {
                let out = Warp::even(kind, s.len(), ratio, 0.0).run(&s);
                assert_eq!(out.len(), (48_000.0 * ratio).round() as usize);
                let mid = out.len() / 4..out.len() * 3 / 4;
                let (own, rest) = split(&out.left[mid.clone()], 440.0);
                assert!((own + 9.03).abs() < 0.5 && rest < -50.0, "{} by {ratio}: {own} over {rest}", kind.name());
                let apart = mid.map(|i| (out.left[i] * -0.5 - out.right[i]).abs()).fold(0.0, f32::max);
                assert!(apart < 1e-3, "{} by {ratio}: {apart}", kind.name());
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_pitch_moves_and_glides_at_the_same_length() {
        let s = Sample::mono(RATE, tone(440.0, 48_000, 0.5));
        let out = Warp::even(Kind::Music, s.len(), 1.0, 7.0).run(&s);
        let (own, rest) = split(&out.left[12_000..36_000], 440.0 * 2f32.powf(7.0 / 12.0));
        assert!(out.len() == 48_000 && (own + 9.03).abs() < 0.5 && rest < -45.0, "{own} over {rest}");
        let glide =
            Warp { pitch: vec![(16_000.0, 0.0), (32_000.0, 12.0)], ..Warp::even(Kind::Music, 48_000, 1.0, 0.0) };
        let out = glide.run(&s);
        assert_eq!(out.len(), 48_000);
        for (at, hz) in [(2_000..14_000, 440.0), (35_000..46_000, 880.0)] {
            let (own, rest) = split(&out.left[at], hz);
            assert!((own + 9.03).abs() < 0.7 && rest < -35.0, "{hz}: {own} over {rest}");
        }
    }

    /// Hits that rise at once and fall away, over a quiet bed.
    fn hits(at: &[usize], n: usize) -> Sample {
        let mut noise = crate::dsp::Noise::default();
        let mut x: Vec<f32> = (0..n).map(|_| noise.white() * 0.0005).collect();
        for &a in at {
            for i in 0..6_000.min(n - a) {
                x[a + i] += noise.white() * 0.7 * (-(i as f32) / 900.0).exp();
            }
        }
        Sample::mono(RATE, x)
    }

    fn level(x: &[f32]) -> f32 {
        10.0 * (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).max(1e-12).log10()
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_hit_lands_in_its_place_as_sharp_as_it_was() {
        let s = hits(&[9_600, 21_600, 33_600], 48_000);
        for kind in [Kind::Drums, Kind::Music, Kind::Voice] {
            for ratio in [0.75, 1.5, 2.0] {
                let out = Warp::even(kind, s.len(), ratio, 0.0).run(&s);
                for hit in [9_600.0, 21_600.0, 33_600.0] {
                    let at = (hit * ratio) as usize;
                    let (before, after) = (level(&out.left[at - 700..at - 100]), level(&out.left[at..at + 400]));
                    let want = level(&s.left[hit as usize..hit as usize + 400]);
                    assert!((after - want).abs() < 1.5, "{} by {ratio}: {after}, was {want}", kind.name());
                    assert!(before < after - 25.0, "{} by {ratio}: heard before it, {before}", kind.name());
                }
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_place_comes_out_where_the_map_puts_it() {
        let s = hits(&[9_600, 21_600, 33_600], 48_000);
        let map =
            vec![(0.0, 0.0), (9_600.0, 12_000.0), (21_600.0, 24_000.0), (33_600.0, 30_000.0), (48_000.0, 48_000.0)];
        let out = Warp { map, ..Warp::even(Kind::Drums, 48_000, 1.0, 0.0) }.run(&s);
        assert_eq!(out.len(), 48_000);
        let found = Onsets::find(&out).at(0.5);
        assert_eq!(found.len(), 3, "{found:?}");
        for (f, w) in found.iter().zip([12_000usize, 24_000, 30_000]) {
            assert!(f.abs_diff(w) < 60, "{found:?}");
        }
    }

    /// A voice of overtones of `hz` through two formants.
    fn vowel(hz: f32, n: usize) -> Vec<f32> {
        let mut x = vec![0.0; n];
        for k in 1..60 {
            let f = hz * k as f32;
            let hill = |at: f32| (-((f - at) / 180.0).powi(2)).exp();
            let g = 0.2 * (hill(700.0) + 0.6 * hill(1_900.0)) + 0.001;
            x.iter_mut().zip(tone(f, n, g)).for_each(|(a, b)| *a += b);
        }
        x
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn the_vowels_stay_when_the_note_moves_and_move_when_it_stays() {
        let s = Sample::mono(RATE, vowel(150.0, 48_000));
        let strongest = |x: &Sample, hz: f32| {
            let all = (1..14).map(|k| (hz * k as f32, split(&x.left[12_000..36_000], hz * k as f32).0));
            all.max_by(|a, b| a.1.total_cmp(&b.1)).unwrap().0
        };
        let up = 2f32.powf(5.0 / 12.0);
        let even = Warp::even(Kind::Voice, s.len(), 1.0, 5.0);
        let tape = strongest(&even.run(&s), 150.0 * up);
        assert!((tape - 700.0 * up).abs() < 130.0, "with the pitch: {tape}");
        let kept = strongest(&Warp { vowels: Some(0.0), ..even }.run(&s), 150.0 * up);
        assert!((kept - 700.0).abs() < 130.0, "where it was: {kept}");
        let deep = Warp { vowels: Some(-5.0), ..Warp::even(Kind::Voice, s.len(), 1.0, 0.0) };
        let deep = strongest(&deep.run(&s), 150.0);
        assert!((deep - 700.0 / up).abs() < 110.0, "a larger throat, the same note: {deep}");
    }

    #[test]
    fn nothing_in_nothing_out() {
        let none = Sample::mono(RATE, Vec::new());
        assert!(Warp::even(Kind::Music, 0, 2.0, 3.0).run(&none).is_empty());
        let short = Sample::mono(RATE, vec![0.5; 40]);
        assert_eq!(Warp::even(Kind::Drums, 40, 2.0, 3.0).run(&short).len(), 80);
    }

    /// How long five minutes of stereo take; run with `--profile ci -- --ignored --nocapture speed_of`.
    #[test]
    #[ignore = "measures"]
    fn speed_of_a_stretch() {
        let mut noise = crate::dsp::Noise::default();
        let mut side = || (0..48_000 * 300).map(|i| (i as f32 * 0.03).sin() * 0.4 + noise.white() * 0.05).collect();
        let s = Sample::stereo(RATE, side(), side());
        for kind in Kind::ALL {
            for (vowels, semis) in [(None, 0.0), (Some(0.0), 3.0)] {
                let at = std::time::Instant::now();
                let out = Warp { vowels, ..Warp::even(kind, s.len(), 1.1, semis) }.run(&s);
                println!("{} {semis:+}: {:.2} s for {} frames", kind.name(), at.elapsed().as_secs_f32(), out.len());
            }
        }
    }
}
