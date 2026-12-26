# Flow

Flow is the third way the player passes songs into each other, after Crossfade and Automix. It picks how each
pair of songs is mixed and runs that on the decks with EQ, filter, echo, loops, stems, tempo and key. The name
lives in one place, `flow::NAME`.

Code: `crates/app/src/flow.rs` (aura, planner, moves; pure and tested) and the runner in `state.rs`
(`flow_ready`, `flow_start`, `flow_step`, `flow_restore`).

## Setting

`listen_automix` is now three-way: 0 Crossfade, 1 Automix, 2 Flow. The old switch's saved 0 and 1 mean the same
as before, so nothing is migrated on disk. The player's chip cycles the three.

## Aura

Read per song from what its analysis already holds, in one pass over the deck waveform:

- bpm and grid confidence (low band on the beat against off the beat)
- key
- per bar: energy, bass weight, brightness, vocal presence: from the vocal stem's kept levels when the song's
  vocals were separated, else the mid band's share well above the song's usual share on loud bars
- phrases (intro, verse, chorus, build, drop, breakdown, outro) from `automix::phrases`
- loudness (LUFS), genre when known (none is known yet), whether the deck plays from stems
- intro and outro type: beat, ambient, vocal, cold

It is built when a pair is planned, once per pair of loads.

## Plans

| Plan | When | What |
| --- | --- | --- |
| Long blend | clean beat outro and intro | next song's drums first (stems or low EQ cut), melody in, bass swap on the middle phrase line, 16 or 32 bars |
| Vocal hand-off | next song sings early | first song's vocals muted (stems) or mids cut, next song's vocals over it, bass swap |
| Filter exit | bpm gap over 8%, other genre, or very different brightness | first song high-passed with echo rising, next song in at its own tempo |
| Loop bridge | weak outro (ambient, vocal, cold) on a steady grid | last bar of the last chorus looped under a blend |
| Drop cut | both high energy, next has a drop | filter and echo build on the first, hard switch on the downbeat into the next song's drop |
| Echo out | cold end | first song rings out on echo, next song comes in clean |
| Smooth fade | either song has no beat grid | an even crossfade, 4 bars of two seconds when the first goes out loud, else 8, highs softened |

A song tapped or skipped to gets a quick plan from where the first song is: on its next downbeat a drop cut, an
echo out or a 4 to 8 bar blend (a smooth fade or filter exit without a grid), never the same as the last.

Scores come from the auras; seeded chance (FNV hash of both titles) and `BOLDNESS` (0.65) weigh the bolder plans
up. The same pair always plans the same way.

### Effects, patterns and loops
On top of its family, a plan may add self-contained layers (`flow/fx.rs`). Each has its own deck, start, length and parameters, so they can be stacked.
- **Effect**: any engine effect except the utilities, loaded into a free slot of the deck's pad unit. Lanes drive its send and the parameter it sweeps, and it unloads once its tail has rung out. Deck gain is lowered while it plays.
- **Station scene**: a scene's X/Y pads and dial swept, released as an echo or a brake on a cut.
- **Pattern**: a rhythm (division, steps, swing, acceleration, density, duty) on a target: sampler stabs (a built-in or pack sound picked for key and genre), roll ladders, EQ, stem or crossfader trades, or hot-cue juggling. The engine plays it as a pulse lane, any number of steps.
- **Loop**: a roll sized by the `loop_length` lane, sweeping smoothly or in halvings in any direction. The length spans:
  - 2-8 bars to hold a groove;
  - a bar or 2 beats for a phrase again;
  - 1 to 1/2 beat for stutter;
  - 1/4 to 1/8 for rolls;
  - 1/16 to 1/32 for glitch;
  - below about 20 Hz of repeats, an audio-rate tone, tuned to a song's key, down to 2 ms.

  It lets go as a cut, a drop into the next song, a grow back or a brake, and can loop a single stem. It can also loop the captured sample layer on its sampler slot. Loop and roll pads go down to 1/256 beat, and no loop is shorter than 2 ms.

The scorer learns each layer from what it sounds like: family, send, length, rarity, placing, genre fit, a loop's rate, its tone against the keys, and what it holds (voice, kick). The priors come from the research; nothing is banned.

## Rules

- The user's queue is played in its order; Flow only decides how songs meet, never which song comes next.
- Mix-out on a phrase line: the outro, or the end of the last chorus or drop. Mix-in on the song's first bar, or
  the bars before its first drop for a drop cut.
- Tempo: within 4% the next song rides the first's tempo; 4 to 8% both meet in the middle; over 8% neither is
  bent. The next song eases back to its own tempo over 16 bars after the window. Keylock is on while bent.
- Key: compatible keys (one step on the wheel) need nothing. A clash is left alone on drums-only plans or when both
  play from stems; otherwise the next song moves at most two semitones during the window and back after.
- Two vocals together only when both are at most two bars and the keys agree; otherwise the next song's mids are
  held down until the swap.
- No plan twice in a row.
- Effects only inside the window. A seek, skip, pause, stop or a hand on the decks calls the mix off and hands every
  deck control back as the knobs and pads were; a tempo bend left then eases home over six seconds.
- Stems are faded by level (`Command::StemLevel`, the stem's volume control, which the engine glides per block),
  never switched by mute.
- Each plan is logged in one line, for example:
  `flow: "A" -> "B": long blend over 32 bars at A 3:12 / B 0:00, bass swap at bar 17, tempo 124->124 eased back over 16 bars`

## Runner

`flow::moves(plan, bar)` gives the mixer at any bar of the window: crossfade, per-deck EQ gains, filter, echo send,
stems heard, tempo bend, key shift and the loop. Steps are smoothstep ramps (a quarter bar for a swap). The runner
evaluates it every UI tick from the next song's position and sends only what changed; the engine smooths EQ and
filter changes per block. A Quick mix asked for by a tap or skip stays the short crossfade.

## Performing inside a song

With one song playing alone and no mix under way, Flow weighs a move once a phrase: on a section's start or 8
bars on from it (real downbeats from the grid), never more often. Doing nothing is the default and keeps whatever
chance the moves leave. `flow::perform` offers only the moves the phrase allows:

- **Edits** on the same deck, bar on bar: extend an intro, build or break by its last 8 bars; play a chorus or
  drop again; skip a later verse to the next chorus or drop; rewind the first drop. Both ends sit on phrase lines
  of the grid and 8 bars clear of the planned mix-out and the song's end, so the set's plan holds; a backward edit
  is the engine's own loop from the landing to the line, a skip a phase-kept seek. The log notes the bars an edit
  adds to the wait for the mix.
- **Stem moments** (with stems): a 4-bar breakdown (drums and bass out, back on the one) in a full groove; a
  4-bar sing-along (all but the voice out) on a sung chorus.
- **Layer moves**, each a remix moment holding only its kind of layer: a filter ride (build, break, verse), a
  riser or loop shrink with a drop 4 to 8 bars on, an echo or wash accent, a tease (a captured sample of another
  song), a tempo or key lift within the learned cap (chorus), a scratch over a break, an echo or stutter on a
  sung line. A drums-only **solo** joins the stem moments.
- Otherwise a free **remix moment** (`flow::remix`, `brain::remix`): one or two layers, one in Greek, pop and the
  hypnotic styles.

**Combos** are one idea over one phrase, drawn and judged as one move with one learned weight: a build arc
(riser, filter build, loop shrink, all ending on the drop's downbeat), a break arc (drums and bass out for the
phrase, an echo or wash thrown on its last beat), a drop arc (drums and bass out through the build, back on the
drop's one, with the riser layers over it). A combo may stack one layer more than a single move; any other
stacking keeps the remix brain's cost per layer. On a grid under 0.6 confidence only time-based moves play:
filter rides and echo or wash accents, no edits, stems or beat-timed layers.

Every move hands back what it touched (`flow::home`): filter, EQ and stem gains glide as lanes to the song's own
over a beat held to 0.3 to 0.6 s (0.45 s by time on an unsteady grid), never a step; tempo eases as before, loops
and lanes are let go. Once a played-out moment's effect tails ring out, its slots are checked: one still on or
loaded is logged and cleared. A combo's layer program is made before any of it plays; without one the combo is
journaled unavailable and nothing starts. The critic hears a combo whole: its stem mix with the layer program's
fader, EQ and filter curves (the effects' own sound is not rendered).

A rewind spins the song back (the engine's spinback, 0.6 s) and plays the drop again from its start. The critic
hears a drawn edit's seam (`critic::edit`), or the stem mix a stem moment makes, summed from the stems by their
gains over a clip around it (`critic::stem_moment`), against the same clip played straight, on a worker of its
own; a move not heard by its phrase line is let go, a bad one turned down, and its say is a learned feature.
A riser's program is as long as the bars to the drop and its layers end on the drop's downbeat. A lift is
scored by whether the lifted key still mixes (Camelot) with the next song's, and one that clashes is not played.
A tease cuts samples of the next song ahead, once a load, and takes its sample from the next deck; with none to
be had it is journaled as unavailable and costs the move nothing. A seek back or ahead during a move calls it off. The video follows: layer moves
show their looks, a spinback stops the picture with the sound, a stem moment thins it.

Each family's chance is a logistic score over the moment (section, bar energy and voice, room, minutes since
Flow's last move and the listener's last touch, a mix near, stems, an edit's energy seam) plus genre log-odds
from `odj/flow-research/in-song.md` (rewinds in dancehall, jungle, DnB, Greek; sing-alongs in Greek and pop;
loops in techno and amapiano). The listener's hands, a pause, a seek, another song or a mix call a move off;
played out or called off, it is judged, the weights saved to `flow_perform.tsv`, and a `perform` line goes to
the journal for training.

## The chip

While Flow is on, the chip's label waves a letter at a time (1.75 pt, 1.2 s) through a soft rainbow, the wave mark
in the first colour. It moves only while a song plays; Reduce motion shows the rainbow still.

## Next steps

- Lyric links: with word-timed lyrics, mix on a line that echoes the next song's first words, and time vocal
  hand-offs to line ends.
- Related picking: when the queue is empty, choose from Related with an energy arc over the set (warm up, peak,
  cool down), and plan the pair before it loads.
- Sample-accurate ramps in the engine for the swap and the cut.
- Per-genre styles (house long blends, hip-hop cuts, ambient long fades).
- A boldness slider for the user, in place of the constant.
