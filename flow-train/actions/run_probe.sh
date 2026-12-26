#!/bin/bash
# On the VM: isolated single-action probes (ACT_ONLY=TYPE synth), decoded and scored, in parallel.
# usage: run_probe.sh STEMDIR SEED TYPE...   -> probe_TYPE_SEED/eval.json
cd ~/act; B=~/act/r/target/release/examples/flow_sim; D=$1; S=$2; shift 2
SAMP="r/res/samples r/res/samples/djsugar"
for ty in "$@"; do (
  o=probe_${ty}_$S; rm -rf $o
  ACT_ONLY=$ty nice v/bin/python -W ignore act.py synth $B $D $o $S $SAMP > /dev/null
  sed "s#synth/#$o/#g; s#work_synth#work_$o#" cfg_synth.json > $o/cfg.json
  nice v/bin/python -W ignore act.py decode $o/cfg.json $o/actions.json > $o/stats.json
  v/bin/python act.py eval $o/gt.json $o/actions.json > $o/eval.json ) &
  while [ "$(jobs -rp | wc -l)" -ge "${JOBS:-3}" ]; do wait -n; done
done; wait
