# imitate: real-seam tables

- `seams.py`: djmix/transitions metadata -> `res/models/flow_seams.tsv` (18,686 seams: overlap, lead, cue shares, key, warp rate, stall, back).
- `refit.py`: re-downloads a Greek mix and its two tracks and refits each seam: NNLS per half-bar and band with both
  decks offered over a window 16 bars past either end, then a monotone fader and 3-band EQ per deck (isotonic, A falls,
  B rises, energy-weighted), and labels for teaser, filter, echo/reverb tail and loop from what the monotone curves miss.
- `greek_refit.jsonl`: the 196 Greek `ok` seams refit (8 mixes, 2026-12-26). Overlap in bars from the monotone fader:
  | deck on within | p10 | p25 | median | p75 | p90 | under 2 bars |
  |---|---|---|---|---|---|---|
  | 20 dB of peak | 6 | 10 | 19 | 37 | 59 | 3 |
  | 12 dB | 2 | 6 | 14 | 28 | 49 | 12 |
  | 6 dB | -1 | 2 | 6 | 14 | 25 | 45 |
  Fit R^2 median 0.5 (the old fixed-window fit 0.7, on a narrower window), monotone error median 2.9 dB. Bass swap
  median 7.5 bars after B's on. Labels: teaser 13, echo/reverb tail 65, loop 15, a filtered band on A 155 seams / B 141.
  The labels are heuristics, not checked by ear. Per-stem gains are not fitted yet.
