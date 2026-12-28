# lane_learn.py: a learned lane reader on top of deckfit's per-beat curves, to raise recall at the same gate.
# Per deck (EQ / filter lanes) or per transition (bass swap, echo), features summarise the decoded curves over the
# span: run lengths past several cut depths at two confidence levels, the deepest conf-weighted 4- and 8-beat mean
# of each band group's deviation relative to the deck's fader (a per-band adaptive prior: the depth a band needs
# scales with how well it is observed), the filter value runs, band-shape contrasts (a filter tilts the bands, an
# EQ notches one: they are read jointly), the likelihood-ratio check, and the echo delay-line residual tests.
# A small gradient-boosted model per lane; its threshold is chosen on out-of-fold tuning predictions so that
# synthetic precision >= P_MIN and UnmixDB false alarms per change <= FA_MAX; then scored on held-out sets.
# usage: python lane_learn.py TRAIN_SYNTH_DIRS(,) TRAIN_UNMIX.jsonl TEST_SYNTH_DIRS(,) TEST_UNMIX.jsonl OUT_DIR
import json, os, sys, glob, pickle
import numpy as np
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

LANES = ['eq_low', 'eq_mid', 'eq_high', 'filter', 'bass_swap', 'echo']
GRP = {'low': [0, 1, 2], 'mid': [3, 4, 5, 6], 'high': [7, 8, 9, 10]}
P_MIN, FA_MAX = float(os.environ.get('P_MIN', 0.85)), float(os.environ.get('FA_MAX', 0.04))
AUD = -14.0


def maxrun(m):
    best = cur = 0
    for x in m:
        cur = cur + 1 if x else 0; best = max(best, cur)
    return best


def roll_min(v, w, k):
    out = []
    for i in range(0, max(1, len(v) - k + 1)):
        ww = w[i:i + k]; vv = v[i:i + k]
        if ww.sum() > 1e-6: out.append(float((ww * vv).sum() / ww.sum()))
    return min(out) if out else 0.0


def deck_feats(rec, d):
    cur = rec['decks'][d]; j0, j1 = rec['span']; cur = cur[j0:j1]
    lr = np.array(rec.get('lr', [0] * len(rec['decks'][d]))[j0:j1] + [0] * 0)
    n = len(cur); f = {}
    ok = np.array([c is not None for c in cur])
    conf = np.array([c['conf'] if c else 0.0 for c in cur]); fad = np.array([c['fader_db'] if c else -30.0 for c in cur])
    aud = fad > AUD
    f['n'] = n; f['none'] = float(1 - ok.mean()) if n else 1.0; f['conf_mean'] = float(conf[aud].mean()) if aud.any() else 0.0
    f['aud_frac'] = float(aud.mean()) if n else 0.0; f['lr_mean'] = float(lr.mean()) if len(lr) else 0.0
    f['lr_max4'] = -roll_min(-lr, np.ones(len(lr)), 4) if len(lr) else 0.0
    rel = {}
    for g, idx in GRP.items():
        v = np.array([c[g] if c else 0.0 for c in cur])
        for th in (-6, -9, -12, -18):
            for cm in (0.2, 0.35):
                f[f'{g}_run{th}_{cm}'] = maxrun((v <= th) & (conf >= cm) & aud)
        r = np.array([np.mean([c['dev'][k] for k in idx]) - c['fader_db'] if c and 'dev' in c else 0.0 for c in cur])
        rel[g] = r; w = conf * aud
        f[f'{g}_rel4'] = roll_min(r, w, 4); f[f'{g}_rel8'] = roll_min(r, w, 8)
        f[f'{g}_step_min4'] = roll_min(v, w, 4)
    fv = np.array([c['filter'] if c else 0.0 for c in cur]); w = conf * aud
    for th in (0.2, 0.3, 0.5):
        f[f'f_run{th}'] = maxrun((np.abs(fv) >= th) & (conf >= 0.2) & aud)
        f[f'f_lp_run{th}'] = maxrun((fv <= -th) & (conf >= 0.2) & aud)
        f[f'f_hp_run{th}'] = maxrun((fv >= th) & (conf >= 0.2) & aud)
    f['f_min4'] = roll_min(fv, w, 4); f['f_max4'] = -roll_min(-fv, w, 4)
    f['tilt_hi4'] = roll_min(rel['high'] - rel['mid'], w, 4); f['tilt_lo4'] = roll_min(rel['low'] - rel['mid'], w, 4)
    f['tilt_hi8'] = roll_min(rel['high'] - rel['mid'], w, 8); f['tilt_lo8'] = roll_min(rel['low'] - rel['mid'], w, 8)
    f['notch_mid4'] = roll_min(rel['mid'] - 0.5 * (rel['low'] + rel['high']), w, 4)
    # first beat of the deepest low cut (for the swap timing)
    lowcut = (np.array([c['low'] if c else 0.0 for c in cur]) <= -9) & aud
    f['low_on'] = int(np.argmax(lowcut)) if lowcut.any() else -1
    f['low_last'] = int(n - 1 - np.argmax(lowcut[::-1])) if lowcut.any() else -1
    return f


def echo_feats(rec):
    e = rec.get('echo') or {}
    return {k: float(e.get(k) or 0.0) for k in ('gain', 'share', 'gain2', 'share_db', 'decay', 'cont', 'early')} | \
           {'d2_half': float(e.get('d2') == 0.5), 'd2_one': float(e.get('d2') == 1.0)}


def rows(rec):
    """-> {lane: [(deck, feats)]}"""
    fa, fb = deck_feats(rec, 'A'), deck_feats(rec, 'B')
    out = {}
    for k in ('eq_low', 'eq_mid', 'eq_high', 'filter'):
        out[k] = [('A', dict(fa, deckB=0)), ('B', dict(fb, deckB=1))]
    sw = {('A_' + k): v for k, v in fa.items() if k.startswith('low') or k.startswith('tilt_lo')}
    sw.update({('B_' + k): v for k, v in fb.items() if k.startswith('low') or k.startswith('tilt_lo')})
    sw['gap'] = abs(fa['low_on'] - fb['low_last']) if fa['low_on'] >= 0 and fb['low_last'] >= 0 else 99
    out['bass_swap'] = [('AB', sw)]
    out['echo'] = [('A', dict(echo_feats(rec), **{'A_' + k: fa[k] for k in ('aud_frac', 'conf_mean')}))]
    return out


def gain_at(c, t):
    p = c.get('gain') or [[0, 1.0]]
    return float(np.interp(t, [q[0] for q in p], [q[1] for q in p]))


def labels(gt):
    """{lane: set(decks)}; an echo counts only when the send beat is heard (the deck's pre-gain at least 0.3 then:
    the engine's pre-gain feeds the echo, a send under a faded-out deck rings at -20 dB or less)."""
    L = {}
    for k, v in gt['lanes'].items():
        if k == 'bass_swap': L[k] = {'AB'}; continue
        if k == 'echo':
            bp = 60 / gt['bpm']
            v = [x for x in v if gain_at(gt['curves'][x[0]], x[1] - bp / 2) >= 0.3]
            if not v: continue
        L[k] = {x[0] for x in v}
    return L


def load_synth(dirs, fitname):
    out = []
    for D in dirs:
        for d in sorted(glob.glob(D + '/[sp]0*')):
            if os.path.exists(f'{d}/{fitname}') and os.path.exists(d + '/gt.json'):
                out.append((json.load(open(f'{d}/{fitname}')), json.load(open(d + '/gt.json'))))
    return out


def table(items, lane):
    X, y, grp = [], [], []
    for gi, (rec, gt) in enumerate(items):
        L = labels(gt) if gt else {}
        for deck, f in rows(rec)[lane]:
            X.append(f); y.append(int(deck in L.get(lane, set()) if lane != 'bass_swap' else lane in L)); grp.append(gi)
    keys = sorted(X[0]) if X else []
    return np.array([[x[k] for k in keys] for x in X], float), np.array(y), np.array(grp), keys


def model():
    import lightgbm as lgb
    return lgb.LGBMClassifier(n_estimators=250, learning_rate=0.04, num_leaves=8, min_child_samples=10,
                              subsample=0.8, subsample_freq=1, colsample_bytree=0.7, reg_lambda=1.0, verbose=-1)


def score_items(items_s, items_u, lane, mdl, keys, th):
    """Per-render P/R on synth (a render is found when the lane fires on the right deck; firing on a wrong deck
    is a false positive) and false alarms per change on UnmixDB (any firing)."""
    tp = fp = fn = 0
    for rec, gt in items_s:
        L = labels(gt); want = L.get(lane, set())
        rs = rows(rec)[lane]
        p = mdl.predict_proba(np.array([[f[k] for k in keys] for _, f in rs]))[:, 1]
        hit = {d for (d, _), q in zip(rs, p) if q >= th}
        if want:
            if hit & want: tp += 1
            else: fn += 1
            if hit - want: fp += 1
        elif hit: fp += 1
    fa = 0
    for rec, _ in items_u:
        rs = rows(rec)[lane]
        p = mdl.predict_proba(np.array([[f[k] for k in keys] for _, f in rs]))[:, 1]
        fa += bool((p >= th).any())
    return {'P': round(tp / max(tp + fp, 1), 3), 'R': round(tp / max(tp + fn, 1), 3), 'tp': tp, 'fp': fp, 'fn': fn,
            'fa': round(fa / max(len(items_u), 1), 3)}


def choose_threshold(items_s, items_u, lane, keys, seed=0):
    """Out-of-fold predictions over the tuning renders (grouped by render) and the UnmixDB changes, then the
    lowest threshold meeting P >= P_MIN and FA <= FA_MAX."""
    Xs, ys, gs, _ = table(items_s, lane); Xu, yu, gu, _ = table(items_u, lane)
    X = np.concatenate([Xs, Xu]); y = np.concatenate([ys, yu]); g = np.concatenate([gs, gu + len(items_s)])
    src = np.concatenate([np.zeros(len(ys)), np.ones(len(yu))])
    rng = np.random.default_rng(seed); fold = rng.integers(0, 5, g.max() + 1)[g]
    oof = np.zeros(len(y))
    for k in range(5):
        tr, te = fold != k, fold == k
        m = model().fit(X[tr], y[tr]); oof[te] = m.predict_proba(X[te])[:, 1]
    best = None
    for th in np.arange(0.05, 0.96, 0.025):
        tp = fp = fn = 0
        for gi in np.unique(gs):
            mk = (g == gi) & (src == 0); hit = oof[mk] >= th; want = y[mk] == 1
            if want.any():
                tp += int((hit & want).any()); fn += int(not (hit & want).any()); fp += int((hit & ~want).any())
            elif hit.any(): fp += 1
        fa = np.mean([(oof[(g == gi) & (src == 1)] >= th).any() for gi in np.unique(gu + len(items_s))]) if len(gu) else 0
        P = tp / max(tp + fp, 1); R = tp / max(tp + fn, 1)
        if P >= P_MIN and fa <= FA_MAX and (best is None or R > best[1]): best = (float(th), R, P, float(fa))
    return best, X, y


def rule_score(items_s, items_u, lane, p):
    """The rule lanes (lanes.py at the swept operating point) on the same items and labels."""
    import lanes as LN
    tp = fp = fn = 0
    for rec, gt in items_s:
        want = labels(gt).get(lane, set())
        hit = {e[0] for e in LN.events(rec, span=tuple(rec['span']), p=p, echo=rec.get('echo'))[lane]}
        if lane == 'bass_swap': hit = {'AB'} if hit else set()
        if want:
            if hit & want: tp += 1
            else: fn += 1
            if hit - want: fp += 1
        elif hit: fp += 1
    fa = sum(bool(LN.events(r, span=tuple(r['span']), p=p, echo=r.get('echo'))[lane]) for r, _ in items_u)
    return {'P': round(tp / max(tp + fp, 1), 3), 'R': round(tp / max(tp + fn, 1), 3), 'tp': tp, 'fp': fp, 'fn': fn,
            'fa': round(fa / max(len(items_u), 1), 3)}


def rules_main(tes, teu, sweep):
    best = json.load(open(sweep))['best']
    Es = load_synth(tes.split(','), os.environ.get('TEST_FITNAME', 'fit.json')); Eu = [(json.loads(l), None) for l in open(teu)]
    return {k: rule_score(Es, Eu, k, b['p']) for k, b in best.items() if b}


if __name__ == '__main__' and sys.argv[1] == 'rules':
    print(json.dumps(rules_main(sys.argv[2], sys.argv[3], sys.argv[4]), indent=1))
elif __name__ == '__main__':
    trs, train_real, tes, teu, out = sys.argv[1:6]
    fitname = os.environ.get('FITNAME', 'fit.json')
    Ts = load_synth(trs.split(','), fitname); Tu = [(json.loads(l), None) for l in open(train_real)]
    Es = load_synth(tes.split(','), os.environ.get('TEST_FITNAME', fitname)); Eu = [(json.loads(l), None) for l in open(teu)]
    print('train', len(Ts), len(Tu), 'test', len(Es), len(Eu), flush=True)
    os.makedirs(out, exist_ok=True); res = {}
    for lane in LANES:
        best, X, y = choose_threshold(Ts, Tu, lane, None)
        _, _, _, keys = table(Ts[:1], lane)
        if best is None:
            res[lane] = {'th': None, 'note': 'no threshold meets the gate on tuning'}; print(lane, res[lane]); continue
        m = model().fit(X, y)
        r = score_items(Es, Eu, lane, m, keys, best[0])
        r.update({'th': round(best[0], 3), 'tune_R': round(best[1], 3), 'tune_P': round(best[2], 3), 'tune_fa': round(best[3], 3),
                  'ship': r['P'] >= 0.8 and r['fa'] <= 0.05})
        res[lane] = r; print(lane, r, flush=True)
        pickle.dump({'model': m, 'keys': keys, 'th': best[0]}, open(f'{out}/{lane}.pkl', 'wb'))
    json.dump(res, open(f'{out}/heldout_learned.json', 'w'), indent=1)

