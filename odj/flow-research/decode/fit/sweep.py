# sweep.py SYNTHDIR UNMIX.jsonl OUT.json: per lane, the lane parameters that maximise synthetic recall subject to
# synthetic precision >= 0.8 and UnmixDB false alarms <= 0.05 per change (both measured on the tuning splits).
import json, sys, os, itertools
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lanes as LN, synth_eval as SE

SD, UJ, OUT = sys.argv[1:4]
U = [json.loads(l) for l in open(UJ)]


def fa(p):
    c = {k: 0 for k in SE.LANES}
    for r in U:
        ev = LN.events(r, span=tuple(r['span']), p=p, echo=r.get('echo'))
        for k in c: c[k] += bool(ev[k])
    return {k: v / len(U) for k, v in c.items()}


grid = dict(CONF=[0.35, 0.5, 0.6], MINRUN=[4, 6, 8], LR=[0.0, 0.05, 0.15],
            LOW=[-9.0, -12.0], MID=[-9.0, -12.0], HIGH=[-9.0, -12.0], FILT=[0.3, 0.5],
            ECHO_GAIN=[0.1, 0.15, 0.25], ECHO_SHARE=[0.02, 0.03, 0.06])
rows = []
keys = ['CONF', 'MINRUN', 'LR']
for v in itertools.product(*[grid[k] for k in keys]):
    for th in itertools.product(grid['LOW'], grid['FILT'], grid['ECHO_GAIN'], grid['ECHO_SHARE']):
        p = dict(LN.P, **dict(zip(keys, v)), LOW=th[0], MID=th[0], HIGH=th[0], FILT=th[1], ECHO_GAIN=th[2], ECHO_SHARE=th[3])
        s = SE.evaluate(SD, p, curves=False)['lanes']; f = fa(p)
        rows.append({'p': p, 'syn': s, 'fa': f}); print(v, th, {k: (s[k]['P'], s[k]['R'], round(f[k], 3)) for k in s}, flush=True)
best = {}
for k in SE.LANES:
    ok = [r for r in rows if r['syn'][k]['P'] >= 0.8 and r['fa'][k] <= 0.05]
    if ok:
        b = max(ok, key=lambda r: r['syn'][k]['R'])
        best[k] = {'p': b['p'], 'P': b['syn'][k]['P'], 'R': b['syn'][k]['R'], 'fa': round(b['fa'][k], 3)}
    else: best[k] = None
json.dump({'best': best, 'n': len(rows)}, open(OUT, 'w'), indent=1)
print(json.dumps({k: (v and {x: v[x] for x in ('P', 'R', 'fa')}) for k, v in best.items()}))
