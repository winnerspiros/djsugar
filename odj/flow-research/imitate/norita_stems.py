"""Mix-only stem lanes round DJ Norita's identified track changes (flow-train/data/reference/{TrR1cND,norita_wolf}.json).

The tracks are known by Shazam title only, so there is no A/B audio to fit: the mix's first 10 minutes are separated
with htdemucs and each of the 4 mix stems' level is read per bar round each change (16 bars before, 16 after), in dB
to the stem's own 90th percentile. These are the sum of both decks' stems, not per deck.
Usage (VM): python norita_stems.py REF.json URL OUT.jsonl
"""
import json
import sys

import numpy as np

import align_core as A
import farm_worker as F
import stemfit as S


def main():
    ref, url, outp = json.load(open(sys.argv[1])), sys.argv[2], sys.argv[3]
    f = F.ytdl(url, f"{F.TMP}/norita", "600M")
    trs = [t for t in ref["transitions"] if 30 <= t["t"] <= 560]   # the first 10 minutes (separation is the cost)
    span = max(t["t"] for t in trs) + 40
    st = S.separate(f, 0, span)
    lv = {s: S.db(x.sum(1) + 1e-12) for s, x in st.items()}
    lv = {s: np.maximum(v - np.percentile(v, 90), -60) for s, v in lv.items()}
    out = open(outp, "w")
    for t in trs:
        bar_s = 4 * 60 / (t.get("bpm_in") or 120)
        rec = dict(key=f"{ref['id']}_{int(t['t'])}", src="norita", t=t["t"], bar_s=round(bar_s, 4),
                   **{k: t.get(k) for k in ("out", "inn", "bpm_out", "bpm_in", "tempo_jump_pct", "key_out", "key_in",
                                             "key_rel", "energy_jump_db")})
        for s, v in lv.items():
            pts = []
            for b in range(-16, 16):
                a, c = int((t["t"] + b * bar_s) * A.FPS), int((t["t"] + (b + 1) * bar_s) * A.FPS)
                pts.append(int(round(float(np.median(v[a:c])))) if 0 <= a < c <= len(v) else None)
            rec[f"mix_{s}"] = pts
        out.write(json.dumps(rec) + "\n")


if __name__ == "__main__":
    main()
