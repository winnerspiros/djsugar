# heldout.py SWEEP.json SYNTHDIR UNMIX.jsonl: each lane at its tuned operating point, on held-out data.
import json, sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lanes as LN, synth_eval as SE
best = json.load(open(sys.argv[1]))['best']; SD, UJ = sys.argv[2], sys.argv[3]
U = [json.loads(l) for l in open(UJ)]
out = {}
for k, b in best.items():
    if not b: continue
    s = SE.evaluate(SD, b['p'], curves=False)['lanes'][k]
    f = sum(bool(LN.events(r, span=tuple(r['span']), p=b['p'], echo=r.get('echo'))[k]) for r in U) / len(U)
    out[k] = {'P': s['P'], 'R': s['R'], 'tp': s['tp'], 'fp': s['fp'], 'fn': s['fn'], 'fa': round(f, 3),
              'ship': s['P'] >= 0.8 and f <= 0.05}
mae = SE.evaluate(SD, LN.P)['mae']
print(json.dumps({'changes': len(U), 'lanes': out, 'mae': mae}, indent=1))
