//! Settings to start from, for every effect that has a name for them.

use super::EffectKind;

/// One effect's knobs under a name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preset {
    pub name: &'static str,
    /// Knobs by place, in their own units; the rest stay at their defaults.
    pub knobs: &'static [(u8, f32)],
}

pub(super) const fn p(name: &'static str, knobs: &'static [(u8, f32)]) -> Preset {
    Preset { name, knobs }
}

impl EffectKind {
    /// Settings to start from; none for a plugin or an effect that needs none.
    pub fn presets(&self) -> &'static [Preset] {
        match self {
            EffectKind::Distortion => DRIVE,
            EffectKind::Filter => FILTER,
            EffectKind::Delay => DELAY,
            EffectKind::Reverb => REVERB,
            EffectKind::Chorus => CHORUS,
            EffectKind::Compressor => COMP,
            EffectKind::Phaser => PHASER,
            EffectKind::Flanger => FLANGER,
            EffectKind::Gate => GATE,
            EffectKind::Limiter => LIMIT,
            EffectKind::Clipper => CLIP,
            EffectKind::Width => WIDTH,
            EffectKind::Transient => PUNCH,
            EffectKind::Eq => EQ,
            EffectKind::Duck => DUCK,
            EffectKind::ParamEq | EffectKind::LinearEq => EQ7,
            EffectKind::Graphic => EQ10,
            EffectKind::LiveEq => LIVE,
            EffectKind::Hush => HUSH,
            EffectKind::Loud => LOUD,
            EffectKind::Replay => REPLAY,
            EffectKind::Multiband => MULTI,
            EffectKind::DeEss => DEESS,
            EffectKind::Air => AIR,
            EffectKind::Bass => BASS,
            EffectKind::Crush => CRUSH,
            EffectKind::Tape => TAPE,
            EffectKind::Amp => AMP,
            EffectKind::Shaper => SHAPER,
            EffectKind::Plate => PLATE,
            EffectKind::Shimmer => SHIMMER,
            EffectKind::Taps => TAPS,
            EffectKind::Bands => BANDS,
            EffectKind::Tremolo => TREMOLO,
            EffectKind::Rotary => ROTARY,
            EffectKind::StepGate => STEPS,
            EffectKind::Beat => BEAT,
            EffectKind::PitchShift => PITCH,
            EffectKind::Tune => TUNE,
            EffectKind::FreqShift => SHIFT,
            EffectKind::Vocoder => VOCODER,
            EffectKind::Vowel => VOWEL,
            EffectKind::Resonator => STRINGS,
            EffectKind::Stereo => STEREO,
            EffectKind::Space => SPACE,
            EffectKind::Grain => super::grain::GRAIN_PRESETS,
            EffectKind::Smear => super::smear::SMEAR_PRESETS,
            EffectKind::Imager => super::imager::IMAGER_PRESETS,
            EffectKind::Heat => super::heat::HEAT_PRESETS,
            EffectKind::Double => super::double::DOUBLE_PRESETS,
            EffectKind::Strip => super::strip::STRIP_PRESETS,
            EffectKind::Vinyl => super::vinyl::VINYL_PRESETS,
            EffectKind::Blur => super::blur::BLUR_PRESETS,
            EffectKind::Rig => super::rig::RIG_PRESETS,
            EffectKind::Pump => super::pump::PUMP_PRESETS,
            EffectKind::Rider => super::rider::RIDER_PRESETS,
            EffectKind::Tilt => super::tilt::TILT_PRESETS,
            EffectKind::Formant => super::formant::FORMANT_PRESETS,
            EffectKind::Dehum => super::dehum::DEHUM_PRESETS,
            EffectKind::Tame => super::tame::TAME_PRESETS,
            EffectKind::Carve => super::carve::CARVE_PRESETS,
            EffectKind::Opto => super::opto::OPTO_PRESETS,
            EffectKind::Harmony => super::harmony::HARMONY_PRESETS,
            EffectKind::Looper => super::looper::LOOP_PRESETS,
            EffectKind::Sweep => super::sweep::SWEEP_PRESETS,
            EffectKind::Rise => super::rise::RISE_PRESETS,
            EffectKind::Voice => super::voice::VOICE_PRESETS,
            EffectKind::Drums => super::drums::DRUMS_PRESETS,
            EffectKind::Master => super::master::MASTER_PRESETS,
            EffectKind::Warp => super::warp::WARP_PRESETS,
            EffectKind::Lows => super::lows::LOWS_PRESETS,
            EffectKind::Lush => super::lush::LUSH_PRESETS,
            EffectKind::Sift => super::sift::SIFT_PRESETS,
            EffectKind::Throw => super::throw::THROW_PRESETS,
            EffectKind::Backwards => super::backwards::BACKWARDS_PRESETS,
            EffectKind::Tuner | EffectKind::Plugin(_) => &[],
        }
    }
}

const DRIVE: &[Preset] = &[
    p("Warm", &[(0, 6.0), (2, 9000.0), (4, -2.0)]),
    p("Bass growl", &[(0, 20.0), (2, 3500.0), (3, 0.6), (4, -8.0)]),
    p("Hard edge", &[(0, 18.0), (1, 1.0), (2, 12_000.0), (4, -8.0)]),
    p("Metal fold", &[(0, 14.0), (1, 2.0), (3, 0.7), (4, -9.0)]),
    p("Lo-fi bits", &[(0, 36.0), (1, 3.0), (2, 7000.0), (4, 0.0)]),
];
const FILTER: &[Preset] = &[
    p("Dark", &[(1, 500.0), (2, 0.2)]),
    p("Thin", &[(0, 1.0), (1, 600.0)]),
    p("Wobble", &[(1, 400.0), (2, 0.6), (3, 0.5), (4, 2.5)]),
    p("Slow sweep", &[(1, 1200.0), (2, 0.4), (3, 16.0), (4, 3.0)]),
    p("Touch wah", &[(0, 2.0), (1, 350.0), (2, 0.7), (8, 3.5)]),
    p("Acid", &[(1, 300.0), (2, 0.85), (3, 2.0), (4, 2.0), (6, 1.0), (7, 9.0)]),
    p("Telephone", &[(0, 2.0), (1, 1500.0), (2, 0.4)]),
];
const DELAY: &[Preset] = &[
    p("Slapback", &[(0, 110.0), (1, 0.0), (2, 0.0), (5, 0.35)]),
    p("Dotted eighth", &[(1, 0.75), (2, 0.45), (5, 0.3)]),
    p("Ping-pong", &[(1, 0.5), (2, 0.5), (3, 1.0), (5, 0.35)]),
    p("Dub", &[(1, 0.75), (2, 0.8), (4, 1800.0), (5, 0.45)]),
    p("Worn tape", &[(1, 0.75), (2, 0.65), (4, 3000.0), (6, 200.0), (8, 0.8)]),
    p("Behind the voice", &[(1, 0.5), (2, 0.5), (3, 1.0), (5, 0.4), (6, 250.0), (7, 0.9)]),
    p("Quarter throw", &[(1, 1.0), (2, 0.6), (4, 4500.0), (5, 0.5)]),
];
const REVERB: &[Preset] = &[
    p("Tight room", &[(0, 0.1), (1, 0.5), (3, 0.18), (4, 2.0)]),
    p("Vocal hall", &[(0, 0.65), (1, 0.45), (3, 0.22), (4, 35.0)]),
    p("Big hall", &[(0, 0.85), (1, 0.3), (3, 0.35), (4, 25.0)]),
    p("Endless", &[(0, 1.0), (1, 0.2), (3, 0.5), (4, 40.0)]),
    p("Send, all wet", &[(3, 1.0)]),
    p("Behind the voice", &[(0, 0.7), (3, 0.35), (4, 40.0), (8, 0.7)]),
];
const CHORUS: &[Preset] = &[
    p("Gentle", &[(0, 0.4), (1, 1.5), (4, 0.35)]),
    p("Wide pad", &[(0, 0.25), (1, 5.0), (2, 18.0), (4, 0.8)]),
    p("Ensemble", &[(0, 0.6), (1, 2.0), (2, 9.0), (4, 0.9), (5, 3.0)]),
    p("Vibrato", &[(0, 5.0), (1, 0.3), (2, 5.0), (3, 0.0), (4, 1.0), (6, 1.0)]),
];
const COMP: &[Preset] = &[
    p("Vocal", &[(0, -22.0), (1, 3.0), (2, 5.0), (3, 90.0), (4, 5.0)]),
    p("Bass", &[(0, -20.0), (1, 4.0), (2, 20.0), (3, 150.0), (4, 5.0)]),
    p("Drum punch", &[(0, -18.0), (1, 4.0), (2, 25.0), (3, 60.0), (4, 4.0)]),
    p("Mix glue", &[(0, -14.0), (1, 2.0), (2, 30.0), (3, 200.0), (4, 1.5), (7, 90.0), (8, 1.0)]),
    p("Even it out", &[(0, -24.0), (1, 3.0), (2, 15.0), (3, 300.0), (4, 5.0), (5, 12.0), (8, 1.0), (9, 1.0)]),
    p("Crushed, blended", &[(0, -40.0), (1, 12.0), (2, 1.0), (3, 60.0), (4, 18.0), (6, 0.35)]),
];
const PHASER: &[Preset] = &[
    p("Slow swirl", &[(0, 0.12), (1, 0.8), (3, 0.4)]),
    p("Fast shimmer", &[(0, 3.0), (1, 0.35), (2, 1800.0)]),
    p("Deep", &[(0, 0.25), (1, 1.0), (2, 600.0), (3, 0.8), (4, 0.9)]),
];
const FLANGER: &[Preset] = &[
    p("Jet", &[(0, 0.08), (1, 1.0), (2, 4.0), (3, 0.85), (4, 0.9)]),
    p("Hollow", &[(0, 0.15), (3, -0.8), (4, 0.9)]),
    p("Metal", &[(0, 0.5), (1, 0.3), (2, 0.6), (3, 0.9)]),
];
const GATE: &[Preset] = &[
    p("Drums", &[(0, -30.0), (1, 0.1), (2, 40.0), (3, 80.0)]),
    p("Vocal", &[(0, -45.0), (1, 2.0), (2, 120.0), (3, 250.0), (4, -18.0)]),
    p("Chopped", &[(0, -20.0), (1, 0.1), (2, 10.0), (3, 15.0)]),
];
const LIMIT: &[Preset] = &[
    p("Safety", &[(0, -1.0)]),
    p("Loud", &[(0, -1.0), (1, 60.0), (2, 6.0)]),
    p("Club", &[(0, -0.3), (1, 40.0), (2, 9.0)]),
];
const CLIP: &[Preset] =
    &[p("Shave drums", &[(0, 4.0), (2, 0.2)]), p("Round", &[(0, 6.0), (2, 1.0)]), p("Hard", &[(0, 10.0), (2, 0.0)])];
const WIDTH: &[Preset] =
    &[p("Mono", &[(0, 0.0)]), p("Mono bass", &[(1, 130.0)]), p("Wide, mono bass", &[(0, 1.5), (1, 150.0)])];
const PUNCH: &[Preset] = &[
    p("Snap", &[(0, 0.6)]),
    p("Tighten", &[(0, 0.2), (1, -0.6)]),
    p("Soften", &[(0, -0.6), (1, 0.2)]),
    p("Room up", &[(1, 0.7)]),
];
const EQ: &[Preset] = &[
    p("Clean lows", &[(0, 35.0)]),
    p("Vocal", &[(0, 90.0), (3, 300.0), (4, -3.0), (6, 3500.0), (7, 2.5), (9, 10_000.0), (10, 3.0)]),
    p("Kick", &[(1, 70.0), (2, 4.0), (3, 350.0), (4, -5.0), (6, 3500.0), (7, 3.0)]),
    p("Smile", &[(1, 90.0), (2, 4.0), (10, 4.0)]),
    p("Telephone", &[(0, 500.0), (6, 1600.0), (7, 8.0), (9, 3500.0), (10, -24.0)]),
];
const DUCK: &[Preset] = &[
    p("Gentle", &[(0, 4.0), (2, 150.0)]),
    p("House pump", &[(0, 14.0), (2, 220.0)]),
    p("Full mute", &[(0, 48.0), (1, 1.0), (2, 260.0)]),
];
const EQ7: &[Preset] = &[
    p("Cut the ends", &[(0, 5.0), (1, 30.0), (24, 8.0), (25, 18_000.0)]),
    p("Vocal", &[(0, 5.0), (1, 90.0), (5, 280.0), (6, -3.0), (17, 3500.0), (18, 2.5), (25, 11_000.0), (26, 3.0)]),
    p("Kick", &[(1, 65.0), (2, 4.0), (9, 350.0), (10, -6.0), (17, 3500.0), (18, 4.0), (24, 7.0), (25, 14_000.0)]),
    p("Air on the sides", &[(25, 9000.0), (26, 4.0), (29, 4.0)]),
    p("Bass to the middle", &[(0, 5.0), (1, 140.0), (29, 4.0)]),
    p("Old radio", &[(0, 5.0), (1, 450.0), (12, 1.0), (13, 1400.0), (14, 6.0), (24, 8.0), (25, 3400.0)]),
];
const MULTI: &[Preset] = &[
    p("Even mix", &[(3, 2.0), (8, 1.8), (13, 2.0)]),
    p(
        "Loud and bright",
        &[
            (2, -30.0),
            (3, 4.0),
            (6, 10.0),
            (7, -30.0),
            (8, 4.0),
            (11, 10.0),
            (12, -32.0),
            (13, 4.0),
            (16, 12.0),
            (17, 0.4),
        ],
    ),
    p(
        "Up and down",
        &[
            (2, -34.0),
            (3, 8.0),
            (6, 8.0),
            (7, -32.0),
            (8, 8.0),
            (11, 7.0),
            (12, -34.0),
            (13, 10.0),
            (16, 8.0),
            (17, 0.8),
            (19, 0.5),
        ],
    ),
    p("Hold the bass", &[(2, -28.0), (3, 6.0), (6, 3.0), (8, 1.0), (13, 1.0)]),
];
const DEESS: &[Preset] = &[
    p("Soft", &[(2, 5.0)]),
    p("Firm", &[(1, -14.0), (2, 14.0)]),
    p("Low voice", &[(0, 4200.0)]),
    p("Cymbals", &[(0, 8000.0), (1, -12.0), (2, 8.0), (3, 90.0)]),
];
const AIR: &[Preset] = &[
    p("Vocal sheen", &[(0, 7000.0), (1, 0.3), (3, 3.0)]),
    p("Open the mix", &[(0, 10_000.0), (1, 0.15), (3, 1.5)]),
    p("Dull sample", &[(0, 4000.0), (1, 0.9), (3, 6.0)]),
];
const BASS: &[Preset] = &[
    p("Small speakers", &[(1, 0.0), (3, 0.7)]),
    p("Sub under", &[(0, 80.0), (1, 2.0), (2, 0.6), (3, 0.0)]),
    p("Big", &[(0, 70.0), (1, 7.0), (2, 0.25), (3, 0.3), (5, -3.0)]),
];
const CRUSH: &[Preset] = &[
    p("Old sampler", &[(0, 12.0), (1, 26_040.0), (4, 1.0)]),
    p("Game console", &[(0, 4.0), (1, 8000.0)]),
    p("Broken clock", &[(0, 8.0), (1, 6000.0), (2, 0.8)]),
];
const TAPE: &[Preset] = &[
    p("Studio reel", &[(0, 4.0), (2, 0.1), (3, 0.03), (4, 0.03)]),
    p("Cassette", &[(0, 9.0), (2, 0.6), (3, 0.35), (4, 0.4), (5, 0.3)]),
    p("Lo-fi beat", &[(0, 10.0), (1, 3.0), (2, 0.75), (3, 0.6), (4, 0.3), (5, 0.35)]),
    p("Seasick", &[(2, 0.5), (3, 1.0), (4, 0.5)]),
];
const AMP: &[Preset] = &[
    p("Clean keys", &[(0, 0.0), (1, 0.35), (6, 2.0)]),
    p("Crunch", &[(1, 0.55)]),
    p("Lead", &[(0, 2.0), (1, 0.8), (3, 3.0), (5, 0.5)]),
    p("Bass rig", &[(0, 3.0), (1, 0.5), (2, 3.0), (6, 4.0)]),
    p("Small and nasty", &[(1, 0.9), (3, 5.0), (6, 1.0)]),
];
const SHAPER: &[Preset] = &[
    p(
        "Loud and round",
        &[(0, 0.35), (1, 0.6), (2, 0.75), (3, 0.85), (4, 0.91), (5, 0.95), (6, 0.98), (7, 1.0), (11, -6.0)],
    ),
    p("Fold", &[(3, 1.0), (4, 0.6), (5, 0.1), (6, -0.4), (7, -0.8), (9, 9.0), (11, -6.0)]),
    p("Quiet away", &[(0, 0.0), (1, 0.05), (2, 0.2)]),
    p("Octave up", &[(8, 0.8), (0, -0.1), (1, -0.2), (2, -0.1), (9, 6.0)]),
];
const PLATE: &[Preset] = &[
    p("Vocal plate", &[(0, 1.8), (3, 0.2), (4, 25.0), (5, 200.0)]),
    p("Snare plate", &[(0, 1.1), (1, 0.4), (3, 0.22)]),
    p("Bright and long", &[(0, 4.5), (1, 0.05), (3, 0.3)]),
    p("Dark ambience", &[(0, 9.0), (1, 0.7), (3, 0.45), (6, 0.8)]),
    p("Send, all wet", &[(3, 1.0)]),
];
const SHIMMER: &[Preset] = &[
    p("Angels", &[(0, 6.0), (1, 0.6)]),
    p("Organ rise", &[(0, 8.0), (1, 0.8), (2, 1.0)]),
    p("Under the floor", &[(0, 7.0), (1, 0.7), (2, 0.0), (7, 40.0)]),
    p("Just a hint", &[(0, 3.0), (1, 0.25), (5, 0.2)]),
];
const TAPS: &[Preset] = &[
    p("Gallop", &[(0, 0.7), (2, 0.0), (4, 0.6), (6, 0.5), (8, 0.0), (10, 0.0), (14, 0.4), (18, 0.0)]),
    p("Fade across", &[(1, -1.0), (2, 0.7), (3, -0.7), (4, 0.6), (5, -0.3), (6, 0.5), (7, 0.0), (8, 0.4), (9, 0.3)]),
    p("Backwards swell", &[(0, 0.1), (2, 0.2), (4, 0.3), (6, 0.45), (8, 0.6), (10, 0.75), (12, 0.9), (14, 1.0)]),
    p("Swung", &[(2, 0.5), (8, 0.4), (17, 0.7)]),
];
const BANDS: &[Preset] = &[
    p("Highs fly", &[(8, 0.0), (10, 0.5), (11, 0.7), (12, 1.0)]),
    p("Rolling lows", &[(2, 0.75), (3, 0.4), (4, 0.6), (8, 0.3), (12, 0.2)]),
    p("Three clocks", &[(2, 1.0), (3, 0.3), (4, 0.5), (6, 0.75), (10, 0.333)]),
];
const TREMOLO: &[Preset] = &[
    p("Eighths", &[(1, 0.5), (2, 0.6)]),
    p("Side to side", &[(1, 2.0), (2, 1.0), (4, 1.0)]),
    p("Old amp", &[(0, 5.5), (1, 0.0), (2, 0.5)]),
    p("Chopped sixteenths", &[(1, 0.25), (2, 1.0), (3, 2.0)]),
    p("Pump", &[(1, 1.0), (2, 0.9), (3, 3.0)]),
];
const ROTARY: &[Preset] = &[
    p("Slow organ", &[]),
    p("Fast organ", &[(0, 2.0)]),
    p("Growling", &[(0, 2.0), (1, 16.0), (2, 0.8)]),
    p("Guitar", &[(1, 2.0), (3, -0.4), (4, 0.7)]),
];
const STEPS: &[Preset] = &[
    p("Trance", &[]),
    p(
        "Off beats",
        &[
            (0, 0.0),
            (1, 0.0),
            (3, 1.0),
            (4, 0.0),
            (5, 0.0),
            (6, 1.0),
            (7, 1.0),
            (8, 0.0),
            (10, 1.0),
            (13, 0.0),
            (17, 8.0),
        ],
    ),
    p("Straight eighths", &[(1, 0.0), (17, 2.0), (18, 0.9)]),
    p("Filter runs", &[(1, 0.3), (2, 0.6), (4, 0.2), (18, 1.0), (22, 1.0), (25, 0.6)]),
    p("Soft pulse", &[(1, 0.4), (17, 2.0), (16, 0.5), (19, 0.8)]),
    p("Helicopter", &[(1, 1.0), (17, 1.0), (16, 0.125), (18, 0.5)]),
];
const BEAT: &[Preset] = &[
    p("Stutter the last beat", &[]),
    p("Roll", &[(1, 0.125), (2, 1.0), (4, 0.6)]),
    p("Turn it round", &[(0, 2.0), (1, 0.5), (2, 1.0)]),
    p("Stop every eight", &[(0, 3.0), (2, 2.0), (3, 8.0)]),
    p("Half speed", &[(0, 4.0), (1, 2.0), (2, 4.0), (3, 4.0)]),
    p("Scratch", &[(0, 5.0), (1, 0.5), (2, 1.0)]),
];
const PITCH: &[Preset] = &[
    p("Octave down", &[(0, -12.0)]),
    p("Octave up", &[(0, 12.0)]),
    p("A fifth beside", &[(3, 0.7)]),
    p("A third beside", &[(2, 4.0), (3, 0.6)]),
    p("Thicker", &[(1, 9.0), (2, -0.1), (3, 0.8), (4, 0.6)]),
];
const TUNE: &[Preset] = &[
    p("Natural", &[(2, 120.0), (3, 0.8)]),
    p("Tight", &[(2, 25.0)]),
    p("Robot", &[(2, 0.0)]),
    p("Deep voice", &[(4, -5.0), (5, -3.0)]),
    p("Small voice", &[(4, 7.0), (5, 4.0)]),
];
const SHIFT: &[Preset] = &[
    p("Bell", &[(0, 340.0), (2, 2.0)]),
    p("Climbing echo", &[(0, 0.0), (1, 6.0), (3, 0.85), (4, 180.0), (5, 0.5)]),
    p("Falling away", &[(0, -40.0), (3, 0.8), (4, 90.0), (5, 0.5)]),
    p("Slow swirl", &[(0, 0.0), (1, 0.4), (2, 1.0), (5, 0.5)]),
    p("Radio", &[(0, 150.0)]),
];
const VOCODER: &[Preset] = &[
    p("Robot", &[(0, 1.0), (1, 45.0)]),
    p("Choir of saws", &[(0, 1.0), (2, 4.0), (3, 3.0), (6, 80.0), (8, 0.8)]),
    p("Whisper", &[(0, 2.0), (3, 3.0), (7, 0.6)]),
    p("Old and rough", &[(0, 1.0), (2, 2.0), (3, 0.0), (5, 1.0), (6, 15.0)]),
];
const VOWEL: &[Preset] = &[
    p("Talking bass", &[(3, 1.0), (4, 0.5), (2, 0.8)]),
    p("Yah", &[(0, 0.5), (5, -1.0)]),
    p("Small mouth", &[(1, 6.0)]),
    p("Slow words", &[(3, 8.0), (4, 1.0), (6, 0.7)]),
];
const STRINGS: &[Preset] = &[
    p("Drone", &[(1, 2.0), (2, 5.0)]),
    p("Drums to chords", &[(1, 4.0), (2, 0.8), (3, 0.2), (5, 0.6)]),
    p("Metal pipe", &[(0, 60.0), (1, 0.0), (2, 0.4), (3, 0.0)]),
    p("Harp behind", &[(1, 6.0), (2, 2.5), (5, 0.25)]),
];
const STEREO: &[Preset] = &[
    p("Mono to wide", &[(5, 0.6)]),
    p("One side late", &[(3, 14.0)]),
    p("Swap the sides", &[(0, 1.0)]),
    p("Only the sides", &[(0, 5.0), (2, 1.0)]),
    p("Offset taken out", &[(8, 1.0)]),
];
const SPACE: &[Preset] = &[
    p("Live room", &[(0, 0.0), (1, 0.5), (3, 0.0), (6, 0.2)]),
    p("Concert hall", &[(1, 2.4), (3, 25.0)]),
    p("Cathedral", &[(0, 2.0), (1, 4.0), (2, 0.5), (3, 40.0), (6, 0.35)]),
    p("Guitar spring", &[(0, 3.0), (1, 2.0), (4, 200.0)]),
    p("Big eighties snare", &[(0, 4.0), (1, 1.2), (6, 0.4)]),
    p("Into the word", &[(0, 5.0), (1, 1.6), (6, 0.5)]),
];
const EQ10: &[Preset] = &[
    p("Smile", &[(0, 4.0), (1, 5.0), (2, 2.0), (4, -2.0), (5, -2.0), (7, 2.0), (8, 4.0), (9, 5.0)]),
    p("Voice", &[(0, -12.0), (1, -8.0), (3, -2.0), (6, 2.0), (7, 3.0), (8, 1.0)]),
    p("Bass up", &[(0, 5.0), (1, 6.0), (2, 3.0)]),
    p("Less mud", &[(2, -1.0), (3, -4.0), (4, -2.0)]),
];
const LIVE: &[Preset] = &[
    p("Harsh voice", &[(8, 3200.0), (9, -8.0), (10, 1.5), (12, 7500.0), (13, -6.0)]),
    p("Boom control", &[(0, 110.0), (1, -9.0), (2, 1.5), (16, 15.0), (17, 180.0)]),
    p("Room for the kick", &[(0, 60.0), (1, -12.0), (3, -40.0), (16, 2.0)]),
    p("Snare snap", &[(8, 2500.0), (9, 6.0), (11, -25.0), (16, 1.0), (17, 60.0)]),
];
const HUSH: &[Preset] = &[
    p("Gentle", &[(0, 8.0)]),
    p("Hissy tape", &[(0, 16.0), (1, 6.0)]),
    p("Noisy room", &[(0, 24.0), (1, 10.0), (2, 160.0)]),
];
const LOUD: &[Preset] = &[
    p("A little of everything", &[(0, 0.25)]),
    p("Warm master", &[(0, 0.45), (1, 1.0)]),
    p("Bright master", &[(0, 0.45), (1, 2.0)]),
    p("Drum bus", &[(0, 0.6), (1, 3.0)]),
    p("As loud as it goes", &[(0, 1.0), (1, 3.0), (2, -0.3)]),
];
const REPLAY: &[Preset] = &[
    p("Break chop", &[]),
    p(
        "Every other again",
        &[(1, 1.0), (2, 0.0), (3, 1.0), (5, 1.0), (7, 1.0), (10, 0.0), (11, 1.0), (13, 1.0), (14, 0.0), (15, 1.0)],
    ),
    p(
        "Repeat the first",
        &[(1, 1.0), (2, 2.0), (3, 3.0), (5, 1.0), (6, 2.0), (9, 1.0), (13, 1.0), (14, 2.0), (15, 3.0)],
    ),
    p("Turned round", &[(1, 1.0), (2, 0.0), (3, 1.0), (7, 1.0), (10, 0.0), (11, 1.0), (13, 1.0), (15, 1.0), (18, 1.0)]),
    p("Slow halves", &[(1, 1.0), (2, 0.0), (3, 1.0), (7, 1.0), (13, 1.0), (14, 0.0), (15, 1.0), (16, 0.5), (18, 2.0)]),
];

#[cfg(test)]
mod tests {
    use super::super::EffectSpec;
    use super::super::testkit::*;
    use super::*;

    #[test]
    #[cfg_attr(miri, ignore = "seconds of sound, interpreted")]
    fn every_preset_turns_knobs_that_are_there_within_their_ranges_and_is_heard() {
        for kind in EffectKind::ALL {
            let descs = EffectSpec::new(kind.clone()).descs();
            for preset in kind.presets() {
                for &(i, v) in preset.knobs {
                    let d = descs[usize::from(i)];
                    assert!((d.min..=d.max).contains(&v), "{kind:?} {}: {} at {v}", preset.name, d.name);
                }
                let knobs: Vec<_> = preset.knobs.iter().map(|&(i, v)| (usize::from(i), v)).collect();
                let mut fx = made(kind.clone(), &knobs);
                // Not the same on both sides, for what plays only their difference.
                let two = |a: f32, b: f32| -> Vec<f32> {
                    sine(a, 0.3, 4800).iter().zip(sine(b, 0.3, 4800)).map(|(a, b)| a + b).collect()
                };
                let (mut l, mut r) = (two(500.0, 70.0), two(1100.0, 70.0));
                run(fx.as_mut(), &mut l, &mut r, None);
                assert!(peak(&l).max(peak(&r)) > 0.001, "{kind:?} {}", preset.name);
            }
        }
    }
}
