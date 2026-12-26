cd ~/w; last=""; n=0
while true; do
  cur=$(python3 -c "import json;print(','.join(sorted(c['slug'] for c in json.load(open('cands.json')) if c.get('ok'))))" 2>/dev/null)
  if [ -n "$cur" ] && [ "$cur" != "$last" ]; then
    n=$((n+1)); cp cands.json cands_it$n.json
    echo "iter $n $(date) $cur" >> loop.log
    OMP_NUM_THREADS=1 ~/v/bin/python ~/decode.py win cands_it$n.json orig out/it$n 2655 >> loop.log 2>&1 && ln -sfn it$n out/latest
    last=$cur
  fi
  sleep 30
done
