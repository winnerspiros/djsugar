# Set arc from real DJ sets

Data: Raveform (https://huggingface.co/datasets/taejunkim/raveform, CC BY 4.0): 4,911 mixes with beat grids,
tracklists and mix-to-track alignments. Results feed the tables in `crates/app/src/flow/arc.rs`; see
`docs/flow.md`, "The night's arc".

- `tempo_arc.py <raveform_dir> <out.json>`: tempo per twentieth of each mix from its beat grid, relative to the
  mix's median. Result `tempo_arc.json` (4,910 mixes read, 4,245 without genre jumps over 25 BPM).
- `track_arc.py`: where widely played tracks (play count 4 or more across the dataset) sit in a set, and how
  long tracks play. Result `track_arc.json`.
- `energy_arc.py <audio_url> <id> <out.json>`: loudness, low share, onsets and brightness per 10 s of a whole
  mix, streamed through ffmpeg at 8 kHz. `run_energy.sh mixes_sampled.txt` ran it on a GCP t2a-standard-4 spot VM
  for 300 random mixes of 45 min to 4 h (216 fetched, 81 links dead or refused, 3 unfinished; 215 long enough to use).
- `fit.py <energy_dir> <out.json>`: the median energy shape over 20 bins, a held-out half check against a flat
  line and a straight ramp, peak positions, and how long a set stays at its top. Result `energy_fit.json`.
