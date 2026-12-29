#!/bin/bash
# upload the current v5_fit.py and restart the workers on every live slot VM (claims given back)
G=~/google-cloud-sdk/bin/gcloud; TP=~/.local/share/hermes-tools/odj/v5lane
: $G storage cp -q ~/djsugar-wt/flowv5/odj/flow-research/decode/fit/v5/v5_fit.py gs://djsugar-flow-recreate/fit/v5/code/
cd $TP/slots
for f in slot*; do read V b < $f; s=${f#slot}; [ "$V" = end ] || [ "$V" = new ] && continue
  Z=$([ $s -le 6 ] && echo us-central1-b || echo europe-west4-a)
  ( $G compute scp $TP/vmrestart.sh $V:/tmp/vmrestart.sh --zone=$Z -q >/dev/null 2>&1
    echo "$V $(timeout 150 $G compute ssh $V --zone=$Z -q --command='sudo bash /tmp/vmrestart.sh > /tmp/vmr.log 2>&1 < /dev/null; tail -1 /tmp/vmr.log' < /dev/null 2>/dev/null | tail -1)" ) &
done; wait
