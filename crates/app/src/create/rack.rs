//! The rack's part of the project: channels with how each plays its notes, and patterns of steps and notes, with
//! the operations that keep everything naming a channel or a pattern pointing right.

use std::path::PathBuf;

use djsugar_studio::fx::PluginRef;
use djsugar_studio::instrument::presets::PRESETS;
use djsugar_studio::instrument::sampler::knob;
use djsugar_studio::instrument::shape;
use djsugar_studio::instrument::{DRUM_KEYS, FIRST_SLICE_KEY, InstrumentSpec, Kind as Inst};
use djsugar_studio::param::{Desc, ParamId, Slot};

use super::pads::Kit;
use super::sound::{Edit, Slicing};
use super::strips::Ear;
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
}

/// Where a hardware channel's notes go.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MidiOut {
    pub port: String,
    /// 0 to 15.
    pub channel: u8,
    pub program: Option<u8>,
    pub bank: Option<u16>,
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

/// The deep synth with its first oscillator on its own table, a slow LFO moving through it.
fn own_table() -> InstrumentSpec {
    use djsugar_studio::instrument::deep::at;
    use djsugar_studio::instrument::deep::patch::{source, target};
    use djsugar_studio::instrument::wavetable::OWN;
    let mut spec = InstrumentSpec::new(Inst::Deep { table: None });
    spec.params = spec.descs().iter().map(|d| d.default).collect();
    let knobs = [
        (at::TABLE, OWN as f32),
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

/// The order an arpeggio takes a chord's notes in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Arp {
    #[default]
    Off,
    Up,
    Down,
    /// Up and back, the ends once each.
    UpDown,
    DownUp,
    /// Up and back, the ends twice each.
    Bounce,
    /// The lowest, the highest, the second lowest and so on; and that backwards.
    Inward,
    Outward,
    /// The lowest between each of the others.
    Pedal,
    /// All of them at every step, an octave after another.
    Together,
    /// Shuffled, the same each time it plays.
    Random,
}

impl Arp {
    pub const ALL: [Arp; 11] = [
        Arp::Off,
        Arp::Up,
        Arp::Down,
        Arp::UpDown,
        Arp::DownUp,
        Arp::Bounce,
        Arp::Inward,
        Arp::Outward,
        Arp::Pedal,
        Arp::Together,
        Arp::Random,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Arp::Off => "Off",
            Arp::Up => "Up",
            Arp::Down => "Down",
            Arp::UpDown => "Up-down",
            Arp::DownUp => "Down-up",
            Arp::Bounce => "Bounce",
            Arp::Inward => "Outside in",
            Arp::Outward => "Inside out",
            Arp::Pedal => "Low between",
            Arp::Together => "Together",
            Arp::Random => "Random",
        }
    }

    /// The places of `n` notes, lowest first, in the order it goes round them. One at random, or all together, is
    /// picked as it plays.
    pub fn order(self, n: usize) -> Vec<usize> {
        let up = 0..n;
        let inner = 1..n.max(2) - 1;
        match self {
            Arp::Down => up.rev().collect(),
            Arp::UpDown => up.chain(inner.rev()).collect(),
            Arp::DownUp => up.rev().chain(inner).collect(),
            Arp::Bounce => up.clone().chain(up.rev()).collect(),
            Arp::Inward => up.map(|k| if k % 2 == 0 { k / 2 } else { n - 1 - k / 2 }).collect(),
            Arp::Outward => up.rev().map(|k| if k % 2 == 0 { k / 2 } else { n - 1 - k / 2 }).collect(),
            Arp::Pedal if n > 1 => (1..n).flat_map(|k| [0, k]).collect(),
            _ => up.collect(),
        }
    }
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
    /// The key that sounds as the middle one does.
    pub root: u8,
    /// The lowest and the highest key it answers to.
    pub keys: (u8, u8),
    /// How long an arpeggio's note is held, in percent of its step, and the steps each is struck on in a row.
    pub arp_gate: u8,
    pub arp_repeat: u8,
    /// Each of an arpeggio's notes glides into the next.
    pub arp_slide: bool,
    /// How the channels layered under it share its notes, and whether its own sound plays beside them.
    pub layering: Layering,
    pub own: bool,
}

impl Play {
    /// The chords a channel can make of every key: a name and the semitones over the key. The last two take
    /// theirs from the song's scale, so every key plays the chord that belongs on it.
    pub const CHORDS: [(&'static str, &'static [i8]); 17] = [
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
        ("In key", &[]),
        ("Sevenths in key", &[]),
    ];

    pub fn chord_name(&self) -> &'static str {
        Self::CHORDS[usize::from(self.chord).min(Self::CHORDS.len() - 1)].0
    }

    /// The semitones its chord puts over `key`, in a song of `scale` on `root`.
    pub fn chord_over(&self, key: u8, root: u8, scale: usize) -> Vec<i32> {
        let shape = usize::from(self.chord).min(Self::CHORDS.len() - 1);
        let fixed = Self::CHORDS[shape].1;
        if !fixed.is_empty() {
            return fixed.iter().map(|s| i32::from(*s)).collect();
        }
        // Every other step of the scale from the key's own, or from the one below a key outside it.
        let steps = super::SCALES[scale.min(super::SCALES.len() - 1)].1;
        let over = (key + 12 - root % 12) % 12;
        let first = steps.iter().rposition(|s| *s <= over).unwrap_or(0);
        let tones = if shape + 1 == Self::CHORDS.len() { 4 } else { 3 };
        let step = |at: usize| i32::from(steps[at % steps.len()]) + 12 * (at / steps.len()) as i32;
        (0..tones).map(|k| step(first + 2 * k) - step(first)).collect()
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
            root: 60,
            keys: (0, 127),
            arp_gate: 100,
            arp_repeat: 1,
            arp_slide: false,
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
            Sound::Kit(_) | Sound::Multi(..) => InstrumentSpec::new(Inst::Zones { regions: Vec::new() }),
            Sound::Table(_) => own_table(),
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
            Some(Inst::Sampler { .. }) => self.step_key() == 60,
            Some(Inst::Zones { .. }) => !matches!(self.sound, Sound::Kit(_)),
            _ => true,
        }
    }

    /// The key a step plays: a kit's kick or its own drum, the first pad with a sound, a cut sample's first slice,
    /// a whole sample's root key, or the sound's own pitch.
    pub fn step_key(&self) -> u8 {
        match &self.sound {
            Sound::Drum(d) => DRUM_KEYS[PARTS[usize::from(*d).min(PARTS.len() - 1)]],
            Sound::Sample(_, e) if e.slicing != Slicing::Whole => FIRST_SLICE_KEY,
            Sound::Sample(..) => self.spec().map_or(60, |s| s.value(knob::ROOT) as u8),
            Sound::Kit(kit) => Kit::key(kit.pads.iter().position(|p| !p.layers.is_empty()).unwrap_or(0)),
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
    /// Kept but not played.
    pub mute: bool,
    /// How likely each pass plays it, in percent.
    pub chance: u8,
    /// Its own pan (-64 left to 63 right), fine pitch in cents and modulation (0 to 127).
    pub pan: i8,
    pub fine: i8,
    pub modulation: u8,
    /// How fast its key is let go, 0 to 127; 64 plain.
    pub release: u8,
    /// Of [`super::COLOURS`]; 0 takes the channel's.
    pub colour: u8,
}

/// Two words compared at once instead of twelve fields in turn: a playing song's notes are compared every frame.
impl PartialEq for Note {
    fn eq(&self, other: &Self) -> bool {
        self.words() == other.words()
    }
}

impl Note {
    /// All it holds, packed.
    fn words(&self) -> (u64, u128) {
        let Note { at, len, pitch, vel, slide, mute, chance, pan, fine, modulation, release, colour } = *self;
        let small = [pitch, vel, u8::from(slide), u8::from(mute), chance, pan as u8, fine as u8, modulation, release];
        let small = small.into_iter().chain([colour]).fold(0, |w, b| w << 8 | u128::from(b));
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
            mute: false,
            chance: 100,
            pan: 0,
            fine: 0,
            modulation: 0,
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
    pub chance: u8,
}

impl Default for Hit {
    fn default() -> Self {
        Hit { pan: 0, fine: 0, pitch: 0, shift: 0, modulation: 0, chance: 100 }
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
        }
    }

    /// The ticks it lasts: its steps, or further when a note runs past them.
    pub fn ticks(&self) -> u32 {
        let notes = self.notes.iter().flatten().map(|n| n.at + n.len).max().unwrap_or(0);
        (self.len * STEP).max(notes.div_ceil(PPQ * 4) * PPQ * 4)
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
                chance: h.chance,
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
pub(super) fn carried(k: usize, from: usize, to: usize) -> usize {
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
        self.channels.remove(c);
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
            ins.key = ins.key.and_then(&at);
        }
        for s in &mut self.strips {
            s.followers.retain_mut(|f| match f.from {
                Ear::Channel(c) => at(c).map(|k| f.from = Ear::Channel(k)).is_some(),
                Ear::Strip(_) => true,
            });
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

    /// Writes out in pattern `i` what channels on a shorter loop repeat, so each repeat can be changed; how many had one.
    pub fn write_loops(&mut self, i: usize) -> usize {
        let Some(p) = self.patterns.get_mut(i) else { return 0 };
        let whole = p.ticks() / STEP;
        let mut done = 0;
        for c in 0..p.steps.len() {
            let round = p.loop_of(c);
            p.loops[c] = 0;
            if round >= whole {
                continue;
            }
            done += 1;
            for k in round as usize..p.steps[c].len() {
                let from = k % round as usize;
                p.steps[c][k] = p.steps[c][from];
                let h = p.hit(c, from);
                if h != p.hit(c, k) {
                    *p.hit_mut(c, k) = h;
                }
            }
            let (row, round) = (&mut p.notes[c], round * STEP);
            row.retain(|n| n.at < round);
            let one = row.clone();
            for rep in 1..(whole * STEP).div_ceil(round) {
                let again = one.iter().map(|n| Note { at: n.at + rep * round, ..*n });
                // A note is cut at the end, or the pattern would grow.
                let cut =
                    again.filter(|n| n.at < whole * STEP).map(|n| Note { len: n.len.min(whole * STEP - n.at), ..n });
                row.extend(cut);
            }
        }
        done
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

    /// Pattern `i` of `from` added here, its channels matched by name and sound and the missing ones added; its place.
    pub fn take_pattern(&mut self, from: &Project, i: usize) -> Option<usize> {
        let theirs = from.patterns.get(i)?;
        let mut p = Pattern::new(theirs.name.clone(), self.channels.len(), theirs.len);
        p.colour = theirs.colour;
        let n = self.patterns.len();
        self.patterns.push(p);
        for (c, ch) in from.channels.iter().enumerate().filter(|(c, _)| !theirs.is_empty(*c)) {
            let same = |o: &Channel| o.name == ch.name && o.sound == ch.sound;
            let to = self.channels.iter().position(same).unwrap_or_else(|| {
                let to = self.add_channel(&ch.name, ch.sound.clone());
                // Its own way of playing comes along; what it was routed to and layered on does not.
                let id = self.channels[to].id;
                self.channels[to] = Channel { id, strip: 0, layers: Vec::new(), solo: false, ..ch.clone() };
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
    use super::super::{Clip, Insert, Point};
    use super::*;

    fn ride(c: u16) -> Kind {
        let points = vec![Point::new(0.0, 0.0), Point::new(1.0, 1.0)];
        Kind::Automation { param: ParamId::new(c, Slot::Source, 0), points }
    }

    #[test]
    fn moving_cloning_and_removing_a_channel_keeps_what_names_it() {
        let mut p = Project::default();
        p.channels[0].layers = vec![4];
        p.strips[2].inserts[0] = Insert { key: Some(0), ..Insert::new(6) };
        p.clips.push(Clip::new(1, 0, 16, ride(4)));
        p.patterns[0].hit_mut(1, 4).pan = -30;
        p.move_channel(4, 0);
        assert_eq!((p.channels[0].name.as_str(), &p.channels[1].layers[..]), ("Bass", &[0][..]));
        assert_eq!(p.strips[2].inserts[0].key, Some(1));
        assert_eq!(p.clips[1].kind, ride(0));
        assert_eq!(
            (p.patterns[0].steps[2][4], p.patterns[0].hit(2, 4).pan),
            (100, -30),
            "the snare's row went with it"
        );
        assert_eq!(p.clone_channel(1), 2);
        assert_eq!((p.channels[2].name.as_str(), p.patterns[0].steps[2][0]), ("Kick copy", 100));
        assert_eq!(p.strips[2].inserts[0].key, Some(1), "the first one still keys it");
        p.remove_channel(0);
        assert_eq!(p.clips.len(), 1, "its automation goes with it");
        assert!(p.channels.iter().all(|c| c.layers.is_empty()));
        assert_eq!(p.strips[2].inserts[0].key, Some(0));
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
    fn written_out_loops_play_what_they_did() {
        let mut p = Project::default();
        p.patterns[0].loops[0] = 6;
        p.patterns[0].hit_mut(0, 4).pan = 20;
        p.patterns[0].loops[4] = 5;
        p.patterns[0].notes[4] = vec![Note::new(0, 48, 40, 90), Note::new(200, 24, 45, 90)];
        assert_eq!(p.write_loops(0), 2);
        let q = &p.patterns[0];
        let kicks: Vec<usize> = (0..16).filter(|&k| q.steps[0][k] > 0).collect();
        assert_eq!((kicks, q.hit(0, 10).pan, q.loops[0]), (vec![0, 4, 6, 10, 12], 20, 0));
        let at: Vec<(u32, u32)> = q.notes[4].iter().map(|n| (n.at, n.len)).collect();
        assert_eq!(
            at,
            [(0, 48), (120, 48), (240, 48), (360, 24)],
            "cut at the end, and what lay past the loop is gone"
        );
        assert_eq!(q.ticks(), 16 * STEP);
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
    }
}
