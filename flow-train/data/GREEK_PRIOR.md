# Greek song facts and set prior

Built by `flow-train/scripts/`: `greek_kworb.py` (Kworb Spotify Greece totals + daily),
`greek_lookup.py` (Deezer: ISRC, year, label, BPM; LRCLIB: synced lyrics, top 500),
`greek_mixes.py` (Mixcloud tracklists), `greek_facts.py` (joins everything).
Raw files live outside the repo (`datasets/greek/`); sources in DATASETS_GREEK.md.

- `greek_facts.json`: per song `k` = norm(artist)|norm(title) (transliterated ASCII,
  mirrored by `flow/greek.rs::norm`), `isrc`, `genre`, `sub` (Spotify micro-genre),
  `meter` (9 = 9/8, 7 = 7/8, 4/2 even), `dance`, `bpm`, `felt_bpm`, `rank`, `year`, `synced`.
- Genres: everynoise genre pages (Spotify micro-genres) by Spotify artist ID, else Deezer
  album genre, else `intl`. Kapsoura: songs in kapsoura mixes/canon lists, or laiko zeibekiko.
- Meters: Rebetiko corpus (Zenodo 6211555) dance field, Lyra ids, dance words in titles.
- `greek_set_prior.json`: `odds` genre to next genre (smoothed, stay-in-wave and bridge
  rules plus mix counts), `technique` per pair, `waves` min/max songs, `blend_bars`,
  `tempo` bands (`analysed`: half = analysers double it), `whole` genres, `odd_ratio` 1.5.

Gaps: MusicBrainz answered 503 busy (Deezer used); GetSongBPM needs a key (skipped, so no
musical key); YouTube asked this host to sign in; Mixcloud mostly hides tracklists.
