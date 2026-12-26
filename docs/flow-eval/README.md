# Flow listening scorecards

Made by `scripts/flow-eval` (see its README) on the second flowfix batch (c313c1e89e: lanes count from the heard
time during a roll, blends start before A's fade-out, bass swap mid-fade, `FLOW_SET_MODE=pool`), offline on a CPU VM,
16 real songs. `greek.md` / `mixed.md` play the songs in the order queued; `greek-pool.md` / `mixed-pool.md` let
Flow pick the next song from the same pool. The 30 s MP3 around each transition is on the
[`flow-eval` release](https://github.com/winnerspiros/djsugar/releases/tag/flow-eval) as `<set>-tNN.mp3`.

4 of 22 transitions pass (greek 1/8, mixed 1/6, greek-pool 1/2, mixed-pool 1/6).

What fails, and why:

- **The Greek stall is gone**: all 9 queued songs play (was 3). But three seams (g04, g05, g07) have no Flow mix:
  A runs out or is cut without a plan, two of them at 28% and 10% played.
- **Off-grid cuts** fail 14 of 18 seams: B's first beat lands 31–298 ms off A's carried grid (gate: 30 ms). Most
  are planned fades that overlap under 2 s (B's intro quiet, A gone fast), so they score as cuts; the queued sets'
  tempo gaps of 13–33% leave nothing to beat-match.
- **Loudness holes/bumps over 3 dB** on 9 seams: up to 10 dB fading into quiet intros, 64 dB on a 1-bar echo-out
  (mixed t6: A is gone before B is heard), +5 to +11 dB where B arrives louder.
- **Pool mode** fixes most tempo gaps (1–13% on planned seams) but greek-pool heard 3 of 9 songs and mixed-pool's
  last two seams have no Flow mix.

No clipping; no vocal clash over 2 s.

## Gain and seams batch (rerun, not yet in the per-set files above)

Flow brings every song to one loudness, the crossfader sums to one song's power, EchoOut runs at least 4 bars,
the pool skips bundled samples, a Flow loop left behind by a remix or roll lets go after 12 s, and the knobs no
longer take Flow's own EQ, filter and gain moves for the listener's (with the glide home reading the bands the
right way round). Before, the deck coming in kept the last mix's EQ cut (0.6, 0.3, 0.18, 0.09 of the lows and
highs, mix after mix), so a set sank 8 to 10 dB within the hour.

| Set | Before pass | After pass | Worst hole before -> after | Worst bump before -> after |
|---|---|---|---|---|
| mixed | 2/6 | 0/6 | 64.5 -> 7.2 dB | +6.5 -> +4.6 dB |
| greek | 2/8 | 1/8 | 11.0 -> 12.0 dB | +5.1 -> +4.1 dB |
| mixed-pool | 0/6 | 0/6 | 71.1 -> 15.3 dB | +8.6 -> none over 3 dB |
| greek-pool | 1/2 | not rerun | | |

The passes lost are off-grid hard cuts (now 32-204 ms), which the transition rewrite is taking on.

