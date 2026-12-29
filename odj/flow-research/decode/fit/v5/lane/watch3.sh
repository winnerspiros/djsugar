#!/bin/bash
# v5 decode watchdog (run ONE; named watch3.sh so final.sh's `watc[h]3.sh` wait sees it). Slots 1-6 us-central1-b,
# 7-12 europe-west4-a; spot t2a-standard-1 from image v5dec-img, 2 v5_fit.py workers each (startup script).
# Recreate on loss or a YouTube bot flag (>=2 workers BUSY, the canary confirmed it); delete ALLDONE VMs; reap
# stray v5dec VMs (not the image builder); exit when every slot has ended.
G=~/google-cloud-sdk/bin/gcloud; B=gs://djsugar-flow-recreate/fit/v5; TP=~/.local/share/hermes-tools/odj/v5lane; SLOTS=$(seq 1 ${NSLOT:-12})
zone() { [ $1 -le 6 ] && echo us-central1-b || echo europe-west4-a; }
log() { echo "$(date -u +%H:%M) $*"; }
gone() { for i in 1 2 3 4 5; do $G compute instances delete $1 --zone=$2 -q >/dev/null 2>&1
  $G compute instances describe $1 --zone=$2 >/dev/null 2>&1 || return 0; sleep 20; done; }
unclaim() { for c in $($G storage ls $B/fitclaim/ 2>/dev/null); do
  $G storage cat $c 2>/dev/null | grep -q "^$1 " && $G storage rm -q $c >/dev/null 2>&1; done; }
reap() { cur=$(cat $TP/slots/slot* | awk '{print $1}')
  $G compute instances list --filter='name~^v5dec-' --format='value(name,zone.basename())' 2>/dev/null | while read v z; do
    [ $v = v5dec-build ] && continue
    echo "$cur" | grep -qx $v || { log reap $v; gone $v $z; unclaim $v; }; done; }
mk() { local s=$1 Z=$(zone $1) V=v5dec-$(date +%H%M%S)-$1
  $G compute instances create $V --zone=$Z --machine-type=t2a-standard-1 --provisioning-model=SPOT \
    --instance-termination-action=DELETE --image=v5dec-img --boot-disk-size=20GB --scopes=cloud-platform \
    --metadata-from-file=startup-script=$TP/v5boot.sh -q >/dev/null 2>&1 || { echo "new 0" > $TP/slots/slot$s; return; }
  log created $V; echo "$V $(date +%s)" > $TP/slots/slot$s; }
mkdir -p $TP/slots
for s in $SLOTS; do [ -f $TP/slots/slot$s ] || echo "new 0" > $TP/slots/slot$s; done
while true; do
  live=0
  for s in $SLOTS; do
    Z=$(zone $s); read V born < $TP/slots/slot$s; [ "$V" = end ] && continue; live=1
    [ "$V" = new ] && { mk $s; continue; }
    st=$($G compute instances describe $V --zone=$Z --format='value(status)' 2>/dev/null)
    if [ "$st" != RUNNING ]; then log "$V '$st' -> recreate"; gone $V $Z; unclaim $V; mk $s; continue; fi
    [ $(( $(date +%s) - born )) -lt 420 ] && continue
    r=$($G compute ssh $V --zone=$Z -q --command='sudo bash -c "echo \$(grep -l BUSY /root/fit/w*.log 2>/dev/null | wc -l) \$(grep -l ALLDONE /root/fit/w*.log 2>/dev/null | wc -l) \$(pgrep -fc v5_fi[t])"' 2>/dev/null | tail -1)
    [ -z "$r" ] && continue  # ssh failed this pass: no verdict
    set -- $r; b=${1:-0}; a=${2:-0}; w=${3:-1}
    if [ "$w" = 0 ] && [ "$a" -gt 0 ]; then log "$V ALLDONE -> delete"; gone $V $Z; echo end > $TP/slots/slot$s
    elif [ "$b" -ge 2 ]; then log "$V bot-flagged ($b BUSY) -> recreate"; gone $V $Z; unclaim $V; mk $s
    elif [ "$w" -lt 2 ] && [ "$a" = 0 ]; then log "$V $w workers, no ALLDONE (killed) -> restart"
      $G compute scp $TP/vmrestart.sh $V:/tmp/vmrestart.sh --zone=$Z -q >/dev/null 2>&1
      $G compute ssh $V --zone=$Z -q --command='sudo bash /tmp/vmrestart.sh > /tmp/vmr.log 2>&1 < /dev/null; tail -1 /tmp/vmr.log' < /dev/null 2>/dev/null | tail -1; fi
  done
  reap
  [ $live = 0 ] && { log all slots ended; exit 0; }
  sleep 60
done
