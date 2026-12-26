mod biquad;
mod deck;
pub mod station;

use std::sync::Arc;

pub use deck::Track;

/// Decks in the mixer: the first four are the ones on screen and with effect units of their own.
pub const DECKS: usize = 8;

/// The crossfader's curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// Both sides always full.
    Off,
    /// Constant power, both sides full at the middle.
    Smooth,
    /// Straight lines, dipping at the middle.
    Linear,
    /// Both sides full until the last of the travel, this share of it, for scratching.
    Cut(f32),
}

/// How a deck stops when paused: dead at once, slowing to a stop as a record does, or playing on as it fades out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Dead,
    Vinyl,
    Fade,
}

impl Stop {
    /// The way numbered as the settings keep it, any other number being the last.
    pub fn nth(n: u8) -> Self {
        [Self::Dead, Self::Vinyl, Self::Fade][usize::from(n).min(2)]
    }
}

#[derive(Debug)]
pub enum Command {
    Load(usize, Arc<Track>),
    Unload(usize),
    Play(usize, bool),
    Seek(usize, f64),
    /// Starts deck `.0` from `.3` frames of its own on the very sample deck `.1` plays `.2` frames of its own: the
    /// engine times it to the sample, however late the ask comes or wherever it falls in a buffer.
    StartWith(usize, usize, f64, f64),
    Rate(usize, f64),
    /// How far the tempo faders reach either way, the screen's and a controller's (0.16 is ±16%).
    RateRange(f64),
    Nudge(usize, f64),
    KeyLock(usize, bool),
    Pfl(usize, bool),
    Quantize(usize, bool),
    /// Matches tempo and phase to the leader once.
    BeatSync(usize),
    SyncLock(usize, bool),
    SyncLeader(usize, bool),
    Loop(usize, Option<(f64, f64)>),
    /// A deck's echo send: how much (0 off, below 0 on with the send left to a lane) and the delay in output frames.
    Echo(usize, f32, f64),
    /// A vinyl brake to a stop, a backspin, and a soft start up to speed, each over about this many seconds.
    Brake(usize, f32),
    Spin(usize, f32),
    SoftStart(usize, f32),
    /// Jumps this many beats, back when below 0.
    BeatJump(usize, f64),
    /// A change to the loop the deck has, as a hand on its loop buttons makes it.
    LoopEdit(usize, LoopEdit),
    /// A loop roll of this many beats while held; `None` lets go.
    LoopRoll(usize, Option<f64>),
    /// Stores hot cue n (from 0) where the deck is, or (`false`) jumps to it.
    HotCue(usize, usize, bool),
    Reverse(usize, bool),
    Slip(usize, bool),
    /// A hand on the platter turning the record at this many times normal speed; `None` lets go.
    Scratch(usize, Option<f64>),
    /// How the decks stop when paused.
    Pausing(Stop),
    /// One of a deck's stems (drums, bass, the rest, vocals) heard or not.
    Stem(usize, usize, bool),
    /// A stem's level, 0 to 1 (up to 2 for +6 dB); the engine glides to it over a block.
    StemLevel(usize, usize, f32),
    /// A stem sent into the deck's stem effect or taken out of it.
    StemFx(usize, usize, bool),
    Key(usize, f32),
    Gain(usize, f32),
    Volume(usize, f32),
    /// The channel faders' curve, 0 linear to 1 a sharp cut-in.
    FaderCurve(f32),
    Eq(usize, [f32; 3]),
    Kill(usize, [bool; 3]),
    Filter(usize, f32),
    StopSamples,
    Crossfader(f32),
    /// How the crossfader blends the two sides.
    Curve(Curve),
    Main(f32),
    /// The headphones: cue to master blend from -1 to 1, and split cue (cue left, master right).
    Phones(f32, bool),
    /// Music ducking under the mic: 0 off, 1 when the voice is heard, 2 while the mic is on; and how deep, 0 to 1.
    Ducking(u8, f32),
    Record(bool),
    Station(station::Set),
    /// A change to a deck's effect unit; only the full engine has them.
    Fx(usize, FxSet),
}

/// A live change to a deck's loop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LoopEdit {
    Halve,
    Double,
    /// The loop moved this many beats, back when below 0.
    Move(f64),
    /// The last loop on again, jumping back into it.
    Reloop,
}

/// One change to an effect unit: three slots in series, then the unit's dry/wet mix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FxSet {
    /// Loads an effect in a slot: 0 empties it, then the effects in the engine's order.
    Kind(usize, u8),
    On(usize, bool),
    /// The slot's one main knob, 0 to 1.
    Meta(usize, f32),
    /// One of the slot's own parameters, 0 to 1.
    Param(usize, usize, f32),
    Mix(f32),
    /// The deck's pad effect: the effect, its length in beats (0 leaves it), and on or off.
    Pad(u8, f32, bool),
    /// The slot's length in beats, for the effects that have one.
    Beats(usize, f32),
    /// Whether the unit takes deck N's sound.
    Route(usize, bool),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DeckState {
    pub position: f64,
    pub playing: bool,
    pub peak: f32,
    pub sync_lock: bool,
    /// 0 not leading, 1 leading, 2 leading because the DJ picked it.
    pub sync_leader: u8,
    /// Stems the loaded track plays from; 0 while it has none.
    pub stems: u8,
    /// Being scratched by hand on its jog or the screen's record.
    pub scratched: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Telemetry {
    pub decks: [DeckState; DECKS],
    pub main_peak: [f32; 2],
}
