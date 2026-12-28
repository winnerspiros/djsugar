# dbg.py SYNTHDIR LANE [n]: renders whose GT has LANE: GT lanes, the decoder's events, and the curves over the span
import json, sys, os, glob
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lanes as LN
D, lane = sys.argv[1], sys.argv[2]; n = int(sys.argv[3]) if len(sys.argv) > 3 else 2
k = 0
for d in sorted(glob.glob(D + '/s*')):
    gt = json.load(open(d + '/gt.json')); r = json.load(open(d + '/fit.json'))
    if lane not in gt['lanes']: continue
    ev = LN.events(r, span=tuple(r['span']), echo=r['echo'])
    bt = r['beat_t']; bp = 60 / gt['bpm']
    print('==', d, 'GT', {a: [[x if isinstance(x, str) else round((x - bt[0]) / bp, 1) for x in e] if isinstance(e, list) else round((e - bt[0]) / bp, 1) for e in v] for a, v in gt['lanes'].items()},
          'master', gt['master'], 'ov', r['overlap'], 'echo', r['echo'])
    print('   ev', {a: v for a, v in ev.items() if v})
    for j in range(*r['span']):
        s = f'{j:3d} res {r["resid"][j]:.2f}'
        for dk in 'AB':
            c = r['decks'][dk][j]
            s += ' | --' if c is None else f' | {dk} f{c["fader_db"]:6.1f} L{c["low"]:4.0f} M{c["mid"]:4.0f} H{c["high"]:4.0f} F{c["filter"]:5.1f} c{c["conf"]:.2f} ' + ''.join('%4.0f' % x for x in c['dev'])
        print(s)
    k += 1
    if k >= n: break
