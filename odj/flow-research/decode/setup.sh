set -x
sudo apt-get update -qq && sudo apt-get install -y -qq ffmpeg python3-venv unzip curl >/dev/null
curl -fsSL https://deno.land/install.sh | sh -s -- -y >/dev/null 2>&1
python3 -m venv ~/v && ~/v/bin/pip install -q -U pip
~/v/bin/pip install -q torch torchaudio --index-url https://download.pytorch.org/whl/cpu
~/v/bin/pip install -q demucs yt-dlp shazamio librosa soundfile scipy numpy "yt-dlp[default]"
mkdir -p ~/w && cd ~/w
PATH=$HOME/.deno/bin:$PATH ~/v/bin/yt-dlp -f bestaudio -x --audio-format wav -o mix.%(ext)s https://youtu.be/TrR1cND-gjQ
ls -la; echo SETUPDONE
