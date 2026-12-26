#!/bin/bash
# usage: run_energy.sh <list of "id url" lines>; runs 4 at a time, skips done ones.
cd ~/data
one() {
  id=$1; url=$2
  [ -f energy/$id.json ] && return
  u=$(timeout 120 yt-dlp -g -f bestaudio "$url" 2>/dev/null | tail -1)
  [ -z "$u" ] && { echo "$id FAILURL" >> energy/fail.txt; return; }
  timeout 1500 ~/.venvs/qaihub/bin/python -I raveform-scripts/energy_arc.py "$u" $id energy/$id.json || echo "$id FAIL" >> energy/fail.txt
}
export -f one
xargs -P 4 -L 1 bash -c 'one "$0" "$1"' < "$1"
