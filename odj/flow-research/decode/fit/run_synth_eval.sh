#!/bin/bash
# re-fit and score a synthetic set: run_synth_eval.sh SYNTHDIR [params.json]
cd ~/fit; rm -f $1/s*/fit.json
~/v/bin/python -I synth_fit.py $1 > /dev/null 2>/tmp/sfit.err || tail -5 /tmp/sfit.err
~/v/bin/python synth_eval.py $1 $2 | python3 -c "import json,sys; r=json.load(sys.stdin); print(r['renders']); [print(k,v) for k,v in r['lanes'].items()]; print(r['mae'])"
