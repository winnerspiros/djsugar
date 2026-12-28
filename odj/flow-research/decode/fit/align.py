# align.py: coarse placement of a song against the mix (offset search, key lock or not), shared by the fits.
import numpy as np
import deckfit as F


def _bands(P): return np.log(np.stack([P[b].sum(0) for b in F.BSEL]) + 1e-9)


def coarse(M, S, st, sel, rate, span=26):
    """Best (offset frames, pitch, corr) of the placed song vs the mix over frames sel: offsets +-span, pitch 1
    (key lock) or the tempo ratio (vinyl / no key lock). Log band energies, per-band mean removed."""
    bm = _bands(M); best = (0, 1.0, -2.0)
    for pitch in ({1.0, float(rate)} if abs(rate - 1) > 0.004 else {1.0}):
        X, ok = F.place(S, st, pitch); bx = _bands(X)
        for s in range(-span, span + 1):
            m = sel & np.roll(ok, s)
            if m.sum() < 80: continue
            a = np.roll(bx, s, 1)[:, m]; b = bm[:, m]
            a = (a - a.mean(1, keepdims=True)).ravel(); b = (b - b.mean(1, keepdims=True)).ravel()
            c = float(a @ b / (np.linalg.norm(a) * np.linalg.norm(b) + 1e-9))
            if c > best[2]: best = (s, pitch, c)
    if abs(rate - 1) > 0.004:  # key lock vs not: bin-level spectra at the chosen offset
        s = best[0]; scores = {}
        for pitch in (1.0, float(rate)):
            X, ok = F.place(S, st, pitch); X = np.roll(X, s, 1); m = sel & np.roll(ok, s)
            if m.sum() < 80: continue
            a = np.log(X[20:700, m].mean(1) + 1e-9); b = np.log(M[20:700, m].mean(1) + 1e-9)
            a = a - np.convolve(a, np.ones(15) / 15, 'same'); b = b - np.convolve(b, np.ones(15) / 15, 'same')
            scores[pitch] = float(np.corrcoef(a[10:-10], b[10:-10])[0, 1])
        if scores: best = (s, max(scores, key=scores.get), best[2])
    return best
