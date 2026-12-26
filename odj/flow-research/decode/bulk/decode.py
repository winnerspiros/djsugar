# decode.py: explain-and-subtract decoder for one mix window.
# usage: decode.py MIXSTEMDIR CANDS.json ORIGDIR OUTDIR T0
#   MIXSTEMDIR has vocals/drums/bass/other.wav of the mix window (htdemucs).
#   CANDS.json = [{artist,title,slug,ok}], originals stems at ORIGDIR/htdemucs/<slug>/<stem>.wav
import sys, json, os, collections, numpy as np, librosa, soundfile as sf
from scipy.optimize import nnls
from concurrent.futures import ProcessPoolExecutor
SR, NF, HOP = 22050, 2048, 512
STEMS = ['vocals', 'drums', 'bass', 'other']
FPS = SR / HOP
BL, BH = int(4 * FPS), int(2 * FPS)          # 4 s blocks, 2 s hop
RATES = np.round(np.arange(0.80, 1.2501, 0.01), 3)
BANDS = [(0, 300), (300, 3000), (3000, 11025)]
melfb = librosa.filters.mel(sr=SR, n_fft=NF, n_mels=64)
freqs = np.linspace(0, SR / 2, NF // 2 + 1)

def load(p):
    y, _ = librosa.load(p, sr=SR, mono=True); return y
def stft(y): return librosa.stft(y, n_fft=NF, hop_length=HOP)
def feat(mag):
    from scipy.ndimage import uniform_filter1d
    m = np.log1p(100 * (melfb @ (mag ** 2)) ** 0.5)
    hp = m - uniform_filter1d(m, int(FPS), axis=1)            # remove static timbre, keep notes/rhythm
    f = np.maximum(np.diff(m, axis=1, prepend=m[:, :1]), 0)
    x = np.vstack([hp, f - uniform_filter1d(f, int(FPS), axis=1)])
    return x.astype(np.float32)
def stretch(x, r):   # song played at rate r: mix frame j <- song frame j*r
    n = int(x.shape[1] / r); src = np.arange(n) * r
    i0 = np.floor(src).astype(int); w = src - i0; i1 = np.minimum(i0 + 1, x.shape[1] - 1)
    return x[:, i0] * (1 - w) + x[:, i1] * w

class Ref:
    def __init__(s, Y):
        s.N = Y.shape[1]; s.n = 1 << int(np.ceil(np.log2(s.N + BL)))
        s.FY = np.fft.rfft(Y, s.n, axis=1)
        e = np.concatenate([[0], np.cumsum((Y ** 2).sum(0))]); s.wn = np.sqrt(np.maximum(e[BL:] - e[:-BL], 1e-9))
def xcorr(X, R):
    """normalized xcorr of block X (B,BL) over all lags of ref R; corr per lag."""
    L = X.shape[1]
    if R.N < L: return np.zeros(1)
    FX = np.fft.rfft(X[:, ::-1], R.n, axis=1)
    c = np.fft.irfft((FX * R.FY).sum(0), R.n)[L - 1:R.N]
    return c / (np.linalg.norm(X) + 1e-9) / R.wn

def zscore(c):
    i = int(np.argmax(c)); med = np.median(c); mad = np.median(np.abs(c - med)) * 1.4826 + 1e-9
    return i, float(c[i]), float((c[i] - med) / mad)

G = {}
def init(mixdir, cands, origdir):
    G['mix'] = {k: np.abs(stft(load(f'{mixdir}/{k}.wav'))) for k in STEMS}
    G['mixf'] = {k: feat(G['mix'][k]) for k in STEMS}
    G['song'] = {}
    for c in cands:
        if not c.get('ok'): continue
        d = f"{origdir}/htdemucs/{c['slug']}"
        G['song'][c['slug']] = {k: np.abs(stft(load(f'{d}/{k}.wav'))).astype(np.float32) for k in STEMS}

def analyse(arg):
    """anchored tracking: shazam anchors -> rate -> per-block lag (joint over stems) with loop/jump search."""
    slug, anchors = arg
    mag = G['song'][slug]; sf_ = {k: feat(mag[k]) for k in STEMS}
    T = G['mixf']['vocals'].shape[1]; starts = list(range(0, T - BL + 1, BH))
    mix_on = {k: [float((G['mix'][k][:, s:s + BL] ** 2).sum()) for s in starts] for k in STEMS}
    tot = {k: np.median([e for e in mix_on[k] if e > 0] or [1]) for k in STEMS}
    def joint(r, only=None):
        refs = {k: Ref(stretch(sf_[k], r)) for k in STEMS}; C = {}
        for j, s in enumerate(starts):
            if only is not None and j not in only: continue
            per = {}
            for k in STEMS:
                X = G['mixf'][k][:, s:s + BL]
                per[k] = xcorr(X, refs[k]) if mix_on[k][j] > 0.05 * tot[k] else None
            n = min(len(v) for v in per.values() if v is not None) if any(v is not None for v in per.values()) else 1
            vs = [v[:n] for v in per.values() if v is not None]
            jc = np.mean(vs, 0) if vs else np.zeros(n)
            med = np.median(jc); mad = np.median(np.abs(jc - med)) * 1.4826 + 1e-9
            C[j] = (jc, (jc - med) / mad, {k: (v[:n] if v is not None else None) for k, v in per.items()})
        return C
    # rate: score anchors' blocks at predicted lag (+-0.7 s) for each rate
    def anchor_blocks(r):
        out = []
        for (t, off) in anchors:
            j = min(range(len(starts)), key=lambda q: abs(starts[q] - t * FPS))
            out.append((j, None if off is None else int(round(off * FPS / r - t * FPS))))   # stretched song frame - mix frame
        return out
    best = None; aj = {j for j, _ in anchor_blocks(1.0)}
    if not aj: return slug, {'rate': 1.0, 'rate_score': 0, 'blocks': {}}
    for r in RATES:
        C = joint(r, aj); sc = []
        for j, off in anchor_blocks(r):
            jc, z, _ = C[j]
            if off is None: lo, hi = 0, len(z)
            else: i = starts[j] + off; lo, hi = max(0, i - 300), min(len(z), i + 300)
            sc.append(z[lo:hi].max() if hi > lo else 0)
        v = float(np.mean(sc)) if sc else 0
        if best is None or v > best[0]: best = (v, r)
    sc, r = best; C = joint(r)
    W = 30; res = {}
    for j0, off0 in anchor_blocks(r):
        for dirn in (1, -1):
            off = off0; gap = 0; j = j0; first = True
            if off is None: off = int(np.argmax(C[j0][1])) - starts[j0]
            while 0 <= j < len(starts) and gap < 6:
                jc, z, per = C[j]; i = starts[j] + off
                w_ = 300 if first else W; first = False
                lo, hi = max(0, i - w_), min(len(z), i + w_)
                ok = False
                if hi > lo:
                    q = lo + int(np.argmax(z[lo:hi]))
                    if z[q] >= 4.5: off, ok = q - starts[j], True
                if not ok:
                    q = int(np.argmax(z))
                    if z[q] >= 9: off, ok = q - starts[j], True    # jump / loop / re-cue
                if ok:
                    gap = 0; i = starts[j] + off
                    rec = (float(z[i]), int(i), {k: (float(v[i]) if v is not None and i < len(v) else None) for k, v in per.items()})
                    if j not in res or res[j][0] < rec[0]: res[j] = rec
                else: gap += 1
                j += dirn
    return slug, {'rate': float(r), 'rate_score': float(sc), 'blocks': {str(starts[j]): v for j, v in sorted(res.items())}}

def main():
    mixdir, cp, origdir, od, t0 = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4], float(sys.argv[5])
    ZHI, ZLO, CMIN = float(os.environ.get('ZHI', 9)), float(os.environ.get('ZLO', 6)), float(os.environ.get('CMIN', 0.3))
    os.makedirs(od, exist_ok=True)
    cands = json.load(open(cp)); init(mixdir, cands, origdir)
    slugs = list(G['song'])
    anch = {c['slug']: [(h[1], h[2]) for h in c['hits']] for c in cands if c.get('ok')}
    with ProcessPoolExecutor(max(1, min(os.cpu_count(), len(slugs)))) as ex: al = dict(ex.map(analyse, [(sl, anch[sl]) for sl in slugs]))
    json.dump(al, open(f'{od}/align_raw.json', 'w'))
    T = G['mix']['vocals'].shape[1]
    acc = {}
    SC = float(os.environ.get('SCMIN', 0.25))
    for sl, a in al.items():
        for sb, (z, i, per) in a['blocks'].items():
            for k in STEMS:
                if per.get(k) is not None and per[k] >= SC: acc.setdefault((sl, k), []).append((int(sb), i))
    # gain/EQ fit at ~beat resolution: sub-blocks of GB frames; each sub-block uses the lag of the nearest accepted block,
    # refined +-4 frames; NNLS per band over all layers active there.
    GB = int(os.environ.get('GB', 20))  # ~0.46 s
    layers = {}; expl = {k: np.zeros(T) for k in STEMS}; tot = {k: (G['mix'][k] ** 2).sum(0) for k in STEMS}
    resid = {k: G['mix'][k].copy() for k in STEMS}
    starts = list(range(0, T - BL + 1, BH))
    for k in STEMS:
        M = G['mix'][k]; fit = np.zeros_like(M); perlayer = {}
        lagmap = {}
        for sl in slugs:
            for (bs, i) in acc.get((sl, k), []): lagmap.setdefault(sl, {})[bs] = i - bs
        for g0 in range(0, T, GB):
            g1 = min(T, g0 + GB); c = (g0 + g1) / 2; act = []
            for sl, lm in lagmap.items():
                near = [bs for bs in lm if bs <= c < bs + BL]
                if not near: continue
                bs = min(near, key=lambda b: abs(b + BL / 2 - c)); act.append((sl, lm[bs]))
            if not act: continue
            preds = []; lags = []
            for sl, lag in act:
                r = al[sl]['rate']; S = G['song'][sl][k]; best = None
                for d in range(-4, 5):
                    src = (np.arange(g0, g1) + lag + d) * r; idx = np.clip(np.round(src).astype(int), 0, S.shape[1] - 1)
                    P = S[:, idx]; sc = float((P * M[:, g0:g1]).sum() / (np.linalg.norm(P) + 1e-9))
                    if best is None or sc > best[0]: best = (sc, P, lag + d)
                preds.append(best[1]); lags.append(best[2])
            for bi, (lo, hi) in enumerate(BANDS):
                fm = (freqs >= lo) & (freqs < hi)
                A = np.stack([q[fm].ravel() for q in preds], 1); y = M[fm, g0:g1].ravel()
                g, _ = nnls(A.astype(np.float64), y.astype(np.float64))
                for li, (sl, _) in enumerate(act):
                    perlayer.setdefault((sl, k), []).append((g0, lags[li] + g0, bi, float(g[li])))
                    fit[fm, g0:g1] += g[li] * preds[li][fm]
        fit = np.minimum(fit, M)
        resid[k] = M - fit
        expl[k] = tot[k] - (resid[k] ** 2).sum(0)
        layers.update(perlayer)
    # build score
    def ts(f): return round(t0 + f / FPS, 2)
    score = []
    for (sl, k), v in sorted(layers.items()):
        r = al[sl]['rate']; c = next(c for c in cands if c.get('slug') == sl)
        gsum = collections.defaultdict(float)
        for (s, i, bi, g) in v: gsum[(s, i)] += g
        blocks = sorted(b for b, g in gsum.items() if g > 0.02)   # layer audible in this sub-block
        segs = []
        for s, i in blocks:
            mt = s / FPS; st = i * r / FPS   # song seconds at sub-block start
            a = st - r * mt
            if segs and abs(segs[-1]['_a'] - a) < 0.12 and s / FPS - segs[-1]['_end'] <= 0.6:
                segs[-1]['_end'] = (s + GB) / FPS
            else:
                segs.append({'_a': a, '_start': mt, '_end': (s + GB) / FPS})
        seg_out = [{'mix_start': round(t0 + q['_start'], 2), 'mix_end': round(t0 + q['_end'], 2),
                    'song_start': round(q['_a'] + r * q['_start'], 2), 'song_end': round(q['_a'] + r * q['_end'], 2)}
                   for q in segs]
        curves = {}
        for (s, i, bi, g) in v:
            curves.setdefault(ts(s), [None, None, None])[bi] = round(20 * np.log10(g + 1e-6), 1)
        zs = [v[0] for v in al[sl]['blocks'].values()] or [0]
        score.append({'song': {'artist': c['artist'], 'title': c['title'], 'source': 'ytsearch1: artist title', 'shazam_key': c.get('key'), 'slug': sl},
                      'stem': k, 'rate': r, 'pitch_shift_st': None, 'segments': seg_out,
                      'gain_curve_resolution_s': round(GB / FPS, 3), 'eq_curve_db': {'t': list(curves), 'bands_hz': BANDS, 'low_mid_high': list(curves.values())},
                      'fx': None, 'confidence_max_z': round(max(zs), 1)})
    # coverage
    E = {k: float(tot[k].sum()) for k in STEMS}; X = {k: float(np.maximum(expl[k], 0).sum()) for k in STEMS}
    sec = int(FPS); nsec = T // sec
    per_sec = []
    for q in range(nsec):
        sl_ = slice(q * sec, (q + 1) * sec)
        et = sum(tot[k][sl_].sum() for k in STEMS); ex_ = sum(np.maximum(expl[k][sl_], 0).sum() for k in STEMS)
        songs = set()
        for (sl, k), v in layers.items():
            for (s, i, bi, g) in v:
                if s <= q * sec + sec // 2 < s + GB and g > 0.05: songs.add(sl)
        per_sec.append({'t': round(t0 + q, 1), 'explained': round(float(ex_ / (et + 1e-9)), 3), 'songs': sorted(songs)})
    ev = []
    for k in STEMS:
        cur = None
        for g0 in range(0, T, GB):
            e = tot[k][g0:g0 + GB].sum(); r_ = (resid[k][:, g0:g0 + GB] ** 2).sum()
            loud = e > 0.1 * np.median(tot[k]) * GB
            bad = loud and r_ / (e + 1e-9) > 0.5
            if bad: cur = [g0, g0 + GB, [r_ / (e + 1e-9)]] if cur is None else [cur[0], g0 + GB, cur[2] + [r_ / (e + 1e-9)]]
            elif cur: ev.append({'stem': k, 'start': ts(cur[0]), 'end': ts(cur[1]), 'resid_frac': round(float(np.mean(cur[2])), 2)}); cur = None
        if cur: ev.append({'stem': k, 'start': ts(cur[0]), 'end': ts(cur[1]), 'resid_frac': round(float(np.mean(cur[2])), 2)})
    cov = {'energy_explained_total': round(sum(X.values()) / sum(E.values()), 4),
           'per_stem': {k: round(X[k] / E[k], 4) for k in STEMS},
           'seconds_ge50pct': round(np.mean([p['explained'] >= 0.5 for p in per_sec]), 4)}
    json.dump({'t0': t0, 'duration': T / FPS, 'coverage': cov, 'layers': score, 'per_second': per_sec, 'residual_events': ev,
               'rates': {s: al[s]['rate'] for s in al}}, open(f'{od}/score_iter.json', 'w'), indent=1)
    # residual audio (mix phase) for the next iteration
    for k in ([] if os.environ.get('NOAUDIO') else STEMS):
        y = load(f'{mixdir}/{k}.wav'); Z = stft(y); ph = np.exp(1j * np.angle(Z))
        sf.write(f'{od}/resid_{k}.wav', librosa.istft(resid[k] * ph, hop_length=HOP, length=len(y)), SR)
        # explained part per stem for layer previews
        sf.write(f'{od}/expl_{k}.wav', librosa.istft((G['mix'][k] - resid[k]) * ph, hop_length=HOP, length=len(y)), SR)
    print(json.dumps(cov))
if __name__ == '__main__': main()
