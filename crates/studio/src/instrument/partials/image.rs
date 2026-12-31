//! A sound taken apart into its partials: how loud each is and where it lies, a hundred times a second. Played from
//! this, its length, its pitch and the size of what made it are three knobs that leave one another alone.

use std::sync::{Arc, Mutex, Weak};

use realfft::RealFftPlanner;

use super::patch::PARTIALS;
use crate::instrument::knobs::seconds;
use crate::sample::Sample;

/// Frames a second, and the longest sound taken in.
const FRAMES: f32 = 100.0;
const MOST: f32 = 60.0;
/// What a sound with no one note in it is taken apart around: low, so its partials lie close.
const PLAIN: f32 = 65.406;

/// One partial of a frame: its loudness, and its pitch as times the root's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Partial {
    pub level: f32,
    pub times: f32,
}

pub struct Image {
    /// The key it plays at as it was.
    pub root: f32,
    frames: Vec<[Partial; PARTIALS]>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} frames of partials", self.frames.len())
    }
}

/// Those made lately, by the sample each is of: a song is built anew for every note drawn, and this takes a while.
type Made = Mutex<Vec<(Weak<Sample>, Option<Arc<Image>>)>>;

impl Image {
    /// `s` taken apart, or as it was the last time while that sample is still about.
    pub fn of(s: &Arc<Sample>) -> Option<Arc<Self>> {
        static MADE: Made = Mutex::new(Vec::new());
        let mut made = MADE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        made.retain(|m| m.0.strong_count() > 0);
        if let Some(m) = made.iter().find(|m| std::ptr::eq(m.0.as_ptr(), Arc::as_ptr(s))) {
            return m.1.clone();
        }
        let image = Self::new(s).map(Arc::new);
        made.push((Arc::downgrade(s), image.clone()));
        image
    }

    /// Takes `s` apart; none for one too short to hear a pitch in.
    pub fn new(s: &Sample) -> Option<Self> {
        let rate = s.rate;
        // Long enough to tell the partials of a low voice apart.
        let window = ((rate * 0.075) as usize).next_power_of_two();
        let len = s.len().min((MOST * rate) as usize);
        if len < window / 2 || !(8000.0..=400_000.0).contains(&rate) {
            return None;
        }
        let root_hz = crate::pitch::note(s, 0, len).map_or(PLAIN, crate::dsp::key_to_hz).clamp(30.0, 2000.0);
        let mono = |i: isize| {
            let i = usize::try_from(i).ok().filter(|i| *i < len);
            i.map_or(0.0, |i| (s.left[i] + s.right[i]) * 0.5)
        };
        let hann: Vec<f32> =
            (0..window).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / window as f32).cos()).collect();
        let plan = RealFftPlanner::<f32>::new().plan_fft_forward(window);
        let (mut x, mut bins) = (plan.make_input_vec(), plan.make_output_vec());
        let mut scratch = plan.make_scratch_vec();
        let mut size = vec![0.0f32; bins.len()];
        // Hann's window halves a tone, and a tone's bin holds half the window's length of it.
        let scale = 4.0 / window as f32;
        let per = rate / window as f32;
        let count = (len as f32 / rate * FRAMES).ceil() as usize + 1;
        let mut frames = Vec::with_capacity(count);
        let mut now = root_hz;
        for f in 0..count {
            let middle = (f as f32 / FRAMES * rate) as isize;
            for (i, (x, w)) in x.iter_mut().zip(&hann).enumerate() {
                *x = mono(middle + i as isize - window as isize / 2) * w;
            }
            // Only sizes that do not fit fail, and these are made to.
            let _ = plan.process_with_scratch(&mut x, &mut bins, &mut scratch);
            for (s, b) in size.iter_mut().zip(&bins) {
                *s = b.norm() * scale;
            }
            // The strongest place between two pitches: its loudness and its pitch, read between the bins.
            let peak = |from: f32, to: f32| {
                let (a, b) = (((from / per).ceil() as usize).max(1), ((to / per).floor() as usize).min(size.len() - 2));
                let k = (a..=b).max_by(|&i, &j| size[i].total_cmp(&size[j]))?;
                let [l, m, r] = [k - 1, k, k + 1].map(|i| (size[i] + 1e-9).ln());
                let bend = l - 2.0 * m + r;
                let off = if bend < -1e-6 { (0.5 * (l - r) / bend).clamp(-0.5, 0.5) } else { 0.0 };
                Some(((m - 0.25 * (l - r) * off).exp(), (k as f32 + off) * per))
            };
            // A voice wavers: its note is followed by its lowest partials before the upper ones are looked for.
            let (mut sum, mut weight) = (0.0, 0.0);
            for h in 1..=6 {
                let at = now * h as f32;
                if let Some((level, hz)) = peak(at * 0.97 - per * 0.5, at * 1.03 + per * 0.5) {
                    (sum, weight) = (sum + level * hz / h as f32, weight + level);
                }
            }
            if weight > 1e-4 {
                now += (sum / weight - now).clamp(-0.03 * now, 0.03 * now);
                now = now.clamp(root_hz * 0.75, root_hz * 1.33);
            }
            frames.push(std::array::from_fn(|h| {
                let at = now * (h + 1) as f32;
                let plain = Partial { level: 0.0, times: (h + 1) as f32 };
                if at > rate * 0.48 {
                    return plain;
                }
                let found = peak(at - now * 0.5, at + now * 0.5).filter(|p| p.0 > 1e-5);
                found.map_or(plain, |(level, hz)| Partial { level, times: hz / root_hz })
            }));
        }
        // As loud as the shapes it stands beside.
        let loudest = frames.iter().map(|f| f.iter().map(|p| p.level * p.level).sum::<f32>()).fold(0.0, f32::max);
        if loudest < 1e-9 {
            return None;
        }
        let even = (0.5 / loudest).sqrt();
        frames.iter_mut().flatten().for_each(|p| p.level *= even);
        Some(Self { root: 69.0 + 12.0 * (root_hz / 440.0).log2(), frames })
    }

    /// Frames along it that a second is.
    pub const fn per_second() -> f32 {
        FRAMES
    }

    /// The last place in it.
    pub fn end(&self) -> f32 {
        (self.frames.len() - 1) as f32
    }

    /// The two frames about `at`, and how far it is from the first to the second.
    pub fn read(&self, at: f32) -> (&[Partial; PARTIALS], &[Partial; PARTIALS], f32) {
        let last = self.frames.len() - 1;
        let a = (at.max(0.0) as usize).min(last);
        (&self.frames[a], &self.frames[(a + 1).min(last)], (at - a as f32).clamp(0.0, 1.0))
    }
}

/// The level of a frame between partials: at `times` the root, by what lies either side.
#[inline]
pub fn between(frame: &[Partial; PARTIALS], times: f32) -> f32 {
    let x = (times - 1.0).clamp(0.0, (PARTIALS - 1) as f32);
    let k = (x as usize).min(PARTIALS - 2);
    if times > PARTIALS as f32 {
        return 0.0;
    }
    frame[k].level + (frame[k + 1].level - frame[k].level) * (x - k as f32)
}

/// Seconds a lag knob stands for: half its travel is a fifth of a second.
pub fn lag(t: f32) -> f32 {
    seconds(t) * 0.16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(rate: f32, secs: f32, f: impl Fn(f32) -> f32) -> Sample {
        Sample::mono(rate, (0..(rate * secs) as usize).map(|i| f(i as f32 / rate)).collect())
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_tone_is_taken_apart_into_the_partials_it_was_made_of() {
        let hz = 220.0;
        let parts = [(1.0, 0.4), (2.0, 0.2), (5.0, 0.1)];
        let s = made(44_100.0, 1.0, |t| {
            parts.iter().map(|(h, a)| a * (std::f32::consts::TAU * hz * h * t).sin()).sum::<f32>()
        });
        let i = Image::new(&s).expect("it has a pitch");
        assert!((i.root - 57.0).abs() < 0.05, "{}", i.root);
        let (f, _, _) = i.read(50.0);
        for (h, a) in parts {
            let p = f[h as usize - 1];
            assert!((p.level / f[0].level - a / 0.4).abs() < 0.03, "{h}: {p:?}");
            assert!((p.times - h).abs() < 0.01, "{h}: {p:?}");
        }
        assert!(f[2].level < f[0].level * 0.02, "{:?}", f[2]);
        assert!((between(f, 1.5) - (f[0].level + f[1].level) * 0.5).abs() < 1e-4);
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_wavering_voice_is_followed_and_silence_is_nothing() {
        // Six wavers a second, half a semitone either way: its tenth partial moves by more than its own pitch.
        let s = made(48_000.0, 1.5, |t| {
            let turn =
                200.0 * t + 200.0 * 0.03 / (std::f32::consts::TAU * 6.0) * (std::f32::consts::TAU * 6.0 * t).sin();
            (1..=12).map(|h| (std::f32::consts::TAU * turn * h as f32).sin() / h as f32).sum::<f32>() * 0.3
        });
        let i = Image::new(&s).unwrap();
        let most = |h: usize| {
            let all = (20..120).map(|f| i.read(f as f32).0[h - 1].times / h as f32);
            all.fold((f32::MAX, 0.0f32), |(a, b), v| (a.min(v), b.max(v)))
        };
        let ((a1, b1), (a10, b10)) = (most(1), most(10));
        assert!(b1 / a1 > 1.03 && (b1 / a1 - b10 / a10).abs() < 0.02, "{a1} {b1}, {a10} {b10}");
        assert!(Image::new(&made(48_000.0, 1.0, |_| 0.0)).is_none());
        let s = Arc::new(s);
        let (a, b) = (Image::of(&s).unwrap(), Image::of(&s).unwrap());
        assert!(Arc::ptr_eq(&a, &b), "taken apart once");
        assert!(Image::new(&made(48_000.0, 0.01, |t| t)).is_none());
    }
}
