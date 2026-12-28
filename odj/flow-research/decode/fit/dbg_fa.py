# dbg_fa.py FIT.jsonl LANE [n]: UnmixDB changes where LANE fires, with the beats around each event
import json, sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lanes as LN
k = 0; lane = sys.argv[2]; n = int(sys.argv[3]) if len(sys.argv) > 3 else 3
for l in open(sys.argv[1]):
    r = json.loads(l)
    ev = LN.events(r, span=tuple(r['span']), echo=r.get('echo'))
    if not ev[lane]: continue
    print('==', r['mix'], r['tr'], 'ov', r['overlap'], 'solo', r['solo'], ev[lane])
    for dk, a, b in ev[lane]:
        for j in range(max(0, a - 2), b + 2):
            s = f'{j:3d} res {r["resid"][j]:.2f}'
            for d in 'AB':
                c = r['decks'][d][j]
                s += ' | --' if c is None else f' | {d} f{c["fader_db"]:6.1f} L{c["low"]:4.0f} M{c["mid"]:4.0f} H{c["high"]:4.0f} F{c["filter"]:5.1f} c{c["conf"]:.2f} ' + ''.join('%4.0f' % x for x in c['dev']) + ' ' + ''.join(str(x) for x in c.get('cens', []))
            print(s)
    k += 1
    if k >= n: break
