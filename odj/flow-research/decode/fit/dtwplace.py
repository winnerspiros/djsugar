# dtwplace.py: per-window placement of a source song in a real mix (tempo drift, pitch / key shift, loops, cue jumps).
# The song's multi-band onset flux is laid out on a song-frame grid at a nominal rate r0 (song seconds per mix
# second); each 2 s chunk of the mix (1 s hop) is cross-correlated (normalised, all bands summed) against every song
# position, and a Viterbi path over chunks picks one song position per chunk: staying on the expected position
# (previous + hop) is free, small drifts cost DRIFT per frame, anything else (a loop, a cue jump, a re-start) costs
# JUMP. The chunk offsets are refined to sub-frame (parabola) and joined into a piecewise-linear song-time map; the
# local slope gives the drifting tempo, a second pass re-lays the grid at the measured rate. Pitch: no key lock
# means the spectrum is scaled by the rate (pitch == rate), key lock keeps it (1.0), a key shift is a semitone with
# key lock; the candidate whose bin-level spectrum best matches the mix is kept.
import os
import numpy as np
from scipy.signal import fftconvolve
import deckfit as F

FB = [(30, 120), (120, 300), (300, 800), (800, 1600), (1600, 3200), (3200, 6000), (6000, 11025)]
_fr = np.linspace(0, F.SR / 2, F.NF // 2 + 1)
FSEL = [np.where((_fr >= a) & (_fr < b))[0] for a, b in FB]
CH = int(round(float(os.environ.get('DP_CH', 4.0)) * F.FPS)); HOPC = int(round(1.0 * F.FPS))
EW = float(os.environ.get('DP_EW', 0.0))
DRIFT, JUMP, DMAX = float(os.environ.get('DP_DRIFT', 0.01)), float(os.environ.get('DP_JUMP', 0.6)), 4
PRIOR_W, PRIOR_SCALE = float(os.environ.get('DP_PW', 1.0)), float(os.environ.get('DP_PS', 200))
PMARGIN = float(os.environ.get('DP_PM', 0.02))


def flux(P):
    L = np.log(np.stack([P[s].sum(0) for s in FSEL]) + 1e-9)
    d = np.maximum(np.diff(L, axis=1, prepend=L[:, :1]), 0)
    d -= d.mean(1, keepdims=True)
    d = d / (d.std(1, keepdims=True) + 1e-9)
    if EW > 0:  # slow band balance (section identity: intro / break / drop), 1 s smoothed, cross-band shape only
        from scipy.ndimage import uniform_filter1d
        e = uniform_filter1d(L, int(F.FPS), axis=1); e = e - e.mean(0, keepdims=True)
        e = e - e.mean(1, keepdims=True); e = e / (e.std(1, keepdims=True) + 1e-9)
        d = np.concatenate([d, EW * e])
    return d


def _ncc(song, chunk):
    """Normalised cross-correlation of a (B, L) chunk at every start of song (B, N): (N - L + 1,)."""
    L = chunk.shape[1]
    num = sum(fftconvolve(song[b], chunk[b][::-1], 'valid') for b in range(song.shape[0]))
    e = np.concatenate([[0], np.cumsum((song ** 2).sum(0))])
    den = np.sqrt(np.maximum(e[L:] - e[:-L], 1e-9)) * (np.linalg.norm(chunk) + 1e-9)
    return num / den


def viterbi(E, prior_s0=None, prior_w=None, prior_scale=None):
    """E: (C, N) chunk x song-position scores (higher better). Returns the path (C,) and the jump flags."""
    C, N = E.shape
    prior_w = PRIOR_W if prior_w is None else prior_w; prior_scale = PRIOR_SCALE if prior_scale is None else prior_scale
    cost = -E[0].copy()
    if prior_s0 is not None:
        cost += prior_w * np.minimum(1.0, np.abs(np.arange(N) - prior_s0) / prior_scale)
    back = np.zeros((C, N), np.int32); jump = np.zeros((C, N), bool)
    for c in range(1, C):
        # stay: from s - HOPC + d (|d| <= DMAX), cost DRIFT*|d|
        best = np.full(N, np.inf); arg = np.zeros(N, np.int32)
        for d in range(-DMAX, DMAX + 1):
            src = np.arange(N) - HOPC - d
            ok = (src >= 0) & (src < N)
            v = np.full(N, np.inf); v[ok] = cost[src[ok]] + DRIFT * abs(d)
            m = v < best; best[m] = v[m]; arg[m] = src[m]
        g = int(np.argmin(cost)); gj = cost[g] + JUMP
        jm = gj < best
        best[jm] = gj; arg[jm] = g
        back[c] = arg; jump[c] = jm
        cost = best - E[c]
    path = np.zeros(C, np.int32); path[-1] = int(np.argmin(cost)); jf = np.zeros(C, bool)
    for c in range(C - 1, 0, -1):
        jf[c] = jump[c, path[c]]; path[c - 1] = back[c, path[c]]
    return path, jf


def _subframe(e, s):
    if 0 < s < len(e) - 1:
        a, b, c = e[s - 1], e[s], e[s + 1]; den = a - 2 * b + c
        if den < 0: return s + float(np.clip(0.5 * (a - c) / den, -0.5, 0.5))
    return float(s)


def place_pass(M, S, r0, prior_st, fm=None):
    """One pass: grid at rate r0. Returns per-mix-frame song time (T,), chunk info."""
    T = M.shape[1]; fm = flux(M) if fm is None else fm
    dur = S.shape[1] / F.FPS
    N = int(dur / r0 * F.FPS)
    grid_t = np.arange(N) * r0 / F.FPS
    X, _ = F.place(S, grid_t)
    fs = flux(X)
    starts = list(range(0, max(T - CH, 1), HOPC))
    E = np.stack([_ncc(fs, fm[:, a:a + CH]) for a in starts])  # (C, N - CH + 1)
    s0 = None
    if prior_st is not None:
        s0 = prior_st[0] / r0 * F.FPS
    path, jf = viterbi(E, s0)
    sub = np.array([_subframe(E[c], int(path[c])) for c in range(len(starts))])
    sc = np.array([E[c, path[c]] for c in range(len(starts))])
    # piecewise-linear map between chunk centres inside each jump-free segment; song time at mix frame t is
    # (s + (t - a)) * r0 / FPS for the chunk starting at a, s its sub-frame song position
    centres = np.array(starts) + CH / 2
    pos = sub + CH / 2  # song grid index at the chunk centre
    seg = np.cumsum(jf)
    st = np.zeros(T)
    tt = np.arange(T)
    for k in np.unique(seg):
        idx = np.where(seg == k)[0]
        lo = 0 if idx[0] == 0 else int(centres[idx[0]] - HOPC / 2)
        hi = T if idx[-1] == len(starts) - 1 else int(centres[idx[-1]] + HOPC / 2)
        x = centres[idx]; y = pos[idx]
        # robust smoothing of the offsets (pos - centre) inside the segment: a running median over 5 chunks
        off = y - x
        if len(off) >= 5:
            off = np.array([np.median(off[max(0, i - 2): i + 3]) for i in range(len(off))])
        r = tt[lo:hi]
        if len(x) == 1:
            o = np.full(len(r), off[0])
        else:
            o = np.interp(r, x, off)  # held flat past the ends
        st[lo:hi] = (r + o) * r0 / F.FPS
    # local rate: slope of song time vs mix time over the strongest segment
    good = sc > np.percentile(sc, 30)
    rate = r0
    if good.sum() >= 4 and not jf[good].any():
        p = np.polyfit(centres[good], pos[good], 1); rate = r0 * float(p[0])
    else:
        segs = seg[good]
        if len(segs):
            k = np.bincount(segs).argmax(); m = good & (seg == k)
            if m.sum() >= 4:
                p = np.polyfit(centres[m], pos[m], 1); rate = r0 * float(p[0])
    return st, {'score': sc, 'jumps': int(jf.sum()), 'rate': rate, 'path': pos, 'centres': centres}


def choose_pitch(M, S, st, rate, sel=None, r0=None):
    """Spectral-peak match of the placed song against the mix for key lock (1.0), no key lock (rate) and +-1
    semitone (key shift with key lock). Returns (pitch, scores)."""
    cands = {1.0}
    # a garbage path slope (negative / wild measured rate) must not become a pitch candidate: only plausible
    # deck rates (+-15 %) are tried, else key lock vs the nominal rate decides
    rs = {float(x) for x in (rate, r0) if x is not None and 0.85 < float(x) < 1.15}
    for r in rs:
        for e in np.arange(-0.01, 0.0101, 0.0025):  # the measured rate is a little off when the path aliases
            if abs(r * (1 + e) - 1) > 0.004: cands.add(round(r * (1 + e), 4))
    if os.environ.get('DP_KEYSHIFT'):
        for k in (-1, 1): cands.add(round(2 ** (k / 12), 4))
    sel = np.ones(M.shape[1], bool) if sel is None else sel
    b = np.log(M[20:700, sel].mean(1) + 1e-9); b = b - np.convolve(b, np.ones(15) / 15, 'same')
    scores = {}
    for p in sorted(cands):
        X, ok = F.place(S, st, p); m = sel & ok
        if m.sum() < 80: continue
        a = np.log(X[20:700, m].mean(1) + 1e-9); a = a - np.convolve(a, np.ones(15) / 15, 'same')
        bb = np.log(M[20:700, m].mean(1) + 1e-9); bb = bb - np.convolve(bb, np.ones(15) / 15, 'same')
        scores[p] = float(np.corrcoef(a[10:-10], bb[10:-10])[0, 1])
    if not scores or 1.0 not in scores: return 1.0, scores
    best = max(scores, key=scores.get)
    # key lock is the default; a shift must win clearly
    if best != 1.0 and 1.0 in scores and scores[best] - scores[1.0] < PMARGIN: best = 1.0
    return best, scores


def place(M, S, r0, prior_st=None, sel=None, passes=2):
    """Full placement: two passes (the second at the measured rate), then the pitch choice. Returns
    (song_t (T,), pitch, info)."""
    fm = flux(M); r = r0; info = {}
    for _ in range(passes):
        st, info = place_pass(M, S, r, prior_st, fm)
        if not (0.85 < info['rate'] < 1.15): info['rate'] = r; break
        if abs(info['rate'] / r - 1) < 0.002: break
        r = info['rate']
    pitch, ps = choose_pitch(M, S, st, info['rate'], sel, r0)
    info['pitch_scores'] = {k: round(v, 3) for k, v in sorted(ps.items(), key=lambda kv: -kv[1])[:3]}
    return st, pitch, info


def flux_corr(M, X, ok):
    """The placement check deckfit's refine reports: corr of broadband log-flux onsets where the song exists."""
    def fl(P):
        L = np.log(P.sum(0) + 1e-9); d = np.diff(L, prepend=L[0]); return np.maximum(d, 0)
    a, b = fl(M), fl(X)
    if ok.sum() < 50: return float('nan')
    return float(np.corrcoef(a[ok], b[ok])[0, 1])
