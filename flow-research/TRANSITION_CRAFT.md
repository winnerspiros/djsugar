# Transition craft: what DJs do, and what Flow plays

Sources: 38,505 real transitions (flow-train/data/transition_prior.json, TRANSITION_PRIOR.md), the Greek set
prior (DATASETS_GREEK.md, greek_set_prior.json), DJ Norita's decoded set (recreate/TrR1cND, move_prior.json)
and the learned technique model (res/models/flow_technique.trees).

## What real DJs do

- Length. Median blend 16.75 bars; 73% of transitions overlap. By genre (median bars): progressive 8,
  trance 11, house 15, tech house 18, techno 21, drum and bass 23, hip-hop 3. By tempo: under 100 BPM about 4,
  100-118 about 10, 118-132 about 16.
- Greek sets: trap and drill blend 4-8 bars and swap on the end of a hook; hip-hop is cut into trap; laiko and
  reggaeton 4-8; dance-pop and club 16-32; kapsoura and rebetiko are played whole and entered by a cut or the
  song's vocal intro. Between unlike waves (laiko to pop, trap to pop) sets cut or echo out.
- Where. A leaves from a drop (47%), a break (33%) or its outro (19%); B enters on its intro (55%) or a build
  (25%); both on 16-bar lines. Nobody swaps in the middle of a sung line.
- How busy. Norita makes 3.5 moves a minute mid-song and about 30 a minute around a change: faders 12.5,
  stem mutes 5.4 (bass and vocals alike), reverb 1.6, EQ 1.1, tempo 1.0, filter 0.6. One control at a time
  most of the time (1.26 on average, five at most). The work is inside the transition.
- Tempo. 75% of transitions are within 3% tempo; 8% are more than 6% apart, and those are cut or echoed.

## The recipes Flow plays

| Recipe | What is heard | When Flow uses it |
|---|---|---|
| bass swap | B comes in with its lows cut, the basses swap on a 4-bar line | tempos within 6%, grids sure, EQ blend odds, no stems |
| short EQ blend | the same over the shortest blend (4 bars, 8 at slower tempos) | the same, the fade class of the model |
| drums first | B's drums under A, B's bass on the swap, B's voice once A's has ended | both songs have stems (Norita's stem-mute share) |
| vocal over instrumental | B's voice over A's instrumental | stems, B sings at its entry while A's end is instrumental |
| filter out | A rises out through a high-pass, B comes up under it | the model's filter class |
| loop out | A's last clean bar looped under B into B's phrase | a small share, from the loop rate in real mixes |
| echo throw | an echo thrown on A's last line, B on the next downbeat | tempos too far apart, no sure grid, or the genres' habit is an echo |
| quick cut | a cut on the 1 with a short echo | tempos apart with sure grids, or the genres' habit is a cut (hip-hop, laiko into pop) |

The odds come from the technique model (cut, fade, EQ blend, filter, echo) for the pair's tempo gap, keys,
vocals and genre, split by Norita's rates; the Greek set habit for the two genres triples its own recipe; the
recipe played last is halved. The pair's seed draws one, so a replan keeps it.

Blend length: the Greek set band for the genres when known (trap 4-8, pop 8-16, club 16-32), else the real
mixes' median to upper quartile for the genre (house and techno 16-32), else the shorter half of real blends at
A's tempo. Never under 8 seconds.

## The singing

The swap (the cut, the echo throw, the bass swap, B's first heard bar) must fall on a line end or a gap in both
songs. With timed lyrics Flow uses the aligned line times; without them, the sung bars from the vocal stem (or
the voice band without stems). A blend's bass swap moves to the nearest 4-bar line that is clear. Two voices
clash only when both sing in the same bar of the window; with stems the voices are handed over on the swap.

## Left alone

A song playing on its own is not touched. Skips and taps keep their own quick point. Odd-meter songs and
kapsoura are played to their end and echoed out of their last bar.
