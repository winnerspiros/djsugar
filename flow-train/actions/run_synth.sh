#!/bin/bash
# On the VM: synthetic mixes with known actions rendered by flow_sim (DJ Sugar's engine), decoded, scored (in parallel).
# usage: [JOBS=3] [REDECODE=1 (keep the rendered mixes)] run_synth.sh STEMDIR SEED...
set -e
cd ~/act; B=~/act/r/target/release/examples/flow_sim; D=$1; shift
SAMP="r/res/samples r/res/samples/djsugar"
for seed in "$@"; do (
  o=synth_$seed
  [ -n "$REDECODE" ] || { rm -rf $o; nice v/bin/python -W ignore act.py synth $B $D $o $seed $SAMP > /dev/null; }
  sed "s#synth/#$o/#g; s#work_synth#work_$o#" cfg_synth.json > $o/cfg.json
  nice v/bin/python -W ignore act.py decode $o/cfg.json $o/actions.json > $o/stats.json
  v/bin/python act.py eval $o/gt.json $o/actions.json > $o/eval.json ) &
  while [ "$(jobs -rp | wc -l)" -ge "${JOBS:-3}" ]; do wait -n; done
done; wait
