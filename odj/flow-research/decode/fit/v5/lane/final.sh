#!/bin/bash
# run once the decode watchdog exits: delete every v5dec VM and the v5dec-img image, clear claims, status,
# then the eval on engfix-2 (~/v5ev) and the results back to this host (engfix-2 cannot write the bucket)
G=~/google-cloud-sdk/bin/gcloud; TP=~/.local/share/hermes-tools/odj/v5lane
while pgrep -f 'watc[h]3.sh' >/dev/null; do sleep 30; done
for l in $($G compute instances list --filter='name~^v5dec-' --format='value(name,zone.basename())' | tr '\t' ,); do
  $G compute instances delete ${l%,*} --zone=${l#*,} -q; done
$G compute images delete v5dec-img -q
$G storage rm -q "gs://djsugar-flow-recreate/fit/v5/fitclaim/**" 2>/dev/null
bash $TP/st.sh
bash $TP/ev.sh final
echo FINAL_DONE
