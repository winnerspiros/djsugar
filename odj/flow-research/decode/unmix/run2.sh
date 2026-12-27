#!/bin/bash
# rerun with the current unmix_eval.py over all mixes (skips mixes that already have a result), upload.
# The VM is deleted from outside once eval/results.jsonl lands.
cd /w; B=gs://djsugar-flow-recreate; mkdir -p r2
ls d/*/mixes/*.mp3 | xargs -P $(nproc) -I{} sh -c 'f=/w/r2/$(basename {} .mp3).jsonl; [ -s $f ] || OUT=$f python3 -I unmix_eval.py {} 2>>/w/err2.log'
cat r2/*.jsonl > results.jsonl; gcloud storage cp results.jsonl err2.log $B/gold/unmixdb/eval/
