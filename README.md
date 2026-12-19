# DJ Sugar

DJ software written in Rust for Android, iOS, Linux, Windows and macOS. This is a new codebase,
written from scratch.

- Design and plan: [docs/DESIGN.md](docs/DESIGN.md)
- Target screens at seven window sizes: [docs/screens](docs/screens)

## Crates

| Crate | Purpose |
| --- | --- |
| app | The app itself: decks, player, library, search, lyrics, videos and Prepare |
| analysis | Tempo and beat-grid detection |
| asr | Places sung words in the sound, for timed lyrics |
| decode | Audio file decoding to stereo f32 |
| engine | The commands, telemetry and scenes the app hands its sound engine |
| interop | Moves a DJ library between DJ Sugar and other formats and playlist files |
| layout | Fluid layout solver: places modules for any window size |
| net | Streaming services: search them and fetch their audio for the decks |
| shell | Windows, input and presentation per platform |
| signin | A streaming service's own sign-in page in a window of its own |
| ui | GPU renderer and widgets |
| port/engine | Audio engine: decks, mixer and output, driven through named controls |
| port/control | Named controls shared by the engine, UI, skins and controller mappings |
| port/controllers, port/hid, port/js | Controllers: MIDI and HID devices and their mapping scripts |
| port/link | Tempo and beat sharing over the network |
| port/plugin-host | Runs audio plugins in a helper process |
| port/script | One-line actions for shortcuts, pads and mappings |
| port/separation | Stem separation on the CPU |
| port/spotify | Spotify for the decks: sign-in, the account's lists, and lyrics |
| port/stretch | Real-time time-stretching and pitch-shifting |
| port/timecode | Timecode vinyl and CD decoding |

## Build

```
cargo test --workspace
```
