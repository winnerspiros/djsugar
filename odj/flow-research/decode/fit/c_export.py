# c_export.py: C (c_pilot.pkl, a LightGBM multiclass) -> DJGM one-vs-rest tree tables the app reads (trees.rs
# Classes), plus a parity check of a Python mirror of the app's walker against predict_proba, and a small fixture.
# usage: python -I c_export.py PKL C_EVAL_PY LABELS EVENTS OUT.trees FIXTURE.json
import sys, json, struct, pickle, math, random
import numpy as np

PKL, CEV, LAB, EV, OUT, FIX = sys.argv[1:7]
d = pickle.load(open(PKL, 'rb'))
m = d['model']; MOVES = d['moves']; M = len(MOVES)
CL = [int(c) for c in m.classes_]  # moves the fit saw; the rest (high_up/down in v5) never win
dump = m.booster_.dump_model()
nf = dump['max_feature_idx'] + 1
assert dump['num_class'] == len(CL)
LEAF = 0xFFFFFFFF


def f32_le(t):
    """The largest f32 <= t, so f32 x <= it exactly when x <= t."""
    v = np.float32(t)
    if float(v) > t: v = np.nextafter(v, np.float32(-np.inf))
    return float(v)


per = [[] for _ in range(M)]
for i, tr in enumerate(dump['tree_info']): per[CL[i % len(CL)]].append(tr['tree_structure'])
for c in range(M):
    if not per[c]: per[c] = [{'leaf_value': -100.0}]  # c_eval's lgb_P gives an unseen move 1e-6
tables = []
for c in range(M):
    nodes, roots = [], []

    def walk(n):
        k = len(nodes); nodes.append(None)
        if 'leaf_value' in n:
            nodes[k] = (LEAF, float(np.float32(n['leaf_value'])), 0, 0); return k
        assert n['decision_type'] == '<=', n['decision_type']
        assert n.get('missing_type', 'None') in ('None', 'NaN'), n['missing_type']
        l = walk(n['left_child']); r = walk(n['right_child'])
        nodes[k] = (n['split_feature'], f32_le(n['threshold']), l, r); return k
    for t in per[c]: roots.append(walk(t))
    b = b'DJGB' + struct.pack('<IIII', 1, nf, len(roots), len(nodes)) + struct.pack('<d', 0.0)
    b += b''.join(struct.pack('<I', r) for r in roots)
    b += b''.join(struct.pack('<IfII', f, v, l, r) for f, v, l, r in nodes)
    tables.append((b, nodes, roots))
blob = b'DJGM' + struct.pack('<II', 1, M) + b''.join(struct.pack('<I', len(t[0])) + t[0] for t in tables)
open(OUT, 'wb').write(blob)


def mirror(x):
    x = np.float32(x)
    lg = []
    for _, nodes, roots in tables:
        s = 0.0
        for r in roots:
            n = nodes[r]
            while n[0] != LEAF: n = nodes[n[2] if x[n[0]] <= np.float32(n[1]) else n[3]]
            s += n[1]
        lg.append(s)
    lg = np.array(lg); e = np.exp(lg - lg.max()); return e / e.sum()


# the training rows, built by c_eval.py's own code (its header and c_rows, not its fits)
src = open(CEV).read()
head = src.split('# ---------------------------------------------------------------- technique prior')[0]
crow = 'def c_rows' + src.split('def c_rows')[1].split('\n\n\n')[0]
sys.argv = ['c_eval.py', LAB, EV, '/nonexistent', '/tmp/c_export_unused']
g = {'__name__': 'c_eval_rows', '__file__': CEV}
exec(head + '\n' + crow, g)
Xc, yc = g['c_rows'](g['L'])[:2]
rng = np.random.default_rng(11)
idx = rng.choice(len(Xc), 400, replace=False)
X = Xc[idx]
P = np.full((len(X), M), 1e-6); P[:, CL] = m.predict_proba(X); P /= P.sum(1, keepdims=True)  # c_eval lgb_P
Q = np.stack([mirror(x) for x in X])
diff = float(np.abs(P - Q).max())
print('rows', len(Xc), 'features', nf, 'classes', M, 'nodes', sum(len(t[1]) for t in tables), 'bytes', len(blob))
print('parity rows', len(X), 'max abs diff', diff, 'argmax agree', float((P.argmax(1) == Q.argmax(1)).mean()))
fx = [{'x': [float(v) for v in X[i]], 'p': [round(float(v), 7) for v in P[i]]} for i in range(24)]
json.dump({'moves': MOVES, 'features': nf, 'source': 'gs://djsugar-flow-recreate/models/c_v5_final/c_pilot.pkl',
           'parity_rows': len(X), 'max_abs_diff': diff, 'rows': fx}, open(FIX, 'w'))
assert diff < 1e-4
print('OK')
