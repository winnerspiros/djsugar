# Greek music resources for Flow (DJ Sugar automatic DJ)

Research only (web_search/web_extract, 2026-12-26). URLs were fetched
unless the Verified column says otherwise. Greek titles are transliterated.
Priority: 1 = use now, 2 = useful, 3 = reference only.

## Meters Flow must handle

| Dance / style | Meter | Grouping | Typical tempo | DJ handling |
|---|---|---|---|---|
| Zeibekiko | 9/8 | 2+2+2+3 (or 4+5 feel) | about 55-75 bars/min (reported BPM is often doubled or halved) | Solo dance. Play the whole track, never beatmatch. Go in after an ending or fade; go out on the last chord, then a hard cut or a short gap into 4/4 laiko or tsifteteli |
| Karsilamas / aptaliko | 9/8 | 2+2+2+3 / 2+2+2+3 slow | varies | Same as zeibekiko: cut or let it end, no blending |
| Syrtos / kalamatianos | 7/8 | 3+2+2 | about 110-140 eighth-note groups | Circle dances. Group them into a block (medley); go in on a downbeat with a cut; inside the block, cut on bar 1 at a matched bar rate |
| Tsifteteli | 4/4 (2/4) | doum-doum-tek | 85-110 BPM | The main bridge between club/pop and laiko. Can be beatmatched with 4/4 club music when the BPM is half or equal |
| Hasapiko / hasaposerviko | 2/4 | even | slow 70-90 to fast 130-160 | Even meter, so it can be beatmatched; it often speeds up inside the song (tempo ramp). Do not lock the grid |
| Sousta (Cretan) / nisiotika | 2/4 | even | fast | Can be beatmatched, but live tempo drifts |
| Greek club/pop, trap | 4/4 | even | 90-128 BPM | Standard phrase mixing |

Rules for Flow (from the VirtualDJ Greek forum and the wedding/club DJ blogs below):
1. Detect the meter (bar length 7 or 9 eighth notes) before using any BPM.
   For 9/8 and 7/8 tracks, BPM in software is unreliable (a 2x or 1.5x
   ambiguity), and forum DJs say directly that mixing 9/8 with 4/4 "almost never" works.
2. Odd-meter tracks: a cut or end-to-start transition, or an echo/fade out
   of the last bar. No long overlap and no time-stretching of the
   bouzouki/vocal.
3. Sets come in waves: Greek pop/club, then laiko/tsifteteli (the bridge),
   then a zeibekiko (one, given space), then a traditional block
   (syrtos/kalamatianos), then an agreed final song back to pop. Avoid
   abrupt genre changes with no rhythmic bridge.
4. Hasapiko accelerates inside the track, so do not trust a single BPM; use a beat grid that varies over time.
5. Greek remixes (afro house, club edits of laiko) turn 9/8 and 7/8 material into 4/4. These are the
   safe beatmatch points between modern and laiko blocks.

## Catalogue (ranked)

| # | Name | URL | Lang | Licence | Size / contents | What Flow learns | Pri | Verified |
|---|---|---|---|---|---|---|---|---|
| 1 | Lyra dataset (Papaioannou et al., ISMIR 2022) | https://github.com/pxaris/lyra-dataset | EN meta, GR titles | CC BY-NC-SA (data) per paper | 1570 pieces, about 80 h, YouTube timestamped links, genre/region/instrument/dance metadata, mel-spectrograms | Labels for dance type and genre (syrtos, kalamatianos, zeibekiko, etc.), so Flow can train a meter/dance classifier | 1 | yes |
| 2 | Rebetiko Corpus (Zenodo) | https://zenodo.org/records/6211555 | GR | Open (see record; source rebetiko.sealabs.net) | 5165 songs, 3772 with lyrics; year, artists, instrumentation, dance (rhythm) | Dance/rhythm labels for rebetiko (zeibekiko/hasapiko/tsifteteli), so Flow can assign meters by title | 1 | yes |
| 3 | rebetiko-corpus-and-tools | https://github.com/kleines-gespenst/rebetiko-corpus-and-tools | GR/EN | MIT | Corpus subsets plus notebooks | Parsing code for #2 | 2 | yes |
| 4 | Greek Audio Dataset (GAD), Ionian Univ. (Makris, Kermanidis, Karydis 2014) | https://inria.hal.science/hal-01391043/document ; https://hilab.di.ionio.gr/index.php/en/music-information-research/ | EN/GR | Free research use | 1000 popular Greek songs: audio features, lyrics, mood and genre labels, YouTube links | Genre/mood priors for Greek pop/laiko/entexno; lyrics | 1 | yes |
| 5 | Greek Folk Music Dataset (Zenodo, 2025) | https://zenodo.org/records/15470305 (older version 7802609) | GR/EN | see record (open) | Hand-transcribed MIDI, aligned lyrics, dance metadata | Exact bar structure of folk dances (7/8, 2/4) from scores | 1 | yes |
| 6 | Multimodal Dataset of Greek Folk Music (ACM 2025) | https://dl.acm.org/doi/full/10.1145/3748336.3748339 | EN | paper | Audio plus scores plus lyrics | Same as #5; the paper describes it | 2 | search only |
| 7 | Holzapfel "Meter inference in a culturally diverse corpus" (ISMIR 2014) | https://www.cp.jku.at/research/papers/Holzapfel_etal_ISMIR_2014.pdf | EN | paper; data on request | Cretan, Turkish, Carnatic, Hindustani; meters including 7/8 and 9/8 | Bar-tracking method for odd meters (an approach of the madmom/bar-pointer type) | 1 | search only |
| 8 | Sousta corpus (Holzapfel and Benetos, ISMIR 2016) | https://archives.ismir.net/ismir2016/paper/000156.pdf | EN | paper; data on request | Cretan sousta: audio, scores, beat annotations | Beat ground truth for fast 2/4 island dances | 2 | yes |
| 9 | Holzapfel research datasets page | https://www.kth.se/profile/holzap/page/research-datasets | EN | on request | Greek/Cretan rhythm similarity set; beat-tracking set (41x30 s with beat times) | Small beat ground truth for testing the Flow beat grid on Greek folk | 2 | yes |
| 10 | Pikrakis and Theodoridis, EMD tempo induction (ISMIR 2007, UoA) | https://archives.ismir.net/ismir2007/paper/000301.pdf | EN | paper | Greek traditional recordings, meter/tempo | Meter/tempo estimation for Greek odd meters | 2 | yes |
| 11 | ISMIR 2007 paper 297 (Greek rhythm) | https://archives.ismir.net/ismir2007/paper/000297.pdf | EN | paper | Greek traditional rhythm analysis | Same area as #10 | 3 | search only |
| 12 | VirtualDJ Greek Forum: "Metrima bpm" thread | https://virtualdj.com/forums/257045/Greek_Forum/_______________bpm.html | GR | forum | 2 pages, 2024 | Real DJ habits: 9/8 vs 4/4 is hard to mix; BPM halving and doubling; phrasing over BPM | 1 | yes |
| 13 | djcreations.gr "Greek wedding party songs" | https://djcreations.gr/en/blog/greek-wedding-party-songs/ | EN (also GR) | blog | Set structure by waves (pop, laiko, traditional) | Order of the Greek set; zeibekiko needs space; avoid abrupt genre jumps | 1 | yes |
| 14 | weddingjockey.gr Lavalia wedding | https://weddingjockey.gr/lavalia-wedding-paralia-korinos-dj-seitan/ | EN | blog | Two playlists, one floor | Flow of Greek and international blocks | 3 | search only |
| 15 | dj-phoenix.com Greek wedding dance checklist | https://dj-phoenix.com/greek-wedding-dance-songs/ | EN | blog | Song checklist by dance | Seed list labelled by dance | 3 | search only |
| 16 | LRCLIB | https://lrclib.net/ (API /api/search) | multi | open DB, free API | Has Greek songs (e.g. Mitropanos "Zeibekiko (Live)" with Greek plain lyrics); synced coverage of Greek artists is thin (a test artist query returned 0) | Lyric timing for vocal-clash avoidance where present | 1 | yes (API) |
| 17 | stixoi.info | https://stixoi.info/ | GR | site copyright, no bulk licence | Very large Greek lyrics DB with composer/lyricist/year; no LRC | Song metadata and plain lyrics, for lookup only | 2 | yes |
| 18 | IFPI Greece charts (digital, airplay) | https://www.ifpi.gr/charts_en.html ; https://www.ifpi.gr/airplay_en.html | GR/EN | public charts | Weekly Top singles/albums/airplay | Popularity prior for Greek tracks | 2 | yes |
| 19 | Rythmos 94.9 playlist (soundis) | https://www.soundis.gr/rythmos949/playlist | GR | public web | Timestamped plays of a laiko/pop station, plus shows "Nychta me Rythmo" | Real song-order sequences (airplay adjacency) | 2 | yes |
| 20 | radioguide.fm Greek station playlists (e.g. Lampsi 92.3) | https://www.radioguide.fm/internet-radio-greece/lampsi-923/playlist | EN | public web | Daily timestamped plays per station (Dromos, Love, Kiss pages use the same pattern) | Song-order sequences; note that the metadata can be wrong (a Trivium track was listed) | 3 | yes |
| 21 | Mixcloud genre "greek-mix" | https://www.mixcloud.com/genres/greek-mix/ | GR/EN | per-upload | Thousands of Greek mixes; some have tracklists with timestamps | Real Greek DJ transitions and ordering | 1 | yes |
| 22 | Mixcloud "greek-music", "greece", "laika" tags | https://www.mixcloud.com/genres/greek-music/ ; https://www.mixcloud.com/genres/laika/ | GR/EN | per-upload | As above | As above, laiko-focused | 2 | yes (HTTP 200) |
| 23 | Mixcloud example: DJ Menelaos Koutsakos "The Greek Mix 2026" | https://www.mixcloud.com/djkoutsakos/the-greek-mix-2026/ | GR | per-upload | Current Greek mix | Modern Greek club ordering | 3 | search only |
| 24 | YouTube "Se rythmo 9/8... Zeibekika Non Stop Mix" | https://www.youtube.com/watch?v=_AyTIDwtgp0 | GR | YouTube | Non-stop zeibekiko mix | How DJs join 9/8 to 9/8 (end-to-start, no 4/4 inserted) | 2 | search only |
| 25 | Cratewire: Markos Kallis "Greek Afro House Mix 2026" | https://cratewire.com/sets/greek-afro-house-mix-2026-best-greek-remixes-markos-kallis-37692b93e3 | EN | public | Tracklist of Greek remixes | 4/4 remixes of laiko, used as bridge tracks | 2 | search only |
| 26 | SoundCloud Greek DJ remix sets (TUMBLES #003 Greek Euro Summer; Nikkos Dinno "Greek DJ Remixes") | https://soundcloud.com/tumblesmusic/tumbles-003-greek-euro-summer | EN | per-upload | Sets and remix playlists | Remix catalogue | 3 | search only |
| 27 | 1001Tracklists Greece entries (e.g. Cavo Paradiso Mykonos) | https://www.1001tracklists.com/tracklist/16pj9d69/regard-cavo-paradiso-mykonos-greece-2024-07-02.html | EN | site ToS, no scraping | Sets played in Greece, mostly international house | Little Greek-music value; venue context only | 3 | search only |
| 28 | MixesDB | https://www.mixesdb.com/w/Main_Page | EN | wiki | Still online in Dec 2026 despite the 2025 shutdown news; few Greek laiko entries | Format reference only | 3 | yes |
| 29 | Discogs style Laiko | https://www.discogs.com/music/style/laiko | EN | Discogs data dumps CC0 | About 7,373 masters; related styles Rebetiko, Entehno, Folk | Label/year/genre metadata for Greek catalogue (use monthly CC0 dump, not scraping) | 2 | yes |
| 30 | MusicBrainz tag "greek" / AcousticBrainz | https://musicbrainz.org/tag/greek ; https://musicbrainz.org/doc/AcousticBrainz | EN | CC0 | MB tags; AcousticBrainz frozen 2022 dump (BPM/key, low-level) | BPM/key for Greek recordings that have MBIDs; expect 9/8 BPM errors | 2 | yes (200 / doc) |
| 31 | RebetiChord rhythm trainer | https://rebetichord.gr/rhythms/tsifteteli | EN | site | Counts and groupings for each rhythm (tsifteteli 4/4 at about 85 BPM, etc.) | Groupings that templates can be checked against | 2 | yes |
| 32 | Psallidas, "To tsifteteli stin Ellada" (Univ. Ioannina thesis 2016) | https://olympias.lib.uoi.gr/jspui/bitstream/teiep/5871/1/369.pdf | GR | academic | Rhythmic analysis of tsifteteli | Variants of the tsifteteli pattern | 3 | yes |
| 33 | Kalamatianos, Greek national ICH inventory | https://ayla.culture.gr/wp-content/uploads/2025/04/2025-03-28_Kalamatianos_ENG-%CE%95%CE%B8%CE%BD%CE%B9%CE%BA%CF%8C-%CE%95%CF%85%CF%81%CE%B5%CF%84%CE%AE%CF%81%CE%B9%CE%BF.pdf | EN | gov doc | 7/8 description | Meter definition (3+2+2) | 3 | search only |
| 34 | Vavritsas, rhythm-kinetic analysis of Greek dances | https://www.wbc.poznan.pl/Content/205129/PDF/17_STUDIES_18_4.pdf | EN | paper | Dance-step and rhythm mapping | Phrase lengths of dances | 3 | search only |
| 35 | CompMusic usul (Turkish makam) examples | https://compmusic.upf.edu/examples-usul-mmt | EN | CC BY-NC | Aksak 9/8, curcuna 10/8 patterns, with annotated data | Transfer learning for Greek 9/8 (aptaliko/karsilamas share these usul) | 2 | search only |
| 36 | Ionian Univ. HY320 Music Informatics | https://di.ionio.gr/en/studies/undergraduate-studies/courses/1660/ | EN | course | Course page | Contacts for GAD and Greek MIR | 3 | search only |
| 37 | Greek ALT (lyric transcription) paper, 2026 | https://arxiv.org/html/2609.11302 | EN | arXiv | Greek song ALT corpus | Lyric alignment and timing models for Greek | 2 | search only |
| 38 | Pose-aware tagging for Greek traditional music (2026) | https://arxiv.org/pdf/2609.27094 | EN | arXiv | Builds on Lyra | Dance-type tagging | 3 | search only |
| 39 | Open-Greek-SinginDataset | https://github.com/A-MAIN/Open-Greek-SinginDataset/blob/main/README.md | EN | see repo | Greek singing voice | Vocal detection for Greek | 3 | search only |
| 40 | Greek Lyrics Generation (HAL) | https://inria.hal.science/hal-04060663/document | EN | paper | Greek lyrics corpus | Lyric structure (verse/chorus) | 3 | search only |
| 41 | Genius Greek hip-hop index | https://genius.com/Greek-hip-hop-mcs-annotated | GR | site ToS | Greek hip-hop/trap artist list | Seed artists for the trap block | 3 | search only |
| 42 | Spotify public playlists (Greek Trap - Best of; "Nychta sto Rythmo me Sfera" by DJ Paris) | https://open.spotify.com/playlist/3MEMvs0l9Nsy4xx5trcr1X ; https://open.spotify.com/playlist/4ADO6ribN12siyfWBCJ6MV | GR | Spotify ToS | Curated order, no timestamps | Order/adjacency priors for trap and radio-show laiko | 3 | search only |
| 43 | homestudioproject.gr "Pos ichografoume ena zeimpekiko" | https://homestudioproject.com/pos-ixografoume-ena-zeimpekiko/ | GR | blog | How a zeibekiko is recorded and counted | Bar and accent structure of 9/8 | 3 | search only |

Count: 43 entries.

## Gaps
- No public dataset of Greek club DJ transitions with timestamps. The best
  source is Mixcloud tracklists (#21-22), which must be collected by hand or through the API.
- Synced LRC coverage for Greek songs on LRCLIB is sparse.
- Holzapfel's odd-meter data is available on request only.
