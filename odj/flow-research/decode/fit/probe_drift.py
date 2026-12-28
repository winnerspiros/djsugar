# probe_drift.py MIX.mp3 TR: per-8-beat-block best frame shift of each deck vs the mix (does the placement drift?)
import sys, os, numpy as np
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import deckfit as F
mp, tr = sys.argv[1], int(sys.argv[2]); d = os.path.dirname(os.path.dirname(mp))
L = {}
for l in open(mp[:-4] + '.labels.txt'):
    c = l.rstrip('\n').split('\t')
    L.setdefault(int(c[2]), {})[c[3]] = (float(c[0]), float(c[1]), c[4].strip('"') if len(c) > 4 else '')
M = F.stft_pow(F.load(mp)); tm = np.arange(M.shape[1]) / F.FPS
bp = 60 / float(L[1]['bpm'][2])
for k in (tr, tr + 1):
    S = F.stft_pow(F.load(os.path.join(d, 'refsongs', L[k]['start'][2])))
    st = (tm - L[k]['start'][0]) * float(L[k]['speed'][2])
    X, ok = F.place(S, st)
    hi = slice(370, 1025)  # > 4 kHz bins
    out = []
    for t0 in np.arange(L[k]['start'][0] + 1, tm[-1] - 8 * bp, 8 * bp):
        sel = (tm >= t0) & (tm < t0 + 8 * bp) & ok
        if sel.sum() < 100: continue
        fm = np.log(M[hi][:, sel].sum(0) + 1e-9)
        best = max((np.corrcoef(np.log(np.roll(X[hi], s, 1)[:, sel].sum(0) + 1e-9), fm)[0, 1], s) for s in range(-6, 7))
        out.append((round(t0, 1), best[1], round(best[0], 2)))
    print(k, L[k]['speed'][2], out)
