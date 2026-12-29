# AI DJ: learned Flow

Goal: Flow decides what to play next and performs the transition (when to leave A, where to enter B, and
every control per bar) with models learned from real DJ mixes, not hand-tuned rules. The current rule
planner (`crates/app/src/flow/{craft,brain,sequence,station}.rs`) stays as feature source, candidate
generator, safety layer and fallback.

## 1. Decisions the models make

| # | Decision | When it runs | Output |
|---|----------|--------------|--------|
| S | Next-track selector | once per song, about 60 s before the planned exit | score per library candidate |
| P | Transition planner | once per chosen pair | exit bar in A, entry bar in B, overlap bars, family |
| C | Control-curve generator | once per plan (re-run on a skip or a nudge) | per-step control lanes over the overlap |
| F | Listener fine-tune | on device, after each outcome | small adapter / bandit state |

All three models read the same per-song embedding (computed once per song at analysis time, cached
next to the aura) plus a set-context vector. Each is under 50 ms per call on the S23U NPU and the three
together are under 20 MB.

## 2. Inputs

Per song (already computed by analysis, see `perceive.rs`, `structure.rs`, `embed.rs`):
- song embedding (`embed.rs`, 128-d), per-16-bar section embeddings (up to 32 sections)
- per-bar track: energy, loudness, low/mid/high band energy, vocal presence (stems), onset density,
  section label (intro/verse/chorus/drop/break/outro), downbeat confidence, lyric line active
- tempo, key (Camelot), length in bars, genre tags, mood

Set context (from `sequence.rs` / `history.rs`):
- last 8 songs played (embeddings, tempo, key, energy), minutes into the set, target energy arc point,
  station/mood if one is set, time of day, listener outcomes so far (skips, likes, replays)

## 3. Models

### S: next-track selector (two tower + set transformer)
- Song tower: MLP 128 -> 128 on the cached embedding plus tempo/key/energy/genre scalars.
- Set tower: 2-layer transformer, width 128, 4 heads, over the last 8 played songs plus a context token
  (set minutes, arc target, mood). Output: query vector.
- Score = dot(query, song) + small pair head over (tempo ratio, key distance, energy delta).
- Rules first narrow the pool to about 200 candidates (tempo window, repeat and artist spacing, station);
  the model reranks; beam search over 3 steps keeps the arc.
- Size about 1.5 MB fp16. One query per decision, candidates scored as one batched matmul.
- Training: DJ tracklists (djmix 5040 mixes, Raveform) as sequences; in-batch negatives plus hard negatives
  from the same genre. Needs audio embeddings per tracklist song (corpus).

### P: transition planner (pair cross-attention)
- Input: A's last 64 bars and B's first 64 bars as per-bar feature rows (Section 2), set context.
- Encoder: 4-layer transformer, width 96, over the 128 bar tokens with an A/B segment embedding.
- Heads: exit bar distribution over A (pointer over A's tokens), entry bar over B, overlap length
  (classes 0,1,2,4,8,16,32,64 bars), family (cut, blend, bass swap, echo out, loop out, filter, spinback).
- Decode: take top-k (exit, entry) pairs, then the safety layer drops ones that cut a lyric line or miss a
  phrase line; the best survivor wins, else the rule plan.
- Size about 2 MB fp16.

### C: control-curve generator (lane transformer)
- Output lanes are exactly `lanes.rs` `CONTROLS` (42) at 16 steps a bar, so plans are logged, replayed and
  compared in one format. Training reduces to 4 steps a bar (beats) and the app interpolates.
- Model: encoder-decoder, 4+4 layers, width 128. Encoder reads the P input plus the chosen plan;
  decoder emits one token per beat, each a 42-d vector: continuous lanes (fader, EQ, filter, fx amount,
  tempo) as means with a mixture head, discrete lanes (cuts, loop on, roll, stem mutes) as logits.
- Teacher-forced training; at run time one non-autoregressive pass with a mask-predict refine (2 passes),
  so a 32-bar plan is 2 calls, not 128.
- Diffusion over lanes was considered: better multi-modality but 10+ steps per plan; kept as a later swap
  if the mixture head proves too smooth.
- Size about 6 MB fp16.

### F: on-device fine-tune
- Not backprop through the transformers. Each model ends in a small linear head; the device keeps a
  per-listener low-rank delta (rank 4) on those heads plus the existing Thompson bandit over families
  (`brain.rs`). Updated from outcomes in `feedback.rs`: skip within 30 s of B = negative, full play or
  like = positive, replay = strong positive. Updates are a few hundred flops, done at idle.
- The delta is capped (L2) and decays toward zero so a few bad nights never undo the base model.

## 4. Safety layer (kept rules)
The models propose; the rules veto. A learned plan is refused and the rule plan used when any holds:
- the swap or exit falls inside a sung line (`craft::mid_line`, `craft::clear`)
- exit or entry is off a beat or off a phrase line (`brain::timed`, `phrase_lines`)
- tempo change beyond the deck limits, key clash with both vocals up, two basses at full for > 1 bar
- the curve leaves the mix silent or over 0 dBFS for a step (`critic.rs`)
- the model fails to load, times out (> 50 ms), or returns NaN
Every refusal is logged with the reason so the next training round sees it.

## 5. Runtime
- Models ship as ONNX, compiled per device by `djsugar_infer` (QNN on Snapdragon NPU, LiteRT/CoreML
  elsewhere, rten on CPU as last resort). Inputs fixed shape (64+64 bar tokens, 8 history) so the NPU
  graph is static.
- Budget per decision on S23U NPU: S < 10 ms for 200 candidates, P < 15 ms, C < 25 ms (two passes).
  Profiled on Qualcomm AI Hub before shipping. Total < 20 MB fp16 (int8 if the NPU prefers).
- Heat: every call is a one-shot at song cadence (about once a minute), never per audio block; QNN runs at
  the burst profile only for the call then drops back (`qnn set_heat`).
- Fallback: any model missing means the matching rule stage runs; Flow never stops.

## 6. Data
Corpus lives at `gs://djsugar-flow-recreate/corpus/` (schema `corpus/SCHEMA.md`, needs in
`corpus/MODEL_NEEDS.md`). One row per real transition:
- A/B identity, aligned per-bar features of both songs (Section 2), stems presence per bar
- the mix-time cue points: A out, B in, overlap, key and tempo moves
- the per-beat control series decoded from the mix (gain, 3-band EQ, filter, fx, tempo, loops, cuts)
  with a confidence per lane, in `lanes.rs` order
- set context: position in set, previous 8 tracks, DJ id, genre tags
The gold (already collected, `flow-train/data`, 413 MB) is the main training set, not new scraping:
- djmix: 1557 mixes, about 13k tracks, transitions with cue points and alignment quality
- Raveform: 4902 mixes with beats, downbeats and intro/build/drop/break/outro; 73k consecutive pairs
- harmonix, salami, edm98, edmcue, mdjcue: section and cue labels for the structure inputs
- greek: 8 mixes, 219 good seams; batches: 306 farm rows with alignments and seam log-mels
- recreate: Norita decodes (score.json, actions.json in the app's capabilities vocabulary), bulk moves
The action decoder (recreate, `flow-research/decode`) is the translator from mix audio to per-bar
actions, so its coverage caps what C can learn; it is assessed on Norita before C is trained.
Lanes without decoded curves are masked in the loss.

### Translator quality on Norita (2026-12-27)
Measured from `recreate/TrR1cND` (10 min of 61) and `norita_wolf` (10 min):
- Stem energy explained by matched songs: 70% (TrR1cND), 28% (wolf). After the action fit only
  12-38% per stem, so most of what she does is not yet explained.
- TrR1cND v1: 1513 events, 858 (57%) `unexplained_burst`, median confidence 0.15; 411 mapped actions,
  only 229 at confidence >= 0.5. v2 relabels bursts as samples (460) and scratches (73), but on
  synthetic held-out sets sample recall is 0.08 and scratch, phaser and flanger precision is 0.
- Solid on synthetic tests: hot cue jumps, loops, loop rolls, eq kills (P = R = 1). Weak: fades (P 0.57),
  echo/reverb tails (P 0.40), gate, filters, stem mutes on real sets.
- Only 2 of 2 decoded windows exist; the v3 real-set decode never finished. So C cannot be trained yet:
  the translator explains under half of a turntablist set and its labels on the busiest lanes are noise.

### Translator vs UnmixDB ground truth (2026-12-27, all 2460 mixes, 7380 tracks)
`flow-research/decode/unmix/` (unmix_eval.py, report.py, targets.py): tracklist-ordered alignment
(16-band spectro-onset xcorr over a 0.88-1.12 rate grid, top-15 peaks, order/overlap constraint), NNLS
per-band gain per 0.25 s, ramp fit inside the decoded overlap. Results (eval in gs://.../gold/unmixdb/eval/):
- cue (track start): median 0.06 beat, 86% within 1/4 beat. Tempo: 93% within 0.5%. Targets: 139k bars
  (`targets.py`, eval/targets.jsonl.gz).
- fades (both ends within 1 beat): fade-in 27%, fade-out 14%. The outer ends are right (fade-in start
  median 0.8 beat, fade-out end 2.7), the inner ends drift 5-9 beats: the decoded gain lags the label
  ramp (fade-out still at 0.83 of plateau at the labelled end). Gain curve MAE 0.27 (0..1).
  By effect: fades within 1 beat 52% with no effect (60% within 2), 27% with bass boost, 0-1% with
  compressor or distortion: UnmixDB applies those per track after the fader, so the audible ramp really
  is reshaped (leaves 0 fast, reaches the plateau ~10 beats late) and the labels are the pre-effect fader.
  A threshold-crossing fit was tried and was worse; real mixers put no compressor per channel, so the
  no-effect number (52%) is the one that applies to real sets.
- time-scale mode 64% (resample is mostly read as stretch); effect class 73% held out by set
  (bass P/R 0.94/0.92, distortion 0.96/0.82, compressor 0.53/0.66, none 0.57/0.52).
- UnmixDB has no filters, echo, stems, scratches or samples: those lanes stay measured only on renders.

### 200-mix pilot decode and its pseudo lanes on UnmixDB (2026-12-28)
`decode/events/`: evdec-0/1/2 decoded 199 of 200 pilot mixes (170 ok, 29 download failures); `events.py` gives
4081 changes, 1654 with per-bar audio features (gs://.../corpus/v0/events_pilot200.jsonl.gz).
`unmix_lanes.py` runs the same features and `pseudo_actions` rules on UnmixDB. Its mixes are clean linear
crossfades with a perfect grid, so any firing is a false alarm. The window is the overlap plus 2 bars:

| lane | false alarms per change, UnmixDB (2460; stems on 188) | fires per change, pilot (1654) |
|---|---|---|
| cut | 0.000 | 0.019 |
| filter (lp or hp) | 0.754 | 0.314 |
| filter_hp | 0.143 | 0.213 |
| echo_tail | 0.024 | 0.002 |
| bass_swap | 0.750 | 0.341 |
| drums_out | 0.271 | 0.124 |
| acapella_like | 0.016 | 0.054 |

So the filter, echo, bass-swap and drums-out rules fire at least as often on clean fades as on real sets. They
carry no label signal, and C is not trained on them. Only cut vs blend (from the DTW overlap) and the per-bar
features are used. To get real labels, these rules need replacing, for example by a constrained per-deck fit
against the track audio.

### Constrained per-deck fit (`decode/fit/`, 2026-12-28)
`deckfit.py` replaces the rules. Both songs are placed in mix time (song map, ±6 frame refine, optional no-key-lock
pitch). Per beat and per band (11 bands), an NNLS fit of mix power ≈ gA·A + gB·B uses a smoothness prior and
Gaussian gain sigmas. Gains are in dB relative to each deck's solo stretch, which cancels the master chain. Bands
below 2σ are censored (an upper bound), and bands the other deck masks are dropped. Each beat is then projected
onto fader + engine-measured 3-band EQ / filter templates (`templates.json`, one cost per active control), so
lane values are app control steps. Per-lane confidence comes from the projection SSE, the residual excess over the
solo floor and the gain precision. Echo is tested separately: the deck's last 2 beats repeat at 1/2, 3/4 or 1
beat with feedback 0.3–0.8, and the test fits the tail after the deck is gone.

Each lane's operating point (`lane_ops.json`) was tuned on UnmixDB sets 222+275 (720 changes) and on 300 synthetic
renders. Held-out results: UnmixDB sets 044/123/230/281 (4200 changes), and 400 flow_sim renders (`synth.py`) of
known EQ, filter, bass-swap and echo programs. Those renders use the test-set songs, a drive into limiter master, an
optional bass shelf and mp3 192k, with ±3 frame grid jitter:

| lane | FA/change UnmixDB, rules | FA/change UnmixDB, fit | precision synth | recall synth | ships (P≥0.8, FA≤0.05) |
|---|---|---|---|---|---|
| eq_low | – | 0.020 | 0.98 | 0.68 | yes |
| eq_mid | – | 0.007 | 0.98 | 0.48 | yes |
| eq_high | – | 0.013 | 0.93 | 0.33 | yes |
| filter | 0.754 | 0.016 | 0.94 | 0.20 | yes |
| bass_swap | 0.750 | 0.000 | 1.00 | 0.22 | yes |
| echo | 0.024 | 0.006 | 0.91 | 0.08 | yes |

Per-beat curve MAE on the synth renders while the deck is audible: low 2.1 dB, mid 0.6 dB, high 0.7 dB, filter
0.04. The lanes are precise but miss most moves. Short or shallow moves, filters under -3 dB and echoes hidden
under deck B are the misses. Distortion and bass-boost variants cause most of the remaining UnmixDB false alarms.

Real-mix placement is `dtwplace.py`: per-window DTW (Viterbi over 2 s chunk cross-correlations; loops and cue
jumps cost a jump penalty), a second pass at the measured rate, then a pitch choice (key lock, no key lock, or a
semitone). UnmixDB median placement error went from 39.9 to 30.2 ms. Measured rates that are negative or more
than 15 % off are now dropped as pitch candidates; they had been picked as pitches. That bug pulled UnmixDB-test
pitch accuracy down to 0.483. With the fix it is 0.826, level with the old aligner (0.829); on the synth
placement set it is 0.994 (old 0.969).
The lanes are learned readers (`lane_learn.py`) and pass the gate.

200-mix pilot re-decode (`pilot_fit.py` -> `gs://djsugar-flow-recreate/events/fit/`), labels by `pilot_labels.py`,
DJ-held-out eval by `c_eval.py` (5-fold DJ-grouped CV, pooled out of fold). 171 of the 200 mixes decoded
(29 failed: dead mix links). That gives 168 DJs, 872 changes, 28 235 bars and 2 873 moves. CV results, with the
corpus.v0 test split in brackets:

| | log loss | move acc | prec@rate |
|---|---|---|---|
| class prior | 0.453 (0.413) | 0.390 | 0.108 (0.097) |
| rule planner | 0.743 (0.699) | 0.186 | 0.047 (0.071) |
| C | 0.442 (0.400) | 0.409 | 0.105 (0.103) |

On the held-out-DJ CV, C beats both baselines in log loss but is under the class prior in confident-bar
precision, so C is not shipped. Its move-amount MAE is also worse (5.5 against 5.1). On the same DJ-held-out
changes the technique trees the app shipped scored log loss 1.599 (acc 0.456), worse than the class prior (1.142,
acc 0.500). The new GBM prior scores 1.108 but acc 0.499, and only with a 0.5 probability shrink to the prior that
the tree format cannot carry, so it is not clearly better. `res/models/flow_technique.trees` is now that class
prior (`tech_prior_export.py`: cut 0.134, fade 0.498, EQ blend 0.312, filter 0.054, echo 0.001; no echo was read
in the pilot, so echo throws are rare until a lane reads them).

Gaps to fix before C: whole-set decodes, a sample/scratch detector with real recall, per-lane
confidence calibrated on renders of known programs, and per-beat resampling in `lanes.rs` order.
P and S do not need the translator: they train on cue points and tracklists.

v4 whole-set decode (783 jobs, `jobs_v4.jsonl`, spot t2a VMs): 688 decoded, 91 failed (dead links), 4 never finished.
With the pilot fits that gives 859 fits, 4 964 labelled changes, 144 983 bars and 14 176 moves. DJ-held-out CV, with
the corpus.v0 test split in brackets:

| | log loss | move acc | prec@rate |
|---|---|---|---|
| class prior | 0.428 (0.410) | 0.407 | 0.086 (0.103) |
| rule planner | 0.735 (0.719) | 0.172 | 0.050 (0.043) |
| C | 0.416 (0.400) | 0.422 | 0.109 (0.130) |

C beats the class prior in both log loss and confident-bar precision on held-out DJs, so C v4 ships:
`gs://djsugar-flow-recreate/models/c_v4_final/` (`c_pilot.pkl`; eval in `fit/v4/eval_final/`). Its move-amount
MAE is still worse than the class median (5.29 against 4.92), so amounts keep the class median.
Technique: the GBM scores log loss 1.113 against the prior's 1.133 (old trees 1.530), but only with a 0.5 shrink to
the prior that `.trees` cannot carry. Its accuracy is level (0.479 against 0.479) and lower on the test split
(0.389 against 0.402), so `res/models/flow_technique.trees` stays the class prior.

v5 adds 187 new fits (DJ-held-out CV: 5 287 changes, 934 DJs, 939 mixes; eval in `fit/v5/eval_final/`):

| | log loss | prec@rate |
|---|---|---|
| class prior | 0.454 | 0.092 |
| rule planner | 0.764 | 0.056 |
| C v5 | 0.437 | 0.127 |
| C v4 | 0.423 | 0.181 |

C v4 looks better overall only because it trained on the v4 rows. On the v5 rows, which v4 never saw:

| | log loss | prec@rate |
|---|---|---|
| class prior | 0.715 | 0.134 |
| C v5 | 0.654 | 0.187 |
| C v4 | 0.696 | 0.154 |

Per genre, C v5 beats the prior in log loss in every genre except Moombahton (0.617 against 0.616, a tie). Its
precision is lower than the prior in Hip-Hop, Jersey Club, Moombahton, Phonk and Funk Brasileiro. C v5 beats the
prior in both log loss and confident-bar precision, so it ships: `gs://djsugar-flow-recreate/models/c_v5_final/`.
Amount MAE is 5.381 against the class median's 5.032, so amounts keep the class median. Technique log loss is 1.0823
against the prior's 1.1097 but it does not pass the ship rule, so `flow_technique.trees` stays as is.

### C v5 on device
C v5 now runs in the app, with no Python: `flow/cmove.rs` reads `res/models/flow_c.trees`. That file is the
LightGBM model as one-vs-rest tree tables, the same `DJGM` format as the technique trees (11 moves, 19 inputs,
300 trees each, 573 KB). `decode/fit/c_export.py` writes it from `c_pilot.pkl`. Thresholds are rounded down
to f32, so an f32 input takes the same branch. high_up and high_down never occur in the v5 labels, so they get
a constant -100 logit, as `c_eval.py`'s `lgb_P` gives them 1e-6. On 400 training rows the table matches the
pickle to a max abs difference of 2.0e-6, with the same top move on all 400. `c_parity.json` (24 rows) is
checked in a unit test.

What it decides: on a blend (long blend, vocal handoff, drum and loop bridges), the bar where the basses swap.
Of the window's 4-bar lines (every bar line when the window is under 8 bars), it takes the one with the highest
P(A low_down) + P(B low_up). Without the table, the rule stays: half way, on a 4-bar line. It runs once, on the
plan `brain::choose_with` picks (`craft::learned_swap`), not on every candidate. The safety rules run after it
unchanged: `place_swap` still moves the swap off a sung line, C's bar is dropped if it lands mid-line more often
than the rule's or fails the plan checks, there is still no echo, and fx_rate's
per-seam effect chance and the loop and queue rules are untouched. Amounts keep the class median, and the
technique stays the class prior.

Inputs, built as `c_rows` builds them:
- deck, bar from B's entry, bar from A's exit, overlap bars
- the technique one-hot, from the plan's family
- tempo gap folded as |log2|, genre group, and singing at A's end and B's start (`technique::input`)
- each deck's low/mid/high band dB for that bar and the other deck's, each less that deck's median over the
  window ±4 bars

Training read band power from the placed songs (`deckfit.py` `song_db`). The device has no per-band power, so it
uses the bar's waveform level times the band's share (mid is what low and high leave), in amplitude dB. Only the
difference from the median goes in, so the scale cancels; the band shape is an approximation. A bar outside the
song gets 0, as in training.

## 7. Training and evaluation
- Split by DJ, not by mix: 10% of DJs held out, so metrics say whether it learned DJing or one DJ.
- Metrics:
  - S: recall@10 and MRR of the real next track among 200 candidates from the same genre pool.
  - P: exit error and entry error in bars (median, within 4 bars, within 8 bars), overlap class accuracy.
  - C: per-lane accuracy (discrete), MAE (continuous) against decoded curves, event timing error in beats.
  - Human-likeness: a held-out critic (`critic.rs` model) score of rendered transitions, and A/B blind
    listens of model vs rule vs real DJ (share rated as real).
  - Baselines: the rule planner and the measured priors (`transition_prior.json`); the model ships only
    if it beats both on the held-out DJs.
- Compute: CPU for the small first version; brief spot L4/T4 or Hugging Face jobs for the transformers.

### Results so far
P v1 (2026-12-27): 2-layer transformer, width 64, about 100k params (0.4 MB ONNX), bar tokens from
Raveform sections and tempo, trained on 4678 Raveform exits/entries, chosen on 592 (val DJs), tested
on 382 from 72 held-out DJs. It does not beat the prior, so it is not shipped:

| | model median / within 4 / within 8 bars | prior | rule |
|---|---|---|---|
| exit A | 15 / 0.15 / 0.30 | 15 / 0.18 / 0.31 | 16 / 0.19 / 0.31 |
| entry B | 8 / 0.31 / 0.51 | 7 / 0.37 / 0.57 | 16 / 0.08 / 0.22 |

Overlap class 0.30 vs 0.29 majority. Reading: section labels plus position say little more than the
share histogram; the cue labels are alignment ends, not the DJ's choice, so they are noisy by several
bars. Next: per-bar audio features (energy, bands, vocals) from the corpus, the djmix cue beats as a
second label source, and a ranking loss over the rule candidates instead of a pointer over all bars.

S v1 (2026-12-27, shipped): hashed artist/song embeddings (65536 buckets each, width 32), query from the
last 4 songs and the genre family, score = dot + per-artist/song bias + same-artist/same-song terms
(`flow/select.rs`, trainer `models/code/s/train_s.py` in gs://djsugar-flow-recreate). Data: 168k
MixesDB tracklists from 25k DJs split by DJ (md5 % 10): 2.62M train transitions, 309k val, 350k test
(18676 mixes, 3432 held-out DJs). Checkpoint chosen on val at step 7000 (val 0.293 / 0.155); later
steps overfit. Test, real next song among 200 same-genre candidates drawn by play count:

| | recall@10 | MRR |
|---|---|---|
| S v1 | 0.319 | 0.169 |
| rule picker (same artist, spacing) | 0.076 | 0.056 |
| popularity | 0.048 | 0.029 |

17.4 MB ONNX (f32), released as `flow_select.onnx` on the `npu` release and fetched like the other
flow models; without it `select::next` is None and the planner runs as before. AI Hub, Galaxy S23 Ultra, qnn_dlc: 0.42 ms, all 60 ops on the NPU
(the app runs it on the CPU in rten for now). Not yet tuned: the 0.5
weight on its log share at the first lookahead step of `sequence.rs` (needs logged sets, not MixesDB).
Artifacts: gs://djsugar-flow-recreate/models/s/ (onnx, s.pt, s_metrics.json, train.log).
P v2 per-bar audio features: `fetch_feats.py` (YouTube, about 2 tracks a minute) resumed at nice 19 on
the 1-CPU host, shard 0 of 1, into `p2/feats/` (synced to gs://.../models/p2_feats/); P v2 trains once
most of the 1423 Raveform tracks are in.

Overlap model v2 (2026-12-28, shipped as `res/models/flow_overlap.trees`). This is the table behind
`technique::median_bars` (the candidate lengths). It is retrained with the 868 pilot changes whose DTW overlap is
usable, with their key, vocals, loudness and genre features. Their class one-hot is cut (under 1 bar) or blend, as
for the Raveform rows, because the pseudo lanes above carry no signal. Held out by mix (crc32 % 5 == 0), scored
the way the app reads it (the median bucket):

| held-out set | model | median bucket hit | within 1 bucket | log loss |
|---|---|---|---|---|
| pilot, 218 changes | v1 (shipped before) | 0.353 | 0.706 | 1.753 |
| pilot, 218 changes | v1 data, retrained | 0.367 | 0.725 | 1.726 |
| pilot, 218 changes | **v2** | **0.376** | **0.789** | **1.472** |
| Raveform + Greek, 3772 changes | v1 data, retrained | acc 0.427 | | 1.356 |
| Raveform + Greek, 3772 changes | v2 | acc 0.429 | | 1.357 |
| pilot blends only, 195 changes | v1 / v2 / always 16 bars | 0.277 / 0.303 / 0.256 | | 1.960 / 1.646 |

v1 is scored on the 3772 rows as well, but it was trained on them, so that row is left out. The pilot test is
small, so +2.3 points of median hit is about 5 changes. The fold is by mix, not by DJ.
The technique prior's weight in plan scoring stays 0 (`TECH_SHARE`): on the 118 held-out heard seams the learned
trees scored log loss 1.434, worse than the class prior at 1.182. Artifacts are in gs://djsugar-flow-recreate/models/technique_v2/.
Judge: v3.7 has the beat-sync fix. Its clean renders are grid-aligned by the measured A/B lag, and it reads
beat-phasor features for A alone, B alone and the overlap. Clean vs beat-error clips on held-out mixes score
0.815 (v2.3: about 0.51), and it is on `npu` as flow_judge.onnx.

New gold (`gold/`): mixesdb-2024 (about 100k ordered tracklists) feeds S once tracks are tied to
artist/genre embeddings the app can compute; iheart-airplay for radio-style order; UnmixDB has true
controls but its mixes are generated by fixed rules (and NC-ND), so it is the translator's test set,
not a style source.

## 8. Integration
- `flow/learned.rs` (new): loads the three ONNX models through `djsugar_infer`, builds inputs from
  auras, returns proposals. `brain::choose_with` asks it first; proposals go through the safety layer;
  the rule plan is used when none survives. Same for `sequence.rs` reranking.
- Every decision logs inputs, proposal, veto reason and outcome to `journal.rs` for the next round.

## 9. Phases
1. This doc; corpus needs agreed.
2. First version on what exists: P trained on djmix + Raveform cue points (position, tempo, genre, set
   context only, no audio features yet), measured against the prior on held-out DJs; ONNX export and
   AI Hub profile; wired behind the planner.
3. With corpus audio features: full P, then S, then C on decoded control series.
4. Listener fine-tune on device, blind listening tests.
