# aggregate.py: pull scores/*/moves.json from GCS into flow-train/data/recreate/bulk_moves.json (ASCII, compact)
import json, subprocess, os, glob
G = os.path.expanduser('~/google-cloud-sdk/bin/gcloud'); B = 'gs://djsugar-flow-recreate/scores'
L = os.path.expanduser('~/.hermes/cache/scratch/bdec/moves'); os.makedirs(L, exist_ok=True)
subprocess.run(f'{G} storage rsync -r -x ".*(claim|fails)$" {B} {L}', shell=True, capture_output=True)
sets = []
for sp in sorted(glob.glob(f'{L}/*/score.json')):
    subprocess.run(['/usr/bin/python3', os.path.join(os.path.dirname(os.path.abspath(__file__)), 'moves.py'), sp, os.path.dirname(sp)], check=True, capture_output=True)
    p = os.path.join(os.path.dirname(sp), 'moves.json')
    m = json.load(open(p)); m['score'] = f"{B}/{os.path.basename(os.path.dirname(p))}/score.json"; sets.append(m)
cov = [s['coverage'] for s in sets]
out = {'schema': 'djsugar.bulkmoves.v0', 'sets_decoded': len(sets), 'mean_coverage': round(sum(cov) / len(cov), 4) if cov else None,
       'coverage_note': 'energy explained within decoded transition windows (+-60 s around tracklist changes)',
       'n_transitions': sum(len(s['transitions']) for s in sets), 'n_songs': sum(len(s['in_song']) for s in sets), 'sets': sets}
dst = os.path.expanduser('~/.local/share/hermes-tools/odj/flow-train/data/recreate/bulk_moves.json')
open(dst, 'w').write(json.dumps(out, separators=(',', ':'), ensure_ascii=True))
print(len(sets), out['mean_coverage'], out['n_transitions'], os.path.getsize(dst))
