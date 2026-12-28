#!/bin/bash
# dfit VM bootstrap (GCP t2a arm64 spot, Ubuntu 24.04): python env, UnmixDB, the fit scripts, and flow_sim built
# from the rust branch (the older judge/flow_sim has no `score` mode). Results go to gs://.../fit/ as they land.
# usage: bash vm_setup.sh   (with ~/fit/*.py and /tmp/src.tgz already copied)
B=gs://djsugar-flow-recreate
export DEBIAN_FRONTEND=noninteractive
sudo -E apt-get update -qq && sudo -E apt-get install -y -qq ffmpeg python3-venv unzip build-essential pkg-config cmake clang \
  libasound2-dev libudev-dev libdbus-1-dev libpulse-dev libxkbcommon-dev libfontconfig1-dev libvulkan-dev libx11-dev \
  libssl-dev libjack-jackd2-dev libwayland-dev libopus-dev > /tmp/apt.log 2>&1
[ -x ~/v/bin/python ] || (python3 -m venv ~/v && ~/v/bin/pip -q install numpy scipy soundfile librosa yt-dlp lightgbm scikit-learn > /tmp/pip.log 2>&1)
if [ ! -x ~/flow_sim ]; then
  if ! gcloud storage cp $B/fit/flow_sim ~/flow_sim 2>/dev/null; then
    [ -d ~/.cargo ] || curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal > /tmp/rustup.log 2>&1
    . ~/.cargo/env; mkdir -p ~/src && tar xzf /tmp/src.tgz -C ~/src && cd ~/src
    cargo build --release --locked -p djsugar-engine --example flow_sim > /tmp/build.log 2>&1
    cp target/release/examples/flow_sim ~/flow_sim && gcloud storage cp ~/flow_sim $B/fit/flow_sim
  fi
  chmod +x ~/flow_sim
fi &
mkdir -p ~/u && cd ~/u
for s in 222 275 044 123 230 281; do
  [ -d d/mixotic-set$s-excerpts ] && continue
  gcloud storage cp $B/gold/unmixdb/mixotic-set$s-excerpts.zip . -q && unzip -q -o mixotic-set$s-excerpts.zip -x '__MACOSX/*' -d d && rm mixotic-set$s-excerpts.zip
done
mkdir -p ~/songs_tune ~/songs_test
cp ~/u/d/mixotic-set2[27]*/refsongs/*.excerpt40.* ~/songs_tune/
for s in 044 123 230 281; do cp ~/u/d/mixotic-set$s-excerpts/refsongs/*.excerpt40.* ~/songs_test/; done
wait
echo SETUPDONE
