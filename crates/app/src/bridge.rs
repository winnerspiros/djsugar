//! The screen's commands, carried out by the full engine through its named
//! controls, the same `[Group] item` controls the reference skin drives.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use djsugar_control::ControlRegistry;
use djsugar_engine::{AudioEngine, AudioSetup, SampleSource, deck_group, eq_group, quick_effect_group, scan};
use djsugar_engine::{effect_group, effect_unit_group, ramp};
use sugar_engine::station::{Release, Scene, Set};
use sugar_engine::{Command, DECKS, DeckState, FxSet, LoopEdit, Telemetry};

/// Sampler slots the pads cycle through.
/// The sampler slots the decks' pads and loose sounds take turns on; the pad studio has the rest.
const SLOTS: usize = djsugar_engine::pad_seq::FIRST_SLOT;
const ALL_SLOTS: usize = djsugar_engine::sampler::NUM_SAMPLERS;

#[derive(Debug)]
struct Slot {
    name: String,
    ready: Arc<AtomicU64>,
}

/// Carries out one effect unit change through the engine's named controls.
fn fx(reg: &ControlRegistry, d: usize, set: FxSet) {
    let put = |group: &str, item: &str, v: f64| {
        if let Some(c) = reg.get(group, item) {
            c.set(v);
        }
    };
    match set {
        FxSet::Kind(slot, k) => put(&effect_group(d, slot), "loaded_effect", f64::from(k)),
        FxSet::On(slot, on) => put(&effect_group(d, slot), "enabled", f64::from(u8::from(on))),
        FxSet::Meta(slot, v) => put(&effect_group(d, slot), "meta", f64::from(v)),
        FxSet::Param(slot, k, v) => put(&effect_group(d, slot), &format!("parameter{}", k + 1), f64::from(v)),
        FxSet::Mix(v) => put(&effect_unit_group(d), "mix", f64::from(v)),
        FxSet::Beats(slot, v) => put(&effect_group(d, slot), "beats", f64::from(v)),
        FxSet::Route(deck, on) => {
            put(&effect_unit_group(d), &format!("group_{}_enable", deck_group(deck)), f64::from(u8::from(on)));
        }
        FxSet::Pad(kind, beats, on) => {
            let u = djsugar_engine::pad_fx_unit(d);
            let (unit, slot) = (effect_unit_group(u), effect_group(u, 0));
            if on {
                put(&slot, "loaded_effect", f64::from(kind));
                if beats > 0.0 {
                    // The beat switch spans 1/16 to 4 beats as powers of two.
                    put(&slot, "parameter1", f64::from((beats.log2() + 4.0) / 6.0).clamp(0.0, 1.0));
                }
                put(&unit, &format!("group_{}_enable", deck_group(d)), 1.0);
                put(&unit, "enabled", 1.0);
            }
            put(&slot, "enabled", f64::from(u8::from(on)));
        }
    }
}

/// The full engine's own FX station (`[FxStation]`), whose scenes are numbered otherwise than the app's.
fn station(reg: &ControlRegistry, set: Set) {
    let put = |item: &str, v: f64| {
        if let Some(c) = reg.get("[FxStation]", item) {
            c.set(v);
        }
    };
    match set {
        Set::Scene(s) => put("scene_type", f64::from(scene_number(s))),
        Set::On(on) => put("scene_on", f64::from(u8::from(on))),
        Set::Dial(v) => put("scene_dial", f64::from(v)),
        Set::Params(a, b) => {
            put("scene_param1", f64::from(a));
            put("scene_param2", f64::from(b));
        }
        Set::Isolate(v) => {
            for (k, v) in ["isolate_low", "isolate_mid", "isolate_high"].into_iter().zip(v) {
                put(k, f64::from(v));
            }
        }
        Set::Bpm(b) => {
            put("bpm_auto", 0.0);
            put("bpm", b);
        }
        Set::Release(r) => {
            put(
                "release_type",
                f64::from(match r {
                    Release::Brake => 0u8,
                    Release::Echo => 1,
                    Release::BackSpin => 2,
                }),
            );
            put("release", 1.0);
        }
    }
}

/// Where the engine's FX station has a scene of the app's, matched by name.
fn scene_number(s: Scene) -> u8 {
    match s {
        Scene::Echo => 1,
        Scene::Noise => 2,
        Scene::SpiralUp => 3,
        Scene::ReverbUp => 4,
        Scene::HpfEcho => 5,
        Scene::LpfEcho => 6,
        Scene::CrushEcho => 7,
        Scene::SpiralDown => 8,
        Scene::ReverbDown => 9,
        Scene::Flanger => 10,
        Scene::Phaser => 11,
        Scene::Filter => 12,
        Scene::Roll => 13,
        Scene::Gater => 14,
        Scene::Pitch => 15,
        Scene::Drive => 16,
    }
}

/// A deck's echo send, on the deck's own pad unit: an echo of `beats`, its send at `amount`, off at 0.
fn echo(reg: &ControlRegistry, d: usize, amount: f32, beats: f64) {
    const ECHO: u8 = 1;
    // A negative amount switches it on with the send left to a lane.
    fx(reg, d, FxSet::Pad(ECHO, beats as f32, amount != 0.0));
    if amount > 0.0 {
        fx(reg, djsugar_engine::pad_fx_unit(d), FxSet::Param(0, 3, amount.clamp(0.0, 1.0)));
    }
}

/// A control read on every frame, found by name once and kept.
#[derive(Debug)]
struct Seen {
    group: String,
    item: String,
    found: std::sync::OnceLock<djsugar_control::ControlHandle>,
}

impl Seen {
    fn new(group: &str, item: impl Into<String>) -> Self {
        Self { group: group.to_owned(), item: item.into(), found: std::sync::OnceLock::new() }
    }

    /// The control's value, or zero while the engine has no such control.
    fn get(&self, reg: &ControlRegistry) -> f64 {
        if let Some(c) = self.found.get() {
            return c.get();
        }
        reg.get(&self.group, &self.item).map_or(0.0, |c| self.found.get_or_init(|| c).get())
    }

    fn on(&self, reg: &ControlRegistry) -> bool {
        self.get(reg) != 0.0
    }
}

/// One deck's controls that the screen follows frame by frame.
#[derive(Debug)]
struct DeckSeen {
    play: Seen,
    position: Seen,
    duration: Seen,
    peak: Seen,
    sync_lock: Seen,
    sync_leader: Seen,
    stems: Seen,
    scratch: Seen,
    loads: Seen,
    volume: Seen,
    pregain: Seen,
    eq: [Seen; 3],
    kills: [Seen; 3],
    filter: Seen,
    rate: Seen,
    rate_range: Seen,
    key_lock: Seen,
    pfl: Seen,
    quantize: Seen,
    slip: Seen,
    reverse: Seen,
    pitch: Seen,
    /// Each hot cue's switch and place.
    cues: [(Seen, Seen); 8],
    looping: Seen,
    loop_start: Seen,
    loop_end: Seen,
    /// The Pad FX pads a controller plays.
    pad_fx: [Seen; 16],
    /// Each stem's level, which a controller can turn.
    stem_levels: [Seen; 4],
}

impl DeckSeen {
    fn new(d: usize) -> Self {
        let (g, eq) = (deck_group(d), eq_group(d));
        let deck = |item: &str| Seen::new(&g, item);
        Self {
            play: deck("play"),
            position: deck("playposition"),
            duration: deck("duration"),
            peak: deck("VuMeter"),
            sync_lock: deck("sync_enabled"),
            sync_leader: deck("sync_leader"),
            stems: deck("stem_count"),
            scratch: deck("scratch2_enable"),
            loads: deck("loads"),
            volume: deck("volume"),
            pregain: deck("pregain"),
            eq: std::array::from_fn(|i| Seen::new(&eq, format!("parameter{}", i + 1))),
            kills: std::array::from_fn(|i| Seen::new(&eq, format!("button_parameter{}", i + 1))),
            filter: Seen::new(&quick_effect_group(d), "super1"),
            rate: deck("rate"),
            rate_range: deck("rateRange"),
            key_lock: deck("keylock"),
            pfl: deck("pfl"),
            quantize: deck("quantize"),
            slip: deck("slip_enabled"),
            reverse: deck("reverse"),
            pitch: deck("pitch"),
            cues: std::array::from_fn(|p| {
                let n = p + 1;
                (Seen::new(&g, format!("hotcue_{n}_enabled")), Seen::new(&g, format!("hotcue_{n}_position")))
            }),
            looping: deck("loop_enabled"),
            pad_fx: std::array::from_fn(|k| Seen::new(&format!("[PadFx_Channel{}]", d + 1), format!("pad{}", k + 1))),
            loop_start: deck("loop_start_position"),
            loop_end: deck("loop_end_position"),
            stem_levels: std::array::from_fn(|k| Seen::new(&djsugar_engine::stem_group(d, k), "volume")),
        }
    }
}

pub struct Bridge {
    engine: AudioEngine,
    reg: Arc<ControlRegistry>,
    seen: [DeckSeen; DECKS],
    /// The crossfader, then the main meter's left and right.
    main_seen: [Seen; 3],
    /// `[BeatFx]`'s effect, load and beats, then the length of the Beat FX unit's effect.
    beat_fx: [Seen; 4],
    /// `[Samplers],show_samplers`, then each deck's waveform_zoom_up and _down.
    view: Vec<Seen>,
    /// Frames per second of the track on each deck, to turn the screen's
    /// frame positions into the engine's fractions.
    rate: [f64; DECKS],
    slots: Vec<Slot>,
    next: usize,
    /// A track asked for on a deck that the engine has not yet taken up: the engine's count of its loads when
    /// it was asked, when that was, and whether the deck is to play once it is there.
    coming: [Option<(f64, std::time::Instant, bool)>; DECKS],
    /// Where a deck whose track is coming goes on from once the engine has it, in frames; else its start.
    resume: [Option<f64>; DECKS],
    /// The title and artist the next load is named by where its file's tags say nothing.
    named: Option<(String, String)>,
    pub last: Telemetry,
    /// The sample rate and buffer asked for, the outputs, the microphone, and vinyl control's inputs: all the
    /// engine is set to, so changing one keeps the rest.
    audio: std::cell::RefCell<Audio>,
}

#[derive(Default)]
struct Audio {
    base: AudioSetup,
    mic: Option<String>,
    vinyl: Vec<djsugar_engine::InputRoute>,
}

impl Audio {
    fn inputs(&self) -> Vec<djsugar_engine::InputRoute> {
        use djsugar_engine::{InputRole, InputRoute};
        let mic = self.mic.iter().map(|d| InputRoute {
            role: InputRole::Microphone,
            device: d.clone(),
            channel: 0,
            mono: true,
        });
        mic.chain(self.vinyl.iter().cloned()).collect()
    }
}

impl std::fmt::Debug for Bridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bridge").field("last", &self.last).finish_non_exhaustive()
    }
}

/// The X-Pad's first bank: the app's own kick, snare, clap and hi-hat, written
/// once to a folder the engine can read.
fn xpad_kit(read: crate::state::Reader) -> [Option<PathBuf>; 4] {
    let dir = std::env::temp_dir().join("djsugar-samples");
    djsugar_engine::fxstation::instruments::FACTORY_FILES.map(|name| {
        let path = dir.join(name);
        if path.is_file() {
            return Some(path);
        }
        let bytes = read(name)?;
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&path, bytes).ok()?;
        Some(path)
    })
}

/// One deck's mixer controls as the engine has them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MixerDeck {
    pub volume: f64,
    pub pregain: f64,
    /// Low, mid and high, as gains.
    pub eq: [f64; 3],
    pub kills: [bool; 3],
    /// 0 to 1, the middle off.
    pub filter: f64,
    /// The speed change, as a fraction of normal speed.
    pub rate: f64,
    pub key_lock: bool,
    pub pfl: bool,
    pub quantize: bool,
    pub slip: bool,
    pub reverse: bool,
    /// Key shift in semitones.
    pub pitch: f64,
    /// The hot cues' places in seconds.
    pub cues: [Option<f64>; 8],
    /// The loop's ends in frames, while it plays.
    pub looping: Option<(f64, f64)>,
    /// Counts the tracks loaded: hot cues change with a new one, not by a controller.
    pub loads: f64,
    /// The Pad FX pad a controller holds down, from 0.
    pub pad_fx: Option<u8>,
    /// Each stem's level as the engine has it.
    pub stem_levels: [f64; 4],
}

/// The mixer as the engine has it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Mixer {
    /// The Beat FX a controller picked: `[BeatFx]`'s effect and beats, and whether its load is pressed.
    pub beat_fx: (f64, f64, bool),
    /// The length in beats of the effect in the Beat FX unit, 0 when it has none.
    pub beat_len: f64,
    /// The sampler panel shown, and whether any deck's zoom in or zoom out is pressed.
    pub show_samplers: bool,
    pub zoom: [bool; 2],
    pub decks: [MixerDeck; DECKS],
    pub crossfader: f64,
}

impl Bridge {
    pub fn start(read: crate::state::Reader) -> Self {
        let reg = ControlRegistry::new();
        let s = crate::settings::Settings::load();
        let pick = |o, v: &[Option<u32>]| v[usize::from(s.get(o)).min(v.len() - 1)];
        use crate::settings::{BUFFERS, Opt, RATES};
        let mut setup = AudioSetup {
            sample_rate: pick(Opt::SampleRate, &RATES),
            buffer_frames: pick(Opt::Buffer, &BUFFERS),
            ..AudioSetup::default()
        };
        let outs = crate::settings::outputs();
        setup.routes = outs
            .iter()
            .map(|o| djsugar_engine::Route { role: o.role, device: o.device.clone(), pair: o.pair })
            .collect();
        for (i, o) in outs.iter().enumerate() {
            djsugar_engine::set_route_delay(i, o.hold);
        }
        setup.clock = crate::settings::clock_output();
        let audio = Audio { base: setup.clone(), mic: crate::settings::mic_device(), vinyl: Vec::new() };
        setup.inputs = audio.inputs();
        djsugar_engine::set_phone_effects(!s.on(Opt::LowLatency));
        djsugar_engine::set_driver(usize::from(s.get(Opt::Driver)));
        djsugar_engine::set_air(s.on(Opt::Air));
        djsugar_engine::set_vinyl_sound(s.on(Opt::VinylSound));
        djsugar_engine::set_deck_eq(usize::from(s.get(Opt::DeckEq)));
        let engine = AudioEngine::start(reg.clone(), &setup);
        // The app levels each song itself (Command::Gain); the engine's own ReplayGain on top took 3 to 9 dB more off.
        if let Some(c) = reg.get("[ReplayGain]", "ReplayGainEnabled") {
            c.set(0.0);
        }
        engine.xpad_factory(xpad_kit(read));
        let slots = (0..ALL_SLOTS).map(|_| Slot { name: String::new(), ready: Arc::default() }).collect();
        Self {
            engine,
            reg,
            seen: std::array::from_fn(DeckSeen::new),
            main_seen: ["crossfader", "VuMeterL", "VuMeterR"].map(|item| Seen::new("[Master]", item)),
            beat_fx: [
                Seen::new("[BeatFx]", "effect"),
                Seen::new("[BeatFx]", "load"),
                Seen::new("[BeatFx]", "beats"),
                Seen::new(&effect_group(djsugar_engine::BEAT_FX_UNIT, 0), "beats"),
            ],
            view: std::iter::once(Seen::new("[Samplers]", "show_samplers"))
                .chain(
                    (0..DECKS)
                        .flat_map(|d| ["waveform_zoom_up", "waveform_zoom_down"].map(|k| Seen::new(&deck_group(d), k))),
                )
                .collect(),
            rate: [44_100.0; DECKS],
            slots,
            next: 0,
            coming: [None; DECKS],
            resume: [None; DECKS],
            named: None,
            last: Telemetry::default(),
            audio: audio.into(),
        }
    }

    /// Plays from `outs` now, each held back as it says.
    pub fn set_outputs(&self, outs: &[crate::settings::Out]) {
        let mut a = self.audio.borrow_mut();
        a.base.routes = outs
            .iter()
            .map(|o| djsugar_engine::Route { role: o.role, device: o.device.clone(), pair: o.pair })
            .collect();
        for (i, o) in outs.iter().enumerate() {
            djsugar_engine::set_route_delay(i, o.hold);
        }
        a.base.clock = crate::settings::clock_output();
        let setup = AudioSetup { inputs: a.inputs(), ..a.base.clone() };
        self.engine.set_outputs(&setup);
    }

    /// Opens the outputs anew through the driver and buffer the settings `s` say now.
    pub fn reopen(&self, s: &crate::settings::Settings, outs: &[crate::settings::Out]) {
        use crate::settings::{BUFFERS, Opt};
        djsugar_engine::set_phone_effects(!s.on(Opt::LowLatency));
        djsugar_engine::set_driver(usize::from(s.get(Opt::Driver)));
        let frames = BUFFERS.get(usize::from(s.get(Opt::Buffer))).copied().flatten();
        self.audio.borrow_mut().base.buffer_frames = frames;
        self.set_outputs(outs);
    }

    /// Listens to the microphone on device `mic` (empty the system's), or not at all.
    pub fn set_mic(&self, mic: Option<String>) {
        let mut a = self.audio.borrow_mut();
        a.mic = mic;
        self.engine.set_inputs(&AudioSetup { inputs: a.inputs(), ..AudioSetup::default() });
    }

    /// Whether the microphone is listened to.
    pub fn mic_on(&self) -> bool {
        self.audio.borrow().mic.is_some()
    }

    /// Times the first `n` outputs at once through the microphone.
    pub fn calibrate(&self, n: usize) {
        let mask = if n >= 16 { 0xffff } else { (1u32 << n) - 1 };
        djsugar_engine::calibrate(&self.reg, mask, djsugar_engine::InputRole::Microphone.index());
    }

    /// Each route's state, in the setup's order.
    pub fn route_status(&self) -> Vec<String> {
        self.engine.route_status()
    }

    /// Vinyl control (DVS): timecode records or CDs played into the sound card drive decks A and B. Each deck reads
    /// a stereo pair of the system's input: A the first pair and B the second, or the other way with `swap`. The
    /// inputs stay out of the music; only their timecode is read.
    pub fn vinyl(&self, on: bool, format: usize, relative: bool, swap: bool) {
        use djsugar_engine::{InputRole, InputRoute};
        const ROLES: [InputRole; 2] = [InputRole::Auxiliary7, InputRole::Auxiliary8];
        let vinyl = if on {
            let pair = |deck: usize| u16::from((deck == 1) != swap) * 2;
            (0..2)
                .map(|d| InputRoute { role: ROLES[d], device: String::new(), channel: pair(d), mono: false })
                .collect()
        } else {
            Vec::new()
        };
        let inputs = {
            let mut a = self.audio.borrow_mut();
            a.vinyl = vinyl;
            a.inputs()
        };
        self.engine.set_inputs(&AudioSetup { inputs, ..AudioSetup::default() });
        for (d, role) in ROLES.iter().enumerate() {
            let g = deck_group(d);
            self.set(&g, "vinylcontrol_enabled", f64::from(u8::from(on)));
            self.set(&g, "vinylcontrol_input", if on { (role.index() + 1) as f64 } else { 0.0 });
            self.set(&g, "vinylcontrol_format", format as f64);
            self.set(&g, "vinylcontrol_mode", f64::from(u8::from(relative)));
        }
    }

    /// How each deck's timecode input stands: what it reads, or what is wrong.
    pub fn vinyl_status(&self) -> [String; 2] {
        use djsugar_engine::InputRole;
        let all = self.engine.input_status();
        let of = |r: InputRole| all.get(r.index()).cloned().unwrap_or_default();
        [of(InputRole::Auxiliary7), of(InputRole::Auxiliary8)]
    }

    /// The controls a controller mapping drives, and the library's own.
    /// Plays Create's studio in the main mix beside the decks, or takes it out.
    pub fn set_voice(&self, voice: Option<Box<dyn djsugar_engine::Voice>>) {
        self.engine.set_voice(voice);
    }

    /// All that the main mix plays, to record; whoever takes it keeps it.
    pub fn master_feed(&self) -> Option<djsugar_engine::MasterFeed> {
        self.engine.take_master_feed()
    }

    /// The MIDI clock coming in while the decks are set to follow it.
    pub fn clock_in(&self) -> Option<djsugar_engine::clock_in::Reading> {
        let source = self.reg.get(djsugar_engine::midi_clock::LEADER_GROUP, "sync_leader_source");
        let follow = djsugar_engine::midi_clock::LeaderSource::from_value(source.map_or(0.0, |c| c.get()));
        self.engine.clock_in().filter(|_| follow == djsugar_engine::midi_clock::LeaderSource::Clock)
    }

    /// Each output the clock goes to, and whether it is open and sent to.
    pub fn clock_outputs(&self) -> Vec<djsugar_engine::midi_clock::OutputStatus> {
        self.engine.midi_clock().status()
    }

    /// Has the clock go out and come in as `y` says.
    pub fn set_midi_sync(&self, y: &crate::create::sync::Sync) {
        use djsugar_engine::midi_clock::{GROUP, LEADER_GROUP};
        let clock = self.engine.midi_clock();
        clock.set_outputs(y.outs.clone());
        clock.set_input(y.follow.clone());
        let on = |v: bool| f64::from(u8::from(v));
        self.set(GROUP, "enabled", on(!y.outs.is_empty()));
        self.set(GROUP, "timecode", on(y.timecode));
        self.set(GROUP, "keep_running", on(y.keeps_on));
        self.set(GROUP, "mmc", on(y.mmc));
        // Following the clock is one of three; the others are left to what set them.
        let leader = self.get(LEADER_GROUP, "sync_leader_source");
        if y.follow.is_some() {
            self.set(LEADER_GROUP, "sync_leader_source", 2.0);
        } else if leader == 2.0 {
            self.set(LEADER_GROUP, "sync_leader_source", 0.0);
        }
    }

    pub fn desk(&self) -> crate::controllers::Desk {
        self.set_midi_sync(&crate::create::sync::Sync::load());
        crate::controllers::Desk::start(&self.reg, DECKS)
    }

    /// Deck `d`'s effect unit as the engine holds it: each slot's effect, on, knob; then the mix.
    pub fn fx(&self, d: usize) -> crate::state::FxUnit {
        let slots = std::array::from_fn(|s| {
            let g = effect_group(d, s);
            (self.get(&g, "loaded_effect") as u8, self.get(&g, "enabled") != 0.0, self.get(&g, "meta") as f32)
        });
        (slots, self.get(&effect_unit_group(d), "mix") as f32)
    }

    /// The parameters of a slot's effect as the engine holds them, each 0 to 1.
    pub fn fx_params(&self, d: usize, slot: usize) -> crate::state::FxParams {
        let g = effect_group(d, slot);
        std::array::from_fn(|k| self.get(&g, &format!("parameter{}", k + 1)) as f32)
    }

    pub fn status(&self) -> String {
        self.engine.status()
    }

    /// The engine's messages since the last call. Asking also reopens an audio output that was refused or went
    /// away, once it can be had: unasked, a phone that refused the output at start stayed silent.
    pub fn alerts(&self) -> Vec<String> {
        self.engine.take_alerts()
    }

    /// Lets the sound's device go while nothing is to be heard, or takes it again.
    pub fn rest(&self, on: bool) {
        self.engine.rest(on);
    }

    /// Dropouts since the start and the slowest callback lately, in percent of its buffer's time.
    pub fn audio_health(&self) -> (u32, u32) {
        (self.get("[App]", "audio_latency_overload_count") as u32, self.get("[App]", "audio_latency_usage") as u32)
    }

    /// Audio callbacks so far, the microseconds of sound they made and the microseconds they took.
    /// The core the audio last ran on, from 0.
    pub fn audio_core(&self) -> Option<usize> {
        (self.get("[App]", "audio_core") as usize).checked_sub(1)
    }

    pub fn audio_work(&self) -> [f64; 3] {
        ["audio_calls", "audio_made_us", "audio_busy_us"].map(|c| self.get("[App]", c))
    }

    /// The slowest audio callback since the last ask, in microseconds, and the core it ran on (from 0); starts
    /// the next span afresh.
    pub fn take_slowest(&self) -> (f64, Option<usize>) {
        let us = self.get("[App]", "audio_slowest_us");
        let core = (self.get("[App]", "audio_slowest_core") as usize).checked_sub(1);
        self.set("[App]", "audio_slowest_us", 0.0);
        (us, core)
    }

    /// The decks playing keylocked, one up, with their tempo changes in percent.
    pub fn keylocked(&self) -> Vec<(usize, f64)> {
        (1..=4)
            .filter_map(|d| {
                let ch = format!("[Channel{d}]");
                let on = self.get(&ch, "play") > 0.0 && self.get(&ch, "keylock") > 0.0;
                on.then(|| (d, self.get(&ch, "rate") * self.get(&ch, "rateRange") * self.get(&ch, "rate_dir") * 100.0))
            })
            .collect()
    }

    /// Callbacks too slow and late so far (near misses where the system counts its own), and the dropouts it told.
    pub fn dropout_causes(&self) -> [u32; 3] {
        ["audio_dropouts_slow", "audio_dropouts_late", "audio_dropouts_device"].map(|c| self.get("[App]", c) as u32)
    }

    pub fn rate(&self) -> u32 {
        self.engine.sample_rate() as u32
    }

    /// The sound deck `d` holds, its stems with it once they are made.
    pub fn deck_audio(&self, d: usize) -> Option<Arc<djsugar_engine::Audio>> {
        self.engine.loaded_tracks().read().ok()?.get(d)?.as_ref()?.audio.clone()
    }

    /// A sampler slot Flow may play on now: one of the deck sampler's that holds nothing, or Flow's own sound,
    /// never the pad studio's; the last first, away from where the next sample by hand goes.
    pub fn free_slot(&self) -> Option<usize> {
        (0..SLOTS).rev().filter(|&n| n != self.next).find(|&n| {
            let s = &self.slots[n];
            let empty = s.name.is_empty() && self.get(&djsugar_engine::sampler::sampler_group(n), "track_loaded") < 0.5;
            empty || s.name.starts_with("flow:")
        })
    }

    /// Puts a sound on sampler slot `slot` without playing it, as the pad studio's pads hold theirs.
    pub fn hold_sample(&mut self, slot: usize, name: &str, path: PathBuf) {
        let Some(s) = self.slots.get_mut(slot) else { return };
        if s.name == name {
            return;
        }
        s.name = name.to_owned();
        s.ready.fetch_add(1, Ordering::AcqRel);
        self.set(&djsugar_engine::sampler::sampler_group(slot), "pregain", 0.9);
        self.engine.set_sample(slot, SampleSource::File(path), |_| {});
    }

    /// Puts Flow's own copy of built-in sound `n` on slot `slot`, held as `hold_sample` holds a file.
    pub fn hold_builtin(&mut self, slot: usize, n: usize) {
        let Some(s) = self.slots.get_mut(slot) else { return };
        let name = format!("flow:{}", djsugar_engine::sampler::SAMPLE_NAMES.get(n).copied().unwrap_or("sound"));
        if s.name == name {
            return;
        }
        s.name = name;
        s.ready.fetch_add(1, Ordering::AcqRel);
        self.set(&djsugar_engine::sampler::sampler_group(slot), "pregain", 0.9);
        self.engine.set_sample(slot, SampleSource::Builtin(n), |_| {});
    }

    /// Sets the strength (drive) and volume of the decks' sampler slots holding sound `name`; Flow's and the pad
    /// studio's slots are left alone.
    pub fn sound_set(&self, name: &str, drive: f32, volume: f32) {
        for (n, s) in self.slots[..SLOTS].iter().enumerate() {
            if s.name == name {
                let g = djsugar_engine::sampler::sampler_group(n);
                self.set(&g, "drive", f64::from(drive));
                self.set(&g, "volume", f64::from(volume));
            }
        }
    }

    /// Sets any of the engine's controls, for the small windows that have no command of their own.
    pub fn put(&self, group: &str, item: &str, v: f64) {
        self.set(group, item, v);
    }

    /// Whether deck `d` plays now, by the engine's own word: the telemetry the screen reads comes a moment later.
    pub fn playing(&self, d: usize) -> bool {
        self.get(&deck_group(d), "play") > 0.5
    }

    /// Reads any of the engine's controls.
    pub fn value(&self, group: &str, item: &str) -> f64 {
        self.get(group, item)
    }

    fn set(&self, group: &str, item: &str, v: f64) {
        if let Some(c) = self.reg.get(group, item) {
            c.set(v);
        }
    }

    fn get(&self, group: &str, item: &str) -> f64 {
        self.reg.get(group, item).map_or(0.0, |c| c.get())
    }

    fn deck(&self, d: usize, item: &str, v: f64) {
        self.set(&deck_group(d), item, v);
    }

    /// Loads the file on a deck with its sound as already decoded, which the engine plays and analyses.
    /// Loads on deck `d`, named `title` by `artist` where the file says no better: a file still coming from TIDAL
    /// has no tags yet, and was named by its file (\"tidal587085908\").
    pub fn load(&mut self, d: usize, path: &Path, audio: Arc<djsugar_engine::Audio>, title: &str, artist: &str) {
        self.named = Some((title.to_owned(), artist.to_owned()));
        self.load_on(d, path, audio, false);
    }

    /// Loads on deck `d`; with `same_song`, the whole file of the song it plays, which no protection holds back.
    fn load_on(&mut self, d: usize, path: &Path, audio: Arc<djsugar_engine::Audio>, same_song: bool) -> bool {
        self.rate[d] = f64::from(audio.sample_rate.max(1));
        // The song's own rate against the output's: opus is 48 kHz end to end only where the output runs at 48 kHz.
        let out = self.rate();
        crate::log::note(&format!(
            "deck {}: the song at {} Hz, the output at {out} Hz{}",
            d + 1,
            audio.sample_rate,
            if out == audio.sample_rate { ", played as it is" } else { ", resampled on the deck" }
        ));
        let mut track = scan::read_track(d, path);
        if let Some((title, artist)) = self.named.take() {
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if !title.is_empty() && (track.title.is_empty() || track.title == stem) {
                track.title = title;
            }
            if !artist.is_empty() && track.artist.is_empty() {
                track.artist = artist;
            }
        }
        track.audio = Some(audio);
        track.info.preview = crate::prepare::mix::export::is_preview(path);
        let loads = self.get(&deck_group(d), "loads");
        // The engine opens the file on a thread of its own and stops the deck as it takes the track up: a
        // start asked for before then would play the last track a moment and be lost.
        self.resume[d] = None;
        let loaded = self.engine.load_track(d, Arc::new(track), same_song);
        if loaded {
            self.coming[d] = Some((loads, std::time::Instant::now(), false));
        }
        loaded
    }

    /// Whether deck `d` still waits for the track last asked for; one that never comes is given up.
    fn awaited(&mut self, d: usize) -> bool {
        const GIVEN_UP: std::time::Duration = std::time::Duration::from_secs(30);
        let Some((loads, since, play)) = self.coming[d] else { return false };
        if self.seen[d].loads.get(&self.reg) == loads && since.elapsed() < GIVEN_UP {
            return true;
        }
        self.coming[d] = None;
        let at = self.resume[d].take();
        if since.elapsed() >= GIVEN_UP {
            return false;
        }
        if let Some(frames) = at {
            self.seek_to(d, frames);
        }
        if play {
            self.deck(d, "play", 1.0);
        }
        false
    }

    /// As [`Self::load`], then on at frame `at`, playing if `play`: for a track whose file is swapped for a whole
    /// one while it plays.
    pub fn load_at(&mut self, d: usize, path: &Path, audio: Arc<djsugar_engine::Audio>, at: f64, play: bool) {
        let secs = audio.duration();
        if !self.load_on(d, path, audio, true) {
            return;
        }
        crate::log::note(&format!(
            "deck {}: the whole song ({:.0} s) takes the place of the part read while it came, at {:.1} s{}",
            d + 1,
            secs,
            at / self.rate[d],
            if play { ", playing on" } else { "" }
        ));
        if let Some(c) = &mut self.coming[d] {
            c.2 = play;
            self.resume[d] = Some(at);
        }
    }

    fn seek_to(&mut self, d: usize, frames: f64) {
        let length = self.get(&deck_group(d), "duration") * self.rate[d];
        if length > 0.0 {
            self.deck(d, "playposition", (frames / length).clamp(0.0, 1.0));
        }
    }

    /// Plays a sample file on the slot given (a pad's own, so its light follows only its sound), or else the one
    /// holding it or the next in turn, loading it first when the slot holds something else.
    pub fn sample(&mut self, name: &str, path: PathBuf, gain: f32, slot: Option<usize>, (beats, delay): (f64, f64)) {
        let at = slot.filter(|&s| s < ALL_SLOTS).unwrap_or_else(|| {
            self.slots[..SLOTS].iter().position(|s| s.name == name).unwrap_or_else(|| {
                let at = self.next;
                self.next = (self.next + 1) % SLOTS;
                at
            })
        });
        let group = djsugar_engine::sampler::sampler_group(at);
        self.set(&group, "pregain", f64::from(gain));
        // The engine counts the wait out in frames: a beat step lands on the next such step of the beat heard,
        // then the free time after it, so a delayed sound starts on the sample.
        self.set(&group, "start_beats", beats.max(0.0));
        self.set(&group, "start_delay", delay.max(0.0));
        let slot = &mut self.slots[at];
        let generation = slot.ready.fetch_add(1, Ordering::AcqRel) + 1;
        if slot.name == name {
            // A press and its release, so the next press is a new one and the sample starts over each time.
            self.set(&group, "cue_gotoandplay", 1.0);
            self.set(&group, "cue_gotoandplay", 0.0);
            return;
        }
        slot.name = name.to_owned();
        let (reg, ready) = (self.reg.clone(), slot.ready.clone());
        self.engine.set_sample(at, SampleSource::File(path), move |r| {
            if r.is_ok()
                && ready.load(Ordering::Acquire) == generation
                && let Some(c) = reg.get(&group, "cue_gotoandplay")
            {
                c.set(1.0);
                c.set(0.0);
            }
        });
    }

    /// Makes the next play of the sound `name` read its file again, as after the file was edited.
    pub fn forget(&mut self, name: &str) {
        for slot in self.slots.iter_mut().filter(|s| s.name == name) {
            slot.name.clear();
        }
    }

    /// Plays a scratch on deck `d`, read by the engine sample by sample on the deck's beat grid.
    pub fn scratch_gesture(&self, d: usize, gesture: djsugar_engine::scratch::ScratchGesture) {
        self.engine.scratch(d, gesture);
    }

    pub fn send(&mut self, c: Command) -> bool {
        match c {
            Command::Load(..) => {}
            Command::Station(set) => station(&self.reg, set),
            Command::Echo(d, amount, frames) => {
                let (bpm, rate) = (self.get(&deck_group(d), "bpm"), self.engine.sample_rate());
                let beats = if bpm > 0.0 && rate > 0.0 { frames * bpm / (60.0 * rate) } else { 0.5 };
                echo(&self.reg, d, amount, beats);
            }
            Command::Unload(d) => {
                self.deck(d, "eject", 1.0);
                self.engine.ejecting();
            }
            Command::Play(d, on) if self.awaited(d) => {
                if let Some(c) = &mut self.coming[d] {
                    c.2 = on;
                }
            }
            Command::Play(d, on) => self.deck(d, "play", f64::from(u8::from(on))),
            Command::Seek(d, frames) => self.seek_to(d, frames),
            Command::StartWith(d, with, lead_at, at) => {
                // The seconds first, the deck last: the engine reads them once it sees the deck.
                let (r, lr) =
                    (self.rate[d].max(1.0), self.rate.get(with).map_or(self.rate[d].max(1.0), |r| r.max(1.0)));
                self.deck(d, "start_at", at / r);
                self.deck(d, "start_with_at", lead_at / lr);
                self.deck(d, "start_with", (with + 1) as f64);
            }
            Command::Rate(d, r) => {
                let range = self.get(&deck_group(d), "rateRange").max(0.01);
                self.deck(d, "rate", (r / range).clamp(-1.0, 1.0));
            }
            Command::RateRange(range) => {
                // Each deck keeps its speed: the fader moves to where it now reads it.
                for d in 0..DECKS {
                    let g = deck_group(d);
                    let speed = self.get(&g, "rate") * self.get(&g, "rateRange");
                    self.set(&g, "rateRange", range);
                    self.set(&g, "rate", (speed / range).clamp(-1.0, 1.0));
                }
            }
            Command::Nudge(d, n) => {
                self.deck(d, "rate_temp_up", f64::from(u8::from(n > 0.0)));
                self.deck(d, "rate_temp_down", f64::from(u8::from(n < 0.0)));
            }
            Command::KeyLock(d, on) => self.deck(d, "keylock", f64::from(u8::from(on))),
            Command::Pfl(d, on) => self.deck(d, "pfl", f64::from(u8::from(on))),
            Command::Quantize(d, on) => self.deck(d, "quantize", f64::from(u8::from(on))),
            Command::BeatSync(d) => self.deck(d, "beatsync", 1.0),
            Command::SyncLock(d, on) => self.deck(d, "sync_enabled", f64::from(u8::from(on))),
            Command::SyncLeader(d, on) => self.deck(d, "sync_leader", if on { 2.0 } else { 0.0 }),
            Command::Loop(d, l) => {
                let g = deck_group(d);
                match l {
                    // A press is a tap and letting go turns the loop off outright. The positions are in seconds, as
                    // the engine keeps them: in samples they were never taken, and the reloop jumped past the end.
                    Some((a, b)) => {
                        let r = self.rate[d].max(1.0);
                        self.set(&g, "loop_start_position", a / r);
                        self.set(&g, "loop_end_position", b / r);
                        if self.get(&g, "loop_enabled") == 0.0 {
                            self.set(&g, "reloop_toggle", 1.0);
                            self.set(&g, "reloop_toggle", 0.0);
                        }
                    }
                    None => self.set(&g, "loop_enabled", 0.0),
                }
            }
            Command::Brake(d, secs) => self.deck(d, "brake", ramp::brake_factor(f64::from(secs))),
            Command::Spin(d, secs) => {
                self.deck(d, "spinback_rate", ramp::SPINBACK_RATE);
                self.deck(d, "spinback", ramp::spinback_factor(f64::from(secs)));
            }
            Command::SoftStart(d, secs) => self.deck(d, "softstart", ramp::softstart_factor(f64::from(secs))),
            Command::BeatJump(d, beats) => self.deck(d, "beatjump", beats),
            Command::LoopEdit(d, LoopEdit::Move(beats)) => self.deck(d, "loop_move", beats),
            Command::LoopEdit(d, edit) => {
                let key = match edit {
                    LoopEdit::Halve => "loop_halve",
                    LoopEdit::Double => "loop_double",
                    _ => "reloop_toggle",
                };
                self.deck(d, key, 1.0);
                self.deck(d, key, 0.0);
            }
            Command::LoopRoll(d, beats) => {
                if let Some(b) = beats {
                    self.deck(d, "beatloop_size", b);
                }
                self.deck(d, "beatlooproll_activate", f64::from(u8::from(beats.is_some())));
            }
            Command::HotCue(d, n, set) => {
                let key = format!("hotcue_{}_{}", n + 1, if set { "set" } else { "goto" });
                self.deck(d, &key, 1.0);
                self.deck(d, &key, 0.0);
            }
            Command::Reverse(d, on) => self.deck(d, "reverse", f64::from(u8::from(on))),
            Command::Slip(d, on) => self.deck(d, "slip_enabled", f64::from(u8::from(on))),
            Command::Scratch(d, speed) => {
                self.deck(d, "scratch2", speed.unwrap_or(0.0));
                self.deck(d, "scratch2_enable", f64::from(u8::from(speed.is_some())));
            }
            Command::Pausing(how) => {
                for d in 0..DECKS {
                    self.deck(d, "vinyl_stop", f64::from(u8::from(how == sugar_engine::Stop::Vinyl)));
                    self.deck(d, "fade_stop", f64::from(u8::from(how == sugar_engine::Stop::Fade)));
                }
            }
            Command::Stem(d, stem, on) => {
                self.set(&djsugar_engine::stem_group(d, stem), "mute", f64::from(u8::from(!on)));
            }
            Command::StemFx(d, stem, on) => {
                self.set(&djsugar_engine::stem_fx_group(d, stem), "enabled", f64::from(u8::from(on)));
            }
            Command::StemLevel(d, stem, v) => self.set(&djsugar_engine::stem_group(d, stem), "volume", f64::from(v)),
            Command::Key(d, st) => self.deck(d, "pitch", f64::from(st)),
            Command::Gain(d, g) => self.deck(d, "pregain", f64::from(g)),
            Command::Volume(d, v) => self.deck(d, "volume", f64::from(v)),
            Command::FaderCurve(c) => self.set("[Mixer Profile]", "channelFaderCurve", f64::from(c)),
            Command::Eq(d, e) => {
                let g = eq_group(d);
                for (i, v) in e.into_iter().enumerate() {
                    self.set(&g, &format!("parameter{}", i + 1), f64::from(v));
                }
            }
            Command::Kill(d, k) => {
                let g = eq_group(d);
                for (i, on) in k.into_iter().enumerate() {
                    self.set(&g, &format!("button_parameter{}", i + 1), f64::from(u8::from(on)));
                }
            }
            Command::Filter(d, f) => self.set(&quick_effect_group(d), "super1", f64::from(f) * 0.5 + 0.5),
            Command::StopSamples => {
                for i in 0..SLOTS {
                    self.set(&djsugar_engine::sampler::sampler_group(i), "cue_gotoandstop", 1.0);
                }
            }
            Command::Fx(d, set) => fx(&self.reg, d, set),
            Command::Crossfader(x) => self.set("[Master]", "crossfader", f64::from(x)),
            Command::Curve(c) => {
                use sugar_engine::Curve;
                self.set("[Mixer]", "crossfader_enabled", f64::from(u8::from(c != Curve::Off)));
                let (shape, cut) = match c {
                    Curve::Off | Curve::Smooth => (0.0, None),
                    Curve::Linear => (1.0, None),
                    Curve::Cut(c) => (2.0, Some(c)),
                };
                self.set("[Mixer Profile]", "xFaderShape", shape);
                if let Some(c) = cut {
                    self.set("[Mixer Profile]", "xFaderCutIn", f64::from(c));
                }
            }
            Command::Main(v) => self.set("[Master]", "gain", f64::from(v)),
            Command::Phones(mix, split) => {
                self.set("[Master]", "headMix", f64::from(mix.clamp(-1.0, 1.0)));
                self.set("[Master]", "headSplit", f64::from(u8::from(split)));
            }
            Command::Ducking(mode, depth) => {
                self.set("[Master]", "talkover_ducking", f64::from(mode.min(2)));
                self.set("[Master]", "duckStrength", f64::from(depth.clamp(0.0, 1.0)));
            }
            Command::Record(on) => {
                let r = self.engine.recorder();
                if on {
                    let _ = r.start();
                } else {
                    r.stop();
                }
            }
        }
        true
    }

    /// The mixer's controls as the engine has them, which a controller may have moved.
    pub fn mixer(&self) -> Mixer {
        let reg = &*self.reg;
        Mixer {
            beat_fx: (self.beat_fx[0].get(reg), self.beat_fx[2].get(reg), self.beat_fx[1].on(reg)),
            beat_len: self.beat_fx[3].get(reg),
            show_samplers: self.view[0].on(reg),
            zoom: [0, 1].map(|i| self.view[1..].iter().skip(i).step_by(2).any(|s| s.on(reg))),
            crossfader: self.main_seen[0].get(reg),
            decks: std::array::from_fn(|d| {
                let c = &self.seen[d];
                MixerDeck {
                    volume: c.volume.get(reg),
                    pregain: c.pregain.get(reg),
                    eq: std::array::from_fn(|i| c.eq[i].get(reg)),
                    kills: std::array::from_fn(|i| c.kills[i].on(reg)),
                    filter: c.filter.get(reg),
                    rate: c.rate.get(reg) * c.rate_range.get(reg),
                    key_lock: c.key_lock.on(reg),
                    pfl: c.pfl.on(reg),
                    quantize: c.quantize.on(reg),
                    slip: c.slip.on(reg),
                    reverse: c.reverse.on(reg),
                    pitch: c.pitch.get(reg),
                    cues: std::array::from_fn(|p| {
                        let (on, at) = &c.cues[p];
                        on.on(reg).then(|| at.get(reg)).filter(|s| *s >= 0.0)
                    }),
                    // In the song's frames, from the engine's seconds.
                    looping: c.looping.on(reg).then(|| {
                        let r = self.rate[d].max(1.0);
                        (c.loop_start.get(reg) * r, c.loop_end.get(reg) * r)
                    }),
                    loads: c.loads.get(reg),
                    pad_fx: c.pad_fx.iter().position(|s| s.on(reg)).map(|p| p as u8),
                    stem_levels: std::array::from_fn(|k| c.stem_levels[k].get(reg)),
                }
            }),
        }
    }

    /// Sets hot cue `p` of deck `d` at `seconds`, or clears it, so a controller's pads and lights have it too.
    pub fn set_hotcue(&self, d: usize, p: usize, seconds: Option<f64>) {
        let (g, n) = (deck_group(d), p + 1);
        self.set(&g, &format!("hotcue_{n}_position"), seconds.unwrap_or(-1.0));
        self.set(&g, &format!("hotcue_{n}_endposition"), -1.0);
        self.set(&g, &format!("hotcue_{n}_type"), if seconds.is_some() { 1.0 } else { 0.0 });
        self.set(&g, &format!("hotcue_{n}_enabled"), f64::from(u8::from(seconds.is_some())));
    }

    /// Deck `d`'s downbeats in seconds, as its loaded track's grid has them (heard by Beat This!, else guessed from
    /// accents, as the flag says, else bars of four), with the group starts inside its bars and the share of the
    /// tracked beats on its grid (NaN unknown), when that track differs from the one `seen` names.
    pub fn downbeats(&self, d: usize, seen: &mut usize) -> Option<(Vec<f64>, Vec<f64>, bool, f32)> {
        let tracks = self.engine.loaded_tracks();
        let t = tracks.read().ok()?.get(d)?.clone();
        let id = t.as_ref().map_or(0, |t| Arc::as_ptr(t) as usize);
        if id == *seen {
            return None;
        }
        *seen = id;
        let t = t?;
        let grid = t.beat_grid();
        Some((grid.bar_times(0.0, t.duration), grid.group_times(0.0, t.duration), grid.bars_guessed(), t.info.grid_fit))
    }

    pub fn poll(&mut self) -> Telemetry {
        let mut t = Telemetry::default();
        for (d, s) in t.decks.iter_mut().enumerate() {
            // A deck waiting for its track is at that track's start, and plays if it has been asked to.
            let wait = if self.awaited(d) { self.coming[d].map(|c| c.2) } else { None };
            let (c, reg) = (&self.seen[d], &*self.reg);
            let at = if wait.is_some() { 0.0 } else { c.position.get(reg).max(0.0) };
            let resume = self.resume[d].filter(|_| wait.is_some());
            *s = DeckState {
                position: resume.unwrap_or(at * c.duration.get(reg) * self.rate[d]),
                playing: wait.unwrap_or_else(|| c.play.on(reg)),
                peak: c.peak.get(reg) as f32,
                sync_lock: c.sync_lock.on(reg),
                sync_leader: c.sync_leader.get(reg).round() as u8,
                stems: c.stems.get(reg) as u8,
                scratched: c.scratch.on(reg),
            };
        }
        t.main_peak = [self.main_seen[1].get(&self.reg) as f32, self.main_seen[2].get(&self.reg) as f32];
        self.last = t;
        t
    }

    /// Has the next recording written into `dir` as `format`.
    pub fn record_into(&self, dir: PathBuf, format: djsugar_engine::audio_out::AudioFormat) {
        self.engine.recorder().configure(djsugar_engine::RecordSettings { dir, format });
    }

    /// The file being recorded to and the seconds in it so far; none when nothing is recorded, with why if it failed.
    pub fn recording(&self) -> Result<(PathBuf, f64), Option<String>> {
        let r = self.engine.recorder();
        match r.file() {
            Some(file) if r.is_recording() => Ok((file, r.elapsed())),
            _ => Err(r.last_error()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A control looked for before the engine made it reads zero, then follows it once it is there.
    #[test]
    fn a_kept_control_follows_one_made_later() {
        let reg = ControlRegistry::new();
        let seen = Seen::new("[Channel1]", "volume");
        assert_eq!(seen.get(&reg), 0.0);
        let volume = reg.create("[Channel1]", "volume", 1.0, 0.0, 1.0, djsugar_control::Behavior::Linear);
        assert_eq!(seen.get(&reg), 1.0);
        volume.set(0.25);
        assert_eq!(seen.get(&reg), 0.25);
        assert!(seen.on(&reg));
    }

    /// The controls Flow's live hands press are the engine's own.
    #[test]
    fn live_hands_reach_the_engine() {
        let reg = ControlRegistry::new();
        let _engine = djsugar_engine::engine::Engine::new(&reg, 48_000.0);
        for (g, i) in [
            (deck_group(0), "loop_halve"),
            (deck_group(0), "loop_double"),
            (deck_group(0), "reloop_toggle"),
            (deck_group(0), "loop_move"),
            (deck_group(1), "slip_enabled"),
            (djsugar_engine::stem_fx_group(1, 3), "enabled"),
            ("[Mixer Profile]".to_owned(), "channelFaderCurve"),
        ] {
            assert!(reg.get(&g, i).is_some(), "{g} {i}");
        }
    }

    /// The XY pad's station changes reach the engine's own FX station, its scenes matched by name.
    #[test]
    fn station_changes_reach_the_engine() {
        let reg = ControlRegistry::new();
        let _engine = djsugar_engine::engine::Engine::new(&reg, 48_000.0);
        let get = |i: &str| reg.get("[FxStation]", i).unwrap_or_else(|| panic!("{i}")).get();
        for (n, s) in Scene::ALL.into_iter().enumerate() {
            station(&reg, Set::Scene(s));
            let name = format!("{s:?}");
            assert_eq!(get("scene_type"), f64::from(scene_number(s)), "{name}");
            assert!(Scene::ALL[..n].iter().all(|&o| scene_number(o) != scene_number(s)), "{name} twice");
        }
        station(&reg, Set::On(true));
        station(&reg, Set::Dial(0.7));
        station(&reg, Set::Params(0.2, 0.9));
        station(&reg, Set::Isolate([-1.0, 0.0, 0.5]));
        assert_eq!(get("scene_on"), 1.0);
        assert!((get("scene_dial") - 0.7).abs() < 1e-6 && (get("scene_param2") - 0.9).abs() < 1e-6);
        assert!((get("scene_param1") - 0.2).abs() < 1e-6 && get("isolate_low") == -1.0);
        station(&reg, Set::Release(Release::BackSpin));
        assert_eq!((get("release_type"), get("release")), (2.0, 1.0));
    }

    /// A deck's echo send loads an echo on its pad unit with the send turned up, and takes it off at 0.
    #[test]
    fn echo_send_reaches_the_engine() {
        let reg = ControlRegistry::new();
        let _engine = djsugar_engine::engine::Engine::new(&reg, 48_000.0);
        let get = |g: &str, i: &str| reg.get(g, i).unwrap_or_else(|| panic!("{g} {i}")).get();
        let u = djsugar_engine::pad_fx_unit(1);
        let slot = effect_group(u, 0);
        echo(&reg, 1, 0.6, 0.5);
        assert_eq!(get(&slot, "loaded_effect"), 1.0);
        assert_eq!(get(&slot, "enabled"), 1.0);
        assert!(get(&slot, "parameter4") > 0.5);
        assert_eq!(get(&effect_unit_group(u), "group_[Channel2]_enable"), 1.0);
        echo(&reg, 1, 0.0, 0.5);
        assert_eq!(get(&slot, "enabled"), 0.0);
    }

    /// Every control the screen's effect changes name exists in the engine, and takes the value.
    #[test]
    fn effect_changes_reach_the_engine() {
        let reg = ControlRegistry::new();
        let _engine = djsugar_engine::engine::Engine::new(&reg, 48_000.0);
        let get = |g: &str, i: &str| reg.get(g, i).unwrap_or_else(|| panic!("{g} {i}")).get();
        fx(&reg, 1, FxSet::Kind(2, 4));
        fx(&reg, 1, FxSet::On(2, true));
        fx(&reg, 1, FxSet::Meta(2, 0.3));
        fx(&reg, 1, FxSet::Mix(0.6));
        assert_eq!(get("[EffectRack1_EffectUnit2_Effect3]", "loaded_effect"), 4.0);
        assert_eq!(get("[EffectRack1_EffectUnit2_Effect3]", "enabled"), 1.0);
        assert!((get("[EffectRack1_EffectUnit2_Effect3]", "meta") - 0.3).abs() < 1e-6);
        assert!((get("[EffectRack1_EffectUnit2]", "mix") - 0.6).abs() < 1e-6);
        fx(&reg, 0, FxSet::Pad(1, 0.5, true));
        let (unit, slot) =
            (effect_unit_group(djsugar_engine::pad_fx_unit(0)), effect_group(djsugar_engine::pad_fx_unit(0), 0));
        assert_eq!(get(&slot, "loaded_effect"), 1.0);
        assert_eq!(get(&slot, "enabled"), 1.0);
        assert_eq!(get(&unit, "group_[Channel1]_enable"), 1.0);
        assert!((get(&slot, "parameter1") - 0.5).abs() < 1e-6, "half a beat sits mid-switch");
        fx(&reg, 0, FxSet::Pad(0, 0.0, false));
        assert_eq!(get(&slot, "enabled"), 0.0);
        let beat = djsugar_engine::BEAT_FX_UNIT;
        fx(&reg, beat, FxSet::Beats(0, 2.0));
        assert_eq!(get(&effect_group(beat, 0), "beats"), 2.0);
        fx(&reg, beat, FxSet::Route(1, false));
        assert_eq!(get(&effect_unit_group(beat), "group_[Channel2]_enable"), 0.0);
        assert_eq!(get(&effect_unit_group(beat), "group_[Channel1]_enable"), 1.0);
    }
}
