#!/bin/bash
# startup script for evdec spot VMs: install, run ev_worker.py, self-delete when the job list is done
exec >> /var/log/evdec.log 2>&1
export HOME=/root; cd /root
if [ ! -x ~/v/bin/demucs ]; then
  apt-get update -qq && apt-get install -y -qq ffmpeg python3-venv >/dev/null
  python3 -m venv ~/v && ~/v/bin/pip install -q -U pip
  ~/v/bin/pip install -q torch torchaudio --index-url https://download.pytorch.org/whl/cpu
  ~/v/bin/pip install -q demucs librosa soundfile scipy numpy yt-dlp
fi
export PATH=~/v/bin:$PATH
mkdir -p ~/w; gcloud storage cp gs://djsugar-flow-recreate/events/code/ev_worker.py ~/w/
H=$(hostname)
REV=$(curl -s -H 'Metadata-Flavor: Google' http://metadata.google.internal/computeMetadata/v1/instance/attributes/rev)
JOBS=$(curl -s -H 'Metadata-Flavor: Google' http://metadata.google.internal/computeMetadata/v1/instance/attributes/jobs)
export REV JOBS
( while true; do sleep 120; gcloud storage cp /root/worker.log gs://djsugar-flow-recreate/events/logs/$H.log >/dev/null 2>&1; done ) &
~/v/bin/python -u ~/w/ev_worker.py > /root/worker.log 2>&1
gcloud storage cp /root/worker.log gs://djsugar-flow-recreate/events/logs/$H.log
if grep -q ALLDONE /root/worker.log; then
  Z=$(curl -s -H 'Metadata-Flavor: Google' http://metadata.google.internal/computeMetadata/v1/instance/zone | awk -F/ '{print $NF}')
  gcloud compute instances delete $H --zone=$Z --quiet
fi
