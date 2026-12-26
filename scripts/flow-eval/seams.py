"""Measures where a flow set run's moves and transitions fall, and cuts a clip of each transition.

Usage: python3 -I scripts/flow-eval/seams.py OUT_DIR [CLIPS_DIR PREFIX]

Reads OUT_DIR/plans.jsonl, songs.jsonl, timeline.jsonl and djsugar.log and prints, as JSON: the moves a minute
while one song plays alone (ride changes and in-song moments) against the layers a minute inside transitions; each
transition's technique, the tempo gap, and how far A's mix-out and B's entry sit from a section line of their
song (in bars). With CLIPS_DIR, cuts 30 s around each transition from master.wav as PREFIX-NN.mp3.
"""
import json
import os
import re
import subprocess
import sys

out = sys.argv[1]
rows = [json.loads(line) for line in open(os.path.join(out, "plans.jsonl"))]
songs = [json.loads(line) for line in open(os.path.join(out, "songs.jsonl"))]
timeline = [json.loads(line) for line in open(os.path.join(out, "timeline.jsonl"))]
log = open(os.path.join(out, "djsugar.log"), errors="replace").read()


def song_on(deck, t):
    """The song loaded on `deck` by set second `t`."""
    on = [s for s in songs if s["deck"] == deck and s["t"] <= t]
    return on[-1] if on else None


def lines_s(s):
    """Section starts of a song, in seconds."""
    return [s["first"] + b[0] * s["bar"] for b in s.get("sections", [])]


def mid_sung(s, at):
    """Whether `at` falls between two sung bars of the song (inside a sung line)."""
    sung = s.get("sung") or []
    k = round((at - s["first"]) / s["bar"])
    return 0 < k < len(sung) and sung[k - 1] and sung[k]


def off_line(s, at):
    """Bars from `at` to the song's nearest section line."""
    lines = lines_s(s)
    return round(min(abs(at - x) for x in lines) / s["bar"], 2) if lines else None


starts = [r for r in rows if r["event"] == "start"]
ends = {r["id"]: r for r in rows if r["event"] == "end"}
seams = []
blend_s = 0.0
for k, r in enumerate(starts):
    a, b = song_on(r["from"], r["t"]), song_on(r["to"], r["t"])
    end = next((e for e in rows if e["event"] == "end" and e["t"] > r["t"]), None)
    span = (end["t"] - r["t"]) if end else 0.0
    blend_s += span
    gap = abs(b["bpm"] / a["bpm"] - 1) * 100 if a and b else None
    seams.append({
        "t": round(r["t"], 1),
        "a": a and a["title"], "b": b and b["title"],
        "bpm": [a and a["bpm"], b and b["bpm"]],
        "tempo_gap_pct": gap and round(gap, 1),
        "technique": r["describe"],
        "layers": r["layers"],
        "secs": round(span, 1),
        "a_out_s": round(r["out_at"], 1),
        "a_out_bars_off_section": a and off_line(a, r["out_at"]),
        "a_left_bars": a and round((a["seconds"] - r["out_at"]) / a["bar"], 1),
        "b_in_bars_off_section": b and off_line(b, r["in_at"]),
        "recipe": r.get("recipe"),
        "moves_per_min": a and r.get("busy") and round(r["busy"][0] / max(r["bars"] * a["bar"] / 60, 1e-6), 1),
        "at_once": r.get("busy") and r["busy"][1],
        "mid_line": bool(a and b and r.get("marks") and (mid_sung(a, r["out_at"] + r["marks"][0] * a["bar"])
                                                          or mid_sung(b, r["in_at"] + r["marks"][1] * b["bar"]))),
    })
set_s = timeline[-1]["t"] if timeline else 0.0
solo_s = max(set_s - blend_s, 1.0)
ride = [r for r in rows if r["event"] == "ride"]
# Ride changes: each ride's counter restarts at 0, so the sum of each run's last count.
ride_moves, last = 0, 0
for r in ride:
    if r["moves"] < last:
        ride_moves += last
    last = r["moves"]
ride_moves += last
moments = len(re.findall(r"flow: remix (?!called)", log)) + len(re.findall(r"flow: perform \S+ played", log))
layers = sum(s["layers"] for s in seams)
res = {
    "set_min": round(set_s / 60, 1),
    "solo_min": round(solo_s / 60, 1),
    "blend_min": round(blend_s / 60, 1),
    "solo_ride_changes_per_min": round(ride_moves / (solo_s / 60), 1),
    "solo_moments_per_min": round(moments / (solo_s / 60), 2),
    "blend_layers_per_min": round(layers / max(blend_s / 60, 1e-6), 1),
    "recipes": {k: sum(1 for s in seams if s["recipe"] == k) for k in {s["recipe"] for s in seams}},
    "mid_line_swaps": sum(1 for s in seams if s["mid_line"]),
    "craft_lines": re.findall(r"flow: craft ([^\n]*)", log)[-12:],
    "ride_move_lines": len(re.findall(r"flow: ride move at", log)),
    "seams": seams,
}
print(json.dumps(res, indent=1))
json.dump(res, open(os.path.join(out, "seams.json"), "w"), indent=1)
if len(sys.argv) > 3:
    clips, prefix = sys.argv[2], sys.argv[3]
    os.makedirs(clips, exist_ok=True)
    for i, s in enumerate(seams):
        name = os.path.join(clips, f"{prefix}-{i + 1:02d}.mp3")
        subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-ss", f"{max(0.0, s['t'] - 8):.2f}", "-t", "30", "-i",
                        os.path.join(out, "master.wav"), "-b:a", "192k", name], check=True)
        print(name)
