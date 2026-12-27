# unmix_eval.py: run the translator's alignment + gain/fade + time-scale + effect lanes on UnmixDB
# mixes and score them against the ground-truth labels.
# usage: unmix_eval.py SETDIR [SETDIR...] > results.jsonl ; then report.py results.jsonl
# SETDIR = an unzipped mixotic-setNNN-excerpts dir (mixes/*.mp3 + *.labels.txt, refsongs/*.mp3).
# Lanes decoded per track: start offset (cue), speed (tempo), fade-in / fade-out ramps (gain lane),
# time-scale mode (none/resample/stretch) and the mix's effect class (none/bass/compressor/distortion).
import sys, os, json, glob, subprocess, numpy as np
from scipy.signal import stft
from scipy.optimize import nnls
from scipy.ndimage import uniform_filter1d, median_filter

SR, NF, HOP = 11025, 2048, 256
FPS = SR / HOP
RATES = np.round(np.arange(0.88, 1.1201, 0.0025), 4)
NB = 48

def load(p):
    raw = subprocess.run(['ffmpeg', '-v', 'quiet', '-i', p, '-ac', '1', '-ar', str(SR), '-f', 'f32le', '-'],
                         capture_output=True, check=True).stdout
    return np.frombuffer(raw, np.float32)

FREQ = np.linspace(0, SR / 2, NF // 2 + 1)
EDGES = np.geomspace(40, SR / 2, NB + 1)
def bandmat(scale=1.0):
    """band-power matrix; scale>1 means content moved up by that factor (resample pitch shift)."""
    f = FREQ / scale
    W = np.zeros((NB, len(FREQ)), np.float32)
    for b in range(NB):
        W[b] = (f >= EDGES[b]) & (f < EDGES[b + 1])
    return W
W1 = bandmat()

def spec(y):
    _, _, Z = stft(y, nperseg=NF, noverlap=NF - HOP, boundary=None, padded=False)
    return (np.abs(Z) ** 2).astype(np.float32)

def novelty(P):
    L = np.log1p(1e3 * (W1 @ P))
    f = np.maximum(np.diff(L, axis=1, prepend=L[:, :1]), 0)
    L8 = L.reshape(8, NB // 8, -1).mean(1); f8 = f.reshape(8, NB // 8, -1).sum(1)
    x = np.vstack([L8 - uniform_filter1d(L8, int(FPS), axis=1), f8 - uniform_filter1d(f8, int(FPS), axis=1)])
    return (x - x.mean(1, keepdims=True)) / (x.std(1, keepdims=True) + 1e-9)   # 16 x T: band notes + onsets

def stretch_t(x, r):
    """track played at rate r: mix frame j <- track frame j*r (last axis)."""
    n = int(x.shape[-1] / r); src = np.arange(n) * r
    i0 = np.floor(src).astype(int); w = src - i0; i1 = np.minimum(i0 + 1, x.shape[-1] - 1)
    return x[..., i0] * (1 - w) + x[..., i1] * w

def xcorr(a, b):
    """corr of template b against a at every lag in [-(len b)+1, len a)."""
    la, lb = a.shape[-1], b.shape[-1]
    n = 1 << int(np.ceil(np.log2(la + lb)))
    c = np.fft.irfft((np.fft.rfft(a, n) * np.conj(np.fft.rfft(b, n))).sum(0), n)
    return np.concatenate([c[-(lb - 1):], c[:la]]), lb - 1

def align(nm, nr, top=15):
    """top candidate (score, rate, lag, dur_frames) peaks over the rate grid, >= 2 s apart in lag."""
    pk = []
    for r in RATES:
        s = stretch_t(nr, r)
        c, off = xcorr(nm, s)
        for i in np.argsort(c)[::-1][:200]:
            pk.append((float(c[i]), float(r), int(i - off), s.shape[-1]))
    pk.sort(reverse=True); out = []
    for p in pk:
        if all(abs(p[2] - q[2]) > 2 * FPS for q in out): out.append(p)
        if len(out) == top: break
    return out

def order_pick(cands, T):
    """choose one peak per track (tracks in tracklist order): starts increase, consecutive tracks overlap,
    first covers mix start, last reaches mix end. Max total score; falls back to per-track best."""
    import itertools
    best, arg = -1e18, None
    for combo in itertools.product(*cands):
        ok = combo[0][2] <= 2 * FPS and combo[-1][2] + combo[-1][3] >= T - 2 * FPS
        for a, b in zip(combo, combo[1:]):
            ok &= a[2] < b[2] < a[2] + a[3]
        sc = sum(c[0] for c in combo) + (0 if ok else -1e12)
        if sc > best: best, arg = sc, combo
    return arg

def labels(p):
    L = []
    for line in open(p):
        a = line.rstrip('\n').split('\t')
        L.append((float(a[0]), float(a[1]), int(a[2]), a[3], a[4].strip('"') if len(a) > 4 else ''))
    return L

def ramp_fit(g, t, rising):
    """least-squares 0->1 (or 1->0) linear ramp over g(t); returns (start, end) seconds."""
    d = max(1, int(FPS / 8)); g = g[::d]; t = t[::d]          # ~8 fps is enough for 1/4-beat error
    n = len(t); ii = np.arange(n)
    if n < 3: return None
    best = (1e18, 0, 1)
    for a in range(0, n):
        bs = np.arange(a + 1, min(n, a + 160))
        if len(bs) == 0: continue
        M = np.clip((ii[None, :] - a) / (bs[:, None] - a), 0, 1)
        if not rising: M = 1 - M
        A = (M @ g) / ((M * M).sum(1) + 1e-9)            # free plateau level: excerpt halves differ in level
        e = ((g[None, :] - A[:, None] * M) ** 2).sum(1); j = int(np.argmin(e))
        if e[j] < best[0]: best = (float(e[j]), a, int(bs[j]))
    return t[best[1]], t[best[2]]

def effect_feats(Pm, Pr_aligned_sum):
    """per-band log ratio mix/explained over the whole mix plus crest factor."""
    bm = W1 @ Pm; br = Pr_aligned_sum
    ok = br.sum(0) > np.percentile(br.sum(0), 30)
    ratio = np.log10((bm[:, ok].mean(1) + 1e-9) / (br[:, ok].mean(1) + 1e-9))
    ratio -= np.median(ratio)
    return ratio

def run(mixmp3, refdir):
    lab = labels(mixmp3.replace('.mp3', '.labels.txt'))
    tracks = {}
    for t0, t1, k, kind, name in lab:
        d = tracks.setdefault(k, {})
        if kind == 'start': d['start'] = t0; d['name'] = name
        elif kind == 'speed': d['speed'] = float(name) if name else 1.0
        elif kind == 'bpm': d['bpm'] = float(name)
        elif kind in ('fadein', 'fadeout'): d[kind] = (t0, t1)
        elif kind == 'stop': d['stop'] = t0
    base = os.path.basename(mixmp3)[:-4].split('-')
    ts_mode, fx = base[1], base[2]
    ym = load(mixmp3); Pm = spec(ym); nm = novelty(Pm); T = Pm.shape[1]
    tm = np.arange(T) / FPS
    est = {}; refs = {}
    ks0 = sorted(tracks); Prs = {}; cands = []
    for k in ks0:
        Prs[k] = spec(load(os.path.join(refdir, tracks[k]['name']))); cands.append(align(nm, novelty(Prs[k])))
    pick = dict(zip(ks0, order_pick(cands, T)))
    for k, d in tracks.items():
        Pr = Prs[k]; sc, r, lag, _ = pick[k]
        alt = [c[0] for c in cands[ks0.index(k)] if c[2] != lag]
        sc = sc / max(1e-9, max(alt) if alt else sc)     # confidence: peak / best other lag
        # resample: pitch moves with the rate -> scale the frequency axis too; pick by explained energy
        cand = {}
        for mode, sc_f in (('stretch', 1.0), ('resample', r)):
            B = bandmat(sc_f) @ Pr
            B = stretch_t(B, r)
            full = np.zeros((NB, T), np.float32)
            a, b = max(0, lag), min(T, lag + B.shape[1])
            if b > a: full[:, a:b] = B[:, a - lag:b - lag]
            cand[mode] = full
        refs[k] = cand
        est[k] = {'rate': r, 'lag': lag, 'score': sc}
    Bm = W1 @ Pm
    # choose time-scale mode per mix by NNLS residual over the whole mix (shared by both adapted tracks)
    def fit(mode):
        G = np.zeros((len(tracks), T)); res = 0.0
        ks = sorted(tracks)
        A3 = np.stack([refs[k][mode if abs(est[k]['rate'] - 1) > 0.004 else 'stretch'] for k in ks])  # K,NB,T
        win = int(FPS / 2)
        for j in range(0, T, win // 2):
            sl = slice(j, min(T, j + win))
            A = A3[:, :, sl].reshape(len(ks), -1).T; y = Bm[:, sl].reshape(-1)
            if A.max() <= 0: continue
            sc_ = np.sqrt((A ** 2).mean(0)) + 1e-12
            g, rn = nnls(A / sc_, y); g = g / sc_
            G[:, j:j + win // 2] = g[:, None]; res += rn ** 2 / (y @ y + 1e-12)
        return G, res
    fits = {m: fit(m) for m in ('stretch', 'resample')}
    mode = min(fits, key=lambda m: fits[m][1])
    G = fits[mode][0]
    anyrate = any(abs(e['rate'] - 1) > 0.004 for e in est.values())
    ts_est = 'none' if not anyrate else mode
    out = {'mix': os.path.basename(mixmp3), 'ts_true': ts_mode, 'ts_est': ts_est, 'fx_true': fx, 'tracks': []}
    Gs = np.sqrt(np.maximum(G, 0))                        # power gain -> amplitude gain
    Gs = median_filter(Gs, size=(1, int(FPS)))
    seed_bpm = tracks[min(tracks)].get('bpm')
    for i, k in enumerate(sorted(tracks)):
        d = tracks[k]; e = est[k]
        g = Gs[i]
        lag, r = e['lag'], e['rate']
        on = np.zeros(T, bool); a, b = max(0, lag), min(T, lag + int(refs[k]['stretch'].shape[1]))
        on = (refs[k]['stretch'].sum(0) > 0)
        plateau = np.percentile(g[on], 90) if on.any() else 1.0
        gn = np.clip(g / (plateau + 1e-9), 0, 1.2)
        rec = {'k': k, 'bpm': seed_bpm, 'start_true': d['start'], 'start_est': lag / FPS,
               'speed_true': d.get('speed', 1.0), 'speed_est': r, 'rate_est': r,
               'align_score': e['score']}
        for kind, rising in (('fadein', True), ('fadeout', False)):
            if kind not in d: continue
            t0, t1 = d[kind]
            # search region: the half of the track's span where this fade lives
            # the fade lives where this track overlaps its neighbour (decoded spans, not labels)
            span = {q: (pick[q][2], pick[q][2] + pick[q][3]) for q in tracks}
            ks = sorted(tracks); j = ks.index(k); lo, hi = span[k]
            if rising: sl = slice(max(0, lo), span[ks[j - 1]][1] if j > 0 else (span[ks[1]][0] if len(ks) > 1 else hi))
            else: sl = slice(span[ks[j + 1]][0] if j + 1 < len(ks) else (span[ks[j - 1]][1] if j else lo), min(T, hi))
            if sl.stop - sl.start < 4: continue
            rf = ramp_fit(gn[sl], tm[sl], rising)
            if rf is None: continue
            s, en = rf
            rec[kind] = {'true': [t0, t1], 'est': [float(s), float(en)]}
        rec['gain_curve'] = [round(float(x), 3) for x in gn[::int(FPS / 4)]]
        out['tracks'].append(rec)
    expl = sum(refs[k][mode if abs(est[k]['rate'] - 1) > 0.004 else 'stretch'] * G[i]
               for i, k in enumerate(sorted(tracks)))
    out['fx_feat'] = [round(float(x), 4) for x in effect_feats(Pm, expl)]
    crest = []
    for j in range(0, len(ym) - SR, SR):
        seg = ym[j:j + SR]; crest.append(np.abs(seg).max() / (np.sqrt((seg ** 2).mean()) + 1e-9))
    out['crest'] = float(np.median(crest))
    out['resid'] = {m: float(fits[m][1]) for m in fits}
    return out

if __name__ == '__main__':
    done = set()
    if os.environ.get('OUT') and os.path.exists(os.environ['OUT']):
        done = {json.loads(l)['mix'] for l in open(os.environ['OUT'])}
    fo = open(os.environ['OUT'], 'a') if os.environ.get('OUT') else sys.stdout
    for sd in sys.argv[1:]:
        ms = [sd] if sd.endswith('.mp3') else sorted(glob.glob(f'{sd}/mixes/*.mp3'))
        if sd.endswith('.mp3'): sd = os.path.dirname(os.path.dirname(sd))
        for m in ms:
            if os.path.basename(m) in done: continue
            try:
                fo.write(json.dumps(run(m, f'{sd}/refsongs')) + '\n'); fo.flush()
            except Exception as ex:
                print('ERR', m, ex, file=sys.stderr)
