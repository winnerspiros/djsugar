# lane_eval.py: UnmixDB false alarms per change of the fit lanes (every lane event is false: linear fades only).
# usage: python lane_eval.py FIT.jsonl [params.json]
import json, sys, os, collections
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lanes as LN
p = dict(LN.P)
if len(sys.argv) > 2: p.update(json.load(open(sys.argv[2])))
n = 0; fa = collections.Counter(); byfx = collections.defaultdict(collections.Counter); nfx = collections.Counter()
for l in open(sys.argv[1]):
    r = json.loads(l); n += 1
    fx = r['mix'].split('-')[2]; nfx[fx] += 1
    ev = LN.events(r, span=tuple(r['span']), p=p, echo=r.get('echo'))
    for k, v in ev.items():
        fa[k] += len(v); byfx[fx][k] += len(v)
lanes = ['eq_low', 'eq_mid', 'eq_high', 'filter', 'bass_swap', 'echo']
print('changes', n)
print('FA/change', {k: round(fa[k] / max(n, 1), 3) for k in lanes})
for fx in sorted(byfx): print(' ', fx, nfx[fx], {k: round(byfx[fx][k] / nfx[fx], 3) for k in lanes})
