#!/bin/bash
# placement parameter sweep on a tuning set: place_sweep.sh SYNTHDIR
cd ~/fit
for J in 1.5 3 5; do for DR in 0.01 0.03; do for PW in 0.3 1.0; do
  PE_NODEC=1 DP_JUMP=$J DP_DRIFT=$DR DP_PW=$PW OMP_NUM_THREADS=1 ~/v/bin/python -I place_eval.py $1 /tmp/ps.jsonl 15 > /dev/null 2>&1
  echo "J=$J DR=$DR PW=$PW $(~/v/bin/python place_agg.py /tmp/ps.jsonl | grep '^all')"
done; done; done
