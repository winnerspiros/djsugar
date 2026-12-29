# fxrate_fit.py: fits how likely a DJ puts an effect on a seam (a filter or a thrown tail) given the two songs and
# the moment, a small L2 logistic model, scored on DJ-held-out folds against the global rate and the per-genre
# rate; writes the app's flow-train/data/fx_rate.json. usage: python -I fxrate_fit.py ROWS.jsonl OUT.json [REPORT]
import json, math, random, sys

ROWS, OUT = sys.argv[1:3]
REPORT = sys.argv[3] if len(sys.argv) > 3 else None
GENRES = ['dnb', 'bass', 'trance', 'techno', 'house', 'disco', 'pop', 'other']
# Feature names: the app computes each the same way (crates/app/src/flow/fx_rate.rs).
NAMES = ['genre_' + g for g in GENRES[:-1]] + [
    'tempo', 'key_known', 'key', 'sung_known', 'sung', 'dead', 'lift', 'bars', 'out', 'in']
L2 = 2.0
FOLDS = 5


def feats(r):
    g = [1.0 if r['genre'] == x else 0.0 for x in GENRES[:-1]]
    key_known = 1.0 if r['key'] >= 0 else 0.0
    sung_known = 1.0 if r['sung'] >= 0 else 0.0
    return g + [
        min(r["tempo"], 0.1) * 10.0,
        key_known, key_known * r['key'] / 6.0,
        sung_known, sung_known * r['sung'],
        max(-12.0, min(12.0, r['dead'])) / 6.0,
        max(-12.0, min(12.0, r['lift'])) / 6.0,
        math.log2(max(1.0, r['bars'])) / 4.0,
        r['out'], r['in'],
    ]


def sig(z):
    return 1.0 / (1.0 + math.exp(-max(-30.0, min(30.0, z))))


def fit(X, y, iters=400, lr=0.5):
    n, d = len(X), len(X[0])
    w = [0.0] * d
    p0 = sum(y) / n
    b = math.log(p0 / (1 - p0))
    for _ in range(iters):
        gw = [0.0] * d
        gb = 0.0
        for x, t in zip(X, y):
            e = sig(b + sum(a * c for a, c in zip(w, x))) - t
            gb += e
            for k in range(d):
                gw[k] += e * x[k]
        b -= lr * gb / n
        for k in range(d):
            w[k] -= lr * (gw[k] / n + L2 * w[k] / n)
    return b, w


def ll(p, t):
    p = min(1 - 1e-6, max(1e-6, p))
    return -(t * math.log(p) + (1 - t) * math.log(1 - p))


def main():
    R = [json.loads(l) for l in open(ROWS)]
    y = [0 if r['y'] == 'none' else 1 for r in R]
    X = [feats(r) for r in R]
    djs = sorted({r['dj'] or r['mix'] for r in R})
    random.Random(7).shuffle(djs)
    fold = {d: i % FOLDS for i, d in enumerate(djs)}
    preds = {'model': [0.0] * len(R), 'global': [0.0] * len(R), 'genre': [0.0] * len(R)}
    for f in range(FOLDS):
        tr = [i for i, r in enumerate(R) if fold[r['dj'] or r['mix']] != f]
        te = [i for i, r in enumerate(R) if fold[r['dj'] or r['mix']] == f]
        b, w = fit([X[i] for i in tr], [y[i] for i in tr])
        g = sum(y[i] for i in tr) / len(tr)
        by = {}
        for i in tr:
            by.setdefault(R[i]['genre'], []).append(y[i])
        for i in te:
            preds['model'][i] = sig(b + sum(a * c for a, c in zip(w, X[i])))
            preds['global'][i] = g
            s = by.get(R[i]['genre'], [])
            # Per-genre rate shrunk to the global one by 20 seams of weight.
            preds['genre'][i] = (sum(s) + 20 * g) / (len(s) + 20)
    rep = {'rows': len(R), 'effects': sum(y), 'folds': FOLDS, 'held_out': 'by DJ', 'all': {}, 'genre': {}}
    for k, p in preds.items():
        rep['all'][k] = round(sum(ll(p[i], y[i]) for i in range(len(R))) / len(R), 5)
    for g in GENRES:
        idx = [i for i, r in enumerate(R) if r['genre'] == g]
        if not idx:
            continue
        rep['genre'][g] = {'n': len(idx), 'effects': sum(y[i] for i in idx)}
        for k, p in preds.items():
            rep['genre'][g][k] = round(sum(ll(p[i], y[i]) for i in idx) / len(idx), 5)
    ship = rep['all']['model'] < rep['all']['global']
    rep['ship'] = ship
    b, w = fit(X, y)
    filt = sum(1 for r in R if r['y'] == 'filter')
    out = {
        'version': 1,
        'source': f"v4 decode: {len(R)} seams of {len(djs)} DJs, {sum(y)} with an effect (filter {filt}, tail {sum(y) - filt})",
        'ship': ship,
        'held_out_logloss': rep['all'],
        'base_rate': round(sum(y) / len(R), 5),
        'filter_share': round(filt / max(1, sum(y)), 4),
        'bias': round(b, 5),
        'weights': {n: round(v, 5) for n, v in zip(NAMES, w)},
    }
    json.dump(out, open(OUT, 'w'), indent=1)
    print(json.dumps(rep, indent=1))
    if REPORT:
        json.dump(rep, open(REPORT, 'w'), indent=1)


main()
