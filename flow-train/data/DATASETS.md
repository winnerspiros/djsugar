# Flow training resources - public datasets, papers, code (catalogue v1)

Purpose: everything public that can teach DJ Sugar Flow how real DJs mix
(song order, transition placement/length, technique, EQ/fader curves,
effects, structure, energy). Research only; nothing downloaded.

Legend
- Ver: 200 = fetched OK from this host on 2026-12-26; S = host is blocked
  (Zenodo 403 / timeout) but page title + record confirmed via web search.
- Cost: M = metadata/annotations only (small); A = needs audio (large, or
  must be fetched from YouTube/stores per track).
- Learn: O=song order, T=transition placement, L=transition length,
  Q=technique (EQ/fader/cut), FX=effects, S=structure, E=energy, B=beat/key.
- P: 1 = use now, 2 = useful, 3 = nice to have / reference only.
- Licence values marked "?" are from memory/README summaries; check the
  repo LICENSE before redistributing anything.

## A. Real DJ mixes with track alignment (core for Flow)

| Name | URL | Ver | Licence | Size | Contains | Learn | Cost | P | Status |
|---|---|---|---|---|---|---|---|---|---|
| Raveform (Kim et al., TISMIR 2025) | https://mir-aidj.github.io/raveform/ ; paper https://transactions.ismir.net/articles/10.5334/tismir.288 | 200/S | CC-BY (paper); annotations see site | 4,902 mixes, beat/downbeat + functional structure for EDM tracks | metrical + functional (intro/build/drop/break/outro) labels, tied to DJ usage | S,T,L,B | M (+A YouTube) | 1 | known |
| The DJ Mix Dataset (mir-aidj/djmix-dataset, Kim et al. ISMIR 2020) | https://github.com/mir-aidj/djmix-dataset ; HF https://huggingface.co/djmix | 200 | CC-BY-4.0? (code MIT?) | 1,557 mixes, ~13k tracks (1001Tracklists) | tracklists, mix-to-track alignment, cue in/out, beats; HF splits: djmix/transitions, djmix/beats-mixes, djmix/beats-tracks | O,T,L,Q,B | M (+A YouTube) | 1 | known |
| djmix analysis site (ISMIR 2020 results) | https://mir-aidj.github.io/djmix-analysis/ ; https://arxiv.org/abs/2008.10267 | 200 | paper | - | stats: transition lengths, tempo changes, EQ use, cue positions vs. structure | T,L,Q | M | 1 | known (companion) |
| UnmixDB (Schwarz & Fourer, ISMIR 2018) | https://zenodo.org/records/1422385 ; https://hal.science/hal-02010431 | S | CC-BY-NC-SA? (CC music, mixotic-derived) | ~500 synthetic mixes from CC tracks, ~few GB audio | ground-truth start/stop, time-stretch, fade, EQ variants | T,L,Q,FX | A (moderate) | 2 | known |
| Methods and Datasets for DJ-Mix Reverse Engineering (Schwarz/Fourer 2019) | https://hal.science/hal-02172427v1/document | 200 | paper | - | method for recovering gain/EQ curves per track; describes UnmixDB | Q,L | M | 2 | paper |
| Mixotic (netlabel mixes, CC) | https://www.mixotic.net/ ; JKU subset https://www.cp.jku.at/datasets/fingerprinting/ | 200 | CC (per mix) | 200+ mixes with tracklists; JKU: 10 mixes w/ annotated timestamps | free mixes + tracklists; JKU set gives track boundaries | O,T | A | 2 | known |
| werthen dj-mix-evaluation-dataset (Werthen-Brabants) | https://github.com/werthen/dj-mix-evaluation-dataset | 200 | see repo | small | evaluation mixes with ground-truth transitions | T,L,Q | M/A | 2 | new |
| werthen dj-mix-ground-truth-extractor | https://github.com/werthen/dj-mix-ground-truth-extractor | 200 | see repo | code | extracts ground truth (offsets, gain curves) from mixes; thesis https://libstore.ugent.be/fulltxt/RUG01/002/494/859/RUG01-002494859_2018_0001_AC.pdf | Q,L,T | M | 1 | new |
| DJ Mix Transcription w/ multi-pass NMF (2024) | https://arxiv.org/abs/2410.04198 | 200 | arXiv | - | estimates per-track gain curves in real mixes; useful as fader-curve extractor | Q,L | M | 2 | new |
| Joint Estimation of Fader and EQ Gains of DJ Mixers (DAFx 2022) | https://dafx.de/paper-archive/2022/papers/DAFx20in22_paper_33.pdf | S | paper | - | differentiable estimation of fader + 3-band EQ from mixes (uses MixesDB/djmix) | Q,L | M | 1 | new |
| Reverse-Engineering the Transition Regions of Real-World DJ Mixes (NIME) | https://nime.pubpub.org/pub/g7avj1a7/release/1 | S | CC-BY? | - | analysis of transition regions: EQ swaps, bass handover, length | Q,L,T | M | 2 | new |
| Reverse Engineering of Music Mixing Graphs (2025) | https://arxiv.org/abs/2509.15948 | S | arXiv | - | differentiable mixing-graph estimation (generalises to DJ FX chains) | FX,Q | M | 3 | new |

## B. Cue points and transition generation

| Name | URL | Ver | Licence | Size | Contains | Learn | Cost | P | Status |
|---|---|---|---|---|---|---|---|---|---|
| M-DJCUE (Zehren et al. 2020) | https://github.com/MZehren/M-DJCUE ; https://arxiv.org/abs/2007.08411 | 200 | see repo | ~1,000+ EDM tracks, manual cue points | DJ cue points (where DJs start/stop) | T,S | M (+A) | 1 | known |
| CUE-DETR (ETH, ISMIR 2024) + EDM-CUE | https://github.com/ETH-DISCO/cue-detr ; https://arxiv.org/abs/2407.06823 | 200 | MIT? | ~5k tracks / 20k+ cues (Rekordbox exports from DJs) | cue point detector + crowd-sourced cue labels | T,S | M | 1 | new |
| DJtransGAN (Chen et al. ICASSP 2022) | https://github.com/ChenPaulYu/DJtransGAN ; https://arxiv.org/abs/2110.06525 | 200 | MIT? | code + pretrained | differentiable fader/EQ transition generator trained on real mixes | Q,L,FX | M | 1 | known |
| Cueit (open Mixed-In-Key-like) | https://github.com/CurePortal/Cueit | 200 | see repo | code | automatic cue point generator; heuristics to compare | T | M | 3 | new |
| ai-dj-v4 | https://github.com/Uday-461/ai-dj-v4 | 200 | see repo | code | hobby auto-DJ mixing; prior-art only | T,Q | M | 3 | new |

## C. Song structure / EDM sections

| Name | URL | Ver | Licence | Size | Contains | Learn | Cost | P | Status |
|---|---|---|---|---|---|---|---|---|---|
| EDM-98 / EDMFormer | https://github.com/25ohms/EDM-98 ; https://arxiv.org/abs/2603.08759 | 200 | see repo | 98 EDM tracks | intro/build/drop/breakdown/outro labels | S,E | M | 1 | known |
| Harmonix Set (Nieto et al. ISMIR 2019) | https://github.com/urinieto/harmonixset | 200 | MIT (annotations) | 912 pop/EDM/hip-hop tracks | beats, downbeats, functional segments | S,B | M (+A YouTube) | 1 | known |
| SALAMI | https://github.com/DDMAL/salami-data-public | 200 | CC0 (annotations) | ~1,400 tracks | hierarchical structure | S | M | 2 | known |
| SongFormDB (SongFormer 2025) | https://huggingface.co/datasets/ASLP-lab/SongFormDB ; https://github.com/ASLP-lab/SongFormer | 200 | see card (CC-BY-NC?) | ~10k+ songs w/ structure labels | large-scale functional structure; pretrained analyser | S | M | 1 | new |
| all-in-one (mir-aidj) | https://github.com/mir-aidj/all-in-one | 200 | MIT | code+models | joint beat/downbeat/section/function analyser trained on Harmonix | S,B | M | 1 | new (tool) |
| MSD sections/segments | http://millionsongdataset.com/ ; https://www.ifs.tuwien.ac.at/mir/msd/download.html | 200 | free research | 1M tracks, 280 GB full (10k subset 1.8 GB) | Echo Nest sections, bars, beats, tempo, key, loudness | S,B,E | M (big) | 2 | new |

## D. Beat / downbeat / tempo / key

| Name | URL | Ver | Licence | Size | Contains | Learn | Cost | P | Status |
|---|---|---|---|---|---|---|---|---|---|
| GiantSteps Tempo | https://github.com/GiantSteps/giantsteps-tempo-dataset | 200 | CC-BY-SA? | 664 Beatport EDM 2-min previews | tempo labels | B | M (+A previews) | 1 | new |
| GiantSteps Key | https://github.com/GiantSteps/giantsteps-key-dataset | 200 | CC-BY-SA? | 604 Beatport previews | key labels | B | M | 1 | new |
| GiantSteps MTG Key | https://github.com/GiantSteps/giantsteps-mtg-key-dataset | 200 | CC-BY-SA? | 1,486 EDM tracks | key + confidence | B | M | 1 | new |
| Beatport EDM Key Dataset | https://zenodo.org/records/1101082 | S | CC-BY? | 1,486 previews | EDM key | B | A small | 2 | new |
| Beat This! annotations (CPJKU) | https://github.com/CPJKU/beat_this_annotations ; spectrograms https://doi.org/10.5281/zenodo.13922115 | 200/S | CC-BY? | 16 datasets merged | cleaned beat/downbeat for many corpora | B | M | 1 | new |
| Beat This! tracker | https://github.com/CPJKU/beat_this | 200 | MIT | code+models | SOTA beat/downbeat | B | M | 1 | new (tool) |
| Ballroom annotations | https://github.com/CPJKU/BallroomAnnotations ; audio http://mtg.upf.edu/ismir2004/contest/tempoContest/node5.html | 200 | free research | 698 x 30s | beats/bars, dance styles | B | M | 3 | new |
| GTZAN tempo/beat | https://github.com/TempoBeatDownbeat/gtzan_tempo_beat | 200 | research | 1,000 x 30s | beats/downbeats incl. hiphop/disco/pop | B | M | 3 | new |
| BRID (Brazilian Rhythmic Instruments) | https://dx.doi.org/10.5281/zenodo.14051322 | S | CC-BY? | 367 tracks | samba/funk-related percussion beats | B (baile/afro-brazil) | A small | 2 | new |
| Candombe / Latin beat sets (TISMIR) | https://transactions.ismir.net/articles/10.5334/tismir.170 | S | CC | - | Afro-Latin beat annotations, few-shot beat tracking | B | M | 3 | new |
| AcousticBrainz dumps (bpm/key low-level) | https://acousticbrainz.org/download | S (timeout) | CC0 | ~7.5M submissions, dumps 100s of GB | bpm, key, danceability, loudness per MBID | B,E | M (big) | 2 | new |
| MusicBrainz DB dump | https://musicbrainz.org/doc/MusicBrainz_Database/Download | 200 | CC0 core | ~tens GB | IDs, artists, releases; join key | - | M | 2 | new |
| ListenBrainz dumps | https://listenbrainz.org/data/ | 200 | CC0 | large | listening sessions = real-world song order | O | M | 2 | new |

## E. Set order / tracklists / playlists

| Name | URL | Ver | Licence | Size | Contains | Learn | Cost | P | Status |
|---|---|---|---|---|---|---|---|---|---|
| MixesDB wiki dump (Internet Archive 2024-06) | https://archive.org/details/wiki-www.mixesdb.com_db-20240603 | 200 | site ToS (wiki) | ~100k+ tracklists | DJ, date, venue, ordered tracklist | O,E | M | 1 | new |
| 1001Tracklists (site) + unofficial API | https://www.1001tracklists.com/ ; https://github.com/elte0/1001-tracklists-api | 200 | ToS: no bulk scraping | ~500k tracklists | ordered tracklists with timestamps, genres | O,T | M (rate-limited) | 2 | new |
| tracklist-generator (1001TL-trained) | https://github.com/gmeehan96/tracklist-generator | 200 | see repo | code (+data?) | next-track model learned from DJ tracklists | O | M | 2 | new |
| Spotify Million Playlist Dataset | https://www.aicrowd.com/challenges/spotify-million-playlist-dataset-challenge | 200 | research-only, no redistribution | 1M playlists, ~5 GB | ordered playlists | O | M | 2 | new |
| setlist.fm API | https://www.setlist.fm/api | 202 | API ToS, non-commercial | huge | live concert setlists (order, Greek artists too) | O | M | 3 | new |
| Mixcloud tracklists (API) | https://www.mixcloud.com/developers/ | - | API ToS | huge | show tracklists (Greek radio shows) | O | M | 2 | see mixcloud-bulk.md |

## F. Audio-feature tables (bpm/key/energy/danceability)

| Name | URL | Ver | Licence | Size | Contains | Learn | Cost | P | Status |
|---|---|---|---|---|---|---|---|---|---|
| Kaggle Spotify tracks (114k, 125 genres) | https://www.kaggle.com/datasets/maharshipandya/-spotify-tracks-dataset | 200 | BSD? (Kaggle) | ~20 MB | tempo, key, energy, danceability, genre | E,B | M | 2 | new |
| Kaggle Spotify 600k tracks 1921-2020 | https://www.kaggle.com/datasets/yamaerenay/spotify-dataset-19212020-600k-tracks | 200 | Kaggle community | ~100 MB | same features, many Greek artists | E,B | M | 2 | new |
| Kaggle Spotify hit predictor (has sections count) | https://www.kaggle.com/datasets/theoverman/the-spotify-hit-predictor-dataset | 200 | Kaggle | small | features + chorus_hit + sections | S,E | M | 3 | new |
| Kaggle Spotify Electronic Music | https://www.kaggle.com/datasets/maxkuz/spotify-electronic-music-dataset | S | Kaggle | small | EDM features | E,B | M | 3 | new |
| Kaggle House Music DJ Library (key/bpm/chroma) | https://www.kaggle.com/datasets/enesayata/house-music-dj-library-key-bpm-and-chroma | 200 | Kaggle | small | a DJ's house library with key/bpm | B | M | 3 | new |
| Music4All A+A | https://zenodo.org/records/17400116 ; https://arxiv.org/abs/2509.14891 | S | research | ~100k clips | multimodal features + tags | E | A | 3 | new |
| MTG-Jamendo | https://github.com/MTG/mtg-jamendo-dataset | 200 | CC (audio) | 55k tracks | genre/mood/instrument tags | E | A big | 3 | new |
| FMA | https://github.com/mdeff/fma | 200 | CC-BY (meta) | 106k tracks | genre + echonest features | E | M/A | 3 | new |

## G. Lyrics alignment / stems

| Name | URL | Ver | Licence | Size | Contains | Learn | Cost | P | Status |
|---|---|---|---|---|---|---|---|---|---|
| DALI | https://github.com/gabolsgabs/DALI | 200 | academic (request) | 5,358 songs | word/line/paragraph-aligned lyrics + notes | S (vocal-in/out windows, avoid vocal clash) | M (+A YouTube) | 1 | new |
| JamendoLyrics MultiLang | https://github.com/f90/jamendolyrics | 200 | CC | 80 songs | word-aligned lyrics | S | A small | 2 | new |
| MUSDB18-HQ | https://doi.org/10.5281/ZENODO.3338373 ; https://sigsep.github.io/datasets/musdb.html | S/200 | research only | 150 songs, ~30 GB | 4 stems | stem-swap transitions | A big | 3 | new |
| MoisesDB | https://github.com/moises-ai/moises-db | 200 | non-commercial | 240 songs, 11 stems | multitrack stems | stem-swap | A big | 3 | new |
| MedleyDB | https://github.com/marl/medleydb | 200 | CC-BY-NC-SA | 196 multitracks | stems | stem | A | 3 | new |

## H. Genre-specific (Greek / hip-hop / afro / baile)

| Name | URL | Ver | Licence | Size | Contains | Learn | Cost | P | Status |
|---|---|---|---|---|---|---|---|---|---|
| Lyra (Greek traditional/folk) | https://github.com/pxaris/lyra-dataset ; https://arxiv.org/abs/2211.11479 | 200 | CC-BY-NC? | ~1,570 pieces, 80 h (YouTube ids) | genre, region, instruments, rhythm meter for Greek folk | B (odd meters 7/8, 9/8), genre tags | M (+A YouTube) | 1 | new |
| Greek Audio Dataset (GAD, Ionian Univ.) | https://hilab.di.ionio.gr/index.php/en/music-information-research/ ; HF segments https://huggingface.co/datasets/fruedaki/GAD_raw_segments_ALL | S | research | 1,000 Greek songs (laiko/entexno/rock/rebetiko...) | genre/mood + features + lyrics | genre clusters for laiko/entexno ordering | M | 1 | new |
| GreekSong2Piano | https://github.com/gerasmark/GreekSong2Piano-Dataset | 200 | see repo | small | Greek songs paired with piano covers | S (chords/melody) | M | 3 | new |
| Greek lyric transcription (2026) | https://arxiv.org/abs/2609.11302 | S | arXiv | - | Greek ASR for lyrics; vocal-aware blending | S | M | 3 | new |
| MCFlow (rap transcriptions) | https://github.com/Computational-Cognitive-Musicology-Lab/MCFlow | 200 | CC? | 124 verses | beat-aligned rap flow, rhyme | S (verse/hook), B | M | 2 | new |
| African Music Genre Classifier (HF) | https://huggingface.co/datasets/Hicks-Data/African_Music_Genre_Classifier_Dataset | 200 | see card | clips | afrobeats/amapiano/etc. genre labels | genre | A | 3 | new |
| MPB Corpus (Brazilian popular music) | https://arxiv.org/abs/2608.13842 | 200 | arXiv | - | melody/rhythm/harmony for Brazilian music | B | M | 3 | new |
| BRID (see D) | https://dx.doi.org/10.5281/zenodo.14051322 | S | CC-BY? | 367 | Brazilian rhythms | B | A | 2 | new |

## I. Crowd / energy / technique

| Name | URL | Ver | Licence | Size | Contains | Learn | Cost | P | Status |
|---|---|---|---|---|---|---|---|---|---|
| Sensing the Crowd (CWI MSc 2017) | https://www.dis.cwi.nl/files/Masters-2017-Ronja.pdf | S | thesis | - | wearable/club sensing vs. DJ choices | E | M | 3 | new |
| Rave heart-rate study (600k beats) | https://thedjloversclub.com/watch/600000-heartbeats-tracked-at-a-rave | S | article only | - | energy curve over a night | E | M | 3 | new (no data) |
| Mixxx (AutoDJ, analyzers) | https://github.com/mixxxdj/mixxx | 200 | GPL-2 | code | reference AutoDJ fade logic, beat/key analyzers | T,L | M | 2 | ours |
| mirdata loaders | https://mirdata.readthedocs.io/en/latest/source/quick_reference.html | 200 | BSD | index | loaders for ~60 datasets above (one-stop) | - | M | 2 | tool |
| madmom / essentia | https://github.com/CPJKU/madmom ; https://github.com/MTG/essentia | 200 | BSD / AGPL | code | beat, key, onset, danceability | B,E | M | 2 | tool |
| JAMS | https://github.com/marl/jams | 200 | ISC | format | annotation format for interchange | - | M | 3 | tool |

Gaps (searched, nothing public found): machine-readable DJ-school technique
curricula; annotated DJ performance videos with control-level labels (none
public); club crowd-reaction datasets with audio alignment; Greek club/laiko
DJ mixes with alignment; baile funk structure labels; public Rekordbox/Serato
cue exports beyond CUE-DETR's set. Best substitute for Greek/laiko: Mixcloud
Greek radio-show tracklists + djmix-style alignment pipeline run ourselves.

## Top 10 (start here)

1. djmix-dataset + HF djmix/transitions - real mixes aligned to tracks; direct labels for T/L/Q. (known)
2. Raveform - largest metrical+functional EDM labels tied to DJ mixes. (known)
3. CUE-DETR / EDM-CUE - ~20k real DJ cue points from Rekordbox users + detector.
4. DAFx 2022 fader+EQ estimation - method to turn any aligned mix into fader/EQ curves.
5. werthen ground-truth extractor - code to build our own aligned corpus (Greek mixes).
6. MixesDB 2024 dump - ~100k ordered tracklists for song-order modelling, offline, no scraping.
7. M-DJCUE - manual cue points, clean eval set. (known)
8. Harmonix Set + all-in-one - structure/beats incl. hip-hop/pop; pretrained analyser.
9. SongFormDB - large structure-label corpus beyond EDM (pop/Greek-like songs).
10. Lyra + GAD - only Greek-specific annotated sets (meters, genres incl. laiko/entexno).
