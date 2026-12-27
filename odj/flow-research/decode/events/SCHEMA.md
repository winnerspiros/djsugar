# DJ transition corpus, schema corpus.v0

Location: gs://djsugar-flow-recreate/corpus/v0/ (events.jsonl.gz, splits by DJ). Code: odj/flow-research/decode/events/
(prep.py jobs from Raveform metadata, enrich.py catalogue facts, ev_worker.py per-bar audio features on GCP spot VMs,
events.py records). One JSON line = one song change A -> B in one mix. The model team reads this file; propose
changes here (bump to v1, never mutate v0 rows).

## Tiers
- `meta`: every Raveform alignment pair (DTW mix points, track spans, structure where human-labelled, catalogue facts).
- `audio`: plus per-bar features over +-60 s around the change from the mix audio and htdemucs stems, plus pseudo
  action targets. At most 10 changes per mix are decoded (evenly spaced) in the pilot.

## Fields
- `id` `<mix_id>:<idx>`, `split` train/val/test by md5(dj) % 10 (0 test, 1 val), `mix_id`, `dj`, `mix_title`,
  `mix_genres` (MixesDB, multi-label), `source`, `audio_url`, `t_change_mix` (s, midpoint of B in and A out).
- `A`, `B`: `id` (Raveform/YouTube id), `title`, `artist`, `isrc`, `year`, `genres` (Deezer album genres + MusicBrainz
  tags), `label`, `bpm_track` (from DTW span), `bpm_played`, `bpm_deezer`, `pitch_applied` (played/original - 1),
  `key_window` (Krumhansl on mix chroma where only that deck plays; audio tier only), `duration`, `align_match`,
  `has_struct`, `has_synced_lyrics`, `instrumental`.
- `a_leave.blend_start` / `a_leave.gone` / `b_enter`: `t_trk`, `share` of song, and if human structure exists
  `section`, `chorus_n`, `choruses_before`, `bars_to_next_section`, `next_section`; `lyric` (LRCLIB synced:
  `line`, `line_start_s`, `line_left_s`, `line_ending`). `wp`: loops (track beat repeated) and path slope.
- `transition`: `overlap_s`, `overlap_bars`, `length_class` (gap/cut/short<=8 bars/mid<=16/long<=32/xlong),
  `style_pseudo`, `tempo_gap` (original BPM ratio - 1), `key_dist_camelot`, `energy_lift_db`, `bass_swap_bar`,
  `bass_doubling_db`.
- `why_pseudo`: rule tags (energy_lift/drop/hold, vocal_clash_avoided, vocals_overlap, key_compatible/clash,
  tempo_gap_large, phrase_aligned_16_mixgrid, meta_only). Rules, not learned.
- `context`: `prev` (up to 3 earlier songs: id, title, bpm, genres, year), `set_min`, `set_frac`, `set_phase`
  (warmup <25 %, closing >80 %, else peak), `track_no`, `n_tracks_aligned`, `set_bpm_arc` (played BPM per song).
- `window` (audio): `t0`, `t1`, `bar0` (index of first bar; bar 0 = B's first matched beat), `bar_edges` (n+1, s),
  `beat_t`.
- `features` (audio, per bar, length n): `lo` (<150 Hz) `mid` `hi` (>4 kHz) dB, `cen` and `roll` (Hz),
  `onset_max`/`onset_mean`, stems `vocals` `drums` `bass` `other` dB, `chroma` and `bass_chroma` (n x 12);
  per beat: `beat_rms`, `vocals_beat`.
- `targets_pseudo` (audio, per bar): `bar`, `role` (A/AB/B from DTW spans), `mix_db`, `cut`, `bass_swap`, `filter_lp`,
  `filter_hp` (opening/closing), `echo_tail`, `acapella_like`, `drums_out`, `vocal_on`.

## Quality, read before training
- Mix points are DTW estimates (beat-level error); `overlap_s < 0` usually means an alignment hole, not a real gap.
- Targets are PSEUDO-LABELS from the mix sum (no per-deck truth). Rules: bass swap = largest bass-stem step >= 4 dB in
  the overlap; filters = rolloff step x0.7/x1.4 or low band step 8 dB with highs flat; echo tail = onset and level
  falling after A's matched end; cut = level jump > 9 dB with overlap < 1.5 bars. Not yet validated against the
  Norita decode (recreate/TrR1cND); validation numbers go here when done.
- The earlier per-deck NNLS farm curves failed agreement (PROGRESS.md) and are not included.

## Not available yet, proposed sources
- Mood/valence: needs Spotify audio features (deprecated) or AcousticBrainz dump (2022 snapshot, by MBID) or Last.fm
  tags (API key needed).
- Song structure / chorus numbers for most tracks: only 1,423 Raveform tracks carry human labels. Proposal: run
  all-in-one / allin1 structure on track audio (needs track audio: SoundCloud scsearch on GCP).
- Per-deck EQ/fader curves (true targets): need track audio + constrained per-deck fit (on/off HMM, then NNLS).
- Lyrics: LRCLIB coverage of electronic tracks is low; Greek sets are better covered.
- Scratch, hot cues, keylock: not observable from metadata; needs the action decoder (recreate/) on audio.

## Status
v0 build 2026-12-27:
- 63,142 transition records from 4,848 Raveform mixes and 1,676 DJs (split by DJ: train 50,052 / val 6,748 /
  test 6,342; DJs 1,344 / 166 / 166).
- 33,704 (53 %) have A's matched end more than 1 s before B's matched start: DTW matched only part of a song, so
  the real change sits in an unmatched stretch. Treat their overlap as unknown. event_prior.json drops them, leaving
  29,438 usable changes from 1,647 DJs.
- Human section labels on one side or both: 9,049. Synced lyrics at the change: 134 (electronic catalogue, low LRCLIB
  coverage). Deezer ISRC on A: 935 so far (enrichment runs on the 200-mix pilot first, then on all 45k tracks).
- Audio tier: 30 changes from 3 mixes so far. 3 spot c2d-highcpu-4 VMs decode 10 changes per mix at about 50 s
  each, so the 200-mix pilot takes about 11 h.
- Not in v0 yet: Greek seams (data/greek, 152 ok rows from 7 mixes), the djmix Mixcloud mixes, and the Norita decode
  (recreate/TrR1cND: 70.4 % stem energy explained, rebuild distance 13.77 with actions vs 15.18 for layers only).
