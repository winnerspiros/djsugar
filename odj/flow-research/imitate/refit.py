"""Refit real seams with a free on/off span per deck (the Greek and farm fits fixed the spans; see IMITATE_NOTES.md).

Per seam it re-downloads the mix and both tracks, keeps the located start t0 and rate r, and fits per half-bar window
and band  |mix|^2 ~ gA^2 |A(tau_A)|^2 + gB^2 |B(tau_B)|^2  by NNLS with both decks offered across the whole window
(the margins included), so neither deck is forced on or off. Then, after Kim, Yang and Nam (DAFx 2022), each deck's
fader and 3-band EQ are read as monotone curves (A falls, B rises: isotonic regression weighted by the window's
energy), and what the monotone curves cannot explain is kept as labels:
  ov        audible overlap in bars: A's last window within 20 dB of its peak minus B's first, from the monotone fader
  swap      bar where B's low band passes A's (the bass swap), relative to B's on time
  teaser    B is on for >= 1 bar, then off for >= 2 bars, before its main entry
  filter_a/b  one band of a deck falls >= 12 dB below the deck's mean while the others hold (a high- or low-pass)
  tail      mix energy after A's off that the model leaves unexplained and that decays (an echo or reverb out)
  loop      the mix repeats at a 1/4, 1/2 or 1 bar lag while the tracks do not (a loop or roll)
Usage (VM): python refit.py IN.json SHARD NSHARDS OUT.jsonl   (IN rows: mix_id, a_id, b_id, a_t0, b_t0, ra, rb, bar_s)
"""
import json
import os
import sys
import zlib

import numpy as np
from scipy.optimize import nnls

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import align_core as A  # noqa: E402
import farm_worker as F  # noqa: E402


def iso(y, w, up):
    """Weighted isotonic regression (pool adjacent violators), non-decreasing if up else non-increasing."""
    y = np.asarray(y, float) if up else -np.asarray(y, float)
    v, ww, n = [], [], []
    for yi, wi in zip(y, np.maximum(w, 1e-9)):
        v.append(yi); ww.append(wi); n.append(1)
        while len(v) > 1 and v[-2] > v[-1]:
            t = ww[-2] + ww[-1]
            v[-2] = (v[-2] * ww[-2] + v[-1] * ww[-1]) / t; ww[-2] = t; n[-2] += n[-1]
            v.pop(); ww.pop(); n.pop()
    out = np.repeat(v, n)
    return out if up else -out


def fit(Pm, ta, tb, lo, hi, bar_s):
    """Free-span NNLS per half-bar window and band. Returns times, gains [2,3,T] dB, mix power [3,T], residual [3,T]."""
    W = max(4, int(bar_s / 2 * A.FPS)); a0, a1 = int(lo * A.FPS), int(hi * A.FPS)
    mixb = A.band_rows(Pm[a0:a1]); refs = [A.band_rows(t["P"], t["r"], True) for t in (ta, tb)]
    T = (a1 - a0) // W; g = np.full((2, 3, T), -80.0); pw = np.zeros((3, T)); res = np.zeros((3, T))
    for k in range(T):
        w0 = k * W; fr = np.arange(a0 + w0, a0 + w0 + W) / A.FPS
        for bi, band in enumerate(A.BANDS):
            y = mixb[band][w0:w0 + W].ravel(); cols, who = [], []
            for d, t in enumerate((ta, tb)):
                tau = ((fr - t["t0"]) * t["r"] * A.FPS).astype(int)
                if (tau < 0).all() or (tau >= len(refs[d][band])).all():
                    continue
                x = refs[d][band][np.clip(tau, 0, len(refs[d][band]) - 1)]
                x[(tau < 0) | (tau >= len(refs[d][band]))] = 0
                cols.append(x.ravel()); who.append(d)
            pw[bi, k] = y.sum()
            if not cols or not y.any():
                continue
            M = np.stack(cols, 1); sc = M.max(0) + 1e-12; ys = y.max()
            c, rn = nnls(M / sc, y / ys)
            res[bi, k] = rn ** 2 / ((y / ys) ** 2).sum()
            for d, ci in zip(who, c * ys / sc):
                g[d, bi, k] = 10 * np.log10(ci + 1e-8)
    return (lo + (np.arange(T) + 0.5) * W / A.FPS), np.maximum(g, -80), pw, res


def runs(on):
    out, s = [], None
    for i, x in enumerate(list(on) + [False]):
        if x and s is None: s = i
        if not x and s is not None: out.append((s, i)); s = None
    return out


def labels(ts, g, pw, res, bar_s, Pm, lo, hi):
    hb = 2  # windows per bar
    wt = pw.sum(0) + 1e-12
    tot = 10 * np.log10(np.sum(10 ** (g / 10), 1) / 3 + 1e-12)  # [2,T] deck level
    mono = np.stack([iso(tot[0], wt, False), iso(tot[1], wt, True)])
    eq = np.stack([[iso(g[d, b], pw[b] + 1e-12, d == 1) for b in range(3)] for d in range(2)])
    on = mono > mono.max(1, keepdims=True) - 20
    ia, ib = np.where(on[0])[0], np.where(on[1])[0]
    if not len(ia) or not len(ib):
        return None
    a_off, b_on = ts[ia[-1]], ts[ib[0]]
    out = dict(ov=round((a_off - b_on) / bar_s, 2), a_off=round(a_off, 2), b_on=round(b_on, 2),
               r2=round(float(1 - np.average(res, weights=pw + 1e-12)), 3),
               mono_err_db=round(float(np.average(np.abs(tot - mono), weights=np.stack([wt, wt]))), 2))
    d = eq[1, 0] - eq[0, 0]; sw = np.where(d >= 0)[0]
    out["swap"] = round((ts[sw[0]] - b_on) / bar_s, 2) if len(sw) else None
    # fader and EQ curves on a bar grid relative to B's on time, for the app's lanes
    out["curve"] = {f"{n}_{s}": [round(float(v), 1) for v in eq[d, b][::hb]]
                    for d, s in ((0, "a"), (1, "b")) for b, n in enumerate(A.BANDS)}
    out["curve_t0_bars"] = round((ts[0] - b_on) / bar_s, 2)
    # teaser: B's raw level on >= 1 bar, off >= 2 bars, then its main run
    rb = runs(tot[1] > tot[1].max() - 12)
    out["teaser"] = bool(len(rb) >= 2 and rb[0][1] - rb[0][0] >= hb and rb[1][0] - rb[0][1] >= 2 * hb)
    # a filter: one band of a deck >= 12 dB under the deck's mean while it is on, for >= 1 bar
    for dk, s in ((0, "a"), (1, "b")):
        m = on[dk]; dev = g[dk] - g[dk].mean(0, keepdims=True)
        hit = [(n, r) for b, n in enumerate(A.BANDS) for r in runs(m & (dev[b] < -12)) if r[1] - r[0] >= hb]
        out[f"filter_{s}"] = sorted({n for n, _ in hit})
    # an echo or reverb out: after A's off, unexplained residual over 2 bars that decays
    k = ia[-1] + 1; tail = res.mean(0)[k:k + 4 * hb]
    out["tail"] = bool(len(tail) >= 2 * hb and tail[:hb].mean() > 0.35 and tail[-hb:].mean() < tail[:hb].mean())
    # a loop or roll: the mix's onset envelope repeats at 1/4, 1/2 or 1 bar where the model is poor
    a0, a1 = int(lo * A.FPS), int(hi * A.FPS)
    o = np.maximum(np.diff(np.log(Pm[a0:a1] + 1e-10), axis=0), 0).mean(1)
    L = int(bar_s * A.FPS); hits = 0
    for j in range(0, len(o) - 2 * L, L):
        seg = o[j:j + 2 * L] - o[j:j + 2 * L].mean()
        for lag in (L // 4, L // 2, L):
            c = np.dot(seg[:-lag], seg[lag:]) / (np.linalg.norm(seg[:-lag]) * np.linalg.norm(seg[lag:]) + 1e-9)
            if c > 0.9: hits += 1; break
    out["loop_bars"] = hits
    return out


def main():
    rows = json.load(open(sys.argv[1])); sh, nsh, outp = int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
    rows = [r for r in rows if zlib.crc32(r["mix_id"].encode()) % nsh == sh]
    done = {json.loads(x)["key"] for x in open(outp)} if os.path.exists(outp) else set()
    out = open(outp, "a"); cache = {}
    for mid in sorted({r["mix_id"] for r in rows}):
        f = F.ytdl(f"https://www.youtube.com/watch?v={mid}", f"{F.TMP}/m_{mid}", "600M")
        if not f:
            print(json.dumps(dict(mix=mid, err="no_mix")), flush=True); continue
        Pm = A.stft_pow(A.decode(f)); os.remove(f)
        for r in (r for r in rows if r["mix_id"] == mid):
            key = f"{mid}_{r['a_id']}_{r['b_id']}"
            if key in done: continue
            for v in (r["a_id"], r["b_id"]):
                if v not in cache: cache[v] = F.track_P(v)
            if cache[r["a_id"]] is None or cache[r["b_id"]] is None:
                out.write(json.dumps(dict(key=key, err="no_track")) + "\n"); continue
            ta = dict(P=cache[r["a_id"]], t0=r["a_t0"], r=r["ra"]); tb = dict(P=cache[r["b_id"]], t0=r["b_t0"], r=r["rb"])
            bar_s = r["bar_s"]; a_end = ta["t0"] + len(ta["P"]) / A.FPS / ta["r"]
            # a window round both decks' joint span, 16 bars either side, capped at 96 bars round the old seam
            lo, hi = max(0.0, tb["t0"] - 16 * bar_s), min(len(Pm) / A.FPS, a_end + 16 * bar_s)
            if hi - lo > 96 * bar_s:
                c = (r["a_out_mix"] + r["b_in_mix"]) / 2; lo, hi = max(0.0, c - 48 * bar_s), min(len(Pm) / A.FPS, c + 48 * bar_s)
            try:
                lab = labels(*fit(Pm, ta, tb, lo, hi, bar_s), bar_s, Pm, lo, hi)
            except Exception as e:  # noqa: BLE001
                lab = dict(err=repr(e)[:200])
            out.write(json.dumps(dict(key=key, old_ov=r["overlap_bars"], old_r2=r["fit_r2"], **(lab or dict(err="no_on")))) + "\n")
            out.flush()
        cache.clear()
        print(json.dumps(dict(mix=mid, ok=True)), flush=True)


if __name__ == "__main__":
    main()
