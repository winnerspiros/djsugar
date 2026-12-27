#!/bin/bash
# startup script for the UnmixDB eval VM: decode every mix of every set, push jsonl to GCS, power off.
# create: gcloud compute instances create umx --zone us-central1-a --machine-type c2d-highcpu-8 \
#   --provisioning-model SPOT --image-family debian-12 --image-project debian-cloud --boot-disk-size 30GB \
#   --scopes storage-rw --metadata-from-file startup-script=vm.sh
B=gs://djsugar-flow-recreate
apt-get update -qq && apt-get install -y -qq python3-numpy python3-scipy ffmpeg unzip >/dev/null
mkdir -p /w && cd /w
gcloud storage cp $B/gold/unmixdb/code/unmix_eval.py .
for z in $(gcloud storage ls $B/gold/unmixdb/*.zip); do
  gcloud storage cp $z . && unzip -q -DD -o $(basename $z) -x '__MACOSX/*' -d d && rm $(basename $z)
done
ls d/*/mixes/*.mp3 | xargs -P $(nproc) -I{} sh -c 'OUT=/w/r_$(basename {} .mp3).jsonl python3 -I unmix_eval.py {} 2>>/w/err.log'
cat r_*.jsonl > results.jsonl
gcloud storage cp results.jsonl err.log $B/gold/unmixdb/eval/

