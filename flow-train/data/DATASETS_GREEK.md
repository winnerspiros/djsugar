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


## Modern genres: trap, drill, hip-hop, reggae/dancehall, pop, kapsoura (added 2026-12-26)

Status: F = fetched, S = search-only. Licence "ToS" = public page, personal/research
use only, no redistribution. Pri 1 = fetch first.

### Charts and popularity (all modern genres)
| # | Name | URL | Lang | Licence | Size / contents | Flow learns | St | Pri |
|---|------|-----|------|---------|-----------------|-------------|----|-----|
| 44 | Kworb Spotify Greece daily | https://kworb.net/spotify/country/gr_daily.html | en | ToS | top 200 daily, streams, days, peak (24 Dec 2026: Toquel "MASSARI" #1) | popularity, era, current peak-time pool | F | 1 |
| 45 | Kworb Greece daily/weekly totals | https://kworb.net/spotify/country/gr_daily_totals.html , .../gr_weekly_totals.html | en | ToS | all-time GR chart totals per track | evergreen vs one-off hits; era tag | S | 1 |
| 46 | IFPI Greece charts (Top 100 singles digital, albums) | https://www.ifpi.gr/charts_en.html , https://www.ifpi.gr/digital_ien.html | el/en | ToS | weekly official charts, archive by week | official popularity by week | S | 2 |
| 47 | mdworks top songs Greece (Apple/Spotify/YouTube combined) | https://music.mdworks.dev/top-songs/greece/ | en | ToS | daily cross-platform top list | cross-check popularity | S | 3 |
| 48 | Soundcharts GR artists by monthly listeners (hip-hop filter) | https://soundcharts.com/en/artists/spotify-monthly-listeners/country/greece/genre/hip-hop | en | ToS (partly paywalled) | artist ranking | artist weight per genre | S | 2 |
| 49 | Chosic / Musicalyst "Greek drill" genre pages | https://www.chosic.com/genre-chart/greek-drill/ , https://musicalyst.com/genre/greek-drill | en | ToS | artist lists per Spotify micro-genre (greek drill, greek trap, greek hip hop, greek pop) | genre labels for artists | S | 2 |
| 50 | Wikipedia record charts sourcing guide (Greece) | https://en.wikipedia.org/wiki/Wikipedia:Record_charts/Sourcing_guide | en | CC BY-SA | where GR chart archives live | pointers | S | 3 |

### Greek trap / drill / hip-hop
| # | Name | URL | Lang | Licence | Size / contents | Flow learns | St | Pri |
|---|------|-----|------|---------|-----------------|-------------|----|-----|
| 51 | Spotify "Greek Trap - Best of" + user trap playlists | https://open.spotify.com/playlist/3MEMvs0l9Nsy4xx5trcr1X , .../5FF4IAQ77Mi0IlocxC2UAi , .../2gx3FyC9AJRuuqjIvLFsWR | el | ToS | curated orders, 50-300 tracks (Trannos, Snik, Light, Mad Clip, Toquel, Saske, Hawk, FY, Sin Boy, 1ntro, Lex, Thug Slime) | track pool, rough song order | S | 1 |
| 52 | Spotify "Greek Rap Hits" (GreekRapScene) | https://open.spotify.com/playlist/03KdKDaHpYLbwkQC4vT7Pg | el | ToS | hip-hop + trap hits | pool, era mix | S | 2 |
| 53 | SoundCloud Greek rap/trap DJ mixes | https://soundcloud.com/panos-kyriakidis/greek-rap-trap-music-mix-2-mp3 , https://soundcloud.com/v13k8ehzrqet/greek-trap-mix | el | ToS | full mixes, tracklist often only in comments | song order, transitions (audio only, no big download) | S | 2 |
| 54 | Greek drill remixes / type beats (SoundCloud) | https://soundcloud.com/romanuiberall/central-cee-doja-greek-drill-remix-prod-by-itb-beats | el | ToS | drill at 140-145 BPM | drill tempo band | S | 3 |
| 55 | Wikipedia Greek hip-hop (en) / Elliniko hip hop (el) | https://en.wikipedia.org/wiki/Greek_hip-hop , https://el.wikipedia.org/wiki/Elliniko_chip_chop | en/el | CC BY-SA | history, artists, labels (Terror X Crew, Imiskoubria, Active Member, Ill Sound) | era tags, artist graph | S | 2 |
| 56 | Crate Almanac Greece; Discogs (Terror X Crew, S.M.A.) | https://cratealmanac.com/countries/greece/ , https://www.discogs.com/artist/187152-Terror-X-Crew | en | ToS / Discogs data CC0 dumps | records, labels, years | old-school catalogue, years | S | 2 |
| 57 | Genius Greek rap pages (+ English translations) | https://genius.com/Light-baba-yaga-lyrics | el/en | ToS | lyrics with sections [Hook]/[Verse] | song structure (hook positions) | S | 2 |
| 58 | Athinorama hip-hop specials | https://www.athinorama.gr/specials/ellinikohiphop/article.aspx?id=2522749 | el | ToS | scene history | era context | S | 3 |
| 59 | Ivan Greko (drill) artist pages | https://www.getgreece.com/singers/ivan-greko , https://www.deezer.com/en/artist/83163632 | en | ToS | drill catalogue | drill pool | S | 3 |

### Greek reggae / dancehall
| # | Name | URL | Lang | Licence | Size / contents | Flow learns | St | Pri |
|---|------|-----|------|---------|-----------------|-------------|----|-----|
| 60 | Locomondo (Wikipedia, MusicBrainz) | https://en.wikipedia.org/wiki/Locomondo , https://musicbrainz.org/artist/a91975d3-b17f-4509-b68b-1dbb30f62dd8 | en | CC BY-SA / CC0 | discography 2005-, ska/reggae, many laiko covers | catalogue, reggae<->laiko bridge songs | S | 1 |
| 61 | Taf Lathos (Apple Music, Genius, Shazam) | https://music.apple.com/ca/artist/taf-lathos/1471124648 , https://genius.com/artists/Taf-lathos | el | ToS | dancehall/reggae-trap catalogue | dancehall pool 90-105 BPM | S | 2 |

### Greek pop (modern mainstream)
| # | Name | URL | Lang | Licence | Size / contents | Flow learns | St | Pri |
|---|------|-----|------|---------|-----------------|-------------|----|-----|
| 62 | Panik Records (Genius list, Discogs label) | https://genius.com/artists/Panik-records , https://www.discogs.com/label/991509-Panik-Entertainment-Group-Ltd | el/en | ToS / CC0 | roster: Foureira, Argiros, Marseaux, Josephine, Tamta etc. | pop catalogue, label = style cluster | S | 2 |
| 63 | Athens DeeJay 95.2 / Rythmos 94.9 streams (radio.net, mytuner) | https://www.radio.net/s/athensdeejay , https://www.radio.net/s/rythmos949fm | el | ToS | now-playing metadata (poll ICY titles, no audio) | radio rotation order = song-order prior for pop/laiko-pop | S | 2 |
| 64 | Athinorama nightlife "pistes" guide | https://en.athinorama.gr/nightlife/guide/pistes/ | en/el | ToS | club venues + who plays (Lohan etc.) | club context, set genres per venue | S | 3 |

### Kapsoura (heartbreak/love songs, modern laiko/pop ballads, bouzoukia)
| # | Name | URL | Lang | Licence | Size / contents | Flow learns | St | Pri |
|---|------|-----|------|---------|-----------------|-------------|----|-----|
| 65 | YouTube kapsoura mixes (DJ Rodoe, Stratos Asaridis "Love Hits Kapsoura Mix", DJ Ilias Wise) | https://www.youtube.com/watch?v=YrgntMzTtyA , https://www.youtube.com/watch?v=yBJJub_2LXY , https://www.youtube.com/watch?v=rzsdFQJx6P4 | el | ToS | 30-90 min mixes, tracklists in description | song order, cut-style transitions | S | 1 |
| 66 | Neopolis "Top 15 kapsourotragouda"; Pillowfights "25 varia laika gia megales kapsoures" | https://www.neopolis.gr/ta-top-15-kapsourotragouda/ , https://www.pillowfights.gr/do-re-mi/28-varia-laika-tragoudia-gia-tis-megales-kapsoures/ | el | ToS | canon lists | kapsoura canon seed list | S | 2 |
| 67 | Wiktionary "kapsourotragoudo" | https://el.wiktionary.org/wiki/kapsoyrotragoydo | el | CC BY-SA | definition | genre label | S | 3 |
| 68 | Bouzoukia guides (pistes, line-ups, how a night runs) | https://kratisoula.gr/en/guides/bouzoukia-first-time-guide/ , https://greekconcierge.com/calendar/bouzoukia-stages-athens-2026-27/ | en | ToS | programme structure (opening act, main singer, late zeibekiko/kapsoura wave) | set arc for laiko nights | S | 2 |

### BPM / key / lyrics / mixing-technique sources
| # | Name | URL | Lang | Licence | Size / contents | Flow learns | St | Pri |
|---|------|-----|------|---------|-----------------|-------------|----|-----|
| 69 | LRCLIB API (/api/get, /api/search, v2 search beta) | https://lrclib.net/docs | en | open, no key; lyrics user-submitted | synced LRC; Greek coverage sparse but rising for trap/pop hits | lyric timing -> vocal-free cut points | F | 1 |
| 70 | GetSongBPM API | https://getsongbpm.com/api | en | free key, backlink required | BPM, key, time sig per track | tempo/key for GR hits | S | 1 |
| 71 | Tunebat / SongBPM pages | https://tunebat.com , https://songbpm.com | en | ToS | per-track BPM/key/energy (Spotify-derived) | spot checks | S | 2 |
| 72 | Kaggle Spotify Tracks Dataset (114 genres, ~114k tracks, CC0-ish) | https://www.kaggle.com/datasets/maharshipandya/-spotify-tracks-dataset | en | per page (BSD/CC0 listed) | audio features; few Greek rows | genre tempo priors only | S | 3 |
| 73 | stixoi.info | https://stixoi.info/ | el | ToS | largest Greek lyrics DB, credits (composer/lyricist), rhythm notes for laiko | structure, credits, kapsoura canon | S | 2 |
| 74 | Ora DJ "Mixing different BPMs and genres" | https://www.ora-dj.com/dj-academy/transitions/different-bpms | en | ToS | gap rule: <6% beatmatch, 6-20% pitch bridge/echo/phrase cut, >20% echo/cut/break/halftime 2:1 | transition choice by tempo gap | F | 1 |
| 75 | DJ Ale Vibes tempo guide (Latin/urban) | https://djalevibes.com/en/all-you-need-to-know-about-tempo-and-bpm/ | en | ToS | hip-hop/reggaeton 85-100, dancehall 90-110, afrobeats 100-115; analysers err by 2x | tempo bands, octave errors | F | 1 |
| 76 | SCENE:ID interview PINGVI (Athens, 16-BPM shifts, private edits) | https://sceneid.net/greece/interviews/pingvi | en | ToS | how an Athens DJ handles tempo jumps and split nightlife | GR club habits | S | 2 |
| 77 | Greenhitz open-format genre jumps; taptempo half/double time | https://greenhitz.com/blog/mix-open-format-set-genre-jumps , https://taptempo.app/half-time-vs-double-time/ | en | ToS | open-format jump techniques | bridges | S | 3 |

## Mixing rules for Flow (modern Greek genres)
Gap rule (#74): tempo gap <6% -> beatmatch blend; 6-20% -> pitch bridge, echo-out or
phrase cut; >20% -> cut/echo/break or 2:1 half-time. Always test both 1x and 2x of the
analysed BPM (#75: analysers are often off by 2x for trap, reggaeton, laiko).

- Greek trap: 130-160 BPM grid, felt 65-80 half-time; treat 140 == 70. Blend 8 bars
  max (vocal-dense); cut at end of hook into next intro/hook ("drop-swap"), or
  echo-out on the last word. Mix in to 8/16-bar boundaries. Bridges: trap 140 ->
  drill 140-145 (same grid, beatmatch); trap 70 -> hip-hop 85-95 via cut; trap ->
  pop/laiko: cut or echo, never long blend.
- Greek drill: 138-146 BPM (felt 69-73), sliding 808s; short blends 4-8 bars on
  instrumental intros; cut on hook end. Bridge to UK/US drill freely (same band).
- Greek hip-hop (boom-bap/old school): 85-98 BPM; 16-bar verses, 8-bar hooks;
  blend 8-16 bars on drum intros; to trap = half-time (90 -> 140-ish needs cut,
  as 70 vs 90 is a >20% gap).
- Reggae/dancehall: reggae 60-80 (felt 120-160 double), dancehall 90-105,
  reggaeton/moombahton 95-108. Riddim-style quick cuts (selector style, 1-2 min per
  track, rewinds); dancehall <-> reggaeton beatmatch (gap <6%); moombahton 108 ->
  house 125 via pitch ride or echo. Locomondo laiko-reggae covers bridge to laiko.
- Greek pop (modern): 95-130; dance-pop 120-128 blends 16-32 bars like house;
  ballads 65-80 by cut. To trap: drop to 70 half-time feel via cut on chorus end.
  Peak-time pool = Kworb GR top 50 (#44).
- Laiko-pop / club crossover (Greek clubs, Lohan/Romeo/Akanthus style): sets run in
  waves: pop/trap/international -> laiko-pop -> (late) kapsoura/zeibekiko wave ->
  back up with a known up-tempo hit. Moves between waves are cuts or vocal intros,
  not beatmatched blends.
- Kapsoura: slow 4/4 ballads 60-85 BPM, or 9/8 zeibekiko (~120-140 eighths; never
  beatmatch to 4/4), some tsifteteli 4/4 ~ 100-130 for the come-up. Place late
  night (after ~02:00) in waves of 3-6 songs; enter with a cut on the previous
  song's end or a vocal/bouzouki intro (often a-cappella first line), exit with a
  cut into a recognisable intro of an upbeat laiko/pop hit. Keep each song nearly
  whole (singalong); no mid-song cuts. Chain within a wave by key/mood, not tempo.

## Data to fetch next (value per effort)
1. Kworb GR daily + totals HTML (#44-45): tiny, gives popularity and era for all genres.
2. LRCLIB lookups for Kworb top 200 (#69): synced lyrics -> vocal-free cut points.
3. GetSongBPM key + calls for same list (#70): BPM/key, resolve 2x errors.
4. Tracklists from YouTube kapsoura mix descriptions (#65) and SoundCloud trap
   mixes (#53): first real Greek song-order data.
5. Spotify trap/rap playlist orders (#51-52) via API metadata only.
6. Radio now-playing polling, Athens DeeJay/Rythmos (#63), one week.
7. stixoi.info credits/rhythm for kapsoura canon (#66, #73).
8. MusicBrainz/Discogs catalogues for labels (Panik, Minos EMI, Heaven) (#56, #62).
Not found: 1001Tracklists entries for Greek clubs (Lohan, Bolivar, Galaxy) and a
Boiler Room Athens Greek-trap set; MAD radio chart archive.
