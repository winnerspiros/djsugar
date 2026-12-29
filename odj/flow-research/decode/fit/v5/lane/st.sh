#!/bin/bash
# v5 decode status: done / failed among jobs_v5
~/google-cloud-sdk/bin/gcloud storage ls gs://djsugar-flow-recreate/fit/v5/fit/ > ~/.local/share/hermes-tools/odj/v5lane/ls.txt 2>/dev/null
python3 -I - <<'P'
import json, os
d = os.path.expanduser('~/.local/share/hermes-tools/odj/v5lane')
ids = {json.loads(l)['mix_id'] for l in open(d + '/jobs_v5.jsonl')}
n = [u.rsplit('/', 1)[1] for u in open(d + '/ls.txt').read().split()]
ok = {x[:-5] for x in n if x.endswith('.json')} & ids; bad = {x[:-7] for x in n if x.endswith('.FAILED')} & ids
print('done', len(ok), 'failed', len(bad), 'of', len(ids))
P
