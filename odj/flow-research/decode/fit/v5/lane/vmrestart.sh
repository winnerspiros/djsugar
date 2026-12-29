#!/bin/bash
# on a v5dec VM (root): stop its workers, give back this host's claims, fetch the current v5_fit.py, start 2 workers
export HOME=/root PATH=/root/v/bin:$PATH OMP_NUM_THREADS=1 OPENBLAS_NUM_THREADS=1 PLACE=dtw JOBS=/root/jobs_v5.jsonl
B=gs://djsugar-flow-recreate/fit/v5; H=$(hostname)
pkill -f 'python -I -u v5/v5_fi[t]'; sleep 2
for c in $(gcloud storage ls $B/fitclaim/ 2>/dev/null); do gcloud storage cat $c 2>/dev/null | grep -q "^$H " && gcloud storage rm -q $c; done
gcloud storage cp $B/code/v5_fit.py /root/fit/v5/v5_fit.py >/dev/null 2>&1; echo -n "$(md5sum < /root/fit/v5/v5_fit.py | cut -c1-6) "
cd /root/fit; rm -rf /root/pw*
for i in 1 2; do
  REV=$((i % 2)) setsid nohup /root/v/bin/python -I -u v5/v5_fit.py > /root/fit/w$i.log 2>&1 < /dev/null &
  sleep 5
done
echo restarted $(pgrep -fc 'python -I -u v5/v5_fi[t]')
