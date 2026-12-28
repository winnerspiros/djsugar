# synth_eval.py: per-lane precision / recall and curve MAE of the fit lanes on synth.py renders (fit.json + gt.json).
# A lane counts as found on a render when the decoder fires it on the deck the programme moved (bass_swap: either);
# per-beat MAE of the EQ dB (clipped at -26) and the filter value over the span's beats where the deck is audible.
# usage: python synth_eval.py SYNTHDIR [params.json] [--json OUT]
import json, os, sys, glob, collections
import numpy as np
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lanes as LN

LANES = ['eq_low', 'eq_mid', 'eq_high', 'filter', 'bass_swap', 'echo']


def interp(pts, t, dflt):
    if not pts: return dflt
    x = [q[0] for q in pts]; y = [q[1] for q in pts]
    return float(np.interp(t, x, y))


_C = {}


def _load(D):
    if D not in _C:
        fn = os.environ.get('FITNAME', 'fit.json'); pat = os.environ.get('SGLOB', 's*')
        _C[D] = [(json.load(open(d + '/gt.json')), json.load(open(d + '/' + fn)))
                 for d in sorted(glob.glob(D + '/' + pat)) if os.path.exists(d + '/' + fn)]
    return _C[D]


def evaluate(D, p, curves=True):
    tp, fp, fn = collections.Counter(), collections.Counter(), collections.Counter()
    err = collections.defaultdict(list); n = 0
    for gt, r in _load(D):
        n += 1
        ev = LN.events(r, span=tuple(r['span']), p=p, echo=r['echo'])
        G = gt['lanes']
        for k in LANES:
            gdecks = {x[0] for x in G.get(k, [])} if k not in ('bass_swap',) else ({'AB'} if k in G else set())
            hit = {e[0] for e in ev[k]}
            if gdecks:
                if gdecks & hit or (k == 'bass_swap' and hit): tp[k] += 1
                else: fn[k] += 1
                if hit - gdecks and k != 'bass_swap': fp[k] += 1  # also fired on the wrong deck
            elif hit: fp[k] += 1
        if not curves: continue
        bt = r['beat_t']
        for dk in ('A', 'B'):
            cv = gt['curves'][dk]
            for j in range(*r['span']):
                c = r['decks'][dk][j]
                if c is None or j + 1 >= len(bt): continue
                t = (bt[j] + bt[j + 1]) / 2
                if interp(cv.get('gain'), t, 1.0) < 0.5: continue
                for band in ('low', 'mid', 'high'):
                    g = max(-26.0, interp(cv.get('eq_' + band), t, 0.0))
                    err[band].append(abs(max(-26.0, c[band]) - g))
                err['filter'].append(abs(c['filter'] - interp(cv.get('filter'), t, 0.0)))
    res = {'renders': n, 'lanes': {}}
    for k in LANES:
        P = tp[k] / max(tp[k] + fp[k], 1); R = tp[k] / max(tp[k] + fn[k], 1)
        res['lanes'][k] = {'P': round(P, 3), 'R': round(R, 3), 'tp': tp[k], 'fp': fp[k], 'fn': fn[k]}
    res['mae'] = {k: round(float(np.mean(v)), 3) for k, v in err.items()}
    return res


if __name__ == '__main__':
    args = [a for a in sys.argv[1:] if not a.startswith('--')]
    p = dict(LN.P)
    if len(args) > 1: p.update(json.load(open(args[1])))
    res = evaluate(args[0], p)
    print(json.dumps(res, indent=1))
    if '--json' in sys.argv: json.dump(res, open(sys.argv[sys.argv.index('--json') + 1], 'w'), indent=1)
