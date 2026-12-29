# v5 jobs: Greek kapsoura (owner) + worldwide genres

Output: gs://djsugar-flow-recreate/fit/v5/code/jobs_v5.jsonl. It has the same keys as jobs_v4, plus `needs_align`, `tracklist_source`, `labels`.
Candidates: fit/v5/code/candidates.jsonl.gz. Greek Shazam hits: fit/v5/greek_shazam/.

- find_world2.py: YouTube search (>20 min filter) -> watch-page ytInitialData -> chapters or description timestamps. Uses plain HTTP, no yt-dlp/JS; it's about 20x cheaper than `yt-dlp -j` on the 1-CPU Oracle box.
- shz.py: Greek mixes have no tracklist, so they are Shazam-fingerprinted (a 12 s clip every 45 s). Shazam 429s after about 3 quick calls per IP. Calls are sequential with adaptive backoff (about 3 clips/min), and the hits file is resumable.
- build_v5.py: picks one mix per channel (6-80 tracks, 20-600 s mean gap) and filters out compilation, lofi and "best of" uploads.

**v5 is NOT aligned like v4.** In v5, `beats` is `[]`, and `tracks[].in_mix/out_mix/t_start` are tracklist priors (`t_start_is_prior`). pilot_fit.py needs beats and DTW in/out, so v5 must go through the bulk/worker.py-style path first: fetch tracks, beat-track, DTW. YouTube needs cookies on GCP.

Greek kapsoura jobs carry `labels.style=crossfade_timing`. They teach WHEN to mix (phrase/bar placement), not technique, so don't train technique heads on them.
