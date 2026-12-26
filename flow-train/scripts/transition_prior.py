#!/usr/bin/env python3
"""Build flow-train/data/transition_prior.json from public DJ-mix metadata.

Inputs are metadata only (no audio): the Raveform dataset (mixes, tracks,
mix-to-track alignments with mix points, human structure labels) and
optionally section annotations from Harmonix Set and SALAMI.
Run: python3 -I transition_prior.py --raveform DIR [--harmonix DIR]
     [--salami DIR] --out transition_prior.json
"""
import argparse
import bisect
import collections
import csv
import glob
import json
import os
import statistics

# Raveform and other datasets' labels mapped to Flow's structure::Label.
FLOW_LABEL = {
    "intro": "intro", "altintro": "intro", "buildup": "build", "build": "build",
    "drop": "drop", "breakdown": "break", "cooldown": "break", "break": "break",
    "outro": "outro", "altoutro": "outro", "end": "outro", "bridge": "bridge",
    "verse": "verse", "chorus": "chorus", "prechorus": "prechorus",
    "pre-chorus": "prechorus", "refrain": "chorus", "fadeout": "outro",
    "coda": "outro", "inst": "break", "instrumental": "break", "solo": "break",
    "interlude": "break", "silence": None, "transition": "bridge",
    "postchorus": "chorus", "instchorus": "chorus", "altchorus": "chorus",
    "fadeout": "outro", "preverse": "verse", "breakdown": "break",
}


def norm_label(x):
    x = x.strip().lower().rstrip("0123456789").replace("_", "").replace("-", "")
    return FLOW_LABEL.get(x, "other")
BPM_BANDS = [(0, 100), (100, 118), (118, 124), (124, 128), (128, 132),
             (132, 140), (140, 160), (160, 200), (200, 1000)]
MIN_MATCH = 0.3


def band(b):
    for lo, hi in BPM_BANDS:
        if lo <= b < hi:
            return f"{lo}-{hi}"
    return "na"


def q(xs, ps=(0.05, 0.1, 0.25, 0.5, 0.75, 0.9, 0.95)):
    xs = sorted(x for x in xs if x is not None)
    if not xs:
        return {"n": 0}
    out = {"n": len(xs), "mean": round(sum(xs) / len(xs), 4)}
    for p in ps:
        out[f"p{int(p * 100)}"] = round(xs[min(len(xs) - 1, int(p * len(xs)))], 4)
    return out


def hist(xs, edges):
    c = [0] * (len(edges) - 1)
    for x in xs:
        i = bisect.bisect_right(edges, x) - 1
        if 0 <= i < len(c):
            c[i] += 1
    n = max(1, sum(c))
    return {"edges": edges, "frac": [round(v / n, 4) for v in c], "n": sum(c)}


def frac(cnt):
    n = max(1, sum(cnt.values()))
    return {k: round(v / n, 4) for k, v in sorted(cnt.items(), key=lambda kv: -kv[1])}


def coarse_genre(gs):
    g = " ".join(gs or []).lower()
    for key, name in [("drum & bass", "dnb"), ("drum and bass", "dnb"), ("jungle", "dnb"),
                      ("dubstep", "dubstep"), ("tech house", "tech_house"),
                      ("techno", "techno"), ("trance", "trance"), ("progressive", "progressive"),
                      ("deep house", "deep_house"), ("house", "house"), ("breaks", "breaks"),
                      ("electro", "electro"), ("hardstyle", "hard"), ("hardcore", "hard"),
                      ("disco", "disco"), ("hip hop", "hiphop"), ("ambient", "ambient")]:
        if key in g:
            return name
    return "other"


def load_jsonl(p):
    with open(p) as f:
        for line in f:
            if line.strip():
                yield json.loads(line)


class Struct:
    """Annotated track: Flow-labelled sections plus a bar grid from tempo."""

    def __init__(self, t):
        self.secs = [(s["start"], s["end"], FLOW_LABEL.get(s["name"].lower(), "other"))
                     for s in t["sections"]]
        tp = t["tempos"][0]
        self.bpm = float(tp["bpm"]) or float(t["average_bpm"])
        self.spb = 60.0 / self.bpm
        # First downbeat: start is the beat whose position in bar is given.
        self.db0 = tp["start"] - (int(tp.get("beat_position_in_bar", 1)) - 1) * self.spb
        self.dur = t["duration"]

    def label_at(self, x):
        for a, b, lab in self.secs:
            if a <= x < b:
                return lab
        return "outro" if x >= self.secs[-1][1] else "intro"

    def bar_of(self, x):
        return (x - self.db0) / (4 * self.spb)

    def nearest_boundary_beats(self, x):
        bs = [s[0] for s in self.secs] + [self.secs[-1][1]]
        d = min(bs, key=lambda b: abs(b - x))
        return (x - d) / self.spb

    def drop_time(self, a, b):
        tot = 0.0
        for s, e, lab in self.secs:
            if lab == "drop":
                tot += max(0.0, min(b, e) - max(a, s))
        return min(tot, b - a)


def track_bpm(r):
    dt = r["mixout_time_track"] - r["mixin_time_track"]
    db = r["mixout_beat_track"] - r["mixin_beat_track"]
    return 60.0 * db / dt if dt > 20 and db > 16 else None


def mix_bpm(r):
    dt = r["mixout_time_mix"] - r["mixin_time_mix"]
    db = r["mixout_beat_mix"] - r["mixin_beat_mix"]
    return 60.0 * db / dt if dt > 20 and db > 16 else None


def fold_bpm(b, ref):
    """Undo double/half-time beat tracking errors against a reference BPM."""
    if b is None or ref is None:
        return b
    for f in (2.0, 0.5):
        if abs(b * f / ref - 1) < abs(b / ref - 1):
            b *= f
    return b


def to_track(r, t_mix):
    """Map a mix time to the track's time using the matched span (linear)."""
    sm = r["mixout_time_mix"] - r["mixin_time_mix"]
    st = r["mixout_time_track"] - r["mixin_time_track"]
    k = st / sm if sm > 0 else 1.0
    return r["mixin_time_track"] + (t_mix - r["mixin_time_mix"]) * k


def phrase_flags(bar):
    out = {}
    nb = round(bar)
    on = abs(bar - nb) < 0.13  # within half a beat of a downbeat
    out["on_bar"] = on
    for n in (4, 8, 16, 32):
        out[f"on_{n}"] = on and nb % n == 0
        out[f"near_{n}"] = nb % n == 0
    return out


def label_at_frac(tracks, fr):
    c = collections.Counter()
    for secs, dur in tracks:
        x = fr * dur
        c[next((lab for a, b, lab in secs if a <= x < b), "outro")] += 1
    return frac(c)


def section_stats(tracks, name, cue=None):
    """Where sections start/end as a track fraction, and label shares."""
    share = collections.Counter()
    first = collections.Counter()
    last = collections.Counter()
    pos = collections.defaultdict(list)
    lens = collections.defaultdict(list)
    for secs, dur in tracks:
        if not secs or dur <= 0:
            continue
        first[secs[0][2]] += 1
        last[secs[-1][2]] += 1
        for a, b, lab in secs:
            share[lab] += b - a
            pos[lab].append(a / dur)
            lens[lab].append(b - a)
    return {
        "source": name, "tracks": len(tracks),
        "time_share": frac(share), "first_label": frac(first), "last_label": frac(last),
        "start_frac": {k: q(v, (0.1, 0.5, 0.9)) for k, v in pos.items()},
        "len_s": {k: q(v, (0.1, 0.5, 0.9)) for k, v in lens.items()},
        # Label found at Raveform's cue fractions: where a DJ would mix here.
        "label_at_cue": {k: label_at_frac(tracks, f) for k, f in (cue or {}).items()},
    }


def harmonix(d):
    out = []
    for p in sorted(glob.glob(os.path.join(d, "segments", "*.txt"))):
        rows = []
        with open(p) as f:
            for line in f:
                s = line.split()
                if len(s) >= 2:
                    rows.append((float(s[0]), s[1].lower()))
        secs = []
        for (a, la), (b, _) in zip(rows, rows[1:]):
            lab = norm_label(la)
            if lab and la != "end":
                secs.append((a, b, lab))
        if secs:
            out.append((secs, rows[-1][0]))
    return out


def salami(d):
    out = []
    for p in sorted(glob.glob(os.path.join(d, "annotations", "*", "parsed",
                                           "textfile1_functions.txt"))):
        rows = []
        with open(p) as f:
            for line in f:
                s = line.strip().split("\t")
                if len(s) >= 2:
                    rows.append((float(s[0]), s[1].strip().lower()))
        secs = []
        for (a, la), (b, _) in zip(rows, rows[1:]):
            lab = norm_label(la)
            if lab and la not in ("end", "silence"):
                secs.append((a, b, lab))
        if secs:
            out.append((secs, rows[-1][0]))
    return out


def mdjcue(d):
    """Hand cue points (M-DJCUE): IN/OUT positions per annotator."""
    ins, outs, olen, per = [], [], [], []
    for p in sorted(glob.glob(os.path.join(d, "annotations", "*.jams"))):
        j = json.load(open(p))
        dur = (j.get("file_metadata") or {}).get("duration") or 0
        for an in j["annotations"]:
            if an.get("namespace") != "cue_point":
                continue
            per.append(len(an["data"]))
            for e in an["data"]:
                lab = str(e["value"].get("label", "")).upper()
                if lab == "IN":
                    ins.append(e["time"] / dur if dur else None)
                elif lab == "OUT":
                    outs.append(e["time"] / dur if dur else None)
                    olen.append(e.get("duration"))
    fe = [i / 10 for i in range(11)]
    return {"tracks": len(glob.glob(os.path.join(d, "annotations", "*.jams"))),
            "cues_per_annotation": q(per, (0.25, 0.5, 0.75)),
            "in_frac": q(ins), "in_frac_hist": hist([x for x in ins if x is not None], fe),
            "out_frac": q(outs), "out_frac_hist": hist([x for x in outs if x is not None], fe),
            "out_len_s": q(olen)}


def edm98(d):
    out = {}
    for t in load_jsonl(os.path.join(d, "dataset.jsonl")):
        rows = [(float(a), str(b)) for a, b in t["labels"]]
        secs = [(a, b, norm_label(la)) for (a, la), (b, _) in zip(rows, rows[1:])
                if la not in ("end", "silence")]
        if secs:
            out[str(t["id"])] = (secs, rows[-1][0])
    return out


def edmcue(path, structs):
    """Rekordbox cue points (EDM-CUE) against each track's beat grid."""
    fl, per, first, labs = collections.defaultdict(list), [], [], collections.Counter()
    fr, keys, bpms = [], collections.Counter(), []
    for t in load_jsonl(path):
        g, cues, dur = t.get("beat_grid") or {}, sorted(t.get("cue_pts") or []), t.get("duration")
        if not g.get("bpm") or not cues or not dur:
            continue
        spb = 60.0 / g["bpm"]
        # init_beat is the bar position (1..4) of the first grid beat.
        db0 = g["start_pos"] - (int(g.get("init_beat") or 1) - 1) * spb
        per.append(len(cues))
        first.append(cues[0] / dur)
        bpms.append(g["bpm"])
        for k in t.get("key") or []:
            keys[k] += 1
        st = structs.get(str(t["id"]))
        for c in cues:
            fr.append(c / dur)
            for k, v in phrase_flags((c - db0) / (4 * spb)).items():
                fl[k].append(v)
            if st:
                labs[next((lab for a, b, lab in st[0] if a <= c < b), "outro")] += 1
    fe = [i / 20 for i in range(21)]
    return {"tracks": len(per), "cues": len(fr), "cues_per_track": q(per, (0.25, 0.5, 0.75)),
            "first_cue_frac": q(first), "cue_frac_hist": hist(fr, fe),
            "phrase": {k: round(sum(v) / max(1, len(v)), 4) for k, v in fl.items()},
            "label_at_cue_edm98": frac(labs), "label_n": sum(labs.values()),
            "bpm": q(bpms), "camelot_keys": frac(keys)}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--raveform", required=True)
    ap.add_argument("--align", help="slim alignments jsonl (wp dropped)")
    ap.add_argument("--harmonix")
    ap.add_argument("--salami")
    ap.add_argument("--mdjcue")
    ap.add_argument("--edm98")
    ap.add_argument("--edmcue", help="EDM-CUE rows jsonl")
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    R = a.raveform
    dur = {t["id"]: t["duration"] for t in load_jsonl(os.path.join(R, "tracks.jsonl"))}
    mixes = {m["id"]: m for m in load_jsonl(os.path.join(R, "mixes.jsonl"))}
    segs = json.load(open(os.path.join(R, "structures", "segments.json")))
    struct = {}
    for t in segs:
        try:
            struct[t["id"]] = Struct(t)
        except (KeyError, IndexError, ZeroDivisionError):
            pass
    by_mix = collections.defaultdict(list)
    for r in load_jsonl(a.align or os.path.join(R, "alignments_slim.jsonl")):
        if r.get("match_rate", 0) >= MIN_MATCH and r["track_id"] in dur:
            by_mix[r["mix_id"]].append(r)

    T = []  # one dict per transition
    order = []  # per mix sequences for song-order stats
    for mid, rows in by_mix.items():
        rows.sort(key=lambda r: r["mixin_time_mix"])
        g = coarse_genre(mixes.get(mid, {}).get("genres"))
        seq = []
        for r in rows:
            mb = mix_bpm(r)
            tb = fold_bpm(track_bpm(r), mb)
            seq.append((r, mb, tb))
        order.append((g, seq))
        for (ra, mba, tba), (rb, mbb, tbb) in zip(seq, seq[1:]):
            ov_s = ra["mixout_time_mix"] - rb["mixin_time_mix"]
            ov_b = ra["mixout_beat_mix"] - rb["mixin_beat_mix"]
            if ov_s < -30 or ov_b > 512:
                continue
            da, dbb = dur[ra["track_id"]], dur[rb["track_id"]]
            x = {"genre": g, "len_beats": ov_b, "len_s": ov_s,
                 "bpm": mba, "band": band(mba) if mba else "na"}
            if da:
                x["a_out_frac"] = ra["mixout_time_track"] / da
                x["a_start_frac"] = to_track(ra, rb["mixin_time_mix"]) / da
                x["a_tail_s"] = da - ra["mixout_time_track"]
            if dbb:
                x["b_in_frac"] = rb["mixin_time_track"] / dbb
                x["b_full_frac"] = to_track(rb, ra["mixout_time_mix"]) / dbb
            if tba and tbb:
                x["tempo_jump"] = tbb / tba - 1
            if mba and mbb:
                x["played_jump"] = mbb / mba - 1
            sa, sb = struct.get(ra["track_id"]), struct.get(rb["track_id"])
            if sa:
                t0 = to_track(ra, rb["mixin_time_mix"])
                t1 = ra["mixout_time_track"]
                x["a_start_label"] = sa.label_at(t0)
                x["a_out_label"] = sa.label_at(max(0, t1 - 0.05))
                x["a_start_phrase"] = phrase_flags(sa.bar_of(t0))
                x["a_out_phrase"] = phrase_flags(sa.bar_of(t1))
                x["a_out_off_beats"] = sa.nearest_boundary_beats(t1)
                x["a_start_off_beats"] = sa.nearest_boundary_beats(t0)
                x["a_drop_s"] = sa.drop_time(t0, t1)
            if sb:
                u0 = rb["mixin_time_track"]
                u1 = to_track(rb, ra["mixout_time_mix"])
                x["b_in_label"] = sb.label_at(u0)
                x["b_full_label"] = sb.label_at(u1)
                x["b_in_phrase"] = phrase_flags(sb.bar_of(u0))
                x["b_in_off_beats"] = sb.nearest_boundary_beats(u0)
                x["b_full_off_beats"] = sb.nearest_boundary_beats(u1)
                x["b_drop_s"] = sb.drop_time(u0, u1)
            T.append(x)

    def bars(xs):
        return [t["len_beats"] / 4 for t in xs if t["len_beats"] > 0]

    bar_edges = [0, 4, 8, 12, 16, 24, 32, 48, 64, 96, 128]
    out = {"version": 1,
           "source": {"raveform_mixes": len(mixes), "mixes_with_alignments": len(by_mix),
                      "annotated_tracks": len(struct), "transitions": len(T),
                      "min_match_rate": MIN_MATCH,
                      "note": "mix points are DTW estimates (Kim et al. 2020 method); "
                              "keys are not published, so key relation is absent"},
           "flow_label_map": FLOW_LABEL}
    out["length_bars"] = {"all": q(bars(T)), "hist": hist(bars(T), bar_edges),
                          "overlap_frac": round(sum(t["len_beats"] > 0 for t in T) / max(1, len(T)), 4)}
    out["length_bars"]["by_genre"] = {
        g: q(bars([t for t in T if t["genre"] == g]), (0.25, 0.5, 0.75))
        for g in sorted({t["genre"] for t in T})}
    out["length_bars"]["by_bpm_band"] = {
        b: q(bars([t for t in T if t["band"] == b]), (0.25, 0.5, 0.75))
        for b in [f"{lo}-{hi}" for lo, hi in BPM_BANDS]}
    out["length_s"] = q([t["len_s"] for t in T])
    fe = [i / 20 for i in range(21)]
    out["cue"] = {
        "a_start_frac": q([t.get("a_start_frac") for t in T]),
        "a_out_frac": q([t.get("a_out_frac") for t in T]),
        "a_out_frac_hist": hist([t["a_out_frac"] for t in T if "a_out_frac" in t], fe),
        "a_tail_unplayed_s": q([t.get("a_tail_s") for t in T]),
        "b_in_frac": q([t.get("b_in_frac") for t in T]),
        "b_in_frac_hist": hist([t["b_in_frac"] for t in T if "b_in_frac" in t], fe),
        "b_full_frac": q([t.get("b_full_frac") for t in T]),
    }
    lab = {}
    for k in ("a_start_label", "a_out_label", "b_in_label", "b_full_label"):
        lab[k] = frac(collections.Counter(t[k] for t in T if k in t))
    lab["pair_a_start_b_in"] = frac(collections.Counter(
        f"{t['a_start_label']}>{t['b_in_label']}" for t in T
        if "a_start_label" in t and "b_in_label" in t))
    lab["n_a"] = sum("a_out_label" in t for t in T)
    lab["n_b"] = sum("b_in_label" in t for t in T)
    out["sections"] = lab
    ph = {}
    for k in ("a_start_phrase", "a_out_phrase", "b_in_phrase"):
        xs = [t[k] for t in T if k in t]
        ph[k] = {f: round(sum(x[f] for x in xs) / max(1, len(xs)), 4)
                 for f in ("on_bar", "on_4", "on_8", "on_16", "on_32", "near_8", "near_16", "near_32")}
        ph[k]["n"] = len(xs)
    ph["chance"] = {"on_bar": 0.26, "near_8": 0.125, "near_16": 0.0625, "near_32": 0.03125}
    out["phrase"] = ph
    be = [-64, -32, -16, -8, -4, -2, -1, 1, 2, 4, 8, 16, 32, 64]
    out["offset_beats_to_section_boundary"] = {
        k: {"q": q([t.get(k) for t in T]), "hist": hist([t[k] for t in T if k in t], be)}
        for k in ("a_start_off_beats", "a_out_off_beats", "b_in_off_beats", "b_full_off_beats")}
    tj = [t["tempo_jump"] for t in T if "tempo_jump" in t]
    aj = [abs(v) for v in tj]
    pj = [t["played_jump"] for t in T if "played_jump" in t]
    out["tempo_jump"] = {
        "orig_bpm_ratio_minus_1": q(tj), "abs": q(aj),
        "hist": hist(tj, [-1, -0.2, -0.1, -0.06, -0.03, -0.01, 0.01, 0.03, 0.06, 0.1, 0.2, 1]),
        "frac_abs_lt_1pct": round(sum(v < 0.01 for v in aj) / max(1, len(aj)), 4),
        "frac_abs_lt_3pct": round(sum(v < 0.03 for v in aj) / max(1, len(aj)), 4),
        "frac_abs_gt_6pct": round(sum(v > 0.06 for v in aj) / max(1, len(aj)), 4),
        "frac_abs_gt_10pct": round(sum(v > 0.10 for v in aj) / max(1, len(aj)), 4),
        "played_bpm_step": q(pj),
    }
    out["key_relation"] = None
    both = []
    for t in T:
        if "a_drop_s" in t and "b_drop_s" in t and t["len_s"] > 4:
            both.append((min(1.0, t["a_drop_s"] / t["len_s"]), min(1.0, t["b_drop_s"] / t["len_s"])))
    out["energy_overlap"] = {
        "n": len(both),
        "a_drop_frac_of_window": q([x for x, _ in both]),
        "b_drop_frac_of_window": q([y for _, y in both]),
        "both_drop_any": round(sum(x > 0.05 and y > 0.05 for x, y in both) / max(1, len(both)), 4),
        "both_drop_half": round(sum(x > 0.5 and y > 0.5 for x, y in both) / max(1, len(both)), 4),
    }
    # Song order: played tempo drift, position-in-set arcs.
    drift, deciles, played = [], collections.defaultdict(list), []
    set_len = []
    for g, seq in order:
        bs = [mb for _, mb, _ in seq if mb]
        if len(bs) < 5:
            continue
        set_len.append(len(seq))
        med = statistics.median(bs)
        bs = [fold_bpm(b, med) for b in bs]
        drift.extend(b2 / b1 - 1 for b1, b2 in zip(bs, bs[1:]))
        for i, b in enumerate(bs):
            deciles[min(9, int(10 * i / len(bs)))].append(b / med - 1)
        for r, _, _ in seq:
            d = dur.get(r["track_id"])
            if d:
                played.append((r["mixout_time_track"] - r["mixin_time_track"]) / d)
    out["song_order"] = {
        "tracks_per_mix": q(set_len), "played_bpm_step": q(drift),
        "played_bpm_step_abs": q([abs(v) for v in drift]),
        "bpm_vs_set_median_by_decile": [q(deciles[i], (0.25, 0.5, 0.75)) for i in range(10)],
        "frac_of_track_played": q(played),
        "energy_arc": "not derivable without audio; use bpm_vs_set_median_by_decile",
    }
    st = [(s.secs, s.dur) for s in struct.values()]
    cq = out["cue"]
    cue = {"b_in_p50": cq["b_in_frac"]["p50"], "b_full_p50": cq["b_full_frac"]["p50"],
           "a_start_p50": cq["a_start_frac"]["p50"], "a_out_p50": cq["a_out_frac"]["p50"]}
    out["section_stats"] = {"raveform": section_stats(st, "raveform", cue)}
    if a.harmonix:
        out["section_stats"]["harmonix"] = section_stats(harmonix(a.harmonix), "harmonix", cue)
    if a.salami:
        out["section_stats"]["salami"] = section_stats(salami(a.salami), "salami", cue)
    e98 = edm98(a.edm98) if a.edm98 else {}
    if e98:
        out["section_stats"]["edm98"] = section_stats(list(e98.values()), "edm98", cue)
    if a.edmcue:
        out["rekordbox_cues"] = edmcue(a.edmcue, e98)
    if a.mdjcue:
        out["hand_cues"] = mdjcue(a.mdjcue)
    with open(a.out, "w") as f:
        json.dump(out, f, indent=1)
    print(a.out, os.path.getsize(a.out), "transitions", len(T))


if __name__ == "__main__":
    main()
