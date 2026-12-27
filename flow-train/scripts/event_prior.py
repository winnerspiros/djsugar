#!/usr/bin/env python3
"""Interim prior derived from the corpus.v0 transition events (fallback for Flow until the model ships).

Conditioned tables: genre x tempo-gap band x set phase -> length class shares and median overlap bars, where A
leaves (share of song, section when labelled), where B enters, pseudo style shares (audio tier). Each DJ is
weighted equally (weight 1/n_events of that DJ), so prolific DJs do not dominate.
Run: python3 -I event_prior.py EVENTS.jsonl[.gz] OUT.json
"""
import collections
import gzip
import json
import sys

src, out = sys.argv[1], sys.argv[2]
op = gzip.open if src.endswith(".gz") else open


def genre(gs):
    g = " ".join(gs or []).lower()
    for key, name in (("drum", "dnb"), ("jungle", "dnb"), ("tech house", "tech_house"), ("techno", "techno"),
                      ("deep house", "deep_house"), ("house", "house"), ("trance", "trance"), ("disco", "disco"),
                      ("hip hop", "hiphop"), ("dubstep", "bass"), ("bass", "bass"), ("ambient", "ambient")):
        if key in g:
            return name
    return "other"


def gap_band(x):
    if x is None:
        return "na"
    a = abs(x)
    return "lt2" if a < 0.02 else "lt6" if a < 0.06 else "ge6"


def wq(vals, q):
    vals = sorted(vals)
    tot = sum(w for _, w in vals)
    acc = 0.0
    for v, w in vals:
        acc += w
        if acc >= q * tot:
            return round(v, 3)
    return None


rows, per_dj = [], collections.Counter()
with op(src, "rt") as f:
    for line in f:
        r = json.loads(line)
        t = r["transition"]
        if t["overlap_s"] < -1:  # alignment hole, not a DJ choice
            continue
        rows.append(r)
        per_dj[r["dj"]] += 1
cells = collections.defaultdict(lambda: {"w": 0.0, "len": collections.Counter(), "bars": [], "a_share": [],
                                         "b_share": [], "a_sec": collections.Counter(), "b_sec": collections.Counter(),
                                         "style": collections.Counter(), "djs": set()})
for r in rows:
    w = 1.0 / per_dj[r["dj"]]
    g, gb, ph = genre(r["mix_genres"]), gap_band(r["transition"]["tempo_gap"]), r["context"]["set_phase"]
    for key in (f"{g}|{gb}|{ph}", f"{g}|{gb}|*", f"{g}|*|*", "*|*|*"):
        c = cells[key]
        c["w"] += w
        c["djs"].add(r["dj"])
        c["len"][r["transition"]["length_class"]] += w
        c["bars"].append((r["transition"]["overlap_bars"], w))
        if r["a_leave"]["blend_start"].get("share") is not None:
            c["a_share"].append((r["a_leave"]["blend_start"]["share"], w))
        if r["b_enter"].get("share") is not None:
            c["b_share"].append((r["b_enter"]["share"], w))
        if r["a_leave"]["blend_start"].get("section"):
            c["a_sec"][r["a_leave"]["blend_start"]["section"]] += w
        if r["b_enter"].get("section"):
            c["b_sec"][r["b_enter"]["section"]] += w
        if r["transition"].get("style_pseudo"):
            c["style"][r["transition"]["style_pseudo"]] += w


def norm(c):
    s = sum(c.values())
    return {k: round(v / s, 3) for k, v in c.most_common()} if s else {}


table = {}
for k, c in cells.items():
    if len(c["djs"]) < 5:
        continue
    table[k] = {"djs": len(c["djs"]), "length_class": norm(c["len"]),
                "overlap_bars_p25_50_75": [wq(c["bars"], q) for q in (0.25, 0.5, 0.75)],
                "a_leave_share_p25_50_75": [wq(c["a_share"], q) for q in (0.25, 0.5, 0.75)],
                "b_enter_share_p25_50_75": [wq(c["b_share"], q) for q in (0.25, 0.5, 0.75)],
                "a_leave_section": norm(c["a_sec"]), "b_enter_section": norm(c["b_sec"]),
                "style_pseudo": norm(c["style"])}
res = {"version": 1, "schema": "corpus.v0", "key": "genre|tempo_gap(lt2,lt6,ge6,na)|set_phase",
       "source": f"corpus.v0 events: {len(rows)} transitions from {len(per_dj)} DJs, DJ-equal weights; "
                 f"{sum(1 for r in rows if r['tier'] == 'audio')} with audio pseudo-actions",
       "cells": dict(sorted(table.items()))}
with open(out, "w") as f:
    json.dump(res, f, indent=0, sort_keys=False, ensure_ascii=True)
    f.write("\n")
print(res["source"], "cells", len(table))
