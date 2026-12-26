"""Measures Flow's ride in a flow set run and cuts clips of it.

Usage: python3 -I scripts/flow-eval/ride.py OUT_DIR CLIPS_DIR [N] [PREFIX]

Reads OUT_DIR/plans.jsonl (the "ride" events the set writes as lanes are sent, and the plans' layer types) and
notes.txt (Flow's notes), and prints the ride's moves a minute over the time it played, lanes at once, and its move
kinds; then a table of Flow against DJ Norita's move prior (flow-train/data/move_prior.json): each move type a
minute over the whole set, ride and transition layers together; then cuts N clips of 40 s from master.wav where it
played most, as PREFIX-NN.mp3 (default ride) in CLIPS_DIR.
"""
import collections
import json
import os
import re
import subprocess
import sys

out, clips = sys.argv[1], sys.argv[2]
n = int(sys.argv[3]) if len(sys.argv) > 3 else 3
prefix = sys.argv[4] if len(sys.argv) > 4 else "ride"
allev = [json.loads(line) for line in open(os.path.join(out, "plans.jsonl"))]
ev = [e for e in allev if e.get("event") == "ride"]
# Flow's notes: notes.txt, else the set's own log.
logs = [os.path.join(out, f) for f in ("notes.txt", "djsugar.log") if os.path.exists(os.path.join(out, f))]
notes = open(logs[0], errors="replace").read() if logs else ""
kinds = collections.Counter()
for m in re.finditer(r"flow: ride bars \S+: \d+ lanes, \S+ moves a minute, \S+ at once \(([^)]*)\)", notes):
    kinds.update(m.group(1).split())
# Stretches of riding: a new stretch when the lane count resets or more than 20 s pass between lanes.
spans, cur = [], None
for e in ev:
    if cur and (e["lanes"] < cur["lanes"] or e["t"] - cur["t1"] > 20):
        spans.append(cur)
        cur = None
    if cur is None:
        cur = {"t0": e["t"], "t1": e["t"], "m0": e["moves"], "moves": e["moves"], "lanes": e["lanes"], "busy": []}
    cur.update(t1=e["t"], moves=e["moves"], lanes=e["lanes"])
    cur["busy"].append(e["at_once"])
if cur:
    spans.append(cur)
secs = sum(s["t1"] - s["t0"] for s in spans)
moves = sum(s["moves"] - s["m0"] for s in spans)
busy = [b for s in spans for b in s["busy"]]
res = {
    "stretches": len(spans),
    "ridden_s": round(secs, 1),
    "moves": moves,
    "moves_per_min": round(moves / (secs / 60), 1) if secs > 0 else 0,
    "lanes_at_once_mean": round(sum(busy) / len(busy), 2) if busy else 0,
    "lanes_at_once_most": max(busy) if busy else 0,
    "kinds": dict(kinds.most_common()),
}
# The ride's kinds as the decoder's move types (as Flow's ride.rs maps them).
KIND_TYPE = {"eq_ride": "eq", "bass_kill": "eq_kill", "filter_rise": "filter", "drum_mute": "stem_mute",
             "vocal_alone": "stem_mute", "fader_cut": "fader", "roll": "loop", "echo_throw": "echo", "wash": "reverb"}
prior_path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "flow-train", "data", "move_prior.json")
if os.path.exists(prior_path):
    prior = json.load(open(prior_path))
    set_min = max((e.get("t", 0) for e in allev), default=0) / 60
    flow = collections.Counter()
    for k, c in kinds.items():
        flow[KIND_TYPE.get(k, "new")] += c
    for e in allev:
        if e.get("event") == "start":
            flow.update(e.get("layer_types", []))
    hist = prior["at_once"]
    her_n = sum(hist.values())
    her_mean = sum(int(k) * v for k, v in hist.items()) / her_n
    rows = [("moves a minute (ride)", f"{res['moves_per_min']}", f"{prior['actions_per_min']}"),
            ("controls at once, mean", f"{res['lanes_at_once_mean']}", f"{her_mean:.2f}"),
            ("controls at once, most", f"{res['lanes_at_once_most']}", max(hist, key=int))]
    types = list(prior["per_min"]) + sorted(t for t in flow if t not in prior["per_min"])
    for t in types:
        rows.append((f"{t} a minute", f"{flow[t] / set_min:.2f}" if set_min else "0", f"{prior['per_min'].get(t, 0)}"))
    res["vs_norita"] = {r[0]: {"flow": r[1], "norita": r[2]} for r in rows}
    res["set_minutes"] = round(set_min, 1)
    print(f"| over {set_min:.1f} min | Flow | Norita |\n|---|---|---|")
    for r in rows:
        print(f"| {r[0]} | {r[1]} | {r[2]} |")
print(json.dumps(res, indent=1))
json.dump(res, open(os.path.join(out, "ride.json"), "w"), indent=1)
os.makedirs(clips, exist_ok=True)
best = sorted(spans, key=lambda s: s["moves"] - s["m0"], reverse=True)[:n]
for i, s in enumerate(sorted(best, key=lambda s: s["t0"])):
    start = max(0.0, s["t0"] + 2.0)
    name = os.path.join(clips, f"{prefix}-{i + 1:02d}.mp3")
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-ss", f"{start:.2f}", "-t", "40", "-i",
                    os.path.join(out, "master.wav"), "-b:a", "192k", name], check=True)
    print(name, f"from {start:.1f} s")
