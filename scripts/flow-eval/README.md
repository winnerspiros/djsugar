# Flow listening harness

A quality gate for Flow's transitions, run on real songs, offline and faster than real time.

1. Run a set through the real app state and engine on a handed clock (`crates/port/engine/src/offline.rs`):

   ```sh
   DJSUGAR_MODELS=~/models FLOW_SET=list.txt FLOW_SET_OUT=out \
     cargo test --release -p djsugar flow_set -- --ignored --nocapture --test-threads 1
   ```

   `list.txt` holds one song path per line. The run writes `master.wav`, `decks.wav` (each deck's own output),
   `timeline.jsonl`, `songs.jsonl` (grid, key, sections) and `plans.jsonl` (each plan and its start and end).

2. Score it:

   ```sh
   python3 -I scripts/flow-eval/score.py out <vocal stems dir|-> <flow_judge.onnx|-> out/scorecard.md out/snips
   ```

   Vocal stems are demucs `vocals` stems named after each song. Each transition is checked for beat error in the
   overlap, drift, a hard cut landing B on A's grid beat, how much of A played, loudness holes and bumps, clipping,
   vocal clash and the learnt judge's score. It writes `scorecard.md`, `scorecard.json` and a 30 s MP3 per
   transition.

Scorecards live in `docs/flow-eval/`; the MP3s are on the `flow-eval` GitHub release, not in the repo.
