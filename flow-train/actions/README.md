# DJ action decoder (Flow set recreation)

`act.py` recovers the controls a DJ moved from a mix, its decoded layers (score.json) and the songs' stems, using
analysis by synthesis with DJ Sugar's own engine. EQ and filter responses are measured through `flow_sim`
(`templates.json`), and echo/reverb tails are classified by rendering candidates through `flow_sim`. Every action
carries a capability id from `flow-train/data/recreate/capabilities.json` (`TYPE_CAPS`), or is listed as missing.

- `act.py templates|synth|decode|eval|rebuild` (see the docstring). Run it on a VM, never on the 1-CPU host.
- `run_synth.sh STEMDIR SEED...`: engine-rendered synthetic mixes with known actions, decoded and scored.
  `sum_eval.py` pools them into `synth_eval_pooled.json`.
- `run_probe.sh STEMDIR SEED TYPE...`: isolated probes (`ACT_ONLY=TYPE act.py synth`): one action type alone over
  the fades, loops and jumps, to check each detector sees its own move before the mixed test.
- `sweep.py THRESHOLDS.json TUNE_DIR... -- TEST_DIR...`: per-type confidence floors from a precision / recall
  sweep on synthetic mixes only (pooled precision >= 0.6, best recall), reported on held-out mixes; `decode`
  applies them through the config's `thresholds`.
- `setup_vm.sh` on the VM, then `run_vm_data.sh VM ZONE` on the host streams the decoded audio and songs.
- `run_clip.sh T0`: 30 s of the original next to the rebuild with and without the decoded actions, plus `flow_sim compare`.
- Output: `flow-train/data/recreate/<set>/actions.json` = {meta, stats, missing, vocabulary (every capability:
  detected or no detector), actions: [{t_mix, beat, deck, type, control, capability, value, curve, confidence}]}.

### v3 synthetic sweep (synth_1..8 tune, synth_9 held out; 10-12 cut for time)

With thresholds: fader, eq, eq_kill, filter_sweep, loops/rolls/jumps and stem_mute reach the target on tune. Brake gets
R 0.50 / P 0.67. Crossfader (R 0.50 / P 0.31), gate (0.38 / 0.33), echo/reverb (~0.4-0.5) and sample (R 0.08) fall
short. Flanger, phaser, scratch and backspin miss, so they are switched off (threshold 1.01) for the real set.
