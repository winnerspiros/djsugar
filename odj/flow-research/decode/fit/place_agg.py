# place_agg.py PE.jsonl: placement summary (old vs new) overall and per condition.
import json, sys, collections
import numpy as np
R = [json.loads(l) for l in open(sys.argv[1])]
R = [r for r in R if 'error' not in r]
def summ(rows, k):
    v = [x[k] for x in rows if x and x.get(k) is not None]
    m = lambda f: round(float(np.median([x[f] for x in v])), 3) if v else None
    mean = lambda f: round(float(np.mean([x[f] for x in v])), 3) if v else None
    return {'n': len(v), 'med_ms': m('med_ms'), 'p25': mean('p25'), 'p100': mean('p100'), 'corr': m('corr'),
            'ok100': round(float(np.mean([x['p100'] >= 0.9 for x in v])), 3)}
def pitch_acc(rows, k):
    return round(float(np.mean([abs(d['pitch_' + k] - d['pitch_true']) < 0.01 for d in rows])), 3)
groups = collections.defaultdict(list)
for r in R:
    for d in ('A', 'B'):
        if d not in r: continue
        x = dict(r[d]); x['deck'] = d
        groups['all'].append(x)
        groups[f"g={r['g']},keylock={r['keylock']}"].append(x)
        if d == 'A' and r['jump']: groups['A jump=' + r['jump']].append(x)
        if d == 'B': groups['B drift>0.8%' if abs(r['drift']) > 0.008 else 'B drift<=0.8%'].append(x)
out = {}
for g, rows in sorted(groups.items()):
    out[g] = {'old': summ([x['old'] for x in rows], 'old') if False else summ([{'old': x['old']} for x in rows], 'old'),
              'new': summ([{'new': x['new']} for x in rows], 'new'), 'pitch_old': pitch_acc(rows, 'old'), 'pitch_new': pitch_acc(rows, 'new')}
    print(g, json.dumps(out[g]))
if len(sys.argv) > 2: json.dump(out, open(sys.argv[2], 'w'), indent=1)
