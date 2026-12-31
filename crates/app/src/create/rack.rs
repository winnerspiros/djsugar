//! The rack's part of the project: channels with how each plays its notes, and patterns of steps and notes, with
//! the operations that keep everything naming a channel or a pattern pointing right.

use std::path::PathBuf;
use std::sync::Arc;

use djsugar_studio::figure::{self, Arp, Figure, Strum};
use djsugar_studio::fx::PluginRef;
use djsugar_studio::instrument::presets::PRESETS;
use djsugar_studio::instrument::sampler::knob;
use djsugar_studio::instrument::shape;
use djsugar_studio::instrument::wavetable::{OWN, Sheet, TABLES};
use djsugar_studio::instrument::{DRUM_KEYS, FIRST_SLICE_KEY, InstrumentSpec, Kind as Inst};
use djsugar_studio::param::{Desc, ParamId, Slot};

use super::devices::To;
use super::pads::{Kit, Map};
use super::render::TICK;
use super::sound::{Edit, Slicing};
use super::{Kind, PPQ, Project, STEP};

/// What sounds on a channel.
#[derive(Clone, Debug, PartialEq)]
pub enum Sound {
    /// One of the built-in drums, by its place in [`DRUMS`].
    Drum(u8),
    /// A synth of one of [`WAVES`], with its attack, release and glide (for slid notes) in milliseconds.
    Synth { wave: u8, attack: u16, release: u16, glide: u16 },
    /// The 808: one voice, a slid note gliding to its pitch.
    Bass808,
    /// A sound file, played at its own pitch on C5 (note 60), as edited (or cut into slices from C1 up).
    Sample(PathBuf, Edit),
    /// One of the studio's ready-made sounds, by its place in its preset list.
    Preset(u16),
    /// Any of the studio's instruments, with its knobs in their own units.
    Studio(InstrumentSpec),
    /// An outside instrument (desktop; elsewhere it is silent).
    Plugin(PluginRef),
    /// A synth on a MIDI port, silent here.
    Midi(MidiOut),
    /// Pads on the keys from C1 up, each with samples or built-in drums of its own; a loop's slices too.
    Kit(Kit),
    /// A multi-sample: an SFZ, a SoundFont or a folder named by its notes, and which of its presets.
    Multi(PathBuf, u16),
    /// The deep synth reading a sound file as its wavetable.
    Table(PathBuf),
    /// The deep synth with a wavetable drawn or taken in, kept in the project itself.
    Wave(Arc<Sheet>),
    /// A multi-sample laid out by hand.
    Zones(Map),
    /// The additive synth playing a sound file by its partials.
    Partials(PathBuf),
    /// The grain player holding a place in a sound file.
    Grains(PathBuf),
}

/// Where a hardware channel's notes go.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MidiOut {
    pub port: String,
    /// 0 to 15.
    pub channel: u8,
    pub program: Option<u8>,
    pub bank: Option<u16>,
    /// Its knobs: MIDI controllers, and where those turned stand. The others are not sent.
    pub controls: Vec<(u8, Option<f32>)>,
}

pub const DRUMS: [&str; 6] = ["Kick", "Snare", "Clap", "Hat", "Open hat", "Tom"];
pub const WAVES: [&str; 4] = ["Sine", "Saw", "Square", "Triangle"];
/// The engine's drum part each of ours plays.
const PARTS: [usize; 6] = [0, 2, 3, 4, 5, 6];
/// The studio synth's knobs a [`Sound::Synth`] sets, and its shape for each of our waves.
const SYNTH_WAVE: usize = 1;
const SYNTH_ATTACK: usize = 10;
const SYNTH_RELEASE: usize = 13;
pub(super) const SYNTH_GLIDE: usize = 16;
const SHAPES: [f32; 4] = [3.0, 0.0, 1.0, 2.0];
/// The semitones over a key a chord of a channel's own is picked from: two octaves.
pub const OWN_KEYS: u8 = 24;

/// The additive synth playing a sample's partials.
fn own_partials() -> InstrumentSpec {
    use djsugar_studio::instrument::partials::{SHAPES, at};
    let mut spec = InstrumentSpec::new(Inst::Partials { image: None });
    spec.params = spec.descs().iter().map(|d| d.default).collect();
    for (i, v) in [(at::SHAPE_A, SHAPES.len() as f32 - 1.0), (at::ATTACK, 0.05), (at::WIDTH, 0.15)] {
        spec.params[i] = v;
    }
    spec
}

/// The deep synth with its first oscillator on its own table, a slow LFO moving through it.
fn own_table() -> InstrumentSpec {
    moving(OWN)
}

/// The same on a ready-made table, to start a wavetable sound from.
pub fn moving_table() -> InstrumentSpec {
    moving(TABLES.iter().position(|t| *t == "Formant").unwrap_or(0))
}

fn moving(table: usize) -> InstrumentSpec {
    use djsugar_studio::instrument::deep::at;
    use djsugar_studio::instrument::deep::patch::{source, target};
    let mut spec = InstrumentSpec::new(Inst::Deep { table: None });
    spec.params = spec.descs().iter().map(|d| d.default).collect();
    let knobs = [
        (at::TABLE, table as f32),
        (at::POSITION, 0.5),
        (at::LFO + at::RATE, -2.0),
        (at::LFO + at::SHAPE, 1.0),
        (at::ROW + at::SOURCE, source::LFO as f32),
        (at::ROW + at::TARGET, (target::OSC + target::OSC_POSITION) as f32),
        (at::ROW + at::AMOUNT, 0.5),
    ];
    for (i, v) in knobs {
        spec.params[i] = v;
    }
    spec
}

/// Which of the channels layered under one play each of its notes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layering {
    #[default]
    All,
    /// One after another.
    Turns,
    /// Any one of them, the same each time a pattern plays.
    Random,
    /// The first for soft notes to the last for hard ones, two at a time faded into each other.
    Touch,
}

impl Layering {
    pub const ALL: [Layering; 4] = [Layering::All, Layering::Turns, Layering::Random, Layering::Touch];

    pub fn name(self) -> &'static str {
        match self {
            Layering::All => "All at once",
            Layering::Turns => "In turn",
            Layering::Random => "Random",
            Layering::Touch => "By touch",
        }
    }

    /// How much of a note struck at `velocity` layer `i` of `of` plays: the `turn`th, or thrown at `luck`.
    pub fn share(self, (i, of): (usize, usize), velocity: f32, turn: u64, luck: u64) -> f32 {
        let one = |n: u64| if n % of.max(1) as u64 == i as u64 { 1.0 } else { 0.0 };
        match self {
            Layering::All => 1.0,
            Layering::Turns => one(turn),
            Layering::Random => one(luck),
            Layering::Touch => (1.0 - (velocity * (of.max(1) - 1) as f32 - i as f32).abs()).max(0.0).sqrt(),
        }
    }
}

/// How a channel plays the notes it is given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Play {
    pub arp: Arp,
    /// Ticks to an arpeggio's note, and the octaves it climbs, 1 for its own.
    pub arp_step: u32,
    pub octaves: u8,
    /// Repeats after each note, the ticks between them, what each keeps of the velocity before and how many
    /// semitones it moves.
    pub echoes: u8,
    pub echo_step: u32,
    pub echo_fall: f32,
    pub echo_pitch: i8,
    /// How much of its length a note is held, in percent; 0 as written.
    pub gate: u8,
    /// Channels of one group cut each other off; 0 for none.
    pub cut: u8,
    /// A new note ends the one before.
    pub mono: bool,
    /// Its share of the project's swing.
    pub swing: f32,
    /// Ticks played late, or early below 0.
    pub shift: i32,
    /// The chord each key plays, of [`Play::CHORDS`]; 0 for the key alone.
    pub chord: u8,
    /// A sample whose root is its own note is a tune's: the song's pitch moves it and it takes chords. One tuned by
    /// ear alone, a drum say, stays as it is.
    pub follow: bool,
    /// How the chord is laid out and struck, and the rest of what the arpeggio does.
    pub voicing: Voicing,
    pub run: Run,
    /// The most notes that sound at once, the oldest giving way; 0 for as many as there are.
    pub voices: u8,
    /// Every note glides from the one before, as if it slid.
    pub glide: bool,
    /// The key that sounds the instrument at its own pitch, where keys are pitches.
    pub root: u8,
    /// How far a key moves its note's velocity, pan and modulation, -1 to 1 each, and the key that leaves them be.
    pub track: [f32; 3],
    pub track_mid: u8,
    /// The lowest and the highest key it answers to.
    pub keys: (u8, u8),
    /// How the channels layered under it share its notes, and whether its own sound plays beside them.
    pub layering: Layering,
    pub own: bool,
}

/// How a channel's chord is laid out and struck.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Voicing {
    pub lay: figure::Voicing,
    /// Semitones over the key, a bit each, of a chord of the channel's own; 0 plays the one chosen by name.
    pub own: u32,
    /// Ticks from each tone to the next as it is strummed, which way, and how much softer one end is.
    pub strum: u32,
    pub way: Strum,
    pub tilt: f32,
}

/// What a channel's arpeggio does past its order, step and octaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
    pub repeats: u8,
    /// How much of its step a note is held, in percent; over 100 it runs into the next.
    pub gate: u8,
    /// Each chord starts it over; else it goes on in step with the song.
    pub restart: bool,
    /// Keys played live go on when they are let go, until the next.
    pub hold: bool,
    /// The steps of its pattern in use, 0 for none.
    pub count: u8,
    pub steps: [figure::Step; figure::STEPS],
}

impl Default for Run {
    fn default() -> Self {
        let steps = [figure::Step::PLAIN; figure::STEPS];
        Run { repeats: 1, gate: 100, restart: true, hold: false, count: 0, steps }
    }
}

impl Run {
    /// The most times each note is repeated.
    pub const REPEATS: u8 = 8;

    /// The steps of its pattern in use.
    pub fn steps(&self) -> &[figure::Step] {
        &self.steps[..usize::from(self.count).min(figure::STEPS)]
    }
}

impl Play {
    /// The chords a channel can make of every key: a name and the semitones over the key. The last three take
    /// theirs from the song's scale, so every key plays the chord that belongs on it.
    pub const CHORDS: [(&'static str, &'static [i8]); 29] = [
        ("Off", &[0]),
        ("Octave", &[0, 12]),
        ("Fifth", &[0, 7]),
        ("Power", &[0, 7, 12]),
        ("Major", &[0, 4, 7]),
        ("Minor", &[0, 3, 7]),
        ("Sus 2", &[0, 2, 7]),
        ("Sus 4", &[0, 5, 7]),
        ("Diminished", &[0, 3, 6]),
        ("Augmented", &[0, 4, 8]),
        ("Major 7", &[0, 4, 7, 11]),
        ("Minor 7", &[0, 3, 7, 10]),
        ("Seventh", &[0, 4, 7, 10]),
        ("Major 9", &[0, 4, 7, 11, 14]),
        ("Minor 9", &[0, 3, 7, 10, 14]),
        ("Ninth", &[0, 4, 7, 10, 14]),
        ("Sixth", &[0, 4, 7, 9]),
        ("Minor 6", &[0, 3, 7, 9]),
        ("Add 9", &[0, 4, 7, 14]),
        ("Minor add 9", &[0, 3, 7, 14]),
        ("Seventh sus 4", &[0, 5, 7, 10]),
        ("Half diminished", &[0, 3, 6, 10]),
        ("Diminished 7", &[0, 3, 6, 9]),
        ("Minor 11", &[0, 3, 7, 10, 14, 17]),
        ("Fourths", &[0, 5, 10, 15]),
        ("Fifths", &[0, 7, 14]),
        ("In key", &[]),
        ("Sevenths in key", &[]),
        ("Ninths in key", &[]),
    ];

    pub fn chord_name(&self) -> &'static str {
        Self::CHORDS[usize::from(self.chord).min(Self::CHORDS.len() - 1)].0
    }

    /// The semitones its chord puts over `key`, in a song of `scale` on `root`, before they are laid out.
    pub fn chord_over(&self, key: u8, root: u8, scale: usize) -> Vec<i32> {
        if self.voicing.own != 0 {
            return (0..OWN_KEYS).filter(|k| self.voicing.own & (1 << k) != 0).map(i32::from).collect();
        }
        let shape = usize::from(self.chord).min(Self::CHORDS.len() - 1);
        let fixed = Self::CHORDS[shape].1;
        if !fixed.is_empty() {
            return fixed.iter().map(|s| i32::from(*s)).collect();
        }
        // Every other step of the scale from the key's own, or from the one below a key outside it. A scale of
        // every key has no chords of its own: the major one stands in.
        let steps = super::SCALES[scale.min(super::SCALES.len() - 1)].1;
        let steps = if steps.len() > 8 { super::SCALES[1].1 } else { steps };
        let over = (key + 12 - root % 12) % 12;
        let first = steps.iter().rposition(|s| *s <= over).unwrap_or(0);
        let tones = 3 + shape + 3 - Self::CHORDS.len();
        let step = |at: usize| i32::from(steps[at % steps.len()]) + 12 * (at / steps.len()) as i32;
        (0..tones).map(|k| step(first + 2 * k) - step(first)).collect()
    }

    /// Whether steps of its arpeggio slide.
    pub fn slides(&self) -> bool {
        self.arp != Arp::Off && self.run.steps().iter().any(|s| s.glide)
    }

    /// Whether its keys make chords.
    pub fn chorded(&self) -> bool {
        self.chord > 0 || self.voicing.own != 0
    }

    /// Its chord and arpeggio as the engine plays them, in a song of `scale` on `root` swung by `swing`; `pitched`
    /// when the channel's keys are pitches.
    pub fn figure(&self, (root, scale): (u8, usize), swing: f32, pitched: bool) -> Figure {
        let v = &self.voicing;
        let on = std::array::from_fn(|key| match self.chorded() {
            true => v.lay.lay(&self.chord_over(key as u8, root, scale), key as u8),
            false => figure::Tones::KEY,
        });
        let ticks = |t: u32| i64::from(t) * TICK;
        Figure {
            chord: figure::Chord { on, strum: ticks(v.strum), way: v.way, tilt: v.tilt },
            arp: figure::Arpeggio {
                order: self.arp,
                step: ticks(self.arp_step.max(1)),
                octaves: self.octaves,
                repeats: self.run.repeats,
                gate: f32::from(self.run.gate) / 100.0 * if self.gate > 0 { f32::from(self.gate) / 100.0 } else { 1.0 },
                swing: swing * self.swing,
                grid: ticks(STEP),
                restart: self.run.restart,
                hold: self.run.hold,
                count: self.run.count,
                steps: self.run.steps,
            },
            drums: !pitched,
            echoes: figure::Echoes {
                count: self.echoes,
                step: ticks(self.echo_step.max(1)),
                fall: self.echo_fall,
                pitch: self.echo_pitch,
            },
        }
    }
}

impl Default for Play {
    fn default() -> Self {
        Play {
            arp: Arp::Off,
            arp_step: STEP,
            octaves: 1,
            echoes: 0,
            echo_step: STEP * 3,
            echo_fall: 0.6,
            echo_pitch: 0,
            gate: 0,
            cut: 0,
            mono: false,
            swing: 1.0,
            shift: 0,
            chord: 0,
            voices: 0,
            glide: false,
            root: 60,
            track: [0.0; 3],
            track_mid: 60,
            voicing: Voicing::default(),
            run: Run::default(),
            follow: false,
            keys: (0, 127),
            layering: Layering::All,
            own: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    /// What the engine knows it by, so an edit leaves it sounding: given by the project, kept as it moves about.
    pub id: u16,
    pub name: String,
    /// Changed through [`Project::set_sound`], as the knobs turned belong to it.
    pub sound: Sound,
    /// 0 to 1.
    pub volume: f32,
    /// -1 to 1.
    pub pan: f32,
    pub mute: bool,
    /// Heard alone, with any other soloed.
    pub solo: bool,
    /// The mixer strip it plays into; 0 is the master.
    pub strip: usize,
    /// Of [`super::COLOURS`]; 0 takes one by its place.
    pub colour: u8,
    /// The rack's filter it is shown under; empty for none.
    pub group: String,
    /// The instrument's knobs once one is turned, in their own units; empty leaves them as the sound has them.
    pub knobs: Vec<f32>,
    /// The knobs of [`shape::KNOBS`], envelopes and all, once one is turned; empty plays the instrument plain.
    pub shape: Vec<f32>,
    /// Semitones up, with cents after the point.
    pub pitch: f32,
    /// Other channels its notes also play.
    pub layers: Vec<usize>,
    /// For a plugin with several outputs: the strip each one past the first plays into. Any beyond the list go with
    /// the first.
    pub outputs: Vec<usize>,
    pub play: Play,
}

impl Channel {
    pub fn new(name: &str, sound: Sound) -> Self {
        Channel {
            id: 0,
            name: name.into(),
            sound,
            volume: 0.8,
            pan: 0.0,
            mute: false,
            solo: false,
            strip: 0,
            colour: 0,
            group: String::new(),
            knobs: Vec::new(),
            shape: Vec::new(),
            pitch: 0.0,
            layers: Vec::new(),
            outputs: Vec::new(),
            play: Play::default(),
        }
    }

    /// The studio instrument it plays with every knob set, a sampler still without its sample; none for a plugin or
    /// a hardware synth.
    pub fn spec(&self) -> Option<InstrumentSpec> {
        let mut spec = match &self.sound {
            Sound::Drum(_) => InstrumentSpec::new(Inst::Drums),
            Sound::Bass808 => InstrumentSpec::new(Inst::Bass808),
            Sound::Synth { wave, attack, release, glide } => {
                let mut spec = InstrumentSpec::new(Inst::Synth);
                spec.params = spec.descs().iter().map(|d| d.default).collect();
                spec.params[SYNTH_WAVE] = SHAPES[usize::from(*wave).min(SHAPES.len() - 1)];
                spec.params[SYNTH_ATTACK] = f32::from(*attack);
                spec.params[SYNTH_RELEASE] = f32::from(*release).max(1.0);
                spec.params[SYNTH_GLIDE] = f32::from(*glide).max(1.0);
                spec
            }
            Sound::Sample(..) => InstrumentSpec::new(Inst::Sampler { sample: 0, slices: Vec::new() }),
            Sound::Kit(_) | Sound::Multi(..) | Sound::Zones(_) => {
                InstrumentSpec::new(Inst::Zones { regions: Vec::new() })
            }
            Sound::Table(_) | Sound::Wave(_) => own_table(),
            Sound::Partials(_) => own_partials(),
            Sound::Grains(_) => InstrumentSpec::new(Inst::Grains { sample: None }),
            Sound::Preset(n) => PRESETS[usize::from(*n).min(PRESETS.len() - 1)].spec(),
            Sound::Studio(spec) => spec.clone(),
            Sound::Plugin(_) | Sound::Midi(_) => return None,
        };
        if !self.knobs.is_empty() {
            let own = |i: usize| self.knobs.get(i).copied().unwrap_or_else(|| spec.value(i));
            spec.params = (0..spec.descs().len()).map(own).collect();
        }
        spec.shape.clone_from(&self.shape);
        Some(spec)
    }

    /// Where knob `i` of its shape stands.
    pub fn shaped(&self, i: usize) -> f32 {
        self.shape.get(i).copied().or(shape::PARAMS.get(i).map(|d| d.default)).unwrap_or_default()
    }

    /// Turns knob `i` of its shape to `v`; an instrument played plain is shaped from then on.
    pub fn turn_shape(&mut self, i: usize, v: f32) {
        let Some(d) = shape::PARAMS.get(i) else { return };
        self.shape = (0..shape::PARAMS.len()).map(|k| self.shaped(k)).collect();
        self.shape[i] = v.clamp(d.min, d.max);
    }

    /// The knobs of its instrument.
    pub fn descs(&self) -> &'static [Desc] {
        self.spec().map_or(&[], |s| s.descs())
    }

    /// Turns the instrument's knob `i` to `v`, in its own units.
    pub fn turn(&mut self, i: usize, v: f32) {
        let Some(spec) = self.spec() else { return };
        let Some(d) = spec.descs().get(i) else { return };
        let mut all: Vec<f32> = (0..spec.descs().len()).map(|k| spec.value(k)).collect();
        all[i] = v.clamp(d.min, d.max);
        self.knobs = all;
    }

    /// Whether its own sound plays its notes: unless they are only for the channels layered under it.
    pub fn sounds(&self) -> bool {
        self.play.own || self.layers.is_empty()
    }

    /// Whether its keys are pitches. A drum's, a kit's and a cut sample's each play a sound of their own, so what
    /// is pitched there is bent.
    pub fn pitched(&self) -> bool {
        match self.spec().map(|s| s.kind) {
            Some(Inst::Drums) => false,
            Some(Inst::Sampler { .. }) => {
                let whole = matches!(&self.sound, Sound::Sample(_, e) if e.slicing == Slicing::Whole);
                self.step_key() == 60 || self.play.follow && whole
            }
            Some(Inst::Zones { .. }) => !matches!(self.sound, Sound::Kit(_)),
            _ => true,
        }
    }

    /// Every pad's own strip, put to where `at` says it is now; none goes with the channel.
    pub fn pad_strips(&mut self, at: impl Fn(usize) -> Option<usize>) {
        if let Sound::Kit(kit) = &mut self.sound {
            kit.pads.iter_mut().for_each(|p| p.strip = p.strip.and_then(&at));
        }
    }

    /// The key a step plays: a kit's kick or its own drum, the first pad with a sound, a cut sample's first slice,
    /// a whole sample's root key, or the sound's own pitch.
    pub fn step_key(&self) -> u8 {
        match &self.sound {
            Sound::Drum(d) => DRUM_KEYS[PARTS[usize::from(*d).min(PARTS.len() - 1)]],
            Sound::Sample(_, e) if e.slicing != Slicing::Whole => FIRST_SLICE_KEY,
            Sound::Sample(..) => self.spec().map_or(60, |s| s.value(knob::ROOT) as u8),
            Sound::Kit(kit) => kit.key_of(kit.pads.iter().position(|p| !p.layers.is_empty()).unwrap_or(0)),
            _ if self.spec().is_some_and(|s| s.kind == Inst::Drums) => DRUM_KEYS[0],
            _ => 60,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Note {
    pub at: u32,
    pub len: u32,
    pub pitch: u8,
    pub vel: u8,
    /// Glides from the note before instead of starting anew.
    pub slide: bool,
    /// Not heard itself: the notes of its colour that sound as it starts slide to its key over its length.
    pub carry: bool,
    /// Kept but not played.
    pub mute: bool,
    /// How likely each pass plays it, in percent.
    pub chance: u8,
    /// Its own pan (-64 left to 63 right), fine pitch in cents and modulation (0 to 127).
    pub pan: i8,
    pub fine: i8,
    pub modulation: u8,
    /// Its second modulation, 0 to 127: Mod Y, where `modulation` is Mod X.
    pub mod_y: u8,
    /// How fast its key is let go, 0 to 127; 64 plain.
    pub release: u8,
    /// Of [`super::NOTE_COLOURS`], and the MIDI channel it goes out on; 0 takes the channel's own of both.
    pub colour: u8,
}

/// Two words compared at once instead of thirteen fields in turn: a playing song's notes are compared every frame.
impl PartialEq for Note {
    fn eq(&self, other: &Self) -> bool {
        self.words() == other.words()
    }
}

impl Note {
    /// All it holds, packed.
    fn words(&self) -> (u64, u128) {
        let Note { at, len, pitch, vel, slide, carry, mute, chance, pan, fine, modulation, mod_y, release, colour } =
            *self;
        let ways = u8::from(slide) | u8::from(carry) << 1 | u8::from(mute) << 2;
        let small = [pitch, vel, ways, chance, pan as u8, fine as u8, modulation, mod_y, release, colour];
        let small = small.into_iter().fold(0, |w, b| w << 8 | u128::from(b));
        (u64::from(at) << 32 | u64::from(len), small)
    }

    /// A plain note: played every pass, centred, in tune.
    pub fn new(at: u32, len: u32, pitch: u8, vel: u8) -> Self {
        Note {
            at,
            len,
            pitch,
            vel,
            slide: false,
            carry: false,
            mute: false,
            chance: 100,
            pan: 0,
            fine: 0,
            modulation: 0,
            mod_y: 0,
            release: 64,
            colour: 0,
        }
    }
}

/// What a step has besides its velocity, as a [`Note`] has it, with a pitch in semitones and ticks played late.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub pan: i8,
    pub fine: i8,
    pub pitch: i8,
    pub shift: i8,
    pub modulation: u8,
    pub mod_y: u8,
    pub chance: u8,
    /// How fast its key is let go, 0 to 127; 64 plain.
    pub release: u8,
}

impl Default for Hit {
    fn default() -> Self {
        Hit { pan: 0, fine: 0, pitch: 0, shift: 0, modulation: 0, mod_y: 0, chance: 100, release: 64 }
    }
}

/// The most steps a pattern has.
pub const MOST_STEPS: u32 = 512;

/// A pattern: per channel, its steps (velocity, 0 off) and its notes.
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    pub name: String,
    pub steps: Vec<Vec<u8>>,
    pub notes: Vec<Vec<Note>>,
    /// Its length in steps, changed through [`Pattern::resize`].
    pub len: u32,
    /// Of [`super::COLOURS`]; 0 takes one by its place.
    pub colour: u8,
    /// Per channel what its steps have besides velocity, plain past the end: read by [`Pattern::hit`].
    pub hits: Vec<Vec<Hit>>,
    /// Per channel the steps it repeats after, on its own count; 0 with the pattern.
    pub loops: Vec<u32>,
    /// Named places along it, in steps and in order: the piano roll's markers.
    pub marks: Vec<super::Marker>,
}

impl Pattern {
    pub fn new(name: String, channels: usize, len: u32) -> Self {
        Pattern {
            name,
            steps: vec![vec![0; len as usize]; channels],
            notes: vec![Vec::new(); channels],
            len,
            colour: 0,
            hits: vec![Vec::new(); channels],
            loops: vec![0; channels],
            marks: Vec::new(),
        }
    }

    /// The ticks it lasts: its steps, or further when a note runs past them.
    pub fn ticks(&self) -> u32 {
        let notes = self.notes.iter().flatten().map(|n| n.at + n.len).max().unwrap_or(0);
        let own = self.len * STEP;
        if notes <= own { own } else { notes.div_ceil(PPQ * 4) * PPQ * 4 }
    }

    /// `len` steps, those past the end gone.
    pub fn resize(&mut self, len: u32) {
        self.len = len.clamp(1, MOST_STEPS);
        for (steps, hits) in self.steps.iter_mut().zip(&mut self.hits) {
            steps.resize(self.len as usize, 0);
            hits.truncate(self.len as usize);
        }
    }

    pub fn hit(&self, c: usize, k: usize) -> Hit {
        self.hits.get(c).and_then(|h| h.get(k)).copied().unwrap_or_default()
    }

    /// Step `k` of channel `c`, both in the pattern.
    pub fn hit_mut(&mut self, c: usize, k: usize) -> &mut Hit {
        let row = &mut self.hits[c];
        if row.len() <= k {
            row.resize(k + 1, Hit::default());
        }
        &mut row[k]
    }

    /// The steps channel `c` repeats after.
    pub fn loop_of(&self, c: usize) -> u32 {
        self.loop_in(c, self.ticks() / STEP)
    }

    /// [`Pattern::loop_of`] in a pattern known to be `whole` steps long.
    pub fn loop_in(&self, c: usize, whole: u32) -> u32 {
        match self.loops.get(c) {
            Some(&n) if n > 0 => n.min(whole),
            _ => whole,
        }
    }

    pub fn is_empty(&self, c: usize) -> bool {
        self.steps[c].iter().all(|&v| v == 0) && self.notes[c].is_empty()
    }

    /// Channel `c`'s steps as notes on `key`, as they play; where keys are not pitches they all stay on it.
    pub fn step_notes(&self, c: usize, key: u8, pitched: bool) -> impl Iterator<Item = Note> + '_ {
        self.steps[c].iter().enumerate().filter(|(_, v)| **v > 0).map(move |(k, &vel)| {
            let h = self.hit(c, k);
            Note {
                pan: h.pan,
                fine: h.fine,
                modulation: h.modulation,
                mod_y: h.mod_y,
                chance: h.chance,
                release: h.release,
                ..Note::new(
                    (k as u32 * STEP).saturating_add_signed(i32::from(h.shift)),
                    STEP,
                    if pitched { key.saturating_add_signed(h.pitch).min(127) } else { key },
                    vel,
                )
            }
        })
    }

    /// Every list with a place per channel put in a new order: `f` does to each what is done to the channels.
    fn rows(&mut self, f: impl Fn(&mut dyn Rows)) {
        f(&mut self.steps);
        f(&mut self.notes);
        f(&mut self.hits);
        f(&mut self.loops);
    }
}

/// A list with a place per channel.
trait Rows {
    fn drop_row(&mut self, i: usize);
    fn copy_row(&mut self, from: usize, to: usize);
    fn move_row(&mut self, from: usize, to: usize);
}

impl<T: Clone> Rows for Vec<T> {
    fn drop_row(&mut self, i: usize) {
        self.remove(i);
    }

    fn copy_row(&mut self, from: usize, to: usize) {
        self.insert(to, self[from].clone());
    }

    fn move_row(&mut self, from: usize, to: usize) {
        let row = self.remove(from);
        self.insert(to, row);
    }
}

/// Where place `k` is after the one at `from` was carried to `to`.
pub fn carried(k: usize, from: usize, to: usize) -> usize {
    match k {
        k if k == from => to,
        k if from < k && k <= to => k - 1,
        k if to <= k && k < from => k + 1,
        k => k,
    }
}

impl Project {
    pub fn add_channel(&mut self, name: &str, sound: Sound) -> usize {
        self.channels.push(Channel::new(name, sound));
        for p in &mut self.patterns {
            p.steps.push(vec![0; p.len as usize]);
            p.notes.push(Vec::new());
            p.hits.push(Vec::new());
            p.loops.push(0);
        }
        self.give_ids();
        self.channels.len() - 1
    }

    /// Channel `c` plays `sound` from now on, its knobs as the sound has them.
    pub fn set_sound(&mut self, c: usize, sound: Sound) {
        if let Some(ch) = self.channels.get_mut(c) {
            ch.sound = sound;
            ch.knobs.clear();
            ch.outputs.clear();
            ch.play.follow = false;
        }
    }

    /// Channel `c` again right after itself, with its steps and notes in every pattern; its place.
    pub fn clone_channel(&mut self, c: usize) -> usize {
        let Some(ch) = self.channels.get(c) else { return c };
        let copy = Channel { id: 0, name: format!("{} copy", ch.name), solo: false, ..ch.clone() };
        self.channels.insert(c + 1, copy);
        for p in &mut self.patterns {
            p.rows(|r| r.copy_row(c, c + 1));
        }
        self.give_ids();
        self.replace_channels(|k| Some(k + usize::from(k > c)));
        c + 1
    }

    /// A channel put in front of `c` that takes over its steps and notes and plays them on it, for others to be
    /// layered on too; its place.
    pub fn layer_channel(&mut self, c: usize) -> usize {
        let Some(under) = self.channels.get(c) else { return c };
        let sound = Sound::Studio(InstrumentSpec::new(Inst::Synth));
        let over = Channel {
            colour: under.colour,
            group: under.group.clone(),
            strip: under.strip,
            play: Play { own: false, ..Play::default() },
            ..Channel::new(&format!("{} layers", under.name), sound)
        };
        self.channels.insert(c, over);
        for p in &mut self.patterns {
            p.rows(|r| r.copy_row(c, c + 1));
            p.steps[c + 1].fill(0);
            p.notes[c + 1].clear();
            p.hits[c + 1].clear();
            p.loops[c + 1] = 0;
        }
        self.give_ids();
        self.replace_channels(|k| Some(k + usize::from(k >= c)));
        self.channels[c].layers = vec![c + 1];
        c
    }

    /// Takes channel `c` away with all it plays; the last one stays.
    pub fn remove_channel(&mut self, c: usize) {
        if c >= self.channels.len() || self.channels.len() == 1 {
            return;
        }
        let gone = self.channels.remove(c).id;
        // Its number may be another's one day: the keys that played it play what is open.
        for z in self.zones.iter_mut().filter(|z| z.to == To::Channel(gone)) {
            z.to = To::Open;
        }
        for p in &mut self.patterns {
            p.rows(|r| r.drop_row(c));
        }
        self.replace_channels(|k| (k != c).then(|| k - usize::from(k > c)));
    }

    pub fn move_channel(&mut self, from: usize, to: usize) {
        let to = to.min(self.channels.len() - 1);
        if from >= self.channels.len() || from == to {
            return;
        }
        self.channels.move_row(from, to);
        for p in &mut self.patterns {
            p.rows(|r| r.move_row(from, to));
        }
        self.replace_channels(|k| Some(carried(k, from, to)));
    }

    /// Every place a channel is named, put to where `at` says it went; what names one that is gone goes too.
    fn replace_channels(&mut self, at: impl Fn(usize) -> Option<usize>) {
        for ch in &mut self.channels {
            ch.layers.retain_mut(|l| at(*l).map(|k| *l = k).is_some());
        }
        for ins in self.strips.iter_mut().flat_map(|s| &mut s.inserts) {
            ins.key = ins.key.and_then(|k| k.moved(&at, Some));
        }
        for s in &mut self.strips {
            s.followers.retain_mut(|f| f.from.moved(&at, Some).map(|k| f.from = k).is_some());
        }
        self.aim_automation(|id| match id.slot {
            Slot::Source | Slot::Shape => at(usize::from(id.strip)).map(|k| ParamId { strip: k as u16, ..id }),
            _ => Some(id),
        });
    }

    pub fn add_pattern(&mut self) -> usize {
        let n = self.patterns.len();
        self.patterns.push(Pattern::new(format!("Pattern {}", n + 1), self.channels.len(), 16));
        n
    }

    pub fn clone_pattern(&mut self, i: usize) -> usize {
        let mut p = self.patterns[i].clone();
        p.name = format!("{} copy", p.name);
        self.patterns.push(p);
        self.patterns.len() - 1
    }

    /// Takes pattern `i` away with its clips in every arrangement; the last one stays.
    pub fn remove_pattern(&mut self, i: usize) {
        if i >= self.patterns.len() || self.patterns.len() == 1 {
            return;
        }
        self.patterns.remove(i);
        self.replace_patterns(|k| (k != i).then(|| k - usize::from(k > i)));
    }

    pub fn move_pattern(&mut self, from: usize, to: usize) {
        let to = to.min(self.patterns.len() - 1);
        if from >= self.patterns.len() || from == to {
            return;
        }
        self.patterns.move_row(from, to);
        self.replace_patterns(|k| Some(carried(k, from, to)));
    }

    fn replace_patterns(&mut self, at: impl Fn(usize) -> Option<usize>) {
        let away = self.arrangements.iter_mut().map(|a| &mut a.clips);
        for clips in away.chain([&mut self.clips, &mut self.stage]) {
            clips.retain_mut(|c| match &mut c.kind {
                Kind::Pattern(k) => at(*k).map(|n| *k = n).is_some(),
                _ => true,
            });
        }
    }

    /// Pattern `i` as a pattern for each channel it plays, right after it; how many. It stays itself, clips and all.
    pub fn split_pattern(&mut self, i: usize) -> usize {
        let Some(whole) = self.patterns.get(i).cloned() else { return 0 };
        let used: Vec<usize> = (0..self.channels.len()).filter(|&c| !whole.is_empty(c)).collect();
        if used.len() < 2 {
            return 0;
        }
        for (n, &c) in used.iter().enumerate() {
            let mut p =
                Pattern::new(format!("{} {}", whole.name, self.channels[c].name), self.channels.len(), whole.len);
            // As long as the whole one, though the note that made it so may be another channel's.
            p.resize(whole.ticks() / STEP);
            p.steps[c][..whole.steps[c].len()].copy_from_slice(&whole.steps[c]);
            p.notes[c].clone_from(&whole.notes[c]);
            p.hits[c].clone_from(&whole.hits[c]);
            p.loops[c] = whole.loops[c];
            self.patterns.insert(i + 1 + n, p);
        }
        self.replace_patterns(|k| Some(if k > i { k + used.len() } else { k }));
        used.len()
    }

    /// Channel `c`'s steps in pattern `i` turned into notes that play the same; how many.
    pub fn steps_to_notes(&mut self, i: usize, c: usize) -> usize {
        let Some((key, pitched)) = self.channels.get(c).map(|c| (c.step_key(), c.pitched())) else { return 0 };
        let Some(p) = self.patterns.get_mut(i) else { return 0 };
        let made: Vec<Note> = p.step_notes(c, key, pitched).collect();
        p.steps[c].fill(0);
        p.hits[c].clear();
        p.notes[c].extend(&made);
        p.notes[c].sort_by_key(|n| (n.at, n.pitch));
        made.len()
    }

    /// What channel `c`'s chord and arpeggio play, written as its notes in every pattern in place of its steps and
    /// notes; how many. A step sounds for `ring` where that is as long as its sample. The channel's own chord and
    /// arpeggio are left for the caller to take off.
    pub fn figure_to_notes(&mut self, c: usize, ring: Option<i64>) -> usize {
        let made: Vec<Vec<Note>> = self.patterns.iter().map(|q| super::play::worked_out(self, q, c, ring)).collect();
        let count = made.iter().map(Vec::len).sum();
        for (q, notes) in self.patterns.iter_mut().zip(made) {
            q.steps[c].fill(0);
            q.hits[c].clear();
            q.notes[c] = notes;
        }
        count
    }

    /// The step of channel `c`'s arpeggio pattern heard `at` steps into pattern `i`.
    pub fn arp_step(&self, i: usize, c: usize, at: f32) -> Option<usize> {
        super::play::arp_step(self, self.patterns.get(i)?, c, at)
    }

    /// Pattern `i` of `from` added here, its channels matched by name and sound and the missing ones added; its place.
    pub fn take_pattern(&mut self, from: &Project, i: usize) -> Option<usize> {
        let theirs = from.patterns.get(i)?;
        let mut p = Pattern::new(theirs.name.clone(), self.channels.len(), theirs.len);
        p.colour = theirs.colour;
        let n = self.patterns.len();
        self.patterns.push(p);
        for (c, ch) in from.channels.iter().enumerate().filter(|(c, _)| !theirs.is_empty(*c)) {
            // The strips a kit's pads went to there do not come along, so they make it no other.
            // Nor does which of its loops is open.
            let bare = |c: &Channel| {
                let mut c = c.clone();
                c.pad_strips(|_| None);
                if let Sound::Kit(k) = c.sound { Some((k.loops(), k.pads)) } else { None }
            };
            let kits = |o: &Channel| bare(o).is_some_and(|b| Some(b) == bare(ch));
            let same = |o: &Channel| o.name == ch.name && (o.sound == ch.sound || kits(o));
            let to = self.channels.iter().position(same).unwrap_or_else(|| {
                let to = self.add_channel(&ch.name, ch.sound.clone());
                // Its own way of playing comes along; what it was routed to and layered on does not.
                let id = self.channels[to].id;
                self.channels[to] = Channel { id, strip: 0, layers: Vec::new(), solo: false, ..ch.clone() };
                self.channels[to].pad_strips(|_| None);
                to
            });
            let p = &mut self.patterns[n];
            p.steps[to].clone_from(&theirs.steps[c]);
            p.notes[to].clone_from(&theirs.notes[c]);
            p.hits[to].clone_from(&theirs.hits[c]);
            p.loops[to] = theirs.loops[c];
        }
        Some(n)
    }
}

#[cfg(test)]
mod tests {
    use super::super::strips::Ear;
    use super::super::{Clip, Insert, Point};
    use super::*;

    fn ride(c: u16) -> Kind {
        let points = vec![Point::new(0.0, 0.0), Point::new(1.0, 1.0)];
        Kind::Automation { param: ParamId::new(c, Slot::Source, 0), points }
    }

    #[test]
    fn moving_cloning_and_removing_a_channel_keeps_what_names_it() {
        let mut p = Project::default();
        // Keys and controls of the gear: those of the channel taken away go, the rest go along.
        let mut q = Project::default();
        let last = q.add_channel("New", Sound::Bass808);
        q.add_zone("Keys", false);
        q.zones[0].to = To::Channel(q.channels[last].id);
        let tie = |strip: usize| {
            let id = ParamId::new(strip as u16, Slot::Source, 0);
            format!("{}\tcc 0 1\tabsolute\t0\t1\t0\t", id.pack())
        };
        let open = usize::from(super::super::links::OPEN);
        q.ties = vec![tie(last), tie(2), tie(open)];
        q.remove_channel(1);
        assert_eq!(q.ties, [tie(last - 1), tie(1), tie(open)]);
        q.remove_channel(last - 1);
        assert_eq!((q.zones[0].to, q.ties.len()), (To::Open, 2));
        p.channels[0].layers = vec![4];
        p.strips[2].inserts[0] = Insert { key: Some(Ear::Channel(0)), ..Insert::new(6) };
        p.clips.push(Clip::new(1, 0, 16, ride(4)));
        p.patterns[0].hit_mut(1, 4).pan = -30;
        p.move_channel(4, 0);
        assert_eq!((p.channels[0].name.as_str(), &p.channels[1].layers[..]), ("Bass", &[0][..]));
        assert_eq!(p.strips[2].inserts[0].key, Some(Ear::Channel(1)));
        assert_eq!(p.clips[1].kind, ride(0));
        assert_eq!(
            (p.patterns[0].steps[2][4], p.patterns[0].hit(2, 4).pan),
            (100, -30),
            "the snare's row went with it"
        );
        assert_eq!(p.clone_channel(1), 2);
        assert_eq!((p.channels[2].name.as_str(), p.patterns[0].steps[2][0]), ("Kick copy", 100));
        assert_eq!(p.strips[2].inserts[0].key, Some(Ear::Channel(1)), "the first one still keys it");
        p.remove_channel(0);
        assert_eq!(p.clips.len(), 1, "its automation goes with it");
        assert!(p.channels.iter().all(|c| c.layers.is_empty()));
        assert_eq!(p.strips[2].inserts[0].key, Some(Ear::Channel(0)));
        assert!(p.patterns.iter().all(|q| q.steps.len() == p.channels.len() && q.loops.len() == p.channels.len()));
    }

    #[test]
    fn patterns_move_and_go_with_their_clips() {
        let mut p = Project::default();
        let b = p.add_pattern();
        let c = p.clone_pattern(0);
        p.clips = vec![Clip::new(0, 0, 16, Kind::Pattern(b)), Clip::new(0, 16, 16, Kind::Pattern(c))];
        p.move_pattern(c, 0);
        assert_eq!((&p.clips[0].kind, &p.clips[1].kind), (&Kind::Pattern(2), &Kind::Pattern(0)));
        p.remove_pattern(2);
        assert_eq!((p.clips.len(), &p.clips[0].kind, p.patterns.len()), (1, &Kind::Pattern(0), 2));
    }

    #[test]
    fn a_split_pattern_gives_each_channel_its_own() {
        let mut p = Project::default();
        p.add_pattern();
        p.clips.push(Clip::new(0, 16, 16, Kind::Pattern(1)));
        assert_eq!(p.split_pattern(0), 3, "kick, snare and hat play");
        assert_eq!((p.patterns[2].name.as_str(), p.patterns[2].steps[1][4]), ("Pattern 1 Snare", 100));
        assert!(p.patterns[2].is_empty(0));
        assert_eq!(p.clips[1].kind, Kind::Pattern(4), "later patterns keep their clips");
    }

    #[test]
    fn steps_become_notes_that_play_the_same() {
        let mut p = Project::default();
        let h = p.patterns[0].hit_mut(0, 4);
        (h.shift, h.pitch, h.chance) = (3, 2, 50);
        assert_eq!(p.steps_to_notes(0, 0), 4);
        let n = p.patterns[0].notes[0][1];
        assert_eq!((n.at, n.pitch, n.vel, n.chance), (4 * STEP + 3, DRUM_KEYS[0], 100, 50), "the kick stays the kick");
        assert!(p.patterns[0].steps[0].iter().all(|&v| v == 0));
    }

    #[test]
    fn a_turned_knob_stays_and_a_new_sound_brings_its_own() {
        let mut p = Project::default();
        let ch = &mut p.channels[4];
        let before = ch.spec().unwrap();
        ch.turn(SYNTH_ATTACK, 200.0);
        let after = ch.spec().unwrap();
        assert_eq!((after.value(SYNTH_ATTACK), after.value(SYNTH_WAVE)), (200.0, before.value(SYNTH_WAVE)));
        p.set_sound(4, Sound::Bass808);
        assert!(p.channels[4].knobs.is_empty());
    }

    #[test]
    fn a_pattern_from_another_project_brings_only_the_channels_it_lacks() {
        let mut a = Project::default();
        let mut b = Project::default();
        let c = b.add_channel("Pad", Sound::Preset(3));
        b.patterns[0].notes[c].push(Note::new(0, 96, 60, 90));
        let n = a.take_pattern(&b, 0).unwrap();
        assert_eq!((a.channels.len(), a.channels[5].name.as_str()), (6, "Pad"));
        assert_eq!((a.patterns[n].steps[0][0], a.patterns[n].notes[5].len()), (100, 1));
        // A kit with a pad on a strip there is one channel here, however many patterns play it.
        let mut kit = Kit::drums();
        kit.pads[2].strip = Some(3);
        let k = b.add_channel("Kit", Sound::Kit(kit));
        b.patterns[0].notes[k].push(Note::new(0, 24, 38, 90));
        a.take_pattern(&b, 0).unwrap();
        a.take_pattern(&b, 0).unwrap();
        assert_eq!(a.channels.len(), 7);
    }
}
