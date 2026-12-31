//! More strings and bars, by how they are played: muted, touched, strummed, buzzing, bowed by magnets, amplified.

use super::{Engine, Family, Preset};

const fn pluck(name: &'static str, family: Family, volume: f32, knobs: &'static [(usize, f32)]) -> Preset {
    Preset { name, family, engine: Engine::Struck, knobs, rows: &[], volume: Some(volume) }
}

// Knobs: 0 model (0 nylon, 1 steel, 2 harp, 3 bass, 4 koto, 5 marimba, 6 vibraphone, 7 glockenspiel, 8 thumb piano,
// 9 bell, 10 glass, 11 gong), 1 decay, 2 brightness, 3 hardness, 4 where, 5 body, 6 twin, 7 stiffness, 8 damping,
// 9 tremolo, 10 its rate, 11 width, 12 tune, 13 velocity, 15 palm mute, 16 harmonic, 17 pickup, 18 its place,
// 19 pick noise, 20 buzz, 21 endless, 22 amp drive, 23 strum.
pub const PLUCK: [Preset; 24] = [
    pluck(
        "Strummed steel",
        Family::Pluck,
        -4.0,
        &[(0, 1.0), (2, 0.75), (3, 0.75), (4, 0.16), (6, 3.0), (11, 0.7), (19, 0.4), (23, 16.0)],
    ),
    pluck("Strummed nylon", Family::Pluck, 5.5, &[(3, 0.45), (4, 0.24), (5, 0.6), (19, 0.2), (23, 22.0)]),
    pluck(
        "Clean electric",
        Family::Pluck,
        -5.0,
        &[(0, 1.0), (1, 0.55), (2, 0.6), (4, 0.14), (5, 0.0), (17, 0.9), (18, 0.22), (19, 0.2), (22, 0.08)],
    ),
    pluck(
        "Funk electric",
        Family::Pluck,
        -6.5,
        &[(0, 1.0), (1, 0.35), (2, 0.8), (3, 0.9), (4, 0.08), (5, 0.0), (15, 0.15), (17, 1.0), (18, 0.07), (19, 0.5)],
    ),
    pluck(
        "Jazz box",
        Family::Pluck,
        6.0,
        &[(0, 1.0), (1, 0.5), (2, 0.25), (3, 0.35), (4, 0.3), (5, 0.35), (17, 0.7), (18, 0.4)],
    ),
    pluck(
        "Crunch guitar",
        Family::Lead,
        -13.5,
        &[(0, 1.0), (2, 0.6), (3, 0.8), (4, 0.12), (5, 0.0), (8, 0.18), (17, 1.0), (18, 0.1), (19, 0.4), (22, 0.45)],
    ),
    pluck(
        "Lead guitar",
        Family::Lead,
        -16.0,
        &[(0, 1.0), (2, 0.5), (3, 0.7), (5, 0.0), (8, 0.18), (17, 1.0), (18, 0.18), (19, 0.3), (21, 0.35), (22, 0.7)],
    ),
    pluck(
        "Muted chug",
        Family::Pluck,
        -9.0,
        &[
            (0, 1.0),
            (2, 0.5),
            (3, 0.9),
            (4, 0.1),
            (5, 0.0),
            (8, 0.1),
            (12, -12.0),
            (15, 0.6),
            (17, 1.0),
            (19, 0.5),
            (22, 0.6),
        ],
    ),
    pluck(
        "Muted clean",
        Family::Pluck,
        -1.5,
        &[(0, 1.0), (2, 0.55), (3, 0.7), (5, 0.1), (8, 0.12), (15, 0.5), (17, 0.8), (18, 0.2), (19, 0.35)],
    ),
    pluck("Harmonics", Family::Bell, -0.5, &[(0, 1.0), (1, 0.7), (2, 0.6), (4, 0.3), (8, 0.6), (11, 0.7), (16, 1.0)]),
    pluck(
        "Magnet bow",
        Family::Strings,
        -16.5,
        &[
            (0, 1.0),
            (2, 0.35),
            (3, 0.0),
            (4, 0.4),
            (5, 0.2),
            (6, 3.0),
            (8, 0.35),
            (11, 0.7),
            (17, 0.5),
            (18, 0.3),
            (21, 1.0),
        ],
    ),
    pluck(
        "Sitar",
        Family::Pluck,
        -4.5,
        &[(0, 1.0), (1, 0.7), (2, 0.85), (3, 0.85), (4, 0.06), (5, 0.5), (6, 6.0), (8, 0.4), (19, 0.3), (20, 0.8)],
    ),
    pluck(
        "Tanpura",
        Family::Pluck,
        6.0,
        &[(0, 1.0), (1, 0.9), (2, 0.8), (3, 0.4), (4, 0.4), (5, 0.6), (6, 4.0), (8, 0.7), (12, -12.0), (20, 1.0)],
    ),
    pluck(
        "Banjo",
        Family::Pluck,
        -5.5,
        &[(0, 4.0), (1, 0.4), (2, 0.8), (3, 0.95), (4, 0.09), (5, 0.9), (8, 0.25), (19, 0.5)],
    ),
    pluck(
        "Mandolin",
        Family::Pluck,
        -5.5,
        &[(0, 1.0), (1, 0.4), (2, 0.8), (3, 0.9), (4, 0.12), (5, 0.5), (6, 9.0), (11, 0.6), (12, 12.0), (19, 0.4)],
    ),
    pluck(
        "Ukulele",
        Family::Pluck,
        0.0,
        &[(1, 0.35), (2, 0.65), (3, 0.6), (4, 0.25), (5, 0.7), (12, 12.0), (23, 14.0)],
    ),
    pluck("Lute", Family::Pluck, -1.0, &[(2, 0.75), (3, 0.7), (4, 0.12), (5, 0.6), (6, 5.0), (8, 0.35), (19, 0.25)]),
    pluck(
        "Pizzicato section",
        Family::Pluck,
        6.0,
        &[(1, 0.24), (2, 0.55), (3, 0.5), (4, 0.2), (5, 0.8), (6, 14.0), (8, 0.3), (11, 1.0), (23, 6.0)],
    ),
    pluck(
        "Slap bass",
        Family::Bass,
        -7.0,
        &[
            (0, 3.0),
            (1, 0.5),
            (2, 0.9),
            (3, 1.0),
            (4, 0.05),
            (5, 0.0),
            (8, 0.12),
            (17, 0.8),
            (18, 0.12),
            (19, 0.8),
            (20, 0.3),
        ],
    ),
    pluck(
        "Muted bass",
        Family::Bass,
        4.0,
        &[(0, 3.0), (2, 0.4), (3, 0.6), (5, 0.1), (8, 0.1), (15, 0.45), (17, 0.6), (18, 0.25), (19, 0.2)],
    ),
    pluck(
        "Fuzz bass",
        Family::Bass,
        -9.5,
        &[(0, 3.0), (2, 0.6), (3, 0.7), (5, 0.0), (8, 0.12), (17, 0.8), (18, 0.15), (22, 0.6)],
    ),
    pluck("Muted marimba", Family::Bell, 1.5, &[(0, 5.0), (3, 0.6), (5, 0.6), (8, 0.3), (15, 0.35), (19, 0.2)]),
    pluck("Rolled vibes", Family::Bell, -3.0, &[(0, 6.0), (3, 0.4), (8, 0.55), (9, 0.35), (11, 0.8), (23, 45.0)]),
    pluck(
        "Electric thumb piano",
        Family::Pluck,
        -6.5,
        &[(0, 8.0), (3, 0.7), (8, 0.35), (17, 0.7), (18, 0.2), (22, 0.3)],
    ),
];
