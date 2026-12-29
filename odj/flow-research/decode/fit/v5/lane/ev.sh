#!/bin/bash
# push the eval code to engfix-2, run ev5.sh there, fetch the results here, upload them to the bucket
G=~/google-cloud-sdk/bin/gcloud; TP=~/.local/share/hermes-tools/odj/v5lane; T=${1:-final}
R=~/djsugar-wt/flowv5/odj/flow-research/decode/fit; Z="--zone=us-central1-b"
$G compute ssh engfix-2 $Z -q --command='mkdir -p ~/v5code/v5 ~/v5ev' >/dev/null 2>&1
$G compute scp $R/c_eval.py $R/pilot_labels.py engfix-2:v5code/ $Z -q >/dev/null 2>&1
$G compute scp $R/v5/v5_events.py engfix-2:v5code/v5/ $Z -q >/dev/null 2>&1
$G compute scp $TP/ev5.sh engfix-2:v5ev/ev5.sh $Z -q >/dev/null 2>&1
$G compute ssh engfix-2 $Z -q --command="cd ~/v5ev && bash ev5.sh $T > $T.out 2>&1; tail -4 $T.out"
mkdir -p $TP/res_$T && cd $TP/res_$T
$G compute scp --recurse "engfix-2:v5ev/out_$T" "engfix-2:v5ev/ceval_$T.log" "engfix-2:v5ev/plab_$T.jsonl" "engfix-2:v5ev/ev5.jsonl.gz" "engfix-2:v5ev/$T.out" . $Z -q >/dev/null 2>&1
ls -la
$G storage cp -q -r . gs://djsugar-flow-recreate/fit/v5/eval_$T/
