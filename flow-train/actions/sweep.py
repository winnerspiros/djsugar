"""Per-type confidence thresholds from a precision / recall sweep over synthetic mixes (never the real set).
usage: sweep.py OUT_THRESHOLDS.json TUNE_DIR... [-- TEST_DIR...]: picks on the tune mixes the lowest threshold
with pooled precision >= 0.6 that keeps the best recall (types the mixes never play are left alone), then
reports both sets with the thresholds applied."""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import act  # noqa: E402

SKIP = ("play/load", "unexplained_burst", "rate", "key")


def load(dirs):
    return [(json.load(open(os.path.join(d, "gt.json"))), json.load(open(os.path.join(d, "actions.json")))["actions"])
            for d in dirs]


def pooled(sets, th):
    T = {}
    for gt, det in sets:
        det = [a for a in det if a["confidence"] >= th.get(a["type"], 0.0)]
        for k, v in act.evaluate(gt, det).items():
            if isinstance(v, dict) and "gt" in v:
                t = T.setdefault(k, [0, 0, 0])
                t[0] += v["gt"]
                t[1] += v["detected"]
                t[2] += v["tp"]
    return T


def pick(sets):
    types = sorted({a["type"] for _, det in sets for a in det} - set(SKIP))
    th = {}
    for ty in types:
        cs = sorted({0.0} | {a["confidence"] for _, det in sets for a in det if a["type"] == ty})
        best = None
        for c in cs:
            g, d, tp = pooled(sets, {ty: c}).get(ty, [0, 0, 0])
            r, p = (tp / g if g else 0.0), (tp / d if d else 1.0)
            score = (p >= 0.6, r, p)
            if best is None or score > best[0]:
                best = (score, c)
        if any(g["type"] == ty for gt, _ in sets for g in gt["actions"]):  # no ground truth: no evidence either way
            th[ty] = best[1]
    return th


def report(name, T):
    print(name)
    for k, (g, d, tp) in sorted(T.items()):
        print(f"  {k:26s} gt {g:3d} det {d:3d} tp {tp:3d} R {tp / g if g else 0:.2f} P {tp / d if d else 0:.2f}")


if __name__ == "__main__":
    args = sys.argv[2:]
    tune, test = (args[:args.index("--")], args[args.index("--") + 1:]) if "--" in args else (args, [])
    S = load(tune)
    th = pick(S)
    json.dump(th, open(sys.argv[1], "w"), indent=1, sort_keys=True)
    report("no thresholds (tune)", pooled(S, {}))
    report("thresholds (tune)", pooled(S, th))
    if test:
        report("thresholds (held-out test)", pooled(load(test), th))
