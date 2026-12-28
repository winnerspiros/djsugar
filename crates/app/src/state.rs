use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use crate::bridge::Bridge as Control;

#[cfg(test)]
mod flow_set;
mod karaoke;
use sugar_engine::{Command, DECKS, FxSet, Telemetry, Track};
use sugar_layout::Rect;

use crate::library::{self, Entry, Source};
use sugar_engine::station::{Release, Scene, Set};

include!(concat!(env!("OUT_DIR"), "/samples.rs"));

pub type Reader = fn(&str) -> Option<Vec<u8>>;

const OVERVIEW: usize = 1024;
pub const DETAIL_FRAMES: usize = 256;
/// From one row of Automix's list to the next, in points.
pub const QUEUE_ROW: f32 = 38.0;

/// The row of Automix's list at height `y`, of `shown` rows from `top` down.
pub fn queue_slot(top: f32, shown: usize, y: f32) -> usize {
    (((y - top) / QUEUE_ROW).floor().max(0.0) as usize).min(shown.saturating_sub(1))
}

/// How long the app, hidden, has nothing playing before it lets the sound's device go.
const REST: std::time::Duration = std::time::Duration::from_secs(20);
/// The first ticks, which find most to do once, have each stage that takes long told by name.
const START_TICKS: u8 = 12;
/// One tick of a control's glide home: `gap` (its distance when the glide began) covered in a bar, `step` the
/// share of a bar this tick is; never past home.
fn home_glide(v: f64, home: f64, gap: f64, step: f64) -> f64 {
    let most = gap.max(1e-3) * step.max(0.0);
    v + (home - v).clamp(-most, most)
}

/// Seconds of sound stems are made in a second before any was measured here, a phone's NPU at its budget.
const STEMS_PACE: f32 = 3.0;

/// A plan asked of Flow: both songs and what is known of them, owned, to be made off the screen's thread.
struct FlowAsk {
    a: crate::flow::Aura,
    b: crate::flow::Aura,
    at: Option<f64>,
    seed: u64,
    last: Option<crate::flow::Kind>,
    lyrics: [Option<crate::flow::lyrics::Index>; 2],
    rarity: crate::flow::lyrics::Rarity,
    tags: [Vec<crate::flow::meta::Tag>; 2],
    embedding: [Option<Vec<f32>>; 2],
    pick: Option<f32>,
    cue: Option<(u8, f64)>,
    sound: [Option<std::sync::Arc<crate::flow::sound::Spectra>>; 2],
    structure: [Option<crate::flow::structure::Structure>; 2],
    chroma: Vec<[f32; 12]>,
    crowd: [crate::flow::audience::Crowd; 2],
    played: crate::flow::timing::Played,
    stems_pace: Option<f64>,
}

impl FlowAsk {
    fn run(&self) -> crate::flow::Plan {
        let a = &self.a;
        let pads = Some(crate::flow::pads::Song {
            bpm: a.bpm,
            first: a.first,
            key: a.key,
            chroma: &self.chroma,
            low: &[],
            mid: &[],
            high: &[],
        });
        let known = crate::flow::Known {
            lyrics: [self.lyrics[0].as_ref(), self.lyrics[1].as_ref()],
            rarity: Some(&self.rarity),
            tags: [&self.tags[0][..], &self.tags[1][..]],
            embedding: [self.embedding[0].as_deref(), self.embedding[1].as_deref()],
            pick: self.pick,
            cue: self.cue,
            sound: [self.sound[0].as_deref(), self.sound[1].as_deref()],
            structure: [self.structure[0].as_ref(), self.structure[1].as_ref()],
            pads,
            crowd: self.crowd,
            played: self.played,
            stems_pace: self.stems_pace,
        };
        match self.at {
            Some(at) => crate::flow::quick(a, &self.b, at, self.last, self.seed, &known),
            None => crate::flow::plan(a, &self.b, self.last, self.seed, &known),
        }
    }
}

/// A plan being made on a worker: the decks' load numbers it is for, and where it comes back.
struct FlowAsking {
    pair: (u64, u64),
    on: [(f32, f64); 2],
    heard: [u64; 2],
    next: usize,
    /// A hand pick's short mix: the mix waits for it rather than start on no plan.
    quick: bool,
    rx: std::sync::mpsc::Receiver<(crate::flow::Plan, u128)>,
    titles: (String, String),
    bpm: (f64, f64),
    lufs: (Option<f32>, Option<f32>),
    /// The songs as heard when asked, kept with the plan it brings.
    auras: Box<(crate::flow::Aura, crate::flow::Aura)>,
}

/// Seconds apart a deck's stops on one load are told as one.
const STOP_SAID_NEAR: f64 = 2.0;

/// How long a play or pause asked of a deck outlasts the engine's word against it.
const PLAY_TOLD_WITHIN: std::time::Duration = std::time::Duration::from_secs(1);

/// A play or pause asked holds until the engine tells of it: its stale word flipped the button and read as
/// a deck stopped at 0.0 s the moment a mix played it.
fn hold_asked(asked: &mut [Option<(bool, std::time::Instant)>; DECKS], decks: &mut [sugar_engine::DeckState]) {
    for (ask, t) in asked.iter_mut().zip(decks) {
        let Some((on, at)) = *ask else { continue };
        if t.playing == on || crate::clock::elapsed(at) > PLAY_TOLD_WITHIN {
            *ask = None;
        } else {
            t.playing = on;
        }
    }
}

/// A stage of a tick at start taking this long or longer is told in the log.
const START_STAGE: std::time::Duration = std::time::Duration::from_millis(20);

#[cfg(test)]
thread_local! {
    /// The stages of this thread's last tick and how long each took.
    static TOOK: std::cell::RefCell<Vec<(&'static str, std::time::Duration)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Times the stages of one tick while the app comes up, and tells the slow ones.
struct Laps {
    on: bool,
    began: std::time::Instant,
    slowest: (&'static str, std::time::Duration),
    #[cfg(test)]
    took: Vec<(&'static str, std::time::Duration)>,
    at: std::time::Instant,
}

impl Laps {
    fn new(on: bool) -> Self {
        Self {
            on,
            began: std::time::Instant::now(),
            slowest: ("", std::time::Duration::ZERO),
            at: std::time::Instant::now(),
            #[cfg(test)]
            took: Vec::new(),
        }
    }

    fn lap(&mut self, stage: &'static str) {
        let now = std::time::Instant::now();
        if now - self.at > self.slowest.1 {
            self.slowest = (stage, now - self.at);
        }
        if !self.on {
            self.at = now;
            return;
        }
        #[cfg(test)]
        self.took.push((stage, now - self.at));
        if now - self.at >= START_STAGE {
            crate::log::note(&format!("start: {stage} took {} ms on the screen's thread", (now - self.at).as_millis()));
        }
        self.at = now;
    }
}

impl Drop for Laps {
    /// A tick that held the screen's thread past a frame says which of its stages took longest, at most once a second.
    fn drop(&mut self) {
        static SAID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let took = self.began.elapsed();
        if took < SLOW_FRAME || cfg!(test) {
            return;
        }
        static FROM: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let secs = FROM.get_or_init(std::time::Instant::now).elapsed().as_secs() + 1;
        if SAID.swap(secs, std::sync::atomic::Ordering::Relaxed) == secs {
            return;
        }
        crate::log::note(&format!(
            "the screen's thread took {} ms over one tick, most in {} ({} ms)",
            took.as_millis(),
            self.slowest.0,
            self.slowest.1.as_millis()
        ));
    }
}

/// A tick longer than a frame at 60 Hz.
const SLOW_FRAME: std::time::Duration = std::time::Duration::from_millis(16);

/// The view switch fade, as long as the reference's reflow transition.
pub const VIEW_FADE: std::time::Duration = std::time::Duration::from_millis(150);
const TAP: f32 = 8.0;
/// Shown while a rescan the DJ asked for looks through the music folders.
const LOOKING: &str = "Looking for new tracks";
/// The longest a refresh waits on the music folders.
const SCAN_WAIT: std::time::Duration = std::time::Duration::from_secs(45);
/// A tap on the online song already coming, within this, is the same ask: it is not fetched again.
const ASKED_AGAIN: std::time::Duration = std::time::Duration::from_secs(5);
/// Seconds of track one turn of a platter is: a record at 33 1/3.
const TURN_SECONDS: f64 = 1.8;
/// A finger on a platter that has not moved for this long, in seconds, holds the record still.
const JOG_STILL: f64 = 0.04;
/// The waveforms' zoom as kept on disk, within its ends; anything unreadable is the default.
fn zoom_read(text: &str) -> f32 {
    let z = text.trim().parse::<f32>().ok().filter(|z| z.is_finite());
    z.map_or(0.0, |z| z.clamp(-WAVE_ZOOM_ENDS, WAVE_ZOOM_ENDS))
}

/// How long after the last wheel step a wheel stays with what it began on, so it never drifts onto a deck.
const WHEEL_LATCH: f64 = 0.35;
/// How much a wheel notch on a playing deck's waveform pulls its tempo, as a hand on a platter's rim does.
const WHEEL_BEND: f64 = 0.04;
/// How long a wheel's pull lasts after its last notch.
const WHEEL_BEND_HOLD: f64 = 0.15;
/// How long a wheel notch takes to carry a stopped deck's waveform to its beat, in seconds: quick, yet seen.
const WHEEL_GLIDE: f64 = 0.1;
/// The waveform zoom a wheel notch with Ctrl makes, in doublings.
const WHEEL_ZOOM: f32 = 0.25;
/// The closest and the farthest the waveforms zoom, in doublings from the default.
const WAVE_ZOOM_ENDS: f32 = 3.0;
/// A waveform let go faster than this, in pixels a second, carries on and settles.
const FLICK: f64 = 600.0;
/// How quickly a flicked waveform settles, in seconds.
const COAST_TAU: f64 = 0.18;
/// How many steps a wheel takes across the whole song's overview.
const OVERVIEW_STEPS: f64 = 64.0;
/// How long the tempo takes to glide back to the track's own.
const GLIDE: std::time::Duration = std::time::Duration::from_millis(1200);
/// The level a sampler sound plays at.
const SAMPLE_GAIN: f32 = 0.9;
/// The beat steps a delay control holds on through the first half of its travel; the second half is free time.
pub const DELAY_BEATS: [f64; 6] = [0.0, 0.0625, 0.125, 0.25, 0.5, 1.0];
/// The free time at the far end of a delay control, in milliseconds.
pub const DELAY_MS: f64 = 500.0;

/// A delay control's place (0 to 1) as beats of the grid or free milliseconds: the first half steps through
/// [`DELAY_BEATS`], the second runs from no time to [`DELAY_MS`].
pub fn delay_of(v: f32) -> (f64, f64) {
    let v = f64::from(v.clamp(0.0, 1.0));
    if v < 0.5 {
        let n = DELAY_BEATS.len();
        (DELAY_BEATS[((v * 2.0 * n as f64) as usize).min(n - 1)], 0.0)
    } else {
        (0.0, (v - 0.5) * 2.0 * DELAY_MS)
    }
}

/// How a delay control reads: a fraction of a beat, or milliseconds.
pub fn delay_label(v: f32) -> String {
    match delay_of(v) {
        (0.0, 0.0) => "0".into(),
        (b, 0.0) if b >= 1.0 => "1 beat".into(),
        (b, 0.0) => format!("1/{:.0}", 1.0 / b),
        (_, ms) => format!("{ms:.0} ms"),
    }
}
/// Two presses of a knob or fader within this are a double tap.
const DOUBLE_TAP: std::time::Duration = std::time::Duration::from_millis(350);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Play(usize),
    /// Something in the Games tab.
    Games(crate::games::Tap),
    /// Settings › Analysis: deletes the kept stems, or the small per-song caches.
    ClearStems,
    ClearSmall,
    /// Settings › Analysis: Flow's journal written to a file the listener picks, the only way it leaves.
    ExportJournal,
    /// Settings › Listen: the Last.fm username, typed in the name window.
    LastFmUser,
    /// Something in Prepare.
    Prepare(crate::sugar::prepare::Prep),
    Light(crate::sugar::lighting::Lx),
    /// Something in Create.
    Create(crate::sugar::create::Cr),
    Cue(usize),
    /// A deck's suggested loop and cue, by their place in its structure.
    SectionLoop(usize, usize),
    SectionCue(usize, usize),
    KeyLock(usize),
    Rate(usize),
    Volume(usize),
    Knob(usize, usize),
    Crossfader,
    Pad(usize, usize),
    Mode(usize, Mode),
    Sync(usize),
    AutoDj,
    Jog(usize),
    Overview(usize),
    Library,
    Browse(usize),
    CloseBrowser,
    View(View),
    ToggleFx,
    ToggleSamplers,
    Sampler(usize),
    Reverse(usize),
    Slip(usize),
    Eject(usize),
    Pfl(usize),
    Quantize(usize),
    Pitch(usize, i8),
    Jump(usize, i8),
    LoopIn(usize),
    LoopOut(usize),
    LoopSize(usize, i8),
    LoopToggle(usize),
    CueColour(u8),
    CueClear,
    CueMenuClose,
    Grid(usize),
    Sort(library::Column),
    XfadeStep(i8),
    Shelf(Shelf),
    NewPlaylist,
    MenuDeck(usize),
    MenuToggle(usize),
    /// Loads the menu's track on a deck and plays it.
    MenuPlay(usize),
    /// Measures the menu's track again.
    MenuAnalyze,
    /// Takes the menu's track out of the open playlist.
    MenuRemove,
    /// A playlist's menu action.
    ListOp(usize, ListOp),
    MenuClose,
    Picker,
    /// Opens a submenu of the open menu, by its number in that menu.
    Submenu(u8),
    /// A menu's own area, so a press there neither closes it nor reaches what is under it.
    MenuBody,
    /// The app menu button.
    AppMenu,
    /// Opens settings at a page.
    Prefs(u8),
    /// Updates: look now (0), open again to finish (1), install the new build (2).
    Update(u8),
    PrefsClose,
    HubService(crate::hub::Service),
    Quit,
    /// Opens the guide (0), the problem report (1) or the folder the app keeps its files in (2).
    Open(u8),
    /// Starts the first-mix tour, or ends it.
    Tour,
    /// Shrinks the window to the mini player, or brings the whole app back.
    Mini,
    /// Moves the tour on without doing its step.
    TourSkip,
    /// The tour's card: taps on it go no further.
    TourCard,
    Find,
    LoadPick(usize),
    /// The track menu's stars, 1 to 5; the lit one again clears them.
    MenuRate(u8),
    /// The track menu's colours, 0 for none.
    MenuColour(u8),
    /// Shows the menu's track's artist's tracks, or its folder's.
    MenuArtist,
    MenuFolder,
    /// The track menu's lyrics fixes: 0 wrong lyrics, 1 retime, 2 earlier, 3 later.
    MenuLyrics(u8),
    /// The track menu's "Wrong song": a streamed song's file is dropped and fetched again by its ID.
    MenuWrongSong,
    /// The settings page's body, dragged to scroll.
    PrefsScroll,
    /// A settings switch, or a choice's menu.
    Pref(crate::settings::Opt),
    /// A choice picked for a setting.
    PrefPick(crate::settings::Opt, u8),
    /// An output's device tapped, for the menu of devices.
    RouteDevice(u8),
    /// An output's mix tapped, for the menu of what it may play.
    RouteRole(u8),
    /// An output's channels tapped, for the menu of its device's pairs.
    RouteChannels(u8),
    /// The device the others keep in step with tapped, for the menu of those in use.
    ClockPick,
    /// The nth line of the open Sound menu picked.
    MenuPick(u8),
    /// An output held back more, or less.
    RouteHold(u8, bool),
    /// An output taken away.
    RouteDrop(u8),
    /// Another output: the headphones if none plays them yet, else the booth, on a device not yet used.
    RouteAdd,
    /// Headphones where none play: the main device's next pair if it has one, else another device.
    PhonesAdd,
    /// Lines every output up with the slowest, by the microphone or by what the devices report.
    Calibrate,
    /// The microphone's device tapped, for the menu: off, the system's, then each input.
    MicPick,
    /// The trend country's row, opening the list of all.
    CountryPick,
    /// The nth controller plugged in, its mapping opened in the editor.
    CtlEdit(u8),
    /// The nth controller plugged in, its mapping menu.
    CtlMenu(u8),
    /// A tap in the mapping editor.
    Ed(crate::editor_ui::Ed),
    /// Listens for Bluetooth controllers nearby.
    BleSearch,
    /// Takes in a mapping file.
    MapImport,
    /// A tap in File › Import or File › Export, or Sync to Other Apps.
    Interop(crate::interop::Tap),
    /// The nth own mapping written to a file to hand on.
    MapExport(u16),
    /// The nth own mapping deleted: a first tap asks, the second deletes.
    MapDelete(u16),
    /// A mapping picked for that controller: 0 Automatic, 1 none, then the nth mapping by name, from 2.
    CtlMapping(u16),
    /// Done picking a mapping.
    CtlPicked,
    /// Looks for controllers again, Bluetooth ones nearby too.
    CtlLook,
    /// A deck's pad, counted across the banks, picked from the settings.
    PrefPad(u8, u8),
    /// The dot beside a deck's tempo fader: glides the tempo back to the track's own.
    RateHome(usize),
    /// Plays the sound picked for the pad, to hear it.
    PickerPreview,
    /// One of the sample picker's tabs.
    PickerTab(u8),
    /// A deck's effect slot, picked from the settings.
    PrefFx(u8, u8),
    Rescan,
    /// Calls off the nth download.
    HubStop(u8),
    /// Calls off the listening for a track's words.
    HearStop,
    /// Brings the other deck of a side forward, with four decks in use.
    Layer(usize),
    /// Waits for the key to put an action on, by the key it shipped on; and every key back as shipped.
    Bind(char),
    BindReset,
    PickerClose,
    /// Starts a take from the microphone for the pad being picked, or ends the one running.
    SoundRec,
    /// Opens the picked pad's sound, built-in or the user's own, for editing.
    CutOpen,
    /// Brings the edited sound being picked back to its original.
    CutReset,
    /// Steps the gain of the sound being edited down or up.
    CutGain(bool),
    /// Asks the system for a sound file to cut a pad's sound from.
    SoundImport,
    /// The outline of the sound being cut: a drag moves the nearer end.
    Cut,
    CutPlay,
    CutSave,
    CutClose,
    Scene(usize),
    Xy,
    XyHold,
    /// The pad's next aim: the master, then each deck.
    XyAim,
    /// The pad's deck back as it was, or flat.
    XyReset,
    StationTime,
    Iso(usize),
    Release(usize),
    Record,
    SearchFocus,
    HubFocus,
    SearchClear,
    /// The search box under the top bar: all of it, its list, back, grow, its resizing edge and the way to its
    /// first size.
    FindBox,
    FindList,
    FindBack,
    FindGrow,
    FindEdge,
    /// The divider under band `.1` of the DJ view in view shape `.0`.
    Pane(u8, u8),
    /// The sidebar's inner edge.
    ListsEdge,
    /// The side panel's inner edge, dragged to widen or narrow it.
    SideEdge,
    FindReset,
    HubClear,
    Lyrics,
    HubSearch,
    HubList,
    HubLoad(usize, usize),
    /// Signs in to the shown service, or gives up waiting for its page.
    HubSignIn,
    /// The playing page's offer to sign in to Instagram.
    InstagramSignIn,
    HubSignOut,
    /// One of the account's lists: liked songs, then the playlists.
    HubShow(u8),
    /// One of the past searches, and forgetting them all.
    HubRecent(u8),
    HubForget,
    /// A song of the page before a search, and the near name offered for words that found little.
    HubHome(u8),
    HubMeant,
    /// The menu of the YouTube account's channels, and one of them.
    HubChannels,
    HubChannel(u8),
    /// Opens the playlist among the hits.
    HubOpen(usize),
    /// Gets the songs in the Mixcloud mix among the hits.
    HubSongs(usize),
    LoadSelected(usize),
    GridOp(GridOp),
    GridClose,
    /// Cuts the deck's next bars (by [`crate::flow::capture::MENU_BARS`]) to the sampler; the stem is chosen beside.
    CaptureBars(u8),
    CaptureStem,
    /// Zooms the large waveforms in (1) or out (-1); 0 resets.
    WaveZoom(i8),
    /// A deck's moving waveform, dragged to scratch it and scrolled to move or bend its song.
    WaveDeck(usize),
    /// Makes the large waveforms taller (1) or shorter (-1); 0 resets.
    WaveHeight(i8),
    /// A streaming service in the library's rail: its page in the hub.
    StreamFrom(crate::hub::Service),
    /// Every streaming service searched at once.
    StreamAll,
    /// Turns a library filter chip on or off, by its place in `FILTERS`.
    Filter(u8),
    Gain(usize),
    ToggleWaves,
    ToggleExpand,
    ToggleSide,
    SideTab(u8),
    /// The browser's column beside the rail: 0 the lists, 1 the history.
    ListsTab(u8),
    /// Shows or hides the browser's lists column.
    ToggleLists,
    /// Shows or hides the filter chips over the track list.
    ToggleFilters,
    /// The search over the track list: the library's words, typed without the top bar's box opening.
    ListSearch,
    /// The top bar's menus: 0 the waveforms' look, 1 the microphone, 2 the main output.
    BarMenu(u8),
    /// The Beat FX: its effect list, an effect picked by its place in the engine's list, the decks it takes
    /// (1 A, 2 B, 3 both), on or off, and its length a step longer or shorter.
    BeatFxName,
    BeatFxPick(u8),
    BeatFxRoute(u8),
    BeatFxOn,
    BeatFxBeats(i8),
    /// Puts the menu's track on Automix's list.
    MenuQueue,
    QueueRemove(usize),
    /// The answers to the question whether to quit.
    QuitNow,
    QuitCancel,
    /// Puts the track of the open menu on the Sidelist, or links it to the selected one (and back).
    MenuSide,
    MenuLink,
    /// A row of the Sidelist: onto a deck, or off the list; then the whole list onto Automix's, or emptied.
    SideLoad(usize, usize),
    SideRemove(usize),
    SideToQueue,
    SideClear,
    /// A row of the Related tab onto a deck, and a linked one unlinked.
    RelatedLoad(usize, usize),
    /// A row of the Related tab, to pick up: of the collection, and of what the streaming service suggests.
    RelatedRow(usize),
    SuggestRow(usize),
    SuggestLoad(usize, usize),
    Unlink(usize),
    QueueClear,
    /// Every song off Automix's list but the one playing in a mix, and the one tap that brings them back.
    QueueRemoveAll,
    QueueUndo,
    MixNow,
    MixSkip,
    OrderMenu,
    /// A track on Automix's list, to drag to another place.
    QueueRow(usize),
    /// Automix's list as a whole, to drop a carried track on.
    MixDrop,
    /// The Sidelist as a whole, to drop a carried track on.
    SideDrop,
    /// A track on the Sidelist, likewise.
    SideRow(usize),
    /// A step down, or up, the side list on show that is too long for its room.
    ListStep(bool),
    /// Opens the choices of one of Automix's settings, and picks one.
    MixMenu(crate::settings::Opt),
    MixPick(crate::settings::Opt, u8),
    /// Puts Automix's list in an order, by its place in `automix::ORDERS`.
    MixOrder(u8),
    /// Steps a setting to its next choice, round to the first.
    Cycle(crate::settings::Opt),
    /// Folds or opens a sidebar section.
    Fold(u8),
    /// A choice in a chip's editor: chip, then the value.
    ChipSet(u8, u8),
    /// Sets the menu's track to a preparation stage; the lit stage clears it.
    MenuStage(u8),
    /// The field a playlist's new name is typed in.
    NameField,
    /// Ends typing a name: kept, or let go.
    NameDone(bool),
    /// The player's list opened from its Lists page, closed back to them.
    ListenListBack,
    /// The menu's song plays now, or goes on the player's queue.
    MenuPlayNow,
    MenuListenQueue,
    /// Puts the menu's track's tag on or takes it off.
    MenuTag(usize),
    /// A new tag on the menu's track, named next.
    NewTag,
    /// Turns an effect slot on or off; holding it lists the effects.
    FxOn(usize, usize),
    /// Opens a slot's list of effects.
    FxName(usize, usize),
    /// Loads an effect in a slot from its list.
    FxPick(usize, usize, u8),
    FxMeta(usize, usize),
    FxMix(usize),
    /// One of the picked sound's three controls: 0 its strength (drive), 1 its volume, 2 its delay.
    SampleSet(u8),
    /// An effect slot's output level, and its delay.
    FxLevel(usize, usize),
    FxDelay(usize, usize),
    /// Opens a slot's parameters.
    FxEdit(usize, usize),
    /// One parameter of the open slot, as a slider.
    FxParam(usize),
    /// Deletes a tag from every track.
    DeleteTag(usize),
    RenameTag(usize),
    ToggleColumn(crate::library::Column),
    ResetColumns,
    /// A hot cue row in the side panel: jumps there, or sets it at the play position when empty.
    SideCue(usize, usize),
    /// Listen's pages: the song playing, what plays next, the library, online, the lists.
    ListenTab(u8),
    /// Listen's transport: the song before (or this one from its start), play or pause, the next song.
    ListenPrev,
    ListenToggle,
    ListenNext,
    /// Plays the songs shown, from the first.
    ListenAll,
    /// The song playing shows its words over its cover, or its cover.
    ListenWords,
    /// One of those the song playing credits, by their place among them: opens their page.
    ListenBy(u8),
    ListenVis,
    ListenFull,
    /// The music video given the whole window, or given back to the page.
    ListenFilm,
    /// The full-screen video itself: a tap shows its controls, or sends them away.
    ListenFilmWake,
    /// The search over full screen opened or closed; its bar, which keeps it open; anywhere off it, which closes it.
    ListenFind,
    ListenFindBar,
    ListenFindOff,
    /// Opens the page of the song playing, and sends it back down.
    ListenOpen,
    /// The lying phone's seam between the song playing and the pages, dragged to share the width.
    ListenSeam,
    ListenClose,
    /// That page itself: pulled down far enough, it closes.
    ListenSheet,
    /// The head of what plays next: held and drawn down, it goes with the finger, and far enough it closes.
    ListenQueueGrip,
    /// The cover on the open page: slid along for the next song or the one before, or pulled down to close.
    ListenCover,
    /// Opens or closes what plays next.
    ListenQueue,
    /// The player's button for the related songs' panel.
    ListenAlike,
    /// An online song on a playlist shown, by its place in `net_songs`.
    ListenNet(u16),
    /// The handle a playlist's row `n` is carried by, to move it.
    ListenGrip(u16),
    /// Songs in a shuffled order or the list's own; whether they come round again; a heart for the song playing;
    /// the timer that stops the music.
    ListenShuffle,
    ListenRepeat,
    ListenLike,
    /// A thumb up (true) or down on Flow's last transition.
    FlowThumb(bool),
    ListenSleep,
    /// Plays the songs shown, shuffled.
    ListenShuffleAll,
    /// A song of the library, to play now.
    ListenSong(u32),
    /// The player's History page: opened, which plays it shows, and cleared (asked first).
    ListenHistory,
    HistorySide(u8),
    /// A play whose song is no longer in the library, by its place among the plays.
    HistoryPlay(u32),
    HistoryClear,
    /// A song lined up on the player's station, by place.
    ListenStation(u16),
    /// A song of the opened list the player goes on down, by how far after its place it comes: to play it now.
    ListenLined(u16),
    /// A song asked for next by a swipe, by place in the queue.
    ListenQueued(u16),
    /// A line of the menu held open over a song (see [`crate::listen::SongMenu`]), and anywhere off it.
    ListenMenu(u8),
    ListenMenuOff,
    /// Held, the visualizer's button offers it with the song's words over it or bare: which, and anywhere off.
    ListenVisMode(u8),
    ListenVisOff,
    /// Held, the full-screen video's mic offers the words as lines at its foot (`1`) or in full (`2`): which,
    /// and anywhere off.
    ListenWordsMode(u8),
    ListenWordsOff,
    /// The artist of a song of the library, to show that artist's songs.
    ListenArtist(u32, u8),
    /// A song of the library picked by itself: played now, songs like it after.
    ListenPick(u32),
    /// A song that is not the library's, by its shelf and place there, to get and play; an artist likewise, to
    /// open their page. Then that page's way back, and its following.
    ListenOnline(u8, u16),
    ListenWho(u8, u16),
    ListenBack,
    ListenFollow,
    /// The opened list's Shuffle: its songs from a random row, in a shuffled order.
    ListenListShuffle,
    /// One of the records on the artist's page shown, to open its own.
    ListenAlbum(u16),
    /// One of the albums played most, of a shelf of `listen::browse`'s numbering, to open its page.
    ListenRecord(u8, u16),
    /// A signed-in service's liked songs, or its playlists (`true`), by its place in `Service::ALL`.
    ListenAccount(u8, bool),
    /// The bar at the side of one of the player's lists, dragged to go straight to a place in it.
    ListenBar(u8),
    /// The player's search: where its words are typed, and what clears them.
    ListenField,
    ListenWipe,
    /// One of the player's lists that move under a finger.
    ListenScroll(u8),
    /// A small window (see [`crate::float`]): its card, its title bar to move it by, its cross.
    Win(crate::float::Win),
    WinMove(crate::float::Win),
    WinClose(crate::float::Win),
    /// A window's corner grip, which sizes it.
    WinSize(crate::float::Win),
    /// The mic button: a tap turns the mic on or off, holding opens its window.
    Mic,
    Slide(crate::float::Slide),
    /// Music ducking under the mic: off, while the voice is heard, or while the mic is on.
    MicDuck(u8),
    /// A voice effect on or off, and its effect changed to the one after or before.
    MicFx(u8),
    MicFxKind(u8, i8),
    /// The autotune's key and scale, a step either way.
    TuneKey(i8),
    TuneScale(i8),
    StudioPad(u8),
    StudioStep(u8),
    StudioTab,
    StudioPlay,
    StudioRec,
    StudioClear,
    StudioClearPad,
    StudioMute,
    StudioVoice,
    StudioPick,
    StudioSound(i8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridOp {
    Half,
    Here,
    Earlier,
    Later,
    Halve,
    Double,
    Match,
    Undo,
    Lock,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    Ctl,
    #[default]
    Dj,
    Lib,
    Wave,
    Fx,
    Stream,
    Prepare,
    /// Lights and fixtures, by hand or following the music.
    Light,
    /// Making music: patterns, a playlist and a mixer.
    Create,
    Games,
}

impl View {
    const ALL: [Self; 10] = [
        Self::Ctl,
        Self::Dj,
        Self::Lib,
        Self::Wave,
        Self::Fx,
        Self::Stream,
        Self::Prepare,
        Self::Light,
        Self::Create,
        Self::Games,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Ctl => "ctl",
            Self::Dj => "dj",
            Self::Lib => "lib",
            Self::Wave => "wave",
            Self::Fx => "fx",
            Self::Stream => "stream",
            Self::Prepare => "prepare",
            Self::Light => "light",
            Self::Create => "create",
            Self::Games => "games",
        }
    }

    /// The view the app was left on, or the decks the first time.
    fn last() -> Self {
        let name = crate::store::load_view().unwrap_or_default();
        Self::ALL.into_iter().find(|v| v.name() == name).unwrap_or_default()
    }
}

/// Layout of the sample picker grid: columns and cell size.
#[derive(Clone, Copy, Debug, Default)]
pub struct Picker {
    pub cols: usize,
    pub cell: (f32, f32),
}

/// What the library lists, picked in its sidebar.
/// What a playlist's menu does to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListOp {
    Load(usize),
    /// Plays the list in the player, from its top or shuffled.
    Play(bool),
    Up,
    Down,
    Clear,
    Delete,
    /// Starts typing a new name in the sidebar.
    Rename,
    /// Writes the list as a file other players read.
    Export,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shelf {
    #[default]
    Tracks,
    History,
    /// The mixes recorded here.
    Recordings,
    Playlist(usize),
    /// The tracks in one folder, by its place in `State::folders`.
    Folder(usize),
    /// The tracks at one preparation stage, 1 to 3.
    Stage(u8),
    /// The tracks wearing one tag.
    Tag(usize),
    /// The tracks of one genre or style, by its place in `State::genres`.
    Genre(usize),
}

/// The preparation stages, in order, with their colours.
pub const STAGES: [(&str, u32); 3] = [("Inbox", 0x8a8a96), ("In Prep", 0xf5a02a), ("Play Ready", 0x3ccf6e)];

/// The library's filter chips, in order, each a bit of `State::filters`.
pub const FILTERS: [&str; 4] = ["Near BPM", "Mixes in key", "Rated", "Colored"];
/// How far a tempo may be from the lead deck's for the Near BPM chip.
/// The longest name a playlist may have, in characters.
pub(crate) const NAME_MAX: usize = 48;
/// An effect unit as the screen shows it: three slots (effect, on, knob), then the dry/wet mix.
pub type FxUnit = ([(u8, bool, f32); 3], f32);

/// The lengths the Beat FX steps through, in beats.
pub const BEAT_LENGTHS: [f32; 7] = [0.0625, 0.125, 0.25, 0.5, 1.0, 2.0, 4.0];

/// The Beat FX unit: its effect (as the engine numbers them), the decks it takes (1 A, 2 B, 3 both), whether it
/// is on, and its length in beats as the engine has it (0 for an effect without one). It starts as the engine
/// does: Echo on both decks, off, a quarter beat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeatFx {
    pub kind: u8,
    pub route: u8,
    pub on: bool,
    pub beats: f32,
}

impl Default for BeatFx {
    fn default() -> Self {
        Self { kind: 1, route: 3, on: false, beats: 0.25 }
    }
}
/// The parameters of one effect, each 0 to 1.
pub type FxParams = [f32; djsugar_engine::MAX_PARAMETERS];

pub const NEAR_BPM: [u8; 5] = [2, 4, 6, 8, 10];

/// Which streamed tracks' files were there, by file: asked of the disk by a look, off the screen's thread.
type OnDisk = HashMap<String, bool>;

fn on_disk(saved: &[(String, Vec<String>)]) -> OnDisk {
    saved.iter().map(|(path, _)| (path.clone(), std::path::Path::new(path).is_file())).collect()
}

/// The streamed tracks whose files are still there, as library entries; the disk is asked only of those `checked`
/// does not know.
fn streamed<'a>(saved: &'a [(String, Vec<String>)], checked: &'a OnDisk) -> impl Iterator<Item = Entry> + 'a {
    let field = |t: &'_ [String], n: usize| t.get(n).cloned().unwrap_or_default();
    saved
        .iter()
        .filter(|(path, _)| checked.get(path).copied().unwrap_or_else(|| std::path::Path::new(path).is_file()))
        .map(move |(path, t)| library::file(path.into(), &field(t, 0), &field(t, 1), &field(t, 2)))
}

/// The palette colour (1-8) nearest to 0xRRGGBB, or none (0) for a negative one.
pub(crate) fn nearest_colour(rgb: i64) -> u8 {
    if rgb < 0 {
        return 0;
    }
    let part = |c: u32, s: u32| i64::from((c >> s) & 0xff);
    let dist = |c: u32| (0..3).map(|k| (part(c, 8 * k) - part(rgb as u32, 8 * k)).pow(2)).sum::<i64>();
    let best = (0..8).min_by_key(|&n| dist(crate::sugar::CUE_RGB[n])).unwrap_or(0);
    best as u8 + 1
}

/// A row of a playlist the player shows: a song of the library, or an online one by its place in `net_songs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListRow {
    Song(u32),
    Net(u32),
}

/// A playlist's rows in its order: each key a library song shown in `shown` (in the same order) or an online
/// song in `net` matching `query`; library songs left over go after.
pub fn list_rows(
    keys: &[String],
    shown: &[u32],
    key_at: impl Fn(u32) -> String,
    net: &[(String, Vec<String>)],
    query: &str,
) -> Vec<ListRow> {
    let q = query.trim().to_lowercase();
    let mut rows = Vec::with_capacity(keys.len());
    let mut at = 0;
    for k in keys {
        if k.starts_with("net:") {
            let found = net.iter().position(|n| n.0 == *k);
            let hits = |n: usize| net[n].1.iter().take(2).any(|f| f.to_lowercase().contains(&q));
            if let Some(n) = found.filter(|&n| q.is_empty() || hits(n)) {
                rows.push(ListRow::Net(n as u32));
            }
        } else if shown.get(at).is_some_and(|&i| key_at(i) == *k) {
            rows.push(ListRow::Song(shown[at]));
            at += 1;
        }
    }
    rows.extend(shown[at..].iter().map(|&i| ListRow::Song(i)));
    rows
}

/// A list's `keys` with the one shown at row `from` (of those shown, `shown`, in order) moved to row `to`; the
/// keys not shown keep their places. None when nothing moves.
pub fn moved(keys: &[String], shown: &[String], from: usize, to: usize) -> Option<Vec<String>> {
    if from >= shown.len() || from == to {
        return None;
    }
    let mut order = shown.to_vec();
    let row = order.remove(from);
    order.insert(to.min(order.len()), row);
    // The places the shown songs stood in, each taken in turn by the new order.
    let mut taken = vec![false; shown.len()];
    let mut next = order.into_iter();
    let out = keys
        .iter()
        .map(|k| match (0..shown.len()).find(|&n| shown[n] == *k && !taken[n]) {
            Some(n) => {
                taken[n] = true;
                next.next().unwrap_or_else(|| k.clone())
            }
            None => k.clone(),
        })
        .collect();
    Some(out)
}

/// The online song kept as `net` at a `net:` key: its service and what fetching it needs.
pub fn net_hit(net: &(String, Vec<String>)) -> Option<(sugar_net::Hit, crate::hub::Service)> {
    let (sv, id) = net.0.strip_prefix("net:")?.split_once(':')?;
    let sv = crate::hub::Service::ALL.into_iter().find(|s| s.name() == sv)?;
    let f = |n: usize| net.1.get(n).cloned().unwrap_or_default();
    let seconds = f(2).parse().unwrap_or(0);
    Some((sugar_net::Hit { id: id.to_owned(), title: f(0), artist: f(1), seconds, art: f(3), isrc: None }, sv))
}

/// A song's key on lists, and an online song's own ID.
pub type SongKey = (String, Option<String>);

/// The key an online song is kept by on a list until its file is had.
pub fn net_key(sv: crate::hub::Service, id: &str) -> String {
    format!("net:{}:{id}", sv.name())
}

/// Whether the list key `k` is the online song `id`: kept by its ID, or by its file, named by it.
pub fn kept_as(k: &str, id: &str) -> bool {
    match k.strip_prefix("net:") {
        Some(rest) => rest.split_once(':').is_some_and(|(_, own)| own == id),
        None => std::path::Path::new(k).file_stem().is_some_and(|s| s == id),
    }
}

/// Whether the song keyed `key` is on `list`.
pub fn on_list(list: &[String], key: &SongKey) -> bool {
    list.iter().any(|k| *k == key.0 || key.1.as_deref().is_some_and(|id| kept_as(k, id)))
}

#[cfg(test)]
mod net_key_tests {
    use super::*;

    #[test]
    fn an_online_song_is_on_a_list_by_its_id_or_by_its_file() {
        let key = (net_key(crate::hub::Service::YouTube, "abc"), Some("abc".to_string()));
        assert_eq!(key.0, "net:YOUTUBE:abc");
        assert!(on_list(std::slice::from_ref(&key.0), &key));
        assert!(on_list(&["/cache/abc.webm".into()], &key), "played since, its file stands for it");
        assert!(!on_list(&["/cache/abcd.webm".into(), "net:YOUTUBE:ab".into()], &key));
        let file = ("/music/a.mp3".to_string(), None);
        assert!(on_list(&["/music/a.mp3".into()], &file) && !on_list(&["/music/a".into()], &file));
    }

    #[test]
    fn a_playlists_online_songs_stand_among_its_songs_in_its_order() {
        let net = |id: &str, title: &str| {
            let fields = [title, "Bo", "200", "", "3:20"].map(String::from).to_vec();
            (format!("net:YOUTUBE:{id}"), fields)
        };
        let kept = vec![net("x", "Ex"), net("y", "Why")];
        let keys: Vec<String> = ["/a.mp3", "net:YOUTUBE:y", "/gone.mp3", "/b.mp3", "net:YOUTUBE:x", "net:YOUTUBE:z"]
            .map(String::from)
            .to_vec();
        let files = ["/a.mp3", "/b.mp3"];
        let key_at = |i: u32| files[i as usize].to_string();
        let rows = list_rows(&keys, &[0, 1], key_at, &kept, "");
        assert_eq!(rows, [ListRow::Song(0), ListRow::Net(1), ListRow::Song(1), ListRow::Net(0)]);
        let found = list_rows(&keys, &[1], key_at, &kept, "why");
        assert_eq!(found, [ListRow::Net(1), ListRow::Song(1)], "a search keeps the online songs it names");
        let (hit, sv) = net_hit(&kept[1]).expect("kept whole");
        assert_eq!(
            (hit.id.as_str(), hit.title.as_str(), hit.seconds, sv),
            ("y", "Why", 200, crate::hub::Service::YouTube)
        );
        assert!(net_hit(&("net:NOWHERE:q".into(), Vec::new())).is_none());
    }

    #[test]
    fn a_song_moved_on_a_playlist_takes_its_new_place_and_the_unshown_keep_theirs() {
        let keys: Vec<String> = ["a", "gone", "b", "net:YOUTUBE:c", "d"].map(String::from).to_vec();
        let shown: Vec<String> = ["a", "b", "net:YOUTUBE:c", "d"].map(String::from).to_vec();
        let down = moved(&keys, &shown, 0, 2).expect("it moves");
        assert_eq!(down, ["b", "gone", "net:YOUTUBE:c", "a", "d"]);
        let up = moved(&keys, &shown, 3, 0).expect("it moves");
        assert_eq!(up, ["d", "gone", "a", "b", "net:YOUTUBE:c"]);
        assert_eq!(moved(&keys, &shown, 1, 1), None);
        assert_eq!(moved(&keys, &shown, 9, 0), None);
    }
}

pub fn entry_key(e: &Entry) -> String {
    key_of(e).into_owned()
}

#[cfg(test)]
thread_local! {
    /// How many tracks' keys this thread made.
    static KEYS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A track's key, lent where its path can be: nothing is copied to look a track up.
pub fn key_of(e: &Entry) -> std::borrow::Cow<'_, str> {
    #[cfg(test)]
    KEYS.with(|k| k.set(k.get() + 1));
    match &e.source {
        Source::File(p) => p.to_string_lossy(),
        Source::Sample(n) => format!("sample:{n}").into(),
    }
}

/// How a deck was before the pad played it.
#[derive(Clone, Copy, Debug)]
pub struct Before {
    deck: usize,
    filter: f32,
    mix: f32,
    /// The pad turned the first effect on, none being on.
    lit: bool,
}

/// FX station settings shown on its page.
#[derive(Clone, Copy, Debug)]
pub struct Station {
    pub scene: Scene,
    pub on: bool,
    pub xy: (f32, f32),
    /// The pad keeps the effect on after the finger lifts.
    pub hold: bool,
    /// What the pad plays: 0 the scene on the master, else that deck's filter across and its effects up.
    pub aim: usize,
    /// How the pad's deck was before the pad was touched.
    pub before: Option<Before>,
    pub time: f32,
    pub iso: [f32; 3],
    pub release: Release,
    pub bpm: f64,
}

impl Default for Station {
    fn default() -> Self {
        Self {
            scene: Scene::Echo,
            on: false,
            xy: (0.5, 0.5),
            hold: false,
            aim: 0,
            before: None,
            time: 0.5,
            iso: [0.0; 3],
            release: Release::Brake,
            bpm: 0.0,
        }
    }
}

pub const LONG_PRESS_MS: u128 = 450;
/// How long a finger holds a song's row still to pick it up and carry it to a deck: well short of a long
/// press, so the song is in hand as soon as the finger rests, and a row let go before a long press is a tap.
pub const CARRY_MS: u128 = 200;
/// The gap a list pulled down at its top must open, in pixels, for letting go to refresh it. The list resists:
/// the gap is half the finger's travel.
pub const PULL: f32 = 60.0;
/// The gap kept open while a list refreshes, and the least time a refresh shows for.
const REFRESHING: f32 = 44.0;
const REFRESH_SHOWN: std::time::Duration = std::time::Duration::from_millis(450);
/// How long lyrics moved by the wheel stay put before they go back to the line being sung.
pub const LYRICS_REST: std::time::Duration = std::time::Duration::from_millis(1200);
/// The pointer a right click stands in for.
const CONTEXT: u64 = u64::MAX - 1;

/// What a finger held on a list has picked up: a track of the library or a hit of a streaming search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carried {
    Track(u32),
    Hit(usize),
    /// A row of what the streaming service suggests on the Related tab.
    Suggested(usize),
    /// A song the search box found online, or on the page open in it.
    Found(usize),
}
/// How long a message stays on screen.
/// Fewer songs than this lined up on the player's station, and it is topped up from the song playing.
const STATION_LOW: usize = 10;
/// How long after a look through the music folders coming back to the app does not look again.
const RESCAN_AFTER: std::time::Duration = std::time::Duration::from_secs(10 * 60);
/// Automix's list: each track's key and its names.
pub type QueueList = Vec<(String, Vec<String>)>;

pub const TOAST: std::time::Duration = std::time::Duration::from_secs(6);

pub const JUMP_BEATS: [f64; 10] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0];

fn short(name: &str) -> &str {
    name.split_once(' ').map_or(name, |(n, rest)| if n.chars().all(|c| c.is_ascii_digit()) { rest } else { name })
}

pub fn sample_name(s: &State, i: usize) -> String {
    match i.checked_sub(SAMPLES.len()) {
        Some(n) => s.sounds.get(n).map_or_else(String::new, |(name, _)| name.clone()),
        None => s.entries.get(i).map_or_else(String::new, |e| short(&e.title).to_string()),
    }
}

pub const BANKS: usize = 4;

/// The sample picker's tabs; the first shows every sound.
pub const SOUND_KINDS: [&str; 7] = ["All", "Drums", "Hits & FX", "Horns", "Weapons", "Voices", "Yours"];

/// Which of [`SOUND_KINDS`] the sound named `name` is under, by its name; `own` for the user's own sounds.
/// A menu of the Sound page: an output's device or mix, or the microphone.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PageMenu {
    Device(u8),
    Role(u8),
    Channels(u8),
    Clock,
    Mic,
    /// The trend countries whose names begin with the nth letter of [`country_letters`]; the first page (None)
    /// lists Auto and the letters.
    Country(Option<u8>),
    /// The mapping of the nth controller plugged in.
    Mapping(u8),
}

/// The first letters of the countries' names, each once, in order.
pub fn country_letters() -> Vec<char> {
    let mut v: Vec<char> = Vec::new();
    for (_, n) in crate::flow::audience::countries() {
        if let Some(c) = n.chars().next().filter(|c| !v.contains(c)) {
            v.push(c);
        }
    }
    v
}

/// The countries under the nth letter of [`country_letters`].
pub fn countries_at(letter: u8) -> Vec<(String, String)> {
    let Some(&l) = country_letters().get(usize::from(letter)) else { return Vec::new() };
    crate::flow::audience::countries().iter().filter(|c| c.1.starts_with(l)).cloned().collect()
}

/// Whether several outputs may play `role`: the mixes may, a deck or the sampler plays on one.
pub fn shared_role(role: djsugar_engine::Role) -> bool {
    use djsugar_engine::Role;
    matches!(role, Role::Master | Role::Headphones | Role::Booth)
}

/// The devices the outputs play on, each once, in their order: those the others may keep in step with.
pub fn clock_choices(outs: &[crate::settings::Out]) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for o in outs {
        if !v.contains(&o.device) {
            v.push(o.device.clone());
        }
    }
    v
}

pub fn sound_kind(name: &str, own: bool) -> usize {
    const KINDS: [(usize, &[&str]); 4] = [
        (4, &["gun", "pistol", "rifle", "shotgun", "ak47", "9mm", "uzi", "explosion", "bomb", "cannon", "kill"]),
        (
            1,
            &[
                "kick", "snare", "clap", "hat", "rim", "tom", "crash", "808", "cymbal", "drum", "beat", "shaker",
                "snap", "bongo", "ride", "perc",
            ],
        ),
        (3, &["horn", "siren", "trumpet", "fanfare", "whistle", "alarm", "rewind"]),
        (
            5,
            &[
                "voice",
                "yeah",
                "oh-",
                "wow",
                "laugh",
                "scream",
                "hello",
                "uah",
                "everybody",
                "oof",
                "crowd",
                "applause",
                "welcome",
                "yell",
                "sneeze",
                "chicken",
            ],
        ),
    ];
    if own {
        return 6;
    }
    let name = name.to_ascii_lowercase();
    KINDS.iter().find(|(_, words)| words.iter().any(|w| name.contains(w))).map_or(2, |&(k, _)| k)
}

pub fn pad_name(s: &State, d: usize, i: usize) -> String {
    sample_name(s, s.pads[d % 2][s.bank[d % 2] * 8 + i])
}

pub fn beats_label(b: f64) -> String {
    match b {
        0.25 => "1/4".into(),
        0.5 => "1/2".into(),
        _ => format!("{b}"),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Cues,
    Loops,
    Samples,
    Fx,
    Stems,
}

/// The stems in the engine's order.
pub const STEMS: [&str; 4] = ["DRUMS", "BASS", "INST", "VOCAL"];

pub const ECHO_BEATS: [f64; 5] = [0.25, 0.5, 0.75, 1.0, 2.0];
/// The engine's Echo and Echo Out, as `loaded_effect` values.
const PAD_ECHO: u8 = 1;
const PAD_ECHO_OUT: u8 = 9;
pub const FX_PADS: [&str; 8] = ["1/4", "1/2", "3/4", "1", "2", "OUT", "BRK", "REV"];

pub const LOOP_BEATS: [f64; 8] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];

#[derive(Debug)]
pub struct Hit {
    pub rect: Rect,
    pub target: Target,
}

/// A hand on a platter: how far it turned since the last frame, when it last moved, and the speed it gave.
#[derive(Clone, Copy, Debug, Default)]
struct Jog {
    turn: f32,
    moved: Option<std::time::Instant>,
    speed: f64,
}

/// A hand on a moving waveform: where it took hold, the song's place then, where it put the song since, and how
/// fast it was going there, in frames a second.
/// A stopped deck's song on its way to where wheel notches sent it: from where, to where, since when.
#[derive(Clone, Copy, Debug)]
struct WaveGlide {
    from: f64,
    to: f64,
    at: std::time::Instant,
}

/// Two fingers on one deck's moving waveform: which fingers, the gap between them and the zoom when they met.
#[derive(Clone, Copy, Debug)]
struct WavePinch {
    ids: [u64; 2],
    gap: f32,
    zoom: f32,
}

#[derive(Clone, Copy, Debug)]
struct WaveGrab {
    x: f32,
    from: f64,
    to: f64,
    at: std::time::Instant,
    vel: f64,
    still: bool,
}

#[derive(Debug)]
pub struct Loaded {
    pub entry: Entry,
    /// How long it is, in frames at `rate`.
    pub frames: usize,
    pub rate: u32,
    /// How loud it is, as ears hear it, and its peak; none for silence.
    level: Option<djsugar_engine::loudness::Loudness>,
    /// Where its sound begins and ends; see [`crate::skips::sounding`].
    sounding: (usize, usize),
    /// Its decoded sound, until the engine takes it.
    sound: Option<Arc<djsugar_engine::Audio>>,
    pub overview: Box<[u8]>,
    pub detail: Box<[[u8; 4]]>,
    pub grid: Option<sugar_analysis::Grid>,
    pub key: Option<sugar_analysis::Key>,
    pub lyrics: crate::lyrics::Lyrics,
    /// The album art, if the file or its folder has any, and as large as it comes for the player's page.
    pub art: Option<Art>,
    pub big: Option<Art>,
    /// The parts that are not music, in seconds.
    pub skips: Vec<(f64, f64)>,
    /// Its phrases, for Automix's Phrases length; empty when none were found.
    pub phrases: Vec<djsugar_engine::phrases::Phrase>,
    /// Its sections, loops, sung bars and suggested cues; none without a beat grid.
    pub structure: Option<crate::flow::structure::Structure>,
}

#[cfg(test)]
impl Loaded {
    /// A song of `seconds` with no sound, only its name and `lyrics`, for pictures of what is drawn.
    pub fn drawn(entry: Entry, seconds: usize, lyrics: crate::lyrics::Lyrics) -> Self {
        let frames = 48_000 * seconds;
        Self {
            entry,
            frames,
            rate: 48_000,
            level: None,
            sounding: (0, frames),
            sound: None,
            overview: Box::default(),
            detail: Box::default(),
            grid: None,
            key: None,
            lyrics,
            art: None,
            big: None,
            skips: Vec::new(),
            phrases: Vec::new(),
            structure: None,
        }
    }
}

/// A square picture ready to draw: a cover or a thumbnail.
#[derive(Clone)]
pub struct Art {
    /// What the painter keeps it as.
    pub key: u64,
    pub side: usize,
    pub rgba: Arc<[u8]>,
}

impl std::fmt::Debug for Art {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Art({:x}, {})", self.key, self.side)
    }
}

impl Art {
    /// The middle square of `c`, averaged down to at most `side` pixels, kept under a key made from `name`.
    pub fn square(name: &str, c: &djsugar_engine::cover::Cover, side: usize) -> Option<Self> {
        use std::hash::{Hash, Hasher};
        let (w, h) = (c.width as usize, c.height as usize);
        let from = w.min(h);
        if from == 0 || c.rgba.len() < w * h * 4 {
            return None;
        }
        let side = side.min(from).min(sugar_ui::BIG);
        let (ox, oy) = ((w - from) / 2, (h - from) / 2);
        let mut rgba = vec![255u8; side * side * 4];
        for (i, cell) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x0, y0) = (ox + i % side * from / side, oy + i / side * from / side);
            let (x1, y1) = (ox + (i % side + 1) * from / side, oy + (i / side + 1) * from / side);
            let mut sum = [0u32; 3];
            let mut n = 0;
            for y in y0..y1.max(y0 + 1) {
                for x in x0..x1.max(x0 + 1) {
                    let p = &c.rgba[(y * w + x) * 4..][..3];
                    for k in 0..3 {
                        sum[k] += u32::from(p[k]);
                    }
                    n += 1;
                }
            }
            for k in 0..3 {
                cell[k] = (sum[k] / n) as u8;
            }
        }
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        (name, side).hash(&mut hash);
        Some(Self { key: hash.finish() | 1, side, rgba: rgba.into() })
    }

    /// Draws it over the rectangle, handing it to the painter first if it has let go of it.
    pub fn draw(&self, p: &mut sugar_ui::Painter, r: sugar_layout::Rect, radius: f32) {
        // Looked for once when the painter has it, which is nearly always.
        if !p.picture(self.key, r.x, r.y, r.w, r.h, radius, sugar_ui::rgb(0xffffff)) {
            p.pictures.set(self.key, self.side, self.side, &self.rgba);
            p.picture(self.key, r.x, r.y, r.w, r.h, radius, sugar_ui::rgb(0xffffff));
        }
    }
}

/// The album art of the file at `path`: for lists, and as large as it comes up to the player's full size.
fn art(
    path: &std::path::Path,
    artist: &str,
    title: &str,
    seconds: u32,
    found_later: impl FnOnce() + Send + 'static,
) -> (Option<Art>, Option<Art>) {
    use crate::library::own_cover;
    let own = djsugar_engine::cover::find_sized(path, "", sugar_ui::BIG as u32);
    let found = || own_cover::kept(path).and_then(|b| djsugar_engine::cover::decode(&b, sugar_ui::BIG as u32));
    let c = match own {
        Some(c) if c.width.min(c.height) >= own_cover::TINY => Some(c),
        own => found().or_else(|| {
            own_cover::look_for(path, artist, title, seconds, found_later);
            own
        }),
    };
    let Some(c) = c else { return (None, None) };
    let name = path.to_string_lossy();
    let big = Art::square(&format!("{name}#big"), &c, sugar_ui::BIG).filter(|a| a.side > sugar_ui::CELL);
    (Art::square(&name, &c, sugar_ui::CELL), big)
}

#[derive(Debug, Default)]
pub struct DeckUi {
    pub loaded: Option<Loaded>,
    pub loading: bool,
    /// Its song is on the deck and its analysis (grid, key, phrases, sections) is still being worked out.
    pub analysing: bool,
    /// The song last asked of this deck, known before it loads: its video is asked for from the tap.
    pub asked: Option<library::Entry>,
    /// Counts the loads asked of this deck: a track that comes after a newer one was asked for is dropped.
    pub load_number: u64,
    /// The load whose play went into the history, once it has played long enough to count.
    pub logged: u64,
    pub rate: f32,
    pub volume: f32,
    pub knobs: [f32; 4],
    /// Low, mid and high kills.
    pub kills: [bool; 3],
    pub key_lock: bool,
    pub cue: f64,
    pub mode: Mode,
    pub cues: [Option<f64>; 8],
    /// Where each hot cue's loop ends, for one that is a saved loop.
    pub cue_ends: [Option<f64>; 8],
    pub cue_colours: [u8; 8],
    pub grid_undo: Vec<sugar_analysis::Grid>,
    pub grid_locked: bool,
    pub looping: Option<usize>,
    pub loop_range: Option<(f64, f64)>,
    pub echo: Option<usize>,
    /// Stems silenced on the STEMS pads.
    pub muted: [bool; 4],
    /// Each stem's own strength, 0 to 1: Flow's moves start from it and come back to it.
    pub stem_levels: [f32; 4],
    pub gain: f32,
    pub jump: usize,
    pub loop_size: usize,
    pub loop_in: Option<f64>,
    pub quantize: bool,
    pub reverse: bool,
    pub slip: bool,
    pub pfl: bool,
    /// The CUE button is held from the cue, in Hold mode.
    pub previewing: bool,
    /// Auto gain's level change for the loaded track, as a factor, and where it glides to.
    pub auto_gain: f32,
    auto_gain_to: f32,
    pub semitones: i8,
    /// The song of a mix playing in this deck, followed by the tick so painters take no lock.
    pub mix: crate::mix::Playing,
    /// Its track's downbeats in seconds, from the engine's grid (Beat This!'s where it ran), and which track.
    pub downs: Vec<f64>,
    /// Where groups of beats start inside its odd bars (3+3+2), in seconds, bar starts left out.
    pub groups: Vec<f64>,
    /// Those bars were guessed from accents, not heard: Flow trusts its bars less.
    pub downs_guessed: bool,
    /// The load whose grid was set to the catalogue's tempo off a metric misread: its downbeats were heard
    /// on the misread beats, so its bars run on the grid.
    pub misread: Option<u64>,
    /// Its load and where in it its last stop was logged: a deck started and stopped again a few times as it
    /// starts (0.2 to 0.5 s in, 7 times) is logged once, not at each new spot.
    stop_said: Option<(u64, f64)>,
    /// The share of the beat tracker's beats on the song's grid (0 or NaN unknown): how surely the grid is its beat.
    pub grid_fit: f32,
    downs_of: usize,
}

impl DeckUi {
    fn new() -> Self {
        Self {
            volume: 0.85,
            knobs: [0.5; 4],
            stem_levels: [1.0; 4],
            gain: 0.5,
            auto_gain: 1.0,
            auto_gain_to: 1.0,
            jump: 4,
            loop_size: 4,
            quantize: true,
            ..Self::default()
        }
    }

    pub fn seconds(&self, frames: f64) -> f64 {
        self.loaded.as_ref().map_or(0.0, |l| frames / f64::from(l.rate))
    }

    pub fn length(&self) -> f64 {
        self.loaded.as_ref().map_or(0.0, |l| l.frames as f64)
    }

    pub fn beat(&self) -> Option<(sugar_analysis::Grid, f64)> {
        let l = self.loaded.as_ref()?;
        let g = l.grid?;
        Some((g, g.beat_frames(l.rate)))
    }

    pub fn snap(&self, pos: f64) -> f64 {
        match self.beat() {
            Some((g, b)) if self.quantize => (g.first_beat + ((pos - g.first_beat) / b).round() * b).max(0.0),
            _ => pos,
        }
    }
}

/// A key, by what it does rather than where it sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Backspace,
    Delete,
    Escape,
    Enter,
    Tab,
    Space,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    /// F1 to F12.
    F(u8),
    /// A typed character; for deck keys the one a US layout has in that place, so any layout hits the same keys.
    Char(char),
    /// The keyboard's media keys.
    PlayPause,
    NextTrack,
    PrevTrack,
}

/// The modifier keys held with a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

/// A shifted symbol back to its key on a US layout, as the keyboard map names keys.
pub fn unshift(c: char) -> char {
    match c {
        '!' => '1',
        '@' => '2',
        '#' => '3',
        '$' => '4',
        '%' => '5',
        '^' => '6',
        '&' => '7',
        '*' => '8',
        '(' => '9',
        ')' => '0',
        ':' => ';',
        '<' => ',',
        '>' => '.',
        '?' => '/',
        '~' => '`',
        c => c.to_ascii_lowercase(),
    }
}

/// Permanent tempo steps, normal and small, as fractions of the speed.
const RATE_STEP: [f64; 2] = [0.005, 0.0005];
/// The settings page that lists the keys.
const KEYS_PAGE: u8 = 3;
/// A held tempo change, as a fraction of the speed.
const NUDGE: f64 = 0.04;

/// What a movable key does; its deck is the left or right one until aimed at the deck shown there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAct {
    Play(usize),
    Cue(usize),
    Sync(usize),
    HotCue(usize, usize),
    LoopIn(usize),
    LoopOut(usize),
    LoopToggle(usize),
    LoopSize(usize, i8),
    Jump(usize, i8),
    Bend(usize, i8),
    Censor(usize),
    Pfl(usize),
    Kill(usize),
    Fader(i8),
}

impl KeyAct {
    /// Aimed at the deck shown on its side, A or C on the left and B or D on the right.
    fn on_fore(self, fore: [usize; 2]) -> Self {
        let at = |d: usize| fore[d.min(1)];
        match self {
            Self::Play(d) => Self::Play(at(d)),
            Self::Cue(d) => Self::Cue(at(d)),
            Self::Sync(d) => Self::Sync(at(d)),
            Self::HotCue(d, n) => Self::HotCue(at(d), n),
            Self::LoopIn(d) => Self::LoopIn(at(d)),
            Self::LoopOut(d) => Self::LoopOut(at(d)),
            Self::LoopToggle(d) => Self::LoopToggle(at(d)),
            Self::LoopSize(d, n) => Self::LoopSize(at(d), n),
            Self::Jump(d, n) => Self::Jump(at(d), n),
            Self::Bend(d, n) => Self::Bend(at(d), n),
            Self::Censor(d) => Self::Censor(at(d)),
            Self::Pfl(d) => Self::Pfl(at(d)),
            Self::Kill(d) => Self::Kill(at(d)),
            Self::Fader(n) => Self::Fader(n),
        }
    }
}

/// A key action that lasts while its key is down, ended when the key goes up or the window loses the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    Key,
    Cue(usize),
    Bend(usize),
    /// Censor, with whether slip was on before it.
    Censor(usize, bool),
}

/// The action saved under `action`, as the keyboard page and saved keys name them (see `settings::BINDS`).
pub fn keymap(action: char) -> Option<KeyAct> {
    const DECK: [[char; 13]; 2] = [
        ['d', 'f', 'a', 's', '1', 't', 'z', 'x', 'c', 'v', '2', '3', '4'],
        ['l', ';', 'j', 'k', '6', 'y', 'm', ',', '.', '/', '7', '8', '9'],
    ];
    use KeyAct as A;
    // The earlier map had some actions twice; their names stay so a key the DJ set for one still works.
    Some(match action {
        'q' => A::LoopToggle(0),
        'u' => A::LoopToggle(1),
        'w' | 'e' => A::LoopSize(0, if action == 'w' { -1 } else { 1 }),
        'i' | 'o' => A::LoopSize(1, if action == 'i' { -1 } else { 1 }),
        'g' => A::Fader(-1),
        'h' => A::Fader(1),
        'V' => A::Fader(0),
        'P' | 'Q' => A::Bend(0, if action == 'P' { -1 } else { 1 }),
        'S' | 'T' => A::Bend(1, if action == 'S' { -1 } else { 1 }),
        'R' => A::Censor(0),
        'U' => A::Censor(1),
        'b' => A::Kill(0),
        'n' => A::Kill(1),
        c => {
            let (d, n) =
                DECK.iter().enumerate().find_map(|(d, row)| row.iter().position(|&k| k == c).map(|n| (d, n)))?;
            match n {
                0 => A::Play(d),
                1 => A::Cue(d),
                2 => A::Jump(d, -1),
                3 => A::Jump(d, 1),
                4 => A::Sync(d),
                5 => A::Pfl(d),
                6..=9 => A::HotCue(d, n - 6),
                10 => A::LoopIn(d),
                11 => A::LoopOut(d),
                _ => A::LoopToggle(d),
            }
        }
    })
}

pub(crate) type Done = (Job, Option<Loaded>);

/// Gets the file on deck `d` the lyrics it lacks, sending them as they come: those found `online` first, and
/// where nobody has timed them, or written any, by `ear`.
fn words(
    d: usize,
    path: &std::sync::Arc<std::path::Path>,
    entry: &Entry,
    secs: f64,
    kept: Vec<djsugar_engine::lyrics::Line>,
    (online, ear): (bool, bool),
    tx: &Sender<Done>,
) {
    let mut kept = crate::lyrics::Lyrics { lines: kept, mended: 0 };
    if online {
        let (found, song) = crate::lyrics::find_named(path, &entry.artist, &entry.title, secs, true);
        let _ = tx.send((Job::Named(path.clone(), song), None));
        if !found.lines.is_empty() {
            kept = crate::lyrics::Lyrics { lines: found.lines.clone(), mended: 0 };
            let _ = tx.send((Job::Lyrics(d, path.clone(), found), None));
        }
    }
    if !ear {
        return;
    }
    // Listening gives way to the sound and the screen.
    djsugar_engine::background::lower_priority();
    let (line, file) = (tx.clone(), path.clone());
    let said: crate::lyrics::Said = std::sync::Arc::new(move |news| {
        let crate::lyrics::News::Now(now) = news;
        let _ = line.send((Job::Hearing(Some((file.clone(), now))), None));
    });
    if let Some(heard) = crate::lyrics::by_ear(path, kept, said) {
        let _ = tx.send((Job::Lyrics(d, path.clone(), heard), None));
    }
    let _ = tx.send((Job::Hearing(None), None));
}

/// A lyric line laid out: its rows, each word with where it starts and how it is drawn.
pub type Laid = Vec<Vec<(f32, String, sugar_ui::Style)>>;
/// What lyrics were laid out for: the deck, the lines (where they are kept, how many), the width and the line sung.
pub type LaidFor = (usize, usize, usize, u32, Option<usize>);

/// The sampler slot of a deck's pad: the FLX4 mappings' `[SamplerN]`, 1-4 and 9-12 deck 1's pads, 5-8 and 13-16 deck 2's.
fn pad_slot(deck: usize, pad: usize) -> usize {
    pad % 4 + 4 * (deck % 2) + 8 * (pad / 4 % 2)
}

pub(crate) enum Job {
    /// A deck's track, with the deck's load number when it was asked for.
    Deck(usize, u64),
    /// A picture found online for the own song at this path on a deck, made ready to draw off the screen's thread.
    Art(usize, std::sync::Arc<std::path::Path>, Option<Art>, Option<Art>),
    /// A sampler sound, whether to play it once loaded, and on which slot.
    Sample(usize, bool, Option<usize>),
    /// Tracks a look found, None where they are those already shown; and whether the look is over, or this is
    /// the list kept from the last one, shown while it walks; and which streamed tracks' files it saw.
    Scan(Option<Vec<Entry>>, bool, OnDisk),
    /// A track's genre, found online or not, by its key.
    Genre(String, Option<sugar_net::genre::Genre>),
    Meta(u32, u32, library::Meta),
    /// A deck's track that began playing while it came, analysed now that all of it is in.
    Analysed(usize, u64),
    /// The whole file of a deck's track whose download stopped short while it played, come by another try: it
    /// takes the place of what was read, at the same point.
    Whole(usize, u64),
    /// A track that would not load, and why.
    Failed(String),
    /// Lyrics found online for the track now on a deck, by its file.
    Lyrics(usize, std::sync::Arc<std::path::Path>, crate::lyrics::Lyrics),
    /// A deck's song structure read again, as its timed lyrics came.
    Structure(usize, std::sync::Arc<std::path::Path>, Box<crate::flow::structure::Structure>),
    /// A file's lyrics were looked for online, and with them what YouTube Music calls the song.
    Named(std::sync::Arc<std::path::Path>, Option<(String, String)>),
    /// What is not music in the file on a deck has been learnt.
    Skips(usize, std::sync::Arc<std::path::Path>),
    /// How far listening to a file for its words has come; None once it has ended.
    Hearing(Option<(std::sync::Arc<std::path::Path>, String)>),
    /// A sound file chosen to import, None when the chooser was closed.
    Chosen(Result<Option<std::path::PathBuf>, String>),
    /// A mapping file chosen to import.
    MappingChosen(Result<Option<std::path::PathBuf>, String>),
    /// A mapping saved to where the DJ picked, or not.
    Exported(Result<bool, String>),
    /// Word from a library being read from or written to another DJ app.
    Interop(crate::interop::Reply),
    /// A song coming up decoded and analysed ahead of its turn (grid, key, structure, lyrics kept for its load).
    Ahead(String),
}

struct Drag {
    id: u64,
    target: Option<Target>,
    start: (f32, f32),
    last: (f32, f32),
    moved: bool,
    at: std::time::Instant,
}

/// What is counted from the whole collection, and what it was counted from.
struct Tallies {
    at: (u64, u64),
    stages: [usize; 3],
    folders: Arc<[String]>,
}

pub struct State {
    control: Option<Control>,
    /// Whether the screen is held on, as it is while a deck plays.
    #[cfg(target_os = "android")]
    awake: bool,
    /// The controllers plugged in.
    pub desk: Option<crate::controllers::Desk>,
    pub telemetry: Telemetry,
    /// Where each deck was when the engine last told of it moving on, and when that was.
    told: [(f64, std::time::Instant); DECKS],
    pub decks: [DeckUi; DECKS],
    pub crossfader: f32,
    /// The mixer as last read from the engine: what differs next time was moved there, by a controller.
    seen_mixer: crate::bridge::Mixer,
    pub samples: Vec<bool>,
    pub pads: [[usize; 8 * BANKS]; 2],
    /// The user's own sounds, which the pads count on from where the built-in samples end.
    pub sounds: Vec<(String, std::path::PathBuf)>,
    pub bank: [usize; 2],
    /// Sample picker open for (deck, slot), the slot counted across the banks; its scroll and grid geometry.
    pub picker: Option<(usize, usize)>,
    pub picker_scroll: f32,
    /// The sample picker's tab, one of [`SOUND_KINDS`].
    pub picker_tab: usize,
    /// A deck's tempo gliding back to the track's own: where it set off from, and when.
    glide: [Option<(f32, std::time::Instant)>; DECKS],
    /// When the decks' auto gains last moved toward where they glide to.
    gains_at: std::time::Instant,
    /// The take running from the microphone.
    pub take: Option<djsugar_engine::capture::Capture>,
    /// The sound open for cutting, and how many times its part has been played.
    pub cut: Option<crate::sounds::Cut>,
    cut_plays: usize,
    /// The system's file chooser is open for a sound to import.
    pub choosing: bool,
    pub picker_grid: Picker,
    pub entries: Vec<Entry>,
    /// Where each song key of `entries` sits, with the library's revision and length it was built at: built
    /// again when either moved on, and a place found is checked against the song there.
    keys: std::cell::RefCell<(u64, usize, std::collections::HashMap<String, usize>)>,
    pub shown: Vec<u32>,
    pub query: String,
    pub focus: usize,
    pub browser: Option<usize>,
    pub scroll: f32,
    /// Where the library's rows were last drawn, on a whole pixel: a tap is read against what is shown.
    pub scroll_drawn: f32,
    pub row_h: f32,
    pub library: Rect,
    pub hits: Vec<Hit>,
    drags: Vec<Drag>,
    /// What a hovering pen or mouse is over, lit for it.
    hovered: Option<Target>,
    jog: [Jog; DECKS],
    /// The last control pressed and when, to tell a double tap.
    last_press: Option<(Target, std::time::Instant)>,
    read: Reader,
    jobs: (Sender<Done>, Receiver<Done>),
    pub status: Option<String>,
    /// The file being listened to for its words, and how far that has come.
    pub hearing: Option<(std::sync::Arc<std::path::Path>, String)>,
    /// The message on screen, and when it came.
    pub toast: Option<(String, std::time::Instant)>,
    /// Automix's list as it was before Remove all, with the toast that offers it back.
    pub queue_undo: Option<(QueueList, std::time::Instant)>,
    /// Only the mini player is shown.
    pub mini: bool,
    /// The step the first-mix tour is on, while it runs.
    pub tour: Option<usize>,
    /// What is carried, the pointer carrying it and where that is.
    pub carry: Option<(Carried, u64, (f32, f32))>,
    /// How far the list under the finger is pulled down past its top.
    pub pull: f32,
    /// The gap that list has open at its top, when a pull last asked for a refresh, and the scans under way.
    pub gap: f32,
    pub refresh: Option<std::time::Instant>,
    gap_at: std::time::Instant,
    scans: u32,
    /// The view last written down, to open on next time.
    view_kept: View,
    /// No window shows the app: it runs behind another, or with the screen off.
    pub hidden: bool,
    /// Since when, hidden, nothing has played or been asked of the sound; and whether its device was let go for it.
    quiet: Option<std::time::Instant>,
    pub resting: bool,
    /// No frame was drawn yet. The sound's device is opened after the first one, which need not wait for it.
    pub fresh: bool,
    /// Ticks run since launch, counted up to `START_TICKS`: their stages are timed while the app comes up.
    start_ticks: u8,
    /// When the last look through the music folders ended.
    scanned: Option<std::time::Instant>,
    /// Whether a scan was asked for while one was under way.
    scan_again: bool,
    /// The lyrics: how far the reader moved them off the line being sung, how far down they are shown, when
    /// the wheel last moved them, when they were last drawn and where.
    pub lyrics_pull: f32,
    pub lyrics_at: f32,
    /// The lyrics as last laid out, and what they were laid out for: only the line being sung changes each frame.
    pub lyrics_laid: Option<(LaidFor, Vec<Laid>)>,
    pub lyrics_touch: Option<std::time::Instant>,
    pub lyrics_seen: std::time::Instant,
    pub lyrics_area: Rect,
    /// A text field was touched: the phone's keyboard is wanted, even if it was up before.
    keys_asked: bool,
    /// The app's and the streaming page's last messages, to show each new one once.
    last_msgs: [String; 2],
    /// How the decks were last told to stop when paused: Listen's way there, the DJ's elsewhere.
    pausing: Option<sugar_engine::Stop>,
    /// What plays, as the system's media controls show it.
    media: crate::media::Media,
    pub out_rate: u32,
    pub auto: Option<Auto>,
    /// Listen's page, by [`Target::ListenTab`]'s numbering.
    pub listen_tab: u8,
    /// A deck Listen loads to play: it starts, or is mixed into, once a load asked for after this one has ended
    /// there, be it of the very song the deck held.
    pub listen_start: Option<(usize, u64, std::time::Instant)>,
    /// The idle deck the queue's first song was readied on: songs queued after it wait their turn.
    pub queue_readied: Option<usize>,
    /// The deck Listen last started or mixed into: while both play, it is the song coming on.
    pub listen_newest: Option<usize>,
    /// The online song last asked for by a tap, and when: the same asked again before it sounds is one fetch.
    pub listen_asked: Option<(String, std::time::Instant)>,
    /// A test loop's timed run, on a test phone.
    pub trial: Option<crate::trial::Trial>,
    /// The songs Listen has played, oldest first, for going back.
    listen_played: Vec<String>,
    /// The song playing shows its words in place of its cover.
    pub listen_words: bool,
    /// Over the full-screen video, the lines being sung at its foot. Off at first: the video plays bare.
    pub film_lines: bool,
    /// The words last chosen over the full-screen video, which a tap on its mic brings back: `1` the lines at
    /// its foot, `2` the words in full.
    pub film_pick: u8,
    /// The cover given over to pictures the music draws.
    pub listen_vis: bool,
    /// The visualizer shown bare, without the line being sung over it.
    pub listen_vis_bare: bool,
    /// The song's music video in place of the visualizer (off until picked there), and what fetches, matches,
    /// keeps and decodes the videos while it is.
    pub listen_video: bool,
    pub videos: Option<crate::video::Videos>,
    /// The song played before the one playing, whose video is kept for going back.
    video_before: Option<crate::video::Song>,
    video_prev_now: Option<crate::video::Song>,
    /// How the videos are laid together through a mix now, and what picks and paces it.
    pub video_look: Option<sugar_ui::Vj>,
    video_director: crate::video::vj::Director,
    /// On its side, the player given the whole screen.
    pub listen_full: bool,
    /// The music video asked to cover the whole window: kept from song to song for this run, shown while a
    /// video does, and the page back while none does.
    pub listen_film: bool,
    /// What the player's pages keep between frames.
    pub listen: crate::listen::Player,
    /// The search box of the top bar, over the decks.
    pub find: crate::find::Find,
    pub view: View,
    /// When the view last changed, for its fade in.
    pub view_at: Option<std::time::Instant>,
    /// The control a finger last let go of, and when, for its face to ease back up.
    pub let_go: Option<Box<(Target, std::time::Instant)>>,
    pub show_fx: bool,
    pub show_samplers: bool,
    /// Each deck's effect slots' output level and delay, the delay as its control's place (see [`delay_of`]).
    pub fx_more: [[(f32, f32); 3]; DECKS],
    /// Each sound's strength (drive), volume and delay place, by its place in the sample list; full and on the
    /// beat for one not here.
    pub sound_sets: Vec<(usize, [f32; 3])>,
    /// The sound last played from a pad, whose three controls the sampler shows.
    pub sample_pick: usize,
    /// Sounds waiting out their delay: when, which and on what slot.
    /// The effect slots' kept levels and delays went to the engine.
    fx_more_sent: bool,
    /// A controller moved a stem's strength: it is kept when the knob rests.
    levels_due: bool,
    /// The large waveforms in the wide Perform mode.
    pub show_waves: bool,
    /// The library over the whole wide Perform mode.
    pub lib_expanded: bool,
    /// The browser under the decks shows the streaming hub, not the collection.
    pub lib_hub: bool,
    /// Whether the DJ view was up last frame: its models load as it opens.
    dj_loaded: bool,
    /// The streaming hit the controller's knob points at.
    pub hub_pick: Option<usize>,
    /// The side panel right of the library.
    pub side_panel: bool,
    pub side_tab: u8,
    /// Folded sidebar sections, one bit each.
    pub folded: u8,
    /// The Near BPM chip's tolerance, a place in `NEAR_BPM`.
    pub near_bpm: u8,
    /// The fewest stars the Rated chip lets through.
    pub min_stars: u8,
    /// The chip whose editor is open.
    pub chip_menu: Option<u8>,
    /// The playlist being renamed, and the name so far.
    pub naming: Option<Shelf>,
    /// The mix in Prepare whose name the name window is typing, when it is one.
    pub naming_mix: Option<usize>,
    /// Whether the name window types that mix's notes rather than its name.
    pub naming_note: bool,
    /// Whether the name window types the export sheet's artist.
    pub naming_artist: bool,
    /// The name window takes the Last.fm username, for Flow's history.
    pub naming_lastfm: bool,
    /// The name window renames this karaoke singer.
    pub naming_singer: Option<usize>,
    /// The name window types a field of Prepare's track editor: see `sugar::prepare::track`.
    pub naming_track: Option<u8>,
    /// A song Prepare's track editor loaded on a free deck: the deck, where to play from (none: held) and
    /// whether its stems are made.
    pub(crate) prep_load: Option<(usize, Option<f64>, bool)>,
    /// The player's Lists page has one of them open.
    pub listen_list: bool,
    /// Each deck's effect unit: three slots (effect, on, knob), then the dry/wet mix.
    pub fx: [FxUnit; DECKS],
    /// With four decks, whether each side shows its second deck (C on the left, D on the right).
    pub layer: [bool; 2],
    /// All four decks are on the screen at once, so none is behind another to be brought forward.
    pub spread: bool,
    /// The slot whose effect list is open.
    pub fx_menu: Option<(usize, usize)>,
    /// The Beat FX unit under the mixer, and whether its effect list is open.
    pub beat_fx: BeatFx,
    pub beat_menu: bool,
    /// The browser's lists column: which tab shows, whether it is hidden, and whether the filter chips show.
    pub lists_tab: u8,
    pub lists_hidden: bool,
    /// The sidebar's width as last dragged, and what the last frame left it room for: the most and the start-out.
    pub lists_width: Option<f32>,
    pub lists_room: (f32, f32),
    /// The side panel's width as dragged, kept; none is its width by the window.
    pub side_width: Option<f32>,
    /// The band the side panel sits in, how wide, and the panel's width there by default.
    pub side_room: (f32, f32),
    /// The DJ view's split kept per view shape as shares of the room, none where it starts out; what the last frame
    /// laid out for each shape; and the divider held with the heights and the height it was taken at.
    pub splits: [Option<[f32; 3]>; crate::sugar::panes::SHAPES],
    pub pane_rooms: [crate::sugar::panes::Room; crate::sugar::panes::SHAPES],
    pub pane_grab: Option<([f32; 3], f32)>,
    pub filter_bar: bool,
    /// The words are typed in the list's own search, so the top bar's box stays shut.
    pub list_typing: bool,
    /// Whether songs of the rows in sight were last wanted ready ahead of a tap.
    ahead_wanted: bool,
    /// The player's song playing on unbroken since when, by deck and load, and the load whose next song was got.
    steady: Option<(usize, u64, std::time::Instant)>,
    next_got: Option<(usize, u64)>,
    /// The version of the player's line last told the hub to get ready.
    line_told: u64,
    /// The slot whose parameters are open, and where they stand.
    pub fx_edit: Option<(usize, usize)>,
    pub fx_params: FxParams,
    /// The held tag whose menu is open.
    pub tag_menu: Option<usize>,
    pub name_buf: String,
    /// The large waveforms' zoom, in doublings closer; 0 is the default.
    pub wave_zoom: f32,
    /// The zoom as last written to disk.
    zoom_kept: f32,
    /// The modifiers held as the last wheel step came, and whether it came in pixels from a trackpad.
    pub wheel_mods: Mods,
    pub wheel_pixels: bool,
    /// Where the last wheel step went and when, so a wheel keeps to it.
    wheel_last: Option<(f32, f32, std::time::Instant)>,
    /// Each deck's waveform under a hand, its wheel's pull and since when, and its flick going on.
    wave_grab: [Option<WaveGrab>; DECKS],
    wave_bend: [Option<std::time::Instant>; DECKS],
    wave_coast: [Option<WaveGrab>; DECKS],
    wave_pinch: Option<WavePinch>,
    wave_glide: [Option<WaveGlide>; DECKS],
    /// The large waveforms' height, each step a fifth taller; 0 is the default.
    pub wave_height: i8,
    /// The library's filter chips that are on, one bit per `FILTERS` entry.
    pub filters: u8,
    pub search_focus: bool,
    /// The top bar drew the search box this frame, so the library leaves out its own.
    pub search_in_bar: bool,
    pub hub: crate::hub::Hub,
    pub hub_area: Rect,
    /// Where the Related tab's list is, how far down it is scrolled, how far it can be, and the track it is of.
    pub related_area: Rect,
    pub related_scroll: f32,
    pub related_reach: f32,
    pub related_of: String,
    pub shelf: Shelf,
    pub playlists: Vec<(String, Vec<String>)>,
    /// Tags: each a name and the tracks wearing it.
    pub tags: Vec<(String, Vec<String>)>,
    /// The library's genres and styles, each with its tracks' keys, found online; the tracks no source knew
    /// are under the empty name, so they are not asked about again.
    pub genres: Vec<(String, Vec<String>)>,
    /// Each song as Flow perceives it, by its key.
    pub(crate) profiles: crate::flow::perceive::Profiles,
    /// Where the caret is in the field typed into, and the stretch chosen.
    pub caret: crate::edit::Caret,
    /// Counts the changes made here to the field's words or caret, for the phone's keyboard to follow.
    pub typed_rev: u32,
    /// Where each character's edge is across the field shown, from its `field_from`th character.
    pub field_xs: Vec<f32>,
    pub field_from: usize,
    field_tap: Option<std::time::Instant>,
    genres_asking: bool,
    genres_found: u32,
    /// Goes up each time the collection changes, so what is worked out from all of it is worked out again.
    lib_rev: u64,
    /// The stage counts and the folders, and the collection and marks they were made from.
    tallies: Option<Tallies>,
    /// Which genre each track's row names, and the genres that was read from (see [`Self::genres_ready`]).
    genre_by: ((usize, usize, u64), HashMap<String, usize>),
    genres_rev: u64,
    /// The size of the file last asked about: which track of which collection, and what the disk said.
    sized: std::cell::Cell<Option<(usize, u64, Option<u64>)>>,
    /// The library's tracks played, each once, the last played first; and every play, from the player and decks.
    pub history: Vec<u32>,
    pub plays: crate::plays::Plays,
    /// The player's History page asks again to clear it.
    pub clear_ask: bool,
    /// Which plays the History page shows: all, the player's or the decks'.
    pub history_side: u8,
    /// When a page of the player was last pulled down to look again.
    pub refreshed: Option<std::time::Instant>,
    /// Tracks put aside for later: each its key, then its title and artist.
    pub sidelist: Vec<(String, Vec<String>)>,
    /// Tracks linked by hand, and those played one after another.
    pub links: crate::related::Pairs,
    pub played: crate::related::Pairs,
    /// Automix's list: each track's key, then its title and artist.
    pub queue: Vec<(String, Vec<String>)>,
    /// The Prepare view's own state.
    pub prepare: crate::sugar::prepare::Prepare,
    pub lights: crate::lights::Lights,
    /// The Create view's project and state.
    pub create: crate::sugar::create::Create,
    pub games: crate::games::Games,
    /// The lighting console: programmer, pools, cues and playbacks.
    pub console: crate::sugar::lighting::desk::Desk,
    /// The keys of Automix's list in the order they were put on it, for As listed to go back to.
    queue_listed: Vec<String>,
    /// Tracks got from the streaming services: the file, then its title, artist and service.
    pub streamed: Vec<(String, Vec<String>)>,
    /// Online songs on playlists, kept with what their rows show: see [`crate::store::save_net_songs`].
    pub net_songs: Vec<(String, Vec<String>)>,
    /// The rows of the playlist the player shows, its songs and online songs in the list's order; empty when the
    /// page is the library's own rows.
    pub list_rows: Vec<ListRow>,
    /// The playlist row carried by its handle, and where the finger is.
    pub list_held: Option<(usize, f32)>,
    /// How many tracks the last look through the music folders found.
    pub found: usize,
    /// How many of the entries are mixes recorded here.
    pub mixes: usize,
    /// The collection's health, counted after each look through the folders and when the settings open.
    pub health: library::Health,
    /// Keys moved from where they shipped, and the shipped key of the action now waiting for its new key.
    pub binds: Vec<(char, char)>,
    pub binding: Option<char>,
    /// The keys down now, each with what ends when it goes up; a key down already does not act again.
    pub held_keys: Vec<(char, Held)>,
    /// The list track waiting or playing on each deck; it stays on the list until it has played.
    pub mix_held: [Option<String>; 2],
    /// The tracks Auto pick chose or followed lately, not to be chosen again yet.
    pub mix_picked: Vec<String>,
    /// The player's song is paused for another app's sound, to go on after it.
    pub yielded: bool,
    /// The first row shown of Automix's list and of the Sidelist, and how many of each are.
    pub side_top: [usize; 2],
    pub side_rows: [usize; 2],
    pub order_menu: bool,
    /// The menu of the YouTube account's channels is open.
    pub channel_menu: bool,
    /// Which of Automix's settings has its choices open.
    pub mix_menu: Option<crate::settings::Opt>,
    /// The row of Automix's list being dragged, and where the finger is.
    pub queue_drag: Option<(usize, f32)>,
    /// When a carried row held past its list's end last stepped the list.
    list_edge: Option<std::time::Instant>,
    pub track_menu: Option<u32>,
    pub settings: crate::settings::Settings,
    /// The open settings page.
    pub prefs: Option<usize>,
    /// The setting whose choices are open, and where.
    pub pref_menu: Option<(crate::settings::Opt, f32, f32)>,
    /// The setting's menu last open, kept while it fades out.
    pub pref_menu_was: Option<(crate::settings::Opt, f32, f32)>,
    /// The Sound page's open menu, and where.
    pub page_menu: Option<(PageMenu, f32, f32)>,
    /// The lines of an open mapping menu: label, what it picks (None for every mapping), whether in use, a hint.
    pub ctl_menu: Vec<(String, Option<djsugar_controllers::MappingChoice>, bool, &'static str)>,
    /// The own mapping a delete was asked for, to be tapped again.
    pub ctl_sure: Option<String>,
    /// The mapping editor, while open.
    pub editor: Option<Box<crate::editor_ui::Editor>>,
    pub app_menu: bool,
    /// How far the settings page is scrolled, and how far it can go.
    pub prefs_scroll: crate::listen::motion::Scroll,
    /// The settings' springs: the page sliding in, its tab's mark, switches and menus on their way.
    pub prefs_motion: crate::listen::motion::Springs,
    /// The controller whose mapping is being picked on the controllers page.
    pub ctl_pick: Option<String>,
    /// The output devices to pick from, listed once the settings show them.
    pub outputs: Option<Vec<String>>,
    /// The callback lengths the main output takes, read as the buffer size menu opens; None where it does not say.
    pub buffer_range: Option<(u32, u32)>,
    /// The outputs as kept, and how each stands.
    pub outs: Vec<crate::settings::Out>,
    pub route_status: Vec<String>,
    /// Each output's level meter, falling back slowly from its peaks.
    pub route_levels: Vec<f32>,
    /// The channels of the device whose pairs the open menu lists; 0 not known.
    pub out_channels: u16,
    /// While the outputs are being timed: since when, and the microphone to go back to after.
    pub calibrating: Option<(std::time::Instant, Option<Option<String>>)>,
    /// How the last lining up went.
    pub calibrated: Option<String>,
    /// The settings page to show again once what it opened, a sample picker or an effect menu, closes.
    back_to_prefs: Option<usize>,
    pub prefs_max: f32,
    /// Ctrl+Q asked the app to close.
    pub quit: bool,
    /// The question whether to quit is on screen.
    pub quit_ask: bool,
    /// The import or export dialog, while open.
    pub interop: Option<crate::interop::Dialog>,
    /// The held playlist whose menu is open.
    pub list_menu: Option<usize>,
    /// The deck to start once its track has loaded.
    play_on_load: Option<usize>,
    /// Where the track menu was opened.
    pub menu_at: (f32, f32),
    /// The column chooser, from a held or right-clicked column heading.
    pub column_menu: bool,
    /// Columns the DJ hid, one bit per column.
    pub hidden_cols: u8,
    /// The open menu's open submenu.
    pub submenu: Option<u8>,
    pub station: Station,
    pub wins: crate::float::Wins,
    pub studio: crate::float::Studio,
    /// The voice being recorded onto a studio pad.
    studio_take: Option<djsugar_engine::capture::Capture>,
    /// The studio's pads have been put on their sampler slots.
    studio_ready: bool,
    /// The studio's pads given their sounds so far at start, one a tick: all at once held the first frame 19 ms.
    studio_put_at: usize,
    /// The ducking depth the mic window set, finer than the settings' choices.
    mic_depth: Option<f32>,
    /// When the mic window or the studio last changed something to keep.
    float_dirty: Option<std::time::Instant>,
    pub cue_menu: Option<(usize, usize, f32, f32)>,
    pub grid_menu: Option<usize>,
    pub meta: Vec<Option<library::Meta>>,
    pub sort: (library::Column, bool),
    pub selected: Option<u32>,
    analysis: Arc<std::sync::atomic::AtomicU32>,
    pub store: crate::store::Store,
    /// The file the mix is being recorded to.
    pub recorder: Option<std::path::PathBuf>,
    /// Flow's plan for the pair on the decks, by their loads, and the plan under way.
    pub(crate) flow_plan: Option<(u64, u64, crate::flow::Plan)>,
    /// Flow's pad part plays.
    flow_pads_on: bool,
    /// Flow's captured-sample layer in the mix, and whether it started.
    flow_sample: Option<(crate::flow::capture::Layer, bool)>,
    /// A remix moment playing over the song on its own (from and to its one deck), when the listener last
    /// touched the decks, when Flow last moved, and the bar last asked whether to remix.
    flow_remix: Option<crate::flow::Run>,
    flow_touch: Option<std::time::Instant>,
    flow_moved: Option<std::time::Instant>,
    /// The plan being made on a worker, if one is.
    flow_asking: Option<FlowAsking>,
    /// The home watchdog's last tick and each control's gap from home when it began gliding back.
    flow_watch: (Option<std::time::Instant>, Vec<(String, String, f64)>),
    /// What the plan was made on: each deck's grid tempo and length in s, to plan again when they change.
    flow_planned_on: [(f32, f64); 2],
    /// When the hub's knowledge of the owner was last made, and of which plays and library.
    known_at: Option<(std::time::Instant, u64, usize)>,
    /// The songs as heard when the plan was made: new analysis that hears them alike replans nothing.
    flow_planned_auras: Option<Box<(crate::flow::Aura, crate::flow::Aura)>>,
    /// Each deck's last play or pause asked and when: the engine tells of it a few blocks late.
    play_asked: [Option<(bool, std::time::Instant)>; DECKS],
    /// What each deck's analysis amounted to when its song was last planned on; see [`State::flow_heard_of`].
    flow_seen: [u64; 2],
    /// Where each deck's song came in, its load number and seconds, so it plays long enough before it goes.
    flow_entered: [(u64, f64); 2],
    /// When the mix under way started, so the engine's first word after it is not read as a takeover.
    flow_begun: Option<std::time::Instant>,
    /// How the last mix's start was timed, for the listening harness.
    pub(crate) flow_start_at: Option<crate::flow::timing::Start>,
    flow_remix_bar: i64,
    flow_perform: Option<crate::flow::perform::Run>,
    /// Flow's ride through the song playing alone: its lanes, and every control as it found them.
    flow_ride: Option<crate::flow::ride::Ride>,
    flow_perform_layer: Option<(crate::flow::perform::Family, [f32; crate::flow::perform::NX])>,
    flow_perform_wait: Option<crate::flow::perform::Wait>,
    /// Moves found unplayable on a deck's song (its load number, the families): never drawn again for it, as each
    /// draw composed a program to find out, every few seconds.
    flow_perform_out: [(u64, Vec<crate::flow::perform::Family>); DECKS],
    /// In-song moves drawn on each deck's song (its load number, how many): spaced by `perform::moment_gap`, not capped.
    flow_moves: [(u64, u32); DECKS],
    /// How far the player's song has got (its load number, the furthest second, since when): a song that gets
    /// no further for long is stuck in a loop and let out of it.
    flow_progress: [(u64, f64, std::time::Instant); DECKS],
    /// The next song's load whose samples were asked for ahead, for a tease.
    flow_tease_asked: u64,
    /// The load an in-song edit was played on: one a song.
    flow_edited: u64,
    /// A played-out remix moment whose controls go home on this frame of its deck (and that deck's load).
    flow_home: Option<(crate::flow::Run, f64, u64)>,
    /// A played-out moment whose effect slots are checked once their tails have rung out.
    flow_fx_due: Option<(crate::flow::Run, std::time::Instant, bool)>,
    /// The stem the deck menu's capture cuts from.
    pub capture_stem: crate::flow::capture::Stem,
    flow: Option<crate::flow::Run>,
    flow_last: Option<crate::flow::Kind>,
    /// Flow's set planner: the seed, the owner's taste and what it learnt from his skips.
    pub(crate) flow_seq: crate::flow::sequence::State,
    /// Flow's pick from the songs offered online, learnt from skips, and the scenes the radios show.
    flow_station: crate::flow::station::Learner,
    flow_scenes: crate::flow::station::Scenes,
    /// The artists Flow mixed from, newest last, as they sound.
    flow_station_heard: Vec<String>,
    /// Each deck's lyric index for Flow, by the load it was built for, and how rare words are over them.
    flow_lyrics: [Option<(u64, crate::flow::lyrics::Index)>; 2],
    flow_rarity: crate::flow::lyrics::Rarity,
    /// The set planner's pick for the next song, by its key, with its score.
    flow_pick: Option<(String, f32)>,
    /// The set planner's prefetch picks, by key, as last asked.
    flow_ahead: Vec<String>,
    /// What each song got ready ahead has, by key, and whether a song is being got ready now.
    ahead_ready: HashMap<String, crate::flow::feedback::Ready>,
    ahead_busy: Arc<std::sync::atomic::AtomicBool>,
    /// A tempo bend left by a mix called off, easing home per deck: the bend, the deck's own tempo then, since.
    flow_ease: [Option<(f64, f64, std::time::Instant)>; 2],
}

/// Where the videos' clock for their hits starts.
static VIDEO_EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

#[derive(Debug, Clone, Copy)]
pub struct Auto {
    pub next: usize,
    pub fade: Option<(usize, f64, f64)>,
    /// Started with tracks on its list, so it plays that and not the list on screen.
    pub listed: bool,
    /// Asked to mix now, without waiting for the track's end.
    pub now: bool,
    /// Which deck the bass is cut on through this mix: neither yet, the incoming, the outgoing.
    bass: u8,
    /// Paused by the listener: nothing is started until play is pressed.
    held: bool,
    /// The next mix is a short one, as a song picked or skipped by hand.
    quick: bool,
    /// The player's line of songs: its mixes stay the player's (a short crossfade, each song at its own
    /// tempo), whichever page is turned to.
    plain: bool,
    /// A hand was put on the decks between the player's mixes: the tempo and sync the DJ set are left as they
    /// are, the mixes stay the player's. Taken back when the player page is turned to again.
    dj_tempo: bool,
    /// The player's line: with the player set to Flow it stays Flow's on the decks' page, its plan and
    /// tempos Flow's, as on the player's.
    player: bool,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State").field("focus", &self.focus).finish()
    }
}

pub fn bands(t: &Track, per: usize) -> Box<[[u8; 4]]> {
    let k = |hz: f32| 1.0 - (-std::f32::consts::TAU * hz / t.rate as f32).exp();
    let (kl, kh) = (k(220.0), k(2500.0));
    let (mut lo, mut lohi) = (0.0f32, 0.0f32);
    t.frames
        .chunks(per)
        .map(|c| {
            let mut m = [0.0f32; 4];
            for s in c {
                let x = (s[0] + s[1]) * 0.5;
                lo += kl * (x - lo);
                lohi += kh * (x - lohi);
                let (l, mid, h) = (lo, lohi - lo, x - lohi);
                m[0] = m[0].max(x.abs());
                m[1] = m[1].max(l.abs());
                m[2] = m[2].max(mid.abs());
                m[3] = m[3].max(h.abs());
            }
            m.map(|v| (v.min(1.0) * 255.0) as u8)
        })
        .collect()
}

fn peaks(t: &Track, bins: usize, per: usize) -> Box<[u8]> {
    let f = &t.frames;
    let per = if per == 0 { f.len().div_ceil(bins).max(1) } else { per };
    f.chunks(per)
        .map(|c| {
            let m = c.iter().fold(0.0f32, |m, s| m.max(s[0].abs()).max(s[1].abs()));
            (m.min(1.0) * 255.0) as u8
        })
        .collect()
}

impl State {
    pub fn new(control: Option<Control>, read: Reader, status: Option<String>, out_rate: u32) -> Self {
        #[cfg(test)]
        crate::no_test_cache();
        let panes_kept = crate::store::load_panes().map(|t| crate::sugar::panes::read(&t)).unwrap_or_default();
        let fx = std::array::from_fn(|d| control.as_ref().map_or(([(0, false, 0.5); 3], 1.0), |c| c.fx(d)));
        let mut pads = [[0; 8 * BANKS]; 2];
        for (i, p) in pads.iter_mut().flatten().enumerate() {
            *p = i.min(SAMPLES.len().saturating_sub(1));
        }
        let desk = control.as_ref().map(Control::desk);
        let fresh = control.is_some();
        let sounds = crate::store::sounds();
        let zoom_kept = crate::store::load_wave_zoom().map_or(0.0, |z| zoom_read(&z));
        let levels = crate::store::load_levels::<DECKS>(SAMPLES, &sounds);
        let mut s = Self {
            desk,
            control,
            telemetry: Telemetry::default(),
            seen_mixer: Default::default(),
            told: [(0.0, std::time::Instant::now()); DECKS],
            decks: std::array::from_fn(|d| DeckUi { stem_levels: levels.stems[d], ..DeckUi::new() }),
            fx_more: levels.fx,
            sound_sets: levels.sounds,
            sample_pick: 0,
            fx_more_sent: false,
            levels_due: false,
            crossfader: 0.0,
            samples: vec![false; SAMPLES.len()],
            pads: crate::store::load_pads(SAMPLES, &sounds).unwrap_or(pads),
            sounds,
            bank: [0; 2],
            picker: None,
            take: None,
            choosing: false,
            cut: None,
            cut_plays: 0,
            picker_scroll: 0.0,
            picker_tab: 0,
            glide: [None; DECKS],
            gains_at: std::time::Instant::now(),
            picker_grid: Picker::default(),
            keys: Default::default(),
            entries: library::samples()
                .into_iter()
                .chain(streamed(&crate::store::load_streamed(), &OnDisk::new()))
                .collect(),
            shown: Vec::new(),
            query: String::new(),
            focus: 0,
            browser: None,
            scroll: 0.0,
            scroll_drawn: 0.0,
            row_h: 22.0,
            library: Rect::new(0.0, 0.0, 0.0, 0.0),
            hits: Vec::with_capacity(128),
            drags: Vec::new(),
            hovered: None,
            carry: None,
            pull: 0.0,
            gap: 0.0,
            refresh: None,
            gap_at: std::time::Instant::now(),
            scans: 0,
            scanned: None,
            scan_again: false,
            lyrics_pull: 0.0,
            lyrics_at: 0.0,
            lyrics_laid: None,
            lyrics_touch: None,
            lyrics_seen: std::time::Instant::now(),
            lyrics_area: Rect::default(),
            keys_asked: false,
            jog: [Jog::default(); DECKS],
            last_press: None,
            read,
            jobs: channel(),
            status,
            toast: None,
            queue_undo: None,
            hearing: None,
            tour: None,
            #[cfg(target_os = "android")]
            awake: false,
            mini: false,
            last_msgs: Default::default(),
            pausing: None,
            media: Default::default(),
            out_rate,
            auto: None,
            listen_tab: 0,
            listen_start: None,
            queue_readied: None,
            listen_newest: None,
            listen_asked: None,
            trial: None,
            listen_played: Vec::new(),
            listen_words: false,
            film_lines: false,
            film_pick: 1,
            listen_vis: false,
            listen_vis_bare: false,
            listen_video: {
                // Videos are never kept from one run to the next.
                let _ = std::fs::remove_dir_all(crate::video::dir());
                false
            },
            videos: None,
            video_before: None,
            video_prev_now: None,
            video_look: None,
            video_director: crate::video::vj::Director::default(),
            listen_full: false,
            listen_film: false,
            listen: crate::listen::Player::default(),
            find: crate::find::Find::default(),
            view: View::last(),
            view_kept: View::last(),
            hidden: false,
            quiet: None,
            resting: fresh,
            fresh,
            start_ticks: 0,
            view_at: None,
            let_go: None,
            show_fx: false,
            show_samplers: false,
            show_waves: true,
            lib_expanded: false,
            lib_hub: false,
            dj_loaded: false,
            hub_pick: None,
            wave_zoom: zoom_kept,
            zoom_kept,
            wheel_mods: Mods::default(),
            wheel_pixels: false,
            wheel_last: None,
            wave_grab: [None; DECKS],
            wave_bend: [None; DECKS],
            wave_coast: [None; DECKS],
            wave_pinch: None,
            wave_glide: [None; DECKS],
            wave_height: 0,
            filters: 0,
            search_focus: false,
            search_in_bar: false,
            hub_area: Rect::default(),
            related_area: Rect::default(),
            related_scroll: 0.0,
            related_reach: 0.0,
            related_of: String::new(),
            hub: crate::hub::Hub::new(crate::store::dir().unwrap_or_else(std::env::temp_dir).join("youtube_cache")),
            shelf: Shelf::Tracks,
            playlists: crate::store::load_playlists(),
            tags: crate::store::load_tags(),
            genres: crate::store::load_genres(),
            profiles: Default::default(),
            caret: crate::edit::Caret::default(),
            typed_rev: 0,
            field_xs: Vec::new(),
            field_from: 0,
            field_tap: None,
            genres_asking: false,
            genres_found: 0,
            lib_rev: 0,
            tallies: None,
            genre_by: ((usize::MAX, 0, 0), HashMap::new()),
            genres_rev: 0,
            sized: std::cell::Cell::new(None),
            history: Vec::new(),
            plays: crate::plays::Plays::load(),
            clear_ask: false,
            history_side: 0,
            refreshed: None,
            sidelist: crate::store::load_sidelist(),
            links: crate::store::load_links(),
            played: crate::store::load_played(),
            queue: crate::store::load_queue(),
            prepare: Default::default(),
            lights: Default::default(),
            create: Default::default(),
            games: Default::default(),
            console: Default::default(),
            queue_listed: crate::store::load_queue().into_iter().map(|t| t.0).collect(),
            net_songs: crate::store::load_net_songs(),
            list_rows: Vec::new(),
            list_held: None,
            streamed: {
                let saved = crate::store::load_streamed();
                crate::wrong_tidal::sweep(saved.clone());
                saved
            },
            found: 0,
            mixes: 0,
            health: library::Health::default(),
            layer: [false; 2],
            spread: false,
            binds: crate::store::load_keys(),
            binding: None,
            held_keys: Vec::new(),
            mix_held: [None, None],
            mix_picked: Vec::new(),
            yielded: false,
            side_top: [0; 2],
            side_rows: [0; 2],
            order_menu: false,
            channel_menu: false,
            mix_menu: None,
            queue_drag: None,
            list_edge: None,
            track_menu: None,
            settings: crate::settings::Settings::load(),
            fx,
            fx_menu: None,
            beat_fx: BeatFx::default(),
            beat_menu: false,
            lists_tab: 0,
            lists_hidden: false,
            lists_width: panes_kept.1,
            side_width: crate::store::load_panes().and_then(|t| crate::sugar::panes::side_read(&t)),
            side_room: (0.0, 0.0),
            lists_room: (crate::sugar::panes::LISTS_MOST, 0.0),
            splits: panes_kept.0,
            pane_rooms: Default::default(),
            pane_grab: None,
            filter_bar: false,
            list_typing: false,
            ahead_wanted: false,
            steady: None,
            next_got: None,
            line_told: 0,
            fx_edit: None,
            fx_params: [0.5; djsugar_engine::MAX_PARAMETERS],
            hidden_cols: 0,
            side_panel: false,
            side_tab: 0,
            folded: 0,
            near_bpm: 2,
            min_stars: 1,
            chip_menu: None,
            naming: None,
            naming_mix: None,
            naming_note: false,
            naming_track: None,
            prep_load: None,
            naming_artist: false,
            naming_lastfm: false,
            naming_singer: None,
            listen_list: false,
            tag_menu: None,
            name_buf: String::new(),
            prefs: None,
            pref_menu: None,
            pref_menu_was: None,
            page_menu: None,
            ctl_menu: Vec::new(),
            ctl_sure: None,
            editor: None,
            app_menu: false,
            prefs_scroll: Default::default(),
            prefs_motion: Default::default(),
            ctl_pick: None,
            outputs: None,
            buffer_range: None,
            outs: crate::settings::outputs(),
            route_status: Vec::new(),
            route_levels: Vec::new(),
            out_channels: 0,
            calibrating: None,
            calibrated: None,
            back_to_prefs: None,
            prefs_max: 0.0,
            quit: false,
            quit_ask: false,
            interop: None,
            list_menu: None,
            column_menu: false,
            play_on_load: None,
            menu_at: (0.0, 0.0),
            submenu: None,
            station: Station::default(),
            wins: crate::float::Wins::default(),
            studio: crate::float::Studio::default(),
            studio_take: None,
            studio_ready: false,
            studio_put_at: 0,
            mic_depth: None,
            float_dirty: None,
            cue_menu: None,
            grid_menu: None,
            meta: Vec::new(),
            flow_seq: Default::default(),
            flow_station: Default::default(),
            flow_scenes: Default::default(),
            flow_station_heard: Vec::new(),
            flow_lyrics: [None, None],
            flow_rarity: Default::default(),
            flow_pick: None,
            flow_ahead: Vec::new(),
            ahead_ready: HashMap::new(),
            ahead_busy: Arc::default(),
            sort: (library::Column::Index, true),
            selected: None,
            analysis: Arc::default(),
            store: crate::store::Store::open(),
            recorder: None,
            flow_plan: None,
            flow_pads_on: false,
            flow_sample: None,
            flow_remix: None,
            flow_touch: None,
            flow_moved: None,
            flow_asking: None,
            flow_watch: (None, Vec::new()),
            flow_planned_on: [(0.0, 0.0); 2],
            known_at: None,
            flow_planned_auras: None,
            play_asked: [None; DECKS],
            flow_seen: [0; 2],
            flow_entered: [(0, 0.0); 2],
            flow_begun: None,
            flow_start_at: None,
            flow_remix_bar: i64::MIN,
            flow_perform: None,
            flow_ride: None,
            flow_perform_layer: None,
            flow_perform_wait: None,
            flow_perform_out: Default::default(),
            flow_moves: [(0, 0); DECKS],
            flow_progress: [(0, 0.0, crate::clock::now()); DECKS],
            flow_tease_asked: 0,
            flow_edited: 0,
            flow_home: None,
            flow_fx_due: None,
            capture_stem: crate::flow::capture::Stem::Mix,
            flow: None,
            flow_last: None,
            flow_ease: [None; 2],
        };
        s.hidden_cols = s.settings.get(crate::settings::Opt::HiddenColumns);
        let panel = s.settings.get(crate::settings::Opt::SidePanel);
        s.side_panel = panel > 0;
        s.side_tab = panel.saturating_sub(1).min(crate::sugar::SIDE_TABS.len() as u8 - 1);
        // The visualizer as last left: with videos on, a song tapped asks for its video in the tap's frame.
        if let Some(n) = s.settings.get(crate::settings::Opt::ListenVis).checked_sub(1).filter(|&n| n <= 2) {
            s.listen_vis_mode(n);
            crate::log::note(&format!("the player's visualizer is as last left, way {n} of 0 to 2"));
        }
        s.send_curve();
        s.send(Command::RateRange(s.settings.rate_range()));
        if let Some(d) = &s.desk {
            d.set_bluetooth_auto(s.settings.on(crate::settings::Opt::BleAuto));
        }
        if s.settings.on(crate::settings::Opt::Vinyl) {
            s.send_vinyl();
        }
        s.send_phones();
        djsugar_engine::separation::set_on_load(s.settings.on(crate::settings::Opt::Stems));
        djsugar_engine::separation::set_cache_limit(s.settings.stems_cache());
        djsugar_engine::separation::set_keep(s.settings.stems_kept());
        crate::small_cache::trim_soon();
        crate::skips::set_on(s.settings.on(crate::settings::Opt::SkipNonMusic));
        s
    }

    /// A file the engine can open: library files as they are, built-in
    /// samples written once to the cache.
    /// The whole seconds recorded so far, while the mix is being recorded.
    pub fn recorded_secs(&self) -> Option<u64> {
        self.recorder.as_ref()?;
        Some(self.control.as_ref().and_then(|c| c.recording().ok()).map_or(0, |r| r.1 as u64))
    }

    /// Puts the whole file of deck `d`'s song in place of the part read while it came, at the same point in it
    /// and playing as it was, so the change is not heard as a new start.
    fn whole(&mut self, d: usize, mut l: Loaded) {
        let was = self.telemetry.decks[d];
        let rate = self.decks[d].loaded.as_ref().map_or(l.rate, |w| w.rate);
        let at = was.position * f64::from(l.rate) / f64::from(rate.max(1));
        if let Some(path) = self.on_disk(&l.entry.source)
            && let Some(c) = &mut self.control
            && let Some(sound) = l.sound.take()
        {
            crate::mix::hear(&path, &sound);
            c.load_at(d, &path, sound, at, was.playing);
        }
        self.decks[d].loaded = Some(l);
        self.set_auto_gain(d, true);
    }

    /// Looks again for the lyrics of the file at `p` on every deck that holds it, after a fix from the track menu.
    fn relook_lyrics(&self, p: &std::sync::Arc<std::path::Path>) {
        let ears =
            (self.settings.on(crate::settings::Opt::LyricsOnline), self.settings.on(crate::settings::Opt::LyricsByEar));
        for (d, deck) in self.decks.iter().enumerate() {
            let Some(l) = deck.loaded.as_ref().filter(|l| matches!(&l.entry.source, Source::File(q) if q == p)) else {
                continue;
            };
            let (entry, secs, tx, p) =
                (l.entry.clone(), l.frames as f64 / f64::from(l.rate.max(1)), self.jobs.0.clone(), p.clone());
            std::thread::spawn(move || {
                let kept = crate::lyrics::find(&p, &entry.artist, &entry.title, secs, false);
                let lines = kept.lines.clone();
                let _ = tx.send((Job::Lyrics(d, p.clone(), kept), None));
                words(d, &p, &entry, secs, lines, ears, &tx);
            });
        }
    }

    /// The song menus' fixes for the library's song `i`: 0 wrong lyrics, 1 retime, 2 earlier, 3 later, 4 wrong song.
    pub(crate) fn fix_song(&mut self, i: usize, n: u8) {
        let Some(e) = self.entries.get(i).cloned() else { return };
        let Source::File(p) = e.source.clone() else { return };
        if n == 4 {
            if !p.parent().is_some_and(|d| d.ends_with("youtube_cache")) {
                return;
            }
            let d = self.listen_deck();
            self.hub.rematch(&p, Self::hit_of(&e, &p), true, d);
            self.toast = Some((format!("Matching \"{}\" again", e.title), crate::clock::now()));
            return;
        }
        match n {
            0 => crate::lyrics::refuse(&p),
            1 => crate::lyrics::retime(&p),
            _ => crate::lyrics::nudge(&p, if n == 2 { -0.25 } else { 0.25 }),
        }
        self.relook_lyrics(&p);
    }

    /// What the saved song at `p` is to be matched as: its stamp's name and length, else the library's.
    fn hit_of(e: &Entry, p: &std::path::Path) -> sugar_net::Hit {
        let s = crate::stamp::read(p).unwrap_or_default();
        let or = |a: String, b: &str| if a.is_empty() { b.to_owned() } else { a };
        sugar_net::Hit {
            title: or(s.title, &e.title),
            artist: or(s.artist, &e.artist),
            seconds: s.seconds,
            ..Default::default()
        }
    }

    /// Reloads a deck whose song was replaced in the background, once it is not playing it.
    fn reload_replaced(&mut self) {
        let mut todo = Vec::new();
        let (decks, playing) = (&self.decks, &self.telemetry.decks);
        crate::stamp::take_replaced(|old, new| {
            let on: Vec<usize> = (0..decks.len().min(playing.len()))
                .filter(|&d| {
                    decks[d].loaded.as_ref().is_some_and(|l| matches!(&l.entry.source, Source::File(q) if &**q == old))
                })
                .collect();
            if on.iter().any(|&d| playing[d].playing) {
                return false;
            }
            todo.extend(on.into_iter().map(|d| (d, new.to_path_buf())));
            true
        });
        for (d, new) in todo {
            let at = self.entries.iter().position(|e| matches!(&e.source, Source::File(q) if **q == *new));
            match at {
                Some(i) => {
                    crate::log::note(&format!("deck {}: its song was replaced by a better match, reloaded", d + 1));
                    self.load_deck(d, i);
                }
                None => crate::log::note(&format!(
                    "deck {}: its song was replaced as {}; load it again",
                    d + 1,
                    new.display()
                )),
            }
        }
    }

    /// With Save songs to device off, a streamed song's file is deleted once another takes deck `d`, unless the
    /// other deck has it too.
    fn let_go_streamed(&self, d: usize, was: Option<Loaded>) {
        let Some(Source::File(p)) = was.map(|w| w.entry.source) else { return };
        let on = |n: usize| {
            self.decks[n].loaded.as_ref().is_some_and(|l| matches!(&l.entry.source, Source::File(q) if *q == p))
        };
        let streamed = p.parent().is_some_and(|dir| dir.ends_with("youtube_cache"));
        if streamed && !self.settings.on(crate::settings::Opt::SaveSongs) && !on(0) && !on(1) {
            crate::log::note(&format!("deck {}: {} not saved to the device, deleted after play", d + 1, p.display()));
            let _ = std::fs::remove_file(&p);
        }
        // Songs got ahead and never played go too, once they have waited two hours.
        if !self.settings.on(crate::settings::Opt::SaveSongs)
            && let Some(dir) = p.parent().filter(|dir| dir.ends_with("youtube_cache"))
        {
            let held: Vec<std::path::PathBuf> = (0..self.decks.len())
                .filter_map(|n| match &self.decks[n].loaded.as_ref()?.entry.source {
                    Source::File(q) => Some(q.to_path_buf()),
                    Source::Sample(_) => None,
                })
                .collect();
            let dir = dir.to_path_buf();
            std::thread::spawn(move || {
                for f in crate::stamp::unplayed(&dir, std::time::Duration::from_secs(2 * 3600), &held) {
                    crate::log::note(&format!("{}: got ahead, never played, not saved: deleted", f.display()));
                    let _ = std::fs::remove_file(&f);
                    let _ = std::fs::remove_file(f.with_extension("song"));
                }
            });
        }
    }

    fn on_disk(&self, source: &Source) -> Option<std::path::PathBuf> {
        match source {
            Source::File(p) => Some(p.to_path_buf()),
            Source::Sample(name) => {
                let path = std::env::temp_dir().join("djsugar-samples").join(name);
                if !path.is_file() {
                    std::fs::create_dir_all(path.parent()?).ok()?;
                    std::fs::write(&path, (self.read)(name)?).ok()?;
                }
                Some(path)
            }
        }
    }

    fn play_sample(&mut self, i: usize, slot: Option<usize>, wait: (f64, f64)) {
        let Some(name) = SAMPLES.get(i) else { return };
        let Some(path) = self.on_disk(&Source::Sample(name)) else { return };
        let set = self.sound_set(i);
        if let Some(c) = &mut self.control {
            c.sample(name, path, SAMPLE_GAIN, slot, wait);
            c.sound_set(name, set[0], set[1]);
        }
    }

    fn send(&mut self, c: Command) {
        self.quiet = None;
        if let Command::Play(d, on) = c
            && d < DECKS
        {
            self.play_asked[d] = Some((on, crate::clock::now()));
        }
        // Before the first frame of a window to come, what is asked is only kept: the sound wakes after it.
        if !self.fresh || self.hidden {
            self.rest(false);
        }
        if let Some(ctl) = &mut self.control {
            ctl.send(c);
        }
    }

    /// Moves each gliding deck's tempo on towards the track's own, easing in over [`GLIDE`].
    fn glide_rates(&mut self, now: std::time::Instant) {
        for d in 0..DECKS {
            let Some((from, at)) = self.glide[d] else { continue };
            if self.drags.iter().any(|g| g.target == Some(Target::Rate(d))) {
                self.glide[d] = None;
                continue;
            }
            let t = (now.saturating_duration_since(at).as_secs_f32() / GLIDE.as_secs_f32()).min(1.0);
            let v = from * (1.0 - t * t * (3.0 - 2.0 * t));
            let v = if t >= 1.0 { 0.0 } else { v };
            self.decks[d].rate = v;
            self.send(Command::Rate(d, f64::from(v) * self.settings.rate_range()));
            if t >= 1.0 {
                self.glide[d] = None;
            }
        }
    }

    /// Whether a deck's tempo sits at the track's own, as the fader shows by lighting its middle.
    pub fn at_home(&self, d: usize) -> bool {
        self.decks[d].rate == 0.0
    }

    pub fn animating(&self) -> bool {
        self.glide.iter().any(Option::is_some)
            || self.recorder.is_some()
            || self.telemetry.decks.iter().any(|d| d.playing)
            || !self.drags.is_empty()
            || self.wave_glide.iter().any(Option::is_some)
            || self.wave_coast.iter().any(Option::is_some)
            || self.decks.iter().any(|d| d.loading)
            || self.auto.is_some()
            || self.view_at.is_some_and(|t| crate::clock::elapsed(t) < VIEW_FADE)
            || self.toast.as_ref().is_some_and(|t| crate::clock::elapsed(t.1) < TOAST)
            || self.hub.busy()
            || self.find.busy()
            || crate::estimate::pending()
            || self.hearing.is_some()
            || crate::models::getting().is_some()
            || self.settling()
            || (self.view == View::Lib && self.listen.moving())
            || (self.view == View::Prepare && (self.prepare.moving() || self.prepare.drifting(self)))
            || (self.view == View::Create && self.create.moving())
            || self.games_moving()
            || (self.prefs.is_some() && self.prefs_scroll.moving())
            || self.prefs_motion.moving()
    }

    /// Whether something let go of is still on its way back: a pulled list, lyrics moved by hand.
    fn settling(&self) -> bool {
        self.gap > 0.0
            || self.refresh.is_some()
            || (self.lyrics_pull != 0.0 && self.lyrics_seen.elapsed() < LYRICS_REST)
    }

    /// Whether the refresh a pull asked for is still under way. It shows for a moment even when done at once.
    pub fn refreshing(&self) -> bool {
        let busy = if self.find.pulled {
            self.find.online.waiting()
        } else if self.streaming() {
            self.hub.searching
        } else {
            self.scans > 0
        };
        self.refresh.is_some_and(|t| busy || t.elapsed() < REFRESH_SHOWN)
    }

    /// Sets the gap the pulled list has open for this frame: it follows the finger, stays open while the list
    /// refreshes, and springs shut.
    pub fn pull_gap(&mut self) {
        let dt = crate::clock::since(self.gap_at, 0.1);
        self.gap_at = std::time::Instant::now();
        if !self.refreshing() {
            self.refresh = None;
        }
        if self.pull > 0.0 {
            self.gap = (self.pull * 0.5).min(PULL * 1.5);
            return;
        }
        let to = if self.refresh.is_some() { REFRESHING } else { 0.0 };
        self.gap += (to - self.gap) * (1.0 - (-dt * 14.0).exp());
        if (self.gap - to).abs() < 0.5 {
            self.gap = to;
        }
        if self.gap == 0.0 {
            self.find.pulled = false;
        }
    }

    /// Whether a text field was touched since this was last asked.
    pub fn keys_asked(&mut self) -> bool {
        std::mem::take(&mut self.keys_asked)
    }

    /// The least time between two frames: short while something on screen moves, long while the screen only
    /// waits on a download or a search, so a waiting phone stays cool.
    pub fn frame_gap(&self) -> std::time::Duration {
        self.pace().gap().0
    }

    /// What on screen wants it drawn again, for how often it is drawn.
    pub fn pace(&self) -> Pace {
        let held = self.recorder.is_some()
            || !self.drags.is_empty()
            || self.settling()
            || self.gliding()
            || self.find.moving()
            || self.view_at.is_some_and(|t| crate::clock::elapsed(t) < VIEW_FADE);
        let lib = self.view == View::Lib;
        Pace {
            lib,
            touch: held || (lib && (self.listen.quick() || self.videos.as_ref().is_some_and(|v| v.fading()))),
            video: lib && self.videos.as_ref().is_some_and(crate::video::Videos::moving),
            smooth: crate::video::smooth(),
            woken: crate::video::WAKES,
            ambient: lib && self.listen.smooth,
            drift: lib && self.listen.drift,
            playing: self.telemetry.decks.iter().any(|d| d.playing),
            home_drift: self.view == View::Prepare && self.prepare.drifting(self),
            moving: lib && self.listen.moving(),
            severe: djsugar_engine::background::severe(),
            hot: djsugar_engine::background::heat_felt() >= 2,
            cap: self.settings.frame_cap(),
            bar: self.bar_step(),
        }
    }

    /// Whether a list let go of still glides or springs on the shown page, off the player: each such frame
    /// moves it, so it wants every refresh, never the 100 ms of a still page.
    fn gliding(&self) -> bool {
        (self.view == View::Games && (self.games.karaoke.scroll.moving() || self.karaoke_counting()))
            || (self.view == View::Create && self.create_moving())
            || (self.prefs.is_some() && (self.prefs_scroll.moving() || self.prefs_motion.moving()))
    }

    /// The time the shortest playing song takes per pixel of the widest bar a screen draws for it.
    fn bar_step(&self) -> std::time::Duration {
        let secs = self.telemetry.decks.iter().zip(&self.decks).filter(|(t, _)| t.playing);
        let secs = secs.filter_map(|(_, d)| d.loaded.as_ref().map(|l| l.frames as f64 / f64::from(l.rate.max(1))));
        secs.reduce(f64::min).map_or(std::time::Duration::ZERO, |s| std::time::Duration::from_secs_f64(s / BAR_PX))
    }

    fn rest(&mut self, on: bool) {
        if on != self.resting
            && let Some(ctl) = &self.control
        {
            self.resting = on;
            let began = std::time::Instant::now();
            ctl.rest(on);
            let ms = began.elapsed().as_millis();
            crate::log::note(&if on {
                format!("nothing plays and no window shows: the sound rests, asked in {ms} ms")
            } else {
                format!("the sound is asked to wake in {ms} ms; its own thread takes the device")
            });
        }
    }

    /// Hidden and with nothing playing or asked of it for [`REST`], the app lets the sound's device go: held open,
    /// it keeps the phone awake for silence. A window, a recording or anything asked of the sound wakes it.
    fn rest_tick(&mut self) {
        let wanted =
            !(self.hidden || self.fresh) || self.recorder.is_some() || self.telemetry.decks.iter().any(|d| d.playing);
        if wanted {
            self.quiet = None;
            self.rest(false);
        } else if self.quiet.get_or_insert_with(std::time::Instant::now).elapsed() >= REST {
            self.rest(true);
        }
    }

    /// Each deck notes the song of a mix it has reached; the shared tracklist is looked into only on crossing.
    fn follow_mixes(&mut self) {
        for (deck, t) in self.decks.iter_mut().zip(&self.telemetry.decks) {
            let secs = deck.seconds(t.position);
            let path = deck.loaded.as_ref().and_then(|l| match &l.entry.source {
                Source::File(f) => Some(&**f),
                Source::Sample(_) => None,
            });
            deck.mix.follow(path, secs);
            // Each song of a mix keeps its own tempo: the deck takes the playing one's grid unless locked.
            if let Some(g) = deck.mix.new_grid()
                && !deck.grid_locked
                && let Some(l) = &mut deck.loaded
            {
                l.grid = Some(crate::settings::fold(g));
            }
        }
    }

    pub fn tick(&mut self) {
        let mut laps = Laps::new(cfg!(test) || (self.start_ticks < START_TICKS && crate::log::on()));
        self.start_ticks = self.start_ticks.saturating_add(1);
        self.editor_tick();
        self.games_tick();
        self.light_tick();
        crate::flow::audience::sense(
            self.settings.get(crate::settings::Opt::PartyMode) == 1,
            self.settings.get(crate::settings::Opt::PartyMic) == 1,
            self.telemetry.main_peak[0].max(self.telemetry.main_peak[1]),
        );
        self.glide_gains();
        self.keep_zoom();
        laps.lap("the editor");
        self.calibrate_tick();
        self.carry_past_ends();
        laps.lap("calibrating and ends");
        self.rest_tick();
        laps.lap("the sound's rest");
        self.float_tick();
        self.follow_mixes();
        laps.lap("the floating player");
        self.look_ahead(std::time::Instant::now());
        self.next_whole(std::time::Instant::now());
        self.line_ready();
        laps.lap("rows got ready ahead");
        if self.view != self.view_kept {
            self.view_kept = self.view;
            crate::store::save_view(self.view.name());
        }
        let opt =
            if self.view == View::Lib { crate::settings::Opt::ListenPause } else { crate::settings::Opt::VinylStop };
        let how = sugar_engine::Stop::nth(self.settings.get(opt));
        if self.pausing != Some(how) {
            self.pausing = Some(how);
            self.send(Command::Pausing(how));
        }
        laps.lap("the view and pausing");
        self.media_tick();
        laps.lap("the phone's media controls");
        self.trial_tick();
        if self.view != View::Lib && self.find.due(std::time::Instant::now(), &self.query) {
            self.find_ask();
        }
        if self.take.as_ref().is_some_and(|t| self.picker.is_none() || t.seconds() >= djsugar_engine::capture::LONGEST)
        {
            self.sound_rec();
        }
        if self.picker.is_none() && self.cut.is_some() {
            self.cut_close();
        }
        laps.lap("searching and recording");
        self.glide_rates(std::time::Instant::now());
        if self.picker.is_none() && self.fx_menu.is_none() && self.fx_edit.is_none() && self.prefs.is_none() {
            self.prefs = self.back_to_prefs.take();
        }
        for msg in self.control.as_ref().map(Control::alerts).unwrap_or_default() {
            crate::log::note(&msg);
            self.toast = Some((msg, crate::clock::now()));
        }
        for n in 0..2 {
            let msg = if n == 0 { self.status.as_deref().unwrap_or_default() } else { &self.hub.status };
            if msg == self.last_msgs[n] {
                continue;
            }
            // The player tells of what it gets itself, and has no decks to name.
            let quiet = n == 1 && self.view == View::Lib && msg.contains(" deck ");
            let msg = msg.to_owned();
            if !msg.is_empty() && !quiet {
                crate::diag(&msg);
                self.toast = Some((msg.clone(), crate::clock::now()));
            }
            self.last_msgs[n] = msg;
        }
        laps.lap("alerts and status");
        self.know_owner();
        let ready = self.hub.poll();
        // A mix's songs make a playlist named after it, kept by their IDs until their files come.
        for (name, keys) in std::mem::take(&mut self.hub.mix_lists) {
            match self.playlists.iter_mut().find(|p| p.0 == name) {
                Some(p) => p.1 = keys,
                None => self.playlists.push((name, keys)),
            }
            crate::store::save_playlists(&self.playlists);
        }
        for sv in std::mem::take(&mut self.hub.switched) {
            self.listen.online.signed_out(sv);
        }
        if std::mem::take(&mut self.hub.instagram_again) {
            self.words_again();
        }
        for (path, title, artist, deck, service) in ready {
            let key = path.to_string_lossy().into_owned();
            let file = key.clone();
            if !self.streamed.iter().any(|t| t.0 == key) {
                self.streamed.push((key, vec![title.clone(), artist.clone(), service.to_string()]));
                crate::store::save_streamed(&self.streamed);
            }
            let at =
                self.entries.iter().position(|e| matches!(&e.source, Source::File(p) if **p == *path)).unwrap_or_else(
                    || {
                        self.entries.push(library::file(path, &title, &artist, service));
                        self.lib_rev += 1;
                        self.entries.len() - 1
                    },
                );
            self.net_songs_had(&file);
            match deck {
                crate::hub::Hub::TO_MIX | crate::hub::Hub::TO_SIDE => {
                    self.list_add(deck == crate::hub::Hub::TO_SIDE, at, None)
                }
                crate::hub::Hub::TO_LIBRARY => {}
                _ => {
                    let deck = self.deck_for_handoff(deck);
                    self.load_deck(deck, at)
                }
            }
        }
        let bpm = self.master_bpm();
        if (bpm - self.station.bpm).abs() > 0.01 {
            self.station.bpm = bpm;
            self.send(Command::Station(Set::Bpm(bpm)));
        }
        laps.lap("songs from the net");
        self.holds();
        laps.lap("holds");
        // The measures of a whole library come in at once: the list is sorted again once for all of them.
        let mut resort = false;
        self.reload_replaced();
        while let Ok((job, loaded)) = self.jobs.1.try_recv() {
            match (job, loaded) {
                (Job::Deck(d, n), _) if n != self.decks[d].load_number => {}
                (Job::Deck(d, _), Some(l)) => {
                    let mut l = l;
                    // Started while its song was read, a deck the player drives keeps its music: no engine alert.
                    let driven = self.listen_drives() && self.control.as_ref().is_some_and(|c| c.playing(d));
                    if driven {
                        crate::log::note(&format!(
                            "deck {} began playing while the player's song was read; not loaded",
                            d + 1
                        ));
                        self.decks[d].loading = false;
                        continue;
                    }
                    if let Some(path) = self.on_disk(&l.entry.source)
                        && let Some(c) = &mut self.control
                        && let Some(sound) = l.sound.take()
                    {
                        crate::mix::hear(&path, &sound);
                        c.load(d, &path, sound, &l.entry.title, &l.entry.artist);
                    }
                    let was = self.decks[d].loaded.replace(l);
                    self.let_go_streamed(d, was);
                    self.decks[d].loading = false;
                    self.decks[d].analysing = true;
                    self.listen.failed[d] = 0;
                    self.listen.failed_in_row = 0;
                    self.listen.retry_at = None;
                    self.decks[d].cue = 0.0;
                    self.decks[d].cues = [None; 8];
                    self.decks[d].cue_ends = [None; 8];
                    self.decks[d].muted = [false; 4];
                    self.decks[d].grid_undo.clear();
                    self.decks[d].grid_locked = false;
                    self.decks[d].cue_colours = [0; 8];
                    self.restore(d);
                    self.decks[d].looping = None;
                    self.decks[d].loop_range = None;
                    self.on_load(d);
                    self.prep_loaded(d);
                    if self.play_on_load == Some(d) {
                        self.play_on_load = None;
                        self.send(Command::Play(d, true));
                    }
                }
                (Job::Analysed(d, n), Some(mut l)) if n == self.decks[d].load_number => {
                    // The deck plays on as it was: only what is shown and known of the song is filled in.
                    if let Some(was) = &self.decks[d].loaded {
                        l.entry = was.entry.clone();
                        // A grid or key the deck already had (the DJ's own, restored on load) stays.
                        l.grid = was.grid.or(l.grid);
                        l.key = was.key.or(l.key);
                    }
                    self.decks[d].loaded = Some(l);
                    self.decks[d].analysing = false;
                    self.set_auto_gain(d, true);
                }
                (Job::Whole(d, n), Some(l)) if n == self.decks[d].load_number => self.whole(d, l),
                (Job::Analysed(..) | Job::Whole(..), _) => {}
                (Job::Deck(d, n), None) => {
                    self.play_on_load = None;
                    self.prep_load = None;
                    // Nothing came of this load: what the deck still holds is not the song asked for.
                    if std::mem::take(&mut self.decks[d].loading) {
                        self.listen.failed[d] = n;
                        self.listen_failed_once();
                    }
                }
                (Job::Sample(i, play, slot), Some(_)) => {
                    if play {
                        self.play_sample(i, slot, Self::sound_wait(self.sound_set(i)[2]));
                    }
                    self.samples[i] = true;
                }
                (Job::Sample(..), None) => {}
                (Job::Failed(why), _) => self.status = Some(why),
                (Job::Hearing(now), _) => self.hearing = now,
                (Job::Chosen(chosen), _) => self.imported(chosen),
                (Job::MappingChosen(chosen), _) => self.mapping_chosen(chosen),
                (Job::Interop(reply), _) => self.interop_reply(reply),
                (Job::Exported(done), _) => {
                    self.choosing = false;
                    self.status = match done {
                        Ok(true) => Some("Exported".into()),
                        Ok(false) => None,
                        Err(why) => Some(why),
                    };
                }
                (Job::Art(d, path, small, big), _) => {
                    if let Some(l) = &mut self.decks[d].loaded
                        && matches!(&l.entry.source, Source::File(p) if *p == path)
                    {
                        (l.art, l.big) = (small, big);
                    }
                }
                (Job::Skips(d, path), _) => {
                    if let Some(l) = &mut self.decks[d].loaded
                        && matches!(&l.entry.source, Source::File(p) if *p == path)
                    {
                        l.skips = crate::skips::find(&path, l.rate, l.frames, l.sounding);
                    }
                }
                (Job::Lyrics(d, path, ly), _) => {
                    if let Some(l) = &mut self.decks[d].loaded
                        && matches!(&l.entry.source, Source::File(p) if *p == path)
                    {
                        let timed = |ly: &crate::lyrics::Lyrics| ly.lines.iter().filter(|l| l.start.is_some()).count();
                        let shape = |ly: &crate::lyrics::Lyrics| (ly.lines.len(), timed(ly), ly.mended);
                        // Listening sends the words again every few seconds as it times them: said when they change
                        // in count, not each time.
                        let (n, timed, mended) = shape(&ly);
                        if shape(&l.lyrics) != (n, timed, mended) {
                            crate::log::note(&format!(
                                "lyrics on deck {}: {n} lines, {timed} timed, {mended} given a final sigma",
                                d + 1
                            ));
                        }
                        let changed = shape(&l.lyrics) != (n, timed, mended);
                        l.lyrics = ly;
                        if changed && timed > 0 {
                            self.structure_again(d, path);
                        }
                    }
                }
                (Job::Structure(d, path, st), _) => {
                    if let Some(l) = &mut self.decks[d].loaded
                        && matches!(&l.entry.source, Source::File(p) if *p == path)
                    {
                        l.structure = Some(*st);
                    }
                }
                (Job::Named(path, song), _) => self.name(&path, song),
                (Job::Genre(key, g), _) => self.genre_found(key, g),
                (Job::Scan(found, done, checked), _) => {
                    if done {
                        self.scanned = Some(std::time::Instant::now());
                        self.scans = self.scans.saturating_sub(1);
                    }
                    let listed = found.is_some();
                    if let Some(found) = found {
                        self.entries.truncate(SAMPLES.len());
                        self.lib_rev += 1;
                        self.found = found.len();
                        self.entries.extend(found);
                        laps.lap("listing a look's tracks");
                        // Streamed tracks live outside the music folders, so a scan never finds them. Looked up
                        // by key, the list is walked once, not once a streamed song.
                        let listed: std::collections::HashSet<_> = self.entries.iter().map(key_of).collect();
                        let kept: Vec<_> =
                            streamed(&self.streamed, &checked).filter(|t| !listed.contains(&key_of(t))).collect();
                        drop(listed);
                        self.entries.extend(kept);
                        laps.lap("taking in songs from the net");
                        crate::prepare::map::want(
                            self.entries.iter().filter_map(|e| e.path().map(Into::into)).collect(),
                        );
                        self.history_from_plays();
                        laps.lap("the history");
                    }
                    // The rescan said it was looking; say what it found once
                    // the last scan is in.
                    if self.scans == 0 && self.status.as_deref() == Some(LOOKING) {
                        self.status = Some(match self.found {
                            1 => "Found 1 track".into(),
                            n => format!("Found {n} tracks"),
                        });
                    }
                    self.mixes = self.recorded().len();
                    if done && std::mem::take(&mut self.scan_again) {
                        self.scan();
                    }
                    // A look that found just what was shown from the last one leaves the list and its pick alone.
                    laps.lap("taking in a look's tracks");
                    if listed {
                        self.check_health();
                        laps.lap("checking the tracks' health");
                        self.find_genres();
                        laps.lap("finding genres");
                        self.selected = None;
                        let q = std::mem::take(&mut self.query);
                        self.search(q);
                        laps.lap("searching the tracks");
                        self.analyze();
                        laps.lap("asking for analysis");
                    }
                }

                (Job::Ahead(key), Some(l)) => self.ahead_done(key, &l),
                (Job::Ahead(_), None) => {}
                (Job::Meta(generation, i, m), _) => {
                    use std::sync::atomic::Ordering::Relaxed;
                    if generation == self.analysis.load(Relaxed)
                        && let Some(slot) = self.meta.get_mut(i as usize)
                    {
                        let kept = match self.entries.get(i as usize).map(|e| &e.source) {
                            Some(Source::File(p)) => self.store.get(&p.to_string_lossy()).and_then(|s| s.key),
                            _ => None,
                        };
                        *slot = Some(library::Meta { key: kept.or(m.key), ..m });
                        resort |= !matches!(
                            self.sort.0,
                            library::Column::Index | library::Column::Title | library::Column::Artist
                        );
                    }
                }
            }
        }
        if resort {
            self.resort();
            self.list_rows_again();
        }
        laps.lap("finished jobs");
        // Heavy work for a song waits a few seconds in the player page, where songs are skipped through.
        djsugar_engine::background::set_player(crate::listen::shown(self));
        djsugar_engine::background::set_stems_in_player(self.flow_on());
        let next = self.listen_live().map(|d| 1 - d).filter(|_| self.flow_on() && self.flow.is_none());
        djsugar_engine::background::set_mix_next(next);
        // The DJ view's models load the moment it opens, its stems first; the player loads only its own.
        let dj = self.view == View::Dj;
        if dj && !self.dj_loaded {
            djsugar_engine::preload::ahead();
        }
        self.dj_loaded = dj;
        // Decks whose downbeats came in: their structure is read again on their own bars.
        let mut heard = [false; DECKS];
        let armed = self.armed();
        if let Some(c) = &mut self.control {
            let before = self.telemetry.decks.map(|d| d.playing);
            self.telemetry = c.poll();
            hold_asked(&mut self.play_asked, &mut self.telemetry.decks);
            for d in 0..DECKS {
                let deck = &mut self.decks[d];
                if deck.loaded.is_some()
                    && let Some((downs, groups, guessed, fit)) = c.downbeats(d, &mut deck.downs_of)
                {
                    deck.downs = downs;
                    deck.groups = groups;
                    deck.downs_guessed = guessed;
                    deck.grid_fit = fit;
                    heard[d] = true;
                }
            }
            for (d, now) in self.telemetry.decks.iter().enumerate() {
                if before[d] && !now.playing && armed != Some(d) {
                    // Why a deck fell quiet, so a song that stops early is seen in the log.
                    let secs = c.value(&djsugar_engine::deck_group(d), "duration");
                    let rate = self.decks[d].loaded.as_ref().map_or(48_000, |l| l.rate).max(1);
                    let at = now.position / f64::from(rate);
                    let why = if secs > 0.0 && at >= secs - 0.5 { "at its end" } else { "stopped, not at its end" };
                    let load = self.decks[d].load_number;
                    let again =
                        self.decks[d].stop_said.is_some_and(|(n, t)| n == load && (at - t).abs() < STOP_SAID_NEAR);
                    self.decks[d].stop_said = Some((load, at));
                    if !again {
                        crate::log::note(&format!("deck {}: {why}, at {at:.1} s of {secs:.1} s", d + 1));
                    }
                }
            }
            for (told, now) in self.told.iter_mut().zip(&self.telemetry.decks) {
                if told.0 != now.position {
                    *told = (now.position, std::time::Instant::now());
                }
            }
            let decks = self.telemetry.decks.iter().enumerate().filter(|(_, d)| d.playing);
            let playing: u8 = decks.fold(0, |m, (i, _)| m | 1 << i);
            djsugar_engine::background::set_playing(playing);
            #[cfg(target_os = "android")]
            if (playing != 0) != self.awake {
                self.awake = playing != 0;
                crate::android::keep_awake(self.awake);
            }
            djsugar_engine::background::set_scratched(self.telemetry.decks.iter().any(|d| d.scratched));
            if let Some((d, slot)) = self.fx_edit {
                self.fx_params = c.fx_params(d, slot);
            }
        }
        if let Some(mixer) = self.control.as_ref().map(Control::mixer) {
            self.follow_mixer(mixer);
        }
        for (d, _) in heard.iter().enumerate().filter(|h| *h.1 && self.decks[h.0].downs.len() >= 2) {
            let path = self.decks[d].loaded.as_ref().and_then(|l| l.entry.path()).map(std::sync::Arc::from);
            if let Some(p) = path {
                self.structure_again(d, p);
            }
        }
        laps.lap("the engine's news");
        if let Some(at) = self.tour {
            self.tour = Some(crate::tour::advance(self, at));
        }
        for ask in self.desk.as_ref().map(|d| d.poll()).unwrap_or_default() {
            self.flow_touch = Some(crate::clock::now());
            match ask {
                // With the search box open the knob walks its results, and a deck's load takes the one it is on.
                crate::controllers::Ask::Move(by) | crate::controllers::Ask::Shelf(by) if self.find.open => {
                    self.find.step_pick(by)
                }
                crate::controllers::Ask::Load(d) if self.find.open => {
                    if let Some(item) = self.find.picked() {
                        self.find_play(item, d);
                    }
                }
                // On a streaming list the knob walks its hits: it has no side list of its own.
                crate::controllers::Ask::Move(by) | crate::controllers::Ask::Shelf(by) if self.streaming() => {
                    self.hit_by(by)
                }
                crate::controllers::Ask::Move(by) => self.select_by(by),
                crate::controllers::Ask::Load(d) if self.streaming() => self.hub.fetch(self.hub_pick.unwrap_or(0), d),
                crate::controllers::Ask::Load(d) => self.load_pick(d),
                crate::controllers::Ask::Shelf(by) => self.shelf_by(by),
                crate::controllers::Ask::Pad(d, p) => self.pad(d, p),
                crate::controllers::Ask::MixNow => self.mix_now(),
                crate::controllers::Ask::MixSkip => self.mix_skip(),
                crate::controllers::Ask::Step(d, by) => self.step_deck(d, by),
                crate::controllers::Ask::Stars(d, by) => self.edit_deck_track(d, |s| {
                    s.rating = s.rating.saturating_add_signed(by as i8).min(5);
                }),
                crate::controllers::Ask::Clone(d, from) => {
                    if let Some(i) = self.deck_entry(from) {
                        self.load_deck(d, i);
                    }
                }
                crate::controllers::Ask::Colour(d, rgb) => self.edit_deck_track(d, |s| {
                    s.colour = nearest_colour(rgb);
                }),
            }
        }
        if let Some(desk) = &self.desk {
            for (d, deck) in self.decks.iter().enumerate() {
                let colour =
                    deck.loaded.as_ref().and_then(|l| self.store.get(&entry_key(&l.entry))).map_or(0, |s| s.colour);
                let rgb = colour.checked_sub(1).map_or(-1, |n| i64::from(crate::sugar::CUE_RGB[usize::from(n)]));
                desk.show_colour(d, rgb);
            }
        }
        laps.lap("controllers and the tour");
        self.jog_step();
        self.wave_step(crate::clock::now());
        self.skip_step();
        self.listen_step();
        laps.lap("the player");
        self.log_plays();
        self.auto_step();
        self.flow_step();
        self.flow_watch_step();
        self.flow_remix_step();
        laps.lap("plays and the automix");
        #[cfg(test)]
        TOOK.with(|t| *t.borrow_mut() = std::mem::take(&mut laps.took));
    }

    /// A track that has played long enough goes into the history, once a load.
    fn log_plays(&mut self) {
        for d in 0..self.decks.len().min(self.telemetry.decks.len()) {
            let deck = &self.decks[d];
            let (t, number) = (&self.telemetry.decks[d], deck.load_number);
            if deck.logged == number || !t.playing || deck.seconds(t.position) < crate::plays::COUNTS_AFTER {
                continue;
            }
            let Some(e) = deck.loaded.as_ref().map(|l| l.entry.clone()) else { continue };
            self.decks[d].logged = number;
            let key = entry_key(&e);
            let play = crate::plays::Play {
                at: crate::plays::now(),
                decks: self.view != View::Lib,
                key: key.clone(),
                title: e.title.to_string(),
                artist: e.artist.to_string(),
            };
            self.plays.add(play);
            if let Some(i) = self.entries.iter().position(|x| key_of(x) == key) {
                self.history.retain(|&h| h as usize != i);
                self.history.insert(0, i as u32);
                if self.shelf == Shelf::History {
                    let q = std::mem::take(&mut self.query);
                    self.search(q);
                }
            }
        }
    }

    /// Tells the hub what the owner hears, for ranking every service's rows and the page before a search: made
    /// again when the plays or the library change, and each half minute for the services' likes and Flow.
    fn know_owner(&mut self) {
        let due = self.known_at.is_none_or(|(at, rev, n)| {
            rev != self.plays.rev || n != self.entries.len() || at.elapsed() > std::time::Duration::from_secs(30)
        });
        if !due {
            return;
        }
        self.known_at = Some((std::time::Instant::now(), self.plays.rev, self.entries.len()));
        let norm = crate::flow::audience::norm;
        let mut played: HashMap<String, u32> = HashMap::new();
        for p in &self.plays.all {
            *played.entry(norm(&p.artist, &p.title)).or_default() += 1;
        }
        let mut seen = std::collections::HashSet::new();
        let names = (self.entries.iter().map(|e| e.artist.trim()))
            .filter(|a| !a.is_empty() && seen.insert(a.to_lowercase()))
            .take(3000)
            .map(str::to_owned)
            .collect();
        let picks: Vec<(String, String)> = (self.listen_upcoming(crate::ahead::FLOW_DEPTH).into_iter())
            .filter_map(|i| self.entries.get(i as usize))
            .map(|e| (e.artist.to_string(), e.title.to_string()))
            .chain(self.hub.suggested.iter().map(|h| (h.artist.clone(), h.title.clone())))
            .collect();
        let mut lately: Vec<(String, String)> = Vec::new();
        for p in self.plays.all.iter().rev() {
            if !lately.iter().any(|(a, t)| norm(a, t) == norm(&p.artist, &p.title)) {
                lately.push((p.artist.clone(), p.title.clone()));
            }
            if lately.len() >= 12 {
                break;
            }
        }
        let liked = crate::flow::history::taste().liked();
        use crate::seek::Shelf;
        self.hub.home =
            crate::seek::home([(Shelf::Favourites, liked), (Shelf::Recent, lately), (Shelf::ForYou, picks.clone())], 8);
        let picks = picks.iter().map(|(a, t)| norm(a, t)).collect();
        self.hub.known = std::sync::Arc::new(crate::hub::Known { names, played, picks });
    }

    /// The history's tracks found in the library, from the plays kept.
    pub fn history_from_plays(&mut self) {
        let at: HashMap<std::borrow::Cow<'_, str>, u32> =
            self.entries.iter().enumerate().map(|(i, e)| (key_of(e), i as u32)).collect();
        self.history = self.plays.recent().into_iter().filter_map(|k| at.get(k).copied()).collect();
    }

    /// Scratching: a platter under a finger turns its record as the finger turned since the last frame, and is
    /// held still when the finger is. Letting go gives the record back to the deck.
    fn jog_step(&mut self) {
        for d in 0..DECKS {
            let held = self.drags.iter().any(|g| g.target == Some(Target::Jog(d)));
            let mut j = self.jog[d];
            let now = std::time::Instant::now();
            let since = j.moved.map_or(0.0, |at| (now - at).as_secs_f64());
            if !held {
                if j.moved.is_some() {
                    self.send(Command::Scratch(d, None));
                    self.jog[d] = Jog::default();
                }
                continue;
            }
            if j.moved.is_none() {
                j = Jog { turn: 0.0, moved: Some(now), speed: 0.0 };
                self.send(Command::Scratch(d, Some(0.0)));
            } else if j.turn != 0.0 {
                // Over the time since the finger last moved, so touches slower than frames do not stutter.
                j.speed = f64::from(j.turn / std::f32::consts::TAU) * TURN_SECONDS / since.clamp(0.002, 0.05);
                j.turn = 0.0;
                j.moved = Some(now);
                self.send(Command::Scratch(d, Some(j.speed)));
            } else if j.speed != 0.0 && since > JOG_STILL {
                j.speed = 0.0;
                self.send(Command::Scratch(d, Some(0.0)));
            }
            self.jog[d] = j;
        }
    }

    fn toggle_auto(&mut self) {
        if let Some(a) = self.auto.take() {
            if let Some((from, ..)) = a.fade {
                self.mix_done(from);
            }
            self.mix_held = [None, None];
            return;
        }
        let mut a = Auto::new(!self.queue.is_empty());
        for d in 0..2 {
            if self.decks[d].loaded.is_none()
                && !self.decks[d].loading
                && let Some(i) = self.auto_next(&mut a, d)
            {
                self.load_deck(d, i);
            }
        }
        self.auto = Some(a);
    }

    /// The track Automix loads next: the head of its list, or the next of the list on screen
    /// when it was started with nothing on its own.
    fn auto_next(&mut self, a: &mut Auto, deck: usize) -> Option<usize> {
        // The player's line is its own whichever view is up: a switch to the DJ view in a mix must not turn it into
        // the list on screen, which began a net song's line with the collection's first row.
        let player = !a.listed && (self.view == View::Lib || self.listen.radio);
        if player && !self.listen.up_next.is_empty() {
            return match self.listen.up_next.remove(0) {
                crate::listen::Up::Track(key) => {
                    let at = self.entry_by_key(&key);
                    // The song playing is never put on a deck again as the next one: the line went round.
                    if at.is_some_and(|i| self.song_sounding(i)) {
                        crate::log::note("a song lined up is the one playing: passed over");
                        return self.auto_next(a, deck);
                    }
                    match at {
                        None => crate::log::note("a song lined up is no longer in the collection: passed over"),
                        Some(i) if self.flow_on() => self.flow_reseed(i),
                        Some(_) => {}
                    }
                    at
                }
                crate::listen::Up::Hit(h, sv) => {
                    self.mix_held[deck] = None;
                    self.hub.fetch_hit(&h, sv, deck);
                    None
                }
            };
        }
        if !a.listed {
            if self.view == View::Lib
                && self.listen.repeat == crate::listen::REPEAT_ONE
                && let Some(i) = self.listen_index(1 - deck.min(1))
            {
                return Some(i as usize);
            }
            // A song picked by itself is followed by songs like it, which come when they are found; never by one
            // of the collection's, in any view.
            if self.listen.radio {
                if self.listen.station.is_empty() {
                    crate::log::note("the player's line waits for related songs: no song of the collection is taken");
                }
                return None;
            }
            // With nothing lined up, Flow's planner picks the next song.
            if self.flow_on()
                && let Some(i) = self.flow_fill()
            {
                return Some(i);
            }
            // Songs moved up into Next up have played from there.
            loop {
                let i = self.listen_at(a.next)?;
                a.next += 1;
                match self.listen.passed.iter().position(|&p| p as usize == i) {
                    Some(k) => drop(self.listen.passed.swap_remove(k)),
                    None => return Some(i),
                }
            }
        }
        self.mix_held[deck] = None;
        // The other deck's track is still on the list, so it is passed over once.
        let mut other = self.mix_held[1 - deck].as_deref();
        for (key, _) in &self.queue {
            if other == Some(key.as_str()) {
                other = None;
            } else if let Some(i) = self.entries.iter().position(|e| key_of(e) == *key) {
                self.mix_held[deck] = Some(key.clone());
                return Some(i);
            }
        }
        let i = self.mix_pick(deck)?;
        self.mix_held[deck] = Some(entry_key(&self.entries[i]));
        Some(i)
    }

    /// Whether the library's song `i` is the one sounding on a deck now.
    fn song_sounding(&self, i: usize) -> bool {
        let Some(key) = self.entries.get(i).map(entry_key) else { return false };
        (0..2).any(|d| {
            self.telemetry.decks[d].playing && self.decks[d].loaded.as_ref().is_some_and(|l| entry_key(&l.entry) == key)
        })
    }

    /// Auto pick: the list has run out, so a track of the collection that suits the other deck's is put on
    /// its end, as the player goes on to songs like the one playing. None picked lately comes again, and
    /// where nothing suits, the next not picked lately does.
    fn mix_pick(&mut self, deck: usize) -> Option<usize> {
        if !self.settings.on(crate::settings::Opt::MixPick) {
            return None;
        }
        let last = self.decks[1 - deck].loaded.as_ref().map(|l| entry_key(&l.entry));
        let at = self.entries.iter().position(|e| Some(entry_key(e)) == last);
        if let Some(key) = last
            && !self.mix_picked.contains(&key)
        {
            self.mix_picked.push(key);
        }
        let fresh = |s: &Self, i: usize| {
            let key = entry_key(&s.entries[i]);
            !s.mix_picked.contains(&key) && s.queue.iter().all(|q| q.0 != key)
        };
        let suits = at.and_then(|at| self.alike_to(at, &[]).into_iter().map(|i| i as usize).find(|&i| fresh(self, i)));
        let from = at.map_or(0, |at| at + 1);
        let n = self.entries.len();
        let i = suits.or_else(|| (0..n).map(|k| (from + k) % n).find(|&i| Some(i) != at && fresh(self, i)))?;
        let e = &self.entries[i];
        let pair = at.and_then(|a| Some((crate::prepare::traits_of(self.entries[a].path()?, "")?, e.path()?)));
        if let Some(((from, _), (to, _))) = pair.and_then(|(f, p)| Some((f, crate::prepare::traits_of(p, "")?))) {
            let c = crate::prepare::chem::chem(&from, &to, None, None, None, crate::prepare::Curve::Hold);
            crate::log::note(&format!(
                "automix picks \"{}\", chemistry {:.2}: {}",
                e.title,
                c.score,
                c.reasons.join("; ")
            ));
        }
        self.mix_picked.push(entry_key(e));
        // Half the collection, and no more than the player remembers, is how long a track stays away.
        let keep = (n / 2).clamp(1, 120);
        if self.mix_picked.len() > keep {
            let over = self.mix_picked.len() - keep;
            self.mix_picked.drain(..over);
        }
        self.queue.push((entry_key(e), vec![e.title.to_string(), e.artist.to_string()]));
        self.queue_saved();
        Some(i)
    }

    /// Takes a deck's track off Automix's list: it has played, or been skipped. Repeat sends it to the end.
    fn mix_off_list(&mut self, deck: usize) {
        let Some(key) = self.mix_held[deck].take() else { return };
        if let Some(at) = self.queue.iter().position(|t| t.0 == key) {
            let track = self.queue.remove(at);
            if self.settings.on(crate::settings::Opt::MixRepeat) {
                self.queue.push(track);
            }
            self.queue_saved();
        }
    }

    /// Takes every song off Automix's list. With Automix on, the song playing stays and plays on; no deck stops.
    fn queue_remove_all(&mut self) {
        if self.queue.is_empty() {
            return;
        }
        let was = self.queue.clone();
        let mut playing: Vec<String> = if self.auto.is_some() {
            (0..2).filter(|&d| self.telemetry.decks[d].playing).filter_map(|d| self.mix_held[d].clone()).collect()
        } else {
            Vec::new()
        };
        self.queue.retain(|q| match playing.iter().position(|k| *k == q.0) {
            Some(i) => {
                playing.remove(i);
                true
            }
            None => false,
        });
        let gone = was.len() - self.queue.len();
        if gone == 0 {
            return;
        }
        let now = crate::clock::now();
        let said = if gone == 1 { "Removed 1 song".to_string() } else { format!("Removed {gone} songs") };
        self.toast = Some((said, now));
        self.queue_undo = Some((was, now));
        self.queue_saved();
    }

    /// Puts Automix's list back as it was before Remove all, in its order, while its toast still shows.
    fn queue_undo_all(&mut self) {
        let Some((was, at)) = self.queue_undo.take() else { return };
        if crate::clock::elapsed(at) >= TOAST {
            return;
        }
        self.queue = was;
        self.toast = None;
        self.queue_saved();
    }

    /// Keeps Automix's list, and the order its tracks were put on it in: new ones at the end, gone ones forgotten.
    fn queue_saved(&mut self) {
        let on: std::collections::HashSet<&str> = self.queue.iter().map(|t| t.0.as_str()).collect();
        self.queue_listed.retain(|k| on.contains(k.as_str()));
        for (k, _) in &self.queue {
            if !self.queue_listed.contains(k) {
                self.queue_listed.push(k.clone());
            }
        }
        crate::store::save_queue(&self.queue);
    }

    /// Puts Automix's list in an order. The first track and the ones on the decks stay where they are.
    fn mix_order(&mut self, order: u8) {
        let fact = |s: &Self, key: &str| {
            let meta = s.entries.iter().position(|e| key_of(e) == key).and_then(|i| s.meta.get(i).copied().flatten());
            meta.map_or((0.0, None), |m| (m.bpm, m.key))
        };
        let free: Vec<usize> =
            (1..self.queue.len()).filter(|&n| !self.mix_held.iter().flatten().any(|k| *k == self.queue[n].0)).collect();
        let Some(first) = self.queue.first() else { return };
        let facts: Vec<_> = free.iter().map(|&n| fact(self, &self.queue[n].0)).collect();
        let seed =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64 | 1);
        let listed: Vec<usize> = free
            .iter()
            .map(|&n| self.queue_listed.iter().position(|k| *k == self.queue[n].0).unwrap_or(usize::MAX))
            .collect();
        let mut places = crate::automix::arrange(order, fact(self, &first.0), &facts, &listed, seed);
        // The key and flow orders go by the songs' chemistry once every one is mapped.
        let traits = |s: &Self, key: &str| {
            let e = s.entries.iter().find(|e| key_of(e) == key)?;
            Some(crate::prepare::traits_of(e.path()?, &e.artist)?.0)
        };
        if let (4 | 5, Some(from)) = (order, traits(self, &first.0)) {
            let songs: Vec<_> = free.iter().map(|&n| traits(self, &self.queue[n].0)).collect();
            places = crate::prepare::chain(&from, &songs).unwrap_or(places);
        }
        let moved: Vec<_> = places.into_iter().map(|k| self.queue[free[k]].clone()).collect();
        for (slot, track) in free.into_iter().zip(moved) {
            self.queue[slot] = track;
        }
        self.queue_saved();
    }

    /// Where Automix's mix runs on a deck's track, as parts of its length: the mix to come on the
    /// playing deck, the one under way on the deck coming in.
    pub fn mix_span(&self, d: usize) -> Option<(f32, f32)> {
        let a = self.auto?;
        let len = self.decks[d].length();
        if len <= 0.0 {
            return None;
        }
        match a.fade {
            Some((from, start, mix)) if from != d => {
                Some(((start / len) as f32, ((start + mix) / len).min(1.0) as f32))
            }
            Some(_) => None,
            None if self.telemetry.decks[d].playing => {
                let (start, mix) = self.mix_plan(d)?;
                Some(((start / len) as f32, ((start + mix) / len).min(1.0) as f32))
            }
            None => None,
        }
    }

    /// Where the mix out of a deck's track starts and how long it runs, in its frames. A mix by phrases may end
    /// before the track does; the others run to its end.
    fn mix_plan(&self, d: usize) -> Option<(f64, f64)> {
        use crate::settings::Opt;
        let l = self.decks[d].loaded.as_ref()?;
        let (len, rate) = (l.frames as f64, f64::from(l.rate));
        let beat = l.grid.map_or(0.5 * rate, |g| g.beat_frames(l.rate));
        if self.player_mix() {
            let mix = (PLAYER_FADE * rate).min(len * 0.4);
            return Some((len - mix, mix));
        }
        let pair = (self.decks[d].load_number, self.decks[1 - d].load_number);
        if self.flow_on()
            && let Some((.., p)) = self.flow_plan.filter(|&(x, y, _)| (x, y) == pair)
        {
            return Some((p.out_at * rate, p.bars * beat * p.meter[0]));
        }
        if self.flow_on() {
            // No plan for this pair as A nears its end: a short fade over A's last bars with B from its start,
            // never a long one B would be hidden under.
            let mix = (FLOW_FALLBACK_BARS * beat * 4.0).min(FLOW_FALLBACK_MOST * rate).min(len * 0.4);
            return Some((len - mix, mix));
        }
        let (length, style) = (self.settings.get(Opt::MixLength), self.settings.get(Opt::MixStyle));
        if length == crate::automix::PHRASES && style != crate::automix::CUT && l.grid.is_some() {
            let other = self.decks[1 - d].loaded.as_ref().map(|o| &o.entry);
            let paths = l.entry.path().zip(other.and_then(|o| Some((o.path()?, &*o.artist))));
            if let Some((start, mix)) = paths.and_then(|(a, b)| crate::prepare::planned_mix((a, &l.entry.artist), b)) {
                return Some((start * rate, mix * rate));
            }
            let bar = beat * 4.0 / rate;
            if let Some((start, mix)) = crate::automix::phrase_mix(&l.phrases, bar, len / rate, self.mix_intro(1 - d)) {
                return Some((start * rate, mix * rate));
            }
        }
        let mix = crate::automix::frames(length, style, beat, rate).min(len * 0.4);
        Some((len - mix, mix))
    }

    /// The bars from where a deck's track waits to its first phrase change after that.
    fn mix_intro(&self, d: usize) -> Option<f64> {
        let l = self.decks[d].loaded.as_ref()?;
        let at = self.decks[d].seconds(self.telemetry.decks[d].position);
        let change = l.phrases.iter().map(|p| p.start).find(|&s| s > at + 1e-3)?;
        let bar = l.grid?.beat_frames(l.rate) * 4.0 / f64::from(l.rate);
        Some((change - at) / bar)
    }

    /// Tracks of the collection that suit the selected one, best first: its artist's others, and those close in
    /// tempo and key. Those already listed as `known` are left out.
    pub fn alike(&self, known: &[u32]) -> Vec<u32> {
        self.about().map_or_else(Vec::new, |at| self.alike_to(at as usize, known))
    }

    /// Tracks of the collection that suit the one at `at`, best first.
    fn alike_to(&self, at: usize, known: &[u32]) -> Vec<u32> {
        let meta = |i: usize| self.meta.get(i).copied().flatten().unwrap_or_default();
        let (artist, of) = (self.entries[at].artist.to_lowercase(), meta(at));
        let mapped = self.entries[at].path().and_then(|p| crate::prepare::traits_of(p, "")).map(|t| t.0);
        // As their lower-case copies would compare, with no copy made of a plain name.
        let same = |a: &str| {
            if a.is_ascii() && artist.is_ascii() { a.eq_ignore_ascii_case(&artist) } else { a.to_lowercase() == artist }
        };
        let mut found: Vec<(f32, u32)> = (0..self.entries.len())
            .filter(|&i| i != at && !known.contains(&(i as u32)))
            .filter_map(|i| {
                let m = meta(i);
                // Only whether the two artists are one is asked of the names.
                let other = if !artist.is_empty() && same(&self.entries[i].artist) { artist.as_str() } else { "" };
                // Mapped songs both: ranked by their chemistry, the same artist still first.
                if let (Some(a), Some(b)) =
                    (&mapped, self.entries[i].path().and_then(|p| crate::prepare::traits_of(p, other)))
                {
                    let quick = crate::prepare::chem::quick(a, &b.0, crate::prepare::Curve::Hold);
                    return (quick > 0.6 || !other.is_empty())
                        .then_some((if other.is_empty() { 0.0 } else { 2.0 } + quick, i as u32));
                }
                Some((crate::related::alike((&artist, of.bpm, of.key), (other, m.bpm, m.key))?, i as u32))
            })
            .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        found.truncate(crate::related::ALIKE);
        found.into_iter().map(|f| f.1).collect()
    }

    /// Every track of the Related tab's collection rows, in the order they are listed.
    pub fn related_rows(&self) -> Vec<u32> {
        let (linked, played) = self.related();
        let mut rows = [linked, played].concat();
        rows.extend(self.alike(&rows.clone()));
        rows
    }

    /// The track the Related tab is about, as its title and artist: the one playing, on the crossfader's side when
    /// two are, else the one selected. With it, where it is in the collection, if it is there.
    pub fn subject(&self) -> Option<(Option<u32>, String, String)> {
        let side = usize::from(self.crossfader > 0.0);
        let mut live: Vec<usize> = (0..DECKS).filter(|&d| self.telemetry.decks[d].playing).collect();
        live.sort_by_key(|d| d % 2 != side);
        if let Some(e) = live.first().and_then(|&d| self.decks[d].loaded.as_ref()).map(|l| &l.entry) {
            let at = self.entries.iter().position(|x| x.source == e.source).map(|i| i as u32);
            return Some((at, e.title.to_string(), e.artist.to_string()));
        }
        let e = self.entries.get(self.selected? as usize)?;
        Some((self.selected, e.title.to_string(), e.artist.to_string()))
    }

    /// Where the Related tab's track is in the collection.
    fn about(&self) -> Option<u32> {
        self.subject()?.0
    }

    /// Asks the streaming service for what goes with the Related tab's track, once a track.
    pub fn suggest(&mut self) {
        if let Some((_, title, artist)) = self.subject() {
            self.hub.suggest(&artist, &title);
        }
    }

    /// Moves the Related tab's list by `dy`.
    fn related_scroll_by(&mut self, dy: f32) {
        self.related_scroll = (self.related_scroll + dy).clamp(0.0, self.related_reach);
    }

    /// What goes with the Related tab's track: the tracks linked to it, then the others it was played with.
    pub fn related(&self) -> (Vec<u32>, Vec<u32>) {
        let Some(e) = self.about().and_then(|i| self.entries.get(i as usize)) else { return Default::default() };
        let key = entry_key(e);
        let find = |keys: &[String]| -> Vec<u32> {
            keys.iter().filter_map(|k| self.entries.iter().position(|e| key_of(e) == *k)).map(|i| i as u32).collect()
        };
        let linked = find(crate::related::partners(&self.links, &key));
        let mut played = find(crate::related::partners(&self.played, &key));
        played.retain(|i| !linked.contains(i));
        (linked, played)
    }

    /// Whether the track of the open menu is linked to the selected one; None when there is nothing to link.
    pub fn menu_linked(&self) -> Option<bool> {
        let (i, to) = (self.track_menu?, self.about()?);
        let key = |i: u32| self.entries.get(i as usize).map(entry_key);
        (i != to)
            .then(|| crate::related::paired(&self.links, &key(to).unwrap_or_default(), &key(i).unwrap_or_default()))
    }

    /// The place on Automix's list or the Sidelist, whichever `row` is of, that a row let go at height `y`
    /// lands on.
    pub fn queue_slot(&self, row: fn(usize) -> Target, from: usize, y: f32) -> Option<usize> {
        let top = self.rect_of(row(from))?.y;
        let shown = (from..).take_while(|&n| self.rect_of(row(n)).is_some()).count();
        Some(from + queue_slot(top, shown, y))
    }

    /// A row carried past the top or bottom of its list steps the list a row at a time, so it can be dropped on
    /// a page that was not showing.
    fn carry_past_ends(&mut self) {
        const EVERY: std::time::Duration = std::time::Duration::from_millis(250);
        let Some((n, at)) = self.queue_drag else {
            self.list_edge = None;
            return;
        };
        let aside = self.pressed(Target::SideRow(n));
        if !aside && !self.pressed(Target::QueueRow(n)) {
            return;
        }
        let list = usize::from(aside);
        let row = if aside { Target::SideRow } else { Target::QueueRow };
        let Some(top) = self.rect_of(row(self.side_top[list])).map(|r| r.y) else { return };
        let bottom = top + self.side_rows[list] as f32 * QUEUE_ROW;
        let way = if at < top {
            Some(false)
        } else if at > bottom {
            Some(true)
        } else {
            None
        };
        let Some(down) = way else {
            self.list_edge = None;
            return;
        };
        if self.list_edge.is_some_and(|t| t.elapsed() < EVERY) {
            return;
        }
        self.list_edge = Some(std::time::Instant::now());
        let len = if aside { self.sidelist.len() } else { self.queue.len() };
        let top = &mut self.side_top[list];
        *top = if down { (*top + 1).min(len.saturating_sub(self.side_rows[list])) } else { top.saturating_sub(1) };
    }

    /// Steps the side list on show by `rows`, down or up; where it ends is kept to as it is drawn.
    fn list_step(&mut self, down: bool, rows: usize) {
        let top = &mut self.side_top[usize::from(self.side_tab != 0)];
        *top = if down { *top + rows } else { top.saturating_sub(rows) };
    }

    /// What Automix is doing, for its panel: the mix under way, or how long until the next.
    pub fn mix_status(&self) -> String {
        let Some(a) = self.auto else { return String::new() };
        let title = |d: usize| self.decks[d].loaded.as_ref().map_or_else(String::new, |l| l.entry.title.to_string());
        if let Some((from, ..)) = a.fade {
            return format!("Mixing into {}", title(1 - from));
        }
        let Some(live) = (0..2).find(|&d| self.telemetry.decks[d].playing) else { return "Starting".into() };
        if self.decks[1 - live].loading {
            return "Loading the next track".into();
        }
        if self.decks[1 - live].loaded.is_none() {
            return "The last track plays out".into();
        }
        let Some((start, _)) = self.mix_plan(live) else { return String::new() };
        let wait = self.decks[live].seconds((start - self.telemetry.decks[live].position).max(0.0)) as u32;
        format!("Mixes into {} in {}:{:02}", title(1 - live), wait / 60, wait % 60)
    }

    /// Automix holds the crossfader while it is on; says so and returns true when it does.
    fn crossfader_held(&mut self) -> bool {
        if self.auto.is_some() {
            self.status = Some("Automix has the crossfader: stop Automix to take over".into());
        }
        self.auto.is_some()
    }

    /// Hands the mixer back as the DJ left it, once a mix is over or called off.
    fn mix_done(&mut self, from: usize) {
        for d in 0..2 {
            self.send(Command::Kill(d, self.decks[d].kills));
        }
        self.send(Command::Filter(from, self.decks[from].knobs[3] * 2.0 - 1.0));
        // A Flow mix called off mid-way hands back everything it touched; one that ended eases on.
        let pos = |r: &crate::flow::Run| self.telemetry.decks[r.to].position;
        if let Some(run) = self.flow.filter(|r| r.from == from && self.flow_bar(r, pos(r)) < r.plan.bars) {
            self.flow_restore(&run, true);
            self.flow_fx_off(&run);
            self.flow_pads_off();
            self.flow = None;
        }
    }

    /// Flow mixes the player's songs: on the player's page with its chip on Flow, the DJ's hands off.
    /// A mix Flow began plays out as planned whatever page is shown: turning to the DJ view is no hand on it.
    /// In the DJ view Flow mixes the decks while Automix runs in Flow mode, and plays out a mix it began.
    fn flow_on(&self) -> bool {
        let line = self.auto.is_some_and(|a| a.player);
        let player = (self.view == View::Lib || self.flow.is_some() || line)
            && self.settings.get(crate::settings::Opt::ListenMix) == crate::settings::LISTEN_FLOW;
        let dj = self.view != View::Lib
            && self.auto.is_some()
            && (self.settings.on(crate::settings::Opt::MixFlow) || self.flow.is_some());
        (player || dj) && !self.auto.is_some_and(|a| a.dj_tempo)
    }

    /// The song Flow mixes into next and, once planned, the mix: its shape, bars and seconds to go (0 mixing).
    pub fn flow_next(&self) -> Option<(&Entry, Option<FlowMix>)> {
        if let Some(run) = &self.flow {
            let e = &self.decks[run.to].loaded.as_ref()?.entry;
            return Some((e, Some((crate::flow::compose::label(&run.plan), run.plan.bars, 0.0))));
        }
        let live = self.listen_live()?;
        let e = &self.decks[1 - live].loaded.as_ref()?.entry;
        let plan = self.flow_plan.as_ref().and_then(|(.., p)| {
            let rate = f64::from(self.decks[live].loaded.as_ref()?.rate.max(1));
            let left = (p.out_at - self.telemetry.decks[live].position / rate).max(0.5);
            Some((crate::flow::compose::label(p), p.bars, left))
        });
        Some((e, plan))
    }

    /// The collection as Flow's planner chooses from it: each song's sound, and how the owner used it.
    fn flow_pool(&self) -> Vec<crate::flow::sequence::Song> {
        use std::collections::HashMap;
        let now = crate::plays::now();
        let mut last: HashMap<&str, u64> = HashMap::new();
        for p in &self.plays.all {
            last.insert(p.key.as_str(), p.at);
        }
        // Liked is the list of that name; any other list is one of the owner's playlists.
        let on = |liked: bool, k: &str| {
            self.playlists.iter().any(|l| (l.0 == crate::listen::LIKED) == liked && l.1.iter().any(|x| x == k))
        };
        let genre: HashMap<&str, &str> =
            self.genres.iter().flat_map(|(g, ks)| ks.iter().map(move |k| (k.as_str(), g.as_str()))).collect();
        let by_title: HashMap<String, String> =
            self.entries.iter().map(|e| (crate::related::song_key(&e.title), entry_key(e))).collect();
        let trends = crate::flow::audience::trends();
        let online: HashMap<String, Vec<String>> = self
            .listen
            .related
            .iter()
            .map(|(k, hits)| {
                // Kept by artist and title: the title's key is what the entries are found by.
                (
                    crate::related::song_key(k.split('\n').nth(1).unwrap_or(k)),
                    hits.iter().filter_map(|h| by_title.get(&crate::related::song_key(&h.title)).cloned()).collect(),
                )
            })
            .collect();
        let skipped = |a: &str| self.listen.taste.skipped.iter().any(|s| *s == crate::related::sound(a));
        let heard = crate::flow::history::taste();
        self.entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let key = entry_key(e);
                let m = self.meta.get(i).copied().flatten().unwrap_or_default();
                let t = e.path().and_then(|p| crate::prepare::traits_of(p, &e.artist)).map(|t| t.0);
                let mut related: Vec<String> = crate::related::partners(&self.links, &key).to_vec();
                related.extend_from_slice(crate::related::partners(&self.played, &key));
                related.extend(online.get(crate::related::song_key(&e.title).as_str()).into_iter().flatten().cloned());
                let g = |f: fn(&crate::prepare::chem::Traits) -> f32| t.as_ref().map_or(0.5, f);
                // Plays and likes on the services, each weighed by what its history has proved worth.
                let isrc =
                    crate::flow::perceive::profile(self, &key).and_then(|p| p.meta.as_ref()).map(|m| m.isrc.as_str());
                let elsewhere = heard.credit(&e.artist, &e.title, isrc.unwrap_or(""), 0);
                let plays = self.plays.count(&key) + elsewhere.plays.round() as u32;
                let own = last.get(key.as_str()).map(|&at| now.saturating_sub(at) as f32 / 86_400.0);
                let age = match (own, elsewhere.age) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
                crate::flow::sequence::Song {
                    artist: e.artist.to_lowercase(),
                    genre: genre.get(key.as_str()).map_or_else(String::new, |g| (*g).to_string()),
                    bpm: {
                        // The catalogue settles a grid on another metric level, as the planner does.
                        let b = t.as_ref().map_or(m.bpm, |t| t.bpm);
                        let said = crate::flow::perceive::profile(self, &key)
                            .and_then(|p| p.meta.as_ref())
                            .map_or(0.0, |m| m.bpm);
                        crate::flow::perceive::reconciled(f64::from(b), true, said) as f32
                    },
                    tone: t
                        .as_ref()
                        .map_or(m.key.map(|k| djsugar_engine::key::Key { tonic: k.tonic, minor: k.minor }), |t| t.key),
                    energy: g(|t| t.energy),
                    bright: g(|t| t.bright),
                    dense: g(|t| t.dense),
                    sung: g(|t| t.sung),
                    dynamic: g(|t| t.dynamic),
                    liked: on(true, &key) || elsewhere.liked >= 0.5,
                    listed: on(false, &key) || heard.artist(&e.artist) >= 3.0,
                    plays,
                    skips: u32::from(skipped(&e.artist)),
                    age,
                    related,
                    crowd: {
                        let meta = crate::flow::perceive::profile(self, &key).and_then(|p| p.meta.as_ref());
                        crate::flow::audience::crowd(
                            &trends,
                            &crate::flow::audience::Known {
                                key: &key,
                                isrc: meta.map_or("", |m| m.isrc.as_str()),
                                artist: &e.artist,
                                title: &e.title,
                                year: meta.map_or(0, |m| m.year),
                                plays,
                                skips: u32::from(skipped(&e.artist)),
                                age,
                            },
                        )
                    },
                    title: crate::related::song_key(&e.title),
                    who: crate::related::sound(&e.artist),
                    isrc: isrc.unwrap_or("").to_string(),
                    secs: m.secs,
                    cut: crate::related::a_cut(&e.title),
                    family: {
                        let prof = crate::flow::perceive::profile(self, &key);
                        let tags = prof.map_or(&[][..], |p| p.tags()).iter().map(|t| t.name.as_str());
                        let greek = crate::flow::greek::find(isrc.unwrap_or(""), &e.artist, &e.title)
                            .map(|s| s.genre.as_str())
                            .or_else(|| crate::flow::greek::artist_genre(&e.artist));
                        let own = genre.get(key.as_str()).copied();
                        tags.chain(greek).chain(own).find_map(crate::flow::sequence::family)
                    },
                    sound: None,
                    key,
                }
            })
            .collect()
    }

    /// Starts Flow's set over from the collection's song at `index`: one picked, or playing as Flow comes on.
    fn flow_reseed(&mut self, index: usize) {
        let Some(e) = self.entries.get(index) else { return };
        let key = entry_key(e);
        self.flow_seq.pool = self.flow_pool();
        crate::flow::sequence::reseed(&mut self.flow_seq, &key);
    }

    /// The song Flow plays next when nothing is lined up, planned a few songs ahead; the rest are logged as the
    /// songs to fetch ahead.
    fn flow_fill(&mut self) -> Option<usize> {
        // A pool made before the histories last changed is made again with them.
        let heard = crate::flow::history::changed();
        if heard || self.flow_seq.pool.len() != self.entries.len() {
            let playing = self.listen_live().and_then(|d| self.listen_index(d));
            self.flow_reseed(playing? as usize);
        }
        // Embeddings come in as songs are heard, after the pool was made.
        let mut seq = std::mem::take(&mut self.flow_seq);
        crate::flow::sequence::hear(&mut seq, |k| crate::flow::perceive::profile(self, k)?.embedding.clone());
        self.flow_seq = seq;
        let mut skip: Vec<String> = self.plays.recent().into_iter().take(30).map(str::to_string).collect();
        // Nor what the decks hold: the song playing was picked again for its own deck.
        skip.extend(self.decks.iter().filter_map(|d| d.loaded.as_ref()).map(|l| entry_key(&l.entry)));
        // Nor the bundled samples: a kick or an airhorn is no song for a set, and the pool once picked nothing else.
        skip.extend(self.entries.iter().filter(|e| matches!(e.source, Source::Sample(_))).map(entry_key));
        crate::flow::audience::refresh_soon(|| self.hub.chart_sources());
        let on = self
            .hub
            .signed_in()
            .into_iter()
            .filter(|&sv| crate::flow::history::switch(sv).is_some_and(|o| self.settings.on(o)));
        crate::flow::history::refresh_soon(&self.hub.history_asker(), &on.collect::<Vec<_>>());
        self.flow_seq.room = crate::flow::audience::state();
        self.flow_seq.scenes = self.flow_scenes.clone();
        let picks = crate::flow::sequence::next_songs(&mut self.flow_seq, 6, &skip);
        if let Some(s) = picks.first().and_then(|p| self.flow_seq.pool.iter().find(|s| s.key == p.key)) {
            crate::flow::audience::song_began(s.energy, &s.crowd);
            use crate::flow::audience::{FAMOUS, SING};
            crate::flow::arc::began(&s.key, s.energy, s.bpm, s.crowd[FAMOUS], s.crowd[SING]);
        }
        let ahead: Vec<String> =
            picks.iter().filter(|p| p.prefetch).map(|p| format!("{} ({:.2})", p.key, p.score)).collect();
        self.flow_ahead = picks.iter().filter(|p| p.prefetch).map(|p| p.key.clone()).collect();
        crate::log::note(&format!("flow set: next {:?}, ahead {ahead:?}", picks.first().map(|p| &p.key)));
        self.flow_pick = picks.first().map(|p| (p.key.clone(), p.score));
        self.entry_by_key(&picks.first()?.key)
    }

    /// Bars of a deck's structure, as `pick` finds them, in the deck's frames.
    fn section_frames(
        &self,
        d: usize,
        pick: impl Fn(&crate::flow::structure::Structure) -> Option<(usize, usize)>,
    ) -> Option<(f64, f64)> {
        let l = self.decks[d].loaded.as_ref()?;
        let s = l.structure.as_ref()?;
        let (a, b) = pick(s)?;
        let rate = f64::from(l.rate);
        Some((s.seconds(a) * rate, s.seconds(b) * rate))
    }

    /// Reads deck `d`'s song structure again off the screen's thread, its lyrics as they are now.
    fn structure_again(&self, d: usize, path: std::sync::Arc<std::path::Path>) {
        let Some(l) = &self.decks[d].loaded else { return };
        let Some(grid) = l.grid.filter(|_| !l.detail.is_empty()) else { return };
        let (detail, phrases, lines) = (l.detail.clone(), l.phrases.clone(), l.lyrics.lines.clone());
        let chroma = l.structure.as_ref().map(|s| s.chroma.clone()).unwrap_or_default();
        let (rate, length, key, tx) = (l.rate, l.frames, l.key, self.job_sender());
        let downs = self.decks[d].downs.clone();
        std::thread::spawn(move || {
            let at = SongAt {
                path: Some(&*path),
                downs: &downs,
                detail: &detail,
                grid,
                rate,
                length,
                key,
                phrases: &phrases,
            };
            let st = song_structure(&at, &lines, None, &chroma);
            let _ = tx.send((Job::Structure(d, path, Box::new(st)), None));
        });
    }

    /// A song's structure by its file: from a deck holding it, else as kept when it was last loaded.
    pub fn structure_of(
        &self,
        song: &std::path::Path,
    ) -> Option<std::borrow::Cow<'_, crate::flow::structure::Structure>> {
        let on_deck = self.decks.iter().filter_map(|d| d.loaded.as_ref()).find(|l| l.entry.path() == Some(song));
        match on_deck.and_then(|l| l.structure.as_ref()) {
            Some(s) => Some(std::borrow::Cow::Borrowed(s)),
            None => crate::flow::structure::cached(song).map(std::borrow::Cow::Owned),
        }
    }

    /// A deck's song as Flow hears it, from its analysis; None without a beat grid.
    fn aura_of(&self, d: usize) -> Option<crate::flow::Aura> {
        let l = self.decks[d].loaded.as_ref()?;
        // The catalogues' surest genre, once one is sure enough, picks the genre's priors.
        let tag = crate::flow::perceive::profile(self, &entry_key(&l.entry)).and_then(|p| p.tags().first());
        let genre = tag.filter(|t| t.confidence >= 0.3).map(|t| t.name.clone());
        let deck = &self.decks[d];
        let downs: &[f64] = if deck.misread == Some(deck.load_number) { &[] } else { &deck.downs };
        let mut aura = aura_from(l, downs, deck.grid_fit, self.telemetry.decks[d].stems > 0, genre);
        // Flow's own form, once read, gives the lines it mixes on: the same ones the deck shows.
        if let Some(st) = l.structure.as_ref().filter(|s| s.bar > 0.0 && !s.sections.is_empty()) {
            aura.phrases = st.phrases();
        }
        // The engine's measured share of beats on the grid already says how surely it is the beat: guessed bars
        // or a doubled tempo still beat-match, so only an unmeasured grid is trusted less for them.
        let measured = deck.grid_fit.is_finite() && deck.grid_fit > 0.0;
        if self.decks[d].downs_guessed && !measured {
            aura.confidence *= 0.8;
        }
        let catalogue = crate::flow::perceive::profile(self, &entry_key(&l.entry)).and_then(|p| p.meta.as_ref());
        if let Some(k) = catalogue.and_then(|m| crate::flow::perceive::octave_against(aura.bpm, m.bpm))
            && aura.grid
            && !measured
            && k != 1.0
        {
            aura.confidence *= 0.5;
        }
        crate::flow::perceive::confirm(&mut aura, catalogue.map_or(0.0, |m| m.bpm));
        // The Greek song table's genre and meter where it holds the song: a 9/8 or 7/8 is never beatmatched.
        let isrc = catalogue.map_or("", |m| m.isrc.as_str());
        if let Some(s) = crate::flow::greek::find(isrc, &l.entry.artist, &l.entry.title) {
            aura.genre = Some(s.genre.clone());
            aura.meter = if s.odd() { s.meter } else { aura.meter };
        }
        Some(aura)
    }

    /// The next 1 to 3 songs (the set planner's picks, then the player's line), each decoded and analysed once
    /// ahead of its turn on background cores, one at a time, while the phone is cool; on any network.
    fn flow_ahead_step(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        // Stems are made where the listener asks for them, or for a Flow plan that plays them: made for every
        // song while Flow was on, they held the cores and heated the phone.
        let planned = self.flow_on() && self.flow_plan.is_some_and(|(.., p)| p.stems);
        let stems = self.settings.on(crate::settings::Opt::Stems) || planned;
        if djsugar_engine::separation::on_load() != stems {
            djsugar_engine::separation::set_on_load(stems);
        }
        if !self.flow_on() || self.ahead_busy.load(Relaxed) {
            return;
        }
        let hot = djsugar_engine::background::heat_felt() >= 3 || djsugar_engine::background::held_for_heat();
        if !crate::ahead::may_analyse(hot, crate::ahead::battery(), djsugar_engine::background::charging()) {
            return;
        }
        let hints: Vec<usize> = self.flow_ahead.iter().filter_map(|k| self.entry_by_key(k)).collect();
        let line: Vec<usize> = self.listen_upcoming(crate::ahead::FLOW_DEPTH).into_iter().map(|i| i as usize).collect();
        let on_deck: Vec<String> =
            self.decks.iter().filter_map(|d| d.loaded.as_ref()).map(|l| entry_key(&l.entry)).collect();
        let next = crate::ahead::flow_queue(&hints, &line).into_iter().find_map(|i| {
            let e = self.entries.get(i)?;
            let key = entry_key(e);
            let due = e.path().is_some_and(std::path::Path::is_file) && !self.ahead_ready.contains_key(&key);
            (due && !on_deck.contains(&key)).then(|| (key, e.clone()))
        });
        let Some((key, entry)) = next else { return };
        self.ahead_ready.insert(key.clone(), crate::flow::feedback::Ready::default());
        let ears =
            (self.settings.on(crate::settings::Opt::LyricsOnline), self.settings.on(crate::settings::Opt::LyricsByEar));
        let (tx, busy) = (self.jobs.0.clone(), self.ahead_busy.clone());
        busy.store(true, Relaxed);
        let spawned = std::thread::Builder::new().name("flow ahead".into()).spawn(move || {
            djsugar_engine::background::lower_priority();
            let _turn = djsugar_engine::background::turn(djsugar_engine::background::Work::Beats);
            let t = entry
                .path()
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|b| sugar_decode::bytes(b, entry.extension()).ok());
            // Its words timed online or by ear, by the hub's own path for the song lined up next, then read back
            // (from the lyric store beside it) for the one-word chops.
            let lyrics = entry.path().map(|p| {
                let secs = t.as_ref().map_or(0.0, |t| t.frames.len() as f64 / f64::from(t.rate.max(1)));
                crate::lyrics::ahead(p, &entry.artist, &entry.title, secs);
                let kept = std::fs::read_to_string(p.with_extension("lrc")).unwrap_or_default();
                let checked = kept.lines().take(20).any(|x| x.trim() == djsugar_engine::word_timing::CHECKED);
                (crate::lyrics::find(p, &entry.artist, &entry.title, secs, ears.0), checked)
            });
            let lyrics = lyrics.filter(|(ly, _)| ly.lines.iter().any(|x| x.start.is_some()));
            if let Some(t) = t {
                let job = Job::Ahead(key.clone());
                let l = analyse(&t, entry, true, &job, ears, &tx, false, None);
                let cut = l.structure.clone().zip(l.grid).map(|(st, g)| {
                    let song = crate::flow::capture::Song {
                        key: key.clone(),
                        title: l.entry.title.to_string(),
                        bpm: g.bpm,
                        tonic: l.key,
                    };
                    let words = lyrics.as_ref().map(|(ly, checked)| {
                        crate::flow::lyrics::Index::build(&crate::flow::lyrics::Song {
                            title: &l.entry.title,
                            artist: &l.entry.artist,
                            lines: &ly.lines,
                            checked: *checked,
                            grid: l.grid,
                            bars: Some((st.bar, st.first)),
                            phrases: &l.phrases,
                            vocal: None,
                        })
                    });
                    (song, st, words)
                });
                let (title, artist, phrases, grid) =
                    (l.entry.title.clone(), l.entry.artist.clone(), l.phrases.clone(), l.grid);
                let path = l.entry.path().map(std::path::Path::to_path_buf);
                let _ = tx.send((job, Some(l)));
                let secs = t.frames.len() as f64 / f64::from(t.rate.max(1));
                // The hook's words timed in its separated bars and kept in the lyric store; the region's energy is
                // the vocal level its words are weighed by.
                let heard = move |vocal: &[[f32; 2]], rate: u32, at: f64, st: &crate::flow::structure::Structure| {
                    let (ly, checked) = lyrics.as_ref()?;
                    let end = at + vocal.len() as f64 / f64::from(rate.max(1));
                    let inside: Vec<usize> = (0..ly.lines.len())
                        .filter(|&i| ly.lines[i].start.is_some_and(|s| s >= at && s < end))
                        .collect();
                    let part: Vec<_> = inside.iter().map(|&i| ly.lines[i].clone()).collect();
                    let placed = djsugar_engine::word_timing::time_region(vocal, rate, at, &part).ok().flatten()?;
                    let mut lines = ly.lines.clone();
                    for (&i, l) in inside.iter().zip(placed) {
                        lines[i] = l;
                    }
                    if let Some(p) = &path {
                        crate::lyrics::keep_heard_in_part(p, &lines);
                    }
                    let rate_l = djsugar_engine::vocals::RATE;
                    let own = djsugar_engine::word_timing::region_levels(vocal, rate);
                    let mean = own.iter().map(|&x| f32::from(x)).sum::<f32>() / own.len().max(1) as f32 / 255.0;
                    let mut level = vec![mean; (secs * rate_l) as usize + 1];
                    let from = (at * rate_l) as usize;
                    for (k, &x) in own.iter().enumerate() {
                        if let Some(v) = level.get_mut(from + k) {
                            *v = f32::from(x) / 255.0;
                        }
                    }
                    Some(crate::flow::lyrics::Index::build(&crate::flow::lyrics::Song {
                        title: &title,
                        artist: &artist,
                        lines: &lines,
                        checked: *checked,
                        grid,
                        bars: Some((st.bar, st.first)),
                        phrases: &phrases,
                        vocal: Some((&level, rate_l)),
                    }))
                };
                // Its samples are cut after, so a tease or a callback has them ready: stems from their own bars.
                if let Some((song, st, words)) = cut {
                    let frames = std::sync::Arc::from(t.frames);
                    let structure = st.clone();
                    let heard = move |v: &[[f32; 2]], r: u32, at: f64| heard(v, r, at, &structure);
                    let made =
                        crate::flow::capture::capture_frames(&song, &st, frames, t.rate, words.as_ref(), Some(&heard));
                    crate::log::note(&format!("flow capture: {} samples ahead from {:?}", made.len(), song.title));
                }
            }
            busy.store(false, Relaxed);
        });
        if spawned.is_err() {
            self.ahead_busy.store(false, Relaxed);
        }
    }

    /// A song got ready ahead: what it has is kept and logged, and Flow's profile of it is asked for.
    fn ahead_done(&mut self, key: String, l: &Loaded) {
        let aura = aura_from(l, &[], f32::NAN, false, None);
        let ask = crate::flow::meta::Ask {
            artist: l.entry.artist.to_string(),
            title: l.entry.title.to_string(),
            seconds: l.frames as f64 / f64::from(l.rate.max(1)),
            isrc: String::new(),
            measured: crate::estimate::measured_tempo(&l.entry.artist, &l.entry.title),
        };
        self.profiles.ask(&key, ask, l.entry.path(), &aura);
        let r = self.readiness(l, false, &key);
        let missing = r.missing();
        crate::log::note(&format!("flow ahead: {:?} ready, still without {missing:?} until its deck", l.entry.title));
        self.ahead_ready.insert(key, r);
        // Only the songs still coming are remembered.
        if self.ahead_ready.len() > 4 * crate::ahead::FLOW_DEPTH {
            self.ahead_ready.clear();
        }
    }

    /// What a song has of being fully ready to be mixed.
    fn readiness(&self, l: &Loaded, stems: bool, key: &str) -> crate::flow::feedback::Ready {
        crate::flow::feedback::Ready {
            decoded: l.frames > 0,
            grid: l.grid.is_some(),
            key: l.key.is_some(),
            stems,
            lyrics: !l.lyrics.lines.is_empty() && !l.lyrics.untimed(),
            structure: l.structure.is_some(),
            perception: crate::flow::perceive::profile(self, key).is_some(),
        }
    }
}

/// What a deck's analysis holds so far, see [`State::flow_heard_of`].
#[derive(Hash)]
struct HeardOf {
    load: u64,
    quarters: usize,
    grid: Option<(u64, u64)>,
    key: bool,
    lufs: bool,
    phrases: usize,
    structure: bool,
    downs: usize,
    stems: bool,
    /// The grid's fit in twentieths and the genre: a plan made on a 0.03 grid is made again once it is heard.
    fit: i32,
    genre: bool,
    /// The catalogue's tempo: an unsure grid is mixed at it once it comes in.
    catalogue: u64,
}

fn heard_of(h: &HeardOf) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut s = std::collections::hash_map::DefaultHasher::new();
    h.hash(&mut s);
    // Never 0, which stands for an empty deck.
    s.finish() | 1
}

/// A song as Flow hears it, from what its load worked out; `stems` when its deck has them.
fn aura_from(l: &Loaded, downs: &[f64], grid_fit: f32, stems: bool, genre: Option<String>) -> crate::flow::Aura {
    // The vocal stem's levels, kept beside the song once its vocals were separated.
    let vocals = l.entry.path().and_then(djsugar_engine::vocals::cached);
    crate::flow::aura(&crate::flow::Facts {
        detail: &l.detail,
        per: DETAIL_FRAMES,
        grid: l.grid,
        rate: l.rate,
        frames: l.frames,
        key: l.key,
        phrases: &l.phrases,
        lufs: l.level.map(|v| v.lufs),
        genre: genre.as_deref(),
        stems,
        vocals: vocals.as_deref(),
        vocal_rate: djsugar_engine::vocals::RATE,
        downbeats: downs,
        grid_fit,
    })
}

impl State {
    /// Starts Flow's profile of a deck's song, and logs what is known of it so far.
    fn perceive(&mut self, d: usize, aura: &crate::flow::Aura) {
        let Some(l) = self.decks[d].loaded.as_ref() else { return };
        let key = entry_key(&l.entry);
        let ask = crate::flow::meta::Ask {
            artist: l.entry.artist.to_string(),
            title: l.entry.title.to_string(),
            seconds: l.frames as f64 / f64::from(l.rate.max(1)),
            isrc: String::new(),
            measured: crate::estimate::measured_tempo(&l.entry.artist, &l.entry.title),
        };
        let path = l.entry.path().map(std::path::Path::to_path_buf);
        self.profiles.ask(&key, ask, path.as_deref(), aura);
        if let Some(p) = crate::flow::perceive::profile(self, &key) {
            crate::log::note(&format!("flow: {}: {}", l.entry.title, p.describe()));
        }
    }

    /// The catalogue's tempo (TIDAL, Deezer) of deck `d`'s song, 0 unknown.
    fn catalogue_bpm(&self, d: usize) -> f64 {
        let Some(l) = self.decks[d].loaded.as_ref() else { return 0.0 };
        crate::flow::perceive::profile(self, &entry_key(&l.entry)).and_then(|p| p.meta.as_ref()).map_or(0.0, |m| m.bpm)
    }

    /// Sets deck `d`'s grid to [`crate::flow::perceive::reconciled`] from the same first beat: the deck, its
    /// sync and Flow then count the song's own beats. A grid the DJ locked is left.
    fn rescale_misread(&mut self, d: usize) {
        let cat = self.catalogue_bpm(d);
        let deck = &mut self.decks[d];
        if deck.grid_locked || self.flow.is_some() {
            return;
        }
        let Some(l) = deck.loaded.as_mut() else { return };
        let Some(g) = l.grid else { return };
        let bpm = crate::flow::perceive::reconciled(g.bpm, true, cat);
        if (bpm - g.bpm).abs() < 1e-9 {
            return;
        }
        crate::log::note(&format!(
            "flow: {}: its grid's {:.1} bpm is a {:.2}x misread of the catalogue's {bpm:.1}; its beats are set to {bpm:.1}",
            l.entry.title,
            g.bpm,
            g.bpm / bpm
        ));
        deck.grid_undo.push(g);
        l.grid = Some(sugar_analysis::Grid { bpm, first_beat: g.first_beat });
        deck.misread = Some(deck.load_number);
    }

    /// Plans the mix out of the playing deck into the other once per pair of loads, and logs it.
    fn flow_ready(&mut self, live: usize) {
        self.rescale_misread(live);
        self.rescale_misread(1 - live);
        let pair = (self.decks[live].load_number, self.decks[1 - live].load_number);
        self.flow_take_plan(pair);
        // A plan made before a song's beats were heard, or before its length changed, is made again.
        let on = [live, 1 - live].map(|d| self.flow_basis(d));
        let moved =
            on.iter().zip(self.flow_planned_on).any(|(n, w)| (n.0 - w.0).abs() > 0.1 || (n.1 - w.1).abs() > 0.5);
        // So is one made before the rest of a song's analysis came in: its waveform, phrases, key, beats or stems.
        let heard = [live, 1 - live].map(|d| self.flow_heard_of(d));
        let grew = heard != [self.flow_seen[live], self.flow_seen[1 - live]];
        if self.flow.is_none() && (moved || grew) && self.flow_plan.is_some_and(|(x, y, _)| (x, y) == pair) {
            // New analysis replans only a plan it broke (tempo gap, form, voices); a plan that holds is kept.
            let plan = self.flow_plan.map(|(.., p)| p);
            let (a, b) = (self.aura_of(live), self.aura_of(1 - live));
            // Analysis that leaves the songs heard as they were planned on changes nothing to plan again on.
            let alike = !moved
                && self
                    .flow_planned_auras
                    .as_deref()
                    .is_some_and(|(x, y)| a.as_ref() == Some(x) && b.as_ref() == Some(y));
            let was = self.flow_planned_auras.as_deref();
            let unbroken = |a: &crate::flow::Aura, b: &crate::flow::Aura, p: &crate::flow::Plan| {
                was.is_some_and(|(x, y)| !crate::flow::broke((x, y), (a, b), p))
            };
            if alike || (!moved && matches!((&a, &b, plan), (Some(a), Some(b), Some(p)) if unbroken(a, b, &p))) {
                (self.flow_seen[live], self.flow_seen[1 - live]) = (heard[0], heard[1]);
            } else if let (Some(a), Some(b), Some(p)) = (&a, &b, plan)
                && crate::flow::holds(a, b, &p)
            {
                crate::log::note(&format!(
                    "flow: plan kept, {} still holds on the new analysis",
                    crate::flow::compose::describe(&p)
                ));
                self.flow_planned_on = on;
                (self.flow_seen[live], self.flow_seen[1 - live]) = (heard[0], heard[1]);
            } else {
                let why = if moved { "the songs' grid or length changed" } else { "the new analysis broke it" };
                crate::log::note(&format!("flow: planned again, {why} ({:?} -> {on:?})", self.flow_planned_on));
                self.flow_plan = None;
            }
        }
        if !self.flow_on() || self.flow_plan.is_some_and(|(x, y, _)| (x, y) == pair) {
            return;
        }
        // A deck still loading holds the last song: a plan made now would mix into the song that just ended.
        if let Some(why) = self.flow_coming(1 - live) {
            // The same song loaded again over itself keeps its plan, taken on by the new load: dropped, the mix was lost.
            let next = &self.decks[1 - live];
            let again = next.loading
                && next
                    .asked
                    .as_ref()
                    .zip(next.loaded.as_ref())
                    .is_some_and(|(a, l)| a.title == l.entry.title && a.artist == l.entry.artist);
            if again && let Some(kept) = self.flow_plan.as_mut().filter(|k| k.0 == pair.0) {
                kept.1 = pair.1;
                return;
            }
            if self.flow_plan.take().is_some() {
                crate::log::note(&format!("flow: plan dropped, {why}"));
            }
            return;
        }
        // A plan is made once, on both songs' analysis: it waits for it while A cannot yet be mixed out of,
        // rather than plan on a placeholder and plan again as each part comes in.
        if (self.decks[live].analysing || self.decks[1 - live].analysing) && !self.flow_due(live) {
            return;
        }
        // The same pair is planned once; only a new song on either deck asks again.
        if self.flow_asking.as_ref().is_some_and(|k| k.pair == pair && (k.quick || (k.on == on && k.heard == heard))) {
            return;
        }
        let (Some(a), Some(b)) = (self.aura_of(live), self.aura_of(1 - live)) else {
            self.flow_plan = None;
            return;
        };
        let title = |d: usize| self.decks[d].loaded.as_ref().map_or(String::new(), |l| l.entry.title.to_string());
        let (ta, tb) = (title(live), title(1 - live));
        self.perceive(live, &a);
        self.perceive(1 - live, &b);
        (self.flow_seen[live], self.flow_seen[1 - live]) = (heard[0], heard[1]);
        self.flow_lyric_index(live);
        self.flow_lyric_index(1 - live);
        self.flow_keep_heard(live);
        self.flow_keep_heard(1 - live);
        self.flow_spawn(live, (&a, &b), None, (ta, tb), (on, heard));
    }

    /// Asks a worker for the plan out of deck `live`, from `at` for a short one; the tick takes it in when back.
    fn flow_spawn(
        &mut self,
        live: usize,
        (a, b): (&crate::flow::Aura, &crate::flow::Aura),
        at: Option<f64>,
        (ta, tb): (String, String),
        (on, heard): ([(f32, f64); 2], [u64; 2]),
    ) -> bool {
        let pair = (self.decks[live].load_number, self.decks[1 - live].load_number);
        let ask = self.flow_ask(live, a, b, at, crate::flow::seed(&ta, &tb));
        let (tx, rx) = std::sync::mpsc::channel();
        let work = move || {
            let t = std::time::Instant::now();
            let p = ask.run();
            let _ = tx.send((p, t.elapsed().as_millis()));
        };
        crate::log::note(&format!("flow: planning {ta:?} -> {tb:?} on a worker"));
        if let Err(e) = std::thread::Builder::new().name("flow plan".into()).spawn(work) {
            crate::log::note(&format!("flow: no worker for the plan ({e}); it waits for the next tick"));
            return false;
        }
        let (bpm, lufs) = ((a.bpm, b.bpm), (a.lufs, b.lufs));
        let quick = at.is_some();
        let auras = Box::new((a.clone(), b.clone()));
        let titles = (ta, tb);
        self.flow_asking = Some(FlowAsking { pair, on, heard, next: 1 - live, quick, rx, titles, bpm, lufs, auras });
        true
    }

    /// Takes in the plan the worker made, if it is back and still for the songs on the decks (`pair`).
    fn flow_take_plan(&mut self, pair: (u64, u64)) {
        let Some(k) = &self.flow_asking else { return };
        let (p, ms) = match k.rx.try_recv() {
            Ok(got) => got,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                crate::log::note("flow: the plan's worker gave up; planned again");
                self.flow_asking = None;
                return;
            }
        };
        let Some(k) = self.flow_asking.take() else { return };
        let (ta, tb) = &k.titles;
        if k.pair != pair {
            crate::log::note(&format!("flow: plan {ta:?} -> {tb:?} dropped, a deck has another song now"));
            return;
        }
        crate::log::note(&crate::flow::describe(&p, (ta, k.bpm.0), (tb, k.bpm.1), k.lufs));
        crate::log::note(&format!(
            "flow: plan armed: {} at A {:.0} s, made in {ms} ms off the screen's thread",
            crate::flow::compose::describe(&p),
            p.out_at
        ));
        if self.telemetry.decks[k.next].stems == 0 {
            crate::log::note(&format!("flow: {tb:?} planned before its stems are in; they are being made on its deck"));
        }
        // A plan that plays stems starts them over its window alone (with stems on load off): made for whole
        // songs, most of their work was never heard.
        if p.stems {
            let ([a0, a1], [b0, b1]) = self.flow_stem_spans(&p, 1 - k.next);
            djsugar_engine::separation::ask_span(1 - k.next, a0, a1);
            djsugar_engine::separation::ask_span(k.next, b0, b1);
            crate::log::note(&format!(
                "flow: stems asked for {:.0} s of A from {a0:.0} s and {:.0} s of B from {b0:.0} s",
                a1 - a0,
                b1 - b0
            ));
        }
        self.flow_planned_on = k.on;
        self.flow_planned_auras = Some(k.auras);
        self.flow_plan = Some((pair.0, pair.1, p));
    }

    /// What deck `d`'s analysis amounts to so far, as one number that changes when Flow would hear the song
    /// differently: the waveform decoded by quarters, the grid, key, loudness, phrases, sections, downbeats and
    /// stems. 0 for an empty deck.
    fn flow_heard_of(&self, d: usize) -> u64 {
        let Some(l) = self.decks[d].loaded.as_ref() else { return 0 };
        let want = (l.frames / DETAIL_FRAMES).max(1);
        heard_of(&HeardOf {
            load: self.decks[d].load_number,
            quarters: (l.detail.len() * 4 / want).min(4),
            grid: l.grid.map(|g| (g.bpm.to_bits(), g.first_beat.to_bits())),
            key: l.key.is_some(),
            lufs: l.level.is_some(),
            phrases: l.phrases.len(),
            structure: l.structure.is_some(),
            downs: self.decks[d].downs.len(),
            stems: self.telemetry.decks[d].stems > 0,
            fit: if self.decks[d].grid_fit.is_finite() { (self.decks[d].grid_fit * 20.0).round() as i32 } else { -1 },
            genre: crate::flow::perceive::profile(self, &entry_key(&l.entry))
                .and_then(|p| p.tags().first())
                .is_some_and(|t| t.confidence >= 0.3),
            catalogue: self.catalogue_bpm(d).to_bits(),
        })
    }

    /// The grid's tempo (0 with no grid heard) and length in s of the song on deck `d`, as plans are made on.
    fn flow_basis(&self, d: usize) -> (f32, f64) {
        let Some(l) = self.decks[d].loaded.as_ref() else { return (0.0, 0.0) };
        (l.grid.map_or(0.0, |g| g.bpm as f32), l.frames as f64 / f64::from(l.rate.max(1)))
    }

    /// Each control of deck `d` a move may leave off the song's own, with the song's own value: EQ, filter,
    /// tempo, key and stem levels.
    fn home_of(&self, d: usize) -> Vec<(String, String, f64)> {
        let (eq, fx, deck) =
            (djsugar_engine::eq_group(d), djsugar_engine::quick_effect_group(d), djsugar_engine::deck_group(d));
        let own = self.own_eq(d);
        let mut v: Vec<(String, String, f64)> =
            (0..3).map(|i| (eq.clone(), format!("parameter{}", i + 1), f64::from(own[i]))).collect();
        v.push((fx, "super1".into(), f64::from(self.decks[d].knobs[3])));
        let range = self.ctl(&deck, "rateRange").max(0.01);
        v.push((deck.clone(), "rate".into(), (self.own_rate(d) / range).clamp(-1.0, 1.0)));
        v.push((deck, "pitch".into(), f64::from(self.decks[d].semitones)));
        if self.telemetry.decks[d].stems > 0 {
            v.extend(
                (0..4).map(|k| (djsugar_engine::stem_group(d, k), "volume".into(), f64::from(self.own_stem(d, k)))),
            );
        }
        v
    }

    /// The home watchdog: a deck playing alone with no move on it has every control glided back to the song's
    /// own over a bar, and the loop Flow left let go; each homing is logged.
    fn flow_watch_step(&mut self) {
        let busy =
            self.flow.is_some() || self.flow_remix.is_some() || self.flow_perform.is_some() || self.flow_home.is_some();
        let playing: Vec<usize> = (0..2).filter(|&d| self.telemetry.decks[d].playing).collect();
        if !self.flow_on() || self.control.is_none() || busy || self.auto.is_some_and(|a| a.fade.is_some()) {
            self.flow_watch = (None, Vec::new());
            return;
        }
        let now = crate::clock::now();
        let dt = self.flow_watch.0.map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f64()).min(0.1);
        self.flow_watch.0 = Some(now);
        let [d] = playing[..] else { return };
        let bpm = self.decks[d].loaded.as_ref().and_then(|l| l.grid).map_or(120.0, |g| g.bpm);
        let step = dt * bpm / 240.0;
        let mut homed = Vec::new();
        for (g, item, home) in self.home_of(d) {
            let v = self.ctl(&g, &item);
            let i = self.flow_watch.1.iter().position(|(x, y, _)| *x == g && *y == item);
            if (v - home).abs() < 1e-3 {
                if let Some(i) = i {
                    self.flow_watch.1.swap_remove(i);
                }
                continue;
            }
            let gap = match i {
                Some(i) => self.flow_watch.1[i].2,
                None => {
                    homed.push(item.clone());
                    self.flow_watch.1.push((g.clone(), item.clone(), (v - home).abs()));
                    (v - home).abs()
                }
            };
            self.ctl_set(&g, &item, home_glide(v, home, gap, step));
        }
        let looped =
            self.ctl(&djsugar_engine::deck_group(d), "loop_enabled") != 0.0 && self.decks[d].loop_range.is_none();
        if looped {
            self.send(Command::Loop(d, None));
            homed.push("loop".into());
        }
        if !homed.is_empty() {
            crate::log::note(&format!(
                "flow: deck {d} plays alone off its own controls; glided home over a bar: {}",
                homed.join(", ")
            ));
        }
    }

    /// Whether the song on `live` is past where a plan may first start its mix out: the club floor of the song
    /// played ([`crate::flow::timing::PLAYED_LEAST`]), less the plan's lead.
    fn flow_due(&self, live: usize) -> bool {
        let Some(l) = self.decks[live].loaded.as_ref() else { return true };
        let rate = f64::from(l.rate.max(1));
        let earliest = crate::flow::timing::PLAYED_LEAST * l.frames as f64 / rate - crate::flow::timing::LEAD;
        self.telemetry.decks[live].position / rate >= earliest
    }

    /// Why deck `d` holds no song Flow may plan into yet: one is being fetched or loaded over it.
    fn flow_coming(&self, d: usize) -> Option<&'static str> {
        let same = |a: &library::Entry, b: &library::Entry| a.title == b.title && a.artist == b.artist;
        let stale =
            self.decks[d].asked.as_ref().zip(self.decks[d].loaded.as_ref()).is_some_and(|(a, l)| !same(a, &l.entry));
        if self.hub.fetching.iter().any(|f| f.1 == d) {
            Some("the next song is still being fetched")
        } else if self.decks[d].loading || stale {
            Some("the next song is still loading on its deck")
        } else {
            None
        }
    }

    /// Keeps how singable and how hype deck `d`'s song is, from its lyric index and form, for Flow's planner.
    fn flow_keep_heard(&self, d: usize) {
        let Some(l) = self.decks[d].loaded.as_ref() else { return };
        let n = self.decks[d].load_number;
        let len = l.frames as f64 / f64::from(l.rate.max(1));
        let lyric = self.flow_lyrics[d].as_ref().filter(|(k, _)| *k == n);
        let (sing, hook) = lyric.map_or((0.0, 0.0), |(_, i)| crate::flow::audience::sing_along(i, len));
        let hype = l.structure.as_ref().map_or(0.0, crate::flow::audience::hype);
        if sing > 0.0 || hype > 0.0 {
            crate::flow::audience::keep_heard(&entry_key(&l.entry), crate::flow::audience::Heard { sing, hook, hype });
        }
    }

    /// Builds the lyric index of deck `d`'s song once a load, from its timed lyrics; none while it has none.
    fn flow_lyric_index(&mut self, d: usize) {
        let n = self.decks[d].load_number;
        if self.flow_lyrics[d].as_ref().is_some_and(|(k, _)| *k == n) {
            return;
        }
        let Some(l) = self.decks[d].loaded.as_ref() else { return };
        if l.lyrics.lines.iter().all(|x| x.start.is_none()) {
            return;
        }
        let path = l.entry.path();
        let checked = path.is_some_and(|p| {
            let kept = std::fs::read_to_string(p.with_extension("lrc")).unwrap_or_default();
            kept.lines().take(20).any(|x| x.trim() == djsugar_engine::word_timing::CHECKED)
        });
        let levels = path.and_then(djsugar_engine::vocals::cached);
        let vocal: Option<Vec<f32>> = levels.as_deref().map(|v| v.iter().map(|&x| f32::from(x) / 255.0).collect());
        let index = crate::flow::lyrics::Index::build(&crate::flow::lyrics::Song {
            title: &l.entry.title,
            artist: &l.entry.artist,
            lines: &l.lyrics.lines,
            checked,
            grid: l.grid,
            bars: l.structure.as_ref().map(|s| (s.bar, s.first)),
            phrases: &l.phrases,
            vocal: vocal.as_deref().map(|v| (v, djsugar_engine::vocals::RATE)),
        });
        self.flow_rarity.add(&index);
        self.flow_lyrics[d] = Some((n, index));
    }

    /// What Flow's planner needs of both songs, owned, so the plan can be made on a worker thread.
    fn flow_ask(
        &self,
        live: usize,
        a: &crate::flow::Aura,
        b: &crate::flow::Aura,
        at: Option<f64>,
        seed: u64,
    ) -> FlowAsk {
        let next = 1 - live;
        let key_a = self.decks[live].loaded.as_ref().map(|l| entry_key(&l.entry)).unwrap_or_default();
        let key_b = self.decks[next].loaded.as_ref().map(|l| entry_key(&l.entry)).unwrap_or_default();
        let pa = crate::flow::perceive::profile(self, &key_a);
        let pb = crate::flow::perceive::profile(self, &key_b);
        let index = |d: usize| {
            let n = self.decks[d].load_number;
            self.flow_lyrics[d].as_ref().filter(|(k, _)| *k == n).map(|(_, i)| i.clone())
        };
        let cue = self.decks[live].loaded.as_ref().and_then(|l| {
            let (n, f) = self.decks[live].cues.iter().enumerate().find_map(|(n, c)| c.map(|f| (n, f)))?;
            Some((n as u8, f / f64::from(l.rate.max(1))))
        });
        let forms = [live, next].map(|d| {
            let path = self.decks[d].loaded.as_ref()?.entry.path()?;
            self.structure_of(path).map(std::borrow::Cow::into_owned)
        });
        let chroma: Vec<[f32; 12]> = forms[0]
            .as_ref()
            .map(|f| f.chroma.iter().map(|c| c.map(|v| f32::from(v) / 255.0)).collect())
            .unwrap_or_default();
        // Each song's spectra are read once on a thread of their own; until then the bars stand in.
        let sound = [live, next].map(|d| {
            let l = self.decks[d].loaded.as_ref()?;
            let path: std::sync::Arc<std::path::Path> = l.entry.path()?.into();
            let got = crate::flow::sound::of(&path);
            if got.is_none()
                && let Some(sound) = &l.sound
            {
                crate::flow::sound::prepare(path, sound.clone());
            }
            got
        });
        let tags = [pa, pb].map(|p| p.map_or_else(Vec::new, |p| p.tags().to_vec()));
        let embedding = [pa, pb].map(|p| p.and_then(|p| p.embedding.as_ref()).map(|e| e.values.to_vec()));
        let played = self.flow_played(live);
        let (mut a, mut b) = (a.clone(), b.clone());
        let stems_pace = self.stems_pace(live);
        if stems_pace.is_some_and(|pace| pace > 0.0) {
            (a.stems, b.stems) = (true, true);
        }
        FlowAsk {
            a,
            b,
            at,
            seed,
            last: self.flow_last,
            lyrics: [index(live), index(next)],
            rarity: self.flow_rarity.clone(),
            tags,
            embedding,
            pick: self.flow_pick.as_ref().filter(|(k, _)| *k == key_b).map(|(_, s)| *s),
            cue,
            sound,
            structure: forms,
            chroma,
            crowd: [key_a.as_str(), key_b.as_str()].map(|k| {
                self.flow_seq.pool.iter().find(|s| s.key == k).map_or([0.0; crate::flow::audience::A], |s| s.crowd)
            }),
            played,
            stems_pace,
        }
    }

    /// Seconds of sound stems are made in a second, for Flow to plan a stem move only when its window's can be
    /// made ahead of it; None once both songs' are made, 0 while the phone is warm.
    fn stems_pace(&self, live: usize) -> Option<f64> {
        let made = |d: usize| {
            let l = self.decks[d].loaded.as_ref();
            l.and_then(|l| l.sound.as_ref()).and_then(|s| s.stems()).is_some_and(|s| s.is_complete())
        };
        if made(live) && made(1 - live) {
            return None;
        }
        if djsugar_engine::background::heat_felt() >= 2 || djsugar_engine::background::held_for_heat() {
            return Some(0.0);
        }
        Some(f64::from(djsugar_engine::separation::pace().unwrap_or(STEMS_PACE)))
    }

    /// The spans of A (on `live`) and B a stem plan plays, in s: each song's window and a bar either side.
    fn flow_stem_spans(&self, p: &crate::flow::Plan, live: usize) -> ([f64; 2], [f64; 2]) {
        let bar = |d: usize| self.decks[d].loaded.as_ref().and_then(|l| l.grid).map_or(2.0, |g| 240.0 / g.bpm.max(1.0));
        let span = |at: f64, bar: f64| [(at - bar).max(0.0), at + (p.bars + 1.0) * bar];
        (span(p.out_at, bar(live)), span(p.in_at, bar(1 - live)))
    }

    /// Where the song on deck `d` came in (its start unless a mix brought it in later) and where it is, in s.
    fn flow_played(&self, d: usize) -> crate::flow::timing::Played {
        let rate = self.decks[d].loaded.as_ref().map_or(1.0, |l| f64::from(l.rate.max(1)));
        let (n, at) = self.flow_entered[d];
        let entered = if n == self.decks[d].load_number { at } else { 0.0 };
        let setting = self.settings.get(crate::settings::Opt::FlowSetting);
        // The chorus A leaves after follows the arc: the first to keep a build moving, else the second.
        let hooks = self.decks[d].loaded.as_ref().and_then(|l| l.structure.as_ref()).map(|s| s.hook_ends());
        let length = self.decks[d].seconds(self.decks[d].length());
        let lift = crate::flow::arc::lifts(crate::flow::audience::sensed());
        let hook = crate::flow::timing::exit_hook(hooks.as_deref().unwrap_or_default(), entered, length, lift);
        crate::flow::timing::Played { entered, now: self.telemetry.decks[d].position / rate, setting, hook }
    }

    /// Plans a short mix out of the playing deck from where it is; false when Flow is off or a deck is empty.
    fn flow_quick(&mut self, live: usize) -> bool {
        if !self.flow_on() {
            return false;
        }
        let (Some(a), Some(b)) = (self.aura_of(live), self.aura_of(1 - live)) else { return false };
        let Some(rate) = self.decks[live].loaded.as_ref().map(|l| f64::from(l.rate)) else { return false };
        let title = |d: usize| self.decks[d].loaded.as_ref().map_or_else(String::new, |l| l.entry.title.to_string());
        let (ta, tb) = (title(live), title(1 - live));
        let at = self.telemetry.decks[live].position / rate;
        // A skip or tap soon after a mix tells the scorer it went wrong.
        crate::flow::outcome(crate::flow::Outcome::Skip);
        crate::flow::audience::answered(-1.0);
        // Planned on a worker: on the screen's thread it held a tick 281 ms. The old plan is not played meanwhile.
        self.flow_plan = None;
        let on = [live, 1 - live].map(|d| self.flow_basis(d));
        let heard = [live, 1 - live].map(|d| self.flow_heard_of(d));
        self.flow_spawn(live, (&a, &b), Some(at), (ta, tb), (on, heard))
    }

    /// Whether a hand pick's short mix out of the decks' pair is still being planned.
    fn flow_quick_pending(&self, live: usize) -> bool {
        let pair = (self.decks[live].load_number, self.decks[1 - live].load_number);
        self.flow_asking.as_ref().is_some_and(|k| k.quick && k.pair == pair)
    }

    /// Starts a planned mix: the next song from its point, on the bar the first is on, tempo held by keylock.
    /// Returns the window's length in the next song's frames.
    fn flow_start(&mut self, mut p: crate::flow::Plan, live: usize) -> f64 {
        let to = 1 - live;
        self.flow_moments_off();
        // The ride hands its controls back now: ended a tick later, it cleared the window's fader lane just
        // sent, and B stayed shut until A's end, a cut off A's beat.
        self.flow_ride_off(true);
        self.flow_readiness(to);
        let (Some(l), Some(o)) = (&self.decks[live].loaded, &self.decks[to].loaded) else { return 0.0 };
        // Stems that were not made in time: the same move on the EQ.
        let made = |l: &Loaded, [from, to]: [f64; 2]| {
            let st = l.sound.as_ref().and_then(|s| s.stems());
            let at = |s: f64| (s * f64::from(l.rate)) as usize;
            st.is_some_and(|s| s.covers(at(from), at(to).min(l.frames)))
        };
        let (sa, sb) = self.flow_stem_spans(&p, live);
        if p.stems && !(made(l, [p.out_at, sa[1] - 1.0]) && made(o, [p.in_at, sb[1] - 1.0])) {
            let was = crate::flow::compose::describe(&p);
            p = match (self.aura_of(live), self.aura_of(to)) {
                (Some(a), Some(b)) => crate::flow::eq_blend(&a, &b, &p),
                _ => crate::flow::unstemmed(&p),
            };
            let now = crate::flow::compose::describe(&p);
            crate::log::note(&format!("flow: stems not made in time for {was}; {now} over {:.0} bars instead", p.bars));
        }
        let song = |l: &Loaded| format!("{}\u{1f}{}", l.entry.artist, l.entry.title);
        crate::flow::journal::planned(&p, &song(l), &song(o), 0);
        // Bars of each song's own meter, as the plan counts them.
        let bar = |l: &Loaded, m: f64| l.grid.map_or(0.5 * f64::from(l.rate), |g| g.beat_frames(l.rate)) * m;
        let (ab, ob) = (bar(l, p.meter[0]), bar(o, p.meter[1]));
        let mut start = p.in_at * f64::from(o.rate);
        // As many of the next song's own bars in as the first song has played of its own since its window began.
        let (bar_index, bar_time) = (crate::flow::bar_index, crate::flow::bar_time);
        let (ld, od) = (&self.decks[live].downs, &self.decks[to].downs);
        let (lr, or) = (f64::from(l.rate), f64::from(o.rate));
        let now = self.telemetry.decks[live].position / lr;
        // The window is counted in B's bars: it must end before A does, whatever tempo either grid guessed.
        // To A's very end, as the plan counts it: held a second short, a 4-bar mix with 9.1 s of A left was cut to
        // 3 bars ("A has 8.1 s left").
        let left = (l.frames as f64 / lr - now).max(0.0);
        // B's bar in A's seconds at the speeds the window plays them: matched to A's tempo, B's bar is A's.
        let b_bar = crate::flow::window_bar(ob / or, p.rate);
        let fits = (left / b_bar.max(1e-3) + Self::WINDOW_SLACK).floor().max(1.0);
        if p.bars > fits {
            crate::log::note(&format!("flow: window cut from {:.0} to {fits:.0} bars, A has {left:.1} s left", p.bars));
            p.bars = fits;
            p.swap = p.swap.min(fits);
        }
        let mut into = (bar_index(ld, now, ab / lr) - bar_index(ld, p.out_at, ab / lr)).max(0.0);
        // Begun bars late (a plan that came back late, or a seek): the window starts on A's bar now and B
        // still from its own point, never as many bars into B as A ran on past the plan.
        if into >= 1.0 {
            crate::log::note(&format!(
                "flow: mix begun {into:.1} bars past A's point {:.0} s; it starts on A's bar now, B from its point",
                p.out_at
            ));
            p.out_at = bar_time(ld, bar_index(ld, now, ab / lr).floor(), ab / lr);
            into = (bar_index(ld, now, ab / lr) - bar_index(ld, p.out_at, ab / lr)).clamp(0.0, 1.0);
        }
        // Tempo-matched (within the beat-match gap), B's bar in A's seconds is A's: B comes in as many of its bars
        // in as A is past its bar line, phase-locked from A's sample now. Further apart, no beats overlap in phase:
        // B's first heard downbeat starts on A's bar line, whichever of its own bars that leaves it in.
        let matched = (b_bar / (ab / lr).max(1e-3) - 1.0).abs() < crate::flow::timing::MATCHED;
        let heard = o.sounding.0 as f64 / or;
        // The bars are counted on the heard downbeats, the phase on the beat grids the engine and the ear keep:
        // the downbeats a tracker heard lay up to 170 ms off them, and B landed as far off A's beat.
        use crate::flow::timing::{beat_frac, on_beat};
        let grid = |d: usize, r: f64| self.decks[d].beat().map_or((0.0, 0.0), |(g, b)| (g.first_beat / r, b / r));
        let (ga, gb) = (grid(live, lr), grid(to, or));
        // Matched, B is as far into its beat as A is into its own (at matched tempos the same time); apart, on it.
        let f = if matched { beat_frac(now, ga) * gb.1 } else { 0.0 };
        let place = |t: f64| ((on_beat(t - f, gb) + f).max(0.0) * or).min(o.frames as f64);
        let (mut at, lead) = if matched {
            (place(bar_time(od, bar_index(od, p.in_at, ob / or) + into, ob / or)), now)
        } else {
            let first = crate::flow::timing::heard_downbeat(
                p.in_at,
                heard,
                |t| bar_index(od, t, ob / or),
                |i| bar_time(od, i, ob / or),
            );
            let line = crate::flow::timing::bar_line(bar_index(ld, now, ab / lr), |i| bar_time(ld, i, ab / lr));
            // The two grids agree only where B is first heard (a cut's drop, B's rise under an echo): B's bar there
            // lands on A's bar that many bars on. B's bars are counted in A's seconds at the window's rates (counted
            // on B's own seconds it landed 100 to 210 ms off A's beat).
            let k = crate::flow::heard_from(&p);
            // Where B is heard, k of its bars on as the engine's lanes count them, through its heard bars.
            let nom = ob / or;
            let heard_at = |s: f64| bar_time(od, bar_index(od, s, nom) + k, nom);
            let b0 = on_beat(first, gb);
            let ahead = crate::flow::window_bar(heard_at(b0) - b0, p.rate);
            let a_from = bar_index(ld, line, ab / lr);
            let land = |extra: f64| on_beat(bar_time(ld, a_from + k + extra, ab / lr), ga);
            let mut extra = 0.0;
            // Never begun further back than a start on the line just passed may be.
            while land(extra) - ahead < now - crate::flow::timing::LINE_LATE * ab / lr && extra < 4.0 {
                extra += 1.0;
            }
            let (b_start, lead) = crate::flow::timing::apart_start(first, heard_at, gb, p.rate, ga.1, land(extra));
            if k > 0.0 {
                crate::log::note(&format!(
                    "flow: tempos apart, B first heard {k:.2} bars in: it lands on A's bar at {:.2} s, B starts {ahead:.2} s before",
                    land(extra)
                ));
            }
            // A's moves count from the window's start, kept on A's line (B started that much further in);
            // B's lanes count from where B starts: from its planned entry they ran a bar or two ahead of B and
            // of A's echo, a hole or bump under the tail.
            let early = (lead - line) / crate::flow::window_bar(1.0, p.rate).max(1e-3);
            // That start on B's whole beat, B started as much after A's line: B is heard where it was, its lanes on beat.
            let moved = b_start + early >= 0.0;
            let (b_start, lead) = if moved {
                crate::flow::timing::early_start(b_start, early, line, gb, p.rate)
            } else {
                (b_start, lead)
            };
            // B's section or 16-bar line within 2 of its bars starts B on A's line: B's first bar is on both.
            let lines = o.structure.as_ref().filter(|s| s.bar > 0.0).map_or_else(Vec::new, |s| {
                let n = (o.frames as f64 / or / s.bar / 16.0).ceil() as usize;
                let mut v: Vec<f64> = s.sections.iter().map(|x| s.seconds(x.from)).collect();
                v.extend((0..=n).map(|i| s.seconds(16 * i)));
                v
            });
            let snap = moved.then(|| crate::flow::timing::b_line(b_start, &lines, 2.0 * ob / or)).flatten();
            let (b_start, lead) = snap.map_or((b_start, lead), |s| (s, line));
            p.out_at = if moved { line } else { lead };
            p.in_at = b_start.max(0.0);
            start = if moved { (b_start * or).min(o.frames as f64) } else { place(b_start) };
            into = 0.0;
            (start, lead)
        };
        // Downbeats left from the song before would land past this one's end: its own entry point then.
        if at + p.bars * ob > o.frames as f64 {
            crate::log::note(&format!(
                "flow: B's entry {:.0} s is past its end, B enters at {:.0} s",
                at / or,
                p.in_at
            ));
            at = place(p.in_at).min(o.frames as f64 * 0.5);
            if !matched {
                start = at;
            }
        }
        crate::log::note(&format!(
            "flow: mix started, deck {live} -> {to}: {} over {:.0} bars, B from {:.0} s",
            crate::flow::compose::describe(&p),
            p.bars,
            at / or
        ));
        // B held until A's line is no takeover: the engine's first word of it is counted from then.
        let held = std::time::Duration::from_secs_f64((lead - now).clamp(0.0, 10.0));
        self.flow_begun = Some(crate::clock::now() + held);
        self.flow_entered[to] = (self.decks[to].load_number, at / or);
        // At the window's tempo from its first sample, then started by the engine on A's sample, not this tick's.
        self.send(Command::KeyLock(to, true));
        self.send(Command::Rate(to, self.own_rate(to) + crate::flow::moves(&p, 0.0).rate[1]));
        self.send(Command::StartWith(to, live, lead * lr, at));
        self.telemetry.decks[to].position = at;
        self.flow_progress_from(to);
        self.flow_start_at = Some(crate::flow::timing::Start { to, from: live, lead, at: at / or });
        self.flow = Some(crate::flow::Run {
            plan: p,
            from: live,
            to,
            start,
            bar: ob,
            at: into,
            sent: None,
            fired: false,
            lanes: 0,
            fx_slots: [None; 1 + crate::flow::compose::MAX_EXTRA],
            layers_fired: 0,
            layers_let_go: 0,
            undo: crate::flow::fx::Undo::default(),
        });
        self.flow_last = Some(p.kind);
        if let Some((u, seed)) = p.pad {
            self.flow_pads(live, u, seed);
        }
        self.flow_sample_pick(live, to, &p);
        crate::flow::begun(p.id);
        self.flow_plan = None;
        p.bars * ob
    }

    /// Plays Flow's pad part `u` (made again from the song on deck `d` and `seed`) on the studio's last pads,
    /// their samples loaded from the bundled pack; it stops on the bar line when the mix ends.
    fn flow_pads(&mut self, d: usize, u: crate::flow::pads::Use, seed: u64) {
        use djsugar_engine::pad_seq::{FIRST_SLOT, PADS, PadCommand, writes};
        let Some(a) = self.aura_of(d) else { return };
        let form = self.decks[d].loaded.as_ref().and_then(|l| l.entry.path()).and_then(|p| self.structure_of(p));
        let chroma: Vec<[f32; 12]> =
            form.map(|f| f.chroma.iter().map(|c| c.map(|v| f32::from(v) / 255.0)).collect()).unwrap_or_default();
        let song = crate::flow::pads::Song {
            bpm: a.bpm,
            first: a.first,
            key: a.key,
            chroma: &chroma,
            low: &[],
            mid: &[],
            high: &[],
        };
        let parts = crate::flow::pads::candidates(&song, seed, crate::flow::PAD_WILD);
        let Some(c) = parts.into_iter().find(|c| c.kind == u) else { return };
        let (cmds, loads) = crate::flow::pads::commands(&c, PADS.saturating_sub(c.lanes.len()));
        for (pad, sample) in loads {
            if let Some(path) = self.on_disk(&Source::Sample(sample))
                && let Some(ctl) = &mut self.control
            {
                ctl.hold_sample(FIRST_SLOT + pad, sample, path);
            }
        }
        let mut puts = Vec::new();
        for cmd in cmds.iter().chain([&PadCommand::Start]) {
            writes(cmd, |g, i, v| puts.push((g.to_owned(), i.to_owned(), v)));
        }
        for (g, i, v) in puts {
            self.ctl_set(&g, &i, v);
        }
        self.flow_pads_on = true;
        crate::log::note(&format!("flow: pad part {u:?} on {} pads", c.lanes.len()));
    }

    /// Deck `d`'s song as a sampler source: its tags, form and sound.
    fn capture_source(
        &self,
        d: usize,
    ) -> Option<(crate::flow::capture::Song, crate::flow::structure::Structure, Arc<djsugar_engine::Audio>)> {
        let l = self.decks[d].loaded.as_ref()?;
        let audio = self.control.as_ref()?.deck_audio(d)?;
        let song = crate::flow::capture::Song {
            key: entry_key(&l.entry),
            title: l.entry.title.to_string(),
            bpm: l.grid?.bpm,
            tonic: l.key,
        };
        Some((song, l.structure.clone()?, audio))
    }

    /// Cuts deck `d`'s samples off the screen's thread: Flow's own picks, or the DJ's `spec`.
    fn flow_capture(&self, d: usize, spec: Option<crate::flow::capture::Spec>) -> bool {
        let Some((song, st, audio)) = self.capture_source(d) else { return false };
        let words = self.flow_lyrics[d].as_ref().map(|(_, ix)| ix.clone());
        let spawned = std::thread::Builder::new().name("flow capture".into()).spawn(move || {
            djsugar_engine::background::lower_priority();
            let specs = spec.map(|s| vec![s]);
            if let Some(made) = crate::flow::capture::capture_audio(&song, &st, &audio, words.as_ref(), specs) {
                crate::log::note(&format!("flow capture: {} samples from {:?}", made.len(), song.title));
            }
        });
        spawned.is_ok()
    }

    /// The deck menu's capture: `bars` from the bar playing on deck `d`, of `stem`, kept and put on the sampler.
    fn capture_now(&mut self, d: usize, bars: f64, stem: crate::flow::capture::Stem) {
        let Some(l) = self.decks[d].loaded.as_ref() else { return };
        let Some(st) = l.structure.as_ref() else {
            self.toast = Some(("Capture needs the song's beat grid".into(), crate::clock::now()));
            return;
        };
        let secs = self.telemetry.decks[d].position / f64::from(l.rate.max(1));
        let spec = crate::flow::capture::manual(st, secs, bars, stem);
        let at = crate::flow::capture::id_of(&entry_key(&l.entry), &spec);
        if self.flow_capture(d, Some(spec)) {
            let msg = format!("Capturing {bars} bars of the {} to the sampler bank ({at})", stem.name());
            self.toast = Some((msg, crate::clock::now()));
        }
    }

    /// Flow's pick of a captured sample to layer over the mix from deck `live` to `to`, its cuts made meanwhile.
    fn flow_sample_pick(&mut self, live: usize, to: usize, p: &crate::flow::Plan) {
        use crate::flow::capture;
        use crate::flow::compose::Move;
        let (window, seed) = (p.bars, u64::from(p.id));
        if to != live {
            for d in [live, to] {
                self.flow_capture(d, None);
            }
        }
        // Only a program with a sample layer plays one, of that use where one fits, on its deck and bars.
        let want = p.layers.iter().flatten().find_map(|l| match l.mv {
            Move::Sample { at, bars, how } => Some((if l.side == 0 { live } else { to }, at, bars, how)),
            _ => None,
        });
        let Some((on, at, bars, how)) = want else { return };
        let (Some(l), Some(o)) = (&self.decks[live].loaded, &self.decks[to].loaded) else { return };
        let (song, next) = (entry_key(&l.entry), entry_key(&o.entry));
        capture::played(&song);
        let bend = 1.0 + f64::from(self.decks[live].rate) * self.settings.rate_range();
        let bpm = l.grid.map_or(0.0, |g| g.bpm * bend);
        let deck = capture::Deck { song: &song, bpm, key: l.key };
        let picked = capture::pick(&deck, Some(&next), window, how, seed);
        self.flow_sample = picked.map(|(c, file)| {
            let mut y = capture::layer(&c, file, on);
            (y.start, y.len) = (at, bars);
            (y, false)
        });
        if let Some((y, _)) = &self.flow_sample {
            let (how, deck, start, len) = (y.how, y.deck, y.start, y.len);
            crate::log::note(&format!("flow: sample layer {how:?} {} over deck {deck}, bar {start} for {len}", y.name));
            // Its take is stretched to the deck's tempo and key off the screen's thread; it arms once written.
            if capture::needs_stretch(y) {
                let y = y.clone();
                let _ = std::thread::Builder::new().name("flow stretch".into()).spawn(move || {
                    djsugar_engine::background::lower_priority();
                    capture::render(&y);
                });
            }
        }
    }

    /// Arms Flow's sample layer once its take is written: a free slot holds it, and lanes on the mix's own bar
    /// grid start and stop it on its bars, to the frame; it is let go if its bar passed first.
    fn flow_sample_step(&mut self, run: &mut crate::flow::Run, bar: f64) {
        use djsugar_engine::automation::{Points, Shape, send_lane};
        let looped = run.plan.loop_move.filter(|l| l.sample && !run.undo.sample_loop);
        // The sample loop's layer could not be had by the loop's start: the loop plays on the deck instead.
        let fall_back = |s: &mut Self, run: &mut crate::flow::Run| {
            if let Some(l) = looped.filter(|l| bar >= l.at - 0.25) {
                let plan =
                    crate::flow::Plan { loop_move: Some(crate::flow::fx::LoopMove { sample: false, ..l }), ..run.plan };
                let bare = crate::flow::Plan { fx: None, station: None, pattern: None, ..plan };
                s.flow_fx_move(run, &bare, run.from, usize::MAX, bar);
                run.undo.sample_loop = true;
            }
        };
        let Some((mut y, false)) = self.flow_sample.clone() else {
            if self.flow_sample.is_none() {
                fall_back(self, run);
            }
            return;
        };
        // Loaded ahead so it plays through the loop that uses it.
        if let Some(l) = looped {
            let end = (y.start + y.len).max(l.at + l.beats / 4.0);
            y.start = y.start.min(l.at);
            y.len = end - y.start;
        }
        if crate::flow::capture::needs_stretch(&y) {
            if bar > y.start + y.len {
                self.flow_sample = None;
            }
            fall_back(self, run);
            return;
        }
        // Late (its take still being written, or no slot free): it starts on the next bar line, and ends as planned.
        if bar > y.start - 0.25 {
            let next = (bar + 0.25).floor() + 1.0;
            if next >= y.start + y.len {
                self.flow_sample = None;
                fall_back(self, run);
                return;
            }
            y.len -= next - y.start;
            y.start = next;
        }
        let Some(slot) = self.control.as_ref().and_then(|c| c.free_slot()) else {
            fall_back(self, run);
            return;
        };
        y.slot = Some(slot);
        if let Some(c) = &mut self.control {
            c.hold_sample(slot, &y.name, y.file.clone());
        }
        let g = djsugar_engine::sampler::sampler_group(slot);
        for (item, v) in &y.params {
            self.ctl_set(&g, item, *v);
        }
        let (clock, _) = self.flow_origin(run, 0.0);
        let per = run.plan.meter[0];
        let (on, off) = (y.start * per, (y.start + y.len) * per);
        let pulse = |at: f64| {
            let mut p = Points::new();
            p.push(at - 0.5, 0.0, Shape::Step);
            p.push(at, 1.0, Shape::Hold);
            p.push(at + 0.25, 0.0, Shape::Hold);
            p
        };
        let sent =
            send_lane(&g, "cue_gotoandplay", clock, pulse(on)) && send_lane(&g, "cue_gotoandstop", clock, pulse(off));
        if sent {
            run.undo.sample_loop |= looped.is_some();
            self.flow_sample_loop(run, slot, &y);
            self.flow_sample = Some((y, true));
        }
    }

    /// The plan's loop move on the captured sample's slot, while that plays: a loop set at its start, sized by
    /// the `loop_length` lane down to a buzz, let go at its end.
    fn flow_sample_loop(&mut self, run: &crate::flow::Run, slot: usize, y: &crate::flow::capture::Layer) {
        use djsugar_engine::automation::{Points, Shape, send_lane};
        let Some(l) = run.plan.loop_move.filter(|l| l.sample) else { return };
        let g = djsugar_engine::sampler::sampler_group(slot);
        let (clock, _) = self.flow_origin(run, 0.0);
        let per = run.plan.meter[0];
        let start = (l.at * 4.0).max(y.start * 4.0);
        let end = (l.at * 4.0 + l.beats).min((y.start + y.len) * 4.0);
        if end <= start {
            return;
        }
        let bpm = self.ctl(&djsugar_engine::deck_group(run.from), "bpm").max(1.0);
        self.ctl_set(&g, "beatloop_size", l.from.clamp(djsugar_engine::SHORTEST_LOOP_BEATS, 512.0));
        let press = |at: f64| {
            let mut p = Points::new();
            p.push(at * per / 4.0, 1.0, Shape::Hold);
            p.push((at + 0.25) * per / 4.0, 0.0, Shape::Hold);
            p
        };
        let mut sizes = Points::new();
        for (x, v, s) in l.lane(bpm).into_iter().filter(|p| p.0 >= start && p.0 <= end) {
            sizes.push(x * per / 4.0, v, s);
        }
        sizes.push((end + 1.0 / 16.0) * per / 4.0, 0.0, Shape::Hold);
        send_lane(&g, "beatloop_activate", clock, press(start));
        send_lane(&g, "loop_length", clock, sizes);
        send_lane(&g, "loop_remove", clock, press(end));
        crate::log::note(&format!("flow: loop of the sample {} to {} beats", y.name, l.least()));
    }

    /// The mix ended (`good` when it played through): the layer stops and its pick is judged.
    fn flow_sample_off(&mut self, good: bool) {
        let Some((y, on)) = self.flow_sample.take() else { return };
        if let (true, Some(slot)) = (on, y.slot) {
            let g = djsugar_engine::sampler::sampler_group(slot);
            djsugar_engine::automation::clear_lane(Some((&g, "cue_gotoandplay")));
            djsugar_engine::automation::clear_lane(Some((&g, "cue_gotoandstop")));
            for item in ["beatloop_activate", "loop_length", "loop_remove"] {
                djsugar_engine::automation::clear_lane(Some((&g, item)));
            }
            self.ctl_set(&g, "loop_length", 0.0);
            self.ctl_set(&g, "loop_remove", 1.0);
            self.ctl_set(&g, "loop_remove", 0.0);
            self.ctl_set(&g, "cue_gotoandstop", 1.0);
            self.ctl_set(&g, "cue_gotoandstop", 0.0);
            crate::flow::capture::outcome(&y, good);
        }
    }

    /// Stops Flow's pad part, if one plays, on the next bar line.
    fn flow_pads_off(&mut self) {
        if std::mem::take(&mut self.flow_pads_on) {
            djsugar_engine::pad_seq::writes(&djsugar_engine::pad_seq::PadCommand::Stop { now: false }, |g, i, v| {
                if let Some(c) = &self.control {
                    c.put(g, i, v);
                }
            });
        }
    }

    /// Has the video of the song coming in on deck `d` fade with the mixer's `share` of it while `on`.
    fn video_follow(&mut self, d: usize, share: f32, on: bool) {
        let key = self.decks[d].loaded.as_ref().and_then(|l| match &l.entry.source {
            Source::File(p) => Some(p.to_string_lossy().into_owned()),
            Source::Sample(_) => None,
        });
        if let Some(v) = self.videos.as_mut() {
            v.follow(key.as_deref().filter(|_| on).map(|k| (k, share)));
        }
    }

    /// What deck `d` lacks of being fully ready to be mixed in, logged when a mix goes ahead without it.
    fn flow_readiness(&self, d: usize) {
        let Some(l) = self.decks[d].loaded.as_ref() else { return };
        let missing = self.readiness(l, self.telemetry.decks[d].stems > 0, &entry_key(&l.entry)).missing();
        if !missing.is_empty() {
            crate::log::note(&format!("flow: mixing into {:?} without {}", l.entry.title, missing.join(", ")));
        }
    }

    /// The Flow status line under the player's chip: the next song, its technique and when; None with no plan.
    pub fn flow_status(&self, short: bool) -> Option<String> {
        let name = |d: usize| self.decks[d].loaded.as_ref().map(|l| l.entry.title.to_string());
        if let Some(run) = &self.flow {
            let technique = crate::flow::compose::label(&run.plan);
            return Some(crate::flow::feedback::status(&name(run.to)?, &technique, 0.0, short));
        }
        if let Some(run) = &self.flow_remix {
            let layers = crate::flow::compose::label(&run.plan);
            let layers = layers.split_once(" + ").map_or(layers.as_str(), |(_, l)| l);
            return Some(if short {
                format!("remix: {layers}")
            } else {
                format!("remixing {} - {layers}", name(run.from)?)
            });
        }
        let live = self.listen_live()?;
        let (_, _, p) = self.flow_plan.as_ref()?;
        let rate = f64::from(self.decks[live].loaded.as_ref()?.rate.max(1));
        let left = p.out_at - self.telemetry.decks[live].position / rate;
        Some(crate::flow::feedback::status(&name(1 - live)?, &crate::flow::compose::label(p), left.max(0.5), short))
    }

    /// A thumb on Flow's last transition, held to `level` 1 to 3: Flow is told that strongly, the button
    /// answers as big, and a like held to the full is love.
    fn flow_thumb(&mut self, up: bool, level: u8) {
        let n = f32::from(level.clamp(1, 3));
        crate::flow::feedback::flow_feedback(if up { n } else { -n });
        // The thumb is on the song mixed in as well: Flow's picks follow it.
        if let Some(l) = self.listen_live().and_then(|d| self.decks[d].loaded.as_ref()) {
            let (song, artist) = (crate::related::song_key(&l.entry.title), crate::related::sound(&l.entry.artist));
            let r = if up { 1.0 } else { -1.0 };
            crate::flow::taste::with(true, |t| t.song(&song, &artist, r, crate::flow::taste::now()));
        }
        let seed =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
        let calm = self.settings.on(crate::settings::Opt::Calm);
        self.listen.cheer.start(up, up && level >= 3, calm, seed, level);
    }

    /// Whether a Flow transition has happened to be given a thumb.
    pub fn flow_rated(&self) -> bool {
        self.flow_last.is_some()
    }

    /// A deck's own tempo and the EQ its knobs ask for.
    fn own_rate(&self, d: usize) -> f64 {
        f64::from(self.decks[d].rate) * self.settings.rate_range()
    }

    fn own_eq(&self, d: usize) -> [f32; 3] {
        // The knobs run high to low, the engine's bands low to high: read straight, a glide home swapped them.
        [0, 1, 2].map(|b| knob_gain(self.decks[d].knobs[2 - b]))
    }

    /// One of the deck's beats in the output's frames, for the echo.
    fn out_beat(&self, d: usize) -> f64 {
        let Some(l) = &self.decks[d].loaded else { return 0.0 };
        let beat = l.grid.map_or(0.5 * f64::from(l.rate), |g| g.beat_frames(l.rate));
        beat / (1.0 + self.own_rate(d)) * f64::from(self.out_rate) / f64::from(l.rate)
    }

    /// Sends the window's continuous moves (fader, EQ, stems, filter) as engine lanes from `bar` to the window's
    /// end, played sample by sample; returns the [`crate::flow::laned`] bits taken, 0 where lanes cannot run.
    fn flow_lanes(&self, run: &crate::flow::Run, bar: f64) -> u8 {
        use crate::flow::fx::{Key, traded};
        use crate::flow::laned;
        use djsugar_engine::automation::{MAX_POINTS, Points, Shape};
        type Mover<'a> = &'a dyn Fn(&crate::flow::Moves) -> f64;
        if self.control.is_none() || bar >= run.plan.bars {
            return 0;
        }
        let (from, to, plan) = (run.from, run.to, run.plan);
        // A's and B's bars in their own seconds: the window runs B's, so A's lanes are stretched to them.
        let own_bar = |d: usize, m: f64| {
            self.decks[d].loaded.as_ref().map_or(0.0, |l| {
                l.grid.map_or(0.5 * f64::from(l.rate), |g| g.beat_frames(l.rate)) * m / f64::from(l.rate.max(1))
            })
        };
        let bars = (own_bar(from, plan.meter[0]), own_bar(to, plan.meter[1]));
        // Each move on the beats of the deck it acts on, counted on its own grid from where its window starts.
        // A pattern trading on the control plays its steps there, `heard` for this deck's turn, else `quiet`.
        let send_traded = |d: usize, group: &str, item: &str, trade: Option<(Key, f64, f64)>, f: Mover| {
            let base = |x: f64| f(&crate::flow::moves(&plan, x));
            let meter = plan.meter[usize::from(d != from)];
            let per_bar = crate::flow::lane_beats(&plan, d == from, bars.0, bars.1);
            let mut points = Points::new();
            for (x, v) in crate::flow::lane(base, bar, plan.bars, MAX_POINTS) {
                points.push(x * per_bar, v, Shape::Linear);
            }
            if let Some(mut q) = trade.and_then(|(k, heard, quiet)| traded(&plan, k, heard, quiet)) {
                q.start *= meter / 4.0;
                points = points.with_pulse(q);
            }
            send_lane(group, item, window_clock(&plan, from, d), points)
        };
        let send = |d: usize, group: &str, item: &str, f: Mover| send_traded(d, group, item, None, f);
        let mut bits = 0;
        let dir = if from == 0 { 1.0 } else { -1.0 };
        let fade = |m: &crate::flow::Moves| f64::from(-dir + 2.0 * dir * m.fade);
        if send_traded(to, "[Master]", "crossfader", Some((Key::Fade, f64::from(-dir), f64::from(dir))), &fade) {
            bits |= laned::FADE;
        }
        let mut eq = true;
        for (i, d) in [from, to].into_iter().enumerate() {
            let own = self.own_eq(d);
            for (k, g) in own.into_iter().enumerate() {
                let item = format!("parameter{}", k + 1);
                let trade = Some((Key::Eq(i, k as u8), f64::from(g), 0.0));
                eq &= send_traded(d, &djsugar_engine::eq_group(d), &item, trade, &|m| f64::from(g * m.eq[i][k]));
            }
        }
        if eq {
            bits |= laned::EQ;
        }
        let mut stems = true;
        for (i, d) in [from, to].into_iter().enumerate() {
            if self.telemetry.decks[d].stems > 0 {
                for k in 0..4 {
                    let own = self.own_stem(d, k);
                    let trade = Some((Key::Stem(i, k as u8), f64::from(own), 0.0));
                    let stem = |m: &crate::flow::Moves| f64::from(m.stems[i][k] * own);
                    stems &= send_traded(d, &djsugar_engine::stem_group(d, k), "volume", trade, &stem);
                }
            }
        }
        if stems {
            bits |= laned::STEMS;
        }
        let own = self.decks[from].knobs[3] * 2.0 - 1.0;
        let filter = |m: &crate::flow::Moves| f64::from(if m.filter > 0.0 { m.filter } else { own }) * 0.5 + 0.5;
        if send(from, &djsugar_engine::quick_effect_group(from), "super1", &filter) {
            bits |= laned::FILTER;
        }
        // Each roll size its own pad held on the beats it plays; the next pressed a hair before the last lets go.
        let (clock, origin) = self.flow_origin(run, bar);
        let steps = crate::flow::roll_steps(&plan, bar, origin);
        let group = djsugar_engine::deck_group(from);
        let mut rolls = !steps.is_empty();
        for (i, &(size, a, b)) in steps.iter().enumerate() {
            let mut points = Points::new();
            let off = if i + 1 < steps.len() { 1.0 / 64.0 } else { 0.0 };
            points.push(a, 1.0, Shape::Hold);
            points.push(b + off, 0.0, Shape::Hold);
            rolls &= send_lane(&group, &roll_pad(size), clock, points);
        }
        if rolls {
            bits |= laned::ROLL;
        }
        // Tempo bends and the key move ramp on the beat inside the window, timed by the engine.
        let range = self.settings.rate_range().max(0.01);
        let rate = |i: usize, d: usize| {
            let own = self.own_rate(d);
            move |m: &crate::flow::Moves| ((own + m.rate[i]) / range).clamp(-1.0, 1.0)
        };
        let semitones = f64::from(self.decks[to].semitones);
        let key = |m: &crate::flow::Moves| semitones + f64::from(m.shift);
        if send(from, &djsugar_engine::deck_group(from), "rate", &rate(0, from))
            && send(to, &djsugar_engine::deck_group(to), "rate", &rate(1, to))
            && send(to, &djsugar_engine::deck_group(to), "pitch", &key)
        {
            bits |= laned::TEMPO;
        }
        bits
    }

    /// Bars into `run`'s window at the next song's position `pos`, through that song's heard bars.
    fn flow_bar(&self, run: &crate::flow::Run, pos: f64) -> f64 {
        let d = &self.decks[run.to];
        run.bars_at(pos, &d.downs, d.loaded.as_ref().map_or(0.0, |l| f64::from(l.rate)))
    }

    /// The clock the first song's lanes count on, its own grid from its window's start, and the beat `bar` is on.
    fn flow_origin(&self, run: &crate::flow::Run, bar: f64) -> (djsugar_engine::automation::LaneClock, f64) {
        (window_clock(&run.plan, run.from, run.from), bar * run.plan.meter[0])
    }

    /// The echo as lanes on the first song's beats from `bar`: its send, and its feedback rising for a throw or
    /// towards a freeze; past the window the send falls, the feedback lets the tail die, and only then it is off.
    fn flow_echo_lanes(&self, run: &crate::flow::Run, bar: f64) -> bool {
        use crate::flow::EchoFx;
        use djsugar_engine::automation::{MAX_POINTS, Points, Shape};
        let (plan, slot) = (run.plan, echo_slot(run.from));
        let (clock, origin) = self.flow_origin(run, bar);
        let fx = plan.curve.echo_fx;
        let span = (plan.bars - bar).max(0.0) * plan.meter[0];
        let freeze = plan.kind == crate::flow::Kind::EchoOut;
        let (mut send, mut feedback) = (Points::new(), Points::new());
        let sends = crate::flow::lane(|x| f64::from(crate::flow::moves(&plan, x).echo), bar, plan.bars, MAX_POINTS - 2);
        let peak = sends.iter().map(|p| p.1).fold(1e-3, f64::max);
        let [lo, hi] = fx.throw.map(f64::from);
        for (x, v) in sends {
            let at = (x - bar) * plan.meter[0];
            send.push(origin + at, v, Shape::Linear);
            let fb =
                if freeze { hi + (f64::from(fx.freeze) - hi) * at / span.max(1.0) } else { lo + (hi - lo) * v / peak };
            feedback.push(origin + at, fb.clamp(0.0, f64::from(EchoFx::MOST)), Shape::Linear);
        }
        let fall = origin + span + fx.fall.max(0.0);
        send.push(fall, 0.0, Shape::Linear);
        feedback.push(fall + fx.ease.max(0.0), f64::from(fx.release.clamp(0.0, EchoFx::MOST)), Shape::Linear);
        let mut on = Points::new();
        on.push(origin, 1.0, Shape::Step);
        on.push(fall + fx.tail(), 0.0, Shape::Hold);
        let sent = send_lane(&slot, "parameter4", clock, send);
        sent && send_lane(&slot, "parameter2", clock, feedback) && send_lane(&slot, "enabled", clock, on)
    }

    /// The plan's effect, station scene and pattern as lanes on the decks' beats, set up the same tick. The
    /// effect goes into a free slot of its deck's pad unit, never one in use, and its own lane unloads it once
    /// its tail has rung out; the deck's gain makes room for it meanwhile.
    fn flow_fx(&mut self, run: &mut crate::flow::Run, bar: f64) {
        if self.control.is_none() {
            return;
        }
        let plan = run.plan;
        self.flow_fx_move(run, &plan, run.from, 0, bar);
        // Each layer plays as a plan of its one move, on its own deck, its effect in a slot of its own.
        for (k, l) in plan.layers.iter().enumerate() {
            let Some(l) = *l else { continue };
            let own = if l.side == 0 { run.from } else { run.to };
            if let Some(view) = crate::flow::compose::view(&plan, &l) {
                self.flow_fx_move(run, &view, own, k + 1, bar);
            }
        }
    }

    /// One plan's effect, scene and pattern; `own` is the deck its pattern plays on, `k` its effect's slot entry.
    fn flow_fx_move(&mut self, run: &mut crate::flow::Run, plan: &crate::flow::Plan, own: usize, k: usize, bar: f64) {
        use crate::flow::fx::{self, Target};
        use djsugar_engine::automation::{Points, Pulse, Shape};
        let (plan, from) = (*plan, run.from);
        // Moves count four beats a bar; the deck's own meter scales them onto its grid.
        let per = |d: usize| plan.meter[usize::from(d != from)] / 4.0;
        let pulsed = |group: &str, item: &str, d: usize, pts: &[(f64, f64, Shape)], pulse: Option<Pulse>| {
            let mut points = Points::new();
            for &(x, v, s) in pts.iter().filter(|p| p.0 >= bar * 4.0 - 1e-9) {
                points.push(x * per(d), v, s);
            }
            if let Some(mut q) = pulse {
                q.start *= per(d);
                points = points.with_pulse(q);
            }
            send_lane(group, item, window_clock(&plan, from, d), points)
        };
        let lane = |group: &str, item: &str, d: usize, pts: &[(f64, f64, Shape)]| pulsed(group, item, d, pts, None);
        let put = |s: &Self, g: &str, i: &str, v: f64| {
            if let Some(c) = &s.control {
                c.put(g, i, v);
            }
        };
        if let Some(m) = plan.fx.filter(|m| m.done() > bar * 4.0) {
            let d = if m.next { run.to } else { from };
            let unit = djsugar_engine::pad_fx_unit(d);
            let taken = run.fx_slots;
            let slots: Vec<(u8, bool)> = (0..djsugar_engine::EFFECTS_PER_UNIT)
                .map(|s| {
                    let g = djsugar_engine::effect_group(unit, s);
                    let ours = taken.contains(&Some((unit, s)));
                    (self.ctl(&g, "loaded_effect") as u8, ours || self.ctl(&g, "enabled") != 0.0)
                })
                .collect();
            if let Some(s) = fx::free_slot(&slots) {
                let (g, id) = (djsugar_engine::effect_group(unit, s), f64::from(fx::loaded(m.info())));
                put(self, &g, "loaded_effect", id);
                // Its slot plays at full level on the beat until Flow's own lanes move them.
                for (item, v) in [("level", 1.0), ("delay_beats", 0.0), ("delay_ms", 0.0)] {
                    put(self, &g, item, v);
                }
                for (k, p) in m.params.iter().enumerate().take(djsugar_engine::parameter_names(id).len()) {
                    put(self, &g, &format!("parameter{}", k + 1), f64::from(p.from));
                }
                let unit_group = djsugar_engine::effect_unit_group(unit);
                put(self, &unit_group, &format!("group_{}_enable", djsugar_engine::deck_group(d)), 1.0);
                put(self, &unit_group, "enabled", 1.0);
                let (start, done) = (m.at * 4.0, m.done());
                let mut ok = lane(&g, "loaded_effect", d, &[(start, id, Shape::Hold), (done, 0.0, Shape::Hold)]);
                for (k, (pts, pulse)) in fx::fx_lanes(&m) {
                    let item = k.map_or_else(|| "enabled".to_owned(), |k| format!("parameter{}", k + 1));
                    ok &= pulsed(&g, &item, d, &pts, pulse);
                }
                let trim = f64::from(fx::headroom(&m));
                if trim > 0.0 {
                    let deck = djsugar_engine::deck_group(d);
                    // The gain the deck is meant to have, not the control's now: read mid-glide or under an earlier
                    // trim, the lane handed that back for good and the set sank 8 to 10 dB over an hour.
                    let own = f64::from(knob_gain(self.decks[d].gain) * self.decks[d].auto_gain_to);
                    let low = own * (1.0 - trim);
                    let end = start + m.beats + fx::FALL;
                    let pts = [(start, own, Shape::Hold), (start + 1.0, low, Shape::SCurve), (end, low, Shape::Hold)];
                    lane(&deck, "pregain", d, &[pts[0], pts[1], pts[2], (done - 1.0, own, Shape::SCurve)]);
                    run.undo.gain[usize::from(d != from)].get_or_insert(own);
                }
                if ok && let Some(slot) = run.fx_slots.get_mut(k) {
                    *slot = Some((unit, s));
                }
                let i = m.info();
                crate::log::note(&format!("flow: {} on deck {} in slot {}, {}", i.name, d + 1, s + 1, i.meaning));
            }
        }
        if let Some(st) = plan.station.filter(|s| s.at * 4.0 + s.beats > bar * 4.0) {
            const G: &str = "[FxStation]";
            self.send(Command::Station(Set::Scene(st.scene)));
            let (start, end) = (st.at * 4.0, st.at * 4.0 + st.beats);
            lane(G, "scene_on", from, &[(start, 1.0, Shape::Hold), (end, 0.0, Shape::Hold)]);
            for (item, c) in [("scene_param1", st.x), ("scene_param2", st.y), ("scene_dial", st.dial)] {
                lane(G, item, from, &[(start, f64::from(c.from), Shape::Hold), (end, f64::from(c.to), c.shape)]);
            }
            if let Some(r) = st.release {
                let kind = match r {
                    Release::Brake => 0.0,
                    Release::Echo => 1.0,
                    Release::BackSpin => 2.0,
                };
                put(self, G, "release_type", kind);
                lane(G, "release", from, &[(end, 1.0, Shape::Hold), (end + 0.25, 0.0, Shape::Hold)]);
            }
        }
        // A loop of the captured sample plays on its sampler once that is armed; with none, on the deck.
        let on_deck = |l: &crate::flow::fx::LoopMove| !l.sample;
        if let Some(l) = plan.loop_move.filter(|l| l.at * 4.0 + l.beats > bar * 4.0 && on_deck(l)) {
            let d = if l.next { run.to } else { from };
            let g = djsugar_engine::deck_group(d);
            let (start, end) = (l.at * 4.0, l.at * 4.0 + l.beats);
            let bpm = self.ctl(&g, "bpm").max(1.0);
            // Unstretched, so a loop of milliseconds sounds as a clean tone; key lock comes back after.
            let side = usize::from(d != from);
            let keylock = *run.undo.looped[side].get_or_insert(self.ctl(&g, "keylock"));
            put(self, &g, "beatloop_size", l.from.clamp(djsugar_engine::SHORTEST_LOOP_BEATS, 512.0));
            put(self, &g, "loop_follow", f64::from(u8::from(l.follow)));
            lane(&g, "keylock", d, &[(start, 0.0, Shape::Hold), (end, keylock, Shape::Hold)]);
            lane(&g, "beatlooproll_activate", d, &[(start, 1.0, Shape::Hold), (end, 0.0, Shape::Hold)]);
            let mut sizes = l.lane(bpm);
            sizes.push((end + 1.0 / 16.0, 0.0, Shape::Hold));
            lane(&g, "loop_length", d, &sizes);
            if l.release == fx::LoopEnd::Brake {
                lane(&g, "brake", d, &[(end, djsugar_engine::ramp::brake_factor(1.0), Shape::Hold)]);
            }
            if let Some(k) = l.stem.filter(|_| !plan.stems && self.telemetry.decks[d].stems > 0) {
                for other in (0..4).filter(|&o| o != usize::from(k)) {
                    let pts = [(start, 0.0, Shape::Hold), (end, f64::from(self.own_stem(d, other)), Shape::Hold)];
                    lane(&djsugar_engine::stem_group(d, other), "volume", d, &pts);
                }
            }
            let kind = fx::LoopKind::of(l.least(), bpm);
            crate::log::note(&format!("flow: loop {} to {} beats ({kind:?}) on deck {}", l.from, l.least(), d + 1));
        }
        let Some(q) = plan.pattern else { return };
        let start = q.at * 4.0;
        let deck = djsugar_engine::deck_group(own);
        match q.target {
            Target::Pad(stab) => {
                use djsugar_engine::sampler::sampler_group;
                let n = match stab {
                    // Flow's own copy of a built-in sound on a free slot, never the pad that may have been replaced.
                    fx::Stab::Builtin(k) => {
                        let layer = self.flow_sample.as_ref().and_then(|(y, _)| y.slot);
                        let n = self.control.as_ref().and_then(|c| c.free_slot()).filter(|&n| Some(n) != layer);
                        match (n, &mut self.control) {
                            (Some(n), Some(ctl)) => {
                                ctl.hold_builtin(n, usize::from(k));
                                Some(n)
                            }
                            _ => None,
                        }
                    }
                    // A pack sound goes on a free sampler slot, never one of the DJ's pads nor the sample layer's.
                    fx::Stab::Pack(sample) => {
                        let layer = self.flow_sample.as_ref().and_then(|(y, _)| y.slot);
                        let n = self.control.as_ref().and_then(|c| c.free_slot()).filter(|&n| Some(n) != layer);
                        let path = n.and_then(|_| self.on_disk(&Source::Sample(sample)));
                        match (n, path, &mut self.control) {
                            (Some(n), Some(path), Some(ctl)) => {
                                ctl.hold_sample(n, &format!("flow:{sample}"), path);
                                Some(n)
                            }
                            _ => None,
                        }
                    }
                };
                if let Some(n) = n {
                    let g = sampler_group(n);
                    // Stabs land on the mix: under it, so they never push it over.
                    let own =
                        run.undo.samplers.iter().flatten().find(|s| s.0 == n).map_or(self.ctl(&g, "volume"), |s| s.1);
                    let end = start + q.rhythm.beats();
                    lane(&g, "volume", run.to, &[(start, own * 0.7, Shape::Hold), (end + 1.0, own, Shape::SCurve)]);
                    pulsed(&g, "cue_gotoandplay", run.to, &[], Some(q.rhythm.pulse(start, 1.0, 0.0, false)));
                    if let Some(free) = run.undo.samplers.iter_mut().find(|s| s.is_none_or(|s| s.0 == n)) {
                        *free = Some((n, own));
                    }
                    crate::log::note(&format!("flow: {} stabs on sampler {}", stab.name(), n + 1));
                }
            }
            Target::Cue => {
                let cues: Vec<usize> = (1..=djsugar_engine::NUM_HOTCUES)
                    .filter(|n| self.ctl(&deck, &format!("hotcue_{n}_status")) > 0.0)
                    .take(2)
                    .collect();
                if let [a, b] = cues[..] {
                    // The two cues take turns on the played steps.
                    for (k, n) in [a, b].into_iter().enumerate() {
                        let q = Pulse { every: 2, phase: k as u8, ..q.rhythm.pulse(start, 1.0, 0.0, false) };
                        pulsed(&deck, &format!("hotcue_{n}_activate"), own, &[], Some(q));
                    }
                }
            }
            Target::Loop { ladder } => {
                let size = 2f64.powi(((q.rhythm.div * 0.5).log2().round() as i32).clamp(-4, 0));
                let mut sizes: Vec<(f64, crate::flow::fx::LanePoints)> = Vec::new();
                for (size, a, b) in fx::ladder(&q.rhythm, if ladder { 1.0 } else { size }, ladder) {
                    let pts = [(start + a, 1.0, Shape::Hold), (start + b, 0.0, Shape::Hold)];
                    match sizes.iter_mut().find(|s| s.0 == size) {
                        Some(s) => s.1.extend(pts),
                        None => sizes.push((size, pts.to_vec())),
                    }
                }
                for (size, pts) in sizes {
                    lane(&deck, &roll_pad(size), own, &pts);
                }
            }
            Target::Eq(_) | Target::Stem(_) | Target::Fader => {}
        }
    }

    /// The program's layered one-shots, each on its own deck once its bar comes.
    fn flow_layer_acts(&mut self, run: &mut crate::flow::Run, bar: f64) {
        use crate::flow::compose::Move;
        let layers = run.plan.layers;
        for (k, l) in layers.iter().enumerate() {
            let Some(l) = *l else { continue };
            let d = if l.side == 0 { run.from } else { run.to };
            let bit = 1 << k;
            if let Move::Live { at, bars, hand } = l.mv
                && hand.held()
                && run.layers_fired & bit != 0
                && run.layers_let_go & bit == 0
                && bar >= at + bars
            {
                run.layers_let_go |= bit;
                self.flow_hand(d, hand, false);
            }
            let at = match l.mv {
                Move::Act(at, _) | Move::Pad { at, .. } | Move::Live { at, .. } => at,
                _ => continue,
            };
            if run.layers_fired & bit != 0 || bar < at {
                continue;
            }
            run.layers_fired |= bit;
            match l.mv {
                Move::Act(_, crate::flow::Act::Brake(s)) => self.send(Command::Brake(d, s)),
                Move::Act(_, crate::flow::Act::Spin(s)) => self.send(Command::Spin(d, s)),
                Move::Act(_, crate::flow::Act::Scratch(s)) => self.flow_scratch(d, s),
                Move::Pad { part, seed, .. } => self.flow_pads(d, part, seed),
                Move::Live { hand, .. } => self.flow_hand(d, hand, true),
                _ => {}
            }
        }
    }

    /// Lets go of every live hand of the run still held, the deck back as the DJ left it.
    fn flow_hands_off(&mut self, run: &crate::flow::Run) {
        use crate::flow::compose::Move;
        for (k, l) in run.plan.layers.iter().enumerate() {
            if let Some(crate::flow::compose::Layer { side, mv: Move::Live { hand, .. }, .. }) = *l
                && hand.held()
                && run.layers_fired & !run.layers_let_go & (1 << k) != 0
            {
                self.flow_hand(if side == 0 { run.from } else { run.to }, hand, false);
            }
        }
    }

    /// A live hand on deck `d` put down (`on`) or let go: what it holds goes back to the deck's own on letting go.
    fn flow_hand(&mut self, d: usize, hand: crate::flow::compose::Hand, on: bool) {
        use crate::flow::compose::Hand;
        let stems = |m: [bool; 4]| m.into_iter().enumerate().map(move |(k, off)| Command::Stem(d, k, !off));
        let muted = self.decks[d].muted;
        let cmds: Vec<Command> = match hand {
            Hand::Kill(b) => {
                let mut kills = self.decks[d].kills;
                kills[usize::from(b)] |= on;
                vec![Command::Kill(d, kills)]
            }
            Hand::Mute(s) => stems(std::array::from_fn(|k| muted[k] || (on && k == usize::from(s)))).collect(),
            Hand::Solo(s) => stems(std::array::from_fn(|k| muted[k] || (on && k != usize::from(s)))).collect(),
            Hand::StemFx(s) => vec![Command::StemFx(d, usize::from(s), on)],
            Hand::Roll(b) => vec![Command::LoopRoll(d, on.then_some(f64::from(b)))],
            Hand::Censor => {
                vec![Command::Slip(d, on || self.decks[d].slip), Command::Reverse(d, on || self.decks[d].reverse)]
            }
            Hand::SlipJump(b) if on => vec![Command::Slip(d, true), Command::BeatJump(d, f64::from(b))],
            Hand::SlipJump(_) => vec![Command::Slip(d, self.decks[d].slip)],
            Hand::Nudge(f) => vec![Command::Nudge(d, if on { f64::from(f) } else { 0.0 })],
            Hand::Edit(e) => vec![Command::LoopEdit(d, e)],
            Hand::Jump(b) => vec![Command::BeatJump(d, f64::from(b))],
            Hand::Cue(n) => vec![Command::HotCue(d, usize::from(n), false)],
        };
        for c in cmds {
            self.send(c);
        }
    }

    /// The DJ took over: Flow's effect, scene and pattern lanes stop and its effect goes, tail and all.
    fn flow_fx_off(&self, run: &crate::flow::Run) {
        let put = |g: &str, i: &str, v: f64| {
            if let Some(c) = &self.control {
                c.put(g, i, v);
            }
        };
        for &(unit, s) in run.fx_slots.iter().flatten() {
            let g = djsugar_engine::effect_group(unit, s);
            for k in 1..=crate::flow::fx::PARAMS {
                clear_lane(Some((&g, &format!("parameter{k}"))));
            }
            clear_lane(Some((&g, "enabled")));
            clear_lane(Some((&g, "loaded_effect")));
            put(&g, "enabled", 0.0);
            put(&g, "loaded_effect", 0.0);
            // Strength, volume and delay Flow may have laned go back to rest with the slot.
            for (item, v) in [("meta", 0.0), ("level", 1.0), ("delay_beats", 0.0), ("delay_ms", 0.0)] {
                clear_lane(Some((&g, item)));
                put(&g, item, v);
            }
        }
        let stop = |g: &str, i: &str, v: f64| {
            clear_lane(Some((g, i)));
            put(g, i, v);
        };
        // The layers' rolls and cue juggles on either deck stop with them, each pad let go: a lane cleared while
        // its roll was held left the song in a quarter-beat roll for good.
        if run.plan.layers.iter().any(Option::is_some) {
            for d in [run.from, run.to] {
                let deck = djsugar_engine::deck_group(d);
                for n in 0..=4 {
                    stop(&deck, &roll_pad(2f64.powi(-n)), 0.0);
                }
                for n in 1..=djsugar_engine::NUM_HOTCUES {
                    clear_lane(Some((&deck, &format!("hotcue_{n}_activate"))));
                }
            }
        }
        // And the rest it took, handed back at once: gains, samplers, the plan's own rolls and cues, loops.
        let u = run.undo;
        for (d, side) in [(run.from, 0), (run.to, 1)] {
            let deck = djsugar_engine::deck_group(d);
            if u.gain[side].is_some() {
                // Handed back as the deck's own now, its song's auto gain with the listener's knob.
                stop(&deck, "pregain", f64::from(knob_gain(self.decks[d].gain) * self.decks[d].auto_gain_to));
            }
            if let Some(keylock) = u.looped[side] {
                for item in ["loop_length", "beatlooproll_activate", "brake"] {
                    stop(&deck, item, 0.0);
                }
                stop(&deck, "keylock", keylock);
                for k in 0..4 {
                    clear_lane(Some((&djsugar_engine::stem_group(d, k), "volume")));
                }
            }
            if run.plan.pattern.is_some() {
                for n in 0..=4 {
                    stop(&deck, &roll_pad(2f64.powi(-n)), 0.0);
                }
                for n in 1..=djsugar_engine::NUM_HOTCUES {
                    clear_lane(Some((&deck, &format!("hotcue_{n}_activate"))));
                }
            }
        }
        for &(n, own) in u.samplers.iter().flatten() {
            let g = djsugar_engine::sampler::sampler_group(n);
            stop(&g, "cue_gotoandplay", 0.0);
            stop(&g, "volume", own);
            stop(&g, "drive", 0.0);
        }
        let scenes = run.plan.layers.iter().flatten().any(|l| matches!(l.mv, crate::flow::compose::Move::Station(_)));
        if run.plan.station.is_some() || scenes {
            for item in ["scene_on", "scene_param1", "scene_param2", "scene_dial", "release"] {
                clear_lane(Some(("[FxStation]", item)));
            }
            put("[FxStation]", "scene_on", 0.0);
        }
    }

    /// Rides the song playing alone: clean but for an accent into a phrase the analysis starts, planned in the bar
    /// before its window and sent as it comes due; a mix, remix, hand, second deck or Flow off ends it.
    fn flow_ride_step(&mut self, performing: bool) {
        use crate::flow::ride::{self, Target};
        use djsugar_engine::phrases::PhraseKind;
        let decks = self.telemetry.decks.len().min(self.decks.len());
        let playing: Vec<usize> = (0..decks).filter(|&d| self.telemetry.decks[d].playing).collect();
        let alone = if let [d] = playing[..] { Some(d) } else { None };
        let touched = self.flow_touch.is_some_and(|t| crate::clock::elapsed(t).as_secs_f64() < 0.5);
        let free = !performing
            && self.flow_on()
            && self.settings.on(crate::settings::Opt::FlowRide)
            && self.flow.is_none()
            && self.flow_remix.is_none()
            && self.control.is_some();
        if let Some(r) = &self.flow_ride {
            let same = alone == Some(r.deck) && self.decks[r.deck].load_number == r.load;
            if !free || touched || !same {
                self.flow_ride_off(!touched);
            }
        }
        let (true, false, Some(d)) = (free, touched, alone) else { return };
        let Some(l) = &self.decks[d].loaded else { return };
        let Some(grid) = l.grid else { return };
        let rate = f64::from(l.rate.max(1));
        let beat = grid.beat_frames(l.rate) / rate;
        if beat <= 0.0 {
            return;
        }
        let (bpm, nominal) = (60.0 / beat, beat * 4.0);
        let stems = self.telemetry.decks[d].stems > 0;
        let secs = self.telemetry.decks[d].position / rate;
        let index = crate::flow::bar_index(&self.decks[d].downs, secs, nominal);
        if self.flow_ride.is_none() {
            let found = Target::all().filter_map(|t| t.key(d).map(|(g, i)| (t, self.ctl(&g, &i)))).collect();
            let prior = ride::Prior::load();
            crate::log::note(&format!("flow: ride on deck {} ({})", d + 1, prior.source));
            self.flow_ride = Some(ride::Ride::new(d, self.decks[d].load_number, found, prior));
        }
        let mix_at = self.flow_plan.as_ref().map(|(.., p)| p.out_at);
        let side = if self.ctl("[Master]", "crossfader") > 0.0 { 1.0 } else { -1.0 };
        // Each bar earns its share of the solo rate; the window from the next bar is planned in the bar before it
        // when the song's next phrase starts where it ends, and none that would run into the mix.
        let first = index.floor() as i64 + 1;
        let bars = f64::from(ride::WINDOW_BARS);
        let at = crate::flow::bar_time(&self.decks[d].downs, first as f64, nominal);
        let load = self.decks[d].load_number;
        let end = at + bars * nominal;
        let aura = self.aura_of(d);
        let next = aura.as_ref().and_then(|a| a.phrases.iter().find(|p| (p.start - end).abs() < a.bar * 0.25));
        let phrase_end = next.is_some();
        let hit = next.is_some_and(|p| matches!(p.kind, PhraseKind::Drop | PhraseKind::Chorus));
        let words = self.flow_lyrics.get(d).and_then(|x| x.as_ref()).filter(|x| x.0 == load);
        let span = |t0: f64, t1: f64| ((t0 - at) / beat, (t1 - at) / beat);
        // Timed words, else the bars the analysis hears singing in; neither: unknown, and the ride waits.
        let downs = &self.decks[d].downs;
        let sung: Option<Vec<(f64, f64)>> = match (words, &aura) {
            (Some((_, i)), _) => Some(i.lines.iter().map(|l| span(l.t0, l.t1)).collect::<Vec<_>>()),
            (None, Some(a)) if !a.bars.is_empty() => Some(
                (0..a.bars.len())
                    .filter(|&k| a.bars[k].vocal >= 0.3)
                    .map(|k| {
                        let t = |k: usize| crate::flow::bar_time(downs, k as f64, nominal);
                        span(t(k), t(k + 1))
                    })
                    .collect(),
            ),
            _ => None,
        }
        .map(|v| v.into_iter().filter(|x| x.1 > 0.0 && x.0 < bars * 4.0).collect());
        let Some(r) = self.flow_ride.as_mut() else { return };
        if first >= r.next {
            r.next = first + 1;
            r.owed += r.prior.moves_per_min * 4.0 / bpm;
            if phrase_end && mix_at.is_none_or(|m| at + (bars + 1.0) * nominal < m) {
                let found = r.found.clone();
                let w = ride::Window {
                    bars: ride::WINDOW_BARS,
                    beats_per_bar: 4.0,
                    bpm,
                    stems,
                    found,
                    side,
                    phrase_end,
                    hit,
                    sung,
                    owed: r.owed,
                };
                let seed = r.load.rotate_left(29) ^ (first as u64).wrapping_mul(0x9e37_79b9) ^ 0x51de;
                let lanes = ride::plan(&w, &r.prior, seed);
                if let Some(l) = lanes.first() {
                    let moves: u32 = lanes.iter().map(|l| l.moves).sum();
                    crate::log::note(&format!(
                        "flow: ride move at bar {}: {} ({}), {moves} changes, {:.1} a minute solo",
                        first + 1 + (l.from / 4.0) as i64,
                        l.kind.name(),
                        l.kind.reason(),
                        r.prior.moves_per_min
                    ));
                    r.owed = 0.0;
                    r.next = first + i64::from(ride::WINDOW_BARS);
                }
                r.waiting.extend(lanes.into_iter().map(|l| (at, l)));
            }
        }
        let due = r.due(secs, beat, 0.25);
        for (at, lane) in due {
            self.flow_ride_send(d, at, lane);
        }
    }

    /// Sends one ride lane on deck `d`'s beats from the downbeat at `at` seconds of its track.
    fn flow_ride_send(&mut self, d: usize, at: f64, lane: crate::flow::ride::Lane) {
        use crate::flow::ride::Target;
        use djsugar_engine::automation::{LaneClock, Points, Shape};
        let clock = LaneClock::DeckFrom(d, at, 4.0);
        if lane.target == Target::Scratch {
            let n = djsugar_engine::scratch::techniques::NAMES.len().max(1);
            let tech = ((lane.from as usize).wrapping_mul(7) + self.decks[d].load_number as usize) % n;
            let s = crate::flow::Scratch { tech: tech as u8, from: crate::flow::ScratchFrom::Here, beats: 1.0 };
            self.flow_scratch(d, s);
            return;
        }
        if let Some((g, i)) = lane.target.key(d) {
            send_lane(&g, &i, clock, lane.points);
            return;
        }
        // A send: its effect into a free slot of the deck's pad unit for the lane and its tail, then out.
        let Some(name) = lane.target.effect() else { return };
        let Some(info) = crate::flow::fx::TABLE.iter().find(|i| i.name == name) else { return };
        let unit = djsugar_engine::pad_fx_unit(d);
        let slots: Vec<(u8, bool)> = (0..djsugar_engine::EFFECTS_PER_UNIT)
            .map(|s| {
                let g = djsugar_engine::effect_group(unit, s);
                (self.ctl(&g, "loaded_effect") as u8, self.ctl(&g, "enabled") != 0.0)
            })
            .collect();
        let (Some(s), Some(c), Some(wet)) = (crate::flow::fx::free_slot(&slots), self.control.as_ref(), info.wet)
        else {
            return;
        };
        let id = f64::from(crate::flow::fx::loaded(info));
        if id == 0.0 {
            return;
        }
        let g = djsugar_engine::effect_group(unit, s);
        c.put(&g, "loaded_effect", id);
        c.put(&g, &format!("parameter{}", wet + 1), 0.0);
        let unit_group = djsugar_engine::effect_unit_group(unit);
        c.put(&unit_group, &format!("group_{}_enable", djsugar_engine::deck_group(d)), 1.0);
        c.put(&unit_group, "enabled", 1.0);
        let done = lane.to + info.tail.min(8.0);
        let (mut on, mut loaded) = (Points::new(), Points::new());
        on.push(lane.from, 1.0, Shape::Step);
        on.push(done, 0.0, Shape::Hold);
        loaded.push(lane.from, id, Shape::Step);
        loaded.push(done + 0.25, 0.0, Shape::Hold);
        send_lane(&g, &format!("parameter{}", wet + 1), clock, lane.points);
        send_lane(&g, "enabled", clock, on);
        send_lane(&g, "loaded_effect", clock, loaded);
        if let Some(r) = self.flow_ride.as_mut() {
            r.slots.push((unit, s));
        }
    }

    /// Ends the ride: its lanes stopped, its effects out, and with `restore` each control put back as found.
    fn flow_ride_off(&mut self, restore: bool) {
        let Some(r) = self.flow_ride.take() else { return };
        crate::log::note(&format!(
            "flow: ride on deck {} ends: {} lanes, {} moves, at most {} at once",
            r.deck + 1,
            r.lanes,
            r.moves,
            r.most
        ));
        for &(t, v) in &r.found {
            let Some((g, i)) = t.key(r.deck) else { continue };
            clear_lane(Some((&g, &i)));
            if let Some(c) = self.control.as_ref().filter(|_| restore) {
                c.put(&g, &i, v);
            }
        }
        for &(unit, s) in &r.slots {
            let g = djsugar_engine::effect_group(unit, s);
            for item in ["enabled", "loaded_effect", "parameter4", "parameter1", "parameter2", "parameter3"] {
                clear_lane(Some((&g, item)));
            }
            if let Some(c) = &self.control {
                c.put(&g, "enabled", 0.0);
                c.put(&g, "loaded_effect", 0.0);
            }
        }
    }

    /// The loop let go on the phrase line, as a lane on the first song's beats sent with the loop's setting.
    fn flow_loop_lane(&self, run: &crate::flow::Run, bar: f64) -> bool {
        use djsugar_engine::automation::{Points, Shape};
        let (clock, origin) = self.flow_origin(run, bar);
        let Some(exit) = crate::flow::loop_exit(&run.plan, bar, origin) else { return false };
        let mut points = Points::new();
        points.push(exit, 0.0, Shape::Hold);
        send_lane(&djsugar_engine::deck_group(run.from), "loop_enabled", clock, points)
    }

    /// Plays a planned scratch on deck `d`; one on a sung word has the voice alone for its length.
    fn flow_scratch(&mut self, d: usize, s: crate::flow::Scratch) {
        self.flow_scratch_at(d, s, None);
    }

    /// A step of deck `d`'s `item` to `value` on beat `beat` of the plan's window clock, timed by the engine.
    fn flow_step_at(&mut self, run: &crate::flow::Run, d: usize, item: &str, value: f64, beat: f64) -> bool {
        use djsugar_engine::automation::{Points, Shape};
        if self.control.is_none() {
            return false;
        }
        let mut p = Points::new();
        p.push(beat, value, Shape::Step);
        send_lane(&djsugar_engine::deck_group(d), item, window_clock(&run.plan, run.from, d), p)
    }

    /// A Flow scratch, started at once on the next beat or, with `at`, on that beat of the deck's grid
    /// (second, beats a bar, beat) to the frame.
    fn flow_scratch_at(&mut self, d: usize, s: crate::flow::Scratch, at: Option<(f64, f64, f64)>) {
        use djsugar_engine::automation::{LaneClock, Points, Shape};
        use djsugar_engine::scratch::{Source, techniques};
        let Some(&name) = techniques::NAMES.get(usize::from(s.tech)) else { return };
        let Some(g) = techniques::by_name(name, 0.5, 0.5, 2, 2) else { return };
        let (g, word) = match s.from {
            crate::flow::ScratchFrom::Here => (g, false),
            crate::flow::ScratchFrom::HotCue(n) => (g.on(Source::HotCue(usize::from(n))), false),
            crate::flow::ScratchFrom::Word(start, end) => (g.on(Source::Word { start, end }), true),
        };
        // The gesture waits for the next beat: the other stems step out then and back after it.
        let beats = f64::from(g.beats()) + 1.0;
        if word && self.telemetry.decks[d].stems > 0 {
            for k in 0..3 {
                let mut p = Points::new();
                p.push(1.0, 0.0, Shape::Step);
                p.push(beats, f64::from(self.own_stem(d, k)), Shape::Step);
                send_lane(&djsugar_engine::stem_group(d, k), "volume", LaneClock::DeckNow(d), p);
            }
        }
        crate::log::note(&format!("flow: a {name} scratch on deck {} ({:?})", d + 1, s.from));
        if let Some(c) = &self.control {
            let mut g = g;
            g.at = at;
            c.scratch_gesture(d, g);
        }
    }

    /// Hands back what a Flow mix touched; `all` also gives both songs their own key, and their own tempo, eased
    /// over a few seconds from any bend the mix left (a mix called off) so no song jumps in speed.
    fn flow_restore(&mut self, run: &crate::flow::Run, all: bool) {
        self.flow_hands_off(run);
        if run.lanes != 0 {
            for (group, item) in flow_lane_keys(run) {
                clear_lane(Some((&group, item)));
            }
        }
        let decks = if run.from == run.to { vec![run.from] } else { vec![run.from, run.to] };
        for d in decks {
            self.send(Command::Volume(d, self.decks[d].volume * self.decks[d].volume));
            if !self.flow_glide_home(d, None) {
                self.send(Command::Eq(d, self.own_eq(d)));
                if self.telemetry.decks[d].stems > 0 {
                    self.send_stem_levels(d);
                }
                self.send(Command::Filter(d, self.decks[d].knobs[3] * 2.0 - 1.0));
            }
        }
        let from = run.from;
        // A laned echo rings out and switches itself off; cutting it here would kill its tail.
        if self.decks[from].echo.is_none() && run.lanes & crate::flow::laned::ECHO == 0 {
            self.send(Command::Echo(from, 0.0, self.out_beat(from)));
        }
        if run.plan.looped.is_some() {
            self.send(Command::Loop(from, self.decks[from].loop_range));
        }
        if run.lanes & crate::flow::laned::ROLL != 0 {
            for (size, _, _) in crate::flow::roll_steps(&run.plan, 0.0, 0.0) {
                let mut up = djsugar_engine::automation::Points::new();
                up.push(0.0, 0.0, djsugar_engine::automation::Shape::Step);
                send_lane(
                    &djsugar_engine::deck_group(from),
                    &roll_pad(size),
                    djsugar_engine::automation::LaneClock::Now,
                    up,
                );
            }
        } else if run.sent.is_some_and(|m| m.roll > 0.0) {
            self.send(Command::LoopRoll(from, None));
        }
        let bends = run.sent.map_or([0.0; 2], |m| m.rate);
        let ease = |s: &mut Self, d: usize, bend: f64| {
            if bend.abs() > 1e-4 {
                // The ease runs as an engine lane; the step then only watches for the DJ's hand.
                let laned = s.flow_rate_lane(d, bend);
                s.flow_ease[d] = Some((if laned { 0.0 } else { bend }, s.own_rate(d), crate::clock::now()));
            } else {
                s.send(Command::Rate(d, s.own_rate(d)));
            }
        };
        ease(self, from, bends[0]);
        if all {
            let to = run.to;
            ease(self, to, bends[1]);
            if !self.flow_key_home(to) {
                self.send(Command::Key(to, f32::from(self.decks[to].semitones)));
            }
            if self.flow_ease[to].is_none() {
                self.send(Command::KeyLock(to, self.decks[to].key_lock));
            }
        }
    }

    /// Glides deck `d`'s filter, EQ and stem gains (from `stems_now` when known) to its own over about a beat (by
    /// time on an unsteady grid), as lanes; false where lanes cannot run, so the caller steps them home instead.
    fn flow_glide_home(&self, d: usize, stems_now: Option<[f64; 4]>) -> bool {
        use crate::flow::home::{self, Controls, Which};
        use djsugar_engine::automation::{LaneClock, Points, Shape};
        let Some(l) = self.decks[d].loaded.as_ref().filter(|_| self.control.is_some()) else { return false };
        let steady = self.aura_of(d).is_some_and(|a| crate::flow::perform::steady(&a));
        let bpm = l.grid.map_or(120.0, |g| g.bpm);
        let beats = home::beats(bpm, steady && l.grid.is_some());
        let stems = self.telemetry.decks[d].stems > 0;
        let read = |w: Which| {
            let (g, i) = home::target(d, w);
            self.ctl(&g, &i)
        };
        let now = Controls {
            filter: read(Which::Filter),
            eq: [0, 1, 2].map(|k| read(Which::Eq(k))),
            stems: stems_now.unwrap_or([0, 1, 2, 3].map(|k| if stems { read(Which::Stem(k)) } else { 1.0 })),
        };
        let own = Controls {
            filter: f64::from(self.decks[d].knobs[3]),
            eq: self.own_eq(d).map(f64::from),
            stems: [0, 1, 2, 3].map(|k| if stems { f64::from(self.own_stem(d, k)) } else { 1.0 }),
        };
        let clock = if l.grid.is_some() { LaneClock::DeckNow(d) } else { LaneClock::Now };
        home::glides(&now, &own).into_iter().all(|(w, from, to)| {
            let (g, i) = home::target(d, w);
            let mut p = Points::new();
            p.push(0.0, from, Shape::Linear);
            p.push(beats, to, Shape::SCurve);
            send_lane(&g, &i, clock, p)
        })
    }

    /// Glides deck `d`'s key shift (its `pitch` control, in semitones, which the engine plays continuously) back
    /// to the deck's own over the glide home's beat, as a lane; false where lanes cannot run (then a step).
    fn flow_key_home(&self, d: usize) -> bool {
        use djsugar_engine::automation::{LaneClock, Points, Shape};
        let Some(l) = self.decks[d].loaded.as_ref().filter(|_| self.control.is_some()) else { return false };
        let group = djsugar_engine::deck_group(d);
        let (now, own) = (self.ctl(&group, "pitch"), f64::from(self.decks[d].semitones));
        if (now - own).abs() < 1e-3 {
            return true;
        }
        let steady = self.aura_of(d).is_some_and(|a| crate::flow::perform::steady(&a));
        let beats = crate::flow::home::beats(l.grid.map_or(120.0, |g| g.bpm), steady && l.grid.is_some());
        let clock = if l.grid.is_some() { LaneClock::DeckNow(d) } else { LaneClock::Now };
        let mut p = Points::new();
        p.push(0.0, now, Shape::Linear);
        p.push(beats, own, Shape::SCurve);
        send_lane(&group, "pitch", clock, p)
    }

    /// Checks that a played-out moment's effect slots rang out and were let go: any left on or loaded is
    /// logged and cleared.
    fn flow_fx_check(&mut self, run: &crate::flow::Run, again: bool) {
        if self.control.is_none() {
            return;
        }
        let read: Vec<_> = run
            .fx_slots
            .iter()
            .flatten()
            .map(|&(unit, slot)| {
                let g = djsugar_engine::effect_group(unit, slot);
                ((unit, slot), self.ctl(&g, "enabled"), self.ctl(&g, "loaded_effect"))
            })
            .collect();
        let dirty = crate::flow::home::dirty(&read);
        // A cleared slot is read once more on the next tick; still on then, it is only logged.
        if again {
            for (unit, slot) in dirty {
                crate::log::note(&format!("flow: effect slot {unit}/{slot} would not clear"));
            }
            return;
        }
        if !dirty.is_empty() {
            self.flow_fx_due = Some((*run, crate::clock::now(), true));
        }
        let Some(c) = &self.control else { return };
        for (unit, slot) in dirty {
            crate::log::note(&format!("flow: effect slot {unit}/{slot} still on after its ring-out; cleared"));
            let g = djsugar_engine::effect_group(unit, slot);
            clear_lane(Some((&g, "enabled")));
            clear_lane(Some((&g, "loaded_effect")));
            c.put(&g, "enabled", 0.0);
            c.put(&g, "loaded_effect", 0.0);
        }
    }

    /// Sends deck `d`'s ease from its bend back to its own tempo as a rate lane; false where lanes cannot run.
    fn flow_rate_lane(&self, d: usize, bend: f64) -> bool {
        use djsugar_engine::automation::{LaneClock, Points, Shape};
        let (beat, range) = (self.out_beat(d), self.settings.rate_range().max(0.01));
        if self.control.is_none() || beat <= 0.0 {
            return false;
        }
        let beats = FLOW_EASE_SECS * f64::from(self.out_rate) / beat;
        let own = self.own_rate(d);
        let mut points = Points::new();
        points.push(0.0, ((own + bend) / range).clamp(-1.0, 1.0), Shape::Linear);
        points.push(beats, (own / range).clamp(-1.0, 1.0), Shape::SCurve);
        send_lane(&djsugar_engine::deck_group(d), "rate", LaneClock::DeckNow(d), points)
    }

    /// Eases a bend left by a mix called off back to the deck's own tempo; the DJ moving the tempo takes over.
    fn flow_ease_step(&mut self) {
        for d in 0..2 {
            let Some((bend, own, since)) = self.flow_ease[d] else { continue };
            let t = (crate::clock::elapsed(since).as_secs_f64() / FLOW_EASE_SECS).min(1.0);
            if (self.own_rate(d) - own).abs() > 1e-6 {
                self.flow_ease[d] = None;
                continue;
            }
            if bend != 0.0 {
                let left = 1.0 - t * t * (3.0 - 2.0 * t);
                self.send(Command::Rate(d, own + bend * left));
            }
            if t >= 1.0 {
                self.flow_ease[d] = None;
                self.send(Command::KeyLock(d, self.decks[d].key_lock));
            }
        }
    }

    /// Weighs the in-song moves that fit the phrase line `at` on deck `d` against doing nothing and starts the one
    /// drawn: None when none is, else the layer family to play as a remix moment (None inside when it started
    /// or waits on the critic here). A backward edit is the engine's own loop from its landing to `at`.
    fn flow_perform_start(
        &mut self,
        d: usize,
        a: &crate::flow::Aura,
        at: f64,
        base: &[f32; crate::flow::remix::NF],
        out_at: Option<f64>,
        seed: &mut u64,
    ) -> Option<Option<crate::flow::perform::Family>> {
        use crate::flow::perform::{self, Family};
        let l = self.decks[d].loaded.as_ref()?;
        if self.decks[d].loop_range.is_some() || self.flow_perform_wait.is_some() {
            return None;
        }
        // On an unsteady grid only moves that play by time: a filter ride, an echo or wash.
        let steady = perform::steady(a);
        // A few moves a song at most, one edit among them: accents and rides were tried every 10 to 20 s.
        let load = self.decks[d].load_number;
        if self.flow_moves[d].0 != load {
            self.flow_moves[d] = (load, 0);
        }
        if !perform::may_move(self.flow_moved.map_or(at, |t| crate::clock::elapsed(t).as_secs_f64().min(at))) {
            return None;
        }
        let edited = self.flow_edited == load;
        let next = self.decks[1 - d].loaded.as_ref();
        let fit = perform::lift_fit(l.key, next.and_then(|o| o.key));
        let downs = &self.decks[d].downs;
        let offered: Vec<_> = perform::FAMILIES
            .into_iter()
            .filter(|f| *f != Family::Tease || next.is_some())
            .filter(|f| {
                self.flow_perform_out[d].0 != self.decks[d].load_number || !self.flow_perform_out[d].1.contains(f)
            })
            .filter(|f| steady || !f.timed())
            .filter(|f| !f.to_drop() || perform::riser_bars(a, downs, at).is_some())
            .filter_map(|f| {
                let edit = if f.edits() && !edited { perform::edit(f, a, downs, at, out_at) } else { None };
                let key = if f == Family::Lift { fit } else { 0.0 };
                (edit.is_some() || perform::fits(f, a, at))
                    .then(|| (f, edit, perform::features(base, a, at, edit.map_or(0.0, |e| e.seam), 0.0, key)))
            })
            .collect();
        let drawn: Vec<_> = offered.iter().map(|o| (o.0, o.2)).collect();
        let f = perform::choose(&drawn, a.genre.as_deref(), seed)?;
        self.flow_moves[d].1 += 1;
        let &(_, edit, x) = offered.iter().find(|o| o.0 == f)?;
        let rate = f64::from(l.rate.max(1));
        let song = format!("{}\u{1f}{}", l.entry.artist, l.entry.title);
        let heard = l.entry.path().and_then(crate::flow::sound::of);
        let audio = l.sound.clone().filter(|_| f.stems());
        let bars = edit.map_or(0, |e| e.bars);
        crate::log::note(&format!("flow: perform {} at {at:.1}s, {bars:+} bars to the mix-out", f.name()));
        crate::flow::journal::perform(f.name(), &song, bars, &x, None);
        self.flow_moved = Some(crate::clock::now());
        if f.wants().is_some() {
            self.flow_perform_layer = Some((f, x));
            if !f.stems() {
                return Some(Some(f));
            }
        }
        let to_drop = perform::riser_bars(a, &self.decks[d].downs, at).filter(|_| f.to_drop());
        let held = to_drop.unwrap_or_else(|| perform::moment_bars(f, a, at));
        let ends = if f.edits() { at } else { at + held * a.bar };
        let secs = self.telemetry.decks[d].position / rate;
        let load = self.decks[d].load_number;
        let part = f.combo();
        // A combo is one idea: its layer program is made first, and without one no part of it plays.
        let combo = if part {
            let Some(p) = self.flow_remix_make(d, a, at, Some(f), *seed) else {
                self.flow_perform_unavailable(d, Some(f));
                return Some(None);
            };
            Some(p)
        } else {
            None
        };
        let run = perform::Run {
            deck: d,
            load,
            family: f,
            edit,
            at,
            ends,
            begun: false,
            last: secs,
            x,
            spun: None,
            part,
            combo,
        };
        // The critic hears the drawn edit's seam, or the stem mix a stem moment makes, on a worker of its own.
        let Some(h) = heard.filter(|_| edit.is_some() || audio.is_some()) else {
            self.flow_perform_begin(run);
            return Some(None);
        };
        let a = a.clone();
        let by = crate::clock::now() + std::time::Duration::from_secs_f64((at - secs).clamp(0.0, 30.0));
        let job = Box::new(move || match (edit, audio) {
            (Some(e), _) => crate::flow::critic::edit(&h.heard, &a, e.at, e.to),
            (None, Some(au)) => crate::flow::critic::stem_moment(&h.heard, &au, &a, at, held, f.kept(), combo.as_ref()),
            _ => None,
        });
        match perform::ask(by, job) {
            Some(said) => self.flow_perform_wait = Some(perform::Wait { run, said }),
            None => self.flow_perform_begin(run),
        }
        Some(None)
    }

    /// Ends any in-song move or remix moment before a mix takes the decks, its controls handed back first: called
    /// off a tick later, their hand-back undid the mix's first stems, filter and loop.
    fn flow_moments_off(&mut self) {
        if let Some(run) = self.flow_remix.take() {
            crate::log::note("flow: remix called off, a mix begins");
            crate::flow::remix::judge(false);
            if let Some((f, x)) = self.flow_perform_layer.take() {
                self.flow_perform_judge(run.from, f, 0, &x, false);
            }
            self.flow_sample_off(false);
            self.flow_fx_off(&run);
            self.flow_pads_off();
            self.flow_restore(&run, true);
        }
        if let Some((home, ..)) = self.flow_home.take() {
            self.flow_restore(&home, true);
        }
        if self.flow_perform_wait.take().is_some() {
            crate::flow::perform::forget();
            self.flow_perform_layer = None;
        }
        if let Some(run) = self.flow_perform.take() {
            use crate::flow::perform::Family;
            let d = run.deck;
            if run.edit.is_some_and(|e| e.bars > 0) && run.family != Family::Rewind {
                self.send(Command::Loop(d, self.decks[d].loop_range));
            }
            if run.spun.is_some() {
                self.send(Command::Play(d, true));
            }
            if run.begun && !self.flow_glide_home(d, None) {
                for i in 0..4 {
                    self.send(Command::StemLevel(d, i, 1.0));
                }
            }
            if !run.part {
                self.flow_perform_judge(d, run.family, run.edit.map_or(0, |e| e.bars), &run.x, false);
            }
        }
    }

    /// Starts a drawn move: a backward edit's loop is set, and the runner takes it from here.
    fn flow_perform_begin(&mut self, mut run: crate::flow::perform::Run) {
        let d = run.deck;
        let rate = self.decks[d].loaded.as_ref().map_or(1.0, |l| f64::from(l.rate.max(1)));
        // Counted from now: a move that waited on the critic would else read the wait as a seek and stop.
        run.last = self.telemetry.decks[d].position / rate;
        if let Some(e) = run.edit {
            self.flow_edited = run.load;
            // A longer song moves where the mix falls in time: the plan is made again for it.
            if e.bars > 0 && self.flow_plan.take().is_some() {
                crate::log::note("flow: perform edit lengthens the song; the mix is planned again");
            }
            let shift = crate::flow::perform::length_change(&e);
            crate::log::note(&format!(
                "flow: perform edit plays {shift:+.1}s more before the mix-out, which stays put"
            ));
        }
        if let Some(e) = run.edit.filter(|e| e.bars > 0 && run.family != crate::flow::perform::Family::Rewind) {
            self.send(Command::Loop(d, Some((e.to * rate, e.at * rate))));
        }
        self.flow_perform = Some(run);
        // A combo's layers start with its stem part, on the same phrase line.
        if let Some(p) = run.combo {
            self.flow_remix_play(d, run.at, Some(run.family), p);
        }
    }

    /// The critic's say on the move waiting for it: started when heard in time and not turned down, else let go
    /// unjudged once its phrase line comes. True while it waits.
    fn flow_perform_heard(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some(w) = self.flow_perform_wait.take() else { return false };
        let mut run = w.run;
        let d = run.deck;
        let rate = self.decks[d].loaded.as_ref().map_or(1.0, |l| f64::from(l.rate.max(1)));
        let secs = self.telemetry.decks[d].position / rate;
        let lead = if run.family == crate::flow::perform::Family::Rewind { 0.0 } else { 0.05 };
        let late = secs >= run.at - lead || self.decks[d].load_number != run.load || self.flow.is_some();
        let said = match w.said.try_recv() {
            Ok(said) => said,
            Err(TryRecvError::Disconnected) => None,
            Err(TryRecvError::Empty) if !late => {
                self.flow_perform_wait = Some(w);
                return true;
            }
            Err(TryRecvError::Empty) => {
                crate::log::note(&format!(
                    "flow: perform {} let go, the critic was not done by its bar",
                    run.family.name()
                ));
                crate::flow::perform::forget();
                self.flow_perform_layer = None;
                return false;
            }
        };
        if late {
            crate::flow::perform::forget();
            self.flow_perform_layer = None;
            return false;
        }
        if let Some(v) = said {
            run.x[crate::flow::perform::CRITIC] = v;
            crate::flow::perform::heard(&run.x);
            if v < -0.2 {
                crate::log::note(&format!("flow: perform {} turned down by the critic ({v:.2})", run.family.name()));
                crate::flow::perform::forget();
                self.flow_perform_layer = None;
                return false;
            }
        }
        self.flow_perform_begin(run);
        true
    }

    /// A layer move drawn but not playable (no program of its kind, no sample to tease with, a clashing lift):
    /// journaled as unavailable and forgotten, so it costs the move nothing.
    fn flow_perform_unavailable(&mut self, d: usize, want: Option<crate::flow::perform::Family>) {
        crate::flow::perform::forget();
        if let Some(f) = want.filter(|_| self.decks[d].loaded.is_some()) {
            let load = self.decks[d].load_number;
            // Drawn but never heard: it leaves the song its moves.
            if self.flow_moves[d].0 == load {
                self.flow_moves[d].1 = self.flow_moves[d].1.saturating_sub(1);
            }
            let out = &mut self.flow_perform_out[d];
            if out.0 != load {
                *out = (load, Vec::new());
            }
            if !out.1.contains(&f) {
                out.1.push(f);
            }
        }
        if let (Some(f), Some((_, x))) = (want, self.flow_perform_layer.take()) {
            crate::log::note(&format!("flow: perform {} unavailable", f.name()));
            let song = self.decks[d].loaded.as_ref().map(|l| format!("{}\u{1f}{}", l.entry.artist, l.entry.title));
            crate::flow::journal::unavailable(f.name(), &song.unwrap_or_default(), &x);
        }
    }

    /// Journals and judges the in-song move that ended, played out (`good`) or called off.
    fn flow_perform_judge(&self, d: usize, family: crate::flow::perform::Family, bars: i64, x: &[f32], good: bool) {
        let word = if good { "played" } else { "called off" };
        crate::log::note(&format!("flow: perform {} {word}", family.name()));
        let song = self.decks[d].loaded.as_ref().map(|l| format!("{}\u{1f}{}", l.entry.artist, l.entry.title));
        crate::flow::journal::perform(family.name(), &song.unwrap_or_default(), bars, x, Some(good));
        crate::flow::perform::judge(good);
    }

    /// Runs the in-song move under way a tick; the listener's hands or a seek, a pause, another song or a mix call
    /// it off. True while one runs, so no remix moment starts over it.
    fn flow_perform_step(&mut self) -> bool {
        use crate::flow::perform::{Family, SPIN};
        if self.flow_perform_heard() {
            return true;
        }
        let Some(mut run) = self.flow_perform else { return false };
        let d = run.deck;
        let rate = self.decks[d].loaded.as_ref().map_or(1.0, |l| f64::from(l.rate.max(1)));
        let secs = self.telemetry.decks[d].position / rate;
        let touched = self.flow_touch.is_some_and(|t| crate::clock::elapsed(t).as_secs_f64() < 0.5);
        let spinning = run.spun.is_some();
        let stopped = !self.telemetry.decks[d].playing && !spinning;
        let gone = self.decks[d].load_number != run.load || stopped;
        // A loop's own wrap lands on its start from its end; any other jump back or ahead is the listener's seek.
        let looped = run.edit.is_some_and(|e| e.bars > 0 && (run.last - e.at).abs() < 0.5 && (secs - e.to).abs() < 0.5);
        let sought = !spinning && !looped && (secs < run.last - 1.0 || secs > run.last + 2.0);
        let off = touched || gone || sought || self.flow.is_some();
        let mut done = false;
        match run.edit {
            Some(e) if run.family == Family::Rewind => match run.spun {
                None if secs >= e.at && !off => {
                    self.send(Command::Spin(d, SPIN));
                    run.spun = Some(crate::clock::now());
                }
                Some(t) if crate::clock::elapsed(t).as_secs_f32() >= SPIN + 0.05 => {
                    self.send(Command::Seek(d, e.to * rate));
                    self.send(Command::Play(d, true));
                    done = true;
                }
                _ => {}
            },
            Some(e) if e.bars > 0 => done = looped,
            Some(e) if secs >= e.at && !off => {
                self.send(Command::Seek(d, (e.to + secs - e.at) * rate));
                done = true;
            }
            Some(_) => {}
            None if secs >= run.ends => done = true,
            None if secs >= run.at && !run.begun => {
                for i in (0..4).filter(|i| !run.family.kept().contains(i)) {
                    self.send(Command::StemLevel(d, i, 0.0));
                }
                run.begun = true;
            }
            None => {}
        }
        if !(off || done) {
            run.last = secs;
            self.flow_perform = Some(run);
            return true;
        }
        if run.edit.is_some_and(|e| e.bars > 0) && run.family != Family::Rewind {
            self.send(Command::Loop(d, self.decks[d].loop_range));
        }
        if run.spun.is_some() && !done {
            self.send(Command::Play(d, true));
        }
        let left =
            [0, 1, 2, 3].map(|i| if run.family.kept().contains(&i) { f64::from(self.own_stem(d, i)) } else { 0.0 });
        if run.begun && !self.flow_glide_home(d, Some(left)) {
            self.send_stem_levels(d);
        }
        // A combo's stem part is judged with its layers, as one move.
        if !run.part {
            self.flow_perform_judge(d, run.family, run.edit.map_or(0, |e| e.bars), &run.x, done && !off);
        }
        self.flow_perform = None;
        self.flow_moved = Some(crate::clock::now());
        false
    }

    /// A remix moment: with no mix under way and one song playing alone, asks once a bar whether to play a short
    /// program over it (a learned chance, no schedule), runs it on the song's own grid and calls it off when the
    /// listener touches the decks, seeks, pauses or a mix begins.
    fn flow_remix_step(&mut self) {
        let soon = self.flow.is_none()
            && self.flow_plan.as_ref().is_some_and(|(.., p)| {
                (0..2).filter(|&d| self.telemetry.decks[d].playing).any(|d| {
                    let rate = self.decks[d].loaded.as_ref().map_or(1.0, |l| f64::from(l.rate.max(1)));
                    (0.0..60.0).contains(&(p.out_at - self.telemetry.decks[d].position / rate))
                })
            });
        djsugar_engine::background::set_mix_soon(soon);
        self.flow_home_step();
        let performing = self.flow_perform_step();
        self.flow_ride_step(performing);
        if let Some(mut run) = self.flow_remix {
            let d = run.from;
            let bar = self.flow_bar(&run, self.telemetry.decks[d].position);
            let touched = self.flow_touch.is_some_and(|t| crate::clock::elapsed(t).as_secs_f64() < 0.5);
            // It starts on the next downbeat, so up to a bar before its start is waiting, not a seek.
            let jumped = bar < -1.5 || (bar - run.at).abs() > 2.0;
            if self.flow.is_some() || !self.telemetry.decks[d].playing || touched || jumped {
                crate::log::note("flow: remix called off");
                crate::flow::remix::judge(false);
                if let Some((f, x)) = self.flow_perform_layer.take() {
                    self.flow_perform_judge(d, f, 0, &x, false);
                }
                self.flow_sample_off(false);
                self.flow_fx_off(&run);
                self.flow_pads_off();
                self.flow_restore(&run, true);
                self.flow_remix = None;
                return;
            }
            if bar >= run.plan.bars + 0.5 {
                crate::flow::remix::judge(true);
                if let Some((f, x)) = self.flow_perform_layer.take() {
                    self.flow_perform_judge(d, f, 0, &x, true);
                }
                self.flow_sample_off(true);
                self.flow_pads_off();
                self.flow_home_on_beat(run);
                self.flow_remix = None;
                self.flow_moved = Some(crate::clock::now());
                return;
            }
            if bar >= 0.0 && run.sent.is_none() {
                self.flow_fx(&mut run, bar);
                run.sent = Some(crate::flow::moves(&run.plan, bar));
            }
            if bar >= 0.0 {
                self.flow_layer_acts(&mut run, bar);
                self.flow_sample_step(&mut run, bar);
            }
            run.at = bar;
            self.flow_remix = Some(run);
            return;
        }
        if performing || !self.flow_on() || self.flow.is_some() || self.control.is_none() {
            return;
        }
        let playing: Vec<usize> = (0..2).filter(|&d| self.telemetry.decks[d].playing).collect();
        let [d] = playing[..] else { return };
        let Some(l) = &self.decks[d].loaded else { return };
        let rate = f64::from(l.rate.max(1));
        let Some(beat) = l.grid.map(|g| g.beat_frames(l.rate)) else { return };
        let downs = &self.decks[d].downs;
        let nominal = beat * 4.0 / rate;
        let secs = self.telemetry.decks[d].position / rate;
        let index = crate::flow::bar_index(downs, secs, nominal);
        let at = crate::flow::bar_time(downs, index.floor() + 1.0, nominal);
        if index.floor() as i64 == self.flow_remix_bar {
            return;
        }
        self.flow_remix_bar = index.floor() as i64;
        let Some(a) = self.aura_of(d) else { return };
        if !crate::flow::remix::phrase_line(&a, at) {
            return;
        }
        let ago = |t: Option<std::time::Instant>| t.map_or(600.0, |t| crate::clock::elapsed(t).as_secs_f64());
        let to_mix = self.flow_plan.as_ref().map(|(.., p)| p.out_at - secs);
        let room = crate::flow::audience::state()[0];
        let x = crate::flow::remix::features(&a, secs, room, ago(self.flow_moved), ago(self.flow_touch), to_mix);
        let mut seed = (self.flow_remix_bar as u64) ^ self.decks[d].load_number.rotate_left(17) ^ 0x7e1;
        // A tease wants a sample of the next song: its cuts are made ahead, once a load, off the screen's thread.
        let o = 1 - d;
        if let Some(l) = &self.decks[o].loaded
            && self.decks[o].load_number != self.flow_tease_asked
        {
            self.flow_tease_asked = self.decks[o].load_number;
            if !crate::flow::capture::has_song(&entry_key(&l.entry)) {
                self.flow_capture(o, None);
            }
        }
        let load = self.decks[d].load_number;
        if self.flow_moves[d].0 != load {
            self.flow_moves[d] = (load, 0);
        }
        let want = match self.flow_perform_start(d, &a, at, &x, to_mix.map(|t| t + secs), &mut seed) {
            Some(None) => return,
            Some(f) => f,
            // A free moment waits its gap too: unspaced, they came one after another.
            None if crate::flow::perform::may_move(ago(self.flow_moved).min(at))
                && crate::flow::remix::now(&x, crate::flow::remix::genre_odds(a.genre.as_deref()), &mut seed) =>
            {
                self.flow_moves[d].1 += 1;
                None
            }
            None => return,
        };
        self.flow_remix_launch(d, &a, at, want, seed);
    }

    /// Plays a remix moment from the downbeat `at` on deck `d`: free, or of an in-song move's family `want`
    /// (a combo's layers among them), its program composed now and run on the song's own grid.
    fn flow_remix_launch(
        &mut self,
        d: usize,
        a: &crate::flow::Aura,
        at: f64,
        want: Option<crate::flow::perform::Family>,
        seed: u64,
    ) {
        match self.flow_remix_make(d, a, at, want, seed) {
            Some(p) => self.flow_remix_play(d, at, want, p),
            None => {
                crate::flow::remix::judge(false);
                // A free moment that could not be made leaves the song its moves.
                if want.is_none() && self.flow_moves[d].0 == self.decks[d].load_number {
                    self.flow_moves[d].1 = self.flow_moves[d].1.saturating_sub(1);
                }
                self.flow_perform_unavailable(d, want);
            }
        }
    }

    /// The program of a remix moment from the downbeat `at` on deck `d`, of `want`'s layers if given; None when
    /// none can be made (or a lift would clash with the next song's key).
    fn flow_remix_make(
        &self,
        d: usize,
        a: &crate::flow::Aura,
        at: f64,
        want: Option<crate::flow::perform::Family>,
        seed: u64,
    ) -> Option<crate::flow::Plan> {
        use crate::flow::perform::{self, Family};
        let o = 1 - d;
        // The song's own lyric words and pad parts, for remix layers on them.
        let n = self.decks[d].load_number;
        let words = self.flow_lyrics[d].as_ref().filter(|(k, _)| *k == n).map(|(_, i)| i);
        let forms = self.decks[d].loaded.as_ref().and_then(|l| l.entry.path().and_then(|p| self.structure_of(p)));
        let chroma: Vec<[f32; 12]> = forms
            .as_ref()
            .map(|f| f.chroma.iter().map(|c| c.map(|v| f32::from(v) / 255.0)).collect())
            .unwrap_or_default();
        let pads = crate::flow::pads::Song {
            bpm: a.bpm,
            first: a.first,
            key: a.key,
            chroma: &chroma,
            low: &[],
            mid: &[],
            high: &[],
        };
        let known = crate::flow::Known { lyrics: [words, None], pads: Some(pads), ..Default::default() };
        let riser = want.filter(|f| f.to_drop()).and_then(|_| perform::riser_bars(a, &self.decks[d].downs, at));
        let held = want.filter(|f| *f == Family::BreakArc).map(|f| perform::moment_bars(f, a, at));
        let kind = want
            .and_then(Family::wants)
            .or_else(|| (!perform::steady(a)).then_some(perform::calm as fn(&crate::flow::compose::Layer) -> bool));
        let most = want.map(|f| f.most(a.genre.as_deref()));
        let made = crate::flow::remix_program(a, at, &known, seed, kind, riser.or(held), most);
        // A lift that would clash with the next song's key is not played.
        let next_key = self.decks[o].loaded.as_ref().and_then(|l| l.key);
        let clash = |p: &crate::flow::Plan| {
            p.layers.iter().flatten().any(|l| {
                matches!(l.mv, crate::flow::compose::Move::Bend { shift, .. }
                    if shift != 0 && perform::lift_key(a.key, next_key, shift) < 0.5)
            })
        };
        let mut p = made.filter(|p| want != Some(Family::Lift) || !clash(p))?;
        if riser.is_some() || held.is_some() {
            perform::end_on_drop(&mut p);
        }
        p.meter[1] = p.meter[0];
        Some(p)
    }

    /// Runs the remix moment `p` from the downbeat `at` on deck `d`.
    fn flow_remix_play(&mut self, d: usize, at: f64, want: Option<crate::flow::perform::Family>, p: crate::flow::Plan) {
        use crate::flow::perform::Family;
        if let Some((home, ..)) = self.flow_home.take() {
            self.flow_restore(&home, true);
        }
        let o = 1 - d;
        let Some(l) = &self.decks[d].loaded else { return };
        let rate = f64::from(l.rate.max(1));
        let Some(beat) = l.grid.map(|g| g.beat_frames(l.rate)) else { return };
        crate::log::note(&format!("flow: remix {}", crate::flow::compose::describe(&p)));
        let per_bar = beat * p.meter[0];
        let mut run = crate::flow::Run {
            plan: p,
            from: d,
            to: d,
            start: at * rate,
            bar: per_bar,
            at: -1.0,
            sent: None,
            fired: true,
            lanes: 0,
            fx_slots: [None; 1 + crate::flow::compose::MAX_EXTRA],
            layers_fired: 0,
            layers_let_go: 0,
            undo: crate::flow::fx::Undo::default(),
        };
        // A tease's sample is of the next song when one is loaded; with none to be had it is let go unjudged.
        let tease = want == Some(Family::Tease);
        self.flow_sample_pick(d, if tease && self.decks[o].loaded.is_some() { o } else { d }, &run.plan);
        if tease && self.flow_sample.is_none() {
            self.flow_perform_unavailable(d, want);
            return;
        }
        run.at = -1.0;
        self.flow_remix = Some(run);
        self.flow_moved = Some(crate::clock::now());
    }

    /// Hands a played-out remix moment's controls back on the song's next beat (filter, EQ, stems, loop, tempo,
    /// key and lanes), so no song is left filtered.
    fn flow_home_on_beat(&mut self, run: crate::flow::Run) {
        let d = run.from;
        let pos = self.telemetry.decks[d].position;
        let next = self.decks[d].loaded.as_ref().and_then(|l| {
            let g = l.grid?;
            let beat = g.beat_frames(l.rate).max(1.0);
            Some(g.first_beat + ((pos - g.first_beat) / beat).ceil() * beat)
        });
        match next {
            Some(t) => self.flow_home = Some((run, t, self.decks[d].load_number)),
            None => self.flow_restore(&run, true),
        }
    }

    /// Restores the controls waiting for their beat once it comes, or at once when the song changed.
    fn flow_home_step(&mut self) {
        if let Some((run, due, again)) = self.flow_fx_due
            && crate::clock::now() >= due
        {
            self.flow_fx_due = None;
            if self.flow.is_none() && self.flow_remix.is_none() {
                self.flow_fx_check(&run, again);
            }
        }
        let Some((run, t, load)) = self.flow_home else { return };
        let d = run.from;
        // A mix under way owns the decks now and hands them back itself.
        if self.flow.is_some() {
            self.flow_home = None;
        } else if self.telemetry.decks[d].position >= t || self.decks[d].load_number != load {
            self.flow_restore(&run, true);
            self.flow_home = None;
            let tail = run.plan.layers.iter().flatten().filter_map(|l| match l.mv {
                crate::flow::compose::Move::Fx(m) => Some(m.done() - run.plan.bars * 4.0),
                _ => None,
            });
            let beats = tail.fold(0.0, f64::max);
            let secs =
                beats * 60.0 / self.decks[d].loaded.as_ref().and_then(|l| l.grid).map_or(120.0, |g| g.bpm.max(1.0));
            self.flow_fx_due = Some((
                run,
                crate::clock::now() + std::time::Duration::from_secs_f64(secs.clamp(0.0, 30.0) + 1.0),
                false,
            ));
        }
    }

    /// Runs the plan under way a tick: sends what changed, calls it off when the listener seeks, skips or
    /// pauses, and hands the decks back once the next song has eased home.
    fn flow_step(&mut self) {
        self.flow_ease_step();
        let Some(mut run) = self.flow else { return };
        let (from, to) = (run.from, run.to);
        let bar = self.flow_bar(&run, self.telemetry.decks[to].position);
        let window = bar < run.plan.bars;
        let jumped = bar < -0.5 || (bar - run.at).abs() > 2.0;
        // A brake or spinback stops the first song on purpose.
        let stopped = window && !self.telemetry.decks[from].playing && !run.fired;
        // B armed on A's line is held paused by the engine until then: no play is asked of it meanwhile.
        if self.flow_begun.is_some_and(|t| crate::clock::now() < t) {
            return;
        }
        // The engine tells of the seek and the play a few blocks late: its first word is not a takeover.
        let settling =
            self.flow_begun.is_some_and(|t| crate::clock::elapsed(t) < std::time::Duration::from_millis(1500));
        if settling && (jumped || !self.telemetry.decks[to].playing) {
            if !self.telemetry.decks[to].playing && !self.held() {
                self.send(Command::Play(to, true));
            }
            return;
        }
        // Past the window the mix is made: the listener pausing or seeking B only ends the easing back, it is
        // no takeover and B is left as the listener left it.
        if !window && bar >= 0.0 && (!self.telemetry.decks[to].playing || jumped) {
            let how = if jumped { "moved" } else { "paused" };
            crate::log::note(&format!(
                "flow: mix done, {how} by the listener {:.1} bars after its {:.0}-bar window, deck {to} as left",
                bar - run.plan.bars,
                run.plan.bars
            ));
            crate::flow::outcome(crate::flow::Outcome::Through);
            self.flow_progress_from(to);
            self.flow_sample_off(true);
            self.flow_restore(&run, true);
            self.flow_fx_off(&run);
            self.flow_pads_off();
            self.flow = None;
            return;
        }
        if !self.telemetry.decks[to].playing || stopped || jumped {
            let why = if stopped {
                "the first song stopped"
            } else if jumped {
                "the next song jumped"
            } else {
                "the next song stopped"
            };
            crate::log::note(&format!("flow: the mix is called off at bar {bar:.1} of {:.0}: {why}", run.plan.bars));
            crate::flow::outcome(crate::flow::Outcome::TakeOver);
            self.flow_sample_off(false);
            self.flow_restore(&run, true);
            self.flow_fx_off(&run);
            self.flow_pads_off();
            self.flow = None;
            // Called off with both decks quiet: the next song plays on rather than leaving silence.
            if !self.telemetry.decks[from].playing && !self.telemetry.decks[to].playing {
                self.send(Command::Play(to, true));
                self.telemetry.decks[to].playing = true;
            }
            return;
        }
        if run.over(bar) {
            crate::log::note(&format!("flow: mix done, deck {to} plays on"));
            self.flow_moved = Some(crate::clock::now());
            crate::flow::outcome(crate::flow::Outcome::Through);
            self.flow_sample_off(true);
            crate::flow::audience::answered(0.3);
            self.flow_restore(&run, true);
            self.flow_pads_off();
            self.flow = None;
            return;
        }
        self.flow_sample_step(&mut run, bar);
        let was_window = run.at < run.plan.bars;
        // The basses swap on the next song's drop: Flow cues the effects armed for auto there.
        if !jumped && run.at < run.plan.swap && bar >= run.plan.swap {
            self.lights.sfx.cue(crate::sfx::Cue::Drop, crate::clock::now());
        }
        run.at = bar;
        let m = crate::flow::moves(&run.plan, bar);
        // Compared with what was last sent, not last tick, so slow ramps still arrive.
        let first = run.sent.is_none();
        let mut out = run.sent.unwrap_or(m);
        if window && first {
            run.lanes = self.flow_lanes(&run, bar);
            self.flow_fx(&mut run, bar);
        }
        let lanes = run.lanes;
        let laned = |bit: u8| lanes & bit != 0;
        if window {
            for (i, d) in [from, to].into_iter().enumerate() {
                if laned(crate::flow::laned::EQ) {
                    out.eq[i] = m.eq[i];
                } else if first || out.eq[i].iter().zip(m.eq[i]).any(|(x, y)| (x - y).abs() > 0.01) {
                    let own = self.own_eq(d);
                    self.send(Command::Eq(d, [0, 1, 2].map(|k| own[k] * m.eq[i][k])));
                    out.eq[i] = m.eq[i];
                }
                let f = m.faders[i];
                if first || (out.faders[i] - f).abs() > 0.01 || (out.faders[i] != f && (f == 0.0 || f == 1.0)) {
                    let v = self.decks[d].volume * f;
                    self.send(Command::Volume(d, v * v));
                    out.faders[i] = f;
                }
                if self.telemetry.decks[d].stems > 0 && !laned(crate::flow::laned::STEMS) {
                    for k in 0..4 {
                        // Levels, not mutes: the engine glides each change over a block, so a stem fades.
                        let (x, y) = (out.stems[i][k], m.stems[i][k]);
                        if first || (x - y).abs() > 0.02 || (x != y && (y == 0.0 || y == 1.0)) {
                            self.send(Command::StemLevel(d, k, y * self.own_stem(d, k)));
                            out.stems[i][k] = y;
                        }
                    }
                }
            }
            if laned(crate::flow::laned::FILTER) {
                out.filter = m.filter;
            } else if first || (out.filter - m.filter).abs() > 0.01 || (out.filter != m.filter && m.filter == 0.0) {
                let own = self.decks[from].knobs[3] * 2.0 - 1.0;
                self.send(Command::Filter(from, if m.filter > 0.0 { m.filter } else { own }));
                out.filter = m.filter;
            }
            let (echo_bit, loop_bit) = (crate::flow::laned::ECHO, crate::flow::laned::LOOP);
            let own_echo = self.decks[from].echo.is_some();
            if first && self.control.is_some() && !own_echo && crate::flow::echoes(&run.plan, bar) {
                // Loaded with its send left alone; the engine takes the setup landing as the lanes' start.
                self.send(Command::Echo(from, -1.0, self.out_beat(from) * run.plan.curve.echo_fx.delay));
                if self.flow_echo_lanes(&run, bar) {
                    run.lanes |= echo_bit;
                }
            }
            if run.lanes & echo_bit != 0 {
                out.echo = m.echo;
            } else if first || (out.echo - m.echo).abs() > 0.02 {
                self.send(Command::Echo(from, m.echo, self.out_beat(from) * run.plan.curve.echo_fx.delay));
                out.echo = m.echo;
            }
            // Laid a bar ahead on the deck's grid, so the engine starts it on its beat to the frame.
            if let Some((at, act)) = run.plan.trigger.filter(|&(at, act)| {
                !run.fired && bar + if matches!(act, crate::flow::Act::Scratch(_)) { 0.0 } else { 1.0 } >= at
            }) {
                let beat = at * run.plan.meter[0];
                let timed = match act {
                    crate::flow::Act::Brake(s) => {
                        self.flow_step_at(&run, from, "brake", djsugar_engine::ramp::brake_factor(f64::from(s)), beat)
                    }
                    crate::flow::Act::Spin(s) => {
                        self.flow_step_at(&run, from, "spinback_rate", djsugar_engine::ramp::SPINBACK_RATE, beat)
                            && self.flow_step_at(
                                &run,
                                from,
                                "spinback",
                                djsugar_engine::ramp::spinback_factor(f64::from(s)),
                                beat,
                            )
                    }
                    crate::flow::Act::Scratch(s) => {
                        // Its stems step out on the beat after it is sent, so it starts then, as before.
                        self.flow_scratch(from, s);
                        true
                    }
                };
                if !timed {
                    match act {
                        crate::flow::Act::Brake(s) => self.send(Command::Brake(from, s)),
                        crate::flow::Act::Spin(s) => self.send(Command::Spin(from, s)),
                        crate::flow::Act::Scratch(_) => {}
                    }
                }
                run.fired = true;
            }
            self.flow_layer_acts(&mut run, bar);
            if laned(crate::flow::laned::ROLL) {
                out.roll = m.roll;
            } else if (out.roll - m.roll).abs() > 1e-6 {
                self.send(Command::LoopRoll(from, (m.roll > 0.0).then_some(m.roll)));
                out.roll = m.roll;
            }
            if run.lanes & loop_bit != 0 {
                out.looping = m.looping;
            } else if first || out.looping != m.looping {
                let rate = self.decks[from].loaded.as_ref().map_or(0.0, |l| f64::from(l.rate));
                let range = run.plan.looped.filter(|_| m.looping).map(|(x, y)| (x * rate, y * rate));
                self.send(Command::Loop(from, range.or(self.decks[from].loop_range)));
                // Past the looped bar already: back into it on the same beat.
                let pos = self.telemetry.decks[from].position;
                if let Some((x, y)) = range.filter(|&(x, y)| pos >= y && y > x) {
                    self.send(Command::Seek(from, x + (pos - y) % (y - x)));
                }
                if first && self.control.is_some() && m.looping && self.flow_loop_lane(&run, bar) {
                    run.lanes |= loop_bit;
                }
                out.looping = m.looping;
            }
            if laned(crate::flow::laned::TEMPO) {
                out.rate = m.rate;
                out.shift = m.shift;
            } else if first || (out.rate[0] - m.rate[0]).abs() > 1e-4 {
                self.send(Command::Rate(from, self.own_rate(from) + m.rate[0]));
                out.rate[0] = m.rate[0];
            }
        } else if was_window && !first {
            // Out of the window: the mixer goes back as the DJ left it, only tempo and key still easing.
            self.flow_restore(&run, false);
            out.rate[0] = 0.0;
        }
        let timed = window && laned(crate::flow::laned::TEMPO);
        if !timed && (first || (out.rate[1] - m.rate[1]).abs() > 1e-4 || (out.rate[1] != m.rate[1] && m.rate[1] == 0.0))
        {
            self.send(Command::Rate(to, self.own_rate(to) + m.rate[1]));
            out.rate[1] = m.rate[1];
        }
        if !timed && (first || out.shift != m.shift) {
            self.send(Command::Key(to, f32::from(self.decks[to].semitones) + f32::from(m.shift)));
            out.shift = m.shift;
        }
        out.fade = m.fade;
        run.sent = Some(out);
        self.flow = Some(run);
    }

    /// Starts Automix's next mix at once.
    fn mix_now(&mut self) {
        if let Some(a) = &mut self.auto {
            a.now = true;
        }
    }

    /// Loads the next track over the one Automix has waiting.
    fn mix_skip(&mut self) {
        let Some(mut a) = self.auto else { return };
        if a.fade.is_some() {
            return;
        }
        let waiting = (0..2).rev().find(|&d| !self.telemetry.decks[d].playing).unwrap_or(1);
        self.mix_off_list(waiting);
        if let Some(i) = self.auto_next(&mut a, waiting) {
            self.load_deck(waiting, i);
        }
        self.auto = Some(a);
    }

    /// Jumps each playing deck past a part that is not music. A paused deck is left where the DJ put it.
    fn skip_step(&mut self) {
        if !self.settings.on(crate::settings::Opt::SkipNonMusic) {
            return;
        }
        for d in 0..self.decks.len().min(self.telemetry.decks.len()) {
            let t = self.telemetry.decks[d];
            let Some(l) = &self.decks[d].loaded else { continue };
            let rate = f64::from(l.rate);
            if t.playing
                && !self.scrubbing(d)
                && let Some(to) = crate::skips::past(&l.skips, t.position / rate)
            {
                self.send(Command::Seek(d, (to * rate).min(self.decks[d].length())));
            }
        }
    }

    /// Whether the DJ has a hand on deck `d`'s platter or its overview.
    fn scrubbing(&self, d: usize) -> bool {
        self.drags.iter().any(|g| matches!(g.target, Some(Target::Jog(n) | Target::Overview(n)) if n == d))
    }

    /// How much of a bar a window may run past A's end, measured a tick late, before it is cut a bar.
    const WINDOW_SLACK: f64 = 0.1;

    /// How long a playing song may get no further before the player lets it out of whatever loop holds it.
    const STUCK_SECS: f64 = 30.0;
    /// As long with no mix under way, where only a remix's few bars loop.
    const STUCK_ALONE_SECS: f64 = 12.0;

    /// The deck the engine holds paused until A's line starts it: its quiet then is no stop.
    fn armed(&self) -> Option<usize> {
        let held = self.flow_begun.is_some_and(|t| crate::clock::now() < t);
        self.flow_start_at.as_ref().filter(|_| held).map(|s| s.to)
    }

    /// Deck `d` was placed where it is: [`Self::flow_unstick`] counts its progress from there, not from the
    /// furthest it reached before (a song cued at 32 s, started from 0 s, was let go of a loop it never had).
    fn flow_progress_from(&mut self, d: usize) {
        let at =
            self.telemetry.decks[d].position / self.decks[d].loaded.as_ref().map_or(1.0, |l| f64::from(l.rate.max(1)));
        self.flow_progress[d] = (self.decks[d].load_number, at, crate::clock::now());
    }

    /// A song left looping by a mix's roll or loop played its last bars for 50 minutes while the queue
    /// waited: one that gets no further for [`Self::STUCK_SECS`], with no loop of the listener's, is let go.
    fn flow_unstick(&mut self) {
        for d in 0..2 {
            let load = self.decks[d].load_number;
            let at = self.telemetry.decks[d].position
                / self.decks[d].loaded.as_ref().map_or(1.0, |l| f64::from(l.rate.max(1)));
            let (seen, far, since) = self.flow_progress[d];
            if seen != load || at > far + 1.0 || !self.telemetry.decks[d].playing {
                self.flow_progress[d] = (load, at.max(if seen == load { far } else { 0.0 }), crate::clock::now());
                continue;
            }
            // The listener's own loop is theirs to hold: one set from a pad, or with a hand on the decks since the
            // song stood still. A loop the engine shows with neither is Flow's, from a remix's or a mix's lane.
            let theirs = self.decks[d].loop_range.is_some()
                && (self.decks[d].looping.is_some() || self.flow_touch.is_some_and(|t| t > since));
            // Out of a mix no loop of Flow's lasts long: a remix's held the Greek set on a glitch for ten minutes.
            let most = if self.flow.is_some() { Self::STUCK_SECS } else { Self::STUCK_ALONE_SECS };
            if theirs || crate::clock::elapsed(since).as_secs_f64() < most {
                continue;
            }
            crate::log::note(&format!(
                "flow: deck {d} got no further than {far:.0} s for {most:.0} s: its loop let go"
            ));
            // A remix holding the deck in its loop never reached its last bar: it is called off with it.
            if self.flow_remix.is_some_and(|r| r.from == d) {
                crate::log::note("flow: remix called off, its loop held the song");
                if let Some(run) = self.flow_remix.take() {
                    self.flow_fx_off(&run);
                    self.flow_restore(&run, true);
                }
            }
            self.send(Command::Loop(d, None));
            self.send(Command::LoopRoll(d, None));
            self.decks[d].loop_range = None;
            let deck = djsugar_engine::deck_group(d);
            // Every lane that can hold a loop or roll on the deck: the pads by size, and a loop move's own.
            let holds = (0..=4)
                .map(|n| roll_pad(2f64.powi(-n)))
                .chain(["beatlooproll_activate", "loop_length"].map(String::from));
            for item in holds {
                clear_lane(Some((&deck, &item)));
                if let Some(c) = &self.control {
                    c.put(&deck, &item, 0.0);
                }
            }
            self.flow_progress[d] = (load, at, crate::clock::now());
        }
    }

    fn auto_step(&mut self) {
        let Some(mut a) = self.auto else { return };
        // Between mixes the page shown says whose the line is; a mix under way stays whose it began as.
        if a.fade.is_none() && self.view == View::Lib {
            a.plain = self.player_mix();
            a.dj_tempo = false;
            a.player = true;
            self.auto = Some(a);
        }
        if a.plain && !a.dj_tempo {
            (0..2).for_each(|d| self.own_tempo(d));
        }
        // Flow between mixes: each song back at its own tempo and keylock, whatever a mix or a sync left.
        if self.flow_on() && self.flow.is_none() && a.fade.is_none() {
            for d in 0..2 {
                if self.flow_ease[d].is_none() {
                    self.own_tempo(d);
                }
            }
        }
        if self.view == View::Lib {
            self.flow_unstick();
        }
        for d in 0..2 {
            let t = &self.telemetry.decks[d];
            if t.playing && self.decks[d].seconds(t.position) >= crate::automix::PLAYED_AFTER {
                self.mix_off_list(d);
            }
        }
        let live = (0..2).find(|&d| self.telemetry.decks[d].playing);
        let Some(live) = live else {
            a.fade = None;
            if a.held {
                self.auto = Some(a);
                return;
            }
            let fresh = |d: usize| {
                self.decks[d].loaded.as_ref().is_some_and(|l| self.telemetry.decks[d].position + 1.0 < l.frames as f64)
            };
            if let Some(d) = (0..2).find(|&d| fresh(d)) {
                self.send(Command::Play(d, true));
                self.telemetry.decks[d].playing = true;
                self.crossfade(if d == 0 { -1.0 } else { 1.0 });
            } else if let Some(d) = (0..2).find(|&d| self.decks[d].loaded.is_some() && !self.decks[d].loading)
                && let Some(i) = self.auto_next(&mut a, d)
            {
                self.load_deck(d, i);
            }
            self.auto = Some(a);
            return;
        };
        let other = 1 - live;
        if let Some((from, start, len)) = a.fade {
            let pos = self.telemetry.decks[1 - from].position;
            // A deck just loaded still told of its last song's place when the mix began: it begins where the new
            // song does.
            let start = start.min(pos);
            a.fade = Some((from, start, len));
            // The song coming in has to be playing for the mix to get anywhere: asked again if it is not.
            if !self.telemetry.decks[1 - from].playing && !a.held {
                self.send(Command::Play(1 - from, true));
            }
            let mut t = if len > 0.0 { ((pos - start) / len).clamp(0.0, 1.0) as f32 } else { 1.0 };
            let dir = if from == 0 { 1.0 } else { -1.0 };
            if let Some(run) = self.flow.filter(|r| r.from == from) {
                let bar = self.flow_bar(&run, pos);
                t = (bar / run.plan.bars).clamp(0.0, 1.0) as f32;
                let fade = crate::flow::moves(&run.plan, bar).fade;
                if run.lanes & crate::flow::laned::FADE != 0 {
                    // The engine moves the fader on its lane: only the picture follows.
                    self.crossfader = (-dir + 2.0 * dir * fade).clamp(-1.0, 1.0);
                } else {
                    self.crossfade(-dir + 2.0 * dir * fade);
                }
                if t >= 1.0 {
                    self.crossfade(dir);
                }
            } else {
                // The fader keeps up with A running out too, so B is never left playing behind it unheard and
                // then cut in when A ends.
                if let Some(l) = &self.decks[from].loaded {
                    let (rate, o_rate) = (
                        f64::from(l.rate.max(1)),
                        self.decks[1 - from].loaded.as_ref().map_or(1.0, |o| f64::from(o.rate.max(1))),
                    );
                    let span = len * rate / o_rate;
                    let left = l.frames as f64 - self.telemetry.decks[from].position;
                    if span > 0.0 {
                        t = t.max((1.0 - left / span).clamp(0.0, 1.0) as f32);
                    }
                    if !self.telemetry.decks[from].playing {
                        t = 1.0;
                    }
                }
                self.crossfade(-dir + 2.0 * dir * t);
            }
            self.video_follow(1 - from, (self.crossfader * dir + 1.0) * 0.5, t < 1.0);
            let flowing = self.flow.is_some();
            let style = if a.plain || flowing { 0 } else { self.settings.get(crate::settings::Opt::MixStyle) };
            let moves = crate::automix::moves(style, t);
            let bass = moves.bass.iter().position(|&cut| cut).map_or(0, |n| 2 - n as u8);
            if bass != a.bass {
                a.bass = bass;
                for (d, cut) in [from, 1 - from].into_iter().zip(moves.bass) {
                    let mut kills = self.decks[d].kills;
                    kills[0] |= cut;
                    self.send(Command::Kill(d, kills));
                }
            }
            if moves.filter > 0.0 {
                self.send(Command::Filter(from, moves.filter));
            }
            if t >= 1.0 {
                self.send(Command::Play(from, false));
                self.telemetry.decks[from].playing = false;
                a.fade = None;
                a.bass = 0;
                self.mix_done(from);
                // Mixed out at its end, not asked away: the owner let it play.
                if !a.quick
                    && self.view == View::Lib
                    && let Some(l) = &self.decks[from].loaded
                {
                    let len = self.decks[from].seconds(l.frames as f64);
                    self.listen.taste.heard(&l.entry.artist, len, len);
                    self.flow_station.feedback(&crate::related::song_key(&l.entry.title), 1.0);
                }
                if let Some(i) = self.auto_next(&mut a, from) {
                    self.load_deck(from, i);
                }
            }
            self.auto = Some(a);
            return;
        }
        self.flow_ahead_step();
        self.flow_ready(live);
        // Not into a song still loading, unless this one is about to run out.
        let ending = self.decks[live].length() - self.telemetry.decks[live].position
            < f64::from(self.decks[live].loaded.as_ref().map_or(0, |l| l.rate)) * 3.0;
        // A plan for the song the deck holds starts at its point, though another was asked since: waiting on it
        // to A's last 3 s began a mix 20 bars late.
        let due = self.flow_plan.is_some_and(|(x, y, p)| {
            (x, y) == (self.decks[live].load_number, self.decks[other].load_number)
                && self.decks[live].seconds(self.telemetry.decks[live].position) >= p.out_at
        });
        let coming = self.flow_coming(other);
        if let Some(why) = coming.filter(|_| due && !self.decks[other].loading) {
            crate::log::note(&format!("flow: A is at the plan's point and {why}: mixed into the song the deck holds"));
        }
        let coming = coming.filter(|_| !due || self.decks[other].loading);
        if self.flow_on() && !ending && (coming.is_some() || self.flow_quick_pending(live)) {
            return;
        }
        let (Some(l), Some(o), Some((from, mix))) =
            (&self.decks[live].loaded, &self.decks[other].loaded, self.mix_plan(live))
        else {
            return;
        };
        let (rate, frames, o_rate, o_frames) = (f64::from(l.rate), l.frames as f64, f64::from(o.rate), o.frames as f64);
        let left = frames - self.telemetry.decks[live].position;
        // A mix of no length still has to start the next deck before this one runs out.
        let wait = self.telemetry.decks[live].position < from && left > rate * 0.05;
        if !a.now && wait {
            return;
        }
        // Tapped or skipped to: Flow plans a short mix on the next downbeat and starts it there.
        if (a.quick || a.now) && self.flow_quick(live) {
            a.quick = false;
            a.now = false;
            self.auto = Some(a);
            return;
        }
        let mut mix = mix.min(left);
        let quick = std::mem::take(&mut a.quick);
        if quick {
            mix = mix.min(QUICK_FADE * rate);
        }
        // A mix asked for now is the player's quick one; Flow plans the mixes it is left to choose.
        let asked = quick || a.now;
        a.now = false;
        let mut other_mix = (mix * o_rate / rate).min(o_frames * 0.5);
        let planned = self.flow_plan.filter(|_| self.flow_on() && !asked).map(|(.., p)| p);
        // A plan whose point A has already passed is planned again from where A is, unless A is ending.
        if let Some(p) = planned {
            let bar = self.decks[live].loaded.as_ref().and_then(|l| l.grid).map_or(2.0, |g| 240.0 / g.bpm.max(1.0));
            let late = self.telemetry.decks[live].position / rate - p.out_at;
            if late > 2.0 * bar && left / rate > p.bars * bar + crate::flow::timing::LEAD * 2.0 {
                crate::log::note(&format!(
                    "flow: A is {late:.0} s past the plan's point {:.0} s; planned again",
                    p.out_at
                ));
                self.flow_plan = None;
                self.auto = Some(a);
                return;
            }
        }
        if let Some(p) = planned {
            other_mix = self.flow_start(p, live);
        } else if !self.player_mix() && !self.flow_on() {
            // A player lets each song keep its own tempo, and so does Flow with no plan: a sync to a song far off
            // in tempo pins the deck at the rate range's end for the whole song.
            self.sync(other);
        }
        self.send(Command::Play(other, true));
        self.telemetry.decks[other].playing = true;
        let start = self.telemetry.decks[other].position;
        a.fade = Some((live, start, other_mix));
        a.plain = self.player_mix();
        if a.plain && !a.dj_tempo {
            self.own_tempo(other);
        }
        self.auto = Some(a);
    }

    fn crossfade(&mut self, v: f32) {
        self.crossfader = v.clamp(-1.0, 1.0);
        self.send(Command::Crossfader(self.crossfader));
    }

    /// Plays a file outside the library (a mix's preview) on a deck that is not playing, leaving the playing one
    /// alone; None when both play.
    pub(crate) fn play_file(&mut self, path: &std::path::Path, title: &str) -> Option<usize> {
        let d = (0..2).find(|&d| !self.telemetry.decks[d].playing)?;
        let entry = library::file(path.to_path_buf(), title, "DJ Sugar", "");
        self.decks[d].loading = true;
        self.decks[d].load_number += 1;
        self.play_on_load = Some(d);
        self.load_entry(Job::Deck(d, self.decks[d].load_number), entry);
        Some(d)
    }

    /// Plays `path` from `from` seconds on a deck that is not playing, or only loads it there (`from` none),
    /// for Prepare's track editor; `stems` makes its stems once loaded. None while any deck plays.
    pub(crate) fn audition(
        &mut self,
        path: &std::path::Path,
        title: &str,
        from: Option<f64>,
        stems: bool,
    ) -> Option<usize> {
        if (0..2).any(|d| self.telemetry.decks[d].playing) {
            return None;
        }
        let held = (0..2).find(|&d| {
            !self.decks[d].loading && self.decks[d].loaded.as_ref().is_some_and(|l| l.entry.path() == Some(path))
        });
        if let Some(d) = held {
            self.prep_load = Some((d, from, stems));
            self.prep_loaded(d);
            return Some(d);
        }
        // An empty deck first, so a song the DJ cued stays where it is.
        let free = |d: &usize| !self.decks[*d].loading;
        let d =
            (0..2).filter(free).find(|&d| self.decks[d].loaded.is_none()).or_else(|| (0..2).find(free)).unwrap_or(0);
        let entry = self
            .entries
            .iter()
            .find(|e| e.path() == Some(path))
            .cloned()
            .unwrap_or_else(|| library::file(path.to_path_buf(), title, "", ""));
        self.decks[d].loading = true;
        self.decks[d].load_number += 1;
        self.prep_load = Some((d, from, stems));
        self.load_entry(Job::Deck(d, self.decks[d].load_number), entry);
        Some(d)
    }

    /// What Prepare asked of a deck once its song is there: play from a place, make its stems.
    fn prep_loaded(&mut self, d: usize) {
        let Some((at, from, stems)) = self.prep_load.filter(|x| x.0 == d) else { return };
        self.prep_load = None;
        let rate = self.decks[at].loaded.as_ref().map_or(44_100.0, |l| f64::from(l.rate));
        if let Some(from) = from {
            self.send(Command::Seek(at, from * rate));
            self.send(Command::Play(at, true));
            self.telemetry.decks[at].playing = true;
        }
        if stems {
            djsugar_engine::separation::ask(at);
        }
    }

    /// Plays Create's studio in the main mix, or takes it out; false with no sound running.
    pub(crate) fn set_voice(&mut self, voice: Option<Box<dyn djsugar_engine::Voice>>) -> bool {
        self.control.as_ref().map(|c| c.set_voice(voice)).is_some()
    }

    /// The MIDI clock Create follows, while the decks are set to follow one.
    pub(crate) fn clock_in(&self) -> Option<djsugar_engine::clock_in::Reading> {
        self.control.as_ref()?.clock_in()
    }

    /// Stops a deck a preview was played on.
    pub(crate) fn stop_preview(&mut self, d: usize) {
        if self.telemetry.decks[d].playing {
            self.send(Command::Play(d, false));
        }
    }

    fn load(&mut self, job: Job, index: usize) {
        let Some(entry) = self.entries.get(index).cloned() else { return };
        self.load_entry(job, entry);
    }

    fn load_entry(&mut self, job: Job, entry: library::Entry) {
        if let Job::Deck(d, _) = &job {
            self.decks[*d].asked = Some(entry.clone());
        }
        if let (Job::Deck(d, _), Source::File(p)) = (&job, &entry.source)
            && let Some(told) = crate::wrong_tidal::wrong(p, &entry.title, &entry.artist)
        {
            self.refetch_wrong(*d, p, &entry, &told);
            return;
        }
        // A song still coming plays from its front; one kept whole is read whole.
        if let (Job::Deck(d, n), Source::File(p)) = (&job, &entry.source)
            && !p.is_file()
            && let Some(g) = sugar_net::growing::to(p)
        {
            let ears = (
                self.settings.on(crate::settings::Opt::LyricsOnline),
                self.settings.on(crate::settings::Opt::LyricsByEar),
            );
            let tx = self.jobs.0.clone();
            let (d, n) = (*d, *n);
            std::thread::spawn(move || coming(d, n, entry, &g, ears, &tx));
            return;
        }
        let (tx, read) = (self.jobs.0.clone(), self.read);
        // A song on the phone plays from its first decoded block too, as one still coming does.
        if let (Job::Deck(d, n), Source::File(_)) = (&job, &entry.source) {
            let ears = (
                self.settings.on(crate::settings::Opt::LyricsOnline),
                self.settings.on(crate::settings::Opt::LyricsByEar),
            );
            let (d, n) = (*d, *n);
            std::thread::spawn(move || {
                if let Err(back) = from_front(d, n, entry, ears, &tx) {
                    let (entry, why) = *back;
                    crate::log::note(&format!("\"{}\" is decoded whole before it plays: {why}", entry.title));
                    whole(Job::Deck(d, n), entry, read, ears, &tx);
                }
            });
            return;
        }
        let online = self.settings.on(crate::settings::Opt::LyricsOnline);
        let ear = self.settings.on(crate::settings::Opt::LyricsByEar);
        std::thread::spawn(move || whole(job, entry, read, (online, ear), &tx));
    }

    /// The launch's look through the music folders: none when the window coming back started one already.
    pub fn scan_at_launch(&mut self) {
        if self.scans == 0 && self.scanned.is_none() {
            self.scan();
        } else {
            crate::log::note("launch's look through the music folders: one already walks, none more");
        }
    }

    /// Looks again on coming back to the app, unless a look ended a short while ago: switching away to answer a
    /// message adds no music, and each look is seconds of a core.
    pub fn scan_on_return(&mut self) {
        // The launch's own look is still walking at the first resume: a second walk after it found the same list.
        if self.scans == 0 && self.scanned.is_none_or(|t| t.elapsed() >= RESCAN_AFTER) {
            self.scan();
        }
    }

    /// Whether a look through the music folders is under way.
    pub fn scanning(&self) -> bool {
        self.scans > 0
    }

    /// Looks through the music folders for tracks in the background; false
    /// when there are no folders to look in.
    pub fn scan(&mut self) -> bool {
        let roots = library::scan_roots();
        if roots.is_empty() {
            return false;
        }
        // One walk at a time: asked again meanwhile, it walks once more after.
        if self.scans > 0 {
            self.scan_again = true;
            return true;
        }
        self.scans += 1;
        let tx = self.jobs.0.clone();
        let first = self.scanned.is_none();
        let nets = self.streamed.clone();
        std::thread::spawn(move || {
            // The walk, its tag checks and the list it keeps run on the small cores: at launch they heated the big.
            djsugar_engine::background::lower_priority();
            let began = std::time::Instant::now();
            // The last launch's list shows at once; the walk behind it reads only the files that are new.
            let shown = match library::kept_found() {
                Ok(shown) => shown,
                Err(why) => {
                    crate::log::note(&format!("no tracks shown from the last look: {why}"));
                    Vec::new()
                }
            };
            if first && !shown.is_empty() {
                let took = began.elapsed().as_millis();
                crate::log::note(&format!("{} tracks shown from the last look in {took} ms", shown.len()));
                let _ = tx.send((Job::Scan(Some(shown.clone()), false, on_disk(&nets)), None));
            }
            let kept: std::sync::Arc<library::Kept> =
                std::sync::Arc::new(shown.iter().filter_map(|e| Some((e.path()?.to_path_buf(), e.clone()))).collect());
            // Whatever happens, the scan is answered, so a refresh waiting on it ends.
            // Each place on its own: a card or mount that never answers holds up only itself, not the refresh.
            let (give, got) = std::sync::mpsc::channel();
            // Each walk stops by itself in time and answers with what it has; the wait after is for a mount whose
            // reads hang, which is then let go.
            let stop = began + SCAN_WAIT;
            for root in &roots {
                let (give, root, kept) = (give.clone(), root.clone(), kept.clone());
                std::thread::spawn(move || {
                    djsugar_engine::background::lower_priority();
                    let found = std::panic::catch_unwind(|| {
                        library::scan_until(std::slice::from_ref(&root), Some(stop), &kept)
                    });
                    let _ = give.send((root, found.unwrap_or_default()));
                });
            }
            drop(give);
            let until = stop + std::time::Duration::from_secs(5);
            let mut found = Vec::new();
            let mut left = roots.len();
            while left > 0 {
                let Ok((_, mut more)) = got.recv_timeout(until.saturating_duration_since(std::time::Instant::now()))
                else {
                    crate::log::note(&format!(
                        "scan: {left} places did not answer in {} s; this list is not kept for the next launch",
                        SCAN_WAIT.as_secs()
                    ));
                    break;
                };
                found.append(&mut more);
                left -= 1;
            }
            found.sort_by(|a, b| a.folder.cmp(&b.folder).then_with(|| a.title.cmp(&b.title)));
            // One place inside another (a card also under the phone's storage) gives its tracks once.
            found.dedup_by(|a, b| a.source == b.source);
            crate::log::note(&format!("{} tracks found in {} ms", found.len(), began.elapsed().as_millis()));
            // Shown already, the same list is not listed again; a walk cut short is not kept for next time.
            let whole = left == 0;
            let changed = !whole || library::keep_found(&shown, &found);
            let _ = tx.send((Job::Scan(changed.then_some(found), true, on_disk(&nets)), None));
        });
        true
    }

    fn track_key(d: &DeckUi) -> Option<String> {
        match &d.loaded.as_ref()?.entry.source {
            Source::File(p) => Some(p.to_string_lossy().into_owned()),
            Source::Sample(n) => Some(format!("sample:{n}")),
        }
    }

    /// The sender the threads' work comes back on.
    pub(crate) fn job_sender(&self) -> Sender<Done> {
        self.jobs.0.clone()
    }

    /// Each deck takes again what is kept of its track, as after an import.
    pub(crate) fn restore_decks(&mut self) {
        for d in 0..DECKS {
            self.restore(d);
        }
    }

    fn restore(&mut self, d: usize) {
        let Some(key) = Self::track_key(&self.decks[d]) else { return };
        let Some(saved) = self.store.get(&key) else { return };
        let deck = &mut self.decks[d];
        deck.cues = saved.cues;
        deck.cue_ends = saved.ends;
        deck.cue_colours = saved.colours;
        deck.grid_locked = saved.locked;
        if let (Some((bpm, first_beat)), Some(l)) = (saved.grid, &mut deck.loaded) {
            l.grid = Some(sugar_analysis::Grid { bpm, first_beat });
        }
        if let (Some(key), Some(l)) = (saved.key, &mut deck.loaded) {
            l.key = Some(key);
        }
    }

    /// Shows the key kept for the file `key` in the library, over the one measured.
    pub(crate) fn know_key(&mut self, key: &str, tone: sugar_analysis::Key) {
        for (e, m) in self.entries.iter().zip(&mut self.meta) {
            if let (Source::File(p), Some(m)) = (&e.source, m)
                && p.to_string_lossy() == key
            {
                m.key = Some(tone);
            }
        }
    }

    fn remember(&mut self) {
        for d in 0..DECKS {
            let deck = &self.decks[d];
            let Some(key) = Self::track_key(deck) else { continue };
            let grid = deck.loaded.as_ref().and_then(|l| l.grid).map(|g| (g.bpm, g.first_beat));
            let old = self.store.get(&key).unwrap_or_default();
            let saved = crate::store::Saved {
                grid,
                locked: deck.grid_locked,
                cues: deck.cues,
                ends: deck.cue_ends,
                colours: deck.cue_colours,
                ..old
            };
            self.store.put(&key, saved);
        }
    }

    pub fn analyze(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        self.meta = vec![None; self.entries.len()];
        let generation = self.analysis.fetch_add(1, Relaxed) + 1;
        let (live, tx, read) = (self.analysis.clone(), self.jobs.0.clone(), self.read);
        let entries: Vec<(u32, Entry)> = self
            .entries
            .iter()
            .enumerate()
            .skip(SAMPLES.len())
            .chain(self.entries.iter().enumerate().take(SAMPLES.len()))
            .map(|(i, e)| (i as u32, e.clone()))
            .collect();
        std::thread::spawn(move || {
            // Measuring every track gives way to the decks, the screen and the phone.
            djsugar_engine::background::lower_priority();
            let mut measured = 0usize;
            for (i, entry) in entries {
                if live.load(Relaxed) != generation {
                    break;
                }
                let kept = match &entry.source {
                    Source::File(path) => library::meta_cache::get(path),
                    Source::Sample(_) => None,
                };
                let meta = match kept {
                    Some(m) => m,
                    None => {
                        let bytes = match &entry.source {
                            Source::Sample(name) => read(name),
                            Source::File(path) => std::fs::read(path).ok(),
                        };
                        let Some(t) = bytes.and_then(|b| sugar_decode::bytes(b, entry.extension()).ok()) else {
                            continue;
                        };
                        let m = library::Meta::of(&t);
                        if let Source::File(path) = &entry.source {
                            library::meta_cache::put(path, m);
                            measured += 1;
                            // Kept now and then, so a long first pass cut short is not all lost.
                            if measured.is_multiple_of(25) {
                                library::meta_cache::save();
                            }
                        }
                        m
                    }
                };
                if tx.send((Job::Meta(generation, i, meta), None)).is_err() {
                    break;
                }
            }
            if measured > 0 {
                library::meta_cache::save();
            }
        });
    }

    /// Measures one track again, as the library's pass does.
    fn analyze_one(&mut self, i: u32) {
        use std::sync::atomic::Ordering::Relaxed;
        let Some(entry) = self.entries.get(i as usize).cloned() else { return };
        let (generation, tx, read) = (self.analysis.load(Relaxed), self.jobs.0.clone(), self.read);
        self.status = Some(format!("Analyzing \"{}\"", entry.title));
        std::thread::spawn(move || {
            djsugar_engine::background::lower_priority();
            let bytes = match &entry.source {
                Source::Sample(name) => read(name),
                Source::File(path) => std::fs::read(path).ok(),
            };
            if let Some(t) = bytes.and_then(|b| sugar_decode::bytes(b, entry.extension()).ok()) {
                let meta = library::Meta::of(&t);
                if let Source::File(path) = &entry.source {
                    library::meta_cache::put(path, meta);
                    library::meta_cache::save();
                }
                let _ = tx.send((Job::Meta(generation, i, meta), None));
            }
        });
    }

    fn list_op(&mut self, n: usize, op: ListOp) {
        if n >= self.playlists.len() {
            return;
        }
        match op {
            ListOp::Load(d) => {
                let first = self.playlists[n].1.first().and_then(|k| self.entries.iter().position(|e| key_of(e) == *k));
                match first {
                    Some(i) => self.load_deck(d, i),
                    None => self.status = Some("That playlist is empty".into()),
                }
                return;
            }
            ListOp::Export => {
                let (name, keys) = &self.playlists[n];
                let tracks: Vec<_> = keys
                    .iter()
                    .filter_map(|k| self.entries.iter().find(|e| key_of(e) == *k))
                    .filter_map(|e| match &e.source {
                        Source::File(p) => Some((e.artist.as_ref(), e.title.as_ref(), p.as_ref())),
                        Source::Sample(_) => None,
                    })
                    .collect();
                self.status = Some(match crate::store::export(name, &tracks) {
                    Some(file) => {
                        if let Some(folder) = file.parent() {
                            crate::open::open(&folder.to_string_lossy());
                        }
                        format!("Written to {}", file.display())
                    }
                    None => "The playlist could not be written".into(),
                });
                return;
            }
            ListOp::Play(shuffled) => {
                self.shelf = Shelf::Playlist(n);
                self.listen_tab = LISTEN_LISTS;
                self.listen_list = true;
                let q = std::mem::take(&mut self.query);
                self.search(q);
                self.press(if shuffled { Target::ListenShuffleAll } else { Target::ListenAll }, 0.0, 0.0);
                return;
            }
            ListOp::Up if n > 0 => self.playlists.swap(n, n - 1),
            ListOp::Down if n + 1 < self.playlists.len() => self.playlists.swap(n, n + 1),
            ListOp::Clear => self.playlists[n].1.clear(),
            ListOp::Rename => {
                self.name_buf.clone_from(&self.playlists[n].0);
                // The whole name chosen, so typing replaces it and deleting clears it.
                self.caret = crate::edit::Caret { anchor: 0, at: self.name_buf.len() };
                self.naming = Some(Shelf::Playlist(n));
                self.folded &= !(1 << 1);
                // The player asks for the name in a window of its own, the keyboard up for it.
                self.keys_asked |= self.view == View::Lib;
            }
            ListOp::Delete => {
                self.playlists.remove(n);
                if let Shelf::Playlist(p) = self.shelf {
                    self.shelf = match p.cmp(&n) {
                        std::cmp::Ordering::Equal => Shelf::Tracks,
                        std::cmp::Ordering::Greater => Shelf::Playlist(p - 1),
                        std::cmp::Ordering::Less => self.shelf,
                    };
                }
            }
            _ => return,
        }
        if let (ListOp::Up | ListOp::Down, Shelf::Playlist(p)) = (op, self.shelf) {
            let to = if op == ListOp::Up { n - 1 } else { n + 1 };
            self.shelf = if p == n {
                Shelf::Playlist(to)
            } else if p == to {
                Shelf::Playlist(n)
            } else {
                self.shelf
            };
        }
        crate::store::save_playlists(&self.playlists);
        let q = std::mem::take(&mut self.query);
        self.search(q);
    }

    pub fn resort(&mut self) {
        use library::Column as C;
        let (col, asc) = self.sort;
        if col == C::Index {
            if !asc {
                self.shown.reverse();
            }
            return;
        }
        let (entries, meta, store) = (&self.entries, &self.meta, &self.store);
        let m = |i: u32| meta.get(i as usize).copied().flatten();
        let num = |i: u32| match col {
            C::Bpm => m(i).map_or(f32::MAX, |m| if m.bpm > 0.0 { m.bpm } else { f32::MAX }),
            C::Time => m(i).map_or(f32::MAX, |m| m.secs),
            C::Key => m(i).and_then(|m| m.key).map_or(f32::MAX, |k| k.camelot_order() as f32),
            // Best first when going down, as the arrow reads.
            C::Rating => -f32::from(store.get(&key_of(&entries[i as usize])).map_or(0, |v| v.rating)),
            _ => 0.0,
        };
        self.shown.sort_by(|&a, &b| {
            let o = match col {
                C::Title => entries[a as usize].title.to_lowercase().cmp(&entries[b as usize].title.to_lowercase()),
                C::Artist => entries[a as usize].artist.to_lowercase().cmp(&entries[b as usize].artist.to_lowercase()),
                _ => num(a).total_cmp(&num(b)),
            };
            if asc { o } else { o.reverse() }
        });
    }

    /// How many tracks sit at each preparation stage.
    pub fn stage_counts(&self) -> [usize; 3] {
        let mut c = [0; 3];
        for e in &self.entries[SAMPLES.len().min(self.entries.len())..] {
            if let Some(v) = self.store.get(&key_of(e))
                && (1..=3).contains(&v.stage)
            {
                c[usize::from(v.stage) - 1] += 1;
            }
        }
        c
    }

    pub fn search(&mut self, query: String) {
        self.query = query;
        self.scroll = 0.0;
        let q = &self.query;
        let (n, s) = (self.entries.len() as u32, SAMPLES.len() as u32);
        let order: Vec<u32> = match self.shelf {
            Shelf::Tracks => (s..n).collect(),
            Shelf::History => self.history.clone(),
            Shelf::Recordings => self.recorded(),
            Shelf::Genre(g) => {
                let keys = self.genres.get(g).map(|(_, k)| k.as_slice()).unwrap_or_default();
                (s..n).filter(|&i| keys.iter().any(|k| *k == key_of(&self.entries[i as usize]))).collect()
            }
            Shelf::Tag(t) => {
                let keys = self.tags.get(t).map(|(_, k)| k.as_slice()).unwrap_or_default();
                (s..n).filter(|&i| keys.iter().any(|k| *k == key_of(&self.entries[i as usize]))).collect()
            }
            Shelf::Stage(st) => (s..n)
                .filter(|&i| self.store.get(&key_of(&self.entries[i as usize])).is_some_and(|v| v.stage == st))
                .collect(),
            Shelf::Playlist(p) => {
                let keys = self.playlists.get(p).map(|(_, k)| k.as_slice()).unwrap_or_default();
                // One pass over the library, not one per song of the list: a long list in a big library took seconds.
                let mut at: std::collections::HashMap<&str, u32> =
                    keys.iter().map(|k| (k.as_str(), u32::MAX)).collect();
                for (i, e) in self.entries.iter().enumerate() {
                    if let Some(slot) = at.get_mut(&*key_of(e))
                        && *slot == u32::MAX
                    {
                        *slot = i as u32;
                    }
                }
                keys.iter().filter_map(|k| at.get(k.as_str()).copied().filter(|&i| i != u32::MAX)).collect()
            }
            Shelf::Folder(f) => {
                let name = self.folders().get(f).map(|n| n.to_string()).unwrap_or_default();
                (s..n).filter(|&i| *self.entries[i as usize].folder == *name).collect()
            }
        };
        let lead = self.lead();
        let f = self.filters;
        let near = f32::from(NEAR_BPM[usize::from(self.near_bpm).min(NEAR_BPM.len() - 1)]) / 100.0;
        let min_stars = self.min_stars.max(1);
        let (meta, store, entries) = (&self.meta, &self.store, &self.entries);
        let keep = |i: u32| {
            let m = meta.get(i as usize).copied().flatten();
            let saved = || store.get(&key_of(&entries[i as usize])).unwrap_or_default();
            (f & 1 == 0 || lead.0.zip(m.map(|m| m.bpm)).is_some_and(|(b, t)| t > 0.0 && (t / b - 1.0).abs() <= near))
                && (f & 2 == 0 || lead.1.zip(m.and_then(|m| m.key)).is_some_and(|(a, b)| a.mixes(b)))
                && (f & 4 == 0 || saved().rating >= min_stars)
                && (f & 8 == 0 || saved().colour > 0)
        };
        // A genre's name finds its tracks too: "laiko", "drill".
        let folded = library::fold(q);
        let by_genre: std::collections::HashSet<&str> = if folded.trim().chars().count() >= 3 {
            self.genres
                .iter()
                .filter(|(name, _)| !name.is_empty() && library::fold(name).contains(folded.trim()))
                .flat_map(|(_, keys)| keys.iter().map(String::as_str))
                .collect()
        } else {
            Default::default()
        };
        let entries = &self.entries;
        let query = library::Query::new(q);
        self.shown = order
            .into_iter()
            .filter(|&i| {
                let e = &entries[i as usize];
                keep(i) && (query.matches(e) || by_genre.contains(&*key_of(e)))
            })
            .collect();
        if !matches!(self.shelf, Shelf::History | Shelf::Playlist(_)) || self.sort.0 != library::Column::Index {
            self.resort();
        }
        self.list_rows_again();
    }

    /// The playlist's rows with its online songs among them, in its order; none for other pages or another order.
    fn list_rows_again(&mut self) {
        self.list_rows.clear();
        let Shelf::Playlist(p) = self.shelf else { return };
        let Some(keys) = self.playlists.get(p).map(|l| &l.1) else { return };
        if !keys.iter().any(|k| k.starts_with("net:")) {
            return;
        }
        let entries = &self.entries;
        let in_order = list_rows(keys, &self.shown, |i| entry_key(&entries[i as usize]), &self.net_songs, &self.query);
        if self.sort.0 == library::Column::Index {
            self.list_rows = in_order;
            return;
        }
        // Sorted, the online songs go among the others by what was kept of them; by what they lack, after.
        let (meta, net) = (&self.meta, &self.net_songs);
        let shown = self.shown.iter().map(|&i| ListRow::Song(i));
        let mut rows: Vec<ListRow> =
            shown.chain(in_order.into_iter().filter(|r| matches!(r, ListRow::Net(_)))).collect();
        let sort = self.sort;
        let field = |n: u32, f: usize| net.get(n as usize).and_then(|k| k.1.get(f)).map_or("", String::as_str);
        let secs = |r: &ListRow| match *r {
            ListRow::Song(i) => meta.get(i as usize).copied().flatten().map_or(f32::MAX, |m| m.secs),
            ListRow::Net(n) => field(n, 2).parse::<f32>().ok().filter(|s| *s > 0.0).unwrap_or(f32::MAX),
        };
        let text = |r: &ListRow, artist: bool| match *r {
            ListRow::Song(i) => {
                let e = &entries[i as usize];
                if artist { e.artist.to_lowercase() } else { e.title.to_lowercase() }
            }
            ListRow::Net(n) => field(n, usize::from(artist)).to_lowercase(),
        };
        rows.sort_by(|a, b| {
            use library::Column as C;
            let o = match sort.0 {
                C::Title => text(a, false).cmp(&text(b, false)),
                C::Artist => text(a, true).cmp(&text(b, true)),
                C::Time => secs(a).total_cmp(&secs(b)),
                // Ordered by what only the library's songs have, they keep their order, the online ones after.
                _ => return matches!(a, ListRow::Net(_)).cmp(&matches!(b, ListRow::Net(_))),
            };
            if sort.1 { o } else { o.reverse() }
        });
        self.list_rows = rows;
    }

    /// Whether the playlist shown can have its songs moved by hand: in its own order, nothing searched.
    pub fn playlist_movable(&self) -> bool {
        self.view == View::Lib
            && self.listen_list
            && matches!(self.shelf, Shelf::Playlist(_))
            && self.sort.0 == library::Column::Index
            && self.query.trim().is_empty()
    }

    /// The key the playlist row `r` is kept by.
    fn row_key(&self, r: ListRow) -> Option<String> {
        match r {
            ListRow::Song(i) => self.entries.get(i as usize).map(entry_key),
            ListRow::Net(n) => self.net_songs.get(n as usize).map(|k| k.0.clone()),
        }
    }

    /// Carries the playlist's row `n` by its handle to `y`; near the list's ends the list scrolls on under it.
    fn carry_list_row(&mut self, n: usize, y: f32) {
        if !self.playlist_movable() {
            return;
        }
        self.list_held = Some((self.list_held.map_or(n, |h| h.0), y));
        let a = self.library;
        let by = if y < a.y + 30.0 + self.row_h * 0.5 {
            -8.0
        } else if y > a.y + a.h - self.row_h * 0.5 {
            8.0
        } else {
            return;
        };
        let most = self.listen.scroll[crate::listen::SCROLL_LIBRARY].max;
        self.scroll = (self.scroll + by).clamp(0.0, most.max(0.0));
    }

    /// The row a playlist's song carried with the finger at `y` would go to.
    pub fn list_slot(&self, y: f32) -> usize {
        let row = ((y - self.library.y - 30.0 + self.scroll) / self.row_h.max(1.0) - 0.5).round().max(0.0) as usize;
        row.min(self.listen_rows().saturating_sub(1))
    }

    /// Moves the playlist shown's row `from` to `to`, saving its new order.
    fn playlist_move(&mut self, from: usize, to: usize) {
        let Shelf::Playlist(p) = self.shelf else { return };
        let shown: Vec<String> =
            (0..self.listen_rows()).filter_map(|n| self.listen_row(n)).filter_map(|r| self.row_key(r)).collect();
        let Some(list) = self.playlists.get_mut(p) else { return };
        let Some(order) = moved(&list.1, &shown, from, to) else { return };
        list.1 = order;
        crate::store::save_playlists(&self.playlists);
        crate::log::note(&format!("a song of a playlist moved from row {from} to row {to}"));
        let q = std::mem::take(&mut self.query);
        self.search(q);
    }

    /// Plays the playlist shown from its first row, or shuffled, its online songs in their places: the rows after
    /// the first are lined up next, as songs asked for next are.
    fn list_play(&mut self, shuffled: bool) {
        use crate::listen::Up;
        let n = self.list_rows.len();
        if n == 0 {
            return;
        }
        let order: Vec<ListRow> = if shuffled {
            let stride = crate::listen::Player::stride(n);
            let start = stride * 7 % n;
            (0..n).map(|k| self.list_rows[(start + k * stride) % n]).collect()
        } else {
            self.list_rows.clone()
        };
        self.listen.shuffle = None;
        let ups: Vec<Up> = order[1..]
            .iter()
            .filter_map(|r| match *r {
                ListRow::Song(i) => self.up_track(i),
                ListRow::Net(k) => self.net_songs.get(k as usize).and_then(net_hit).map(|(h, sv)| Up::Hit(h, sv)),
            })
            .collect();
        match order[0] {
            ListRow::Song(i) => self.listen_play(i as usize),
            ListRow::Net(k) => self.listen_net(k as usize),
        }
        crate::log::note(&format!(
            "the playlist plays{}: {} songs lined up after the first",
            if shuffled { " shuffled" } else { "" },
            ups.len()
        ));
        let mut ups = ups;
        ups.append(&mut self.listen.up_next);
        self.listen.up_next = ups;
    }

    /// The song on row `n` of the player's library page.
    pub fn listen_row(&self, n: usize) -> Option<ListRow> {
        if self.list_rows.is_empty() {
            self.shown.get(n).map(|&i| ListRow::Song(i))
        } else {
            self.list_rows.get(n).copied()
        }
    }

    /// How many rows the player's library page has.
    pub fn listen_rows(&self) -> usize {
        if self.list_rows.is_empty() { self.shown.len() } else { self.list_rows.len() }
    }

    /// What touching the row `r` is.
    fn row_target(r: ListRow) -> Target {
        match r {
            ListRow::Song(i) => Target::ListenSong(i),
            ListRow::Net(n) => Target::ListenNet(n as u16),
        }
    }

    /// Plays the online song kept on a playlist as `n` of `net_songs`, as one asked for next is played.
    fn listen_net(&mut self, n: usize) {
        let Some((h, sv)) = self.net_songs.get(n).and_then(net_hit) else { return };
        crate::log::note(&format!("tap on \"{}\": played from a playlist, from {}", h.title, sv.title()));
        self.listen_up(crate::listen::Up::Hit(h, sv), None);
    }

    /// Keeps what the online song `what` shows as, for its row on a playlist it is put on.
    fn keep_net_song(&mut self, key: &str, what: Target) {
        let Target::ListenOnline(shelf, n) = what else { return };
        let Some(h) = self.listen.online.songs(shelf).get(usize::from(n)) else { return };
        if self.net_songs.iter().any(|s| s.0 == key) {
            return;
        }
        let time = if h.seconds > 0 { crate::sugar::mmss(h.seconds as f32) } else { String::new() };
        let fields = vec![h.title.clone(), h.artist.clone(), h.seconds.to_string(), h.art.clone(), time];
        self.net_songs.push((key.to_owned(), fields));
        crate::store::save_net_songs(&self.net_songs);
    }

    /// The tempo and key the library's chips match against: the playing deck's, else the first loaded one's.
    fn lead(&self) -> (Option<f32>, Option<sugar_analysis::Key>) {
        let playing =
            (0..self.decks.len()).find(|&d| self.telemetry.decks[d].playing && self.decks[d].loaded.is_some());
        let d = playing.or_else(|| self.decks.iter().position(|d| d.loaded.is_some()));
        let Some(l) = d.and_then(|d| self.decks[d].loaded.as_ref()) else { return (None, None) };
        (l.grid.map(|g| g.bpm as f32).filter(|&b| b > 0.0), l.key)
    }

    /// The library's folders, sorted, each once.
    /// Whether decks C and D are in use, each behind the deck on its side.
    pub fn four(&self) -> bool {
        self.settings.on(crate::settings::Opt::FourDecks)
    }

    /// The deck shown on each side: A and B, or with four decks whichever of each pair is forward.
    pub fn fore(&self) -> [usize; 2] {
        let four = self.four();
        [usize::from(four && self.layer[0]) * 2, 1 + usize::from(four && self.layer[1]) * 2]
    }

    fn check_health(&mut self) {
        let tracks = &self.entries[SAMPLES.len().min(self.entries.len())..];
        let keys = self.playlists.iter().chain(&self.tags).flat_map(|(_, k)| k.iter().map(String::as_str));
        self.health = library::health(tracks, keys, entry_key);
    }

    /// The entries that are mixes recorded here.
    fn recorded(&self) -> Vec<u32> {
        let Some(dir) = library::recordings_dir() else { return Vec::new() };
        let from = SAMPLES.len().min(self.entries.len());
        let mix = |e: &library::Entry| matches!(&e.source, Source::File(p) if p.starts_with(&dir));
        (from..self.entries.len()).filter(|&i| mix(&self.entries[i])).map(|i| i as u32).collect()
    }

    /// How large track `i`'s file is: the disk is asked once for a track, not every frame its info is shown.
    pub fn file_size(&self, i: usize) -> Option<u64> {
        if let Some((at, rev, size)) = self.sized.get()
            && (at, rev) == (i, self.lib_rev)
        {
            return size;
        }
        let size = match &self.entries.get(i)?.source {
            Source::File(p) => std::fs::metadata(p).ok().map(|m| m.len()),
            Source::Sample(_) => None,
        };
        self.sized.set(Some((i, self.lib_rev, size)));
        size
    }

    /// How many tracks sit at each stage, and the folders: made again only once the collection or a mark changed.
    pub fn tallies(&mut self) -> ([usize; 3], Arc<[String]>) {
        let at = (self.lib_rev, self.store.rev);
        match &self.tallies {
            Some(t) if t.at == at => (t.stages, t.folders.clone()),
            _ => {
                let folders: Arc<[String]> = self.folders().into_iter().map(str::to_string).collect();
                let stages = self.stage_counts();
                self.tallies = Some(Tallies { at, stages, folders: folders.clone() });
                (stages, folders)
            }
        }
    }

    pub fn folders(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self.entries[SAMPLES.len().min(self.entries.len())..]
            .iter()
            .map(|e| &*e.folder)
            .filter(|f| !f.is_empty())
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    pub fn typing(&self) -> bool {
        self.naming.is_some()
            || self.editor.as_ref().is_some_and(|e| e.typing.is_some())
            || self.search_focus
            || self.browser.is_some()
            || self.hub_typing()
            || self.listen_typing()
            || self.view == View::Prepare && self.prepare.find.typing.is_some()
            || self.light_typing()
            || self.create_typing()
    }

    /// Whether what is typed goes to a field of the Lighting tab.
    fn light_typing(&self) -> bool {
        self.view == View::Light && self.lights.typing.is_some()
    }

    /// Whether what is typed goes to the player's search.
    fn listen_typing(&self) -> bool {
        self.view == View::Lib && (self.listen.typing && self.listen_tab == LISTEN_SEARCH || self.film_finding())
    }

    /// Whether the search over the full-screen video is open.
    pub fn film_finding(&self) -> bool {
        self.listen.film_find.is_some_and(|f| f.0)
    }

    /// Opens or closes the search over the full-screen video; the video, its words and related songs stay.
    pub(crate) fn film_find(&mut self, open: bool) {
        if open == self.film_finding() || open && !self.listen.film_whole {
            return;
        }
        let now = std::time::Instant::now();
        self.listen.film_find = Some((open, now));
        self.listen.film_woke = Some(now);
        // Opened, the phone's keyboard comes up on its words with the caret at their end.
        if open {
            self.caret = crate::edit::Caret::end(&self.listen.words);
            self.typed_rev += 1;
            self.keys_asked = true;
        }
        crate::log::note(if open { "the search over full screen opens" } else { "the search over full screen closes" });
    }

    fn hub_typing(&self) -> bool {
        self.streaming() && self.hub.focus
    }

    /// Whether the streaming hub is what the browser shows: its own view, or
    /// in the browser under the decks.
    /// The audio's dropouts since the start and its slowest callback lately (see [`Control::audio_health`]).
    pub fn audio_health(&self) -> Option<(u32, u32)> {
        self.control.as_ref().map(Control::audio_health)
    }

    pub fn audio_core(&self) -> Option<usize> {
        self.control.as_ref().and_then(Control::audio_core)
    }

    pub fn audio_work(&self) -> [f64; 3] {
        self.control.as_ref().map(Control::audio_work).unwrap_or_default()
    }

    pub fn take_slowest(&self) -> (f64, Option<usize>) {
        self.control.as_ref().map_or((0.0, None), Control::take_slowest)
    }

    pub fn keylocked(&self) -> Vec<(usize, f64)> {
        self.control.as_ref().map(Control::keylocked).unwrap_or_default()
    }

    pub fn dropout_causes(&self) -> [u32; 3] {
        self.control.as_ref().map(Control::dropout_causes).unwrap_or_default()
    }

    pub fn streaming(&self) -> bool {
        self.view == View::Stream || (self.view == View::Dj && self.lib_hub)
    }

    pub fn type_text(&mut self, text: &str) {
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        let field = self.field();
        if field == Field::Query && !self.search_focus {
            // Typed with no field touched, a DJ's keys search the library from its end.
            self.caret = crate::edit::Caret::end(&self.query);
        }
        let mut c = self.caret;
        crate::edit::insert(self.field_text(field), &mut c, &text);
        self.caret = c;
        self.field_changed(field);
    }

    /// The text field typed into now; the library's search when none is.
    fn field(&self) -> Field {
        if self.editor.as_ref().is_some_and(|e| e.typing.is_some()) {
            Field::Ed
        } else if self.naming.is_some() {
            Field::Name
        } else if self.hub_typing() {
            Field::Hub
        } else if self.listen_typing() {
            Field::Listen
        } else if self.view == View::Prepare {
            Field::Prep
        } else if self.light_typing() {
            Field::Light
        } else if self.create_typing() {
            Field::Create
        } else {
            Field::Query
        }
    }

    fn field_text(&mut self, f: Field) -> &mut String {
        match f {
            Field::Name => &mut self.name_buf,
            Field::Ed => match &mut self.editor {
                Some(e) => &mut e.text,
                None => &mut self.name_buf,
            },
            Field::Hub => &mut self.hub.query,
            Field::Listen => &mut self.listen.words,
            Field::Query => &mut self.query,
            Field::Prep => self.prepare.find.text_mut(),
            Field::Light => &mut self.lights.text,
            Field::Create => &mut self.create.find,
        }
    }

    /// What follows a change to a field's words: a search again, a name kept short.
    fn field_changed(&mut self, f: Field) {
        match f {
            Field::Name => {
                if let Some((cut, _)) = self.name_buf.char_indices().nth(NAME_MAX) {
                    self.name_buf.truncate(cut);
                }
            }
            Field::Hub | Field::Ed | Field::Create => {}
            Field::Listen => self.listen.type_words(|_| {}),
            Field::Prep => self.prepare.find.typed(),
            Field::Light => self.lights.typed(),
            Field::Query => {
                let q = std::mem::take(&mut self.query);
                self.search(q);
                if !self.list_typing && self.view != View::Games {
                    self.find.typed(std::time::Instant::now());
                }
            }
        }
        let text = self.field_text(f).clone();
        self.caret.clamp(&text);
        self.typed_rev += 1;
    }

    /// The words of the field typed into, and where its chosen stretch starts and its caret is, in characters.
    pub fn typed(&self) -> (String, usize, usize) {
        let text = match self.field() {
            Field::Name => &self.name_buf,
            Field::Ed => self.editor.as_ref().map_or(&self.name_buf, |e| &e.text),
            Field::Hub => &self.hub.query,
            Field::Listen => &self.listen.words,
            Field::Query => &self.query,
            Field::Prep => self.prepare.find.text(),
            Field::Light => &self.lights.text,
            Field::Create => &self.create.find,
        };
        (text.clone(), self.caret.anchor, self.caret.at)
    }

    /// The words and caret as the phone's keyboard left them.
    pub fn set_typed(&mut self, text: &str, anchor: usize, at: usize) {
        let f = self.field();
        if *self.field_text(f) != text {
            text.clone_into(self.field_text(f));
            self.field_changed(f);
        }
        self.caret = crate::edit::Caret { at, anchor };
        self.caret.clamp(text);
    }

    /// Moves the caret to the character edge nearest `x` in the field shown; `extend` keeps where the stretch
    /// chosen began.
    fn caret_to(&mut self, x: f32, extend: bool) {
        let Some((i, _)) = self.field_xs.iter().enumerate().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
        else {
            return;
        };
        self.caret.at = self.field_from + i;
        if !extend {
            self.caret.anchor = self.caret.at;
        }
        self.typed_rev += 1;
    }

    pub fn key(&mut self, key: Key, mods: Mods) {
        if self.typing() && self.binding.is_none() {
            let f = self.field();
            let mut c = self.caret;
            if let Some(changed) = crate::edit::key(self.field_text(f), &mut c, key, mods) {
                self.caret = c;
                if changed {
                    self.field_changed(f);
                } else {
                    self.typed_rev += 1;
                }
                return;
            }
            // A character typed in a field types, whatever deck key sits there.
            if let (Key::Char(c), false) = (key, mods.ctrl) {
                self.type_text(c.encode_utf8(&mut [0; 4]));
                return;
            }
        }
        self.key_press(key, mods);
        self.remember();
    }

    /// A key let go: ends what it started, whatever modifier went up first.
    pub fn key_up(&mut self, key: Key) {
        let Key::Char(c) = key else { return };
        let c = unshift(c).to_ascii_lowercase();
        while let Some(i) = self.held_keys.iter().position(|h| h.0 == c) {
            let (_, h) = self.held_keys.swap_remove(i);
            self.let_go(h);
        }
    }

    /// The window lost the keyboard: every key held ends as if let go.
    pub fn keys_released(&mut self) {
        for (_, h) in std::mem::take(&mut self.held_keys) {
            self.let_go(h);
        }
    }

    fn let_go(&mut self, h: Held) {
        match h {
            Held::Key => {}
            Held::Cue(d) => self.end_preview(d),
            Held::Bend(d) => self.send(Command::Nudge(d, 0.0)),
            Held::Censor(d, slip) => {
                self.decks[d].reverse = false;
                self.send(Command::Reverse(d, false));
                self.decks[d].slip = slip;
                self.send(Command::Slip(d, slip));
            }
        }
    }

    /// Lets go of a CUE held in Hold mode: back to the cue, stopped.
    fn end_preview(&mut self, d: usize) {
        if std::mem::take(&mut self.decks[d].previewing) {
            self.send(Command::Play(d, false));
            self.send(Command::Seek(d, self.decks[d].cue));
        }
    }

    /// Quits, after asking where a slip would cost a set: on a phone, where Back is a swipe from the edge, and
    /// anywhere while a deck plays.
    pub fn ask_quit(&mut self) {
        let playing = self.telemetry.decks.iter().any(|d| d.playing);
        if quit_asks(cfg!(any(target_os = "android", target_os = "ios")), playing) {
            self.quit_ask = true;
        } else {
            self.quit = true;
        }
    }

    /// Closes the topmost menu or sheet; false when nothing was open.
    pub fn dismiss(&mut self) -> bool {
        if std::mem::take(&mut self.quit_ask) {
            return true;
        }
        // Over full screen Back closes a song's menu held open on the search, then the search.
        if self.film_finding() {
            if self.listen.menu.take().is_none() {
                self.film_find(false);
            }
            return true;
        }
        if self.pref_menu.take().is_some() || self.page_menu.take().is_some() {
            return true;
        }
        if self.picker.is_none() && self.wins.close_top() {
            return true;
        }
        if self.prefs.is_some() || self.app_menu {
            self.binding = None;
            self.prefs = None;
            self.app_menu = false;
            self.submenu = None;
            return true;
        }
        let open = self.track_menu.is_some()
            || self.column_menu
            || self.order_menu
            || self.channel_menu
            || self.mix_menu.is_some()
            || self.chip_menu.is_some()
            || self.tag_menu.is_some()
            || self.fx_menu.is_some()
            || self.fx_edit.is_some()
            || self.list_menu.is_some()
            || self.cue_menu.is_some()
            || self.grid_menu.is_some()
            || self.picker.is_some();
        self.track_menu = None;
        self.column_menu = false;
        self.order_menu = false;
        self.channel_menu = false;
        self.mix_menu = None;
        self.chip_menu = None;
        self.tag_menu = None;
        self.fx_menu = None;
        self.fx_edit = None;
        self.list_menu = None;
        self.cue_menu = None;
        self.grid_menu = None;
        self.picker = None;
        self.submenu = None;
        // With nothing else open, Back closes what plays next, then the page of the song playing.
        if !open && self.view == View::Lib {
            if std::mem::take(&mut self.listen.online.alike.open) {
                return true;
            }
            if self.listen.film_whole && std::mem::take(&mut self.listen_film) {
                crate::log::note("full screen of the music video left by Back");
                return true;
            }
            if std::mem::take(&mut self.listen.queue) || std::mem::take(self.song_page()) {
                return true;
            }
            if self.listen.online.page().is_none() {
                return false;
            }
            self.listen_back();
            return true;
        }
        open
    }

    /// Keeps the side panel and its tab for the next start: 0 is closed, else the tab plus one.
    fn save_panels(&mut self) {
        let v = if self.side_panel { self.side_tab + 1 } else { 0 };
        self.settings.set(crate::settings::Opt::SidePanel, v);
    }

    /// A right click: what holding there would open.
    pub fn context(&mut self, x: f32, y: f32) {
        let target = self.hit(x, y);
        // The song's page or the music video holding the screen opens no menu: there a right click goes Back.
        if matches!(target, Some(Target::ListenSheet | Target::ListenFilmWake)) {
            self.dismiss();
            return;
        }
        let now = crate::clock::now();
        let at = now.checked_sub(std::time::Duration::from_millis(LONG_PRESS_MS as u64)).unwrap_or(now);
        self.drags.push(Drag { id: CONTEXT, target, start: (x, y), last: (x, y), moved: false, at });
        self.holds();
        self.drags.retain(|d| d.id != CONTEXT);
        if let Some((what, CONTEXT, at)) = self.carry {
            self.carry = None;
            self.put_down(what, false, at);
        }
    }

    /// Closes the list open on the player's Lists page, back to all of them and the library whole.
    pub(crate) fn close_listen_list(&mut self) {
        self.listen_list = false;
        self.shelf = Shelf::Tracks;
        let q = std::mem::take(&mut self.query);
        self.search(q);
    }

    /// Ends typing a playlist's name, keeping it unless cancelled or left empty.
    fn end_naming(&mut self, keep: bool) {
        let Some(what) = self.naming.take() else { return };
        let name = std::mem::take(&mut self.name_buf);
        let name = name.trim();
        let mix = self.naming_mix.take();
        let note = std::mem::take(&mut self.naming_note);
        let artist = std::mem::take(&mut self.naming_artist);
        if let Some(i) = self.naming_singer.take() {
            if keep && !name.is_empty() {
                self.karaoke_named(i, name);
            }
            return;
        }
        if let Some(field) = self.naming_track.take() {
            if keep {
                let name = name.to_string();
                self.track_typed(field, &name);
            }
            return;
        }
        if std::mem::take(&mut self.naming_lastfm) {
            if keep && !name.is_empty() {
                crate::flow::history::set_lastfm_user(name);
            }
            return;
        }
        if !keep || name.is_empty() {
            return;
        }
        if let Some(i) = mix {
            if artist {
                self.prepare.mix.artist(name);
            } else if note {
                self.prepare.mix.note(i, name);
            } else {
                self.prepare.mix.rename(i, name);
            }
            return;
        }
        match what {
            Shelf::Playlist(n) if n < self.playlists.len() => {
                self.playlists[n].0 = name.to_string();
                crate::store::save_playlists(&self.playlists);
            }
            Shelf::Tag(n) if n < self.tags.len() => {
                self.tags[n].0 = name.to_string();
                crate::store::save_tags(&self.tags);
            }
            _ => {}
        }
    }

    fn key_press(&mut self, key: Key, m: Mods) {
        // In a text field the space bar types a space, whatever else it does.
        if key == Key::Space && self.typing() && !m.ctrl && self.binding.is_none() {
            self.type_text(" ");
            return;
        }
        if !self.typing() && (self.prepare_key(key, m) || self.create_key(key, m)) {
            return;
        }
        if let Some(e) = &mut self.editor {
            match key {
                Key::Enter if e.typing.is_some() => e.typed_end(true),
                Key::Escape if e.typing.is_some() => e.typed_end(false),
                Key::Backspace if e.typing.is_some() => {
                    e.text.pop();
                }
                Key::Escape => self.close_editor(),
                _ => {}
            }
            return;
        }
        if self.naming.is_some() {
            match key {
                Key::Enter => self.end_naming(true),
                Key::Escape => self.end_naming(false),
                Key::Backspace => {
                    self.name_buf.pop();
                }
                _ => {}
            }
            return;
        }
        if let Some(action) = self.binding.take() {
            if let (Key::Char(c), false) = (key, m.ctrl) {
                crate::settings::rebind(&mut self.binds, action, unshift(c).to_ascii_lowercase());
                crate::store::save_keys(&self.binds);
            }
            return;
        }
        if key == Key::Escape && self.dismiss() {
            return;
        }
        // On a phone Escape is Back, and Back with nothing left to close is the way out.
        if key == Key::Escape && cfg!(target_os = "android") {
            self.ask_quit();
            return;
        }
        // Over full screen the search takes every key: Ctrl+S closes it, and nothing else of the player's acts.
        if self.film_finding() {
            match key {
                Key::Char(c) if m.ctrl && unshift(c).eq_ignore_ascii_case(&'s') => self.film_find(false),
                Key::Enter => self.listen_find(),
                _ => {}
            }
            return;
        }
        if m.ctrl {
            self.shortcut(key, m);
            return;
        }
        if self.hub_typing() {
            match key {
                Key::Backspace => {
                    self.hub.query.pop();
                }
                Key::Escape => self.hub.focus = false,
                Key::Enter => {
                    self.hub.focus = false;
                    self.hub_pick = None;
                    self.hub.search();
                }
                _ => {}
            }
            return;
        }
        if self.light_typing() {
            match key {
                Key::Backspace => {
                    self.lights.text.pop();
                    self.lights.typed();
                    self.caret = crate::edit::Caret::end(&self.lights.text);
                }
                Key::Escape => self.lights.typed_end(false),
                Key::Enter => self.lights.typed_end(true),
                _ => {}
            }
            return;
        }
        if self.create_typing() {
            match key {
                Key::Backspace => {
                    self.create.find.pop();
                    self.caret = crate::edit::Caret::end(&self.create.find);
                }
                Key::Escape | Key::Enter => self.create.finding = false,
                _ => {}
            }
            return;
        }
        if self.listen_typing() {
            match key {
                Key::Backspace => self.listen.type_words(|w| {
                    w.pop();
                }),
                Key::Escape => self.listen.typing = false,
                Key::Enter => {
                    self.listen.typing = false;
                    self.listen_find();
                }
                _ => {}
            }
            return;
        }
        match key {
            Key::Backspace => {
                let mut q = std::mem::take(&mut self.query);
                q.pop();
                self.search(q);
            }
            Key::Escape => {
                self.search_focus = false;
                self.browser = None;
                self.search(String::new());
            }
            Key::Enter => {
                let deck = self.browser.take().unwrap_or(self.focus);
                self.load_pick(deck);
            }
            Key::Left | Key::Right if self.view == View::Lib && !m.shift => {
                self.listen_seek(if key == Key::Right { 5.0 } else { -5.0 });
            }
            Key::Up => self.select_by(-1),
            Key::Down => self.select_by(1),
            Key::PageUp => self.select_by(-10),
            Key::PageDown => self.select_by(10),
            Key::Home => self.select_by(isize::MIN / 2),
            Key::End => self.select_by(isize::MAX / 2),
            Key::Left | Key::Right if m.shift => {
                let d = self.fore()[usize::from(key == Key::Right)];
                if m.alt {
                    self.press(Target::Eject(d), 0.0, 0.0);
                } else {
                    self.load_pick(d);
                }
            }
            Key::Tab => self.next_view(if m.shift { -1 } else { 1 }),
            // In the player the space bar plays and pauses, as in every player; from the decks it goes there.
            Key::Space if self.view == View::Lib => self.listen_toggle(),
            Key::Space => self.press(Target::View(View::Lib), 0.0, 0.0),
            Key::PlayPause if self.view == View::Lib => self.listen_toggle(),
            Key::NextTrack if self.view == View::Lib => self.listen_next(),
            Key::PrevTrack if self.view == View::Lib => self.listen_prev(false),
            Key::F(n) => self.function_key(n, m),
            Key::Char(c) if unshift(c) == '/' && (m.shift || c == '?') => {
                self.press(Target::Prefs(KEYS_PAGE), 0.0, 0.0)
            }
            // The player is no deck: a letter typed there with no field to take it must never load or skip a song.
            Key::Char(c) if self.view == View::Lib => {
                if m.alt || !self.player_key(c) {
                    crate::log::note(&format!("keyboard: {c:?} is no key of the player's: left alone"));
                }
            }
            Key::Char(c) => self.deck_key(c, m),
            Key::Delete | Key::Left | Key::Right | Key::PlayPause | Key::NextTrack | Key::PrevTrack => {}
        }
    }

    /// Ctrl shortcuts, as the desktop menus name them.
    fn shortcut(&mut self, key: Key, m: Mods) {
        let Key::Char(c) = key else {
            match key {
                Key::Tab => self.next_view(if m.shift { -1 } else { 1 }),
                Key::Left if self.view == View::Lib => self.listen_prev(false),
                Key::Right if self.view == View::Lib => self.listen_next(),
                _ => {}
            }
            return;
        };
        match unshift(c) {
            n @ ('1'..='4' | '6' | '7' | '8' | '9') if m.shift && !m.alt => {
                let n = n as usize - '1' as usize;
                let d = self.fore()[usize::from(n > 4)];
                self.decks[d].cues[n % 5] = None;
                self.decks[d].cue_ends[n % 5] = None;
            }
            'f' => {
                self.press(Target::View(View::Lib), 0.0, 0.0);
                self.search_focus = true;
            }
            'n' => self.press(Target::NewPlaylist, 0.0, 0.0),
            's' if self.view == View::Lib && self.listen.film_whole => self.film_find(true),
            'r' => self.press(Target::Record, 0.0, 0.0),
            'o' => self.load_pick(usize::from(m.shift)),
            ',' => self.press(Target::Prefs(0), 0.0, 0.0),
            '=' | '+' => self.press(Target::WaveZoom(1), 0.0, 0.0),
            '-' => self.press(Target::WaveZoom(-1), 0.0, 0.0),
            '0' if m.alt => self.press(Target::View(View::Games), 0.0, 0.0),
            '0' => self.press(Target::WaveZoom(0), 0.0, 0.0),
            n @ '1'..='9' if m.alt => {
                const VIEWS: [View; 9] = [
                    View::Dj,
                    View::Wave,
                    View::Lib,
                    View::Fx,
                    View::Stream,
                    View::Ctl,
                    View::Prepare,
                    View::Light,
                    View::Create,
                ];
                self.press(Target::View(VIEWS[n as usize - '1' as usize]), 0.0, 0.0);
            }
            '5' => self.press(Target::ToggleFx, 0.0, 0.0),
            'q' => self.ask_quit(),
            _ => {}
        }
    }

    /// The player's own keys, as the players people know have them; false for a key that is not one.
    fn player_key(&mut self, c: char) -> bool {
        match unshift(c) {
            'k' => self.listen_toggle(),
            'j' => self.listen_seek(-10.0),
            'l' => self.listen_seek(10.0),
            'c' => self.press(Target::ListenWords, 0.0, 0.0),
            'f' => self.press(Target::ListenFilm, 0.0, 0.0),
            _ => return false,
        }
        true
    }

    /// Moves the song the player plays on by `secs`, back where negative.
    fn listen_seek(&mut self, secs: f64) {
        let Some(d) = self.listen_live() else { return };
        let Some(l) = &self.decks[d].loaded else { return };
        let at = (self.telemetry.decks[d].position + secs * f64::from(l.rate)).clamp(0.0, l.frames as f64);
        self.send(Command::Seek(d, at));
        self.telemetry.decks[d].position = at;
        self.flow_progress_from(d);
    }

    /// The movable keys, each with its Shift action; Alt reaches hot cues 5 to 8 and small tempo steps.
    fn deck_key(&mut self, c: char, m: Mods) {
        let shift = m.shift || unshift(c) != c;
        let c = unshift(c).to_ascii_lowercase();
        // A key held down repeats on some keyboards and systems: it acts once until let go.
        if self.held_keys.iter().any(|h| h.0 == c) {
            return;
        }
        let Some(a) = crate::settings::resolve(&self.binds, c).and_then(keymap) else { return };
        use KeyAct as A;
        let held = match a.on_fore(self.fore()) {
            A::Play(d) if shift => {
                let at = self.telemetry.decks[d].position;
                self.decks[d].cue = self.decks[d].snap(at);
                Held::Key
            }
            A::Cue(d) if shift => {
                self.send(Command::Play(d, false));
                self.send(Command::Seek(d, self.decks[d].cue));
                Held::Key
            }
            A::Cue(d) => {
                self.pointer_target(Target::Cue(d));
                Held::Cue(d)
            }
            A::HotCue(d, p) => {
                let p = p + 4 * usize::from(m.alt);
                if shift {
                    self.decks[d].cues[p] = None;
                    self.decks[d].cue_ends[p] = None;
                } else {
                    self.focus = d;
                    self.hotcue(d, p);
                }
                Held::Key
            }
            A::Jump(d, dir) if shift => {
                self.beat_jump(d, f64::from(dir));
                Held::Key
            }
            A::LoopOut(d) if shift => {
                self.auto_loop(d, 4);
                Held::Key
            }
            A::Bend(d, dir) if shift || m.alt => {
                self.tempo_step(d, f64::from(dir), m.alt);
                Held::Key
            }
            A::Bend(d, dir) => {
                self.send(Command::Nudge(d, f64::from(dir) * NUDGE));
                Held::Bend(d)
            }
            A::Censor(d) if shift => {
                self.pointer_target(Target::Reverse(d));
                Held::Key
            }
            A::Censor(d) => {
                let slip = self.decks[d].slip;
                self.decks[d].slip = true;
                self.send(Command::Slip(d, true));
                self.decks[d].reverse = true;
                self.send(Command::Reverse(d, true));
                Held::Censor(d, slip)
            }
            A::Kill(d) => {
                self.decks[d].kills[0] = !self.decks[d].kills[0];
                self.send(Command::Kill(d, self.decks[d].kills));
                Held::Key
            }
            A::Fader(0) => {
                self.crossfader = 0.0;
                let x = self.crossfader_out();
                self.send(Command::Crossfader(x));
                Held::Key
            }
            A::Fader(by) if shift && !self.crossfader_held() => {
                self.crossfader = (self.crossfader + f32::from(by) * 0.02).clamp(-1.0, 1.0);
                let x = self.crossfader_out();
                self.send(Command::Crossfader(x));
                Held::Key
            }
            a => {
                self.pointer_target(match a {
                    A::Play(d) => Target::Play(d),
                    A::Sync(d) => Target::Sync(d),
                    A::LoopIn(d) if shift => Target::LoopSize(d, -1),
                    A::LoopIn(d) => Target::LoopIn(d),
                    A::LoopOut(d) => Target::LoopOut(d),
                    A::LoopToggle(d) if shift => Target::LoopSize(d, 1),
                    A::LoopToggle(d) => Target::LoopToggle(d),
                    A::LoopSize(d, by) => Target::LoopSize(d, by),
                    A::Jump(d, dir) => Target::Jump(d, dir),
                    A::Pfl(d) => Target::Pfl(d),
                    A::Fader(by) => Target::XfadeStep(by),
                    _ => return,
                });
                Held::Key
            }
        };
        self.held_keys.push((c, held));
    }

    /// F1 shows the keys; F4 and F9 bring deck C or D forward on their side; F5 and F10 lock the key of the left
    /// and right deck, as the keys DJs know have it; Shift+F12 starts or stops the auto mix.
    fn function_key(&mut self, n: u8, m: Mods) {
        match n {
            1 => self.press(Target::Prefs(KEYS_PAGE), 0.0, 0.0),
            4 | 9 if self.four() => self.press(Target::Layer(usize::from(n == 9)), 0.0, 0.0),
            5 | 10 => {
                let d = self.fore()[usize::from(n == 10)];
                self.press(Target::KeyLock(d), 0.0, 0.0);
            }
            12 if m.shift => self.press(Target::AutoDj, 0.0, 0.0),
            _ => {}
        }
    }

    /// A permanent tempo step on deck `d`, down or up by `dir`; `small` steps are a tenth as large.
    fn tempo_step(&mut self, d: usize, dir: f64, small: bool) {
        let range = self.settings.rate_range();
        let r = (f64::from(self.decks[d].rate) + dir * RATE_STEP[usize::from(small)] / range).clamp(-1.0, 1.0);
        self.decks[d].rate = r as f32;
        self.send(Command::Rate(d, r * range));
    }

    /// A deck's filter knob and how much of its effects is heard.
    fn xy_set(&mut self, d: usize, filter: f32, mix: f32) {
        self.decks[d].knobs[3] = filter;
        self.send(Command::Filter(d, filter * 2.0 - 1.0));
        self.fx[d].1 = mix;
        self.send(Command::Fx(d, FxSet::Mix(mix)));
    }

    /// The pad on deck `d`. What it changes is noted first, and an effect turned on if none is, so the pad is heard.
    fn xy_deck(&mut self, d: usize, xy: (f32, f32)) {
        if self.station.before.is_none() {
            let lit = self.fx[d].0.iter().all(|slot| !slot.1);
            if lit {
                self.fx[d].0[0].1 = true;
                self.send(Command::Fx(d, FxSet::On(0, true)));
            }
            self.station.before = Some(Before { deck: d, filter: self.decks[d].knobs[3], mix: self.fx[d].1, lit });
        }
        self.xy_set(d, xy.0, xy.1);
    }

    /// The pad let go: the scene stops, and a deck the pad played goes back to how it was.
    fn xy_let_go(&mut self) {
        if self.station.on {
            self.station.on = false;
            self.send(Command::Station(Set::On(false)));
        }
        if let Some(b) = self.station.before.take() {
            self.xy_set(b.deck, b.filter, b.mix);
            if b.lit {
                self.fx[b.deck].0[0].1 = false;
                self.send(Command::Fx(b.deck, FxSet::On(0, false)));
            }
        }
    }

    /// Where deck `deck`'s track is in the library, if it is there.
    fn deck_entry(&self, deck: usize) -> Option<usize> {
        let key = entry_key(&self.decks.get(deck)?.loaded.as_ref()?.entry);
        self.entries.iter().position(|e| key_of(e) == key)
    }

    /// Loads the track `by` rows from deck `deck`'s own in the list shown (the first, with none of it there).
    fn step_deck(&mut self, deck: usize, by: isize) {
        if self.shown.is_empty() {
            return;
        }
        let here = self.deck_entry(deck).and_then(|i| self.shown.iter().position(|&s| s as usize == i));
        let at = match here {
            Some(n) => n.saturating_add_signed(by).min(self.shown.len() - 1),
            None => 0,
        };
        if here != Some(at) {
            self.load_deck(deck, self.shown[at] as usize);
        }
    }

    /// Changes what is kept of deck `deck`'s track.
    fn edit_deck_track(&mut self, deck: usize, edit: impl FnOnce(&mut crate::store::Saved)) {
        let Some(key) = self.decks.get(deck).and_then(|d| d.loaded.as_ref()).map(|l| entry_key(&l.entry)) else {
            return;
        };
        let mut saved = self.store.get(&key).unwrap_or_default();
        edit(&mut saved);
        self.store.put(&key, saved);
    }

    /// Moves the library's selection, keeping it in view.
    fn select_by(&mut self, by: isize) {
        if self.shown.is_empty() {
            return;
        }
        let now = self.selected.and_then(|i| self.shown.iter().position(|&s| s == i));
        let at = match now {
            Some(n) => n.saturating_add_signed(by).min(self.shown.len() - 1),
            None if by < 0 => self.shown.len() - 1,
            None => 0,
        };
        self.selected = Some(self.shown[at]);
        let top = at as f32 * self.row_h;
        let room = (self.library.h - 30.0).max(self.row_h);
        if top < self.scroll {
            self.scroll = top;
        } else if top + self.row_h > self.scroll + room {
            self.scroll = top + self.row_h - room;
        }
    }

    /// Steps through the library's side list: tracks, history, recordings, stages, playlists, tags, folders, genres.
    fn shelf_by(&mut self, by: isize) {
        let mut all = vec![Shelf::Tracks, Shelf::History, Shelf::Recordings];
        all.extend((1..=STAGES.len() as u8).map(Shelf::Stage));
        all.extend((0..self.playlists.len()).map(Shelf::Playlist));
        all.extend((0..self.tags.len()).map(Shelf::Tag));
        all.extend((0..self.folders().len()).map(Shelf::Folder));
        all.extend((0..self.genres.len()).map(Shelf::Genre));
        let at = all.iter().position(|s| *s == self.shelf).unwrap_or(0);
        let next = all[at.saturating_add_signed(by).min(all.len() - 1)];
        // The shelf changes on the screen in use; the player page is only reached by hand.
        self.press(Target::Shelf(next), 0.0, 0.0);
    }

    /// Steps the picked hit of the streaming list, keeping it in sight.
    fn hit_by(&mut self, by: isize) {
        let n = self.hub.hits.len();
        if n == 0 {
            return;
        }
        let at = match self.hub_pick.filter(|&i| i < n) {
            Some(i) => i.saturating_add_signed(by).min(n - 1),
            None if by < 0 => n - 1,
            None => 0,
        };
        self.hub_pick = Some(at);
        let row = crate::sugar::HUB_ROW;
        let top = at as f32 * row;
        let room = (self.hub_area.h - 8.0).max(row);
        if top < self.hub.scroll {
            self.hub.scroll = top;
        } else if top + row > self.hub.scroll + room {
            self.hub.scroll = top + row - room;
        }
    }

    /// Loads the selected track, or the first one shown.
    fn load_pick(&mut self, deck: usize) {
        if let Some(i) = self.selected.or_else(|| self.shown.first().copied()) {
            self.load_deck(deck, i as usize);
        }
    }

    fn next_view(&mut self, by: isize) {
        const ORDER: [View; 6] = [View::Dj, View::Wave, View::Lib, View::Fx, View::Stream, View::Ctl];
        let at = ORDER.iter().position(|v| *v == self.view).unwrap_or(0);
        let next = ORDER[(at as isize + by).rem_euclid(ORDER.len() as isize) as usize];
        self.press(Target::View(next), 0.0, 0.0);
    }

    /// Keeps the stream at `path` by the song's name, not the video's: `song` is what YouTube Music calls it.
    fn name(&mut self, path: &std::path::Path, song: Option<(String, String)>) {
        let key = path.to_string_lossy();
        let Some(kept) = self.streamed.iter_mut().find(|t| t.0 == *key).map(|t| &mut t.1) else { return };
        let [title, artist, service] = &mut kept[..] else { return };
        let (a, t) = crate::lyrics::known(artist, title, song);
        if a.is_empty() || t.is_empty() || t.contains(" - ") || (a == *artist && t == *title) {
            return;
        }
        crate::log::note(&format!("\"{title}\" is kept as \"{t}\" by \"{a}\""));
        let named = library::file(path.into(), &t, &a, service);
        (*title, *artist) = (t, a);
        crate::store::save_streamed(&self.streamed);
        let same = |e: &Entry| matches!(&e.source, Source::File(p) if **p == *path);
        self.lib_rev += 1;
        for e in self.entries.iter_mut().filter(|e| same(e)) {
            *e = named.clone();
        }
        for l in self.decks.iter_mut().filter_map(|d| d.loaded.as_mut()).filter(|l| same(&l.entry)) {
            l.entry = named.clone();
        }
    }

    /// The deck a song the player asked for goes to once it has come: the one asked, unless that has started
    /// playing meanwhile and the other is free. A slow load came in on the deck the player had since begun, and
    /// was turned away as "Deck 1 is playing"; the DJ's own choice of deck is kept.
    fn deck_for_handoff(&mut self, deck: usize) -> usize {
        let other = deck ^ 1;
        // The player never puts a song on a deck that plays, protected or not, and asks the engine itself: the
        // telemetry lagged a deck just started, and the engine refused the load with the protect-decks message.
        if deck > 1
            || !self.listen_drives()
            || !self.playing_now(deck)
            || self.playing_now(other)
            || self.decks[other].loading
        {
            return deck;
        }
        crate::log::note(&format!("deck {deck} began playing while its song came; it goes to deck {other}"));
        if let Some(s) = &mut self.listen_start
            && s.0 == deck
        {
            s.0 = other;
            s.1 = self.decks[other].load_number;
        }
        other
    }

    /// Whether deck `d` plays, by the engine's word where there is one.
    fn playing_now(&self, d: usize) -> bool {
        self.telemetry.decks[d].playing || self.control.as_ref().is_some_and(|c| c.playing(d))
    }

    pub fn load_deck(&mut self, deck: usize, index: usize) {
        use crate::settings::Opt;
        // The player's own song is not put on a playing deck, and the DJ is not told to stop a deck it drives.
        if deck < 2 && self.listen_drives() && self.playing_now(deck) {
            crate::log::note(&format!("the player's song was not put on deck {}, which plays", deck + 1));
            return;
        }
        if self.settings.on(Opt::Protect) && self.telemetry.decks[deck].playing {
            self.status = Some(format!("Deck {} is playing; stop it to load another track", deck + 1));
            return;
        }
        // A track loaded while the other deck plays is taken to be played with that one.
        if self.telemetry.decks[deck ^ 1].playing
            && let Some(with) = self.decks[deck ^ 1].loaded.as_ref().map(|l| entry_key(&l.entry))
            && crate::related::pair(&mut self.played, &with, &entry_key(&self.entries[index]))
        {
            crate::store::save_played(&self.played);
        }
        self.status = None;
        self.decks[deck].loading = true;
        self.decks[deck].load_number += 1;
        // Marked here, in the order asked, so a load that ends late can't take the deck's turn from a newer one.
        if let Source::File(p) = &self.entries[index].source {
            crate::lyrics::want(deck, p);
            // A song saved by an older matcher is checked again in the background.
            if p.parent().is_some_and(|d| d.ends_with("youtube_cache")) {
                if crate::stamp::stale(p) {
                    self.hub.rematch(p, Self::hit_of(&self.entries[index], p), false, deck);
                } else {
                    crate::stamp::adopt(p, &self.entries[index].title, &self.entries[index].artist);
                }
            }
            if self.settings.on(crate::settings::Opt::LyricsOnline) {
                crate::mix::learn(p, self.hub.tracklist_asker());
            }
            // The song playing and the one readied next are mapped before the rest of the library.
            crate::prepare::map::first(p);
        }
        self.load(Job::Deck(deck, self.decks[deck].load_number), index);
    }

    /// What a finger held still, or a right click, opens.
    fn holds(&mut self) {
        // Each looks for a finger held on what it wants: another finger resting elsewhere does not hide it.
        let long = |g: &Drag| !g.moved && crate::clock::elapsed(g.at).as_millis() >= LONG_PRESS_MS;
        if let Some(g) = self.drags.iter_mut().find(|g| {
            use crate::sugar::prepare::{Bx, Prep};
            long(g) && matches!(g.target, Some(Target::Prepare(Prep::Mix(_) | Prep::Item(_) | Prep::Find(Bx::Row(_)))))
        }) && let Some(Target::Prepare(t)) = g.target
        {
            g.moved = true;
            let at = g.start;
            self.prepare_hold(t, at);
        }
        if let Some(g) = self.drags.iter_mut().find(|g| long(g) && g.target.and_then(Self::hold_opens).is_some())
            && let Some(w) = g.target.and_then(Self::hold_opens)
        {
            g.moved = true;
            let at = g.start;
            // The tab is chosen as well, as a tap would.
            if let Some(t @ Target::Mode(..)) = g.target {
                self.press(t, at.0, at.1);
            }
            self.wins.open(w, at);
        }
        // Held on a field, the word under the finger is chosen.
        if let Some(g) = self
            .drags
            .iter_mut()
            .find(|g| long(g) && matches!(g.target, Some(Target::ListenField | Target::SearchFocus)))
        {
            g.moved = true;
            let x = g.start.0;
            self.caret_to(x, false);
            let (text, ..) = self.typed();
            self.caret = crate::edit::word_around(&text, self.caret.at);
        }
        if self.cue_menu.is_none()
            && let Some(g) = self.drags.iter().find(|g| {
                long(g)
                    && matches!(g.target, Some(Target::Pad(d, p)) if self.decks[d].mode == Mode::Cues && self.decks[d].cues[p].is_some())
            })
            && let Some(Target::Pad(d, p)) = g.target
        {
            self.cue_menu = Some((d, p, g.start.0, g.start.1));
            self.submenu = None;
        }
        // A suggested cue held is kept as the first free hot cue.
        let held = self.drags.iter_mut().find(|g| {
            !g.moved
                && crate::clock::elapsed(g.at).as_millis() >= LONG_PRESS_MS
                && matches!(g.target, Some(Target::SectionCue(..)))
        });
        if let Some(g) = held
            && let Some(Target::SectionCue(d, i)) = g.target
        {
            g.moved = true;
            let at = self.section_frames(d, |s| s.cues.get(i).map(|c| (c.bar, c.bar)));
            if let (Some((at, _)), Some(p)) = (at, self.decks[d].cues.iter().position(Option::is_none)) {
                self.decks[d].cues[p] = Some(at);
                self.decks[d].cue_ends[p] = None;
            }
        }
        if let Some(g) = self.drags.iter_mut().find(|g| long(g) && matches!(g.target, Some(Target::Sync(_))))
            && let Some(Target::Sync(d)) = g.target
        {
            g.moved = true;
            let t = self.telemetry.decks[d];
            let c = if t.sync_lock { Command::SyncLeader(d, t.sync_leader < 2) } else { Command::SyncLock(d, true) };
            self.send(c);
        }
        // The player's library is one list of rows, under the DJ's library's own hold when it is the decks'.
        let library_row = |s: &Self, y: f32| {
            let row = ((y - s.library.y - 30.0 + s.scroll_drawn) / s.row_h).floor();
            (row >= 0.0 && y > s.library.y + 30.0).then(|| s.listen_row(row as usize)).flatten()
        };
        if self.listen.menu.is_none()
            && !self.listen.queue
            && self.view == View::Lib
            && let Some(at) =
                self.drags.iter().position(|g| !g.moved && crate::clock::elapsed(g.at).as_millis() >= LONG_PRESS_MS)
            && let Some(t) = match self.drags[at].target {
                Some(Target::Library) => library_row(self, self.drags[at].start.1).map(Self::row_target),
                Some(Target::ListenOnline(shelf, n)) => {
                    self.listen.online.songs(shelf).get(usize::from(n)).map(|_| Target::ListenOnline(shelf, n))
                }
                Some(t @ (Target::ListenSong(_) | Target::ListenPick(_) | Target::ListenNet(_))) => Some(t),
                _ => None,
            }
        {
            let g = &mut self.drags[at];
            g.moved = true;
            self.listen.row_swipe = None;
            self.listen.menu = Some(crate::listen::SongMenu { what: t, at: g.last, lists: false });
            self.listen.menu_was = self.listen.menu;
        }
        if self.carry.is_none()
            && self.track_menu.is_none()
            && self.listen.menu.is_none()
            && let Some(g) = self.drags.iter().find(|g| !g.moved && crate::clock::elapsed(g.at).as_millis() >= CARRY_MS)
        {
            let what = match g.target {
                Some(Target::Library) if g.start.1 > self.library.y + 30.0 => {
                    let row = (g.start.1 - self.library.y - 30.0 + self.scroll) / self.row_h;
                    self.shown.get(row as usize).copied().map(Carried::Track)
                }
                Some(Target::RelatedRow(n)) => self.related_rows().get(n).copied().map(Carried::Track),
                Some(Target::SuggestRow(n)) => Some(Carried::Suggested(n)),
                Some(Target::FindList) => match self.find.item_at(g.start.1) {
                    Some(crate::find::Item::Track(i)) => Some(Carried::Track(i)),
                    Some(crate::find::Item::Song(n)) => Some(Carried::Found(n)),
                    _ => None,
                },
                Some(Target::HubList) => {
                    let row = ((g.start.1 - self.hub_area.y + self.hub.scroll) / crate::sugar::HUB_ROW) as usize;
                    (row < self.hub.hits.len()).then_some(Carried::Hit(row))
                }
                _ => None,
            };
            self.carry = what.map(|w| (w, g.id, g.start));
        }
        if self.fx_menu.is_none()
            && let Some(g) =
                self.drags.iter_mut().find(|g| !g.moved && crate::clock::elapsed(g.at).as_millis() >= LONG_PRESS_MS)
            && let Some(Target::FxOn(d, slot)) = g.target
        {
            g.moved = true;
            self.fx_menu = Some((d, slot));
            self.menu_at = g.start;
        }
        if self.tag_menu.is_none()
            && let Some(g) =
                self.drags.iter_mut().find(|g| !g.moved && crate::clock::elapsed(g.at).as_millis() >= LONG_PRESS_MS)
            && let Some(Target::Shelf(Shelf::Tag(n))) = g.target
        {
            g.moved = true;
            self.tag_menu = Some(n);
            self.menu_at = g.start;
        }
        if self.chip_menu.is_none()
            && let Some(g) =
                self.drags.iter_mut().find(|g| !g.moved && crate::clock::elapsed(g.at).as_millis() >= LONG_PRESS_MS)
            && let Some(Target::Filter(n @ (0 | 2))) = g.target
        {
            g.moved = true;
            self.chip_menu = Some(n);
            self.menu_at = g.start;
        }
        if !self.column_menu
            && let Some(g) =
                self.drags.iter_mut().find(|g| !g.moved && crate::clock::elapsed(g.at).as_millis() >= LONG_PRESS_MS)
            && let Some(Target::Sort(_)) = g.target
        {
            g.moved = true;
            self.column_menu = true;
            self.menu_at = g.start;
        }
        if self.list_menu.is_none()
            && let Some(g) =
                self.drags.iter_mut().find(|g| !g.moved && crate::clock::elapsed(g.at).as_millis() >= LONG_PRESS_MS)
            && let Some(Target::Shelf(Shelf::Playlist(n))) = g.target
        {
            g.moved = true;
            self.list_menu = Some(n);
            self.menu_at = g.start;
        }
        // Held, the visualizer's button offers its two ways, at the button.
        if self.listen.vis_pick.is_none()
            && let Some(g) =
                self.drags.iter_mut().find(|g| !g.moved && crate::clock::elapsed(g.at).as_millis() >= LONG_PRESS_MS)
            && g.target == Some(Target::ListenVis)
        {
            g.moved = true;
            let at = g.start;
            let r = self.hits.iter().rev().find(|h| h.target == Target::ListenVis).map(|h| h.rect);
            self.listen.vis_pick = Some(r.map_or(at, |r| (r.x + r.w * 0.5, r.y)));
        }
        // Held, the full-screen video's mic offers its two ways of showing the words, under the mic.
        if self.listen_film
            && self.listen.words_pick.is_none()
            && let Some(g) =
                self.drags.iter_mut().find(|g| !g.moved && crate::clock::elapsed(g.at).as_millis() >= LONG_PRESS_MS)
            && g.target == Some(Target::ListenWords)
        {
            g.moved = true;
            let at = g.start;
            let r = self.hits.iter().rev().find(|h| h.target == Target::ListenWords).map(|h| h.rect);
            self.listen.words_pick = Some(r.map_or(at, |r| (r.x + r.w * 0.5, r.y + r.h)));
        }
        // Held, a song of Next up is picked up, to be moved along it.
        if self.listen.queue
            && self.listen.held.is_none()
            && let Some(at) =
                self.drags.iter().position(|g| !g.moved && crate::clock::elapsed(g.at).as_millis() >= LONG_PRESS_MS)
            && let Some(t) = self.drags[at].target
        {
            use crate::listen::QueueRow;
            let want = match t {
                Target::ListenQueued(n) => Some(QueueRow::Up(usize::from(n))),
                Target::ListenSong(i) => Some(QueueRow::List(i)),
                Target::ListenStation(n) => Some(QueueRow::Station(usize::from(n))),
                _ => None,
            };
            if let Some(row) = want.and_then(|w| self.listen_movable().iter().position(|r| *r == w)) {
                let g = &mut self.drags[at];
                g.moved = true;
                self.listen.held = Some((row, g.last.1));
                self.listen.row_swipe = None;
            }
        }
        if self.picker.is_none()
            && let Some(g) =
                self.drags.iter().find(|g| !g.moved && crate::clock::elapsed(g.at).as_millis() >= LONG_PRESS_MS)
            && let Some(Target::Pad(d, p)) = g.target
            && self.decks[d].mode == Mode::Samples
        {
            self.open_picker(d, self.bank[d % 2] * 8 + p);
        }
    }

    /// What the settings ask of a deck that has just loaded a track.
    fn on_load(&mut self, d: usize) {
        use crate::settings::Opt;
        self.send_stem_levels(d);
        let s = self.settings.clone();
        let lock = s.on(Opt::KeyLock);
        self.decks[d].key_lock = lock;
        self.send(Command::KeyLock(d, lock));
        let q = s.on(Opt::Quantize);
        self.decks[d].quantize = q;
        self.send(Command::Quantize(d, q));
        let player = self.player_mix() || self.flow_on();
        // A deck synced to one playing gets its tempo from sync; setting it here
        // would move the playing deck while this one still leads.
        let o = d.min(DECKS - 1) ^ 1;
        let synced =
            self.telemetry.decks[d].sync_lock && self.telemetry.decks[o].sync_lock && self.telemetry.decks[o].playing;
        if (s.on(Opt::ResetTempo) || player) && !synced {
            self.decks[d].rate = 0.0;
            self.send(Command::Rate(d, 0.0));
        }
        if s.on(Opt::ResetEq) {
            self.decks[d].knobs[..3].fill(0.5);
            self.send(Command::Eq(d, [knob_gain(0.5); 3]));
        }
        if s.on(Opt::ResetGain) {
            self.decks[d].gain = 0.5;
        }
        self.set_auto_gain(d, false);
        if s.on(Opt::TempoMatch) && !player && !synced && self.telemetry.decks[o].playing {
            self.match_tempo(d);
        }
        if s.on(Opt::KeyMatch) {
            self.match_key(d);
        }
        if s.on(Opt::PflOnLoad) {
            for o in 0..self.decks.len() {
                let on = o == d;
                self.decks[o].pfl = on;
                self.send(Command::Pfl(o, on));
            }
        }
    }

    /// The device playing, or why nothing is.
    pub fn audio_device(&self) -> String {
        self.control.as_ref().map(Control::status).unwrap_or_default()
    }

    /// Sets deck `d`'s auto gain for its song: at once, or `glide` toward it when the song plays on and its level
    /// was only now known in full, so the change is not heard as a jump.
    fn set_auto_gain(&mut self, d: usize, glide: bool) {
        // Flow mixing in the player brings every song to one loudness as the player does: left to their own
        // levels, the next song came in 5 to 14 dB louder or quieter than the one going out.
        let player = self.player_mix() || self.flow_on();
        let on = self.settings.on(crate::settings::Opt::AutoGain) || player;
        let level = self.decks[d].loaded.as_ref().and_then(|l| l.level).filter(|_| on);
        let g = auto_gain(level, if player { PLAYER_LUFS } else { self.settings.gain_target() }, player);
        if let Some(l) = level {
            let (peak, given) = (20.0 * l.peak.max(1e-9).log10(), 20.0 * g.log10());
            crate::log::note(&format!(
                "loudness: deck {} plays a song at {:.1} LUFS with peaks at {peak:.1} dB, given {given:+.1} dB, \
                 so the limiter takes at most {:.1} dB.",
                d + 1,
                l.lufs,
                (peak + given + 0.5).max(0.0)
            ));
        }
        self.decks[d].auto_gain_to = g;
        if !glide || self.decks[d].auto_gain == g {
            self.decks[d].auto_gain = g;
            self.send_gain(d);
        }
    }

    /// Moves each deck's auto gain toward where it is going by the time gone since it last moved, so the glide
    /// lasts as long with the screen off or drawn slowly as at full pace.
    fn glide_gains(&mut self) {
        let gone = self.gains_at.elapsed().min(GAIN_GLIDE_MOST);
        self.gains_at = std::time::Instant::now();
        self.glide_gains_by(gone);
    }

    fn glide_gains_by(&mut self, gone: std::time::Duration) {
        let step = 10f32.powf(GAIN_GLIDE_DB * gone.as_secs_f32() / 20.0);
        for d in 0..self.decks.len() {
            let (now, to) = (self.decks[d].auto_gain, self.decks[d].auto_gain_to);
            if now != to {
                self.decks[d].auto_gain = if to > now { (now * step).min(to) } else { (now / step).max(to) };
                self.send_gain(d);
            }
        }
    }

    fn send_gain(&mut self, d: usize) {
        let g = knob_gain(self.decks[d].gain) * self.decks[d].auto_gain;
        self.send(Command::Gain(d, g));
    }

    /// Shifts deck `d` by the fewest semitones to the key of the deck playing.
    fn match_key(&mut self, d: usize) {
        let key = |i: usize| self.decks[i].loaded.as_ref().and_then(|l| l.key);
        let Some(mine) = key(d) else { return };
        let Some(theirs) = (0..self.decks.len())
            .filter(|&o| o != d && self.telemetry.decks[o].playing)
            .find_map(|o| key(o).map(|k| (k, self.decks[o].semitones)))
        else {
            return;
        };
        // A relative minor or major counts as the same key.
        let tonic = |k: sugar_analysis::Key| i16::from(k.tonic) + if k.minor { 3 } else { 0 };
        let diff = (tonic(theirs.0) + i16::from(theirs.1) - tonic(mine)).rem_euclid(12);
        let st = if diff > 6 { diff - 12 } else { diff } as i8;
        self.decks[d].semitones = st;
        self.send(Command::Key(d, f32::from(st)));
    }

    /// Sends the crossfader's curve as the settings have it.
    fn send_phones(&mut self) {
        let (mix, split) = self.settings.phones();
        let (mode, depth) = self.settings.ducking();
        let depth = self.mic_depth.unwrap_or(depth);
        self.send(Command::Phones(mix, split));
        self.send(Command::Ducking(mode, depth));
    }

    /// The engine's route states and level meters, for the Sound page; left as they are without an engine.
    pub fn take_route_states(&mut self) {
        let Some(c) = &self.control else { return };
        self.route_status = c.route_status();
        let peaks = djsugar_engine::route_levels();
        self.route_levels.resize(self.outs.len(), 0.0);
        for (l, p) in self.route_levels.iter_mut().zip(peaks) {
            *l = p.max(*l * 0.85);
        }
    }

    /// Plays from the outputs as they stand now, and keeps them.
    fn apply_outputs(&mut self) {
        crate::settings::set_outputs(&self.outs);
        if let Some(c) = &self.control {
            c.set_outputs(&self.outs);
        }
    }

    /// Output `i` to the next device: the system's, then each listed; on a device it was lined up on before,
    /// it is held back as it was then.
    /// Opens a Sound menu under what was tapped.
    fn open_page_menu(&mut self, m: PageMenu, t: Target) {
        let at = self.rect_of(t).map_or((0.0, 0.0), |r| (r.x, r.y + r.h + 2.0));
        if matches!(m, PageMenu::Device(_)) {
            self.outputs = Some(djsugar_engine::output_devices().into_iter().map(|d| d.name).collect());
        }
        if let PageMenu::Channels(i) = m {
            let device = self.outs.get(usize::from(i)).map(|o| o.device.clone()).unwrap_or_default();
            let device =
                if device.is_empty() { djsugar_engine::default_output_device().unwrap_or_default() } else { device };
            self.out_channels =
                djsugar_engine::output_devices().into_iter().find(|d| d.name == device).map_or(0, |d| d.channels);
        }
        if let PageMenu::Mapping(n) = m {
            self.ctl_menu = self.mapping_lines(usize::from(n));
        }
        self.page_menu = Some((m, at.0, at.1));
    }

    /// A controller's mapping menu: Automatic, none, the DJ's own, those named like it, then a way to every one.
    fn mapping_lines(&self, n: usize) -> Vec<(String, Option<djsugar_controllers::MappingChoice>, bool, &'static str)> {
        use djsugar_controllers::MappingChoice;
        let Some(desk) = &self.desk else { return Vec::new() };
        let Some(port) = desk.port(n) else { return Vec::new() };
        let now = desk.picked(&port);
        let auto = desk.auto_mapping(&port).unwrap_or_else(|| "none matches".into());
        let mut lines = vec![
            (format!("Automatic ({auto})"), Some(MappingChoice::Auto), now == MappingChoice::Auto, ""),
            ("None: not a controller".into(), Some(MappingChoice::Off), now == MappingChoice::Off, ""),
        ];
        if let Some(dir) = crate::controllers::Desk::own_dir() {
            for m in desk.own() {
                let c = MappingChoice::Own(djsugar_controllers::own::path(&dir, &m.id));
                lines.push((m.name, Some(c.clone()), now == c, "Mine"));
            }
        }
        // Shipped mappings sharing a word of the controller's name, the likeliest first.
        let words: Vec<String> = port
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 2)
            .map(str::to_owned)
            .collect();
        let mut near: Vec<(usize, String, String)> = desk
            .mappings()
            .into_iter()
            .filter(|(_, f)| !djsugar_controllers::is_own_file(f))
            .map(|(name, f)| (words.iter().filter(|w| name.to_lowercase().contains(w.as_str())).count(), name, f))
            .filter(|(k, ..)| *k > 0)
            .collect();
        near.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        for (_, name, f) in near.into_iter().take(8) {
            let c = MappingChoice::File(f);
            lines.push((name, Some(c.clone()), now == c, ""));
        }
        if let MappingChoice::File(f) = &now
            && !lines.iter().any(|l| l.2)
        {
            let name = desk.mappings().into_iter().find(|(_, file)| file == f).map_or(f.clone(), |(n, _)| n);
            lines.push((name, Some(now.clone()), true, ""));
        }
        lines.push(("Every mapping…".into(), None, false, ""));
        lines
    }

    /// Opens the editor on what the nth controller plugged in plays.
    fn open_editor(&mut self, n: usize) {
        let Some(desk) = &self.desk else { return };
        let Some(port) = desk.port(n) else { return };
        let id = match desk.picked(&port) {
            djsugar_controllers::MappingChoice::Own(p) => p.file_stem().map(|s| s.to_string_lossy().into_owned()),
            _ => None,
        };
        let mapping = desk.editable(&port);
        desk.set_learning(false);
        desk.watch(true);
        self.page_menu = None;
        self.editor = Some(Box::new(crate::editor_ui::Editor::new(port, id, mapping)));
    }

    /// What the controllers sent reaches the editor; while it waits for a control, they only teach.
    fn editor_tick(&mut self) {
        let (Some(desk), Some(e)) = (&self.desk, &mut self.editor) else { return };
        for (port, bytes) in desk.heard() {
            if port == e.port() {
                e.heard(&bytes);
            }
        }
        desk.set_learning(e.listening());
    }

    fn close_editor(&mut self) {
        self.editor = None;
        if let Some(d) = &self.desk {
            d.set_learning(false);
            d.watch(false);
        }
    }

    /// A tap in the editor: its menus open under what was tapped; saving and files go through the controllers.
    fn editor_tap(&mut self, e: crate::editor_ui::Ed, x: f32, y: f32) {
        use crate::editor_ui::Ed;
        if e == Ed::Close {
            return self.close_editor();
        }
        if let Some(ed) = &mut self.editor
            && ed.is_slider(e)
        {
            if let Some(r) = self.hits.iter().rev().find(|h| h.target == Target::Ed(e)).map(|h| h.rect) {
                ed.slide(e, (x - r.x) / r.w);
            }
            return;
        }
        let at = self.rect_of(Target::Ed(e)).map_or((x, y), |r| (r.x, r.y + r.h + 2.0));
        let (Some(desk), Some(ed)) = (&self.desk, &mut self.editor) else { return };
        let mut host = crate::editor_ui::EditorHost { desk, status: None, import: false, export: None };
        ed.tap(e, at, &mut host);
        let (status, import, export) = (host.status, host.import, host.export);
        if let Some(st) = status {
            self.status = Some(st);
        }
        if import {
            self.import_mapping();
        }
        if let Some(id) = export {
            let n = self.desk.as_ref().and_then(|d| d.own().iter().position(|m| m.id == id));
            if let Some(n) = n {
                self.export_mapping(n);
            }
        }
    }

    /// Asks for a mapping file to take in.
    fn import_mapping(&mut self) {
        let Some(dir) = Self::import_dir() else { return };
        if self.choosing {
            return;
        }
        self.choosing = true;
        let tx = self.jobs.0.clone();
        let _ = std::thread::Builder::new().name("choose".into()).spawn(move || {
            let chosen = crate::choose::open(&dir, crate::choose::Kind::Mapping);
            let _ = tx.send((Job::MappingChosen(chosen), None));
        });
    }

    fn mapping_chosen(&mut self, chosen: Result<Option<std::path::PathBuf>, String>) {
        self.choosing = false;
        let (Some(desk), Ok(Some(file))) = (&self.desk, &chosen) else {
            if let Err(why) = chosen {
                self.status = Some(why);
            }
            return;
        };
        self.status = Some(match desk.import(file) {
            Ok(name) => format!("Imported {name}: pick it for a controller"),
            Err(why) => format!("Could not import it: {why}"),
        });
        if file.starts_with(Self::import_dir().unwrap_or_default()) {
            let _ = std::fs::remove_file(file);
        }
    }

    /// Writes the nth own mapping to a file where the DJ picks.
    fn export_journal(&mut self) {
        if self.choosing {
            return;
        }
        let (file, name) = match crate::flow::journal::bundle() {
            Ok(x) => x,
            Err(why) => {
                self.status = Some(why);
                return;
            }
        };
        self.choosing = true;
        let tx = self.jobs.0.clone();
        let _ = std::thread::Builder::new().name("choose".into()).spawn(move || {
            let _ = tx.send((Job::Exported(crate::choose::save(&file, &name)), None));
        });
    }

    fn export_mapping(&mut self, n: usize) {
        let Some(desk) = &self.desk else { return };
        let Some(m) = desk.own().into_iter().nth(n) else { return };
        if self.choosing {
            return;
        }
        let (file, name) = match desk.export(&m.id) {
            Ok(x) => x,
            Err(why) => {
                self.status = Some(why);
                return;
            }
        };
        self.choosing = true;
        let tx = self.jobs.0.clone();
        let _ = std::thread::Builder::new().name("choose".into()).spawn(move || {
            let _ = tx.send((Job::Exported(crate::choose::save(&file, &name)), None));
        });
    }

    /// Takes the nth line of the open page menu.
    fn menu_pick(&mut self, n: usize) {
        let Some((m, mx, my)) = self.page_menu.take() else { return };
        match m {
            PageMenu::Mapping(i) => {
                let Some((_, pick, ..)) = self.ctl_menu.get(n).cloned() else { return };
                let Some(desk) = &self.desk else { return };
                let Some(port) = desk.port(usize::from(i)) else { return };
                match pick {
                    Some(c) => desk.pick(&port, c),
                    // Every mapping: the long list, as before.
                    None => {
                        self.ctl_pick = Some(port);
                        self.prefs_scroll.glide_up(crate::prefs::JUMP);
                    }
                }
            }
            PageMenu::Device(i) => {
                let names = self.outputs.clone().unwrap_or_default();
                let next = if n == 0 { String::new() } else { names.get(n - 1).cloned().unwrap_or_default() };
                let Some(o) = self.outs.get_mut(usize::from(i)) else { return };
                o.hold = crate::settings::known_hold(&next).unwrap_or(o.hold);
                o.device = next;
                self.apply_outputs();
            }
            PageMenu::Role(i) => {
                let (i, Some(role)) = (usize::from(i), djsugar_engine::Role::ALL.get(n).copied()) else { return };
                let Some(was) = self.outs.get(i).map(|o| o.role) else { return };
                // The mixes play on as many outputs as wanted. A deck or the sampler plays on one: taking one
                // another output plays swaps the two, as does the first output, which stays a main one.
                let swaps = !shared_role(role) || i == 0;
                if let Some(other) = self.outs.iter_mut().find(|o| o.role == role).filter(|_| swaps) {
                    other.role = was;
                }
                self.outs[i].role = role;
                self.apply_outputs();
            }
            PageMenu::Channels(i) => {
                let Some(o) = self.outs.get_mut(usize::from(i)) else { return };
                o.pair = n as u16;
                self.apply_outputs();
            }
            PageMenu::Clock => {
                let used = clock_choices(&self.outs);
                crate::settings::set_clock_output(if n == 0 { None } else { used.get(n - 1).map(String::as_str) });
                self.apply_outputs();
            }
            PageMenu::Country(None) if n == 0 => crate::flow::audience::choose_country(None),
            PageMenu::Country(None) => {
                // A letter: its countries, in the same place.
                self.page_menu = Some((PageMenu::Country(Some((n - 1) as u8)), mx, my));
            }
            PageMenu::Country(Some(l)) => {
                if let Some((code, _)) = countries_at(l).get(n) {
                    crate::flow::audience::choose_country(Some(code));
                }
            }
            PageMenu::Mic => {
                let names: Vec<String> = djsugar_engine::input_devices().into_iter().map(|d| d.name).collect();
                let next = match n {
                    0 => None,
                    1 => Some(String::new()),
                    _ => names.get(n - 2).cloned(),
                };
                #[cfg(target_os = "android")]
                if next.is_some() && !crate::android::mic() {
                    self.status = Some("Allow the microphone, then pick it again".into());
                    return;
                }
                crate::settings::set_mic_device(next.as_deref());
                if let Some(c) = &self.control {
                    c.set_mic(next);
                }
            }
        }
    }

    /// Times every output at once: by the microphone (opened for it if off), or by what each device reports
    /// where there is none.
    fn start_calibrating(&mut self) {
        let Some(c) = &self.control else { return };
        #[cfg(target_os = "android")]
        let mic = crate::android::mic();
        #[cfg(not(target_os = "android"))]
        let mic = !djsugar_engine::input_devices().is_empty();
        if !mic {
            self.finish_calibrating(false);
            return;
        }
        let back = (!c.mic_on()).then(crate::settings::mic_device);
        if back.is_some() {
            c.set_mic(Some(String::new()));
        }
        c.calibrate(self.outs.len());
        self.calibrating = Some((std::time::Instant::now(), back));
    }

    /// Ends a timing once the microphone has heard it all: outputs it heard are lined up with the slowest;
    /// with fewer than two heard, each device's own report is used.
    fn calibrate_tick(&mut self) {
        let Some((since, _)) = &self.calibrating else { return };
        let wait = djsugar_engine::round_trip_listen(self.outs.len()) + 0.6;
        if since.elapsed().as_secs_f64() < wait && djsugar_engine::calibrating() > 0 {
            return;
        }
        let Some((_, back)) = self.calibrating.take() else { return };
        if let (Some(back), Some(c)) = (back, &self.control) {
            c.set_mic(back);
        }
        self.finish_calibrating(true);
    }

    fn finish_calibrating(&mut self, listened: bool) {
        let rate = f64::from(self.out_rate.max(1));
        let n = self.outs.len();
        let held: Vec<f64> = self.outs.iter().map(|o| o.hold).collect();
        let heard: Vec<Option<f64>> = if listened { djsugar_engine::calibration(rate) } else { Vec::new() };
        let heard: Vec<Option<f64>> = heard.into_iter().take(n).collect();
        let by_mic = heard.iter().flatten().count() >= 2.min(n);
        let found = if by_mic {
            heard
        } else {
            // The devices' own word, which carries no hold-back: so it is put in to compare alike.
            let told = djsugar_engine::reported(rate);
            (0..n).map(|i| told.get(i).copied().flatten().map(|t| t + held[i])).collect()
        };
        let holds = djsugar_engine::aligned(&found, &held);
        let mut parts = Vec::new();
        for (i, o) in self.outs.iter_mut().enumerate() {
            o.hold = holds[i];
            djsugar_engine::set_route_delay(i, o.hold);
            let what = crate::prefs::role_label(o.role);
            parts.push(match found[i] {
                Some(_) => format!("{what} {:+.0} ms", o.hold * 1000.0),
                None => format!("{what} not heard"),
            });
        }
        crate::settings::set_outputs(&self.outs);
        crate::settings::remember_holds(&self.outs);
        let how = if by_mic { "by ear" } else { "by the devices' word" };
        self.calibrated = Some(format!("{}, {how}", parts.join(" · ")));
    }

    /// Vinyl control as the settings have it; on a phone the microphone permission covers the sound card's inputs.
    fn send_vinyl(&mut self) {
        use crate::settings::Opt;
        let on = self.settings.on(Opt::Vinyl);
        #[cfg(target_os = "android")]
        if on && !crate::android::mic() {
            self.status = Some("Allow the microphone for vinyl control, then turn it on again".into());
        }
        let record = usize::from(self.settings.get(Opt::VinylRecord));
        let (relative, swap) = (self.settings.on(Opt::VinylMode), self.settings.on(Opt::VinylSwap));
        if let Some(c) = &self.control {
            c.vinyl(on, record, relative, swap);
        }
    }

    /// What each deck's timecode input reads, for the settings.
    pub fn vinyl_status(&self) -> [String; 2] {
        self.control.as_ref().map(Control::vinyl_status).unwrap_or_default()
    }

    fn send_curve(&mut self) {
        let c = self.settings.curve();
        self.send(Command::Curve(c));
    }

    fn pref_tap(&mut self, t: Target) {
        if let Target::Pref(o) | Target::PrefPick(o, _) = t
            && self.settings.greyed(o)
        {
            return;
        }
        match t {
            Target::Pref(o) => match crate::settings::spec(o).kind {
                crate::settings::Kind::Switch => {
                    let v = u8::from(!self.settings.on(o));
                    self.set_pref(o, v);
                }
                _ => {
                    if o == crate::settings::Opt::Buffer {
                        let main = self.outs.first().map(|o| o.device.clone()).unwrap_or_default();
                        let main = if main.is_empty() {
                            djsugar_engine::default_output_device().unwrap_or_default()
                        } else {
                            main
                        };
                        self.buffer_range = djsugar_engine::output_devices()
                            .into_iter()
                            .find(|d| d.name == main)
                            .and_then(|d| d.buffer);
                    }
                    let at = self.rect_of(Target::Pref(o)).map_or((0.0, 0.0), |r| (r.x, r.y + r.h + 2.0));
                    self.pref_menu = Some((o, at.0, at.1));
                }
            },
            Target::PrefPick(o, v) => {
                self.pref_menu = None;
                self.set_pref(o, v);
            }
            Target::CtlMapping(n) => {
                use djsugar_controllers::MappingChoice;
                if let (Some(port), Some(desk)) = (self.ctl_pick.take(), &self.desk) {
                    let choice = match n {
                        0 => MappingChoice::Auto,
                        1 => MappingChoice::Off,
                        n => match desk.mappings().get(usize::from(n) - 2) {
                            Some((_, file)) => MappingChoice::File(file.clone()),
                            None => MappingChoice::Auto,
                        },
                    };
                    desk.pick(&port, choice);
                    self.prefs_scroll.glide_up(crate::prefs::JUMP);
                }
            }
            _ => {}
        }
    }

    /// Says that a change takes effect once the app starts again, as the audio output only opens at the start.
    fn restart_note(&mut self) {
        self.toast = Some(("Restart DJ Sugar for this to take effect".into(), crate::clock::now()));
    }

    fn prefs_scroll_by(&mut self, dy: f32) {
        self.prefs_scroll.max = self.prefs_max;
        self.prefs_scroll.nudge(dy);
    }

    /// Sets a setting and applies what changes at once.
    fn set_pref(&mut self, o: crate::settings::Opt, v: u8) {
        use crate::settings::Opt;
        self.settings.set(o, v);
        match o {
            #[cfg(target_os = "android")]
            Opt::PartyMic if v != 0 && !crate::android::permit_mic() => {
                self.status = Some("Allow the microphone for party mode".into());
            }
            Opt::SampleRate | Opt::Buffer | Opt::LowLatency | Opt::Driver => self.restart_note(),
            Opt::Air => djsugar_engine::set_air(v != 0),
            Opt::DeckEq => djsugar_engine::set_deck_eq(usize::from(v)),
            Opt::BleAuto => {
                if let Some(d) = &self.desk {
                    d.set_bluetooth_auto(v != 0);
                }
            }
            Opt::Vinyl | Opt::VinylRecord | Opt::VinylMode | Opt::VinylSwap => self.send_vinyl(),
            Opt::RateRange => {
                self.send(Command::RateRange(self.settings.rate_range()));
                for d in 0..self.decks.len() {
                    let r = f64::from(self.decks[d].rate) * self.settings.rate_range();
                    self.send(Command::Rate(d, r));
                }
            }
            Opt::Log => {
                crate::log::set(v != 0);
                self.status = Some(if v != 0 { "Keeping a log" } else { "The log is off" }.into());
            }
            Opt::FourDecks if v == 0 => {
                self.layer = [false; 2];
                self.station.aim = self.station.aim.min(2);
                for d in 2..DECKS {
                    self.send(Command::Play(d, false));
                }
            }
            Opt::ReverseFader => {
                let x = self.crossfader_out();
                self.send(Command::Crossfader(x));
            }
            Opt::FaderOn | Opt::FaderCurve | Opt::CutIn => self.send_curve(),
            Opt::CueMix | Opt::SplitCue | Opt::Ducking => self.send_phones(),
            Opt::DuckDepth => {
                self.mic_depth = None;
                self.send_phones();
            }
            Opt::Stems => djsugar_engine::separation::set_on_load(v != 0),
            Opt::KeepStems | Opt::StemsQuality => djsugar_engine::separation::set_keep(self.settings.stems_kept()),
            Opt::StemsCache => {
                djsugar_engine::separation::set_cache_limit(self.settings.stems_cache());
                crate::small_cache::clear_over();
            }
            Opt::SkipNonMusic => crate::skips::set_on(v != 0),
            Opt::AutoGain | Opt::GainTarget => {
                for d in 0..self.decks.len() {
                    self.set_auto_gain(d, false);
                }
            }
            _ => {}
        }
    }

    /// The crossfader as the mixer takes it: flipped when the DJ reversed it.
    /// Shows on screen what moved in the engine since the last look: a controller's faders, knobs and switches.
    fn follow_mixer(&mut self, now: crate::bridge::Mixer) {
        let was = std::mem::replace(&mut self.seen_mixer, now);
        self.beat_fx.beats = now.beat_len as f32;
        let moved = |a: f64, b: f64| (a - b).abs() > 1e-6;
        // The inverse of `knob_gain`: a knob's place for a gain.
        let knob =
            |g: f64| (if g < 1.0 { g.max(0.0).sqrt() / 2.0 } else { 0.5 + (g - 1.0) / 2.0 }).clamp(0.0, 1.0) as f32;
        if moved(now.crossfader, was.crossfader) {
            let x = now.crossfader as f32;
            self.crossfader = if self.settings.on(crate::settings::Opt::ReverseFader) { -x } else { x };
        }
        let range = self.settings.rate_range();
        // In Flow (any page) EQs, filters, gains and fader dips move by Flow's lanes; read back as the deck's own
        // they stacked on themselves (a dip sank to silence) and were handed back at the mix's end.
        let flowing = self.flow_on() || self.flow.is_some();
        let mut levels_moved = false;
        for (d, (n, w)) in now.decks.iter().zip(&was.decks).enumerate() {
            let ui = &mut self.decks[d];
            if moved(n.volume, w.volume) && !flowing {
                ui.volume = n.volume.max(0.0).sqrt() as f32;
            }
            if moved(n.pregain, w.pregain) && !flowing {
                ui.gain = knob(n.pregain / f64::from(ui.auto_gain.max(1e-3)));
            }
            for b in 0..3 {
                if moved(n.eq[b], w.eq[b]) && !flowing {
                    ui.knobs[2 - b] = knob(n.eq[b]);
                }
            }
            if moved(n.filter, w.filter) && !flowing {
                ui.knobs[3] = n.filter.clamp(0.0, 1.0) as f32;
            }
            if n.kills != w.kills && !flowing {
                ui.kills = n.kills;
            }
            // Flow's bends and its ease home, read back as the deck's own, cut the ease short and left the song
            // bent; the player then glided it back again on every frame.
            if moved(n.rate, w.rate) && range > 0.0 && !flowing {
                ui.rate = (n.rate / range).clamp(-1.0, 1.0) as f32;
                self.glide[d] = None;
            }
            if moved(n.pitch, w.pitch) {
                ui.semitones = n.pitch.round().clamp(-12.0, 12.0) as i8;
            }
            // A controller's stem knobs become the stems' own strengths; Flow's moves on them do not, and a
            // control first found (from nothing to full) is no turn of a knob.
            if !flowing {
                for k in 0..4 {
                    let (now, was) = (n.stem_levels[k], w.stem_levels[k]);
                    if moved(now, was) && !(was == 0.0 && now == 1.0) {
                        ui.stem_levels[k] = now.clamp(0.0, 1.0) as f32;
                        levels_moved = true;
                    }
                }
            }
            // Flow's live hands hold slip and reverse; theirs are not the deck's own either.
            let switches = [
                (&mut ui.key_lock, n.key_lock, w.key_lock, false),
                (&mut ui.pfl, n.pfl, w.pfl, false),
                (&mut ui.quantize, n.quantize, w.quantize, false),
                (&mut ui.slip, n.slip, w.slip, flowing),
                (&mut ui.reverse, n.reverse, w.reverse, flowing),
            ];
            for (shown, now, was, held) in switches {
                if now != was && !held {
                    *shown = now;
                }
            }
            if n.looping != w.looping {
                ui.loop_range = n.looping;
                if n.looping.is_none() || ui.looping.is_some() && n.looping.is_some() && w.looping.is_none() {
                    ui.looping = None;
                }
            }
        }
        self.follow_hotcues(&now, &was);
        // Kept once the knob rests, not on every step of a turn.
        if levels_moved {
            self.levels_due = true;
        } else if std::mem::take(&mut self.levels_due) {
            self.save_levels();
        }
        // The sampler panel and the waveforms' zoom, as a controller switches them.
        if now.show_samplers != was.show_samplers {
            self.show_samplers = now.show_samplers;
        }
        for (i, by) in [1, -1].into_iter().enumerate() {
            if now.zoom[i] && !was.zoom[i] {
                self.wave_zoom = (self.wave_zoom + by as f32).clamp(-WAVE_ZOOM_ENDS, WAVE_ZOOM_ENDS);
            }
        }
        // The controller's Beat FX pick goes into effect units 1 and 2, as on the fork: its 10 slots, in order.
        let (n, w) = (now.beat_fx, was.beat_fx);
        if n.0 != w.0 || n.1 != w.1 || n.2 && !w.2 {
            const BEAT_FX: [u8; 10] = [0, 11, 1, 6, 3, 5, 7, 2, 4, 9];
            let k = BEAT_FX[(n.0.round() as i64).rem_euclid(BEAT_FX.len() as i64) as usize];
            for unit in 0..2 {
                self.send(Command::Fx(unit, FxSet::Kind(0, k)));
            }
        }
        // A controller's Pad FX pad plays the screen's pad of that place while it is held: pads 9 to 16 are 1 to 8
        // again. Echoes stop on letting go; brake and spin run out by themselves.
        for (d, (n, w)) in now.decks.iter().zip(&was.decks).enumerate() {
            if n.pad_fx == w.pad_fx {
                continue;
            }
            if let Some(p) = w.pad_fx.map(|p| usize::from(p) % 8)
                && self.decks[d].echo == Some(p)
            {
                self.fx(d, p);
            }
            if let Some(p) = n.pad_fx.map(|p| usize::from(p) % 8) {
                self.fx(d, p);
            }
        }
    }

    /// Keeps the deck's hot cues and the engine's the same: one the controller set or cleared is shown, one set on
    /// screen reaches the controller. A new track's own come from the screen.
    fn follow_hotcues(&mut self, now: &crate::bridge::Mixer, was: &crate::bridge::Mixer) {
        let Some(c) = &self.control else { return };
        for (d, (n, w)) in now.decks.iter().zip(&was.decks).enumerate() {
            let ui = &mut self.decks[d];
            let Some(rate) = ui.loaded.as_ref().map(|l| f64::from(l.rate)) else { continue };
            let fresh = n.loads != w.loads;
            for p in 0..ui.cues.len() {
                let engine = n.cues[p].map(|s| s * rate);
                let same = |a: Option<f64>, b: Option<f64>| match (a, b) {
                    (Some(a), Some(b)) => (a - b).abs() < 1.0,
                    (a, b) => a.is_none() && b.is_none(),
                };
                if same(engine, ui.cues[p]) {
                    continue;
                }
                if !fresh && n.cues[p] != w.cues[p] {
                    ui.cues[p] = engine;
                    ui.cue_ends[p] = None;
                } else {
                    c.set_hotcue(d, p, ui.cues[p].map(|f| f / rate));
                }
            }
        }
    }

    fn crossfader_out(&self) -> f32 {
        if self.settings.on(crate::settings::Opt::ReverseFader) { -self.crossfader } else { self.crossfader }
    }

    /// The tempo fader position to its value, -1 to 1, as the DJ set its direction.
    pub fn rate_from(&self, up: f32) -> f32 {
        if self.settings.on(crate::settings::Opt::TempoUp) { up } else { -up }
    }

    /// Looks in the folder again, keeping each pad on its sound though the list has moved under it.
    fn find_sounds(&mut self) {
        let found = crate::store::sounds();
        if found == self.sounds {
            return;
        }
        let built = SAMPLES.len();
        for pad in self.pads.iter_mut().flatten() {
            if let Some(old) = pad.checked_sub(built).and_then(|n| self.sounds.get(n)) {
                *pad = found.iter().position(|new| new.1 == old.1).map_or(0, |n| built + n);
            }
        }
        self.sounds = found;
    }

    /// Opens the sample picker on a deck's pad `slot`, counted across the banks, scrolled to its sound.
    pub fn open_picker(&mut self, d: usize, slot: usize) {
        self.picker = Some((d, slot));
        self.find_sounds();
        self.picker_tab = 0;
        let at = self.pads[d % 2][slot];
        self.picker_scroll = (at / self.picker_grid.cols.max(1)) as f32 * self.picker_grid.cell.1;
    }

    /// The sounds the picker's tab shows, as their places among all sounds.
    pub fn picker_list(&self) -> Vec<usize> {
        let built = SAMPLES.len();
        (0..built + self.sounds.len())
            .filter(|&i| self.picker_tab == 0 || sound_kind(&sample_name(self, i), i >= built) == self.picker_tab)
            .collect()
    }

    /// The sound on the pad being picked, when it is one of the user's own.
    pub fn picked_sound(&self) -> Option<&(String, std::path::PathBuf)> {
        self.picked()?.checked_sub(SAMPLES.len()).and_then(|n| self.sounds.get(n))
    }

    /// The sound on the pad the picker is picking for.
    pub fn picked(&self) -> Option<usize> {
        match self.picker? {
            (STUDIO_PICK, p) => self.studio.sounds.get(p).copied(),
            (d, p) => Some(self.pads[d % 2][p]),
        }
    }

    /// Starts a take from the microphone, or ends the one running and keeps it as a sound of the user's own.
    fn sound_rec(&mut self) {
        let Some(take) = self.take.take() else {
            #[cfg(target_os = "android")]
            if !crate::android::mic() {
                self.status = Some("Allow the microphone, then record again".into());
                return;
            }
            match djsugar_engine::capture::Capture::start() {
                Ok(take) => self.take = Some(take),
                Err(why) => self.status = Some(why),
            }
            return;
        };
        let rate = take.rate;
        let mut heard = take.stop();
        crate::sounds::tighten(&mut heard, rate);
        if heard.is_empty() {
            self.status = Some("Nothing was heard".into());
        } else {
            self.keep_sound("take", 1, rate, &heard);
        }
    }

    /// Writes a sound among the user's own, puts it on the pad being picked and plays it.
    fn keep_sound(&mut self, name: &str, channels: u16, rate: u32, samples: &[f32]) {
        let Some(dir) = crate::store::dir().map(|d| d.join("samples")) else { return };
        let _ = std::fs::create_dir_all(&dir);
        let path = crate::sounds::free(&dir, name);
        if let Err(e) = std::fs::write(&path, crate::sounds::wav(channels, rate, samples)) {
            self.status = Some(format!("Could not keep the sound: {e}"));
            return;
        }
        self.put_sound(&path);
    }

    /// Drops what the sampler holds of the sound in file `path`, so its next play reads the file as it is now.
    fn forget(&mut self, path: &std::path::Path) {
        if let (Some(c), Some(name)) = (&mut self.control, path.file_stem().and_then(|n| n.to_str())) {
            c.forget(name);
        }
    }

    /// Puts the user's sound in file `path` on the pad being picked and readies it.
    fn put_sound(&mut self, path: &std::path::Path) {
        self.find_sounds();
        let Some(i) = self.sounds.iter().position(|s| s.1 == path).map(|n| SAMPLES.len() + n) else { return };
        match self.picker {
            Some((STUDIO_PICK, p)) => {
                self.studio.selected = p;
                return self.studio_give(i);
            }
            Some((d, p)) => {
                self.pads[d % 2][p] = i;
                crate::store::save_pads(&self.pads, SAMPLES, &self.sounds);
            }
            None => {}
        }
        self.ready_sample(i);
    }

    /// Asks the system for a sound file to cut a pad's sound from.
    fn import(&mut self) {
        let Some(dir) = Self::import_dir() else { return };
        if self.choosing {
            return;
        }
        self.choosing = true;
        let tx = self.jobs.0.clone();
        let _ = std::thread::Builder::new().name("choose".into()).spawn(move || {
            let _ = tx.send((Job::Chosen(crate::choose::sound(&dir)), None));
        });
    }

    /// Where a phone puts a chosen file to read it; it goes once read.
    fn import_dir() -> Option<std::path::PathBuf> {
        crate::store::dir().map(|d| d.join("import"))
    }

    /// Opens a chosen file for cutting, its first ten seconds picked.
    fn imported(&mut self, chosen: Result<Option<std::path::PathBuf>, String>) {
        self.choosing = false;
        let path = match chosen {
            Ok(Some(path)) => path,
            Ok(None) => return,
            Err(why) => {
                self.status = Some(why);
                return;
            }
        };
        let opened = crate::sounds::Cut::open(&path);
        if Self::import_dir().is_some_and(|d| path.starts_with(d)) {
            let _ = std::fs::remove_file(&path);
        }
        match opened {
            Ok(mut cut) if self.picker.is_some() => {
                cut.set_to(crate::sounds::FIRST / cut.seconds());
                self.cut = Some(cut);
            }
            Ok(_) => {}
            Err(why) => self.status = Some(format!("Could not open that sound: {why}")),
        }
    }

    /// Opens the picked pad's sound, built-in or the user's own, for editing.
    fn cut_open(&mut self) {
        use crate::sounds::Of;
        let of = match self.picked_sound() {
            Some((_, path)) => Of::Own(path.clone()),
            None => match self.picked().and_then(|i| SAMPLES.get(i)) {
                Some(name) => Of::Built(name),
                None => return,
            },
        };
        let path = match &of {
            Of::Own(path) => Some(path.clone()),
            Of::Built(name) => self.on_disk(&Source::Sample(name)),
        };
        let Some(path) = path else { return };
        match crate::sounds::Cut::open(&path) {
            Ok(mut cut) => {
                cut.restorable = matches!(of, Of::Own(_)) && crate::sounds::original(&path).is_some();
                cut.of = Some(of);
                self.cut = Some(cut);
            }
            Err(why) => self.status = Some(why),
        }
    }

    /// Brings the picked pad's edited sound back to its original, a built-in sample or the file as it was.
    fn cut_reset(&mut self) {
        use crate::sounds::Of;
        self.cut_close();
        let Some(i) = self.picked() else { return };
        let Some((_, path)) = self.picked_sound().cloned() else { return };
        match crate::sounds::reset(&path) {
            Ok(Some(Of::Built(name))) => {
                let back = SAMPLES.iter().position(|s| *s == name).unwrap_or(0);
                for pad in self.pads.iter_mut().flatten().chain(self.studio.sounds.iter_mut()) {
                    if *pad == i {
                        *pad = back;
                    }
                }
                self.find_sounds();
                self.ready_sample(back);
            }
            Ok(Some(Of::Own(to))) => {
                if let Some(n) = i.checked_sub(SAMPLES.len()).and_then(|n| self.sounds.get_mut(n)) {
                    n.1 = to.clone();
                }
                self.forget(&to);
                self.find_sounds();
            }
            Ok(None) => return,
            Err(e) => self.status = Some(format!("Could not bring the original back: {e}")),
        }
        crate::store::save_pads(&self.pads, SAMPLES, &self.sounds);
    }

    /// Where the chosen part is written to be heard before it is kept.
    fn cut_dir() -> Option<std::path::PathBuf> {
        crate::store::dir().map(|d| d.join("cut"))
    }

    fn cut_play(&mut self) {
        let (Some(cut), Some(dir)) = (&self.cut, Self::cut_dir()) else { return };
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        // A name of its own each time, so the part as it is now is read and not the one before.
        self.cut_plays += 1;
        let name = format!("cut-{}", self.cut_plays);
        let path = dir.join(format!("{name}.wav"));
        if std::fs::write(&path, crate::sounds::wav(2, cut.rate, &cut.part())).is_ok()
            && let Some(c) = &mut self.control
        {
            c.sample(&name, path, 0.9, None, (0.0, 0.0));
        }
    }

    fn cut_save(&mut self) {
        match self.cut.take() {
            Some(cut @ crate::sounds::Cut { of: Some(_), .. }) => self.keep_edit(&cut),
            Some(cut) => self.keep_sound(&cut.name, 2, cut.rate, &cut.part()),
            None => {}
        }
        self.cut_close();
    }

    /// Keeps an edit of a sound: a built-in's as a copy among the user's own, the user's own in its place, and
    /// puts it on the pad being picked.
    fn keep_edit(&mut self, cut: &crate::sounds::Cut) {
        let (Some(of), Some(dir)) = (&cut.of, crate::store::dir().map(|d| d.join("samples"))) else { return };
        let wav = crate::sounds::wav(2, cut.rate, &cut.part());
        let path = match crate::sounds::save(&dir, &cut.name, of, &wav) {
            Ok(path) => path,
            Err(e) => {
                self.status = Some(format!("Could not keep the sound: {e}"));
                return;
            }
        };
        // The user's file may have moved to a new name: the pads on it follow it.
        if let crate::sounds::Of::Own(old) = of
            && let Some(n) = self.sounds.iter_mut().find(|n| n.1 == *old)
        {
            n.1 = path.clone();
        }
        self.forget(&path);
        self.put_sound(&path);
    }

    fn cut_close(&mut self) {
        self.cut = None;
        if let Some(dir) = Self::cut_dir() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    fn pad(&mut self, deck: usize, pad: usize) {
        self.sample_from(deck, self.pads[deck % 2][self.bank[deck % 2] * 8 + pad], Some(pad_slot(deck, pad)));
    }

    /// Plays sound `i`, on sampler slot `slot` when given, timed on the deck in focus.
    fn sample(&mut self, i: usize, slot: Option<usize>) {
        self.sample_from(self.focus, i, slot);
    }

    /// Plays sound `i` (pressed on deck `_d`) after its delay, which the engine lands on the beat heard; it becomes the sound the sampler shows.
    fn sample_from(&mut self, _d: usize, i: usize, slot: Option<usize>) {
        self.sample_pick = i;
        let set = self.sound_set(i);
        let wait = Self::sound_wait(set[2]);
        if let Some((name, path)) = i.checked_sub(SAMPLES.len()).and_then(|n| self.sounds.get(n)).cloned() {
            if let Some(c) = &mut self.control {
                c.sample(&name, path, SAMPLE_GAIN, slot, wait);
                c.sound_set(&name, set[0], set[1]);
            }
            return;
        }
        match self.samples.get(i) {
            Some(true) => self.play_sample(i, slot, wait),
            _ => self.load(Job::Sample(i, true, slot), i),
        }
    }

    /// Readies a sound to play from its pad without playing it, as a pick in the picker does.
    fn ready_sample(&mut self, i: usize) {
        if i < SAMPLES.len() && self.samples.get(i) == Some(&false) {
            self.load(Job::Sample(i, false, None), i);
        }
    }

    /// Whether a touch on `t` is a stem's strength: a top STEMS pad, which a drag sets and a tap mutes on lift.
    fn level_pad(&self, t: Target) -> bool {
        matches!(t, Target::Pad(d, p) if p < 4 && self.decks.get(d).is_some_and(|k| k.mode == Mode::Stems))
    }

    /// Sets stem `k` of deck `d` to strength `v` (0 to 1) and tells the engine.
    fn set_stem_level(&mut self, d: usize, k: usize, v: f32) {
        let v = v.clamp(0.0, 1.0);
        self.decks[d].stem_levels[k] = v;
        self.send(Command::StemLevel(d, k, v));
    }

    /// Stem `k`'s own strength on deck `d`, as Flow's moves scale it.
    fn own_stem(&self, d: usize, k: usize) -> f32 {
        self.decks[d].stem_levels.get(k).copied().unwrap_or(1.0)
    }

    /// Sends every stem of deck `d` at its own strength.
    fn send_stem_levels(&mut self, d: usize) {
        for k in 0..4 {
            self.send(Command::StemLevel(d, k, self.own_stem(d, k)));
        }
    }

    /// Sound `i`'s strength, volume and delay place.
    pub fn sound_set(&self, i: usize) -> [f32; 3] {
        self.sound_sets.iter().find(|s| s.0 == i).map_or([0.0, 1.0, 0.0], |s| s.1)
    }

    /// Sets control `k` of the picked sound; one ringing on a deck's slot follows at once.
    fn set_sound(&mut self, k: usize, v: f32) {
        let i = self.sample_pick;
        let mut set = self.sound_set(i);
        set[k] = v.clamp(0.0, 1.0);
        self.sound_sets.retain(|s| s.0 != i);
        self.sound_sets.push((i, set));
        if let (Some(c), Some(name)) = (&self.control, self.sound_name(i)) {
            c.sound_set(&name, set[0], set[1]);
        }
    }

    /// The name the sampler holds sound `i` by.
    fn sound_name(&self, i: usize) -> Option<String> {
        match i.checked_sub(SAMPLES.len()) {
            Some(n) => self.sounds.get(n).map(|s| s.0.clone()),
            None => SAMPLES.get(i).map(|s| (*s).to_owned()),
        }
    }

    /// Sets an effect slot's level (`k` 0) or delay place (`k` 1) and tells the engine.
    fn set_fx_more(&mut self, d: usize, slot: usize, k: usize, v: f32) {
        let v = v.clamp(0.0, 1.0);
        let m = &mut self.fx_more[d][slot];
        if k == 0 {
            m.0 = v;
        } else {
            m.1 = v;
        }
        let (level, delay) = *m;
        if let Some(c) = &self.control {
            let g = djsugar_engine::effect_group(d, slot);
            let (beats, ms) = delay_of(delay);
            c.put(&g, "level", f64::from(level));
            c.put(&g, "delay_beats", beats);
            c.put(&g, "delay_ms", ms);
        }
    }

    /// Sends every effect slot's level and delay as kept.
    fn send_fx_more(&mut self) {
        for d in 0..DECKS {
            for slot in 0..3 {
                let (level, _) = self.fx_more[d][slot];
                self.set_fx_more(d, slot, 0, level);
            }
        }
    }

    fn save_levels(&self) {
        let levels = crate::store::Levels::<DECKS> {
            stems: std::array::from_fn(|d| self.decks[d].stem_levels),
            fx: self.fx_more,
            sounds: self.sound_sets.clone(),
        };
        crate::store::save_levels(&levels, SAMPLES, &self.sounds);
    }

    /// A sound's delay place as the engine waits it out: the beat step it lands on (0 none) and free seconds.
    fn sound_wait(v: f32) -> (f64, f64) {
        let (beats, ms) = delay_of(v);
        (beats, ms / 1000.0)
    }

    /// A STEMS pad: the top row silences a stem or brings it back, the bottom row leaves one playing alone.
    fn stem(&mut self, d: usize, p: usize) {
        let s = p % 4;
        let m = &mut self.decks[d].muted;
        if p < 4 {
            m[s] = !m[s];
        } else {
            let alone = (0..4).all(|i| m[i] == (i != s));
            *m = std::array::from_fn(|i| !alone && i != s);
        }
        for (i, off) in self.decks[d].muted.into_iter().enumerate() {
            self.send(Command::Stem(d, i, !off));
        }
    }

    fn hotcue(&mut self, d: usize, p: usize) {
        let Some(l) = &self.decks[d].loaded else { return };
        let rate = l.rate;
        let grid = l.grid;
        match (self.decks[d].cues[p], self.decks[d].cue_ends[p]) {
            // A saved loop plays from its start, looping; pressed again, the loop is let go.
            (Some(at), Some(end)) if self.decks[d].loop_range == Some((at, end)) => {
                self.decks[d].loop_range = None;
                self.send(Command::Loop(d, None));
            }
            (Some(at), Some(end)) => {
                self.decks[d].looping = None;
                self.decks[d].loop_range = Some((at, end));
                self.send(Command::Loop(d, Some((at, end))));
                self.send(Command::Seek(d, at));
                self.send(Command::Play(d, true));
                self.telemetry.decks[d].position = at;
            }
            (Some(at), None) => {
                self.send(Command::Seek(d, at));
                self.send(Command::Play(d, true));
                self.telemetry.decks[d].position = at;
            }
            // A pad set while a loop plays keeps the loop.
            (None, _) => {
                let pos = self.telemetry.decks[d].position;
                let at = if self.decks[d].quantize { grid.map_or(pos, |g| g.snap(rate, pos)).max(0.0) } else { pos };
                let (at, end) = self.decks[d].loop_range.map_or((at, None), |(a, b)| (a, Some(b)));
                self.decks[d].cues[p] = Some(at);
                self.decks[d].cue_ends[p] = end;
                self.decks[d].cue_colours[p] = p as u8;
            }
        }
    }

    fn fx(&mut self, d: usize, p: usize) {
        let Some(l) = &self.decks[d].loaded else { return };
        let rate = l.rate;
        let speed = 1.0 + f64::from(self.decks[d].rate) * self.settings.rate_range();
        let beat = l.grid.map_or(0.5 * f64::from(rate), |g| g.beat_frames(rate)) / speed;
        let out_beat = beat * f64::from(self.out_rate) / f64::from(rate);
        match p {
            0..6 if self.decks[d].echo == Some(p) => {
                self.decks[d].echo = None;
                self.send(Command::Echo(d, 0.0, out_beat));
                self.send(Command::Fx(d, FxSet::Pad(0, 0.0, false)));
            }
            0..5 => {
                self.decks[d].echo = Some(p);
                self.send(Command::Echo(d, 0.6, out_beat * ECHO_BEATS[p]));
                self.send(Command::Fx(d, FxSet::Pad(PAD_ECHO, ECHO_BEATS[p] as f32, true)));
            }
            5 => {
                // Echo Out: the echo rings on while the dry track drops away.
                self.decks[d].echo = Some(5);
                self.send(Command::Echo(d, 0.75, out_beat));
                self.send(Command::Fx(d, FxSet::Pad(PAD_ECHO_OUT, 0.0, true)));
            }
            6 => self.send(Command::Brake(d, 1.2)),
            _ => self.send(Command::Spin(d, 0.8)),
        }
    }

    /// Sets deck `d`'s tempo fader so it plays at the other deck's tempo, folded to the nearest octave.
    /// Returns false when either deck has no beat grid.
    fn match_tempo(&mut self, d: usize) -> bool {
        let o = d.min(DECKS - 1) ^ 1;
        let (Some(me), Some(other)) = (&self.decks[d].loaded, &self.decks[o].loaded) else { return false };
        let (Some(g), Some(og)) = (me.grid, other.grid) else { return false };
        let other_speed = 1.0 + f64::from(self.decks[o].rate) * self.settings.rate_range();
        let mut target = og.bpm * other_speed;
        while target / g.bpm > 1.5 {
            target /= 2.0;
        }
        while target / g.bpm < 0.67 {
            target *= 2.0;
        }
        let r = ((target / g.bpm - 1.0) / self.settings.rate_range()).clamp(-1.0, 1.0);
        self.decks[d].rate = r as f32;
        self.send(Command::Rate(d, r * self.settings.rate_range()));
        true
    }

    fn sync(&mut self, d: usize) {
        if !self.match_tempo(d) {
            return;
        }
        let o = d.min(DECKS - 1) ^ 1;
        let (Some(me), Some(other)) = (&self.decks[d].loaded, &self.decks[o].loaded) else { return };
        let (Some(g), Some(og)) = (me.grid, other.grid) else { return };
        let (rate, orate) = (me.rate, other.rate);
        if self.telemetry.decks[o].playing {
            let op = self.telemetry.decks[o].position;
            let phase = ((op - og.first_beat) / og.beat_frames(orate)).rem_euclid(1.0);
            let beat = g.beat_frames(rate);
            let pos = self.telemetry.decks[d].position;
            let base = g.first_beat + ((pos - g.first_beat) / beat).floor() * beat;
            let to = (base + phase * beat).max(0.0);
            self.send(Command::Seek(d, to));
            self.telemetry.decks[d].position = to;
        }
    }

    fn auto_loop(&mut self, d: usize, p: usize) {
        if self.decks[d].looping == Some(p) {
            self.decks[d].looping = None;
            self.decks[d].loop_range = None;
            self.send(Command::Loop(d, None));
            return;
        }
        self.decks[d].loop_size = p;
        self.beat_loop(d, LOOP_BEATS[p], Some(p));
    }

    fn beat_loop(&mut self, d: usize, beats: f64, pad: Option<usize>) {
        let Some(l) = &self.decks[d].loaded else { return };
        let g = l.grid.unwrap_or(sugar_analysis::Grid { bpm: 120.0, first_beat: 0.0 });
        let beat = g.beat_frames(l.rate);
        let pos = self.telemetry.decks[d].position;
        let start = (g.first_beat + ((pos - g.first_beat) / beat).floor() * beat).max(0.0);
        let range = (start, start + beat * beats);
        self.decks[d].looping = pad;
        self.decks[d].loop_range = Some(range);
        self.send(Command::Loop(d, Some(range)));
    }

    fn grid_edit(&mut self, d: usize, op: GridOp) {
        let pos = self.telemetry.decks[d].position;
        let o = d ^ 1;
        let other = self.decks[o].beat().map(|(g, b)| (g, b, self.telemetry.decks[o].position));
        let deck = &mut self.decks[d];
        match op {
            GridOp::Lock => return deck.grid_locked = !deck.grid_locked,
            GridOp::Undo => {
                if let (false, Some(g), Some(l)) = (deck.grid_locked, deck.grid_undo.pop(), &mut deck.loaded) {
                    l.grid = Some(g);
                }
                return;
            }
            _ if deck.grid_locked => return,
            _ => {}
        }
        let Some(l) = &mut deck.loaded else { return };
        let rate = l.rate;
        let g = l.grid.unwrap_or(sugar_analysis::Grid { bpm: 120.0, first_beat: 0.0 });
        let beat = g.beat_frames(rate);
        let nudge = f64::from(rate) * 0.01;
        let mut n = g;
        match op {
            GridOp::Half => n.first_beat += beat * 0.5,
            GridOp::Here => n.first_beat = pos,
            GridOp::Earlier => n.first_beat -= nudge,
            GridOp::Later => n.first_beat += nudge,
            GridOp::Halve => n.bpm *= 0.5,
            GridOp::Double => n.bpm *= 2.0,
            GridOp::Match => {
                let Some((og, ob, opos)) = other else { return };
                let phase = ((opos - og.first_beat) / ob).rem_euclid(1.0);
                n.first_beat = pos - phase * beat;
            }
            GridOp::Undo | GridOp::Lock => unreachable!(),
        }
        n.first_beat = n.first_beat.rem_euclid(n.beat_frames(rate));
        deck.grid_undo.push(g);
        l.grid = Some(n);
    }

    fn beat_jump(&mut self, d: usize, beats: f64) {
        let Some((_, beat)) = self.decks[d].beat() else { return };
        let by = beat * beats;
        let to = (self.telemetry.decks[d].position + by).clamp(0.0, self.decks[d].length());
        if let Some((a, b)) = self.decks[d].loop_range {
            let range = (a + by, b + by);
            self.decks[d].loop_range = Some(range);
            self.send(Command::Loop(d, Some(range)));
        }
        self.send(Command::Seek(d, to));
        self.telemetry.decks[d].position = to;
    }

    /// Where the open slot's parameters start.
    fn fx_defaults(&self) -> FxParams {
        let kind = self.fx_edit.map_or(0, |(d, slot)| self.fx[d].0[slot].0);
        let start = djsugar_engine::parameter_defaults(f64::from(kind));
        std::array::from_fn(|k| start.get(k).copied().unwrap_or(0.5) as f32)
    }

    fn fx_param(&mut self, k: usize, v: f32) {
        let Some((d, slot)) = self.fx_edit else { return };
        self.fx_params[k] = v;
        self.send(Command::Fx(d, FxSet::Param(slot, k, v)));
    }

    pub fn pressed(&self, t: Target) -> bool {
        self.drags.iter().any(|d| d.target == Some(t))
    }

    /// When a finger came down on `t`, while it is held there.
    pub fn held_since(&self, t: Target) -> Option<std::time::Instant> {
        self.drags.iter().find(|d| d.target == Some(t)).map(|d| d.at)
    }

    /// Whether `t` is to be drawn lit: pressed, or under a pen or mouse hovering with nothing held down.
    pub fn lit(&self, t: Target) -> bool {
        self.pressed(t) || (self.drags.is_empty() && self.hovered == Some(t))
    }

    /// Carries the song lifted off Next up to `y`; near the list's ends it scrolls, to carry it past what shows.
    fn carry_held(&mut self, y: f32) {
        if let Some(h) = &mut self.listen.held {
            h.1 = y;
        }
        let a = self.listen.areas[crate::listen::SCROLL_QUEUE];
        let edge = crate::listen::QUEUE_ROW;
        let by = if y < a.y + edge {
            -6.0
        } else if y > a.y + a.h - edge {
            6.0
        } else {
            0.0
        };
        let sc = &mut self.listen.scroll[crate::listen::SCROLL_QUEUE];
        sc.at = (sc.at + by).clamp(0.0, sc.max);
    }

    /// Where the finger that came down on `t` is now, while it is down.
    pub fn finger_on(&self, t: Target) -> Option<(f32, f32)> {
        self.drags.iter().find(|d| d.target == Some(t)).map(|d| d.last)
    }

    /// Where a finger that came down on the bar of pages is now, along it, once it has moved.
    pub fn tab_held(&self) -> Option<f32> {
        self.drags.iter().find(|d| matches!(d.target, Some(Target::ListenTab(_))) && d.moved).map(|d| d.last.0)
    }

    fn hit(&self, x: f32, y: f32) -> Option<Target> {
        self.hits.iter().rev().find(|h| h.rect.hit(x, y)).map(|h| h.target)
    }

    pub fn pointer_down(&mut self, id: u64, x: f32, y: f32) {
        let target = self.hit(x, y);
        // Touching a list that is gliding stops it; it is not a tap on the song that slid under the finger, so
        // the touch counts as moved and lifting it plays nothing.
        let caught =
            (self.view == View::Lib && self.listen.catch()) || (self.prefs.is_some() && self.prefs_scroll.catch()) || {
                let k = &mut self.games.karaoke;
                self.view == View::Games && k.sing.is_none() && k.scroll.catch()
            };
        self.drags.retain(|d| d.id != id);
        self.drags.push(Drag { id, target, start: (x, y), last: (x, y), moved: caught, at: crate::clock::now() });
        self.hands_on(target);
        // A finger on a song's row gets it ready while it is still down: the tap that lifts it starts at once.
        match target {
            Some(Target::HubLoad(hit, _)) if !caught => self.hub.ready_on_touch(hit),
            Some(Target::SuggestLoad(n, _)) if !caught => self.hub.ready_suggested_on_touch(n),
            // A finger on an artist or an album asks for its page before it lifts: the page opens with it in.
            Some(Target::ListenWho(shelf, n)) if !caught => self.listen.online.warm_artist(shelf, usize::from(n)),
            Some(Target::ListenAlbum(n)) if !caught => self.listen.online.warm_album(usize::from(n)),
            Some(Target::ListenRecord(shelf, n)) if !caught => self.listen.online.warm_record(shelf, usize::from(n)),
            _ => {}
        }
        // A finger on the full-screen video's controls keeps them up; one on the bare picture is its tap's to tell.
        if self.listen.film_whole && target != Some(Target::ListenFilmWake) {
            self.listen.film_woke = Some(std::time::Instant::now());
        }
        // A double click on the music video gives it the whole screen, or gives it back, as a spread or a pinch.
        if id == u64::MAX && self.view == View::Lib && self.listen.film_spot.is_some_and(|r| r.hit(x, y)) {
            let now = crate::clock::now();
            let twice = self.listen.film_click.is_some_and(|t| now.saturating_duration_since(t) < DOUBLE_TAP);
            self.listen.film_click = (!twice).then_some(now);
            if twice {
                self.listen_film = !self.listen_film;
                self.listen.film_woke = Some(std::time::Instant::now());
                crate::log::note(if self.listen_film {
                    "full screen of the music video entered by a double click"
                } else {
                    "full screen of the music video left by a double click"
                });
                if let Some(d) = self.drags.last_mut() {
                    d.moved = true;
                    d.target = None;
                }
                return;
            }
        }
        if self.listen_pinch_starts() || self.wave_pinch_starts(id) {
            return;
        }
        if self.naming.is_some() && !matches!(target, Some(Target::NameField | Target::NameDone(_))) {
            self.end_naming(true);
        }
        // A touch away from the search box retracts it; it keeps all it showed for when the field is touched again.
        let menus = self.track_menu.is_some() || self.carry.is_some();
        if !menus && !matches!(target, Some(t) if crate::find::owns(t)) {
            self.find.open = false;
        }
        let was = (self.typing(), self.field());
        // A touch on the results keeps the keyboard up until it lifts: hidden at once, the window would resize
        // under the finger and the song it held would be lost, wanting a second touch.
        let results = self.search_focus && matches!(target, Some(Target::FindList | Target::FindBox));
        self.list_typing =
            target == Some(Target::ListSearch) || self.list_typing && target == Some(Target::SearchClear);
        self.search_focus =
            results || matches!(target, Some(Target::SearchFocus | Target::SearchClear | Target::ListSearch));
        self.hub.focus = matches!(target, Some(Target::HubFocus | Target::HubClear));
        self.listen.typing = matches!(target, Some(Target::ListenField | Target::ListenWipe));
        self.prepare.find.focus(target);
        self.keys_asked |= self.search_focus
            || self.hub.focus
            || self.listen.typing
            || self.prepare.find.typing.is_some()
            || target == Some(Target::NameField)
            || target == Some(Target::ListenFindBar);
        // A field touched again puts its caret under the finger, twice quickly chooses all; newly touched, its
        // caret goes to the end.
        if self.typing() {
            if was == (true, self.field()) && matches!(target, Some(Target::ListenField | Target::SearchFocus)) {
                let twice = self.field_tap.is_some_and(|t| t.elapsed() < DOUBLE_TAP);
                self.caret_to(x, false);
                if twice {
                    let (text, ..) = self.typed();
                    self.caret = crate::edit::Caret { at: text.chars().count(), anchor: 0 };
                }
                self.field_tap = (!twice).then(std::time::Instant::now);
            } else if was != (true, self.field()) {
                let (text, ..) = self.typed();
                self.caret = crate::edit::Caret::end(&text);
                self.typed_rev += 1;
            }
        }
        if self.view == View::Lib {
            self.listen.liquid.finger(id, (x, y));
            if matches!(target, Some(Target::ListenScroll(_))) {
                self.listen.liquid.puff(id, (x, y));
            }
        }
        if let Some(t) = target.filter(|_| !caught) {
            let again = self.last_press.is_some_and(|(last, at)| last == t && at.elapsed() < DOUBLE_TAP);
            self.last_press = (!again).then(|| (t, std::time::Instant::now()));
            if again {
                self.reset(t);
            }
            // The player's lists scroll under a finger: what it lands on opens only when it lifts without moving.
            // The visualizer's button likewise, as held it offers its ways instead.
            // Buttons that open a window when held act as the finger lifts.
            if !(self.view == View::Lib
                && matches!(
                    t,
                    Target::Shelf(_)
                        | Target::ListenHistory
                        | Target::ListenAccount(..)
                        | Target::ListenVis
                        | Target::ListenWords
                        | Target::ListenFilmWake
                ))
                && !Self::waits_for_lift(t)
                && !self.level_pad(t)
            {
                self.press(t, x, y);
            }
        }
    }

    /// Puts a knob or fader back where it starts out, as a double tap on it asks.
    fn reset(&mut self, t: Target) {
        match t {
            Target::Knob(d, k) => {
                self.decks[d].knobs[k] = 0.5;
                if k == 3 {
                    self.send(Command::Filter(d, 0.0));
                } else {
                    let eq = std::array::from_fn(|b| knob_gain(self.decks[d].knobs[2 - b]));
                    self.send(Command::Eq(d, eq));
                }
            }
            Target::Gain(d) => {
                self.decks[d].gain = 0.5;
                self.send_gain(d);
            }
            Target::Rate(d) => {
                self.glide[d] = None;
                self.decks[d].rate = 0.0;
                self.send(Command::Rate(d, 0.0));
            }
            Target::Crossfader if !self.crossfader_held() => {
                self.crossfader = 0.0;
                let x = self.crossfader_out();
                self.send(Command::Crossfader(x));
            }
            Target::FxMeta(d, slot) => {
                self.fx[d].0[slot].2 = 0.5;
                self.send(Command::Fx(d, FxSet::Meta(slot, 0.5)));
            }
            Target::FxMix(d) => {
                self.fx[d].1 = 1.0;
                self.send(Command::Fx(d, FxSet::Mix(1.0)));
            }
            Target::Pad(d, k) if self.level_pad(t) => {
                self.set_stem_level(d, k, 1.0);
                self.save_levels();
            }
            Target::SampleSet(k) => {
                self.set_sound(usize::from(k), if k == 1 { 1.0 } else { 0.0 });
                self.save_levels();
            }
            Target::FxLevel(d, slot) => {
                self.set_fx_more(d, slot, 0, 1.0);
                self.save_levels();
            }
            Target::FxDelay(d, slot) => {
                self.set_fx_more(d, slot, 1, 0.0);
                self.save_levels();
            }
            Target::FxParam(k) => {
                let v = self.fx_defaults()[k];
                self.fx_param(k, v);
            }
            Target::StationTime => {
                self.station.time = 0.5;
                self.send(Command::Station(Set::Params(0.5, self.station.xy.1)));
            }
            Target::Iso(k) => {
                self.station.iso[k] = 0.0;
                self.send(Command::Station(Set::Isolate(self.station.iso)));
            }
            Target::Pane(shape, _) => {
                self.splits[usize::from(shape)] = None;
                self.keep_panes();
            }
            Target::ListenSeam => self.listen.split.reset(),
            Target::ListsEdge => {
                self.lists_width = None;
                self.lists_hidden = false;
                self.keep_panes();
            }
            Target::SideEdge => {
                self.side_width = None;
                self.keep_panes();
            }
            _ => {}
        }
    }

    /// Keeps the DJ view's split and the sidebar's width for the next run.
    pub fn keep_panes(&self) {
        let mut text = crate::sugar::panes::written(&self.splits, self.lists_width);
        text += &crate::sugar::panes::side_written(self.side_width);
        crate::store::save_panes(&text);
    }

    /// The heights the DJ view's bands have in view shape `shape` now.
    pub fn pane_heights(&self, shape: usize) -> [f32; 3] {
        let h = crate::sugar::panes::heights(&self.pane_rooms[shape], self.splits[shape]);
        // The waveforms put away from the bar of the wide view give their room to the decks.
        if shape == 0 && !self.show_waves { [0.0, h[0] + h[1], h[2]] } else { h }
    }

    /// Lets go of every finger and the mouse, as when the window loses focus.
    pub fn release_all(&mut self) {
        self.keys_released();
        for d in &mut self.drags {
            d.moved = true;
        }
        while let Some(d) = self.drags.last() {
            let (id, y) = (d.id, d.last.1);
            self.release(id, y);
        }
        self.remember();
    }

    pub fn pointer_target(&mut self, t: Target) {
        self.press(t, 0.0, 0.0);
    }

    fn press(&mut self, t: Target, x: f32, y: f32) {
        // Any gesture on the app's own controls counts as the listener's hands for Flow's remix moments.
        self.flow_touch = Some(crate::clock::now());
        if self.float_press(t) {
            return;
        }
        // Asked to clear the history, anything else touched lets it be.
        self.clear_ask &= t == Target::HistoryClear;
        // A divider held is dragged from the heights it had as it was taken, so letting the finger wander and
        // come back puts it back.
        if let Target::Pane(shape, _) = t {
            self.pane_grab = Some((self.pane_heights(usize::from(shape)), y));
            return;
        }
        if t == Target::ListenSeam {
            self.listen.split.take(x);
            return;
        }
        if t == Target::SideEdge {
            let (room, start) = self.side_room;
            self.pane_grab =
                Some(([crate::sugar::panes::side_clamp(self.side_width.unwrap_or(start), room), 0.0, 0.0], x));
            return;
        }
        if t == Target::ListsEdge {
            let w = if self.lists_hidden { 0.0 } else { self.lists_width.unwrap_or(self.lists_room.1) };
            self.pane_grab = Some(([w, 0.0, 0.0], x));
            return;
        }
        match t {
            Target::Games(crate::games::Tap::Karaoke(crate::games::karaoke::Tap::Slide(w))) => self.karaoke_slide(w, x),
            Target::Games(crate::games::Tap::Karaoke(k)) if k.on_lift() => {}
            Target::Games(t) => self.games_tap(t),
            Target::Prepare(t) => {
                self.prepare.mix.tap = (x, y);
                self.prepare_press(t);
            }
            Target::Light(t) => self.light_press(t, x, y),
            Target::Create(t) => self.create_press(t, (x, y)),
            Target::Play(d) if self.decks[d].loaded.is_some() => {
                let on = !self.telemetry.decks[d].playing;
                self.focus = d;
                if on
                    && self.settings.on(crate::settings::Opt::SyncOnPlay)
                    && self.telemetry.decks[d.min(DECKS - 1) ^ 1].playing
                {
                    self.sync(d);
                }
                self.send(Command::Play(d, on));
                self.telemetry.decks[d].playing = on;
            }
            Target::Cue(d) => {
                self.focus = d;
                let cue = self.decks[d].cue;
                if self.telemetry.decks[d].playing {
                    self.send(Command::Play(d, false));
                    self.send(Command::Seek(d, cue));
                } else if (self.telemetry.decks[d].position - cue).abs() < 1.0 {
                    self.send(Command::Play(d, true));
                    self.decks[d].previewing = self.settings.get(crate::settings::Opt::CueMode) == 1;
                } else {
                    self.decks[d].cue = self.telemetry.decks[d].position;
                }
            }
            Target::KeyLock(d) => {
                let on = !self.decks[d].key_lock;
                self.decks[d].key_lock = on;
                self.send(Command::KeyLock(d, on));
            }
            Target::Pad(d, p) => {
                self.focus = d;
                match self.decks[d].mode {
                    Mode::Cues => self.hotcue(d, p),
                    Mode::Loops => self.auto_loop(d, p),
                    Mode::Samples => self.pad(d, p),
                    Mode::Fx => self.fx(d, p),
                    Mode::Stems => self.stem(d, p),
                }
            }
            Target::Mode(d, m) => {
                if m == Mode::Samples && self.decks[d].mode == m {
                    self.bank[d % 2] = (self.bank[d % 2] + 1) % BANKS;
                }
                self.decks[d].mode = m;
            }
            Target::PickerClose => self.picker = None,
            Target::SoundRec => self.sound_rec(),
            Target::CutOpen => self.cut_open(),
            Target::SoundImport => self.import(),
            Target::CutPlay => self.cut_play(),
            Target::CutSave => self.cut_save(),
            Target::CutReset => self.cut_reset(),
            Target::CutGain(up) => {
                if let Some(c) = &mut self.cut {
                    c.louder(if up { crate::sounds::GAIN_STEP } else { -crate::sounds::GAIN_STEP });
                }
            }
            Target::CutClose => self.cut_close(),
            Target::AutoDj => self.toggle_auto(),
            Target::MenuQueue => {
                if let Some(i) = self.track_menu.take() {
                    let e = &self.entries[i as usize];
                    self.queue.push((entry_key(e), vec![e.title.to_string(), e.artist.to_string()]));
                    self.queue_saved();
                }
            }
            Target::MenuSide => {
                if let Some(i) = self.track_menu.take() {
                    let e = &self.entries[i as usize];
                    let key = entry_key(e);
                    if !self.sidelist.iter().any(|(k, _)| *k == key) {
                        self.sidelist.push((key, vec![e.title.to_string(), e.artist.to_string()]));
                        crate::store::save_sidelist(&self.sidelist);
                    }
                }
            }
            Target::MenuLink => {
                if let (Some(i), Some(to)) = (self.track_menu.take(), self.about()) {
                    let (a, b) = (entry_key(&self.entries[to as usize]), entry_key(&self.entries[i as usize]));
                    if !crate::related::pair(&mut self.links, &a, &b) {
                        crate::related::unpair(&mut self.links, &a, &b);
                    }
                    crate::store::save_links(&self.links);
                }
            }
            Target::SideLoad(n, d) => {
                let at = self.sidelist.get(n).and_then(|(k, _)| self.entries.iter().position(|e| key_of(e) == *k));
                match at {
                    Some(i) => self.load_deck(d, i),
                    None => self.status = Some("That track is no longer in the collection".into()),
                }
            }
            Target::ListStep(down) => {
                let rows = self.side_rows[usize::from(self.side_tab != 0)];
                self.list_step(down, rows.max(1));
            }
            Target::SideRemove(n) if n < self.sidelist.len() => {
                self.sidelist.remove(n);
                crate::store::save_sidelist(&self.sidelist);
            }
            Target::SideToQueue => {
                self.queue.append(&mut self.sidelist);
                self.queue_saved();
                crate::store::save_sidelist(&self.sidelist);
            }
            Target::SideClear => {
                self.sidelist.clear();
                crate::store::save_sidelist(&self.sidelist);
            }
            Target::RelatedLoad(n, d) => {
                if let Some(&i) = self.related_rows().get(n) {
                    self.load_deck(d, i as usize);
                }
            }
            Target::SuggestLoad(n, d) => self.hub.fetch_suggested(n, d),
            Target::RelatedRow(_) | Target::SuggestRow(_) => {}
            Target::Unlink(n) => {
                if let (Some(to), Some(&i)) = (self.about(), self.related().0.get(n)) {
                    let (a, b) = (entry_key(&self.entries[to as usize]), entry_key(&self.entries[i as usize]));
                    crate::related::unpair(&mut self.links, &a, &b);
                    crate::store::save_links(&self.links);
                }
            }
            Target::QueueRemove(n) if n < self.queue.len() => {
                self.queue.remove(n);
                self.queue_saved();
            }
            Target::QueueRemoveAll => self.queue_remove_all(),
            Target::QueueUndo => self.queue_undo_all(),
            Target::QueueClear => {
                self.order_menu = false;
                self.queue.clear();
                self.queue_saved();
            }
            Target::MixNow => self.mix_now(),
            Target::MixSkip => self.mix_skip(),
            // The tab of the page shown, pressed again, takes that page to its top or looks again.
            Target::ListenTab(n) if n == self.listen_tab && self.view == View::Lib && !self.listen.open => {
                self.tab_again(std::time::Instant::now());
            }
            Target::ListenTab(n) => {
                // The library is all of it; a list left open on the Lists page closes as it is touched again.
                if (n == LISTEN_LIBRARY || n == LISTEN_LISTS && self.listen_tab == LISTEN_LISTS) && self.listen_list {
                    self.close_listen_list();
                } else if n == LISTEN_LIBRARY && self.shelf != Shelf::Tracks {
                    self.shelf = Shelf::Tracks;
                    let q = std::mem::take(&mut self.query);
                    self.search(q);
                }
                self.listen_tab = n;
                self.listen.online.pages.clear();
            }
            Target::ListenBack => self.listen_back(),
            Target::ListenListBack => self.close_listen_list(),
            Target::ListenHistory => {
                self.clear_ask = false;
                self.listen.scroll[crate::listen::SCROLL_HISTORY] = Default::default();
                self.press(Target::Shelf(Shelf::History), x, y);
            }
            Target::HistorySide(n) => {
                self.history_side = n;
                self.listen.scroll[crate::listen::SCROLL_HISTORY] = Default::default();
            }
            Target::HistoryClear if self.clear_ask => {
                self.clear_ask = false;
                self.plays.clear();
                self.history.clear();
                let q = std::mem::take(&mut self.query);
                self.search(q);
            }
            Target::HistoryClear => self.clear_ask = true,
            Target::NameDone(keep) => self.end_naming(keep),
            Target::MenuPlayNow => {
                if let Some(i) = self.track_menu.take() {
                    self.listen_play(i as usize);
                }
                self.submenu = None;
            }
            Target::MenuListenQueue => {
                if let Some(i) = self.track_menu.take() {
                    self.listen_enqueue(Target::ListenSong(i));
                }
                self.submenu = None;
            }
            Target::ListenFollow => self.listen.online.follow(),
            Target::ListenListShuffle => self.listen_list_shuffle(),
            Target::ListenWipe => self.listen.type_words(String::clear),
            Target::ListenPrev => self.listen_prev(false),
            Target::ListenToggle => self.listen_toggle(),
            Target::ListenNext => self.listen_next(),
            Target::ListenAll if !self.list_rows.is_empty() => self.list_play(false),
            Target::ListenShuffleAll if !self.list_rows.is_empty() => self.list_play(true),
            Target::ListenAll => {
                self.listen.shuffle = None;
                if let Some(&i) = self.shown.first() {
                    self.listen_play(i as usize);
                }
            }
            Target::ListenShuffleAll => {
                let len = self.shown.len();
                let stride = crate::listen::Player::stride(len);
                // The stride is as good as a throw of dice for where to start.
                self.listen.shuffle = Some((stride * 7 % len.max(1), stride));
                if let Some(&i) = self.shown.get(stride * 7 % len.max(1)) {
                    self.listen_play(i as usize);
                }
            }
            // Over the full-screen video the mic puts away whatever words show, or brings back the way last chosen.
            Target::ListenWords if self.listen_film => {
                let shown = self.listen_words || self.film_lines;
                self.listen_words_mode(if shown { 0 } else { self.film_pick });
            }
            Target::ListenWords => self.listen_words = !self.listen_words,
            Target::ListenOpen => self.listen.open = true,
            Target::ListenClose => {
                self.listen.open = false;
                self.listen.queue = false;
            }
            Target::ListenBy(k) => {
                let playing = self.listen_live().and_then(|d| self.decks[d].loaded.as_ref());
                let name =
                    playing.and_then(|l| library::credits(&l.entry.artist).nth(usize::from(k)).map(str::to_owned));
                if let Some(name) = name {
                    let from = self.listen.scroll[crate::listen::SCROLL_ARTIST].at;
                    self.listen.online.open_named(name, from);
                    self.listen.scroll[crate::listen::SCROLL_ARTIST] = Default::default();
                    (self.listen.open, self.listen.queue, self.listen_full) = (false, false, false);
                }
            }
            Target::ListenQueue => {
                self.listen.queue = !self.listen.queue;
                self.listen.online.alike.open &= !self.listen.queue;
            }
            Target::ListenAlike => {
                // One panel at a time: the related songs take the place of what plays next.
                let a = &mut self.listen.online.alike;
                a.open = !a.open;
                self.listen.queue &= !a.open;
                self.listen.scroll[crate::listen::SCROLL_ALIKE] = Default::default();
                if a.open {
                    self.listen_full = false;
                    self.listen.film_woke = Some(std::time::Instant::now());
                }
            }
            Target::ListenVis => {
                self.listen_vis = !self.listen_vis;
                if !self.listen_vis {
                    self.listen_video(false);
                    self.listen_film = false;
                }
                let mode = if self.listen_video { 3 } else { 1 + u8::from(self.listen_vis_bare) };
                self.settings.set(crate::settings::Opt::ListenVis, if self.listen_vis { mode } else { 0 });
            }
            Target::ListenFull => self.listen_full = !self.listen_full,
            Target::ListenFilm => {
                self.listen_film = !self.listen_film;
                self.listen.film_woke = Some(std::time::Instant::now());
                crate::log::note(if self.listen_film {
                    "full screen asked for the music video by its mark"
                } else {
                    "full screen of the music video left by its mark"
                });
            }
            Target::ListenFind => self.film_find(!self.film_finding()),
            Target::ListenFindBar => {}
            Target::ListenFindOff => self.film_find(false),
            Target::ListenFilmWake => {
                let now = std::time::Instant::now();
                let awake = self.listen.film_woke.is_some_and(|t| now.duration_since(t) < crate::listen::FILM_AWAKE);
                self.listen.film_woke = if awake { None } else { Some(now) };
            }
            Target::ListenShuffle => self.listen_shuffle(),
            Target::ListenRepeat => {
                self.listen.repeat = (self.listen.repeat + 1) % 3;
                let how = ["Songs come round again", "This song comes round again", "Stops after the last song"];
                self.toast = Some((how[usize::from(self.listen.repeat)].into(), crate::clock::now()));
            }
            Target::ListenLike => self.listen_like(),
            // A finger holds the thumb to grow it, the burst on lifting; a key gives a tap at once.
            Target::FlowThumb(up) if self.pressed(t) => {
                self.listen.cheer.hold(up, self.settings.on(crate::settings::Opt::Calm))
            }
            Target::FlowThumb(up) => self.flow_thumb(up, 1),
            Target::ListenSleep => self.listen_sleep(),
            Target::ListenMenuOff => self.listen.menu = None,
            Target::ListenVisOff => self.listen.vis_pick = None,
            Target::ListenWordsOff => self.listen.words_pick = None,
            Target::ListenWordsMode(n) => self.listen_words_mode(n),
            Target::ListenVisMode(n) => self.listen_vis_mode(n),
            Target::ListenMenu(n) => self.listen_menu(usize::from(n)),
            Target::OrderMenu => {
                self.order_menu = true;
                // The menu hangs under its button, clear of the row it belongs to.
                self.menu_at = self.rect_of(t).map_or((x, y), |r| (r.x, r.y + r.h + 2.0));
            }
            Target::MixOrder(order) => {
                self.order_menu = false;
                self.mix_order(order);
            }
            Target::MixMenu(o) => {
                self.mix_menu = Some(o);
                self.menu_at = self.rect_of(t).map_or((x, y), |r| (r.x, r.y + r.h + 2.0));
            }
            Target::MixPick(o, v) => {
                self.mix_menu = None;
                self.settings.set(o, v);
            }
            Target::Cycle(o) => {
                let choices = match crate::settings::spec(o).kind {
                    crate::settings::Kind::Switch => 2,
                    crate::settings::Kind::Segmented(c) | crate::settings::Kind::Menu(c) => c.len() as u8,
                };
                self.settings.set(o, (self.settings.get(o) + 1) % choices);
                if o == crate::settings::Opt::ListenMix
                    && self.flow_on()
                    && let Some(i) = self.listen_live().and_then(|d| self.listen_index(d))
                {
                    self.flow_reseed(i as usize);
                }
            }
            Target::Quit => {
                self.dismiss();
                self.ask_quit();
            }
            Target::QuitNow => self.quit = true,
            Target::QuitCancel => self.quit_ask = false,
            Target::Tour => {
                self.app_menu = false;
                self.submenu = None;
                self.tour = if self.tour.is_some() { None } else { Some(0) };
            }
            Target::Mini => {
                self.app_menu = false;
                self.submenu = None;
                self.mini = !self.mini;
            }
            Target::TourSkip => self.tour = self.tour.map(|at| (at + 1).min(crate::tour::STEPS.len() - 1)),
            Target::Open(n) => {
                self.app_menu = false;
                if n == 4 {
                    let text = crate::log::tail();
                    self.status = Some(
                        if text.is_empty() {
                            "The log is empty. Switch on Keep a Log first"
                        } else if crate::open::send(&text) {
                            return;
                        } else {
                            "Nothing on this system opens that"
                        }
                        .into(),
                    );
                    return;
                }
                let what = match n {
                    0 => Some(crate::open::HOME.to_string()),
                    1 => Some(crate::open::ISSUES.to_string()),
                    // The folder the user's own pad sounds go in, made on first asking.
                    3 => crate::store::dir().map(|d| d.join("samples")).and_then(|d| {
                        std::fs::create_dir_all(&d).ok()?;
                        Some(d.to_string_lossy().into_owned())
                    }),
                    _ => crate::store::dir().map(|d| d.to_string_lossy().into_owned()),
                };
                if !what.is_some_and(|w| crate::open::open(&w)) {
                    self.status = Some("Nothing on this system opens that".into());
                }
            }
            Target::Find => {
                self.app_menu = false;
                self.view = View::Lib;
                self.search_focus = true;
            }
            Target::LoadPick(d) => {
                self.app_menu = false;
                self.load_pick(d);
            }
            Target::Jog(d) => self.focus = d,
            Target::Browse(d) => {
                self.focus = d;
                self.scroll = 0.0;
                self.browser = if self.browser == Some(d) { None } else { Some(d) };
            }
            Target::CloseBrowser => self.browser = None,
            Target::CueMenuClose => {
                self.cue_menu = None;
                self.submenu = None;
            }
            Target::Submenu(n) => self.submenu = Some(n),
            Target::AppMenu => {
                self.app_menu = !self.app_menu;
                self.submenu = None;
            }
            Target::Update(0) => crate::update::check(),
            Target::Update(n) => {
                // Nothing closes while a deck plays: the button says so rather than stop the music.
                let playing = self.telemetry.decks.iter().any(|d| d.playing);
                if playing {
                    crate::update::fetch_now();
                } else {
                    let closes = if n == 1 {
                        crate::update::relaunch()
                    } else {
                        crate::update::install() && crate::update::closes_to_install()
                    };
                    if closes {
                        self.quit = true;
                    }
                }
            }
            Target::Prefs(n) => {
                self.check_health();
                let n = usize::from(n);
                crate::prefs::turn(self, n);
                self.prefs = Some(n);
                self.prefs_scroll = Default::default();
                self.app_menu = false;
                self.pref_menu = None;
                self.submenu = None;
            }
            Target::Layer(side) => {
                if let Some(l) = self.layer.get_mut(side) {
                    *l = !*l;
                }
            }
            Target::Bind(action) => self.binding = (self.binding != Some(action)).then_some(action),
            Target::BindReset => {
                self.binds.clear();
                self.binding = None;
                crate::store::save_keys(&self.binds);
            }
            Target::PrefsClose => {
                self.binding = None;
                self.ctl_pick = None;
                if self.pref_menu.take().is_none() && self.page_menu.take().is_none() {
                    self.prefs = None;
                }
            }
            // Settings rows act on release, so a drag over them scrolls instead.
            Target::Pref(_) | Target::PrefPick(..) | Target::PrefsScroll | Target::CtlMapping(_) => {}
            Target::CtlPicked => {
                self.ctl_pick = None;
                self.prefs_scroll.glide_up(crate::prefs::JUMP);
            }
            Target::CtlLook => {
                if let Some(d) = &self.desk {
                    d.refresh();
                }
                self.status = Some("Looking for controllers".into());
            }
            Target::XyHold => {
                self.station.hold = !self.station.hold;
                if !self.station.hold {
                    self.xy_let_go();
                }
            }
            Target::XyAim => {
                self.xy_let_go();
                let decks = if self.four() { DECKS } else { 2 };
                self.station.aim = (self.station.aim + 1) % (decks + 1);
            }
            Target::XyReset => {
                if self.station.before.is_none()
                    && let Some(d) = self.station.aim.checked_sub(1)
                {
                    self.xy_set(d, 0.5, 0.0);
                }
                self.xy_let_go();
                self.station.xy = (0.5, 0.5);
            }
            Target::RateHome(d) => {
                if self.decks[d].rate != 0.0 {
                    self.glide[d] = Some((self.decks[d].rate, std::time::Instant::now()));
                }
            }
            Target::PickerPreview => match self.picker {
                Some((STUDIO_PICK, p)) => {
                    let item = format!("pad{}_tap", p + 1);
                    self.ctl_set(djsugar_engine::pad_seq::GROUP, &item, 1.0);
                    self.ctl_set(djsugar_engine::pad_seq::GROUP, &item, 0.0);
                }
                Some((d, p)) => self.sample(self.pads[d % 2][p], Some(pad_slot(d, p))),
                None => {}
            },
            Target::PickerTab(t) => {
                self.picker_tab = usize::from(t);
                self.picker_scroll = 0.0;
            }
            Target::PrefPad(d, slot) => {
                self.back_to_prefs = self.prefs.take();
                self.open_picker(usize::from(d), usize::from(slot));
            }
            Target::PrefFx(d, slot) => {
                self.back_to_prefs = self.prefs.take();
                self.menu_at = (x, y);
                self.fx_menu = Some((usize::from(d), usize::from(slot)));
            }
            Target::RouteDevice(i) => self.open_page_menu(PageMenu::Device(i), t),
            Target::RouteRole(i) => self.open_page_menu(PageMenu::Role(i), t),
            Target::RouteChannels(i) => self.open_page_menu(PageMenu::Channels(i), t),
            Target::ClockPick => self.open_page_menu(PageMenu::Clock, t),
            Target::MenuPick(n) => self.menu_pick(usize::from(n)),
            Target::RouteHold(i, more) => {
                if let Some(o) = self.outs.get_mut(usize::from(i)) {
                    let step = if more { 0.005 } else { -0.005 };
                    o.hold = (o.hold + step).clamp(0.0, djsugar_engine::MAX_ROUTE_DELAY);
                    djsugar_engine::set_route_delay(usize::from(i), o.hold);
                    crate::settings::set_outputs(&self.outs);
                    crate::settings::remember_holds(&self.outs[usize::from(i)..=usize::from(i)]);
                }
            }
            Target::RouteDrop(i) if i > 0 && usize::from(i) < self.outs.len() => {
                self.outs.remove(usize::from(i));
                self.apply_outputs();
            }
            Target::RouteAdd => {
                use djsugar_engine::Role;
                let role =
                    if self.outs.iter().any(|o| o.role == Role::Headphones) { Role::Booth } else { Role::Headphones };
                let names: Vec<String> = djsugar_engine::output_devices().into_iter().map(|d| d.name).collect();
                let device = match names.into_iter().find(|n| self.outs.iter().all(|o| &o.device != n)) {
                    Some(free) => free,
                    None => self.outs[0].device.clone(),
                };
                let pair = self.outs.iter().filter(|o| o.device == device).map(|o| o.pair + 1).max().unwrap_or(0);
                let hold = crate::settings::known_hold(&device).unwrap_or(0.0);
                self.outs.push(crate::settings::Out { role, device, pair, hold });
                self.apply_outputs();
            }
            Target::PhonesAdd if self.outs.iter().all(|o| o.role != djsugar_engine::Role::Headphones) => {
                let devices = djsugar_engine::output_devices();
                let main = self.outs.first().map(|o| o.device.clone()).unwrap_or_default();
                let used = |n: &str| self.outs.iter().filter(|o| o.device == n).map(|o| o.pair + 1).max().unwrap_or(0);
                let room = |n: &str| devices.iter().find(|d| d.name == n).map_or(2, |d| d.channels) / 2;
                let device = if used(&main) < room(&main) {
                    main
                } else {
                    let free = devices.iter().find(|d| self.outs.iter().all(|o| o.device != d.name));
                    free.map_or(main, |d| d.name.clone())
                };
                let pair = used(&device);
                let hold = crate::settings::known_hold(&device).unwrap_or(0.0);
                self.outs.push(crate::settings::Out { role: djsugar_engine::Role::Headphones, device, pair, hold });
                self.apply_outputs();
            }
            Target::Calibrate if self.calibrating.is_none() => self.start_calibrating(),
            Target::MicPick => self.open_page_menu(PageMenu::Mic, t),
            Target::CountryPick => self.open_page_menu(PageMenu::Country(None), t),
            Target::BleSearch => {
                if let Some(d) = &self.desk {
                    d.search_bluetooth();
                }
            }
            Target::ClearStems => {
                let keep = self
                    .decks
                    .iter()
                    .filter_map(|d| d.loaded.as_ref()?.entry.path().map(std::path::Path::to_path_buf))
                    .collect();
                crate::small_cache::clear(Some(keep));
            }
            Target::ClearSmall => crate::small_cache::clear(None),
            Target::ExportJournal => self.export_journal(),
            Target::LastFmUser => {
                self.name_buf = crate::flow::history::lastfm_user();
                self.naming = Some(Shelf::Tracks);
                self.naming_lastfm = true;
            }
            Target::MapImport => {
                self.app_menu = false;
                self.import_mapping();
            }
            // The list's rows act on release, so a drag over them scrolls instead.
            Target::Interop(crate::interop::Tap::Row(_) | crate::interop::Tap::File | crate::interop::Tap::List) => {}
            Target::Interop(tap) => self.interop_tap(tap),
            Target::MapExport(n) => self.export_mapping(usize::from(n)),
            Target::MapDelete(n) => {
                let Some(desk) = &self.desk else { return };
                let Some(m) = desk.own().into_iter().nth(usize::from(n)) else { return };
                if self.ctl_sure.as_deref() == Some(m.id.as_str()) {
                    self.ctl_sure = None;
                    self.status = Some(match desk.delete(&m.id) {
                        Ok(()) => format!("Deleted {}", m.name),
                        Err(why) => why,
                    });
                } else {
                    self.ctl_sure = Some(m.id);
                }
            }
            Target::CtlEdit(n) => self.open_editor(usize::from(n)),
            Target::CtlMenu(n) => self.open_page_menu(PageMenu::Mapping(n), t),
            Target::Ed(e) => self.editor_tap(e, x, y),
            Target::Rescan => {
                self.app_menu = false;
                self.status = Some(if self.scan() { LOOKING.into() } else { "No music folders to look in".into() });
            }
            Target::MenuBody => {}
            Target::Grid(d) if self.decks[d].loaded.is_some() => {
                self.grid_menu = Some(d);
                self.submenu = None;
            }
            Target::GridClose => {
                self.grid_menu = None;
                self.submenu = None;
            }
            Target::SearchFocus => self.find.open = self.view != View::Games && !self.query.trim().is_empty(),
            Target::ListSearch => {}
            Target::HubFocus | Target::Lyrics => {}
            Target::SearchClear => self.search(String::new()),
            Target::FindBack => self.find.back(),
            Target::FindGrow => self.find.grow(),
            Target::FindReset => self.find.reset(),
            Target::FindBox | Target::FindList | Target::FindEdge => {}
            Target::HubClear => self.hub.query.clear(),
            Target::HubService(sv) => self.hub.switch(sv),
            Target::Filter(n) => {
                self.filters ^= 1 << n;
                let q = std::mem::take(&mut self.query);
                self.search(q);
            }
            Target::StreamAll | Target::StreamFrom(_) => {
                match t {
                    Target::StreamFrom(sv) => self.hub.switch(sv),
                    _ => self.hub.switch_all(),
                }
                // Under the decks the browser shows the service in place; the
                // decks stay where they are unless the browser is expanded.
                if self.view == View::Dj {
                    self.lib_hub = true;
                } else {
                    self.view = View::Stream;
                }
            }
            Target::HubSearch => {
                self.hub.focus = false;
                self.hub_pick = None;
                self.hub.search();
            }
            Target::HubList => {}
            Target::HubRecent(n) => {
                self.hub.focus = false;
                self.hub.again(usize::from(n));
            }
            Target::HubForget => self.hub.forget(),
            Target::HubHome(n) => {
                self.hub.focus = false;
                self.hub.home_search(usize::from(n));
            }
            Target::HubMeant => {
                self.hub.focus = false;
                self.hub.take_meant();
            }
            Target::HubStop(n) => self.hub.stop(usize::from(n)),
            Target::HearStop => {
                if let Some((file, _)) = &self.hearing {
                    crate::lyrics::call_off(file);
                }
            }
            Target::HubLoad(hit, _) if self.view == View::Lib => {
                self.listen_new_station();
                let d = self.listen_deck();
                self.listen_start = Some((d, self.decks[d].load_number, std::time::Instant::now()));
                self.mix_held[d] = None;
                self.hub.fetch(hit, d);
            }
            Target::HubLoad(hit, deck) => self.hub.fetch(hit, deck),
            Target::HubSignIn => self.hub.sign_in(),
            Target::InstagramSignIn => {
                crate::hub::instagram_asked();
                self.hub.service = crate::hub::Service::Instagram;
                self.hub.sign_in();
            }
            Target::HubSignOut => {
                self.listen.online.signed_out(self.hub.service);
                self.hub.sign_out();
            }
            Target::HubShow(n) => self.hub.show([crate::spotify::LIKED, crate::spotify::LISTS][usize::from(n.min(1))]),
            Target::HubOpen(hit) => self.hub.open(hit),
            Target::HubSongs(hit) => self.hub.mix_songs(hit),
            Target::HubChannels => {
                self.channel_menu = true;
                self.menu_at = self.rect_of(t).map_or((x, y), |r| (r.x, r.y + r.h + 2.0));
            }
            Target::HubChannel(n) => {
                self.channel_menu = false;
                self.hub.choose(usize::from(n));
            }
            Target::ListenAccount(sv, playlists) => {
                let Some(&sv) = crate::hub::Service::ALL.get(usize::from(sv)) else { return };
                let list = if playlists { crate::spotify::LISTS } else { crate::spotify::LIKED };
                let title = if playlists { "Playlists" } else { "Liked" };
                let ask = self.hub.list_asker(sv, list);
                self.listen.online.open_list(&format!("{} {title}", sv.title()), (sv, list), playlists, ask, 0.0);
                self.listen.scroll[crate::listen::SCROLL_ARTIST] = Default::default();
            }
            Target::Shelf(sh) => {
                if self.view == View::Stream {
                    self.view = View::Lib;
                }
                // In the player a list opens on the Lists page as a page of its own, with the way back to them.
                if self.view == View::Lib {
                    self.listen_list = sh != Shelf::Tracks;
                    self.listen_tab = if self.listen_list { LISTEN_LISTS } else { LISTEN_LIBRARY };
                    self.listen.scroll[crate::listen::SCROLL_LIBRARY] = Default::default();
                    self.scroll = 0.0;
                }
                self.lib_hub = false;
                self.shelf = sh;
                self.selected = None;
                let q = std::mem::take(&mut self.query);
                self.search(q);
            }
            Target::NewPlaylist => {
                let name = format!("Playlist {}", self.playlists.len() + 1);
                self.playlists.push((name, Vec::new()));
                crate::store::save_playlists(&self.playlists);
                self.list_op(self.playlists.len() - 1, ListOp::Rename);
            }
            Target::MenuDeck(d) => {
                if let Some(i) = self.track_menu.take() {
                    self.load_deck(d, i as usize);
                }
            }
            Target::FxOn(d, slot) => {
                let on = !self.fx[d].0[slot].1;
                self.fx[d].0[slot].1 = on;
                self.send(Command::Fx(d, FxSet::On(slot, on)));
            }
            Target::FxName(d, slot) => {
                self.fx_menu = Some((d, slot));
                self.menu_at = (x, y);
            }
            Target::FxEdit(d, slot) => {
                self.fx_menu = None;
                self.submenu = None;
                self.fx_edit = Some((d, slot));
                self.fx_params = self.fx_defaults();
                self.menu_at = (x, y);
            }
            Target::FxPick(d, slot, k) => {
                self.fx_menu = None;
                self.submenu = None;
                self.fx[d].0[slot].0 = k;
                self.send(Command::Fx(d, FxSet::Kind(slot, k)));
                if !self.fx[d].0[slot].1 && k > 0 {
                    self.fx[d].0[slot].1 = true;
                    self.send(Command::Fx(d, FxSet::On(slot, true)));
                }
            }
            Target::MenuTag(t) => {
                if let (Some(i), Some((_, keys))) = (self.track_menu, self.tags.get_mut(t)) {
                    let k = entry_key(&self.entries[i as usize]);
                    match keys.iter().position(|x| *x == k) {
                        Some(at) => {
                            keys.remove(at);
                        }
                        None => keys.push(k),
                    }
                    crate::store::save_tags(&self.tags);
                    if self.shelf == Shelf::Tag(t) {
                        let q = std::mem::take(&mut self.query);
                        self.search(q);
                    }
                }
            }
            Target::NewTag => {
                let keys = self.track_menu.map(|i| vec![entry_key(&self.entries[i as usize])]).unwrap_or_default();
                self.tags.push((format!("Tag {}", self.tags.len() + 1), keys));
                crate::store::save_tags(&self.tags);
                self.track_menu = None;
                self.submenu = None;
                self.name_buf.clone_from(&self.tags[self.tags.len() - 1].0);
                self.naming = Some(Shelf::Tag(self.tags.len() - 1));
                self.folded &= !(1 << 5);
            }
            Target::RenameTag(t) if t < self.tags.len() => {
                self.tag_menu = None;
                self.name_buf.clone_from(&self.tags[t].0);
                self.naming = Some(Shelf::Tag(t));
            }
            Target::DeleteTag(t) if t < self.tags.len() => {
                self.tags.remove(t);
                crate::store::save_tags(&self.tags);
                self.tag_menu = None;
                if let Shelf::Tag(x) = self.shelf {
                    self.shelf = match x.cmp(&t) {
                        std::cmp::Ordering::Equal => Shelf::Tracks,
                        std::cmp::Ordering::Greater => Shelf::Tag(x - 1),
                        std::cmp::Ordering::Less => self.shelf,
                    };
                    let q = std::mem::take(&mut self.query);
                    self.search(q);
                }
            }
            Target::MenuToggle(p) => {
                if let (Some(i), Some((_, keys))) = (self.track_menu, self.playlists.get_mut(p)) {
                    let k = entry_key(&self.entries[i as usize]);
                    match keys.iter().position(|x| *x == k) {
                        Some(at) => {
                            keys.remove(at);
                        }
                        None => keys.push(k),
                    }
                    crate::store::save_playlists(&self.playlists);
                    if self.shelf == Shelf::Playlist(p) {
                        let q = std::mem::take(&mut self.query);
                        self.search(q);
                    }
                }
            }
            Target::MenuPlay(d) => {
                if let Some(i) = self.track_menu.take() {
                    self.load_deck(d, i as usize);
                    self.play_on_load = Some(d);
                }
            }
            Target::MenuRate(n) | Target::MenuColour(n) => {
                if let Some(i) = self.track_menu {
                    let key = entry_key(&self.entries[i as usize]);
                    let mut saved = self.store.get(&key).unwrap_or_default();
                    if let Target::MenuRate(_) = t {
                        saved.rating = if saved.rating == n { 0 } else { n };
                    } else {
                        saved.colour = n;
                    }
                    self.store.put(&key, saved);
                }
            }
            Target::MenuArtist | Target::MenuFolder => {
                if let Some(i) = self.track_menu.take() {
                    let e = &self.entries[i as usize];
                    let mut q = if t == Target::MenuArtist { e.artist.to_string() } else { e.folder.to_string() };
                    if self.view == View::Lib && t == Target::MenuArtist {
                        // The player goes to the artist's songs on its library page, as a touch on their name does.
                        q = library::credits(&e.artist).next().map_or(q, library::by);
                        self.listen_tab = LISTEN_LIBRARY;
                        self.listen_list = false;
                    }
                    self.shelf = Shelf::Tracks;
                    self.view = View::Lib;
                    self.search(q);
                }
            }
            Target::MenuLyrics(n) => {
                if let Some(i) = self.track_menu.take() {
                    self.fix_song(i as usize, n);
                }
            }
            Target::MenuWrongSong => {
                if let Some(i) = self.track_menu.take() {
                    self.fix_song(i as usize, 4);
                }
            }
            Target::MenuAnalyze => {
                if let Some(i) = self.track_menu.take() {
                    self.analyze_one(i);
                }
            }
            Target::MenuRemove => {
                if let (Some(i), Shelf::Playlist(p)) = (self.track_menu.take(), self.shelf) {
                    let k = entry_key(&self.entries[i as usize]);
                    if let Some((_, keys)) = self.playlists.get_mut(p) {
                        keys.retain(|x| *x != k);
                    }
                    crate::store::save_playlists(&self.playlists);
                    let q = std::mem::take(&mut self.query);
                    self.search(q);
                }
            }
            Target::ListOp(n, op) => {
                self.list_menu = None;
                self.list_op(n, op);
            }
            Target::MenuClose => {
                self.column_menu = false;
                self.order_menu = false;
                self.channel_menu = false;
                self.mix_menu = None;
                self.chip_menu = None;
                self.tag_menu = None;
                self.fx_menu = None;
                self.beat_menu = false;
                self.fx_edit = None;
                self.list_menu = None;
                self.track_menu = None;
                self.submenu = None;
            }
            Target::Scene(i) => {
                self.station.scene = Scene::ALL[i.min(Scene::ALL.len() - 1)];
                self.send(Command::Station(Set::Scene(self.station.scene)));
            }
            Target::Release(i) => {
                self.station.release = [Release::Brake, Release::Echo, Release::BackSpin][i.min(2)];
                self.station.iso = [0.0; 3];
                self.send(Command::Station(Set::Release(self.station.release)));
            }
            Target::Record => {
                if let Some(file) = self.recorder.take() {
                    self.status = Some(format!("Recording saved: {}", file.display()));
                    self.send(Command::Record(false));
                    self.scan();
                } else if let Some(dir) = library::recordings_dir() {
                    if let Some(c) = &self.control {
                        c.record_into(dir);
                    }
                    self.send(Command::Record(true));
                    match self.control.as_ref().map(Control::recording) {
                        Some(Ok((file, _))) => self.recorder = Some(file),
                        Some(Err(why)) => {
                            self.status = Some(format!("Could not record: {}", why.as_deref().unwrap_or("no file")));
                        }
                        None => {}
                    }
                }
            }
            Target::XfadeStep(by) if !self.crossfader_held() => {
                self.crossfader = (self.crossfader + f32::from(by) * 0.1).clamp(-1.0, 1.0);
                let x = self.crossfader_out();
                self.send(Command::Crossfader(x));
            }
            Target::Sort(c) => {
                self.sort = if self.sort.0 == c { (c, !self.sort.1) } else { (c, true) };
                let q = std::mem::take(&mut self.query);
                self.search(q);
            }
            Target::LoadSelected(d) => {
                if let Some(i) = self.selected {
                    self.load_deck(d, i as usize);
                }
            }
            Target::GridOp(op) => {
                if let Some(d) = self.grid_menu {
                    self.grid_edit(d, op);
                }
            }
            Target::CaptureStem => {
                use crate::flow::capture::Stem;
                let at = Stem::ALL.iter().position(|&x| x == self.capture_stem).unwrap_or(0);
                self.capture_stem = Stem::ALL[(at + 1) % Stem::ALL.len()];
            }
            Target::CaptureBars(n) => {
                if let Some(d) = self.grid_menu.take() {
                    let bars = crate::flow::capture::MENU_BARS[usize::from(n).min(3)];
                    self.capture_now(d, bars, self.capture_stem);
                }
            }
            Target::CueColour(c) => {
                if let Some((d, p, ..)) = self.cue_menu.take() {
                    self.decks[d].cue_colours[p] = c;
                }
            }
            Target::CueClear => {
                if let Some((d, p, ..)) = self.cue_menu.take() {
                    self.decks[d].cues[p] = None;
                    self.decks[d].cue_ends[p] = None;
                }
            }
            Target::View(v) => {
                if self.view != v {
                    self.view_at = Some(crate::clock::now());
                }
                self.view = v;
            }
            Target::ToggleFx => self.show_fx = !self.show_fx,
            Target::ToggleSamplers => self.show_samplers = !self.show_samplers,
            Target::ToggleWaves => self.show_waves = !self.show_waves,
            Target::ToggleExpand => self.lib_expanded = !self.lib_expanded,
            Target::ToggleSide => {
                self.side_panel = !self.side_panel;
                self.save_panels();
            }
            Target::ListsTab(n) => {
                self.lists_tab = n;
                let sh = if n == 1 { Shelf::History } else { Shelf::Tracks };
                if self.shelf != sh {
                    self.press(Target::Shelf(sh), x, y);
                }
            }
            Target::ToggleLists => self.lists_hidden = !self.lists_hidden,
            Target::ToggleFilters => self.filter_bar = !self.filter_bar,
            Target::BarMenu(n) => {
                let t = Target::BarMenu(n);
                match n {
                    0 => {
                        let at = self.rect_of(t).map_or((x, y), |r| (r.x, r.y + r.h + 2.0));
                        self.pref_menu = Some((crate::settings::Opt::WaveLook, at.0, at.1));
                    }
                    1 => self.open_page_menu(PageMenu::Mic, t),
                    _ => {
                        let main = self.outs.iter().position(|o| o.role == djsugar_engine::Role::Master).unwrap_or(0);
                        self.open_page_menu(PageMenu::Device(main as u8), t);
                    }
                }
            }
            Target::BeatFxName => {
                self.beat_menu = true;
                self.menu_at = (x, y);
            }
            Target::BeatFxPick(k) => {
                self.beat_menu = false;
                self.submenu = None;
                self.beat_fx.kind = k;
                let unit = djsugar_engine::BEAT_FX_UNIT;
                // The engine starts each effect at its own length, which comes back with the mixer.
                self.send(Command::Fx(unit, FxSet::Kind(0, k)));
            }
            Target::BeatFxRoute(r) => {
                self.beat_fx.route = r;
                for d in 0..2 {
                    self.send(Command::Fx(djsugar_engine::BEAT_FX_UNIT, FxSet::Route(d, r & (1 << d) != 0)));
                }
            }
            Target::BeatFxOn => {
                self.beat_fx.on = !self.beat_fx.on;
                self.send(Command::Fx(djsugar_engine::BEAT_FX_UNIT, FxSet::On(0, self.beat_fx.on)));
            }
            Target::BeatFxBeats(by) if self.beat_fx.beats > 0.0 => {
                let now = BEAT_LENGTHS.iter().position(|&b| b >= self.beat_fx.beats).unwrap_or(BEAT_LENGTHS.len() - 1);
                let n = now.saturating_add_signed(isize::from(by)).min(BEAT_LENGTHS.len() - 1);
                self.beat_fx.beats = BEAT_LENGTHS[n];
                self.send(Command::Fx(djsugar_engine::BEAT_FX_UNIT, FxSet::Beats(0, BEAT_LENGTHS[n])));
            }
            Target::SideTab(n) => {
                self.side_tab = n;
                self.save_panels();
            }
            Target::Fold(b) => self.folded ^= 1 << b,
            Target::MenuStage(n) => {
                if let Some(i) = self.track_menu {
                    let key = entry_key(&self.entries[i as usize]);
                    let mut saved = self.store.get(&key).unwrap_or_default();
                    saved.stage = if saved.stage == n { 0 } else { n };
                    self.store.put(&key, saved);
                    if matches!(self.shelf, Shelf::Stage(_)) {
                        let q = std::mem::take(&mut self.query);
                        self.search(q);
                    }
                }
            }
            Target::ChipSet(chip, v) => {
                if chip == 0 {
                    self.near_bpm = v;
                } else {
                    self.min_stars = v;
                }
                self.filters |= 1 << if chip == 0 { 0 } else { 2 };
                self.chip_menu = None;
                let q = std::mem::take(&mut self.query);
                self.search(q);
            }
            Target::ToggleColumn(c) => {
                self.hidden_cols ^= 1 << c as u8;
                self.settings.set(crate::settings::Opt::HiddenColumns, self.hidden_cols);
            }
            Target::ResetColumns => {
                self.hidden_cols = 0;
                self.settings.set(crate::settings::Opt::HiddenColumns, 0);
            }
            Target::SideCue(d, n) => {
                self.focus = d;
                self.hotcue(d, n);
            }
            Target::WaveZoom(z) => {
                let z = f32::from(z);
                self.wave_zoom =
                    if z == 0.0 { 0.0 } else { (self.wave_zoom + z).clamp(-WAVE_ZOOM_ENDS, WAVE_ZOOM_ENDS) };
            }
            Target::WaveHeight(z) => self.wave_height = if z == 0 { 0 } else { (self.wave_height + z).clamp(-3, 3) },
            Target::Sampler(i) => self.sample(i, None),
            Target::Reverse(d) => {
                let on = !self.decks[d].reverse;
                self.decks[d].reverse = on;
                self.send(Command::Reverse(d, on));
            }
            Target::Slip(d) => {
                let on = !self.decks[d].slip;
                self.decks[d].slip = on;
                self.send(Command::Slip(d, on));
            }
            Target::Eject(d) if !self.telemetry.decks[d].playing => {
                self.decks[d] = DeckUi {
                    volume: self.decks[d].volume,
                    knobs: self.decks[d].knobs,
                    stem_levels: self.decks[d].stem_levels,
                    ..DeckUi::new()
                };
                self.send(Command::Unload(d));
            }
            Target::Pfl(d) => {
                let on = !self.decks[d].pfl;
                self.decks[d].pfl = on;
                self.send(Command::Pfl(d, on));
            }
            Target::Quantize(d) => {
                let on = !self.decks[d].quantize;
                self.decks[d].quantize = on;
                self.send(Command::Quantize(d, on));
            }
            Target::Pitch(d, by) => {
                let st = if by == 0 { 0 } else { (self.decks[d].semitones + by).clamp(-12, 12) };
                self.decks[d].semitones = st;
                self.send(Command::Key(d, f32::from(st)));
            }
            Target::Jump(d, dir) => self.beat_jump(d, JUMP_BEATS[self.decks[d].jump] * f64::from(dir)),
            Target::LoopSize(d, by) => {
                let i = self.decks[d].loop_size.saturating_add_signed(by.into()).min(LOOP_BEATS.len() - 1);
                self.decks[d].loop_size = i;
                if let Some((a, _)) = self.decks[d].loop_range
                    && let Some((_, beat)) = self.decks[d].beat()
                {
                    let range = (a, a + beat * LOOP_BEATS[i]);
                    self.decks[d].loop_range = Some(range);
                    self.send(Command::Loop(d, Some(range)));
                }
            }
            Target::LoopToggle(d) => {
                if self.decks[d].loop_range.is_some() {
                    self.decks[d].looping = None;
                    self.decks[d].loop_range = None;
                    self.send(Command::Loop(d, None));
                } else {
                    self.beat_loop(d, LOOP_BEATS[self.decks[d].loop_size], None);
                }
            }
            Target::SectionLoop(d, i) => {
                let span = self.section_frames(d, |s| s.loops.get(i).map(|l| (l.from, l.from + l.bars)));
                if let Some((a, b)) = span {
                    self.decks[d].looping = None;
                    self.decks[d].loop_range = Some((a, b));
                    self.send(Command::Loop(d, Some((a, b))));
                }
            }
            Target::SectionCue(d, i) => {
                if let Some((at, _)) = self.section_frames(d, |s| s.cues.get(i).map(|c| (c.bar, c.bar))) {
                    self.send(Command::Seek(d, at));
                    self.telemetry.decks[d].position = at;
                }
            }
            Target::LoopIn(d) => {
                let at = self.decks[d].snap(self.telemetry.decks[d].position);
                self.decks[d].loop_in = Some(at);
            }
            Target::LoopOut(d) => {
                let out = self.decks[d].snap(self.telemetry.decks[d].position);
                if let Some(a) = self.decks[d].loop_in
                    && out > a + 64.0
                {
                    self.decks[d].loop_range = Some((a, out));
                    self.decks[d].looping = None;
                    self.send(Command::Loop(d, Some((a, out))));
                }
            }
            _ => self.drag(t, x, y, (0.0, 0.0)),
        }
    }

    pub fn pointer_move(&mut self, id: u64, x: f32, y: f32) {
        // A move with no drag hovers only for the pen or mouse (id u64::MAX): a finger the pen's hand rested
        // with was never let down, and lit nothing would put it out when it lifts.
        let Some(i) = self.drags.iter().position(|d| d.id == id) else {
            if id == u64::MAX {
                self.hovered = self.hit(x, y);
            }
            return;
        };
        if let Some(g) = &mut self.listen.pinch
            && g.moved(id, (x, y))
        {
            self.drags[i].last = (x, y);
            return;
        }
        if let Some(p) = self.wave_pinch
            && p.ids.contains(&id)
        {
            self.drags[i].last = (x, y);
            self.wave_pinched(p);
            return;
        }
        let d = &mut self.drags[i];
        let delta = (x - d.last.0, y - d.last.1);
        d.last = (x, y);
        d.moved |= (x - d.start.0).hypot(y - d.start.1) > TAP;
        if self.view == View::Lib {
            self.listen.liquid.finger(id, (x, y));
        }
        if let Some(c) = &mut self.carry
            && c.1 == id
        {
            c.2 = (x, y);
            return;
        }
        // A thumb slid off is let off: it shrinks back with no burst, and lifting gives nothing.
        let target = self.drags[i].target;
        if let Some(Target::FlowThumb(_)) = target
            && self.hit(x, y) != target
        {
            self.drags[i].target = None;
            self.listen.cheer.leave();
            return;
        }
        if let Some(t) = target {
            self.drag(t, x, y, delta);
        }
    }

    pub fn pointer_up(&mut self, id: u64, y: f32) {
        self.release(id, y);
        self.remember();
    }

    fn release(&mut self, id: u64, y: f32) {
        let Some(i) = self.drags.iter().position(|d| d.id == id) else { return };
        let d = self.drags.swap_remove(i);
        if let Some(Target::FlowThumb(_)) = d.target {
            match self.listen.cheer.let_go() {
                Some((up, level)) if self.hit(d.last.0, d.last.1) == d.target => self.flow_thumb(up, level),
                _ => self.listen.cheer.leave(),
            }
            return;
        }
        let strength = |t: Target| matches!(t, Target::SampleSet(_) | Target::FxLevel(..) | Target::FxDelay(..));
        if let Some(t) = d.target.filter(|&t| self.level_pad(t) || strength(t)) {
            // A stem pad tapped without a slide mutes or brings back its stem as the finger lifts.
            if !d.moved && !strength(t) {
                self.press(t, d.start.0, d.start.1);
            }
            self.save_levels();
        }
        if matches!(
            d.target,
            Some(Target::Pref(_) | Target::PrefPick(..) | Target::PrefsScroll | Target::CtlMapping(_))
        ) {
            self.prefs_scroll.release();
            // Reduced motion: the page stops where the finger left it, with no glide on.
            if self.settings.on(crate::settings::Opt::Calm) {
                self.prefs_scroll.nudge(0.0);
            }
        }
        if let Some(Target::Prepare(_)) = d.target
            && self.prepare_release(d.last)
        {
            return;
        }
        if let Some(Target::Create(t)) = d.target
            && self.create_release(t, d.last)
        {
            return;
        }
        if let Some(Target::Light(t)) = d.target {
            self.light_release(t);
        }
        if let Some(Target::Games(crate::games::Tap::Karaoke(k))) = d.target
            && k.on_lift()
        {
            self.games.karaoke.scroll.release();
            if !d.moved {
                self.games_tap(crate::games::Tap::Karaoke(k));
            }
        }
        self.listen.liquid.lift(id);
        if self.listen.pinch.is_some_and(|g| g.ids.contains(&id)) {
            self.listen_pinch_ends();
        }
        // The finger left of a pinch does nothing until it lifts: had it gone on as a drag, the song would leap
        // under a hand that only meant to zoom.
        if let Some(p) = self.wave_pinch.filter(|p| p.ids.contains(&id)) {
            self.wave_pinch = None;
            for g in &mut self.drags {
                if p.ids.contains(&g.id) {
                    (g.target, g.moved) = (None, true);
                }
            }
            return;
        }
        if matches!(d.target, Some(Target::FindList | Target::FindBox)) {
            self.search_focus = false;
        }
        if let Some(Target::WaveDeck(deck)) = d.target {
            self.wave_let_go(deck);
        }
        // Held on the full-screen video's mic and slid onto one of its ways, it is chosen as the finger lifts.
        if d.target == Some(Target::ListenWords)
            && self.listen.words_pick.is_some()
            && let Some(Target::ListenWordsMode(n)) = self.hit(d.last.0, d.last.1)
        {
            self.listen_words_mode(n);
            return;
        }
        // Held on the visualizer's button and slid onto one of its ways, it is chosen as the finger lifts.
        if d.target == Some(Target::ListenVis)
            && self.listen.vis_pick.is_some()
            && let Some(Target::ListenVisMode(n)) = self.hit(d.last.0, d.last.1)
        {
            self.listen_vis_mode(n);
            return;
        }
        if let Some((from, at)) = self.listen.held.take() {
            let to = self.listen.held_slot(at, self.listen_movable().len());
            self.listen_queue_move(from, to);
            return;
        }
        if let Some((from, at)) = self.list_held.take() {
            let to = self.list_slot(at);
            self.playlist_move(from, to);
            return;
        }
        if let Some(w) = self.listen.row_swipe.take()
            && w.across == Some(true)
        {
            if self.listen.queue {
                if -w.dx >= crate::listen::QUEUE_SWIPE {
                    self.listen_queue_remove(w.what, w.dx);
                }
            } else if w.dx >= crate::listen::QUEUE_SWIPE {
                self.listen_enqueue(w.what);
            }
            return;
        }
        if let Some((what, by, _)) = self.carry
            && by == id
        {
            self.carry = None;
            // Picked up and let go where it was before a long press: a tap on the row, not its menu.
            if d.moved || crate::clock::elapsed(d.at).as_millis() >= LONG_PRESS_MS {
                self.put_down(what, d.moved, if d.moved { d.last } else { d.start });
                return;
            }
        }
        if std::mem::take(&mut self.pull) * 0.5 >= PULL {
            self.refresh = Some(std::time::Instant::now());
            match d.target {
                Some(Target::Library) => self.press(Target::Rescan, 0.0, 0.0),
                Some(Target::HubList) => {
                    self.hub_pick = None;
                    self.hub.search()
                }
                Some(Target::FindList) => {
                    self.find.online.forget();
                    self.find_ask();
                }
                _ => {}
            }
        }
        if let Some(Target::Cue(deck)) = d.target {
            self.end_preview(deck);
        }
        match d.target {
            Some(Target::FindList) if !d.moved => {
                if let Some(item) = self.find.item_at(d.start.1) {
                    let deck = self.free_deck();
                    self.find_play(item, deck);
                }
            }
            Some(Target::FindList) => self.find.scroll.release(),
            Some(Target::FindEdge) if std::mem::take(&mut self.find.resizing) => self.find.keep(),
            Some(Target::ListenSeam) => self.listen.split.rest(),
            Some(Target::Pane(..) | Target::ListsEdge | Target::SideEdge)
                if self.pane_grab.take().is_some() && d.moved =>
            {
                self.keep_panes()
            }
            _ => {}
        }
        let aside = matches!(d.target, Some(Target::SideRow(_)));
        if let Some((from, at)) = self.queue_drag.take()
            && d.moved
            && let Some(to) = self.queue_slot(
                if aside { Target::SideRow } else { Target::QueueRow },
                self.side_top[usize::from(aside)],
                at,
            )
            && to != from
        {
            let list = if aside { &mut self.sidelist } else { &mut self.queue };
            if from < list.len() && to < list.len() {
                let row = list.remove(from);
                list.insert(to, row);
            }
            if aside {
                crate::store::save_sidelist(&self.sidelist);
            } else {
                self.queue_saved();
            }
        }
        if let Some(t @ (Target::Pref(_) | Target::PrefPick(..) | Target::CtlMapping(_))) = d.target
            && !d.moved
        {
            self.pref_tap(t);
        }
        if let Some(Target::Interop(tap @ (crate::interop::Tap::Row(_) | crate::interop::Tap::File))) = d.target
            && !d.moved
        {
            self.interop_tap(tap);
        }
        // The drop of the bar of pages, slid along and let go, opens the page it is over.
        if let Some(Target::ListenTab(_)) = d.target
            && d.moved
            && let Some(Target::ListenTab(n)) = self.hit(d.last.0, d.start.1)
        {
            self.press(Target::ListenTab(n), 0.0, 0.0);
        }
        if self.drags.is_empty()
            && let Some(n) = self.listen_pullable()
            && self.listen.scroll[n].pulled()
        {
            self.listen_refresh(n);
        }
        if self.drags.is_empty() {
            match self.listen.release(&mut self.listen_full, &mut self.listen_film) {
                -1 => self.listen_next(),
                1 => self.listen_prev(true),
                _ => {}
            }
        }
        match d.target {
            Some(Target::ListenSong(i)) if !d.moved => self.listen_play(i as usize),
            Some(Target::HistoryPlay(n)) if !d.moved => self.history_play(n as usize),
            Some(Target::ListenPick(i)) if !d.moved => {
                self.listen_play(i as usize);
                self.listen.radio = true;
                self.listen.station.clear();
                self.listen.station_from = None;
            }
            Some(Target::ListenStation(n)) if !d.moved => self.listen_station(usize::from(n)),
            Some(Target::ListenLined(n)) if !d.moved => self.listen_line_jump(usize::from(n)),
            Some(Target::ListenQueued(n)) if !d.moved && usize::from(n) < self.listen.up_next.len() => {
                let up = self.listen.up_next.remove(usize::from(n));
                self.listen_up(up, None);
            }
            Some(Target::ListenOnline(shelf, n)) if !d.moved => self.listen_online(shelf, usize::from(n)),
            Some(Target::ListenWho(shelf, n)) if !d.moved => {
                if let Some(who) = self.listen.online.artists(shelf).get(usize::from(n)).cloned() {
                    let from = self.listen.scroll[crate::listen::SCROLL_ARTIST].at;
                    self.listen.online.open(who, from);
                    self.listen.scroll[crate::listen::SCROLL_ARTIST] = Default::default();
                }
            }
            Some(Target::ListenAlbum(n)) if !d.moved => {
                let from = self.listen.scroll[crate::listen::SCROLL_ARTIST].at;
                self.listen.online.open_album(usize::from(n), from);
                self.listen.scroll[crate::listen::SCROLL_ARTIST] = Default::default();
            }
            Some(Target::ListenRecord(shelf, n)) if !d.moved => {
                let from = self.listen.scroll[crate::listen::SCROLL_ARTIST].at;
                self.listen.online.open_record(shelf, usize::from(n), from);
                self.listen.scroll[crate::listen::SCROLL_ARTIST] = Default::default();
            }
            Some(
                t @ (Target::Shelf(_)
                | Target::ListenHistory
                | Target::ListenAccount(..)
                | Target::ListenVis
                | Target::ListenWords
                | Target::ListenFilmWake),
            ) if !d.moved && self.view == View::Lib => {
                self.press(t, d.start.0, d.start.1);
            }
            // A tap on the bare page leaves a bubble there.
            Some(Target::ListenScroll(_)) if !d.moved => self.listen.liquid.blow(d.start),
            Some(Target::ListenArtist(i, k)) if !d.moved => {
                let name = self.entries.get(i as usize).and_then(|e| library::credits(&e.artist).nth(usize::from(k)));
                if let Some(theirs) = name.map(library::by) {
                    self.listen_list = false;
                    self.shelf = Shelf::Tracks;
                    self.search(theirs);
                    self.listen_tab = LISTEN_LIBRARY;
                }
            }
            Some(Target::Library) if !d.moved && self.view == View::Lib && !self.list_rows.is_empty() => {
                let row = ((y - self.library.y - 30.0 + self.scroll) / self.row_h).floor();
                match self.listen_row(row.max(0.0) as usize).filter(|_| row >= 0.0 && y > self.library.y + 30.0) {
                    Some(ListRow::Song(i)) => self.listen_play(i as usize),
                    Some(ListRow::Net(n)) => self.listen_net(n as usize),
                    None => {}
                }
            }
            Some(Target::Library) if !d.moved => {
                let row = ((y - self.library.y - 30.0 + self.scroll) / self.row_h).floor();
                if let Some(&index) = self.shown.get(row.max(0.0) as usize)
                    && row >= 0.0
                    && y > self.library.y + 30.0
                {
                    match self.browser.take() {
                        _ if self.view == View::Lib => self.listen_play(index as usize),
                        Some(d) => self.load_deck(d, index as usize),
                        None if self.selected == Some(index) => {
                            let d = self.free_deck();
                            self.load_deck(d, index as usize);
                        }
                        None => self.selected = Some(index),
                    }
                }
            }
            Some(Target::Picker) if !d.moved && self.cut.is_none() => {
                let g = self.picker_grid;
                // The list is the last of the picker's areas; the first is the card around it.
                let list = self.hits.iter().rev().find(|h| h.target == Target::Picker).map(|h| h.rect);
                if let (Some((deck, pad)), Some(r)) = (self.picker, list) {
                    let col = ((d.last.0 - r.x) / g.cell.0) as usize;
                    let row = ((y - r.y + self.picker_scroll) / g.cell.1) as usize;
                    let shown = self.picker_list();
                    if let Some(&i) =
                        shown.get(row * g.cols + col).filter(|_| d.last.0 >= r.x && y >= r.y && col < g.cols)
                    {
                        if deck == STUDIO_PICK {
                            self.studio.selected = pad;
                            self.studio_give(i);
                        } else {
                            self.pads[deck % 2][pad] = i;
                            self.ready_sample(i);
                            crate::store::save_pads(&self.pads, SAMPLES, &self.sounds);
                        }
                    }
                }
            }
            Some(Target::Xy) if !self.station.hold => self.xy_let_go(),
            Some(t) if !d.moved && Self::waits_for_lift(t) && self.hit(d.last.0, d.last.1) == Some(t) => {
                self.press(t, d.last.0, d.last.1)
            }
            // A tap matches tempo and phase once, so a stray touch never locks the
            // deck, or unlocks a locked one; holding locks it (see `tick`).
            Some(Target::Sync(deck)) if !d.moved => {
                let c = if self.telemetry.decks[deck].sync_lock {
                    Command::SyncLock(deck, false)
                } else {
                    Command::BeatSync(deck)
                };
                self.send(c);
            }
            _ => {}
        }
    }

    pub fn wheel(&mut self, x: f32, y: f32, dy: f32) {
        if self.prepare_wheel(x, y, dy) || self.create_wheel(x, y, dy) {
            return;
        }
        if let Some(e) = &mut self.editor {
            e.scroll_by(-dy);
            return;
        }
        if self.picker.is_some() {
            self.drag(Target::Picker, x, y, (0.0, dy));
            return;
        }
        if self.interop.is_some() {
            self.interop_scroll(-dy);
            return;
        }
        if self.wheel_mods.ctrl && self.listen_zoom(x, y, dy) {
            return;
        }
        let now = std::time::Instant::now();
        let (x, y) = match self.wheel_last {
            Some((lx, ly, at)) if (now - at).as_secs_f64() < WHEEL_LATCH => (lx, ly),
            _ => (x, y),
        };
        self.wheel_last = Some((x, y, now));
        if self.prefs.is_none()
            && let Some(t @ (Target::WaveDeck(_) | Target::Overview(_))) = self.hit(x, y)
        {
            self.wave_wheel(t, dy);
        } else if self.prefs.is_some() {
            self.prefs_scroll_by(-dy);
        } else if self.find.seen() && self.find.list.hit(x, y) {
            self.find.scroll.nudge(-dy);
        } else if self.view == View::Stream || (self.streaming() && self.hub_area.hit(x, y)) {
            self.hub_scroll(-dy);
        } else if self.view == View::Lib && self.listen_wheel(x, y, -dy) {
        } else if self.view == View::Games && self.games.karaoke.sing.is_none() {
            self.games.karaoke.scroll.nudge(-dy);
        } else if self.library.hit(x, y) {
            self.scroll_by(-dy);
        } else if matches!(
            self.hit(x, y),
            Some(Target::QueueRow(_) | Target::SideRow(_) | Target::QueueRemove(_) | Target::SideRemove(_))
        ) {
            self.list_step(dy < 0.0, 1);
        } else if self.related_area.hit(x, y) {
            self.related_scroll_by(-dy);
        } else if self.lyrics_area.hit(x, y) {
            self.lyrics_pull -= dy;
            self.lyrics_touch = Some(std::time::Instant::now());
        }
    }

    /// Song frames a pixel of deck `d`'s moving waveform shows at the zoom now.
    pub fn wave_per_px(&self, d: usize) -> f64 {
        let speed = 1.0 + self.decks[d].rate * self.settings.rate_range() as f32;
        DETAIL_FRAMES as f64 * 0.5 * f64::from(speed * 2f32.powf(-self.wave_zoom))
    }

    /// Writes the waveforms' zoom to disk once the wheel that changed it has come to rest, so the next run opens
    /// on it and a turning wheel writes once.
    fn keep_zoom(&mut self) {
        let turning = self.wheel_last.is_some_and(|(_, _, at)| at.elapsed().as_secs_f64() < WHEEL_LATCH);
        if self.wave_zoom != self.zoom_kept && !turning && self.wave_pinch.is_none() {
            self.zoom_kept = self.wave_zoom;
            crate::store::save_wave_zoom(&format!("{:.3}", self.wave_zoom));
        }
    }

    /// A second finger on the moving waveform another already holds starts a pinch: the song stays where the
    /// first finger left it, and from now the two only zoom.
    fn wave_pinch_starts(&mut self, id: u64) -> bool {
        let Some(&Drag { target: Some(Target::WaveDeck(deck)), last: b, .. }) = self.drags.iter().find(|d| d.id == id)
        else {
            return false;
        };
        let held = self.drags.iter().find(|d| d.id != id && d.target == Some(Target::WaveDeck(deck)));
        let Some(&Drag { id: other, last: a, .. }) = held else { return false };
        if self.wave_pinch.is_some() {
            return false;
        }
        if let Some(g) = self.wave_grab[deck].take() {
            self.send(Command::Seek(deck, g.to));
            self.send(Command::Scratch(deck, None));
        }
        let gap = (a.0 - b.0).hypot(a.1 - b.1).max(1.0);
        self.wave_pinch = Some(WavePinch { ids: [other, id], gap, zoom: self.wave_zoom });
        for d in &mut self.drags {
            if d.id == id || d.id == other {
                d.moved = true;
            }
        }
        true
    }

    /// The pinch's zoom follows the gap between its fingers, a doubling of the gap a doubling of the zoom.
    fn wave_pinched(&mut self, p: WavePinch) {
        let at: Vec<(f32, f32)> = self.drags.iter().filter(|d| p.ids.contains(&d.id)).map(|d| d.last).collect();
        let [a, b] = at[..] else { return };
        let gap = (a.0 - b.0).hypot(a.1 - b.1).max(1.0);
        self.wave_zoom = (p.zoom + (gap / p.gap).log2()).clamp(-WAVE_ZOOM_ENDS, WAVE_ZOOM_ENDS);
    }

    /// A trackpad's pinch over a waveform zooms it as Ctrl and the wheel do, by the magnification it reports.
    pub fn pinch(&mut self, x: f32, y: f32, by: f32) {
        if self.prepare_pinch(x, None, by) || self.create_pinch(x, y, by) || self.listen_zoom(x, y, by) {
            return;
        }
        if self.prefs.is_some() || !matches!(self.hit(x, y), Some(Target::WaveDeck(_) | Target::Overview(_))) {
            return;
        }
        self.wheel_last = Some((x, y, std::time::Instant::now()));
        let by = (1.0 + by).max(0.01).log2();
        self.wave_zoom = (self.wave_zoom + by).clamp(-WAVE_ZOOM_ENDS, WAVE_ZOOM_ENDS);
    }

    /// A wheel on a waveform: with Ctrl it zooms; on a playing deck it pulls the tempo for a moment, as a hand on
    /// a platter's rim; on a stopped one, or with Shift, it moves the song. Down or left goes on in the song.
    fn wave_wheel(&mut self, t: Target, dy: f32) {
        let (Target::WaveDeck(d) | Target::Overview(d)) = t else { return };
        let notches = f64::from(dy) / 44.0;
        if self.wheel_mods.ctrl {
            let by = dy / 44.0 * WHEEL_ZOOM;
            self.wave_zoom = (self.wave_zoom + by).clamp(-WAVE_ZOOM_ENDS, WAVE_ZOOM_ENDS);
            return;
        }
        let Some(rate) = self.decks[d].loaded.as_ref().map(|l| f64::from(l.rate.max(1))) else { return };
        let len = self.decks[d].length();
        if matches!(t, Target::WaveDeck(_)) && self.telemetry.decks[d].playing && !self.wheel_mods.shift {
            self.send(Command::Nudge(d, (-notches * WHEEL_BEND).clamp(-2.0 * WHEEL_BEND, 2.0 * WHEEL_BEND)));
            self.wave_bend[d] = Some(std::time::Instant::now());
            return;
        }
        let by = match t {
            Target::Overview(_) => -notches * len / OVERVIEW_STEPS,
            _ if self.wheel_pixels => -f64::from(dy) * self.wave_per_px(d),
            _ => -notches * self.decks[d].beat().map_or(rate * 0.5, |(_, b)| b),
        };
        let now = self.telemetry.decks[d].position;
        // Notches add to where the glide is going, not to where it has got, so quick ones sum exactly.
        let pos = (self.wave_glide[d].map_or(now, |g| g.to) + by).clamp(0.0, len);
        if matches!(t, Target::WaveDeck(_)) && !self.wheel_pixels && !self.telemetry.decks[d].playing {
            self.wave_glide[d] = Some(WaveGlide { from: now, to: pos, at: std::time::Instant::now() });
            return;
        }
        self.wave_glide[d] = None;
        self.send(Command::Seek(d, pos));
        self.telemetry.decks[d].position = pos;
    }

    /// A hand dragging a moving waveform keeps the song's place under it, the sound following as a scratch.
    fn wave_drag(&mut self, d: usize, x: f32) {
        let Some(rate) = self.decks[d].loaded.as_ref().map(|l| f64::from(l.rate.max(1))) else { return };
        let now = crate::clock::now();
        let start = self.drags.iter().find(|g| g.target == Some(Target::WaveDeck(d))).map_or(x, |g| g.start.0);
        if self.wave_grab[d].is_none() {
            self.wave_glide[d] = None;
            let from = self.wave_coast[d].take().map_or(self.telemetry.decks[d].position, |c| c.to);
            self.wave_grab[d] = Some(WaveGrab { x: start, from, to: from, at: now, vel: 0.0, still: false });
        }
        let per_px = self.wave_per_px(d);
        let len = self.decks[d].length();
        let Some(g) = &mut self.wave_grab[d] else { return };
        let to = (g.from - f64::from(x - g.x) * per_px).clamp(0.0, len);
        let dt = (now - g.at).as_secs_f64().clamp(0.002, 0.05);
        g.vel = g.vel * 0.5 + (to - g.to) / dt * 0.5;
        (g.to, g.at, g.still) = (to, now, false);
        let speed = g.vel / rate;
        self.send(Command::Scratch(d, Some(speed)));
        self.telemetry.decks[d].position = to;
    }

    /// The hand off a waveform: a flick carries on and settles, else the song goes on from where it was put.
    fn wave_let_go(&mut self, d: usize) {
        let Some(g) = self.wave_grab[d].take() else { return };
        let fresh = crate::clock::elapsed(g.at).as_secs_f64() < JOG_STILL * 2.0;
        if fresh && g.vel.abs() / self.wave_per_px(d) > FLICK {
            self.wave_coast[d] = Some(WaveGrab { at: crate::clock::now(), ..g });
        } else {
            self.send(Command::Seek(d, g.to));
            self.send(Command::Scratch(d, None));
        }
    }

    /// Each frame at `now`: a still hand holds the song still, a flick slows to a stop, a wheel's pull ends. The
    /// time is handed in so a test steps it exactly rather than trusting how long a sleep took.
    fn wave_step(&mut self, now: std::time::Instant) {
        for d in 0..DECKS {
            if self.wave_bend[d].is_some_and(|at| (now - at).as_secs_f64() > WHEEL_BEND_HOLD) {
                self.wave_bend[d] = None;
                self.send(Command::Nudge(d, 0.0));
            }
            if let Some(g) = &mut self.wave_grab[d]
                && !g.still
                && (now - g.at).as_secs_f64() > JOG_STILL
            {
                (g.still, g.vel) = (true, 0.0);
                self.send(Command::Scratch(d, Some(0.0)));
            }
            if let Some(g) = self.wave_glide[d] {
                let t = ((now - g.at).as_secs_f64() / WHEEL_GLIDE).min(1.0);
                let pos = if t < 1.0 { g.from + (g.to - g.from) * (1.0 - (1.0 - t).powi(3)) } else { g.to };
                self.wave_glide[d] = (t < 1.0).then_some(g);
                self.send(Command::Seek(d, pos));
                self.telemetry.decks[d].position = pos;
            }
            let Some(mut c) = self.wave_coast[d] else { continue };
            let rate = self.decks[d].loaded.as_ref().map_or(1.0, |l| f64::from(l.rate.max(1)));
            let dt = (now - c.at).as_secs_f64().min(0.1);
            let fall = (-dt / COAST_TAU).exp();
            let len = self.decks[d].length();
            // The distance a speed falling away exponentially covers over the time, exactly.
            c.to = (c.to + c.vel * COAST_TAU * (1.0 - fall)).clamp(0.0, len);
            (c.vel, c.at) = (c.vel * fall, now);
            self.telemetry.decks[d].position = c.to;
            if c.vel.abs() / self.wave_per_px(d) < 30.0 || c.to <= 0.0 || c.to >= len {
                self.wave_coast[d] = None;
                self.send(Command::Seek(d, c.to));
                self.send(Command::Scratch(d, None));
            } else {
                self.wave_coast[d] = Some(c);
                self.send(Command::Scratch(d, Some(c.vel / rate)));
            }
        }
    }

    fn hub_scroll(&mut self, dy: f32) {
        let max = (self.hub.hits.len() as f32 * crate::sugar::HUB_ROW - (self.hub_area.h - 8.0)).max(0.0);
        self.hub.scroll = (self.hub.scroll + dy).clamp(0.0, max);
        if self.hub.scroll >= max - crate::sugar::HUB_ROW * 3.0 {
            self.hub.more();
        }
    }

    fn scroll_by(&mut self, dy: f32) {
        let max = (self.shown.len() as f32 * self.row_h - (self.library.h - 30.0)).max(0.0);
        self.scroll = (self.scroll + dy).clamp(0.0, max);
    }

    /// The deck whose controls are around a point, for dropping a track on it.
    pub(crate) fn deck_at(&self, x: f32, y: f32) -> Option<usize> {
        self.deck_zones().into_iter().enumerate().find_map(|(d, r)| r.filter(|r| r.hit(x, y)).map(|_| d))
    }

    /// The box around each deck's controls on screen now.
    pub(crate) fn deck_zones(&self) -> [Option<Rect>; DECKS] {
        let mut zones = [None; DECKS];
        for h in &self.hits {
            let d = match h.target {
                Target::Jog(d)
                | Target::Overview(d)
                | Target::Play(d)
                | Target::Cue(d)
                | Target::Sync(d)
                | Target::Browse(d)
                | Target::Pad(d, _) => d,
                _ => continue,
            };
            let Some(zone) = zones.get_mut(d) else { continue };
            let r = h.rect;
            *zone = Some(zone.map_or(r, |z: Rect| {
                let (x, y) = (z.x.min(r.x), z.y.min(r.y));
                Rect::new(x, y, (z.x + z.w).max(r.x + r.w) - x, (z.y + z.h).max(r.y + r.h) - y)
            }));
        }
        zones
    }

    /// Lets go of what was carried: on a deck it loads there, on a playlist a track joins it. Never having
    /// moved, a held track opens its menu instead.
    fn put_down(&mut self, what: Carried, moved: bool, (x, y): (f32, f32)) {
        let deck = self.deck_at(x, y);
        // Over Automix's list or the Sidelist, at the row it is let go on or at the end.
        let list = self.hits.iter().rev().find(|h| h.rect.hit(x, y)).and_then(|h| match h.target {
            Target::MixDrop => Some((false, None)),
            Target::QueueRow(n) => Some((false, Some(n))),
            Target::SideDrop => Some((true, None)),
            Target::SideRow(n) => Some((true, Some(n))),
            _ => None,
        });
        if let (true, Some((aside, at))) = (moved, list) {
            let to = if aside { crate::hub::Hub::TO_SIDE } else { crate::hub::Hub::TO_MIX };
            match what {
                Carried::Track(i) => self.list_add(aside, i as usize, at),
                Carried::Hit(i) => self.hub.fetch(i, to),
                Carried::Suggested(i) => self.hub.fetch_suggested(i, to),
                Carried::Found(n) => self.find_get(n, to),
            }
            return;
        }
        match (what, deck) {
            (Carried::Track(i), _) if !moved => {
                self.track_menu = Some(i);
                self.menu_at = (x, y);
                self.submenu = None;
            }
            (Carried::Track(i), Some(d)) => self.load_deck(d, i as usize),
            (Carried::Hit(i), Some(d)) if moved => self.hub.fetch(i, d),
            (Carried::Suggested(i), Some(d)) if moved => self.hub.fetch_suggested(i, d),
            (Carried::Found(n), Some(d)) if moved => self.find_get(n, d),
            (Carried::Track(i), None) => {
                let list = self.hits.iter().rev().find_map(|h| match h.target {
                    Target::Shelf(Shelf::Playlist(n)) if h.rect.hit(x, y) => Some(n),
                    _ => None,
                });
                if let Some(n) = list
                    && let Some((name, keys)) = self.playlists.get_mut(n)
                {
                    let k = entry_key(&self.entries[i as usize]);
                    if !keys.contains(&k) {
                        keys.push(k);
                    }
                    self.toast = Some((format!("Added to {name}"), crate::clock::now()));
                    crate::store::save_playlists(&self.playlists);
                }
            }
            (Carried::Hit(_) | Carried::Suggested(_) | Carried::Found(_), _) => {}
        }
    }

    /// Puts the collection's track `i` on Automix's list or the Sidelist (which holds a track once), before row `at`
    /// or at the end.
    fn list_add(&mut self, aside: bool, i: usize, at: Option<usize>) {
        let Some(e) = self.entries.get(i) else { return };
        let row = (entry_key(e), vec![e.title.to_string(), e.artist.to_string()]);
        let list = if aside { &mut self.sidelist } else { &mut self.queue };
        if aside && list.iter().any(|(k, _)| *k == row.0) {
            return;
        }
        let name = row.1[0].clone();
        list.insert(at.unwrap_or(list.len()).min(list.len()), row);
        if aside {
            crate::store::save_sidelist(&self.sidelist);
        } else {
            self.queue_saved();
        }
        let to = if aside { "the Sidelist" } else { "Automix" };
        self.toast = Some((format!("Added \"{name}\" to {to}"), crate::clock::now()));
    }

    /// Where the fingers down on targets `on` are.
    pub(crate) fn fingers_on(&self, on: impl Fn(Target) -> bool) -> Vec<(f32, f32)> {
        self.drags.iter().filter(|d| d.target.is_some_and(&on)).map(|d| d.last).collect()
    }

    pub(crate) fn rect_of(&self, t: Target) -> Option<Rect> {
        self.hits.iter().find(|h| h.target == t).map(|h| h.rect)
    }

    fn drag(&mut self, t: Target, x: f32, y: f32, delta: (f32, f32)) {
        self.flow_touch = Some(crate::clock::now());
        if let Target::Light(t) = t {
            return self.light_at(t, x, y, delta);
        }
        if let Target::Prepare(t) = t {
            // Two fingers on the mix timeline zoom it by the gap between them.
            let held: Vec<(f32, f32)> =
                self.drags.iter().filter(|d| matches!(d.target, Some(Target::Prepare(_)))).map(|d| d.last).collect();
            if let [a, b] = held[..]
                && self.prepare_pinch((a.0 + b.0) * 0.5, Some((a.0 - b.0).hypot(a.1 - b.1)), 0.0)
            {
                return;
            }
            return self.prepare_drag(t, x, y, delta);
        }
        if let Target::Create(t) = t {
            return self.create_drag(t, x, y);
        }
        if let Target::Games(crate::games::Tap::Karaoke(k)) = t {
            match k {
                crate::games::karaoke::Tap::Slide(w) => self.karaoke_slide(w, x),
                k if k.on_lift() => self.games.karaoke.scroll.drag(delta.1),
                _ => {}
            }
            return;
        }
        // A song lifted off Next up has no row of its own to touch while it is carried.
        if self.listen.held.is_some() {
            return self.carry_held(y);
        }
        if let Target::ListenGrip(n) = t {
            return self.carry_list_row(usize::from(n), y);
        }
        if self.float_drag(t, x, delta) {
            return;
        }
        // The XY pad may be on its page and in its window: the one on top is the one touched.
        let Some(r) = self.hits.iter().rev().find(|h| h.target == t).map(|h| h.rect) else { return };
        let vertical = |r: Rect| (1.0 - (y - r.y) / r.h).clamp(0.0, 1.0);
        if let (Target::Ed(e), Some(ed)) = (t, &mut self.editor) {
            if ed.is_slider(e) {
                ed.slide(e, (x - r.x) / r.w);
            } else {
                ed.scroll_by(-delta.1);
            }
            return;
        }
        // A strength moves by the finger's travel, fine enough for a single percent, once it is a slide.
        let slid = self.drags.iter().any(|g| g.target == Some(t) && g.moved);
        match t {
            Target::Pad(d, k) if self.level_pad(t) => {
                if slid {
                    let v = self.decks[d].stem_levels[k] - delta.1 / (r.h * 2.5).max(120.0);
                    self.set_stem_level(d, k, v);
                }
            }
            Target::SampleSet(k) => {
                if slid {
                    let k = usize::from(k);
                    let v = self.sound_set(self.sample_pick)[k] + delta.0 / (r.w * 1.5).max(150.0);
                    self.set_sound(k, v);
                }
            }
            // Knobs: up or right turns them up, as the D/W knob beside them.
            Target::FxLevel(d, slot) => {
                let v = self.fx_more[d][slot].0 + (delta.0 - delta.1) / 160.0;
                self.set_fx_more(d, slot, 0, v);
            }
            Target::FxDelay(d, slot) => {
                let v = self.fx_more[d][slot].1 + (delta.0 - delta.1) / 240.0;
                self.set_fx_more(d, slot, 1, v);
            }
            Target::QueueRow(n) | Target::SideRow(n) => self.queue_drag = Some((n, y)),
            Target::Volume(d) => {
                let v = vertical(r);
                self.decks[d].volume = v;
                self.send(Command::Volume(d, v * v));
                crate::flow::audience::volume(v);
            }
            Target::Rate(d) => {
                let v = vertical(r) * 2.0 - 1.0;
                // The middle holds the fader a little, so the track's own tempo is easy to find and keep.
                let v = if v.abs() < 0.06 { 0.0 } else { v };
                let v = self.rate_from(v);
                self.glide[d] = None;
                self.decks[d].rate = v;
                self.send(Command::Rate(d, f64::from(v) * self.settings.rate_range()));
            }
            Target::Crossfader if !self.crossfader_held() => {
                let v = ((x - r.x) / r.w * 2.0 - 1.0).clamp(-1.0, 1.0);
                let v = if v.abs() < 0.04 { 0.0 } else { v };
                self.crossfader = v;
                let x = self.crossfader_out();
                self.send(Command::Crossfader(x));
            }
            Target::FxMeta(d, slot) => {
                let v = (self.fx[d].0[slot].2 - delta.1 / 160.0).clamp(0.0, 1.0);
                self.fx[d].0[slot].2 = v;
                self.send(Command::Fx(d, FxSet::Meta(slot, v)));
            }
            Target::FxParam(k) => self.fx_param(k, ((x - r.x) / r.w).clamp(0.0, 1.0)),
            Target::Cut => {
                let v = ((x - r.x) / r.w).clamp(0.0, 1.0);
                // Inside the part, clear of its ends' handles, the whole part slides.
                let grip = 24.0 / r.w.max(1.0);
                if let Some(c) = &mut self.cut {
                    if v > c.from + grip && v < c.to - grip {
                        c.shift(delta.0 / r.w.max(1.0));
                    } else if (v - c.from).abs() <= (v - c.to).abs() {
                        c.set_from(v)
                    } else {
                        c.set_to(v)
                    }
                }
            }
            Target::FxMix(d) => {
                let v = (self.fx[d].1 - delta.1 / 160.0).clamp(0.0, 1.0);
                self.fx[d].1 = v;
                self.send(Command::Fx(d, FxSet::Mix(v)));
            }
            Target::Knob(d, k) => {
                let v = (self.decks[d].knobs[k] - delta.1 / 160.0).clamp(0.0, 1.0);
                let v = if (v - 0.5).abs() < 0.02 { 0.5 } else { v };
                self.decks[d].knobs[k] = v;
                if k == 3 {
                    self.send(Command::Filter(d, v * 2.0 - 1.0));
                } else {
                    let eq = std::array::from_fn(|b| knob_gain(self.decks[d].knobs[2 - b]));
                    self.send(Command::Eq(d, eq));
                }
            }
            Target::WaveDeck(d) => self.wave_drag(d, x),
            Target::Overview(d) => {
                let len = self.decks[d].length();
                let pos = f64::from(((x - r.x) / r.w).clamp(0.0, 1.0)) * len;
                self.send(Command::Seek(d, pos));
                self.telemetry.decks[d].position = pos;
            }
            Target::Jog(d) => {
                let (cx, cy) = (r.x + r.w * 0.5, r.y + r.h * 0.5);
                let (px, py) = (x - delta.0 - cx, y - delta.1 - cy);
                let turn = (px * (y - cy) - py * (x - cx)).atan2(px * (x - cx) + py * (y - cy));
                // Near the spindle a small wobble of the finger is a large angle: the motion comes in over the inner
                // third of the platter, so the record never jumps.
                let grip = ((x - cx).hypot(y - cy) / (r.w.min(r.h) / 6.0)).min(1.0);
                self.jog[d].turn += grip * turn;
            }
            Target::Gain(d) => {
                let v = (self.decks[d].gain - delta.1 / 160.0).clamp(0.0, 1.0);
                let v = if (v - 0.5).abs() < 0.02 { 0.5 } else { v };
                self.decks[d].gain = v;
                self.send_gain(d);
            }
            Target::ListenSheet => self.listen.pull_by(false, delta.1),
            Target::ListenFilmWake if self.listen.film_whole => self.listen.pull_by(true, delta.1),
            Target::ListenQueued(_) | Target::ListenSong(_) | Target::ListenStation(_)
                if self.listen.queue && self.listen.held.is_none() && self.listen_row_swipe(t, (x, y)) => {}
            Target::ListenQueued(_) | Target::ListenLined(_) => {
                self.listen.scroll[crate::listen::SCROLL_QUEUE].drag(delta.1)
            }
            Target::ListenQueueGrip => {
                self.listen.queue_pull = (self.listen.queue_pull + delta.1).max(0.0);
                self.listen.queue_way = self.listen.queue_way * 0.6 + delta.1 * 0.4;
            }
            // Its rows at their top, a pull down on them draws the whole of it down too.
            Target::ListenScroll(n)
                if usize::from(n) == crate::listen::SCROLL_QUEUE
                    && self.listen.scroll[crate::listen::SCROLL_QUEUE].at <= 0.0
                    && (delta.1 > 0.0 || self.listen.queue_pull > 0.0) =>
            {
                self.listen.queue_pull = (self.listen.queue_pull + delta.1).max(0.0);
                self.listen.queue_way = self.listen.queue_way * 0.6 + delta.1 * 0.4;
            }
            Target::ListenCover => {
                let start = self.drags.iter().find(|d| d.target == Some(t)).map_or((x, y), |d| d.start);
                self.listen.slide(delta, (x - start.0, y - start.1));
            }
            Target::ListenField | Target::SearchFocus if self.typing() => self.caret_to(x, true),
            Target::ListenScroll(n) => {
                self.listen.scroll[usize::from(n).min(crate::listen::SCROLL_ALIKE)].drag(delta.1);
            }
            Target::ListenBar(n) => {
                let n = match usize::from(n) {
                    n @ crate::listen::SCROLL_HISTORY => n,
                    n => n.min(crate::listen::SCROLL_ARTIST),
                };
                let a = self.listen.areas[n];
                self.listen.scroll[n].place((y - a.y - 70.0) / (a.h - 140.0).max(1.0));
            }
            Target::ListenPick(_) | Target::ListenOnline(..) | Target::Library
                if self.view == View::Lib && self.listen_row_swipe(t, (x, y)) => {}
            Target::ListenSong(_) if self.history_page() && self.listen_row_swipe(t, (x, y)) => {}
            Target::Shelf(_) | Target::ListenHistory | Target::ListenAccount(..)
                if self.view == View::Lib && self.listen_tab == LISTEN_LISTS =>
            {
                self.listen.scroll[crate::listen::SCROLL_LISTS].drag(delta.1);
            }
            Target::ListenSong(_)
            | Target::ListenArtist(..)
            | Target::ListenPick(_)
            | Target::ListenOnline(..)
            | Target::ListenWho(..)
            | Target::ListenAlbum(_)
            | Target::ListenRecord(..) => {
                let n = self.listen_list();
                self.listen.scroll[n].drag(delta.1);
            }
            Target::Library if self.view != View::Lib && self.scroll <= 0.0 && (delta.1 > 0.0 || self.pull > 0.0) => {
                self.pull = (self.pull + delta.1).max(0.0);
            }
            Target::Library if self.view == View::Lib => {
                self.listen.scroll[crate::listen::SCROLL_LIBRARY].drag(delta.1);
            }
            Target::Library => self.scroll_by(-delta.1),
            Target::Pref(_) | Target::PrefsScroll | Target::CtlMapping(_) => self.prefs_scroll.drag(delta.1),
            Target::Interop(crate::interop::Tap::Row(_) | crate::interop::Tap::File | crate::interop::Tap::List) => {
                self.interop_scroll(-delta.1);
            }
            Target::PrefPick(..) if self.pref_menu.is_none() => self.prefs_scroll.drag(delta.1),
            Target::HubList if self.hub.scroll <= 0.0 && (delta.1 > 0.0 || self.pull > 0.0) => {
                self.pull = (self.pull + delta.1).max(0.0);
            }
            Target::HubList => self.hub_scroll(-delta.1),
            Target::FindList if self.find.scroll.at <= 0.0 && (delta.1 > 0.0 || self.pull > 0.0) => {
                self.find.pulled = true;
                self.pull = (self.pull + delta.1).max(0.0);
            }
            Target::FindList => self.find.scroll.drag(delta.1),
            Target::FindEdge => {
                let room = self.find.room;
                self.find.resize(delta.1, room);
            }
            Target::Pane(shape, i) => {
                let Some((start, from)) = self.pane_grab else { return };
                let shape = usize::from(shape);
                let h = crate::sugar::panes::drag(&self.pane_rooms[shape], start, usize::from(i), y - from);
                self.splits[shape] = Some(crate::sugar::panes::shares(h));
                // Pulled open from the top, the waveforms are shown again.
                self.show_waves |= shape == 0 && h[0] > 0.0;
            }
            Target::ListenSeam => self.listen.split.drag(x),
            Target::SideEdge => {
                let Some((start, from)) = self.pane_grab else { return };
                // The edge is on the panel's left: dragged left it widens, right it narrows.
                self.side_width = Some(crate::sugar::panes::side_clamp(start[0] - (x - from), self.side_room.0));
            }
            Target::ListsEdge => {
                let Some((start, from)) = self.pane_grab else { return };
                let (most, default) = self.lists_room;
                let w = crate::sugar::panes::lists_drag(start[0] + x - from, most, default);
                self.lists_hidden = w == 0.0;
                self.lists_width = Some(w);
            }
            Target::RelatedRow(_) | Target::SuggestRow(_) => self.related_scroll_by(-delta.1),
            Target::Lyrics => self.lyrics_pull -= delta.1,
            Target::Picker => {
                let g = self.picker_grid;
                let rows = self.picker_list().len().div_ceil(g.cols.max(1)) as f32;
                // The list is the last of the picker's areas; the first is the card around it.
                let list = self.hits.iter().rev().find(|h| h.target == t).map_or(r.h, |h| h.rect.h);
                let max = (rows * g.cell.1 - list).max(0.0);
                self.picker_scroll = (self.picker_scroll - delta.1).clamp(0.0, max);
            }
            Target::Xy => {
                let xy = (((x - r.x) / r.w).clamp(0.0, 1.0), (1.0 - (y - r.y) / r.h).clamp(0.0, 1.0));
                self.station.xy = xy;
                if let Some(d) = self.station.aim.checked_sub(1) {
                    self.xy_deck(d, xy);
                    return;
                }
                self.send(Command::Station(Set::Dial(xy.0)));
                self.send(Command::Station(Set::Params(self.station.time, xy.1)));
                if !self.station.on {
                    self.station.on = true;
                    self.send(Command::Station(Set::On(true)));
                }
            }
            Target::StationTime => {
                self.station.time = (self.station.time - delta.1 / 160.0).clamp(0.0, 1.0);
                self.send(Command::Station(Set::Params(self.station.time, self.station.xy.1)));
            }
            Target::Iso(k) => {
                let v = (self.station.iso[k] - delta.1 / 80.0).clamp(-1.0, 1.0);
                self.station.iso[k] = if v.abs() < 0.04 { 0.0 } else { v };
                self.send(Command::Station(Set::Isolate(self.station.iso)));
            }
            _ => {}
        }
    }

    /// Tempo the FX station follows: the playing deck, the focused one otherwise.
    fn master_bpm(&self) -> f64 {
        let pick = (0..2).find(|&d| self.telemetry.decks[d].playing).unwrap_or(self.focus.min(1));
        let deck = &self.decks[pick];
        deck.loaded
            .as_ref()
            .and_then(|l| l.grid)
            .map_or(120.0, |g| g.bpm * (1.0 + f64::from(deck.rate) * self.settings.rate_range()))
    }
}

/// A track's loudness in dB; none for silence.
/// Seconds of a song still coming that are decoded before its deck is handed it: a second, as the rest comes far
/// faster than it plays.
const COMING_FIRST: f64 = 1.0;
/// Songs of the player's line got ready ahead, in order.
const LINE_READY: usize = 30;
/// How long the player's song plays on unbroken before the next of its line is got whole.
const STEADY: std::time::Duration = std::time::Duration::from_secs(5);

/// Puts a song still downloading on deck `d` (its load number `n`) once its first seconds decode, then analyses it
/// once all of it is in. The time to sound is told in its parts: the download's answer, the first bytes, the decoder
/// open, the sound handed over.
fn coming(d: usize, n: u64, entry: Entry, g: &Arc<sugar_net::growing::Growing>, ears: (bool, bool), tx: &Sender<Done>) {
    let since = |t: std::time::Instant| t.elapsed().as_millis();
    let (secs, asked) = crate::hub::expected(&g.to).unwrap_or((0.0, g.began));
    let (front, wanted) = (g.clone(), g.clone());
    // A try that stops short keeps the reader waiting while another try is under way.
    let opened = djsugar_engine::decode::Decoder::open_told(
        &g.part,
        g.total,
        // A read past what is in, as after a seek, has its bytes asked before the rest.
        Arc::new(move |at| {
            let end = front.ready_from(at);
            if end == at {
                front.wish(at);
            }
            end
        }),
        Arc::new(move || wanted.awaited()),
    );
    let mut decoder = match opened {
        Ok(dec) => dec,
        Err(why) => return whole_instead(d, n, entry, g, why, false, ears, tx),
    };
    let headers = since(asked);
    decoder.assume_seconds(secs);
    let audio = decoder.audio().clone();
    let decoding = std::thread::spawn(move || decoder.run(|_| true));
    let first = (COMING_FIRST * f64::from(audio.sample_rate)) as usize;
    while audio.decoded() < first && !decoding.is_finished() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    if audio.decoded() == 0 {
        let why = match decoding.join() {
            Ok(Err(why)) => why,
            _ => "no sound in it".into(),
        };
        return whole_instead(d, n, entry, g, why, false, ears, tx);
    }
    crate::log::note(&format!(
        "time to sound for {}: download began at {} ms, headers read at {headers} ms, {} s decoded at {} ms with \
         {} of {} kB in",
        entry.title,
        asked.elapsed().saturating_sub(g.began.elapsed()).as_millis(),
        audio.decoded() / audio.sample_rate.max(1) as usize,
        since(asked),
        g.ready() / 1000,
        if g.total == sugar_net::growing::UNKNOWN { "?".to_owned() } else { (g.total / 1000).to_string() }
    ));
    let file = g.to.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    crate::log::note(&format!("time to sound {} ms ({}, {file})", since(asked), g.how()));
    let len = audio.len();
    let first = Loaded {
        entry: entry.clone(),
        frames: len,
        rate: audio.sample_rate,
        level: None,
        sounding: (0, len),
        sound: Some(audio.clone()),
        overview: Box::default(),
        detail: Box::default(),
        grid: None,
        key: None,
        lyrics: crate::lyrics::Lyrics::default(),
        art: None,
        big: None,
        skips: Vec::new(),
        phrases: Vec::new(),
        structure: None,
    };
    let _ = tx.send((Job::Deck(d, n), Some(first)));
    // What needs the whole song waits for it, and for the file to be where it is kept.
    let decoded = decoding.join().unwrap_or_else(|_| Err("the decoder stopped".into()));
    if !g.done() {
        let why = decoded.err().unwrap_or_else(|| "its download stopped short".into());
        return whole_instead(d, n, entry, g, why, true, ears, tx);
    }
    if let Err(why) = decoded {
        crate::log::note(&format!("{} stopped decoding while it came: {why}", entry.title));
        return;
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !g.to.is_file() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let frames: Box<[[f32; 2]]> = audio.decoded_chunks().flatten().collect();
    let t = Track::new(audio.sample_rate, frames);
    let l = analyse(&t, entry, true, &Job::Deck(d, n), ears, tx, false, None);
    let _ = tx.send((Job::Analysed(d, n), Some(l)));
}

/// Reads and decodes `entry` whole, then hands it on for `job`, analysed.
fn whole(job: Job, entry: Entry, read: Reader, ears: (bool, bool), tx: &Sender<Done>) {
    let detail = matches!(job, Job::Deck(..));
    let bytes = match &entry.source {
        Source::Sample(name) => read(name),
        Source::File(path) => std::fs::read(path).ok(),
    };
    let name = entry.title.to_string();
    let decoded = match bytes {
        Some(b) => sugar_decode::bytes(b, entry.extension()).map_err(|e| e.to_string()),
        None => Err("the file could not be read".to_string()),
    };
    if let Err(why) = &decoded {
        let _ = tx.send((Job::Failed(format!("Could not load \"{name}\": {why}")), None));
    }
    let loaded = decoded.ok().map(|t| analyse(&t, entry, detail, &job, ears, tx, true, None));
    let _ = tx.send((job, loaded));
}

/// Puts a song on the phone on deck `d` (its load number `n`) once its first block is decoded, then analyses it
/// once all of it is: nothing waits for the whole file. Hands `entry` back when its decoder here cannot read it.
fn from_front(
    d: usize,
    n: u64,
    entry: Entry,
    ears: (bool, bool),
    tx: &Sender<Done>,
) -> Result<(), Box<(Entry, String)>> {
    let began = std::time::Instant::now();
    let since = || began.elapsed().as_millis();
    let Source::File(path) = &entry.source else { return Err(Box::new((entry, "not a file".into()))) };
    let mut decoder = match djsugar_engine::decode::Decoder::open(path) {
        Ok(dec) => dec,
        Err(why) => return Err(Box::new((entry, why))),
    };
    // A file that does not say its length (opus in webm) takes the one the library measured, the engine's last
    // analysis found or the song's service told.
    if !decoder.length_known() {
        let measured = crate::library::meta_cache::get(path).map(|m| f64::from(m.secs)).filter(|&s| s > 0.0);
        let analysed = || djsugar_engine::cache::head(path).map(|h| h.1).filter(|&s| s > 0.0);
        if let Some(secs) = measured.or_else(analysed).or_else(|| crate::hub::expected(path).map(|e| e.0)) {
            decoder.assume_seconds(secs);
        }
    }
    if !decoder.length_known() {
        return Err(Box::new((entry, "its length is not known".into())));
    }
    let opened = since();
    let audio = decoder.audio().clone();
    let decoding = std::thread::spawn(move || decoder.run(|_| true));
    while audio.decoded() == 0 && !decoding.is_finished() {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    if audio.decoded() == 0 {
        let why = match decoding.join() {
            Ok(Err(why)) => why,
            _ => "no sound in it".into(),
        };
        return Err(Box::new((entry, why)));
    }
    let first_block = since();
    let len = audio.len();
    let was = KeptDeck::read(path, len);
    let key = was.as_ref().and_then(|k| k.key).or_else(|| crate::library::meta_cache::get(path).and_then(|m| m.key));
    let first = Loaded {
        entry: entry.clone(),
        frames: len,
        rate: audio.sample_rate,
        level: was.as_ref().and_then(|k| k.level),
        sounding: was.as_ref().map_or((0, len), |k| k.sounding),
        sound: Some(audio.clone()),
        overview: was.as_ref().map_or_else(Box::default, |k| k.overview.clone()),
        detail: was.as_ref().map_or_else(Box::default, |k| k.detail.clone()),
        grid: was.as_ref().and_then(|k| k.grid).map(crate::settings::fold),
        key,
        lyrics: crate::lyrics::Lyrics::default(),
        art: None,
        big: None,
        skips: Vec::new(),
        phrases: Vec::new(),
        structure: None,
    };
    let _ = tx.send((Job::Deck(d, n), Some(first)));
    // What was kept from the last load makes the deck whole at once: only the art, lyrics and marks are read.
    if let Some(was) = was {
        let title = entry.title.clone();
        let l = analyse(
            &Track::new(audio.sample_rate, Box::default()),
            entry,
            true,
            &Job::Deck(d, n),
            ears,
            tx,
            false,
            Some(&was),
        );
        let _ = tx.send((Job::Analysed(d, n), Some(l)));
        crate::log::note(&format!(
            "\"{title}\" on deck {} from the phone: opened at {opened} ms, first block on the deck at {first_block} ms \
             with the waveforms, grid, key and level kept from its last load, all of it at {} ms; nothing worked out",
            d + 1,
            since()
        ));
        return Ok(());
    }
    let decoded = decoding.join().unwrap_or_else(|_| Err("the decoder stopped".into()));
    let whole_at = since();
    if let Err(why) = decoded {
        crate::log::note(&format!("{} stopped decoding: {why}", entry.title));
        return Ok(());
    }
    let frames: Box<[[f32; 2]]> = audio.decoded_chunks().flatten().collect();
    let t = Track::new(audio.sample_rate, frames);
    let title = entry.title.clone();
    let l = analyse(&t, entry, true, &Job::Deck(d, n), ears, tx, false, None);
    let _ = tx.send((Job::Analysed(d, n), Some(l)));
    crate::log::note(&format!(
        "\"{title}\" on deck {} from the phone: opened at {opened} ms, first block on the deck at {first_block} ms, \
         whole song decoded at {whole_at} ms, waveforms, grid, key and lyrics at {} ms",
        d + 1,
        since()
    ));
    Ok(())
}

/// What a deck worked out of a song's sound, kept beside the engine's analysis so its next load is whole at once.
struct KeptDeck {
    frames: usize,
    overview: Box<[u8]>,
    detail: Box<[[u8; 4]]>,
    /// As found, before the settings fold it.
    grid: Option<sugar_analysis::Grid>,
    key: Option<sugar_analysis::Key>,
    level: Option<djsugar_engine::loudness::Loudness>,
    sounding: (usize, usize),
}

impl KeptDeck {
    const MAGIC: &[u8; 8] = b"DJSDECK1";

    /// Where `path`'s is kept: named by its path, size and time, so a changed file is worked out again.
    fn file(path: &std::path::Path) -> Option<std::path::PathBuf> {
        let meta = std::fs::metadata(path).ok()?;
        let time = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let (size, time) = (meta.len().to_le_bytes(), time.to_le_bytes());
        for b in path.as_os_str().as_encoded_bytes().iter().chain(&size).chain(&time) {
            h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
        Some(djsugar_engine::cache::analysis_dir()?.join("deck").join(format!("{h:016x}")))
    }

    fn keep(&self, path: &std::path::Path) {
        let Some(to) = Self::file(path) else { return };
        let mut out = Self::MAGIC.to_vec();
        let (bpm, beat) = self.grid.map_or((f64::NAN, f64::NAN), |g| (g.bpm, g.first_beat));
        let key = self.key.map_or(-1, |k| i16::from(k.tonic) * 2 + i16::from(k.minor));
        for n in [self.frames as u64, self.sounding.0 as u64, self.sounding.1 as u64, bpm.to_bits(), beat.to_bits()] {
            out.extend_from_slice(&n.to_le_bytes());
        }
        let (lufs, peak) = self.level.map_or((f32::NAN, f32::NAN), |l| (l.lufs, l.peak));
        out.extend_from_slice(&lufs.to_le_bytes());
        out.extend_from_slice(&peak.to_le_bytes());
        out.extend_from_slice(&key.to_le_bytes());
        out.extend_from_slice(&(self.overview.len() as u64).to_le_bytes());
        out.extend_from_slice(&self.overview);
        out.extend(self.detail.iter().flatten());
        let aside = to.with_extension("new");
        let wrote = std::fs::create_dir_all(to.parent().unwrap_or(&to))
            .and_then(|()| std::fs::write(&aside, &out))
            .and_then(|()| std::fs::rename(&aside, &to));
        if let Err(e) = wrote {
            crate::log::note(&format!("could not keep the deck's analysis of {}: {e}", path.display()));
        }
    }

    /// What was kept of `path`, if it is for the file as it is now and about `frames` long.
    fn read(path: &std::path::Path, frames: usize) -> Option<KeptDeck> {
        let data = std::fs::read(Self::file(path)?).ok()?;
        let mut rest = data.strip_prefix(Self::MAGIC)?;
        let mut take = |n: usize| -> Option<&[u8]> {
            let (a, b) = rest.split_at_checked(n)?;
            rest = b;
            Some(a)
        };
        let mut num = || Some(u64::from_le_bytes(take(8)?.try_into().ok()?));
        let [kept_frames, from, to, bpm, beat] = [num()?, num()?, num()?, num()?, num()?];
        let lufs = f32::from_le_bytes(take(4)?.try_into().ok()?);
        let peak = f32::from_le_bytes(take(4)?.try_into().ok()?);
        let key = i16::from_le_bytes(take(2)?.try_into().ok()?);
        let bins = usize::try_from(u64::from_le_bytes(take(8)?.try_into().ok()?)).ok()?;
        let overview = take(bins)?.into();
        let (detail, tail) = rest.as_chunks::<4>();
        // A length far from the one decoding found is another file's.
        let kept_frames = usize::try_from(kept_frames).ok()?;
        if !tail.is_empty() || kept_frames.abs_diff(frames) > frames / 50 + 4096 {
            return None;
        }
        let (bpm, first_beat) = (f64::from_bits(bpm), f64::from_bits(beat));
        Some(KeptDeck {
            frames: kept_frames,
            overview,
            detail: detail.into(),
            grid: bpm.is_finite().then_some(sugar_analysis::Grid { bpm, first_beat }),
            key: (0..24).contains(&key).then_some(sugar_analysis::Key { tonic: (key / 2) as u8, minor: key % 2 == 1 }),
            level: (lufs.is_finite() && peak.is_finite()).then_some(djsugar_engine::loudness::Loudness { lufs, peak }),
            sounding: (usize::try_from(from).ok()?, usize::try_from(to).ok()?),
        })
    }
}

/// A song read while it came whose download stopped short: the deck keeps what it has and waits for another try
/// to bring the whole file, then goes on from it where it is. Only a song that cannot be fetched fails.
#[allow(clippy::too_many_arguments)]
fn whole_instead(
    d: usize,
    n: u64,
    mut entry: Entry,
    g: &sugar_net::growing::Growing,
    why: String,
    playing: bool,
    ears: (bool, bool),
    tx: &Sender<Done>,
) {
    use sugar_net::growing::Outcome;
    let waited = std::time::Instant::now();
    let whole = loop {
        match g.outcome() {
            Outcome::Coming | Outcome::Retrying => std::thread::sleep(std::time::Duration::from_millis(20)),
            Outcome::Whole(p) => break Some(p),
            Outcome::Lost => break None,
        }
    };
    if let Some(p) = &whole {
        entry.source = Source::File(p.as_path().into());
    }
    let decoded = whole.as_ref().map(|p| match std::fs::read(p) {
        Ok(b) => sugar_decode::bytes(b, entry.extension()).map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    });
    let Some(Ok(t)) = decoded else {
        let lost = decoded.and_then(Result::err).unwrap_or(why);
        crate::log::note(&format!("{} could not be had whole: {lost}", entry.title));
        // A fetch followed says itself why the song could not be had; a deck that sounds keeps what it has.
        if !g.followed() {
            let _ = tx.send((Job::Failed(format!("Could not load \"{}\": {lost}", entry.title)), None));
        }
        if !playing {
            let _ = tx.send((Job::Deck(d, n), None));
        }
        return;
    };
    crate::log::note(&format!(
        "{}: its download stopped short ({why}); the whole file came another way after {} ms, {}",
        entry.title,
        waited.elapsed().as_millis(),
        if playing { "playing on from where it was" } else { "playing it" }
    ));
    let job = if playing { Job::Whole(d, n) } else { Job::Deck(d, n) };
    let l = analyse(&t, entry, true, &job, ears, tx, true, None);
    let _ = tx.send((job, Some(l)));
}

/// What is shown and kept of a decoded track: its waveforms, grid, key, lyrics, art and the parts that are not music.
/// With `sound`, its sound too, for the engine; with `was`, what an earlier load kept stands for the sound.
#[allow(clippy::too_many_arguments)]
fn analyse(
    t: &Track,
    entry: Entry,
    detail: bool,
    job: &Job,
    (online, ear): (bool, bool),
    tx: &Sender<Done>,
    sound: bool,
    was: Option<&KeptDeck>,
) -> Loaded {
    let overview = match was {
        Some(k) => k.overview.clone(),
        None if detail => peaks(t, OVERVIEW, 0),
        None => Box::default(),
    };
    let detail = match was {
        Some(k) => k.detail.clone(),
        None if detail => bands(t, DETAIL_FRAMES),
        None => Box::default(),
    };
    let found_grid = match was {
        Some(k) => k.grid,
        None if detail.is_empty() => None,
        None => sugar_analysis::grid(t.rate, &t.frames),
    };
    let grid = found_grid.map(crate::settings::fold);
    // The library measured the key with the same function when it looked through the file.
    let kept = match &entry.source {
        Source::File(p) if !detail.is_empty() => crate::library::meta_cache::get(p).map(|m| (p, m)),
        _ => None,
    };
    let key = match (kept, &entry.source) {
        _ if was.is_some() => was.and_then(|k| k.key),
        (Some((_, m)), _) => m.key,
        _ if detail.is_empty() => None,
        (None, Source::File(p)) => {
            let key = sugar_analysis::key(t.rate, &t.frames);
            let secs = t.frames.len() as f32 / t.rate.max(1) as f32;
            let bpm = grid.map_or(0.0, |g| g.bpm as f32);
            crate::library::meta_cache::put(p, crate::library::Meta { bpm, key, secs });
            key
        }
        (None, _) => sugar_analysis::key(t.rate, &t.frames),
    };
    // A file from the library or history keeps the ISRC its source gave in its tags: canvas and lyrics go by it.
    if let Source::File(p) = &entry.source
        && !detail.is_empty()
        && let Some(code) = djsugar_engine::tags::isrc(p)
    {
        crate::video::canvas::code(&entry.artist, &entry.title, &code);
    }
    let (art, big) = match &entry.source {
        Source::File(p) if !detail.is_empty() => {
            // A picture found online once the song is on its deck is shown there then, not at its next load.
            let secs = (t.frames.len() / t.rate.max(1) as usize) as u32;
            let found_later = {
                let (tx, p, deck) = (tx.clone(), p.clone(), if let Job::Deck(d, _) = *job { Some(d) } else { None });
                let (artist, title) = (entry.artist.clone(), entry.title.clone());
                // Decoded and scaled here, off the screen's thread: a big cover took it tens of ms.
                move || {
                    if let Some(d) = deck {
                        let (small, big) = art(&p, &artist, &title, secs, || {});
                        let _ = tx.send((Job::Art(d, p, small, big), None));
                    }
                }
            };
            art(p, &entry.artist, &entry.title, secs, found_later)
        }
        _ => (None, None),
    };
    let secs = was.map_or(t.frames.len(), |k| k.frames) as f64 / f64::from(t.rate.max(1));
    let lyrics = match &entry.source {
        Source::File(p) if !detail.is_empty() => {
            let found = crate::lyrics::find(p, &entry.artist, &entry.title, secs, false);
            let lacks = (online || ear)
                && (found.lines.iter().all(|l| l.start.is_none()) || ear && crate::lyrics::unchecked(p));
            if let Job::Deck(d, _) = *job
                && (lacks || crate::skips::unasked(p))
            {
                let (tx, p, e, kept) = (tx.clone(), p.clone(), entry.clone(), found.lines.clone());
                std::thread::spawn(move || {
                    // First, as what is marked in a video says where its lyrics are late.
                    if crate::skips::ask(&p) {
                        let _ = tx.send((Job::Skips(d, p.clone()), None));
                    }
                    if lacks {
                        words(d, &p, &e, secs, kept, (online, ear), &tx);
                    }
                });
            }
            found
        }
        _ => crate::lyrics::Lyrics::default(),
    };
    let sounding = was.map_or_else(|| crate::skips::sounding(&t.frames), |k| k.sounding);
    let length = was.map_or(t.frames.len(), |k| k.frames);
    let skips = match &entry.source {
        Source::File(path) if !detail.is_empty() => crate::skips::find(path, t.rate, length, sounding),
        _ => Vec::new(),
    };
    let phrases = grid.map_or_else(Vec::new, |g| crate::automix::phrases(&detail, DETAIL_FRAMES, &g, t.rate));
    let structure = grid.filter(|_| !detail.is_empty()).map(|g| {
        let at = SongAt {
            path: entry.path(),
            downs: &[],
            detail: &detail,
            grid: g,
            rate: t.rate,
            length,
            key,
            phrases: &phrases,
        };
        song_structure(&at, &lyrics.lines, Some((&t.frames, t.rate)), &[])
    });
    // A deck's sound goes on to the engine as decoded here, so the file is decoded once.
    let sound = (sound && !detail.is_empty()).then(|| Arc::new(djsugar_engine::Audio::from_slice(t.rate, &t.frames)));
    if let (Source::File(p), Some(sound)) = (&entry.source, &sound) {
        djsugar_engine::word_timing::give(p, sound.clone());
    }
    let (frames, rate) = (length, t.rate);
    let level = was.map_or_else(|| level(&t.frames, t.rate), |k| k.level);
    if let (Source::File(p), None, false) = (&entry.source, was, detail.is_empty()) {
        let k = KeptDeck {
            frames,
            overview: overview.clone(),
            detail: detail.clone(),
            grid: found_grid,
            key,
            level,
            sounding,
        };
        k.keep(p);
    }
    Loaded {
        entry,
        frames,
        rate,
        level,
        sounding,
        sound,
        overview,
        detail,
        grid,
        key,
        lyrics,
        art,
        big,
        skips,
        phrases,
        structure,
    }
}

/// What a deck's song structure is read from, as loaded.
struct SongAt<'a> {
    path: Option<&'a std::path::Path>,
    /// Its downbeats in seconds, as heard; empty when not (yet) known.
    downs: &'a [f64],
    detail: &'a [[u8; 4]],
    grid: sugar_analysis::Grid,
    rate: u32,
    length: usize,
    key: Option<sugar_analysis::Key>,
    phrases: &'a [djsugar_engine::phrases::Phrase],
}

/// A deck's song structure: its aura with the vocal and stem levels kept for it, its lyrics, and its chroma
/// heard from `sound` or read before.
fn song_structure(
    at: &SongAt,
    lines: &[djsugar_engine::lyrics::Line],
    sound: Option<(&[[f32; 2]], u32)>,
    chroma: &[[u8; 12]],
) -> crate::flow::structure::Structure {
    let vocals = at.path.and_then(djsugar_engine::vocals::cached);
    let stems = at.path.and_then(djsugar_engine::vocals::stems_cached);
    let lyric = crate::flow::structure::lyric_spans(lines, Some(at.grid), at.phrases);
    let aura = crate::flow::aura(&crate::flow::Facts {
        detail: at.detail,
        per: DETAIL_FRAMES,
        grid: Some(at.grid),
        rate: at.rate,
        frames: at.length,
        key: at.key,
        phrases: at.phrases,
        lufs: None,
        genre: None,
        stems: stems.is_some(),
        vocals: vocals.as_deref(),
        vocal_rate: djsugar_engine::vocals::RATE,
        downbeats: at.downs,
        grid_fit: f32::NAN,
    });
    let from = crate::flow::structure::Sources { sound, chroma, stems: stems.as_deref(), length: at.length };
    crate::flow::structure::of_song(at.path, &aura, from, &lyric)
}

/// How loud a track is as ears hear it (EBU R128, quiet intros and silence not counted), and its peak.
fn level(frames: &[[f32; 2]], rate: u32) -> Option<djsugar_engine::loudness::Loudness> {
    let mut meter = djsugar_engine::loudness::LoudnessMeter::new(f64::from(rate));
    frames.iter().for_each(|f| meter.push(*f));
    meter.finish()
}

/// How fast a playing song's auto gain glides to a level learnt late, in dB a second.
const GAIN_GLIDE_DB: f32 = 2.0;
/// The longest time one step of that glide answers for, so a tick after a long sleep moves the level 1 dB at most.
const GAIN_GLIDE_MOST: std::time::Duration = std::time::Duration::from_millis(500);

/// The loudness the music player brings every song to, in LUFS: fuller than a DJ's usual, for a phone and earbuds.
const PLAYER_LUFS: f32 = -11.0;
/// How far the music player lets a quiet song's loudest peaks go past full scale into the master limiter, in dB,
/// to bring it nearer the others rather than leave it quiet.
const LIMITER_DRIVE_DB: f32 = 3.0;

/// The level change that brings a track as loud as `level` to `target` LUFS; a quiet one is lifted only as far as
/// its peaks allow (full scale on DJ decks, [`LIMITER_DRIVE_DB`] past it in the player).
fn auto_gain(level: Option<djsugar_engine::loudness::Loudness>, target: f32, player: bool) -> f32 {
    let ceiling = if player { 10f32.powf(LIMITER_DRIVE_DB / 20.0) } else { 1.0 };
    level.map_or(1.0, |l| l.gain(target, ceiling))
}

#[cfg(test)]
mod auto_gain_tests {
    use super::*;

    #[test]
    fn the_player_brings_songs_to_its_loudness_within_the_limiters_drive() {
        let song = |lufs, peak| Some(djsugar_engine::loudness::Loudness { lufs, peak });
        let db = |g: f32| 20.0 * g.log10();
        // A loud master is turned down, in the player and on a DJ deck alike.
        assert!((db(auto_gain(song(-7.0, 1.0), PLAYER_LUFS, true)) + 4.0).abs() < 0.01);
        // A dynamic one is lifted until its peaks are the drive past full scale, and on a deck only to full scale.
        assert!((db(auto_gain(song(-18.0, 0.9), PLAYER_LUFS, true)) - (LIMITER_DRIVE_DB + 0.92)).abs() < 0.05);
        assert!((db(auto_gain(song(-18.0, 0.9), -14.0, false)) - 0.92).abs() < 0.05);
        // A quiet one with room is brought all the way.
        assert!((db(auto_gain(song(-20.0, 0.25), PLAYER_LUFS, true)) - 9.0).abs() < 0.01);
        assert_eq!(auto_gain(None, PLAYER_LUFS, true), 1.0);
    }

    #[test]
    fn a_gain_learnt_late_glides_by_the_clock_whatever_the_pace_of_frames() {
        let db = |g: f32| 20.0 * g.log10();
        let glided = |ticks: u32, each_ms: u64| {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.decks[0].auto_gain_to = 2.0;
            (0..ticks).for_each(|_| s.glide_gains_by(std::time::Duration::from_millis(each_ms)));
            db(s.decks[0].auto_gain)
        };
        // One second at 120 frames a second and at 4 a second move the level the same 2 dB.
        assert!((glided(120, 1000 / 120) - GAIN_GLIDE_DB * 0.96).abs() < 0.05, "{}", glided(120, 1000 / 120));
        assert!((glided(4, 250) - GAIN_GLIDE_DB).abs() < 0.01, "{}", glided(4, 250));
        // It stops where it was going.
        assert!((glided(40, 250) - db(2.0)).abs() < 0.001);
    }
}

pub fn knob_gain(v: f32) -> f32 {
    if v < 0.5 { (v * 2.0).powi(2) } else { 1.0 + (v - 0.5) * 2.0 }
}

/// Whether quitting asks first: always on a phone, elsewhere only while a deck plays.
fn quit_asks(phone: bool, playing: bool) -> bool {
    phone || playing
}

/// How long Listen crossfades from one song into the next, in seconds, when it doesn't mix as Automix does.
const PLAYER_FADE: f64 = 6.0;
/// The fade Flow falls back to when no plan is ready for a pair: bars of A's end, and at most these seconds.
const FLOW_FALLBACK_BARS: f64 = 4.0;
const FLOW_FALLBACK_MOST: f64 = 8.0;
/// How long the crossfade into a song picked or skipped to by hand takes, in seconds.
const QUICK_FADE: f64 = 0.35;
/// Seconds a tempo bend left by a Flow mix called off takes to ease home.
const FLOW_EASE_SECS: f64 = 6.0;
/// Listen's pages.
/// The text fields that can be typed into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Name,
    /// A name or line typed in the mapping editor.
    Ed,
    Hub,
    Listen,
    Query,
    /// Prepare's song search, or the tag being named in its edit sheet.
    Prep,
    /// A word typed in Lighting: a search, a group's name or what a lamp asks.
    Light,
    Create,
}

pub const LISTEN_HOME: u8 = 0;
pub const LISTEN_LIBRARY: u8 = 1;
pub const LISTEN_SEARCH: u8 = 2;
pub const LISTEN_LISTS: u8 = 3;

/// A planned mix as shown: its shape, bars and seconds to go, 0 once under way.
pub type FlowMix = (String, f64, f64);

impl Auto {
    fn new(listed: bool) -> Self {
        Self {
            next: 0,
            fade: None,
            listed,
            now: false,
            bass: 0,
            held: false,
            quick: false,
            plain: false,
            dj_tempo: false,
            player: false,
        }
    }
}

/// Listen, the player: the decks and Automix underneath, a song at a time on top.
impl State {
    /// Listen crossfades as a player does: a few seconds, each song at its own tempo and brought to one loudness.
    pub fn player_mix(&self) -> bool {
        if self.view == View::Lib {
            !self.settings.on(crate::settings::Opt::ListenMix)
        } else {
            self.auto.is_some_and(|a| a.plain)
        }
    }

    /// In the player a song plays at its own tempo: a sync or a tempo left on a deck from the DJ view is taken
    /// back, gliding while the deck sounds, and said once.
    fn own_tempo(&mut self, d: usize) {
        let synced = self.telemetry.decks[d].sync_lock;
        // A sync moved the engine's rate, not the deck's own: glide back from where the engine has it.
        let held = self.ctl(&djsugar_engine::deck_group(d), "rate") as f32;
        let rate = if synced && self.decks[d].rate == 0.0 { held } else { self.decks[d].rate };
        if !synced && (rate == 0.0 || self.glide[d].is_some()) {
            return;
        }
        if synced {
            self.send(Command::SyncLock(d, false));
            self.telemetry.decks[d].sync_lock = false;
        }
        let title = self.decks[d].loaded.as_ref().map_or_else(String::new, |l| l.entry.title.to_string());
        let off = f64::from(rate) * self.settings.rate_range() * 100.0;
        let why = if synced { "sync held it to the other deck" } else { "its tempo was left set from the DJ view" };
        self.send(Command::KeyLock(d, self.decks[d].key_lock));
        let how = if self.telemetry.decks[d].playing && rate != 0.0 {
            self.glide[d] = Some((rate, std::time::Instant::now()));
            "glides back over 1.2 s"
        } else {
            self.decks[d].rate = 0.0;
            self.send(Command::Rate(d, 0.0));
            "is back at once"
        };
        crate::log::note(&format!(
            "the player plays \"{title}\" on deck {} off its own tempo by {off:+.1} %, as {why}; it {how}",
            d + 1
        ));
    }

    /// A hand put on a control of the decks while the player mixes: the player lets go of the mix at once,
    /// everything left where it is.
    fn hands_on(&mut self, t: Option<Target>) {
        let deck = matches!(
            t,
            Some(
                Target::Play(_)
                    | Target::Cue(_)
                    | Target::Rate(_)
                    | Target::Knob(..)
                    | Target::Crossfader
                    | Target::Sync(_)
                    | Target::LoopIn(_)
                    | Target::LoopOut(_)
                    | Target::LoopSize(..)
                    | Target::LoopToggle(_)
                    | Target::Jog(_)
            )
        );
        if !deck || self.view == View::Lib || !self.auto.is_some_and(|a| a.plain) {
            return;
        }
        // Between mixes the line goes on with the player's own short crossfades; only the tempo and sync the DJ
        // sets are left alone, which the player would otherwise take back each frame. Turning the line over to
        // Automix here made the next mix Automix's long one, the incoming song bent to the other's tempo.
        if let Some(a) = self.auto.as_mut().filter(|a| a.fade.is_none()) {
            if !a.dj_tempo {
                a.dj_tempo = true;
                crate::log::note(
                    "a hand on the decks: the player leaves tempo and sync to the DJ, its mixes stay its own",
                );
            }
            return;
        }
        if let Some((from, ..)) = self.auto.take().and_then(|a| a.fade) {
            self.mix_done(from);
            crate::log::note("a hand on the decks: the player lets go of its mix under way, the DJ has both decks");
        }
    }

    fn loaded_key(&self, d: usize) -> Option<String> {
        self.decks[d].loaded.as_ref().map(|l| entry_key(&l.entry))
    }

    /// The deck whose song Listen shows: the one playing (coming in, through a mix), else the one the crossfader
    /// is over.
    pub fn listen_live(&self) -> Option<usize> {
        let playing = |d: usize| self.telemetry.decks[d].playing;
        if let Some((from, ..)) = self.auto.and_then(|a| a.fade) {
            return Some(1 - from);
        }
        if let Some(d) = self.listen_newest.filter(|_| playing(0) && playing(1)) {
            return Some(d);
        }
        let loaded = |d: usize| self.decks[d].loaded.is_some();
        (0..2).find(|&d| playing(d)).or_else(|| {
            [usize::from(self.crossfader > 0.0), usize::from(self.crossfader <= 0.0)].into_iter().find(|&d| loaded(d))
        })
    }

    /// Asks again for the lyrics of the song Listen plays where they lack times, as a source that refused may
    /// answer now; off the screen's thread.
    fn words_again(&self) {
        let Some(d) = self.listen_live() else { return };
        let Some(l) = &self.decks[d].loaded else { return };
        let Source::File(p) = &l.entry.source else { return };
        if l.lyrics.lines.iter().any(|w| w.start.is_some()) {
            crate::log::note("the playing song's lyrics already have times, so they are not asked again");
            return;
        }
        let secs = l.frames as f64 / f64::from(l.rate.max(1));
        let (tx, p, e, kept) = (self.jobs.0.clone(), p.clone(), l.entry.clone(), l.lyrics.lines.clone());
        std::thread::spawn(move || words(d, &p, &e, secs, kept, (true, false), &tx));
    }

    /// The deck Listen loads its next song on: the one not playing.
    fn listen_deck(&self) -> usize {
        match (0..2).find(|&d| self.telemetry.decks[d].playing) {
            Some(d) => 1 - d,
            None => self.listen_live().unwrap_or(0),
        }
    }

    /// Carries out what the system's media buttons asked for, and tells it what plays when that changes.
    fn media_tick(&mut self) {
        use crate::media::Press;
        let pressed = self.media.pressed();
        let any = !pressed.is_empty();
        for p in pressed {
            // Playing is any deck playing, as the notification shows it: a mix's other deck counts too.
            let playing = self.telemetry.decks.iter().any(|t| t.playing);
            match p {
                Press::Toggle => self.listen_toggle(),
                Press::Play if !playing => self.listen_toggle(),
                Press::Pause if playing => self.listen_toggle(),
                Press::Next => self.listen_next(),
                Press::Prev => self.listen_prev(false),
                Press::Seek(to) => {
                    if let Some(d) = self.listen_live() {
                        let rate = self.decks[d].loaded.as_ref().map_or(0.0, |l| f64::from(l.rate));
                        self.send(Command::Seek(d, (to.max(0.0) * rate).min(self.decks[d].length())));
                    }
                }
                // The decks play on through a call; so does the player where it is asked to.
                Press::Yield
                    if playing && self.view != View::Dj && self.settings.on(crate::settings::Opt::YieldSound) =>
                {
                    self.listen_toggle();
                    self.yielded = true;
                }
                Press::Back if self.yielded => {
                    self.yielded = false;
                    if !playing {
                        self.listen_toggle();
                    }
                }
                Press::Play | Press::Pause | Press::Yield | Press::Back => {}
            }
        }
        // What a press changed is told at once: the button pressed shows it.
        if !self.media.due() && !any {
            return;
        }
        let live = self.listen_live().and_then(|d| self.decks[d].loaded.as_ref().map(|l| (d, l)));
        let now = live.map(|(d, l)| crate::media::Now {
            title: l.entry.title.to_string(),
            artist: l.entry.artist.to_string(),
            length: l.frames as f64 / f64::from(l.rate.max(1)),
            at: self.decks[d].seconds(self.telemetry.decks[d].position).max(0.0),
            playing: self.telemetry.decks[d].playing,
            art: None,
        });
        let art = live.and_then(|(_, l)| l.art.clone());
        self.media.tell(now, art.as_ref());
    }

    /// Ends a mix under way at once, the song coming in left playing alone.
    fn listen_settle(&mut self) {
        let Some(mut a) = self.auto else { return };
        let Some((from, ..)) = a.fade.take() else { return };
        self.listen.spent[from] = self.decks[from].load_number;
        self.send(Command::Play(from, false));
        self.telemetry.decks[from].playing = false;
        a.bass = 0;
        self.auto = Some(a);
        self.mix_done(from);
        self.crossfade(if from == 0 { 1.0 } else { -1.0 });
    }

    /// A song found by the player's search and tapped starts a station of its own: the songs lined up after the
    /// song before are let go, so the queue is filled again with songs like the new one as soon as they come. Kept
    /// on, the old line went on to its songs and the new song's were never taken, the line being far from low.
    fn listen_new_station(&mut self) {
        self.listen.online.line = None;
        self.listen.station.clear();
        self.listen.station_from = None;
        self.listen.radio = true;
        (self.listen.failed_in_row, self.listen.retry_at) = (0, None);
        crate::log::note("the player's line is let go: a song picked by itself starts one of its own");
    }

    /// Puts Automix on for the player when a song is queued with one playing and Automix off, so the queued song
    /// is mixed into when the one playing ends: the owner wants a queue in the player to play on by itself.
    fn listen_auto_on(&mut self, live: usize) {
        if self.view != View::Lib || self.auto.is_some() {
            return;
        }
        let mut a = Auto::new(false);
        a.next = self.listen_index(live).map_or(0, |i| self.listen_from(i as usize));
        a.plain = !self.settings.on(crate::settings::Opt::ListenMix);
        a.player = true;
        self.auto = Some(a);
        crate::log::note("Automix starts: a song was queued in the player");
    }

    /// Takes a test loop's run its next step.
    fn trial_tick(&mut self) {
        use crate::trial::Step;
        let Some(mut trial) = self.trial.take() else { return };
        let now = std::time::Instant::now();
        let found = self.entries.iter().position(|e| matches!(e.source, Source::File(_)));
        let decks = &self.telemetry.decks;
        match trial.step(now, found, self.entries.len(), |d| decks[d].playing && decks[d].position > 0.0) {
            Step::Wait => {}
            Step::Play(i, file) => {
                let kind = if file { "found on the phone" } else { "built in" };
                crate::log::note(&format!("test loop: plays \"{}\", {kind}", self.entries[i].title));
                self.view = View::Lib;
                self.listen_play(i);
                trial.asked(self.listen_deck_asked(), now);
            }
            Step::Heard(after) => {
                crate::log::note(&format!(
                    "test loop: the song is heard {} ms after it was asked for",
                    after.as_millis()
                ));
            }
            Step::Search => {
                let n = self.entries.len();
                let mut ms = [0.0; 2];
                for (q, m) in ["e", "zzqx"].into_iter().zip(&mut ms) {
                    let t = std::time::Instant::now();
                    self.search(q.into());
                    *m = t.elapsed().as_secs_f64() * 1e3;
                }
                self.search(String::new());
                crate::log::note(&format!(
                    "test loop: a search over {n} songs takes {:.2} ms with hits, {:.2} ms with none",
                    ms[0], ms[1]
                ));
            }
            Step::Video => {
                let i = found.unwrap_or(0);
                crate::log::note(&format!(
                    "test loop: plays \"{}\" again, its video over the Library",
                    self.entries[i].title
                ));
                self.listen_vis_mode(2);
                self.listen_play(i);
                // Videos play from the song's page.
                self.listen.open = true;
            }
            Step::ShowDj => {
                crate::log::note("test loop: the decks are shown");
                self.view = View::Dj;
            }
        }
        self.trial = Some(trial);
    }

    /// The deck the last song asked for goes to.
    fn listen_deck_asked(&self) -> usize {
        self.listen_start.map_or(0, |s| s.0)
    }

    /// Plays the library's song `index`: loaded on the free deck, then crossfaded into.
    /// Plays again a song of the History whose file is gone: a kept online song is fetched anew by its ID,
    /// anything else says it is no longer here.
    fn history_play(&mut self, n: usize) {
        let Some(play) = self.plays.all.get(n).cloned() else { return };
        let path = std::path::Path::new(&play.key);
        let kept = path.parent().is_some_and(|p| p.ends_with("youtube_cache"));
        let Some(id) = path.file_stem().and_then(|s| s.to_str()).filter(|_| kept) else {
            crate::log::note(&format!(
                "tap on \"{}\" in the History: its file is gone, nothing to fetch it by",
                play.title
            ));
            self.toast = Some((format!("\"{}\" is no longer in the library", play.title), crate::clock::now()));
            return;
        };
        crate::log::note(&format!("tap on \"{}\" in the History: its file is gone, fetched again as {id}", play.title));
        let hit = sugar_net::Hit { id: id.to_owned(), title: play.title, artist: play.artist, ..Default::default() };
        (self.listen.failed_in_row, self.listen.retry_at) = (0, None);
        self.hub.unfound.retain(|u| *u != hit.id);
        self.listen_settle();
        let d = self.listen_deck();
        self.mix_held[d] = None;
        self.hub.fetch_hit(&hit, crate::hub::SUGGESTER, d);
        self.listen.radio = true;
        self.listen_start = Some((d, self.decks[d].load_number, std::time::Instant::now()));
        self.toast = Some((format!("Getting \"{}\"", hit.title), crate::clock::now()));
    }

    /// A saved TIDAL file whose own tags name another song (`told`) is dropped, with its kept analysis and every
    /// pointer to it, and the song is fetched again for deck `d` by the source it was asked from.
    fn refetch_wrong(&mut self, d: usize, path: &std::path::Path, entry: &Entry, told: &str) {
        let asked = crate::wrong_tidal::purge(path, KeptDeck::file(path));
        let key = path.to_string_lossy();
        self.streamed.retain(|t| t.0 != *key);
        crate::store::save_streamed(&self.streamed);
        self.lib_rev += 1;
        self.decks[d].loading = false;
        let Some((sv, id)) = asked else {
            crate::log::note(&format!(
                "\"{}\": its saved file {} is {told}, another song: dropped with its analysis; nothing to fetch it again by",
                entry.title,
                path.display()
            ));
            self.toast = Some((format!("\"{}\" was saved wrong; search it again", entry.title), crate::clock::now()));
            return;
        };
        crate::log::note(&format!(
            "\"{}\": its saved file {} is {told}, another song: dropped with its analysis, fetched again as {} {id}",
            entry.title,
            path.display(),
            sv.name()
        ));
        let hit = sugar_net::Hit {
            id,
            title: entry.title.to_string(),
            artist: entry.artist.to_string(),
            ..Default::default()
        };
        self.hub.unfound.retain(|u| *u != hit.id);
        self.hub.fetch_hit(&hit, sv, d);
        self.listen_start = Some((d, self.decks[d].load_number, std::time::Instant::now()));
        self.toast = Some((format!("Getting \"{}\" again", hit.title), crate::clock::now()));
    }

    pub fn listen_play(&mut self, index: usize) {
        if index >= self.entries.len() {
            return;
        }
        crate::log::note(&format!("tap on \"{}\": played from the library", self.entries[index].title));
        if self.flow_on() {
            self.flow_reseed(index);
        }
        self.listen_settle();
        self.listen.radio = false;
        self.listen.online.line = None;
        // A song the user picks is his call, not the line's: the wait after failed loads starts over.
        (self.listen.failed_in_row, self.listen.retry_at) = (0, None);
        let d = self.listen_deck();
        self.mix_held[d] = None;
        // Played from the list on screen, the songs after it there come next.
        let after = self.listen_from(index);
        if let Some(a) = &mut self.auto
            && !a.listed
        {
            a.next = after;
        }
        let key = entry_key(&self.entries[index]);
        if self.loaded_key(d).as_deref() == Some(key.as_str()) && !self.decks[d].loading {
            self.send(Command::Seek(d, 0.0));
            self.telemetry.decks[d].position = 0.0;
            self.listen_begin(d);
            return;
        }
        self.listen_start = Some((d, self.decks[d].load_number, std::time::Instant::now()));
        self.load_deck(d, index);
    }

    /// Gets the `n`th song the player's search found online and plays it once it is here, songs like it after.
    /// Asked again within [`ASKED_AGAIN`], coming or sounding already, it is not fetched a second time.
    fn listen_online(&mut self, shelf: u8, n: usize) {
        let Some(hit) = self.listen.online.songs(shelf).get(n).cloned() else { return };
        // A song no source found this session is not asked again on a tap: the user is told, nothing plays.
        if self.hub.unfound.contains(&hit.id) {
            self.toast = Some((format!("\"{}\" was not found", hit.title), crate::clock::now()));
            return;
        }
        if let Some((id, at)) = &self.listen_asked
            && *id == hit.id
            && at.elapsed() < ASKED_AGAIN
        {
            // Taps that came on as it loaded each fetched it again on the other deck, mixed into, six in two seconds.
            crate::log::note(&format!(
                "\"{}\" was asked for again {} ms later; the one load stands",
                hit.title,
                at.elapsed().as_millis()
            ));
            return;
        }
        self.listen_asked = Some((hit.id.clone(), std::time::Instant::now()));
        let from = self.listen.online.from(shelf, n);
        if shelf == crate::listen::browse::PAGE && self.listen.online.page().is_some_and(|p| p.playlists) {
            let at = self.listen.scroll[crate::listen::SCROLL_ARTIST].at;
            let ask = self.hub.list_asker(from, &hit.id);
            self.listen.online.open_list(&hit.title, (from, &hit.id), false, ask, at);
            self.listen.scroll[crate::listen::SCROLL_ARTIST] = Default::default();
            return;
        }
        // A song of an opened list goes on down the list, read in place, after the songs the user asked for next.
        self.listen.online.line = None;
        if shelf == crate::listen::browse::PAGE
            && let Some(key) = self.listen.online.page_key()
        {
            let rows = self.listen.online.songs(shelf).len();
            let shuffle = self.listen.shuffle.is_some().then(|| crate::listen::online::Round::new(0, rows, 0, n));
            let at = if shuffle.is_some() { 1 } else { n + 1 };
            self.listen.online.line = Some(crate::listen::online::Line { key, service: from, at, shuffle });
            let order = if shuffle.is_some() { "shuffled" } else { "in order" };
            crate::log::note(&format!("the player plays the list from row {n} of {rows}, {order}"));
        }
        // A tap is the user's call, not the line's: the wait after failed loads starts over.
        (self.listen.failed_in_row, self.listen.retry_at) = (0, None);
        // A song picked by itself starts a station of its own.
        self.listen.station.clear();
        self.listen.station_from = None;
        self.listen_settle();
        let d = self.listen_deck();
        self.mix_held[d] = None;
        self.hub.fetch_hit(&hit, from, d);
        self.listen.radio = true;
        self.listen_start = Some((d, self.decks[d].load_number, std::time::Instant::now()));
        self.toast = Some((format!("Getting \"{}\"", hit.title), crate::clock::now()));
    }

    /// Plays the opened list shuffled, from a random row of it: the player's shuffle is put on.
    fn listen_list_shuffle(&mut self) {
        let rows = self.listen.online.songs(crate::listen::browse::PAGE).len();
        if rows == 0 {
            return;
        }
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.as_nanos());
        let n = (seed % rows as u128) as usize;
        self.listen.shuffle = Some((n, crate::listen::Player::stride(rows)));
        self.listen_online(crate::listen::browse::PAGE, n);
    }

    /// The song `m` places after the opened list's place, as the queue shows it.
    pub fn listen_lined(&self, m: usize) -> Option<&sugar_net::Hit> {
        let line = self.listen.online.line.as_ref()?;
        let (rows, _) = self.listen.online.list_rows(&line.key)?;
        line.row(line.at + m, rows.len()).and_then(|r| rows.get(r))
    }

    /// How many of the opened list's songs to come the queue shows, at most `limit`.
    pub fn listen_lined_count(&self, limit: usize) -> usize {
        let Some(line) = &self.listen.online.line else { return 0 };
        let len = self.listen.online.list_rows(&line.key).map_or(0, |r| r.0.len());
        line.left(len).min(limit)
    }

    /// Plays the opened list's song `m` places after its place now, and goes on from there.
    fn listen_line_jump(&mut self, m: usize) {
        let Some(hit) = self.listen_lined(m).cloned() else { return };
        let Some(line) = &mut self.listen.online.line else { return };
        line.at += m + 1;
        let sv = line.service;
        crate::log::note(&format!("the player skips {m} songs of the list to \"{}\"", hit.title));
        self.listen_settle();
        let d = self.listen_deck();
        self.mix_held[d] = None;
        self.hub.fetch_hit(&hit, sv, d);
        self.listen_start = Some((d, self.decks[d].load_number, std::time::Instant::now()));
    }

    /// The next song of the opened list the player goes on down, read from the list's rows where they are kept;
    /// none while more rows are still coming, and the line ends when the list is gone or over without repeat.
    fn listen_line_next(&mut self) -> Option<(sugar_net::Hit, crate::hub::Service)> {
        let mut line = self.listen.online.line.clone()?;
        let known = self.listen.online.list_rows(&line.key).map_or(0, |r| r.0.len());
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.subsec_nanos());
        if line.next_round(known, seed as usize) {
            let span = known - line.shuffle.map_or(0, |r| r.base);
            crate::log::note(&format!(
                "the {span} rows that came while the list played are shuffled in a round of their own"
            ));
            self.listen.online.line = Some(line.clone());
        }
        let Some((rows, loading)) = self.listen.online.list_rows(&line.key) else {
            crate::log::note("the list played is no longer kept: songs like the last one follow");
            self.listen.online.line = None;
            return None;
        };
        let len = rows.len();
        // Songs no source found this session are passed over as the line reaches them, said once each pass.
        let mut at = line.at;
        while let Some(r) = line.row(at, len).filter(|&r| at < line.at + len && self.hub.unfound.contains(&rows[r].id))
        {
            crate::log::note(&format!("the player passes over \"{}\": it was not found", rows[r].title));
            self.toast = Some((format!("Skipped \"{}\": not found", rows[r].title), crate::clock::now()));
            at += 1;
        }
        if let Some(r) = line.row(at, len) {
            let hit = rows[r].clone();
            if let Some(l) = &mut self.listen.online.line {
                l.at = at + 1;
            }
            return Some((hit, line.service));
        }
        if loading {
            return None;
        }
        // A list of one row played again would be the same song over: songs like it follow instead.
        if self.listen.repeat == crate::listen::REPEAT_ALL && len > 1 {
            let shuffle = line.shuffle.map(|_| crate::listen::online::Round::new(0, len, 0, 0));
            let again = crate::listen::online::Line { at: 1, shuffle, ..line };
            let hit = again.row(0, len).map(|r| rows[r].clone())?;
            crate::log::note(&format!("the list played is over: it starts again from its first of {len} rows"));
            self.listen.online.line = Some(again);
            return Some((hit, line.service));
        }
        crate::log::note(&format!("the list played is over after {len} rows: songs like the last one follow"));
        self.listen.online.line = None;
        None
    }

    /// Whether the player's line goes on: on its own page, or in another view while its Automix still drives
    /// the decks (a DJ's own Automix list stops it).
    fn listen_drives(&self) -> bool {
        self.view == View::Lib || self.auto.is_some_and(|a| !a.listed)
    }

    /// Songs like the one playing, for when it was picked by itself: asked about once it has played a while, and
    /// the first not heard lately put on the other deck for Automix to go on to.
    fn listen_radio(&mut self) {
        if !self.listen.radio || !self.listen_drives() || self.listen.repeat == crate::listen::REPEAT_ONE {
            return;
        }
        let Some(d) = self.listen_live().filter(|&d| self.telemetry.decks[d].playing) else { return };
        let Some(l) = &self.decks[d].loaded else { return };
        let key = entry_key(&l.entry);
        if self.listen.radio_for.as_deref() == Some(key.as_str())
            || self.decks[d].seconds(self.telemetry.decks[d].position) < 8.0
            || self.auto.is_some_and(|a| a.fade.is_some())
            || self.decks[1 - d].loading
            || self.telemetry.decks[1 - d].playing
            || self.listen_start.is_some()
            || self.listen.pressed.waiting()
        {
            return;
        }
        if !self.listen.up_next.is_empty() {
            self.listen.radio_for = Some(key);
            let up = self.listen.up_next.remove(0);
            return self.listen_up(up, Some(1 - d));
        }
        let title = l.entry.title.to_string();
        if self.listen.online.line.is_some() {
            if let Some((hit, sv)) = self.listen_line_next() {
                self.listen.radio_for = Some(key);
                return self.listen_up(crate::listen::Up::Hit(hit, sv), Some(1 - d));
            }
            if self.listen.online.line.is_some() {
                return;
            }
        }
        // Nothing lined up yet: the songs like this one are still being asked for.
        if self.listen.station.is_empty() {
            return;
        }
        self.listen.radio_for = Some(key);
        self.listen.heard_one(crate::related::song_key(&title));
        let heard = |h: &sugar_net::Hit| {
            let n = crate::related::song_key(&h.title);
            self.listen.heard.contains(&n)
        };
        let fresh: Vec<_> = std::mem::take(&mut self.listen.station).into_iter().filter(|h| !heard(h)).collect();
        self.listen.station = fresh;
        if self.listen.station.is_empty() {
            return;
        }
        let at = if self.flow_on() { self.flow_station_pick(d) } else { 0 };
        let next = self.listen.station.remove(at);
        crate::log::note(&format!(
            "the player goes on to \"{}\" ({} more lined up)",
            next.title,
            self.listen.station.len()
        ));
        self.listen.heard_one(crate::related::song_key(&next.title));
        self.hub.fetch_hit(&next, crate::hub::SUGGESTER, 1 - d);
        self.hub.prepare(&self.listen.station, crate::hub::SUGGESTER);
    }

    /// Flow's choice of the station's song to play after the one on deck `d`: a learnt ranking of the scene it
    /// is of after this song, the listener's taste and how it mixes (the catalogue's tempo and key before any
    /// fetch), a few songs ahead; logged with why. The station's place of it.
    fn flow_station_pick(&mut self, d: usize) -> usize {
        use crate::flow::station;
        self.flow_station.load();
        let Some(l) = &self.decks[d].loaded else { return 0 };
        let key = entry_key(&l.entry);
        let prof = crate::flow::perceive::profile(self, &key);
        let feat = prof.map(|p| &p.features);
        let meta = prof.and_then(|p| p.meta.as_ref());
        // The planner's tempo (an unsure grid's set to the catalogue's), so the pick and the mix agree on it.
        let heard = self.aura_of(d).map(|a| a.bpm as f32).filter(|b| *b > 0.0);
        let bpm = heard.or(feat.map(|f| f.bpm as f32).filter(|b| *b > 0.0)).or(meta.map(|m| m.bpm as f32));
        let bpm = bpm.unwrap_or(0.0);
        let tone = feat
            .and_then(|f| f.key.as_ref())
            .and_then(|k| djsugar_engine::key::Key::parse(&k.0))
            .or_else(|| meta.and_then(|m| djsugar_engine::key::Key::parse(&m.key)));
        let mut artists = self.flow_station_heard.clone();
        artists.push(crate::related::sound(&l.entry.artist));
        // Genres by the Greek song table: the playing song's own, the artists' usual before it.
        use crate::flow::greek;
        let song = greek::find(meta.map_or("", |m| m.isrc.as_str()), &l.entry.artist, &l.entry.title);
        let mut genres: Vec<&'static str> =
            self.flow_station_heard.iter().filter_map(|a| greek::artist_genre(a)).collect();
        genres.extend(song.map(|s| s.genre.as_str()).or_else(|| greek::artist_genre(&l.entry.artist)));
        let odd = song.is_some_and(greek::Song::odd);
        let bpm = song.map_or(bpm, |s| greek::prior().felt(&s.genre, bpm));
        let played = artists.len();
        let seed = self.flow_station_heard.first().cloned().unwrap_or_default();
        let n = artists.len();
        let jumped = n > 1 && self.flow_scenes.fit(&artists[n - 2], &artists[n - 1]) < 0.2;
        let energy = feat.map_or(0.5, |f| f.energy_mean);
        crate::flow::arc::began(&key, energy, bpm, 0.0, 0.0);
        let arc = crate::flow::arc::ahead(station::DEPTH, crate::flow::audience::sensed());
        // Only the offered songs heard by the playing song's model are compared with it.
        let model = prof.and_then(|p| p.embedding.as_ref()).map(|e| e.model);
        let sound_of = |p: &crate::flow::perceive::Profile| {
            p.embedding.as_ref().filter(|e| Some(e.model) == model).map(|e| e.values.clone())
        };
        let sound = prof.and_then(sound_of);
        // The offered songs Flow has heard: their profile is kept by a file named by their ID.
        let heard_sound: std::collections::HashMap<&str, Box<[f32]>> = if sound.is_none() {
            Default::default()
        } else {
            let ids: std::collections::HashSet<&str> = self.listen.station.iter().map(|h| h.id.as_str()).collect();
            crate::flow::perceive::known(self)
                .filter_map(|(k, p)| {
                    let stem = std::path::Path::new(k).file_stem()?.to_str()?;
                    let id = ids.get(stem)?;
                    Some((*id, sound_of(p)?))
                })
                .collect()
        };
        let now = station::Now { bpm, key: tone, artists, played, seed, jumped, arc, sound, genres, odd };
        let heard = crate::flow::history::taste();
        let taste = &self.listen.taste;
        let of = self.listen.station.len();
        // The listener's word on each offered song and its artist, and the energy of those Flow has heard.
        let stamp = crate::flow::taste::now();
        let word: Vec<f32> = crate::flow::taste::with(false, |t| {
            let lean = |h: &sugar_net::Hit| {
                t.song_lean(&crate::related::song_key(&h.title), &crate::related::sound(&h.artist), stamp)
            };
            self.listen.station.iter().map(lean).collect()
        });
        let ids: std::collections::HashSet<&str> = self.listen.station.iter().map(|h| h.id.as_str()).collect();
        let heard_energy: std::collections::HashMap<&str, f32> = crate::flow::perceive::known(self)
            .filter_map(|(k, p)| {
                Some((*ids.get(std::path::Path::new(k).file_stem()?.to_str()?)?, p.features.energy_mean))
            })
            .collect();
        let cands: Vec<station::Cand> = self
            .listen
            .station
            .iter()
            .enumerate()
            .map(|(at, h)| {
                // The catalogue's tempo and key before any fetch: TIDAL's, else Deezer's tempo.
                let (b, k) = sugar_net::tidal::tempo_of(&h.id).unwrap_or_default();
                let b = if b > 0.0 { b } else { sugar_net::deezer::tempo_of(&h.id).unwrap_or(0.0) };
                let who = crate::related::sound(&h.artist);
                let c = heard.credit(&h.artist, &h.title, "", h.seconds);
                let song = greek::find("", &h.artist, &h.title);
                let b = song.map_or(b, |s| greek::prior().felt(&s.genre, if b > 0.0 { b } else { s.bpm }));
                station::Cand {
                    bpm: b,
                    genre: song.map(|s| s.genre.as_str()).or_else(|| greek::artist_genre(&h.artist)),
                    odd: song.is_some_and(greek::Song::odd),
                    key: djsugar_engine::key::Key::parse(&k),
                    liked: taste.liked.contains(&who),
                    skipped: taste.skipped.contains(&who),
                    artist: who,
                    at,
                    of,
                    credit: c.liked,
                    plays: c.plays,
                    sound: heard_sound.get(h.id.as_str()).cloned(),
                    word: word[at],
                    energy: heard_energy.get(h.id.as_str()).copied(),
                }
            })
            .collect();
        drop(heard);
        let Some((at, why)) = station::pick(&self.flow_station, &self.flow_scenes, &now, &cands) else { return 0 };
        let playing = now.artists.last().map_or("", String::as_str);
        let c = &cands[at];
        let f = station::features(
            station::style_of(&self.flow_scenes, &now, playing, &c.artist, now.played),
            now.bpm,
            now.key,
            c,
            now.played,
            None,
        );
        let f = station::shaped(&now, 0, c, f);
        crate::flow::arc::turned(1.0 - f[0].clamp(0.0, 1.0));
        crate::log::note(&format!(
            "flow pick: \"{}\" by {}: {why}",
            self.listen.station[at].title, self.listen.station[at].artist
        ));
        self.flow_station.picked(crate::related::song_key(&self.listen.station[at].title), f);
        self.flow_station_heard = now.artists;
        if self.flow_station_heard.len() > 8 {
            self.flow_station_heard.remove(0);
        }
        at
    }

    /// Takes in the related songs that came, keeping them by song.
    fn related_in(&mut self) {
        for (of, hits, ms) in std::mem::take(&mut self.hub.related_got) {
            crate::log::note(&format!(
                "related songs for \"{}\": {} in {ms} ms",
                of.split('\n').nth(1).unwrap_or_default(),
                hits.len()
            ));
            // An empty answer is mostly a failed ask: kept only for a while, so the song is asked again.
            if hits.is_empty() {
                self.listen.related_failed.retain(|f| f.0 != of);
                self.listen.related_failed.push((of, std::time::Instant::now()));
                continue;
            }
            let seed = crate::related::sound(of.split('\n').next().unwrap_or_default());
            self.flow_scenes.add(&seed, hits.iter().map(|h| crate::related::sound(&h.artist)));
            self.listen.related.retain(|r| r.0 != of);
            self.listen.related.push((of, hits));
            if self.listen.related.len() > crate::related::KEEP_RELATED {
                self.listen.related.remove(0);
            }
        }
    }

    /// The related songs' panel: started over for a new song (held while the user browses down the last one's),
    /// and the next page asked as its end comes near.
    fn listen_alike(&mut self) {
        use crate::listen::{SCROLL_ALIKE, alike};
        if !self.listen.online.alike.open {
            return;
        }
        self.related_in();
        let Some(l) = self.listen_live().and_then(|d| self.decks[d].loaded.as_ref()) else { return };
        let scroll = self.listen.scroll[SCROLL_ALIKE];
        let a = &mut self.listen.online.alike;
        let fresh = a.playing(&l.entry.artist, &l.entry.title, scroll.at > alike::DEEP);
        if fresh || (scroll.at <= 1.0 && a.at_top()) {
            self.listen.scroll[SCROLL_ALIKE] = Default::default();
        }
        let a = &mut self.listen.online.alike;
        let came = a.awaited().map(|w| {
            let got = self.listen.related.iter().position(|r| r.0 == w);
            (got, self.listen.related_failed.iter().any(|f| f.0 == w))
        });
        match came {
            Some((Some(n), _)) => {
                a.take(&self.listen.related[n].1);
            }
            Some((None, failed)) if failed || a.overdue() => a.failed(),
            _ => {}
        }
        let shown = self.listen.areas[SCROLL_ALIKE].h;
        let near = scroll.at + shown + alike::ROW * alike::AHEAD >= a.songs.len() as f32 * alike::ROW;
        let Some(seed) = a.want(near) else { return };
        a.asked(seed.clone());
        match self.listen.related.iter().find(|r| r.0 == seed) {
            Some(r) => {
                a.take(&r.1);
            }
            None => self.listen.related_asks += self.hub.ask_pinned(seed) as u32,
        }
    }

    /// Songs like the radio's song playing: asked for once, as soon as it plays, and kept by song, so that going
    /// back to it or on again asks nothing; the station is topped up from them as it runs low.
    fn listen_related(&mut self) {
        if !self.listen.radio || !self.listen_drives() {
            return;
        }
        let Some(d) = self.listen_live().filter(|&d| self.telemetry.decks[d].playing) else { return };
        let Some(l) = &self.decks[d].loaded else { return };
        let (artist, title) = (l.entry.artist.to_string(), l.entry.title.to_string());
        let asked = format!("{artist}\n{title}");
        self.related_in();
        // The song playing and the next two are asked for side by side, so a burst of presses finds them answered.
        let mut wanted = vec![asked.clone()];
        wanted.extend(self.listen.station.iter().take(2).map(|h| format!("{}\n{}", h.artist, h.title)));
        self.listen.related_failed.retain(|f| f.1.elapsed() < crate::related::ASK_AGAIN);
        wanted.retain(|k| {
            !self.listen.related.iter().any(|r| r.0 == *k) && !self.listen.related_failed.iter().any(|f| f.0 == *k)
        });
        self.listen.related_asks += self.hub.ask_related(&wanted) as u32;
        let Some(kept) = self.listen.related.iter().position(|r| r.0 == asked) else { return };
        // A song just picked is still on its way: the one fading out is not what its line is to follow.
        if self.listen_start.is_some() {
            return;
        }
        // The station runs low: topped up from the song playing, its songs after those already lined up.
        if self.listen.station.len() < STATION_LOW && self.listen.station_from.as_deref() != Some(asked.as_str()) {
            let more = self.listen.related[kept].1.clone();
            self.listen.station_from = Some(asked);
            let began = std::time::Instant::now();
            // The station's names as said, worked out once: not again for every song offered.
            let mut known: std::collections::HashSet<String> =
                self.listen.station.iter().map(|s| crate::related::song_key(&s.title)).collect();
            known.extend(self.listen.heard.iter().cloned());
            known.insert(crate::related::song_key(&title));
            let last = self.listen.station.last().map_or(artist.as_str(), |h| h.artist.as_str()).to_string();
            let (new, refused) = crate::related::line_up(&title, more, &known, &self.listen.taste, &last);
            let mut why: Vec<(&str, usize)> = Vec::new();
            for (_, r) in &refused {
                match why.iter_mut().find(|w| w.0 == r.why()) {
                    Some(w) => w.1 += 1,
                    None => why.push((r.why(), 1)),
                }
            }
            for (w, n) in why {
                crate::log::note(&format!("related songs for \"{title}\": {n} refused, {w}"));
            }
            crate::log::note(&format!(
                "the player's line is filled again: {} new from \"{title}\" by \"{artist}\" in {} ms, {} lined up",
                new.len(),
                began.elapsed().as_millis(),
                self.listen.station.len() + new.len()
            ));
            self.listen.station.extend(new);
        }
    }

    /// A finger on a row of the player's library or search at `(x, y)`: along it to the right, the row follows
    /// it to be queued, and the list does not scroll. Says whether the finger goes along.
    fn listen_row_swipe(&mut self, t: Target, (x, y): (f32, f32)) -> bool {
        let Some(start) = self.drags.iter().find(|d| d.target == Some(t)).map(|d| d.start) else { return false };
        let what = match t {
            Target::Library => {
                let row = ((start.1 - self.library.y - 30.0 + self.scroll) / self.row_h).floor();
                match self.listen_row(row.max(0.0) as usize) {
                    Some(r) if row >= 0.0 && start.1 > self.library.y + 30.0 => Self::row_target(r),
                    _ => return false,
                }
            }
            t => t,
        };
        let went = (x - start.0, y - start.1);
        let w = match self.listen.row_swipe {
            Some(w) if w.what == what => self.listen.row_swipe.insert(w),
            _ => self.listen.row_swipe.insert(crate::listen::RowSwipe { what, dx: 0.0, across: None }),
        };
        if w.across.is_none() && went.0.hypot(went.1) > 12.0 {
            // In Next up it is to the left, to take a song off; elsewhere to the right, to put one on.
            let along = if self.listen.queue { -went.0 } else { went.0 };
            w.across = Some(along > went.1.abs() * 1.3);
        }
        if w.across == Some(true) {
            // In Next up a row goes left, to come off it; elsewhere right, to go on it.
            w.dx = if self.listen.queue { went.0.min(0.0) } else { went.0.max(0.0) };
            true
        } else {
            false
        }
    }

    /// Puts the song of a swiped row on the queue, after those asked for before it; with nothing lined up on the
    /// other deck, it goes there at once to come next.
    fn listen_enqueue(&mut self, what: Target) {
        use crate::listen::Up;
        let up = match what {
            Target::ListenSong(i) | Target::ListenPick(i) => {
                let Some(up) = self.up_track(i) else { return };
                up
            }
            Target::ListenOnline(shelf, n) => {
                let n = usize::from(n);
                let Some(h) = self.listen.online.songs(shelf).get(n).cloned() else { return };
                Up::Hit(h, self.listen.online.from(shelf, n))
            }
            Target::ListenNet(n) => {
                let Some((h, sv)) = self.net_songs.get(usize::from(n)).and_then(net_hit) else { return };
                Up::Hit(h, sv)
            }
            _ => return,
        };
        let name = match &up {
            Up::Track(key) => self.entry_by_key(key).map_or_else(String::new, |i| self.entries[i].title.to_string()),
            Up::Hit(h, _) => h.title.clone(),
        };
        self.toast = Some((format!("\"{name}\" added to the queue"), crate::clock::now()));
        // A song asked for and still coming counts as playing: songs queued meanwhile line up after it, not
        // over it on its deck (the last queued played first).
        let starting = self.listen_start.map(|s| s.0).filter(|&d| {
            self.decks[d].loading || self.hub.fetching.iter().any(|f| f.1 == d) || self.play_on_load == Some(d)
        });
        let Some(live) = self.listen_live().filter(|&d| self.telemetry.decks[d].playing).or(starting) else {
            // Nothing plays: it plays now.
            return self.listen_up(up, None);
        };
        if self.queue_readied.is_some_and(|d| d == live || self.telemetry.decks[d].playing) {
            self.queue_readied = None;
        }
        self.listen.up_next.push(up);
        self.listen_auto_on(live);
        let other = 1 - live;
        let idle = !self.telemetry.decks[other].playing;
        if self.listen.up_next.len() == 1 && idle && self.listen_start.is_none() && self.queue_readied != Some(other) {
            self.queue_readied = Some(other);
            let up = self.listen.up_next.remove(0);
            // The radio leaves the song playing be: what follows it is chosen.
            self.listen.radio_for = self.decks[live].loaded.as_ref().map(|l| entry_key(&l.entry));
            self.listen_up(up, Some(other));
        }
    }

    /// The library's song `i` as a song lined up: held by what it is, as the library may be sorted or scanned
    /// again before it comes.
    fn up_track(&self, i: u32) -> Option<crate::listen::Up> {
        self.entries.get(i as usize).map(|e| crate::listen::Up::Track(entry_key(e)))
    }

    /// Where the library's song of key `key` is now.
    pub fn entry_by_key(&self, key: &str) -> Option<usize> {
        // `entries` is written in many places, some of them tests that tell no one: a place found is trusted
        // only when the song there still has the key, and a key not found only while the list is as it was.
        let of = (self.lib_rev, self.entries.len());
        let found = |m: &std::collections::HashMap<String, usize>| {
            m.get(key).copied().filter(|&i| self.entries.get(i).is_some_and(|e| key_of(e) == key))
        };
        let mut keys = self.keys.borrow_mut();
        let known = (keys.0, keys.1) == of;
        if known && let Some(i) = found(&keys.2) {
            return Some(i);
        }
        if known && !keys.2.contains_key(key) {
            return None;
        }
        (keys.0, keys.1) = of;
        keys.2.clear();
        for (i, e) in self.entries.iter().enumerate().rev() {
            keys.2.insert(key_of(e).into_owned(), i);
        }
        found(&keys.2)
    }

    /// Plays a queued song on `deck`, lined up to come next, or now with no deck given.
    fn listen_up(&mut self, up: crate::listen::Up, deck: Option<usize>) {
        use crate::listen::Up;
        let now = deck.is_none();
        let d = deck.unwrap_or_else(|| self.listen_deck());
        self.mix_held[d] = None;
        match up {
            Up::Track(key) => match self.entry_by_key(&key) {
                Some(i) if now => self.listen_play(i),
                Some(i) => self.load_deck(d, i),
                None => crate::log::note("a song lined up is no longer in the collection: passed over"),
            },
            Up::Hit(h, sv) => {
                if now {
                    self.listen_settle();
                    self.listen_start = Some((d, self.decks[d].load_number, std::time::Instant::now()));
                }
                self.hub.fetch_hit(&h, sv, d);
            }
        }
    }

    /// Asks online for the genre of each track not yet known, one after another on a thread of its own.
    fn find_genres(&mut self) {
        if std::mem::replace(&mut self.genres_asking, true) {
            return;
        }
        let known: std::collections::HashSet<&str> =
            self.genres.iter().flat_map(|(_, k)| k.iter().map(String::as_str)).collect();
        let asks: Vec<(String, String, String)> = self.entries[SAMPLES.len()..]
            .iter()
            .map(|e| (entry_key(e), e.artist.to_string(), e.title.to_string()))
            .filter(|(k, ..)| !known.contains(k.as_str()))
            .collect();
        if asks.is_empty() {
            self.genres_asking = false;
            return;
        }
        let tx = self.jobs.0.clone();
        let _ = std::thread::Builder::new().name("genres".into()).spawn(move || {
            for (key, artist, title) in asks {
                // A video is looked for by the song it is: "RACK, FLY LO - MIA (Official Audio)" is MIA by RACK.
                let (artist, title) = crate::estimate::song_of(&artist, &title);
                if let Some(d) = crate::store::dir() {
                    sugar_net::genre::keep_in(d.join("artists.tsv"));
                }
                let known = crate::estimate::artist_genres(&artist);
                // As quick as a list's guess: the artist's sources are remembered, the slow search left out.
                let g = sugar_net::genre::quick(&artist, &title, &known);
                if tx.send((Job::Genre(key, g), None)).is_err() {
                    return;
                }
            }
            // An empty key says all were asked.
            let _ = tx.send((Job::Genre(String::new(), None), None));
        });
    }

    /// Files a track under its genre and style, kept on disk now and then as they come.
    fn genre_found(&mut self, key: String, g: Option<sugar_net::genre::Genre>) {
        self.genres_rev += 1;
        if key.is_empty() {
            self.genres_asking = false;
            self.genres.sort_by_key(|g| std::cmp::Reverse(g.1.len()));
            return crate::store::save_genres(&self.genres);
        }
        let names = match g {
            Some(g) if g.main == g.style => vec![g.main],
            Some(g) => vec![g.main, g.style],
            None => vec![String::new()],
        };
        for name in names {
            match self.genres.iter_mut().find(|(n, _)| *n == name) {
                Some((_, keys)) => keys.push(key.clone()),
                None => self.genres.push((name, vec![key.clone()])),
            }
        }
        self.genres_found += 1;
        if self.genres_found.is_multiple_of(20) {
            self.genres.sort_by_key(|g| std::cmp::Reverse(g.1.len()));
            crate::store::save_genres(&self.genres);
        }
    }

    /// What the genres are now: how many, how many tracks are filed, and how often they were filed or put in order.
    fn genres_stamp(&self) -> (usize, usize, u64) {
        (self.genres.len(), self.genres.iter().map(|g| g.1.len()).sum(), self.genres_rev)
    }

    /// Makes [`Self::genre_of`] a lookup until the genres change: for a screen that asks it of every row.
    pub fn genres_ready(&mut self) {
        let stamp = self.genres_stamp();
        if self.genre_by.0 == stamp {
            return;
        }
        let mut by: HashMap<String, usize> = HashMap::new();
        for (n, (name, keys)) in self.genres.iter().enumerate().filter(|g| !g.1.0.is_empty()) {
            for k in keys {
                // The longest name wins, the later of two as long.
                match by.get_mut(k.as_str()) {
                    Some(had) if self.genres[*had].0.len() > name.len() => {}
                    Some(had) => *had = n,
                    None => drop(by.insert(k.clone(), n)),
                }
            }
        }
        self.genre_by = (stamp, by);
    }

    /// The genre a track was filed under, its style when it has one.
    pub fn genre_of(&self, key: &str) -> Option<&str> {
        if self.genre_by.0 == self.genres_stamp() {
            return self.genre_by.1.get(key).map(|&n| self.genres[n].0.as_str());
        }
        self.genres
            .iter()
            .filter(|(n, k)| !n.is_empty() && k.iter().any(|x| x == key))
            .map(|(n, _)| n.as_str())
            .max_by_key(|n| n.len())
    }

    /// Plays the `n`th song lined up on the station now, the songs before it passed over.
    fn listen_station(&mut self, n: usize) {
        if n >= self.listen.station.len() {
            return;
        }
        let hit = self.listen.station.remove(n);
        self.listen_settle();
        let d = self.listen_deck();
        self.mix_held[d] = None;
        self.listen.heard_one(crate::related::song_key(&hit.title));
        self.hub.fetch_hit(&hit, crate::hub::SUGGESTER, d);
        self.listen.radio = true;
        self.listen_start = Some((d, self.decks[d].load_number, std::time::Instant::now()));
        self.toast = Some((format!("Getting \"{}\"", hit.title), crate::clock::now()));
    }

    /// Takes in the related songs and picks kept from the last launch, the ones asked since winning; keeps
    /// them again as they change.
    fn listen_kept(&mut self) {
        if let Some(mut had) = self.listen.kept.take() {
            had.related.retain(|r| !self.listen.related.iter().any(|n| n.0 == r.0));
            let newer = std::mem::replace(&mut self.listen.related, had.related);
            self.listen.related.extend(newer);
            let over = self.listen.related.len().saturating_sub(crate::related::KEEP_RELATED);
            self.listen.related.drain(..over);
            // Shown at once, picked for nobody, so Home still asks for picks behind them.
            if self.listen.online.picks.1.is_empty() {
                self.listen.online.picks = (Vec::new(), had.picks);
            }
        }
        self.listen.kept.keep(&self.listen.related, &self.listen.online.picks.1);
    }

    /// Fetches the song a run of next presses ended on, once they have stopped by `now`.
    fn listen_pressed(&mut self, now: std::time::Instant) {
        let Some(run) = self.listen.pressed.due(now) else { return };
        crate::log::note(&format!(
            "next pressed {} times in {} ms: playing \"{}\", {} passed over unfetched ({} more lined up)",
            run.presses,
            run.last.duration_since(run.first).as_millis(),
            run.hit.title,
            run.presses - 1,
            self.listen.station.len()
        ));
        self.listen_settle();
        self.listen_start = Some((run.deck, run.was, run.first));
        if let Some(i) = run.entry {
            return self.load_deck(run.deck, i);
        }
        self.hub.fetch_hit(&run.hit, crate::hub::SUGGESTER, run.deck);
        self.hub.prepare(&self.listen.station, crate::hub::SUGGESTER);
    }

    /// The first failed load is passed over at once; after that the line waits 2, 4, ... up to 64 s.
    fn listen_failed_once(&mut self) {
        self.listen.failed_in_row += 1;
        let k = self.listen.failed_in_row;
        if k >= 2 {
            let secs = 1u64 << (k - 1).min(6);
            self.listen.retry_at = Some(std::time::Instant::now() + std::time::Duration::from_secs(secs));
            crate::log::note(&format!("the player: {k} songs in a row could not be loaded, so it waits {secs} s"));
        }
    }

    /// Gets the songs of the rows in sight ready before a tap, their match, link and front: a search's top rows
    /// once its words and results have settled, a page's first songs as it opens, and any list's rows that stay
    /// in sight a moment while it is scrolled. Rows gone from sight are let go before they start.
    fn look_ahead(&mut self, now: std::time::Instant) {
        use crate::ahead::Row;
        use crate::ahead::version;
        use crate::listen::browse::{FOUND, PAGE};
        let online = &self.listen.online;
        let found = version((&online.found.words, online.found.songs.len()));
        let page = version((online.page_key(), online.songs(PAGE).len()));
        let hub = version((self.hub.hits.first().map(|h| &h.id), self.hub.hits.len()));
        let related = version(&self.hub.suggested_for.0);
        let mut rows: Vec<(Row, sugar_net::Hit, crate::hub::Service)> = Vec::new();
        let mut add = |list: &'static str, version: u64, settles: bool, hit: Option<&sugar_net::Hit>, sv| {
            let Some(h) = hit else { return };
            let key = format!("{list}:{}", h.id);
            if !rows.iter().any(|r| r.0.key == key) {
                rows.push((Row { list, version, key, settles }, h.clone(), sv));
            }
        };
        // An album's songs in order, an artist's top songs, from the page's top whether in sight yet or not.
        if online.page().is_some() {
            for n in 0..crate::ahead::ROWS.min(online.songs(PAGE).len()) {
                add("page", page, true, online.songs(PAGE).get(n), online.from(PAGE, n));
            }
        }
        for t in self.hits.iter().map(|h| h.target) {
            match t {
                Target::HubLoad(i, _) => add("hub", hub, true, self.hub.hits.get(i), self.hub.source(i)),
                Target::SuggestRow(n) => {
                    add("related", related, false, self.hub.suggested.get(n), self.hub.suggested_for.1)
                }
                Target::ListenOnline(shelf, n) => {
                    let n = usize::from(n);
                    let (list, version, settles) = match shelf {
                        FOUND => ("found", found, true),
                        PAGE => ("page", page, true),
                        _ => ("shelf", u64::from(shelf), false),
                    };
                    add(list, version, settles, online.songs(shelf).get(n), online.from(shelf, n));
                }
                Target::ListenQueued(m) => {
                    if let Some(crate::listen::Up::Hit(h, sv)) = self.listen.up_next.get(usize::from(m)) {
                        add("up next", 0, false, Some(h), *sv);
                    }
                }
                Target::ListenLined(m) => {
                    let sv = online.line.as_ref().map(|l| l.service);
                    if let Some(sv) = sv {
                        add("up next", 0, false, self.listen_lined(usize::from(m)), sv);
                    }
                }
                _ => {}
            }
        }
        let shown: Vec<Row> = rows.iter().map(|r| r.0.clone()).collect();
        let due = self.hub.due(&shown, now);
        if due.is_empty() && !self.ahead_wanted {
            return;
        }
        self.ahead_wanted = !due.is_empty();
        let wanted = due.into_iter().map(|i| (rows[i].1.clone(), rows[i].2)).collect();
        self.hub.ready_ahead(wanted);
    }

    /// Gets the whole of the next song of the player's line into the cache once the one playing has played on
    /// unbroken a few seconds: the song asked for next, else the opened list's next, else the radio's.
    fn next_whole(&mut self, now: std::time::Instant) {
        let Some(d) = self.listen_live().filter(|&d| self.telemetry.decks[d].playing) else {
            self.steady = None;
            return;
        };
        let n = self.decks[d].load_number;
        let since = match self.steady {
            Some((sd, sn, t)) if sd == d && sn == n => t,
            _ => {
                self.steady = Some((d, n, now));
                return;
            }
        };
        if cfg!(test) || now.duration_since(since) < STEADY || self.next_got == Some((d, n)) {
            return;
        }
        self.next_got = Some((d, n));
        let asked = self.listen.up_next.iter().find_map(|u| match u {
            crate::listen::Up::Hit(h, sv) => Some((h.clone(), *sv)),
            crate::listen::Up::Track(_) => None,
        });
        let lined = || {
            let sv = self.listen.online.line.as_ref()?.service;
            Some((self.listen_lined(0)?.clone(), sv))
        };
        let next = asked.or_else(lined).or_else(|| Some((self.listen.station.first()?.clone(), crate::hub::SUGGESTER)));
        if let Some((h, sv)) = next {
            crate::log::note(&format!("\"{}\" is got whole while the song before it plays", h.title));
            self.hub.prepare_next(&h, sv);
        }
    }

    /// The songs of the player's line in order, at most `most`: those asked for next, the opened list's, then
    /// the radio's.
    fn line_songs(&self, most: usize) -> Vec<(&sugar_net::Hit, crate::hub::Service)> {
        let asked = self.listen.up_next.iter().filter_map(|u| match u {
            crate::listen::Up::Hit(h, sv) => Some((h, *sv)),
            crate::listen::Up::Track(_) => None,
        });
        let sv = self.listen.online.line.as_ref().map(|l| l.service);
        let lined = (0..self.listen_lined_count(most)).filter_map(|m| Some((self.listen_lined(m)?, sv?)));
        let radio = self.listen.station.iter().map(|h| (h, crate::hub::SUGGESTER));
        asked.chain(lined).chain(radio).take(most).collect()
    }

    /// Tells the hub the player's line once it changes, for each song's match and link, and the first few's
    /// fronts, to be got in order before its turn.
    fn line_ready(&mut self) {
        let songs = self.line_songs(LINE_READY);
        let version = crate::ahead::version(songs.iter().map(|s| &s.0.id).collect::<Vec<_>>());
        if version == self.line_told {
            return;
        }
        let songs = songs.into_iter().map(|(h, sv)| (h.clone(), sv)).collect();
        self.line_told = version;
        self.hub.line_ahead(songs);
    }

    /// Puts the line's next song on the other deck while one plays, however the playing one was started: only a
    /// mix used to do it, so a song started by a tap ended in silence while the next one was still decoding.
    fn listen_ready_next(&mut self) {
        let Some(mut a) = self.auto else { return };
        if a.listed || a.fade.is_some() || self.listen.radio || !self.listen_drives() {
            return;
        }
        if self.listen_start.is_some() || self.listen.pressed.waiting() {
            return;
        }
        if self.listen.retry_at.is_some_and(|t| t > std::time::Instant::now()) {
            return;
        }
        let Some(d) = (0..2).find(|&d| self.telemetry.decks[d].playing) else { return };
        let o = 1 - d;
        let n = self.decks[o].load_number;
        let stale = self.decks[o].loaded.is_none() || self.listen.spent[o] == n || self.listen.failed[o] == n;
        if !stale || self.decks[o].loading || self.hub.fetching.iter().any(|f| f.1 == o) {
            return;
        }
        let Some(i) = self.auto_next(&mut a, o) else {
            self.auto = Some(a);
            return;
        };
        self.auto = Some(a);
        crate::log::note(&format!("the player readies \"{}\" on deck {o} for the mix", self.entries[i].title));
        self.load_deck(o, i);
    }

    /// Starts deck `d`'s song, or mixes into it from the one playing, Automix taking it on from there.
    fn listen_begin(&mut self, d: usize) {
        let next = self.listen_index(d).map_or(0, |i| self.listen_from(i as usize));
        let a = self.auto.get_or_insert_with(|| {
            let mut a = Auto::new(false);
            a.next = next;
            a
        });
        a.held = false;
        a.plain = self.view != View::Lib || !self.settings.on(crate::settings::Opt::ListenMix);
        a.player |= self.view == View::Lib;
        self.listen_newest = Some(d);
        // A song asked for is wanted now, however long Automix would take over a mix of its own choosing.
        if self.telemetry.decks[1 - d].playing {
            a.now = true;
            a.quick = true;
            crate::log::note(&format!("the player mixes into deck {d} now"));
        } else {
            crate::log::note(&format!("the player starts deck {d}"));
            self.send(Command::Play(d, true));
            self.telemetry.decks[d].playing = true;
            self.crossfade(if d == 0 { -1.0 } else { 1.0 });
        }
    }

    /// Starts what Listen asked for once it has loaded, and notes each song as it comes on.
    fn listen_step(&mut self) {
        if let Some((d, was, at)) = &self.listen_start {
            let d = *d;
            // A song still coming down keeps its place however long that takes; given up only once nothing comes.
            let coming = self.hub.fetching.iter().any(|f| f.1 == d) || self.decks[d].loading;
            if !coming && at.elapsed() > std::time::Duration::from_secs(90) {
                self.listen_start = None;
            } else if !self.decks[d].loading && self.decks[d].loaded.is_some() && self.decks[d].load_number != *was {
                self.listen_start = None;
                self.listen_begin(d);
            }
        }
        self.listen_kept();
        self.listen_pressed(std::time::Instant::now());
        self.listen_related();
        self.listen_alike();
        self.listen_radio();
        if self.listen.words_rest()
            && self.view == View::Lib
            && (self.listen_tab == LISTEN_SEARCH || self.film_finding())
        {
            self.listen_find();
        }
        if self.listen.sleep.is_some_and(|(at, _)| at <= crate::clock::now()) {
            self.listen.sleep = None;
            if self.listen_live().is_some_and(|d| self.telemetry.decks[d].playing) {
                self.listen_toggle();
            }
        }
        if let Some(d) = self.listen_live().filter(|&d| self.telemetry.decks[d].playing) {
            self.listen.spent[d] = self.decks[d].load_number;
        }
        self.listen_ready_next();
        if let Some(k) =
            self.listen_live().filter(|&d| self.telemetry.decks[d].playing).and_then(|d| self.loaded_key(d))
            && self.listen_played.last() != Some(&k)
        {
            self.listen_played.push(k);
            if self.listen_played.len() > 500 {
                self.listen_played.remove(0);
            }
        }
    }

    /// Play or pause the song Listen shows; with none loaded, the songs shown are played.
    fn listen_toggle(&mut self) {
        let Some(d) = self.listen_live() else {
            if let Some(&i) = self.shown.first() {
                self.listen_play(i as usize);
            }
            return;
        };
        // Paused mid-mix the mix is settled onto the song coming in and every deck stops: one left playing
        // or played again by the mix flipped the button on its own.
        let play = !(0..2).any(|x| self.telemetry.decks[x].playing);
        if !play {
            self.listen_settle();
        }
        if let Some(a) = &mut self.auto {
            a.held = !play;
        }
        for x in (0..2).filter(|&x| x == d || !play) {
            self.send(Command::Play(x, play));
            self.telemetry.decks[x].playing = play;
        }
        if play {
            self.crossfade(if d == 0 { -1.0 } else { 1.0 });
        }
    }

    /// Whether the listener paused the player: nothing may play a deck on its own until they press play.
    fn held(&self) -> bool {
        self.auto.is_some_and(|a| a.held)
    }

    /// The next song: mixed into now, briefly; Automix loads the one after.
    fn listen_next(&mut self) {
        self.listen_settle();
        // A song that comes round again still gives way when asked to.
        if self.listen.repeat == crate::listen::REPEAT_ONE
            && let Some(a) = self.auto.filter(|a| !a.listed)
            && let Some(i) = self.listen_at(a.next)
        {
            return self.listen_play(i);
        }
        let Some(live) = self.listen_live() else { return self.listen_toggle() };
        if let Some(l) = &self.decks[live].loaded {
            let (at, len) = (self.telemetry.decks[live].position, l.frames as f64);
            let (at, len) = (self.decks[live].seconds(at), self.decks[live].seconds(len));
            self.listen.taste.heard(&l.entry.artist, at, len);
            let heard = if len > 0.0 { (at / len) as f32 } else { 1.0 };
            crate::flow::sequence::feedback(&mut self.flow_seq, &entry_key(&l.entry), heard);
            crate::flow::history::feedback(&l.entry.artist, &l.entry.title, heard);
            if self.flow_station.feedback(&crate::related::song_key(&l.entry.title), heard) {
                crate::log::note(&format!("flow pick: learnt from \"{}\" heard {:.0}%", l.entry.title, heard * 100.0));
            }
        }
        let other = 1 - live;
        let a = self.auto.get_or_insert_with(|| Auto::new(false));
        a.held = false;
        self.listen.spent[live] = self.decks[live].load_number;
        // Only a song lined up and not yet heard is gone on to: the one just left, still on the other deck after
        // a mix, would loop back.
        let fresh = self.decks[other]
            .loaded
            .as_ref()
            .is_some_and(|l| self.telemetry.decks[other].position + 1.0 < l.frames as f64)
            && self.listen.spent[other] != self.decks[other].load_number;
        if !fresh || self.decks[other].loading {
            // Each press goes one song on, over one still coming: the newest load of a deck wins.
            let mut a = self.auto.take().unwrap_or_else(|| Auto::new(false));
            let was = self.decks[other].load_number;
            if !a.listed && self.view == View::Lib && self.listen.radio && self.listen.up_next.is_empty() {
                if self.listen.station.is_empty() {
                    crate::log::note("next pressed with nothing lined up yet: the related songs are still coming");
                } else {
                    // Presses close together are gathered: only the song they end on is fetched, once they stop.
                    let next = self.listen.station.remove(0);
                    self.listen.heard_one(crate::related::song_key(&next.title));
                    self.listen.pressed.press(next, other, was, std::time::Instant::now());
                }
            } else if let Some(i) = self.auto_next(&mut a, other) {
                // A list being played gathers presses the same way: only the song they end on is loaded.
                if let Some(e) = self.entries.get(i) {
                    let hit = sugar_net::Hit {
                        title: e.title.to_string(),
                        artist: e.artist.to_string(),
                        ..Default::default()
                    };
                    self.listen.pressed.press_entry(hit, i, other, was, std::time::Instant::now());
                }
            }
            self.auto = Some(a);
            return;
        }
        if self.telemetry.decks[live].playing {
            if let Some(a) = &mut self.auto {
                a.now = true;
                a.quick = true;
            }
        } else {
            self.listen_begin(other);
        }
    }

    /// The second of deck `d`'s song that is at the ear now. The engine tells where it has played to a buffer at
    /// a time, and the output holds that a while before it sounds: the place is carried on from when it was
    /// told, and set back by the output's delay, so what is shown in time with the song is.
    pub fn heard(&self, d: usize) -> f64 {
        /// The longest the place is carried on with nothing told: past it the engine has stopped telling.
        const CARRIED: f64 = 0.06;
        /// What is drawn now is on the screen a frame or two on: it is drawn for then.
        const SHOWN: f64 = 0.02;
        let (at, when) = self.told[d];
        let on = if self.telemetry.decks[d].playing { when.elapsed().as_secs_f64().min(CARRIED) + SHOWN } else { 0.0 };
        (self.decks[d].seconds(at) + on - djsugar_engine::output_delay()).max(0.0)
    }

    /// Puts deck `d` at `frames` of its song as the engine would tell of it, for pictures of what is drawn in
    /// time with a song where no engine runs.
    #[cfg(test)]
    pub fn put_at(&mut self, d: usize, frames: f64) {
        self.telemetry.decks[d].position = frames;
        self.told[d] = (frames, std::time::Instant::now());
    }

    /// Where the song on deck `d` is in the library.
    pub fn listen_index(&self, d: usize) -> Option<u32> {
        let of = &self.decks[d].loaded.as_ref()?.entry;
        self.entry_by_key(&key_of(of)).map(|i| i as u32)
    }

    /// The `n`th song of the list on screen as Listen plays it: in the list's order or its shuffled one, round
    /// again past the end unless songs are not to come round.
    fn listen_at(&self, n: usize) -> Option<usize> {
        let len = self.shown.len();
        let player = self.view == View::Lib;
        if len == 0 || (player && self.listen.repeat == crate::listen::REPEAT_OFF && n >= len) {
            return None;
        }
        let at = match self.listen.shuffle.filter(|_| player) {
            Some((base, stride)) => (base + n * stride) % len,
            None => n % len,
        };
        Some(self.shown[at] as usize)
    }

    /// Which song of the list comes after the library's song `index`, as [`Auto::next`] counts; shuffled, the
    /// order starts over from that song.
    fn listen_from(&mut self, index: usize) -> usize {
        self.listen.passed.clear();
        let pos = self.shown.iter().position(|&i| i as usize == index);
        match (&mut self.listen.shuffle, pos) {
            (Some(order), Some(pos)) => {
                order.0 = pos;
                1
            }
            (Some(_), None) => 0,
            (None, pos) => pos.map_or(0, |n| n + 1),
        }
    }

    /// The songs whose videos are kept: the one playing first, then the next and the one before.
    pub fn video_songs(&mut self) -> Vec<crate::video::Song> {
        let song = |e: &Entry, secs: u32| match &e.source {
            Source::File(p) => Some(crate::video::Song {
                key: p.to_string_lossy().into_owned(),
                id: crate::video::id_of(p),
                artist: e.artist.to_string(),
                title: e.title.to_string(),
                secs,
            }),
            Source::Sample(_) => None,
        };
        // A song tapped and still loading: its video is hunted from the tap, not once the song plays.
        let loading = self.listen_start.map(|s| s.0).filter(|&d| self.decks[d].loading);
        let tapped = loading.and_then(|d| self.decks[d].asked.as_ref()).and_then(|e| song(e, 0));
        // From a mix's start the song coming in is the one shown, so its video fades in over the whole mix.
        let mixing = self.auto.and_then(|a| a.fade).map(|(from, _, _)| 1 - from);
        let live = mixing.or_else(|| self.listen_live()).and_then(|d| self.decks[d].loaded.as_ref());
        let now = live.and_then(|l| song(&l.entry, (l.frames as u64 / u64::from(l.rate.max(1))) as u32));
        let Some(now) = now.or_else(|| tapped.clone()) else {
            return Vec::new();
        };
        let mut v = vec![now.clone()];
        match tapped.filter(|t| t.key != now.key) {
            Some(t) => v.push(t),
            None => {
                if let Some(e) = self.listen_upcoming(1).first().and_then(|&i| self.entries.get(i as usize)) {
                    v.extend(song(e, 0).filter(|s| s.key != now.key));
                }
            }
        }
        // The song playing, once another takes over, is the one before.
        if let Some(p) = self.video_prev_now.replace(now.clone())
            && p.key != now.key
        {
            self.video_before = Some(p);
        }
        if let Some(b) = self.video_before.clone().filter(|b| v.iter().all(|s| s.key != b.key)) {
            v.push(b);
        }
        v
    }

    /// The onsets of the song kept under `key`, from the bands of the deck it is on.
    pub fn video_onsets(&self, key: &str) -> Option<Vec<f32>> {
        self.decks.iter().find_map(|d| {
            let l = d.loaded.as_ref()?;
            let same = matches!(&l.entry.source, Source::File(p) if p.to_string_lossy() == key);
            let per = DETAIL_FRAMES as f64 / f64::from(l.rate.max(1));
            (same && !l.detail.is_empty()).then(|| crate::video::sync::onsets(&l.detail, per))
        })
    }

    /// Where the deck playing the song kept under `key` is.
    /// What the mix does to the sound now, for the videos to follow; `share` is how far the next video is in.
    fn video_hear(&self, share: Option<f32>) -> (crate::video::vj::Hear, bool) {
        let t = &self.telemetry;
        let live = self.listen_live().unwrap_or(0).min(DECKS - 1);
        let beat = self.decks[live].loaded.as_ref().and_then(|l| {
            let g = l.grid.filter(|g| g.bpm > 0.0)?;
            Some((t.decks[live].position - g.first_beat) / g.beat_frames(l.rate))
        });
        let playing = |d: &usize| t.decks[*d].playing;
        let m = &self.seen_mixer;
        let filter =
            (0..DECKS).filter(playing).map(|d| (m.decks[d].filter as f32 - 0.5).abs() * 2.0).fold(0.0, f32::max);
        let roll = (0..DECKS)
            .filter(playing)
            .find_map(|d| {
                let (a, b) = m.decks[d].looping?;
                let l = self.decks[d].loaded.as_ref()?;
                let beat = l.grid?.beat_frames(l.rate);
                let n = (b - a) / beat.max(1.0);
                (n < 1.0).then_some(n)
            })
            .unwrap_or(0.0);
        let mut h = crate::video::vj::Hear {
            share,
            beat,
            filter,
            roll,
            scratch: (0..DECKS).filter(playing).any(|d| t.decks[d].scratched),
            peak: t.main_peak[0].max(t.main_peak[1]),
            ..Default::default()
        };
        let mut hold = false;
        if let Some(run) = self.flow {
            let mv = crate::flow::moves(&run.plan, run.at);
            h.kind = Some(run.plan.kind);
            h.bars = run.plan.bars;
            h.filter = h.filter.max(mv.filter.abs());
            h.echo = mv.echo;
            h.roll = if mv.roll > 0.0 { mv.roll } else { h.roll };
            let fired = run.plan.trigger.is_some_and(|(bar, _)| run.at >= bar);
            h.brake = fired && matches!(run.plan.kind, crate::flow::Kind::Brake | crate::flow::Kind::Spinback);
            h.look = crate::flow::compose::heard(&run.plan, run.at);
            let stops = h.look.iter().flatten().any(|l| l.0 == crate::flow::fx::Family::Stop);
            // The last picture stops where its sound does: on a brake or tape stop, or rung out on an echo.
            hold = h.brake || stops || (run.plan.kind == crate::flow::Kind::EchoOut && mv.echo > 0.5);
        } else if let Some(run) = &self.flow_remix {
            // A remix moment or in-song layer move: the picture plays its layers' looks.
            h.look = crate::flow::compose::heard(&run.plan, run.at.max(0.0));
        }
        if let Some(run) = self.flow_perform {
            // A rewind's spinback stops the picture with the sound; a stem moment thins it as a filter would.
            h.brake |= run.spun.is_some();
            hold |= run.spun.is_some();
            if run.begun {
                h.filter = h.filter.max(0.6);
            }
        }
        (h, hold)
    }

    /// The look of the videos this frame, from the mix heard and the Video blend style.
    pub fn video_step_look(&mut self, share: Option<f32>, clips: [crate::video::vj::Clip; 2]) -> bool {
        let (h, hold) = self.video_hear(share);
        let style = crate::video::vj::Style::of(self.settings.get(crate::settings::Opt::VideoBlend));
        let key = |d: usize| self.decks[d].loaded.as_ref().map_or(String::new(), |l| l.entry.title.to_string());
        let seed = crate::flow::seed(&key(0), &key(1));
        let calm = self.settings.on(crate::settings::Opt::Calm);
        let at = crate::clock::elapsed(*VIDEO_EPOCH.get_or_init(crate::clock::now)).as_secs_f64();
        self.video_look = self.video_director.look(&h, style, calm, clips, seed, at).filter(|v| !v.plain());
        hold && style != crate::video::vj::Style::Off
    }

    pub fn video_clock(&self, key: &str) -> Option<crate::video::Clock> {
        (0..self.decks.len()).find_map(|d| {
            let l = self.decks[d].loaded.as_ref()?;
            let same = matches!(&l.entry.source, Source::File(p) if p.to_string_lossy() == key);
            let t = &self.telemetry.decks[d];
            same.then(|| (self.decks[d].seconds(t.position), t.playing, self.decks[d].seconds(l.frames as f64)))
        })
    }

    /// The songs lined up after the one playing, at most `limit` of them: the one waiting on the other deck, then
    /// Automix's list, or the list on screen from where Listen is in it.
    pub fn listen_upcoming(&self, limit: usize) -> Vec<u32> {
        let mut next = Vec::new();
        let Some(a) = self.auto else {
            return (0..limit.min(self.shown.len())).map_while(|n| self.listen_at(n)).map(|i| i as u32).collect();
        };
        if let Some(live) = self.listen_live()
            && self.telemetry.decks[live].playing
            && !self.telemetry.decks[1 - live].playing
            && !self.decks[1 - live].loading
            && let Some(i) = self.listen_index(1 - live)
        {
            next.push(i);
        }
        if a.listed {
            let held = |key: &str| self.mix_held.iter().flatten().any(|k| k == key);
            for (key, _) in self.queue.iter().filter(|t| !held(&t.0)).take(limit) {
                next.extend(self.entry_by_key(key).map(|i| i as u32));
            }
        } else if self.listen.repeat != crate::listen::REPEAT_ONE && !self.listen.radio {
            let more = limit.min(self.shown.len().saturating_sub(1));
            let (mut passed, mut taken) = (self.listen.passed.clone(), 0);
            for i in (0..more + passed.len()).map_while(|n| self.listen_at(a.next + n)).map(|i| i as u32) {
                if taken == more {
                    break;
                }
                match passed.iter().position(|&p| p == i) {
                    Some(k) => drop(passed.swap_remove(k)),
                    None => {
                        next.push(i);
                        taken += 1;
                    }
                }
            }
        }
        next
    }

    /// The rows of Next up that can be moved, in the order shown: the songs asked for next, the list's or
    /// Automix's after the one lined up, then the station's.
    pub fn listen_movable(&self) -> Vec<crate::listen::QueueRow> {
        use crate::listen::QueueRow;
        let mut rows: Vec<_> = (0..self.listen.up_next.len()).map(QueueRow::Up).collect();
        rows.extend(self.listen_upcoming(40).into_iter().skip(1).map(QueueRow::List));
        if self.listen.radio && self.listen.online.line.is_none() {
            let shown = self.listen.station.len().min(crate::listen::now::STATION_SHOWN);
            rows.extend((0..shown).map(QueueRow::Station));
        }
        rows
    }

    /// Takes the row of Next up touched as `what` off it, swiped `dx` along: it slides on out and the rows
    /// below close up after it.
    fn listen_queue_remove(&mut self, what: Target, dx: f32) {
        use crate::listen::QueueRow;
        let want = match what {
            Target::ListenQueued(n) => QueueRow::Up(usize::from(n)),
            Target::ListenSong(i) => QueueRow::List(i),
            Target::ListenStation(n) => QueueRow::Station(usize::from(n)),
            _ => return,
        };
        let Some(m) = self.listen_movable().iter().position(|r| *r == want) else { return };
        let name =
            |e: &Entry| (e.title.to_string(), if e.artist.is_empty() { &e.folder } else { &e.artist }.to_string());
        let names = match want {
            QueueRow::Up(k) => match self.listen.up_next.remove(k) {
                crate::listen::Up::Track(key) => self.entry_by_key(&key).map(|i| name(&self.entries[i])),
                crate::listen::Up::Hit(h, _) => Some((h.title, h.artist)),
            },
            QueueRow::List(i) => {
                let named = self.entries.get(i as usize).map(name);
                if self.auto.is_some_and(|a| a.listed) {
                    let key = self.entries.get(i as usize).map(entry_key);
                    if let Some(at) = self.queue.iter().position(|t| Some(&t.0) == key.as_ref()) {
                        self.queue.remove(at);
                        self.queue_saved();
                    }
                } else {
                    self.listen.passed.push(i);
                }
                named
            }
            QueueRow::Station(k) => {
                let h = self.listen.station.remove(k);
                Some((h.title, h.artist))
            }
        };
        self.listen.row_gone(m, dx, names);
    }

    /// Moves row `from` of Next up to `to`. With Automix's own list each kind keeps to its own; else the
    /// rows down to the further of the two become songs asked for next, in the order now shown, the list's
    /// passed over when it comes to them and the station's taken off it.
    fn listen_queue_move(&mut self, from: usize, to: usize) {
        use crate::listen::{QueueRow, Up};
        let rows = self.listen_movable();
        if from >= rows.len() || from == to {
            return;
        }
        let mut order = rows.clone();
        let row = order.remove(from);
        order.insert(to.min(order.len()), row);
        let up = |s: &Self, r: &QueueRow| match *r {
            QueueRow::Up(m) => s.listen.up_next.get(m).cloned(),
            QueueRow::List(i) => s.up_track(i),
            QueueRow::Station(m) => s.listen.station.get(m).map(|h| Up::Hit(h.clone(), crate::hub::SUGGESTER)),
        };
        if self.auto.is_some_and(|a| a.listed) {
            let ups: Vec<Up> =
                order.iter().filter(|r| matches!(r, QueueRow::Up(_))).filter_map(|r| up(self, r)).collect();
            self.listen.up_next = ups;
            // Automix's list: its songs in their new order, in the places they had.
            let key = |i: u32| self.entries.get(i as usize).map(entry_key);
            let keys: Vec<String> =
                order.iter().filter_map(|r| if let QueueRow::List(i) = *r { key(i) } else { None }).collect();
            let places: Vec<usize> =
                self.queue.iter().enumerate().filter(|(_, t)| keys.contains(&t.0)).map(|(n, _)| n).collect();
            if places.len() == keys.len() {
                let mut moved: Vec<_> =
                    keys.iter().filter_map(|k| self.queue.iter().find(|t| t.0 == *k).cloned()).collect();
                for (n, t) in places.into_iter().zip(moved.drain(..)) {
                    self.queue[n] = t;
                }
                self.queue_saved();
            }
            return;
        }
        let k = from.max(to) + 1;
        let mut ups: Vec<Up> = Vec::new();
        let mut gone = Vec::new();
        for r in &order[..k] {
            ups.extend(up(self, r));
            match *r {
                QueueRow::List(i) => self.listen.passed.push(i),
                QueueRow::Station(m) => gone.push(m),
                QueueRow::Up(_) => {}
            }
        }
        ups.extend(order[k..].iter().filter(|r| matches!(r, QueueRow::Up(_))).filter_map(|r| up(self, r)));
        gone.sort_unstable();
        for m in gone.into_iter().rev() {
            self.listen.station.remove(m);
        }
        self.listen.up_next = ups;
    }

    /// Songs in a shuffled order from the one playing, or back in the list's own.
    fn listen_shuffle(&mut self) {
        let pos =
            self.listen_live().and_then(|d| self.listen_index(d)).and_then(|i| self.shown.iter().position(|&s| s == i));
        let next = if self.listen.shuffle.take().is_none() {
            self.listen.shuffle = Some((pos.unwrap_or(0), crate::listen::Player::stride(self.shown.len())));
            1
        } else {
            pos.map_or(0, |n| n + 1)
        };
        if let Some(a) = &mut self.auto
            && !a.listed
        {
            a.next = next;
        }
    }

    /// Turns the visualizer on, with the line sung over it (`0`), bare (`1`) or the song's music video in its
    /// place (`2`), and folds the choice away.
    fn listen_vis_mode(&mut self, n: u8) {
        self.listen_vis = true;
        self.listen_vis_bare = n == 1;
        self.listen.vis_pick = None;
        self.listen_video(n == 2);
        self.settings.set(crate::settings::Opt::ListenVis, n + 1);
    }

    /// Over the full-screen video: no words (`0`), the lines being sung at its foot (`1`) or the words in full
    /// (`2`); a way chosen is the one the mic's tap brings back. Folds the choice away.
    fn listen_words_mode(&mut self, n: u8) {
        self.listen_words = n == 2;
        self.film_lines = n == 1;
        if n != 0 {
            self.film_pick = n;
        }
        self.listen.words_pick = None;
    }

    /// Starts or stops the music videos: fetching, matching and decoding them, and deleting them all when done.
    fn listen_video(&mut self, on: bool) {
        if on == self.listen_video {
            return;
        }
        self.listen_video = on;
        self.hub.videos_shown(on);
        crate::log::note(if on { "music videos turned on" } else { "music videos turned off" });
        if on {
            #[cfg(target_os = "android")]
            crate::android::permit_videos();
            self.videos = Some(crate::video::Videos::new(crate::video::dir(), self.hub.video_fetcher()));
        } else if let Some(mut v) = self.videos.take() {
            v.clear();
        }
    }

    /// Does line `n` of the menu held open over a song.
    fn listen_menu(&mut self, n: usize) {
        use crate::listen::{MenuLine, Up};
        let Some(m) = self.listen.menu else { return };
        let Some(&(line, ..)) = crate::listen::menu_lines(self, &m).get(n) else { return };
        let up = || match m.what {
            Target::ListenSong(i) | Target::ListenPick(i) => self.up_track(i),
            Target::ListenOnline(shelf, n) => {
                let n = usize::from(n);
                self.listen.online.songs(shelf).get(n).cloned().map(|h| Up::Hit(h, self.listen.online.from(shelf, n)))
            }
            Target::ListenNet(n) => self.net_songs.get(usize::from(n)).and_then(net_hit).map(|(h, sv)| Up::Hit(h, sv)),
            _ => None,
        };
        let song = self.song_key_of(m.what);
        let now = crate::clock::now();
        match line {
            MenuLine::Lists => {
                self.listen.menu = Some(crate::listen::SongMenu { lists: true, ..m });
                self.listen.menu_was = self.listen.menu;
                return;
            }
            MenuLine::Play => match m.what {
                Target::ListenSong(i) | Target::ListenPick(i) => self.listen_play(i as usize),
                Target::ListenOnline(shelf, n) => self.listen_online(shelf, usize::from(n)),
                Target::ListenNet(n) => self.listen_net(usize::from(n)),
                _ => {}
            },
            MenuLine::PlayNext => {
                if let Some(up) = up() {
                    if self.listen_live().is_some_and(|d| self.telemetry.decks[d].playing) {
                        self.listen.up_next.insert(0, up);
                        self.toast = Some(("Plays next".into(), now));
                    } else {
                        self.listen_up(up, None);
                    }
                }
            }
            MenuLine::Queue => self.listen_enqueue(m.what),
            MenuLine::Fix(n) => {
                if let Target::ListenSong(i) | Target::ListenPick(i) = m.what {
                    self.fix_song(i as usize, n);
                }
            }
            MenuLine::Like => {
                if let Some(key) = song {
                    self.keep_net_song(&key.0, m.what);
                    let liked = self.toggle_song(crate::listen::LIKED, key);
                    self.toast = Some((if liked { "Added to Liked" } else { "Removed from Liked" }.into(), now));
                }
            }
            MenuLine::List(at) | MenuLine::Unlist(at) => {
                if let Some(key) = song
                    && let Some(name) = self.playlists.get(at).map(|l| l.0.clone())
                {
                    self.keep_net_song(&key.0, m.what);
                    let on = self.toggle_song(&name, key);
                    let said = if on { format!("Added to {name}") } else { format!("Removed from {name}") };
                    self.toast = Some((said, now));
                }
            }
            MenuLine::NewList => {
                if let Some((key, _)) = song {
                    self.keep_net_song(&key, m.what);
                    // Made with the song on it, then named in the player's window for it.
                    let name = format!("Playlist {}", self.playlists.len() + 1);
                    self.playlists.push((name, vec![key]));
                    crate::store::save_playlists(&self.playlists);
                    self.listen.menu = None;
                    self.list_op(self.playlists.len() - 1, ListOp::Rename);
                    // A new one is named from nothing; left empty it keeps the name it was given.
                    self.name_buf.clear();
                    self.caret = crate::edit::Caret::default();
                    return;
                }
            }
        }
        self.listen.menu = None;
    }

    /// A song from the net came as the file `key`: lists that kept it by its ID keep it by the file now, so it
    /// shows on them as the library's songs do.
    fn net_songs_had(&mut self, key: &str) {
        let Some(id) = std::path::Path::new(key).file_stem().map(|s| s.to_string_lossy().into_owned()) else { return };
        let mut changed = false;
        for l in &mut self.playlists {
            for k in l.1.iter_mut().filter(|k| k.starts_with("net:") && kept_as(k, &id)) {
                key.clone_into(k);
                changed = true;
            }
        }
        if changed {
            crate::store::save_playlists(&self.playlists);
            let q = std::mem::take(&mut self.query);
            self.search(q);
        }
    }

    /// The key the song `what` stands for is kept on lists by, and for an online song its own ID: a song of the
    /// library by its file, an online one by its service and ID until its file is had.
    pub fn song_key_of(&self, what: Target) -> Option<SongKey> {
        match what {
            Target::ListenSong(i) | Target::ListenPick(i) => self.entries.get(i as usize).map(|e| (entry_key(e), None)),
            Target::ListenOnline(shelf, n) => {
                let n = usize::from(n);
                let h = self.listen.online.songs(shelf).get(n)?;
                Some((net_key(self.listen.online.from(shelf, n), &h.id), Some(h.id.clone())))
            }
            Target::ListenNet(n) => {
                let net = self.net_songs.get(usize::from(n))?;
                let id = net.0.strip_prefix("net:").and_then(|r| r.split_once(':')).map(|r| r.1.to_owned());
                Some((net.0.clone(), id))
            }
            _ => None,
        }
    }

    /// Puts a song on the list `name` or takes it off, an online song's file there standing for it: whether it
    /// is on it now.
    fn toggle_song(&mut self, name: &str, key: SongKey) -> bool {
        let had = self.playlists.iter().find(|l| l.0 == name).and_then(|l| {
            let id = key.1.as_deref()?;
            l.1.iter().find(|k| **k != key.0 && kept_as(k, id)).cloned()
        });
        self.toggle_in_list(name, had.unwrap_or(key.0))
    }

    /// Puts `key` on the list `name`, made if it is not there, or takes it off: whether it is on it now.
    fn toggle_in_list(&mut self, name: &str, key: String) -> bool {
        let at = self.playlists.iter().position(|l| l.0 == name).unwrap_or_else(|| {
            self.playlists.push((name.into(), Vec::new()));
            self.playlists.len() - 1
        });
        let list = &mut self.playlists[at].1;
        let on = match list.iter().position(|k| *k == key) {
            Some(n) => {
                list.remove(n);
                false
            }
            None => {
                list.push(key);
                true
            }
        };
        crate::store::save_playlists(&self.playlists);
        // The list shown may be the one changed: it shows the change at once.
        let q = std::mem::take(&mut self.query);
        self.search(q);
        on
    }

    /// Whether the song playing has its heart: it is on the list of liked songs.
    pub fn listen_liked(&self) -> bool {
        let Some(key) = self.listen_live().and_then(|d| self.playing_key(d)) else { return false };
        self.playlists.iter().any(|l| l.0 == crate::listen::LIKED && on_list(&l.1, &key))
    }

    /// The song on deck `d` as lists keep it: its file, and the ID a song from the net is named by.
    fn playing_key(&self, d: usize) -> Option<SongKey> {
        let key = self.loaded_key(d)?;
        let id = self.streamed.iter().any(|t| t.0 == key).then(|| std::path::Path::new(&key).file_stem()).flatten();
        let id = id.map(|s| s.to_string_lossy().into_owned());
        Some((key, id))
    }

    /// Gives the song playing its heart, or takes it back.
    fn listen_like(&mut self) {
        let Some(key) = self.listen_live().and_then(|d| self.playing_key(d)) else { return };
        self.toggle_song(crate::listen::LIKED, key);
        if self.listen_liked()
            && let Some(l) = self.listen_live().and_then(|d| self.decks[d].loaded.as_ref())
        {
            let (song, artist) = (crate::related::song_key(&l.entry.title), crate::related::sound(&l.entry.artist));
            crate::flow::taste::with(true, |t| t.song(&song, &artist, 1.0, crate::flow::taste::now()));
        }
        // A heart given while Flow mixes counts for the mix too.
        if self.flow.is_some() && self.listen_liked() {
            crate::flow::outcome(crate::flow::Outcome::Like);
            crate::flow::audience::answered(1.0);
        }
    }

    /// The timer that stops the music: each press a longer one, then none.
    fn listen_sleep(&mut self) {
        let n = self.listen.sleep.map_or(0, |(_, n)| n + 1);
        let now = crate::clock::now();
        self.listen.sleep = crate::listen::SLEEP.get(n).map(|&m| (now + std::time::Duration::from_secs(m * 60), n));
        let said = match self.listen.sleep {
            Some((_, n)) => format!("The music stops in {} minutes", crate::listen::SLEEP[n]),
            None => "The music plays on".into(),
        };
        self.toast = Some((said, now));
    }

    /// The deck a track picked without naming one loads on: the deck in focus, or the other one while it plays.
    fn free_deck(&self) -> usize {
        if self.telemetry.decks[self.focus].playing { 1 - self.focus.min(1) } else { self.focus }
    }

    /// Asks the library and every service for the words of the top bar's search.
    fn find_ask(&mut self) {
        let search = self.hub.searcher();
        self.find.online.find(&self.query, search);
        self.find.online.albums();
    }

    /// Gets the search box's song `n` for `deck`, or for one of the lists.
    fn find_get(&mut self, n: usize, deck: usize) {
        if let Some((hit, from)) = self.find.song(n) {
            self.hub.fetch_hit(&hit, from, deck);
        }
    }

    /// What a line of the search box does when picked: a track or song loads on `deck`, an artist or album
    /// opens in the box.
    fn find_play(&mut self, item: crate::find::Item, deck: usize) {
        use crate::find::Item;
        let from = self.find.scroll.at;
        match item {
            Item::Track(i) => self.load_deck(deck, i as usize),
            Item::Song(n) => self.find_get(n, deck),
            Item::Artist(n) => {
                if let Some(who) = self.find.online.artists(crate::listen::browse::FOUND).get(n).cloned() {
                    self.find.online.open(who, from);
                    self.find.opened();
                }
            }
            Item::Album(n) if self.find.online.page().is_some() => {
                self.find.online.open_album(n, from);
                self.find.opened();
            }
            Item::Album(n) => {
                self.find.online.open_record(crate::listen::browse::FOUND, n, from);
                self.find.opened();
            }
            Item::Head(_) => {}
        }
    }

    /// Whether the song playing has the screen: its page open over the pages upright, or widened over them on
    /// its side. Back and a pull down give it back alike.
    fn song_page(&mut self) -> &mut bool {
        if self.listen.side() { &mut self.listen_full } else { &mut self.listen.open }
    }

    /// Goes back from the artist's or album's page shown, to where the one under it was left.
    fn listen_back(&mut self) {
        let at = self.listen.online.back().unwrap_or_default();
        self.listen.scroll[crate::listen::SCROLL_ARTIST] = Default::default();
        self.listen.scroll[crate::listen::SCROLL_ARTIST].at = at;
    }

    /// Asks everywhere for the words in the player's search.
    fn listen_find(&mut self) {
        let search = self.hub.searcher();
        self.listen.online.find(&self.listen.words, search);
    }

    /// Which of the player's lists is the one in sight.
    /// The player shows its History page.
    pub fn history_page(&self) -> bool {
        self.view == View::Lib && self.listen_tab == LISTEN_LISTS && self.listen_list && self.shelf == Shelf::History
    }

    /// The player's page shown, whose list looks again when pulled down past its top: every page and every
    /// list opened in one, though not under the song's page or what plays next.
    fn listen_pullable(&self) -> Option<usize> {
        (self.view == View::Lib && !self.listen.open && !self.listen.queue).then(|| self.shown_list())
    }

    /// Looks again for what the page with list `page` shows. What is shown stays until the answer replaces it.
    pub(crate) fn listen_refresh(&mut self, page: usize) {
        use crate::listen::{SCROLL_ARTIST, SCROLL_HISTORY, SCROLL_HOME, SCROLL_LIBRARY, SCROLL_LISTS, SCROLL_SEARCH};
        let name = match page {
            SCROLL_HOME => {
                self.plays.reload();
                self.history_from_plays();
                self.listen.look_again();
                "Home"
            }
            SCROLL_HISTORY => {
                self.plays.reload();
                self.history_from_plays();
                let q = std::mem::take(&mut self.query);
                self.search(q);
                "History"
            }
            SCROLL_SEARCH => {
                let search = self.hub.searcher();
                self.listen.online.find_again(search);
                "Search"
            }
            SCROLL_ARTIST => {
                let list = self.listen.online.page().and_then(|p| Some((p.service?, p.list.clone())));
                match list {
                    Some((sv, list)) => {
                        let ask = self.hub.list_asker(sv, &list);
                        self.listen.online.page_again(ask);
                    }
                    None => self.listen.online.page_again(|_| None),
                }
                "opened list"
            }
            // The library and the lists in it are the phone's songs: they are looked for again on the phone.
            SCROLL_LIBRARY | SCROLL_LISTS => {
                if !self.scan() {
                    crate::log::note("the player cannot look again for the phone's songs: no music folders");
                }
                self.plays.reload();
                let q = std::mem::take(&mut self.query);
                self.search(q);
                if page == SCROLL_LISTS { "Lists" } else { "Library" }
            }
            _ => return,
        };
        crate::log::note(&format!("the player's {name} page looks again"));
        self.refreshed = Some(std::time::Instant::now());
        self.listen.looked = self.refreshed;
    }

    fn listen_list(&self) -> usize {
        if self.listen.online.alike.open {
            return crate::listen::SCROLL_ALIKE;
        }
        match (self.listen.queue, self.listen.online.page().is_some(), self.listen_tab) {
            (true, ..) => crate::listen::SCROLL_QUEUE,
            (_, true, _) => crate::listen::SCROLL_ARTIST,
            (.., LISTEN_SEARCH) => crate::listen::SCROLL_SEARCH,
            (.., LISTEN_LISTS) if self.history_page() => crate::listen::SCROLL_HISTORY,
            // A list open there is the library's page, which moves on its own.
            (.., LISTEN_LISTS) if self.listen_list => crate::listen::SCROLL_HOME,
            (.., LISTEN_LISTS) => crate::listen::SCROLL_LISTS,
            _ => crate::listen::SCROLL_HOME,
        }
    }

    /// A turn of the wheel over one of the player's own lists; false when it was over neither.
    fn listen_wheel(&mut self, x: f32, y: f32, by: f32) -> bool {
        let n = self.listen_list();
        let over = self.listen.areas[n].hit(x, y) && (n != 0 || self.listen_tab == LISTEN_HOME);
        if over {
            self.listen.scroll[n].nudge(by);
        }
        over
    }

    /// The song before, or this one again from its start if it has played a while, unless `always`.
    fn listen_prev(&mut self, always: bool) {
        let Some(d) = self.listen_live() else { return };
        let here = self.decks[d].seconds(self.telemetry.decks[d].position);
        let now = self.loaded_key(d);
        if self.listen_played.last() == now.as_ref() && (here < 3.0 || always) {
            self.listen_played.pop();
            while let Some(k) = self.listen_played.pop() {
                if let Some(i) = self.entries.iter().position(|e| key_of(e) == k) {
                    return self.listen_play(i);
                }
            }
        }
        self.send(Command::Seek(d, 0.0));
        self.telemetry.decks[d].position = 0.0;
        // Played again from its start: the room wanted it.
        crate::flow::audience::answered(0.8);
    }
}

/// The small windows' doings (see [`crate::float`]): the mic, its effects and ducking, and the pad studio.
impl State {
    /// One of the engine's controls; 0 without an engine.
    pub(crate) fn ctl(&self, group: &str, item: &str) -> f64 {
        self.control.as_ref().map_or(0.0, |c| c.value(group, item))
    }

    pub(crate) fn ctl_set(&mut self, group: &str, item: &str, v: f64) {
        self.quiet = None;
        if !self.fresh || self.hidden {
            self.rest(false);
        }
        if let Some(c) = &self.control {
            c.put(group, item, v);
        }
    }

    /// Something worth keeping changed; it is written a moment later.
    fn float_changed(&mut self) {
        self.float_dirty = Some(std::time::Instant::now());
    }

    /// The window holding `t` opens, if it opens one.
    /// A second finger came down: on the song's page the two of them are a spread or a pinch of the music
    /// video, and whatever the first finger had begun is called off. Says whether the gesture began.
    fn listen_pinch_starts(&mut self) -> bool {
        let page = self.listen.open || self.listen.film_spot.is_some();
        if self.view != View::Lib || !page || self.drags.len() != 2 || self.listen.pinch.is_some() {
            return false;
        }
        let (a, b) = (&self.drags[0], &self.drags[1]);
        let video = self.listen.film_spot.is_some();
        self.listen.pinch =
            Some(crate::listen::pinch::Pinch::new((a.id, a.last), (b.id, b.last), self.listen.film_whole, video));
        for d in &mut self.drags {
            d.moved = true;
            d.target = None;
        }
        // The cover's slide, the page's pull and a row's swipe all go back as if never begun.
        self.listen.across = None;
        self.listen.pull = 0.0;
        self.listen.film_pull = 0.0;
        self.listen.queue_pull = 0.0;
        self.listen.row_swipe = None;
        self.listen.held = None;
        self.list_held = None;
        true
    }

    /// Ctrl and the wheel, or a trackpad's pinch, over the music video: zoomed in (`by` above nought) it takes the
    /// whole screen, zoomed out it gives it back, as two fingers spread or pinched do. Says whether it was over it.
    fn listen_zoom(&mut self, x: f32, y: f32, by: f32) -> bool {
        let over = self.listen.film_whole || self.listen.film_spot.is_some_and(|r| r.hit(x, y));
        if self.view != View::Lib || !over || by == 0.0 {
            return false;
        }
        let whole = by > 0.0;
        if whole != self.listen_film {
            self.listen_film = whole;
            self.listen.film_woke = Some(std::time::Instant::now());
            crate::log::note(if whole {
                "full screen of the music video entered by zooming in"
            } else {
                "full screen of the music video left by zooming out"
            });
        }
        true
    }

    /// One of the two fingers lifted: the video settles at the end the gesture chose.
    fn listen_pinch_ends(&mut self) {
        let Some(g) = self.listen.pinch.take() else { return };
        let whole = g.settle();
        if !g.video {
            // Spread with the videos off, they are turned on and the song's asked for: videos came only by the
            // visualizer's third choice, so a session that never picked it asked for none.
            let spread = whole && !g.from_whole;
            let then = if spread && !self.listen_video {
                self.listen_vis_mode(2);
                "the music video is turned on and asked for"
            } else if spread {
                "its music video is still coming"
            } else {
                "nothing done"
            };
            if whole != g.from_whole {
                crate::log::note(&format!(
                    "two fingers {} on the player by {:.0} %, but no music video shows: {then}",
                    if whole { "spread" } else { "pinched" },
                    (g.ratio() - 1.0).abs() * 100.0
                ));
            }
            return;
        }
        self.listen_film = whole;
        if whole != g.from_whole {
            self.listen.film_woke = Some(std::time::Instant::now());
            crate::log::note(&format!(
                "full screen of the music video {} by two fingers, {:.0} % of their starting distance",
                if whole { "entered" } else { "left" },
                g.ratio() * 100.0
            ));
        }
    }

    fn hold_opens(t: Target) -> Option<crate::float::Win> {
        use crate::float::Win;
        match t {
            Target::Mode(_, Mode::Fx) | Target::ToggleFx | Target::View(View::Fx) => Some(Win::Xy),
            Target::Mode(_, Mode::Samples) | Target::ToggleSamplers => Some(Win::Pads),
            Target::Mic => Some(Win::Mic),
            _ => None,
        }
    }

    /// Whether a touch on `t` waits for the finger to lift, as holding it opens a window instead.
    fn waits_for_lift(t: Target) -> bool {
        Self::hold_opens(t).is_some()
    }

    fn float_tick(&mut self) {
        if !self.fx_more_sent && self.control.is_some() {
            self.fx_more_sent = true;
            self.send_fx_more();
        }
        if !self.studio_ready && self.control.is_some() {
            self.studio_ready = true;
            self.studio_load();
        } else if self.studio_ready
            && self.studio_put_at < djsugar_engine::pad_seq::PADS
            && self.studio_sample_ready(self.studio_put_at)
        {
            self.studio_put(self.studio_put_at);
            self.studio_put_at += 1;
        }
        if self.float_dirty.is_some_and(|t| t.elapsed().as_secs_f32() > 1.0) {
            self.float_dirty = None;
            self.studio_save();
        }
    }

    /// What the studio and the mic window kept, or the studio's starting kit.
    fn studio_load(&mut self) {
        let kit =
            crate::float::KIT.map(|name| SAMPLES.iter().position(|s| s.rsplit('/').next() == Some(name)).unwrap_or(0));
        self.studio.sounds = kit;
        let kept = crate::store::load_float(SAMPLES, &self.sounds);
        let (sounds, values) = kept.unwrap_or_default();
        for (pad, i) in sounds.into_iter().enumerate().take(djsugar_engine::pad_seq::PADS) {
            self.studio.sounds[pad] = i;
        }
        for (group, item, v) in values {
            if group == "[Master]" && item == "duckStrength" {
                self.mic_depth = Some(v as f32);
            }
            self.ctl_set(&group, &item, v);
        }
        if self.mic_depth.is_some() {
            self.send_phones();
        }
        // The pads are given their sounds one a tick from here (`float_tick`), off the first frame.
        self.studio_put_at = 0;
    }

    fn studio_save(&self) {
        use djsugar_engine::pad_seq::{GROUP, PADS};
        let mic = djsugar_engine::effect_unit_group(djsugar_engine::MIC_FX_UNIT);
        let mut keep: Vec<(String, String)> = vec![
            ("[Microphone]".into(), "volume".into()),
            ("[Microphone]".into(), "pregain".into()),
            ("[Master]".into(), "duck_threshold".into()),
            ("[Master]".into(), "duck_hold".into()),
            ("[Master]".into(), "duck_release".into()),
            (mic.clone(), "mix".into()),
            (GROUP.into(), "bpm".into()),
            (GROUP.into(), "swing".into()),
        ];
        if self.mic_depth.is_some() {
            keep.push(("[Master]".into(), "duckStrength".into()));
        }
        for slot in 0..3 {
            let g = djsugar_engine::effect_group(djsugar_engine::MIC_FX_UNIT, slot);
            for item in ["loaded_effect", "enabled", "meta", "parameter1", "parameter2", "parameter3", "parameter4"] {
                keep.push((g.clone(), item.into()));
            }
        }
        for k in 1..=PADS {
            keep.push((GROUP.into(), format!("pad{k}_steps")));
            keep.push((GROUP.into(), format!("pad{k}_mute")));
            let g = djsugar_engine::sampler::sampler_group(djsugar_engine::pad_seq::FIRST_SLOT + k - 1);
            keep.push((g, "volume".into()));
        }
        let values: Vec<(String, String, f64)> = keep
            .into_iter()
            .map(|(g, i)| {
                let v = self.ctl(&g, &i);
                (g, i, v)
            })
            .collect();
        crate::store::save_float(&self.studio.sounds, SAMPLES, &self.sounds, &values);
    }

    /// Puts studio pad `pad`'s sound on its sampler slot, ready for its steps.
    /// Whether pad `pad`'s built-in sound is out on disk; if not, it is written out off the screen's thread, as
    /// read from the app's package it held a start-up frame for tens of ms.
    fn studio_sample_ready(&self, pad: usize) -> bool {
        use std::sync::atomic::{AtomicBool, Ordering};
        static WRITING: AtomicBool = AtomicBool::new(false);
        static FAILED: AtomicBool = AtomicBool::new(false);
        let Some(name) = SAMPLES.get(self.studio.sounds[pad]).copied() else { return true };
        let path = std::env::temp_dir().join("djsugar-samples").join(name);
        if cfg!(test) || FAILED.load(Ordering::Acquire) || path.is_file() {
            return true;
        }
        if !WRITING.swap(true, Ordering::AcqRel) {
            let read = self.read;
            std::thread::spawn(move || {
                let part = path.with_extension("part");
                let wrote = path.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok())
                    && read(name).is_some_and(|b| std::fs::write(&part, b).is_ok())
                    && std::fs::rename(&part, &path).is_ok();
                // Not to be had off the thread: the pads' sounds are put as before.
                if !wrote {
                    FAILED.store(true, Ordering::Release);
                }
                WRITING.store(false, Ordering::Release);
            });
        }
        false
    }

    fn studio_put(&mut self, pad: usize) {
        let slot = djsugar_engine::pad_seq::FIRST_SLOT + pad;
        let i = self.studio.sounds[pad];
        let (name, path) = match i.checked_sub(SAMPLES.len()) {
            Some(n) => match self.sounds.get(n) {
                Some((name, path)) => (name.clone(), path.clone()),
                None => return,
            },
            None => {
                let Some(name) = SAMPLES.get(i) else { return };
                let Some(path) = self.on_disk(&Source::Sample(name)) else { return };
                (name.to_string(), path)
            }
        };
        if let Some(c) = &mut self.control {
            c.hold_sample(slot, &name, path);
        }
    }

    /// Gives the selected studio pad sound `i`, and plays it.
    fn studio_give(&mut self, i: usize) {
        let pad = self.studio.selected;
        self.studio.sounds[pad] = i;
        self.studio_put(pad);
        self.float_changed();
    }

    /// Starts recording a voice onto the selected pad, or ends it and puts the take on the pad.
    fn studio_voice(&mut self) {
        let Some(take) = self.studio_take.take() else {
            #[cfg(target_os = "android")]
            if !crate::android::mic() {
                self.status = Some("Allow the microphone, then record again".into());
                return;
            }
            match djsugar_engine::capture::Capture::start() {
                Ok(take) => {
                    self.studio_take = Some(take);
                    self.studio.voice = Some(self.studio.selected);
                }
                Err(why) => self.status = Some(why),
            }
            return;
        };
        let pad = self.studio.voice.take().unwrap_or(self.studio.selected);
        let rate = take.rate;
        let mut heard = take.stop();
        crate::sounds::tighten(&mut heard, rate);
        if heard.is_empty() {
            self.status = Some("Nothing was heard".into());
            return;
        }
        let Some(dir) = crate::store::dir().map(|d| d.join("samples")) else { return };
        let _ = std::fs::create_dir_all(&dir);
        let path = crate::sounds::free(&dir, &format!("pad {}", pad + 1));
        if let Err(e) = std::fs::write(&path, crate::sounds::wav(1, rate, &heard)) {
            self.status = Some(format!("Could not keep the recording: {e}"));
            return;
        }
        self.find_sounds();
        if let Some(n) = self.sounds.iter().position(|s| s.1 == path) {
            self.studio.selected = pad;
            self.studio_give(SAMPLES.len() + n);
            self.ctl_set(djsugar_engine::pad_seq::GROUP, &format!("pad{}_tap", pad + 1), 1.0);
            self.ctl_set(djsugar_engine::pad_seq::GROUP, &format!("pad{}_tap", pad + 1), 0.0);
        }
    }

    /// A press on one of the windows' own controls; false for any other.
    fn float_press(&mut self, t: Target) -> bool {
        use crate::float;
        use djsugar_engine::pad_seq::GROUP as SEQ;
        let mic_fx = |slot: u8| djsugar_engine::effect_group(djsugar_engine::MIC_FX_UNIT, usize::from(slot));
        match t {
            Target::Win(w) | Target::WinMove(w) | Target::WinSize(w) => self.wins.raise(w),
            Target::WinClose(w) => self.wins.close(w),
            Target::Mic => {
                let on = self.ctl("[Microphone]", "talkover") < 0.5;
                #[cfg(target_os = "android")]
                if on && !crate::android::mic() {
                    self.status = Some("Allow the microphone, then turn it on again".into());
                    return true;
                }
                self.ctl_set("[Microphone]", "talkover", f64::from(u8::from(on)));
                if on && self.ctl("[Microphone]", "input_configured") < 0.5 {
                    self.status = Some("No microphone is set up: pick one under Settings, Sound".into());
                }
            }
            Target::MicDuck(m) => {
                self.settings.set(crate::settings::Opt::Ducking, m.min(2));
                self.send_phones();
            }
            Target::MicFx(slot) => {
                let g = mic_fx(slot);
                let on = self.ctl(&g, "enabled") < 0.5;
                self.ctl_set(&g, "enabled", f64::from(u8::from(on)));
                self.float_changed();
            }
            Target::MicFxKind(slot, by) => {
                let g = mic_fx(slot);
                let now = self.ctl(&g, "loaded_effect").round() as u8;
                self.ctl_set(&g, "loaded_effect", f64::from(float::next_voice_fx(now, by)));
                self.float_changed();
            }
            Target::TuneKey(by) | Target::TuneScale(by) => {
                let (item, n) = if matches!(t, Target::TuneKey(_)) {
                    ("parameter2", float::TUNE_KEYS)
                } else {
                    ("parameter3", float::TUNE_SCALES)
                };
                let last = (n - 1) as f64;
                for slot in 0..3 {
                    let g = mic_fx(slot);
                    if self.ctl(&g, "loaded_effect").round() as u8 == 32 {
                        let at = (self.ctl(&g, item) * last).round() + f64::from(by);
                        self.ctl_set(&g, item, at.rem_euclid(n as f64) / last);
                    }
                }
                self.float_changed();
            }
            Target::StudioPad(k) => {
                let k = usize::from(k);
                self.studio.selected = k;
                self.ctl_set(SEQ, &format!("pad{}_tap", k + 1), 1.0);
                self.ctl_set(SEQ, &format!("pad{}_tap", k + 1), 0.0);
                if self.ctl(SEQ, "record") > 0.5 {
                    self.float_changed();
                }
            }
            Target::StudioStep(i) => {
                let item = format!("pad{}_steps", self.studio.selected + 1);
                let steps = self.ctl(SEQ, &item) as u32 ^ 1 << i;
                self.ctl_set(SEQ, &item, f64::from(steps & 0xffff));
                self.float_changed();
            }
            Target::StudioTab => self.studio.steps = !self.studio.steps,
            Target::StudioPlay => {
                let on = self.ctl(SEQ, "play") < 0.5;
                self.ctl_set(SEQ, "play", f64::from(u8::from(on)));
            }
            Target::StudioRec => {
                let on = self.ctl(SEQ, "record") < 0.5;
                self.ctl_set(SEQ, "record", f64::from(u8::from(on)));
                // Recording starts the count, so there is something to record into.
                if on && self.ctl(SEQ, "play") < 0.5 {
                    self.ctl_set(SEQ, "play", 1.0);
                }
            }
            Target::StudioClear => {
                self.ctl_set(SEQ, "clear", 1.0);
                self.ctl_set(SEQ, "clear", 0.0);
                self.float_changed();
            }
            Target::StudioClearPad => {
                self.ctl_set(SEQ, &format!("pad{}_steps", self.studio.selected + 1), 0.0);
                self.float_changed();
            }
            Target::StudioMute => {
                let item = format!("pad{}_mute", self.studio.selected + 1);
                let on = self.ctl(SEQ, &item) < 0.5;
                self.ctl_set(SEQ, &item, f64::from(u8::from(on)));
                self.float_changed();
            }
            Target::StudioVoice => self.studio_voice(),
            Target::StudioPick => {
                let pad = self.studio.selected;
                self.picker = Some((STUDIO_PICK, pad));
                self.find_sounds();
                self.picker_tab = 0;
                let at = self.studio.sounds[pad];
                self.picker_scroll = (at / self.picker_grid.cols.max(1)) as f32 * self.picker_grid.cell.1;
            }
            Target::StudioSound(by) => {
                let all = SAMPLES.len() + self.sounds.len();
                let at =
                    (self.studio.sounds[self.studio.selected] as i64 + i64::from(by)).rem_euclid(all.max(1) as i64);
                self.studio_give(at as usize);
                let k = self.studio.selected + 1;
                self.ctl_set(SEQ, &format!("pad{k}_tap"), 1.0);
                self.ctl_set(SEQ, &format!("pad{k}_tap"), 0.0);
            }
            Target::Slide(_) => {}
            _ => return false,
        }
        true
    }

    /// A finger moving on a window's slider or title bar; false for anything else.
    fn float_drag(&mut self, t: Target, x: f32, delta: (f32, f32)) -> bool {
        use crate::float::{Slide, log_value, slide_at};
        use djsugar_engine::inputs::{DUCK_HOLD_RANGE, DUCK_RELEASE_RANGE, DUCK_THRESHOLD_RANGE};
        use djsugar_engine::pad_seq::GROUP as SEQ;
        match t {
            Target::WinMove(w) => self.wins.nudge(w, delta),
            Target::WinSize(w) => self.wins.grow(w, delta),
            Target::Slide(k) => {
                let Some(r) = self.hits.iter().rev().find(|h| h.target == t).map(|h| h.rect) else { return true };
                let v = slide_at(r, x);
                let mic_fx = |slot: u8| djsugar_engine::effect_group(djsugar_engine::MIC_FX_UNIT, usize::from(slot));
                let (group, item, value) = match k {
                    Slide::MicVolume => ("[Microphone]".to_string(), "volume", f64::from(v)),
                    Slide::MicGain => ("[Microphone]".to_string(), "pregain", f64::from(v * v) * 4.0),
                    Slide::FxMix => {
                        (djsugar_engine::effect_unit_group(djsugar_engine::MIC_FX_UNIT), "mix", f64::from(v))
                    }
                    Slide::FxAmount(slot) => (mic_fx(slot), "meta", f64::from(v)),
                    Slide::DuckDepth => {
                        self.mic_depth = Some(v);
                        ("[Master]".to_string(), "duckStrength", f64::from(v))
                    }
                    Slide::DuckSense => {
                        let (lo, hi) = DUCK_THRESHOLD_RANGE;
                        ("[Master]".to_string(), "duck_threshold", hi - f64::from(v) * (hi - lo))
                    }
                    Slide::DuckHold => {
                        ("[Master]".to_string(), "duck_hold", log_value(v, DUCK_HOLD_RANGE.0, DUCK_HOLD_RANGE.1))
                    }
                    Slide::DuckBack => (
                        "[Master]".to_string(),
                        "duck_release",
                        log_value(v, DUCK_RELEASE_RANGE.0, DUCK_RELEASE_RANGE.1),
                    ),
                    Slide::StudioBpm => (SEQ.to_string(), "bpm", (60.0 + f64::from(v) * 120.0).round()),
                    Slide::StudioSwing => (SEQ.to_string(), "swing", f64::from(v) * 0.75),
                    Slide::PadLevel => (
                        djsugar_engine::sampler::sampler_group(
                            djsugar_engine::pad_seq::FIRST_SLOT + self.studio.selected,
                        ),
                        "volume",
                        f64::from(v),
                    ),
                };
                self.ctl_set(&group, item, value);
                self.float_changed();
            }
            _ => return false,
        }
        true
    }
}

/// The picker's deck while it picks for the pad studio.
pub const STUDIO_PICK: usize = 8;

/// The widest a song's bar is drawn, in pixels: it is woken for once per pixel it creeps.
const BAR_PX: f64 = 2000.0;

/// A playing song's bar alone is drawn at most at 30 a second and at least at 10, however slowly it creeps.
const BAR_GAP: (std::time::Duration, std::time::Duration) =
    (std::time::Duration::from_millis(33), std::time::Duration::from_millis(100));

/// The gap between frames of Prepare's home drifting with nothing playing: about 30 a second, smooth for
/// so slow a movement and a fraction of the screen's own rate.
pub const HOME_DRIFT: std::time::Duration = std::time::Duration::from_millis(33);

/// What wants the screen drawn again and whether the system says the device is severely hot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pace {
    /// The player page is shown; every other view is drawn at the screen's rate while anything moves.
    pub lib: bool,
    /// A finger, a spring, a gliding list or a view fading in: every frame the screen has, however hot.
    pub touch: bool,
    /// A music video showing: as often as it brings a picture.
    pub video: bool,
    /// Its pictures are asked at 60 a second, not 30.
    pub smooth: bool,
    /// The video's decoder wakes the screen for each picture, so none has to be looked for.
    pub woken: bool,
    /// Bubbles adrift, the sung word, the music's pictures: slow, soft movements.
    pub ambient: bool,
    /// The player's bubbles and lights wandering by themselves.
    pub drift: bool,
    /// A song plays, so its bar creeps on.
    pub playing: bool,
    /// Prepare's home drifting slowly with nothing playing: a calm [`HOME_DRIFT`], not every refresh.
    pub home_drift: bool,
    /// Something else on the page still comes in: covers, the catalogue's answer.
    pub moving: bool,
    /// The system says the device is severely hot ([`djsugar_engine::background::severe`]).
    pub severe: bool,
    /// The engine's heat is 2 or more: the DJ view's waveforms scroll at sixty, not every refresh.
    pub hot: bool,
    /// The most frames a second the Frame rate setting allows; 0 for no cap.
    pub cap: u16,
    /// How long the playing song's bar takes to creep one pixel; zero when unknown.
    pub bar: std::time::Duration,
}

impl Pace {
    /// A page drawn this often, in milliseconds between frames, shows a video's pictures as they come by itself:
    /// at 30 a second, every 20 ms; at 60, only every refresh of a fast screen.
    #[cfg(target_os = "android")]
    pub const fn sampled(smooth: bool) -> u64 {
        if smooth { 8 } else { 20 }
    }

    /// How long to leave between frames, and what asked for it: anything moving gets every refresh the screen has;
    /// only a severely hot device draws what moves at sixty, and only a still page rests.
    pub fn gap(self) -> (std::time::Duration, &'static str) {
        let (gap, why) = self.uncapped();
        let least = self.least();
        if gap < least { (least, "the frame rate limit") } else { (gap, why) }
    }

    /// The least gap the Frame rate setting leaves between frames: none uncapped.
    pub fn least(self) -> std::time::Duration {
        if self.cap == 0 { std::time::Duration::ZERO } else { std::time::Duration::from_secs(1) / u32::from(self.cap) }
    }

    /// The gap what moves asks for, before the Frame rate setting's cap.
    pub fn uncapped(self) -> (std::time::Duration, &'static str) {
        let ms = std::time::Duration::from_millis;
        let still = (ms(100), "nothing moving");
        if self.touch {
            return (ms(0), "touch");
        }
        let full = |why| if self.severe { (ms(16), "the system says the device is hot") } else { (ms(0), why) };
        if !self.lib {
            return match (self.playing, self.hot && !self.severe) {
                (true, true) => (ms(16), "the waveform while hot"),
                (true, false) => full("the waveform"),
                _ if self.home_drift => (HOME_DRIFT, "the home's slow drift"),
                _ => still,
            };
        }
        let others =
            [(self.ambient, "bubbles or words"), (self.drift, "drifting bubbles"), (self.moving, "the page coming in")];
        if let Some((_, why)) = others.into_iter().find(|w| w.0) {
            return full(why);
        }
        if self.playing {
            return (self.bar.clamp(BAR_GAP.0, BAR_GAP.1), "the song's bar");
        }
        // Woken for each of a video's pictures, a page with nothing else moving is drawn as they come.
        match (self.video, self.woken) {
            (true, true) => (ms(100), "the video's own pictures"),
            (true, false) => full("the video"),
            _ => still,
        }
    }

    /// The screen's period a step between two refreshes shows, if it is one of a screen's real rates: a callback
    /// begun late and the next on time are closer than a refresh, and taking that pair as the period paced
    /// every frame after it by a rate no screen has.
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "frames are begun on refreshes on the phone"))]
    pub fn period_of(step_ns: i64) -> Option<i64> {
        [165, 144, 120, 100, 96, 90, 72, 60, 50, 48, 30, 25, 24, 10]
            .into_iter()
            .map(|hz| 1_000_000_000 / hz)
            .find(|p| (step_ns - p).abs() * 50 <= *p)
    }

    /// The screen's period after a step of `step_ns` between two refreshes, the one before asked for next or
    /// not (`single`): a shorter one at once, a longer one only once `RISE` such steps come in a row.
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "frames are begun on refreshes on the phone"))]
    pub fn period_after(period_ns: i64, step_ns: i64, single: bool, longer: &mut u8) -> Option<i64> {
        const RISE: u8 = 4;
        let seen = Self::period_of(step_ns).filter(|p| *p != period_ns);
        match seen {
            Some(p) if p < period_ns => {
                *longer = 0;
                Some(p)
            }
            Some(p) if single => {
                *longer += 1;
                (*longer >= RISE).then(|| {
                    *longer = 0;
                    p
                })
            }
            _ => {
                *longer = 0;
                None
            }
        }
    }

    /// Whether the refresh after the one begun at `seen` was asked for (at `asked`, ns) before it came: only then
    /// does a longer step say the screen slowed. A frame longer than a refresh asks after it, and its callback
    /// comes a refresh late on any screen: four in a row read a 60 Hz screen as 30 Hz.
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "frames are begun on refreshes on the phone"))]
    pub fn asked_in_time(seen: i64, asked: i64, period_ns: i64) -> bool {
        asked - seen < period_ns - period_ns / 8
    }

    /// The refreshes between frames: a change waits at most 16 ms (a finger down makes the gap 0). A frame for each
    /// change between the gap's frames made a list move now one refresh, now two, and shake.
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "frames are begun on refreshes on the phone"))]
    pub fn spacing(dirty: bool, gap: std::time::Duration, period_ns: i64) -> i64 {
        let gap = if dirty { gap.min(std::time::Duration::from_millis(16)) } else { gap };
        Self::refreshes(gap, period_ns)
    }

    /// The whole number of refreshes between frames that comes nearest a gap: at 120 Hz a 16 ms gap is every
    /// second refresh, evenly, where 16 ms by the clock is shown now after two refreshes, now after one or three.
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "frames are begun on refreshes on the phone"))]
    pub fn refreshes(gap: std::time::Duration, period_ns: i64) -> i64 {
        let gap = i64::try_from(gap.as_nanos()).unwrap_or(i64::MAX);
        ((gap + period_ns / 2) / period_ns.max(1)).max(1)
    }

    /// Whether the refresh begun at `at` is the one `n` refreshes after the frame begun at `drawn` (ns), or later.
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "frames are begun on refreshes on the phone"))]
    pub fn due_refresh(at: i64, drawn: i64, n: i64, period_ns: i64) -> bool {
        at - drawn >= n * period_ns - period_ns / 2
    }

    /// In how many ms to ask for a refresh so that the first one after is the one `n` after `drawn`.
    #[cfg_attr(not(target_os = "android"), allow(dead_code, reason = "frames are begun on refreshes on the phone"))]
    pub fn ask_in(now: i64, drawn: i64, n: i64, period_ns: i64) -> u32 {
        let wait = drawn.saturating_add(n * period_ns - period_ns / 2) - now;
        u32::try_from(wait.max(0) / 1_000_000).unwrap_or(u32::MAX)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn frames_keep_an_even_spacing_while_changes_come_between() {
        use std::time::Duration;
        // 120 Hz refreshes, a 16 ms gap for the bubbles, and a change (a search result, a touch) every third.
        let period = 8_333_333;
        let mut drawn = 0;
        let mut steps = Vec::new();
        for i in 1..60 {
            let at = i * period;
            let dirty = i % 3 == 0;
            if Pace::due_refresh(at, drawn, Pace::spacing(dirty, Duration::from_millis(16), period), period) {
                steps.push((at - drawn) / period);
                drawn = at;
            }
        }
        assert!(steps.iter().all(|s| *s == 2), "frames came {steps:?} refreshes apart");
    }

    #[test]
    fn the_screens_period_rises_only_when_refreshes_in_a_row_say_so() {
        let (fast, slow) = (8_333_333, 16_666_666);
        let mut longer = 0;
        assert_eq!(Pace::period_after(fast, slow, true, &mut longer), None, "one late refresh is not a new rate");
        assert_eq!(Pace::period_after(fast, fast, true, &mut longer), None);
        assert_eq!(longer, 0, "a refresh on time starts the count again");
        assert_eq!(Pace::period_after(fast, slow, false, &mut longer), None, "two refreshes asked apart say nothing");
        let said: Vec<_> = (0..4).map(|_| Pace::period_after(fast, slow, true, &mut longer)).collect();
        assert_eq!(said, [None, None, None, Some(slow)], "the screen dropped to 60 Hz");
        assert_eq!(Pace::period_after(slow, fast, false, &mut longer), Some(fast), "a faster screen is seen at once");
    }

    #[test]
    fn frames_slower_than_a_refresh_do_not_make_the_screen_slower() {
        // The owner's 60 Hz phone: four frames of 20 ms in a row each asked for the next refresh after it had
        // passed, the callbacks came 33 ms apart, and the screen was read as 30 Hz 173 times in one log.
        let (period, frame) = (16_666_666, 20_000_000);
        let (mut longer, mut seen, mut said) = (0, 0, Vec::new());
        for _ in 0..8 {
            let asked = seen + frame;
            let at = seen + 2 * period;
            let single = Pace::asked_in_time(seen, asked, period);
            said.push(Pace::period_after(period, at - seen, single, &mut longer));
            seen = at;
        }
        assert!(said.iter().all(Option::is_none), "{said:?}");
        // Asked at once, and still a refresh skipped each time: the screen did slow.
        let (mut longer, mut seen, mut said) = (0, 0, Vec::new());
        for _ in 0..4 {
            let at = seen + 2 * period;
            said.push(Pace::period_after(
                period,
                at - seen,
                Pace::asked_in_time(seen, seen + 1_000_000, period),
                &mut longer,
            ));
            seen = at;
        }
        assert_eq!(said.last(), Some(&Some(33_333_333)));
    }

    #[test]
    fn a_late_refresh_does_not_set_the_screens_period() {
        // The owner's phone at 120 Hz once saw two callbacks 7.33 ms apart and paced every frame after by it.
        assert_eq!(Pace::period_of(7_330_000), None);
        assert_eq!(Pace::period_of(8_300_000), Some(8_333_333));
        assert_eq!(Pace::period_of(6_950_000), Some(6_944_444));
    }

    #[test]
    fn every_rate_a_phone_screen_offers_is_taken_as_its_period() {
        // The owner's display offers 120, 96, 60, 48, 30, 24 and 10 Hz; others offer 100, 50 and 25.
        for hz in [120, 100, 96, 90, 60, 50, 48, 30, 25, 24, 10] {
            let period = 1_000_000_000 / hz;
            for step in [period - period / 100, period, period + period / 100] {
                assert_eq!(Pace::period_of(step), Some(period), "{hz} Hz seen as a step of {step} ns");
            }
        }
    }

    #[test]
    fn frames_stay_evenly_spaced_at_every_rate_and_through_a_change_of_rate() {
        use std::time::Duration;
        // A fling with a finger off: frames for a 16 ms gap at the screen's rate, which drops halfway.
        for (from, to) in [(120, 60), (120, 96), (96, 48), (60, 30), (120, 24), (48, 120)] {
            let mut at = 0;
            let mut drawn = 0;
            for half in [from, to] {
                let period = Pace::period_of(1_000_000_000 / half).expect("a screen's rate");
                let n = Pace::spacing(true, Duration::from_millis(16), period);
                let mut here = Vec::new();
                for _ in 0..40 {
                    at += period;
                    if Pace::due_refresh(at, drawn, n, period) {
                        here.push(at - drawn);
                        drawn = at;
                    }
                }
                // The first frame after the change bridges two rates; every later one is even.
                let rest = &here[1..];
                assert!(rest.iter().all(|s| *s == rest[0]), "{from} to {to} Hz at {half}: steps {here:?}");
                assert!(rest[0] <= 17_000_000 + period, "{half} Hz paced too slow: {here:?}");
            }
        }
    }

    #[test]
    fn anything_moving_is_drawn_at_every_refresh() {
        use std::time::Duration;
        let ms = |n| Duration::from_millis(n);
        let page = Pace { lib: true, playing: true, ambient: true, ..Pace::default() };
        // Lyrics, bubbles, the bar, a video: every refresh, at any heat short of the system's severe.
        assert_eq!(page.gap(), (ms(0), "bubbles or words"));
        assert_eq!(Pace { severe: true, ..page }.gap(), (ms(16), "the system says the device is hot"));
        assert_eq!(Pace { touch: true, severe: true, ..page }.gap(), (ms(0), "touch"));
        assert_eq!(Pace { lib: true, drift: true, ..Pace::default() }.gap(), (ms(0), "drifting bubbles"));
        assert_eq!(Pace { home_drift: true, ..Pace::default() }.gap(), (HOME_DRIFT, "the home's slow drift"));
        assert_eq!(Pace { home_drift: true, playing: true, ..Pace::default() }.gap(), (ms(0), "the waveform"));
        // The bar alone: once a pixel, at most 30 and at least 10 frames a second.
        let bar = Pace { lib: true, playing: true, ..Pace::default() };
        assert_eq!(bar.gap(), (ms(33), "the song's bar"));
        assert_eq!(Pace { bar: ms(5), ..bar }.gap().0, ms(33), "at most 30 a second");
        assert_eq!(Pace { bar: ms(90), ..bar }.gap().0, ms(90));
        assert_eq!(Pace { bar: ms(400), ..bar }.gap().0, ms(100));
        assert_eq!(Pace { moving: true, ..bar }.gap(), (ms(0), "the page coming in"));
        let video = Pace { lib: true, video: true, ..Pace::default() };
        assert_eq!(video.gap(), (ms(0), "the video"));
        assert_eq!(Pace { smooth: true, ..video }.gap(), (ms(0), "the video"));
        // A decoder that wakes the screen for each picture draws a page with nothing else moving as they come.
        let woken = Pace { woken: true, ..video };
        assert_eq!(woken.gap(), (ms(100), "the video's own pictures"));
        assert_eq!(Pace { ambient: true, ..woken }.gap(), (ms(0), "bubbles or words"));
        assert_eq!(Pace { lib: true, ..Pace::default() }.gap(), (ms(100), "nothing moving"));
        let capped = Pace { cap: 30, ..page };
        assert_eq!(capped.gap(), (Duration::from_secs(1) / 30, "the frame rate limit"));
        assert_eq!(Pace { touch: true, ..capped }.gap().1, "the frame rate limit", "touch is capped too");
        assert_eq!(
            Pace { lib: true, cap: 240, ..Pace::default() }.gap(),
            (ms(100), "nothing moving"),
            "idle stays idle"
        );
        assert_eq!(Pace { severe: true, cap: 240, ..page }.gap().0, ms(16), "heat stays below the cap");
        // Other views: the DJ's waveforms scroll at every refresh while a deck plays.
        let deck = Pace { playing: true, ..Pace::default() };
        assert_eq!(Pace { hot: true, ..deck }.gap(), (ms(16), "the waveform while hot"));
        assert_eq!(Pace { hot: true, ..page }.gap().0, ms(0), "the player keeps its own rule");
        assert_eq!(deck.gap(), (ms(0), "the waveform"));
        assert_eq!(Pace { severe: true, ..deck }.gap().0, ms(16));
        assert_eq!(Pace::default().gap().0, ms(100));
    }

    #[test]
    fn frames_fall_on_whole_refreshes() {
        use std::time::Duration;
        let ms = |n| Duration::from_millis(n);
        let p = 8_333_333;
        // Every paced gap is a steady whole number of 120 Hz refreshes; a touch gets each one.
        let n: Vec<i64> = [0, 16, 20, 25, 30, 33, 50, 100].map(|g| Pace::refreshes(ms(g), p)).to_vec();
        assert_eq!(n, [1, 2, 2, 3, 4, 4, 6, 12]);
        assert_eq!(Pace::refreshes(ms(16), 16_666_667), 1);
        // A frame is begun on the refresh due or a later one, never on one before; a little early is on time.
        let drawn = 1_000_000_000;
        assert!(!Pace::due_refresh(drawn + p, drawn, 2, p));
        assert!(Pace::due_refresh(drawn + 2 * p - 300_000, drawn, 2, p));
        assert!(Pace::due_refresh(drawn + 3 * p, drawn, 2, p));
        assert!(Pace::due_refresh(drawn + p, drawn, 1, p));
        // Asked for half a refresh before the one due, so the first refresh after is that one.
        let now = drawn + 3_000_000;
        assert_eq!(Pace::ask_in(now, drawn, 2, p), 9);
        assert_eq!(Pace::ask_in(now, drawn, 1, p), 1);
        assert_eq!(Pace::ask_in(now, 0, 12, p), 0);
        assert_eq!(Pace::ask_in(now, drawn, 12, p), 92);
    }

    use super::*;

    /// A song's download as a deck reads it: its WAV bytes, the part told as in up to `front` bytes.
    fn half_fetched(name: &str, front: u64) -> (std::path::PathBuf, Vec<u8>, Arc<sugar_net::growing::Growing>) {
        let dir = std::env::temp_dir().join(format!("djsugar-whole-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rate = 8000;
        let samples: Vec<f32> = (0..rate * 2 * 40).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        let wav = crate::sounds::wav(2, rate, &samples);
        let part = dir.join("s.wav.part");
        std::fs::write(&part, &wav).unwrap();
        let total = wav.len() as u64;
        let g = Arc::new(sugar_net::growing::Growing::new(part, dir.join("s.wav"), total, total));
        g.wrote(0, front);
        (dir, wav, g)
    }

    fn read_while_it_comes(g: &Arc<sugar_net::growing::Growing>) -> (Receiver<Done>, std::thread::JoinHandle<()>) {
        let (tx, rx) = channel();
        let entry = crate::library::file(g.to.clone(), "S", "A", "F");
        let g = g.clone();
        (rx, std::thread::spawn(move || coming(0, 1, entry, &g, (false, false), &tx)))
    }

    #[test]
    fn a_song_whose_download_stops_short_plays_on_from_the_whole_file_another_try_brings() {
        let (dir, wav, g) = half_fetched("playing", 0);
        let song = sugar_net::growing::fetching(&dir, "s");
        let g = Arc::new(sugar_net::growing::Growing::new(g.part.clone(), g.to.clone(), g.total, g.total));
        g.wrote(0, g.total * 5 / 6);
        let (rx, reading) = read_while_it_comes(&g);
        // The WAV reader here may look past the front before it sounds; a deck that sounded must go on in place.
        let first = rx.recv_timeout(std::time::Duration::from_secs(3)).ok();
        let sounded = first.as_ref().is_some_and(|(j, l)| matches!(j, Job::Deck(0, 1)) && l.is_some());
        g.finished(false);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(rx.try_recv().is_err(), "a dropped try is waited out, not failed");
        let whole = dir.join("s-whole.wav");
        std::fs::write(&whole, &wav).unwrap();
        song.0.ended(Some(whole.clone()));
        reading.join().unwrap();
        let got: Vec<Done> = rx.try_iter().collect();
        assert!(!got.iter().any(|(j, _)| matches!(j, Job::Failed(_))));
        let job = |j: &Job| if sounded { matches!(j, Job::Whole(0, 1)) } else { matches!(j, Job::Deck(0, 1)) };
        let (_, l) = got.iter().find(|(j, _)| job(j)).expect("the whole file takes over");
        let l = l.as_ref().unwrap();
        assert_eq!(l.entry.path(), Some(whole.as_path()));
        assert_eq!(l.frames, 40 * 8000);
        assert!(l.sound.is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_song_dropped_before_it_sounds_loads_from_the_next_try_and_fails_only_when_lost() {
        let (dir, wav, _) = half_fetched("silent", 0);
        let song = sugar_net::growing::fetching(&dir, "s");
        let part = dir.join("s.wav.part");
        let g = Arc::new(sugar_net::growing::Growing::new(part.clone(), dir.join("s.wav"), 10_000, 10_000));
        let (rx, reading) = read_while_it_comes(&g);
        g.finished(false);
        let whole = dir.join("s.ts.wav");
        std::fs::write(&whole, &wav).unwrap();
        song.0.ended(Some(whole.clone()));
        reading.join().unwrap();
        let got: Vec<Done> = rx.try_iter().collect();
        assert!(!got.iter().any(|(j, _)| matches!(j, Job::Failed(_))));
        let (_, l) = got.iter().find(|(j, _)| matches!(j, Job::Deck(0, 1))).unwrap();
        assert_eq!(l.as_ref().unwrap().entry.path(), Some(whole.as_path()));
        drop(song);
        let lost = sugar_net::growing::fetching(&dir, "s");
        let g = Arc::new(sugar_net::growing::Growing::new(part, dir.join("s.wav"), 10_000, 10_000));
        let (rx, reading) = read_while_it_comes(&g);
        g.finished(false);
        drop(lost);
        reading.join().unwrap();
        let got: Vec<Done> = rx.try_iter().collect();
        assert!(!got.iter().any(|(j, _)| matches!(j, Job::Failed(_))), "the fetch says why, once");
        assert!(got.iter().any(|(j, l)| matches!(j, Job::Deck(0, 1)) && l.is_none()));
        let g = Arc::new(sugar_net::growing::Growing::new(dir.join("s.wav.part"), dir.join("s.wav"), 10_000, 10_000));
        let (rx, reading) = read_while_it_comes(&g);
        g.finished(false);
        reading.join().unwrap();
        assert!(rx.try_iter().any(|(j, _)| matches!(j, Job::Failed(_))), "with no fetch to say it, the deck does");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A song on the phone goes on its deck from its first decoded block, its sound still decoding, and is analysed
    /// after: the deck does not wait for the whole file nor for its waveforms.
    #[test]
    fn a_song_on_the_phone_plays_before_it_is_decoded_whole() {
        use super::*;
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("djsugar-front-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("song.wav");
        let (rate, frames) = (44_100u32, 44_100 * 30);
        let mut f = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        let data = frames as u32 * 4;
        for part in [&b"RIFF"[..], &(36 + data).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes()] {
            f.write_all(part).unwrap();
        }
        for part in [&2u16.to_le_bytes()[..], &rate.to_le_bytes(), &(rate * 4).to_le_bytes(), &4u16.to_le_bytes()] {
            f.write_all(part).unwrap();
        }
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(b"data").unwrap();
        f.write_all(&data.to_le_bytes()).unwrap();
        for n in 0..frames * 2 {
            f.write_all(&(((n * 7919) % 20_000) as i16 - 10_000).to_le_bytes()).unwrap();
        }
        drop(f);
        let mut s = State::new(None, |_| None, None, 48_000);
        s.entries.push(library::file(path.clone(), "front", "a", "m"));
        s.meta = vec![None; s.entries.len()];
        s.load_deck(0, s.entries.len() - 1);
        let n = s.decks[0].load_number;
        let next = |s: &State| s.jobs.1.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        let (job, first) = next(&s);
        assert!(matches!(job, Job::Deck(0, m) if m == n));
        let first = first.unwrap();
        assert!(first.overview.is_empty() && first.grid.is_none(), "on the deck before its analysis");
        assert_eq!(first.frames, frames);
        let sound = first.sound.unwrap();
        let (job, analysed) = next(&s);
        assert!(matches!(job, Job::Analysed(0, m) if m == n));
        let analysed = analysed.unwrap();
        assert!(!analysed.overview.is_empty());
        assert!(sound.is_complete() && sound.decoded() == frames);
        // Loaded again, the deck is whole from its first block: what was worked out the first time was kept.
        s.load_deck(0, s.entries.len() - 1);
        let (_, again) = next(&s);
        let again = again.unwrap();
        assert_eq!((&again.overview, &again.detail), (&analysed.overview, &analysed.detail));
        assert_eq!(again.grid.map(|g| g.bpm), analysed.grid.map(|g| g.bpm));
        assert_eq!((again.level, again.sounding), (analysed.level, analysed.sounding));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The analysis landing after a song plays fills in what is shown, but a grid and key the deck already had (the
    /// DJ's, restored as it loaded) stay.
    #[test]
    fn the_analysis_after_the_first_block_keeps_the_djs_grid() {
        use super::*;
        let (mut s, _) = looked(8);
        s.decks[0].load_number = 7;
        let mine = sugar_analysis::Grid { bpm: 128.0, first_beat: 0.25 };
        let mut first = song_of(&s, 0, 10);
        first.grid = Some(mine);
        s.jobs.0.send((Job::Deck(0, 7), Some(first))).unwrap();
        s.tick();
        let mut analysed = song_of(&s, 0, 10);
        analysed.grid = Some(sugar_analysis::Grid { bpm: 64.0, first_beat: 0.0 });
        s.jobs.0.send((Job::Analysed(0, 7), Some(analysed))).unwrap();
        s.tick();
        let l = s.decks[0].loaded.as_ref().unwrap();
        assert_eq!(l.grid.map(|g| g.bpm), Some(128.0));
        assert!(!l.overview.is_empty());
    }

    /// The time from a tap to the deck being handed the song, for the files in `DJS_LOAD_FILES`: as a song on the
    /// phone was loaded (read and decoded whole, then analysed) and from its first block.
    #[test]
    #[ignore = "a bench: needs real files"]
    fn load_to_deck_bench() {
        use super::*;
        let Ok(files) = std::env::var("DJS_LOAD_FILES") else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        for file in files.split(',') {
            let entry = library::file(file.into(), "bench", "a", "m");
            let t = std::time::Instant::now();
            whole(Job::Deck(0, 1), entry.clone(), |_| None, (false, false), &tx);
            let whole_ms = t.elapsed().as_secs_f64() * 1000.0;
            while rx.try_recv().is_ok() {}
            let t = std::time::Instant::now();
            let to = tx.clone();
            let front = std::thread::spawn(move || from_front(0, 1, entry, (false, false), &to).is_ok());
            let _ = rx.recv();
            let deck_ms = t.elapsed().as_secs_f64() * 1000.0;
            let _ = rx.recv();
            let analysed_ms = t.elapsed().as_secs_f64() * 1000.0;
            assert!(front.join().unwrap());
            let t = std::time::Instant::now();
            let entry = library::file(file.into(), "bench", "a", "m");
            assert!(from_front(0, 1, entry, (false, false), &tx).is_ok());
            let kept_ms = t.elapsed().as_secs_f64() * 1000.0;
            let (_, l) = rx.recv().unwrap();
            assert!(!l.unwrap().overview.is_empty(), "the second load is whole from its first block");
            while rx.try_recv().is_ok() {}
            println!(
                "{file}: decoded whole and analysed before the deck {whole_ms:.0} ms; from the front: on the deck \
                 {deck_ms:.1} ms, analysed {analysed_ms:.0} ms; loaded again with what was kept: whole deck {kept_ms:.1} ms"
            );
        }
    }

    /// Flow mixing in the player left each song at its own level, Auto gain off: the next came in 5 to 14 dB
    /// louder or quieter. Flow brings every song to the player's loudness whatever the setting.
    #[test]
    fn flow_brings_every_song_to_one_loudness() {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.entries.push(library::file("/m/loud.mp3".into(), "loud", "a", "m"));
        let i = s.entries.len() - 1;
        let db = |g: f32| 20.0 * g.log10();
        let given = |s: &mut State, lufs: f32| {
            let mut l = song_of(s, i, 1);
            l.level = Some(djsugar_engine::loudness::Loudness { lufs, peak: 0.5 });
            s.decks[0].loaded = Some(l);
            s.set_auto_gain(0, false);
            db(s.decks[0].auto_gain)
        };
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        assert!(!s.settings.on(crate::settings::Opt::AutoGain) && s.flow_on());
        assert!((given(&mut s, -7.0) - (PLAYER_LUFS + 7.0)).abs() < 0.01, "a loud song is taken down");
        assert!((given(&mut s, -14.0) - (PLAYER_LUFS + 14.0)).abs() < 0.01, "a quiet one is brought up");
    }

    #[test]
    fn the_measures_of_a_library_come_in_one_tick_and_sort_the_list() {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        let first = s.entries.len();
        for n in 0..40 {
            s.entries.push(library::file(format!("/m/{n}.mp3").into(), &format!("t{n}"), "a", "m"));
        }
        s.meta = vec![None; s.entries.len()];
        s.shown = (first as u32..s.entries.len() as u32).collect();
        s.sort = (library::Column::Bpm, true);
        let generation = s.analysis.load(std::sync::atomic::Ordering::Relaxed);
        for n in 0..40u32 {
            let m = library::Meta { bpm: 200.0 - n as f32, key: None, secs: 60.0 };
            s.jobs.0.send((Job::Meta(generation, first as u32 + n, m), None)).unwrap();
        }
        s.tick();
        let bpms: Vec<f32> = s.shown.iter().map(|&i| s.meta[i as usize].unwrap().bpm).collect();
        assert!(bpms.is_sorted(), "{bpms:?}");
        assert!(s.start_ticks > 0, "the first ticks are timed");
    }

    /// A library as launch shows it from the last look, `n` tracks of varied names in files under `dir`.
    fn shown_library(dir: &std::path::Path, n: usize) -> Vec<super::library::Entry> {
        use super::*;
        let genres = ["house", "techno", "disco", "hip hop", "drum and bass", "pop", "jazz", "ambient"];
        (0..n)
            .map(|i| {
                let artist = format!("Artist {} {}", i % 97, ["Ä", "b", "Zed", "o'neil"][i % 4]);
                let folder = format!("{} {}", genres[i % genres.len()], i % 31);
                let path = dir.join(&folder).join(format!("{artist} - Title {i} (mix {}).mp3", i * 7919 % 1000));
                let _ = std::fs::create_dir_all(path.parent().unwrap());
                let _ = std::fs::write(&path, [0u8; 64]);
                library::file(path, &format!("Title {i} (mix {})", i * 7919 % 1000), &artist, &folder)
            })
            .collect()
    }

    /// A state just sent the tracks shown from the last look, as launch does.
    fn launched(
        shown: Vec<super::library::Entry>,
        nets: Vec<(String, Vec<String>)>,
        sort: super::library::Column,
        engine: bool,
    ) -> super::State {
        use super::*;
        let control = engine.then(|| Control::start(|_| None));
        let mut s = State::new(control, |_| None, None, 48_000);
        s.start_ticks = 0;
        s.sort = (sort, true);
        // The look asks the disk for the streamed tracks' files before it sends its list.
        let checked = on_disk(&nets);
        s.streamed = nets;
        // Launches after the first know every track's genre.
        let keys: Vec<String> = shown.iter().map(entry_key).collect();
        s.genres = vec![
            ("house".into(), keys.iter().step_by(2).cloned().collect()),
            (String::new(), keys.iter().skip(1).step_by(2).cloned().collect()),
        ];
        s.jobs.0.send((Job::Scan(Some(shown), false, checked), None)).unwrap();
        s
    }

    /// Ticks a state that has just been sent the tracks shown from the last look, as launch does, `n` times a
    /// frame apart; gives each tick's stages.
    fn first_ticks(
        shown: Vec<super::library::Entry>,
        nets: Vec<(String, Vec<String>)>,
        sort: super::library::Column,
        n: usize,
    ) -> Vec<Vec<(&'static str, std::time::Duration)>> {
        let mut s = launched(shown, nets, sort, false);
        (0..n)
            .map(|_| {
                s.tick();
                std::thread::sleep(std::time::Duration::from_millis(16));
                TOOK.with(|t| t.borrow().clone())
            })
            .collect()
    }

    /// A song of `secs` on deck `d`, the library's track `i`, playing.
    fn play_on(s: &mut super::State, d: usize, i: usize, secs: usize) {
        s.decks[d].loaded = Some(song_of(s, i, secs));
        s.telemetry.decks[d].playing = true;
    }

    /// The library's track `i` as a deck has it loaded, `secs` long.
    pub(crate) fn song_of(s: &super::State, i: usize, secs: usize) -> super::Loaded {
        use super::*;
        let frames: Box<[[f32; 2]]> = (0..secs * 44_100).map(|n| [((n % 100) as f32 / 100.0 - 0.5) * 0.5; 2]).collect();
        let t = Track::new(44_100, frames);
        Loaded {
            entry: s.entries[i].clone(),
            frames: t.frames.len(),
            rate: t.rate,
            level: None,
            sounding: (0, t.frames.len()),
            sound: None,
            overview: peaks(&t, OVERVIEW, 0),
            detail: bands(&t, DETAIL_FRAMES),
            grid: None,
            key: None,
            lyrics: crate::lyrics::Lyrics::default(),
            art: None,
            big: None,
            skips: Vec::new(),
            phrases: Vec::new(),
            structure: None,
        }
    }

    /// Which song a load just asked for: its title, told by the load failing, as songs of nowhere do.
    fn asked_for(s: &super::State) -> Option<String> {
        use super::*;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while let Some(left) = until.checked_duration_since(std::time::Instant::now()) {
            match s.jobs.1.recv_timeout(left) {
                Ok((Job::Failed(why), _)) => {
                    return why.strip_prefix("Could not load \"").and_then(|w| w.split('"').next()).map(Into::into);
                }
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        None
    }

    /// Takes the loader's own word that the load just asked for brought nothing, which follows what `asked_for`
    /// read: a test that tells the load's end itself must not have the loader's word counted beside its own.
    fn unanswered(s: &super::State) {
        use super::*;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while let Some(left) = until.checked_duration_since(std::time::Instant::now()) {
            match s.jobs.1.recv_timeout(left) {
                Ok((Job::Deck(..), None)) | Err(_) => return,
                Ok(_) => {}
            }
        }
    }

    /// Deck 0 near the end of a song at 120 BPM in the player, deck 1 a song at 126 BPM, mixing into it now.
    fn mixing(s: &mut super::State) -> (f64, f64) {
        use super::*;
        s.view = View::Lib;
        let line: Vec<usize> = (0..4).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(s, 0, line[0], 60);
        s.crossfader = -1.0;
        s.decks[1].loaded = Some(song_of(s, line[1], 60));
        for (d, bpm) in [(0, 120.0), (1, 126.0)] {
            if let Some(l) = &mut s.decks[d].loaded {
                l.grid = Some(sugar_analysis::Grid { bpm, first_beat: 0.0 });
            }
        }
        s.telemetry.decks[0].position = 44_100.0 * 50.0;
        s.listen_begin(1);
        s.auto_step();
        let (_, start, len) = s.auto.and_then(|a| a.fade).expect("the mix is under way");
        (start, len)
    }

    /// Ticks the mix on to its end in 30 even steps, turning to `view` a third of the way; the crossfader's
    /// biggest single move is returned.
    fn mix_through(s: &mut super::State, (start, len): (f64, f64), view: super::View) -> f32 {
        let mut was = s.crossfader;
        let mut most = 0.0f32;
        for k in 1..=31 {
            if k == 10 {
                s.view = view;
            }
            s.telemetry.decks[1].position = start + len * f64::from(k) / 30.0;
            s.telemetry.decks[0].position += len / 30.0;
            s.auto_step();
            most = most.max((s.crossfader - was).abs());
            was = s.crossfader;
        }
        most
    }

    #[test]
    fn the_player_takes_back_a_sync_or_tempo_left_from_the_dj_view() {
        let (mut s, _) = looked(8);
        s.telemetry.decks[1].sync_lock = true;
        s.decks[1].rate = 0.4;
        s.telemetry.decks[0].sync_lock = true;
        mixing(&mut s);
        assert!(s.telemetry.decks.iter().all(|t| !t.sync_lock), "both decks are let out of sync");
        assert_eq!(s.decks[1].rate, 0.0, "the song coming in starts at its own tempo");
    }

    #[test]
    fn a_player_mix_turned_to_the_dj_view_a_third_in_ends_as_it_began() {
        use super::*;
        let (mut s, _) = looked(8);
        let gain = s.decks[1].auto_gain_to;
        let at = mixing(&mut s);
        let most = mix_through(&mut s, at, View::Dj);
        assert!(most < 0.1, "the crossfader glides, never jumps: {most}");
        assert!(s.auto.is_some_and(|a| a.fade.is_none() && a.plain), "the mix is over and the line still the player's");
        assert!(!s.telemetry.decks[0].playing && s.telemetry.decks[1].playing);
        assert_eq!(s.crossfader, 1.0, "the song come in has the crossfader");
        assert_eq!(s.decks[1].auto_gain_to, gain, "the level aimed at is the player's still");
        assert!(s.player_mix(), "the next mix is the player's too");
        // The next song, loaded while the DJ view is up, is mixed into at its own tempo.
        let next = s.listen_at(2).unwrap();
        s.decks[0].loading = false;
        s.decks[0].loaded = Some(song_of(&s, next, 60));
        if let Some(l) = &mut s.decks[0].loaded {
            l.grid = Some(sugar_analysis::Grid { bpm: 132.0, first_beat: 0.0 });
        }
        s.telemetry.decks[0].position = 0.0;
        s.telemetry.decks[1].position = 44_100.0 * 55.0;
        s.auto_step();
        assert!(s.auto.is_some_and(|a| a.fade.is_some()), "the next mix begins");
        assert_eq!((s.decks[0].rate, s.decks[1].rate), (0.0, 0.0), "no deck is bent to the other's tempo");
    }

    #[test]
    fn a_player_mix_turned_to_the_dj_view_and_back_glides_on() {
        use super::*;
        let (mut s, _) = looked(8);
        let at = mixing(&mut s);
        s.view = View::Dj;
        let most = mix_through(&mut s, at, View::Lib);
        assert!(most < 0.1, "the crossfader glides, never jumps: {most}");
        assert_eq!(s.crossfader, 1.0);
    }

    #[test]
    fn a_hand_on_the_decks_takes_the_mix_from_the_player_where_it_is() {
        use super::*;
        let (mut s, _) = looked(8);
        let (start, len) = mixing(&mut s);
        s.view = View::Dj;
        s.telemetry.decks[1].position = start + len / 3.0;
        s.auto_step();
        let x = s.crossfader;
        s.hands_on(Some(Target::Rate(1)));
        assert!(s.auto.is_none(), "the player lets go at once");
        s.telemetry.decks[1].position = start + len * 0.6;
        s.auto_step();
        assert_eq!(s.crossfader, x, "nothing moves on its own after");
        assert!(s.telemetry.decks[0].playing && s.telemetry.decks[1].playing, "both decks play on");
    }

    #[test]
    fn a_hand_on_the_decks_between_the_players_mixes_keeps_its_sync_and_tempo() {
        use super::*;
        let (mut s, _) = looked(8);
        let at = mixing(&mut s);
        mix_through(&mut s, at, View::Dj);
        s.hands_on(Some(Target::Sync(1)));
        s.telemetry.decks[1].sync_lock = true;
        s.decks[1].rate = 0.2;
        s.auto_step();
        assert!(s.telemetry.decks[1].sync_lock, "the sync the DJ pressed holds");
        assert_eq!((s.decks[1].rate, s.glide[1]), (0.2, None), "the tempo the DJ set holds");
        assert!(s.auto.is_some(), "the line goes on");
        assert!(s.player_mix(), "the next mix is still the player's short crossfade, not Automix's");
        let (_, mix) = s.mix_plan(1).unwrap();
        let rate = f64::from(s.decks[1].loaded.as_ref().unwrap().rate);
        assert!(mix <= PLAYER_FADE * rate + 1.0, "the player's mix length holds: {mix}");
    }

    #[test]
    fn a_song_started_any_way_has_the_next_loading_on_the_other_deck() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        let title = |s: &State, i: usize| s.entries[i].title.to_string();
        // Deck 1 holds the song heard before, stopped: a spent song, not the next.
        s.decks[1].load_number = 3;
        s.decks[1].loaded = Some(song_of(&s, line[0], 60));
        s.listen.spent[1] = 3;
        // A tap on a row.
        s.listen_play(line[2]);
        let d = s.listen_start.map(|t| t.0).expect("the tap loads a deck");
        assert_eq!(asked_for(&s), Some(title(&s, line[2])));
        let n = s.decks[d].load_number;
        s.jobs.0.send((Job::Deck(d, n), Some(song_of(&s, line[2], 200)))).unwrap();
        s.tick();
        assert!(s.telemetry.decks[d].playing, "the tapped song plays");
        assert!(s.decks[1 - d].loading, "a tapped song has the next one loading on the other deck");
        assert_eq!(asked_for(&s), Some(title(&s, line[3])), "the next is the row after the tapped one");
        // Next, previous, a search result, the queue and a tile on Home all start a song through the same
        // listen_begin and listen_step, so the same check readies their next song.
    }

    #[test]
    fn a_song_put_in_the_place_of_another_is_found_by_its_key() {
        let mut s = State::new(None, |_| None, None, 48_000);
        let song = |n: &str| crate::library::file(format!("/m/{n}.mp3").into(), n, "Its singer", "m");
        s.entries.push(song("gone"));
        let (last, new) = (s.entries.len() - 1, key_of(&song("new")).into_owned());
        assert_eq!(s.entry_by_key(&new), None);
        assert_eq!(s.entry_by_key(&key_of(&song("gone"))), Some(last));
        // A look of the folders: one file gone, another come, the list as long as it was.
        s.entries[last] = song("new");
        s.lib_rev += 1;
        assert_eq!(s.entry_by_key(&new), Some(last), "the song that came is found");
        assert_eq!(s.entry_by_key(&key_of(&song("gone"))), None, "and the one that went is not");
    }

    #[test]
    fn a_next_song_that_cannot_be_loaded_is_passed_over_for_the_one_after() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        let title = |s: &State, i: usize| s.entries[i].title.to_string();
        s.listen_play(line[2]);
        let d = s.listen_start.map(|t| t.0).expect("the tap loads a deck");
        assert_eq!(asked_for(&s), Some(title(&s, line[2])));
        unanswered(&s);
        // The deck the next song goes to still holds a song heard before.
        let o = 1 - d;
        s.decks[o].load_number = 3;
        s.decks[o].loaded = Some(song_of(&s, line[0], 60));
        s.listen.spent[o] = 3;
        let n = s.decks[d].load_number;
        s.jobs.0.send((Job::Deck(d, n), Some(song_of(&s, line[2], 200)))).unwrap();
        s.tick();
        assert_eq!(asked_for(&s), Some(title(&s, line[3])), "the row after the tapped one is readied");
        unanswered(&s);
        // Its file cannot be read: the song heard before must not stand as the next, the row after is asked for.
        let failed = s.decks[o].load_number;
        s.jobs.0.send((Job::Deck(o, failed), None)).unwrap();
        s.tick();
        assert!(s.decks[o].loading, "the deck is loading again");
        assert_eq!(asked_for(&s), Some(title(&s, line[4])), "the song after the one that failed");
        unanswered(&s);
        // The failed load's own word, coming late, takes nothing from the newer load.
        s.jobs.0.send((Job::Deck(o, failed), None)).unwrap();
        s.tick();
        assert!(s.decks[o].loading, "an older load's failure leaves the newer one coming");
        // Offline every song fails: the second in a row makes the line wait instead of burning through it.
        let second = s.decks[o].load_number;
        s.jobs.0.send((Job::Deck(o, second), None)).unwrap();
        s.tick();
        assert!(!s.decks[o].loading, "two failures in a row: the line waits");
        assert_eq!(s.decks[o].load_number, second, "nothing more is asked for while it waits");
        s.listen.retry_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
        s.tick();
        assert!(s.decks[o].loading, "once the wait is over the line tries again");
    }

    #[test]
    fn a_song_tapped_while_the_line_waits_after_failed_loads_starts_the_wait_over() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.listen.failed_in_row = 6;
        s.listen.retry_at = Some(std::time::Instant::now() + std::time::Duration::from_secs(64));
        s.listen_play(line[1]);
        assert!(s.listen_start.is_some(), "the tapped song is loaded at once");
        assert_eq!((s.listen.failed_in_row, s.listen.retry_at), (0, None), "the tap starts the wait over");
    }

    #[test]
    fn next_pressed_ten_times_goes_ten_songs_on_and_never_back() {
        use super::*;
        let (mut s, _) = looked(20);
        s.view = View::Lib;
        let line: Vec<usize> = (0..20).filter_map(|n| s.listen_at(n)).collect();
        let title = |s: &State, i: usize| s.entries[i].title.to_string();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        s.telemetry.decks[0].position = 44_100.0 * 20.0;
        s.listen_begin(0);
        // Pressed fast: each press shows its song at once and loads nothing until the presses stop.
        for (k, &want) in line.iter().enumerate().take(11).skip(1) {
            s.listen_next();
            let shown = s.listen.pressed.song().map(|h| h.title.clone());
            assert_eq!(shown, Some(title(&s, want)), "press {k} goes one song on in the line");
            assert!(!s.decks[1].loading, "press {k} loads nothing yet");
            assert_eq!(s.auto.map(|a| a.next), Some(k + 1));
        }
        s.listen_pressed(std::time::Instant::now() + crate::related::PRESS_GAP);
        assert_eq!(asked_for(&s), Some(title(&s, line[10])), "only the tenth is asked for");
        let n = s.decks[1].load_number;
        s.jobs.0.send((Job::Deck(1, n), Some(song_of(&s, line[10], 200)))).unwrap();
        s.tick();
        let on = |s: &State, d: usize| s.decks[d].loaded.as_ref().map(|l| l.entry.title.to_string());
        assert_eq!(on(&s, 1), Some(title(&s, line[10])), "the tenth press's song is on the deck");
        assert_eq!(s.auto.map(|a| a.next), Some(11), "late answers do not move the place in the line");
        assert!(
            s.listen_start.is_none() && s.auto.is_some_and(|a| a.now || a.fade.is_some()),
            "the tenth is mixed into"
        );
        // A mix under way, and next pressed again: on to the eleventh, never back to the song left.
        s.telemetry.decks[1].playing = true;
        if let Some(a) = &mut s.auto {
            a.fade = Some((0, 0.0, 44_100.0 * 8.0));
            a.now = false;
        }
        s.listen_next();
        s.listen_pressed(std::time::Instant::now() + crate::related::PRESS_GAP);
        assert!(!s.telemetry.decks[0].playing && s.telemetry.decks[1].playing, "the decks are not swapped back");
        assert_eq!(asked_for(&s), Some(title(&s, line[11])), "the song left does not come back");
        assert!(s.auto.is_some_and(|a| !a.now && a.fade.is_none()));
    }

    #[test]
    fn a_hovering_pen_lights_what_it_is_over_until_it_leaves_or_presses() {
        use super::*;
        let (mut s, _) = looked(20);
        let t = Target::PrefsClose;
        s.hits.push(Hit { rect: Rect::new(10.0, 10.0, 50.0, 30.0), target: t });
        s.pointer_move(u64::MAX, 20.0, 20.0);
        assert!(s.lit(t) && !s.pressed(t), "lit under the pen, not pressed");
        s.pointer_move(u64::MAX, 200.0, 20.0);
        assert!(!s.lit(t), "moved off");
        s.pointer_move(u64::MAX, 20.0, 20.0);
        s.pointer_down(1, 300.0, 300.0);
        assert!(!s.lit(t), "a finger down elsewhere puts the hover out");
        s.pointer_up(1, 300.0);
        s.pointer_move(u64::MAX, f32::NEG_INFINITY, f32::NEG_INFINITY);
        assert!(!s.lit(t), "gone out of reach");
    }

    #[test]
    fn a_resting_finger_that_was_never_let_down_lights_nothing() {
        use super::*;
        let (mut s, _) = looked(20);
        let t = Target::PrefsClose;
        s.hits.push(Hit { rect: Rect::new(10.0, 10.0, 50.0, 30.0), target: t });
        // The palm under the pen: its down was refused, its moves still come, its lift finds no drag.
        s.pointer_move(7, 20.0, 20.0);
        s.pointer_up(7, 20.0);
        assert!(!s.lit(t), "nothing stays lit where the palm was");
    }

    type Draw = fn(&mut sugar_ui::Painter, &mut super::State, f32, f32);

    /// Draws with `draw` on the laptop shape, the mouse over the first target `want` picks (or away), and gives what
    /// is painted on that target's rect; a picture goes to /tmp/rows when `name` is given (that alone needs a GPU).
    fn hovered_pixels(draw: Draw, want: fn(super::Target) -> bool, over: bool, name: &str) -> Vec<u8> {
        let (w, h) = (1440.0, 900.0);
        let (mut s, _) = looked(20);
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let mut at = None;
        for _ in 0..4 {
            s.tick();
            p.begin(1.0);
            s.hits.clear();
            draw(&mut p, &mut s, w, h);
            at = s.hits.iter().find(|h| want(h.target)).map(|h| h.rect);
            let b = at.expect("the target is drawn");
            let t = s.hits.iter().find(|h| want(h.target)).map(|h| h.target);
            assert_eq!(s.hit(b.x + b.w * 0.5, b.y + b.h * 0.5), t, "the mouse finds the target");
            s.pointer_move(u64::MAX, if over { b.x + b.w * 0.5 } else { -10.0 }, b.y + b.h * 0.5);
        }
        let b = at.unwrap();
        let on = |r: [f32; 4]| r[0] < b.x + b.w && r[0] + r[2] > b.x && r[1] < b.y + b.h && r[1] + r[3] > b.y;
        let quads: Vec<_> = p.quads().iter().filter(|q| on(q.rect)).collect();
        let panes: Vec<_> = p.panes().iter().filter(|q| on(q.rect)).collect();
        let got = format!("{quads:?} {panes:?}").into_bytes();
        if !name.is_empty() {
            let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
            let ground = p.ground();
            r.render(&mut p, ground);
            r.read(|px| {
                let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                    for c in row[..px.width as usize * 4].chunks(4) {
                        out.extend_from_slice(&[c[2], c[1], c[0]]);
                    }
                }
                std::fs::create_dir_all("/tmp/rows").unwrap();
                std::fs::write(format!("/tmp/rows/{name}.ppm"), out).unwrap();
            });
        }
        got
    }

    #[test]
    fn a_deck_button_and_a_list_row_light_under_the_mouse() {
        use super::*;
        let play = |t| matches!(t, Target::Play(0));
        let dj: Draw = |p, s, w, h| {
            s.view = View::Dj;
            crate::sugar::paint(p, s, w, h)
        };
        let list: Draw = |p, s, _, _| {
            p.rect(0.0, 0.0, 600.0, 400.0, 0.0, 0xff10_1014);
            crate::listen::pages::row(
                p,
                s,
                Rect::new(20.0, 20.0, 400.0, 64.0),
                ("Song", "Singer", "3:10"),
                1,
                Target::ListenPick(0),
            );
            s.hits.push(Hit { rect: Rect::new(20.0, 20.0, 400.0, 64.0), target: Target::ListenPick(0) });
        };
        let row = |t| matches!(t, Target::ListenPick(0));
        let pics = std::env::var_os("ROWS_PICS").is_some();
        let n = |s: &'static str| if pics { s } else { "" };
        assert!(hovered_pixels(dj, play, false, "") == hovered_pixels(dj, play, false, ""), "drawn alike twice");
        assert!(hovered_pixels(list, row, false, "") == hovered_pixels(list, row, false, ""), "drawn alike twice");
        let lit = hovered_pixels(dj, play, false, "") != hovered_pixels(dj, play, true, n("play-lit"));
        assert!(lit, "the play button lights under the mouse");
        let lit = hovered_pixels(list, row, false, "") != hovered_pixels(list, row, true, n("row-lit"));
        assert!(lit, "a song's row lights under the mouse");
    }

    /// A state with a 60 s song on deck 0 and its moving waveform across the screen under the library.
    fn waving(playing: bool) -> super::State {
        use super::*;
        let (mut s, _) = looked(20);
        play_on(&mut s, 0, 0, 60);
        s.telemetry.decks[0].playing = playing;
        s.telemetry.decks[0].position = 44_100.0 * 20.0;
        s.library = Rect::new(0.0, 0.0, 800.0, 300.0);
        s.hits.push(Hit { rect: Rect::new(0.0, 300.0, 800.0, 100.0), target: Target::WaveDeck(0) });
        s.hits.push(Hit { rect: Rect::new(0.0, 400.0, 800.0, 20.0), target: Target::Overview(0) });
        s
    }

    #[test]
    fn a_wheel_on_a_stopped_waveform_moves_the_song() {
        let mut s = waving(false);
        s.wheel(400.0, 350.0, -44.0);
        let began = s.wave_glide[0].expect("a stopped deck glides").at;
        s.wave_step(began + std::time::Duration::from_secs_f64(super::WHEEL_GLIDE));
        let at = s.telemetry.decks[0].position;
        assert_eq!(at, 44_100.0 * 20.5, "a notch down goes half a second on with no grid");
        s.wheel_pixels = true;
        s.wheel(400.0, 350.0, 10.0);
        let back = at - 10.0 * s.wave_per_px(0);
        assert!((s.telemetry.decks[0].position - back).abs() < 1e-6, "a trackpad's pixels move the song by pixels");
    }

    #[test]
    fn quick_wheel_notches_glide_to_their_exact_sum_and_stop() {
        use super::*;
        let mut s = waving(false);
        s.decks[0].loaded.as_mut().unwrap().grid = Some(sugar_analysis::Grid { bpm: 128.0, first_beat: 0.0 });
        let beat = 60.0 * 44_100.0 / 128.0;
        let at = s.telemetry.decks[0].position;
        // Frames 15 ms apart, each notch landing just before one.
        let frame = std::time::Duration::from_millis(15);
        for _ in 0..5 {
            s.wheel(400.0, 350.0, -44.0);
            let began = s.wave_glide[0].expect("a stopped deck glides").at;
            s.wave_step(began + frame);
        }
        let mid = s.telemetry.decks[0].position;
        assert!(mid > at && mid < at + 5.0 * beat, "on its way, not there at once: {}", (mid - at) / beat);
        let began = s.wave_glide[0].expect("still gliding").at;
        let mut gone = std::time::Duration::ZERO;
        while s.wave_glide[0].is_some() && gone.as_secs_f64() < 1.0 {
            gone += std::time::Duration::from_millis(8);
            s.wave_step(began + gone);
        }
        assert!(gone.as_secs_f64() <= WHEEL_GLIDE + 0.01, "the glide ends by itself, soon: {gone:?}");
        assert_eq!(s.telemetry.decks[0].position, at + 5.0 * beat, "five notches are five beats exactly");
        s.tick();
        assert!(s.wave_glide[0].is_none() && s.telemetry.decks[0].position == at + 5.0 * beat);
        assert!(s.wave_coast[0].is_none() && !s.animating(), "nothing left to draw or send");
    }

    #[test]
    fn a_wheel_on_a_playing_waveform_bends_until_it_stops() {
        let mut s = waving(true);
        s.wheel(400.0, 350.0, -44.0);
        assert_eq!(s.telemetry.decks[0].position, 44_100.0 * 20.0, "the music does not jump");
        let pulled = s.wave_bend[0].expect("the tempo is pulled");
        s.wave_step(pulled + std::time::Duration::from_secs_f64(super::WHEEL_BEND_HOLD - 0.01));
        assert!(s.wave_bend[0].is_some(), "the pull holds a moment");
        s.wave_step(pulled + std::time::Duration::from_secs_f64(super::WHEEL_BEND_HOLD + 0.01));
        assert!(s.wave_bend[0].is_none(), "the pull ends by itself");
    }

    #[test]
    fn shift_wheel_seeks_a_playing_deck_and_ctrl_wheel_zooms() {
        let mut s = waving(true);
        s.wheel_mods.shift = true;
        s.wheel(400.0, 350.0, -44.0);
        assert_eq!(s.telemetry.decks[0].position, 44_100.0 * 20.5);
        s.wheel_mods = super::Mods { ctrl: true, ..Default::default() };
        s.wheel(400.0, 350.0, 44.0);
        assert_eq!(s.wave_zoom, super::WHEEL_ZOOM, "up zooms in");
        assert_eq!(s.telemetry.decks[0].position, 44_100.0 * 20.5, "around the playhead, which stays");
        for _ in 0..100 {
            s.wheel(400.0, 350.0, -44.0);
        }
        assert_eq!(s.wave_zoom, -super::WAVE_ZOOM_ENDS, "within its ends");
    }

    #[test]
    fn the_zoom_is_kept_once_the_wheel_rests_and_read_back_within_its_ends() {
        let mut s = waving(true);
        s.wheel_mods = super::Mods { ctrl: true, ..Default::default() };
        s.wheel(400.0, 350.0, 44.0);
        s.keep_zoom();
        assert_eq!(s.zoom_kept, 0.0, "a turning wheel writes nothing");
        s.wheel_last = None;
        s.keep_zoom();
        assert_eq!(s.zoom_kept, super::WHEEL_ZOOM);
        assert_eq!(super::zoom_read(&format!("{:.3}", s.wave_zoom)), super::WHEEL_ZOOM);
        assert_eq!(super::zoom_read("9"), super::WAVE_ZOOM_ENDS);
        assert_eq!(super::zoom_read("junk"), 0.0);
        assert_eq!(super::zoom_read("nan"), 0.0);
    }

    #[test]
    fn a_wheel_from_the_library_never_moves_a_deck() {
        let mut s = waving(false);
        s.wheel(400.0, 290.0, -44.0);
        s.wheel(400.0, 350.0, -44.0);
        assert_eq!(s.telemetry.decks[0].position, 44_100.0 * 20.0);
        assert!(s.scroll > 0.0, "the library took both steps");
    }

    #[test]
    fn the_overview_wheel_seeks_coarsely() {
        let mut s = waving(true);
        s.wheel(400.0, 410.0, -44.0);
        assert_eq!(s.telemetry.decks[0].position, 44_100.0 * (20.0 + 60.0 / super::OVERVIEW_STEPS));
    }

    #[test]
    fn a_drag_keeps_the_song_under_the_finger() {
        let mut s = waving(true);
        let per_px = s.wave_per_px(0);
        s.pointer_down(1, 400.0, 350.0);
        for x in [390.0, 370.0, 340.0, 300.0] {
            crate::clock::pass(std::time::Duration::from_millis(20));
            s.pointer_move(1, x, 350.0);
        }
        crate::clock::pass(std::time::Duration::from_millis(100));
        s.tick();
        s.pointer_up(1, 350.0);
        let want = 44_100.0 * 20.0 + 100.0 * per_px;
        assert!((s.telemetry.decks[0].position - want).abs() < 1e-6, "100 px left is 100 px on in the song");
        assert!(s.wave_coast[0].is_none(), "a slow let go does not coast");
    }

    #[test]
    fn a_flick_carries_on_and_settles() {
        let mut s = waving(false);
        s.pointer_down(1, 400.0, 350.0);
        for x in [380.0, 340.0, 280.0] {
            crate::clock::pass(std::time::Duration::from_millis(10));
            s.pointer_move(1, x, 350.0);
        }
        s.pointer_up(1, 350.0);
        let let_go = s.telemetry.decks[0].position;
        let mut now = s.wave_coast[0].expect("a quick let go carries on").at;
        for _ in 0..200 {
            now += std::time::Duration::from_millis(8);
            s.wave_step(now);
            if s.wave_coast[0].is_none() {
                break;
            }
        }
        assert!(s.wave_coast[0].is_none(), "and settles");
        assert!(s.telemetry.decks[0].position > let_go, "further on than where it was let go");
    }

    #[test]
    fn two_fingers_on_a_waveform_zoom_it_and_move_nothing() {
        let mut s = waving(true);
        let at = s.telemetry.decks[0].position;
        s.pointer_down(1, 350.0, 350.0);
        s.pointer_move(1, 340.0, 350.0);
        s.pointer_down(2, 440.0, 350.0);
        let held = s.telemetry.decks[0].position;
        for k in 1..=10 {
            let k = k as f32 * 5.0;
            s.pointer_move(1, 340.0 - k, 350.0);
            s.pointer_move(2, 440.0 + k, 350.0);
            assert_eq!(s.telemetry.decks[0].position, held, "the song stays put while two fingers zoom");
        }
        assert!((s.wave_zoom - 1.0).abs() < 1e-4, "twice the gap is one doubling closer, got {}", s.wave_zoom);
        s.keep_zoom();
        assert_eq!(s.zoom_kept, 0.0, "nothing is written while the fingers are down");
        s.pointer_up(2, 350.0);
        s.pointer_move(1, 100.0, 350.0);
        s.pointer_move(1, 50.0, 350.0);
        s.pointer_up(1, 350.0);
        assert_eq!(s.telemetry.decks[0].position, held, "the finger left behind moves nothing");
        assert!((held - at).abs() <= 10.0 * s.wave_per_px(0) * 2.0, "only the first finger's own drag moved it");
        s.keep_zoom();
        assert_eq!(s.zoom_kept, s.wave_zoom, "the zoom is kept once the fingers are off");
    }

    #[test]
    fn two_decks_dragged_at_once_each_follow_their_finger() {
        use super::*;
        let mut s = waving(false);
        play_on(&mut s, 1, 1, 60);
        s.telemetry.decks[1].playing = false;
        s.telemetry.decks[1].position = 44_100.0 * 30.0;
        s.hits.push(Hit { rect: Rect::new(0.0, 500.0, 800.0, 100.0), target: Target::WaveDeck(1) });
        let per_px = [s.wave_per_px(0), s.wave_per_px(1)];
        s.pointer_down(1, 400.0, 350.0);
        s.pointer_down(2, 400.0, 550.0);
        for k in 1..=5 {
            crate::clock::pass(std::time::Duration::from_millis(20));
            s.pointer_move(1, 400.0 - 20.0 * k as f32, 350.0);
            s.pointer_move(2, 400.0 + 10.0 * k as f32, 550.0);
        }
        crate::clock::pass(std::time::Duration::from_millis(100));
        s.pointer_up(1, 350.0);
        s.pointer_up(2, 550.0);
        assert!((s.telemetry.decks[0].position - (44_100.0 * 20.0 + 100.0 * per_px[0])).abs() < 1e-6);
        assert!((s.telemetry.decks[1].position - (44_100.0 * 30.0 - 50.0 * per_px[1])).abs() < 1e-6);
        assert_eq!(s.wave_zoom, 0.0, "fingers on two decks are no pinch");
    }

    #[test]
    fn a_trackpad_pinch_zooms_the_waveform_under_it() {
        let mut s = waving(true);
        s.pinch(400.0, 350.0, 1.0);
        assert!((s.wave_zoom - 1.0).abs() < 1e-6, "twice the size is one doubling");
        s.pinch(400.0, 50.0, 1.0);
        assert!((s.wave_zoom - 1.0).abs() < 1e-6, "a pinch away from the waveforms leaves them");
    }

    #[test]
    fn a_tap_on_a_waveform_moves_nothing_and_cues_stay_hit() {
        use super::*;
        let mut s = waving(true);
        s.hits.push(Hit { rect: Rect::new(500.0, 300.0, 12.0, 11.0), target: Target::Cue(0) });
        s.pointer_down(1, 400.0, 350.0);
        s.pointer_up(1, 350.0);
        assert_eq!(s.telemetry.decks[0].position, 44_100.0 * 20.0);
        assert!(s.wave_grab[0].is_none());
        assert_eq!(s.hit(505.0, 305.0), Some(Target::Cue(0)), "a mark drawn on top is hit before the wave");
    }

    /// Each stage's average time over ticks 50 to 350 of `s`, the deck playing on as frames go by.
    fn steady(s: &mut super::State) -> Vec<(&'static str, f64)> {
        let mut sums: Vec<(&'static str, f64)> = Vec::new();
        for n in 0..350 {
            s.telemetry.decks[0].position = 44_100.0 * (20.0 + f64::from(n) / 60.0);
            s.tick();
            if n < 50 {
                continue;
            }
            for (k, (stage, took)) in super::TOOK.with(|t| t.borrow().clone()).into_iter().enumerate() {
                if sums.len() <= k {
                    sums.push((stage, 0.0));
                }
                sums[k].1 += took.as_secs_f64() * 1e3 / 300.0;
            }
        }
        sums
    }

    #[test]
    #[ignore = "a measure, run by hand: cargo test --profile ci -- --ignored --nocapture steady_ticks"]
    fn steady_ticks_with_a_library_of_715() {
        use super::*;
        let dir = std::env::temp_dir().join(format!("djs-steady-{}", std::process::id()));
        let shown = shown_library(&dir, 715);
        let states = ["the library idle", "a song in the player", "a song in the player, the automix on its list"];
        for (what, engine) in states.iter().flat_map(|w| [(*w, false), (*w, true)]) {
            let mut s = launched(shown.clone(), Vec::new(), library::Column::Title, engine);
            s.tick();
            s.view = View::Lib;
            if what != "the library idle" {
                let first = SAMPLES.len();
                play_on(&mut s, 0, first + 3, 240);
            }
            if what.contains("automix") {
                s.queue = s.entries[SAMPLES.len() + 10..SAMPLES.len() + 40]
                    .iter()
                    .map(|e| (entry_key(e), vec![e.title.to_string(), e.artist.to_string()]))
                    .collect();
                s.auto = Some(Auto::new(true));
            }
            let stages = steady(&mut s);
            let all: f64 = stages.iter().map(|s| s.1).sum();
            eprintln!("{what}{}: a tick {:.4} ms", if engine { ", with the engine" } else { "" }, all);
            for (stage, ms) in stages {
                eprintln!("    {stage}: {ms:.4} ms");
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A state whose look has just listed `n` tracks, two of them played before and every genre known.
    #[test]
    fn the_key_order_goes_by_the_songs_maps() {
        use super::*;
        use djsugar_engine::key::Key;
        let mut s = State::new(None, |_| None, None, 48_000);
        let base = s.entries.len();
        // The first plays in A minor; then a clash, a fifth, and the same key, all mapped.
        for (i, tonic) in [9u8, 3, 4, 9].into_iter().enumerate() {
            let path = std::path::PathBuf::from(format!("/nowhere/mapped{i}.mp3"));
            let mut m = djsugar_engine::songmap::SongMap::guess(124.0, Some(Key { tonic, minor: true }), 200.0);
            m.guessed = false;
            m.energy = [50, 50, 50, 90][i];
            crate::prepare::map::put(&path, m);
            let e = library::file(path, &format!("Song {i}"), &format!("Artist {i}"), "Music");
            s.queue.push((entry_key(&e), Vec::new()));
            s.entries.push(e);
        }
        s.mix_order(4);
        let order: Vec<_> =
            s.queue.iter().map(|q| s.entries.iter().position(|e| key_of(e) == q.0).unwrap() - base).collect();
        // By key steps alone the same key comes next whatever its energy; by chemistry the fifth at the same
        // energy does.
        assert_eq!(order[..2], [0, 2]);
    }

    fn looked(n: usize) -> (super::State, [String; 2]) {
        use super::*;
        let found: Vec<Entry> = (0..n)
            .map(|i| library::file(format!("/nowhere/song{i}.mp3").into(), &format!("Song {i}"), "Singer", "Music"))
            .collect();
        let played = [entry_key(&found[5]), entry_key(&found[2])];
        let mut s = State::new(None, |_| None, None, 48_000);
        for key in &played {
            let (at, key) = (crate::plays::now(), key.clone());
            s.plays.add(crate::plays::Play { at, decks: false, key, title: String::new(), artist: String::new() });
        }
        s.genres = vec![("house".into(), found.iter().map(entry_key).collect())];
        s.jobs.0.send((Job::Scan(Some(found), false, OnDisk::new()), None)).unwrap();
        s.tick();
        (s, played)
    }

    /// Presses and lets go of a key, as the window hands them over.
    fn tap(s: &mut super::State, c: char) {
        s.key(super::Key::Char(c), super::Mods::default());
        s.key_up(super::Key::Char(c));
    }

    #[test]
    fn a_held_key_acts_once() {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.key(Key::Char('x'), Mods::default());
        s.key(Key::Char('x'), Mods::default());
        assert!(s.decks[0].pfl, "deck A's headphones on X, turned on once while the key repeats");
        s.key_up(Key::Char('x'));
        tap(&mut s, 'x');
        assert!(!s.decks[0].pfl);
        tap(&mut s, 'm');
        tap(&mut s, 'c');
        tap(&mut s, ',');
        assert!(s.decks[1].pfl && s.decks[0].kills[0] && s.decks[1].kills[0]);
        s.key(Key::F(5), Mods::default());
        s.key(Key::F(10), Mods::default());
        assert!(s.decks[0].key_lock && s.decks[1].key_lock, "key lock on F5 and F10");
    }

    #[test]
    fn typing_in_the_search_fires_no_deck_key() {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.search_focus = true;
        for c in "xmc,".chars() {
            tap(&mut s, c);
        }
        assert!(!s.decks[0].pfl && !s.decks[1].pfl && !s.decks[0].kills[0] && !s.decks[1].kills[0]);
        assert_eq!(s.query, "xmc,");
    }

    #[test]
    fn a_held_censor_ends_on_key_up_lost_focus_and_shift_let_go_first() {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.key(Key::Char('s'), Mods::default());
        assert!(s.decks[0].reverse && s.decks[0].slip, "censor plays backwards in slip while S is held");
        s.key_up(Key::Char('S'));
        assert!(!s.decks[0].reverse && !s.decks[0].slip && s.held_keys.is_empty());
        s.key(Key::Char('j'), Mods::default());
        s.key(Key::Char('u'), Mods::default());
        assert!(s.decks[1].reverse && s.held_keys.len() == 2);
        s.release_all();
        assert!(!s.decks[1].reverse && s.held_keys.is_empty(), "the window losing the keys ends them all");
        s.key(Key::Char('s'), Mods { shift: true, ..Mods::default() });
        s.key_up(Key::Char('s'));
        assert!(s.decks[0].reverse, "Shift+S turns reverse on and leaves it");
    }

    #[test]
    fn a_key_the_dj_set_before_still_wins() {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        // Saved under the earlier map: deck A's headphones moved to Q, which now ships as sync.
        s.binds = vec![('t', 'q')];
        tap(&mut s, 'q');
        assert!(s.decks[0].pfl);
        tap(&mut s, 'x');
        assert!(s.decks[0].pfl, "X, the headphones' new key, is not theirs while the DJ's own key holds them");
    }

    #[test]
    fn the_player_keys_act_on_the_player_and_not_a_deck() {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Lib;
        tap(&mut s, 'c');
        assert!(s.listen_words && !s.decks[0].kills[0], "C shows the lyrics in the player");
        tap(&mut s, 'x');
        assert!(!s.decks[0].pfl, "a deck key does nothing in the player");
        let loads: Vec<u64> = s.decks.iter().map(|d| d.load_number).collect();
        for c in 'a'..='z' {
            if !matches!(c, 'k' | 'j' | 'l' | 'c' | 'f') {
                tap(&mut s, c);
            }
        }
        let after: Vec<u64> = s.decks.iter().map(|d| d.load_number).collect();
        assert_eq!(loads, after, "no letter typed in the player loads a song");
        assert!(!s.decks.iter().any(|d| d.loading), "nor starts loading one");
        s.view = View::Dj;
        tap(&mut s, 'x');
        assert!(s.decks[0].pfl, "the DJ view keeps its deck keys");
    }

    #[test]
    fn the_keyboard_page_lists_every_key() {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.key(Key::Char('/'), Mods { shift: true, ..Mods::default() });
        assert_eq!(s.prefs, Some(usize::from(KEYS_PAGE)), "? opens the keys");
        s.key(Key::Escape, Mods::default());
        assert_eq!(s.prefs, None);
        s.key(Key::F(1), Mods::default());
        assert_eq!(s.prefs, Some(usize::from(KEYS_PAGE)), "and so does F1");
        let rows = crate::settings::page(usize::from(KEYS_PAGE), &[], 0, "", (&[], 0));
        let binds = rows.iter().filter(|r| matches!(r, crate::settings::Row::Bind(..))).count();
        let fixed = rows.iter().filter(|r| matches!(r, crate::settings::Row::Info(..))).count();
        let movable: usize = crate::settings::BINDS.iter().map(|g| g.1.len()).sum();
        let listed: usize = crate::settings::SHORTCUTS.iter().map(|g| g.1.len()).sum();
        assert_eq!((binds, fixed), (movable, listed));
        for g in crate::settings::BINDS {
            for k in g.1 {
                assert!(keymap(k.0).is_some(), "{k:?} does something");
            }
        }
    }

    #[test]
    fn a_look_lists_the_history_with_its_tracks() {
        use super::*;
        let (s, played) = looked(20);
        let listed: Vec<String> = s.history.iter().map(|&i| entry_key(&s.entries[i as usize])).collect();
        assert_eq!(listed, [played[1].clone(), played[0].clone()], "the last played first, in the same tick");
    }

    #[test]
    fn genres_all_known_leave_later_songs_to_be_asked_for() {
        let (s, _) = looked(20);
        assert!(!s.genres_asking, "nothing was asked, so nothing is awaited");
    }

    #[test]
    fn songs_from_the_net_are_taken_in_with_a_look_once_each() {
        use super::*;
        let dir = std::env::temp_dir().join(format!("djs-net-taken-{}", std::process::id()));
        let shown = shown_library(&dir, 200);
        let mut nets: Vec<(String, Vec<String>)> = (0..100)
            .map(|i| {
                let path = dir.join("net").join(format!("song{i}.m4a"));
                let _ = std::fs::create_dir_all(path.parent().unwrap());
                let _ = std::fs::write(&path, [0u8; 64]);
                (path.to_string_lossy().into_owned(), vec![format!("Song {i}"), "Singer".into(), "YouTube".into()])
            })
            .collect();
        // One of them is in the music folders too, and listed once.
        let both = shown[7].path().unwrap().to_string_lossy().into_owned();
        nets.push((both, vec!["Again".into(), "Singer".into(), "YouTube".into()]));
        let mut s = State::new(None, |_| None, None, 48_000);
        let checked = on_disk(&nets);
        s.streamed = nets;
        let before = s.entries.len();
        s.jobs.0.send((Job::Scan(Some(shown), false, checked), None)).unwrap();
        KEYS.with(|k| k.set(0));
        s.tick();
        let keys = KEYS.with(std::cell::Cell::get);
        assert_eq!(s.entries.len(), before + 200 + 100, "each track once");
        // Before, each streamed song made a key of every listed track: some 30 000 here.
        assert!(keys < 10 * (before + 301), "{keys} keys made for {} tracks", before + 301);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    #[ignore = "a measure, run by hand: cargo test --profile ci -- --ignored --nocapture first_ticks"]
    fn first_ticks_with_a_library_shown_from_the_last_look() {
        use super::*;
        let dir = std::env::temp_dir().join(format!("djs-first-ticks-{}", std::process::id()));
        let shown = shown_library(&dir, 715);
        for (i, e) in shown.iter().enumerate() {
            let key = (i % 13 != 0).then_some(sugar_analysis::Key { tonic: (i % 12) as u8, minor: i % 2 == 0 });
            let meta = library::Meta { bpm: 80.0 + (i * 37 % 90) as f32, key, secs: 120.0 + (i % 200) as f32 };
            library::meta_cache::put(e.path().unwrap(), meta);
        }
        // Songs fetched from the net, kept in the app's own files.
        let streamed: Vec<(String, Vec<String>)> = (0..300)
            .map(|i| {
                let path = dir.join("net").join(format!("song{i}.m4a"));
                let _ = std::fs::create_dir_all(path.parent().unwrap());
                let _ = std::fs::write(&path, [0u8; 64]);
                (
                    path.to_string_lossy().into_owned(),
                    vec![format!("Song {i}"), format!("Singer {}", i % 50), "YouTube".into()],
                )
            })
            .collect();
        use library::Column as C;
        for sort in [C::Index, C::Title, C::Artist, C::Bpm, C::Rating] {
            eprintln!("sorted by {sort:?}");
            for (n, stages) in first_ticks(shown.clone(), streamed.clone(), sort, 3).into_iter().enumerate() {
                let all: std::time::Duration = stages.iter().map(|s| s.1).sum();
                eprintln!("  tick {}: {:.2} ms", n + 1, all.as_secs_f64() * 1e3);
                for (stage, took) in stages.into_iter().filter(|s| s.1.as_micros() >= 100) {
                    eprintln!("    {stage}: {:.2} ms", took.as_secs_f64() * 1e3);
                }
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_tempo_glides_home_and_stays() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.decks[0].rate = 0.5;
        s.press(Target::RateHome(0), 0.0, 0.0);
        // The time is handed in: a slow runner's sleep would have taken the whole glide.
        let began = s.glide[0].expect("it glides").1;
        s.glide_rates(began + GLIDE / 2);
        let half = s.decks[0].rate;
        assert!(half > 0.0 && half < 0.5, "{half}");
        s.glide_rates(began + GLIDE + std::time::Duration::from_millis(50));
        assert!(s.at_home(0) && !s.animating());
    }

    #[test]
    fn a_controllers_moves_show_on_screen() {
        let mut s = State::new(None, |_| None, None, 48_000);
        let mut m = crate::bridge::Mixer::default();
        s.follow_mixer(m);
        let shown = (s.decks[1].volume, s.decks[1].knobs, s.crossfader);
        // Nothing moved: what the screen shows stays.
        s.follow_mixer(m);
        assert_eq!((s.decks[1].volume, s.decks[1].knobs, s.crossfader), shown);
        m.decks[1].volume = 0.25;
        m.decks[1].eq = [0.25, 1.0, 2.0];
        m.decks[1].filter = 0.8;
        m.decks[1].kills = [true, false, false];
        m.decks[1].key_lock = true;
        m.decks[1].looping = Some((100.0, 200.0));
        m.crossfader = -0.5;
        s.follow_mixer(m);
        let d = &s.decks[1];
        assert!((d.volume - 0.5).abs() < 1e-6);
        // Low, mid and high as the knobs show them, high first: each knob's gain is what the engine has.
        for (b, g) in [0.25, 1.0, 2.0].into_iter().enumerate() {
            assert!((knob_gain(d.knobs[2 - b]) - g).abs() < 1e-5, "{b}: {:?}", d.knobs);
        }
        assert!((d.knobs[3] - 0.8).abs() < 1e-6);
        assert!(d.kills[0] && d.key_lock);
        assert_eq!(d.loop_range, Some((100.0, 200.0)));
        assert!((s.crossfader + 0.5).abs() < 1e-6 || (s.crossfader - 0.5).abs() < 1e-6);
    }

    /// A set sank 8 to 10 dB within the hour: each mix's EQ cut, read back from the engine, became the deck's own,
    /// and the glide home went to it with low and high swapped. In Flow the knobs keep the listener's settings.
    #[test]
    fn flows_cuts_are_not_taken_for_the_decks_own() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.decks[1].knobs[..3].copy_from_slice(&[0.5, 0.5, 0.25]);
        // The low knob (last) down: the engine's low band (first) is the one cut.
        let own = s.own_eq(1);
        assert!(own[0] < 0.5 && (own[2] - 1.0).abs() < 1e-6, "{own:?}");
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        s.view = View::Lib;
        assert!(s.flow_on());
        let mut m = crate::bridge::Mixer::default();
        s.follow_mixer(m);
        let knobs = s.decks[1].knobs;
        m.decks[1].eq = [0.0, 1.0, 0.1];
        m.decks[1].filter = 0.2;
        m.decks[1].pregain = 0.3;
        s.follow_mixer(m);
        assert_eq!(s.decks[1].knobs, knobs);
        assert_eq!(s.own_eq(1), own);
    }

    /// A song went silent in a mix: a fader layer's dip, read back as the deck's own volume, was sent again on
    /// top of itself each frame down to nothing and handed back so at the end; a kill hand let go stayed on. A
    /// playing deck under Flow keeps the listener's own volume and kills whatever the engine shows mid-mix.
    #[test]
    fn a_deck_under_flow_is_never_left_silent_by_its_own_moves() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        s.view = View::Lib;
        let mut m = crate::bridge::Mixer::default();
        m.decks[1].volume = 1.0;
        s.follow_mixer(m);
        let own = s.decks[1].volume;
        assert!(own > 0.0);
        for dip in [0.3, 0.09, 0.0] {
            m.decks[1].volume = dip;
            m.decks[1].kills = [true, true, true];
            m.decks[1].reverse = true;
            s.follow_mixer(m);
            assert_eq!(s.decks[1].volume, own, "Flow's dip to {dip} is not the deck's own");
            assert_eq!(s.decks[1].kills, [false; 3]);
            assert!(!s.decks[1].reverse);
        }
        // Handed back at the mix's end: what is sent is the listener's own level, never silence.
        assert!(s.decks[1].volume * s.decks[1].volume > 0.0 && s.decks[1].kills != [true; 3]);
    }

    use super::quit_asks;

    /// A phone's player with its queue open and three songs asked for next, painted once.
    fn queue_open() -> (super::State, sugar_ui::Painter) {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Lib;
        s.listen.open = true;
        s.listen.queue = true;
        s.listen.up_next = (0..3).map(|i| crate::listen::Up::Track(format!("sample:{i}"))).collect();
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        for _ in 0..90 {
            paint(&mut s, &mut p);
        }
        (s, p)
    }

    fn paint(s: &mut super::State, p: &mut sugar_ui::Painter) {
        s.tick();
        p.begin(2.6);
        crate::sugar::paint(p, s, 1080.0 / 2.6, 2340.0 / 2.6);
    }

    /// The decks on a wide screen with the side panel open on `tab`, Automix's list and the Sidelist holding
    /// four tracks each, painted once.
    fn side_open(tab: u8) -> (super::State, sugar_ui::Painter) {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Dj;
        s.side_panel = true;
        s.side_tab = tab;
        s.queue = (0..4).map(|n| (format!("k{n}"), vec![format!("Song {n}"), "Artist".to_string()])).collect();
        s.sidelist = s.queue.clone();
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        wide(&mut s, &mut p);
        (s, p)
    }

    fn wide(s: &mut super::State, p: &mut sugar_ui::Painter) {
        s.tick();
        p.begin(1.0);
        crate::sugar::paint(p, s, 1920.0, 1080.0);
    }

    /// The middle of where `t` answers in the last frame.
    fn spot(s: &super::State, t: super::Target) -> (f32, f32) {
        let r = s.hits.iter().rev().find(|h| h.target == t).expect("laid out").rect;
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    fn dj_at(w: f32, h: f32) -> (super::State, sugar_ui::Painter) {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Dj;
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        s.tick();
        p.begin(1.0);
        crate::sugar::paint(&mut p, &mut s, w, h);
        (s, p)
    }

    fn frame(s: &mut super::State, p: &mut sugar_ui::Painter, w: f32, h: f32) {
        p.begin(1.0);
        crate::sugar::paint(p, s, w, h);
    }

    #[test]
    fn a_divider_dragged_gives_one_band_what_the_other_loses_and_is_kept() {
        use super::*;
        let (mut s, mut p) = dj_at(1920.0, 1080.0);
        let before = s.pane_heights(0);
        let (x, y) = spot(&s, Target::Pane(0, 1));
        s.pointer_down(1, x, y);
        for k in 1..=10 {
            s.pointer_move(1, x, y - 12.0 * k as f32);
            frame(&mut s, &mut p, 1920.0, 1080.0);
        }
        s.pointer_up(1, y - 120.0);
        let after = s.pane_heights(0);
        assert_eq!(before[1] - after[1], 120.0, "{before:?} {after:?}");
        assert_eq!(after[2] - before[2], 120.0);
        assert_eq!(after[0], before[0]);
        let kept = crate::sugar::panes::written(&s.splits, s.lists_width);
        let (splits, _) = crate::sugar::panes::read(&kept);
        assert_eq!(crate::sugar::panes::heights(&s.pane_rooms[0], splits[0]), after, "read back as it was");
    }

    #[test]
    fn a_band_dragged_shut_takes_no_layout_and_comes_back_from_its_handle() {
        use super::*;
        let (mut s, mut p) = dj_at(1920.0, 1080.0);
        assert!(s.hits.iter().any(|h| h.target == Target::Play(0)));
        let (x, y) = spot(&s, Target::Pane(0, 1));
        s.pointer_down(1, x, y);
        s.pointer_move(1, x, 0.0);
        s.pointer_up(1, 0.0);
        s.last_press = None;
        frame(&mut s, &mut p, 1920.0, 1080.0);
        let h = s.pane_heights(0);
        assert_eq!((h[0], h[1]), (0.0, 0.0), "pushed to the top, the decks and the waveforms are gone: {h:?}");
        assert!(!s.hits.iter().any(|h| matches!(h.target, Target::Play(_) | Target::Overview(_))), "nothing laid out");
        // Both handles sit at the top: the lower one brings the decks back.
        let (x, y) = spot(&s, Target::Pane(0, 1));
        s.pointer_down(2, x, y);
        s.pointer_move(2, x, y + 300.0);
        s.pointer_up(2, y + 300.0);
        frame(&mut s, &mut p, 1920.0, 1080.0);
        assert_eq!(s.pane_heights(0)[1], 300.0);
        assert!(s.hits.iter().any(|h| h.target == Target::Play(0)), "the decks are back");
    }

    #[test]
    fn a_double_click_on_a_divider_puts_the_split_back() {
        use super::*;
        let (mut s, mut p) = dj_at(1280.0, 720.0);
        let start = s.pane_heights(0);
        let (x, y) = spot(&s, Target::Pane(0, 0));
        s.pointer_down(1, x, y);
        s.pointer_move(1, x, y + 60.0);
        s.pointer_up(1, y + 60.0);
        s.last_press = None;
        frame(&mut s, &mut p, 1280.0, 720.0);
        assert_ne!(s.pane_heights(0), start);
        let (x, y) = spot(&s, Target::Pane(0, 0));
        for _ in 0..2 {
            s.pointer_down(1, x, y);
            s.pointer_up(1, y);
        }
        assert_eq!(s.splits[0], None);
        assert_eq!(s.pane_heights(0), start);
    }

    #[test]
    fn the_lying_players_seam_drags_and_both_sides_keep_their_targets() {
        use super::*;
        let (w, h) = (890.0, 415.0);
        let (mut s, mut p) = dj_at(w, h);
        s.view = View::Lib;
        frame(&mut s, &mut p, w, h);
        frame(&mut s, &mut p, w, h);
        let (x, y) = spot(&s, Target::ListenSeam);
        s.pointer_down(1, x, y);
        s.pointer_move(1, x - 5000.0, y);
        frame(&mut s, &mut p, w, h);
        s.pointer_up(1, y);
        frame(&mut s, &mut p, w, h);
        let (narrow, _) = spot(&s, Target::ListenSeam);
        assert!((narrow - w * 0.3).abs() < 1.0, "the player is down to its least: {narrow}");
        for t in [Target::ListenSeam, Target::ListenTab(LISTEN_HOME)] {
            let r = s.hits.iter().rev().find(|h| h.target == t).expect("laid out").rect;
            assert!(r.w >= 24.0 && r.h >= 24.0, "{t:?} still takes a finger: {r:?}");
        }
        s.last_press = None;
        for _ in 0..2 {
            s.pointer_down(1, narrow, y);
            s.pointer_up(1, y);
        }
        frame(&mut s, &mut p, w, h);
        assert!(spot(&s, Target::ListenSeam).0 > narrow + 20.0, "pressed twice it goes back");
    }

    #[test]
    fn the_sidebar_edge_drags_shuts_and_resets() {
        use super::*;
        let (mut s, mut p) = dj_at(1920.0, 1080.0);
        let (x, y) = spot(&s, Target::ListsEdge);
        let start = s.lists_room.1;
        s.pointer_down(1, x, y);
        s.pointer_move(1, x + 100.0, y);
        s.pointer_up(1, y);
        assert_eq!(s.lists_width, Some(start + 100.0));
        s.last_press = None;
        frame(&mut s, &mut p, 1920.0, 1080.0);
        let (x, y) = spot(&s, Target::ListsEdge);
        s.pointer_down(1, x, y);
        s.pointer_move(1, x - 5000.0, y);
        s.pointer_up(1, y);
        assert!(s.lists_hidden, "dragged past its least the sidebar shuts");
        s.last_press = None;
        frame(&mut s, &mut p, 1920.0, 1080.0);
        let (x, y) = spot(&s, Target::ListsEdge);
        s.pointer_down(1, x, y);
        s.pointer_move(1, x + 5000.0, y);
        s.pointer_up(1, y);
        assert_eq!(s.lists_width, Some(s.lists_room.0), "and opens to its most");
        s.last_press = None;
        frame(&mut s, &mut p, 1920.0, 1080.0);
        let (x, y) = spot(&s, Target::ListsEdge);
        for _ in 0..2 {
            s.pointer_down(1, x, y);
            s.pointer_up(1, y);
        }
        assert_eq!((s.lists_width, s.lists_hidden), (None, false));
    }

    #[test]
    fn the_bands_tile_the_view_at_every_size_with_any_band_gone() {
        use super::*;
        for (w, h) in [(1920.0, 1080.0), (1280.0, 720.0), (2560.0, 1440.0), (800.0, 600.0)] {
            let (mut s, mut p) = dj_at(w, h);
            let shape =
                (0..crate::sugar::panes::SHAPES).find(|&n| s.pane_rooms[n].total > 0.0).expect("a shape laid out");
            for mask in 0..8u8 {
                let mut sh = [0.25, 0.35, 0.4];
                for (n, v) in sh.iter_mut().enumerate() {
                    if mask & (1 << n) != 0 {
                        *v = 0.0;
                    }
                }
                s.splits[shape] = (mask != 7).then_some(sh);
                frame(&mut s, &mut p, w, h);
                let hs = s.pane_heights(shape);
                assert!((hs.iter().sum::<f32>() - s.pane_rooms[shape].total).abs() < 0.01, "{w}x{h} {mask} {hs:?}");
                let strips: Vec<_> = s.hits.iter().filter(|h| matches!(h.target, Target::Pane(..))).collect();
                assert_eq!(strips.len(), 2, "both dividers answer at {w}x{h} with mask {mask}");
            }
        }
    }

    #[test]
    fn a_frame_dragging_costs_what_a_still_one_does() {
        use super::*;
        let (mut s, mut p) = dj_at(1920.0, 1080.0);
        frame(&mut s, &mut p, 1920.0, 1080.0);
        let still = (p.quads().len(), p.glyphs().len(), s.hits.len());
        let (x, y) = spot(&s, Target::Pane(0, 1));
        s.pointer_down(1, x, y);
        let mut most = still;
        for k in 1..=20 {
            s.pointer_move(1, x, y + k as f32);
            frame(&mut s, &mut p, 1920.0, 1080.0);
            let now = (p.quads().len(), p.glyphs().len(), s.hits.len());
            most = (most.0.max(now.0), most.1.max(now.1), most.2.max(now.2));
        }
        s.pointer_up(1, y + 20.0);
        println!("still (quads, glyphs, hits) {still:?}, most while dragging {most:?}");
        assert!(most.0 <= still.0 + 8 && most.1 <= still.1 + 8, "{still:?} against {most:?}");
    }

    /// The DJ view with a 60 s song at 128 BPM playing on deck A, 20 s in.
    fn dj_playing() -> (super::State, sugar_ui::Painter) {
        let (mut s, p) = dj_at(1920.0, 1080.0);
        play_on(&mut s, 0, 0, 60);
        s.decks[0].loaded.as_mut().unwrap().grid = Some(sugar_analysis::Grid { bpm: 128.0, first_beat: 0.0 });
        s.telemetry.decks[0].position = 44_100.0 * 20.0;
        (s, p)
    }

    /// What a painted frame costs: its quads, glyphs and hits.
    fn cost(s: &mut super::State, p: &mut sugar_ui::Painter) -> [usize; 3] {
        frame(s, p, 1920.0, 1080.0);
        [p.quads().len(), p.glyphs().len(), s.hits.len()]
    }

    fn most(a: [usize; 3], b: [usize; 3]) -> [usize; 3] {
        std::array::from_fn(|n| a[n].max(b[n]))
    }

    #[test]
    fn a_frame_under_the_hand_costs_what_an_untouched_one_does() {
        use super::*;
        let (mut s, mut p) = dj_playing();
        let mut still = [0; 3];
        for k in 0..8 {
            s.telemetry.decks[0].position += 44_100.0 / 60.0 * k as f64;
            still = most(still, cost(&mut s, &mut p));
        }
        let (x, y) = spot(&s, Target::WaveDeck(0));
        let mut dragged = [0; 3];
        s.pointer_down(1, x, y);
        for k in 1..=20 {
            s.pointer_move(1, x - 7.0 * k as f32, y);
            dragged = most(dragged, cost(&mut s, &mut p));
        }
        s.pointer_up(1, y);
        let mut bent = [0; 3];
        for _ in 0..5 {
            s.wheel(x, y, -44.0);
            bent = most(bent, cost(&mut s, &mut p));
        }
        let mut zooming = [0; 3];
        s.wheel_mods = Mods { ctrl: true, ..Default::default() };
        for _ in 0..4 {
            s.wheel(x, y, 44.0);
            zooming = most(zooming, cost(&mut s, &mut p));
        }
        s.wheel_mods = Mods::default();
        let zoomed = cost(&mut s, &mut p);
        println!("untouched {still:?} drag {dragged:?} bend {bent:?} zooming in {zooming:?} still there {zoomed:?}");
        // A little: a beat line and its bar number can come into view at either edge as the song moves.
        let little = |a: [usize; 3], b: [usize; 3]| a[0] <= b[0] + 4 && a[1] <= b[1] + 4 && a[2] == b[2];
        assert!(little(dragged, still), "a drag {dragged:?} against {still:?}");
        assert!(little(bent, still), "a bend {bent:?} against {still:?}");
        assert!(little(zooming, most(still, zoomed)), "a zoom {zooming:?} against {still:?} and {zoomed:?}");
    }

    #[test]
    fn four_waveforms_at_their_least_draw_a_column_a_pixel_inside_their_bands() {
        use super::*;
        let (mut s, mut p) = dj_playing();
        s.settings.set(crate::settings::Opt::FourDecks, 1);
        for d in 1..4 {
            play_on(&mut s, d, 0, 60);
            s.telemetry.decks[d].position = 44_100.0 * 20.0;
        }
        let shape = (0..crate::sugar::panes::SHAPES).find(|&n| s.pane_rooms[n].total > 0.0).expect("a shape laid out");
        cost(&mut s, &mut p);
        let total = s.pane_rooms[shape].total;
        s.splits[shape] = Some([4.0 * 34.0 / total, 0.3, 1.0 - 0.3 - 4.0 * 34.0 / total]);
        cost(&mut s, &mut p);
        cost(&mut s, &mut p);
        let bands: Vec<Rect> =
            (0..4).map(|d| s.hits.iter().find(|h| h.target == Target::WaveDeck(d)).expect("all four").rect).collect();
        let stacks: Vec<_> = p.quads().iter().filter(|q| q.radial == -6.0).collect();
        println!("bands {:?}, {} columns", bands.iter().map(|b| b.h).collect::<Vec<_>>(), stacks.len());
        let width: f32 = bands.iter().map(|b| b.w).sum();
        assert!(stacks.len() as f32 <= width, "no column drawn twice or off its band");
        for q in &stacks {
            let [x, y, w, h] = q.rect;
            let fits = |b: &Rect| x >= b.x && x + w <= b.x + b.w + 0.5 && y >= b.y - 0.5 && y + h <= b.y + b.h + 0.5;
            assert!(bands.iter().any(fits), "a column {:?} spills out of its band", q.rect);
        }
        assert!(bands.iter().all(|b| b.h >= 30.0), "each band keeps its height: {bands:?}");
    }

    /// Draws the DJ view at a few splits on the software GPU, as PPM pictures in `shots/` for a person to look at.
    #[test]
    #[ignore = "draws on a GPU and writes pictures"]
    fn pictures_of_the_dj_views_splits() {
        use super::*;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shots");
        std::fs::create_dir_all(&dir).unwrap();
        let cases = [
            ("default", None, None, (1920.0, 1080.0, 1.0)),
            ("library-tall", Some([0.1, 0.22, 0.68]), None, (1920.0, 1080.0, 1.0)),
            ("waves-gone", Some([0.0, 0.4, 0.6]), None, (1920.0, 1080.0, 1.0)),
            ("decks-only", Some([0.0, 1.0, 0.0]), None, (1920.0, 1080.0, 1.0)),
            ("decks-slim", Some([0.25, 0.13, 0.62]), None, (1920.0, 1080.0, 1.0)),
            ("sidebar-wide", None, Some(480.0), (1920.0, 1080.0, 1.0)),
            ("sidebar-narrow", None, Some(150.0), (1920.0, 1080.0, 1.0)),
        ];
        for (name, split, lists, (w, h, scale)) in cases {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = View::Dj;
            s.lists_width = lists;
            let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
            let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
            for _ in 0..3 {
                s.tick();
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
                let shape = (0..crate::sugar::panes::SHAPES).find(|&n| s.pane_rooms[n].total > 0.0).unwrap_or(0);
                s.splits[shape] = split;
            }
            let ground = p.ground();
            r.render(&mut p, ground);
            r.read(|px| {
                let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                    for b in row[..px.width as usize * 4].chunks(4) {
                        out.extend_from_slice(&[b[2], b[1], b[0]]);
                    }
                }
                std::fs::write(dir.join(format!("{name}.ppm")), out).unwrap();
            });
        }
    }

    /// A mix with a tracklist in the player and the DJ view, upright, lying and on a desk.
    #[test]
    #[ignore = "draws on a GPU and writes pictures"]
    fn pictures_of_a_mix_naming_its_song() {
        use super::*;
        use sugar_net::youtube::Segment;
        let dir = std::path::Path::new("/tmp/mix");
        std::fs::create_dir_all(dir).unwrap();
        let rate = 48_000;
        let frames: Box<[[f32; 2]]> = (0..rate as usize * 30)
            .map(|i| [((i as f32) * 0.05).sin() * 0.3, ((i as f32) * 0.05).sin() * 0.3])
            .collect();
        let t = Track::new(rate, frames);
        let file = std::path::PathBuf::from("/nowhere/Night Mix [abcdefghijk].m4a");
        let seg = |start_s, artist: &str, title: &str| Segment { start_s, artist: artist.into(), title: title.into() };
        crate::mix::know(
            &file,
            vec![seg(0, "First Artist", "Opening"), seg(10, "Second Artist", "Middle Song"), seg(20, "", "Closer")],
        );
        for (name, view, (w, h, scale)) in [
            ("listen-upright", View::Lib, (1080.0, 2316.0, 2.6)),
            ("listen-lying", View::Lib, (2316.0, 1080.0, 2.6)),
            ("dj-lying", View::Dj, (2316.0, 1080.0, 2.6)),
            ("dj-desk", View::Dj, (1920.0, 1080.0, 1.0)),
            ("listen-desk", View::Lib, (1920.0, 1080.0, 1.0)),
            ("mini-upright", View::Lib, (1080.0, 2316.0, 2.6)),
            ("mini-lying", View::Lib, (2316.0, 1080.0, 2.6)),
            ("stream-lying", View::Stream, (2316.0, 1080.0, 2.6)),
        ] {
            let mut s = State::new(None, |_| None, None, 48_000);
            s.view = view;
            s.listen.open = view == View::Lib && !name.starts_with("mini");
            s.decks[0].loaded = Some(Loaded {
                entry: crate::library::file(file.clone(), "Night Mix", "Some DJ", ""),
                frames: t.frames.len(),
                rate,
                level: None,
                sounding: (0, t.frames.len()),
                sound: None,
                overview: peaks(&t, OVERVIEW, 0),
                detail: bands(&t, DETAIL_FRAMES),
                grid: sugar_analysis::grid(rate, &t.frames),
                key: None,
                lyrics: crate::lyrics::Lyrics::default(),
                art: None,
                big: None,
                skips: Vec::new(),
                phrases: Vec::new(),
                structure: None,
            });
            s.telemetry.decks[0].position = f64::from(rate) * 12.0;
            let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
            let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
            for _ in 0..3 {
                s.tick();
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
            }
            let ground = p.ground();
            r.render(&mut p, ground);
            r.read(|px| {
                let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                    for b in row[..px.width as usize * 4].chunks(4) {
                        out.extend_from_slice(&[b[2], b[1], b[0]]);
                    }
                }
                std::fs::write(dir.join(format!("{name}.ppm")), out).unwrap();
            });
        }
    }

    /// The bars of the player and Games on an upright phone at 1.18, and 2.36 as its player is drawn.
    #[test]
    #[ignore = "draws on a GPU and writes pictures"]
    fn pictures_of_the_bars_at_the_phones_scale() {
        use super::*;
        let dir = std::path::Path::new("/tmp/sharp");
        std::fs::create_dir_all(dir).unwrap();
        for (view, name) in [(View::Lib, "player"), (View::Games, "games")] {
            for scale in [1.18f32, 2.36] {
                let (w, h) = (1080.0, 2316.0);
                let mut s = State::new(None, |_| None, None, 48_000);
                s.view = view;
                let mut p =
                    sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
                let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
                for _ in 0..3 {
                    s.tick();
                    p.begin(scale);
                    crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
                }
                let ground = p.ground();
                r.render(&mut p, ground);
                r.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for b in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[b[2], b[1], b[0]]);
                        }
                    }
                    std::fs::write(dir.join(format!("{name}-{scale}.ppm")), out).unwrap();
                });
            }
        }
    }

    #[test]
    fn a_deck_whose_song_is_still_decoding_paints_in_every_dj_layout() {
        use super::*;
        let sizes = [(1920.0, 1080.0, 1.0), (2316.0, 1080.0, 2.6), (900.0, 600.0, 1.0)];
        for (w, h, scale) in sizes {
            for view in [View::Dj, View::Wave] {
                let mut s = State::new(None, |_| None, None, 48_000);
                s.view = view;
                let mut p =
                    sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
                play_on(&mut s, 0, 0, 3);
                play_on(&mut s, 1, 1, 3);
                for frame in 0..3 {
                    // The second frame finds deck 0's song swapped for one with nothing looked through yet.
                    if frame == 1 {
                        let mut bare = song_of(&s, 2, 0);
                        (bare.overview, bare.detail) = (Box::default(), Box::default());
                        s.decks[0].loaded = Some(bare);
                        s.decks[1].loaded.as_mut().unwrap().overview = Box::default();
                    }
                    s.tick();
                    p.begin(scale);
                    crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
                }
            }
        }
    }

    #[test]
    #[ignore = "writes pictures to look at"]
    fn pictures_of_the_decks_pane_made_small() {
        use super::*;
        let dir = std::path::Path::new("/tmp/decks-small");
        std::fs::create_dir_all(dir).unwrap();
        let shapes =
            [("lying", 2316.0, 1080.0, 1.15), ("lying-classic", 2316.0, 1080.0, 2.6), ("laptop", 1920.0, 1080.0, 1.0)];
        for (shape_name, w, h, scale) in shapes {
            for tall in [44.0, 56.0, 72.0, 90.0, 110.0, 140.0, 170.0, 200.0, 240.0] {
                let mut s = State::new(None, |_| None, None, 48_000);
                s.view = View::Dj;
                play_on(&mut s, 0, 0, 200);
                play_on(&mut s, 1, 1, 200);
                let mut p =
                    sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
                let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
                for _ in 0..3 {
                    s.tick();
                    p.begin(scale);
                    crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
                    let shape = (0..crate::sugar::panes::SHAPES).find(|&n| s.pane_rooms[n].total > 0.0).unwrap_or(0);
                    let total = s.pane_rooms[shape].total;
                    let waves = s.pane_rooms[shape].default[0] / total;
                    let decks = tall / total;
                    s.splits[shape] = Some([waves, decks, 1.0 - waves - decks]);
                }
                let ground = p.ground();
                r.render(&mut p, ground);
                r.read(|px| {
                    let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                    for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                        for b in row[..px.width as usize * 4].chunks(4) {
                            out.extend_from_slice(&[b[2], b[1], b[0]]);
                        }
                    }
                    std::fs::write(dir.join(format!("{shape_name}-{tall}.ppm")), out).unwrap();
                });
            }
        }
    }

    #[test]
    #[ignore = "prints what the DJ view's first frames make"]
    fn what_the_first_frames_of_the_dj_view_make() {
        use super::*;
        let (w, h, scale) = (2316.0, 1080.0, 2.6);
        let mut s = State::new(None, |_| None, None, 48_000);
        play_on(&mut s, 0, 0, 200);
        play_on(&mut s, 1, 1, 200);
        s.view = View::Lib;
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
        let frame = |s: &mut State, p: &mut sugar_ui::Painter, r: &mut sugar_ui::Renderer<'_>| {
            s.tick();
            p.begin(scale);
            crate::sugar::paint(p, s, w / scale, h / scale);
            let ground = p.ground();
            let spent = r.render(p, ground);
            let made = r.notes().len();
            let work = r.work();
            let atlas = p.glyphs().len();
            (spent.drawn_up.as_micros(), made, work.bytes, work.draws, work.bound, atlas)
        };
        for _ in 0..20 {
            frame(&mut s, &mut p, &mut r);
        }
        s.view = View::Dj;
        for n in 0..5 {
            let (us, made, bytes, draws, bound, glyphs) = frame(&mut s, &mut p, &mut r);
            println!(
                "frame {n}: {us} us drawn up, {made} pipelines, {bytes} bytes sent, {draws} draws, {bound} bind groups, \
                 {glyphs} glyphs laid"
            );
        }
    }

    fn keys(list: &[(String, Vec<String>)]) -> String {
        list.iter().map(|q| q.0.as_str()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn the_side_panels_edge_drags_its_width_within_its_clamps_and_it_is_kept() {
        use super::*;
        let (mut s, mut p) = side_open(0);
        let start = s.side_room.1;
        let (x, y) = middle(&s, Target::SideEdge);
        s.pointer_down(1, x, y);
        s.pointer_move(1, x - 100.0, y);
        assert!(s.animating(), "the pacer runs at full rate while dragging");
        s.pointer_up(1, y);
        assert_eq!(s.side_width, Some(start + 100.0), "dragged left it widens");
        wide(&mut s, &mut p);
        let (x2, _) = middle(&s, Target::SideEdge);
        assert!((x2 - (x - 100.0)).abs() < 1.0, "the edge follows, the library beside it reflows");
        s.last_press = None;
        let (x, y) = middle(&s, Target::SideEdge);
        s.pointer_down(1, x, y);
        s.pointer_move(1, x + 5000.0, y);
        s.pointer_up(1, y);
        assert_eq!(s.side_width, Some(crate::sugar::panes::SIDE_LEAST), "no narrower than its least");
        s.last_press = None;
        wide(&mut s, &mut p);
        let (x, y) = middle(&s, Target::SideEdge);
        s.pointer_down(1, x, y);
        s.pointer_move(1, x - 5000.0, y);
        s.pointer_up(1, y);
        assert_eq!(s.side_width, Some(s.side_room.0 * 0.5), "no wider than half");
        let mut text = crate::sugar::panes::written(&s.splits, s.lists_width);
        text += &crate::sugar::panes::side_written(s.side_width);
        assert_eq!(crate::sugar::panes::side_read(&text), Some((s.side_room.0 * 0.5).round()), "kept for the next run");
        assert_eq!(crate::sugar::panes::read(&text).1, s.lists_width, "the sidebar's width reads back as before");
    }

    #[test]
    fn remove_all_shows_only_with_songs_on_automixs_list() {
        use super::*;
        let (mut s, mut p) = side_open(0);
        assert!(s.rect_of(Target::QueueRemoveAll).is_some(), "shown with songs");
        s.queue.clear();
        wide(&mut s, &mut p);
        assert!(s.rect_of(Target::QueueRemoveAll).is_none(), "hidden when empty");
    }

    #[test]
    fn remove_all_with_automix_off_empties_the_list_and_stops_no_deck() {
        use super::*;
        let (mut s, mut p) = side_open(0);
        s.mix_held[0] = Some("k1".into());
        s.telemetry.decks[0].playing = true;
        let (x, y) = middle(&s, Target::QueueRemoveAll);
        s.pointer_down(1, x, y);
        s.pointer_up(1, y);
        wide(&mut s, &mut p);
        assert!(s.queue.is_empty(), "all gone");
        assert!(s.telemetry.decks[0].playing, "the deck plays on");
        assert_eq!(s.mix_held[0].as_deref(), Some("k1"), "the deck keeps its song");
    }

    #[test]
    fn remove_all_with_automix_on_keeps_the_song_playing_and_undo_brings_the_order_back() {
        use super::*;
        let (mut s, mut p) = side_open(0);
        s.auto = Some(Auto::new(false));
        s.mix_held = [Some("k2".into()), Some("k3".into())];
        s.telemetry.decks[0].playing = true;
        wide(&mut s, &mut p);
        let (x, y) = middle(&s, Target::QueueRemoveAll);
        s.pointer_down(1, x, y);
        s.pointer_up(1, y);
        wide(&mut s, &mut p);
        assert_eq!(keys(&s.queue), "k2", "only the song playing stays");
        assert!(s.auto.is_some() && s.telemetry.decks[0].playing, "playback goes on");
        assert_eq!(s.mix_held[0].as_deref(), Some("k2"));
        let (x, y) = middle(&s, Target::QueueUndo);
        s.pointer_down(1, x, y);
        s.pointer_up(1, y);
        wide(&mut s, &mut p);
        assert_eq!(keys(&s.queue), "k0 k1 k2 k3", "undo puts it back in order");
        assert!(s.telemetry.decks[0].playing);
    }

    #[test]
    fn the_cross_takes_a_row_off_automixs_list_and_the_sidelist() {
        use super::*;
        for (tab, off) in [(0, Target::QueueRemove(1)), (4, Target::SideRemove(1))] {
            let (mut s, mut p) = side_open(tab);
            let (x, y) = middle(&s, off);
            // A finger lands beside the cross as often as on it.
            s.pointer_down(1, x + 12.0, y + 14.0);
            s.pointer_up(1, y + 14.0);
            wide(&mut s, &mut p);
            assert_eq!(keys(if tab == 0 { &s.queue } else { &s.sidelist }), "k0 k2 k3", "tab {tab}");
        }
    }

    #[test]
    fn a_row_of_automixs_list_or_the_sidelist_dragged_lands_where_it_is_let_go() {
        use super::*;
        for (tab, row) in [(0, Target::QueueRow as fn(usize) -> Target), (4, Target::SideRow)] {
            let (mut s, mut p) = side_open(tab);
            let (x, y) = (s.rect_of(row(0)).unwrap().x + 40.0, middle(&s, row(0)).1);
            let to = middle(&s, row(2)).1;
            s.pointer_down(1, x, y);
            for k in 1..=10 {
                s.pointer_move(1, x, y + (to - y) * k as f32 / 10.0);
                wide(&mut s, &mut p);
            }
            s.pointer_up(1, to);
            assert_eq!(keys(if tab == 0 { &s.queue } else { &s.sidelist }), "k1 k2 k0 k3", "tab {tab}");
        }
    }

    #[test]
    fn auto_pick_goes_on_when_the_list_runs_out_and_is_off_unasked() {
        use super::*;
        let (mut s, mut p) = side_open(0);
        let entry = |n: usize| crate::library::file(format!("/t{n}.mp3").into(), &format!("T{n}"), "A", "");
        s.entries = (0..6).map(entry).collect();
        s.meta = vec![None; 6];
        s.queue.clear();
        assert_eq!(s.mix_pick(0), None, "off by default");
        let (x, y) = middle(&s, Target::Cycle(crate::settings::Opt::MixPick));
        s.pointer_down(1, x, y);
        s.pointer_up(1, y);
        wide(&mut s, &mut p);
        let mut a = Auto::new(true);
        let mut picked = Vec::new();
        for n in 0..5 {
            picked.extend(s.auto_next(&mut a, n % 2));
            assert_eq!(s.queue.len(), 1, "the one picked is put on the list");
            // It plays, and leaves the list.
            s.queue.clear();
        }
        assert_eq!(picked.len(), 5, "one each time it is asked");
        let mut once = picked.clone();
        once.sort_unstable();
        once.dedup();
        assert!(once.len() >= 3, "none comes straight back: {picked:?}");
    }

    #[test]
    fn an_idle_screen_draws_the_same_frame_twice() {
        use super::*;
        // The player's bubbles drift by themselves and Prepare's home slowly; every other view, and Prepare
        // under Calm, stands still when nothing plays.
        let idle = |view: View, calm: bool| {
            let (mut s, mut p) = side_open(0);
            s.view = view;
            s.settings.set(crate::settings::Opt::Calm, u8::from(calm));
            wide(&mut s, &mut p);
            wide(&mut s, &mut p);
            let a = p.fingerprint(0);
            s.tick();
            wide(&mut s, &mut p);
            (s, a == p.fingerprint(0))
        };
        for view in View::ALL.into_iter().filter(|&v| v != View::Lib && v != View::Prepare) {
            assert!(idle(view, false).1, "{view:?}");
        }
        let (s, still) = idle(View::Prepare, true);
        assert!(still && !s.animating(), "Prepare under Calm holds its frame");
        assert_eq!(s.pace().uncapped().0, std::time::Duration::from_millis(100), "and rests");
        let (s, still) = idle(View::Prepare, false);
        assert!(!still && s.animating(), "the quiet home drifts on");
        assert_eq!(s.pace().uncapped(), (HOME_DRIFT, "the home's slow drift"), "at the slow rate, not every refresh");
    }

    #[test]
    fn a_row_carried_past_its_lists_end_steps_the_list_to_drop_it_on_a_page_not_showing() {
        use super::*;
        for (tab, row) in [(0, Target::QueueRow as fn(usize) -> Target), (4, Target::SideRow)] {
            let (mut s, mut p) = side_open(tab);
            let long: Vec<_> = (0..60).map(|n| (format!("k{n}"), vec![format!("Song {n}")])).collect();
            (s.queue, s.sidelist) = (long.clone(), long);
            wide(&mut s, &mut p);
            let shown = (0..).take_while(|&n| s.rect_of(row(n)).is_some()).count();
            let (x, y) = (s.rect_of(row(0)).unwrap().x + 40.0, middle(&s, row(0)).1);
            let last = s.rect_of(row(shown - 1)).unwrap();
            let past = last.y + last.h + 12.0;
            s.pointer_down(1, x, y);
            for k in 1..=8 {
                s.pointer_move(1, x, y + (past - y) * k as f32 / 8.0);
                wide(&mut s, &mut p);
            }
            for _ in 0..4 {
                // A quarter of a second gone by, without waiting it out.
                s.list_edge = s.list_edge.map(|t| t - std::time::Duration::from_millis(260));
                s.tick();
                wide(&mut s, &mut p);
            }
            let top = s.side_top[usize::from(tab != 0)];
            assert!(top >= 3, "tab {tab}: the list stepped on under the carried row ({top})");
            assert!(s.rect_of(row(0)).is_none(), "tab {tab}: its first page is gone");
            // Dropped on the middle of the page now showing.
            let to = middle(&s, row(top + 2)).1;
            s.pointer_move(1, x, to);
            wide(&mut s, &mut p);
            s.pointer_up(1, to);
            let list = if tab == 0 { &s.queue } else { &s.sidelist };
            let at = list.iter().position(|r| r.0 == "k0").unwrap();
            assert!(at >= top, "tab {tab}: landed at {at}, page from {top}");
            assert_eq!(list.len(), 60);
        }
    }

    #[test]
    fn a_side_list_too_long_for_its_room_steps_down_and_up() {
        use super::*;
        for (tab, row) in [(0, Target::QueueRow as fn(usize) -> Target), (4, Target::SideRow)] {
            let (mut s, mut p) = side_open(tab);
            let long: Vec<_> = (0..60).map(|n| (format!("k{n}"), vec![format!("Song {n}")])).collect();
            (s.queue, s.sidelist) = (long.clone(), long);
            wide(&mut s, &mut p);
            let shown = (0..).take_while(|&n| s.rect_of(row(n)).is_some()).count();
            assert!(shown > 0 && shown < 60, "tab {tab}: {shown}");
            let (x, y) = middle(&s, Target::ListStep(true));
            s.pointer_down(1, x, y);
            s.pointer_up(1, y);
            wide(&mut s, &mut p);
            assert!(s.rect_of(row(0)).is_none() && s.rect_of(row(shown)).is_some(), "tab {tab}: a page down");
            // A row dragged on a later page lands by its place in the whole list.
            let (x, y) = (s.rect_of(row(shown)).unwrap().x + 40.0, middle(&s, row(shown)).1);
            let to = middle(&s, row(shown + 2)).1;
            s.pointer_down(1, x, y);
            for k in 1..=10 {
                s.pointer_move(1, x, y + (to - y) * k as f32 / 10.0);
                wide(&mut s, &mut p);
            }
            s.pointer_up(1, to);
            let list = if tab == 0 { &s.queue } else { &s.sidelist };
            assert_eq!(list[shown + 2].0, format!("k{shown}"), "tab {tab}");
            let (x, y) = middle(&s, Target::ListStep(false));
            s.pointer_down(1, x, y);
            s.pointer_up(1, y);
            wide(&mut s, &mut p);
            assert!(s.rect_of(row(0)).is_some(), "tab {tab}: and up again");
        }
    }

    #[test]
    fn four_decks_are_all_on_a_wide_screen() {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Dj;
        s.settings.set(crate::settings::Opt::FourDecks, 1);
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        wide(&mut s, &mut p);
        let faders: Vec<Rect> =
            (0..4).map(|d| s.rect_of(Target::Volume(d)).unwrap_or_else(|| panic!("no deck {d}"))).collect();
        assert!(faders[2].y > faders[0].y + faders[0].h, "C under A");
        assert!(faders.iter().all(|f| f.h >= 60.0 && f.y + f.h < 1080.0), "{faders:?}");
        assert!(s.rect_of(Target::Layer(0)).is_none(), "none is behind another");
        assert!(s.rect_of(Target::Library).is_some_and(|r| r.h >= 60.0), "the library keeps some room");
    }

    /// A library with one song's row at the top, and deck 1's jog wheel to its right.
    fn row_and_deck() -> super::State {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Dj;
        s.entries.push(crate::library::file(std::path::PathBuf::from("/music/new.mp3"), "New", "Someone", "Deezer"));
        let last = s.entries.len() as u32 - 1;
        (s.library, s.row_h, s.shown) = (Rect::new(0.0, 0.0, 400.0, 600.0), 40.0, vec![last]);
        let list = s.library;
        crate::sugar::hit(&mut s, list, Target::Library);
        crate::sugar::hit(&mut s, Rect::new(600.0, 0.0, 300.0, 300.0), Target::Jog(0));
        s
    }

    #[test]
    fn a_song_held_a_moment_is_carried_to_a_deck_and_loads_there_on_letting_go() {
        use super::*;
        let mut s = row_and_deck();
        s.pointer_down(1, 100.0, 50.0);
        crate::clock::pass(std::time::Duration::from_millis(CARRY_MS as u64));
        s.tick();
        assert!(s.carry.is_some(), "the song is in hand once the finger rests a fifth of a second");
        for k in 1..=6 {
            s.pointer_move(1, 100.0 + 650.0 * k as f32 / 6.0, 50.0 + 100.0 * k as f32 / 6.0);
        }
        s.pointer_up(1, 150.0);
        assert!(s.carry.is_none());
        assert!(s.decks[0].loading, "let go on the deck, the song loads there at once");
    }

    #[test]
    fn a_song_picked_up_and_let_go_unmoved_before_a_long_press_opens_no_menu() {
        use super::*;
        let mut s = row_and_deck();
        s.pointer_down(1, 100.0, 50.0);
        crate::clock::pass(std::time::Duration::from_millis(CARRY_MS as u64));
        s.tick();
        assert!(s.carry.is_some());
        s.pointer_up(1, 50.0);
        assert!(s.carry.is_none() && s.track_menu.is_none(), "a short hold is a tap");
        s.pointer_down(1, 100.0, 50.0);
        crate::clock::pass(std::time::Duration::from_millis(LONG_PRESS_MS as u64));
        s.tick();
        s.pointer_up(1, 50.0);
        assert!(s.track_menu.is_some(), "a long press still opens the song's menu");
    }

    #[test]
    fn a_track_carried_onto_automix_or_the_sidelist_joins_it_where_let_go() {
        use super::*;
        for (tab, aside) in [(0, false), (4, true)] {
            let (mut s, mut p) = side_open(tab);
            let path = std::path::PathBuf::from("/music/new.mp3");
            s.entries.push(crate::library::file(path, "New", "Someone", "Deezer"));
            let key = entry_key(&s.entries[0]);
            let row = if aside { Target::SideRow(1) } else { Target::QueueRow(1) };
            s.put_down(Carried::Track(0), true, middle(&s, row));
            let list = |s: &State| if aside { s.sidelist.clone() } else { s.queue.clone() };
            assert_eq!(list(&s)[1].0, key, "tab {tab}: before the row let go on");
            // Below the rows, on the panel: at the end; the Sidelist holds a track once.
            let r = s
                .hits
                .iter()
                .find(|h| h.target == if aside { Target::SideDrop } else { Target::MixDrop })
                .unwrap()
                .rect;
            s.put_down(Carried::Track(0), true, (r.x + r.w * 0.5, r.y + r.h - 4.0));
            wide(&mut s, &mut p);
            let l = list(&s);
            assert_eq!(l.iter().filter(|q| q.0 == key).count(), if aside { 1 } else { 2 }, "tab {tab}");
            if !aside {
                assert_eq!(l.last().unwrap().0, key);
            }
        }
    }

    #[test]
    fn a_window_sized_by_its_corner_grows_and_keeps_its_size() {
        use super::*;
        use crate::float::Win;
        let (mut s, mut p) = side_open(0);
        s.side_panel = false;
        s.wins.open(Win::Xy, (900.0, 200.0));
        wide(&mut s, &mut p);
        let card = |s: &State| s.hits.iter().find(|h| h.target == Target::Win(Win::Xy)).unwrap().rect;
        let before = card(&s);
        let (x, y) = middle(&s, Target::WinSize(Win::Xy));
        s.pointer_down(1, x, y);
        s.pointer_move(1, x + 40.0, y + 30.0);
        s.pointer_move(1, x + 120.0, y + 90.0);
        s.pointer_up(1, y + 90.0);
        wide(&mut s, &mut p);
        let after = card(&s);
        assert!(
            (after.w - before.w - 120.0).abs() < 1.0 && (after.h - before.h - 90.0).abs() < 1.0,
            "{before:?} {after:?}"
        );
        s.wins.close(Win::Xy);
        s.wins.open(Win::Xy, (900.0, 200.0));
        wide(&mut s, &mut p);
        assert!((card(&s).w - after.w).abs() < 1.0, "the size outlives closing");
    }

    fn middle(s: &super::State, t: super::Target) -> (f32, f32) {
        let r = s.hits.iter().rev().find(|h| h.target == t).unwrap_or_else(|| panic!("no {t:?}")).rect;
        (r.x + r.w * 0.5, r.y + r.h * 0.5)
    }

    #[test]
    fn a_net_songs_line_never_takes_the_collections_first_row_in_any_view() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.listen.radio = true;
        // The DJ view comes up in a mix, the related songs not there yet: nothing of the collection comes next.
        for view in [View::Lib, View::Dj, View::Ctl] {
            s.view = view;
            let mut a = Auto::new(false);
            assert_eq!(s.auto_next(&mut a, 1), None, "{view:?}");
            assert_eq!(a.next, 0);
        }
        // A song the owner lined up himself still comes, by the DJ view too.
        let wanted = entry_key(&s.entries[3]);
        s.listen.up_next.push(crate::listen::Up::Track(wanted.clone()));
        // The library sorted again before it comes: the song lined up is still the one that comes.
        s.entries.reverse();
        let mut a = Auto::new(false);
        let got = s.auto_next(&mut a, 1).expect("the song lined up");
        assert_eq!(entry_key(&s.entries[got]), wanted);
        // Begun from his files, the list on screen goes on as before.
        s.listen.radio = false;
        s.view = View::Lib;
        let mut a = Auto::new(false);
        assert!(s.auto_next(&mut a, 1).is_some());
    }

    #[test]
    fn next_pressed_twenty_times_fetches_nothing_until_the_presses_stop() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.listen.radio = true;
        s.listen.station = (0..25)
            .map(|n| sugar_net::Hit {
                id: format!("n{n}"),
                title: format!("Net {n}"),
                seconds: 200,
                ..Default::default()
            })
            .collect();
        s.decks[0].load_number += 1;
        play_on(&mut s, 0, 1, 200);
        for _ in 0..20 {
            s.listen_next();
        }
        assert!(s.hub.fetching.is_empty(), "none of the songs passed over is fetched");
        assert!(!s.decks[1].loading && s.decks[1].loaded.is_none(), "no song of the collection comes");
        assert_eq!(s.listen.station.len(), 5);
        assert!(s.listen.pressed.waiting());
        assert_eq!(s.listen.heard.len(), 20, "the songs passed over do not come again");
        assert!(s.listen.heard.contains(&crate::related::song_key("Net 19")));
    }

    #[test]
    fn five_presses_in_200_ms_show_five_names_in_turn_and_load_one() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.listen.radio = true;
        s.hub.ask_net = false;
        s.listen.station = (0..12)
            .map(|n| sugar_net::Hit {
                id: format!("n{n}"),
                title: format!("Net {n}"),
                seconds: 200,
                ..Default::default()
            })
            .collect();
        s.decks[0].load_number += 1;
        play_on(&mut s, 0, 1, 200);
        let mut shown = Vec::new();
        for n in 0..5u64 {
            // A frame right after each press: the presses are closer than the gap.
            s.listen_next();
            s.listen_pressed(std::time::Instant::now());
            shown.push(s.listen.pressed.song().map(|h| h.title.clone()).unwrap_or_default());
            assert!(s.hub.fetching.is_empty(), "nothing loads while the presses go on: {n} {:?}", s.hub.fetching);
        }
        assert_eq!(shown, ["Net 0", "Net 1", "Net 2", "Net 3", "Net 4"]);
        s.listen_pressed(std::time::Instant::now() + crate::related::PRESS_GAP);
        assert_eq!(s.hub.fetching.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["n4"], "one load");
        assert!(s.listen.pressed.song().is_none());
    }

    #[test]
    fn five_presses_on_a_played_list_show_five_names_and_load_one() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        s.telemetry.decks[0].position = 44_100.0 * 20.0;
        s.listen_begin(0);
        let loads = s.decks[1].load_number;
        let mut shown = Vec::new();
        for _ in 0..5 {
            s.listen_next();
            s.listen_pressed(std::time::Instant::now());
            shown.push(s.listen.pressed.song().map(|h| h.title.clone()).unwrap_or_default());
            assert_eq!(s.decks[1].load_number, loads, "nothing loads while the presses go on");
        }
        let want: Vec<String> = line[1..6].iter().map(|&i| s.entries[i].title.to_string()).collect();
        assert_eq!(shown, want);
        s.listen_pressed(std::time::Instant::now() + crate::related::PRESS_GAP);
        assert_eq!(s.decks[1].load_number, loads + 1, "one load");
        assert!(s.listen.pressed.song().is_none());
    }

    #[test]
    fn a_song_still_loading_after_a_pick_does_not_fill_the_line_from_the_one_before() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.listen.radio = true;
        s.hub.ask_net = false;
        s.decks[0].load_number += 1;
        play_on(&mut s, 0, 0, 200);
        let k0 = format!("{}\n{}", s.entries[0].artist, s.entries[0].title);
        let like =
            sugar_net::Hit { id: "x".into(), title: "Like The Old One".into(), seconds: 200, ..Default::default() };
        s.hub.related_came(k0, vec![like]);
        s.listen_start = Some((1, s.decks[1].load_number, std::time::Instant::now()));
        s.listen_related();
        assert!(s.listen.station.is_empty(), "the line waits for the song picked: {:?}", s.listen.station);
        s.listen_start = None;
        s.listen_related();
        assert_eq!(s.listen.station.len(), 1, "once nothing is on its way the line fills");
    }

    #[test]
    fn a_related_ask_that_came_back_empty_is_not_kept_and_is_asked_again_later() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.listen.radio = true;
        s.hub.ask_net = false;
        s.decks[0].load_number += 1;
        play_on(&mut s, 0, 0, 200);
        s.listen_related();
        let k0 = format!("{}\n{}", s.entries[0].artist, s.entries[0].title);
        assert_eq!(s.hub.asks.flying(), [k0.as_str()]);
        s.hub.related_came(k0.clone(), Vec::new());
        s.listen_related();
        assert!(!s.listen.related.iter().any(|r| r.0 == k0), "an empty answer is not kept, nor written");
        let asks = s.listen.related_asks;
        s.listen_related();
        assert!(!s.hub.asks.flying().contains(&k0.as_str()), "not asked again at once");
        for f in &mut s.listen.related_failed {
            f.1 = f.1.checked_sub(crate::related::ASK_AGAIN).expect("the clock goes back that far");
        }
        s.listen_related();
        assert!(s.listen.related_asks > asks && s.hub.asks.flying().contains(&k0.as_str()), "asked again later");
    }

    #[test]
    fn related_songs_are_asked_side_by_side_and_kept_whatever_order_they_come_in() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.listen.radio = true;
        s.hub.ask_net = false;
        s.listen.heard.push(crate::related::song_key("Heard Before"));
        let hits = |of: &str, names: &[&str]| -> Vec<sugar_net::Hit> {
            (names.iter().enumerate())
                .map(|(n, t)| sugar_net::Hit {
                    id: format!("{of}-{n}"),
                    title: (*t).into(),
                    seconds: 200,
                    ..Default::default()
                })
                .collect()
        };
        let key = |s: &State, i: usize| format!("{}\n{}", s.entries[i].artist, s.entries[i].title);
        let on = |s: &mut State, i: usize| {
            s.decks[0].load_number += 1;
            play_on(s, 0, i, 200);
        };
        // Asked as soon as the song plays, once however many frames go by before the answer.
        on(&mut s, 0);
        for _ in 0..5 {
            s.listen_related();
        }
        assert_eq!((s.listen.related_asks, s.hub.asks.flying()), (1, vec![key(&s, 0).as_str()]));
        let k0 = key(&s, 0);
        s.hub.related_came(k0, hits("a", &["Heard Before", "Fresh One", "Fresh Two", "Fresh One", "Fresh Three"]));
        s.listen_related();
        let titles: Vec<&str> = s.listen.station.iter().map(|h| h.title.as_str()).collect();
        assert_eq!(titles, ["Fresh One", "Fresh Two", "Fresh Three"], "no doubles, nothing heard before");
        // The next two are asked for together while this one plays.
        s.listen_related();
        assert_eq!(s.hub.asks.flying(), ["\nFresh One", "\nFresh Two"]);
        // On to another song: it waits for a place, and the net answers late and out of order.
        on(&mut s, 1);
        s.listen_related();
        assert_eq!(s.listen.related_asks, 3, "two at once at most");
        s.hub.related_came("\nFresh Two".into(), hits("b", &["Two Like"]));
        s.listen_related();
        assert_eq!(s.hub.asks.flying(), ["\nFresh One", key(&s, 1).as_str()], "the song playing took the place");
        let k1 = key(&s, 1);
        s.hub.related_came(k1, hits("c", &["One Like"]));
        s.hub.related_came("\nFresh One".into(), hits("d", &["Late Like"]));
        s.listen_related();
        // A song left before its turn came is not asked for.
        on(&mut s, 2);
        on(&mut s, 3);
        s.listen_related();
        let kept: Vec<&str> = s.listen.related.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(kept, [key(&s, 0).as_str(), "\nFresh Two", key(&s, 1).as_str(), "\nFresh One"]);
        assert_eq!(s.hub.asks.flying(), [key(&s, 3).as_str()], "song 2 was overtaken unasked");
        // Back to a song answered before: nothing is asked.
        let asks = s.listen.related_asks;
        on(&mut s, 1);
        s.listen_related();
        assert_eq!(s.listen.related_asks, asks);
        assert!(!s.listen.station.is_empty(), "the line is never empty");
    }

    #[test]
    fn the_players_page_holds_still_as_a_songs_parts_arrive() {
        use super::*;
        let parts = [
            Target::ListenCover,
            Target::ListenWords,
            Target::ListenPrev,
            Target::ListenToggle,
            Target::ListenNext,
            Target::ListenShuffle,
            Target::ListenRepeat,
            Target::ListenLike,
            Target::ListenSleep,
            Target::ListenVis,
            Target::ListenClose,
            Target::ListenQueue,
            Target::Cycle(crate::settings::Opt::ListenMix),
        ];
        let line = |n: usize, at: Option<f64>| djsugar_engine::lyrics::Line {
            start: at,
            text: format!("the words of line {n} are sung here"),
            ..Default::default()
        };
        type Arrive = fn(&mut Loaded);
        fn timed(ln: &djsugar_engine::lyrics::Line, at: f64) -> djsugar_engine::lyrics::Line {
            djsugar_engine::lyrics::Line { start: Some(at), ..ln.clone() }
        }
        for words in [false, true] {
            let (mut s, _) = looked(8);
            s.view = View::Lib;
            s.listen.open = true;
            s.listen_words = words;
            let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
            s.decks[0].load_number = 1;
            let mut song = song_of(&s, 0, 200);
            // Loud from the first frame; its title and words, cover and beats come later.
            song.detail.iter_mut().for_each(|b| b[1] = 230);
            song.entry.title = "".into();
            song.lyrics.lines = (0..12).map(|n| line(n, None)).collect();
            s.decks[0].loaded = Some(song);
            s.telemetry.decks[0].playing = true;
            let arrivals: [(&str, Arrive); 6] = [
                ("the cover", |l| l.art = Some(Art { key: 11, side: 2, rgba: vec![90u8; 16].into() })),
                ("the larger cover", |l| l.big = Some(Art { key: 12, side: 2, rgba: vec![90u8; 16].into() })),
                ("the words timed", |l| {
                    l.lyrics.lines =
                        l.lyrics.lines.iter().enumerate().map(|(n, ln)| timed(ln, n as f64 * 3.0)).collect()
                }),
                ("the words timed again", |l| {
                    l.lyrics.lines =
                        l.lyrics.lines.iter().enumerate().map(|(n, ln)| timed(ln, n as f64 * 3.1)).collect()
                }),
                ("the beats", |l| l.grid = Some(sugar_analysis::Grid { bpm: 140.0, first_beat: 0.0 })),
                ("the title", |l| l.entry.title = "Known Late".into()),
            ];
            let shot = |s: &mut State, p: &mut sugar_ui::Painter| {
                for _ in 0..3 {
                    paint(s, p);
                }
                let rects: Vec<_> = parts.iter().map(|&t| (t, s.rect_of(t))).collect();
                (rects, s.listen.words_widths())
            };
            let first = shot(&mut s, &mut p);
            assert!(first.0.iter().filter(|r| r.1.is_some()).count() >= 11, "the page is drawn: {:?}", first.0);
            assert!(!words || !first.1.is_empty(), "the words are laid out");
            for (what, arrive) in arrivals {
                arrive(s.decks[0].loaded.as_mut().unwrap());
                let now = shot(&mut s, &mut p);
                assert_eq!(now.0, first.0, "words open {words}: {what} moved the page's parts");
                assert_eq!(now.1, first.1, "words open {words}: {what} laid the words out anew in another size");
            }
        }
    }

    /// Home on a phone, a finger pressed at `at` of its list and moved `by` down in steps, then let go; says
    /// how far past its top the list was pulled before the finger lifted.
    fn home_pulled(s: &mut super::State, p: &mut sugar_ui::Painter, from: f32, by: f32) -> f32 {
        use super::*;
        let list = Target::ListenScroll(crate::listen::SCROLL_HOME as u8);
        let (x, mid) = middle(s, list);
        // Somewhere on the list itself, not on a button over it.
        let y = (0..40).map(|k| mid - 200.0 + k as f32 * 10.0).find(|&y| s.hit(x, y) == Some(list)).unwrap();
        s.listen.scroll[crate::listen::SCROLL_HOME].at = from;
        s.pointer_down(1, x, y);
        for k in 1..=12 {
            s.pointer_move(1, x, y + by * k as f32 / 12.0);
            paint(s, p);
        }
        let at = s.listen.scroll[crate::listen::SCROLL_HOME].at;
        s.pointer_up(1, y + by);
        at
    }

    #[test]
    fn home_pulled_down_at_its_top_looks_again_and_a_drag_from_lower_only_scrolls() {
        use super::*;
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Lib;
        s.listen_tab = LISTEN_HOME;
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        for _ in 0..10 {
            paint(&mut s, &mut p);
        }
        // From lower in the list, down as far: it scrolls, past the top even, but does not look again.
        let at = home_pulled(&mut s, &mut p, 120.0, 900.0);
        assert!(at < -crate::listen::PULL_TO_REFRESH, "pulled {at}");
        assert!(s.refreshed.is_none(), "a drag from lower in the list only scrolls");
        for _ in 0..90 {
            paint(&mut s, &mut p);
        }
        // From the top, past the distance: one look again.
        let at = home_pulled(&mut s, &mut p, 0.0, 400.0);
        assert!(at < -crate::listen::PULL_TO_REFRESH, "pulled {at}");
        assert!(s.refreshed.is_some(), "pulled past the top, Home looks again");
        // A pull short of the distance does nothing.
        s.refreshed = None;
        for _ in 0..90 {
            paint(&mut s, &mut p);
        }
        home_pulled(&mut s, &mut p, 0.0, 60.0);
        assert!(s.refreshed.is_none(), "a short pull does not look again");
    }

    #[test]
    fn the_ring_of_a_look_again_gives_up_on_an_answer_that_never_comes() {
        use super::*;
        use std::time::{Duration, Instant};
        let mut s = State::new(None, |_| None, None, 48_000);
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        s.scans = 1;
        p.begin(1.0);
        // A look a moment ago, the scan it set off still going: the ring is kept turning.
        let was = Instant::now().checked_sub(Duration::from_secs(1));
        (s.refreshed, s.listen.looked) = (was, was);
        crate::listen::refresher(&mut p, &mut s, (100.0, 100.0), 0.0);
        assert!(s.refreshed > was, "kept turning while the answer is to come");
        // Twenty seconds after the look, as the frame before moved it on: it is moved on no more.
        let last = Some(Instant::now());
        (s.refreshed, s.listen.looked) = (last, Instant::now().checked_sub(Duration::from_secs(20)));
        crate::listen::refresher(&mut p, &mut s, (100.0, 100.0), 0.0);
        assert_eq!(s.refreshed, last, "a scan still under way twenty seconds on no longer keeps the ring");
    }

    #[test]
    fn a_song_of_next_up_held_and_dragged_moves_down() {
        use super::*;
        let (mut s, mut p) = queue_open();
        let (x, y) = middle(&s, Target::ListenQueued(0));
        s.pointer_down(1, x, y);
        crate::clock::pass(std::time::Duration::from_millis(LONG_PRESS_MS as u64));
        paint(&mut s, &mut p);
        assert!(s.listen.held.is_some(), "picked up");
        for k in 1..=20 {
            s.pointer_move(1, x, y + k as f32 * crate::listen::QUEUE_ROW * 2.0 / 20.0);
            paint(&mut s, &mut p);
        }
        s.pointer_up(1, y + crate::listen::QUEUE_ROW * 2.0);
        let order: Vec<_> =
            s.listen.up_next.iter().map(|u| matches!(u, crate::listen::Up::Track(k) if k == "sample:0")).collect();
        assert_eq!(order.iter().position(|&b| b), Some(2), "moved to the end");
    }

    #[test]
    fn a_song_of_next_up_swiped_left_comes_off() {
        use super::*;
        let (mut s, mut p) = queue_open();
        let (x, y) = middle(&s, Target::ListenQueued(1));
        s.pointer_down(1, x, y);
        for k in 1..=10 {
            s.pointer_move(1, x - k as f32 * 15.0, y);
            paint(&mut s, &mut p);
        }
        s.pointer_up(1, y);
        assert_eq!(s.listen.up_next.len(), 2);
    }

    /// Paints a deck playing a marked track with its lyrics showing, as a phone's screen, and says what a frame
    /// takes. `DJSUGAR_MARKED` names the folder of tracks.
    #[test]
    #[ignore = "a marked track of one's own"]
    fn times_a_frame() {
        use super::*;
        let Some(folder) = std::env::var_os("DJSUGAR_MARKED") else { return };
        let track = std::path::Path::new(&folder).join("HILA_-_Give_Me_the_Same.mp3");
        let t = sugar_decode::bytes(std::fs::read(&track).unwrap(), "mp3").unwrap();
        let text = std::fs::read_to_string(track.with_extension("txt")).unwrap();
        let marks = std::fs::read_to_string(track.with_extension("csv")).unwrap();
        let marks: Vec<f64> = marks.lines().skip(1).filter_map(|l| l.split(',').next()?.parse().ok()).collect();
        let (mut word, mut lrc) = (0, String::new());
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let at = marks[word];
            lrc += &format!("[{:02}:{:05.2}]{line}\n", (at / 60.0) as u32, at % 60.0);
            word += line.split_whitespace().count();
        }
        let mut s = State::new(None, |_| None, None, 48_000);
        let rate = t.rate;
        let mut lyrics = crate::lyrics::Lyrics::parse(&lrc);
        // Set by ear: every word with its time.
        let mut k = 0;
        for line in &mut lyrics.lines {
            line.words = line
                .text
                .split_whitespace()
                .map(|w| {
                    k += 1;
                    djsugar_engine::lyrics::Word { start: marks[k - 1], text: format!("{w} ") }
                })
                .collect();
        }
        for deck in &mut s.decks[..2] {
            deck.loaded = Some(Loaded {
                entry: crate::library::file(track.clone(), "Give Me the Same", "HILA", ""),
                frames: t.frames.len(),
                rate: t.rate,
                level: None,
                sounding: (0, t.frames.len()),
                sound: None,
                overview: peaks(&t, OVERVIEW, 0),
                detail: bands(&t, DETAIL_FRAMES),
                grid: sugar_analysis::grid(t.rate, &t.frames),
                key: None,
                lyrics: crate::lyrics::Lyrics { lines: lyrics.lines.clone(), mended: 0 },
                art: None,
                big: None,
                skips: Vec::new(),
                phrases: Vec::new(),
                structure: None,
            });
        }
        s.telemetry.decks[0].playing = true;
        let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
        let (w, h) = (2340.0 / 2.6, 1080.0 / 2.6);
        let frames = 600;
        let began = std::time::Instant::now();
        for f in 0..frames {
            s.telemetry.decks[0].position = f64::from(rate) * (40.0 + f64::from(f) / 50.0);
            s.tick();
            p.begin(2.6);
            crate::sugar::paint(&mut p, &mut s, w, h);
        }
        eprintln!("a frame laid out in {:.3} ms", began.elapsed().as_secs_f64() * 1e3 / f64::from(frames));
    }

    #[test]
    fn quitting_asks_on_a_phone_and_while_a_deck_plays() {
        assert!(quit_asks(true, false), "a phone with silent decks");
        assert!(quit_asks(true, true));
        assert!(quit_asks(false, true), "a desk with a deck playing");
        assert!(!quit_asks(false, false), "a silent desk quits at once");
    }

    #[test]
    fn the_music_video_goes_full_screen_and_back() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Lib;
        s.listen.open = true;
        s.press(Target::ListenFilm, 0.0, 0.0);
        assert!(s.listen_film);
        // Covering the window, Back leaves full screen and nothing else.
        s.listen.film_whole = true;
        assert!(s.dismiss());
        assert!(!s.listen_film && s.listen.open);
        // A song with no video shows the page: Back closes it as before, and full screen waits for the next video.
        s.press(Target::ListenFilm, 0.0, 0.0);
        s.listen.film_whole = false;
        assert!(s.dismiss());
        assert!(s.listen_film && !s.listen.open);
        // The mark leads out too.
        s.press(Target::ListenFilm, 0.0, 0.0);
        assert!(!s.listen_film);
        // A tap on the bare picture shows the controls when they are gone, and sends them away when they show.
        s.listen.film_woke = None;
        s.press(Target::ListenFilmWake, 0.0, 0.0);
        assert!(s.listen.film_woke.is_some());
        s.press(Target::ListenFilmWake, 0.0, 0.0);
        assert!(s.listen.film_woke.is_none());
    }

    #[test]
    fn the_search_over_full_screen_opens_and_closes_leaving_the_video_its_words_and_related_songs() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Lib;
        s.listen.open = true;
        s.press(Target::ListenFilm, 0.0, 0.0);
        s.listen.film_whole = true;
        s.press(Target::ListenWords, 0.0, 0.0);
        s.listen.online.alike.open = true;
        let kept =
            |s: &State| (s.listen_film, s.listen.film_whole, s.listen_words, s.film_lines, s.listen.online.alike.open);
        let was = kept(&s);
        let ctrl_s = Mods { ctrl: true, ..Default::default() };
        s.key_press(Key::Char('s'), ctrl_s);
        assert!(s.film_finding() && s.typing(), "Ctrl+S opens it and typing goes to it");
        s.key_press(Key::Char('k'), Mods::default());
        s.key_press(Key::Char('f'), ctrl_s);
        assert_eq!(kept(&s), was, "no key of the player's acts under it");
        s.key_press(Key::Char('s'), ctrl_s);
        assert!(!s.film_finding());
        assert_eq!(kept(&s), was);
        s.press(Target::ListenFind, 0.0, 0.0);
        assert!(s.film_finding(), "its mark opens it");
        s.key_press(Key::Escape, Mods::default());
        assert!(!s.film_finding() && kept(&s) == was, "Escape closes it and only it");
        s.press(Target::ListenFind, 0.0, 0.0);
        s.press(Target::ListenFindBar, 0.0, 0.0);
        assert!(s.film_finding(), "a touch on the bar keeps it");
        // A song held or right-clicked offers its menu over it; away from the menu only the menu goes.
        s.listen.menu = Some(crate::listen::SongMenu {
            what: Target::ListenOnline(crate::listen::browse::FOUND, 0),
            at: (10.0, 10.0),
            lists: false,
        });
        assert!(s.dismiss() && s.listen.menu.is_none() && s.film_finding());
        s.press(Target::ListenFindOff, 0.0, 0.0);
        assert!(!s.film_finding() && kept(&s) == was, "a touch off it closes it");
        s.listen.film_whole = false;
        s.press(Target::ListenFind, 0.0, 0.0);
        assert!(!s.film_finding(), "it opens only over full screen");
    }

    #[test]
    fn the_full_screen_videos_mic_shows_no_words_lines_or_the_whole_words() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Lib;
        s.listen.open = true;
        s.press(Target::ListenFilm, 0.0, 0.0);
        assert!(!s.listen_words && !s.film_lines, "the video plays bare at first");
        s.press(Target::ListenWords, 0.0, 0.0);
        assert!(s.film_lines && !s.listen_words, "a tap brings the lines at the foot");
        s.press(Target::ListenWords, 0.0, 0.0);
        assert!(!s.film_lines && !s.listen_words, "a tap again puts them away");
        // Held, the mic offers its two ways under it; one slid onto and let go is chosen.
        let mic = sugar_layout::Rect::new(900.0, 30.0, 48.0, 48.0);
        crate::sugar::hit(&mut s, mic, Target::ListenWords);
        s.pointer_down(1, 920.0, 50.0);
        s.drags[0].at -= std::time::Duration::from_millis(LONG_PRESS_MS as u64 + 50);
        s.tick();
        assert!(s.listen.words_pick.is_some(), "holding the mic offers the ways");
        crate::sugar::hit(&mut s, sugar_layout::Rect::new(830.0, 140.0, 176.0, 44.0), Target::ListenWordsMode(2));
        s.pointer_move(1, 900.0, 160.0);
        s.pointer_up(1, 160.0);
        assert!(s.listen_words && !s.film_lines && s.listen.words_pick.is_none(), "full lyrics chosen");
        s.press(Target::ListenWords, 0.0, 0.0);
        assert!(!s.listen_words && !s.film_lines);
        s.press(Target::ListenWords, 0.0, 0.0);
        assert!(s.listen_words, "a tap brings back the way last chosen");
    }

    #[test]
    fn two_fingers_spread_the_music_video_to_full_screen_and_pinch_it_back() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.view = View::Lib;
        s.listen.open = true;
        let page = sugar_layout::Rect::new(0.0, 0.0, 1080.0, 2316.0);
        let spot = sugar_layout::Rect::new(100.0, 300.0, 880.0, 880.0);
        let fingers = |s: &mut State, from: [f32; 2], to: [f32; 2]| {
            s.hits.clear();
            crate::sugar::hit(s, page, Target::ListenWords);
            s.listen.film_spot = Some(spot);
            s.pointer_down(1, from[0], 700.0);
            s.pointer_down(2, from[1], 700.0);
            for k in 1..=4 {
                let t = k as f32 / 4.0;
                s.pointer_move(1, from[0] + (to[0] - from[0]) * t, 700.0 + 3.0 * t);
                s.pointer_move(2, from[1] + (to[1] - from[1]) * t, 700.0);
            }
            s.pointer_up(1, 700.0);
            s.pointer_up(2, 700.0);
        };
        // Spread apart by half again on the video: full screen, and the words under the fingers never toggled.
        fingers(&mut s, [440.0, 640.0], [390.0, 690.0]);
        assert!(s.listen_film, "a spread opens full screen");
        assert!(!s.listen_words && s.listen.pinch.is_none() && s.drags.is_empty());
        assert_eq!(s.listen.swipe, 0.0);
        // A small pinch from full screen keeps it; a clear one leaves.
        s.listen.film_whole = true;
        fingers(&mut s, [400.0, 680.0], [410.0, 670.0]);
        assert!(s.listen_film);
        fingers(&mut s, [300.0, 780.0], [450.0, 630.0]);
        assert!(!s.listen_film && !s.listen_words, "a pinch leaves full screen and taps nothing");
        // With no video showing the fingers do nothing, and still tap nothing.
        s.listen.film_whole = false;
        s.hits.clear();
        crate::sugar::hit(&mut s, page, Target::ListenWords);
        s.listen.film_spot = None;
        s.pointer_down(1, 440.0, 700.0);
        s.pointer_down(2, 640.0, 700.0);
        s.pointer_move(2, 900.0, 700.0);
        s.pointer_up(2, 700.0);
        s.pointer_up(1, 700.0);
        assert!(!s.listen_film && !s.listen_words);
        // One finger alone still opens the words, as it lifts.
        s.pointer_down(1, 440.0, 700.0);
        assert!(!s.listen_words);
        s.pointer_up(1, 700.0);
        assert!(s.listen_words);
    }

    /// Lets the song `start` loaded on its deck play, then reads which song the other deck was asked for. Ticks
    /// once, and a second time only while nothing is loading yet: a tick also takes the made-up file's answer.
    fn readied_after(s: &mut super::State, want: usize) -> Option<String> {
        use super::*;
        let d = s.listen_start.map(|t| t.0).expect("the song is loading on a deck");
        assert_eq!(asked_for(s), Some(s.entries[want].title.to_string()), "the song asked for loads");
        let n = s.decks[d].load_number;
        s.jobs.0.send((Job::Deck(d, n), Some(song_of(s, want, 200)))).unwrap();
        // With no engine here the song left keeps its playing mark; the engine ends it once the new one is in.
        s.telemetry.decks[1 - d].playing = false;
        s.tick();
        assert!(s.telemetry.decks[d].playing, "the song plays");
        if !s.decks[1 - d].loading {
            s.tick();
        }
        assert!(s.decks[1 - d].loading, "the next song is loading on the other deck");
        asked_for(s)
    }

    #[test]
    fn next_pressed_readies_the_song_after_on_the_other_deck() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        s.listen_begin(0);
        s.listen_next();
        s.listen_pressed(std::time::Instant::now() + std::time::Duration::from_secs(10));
        let next = readied_after(&mut s, line[1]);
        assert_eq!(next, Some(s.entries[line[2]].title.to_string()));
    }

    #[test]
    fn previous_readies_the_song_after_it_on_the_other_deck() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        let key = |s: &State, i: usize| key_of(&s.entries[i]).into_owned();
        s.listen_played = vec![key(&s, line[3]), key(&s, line[4])];
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[4], 200);
        // Heard, as each tick marks the song playing.
        s.listen.spent[0] = 1;
        s.decks[1].load_number = 2;
        s.decks[1].loaded = Some(song_of(&s, line[0], 60));
        s.listen.spent[1] = 2;
        s.listen_prev(true);
        let next = readied_after(&mut s, line[3]);
        assert_eq!(next, Some(s.entries[line[4]].title.to_string()));
    }

    #[test]
    fn a_song_tapped_in_the_players_search_lets_the_old_line_go_for_songs_like_it() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.listen.radio = true;
        s.listen.station = (0..40)
            .map(|i| sugar_net::Hit { id: format!("{i}"), title: format!("old {i}"), ..Default::default() })
            .collect();
        s.listen.station_from = Some("Singer\nSong 0".into());
        s.press(Target::HubLoad(0, 0), 0.0, 0.0);
        assert!(s.listen.station.is_empty(), "the songs like the song before are not the new song's queue");
        assert_eq!(s.listen.station_from, None, "the queue is filled again from the new song");
        assert!(s.listen.radio);
    }

    #[test]
    fn a_song_queued_in_the_player_with_automix_off_starts_automix() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        assert!(s.auto.is_none());
        s.listen_enqueue(Target::ListenSong(line[3] as _));
        assert!(s.auto.is_some(), "a queue in the player plays on by itself");
    }

    #[test]
    fn flow_plays_the_users_queue_in_its_order() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        for n in [5, 2, 6] {
            s.listen_enqueue(Target::ListenSong(line[n] as _));
        }
        // The first queued is readied on the other deck at once; the rest follow in the order they were added.
        assert_eq!(s.listen.up_next.len(), 2);
        let mut a = s.auto.expect("a queue in the player plays on by itself");
        let next: Vec<Option<usize>> = (0..2).map(|n| s.auto_next(&mut a, n % 2)).collect();
        assert_eq!(next, [Some(line[2]), Some(line[6])]);
    }

    /// Songs queued while the first was still loading went onto its deck one over another, so the last queued
    /// played first: they line up after it instead.
    #[test]
    fn songs_queued_while_the_first_loads_line_up_after_it() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        s.decks[0].loading = true;
        s.decks[0].asked = Some(s.entries[line[0]].clone());
        s.listen_start = Some((0, 1, crate::clock::now()));
        for n in [5, 2, 6] {
            s.listen_enqueue(Target::ListenSong(line[n] as _));
        }
        let asked = s.decks[0].asked.as_ref().map(|e| e.title.to_string());
        assert_eq!(asked, Some(s.entries[line[0]].title.to_string()), "the first song keeps its deck");
        let mut a = s.auto.expect("a queue plays on by itself");
        let left = s.listen.up_next.len();
        let next: Vec<Option<usize>> = (0..left).map(|n| s.auto_next(&mut a, 1 - n % 2)).collect();
        let want: Vec<Option<usize>> = [5, 2, 6][3 - left..].iter().map(|&n| Some(line[n])).collect();
        assert_eq!(next, want, "in the order queued");
    }

    /// The song playing came round in the line and was loaded onto its own deck again.
    #[test]
    fn the_song_playing_is_never_lined_up_again() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        s.listen_enqueue(Target::ListenSong(line[3] as _));
        let mut a = s.auto.expect("a queue plays on by itself");
        let key = |s: &State, i: usize| key_of(&s.entries[i]).into_owned();
        s.listen.up_next = vec![crate::listen::Up::Track(key(&s, line[0])), crate::listen::Up::Track(key(&s, line[2]))];
        assert_eq!(s.auto_next(&mut a, 1), Some(line[2]));
    }

    /// No plan as A neared its end: B played hidden behind the fader for 18 s, then cut in. Flow falls back
    /// to a short fade over A's last bars, and the fader keeps up with A running out.
    #[test]
    fn with_no_plan_flow_fades_short_and_never_hides_the_next_song() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        s.listen_enqueue(Target::ListenSong(line[3] as _));
        flow_load(&mut s, 0, line[0], Some(120.0));
        flow_load(&mut s, 1, line[3], Some(122.0));
        s.flow_plan = None;
        let l = s.decks[0].loaded.as_ref().unwrap();
        let (rate, len) = (f64::from(l.rate), l.frames as f64);
        let (from, mix) = s.mix_plan(0).expect("a fallback mix");
        assert!(mix <= FLOW_FALLBACK_MOST * rate + 1.0 && mix > 0.0, "{} s", mix / rate);
        assert!((from + mix - len).abs() < 1.0, "over A's last bars");
        // A mix under way whose fade B's clock would stretch past A's end.
        let mut a = s.auto.unwrap();
        s.telemetry.decks[0].playing = true;
        s.telemetry.decks[0].position = len - 0.2 * rate;
        s.telemetry.decks[1].playing = true;
        s.telemetry.decks[1].position = rate;
        a.fade = Some((0, 0.0, 30.0 * rate));
        s.auto = Some(a);
        s.crossfader = -1.0;
        s.auto_step();
        assert!(s.crossfader > 0.9, "B is heard as A runs out: fader {}", s.crossfader);
    }

    /// A song placed back of where it got to (a mix starting it from 0 s after it stood cued at 32 s) is
    /// counted from there: it is not let go of a loop it never had.
    #[test]
    fn a_song_placed_back_is_not_taken_for_stuck() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        flow_load(&mut s, 0, line[0], Some(120.0));
        let rate = f64::from(s.decks[0].loaded.as_ref().unwrap().rate);
        s.telemetry.decks[0].position = 32.0 * rate;
        s.flow_unstick();
        s.telemetry.decks[0].playing = true;
        s.telemetry.decks[0].position = 0.0;
        s.flow_progress_from(0);
        for t in 1..=20 {
            crate::clock::pass(std::time::Duration::from_secs(1));
            s.telemetry.decks[0].position = f64::from(t) * rate;
            s.flow_unstick();
        }
        assert!(crate::clock::elapsed(s.flow_progress[0].2).as_secs_f64() < 2.0, "playing on from 0 s is progress");
        assert!(s.flow_progress[0].1 >= 19.0);
    }

    /// A song left in a loop by a mix played its last bars for 50 minutes: one that gets no further for long,
    /// with no loop of the listener's, is let go.
    #[test]
    fn a_song_stuck_in_a_loop_is_let_go() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        flow_load(&mut s, 0, line[0], Some(120.0));
        let rate = f64::from(s.decks[0].loaded.as_ref().unwrap().rate);
        s.telemetry.decks[0].playing = true;
        s.telemetry.decks[0].position = 150.0 * rate;
        s.flow_unstick();
        let first = s.flow_progress[0].2;
        crate::clock::pass(std::time::Duration::from_secs(10));
        s.telemetry.decks[0].position = 149.0 * rate;
        s.flow_unstick();
        assert_eq!(s.flow_progress[0].2, first, "not stuck yet");
        crate::clock::pass(std::time::Duration::from_secs(25));
        s.flow_unstick();
        assert_ne!(s.flow_progress[0].2, first, "let go after {} s", State::STUCK_SECS);
        // A loop the listener set, a hand on the decks, holds.
        s.decks[0].loop_range = Some((140.0 * rate, 150.0 * rate));
        let held = s.flow_progress[0].2;
        crate::clock::pass(std::time::Duration::from_secs(1));
        s.flow_touch = Some(crate::clock::now());
        crate::clock::pass(std::time::Duration::from_secs(60));
        s.flow_unstick();
        assert_eq!(s.flow_progress[0].2, held);
        // One only the engine shows, a remix's lane's, is let go once the song stood still a while.
        s.flow_touch = None;
        s.flow_unstick();
        assert_ne!(s.flow_progress[0].2, held, "Flow's loop let go");
        assert_eq!(s.decks[0].loop_range, None);
    }

    /// Puts library track `i` on deck `d` as a fresh load, `bpm` on its grid or none.
    fn flow_load(s: &mut super::State, d: usize, i: usize, bpm: Option<f64>) {
        s.decks[d].load_number += 2;
        s.decks[d].loading = false;
        s.decks[d].asked = None;
        let mut l = song_of(s, i, 200);
        l.grid = bpm.map(|bpm| sugar_analysis::Grid { bpm, first_beat: 0.0 });
        s.decks[d].loaded = Some(l);
        s.telemetry.decks[d].playing = false;
        s.telemetry.decks[d].position = 0.0;
    }

    #[test]
    fn flow_waits_for_the_next_songs_analysis_until_a_may_be_mixed_out_of() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        s.listen_enqueue(Target::ListenSong(line[5] as _));
        flow_load(&mut s, 0, line[0], Some(120.0));
        s.telemetry.decks[0].playing = true;
        s.crossfader = -1.0;
        flow_load(&mut s, 1, line[1], None);
        s.decks[1].analysing = true;
        s.flow_plan = None;
        s.flow_ready(0);
        assert!(s.flow_asking.is_none(), "no plan on a placeholder analysis");
        let l = s.decks[0].loaded.as_ref().unwrap();
        let due = crate::flow::timing::PLAYED_LEAST * l.frames as f64 / f64::from(l.rate) - crate::flow::timing::LEAD;
        s.telemetry.decks[0].position = due * f64::from(l.rate);
        s.flow_ready(0);
        assert!(s.flow_asking.is_some(), "planned on what is known once A may be mixed out of");
        s.flow_asking = None;
        s.telemetry.decks[0].position = 0.0;
        s.decks[1].analysing = false;
        s.flow_ready(0);
        assert!(s.flow_asking.is_some(), "planned as soon as the analysis is in");
    }

    /// A hand pick's short mix is planned on a worker like the others: on the screen's thread it held a tick 281 ms.
    #[test]
    fn a_hand_picks_short_mix_is_planned_off_the_screens_thread() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        flow_load(&mut s, 0, line[0], Some(120.0));
        flow_load(&mut s, 1, line[1], Some(121.0));
        s.telemetry.decks[0].playing = true;
        s.telemetry.decks[0].position = 60.0 * 44_100.0;
        s.flow_plan = None;
        assert!(s.flow_quick(0), "asked");
        assert!(s.flow_plan.is_none() && s.flow_quick_pending(0), "the tick only asks");
        for _ in 0..4000 {
            s.flow_ready(0);
            if s.flow_plan.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (.., p) = s.flow_plan.expect("the short mix comes back");
        assert!(p.bars <= 4.0, "{}", crate::flow::compose::describe(&p));
        assert!(!s.flow_quick_pending(0));
    }

    /// The log's 'flow: plan dropped, the next song is still loading on its deck' as the same song loaded again:
    /// its plan is kept for the new load, so the mix still happens.
    #[test]
    fn the_next_song_loaded_again_keeps_its_plan() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        flow_load(&mut s, 0, line[0], Some(120.0));
        flow_load(&mut s, 1, line[1], Some(121.0));
        s.telemetry.decks[0].playing = true;
        s.telemetry.decks[0].position = 60.0 * 44_100.0;
        s.flow_plan = None;
        for _ in 0..4000 {
            s.flow_ready(0);
            if s.flow_plan.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(s.flow_plan.is_some(), "planned");
        s.decks[1].asked = Some(s.entries[line[1]].clone());
        s.decks[1].loading = true;
        s.decks[1].load_number += 1;
        s.flow_ready(0);
        let (_, y, _) = s.flow_plan.expect("the plan is kept");
        assert_eq!(y, s.decks[1].load_number);
        // Another song asked: that plan is gone.
        s.decks[1].asked = Some(s.entries[line[2]].clone());
        s.decks[1].load_number += 1;
        s.flow_ready(0);
        assert!(s.flow_plan.is_none());
    }

    /// The log's 'planned again, the new analysis broke it' with both songs heard as before: kept.
    #[test]
    fn analysis_that_hears_the_songs_alike_replans_nothing() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        flow_load(&mut s, 0, line[0], Some(120.0));
        flow_load(&mut s, 1, line[1], Some(121.0));
        s.telemetry.decks[0].playing = true;
        s.telemetry.decks[0].position = 60.0 * 44_100.0;
        s.flow_plan = None;
        for _ in 0..4000 {
            s.flow_ready(0);
            if s.flow_plan.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (x, y, mut p) = s.flow_plan.expect("planned");
        // A plan that no longer holds, and a tick that counts the analysis as grown.
        p.out_at = -1.0;
        s.flow_plan = Some((x, y, p));
        s.flow_seen = [0; 2];
        s.flow_ready(0);
        assert!(s.flow_plan.is_some(), "the songs as heard are unchanged: nothing to plan again on");
        assert_ne!(s.flow_seen, [0; 2]);
    }

    #[test]
    fn flow_mixes_three_queued_songs_in_the_player_from_plans_made_off_the_screens_thread() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        s.listen_enqueue(Target::ListenSong(line[5] as _));
        assert!(s.auto.is_some(), "the queue plays on by itself");
        flow_load(&mut s, 0, line[0], Some(120.0));
        s.telemetry.decks[0].playing = true;
        s.crossfader = -1.0;
        // The third song has no grid heard: no beat-timed moves into it.
        let songs = [(line[1], Some(121.0)), (line[2], None)];
        for (n, &(song, bpm)) in songs.iter().enumerate() {
            let (live, next) = (n % 2, 1 - n % 2);
            flow_load(&mut s, next, song, bpm);
            s.flow_plan = None;
            let pair = (s.decks[live].load_number, s.decks[next].load_number);
            let t = std::time::Instant::now();
            s.flow_ready(live);
            let tick = t.elapsed();
            assert!(tick < std::time::Duration::from_millis(250), "the tick only asks: {tick:?}");
            assert!(s.flow_asking.is_some(), "planned on a worker");
            let mut plan = None;
            for _ in 0..4000 {
                s.flow_ready(live);
                if let Some(p) = s.flow_plan {
                    plan = Some(p);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let (x, y, p) = plan.expect("a plan comes back");
            let took = t.elapsed();
            eprintln!(
                "song {n}: {} in {took:?}, {} layers",
                crate::flow::compose::describe(&p),
                p.layers.iter().flatten().count()
            );
            eprintln!("PLANLINE {}", crate::flow::journal::plan_line(&p, "a", "b", 3, 9));
            assert_eq!((x, y), pair, "the plan is for the songs on the decks");
            assert!(p.layers.iter().flatten().count() <= 2, "{}", crate::flow::compose::describe(&p));
            if bpm.is_none() {
                assert_eq!(crate::flow::compose::beat_layers(&p), 0, "{}", crate::flow::compose::describe(&p));
            }
            // The same pair is not planned again.
            s.flow_ready(live);
            assert!(s.flow_asking.is_none());
            let rate = 44_100.0;
            s.telemetry.decks[live].position = p.out_at * rate + 1.0;
            if let Some(a) = &mut s.auto {
                a.now = false;
                a.quick = false;
            }
            s.auto_step();
            let run = s.flow.expect("the mix starts at the plan's point");
            assert_eq!((run.from, run.to), (live, next));
            assert!(s.telemetry.decks[next].playing);
            let mut ticks = 0;
            while s.flow.is_some() && ticks < 4000 {
                ticks += 1;
                s.telemetry.decks[live].position += rate * 0.05;
                s.telemetry.decks[next].position += rate * 0.05;
                s.telemetry.decks[next].playing = true;
                s.auto_step();
                s.flow_step();
                crate::clock::pass(std::time::Duration::from_millis(50));
            }
            assert!(s.flow.is_none() && s.flow_moved.is_some(), "the mix went through in {ticks} ticks");
            assert!(s.telemetry.decks[next].playing, "the song mixed into plays on");
            assert_eq!(s.listen_live(), Some(next), "the player follows the deck that took over");
            s.telemetry.decks[live].playing = false;
            s.auto_step();
        }
    }

    /// The owner turned from the player to the DJ view mid-mix and the mix broke: the view made Flow look off, its
    /// cuts and bends were taken for the decks' own and the plan was lost. The mix now plays out as planned.
    /// The DJ view's Automix in Flow mode hands its decks to Flow; Classic keeps them Automix's own.
    #[test]
    fn dj_automix_flow_mode_drives_flow_on_the_decks() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Dj;
        s.toggle_auto();
        assert!(!s.flow_on(), "Classic is Automix's own");
        s.press(Target::MixPick(crate::settings::Opt::MixFlow, 1), 0.0, 0.0);
        assert!(s.flow_on(), "Flow mode mixes the decks with Flow");
        s.toggle_auto();
        assert!(!s.flow_on(), "stopped, the decks are the DJ's");
    }

    #[test]
    fn turning_to_the_dj_view_mid_mix_plays_the_mix_out_as_planned() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        s.listen_enqueue(Target::ListenSong(line[5] as _));
        flow_load(&mut s, 0, line[0], Some(120.0));
        s.telemetry.decks[0].playing = true;
        s.crossfader = -1.0;
        flow_load(&mut s, 1, line[1], Some(121.0));
        s.flow_plan = None;
        let mut plan = None;
        for _ in 0..4000 {
            s.flow_ready(0);
            if let Some((.., p)) = s.flow_plan {
                plan = Some(p);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let p = plan.expect("a plan comes back");
        let rate = 44_100.0;
        s.telemetry.decks[0].position = p.out_at * rate + 1.0;
        if let Some(a) = &mut s.auto {
            a.now = false;
            a.quick = false;
        }
        s.auto_step();
        let began = s.flow.expect("the mix starts");
        let own = (s.decks[1].volume, s.decks[1].knobs, s.decks[1].rate);
        let mut ticks = 0;
        while s.flow.is_some() && ticks < 4000 {
            ticks += 1;
            if s.flow.is_some_and(|r| r.at > r.plan.bars / 3.0) && s.view == View::Lib {
                s.press(Target::View(View::Dj), 0.0, 0.0);
            }
            if s.view == View::Dj {
                assert!(s.flow_on(), "the mix is still Flow's on the DJ view");
                assert_eq!(s.flow.map(|r| (r.from, r.to, r.plan.id)), Some((began.from, began.to, began.plan.id)));
            }
            s.telemetry.decks[0].position += rate * 0.05;
            s.telemetry.decks[1].position += rate * 0.05;
            s.telemetry.decks[1].playing = true;
            s.auto_step();
            s.flow_step();
            crate::clock::pass(std::time::Duration::from_millis(50));
        }
        assert_eq!(s.view, View::Dj);
        assert!(s.flow.is_none() && s.flow_moved.is_some(), "the mix went through in {ticks} ticks, not called off");
        assert_eq!(
            (s.decks[1].volume, s.decks[1].knobs, s.decks[1].rate),
            own,
            "the deck's own as the listener left it"
        );
        assert!(s.flow_on(), "the player's line goes on as Flow's on the DJ view");
    }

    /// Plans the mix out of `live` and plays it through; the plan and whether it went through to its end.
    fn flow_mix_once(s: &mut super::State, live: usize, edit: Option<f64>) -> (crate::flow::Plan, bool) {
        let next = 1 - live;
        let mut plan = None;
        for _ in 0..4000 {
            s.flow_ready(live);
            if let Some((.., p)) = s.flow_plan {
                plan = Some(p);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let p = plan.expect("a plan comes back");
        let rate = 44_100.0;
        // An edit on A after the plan: A jumps back, so the mix-out comes later in time but at the same place.
        if let Some(back) = edit {
            s.telemetry.decks[live].position = (p.out_at - back).max(0.0) * rate;
            s.auto_step();
            assert!(s.flow.is_none(), "no mix before A reaches the planned point again");
        }
        s.telemetry.decks[live].position = p.out_at * rate + 1.0;
        if let Some(a) = &mut s.auto {
            a.now = false;
            a.quick = false;
        }
        s.auto_step();
        assert!(s.flow.is_some(), "the mix starts at the plan's point: {}", crate::flow::compose::describe(&p));
        let a_frames = s.decks[live].length();
        let mut ticks = 0;
        let mut through = true;
        while s.flow.is_some() && ticks < 4000 {
            ticks += 1;
            s.telemetry.decks[live].position += rate * 0.05;
            if s.telemetry.decks[live].position >= a_frames {
                s.telemetry.decks[live].playing = false;
                through = s.flow.is_some_and(|r| r.over(r.at) || r.at >= r.plan.bars);
            }
            s.telemetry.decks[next].position += rate * 0.05;
            s.telemetry.decks[next].playing = true;
            s.auto_step();
            s.flow_step();
            crate::clock::pass(std::time::Duration::from_millis(50));
        }
        (p, through && s.flow_moved.is_some())
    }

    #[test]
    fn flow_mixes_into_a_song_not_yet_analysed_by_time_and_keeps_that_plan_once_its_beats_come() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        s.listen_enqueue(Target::ListenSong(line[5] as _));
        flow_load(&mut s, 0, line[0], Some(140.0));
        s.telemetry.decks[0].playing = true;
        // B as it loads: no grid yet, its tempo a placeholder.
        flow_load(&mut s, 1, line[1], None);
        let mut first = None;
        for _ in 0..4000 {
            s.flow_ready(0);
            if let Some((.., p)) = s.flow_plan {
                first = Some(p);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let p = first.expect("a plan");
        let d = crate::flow::compose::describe(&p);
        assert!(
            matches!(
                p.kind,
                crate::flow::Kind::Fade
                    | crate::flow::Kind::EchoOut
                    | crate::flow::Kind::DropCut
                    | crate::flow::Kind::PowerCut
            ),
            "{d}"
        );
        assert!(p.bars <= 8.0 && p.rate == [0.0; 2] && crate::flow::compose::beat_layers(&p) == 0, "{d}");
        // Its beats come in: an unbent plan still holds, so it is kept (plan once).
        if let Some(l) = &mut s.decks[1].loaded {
            l.grid = Some(sugar_analysis::Grid { bpm: 97.0, first_beat: 0.0 });
        }
        s.flow_ready(0);
        assert!(s.flow_plan.is_some_and(|(.., q)| q.kind == p.kind && q.bars == p.bars), "the plan is kept");
        let (q, through) = flow_mix_once(&mut s, 0, None);
        eprintln!("placeholder: {d}; then {}", crate::flow::compose::describe(&q));
        assert!(through, "the mix went through");
    }

    #[test]
    fn flow_mixes_end_before_the_first_song_does_even_after_an_edit_on_it() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        s.listen_enqueue(Target::ListenSong(line[5] as _));
        flow_load(&mut s, 0, line[0], Some(140.0));
        s.telemetry.decks[0].playing = true;
        flow_load(&mut s, 1, line[1], Some(97.0));
        s.flow_plan = None;
        // The plan's window, in B's slower bars, would run past A's end: it is cut to fit.
        let (p, through) = flow_mix_once(&mut s, 0, None);
        eprintln!("A ends: {}", crate::flow::compose::describe(&p));
        assert!(through, "A did not run out mid-mix");
        for t in &mut s.telemetry.decks[..2] {
            t.playing = false;
        }
        flow_load(&mut s, 1, line[2], Some(97.0));
        flow_load(&mut s, 0, line[3], Some(140.0));
        s.telemetry.decks[0].playing = true;
        let (_, through) = flow_mix_once(&mut s, 0, Some(40.0));
        assert!(through, "after an edit on A the mix still goes through");
    }

    #[test]
    fn a_control_left_off_glides_home_in_a_bar_and_stops_there() {
        let (mut v, home) = (0.2f64, 1.0f64);
        // A bar at 120 BPM is 2 s; ticks of 8 ms.
        let step = 0.008 * 120.0 / 240.0;
        let mut ticks = 0;
        while (v - home).abs() > 1e-12 && ticks < 1000 {
            let next = super::home_glide(v, home, 0.8, step);
            assert!(next > v && next <= home);
            v = next;
            ticks += 1;
        }
        assert!((240..=252).contains(&ticks), "{ticks} ticks");
    }

    #[test]
    fn flow_plans_only_into_the_song_that_is_really_on_the_next_deck() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[0].load_number = 1;
        play_on(&mut s, 0, line[0], 200);
        // The song just mixed out of is still on deck 1 while the next one loads over it.
        s.decks[1].load_number = 2;
        s.decks[1].loaded = Some(song_of(&s, line[1], 200));
        s.decks[1].asked = Some(s.entries[line[2]].clone());
        s.flow_ready(0);
        assert!(s.flow_plan.is_none(), "no plan into the song that just ended");
        assert!(s.flow_coming(1).is_some());
        s.decks[1].loaded = Some(song_of(&s, line[2], 200));
        assert!(s.flow_coming(1).is_none(), "the asked song is on its deck");
        s.decks[1].loading = true;
        assert!(s.flow_coming(1).is_some(), "a deck still loading is waited for");
    }

    #[test]
    fn a_queued_song_played_now_readies_the_one_after_on_the_other_deck() {
        use super::*;
        let (mut s, _) = looked(8);
        s.view = View::Lib;
        let line: Vec<usize> = (0..8).filter_map(|n| s.listen_at(n)).collect();
        s.decks[1].load_number = 3;
        s.decks[1].loaded = Some(song_of(&s, line[0], 60));
        s.listen.spent[1] = 3;
        let up = s.up_track(line[5] as u32).unwrap();
        s.listen_up(up, None);
        let next = readied_after(&mut s, line[5]);
        assert_eq!(next, Some(s.entries[line[6]].title.to_string()));
    }

    fn opened_list(n: usize) -> State {
        let mut s = State::new(None, |_| None, None, 48_000);
        let rows: Vec<sugar_net::Hit> = (0..n)
            .map(|i| sugar_net::Hit { id: format!("{i}"), title: format!("song {i}"), ..Default::default() })
            .collect();
        s.listen.online.open_list(
            "Liked",
            (crate::hub::Service::YouTube, "liked"),
            false,
            move |_: &mut dyn FnMut(Vec<sugar_net::Hit>) -> bool| Some(rows),
            0.0,
        );
        for _ in 0..2000 {
            s.listen.online.poll();
            if s.listen.online.page().is_some_and(|p| !p.loading) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        s
    }

    fn line_ids(s: &mut State, n: usize) -> Vec<String> {
        (0..n).map_while(|_| s.listen_line_next()).map(|(h, _)| h.id).collect()
    }

    #[test]
    fn a_row_of_an_opened_list_plays_and_the_rows_below_follow_in_order() {
        let mut s = opened_list(6);
        s.listen.repeat = crate::listen::REPEAT_OFF;
        s.listen.up_next = vec![crate::listen::Up::Track("sample:0".into())];
        s.listen_online(crate::listen::browse::PAGE, 2);
        assert_eq!(s.listen.up_next.len(), 1, "the songs asked for by hand stay after a tap on a list row");
        assert_eq!(line_ids(&mut s, 9), ["3", "4", "5"], "the list goes on down from the row tapped");
        assert!(s.listen.online.line.is_none(), "with no repeat the list ends and songs like the last follow");
    }

    #[test]
    fn the_same_row_asked_again_before_it_sounds_is_one_fetch() {
        let mut s = opened_list(3);
        s.listen_online(crate::listen::browse::PAGE, 1);
        let first = s.listen_start;
        assert!(first.is_some());
        s.listen_online(crate::listen::browse::PAGE, 1);
        assert_eq!(s.listen_start, first, "no second fetch began");
        s.listen_online(crate::listen::browse::PAGE, 2);
        assert_ne!(s.listen_start, first, "another row is fetched");
    }

    #[test]
    fn a_row_coming_after_the_tap_is_played_in_its_turn() {
        let mut s = opened_list(3);
        s.listen_online(crate::listen::browse::PAGE, 1);
        s.listen.online.pages.last_mut().unwrap().loading = true;
        assert_eq!(line_ids(&mut s, 9), ["2"]);
        assert!(s.listen.online.line.is_some(), "while rows still come the line waits for them");
        let late = sugar_net::Hit { id: "3".into(), title: "song 3".into(), ..Default::default() };
        s.listen.online.pages.last_mut().unwrap().top.push(late);
        assert_eq!(line_ids(&mut s, 1), ["3"], "a row that came later plays when its turn comes");
    }

    #[test]
    fn a_shuffled_list_plays_every_row_once_and_repeat_all_starts_it_over() {
        let mut s = opened_list(50);
        s.listen.shuffle = Some((0, 1));
        s.listen_online(crate::listen::browse::PAGE, 7);
        let mut got = line_ids(&mut s, 49);
        got.push("7".into());
        got.sort_by_key(|i| i.parse::<usize>().unwrap());
        let all: Vec<String> = (0..50).map(|i| i.to_string()).collect();
        assert_eq!(got, all, "shuffled, every row plays once");
        s.listen.shuffle = None;
        s.listen.repeat = crate::listen::REPEAT_ALL;
        s.listen_online(crate::listen::browse::PAGE, 48);
        assert_eq!(line_ids(&mut s, 3), ["49", "0", "1"], "repeat-all starts the list over at its end");
    }

    #[test]
    fn a_list_of_one_row_is_not_played_over_and_over() {
        let mut s = opened_list(1);
        s.listen.repeat = crate::listen::REPEAT_ALL;
        s.listen_online(crate::listen::browse::PAGE, 0);
        assert!(line_ids(&mut s, 3).is_empty(), "songs like it follow instead of the same one again");
    }

    #[test]
    fn a_shuffled_list_still_coming_plays_every_row_once() {
        let mut s = opened_list(100);
        s.listen.repeat = crate::listen::REPEAT_OFF;
        s.listen.shuffle = Some((0, 1));
        s.listen_online(crate::listen::browse::PAGE, 37);
        s.listen.online.pages.last_mut().unwrap().loading = true;
        let mut got = vec!["37".to_owned()];
        for page in 0..9 {
            got.extend(line_ids(&mut s, 50));
            let top = &mut s.listen.online.pages.last_mut().unwrap().top;
            let first = 100 + page * 100;
            top.extend((first..first + 100).map(|i| sugar_net::Hit { id: i.to_string(), ..Default::default() }));
        }
        s.listen.online.pages.last_mut().unwrap().loading = false;
        got.extend(line_ids(&mut s, 2000));
        let mut once = got.clone();
        once.sort();
        once.dedup();
        assert_eq!((got.len(), once.len()), (1000, 1000), "1000 songs played, none twice");
    }

    #[test]
    fn a_tap_on_a_row_of_a_long_list_copies_none_of_its_rows() {
        let mut s = opened_list(5000);
        s.listen.failed_in_row = 6;
        s.listen.retry_at = Some(std::time::Instant::now() + std::time::Duration::from_secs(64));
        let made = crate::bench::allocs(|| s.listen_online(crate::listen::browse::PAGE, 0));
        assert!(made < 100, "a tap made {made} allocations");
        assert_eq!((s.listen.failed_in_row, s.listen.retry_at), (0, None), "the tap starts the wait over");
    }

    #[test]
    fn the_shuffle_of_an_opened_list_plays_it_shuffled() {
        let mut s = opened_list(40);
        s.press(Target::ListenListShuffle, 0.0, 0.0);
        let line = s.listen.online.line.clone().expect("Shuffle starts the list");
        assert!(line.shuffle.is_some() && s.listen.shuffle.is_some(), "the order is shuffled");
        let mut got = line_ids(&mut s, 39);
        got.sort();
        got.dedup();
        assert_eq!(got.len(), 39, "every other row comes once");
    }

    /// Draws an opened account list with its Play and Shuffle pills, upright phone and laptop, in `/tmp/line2/`.
    #[test]
    #[ignore = "draws on a GPU and writes pictures"]
    fn pictures_of_an_opened_list() {
        let dir = std::path::Path::new("/tmp/line2");
        std::fs::create_dir_all(dir).unwrap();
        let sizes = [("phone-upright", (1080.0, 2316.0, 2.6)), ("laptop", (1920.0, 1080.0, 1.0))];
        for ((name, (w, h, scale)), queue) in sizes.into_iter().flat_map(|z| [(z, false), (z, true)]) {
            let mut s = opened_list(30);
            s.view = View::Lib;
            if queue {
                s.listen.up_next = vec![crate::listen::Up::Track("sample:0".into())];
                s.listen_online(crate::listen::browse::PAGE, 3);
                (s.listen.open, s.listen.queue) = (true, true);
            }
            let name = if queue { format!("{name}-queue") } else { name.to_owned() };
            let mut p = sugar_ui::Painter::new(sugar_ui::Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
            let mut r = sugar_ui::Renderer::offscreen(w as u32, h as u32).expect("a software GPU");
            for _ in 0..90 {
                s.tick();
                p.begin(scale);
                crate::sugar::paint(&mut p, &mut s, w / scale, h / scale);
            }
            let ground = p.ground();
            r.render(&mut p, ground);
            r.read(|px| {
                let mut out = format!("P6\n{} {}\n255\n", px.width, px.height).into_bytes();
                for row in px.bytes.chunks(px.stride).take(px.height as usize) {
                    for b in row[..px.width as usize * 4].chunks(4) {
                        out.extend_from_slice(&[b[2], b[1], b[0]]);
                    }
                }
                std::fs::write(dir.join(format!("{name}.ppm")), out).unwrap();
            });
        }
    }

    #[test]
    fn the_queue_shows_the_next_forty_of_the_list_after_the_songs_queued_by_hand() {
        let mut s = opened_list(100);
        s.listen.up_next = vec![crate::listen::Up::Track("sample:0".into())];
        s.listen_online(crate::listen::browse::PAGE, 10);
        assert_eq!(s.listen_lined_count(40), 40);
        assert_eq!(s.listen_lined(0).map(|h| h.id.as_str()), Some("11"));
        assert_eq!(s.listen_movable().len(), 1, "only the songs queued by hand move; the list's rows are shown");
        s.listen_line_jump(4);
        assert_eq!(line_ids(&mut s, 1), ["16"], "a tap on a list row in the queue goes on from there");
    }
}

#[cfg(test)]
mod mix_tempo {
    use super::*;

    #[test]
    fn a_grid_read_at_4_3_of_the_catalogue_is_set_to_its_tempo() {
        let mut s = State::new(None, |_| None, None, 48_000);
        for (d, (title, grid, cat)) in [("A", 94.1, 94.0), ("PULVO", 123.3, 92.0)].into_iter().enumerate() {
            let e = crate::library::file(format!("/nowhere/{title}.m4a").into(), title, "", "");
            let key = entry_key(&e);
            let mut l = Loaded::drawn(e, 60, Default::default());
            l.grid = Some(sugar_analysis::Grid { bpm: grid, first_beat: 480.0 });
            s.decks[d].loaded = Some(l);
            s.decks[d].grid_fit = 1.0;
            s.decks[d].downs = vec![0.0, 1.95, 3.9];
            let meta = crate::flow::meta::Meta { bpm: cat, ..Default::default() };
            s.profiles.put(&key, crate::flow::perceive::Profile { meta: Some(meta), ..Default::default() });
        }
        s.rescale_misread(0);
        s.rescale_misread(1);
        let g = |s: &State, d: usize| s.decks[d].loaded.as_ref().and_then(|l| l.grid).unwrap();
        assert_eq!((g(&s, 0).bpm, g(&s, 1).bpm, g(&s, 1).first_beat), (94.1, 92.0, 480.0));
        assert!((s.aura_of(1).unwrap().bar - 240.0 / 92.0).abs() < 1e-9, "its bars run on the new beats");
        s.rescale_misread(1);
        assert_eq!(s.decks[1].grid_undo.len(), 1, "set once");
    }

    /// The picker reads a song's grid on another metric level by its catalogue: the log's MIAMI (171.6 read,
    /// 86 said), Thelei Tattoo (93.3 for 140), Beverly Hills (134.6 for 100).
    #[test]
    fn the_picker_halves_a_double_time_grid() {
        let mut s = State::new(None, |_| None, None, 48_000);
        (s.entries, s.meta) = (Vec::new(), Vec::new());
        for (title, read, said) in [
            ("MIAMI", 171.6, 86.0),
            ("Bonnie", 170.0, 170.0),
            ("New", 97.1, 0.0),
            ("Thelei", 93.3, 140.0),
            ("Beverly", 134.6, 100.0),
        ] {
            let e = crate::library::file(format!("/nowhere/{title}.m4a").into(), title, "a", "m");
            let key = entry_key(&e);
            s.entries.push(e);
            s.meta.push(Some(crate::library::Meta { bpm: read, key: None, secs: 133.0 }));
            let meta = crate::flow::meta::Meta { bpm: said, ..Default::default() };
            s.profiles.put(&key, crate::flow::perceive::Profile { meta: Some(meta), ..Default::default() });
        }
        let pool = s.flow_pool();
        let bpm: Vec<f32> = pool.iter().map(|x| x.bpm).collect();
        assert_eq!(bpm, [86.0, 170.0, 97.1, 140.0, 100.0]);
    }

    /// The deck held paused until A's line starts it is no stop; once its start is due, it is.
    #[test]
    fn a_deck_held_for_as_line_is_not_armed_past_its_start() {
        let mut s = State::new(None, |_| None, None, 48_000);
        assert_eq!(s.armed(), None);
        s.flow_start_at = Some(crate::flow::timing::Start { to: 1, from: 0, lead: 0.0, at: 0.0 });
        s.flow_begun = Some(crate::clock::now() + std::time::Duration::from_secs(5));
        assert_eq!(s.armed(), Some(1));
        s.flow_begun = Some(crate::clock::now() - std::time::Duration::from_millis(1));
        assert_eq!(s.armed(), None, "due: a quiet deck then is a stop");
    }

    /// Turned on its side mid-line, the player's Flow line stays Flow's on the decks' page.
    #[test]
    fn the_players_flow_line_stays_flows_in_the_dj_view() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.settings.set(crate::settings::Opt::ListenMix, crate::settings::LISTEN_FLOW);
        s.settings.set(crate::settings::Opt::MixFlow, 0);
        s.view = View::Lib;
        s.auto = Some(Auto::new(false));
        s.auto_step();
        assert!(s.flow_on());
        s.view = View::Dj;
        s.auto_step();
        assert!(s.flow_on(), "the line carries over");
        s.auto = Some(Auto::new(false));
        assert!(!s.flow_on(), "Automix started on the decks keeps their own mode");
    }

    #[test]
    fn a_deck_asked_to_play_stays_playing_until_the_engine_tells_of_it() {
        let mut s = State::new(None, |_| None, None, 48_000);
        s.send(Command::Play(1, true));
        s.telemetry.decks[1].playing = false;
        hold_asked(&mut s.play_asked, &mut s.telemetry.decks);
        assert!(s.telemetry.decks[1].playing, "the engine's stale word is not a stop");
        hold_asked(&mut s.play_asked, &mut s.telemetry.decks);
        assert!(s.play_asked[1].is_none(), "told of it, the engine is believed again");
        s.telemetry.decks[1].playing = false;
        hold_asked(&mut s.play_asked, &mut s.telemetry.decks);
        assert!(!s.telemetry.decks[1].playing, "a stop after it is one");
    }

    #[test]
    fn a_pause_mid_mix_holds_both_decks_and_the_mix_plays_none_again() {
        let mut s = State::new(None, |_| None, None, 48_000);
        for d in 0..2 {
            s.decks[d].loaded =
                Some(Loaded::drawn(crate::library::file("/nowhere/x.m4a".into(), "x", "", ""), 60, Default::default()));
            s.telemetry.decks[d].playing = true;
        }
        s.auto = Some(Auto { fade: Some((0, 0.0, 48_000.0)), ..Auto::new(false) });
        s.listen_toggle();
        assert!(s.telemetry.decks.iter().all(|t| !t.playing), "both paused");
        assert!(s.held());
        s.auto_step();
        assert!(s.telemetry.decks.iter().all(|t| !t.playing), "the mix plays nothing again");
        s.listen_toggle();
        assert!(s.telemetry.decks[1].playing && !s.telemetry.decks[0].playing, "the song mixed into goes on");
        s.listen_toggle();
        assert!(s.telemetry.decks.iter().all(|t| !t.playing), "one press, one pause");
    }

    #[test]
    fn a_deck_takes_the_tempo_of_the_mix_song_it_plays() {
        use sugar_net::youtube::Segment;
        let mut frames = crate::mix::tests::clicks(120.0, 30, 0);
        frames.extend(crate::mix::tests::clicks(128.0, 30, 0));
        let sound = Arc::new(djsugar_engine::Audio::from_frames(48_000, frames));
        let file = std::path::PathBuf::from("/nowhere/Tempo Mix [tempomix123].m4a");
        let seg = |start_s, title: &str| Segment { start_s, artist: String::new(), title: title.into() };
        crate::mix::know(&file, vec![seg(0, "One"), seg(30, "Two")]);
        let mut s = State::new(None, |_| None, None, 48_000);
        let mut l = Loaded::drawn(crate::library::file(file.clone(), "Tempo Mix", "", ""), 60, Default::default());
        l.grid = Some(sugar_analysis::Grid { bpm: 124.0, first_beat: 0.0 });
        s.decks[0].loaded = Some(l);
        crate::mix::hear(&file, &sound);
        let bpm = |s: &mut State, at: f64| {
            s.telemetry.decks[0].position = 48_000.0 * at;
            s.follow_mixes();
            s.decks[0].beat().map(|(g, _)| g.bpm).unwrap_or_default()
        };
        let began = std::time::Instant::now();
        while (bpm(&mut s, 10.0) - 124.0).abs() < 0.01 && began.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!((bpm(&mut s, 10.0) - 120.0).abs() < 0.6, "in the first song");
        assert!((bpm(&mut s, 45.0) - 128.0).abs() < 0.6, "after crossing into the second");
        assert!((bpm(&mut s, 5.0) - 120.0).abs() < 0.6, "back in the first");
    }
}

/// Flow's automation lane for `[group],item`: breakpoints in beats on `clock`, played sample by sample
/// in the engine until done or until a hand moves the control. False if the control is unknown.
pub fn send_lane(
    group: &str,
    item: &str,
    clock: djsugar_engine::automation::LaneClock,
    points: djsugar_engine::automation::Points,
) -> bool {
    djsugar_engine::automation::send_lane(group, item, clock, points)
}

/// The controls a Flow mix may play as lanes, for calling them off.
fn flow_lane_keys(run: &crate::flow::Run) -> Vec<(String, &'static str)> {
    let mut keys = vec![("[Master]".to_owned(), "crossfader")];
    for d in [run.from, run.to] {
        keys.push((djsugar_engine::deck_group(d), "rate"));
        keys.extend(["parameter1", "parameter2", "parameter3"].map(|p| (djsugar_engine::eq_group(d), p)));
        keys.extend((0..4).map(|k| (djsugar_engine::stem_group(d, k), "volume")));
    }
    keys.push((djsugar_engine::quick_effect_group(run.from), "super1"));
    keys.push((djsugar_engine::deck_group(run.from), "loop_enabled"));
    keys.extend(["brake", "spinback", "spinback_rate"].map(|i| (djsugar_engine::deck_group(run.from), i)));
    keys.push((djsugar_engine::deck_group(run.to), "pitch"));
    keys
}

/// The clock of deck `d`'s moves in a plan out of deck `from`: its track's own beat grid, counted from the second
/// its window starts at, so a bar of the window is a bar of its own meter whatever its tempo changes.
fn window_clock(plan: &crate::flow::Plan, from: usize, d: usize) -> djsugar_engine::automation::LaneClock {
    let (at, per_bar) = if d == from { (plan.out_at, plan.meter[0]) } else { (plan.in_at, plan.meter[1]) };
    djsugar_engine::automation::LaneClock::DeckFrom(d, at, per_bar)
}

/// The pad effect slot Flow's echo plays in for deck `d`.
fn echo_slot(d: usize) -> String {
    djsugar_engine::effect_group(djsugar_engine::pad_fx_unit(d), 0)
}

/// The deck's loop roll pad for `size` beats.
fn roll_pad(size: f64) -> String {
    format!("beatlooproll_{}_activate", djsugar_engine::size_name(size))
}

/// Stops Flow's lane on `[group],item`, or all of them with `None`.
pub fn clear_lane(key: Option<(&str, &str)>) -> bool {
    djsugar_engine::automation::clear_lane(key)
}
