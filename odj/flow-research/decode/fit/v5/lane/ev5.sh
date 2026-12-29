#!/bin/bash
# v5 eval on engfix-2 (shared box: own dir ~/v5ev, 4 threads): v4 + v5 fits -> labels -> DJ-held-out C/technique
# eval with per-genre rows and v4 C on the same folds. engfix-2 cannot write the bucket: results stay in ~/v5ev.
T=${1:-final}; B=gs://djsugar-flow-recreate; D=~/v5ev; mkdir -p $D && cd $D || exit 1
export OMP_NUM_THREADS=4 OPENBLAS_NUM_THREADS=4
PY=~/v4ev/v/bin/python
mkdir -p fit/v5 pfit lanes_v3 ship v4c out_$T
gcloud storage cp -q "$B/fit/v4/code/*" fit/ 2>/dev/null; cp ~/v5code/*.py fit/; cp ~/v5code/v5/*.py fit/v5/
gcloud storage rsync -q $B/events/fit pfit --exclude='.*\.FAILED$' 2>/dev/null
gcloud storage rsync -q $B/fit/v5/fit pfit --exclude='.*\.FAILED$' 2>/dev/null
gcloud storage cp -q "$B/fit/v3/lanes_v3/*" lanes_v3/; cp fit/old_flow_technique.trees ship/flow_technique.trees
gcloud storage cp -q "$B/models/c_v4_final/out_final/c_pilot.pkl" v4c/ 2>/dev/null || gcloud storage cp -q -r "$B/models/c_v4_final/*" v4c/
V4C=$(find v4c -name c_pilot.pkl | head -1)
echo FITS $(ls pfit/*.json | wc -l) V5 $(ls pfit/yt_*.json | wc -l) V4C $V4C
mkdir -p v5only; rm -f v5only/*; cp pfit/yt_*.json v5only/
$PY -I fit/v5/v5_events.py $D/v5only $D/ev5.jsonl.gz
cat fit/events_v4.jsonl.gz ev5.jsonl.gz > events_v45.jsonl.gz
cd fit
$PY -I pilot_labels.py $D/pfit $D/lanes_v3 $D/events_v45.jsonl.gz $D/plab_$T.jsonl > $D/plab_$T.log 2>&1 || { echo LABEL_FAIL; tail $D/plab_$T.log; exit 1; }
echo LABELS $(wc -l < $D/plab_$T.jsonl) V5 $(grep -c '"mix": "yt_' $D/plab_$T.jsonl)
V4C=$D/$V4C $PY -I c_eval.py $D/plab_$T.jsonl $D/events_v45.jsonl.gz $D/ship $D/out_$T > $D/ceval_$T.log 2>&1 || { echo CEVAL_FAIL; tail $D/ceval_$T.log; exit 1; }
echo EVAL_DONE $T
