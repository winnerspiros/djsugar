#!/bin/bash
# On the VM: the original 30 s next to the rebuild with and without decoded actions, plus flow_sim compare.
set -e
cd ~/act; B=~/act/r/target/release/examples/flow_sim; C0=${1:-410}
mkdir -p clip; python3 - <<P
import json; c=json.load(open('cfg_real.json')); c['clip']=[$C0, $C0+30]; json.dump(c, open('cfg_clip.json','w'))
P
v/bin/python -W ignore act.py rebuild cfg_clip.json actions_real.json clip
ffmpeg -v quiet -y -ss $C0 -t 30 -i dec/flac/win/mix.flac -ar 44100 -ac 2 clip/original.wav
for s in vocals drums bass other; do mkdir -p clip/real; ffmpeg -v quiet -y -ss $C0 -t 30 -i dec/flac/win/$s.flac -ar 44100 -ac 2 clip/real/$s.wav; done
cp clip/original.wav clip/real/mix.wav
for n in layers_only with_actions; do
  $B score --score clip/$n.json --out clip/$n.wav --stems clip/${n}_stems 2>&1 | tail -1
  $B compare --real clip/real --rebuilt clip/${n}_stems --json clip/compare_$n.json 2>&1 | tail -3
  ffmpeg -v quiet -y -i clip/$n.wav -c:a libopus -b:a 96k clip/$n.opus
done
ffmpeg -v quiet -y -i clip/original.wav -c:a libopus -b:a 96k clip/original.opus
