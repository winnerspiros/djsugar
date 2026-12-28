#!/bin/bash
# fit every UnmixDB mix of a set group and count lanes: run_unmix.sh tune|test OUT.jsonl [params.json]
cd ~/fit; G=$1; OUT=$2; R=~/fit/r_$G; rm -rf $R; mkdir -p $R
if [ $G = tune ]; then L=$(ls ~/u/d/mixotic-set2[27]*/mixes/*.mp3); else L=$(ls ~/u/d/*/mixes/*.mp3 | grep -v 'set2[27]'); fi
echo "$L" | xargs -P 16 -I{} sh -c "OMP_NUM_THREADS=1 ~/v/bin/python -I unmix_fit.py $R/\$(basename {} .mp3).jsonl {} > /dev/null 2>>/tmp/unmix_$G.err"
cat $R/*.jsonl > $OUT; ~/v/bin/python lane_eval.py $OUT $3
