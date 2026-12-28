import json, sys, os
import numpy as np
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import deckfit as F, dtwplace as DP, place_eval as PE
for d, nm in [a.split(':') for a in sys.argv[2:]]:
    d = sys.argv[1] + '/' + d
    gt = json.load(open(d + '/gt.json')); M = F.stft_pow(F.load(d + '/mix.mp3'))
    tm = np.arange(M.shape[1]) / F.FPS
    S = PE.song(gt[nm]); truth = PE.true_st(gt['segments'][nm], tm); aud = PE.gain_at(gt['curves'][nm], tm) > 0.5
    r = np.mean([(s[3] + s[4]) / 2 for s in gt['segments'][nm]])
    fin = np.isfinite(truth); c = np.where(fin)[0][len(np.where(fin)[0]) // 2]
    prior = truth[c] + 0.5 + (tm - tm[c]) * r
    st, pitch, info = DP.place(M, S, r, prior)
    print(d, nm, gt['place'], 'pitch', pitch, info['pitch_scores'], 'rate', info['rate'], r)
    for ci, (cc, pp, sc) in enumerate(zip(info['centres'], info['path'], info['score'])):
        k = int(cc)
        print(f"  t={tm[k]:6.1f} aud={int(aud[k])} err={1000*(st[k]-truth[k]):8.1f}ms score={sc:.2f}")
