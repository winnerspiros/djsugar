//! What a preset sounds like, in words to find it by: heard in a note of it, so a preset is never told wrong and a
//! new one is told by itself.

use super::{Family, PRESETS, Preset};
use crate::sample::Bank;

/// A word for a sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trait {
    /// Among the brightest third of its family, or the darkest.
    Bright,
    Dark,
    /// Over while the key is still down, or ringing on well after it.
    Short,
    Long,
    /// Rising by and by.
    Slow,
    /// Different on the two sides.
    Wide,
    /// Changing all the while.
    Moving,
}

impl Trait {
    pub const ALL: [Trait; 7] =
        [Trait::Bright, Trait::Dark, Trait::Short, Trait::Long, Trait::Slow, Trait::Wide, Trait::Moving];

    pub fn name(self) -> &'static str {
        match self {
            Trait::Bright => "Bright",
            Trait::Dark => "Dark",
            Trait::Short => "Short",
            Trait::Long => "Long",
            Trait::Slow => "Slow",
            Trait::Wide => "Wide",
            Trait::Moving => "Moving",
        }
    }
}

/// The words that fit a preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Traits(u8);

impl Traits {
    pub fn has(self, t: Trait) -> bool {
        self.0 >> t as u8 & 1 == 1
    }

    pub fn with(self, t: Trait, on: bool) -> Self {
        let bit = 1 << t as u8;
        Self(if on { self.0 | bit } else { self.0 & !bit })
    }

    /// Whether every word of `wanted` fits.
    pub fn fit(self, wanted: Traits) -> bool {
        self.0 & wanted.0 == wanted.0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn names(self) -> impl Iterator<Item = &'static str> {
        Trait::ALL.into_iter().filter(move |t| self.has(*t)).map(Trait::name)
    }
}

const RATE: f32 = 48_000.0;
/// The least frames a look at the sound takes, the looks the key is down for, and those after it.
const LOOK: usize = 960;
const DOWN: usize = 50;
const AFTER: usize = 30;

/// What a note of `p` sounds like, and how bright it is: the mean of its pitches in octaves.
fn heard(p: &Preset, bank: &Bank) -> (Traits, f32) {
    let mut inst = p.spec().build(bank, RATE);
    let key = p.audition_key();
    // Whole turns of the note a look, or a low one would seem to waver.
    let period = RATE / crate::dsp::key_to_hz(f32::from(key));
    let look = ((LOOK as f32 / period).ceil() * period).round() as usize;
    inst.note_on(key, 0.8);
    let mut looks = [(0.0f32, 0.0f32); DOWN + AFTER];
    let (mut middle, mut sides) = (0.0f32, 0.0f32);
    let (mut l, mut r) = (vec![0.0f32; look], vec![0.0f32; look]);
    let mut last = 0.0f32;
    for (n, to) in looks.iter_mut().enumerate() {
        if n == DOWN {
            inst.note_off(key);
        }
        l.fill(0.0);
        r.fill(0.0);
        inst.render(&mut l, &mut r);
        // A sound's steps from frame to frame against its size are how high it is.
        let (mut power, mut steps) = (0.0f32, 0.0f32);
        for (l, r) in l.iter().zip(&r) {
            let (m, s) = ((l + r) * 0.5, (l - r) * 0.5);
            (power, steps) = (power + m * m, steps + (m - last) * (m - last));
            (middle, sides, last) = (middle + m * m, sides + s * s, m);
        }
        let hz = (steps / power.max(1e-12)).sqrt() * RATE / std::f32::consts::TAU;
        *to = (10.0 * (power / look as f32).max(1e-10).log10(), hz.max(20.0).log2());
    }
    let most = looks.iter().map(|l| l.0).fold(f32::MIN, f32::max);
    let loud = |n: usize| looks[n].0 - most;
    let up = (0..DOWN).find(|&n| loud(n) > -6.0).unwrap_or(0);
    // How it wavers about its own way up or down, look by look.
    let waver = |of: fn(&(f32, f32)) -> f32| {
        // Past its start, which moves in every sound.
        let part = &looks[(up + 8).min(DOWN - 10)..DOWN];
        let bends = part.windows(5).map(|w| (of(&w[2]) - (of(&w[0]) + of(&w[4])) * 0.5).abs());
        bends.sum::<f32>() / part.len().max(1) as f32
    };
    let held = loud(DOWN - 5) > -30.0;
    let drum = matches!(p.family, Family::Kit | Family::Drum);
    let t = Traits::default()
        .with(Trait::Short, !held)
        .with(Trait::Long, loud(DOWN + 20) > -30.0)
        .with(Trait::Slow, up >= 8)
        .with(Trait::Wide, sides > middle * 0.03)
        .with(Trait::Moving, held && !drum && (waver(|l| l.0) > 0.5 || waver(|l| l.1) > 0.08));
    let sounding = looks.iter().filter(|l| l.0 > most - 20.0);
    let (sum, count) = sounding.fold((0.0, 0.0), |(s, n), l| (s + l.1, n + 1.0f32));
    (t, sum / count.max(1.0))
}

/// The words for every preset, in their order. It plays them all: a second or so of work.
pub fn listen() -> Vec<Traits> {
    let bank = Bank::default();
    let mut all: Vec<(Traits, f32)> = PRESETS.iter().map(|p| heard(p, &bank)).collect();
    for f in Family::ALL {
        let mut of: Vec<usize> = (0..all.len()).filter(|&i| PRESETS[i].family == f).collect();
        of.sort_by(|&a, &b| all[a].1.total_cmp(&all[b].1));
        let third = of.len() / 3;
        of[..third].iter().for_each(|&i| all[i].0 = all[i].0.with(Trait::Dark, true));
        of[of.len() - third..].iter().for_each(|&i| all[i].0 = all[i].0.with(Trait::Bright, true));
    }
    all.into_iter().map(|a| a.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn presets_are_told_as_they_sound() {
        let all = listen();
        assert_eq!(all.len(), PRESETS.len());
        let of = |name: &str| all[PRESETS.iter().position(|p| p.name == name).unwrap()];
        let is = |name: &str, t: Trait| of(name).has(t);
        assert!(is("Warm pad", Trait::Slow) && !is("Acid line", Trait::Slow));
        assert!(is("Pizz", Trait::Short) && !is("Supersaw", Trait::Short));
        assert!(is("Swell", Trait::Long) && !is("Organ", Trait::Long));
        assert!(is("Whistle", Trait::Dark) && is("Sub floor", Trait::Dark) && is("Sync scream", Trait::Bright));
        assert!(is("Perfect saw", Trait::Wide) && !is("Whistle", Trait::Wide));
        eprintln!("{:?}", Trait::ALL.map(|t| (t.name(), all.iter().filter(|x| x.has(t)).count())));
        assert!(is("Wobble", Trait::Moving) && !is("House organ", Trait::Moving) && !is("Sub floor", Trait::Moving));
        // Every word narrows the list, and none is said of nearly all.
        for t in Trait::ALL {
            let n = all.iter().filter(|x| x.has(t)).count();
            assert!((12..all.len() * 2 / 3).contains(&n), "{}: {n} of {}", t.name(), all.len());
        }
        let both = Traits::default().with(Trait::Bright, true).with(Trait::Dark, true);
        assert!(all.iter().all(|x| !x.fit(both) && x.fit(Traits::default())));
        assert_eq!(both.with(Trait::Dark, false).names().collect::<Vec<_>>(), ["Bright"]);
    }
}
