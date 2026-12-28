#!/bin/bash
# the whole held-out evaluation on the dfit VM (after vm_setup.sh and the renders): placement, fits, UnmixDB
cd ~/fit; export OMP_NUM_THREADS=1
U() { G=$1; OUT=$2; R=~/fit/r_$G$3; rm -rf $R; mkdir -p $R
  if [ $G = tune ]; then L=$(ls ~/u/d/mixotic-set2[27]*/mixes/*.mp3); else L=$(ls ~/u/d/*/mixes/*.mp3 | grep -v 'set2[27]'); fi
  echo "$L" | xargs -P 16 -I{} sh -c "~/v/bin/python -I unmix_fit.py $R/\$(basename {} .mp3).jsonl {} > /dev/null 2>>/tmp/unmix_$G.err"
  cat $R/*.jsonl > $OUT; }
~/v/bin/python -I place_eval.py ~/sp_test ~/pe_test.jsonl 16 > /dev/null 2>/tmp/pe.err; echo PE_TEST $(date)
~/v/bin/python -I place_eval.py ~/sp_tune ~/pe_tune.jsonl 16 > /dev/null 2>/tmp/pe2.err; echo PE_TUNE $(date)
for d in syn_tune syn_test; do rm -f ~/$d/s*/fit.json; ~/v/bin/python -I synth_fit.py ~/$d 16 > /dev/null 2>/tmp/sf_$d.err; echo FIT $d $(date); done
PLACE=eval U test ~/unmix_test.jsonl; echo UNMIX_TEST $(date)
PLACE=eval U tune ~/unmix_tune.jsonl; echo UNMIX_TUNE $(date)
NP=16 ~/v/bin/python -I synth.py ~/flow_sim ~/songs_tune ~/syn_tune2 400 20000 > /tmp/syn_tune2.log 2>&1
~/v/bin/python -I synth_fit.py ~/syn_tune2 16 > /dev/null 2>/tmp/sf_t2.err; echo FIT syn_tune2 $(date)
PLACE=dtw U test ~/unmix_test_dtw.jsonl _dtw; echo UNMIX_TEST_DTW $(date)
PLACE=dtw U tune ~/unmix_tune_dtw.jsonl _dtw; echo UNMIX_TUNE_DTW $(date)
for f in pe_test.jsonl pe_tune.jsonl unmix_test.jsonl unmix_tune.jsonl unmix_test_dtw.jsonl unmix_tune_dtw.jsonl; do gcloud storage cp -q ~/$f gs://djsugar-flow-recreate/fit/v2/$f; done
echo ALLDONE $(date)
