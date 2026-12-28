# deckfit.py: constrained per-deck fit of a DJ transition, mix ~= master(fA(A) + fB(B) [+ echo(A)]).
# Both songs are placed in mix time (power STFT frames sampled at song time = map(mix time), so the stretch keeps
# the pitch) and refined by +-6 frames against the mix. Per band (act.py's 11 bands, so the engine-measured EQ and
# filter templates apply) and per beat, NNLS gains gA, gB from every STFT bin x frame of the beat, with a smoothness
# prior across beats. The per-deck dB gains are taken relative to the deck's own solo stretch (that removes the
# static master chain: EQ, codec, bass boost, a limiter's average gain), then each beat is projected onto the app's
# controls: a fader offset + 3-band EQ steps + one filter value, by a grid search over the engine templates with
# a cost per non-zero control (so noise does not buy small moves). Lane confidence comes from the fit residual
# and from how well the deck is observed in each band (its share of the mix and the gain's posterior spread).
# Echo: in the beats after a deck's fader is gone, the residual the other deck does not explain is tested for the
# deck's own last-beat spectrum repeating at 1/2, 3/4 or 1 beat with geometric decay.
import json, os, sys, math
import numpy as np
from scipy.optimize import nnls

SR = 22050; HOP = 512; NF = 2048; FPS = SR / HOP
EDGES = [20, 60, 120, 200, 300, 500, 900, 1600, 3000, 5000, 8000, 11025]
NB = len(EDGES) - 1
_fr = np.linspace(0, SR / 2, NF // 2 + 1)
BSEL = [np.where((_fr >= EDGES[i]) & (_fr < EDGES[i + 1]))[0] for i in range(NB)]
SMIN = 0.35  # expected share below which a censored band is masked by the other deck
EQ_STEPS = [0.0, -3.0, -6.0, -9.0, -12.0, -18.0, -26.0]
F_STEPS = [round(x, 1) for x in np.arange(-1.0, 1.0001, 0.1)]
HERE = os.path.dirname(os.path.abspath(__file__))


def load(path, sr=SR):
    """Mono float32 at sr through ffmpeg (any container: mp3, webm, m4a, opus)."""
    import subprocess
    r = subprocess.run(['ffmpeg', '-v', 'quiet', '-i', path, '-f', 'f32le', '-ac', '1', '-ar', str(sr), '-'],
                       capture_output=True, check=True)
    return np.frombuffer(r.stdout, np.float32).copy()


def stft_pow(y):
    import librosa
    S = np.abs(librosa.stft(y, n_fft=NF, hop_length=HOP, center=True)) ** 2
    return S.astype(np.float32)


def place(S, song_t, pitch=1.0):
    """Power frames of a song at song times song_t (s), linear interpolation; zero outside the song.
    pitch != 1: the deck plays without key lock, so mix bin k holds song bin k / pitch."""
    x = song_t * FPS; n = S.shape[1]
    i0 = np.floor(x).astype(int); w = (x - i0).astype(np.float32)
    ok = (i0 >= 0) & (i0 < n - 1)
    out = np.zeros((S.shape[0], len(x)), np.float32)
    out[:, ok] = S[:, i0[ok]] * (1 - w[ok]) + S[:, i0[ok] + 1] * w[ok]
    if abs(pitch - 1.0) > 1e-3:
        kk = np.arange(S.shape[0]) / pitch; k0 = np.clip(np.floor(kk).astype(int), 0, S.shape[0] - 2)
        wk = np.clip(kk - k0, 0, 1).astype(np.float32)[:, None]
        out = out[k0] * (1 - wk) + out[k0 + 1] * wk
    return out, ok


# ---------------------------------------------------------------- templates
def templates(path=None):
    path = path or os.path.join(HERE, 'templates.json')
    T = json.load(open(path))
    eq = {g: np.array([T['eq'][f'{g}:{e}'] for e in EQ_STEPS]) for g in range(3)}
    fl = np.array([T['filter'][str(v) if str(v) in T['filter'] else f'{v:.1f}'] for v in F_STEPS])
    return eq, np.maximum(fl, -40.0)


def control_grid(eq, fl):
    """Every (low, mid, high, filter) combination's response (dB per band) and its index tuple."""
    il, im, ih, iff = np.meshgrid(range(len(EQ_STEPS)), range(len(EQ_STEPS)), range(len(EQ_STEPS)), range(len(F_STEPS)),
                                  indexing='ij')
    il, im, ih, iff = il.ravel(), im.ravel(), ih.ravel(), iff.ravel()
    R = eq[0][il] + eq[1][im] + eq[2][ih] + fl[iff]
    # an EQ and a filter on the same deck at the same time is rare; keep the grid but cost it (see project)
    return np.maximum(R, -40.0), np.stack([il, im, ih, iff], 1)


# ---------------------------------------------------------------- fit
def band_frames(S):
    return [S[b] for b in BSEL]


def refine_offset(M, X, ok, span=6):
    """Frame shift (+-span) of X against M maximising the correlation of log-flux onsets (where X exists)."""
    def flux(P):
        L = np.log(P.sum(0) + 1e-9); d = np.diff(L, prepend=L[0]); return np.maximum(d, 0)
    fm, fx = flux(M), flux(X)
    best, bs = -1e9, 0
    for s in range(-span, span + 1):
        a = np.roll(fx, s); m = np.roll(ok, s) & ok
        if m.sum() < 50: continue
        c = np.corrcoef(a[m], fm[m])[0, 1]
        if c > best: best, bs = c, s
    return bs, best


def fit_gains(M, Xs, beats, lam=0.3):
    """Per band, per beat block, NNLS gains for each deck column with a first-difference smoothness prior.
    M: (F, T) mix power; Xs: list of (F, T) deck powers; beats: frame indices of beat starts.
    Returns G (D, NB, nbeat) linear power gains, resid fraction (NB, nbeat), share (D, NB, nbeat), sigma of G (D, NB, nbeat)."""
    D = len(Xs); nb = len(beats) - 1
    G = np.zeros((D, NB, nb)); RES = np.ones((NB, nb)); SH = np.zeros((D, NB, nb)); SD = np.zeros((D, NB, nb))
    for k in range(NB):
        sel = BSEL[k]
        m = M[sel]; xs = [X[sel] for X in Xs]
        scale = m.mean() + 1e-12
        rows, rhs = [], []
        # data rows: per beat, the (bins x frames) of that beat; the design is block diagonal per beat
        blocks = []
        for j in range(nb):
            a, b = beats[j], beats[j + 1]
            y = (m[:, a:b] / scale).ravel()
            A = np.stack([(x[:, a:b] / scale).ravel() for x in xs], 1)
            # magnitude-compress the weights: power errors are dominated by the loudest bins
            w = 1.0 / np.sqrt(np.maximum(y, 1e-3) + A.sum(1) + 1e-3)
            blocks.append((A * w[:, None], y * w))
        # Gram per beat, then a block-tridiagonal smoothing, solved by projected Gauss-Seidel NNLS (small D)
        AtA = np.array([bA.T @ bA for bA, _ in blocks]); Aty = np.array([bA.T @ by for bA, by in blocks])
        yy = np.array([by @ by for _, by in blocks])
        n_eq = np.array([len(by) for _, by in blocks])
        # smoothness in log-ish units: penalise differences relative to the local diagonal scale
        diag = np.maximum(np.einsum('jdd->jd', AtA), 1e-9)
        g = np.zeros((nb, D))
        for j in range(nb):  # init: per-beat NNLS
            bA, by = blocks[j]
            if bA.shape[0] >= D: g[j] = nnls(bA, by)[0]
        L = lam * np.sqrt(diag)  # per beat/deck smoothing weight
        for it in range(40):
            for j in range(nb):
                H = AtA[j].copy(); r = Aty[j].copy()
                for jj in (j - 1, j + 1):
                    if 0 <= jj < nb:
                        w = np.sqrt(L[j] * L[jj]) ** 2
                        H[np.diag_indices(D)] += w; r += w * g[jj]
                for d in range(D):  # coordinate NNLS
                    o = r[d] - H[d] @ g[j] + H[d, d] * g[j, d]
                    g[j, d] = max(0.0, o / max(H[d, d], 1e-12))
        for j in range(nb):
            bA, by = blocks[j]
            fit = bA @ g[j]
            RES[k, j] = float(((by - fit) ** 2).sum() / max(yy[j], 1e-12))
            part = [(bA[:, d] * g[j, d]).sum() for d in range(D)]
            tot = max(sum(part), 1e-12)
            # posterior covariance of the gains (Gauss approx, the smoothing prior included): res_var * H^-1
            rv = max(((by - fit) ** 2).sum() / max(n_eq[j] - D, 1), 1e-12)
            H = AtA[j] + np.diag(2 * L[j] ** 2) + 1e-12 * np.eye(D)
            Hi = np.linalg.pinv(H)
            for d in range(D):
                SH[d, k, j] = part[d] / tot
                SD[d, k, j] = math.sqrt(max(rv * Hi[d, d], 0.0))
        G[:, k, :] = g.T
    return G, RES, SH, SD


def project(dev, wts, cens, Rg, idx, cost=(2.5, 2.5, 2.5, 4.0)):
    """Per beat: dB deviation (NB) -> fader offset + EQ/filter steps minimising weighted SSE + per-control cost.
    cens: bands whose gain is below what the fit can see (dev is an upper bound there: a prediction at or below
    it costs nothing). The fader offset comes from the uncensored bands. Returns (fader, low, mid, high, filter, sse)."""
    w = wts / max(wts.sum(), 1e-9)
    wu = np.where(cens, 0.0, w); wu = wu / max(wu.sum(), 1e-9)
    off = (wu[None] * (dev[None] - Rg)).sum(1)
    e = dev[None] - (Rg + off[:, None])
    e = np.where(cens[None] & (e > 0), 0.0, e)
    sse = (w[None] * e ** 2).sum(1)
    pen = (cost[0] * (idx[:, 0] > 0) + cost[1] * (idx[:, 1] > 0) + cost[2] * (idx[:, 2] > 0) +
           cost[3] * (np.array(F_STEPS)[idx[:, 3]] != 0))
    j = int(np.argmin(sse + pen))
    il, im, ih, iff = idx[j]
    return float(off[j]), EQ_STEPS[il], EQ_STEPS[im], EQ_STEPS[ih], F_STEPS[iff], float(sse[j])


def decode_transition(M, decks, beats, eq, fl, solo, lam=0.3, refine=True):
    """M: (F,T) mix power. decks: dict name -> (S_song, song_t(T,) seconds or None outside). beats: frame indices.
    solo: dict name -> (j0, j1) beat range where the deck plays alone at full gain (reference).
    Returns per deck per beat curves + confidences, and the echo test."""
    names = list(decks); Xs, oks, shifts = [], [], {}
    for n in names:
        S, st = decks[n][:2]; pitch = decks[n][2] if len(decks[n]) > 2 else 1.0
        X, ok = place(S, st, pitch)
        if refine:
            s, c = refine_offset(M, X, ok); shifts[n] = (s, round(float(c), 3))
            X = np.roll(X, s, axis=1); ok = np.roll(ok, s)
        Xs.append(X); oks.append(ok)
    G, RES, SH, SD = fit_gains(M, Xs, beats, lam)
    Rg, idx = control_grid(eq, fl)
    out = {'shift_frames': shifts, 'decks': {}}
    gdb = 10 * np.log10(G + 1e-9)
    nbeat = len(beats) - 1
    beat_ok = {n: np.array([oks[i][beats[j]:beats[j + 1]].mean() > 0.9 for j in range(nbeat)]) for i, n in enumerate(names)}
    # band power of each placed song per beat (for the masking test below)
    BP = [np.stack([np.add.reduceat(X[b].sum(0), beats[:-1]) / np.diff(beats) for b in BSEL]) for X in Xs]
    # the placed songs' own band levels per beat (low / mid / high groups, dB): what the deck would play at full gain,
    # the inputs a per-bar control model can read from the app's own song analysis
    out['song_db'] = {n: [[round(float(10 * np.log10(BP[i][g].sum(0)[j] + 1e-12)), 1) for g in ([0, 1, 2], [3, 4, 5, 6], [7, 8, 9, 10])]
                          for j in range(nbeat)] for i, n in enumerate(names)}
    for i, n in enumerate(names):
        j0, j1 = solo[n]
        ref = np.median(gdb[i][:, j0:j1], axis=1)
        # the residual floor where the deck plays alone (stretch / codec make the bins differ even when the gain
        # is exact); confidence falls with the excess over that floor
        rfl = np.median(RES[:, j0:j1], axis=1)
        cur = []
        gref = 10 ** (ref / 10)
        for j in range(nbeat):
            if not beat_ok[n][j]:
                cur.append(None); continue
            rho = G[i][:, j] / gref; srho = SD[i][:, j] / gref
            floor = np.maximum(2 * srho, 10 ** -3.0)
            cens = rho < floor
            dev = np.clip(10 * np.log10(np.maximum(rho, floor)), -30, 12)
            # band weight: precise (small dB spread of the gain) and well fitted (residual near the solo floor)
            ex = np.clip((RES[:, j] - rfl) / np.maximum(1 - rfl, 0.05), 0, 1)
            u = 4.343 * srho / np.maximum(rho, floor)
            w = (1 - ex) / (1.0 + u ** 2)
            w[0] *= 0.5  # 20-60 Hz: few bins, sub rumble
            if cens.all():
                cur.append({'fader_db': -30.0, 'low': 0.0, 'mid': 0.0, 'high': 0.0, 'filter': 0.0, 'obs': 0.0,
                            'conf': 0.0, 'dev': [round(float(x), 1) for x in dev]}); continue
            fd, lo, mi, hi, f, sse = project(dev, w + 1e-6, cens, Rg, idx)
            # masking: a band the deck would only contribute a small share of (at its fitted fader level, against
            # what the other decks put there) says nothing when it comes out censored; drop those and re-project
            own = gref * 10 ** (fd / 10) * BP[i][:, j]
            oth = sum(G[o][:, j] * BP[o][:, j] for o in range(len(names)) if o != i)
            shx = own / np.maximum(own + oth, 1e-12)
            masked = cens & (shx < SMIN)
            if masked.any():
                w = np.where(masked, 0.0, w); cens = cens & ~masked
                if (w > 1e-3).sum() < 3:
                    cur.append({'fader_db': round(fd, 1), 'low': 0.0, 'mid': 0.0, 'high': 0.0, 'filter': 0.0, 'obs': 0.0,
                                'conf': 0.0, 'dev': [round(float(x), 1) for x in dev]}); continue
                fd, lo, mi, hi, f, sse = project(dev, w + 1e-6, cens, Rg, idx)
            obs = float(np.clip(SH[i][:, j], 0, 1).mean())
            # a censored band is evidence too (the gain is known to be below the floor), so it counts as precise
            prec = np.where(cens, 1.0, np.where(w > 0, 1 / (1 + u ** 2), 0.0))
            conf = float(np.exp(-sse / 9.0) * (1 - float(np.median(ex))) * float(np.mean(prec)))
            cur.append({'fader_db': round(fd, 1), 'low': lo, 'mid': mi, 'high': hi, 'filter': f,
                        'obs': round(obs, 3), 'conf': round(conf, 3), 'dev': [round(float(x), 1) for x in dev],
                        'cens': [int(c) for c in cens], 'masked': int(masked.sum()), 'w': [round(float(x), 3) for x in w]})
        out['decks'][n] = cur
        out.setdefault('_gref', {})[n] = gref
    # likelihood-ratio check per beat: do the decoded controls explain the mix's band envelopes better than the
    # same faders with every EQ / filter neutral? (two similar songs can trade bands between decks; then the
    # controls fit no better than faders alone and the move is not identifiable)
    Bm = np.stack([M[b].sum(0) for b in BSEL]); Bx = [np.stack([X[b].sum(0) for b in BSEL]) for X in Xs]
    eps = 1e-3 * Bm.mean(1, keepdims=True) + 1e-12
    i_eq = {e: k for k, e in enumerate(EQ_STEPS)}; i_f = {f: k for k, f in enumerate(F_STEPS)}
    lr = []
    for j in range(nbeat):
        a, b = beats[j], beats[j + 1]
        pc = np.zeros((NB, b - a)); pn = np.zeros((NB, b - a))
        for i, n in enumerate(names):
            c = out['decks'][n][j]
            if c is None: continue
            g0 = out['_gref'][n] * 10 ** (c['fader_db'] / 10)
            R = eq[0][i_eq[c['low']]] + eq[1][i_eq[c['mid']]] + eq[2][i_eq[c['high']]] + fl[i_f[c['filter']]]
            pc += (g0 * 10 ** (np.maximum(R, -40) / 10))[:, None] * Bx[i][:, a:b]
            pn += g0[:, None] * Bx[i][:, a:b]
        y = np.log(Bm[:, a:b] + eps)
        lr.append(round(float(np.mean((y - np.log(pn + eps)) ** 2) - np.mean((y - np.log(pc + eps)) ** 2)), 3))
    out['lr'] = lr
    out.pop('_gref', None)
    out['resid'] = [round(float(x), 3) for x in np.median(RES, 0)]
    out['_G'] = G; out['_Xs'] = Xs
    return out


# ---------------------------------------------------------------- echo
def _bandpow(P): return np.stack([P[s].sum(0) for s in BSEL])


def echo_test(M, Xs, G, beats, deck, other, gone_beat, bp_frames, nfollow=8, other_solo=None, src_beats=2):
    """Echo out of `deck` at beat gone_beat: over the nfollow beats after it, fit the mix band powers with the
    other deck (one gain per band) alone, and with an echo regressor added: the deck's own last src_beats beats
    (as fitted) repeating every d beats with power feedback fb^2 (d in 1/2, 3/4, 1; fb in .3 .. .8), one
    broadband gain. Returns the best regressor's share of the tail's energy and its relative error reduction."""
    nbeat = len(beats) - 1
    if gone_beat <= src_beats or gone_beat + 3 >= nbeat:
        return {'gain': 0.0, 'share': 0.0, 'delay': None, 'fb': None}
    j1 = min(nbeat, gone_beat + nfollow)
    t0, t1 = beats[gone_beat], beats[j1]; s0 = beats[gone_beat - src_beats]
    Bm = _bandpow(M)[:, t0:t1]; Bo = _bandpow(Xs[other])[:, t0:t1]
    gsrc = np.concatenate([np.repeat(G[deck][:, j:j + 1], beats[j + 1] - beats[j], 1) for j in range(gone_beat - src_beats, gone_beat)], 1)
    src = gsrc * _bandpow(Xs[deck])[:, s0:t0]
    n = t1 - t0
    w = 1.0 / np.sqrt(Bm + 1e-3 * Bm.mean(1, keepdims=True) + 1e-12)  # compressed (log-like) weighting

    def fit(cols):  # per band: Bm ~ a*Bo (+ e*E shared over bands): alternate, few iterations
        a = np.ones(NB); e = 0.0
        for _ in range(6):
            r = Bm - (e * cols if cols is not None else 0)
            a = np.maximum(((w * Bo) * (w * r)).sum(1) / np.maximum(((w * Bo) ** 2).sum(1), 1e-12), 0)
            if cols is None: break
            r2 = Bm - a[:, None] * Bo
            e = max(0.0, float(((w * cols) * (w * r2)).sum() / max(((w * cols) ** 2).sum(), 1e-12)))
        fitv = a[:, None] * Bo + (e * cols if cols is not None else 0)
        return float(((w * (Bm - fitv)) ** 2).sum()), e
    base, _ = fit(None)
    best = {'gain': 0.0, 'share': 0.0, 'delay': None, 'fb': None}
    for d in (0.5, 0.75, 1.0):
        L = int(round(d * bp_frames))
        for fb in (0.3, 0.5, 0.65, 0.8):
            E = np.zeros((NB, n)); k = 1
            while k * L < n + src.shape[1]:
                # repeat k of the source lands at frames [k*L - src_len, k*L) relative to t0
                a0 = k * L - src.shape[1]
                lo, hi = max(a0, 0), min(a0 + src.shape[1], n)
                if hi > lo: E[:, lo:hi] += (fb ** (2 * (k - 1))) * src[:, lo - a0:hi - a0]
                k += 1
            if E.sum() <= 0: continue
            sse, e = fit(E)
            gain = 1 - sse / max(base, 1e-12)
            share = float((e * E).sum() / max(Bm.sum(), 1e-12))
            if gain > best['gain']: best = {'gain': round(gain, 3), 'share': round(share, 3), 'delay': d, 'fb': fb}
    return best


def echo_test2(M, Xs, G, beats, deck, other, gone_beat, bp_frames, nfollow=8, src_beats=1):
    """Echo from the delay-line residual. Over the nfollow beats after `deck` is gone: the mix band powers minus
    the other deck as decoded (its per-beat band gains) leave a residual; a delay line fed by the deck's last
    src_beats beats (as heard: fitted gain x placed song) predicts it as repeats at d beats with power decay fb^2.
    Competing explanation: the deck's song simply continuing (a late fade). Returns the share of the residual the
    best delay line explains beyond the continuing song (gain), its level vs the mix (share_db), the decay seen
    (late/early residual), and the best d / fb."""
    nbeat = len(beats) - 1
    out = {'gain2': 0.0, 'share_db': -60.0, 'decay': 1.0, 'cont': 0.0, 'd2': None, 'fb2': None}
    if gone_beat <= src_beats or gone_beat + 3 >= nbeat: return out
    j1 = min(nbeat, gone_beat + nfollow)
    t0, t1 = beats[gone_beat], beats[j1]; s0 = beats[gone_beat - src_beats]; n = t1 - t0
    Bm = _bandpow(M)[:, t0:t1]
    go = np.concatenate([np.repeat(G[other][:, j:j + 1], beats[j + 1] - beats[j], 1) for j in range(gone_beat, j1)], 1)
    R = np.maximum(Bm - go * _bandpow(Xs[other])[:, t0:t1], 0)
    gsrc = np.concatenate([np.repeat(G[deck][:, j:j + 1], beats[j + 1] - beats[j], 1) for j in range(gone_beat - src_beats, gone_beat)], 1)
    src = gsrc * _bandpow(Xs[deck])[:, s0:t0]
    Xc = _bandpow(Xs[deck])[:, t0:t1] * G[deck][:, max(0, gone_beat - src_beats):gone_beat].mean(1, keepdims=True)
    w = 1.0 / np.sqrt(Bm + 1e-3 * Bm.mean(1, keepdims=True) + 1e-12)
    tot = float((w * R).__pow__(2).sum()) + 1e-12

    def lsq(cols):
        A = np.stack([(w * c).ravel() for c in cols], 1); y = (w * R).ravel()
        g = nnls(A, y)[0]; return float(((y - A @ g) ** 2).sum()), g
    base, gc = lsq([Xc]) if Xc.sum() > 0 else (tot, np.zeros(1))
    out['cont'] = round(1 - base / tot, 3)
    for d in (0.5, 0.75, 1.0):
        L = int(round(d * bp_frames))
        for fb in (0.3, 0.5, 0.65, 0.8):
            E = np.zeros((NB, n)); k = 1
            while k * L - src.shape[1] < n:
                a0 = k * L - src.shape[1]; lo, hi = max(a0, 0), min(a0 + src.shape[1], n)
                if hi > lo: E[:, lo:hi] += (fb ** (2 * (k - 1))) * src[:, lo - a0:hi - a0]
                k += 1
            if E.sum() <= 0: continue
            sse, g = lsq([Xc, E]) if Xc.sum() > 0 else lsq([E])
            gain = 1 - sse / max(base, 1e-12)
            if gain > out['gain2']:
                e = g[-1] * E
                out.update({'gain2': round(gain, 3), 'share_db': round(10 * math.log10(max(e.sum(), 1e-12) / max(Bm.sum(), 1e-12)), 1),
                            'd2': d, 'fb2': fb})
    bq = max(1, int(round(bp_frames)))
    early = R[:, :2 * bq].sum() / max(Bm[:, :2 * bq].sum(), 1e-12); late = R[:, 4 * bq:6 * bq].sum() / max(Bm[:, 4 * bq:6 * bq].sum(), 1e-12)
    out['decay'] = round(float(late / max(early, 1e-9)), 3); out['early'] = round(float(early), 3)
    return out


def gone_beat(cur, default, lo=-20.0, run=4):
    """The beat nearest `default` (within 16) where the deck's decoded fader drops below lo dB and stays there for
    run beats; default when there is none."""
    q = [c is None or c['fader_db'] < lo for c in cur]
    cand = [j for j in range(max(1, default - 16), min(len(q) - run, default + 16) + 1)
            if not q[j - 1] and all(q[j:j + run])]
    return min(cand, key=lambda j: abs(j - default)) if cand else default
