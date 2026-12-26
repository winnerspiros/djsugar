"""Build flow-train/data/seam_moves.json: one compact row per real seam for the Flow planner.

Sources: stemfit.py rows (Greek, A/B stems), norita_stems.py rows (mix stems only), res/models/flow_seams.tsv (djmix
metadata, no audio: no lanes). Columnar per source so the file stays small; lanes are per-bar integer points from bar
`t0` (relative to B's on), dB to the deck's own level (fader/EQ 0 = full, -80 = off; stems -60 = off).
Usage: python -I seam_moves.py OUT.json STEMFIT.jsonl... --norita NORITA.jsonl... --band greek_refit.jsonl --djmix flow_seams.tsv --check CHECK.json
"""
import json
import sys


def band_lanes(b, t0):
    """Refit's monotone fader + EQ curves (one point a bar from curve_t0_bars), resampled to start at t0."""
    c = b.get("curve") or {}
    off = int(round(t0 - b.get("curve_t0_bars", t0)))
    out = {}
    for k, v in c.items():
        v = [int(round(x)) for x in v]
        out[k] = v[max(0, -off):] if off <= 0 else [v[0]] * off + v
    # the fader is the loudest band of the deck (the EQ curves are each band's monotone gain)
    for s in "ab":
        bands = [out.get(f"{n}_{s}") for n in ("low", "mid", "high")]
        if all(bands):
            out[f"fader_{s}"] = [max(x) for x in zip(*bands)]
    return out


def greek(rows):
    out = []
    for r in rows:
        if "err" in r:
            continue
        b = r.get("band", {}); t0 = r["stem_t0_bars"]
        nb = len(next(iter(r["stems"].values())))
        lanes = {**band_lanes(b, t0), **r["stems"]}
        lanes = {k: v[:nb] for k, v in lanes.items()}
        on = lambda lo, n: [1 if lo <= i + t0 < lo + n else 0 for i in range(nb)]  # noqa: E731
        lanes["filter"] = [0] * nb
        if b.get("filter_a") or b.get("filter_b"):
            lanes["filter"] = [1 if i + t0 < 0 else 2 for i in range(nb)] if b.get("filter_a") and b.get("filter_b") else \
                [1] * nb if b.get("filter_a") else [2] * nb  # 1 = on A, 2 = on B, over the seam (span not localised)
        a_off_bar = (b["a_off"] - b["b_on"]) / r["bar_s"] if "a_off" in b else None
        lanes["echo"] = on(round(a_off_bar), 4) if b.get("tail") and a_off_bar is not None else [0] * nb
        lanes["loop"] = [0] * nb  # loop_bars counts hits, not where: kept as a scalar
        lanes["teaser"] = [0] * nb
        if r.get("teaser_stem") or b.get("teaser"):
            lanes["teaser"] = [1 if i + t0 < 0 else 0 for i in range(nb)]
        fa, fb = r["fa"], r["fb"]
        out.append(dict(
            key=r["key"], src="greek", bar_s=round(r["bar_s"], 4), t0=t0, n=nb,
            tempo=round(r["rb"] / r["ra"], 4), key_rel=r["key_rel"], key_a=fa["key"], key_b=fb["key"],
            e_a=fa["e_db"], e_b=fb["e_db"], vox_a=fa["vox"], vox_b=fb["vox"],
            seg_a="outro" if r.get("a_len") and (b.get("a_off", 0) - r["a_t0"]) * r["ra"] > 0.85 * r["a_len"] else "body",
            seg_b="intro" if (b.get("b_on", 0) - r["b_t0"]) * r["rb"] < 0.15 * (r.get("b_len") or 1e9) else "body",
            cue_out=round(a_off_bar, 1) if a_off_bar is not None else None, cue_in=0.0, ov=b.get("ov"),
            swap=b.get("swap"), drum_swap=r["drum_swap"], bass_swap=r["bass_swap"], swap_split=r["swap_split"],
            acap=r["acap"], stem_drop=r["stem_drop"], teaser=bool(r.get("teaser_stem") or b.get("teaser")),
            tail=b.get("tail"), loop_bars=b.get("loop_bars"), filter_a=b.get("filter_a"), filter_b=b.get("filter_b"),
            r2=b.get("r2"), stem_r2=r["stem_r2"], vox_clash_bars=r["vox_clash_bars"], lanes=lanes))
    return out


def band_only(rows, have):
    """refit.py rows (greek_refit.jsonl) with no stem fit yet: band lanes and effect labels only."""
    out = []
    for b in rows:
        if b["key"] in have or "curve" not in b:
            continue
        t0 = b.get("curve_t0_bars", -16); lanes = band_lanes(b, t0); nb = len(next(iter(lanes.values())))
        fa, fb = any(b.get("filter_a") or []), any(b.get("filter_b") or [])
        lanes["filter"] = [1 if fa and (i + t0 < 0 or not fb) else 2 if fb else 0 for i in range(nb)]
        lanes["echo"] = [1 if b.get("tail") and b["ov"] <= i + t0 < b["ov"] + 4 else 0 for i in range(nb)]
        lanes["teaser"] = [1 if b.get("teaser") and i + t0 < 0 else 0 for i in range(nb)]
        out.append(dict(key=b["key"], src="greek", t0=t0, n=nb, cue_out=b.get("ov"), cue_in=0.0, ov=b.get("ov"),
                        swap=b.get("swap"), teaser=bool(b.get("teaser")), tail=b.get("tail"),
                        loop_bars=b.get("loop_bars"), filter_a=fa, filter_b=fb, r2=b.get("r2"), stem_r2=None,
                        lanes=lanes))
    return out


def norita(rows):
    out = []
    for r in rows:
        lanes = {k: v for k, v in r.items() if k.startswith("mix_")}
        out.append(dict(key=r["key"], src="norita", bar_s=r["bar_s"], t0=-16, n=32,
                        tempo=round((r["bpm_in"] or 1) / (r["bpm_out"] or 1), 4), key_rel=r["key_rel"],
                        key_a=r["key_out"], key_b=r["key_in"], e_jump=r["energy_jump_db"], cue_in=0.0, lanes=lanes))
    return out


def djmix(path):
    cols = {"ov": [], "a_out": [], "b_in": [], "key": [], "stall": []}
    with open(path) as f:
        head = f.readline().split()
        for line in f:
            for k, v in zip(head, line.split()):
                cols[k].append(float(v) if k != "key" else int(v))
    return cols


def main():
    a = sys.argv[1:]; outp = a.pop(0); mode = "stem"; srcs = {"stem": [], "norita": [], "djmix": [], "check": [], "band": []}
    for x in a:
        if x.startswith("--"):
            mode = x[2:]
        else:
            srcs[mode].append(x)
    st = [json.loads(line) for p in srcs["stem"] for line in open(p)]
    seen = set(); st = [r for r in st if not (r["key"] in seen or seen.add(r["key"]))]
    no = [json.loads(line) for p in srcs["norita"] for line in open(p)]
    bo = band_only([json.loads(line) for p in srcs["band"] for line in open(p)], seen)
    doc = dict(
        version=1,
        lanes="per bar from t0 (bars from B on). fader_*/low_*/mid_*/high_*: dB, monotone (A falls, B rises), -80 off. "
              "drums/bass/other/vocals_{a,b}: stem gain dB to the deck's own level, -60 off. filter: 0 none, 1 on A, 2 on B. "
              "echo/teaser: 0/1. norita mix_*: the mix's stems (both decks summed) in dB to the stem's 90th percentile.",
        seams=greek(st) + bo + norita(no),
        djmix=djmix(srcs["djmix"][0]) if srcs["djmix"] else None,
        djmix_cols="ov bars (audible overlap from cue points), a_out/b_in: cue share of the track, key: semitone change, "
                   "stall: loop share of B's warp; no audio, so no lanes",
        check=json.load(open(srcs["check"][0])) if srcs["check"] else None)
    json.dump(doc, open(outp, "w"), separators=(",", ":"), ensure_ascii=False)


if __name__ == "__main__":
    main()
