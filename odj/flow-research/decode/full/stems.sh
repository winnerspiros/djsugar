#!/bin/bash
# htdemucs per 560 s chunk, one at a time (-j 4 over a whole list was OOM-killed on 8 GB), then wholeset.py.
# usage (root, on the boot.sh VM): stems.sh SET
export PATH=/root/.deno/bin:$PATH
SET=$1; B=gs://djsugar-flow-recreate; cd /root/w
for c in chunks/c*.wav; do
  n=$(basename $c .wav); [ -f sep/htdemucs/$n/other.wav ] && continue
  OMP_NUM_THREADS=$(nproc) ../v/bin/python -m demucs -n htdemucs -d cpu -j 1 --shifts 1 --overlap 0.1 --segment 7 -o sep $c >> demucs.log 2>&1
  echo "$n $(date)" >> stage.log
done
gcloud storage cp "$B/work/$SET/code/*.py" /root/w/
until gcloud storage ls $B/work/$SET/shz.jsonl >/dev/null 2>&1; do sleep 60; done
HOME=/root ../v/bin/python wholeset.py $SET > wholeset.log 2>&1
gcloud storage cp wholeset.log stage.log $B/work/$SET/
