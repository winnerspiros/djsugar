//! Hears the note a sound plays: how alike a stretch of it is to itself a little later, for every "little later"
//! at once (one FFT there and one back a window), read at the first lag nearly as alike as the best. That gives a
//! sample its root key, and a hummed or played tune its notes one after another.

use std::sync::Arc;

use realfft::num_complex::Complex32;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

use crate::sample::Sample;

/// The highest note listened for, in Hertz (C8); the lowest is two turns of it in a window, near A0.
const HIGH: f32 = 4200.0;
/// What is compared lies between these, in Hertz.
const LOWEST: f32 = 20.0;
const TOP: f32 = 5000.0;
/// Seconds a window is at least; it is the next power of two in frames.
const WINDOW: f32 = 0.07;
/// How alike to the best lag the first one taken has to be: under 1 so an octave below is not taken for the note.
const FIRST: f32 = 0.9;
/// How alike to itself a window has to be for a note to be heard in it, 1 being a sound that repeats exactly.
const CLEAR: f32 = 0.8;
/// A window quieter than this share of the loudest is not listened to.
const QUIET: f32 = 0.05;
/// The mean square under which a window is silence.
const SILENCE: f32 = 1e-8;
/// Seconds of a sample listened to for its one note.
const MOST: f32 = 12.0;
/// Seconds between two looks at a tune.
const STEP: f32 = 0.01;
/// Looks a tune has to stay on a new note before it is one, looks of silence that end a note, and the shortest note.
const SETTLE: usize = 3;
const REST: usize = 3;
const SHORTEST: usize = 6;
/// Seconds at most of the window a pitch that moves is followed by.
const QUICK: f32 = 0.045;
/// Semitones a note may wander from its key and still be that note.
const WANDER: f32 = 0.7;
/// A note said again without a rest: its level falls to this share of its loudest and comes back to twice that.
const DIP: f32 = 0.4;

/// What one window sounds like.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    /// Its note as a MIDI key, cents after the point; none when no one note is clear in it.
    pub key: Option<f32>,
    /// Its level, as the root of its mean square.
    pub level: f32,
}

/// A note of a tune, in frames of the sound it was heard in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sung {
    pub from: usize,
    pub to: usize,
    pub key: u8,
    /// 0 to 1, 1 for the loudest note of the tune.
    pub level: f32,
}

/// Listens to windows of one length at one rate, keeping its tables from window to window.
pub struct Ear {
    rate: f32,
    window: usize,
    there: Arc<dyn RealToComplex<f32>>,
    back: Arc<dyn ComplexToReal<f32>>,
    time: Vec<f32>,
    spectrum: Vec<Complex32>,
    scratch: Vec<Complex32>,
    squares: Vec<f32>,
}

impl std::fmt::Debug for Ear {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ear").field("rate", &self.rate).field("window", &self.window).finish_non_exhaustive()
    }
}

fn key_of(hz: f32) -> f32 {
    69.0 + 12.0 * (hz / 440.0).log2()
}

fn hz_of(key: f32) -> f32 {
    440.0 * 2f32.powf((key - 69.0) / 12.0)
}

impl Ear {
    /// An ear for sounds at `rate`, with windows no longer than `most` frames.
    pub fn new(rate: f32, most: usize) -> Option<Self> {
        let mut window = ((rate * WINDOW) as usize).next_power_of_two();
        while window > most {
            window /= 2;
        }
        if window < 256 {
            return None;
        }
        let mut plan = RealFftPlanner::<f32>::new();
        let (there, back) = (plan.plan_fft_forward(window * 2), plan.plan_fft_inverse(window * 2));
        let scratch = there.get_scratch_len().max(back.get_scratch_len());
        Some(Self {
            rate,
            window,
            time: vec![0.0; window * 2],
            spectrum: vec![Complex32::default(); window + 1],
            scratch: vec![Complex32::default(); scratch],
            squares: vec![0.0; window],
            there,
            back,
        })
    }

    /// Frames a window holds.
    pub fn window(&self) -> usize {
        self.window
    }

    /// What `sound` (a window long) sounds like.
    pub fn look(&mut self, sound: &[f32]) -> Look {
        let w = self.window;
        let sound = &sound[..w];
        let mean = sound.iter().sum::<f32>() / w as f32;
        let mut power = 0.0;
        for ((t, q), x) in self.time.iter_mut().zip(&mut self.squares).zip(sound) {
            *t = x - mean;
            *q = *t * *t;
            power += *q;
        }
        let level = (power / w as f32).sqrt();
        if power < SILENCE * w as f32 {
            return Look { key: None, level };
        }
        self.time[w..].fill(0.0);
        let _ = self.there.process_with_scratch(&mut self.time, &mut self.spectrum, &mut self.scratch);
        // Only what lies where notes and their first partials do is compared: the rest (rumble, and partials too
        // high for the lags to follow) is left out, and the power is counted without it.
        let bin = self.rate / (2 * w) as f32;
        let (low, top) = ((LOWEST / bin).ceil() as usize, ((TOP / bin) as usize).min(w));
        let (mut kept, mut all) = (0.0f32, 0.0f32);
        for (k, c) in self.spectrum.iter_mut().enumerate() {
            let p = c.norm_sqr();
            all += p;
            let p = if (low..=top).contains(&k) { p } else { 0.0 };
            kept += p;
            *c = Complex32::new(p, 0.0);
        }
        if kept < 0.05 * all {
            return Look { key: None, level };
        }
        let _ = self.back.process_with_scratch(&mut self.spectrum, &mut self.time, &mut self.scratch);
        // time[lag] is now the sound times itself `lag` later, summed (times 2w); `both` is the power of the two
        // stretches that overlap there, so their quotient is 1 for a sound that repeats exactly after `lag`.
        let scale = 2.0 / (2 * w) as f32 * all / kept;
        let (least, most) = (((self.rate / HIGH) as usize).max(2), w / 2);
        let mut both = 2.0 * power;
        let alike = &mut self.time[..=most];
        alike[0] = 1.0;
        for lag in 1..=most {
            both -= self.squares[lag - 1] + self.squares[w - lag];
            alike[lag] = if both > 1e-12 { alike[lag] * scale / both } else { 0.0 };
        }
        // The top of every hill after the first fall through nought.
        let Some(start) = alike.iter().position(|a| *a < 0.0) else { return Look { key: None, level } };
        let mut best = 0.0f32;
        let mut tops = [(0usize, 0.0f32); 64];
        let mut count = 0;
        let mut top: Option<(usize, f32)> = None;
        for lag in start..most {
            let a = alike[lag];
            if a > 0.0 {
                if lag >= least && a >= alike[lag - 1] && a > alike[lag + 1] && top.is_none_or(|t| a > t.1) {
                    top = Some((lag, a));
                }
            } else if let Some(t) = top.take() {
                best = best.max(t.1);
                if count < tops.len() {
                    tops[count] = t;
                    count += 1;
                }
            }
        }
        if let Some(t) = top {
            best = best.max(t.1);
            if count < tops.len() {
                tops[count] = t;
                count += 1;
            }
        }
        let Some(&(lag, _)) = tops[..count].iter().find(|t| t.1 >= FIRST * best) else {
            return Look { key: None, level };
        };
        // The top between the lags, on the curve through the three about it.
        let (a, b, c) = (alike[lag - 1], alike[lag], alike[lag + 1]);
        let bend = a - 2.0 * b + c;
        let off = if bend < 0.0 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };
        let clear = b - 0.25 * (a - c) * off;
        let key = (clear >= CLEAR).then(|| key_of(self.rate / (lag as f32 + off)));
        Look { key, level }
    }
}

/// Both sides of `s` as one, from `from` to `to`.
fn mono(s: &Sample, from: usize, to: usize) -> Vec<f32> {
    let to = to.min(s.len());
    let from = from.min(to);
    s.left[from..to].iter().zip(&s.right[from..to]).map(|(l, r)| (l + r) * 0.5).collect()
}

/// A look every `hop` frames of `sound`.
fn looks(ear: &mut Ear, sound: &[f32], hop: usize) -> Vec<Look> {
    let w = ear.window();
    (0..=sound.len().saturating_sub(w)).step_by(hop.max(1)).map(|at| ear.look(&sound[at..at + w])).collect()
}

/// The one note frames `from` to `to` of `s` play, as a MIDI key with cents after the point: what a sampler's root
/// key and tune should be. None for a sound with no one note in it: a drum, a chord, noise, a tune.
pub fn note(s: &Sample, from: usize, to: usize) -> Option<f32> {
    let to = to.min(from.saturating_add((s.rate * MOST) as usize));
    let sound = mono(s, from, to);
    let mut ear = Ear::new(s.rate, sound.len())?;
    let hop = ear.window() / 4;
    let all = looks(&mut ear, &sound, hop);
    let loudest = all.iter().map(|l| l.level).fold(0.0f32, f32::max);
    let heard = |l: &Look| l.level >= QUIET * loudest;
    let weight: f32 = all.iter().filter(|l| heard(l)).map(|l| l.level).sum();
    let mut keys: Vec<(f32, f32)> = all.iter().filter(|l| heard(l)).filter_map(|l| Some((l.key?, l.level))).collect();
    keys.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    // The key in the middle of what was heard, by level, then the mean of those within a quarter tone of it.
    let clear: f32 = keys.iter().map(|k| k.1).sum();
    let mut left = clear * 0.5;
    let middle = keys.iter().find(|k| {
        left -= k.1;
        left <= 0.0
    })?;
    let near = keys.iter().filter(|k| (k.0 - middle.0).abs() <= 0.5);
    let (sum, held) = near.fold((0.0, 0.0), |(sum, held), k| (sum + k.0 * k.1, held + k.1));
    // One note is most of the sound that has a note, and no small part of the sound.
    (held >= 0.6 * clear && held >= 0.25 * weight).then_some(sum / held).filter(|k| (0.0..=127.0).contains(k))
}

/// The pitch of a tune as it moves: a key with cents after the point for every `hop` frames of `s`, none where no
/// one note is clear.
pub fn contour(s: &Sample, hop: usize) -> Vec<Option<f32>> {
    let sound = mono(s, 0, s.len());
    // A short window keeps up with a wavering voice; what is too low to be heard in one is heard in a long one.
    let (quick, long) = std::thread::scope(|t| {
        let quick = t.spawn(|| followed(s.rate, &sound, hop, (s.rate * QUICK) as usize));
        let long = followed(s.rate, &sound, hop, sound.len());
        (quick.join().unwrap_or_else(|_| vec![None; long.len()]), long)
    });
    quick
        .into_iter()
        .zip(long)
        .map(|(q, l)| q.filter(|q| l.is_none_or(|l| (q - l).abs() < WANDER * 2.0)).or(l))
        .collect()
}

/// [`contour`] by windows no longer than `most` frames.
fn followed(rate: f32, sound: &[f32], hop: usize, most: usize) -> Vec<Option<f32>> {
    let (hop, n) = (hop.max(1), sound.len().div_ceil(hop.max(1)));
    let Some(mut ear) = Ear::new(rate, most) else { return vec![None; n] };
    // A look is of its window's middle: half a window of quiet either side has one for every hop.
    let half = ear.window() / 2;
    let quiet = |n: usize| std::iter::repeat_n(0.0, n);
    let sound: Vec<f32> = quiet(half).chain(sound.iter().copied()).chain(quiet(half + hop)).collect();
    let all = looks(&mut ear, &sound, hop);
    let loudest = all.iter().map(|l| l.level).fold(0.0f32, f32::max);
    let mut out: Vec<Option<f32>> = all.iter().map(|l| l.key.filter(|_| l.level >= QUIET * loudest)).collect();
    out.resize(n, None);
    out
}

/// How far from the keys a tune's notes lie as a whole, -0.5 to 0.5 semitones: a singer a little flat all along
/// is sung on the keys once this is taken off.
fn lean(all: &[Look]) -> f32 {
    let (mut x, mut y) = (0.0f32, 0.0f32);
    for l in all {
        if let Some(k) = l.key {
            let turn = std::f32::consts::TAU * k.fract();
            (x, y) = (x + l.level * turn.cos(), y + l.level * turn.sin());
        }
    }
    if x == 0.0 && y == 0.0 { 0.0 } else { y.atan2(x) / std::f32::consts::TAU }
}

/// The notes of the tune `s` plays one at a time (a voice, a whistle, a bass, a lead), in the order heard.
pub fn tune(s: &Sample) -> Vec<Sung> {
    let sound = mono(s, 0, s.len());
    let Some(mut ear) = Ear::new(s.rate, sound.len()) else { return Vec::new() };
    let hop = ((s.rate * STEP) as usize).max(1);
    let mut all = looks(&mut ear, &sound, hop);
    let loudest = all.iter().map(|l| l.level).fold(0.0f32, f32::max);
    for l in &mut all {
        l.key = l.key.filter(|_| l.level >= QUIET * loudest);
    }
    let lean = lean(&all);
    // A look is of its window's middle. A note that comes out of quiet is placed closer: it starts after the last
    // turn of it (one period long) that is still quiet beside its loudest, looked for in its first clear window
    // and, out of silence, the window before. A note ends as far into its last window as it still fills: the
    // share is how loud that window is beside the note's loudest, squared.
    let (w, len) = (ear.window(), sound.len());
    let start = |o: &Open| {
        let first = o.from * hop;
        let middle = if o.from == 0 { 0 } else { first + w / 2 };
        let turn = ((s.rate / hz_of(o.key as f32 + lean)) as usize).clamp(16, w / 2);
        let quiet = 0.1 * o.peak * o.peak * turn as f32;
        let (a, b) = (first.saturating_sub(if o.fresh { w } else { 0 }), (first + w).min(len));
        let power = |at: usize| sound[at..at + turn].iter().map(|x| x * x).sum::<f32>();
        let last = (a..b.saturating_sub(turn)).step_by(turn / 2).rev().find(|&at| power(at) < quiet);
        last.map_or(middle, |at| at + turn)
    };
    let end = |at: usize, peak: f32| match at.checked_sub(1) {
        Some(last) => {
            let filled = (all[last].level / peak.max(1e-9)).powi(2).clamp(0.5, 1.0);
            (last * hop + (w as f32 * filled) as usize).min(len)
        }
        None => 0,
    };
    struct Open {
        from: usize,
        /// Whether it began out of silence, not out of another note.
        fresh: bool,
        key: i32,
        peak: f32,
        /// The quietest look since the peak, and where.
        low: (f32, usize),
    }
    let mut out: Vec<Sung> = Vec::new();
    let mut open: Option<Open> = None;
    // A note that may be starting: where, its key and for how many looks; and the looks of silence so far.
    let mut new: Option<(usize, i32, usize)> = None;
    let mut rest = 0;
    let mut close = |open: &mut Option<Open>, at: usize| {
        if let Some(o) = open.take()
            && at >= o.from + SHORTEST
            && let Ok(key) = u8::try_from(o.key)
            && key <= 127
        {
            let (from, to) = (start(&o), end(at, o.peak));
            if let Some(last) = out.last_mut() {
                last.to = last.to.min(from);
            }
            out.push(Sung { from, to: to.max(from), key, level: o.peak });
        }
    };
    for (i, l) in all.iter().enumerate() {
        let Some(k) = l.key.map(|k| k - lean) else {
            rest += 1;
            new = None;
            if rest == REST {
                close(&mut open, i + 1 - REST);
            }
            continue;
        };
        rest = 0;
        if let Some(o) = open.as_mut().filter(|o| (k - o.key as f32).abs() <= WANDER) {
            new = None;
            if l.level < o.low.0 {
                o.low = (l.level, i);
            }
            if o.low.0 < DIP * o.peak && l.level > 2.0 * o.low.0 && o.low.1 >= o.from + SHORTEST {
                let (key, at) = (o.key, o.low.1);
                close(&mut open, at);
                open = Some(Open { from: at, fresh: false, key, peak: l.level, low: (l.level, i) });
            } else if l.level > o.peak {
                (o.peak, o.low) = (l.level, (l.level, i));
            }
            continue;
        }
        let key = k.round() as i32;
        let (from, _, looks) = new.filter(|n| n.1 == key).unwrap_or((i, key, 0));
        new = Some((from, key, looks + 1));
        if looks + 1 >= SETTLE {
            let fresh = open.is_none();
            close(&mut open, from);
            open = Some(Open { from, fresh, key, peak: l.level, low: (l.level, i) });
            new = None;
        }
    }
    close(&mut open, all.len().saturating_sub(rest.min(REST - 1)));
    let top = out.iter().map(|n| n.level).fold(1e-9f32, f32::max);
    out.iter_mut().for_each(|n| n.level /= top);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f32 = 48_000.0;

    /// A tone of `partials` (each one's level, from the first), `secs` long, fading away.
    fn tone(key: f32, partials: &[f32], secs: f32, rate: f32) -> Vec<f32> {
        let f = hz_of(key);
        (0..(secs * rate) as usize)
            .map(|i| {
                let t = i as f32 / rate;
                let fade = (-2.0 * t / secs).exp() * (t * 200.0).min(1.0);
                let sum: f32 = partials
                    .iter()
                    .enumerate()
                    .map(|(k, a)| a * (std::f32::consts::TAU * f * (k + 1) as f32 * t).sin())
                    .sum();
                0.4 * fade * sum
            })
            .collect()
    }

    fn noise(n: usize) -> Vec<f32> {
        let mut x = 0x2545_f491u32;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as f32 / u32::MAX as f32 - 0.5
            })
            .collect()
    }

    fn heard(sound: Vec<f32>, rate: f32) -> Option<f32> {
        let s = Sample::mono(rate, sound);
        note(&s, 0, s.len())
    }

    #[test]
    fn a_notes_key_is_heard_to_a_few_cents_from_the_lowest_bass_to_the_top_of_a_piano() {
        for rate in [44_100.0, RATE, 96_000.0] {
            for key in [24.0, 28.37, 33.0, 45.5, 57.0, 60.0, 69.21, 84.0, 96.4, 105.0] {
                for partials in [&[1.0][..], &[1.0, 0.6, 0.4, 0.3, 0.2, 0.15], &[0.3, 1.0, 0.1, 0.7]] {
                    let got = heard(tone(key, partials, 0.8, rate), rate);
                    assert!(got.is_some_and(|k| (k - key).abs() < 0.04), "{key} at {rate}: {got:?} {partials:?}");
                }
            }
        }
    }

    #[test]
    fn a_note_with_no_first_partial_is_still_heard_on_its_key() {
        let got = heard(tone(40.0, &[0.0, 1.0, 0.8, 0.6, 0.4], 1.0, RATE), RATE);
        assert!(got.is_some_and(|k| (k - 40.0).abs() < 0.05), "{got:?}");
    }

    #[test]
    fn a_short_pluck_and_a_note_in_noise_are_heard() {
        let got = heard(tone(64.0, &[1.0, 0.5], 0.03, RATE), RATE);
        assert!(got.is_some_and(|k| (k - 64.0).abs() < 0.1), "{got:?}");
        let mut sound = tone(52.0, &[1.0, 0.5, 0.3], 1.0, RATE);
        for (x, n) in sound.iter_mut().zip(noise(48_000)) {
            *x += 0.02 * n;
        }
        let got = heard(sound, RATE);
        assert!(got.is_some_and(|k| (k - 52.0).abs() < 0.05), "{got:?}");
    }

    #[test]
    fn noise_silence_a_click_and_a_chord_have_no_note() {
        assert_eq!(heard(noise(48_000), RATE), None);
        assert_eq!(heard(vec![0.0; 48_000], RATE), None);
        assert_eq!(heard(vec![0.5; 100], RATE), None);
        assert_eq!(heard(Vec::new(), RATE), None);
        let mut chord = tone(60.0, &[1.0, 0.4], 1.0, RATE);
        for other in [63.9, 67.1, 70.6] {
            for (x, y) in chord.iter_mut().zip(tone(other, &[1.0, 0.4], 1.0, RATE)) {
                *x += y;
            }
        }
        assert_eq!(heard(chord, RATE), None);
    }

    #[test]
    fn a_drum_that_falls_in_pitch_takes_the_note_it_rings_on() {
        // A kick: from two octaves up down to its note in 40 ms.
        let mut phase = 0.0f32;
        let sound: Vec<f32> = (0..36_000)
            .map(|i| {
                let t = i as f32 / RATE;
                let f = hz_of(31.0) * (1.0 + 3.0 * (-t / 0.012).exp());
                phase += f / RATE;
                (std::f32::consts::TAU * phase).sin() * (-t / 0.25).exp()
            })
            .collect();
        let got = heard(sound, RATE);
        assert!(got.is_some_and(|k| (k - 31.0).abs() < 0.2), "{got:?}");
    }

    #[test]
    fn only_the_part_asked_for_is_listened_to() {
        let mut sound = tone(50.0, &[1.0, 0.5], 0.5, RATE);
        sound.extend(tone(62.0, &[1.0, 0.5], 0.5, RATE));
        let s = Sample::mono(RATE, sound);
        let (a, b) = (note(&s, 0, 24_000), note(&s, 24_000, 48_000));
        assert!(
            a.is_some_and(|k| (k - 50.0).abs() < 0.05) && b.is_some_and(|k| (k - 62.0).abs() < 0.05),
            "{a:?} {b:?}"
        );
        assert_eq!(note(&s, 60_000, 90_000), None);
    }

    /// A tune of (key, seconds) with `gap` seconds of silence after each note.
    fn sung(notes: &[(f32, f32)], gap: f32) -> Sample {
        let mut sound = vec![0.0; 4800];
        for &(key, secs) in notes {
            sound.extend(tone(key, &[1.0, 0.5, 0.3, 0.2], secs, RATE));
            sound.extend(std::iter::repeat_n(0.0, (gap * RATE) as usize));
        }
        Sample::mono(RATE, sound)
    }

    #[test]
    fn a_tunes_notes_are_heard_in_order_where_they_start_and_end() {
        let played = [(60.0, 0.4), (62.0, 0.2), (64.0, 0.4), (67.0, 0.3), (55.0, 0.5)];
        let got = tune(&sung(&played, 0.05));
        assert_eq!(got.iter().map(|n| n.key).collect::<Vec<_>>(), [60, 62, 64, 67, 55]);
        let mut at = 4800.0;
        for (n, (_, secs)) in got.iter().zip(played) {
            let (from, to) = (n.from as f32, n.to as f32);
            assert!((from - at).abs() < 0.012 * RATE, "{n:?} starts at {at}");
            assert!(to > from + 0.5 * secs * RATE && to < at + (secs + 0.06) * RATE, "{n:?} for {secs} s from {at}");
            at += (secs + 0.05) * RATE;
        }
        assert!(got.iter().all(|n| n.level > 0.3 && n.level <= 1.0) && got.iter().any(|n| n.level == 1.0));
    }

    #[test]
    fn notes_run_together_part_where_the_key_changes() {
        let got = tune(&sung(&[(57.0, 0.3), (60.0, 0.3), (59.0, 0.3)], 0.0));
        assert_eq!(got.iter().map(|n| n.key).collect::<Vec<_>>(), [57, 60, 59]);
        for (a, b) in got.iter().zip(&got[1..]) {
            assert!(a.to <= b.from && b.from - a.to < 2400, "{a:?} {b:?}");
        }
    }

    #[test]
    fn a_singer_a_little_flat_all_along_and_one_with_a_wobble_land_on_the_keys() {
        let flat = [(59.6, 0.3), (61.62, 0.3), (63.58, 0.3), (64.6, 0.3)];
        assert_eq!(tune(&sung(&flat, 0.04)).iter().map(|n| n.key).collect::<Vec<_>>(), [60, 62, 64, 65]);
        // Vibrato a third of a semitone wide, six times a second.
        let mut phase = 0.0f32;
        let sound: Vec<f32> = (0..48_000)
            .map(|i| {
                let t = i as f32 / RATE;
                phase += hz_of(65.0 + 0.33 * (std::f32::consts::TAU * 6.0 * t).sin()) / RATE;
                0.3 * (std::f32::consts::TAU * phase).sin() + 0.1 * (2.0 * std::f32::consts::TAU * phase).sin()
            })
            .collect();
        let got = tune(&Sample::mono(RATE, sound));
        assert_eq!(got.iter().map(|n| n.key).collect::<Vec<_>>(), [65], "{got:?}");
    }

    #[test]
    fn a_note_said_twice_is_two_notes_and_noise_is_none() {
        let got = tune(&sung(&[(62.0, 0.3), (62.0, 0.3), (62.0, 0.3)], 0.0));
        assert_eq!(got.iter().map(|n| n.key).collect::<Vec<_>>(), [62, 62, 62], "{got:?}");
        assert!(tune(&Sample::mono(RATE, noise(48_000))).is_empty());
        assert!(tune(&Sample::mono(RATE, Vec::new())).is_empty());
        assert!(tune(&Sample::mono(RATE, vec![0.0; 100])).is_empty());
    }

    /// Run with `--ignored --nocapture` in a release build for the numbers.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn how_long_listening_takes() {
        let s = Sample::mono(RATE, tone(45.0, &[1.0, 0.5, 0.3], 30.0, RATE));
        let t = std::time::Instant::now();
        let key = note(&s, 0, s.len());
        let one = t.elapsed();
        let t = std::time::Instant::now();
        let notes = tune(&s).len();
        println!("note of 12 s: {one:?} ({key:?}); tune of 30 s: {:?} ({notes} notes)", t.elapsed());
    }

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn a_contour_follows_a_glide_look_by_look() {
        let rate = 16_000.0;
        let mut turn = 0.0f32;
        // A second on A3, then a second up a whole tone.
        let x = (0..32_000).map(|i| {
            let key = 57.0 + 2.0 * ((i as f32 - 16_000.0) / 16_000.0).max(0.0);
            turn += hz_of(key) / rate;
            (turn * std::f32::consts::TAU).sin() * 0.5
        });
        let got = contour(&Sample::mono(rate, x.collect()), 160);
        assert_eq!(got.len(), 200);
        for (i, want) in [(20, 57.0), (80, 57.0), (150, 58.0), (175, 58.5)] {
            assert!(got[i].is_some_and(|k| (k - want).abs() < 0.1), "{i}: {:?}", got[i]);
        }
        assert!(contour(&Sample::mono(rate, vec![0.0; 1_600]), 160).iter().all(Option::is_none));
    }
}
