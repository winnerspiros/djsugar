#!/bin/bash
# Whole-set decode VM, stage 1: deps + htdemucs of the whole mix (560 s chunks), stems to GCS.
# Stage 2 (run.sh) needs cands.json (Shazam on the local host: GCP IPs are throttled) and originals.
# metadata: set=<id> (mix at gs://djsugar-flow-recreate/work/<set>/nmix.webm)
B=gs://djsugar-flow-recreate
SET=$(curl -s -H Metadata-Flavor:Google http://metadata/computeMetadata/v1/instance/attributes/set)
export HOME=/root; cd /root
apt-get update -qq && apt-get install -y -qq ffmpeg python3-venv unzip curl >/dev/null
curl -fsSL https://deno.land/install.sh | sh -s -- -y >/dev/null 2>&1
python3 -m venv v && v/bin/pip install -q -U pip
v/bin/pip install -q torch torchaudio --index-url https://download.pytorch.org/whl/cpu
v/bin/pip install -q demucs yt-dlp librosa soundfile scipy numpy
curl -sL -o /usr/local/bin/yt https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux && chmod +x /usr/local/bin/yt
mkdir -p w/chunks && cd w
gcloud storage cp $B/work/$SET/nmix.webm . && ffmpeg -v quiet -y -i nmix.webm -ac 2 -ar 44100 mix.wav
D=$(ffprobe -v quiet -show_entries format=duration -of csv=p=0 mix.wav | cut -d. -f1)
for i in $(seq 0 $((D / 560))); do ffmpeg -v quiet -y -ss $((i * 560)) -t 560 -i mix.wav chunks/c$i.wav; done
echo STEMSTART $(date) > stage.log
../v/bin/python -m demucs -n htdemucs --shifts 1 --overlap 0.1 -j $(nproc) -o sep chunks/c*.wav >> demucs.log 2>&1
echo STEMDONE $(date) >> stage.log
tar cf stems.tar sep && gcloud storage cp stems.tar stage.log $B/work/$SET/
