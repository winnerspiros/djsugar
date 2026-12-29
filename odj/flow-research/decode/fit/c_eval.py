# c_eval.py: the technique prior and C (per bar: which control, which way, how much) from the pilot labels
# (pilot_labels.py). Held out by DJ: 5-fold DJ-grouped cross-validation over all pilot changes (every metric is
# pooled out-of-fold, each method refit per fold on the other DJs only), plus the corpus.v0 test split alone.
# Baselines:
#   technique: the class prior (train frequencies = the measured prior) and the app's shipped flow_technique.trees.
#   C: the measured prior P(move | deck, bar from B's entry, bar from A's exit, technique) and the rule planner's
#      recipes (craft.rs: B up on bar 0; bass swap at half the blend; a filter on A at 40 %; A out at the end).
# Move metrics: log loss over all bars; move_acc = on bars where the DJ moved, is the top non-none move right;
# prec@rate = rank bars by P(move), take half as many as the DJ really moved, fraction whose top move is the
# DJ's exact move (fewer-but-better: the planner only acts on its most confident bars).
# usage: python c_eval.py LABELS.jsonl EVENTS.jsonl.gz SHIPPED_TREES_DIR OUT_DIR [Q_MIN]
import json, sys, os, gzip, math, collections, pickle
import numpy as np
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

TECH = ['cut', 'fade', 'eq_blend', 'filter', 'echo']
MOVES = ['none', 'fader_up', 'fader_down', 'low_up', 'low_down', 'mid_up', 'mid_down', 'high_up', 'high_down',
         'filter_on', 'filter_off']
LAB, EV, SHIP, OUT = sys.argv[1:5]; QMIN = float(sys.argv[5]) if len(sys.argv) > 5 else 0.3
os.makedirs(OUT, exist_ok=True)
GROUPS = ["electronic", "greek", "hiphop", "pop", "latin", "other"]
K, M = len(TECH), len(MOVES)


def group(s):
    s = (s or "").lower()
    for g, ws in [("greek", ["greek", "laik", "ελλην", "λαϊκ", "λαικ", "bouzouk", "ζεϊμπ", "zeimp", "rebet"]),
                  ("hiphop", ["hip", "rap", "trap", "r&b", "rnb", "open format"]), ("latin", ["reggaeton", "latin", "bachata", "salsa"]),
                  ("pop", ["pop", "80s", "90s", "megamix", "top40", "party", "disco", "funk"]),
                  ("electronic", ["house", "techno", "trance", "drum", "dnb", "edm", "dubstep", "garage", "afro", "amapiano", "breaks", "electro", "minimal", "progressive"])]:
        if any(w in s for w in ws): return GROUPS.index(g)
    return GROUPS.index("other")


def fold(r): return min(abs(math.log2(r * k)) for k in (1, 2, 0.5))
def cam(k): return ((7 * k['pc'] + (9 if k['mode'] == 'min' else 0)) % 12, k['mode'] == 'min')
def steps(a, b):
    (pa, ra), (pb, rb) = cam(a), cam(b); d = min((pa - pb) % 12, (pb - pa) % 12); return min(6, d + (1 if ra != rb else 0))


def pair_x(r):
    """technique.rs `input`, as pilot_rows.py builds it from a corpus.v0 change."""
    A, B, T = r['A'], r['B'], r.get('targets_pseudo') or []
    ba, bb = A.get('bpm_track') or 0, B.get('bpm_track') or 0
    ok = 40 < ba < 220 and 40 < bb < 220
    x = [fold(bb / ba) if ok else 0.0, max(-1, min(1, math.log2(bb / ba))) if ok else 0.0, ba / 100 if ok else 1.25]
    x.append(steps(A['key_window'], B['key_window']) / 6 if A.get('key_window') and B.get('key_window') else -1)
    va = [a['vocal_on'] for a in T if a['role'] == 'A'][-8:]; vb = [a['vocal_on'] for a in T if a['role'] == 'B'][:8]
    x += [sum(va) / len(va) if va else -1, sum(vb) / len(vb) if vb else -1]
    lift = (r.get('transition') or {}).get('energy_lift_db')
    x.append(max(-1, min(1, lift / 10)) if lift is not None else 0.0)
    x.append(group(' '.join(r.get('mix_genres') or []) + ' ' + (r.get('mix_title') or '')) / len(GROUPS))
    x.append(-1)
    return x


def ll(P, y): return float(-np.log(np.clip(P[np.arange(len(y)), y], 1e-9, 1)).mean())


EVS = {}
for l in gzip.open(EV):
    r = json.loads(l); EVS[r['id']] = r
L = [json.loads(l) for l in open(LAB)]
L = [r for r in L if r['ev_id'] in EVS and r['q'] >= QMIN and r['dj']]
for r in L: r['x'] = pair_x(EVS[r['ev_id']])
djs = sorted({r['dj'] for r in L}); perm = np.random.default_rng(7).permutation(len(djs))
DJF = {djs[i]: int(k % 5) for k, i in enumerate(perm)}
res = {'rows': {'changes': len(L), 'djs': len(djs), 'mixes': len({r['mix'] for r in L}), 'q_min': QMIN,
                'tech_hist': dict(collections.Counter(r['tech'] for r in L))}}
print(json.dumps(res['rows']), flush=True)

# ---------------------------------------------------------------- technique prior
from sklearn.ensemble import GradientBoostingClassifier
# v5: changes whose mix is labelled no_technique (the Greek kapsoura crossfade_timing mixes) teach C when to mix,
# not which technique, so the technique heads never train or score on them
LT = [r for r in L if not EVS[r['ev_id']].get('no_technique')]
X = np.array([r['x'] for r in LT], np.float32); Y = np.array([TECH.index(r['tech']) for r in LT])
F = np.array([DJF[r['dj']] for r in LT]); TEST = np.array([r['split'] == 'test' for r in LT])


def fit_ovr(X, Y, n=40, depth=2, leaf=30):
    ms = []
    for c in range(K):
        yy = (Y == c).astype(int)
        if yy.sum() < 2: ms.append(None); continue
        m = GradientBoostingClassifier(n_estimators=n, max_depth=depth, learning_rate=0.1, subsample=0.8, min_samples_leaf=leaf, random_state=c)
        ms.append(m.fit(X, yy))
    return ms


def predict(ms, X):
    Lg = np.stack([m.decision_function(X) if m is not None else np.full(len(X), -8.0) for m in ms], 1)
    Lg -= Lg.max(1, keepdims=True); P = np.exp(Lg); return P / P.sum(1, keepdims=True)


def shrink(P, prior, w): return (1 - w) * P + w * prior


try:
    import technique_io as tech_io
    PS = tech_io.read_multi(os.path.join(SHIP, 'flow_technique.trees'))(X)
    if PS.shape[1] != K: print('shipped classes', PS.shape[1]); PS = None
except Exception as e:
    PS = None; print('shipped trees unreadable', repr(e)[:200])
Pp = np.zeros((len(Y), K)); Pm = np.zeros((len(Y), K)); cfg = []
for k in range(5):
    tr, te = F != k, F == k
    prior = (np.bincount(Y[tr], minlength=K) + 1) / (tr.sum() + K); Pp[te] = prior
    best = None; Fi = F[tr]; Xi, Yi = X[tr], Y[tr]
    for n, depth, leaf in ((30, 2, 30), (60, 2, 30), (60, 3, 20)):
        oof = np.zeros((tr.sum(), K))
        for j in sorted(set(Fi)):
            oof[Fi == j] = predict(fit_ovr(Xi[Fi != j], Yi[Fi != j], n, depth, leaf), Xi[Fi == j])
        for w in (0.0, 0.25, 0.5, 0.75):
            s = ll(shrink(oof, prior, w), Yi)
            if best is None or s < best[0]: best = (s, n, depth, leaf, w)
    Pm[te] = shrink(predict(fit_ovr(X[tr], Y[tr], *best[1:4]), X[te]), prior, best[4]); cfg.append(best[1:])


def tstats(P, m):
    return {'logloss': round(ll(P[m], Y[m]), 4), 'acc': round(float((P[m].argmax(1) == Y[m]).mean()), 4), 'n': int(m.sum())}


allm = np.ones(len(Y), bool)
tech = {s: {'class_prior': tstats(Pp, m), 'model': tstats(Pm, m)} | ({'shipped': tstats(PS, m)} if PS is not None else {})
        for s, m in (('cv_heldout_djs', allm), ('corpus_test_split', TEST)) if m.sum()}
tech['cfg'] = [list(c) for c in cfg]
q = tech['cv_heldout_djs']
tech['ship'] = bool(q['model']['logloss'] < q['class_prior']['logloss'] and q['model']['acc'] >= q['class_prior']['acc']
                    and (PS is None or q['model']['logloss'] < q['shipped']['logloss']))
res['technique'] = tech; print('technique', json.dumps(tech), flush=True)
pickle.dump({'models': fit_ovr(X, Y, *cfg[0][:3]), 'tech': TECH, 'prior': (np.bincount(Y, minlength=K) + 1) / (len(Y) + K),
             'shrink': float(np.median([c[3] for c in cfg]))}, open(f'{OUT}/technique_pilot.pkl', 'wb'))


# ---------------------------------------------------------------- C
def c_rows(rs):
    Xc, y, amt, meta, f, te = [], [], [], [], [], []
    for r in rs:
        ovb = r['ov_beats'] / 4.0; t1 = [float(r['tech'] == t) for t in TECH]
        sd = {d: [b['song_db'] for b in r['bars'] if b['deck'] == d and b['song_db']] for d in 'AB'}
        med = {d: np.median(np.array(v), 0) if v else np.zeros(3) for d, v in sd.items()}
        by = {(b['deck'], b['bar']): b for b in r['bars']}
        for b in r['bars']:
            if b['mask'] or 'move' not in b: continue
            d = b['deck']; o = 'B' if d == 'A' else 'A'
            own = (np.array(b['song_db']) - med[d]).tolist() if b['song_db'] else [0, 0, 0]
            ob = by.get((o, b['bar'])); oth = (np.array(ob['song_db']) - med[o]).tolist() if ob and ob['song_db'] else [0, 0, 0]
            Xc.append([float(d == 'B'), b['bar'], b['bar'] - ovb, ovb] + t1 + [r['x'][0], r['x'][7], r['x'][4], r['x'][5]] + own + oth)
            y.append(MOVES.index(b['move'])); amt.append(abs(b['amount'])); meta.append((d, b['bar'], r['tech'], ovb))
            f.append(DJF[r['dj']]); te.append(r['split'] == 'test')
    return np.array(Xc, np.float32), np.array(y), np.array(amt), meta, np.array(f), np.array(te)


Xc, yc, ac, mc, fc, tc = c_rows(L)
print('C rows', len(yc), dict(collections.Counter(MOVES[i] for i in yc)), flush=True)


def bucket(d, k, ovb): return (d, int(np.clip(k, -3, 4)), int(np.clip(round(k - ovb), -3, 3)))


def prior_fit(meta, y, alpha):
    cnt = collections.defaultdict(lambda: np.zeros(M)); g = (np.bincount(y, minlength=M) + 1.0); g /= g.sum()
    for (d, k, t, ovb), yy in zip(meta, y): cnt[bucket(d, k, ovb) + (t,)][yy] += 1
    cnt = dict(cnt)
    def P(meta2):
        out = np.zeros((len(meta2), M))
        for i, (d, k, t, ovb) in enumerate(meta2):
            c = cnt.get(bucket(d, k, ovb) + (t,)); out[i] = (c + alpha * g) / (c.sum() + alpha) if c is not None else g
        return out
    return P


def rule_move(d, k, t, ovb):
    end = int(round(ovb))
    if d == 'B' and k == 0: return 'fader_up'
    if d == 'A' and k == max(end, 0): return 'fader_down'
    if t == 'eq_blend' and k == max(1, end // 2): return 'low_down' if d == 'A' else 'low_up'
    if t == 'filter' and d == 'A' and k == max(0, int(round(0.4 * end))): return 'filter_on'
    return 'none'


def rule_P(meta, eps):
    out = np.full((len(meta), M), eps / (M - 1))
    for i, m in enumerate(meta): out[i, MOVES.index(rule_move(*m))] = 1 - eps
    return out


import lightgbm as lgb


def lgbm(nl, ne, mcs):
    return lgb.LGBMClassifier(objective='multiclass', num_class=M, num_leaves=nl, n_estimators=ne, learning_rate=0.03,
                              min_child_samples=mcs, subsample=0.8, subsample_freq=1, colsample_bytree=0.8, verbose=-1)


def lgb_P(m, X):
    P = np.full((len(X), M), 1e-6); P[:, m.classes_] = m.predict_proba(X); return P / P.sum(1, keepdims=True)


Pprior = np.zeros((len(yc), M)); Prule = np.zeros((len(yc), M)); Pmod = np.zeros((len(yc), M)); ccfg = []
CAP = ((4, 150, 40), (7, 200, 40), (7, 300, 80))
for k in range(5):
    tr, te = fc != k, fc == k
    mtr = [m for m, t in zip(mc, tr) if t]; mte = [m for m, t in zip(mc, te) if t]
    a = min((ll(prior_fit(mtr, yc[tr], a)(mtr), yc[tr]), a) for a in (1, 2, 5, 10, 20))[1]
    Pprior[te] = prior_fit(mtr, yc[tr], a)(mte)
    e = min((ll(rule_P(mtr, e), yc[tr]), e) for e in (0.05, 0.1, 0.2, 0.3, 0.5))[1]; Prule[te] = rule_P(mte, e)
    best = None; fi = fc[tr]; Xi, yi = Xc[tr], yc[tr]
    for cap in CAP:
        oof = np.zeros((tr.sum(), M))
        for j in sorted(set(fi)):
            oof[fi == j] = lgb_P(lgbm(*cap).fit(Xi[fi != j], yi[fi != j]), Xi[fi == j])
        s = ll(oof, yi)
        if best is None or s < best[0]: best = (s, cap)
    Pmod[te] = lgb_P(lgbm(*best[1]).fit(Xc[tr], yc[tr]), Xc[te]); ccfg.append(best[1])


def mstats(P, m):
    y = yc[m]; P = P[m]; mv = y != 0
    top = 1 + P[:, 1:].argmax(1)
    pm = P[:, 1:].sum(1); n = max(1, int(0.5 * mv.sum())); sel = np.argsort(-pm)[:n]
    return {'logloss': round(ll(P, y), 4), 'move_acc': round(float((top[mv] == y[mv]).mean()), 4),
            'prec@rate': round(float((top[sel] == y[sel]).mean()), 4), 'any_move@rate': round(float(mv[sel].mean()), 4),
            'n_bars': int(len(y)), 'n_moves': int(mv.sum())}


allc = np.ones(len(yc), bool)
C = {s: {'measured_prior': mstats(Pprior, m), 'rule_planner': mstats(Prule, m), 'model': mstats(Pmod, m)}
     for s, m in (('cv_heldout_djs', allc), ('corpus_test_split', tc)) if m.sum()}
C['cfg'] = [list(c) for c in ccfg]
mv = yc != 0; base = np.zeros(len(yc)); pa = np.zeros(len(yc))
for k in range(5):
    tr, te = (fc != k) & mv, (fc == k) & mv
    med = {c: float(np.median(ac[tr & (yc == c)])) for c in set(yc[tr])}
    base[te] = [med.get(c, float(np.median(ac[tr]))) for c in yc[te]]
    reg = lgb.LGBMRegressor(num_leaves=7, n_estimators=200, learning_rate=0.03, min_child_samples=20, verbose=-1)
    reg.fit(np.concatenate([Xc[tr], np.eye(M)[yc[tr]]], 1), ac[tr]); pa[te] = reg.predict(np.concatenate([Xc[te], np.eye(M)[yc[te]]], 1))
C['amount'] = {'mae_class_median': round(float(np.abs(base[mv] - ac[mv]).mean()), 3),
               'mae_model': round(float(np.abs(pa[mv] - ac[mv]).mean()), 3), 'n': int(mv.sum())}
q = C['cv_heldout_djs']
C['ship'] = bool(q['model']['logloss'] < min(q['measured_prior']['logloss'], q['rule_planner']['logloss'])
                 and q['model']['prec@rate'] > max(q['measured_prior']['prec@rate'], q['rule_planner']['prec@rate']))
# per genre (v5 events carry 'genre'; v4 rows are 'v4 corpus') and v4's shipped C on the same out-of-fold bars
# (V4C=path to its c_pilot.pkl). v4 C trained on the v4 rows, so only its rows from other corpora are unseen.
gen = np.array([EVS[r['ev_id']].get('genre') or 'v4 corpus' for r in L for b in r['bars'] if not b['mask'] and 'move' in b])
P4 = None
if os.environ.get('V4C'):
    try: P4 = lgb_P(pickle.load(open(os.environ['V4C'], 'rb'))['model'], Xc)
    except Exception as e: print('v4 C unreadable', repr(e)[:200])
if P4 is not None: C['cv_heldout_djs']['v4_C'] = mstats(P4, allc)
C['per_genre'] = {}
for g in sorted(set(gen)) + ['v5 all']:
    m = gen != 'v4 corpus' if g == 'v5 all' else gen == g
    if m.sum() < 20: continue
    C['per_genre'][g] = {'measured_prior': mstats(Pprior, m), 'model': mstats(Pmod, m)} | ({'v4_C': mstats(P4, m)} if P4 is not None else {})
res['C'] = C; print('C', json.dumps(C), flush=True)
pickle.dump({'model': lgbm(*ccfg[0]).fit(Xc, yc), 'moves': MOVES}, open(f'{OUT}/c_pilot.pkl', 'wb'))
json.dump(res, open(f'{OUT}/c_eval.json', 'w'), indent=1)
