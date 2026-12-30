//! The DJ's settings: what each option is, its choices, and the saved values.

use crate::state::Target;
use sugar_analysis::Key;

/// One setting, by its place in [`OPTIONS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Opt {
    RateRange,
    TempoUp,
    KeyLock,
    Quantize,
    Protect,
    PflOnLoad,
    ResetTempo,
    ResetEq,
    ResetGain,
    ReverseFader,
    KeyNotation,
    FaderOn,
    FaderCurve,
    CutIn,
    CueMode,
    KeyMatch,
    AutoGain,
    GainTarget,
    BpmRange,
    SampleRate,
    Buffer,
    LowLatency,
    Air,
    FourDecks,
    Log,
    TempoMatch,
    SyncOnPlay,
    EndWarning,
    CueMix,
    SplitCue,
    Ducking,
    DuckDepth,
    UiScale,
    LyricsOnline,
    HiddenColumns,
    SidePanel,
    MixLength,
    MixStyle,
    MixRepeat,
    MixPick,
    MixFlow,
    ListenMix,
    SkipNonMusic,
    VinylStop,
    VinylSound,
    Stems,
    LyricsByEar,
    ListenPause,
    YieldSound,
    LockRotation,
    Skin,
    BleAuto,
    OpenOnPlug,
    Vinyl,
    VinylRecord,
    VinylMode,
    VinylSwap,
    DeckEq,
    WaveLook,
    ListenVis,
    Renderer,
    Vsync,
    Driver,
    VideoLines,
    VideoSmooth,
    VideoBlend,
    AutoUpdate,
    Edges,
    FrameRate,
    Calm,
    Sections,
    StemsCache,
    SaveSongs,
    SaveLyrics,
    WriteTags,
    PartyMode,
    HistoryYouTube,
    HistorySpotify,
    HistoryTidal,
    HistorySoundCloud,
    HistoryInstagram,
    HistoryDeezer,
    KeepStems,
    StemsQuality,
    PartyMic,
    FlowSetting,
    FlowRide,
    VideoRim,
    Haptics,
    RecordFormat,
    MixFormat,
    SongFormat,
}

/// How a setting is shown: a switch, or choices side by side or in a menu.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Switch,
    Segmented(&'static [&'static str]),
    Menu(&'static [&'static str]),
}

pub struct Spec {
    pub opt: Opt,
    pub key: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
    pub kind: Kind,
    pub default: u8,
}

/// How Listen's songs pass into each other, as the player's chip names them. The old switch's saved 0 and 1
/// read as the first two, so nothing is moved.
/// Automix's modes in the DJ view, as saved: Flow is 1.
pub const AUTOMIX_MODES: [&str; 2] = ["Classic", crate::flow::NAME];
pub const LISTEN_MIXES: [&str; 3] = ["Crossfade", "Automix", crate::flow::NAME];
pub const LISTEN_FLOW: u8 = 2;

/// Tempo fader ranges, either way, as fractions of the speed.
pub const RATE_RANGES: [f64; 8] = [0.04, 0.06, 0.08, 0.10, 0.16, 0.25, 0.50, 0.90];
const RATE_NAMES: [&str; 8] = ["4%", "6%", "8%", "10%", "16%", "25%", "50%", "90%"];
const NOTATIONS: [&str; 4] = ["Camelot  8A", "Open Key  1m", "Sharps  A#m", "Flats  Bbm"];

/// Cut-in distances for the cut curve, as fractions of the travel.
pub const CUT_INS: [f32; 4] = [0.005, 0.01, 0.02, 0.05];
/// Loudness each track is brought to by auto gain, in dB.
pub const GAIN_TARGETS: [f32; 7] = [-8.0, -10.0, -12.0, -14.0, -16.0, -18.0, -23.0];
const GAIN_NAMES: [&str; 7] = ["-8 dB", "-10 dB", "-12 dB", "-14 dB", "-16 dB", "-18 dB", "-23 dB"];
/// Ranges detected tempos are folded into, by doubling or halving.
pub const BPM_RANGES: [(f64, f64); 6] =
    [(60.0, 120.0), (70.0, 140.0), (80.0, 160.0), (90.0, 180.0), (100.0, 200.0), (120.0, 240.0)];
const BPM_NAMES: [&str; 6] = ["60 - 120", "70 - 140", "80 - 160", "90 - 180", "100 - 200", "120 - 240"];

/// Sample rates and buffer sizes offered; the first of each is the device's own.
pub const RATES: [Option<u32>; 5] = [None, Some(44_100), Some(48_000), Some(88_200), Some(96_000)];
pub const BUFFERS: [Option<u32>; 7] = [None, Some(64), Some(128), Some(256), Some(512), Some(1024), Some(2048)];

/// Seconds before the end that the track end warning starts; 0 is off.
pub const END_WARNINGS: [u32; 4] = [0, 15, 30, 60];

/// The headphones' cue to master blend for each Cue mix choice.
pub const CUE_MIXES: [f32; 5] = [-1.0, -0.5, 0.0, 0.5, 1.0];
/// How far the music goes down under the mic, for each Ducking depth choice.
pub const DUCK_DEPTHS: [f32; 4] = [0.25, 0.5, 0.75, 0.9];

/// Interface scales offered, on top of the device's own.
pub const UI_SCALES: [f32; 6] = [0.9, 1.0, 1.1, 1.25, 1.35, 1.5];

/// Stems cache limits offered, in MB; 0 keeps all.
pub const STEMS_CACHES: [u64; 6] = [250, 500, 1024, 2048, 5120, 0];
const STEMS_CACHE_NAMES: [&str; 6] = ["250 MB", "500 MB", "1 GB", "2 GB", "5 GB", "Unlimited"];
const STEMS_QUALITY_NAMES: [&str; 3] = ["Small", "High", "Lossless"];

pub const OPTIONS: [Spec; 92] = [
    Spec {
        opt: Opt::RateRange,
        key: "tempo_range",
        title: "Tempo fader range",
        detail: "How far the tempo fader changes the speed, either way.",
        kind: Kind::Menu(&RATE_NAMES),
        default: 5,
    },
    Spec {
        opt: Opt::TempoUp,
        key: "tempo_up_faster",
        title: "Tempo fader direction",
        detail: "Which way the tempo fader speeds the deck up. Players slow down as the fader goes up.",
        kind: Kind::Segmented(&["Up slows down", "Up speeds up"]),
        default: 0,
    },
    Spec {
        opt: Opt::KeyLock,
        key: "keylock_default",
        title: "Key lock on at load",
        detail: "A loaded track keeps its key when the tempo changes.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::Quantize,
        key: "quantize",
        title: "Quantize on at load",
        detail: "Cues, loops and jumps land on the beat.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::Protect,
        key: "protect_playing",
        title: "Protect playing decks",
        detail: "A track can't be loaded onto a deck while it plays.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::PflOnLoad,
        key: "pfl_on_load",
        title: "Headphones follow the loaded deck",
        detail: "Loading a track cues its deck in the headphones and takes the other deck out.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::ResetTempo,
        key: "reset_tempo",
        title: "Tempo",
        detail: "The tempo fader goes back to the middle.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::ResetEq,
        key: "reset_eq",
        title: "EQ",
        detail: "High, mid and low go back to the middle.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::ResetGain,
        key: "reset_gain",
        title: "Gain",
        detail: "The gain knob goes back to the middle.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::ReverseFader,
        key: "reverse_crossfader",
        title: "Reverse crossfader",
        detail: "Deck B sits on the left of the crossfader, deck A on the right.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::KeyNotation,
        key: "key_notation",
        title: "Key notation",
        detail: "How keys read on the decks and in the library.",
        kind: Kind::Menu(&NOTATIONS),
        default: 0,
    },
    Spec {
        opt: Opt::FaderOn,
        key: "xfader_enabled",
        title: "Crossfader",
        detail: "Off leaves both sides full, for mixing on the channel faders alone.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::FaderCurve,
        key: "xfader_shape",
        title: "Crossfader curve",
        detail: "Smooth keeps both full in the middle; linear dips there; scratch cuts in at the very end.",
        kind: Kind::Segmented(&["Smooth", "Linear", "Scratch"]),
        default: 0,
    },
    Spec {
        opt: Opt::CutIn,
        key: "xfader_cut_in",
        title: "Cut-in",
        detail: "How far from its end the scratch curve brings a side fully in.",
        kind: Kind::Segmented(&["0.5%", "1%", "2%", "5%"]),
        default: 1,
    },
    Spec {
        opt: Opt::CueMode,
        key: "cue_mode",
        title: "CUE button",
        detail: "Press plays from the cue; Hold plays only while held and goes back on release.",
        kind: Kind::Segmented(&["Press", "Hold"]),
        default: 0,
    },
    Spec {
        opt: Opt::KeyMatch,
        key: "key_match_on_load",
        title: "Match key on load",
        detail: "Shifts a loaded track to the playing deck's key by the fewest semitones.",
        kind: Kind::Segmented(&["Off", "Match"]),
        default: 0,
    },
    Spec {
        opt: Opt::AutoGain,
        key: "auto_gain",
        title: "Auto gain",
        detail: "Brings each loaded track to the same loudness; the gain knob adds on top.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::GainTarget,
        key: "auto_gain_target",
        title: "Auto gain level",
        detail: "The loudness auto gain aims for on DJ decks, in LUFS; the music player brings every song to -11.",
        kind: Kind::Menu(&GAIN_NAMES),
        default: 3,
    },
    Spec {
        opt: Opt::BpmRange,
        key: "bpm_range",
        title: "BPM range",
        detail: "Detected tempos are doubled or halved into this range.",
        kind: Kind::Menu(&BPM_NAMES),
        default: 3,
    },
    Spec {
        opt: Opt::SampleRate,
        key: "sample_rate",
        title: "Sample rate",
        detail: "Takes effect the next time DJ Sugar starts.",
        kind: Kind::Menu(&["Device default", "44.1 kHz", "48 kHz", "88.2 kHz", "96 kHz"]),
        default: 0,
    },
    Spec {
        opt: Opt::Buffer,
        key: "buffer_frames",
        title: "Buffer size",
        detail: "Smaller answers faster; larger is safer from dropouts.",
        kind: Kind::Menu(&["Device default", "64", "128", "256", "512", "1024", "2048"]),
        default: 0,
    },
    Spec {
        opt: Opt::LowLatency,
        key: "low_latency",
        title: "Low latency",
        detail: "Android: answers fastest, past the phone's sound effects. Off plays through the phone's own path, \
                 its Dolby and equaliser on, a little later. Takes effect the next time DJ Sugar starts.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::Air,
        key: "air",
        title: "Better sound",
        detail: "Fuller bass, a clearer top and even loudness on every song, learnt from each song as it plays: more \
                 where a song lacks them, little where it has them, and a top made again over where a stream cut it.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::FourDecks,
        key: "four_decks",
        title: "Four decks",
        detail: "Decks C and D show under A and B where there is room. Elsewhere they sit behind them; the letter beside a deck's own brings the other forward.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::Log,
        key: "log",
        title: "Enable logs",
        detail: "Writes what the app does and what the services answer to djsugar.log in the app's folder, on a phone Android/data/app.djsugar/files, and to the system's log.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::TempoMatch,
        key: "tempo_match_on_load",
        title: "Match tempo on load",
        detail: "A loaded track takes the playing deck's tempo.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::SyncOnPlay,
        key: "sync_on_play",
        title: "Sync on play",
        detail: "Starting a deck while the other plays matches its tempo and lines up its beats.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::EndWarning,
        key: "end_warning",
        title: "Track end warning",
        detail: "The deck's waveform flashes red this long before its track ends.",
        kind: Kind::Segmented(&["Off", "15 s", "30 s", "60 s"]),
        default: 2,
    },
    Spec {
        opt: Opt::CueMix,
        key: "cue_mix",
        title: "Cue mix",
        detail: "What the headphones play: the cued decks, the master, or a blend.",
        kind: Kind::Menu(&["Cue only", "Mostly cue", "Half and half", "Mostly master", "Master only"]),
        default: 0,
    },
    Spec {
        opt: Opt::SplitCue,
        key: "split_cue",
        title: "Split cue",
        detail: "The cued decks in the left ear and the master in the right.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::Ducking,
        key: "talkover_ducking",
        title: "Talkover ducking",
        detail: "Turns the music down under the mic: when your voice is heard, or the whole time the mic is on.",
        kind: Kind::Segmented(&["Off", "Auto", "Manual"]),
        default: 1,
    },
    Spec {
        opt: Opt::DuckDepth,
        key: "duck_depth",
        title: "Ducking depth",
        detail: "How far the music goes down under the mic.",
        kind: Kind::Menu(&["25%", "50%", "75%", "90%"]),
        default: 2,
    },
    Spec {
        opt: Opt::UiScale,
        key: "ui_scale",
        title: "Interface scale",
        detail: "Makes everything on screen larger or smaller.",
        kind: Kind::Menu(&["90%", "100%", "110%", "125%", "135%", "150%"]),
        default: 1,
    },
    Spec {
        opt: Opt::LyricsOnline,
        key: "lyrics_online",
        title: "Find lyrics online",
        detail: "Tracks without an .lrc file get lyrics from LRCLIB, NetEase, KuGou, QQ Music, lrc.red, Deezer, Genius, lyrics.ovh, AZLyrics, LyricsTranslate, J-Lyric, stixoi.info, GreekLyrics or a Greek hip hop blog, saved beside the track.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::HiddenColumns,
        key: "hidden_columns",
        title: "Hidden columns",
        detail: "Track list columns hidden from their heading's menu.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::SidePanel,
        key: "side_panel",
        title: "Side panel",
        detail: "The panel right of the library, and its open tab plus one.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::MixLength,
        key: "automix_length",
        title: "Automix length",
        detail: "How long Automix takes to mix from one track into the next.",
        kind: Kind::Menu(&crate::automix::LENGTHS),
        default: 4,
    },
    Spec {
        opt: Opt::MixStyle,
        key: "automix_style",
        title: "Automix style",
        detail: "How Automix moves the mixer through a mix.",
        kind: Kind::Menu(&crate::automix::STYLES),
        default: 0,
    },
    Spec {
        opt: Opt::MixRepeat,
        key: "automix_repeat",
        title: "Automix repeat",
        detail: "Played tracks go back to the end of the Automix list.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::MixPick,
        key: "automix_pick",
        title: "Automix auto pick",
        detail: "When the Automix list runs out, tracks of the collection that suit the last one are added, without end.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::MixFlow,
        key: "automix_mode",
        title: "Automix mode",
        detail: "Classic: Automix's length and style. Flow: the decks mixed as the player's Flow mixes them.",
        kind: Kind::Segmented(&AUTOMIX_MODES),
        default: 0,
    },
    Spec {
        opt: Opt::ListenMix,
        key: "listen_automix",
        title: "Listen mixes",
        detail: "How songs pass into each other in Listen. Crossfade: a few seconds, each at its own tempo and brought to one loudness. Automix: Automix's length and style, their tempos matched. Flow: mixed as a DJ would, each pair its own way, with filters, echo, loops, stems, EQ and a little tempo and key, each song back at its own tempo after.",
        kind: Kind::Segmented(&LISTEN_MIXES),
        default: 0,
    },
    Spec {
        opt: Opt::SkipNonMusic,
        key: "skip_non_music",
        title: "SponsorBlock",
        detail: "A playing YouTube track jumps past what its viewers marked as not the song (sponsors, talk, video scenes, intros, outros) and past silence at its ends. Off, nothing is asked of SponsorBlock.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::VinylStop,
        key: "vinyl_stop",
        title: "Pause",
        detail: "How a track stops when paused: dead at once, slowing to a stop as a record does, or playing on as it fades out (and fading back in when played).",
        kind: Kind::Segmented(&PAUSES),
        default: 1,
    },
    Spec {
        opt: Opt::VinylSound,
        key: "vinyl_sound",
        title: "Record sound",
        detail: "Decks play with a record's surface: soft hiss, the odd crackle, which come back as you scratch over them, \
                 and the platter's rumble.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::Stems,
        key: "stems_on_load",
        title: "Stems",
        detail: "A loaded track is split into drums, bass, instruments and vocals for the STEMS pads.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::LyricsByEar,
        key: "lyrics_by_ear",
        title: "Sync lyrics by ear",
        detail: "A loaded track is listened to: lyrics without times get them word by word, times that are off are set right.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::ListenPause,
        key: "listen_pause",
        title: "Pause in Listen",
        detail: "How a song stops when paused in Listen: dead at once, slowing as a record does, or fading out.",
        kind: Kind::Segmented(&PAUSES),
        default: 2,
    },
    Spec {
        opt: Opt::YieldSound,
        key: "yield_sound",
        title: "Pause for other apps",
        detail: "In Listen on a phone, a song pauses while a call or another app plays sound, and goes on after. The decks never pause for one.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::LockRotation,
        key: "lock_rotation",
        title: "Lock rotation",
        detail: "The player stays the way it is held when this is turned on, upright or on its side, however the phone turns after. The decks always lie on their side.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::Skin,
        key: "skin",
        title: "Skin",
        detail: "How the app looks. True OLED draws the DJ screens' backgrounds and panels pure black, which an OLED screen shows by turning its pixels off: deeper, and lighter on the battery.",
        kind: Kind::Menu(&SKINS),
        default: 0,
    },
    Spec {
        opt: Opt::BleAuto,
        key: "ble_auto",
        title: "Find Bluetooth controllers by themselves",
        detail: "While no Bluetooth controller is connected, DJ Sugar looks for one nearby now and then and connects to it.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::OpenOnPlug,
        key: "open_on_plug",
        title: "Open DJ Sugar when a controller is plugged in",
        detail: "Plugging in a controller DJ Sugar knows, or any USB MIDI device, opens the app and connects it. Bluetooth controllers cannot open it.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::Vinyl,
        key: "vinyl",
        title: "Vinyl control",
        detail: "Timecode records or CDs played into the sound card's inputs drive decks A and B (DVS).",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::VinylRecord,
        key: "vinyl_record",
        title: "Timecode",
        detail: "The control records or CDs on the turntables.",
        kind: Kind::Menu(&RECORDS),
        default: 0,
    },
    Spec {
        opt: Opt::VinylMode,
        key: "vinyl_mode",
        title: "Needle",
        detail: "Absolute: where the needle sits is where the track plays. Relative: only the record's speed counts.",
        kind: Kind::Segmented(&["Absolute", "Relative"]),
        default: 0,
    },
    Spec {
        opt: Opt::VinylSwap,
        key: "vinyl_swap",
        title: "Inputs",
        detail: "Which pair of the sound card's inputs each deck reads.",
        kind: Kind::Segmented(&["A 1-2  B 3-4", "A 3-4  B 1-2"]),
        default: 0,
    },
    Spec {
        opt: Opt::DeckEq,
        key: "deck_eq",
        title: "EQ",
        detail: "The decks' three-band EQ. Isolator and Linkwitz-Riley split cleanly and kill fully; Bessel keeps the \
                 phase straight; Biquad colours like an analog mixer, full kill reaching silence.",
        kind: Kind::Menu(&djsugar_engine::DECK_EQS),
        default: 0,
    },
    Spec {
        opt: Opt::WaveLook,
        key: "wave_look",
        title: "Waveforms",
        detail: "How the large waveforms are coloured: warm layers by band, cool layers by band, or each deck's own colour.",
        kind: Kind::Menu(&WAVE_LOOKS),
        default: 0,
    },
    Spec {
        opt: Opt::ListenVis,
        key: "listen_vis",
        title: "Player's visualizer",
        detail: "The player's visualizer as last left: off, with the line sung, bare, or the song's music video.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::Renderer,
        key: "renderer",
        title: "Renderer",
        detail: "What draws the app, from the next start. Auto takes the device's own and falls to the next that starts \
                 when a driver fails; the others are for a GPU that draws wrongly or slowly with it.",
        kind: Kind::Menu(&RENDERERS),
        default: 0,
    },
    Spec {
        opt: Opt::Vsync,
        key: "vsync",
        title: "V-Sync",
        detail: "How frames meet the screen. On waits each refresh; Adaptive tears a late frame rather than wait; Fast \
                 shows the newest frame at each refresh; Off shows each at once, torn; Low latency starts each frame \
                 as late as the refresh allows, so touches are drawn sooner.",
        kind: Kind::Menu(&VSYNCS),
        default: 0,
    },
    Spec {
        opt: Opt::Driver,
        key: "audio_driver",
        title: "Audio driver",
        detail: "How the sound reaches the card, from the next start. Auto takes the system's best and, on Android, \
                 follows Low latency; a driver that will not open falls back to Auto.",
        kind: Kind::Menu(&DRIVERS),
        default: 0,
    },
    Spec {
        opt: Opt::VideoLines,
        key: "video_quality",
        title: "Video quality",
        detail: "The sharpest music video fetched, 144p to 4K. Auto follows the screen and what the decoder plays \
                 smoothly; a lower one saves data and battery, a higher one is asked for even past the screen.",
        kind: Kind::Menu(&VIDEO_LINES),
        default: 0,
    },
    Spec {
        opt: Opt::VideoSmooth,
        key: "video_smooth",
        title: "60 frames a second",
        detail: "Videos made at 60 frames a second play so where it suits, while the device is cool. Off, 30.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::VideoBlend,
        key: "video_blend",
        title: "Video blend style",
        detail: "How music videos are laid together through a mix. Auto picks a look for each transition and follows \
                 the DJ's moves on the beat (wipes, keys, flashes, zooms, glitches); Clean fades only; Off leaves them \
                 as they were. Reduce motion takes the flashes and shakes away, and flashes never come more than three \
                 a second.",
        kind: Kind::Menu(&VIDEO_BLENDS),
        default: 0,
    },
    Spec {
        opt: Opt::AutoUpdate,
        key: "auto_update",
        title: "Auto Update",
        detail: AUTO_DETAIL,
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::Edges,
        key: "edges",
        title: "Draw to the screen edges",
        detail: "The app fills the whole screen, under the bars, the camera cutout and the rounded corners. Off, it keeps clear of them and the edges show the background.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::FrameRate,
        key: "frame_rate",
        title: "Frame rate",
        detail: "The most frames drawn a second. Uncapped draws one each refresh of the screen; with V-Sync off a cap past \
                 the screen's rate is drawn too. Lower saves battery, and the screen itself is slowed to match where it can be.",
        kind: Kind::Menu(&FRAME_RATES),
        default: 0,
    },
    Spec {
        opt: Opt::Calm,
        key: "reduce_motion",
        title: "Reduce motion",
        detail: "Settings change at once instead of sliding and fading: pages, switches and menus.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::Sections,
        key: "deck_sections",
        title: "Song sections",
        detail: "The waveforms show each song's parts (intro, verse, chorus, build, drop, break, outro) in colour, where it is sung, loops that close cleanly, suggested cues in and out, and the bars to the next part.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::StemsCache,
        key: "stems_cache_limit",
        title: "Stems kept",
        detail: "The most room the separated stems take; the ones played longest ago go first. Kept stems load at once.",
        kind: Kind::Menu(&STEMS_CACHE_NAMES),
        default: if cfg!(any(target_os = "android", target_os = "ios")) { 1 } else { 3 },
    },
    Spec {
        opt: Opt::SaveSongs,
        key: "save_songs",
        title: "Save songs to device",
        detail: "Songs played from TIDAL, YouTube, Deezer and other services stay in the app's music folder, to play again offline. Off, each is deleted once another song takes its deck.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::SaveLyrics,
        key: "save_lyrics",
        title: "Save lyrics to device",
        detail: "Lyrics timed word by word are saved beside the song as an enhanced .lrc, so they are not timed again. Off, they are kept only while the app runs.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::WriteTags,
        key: "write_tags",
        title: "Write tags into files",
        detail: "Names, album, year, genre, tempo and key that Auto-fix finds go into the song file's own tags too. Off, they are kept in the app's library only.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::PartyMode,
        key: "flow_party",
        title: "Party mode",
        detail: "Flow reads the room from how the phone moves, worked out on the phone as one number and never kept or sent, and weighs its songs and hype moves by it. Off, nothing is read.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::HistoryYouTube,
        key: "flow_history_youtube",
        title: "Use history from YouTube and YouTube Music",
        detail: "Flow learns from what you play and like on YouTube and YouTube Music while signed in. It stays on this device.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::HistorySpotify,
        key: "flow_history_spotify",
        title: "Use history from Spotify",
        detail: "Flow learns from what you play and like on Spotify while signed in. It stays on this device.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::HistoryTidal,
        key: "flow_history_tidal",
        title: "Use history from TIDAL",
        detail: "Flow learns from what you play and like on TIDAL while signed in. It stays on this device.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::HistorySoundCloud,
        key: "flow_history_soundcloud",
        title: "Use history from SoundCloud",
        detail: "Flow learns from what you play and like on SoundCloud while signed in. It stays on this device.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::HistoryInstagram,
        key: "flow_history_instagram",
        title: "Use history from Instagram",
        detail: "Flow learns from what you play and like on Instagram while signed in. It stays on this device.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::HistoryDeezer,
        key: "flow_history_deezer",
        title: "Use history from Deezer",
        detail: "Flow learns from what you play and like on Deezer while signed in. It stays on this device.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::KeepStems,
        key: "keep_stems",
        title: "Keep stems",
        detail: "Separated stems are saved, so the song has them at once the next time it loads. Off, they are made again on each load and nothing is written.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::StemsQuality,
        key: "stems_quality",
        title: "Stems quality",
        detail: "How kept stems are saved: Small and High as Opus (112 and 192 kbps; High sounds the same as the stems made), Lossless as FLAC.",
        kind: Kind::Segmented(&STEMS_QUALITY_NAMES),
        default: if cfg!(any(target_os = "android", target_os = "ios")) { 0 } else { 1 },
    },
    Spec {
        opt: Opt::PartyMic,
        key: "flow_party_mic",
        title: "Use microphone",
        detail: "In party mode, how loud the room is, less the app's own sound, is heard as one number a tenth of a second on the phone; the sound is never kept or sent. Asks for the microphone when turned on.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::FlowSetting,
        key: "flow_setting",
        title: "Flow plays for",
        detail: "Radio plays each song near whole, as on air; Party plays most of each; Club as club DJs do, from their mixes. Flow never brings a song in late or takes it out before it has had its share.",
        kind: Kind::Segmented(&crate::flow::timing::SETTINGS),
        default: 0,
    },
    Spec {
        opt: Opt::FlowRide,
        key: "flow_ride",
        title: "Play the song too",
        detail: "While a song plays alone Flow rides its EQ and filter, mutes and chops its stems, rolls, throws echoes and cuts the fader on the beat, several at once, and hands every control back as it found it.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::VideoRim,
        key: "video_rim",
        title: "Frame around videos",
        detail: "A soft shadow and a thin light edge around a music video shown in the cover's place. Off, the \
                 picture stands bare on the page.",
        kind: Kind::Switch,
        default: 0,
    },
    Spec {
        opt: Opt::Haptics,
        key: "haptics",
        title: "Haptic feedback",
        detail: "A short buzz when a hold is recognised.",
        kind: Kind::Switch,
        default: 1,
    },
    Spec {
        opt: Opt::RecordFormat,
        key: "record_format",
        title: "Recording format",
        detail: "What a recorded set is saved as: lossless WAV or FLAC to edit later, Opus or MP3 to keep it small.",
        kind: Kind::Menu(&djsugar_engine::audio_out::NAMES),
        default: 12,
    },
    Spec {
        opt: Opt::MixFormat,
        key: "mix_export_format",
        title: "Mix export format",
        detail: "What an exported mix is saved as. Opus is small and sounds as the mix does; MP3 plays everywhere.",
        kind: Kind::Menu(&djsugar_engine::audio_out::NAMES),
        default: 2,
    },
    Spec {
        opt: Opt::SongFormat,
        key: "song_export_format",
        title: "Song export format",
        detail: "What a song made in Create, its stems or patterns, and a karaoke take are saved as.",
        kind: Kind::Menu(&djsugar_engine::audio_out::NAMES),
        default: 2,
    },
];

/// The frame rate caps offered, in frames a second (0: uncapped).
pub const FRAME_CAPS: [u16; 8] = [0, 30, 60, 90, 120, 144, 165, 240];
const FRAME_RATES: [&str; 8] = ["Uncapped", "30", "60", "90", "120", "144", "165", "240"];

/// The video quality choices, and the most lines of picture each lets be fetched (0: the device's own most).
const VIDEO_BLENDS: [&str; 3] = ["Auto", "Clean fades only", "Off"];

pub const VIDEO_LINES: [&str; 9] = ["Auto", "144p", "240p", "360p", "480p", "720p", "1080p", "1440p", "2160p (4K)"];
pub const VIDEO_CAPS: [u32; 9] = [0, 144, 240, 360, 480, 720, 1080, 1440, 2160];

/// The audio drivers this build offers, by name.
const DRIVERS: [&str; djsugar_engine::DRIVERS.len()] = {
    let mut names = [""; djsugar_engine::DRIVERS.len()];
    let mut i = 0;
    while i < names.len() {
        names[i] = djsugar_engine::DRIVERS[i].1;
        i += 1;
    }
    names
};

/// The renderers and V-Sync choices this device's build offers, by name.
const RENDERERS: [&str; sugar_ui::BACKENDS.len()] = {
    let mut names = [""; sugar_ui::BACKENDS.len()];
    let mut i = 0;
    while i < names.len() {
        names[i] = sugar_ui::BACKENDS[i].1;
        i += 1;
    }
    names
};
const VSYNCS: [&str; sugar_ui::SYNCS.len()] = {
    let mut names = [""; sugar_ui::SYNCS.len()];
    let mut i = 0;
    while i < names.len() {
        names[i] = sugar_ui::SYNCS[i].1;
        i += 1;
    }
    names
};

/// The renderer picked, read before the window is: a menu's place past the choices is Auto.
#[cfg(not(target_os = "linux"))]
pub fn renderer() -> sugar_ui::Backend {
    let text = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("settings.txt")).ok());
    let i = text.as_deref().unwrap_or("").lines().find_map(|l| l.strip_prefix("renderer=")?.trim().parse().ok());
    sugar_ui::BACKENDS.get(i.unwrap_or(0)).map_or(sugar_ui::Backend::Auto, |b| b.0)
}

impl Settings {
    /// The V-Sync picked.
    pub fn vsync(&self) -> sugar_ui::Vsync {
        sugar_ui::SYNCS.get(usize::from(self.get(Opt::Vsync))).map_or(sugar_ui::Vsync::Auto, |v| v.0)
    }

    /// The most frames a second the Frame rate setting lets be drawn; 0 for no cap.
    pub fn frame_cap(&self) -> u16 {
        FRAME_CAPS.get(usize::from(self.get(Opt::FrameRate))).copied().unwrap_or(0)
    }
}

/// The two looks the saved `skin` setting picked before skins were files: read once at launch, to wear True
/// OLED. The Appearance page's skin menus pick from every skin now.
pub const SKINS: [&str; 2] = ["Default", "True OLED"];

/// The large waveforms' looks, as `Opt::WaveLook` picks them.
pub const WAVE_LOOKS: [&str; 3] = ["Warm", "Cool", "Deck colour"];

/// The timecode records and CDs, as the decoder lists them.
pub const RECORDS: [&str; 9] = [
    "CV02 vinyl A",
    "CV02 vinyl B",
    "CV02 CD",
    "MK1 scratch vinyl A",
    "MK1 scratch vinyl B",
    "MixVibes V2 vinyl",
    "MixVibes 7-inch",
    "Pioneer DVS vinyl A",
    "Pioneer DVS vinyl B",
];

/// The ways a track can stop when paused, as [`sugar_engine::Stop`] numbers them.
const PAUSES: [&str; 3] = ["Instant", "Vinyl", "Fade"];

/// What Auto Update does here, as its switch says.
const AUTO_DETAIL: &str = if cfg!(target_os = "android") {
    "On: looks every six hours, fetches new builds and models in the background and installs a build once no deck \
     plays. Android asks for one tap the first time, by a notification; after that updates go in by themselves. \
     Off: only looks, and About shows Install."
} else if cfg!(target_os = "ios") {
    "The App Store brings new builds. On: new models come in the background. Off: only looks, and About shows them."
} else if cfg!(windows) {
    "On: looks every six hours, fetches and checks new builds and models, and installs a build with no window as \
     the app closes. Off: only looks, and About shows Install."
} else if cfg!(target_os = "macos") {
    "On: looks every six hours, fetches and checks new builds and models, and puts a build over this app as it \
     closes. Off: only looks, and About shows Install."
} else {
    "On: looks every six hours, fetches and checks new builds and models, and writes a new AppImage over this one \
     for the next start (a package manager's copy is left to it). Off: only looks, and About shows Install."
};

/// The format an export or recording setting has picked.
pub fn format_of(settings: &Settings, o: Opt) -> djsugar_engine::audio_out::AudioFormat {
    djsugar_engine::audio_out::AudioFormat::at(settings.get(o))
}

pub fn spec(o: Opt) -> &'static Spec {
    &OPTIONS[OPTIONS.iter().position(|s| s.opt == o).unwrap_or(0)]
}

/// A line of a settings page.
pub enum Row {
    Heading(&'static str),
    Opt(Opt),
    /// A label and a value, shown, not set.
    Info(&'static str, String),
    /// An output, by its place: its mix, device, how it stands, and its hold-back.
    Route(u8),
    /// A button with its own label.
    Action(Target, String),
    /// The microphone's device, tapped to change.
    Mic(String),
    /// The country Flow's trends are of, tapped for the list of all.
    Country(String),
    /// The device the other outputs keep in step with, tapped to change.
    Clock(String),
    /// A deck's bank of eight sample pads.
    Pads(u8, u8),
    /// One of a deck's effect slots.
    Fx(u8, u8),
    /// A controller plugged in, by its place in the list, and what it runs; tapped, its mapping is picked.
    Device(u8, String, String),
    /// Looks for controllers again.
    Look,
    /// A Bluetooth controller and how it stands.
    Bluetooth(String, String),
    /// A mapping to pick for the device being set up: 0 Automatic, 1 none, then each mapping; and whether it is
    /// the one picked.
    Mapping(u16, String, bool),
    /// Ends picking a mapping.
    Picked,
    /// One of the DJ's own mappings, by its place: export or delete it.
    Own(u16, String),
    Rescan,
    /// A key that can be moved: the action's saved name and what it does.
    Bind(char, &'static str),
    /// Under a key being moved: the system keeps the chord pressed, or another action has it.
    BindAsk,
    /// The keyboard page's search, and a key that stays where it is with what it does.
    BindFind,
    Fixed(&'static str, &'static str),
    /// Puts every key back where it shipped.
    Unbind,
    /// This build, the last look for updates, and what was found, by what each needs.
    Updates,
    /// An installed service mod, by its place: what it is, its key when it needs one, Hide and Remove.
    ModService(u8),
    /// The skin the DJ screens (0) or the player (1) wear, in a menu of every skin that part can wear.
    SkinPick(u8),
    /// The DJ screens' skin, its preview or a small drawing in its colours.
    SkinCard,
    /// Import, export, delete and Default, and the way to more skins.
    SkinActions,
    /// One of the folders the user's things are kept in, by its place: how many it holds, and opening it.
    Folder(u8),
    /// The nth file of an opened folder, with Export.
    File(u8, u16),
    /// A streaming service: how it is signed in, what it gives, and its Hide switch.
    Service(crate::hub::Service),
}

pub const PAGES: [&str; 12] = [
    "Audio",
    "Decks",
    "Mixer",
    "Keyboard",
    "Controllers",
    "Collection",
    "Analysis",
    "Appearance",
    "Video",
    "Pads & FX",
    "Streaming",
    "About",
];

/// Where "Video", "Pads & FX", "Streaming" and "About" are in [`PAGES`].
pub const VIDEO: usize = 8;
pub const PADS: usize = 9;
pub const STREAMING: usize = 10;
pub const ABOUT: usize = 11;

/// The "Streaming" page: every service in the hub's order, with its sign-in and its Hide switch.
fn streaming() -> Vec<Row> {
    let mut rows = vec![Row::Heading("STREAMING SERVICES")];
    rows.extend(crate::hub::Service::ALL.map(Row::Service));
    rows.push(Row::Heading("SERVICE MODS"));
    let mods = crate::mods::service::installed();
    if mods.is_empty() {
        rows.push(Row::Info("Installed", "None: open a .djsmod file to add a service".into()));
    }
    rows.extend((0..mods.len().min(usize::from(u8::MAX))).map(|n| Row::ModService(n as u8)));
    rows
}

/// The "Video" page: the music videos, then how frames reach the screen.
fn video() -> Vec<Row> {
    vec![
        Row::Heading("MUSIC VIDEOS"),
        Row::Opt(Opt::ListenVis),
        Row::Opt(Opt::VideoLines),
        Row::Opt(Opt::VideoSmooth),
        Row::Opt(Opt::VideoBlend),
        Row::Opt(Opt::VideoRim),
        Row::Heading("DRAWING"),
        Row::Opt(Opt::Renderer),
        Row::Opt(Opt::Vsync),
        Row::Opt(Opt::FrameRate),
    ]
}

/// The "Pads & FX" page: each deck's sample banks and effect slots, picked as on the deck.
fn pads() -> Vec<Row> {
    let mut rows = Vec::new();
    for d in 0..2 {
        rows.push(Row::Heading(["DECK A SAMPLES", "DECK B SAMPLES"][d as usize]));
        rows.extend((0..crate::state::BANKS as u8).map(|b| Row::Pads(d, b)));
    }
    for d in 0..2 {
        rows.push(Row::Heading(["DECK A EFFECTS", "DECK B EFFECTS"][d as usize]));
        rows.extend((0..3).map(|slot| Row::Fx(d, slot)));
    }
    rows
}

/// The collection's health as rows: what was counted, and for each fault what it means.
pub fn health(h: crate::library::Health) -> Vec<Row> {
    let fault = |n: usize, none: &str, some: &str| if n == 0 { none.to_owned() } else { format!("{n} {some}") };
    vec![
        Row::Heading("HEALTH"),
        Row::Info("Tracks", h.tracks.to_string()),
        Row::Info("Same track twice", fault(h.twice, "None", "share a title and artist with another")),
        Row::Info("Lost from playlists and tags", fault(h.lost, "None", "point at files no longer found")),
        Row::Info("Without an artist", fault(h.nameless, "None", "named by their file alone")),
    ]
}

/// The controllers page: each device plugged in and the mapping it runs, Bluetooth, and vinyl control.
fn controllers(ports: &[(String, String)], known: usize) -> Vec<Row> {
    let mut rows = vec![Row::Heading("PLUGGED IN")];
    if ports.is_empty() {
        rows.push(Row::Info("No controller found", "Plug one in".into()));
    }
    rows.extend(ports.iter().enumerate().map(|(i, (name, runs))| Row::Device(i as u8, name.clone(), runs.clone())));
    rows.push(Row::Look);
    if cfg!(not(target_os = "ios")) {
        rows.push(Row::Opt(Opt::OpenOnPlug));
    }
    rows.push(Row::Heading("BLUETOOTH"));
    rows.push(Row::Opt(Opt::BleAuto));
    rows.push(Row::Action(Target::BleSearch, "Search for controllers".into()));
    rows.push(Row::Heading("VINYL CONTROL"));
    rows.extend([Opt::Vinyl, Opt::VinylRecord, Opt::VinylMode, Opt::VinylSwap].map(Row::Opt));
    rows.push(Row::Heading("MY MAPPINGS"));
    rows.push(Row::Action(Target::MapImport, "Import a mapping".into()));
    rows.push(Row::Info("Known controllers", known.to_string()));
    rows
}

/// Picking the mapping of the device `port`: Automatic, none, then every mapping by name.
pub fn mapping_rows(port: &str, auto: Option<String>, mappings: &[(String, String)], picked: Option<&str>) -> Vec<Row> {
    let mut rows =
        vec![Row::Heading("MAPPING"), Row::Bluetooth(port.to_owned(), "Pick what it runs".into()), Row::Picked];
    let auto = format!("Automatic ({})", auto.unwrap_or_else(|| "none matches".into()));
    rows.push(Row::Mapping(0, auto, picked.is_none()));
    rows.push(Row::Mapping(1, "None: not a controller".into(), picked == Some("")));
    let listed = mappings.iter().enumerate().take(usize::from(u16::MAX) - 2);
    rows.extend(
        listed.map(|(i, (name, file))| Row::Mapping(i as u16 + 2, name.clone(), picked == Some(file.as_str()))),
    );
    rows
}

pub fn page(
    n: usize,
    roots: &[std::path::PathBuf],
    rate: u32,
    device: &str,
    desk: (&[(String, String)], usize),
) -> Vec<Row> {
    let n = match n {
        4 => return controllers(desk.0, desk.1),
        VIDEO => return video(),
        PADS => return pads(),
        STREAMING => return streaming(),
        n if n > STREAMING => n - 4,
        n if n > 4 => n - 1,
        n => n,
    };
    match n {
        0 => vec![
            Row::Heading("SOUND"),
            Row::Info("Playing on", if device.is_empty() { "System default".into() } else { device.into() }),
            Row::Info("Running at", if rate > 0 { format!("{rate} Hz") } else { "No sound".into() }),
            Row::Opt(Opt::SampleRate),
            Row::Opt(Opt::Driver),
            Row::Opt(Opt::Buffer),
            Row::Opt(Opt::LowLatency),
            Row::Opt(Opt::Air),
            Row::Heading("SAVING SOUND"),
            Row::Opt(Opt::RecordFormat),
            Row::Opt(Opt::MixFormat),
            Row::Opt(Opt::SongFormat),
        ],
        1 => vec![
            Row::Heading("TEMPO"),
            Row::Opt(Opt::RateRange),
            Row::Opt(Opt::TempoUp),
            Row::Heading("PLAYING"),
            Row::Opt(Opt::CueMode),
            Row::Opt(Opt::VinylStop),
            Row::Opt(Opt::VinylSound),
            Row::Opt(Opt::SyncOnPlay),
            Row::Opt(Opt::EndWarning),
            Row::Opt(Opt::SkipNonMusic),
            Row::Opt(Opt::Sections),
            Row::Opt(Opt::Stems),
            Row::Heading("LAYOUT"),
            Row::Opt(Opt::FourDecks),
            Row::Heading("TEMPO AND KEY ON LOAD"),
            Row::Opt(Opt::TempoMatch),
            Row::Opt(Opt::KeyMatch),
            Row::Heading("LOADING"),
            Row::Opt(Opt::KeyLock),
            Row::Opt(Opt::Quantize),
            Row::Opt(Opt::Protect),
            Row::Opt(Opt::PflOnLoad),
            Row::Heading("AUTO RESET ON LOAD"),
            Row::Opt(Opt::ResetTempo),
            Row::Opt(Opt::ResetEq),
            Row::Opt(Opt::ResetGain),
            Row::Heading("LISTEN"),
            Row::Action(Target::Eq(crate::listen::equalizer::Tap::Open), "Equalizer".into()),
            Row::Opt(Opt::ListenMix),
            Row::Opt(Opt::FlowSetting),
            Row::Opt(Opt::FlowRide),
            Row::Opt(Opt::PartyMode),
            Row::Opt(Opt::HistoryYouTube),
            Row::Opt(Opt::HistorySpotify),
            Row::Opt(Opt::HistoryTidal),
            Row::Opt(Opt::HistorySoundCloud),
            Row::Opt(Opt::HistoryInstagram),
            Row::Opt(Opt::HistoryDeezer),
            Row::Opt(Opt::PartyMic),
            Row::Country(
                crate::flow::audience::chosen_country()
                    .map_or_else(|| "Auto".to_owned(), |c| crate::flow::audience::country_name(&c)),
            ),
            Row::Action(crate::state::Target::LastFmUser, {
                let user = crate::flow::history::lastfm_user();
                if user.is_empty() { "Last.fm username".into() } else { format!("Last.fm: {user}") }
            }),
            Row::Opt(Opt::ListenPause),
            Row::Opt(Opt::YieldSound),
        ],
        2 => vec![
            Row::Heading("CROSSFADER"),
            Row::Opt(Opt::FaderOn),
            Row::Opt(Opt::FaderCurve),
            Row::Opt(Opt::CutIn),
            Row::Opt(Opt::ReverseFader),
            Row::Heading("EQ"),
            Row::Opt(Opt::DeckEq),
            Row::Heading("LOUDNESS"),
            Row::Opt(Opt::AutoGain),
            Row::Opt(Opt::GainTarget),
        ],
        3 => {
            let mut v = Vec::with_capacity(64);
            for (heading, keys) in BINDS {
                v.push(Row::Heading(heading));
                v.extend(keys.iter().map(|&(k, _, what)| Row::Bind(k, what)));
            }
            v.push(Row::Unbind);
            for (heading, keys) in SHORTCUTS {
                v.push(Row::Heading(heading));
                v.extend(keys.iter().map(|&(k, what)| Row::Fixed(k, what)));
            }
            v
        }
        5 => {
            let (stems, small) = crate::small_cache::sizes();
            vec![
                Row::Heading("TEMPO"),
                Row::Opt(Opt::BpmRange),
                Row::Heading("STORAGE"),
                Row::Opt(Opt::KeepStems),
                Row::Opt(Opt::SaveSongs),
                Row::Opt(Opt::SaveLyrics),
                Row::Opt(Opt::WriteTags),
                Row::Opt(Opt::StemsCache),
                Row::Opt(Opt::StemsQuality),
                Row::Info(
                    "A 4-minute song's stems",
                    djsugar_engine::separation::keep()
                        .map_or_else(|| "not kept".into(), |k| format!("about {} MB", k.mb_per_song())),
                ),
                Row::Info(
                    "Stems",
                    match djsugar_engine::separation::cache_limit() {
                        0 => crate::small_cache::shown(stems),
                        l => format!("{} of {}", crate::small_cache::shown(stems), crate::small_cache::shown(l)),
                    },
                ),
                Row::Action(crate::state::Target::ClearStems, "Clear stems".into()),
                Row::Info("Song forms, tags and levels", crate::small_cache::shown(small)),
                Row::Action(crate::state::Target::ClearSmall, "Clear song data".into()),
                Row::Action(crate::state::Target::ExportJournal, "Export Flow's journal".into()),
            ]
        }
        6 => vec![
            Row::Heading("SKIN"),
            Row::SkinPick(0),
            Row::SkinPick(1),
            Row::SkinCard,
            Row::SkinActions,
            Row::Heading("SCREEN"),
            Row::Opt(Opt::UiScale),
            Row::Opt(Opt::LockRotation),
            #[cfg(any(target_os = "android", target_os = "ios"))]
            Row::Opt(Opt::Edges),
            Row::Opt(Opt::WaveLook),
            Row::Heading("MOTION AND TOUCH"),
            Row::Opt(Opt::Calm),
            #[cfg(any(target_os = "android", target_os = "ios"))]
            Row::Opt(Opt::Haptics),
            Row::Heading("KEYS"),
            Row::Opt(Opt::KeyNotation),
            Row::Heading("LYRICS"),
            Row::Opt(Opt::LyricsOnline),
            Row::Opt(Opt::LyricsByEar),
        ],
        4 => {
            let mut v = vec![Row::Heading("MUSIC FOLDERS")];
            if roots.is_empty() {
                v.push(Row::Info("No music folder", "Put tracks in Music or Download".into()));
            }
            v.extend(roots.iter().map(|r| Row::Info("Folder", r.display().to_string())));
            v.push(Row::Rescan);
            v.push(Row::Heading("MY FILES"));
            v.extend((0..crate::mods::folders::FOLDERS.len() as u8).map(Row::Folder));
            v.push(Row::Action(crate::state::Target::OwnImport, "Import a DJ Sugar file".into()));
            v
        }
        _ => vec![
            Row::Heading("DJ SUGAR"),
            Row::Updates,
            Row::Opt(Opt::AutoUpdate),
            Row::Action(Target::Open(crate::open::WEBSITE), "Website".into()),
            Row::Heading("THIS DEVICE"),
            Row::Opt(Opt::Log),
        ],
    }
}

/// An action's saved name, its shipped chord and what it does.
use crate::chord::Chord;
use crate::chord::Chord as C;
use crate::state::Key as Pressed;

type Binds = &'static [(char, Chord, &'static str)];

/// The keys that can be moved, by group. Each is the action's name as saved (for deck keys the key it first
/// shipped on), the chord it ships on as DJs know the keys, and what it does.
pub const BINDS: [(&str, Binds); 6] = [
    (
        "DECK A",
        &[
            ('d', C::char('z'), "Play or pause; Shift sets the cue"),
            ('f', C::char('a'), "Cue, plays while held; Shift stops at the cue"),
            ('1', C::char('q'), "Sync"),
            ('z', C::char('1'), "Hot cue 1; Alt hot cue 5, Shift clears"),
            ('x', C::char('2'), "Hot cue 2; Alt hot cue 6, Shift clears"),
            ('c', C::char('3'), "Hot cue 3; Alt hot cue 7, Shift clears"),
            ('v', C::char('4'), "Hot cue 4; Alt hot cue 8, Shift clears"),
            ('2', C::char('d'), "Loop in; Shift halves the loop"),
            ('3', C::char('f'), "Loop out; Shift loops 4 beats"),
            ('4', C::char('g'), "Loop on or off; Shift doubles the loop"),
            ('a', C::char('r'), "Beat jump back; Shift by one beat"),
            ('s', C::char('t'), "Beat jump forward; Shift by one beat"),
            ('P', C::char('w'), "Slower while held; Shift tempo down, Alt a small step"),
            ('Q', C::char('e'), "Faster while held; Shift tempo up, Alt a small step"),
            ('R', C::char('s'), "Censor while held; Shift plays backwards"),
            ('t', C::char('x'), "Headphones"),
            ('b', C::char('c'), "Low kill"),
        ],
    ),
    (
        "DECK B",
        &[
            ('l', C::char('n'), "Play or pause; Shift sets the cue"),
            (';', C::char('h'), "Cue, plays while held; Shift stops at the cue"),
            ('6', C::char('y'), "Sync"),
            ('m', C::char('6'), "Hot cue 1; Alt hot cue 5, Shift clears"),
            (',', C::char('7'), "Hot cue 2; Alt hot cue 6, Shift clears"),
            ('.', C::char('8'), "Hot cue 3; Alt hot cue 7, Shift clears"),
            ('/', C::char('9'), "Hot cue 4; Alt hot cue 8, Shift clears"),
            ('7', C::char('k'), "Loop in; Shift halves the loop"),
            ('8', C::char('l'), "Loop out; Shift loops 4 beats"),
            ('9', C::char(';'), "Loop on or off; Shift doubles the loop"),
            ('j', C::char('o'), "Beat jump back; Shift by one beat"),
            ('k', C::char('p'), "Beat jump forward; Shift by one beat"),
            ('S', C::char('u'), "Slower while held; Shift tempo down, Alt a small step"),
            ('T', C::char('i'), "Faster while held; Shift tempo up, Alt a small step"),
            ('U', C::char('j'), "Censor while held; Shift plays backwards"),
            ('y', C::char('m'), "Headphones"),
            ('n', C::char(','), "Low kill"),
        ],
    ),
    (
        "MIXER",
        &[
            ('g', C::char('['), "Crossfader a step left; Shift a small step"),
            ('h', C::char(']'), "Crossfader a step right; Shift a small step"),
            ('V', C::char('\\'), "Crossfader to the middle"),
        ],
    ),
    (
        "LIBRARY",
        &[
            ('L', C::on(Pressed::Left).shift(), "Load the selected track onto the left deck"),
            ('I', C::on(Pressed::Right).shift(), "Load the selected track onto the right deck"),
            ('J', C::on(Pressed::Left).shift().alt(), "Unload the left deck, when stopped"),
            ('M', C::on(Pressed::Right).shift().alt(), "Unload the right deck, when stopped"),
            ('F', C::char('f').ctrl(), "Search"),
            ('N', C::char('n').ctrl(), "New playlist"),
        ],
    ),
    (
        "APP",
        &[
            ('?', C::char('/').ctrl(), "These keys at a glance"),
            ('O', C::char(',').ctrl(), "Settings"),
            ('E', C::char('r').ctrl(), "Record; in the player, songs alike"),
            ('C', C::char('e').ctrl(), "Show or hide the effects"),
            ('W', C::char('=').ctrl(), "Zoom waveforms in"),
            ('X', C::char('-').ctrl(), "Zoom waveforms out"),
            ('Z', C::char('0').ctrl(), "Reset waveform zoom"),
            ('K', C::char('q').ctrl(), "Quit"),
        ],
    ),
    (
        "PAGES",
        &[
            ('A', C::char('1').ctrl(), "Decks"),
            ('B', C::char('2').ctrl(), "Waveforms"),
            ('D', C::char('3').ctrl(), "Player"),
            ('Y', C::char('4').ctrl(), "Effects"),
            ('G', C::char('5').ctrl(), "Streaming"),
            ('H', C::char('6').ctrl(), "Controllers"),
            ('5', C::char('7').ctrl(), "Prepare"),
            ('0', C::char('8').ctrl(), "Lighting"),
            ('-', C::char('9').ctrl(), "Create"),
            ('=', C::char('0').ctrl().alt(), "Games"),
        ],
    ),
];

/// The chord an action ships on; none for the names of actions the shipped map no longer has.
pub fn shipped(action: char) -> Option<Chord> {
    BINDS.iter().flat_map(|g| g.1.iter()).find(|k| k.0 == action).map(|k| k.1)
}

/// What an action does, as the keyboard page names it.
pub fn bind_name(action: char) -> &'static str {
    BINDS.iter().flat_map(|g| g.1.iter()).find(|k| k.0 == action).map_or("", |k| k.2)
}

/// The actions the DJ moved: each with the chord he put it on, or none where he took its key away.
pub type Bound = Vec<(char, Option<Chord>)>;

/// The chord an action is on now: one the DJ set wins, else the shipped one unless he put another action there.
pub fn key_of(binds: &[(char, Option<Chord>)], action: char) -> Option<Chord> {
    if let Some(b) = binds.iter().find(|b| b.0 == action) {
        return b.1;
    }
    shipped(action).filter(|&k| !binds.iter().any(|b| b.1 == Some(k)))
}

/// The action on `chord`: the DJ's own choice first, then the shipped map.
pub fn resolve(binds: &[(char, Option<Chord>)], chord: Chord) -> Option<char> {
    if let Some(b) = binds.iter().find(|b| b.1 == Some(chord)) {
        return Some(b.0);
    }
    let shipped = BINDS.iter().flat_map(|g| g.1.iter()).find(|k| k.1 == chord)?.0;
    (!binds.iter().any(|b| b.0 == shipped)).then_some(shipped)
}

/// What a press does: the action on its very chord, else a deck key's own Shift or Alt layer.
pub fn act(binds: &[(char, Option<Chord>)], chord: Chord) -> Option<char> {
    resolve(binds, chord).or_else(|| resolve(binds, chord.bare()?).filter(|&a| crate::state::keymap(a).is_some()))
}

/// Puts `action` onto `chord`; an action already there takes the chord given up, or none when `swap` is off.
pub fn rebind(binds: &mut Bound, action: char, chord: Chord, swap: bool) {
    let old = key_of(binds, action);
    if old == Some(chord) {
        return;
    }
    let holder = resolve(binds, chord).filter(|&h| h != action);
    let mut set = |action: char, to: Option<Chord>| {
        binds.retain(|b| b.0 != action);
        if shipped(action) != to {
            binds.push((action, to));
        }
    };
    set(action, Some(chord));
    if let Some(h) = holder {
        set(h, if swap { old } else { None });
    }
}

/// Takes an action's key away.
pub fn unbind(binds: &mut Bound, action: char) {
    binds.retain(|b| b.0 != action);
    if shipped(action).is_some() {
        binds.push((action, None));
    }
}

type Keys = &'static [(&'static str, &'static str)];

/// The keyboard shortcuts that stay where they are, as the keyboard page lists them.
pub const SHORTCUTS: [(&str, Keys); 5] = [
    (
        "DECKS",
        &[
            ("F5 / F10", "Key lock of deck A or B"),
            ("F4 / F9", "Deck C or D in place of A or B, with four decks"),
            ("Ctrl+Shift+1 to 4 / 6 to 9", "Clear a hot cue"),
            ("Shift+F12", "Auto mix"),
        ],
    ),
    (
        "LIBRARY",
        &[
            ("Up / Down", "Select; Page Up, Page Down, Home and End jump"),
            ("Enter", "Load the selected track"),
            ("Ctrl+O / Ctrl+Shift+O", "Load onto deck A or B"),
        ],
    ),
    (
        "PLAYER",
        &[
            ("Space or K", "Play or pause"),
            ("Left / Right", "Back or on 5 seconds"),
            ("J / L", "Back or on 10 seconds"),
            ("Ctrl+Left / Right", "Previous or next song"),
            ("Media keys", "Play, pause, previous and next"),
            ("C", "Lyrics"),
            ("F", "Music video full screen"),
        ],
    ),
    ("EDITING", &[("Ctrl+Z", "Undo, in Prepare"), ("Ctrl+Shift+Z or Ctrl+Y", "Redo")]),
    (
        "APP",
        &[
            ("? or F1", "These keys"),
            ("Tab / Shift+Tab", "Next or previous page"),
            ("Space", "Decks or player"),
            ("Ctrl+Alt+1 to 9 / 0", "Go to a page, as earlier versions had it"),
            ("Escape or Back", "Close the open menu"),
            ("Right click", "The menu a long press opens"),
            ("Ctrl+scroll", "Zoom a waveform"),
        ],
    ),
];

/// Saved values, one per option.
#[derive(Clone, Debug)]
pub struct Settings {
    values: [u8; OPTIONS.len()],
}

impl Default for Settings {
    fn default() -> Self {
        Settings { values: OPTIONS.map(|s| s.default) }
    }
}

/// The chosen BPM range, for analysis running away from the settings.
static BPM_RANGE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(3);

/// A detected grid folded into the chosen BPM range.
pub fn fold(g: sugar_analysis::Grid) -> sugar_analysis::Grid {
    let i = usize::from(BPM_RANGE.load(std::sync::atomic::Ordering::Relaxed));
    g.fold(BPM_RANGES[i.min(BPM_RANGES.len() - 1)])
}

impl Settings {
    pub fn load() -> Self {
        let text = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("settings.txt")).ok());
        let s = Self::parse(text.as_deref().unwrap_or(""));
        BPM_RANGE.store(s.get(Opt::BpmRange), std::sync::atomic::Ordering::Relaxed);
        s.ears();
        s.video();
        s.updates();
        s
    }

    /// Settings as saved in `text`, one `key=value` a line; a key not there keeps its default.
    fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            if let (Some(i), Ok(v)) = (OPTIONS.iter().position(|o| o.key == k), v.trim().parse()) {
                s.values[i] = v;
            } else if k == "video_lines"
                && let Ok(v) = v.trim().parse::<u8>()
            {
                // The old list was Auto, 360p to 1080p: the same picks sit two further on now.
                s.values[Opt::VideoLines as usize] = if v == 0 { 0 } else { v.min(4) + 2 };
            } else if k == "oled"
                && let Ok(v) = v.trim().parse::<u8>()
            {
                // The old OLED black switch is the True OLED skin now.
                s.values[Opt::Skin as usize] = v.min(1);
            }
        }
        s
    }

    /// The lyrics finder working ahead of the decks reads these from the first song on.
    fn ears(&self) {
        crate::lyrics::ears(self.on(Opt::LyricsOnline), self.on(Opt::LyricsByEar));
        crate::lyrics::save_timed(self.on(Opt::SaveLyrics));
    }

    /// The updater reads these: auto update, and whether models are used.
    pub fn updates(&self) {
        let models = self.on(Opt::Stems) || self.on(Opt::LyricsByEar);
        crate::update::prefs(self.on(Opt::AutoUpdate), models);
    }

    /// The video fetcher reads its limits from these.
    fn video(&self) {
        let cap = VIDEO_CAPS[usize::from(self.get(Opt::VideoLines)).min(VIDEO_CAPS.len() - 1)];
        crate::video::limit(cap, self.on(Opt::VideoSmooth));
    }

    /// The settings as written to the file, one `key=value` a line.
    fn text(&self) -> String {
        OPTIONS.iter().zip(self.values).map(|(o, v)| format!("{}={v}\n", o.key)).collect()
    }

    fn save(&self) {
        let Some(d) = crate::store::dir() else { return };
        let text = self.text();
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("settings.txt"), text);
    }

    pub fn get(&self, o: Opt) -> u8 {
        self.values[o as usize]
    }

    pub fn on(&self, o: Opt) -> bool {
        self.get(o) != 0
    }

    pub fn set(&mut self, o: Opt, v: u8) {
        self.values[o as usize] = v;
        if o == Opt::BpmRange {
            BPM_RANGE.store(v, std::sync::atomic::Ordering::Relaxed);
        }
        if matches!(o, Opt::LyricsOnline | Opt::LyricsByEar | Opt::SaveLyrics) {
            self.ears();
        }
        if matches!(o, Opt::VideoLines | Opt::VideoSmooth) {
            self.video();
        }
        if matches!(o, Opt::AutoUpdate | Opt::Stems | Opt::LyricsByEar) {
            self.updates();
        }
        self.save();
    }

    pub fn curve(&self) -> sugar_engine::Curve {
        use sugar_engine::Curve;
        if !self.on(Opt::FaderOn) {
            return Curve::Off;
        }
        match self.get(Opt::FaderCurve) {
            1 => Curve::Linear,
            2 => Curve::Cut(CUT_INS[usize::from(self.get(Opt::CutIn)).min(CUT_INS.len() - 1)]),
            _ => Curve::Smooth,
        }
    }

    pub fn gain_target(&self) -> f32 {
        GAIN_TARGETS[usize::from(self.get(Opt::GainTarget)).min(GAIN_TARGETS.len() - 1)]
    }

    pub fn ui_scale(&self) -> f32 {
        UI_SCALES[usize::from(self.get(Opt::UiScale)).min(UI_SCALES.len() - 1)]
    }

    /// The headphones' blend and split, as the mixer takes them.
    pub fn phones(&self) -> (f32, bool) {
        (CUE_MIXES[usize::from(self.get(Opt::CueMix)).min(CUE_MIXES.len() - 1)], self.on(Opt::SplitCue))
    }

    /// The mic's ducking mode and depth, as the mixer takes them.
    pub fn ducking(&self) -> (u8, f32) {
        (self.get(Opt::Ducking).min(2), DUCK_DEPTHS[usize::from(self.get(Opt::DuckDepth)).min(DUCK_DEPTHS.len() - 1)])
    }

    /// Seconds before a track's end that its deck warns; 0 is off.
    pub fn end_warning(&self) -> u32 {
        END_WARNINGS[usize::from(self.get(Opt::EndWarning)).min(END_WARNINGS.len() - 1)]
    }

    /// How separated stems are kept, if they are.
    pub fn stems_kept(&self) -> Option<djsugar_engine::separation::KeepAs> {
        let all = djsugar_engine::separation::KeepAs::ALL;
        self.on(Opt::KeepStems).then(|| all[usize::from(self.get(Opt::StemsQuality)).min(all.len() - 1)])
    }

    /// Whether a setting has no say while another is off: shown faded, and taps on it do nothing.
    pub fn greyed(&self, o: Opt) -> bool {
        let flow = matches!(
            o,
            Opt::FlowSetting
                | Opt::FlowRide
                | Opt::PartyMode
                | Opt::PartyMic
                | Opt::HistoryYouTube
                | Opt::HistorySpotify
                | Opt::HistoryTidal
                | Opt::HistorySoundCloud
                | Opt::HistoryInstagram
                | Opt::HistoryDeezer
        );
        (matches!(o, Opt::StemsCache | Opt::StemsQuality) && !self.on(Opt::KeepStems))
            || (flow && self.get(Opt::ListenMix) != LISTEN_FLOW)
            || (o == Opt::PartyMic && !self.on(Opt::PartyMode))
    }

    /// The stems cache limit picked, in bytes; 0 keeps all.
    pub fn stems_cache(&self) -> u64 {
        STEMS_CACHES[usize::from(self.get(Opt::StemsCache)).min(STEMS_CACHES.len() - 1)] << 20
    }

    pub fn rate_range(&self) -> f64 {
        RATE_RANGES[usize::from(self.get(Opt::RateRange)).min(RATE_RANGES.len() - 1)]
    }

    /// A key as the DJ chose to read keys.
    pub fn key(&self, k: Key) -> String {
        let mut out = String::new();
        self.write_key(&mut out, k);
        out
    }

    /// A key as the DJ chose to read keys, written into `out` so a painted frame makes no string of it.
    pub fn write_key(&self, out: &mut impl std::fmt::Write, k: Key) {
        const SHARPS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
        const FLATS: [&str; 12] = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"];
        let m = if k.minor { "m" } else { "" };
        let _ = match self.get(Opt::KeyNotation) {
            1 => {
                // Open Key counts from C major as 1d, a fifth a step, as Camelot does from B.
                let n = (k.camelot_number() + 4) % 12 + 1;
                write!(out, "{n}{}", if k.minor { 'm' } else { 'd' })
            }
            2 => write!(out, "{}{m}", SHARPS[usize::from(k.tonic) % 12]),
            3 => write!(out, "{}{m}", FLATS[usize::from(k.tonic) % 12]),
            _ => write!(out, "{}{}", k.camelot_number(), if k.minor { 'A' } else { 'B' }),
        };
    }
}

/// The output device picked in the settings, by name; empty for the system's default.
pub fn output_device() -> String {
    crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("output_device")).ok()).unwrap_or_default()
}

/// Keeps `name` as the output device for the next start; empty for the system's default.
pub fn set_output_device(name: &str) {
    if let Some(d) = crate::store::dir() {
        let _ = std::fs::write(d.join("output_device"), name);
    }
}

/// One output as kept: the mix it plays, its device (empty for the system's), the channel pair, and how
/// long it is held back in seconds so all are heard together.
#[derive(Clone, Debug, PartialEq)]
pub struct Out {
    pub role: djsugar_engine::Role,
    pub device: String,
    pub pair: u16,
    pub hold: f64,
}

/// The outputs as kept, the main mix first.
pub fn outputs() -> Vec<Out> {
    let text = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("outputs")).ok()).unwrap_or_default();
    parse_outputs(&text, &output_device())
}

fn parse_outputs(text: &str, main: &str) -> Vec<Out> {
    use djsugar_engine::Role;
    let mut v: Vec<Out> = text
        .lines()
        .filter_map(|l| {
            let mut f = l.splitn(4, '\t');
            let role = Role::from_name(f.next()?)?;
            let pair = f.next()?.parse().ok()?;
            let hold = f.next()?.parse().ok()?;
            Some(Out { role, pair, hold, device: f.next()?.to_owned() })
        })
        .collect();
    if v.first().map(|o| o.role) != Some(Role::Master) {
        v.retain(|o| o.role != Role::Master);
        v.insert(0, Out { role: Role::Master, device: main.to_owned(), pair: 0, hold: 0.0 });
    }
    v.truncate(16);
    v
}

/// Keeps `outs` as the outputs.
pub fn set_outputs(outs: &[Out]) {
    let text: String =
        outs.iter().map(|o| format!("{}\t{}\t{}\t{}\n", o.role.name(), o.pair, o.hold, o.device)).collect();
    if let Some(d) = crate::store::dir() {
        let _ = std::fs::write(d.join("outputs"), text);
    }
    if let Some(main) = outs.first() {
        set_output_device(&main.device);
    }
}

/// The device whose crystal the other outputs follow, if one was picked; else it is picked for them.
pub fn clock_output() -> Option<String> {
    crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("audio_clock")).ok())
}

/// Keeps `name` as the device the others follow; `None` lets it be picked.
pub fn set_clock_output(name: Option<&str>) {
    let Some(d) = crate::store::dir() else { return };
    let _ = match name {
        Some(n) => std::fs::write(d.join("audio_clock"), n),
        None => std::fs::remove_file(d.join("audio_clock")),
    };
}

/// The hold-back last found for the device called `name` heard through codec `class` ([`codec_class`]), else
/// through any: a speaker heard again is lined up without a microphone.
pub fn known_hold(name: &str, class: Option<u32>) -> Option<f64> {
    let text = crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("device_holds")).ok())?;
    hold_in(&text, name, class)
}

/// A Bluetooth codec as the delay it is heard after, in steps of 25 ms: SBC, AAC, aptX, LDAC and LC3 each sit in
/// their own, so a hold-back is kept for each a speaker switches between.
pub fn codec_class(reported: Option<f64>) -> Option<u32> {
    reported.map(|r| (r.max(0.0) / 0.025).round() as u32)
}

/// One kept hold-back's line: hold-back, device and codec class.
fn hold_line(l: &str) -> Option<(f64, &str, Option<u32>)> {
    let mut f = l.splitn(3, '\t');
    let hold = f.next()?.parse().ok()?;
    Some((hold, f.next()?, f.next().and_then(|c| c.parse().ok())))
}

fn hold_in(text: &str, name: &str, class: Option<u32>) -> Option<f64> {
    let of_device: Vec<_> = text.lines().filter_map(hold_line).filter(|l| l.1 == name).collect();
    let exact = of_device.iter().find(|l| class.is_some() && l.2 == class);
    exact.or(of_device.last()).map(|l| l.0)
}

/// `old` with `outs`' hold-backs in place of what it kept for the same device and codec class.
fn holds_with(old: &str, outs: &[Out], classes: &[Option<u32>]) -> String {
    let class = |i: usize| classes.get(i).copied().flatten();
    let mut lines: Vec<String> = old
        .lines()
        .filter(|l| {
            hold_line(l).is_some_and(|(_, n, c)| outs.iter().enumerate().all(|(i, o)| o.device != n || class(i) != c))
        })
        .map(str::to_owned)
        .collect();
    lines.extend(outs.iter().enumerate().map(|(i, o)| match class(i) {
        Some(c) => format!("{}\t{}\t{c}", o.hold, o.device),
        None => format!("{}\t{}", o.hold, o.device),
    }));
    lines.join("\n")
}

/// Keeps each of `outs`' hold-back by its device's name and the codec class it is heard through.
pub fn remember_holds(outs: &[Out], classes: &[Option<u32>]) {
    let Some(dir) = crate::store::dir() else { return };
    let old = std::fs::read_to_string(dir.join("device_holds")).unwrap_or_default();
    let _ = std::fs::write(dir.join("device_holds"), holds_with(&old, outs, classes));
}

/// Whether the DJ's headphones are lined up with the mains too; by default they are not held back, so the cue
/// is heard as soon as can be.
pub fn cue_aligned() -> bool {
    crate::store::dir().is_some_and(|d| d.join("cue_aligned").exists())
}

/// Keeps whether the headphones are lined up with the mains.
pub fn set_cue_aligned(on: bool) {
    let Some(d) = crate::store::dir() else { return };
    let _ = if on { std::fs::write(d.join("cue_aligned"), "") } else { std::fs::remove_file(d.join("cue_aligned")) };
}

/// The microphone's device: `None` off, empty the system's.
pub fn mic_device() -> Option<String> {
    crate::store::dir().and_then(|d| std::fs::read_to_string(d.join("mic_device")).ok())
}

/// Keeps the microphone's device.
pub fn set_mic_device(name: Option<&str>) {
    if let Some(d) = crate::store::dir() {
        let path = d.join("mic_device");
        let _ = match name {
            Some(n) => std::fs::write(path, n),
            None => std::fs::remove_file(path),
        };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_old_oled_black_switch_comes_back_as_the_true_oled_skin() {
        assert_eq!(super::Settings::parse("oled=1\n").get(super::Opt::Skin), 1);
        assert_eq!(super::Settings::parse("oled=0\n").get(super::Opt::Skin), 0);
        let skin = super::Settings::parse("skin=1\n").get(super::Opt::Skin);
        assert_eq!(super::SKINS[usize::from(skin)], "True OLED");
    }

    #[test]
    fn settings_saved_with_the_old_skin_menu_still_wear_true_oled() {
        let old = super::Settings::parse("skin=1\n");
        let root = crate::skin::store::tests::folder_for("old-menu");
        let skins = crate::skin::store::Skins::load(Some(root.clone()), old.get(super::Opt::Skin) == 1);
        assert_eq!((skins.dj.id.as_str(), skins.player.id.as_str()), ("oled", "oled"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn outputs_read_back_with_the_main_first() {
        use djsugar_engine::Role;
        let outs = super::parse_outputs("headphones\t1\t0.25\tUSB card\nnonsense\nbooth\t0\t0\tSpeaker\tx\n", "BT");
        assert_eq!(outs.len(), 3);
        assert_eq!((outs[0].role, outs[0].device.as_str()), (Role::Master, "BT"));
        assert_eq!((outs[1].role, outs[1].pair, outs[1].hold), (Role::Headphones, 1, 0.25));
        assert_eq!(outs[2].device, "Speaker\tx");
    }

    #[test]
    fn every_timecode_is_offered() {
        assert_eq!(super::RECORDS.len(), djsugar_engine::timecode::FORMATS.len());
    }

    #[test]
    fn a_moved_key_swaps_with_the_action_it_lands_on_and_goes_back() {
        let k = Chord::char;
        let mut binds = Vec::new();
        super::rebind(&mut binds, 'd', k('v'), true);
        assert_eq!(super::resolve(&binds, k('v')), Some('d'));
        assert_eq!(super::resolve(&binds, k('z')), None);
        super::rebind(&mut binds, 'f', k('v'), true);
        assert_eq!(super::resolve(&binds, k('v')), Some('f'));
        assert_eq!(super::resolve(&binds, k('a')), Some('d'));
        super::rebind(&mut binds, 'l', k('h'), true);
        assert_eq!((super::key_of(&binds, 'l'), super::key_of(&binds, ';')), (Some(k('h')), Some(k('n'))));
        super::rebind(&mut binds, 'l', k('n'), true);
        super::rebind(&mut binds, 'f', k('a'), true);
        super::rebind(&mut binds, 'd', k('z'), true);
        assert!(binds.is_empty(), "{binds:?}");
    }

    #[test]
    fn a_chord_taken_without_a_swap_leaves_the_other_action_keyless() {
        let mut binds = Vec::new();
        super::rebind(&mut binds, 'd', Chord::char('f').ctrl(), false);
        assert_eq!(super::resolve(&binds, Chord::char('f').ctrl()), Some('d'), "Ctrl+F now plays deck A");
        assert_eq!(super::key_of(&binds, 'F'), None, "and search has no key");
        assert_eq!(super::resolve(&binds, Chord::char('z')), None, "nor is play left on Z");
        super::unbind(&mut binds, 'd');
        assert_eq!(super::key_of(&binds, 'd'), None);
        assert_eq!(super::act(&binds, Chord::char('z').shift()), None);
    }

    #[test]
    fn every_shipped_key_reaches_one_action_and_no_two_share_one() {
        let all: Vec<(char, Chord)> = super::BINDS.iter().flat_map(|g| g.1.iter().map(|k| (k.0, k.1))).collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert!(a.0 != b.0 && a.1 != b.1, "{a:?} and {b:?} clash");
            }
            assert_eq!(super::resolve(&[], a.1), Some(a.0), "{a:?}");
            assert_eq!(super::key_of(&[], a.0), Some(a.1));
            assert!(!a.1.reserved(a.0 == 'K'), "{a:?} is the system's");
        }
        // The player's own keys are its alone: the deck keys do nothing there.
        for (_, keys) in SHORTCUTS.iter().filter(|g| g.0 != "PLAYER") {
            for (fixed, _) in keys.iter() {
                let moved = all.iter().any(|a| a.1.shown().eq_ignore_ascii_case(fixed));
                assert!(!moved, "{fixed} is listed as fixed and as movable");
            }
        }
    }

    #[test]
    fn a_key_set_under_the_earlier_map_still_wins() {
        let k = |c| Some(Chord::char(c));
        // Saved before this map: play on deck A put on P, and the headphones of deck A on Q.
        let binds = [('d', k('p')), ('t', k('q'))];
        assert_eq!(super::resolve(&binds, Chord::char('p')), Some('d'));
        assert_eq!(super::resolve(&binds, Chord::char('q')), Some('t'));
        assert_eq!(super::key_of(&binds, 'd'), k('p'));
        assert_eq!(super::key_of(&binds, 't'), k('q'));
        assert_eq!(super::key_of(&binds, 'k'), None, "the beat jump shipped on P gives way to the DJ's own choice");
        assert_eq!(super::key_of(&binds, '1'), None, "and so does sync, shipped on Q");
        assert_eq!(super::resolve(&binds, Chord::char('z')), None, "play is not on its new key as well");
        assert_eq!(super::act(&binds, Chord::char('p').shift()), Some('d'), "Shift with P is play's own layer");
        // Moving the one that gave way puts it back without losing what he set.
        let mut binds = binds.to_vec();
        super::rebind(&mut binds, '1', Chord::char('b'), true);
        assert_eq!(
            (super::resolve(&binds, Chord::char('b')), super::resolve(&binds, Chord::char('q'))),
            (Some('1'), Some('t'))
        );
    }

    use super::*;

    #[test]
    fn a_speaker_keeps_a_hold_back_for_each_codec_it_plays_through() {
        let out = |hold| Out { role: djsugar_engine::Role::Master, device: "JBL Flip".into(), pair: 0, hold };
        let (sbc, ll) = (codec_class(Some(0.205)), codec_class(Some(0.041)));
        assert_ne!(sbc, ll);
        let text = holds_with("0.1\tJBL Flip\n0.02\tPhone speaker", &[out(0.0)], &[sbc]);
        let text = holds_with(&text, &[out(0.165)], &[ll]);
        let text = holds_with(&text, &[out(0.002)], &[sbc]);
        assert_eq!(hold_in(&text, "JBL Flip", sbc), Some(0.002));
        assert_eq!(hold_in(&text, "JBL Flip", ll), Some(0.165));
        // A codec never timed takes the speaker's last hold-back; another device keeps its own.
        assert_eq!(hold_in(&text, "JBL Flip", codec_class(Some(0.3))), Some(0.002));
        assert_eq!(hold_in(&text, "Phone speaker", None), Some(0.02));
        assert_eq!(text.lines().count(), 4, "{text}");
    }

    #[test]
    fn options_sit_at_their_own_place() {
        for (i, o) in OPTIONS.iter().enumerate() {
            assert_eq!(o.opt as usize, i, "{}", o.key);
        }
    }

    #[test]
    fn the_frame_around_videos_is_off_until_turned_on_and_is_kept() {
        // Settings saved before it was offered have no line for it: off.
        assert!(!Settings::parse("video_smooth=1\n").on(Opt::VideoRim));
        assert!(!Settings::default().on(Opt::VideoRim));
        let mut s = Settings::default();
        s.values[Opt::VideoRim as usize] = 1;
        assert!(Settings::parse(&s.text()).on(Opt::VideoRim));
        assert!(page(VIDEO, &[], 0, "", (&[], 0)).iter().any(|r| matches!(r, Row::Opt(Opt::VideoRim))));
    }

    #[test]
    fn opening_at_a_plug_is_off_until_turned_on_and_offered_with_the_controllers() {
        assert!(!Settings::default().on(Opt::OpenOnPlug));
        assert!(!Settings::parse("ble_auto=1\n").on(Opt::OpenOnPlug));
        let rows = controllers(&[], 0);
        assert!(rows.iter().any(|r| matches!(r, Row::Opt(Opt::OpenOnPlug))));
    }

    #[test]
    fn options_are_in_enum_order() {
        for (i, o) in OPTIONS.iter().enumerate() {
            assert_eq!(o.opt as usize, i);
        }
    }

    #[test]
    fn saving_songs_and_lyrics_is_on_by_default_under_analysis_storage() {
        let rows = page(6, &[], 0, "", (&[], 0));
        let has = |o| rows.iter().any(|r| matches!(r, Row::Opt(x) if *x == o));
        assert_eq!(PAGES[6], "Analysis");
        assert!(has(Opt::SaveSongs) && has(Opt::SaveLyrics));
        assert!(Settings::default().on(Opt::SaveSongs) && Settings::default().on(Opt::SaveLyrics));
    }

    #[test]
    fn about_shows_updates_and_the_website_but_no_audio_output() {
        let rows = page(ABOUT, &[], 48_000, "", (&[], 0));
        assert!(rows.iter().any(|r| matches!(r, Row::Opt(Opt::AutoUpdate))));
        assert!(!rows.iter().any(|r| matches!(r, Row::Info(..))), "no Audio output line");
        let site = rows.iter().find_map(|r| match r {
            Row::Action(Target::Open(n), label) if label == "Website" => Some(*n),
            _ => None,
        });
        assert_eq!(site.and_then(crate::open::link), Some("https://winnerspiros.github.io/djsugar/"));
    }

    #[test]
    fn an_old_silent_updates_setting_loads_and_is_let_go() {
        let s = Settings::parse("silent_updates=1\nauto_update=0\n");
        assert!(!s.on(Opt::AutoUpdate));
        assert_eq!(s.values, Settings::parse("auto_update=0\n").values);
    }

    #[test]
    fn video_options_live_on_their_own_page() {
        let opts = |n| {
            page(n, &[], 0, "", (&[], 0))
                .into_iter()
                .filter_map(|r| if let Row::Opt(o) = r { Some(o) } else { None })
                .collect::<Vec<_>>()
        };
        assert_eq!(PAGES[VIDEO], "Video");
        assert_eq!((PAGES[PADS], PAGES[ABOUT]), ("Pads & FX", "About"));
        let look = opts(7);
        assert!(look.contains(&Opt::UiScale) && !look.contains(&Opt::Renderer) && !look.contains(&Opt::ListenVis));
        assert!(opts(VIDEO).contains(&Opt::Renderer) && opts(VIDEO).contains(&Opt::VideoLines));
        assert!(opts(ABOUT).contains(&Opt::Log));
        // Only screens with bars, cutouts and rounded corners offer to keep clear of them.
        assert_eq!(look.contains(&Opt::Edges), cfg!(any(target_os = "android", target_os = "ios")));
        assert!(!opts(VIDEO).contains(&Opt::Edges));
        assert!(opts(VIDEO).contains(&Opt::FrameRate) && FRAME_CAPS.len() == FRAME_RATES.len());
    }

    #[test]
    fn curves_follow_the_switches() {
        use sugar_engine::Curve;
        let mut s = Settings::default();
        assert_eq!(s.curve(), Curve::Smooth);
        s.values[Opt::FaderCurve as usize] = 2;
        s.values[Opt::CutIn as usize] = 2;
        assert_eq!(s.curve(), Curve::Cut(0.02));
        s.values[Opt::FaderOn as usize] = 0;
        assert_eq!(s.curve(), Curve::Off);
    }

    #[test]
    fn tempos_fold_into_the_range() {
        let g = |bpm| sugar_analysis::Grid { bpm, first_beat: 0.0 };
        assert_eq!(g(65.0).fold(BPM_RANGES[3]).bpm, 130.0);
        assert_eq!(g(200.0).fold(BPM_RANGES[3]).bpm, 100.0);
        assert_eq!(g(174.0).fold(BPM_RANGES[1]).bpm, 87.0);
    }

    #[test]
    fn keys_read_in_each_notation() {
        let mut s = Settings::default();
        let a_minor = Key { tonic: 9, minor: true };
        let c_major = Key { tonic: 0, minor: false };
        assert_eq!(s.key(a_minor), "8A");
        assert_eq!(s.key(c_major), "8B");
        s.values[Opt::KeyNotation as usize] = 1;
        assert_eq!(s.key(a_minor), "1m");
        assert_eq!(s.key(c_major), "1d");
        s.values[Opt::KeyNotation as usize] = 3;
        assert_eq!(s.key(Key { tonic: 10, minor: true }), "Bbm");
    }
}
