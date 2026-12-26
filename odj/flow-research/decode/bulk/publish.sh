#!/bin/bash
# publish.sh: aggregate scores -> bulk_moves.json, copy code, typos + hygiene, push to rust.
set -u
S=~/.hermes/cache/scratch/bdec; R=~/djsugar-wt/bulkdec
/usr/bin/python3 $S/aggregate.py || exit 1
cd $R && git fetch -q origin rust && git checkout -q --detach origin/rust 2>/dev/null || git rebase -q origin/rust
mkdir -p flow-train/data/recreate odj/flow-research/decode/bulk
cp ~/.local/share/hermes-tools/odj/flow-train/data/recreate/bulk_moves.json flow-train/data/recreate/
cp $S/{worker.py,assemble.py,moves.py,aggregate.py,launch.sh,boot.sh,publish.sh} $S/decode.py odj/flow-research/decode/bulk/
cat > odj/flow-research/decode/bulk/README.md <<'E'
# Bulk set decoder (Mixcloud bulk ingest)

Spot VMs (launch.sh, boot.sh) run worker.py: claim a set in gs://djsugar-flow-recreate/scores/<set>/claim,
htdemucs (CPU, shifts 1, overlap 0.1) on the originals and on transition windows (+-60 s around each tracklist
change), decode.py per window with the tracklist times as priors (no Shazam), assemble.py merges into
score.json (djsugar.setscore.v0, see TrR1cND/README.md), moves.py extracts transitions and in-song moves.
Weak matches (match < 0.6, instrumental / sped up / acapella / cover unless the tracklist title says so) and
duplicate audio are dropped. aggregate.py builds flow-train/data/recreate/bulk_moves.json.
Coverage is energy explained inside the decoded windows only; song bodies between windows are not decoded,
so overlaps flagged undecoded_between are not measured.
E
git add flow-train/data/recreate/bulk_moves.json odj/flow-research/decode/bulk
typos >/tmp/typos.out 2>&1 || { echo TYPOS; head /tmp/typos.out; exit 1; }
bash scripts/hygiene.sh >/tmp/hyg.out 2>&1 || { echo "HYGIENE (pre-existing)"; grep -E "bulk_moves|decode/bulk" /tmp/hyg.out && exit 1; }
n=$(/usr/bin/python3 -c "import json;print(json.load(open('flow-train/data/recreate/bulk_moves.json'))['sets_decoded'])")
git -c user.name=winnerspiros -c user.email=winnerspiros@users.noreply.github.com commit -q -m "Bulk decoder: $n Mixcloud sets decoded into set scores, transitions and in-song moves in bulk_moves.json" || exit 0
for i in 1 2 3; do git pull -q --rebase origin rust && git push -q origin HEAD:rust && { echo PUSHED $n; break; }; sleep 5; done
