# imitate: real-seam tables

- `seams.py`: djmix/transitions metadata -> `res/models/flow_seams.tsv` (18,686 seams: overlap, lead, cue shares, key, warp rate, stall, back).
- `refit.py`: re-downloads a Greek mix and its two tracks and refits each seam: NNLS per half-bar and band with both
  decks offered over a window 16 bars past either end, then a monotone fader and 3-band EQ per deck (isotonic, A falls,
  B rises, energy-weighted), and labels for teaser, filter, echo/reverb tail and loop from what the monotone curves miss.
- `greek_refit.jsonl`: the 129 distinct Greek `ok` seams refit (8 mixes, 2026-12-26). Overlap in bars from the monotone fader:
  | deck on within | p10 | p25 | median | p75 | p90 | under 2 bars |
  |---|---|---|---|---|---|---|
  | 20 dB of peak | 5 | 8 | 17 | 36 | 55 | 3 |
  | 12 dB | 2 | 6 | 13 | 25 | 49 | 7 |
  | 6 dB | -1 | 2 | 6 | 14 | 25 | 29 |
  Fit R^2 median 0.5 (the old fit 0.6 on a narrower window), monotone error median 2.9 dB, bass swap median 6.5 bars
  after B's on. Labels: teaser 8, echo/reverb tail 48, loop 10, a filtered band on A 101 seams and on B 85. These are
  heuristics and have not been checked by ear. Per-stem gains are not fitted yet.
