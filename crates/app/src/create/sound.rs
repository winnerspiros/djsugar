//! A sample channel's edits: trim, fades, reverse, gain, pitch, fitting to the song's tempo and key,
//! and cutting into slices on its beats or hits. Applied offline when the project is built.

use djsugar_studio::{Sample, pitch};
use serde_json::{Value, json};

/// How a sample is cut into slices, one per key from C1 (36) up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Slicing {
    /// Played whole, pitched across the keys.
    #[default]
    Whole,
    /// A slice per beat (as heard in the sample, or the song's if it has none).
    Beats,
    /// A slice per hit: a drum, a note, a syllable.
    Hits,
    /// A slice from each marker in its file to the next, as the audio editor put them.
    Marks,
    /// A slice per note of the tune heard in it, cut where the note changes even with no hit there.
    Notes,
}

impl Slicing {
    pub const ALL: [Slicing; 5] = [Slicing::Whole, Slicing::Beats, Slicing::Hits, Slicing::Marks, Slicing::Notes];

    pub fn name(self) -> &'static str {
        match self {
            Slicing::Whole => "Whole",
            Slicing::Beats => "Beats",
            Slicing::Hits => "Hits",
            Slicing::Marks => "Marks",
            Slicing::Notes => "Notes",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edit {
    /// Kept from `start` to `end`, as shares of the whole.
    pub start: f32,
    pub end: f32,
    /// Milliseconds.
    pub fade_in: u16,
    pub fade_out: u16,
    pub reverse: bool,
    pub normalize: bool,
    /// Decibels.
    pub gain: f32,
    /// Semitones, on top of any key fit.
    pub semis: i8,
    /// Stretched to the song's tempo, from the tempo heard in it.
    pub fit_tempo: bool,
    /// Moved to the song's key, from the key heard in it.
    pub fit_key: bool,
    pub slicing: Slicing,
    /// Both sides made one; left and right changed over; the wave turned upside down; its resting level
    /// brought to nought.
    pub mono: bool,
    pub swap: bool,
    pub invert: bool,
    pub level: bool,
}

impl Default for Edit {
    fn default() -> Self {
        Edit {
            start: 0.0,
            end: 1.0,
            fade_in: 0,
            fade_out: 0,
            reverse: false,
            normalize: false,
            gain: 0.0,
            semis: 0,
            fit_tempo: false,
            fit_key: false,
            slicing: Slicing::Whole,
            mono: false,
            swap: false,
            invert: false,
            level: false,
        }
    }
}

/// What a sample was heard to be: its tempo and key, or the one note it plays, when found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heard {
    pub bpm: Option<f64>,
    /// Tonic 0 (C) to 11, and whether minor.
    pub key: Option<(u8, bool)>,
    /// The note of a sound that is one note (an 808, a kick, a bell): its key, cents after the point.
    pub note: Option<f32>,
}

/// Listens to a sample for its tempo, its key and its one note.
pub fn hear(s: &Sample) -> Heard {
    let frames: Vec<[f32; 2]> = s.left.iter().zip(&s.right).map(|(l, r)| [*l, *r]).collect();
    let rate = s.rate as u32;
    Heard {
        bpm: sugar_analysis::grid(rate, &frames).map(|g| g.bpm).filter(|b| (40.0..=240.0).contains(b)),
        key: sugar_analysis::key(rate, &frames).map(|k| (k.tonic, k.minor)),
        note: pitch::note(s, 0, s.len()),
    }
}

/// Semitones that fit a sound heard as `heard` to a song in `root` (`minor`). One note goes to the song's
/// nearest root, the cents it is off with it, so an 808 or a kick is in tune with the song; anything else
/// goes by its key.
pub fn fit_shift(heard: Heard, root: u8, minor: bool) -> f32 {
    match (heard.note, heard.key) {
        (Some(note), _) => {
            let up = (f32::from(root % 12) - note).rem_euclid(12.0);
            if up > 6.0 { up - 12.0 } else { up }
        }
        (None, Some(key)) => f32::from(key_shift(key, root, minor)),
        (None, None) => 0.0,
    }
}

/// Semitones from `from` to the nearest tonic of the song's key (`root`, `minor`), -6 to 5; a minor sample
/// in a major song goes to its relative minor and the other way round.
pub fn key_shift((tonic, minor): (u8, bool), root: u8, song_minor: bool) -> i8 {
    let target = match (minor, song_minor) {
        (true, false) => root + 9,
        (false, true) => root + 3,
        _ => root,
    };
    let d = (i16::from(target) - i16::from(tonic)).rem_euclid(12) as i8;
    if d > 5 { d - 12 } else { d }
}

/// Seconds of a sound listened to for a tune: longer is a set, not a take, and is left whole.
pub const TUNE_MOST: f32 = 600.0;

/// A slice from where each note of the tune in `s` starts to where the next does, the last to the end; the
/// whole of a sound with no tune in it, or too long to be one.
fn note_slices(s: &Sample) -> Vec<(usize, usize)> {
    let tune = if s.len() as f32 <= TUNE_MOST * s.rate { pitch::tune(s) } else { Vec::new() };
    let starts: Vec<usize> = tune.iter().map(|n| n.from).collect();
    let ends = starts.iter().skip(1).copied().chain([s.len()]);
    let cut: Vec<(usize, usize)> = starts.iter().copied().zip(ends).filter(|(a, b)| b > a).collect();
    if cut.is_empty() { vec![(0, s.len())] } else { cut }
}

/// The part of `s` that sounds, as shares of the whole: from just before it first comes within 48 dB of its
/// loudest to a little after it last is within 60 dB. The whole of a silent sound.
pub fn sounding(s: &Sample) -> (f32, f32) {
    let loud = |i: usize| s.left[i].abs().max(s.right[i].abs());
    let peak = (0..s.len()).map(loud).fold(0.0f32, f32::max);
    let first = (0..s.len()).find(|&i| loud(i) > 0.004 * peak);
    let (Some(first), Some(last)) = (first, (0..s.len()).rfind(|&i| loud(i) > 0.001 * peak)) else { return (0.0, 1.0) };
    let ms = |m: f32| (m * s.rate / 1000.0) as usize;
    let n = s.len() as f32;
    (first.saturating_sub(ms(2.0)) as f32 / n, (last + 1 + ms(10.0)).min(s.len()) as f32 / n)
}

impl Edit {
    pub fn is_plain(&self) -> bool {
        *self == Edit::default()
    }

    /// The small changes to a sound's two sides, in the order a desk has them: its resting level taken out, both
    /// made one, changed over, turned upside down.
    fn sides(&self, s: &mut Sample) {
        if self.level {
            for side in [&mut s.left, &mut s.right] {
                let rest = (side.iter().map(|x| f64::from(*x)).sum::<f64>() / side.len().max(1) as f64) as f32;
                side.iter_mut().for_each(|x| *x -= rest);
            }
        }
        if self.mono {
            for (l, r) in s.left.iter_mut().zip(&mut s.right) {
                *l = (*l + *r) * 0.5;
                *r = *l;
            }
        }
        if self.swap {
            std::mem::swap(&mut s.left, &mut s.right);
        }
        if self.invert {
            s.left.iter_mut().chain(&mut s.right).for_each(|x| *x = -*x);
        }
    }

    /// The sample as edited for a song at `bpm` in `root` (`minor`), with its slices.
    pub fn apply(&self, s: &Sample, heard: Heard, bpm: f64, root: u8, minor: bool) -> (Sample, Vec<(usize, usize)>) {
        let n = s.len();
        let (a, b) = (self.start.clamp(0.0, 1.0), self.end.clamp(0.0, 1.0));
        let (a, b) = (a.min(b), a.max(b));
        let mut out = s.trimmed((a * n as f32) as usize, (b * n as f32).ceil() as usize);
        if self.reverse {
            out = out.reversed();
        }
        self.sides(&mut out);
        let shift = f32::from(self.semis) + if self.fit_key { fit_shift(heard, root, minor) } else { 0.0 };
        let ratio = match heard.bpm {
            Some(from) if self.fit_tempo => from / bpm.max(20.0),
            _ => 1.0,
        };
        if shift != 0.0 || (ratio - 1.0).abs() > 1e-3 {
            out = out.stretched(ratio, shift);
        }
        let ms = |m: u16| (f32::from(m) * out.rate / 1000.0) as usize;
        let (fi, fo) = (ms(self.fade_in), ms(self.fade_out));
        let out = out.faded(fi, fo).gained(10f32.powf(self.gain / 20.0), self.normalize);
        // A beat lasts as the song plays it once fitted, else as heard (or the song's).
        let beat_bpm = if self.fit_tempo { bpm } else { heard.bpm.unwrap_or(bpm) };
        let slices = match self.slicing {
            Slicing::Whole | Slicing::Marks => Vec::new(),
            Slicing::Beats => out.beat_slices(f64::from(out.rate) * 60.0 / beat_bpm.max(20.0), 1.0),
            Slicing::Hits => out.onset_slices(0.6),
            Slicing::Notes => note_slices(&out),
        };
        (out, slices)
    }

    /// The slices `marks` part the sample into, `was` frames long before this edit and `now` after it.
    pub fn marked(&self, marks: &[usize], was: usize, now: usize) -> Vec<(usize, usize)> {
        let (a, b) =
            (f64::from(self.start.min(self.end)) * was as f64, f64::from(self.start.max(self.end)) * was as f64);
        let mut at: Vec<usize> = marks
            .iter()
            .map(|m| (*m as f64 - a) / (b - a).max(1.0))
            .filter(|u| (0.0..1.0).contains(u))
            .map(|u| ((if self.reverse { 1.0 - u } else { u }) * now as f64) as usize)
            .chain([0, now])
            .collect();
        at.sort_unstable();
        at.dedup();
        at.windows(2).map(|w| (w[0], w[1])).collect()
    }

    /// The same edit, for a cache key.
    pub fn key(&self) -> String {
        format!("{self:?}")
    }

    pub fn to_json(self) -> Value {
        json!({
            "start": self.start, "end": self.end, "fade_in": self.fade_in, "fade_out": self.fade_out,
            "reverse": self.reverse, "normalize": self.normalize, "gain": self.gain, "semis": self.semis,
            "fit_tempo": self.fit_tempo, "fit_key": self.fit_key,
            "slicing": Slicing::ALL.iter().position(|s| *s == self.slicing).unwrap_or(0),
            "mono": self.mono, "swap": self.swap, "invert": self.invert, "level": self.level,
        })
    }

    pub fn from_json(v: &Value) -> Edit {
        let d = Edit::default();
        let f = |k: &str, x: f32| v.get(k).and_then(Value::as_f64).map_or(x, |y| y as f32);
        let u = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
        let b = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        Edit {
            start: f("start", d.start),
            end: f("end", d.end),
            fade_in: u("fade_in").min(10_000) as u16,
            fade_out: u("fade_out").min(10_000) as u16,
            reverse: b("reverse"),
            normalize: b("normalize"),
            gain: f("gain", 0.0).clamp(-24.0, 24.0),
            semis: v.get("semis").and_then(Value::as_i64).unwrap_or(0).clamp(-24, 24) as i8,
            fit_tempo: b("fit_tempo"),
            fit_key: b("fit_key"),
            slicing: Slicing::ALL[(u("slicing") as usize).min(Slicing::ALL.len() - 1)],
            mono: b("mono"),
            swap: b("swap"),
            invert: b("invert"),
            level: b("level"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_shift_takes_the_nearest_way_and_the_relative_key() {
        assert_eq!(key_shift((2, false), 0, false), -2, "D to C goes down");
        assert_eq!(key_shift((7, false), 0, false), 5, "G to C goes up");
        assert_eq!(key_shift((9, true), 0, false), 0, "A minor sits in C major");
        assert_eq!(key_shift((0, false), 9, true), 0, "C major sits in A minor");
    }

    #[test]
    fn one_note_is_fitted_to_the_songs_nearest_root_cents_and_all() {
        let note = |n| Heard { note: Some(n), key: Some((4, true)), ..Heard::default() };
        // An 808 a little sharp of A1 in a song in C goes up to C2; one on F# goes either way, so up.
        assert!((fit_shift(note(33.2), 0, false) - 2.8).abs() < 1e-4);
        assert!((fit_shift(note(38.9), 0, true) + 2.9).abs() < 1e-4, "D2 a little flat comes down");
        assert_eq!(fit_shift(note(42.0), 0, false), 6.0);
        assert_eq!(fit_shift(note(57.0), 9, true), 0.0, "already the root");
        assert_eq!(fit_shift(note(57.0), 21, true), 0.0, "whatever octave the root is given in");
        let chord = Heard { key: Some((2, false)), ..Heard::default() };
        assert_eq!((fit_shift(chord, 0, false), fit_shift(Heard::default(), 0, false)), (-2.0, 0.0), "the rest by key");

        // Heard and fitted for real: a tone a quarter tone under A2 comes out on the C nearest to it.
        let rate = 48_000.0;
        let tone = |key: f32| {
            let hz = 440.0 * 2f32.powf((key - 69.0) / 12.0);
            Sample::mono(
                rate,
                (0..24_000).map(|i| 0.4 * (std::f32::consts::TAU * hz * i as f32 / rate).sin()).collect(),
            )
        };
        let s = tone(44.5);
        let heard = hear(&s);
        assert!(heard.note.is_some_and(|n| (n - 44.5).abs() < 0.05), "{heard:?}");
        let e = Edit { fit_key: true, ..Edit::default() };
        let (out, _) = e.apply(&s, heard, 120.0, 0, false);
        let now = pitch::note(&out, 0, out.len());
        assert!(now.is_some_and(|n| (n - 48.0).abs() < 0.08), "{now:?}");
        assert!(out.len().abs_diff(s.len()) < 480, "as long as it was: {}", out.len());
    }

    #[test]
    fn an_edit_trims_reverses_and_slices_on_the_beat() {
        let rate = 1000.0;
        let s = Sample::mono(rate, (0..4000).map(|i| i as f32 / 4000.0).collect());
        let e = Edit { start: 0.5, reverse: true, slicing: Slicing::Beats, ..Edit::default() };
        let heard = Heard { bpm: Some(120.0), ..Heard::default() };
        let (out, slices) = e.apply(&s, heard, 100.0, 0, false);
        assert_eq!(out.len(), 2000);
        assert!(out.left[0] > out.left[1999], "reversed");
        assert_eq!(slices.len(), 4, "a slice a beat at the tempo heard: 2 s at 120");
    }

    #[test]
    fn fitting_the_tempo_stretches_to_the_song() {
        let rate = 8000.0;
        let s = Sample::mono(rate, (0..8000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect());
        let e = Edit { fit_tempo: true, ..Edit::default() };
        let (out, _) = e.apply(&s, Heard { bpm: Some(120.0), ..Heard::default() }, 60.0, 0, false);
        assert!((out.len() as f32 / 16_000.0 - 1.0).abs() < 0.01, "{}", out.len());
    }

    #[test]
    fn slices_by_marks_follow_the_trim_the_stretch_and_the_reverse() {
        let e = Edit { start: 0.25, slicing: Slicing::Marks, ..Edit::default() };
        assert_eq!(e.marked(&[100, 500, 700], 1000, 1500), [(0, 500), (500, 900), (900, 1500)]);
        let back = Edit { reverse: true, ..Edit::default() };
        assert_eq!(back.marked(&[250], 1000, 1000), [(0, 750), (750, 1000)]);
        assert_eq!(back.marked(&[], 1000, 1000), [(0, 1000)]);
        assert_eq!(Edit::from_json(&e.to_json()), e);
    }

    #[test]
    fn a_tune_is_sliced_where_its_notes_change() {
        let rate = 48_000.0;
        // Three notes run together with no hit between them, after a little silence.
        let mut phase = 0.0f32;
        let tune = (0..3 * 14_400).map(|i| {
            let key = [57.0f32, 60.0, 64.0][i / 14_400];
            phase += 440.0 * 2f32.powf((key - 69.0) / 12.0) / rate;
            0.4 * (std::f32::consts::TAU * phase).sin()
        });
        let s = Sample::mono(rate, std::iter::repeat_n(0.0, 4800).chain(tune).collect());
        let e = Edit { slicing: Slicing::Notes, ..Edit::default() };
        let (out, slices) = e.apply(&s, Heard::default(), 120.0, 0, false);
        assert_eq!(slices.len(), 3, "{slices:?}");
        for (k, (from, to)) in slices.iter().enumerate() {
            assert!(from.abs_diff(4800 + k * 14_400) < 1500, "{slices:?}");
            assert_eq!(*to, slices.get(k + 1).map_or(out.len(), |next| next.0), "each runs to the next");
        }
        let hush = Sample::mono(rate, vec![0.0; 4800]);
        assert_eq!(e.apply(&hush, Heard::default(), 120.0, 0, false).1, [(0, 4800)], "no tune: the whole");
        assert_eq!(Edit::from_json(&e.to_json()), e);
    }

    #[test]
    fn the_sides_are_levelled_made_one_changed_over_and_turned_over() {
        let s = Sample::stereo(1000.0, vec![0.6, 0.2, 0.6, 0.2], vec![-0.1, -0.1, 0.1, 0.1]);
        let made = |e: Edit| e.apply(&s, Heard::default(), 120.0, 0, false).0;
        let near = |got: &[f32], want: [f32; 4]| got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
        let level = made(Edit { level: true, ..Edit::default() });
        assert!(near(&level.left, [0.2, -0.2, 0.2, -0.2]) && near(&level.right, [-0.1, -0.1, 0.1, 0.1]));
        let mono = made(Edit { mono: true, ..Edit::default() });
        assert!(near(&mono.left, [0.25, 0.05, 0.35, 0.15]) && mono.left == mono.right);
        let swap = made(Edit { swap: true, invert: true, ..Edit::default() });
        assert!(near(&swap.left, [0.1, 0.1, -0.1, -0.1]) && near(&swap.right, [-0.6, -0.2, -0.6, -0.2]));
        let all = Edit { level: true, mono: true, swap: true, invert: true, ..Edit::default() };
        assert!(near(&made(all).right, [-0.05, 0.15, -0.15, 0.05]), "levelled first, then made one");
        assert_eq!(Edit::from_json(&all.to_json()), all);
        assert!(!all.is_plain() && !Edit::from_json(&json!({})).mono, "an older file has none of them");
    }

    #[test]
    fn the_part_that_sounds_is_found_with_a_little_room() {
        let rate = 48_000.0;
        // A second of hiss far below the sound, half a second of sound that dies away, a second of nothing.
        let mut sound: Vec<f32> = (0..48_000).map(|i| if i % 2 == 0 { 0.0002 } else { -0.0002 }).collect();
        sound.extend((0..24_000).map(|i| 0.5 * (i as f32 * 0.05).sin() * (-(i as f32) / 4000.0).exp()));
        sound.extend(vec![0.0; 48_000]);
        let (from, to) = sounding(&Sample::mono(rate, sound));
        let (from, to) = (from * 120_000.0, to * 120_000.0);
        assert!((47_800.0..=48_010.0).contains(&from), "just before the sound: {from}");
        assert!((60_000.0..=73_000.0).contains(&to), "where it has died away, not where it is loud: {to}");
        assert_eq!(sounding(&Sample::mono(rate, vec![0.0; 100])), (0.0, 1.0));
        assert_eq!(sounding(&Sample::mono(rate, Vec::new())), (0.0, 1.0));
        assert_eq!(sounding(&Sample::mono(rate, vec![0.5; 100])), (0.0, 1.0), "all of it sounds");
    }

    #[test]
    fn edits_survive_json() {
        let e = Edit { fade_in: 20, semis: -3, fit_key: true, slicing: Slicing::Hits, gain: 2.5, ..Edit::default() };
        assert_eq!(Edit::from_json(&e.to_json()), e);
        assert!(Edit::default().is_plain() && !e.is_plain());
    }
}
