# Bulk set decoder (Mixcloud bulk ingest)

Spot VMs (launch.sh, boot.sh) run worker.py: claim a set in gs://djsugar-flow-recreate/scores/<set>/claim,
htdemucs (CPU, shifts 1, overlap 0.1) on the originals and on transition windows (+-60 s around each tracklist
change), decode.py per window with the tracklist times as priors (no Shazam), assemble.py merges into
score.json (djsugar.setscore.v0, see TrR1cND/README.md), moves.py extracts transitions and in-song moves.
Weak matches (match < 0.6, instrumental / sped up / acapella / cover unless the tracklist title says so) and
duplicate audio are dropped. aggregate.py builds flow-train/data/recreate/bulk_moves.json.
Coverage is energy explained inside the decoded windows only; song bodies between windows are not decoded,
so overlaps flagged undecoded_between are not measured.
