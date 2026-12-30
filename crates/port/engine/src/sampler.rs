//! The sampler: sixteen players, `[Sampler1]` to `[Sampler16]`, for the pads' Sampler page. Out of the box the first eight hold short built-in sounds, made here when the engine starts (kick, snare, clap, hat, air horn, siren, laser, crash), so the pads work with no sample files; the app puts its sample packs and the DJ's own files on them with [`crate::AudioEngine::set_sample`].
//! Samplers go to the main mix after the crossfader. Pressing a pad (`cue_gotoandplay`) does what the slot's `play_mode` says: 0 one shot (plays to the end; pressing again restarts), 1 hold (plays while held), 2 on/off (pressing again stops) or 3 loop (repeats until pressed again; `repeat` loops in any mode). `cue_gotoandstop` stops. `pregain` is the slot's
//! level, silent to +6 dB. `LoadSelectedTrack` and `eject` are for the app, which owns what each slot holds. Samples are decoded and resampled off the audio thread and arrive over a wait-free queue; ones the players are done with go back over another to be freed off it, so nothing allocates or frees on the audio thread.

use std::f32::consts::TAU;
use std::path::Path;
use std::sync::Arc;

use djsugar_control::{Behavior, ControlHandle, ControlRegistry};

use crate::controls::Edge;
use crate::decode::Decoder;
use crate::keyshift::{KeyShifter, MAX_RATE};
use crate::track::Audio;

/// The decks' pads have the first sixteen, the pad studio the rest (see [`crate::pad_seq`]).
pub const NUM_SAMPLERS: usize = 32;

/// The built-in sounds, in pad order.
pub const SAMPLE_NAMES: [&str; 8] = ["Kick", "Snare", "Clap", "Hat", "Horn", "Siren", "Laser", "Crash"];

/// How many slots may play shifted in key at once, each through a time-stretcher of its own, made with the
/// sampler; one more plays faster or slower for its key instead, as a record would.
const KEY_SHIFTED: usize = 4;
/// Frames a stretcher renders for a slot at a time.
const SHIFT_CHUNK: usize = 32;

/// The longest sample a pad takes; longer files belong on a deck.
pub const MAX_SAMPLE_SECONDS: f64 = 60.0;

/// Play modes, as `[SamplerN],play_mode` numbers them.
pub const ONE_SHOT: u8 = 0;
pub const HOLD: u8 = 1;
pub const ON_OFF: u8 = 2;
pub const LOOP: u8 = 3;

/// Deck switches mappings set on a sample slot, kept as state only.
const DECK_ONLY: [&str; 14] = [
    "beatsync",
    "sync_enabled",
    "sync_mode",
    "keylock",
    "quantize",
    "slip_enabled",
    "filterLowKill",
    "filterMidKill",
    "filterHighKill",
    "loop_in",
    "loop_out",
    "reloop_exit",
    "beat_active",
    "track_color",
];

/// Deck buttons with nothing to do on a sample, which has no beat grid or waveform view.
const DECK_ONLY_PUSH: [&str; 2] = ["beats_translate_earlier", "beats_translate_later"];

/// Hot cues on each sample slot.
pub const SAMPLE_HOTCUES: usize = 8;

/// Frames over which a cut-off sample fades out, so it doesn't click.
const FADE_FRAMES: usize = 96;

/// A sound driven by `k` (0 to 1): it comes up and its peaks round off, full scale still reaching full scale.
fn drive(x: f32, k: f32) -> f32 {
    let a = 0.01 + 7.0 * k;
    (a * x).tanh() / a.tanh()
}

pub fn sampler_group(n: usize) -> String {
    format!("[Sampler{}]", n + 1)
}

/// A sample ready to play: stereo 16-bit frames at the engine's rate.
pub struct Sample {
    frames: Box<[[i16; 2]]>,
    rate: f64,
}

impl Sample {
    /// Built-in sound `n` (see [`SAMPLE_NAMES`]) at `rate`.
    pub fn builtin(n: usize, rate: f64) -> Sample {
        let frames = sound(n, rate as f32).into_iter().map(|v| [v, v]);
        Sample::from_frames(frames, rate)
    }

    /// Decodes the audio file at `path` for an engine running at `rate`.
    /// Files longer than [`MAX_SAMPLE_SECONDS`] are refused.
    pub fn load(path: &Path, rate: f64) -> Result<Sample, String> {
        let decoder = Decoder::open(path)?;
        let max = (MAX_SAMPLE_SECONDS * decoder.audio().sample_rate.max(1) as f64) as usize;
        if decoder.length_known() && decoder.audio().len() > max {
            return Err(too_long(path));
        }
        let mut long = false;
        let audio = decoder.run(|a| {
            long = a.decoded() > max;
            !long
        })?;
        if long {
            return Err(too_long(path));
        }
        Ok(Sample::from_audio(&audio, rate))
    }

    /// `audio` resampled to `rate`.
    pub fn from_audio(audio: &Audio, rate: f64) -> Sample {
        let len = audio.decoded();
        let step = audio.sample_rate as f64 / rate;
        let out = if step > 0.0 { (len as f64 / step) as usize } else { 0 };
        let frames = (0..out).map(|i| {
            let x = i as f64 * step;
            let (j, t) = (x as usize, (x.fract()) as f32);
            let (a, b) = (audio.frame(j), audio.frame((j + 1).min(len.saturating_sub(1))));
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        });
        Sample::from_frames(frames, rate)
    }

    /// A mono sound at `rate`, the same on both sides.
    pub(crate) fn from_mono(frames: &[f32], rate: f64) -> Sample {
        Sample::from_frames(frames.iter().map(|&v| [v, v]), rate)
    }

    fn from_frames(frames: impl Iterator<Item = [f32; 2]>, rate: f64) -> Sample {
        let q = |v: f32| (v.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        Sample { frames: frames.map(|[l, r]| [q(l), q(r)]).collect(), rate }
    }

    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn seconds(&self) -> f64 {
        self.len() as f64 / self.rate
    }

    /// The sample as [`Audio`], for the preview player.
    pub fn to_audio(&self) -> Audio {
        let f = |v: i16| v as f32 / i16::MAX as f32;
        let frames = self.frames.iter().map(|&[l, r]| [f(l), f(r)]).collect();
        Audio::from_frames(self.rate as u32, frames)
    }

    #[inline]
    pub(crate) fn frame(&self, i: usize) -> [f32; 2] {
        let f = |v: i16| v as f32 * (1.0 / i16::MAX as f32);
        self.frames.get(i).map_or([0.0; 2], |&[l, r]| [f(l), f(r)])
    }
}

impl crate::engine::Frames for Sample {
    fn frame(&self, i: usize) -> [f32; 2] {
        Sample::frame(self, i)
    }
}

/// A time-stretcher a slot shifted in key plays through: the slot it is lent to, and what it rendered last.
struct Shift {
    stretch: KeyShifter,
    owner: Option<usize>,
    out: [[f32; 2]; SHIFT_CHUNK],
    at: usize,
}

fn too_long(path: &Path) -> String {
    format!(
        "{} is longer than a minute, so it can't go on a sampler pad. Load it on a deck instead.",
        path.file_name().unwrap_or_default().to_string_lossy()
    )
}

/// The app's end of the sampler's queues.
pub(crate) struct SamplerInput {
    samples: rtrb::Producer<(usize, Option<Arc<Sample>>)>,
    done: rtrb::Consumer<Arc<Sample>>,
}

impl SamplerInput {
    /// Puts `sample` on slot `n`, or empties it. Frees samples the players
    /// have finished with. False if the queue is full.
    pub(crate) fn send(&mut self, n: usize, sample: Option<Arc<Sample>>) -> bool {
        while self.done.pop().is_ok() {}
        self.samples.push((n, sample)).is_ok()
    }
}

struct Player {
    sample: Option<Arc<Sample>>,
    /// Where it plays, in frames; fractional once the rate or direction changes.
    pos: f64,
    playing: bool,
    /// The sound that was cut off, fading out: its position and the frames
    /// of fade left.
    tail: Option<(Arc<Sample>, usize, usize)>,
    /// A loop just wrapped: where the sound would have run on, and the frames of crossfade left of all of them.
    seam: Option<(f64, u32, u32)>,
    down: bool,
    go: ControlHandle,
    go_edge: Edge,
    /// Frames into the block a lane's press fell on: it starts silent until then.
    wait: usize,
    stop: ControlHandle,
    stop_edge: Edge,
    play: ControlHandle,
    play_indicator: ControlHandle,
    mode: ControlHandle,
    repeat: ControlHandle,
    loaded: ControlHandle,
    duration: ControlHandle,
    volume: ControlHandle,
    pregain: ControlHandle,
    /// How hard the sound is driven, 0 clean to 1 saturated and fuller, and that value for this buffer.
    drive: ControlHandle,
    driven: f32,
    /// Seconds a press waits before the sound starts, counted in frames here so it lands on the sample.
    start_delay: ControlHandle,
    /// A beat step (1/16 to 4 beats) a press waits for: the sound starts on the next such step of the beat
    /// heard, worked out on the frame in [`Samplers::plan`]; 0 starts it at once.
    start_beats: ControlHandle,
    /// The step a press made this buffer still waits to be put on the beat for.
    on_beat: Option<f64>,
    /// Headphone cue, speed (8% either way) and direction, as a deck's.
    pfl: ControlHandle,
    rate: ControlHandle,
    reverse: ControlHandle,
    /// CUE: held while stopped, it plays from the start and stops on release.
    cue: ControlHandle,
    cueing: bool,
    fwd: ControlHandle,
    back: ControlHandle,
    /// Frames moved per frame played, set once per buffer.
    speed: f64,
    /// The frequency factor of its key (1 as recorded), and the stretcher it plays through for it, if any.
    transpose: f64,
    shift: Option<usize>,
    /// A sequenced hit's speed for its pitch and its gain (1 when played by hand).
    note: f64,
    velocity: f32,
    position: ControlHandle,
    /// The position last written, so one a mapping sets is seen as a seek.
    shown: f64,
    samples: ControlHandle,
    vu: ControlHandle,
    peak: f32,
    /// The level being played (volume x pregain), gliding to `target`, so
    /// turning a pad's level while it plays doesn't zip.
    gain: f32,
    /// The level the controls ask for, read once per buffer.
    target: f32,
    moves: Moves,
}

/// A hot cue on a sample slot: where it is (negative when unset), and its buttons.
struct SampleCue {
    at: f64,
    /// activate, gotoandplay, goto, gotoandstop, set, clear, cueloop.
    buttons: [ControlHandle; 7],
    edges: [Edge; 7],
    status: ControlHandle,
    position: ControlHandle,
}

/// A slot's hot cues, loop, jumps and temporary speed change, as a deck's.
struct Moves {
    cues: Vec<SampleCue>,
    /// The loop, in frames, and whether it plays.
    loop_start: ControlHandle,
    loop_end: ControlHandle,
    looping: ControlHandle,
    size: ControlHandle,
    /// A playing loop's length in beats, any size down to 2 ms, for lanes sweeping it (0 leaves it alone).
    length: ControlHandle,
    /// beatloop_activate, beatloop_toggle, loop_double, loop_halve, reloop_toggle, loop_remove,
    /// beatjump_forward, beatjump_backward, beatjump_size_double, beatjump_size_halve.
    pushes: [ControlHandle; 10],
    edges: [Edge; 10],
    /// beatloop_N_activate and _toggle per size, and _enabled, lit while that loop plays.
    sized: Vec<([ControlHandle; 2], [Edge; 2], ControlHandle)>,
    jump: ControlHandle,
    temp: [ControlHandle; 2],
    bpm: ControlHandle,
    /// loop_move_N_forward and _backward per beat jump size.
    shifts: Vec<([ControlHandle; 2], [Edge; 2])>,
    /// Beats, and loop lengths, to move the loop by (loop_move, loop_move_loops).
    shift_by: [ControlHandle; 2],
    /// Semitones the slot plays above its own key; pitch_up, pitch_down and reset_key step it.
    pitch: ControlHandle,
    key_steps: [ControlHandle; 3],
    key_edges: [Edge; 3],
    /// The slot's group version, length and rate after the last update: with none changed, an update would press
    /// nothing and write nothing, and polling its couple of hundred controls is skipped.
    seen: Option<(u32, usize, f64)>,
}

impl Moves {
    fn new(reg: &ControlRegistry, g: &str) -> Moves {
        for k in DECK_ONLY_PUSH {
            reg.push(g, k);
        }
        reg.create(g, "key", 0.0, 0.0, 24.0, Behavior::Free);
        reg.create(g, "waveform_zoom", 3.0, 1.0, 10.0, Behavior::Free);
        let cues = (1..=SAMPLE_HOTCUES)
            .map(|n| {
                let k = |s: &str| format!("hotcue_{n}_{s}");
                crate::controls::alias(reg, g, &k("enabled"), g, &k("status"));
                crate::controls::alias(reg, g, &k("gotoandloop"), g, &k("cueloop"));
                SampleCue {
                    at: -1.0,
                    buttons: ["activate", "gotoandplay", "goto", "gotoandstop", "set", "clear", "cueloop"]
                        .map(|s| reg.push(g, &k(s))),
                    edges: Default::default(),
                    status: reg.indicator(g, &k("status"), 2.0),
                    position: reg.indicator(g, &k("position"), f64::MAX),
                }
            })
            .collect();
        let sized = crate::controls::BEATLOOP_SIZES
            .iter()
            .map(|s| {
                let k = |e: &str| format!("beatloop_{s}_{e}");
                (
                    [reg.push(g, &k("activate")), reg.push(g, &k("toggle"))],
                    Default::default(),
                    reg.indicator(g, &k("enabled"), 1.0),
                )
            })
            .collect();
        Moves {
            cues,
            loop_start: reg.create(g, "loop_start_position", -1.0, -1.0, f64::MAX, Behavior::Free),
            loop_end: reg.create(g, "loop_end_position", -1.0, -1.0, f64::MAX, Behavior::Free),
            looping: reg.toggle(g, "loop_enabled"),
            length: reg.create(g, "loop_length", 0.0, 0.0, 64.0, Behavior::Free),
            size: reg.create(g, "beatloop_size", 4.0, crate::controls::SHORTEST_LOOP_BEATS, 512.0, Behavior::Free),
            pushes: [
                "beatloop_activate",
                "beatloop_toggle",
                "loop_double",
                "loop_halve",
                "reloop_toggle",
                "loop_remove",
                "beatjump_forward",
                "beatjump_backward",
                "beatjump_size_double",
                "beatjump_size_halve",
            ]
            .map(|k| reg.push(g, k)),
            edges: Default::default(),
            sized,
            jump: reg.create(g, "beatjump_size", 4.0, 0.03125, 512.0, Behavior::Free),
            temp: [reg.push(g, "rate_temp_up"), reg.push(g, "rate_temp_down")],
            bpm: reg.create(g, "bpm", 0.0, 0.0, 512.0, Behavior::Free),
            shifts: crate::controls::BEATJUMP_SIZES
                .iter()
                .map(|&s| {
                    let k = |e: &str| format!("loop_move_{}_{e}", crate::controls::size_name(s));
                    ([reg.push(g, &k("forward")), reg.push(g, &k("backward"))], Default::default())
                })
                .collect(),
            shift_by: ["loop_move", "loop_move_loops"].map(|k| reg.create(g, k, 0.0, -512.0, 512.0, Behavior::Free)),
            pitch: reg.create(g, "pitch_adjust", 0.0, -12.0, 12.0, Behavior::Free),
            key_steps: ["pitch_up", "pitch_down", "reset_key"].map(|k| reg.push(g, k)),
            key_edges: Default::default(),
            seen: None,
        }
    }

    /// How much faster the slot plays for its pitch: a semitone up is 2^(1/12) times as fast.
    fn pitch_ratio(&self) -> f64 {
        2f64.powf(self.pitch.get() / 12.0)
    }

    /// Frames in a beat: from the slot's tempo when it has one, else the sample is taken as one bar.
    fn beat(&self, len: usize, rate: f64) -> f64 {
        let bpm = self.bpm.get();
        if bpm > 0.0 { 60.0 / bpm * rate } else { len as f64 / 4.0 }
    }

    /// The loop playing, in frames, if one is.
    fn region(&self) -> Option<(f64, f64)> {
        let (s, e) = (self.loop_start.get(), self.loop_end.get());
        (self.looping.get_bool() && s >= 0.0 && e > s).then_some((s, e))
    }

    fn set_loop(&self, start: f64, end: f64) {
        self.loop_start.set(start);
        self.loop_end.set(end);
        self.looping.set_bool(true);
    }
}

impl Player {
    fn looping(&self) -> bool {
        self.mode.get() as u8 == LOOP || self.repeat.get_bool()
    }

    /// Stops, fading out what was playing.
    fn cut(&mut self) {
        if self.playing
            && let Some(s) = &self.sample
        {
            self.tail = Some((s.clone(), self.pos as usize, FADE_FRAMES));
        }
        self.playing = false;
        self.pos = self.start_pos();
    }

    /// The start: the end when playing backwards.
    fn start_pos(&self) -> f64 {
        match &self.sample {
            Some(s) if self.reverse.get_bool() => s.len().saturating_sub(1) as f64,
            _ => 0.0,
        }
    }

    fn len(&self) -> usize {
        self.sample.as_ref().map_or(0, |s| s.len())
    }

    fn start(&mut self) {
        self.cut();
        self.wait = 0;
        self.on_beat = None;
        self.playing = self.sample.is_some();
        (self.note, self.velocity) = (1.0, 1.0);
    }

    /// Starts as a sequenced step: faster or slower for its pitch, at its velocity.
    fn strike(&mut self, speed: f32, gain: f32) {
        self.start();
        (self.note, self.velocity) = (f64::from(speed), gain);
    }

    /// Plays from `at`, or moves there and stops.
    fn jump_to(&mut self, at: f64, play: bool) {
        if play {
            self.start();
        } else {
            self.cut();
        }
        self.pos = at.clamp(0.0, self.len().saturating_sub(1) as f64);
        // So the play switch, read after, agrees.
        self.play.set_bool(self.playing);
    }

    /// Hot cues, loops and jumps, before a buffer.
    fn moves_update(&mut self, rate: f64) {
        let len = self.len();
        if self.moves.seen == Some((self.moves.bpm.group_version(), len, rate)) {
            return;
        }
        self.moves_poll(len, rate);
        self.moves.seen = Some((self.moves.bpm.group_version(), self.len(), rate));
    }

    fn moves_poll(&mut self, len: usize, rate: f64) {
        let beat = self.moves.beat(len, rate);
        for c in 0..self.moves.cues.len() {
            let cue = &mut self.moves.cues[c];
            let mut hit = [false; 7];
            for (k, h) in hit.iter_mut().enumerate() {
                *h = cue.edges[k].pressed(&cue.buttons[k]);
            }
            let at = cue.at;
            let [activate, play, goto, stop, set, clear, cueloop] = hit;
            if clear {
                self.moves.cues[c].at = -1.0;
            } else if set || (activate && at < 0.0) {
                self.moves.cues[c].at = self.pos;
            } else if at >= 0.0 && (activate || play) {
                self.jump_to(at, true);
            } else if at >= 0.0 && (goto || stop) {
                let playing = self.playing && goto;
                self.jump_to(at, playing);
            } else if at >= 0.0 && cueloop {
                self.moves.set_loop(at, at + beat * self.moves.size.get());
                self.jump_to(at, true);
            }
            let cue = &self.moves.cues[c];
            let status = if cue.at < 0.0 { 0.0 } else { 1.0 };
            if cue.status.get() != status {
                cue.status.set(status);
                cue.position.set(if cue.at < 0.0 { -1.0 } else { cue.at * 2.0 });
            }
        }
        let m = &mut self.moves;
        let mut hit = [false; 10];
        for (k, h) in hit.iter_mut().enumerate() {
            *h = m.edges[k].pressed(&m.pushes[k]);
        }
        let [activate, toggle, double, halve, reloop, remove, fwd, back, jdouble, jhalve] = hit;
        let mut sized = None;
        for (n, (b, e, _)) in m.sized.iter_mut().enumerate() {
            let size = crate::controls::BEATLOOP_SIZES[n];
            if e[0].pressed(&b[0]) {
                sized = Some((size, false));
            }
            if e[1].pressed(&b[1]) {
                sized = Some((size, true));
            }
        }
        let playing_size = m.region().map(|(a, b)| (b - a) / beat);
        let wanted = match sized {
            Some((size, true)) if playing_size.is_some_and(|s| (s - size).abs() < 1e-6) => {
                m.looping.set_bool(false);
                None
            }
            Some((size, _)) => {
                m.size.set(size);
                Some(m.size.get())
            }
            None if toggle && m.region().is_some() => {
                m.looping.set_bool(false);
                None
            }
            None => (activate || toggle).then(|| m.size.get()),
        };
        if let Some(size) = wanted {
            let start = self.pos.min(len.saturating_sub(1) as f64);
            m.set_loop(start, start + beat * size);
        }
        if double || halve {
            let f = if double { 2.0 } else { 0.5 };
            m.size.set((m.size.get() * f).clamp(crate::controls::SHORTEST_LOOP_BEATS, 512.0));
            if let Some((a, b)) = m.region() {
                m.loop_end.set(a + (b - a) * f);
            }
        }
        if reloop {
            let (a, b) = (m.loop_start.get(), m.loop_end.get());
            m.looping.set_bool(!m.looping.get_bool() && a >= 0.0 && b > a);
        }
        if remove {
            m.looping.set_bool(false);
            m.loop_start.set(-1.0);
            m.loop_end.set(-1.0);
        }
        if jdouble || jhalve {
            let f = if jdouble { 2.0 } else { 0.5 };
            m.jump.set((m.jump.get() * f).clamp(0.03125, 512.0));
        }
        let length = m.length.get();
        if let Some((a, _)) = m.region().filter(|_| length > 0.0) {
            m.loop_end.set(a + (beat * length).max(rate * crate::engine::MIN_LOOP_SECONDS));
        }
        let size = m.region().map(|(a, b)| (b - a) / beat);
        for (n, (_, _, lit)) in m.sized.iter().enumerate() {
            let on = size.is_some_and(|s| (s - crate::controls::BEATLOOP_SIZES[n]).abs() < 1e-6);
            if lit.get_bool() != on {
                lit.set_bool(on);
            }
        }
        if fwd || back {
            let by = beat * m.jump.get() * if fwd { 1.0 } else { -1.0 };
            self.pos = (self.pos + by).clamp(0.0, len.saturating_sub(1) as f64);
        }
        let mut beats: f64 = m.shift_by[0].get();
        let loops = m.shift_by[1].get();
        for h in &m.shift_by {
            if h.get() != 0.0 {
                h.set(0.0);
            }
        }
        for (n, (b, e)) in m.shifts.iter_mut().enumerate() {
            let size = crate::controls::BEATJUMP_SIZES[n];
            beats += size * (e[0].pressed(&b[0]) as i8 - e[1].pressed(&b[1]) as i8) as f64;
        }
        let (a, b) = (m.loop_start.get(), m.loop_end.get());
        if (beats != 0.0 || loops != 0.0) && a >= 0.0 && b > a {
            // A playing loop takes the position with it, as a deck's does.
            let by = beat * beats + (b - a) * loops;
            if m.region().is_some() {
                self.pos = (self.pos + by).clamp(0.0, len.saturating_sub(1) as f64);
            }
            m.loop_start.set(a + by);
            m.loop_end.set(b + by);
        }
        let mut hit = [false; 3];
        for (k, h) in hit.iter_mut().enumerate() {
            *h = m.key_edges[k].pressed(&m.key_steps[k]);
        }
        let [up, down, reset] = hit;
        if up || down {
            m.pitch.set(m.pitch.get() + if up { 1.0 } else { -1.0 });
        }
        if reset {
            m.pitch.set(0.0);
        }
    }
}

pub(crate) struct Samplers {
    players: Vec<Player>,
    shifts: Vec<Shift>,
    rate: f64,
    /// How far a level glides towards its target each frame.
    glide: f32,
    /// Whether any player is sounding (playing or fading), so a buffer
    /// with none skips them all.
    active: bool,
    /// Slots sent through the effect units, bit N for slot N + 1.
    sends: u32,
    incoming: rtrb::Consumer<(usize, Option<Arc<Sample>>)>,
    done: rtrb::Producer<Arc<Sample>>,
    /// The pad studio's steps, and how far through this buffer's the frames are.
    seq: crate::pad_seq::PadSeq,
    hit: usize,
    frame: usize,
}

impl Samplers {
    pub(crate) fn new(reg: &ControlRegistry, sample_rate: f64) -> (Self, SamplerInput) {
        for g in ["[Master]", "[App]"] {
            if let Some(c) = reg.get(g, "num_samplers") {
                c.set(NUM_SAMPLERS as f64);
            }
        }
        let players = (0..NUM_SAMPLERS)
            .map(|n| {
                let g = sampler_group(n);
                let g = g.as_str();
                let sample = (n < SAMPLE_NAMES.len()).then(|| Arc::new(Sample::builtin(n, sample_rate)));
                let loaded = reg.indicator(g, "track_loaded", 1.0);
                let duration = reg.indicator(g, "duration", MAX_SAMPLE_SECONDS * 2.0);
                loaded.set_bool(sample.is_some());
                // The app answers these: they change what the slot holds.
                reg.push(g, "LoadSelectedTrack");
                reg.push(g, "eject");
                duration.set(sample.as_ref().map_or(0.0, |s| s.seconds()));
                let samples = reg.indicator(g, "track_samples", f64::MAX);
                samples.set(sample.as_ref().map_or(0.0, |s| s.len() as f64 * 2.0));
                reg.indicator(g, "track_samplerate", 384_000.0).set(sample_rate);
                // Deck controls a sample slot holds but has no use for: pads play at their own tempo, unlooped.
                for k in DECK_ONLY {
                    reg.toggle(g, k);
                }
                reg.create(g, "file_bpm", 0.0, 0.0, 512.0, Behavior::Free);
                reg.create(g, "orientation", 1.0, 0.0, 2.0, Behavior::Free);
                Player {
                    sample,
                    pos: 0.0,
                    playing: false,
                    tail: None,
                    seam: None,
                    down: false,
                    go: {
                        // The deck names mappings use for a sampler's play and stop.
                        for (old, new) in [
                            ("start_play", "cue_gotoandplay"),
                            ("start_stop", "cue_gotoandstop"),
                            ("stop", "cue_gotoandstop"),
                            ("play_stutter", "cue_gotoandplay"),
                        ] {
                            crate::controls::alias(reg, g, old, g, new);
                        }
                        reg.push(g, "cue_gotoandplay")
                    },
                    go_edge: Edge::default(),
                    wait: 0,
                    stop: reg.push(g, "cue_gotoandstop"),
                    stop_edge: Edge::default(),
                    play: reg.toggle(g, "play"),
                    play_indicator: reg.indicator(g, "play_indicator", 1.0),
                    mode: reg.create(g, "play_mode", 0.0, 0.0, 3.0, Behavior::Free),
                    repeat: reg.toggle(g, "repeat"),
                    loaded,
                    duration,
                    volume: reg.create(g, "volume", 1.0, 0.0, 1.0, Behavior::Linear),
                    pregain: reg.create(g, "pregain", 1.0, 0.0, 2.0, Behavior::CenteredOnDefault),
                    drive: reg.create(g, "drive", 0.0, 0.0, 1.0, Behavior::Linear),
                    driven: 0.0,
                    start_delay: reg.create(g, "start_delay", 0.0, 0.0, 8.0, Behavior::Linear),
                    start_beats: reg.create(g, "start_beats", 0.0, 0.0, 4.0, Behavior::Linear),
                    on_beat: None,
                    pfl: reg.toggle(g, "pfl"),
                    rate: reg.create(g, "rate", 0.0, -1.0, 1.0, Behavior::Linear),
                    reverse: reg.toggle(g, "reverse"),
                    cue: {
                        reg.indicator(g, "cue_indicator", 1.0);
                        reg.push(g, "cue_default")
                    },
                    cueing: false,
                    fwd: reg.push(g, "fwd"),
                    back: reg.push(g, "back"),
                    speed: 1.0,
                    transpose: 1.0,
                    shift: None,
                    note: 1.0,
                    velocity: 1.0,
                    position: reg.create(g, "playposition", 0.0, 0.0, 1.0, Behavior::Linear),
                    shown: 0.0,
                    samples,
                    vu: reg.indicator(g, "vu_meter", 1.0),
                    peak: 0.0,
                    gain: 1.0,
                    target: 1.0,
                    moves: Moves::new(reg, g),
                }
            })
            .collect();
        let (samples, incoming) = rtrb::RingBuffer::new(NUM_SAMPLERS * 2);
        let (done, done_rx) = rtrb::RingBuffer::new(NUM_SAMPLERS * 4);
        (
            Self {
                players,
                shifts: (0..KEY_SHIFTED)
                    .map(|_| Shift {
                        stretch: KeyShifter::new(sample_rate),
                        owner: None,
                        out: [[0.0; 2]; SHIFT_CHUNK],
                        at: SHIFT_CHUNK,
                    })
                    .collect(),
                rate: sample_rate,
                // About 5 ms to settle.
                glide: (1.0 / (0.005 * sample_rate)).min(1.0) as f32,
                active: false,
                sends: 0,
                incoming,
                done,
                seq: crate::pad_seq::PadSeq::new(reg),
                hit: 0,
                frame: 0,
            },
            SamplerInput { samples, done: done_rx },
        )
    }

    /// Reads the controls and new samples before a buffer.
    #[cfg(test)]
    pub(crate) fn update(&mut self) {
        self.update_at(|_| None, true);
    }

    /// Reads the controls for a block; `pressed_at` gives the frame into it a lane pressed a control on. Hot cues,
    /// loops and jumps (`moves`) are read once a buffer, and in a lane's sub-block only when a lane pressed something:
    /// polling their few hundred controls per sub-block was most of what chopping lanes cost.
    pub(crate) fn update_at(&mut self, pressed_at: impl Fn(&ControlHandle) -> Option<usize>, moves: bool) {
        while let Ok((n, sample)) = self.incoming.pop() {
            let Some(p) = self.players.get_mut(n) else {
                continue;
            };
            p.cut();
            p.loaded.set_bool(sample.is_some());
            p.duration.set(sample.as_ref().map_or(0.0, |s| s.seconds()));
            p.samples.set(sample.as_ref().map_or(0.0, |s| s.len() as f64 * 2.0));
            let old = std::mem::replace(&mut p.sample, sample);
            // The fading tail keeps its own reference; return both.
            for s in old.into_iter().chain(p.tail.take().map(|t| t.0)) {
                let _ = self.done.push(s);
            }
        }
        for p in &mut self.players {
            let was_playing = p.playing;
            let down = p.go.get_bool();
            let pressed = p.go_edge.pressed(&p.go);
            let released = p.down && !down;
            p.down = down;
            let mode = p.mode.get() as u8;
            // A position a mapping set moves the play head.
            let at = p.position.get();
            if (at - p.shown).abs() > 1e-9 {
                p.pos = at.clamp(0.0, 1.0) * p.len().saturating_sub(1) as f64;
                p.shown = at;
            }
            let cue = p.cue.get_bool();
            if cue && !p.cueing {
                if p.playing {
                    p.cut();
                    p.pos = p.start_pos();
                } else {
                    p.start();
                    p.cueing = true;
                }
            } else if !cue && p.cueing {
                p.cueing = false;
                p.cut();
            }
            let dir = if p.reverse.get_bool() { -1.0 } else { 1.0 };
            let seek = 3.0 * (p.fwd.get_bool() as i8 - p.back.get_bool() as i8) as f64;
            let temp = 0.04 * (p.moves.temp[0].get_bool() as i8 - p.moves.temp[1].get_bool() as i8) as f64;
            if moves {
                p.moves_update(self.rate);
            }
            p.speed = dir * (1.0 + 0.08 * p.rate.get() + temp) + seek;
            p.transpose = p.moves.pitch_ratio();
            if p.stop_edge.pressed(&p.stop) {
                p.cut();
            } else if pressed {
                if p.playing && (mode == ON_OFF || mode == LOOP) {
                    p.cut();
                } else {
                    p.start();
                    let delay = (p.start_delay.get().clamp(0.0, 8.0) * self.rate).round() as usize;
                    p.wait = pressed_at(&p.go).unwrap_or(0) + delay;
                    let step = p.start_beats.get().clamp(0.0, 4.0);
                    p.on_beat = (step > 1e-3).then_some(step);
                }
                // A tap too quick to see still plays in hold mode.
                p.down = true;
            } else if released && mode == HOLD {
                p.cut();
            } else if p.play.get_bool() != p.playing {
                // Play starts it from wherever it stopped (the start once played out).
                if p.play.get_bool() {
                    let at_end = p.pos < 0.0 || p.pos >= p.len() as f64;
                    let pos = if at_end { p.start_pos() } else { p.pos };
                    p.playing = p.sample.is_some();
                    p.pos = pos;
                } else {
                    let pos = p.pos;
                    p.cut();
                    p.pos = pos;
                }
            }
            p.play.set_bool(p.playing);
            p.target = (p.volume.get() * p.pregain.get()) as f32;
            p.driven = p.drive.get().clamp(0.0, 1.0) as f32;
            if !(was_playing && p.playing) {
                // A sound starting starts at the level set; only a level
                // turned while one plays glides.
                p.gain = p.target;
            }
        }
        self.lend_shifts();
        self.active = self.players.iter().any(|p| p.playing || p.tail.is_some());
    }

    /// Lends the time-stretchers to the slots playing forwards in another key, and takes them back from the
    /// rest. A slot with none plays faster or slower for its key.
    fn lend_shifts(&mut self) {
        for (i, p) in self.players.iter_mut().enumerate() {
            let wants = p.playing && (p.transpose - 1.0).abs() > 1e-9 && p.speed > 0.0 && p.speed <= MAX_RATE;
            match p.shift {
                Some(k) if !wants => {
                    self.shifts[k].owner = None;
                    p.shift = None;
                }
                None if wants => {
                    if let Some(k) = self.shifts.iter().position(|s| s.owner.is_none()) {
                        let s = &mut self.shifts[k];
                        s.stretch.stop();
                        (s.owner, s.at) = (Some(i), SHIFT_CHUNK);
                        p.shift = Some(k);
                    }
                }
                _ => {}
            }
            if p.shift.is_none() {
                p.speed *= p.transpose;
            }
        }
    }

    /// The pad studio's own tempo.
    pub(crate) fn studio_bpm(&self) -> f64 {
        self.seq.bpm()
    }

    /// Plans the pad studio's steps for a buffer of `frames`, after `update`; taps start at once.
    pub(crate) fn plan(&mut self, frames: usize, rate: f64, source: crate::groove::Source) {
        self.seq.plan(frames, rate, source);
        let per_beat = 60.0 * rate / source.bpm.max(1.0);
        for p in &mut self.players {
            if let Some(step) = p.on_beat.take() {
                // The beat heard at the press, and the frames from there to the next step of it.
                let beats = match source.beat {
                    Some(b) => {
                        let at = b + p.wait as f64 / per_beat;
                        ((at / step + 1e-9).floor() + 1.0) * step - at
                    }
                    None => step,
                };
                p.wait += (beats * per_beat).round() as usize;
            }
        }
        (self.hit, self.frame) = (0, 0);
        let taps = self.seq.taps();
        for k in (0..crate::pad_seq::PADS).filter(|k| taps >> k & 1 == 1) {
            self.players[crate::pad_seq::FIRST_SLOT + k].start();
        }
        if taps != 0 || !self.seq.hits().is_empty() {
            self.active = true;
        }
    }

    /// The samplers' next frame, mixed.
    /// Which slots go through the effect units (bit N for slot N + 1), set once per buffer.
    pub(crate) fn set_sends(&mut self, mask: u32) {
        self.sends = mask;
    }

    /// The samplers' next frame: the slots played dry, those sent to the effect units, and
    /// what of both is cued in the headphones.
    pub(crate) fn next(&mut self) -> ([f32; 2], [f32; 2], [f32; 2]) {
        let mut sum = [0.0f32; 2];
        let mut send = [0.0f32; 2];
        let mut cue = [0.0f32; 2];
        while let Some(&h) = self.seq.hits().get(self.hit).filter(|h| h.frame <= self.frame) {
            self.players[crate::pad_seq::FIRST_SLOT + h.pad].strike(h.speed, h.gain);
            self.hit += 1;
        }
        self.frame += 1;
        if !self.active {
            return (sum, send, cue);
        }
        let sends = self.sends;
        for (i, p) in self.players.iter_mut().enumerate() {
            if !p.playing && p.tail.is_none() {
                continue;
            }
            let waiting = p.wait > 0;
            p.wait = p.wait.saturating_sub(1);
            p.gain += (p.target - p.gain) * self.glide;
            let gain = p.gain * p.velocity;
            let speed = p.speed * p.note;
            let pfl = p.pfl.get_bool();
            let mut out = [0.0f32; 2];
            if let Some((s, pos, left)) = &mut p.tail {
                let g = gain * *left as f32 / FADE_FRAMES as f32;
                let v = s.frame(*pos);
                out[0] += v[0] * g;
                out[1] += v[1] * g;
                *pos += 1;
                *left -= 1;
                if *left == 0
                    && let Some((s, ..)) = p.tail.take()
                {
                    let _ = self.done.push(s);
                }
            }
            if let Some(s) = p.sample.as_ref().filter(|_| p.playing && !waiting) {
                let len = s.len() as f64;
                if p.pos < 0.0 || p.pos >= len {
                    if p.looping() && len > 0.0 {
                        p.pos = p.pos.rem_euclid(len);
                    } else {
                        p.playing = false;
                    }
                }
                if let Some(sh) = p.shift.filter(|_| p.playing).and_then(|k| self.shifts.get_mut(k)) {
                    if sh.at == SHIFT_CHUNK {
                        let looping = p.moves.region().or(p.looping().then_some((0.0, len)));
                        sh.stretch.render(&**s, p.pos, speed, 1.0, p.transpose, looping, &mut sh.out);
                        sh.at = 0;
                    }
                    let v = sh.out[sh.at];
                    sh.at += 1;
                    out[0] += v[0] * gain;
                    out[1] += v[1] * gain;
                } else if p.playing {
                    let at = |x: f64| {
                        let (i, t) = (x.max(0.0) as usize, x.fract().abs() as f32);
                        let (a, b) = (s.frame(i), s.frame(i + 1));
                        [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
                    };
                    let mut v = at(p.pos);
                    // Across a loop's seam the run-on sound fades out as the loop's start fades in.
                    if let Some((old, left, n)) = &mut p.seam {
                        let w = *left as f32 / *n as f32;
                        let o = at(*old);
                        v = [v[0] * (1.0 - w) + o[0] * w, v[1] * (1.0 - w) + o[1] * w];
                        *old += speed;
                        *left -= 1;
                        if *left == 0 {
                            p.seam = None;
                        }
                    }
                    out[0] += v[0] * gain;
                    out[1] += v[1] * gain;
                }
                if p.playing {
                    p.pos += speed;
                    if let Some((a, b)) = p.moves.region() {
                        let span = b.min(len) - a;
                        if span > 0.0 && (p.pos >= a + span || (speed < 0.0 && p.pos < a)) {
                            let run_on = p.pos;
                            p.pos = a + (p.pos - a).rem_euclid(span);
                            // At most half the loop, so a loop of a few milliseconds keeps soft seams.
                            let most = (span / speed.abs().max(1e-9) * 0.5).floor().max(1.0);
                            let n = (FADE_FRAMES as f64).min(most) as u32;
                            if run_on < len - 1.0 && run_on >= 0.0 {
                                p.seam = Some((run_on, n, n));
                            }
                        }
                    }
                }
            } else if p.playing && p.sample.is_none() {
                p.playing = false;
            }
            if p.driven > 0.0 && gain > 1e-6 {
                out = out.map(|v| gain * drive(v / gain, p.driven));
            }
            p.peak = p.peak.max(out[0].abs()).max(out[1].abs());
            let to = if sends >> i & 1 == 1 { &mut send } else { &mut sum };
            to[0] += out[0];
            to[1] += out[1];
            if pfl {
                cue[0] += out[0];
                cue[1] += out[1];
            }
        }
        (sum, send, cue)
    }

    /// Writes the controls after a buffer.
    pub(crate) fn publish(&mut self) {
        for p in &mut self.players {
            if !p.playing && p.play.get_bool() {
                p.play.set_bool(false);
            }
            p.play_indicator.set_bool(p.playing);
            // Written only on a change, as anything watching controls is told of every write.
            let len = p.len().saturating_sub(1).max(1) as f64;
            let at = (p.pos / len).clamp(0.0, 1.0);
            if at != p.shown {
                p.shown = at;
                p.position.set(at);
            }
            let vu = p.peak.min(1.0) as f64;
            if vu != p.vu.get() {
                p.vu.set(vu);
            }
            p.peak = 0.0;
        }
    }
}

/// A small deterministic noise source, so the sounds are the same every run.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

/// Built-in sound `n` at `sr`, mono, peaking around 0.8.
fn sound(n: usize, sr: f32) -> Vec<f32> {
    let len = |seconds: f32| (seconds * sr) as usize;
    let t = |i: usize| i as f32 / sr;
    let mut noise = Noise(0x9e37_79b9 ^ n as u32);
    let mut phase = 0.0f32;
    let mut lp = 0.0f32;
    let mut hp_prev = 0.0f32;
    let mut hp = 0.0f32;
    match n {
        // Kick: a sine sweeping from 150 Hz down to 45 Hz.
        0 => (0..len(0.45))
            .map(|i| {
                let t = t(i);
                phase += TAU * (45.0 + 105.0 * (-t * 28.0).exp()) / sr;
                phase.sin() * (-t * 7.0).exp() * 0.9
            })
            .collect(),
        // Snare: a 190 Hz body and a burst of noise.
        1 => (0..len(0.3))
            .map(|i| {
                let t = t(i);
                phase += TAU * 190.0 / sr;
                (phase.sin() * (-t * 25.0).exp() * 0.5 + noise.next() * (-t * 14.0).exp() * 0.45) * 0.9
            })
            .collect(),
        // Clap: three quick noise bursts and a tail, band-limited.
        2 => (0..len(0.35))
            .map(|i| {
                let t = t(i);
                let burst = [0.0, 0.011, 0.023]
                    .iter()
                    .map(|&s| if t >= s { (-(t - s) * 180.0).exp() } else { 0.0 })
                    .sum::<f32>()
                    + 0.6 * (-t * 12.0).exp();
                let x = noise.next();
                lp += 0.35 * (x - lp);
                (x - lp) * burst * 0.7
            })
            .collect(),
        // Closed hi-hat: high-passed noise, short.
        3 => (0..len(0.12))
            .map(|i| {
                let x = noise.next();
                hp = 0.6 * (hp + x - hp_prev);
                hp_prev = x;
                hp * (-t(i) * 45.0).exp() * 0.7
            })
            .collect(),
        // Air horn: three detuned saws in a minor third, with a little decay.
        4 => (0..len(1.2))
            .map(|i| {
                let t = t(i);
                let saw = |hz: f32| 2.0 * (t * hz).fract() - 1.0;
                let env = (t * 40.0).min(1.0) * if t > 1.0 { (1.2 - t) * 5.0 } else { 1.0 };
                let x = (saw(466.0) + saw(469.0) + saw(554.0)) / 3.0;
                lp += 0.25 * (x - lp);
                lp * env * 0.75
            })
            .collect(),
        // Siren: a square wave sweeping up and down.
        5 => (0..len(1.6))
            .map(|i| {
                let t = t(i);
                let hz = 700.0 + 350.0 * (TAU * 1.25 * t).sin();
                phase += TAU * hz / sr;
                let x = phase.sin().signum();
                lp += 0.2 * (x - lp);
                lp * (t * 30.0).min(1.0) * ((1.6 - t) * 6.0).min(1.0) * 0.45
            })
            .collect(),
        // Laser: a fast downward sweep.
        6 => (0..len(0.4))
            .map(|i| {
                let t = t(i);
                phase += TAU * (180.0 + 2800.0 * (-t * 14.0).exp()) / sr;
                phase.sin() * (-t * 6.0).exp() * 0.6
            })
            .collect(),
        // Crash: long, bright noise.
        _ => (0..len(1.8))
            .map(|i| {
                let x = noise.next();
                hp = 0.75 * (hp + x - hp_prev);
                hp_prev = x;
                hp * (-t(i) * 2.6).exp() * 0.5
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;

    #[test]
    fn drive_lifts_quiet_sound_and_keeps_full_scale() {
        assert!((drive(1.0, 1.0) - 1.0).abs() < 1e-6);
        assert!((drive(0.2, 0.0) - 0.2).abs() < 1e-3, "undriven it is clean");
        assert!(drive(0.2, 1.0) > 0.6, "driven hard a quiet sound comes up");
        assert!(drive(-0.5, 0.5) < 0.0);
    }

    fn samplers() -> (Arc<ControlRegistry>, Samplers, SamplerInput) {
        let reg = ControlRegistry::new();
        let (s, input) = Samplers::new(&reg, RATE);
        (reg, s, input)
    }

    fn run(s: &mut Samplers, frames: usize) -> f32 {
        let loud = (0..frames).map(|_| s.next().0[0].abs()).fold(0.0, f32::max);
        s.publish();
        loud
    }

    fn press(reg: &ControlRegistry, s: &mut Samplers, n: usize, down: bool) {
        reg.get(&sampler_group(n), "cue_gotoandplay").unwrap().set_bool(down);
        s.update();
    }

    fn playing(reg: &ControlRegistry, n: usize) -> bool {
        reg.get(&sampler_group(n), "play_indicator").unwrap().get_bool()
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_start_delay_holds_the_sound_to_the_frame() {
        let (reg, mut s, _) = samplers();
        reg.get(&sampler_group(0), "start_delay").unwrap().set(0.01);
        press(&reg, &mut s, 0, true);
        assert_eq!(run(&mut s, 480), 0.0, "silent through its 480 frames of wait");
        assert!(run(&mut s, 2_000) > 0.0, "and plays once they are out");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_beat_step_starts_the_sound_on_the_next_step_of_the_beat() {
        let (reg, mut s, _) = samplers();
        reg.get(&sampler_group(0), "start_beats").unwrap().set(1.0);
        press(&reg, &mut s, 0, true);
        // 120 BPM, a quarter of a beat in: the next beat is three quarters of 24000 frames on.
        let source = crate::groove::Source { bpm: 120.0, beat: Some(8.25) };
        s.plan(64, RATE, source);
        assert_eq!(s.players[0].wait, 18_000, "on the beat, to the frame");
        reg.get(&sampler_group(0), "start_beats").unwrap().set(0.25);
        press(&reg, &mut s, 0, false);
        press(&reg, &mut s, 0, true);
        s.plan(64, RATE, crate::groove::Source { bpm: 120.0, beat: Some(8.3) });
        assert_eq!(s.players[0].wait, 4_800, "on the next quarter of a beat");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn sent_slots_play_on_the_send_and_the_rest_dry() {
        let (reg, mut s, _) = samplers();
        press(&reg, &mut s, 0, true);
        s.set_sends(0b1);
        let (dry, send, _) = s.next();
        assert!(dry == [0.0; 2] && send != [0.0; 2], "{dry:?} {send:?}");
        s.set_sends(0);
        let (dry, send, _) = s.next();
        assert!(dry != [0.0; 2] && send == [0.0; 2], "{dry:?} {send:?}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn hot_cues_loops_and_jumps_on_a_sample_slot() {
        let (reg, mut s, _) = samplers();
        let c = |k: &str| reg.get(&sampler_group(0), k).unwrap();
        let tap = |s: &mut Samplers, k: &str| {
            c(k).set_bool(true);
            s.update();
            c(k).set_bool(false);
            s.update();
        };
        let len = s.players[0].len() as f64;
        // Hot cue 1 is set where the slot stands, then plays from there.
        s.players[0].pos = 100.0;
        tap(&mut s, "hotcue_1_activate");
        assert_eq!(c("hotcue_1_enabled").get(), 1.0);
        s.players[0].pos = 0.0;
        tap(&mut s, "hotcue_1_activate");
        assert!(s.players[0].playing && s.players[0].pos == 100.0);
        tap(&mut s, "hotcue_1_clear");
        assert_eq!(c("hotcue_1_status").get(), 0.0);
        // A one-beat loop (the sample is a bar) keeps the head inside it.
        tap(&mut s, "beatloop_1_activate");
        assert!(c("beatloop_1_enabled").get_bool() && c("loop_enabled").get_bool());
        let (a, b) = (c("loop_start_position").get(), c("loop_end_position").get());
        assert!((b - a - len / 4.0).abs() < 1.0, "{a} {b}");
        run(&mut s, (len / 2.0) as usize);
        assert!(
            s.players[0].pos >= a && s.players[0].pos < b && s.players[0].playing,
            "{a} {b} {} {}",
            s.players[0].pos,
            s.players[0].playing
        );
        tap(&mut s, "loop_halve");
        assert!(c("beatloop_0.5_enabled").get_bool());
        tap(&mut s, "beatloop_0.5_toggle");
        assert!(!c("loop_enabled").get_bool());
        let at = s.players[0].pos;
        tap(&mut s, "beatjump_backward");
        assert!(s.players[0].pos < at);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_sample_slot_loop_sweeps_down_to_a_buzz() {
        let (reg, mut s, _) = samplers();
        let c = |k: &str| reg.get(&sampler_group(0), k).unwrap();
        c("beatloop_1_activate").set_bool(true);
        s.update();
        c("beatloop_1_activate").set_bool(false);
        let beat = s.players[0].len() as f64 / 4.0;
        c("loop_length").set(0.25);
        s.update();
        let len = || c("loop_end_position").get() - c("loop_start_position").get();
        assert!((len() - beat * 0.25).abs() < 1e-6);
        // Far below the smallest pad, held to 2 ms.
        c("loop_length").set(1e-6);
        s.update();
        assert!(len() >= s.rate * 0.002 - 1e-6);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_sample_slot_moves_its_loop_and_steps_its_pitch() {
        let (reg, mut s, _) = samplers();
        let c = |k: &str| reg.get(&sampler_group(0), k).unwrap();
        let tap = |s: &mut Samplers, k: &str| {
            c(k).set_bool(true);
            s.update();
            c(k).set_bool(false);
            s.update();
        };
        let beat = s.players[0].len() as f64 / 4.0;
        // A playing one-beat loop moved a beat on takes the head with it.
        tap(&mut s, "beatloop_1_activate");
        let (a, at) = (c("loop_start_position").get(), s.players[0].pos);
        tap(&mut s, "loop_move_1_forward");
        assert!((c("loop_start_position").get() - a - beat).abs() < 1e-6);
        assert!((s.players[0].pos - at - beat).abs() < 1e-6);
        // Off, it moves alone; loop_move counts beats as the buttons do.
        c("loop_enabled").set_bool(false);
        let at = s.players[0].pos;
        c("loop_move").set(-0.5);
        s.update();
        assert!((c("loop_start_position").get() - a - beat / 2.0).abs() < 1e-6);
        assert_eq!(s.players[0].pos, at);
        // A semitone up is 2^(1/12) times the frequency at the same speed; reset_key puts it back.
        tap(&mut s, "pitch_up");
        tap(&mut s, "pitch_up");
        tap(&mut s, "pitch_down");
        assert_eq!(c("pitch_adjust").get(), 1.0);
        assert!((s.players[0].transpose - 2f64.powf(1.0 / 12.0)).abs() < 1e-9);
        tap(&mut s, "reset_key");
        assert_eq!(s.players[0].transpose, 1.0);
    }

    /// Crossings of zero going up, a second, in what slot 9 plays.
    fn pitch_heard(s: &mut Samplers, frames: usize) -> f64 {
        let out: Vec<f32> = (0..frames).map(|_| s.next().0[0]).collect();
        let ups = out.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        ups as f64 * RATE / frames as f64
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_key_shifted_slot_keeps_its_speed() {
        let (reg, mut s, mut input) = samplers();
        let tone: Vec<f32> =
            (0..2 * RATE as usize).map(|i| 0.5 * (TAU * 440.0 * i as f32 / RATE as f32).sin()).collect();
        assert!(input.send(9, Some(Arc::new(Sample::from_mono(&tone, RATE)))));
        let g = sampler_group(9);
        reg.get(&g, "play_mode").unwrap().set(LOOP as f64);
        for _ in 0..12 {
            reg.get(&g, "pitch_up").unwrap().set_bool(true);
            s.update();
            reg.get(&g, "pitch_up").unwrap().set_bool(false);
            s.update();
        }
        press(&reg, &mut s, 9, true);
        // Past the stretcher's start, an octave up: twice the frequency, the head moving at the usual speed.
        pitch_heard(&mut s, RATE as usize / 4);
        let at = s.players[9].pos;
        let heard = pitch_heard(&mut s, RATE as usize / 2);
        assert!((heard - 880.0).abs() < 15.0, "{heard}");
        assert!((s.players[9].pos - at - RATE / 2.0).abs() < 1.0, "{}", s.players[9].pos - at);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn sounds_are_short_and_in_range() {
        for (n, &name) in SAMPLE_NAMES.iter().enumerate() {
            let s = sound(n, 48_000.0);
            let peak = s.iter().fold(0.0f32, |p, v| p.max(v.abs()));
            assert!(s.len() < 48_000 * 2, "{name}");
            assert!(peak > 0.1 && peak <= 1.0, "{name} peaks at {peak}");
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn sixteen_slots_and_the_first_eight_have_sounds() {
        let (reg, _, _) = samplers();
        for n in 0..NUM_SAMPLERS {
            let loaded = reg.get(&sampler_group(n), "track_loaded").unwrap();
            assert_eq!(loaded.get_bool(), n < 8, "slot {}", n + 1);
        }
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_pad_plays_its_sound_once() {
        let (reg, mut s, _) = samplers();
        press(&reg, &mut s, 0, true);
        assert!(run(&mut s, 4_800) > 0.3);
        assert!(playing(&reg, 0));
        press(&reg, &mut s, 0, false);
        run(&mut s, 48_000);
        assert!(!playing(&reg, 0));
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn hold_stops_on_release() {
        let (reg, mut s, _) = samplers();
        reg.get("[Sampler5]", "play_mode").unwrap().set(HOLD as f64);
        press(&reg, &mut s, 4, true);
        run(&mut s, 4_800);
        assert!(playing(&reg, 4));
        press(&reg, &mut s, 4, false);
        run(&mut s, FADE_FRAMES);
        assert!(!playing(&reg, 4));
        assert_eq!(run(&mut s, 100), 0.0, "faded out");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn on_off_stops_on_second_press() {
        let (reg, mut s, _) = samplers();
        reg.get("[Sampler5]", "play_mode").unwrap().set(ON_OFF as f64);
        press(&reg, &mut s, 4, true);
        press(&reg, &mut s, 4, false);
        run(&mut s, 4_800);
        assert!(playing(&reg, 4));
        press(&reg, &mut s, 4, true);
        run(&mut s, 10);
        assert!(!playing(&reg, 4));
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn loop_repeats_until_pressed_again() {
        let (reg, mut s, _) = samplers();
        reg.get("[Sampler1]", "play_mode").unwrap().set(LOOP as f64);
        press(&reg, &mut s, 0, true);
        press(&reg, &mut s, 0, false);
        // The kick is under half a second; three seconds later it still plays.
        run(&mut s, 3 * 48_000);
        assert!(playing(&reg, 0));
        press(&reg, &mut s, 0, true);
        run(&mut s, 10);
        assert!(!playing(&reg, 0));
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn stop_and_level() {
        let (reg, mut s, _) = samplers();
        press(&reg, &mut s, 4, true);
        let full = run(&mut s, 4_800);
        reg.get("[Sampler5]", "cue_gotoandstop").unwrap().set(1.0);
        s.update();
        run(&mut s, 10);
        assert!(!playing(&reg, 4));
        reg.get("[Sampler5]", "pregain").unwrap().set(0.5);
        press(&reg, &mut s, 4, false);
        press(&reg, &mut s, 4, true);
        let half = run(&mut s, 4_800);
        assert!((half / full - 0.5).abs() < 0.05, "{half} vs {full}");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn turning_the_level_while_playing_glides() {
        let (reg, mut s, mut input) = samplers();
        let tone = Audio::from_frames(48_000, vec![[0.5, 0.5]; 48_000]);
        assert!(input.send(0, Some(Arc::new(Sample::from_audio(&tone, RATE)))));
        s.update();
        press(&reg, &mut s, 0, true);
        assert!((s.next().0[0] - 0.5).abs() < 0.01, "starts at its level");
        run(&mut s, 100);
        reg.get("[Sampler1]", "pregain").unwrap().set(0.0);
        s.update();
        let frames: Vec<f32> = (0..2_000).map(|_| s.next().0[0]).collect();
        let step = frames.windows(2).fold(0f32, |m, w| m.max((w[1] - w[0]).abs()));
        assert!(step < 0.01, "no jump: {step}");
        assert!(frames[1_999].abs() < 1e-3, "down to silence");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn idle_pads_cost_nothing() {
        let (_, mut s, _) = samplers();
        s.update();
        assert!(!s.active);
        assert_eq!(s.next().0, [0.0; 2]);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn new_sample_replaces_a_slot() {
        let (reg, mut s, mut input) = samplers();
        let tone = Audio::from_frames(44_100, vec![[0.5, -0.5]; 44_100]);
        let sample = Sample::from_audio(&tone, RATE);
        assert!((sample.seconds() - 1.0).abs() < 0.01);
        assert!(input.send(9, Some(Arc::new(sample))));
        s.update();
        let g = sampler_group(9);
        assert!(reg.get(&g, "track_loaded").unwrap().get_bool());
        assert!((reg.get(&g, "duration").unwrap().get() - 1.0).abs() < 0.01);
        press(&reg, &mut s, 9, true);
        let v = s.next().0;
        assert!((v[0] - 0.5).abs() < 0.01 && (v[1] + 0.5).abs() < 0.01);
        assert!(input.send(9, None));
        s.update();
        assert!(!reg.get(&g, "track_loaded").unwrap().get_bool());
        press(&reg, &mut s, 9, false);
        press(&reg, &mut s, 9, true);
        run(&mut s, FADE_FRAMES + 1);
        assert!(!playing(&reg, 9));
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn long_files_are_refused() {
        let dir = std::env::temp_dir().join(format!("djsugar-sampler-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("long.wav");
        crate::decode::tests::write_wav(&path, 8_000, 1, &vec![0i16; 8_000 * 61]);
        let err = Sample::load(&path, RATE).err().unwrap();
        assert!(err.contains("longer than a minute"), "{err}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn cue_rate_reverse_and_position_play_as_a_deck_has_them() {
        let (reg, mut s, _) = samplers();
        let g = "[Sampler1]";
        // Cued, a pad is heard in the headphones as well as the main mix.
        reg.get(g, "pfl").unwrap().set(1.0);
        press(&reg, &mut s, 0, true);
        s.update();
        let (main, _, cue) = s.next();
        assert_eq!(main, cue);
        // Reversed, it starts from the end; the position follows.
        press(&reg, &mut s, 0, false);
        reg.get(g, "reverse").unwrap().set(1.0);
        reg.get(g, "cue_gotoandstop").unwrap().set(1.0);
        s.update();
        reg.get(g, "cue_gotoandstop").unwrap().set(0.0);
        reg.get(g, "play").unwrap().set(1.0);
        s.update();
        run(&mut s, 100);
        s.publish();
        let at = reg.get(g, "playposition").unwrap().get();
        assert!(at > 0.9 && at < 1.0, "{at}");
        // A position set is a seek; CUE held from stopped plays and stops on release.
        reg.get(g, "play").unwrap().set(0.0);
        reg.get(g, "reverse").unwrap().set(0.0);
        reg.get(g, "playposition").unwrap().set(0.5);
        s.update();
        reg.get(g, "cue_default").unwrap().set(1.0);
        s.update();
        assert!(playing(&reg, 0));
        reg.get(g, "cue_default").unwrap().set(0.0);
        s.update();
        s.publish();
        assert!(!playing(&reg, 0));
        assert!(reg.get(g, "track_samples").unwrap().get() > 0.0);
    }
}
