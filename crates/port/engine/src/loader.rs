//! Loads tracks off the audio thread: a track goes on its deck as soon as its file is opened, and plays while
//! the rest decodes. The waveform fills in as the audio is analysed, and the tempo and beat grid follow when the
//! analysis is done. Results are cached on disk, so a track loaded again has its waveform and tempo at once.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::analysis::{Analyser, Analysis, TempoHint, analyse, detect_key};
use crate::beats::BeatGrid;
use crate::beats::GridEdit;
use crate::beatthis;
use crate::cache;
use crate::cover::{self, Cover};
use crate::decode::{Decoder, decode};
use crate::engine::{Command, EngineInput, Returned};
use crate::key;
use crate::phrases;
use crate::scan;
use crate::separation;
use crate::stems::{self, StemSource};
use crate::synth;
use crate::track::{Audio, LibraryInfo, Source, Track};
use crate::{LoadedTracks, NUM_DECKS};

/// How often a growing waveform is handed to the UI while analysing.
const WAVEFORM_UPDATE: Duration = Duration::from_millis(200);

/// Produces the playable copy of `track` in one go: audio, waveform, tempo
/// and first beat.
pub fn prepare(track: &Track) -> Result<Track, String> {
    let audio = match &track.source {
        Source::Synth { seed } => synth::render(track, *seed),
        Source::File(path) => decode(path)?,
    };
    let analysis = analyse(&audio, analysis_hint(track));
    if let Some(l) = analysis.loudness {
        audio.set_loudness(l);
    }
    let detected = key_is_detected(track);
    Ok(analysed(track, Arc::new(audio), analysis, detected))
}

/// The tempo analysis keeps for `track` (see [`crate::analysis::tag_tempo`]):
/// the library's, unless an earlier analysis found it. A tempo the analysis
/// got wrong would otherwise hold every later one to it, Beat This!'s too.
fn tempo_hint(track: &Track) -> Option<f64> {
    (track.bpm > 0.0 && !track.info.grid_analysed).then_some(track.bpm)
}

/// What analysis is told about `track`: the tempo it keeps and the genre
/// that picks the octave a detected tempo is read in.
fn analysis_hint(track: &Track) -> TempoHint {
    TempoHint { bpm: tempo_hint(track), genre: track.genre.clone() }
}

/// Whether `track`'s key is for analysis to find: it has none, or an
/// earlier analysis found it. A key from tags or another app stays.
fn key_is_detected(track: &Track) -> bool {
    let Source::File(path) = &track.source else {
        return false;
    };
    if track.key.is_empty() {
        return true;
    }
    match track.info.key_detected {
        Some(d) => d,
        // Not recorded: a key the file's tags don't carry came from analysis.
        None => scan::read_key(path).is_empty(),
    }
}

/// `track` with its audio and analysis. Unless `detected` (see
/// [`key_is_detected`]), its own key wins, as the tempo from tags does.
fn analysed(track: &Track, audio: Arc<Audio>, analysis: Analysis, detected: bool) -> Track {
    let mut t = with_analysis(track, &analysis, detected);
    t.duration = audio.duration();
    t.waveform = Arc::new(analysis.waveform);
    t.audio = Some(audio);
    t
}

/// `track` with the tempo, grid and key `analysis` found, as [`analysed`]
/// gives them.
fn with_analysis(track: &Track, analysis: &Analysis, detected: bool) -> Track {
    let mut info = track.info.clone();
    let key = match analysis.key {
        Some(k) if detected => {
            info.key_detected = Some(true);
            k.camelot()
        }
        _ => {
            if !track.key.is_empty() && info.key_detected.is_none() {
                info.key_detected = Some(detected);
            }
            track.key.clone()
        }
    };
    let mut t = Track { key, info, ..track.clone() };
    with_grid(&mut t, track, analysis);
    t
}

/// Analyses `track` away from the decks (background analysis): its cached analysis when there is one, else the file is decoded and analysed and the result cached, as loading it on a deck would. A key found by
/// another detector is found again. With `fresh` (the DJ asked), the file is analysed again whatever the cache holds, and a grid the library got from an earlier analysis may be replaced; a grid the DJ edited or
/// an import brought, and a key from tags, an import or the DJ, still stay. The track comes back with its tempo, grid, key and detected phrases (unless it has imported ones), and without audio or waveform.
pub fn analyse_file(track: &Track, fresh: bool) -> Result<Track, String> {
    analyse_file_keeping(track, fresh).map(|(t, _)| t)
}

/// `analyse_file`, also handing back the analysis it used.
pub fn analyse_file_keeping(track: &Track, fresh: bool) -> Result<(Track, Analysis), String> {
    let Source::File(path) = &track.source else {
        return Err("not a file".into());
    };
    let detected = key_is_detected(track);
    let detector = key::detector();
    let mut base = track.clone();
    if fresh && base.info.grid_analysed && !base.info.grid_locked {
        base.info.fixed_grid = false;
        base.grid = BeatGrid::default();
    }
    // Afresh, the tempo is found without the library's as a hint.
    let hint = TempoHint { bpm: tempo_hint(track).filter(|_| !fresh), genre: track.genre.clone() };
    let cached = if fresh { None } else { cache::load(path) };
    let mut audio = None;
    let mut analysis = match cached {
        Some(c) if !(detected && c.key_detector != detector) => c,
        cached => {
            let decoded = audio.insert(decode(path)?);
            match cached {
                Some(mut c) => {
                    c.key = detect_key(decoded, detector).or(c.key);
                    c.key_detector = detector;
                    c
                }
                None => analyse(decoded, hint.clone()),
            }
        }
    };
    let mut changed = audio.is_some();
    if beatthis::wanted(&analysis) && grid_replaceable(&base) {
        let decoded = match audio.take() {
            Some(a) => a,
            None => decode(path)?,
        };
        match beatthis::refine(&mut analysis, &decoded, hint) {
            Ok(()) => {
                changed = true;
                base.info.fixed_grid = false;
            }
            Err(e) => crate::note(&format!("no beats from Beat This!: {e}")),
        }
    }
    if changed {
        cache::store(path, &analysis);
    }
    let mut t = with_analysis(&base, &analysis, detected);
    let finest = analysis.waveform.levels.first().map_or(0, Vec::len);
    if t.duration <= 0.0 && analysis.waveform.bins_per_second > 0.0 && finest > 0 {
        t.duration = finest as f64 / analysis.waveform.bins_per_second;
    }
    if !phrases::imported(&t) {
        t.waveform = Arc::new(std::mem::take(&mut analysis.waveform));
        let found = phrases::to_markers(&phrases::detect(&t), t.duration);
        t.info.markers = phrases::with_phrases(&t.info.markers, found);
        analysis.waveform = Arc::try_unwrap(std::mem::take(&mut t.waveform)).unwrap_or_else(|w| (*w).clone());
    }
    Ok((t, analysis))
}

/// Whether a new analysis may replace `track`'s grid: it has none from the
/// library, or the one it has came from an earlier analysis (not the DJ or
/// an import), and the DJ hasn't locked it.
fn grid_replaceable(track: &Track) -> bool {
    !track.info.grid_locked && (!track.info.fixed_grid || track.info.grid_analysed)
}

/// Gives `t` the beat grid it should play with: a grid from the library is
/// kept as the DJ left it, the synthesiser knows exactly where its beats
/// are, and anything else takes the analysis.
fn with_grid(t: &mut Track, base: &Track, analysis: &Analysis) {
    if base.info.fixed_grid || base.info.grid_locked {
        // A grid kept as the DJ left it still takes the bars heard, on the same moments.
        let heard = &analysis.grid;
        let downs: Vec<f64> = heard.bar_beats().iter().map(|&b| heard.seconds_at(b)).collect();
        if !downs.is_empty() && t.beat_grid().bar_beats().is_empty() {
            let grid = t.beat_grid().with_downbeats(&downs);
            t.set_grid(grid);
        }
        shape_bars(t);
        return;
    }
    match base.source {
        Source::Synth { .. } => t.bpm = analysis.bpm,
        Source::File(_) if !analysis.grid.is_empty() => t.set_grid(analysis.grid.clone()),
        Source::File(_) => {
            t.bpm = analysis.bpm;
            t.first_beat = analysis.first_beat;
        }
    }
    t.info.grid_unsure = analysis.grid_unsure;
    t.info.grid_fit = analysis.grid_fit;
    t.info.grid_from = "analysis".into();
    shape_bars(t);
}

/// Shapes `t`'s bars from its beats' accents (its low and mid level on each beat): bars guessed where none were
/// heard, and the groups inside odd bars.
pub(crate) fn shape_bars(t: &mut Track) {
    let grid = t.beat_grid();
    let Some(slices) = t.waveform.levels.first().filter(|s| !s.is_empty()) else { return };
    let per = t.waveform.bins_per_second;
    if grid.markers().is_empty() || per <= 0.0 || t.duration <= 0.0 {
        return;
    }
    let first = t.beat_at(0.0).ceil();
    let last = t.beat_at(t.duration).floor();
    let accents: Vec<f32> = (0..(last - first).max(0.0) as usize)
        .map(|i| {
            let s = t.seconds_at(first + i as f64);
            let b = slices[((s * per) as usize).min(slices.len() - 1)];
            f32::from(b[4]) + f32::from(b[5])
        })
        .collect();
    let shaped = grid.with_accents(&accents, first);
    t.set_grid(shaped);
}

/// A scratch for a deck, on its way to the engine.
pub(crate) type Scratch = (usize, Box<crate::scratch::ScratchGesture>);

pub(crate) struct LoadRequest {
    pub deck: usize,
    pub track: Arc<Track>,
}

/// What the loading threads share.
struct Shared {
    input: Mutex<EngineInput>,
    loaded: LoadedTracks,
    /// Counts load requests per deck; a load that is no longer the latest stops.
    generation: [AtomicU64; NUM_DECKS],
    alerts: crate::Alerts,
}

/// Whether two copies of a track share their audio, i.e. are the same load.
fn same_load(a: &Track, b: &Track) -> bool {
    match (&a.audio, &b.audio) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        _ => false,
    }
}

impl Shared {
    fn send(&self, cmd: Command) {
        Self::send_locked(&mut self.input.lock().unwrap(), cmd, &self.loaded);
    }

    fn send_locked(input: &mut EngineInput, mut cmd: Command, loaded: &LoadedTracks) {
        // The queue only fills if the audio callback has stalled; wait it out.
        while let Err(c) = input.send(cmd) {
            cmd = c;
            std::thread::sleep(Duration::from_millis(5));
            Self::collect_locked(input, loaded);
        }
    }

    /// Frees tracks the engine is done with, and takes ejected tracks off the
    /// list the UI shows (unless a newer track has already replaced them).
    /// How many things came back.
    fn collect(&self) -> usize {
        Self::collect_locked(&mut self.input.lock().unwrap(), &self.loaded)
    }

    fn collect_locked(input: &mut EngineInput, loaded: &LoadedTracks) -> usize {
        let mut came = 0;
        for r in input.collect_garbage() {
            came += 1;
            match r {
                Returned::Ejected { deck, track } => {
                    let mut l = loaded.write().unwrap();
                    if l[deck].as_ref().is_some_and(|t| same_load(t, &track)) {
                        l[deck] = None;
                    }
                }
                Returned::GridEdit { deck, track, edit, seconds } => {
                    if let Some(t) = edit_grid(loaded, deck, &track, edit, seconds) {
                        Self::send_locked(input, Command::Regrid { deck, track: t }, loaded);
                    }
                }
                Returned::LatencyHeard { heard, rate } => {
                    // A calibration of the outputs leaves the input's own delay as it was.
                    if crate::output::calibrated(&heard, rate) {
                        Self::send_locked(input, Command::Calibrated(heard), loaded);
                        continue;
                    }
                    let frames = crate::round_trip::delay(&crate::round_trip::probe(rate), &heard);
                    Self::send_locked(input, Command::LatencyMeasured { heard, frames }, loaded);
                }
                Returned::PrepareTimecode(n) => {
                    std::thread::spawn(move || djsugar_timecode::FORMATS[n].prepare());
                }
                Returned::Enhanced { deck, heard } => {
                    crate::note(&format!("sound on deck {}: {heard}.", deck + 1));
                }
                Returned::Done(_) | Returned::Scratched(_) => {}
            }
        }
        came
    }

    /// Puts `track` on its deck, unless a newer load for the deck has started.
    fn put_on_deck(&self, deck: usize, generation: u64, track: Arc<Track>) -> bool {
        // Holding the engine's queue keeps loads reaching it in order. (Always
        // take the queue before the list of loaded tracks, never the reverse.)
        let mut input = self.input.lock().unwrap();
        if !self.is_latest(deck, generation) {
            return false;
        }
        self.loaded.write().unwrap()[deck] = Some(track.clone());
        Self::send_locked(&mut input, Command::Load { deck, track }, &self.loaded);
        true
    }

    /// Replaces the UI's copy of a track already on `deck` with a newer one
    /// (a fuller waveform, or the finished analysis). False if the deck has
    /// moved on.
    fn update(&self, deck: usize, track: &Arc<Track>) -> bool {
        let mut l = self.loaded.write().unwrap();
        match &l[deck] {
            Some(t) if same_load(t, track) => {
                // A cover found or changed (see `AudioEngine::set_cover`)
                // since `track` was made stays.
                l[deck] = Some(match &t.cover {
                    Some(c) if !track.cover.as_ref().is_some_and(|n| Arc::ptr_eq(c, n)) => {
                        Arc::new(Track { cover: Some(c.clone()), ..(**track).clone() })
                    }
                    _ => track.clone(),
                });
                true
            }
            _ => false,
        }
    }

    /// Changes the UI's copy of the track loaded as `load` on `deck`, if it
    /// is still there.
    fn modify(&self, deck: usize, load: &Track, change: impl FnOnce(&mut Track)) {
        let mut l = self.loaded.write().unwrap();
        if let Some(t) = l[deck].as_ref().filter(|t| same_load(t, load)) {
            let mut t = (**t).clone();
            change(&mut t);
            l[deck] = Some(Arc::new(t));
        }
    }

    fn is_latest(&self, deck: usize, generation: u64) -> bool {
        self.generation[deck].load(Ordering::Acquire) == generation
    }
}

/// Grids replaced by edits, newest last, per deck, for undo. Cleared when
/// another track is loaded.
static UNDO: Mutex<[Vec<(usize, BeatGrid)>; NUM_DECKS]> = Mutex::new([const { Vec::new() }; NUM_DECKS]);

/// When each deck's grid was last dragged, so a drag is one undo step.
static LAST_DRAG: Mutex<[Option<Instant>; NUM_DECKS]> = Mutex::new([None; NUM_DECKS]);
/// A pause this long ends a drag.
const DRAG_PAUSE: Duration = Duration::from_millis(600);

/// Most edits kept for undo per deck.
const UNDO_DEPTH: usize = 64;

/// Applies a beat grid edit to the track loaded on `deck`, if it is still `track`. The edited
/// grid is the DJ's from now on: re-analysis keeps it. A locked grid takes no edits but
/// unlocking; resetting gives back the grid the analysis found (from the cache).
fn edit_grid(loaded: &LoadedTracks, deck: usize, track: &Track, edit: GridEdit, seconds: f64) -> Option<Arc<Track>> {
    let mut l = loaded.write().unwrap();
    let current = l[deck].as_ref().filter(|t| same_load(t, track))?.clone();
    let mut t = (*current).clone();
    match edit {
        GridEdit::Lock(on) => {
            if on == current.info.grid_locked {
                return None;
            }
            t.info.grid_locked = on;
            let t = Arc::new(t);
            l[deck] = Some(t.clone());
            return Some(t);
        }
        // A locked grid stays as it is.
        _ if current.info.grid_locked => return None,
        GridEdit::Reset => {
            let Source::File(path) = &current.source else {
                return None;
            };
            let analysed = cache::load(path).filter(|a| !a.grid.is_empty())?;
            if current.info.grid_analysed && analysed.grid == current.grid {
                return None;
            }
            t.set_grid(analysed.grid);
            shape_bars(&mut t);
            t.info.fixed_grid = false;
            t.info.grid_analysed = true;
            t.info.grid_from = "analysis".into();
            t.info.grid_unsure = analysed.grid_unsure;
            t.info.grid_fit = analysed.grid_fit;
            let t = Arc::new(t);
            l[deck] = Some(t.clone());
            return Some(t);
        }
        _ => {}
    }
    let mut undo = UNDO.lock().unwrap();
    let history = &mut undo[deck];
    history.retain(|(id, _)| *id == current.id);
    let grid = match edit {
        GridEdit::Undo => history.pop()?.1,
        _ => {
            let before = current.beat_grid();
            if before.is_empty() {
                return None;
            }
            let after = before.edited(edit, seconds);
            if after == before {
                return None;
            }
            // A drag moves the grid a little many times: the moves that
            // follow one another closely are one step to undo.
            let mut last_drag = LAST_DRAG.lock().unwrap();
            let dragging = matches!(edit, GridEdit::Drag(_))
                && last_drag[deck].is_some_and(|t| t.elapsed() < DRAG_PAUSE)
                && history.last().is_some_and(|(id, _)| *id == current.id);
            last_drag[deck] = matches!(edit, GridEdit::Drag(_)).then(Instant::now);
            if !dragging {
                history.push((current.id, before));
                if history.len() > UNDO_DEPTH {
                    history.remove(0);
                }
            }
            after
        }
    };
    t.set_grid(grid);
    shape_bars(&mut t);
    t.info.fixed_grid = true;
    t.info.grid_from = "user".into();
    t.info.grid_unsure = false;
    // The DJ's own grid: as sure as a grid gets.
    t.info.grid_fit = 1.0;
    let t = Arc::new(t);
    l[deck] = Some(t.clone());
    Some(t)
}

/// The one stems job at a time: the deck holding it, and the decks waiting, a bit each.
struct StemsSlots(Mutex<(Option<usize>, u32)>);

/// The app's stems job. Tests take their own [`StemsSlots`]: this one is shared with every stems thread the
/// other tests' engines leave running, and one of those holding it would keep a test waiting for ever.
static STEMS_SLOT: StemsSlots = StemsSlots::new();

/// A deck's hold on the stems job, given back when dropped.
struct StemsSlot(&'static StemsSlots, usize);

impl StemsSlots {
    const fn new() -> Self {
        Self(Mutex::new((None, 0)))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, (Option<usize>, u32)> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits for the slot while `latest`; a deck waits for any the song Flow mixes into next waiting with it.
    fn take(&'static self, deck: usize, latest: &dyn Fn() -> bool) -> Option<StemsSlot> {
        self.wait(deck, latest, crate::background::mixes_into).then_some(StemsSlot(self, deck))
    }

    fn wait(&self, deck: usize, latest: &dyn Fn() -> bool, next: impl Fn(usize) -> bool) -> bool {
        let bit = 1u32 << deck.min(31);
        loop {
            {
                let mut slot = self.lock();
                let free = slot.0.is_none() || slot.0 == Some(deck);
                if free && !ahead(deck, slot.1, &next) {
                    *slot = (Some(deck), slot.1 & !bit);
                    return true;
                }
                if !latest() {
                    slot.1 &= !bit;
                    return false;
                }
                slot.1 |= bit;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// Lets the slot go to the song Flow mixes into next while it waits, and takes it back after.
    fn give_way(&self, deck: usize, latest: &dyn Fn() -> bool) {
        self.yield_to(deck, latest, crate::background::mixes_into);
    }

    fn yield_to(&self, deck: usize, latest: &dyn Fn() -> bool, next: impl Fn(usize) -> bool) {
        {
            let mut slot = self.lock();
            if !ahead(deck, slot.1, &next) {
                return;
            }
            slot.0 = None;
        }
        crate::note(&format!("stems on deck {} stand aside for the song Flow mixes into next", deck + 1));
        // Not the latest any more: the slot stays free and the job stops at its next look.
        self.wait(deck, latest, next);
    }
}

/// Whether stems for the song Flow mixes into next wait (`waiting`, a bit a deck) behind `deck`'s.
fn ahead(deck: usize, waiting: u32, next: &impl Fn(usize) -> bool) -> bool {
    !next(deck) && (0..32).any(|k| k != deck && waiting & (1 << k) != 0 && next(k))
}

/// Whether `deck`'s stems are about to stand aside for the next song's: they let the cores go first.
pub(crate) fn stems_wanted_elsewhere(deck: usize) -> bool {
    ahead(deck, STEMS_SLOT.lock().1, &crate::background::mixes_into)
}

impl Drop for StemsSlot {
    fn drop(&mut self) {
        let mut slot = self.0.lock();
        if slot.0 == Some(self.1) {
            slot.0 = None;
        }
    }
}

/// Separates `audio` into stems with m8w in the background (see [`separation::separate_fast`]), one track at a
/// time, stopping if the deck loads another.
fn separate_on_load(
    shared: &Arc<Shared>,
    deck: usize,
    generation: u64,
    audio: Arc<Audio>,
    from: usize,
    path: Option<PathBuf>,
) {
    let shared = shared.clone();
    let spawned = std::thread::Builder::new().name(format!("stems-deck-{}", deck + 1)).spawn(move || {
        // Separating gives way to the sound and the screen; the threads it starts take the same priority.
        crate::background::lower_priority();
        let latest = || shared.is_latest(deck, generation);
        while !separation::asked(deck) {
            if !latest() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        // In the player page nothing on screen, in the sound or in the words reads these stems: they are made
        // once the DJ view is up, where its pads and effects use them, and never for a song that left unasked.
        if !crate::background::wait_for_dj_view(deck, "stems", latest) {
            return;
        }
        // One song at a time, the song Flow mixes into first; one left while it waited never starts.
        let Some(mut turn) = STEMS_SLOT.take(deck, &latest).map(Some) else { return };
        if !latest() {
            return;
        }
        // The playing song's stems step aside while the next song's wait, and go on once those are made.
        let go = || {
            STEMS_SLOT.give_way(deck, &latest);
            latest()
        };
        // A plan's span is made alone; a plan made again asks its new span, gone on with into the same stems.
        let secs = |s: f64| ((s * f64::from(audio.sample_rate)) as usize).min(audio.len());
        loop {
            let span = separation::span(deck);
            let (start, until) = span.map_or((from, None), |(a, b)| (secs(a), Some(secs(b))));
            if turn.is_none() {
                turn = STEMS_SLOT.take(deck, &latest);
            }
            if let Err(e) = separation::separate_deck(deck, &audio, start, until, go) {
                crate::note(&format!("no stems on load: {e}"));
                separation::fail(deck);
                return;
            }
            // A whole song stopped for a span asked meanwhile makes the span first.
            if span.is_none() && separation::span(deck).is_some() {
                continue;
            }
            // With stems on load the rest of the song follows the span.
            if span.is_none() || (separation::on_load() && audio.stems().is_some_and(|s| !s.is_complete())) {
                if span.is_some()
                    && let Err(e) = separation::separate_deck(deck, &audio, from, None, go)
                {
                    crate::note(&format!("no stems on load: {e}"));
                    separation::fail(deck);
                    return;
                }
                break;
            }
            // The other deck's span goes on while this one waits.
            drop(turn.take());
            while separation::span(deck) == span {
                if !latest() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
        }
        // Kept for the next load, unless the DJ keeps none; a song that left stops the writing.
        let (Some(path), Some(keep)) = (path, separation::keep()) else { return };
        let Some(stems) = audio.stems().filter(|s| s.is_complete()) else { return };
        let began = std::time::Instant::now();
        match stems::save(&path, &audio, stems, keep, latest) {
            Ok(()) => {
                crate::note(&format!("stems kept as {keep:?} in {:.1} s", began.elapsed().as_secs_f32()));
                separation::trim_cache(&[path]);
            }
            Err(e) => crate::note(&format!("stems not kept: {e}")),
        }
    });
    if let Err(e) = spawned {
        crate::note(&format!("could not start separating stems: {e}"));
        separation::fail(deck);
    }
}

/// The decks whose sound is being restored, a bit each.
static RESTORING: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// A deck's restore under way, for as long as it is held.
struct Restoring(u32);

impl Restoring {
    fn on(deck: usize) -> Self {
        let bit = 1u32 << deck.min(31);
        RESTORING.fetch_or(bit, Ordering::AcqRel);
        Self(bit)
    }

    /// Whether a deck other than `deck` that is playing has its sound restored now.
    fn playing_other(deck: usize) -> bool {
        let all = RESTORING.load(Ordering::Acquire);
        (0..32).any(|d| d != deck && all & (1 << d) != 0 && crate::background::deck_playing(d))
    }
}

impl Drop for Restoring {
    fn drop(&mut self) {
        RESTORING.fetch_and(!self.0, Ordering::AcqRel);
    }
}

/// Restores the song's sound in the background once a model is set up (see [`crate::restore::restore_song`]), a
/// piece at a time from `from` outward, stopping if the deck loads another.
fn restore_on_load(
    shared: &Arc<Shared>,
    deck: usize,
    generation: u64,
    audio: Arc<Audio>,
    kept: Option<std::path::PathBuf>,
    from: usize,
) {
    use crate::background::Work;
    let Some(model) = crate::restore::restorer() else {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| crate::note("better sound: no restoring model is set up yet, the filters alone serve"));
        return;
    };
    if !crate::dsp::air_on() {
        crate::note(&format!("better sound on deck {}: put off, better sound is switched off", deck + 1));
        return;
    }
    let shared = shared.clone();
    let spawned = std::thread::Builder::new().name(format!("sound-deck-{}", deck + 1)).spawn(move || {
        crate::background::lower_priority();
        let latest = || shared.is_latest(deck, generation);
        let near = || from;
        let song = crate::restore::Song { deck, audio: &audio, kept: kept.as_deref(), near: &near };
        let _restoring = Restoring::on(deck);
        crate::restore::restore_song(&song, &*model, || {
            // The playing song's sound goes before song maps; a song only lined up waits behind everything.
            let work = if crate::background::deck_playing(deck) { Work::Sound } else { Work::SoundAhead };
            // The song lined up waits for the playing one's to be done: taking the turn between its pieces, the two
            // swapped every 430 ms for 10 s.
            while work == Work::SoundAhead && latest() && Restoring::playing_other(deck) {
                std::thread::sleep(Duration::from_millis(250));
            }
            crate::background::turn_while(work, latest)
        });
    });
    if let Err(e) = spawned {
        crate::note(&format!("could not start restoring the sound: {e}"));
    }
}

/// Decodes the stems from `source` and gives them to `audio` once they are
/// all decoded, so a deck switches to them with nothing missing (taking
/// over from stems separated on load). Stops if `keep_going` turns false.
pub(crate) fn load_stems(audio: &Audio, source: &StemSource, keep_going: impl Fn() -> bool) -> Result<(), String> {
    let stems = stems::Decode::open(source)?.run(&keep_going)?;
    // Better stems take over from the ones made on load.
    let given = match audio.stems() {
        Some(s) => s.set_upgrade(stems),
        None => audio.set_stems(stems),
    };
    if keep_going() && !given {
        return Err("the stems don't match the track".into());
    }
    Ok(())
}

pub(crate) fn run(
    requests: Receiver<Option<LoadRequest>>,
    input: EngineInput,
    loaded: LoadedTracks,
    alerts: crate::Alerts,
    scratches: Receiver<Scratch>,
) {
    let shared = Arc::new(Shared { input: Mutex::new(input), loaded, generation: Default::default(), alerts });
    let mut moved = std::time::Instant::now();
    loop {
        while let Ok((deck, gesture)) = scratches.try_recv() {
            shared.send(Command::Scratch { deck, gesture });
        }
        if shared.collect() > 0 {
            moved = std::time::Instant::now();
        }
        let req = match requests.recv_timeout(collect_after(moved.elapsed())) {
            Ok(r) => {
                moved = std::time::Instant::now();
                // None: an eject is on its way back; the quick pace starts now.
                let Some(r) = r else { continue };
                r
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let generation = shared.generation[req.deck].fetch_add(1, Ordering::AcqRel) + 1;
        let shared = shared.clone();
        // One thread per load, so loading one deck never waits for another.
        let spawned = std::thread::Builder::new().name(format!("load-deck-{}", req.deck + 1)).spawn(move || {
            if let Err(e) = load(&shared, req.deck, generation, &req.track) {
                crate::note(&format!("could not load track: {e}"));
                // Another track was put on the deck meanwhile; nothing went wrong.
                if !shared.is_latest(req.deck, generation) {
                    return;
                }
                let name = if req.track.title.is_empty() {
                    "The track".to_string()
                } else {
                    format!("“{}”", req.track.title)
                };
                crate::alert(&shared.alerts, format!("{name} couldn't be loaded on deck {}: {e}", req.deck + 1));
            }
        });
        if let Err(e) = spawned {
            crate::note(&format!("could not start loading a track: {e}"));
        }
    }
}

/// How long the loader waits before looking again for what the audio thread handed back, `quiet` after the last
/// load or hand-back: often while things move, so an ejected deck empties on screen promptly, and seldom on a
/// still screen, where nothing comes back and each look only wakes the phone.
fn collect_after(quiet: Duration) -> Duration {
    if quiet < Duration::from_secs(3) { Duration::from_millis(50) } else { Duration::from_millis(250) }
}

/// Above this from the load to the first decoded block, the load says which stage held it up.
const SLOW_FIRST_BLOCK_MS: u128 = 100;

/// When each stage of a load was done, in ms from its start.
struct Stages {
    kept_read: u128,
    opened: u128,
    on_deck: u128,
    first_block: u128,
    decoded: u128,
    usable: u128,
}

impl Stages {
    /// The load's one line in the log.
    fn line(&self, base: &Track, deck: usize, from: &str, audio: &Audio, kept: bool, redetect: bool) -> String {
        let kind = match &base.source {
            Source::File(p) => p.extension().and_then(|e| e.to_str()).unwrap_or("?").to_string(),
            Source::Synth { .. } => "synth".into(),
        };
        let found = match (kept, redetect) {
            (true, false) => "grid, key, loudness and overview were kept from an earlier load, nothing worked out",
            (true, true) => "grid, loudness and overview were kept; the key was found again by another detector",
            (false, _) => "nothing was kept: grid, key, loudness and overview were worked out and kept",
        };
        format!(
            "loaded \"{}\" on deck {} from {from} ({kind}, {} Hz, {:.0} s): kept analysis read at {} ms, opened at {} ms, \
             on the deck at {} ms, first block at {} ms, whole song decoded at {} ms, usable at {} ms; {found}",
            base.title,
            deck + 1,
            audio.sample_rate,
            audio.duration(),
            self.kept_read,
            self.opened,
            self.on_deck,
            self.first_block,
            self.decoded,
            self.usable,
        )
    }

    /// Which stage held up a load whose first block came late, if it did.
    fn slow(&self) -> Option<String> {
        if self.first_block <= SLOW_FIRST_BLOCK_MS {
            return None;
        }
        let stages = [
            ("reading the kept analysis", self.kept_read),
            ("opening the file and reading its headers", self.opened - self.kept_read),
            ("handing it to the engine", self.on_deck - self.opened),
            ("decoding the first block", self.first_block - self.on_deck),
        ];
        let (what, took) = stages.iter().max_by_key(|s| s.1).unwrap();
        Some(format!(
            "slow load: first block at {} ms, over the {SLOW_FIRST_BLOCK_MS} ms bound, most of it {what} ({took} ms)",
            self.first_block
        ))
    }
}

/// Tells the analysis that no more audio is coming, however decoding ends: done, cancelled, failed or panicked.
struct DecodingOver<'a, F: Fn()> {
    decoding: &'a AtomicBool,
    wake: F,
}

impl<F: Fn()> Drop for DecodingOver<'_, F> {
    fn drop(&mut self) {
        self.decoding.store(false, Ordering::Release);
        (self.wake)();
    }
}

/// How often a load waits on audio another thread decodes looks for more of it.
const FILLED_ELSEWHERE_POLL: Duration = Duration::from_millis(50);

/// Loads `base` on `deck`: on the deck as soon as the file is open, then
/// decoded and analysed, with the UI and engine kept up to date.
fn load(shared: &Arc<Shared>, deck: usize, generation: u64, base: &Track) -> Result<(), String> {
    let latest = || shared.is_latest(deck, generation);
    let began = Instant::now();
    let ms = || began.elapsed().as_millis();
    let path = match &base.source {
        Source::File(p) => Some(p.as_path()),
        Source::Synth { .. } => None,
    };
    // Only the front of what was kept is read before the song plays; its waveform follows beside the decoding.
    let (cached, kept_seconds) = match path.and_then(cache::head) {
        Some((c, seconds)) => (Some(c), seconds),
        None => (None, 0.0),
    };
    let kept_read = ms();
    let detected = key_is_detected(base);
    // A key found by another detector is found again once the audio is in.
    let detector = key::detector();
    let redetect = detected && cached.as_ref().is_some_and(|c| c.key_detector != detector);
    let mut decoder = None;
    // Handed over still decoding, as a download that plays while it comes: the one decoding it goes on.
    let filled_elsewhere = base.audio.as_ref().is_some_and(|a| !a.is_complete() && a.decoded() > 0);
    let mut from = "its file";
    let audio = match (&base.source, path) {
        // Handed over already decoded: the file is not read again.
        _ if base.audio.as_ref().is_some_and(|a| a.is_complete()) || filled_elsewhere => {
            from = if filled_elsewhere { "a download still decoding" } else { "sound handed over decoded" };
            base.audio.clone().unwrap()
        }
        (Source::Synth { seed }, _) => {
            from = "the synthesiser";
            Arc::new(synth::render(base, *seed))
        }
        (_, Some(path)) => {
            let mut d = Decoder::open(path)?;
            // A file that does not say its length (opus in webm) plays from its front on the one known elsewhere.
            let known = if kept_seconds > 0.0 { kept_seconds } else { base.duration };
            d.assume_seconds(known);
            if d.length_known() {
                let audio = d.audio().clone();
                decoder = Some(d);
                audio
            } else {
                // Without a length the overview can't be laid out; decode first.
                crate::note(
                    "a file of unknown length with no length known elsewhere: decoding all of it before it plays",
                );
                d.run(|_| latest())?
            }
        }
        (Source::File(_), None) => unreachable!(),
    };

    // A cached loudness levels the track from the moment it is loaded.
    if let Some(l) = cached.as_ref().and_then(|c| c.loudness) {
        audio.set_loudness(l);
    }
    let kept = cached.is_some();
    let mut analyser = cached.is_none().then(|| Analyser::new(audio.sample_rate, audio.len()));
    let waveform = match &cached {
        Some(c) => c.waveform.clone(),
        None => analyser.as_ref().unwrap().waveform(),
    };
    let mut first = Track {
        key: match cached.as_ref().and_then(|c| c.key) {
            Some(k) if detected && !redetect => k.camelot(),
            _ => base.key.clone(),
        },
        duration: audio.duration(),
        waveform: Arc::new(waveform),
        audio: Some(audio.clone()),
        ..base.clone()
    };
    match &cached {
        Some(c) => with_grid(&mut first, base, c),
        // Unknown until analysed; the beat grid starts at zero meanwhile.
        None if !base.info.fixed_grid && matches!(base.source, Source::File(_)) => first.first_beat = 0.0,
        None => {}
    }
    let first = Arc::new(first);
    let opened = ms();
    // Unasked before the app sees the song: a plan made while it decodes asks its span after this.
    separation::unask(deck);
    if !shared.put_on_deck(deck, generation, first.clone()) {
        return Ok(());
    }
    let on_deck = ms();
    let first_block = std::cell::Cell::new((audio.decoded() > 0).then_some(on_deck));
    let decoded_at = std::cell::Cell::new(None);

    // Album art is looked up alongside decoding, so neither waits for the other.
    let cover: OnceLock<Arc<Cover>> = OnceLock::new();
    let with_cover = |t: Track| match cover.get() {
        Some(c) => Track { cover: Some(c.clone()), ..t },
        None => t,
    };
    let decoding = AtomicBool::new(decoder.is_some() || filled_elsewhere);
    let analysis = std::thread::scope(|scope| -> Result<Analysis, String> {
        let first_now = &first;
        let whole_kept = path.filter(|_| cached.is_some()).map(|path| {
            scope.spawn(move || {
                let whole = cache::load(path)?;
                let waveform = Arc::new(whole.waveform.clone());
                shared.modify(deck, first_now, |t| t.waveform = waveform);
                Some(whole)
            })
        });
        if let Some(source) = path.and_then(stems::find) {
            if let StemSource::Files(files) = &source {
                // Used now, so the cache limit keeps them longest.
                if let Some(dir) = files.first().and_then(|f| f.parent()) {
                    cache::touch_stems(dir);
                }
            }
            let audio = audio.clone();
            scope.spawn(move || {
                if let Err(e) = load_stems(&audio, &source, latest) {
                    crate::note(&format!("could not load stems: {e}"));
                }
            });
        }
        if let Some(path) = path {
            scope.spawn(|| {
                if let Some(c) = cover::find(path, &base.album) {
                    let c = cover.get_or_init(|| Arc::new(c));
                    shared.modify(deck, &first, |t| t.cover = Some(c.clone()));
                }
            });
        }

        // The analyser works on a thread of its own beside the decoder, taking each
        // chunk as it is finished and now and then showing the UI the waveform so far.
        let (decoding_now, with_cover_too) = (&decoding, &with_cover);
        let (audio_there, first_there) = (&audio, &first);
        let analysing = analyser.take().map(|mut a| {
            scope.spawn(move || {
                let (mut fed, mut last_update) = (0, Instant::now());
                loop {
                    // Asked before taking the chunks: once decoding is over they are all there.
                    let more = decoding_now.load(Ordering::Acquire);
                    for chunk in audio_there.decoded_chunks().skip(fed) {
                        a.feed(&chunk);
                        fed += 1;
                    }
                    if !more {
                        return a;
                    }
                    if last_update.elapsed() >= WAVEFORM_UPDATE {
                        last_update = Instant::now();
                        let waveform = Arc::new(a.waveform());
                        let partial = Arc::new(with_cover_too(Track { waveform, ..(**first_there).clone() }));
                        shared.update(deck, &partial);
                    }
                    std::thread::park();
                }
            })
        });
        let wake = || {
            if let Some(a) = &analysing {
                a.thread().unpark();
            }
        };
        if filled_elsewhere {
            let _over = DecodingOver { decoding: &decoding, wake: &wake };
            let mut published = 0;
            while !audio.is_complete() && latest() {
                if audio.decoded() != published {
                    published = audio.decoded();
                    wake();
                }
                std::thread::sleep(FILLED_ELSEWHERE_POLL);
            }
            if !latest() {
                return Err("loading cancelled".into());
            }
        }
        if let Some(d) = decoder {
            let _over = DecodingOver { decoding: &decoding, wake: &wake };
            let mut published = 0;
            d.run(|audio| {
                if audio.decoded() != published {
                    published = audio.decoded();
                    if first_block.get().is_none() {
                        first_block.set(Some(ms()));
                    }
                    wake();
                }
                latest()
            })?;
        }
        decoded_at.set(Some(ms()));
        // A file without stems is separated from the cue point: now with stems on load, else once asked.
        if !base.info.preview && path.is_some_and(|p| stems::find(p).is_none()) {
            let from = (first.first_beat.max(0.0) * audio.sample_rate as f64) as usize;
            separate_on_load(shared, deck, generation, audio.clone(), from, path.map(Path::to_path_buf));
        }
        let from = (first.first_beat.max(0.0) * audio.sample_rate as f64) as usize;
        let kept = path.filter(|_| !base.info.preview).and_then(crate::restore::kept_file);
        restore_on_load(shared, deck, generation, audio.clone(), kept, from);
        let analyser = match analysing {
            Some(a) => Some(a.join().map_err(|_| "the analysis stopped short".to_string())?),
            None => None,
        };

        let cached = match whole_kept {
            Some(w) => w.join().ok().flatten().or(cached),
            None => cached,
        };
        Ok(match (cached, analyser) {
            (Some(mut c), _) if redetect => {
                c.key = detect_key(&audio, detector).or(c.key);
                c.key_detector = detector;
                if let Some(path) = path {
                    cache::store(path, &c);
                }
                c
            }
            (Some(c), _) => c,
            (None, Some(a)) => {
                #[cfg(test)]
                drop(tests::HOLD_ANALYSIS.lock());
                #[cfg(test)]
                tests::ANALYSED.lock().unwrap().push(path.map(std::path::Path::to_path_buf));
                let analysis = a.finish(&audio, analysis_hint(base));
                if let Some(path) = path.filter(|_| !base.info.preview) {
                    cache::store(path, &analysis);
                }
                analysis
            }
            (None, None) => unreachable!("an analyser runs whenever nothing is cached"),
        })
    })?;
    if let Some(l) = analysis.loudness {
        audio.set_loudness(l);
    }
    if !latest() {
        return Ok(());
    }
    // Beat This! takes a few seconds more: the deck plays on the DSP grid
    // meanwhile, then takes the grid fitted to its beats.
    let refine = beatthis::wanted(&analysis) && grid_replaceable(base) && path.is_some();
    let mut later = refine.then(|| analysis.clone());
    let done = Arc::new(with_cover(analysed(base, audio.clone(), analysis, detected)));
    if shared.update(deck, &done) {
        shared.send(Command::Analysed { deck, track: done.clone() });
    }
    let stages = Stages {
        kept_read,
        opened,
        on_deck,
        first_block: first_block.get().unwrap_or(on_deck),
        decoded: decoded_at.get().unwrap_or(on_deck),
        usable: ms(),
    };
    crate::note(&stages.line(base, deck, from, &audio, kept, redetect));
    if let Some(slow) = stages.slow() {
        crate::note(&slow);
    }
    if let (Some(analysis), Some(path)) = (later.as_mut(), path) {
        // A song skipped in seconds in the player page costs no beats; on a very warm phone a song lined up
        // waits for them as another plays: the heard one keeps the cores, the DSP grid serves meanwhile.
        if !crate::background::wait_to_play(deck, "beats", BEATS_AFTER, latest)
            || !crate::background::wait_while_hot(deck, "beats", latest)
        {
            return Ok(());
        }
        // Given up between chunks once the song leaves; a turn at the cores is waited for only off the NPU.
        match beatthis::refine_until(analysis, &audio, analysis_hint(base), &|| !latest()) {
            Ok(()) => {}
            Err(e) if e == beatthis::STOPPED => return Ok(()),
            Err(e) => {
                crate::note(&format!("no beats from Beat This!: {e}"));
                return Ok(());
            }
        }
        cache::store(path, analysis);
        if !latest() {
            return Ok(());
        }
        // An earlier analysis's grid from the library gives way too, and
        // the track comes back as analysed (not edited) so the library
        // takes the new grid.
        let mut t = (*done).clone();
        t.info.fixed_grid = false;
        let unfixed = Track { info: LibraryInfo { fixed_grid: false, ..base.info.clone() }, ..base.clone() };
        with_grid(&mut t, &unfixed, analysis);
        let t = Arc::new(t);
        if shared.update(deck, &t) {
            shared.send(Command::Analysed { deck, track: t });
        }
    }
    Ok(())
}

/// How long a song plays in the player page before its beats are found: the player mixes on the DSP grid.
const BEATS_AFTER: std::time::Duration = std::time::Duration::from_secs(15);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::tests::write_wav;
    use crate::engine::Engine;
    use crate::key::Key;
    use djsugar_control::ControlRegistry;
    use std::sync::mpsc;

    /// The playing song (deck 0) holds the stems job; the song Flow mixes into (deck 1) asks for it: the playing
    /// song stands aside at its next look, the next song's are made, and the playing song's go on after.
    #[test]
    fn the_stems_job_serves_the_song_flow_mixes_into_first() {
        // Its own slot: the app's is shared with the stems threads other tests' engines start.
        static SLOT: StemsSlots = StemsSlots::new();
        let next = |k: usize| k == 1;
        let yes = || true;
        assert!(SLOT.wait(0, &yes, next));
        let order = Arc::new(Mutex::new(Vec::new()));
        let o = order.clone();
        let waiter = std::thread::spawn(move || {
            assert!(SLOT.wait(1, &|| true, |k| k == 1));
            o.lock().unwrap().push("next song's stems");
            std::thread::sleep(Duration::from_millis(300));
            SLOT.lock().0 = None;
        });
        // Deck 1 marks itself waiting within a look.
        while SLOT.lock().1 & 2 == 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
        SLOT.yield_to(0, &yes, next);
        order.lock().unwrap().push("playing song's stems");
        waiter.join().unwrap();
        assert_eq!(*order.lock().unwrap(), ["next song's stems", "playing song's stems"]);
        assert_eq!(SLOT.lock().0, Some(0));
        drop(StemsSlot(&SLOT, 0));
        assert_eq!(*SLOT.lock(), (None, 0));
    }

    /// The log's 'stems starts after 68701 ms waiting for its turn, behind stems': the playing song's stems,
    /// standing aside for the next song's, knew to let the cores go first.
    #[test]
    fn stems_standing_aside_for_the_next_song_know_it() {
        let next = |k: usize| k == 1;
        assert!(ahead(0, 0b10, &next), "the next song's stems wait behind the playing song's");
        assert!(!ahead(1, 0b01, &next), "the next song's never stand aside");
        assert!(!ahead(0, 0b00, &next), "nobody waits");
        assert!(!ahead(0, 0b01, &next), "only itself waits");
    }

    #[test]
    fn a_locked_grid_takes_no_edits_but_unlocking() {
        let loaded: LoadedTracks = Default::default();
        let mut t = (*synth::sample_library()[0]).clone();
        t.set_grid(BeatGrid::constant(124.0, 0.2));
        t.audio = Some(Arc::new(Audio::from_frames(44_100, vec![[0.0; 2]; 44_100])));
        let t = Arc::new(t);
        loaded.write().unwrap()[0] = Some(t.clone());
        let locked = edit_grid(&loaded, 0, &t, GridEdit::Lock(true), 0.0).unwrap();
        assert!(locked.info.grid_locked);
        assert!(edit_grid(&loaded, 0, &locked, GridEdit::Shift(0.01), 0.0).is_none());
        assert!(edit_grid(&loaded, 0, &locked, GridEdit::Lock(true), 0.0).is_none());
        let open = edit_grid(&loaded, 0, &locked, GridEdit::Lock(false), 0.0).unwrap();
        let moved = edit_grid(&loaded, 0, &open, GridEdit::Shift(0.01), 0.0).unwrap();
        assert!((moved.first_beat - 0.21).abs() < 1e-9);
        assert_eq!(moved.info.grid_from, "user");
    }

    #[test]
    fn a_drag_is_one_undo_step() {
        // Deck 4: the undo history is shared with the other tests.
        let deck = NUM_DECKS - 1;
        let loaded: LoadedTracks = Default::default();
        let mut t = (*synth::sample_library()[0]).clone();
        t.set_grid(BeatGrid::constant(124.0, 0.2));
        t.audio = Some(Arc::new(Audio::from_frames(44_100, vec![[0.0; 2]; 44_100])));
        let mut t = Arc::new(t);
        loaded.write().unwrap()[deck] = Some(t.clone());
        for _ in 0..3 {
            t = edit_grid(&loaded, deck, &t, GridEdit::Drag(0.01), 0.0).unwrap();
        }
        assert!((t.first_beat - 0.23).abs() < 1e-9);
        let back = edit_grid(&loaded, deck, &t, GridEdit::Undo, 0.0).unwrap();
        assert!((back.first_beat - 0.2).abs() < 1e-9);
    }

    #[test]
    fn only_analysed_or_missing_grids_give_way() {
        let mut t = (*synth::sample_library()[0]).clone();
        t.info.fixed_grid = false;
        assert!(grid_replaceable(&t));
        t.info.fixed_grid = true;
        assert!(!grid_replaceable(&t), "edited or imported");
        t.info.grid_analysed = true;
        assert!(grid_replaceable(&t), "from an earlier analysis");
        t.info.grid_locked = true;
        assert!(!grid_replaceable(&t), "locked");
    }

    /// Held by a test that must see a track on its deck before the analysis lands, however
    /// slow the machine is to look.
    pub(super) static HOLD_ANALYSIS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// The files each load worked out the analysis of, for tests counting that work.
    pub(super) static ANALYSED: std::sync::Mutex<Vec<Option<std::path::PathBuf>>> = std::sync::Mutex::new(Vec::new());

    /// Runs the engine like an audio callback until `done` holds.
    fn run_until(engine: &mut Engine, mut done: impl FnMut() -> bool) {
        let mut buf = vec![0.0f32; 512 * 2];
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(60), "timed out");
            engine.process(&mut buf, 2);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn an_idle_loader_wakes_four_times_a_second_not_twenty() {
        // Wake-ups over a minute with nothing loaded or handed back, the clock stepped by each wait.
        let wakes = |next: &dyn Fn(Duration) -> Duration| {
            let (mut t, mut n) = (Duration::ZERO, 0u32);
            while t < Duration::from_secs(60) {
                t += next(t);
                n += 1;
            }
            n
        };
        assert_eq!(wakes(&|_| Duration::from_millis(50)), 1200, "before: every 50 ms");
        let idle = wakes(&collect_after);
        assert_eq!(idle, 60 + 228, "after: 50 ms for three seconds, then 250 ms");
        assert_eq!(collect_after(Duration::from_secs(1)), Duration::from_millis(50), "prompt while things move");
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn keys_from_tags_stay_and_detected_keys_follow_the_analysis() {
        let audio = Arc::new(synth::render_with(124.0, 0.25, 4.0, 3));
        let analysis = || Analysis { key: Key::parse("8A"), ..analyse(&audio, None) };
        let mut t = Track {
            key: "3B".into(),
            source: Source::File("/nowhere/track.mp3".into()),
            ..(*synth::sample_library()[0]).clone()
        };
        t.info.key_detected = Some(false);
        assert!(!key_is_detected(&t));
        let kept = analysed(&t, audio.clone(), analysis(), false);
        assert_eq!((kept.key.as_str(), kept.info.key_detected), ("3B", Some(false)));

        t.info.key_detected = Some(true);
        assert!(key_is_detected(&t));
        let found = analysed(&t, audio.clone(), analysis(), true);
        assert_eq!((found.key.as_str(), found.info.key_detected), ("8A", Some(true)));

        // Not recorded, and the file has no key tag: analysis found it.
        t.info.key_detected = None;
        assert!(key_is_detected(&t));
    }

    /// A track handed over already decoded goes on the deck as given and is analysed; its file is never opened.
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn sound_handed_over_decoded_is_played_as_given() {
        let audio = Arc::new(synth::render_with(124.0, 0.25, 40.0, 5));
        let track = Arc::new(Track {
            bpm: 0.0,
            first_beat: 0.0,
            source: Source::File("/nowhere/given.wav".into()),
            audio: Some(audio.clone()),
            ..(*synth::sample_library()[0]).clone()
        });
        let reg = ControlRegistry::new();
        let (mut engine, input) = Engine::new(&reg, 48_000.0);
        let loaded: LoadedTracks = Default::default();
        let (requests, rx) = mpsc::channel();
        {
            let loaded = loaded.clone();
            std::thread::spawn(move || run(rx, input, loaded, Default::default(), mpsc::channel().1));
        }
        let deck = |l: &LoadedTracks| l.read().unwrap()[0].clone();
        requests.send(Some(LoadRequest { deck: 0, track })).unwrap();
        run_until(&mut engine, || deck(&loaded).is_some());
        assert!(Arc::ptr_eq(deck(&loaded).unwrap().audio.as_ref().unwrap(), &audio));
        let bpm = reg.get("[Channel1]", "bpm").unwrap();
        run_until(&mut engine, || (bpm.get() - 124.0).abs() < 0.05);
        assert!(!deck(&loaded).unwrap().waveform.is_empty());
    }

    /// A deck's stems ask is cleared as its song goes on the deck, not once decoded: a plan made while the song
    /// decodes asks its span after, and that span stays through the decode and analysis.
    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn a_span_asked_once_the_song_is_on_the_deck_stays() {
        let deck = 2;
        let audio = Arc::new(synth::render_with(124.0, 0.25, 40.0, 5));
        let track = Arc::new(Track {
            bpm: 0.0,
            first_beat: 0.0,
            source: Source::File("/nowhere/asked.wav".into()),
            audio: Some(audio),
            ..(*synth::sample_library()[0]).clone()
        });
        let reg = ControlRegistry::new();
        let (mut engine, input) = Engine::new(&reg, 48_000.0);
        let loaded: LoadedTracks = Default::default();
        let (requests, rx) = mpsc::channel();
        {
            let loaded = loaded.clone();
            std::thread::spawn(move || run(rx, input, loaded, Default::default(), mpsc::channel().1));
        }
        let on = |l: &LoadedTracks| l.read().unwrap()[deck].clone();
        // Off, as a phone set to make them only for a mix.
        separation::set_on_load(false);
        separation::ask_span(deck, 1.0, 2.0);
        requests.send(Some(LoadRequest { deck, track })).unwrap();
        run_until(&mut engine, || on(&loaded).is_some());
        assert!(!separation::asked(deck), "the last song's ask is gone");
        separation::ask_span(deck, 10.0, 20.0);
        let bpm = reg.get("[Channel3]", "bpm").unwrap();
        run_until(&mut engine, || (bpm.get() - 124.0).abs() < 0.05);
        let kept = (separation::span(deck), separation::asked(deck));
        separation::set_on_load(true);
        assert_eq!(kept, (Some((10.0, 20.0)), true));
    }

    /// Each stage of a load in ms for the files in `DJS_LOAD_FILES` (comma separated), through the real path.
    #[test]
    #[ignore = "a bench: needs real files"]
    fn load_stages_bench() {
        let Ok(files) = std::env::var("DJS_LOAD_FILES") else { return };
        let dir = std::env::temp_dir().join(format!("djsugar-loadbench-{}", std::process::id()));
        let _ = cache::TEST_DIR.set(dir.join("cache"));
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
        for file in files.split(',') {
            let path = std::path::PathBuf::from(file);
            let t = Instant::now();
            let d = Decoder::open(&path).unwrap();
            let open = ms(t);
            let (mut first, mut packets_first, mut packets) = (0.0, 0, 0);
            let audio = d
                .run(|a| {
                    packets += 1;
                    if first == 0.0 && a.decoded() > 0 {
                        (first, packets_first) = (ms(t), packets);
                    }
                    true
                })
                .unwrap();
            let whole = ms(t);
            let seconds = audio.duration();
            let t = Instant::now();
            let mut a = Analyser::new(audio.sample_rate, audio.len());
            for c in audio.decoded_chunks() {
                a.feed(&c);
            }
            let fed = ms(t);
            let t = Instant::now();
            let analysis = a.finish(&audio, TempoHint::default());
            let finish = ms(t);
            let t = Instant::now();
            let tags = scan::read_key(&path);
            let tags = (ms(t), tags);
            println!(
                "{file}: {seconds:.0} s at {} Hz; open+probe {open:.1} ms; first block {first:.1} ms after {packets_first} \
                 packets; whole decode {whole:.0} ms ({:.0}x realtime); overview+loudness fed {fed:.0} ms; beats, key \
                 and loudness worked out {finish:.0} ms (bpm {:.1}); tag key read {:.1} ms",
                audio.sample_rate,
                seconds * 1000.0 / whole,
                analysis.bpm,
                tags.0
            );
            for round in ["cold", "kept"] {
                let reg = ControlRegistry::new();
                let (mut engine, input) = Engine::new(&reg, 48_000.0);
                let loaded: LoadedTracks = Default::default();
                let (requests, rx) = mpsc::channel();
                {
                    let loaded = loaded.clone();
                    std::thread::spawn(move || run(rx, input, loaded, Default::default(), mpsc::channel().1));
                }
                let track = Arc::new(Track {
                    bpm: 0.0,
                    first_beat: 0.0,
                    key: String::new(),
                    // As the library has it from its scan.
                    duration: seconds,
                    source: Source::File(path.clone()),
                    ..(*synth::sample_library()[0]).clone()
                });
                let (play, on, pos) = (
                    reg.get("[Channel1]", "play").unwrap(),
                    reg.get("[Channel1]", "track_loaded").unwrap(),
                    reg.get("[Channel1]", "playposition").unwrap(),
                );
                let bpm = reg.get("[Channel1]", "bpm").unwrap();
                let mut buf = vec![0.0f32; 480 * 2];
                let t = Instant::now();
                requests.send(Some(LoadRequest { deck: 0, track })).unwrap();
                let (mut ui, mut deck, mut sound, mut callbacks, mut at) = (0.0, 0.0, 0.0, 0, 0.0);
                while sound == 0.0 {
                    assert!(t.elapsed() < Duration::from_secs(20));
                    if ui == 0.0 && loaded.read().unwrap()[0].is_some() {
                        ui = ms(t);
                    }
                    engine.process(&mut buf, 2);
                    if on.get_bool() {
                        if deck == 0.0 {
                            deck = ms(t);
                        }
                        callbacks += 1;
                        play.set_bool(true);
                    }
                    if buf.iter().any(|&s| s != 0.0) {
                        sound = ms(t);
                        at = pos.get();
                    }
                    std::thread::sleep(Duration::from_micros(500));
                }
                let mut analysed = 0.0;
                while analysed == 0.0 {
                    assert!(t.elapsed() < Duration::from_secs(60));
                    engine.process(&mut buf, 2);
                    if bpm.get() > 0.0 && loaded.read().unwrap()[0].as_ref().is_some_and(|t| t.bpm > 0.0) {
                        analysed = ms(t);
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                let t = Instant::now();
                let head = cache::head(&path).is_some();
                let head_ms = ms(t);
                let t = Instant::now();
                let whole = cache::load(&path).is_some();
                println!("  kept analysis: front read {head_ms:.2} ms ({head}), whole read {:.1} ms ({whole})", ms(t));
                println!(
                    "  {round}: on the deck (UI) {ui:.1} ms, in the engine {deck:.1} ms, first callback with sound \
                     {sound:.1} ms after {callbacks} callbacks playing, at {:.0} ms into the song; usable (grid) \
                     {analysed:.0} ms",
                    at * seconds * 1000.0
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg_attr(miri, ignore = "over ten minutes under Miri: seconds of sound or a model's arithmetic, interpreted")]
    #[test]
    fn plays_before_analysis_then_reloads_from_cache() {
        let dir = std::env::temp_dir().join(format!("djsugar-loader-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        cache::TEST_DIR.set(dir.join("cache")).unwrap();
        let path = dir.join("beats.wav");
        let audio = synth::render_with(124.0, 0.25, 40.0, 9);
        let samples: Vec<i16> =
            audio.decoded_chunks().flatten().flat_map(|f| f.map(|v| (v * 32_000.0) as i16)).collect();
        write_wav(&path, audio.sample_rate, 2, &samples);
        let track = Arc::new(Track {
            bpm: 0.0,
            first_beat: 0.0,
            source: Source::File(path),
            ..(*synth::sample_library()[0]).clone()
        });

        let reg = ControlRegistry::new();
        let (mut engine, input) = Engine::new(&reg, 48_000.0);
        let loaded: LoadedTracks = Default::default();
        let (requests, rx) = mpsc::channel();
        {
            let loaded = loaded.clone();
            std::thread::spawn(move || run(rx, input, loaded, Default::default(), mpsc::channel().1));
        }
        let deck = |l: &LoadedTracks| l.read().unwrap()[0].clone();
        let bpm = reg.get("[Channel1]", "bpm").unwrap();

        // On the deck straight away, tempo unknown; then analysed.
        let hold = HOLD_ANALYSIS.lock().unwrap();
        requests.send(Some(LoadRequest { deck: 0, track: track.clone() })).unwrap();
        run_until(&mut engine, || deck(&loaded).is_some());
        assert_eq!(deck(&loaded).unwrap().bpm, 0.0);
        drop(hold);
        run_until(&mut engine, || (bpm.get() - 124.0).abs() < 0.05);
        let analysed = deck(&loaded).unwrap();
        assert!((analysed.first_beat - 0.25).abs() < 0.02);
        assert!(analysed.audio.as_ref().unwrap().is_complete());
        let cue = reg.get("[Channel1]", "cue_point").unwrap();
        assert_eq!(cue.get(), analysed.first_beat);

        // Loaded again: the cached tempo comes with it at once, read from the front of what was kept, and the
        // waveform follows; nothing is worked out again.
        let analyses =
            |p: &std::path::Path| ANALYSED.lock().unwrap().iter().filter(|a| a.as_deref() == Some(p)).count();
        let Source::File(path) = &track.source else { unreachable!() };
        assert_eq!(analyses(path), 1);
        let (head, seconds) = cache::head(path).unwrap();
        assert_eq!((head.bpm, head.first_beat, &head.grid), (analysed.bpm, analysed.first_beat, &analysed.grid));
        assert_eq!((head.key, head.loudness), (cache::load(path).unwrap().key, cache::load(path).unwrap().loudness));
        assert!(head.waveform.is_empty() && (seconds - analysed.duration).abs() < 0.01, "{seconds}");
        requests.send(Some(LoadRequest { deck: 0, track: track.clone() })).unwrap();
        run_until(&mut engine, || {
            deck(&loaded).is_some_and(|t| {
                !Arc::ptr_eq(t.audio.as_ref().unwrap(), analysed.audio.as_ref().unwrap())
                    && t.audio.as_ref().unwrap().is_complete()
                    && t.waveform.levels == analysed.waveform.levels
            })
        });
        let again = deck(&loaded).unwrap();
        assert_eq!(again.bpm, analysed.bpm);
        assert_eq!(analyses(path), 1, "a second load works nothing out");

        // The library's mini waveform was kept with the analysis, and is
        // made again from it when its file is gone.
        let overview = cache::overview(path).unwrap();
        assert_eq!(overview, analysed.waveform.overview(cache::OVERVIEW_SLICES));
        assert!(overview.iter().any(|s| s[0] > 100));
        std::fs::remove_dir_all(dir.join("cache/overviews")).unwrap();
        assert_eq!(cache::overview(path).unwrap(), overview);
        assert!(dir.join("cache/overviews").is_dir());

        // Analysed on request: past the cache, a grid from an earlier
        // analysis is replaced, and one the DJ edited stays.
        let mut stale = Track { audio: None, waveform: Arc::default(), ..(*again).clone() };
        stale.set_grid(BeatGrid::constant(100.0, 0.0));
        stale.info.fixed_grid = true;
        stale.info.grid_analysed = true;
        assert_eq!(analyse_file(&stale, false).unwrap().bpm, 100.0);
        let fresh = analyse_file(&stale, true).unwrap();
        assert!((fresh.bpm - 124.0).abs() < 0.05, "{}", fresh.bpm);
        assert!(fresh.waveform.is_empty() && fresh.audio.is_none());
        stale.info.grid_analysed = false;
        assert_eq!(analyse_file(&stale, true).unwrap().bpm, 100.0);
        // The library's tempo holds analysis to it only when it didn't come
        // from an earlier analysis, which may have got it wrong.
        assert_eq!(tempo_hint(&stale), Some(100.0));
        stale.info.grid_analysed = true;
        assert_eq!(tempo_hint(&stale), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
