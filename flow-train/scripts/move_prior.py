"""Builds Flow's move prior from DJ Norita's decoded actions, the Greek seams and the ride stats.

Usage: python3 -I flow-train/scripts/move_prior.py [OUT]   (default flow-train/data/move_prior.json)

Reads flow-train/data/recreate/TrR1cND/actions.json (actions at confidence >= 0.5), flow-train/data/seam_moves.json
and flow-train/data/ride_stats.json and writes:
  actions_per_min  every decoded action a minute (the decoder's count, any confidence)
  per_min      moves a minute by type, over the decoded minutes
  stem_mute    share of her stem mutes on each stem
  at_once      how many controls move in the same half-beat (counts of 1, 2, ...; the decoder's count)
  pair         lift of type j moving in the same half-beat as type i (observed / expected under independence)
  vocal_tail   share of effect tails that land on a vocal tail
  sections     per-section use: "set" (the decoded 10 minutes) and "seam" (share of the Greek seams using a move)
  loops_per_min  loops and edits a minute (median over the djmix mixes)
  innovation   share of draws left to moves the data never shows (tunable; Flow reads it)
"""
import collections
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
DATA = os.path.join(HERE, "..", "data")
OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.join(DATA, "move_prior.json")
CONF = 0.5
INNOVATION = 0.1
# Not a move: deck loads and undecoded bursts.
SKIP = {"play/load", "unexplained_burst"}

acts = json.load(open(os.path.join(DATA, "recreate", "TrR1cND", "actions.json")))
seams = json.load(open(os.path.join(DATA, "seam_moves.json")))["seams"]
ride = json.load(open(os.path.join(DATA, "ride_stats.json")))

minutes = acts["meta"]["seconds"] / 60.0
moves = [a for a in acts["actions"] if a["confidence"] >= CONF and a["type"] not in SKIP]
per_type = collections.Counter(a["type"] for a in moves)
per_min = {k: round(v / minutes, 3) for k, v in per_type.most_common()}

# Controls moving together: grouped by half-beat on the mix grid (beats < 0 are untimed and stand alone).
slots = collections.defaultdict(list)
for i, a in enumerate(moves):
    slots[round(a["beat"] * 2) if a["beat"] >= 0 else ("u", i)].append(a["type"])
# The decoder's own count over all its actions; the pairs below use the confident ones only.
at_once = {int(k): v for k, v in acts["stats"]["simultaneous_controls_same_halfbeat"].items()}
n_slots = len(slots)
seen = collections.Counter()
both = collections.Counter()
for s in slots.values():
    kinds = set(s)
    seen.update(kinds)
    for i in kinds:
        for j in kinds:
            if i < j:
                both[(i, j)] += 1
pair = {}
for (i, j), n in sorted(both.items()):
    lift = n * n_slots / (seen[i] * seen[j])
    pair[f"{i}.{j}"] = round(lift, 2)

# Which stem her mutes take, in Flow's stem order.
STEMS = ["drums", "bass", "other", "vocals"]
mutes = collections.Counter(a["value"].get("stem") for a in moves if a["type"] == "stem_mute" and isinstance(a["value"], dict))
stem_mute = {k: round(mutes[k] / max(1, sum(mutes[s] for s in STEMS)), 3) for k in STEMS}

tails = [a for a in acts["actions"] if "vocal_tail" in a]
vocal_tail = round(sum(1 for a in tails if a["vocal_tail"]) / max(1, len(tails)), 3)

# Rates by context: "blend" within CHANGE_BARS of a track change, "solo" further into a track than that.
CHANGE_BARS = 4
bar_s = 4 * 60.0 / acts["meta"]["grid_bpm"]
changes = sorted({a["t_mix"] for a in acts["actions"] if a["type"] == "play/load"})
start = min(a["t_mix"] for a in acts["actions"])


def near_change(t):
    return any(abs(t - c) <= CHANGE_BARS * bar_s for c in changes)


ticks = [start + k / 10.0 for k in range(int(acts["meta"]["seconds"] * 10))]
blend_s = sum(1 for t in ticks if near_change(t)) / 10.0
solo_s = acts["meta"]["seconds"] - blend_s
solo = [a for a in moves if not near_change(a["t_mix"])]
context = {
    "change_bars": CHANGE_BARS,
    "blend_per_min": round((len(moves) - len(solo)) / max(blend_s, 1.0) * 60.0, 2),
    "solo_per_min": round(len(solo) / max(solo_s, 1.0) * 60.0, 2),
    "solo_minutes": round(solo_s / 60.0, 2),
}

n = len(seams)
seam = {
    "stem_drop": sum(1 for s in seams if s.get("stem_drop")) / n,
    "acapella": sum(1 for s in seams if s.get("acap")) / n,
    "filter": sum(1 for s in seams if s.get("filter_a") or s.get("filter_b")) / n,
    "loop": sum(1 for s in seams if s.get("loop_bars")) / n,
    "teaser": sum(1 for s in seams if s.get("teaser")) / n,
    "tail": sum(1 for s in seams if s.get("tail")) / n,
    "bass_swap_split": sum(1 for s in seams if s.get("swap_split")) / n,
}
out = {
    "version": 1,
    "source": f"DJ Norita TrR1cND {minutes:.0f} min decoded at confidence >= {CONF} ({len(moves)} moves); "
    f"{n} Greek seams; djmix {ride['djmix']['mixes']} mixes",
    "minutes": round(minutes, 2),
    "actions_per_min": acts["stats"]["per_minute"],
    "per_min": per_min,
    "stem_mute": stem_mute,
    "at_once": {str(k): v for k, v in sorted(at_once.items())},
    "pair": pair,
    "context": context,
    "vocal_tail": vocal_tail,
    "sections": {
        "set": {k: round(v / len(moves), 3) for k, v in per_type.most_common()},
        "seam": {k: round(v, 3) for k, v in seam.items()},
    },
    "loops_per_min": round(ride["djmix"]["loop_or_edit_per_min_median"], 3),
    "innovation": INNOVATION,
}
with open(OUT, "w") as f:
    json.dump(out, f, indent=1)
    f.write("\n")
print(json.dumps({k: out[k] for k in ("per_min", "at_once", "vocal_tail")}))
