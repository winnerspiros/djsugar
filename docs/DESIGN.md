# DJ Sugar: design from scratch

Status: draft for agreement. Nothing in this repository is derived from openDJ, OpenFadeR, Mixxx
or any other DJ application. Ideas are studied; code, layouts and look are our own.

## 1. What the reference apps do best

| App | What is worth beating |
| --- | --- |
| DJ Sugar (Mixxx fork) | Streaming in the library: YouTube, SoundCloud, Spotify loaded straight to a deck, fast parallel downloads, SponsorBlock. Phones as a real target (Oboe, touch UI). DDJ-FLX4 over USB and BLE MIDI. Mixxx's huge set of controller mappings, recording, broadcasting, vinyl control. Free and open. |
| openDJ | Rust end to end. Groove box, looper and synth decks. Band FX (an effect on only the lows, mids or highs). One Release button that lets every effect go in its own way. A mixed-set editor that can redo a transition. |
| OpenFadeR | Layout and theme are data: one file restyles and rearranges the whole window while the app runs. Several layouts over one shared playback state. Stems computed lazily, only when a stem control is first used, then cached. Reads and writes the libraries of rekordbox, Traktor, Serato, VirtualDJ and Engine DJ. USB export, DMX lighting, an edit timeline. |
| Serato | Calm, uncluttered screen; stable under any load; low CPU. Parallel and stacked waveforms that make beatmatching readable at a glance. Instant stems. Reference DVS. Hardware works the moment it is plugged in. |
| VirtualDJ | Real-time stems with no pre-analysis. Sandbox: rehearse the next transition in the headphones while the audience hears the live mix. Everything scriptable and skinnable. Any controller. Video and karaoke. |
| rekordbox | Library preparation: phrase analysis with coloured sections, My Tag, intelligent playlists, related tracks, cloud library sync, export to CDJs. Lighting driven by phrases. |

## 2. Principles

1. One state, any shape. The screen is a function of window size and what the DJ is doing.
   There are no fixed layouts and no breakpoints. Modules declare their minimum, preferred and
   maximum size and a priority. A layout solver places them for any width and height, from a
   phone in portrait to a 4K desktop or Samsung DeX. Resizing animates continuously.
2. The mix is the subject, not the decks. The main view shows both tracks on one shared beat
   ruler: what plays now, where the next track will come in, and how the phrases line up.
3. Prepare less, play more. Analysis (tempo, key, phrases, energy, waveform) runs in the
   background as soon as a track is seen. Stems come in real time. Streaming tracks behave like
   local files.
4. Never drop audio. The audio thread never allocates, locks or waits on I/O. Every UI and
   analysis load is measured against that rule in CI.
5. Everything is data. Themes, layouts, controller mappings, effect chains and pad modes are
   files. Users can change them without rebuilding, and share them.
6. Calm by default, deep on demand. The first screen shows only what a set needs. Every power
   feature is one gesture or one command away and never clutters the default view.

## 3. Our own ideas

- Mix lane. A full-width, beat-aligned strip that shows both tracks on one ruler. The incoming
  track is drawn at its future position, so the DJ sees which phrase of A meets which phrase of
  B before pressing play. Dragging B along the lane moves its cue-in by whole phrases.
- Transition planner. Choose the next track and DJ Sugar proposes a cue-in point, an EQ swap
  and an effect, aligned to phrases. Rehearse it in the headphones (Sandbox), then perform it
  by hand, let the app perform it, or mix the two. One undo restores the state from before the
  transition.
- Command bar. One input that searches local and streaming tracks and also runs actions:
  "load to B", "loop 8", "echo out", "export USB".
- Up next. Suggestions ranked by key fit, tempo, energy direction, play history and genre.
  Each one says why it was picked. Streaming results appear alongside local ones.
- Two faces, one state. Landscape (phone, tablet, desktop) is a full professional layout:
  stacked scrolling waveforms across the top, two complete decks (jog, pitch, hot cue / roll /
  slicer / sampler / stems / key pad modes, loops, stem mutes, FX unit with band and release)
  around a full mixer (trim, three-band EQ, filter, meters, channel faders, crossfader,
  headphone cue), and the library below with sources, track table and Up next. Small
  landscape screens drop the library and FX rows behind a button and enlarge touch targets.
  A classic menu bar (File, Edit, View, Deck, Library, Mix, Tools, Window, Help) sits on top
  on every platform; on macOS it moves to the system menu bar, on phones it folds into one
  button. Every action is in the menus, so nothing is only reachable by gesture.
  Portrait is the vinyl face: one platter ring holding both waveforms, the mixer in its hub,
  decks under it.
- Listen mode. A music-player face over the same engine: cover art, synced lyrics, an Up
  next queue and simple player controls. Unlike a plain player, every change of track is a
  real DJ transition: the queue shows how each track will come in (16-bar blend at the outro,
  echo out, bass swap), chosen by phrase, key and energy, in a selectable style (smooth,
  energetic, radio). Take over switches to the DJ view mid-song with no break in the audio:
  both decks, the mix in progress and the queue carry over, and the DJ can hand back at any
  time. Works for parties, warm-ups and as an everyday music player.
- Lyrics. Synced lyrics for every track, local or streaming: the current line rides on the
  waveform, the full text scrolls in a side panel, and a fullscreen karaoke view can go to a
  second screen. Sources: embedded tags, .lrc files beside the track, online lyric services,
  and transcription from the vocal stem when nothing else exists. Lyrics are searchable, so
  a track can be found by a line from it.
- Set memory. Every set is recorded as events: loads, cues, faders, effects. Any set can be
  replayed, edited, rendered to audio, or turned into a playlist.
- Phone-first touch. One-thumb controls in portrait, two-thumb in landscape. Every hit target
  is at least 9 mm. A phone can act as a remote screen for a desktop session.

Carried over from DJ Sugar: streaming sources and SponsorBlock, BLE MIDI and the DDJ-FLX4
mapping, our own JavaScript engine for Mixxx mappings (crates/port/js, written by us), and our
importers and exporters for other apps' libraries once they have been checked for third-party
code.

## 4. Feature scope: everything Mixxx has, plus DJ Sugar's additions

Mixxx is the baseline; every feature it ships is in scope:
- Decks: 2 or 4 decks, samplers (up to 64), preview deck, microphone and auxiliary inputs.
- Playback: key lock, pitch and key shift, sync with leader/follower, quantize, slip mode,
  reverse, censor, braking and spinback, beat jump, rate ranges, nudge and scratching.
- Cues and loops: main cue, 36 hot cues with colours and labels, intro and outro markers,
  saved loops, manual and beat loops, loop roll, loop move and resize.
- Mixer: EQ (several EQ types), filter, gain, kill switches, headphone cue and split cue,
  crossfader curves, talkover with ducking.
- Effects: chained effect units, every built-in effect, LV2 and other plugin hosts, presets.
- Library: tracks, playlists, crates, history, auto DJ, smart search syntax, cover art,
  metadata editing, file tag sync, browse folders, external library import.
- Analysis: BPM and beat grid, key, ReplayGain, waveform, intro and outro detection.
- Hardware: MIDI and HID controllers with scripted mappings, MIDI learning, vinyl control
  (timecode), multi-device audio routing, keyboard shortcuts.
- Output: recording, live broadcasting, multiple outputs, master and booth.
- Look: skins, themes, waveform types, 2 and 4 deck layouts.

DJ Sugar additions carried over: YouTube, SoundCloud and Spotify search and loading with fast
parallel downloads and SponsorBlock; the sample library (195 samples, loudness-matched) with
the sample picker and pad banks; DDJ-FLX4 over USB and BLE MIDI; touch-first Android.

## 5. Architecture (Rust only)

```
crates/
  core       time, beats, keys, ids; no dependencies
  dsp        SIMD kernels: time-stretch, resample, EQ, filters, effects
  engine     real-time graph: decks, mixer, FX, sampler; lock-free command and telemetry rings
  io         audio back ends: CoreAudio and AVAudioSession (macOS, iOS), WASAPI, ALSA, AAudio
  decode     audio decoding (symphonia)
  analysis   tempo, beat grid, key, phrases, energy, waveform pyramid; worker pool
  stems      real-time source separation, cached per track
  library    track database, smart crates, history, import/export adapters
  sources    YouTube, SoundCloud, Spotify, local folders
  lyrics     synced lyrics: tags, .lrc, online, transcription
  control    MIDI, HID, BLE MIDI; mapping runtime on crates/port/js
  layout     constraint solver for the fluid layout
  ui         renderer (wgpu), widgets, theme, text, input
  app        wiring, settings, platform shells (desktop, Android, iOS)
```

Decisions:
- UI: our own renderer on wgpu and winit, not Slint. Waveforms, the hub and the mix lane are
  GPU geometry at the display's refresh rate. A custom renderer is the only way to get fluid
  layouts and our own look without inheriting a toolkit's look. Text rendering uses a small
  shaping and glyph crate.
- Engine threading: one real-time thread per audio device, with commands in and telemetry out
  over SPSC rings. Analysis, decoding and stems run on a worker pool below real-time priority.
- Memory: pre-allocated pools sized at start. Track audio is decoded into memory-mapped,
  page-aligned buffers, so a 10-minute track does not need its full size in RAM on a phone.
- Dependencies: every crate added to the tree needs a written reason in deny.toml. Pure Rust is
  preferred.
- Tests: an allocation guard on the audio callback, golden-file tests for DSP, layout solver
  property tests across sizes from 320x480 to 3840x2160, and screenshot tests per form factor.

## 6. Order of work

The live plan with status is docs/ROADMAP.md.

1. core, layout solver and the ui skeleton: one window that renders the mockup's structure
   fluidly at every size on desktop and Android.
2. engine, io, decode: two decks, mixer, time-stretch; allocation guard in CI.
3. analysis, then library with local folders, the menu bar and the command bar.
4. Mix lane and Up next.
5. sources (streaming), samples, lyrics, control (crates/port/js and mappings).
6. stems, Sandbox, transition planner, set memory.
7. Importers and exporters, USB export, recording and broadcast.
8. Video, lighting, Automix (Automix only after its design has been agreed).

## Platforms

Android (arm64), iOS and iPadOS (arm64, Metal), Linux (x86_64, arm64), Windows (x86_64, arm64),
macOS (Apple Silicon, Intel). iOS specifics: UIKit shell through objc2, Metal through wgpu,
AVAudioSession with the playAndRecord category and the smallest IO buffer duration, Core MIDI
and Bluetooth MIDI, external display for the karaoke and player views, files through the
document picker. App Store rules forbid downloading executable code: yt-dlp style extractors
must be our own Rust code built into the app.
