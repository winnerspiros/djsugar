# report.py: score unmix_eval.py output against UnmixDB ground truth, per lane.
# usage: report.py results.jsonl [calib.json]
# Lanes: cue (track start offset), tempo (speed), fade in/out (gain ramps, start+end), gain curve MAE,
# time-scale mode, effect class (leave-one-set-out nearest centroid). Errors in beats of the seed tempo.
# A lane event is a hit when its timing error is within TOL beats (both ends for fades).
# Writes per-lane confidence calibration (hit rate per alignment-score quantile) to calib.json.
import sys, json, collections, numpy as np
TOL = 1.0
R = [json.loads(l) for l in open(sys.argv[1])]
lanes = collections.defaultdict(list)   # lane -> list of (err_beats, hit, conf)
gmae = []

def true_gain(t, tr):
    g = np.zeros_like(t)
    st, sp = tr['start_true'], tr['speed_true']
    a = tr.get('fadein', {}).get('true', [st, st]); b = tr.get('fadeout', {}).get('true', [1e9, 1e9])
    g = np.clip((t - a[0]) / max(a[1] - a[0], 1e-3), 0, 1) * np.clip((b[1] - t) / max(b[1] - b[0], 1e-3), 0, 1)
    return g

for o in R:
    for tr in o['tracks']:
        bpb = (tr['bpm'] or 120) / 60.0
        conf = tr['align_score']
        e = abs(tr['start_est'] - tr['start_true']) * bpb
        lanes['cue'].append((e, e <= 0.25, conf))          # cue must be within a 16th... quarter beat
        e = abs(tr['speed_est'] - tr['speed_true'])
        lanes['tempo'].append((e * 100, e <= 0.005, conf))  # error in %, hit within 0.5 %
        for kind in ('fadein', 'fadeout'):
            if kind not in tr: continue
            (t0, t1), (s0, s1) = tr[kind]['true'], tr[kind]['est']
            es, ee = abs(s0 - t0) * bpb, abs(s1 - t1) * bpb
            lanes[kind + '_start'].append((es, es <= TOL, conf))
            lanes[kind + '_end'].append((ee, ee <= TOL, conf))
            lanes[kind].append((max(es, ee), max(es, ee) <= TOL, conf))
        g = np.array(tr['gain_curve']); t = np.arange(len(g)) * 0.25
        gt = true_gain(t, tr)
        on = (gt > 0) | (g > 0.05)
        if on.any(): gmae.append(float(np.abs(g[on] - gt[on]).mean()))

print(f'mixes {len(R)}, tracks {sum(len(o["tracks"]) for o in R)}, tolerance {TOL} beat (cue 0.25 beat, tempo 0.5%)')
print(f'{"lane":15s} {"n":>5s} {"median":>8s} {"p90":>8s} {"hit":>6s}')
calib = {}
for k, v in lanes.items():
    a = np.array(v)
    print(f'{k:15s} {len(a):5d} {np.median(a[:,0]):8.3f} {np.percentile(a[:,0],90):8.3f} {a[:,1].mean():6.3f}')
    q = np.quantile(a[:, 2], [0, .25, .5, .75, 1.0])
    calib[k] = {'score_q': q.tolist(),
                'hit_rate': [float(a[(a[:, 2] >= q[i]) & (a[:, 2] <= q[i + 1]), 1].mean()) for i in range(4)]}
print(f'gain curve MAE (amplitude 0..1, over active frames): median {np.median(gmae):.3f} mean {np.mean(gmae):.3f}')

ts = collections.Counter((o['ts_true'], o['ts_est']) for o in R)
acc = sum(v for (a, b), v in ts.items() if a == b) / len(R)
print(f'time-scale mode acc {acc:.3f}', dict(ts))

# effect class: nearest centroid on per-band residual + crest, leave one set out
X = np.array([o['fx_feat'] + [o['crest']] for o in R]); y = np.array([o['fx_true'] for o in R])
sets = np.array([o['mix'].split('mix')[0] for o in R])
mu, sd = X.mean(0), X.std(0) + 1e-9; Xn = (X - mu) / sd
pred = []
for i in range(len(R)):
    tr = sets != sets[i] if len(set(sets)) > 1 else np.arange(len(R)) != i
    cls = sorted(set(y[tr]))
    C = np.array([Xn[tr & (y == c)].mean(0) for c in cls])
    pred.append(cls[int(np.argmin(((C - Xn[i]) ** 2).sum(1)))])
pred = np.array(pred)
print(f'effect class acc {np.mean(pred == y):.3f} (chance 0.25)')
for c in sorted(set(y)):
    tp = np.sum((pred == c) & (y == c))
    print(f'  {c:12s} P {tp / max(1, np.sum(pred == c)):.2f} R {tp / max(1, np.sum(y == c)):.2f}')
calib['fx_pred'] = {o['mix']: str(p) for o, p in zip(R, pred)}  # held-out (leave-one-set-out) predictions
if len(sys.argv) > 2: json.dump(calib, open(sys.argv[2], 'w'), indent=1)
