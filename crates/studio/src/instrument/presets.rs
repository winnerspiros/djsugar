//! Ready-made sounds for the built-in instruments: each a name, a family and the knobs it turns
//! away from their defaults. Tuned by ear to sit in a mix at their default volume.

mod analog;
mod boom;
mod deep;
mod fm;
mod heard;
mod more;
mod partials;
mod pluck;
mod quick;
mod tables;
pub mod tags;

use super::deep::at;
use super::{InstrumentSpec, Kind};

/// What a preset is for, so a browser can group them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Bass,
    Lead,
    Keys,
    Pad,
    Pluck,
    Bell,
    Kit,
    /// Bowed, blown and played by a section.
    Strings,
    /// Risers, hits and noises.
    Fx,
    /// One drum a channel.
    Drum,
}

impl Family {
    pub const ALL: [Family; 10] = [
        Family::Bass,
        Family::Lead,
        Family::Keys,
        Family::Pad,
        Family::Pluck,
        Family::Bell,
        Family::Kit,
        Family::Strings,
        Family::Fx,
        Family::Drum,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Family::Bass => "Bass",
            Family::Lead => "Lead",
            Family::Keys => "Keys",
            Family::Pad => "Pad",
            Family::Pluck => "Pluck",
            Family::Bell => "Bell",
            Family::Kit => "Kit",
            Family::Strings => "Strings",
            Family::Fx => "FX",
            Family::Drum => "Drum",
        }
    }
}

/// Which instrument plays a preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Synth,
    Bass808,
    Drums,
    Deep,
    Trio,
    Bass,
    Struck,
    Organ,
    Drum,
    Epiano,
    Piano,
    Boom,
    Fm,
    Partials,
    Analog,
}

impl Engine {
    /// What a browser calls the instrument behind a preset.
    pub fn name(self) -> &'static str {
        match self {
            Engine::Synth => "Classic",
            Engine::Bass808 => "808",
            Engine::Drums => "Kit",
            Engine::Deep => "Deep",
            Engine::Trio => "Trio",
            Engine::Bass => "Bass",
            Engine::Struck => "Struck",
            Engine::Organ => "Organ",
            Engine::Drum => "Drum",
            Engine::Epiano => "Electric",
            Engine::Piano => "Piano",
            Engine::Boom => "Boom",
            Engine::Fm => "FM",
            Engine::Partials => "Additive",
            Engine::Analog => "Analog",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub name: &'static str,
    pub family: Family,
    pub engine: Engine,
    /// (knob, value) pairs; the rest keep their defaults.
    pub knobs: &'static [(usize, f32)],
    /// For the deep synth, rows of its matrix: source, target, amount.
    pub rows: &'static [(usize, usize, f32)],
    /// Its volume in dB, set so the presets sound about as loud as each other.
    pub volume: Option<f32>,
}

impl Preset {
    pub fn spec(&self) -> InstrumentSpec {
        let mut spec = InstrumentSpec::new(match self.engine {
            Engine::Synth => Kind::Synth,
            Engine::Bass808 => Kind::Bass808,
            Engine::Drums => Kind::Drums,
            Engine::Deep => Kind::Deep { table: None },
            Engine::Trio => Kind::Trio,
            Engine::Bass => Kind::Bass,
            Engine::Struck => Kind::Struck,
            Engine::Organ => Kind::Organ,
            Engine::Drum => Kind::Drum,
            Engine::Epiano => Kind::Epiano,
            Engine::Piano => Kind::Piano,
            Engine::Boom => Kind::Boom,
            Engine::Fm => Kind::Fm,
            Engine::Partials => Kind::Partials { image: None },
            Engine::Analog => Kind::Analog,
        });
        let descs = spec.descs();
        spec.params = descs.iter().map(|d| d.default).collect();
        let rows = self.rows.iter().enumerate().flat_map(|(r, &(source, target, amount))| {
            let i = at::ROW + r * at::PER_ROW;
            [(i + at::SOURCE, source as f32), (i + at::TARGET, target as f32), (i + at::AMOUNT, amount)]
        });
        let volume = self.volume.and_then(|v| Some((descs.iter().position(|d| d.name == "Volume")?, v)));
        for (i, v) in self.knobs.iter().copied().chain(rows).chain(volume) {
            if let (Some(p), Some(d)) = (spec.params.get_mut(i), descs.get(i)) {
                *p = v.clamp(d.min, d.max);
            }
        }
        spec
    }

    /// The key that shows it off best when auditioned.
    pub fn audition_key(&self) -> u8 {
        match self.family {
            Family::Bass => 36,
            Family::Kit => 36,
            Family::Pad | Family::Keys | Family::Strings | Family::Fx | Family::Drum => 60,
            _ => 72,
        }
    }
}

/// A preset of the instruments that came first, their volume among the knobs.
const fn first(name: &'static str, family: Family, engine: Engine, knobs: &'static [(usize, f32)]) -> Preset {
    Preset { name, family, engine, knobs, rows: &[], volume: None }
}

// Synth knobs: engine, wave, detune, table, FM ratio/depth/decay, cutoff, resonance, filter env,
// attack, decay, sustain, release, filter decay, volume, glide. Analog waves: 0 saw 1 square 2 tri 3 sine.
const fn s(name: &'static str, family: Family, knobs: &'static [(usize, f32)]) -> Preset {
    first(name, family, Engine::Synth, knobs)
}

const FIRST: [Preset; 32] = [
    s("Sub floor", Family::Bass, &[(1, 3.0), (7, 400.0), (9, 0.5), (10, 2.0), (12, 1.0), (13, 80.0), (15, -4.0)]),
    s("Reese", Family::Bass, &[(2, 18.0), (7, 700.0), (8, 0.3), (9, 1.5), (12, 1.0), (13, 120.0), (15, -9.0)]),
    s("Acid line", Family::Bass, &[(1, 1.0), (7, 350.0), (8, 0.8), (9, 4.0), (11, 200.0), (12, 0.3), (14, 180.0)]),
    s("Rubber", Family::Bass, &[(0, 2.0), (4, 1.0), (5, 3.0), (6, 180.0), (11, 400.0), (12, 0.5), (15, -6.0)]),
    s("Pluck bass", Family::Bass, &[(7, 300.0), (9, 3.5), (11, 250.0), (12, 0.0), (13, 120.0), (14, 140.0)]),
    first("808 long", Family::Bass, Engine::Bass808, &[(1, 2600.0), (2, 0.4), (3, 90.0)]),
    first("808 punch", Family::Bass, Engine::Bass808, &[(1, 700.0), (2, 0.6), (4, 20.0)]),
    first("808 dirty", Family::Bass, Engine::Bass808, &[(1, 1600.0), (2, 1.0)]),
    s("Supersaw", Family::Lead, &[(2, 22.0), (7, 6000.0), (9, 1.0), (10, 5.0), (13, 350.0), (15, -10.0)]),
    s("Square lead", Family::Lead, &[(1, 1.0), (2, 6.0), (7, 3000.0), (9, 1.5), (13, 200.0), (15, -10.0)]),
    s("Glide lead", Family::Lead, &[(7, 2500.0), (8, 0.4), (9, 2.0), (13, 250.0), (15, -9.0), (16, 120.0)]),
    s("Whistle", Family::Lead, &[(1, 3.0), (10, 40.0), (12, 0.9), (13, 300.0), (15, -6.0)]),
    s("Hollow", Family::Lead, &[(0, 1.0), (3, 0.6), (7, 5000.0), (10, 10.0), (13, 300.0), (15, -8.0)]),
    s("E-piano", Family::Keys, &[(0, 2.0), (4, 1.0), (5, 1.8), (6, 900.0), (11, 1500.0), (12, 0.25), (13, 500.0)]),
    s("Organ", Family::Keys, &[(1, 2.0), (2, 4.0), (7, 8000.0), (10, 5.0), (12, 1.0), (13, 80.0), (15, -8.0)]),
    s("Clav", Family::Keys, &[(1, 1.0), (7, 1800.0), (8, 0.5), (9, 3.0), (11, 300.0), (12, 0.2), (14, 150.0)]),
    s("Stab", Family::Keys, &[(2, 12.0), (7, 900.0), (9, 4.0), (11, 220.0), (12, 0.0), (13, 160.0), (15, -9.0)]),
    s("Warm pad", Family::Pad, &[(2, 9.0), (7, 1500.0), (9, 0.6), (10, 900.0), (11, 2000.0), (12, 0.8), (13, 2500.0)]),
    s("Glass pad", Family::Pad, &[(0, 1.0), (3, 0.85), (7, 7000.0), (10, 600.0), (12, 0.9), (13, 3000.0)]),
    s("Dark choir", Family::Pad, &[(1, 2.0), (2, 14.0), (7, 900.0), (8, 0.5), (10, 1200.0), (13, 3500.0)]),
    s("Swell", Family::Pad, &[(2, 16.0), (7, 600.0), (9, 3.0), (10, 2500.0), (13, 3000.0), (14, 4000.0)]),
    s("Pluck", Family::Pluck, &[(7, 600.0), (9, 4.0), (11, 220.0), (12, 0.0), (13, 220.0), (14, 160.0)]),
    s("Pizz", Family::Pluck, &[(1, 2.0), (7, 1200.0), (9, 3.0), (11, 120.0), (12, 0.0), (13, 120.0), (14, 90.0)]),
    s("Harp", Family::Pluck, &[(0, 1.0), (3, 0.3), (11, 900.0), (12, 0.0), (13, 900.0), (15, -5.0)]),
    s("Chip", Family::Pluck, &[(1, 1.0), (7, 12_000.0), (11, 150.0), (12, 0.3), (13, 60.0), (15, -12.0)]),
    s("Bell", Family::Bell, &[(0, 2.0), (4, 3.5), (5, 3.0), (6, 1400.0), (11, 2500.0), (12, 0.0), (13, 2000.0)]),
    s("Mallet", Family::Bell, &[(0, 2.0), (4, 4.0), (5, 2.0), (6, 120.0), (11, 500.0), (12, 0.0), (13, 400.0)]),
    s("Music box", Family::Bell, &[(0, 2.0), (4, 5.0), (5, 1.5), (6, 600.0), (11, 900.0), (12, 0.0), (13, 900.0)]),
    first("Studio kit", Family::Kit, Engine::Drums, &[]),
    first("Boom kit", Family::Kit, Engine::Drums, &[(1, -3.0), (2, 1.8), (7, -2.0), (8, 1.4), (10, -2.0), (14, 0.6)]),
    first(
        "Tight kit",
        Family::Kit,
        Engine::Drums,
        &[(1, 2.0), (2, 0.5), (7, 2.0), (8, 0.6), (13, 3.0), (14, 0.5), (17, 0.5)],
    ),
    first(
        "Trap kit",
        Family::Kit,
        Engine::Drums,
        &[(2, 2.5), (6, -60.0), (9, 2.0), (10, 3.0), (12, -3.0), (13, 4.0), (14, 0.4)],
    ),
];

/// The presets as they came, set by set.
const PARTS: [&[Preset]; 16] = [
    &FIRST,
    &deep::PRESETS,
    &quick::TRIO,
    &quick::BASS,
    &quick::STRUCK,
    &more::ORGAN,
    &more::DRUM,
    &more::EPIANO,
    &more::PIANO,
    &boom::BOOM,
    &pluck::PLUCK,
    &fm::PRESETS,
    &more::ORGAN_MORE,
    &tables::PRESETS,
    &partials::PRESETS,
    &analog::PRESETS,
];

const COUNT: usize = {
    let (mut part, mut n) = (0, 0);
    while part < PARTS.len() {
        n += PARTS[part].len();
        part += 1;
    }
    n
};

/// Every preset. A song keeps them by name and the app by place, so new ones go at the end and none is renamed.
pub static PRESETS: [Preset; COUNT] = {
    let mut out = [FIRST[0]; COUNT];
    let parts = PARTS;
    let (mut part, mut n) = (0, 0);
    while part < parts.len() {
        let mut i = 0;
        while i < parts[part].len() {
            out[n] = parts[part][i];
            (i, n) = (i + 1, n + 1);
        }
        part += 1;
    }
    out
};

/// The presets of `family`, with their places in [`PRESETS`].
pub fn of(family: Family) -> impl Iterator<Item = (usize, &'static Preset)> {
    PRESETS.iter().enumerate().filter(move |(_, p)| p.family == family)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Bank;

    #[test]
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    fn every_preset_sounds_clean_and_in_range() {
        for p in &PRESETS {
            let mut inst = p.spec().build(&Bank::default(), 48_000.0);
            let key = p.audition_key();
            inst.note_on(key, 0.8);
            let (mut l, mut r) = (vec![0.0; 24_000], vec![0.0; 24_000]);
            for (a, b) in l.chunks_mut(128).zip(r.chunks_mut(128)) {
                inst.render(a, b);
            }
            let peak = l.iter().chain(&r).fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(l.iter().all(|x| x.is_finite()), "{} is finite", p.name);
            assert!(peak > 0.01, "{} is heard: {peak}", p.name);
            assert!(peak < 1.5, "{} does not blast: {peak}", p.name);
        }
    }

    #[test]
    fn every_preset_turns_each_knob_once_within_its_range() {
        for p in &PRESETS {
            let spec = p.spec();
            let descs = spec.descs();
            let mut knobs: Vec<usize> = p.knobs.iter().map(|k| k.0).collect();
            knobs.sort_unstable();
            assert!(knobs.windows(2).all(|w| w[0] != w[1]), "{} turns a knob twice", p.name);
            for &(i, v) in p.knobs {
                assert!(v >= descs[i].min && v <= descs[i].max, "{}: {} at {v}", p.name, descs[i].name);
                assert!(spec.choices(i).is_none() || v == v.round(), "{}: {} at {v}", p.name, descs[i].name);
            }
            assert!(
                p.rows.len() <= crate::instrument::deep::patch::ROWS && (p.rows.is_empty() || p.engine == Engine::Deep)
            );
            let kept: InstrumentSpec = serde_json::from_str(&serde_json::to_string(&spec).unwrap()).unwrap();
            assert_eq!(kept, spec);
        }
    }

    #[test]
    fn every_family_has_presets_and_names_are_unique() {
        for f in Family::ALL {
            assert!(of(f).count() >= 3, "{}", f.name());
        }
        let mut names: Vec<_> = PRESETS.iter().map(|p| p.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), PRESETS.len());
    }
}
