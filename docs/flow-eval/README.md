# Flow listening scorecards

Made by `scripts/flow-eval` (see its README) on rust at f7b1216deb (rerun after e82a12c239; e248e55518 scored the same but for a 5.3 dB hole in mixed t1, now 4.4), offline on a CPU VM, 16 real songs:
`greek.md` (9 Greek pop songs queued) and `mixed.md` (house, hip-hop and pop, 7 songs). The 30 s MP3 around each
transition is on the [`flow-eval` release](https://github.com/winnerspiros/djsugar/releases/tag/flow-eval) as
`<set>-tNN.mp3`. 1 of 8 transitions passes.

What fails, and why:

- **The Greek set stalls after 3 of 9 songs.** From 650 s on, deck 1 (g03) sits at 176.0–176.2 s of 216.7 s,
  playing but not moving, for over seven minutes; g04 is loaded on deck 2 and the 8-bar fade planned for it never
  starts. The harness stops after ten minutes with no new song.
- **Fades that are cuts.** The plans say 2–8 bar fades, but the songs are heard together for 0–4 s. Four of eight
  overlap under 2 s, so they are scored as hard cuts, and all four land B 99–265 ms off A's beat grid (gate: 30 ms).
- **Loudness holes** of 4.4–32.6 dB in five transitions (gate: 3 dB). The 32.6 dB hole is the echo-out into
  h03: A is gone before B is heard.
- Tempo gaps of 13–33% between neighbours in most transitions: the station's picks do not keep tempo, so no
  transition is long enough to beat-match and the beat-error check never applies.

No clipping, no vocal clash over 2 s.
