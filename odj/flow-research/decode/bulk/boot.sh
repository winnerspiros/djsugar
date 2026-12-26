#!/bin/bash
# startup script for bulk decoder VMs
exec >> /var/log/bulkdec.log 2>&1
U=$(ls /home | head -1); [ -z "$U" ] && U=root
cat > /root/run.sh <<'R'
set -x
export HOME=/root; cd /root
if [ ! -x ~/v/bin/demucs ]; then
  apt-get update -qq && apt-get install -y -qq ffmpeg python3-venv >/dev/null
  python3 -m venv ~/v && ~/v/bin/pip install -q -U pip
  ~/v/bin/pip install -q torch torchaudio --index-url https://download.pytorch.org/whl/cpu
  ~/v/bin/pip install -q demucs librosa soundfile scipy numpy
fi
mkdir -p ~/w; gcloud storage cp gs://djsugar-flow-recreate/code/bulkdec/worker.py ~/w/
H=$(hostname)
( while true; do sleep 120; gcloud storage cp /root/worker.log gs://djsugar-flow-recreate/work/logs/$H.log >/dev/null 2>&1; done ) &
~/v/bin/python -u ~/w/worker.py > /root/worker.log 2>&1
gcloud storage cp /root/worker.log gs://djsugar-flow-recreate/work/logs/$H.log
if grep -q ALLDONE /root/worker.log; then
  Z=$(curl -s -H 'Metadata-Flavor: Google' http://metadata.google.internal/computeMetadata/v1/instance/zone | awk -F/ '{print $NF}')
  gcloud compute instances delete $H --zone=$Z --quiet
fi
R
bash /root/run.sh
