"""Measures Flow's ride in a flow set run and cuts clips of it.

Usage: python3 -I scripts/flow-eval/ride.py OUT_DIR CLIPS_DIR [N]

Reads OUT_DIR/plans.jsonl (the "ride" events the set writes as lanes are sent) and notes.txt (Flow's notes), and
prints the ride's moves a minute over the time it played, lanes at once, and its move kinds; then cuts N clips of
40 s from master.wav where it played most, as MP3s in CLIPS_DIR.
"""
import collections
import json
import os
import re
import subprocess
import sys

out, clips = sys.argv[1], sys.argv[2]
n = int(sys.argv[3]) if len(sys.argv) > 3 else 3
ev = [json.loads(line) for line in open(os.path.join(out, "plans.jsonl")) if '"ride"' in line]
ev = [e for e in ev if e.get("event") == "ride"]
notes = open(os.path.join(out, "notes.txt"), errors="replace").read() if os.path.exists(os.path.join(out, "notes.txt")) else ""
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
print(json.dumps(res, indent=1))
json.dump(res, open(os.path.join(out, "ride.json"), "w"), indent=1)
os.makedirs(clips, exist_ok=True)
best = sorted(spans, key=lambda s: s["moves"] - s["m0"], reverse=True)[:n]
for i, s in enumerate(sorted(best, key=lambda s: s["t0"])):
    start = max(0.0, s["t0"] + 2.0)
    name = os.path.join(clips, f"ride-{i + 1:02d}.mp3")
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-ss", f"{start:.2f}", "-t", "40", "-i",
                    os.path.join(out, "master.wav"), "-b:a", "192k", name], check=True)
    print(name, f"from {start:.1f} s")
