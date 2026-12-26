# decode.py: explain-and-subtract decoder for one mix window.
# usage: decode.py MIXSTEMDIR CANDS.json ORIGDIR OUTDIR T0
#   MIXSTEMDIR has vocals/drums/bass/other.wav of the mix window (htdemucs).
#   CANDS.json = [{artist,title,slug,ok}], originals stems at ORIGDIR/htdemucs/<slug>/<stem>.wav
import sys, json, os, numpy as np, librosa, soundfile as sf
from scipy.optimize import nnls
from concurrent.futures import ProcessPoolExecutor
SR, NF, HOP = 22050, 2048, 512
STEMS = ['vocals', 'drums', 'bass', 'other']
FPS = SR / HOP
BL, BH = int(4 * FPS), int(2 * FPS)          # 4 s blocks, 2 s hop
RATES = np.round(np.arange(0.90, 1.1001, 0.01), 3)
BANDS = [(0, 300), (300, 3000), (3000, 11025)]
melfb = librosa.filters.mel(sr=SR, n_fft=NF, n_mels=64)
freqs = np.linspace(0, SR / 2, NF // 2 + 1)

def load(p):
    y, _ = librosa.load(p, sr=SR, mono=True); return y
def stft(y): return librosa.stft(y, n_fft=NF, hop_length=HOP)
def feat(mag):
    m = np.log1p(100 * (melfb @ (mag ** 2)) ** 0.5)
    f = np.maximum(np.diff(m, axis=1, prepend=m[:, :1]), 0)   # onset-ish
    x = np.vstack([m - m.mean(1, keepdims=True), 2 * f])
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

def analyse(slug):
    """rate search + per-block alignment of one candidate on every stem."""
    mag = G['song'][slug]; sf_ = {k: feat(mag[k]) for k in STEMS}
    T = G['mixf']['vocals'].shape[1]; starts = list(range(0, T - BL + 1, BH))
    # rate: on a sparse subset of blocks, pick the rate with highest summed top-z
    sub = starts[::5]; best = None
    for r in RATES:
        tot = []
        for k in STEMS:
            Y = Ref(stretch(sf_[k], r))
            for s in sub:
                X = G['mixf'][k][:, s:s + BL]
                if np.abs(X).sum() < 1e-3: continue
                tot.append(zscore(xcorr(X, Y))[2])
        sc = np.sort(tot)[-8:].mean() if tot else 0
        if best is None or sc > best[0]: best = (sc, r)
    r = best[1]; out = {'rate': float(r), 'rate_score': float(best[0]), 'blocks': {}}
    for k in STEMS:
        Y = Ref(stretch(sf_[k], r)); res = []
        for s in starts:
            X = G['mixf'][k][:, s:s + BL]
            i, c, z = zscore(xcorr(X, Y)); res.append((s, i, c, z))
        out['blocks'][k] = res
    return slug, out

def main():
    mixdir, cp, origdir, od, t0 = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4], float(sys.argv[5])
    ZHI, ZLO, CMIN = float(os.environ.get('ZHI', 9)), float(os.environ.get('ZLO', 6)), float(os.environ.get('CMIN', 0.3))
    os.makedirs(od, exist_ok=True)
    cands = json.load(open(cp)); init(mixdir, cands, origdir)
    slugs = list(G['song'])
    with ProcessPoolExecutor(min(14, len(slugs))) as ex: al = dict(ex.map(analyse, slugs))
    json.dump(al, open(f'{od}/align_raw.json', 'w'))
    T = G['mix']['vocals'].shape[1]
    # accept blocks: strong z, or moderate z consistent with a neighbouring accepted block's offset
    acc = {}
    for sl, a in al.items():
        r = a['rate']
        for k in STEMS:
            b = a['blocks'][k]; ok = [z >= ZHI and c >= CMIN for (s, i, c, z) in b]
            off = [i - s for (s, i, c, z) in b]   # song frame (stretched) - mix frame
            for _ in range(3):
                for j in range(len(b)):
                    if ok[j] or b[j][3] < ZLO or b[j][2] < CMIN * 0.8: continue
                    for n in (j - 1, j + 1):
                        if 0 <= n < len(b) and ok[n] and abs(off[n] - off[j]) <= 3: ok[j] = True
            acc[(sl, k)] = [(b[j][0], b[j][1]) for j in range(len(b)) if ok[j]]
    # gain/EQ fit per stem, per block, per band, NNLS over active layers; overlap-add with hop
    layers = {}; expl = {k: np.zeros(T) for k in STEMS}; tot = {k: (G['mix'][k] ** 2).sum(0) for k in STEMS}
    resid = {k: G['mix'][k].copy() for k in STEMS}; share = {}
    starts = list(range(0, T - BL + 1, BH))
    for k in STEMS:
        M = G['mix'][k]; fitsum = np.zeros_like(M); wsum = np.zeros(T)
        perlayer = {}
        for s in starts:
            act = []
            for sl in slugs:
                for (bs, i) in acc.get((sl, k), []):
                    if bs == s: act.append((sl, i))
            wsum[s:s + BL] += 1
            if not act: continue
            preds = []
            for sl, i in act:
                r = al[sl]['rate']; S = G['song'][sl][k]
                src = (i + np.arange(BL)) * r; idx = np.clip(np.round(src).astype(int), 0, S.shape[1] - 1)
                preds.append(S[:, idx])
            blockfit = np.zeros((M.shape[0], BL))
            for bi, (lo, hi) in enumerate(BANDS):
                fm = (freqs >= lo) & (freqs < hi)
                A = np.stack([p[fm].ravel() for p in preds], 1); y = M[fm, s:s + BL].ravel()
                g, _ = nnls(A.astype(np.float64), y.astype(np.float64))
                for li, (sl, i) in enumerate(act):
                    perlayer.setdefault((sl, k), []).append((s, i, bi, float(g[li])))
                    blockfit[fm] += g[li] * preds[li][fm]
            fitsum[:, s:s + BL] += blockfit
        fit = fitsum / np.maximum(wsum, 1)
        fit = np.minimum(fit, M)            # never explain more than is there
        resid[k] = M - fit
        expl[k] = tot[k] - (resid[k] ** 2).sum(0)
        for key, v in perlayer.items(): layers[key] = v
        # per-layer explained energy share (for counting layers at once): reuse blockwise fits
    # build score
    def ts(f): return round(t0 + f / FPS, 2)
    score = []
    for (sl, k), v in sorted(layers.items()):
        r = al[sl]['rate']; c = next(c for c in cands if c.get('slug') == sl)
        blocks = sorted({(s, i) for (s, i, bi, g) in v})
        segs = []
        for s, i in blocks:
            mt = s / FPS; st = i * r / FPS   # song seconds at block start
            a = st - r * mt
            if segs and abs(segs[-1]['_a'] - a) < 0.15 and s / FPS - segs[-1]['_end'] <= 2.01:
                segs[-1]['_end'] = (s + BL) / FPS
            else:
                segs.append({'_a': a, '_start': mt, '_end': (s + BL) / FPS})
        seg_out = [{'mix_start': round(t0 + q['_start'], 2), 'mix_end': round(t0 + q['_end'], 2),
                    'song_start': round(q['_a'] + r * q['_start'], 2), 'song_end': round(q['_a'] + r * q['_end'], 2)}
                   for q in segs]
        curves = {}
        for (s, i, bi, g) in v:
            curves.setdefault(ts(s + BL / 2), [None, None, None])[bi] = round(20 * np.log10(g + 1e-6), 1)
        zs = [z for (s_, i_, c_, z) in al[sl]['blocks'][k]]
        score.append({'song': {'artist': c['artist'], 'title': c['title'], 'source': c.get('url'), 'slug': sl},
                      'stem': k, 'rate': r, 'pitch_shift_st': None, 'segments': seg_out,
                      'eq_curve_db': {'t': list(curves), 'bands_hz': BANDS, 'low_mid_high': list(curves.values())},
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
                if s <= q * sec + sec // 2 < s + BL and g > 0.05: songs.add(sl)
        per_sec.append({'t': round(t0 + q, 1), 'explained': round(float(ex_ / (et + 1e-9)), 3), 'songs': sorted(songs)})
    cov = {'energy_explained_total': round(sum(X.values()) / sum(E.values()), 4),
           'per_stem': {k: round(X[k] / E[k], 4) for k in STEMS},
           'seconds_ge50pct': round(np.mean([p['explained'] >= 0.5 for p in per_sec]), 4)}
    json.dump({'t0': t0, 'duration': T / FPS, 'coverage': cov, 'layers': score, 'per_second': per_sec,
               'rates': {s: al[s]['rate'] for s in al}}, open(f'{od}/score_iter.json', 'w'), indent=1)
    # residual audio (mix phase) for the next iteration
    for k in STEMS:
        y = load(f'{mixdir}/{k}.wav'); Z = stft(y); ph = np.exp(1j * np.angle(Z))
        sf.write(f'{od}/resid_{k}.wav', librosa.istft(resid[k] * ph, hop_length=HOP, length=len(y)), SR)
        # explained part per stem for layer previews
        sf.write(f'{od}/expl_{k}.wav', librosa.istft((G['mix'][k] - resid[k]) * ph, hop_length=HOP, length=len(y)), SR)
    print(json.dumps(cov))
if __name__ == '__main__': main()
