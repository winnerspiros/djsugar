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

/// The top of each hill of `alike` (a stretch above nought) from lag `start` on, those under lag `least` left out.
fn tops(alike: &[f32], start: usize, least: usize) -> impl Iterator<Item = (usize, f32)> + '_ {
    let mut lag = start.max(1);
    std::iter::from_fn(move || {
        let mut top: Option<(usize, f32)> = None;
        while lag + 1 < alike.len() {
            let (at, a) = (lag, alike[lag]);
            lag += 1;
            if a > 0.0 {
                if at >= least && a >= alike[at - 1] && a > alike[at + 1] && top.is_none_or(|t| a > t.1) {
                    top = Some((at, a));
                }
            } else if top.is_some() {
                break;
            }
        }
        top
    })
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
        // The top of every hill after the first fall through nought; the first nearly as high as the highest.
        let alike = &self.time[..=most];
        let Some(start) = alike.iter().position(|a| *a < 0.0) else { return Look { key: None, level } };
        let best = tops(alike, start, least).map(|t| t.1).fold(0.0f32, f32::max);
        let Some((lag, _)) = tops(alike, start, least).find(|t| t.1 >= FIRST * best) else {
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

/// A note of a tune in looks: from its first to where it ends (the next note's first, or after its own last),
/// and after the last look that was of it.
#[derive(Clone, Copy, Debug)]
struct Heard {
    from: usize,
    to: usize,
    last: usize,
    key: i32,
    /// Its loudest look.
    peak: f32,
    /// Whether it began with no note sounding, not out of another.
    fresh: bool,
}

/// The notes in `all` (looks with the tune's lean taken off their keys), as the looks tell them apart: a new key
/// has to stay for [`SETTLE`] looks, [`REST`] looks with no note end one, and a note said again without a rest
/// (its level falls and comes back) is two.
fn heard(all: &[Look], lean: f32) -> Vec<Heard> {
    struct Open {
        note: Heard,
        /// The quietest look since the loudest, and where.
        low: (f32, usize),
    }
    let mut out: Vec<Heard> = Vec::new();
    let mut keep = |o: Open| {
        if o.note.to >= o.note.from + SHORTEST && (0..=127).contains(&o.note.key) {
            out.push(o.note);
        }
    };
    let mut open: Option<Open> = None;
    // A note that may be starting: where, its key and for how many looks; and the looks with no note so far.
    let mut new: Option<(usize, i32, usize)> = None;
    let mut rest = 0;
    for (i, l) in all.iter().enumerate() {
        let Some(k) = l.key.map(|k| k - lean) else {
            rest += 1;
            new = None;
            if rest == REST
                && let Some(o) = open.take()
            {
                keep(o);
            }
            continue;
        };
        rest = 0;
        if let Some(o) = open.as_mut().filter(|o| (k - o.note.key as f32).abs() <= WANDER) {
            new = None;
            (o.note.to, o.note.last) = (i + 1, i + 1);
            if l.level < o.low.0 {
                o.low = (l.level, i);
            }
            if o.low.0 < DIP * o.note.peak && l.level > 2.0 * o.low.0 && o.low.1 >= o.note.from + SHORTEST {
                let again = Heard { from: o.low.1, peak: l.level, fresh: false, ..o.note };
                (o.note.to, o.note.last) = (o.low.1, o.low.1);
                if let Some(o) = open.replace(Open { note: again, low: (l.level, i) }) {
                    keep(o);
                }
            } else if l.level > o.note.peak {
                (o.note.peak, o.low) = (l.level, (l.level, i));
            }
            continue;
        }
        let key = k.round() as i32;
        let (from, _, looks) = new.filter(|n| n.1 == key).unwrap_or((i, key, 0));
        new = Some((from, key, looks + 1));
        if looks + 1 >= SETTLE {
            let note = Heard { from, to: i + 1, last: i + 1, key, peak: l.level, fresh: open.is_none() };
            if let Some(mut o) = open.replace(Open { note, low: (l.level, i) }) {
                o.note.to = from;
                keep(o);
            }
            new = None;
        }
    }
    if let Some(o) = open {
        keep(o);
    }
    out
}

/// Semitones from a note down to one both it and another fit into a whole number of times: the windows that hold
/// the end of one note and the start of the next repeat at that low note, and are clear.
const UNDER: [i32; 7] = [12, 19, 24, 28, 31, 34, 36];

/// Takes out the notes that are only the windows over a change from one note to the next: short ones with a
/// note close on either side that are an undertone of both, or lie between two a tone or so apart (a slide).
/// The change is put at their middle. `span` is the looks a window reaches over.
fn changes(notes: &mut Vec<Heard>, span: usize) {
    let mut i = 1;
    while i + 1 < notes.len() {
        let (before, it, after) = (notes[i - 1], notes[i], notes[i + 1]);
        let short = it.to - it.from <= span + 1;
        let close = it.from.saturating_sub(before.to) <= span && after.from.saturating_sub(it.to) <= span;
        let under = UNDER.contains(&(before.key - it.key)) && UNDER.contains(&(after.key - it.key));
        let (low, high) = (before.key.min(after.key), before.key.max(after.key));
        let slide = high - low <= 3 && low < it.key && it.key < high;
        if short && close && (under || slide) {
            let middle = (it.from + it.to) / 2;
            (notes[i - 1].to, notes[i - 1].last) = (middle, middle);
            (notes[i + 1].from, notes[i + 1].fresh) = (middle, false);
            notes.remove(i);
        } else {
            i += 1;
        }
    }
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
    let (w, len) = (ear.window(), sound.len());
    let span = w.div_ceil(hop);
    let mut notes = heard(&all, lean);
    changes(&mut notes, span);
    let mut out: Vec<Sung> = Vec::with_capacity(notes.len());
    // After the last look that was of the note before, and the frame this one cannot start before: the note
    // before is at least the shortest there is.
    let (mut ended, mut floor) = (None::<usize>, 0);
    for n in &notes {
        // A look is of its window's middle. After looks that were of neither this note nor the one before, the
        // change is halfway through those.
        let first = n.from * hop;
        let between = ended.map_or(0, |e| n.from.saturating_sub(e));
        let between = if between <= span { between } else { 0 };
        let middle = if n.from == 0 { 0 } else { first + w / 2 - between * hop / 2 };
        // A note that comes out of quiet is placed closer: it starts after the last turn of it (one period
        // long) that is still quiet beside its loudest, looked for in its first window and, with no note
        // sounding before, the window before that.
        let turn = ((s.rate / hz_of(n.key as f32 + lean)) as usize).clamp(16, w / 2);
        let quiet = 0.1 * n.peak * n.peak * turn as f32;
        let (a, b) = (first.saturating_sub(if n.fresh { w } else { 0 }).max(floor), (first + w).min(len));
        let power = |at: usize| sound[at..at + turn].iter().map(|x| x * x).sum::<f32>();
        let last = (a..b.saturating_sub(turn)).step_by(turn / 2).rev().find(|&at| power(at) < quiet);
        let from = last.map_or(middle, |at| at + turn).max(floor).min(len);
        // It ends as far into its last window as it still fills: the share is how loud that window is beside
        // the note's loudest, squared. One still sounding in the last window of all runs to the end.
        let filled = (all[n.to - 1].level / n.peak.max(1e-9)).powi(2).clamp(0.5, 1.0);
        let to = if n.last == all.len() { len } else { ((n.to - 1) * hop + (w as f32 * filled) as usize).min(len) };
        let to = to.max(from);
        if let Some(before) = out.last_mut() {
            before.to = before.to.min(from);
        }
        if let Ok(key) = u8::try_from(n.key) {
            out.push(Sung { from, to, key, level: n.peak });
        }
        (ended, floor) = (Some(n.last), from + SHORTEST * hop);
    }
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
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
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
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_note_with_no_first_partial_is_still_heard_on_its_key() {
        let got = heard(tone(40.0, &[0.0, 1.0, 0.8, 0.6, 0.4], 1.0, RATE), RATE);
        assert!(got.is_some_and(|k| (k - 40.0).abs() < 0.05), "{got:?}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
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
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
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
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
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
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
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
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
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
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn notes_run_together_part_where_the_key_changes() {
        let got = tune(&sung(&[(57.0, 0.3), (60.0, 0.3), (59.0, 0.3)], 0.0));
        assert_eq!(got.iter().map(|n| n.key).collect::<Vec<_>>(), [57, 60, 59]);
        for (a, b) in got.iter().zip(&got[1..]) {
            assert!(a.to <= b.from && b.from - a.to < 2400, "{a:?} {b:?}");
        }
        // Each change is found within 15 ms of where it is, though the windows about it are of neither note.
        assert!(got[1].from.abs_diff(4800 + 14_400) < 720 && got[2].from.abs_diff(4800 + 28_800) < 720, "{got:?}");
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_held_sound_that_changes_note_is_cut_at_the_change() {
        // One level all along, so nothing but the pitch says where a note starts; the windows over a change
        // hold both notes and are of neither (or, for a moment, of a low note both fit into).
        for keys in [[57.0f32, 60.0, 64.0], [70.0, 65.0, 67.0], [40.0, 47.0, 45.0]] {
            let mut phase = 0.0f32;
            let sound: Vec<f32> = (0..3 * 14_400)
                .map(|i| {
                    phase += hz_of(keys[i / 14_400]) / RATE;
                    0.4 * (std::f32::consts::TAU * phase).sin() + 0.1 * (2.0 * std::f32::consts::TAU * phase).sin()
                })
                .collect();
            let got = tune(&Sample::mono(RATE, sound));
            assert_eq!(got.iter().map(|n| f32::from(n.key)).collect::<Vec<_>>(), keys, "{got:?}");
            for (k, n) in got.iter().enumerate() {
                assert!(n.from.abs_diff(k * 14_400) < 960, "{keys:?}: {got:?}");
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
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
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_note_said_twice_is_two_notes_and_noise_is_none() {
        let got = tune(&sung(&[(62.0, 0.3), (62.0, 0.3), (62.0, 0.3)], 0.0));
        assert_eq!(got.iter().map(|n| n.key).collect::<Vec<_>>(), [62, 62, 62], "{got:?}");
        assert!(tune(&Sample::mono(RATE, noise(48_000))).is_empty());
        assert!(tune(&Sample::mono(RATE, Vec::new())).is_empty());
        assert!(tune(&Sample::mono(RATE, vec![0.0; 100])).is_empty());
    }

    /// Notes of `keys`, each `secs` long, one level all along and run together, after `lead` seconds of silence.
    fn held(keys: &[f32], secs: &[f32], lead: f32, rate: f32) -> Sample {
        let mut phase = 0.0f32;
        let mut sound = vec![0.0; (lead * rate) as usize];
        for (key, secs) in keys.iter().zip(secs.iter().cycle()) {
            sound.extend((0..(secs * rate) as usize).map(|_| {
                phase += hz_of(*key) / rate;
                0.4 * (std::f32::consts::TAU * phase).sin() + 0.1 * (2.0 * std::f32::consts::TAU * phase).sin()
            }));
        }
        Sample::mono(rate, sound)
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_change_by_a_fourth_or_a_fifth_adds_no_low_note_at_any_rate() {
        // The windows over such a change repeat at a low note both fit into, and read clearly as it.
        for rate in [32_000.0, 44_100.0, RATE] {
            for keys in
                [[60.0f32, 67.0, 64.0], [67.0, 60.0, 65.0], [64.0, 57.0, 62.0], [70.0, 65.0, 67.0], [57.0, 60.0, 64.0]]
            {
                let got = tune(&held(&keys, &[0.3], 0.0, rate));
                assert_eq!(got.iter().map(|n| f32::from(n.key)).collect::<Vec<_>>(), keys, "at {rate}: {got:?}");
                for (k, n) in got.iter().enumerate() {
                    let at = (k as f32 * 0.3 * rate) as usize;
                    assert!(n.from.abs_diff(at) < (0.025 * rate) as usize, "{keys:?} at {rate}: {got:?}");
                }
            }
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn a_short_note_slurred_into_the_next_keeps_its_place_and_its_length() {
        for (first, next) in [(0.07, 64.0f32), (0.07, 66.0), (0.09, 64.0), (0.062, 67.0), (0.11, 64.0), (0.2, 67.0)] {
            let got = tune(&held(&[60.0, next], &[first, 0.4], 0.2, RATE));
            assert!(got.last().is_some_and(|n| f32::from(n.key) == next), "{first} s then {next}: {got:?}");
            assert!(got.len() <= 2, "{first} s then {next}: {got:?}");
            for n in &got {
                assert!(n.to > n.from, "{first} s then {next}: {got:?}");
            }
            for (a, b) in got.iter().zip(&got[1..]) {
                assert!(a.to <= b.from && b.from >= a.from + 2880, "{first} s then {next}: {got:?}");
            }
            // The long note starts where it does, or (the short one too short to tell apart) where the sound does.
            let last = got[got.len() - 1].from;
            let change = ((0.2 + first) * RATE) as usize;
            let near =
                if got.len() == 2 { last.abs_diff(change) < 1440 } else { (9000..change + 1440).contains(&last) };
            assert!(near, "{first} s then {next}: {got:?}");
        }
    }

    /// Small enough to run interpreted too: a fifth of a second at a low rate.
    #[test]
    fn a_short_note_at_a_low_rate_is_heard_alone_and_as_a_tune_of_one() {
        let rate = 8000.0;
        let s = Sample::mono(rate, tone(57.0, &[1.0, 0.5], 0.2, rate));
        let got = note(&s, 0, s.len());
        assert!(got.is_some_and(|k| (k - 57.0).abs() < 0.1), "{got:?}");
        let sung = tune(&s);
        assert_eq!(sung.iter().map(|n| (n.key, n.from)).collect::<Vec<_>>(), [(57, 0)], "{sung:?}");
        assert!(sung[0].to > 1200 && sung[0].to <= 1600 && sung[0].level == 1.0, "{sung:?}");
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
