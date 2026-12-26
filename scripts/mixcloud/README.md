# Mixcloud sets for Flow

`mixcloud_sets.py` lists Mixcloud mixes that come with a tracklist, so the transition rebuild
(`flow-train/data`) can line them up against the audio. It uses only the Python standard library and needs no
account or key.

```sh
python3 scripts/mixcloud/mixcloud_sets.py --tag greek --tag greek-music --per 300 --out greek.jsonl
python3 scripts/mixcloud/mixcloud_sets.py --tag jersey-club --search "baile funk" --timed --out club.jsonl
```

With no `--tag` and no `--search` it crawls the Greek tags (`greek`, `greek-music`, `laika`, `entexno`).

## Where the tracklists come from

- The public API (`api.mixcloud.com/<user>/<slug>/`) always returns `sections: []`, so it is not used for tracks.
  It is used for discovery: `/discover/<tag>/popular|latest/` and `/search/?type=cloudcast`.
- The tracklist comes from the site's GraphQL query (`app.mixcloud.com/graphql`, `cloudcastLookup.sections`).
  `startSeconds` is often `null` when you are not signed in, so you get the order without the times.
- Many mixes have no sections. Their notes are read instead, using the same rules as the app
  (`crates/net/src/mixcloud.rs`, `notes`). Those rules accept `01. Artist - Title`, `Artist – Title [Label]`,
  `[12:30] Artist - Title` and `Artist - Title (58:10)`. Fewer than three lines is not a list, and a second
  list numbered from 1 again ends the first one.
- Artist and title are sometimes swapped by the uploader. Rows from the notes have `"source": "notes"`.
  Check both orders against a catalogue (Deezer) before aligning, as the app does.

## Output

One JSON object per line:
`key, url, name, maker, seconds, plays, tags, source ("sections" | "notes"), timed (how many tracks have a start), tracks: [{artist, title, start}]`.
For each kept set, get the audio with yt-dlp (`https://www.mixcloud.com/<key>/`), run it through the analysis,
then delete the audio. Fill in missing times by Shazam or by aligning previews.

Be polite: the crawl waits `--sleep` seconds (1 s by default) between tracklist queries. It appends to `--out`,
so a stopped crawl can be resumed with the same file.
