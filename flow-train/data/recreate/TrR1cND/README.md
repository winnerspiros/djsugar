# TrR1cND decode pilot (window 44:15-54:15)

Produced by `odj/flow-research/decode/` (decode.py -> report.py -> enrich.py), run on a GCP CPU spot VM.
Pipeline: htdemucs on the mix (8 x 560 s chunks) -> Shazam on mix + stem clips (local host; GCP IPs are throttled)
+ YouTube-comment tracklist prior -> originals by `ytsearch1:` + htdemucs -> anchored alignment per song
(rate grid 0.80-1.25, joint 4-stem spectro-onset xcorr, 4 s blocks / 2 s hop, loop/jump re-search) ->
NNLS gain fit per stem, per 3 bands, per 0.46 s cell (~1 beat) -> subtract -> residual.

## score.json (schema `djsugar.setscore.v0`)
- `t0`, `duration`: window in mix seconds (all `*_t`, `mix_*` times are absolute mix seconds).
- `coverage`: `energy_explained_total`, `per_stem`, `seconds_ge50pct` (magnitude-spectrogram energy).
- `layers[]`: one per (song, stem)
  - `song` {artist, title, slug, shazam_key, source}
  - `stem`: vocals | drums | bass | other
  - `rate`: playback rate (mix time x rate = song time advance)
  - `segments[]`: {mix_start, mix_end, song_start, song_end, section_at_entry, section_at_exit}; a new segment = cue jump/loop/re-cue (offset change > 0.12 s) or a gap > 0.6 s.
  - `gain_curve_resolution_s` (0.464) and `eq_curve_db`: {t[], bands_hz [[0,300],[300,3000],[3000,11025]], low_mid_high[[dB,dB,dB]]} gain relative to the separated original stem (−120 = band killed).
  - `played`: {bpm, rate, key_if_no_keylock, key_if_keylock, pitch_shift_st_if_no_keylock}
  - `lyrics`: [{mix_t, song_t, line}] (vocals layers only; LRCLIB synced lines mapped through the time map) or null
  - `fx`, `pitch_shift_st`: null (not decoded yet)
  - `confidence_max_z`
- `per_second[]`: {t, explained (0-1), songs[]}
- `layers_at_once_1s[]`: number of song+stem layers per second.
- `residual_events[]`: {stem, start, end, resid_frac}: loud cells with >50 % unexplained energy (fx, samples, scratches, unknown songs).
- `song_facts{slug}`: duration, bpm, key, key_conf, beats[], downbeats[] (beat_this final0, CPU), sections[] {start,end,label,rms_db} (coarse, energy-labelled), loudness_db_1s[], vocal_present_1s[], lyrics_source, lrclib_id.
- `mix_path_15s[]`: {t, bpm, key, key_conf, rms_db}.
- `summary`: max/mean songs and layers at once, unknown_regions [[start,end]].
- `rates{slug}`: every candidate tried (also those that did not align).

Other files: `report.md` (human summary, timeline, unknowns, lyrics), `layers.png` (layer timing preview).
- `previews/*.mp3` (odj dir only, not in git): 20 s of the *explained* mix (sum of fitted layers, all songs, mix phase) around each song's longest segment.
- `score_raw_iter.json`: decoder output before enrichment.
Window choice: densest 10 min by audio-novelty change candidates (32 changes in 44:15-54:15, from reference_TrR1cND.md), not by measured layer count.
