#!/bin/bash
# v5 decode spot VM (image v5dec-img): the fit code + jobs from GCS, NW v5_fit.py workers (claims in GCS)
exec >> /var/log/v5.log 2>&1
export HOME=/root; cd /root; rm -rf /root/fit/w*.log /root/pw* /root/count /root/tails
B=gs://djsugar-flow-recreate
export PATH=/root/v/bin:$PATH OMP_NUM_THREADS=1 OPENBLAS_NUM_THREADS=1 PLACE=dtw JOBS=/root/jobs_v5.jsonl
mkdir -p ~/fit/v5 && gcloud storage cp -q "$B/fit/v4/code/*.py" "$B/fit/v4/code/*.json" ~/fit/ && gcloud storage cp -q "$B/fit/v5/code/v5_fit.py" ~/fit/v5/ \
  && gcloud storage cp -q $B/fit/v5/code/jobs_v5.jsonl ~/jobs_v5.jsonl
H=$(hostname); N=${NW:-2}
( while true; do sleep 60; tail -3 ~/fit/w*.log > ~/tails; gcloud storage cp -q ~/tails $B/fit/v5/logs/$H.tails; done ) &
cd ~/fit
for i in $(seq 1 $N); do
  REV=$((i % 2)) setsid nohup /root/v/bin/python -I -u v5/v5_fit.py > ~/fit/w$i.log 2>&1 < /dev/null &
  sleep 20
done
while pgrep -f 'v5_fi[t]' > /dev/null; do sleep 30; done
echo WORKERS_DONE; cat ~/fit/w*.log | gcloud storage cp - $B/fit/v5/logs/$H.workers
