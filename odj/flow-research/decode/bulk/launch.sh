#!/bin/bash
# launch.sh: keep up to MAX bulkdec spot VMs alive; retry every 150 s while quota is full.
G=~/google-cloud-sdk/bin/gcloud; MAX=${MAX:-6}; B=gs://djsugar-flow-recreate
cd ~/.hermes/cache/scratch/bdec
while true; do
  n=$($G storage ls "$B/scores/*/score.json" 2>/dev/null | wc -l); f=$($G storage ls "$B/scores/*/FAILED" 2>/dev/null | wc -l)
  [ $((n+f)) -ge 48 ] && { echo "$(date) all sets done"; break; }
  cur=$($G compute instances list --filter='name~^bulkdec' --format='value(name)' 2>/dev/null | wc -l)
  if [ "$cur" -lt "$MAX" ]; then
    for spec in "e2-standard-4 us-central1-a" "e2-standard-4 us-central1-c" "c2d-highcpu-4 us-central1-f" "e2-standard-4 us-east1-b" "t2a-standard-4 us-central1-a" "e2-standard-2 us-central1-b" "e2-standard-2 us-west1-a"; do
      set -- $spec; img="debian-12"; fam=debian-12; [ "$1" = t2a-standard-4 ] && fam=debian-12-arm64
      name=bulkdec-$(date +%s | tail -c 6)
      if $G compute instances create $name --zone=$2 --machine-type=$1 --provisioning-model=SPOT --instance-termination-action=DELETE \
          --image-family=$fam --image-project=debian-cloud --boot-disk-size=30GB --scopes=cloud-platform \
          --metadata-from-file=startup-script=boot.sh --quiet >/dev/null 2>launch.err; then
        echo "$(date) created $name $1 $2"; break
      fi
    done
  fi
  sleep 150
done
