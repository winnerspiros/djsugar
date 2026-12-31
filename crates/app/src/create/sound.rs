//! A sample channel's edits: trim, fades, reverse, gain, pitch, fitting to the song's tempo and key,
//! and cutting into slices on its beats or hits. Applied offline when the project is built.

use djsugar_studio::Sample;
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
}

impl Slicing {
    pub const ALL: [Slicing; 4] = [Slicing::Whole, Slicing::Beats, Slicing::Hits, Slicing::Marks];

    pub fn name(self) -> &'static str {
        match self {
            Slicing::Whole => "WHOLE",
            Slicing::Beats => "BEATS",
            Slicing::Hits => "HITS",
            Slicing::Marks => "MARKS",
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
        }
    }
}

/// What a sample was heard to be: its tempo and key, when found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Heard {
    pub bpm: Option<f64>,
    /// Tonic 0 (C) to 11, and whether minor.
    pub key: Option<(u8, bool)>,
}

/// Listens to a sample for its tempo and key.
pub fn hear(s: &Sample) -> Heard {
    let frames: Vec<[f32; 2]> = s.left.iter().zip(&s.right).map(|(l, r)| [*l, *r]).collect();
    let rate = s.rate as u32;
    Heard {
        bpm: sugar_analysis::grid(rate, &frames).map(|g| g.bpm).filter(|b| (40.0..=240.0).contains(b)),
        key: sugar_analysis::key(rate, &frames).map(|k| (k.tonic, k.minor)),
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

impl Edit {
    pub fn is_plain(&self) -> bool {
        *self == Edit::default()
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
        let shift = f32::from(self.semis)
            + if self.fit_key { heard.key.map_or(0.0, |k| f32::from(key_shift(k, root, minor))) } else { 0.0 };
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
    fn an_edit_trims_reverses_and_slices_on_the_beat() {
        let rate = 1000.0;
        let s = Sample::mono(rate, (0..4000).map(|i| i as f32 / 4000.0).collect());
        let e = Edit { start: 0.5, reverse: true, slicing: Slicing::Beats, ..Edit::default() };
        let heard = Heard { bpm: Some(120.0), key: None };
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
        let (out, _) = e.apply(&s, Heard { bpm: Some(120.0), key: None }, 60.0, 0, false);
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
    fn edits_survive_json() {
        let e = Edit { fade_in: 20, semis: -3, fit_key: true, slicing: Slicing::Hits, gain: 2.5, ..Edit::default() };
        assert_eq!(Edit::from_json(&e.to_json()), e);
        assert!(Edit::default().is_plain() && !e.is_plain());
    }
}
