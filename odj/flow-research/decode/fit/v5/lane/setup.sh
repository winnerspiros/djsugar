#!/bin/bash
# image build: python env, ffmpeg, deno (yt-dlp's JS runtime), ytfetch; cookies are placed separately
set -e
export DEBIAN_FRONTEND=noninteractive HOME=/root
apt-get update -qq && apt-get install -y -qq ffmpeg python3-venv unzip >/dev/null
curl -fsSL -o /tmp/deno.zip https://github.com/denoland/deno/releases/latest/download/deno-aarch64-unknown-linux-gnu.zip && unzip -o -q /tmp/deno.zip -d /usr/local/bin
python3 -m venv /root/v && /root/v/bin/pip install -q numpy scipy soundfile librosa 'yt-dlp[default]' scikit-learn
gcloud storage cp -q gs://djsugar-flow-recreate/fit/v4/ytfetch_arm64 /usr/local/bin/ytfetch && chmod +x /usr/local/bin/ytfetch
mkdir -p /root/.config/yt-dlp
echo "--cookies /root/.yt-cookies.txt" > /root/.config/yt-dlp/config
apt-get clean
echo SETUP_OK
