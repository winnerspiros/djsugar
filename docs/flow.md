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

## Song embedding (what fits after)

`flow::embed` (`crates/app/src/flow/embed.rs`) is DJ Sugar's own embedding of a song's sound: 64 numbers for
its production, timbre, voice, mood and scene. Songs that fit one after the other lie close. It was learned from
data, with no genre labels: which songs real DJs played next to each other (Raveform's aligned sets), which songs
share a public playlist (89 scene and country searches: Greek pop, laiko, rebetiko, Turkish arabesk, K-pop,
trot, reggaeton, Bollywood, amapiano and others), and two crops of the same song, all trained with a contrastive loss.
That is how it can tell TAMTA's modern Greek pop from Mazonakis's laiko. Nothing in it is specific to Greek
music, so it does the same for any country's.

API (for the ranker):

- `embed::embed(&critic::Heard) -> Option<[f32; 64]>`: from the mel frames a song's `sound::Spectra` already
  holds (`Spectra::heard`). `embed::embed_mono(&[f32])` works from mono at 11025 Hz. Both return `None` until
  the model is on hand.
- `embed::similarity(a, b)` is the cosine (-1 to 1; both vectors are unit length). `embed::fit(a, b)` gives
  0 to 1, the share of random song pairs whose cosine this pair beats. It is calibrated on the training songs,
  so 0.5 means a typical unrelated pair.
- `perceive` runs it first for every profiled song: `Profile::embedding` with `Model::Sugar` (64 values). It
  falls back to the CLAP / EffNet slots only where this model is missing. `Pair::of` already reads it as
  `sound`. Compare two embeddings only when `model` matches.
- The station's ranker (`station::pick`) adds the sound to its style term where the playing song and an
  offered one are both heard: each offered song's cosine to the one before it, ranked among the offered songs
  heard (1 the nearest, 0 the farthest), averaged with the scene's fit. Ranked, not the absolute `fit`, so it
  picks the nearest of what is on offer whatever the offer.

Model: `flow_embed.onnx`, an optional download from the `npu` release, kept as `models/flow/flow_embed.rten`
and run in rten on the CPU. It is a 4-block CNN (Conv, BatchNorm, ReLU, MaxPool, ReduceMean/Max, Gemm, L2 norm,
all rten-safe ops) with about 0.7 M weights and about 0.1 G multiply-adds per 10 s window. Three windows are
used, at 25, 50 and 75 % of the song. Input `mel` [1, 64, 216]: the critic's front end (mono 11025 Hz,
2048-point Hann every 512, 64 HTK mel bands 30 to 5400 Hz) in dB (`10 log10(p + 1e-10)`), band-major. Output
`embedding` [1, 64], unit length. Training and evaluation: odj `embed/scripts/` (`playlists.py`, `fetch.py`,
`train.py`). The app's parity test runs with `DJSUGAR_EMBED_DIR=<dir with flow_embed.rten + parity.json>`.

Held-out results (lists hashed out of training; each real next song ranked among it plus 99 random songs):
| Test | Recall@10 | AUC |
| --- | --- | --- |
| Random | 0.10 | 0.50 |
| Timbre baseline (mel mean and spread) | 0.22 | 0.63-0.64 |
| Model, DJ sets (418 pairs) | 0.58 | 0.845 |
| Model, playlists (965 pairs) | 0.61 | 0.87 |

Greek check: pop songs sit at cosine 0.67-0.92 to TAMTA, laiko at a mean of 0.51 (Mazonakis 0.587); a pop-pop
pair beats a pop-laiko pair 86 % of the time. The checkpoint was picked on the held-out lists, so these are
slightly optimistic.

## Song form and swap points

`flow/structure.rs` names each song's sections (intro, verse, pre-chorus, chorus, build, drop, break, bridge,
outro) on 8-bar phrase lines from a bar self-similarity matrix over level, bands, onsets, the vocal stem's
activity, chroma and 12 mel cepstra (`structure::mfcc`, a song-normalised MFCC per bar). The 8-bar lines' phase is the bar
offset that meets the most novelty and new sung lines; a line becomes a cut where the music changes, the next 8
bars sound unlike the last, or the sung lines change. Timed lyrics also mark the bars that are sung. The chorus is the block
that comes back most (its group count or, with a bar's lag allowed, its likeness to the other sections) and,
with timed lyrics, the one whose lines repeat most. A verse part sung right before the chorus each time becomes
the pre-chorus. Kept forms carry `"v": 2`, so forms read before this are read again.

`flow/points.rs` turns two forms into candidate swaps for the planner:

```rust
use flow::points::{candidates, Side, Point};
let a = Side { form: ctx.known.structure[0]?, lyrics: ctx.known.lyrics[0] };
let b = Side { form: ctx.known.structure[1]?, lyrics: ctx.known.lyrics[1] };
let best: Vec<Point> = candidates(a, b, 12); // best first
```

A `Point` is the moment B takes over: A at `out_bar` / `out_at` seconds, B at `in_bar` / `in_at`. The planner
lays its blend around it (B's entry earlier by the blend's length when it wants a long overlap). Fields:

- `out_label`, `in_label`: the section A finishes and the section B comes in on.
- `cue_out`, `cue_in`: each side's learned lift (log odds, capped at 1.2) from `CUE_TABLE`, plus 0.3 when the
  point opens a section.
- `words: Option<Wordplay>`: the best lexical link between A's last line (ending within 2 bars before the swap)
  and B's first line (starting within 2 bars after): `Play::Title` (one song's title sung in the other's line),
  `SameWord` (a shared content word), `Rhyme` (same last vowel and what follows, in the phonetic key
  `lyrics.rs` builds for Latin and Greek script and Greeklish), `Answer` (A asks or calls, B states). It carries
  the line and word indexes on both sides, the two words and its score (0 to 1, halved for unchecked timing).
- `score`: `cue_out + cue_in + 1.5 * wordplay - 0.4` when both sides sing at the swap.

Hard rules inside `candidates`: every point is on a phrase line of both songs (a section start or 8 bars into
one); no point lies inside a sung lyric line of either song (`points::mid_line`); A leaves after 40% of it, B
comes in before 45% of it. `exits`, `entries` and `wordplay` are public for a planner that pairs them itself.

### Cue table

`CUE_TABLE` holds, per section type, the share of B entries and A exits real DJs cue on in djmix/transitions
(the next track's cue-in time, the previous track's cue-out time), against the share of all bars of that type in
the same tracks; `lift` is the log of their ratio, capped at 1.2. Run: 34 transitions over 108 tracks
fetched from shard 0 (both sides matched over 70%), labelled by this segmenter without stems
(`points::tests::form_dump` with `FORM_LIST`/`FORM_OUT`), each share smoothed toward the bar share by 10
pseudo-counts. Entries land on intros (24% against 5% of bars) and builds; exits on outros (27% against 5%) and
bridges. Verse dominates both because most of these club tracks read as verse; more transitions would sharpen it.

### Accuracy

On 11 Harmonix Set songs (pop, R&B, club remixes; their annotations against the YouTube audio, LRCLIB lyrics,
no stems): 36% of seconds labelled as annotated, section boundaries found within 3 s at recall 0.51 and
precision 0.44. Before this round the same songs scored 16%; most of the gain is singing read from the timed
lyrics instead of the mid band. Remixes and rap without timed lyrics are the weakest.

## The chip

While Flow is on, the chip's label waves a letter at a time (1.75 pt, 1.2 s) through a soft rainbow, the wave mark
in the first colour. It moves only while a song plays; Reduce motion shows the rainbow still.

## The night's arc

`flow/arc.rs` is the set-level brain the next-song ranker asks: given the session so far it says what the next
one to three songs should aim for. A `Target` holds the slot (warm-up, build, peak, sing-along, release, slow,
close), the energy and how far from it is fine, a tempo range (half and double time count), how far the style
may turn, and how much a known, sung song is wanted. `arc::fit` scores a song against a target, 0 to 1.

- Pure core: `next(songs, context, profile, n)`. A song is a `Played` (start time, energy, bpm, turn of style,
  known, sung, the room's answer); the context is party or listening, the hour, the time in, a planned length
  and party mode's room sensing.
- Live: `arc::began` (from the planner and the online pick), `arc::answered` (every skip, keep, like, replay and
  volume move, through `audience::answered`), `arc::party`, then `arc::ahead(3, audience::sensed())`. The online
  pick (`station::shaped`) puts the target's fit into its `arc` feature, so the learnt weight on it still applies.
- How it decides: set position is time in over the expected length (asked, else the owner's usual party or
  listening length; past it the night stretches). The learnt energy shape is drawn between the room's low and
  high (a party the full range, listening a narrow band at the owner's energy for that time of day), moved by the
  owner's per-fifth bend, then by the room: answers to the last steps up and down lean it (skips on steps up aim
  lower), the mood shifts it a little, and steps are capped (+0.15, -0.2). After `peak_run` songs near the top, or
  when the room tires at the top, a release comes; held much longer late in a party, a slow song. A sing-along
  comes due by the gap since the last known song and where known songs sit in real sets. Style may turn more
  when the room turns away, at a release, and when this session's turns were liked.
- Learning from the owner: when a gap of 40 minutes ends a session, `Profile::learn` moves the usual lengths,
  the per-fifth bend (kept songs pull it, skipped ones push it), the energy kept per quarter of the day and the
  peak run; kept as one line in `flow-arc-profile`. No country or genre rules: only real sets and his sessions.

What the real sets say (Raveform, `odj/flow-research/arc/`, scripts and results there):

- Tempo, 4,245 mix beat grids: a steady climb of about 2.5 BPM over the set (from -1.6 to +0.9 around the set's
  median, the last tenth easing back in sets over 75 minutes); 43% end over 1 BPM faster than they start, 9%
  slower; a step between twentieths is 0.1 BPM at the median and 1.27 at the 90th percentile.
- Known songs, 78,344 plays in 4,911 mixes: widely played tracks are 9% rarer than average in the first tenth
  and 8% commoner at 70-80%, rarer again in the next tenth, back at the close; median 2 songs between them;
  15 tracks an hour.
- Energy, 215 mixes measured from their audio (loudness and onset density in 10 s frames): a short warm-up (the
  first 5-10%), then near the top with a dip at the middle, the highest stretch just after it (60-65%) and a
  wind-down in the last 5%. 81% end 0.2 or more below their peak; single mixes peak anywhere. Held-out error of
  the learnt shape 0.227, a flat line 0.230, a straight warm-up-to-peak ramp 0.263: mixes are loudness-even, so
  most of the arc is the opening, the close, the mid dip and short peaks (median 1-2 songs at the top before a
  step down of 0.15 or more).
- Caveats: Raveform is mostly house and techno broadcasts; pop parties and listening are learnt on device.

## Next steps

- Lyric links: with word-timed lyrics, mix on a line that echoes the next song's first words, and time vocal
  hand-offs to line ends.
- Related picking: when the queue is empty, choose from Related with an energy arc over the set (warm up, peak,
  cool down), and plan the pair before it loads.
- Sample-accurate ramps in the engine for the swap and the cut.
- Per-genre styles (house long blends, hip-hop cuts, ambient long fades).
- A boldness slider for the user, in place of the constant.
