//! The song's pulse: the tempos it can have, where a step of it lies in bars and in seconds, and the metronome that
//! says the beats aloud.

use djsugar_studio as studio;
use studio::instrument::{DRUM_KEYS, InstrumentSpec, Kind as Inst, drum};

use super::render::TICK;
use super::{Project, STEP, sizes};

/// The slowest and fastest a song goes, in beats a minute.
pub const TEMPOS: (f32, f32) = (20.0, 400.0);

/// `bpm` as a song can have it: within [`TEMPOS`], to a thousandth.
pub fn tempo(bpm: f32) -> f32 {
    if bpm.is_finite() { (bpm.clamp(TEMPOS.0, TEMPOS.1) * 1000.0).round() / 1000.0 } else { 120.0 }
}

/// The metronome's sounds.
pub const CLICKS: [&str; 5] = ["Rim", "Tick", "Wood", "Beep", "Hat"];
/// Clicks to a beat: on it, and halves, thirds and quarters of it.
pub const SPLITS: [(&str, u8); 4] = [("Beats", 1), ("1/2", 2), ("Triplets", 3), ("1/4", 4)];
/// The quietest and loudest the metronome is set, in dB.
pub const CLICK_DB: (f32, f32) = (-30.0, 12.0);

/// How the metronome sounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    /// Which of [`CLICKS`].
    pub sound: u8,
    pub db: f32,
    /// The first beat of a bar is higher and louder.
    pub accent: bool,
    /// Clicks to a beat, of [`SPLITS`].
    pub split: u8,
}

impl Default for Click {
    fn default() -> Self {
        Click { sound: 0, db: 0.0, accent: true, split: 1 }
    }
}

impl Click {
    /// What plays it, and the keys of a bar's first beat and of the others.
    pub fn voice(&self) -> (InstrumentSpec, [u8; 2]) {
        // The rim is a real drum's, which has one pitch: its accent is only louder.
        if self.sound == 0 || usize::from(self.sound) >= CLICKS.len() {
            return (InstrumentSpec::new(Inst::Drums), [DRUM_KEYS[1]; 2]);
        }
        let mut spec = InstrumentSpec::new(Inst::Drum);
        spec.params = drum::PARAMS.iter().map(|d| d.default).collect();
        // Each is one short hit: its pitch, how long it rings, what of it is body, noise, metal and click.
        let knobs: &[(usize, f32)] = match self.sound {
            1 => &[(drum::PITCH, 100.0), (drum::DECAY, 0.05), (drum::BODY, 0.6), (drum::CLICK, 1.0)],
            2 => &[(drum::PITCH, 84.0), (drum::DECAY, 0.14), (drum::OVERTONE, 0.5), (drum::RATIO, 2.7)],
            3 => &[(drum::PITCH, 81.0), (drum::DECAY, 0.24), (drum::CLICK, 0.0)],
            _ => &[(drum::BODY, 0.0), (drum::METAL, 1.0), (drum::NOISE, 0.4), (drum::NOISE_DECAY, 0.12)],
        };
        for &(i, v) in [(drum::DROP, 0.0), (drum::VOLUME, 0.0)].iter().chain(knobs) {
            spec.params[i] = v;
        }
        (spec, [drum::HOME + 7, drum::HOME])
    }

    /// Its notes over the song's steps `from..to`, from the first of them on.
    pub fn notes(&self, p: &Project, from: i64, to: i64) -> Vec<studio::Note> {
        let [first, other] = self.voice().1;
        let tick = i64::from(STEP) * TICK;
        let split = i64::from(self.split.clamp(1, 4));
        let mut out = Vec::new();
        for (b, bar) in p.beats(from, to) {
            let beat = sizes(p.sig_at(b.max(0) as u32)).1 * tick;
            let (key, loud) = match (self.accent, bar) {
                (true, true) => (first, 1.0),
                (true, false) => (other, 0.55),
                (false, _) => (other, 0.75),
            };
            for k in 0..split {
                let at = (b - from) * tick + beat * k / split;
                if at < (to - from) * tick {
                    let (key, loud) = if k == 0 { (key, loud) } else { (other, 0.28) };
                    out.push(studio::Note::new(at, tick.min(beat / split), key, loud));
                }
            }
        }
        out
    }

    /// As words, for [`Click::read`].
    pub fn words(&self) -> String {
        let accent = if self.accent { "" } else { " click-plain" };
        format!("click-sound={} click-db={} click-split={}{accent}", self.sound, self.db, self.split)
    }

    pub fn read(text: &str) -> Click {
        let mut c = Click::default();
        for w in text.split_whitespace() {
            match w.split_once('=') {
                Some(("click-sound", v)) => {
                    c.sound = v.parse().ok().filter(|&n| usize::from(n) < CLICKS.len()).unwrap_or(0);
                }
                Some(("click-db", v)) => {
                    let db: f32 = v.parse().unwrap_or(0.0);
                    c.db = if db.is_finite() { db.clamp(CLICK_DB.0, CLICK_DB.1) } else { 0.0 };
                }
                Some(("click-split", v)) => {
                    c.split = v.parse().ok().filter(|n| SPLITS.iter().any(|s| s.1 == *n)).unwrap_or(1);
                }
                None if w == "click-plain" => c.accent = false,
                _ => {}
            }
        }
        c
    }
}

impl Project {
    /// Which bar, beat of it and step of the beat `step` is in, each from 1, as the metre lane has them.
    pub fn bar_beat(&self, step: f32) -> (u32, u32, u32) {
        let step = step.max(0.0) as i64;
        let (mut at, mut bars) = (0, 0);
        loop {
            let (bar, beat) = sizes(self.sig_at(at as u32));
            // Whole bars until the next metre, which starts one of its own.
            let next = self.metre.iter().map(|m| i64::from(m.0)).find(|&m| m > at).unwrap_or(i64::MAX);
            let end = step.min(next);
            if step < next {
                let (n, within) = ((end - at) / bar, (end - at) % bar);
                return ((bars + n) as u32 + 1, (within / beat) as u32 + 1, (within % beat) as u32 + 1);
            }
            bars += (next - at + bar - 1) / bar;
            at = next;
        }
    }

    /// The metre `sig` from the bar of `step` on, until the next change there is; the one before it going on takes the
    /// change away. From the first bar, or with no `step`, it is the song's own.
    pub fn put_metre(&mut self, step: Option<u32>, sig: (u8, u8)) {
        let at = step.map_or(0, |s| self.bar_start(s));
        let i = self.metre.partition_point(|m| m.0 < at);
        if self.metre.get(i).is_some_and(|m| m.0 == at) {
            self.metre.remove(i);
        }
        if at == 0 {
            self.sig = sig;
        } else if self.sig_at(at) != sig {
            self.metre.insert(i, (at, sig));
        }
    }

    /// Seconds of the song before `step`, through every tempo change.
    pub fn seconds_at(&self, step: f32) -> f64 {
        let step = f64::from(step.max(0.0));
        let (mut at, mut bpm, mut secs) = (0.0, f64::from(self.bpm), 0.0);
        // A step at a tempo that glides evenly from `a` to `b` over `len` steps.
        let over = |a: f64, b: f64, len: f64| {
            let beats = len / 4.0;
            if (b - a).abs() < 1e-9 { beats * 60.0 / a } else { beats * 60.0 * (b / a).ln() / (b - a) }
        };
        for &(s, to) in &self.tempo {
            let (s, to) = (f64::from(s), f64::from(to));
            if s >= step {
                let here = bpm + (to - bpm) * (step - at) / (s - at).max(1e-9);
                return secs + over(bpm, here, step - at);
            }
            secs += over(bpm, to, s - at);
            (at, bpm) = (s, to);
        }
        secs + over(bpm, bpm, step - at)
    }
}

#[cfg(test)]
mod tests {
    use super::super::render::{self, tempo_map};
    use super::*;

    #[test]
    fn bars_beats_and_seconds_follow_the_songs_own_changes() {
        let mut p = Project { sig: (4, 4), metre: vec![(32, (3, 4)), (50, (7, 8))], ..Project::default() };
        assert_eq!((p.bar_beat(0.0), p.bar_beat(21.9)), ((1, 1, 1), (2, 2, 2)));
        assert_eq!((p.bar_beat(31.0), p.bar_beat(32.0), p.bar_beat(44.0)), ((2, 4, 4), (3, 1, 1), (4, 1, 1)));
        // Cut short by the next metre, a bar still counts.
        assert_eq!((p.bar_beat(50.0), p.bar_beat(53.0), p.bar_beat(64.0)), ((5, 1, 1), (5, 2, 2), (6, 1, 1)));
        p.bpm = 120.0;
        assert_eq!(p.seconds_at(32.0), 4.0);
        p.tempo = vec![(16, 160.0), (32, 80.0)];
        let mut m = tempo_map(&p, 0);
        m.prepare(1000.0);
        for step in [0.0f32, 5.0, 16.0, 20.5, 32.0, 90.0] {
            let want = m.sample_at(f64::from(step) * f64::from(STEP) * TICK as f64) / 1000.0;
            assert!((p.seconds_at(step) - want).abs() < 1e-3, "{step}: {} for {want}", p.seconds_at(step));
        }
    }

    #[test]
    fn every_click_is_heard_short_and_its_beats_are_the_metres() {
        let p = Project { sig: (6, 8), ..Project::default() };
        let c = Click { split: 2, ..Click::default() };
        let tick = i64::from(STEP) * TICK;
        let notes = c.notes(&p, 0, 12);
        assert_eq!(notes.len(), 12, "six eighths halved");
        assert_eq!((notes[1].start, notes[2].start), (tick, 2 * tick));
        assert!(notes[0].velocity > notes[2].velocity && notes[2].velocity > notes[1].velocity);
        let plain = Click { accent: false, ..Click::default() }.notes(&p, 0, 12);
        assert!(plain.iter().all(|n| n.velocity == plain[0].velocity && n.key == plain[0].key));
        for sound in 0..CLICKS.len() as u8 {
            let mut sp = studio::Project::new("Click");
            render::click(&mut sp, &Project::default(), 0, 0, 16, &Click { sound, ..Click::default() });
            let (bank, setup) = (studio::Bank::default(), render::setup(48_000.0));
            let span = (0, 4 * studio::PPQ);
            let out = studio::render(&sp, &bank, &setup, studio::Target::Master, span, 0.0).left;
            let loud = |x: &[f32]| x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            let beat = 24_000;
            assert!(loud(&out[..2000]) > 0.1, "{}: {}", CLICKS[usize::from(sound)], loud(&out[..2000]));
            assert!(loud(&out[beat * 9 / 10..beat - 200]) < 0.02, "{} rings on", CLICKS[usize::from(sound)]);
        }
    }

    #[test]
    fn a_metre_is_put_on_the_song_or_from_a_bar_on() {
        let mut p = Project::default();
        p.put_metre(None, (7, 8));
        assert_eq!((p.sig, p.metre.len()), ((7, 8), 0));
        p.put_metre(Some(30), (3, 4));
        assert_eq!(p.metre, [(28, (3, 4))], "from the bar it is in");
        p.put_metre(Some(28), (5, 4));
        assert_eq!(p.metre, [(28, (5, 4))]);
        p.put_metre(Some(28), (7, 8));
        assert!(p.metre.is_empty(), "the metre before it goes on");
        p.put_metre(Some(3), (4, 4));
        assert_eq!((p.sig, p.metre.len()), ((4, 4), 0), "from the first bar it is the song's own");
    }

    #[test]
    fn a_click_is_kept_in_words_and_broken_words_are_left() {
        let c = Click { sound: 3, db: -6.5, accent: false, split: 3 };
        assert_eq!(Click::read(&c.words()), c);
        assert_eq!(Click::read("click-sound=99 click-db=NaN click-split=7 x"), Click::default());
        assert_eq!((tempo(1.0), tempo(9999.0), tempo(127.123_46), tempo(f32::NAN)), (20.0, 400.0, 127.123, 120.0));
    }
}
