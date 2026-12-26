"""Per-stem refit of real seams: the mix as the sum of 8 stem tracks (htdemucs on both decks), one smooth gain per stem.

Per seam it re-downloads the mix and both tracks (the located t0 and rate r from refit_in.json), crops each track to
the part the seam window plays, separates the crop with htdemucs on the CPU (drums, bass, other, vocals) and fits per
half-bar window, over 24 log bands and the window's frames,
    |mix|^2 ~ sum_{deck, stem} g[deck, stem, t] |stem(tau_deck(t))|^2,   g >= 0,
jointly over all windows with a total-variation penalty on each gain curve (ADMM; the TV prox is Condat's direct
algorithm, then the clip to g >= 0, which is exact in 1-D), so the curves are non-negative and change rarely.
refit.py's band fit (monotone fader + 3-band EQ per deck, filter, tail and loop labels) runs on the same seam.
Stem labels read from the gain curves (dB to the deck's own level, on = within 15 dB):
  acap      one deck's vocals on, its drums and bass off, under the other deck's instrumental (its vocals off), >= 2 bars
  drum_swap / bass_swap   bar where B's drums (bass) stem passes A's, relative to B's on time; swap_split if >= 2 bars apart
  stem_drop a stem of a deck goes >= 15 dB under its own on level for >= 1 bar and comes back, while the deck plays
  teaser    any of B's stems on >= 1 bar, off >= 2 bars, then its main entry
Check seams (CHECK=1 rows) also separate the mix crop and write a PNG (log spectrogram, lanes, labels) plus proxies:
the mix's own stems over each labelled span, and the residual's onset autocorrelation at 1/4, 1/2 and 1 bar lags.
Usage (VM): python stemfit.py IN.json SHARD NSHARDS OUT.jsonl [PNGDIR]
"""
import json
import os
import subprocess
import sys
import zlib

import numpy as np
from scipy.signal import resample_poly

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import align_core as A  # noqa: E402
import farm_worker as F  # noqa: E402
import refit as R  # noqa: E402

STEMS = ("drums", "bass", "other", "vocals")
NB = 24
EDGES = np.geomspace(30, 5000, NB + 1)
BIDX = [np.where((A.FREQS >= EDGES[i]) & (A.FREQS < EDGES[i + 1]))[0] for i in range(NB)]
_MODEL = None


def logbands(P):
    return np.stack([P[:, i].sum(1) if len(i) else np.zeros(len(P)) for i in BIDX], 1)  # [frames, NB]


def separate(path, ss, t):
    """htdemucs on [ss, ss+t] of a file: dict stem -> power spectrogram at align_core's grid."""
    global _MODEL
    import torch
    from demucs.apply import apply_model
    from demucs.pretrained import get_model
    if _MODEL is None:
        torch.set_num_threads(int(os.environ.get("THREADS", "4")))
        _MODEL = get_model("htdemucs"); _MODEL.eval()
    raw = subprocess.run(["ffmpeg", "-v", "quiet", "-ss", f"{ss:.3f}", "-t", f"{t:.3f}", "-i", path, "-f", "f32le",
                          "-ac", "2", "-ar", "44100", "-"], capture_output=True).stdout
    x = np.frombuffer(raw, np.float32).reshape(-1, 2).T.copy()
    if x.shape[1] < 44100:
        return None
    with torch.no_grad():
        y = apply_model(_MODEL, torch.from_numpy(x)[None], shifts=0, overlap=0.1, split=True, progress=False)[0]
    out = {}
    for i, s in enumerate(_MODEL.sources):
        mono = y[i].mean(0).numpy()
        out[s] = A.stft_pow(resample_poly(mono, 1, 4).astype(np.float32))
    return out


def tv_rows(Y, lam, P=None, iters=60):
    """TV prox per row, argmin 0.5||x-y||^2 + lam sum|x_i - x_{i-1}|, by the dual projected gradient (Chambolle).
    Returns x and the dual (warm start for the next call)."""
    P = np.zeros((Y.shape[0], Y.shape[1] - 1)) if P is None else P
    for _ in range(iters):
        X = Y.copy(); X[:, :-1] += P; X[:, 1:] -= P       # x = y - D^T p, with (Dx)_i = x_{i+1} - x_i
        P = np.clip(P + 0.25 * np.diff(X, axis=1), -lam, lam)
    X = Y.copy(); X[:, :-1] += P; X[:, 1:] -= P
    return X, P


def stem_cols(stems, t, fr, n):
    """Columns [frames*NB] of a deck's stems at mix frames fr; None where the deck is outside its crop."""
    tau = ((fr - t["c0"]) * t["r"] * A.FPS).astype(int)
    if (tau < 0).all() or (tau >= n).all():
        return None
    bad = (tau < 0) | (tau >= n); tau = np.clip(tau, 0, n - 1)
    out = []
    for s in STEMS:
        x = stems[s][tau].copy(); x[bad] = 0; out.append(x.ravel())
    return out


def fit_stems(mixL, decks, lo, bar_s, lam=0.04, rho=1.0, iters=400):
    """Joint NNLS + TV over half-bar windows. Returns times, gains [8,T] (linear power), per-window R^2 [T]."""
    W = max(4, int(bar_s / 2 * A.FPS)); T = len(mixL) // W
    AA = np.zeros((T, 8, 8)); bb = np.zeros((T, 8)); yy = np.zeros(T); ok = np.zeros((T, 8), bool)
    for k in range(T):
        fr = lo + (k * W + np.arange(W)) / A.FPS
        y = mixL[k * W:(k + 1) * W].ravel(); ny = np.linalg.norm(y) + 1e-12
        X = np.zeros((len(y), 8))
        for d, (st, t) in enumerate(decks):
            c = stem_cols(st, t, fr, t["n"])
            if c is None:
                continue
            for j, col in enumerate(c):
                X[:, 4 * d + j] = col * t["sc"]; ok[k, 4 * d + j] = col.any()
        y, X = y / ny, X / ny
        AA[k] = X.T @ X; bb[k] = X.T @ y; yy[k] = y @ y
    g = np.zeros((8, T)); z = np.zeros((8, T)); u = np.zeros((8, T)); P = None
    inv = np.linalg.inv(AA + rho * np.eye(8)[None])
    for _ in range(iters):
        g = np.einsum("kij,kj->ik", inv, bb + rho * (z - u).T)
        z, P = tv_rows(g + u, lam / rho, P)
        z = np.maximum(z, 0); z[~ok.T] = 0
        u += g - z
    r2 = np.array([1 - (yy[k] - 2 * bb[k] @ z[:, k] + z[:, k] @ AA[k] @ z[:, k]) / max(yy[k], 1e-12) for k in range(T)])
    return lo + (np.arange(T) + 0.5) * W / A.FPS, z, r2, W


def db(x):
    return 10 * np.log10(np.maximum(x, 1e-8))


def stem_labels(ts, g, bar_s, b_on):
    """dB-to-deck-level curves and the stem labels."""
    G = db(g).reshape(2, 4, -1)
    ref = np.array([np.percentile(np.median(G[d], 0), 90) for d in range(2)])
    G = np.maximum(G - ref[:, None, None], -60)
    on = G > -15; hb = 2; out = {}
    deck_on = on.any(1)
    # acapella over instrumental
    acap = []
    for x, y in ((0, 1), (1, 0)):
        m = on[x, 3] & ~on[x, 0] & ~on[x, 1] & ~on[y, 3] & (on[y, 0] | on[y, 1])
        for r in R.runs(m):
            if r[1] - r[0] >= 2 * hb:
                acap.append(dict(vox="ab"[x], bar=round((ts[r[0]] - b_on) / bar_s, 1), bars=(r[1] - r[0]) / hb))
    out["acap"] = acap
    for j, n in ((0, "drum_swap"), (1, "bass_swap")):
        d = G[1, j] - G[0, j]; both = deck_on[0] & deck_on[1]
        sw = [i for i in range(1, len(d)) if d[i] >= 0 > d[i - 1] and (both[i] or both[i - 1])]
        out[n] = round((ts[sw[0]] - b_on) / bar_s, 1) if sw else None
    out["swap_split"] = bool(out["drum_swap"] is not None and out["bass_swap"] is not None
                             and abs(out["drum_swap"] - out["bass_swap"]) >= 2)
    drops = []
    for d in range(2):
        for j, s in enumerate(STEMS):
            lvl = np.median(G[d, j][deck_on[d]]) if deck_on[d].any() else -60
            if lvl < -15:
                continue
            m = deck_on[d] & (G[d, j] < lvl - 15)
            for r in R.runs(m):
                if r[1] - r[0] >= hb and r[0] > 0 and r[1] < len(m) and deck_on[d][r[0] - 1] and deck_on[d][min(r[1], len(m) - 1)]:
                    drops.append(dict(deck="ab"[d], stem=s, bar=round((ts[r[0]] - b_on) / bar_s, 1), bars=(r[1] - r[0]) / hb))
    out["stem_drop"] = drops
    rb = R.runs(on[1].any(0))
    out["teaser_stem"] = bool(len(rb) >= 2 and rb[0][1] - rb[0][0] >= hb and rb[1][0] - rb[0][1] >= 2 * hb)
    out["vox_clash_bars"] = float((on[0, 3] & on[1, 3]).sum() / hb)
    return G, out


_FM = (A.FREQS > 60) & (A.FREQS < 2000)
_PC = np.round(12 * np.log2(A.FREQS[_FM] / 440)).astype(int) % 12


def chroma(P):
    """Pitch-class energy per frame [frames, 12] (bin 0 = A)."""
    M = np.zeros((_FM.sum(), 12)); M[np.arange(len(_PC)), _PC] = 1
    return P[:, _FM] @ M


def pair_feats(stems, t, seg_lo, seg_hi):
    """Vocal share, energy (dB), key (Krumhansl on the 'other'+'bass' stems' chroma) over a deck's track span."""
    a, b = int(max(0, seg_lo) * A.FPS), int(max(0, seg_hi) * A.FPS)
    tot = sum(stems[s][a:b].sum() for s in STEMS) + 1e-12
    ch = t["chroma"][a:b].sum(0)
    maj = np.array([6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88])
    mnr = np.array([6.33, 2.68, 3.52, 5.38, 2.6, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17])
    sc = [(np.corrcoef(ch, np.roll(p, k))[0, 1], k, q) for q, p in ((0, maj), (1, mnr)) for k in range(12)]
    _, k, q = max(sc)
    return dict(vox=round(float(stems["vocals"][a:b].sum() / tot), 3), e_db=round(float(db(tot / max(1, b - a))), 1),
                key=int((k + 3) % 12 + 12 * q))  # 0..11 major from A, 12..23 minor from A


def key_rel(ka, kb):
    """same, fifth, relative, clash (a,b in 0..23, A-based pitch class + 12 if minor)."""
    pa, ma, pb, mb = ka % 12, ka // 12, kb % 12, kb // 12
    if ka == kb:
        return "same"
    if ma == mb and (pb - pa) % 12 in (5, 7):
        return "fifth"
    if ma != mb and ((ma == 0 and (pa - 3) % 12 == pb) or (ma == 1 and (pa + 3) % 12 == pb)):
        return "relative"
    return "clash"


def proxies(mixst, lo, ts, bar_s, b_on, lab, Pm_win):
    """Independent proxies on the mix's own stems for a check seam."""
    L = len(Pm_win); per = {s: db(mixst[s][:L].sum(1) + 1e-12) for s in STEMS}
    W = int(bar_s / 2 * A.FPS)
    def lvl(s, b0, b1):
        a = int((b_on + b0 * bar_s - lo) * A.FPS); c = int((b_on + b1 * bar_s - lo) * A.FPS)
        a, c = max(0, a), min(L, c)
        return float(np.median(per[s][a:c])) if c > a else None
    ref = {s: float(np.percentile(per[s], 90)) for s in STEMS}
    out = {"stem_drop": [], "acap": []}
    for d in lab["stem_drop"]:
        v = lvl(d["stem"], d["bar"], d["bar"] + d["bars"]); w = lvl(d["stem"], d["bar"] - 2, d["bar"])
        out["stem_drop"].append(None if v is None or w is None else round(w - v, 1))
    for a in lab["acap"]:
        v = lvl("vocals", a["bar"], a["bar"] + a["bars"]); dd = lvl("drums", a["bar"], a["bar"] + a["bars"])
        out["acap"].append(None if v is None else dict(vox=round(v - ref["vocals"], 1), drums=round(dd - ref["drums"], 1)))
    o = np.maximum(np.diff(np.log(Pm_win + 1e-10), axis=0), 0).mean(1)
    Lb = int(bar_s * A.FPS); ac = {}
    for lag, nm in ((Lb // 4, "q"), (Lb // 2, "h"), (Lb, "1")):
        x = o - o.mean(); ac[nm] = round(float(np.dot(x[:-lag], x[lag:]) / (np.linalg.norm(x[:-lag]) * np.linalg.norm(x[lag:]) + 1e-9)), 3)
    out["onset_ac"] = ac
    return out


def png(path, Pm_win, lo, bar_s, b_on, ts, G, band, lab):
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    fig, ax = plt.subplots(4, 1, figsize=(14, 11), sharex=True, gridspec_kw=dict(height_ratios=[3, 2, 2, 1.4]))
    S = db(logbands(Pm_win).T + 1e-10); xb = (lo + np.arange(Pm_win.shape[0]) / A.FPS - b_on) / bar_s
    ax[0].pcolormesh(xb, EDGES[:-1], S, shading="auto", vmin=np.percentile(S, 20), vmax=S.max()); ax[0].set_yscale("log")
    ax[0].set_title(path.split("/")[-1]); xt = (ts - b_on) / bar_s
    for d, nm in ((0, "A"), (1, "B")):
        for j, s in enumerate(STEMS):
            ax[1 + d].plot(xt, G[d, j], label=f"{nm} {s}")
        ax[1 + d].set_ylim(-62, 8); ax[1 + d].legend(loc="lower left", fontsize=7, ncol=4); ax[1 + d].grid(alpha=.3)
    for k, v in band.get("curve", {}).items():
        x0 = band["curve_t0_bars"]; ax[3].plot(x0 + np.arange(len(v)), v, label=k)
    ax[3].legend(fontsize=6, ncol=6); ax[3].set_ylim(-82, 10); ax[3].set_xlabel("bars from B on")
    for a in lab["acap"]:
        ax[1].axvspan(a["bar"], a["bar"] + a["bars"], color="y", alpha=.3)
    for d in lab["stem_drop"]:
        ax[1 if d["deck"] == "a" else 2].axvspan(d["bar"], d["bar"] + d["bars"], color="r", alpha=.15)
    for n, c in (("drum_swap", "k"), ("bass_swap", "m")):
        if lab[n] is not None:
            for a_ in ax: a_.axvline(lab[n], color=c, ls="--", lw=.8)
    txt = {k: band.get(k) for k in ("teaser", "tail", "loop_bars", "filter_a", "filter_b", "ov")}
    fig.text(0.01, 0.005, json.dumps(txt) + " acap=%d drops=%d" % (len(lab["acap"]), len(lab["stem_drop"])), fontsize=8)
    fig.tight_layout(); fig.savefig(path, dpi=70); plt.close(fig)


def main():
    rows = json.load(open(sys.argv[1])); sh, nsh, outp = int(sys.argv[2]), int(sys.argv[3]), sys.argv[4]
    pngd = sys.argv[5] if len(sys.argv) > 5 else None
    rows = [r for r in rows if zlib.crc32(r["mix_id"].encode()) % nsh == sh]
    done = {json.loads(x)["key"] for x in open(outp)} if os.path.exists(outp) else set()
    out = open(outp, "a"); files = {}
    for mid in sorted({r["mix_id"] for r in rows}, key=lambda m: -sum(r.get("check", 0) for r in rows if r["mix_id"] == m)):
        todo = [r for r in rows if r["mix_id"] == mid and f"{mid}_{r['a_id']}_{r['b_id']}" not in done]
        if not todo:
            continue
        mf = F.ytdl(f"https://www.youtube.com/watch?v={mid}", f"{F.TMP}/m_{mid}", "600M")
        if not mf:
            print(json.dumps(dict(mix=mid, err="no_mix")), flush=True); continue
        Pm = A.stft_pow(A.decode(mf))
        for r in sorted(todo, key=lambda r: -r.get("check", 0)):
            key = f"{mid}_{r['a_id']}_{r['b_id']}"
            try:
                for v in (r["a_id"], r["b_id"]):
                    if v not in files:
                        files[v] = F.ytdl(f"https://www.youtube.com/watch?v={v}", f"{F.TMP}/t_{v}", "60M")
                if not files[r["a_id"]] or not files[r["b_id"]]:
                    out.write(json.dumps(dict(key=key, err="no_track")) + "\n"); out.flush(); continue
                bar_s = r["bar_s"]
                PA, PB = (A.stft_pow(A.decode(files[v])) for v in (r["a_id"], r["b_id"]))
                ta = dict(P=PA, t0=r["a_t0"], r=r["ra"]); tb = dict(P=PB, t0=r["b_t0"], r=r["rb"])
                # window: the old seam's span with 8 bars either side, at most 40 bars (separation is the cost:
                # htdemucs runs near real time on 2 arm cores)
                c0, c1 = min(r["b_in_mix"], r["a_out_mix"]), max(r["b_in_mix"], r["a_out_mix"])
                lo, hi = max(0.0, c0 - 8 * bar_s), min(len(Pm) / A.FPS, c1 + 8 * bar_s)
                if hi - lo > 40 * bar_s:
                    c = (c0 + c1) / 2; lo, hi = max(0.0, c - 20 * bar_s), min(len(Pm) / A.FPS, c + 20 * bar_s)
                band = R.labels(*R.fit(Pm, ta, tb, lo, hi, bar_s), bar_s, Pm, lo, hi) or {}
                decks = []; feats = {}
                for nm, t, v in (("a", ta, r["a_id"]), ("b", tb, r["b_id"])):
                    s0 = max(0.0, (lo - t["t0"]) * t["r"]); s1 = min(len(t["P"]) / A.FPS, (hi - t["t0"]) * t["r"])
                    st = separate(files[v], s0, s1 - s0) if s1 - s0 > 2 else None
                    if st is None:
                        raise RuntimeError("no_overlap_" + nm)
                    n = min(len(x) for x in st.values())
                    t2 = dict(t0=t["t0"], r=t["r"], c0=t["t0"] + s0 / t["r"], n=n, chroma=chroma(st["other"][:n] + st["bass"][:n]))
                    st = {s: logbands(x[:n]) for s, x in st.items()}
                    # one scale per deck so a gain of 1 is the stems' native level in the mix's units
                    tot = sum(st.values()).sum(); t2["sc"] = 1.0
                    decks.append((st, t2)); feats[nm] = (st, t2, tot)
                mixL = logbands(Pm[int(lo * A.FPS):int(hi * A.FPS)])
                for st, t2 in decks:
                    t2["sc"] = mixL.sum() / max(1e-12, sum(x.sum() for x in st.values()))
                ts, g, r2, W = fit_stems(mixL, decks, lo, bar_s)
                b_on = band.get("b_on", r["b_in_mix"])
                G, lab = stem_labels(ts, g, bar_s, b_on)
                # pair features over each deck's half of the window (A before B's on, B after A's off)
                a_off = band.get("a_off", r["a_out_mix"])
                ca, cb = feats["a"][1], feats["b"][1]
                fa = pair_feats(feats["a"][0], ca, (lo - ca["c0"]) * ca["r"], (b_on - ca["c0"]) * ca["r"])
                fb = pair_feats(feats["b"][0], cb, (a_off - cb["c0"]) * cb["r"], (hi - cb["c0"]) * cb["r"])
                hb = 2; bars0 = round((ts[0] - b_on) / bar_s, 2)
                rec = dict(key=key, src="greek", bar_s=bar_s, ra=r["ra"], rb=r["rb"], a_len=r.get("a_len"), b_len=r.get("b_len"),
                           a_t0=r["a_t0"], b_t0=r["b_t0"], lo=round(lo, 2), hi=round(hi, 2),
                           stem_r2=round(float(np.median(r2)), 3), stem_t0_bars=bars0,
                           stems={f"{s}_{'ab'[d]}": [int(round(v)) for v in G[d, j][::hb]] for d in range(2) for j, s in enumerate(STEMS)},
                           n_changes=int((np.abs(np.diff(db(g), axis=1)) > 1).sum()), fa=fa, fb=fb,
                           key_rel=key_rel(fa["key"], fb["key"]), **lab, band=band)
                if r.get("check") and pngd:
                    s0 = lo; st = separate(mf, s0, hi - lo)
                    rec["proxy"] = proxies(st, lo, ts, bar_s, b_on, lab, Pm[int(lo * A.FPS):int(hi * A.FPS)])
                    os.makedirs(pngd, exist_ok=True)
                    png(f"{pngd}/{key}.png", Pm[int(lo * A.FPS):int(hi * A.FPS)], lo, bar_s, b_on, ts, G, band, lab)
            except Exception as e:  # noqa: BLE001
                import traceback; traceback.print_exc()
                rec = dict(key=key, err=repr(e)[:200])
            out.write(json.dumps(rec) + "\n"); out.flush()
            print(key, rec.get("err", rec.get("stem_r2")), flush=True)
        os.remove(mf)
        for v in list(files):
            if files[v] and os.path.exists(files[v]):
                os.remove(files[v])
            del files[v]


if __name__ == "__main__":
    main()
