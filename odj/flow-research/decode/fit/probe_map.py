# which song-time map fits UnmixDB's stretch mixes: (t-start)*speed or (t-start)/speed, and the residual offset
import sys, os, numpy as np
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import deckfit as F
mp = sys.argv[1]; d = os.path.dirname(os.path.dirname(mp))
L = {}
for l in open(mp[:-4] + '.labels.txt'):
    c = l.rstrip('\n').split('\t')
    L.setdefault(int(c[2]), {})[c[3]] = (float(c[0]), float(c[1]), c[4].strip('"') if len(c) > 4 else '')
M = F.stft_pow(F.load(mp)); tm = np.arange(M.shape[1]) / F.FPS
for k in (1, 2, 3):
    S = F.stft_pow(F.load(os.path.join(d, 'refsongs', L[k]['start'][2])))
    sp = float(L[k]['speed'][2]); st0 = L[k]['start'][0]
    a = L[k]['fadein'][1] + 1; b = L[k]['fadeout'][0] - 1 if 'fadeout' in L[k] else a + 15
    sel = (tm > a) & (tm < b)
    for nm, f in (('mul', lambda t: (t - st0) * sp), ('div', lambda t: (t - st0) / sp)):
        X, ok = F.place(S, f(tm[sel]))
        best = []
        for s in range(-40, 41):
            Xs = np.roll(X, s, 1)
            lm, lx = np.log(M[:, sel] + 1e-9), np.log(Xs + 1e-9)
            c = np.corrcoef(lm[:, 50:-50].ravel(), lx[:, 50:-50].ravel())[0, 1]
            best.append((c, s))
        print(k, sp, nm, max(best), 'c@0', best[40][0])
