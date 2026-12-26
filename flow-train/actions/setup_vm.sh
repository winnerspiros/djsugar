#!/bin/bash
# act VM: rust + flow_sim, python venv (+ htdemucs for missing song stems), the host streams the decoded TrR1cND tar
# and songs over ssh: run_vm_data.sh (the VM account can't read the bucket)
set -e
sudo apt-get update -q >/dev/null; sudo apt-get install -y -q build-essential pkg-config cmake clang python3-venv ffmpeg libasound2-dev \
  libdbus-1-dev libudev-dev libjack-jackd2-dev libpulse-dev >/dev/null
curl -sSf https://sh.rustup.rs | sh -s -- -y -q >/dev/null 2>&1
source ~/.cargo/env
mkdir -p ~/act/r; cd ~/act/r; tar xzf /tmp/act_src.tgz
(cargo build --release --locked -p djsugar-engine --example flow_sim > ~/act/build.log 2>&1; echo BUILD $? >> ~/act/build.log) &
cd ~/act; python3 -m venv v; v/bin/pip -q install numpy scipy soundfile librosa
v/bin/pip -q install torch torchaudio --index-url https://download.pytorch.org/whl/cpu; v/bin/pip -q install demucs
wait; echo SETUPDONE
