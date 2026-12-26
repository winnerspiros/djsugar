#!/bin/bash
# act VM: rust + flow_sim, python venv (+ htdemucs for missing song stems), decoded TrR1cND audio
set -e
sudo apt-get update -q >/dev/null; sudo apt-get install -y -q build-essential pkg-config cmake clang python3-venv ffmpeg libasound2-dev >/dev/null
curl -sSf https://sh.rustup.rs | sh -s -- -y -q >/dev/null 2>&1
source ~/.cargo/env
mkdir -p ~/act/r; cd ~/act/r; tar xzf /tmp/act_src.tgz
(cargo build --release --locked -p djsugar-engine --example flow_sim > ~/act/build.log 2>&1; echo BUILD $? >> ~/act/build.log) &
cd ~/act; python3 -m venv v; v/bin/pip -q install numpy scipy soundfile librosa
v/bin/pip -q install torch torchaudio --index-url https://download.pytorch.org/whl/cpu; v/bin/pip -q install demucs
gcloud storage cp gs://djbench-9ba4c46399/recreate/TrR1cND/decode_audio_flac.tar . -q; mkdir -p dec; tar xf decode_audio_flac.tar -C dec; rm decode_audio_flac.tar
mkdir -p songs; gcloud storage cp "gs://djbench-9ba4c46399/recreate/TrR1cND/actv2_songs/*" songs/ -q
wait; echo SETUPDONE
