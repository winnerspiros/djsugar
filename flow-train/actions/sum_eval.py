"""Pools synthetic evals (synth_*/eval.json) into recall / precision per action type."""
import glob
import json
from collections import defaultdict

T = defaultdict(lambda: [0, 0, 0, 0])
files = sorted(glob.glob("synth_*/eval.json"))
for f in files:
    for k, v in json.load(open(f)).items():
        if not isinstance(v, dict) or "gt" not in v:
            continue
        T[k][0] += v["gt"]
        T[k][1] += v["detected"]
        T[k][2] += v["tp"]
        T[k][3] += v.get("type_correct", 0)
print(files)
out = {}
for k, (g, d, t, tc) in sorted(T.items()):
    out[k] = {"gt": g, "detected": d, "tp": t, "recall": round(t / g, 2) if g else None,
              "precision": round(t / d, 2) if d else None}
    if k.startswith("fx_tail"):
        out[k]["type_correct"] = tc
    print(f"{k:26s} gt {g:2d} det {d:3d} tp {t:2d} R {out[k]['recall']} P {out[k]['precision']}")
json.dump(out, open("synth_eval_pooled.json", "w"), indent=1)
