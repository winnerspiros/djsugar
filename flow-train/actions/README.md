# DJ action decoder (Flow set recreation)

`act.py` recovers the controls a DJ moved from a mix, its decoded layers (score.json) and the songs' stems, using
analysis by synthesis with DJ Sugar's own engine. EQ and filter responses are measured through `flow_sim`
(`templates.json`), and echo/reverb tails are classified by rendering candidates through `flow_sim`. Every action
carries a capability id from `flow-train/data/recreate/capabilities.json` (`TYPE_CAPS`), or is listed as missing.

- `act.py templates|synth|decode|eval|rebuild` (see the docstring). Run it on a VM, never on the 1-CPU host.
- `run_synth.sh STEMDIR SEED...`: engine-rendered synthetic mixes with known actions, decoded and scored.
  `sum_eval.py` pools them into `synth_eval_pooled.json`.
- `run_clip.sh T0`: 30 s of the original next to the rebuild with and without the decoded actions, plus `flow_sim compare`.
- Output: `flow-train/data/recreate/<set>/actions.json` = {meta, stats, missing, vocabulary (every capability:
  detected or no detector), actions: [{t_mix, beat, deck, type, control, capability, value, curve, confidence}]}.
